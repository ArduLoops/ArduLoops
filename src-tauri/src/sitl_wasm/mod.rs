//! ArduPilot SITL built as WebAssembly (`public/sitl`, `scripts/build-sitl.sh wasm`).
//!
//! A local HTTP server on 127.0.0.1 serves the SITL page with cross-origin isolation headers
//! (the WASM build needs SharedArrayBuffer). A WebView loads the page, and its worker sends
//! the SITL serial bytes back over a WebSocket. This module then makes them look like native
//! SITL: SERIAL0 on TCP 127.0.0.1:5770 (this app), SERIAL1 on TCP 5760 (another ground station),
//! SERIAL2 to UDP 127.0.0.1:14550.
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tungstenite::handshake::server::{Request, Response};
use tungstenite::{Message, WebSocket};

const HOST_HTML: &str = include_str!("host.html");
const WORKER_JS: &str = include_str!("worker.js");

/// Firmware files the page may load. Anything else is 404.
const FILES: &[&str] = &["arducopter.js", "arducopter.wasm", "arduplane.js", "arduplane.wasm", "ardurover.js", "ardurover.wasm"];

const SERIAL_APP: u8 = 0;
const SERIAL_GCS: u8 = 1;
const SERIAL_UDP: u8 = 2;
/// A WebSocket frame with this first byte carries the firmware's whole `eeprom.bin`.
const EEPROM_FRAME: u8 = 0xFF;

const APP_ADDR: &str = "127.0.0.1:5770";
const GCS_ADDR: &str = "0.0.0.0:5760";
const UDP_PEER: &str = "127.0.0.1:14550";

/// Time for the WebView to load the page and the firmware to send its first bytes.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Platforms with a native SITL build in the app (`crate::sitl`).
/// The Android WebView gives no SharedArrayBuffer, so the WebAssembly build cannot run there.
pub const NATIVE: bool = cfg!(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "android", target_arch = "aarch64")
));

/// The SITL builds this app can start, the default first.
pub fn engines() -> Vec<String> {
    let wasm_first = match std::env::var("ARDULOOPS_SITL").ok().as_deref() {
        Some("wasm") => true,
        Some("native") => false,
        _ => !NATIVE,
    };
    match (NATIVE, wasm_first) {
        (false, _) => vec!["wasm".into()],
        (true, true) => vec!["wasm".into(), "native".into()],
        (true, false) => vec!["native".into(), "wasm".into()],
    }
}

/// Use the WASM build for this start. `engine` is the UI choice ("native", "wasm" or empty for the default).
pub fn wanted(engine: &str) -> bool {
    let engines = engines();
    match engine {
        "wasm" => true,
        "native" => !engines.iter().any(|e| e == "native"),
        _ => engines.first().map(String::as_str) == Some("wasm"),
    }
}

/// The page arguments: firmware file stem and SITL command line.
pub struct Launch {
    pub binary: &'static str,
    pub args: Vec<String>,
    /// Where the firmware's `eeprom.bin` (parameters) is kept between starts.
    pub eeprom: PathBuf,
    /// Parameter defaults (`.parm` text) the firmware loads with `--defaults`; empty for none.
    pub defaults: String,
    /// The JSON model file the `-M` value names (`sitl_catalog::MODEL_JSON`); empty for none.
    pub model_json: String,
}

#[derive(Default)]
struct State {
    /// The worker connected and the firmware sent bytes.
    up: bool,
    /// The page or the worker reported this instead of starting.
    error: Option<String>,
    /// The WebSocket closed after `up`.
    ended: bool,
    /// Why it closed, for the status.
    why: String,
    /// The firmware rebooted at this time: the page starts a new worker, which connects again.
    rebooting: Option<Instant>,
}

/// One running WASM SITL. Dropping it does not stop it: call `stop`.
pub struct WasmRun {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    pub url: String,
}

