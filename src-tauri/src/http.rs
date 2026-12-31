//! Local HTTP so the UI, `npm run cli`, and `--mcp` share one MAVLink loop.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::link::{mode_number, sendable, GuidedOrder, remember_brief, Cmd, FileJob, LogBrief, MissionItem, OnboardLog, Sample, ScriptJob};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HTTP_ADDR: &str = "127.0.0.1:8767";

/// Where the headless bridge listens. `ARDULOOPS_BRIDGE_ADDR` (a 127.0.0.1 address) runs a second
/// bridge next to the app, with its own `ARDULOOPS_DATA_DIR`, to try sync as a second device.
pub fn bridge_addr() -> String {
    std::env::var("ARDULOOPS_BRIDGE_ADDR").ok().filter(|addr| addr.starts_with("127.0.0.1:")).unwrap_or_else(|| HTTP_ADDR.into())
}

const CORS: &str = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, authorization, cache-control\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Private-Network: true\r\n";

static LIVE: std::sync::OnceLock<Arc<Mutex<Sample>>> = std::sync::OnceLock::new();

/// The link as it is now. An assistant turn starts from a copy taken when the question was sent; a tool that runs
/// after `sitl_start`, an arm or a reboot in the same turn reads this instead.
pub(crate) fn live_sample() -> Option<Sample> {
    LIVE.get()?.lock().ok().map(|g| g.clone())
}

pub fn serve(addr: &str, latest: Arc<Mutex<Sample>>, tx: Sender<Cmd>) {
    let _ = LIVE.set(latest.clone());
    let listener = match TcpListener::bind(addr) {
        Ok(l) => l,
        Err(err) => {
            log::warn!("HTTP {addr}: {err}");
            return;
        }
    };
    log::info!("HTTP {addr}");
    println!("HTTP {addr}");
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let latest = latest.clone();
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let _ = handle(stream, latest, tx);
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                log::warn!("HTTP accept: {err}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// On Windows `try_clone` makes an inheritable socket handle. A process started while a request is open (the
/// firmware uploader) would hold the connection, and its exit aborts it: the caller then reads a reset in place of
/// the reply that was already sent.
fn keep_from_children(stream: TcpStream) -> TcpStream {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        // SAFETY: the handle is a live socket owned by `stream`; only its inherit flag changes.
        unsafe {
            windows_sys::Win32::Foundation::SetHandleInformation(
                stream.as_raw_socket() as _,
                windows_sys::Win32::Foundation::HANDLE_FLAG_INHERIT,
                0,
            );
        }
    }
    stream
}

fn handle(stream: TcpStream, latest: Arc<Mutex<Sample>>, tx: Sender<Cmd>) -> std::io::Result<()> {
    stream.set_nodelay(true).ok();
    let mut reader = BufReader::new(keep_from_children(stream.try_clone()?));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_path = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        reader.read_line(&mut line)?;
        if line.is_empty() || line == "\n" || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if method == "OPTIONS" {
        let mut socket = reader.into_inner();
        socket.write_all(format!("HTTP/1.1 204 No Content\r\n{CORS}\r\n").as_bytes())?;
        return Ok(());
    }

    let (path, query) = split_query(&raw_path);

    if path == "/scripts" || path.starts_with("/scripts/") {
        return scripts_http(reader, &method, &path, &query, &headers, &latest, &tx);
    }
    if method == "GET" && path == "/crashdump" {
        let sample = latest.lock().map(|g| g.clone()).unwrap_or_else(|_| Sample::empty());
        let body = crashdump_http(&sample, &tx);
        let mut socket = reader.into_inner();
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&body)?);
    }
    if path == "/files" || path.starts_with("/files/") {
        return files_http(reader, &method, &path, &query, &headers, &latest, &tx);
    }

    if method == "POST" && path == "/open" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(4_096);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let url = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value.get("url").and_then(serde_json::Value::as_str).map(str::to_string))
            .unwrap_or_default();
        let mut socket = reader.into_inner();
        return match open_https(&url) {
            Ok(()) => reply(&mut socket, 204, "text/plain", b""),
            Err(error) => reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
            ),
        };
    }

    if method == "POST" && (path == "/video" || path == "/video/whep") {
        let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(65_536);
        let mut raw = vec![0u8; len];
        reader.read_exact(&mut raw)?;
        let body: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
        let mut socket = reader.into_inner();
        if path == "/video" {
            return match crate::video::ask(&body) {
                Ok(ask) => video(socket, ask),
                Err(message) => reply(&mut socket, 400, "application/json", &serde_json::to_vec(&serde_json::json!({ "message": message }))?),
            };
        }
        let (code, answer) = match crate::video::whep(body["url"].as_str().unwrap_or(""), body["sdp"].as_str().unwrap_or("")) {
            Ok(sdp) => (200, serde_json::json!({ "sdp": sdp })),
            Err(message) => (409, serde_json::json!({ "message": message })),
        };
        return reply(&mut socket, code, "application/json", &serde_json::to_vec(&answer)?);
    }

    if method == "GET" && path == "/auth/callback" {
        let nonce = query.get("nonce").map(String::as_str).unwrap_or("");
        let page = crate::agent::finish_login(nonce);
        let mut socket = reader.into_inner();
        return reply(&mut socket, 200, "text/html; charset=utf-8", page.as_bytes());
    }

    if path == "/tlog" && (method == "GET" || method == "POST") {
        return tlog_reply(reader, &method, &headers);
    }

    if path == "/ai/image" && method == "POST" {
        let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let kind = headers.get("content-type").cloned().unwrap_or_default();
        if len > 8 * 1024 * 1024 {
            let mut socket = reader.into_inner();
            return reply(&mut socket, 400, "application/json", br#"{"error":"This image is larger than 8 MB."}"#);
        }
        let mut raw = vec![0u8; len];
        reader.read_exact(&mut raw)?;
        let mut socket = reader.into_inner();
        return match crate::agent::store_image(&raw, &kind) {
            Ok(id) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&serde_json::json!({ "id": id }))?),
            Err(error) => reply(&mut socket, 400, "application/json", &serde_json::to_vec(&serde_json::json!({ "error": error }))?),
        };
    }
    if path == "/ai/image" && method == "GET" {
        let id = query.get("id").map(String::as_str).unwrap_or("");
        let mut socket = reader.into_inner();
        return match crate::agent::image_file(id) {
            Some((bytes, mime)) => reply(&mut socket, 200, mime, &bytes),
            None => reply(&mut socket, 404, "text/plain", b"not found"),
        };
    }

    if path.starts_with("/ai") {
        let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(65_536);
        let mut raw = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut raw)?;
        }
        let body: serde_json::Value = if raw.is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_slice(&raw).unwrap_or(serde_json::json!({}))
        };
        let sample = latest.lock().map(|g| g.clone()).unwrap_or_else(|_| Sample::empty());
        let mut socket = reader.into_inner();
        // A panic inside the model call used to close this socket with no status line.
        // The WebView then reports the key check as "Failed to fetch".
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::agent::route(&method, &path, &query, &body, &sample, &tx)
        }));
        return match outcome {
            Ok(Ok(value)) => {
                let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
                reply(&mut socket, 200, "application/json", &bytes)
            }
            Ok(Err((code, message))) => {
                let bytes = serde_json::to_vec(&serde_json::json!({"ok": false, "message": message})).unwrap_or_default();
                reply(&mut socket, code, "application/json", &bytes)
            }
            Err(_) => {
                let bytes = br#"{"ok":false,"message":"The model request failed."}"#;
                reply(&mut socket, 500, "application/json", bytes)
            }
        };
    }

    if method == "GET" && (path == "/stream" || path.starts_with("/stream")) {
        return sse(reader.into_inner(), latest);
    }

    if method == "POST" && path == "/motor-test" {
        let stop = query.get("stop").is_some_and(|s| s == "1");
        let seq = query.get("seq").and_then(|s| s.parse::<u8>().ok()).unwrap_or(if stop { 1 } else { 0 });
        let percent = if stop { 0.0 } else { query.get("percent").and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0) };
        let seconds = if stop { 0.0 } else { query.get("seconds").and_then(|s| s.parse::<f32>().ok()).unwrap_or(2.0) };
        // `count` > 1: ArduPilot spins that many motors in turn, `seconds` each, starting at `seq`.
        let count = query.get("count").and_then(|s| s.parse::<u8>().ok()).unwrap_or(1).clamp(1, 12);
        let mut socket = reader.into_inner();
        let fits = stop || latest.lock().is_ok_and(|s| crate::link::motor_test_fits(&s, seq, percent, seconds));
        if !fits {
            return reply(&mut socket, 400, "application/json", br#"{"message":"Motor test rejected. Check the vehicle message."}"#);
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::MotorTest { seq, percent, seconds, count, reply: result_tx }).is_err() {
            return reply(&mut socket, 503, "application/json", br#"{"message":"Could not send calibration command"}"#);
        }
        let message = result_rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| "Motor test timed out".into());
        let ok = message == "Motor test started" || message == "Motor test stopped";
        return reply(&mut socket, if ok { 200 } else { 409 }, "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok":ok,"message":message}))?);
    }

    if method == "POST" && path == "/calibrate" {
        let kind = query.get("kind").cloned().unwrap_or_default();
        let mut socket = reader.into_inner();
        if kind != "level" && kind != "gyro" && kind != "baro" && kind != "accel" {
            return reply(&mut socket, 400, "application/json", br#"{"message":"Unsupported calibration"}"#);
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::Calibrate { kind, reply: result_tx }).is_err() {
            return reply(&mut socket, 503, "application/json", br#"{"message":"Could not send calibration command"}"#);
        }
        let message = result_rx.recv_timeout(Duration::from_secs(40))
            .unwrap_or_else(|_| "Calibration timed out; check vehicle messages before retrying".into());
        let ok = message == "Calibration completed";
        return reply(&mut socket, if ok {200} else {409}, "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok":ok,"message":message}))?);
    }

    if method == "POST" && path == "/accel-cal" {
        let action = query.get("action").cloned().unwrap_or_default();
        let mut socket = reader.into_inner();
        if action != "start" && action != "pose" {
            return reply(&mut socket, 400, "application/json", br#"{"message":"Unsupported calibration"}"#);
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::AccelCalCmd { action: action.clone(), reply: result_tx }).is_err() {
            return reply(&mut socket, 503, "application/json", br#"{"message":"Could not send calibration command"}"#);
        }
        let wait = if action == "start" { 50 } else { 8 };
        let message = result_rx.recv_timeout(Duration::from_secs(wait))
            .unwrap_or_else(|_| "Calibration timed out; check vehicle messages before retrying".into());
        let ok = message == "Accelerometer calibration started" || message == "Face accepted";
        return reply(&mut socket, if ok { 200 } else { 409 }, "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok":ok,"message":message}))?);
    }

    if method == "POST" && path == "/compass-mot" {
        let action = query.get("action").cloned().unwrap_or_default();
        let mut socket = reader.into_inner();
        if action != "start" && action != "finish" {
            return reply(&mut socket, 400, "application/json", br#"{"message":"Unsupported calibration"}"#);
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::CompassMot { action, reply: result_tx }).is_err() {
            return reply(&mut socket, 503, "application/json", br#"{"message":"Could not send calibration command"}"#);
        }
        let message = result_rx.recv_timeout(Duration::from_secs(12))
            .unwrap_or_else(|_| "Calibration timed out; check vehicle messages before retrying".into());
        let ok = message == "CompassMot started" || message == "CompassMot finish sent";
        return reply(&mut socket, if ok { 200 } else { 409 }, "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok":ok,"message":message}))?);
    }

    if method == "POST" && path == "/compass-cal" {
        let action = query.get("action").cloned().unwrap_or_default();
        let mut socket = reader.into_inner();
        if action != "start" && action != "cancel" && action != "accept" {
            return reply(&mut socket, 400, "application/json", br#"{"message":"Unsupported calibration"}"#);
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::MagCal { action, reply: result_tx }).is_err() {
            return reply(&mut socket, 503, "application/json", br#"{"message":"Could not send compass calibration"}"#);
        }
        let message = result_rx.recv_timeout(Duration::from_secs(12))
            .unwrap_or_else(|_| "Compass calibration timed out".into());
        let ok = message == "Compass calibration started"
            || message == "Compass calibration cancelled"
            || message == "Compass calibration accepted";
        return reply(&mut socket, if ok { 200 } else { 409 }, "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok":ok,"message":message}))?);
    }

    if method == "GET" && path == "/mission" {
        let mut socket = reader.into_inner();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx.send(Cmd::MissionRead { reply: result_tx }).is_err() {
            return reply(
                &mut socket,
                503,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"ok": false, "message": "No link"}))?,
            );
        }
        let result = result_rx
            .recv_timeout(Duration::from_secs(180))
            .unwrap_or_else(|_| Err("Mission download timed out".into()));
        let (code, body) = match result {
            Ok(items) => (200, serde_json::json!({"ok": true, "items": items})),
            Err(message) => (409, serde_json::json!({"ok": false, "message": message})),
        };
        return reply(&mut socket, code, "application/json", &serde_json::to_vec(&body)?);
    }

    if method == "POST" && path == "/mission" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(131_072);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let mut socket = reader.into_inner();
        let parsed = serde_json::from_slice::<MissionPost>(&body);
        let Ok(parsed) = parsed else {
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"ok": false, "message": "Bad mission"}))?,
            );
        };
        if let Err(message) = mission_items_ok(&parsed.items) {
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"ok": false, "message": message}))?,
            );
        }
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx
            .send(Cmd::Mission {
                items: parsed.items,
                reply: result_tx,
            })
            .is_err()
        {
            return reply(
                &mut socket,
                503,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"ok": false, "message": "No link"}))?,
            );
        }
        let message = result_rx
            .recv_timeout(Duration::from_secs(12))
            .unwrap_or_else(|_| "Mission upload timed out".into());
        let ok = message == "Mission uploaded" || message == "Mission cleared";
        return reply(
            &mut socket,
            if ok { 200 } else { 409 },
            "application/json",
            &serde_json::to_vec(&serde_json::json!({"ok": ok, "message": message}))?,
        );
    }

    if method == "POST" && path == "/guided" {
        let body = read_json_body(&mut reader, &headers, 4_096)?;
        return guided_reply(reader.into_inner(), &latest, &tx, &body);
    }

    // One command, with what the vehicle answered. `/cmd` sends and does not wait.
    if method == "POST" && path == "/command" {
        let body = read_json_body(&mut reader, &headers, 4_096)?;
        let result = command_run(&latest, &tx, body);
        return reply(&mut reader.into_inner(), 200, "application/json", &serde_json::to_vec(&result)?);
    }

    if method == "POST" && path == "/cmd" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        if let Ok(Cmd::Mode { mode }) = serde_json::from_slice::<Cmd>(&body) {
            return set_mode_reply(reader.into_inner(), &latest, &tx, &mode);
        }
        if let Ok(Cmd::Param { ref name, value }) = serde_json::from_slice::<Cmd>(&body) {
            if let Some(reason) = crate::link::storage_wipe_reason(name, value) {
                let mut socket = reader.into_inner();
                return reply(
                    &mut socket,
                    409,
                    "application/json",
                    &serde_json::to_vec(&serde_json::json!({ "error": reason }))?,
                );
            }
        }
        let status = match serde_json::from_slice::<Cmd>(&body) {
            Ok(cmd) => {
                let _ = tx.send(cmd);
                "HTTP/1.1 204 No Content"
            }
            Err(_) => "HTTP/1.1 400 Bad Request",
        };
        let mut socket = reader.into_inner();
        socket.write_all(format!("{status}\r\n{CORS}Connection: close\r\n\r\n").as_bytes())?;
        return Ok(());
    }

    // Board sync with the account (board_sync.rs). Nothing here talks to a vehicle.
    // A saved board made from a stored log: GET previews it for the form, POST makes it.
    if path == "/boards/from-log" {
        let body = if method == "POST" { read_json_body(&mut reader, &headers, 65_536)? } else { serde_json::Value::Null };
        let mut socket = reader.into_inner();
        let value = if method == "POST" {
            let comment = body["comment"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let profile = body.get("profile").filter(|p| p.is_object());
            crate::dflog::board_from_log(body["log"].as_str().unwrap_or(""), comment, profile)
        } else {
            crate::dflog::board_from_log_preview(query.get("log").map(String::as_str).unwrap_or(""))
        };
        let status = if value["ok"].as_bool() == Some(true) || method == "GET" { 200 } else { 400 };
        return reply(&mut socket, status, "application/json", &serde_json::to_vec(&value)?);
    }
    if path == "/boards/cloud" || path.starts_with("/boards/cloud/") {
        let body = if method == "POST" { read_json_body(&mut reader, &headers, 65_536)? } else { serde_json::Value::Null };
        let mut socket = reader.into_inner();
        let result: Result<serde_json::Value, String> = match (method.as_str(), path.as_str()) {
            ("GET", "/boards/cloud") => Ok(crate::board_sync::state()),
            ("POST", "/boards/cloud/settings") => match body["enabled"].as_bool() {
                Some(on) => crate::board_sync::set_enabled(on),
                None => Err("enabled must be true or false".into()),
            },
            // Offline or signed out is not a failure here: the state carries the reason.
            ("POST", "/boards/cloud/sync") => {
                let _ = crate::board_sync::sync();
                Ok(crate::board_sync::state())
            }
            ("POST", "/boards/cloud/remove") => crate::board_sync::remove(body["key"].as_str().unwrap_or("")),
            _ => Err("not found".into()),
        };
        return match result {
            Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
            Err(error) => reply(&mut socket, 400, "application/json", &serde_json::to_vec(&serde_json::json!({ "error": error }))?),
        };
    }

    if path.starts_with("/logs/") && matches!(path.as_str(), "/logs/local" | "/logs/scan" | "/logs/findings" | "/logs/note" | "/logs/delete" | "/logs/share" | "/logs/reveal-shared" | "/logs/send-shared")
        || path == "/logs/cloud" || path.starts_with("/logs/cloud/")
    {
        let body = if method == "POST" { read_json_body(&mut reader, &headers, 1_048_576)? } else { serde_json::Value::Null };
        let mut socket = reader.into_inner();
        let result: Result<serde_json::Value, String> = match (method.as_str(), path.as_str()) {
            ("GET", "/logs/local") => Ok(crate::dflog::local_logs()),
            ("GET", "/logs/scan") => {
                let id = query.get("id").map(String::as_str).unwrap_or("");
                let scanned = crate::dflog::scan_log(id);
                if scanned["ok"].as_bool() == Some(true) { Ok(scanned) } else { Err(scanned["error"].as_str().unwrap_or("Could not read the log").to_string()) }
            }
            // The local log tools' findings of one stored log, with each call's numbers. Not computed here.
            ("GET", "/logs/findings") => crate::dflog::findings_detail(query.get("id").map(String::as_str).unwrap_or(""), false)
                .ok_or_else(|| "The log tools have not run on this log yet".to_string()),
            ("POST", "/logs/note") => {
                let hash = body["hash"].as_str().unwrap_or("");
                let board = body["board"].as_str().unwrap_or("");
                let onboard = body["onboard_id"].as_i64();
                let bytes = body["bytes"].as_i64().unwrap_or(0);
                crate::db::set_log_note(hash, board, onboard, bytes, body["star"].as_bool(), body["note"].as_str()).inspect(|saved| {
                    crate::cloud::push_note(
                        hash,
                        saved["star"].as_bool().unwrap_or(false),
                        saved["note"].as_str().unwrap_or(""),
                        saved["updated_at"].as_i64().unwrap_or(0),
                        board,
                        onboard,
                        bytes,
                    );
                })
            }
            ("POST", "/logs/delete") => {
                let ids: Vec<String> = body["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                Ok(crate::dflog::delete_logs(&ids))
            }
            ("POST", "/logs/share") => {
                let ids: Vec<String> = body["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                crate::dflog::share_logs(&ids, &body)
            }
            ("POST", "/logs/send-shared") => crate::dflog::send_shared(body["path"].as_str().unwrap_or(""), body["title"].as_str().unwrap_or("")).map(|()| serde_json::json!({ "ok": true })),
            ("POST", "/logs/reveal-shared") => crate::dflog::reveal_shared(body["path"].as_str().unwrap_or("")).map(|()| serde_json::json!({ "ok": true })),
            ("GET", "/logs/cloud") => Ok(crate::cloud::state()),
            ("GET", "/logs/cloud/progress") => Ok(serde_json::json!({ "progress": crate::cloud::progress() })),
            ("POST", "/logs/cloud/settings") => crate::cloud::set_mode(body["mode"].as_str().unwrap_or("")),
            ("POST", "/logs/cloud/upload") => crate::cloud::upload(body["id"].as_str().unwrap_or("")),
            ("POST", "/logs/cloud/download") => crate::cloud::download(body["hash"].as_str().unwrap_or("")).map(|id| serde_json::json!({ "ok": true, "id": id })),
            ("POST", "/logs/cloud/remove") => crate::cloud::remove(body["hash"].as_str().unwrap_or("")),
            _ => Err("not found".into()),
        };
        return match result {
            Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
            Err(error) => reply(&mut socket, 400, "application/json", &serde_json::to_vec(&serde_json::json!({ "error": error }))?),
        };
    }
    if method == "POST" && path == "/logs/cancel" {
        tx.send(Cmd::LogCancel)
            .map_err(|_| std::io::Error::other("link stopped"))?;
        let mut socket = reader.into_inner();
        return reply(&mut socket, 204, "text/plain", b"");
    }
    if method == "POST" && path == "/logs/import" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        if len == 0 || len > 512 * 1024 * 1024 {
            let mut socket = reader.into_inner();
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": if len == 0 { "The file is empty." } else { "This log is larger than 512 MB." } }))?,
            );
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        let mut socket = reader.into_inner();
        let original = query.get("name").map(String::as_str).unwrap_or("");
        return match crate::dflog::import_log(&body, original) {
            Ok(value) => {
                // Read at once, as a downloaded log is: the assistant's log list then has its armed time and the flight
                // before it, also when the Logs table was never opened.
                if let Some(id) = value["id"].as_str().map(str::to_string) {
                    std::thread::spawn(move || crate::dflog::scan_unread_log(&id));
                }
                reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?)
            }
            Err(error) => reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
            ),
        };
    }
    if method == "POST" && path == "/firmware-library/import" {
        let vehicle = query.get("vehicle").map(String::as_str).unwrap_or("");
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        if len == 0 || len > 16 * 1024 * 1024 {
            let mut socket = reader.into_inner();
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": if len == 0 { "The file is empty." } else { "This firmware file is larger than 16 MB." }
                }))?,
            );
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        let mut socket = reader.into_inner();
        return match crate::firmware::import_local(&body, vehicle) {
            Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
            Err(error) => reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
            ),
        };
    }
    if method == "POST" && path == "/logs/reveal" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(4_096);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let id = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value.get("id").and_then(serde_json::Value::as_str).map(str::to_string))
            .unwrap_or_default();
        let mut socket = reader.into_inner();
        return match crate::dflog::reveal(&id) {
            Ok(()) => reply(&mut socket, 204, "text/plain", b""),
            Err(error) => reply(
                &mut socket,
                404,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
            ),
        };
    }
    if method == "POST" && path == "/logs/magfit" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or(serde_json::json!({}));
        let id = args.get("file").or_else(|| args.get("id")).and_then(|v| v.as_str()).unwrap_or("");
        let compass = args.get("compass").and_then(|v| v.as_u64().map(|n| n as usize));
        let fit_type = args.get("fit_type").and_then(|v| v.as_str());
        let motor_comp = args.get("motor_comp").and_then(|v| v.as_str());
        let check_orientation = args.get("check_orientation").and_then(|v| v.as_bool());
        let start_us = args.get("start_us").and_then(|v| v.as_u64());
        let end_us = args.get("end_us").and_then(|v| v.as_u64());
        let lat = args.get("lat").and_then(|v| v.as_f64())
            .or_else(|| args.get("latitude").and_then(|v| v.as_f64()));
        let lon = args.get("lon").and_then(|v| v.as_f64())
            .or_else(|| args.get("longitude").and_then(|v| v.as_f64()))
            .or_else(|| args.get("lng").and_then(|v| v.as_f64()));
        let res = crate::dflog::magfit(id, compass, fit_type, motor_comp, check_orientation, start_us, end_us, lat, lon);
        let mut socket = reader.into_inner();
        let bytes = serde_json::to_vec(&res)?;
        return reply(&mut socket, 200, "application/json", &bytes);
    }
    if method == "POST" && path == "/logs/filter_review" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or(serde_json::json!({}));
        let id = args.get("file").or_else(|| args.get("id")).and_then(|v| v.as_str()).unwrap_or("");
        let start_us = args.get("start_us").and_then(|v| v.as_u64());
        let end_us = args.get("end_us").and_then(|v| v.as_u64());
        let res = crate::dflog::filter_review(id, start_us, end_us);
        let mut socket = reader.into_inner();
        let bytes = serde_json::to_vec(&res)?;
        return reply(&mut socket, 200, "application/json", &bytes);
    }
    if method == "POST" && path == "/logs/audit" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or(serde_json::json!({}));
        let id = args.get("file").or_else(|| args.get("id")).and_then(|v| v.as_str()).unwrap_or("");
        let res = crate::dflog::audit(id);
        let mut socket = reader.into_inner();
        let bytes = serde_json::to_vec(&res)?;
        return reply(&mut socket, 200, "application/json", &bytes);
    }
    if method == "POST" && path == "/logs/motor_balance" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or(serde_json::json!({}));
        let id = args.get("file").or_else(|| args.get("id")).and_then(|v| v.as_str()).unwrap_or("");
        let start_us = args.get("start_us").and_then(|v| v.as_u64());
        let end_us = args.get("end_us").and_then(|v| v.as_u64());
        let res = crate::dflog::motor_balance(id, start_us, end_us);
        let mut socket = reader.into_inner();
        let bytes = serde_json::to_vec(&res)?;
        return reply(&mut socket, 200, "application/json", &bytes);
    }
    if method == "POST" && path == "/logs/pid_review" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or(serde_json::json!({}));
        let id = args.get("file").or_else(|| args.get("id")).and_then(|v| v.as_str()).unwrap_or("");
        let axis = args.get("axis").and_then(|v| v.as_str());
        let start_us = args.get("start_us").and_then(|v| v.as_u64());
        let end_us = args.get("end_us").and_then(|v| v.as_u64());
        let res = crate::dflog::pid_review(id, axis, start_us, end_us);
        let mut socket = reader.into_inner();
        let bytes = serde_json::to_vec(&res)?;
        return reply(&mut socket, 200, "application/json", &bytes);
    }
    if method == "POST" && path == "/logs/erase" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let confirmed = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value.get("confirm").and_then(serde_json::Value::as_bool))
            .unwrap_or(false);
        let mut socket = reader.into_inner();
        return erase_logs_reply(&mut socket, &latest, &tx, confirmed);
    }

    if method == "POST" && path == "/firmware/flash" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args: serde_json::Value = match serde_json::from_slice::<serde_json::Value>(&body) {
            Ok(value) if value.is_object() => value,
            _ => {
                let mut socket = reader.into_inner();
                return reply(
                    &mut socket,
                    400,
                    "application/json",
                    br#"{\"error\":\"Invalid firmware request\"}"#,
                );
            }
        };
        let mut socket = reader.into_inner();
        return flash_reply(&mut socket, &latest, &tx, &args);
    }

    if method == "POST" && path == "/firmware-library/comment" {
        let len = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args: serde_json::Value = match serde_json::from_slice::<serde_json::Value>(&body) {
            Ok(value) if value.is_object() => value,
            _ => {
                let mut socket = reader.into_inner();
                return reply(
                    &mut socket,
                    400,
                    "application/json",
                    br#"{\"error\":\"Invalid catalog comment\"}"#,
                );
            }
        };
        let comment = args
            .get("comment")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let result = match args
            .get("controller_key")
            .and_then(serde_json::Value::as_str)
        {
            Some(key) => crate::db::set_controller_comment(key, comment).inspect(|_| crate::board_sync::poke(2)),
            None => match args.get("artifact_id").and_then(serde_json::Value::as_str) {
                Some(id) => crate::db::set_firmware_comment(id, comment),
                None => Err("controller_key or artifact_id is required".into()),
            },
        };
        let mut socket = reader.into_inner();
        return match result {
            Ok(value) => reply(
                &mut socket,
                200,
                "application/json",
                &serde_json::to_vec(&value)?,
            ),
            Err(error) => reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": error}))?,
            ),
        };
    }

    if method == "POST" && path == "/firmware-library/profile" {
        let len = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0)
            .min(32_768);
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body)?;
        }
        let args: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
        let result = match args.get("controller_key").and_then(serde_json::Value::as_str) {
            Some(key) => crate::db::set_controller_profile(
                key,
                args.get("profile").unwrap_or(&serde_json::Value::Null),
                args.get("comment").and_then(serde_json::Value::as_str),
            )
            .inspect(|_| crate::board_sync::poke(2)),
            None => Err("controller_key is required".into()),
        };
        let mut socket = reader.into_inner();
        return match result {
            Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
            Err(error) => reply(&mut socket, 400, "application/json", &serde_json::to_vec(&serde_json::json!({"error": error}))?),
        };
    }

    if method == "POST" && path == "/params/restore" {
        let len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        if len == 0 || len > 1024 * 1024 {
            let mut socket = reader.into_inner();
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": if len == 0 { "The file is empty." } else { "This parameter file is larger than 1 MB." }
                }))?,
            );
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        let mut socket = reader.into_inner();
        let text = match String::from_utf8(body) {
            Ok(text) => text,
            Err(_) => {
                return reply(
                    &mut socket,
                    400,
                    "application/json",
                    &serde_json::to_vec(&serde_json::json!({"error": "This file is not a parameter backup"}))?,
                );
            }
        };
        let values = match crate::link::parse_param_file(&text) {
            Ok(values) => values,
            Err(error) => {
                return reply(
                    &mut socket,
                    400,
                    "application/json",
                    &serde_json::to_vec(&serde_json::json!({"error": error}))?,
                );
            }
        };
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if tx
            .send(crate::link::Cmd::ParamsRestore {
                values,
                reply: result_tx,
            })
            .is_err()
        {
            return reply(
                &mut socket,
                503,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": "Could not restore parameters"}))?,
            );
        }
        return match result_rx.recv_timeout(Duration::from_secs(20 * 60)) {
            Ok(Ok(report)) => reply(
                &mut socket,
                200,
                "application/json",
                &serde_json::to_vec(&report)?,
            ),
            Ok(Err(error)) => reply(
                &mut socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": error}))?,
            ),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => reply(
                &mut socket,
                503,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": "Restore timed out"}))?,
            ),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => reply(
                &mut socket,
                503,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": "Could not restore parameters"}))?,
            ),
        };
    }

    let mut socket = reader.into_inner();
    if method == "GET" && path == "/app" {
        let refresh = query
            .get("refresh")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let mut status = crate::app::status(refresh);
        status["update"] = crate::update::status();
        let json = serde_json::to_vec(&status).unwrap_or_else(|_| b"{}".to_vec());
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }
    if method == "POST" && path == "/app/update" {
        let started = crate::update::start();
        let json = serde_json::to_vec(&crate::update::status()).unwrap_or_else(|_| b"{}".to_vec());
        reply(&mut socket, if started { 202 } else { 409 }, "application/json", &json)?;
        return Ok(());
    }
    if method == "GET" && (path == "/" || path == "/health") {
        reply(&mut socket, 200, "text/plain", b"ArduLoops\n")?;
        return Ok(());
    }
    if method == "GET" && path == "/mcp.json" {
        reply(&mut socket, 200, "application/json", &mcp_cursor_config())?;
        return Ok(());
    }
    if method == "GET" && path == "/ports" {
        let json = serde_json::to_vec(&crate::ports::list()).unwrap_or_else(|_| b"[]".to_vec());
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }
    if method == "GET" && path == "/state" {
        let json = {
            let g = latest
                .lock()
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "lock"))?;
            serde_json::to_vec(&state_view(&g)).unwrap_or_else(|_| b"{}".to_vec())
        };
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }
    if method == "GET" && path == "/sitl/launch" {
        let json = serde_json::to_vec(&crate::sitl::last_launch()).unwrap_or_else(|_| b"null".to_vec());
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }
    if method == "GET" && path == "/boards" {
        let linked = latest.lock().map(|g| if g.ok { g.boot_uid.clone() } else { String::new() }).unwrap_or_default();
        let body = crate::board_sync::boards(&linked).unwrap_or_else(|error| serde_json::json!({ "boards": [], "error": error }));
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&body)?);
    }
    if method == "GET" && path == "/boards/chats" {
        let key = query.get("key").cloned().unwrap_or_default();
        let body = crate::db::board_chats(&key).unwrap_or_else(|error| serde_json::json!({ "error": error }));
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&body)?);
    }
    if method == "GET" && path == "/boards/params" {
        let key = query.get("key").cloned().unwrap_or_default();
        let body = crate::board_sync::board_params(&key).unwrap_or_else(|error| serde_json::json!({ "error": error }));
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&body)?);
    }
    if method == "GET" && path == "/logs" {
        let refresh = query
            .get("refresh")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        return logs_reply(&mut socket, &latest, &tx, refresh);
    }
    if method == "GET" && path == "/logs/brief" {
        let Some(id) = query.get("id").and_then(|value| value.parse::<u16>().ok()) else {
            return reply(
                &mut socket,
                400,
                "application/json",
                br#"{"error":"id is required"}"#,
            );
        };
        return log_brief_reply(&mut socket, &latest, &tx, id);
    }
    if method == "GET" && path == "/logs/download" {
        let Some(id) = query.get("id").and_then(|value| value.parse::<u16>().ok()) else {
            return reply(
                &mut socket,
                400,
                "application/json",
                br#"{\"error\":\"id is required\"}"#,
            );
        };
        let timeout_s = query
            .get("timeout_s")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(120)
            .clamp(5, 3_600);
        // The assistant's turn that asked for the log, when one did: only its Stop ends this wait.
        let turn = query.get("turn").and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
        return download_log_reply(&mut socket, &latest, &tx, id, timeout_s, turn);
    }
    if method == "GET" && path == "/flow" {
        let after = query.get("since").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let (seq, rows) = crate::link::flow::since(after);
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&serde_json::json!({"seq": seq, "rows": rows}))?);
    }

    if method == "GET" && path == "/diagnostics" {
        let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        let body = serde_json::json!({"state": state_view(&g), "telemetry": g.telemetry,
            "events": g.events, "params": param_download(&g)});
        reply(
            &mut socket,
            200,
            "application/json",
            &serde_json::to_vec(&body)?,
        )?;
        return Ok(());
    }
    if method == "GET" && path == "/firmware-library" {
        let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        match crate::db::library(&g) {
            Ok(body) => reply(
                &mut socket,
                200,
                "application/json",
                &serde_json::to_vec(&body)?,
            )?,
            Err(error) => reply(
                &mut socket,
                500,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": error}))?,
            )?,
        }
        return Ok(());
    }
    if method == "GET" && path == "/board-doc" {
        // Copy the sample: the download must not hold the lock.
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?.clone();
        let body = crate::board_doc::board_doc(&sample, query.get("refresh").is_some_and(|v| v == "1"));
        reply(&mut socket, 200, "application/json", &serde_json::to_vec(&body)?)?;
        return Ok(());
    }
    if method == "GET" && path == "/board-doc/file" {
        let board = query.get("board").cloned().unwrap_or_default();
        let file = query.get("path").cloned().unwrap_or_default();
        match crate::board_doc::board_file(&board, &file) {
            Some((bytes, ctype)) => reply(&mut socket, 200, ctype, &bytes)?,
            None => reply(&mut socket, 404, "text/plain", b"not found")?,
        }
        return Ok(());
    }
    if method == "GET" && path == "/param-meta" {
        let kind = query.get("vehicle").map(String::as_str).unwrap_or("copter");
        let body = crate::research::param_index(kind);
        reply(&mut socket, 200, "application/json", &body)?;
        return Ok(());
    }
    if method == "GET" && path == "/param" {
        let name = query.get("name").cloned().unwrap_or_default();
        if name.is_empty() {
            reply(&mut socket, 400, "application/json", br#"{"error":"name"}"#)?;
            return Ok(());
        }
        let fresh = query
            .get("fresh")
            .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if !fresh {
            if let Some(json) = param_json(&latest, &name) {
                reply(&mut socket, 200, "application/json", &json)?;
                return Ok(());
            }
        }
        let started = now();
        for _ in 0..3 {
            let _ = tx.send(Cmd::ParamRead { name: name.clone() });
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(50));
                let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
                if g.param_received.get(&name).is_some_and(|t| *t >= started) {
                    let body = serde_json::json!({"name": name, "value": g.params.get(&name),
                        "found": true, "received_at": g.param_received.get(&name), "source": "vehicle"});
                    reply(
                        &mut socket,
                        200,
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )?;
                    return Ok(());
                }
            }
        }
        let body = serde_json::json!({ "name": name, "found": false, "reason": "no_response", "attempts": 3 });
        reply(
            &mut socket,
            404,
            "application/json",
            &serde_json::to_vec(&body).unwrap_or_default(),
        )?;
        return Ok(());
    }
    if method == "GET" && path == "/params" {
        let glob = query.get("glob").cloned().unwrap_or_else(|| "*".into());
        let json = {
            let g = latest
                .lock()
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "lock"))?;
            let mut out = serde_json::Map::new();
            for (k, v) in &g.params {
                if glob_match(&glob, k) {
                    out.insert(k.clone(), serde_json::json!(v));
                }
            }
            serde_json::to_vec(&out).unwrap_or_else(|_| b"{}".to_vec())
        };
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }
    if method == "GET" && path == "/statustext" {
        let n = query
            .get("n")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(10)
            .clamp(1, 256);
        let json = {
            let g = latest
                .lock()
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "lock"))?;
            let slice: Vec<&String> = g.texts.iter().take(n).collect();
            serde_json::to_vec(&slice).unwrap_or_else(|_| b"[]".to_vec())
        };
        reply(&mut socket, 200, "application/json", &json)?;
        return Ok(());
    }

    socket.write_all(format!("HTTP/1.1 404 Not Found\r\n{CORS}\r\n").as_bytes())?;
    Ok(())
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn mode_outcome(s: &Sample, mode: &str, started: f64) -> Option<serde_json::Value> {
    if s.ok && s.mode == mode && s.heartbeat_at >= started {
        return Some(serde_json::json!({"ok": true, "mode": mode, "confirmed_by": "HEARTBEAT"}));
    }
    for event in &s.events {
        if event["message"] == "COMMAND_ACK"
            && event["received_at"].as_f64().unwrap_or(0.0) >= started
            && event["data"]["command"] == "MAV_CMD_DO_SET_MODE"
        {
            let result = event["data"]["result"].as_str().unwrap_or("");
            if result != "MAV_RESULT_ACCEPTED" && result != "MAV_RESULT_IN_PROGRESS" {
                return Some(serde_json::json!({"ok": false, "requested_mode": mode,
                    "actual_mode": s.mode, "ack": event, "texts": s.texts}));
            }
        }
    }
    None
}