impl WasmRun {
    /// Bind the ports and the page server. The caller opens `url` in a WebView.
    pub fn start(launch: Launch) -> Result<Self, String> {
        // Without it the page would only wait for a vehicle that never comes.
        let program = format!("{}.wasm", launch.binary);
        if firmware_file(&program).is_none() {
            return Err(format!("no {program} in this build"));
        }
        let app = bind_free(APP_ADDR)?;
        let gcs = bind_free(GCS_ADDR)?;
        let udp = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP: {e}"))?;
        let http = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("SITL page server: {e}"))?;
        let port = http.local_addr().map_err(|e| e.to_string())?.port();

        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(State::default()));
        let relay = Relay::new(udp, launch.eeprom.clone())?;

        relay.listen(SERIAL_APP, app, &stop);
        relay.listen(SERIAL_GCS, gcs, &stop);
        relay.udp_reader(&stop);

        let query = page_query(&launch);
        let url = format!("http://127.0.0.1:{port}/sitl/host.html?{query}");
        {
            let stop = stop.clone();
            let state = state.clone();
            let relay = relay.clone();
            std::thread::spawn(move || serve(http, stop, state, relay));
        }
        log::info!("sitl wasm {} {} at {url}", launch.binary, launch.args.join(" "));
        Ok(Self { stop, state, url })
    }

    /// True once the firmware sent bytes; the page's error if it could not start.
    pub fn status(&self) -> Result<bool, String> {
        let s = self.state.lock().map_err(|_| "sitl state".to_string())?;
        match &s.error {
            Some(err) => Err(err.clone()),
            None => Ok(s.up),
        }
    }

    /// The WebSocket closed: the window or the worker is gone.
    pub fn ended(&self) -> bool {
        self.state.lock().map(|s| s.ended || s.error.is_some() || s.rebooting.is_some_and(|at| at.elapsed() > START_TIMEOUT)).unwrap_or(true)
    }

    /// Why the run ended, as far as it is known.
    pub fn end_reason(&self) -> String {
        let Ok(s) = self.state.lock() else { return String::new() };
        if let Some(err) = &s.error {
            return err.clone();
        }
        if s.rebooting.is_some() { "the firmware rebooted and did not start again".into() } else { s.why.clone() }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for WasmRun {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Bind a TCP port. The listeners of the run that was just stopped close within their next poll, so a port in use
/// gets a moment to come free.
fn bind_free(addr: &str) -> Result<TcpListener, String> {
    let mut tries = 0;
    loop {
        match TcpListener::bind(addr) {
            Err(e) if e.kind() == ErrorKind::AddrInUse && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            bound => return bound.map_err(|e| format!("TCP {addr}: {e}")),
        }
    }
}

fn page_query(launch: &Launch) -> String {
    let mut q = format!("binary={}", launch.binary);
    for a in &launch.args {
        q.push_str("&arg=");
        q.push_str(&percent(a));
    }
    if !launch.defaults.is_empty() {
        q.push_str("&defaults=");
        q.push_str(&percent(&launch.defaults));
    }
    if !launch.model_json.is_empty() {
        q.push_str("&model_json=");
        q.push_str(&percent(&launch.model_json));
    }
    q
}

fn percent(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Bytes between the TCP/UDP side and the WebSocket. Frames on the WebSocket are
/// `[serial number][bytes]` in both directions.
#[derive(Clone)]
struct Relay {
    /// One client per TCP port, as native SITL. A new client replaces the old one.
    clients: Arc<Mutex<[Option<TcpStream>; 2]>>,
    udp: Arc<UdpSocket>,
    to_ws: Sender<Vec<u8>>,
    from_ports: Arc<Mutex<Receiver<Vec<u8>>>>,
    eeprom: Arc<PathBuf>,
}

impl Relay {
    fn new(udp: UdpSocket, eeprom: PathBuf) -> Result<Self, String> {
        udp.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
        let (to_ws, rx) = mpsc::channel();
        Ok(Self {
            clients: Arc::new(Mutex::new([None, None])),
            udp: Arc::new(udp),
            to_ws,
            from_ports: Arc::new(Mutex::new(rx)),
            eeprom: Arc::new(eeprom),
        })
    }

    fn listen(&self, serial: u8, listener: TcpListener, stop: &Arc<AtomicBool>) {
        let relay = self.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, peer)) => relay.attach(serial, stream, peer, &stop),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => std::thread::sleep(Duration::from_millis(200)),
                }
            }
            relay.hang_up();
        });
    }

    fn attach(&self, serial: u8, stream: TcpStream, peer: SocketAddr, stop: &Arc<AtomicBool>) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let Ok(reader) = stream.try_clone() else { return };
        if let Ok(mut c) = self.clients.lock() {
            if let Some(old) = c[serial as usize].replace(stream) {
                let _ = old.shutdown(std::net::Shutdown::Both);
            }
        }
        log::info!("sitl wasm serial{serial} client {peer}");
        let tx = self.to_ws.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut reader = reader;
            let mut buf = [0u8; 4096];
            while !stop.load(Ordering::SeqCst) {
                match reader.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => {
                        let mut frame = Vec::with_capacity(n + 1);
                        frame.push(serial);
                        frame.extend_from_slice(&buf[..n]);
                        if tx.send(frame).is_err() {
                            return;
                        }
                    }
                    Err(e) if crate::udp::no_data_yet(&e) => {}
                    Err(_) => return,
                }
            }
        });
    }

    fn udp_reader(&self, stop: &Arc<AtomicBool>) {
        let udp = self.udp.clone();
        let tx = self.to_ws.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while !stop.load(Ordering::SeqCst) {
                if let Ok((n, _)) = udp.recv_from(&mut buf) {
                    let mut frame = Vec::with_capacity(n + 1);
                    frame.push(SERIAL_UDP);
                    frame.extend_from_slice(&buf[..n]);
                    if tx.send(frame).is_err() {
                        return;
                    }
                }
            }
        });
    }

    /// Bytes the firmware wrote on one serial port.
    fn deliver(&self, frame: &[u8]) {
        let Some((&serial, bytes)) = frame.split_first() else { return };
        if bytes.is_empty() {
            return;
        }
        if serial == SERIAL_UDP {
            let _ = self.udp.send_to(bytes, UDP_PEER);
            return;
        }
        let Ok(mut c) = self.clients.lock() else { return };
        let Some(slot) = c.get_mut(serial as usize) else { return };
        if let Some(s) = slot.as_mut() {
            if s.write_all(bytes).is_err() {
                *slot = None;
            }
        }
    }

    /// Close the TCP clients, as native SITL does when it boots again: they connect anew and read the parameters again.
    fn hang_up(&self) {
        if let Ok(mut c) = self.clients.lock() {
            for s in c.iter_mut().filter_map(Option::take) {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Drop what the TCP clients sent while no worker was connected.
    fn drain(&self) {
        if let Ok(rx) = self.from_ports.lock() {
            while rx.try_recv().is_ok() {}
        }
    }
}

fn serve(http: TcpListener, stop: Arc<AtomicBool>, state: Arc<Mutex<State>>, relay: Relay) {
    let _ = http.set_nonblocking(true);
    while !stop.load(Ordering::SeqCst) {
        match http.accept() {
            Ok((stream, _)) => {
                let stop = stop.clone();
                let state = state.clone();
                let relay = relay.clone();
                std::thread::spawn(move || {
                    if let Err(e) = handle(stream, &stop, &state, &relay) {
                        log::debug!("sitl wasm http: {e}");
                    }
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Read the request line without taking it from the stream, so the WebSocket handshake can read it again.
fn peek_request_line(stream: &TcpStream) -> std::io::Result<String> {
    let mut buf = [0u8; 2048];
    for _ in 0..100 {
        let n = stream.peek(&mut buf)?;
        if let Some(end) = buf[..n].windows(2).position(|w| w == b"\r\n") {
            return Ok(String::from_utf8_lossy(&buf[..end]).into_owned());
        }
        if n == buf.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(std::io::Error::new(ErrorKind::InvalidData, "no request line"))
}

fn handle(stream: TcpStream, stop: &AtomicBool, state: &Mutex<State>, relay: &Relay) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let line = peek_request_line(&stream)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");

    if path == "/sitl/ws" {
        return websocket(stream, stop, state, relay);
    }

    // Drop the rest of the request head.
    let mut stream = stream;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 {
        if stream.read(&mut byte)? == 0 {
            break;
        }
        head.push(byte[0]);
    }

    if method != "GET" {
        return respond(&mut stream, "405 Method Not Allowed", "text/plain", b"GET only");
    }
    match path {
        "/sitl/host.html" => respond(&mut stream, "200 OK", "text/html; charset=utf-8", HOST_HTML.as_bytes()),
        "/sitl/worker.js" => respond(&mut stream, "200 OK", "text/javascript", WORKER_JS.as_bytes()),
        "/sitl/eeprom" => match std::fs::read(relay.eeprom.as_ref()) {
            Ok(body) => respond(&mut stream, "200 OK", "application/octet-stream", &body),
            Err(_) => respond(&mut stream, "404 Not Found", "text/plain", b"no saved parameters"),
        },
        _ => {
            let name = path.strip_prefix("/sitl/").unwrap_or("");
            match FILES.contains(&name).then(|| firmware_file(name)).flatten() {
                Some(body) => {
                    let mime = if name.ends_with(".wasm") { "application/wasm" } else { "text/javascript" };
                    respond(&mut stream, "200 OK", mime, &body)
                }
                None => respond(&mut stream, "404 Not Found", "text/plain", b"not found"),
            }
        }
    }
}

/// Same-origin only, cross-origin isolated (SharedArrayBuffer for the WASM threads).
const ISOLATION: &str = "Cross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\nCross-Origin-Resource-Policy: same-origin\r\n";

fn respond(stream: &mut TcpStream, status: &str, mime: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{ISOLATION}Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn websocket(stream: TcpStream, stop: &AtomicBool, state: &Mutex<State>, relay: &Relay) -> std::io::Result<()> {
    let only_local = |req: &Request, resp: Response| {
        // The page is served from this origin. Refuse other web pages.
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok()).unwrap_or("");
        if origin.is_empty() || origin.starts_with("http://127.0.0.1:") {
            Ok(resp)
        } else {
            let mut deny = tungstenite::handshake::server::ErrorResponse::new(Some("origin".into()));
            *deny.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
            Err(deny)
        }
    };
    let mut ws = tungstenite::accept_hdr(stream, only_local).map_err(|e| std::io::Error::other(e.to_string()))?;
    // Not a read timeout: on Windows a recv whose timeout ends as data comes can fail with the read still pending (997),
    // and a WebSocket stream cannot go on after lost bytes.
    ws.get_ref().set_nonblocking(true)?;
    relay.drain();
    let result = pump(&mut ws, stop, state, relay);
    let _ = ws.close(None);
    let _ = ws.flush();
    if let Ok(mut s) = state.lock() {
        if s.up && s.rebooting.is_none() {
            s.ended = true;
            s.why = match &result {
                Ok(()) => "the simulator page closed".into(),
                Err(e) => format!("the connection to the simulator page broke: {e}"),
            };
            log::warn!("sitl wasm ended: {}", s.why);
        }
    }
    result
}

fn pump(ws: &mut WebSocket<TcpStream>, stop: &AtomicBool, state: &Mutex<State>, relay: &Relay) -> std::io::Result<()> {
    let err = |e: tungstenite::Error| std::io::Error::other(e.to_string());
    let rx = relay.from_ports.lock().map_err(|_| std::io::Error::other("relay"))?;
    let blocked = |e: &tungstenite::Error| matches!(e, tungstenite::Error::Io(e) if e.kind() == ErrorKind::WouldBlock);
    let mut unsent = false;
    while !stop.load(Ordering::SeqCst) {
        let mut idle = false;
        match ws.read() {
            Ok(Message::Binary(frame)) => {
                if let Ok(mut s) = state.lock() {
                    s.up = true;
                    s.rebooting = None;
                }
                if frame.first() == Some(&EEPROM_FRAME) {
                    save_eeprom(&relay.eeprom, &frame[1..]);
                } else {
                    relay.deliver(&frame);
                }
            }
            Ok(Message::Text(text)) => {
                // The page reports why it could not start.
                let text = text.to_string();
                if let Some(msg) = text.strip_prefix("error:") {
                    log::warn!("sitl wasm page: {msg}");
                    if let Ok(mut s) = state.lock() {
                        s.error = Some(msg.trim().to_string());
                    }
                    return Ok(());
                }
                log::info!("sitl wasm page: {text}");
                if text == "reboot" {
                    if let Ok(mut s) = state.lock() {
                        s.rebooting = Some(Instant::now());
                    }
                    relay.hang_up();
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(e) if blocked(&e) => idle = true,
            Err(e) => return Err(err(e)),
        }
        while let Ok(frame) = rx.try_recv() {
            // A frame the socket does not take now stays in the buffer for the next flush.
            ws.write(Message::Binary(frame.into())).or_else(|e| if blocked(&e) { Ok(()) } else { Err(err(e)) })?;
            unsent = true;
        }
        if unsent {
            match ws.flush() {
                Ok(()) => unsent = false,
                Err(e) if blocked(&e) => {}
                Err(e) => return Err(err(e)),
            }
        }
        if idle {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    Ok(())
}

/// Write the snapshot next to the old one, then swap, so a crash leaves a whole file.
fn save_eeprom(path: &std::path::Path, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("bin.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// The firmware from the app's own assets, or from `public/sitl` on disk (dev builds).
fn firmware_file(name: &str) -> Option<Vec<u8>> {
    #[cfg(feature = "desktop")]
    if let Some(app) = crate::app_handle() {
        if let Some(asset) = app.asset_resolver().get(format!("sitl/{name}")) {
            return Some(asset.bytes().to_vec());
        }
    }
    sitl_dirs().into_iter().map(|d| d.join(name)).find(|p| p.is_file()).and_then(|p| std::fs::read(p).ok())
}

fn sitl_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("ARDULOOPS_SITL_WASM_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dirs.push(manifest.join("../public/sitl"));
    dirs.push(manifest.join("../dist/sitl"));
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("public/sitl"));
        dirs.push(cwd.join("../public/sitl"));
    }
    dirs
}

/// Open the SITL page in a hidden window of this app. The headless bridge (`npm run dev`)
/// has no window, so it opens the page in the system browser instead.
pub fn open_window(url: &str) -> Result<(), String> {
    #[cfg(all(feature = "desktop", not(any(target_os = "android", target_os = "ios"))))]
    if let Some(app) = crate::app_handle() {
        return open_app_window(&app, url);
    }
    open_in_browser(url)
}

fn open_in_browser(url: &str) -> Result<(), String> {
    // `ARDULOOPS_SITL_OPEN=none`: only log the page address (tests open it themselves).
    if std::env::var("ARDULOOPS_SITL_OPEN").as_deref() == Ok("none") {
        // The headless bridge has no logger: print it too, so a test can read it from the output.
        log::info!("sitl wasm page (not opened): {url}");
        eprintln!("sitl wasm page (not opened): {url}");
        return Ok(());
    }
    // Not `cmd /C start`: cmd splits the URL at `&` and expands `%…%`.
    #[cfg(windows)]
    let status = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("open {url} in Chrome, Edge or Firefox to run WASM SITL")),
    }
}

#[cfg(all(feature = "desktop", not(any(target_os = "android", target_os = "ios"))))]
fn open_app_window(app: &tauri::AppHandle, url: &str) -> Result<(), String> {
    use tauri::Manager;
    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.destroy();
    }
    let parsed: tauri::Url = url.parse().map_err(|e| format!("{e}"))?;
    tauri::WebviewWindowBuilder::new(app, WINDOW, tauri::WebviewUrl::External(parsed))
        .title("ArduLoops SITL")
        .visible(std::env::var_os("ARDULOOPS_SITL_SHOW").is_some())
        .inner_size(480.0, 320.0)
        .build()
        .map(|_| ())
        .map_err(|e| format!("SITL window: {e}"))
}

#[cfg(all(feature = "desktop", not(any(target_os = "android", target_os = "ios"))))]
pub fn close_window() {
    use tauri::Manager;
    if let Some(win) = crate::app_handle().and_then(|app| app.get_webview_window(WINDOW)) {
        let _ = win.destroy();
    }
}

#[cfg(not(all(feature = "desktop", not(any(target_os = "android", target_os = "ios")))))]
pub fn close_window() {}

#[cfg(all(feature = "desktop", not(any(target_os = "android", target_os = "ios"))))]
const WINDOW: &str = "sitl";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_escapes_args() {
        let q = page_query(&Launch {
            binary: "arducopter",
            args: vec!["-M+".into(), "-O-35.3,149.1,584,353".into()],
            eeprom: PathBuf::new(),
            defaults: "FRAME_TYPE 0\n".into(),
            model_json: String::new(),
        });
        assert_eq!(q, "binary=arducopter&arg=-M%2B&arg=-O-35.3%2C149.1%2C584%2C353&defaults=FRAME_TYPE%200%0A");
    }

    #[test]
    fn only_firmware_files() {
        assert!(FILES.contains(&"arducopter.wasm"));
        assert!(!FILES.contains(&"../Cargo.toml"));
    }

    /// The next vehicle starts right after the last one stops.
    #[test]
    fn a_port_that_is_being_closed_is_waited_for() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = held.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(held);
        });
        assert!(bind_free(&addr).is_ok());
    }

    /// The page sends every few milliseconds, just as often as the relay looks for it: no byte may be lost there.
    #[test]
    fn a_steady_stream_arrives_whole() {
        let seconds = std::env::var("ARDULOOPS_STREAM_TEST_S").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
        let runs: Vec<_> = (0..8u64).map(|lane| std::thread::spawn(move || {
            let eeprom = std::env::temp_dir().join(format!("arduloops-eeprom-stream-{}-{lane}.bin", std::process::id()));
            let relay = Relay::new(UdpSocket::bind("127.0.0.1:0").unwrap(), eeprom).unwrap();
            let gcs = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut station = TcpStream::connect(gcs.local_addr().unwrap()).unwrap();
            relay.clients.lock().unwrap()[SERIAL_APP as usize] = Some(gcs.accept().unwrap().0);
            let http = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = http.local_addr().unwrap().port();
            let stop = Arc::new(AtomicBool::new(false));
            let relay_end = std::thread::spawn({
                let stop = stop.clone();
                move || websocket(http.accept().unwrap().0, &stop, &Mutex::new(State::default()), &relay).map_err(|e| e.to_string())
            });
            let reader = std::thread::spawn(move || {
                let mut got = Vec::new();
                let _ = station.read_to_end(&mut got);
                got
            });
            let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let _ = stream.set_nodelay(true);
            let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/sitl/ws"), stream).unwrap();
            let mut sent = Vec::new();
            let t0 = Instant::now();
            let mut n = 0u64;
            while t0.elapsed() < Duration::from_secs(seconds) {
                let part: Vec<u8> = (0..20 + (n * 37 + lane) % 300).map(|i| (n + i) as u8).collect();
                let mut frame = vec![SERIAL_APP];
                frame.extend_from_slice(&part);
                if ws.send(Message::Binary(frame.into())).is_err() {
                    break;
                }
                sent.extend_from_slice(&part);
                n += 1;
                std::thread::sleep(Duration::from_micros(200 + (n * 613) % 5400));
            }
            let _ = ws.close(None);
            while ws.read().is_ok() {}
            let end = relay_end.join().unwrap();
            (end, sent.len(), reader.join().unwrap() == sent, n)
        })).collect();
        for run in runs {
            let (end, bytes, whole, frames) = run.join().unwrap();
            println!("{frames} frames, {bytes} bytes, whole {whole}, {end:?}");
            assert!(end.is_ok() && whole, "{frames} frames, {bytes} bytes, whole {whole}, {end:?}");
        }
    }

    /// worker.js refuses a program it does not know, whatever the app serves.
    #[test]
    fn a_reboot_keeps_the_run_and_its_parameters() {
        let eeprom = std::env::temp_dir().join(format!("arduloops-eeprom-{}.bin", std::process::id()));
        let relay = Relay::new(UdpSocket::bind("127.0.0.1:0").unwrap(), eeprom.clone()).unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let run = WasmRun { stop: Arc::new(AtomicBool::new(false)), state: state.clone(), url: String::new() };
        // A ground station on SERIAL0.
        let gcs = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut station = TcpStream::connect(gcs.local_addr().unwrap()).unwrap();
        relay.clients.lock().unwrap()[SERIAL_APP as usize] = Some(gcs.accept().unwrap().0);
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = http.local_addr().unwrap().port();
        let stop = run.stop.clone();
        std::thread::spawn(move || serve(http, stop, state, relay));
        // One worker: its first bytes, then what it says, then the connection closes.
        let worker = |frames: Vec<Message>| {
            let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/sitl/ws"), stream).unwrap();
            for frame in frames {
                ws.send(frame).unwrap();
            }
            ws.close(None).unwrap();
            while ws.read().is_ok() {}
        };
        let bytes = |data: &[u8]| Message::Binary(data.to_vec().into());
        worker(vec![bytes(&[SERIAL_APP, 1]), bytes(&[EEPROM_FRAME, 7, 8]), Message::Text("reboot".into())]);
        assert!(!run.ended(), "a reboot is not the end of the run");
        station.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut got = Vec::new();
        assert!(station.read_to_end(&mut got).is_ok(), "the station's connection closes, so it reads the vehicle again");
        assert_eq!(got, [1]);
        // What the firmware saved is there before the next worker asks for it.
        assert_eq!(std::fs::read(&eeprom).unwrap(), [7, 8]);
        worker(vec![bytes(&[SERIAL_APP, 1])]);
        std::thread::sleep(Duration::from_millis(100));
        assert!(run.ended(), "a closed connection without a reboot ends it");
        assert_eq!(run.end_reason(), "the simulator page closed");
        let _ = std::fs::remove_file(&eeprom);
    }

    #[test]
    fn the_worker_runs_every_program_the_app_serves() {
        let rule = WORKER_JS.split("/^ardu(").nth(1).and_then(|s| s.split(")$/").next()).unwrap();
        let known: Vec<String> = rule.split('|').map(|name| format!("ardu{name}.js")).collect();
        let served: Vec<&str> = FILES.iter().copied().filter(|f| f.ends_with(".js")).collect();
        assert_eq!(known, served);
    }
}