fn set_mode_reply(
    mut socket: TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    mode: &str,
) -> std::io::Result<()> {
    let mode = mode.trim().to_ascii_uppercase();
    let started = now();
    {
        let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if !g.ok || started - g.heartbeat_at > 3.0 || mode_number(&g, &mode).is_none() {
            let body = serde_json::json!({"ok": false, "error": "No fresh vehicle heartbeat or unsupported mode", "mode": mode});
            return reply(
                &mut socket,
                400,
                "application/json",
                &serde_json::to_vec(&body)?,
            );
        }
    }
    tx.send(Cmd::Mode { mode: mode.clone() })
        .map_err(|_| std::io::Error::other("link stopped"))?;
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(50));
        let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if let Some(body) = mode_outcome(&g, &mode, started) {
            let code = if body["ok"] == true { 200 } else { 409 };
            return reply(
                &mut socket,
                code,
                "application/json",
                &serde_json::to_vec(&body)?,
            );
        }
    }
    let g = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
    let body = serde_json::json!({"ok": false, "error": "Mode not confirmed before timeout",
        "requested_mode": mode, "actual_mode": g.mode, "texts": g.texts});
    reply(
        &mut socket,
        409,
        "application/json",
        &serde_json::to_vec(&body)?,
    )
}

/// One order from the map's menu against the vehicle's state: `{"action": …}` with `lat`, `lon`, `alt`
/// (metres above home, not needed for a rover), `ms` or `seq`. A goto on the ground is refused here: ArduCopter
/// accepts it and stays put.
fn guided_ask(body: &serde_json::Value, s: &Sample, at: f64) -> Result<GuidedOrder, &'static str> {
    if !s.ok || at - s.heartbeat_at > 3.0 {
        return Err("No link");
    }
    let number = |key: &str, lo: f64, hi: f64| body[key].as_f64().filter(|v| (lo..=hi).contains(v));
    let alt = || number("alt", 1.0, 1000.0).map(|v| v as f32).ok_or("Bad altitude");
    let place = || number("lat", -90.0, 90.0).zip(number("lon", -180.0, 180.0)).ok_or("Bad position");
    let rover = s.frame == "rover";
    let in_the_air = || match s.flying {
        // A rover drives where a copter would have to fly first; disarmed it takes the order and stays.
        _ if rover => if s.armed { Ok(()) } else { Err("Arm the vehicle first.") },
        Some(false) => Err("The vehicle is on the ground."),
        _ => Ok(()),
    };
    match body["action"].as_str() {
        Some("goto") => {
            // ArduRover reads the height of a reposition and does nothing with it.
            let ((lat, lon), alt) = (place()?, if rover { 0.0 } else { alt()? });
            in_the_air()?;
            Ok(GuidedOrder::Goto { lat, lon, alt })
        }
        Some("takeoff") => {
            let alt = alt()?;
            if s.frame != "copter" {
                return Err("Only a copter takes off this way.");
            }
            if !s.armed {
                return Err("Arm the vehicle first.");
            }
            if s.flying == Some(true) {
                return Err("The vehicle is already flying.");
            }
            Ok(GuidedOrder::Takeoff { alt })
        }
        Some("speed") => {
            let ms = number("ms", if rover { 0.1 } else { 0.5 }, 100.0).ok_or("Bad speed")? as f32;
            Ok(GuidedOrder::Speed { ms, air: s.frame == "plane" })
        }
        Some("look") => place().map(|(lat, lon)| GuidedOrder::Look { lat, lon }),
        Some("look_off") => Ok(GuidedOrder::LookOff),
        Some("home") => {
            let (lat, lon) = place()?;
            // The height stays: the map does not know the ground's, and altitudes count from home.
            let amsl = s.home_alt_m.ok_or("The vehicle has no home yet.")? as f32;
            Ok(GuidedOrder::Home { lat, lon, amsl })
        }
        Some("photo") => Ok(GuidedOrder::Photo),
        Some("mission_from") => {
            let seq = number("seq", 1.0, 32_766.0).ok_or("Bad request")? as u16;
            in_the_air()?;
            Ok(GuidedOrder::MissionItem { seq })
        }
        _ => Err("Bad request"),
    }
}

/// The final COMMAND_ACK for a command since `started`: true when accepted.
fn ack_since(s: &Sample, command: &str, started: f64) -> Option<bool> {
    s.events
        .iter()
        .filter(|e| e["message"] == "COMMAND_ACK" && e["received_at"].as_f64().unwrap_or(0.0) >= started && e["data"]["command"] == command)
        .find_map(|e| match e["data"]["result"].as_str() {
            Some("MAV_RESULT_IN_PROGRESS") | None => None,
            Some(result) => Some(result == "MAV_RESULT_ACCEPTED"),
        })
}

/// The vehicle's answer to a command by its number since `started`, such as `ACCEPTED`: the final one, else `IN_PROGRESS`.
fn ack_name(s: &Sample, command: u16, started: f64) -> Option<String> {
    let names: Vec<&str> = s
        .events
        .iter()
        .filter(|e| e["message"] == "COMMAND_ACK" && e["received_at"].as_f64().unwrap_or(0.0) >= started && e["data"]["command_id"] == command)
        .filter_map(|e| e["data"]["result"].as_str())
        .map(|name| name.trim_start_matches("MAV_RESULT_"))
        .collect();
    names.iter().find(|name| **name != "IN_PROGRESS").or(names.first()).map(|name| name.to_string())
}

/// Sends one command and waits up to 2 s for the vehicle's answer. `ack` is null when none came.
fn command_run(latest: &Mutex<Sample>, tx: &Sender<Cmd>, body: serde_json::Value) -> serde_json::Value {
    let failed = |error: &str| serde_json::json!({ "ok": false, "error": error });
    let cmd = serde_json::from_value::<Cmd>(body);
    let id = match &cmd {
        Ok(Cmd::CommandLong { command, param1, .. } | Cmd::CommandInt { command, param1, .. }) if sendable(*command, *param1).is_some() => *command,
        Ok(Cmd::CommandLong { .. } | Cmd::CommandInt { .. }) => return failed("ArduLoops cannot send this command"),
        _ => return failed("Bad request"),
    };
    let started = now();
    if !latest.lock().is_ok_and(|s| s.ok && started - s.heartbeat_at <= 3.0) {
        return failed("No vehicle is on the link");
    }
    if !cmd.is_ok_and(|cmd| tx.send(cmd).is_ok()) {
        return failed("No link");
    }
    let mut ack = None;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(50));
        ack = latest.lock().ok().and_then(|s| ack_name(&s, id, started));
        if ack.as_deref().is_some_and(|name| name != "IN_PROGRESS") {
            break;
        }
    }
    match ack.as_deref() {
        Some("ACCEPTED" | "IN_PROGRESS") | None => serde_json::json!({ "ok": true, "ack": ack }),
        Some(name) => serde_json::json!({ "ok": false, "ack": name, "error": format!("The vehicle refused the command: {name}") }),
    }
}

/// Warnings and errors among the status texts, newest first, as one line. A message over 50 characters comes in pieces, so a full
/// piece runs into the next one; `texts` rows start with the severity and lose a piece's last space.
fn join_texts(newest_first: &[&str]) -> Option<String> {
    let mut out = String::new();
    let mut full = 0;
    // Information lines tell of something else, such as the order before this one.
    for row in newest_first.iter().rev().filter(|row| !row.starts_with("INFO ") && !row.starts_with("DEBUG ")) {
        let body = row.split_once(' ').map_or(*row, |(severity, body)| if severity.chars().all(|c| c.is_ascii_uppercase()) { body } else { row });
        if !out.is_empty() {
            out.push_str(match full {
                50 => "",
                49 => " ",
                _ => " · ",
            });
        }
        out.push_str(body);
        full = body.len();
    }
    (!out.is_empty()).then_some(out)
}

fn guided_reply(
    mut socket: TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    body: &serde_json::Value,
) -> std::io::Result<()> {
    let result = guided_run(latest, tx, body);
    let (code, body) = match result {
        Ok(()) => (200, serde_json::json!({"ok": true})),
        Err((message, text)) => (409, serde_json::json!({"ok": false, "message": message, "text": text})),
    };
    reply(&mut socket, code, "application/json", &serde_json::to_vec(&body)?)
}

/// The error is our reason, then what the vehicle itself said about it, when it said anything.
fn guided_run(latest: &Mutex<Sample>, tx: &Sender<Cmd>, body: &serde_json::Value) -> Result<(), (String, Option<String>)> {
    let plain = |message: &str| (message.to_string(), None);
    let look = || latest.lock().map_err(|_| plain("No link"));
    let (order, mode, resumes, said) = {
        let s = look()?;
        let resumes = s.params.get("MIS_RESTART").is_some_and(|v| *v < 0.5);
        (guided_ask(body, &s, now()).map_err(plain)?, s.mode.clone(), resumes, s.texts.first().cloned())
    };
    let refused = |message: &str| {
        // The reason comes as a STATUSTEXT beside the answer.
        std::thread::sleep(Duration::from_millis(400));
        let text = latest.lock().ok().and_then(|s| {
            let fresh: Vec<&str> = s.texts.iter().take_while(|text| Some(*text) != said.as_ref()).map(String::as_str).collect();
            join_texts(&fresh)
        });
        (message.to_string(), text)
    };
    let enter = |wanted: &str, refusal: &str, silence: &str| {
        let started = now();
        tx.send(Cmd::Mode { mode: wanted.into() }).map_err(|_| plain("No link"))?;
        for _ in 0..80 {
            std::thread::sleep(Duration::from_millis(50));
            let outcome = mode_outcome(&*look()?, wanted, started);
            match outcome {
                Some(outcome) if outcome["ok"] == true => return Ok(()),
                Some(_) => return Err(refused(refusal)),
                None => {}
            }
        }
        Err(refused(silence))
    };
    let command = format!("{:?}", crate::link::guided_command(0, 0, order).command);
    // The same order again changes nothing, so a lost packet is repeated. A takeoff is sent once:
    // repeated in the air it is refused, and that would read as a failure. A photo would be two.
    let tries = if matches!(order, GuidedOrder::Takeoff { .. } | GuidedOrder::Photo) { 1 } else { 3 };
    let give = || {
        let started = now();
        for _ in 0..tries {
            tx.send(Cmd::Guided(order)).map_err(|_| plain("No link"))?;
            for _ in 0..(90 / tries) {
                std::thread::sleep(Duration::from_millis(50));
                let answer = ack_since(&*look()?, &command, started);
                match answer {
                    Some(true) => return Ok(()),
                    Some(false) => return Err(refused("The vehicle refused the command.")),
                    None => {}
                }
            }
        }
        Err(refused("The vehicle did not confirm the command."))
    };
    match order {
        // A takeoff is taken only in GUIDED; a reposition enters it by itself.
        GuidedOrder::Takeoff { .. } if mode != "GUIDED" => {
            enter("GUIDED", "The vehicle refused GUIDED.", "The vehicle did not enter GUIDED.")?;
            give()
        }
        // AUTO resumes at the current item, so it is set first. With MIS_RESTART, AUTO goes back to
        // the first item on entry, and the item is set after it.
        GuidedOrder::MissionItem { .. } if mode != "AUTO" => {
            let auto = || enter("AUTO", "The vehicle refused AUTO.", "The vehicle did not enter AUTO.");
            if resumes {
                give()?;
                auto()
            } else {
                auto()?;
                give()
            }
        }
        _ => give(),
    }
}

fn bootloader_allowed(s: &Sample, at: f64) -> bool {
    s.ok && !s.armed && at - s.heartbeat_at <= 3.0
}

fn logs_allowed(s: &Sample, at: f64) -> bool {
    bootloader_allowed(s, at)
}

fn logs_reply(
    socket: &mut TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    refresh: bool,
) -> std::io::Result<()> {
    let started = now();
    {
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if !logs_allowed(&sample, started) {
            return reply(
                socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": "A fresh disarmed vehicle heartbeat is required before accessing DataFlash logs"
                }))?,
            );
        }
    }
    if refresh {
        tx.send(Cmd::LogList)
            .map_err(|_| std::io::Error::other("link stopped"))?;
    }
    for _ in 0..160 {
        std::thread::sleep(Duration::from_millis(50));
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        let ready = sample
            .log_list_expected
            .is_some_and(|expected| expected == 0 || sample.logs.len() >= expected as usize);
        if ready && (!refresh || sample.log_list_at >= started) {
            let body = serde_json::json!({
                "logs": sample.logs,
                "count": sample.log_list_expected.unwrap_or(0),
                "updated_at": sample.log_list_at,
            });
            drop(sample);
            let _ = tx.send(Cmd::LogEnd);
            return reply(socket, 200, "application/json", &serde_json::to_vec(&body)?);
        }
    }
    let _ = tx.send(Cmd::LogEnd);
    reply(
        socket,
        409,
        "application/json",
        &serde_json::to_vec(&serde_json::json!({
            "error": "The vehicle did not return a complete DataFlash log list before timeout"
        }))?,
    )
}

/// The board's list entry for `id`. When the list lacks it (none read since the link came up, or
/// one read again by the Logs tab right then), the list is asked for once before the id counts as
/// unknown. Err holds the list the board gave then.
fn listed_log(latest: &Mutex<Sample>, tx: &Sender<Cmd>, id: u16) -> std::io::Result<Result<OnboardLog, Vec<OnboardLog>>> {
    let started = now();
    {
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if let Some(entry) = sample.logs.iter().find(|log| log.id == id) {
            return Ok(Ok(entry.clone()));
        }
    }
    tx.send(Cmd::LogList).map_err(|_| std::io::Error::other("link stopped"))?;
    for _ in 0..160 {
        std::thread::sleep(Duration::from_millis(50));
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        let ready = sample.log_list_expected.is_some_and(|expected| expected == 0 || sample.logs.len() >= expected as usize);
        if ready && sample.log_list_at >= started {
            break;
        }
    }
    let _ = tx.send(Cmd::LogEnd);
    let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
    Ok(sample.logs.iter().find(|log| log.id == id).cloned().ok_or_else(|| sample.logs.clone()))
}

/// No log `id` on the board, with the list it gave when asked just now, so the caller can pick
/// from it without asking again.
fn unknown_log_body(id: u16, listed: &[OnboardLog]) -> serde_json::Value {
    let error = if listed.is_empty() {
        format!("The board has no log {id}: its log list just read is empty or did not arrive")
    } else {
        let ids: Vec<String> = listed.iter().map(|log| log.id.to_string()).collect();
        format!("The board has no log {id}; the list just read has logs {}", ids.join(", "))
    };
    serde_json::json!({ "error": error, "id": id, "logs": listed, "count": listed.len() })
}

fn log_brief_reply(
    socket: &mut TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    id: u16,
) -> std::io::Result<()> {
    let started = now();
    let (boot_uid, size, time_utc) = {
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if !logs_allowed(&sample, started) {
            return reply(
                socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": "A fresh disarmed vehicle heartbeat is required before accessing DataFlash logs"
                }))?,
            );
        }
        if sample.log_download.as_ref().is_some_and(|item| !item.complete) {
            return reply(
                socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": "A log download is already running"
                }))?,
            );
        }
        drop(sample);
        let entry = match listed_log(latest, tx, id)? {
            Ok(entry) => entry,
            Err(listed) => return reply(socket, 404, "application/json", &serde_json::to_vec(&unknown_log_body(id, &listed))?),
        };
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if let Some(brief) = sample
            .log_briefs
            .iter()
            .find(|brief| brief.id == id && brief.size == entry.size && brief.error.is_empty())
        {
            let body = serde_json::to_vec(brief)?;
            return reply(socket, 200, "application/json", &body);
        }
        (sample.boot_uid.clone(), entry.size, entry.time_utc)
    };
    if let Some(summary) = crate::dflog::local_onboard_summary(&boot_uid, id, size) {
        let brief = LogBrief {
            id,
            size,
            firmware: summary.firmware,
            frame: summary.frame,
            start_utc: if summary.start_utc.is_empty() && time_utc > 0 {
                crate::dflog::unix_rfc3339(u64::from(time_utc))
            } else {
                summary.start_utc
            },
            duration_us: summary.duration_us,
            error: String::new(),
            head_hash: String::new(),
            updated_at: started,
        };
        if let Ok(mut sample) = latest.lock() {
            remember_brief(&mut sample, brief.clone());
        }
        return reply(socket, 200, "application/json", &serde_json::to_vec(&brief)?);
    }
    tx.send(Cmd::LogPeek { id, size })
        .map_err(|_| std::io::Error::other("link stopped"))?;
    for _ in 0..800 {
        std::thread::sleep(Duration::from_millis(50));
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if let Some(brief) = sample.log_briefs.iter().find(|brief| {
            brief.id == id && brief.size == size && brief.updated_at >= started
        }) {
            let body = serde_json::to_vec(brief)?;
            return reply(socket, 200, "application/json", &body);
        }
    }
    reply(
        socket,
        409,
        "application/json",
        &serde_json::to_vec(&serde_json::json!({
            "error": "Could not read the log header", "id": id
        }))?,
    )
}

fn download_log_reply(
    socket: &mut TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    id: u16,
    timeout_s: u64,
    turn: u64,
) -> std::io::Result<()> {
    let started = now();
    {
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if !logs_allowed(&sample, started) {
            return reply(
                socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "error": "A fresh disarmed vehicle heartbeat is required before downloading a DataFlash log"
                }))?,
            );
        }
        if sample.log_download.as_ref().is_some_and(|item| !item.complete) {
            return reply(
                socket,
                409,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({ "error": "A log download is already running", "id": id }))?,
            );
        }
    }
    if let Err(listed) = listed_log(latest, tx, id)? {
        return reply(socket, 404, "application/json", &serde_json::to_vec(&unknown_log_body(id, &listed))?);
    }
    tx.send(Cmd::LogDownload { id })
        .map_err(|_| std::io::Error::other("link stopped"))?;
    for _ in 0..timeout_s.saturating_mul(20) {
        if crate::agent::turn_stop_requested(turn) {
            let _ = tx.send(Cmd::LogCancel);
            return reply(
                socket,
                200,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({
                    "ok": false, "id": id, "complete": false, "error": "stopped"
                }))?,
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        let Some(report) = sample.log_download.as_ref() else {
            continue;
        };
        if report.id != id || report.updated_at < started || !report.complete {
            continue;
        }
        let body = serde_json::to_vec(report)?;
        let code = if report.error.is_empty() { 200 } else { 409 };
        return reply(socket, code, "application/json", &body);
    }
    let report = latest.lock().ok().and_then(|sample| sample.log_download.clone());
    let body = match report.filter(|report| report.id == id) {
        Some(report) => serde_json::to_vec(&report)?,
        None => serde_json::to_vec(&serde_json::json!({ "id": id, "complete": false }))?,
    };
    reply(socket, 200, "application/json", &body)
}

fn erase_logs_reply(
    socket: &mut TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    confirmed: bool,
) -> std::io::Result<()> {
    if !confirmed {
        return reply(
            socket,
            400,
            "application/json",
            &serde_json::to_vec(&serde_json::json!({
                "error": "Erasing DataFlash logs is permanent; send confirm: true to continue"
            }))?,
        );
    }
    let at = now();
    let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
    if !logs_allowed(&sample, at) {
        return reply(
            socket,
            409,
            "application/json",
            &serde_json::to_vec(&serde_json::json!({
                "error": "A fresh disarmed vehicle heartbeat is required before erasing DataFlash logs"
            }))?,
        );
    }
    drop(sample);
    tx.send(Cmd::LogErase)
        .map_err(|_| std::io::Error::other("link stopped"))?;
    reply(
        socket,
        200,
        "application/json",
        &serde_json::to_vec(&serde_json::json!({
            "ok": true,
            "message": "DataFlash erase requested. Refresh the log list to verify it completed."
        }))?,
    )
}

fn flash_reply(
    socket: &mut TcpStream,
    latest: &Mutex<Sample>,
    tx: &Sender<Cmd>,
    args: &serde_json::Value,
) -> std::io::Result<()> {
    let action = args
        .get("action")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if action == "prepare" {
        request_missing_params(latest, tx)?;
    }
    if action != "start_bootloader" {
        return match crate::firmware::call("flash", args) {
            Ok(value) => reply(
                socket,
                200,
                "application/json",
                &serde_json::to_vec(&value)?,
            ),
            Err(error) => reply(
                socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": error}))?,
            ),
        };
    }
    // A first flash over DFU has no vehicle on the link: the plan checked the board itself.
    let dfu = args["plan_id"].as_str().is_some_and(crate::fc::plan::is_dfu);
    let at = now();
    if !dfu {
        let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
        if !bootloader_allowed(&sample, at) {
            let body = serde_json::json!({"error": "A fresh disarmed vehicle heartbeat is required before entering bootloader"});
            return reply(socket, 409, "application/json", &serde_json::to_vec(&body)?);
        }
    }
    let mut start = args.clone();
    start["action"] = serde_json::json!("start");
    let worker = match crate::firmware::call("flash", &start) {
        Ok(value) => value,
        Err(error) => {
            return reply(
                socket,
                400,
                "application/json",
                &serde_json::to_vec(&serde_json::json!({"error": error}))?,
            )
        }
    };
    if dfu {
        let body = serde_json::json!({ "state": "started", "worker": worker, "next_step": "The board restarts into DFU mode; read status." });
        return reply(socket, 200, "application/json", &serde_json::to_vec(&body)?);
    }
    tx.send(Cmd::RebootBootloader)
        .map_err(|_| std::io::Error::other("link stopped"))?;
    let body = serde_json::json!({
        "state": "bootloader_requested",
        "worker": worker,
        "next_step": "The uploader is waiting on the selected USB port. The vehicle was asked to reboot into the ArduPilot serial bootloader; read status for verification."
    });
    reply(socket, 200, "application/json", &serde_json::to_vec(&body)?)
}

fn param_download(sample: &Sample) -> serde_json::Value {
    let missing = (0..sample.param_count).filter(|index| !sample.param_indices.contains(index)).count();
    serde_json::json!({
        "cached": sample.params.len(),
        "expected": sample.param_count,
        "received_indices": sample.param_indices.len(),
        "complete": sample.param_count > 0 && missing == 0,
        "missing": missing,
        "note": "`missing` is how many parameter slots have not arrived. A slot number is not a parameter name. `complete` is whether every slot is in.",
    })
}

fn request_missing_params(latest: &Mutex<Sample>, tx: &Sender<Cmd>) -> std::io::Result<()> {
    // A full PARAM_REQUEST_LIST can take several seconds and can lose a few
    // packets. Wait for the initial download, then request only its gaps.
    let mut requested_list = false;
    for _ in 0..40 {
        let missing = {
            let sample = latest.lock().map_err(|_| std::io::Error::other("lock"))?;
            if sample.param_count == 0 {
                return Ok(());
            }
            (0..sample.param_count)
                .filter(|index| !sample.param_indices.contains(index))
                .collect::<Vec<_>>()
        };
        if missing.is_empty() {
            return Ok(());
        }
        if missing.len() > 64 && !requested_list {
            tx.send(Cmd::ParamsList)
                .map_err(|_| std::io::Error::other("link stopped"))?;
            requested_list = true;
        } else if missing.len() <= 64 {
            for index in missing {
                tx.send(Cmd::ParamReadIndex {
                    index: index as i16,
                })
                .map_err(|_| std::io::Error::other("link stopped"))?;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

fn tlog_reply(
    mut reader: BufReader<TcpStream>,
    method: &str,
    headers: &HashMap<String, String>,
) -> std::io::Result<()> {
    if method == "GET" {
        let bytes = serde_json::to_vec(&crate::tlog::status()).unwrap_or_else(|_| b"{}".to_vec());
        return reply(&mut reader.into_inner(), 200, "application/json", &bytes);
    }
    let len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(8_192);
    let mut raw = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut raw)?;
    }
    let body: serde_json::Value = serde_json::from_slice(&raw).unwrap_or(serde_json::json!({}));
    let enabled = body.get("enabled").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let path = body.get("path").and_then(serde_json::Value::as_str).unwrap_or("");
    let mut socket = reader.into_inner();
    match crate::tlog::set(enabled, path) {
        Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
        Err(error) => reply(
            &mut socket,
            400,
            "application/json",
            &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
        ),
    }
}

/// Open an https page in the system browser. The webview ignores a plain link.
fn open_https(url: &str) -> Result<(), String> {
    if !https_page(url) {
        return Err("only an https page".into());
    }
    let opener = crate::open_system_url(url);
    if opener.is_ok() {
        return Ok(());
    }
    match shell_open(url) {
        Ok(()) => Ok(()),
        Err(_) => opener,
    }
}

fn shell_open(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let escaped = url.replace('\'', "''");
        let script = format!("Start-Process -FilePath '{escaped}'");
        return std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string());
    }
    #[cfg(target_os = "macos")]
    {
        return std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string());
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    {
        return std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string());
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = url;
        return Err("open the link in the browser".into());
    }
}

fn https_page(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if rest.is_empty() || url.len() > 2_000 || url.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return false;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.split('@').next_back().unwrap_or("");
    !host.is_empty() && host.contains('.')
}

fn scripts_http(
    mut reader: BufReader<TcpStream>,
    method: &str,
    path: &str,
    query: &HashMap<String, String>,
    headers: &HashMap<String, String>,
    latest: &Arc<Mutex<Sample>>,
    tx: &Sender<Cmd>,
) -> std::io::Result<()> {
    let sample = latest.lock().map(|g| g.clone()).unwrap_or_else(|_| Sample::empty());
    let mut status = crate::link::scripting_flags(&sample);
    if method == "GET" && path == "/scripts" {
        if sample.ok && status["enabled"].as_bool() == Some(true) {
            match script_exchange(tx, ScriptJob::List, Duration::from_secs(12)) {
                Ok(listed) => {
                    status["ok"] = serde_json::json!(true);
                    status["files"] = listed.get("files").cloned().unwrap_or_else(|| serde_json::json!([]));
                }
                Err(error) if error == "File transfer is busy" => {
                    status["ok"] = serde_json::json!(true);
                    status["busy"] = serde_json::json!(true);
                    status["files"] = serde_json::json!([]);
                }
                Err(error) => {
                    status["ok"] = serde_json::json!(false);
                    status["error"] = serde_json::json!(error);
                    status["files"] = serde_json::json!([]);
                }
            }
        } else {
            status["ok"] = serde_json::json!(sample.ok);
            status["files"] = serde_json::json!([]);
        }
        let mut socket = reader.into_inner();
        return reply(&mut socket, 200, "application/json", &serde_json::to_vec(&status)?);
    }
    if !sample.ok {
        let mut socket = reader.into_inner();
        return reply(
            &mut socket,
            409,
            "application/json",
            &serde_json::to_vec(&serde_json::json!({ "error": "Disconnected" }))?,
        );
    }
    let job = if method == "GET" && path == "/scripts/file" {
        let name = query.get("name").cloned().unwrap_or_default();
        ScriptJob::Read { name }
    } else if method == "POST" && (path == "/scripts/file" || path == "/scripts/delete" || path == "/scripts/restart") {
        let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(120_000);
        let mut raw = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut raw)?;
        }
        let body: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_else(|_| serde_json::json!({}));
        if path == "/scripts/restart" {
            ScriptJob::Restart
        } else if path == "/scripts/delete" {
            ScriptJob::Delete { name: body["name"].as_str().unwrap_or("").to_string() }
        } else {
            ScriptJob::Write {
                name: body["name"].as_str().unwrap_or("").to_string(),
                body: body["body"].as_str().unwrap_or("").to_string(),
            }
        }
    } else {
        let mut socket = reader.into_inner();
        return reply(&mut socket, 404, "application/json", br#"{"error":"Not found"}"#);
    };
    let wait = if matches!(job, ScriptJob::Write { .. }) { 40 } else { 20 };
    let mut socket = reader.into_inner();
    match script_exchange(tx, job, Duration::from_secs(wait)) {
        Ok(value) => reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?),
        Err(error) => reply(
            &mut socket,
            409,
            "application/json",
            &serde_json::to_vec(&serde_json::json!({ "error": error }))?,
        ),
    }
}

/// One file transfer at a time: scripts, the file browser and the assistant share the vehicle's single session.
static FTP_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn script_exchange(tx: &Sender<Cmd>, job: ScriptJob, wait: Duration) -> Result<serde_json::Value, String> {
    let _gate = FTP_GATE.try_lock().map_err(|_| "File transfer is busy".to_string())?;
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    tx.send(Cmd::Script { job, reply: reply_tx }).map_err(|_| "Link stopped".to_string())?;
    reply_rx.recv_timeout(wait).unwrap_or_else(|_| Err("Script request timed out".into()))
}

/// A file job on the link thread. Reads of large files take up to two minutes.
pub(crate) fn file_exchange(tx: &Sender<Cmd>, job: FileJob) -> Result<serde_json::Value, String> {
    let wait = Duration::from_secs(if matches!(job, FileJob::Read { .. } | FileJob::Write { .. }) { 120 } else { 20 });
    let _gate = FTP_GATE.try_lock().map_err(|_| "File transfer is busy".to_string())?;
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    tx.send(Cmd::Files { job, reply: reply_tx }).map_err(|_| "Link stopped".to_string())?;
    reply_rx.recv_timeout(wait).unwrap_or_else(|_| Err("File request timed out".into()))
}

/// The crash dump on the linked board, decoded, with the fault record from `persistent.parm`.
fn crashdump_http(sample: &Sample, tx: &Sender<Cmd>) -> serde_json::Value {
    use base64::Engine as _;
    if !sample.ok {
        return serde_json::json!({ "ok": false, "error": "Disconnected" });
    }
    let listed = file_exchange(tx, FileJob::List { path: "@SYS".into() });
    let entries = match &listed {
        Ok(v) => v["entries"].as_array().cloned().unwrap_or_default(),
        Err(error) => return serde_json::json!({ "ok": false, "error": error }),
    };
    let size = entries.iter().find(|e| e["name"] == "crash_dump.bin").map(|e| e["bytes"].as_u64().unwrap_or(0));
    let persistent = file_exchange(tx, FileJob::Read { path: "@SYS/persistent.parm".into() })
        .ok()
        .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap_or("")).ok())
        .and_then(|b| String::from_utf8(b).ok());
    let Some(size) = size else {
        return serde_json::json!({ "ok": true, "supported": false, "present": false, "persistent": persistent,
            "note": "This firmware lists no crash_dump.bin in @SYS: it keeps no crash dump in flash (a board with an SD card writes APM/crash_dump.bin, or the build has crash dumps off)." });
    };
    if size == 0 {
        return serde_json::json!({ "ok": true, "supported": true, "present": false, "bytes": 0, "persistent": persistent });
    }
    let bytes = match file_exchange(tx, FileJob::Read { path: "@SYS/crash_dump.bin".into() }) {
        Ok(v) => base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap_or("")).unwrap_or_default(),
        Err(error) => return serde_json::json!({ "ok": false, "present": true, "bytes": size, "error": error }),
    };
    // The ELF of the running build, when the firmware library has it.
    let running = crate::db::library(sample).ok().and_then(|lib| {
        lib["artifacts"].as_array()?.iter().find(|a| a["running"] == true).cloned()
    });
    let elf = running.as_ref().and_then(|a| crate::crashdump::elf_beside(a["file_path"].as_str().unwrap_or("")));
    let elf_missing = match (&running, &elf) {
        (None, _) => Some("The running firmware was not flashed from this app's firmware library, so its ELF is not here."),
        (Some(_), None) => Some("The library has this build without its ELF (a local .apj import, or downloaded before ELFs were kept)."),
        _ => None,
    };
    let symbols = elf.as_deref().and_then(|p| crate::crashdump::Symbols::open(p).ok());
    match crate::crashdump::parse(&bytes) {
        Ok(dump) => {
            let mut out = crate::crashdump::describe(&dump, symbols.as_ref());
            out["ok"] = serde_json::json!(true);
            out["supported"] = serde_json::json!(true);
            out["present"] = serde_json::json!(true);
            out["bytes"] = serde_json::json!(bytes.len());
            out["persistent"] = serde_json::json!(persistent);
            out["elf"] = serde_json::json!(elf.map(|p| p.display().to_string()));
            out["elf_missing"] = serde_json::json!(elf_missing);
            out["note"] = serde_json::json!(crate::crashdump::NOTE);
            out
        }
        Err(error) => serde_json::json!({ "ok": false, "present": true, "bytes": bytes.len(), "error": error, "persistent": persistent }),
    }
}

/// `GET /files?path=` lists a directory; `GET /files/read?path=` reads a file (`raw=1` for the bytes);
/// `POST /files/write {path, text | base64}`, `/files/remove {path}`, `/files/mkdir {path}` change the vehicle.
fn files_http(
    mut reader: BufReader<TcpStream>,
    method: &str,
    path: &str,
    query: &HashMap<String, String>,
    headers: &HashMap<String, String>,
    latest: &Arc<Mutex<Sample>>,
    tx: &Sender<Cmd>,
) -> std::io::Result<()> {
    use base64::Engine as _;
    let linked = latest.lock().map(|g| g.ok).unwrap_or(false);
    let fail = |socket: &mut TcpStream, code: u16, error: &str| {
        reply(socket, code, "application/json", &serde_json::to_vec(&serde_json::json!({ "ok": false, "error": error })).unwrap_or_default())
    };
    let job = match (method, path) {
        ("GET", "/files") => FileJob::List { path: query.get("path").cloned().unwrap_or_default() },
        ("GET", "/files/read") => FileJob::Read { path: query.get("path").cloned().unwrap_or_default() },
        ("POST", "/files/write" | "/files/remove" | "/files/mkdir") => {
            let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(crate::link::FILE_WRITE_MAX * 2);
            let mut raw = vec![0u8; len];
            if len > 0 {
                reader.read_exact(&mut raw)?;
            }
            let body: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_else(|_| serde_json::json!({}));
            let target = body["path"].as_str().unwrap_or("").to_string();
            match path {
                "/files/remove" => FileJob::Remove { path: target },
                "/files/mkdir" => FileJob::Mkdir { path: target },
                _ => {
                    let bytes = if let Some(text) = body["text"].as_str() {
                        text.as_bytes().to_vec()
                    } else {
                        match base64::engine::general_purpose::STANDARD.decode(body["base64"].as_str().unwrap_or("")) {
                            Ok(bytes) => bytes,
                            Err(_) => return fail(&mut reader.into_inner(), 400, "base64 does not decode"),
                        }
                    };
                    FileJob::Write { path: target, body: bytes }
                }
            }
        }
        _ => return fail(&mut reader.into_inner(), 404, "Not found"),
    };
    let mut socket = reader.into_inner();
    if !linked {
        return fail(&mut socket, 409, "Disconnected");
    }
    let raw = query.get("raw").is_some_and(|v| v == "1");
    match file_exchange(tx, job) {
        Ok(value) if raw && value.get("data").is_some() => {
            let bytes = base64::engine::general_purpose::STANDARD.decode(value["data"].as_str().unwrap_or("")).unwrap_or_default();
            reply(&mut socket, 200, "application/octet-stream", &bytes)
        }
        Ok(mut value) => {
            // Text comes back as text; anything else stays base64.
            if let Some(data) = value.get("data").and_then(|v| v.as_str()).map(str::to_string) {
                let bytes = base64::engine::general_purpose::STANDARD.decode(&data).unwrap_or_default();
                if let Ok(text) = String::from_utf8(bytes) {
                    value["text"] = serde_json::json!(text);
                    value.as_object_mut().map(|o| o.remove("data"));
                }
            }
            value["ok"] = serde_json::json!(true);
            reply(&mut socket, 200, "application/json", &serde_json::to_vec(&value)?)
        }
        Err(error) => fail(&mut socket, 409, &error),
    }
}

#[derive(serde::Deserialize)]
struct MissionPost {
    items: Vec<MissionItem>,
}

/// Home, takeoff, 40 points with up to 8 actions each, and the finish.
pub(crate) const MISSION_MAX_ITEMS: usize = 400;

/// The ranges a mission item may carry, from `crate::mission_catalog`. An error names the
/// item and the field, so a caller can fix it.
pub(crate) fn mission_items_ok(items: &[MissionItem]) -> Result<(), String> {
    if items.len() > MISSION_MAX_ITEMS {
        return Err(format!("Too many items: {} (at most {MISSION_MAX_ITEMS})", items.len()));
    }
    let last = items.len() as f64 - 1.0;
    for (i, item) in items.iter().enumerate() {
        let kind = item.kind.as_str();
        let Some(c) = crate::mission_catalog::by_kind(kind) else {
            return Err(format!("Item {i}: unknown kind `{kind}`"));
        };
        let numbers = [item.lat, item.lon, item.alt, item.p1, item.p2, item.p3, item.p4, item.x, item.y, item.z];
        if numbers.iter().any(|v| !v.is_finite()) {
            return Err(format!("Item {i} ({kind}): every number must be finite"));
        }
        if c.loc {
            if item.lat.abs() > 90.0 || item.lon.abs() > 180.0 {
                return Err(format!("Item {i} ({kind}): lat must be within ±90 and lon within ±180"));
            }
            if item.alt.abs() > 10_000.0 {
                return Err(format!("Item {i} ({kind}): alt must be within ±10000 m"));
            }
            if !matches!(item.frame.as_deref(), None | Some("relative") | Some("absolute") | Some("terrain")) {
                return Err(format!("Item {i} ({kind}): frame must be relative, absolute or terrain"));
            }
        }
        let p = [item.p1, item.p2, item.p3, item.p4];
        // A value in a field the command does not keep would be dropped without a word.
        let named = [("p1", item.p1), ("p2", item.p2), ("p3", item.p3), ("p4", item.p4), ("x", item.x), ("y", item.y), ("z", item.z)];
        if let Some((name, v)) = named.iter().find(|(name, v)| *v != 0.0 && !c.p.iter().chain(c.xyz.iter()).any(|f| f.f == *name)) {
            return Err(format!(
                "Item {i} ({kind}): {name} is {v}, but {kind} keeps no {name}. It keeps: {}",
                crate::mission_catalog::fields_text(c)
            ));
        }
        let fields = c.p.iter().map(|f| (f, crate::mission_catalog::param_index(&f.f).map(|k| p[k]).unwrap_or(0.0)));
        let values = c.xyz.iter().map(|f| {
            let v = match f.f.as_str() {
                "x" => item.x,
                "y" => item.y,
                _ => item.z,
            };
            (f, v)
        });
        for (f, v) in fields.chain(values) {
            // An item reference (DO_JUMP) names an item of this mission.
            let hi = if f.item { Some(last) } else { f.max };
            if f.min.is_some_and(|lo| v < lo) || hi.is_some_and(|hi| v > hi) {
                let range = match (f.min, hi) {
                    (Some(lo), Some(hi)) => format!("{lo} to {hi}"),
                    (Some(lo), None) => format!("{lo} or more"),
                    (None, Some(hi)) => format!("up to {hi}"),
                    (None, None) => String::new(),
                };
                return Err(format!(
                    "Item {i} ({kind}): {} ({}) is {v}, it must be {range}. {kind} keeps: {}",
                    f.f,
                    f.label,
                    crate::mission_catalog::fields_text(c)
                ));
            }
        }
    }
    Ok(())
}

/// A JSON request body of at most `limit` bytes; anything else reads as null.
fn read_json_body(reader: &mut BufReader<TcpStream>, headers: &HashMap<String, String>, limit: usize) -> std::io::Result<serde_json::Value> {
    let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(limit);
    let mut body = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut body)?;
    }
    Ok(serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null))
}

fn reply(socket: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        401 => "Unauthorized",
        403 => "Forbidden",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Error",
        503 => "Unavailable",
        _ => "OK",
    };
    socket.write_all(
        format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{CORS}Connection: close\r\n\r\n",
            body.len()
        )
        .as_bytes(),
    )?;
    socket.write_all(body)?;
    Ok(())
}

fn mcp_cursor_config() -> Vec<u8> {
    let mut command = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "arduloops.exe".into());
    if let Some(rest) = command.strip_prefix(r"\\?\") {
        command = rest.to_string();
    }
    serde_json::to_vec_pretty(&serde_json::json!({
        "mcpServers": {
            "arduloops": {
                "command": command,
                "args": ["--mcp"]
            }
        }
    }))
    .unwrap_or_else(|_| b"{}".to_vec())
}

fn param_json(latest: &Mutex<Sample>, name: &str) -> Option<Vec<u8>> {
    let g = latest.lock().ok()?;
    let val = g.params.get(name)?;
    Some(
        serde_json::to_vec(&serde_json::json!({
            "name": name,
            "value": val,
            "found": true
        }))
        .ok()?,
    )
}

fn state_view(s: &Sample) -> serde_json::Value {
    serde_json::json!({
        "ok": s.ok,
        "heartbeat_at": s.heartbeat_at,
        "rebooting": s.rebooting,
        "params_complete": s.param_count > 0 && s.param_indices.len() >= s.param_count as usize,
        "reboot_needed": s.reboot_needed,
        "reboot_back_at": crate::link::reboot_back_at(),
        "telemetry": s.telemetry,
        "detail": s.detail,
        "mode": s.mode,
        // The flight modes this vehicle offers (AVAILABLE_MODES); empty on firmware before 4.6.
        "modes": s.modes,
        "armed": s.armed,
        "flying": s.flying,
        "frame": s.frame,
        "roll": s.roll,
        "pitch": s.pitch,
        "yaw": s.yaw,
        "rate": s.rate,
        "pitch_rate": s.pitch_rate,
        "yaw_rate": s.yaw_rate,
        "alt": s.alt,
        "alt_tar": s.alt_tar,
        "climb": s.climb,
        "climb_des": s.climb_des,
        "thr_cmd": s.thr_cmd,
        "att_hz": s.att_hz,
        "gain_p": s.gain_p,
        "gain_i": s.gain_i,
        "gain_d": s.gain_d,
        "logs": s.logs,
        "log_list_expected": s.log_list_expected,
        "log_list_at": s.log_list_at,
        "log_download": s.log_download,
        // The assistant's SITL tools and scripts read the simulator from here.
        "simulator": s.is_simulator(),
        "sitl_running": s.sitl_running,
        "sitl_phase": s.sitl_phase,
        "sitl_detail": s.sitl_detail,
        "sitl_vehicle": s.sitl_vehicle,
        "sitl_engine": s.sitl_engine,
        "sitl_engines": s.sitl_engines,
        "sitl_model": s.sitl_model,
        "sitl_model_arg": s.sitl_model_arg,
        "sitl_model_json": s.sitl_model_json,
        "home_lat": s.home_lat,
        "home_lon": s.home_lon,
        "init_total": s.init_total,
        "init_done": s.init_done,
        // The assistant's arm, wait and command tools poll these after they act.
        "linked": s.ok,
        "groundspeed": s.gspd,
        "heading": s.hdg,
        "texts": s.texts.iter().take(64).collect::<Vec<_>>(),
        "texts_seen": s.texts_seen,
    })
}

fn split_query(raw: &str) -> (String, HashMap<String, String>) {
    let (path, q) = raw.split_once('?').unwrap_or((raw, ""));
    let mut query = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(url_decode(k), url_decode(v));
    }
    (path.to_string(), query)
}

/// Escapes are UTF-8 bytes, so a Cyrillic file name comes through intact.
fn url_decode(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 3 <= b.len() => {
                let hex = String::from_utf8_lossy(&b[i + 1..i + 3]);
                if let Ok(v) = u8::from_str_radix(&hex, 16) {
                    out.push(v);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn glob_match(pat: &str, name: &str) -> bool {
    let pat = pat.trim();
    if pat.is_empty() || pat == "*" {
        return true;
    }
    let name_u = name.to_ascii_uppercase();
    let pat_u = pat.to_ascii_uppercase();
    let parts: Vec<&str> = pat_u.split('*').collect();
    if parts.len() == 1 {
        return name_u == pat_u;
    }
    let mut rest = name_u.as_str();
    if !parts[0].is_empty() {
        if !rest.starts_with(parts[0]) {
            return false;
        }
        rest = &rest[parts[0].len()..];
    }
    for (i, p) in parts.iter().enumerate().skip(1) {
        if p.is_empty() {
            continue;
        }
        if i == parts.len() - 1 {
            return rest.ends_with(p);
        }
        if let Some(idx) = rest.find(p) {
            rest = &rest[idx + p.len()..];
        } else {
            return false;
        }
    }
    true
}

/// Frames until the page closes the request or the source ends; the last message then says why.
fn video(mut socket: TcpStream, ask: crate::video::Ask) -> std::io::Result<()> {
    socket.set_write_timeout(Some(Duration::from_secs(5))).ok();
    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n{CORS}\r\n").as_bytes())?;
    for message in crate::video::watch(ask) {
        socket.write_all(&message)?;
    }
    Ok(())
}

fn sse(mut socket: TcpStream, latest: Arc<Mutex<Sample>>) -> std::io::Result<()> {
    socket.set_write_timeout(Some(Duration::from_secs(5))).ok();
    socket.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n{CORS}\r\n")
            .as_bytes(),
    )?;
    loop {
        let json = {
            let g = latest
                .lock()
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "lock"))?;
            serde_json::to_string(&*g).unwrap_or_else(|_| "{}".into())
        };
        if socket
            .write_all(format!("data: {json}\n\n").as_bytes())
            .is_err()
        {
            break;
        }
        let _ = socket.flush();
        std::thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

#[cfg(test)]
mod diagnostics_tests {
    use super::*;

    #[test]
    fn mode_requires_fresh_heartbeat_and_reports_rejection() {
        let mut s = Sample::empty();
        s.ok = true;
        s.mode = "FLOWHOLD".into();
        s.heartbeat_at = 9.0;
        assert!(mode_outcome(&s, "FLOWHOLD", 10.0).is_none());
        s.heartbeat_at = 11.0;
        assert_eq!(mode_outcome(&s, "FLOWHOLD", 10.0).unwrap()["ok"], true);
        s.mode = "STABILIZE".into();
        s.events.push(
            serde_json::json!({"message": "COMMAND_ACK", "received_at": 11.0,
            "data": {"command": "MAV_CMD_DO_SET_MODE", "result": "MAV_RESULT_FAILED"}}),
        );
        assert_eq!(mode_outcome(&s, "FLOWHOLD", 10.0).unwrap()["ok"], false);
        assert!(mode_outcome(&s, "FLOWHOLD", 12.0).is_none());
    }

    #[test]
    fn guided_asks_are_checked_against_the_vehicle() {
        let mut s = Sample::empty();
        s.ok = true;
        s.heartbeat_at = 10.0;
        s.frame = "copter".into();
        s.flying = Some(false);
        let goto = serde_json::json!({"action": "goto", "lat": 50.0, "lon": 30.0, "alt": 20});
        let up = serde_json::json!({"action": "takeoff", "alt": 10});
        assert_eq!(guided_ask(&goto, &s, 10.0), Err("The vehicle is on the ground."));
        assert_eq!(guided_ask(&up, &s, 10.0), Err("Arm the vehicle first."));
        s.armed = true;
        assert_eq!(guided_ask(&up, &s, 10.0), Ok(GuidedOrder::Takeoff { alt: 10.0 }));
        assert_eq!(guided_ask(&up, &s, 14.0), Err("No link"));
        s.flying = Some(true);
        assert_eq!(guided_ask(&up, &s, 10.0), Err("The vehicle is already flying."));
        assert_eq!(guided_ask(&goto, &s, 10.0), Ok(GuidedOrder::Goto { lat: 50.0, lon: 30.0, alt: 20.0 }));
        for bad in [
            serde_json::json!({"action": "goto", "lat": 95.0, "lon": 30.0, "alt": 20}),
            serde_json::json!({"action": "goto", "lat": 50.0, "alt": 20}),
            serde_json::json!({"action": "goto", "lat": 50.0, "lon": 30.0}),
            serde_json::json!({"action": "goto", "lat": 50.0, "lon": 30.0, "alt": 0}),
            serde_json::json!({"action": "spin", "alt": 20}),
        ] {
            assert!(guided_ask(&bad, &s, 10.0).is_err(), "{bad}");
        }
        let home = serde_json::json!({"action": "home", "lat": 50.0, "lon": 30.0});
        assert_eq!(guided_ask(&home, &s, 10.0), Err("The vehicle has no home yet."));
        s.home_alt_m = Some(584.0);
        assert_eq!(guided_ask(&home, &s, 10.0), Ok(GuidedOrder::Home { lat: 50.0, lon: 30.0, amsl: 584.0 }));
        let speed = serde_json::json!({"action": "speed", "ms": 7});
        assert_eq!(guided_ask(&speed, &s, 10.0), Ok(GuidedOrder::Speed { ms: 7.0, air: false }));
        assert_eq!(guided_ask(&serde_json::json!({"action": "speed", "ms": 0}), &s, 10.0), Err("Bad speed"));
        assert!(guided_ask(&serde_json::json!({"action": "mission_from", "seq": 0}), &s, 10.0).is_err());
        s.frame = "plane".into();
        assert_eq!(guided_ask(&up, &s, 10.0), Err("Only a copter takes off this way."));
        s.frame = "rover".into();
        s.flying = None;
        s.armed = false;
        let drive = serde_json::json!({"action": "goto", "lat": 50.0, "lon": 30.0});
        assert_eq!(guided_ask(&up, &s, 10.0), Err("Only a copter takes off this way."));
        assert_eq!(guided_ask(&drive, &s, 10.0), Err("Arm the vehicle first."));
        s.armed = true;
        assert_eq!(guided_ask(&drive, &s, 10.0), Ok(GuidedOrder::Goto { lat: 50.0, lon: 30.0, alt: 0.0 }));
        assert_eq!(guided_ask(&speed, &s, 10.0), Ok(GuidedOrder::Speed { ms: 7.0, air: false }));
    }

    #[test]
    fn a_split_status_text_reads_as_one() {
        let head = "WARNING Mode change to GUIDED failed: GCS entry disabled (";
        assert_eq!(head.len() - "WARNING ".len(), 50);
        assert_eq!(
            join_texts(&["WARNING FLTMODE_GCSBLOCK)", head]).as_deref(),
            Some("Mode change to GUIDED failed: GCS entry disabled (FLTMODE_GCSBLOCK)")
        );
        assert_eq!(join_texts(&["ERROR Second", "INFO Set airspeed 18 m/s", "WARNING First"]).as_deref(), Some("First · Second"));
        assert_eq!(join_texts(&["INFO Set airspeed 18 m/s"]), None);
        assert_eq!(join_texts(&[]), None);
    }

    #[test]
    fn only_a_fresh_final_ack_counts() {
        let mut s = Sample::empty();
        let ack = |at: f64, result: &str| {
            serde_json::json!({"message": "COMMAND_ACK", "received_at": at,
                "data": {"command": "MAV_CMD_DO_REPOSITION", "result": result}})
        };
        s.events = vec![ack(5.0, "MAV_RESULT_FAILED")];
        assert_eq!(ack_since(&s, "MAV_CMD_DO_REPOSITION", 6.0), None);
        s.events.insert(0, ack(7.0, "MAV_RESULT_IN_PROGRESS"));
        assert_eq!(ack_since(&s, "MAV_CMD_DO_REPOSITION", 6.0), None);
        s.events.insert(0, ack(8.0, "MAV_RESULT_ACCEPTED"));
        assert_eq!(ack_since(&s, "MAV_CMD_DO_REPOSITION", 6.0), Some(true));
        assert_eq!(ack_since(&s, "MAV_CMD_NAV_TAKEOFF", 6.0), None);
    }

    #[test]
    fn a_command_brings_back_what_the_vehicle_answered() {
        let ack = |at: f64, result: &str| {
            serde_json::json!({"message": "COMMAND_ACK", "received_at": at, "data": {"command_id": 192, "result": result}})
        };
        let mut s = Sample::empty();
        s.events = vec![ack(5.0, "MAV_RESULT_ACCEPTED")];
        assert_eq!(ack_name(&s, 192, 6.0), None, "an answer from before");
        s.events.insert(0, ack(7.0, "MAV_RESULT_IN_PROGRESS"));
        assert_eq!(ack_name(&s, 192, 6.0).as_deref(), Some("IN_PROGRESS"));
        s.events.insert(0, ack(8.0, "MAV_RESULT_UNSUPPORTED"));
        s.events.insert(0, ack(9.0, "MAV_RESULT_IN_PROGRESS"));
        assert_eq!(ack_name(&s, 192, 6.0).as_deref(), Some("UNSUPPORTED"));
        assert_eq!(ack_name(&s, 178, 6.0), None);

        // The vehicle refuses a place sent as COMMAND_LONG, and the caller is told so.
        s.events.clear();
        (s.ok, s.heartbeat_at) = (true, now());
        let latest = std::sync::Arc::new(Mutex::new(s));
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        let vehicle = latest.clone();
        std::thread::spawn(move || {
            while let Ok(cmd) = rx.recv() {
                let result = if matches!(cmd, Cmd::CommandInt { .. }) { "MAV_RESULT_ACCEPTED" } else { "MAV_RESULT_UNSUPPORTED" };
                vehicle.lock().unwrap().events.insert(0, ack(now(), result));
            }
        });
        let long = command_run(&latest, &tx, serde_json::json!({"op": "command_long", "command": 192, "param5": 50.0, "param6": 30.0}));
        assert_eq!((&long["ok"], &long["ack"]), (&serde_json::json!(false), &serde_json::json!("UNSUPPORTED")), "{long}");
        latest.lock().unwrap().events.clear();
        let int = command_run(&latest, &tx, serde_json::json!({"op": "command_int", "command": 192, "frame": 3, "lat": 50.0, "lon": 30.0}));
        assert_eq!((&int["ok"], &int["ack"]), (&serde_json::json!(true), &serde_json::json!("ACCEPTED")), "{int}");
        assert_eq!(command_run(&latest, &tx, serde_json::json!({"op": "arm", "on": true}))["ok"], false, "only a command");
    }

    #[test]
    fn a_param_download_counts_gaps_without_listing_them() {
        let mut sample = Sample::empty();
        sample.param_count = 5;
        sample.param_indices.insert(0);
        sample.param_indices.insert(2);
        let body = param_download(&sample);
        assert_eq!(body["missing"], serde_json::json!(3));
        assert_eq!(body["complete"], serde_json::json!(false));
        assert!(body.get("missing_indices").is_none(), "{body}");
        sample.param_indices.extend([1u16, 3, 4]);
        let full = param_download(&sample);
        assert_eq!(full["missing"], serde_json::json!(0));
        assert_eq!(full["complete"], serde_json::json!(true));
    }

    #[test]
    fn bootloader_requires_fresh_disarmed_vehicle() {
        let mut s = Sample::empty();
        s.ok = true;
        s.heartbeat_at = 10.0;
        assert!(bootloader_allowed(&s, 12.0));
        s.armed = true;
        assert!(!bootloader_allowed(&s, 12.0));
        s.armed = false;
        assert!(!bootloader_allowed(&s, 14.0));
    }
}

#[cfg(test)]
mod mission_tests {
    use super::*;

    fn item(kind: &str, p1: f64, p2: f64) -> MissionItem {
        MissionItem { kind: kind.into(), lat: -35.36, lon: 149.16, alt: 60.0, p1, p2, ..Default::default() }
    }

    #[test]
    fn actions_and_conditions_pass_inside_their_limits() {
        let items = vec![
            item("waypoint", 0.0, 0.0),
            item("takeoff", 0.0, 0.0),
            item("waypoint", 0.0, 0.0),
            item("speed", 0.0, 18.0),
            item("servo", 9.0, 1900.0),
            item("relay", 0.0, 1.0),
            item("cam_dist", 50.0, 0.0),
            item("loiter_time", 20.0, 0.0),
            item("delay", 5.0, 0.0),
            item("distance", 250.0, 0.0),
            item("jump", 2.0, 1.0),
            item("loiter_turns", 2.0, 0.0),
            item("roi", 0.0, 0.0),
            item("yaw", 90.0, 0.0),
            item("land_start", 0.0, 0.0),
            item("land", 0.0, 0.0),
            item("rtl", 0.0, 0.0),
        ];
        assert_eq!(mission_items_ok(&items), Ok(()));
    }

    #[test]
    fn spline_waypoints_upload_with_their_hold_time() {
        let items = vec![item("waypoint", 0.0, 0.0), item("takeoff", 0.0, 0.0), item("spline", 5.0, 0.0), item("waypoint", 3.0, 2.0)];
        assert_eq!(mission_items_ok(&items), Ok(()));
    }

    #[test]
    fn stored_params_pass_and_a_refusal_names_the_item_and_field() {
        let mut yaw = item("yaw", 30.0, 20.0);
        yaw.p3 = -1.0;
        yaw.p4 = 1.0;
        let mut circle = item("loiter_turns", 3.0, 0.0);
        circle.p3 = -80.0;
        circle.p4 = 1.0;
        let items = vec![item("waypoint", 0.0, 0.0), item("takeoff", 15.0, 0.0), circle, yaw];
        assert_eq!(mission_items_ok(&items), Ok(()));
        let mut bad = items.clone();
        bad[3].p3 = 2.0;
        let err = mission_items_ok(&bad).unwrap_err();
        assert!(err.starts_with("Item 3 (yaw): p3 (direction)"), "{err}");
        assert!(err.contains("yaw keeps: p1"), "the refusal lists the kind's fields: {err}");
    }

    #[test]
    fn a_value_in_a_field_the_kind_does_not_keep_is_refused() {
        let base = vec![item("waypoint", 0.0, 0.0), item("takeoff", 0.0, 0.0)];
        let mut gripper = item("gripper", 1.0, 1.0);
        gripper.p3 = 3.0;
        let mut camera = item("digicam_control", 0.0, 0.0);
        camera.x = 1.0;
        let mut items = base.clone();
        items.push(camera.clone());
        assert_eq!(mission_items_ok(&items), Ok(()));
        let mut bad = base.clone();
        bad.push(gripper);
        let err = mission_items_ok(&bad).unwrap_err();
        assert!(err.starts_with("Item 2 (gripper): p3 is 3, but gripper keeps no p3. It keeps: p1"), "{err}");
        let mut bad = base.clone();
        camera.z = 2.0;
        bad.push(camera);
        assert!(mission_items_ok(&bad).is_err());
    }

    #[test]
    fn values_outside_the_limits_are_refused() {
        let base = vec![item("waypoint", 0.0, 0.0), item("takeoff", 0.0, 0.0), item("waypoint", 0.0, 0.0)];
        for bad in [
            item("servo", 0.0, 1500.0),
            item("servo", 9.0, 3000.0),
            item("relay", 0.0, 2.0),
            item("speed", 0.0, 500.0),
            item("jump", 9.0, 1.0),
            item("jump", 2.0, 40000.0),
            item("delay", -1.0, 0.0),
            item("unknown", 0.0, 0.0),
            item("spline", -1.0, 0.0),
            item("waypoint", 70000.0, 0.0),
        ] {
            let mut items = base.clone();
            items.push(bad.clone());
            assert!(mission_items_ok(&items).is_err(), "{}", bad.kind);
        }
    }
}
