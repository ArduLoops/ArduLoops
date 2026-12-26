//! Live video for the UI. RTP from an RTSP server or from a plain UDP port (wfb-ng, OpenIPC, OpenHD) is put back
//! into whole H.264 or H.265 frames here, and the page decodes them. Nothing is decoded in the bridge.
//!
//! `POST /video` answers with a stream of messages: a type byte, a big-endian u32 length, and the body.
//! `0` JSON status, `1` JSON decoder config, `2` a frame: a flags byte (1 = key), a u64 time in µs, Annex B data.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::{STANDARD as B64, STANDARD_NO_PAD as B64_BARE};
use base64::Engine as _;
use serde_json::json;

const STATUS: u8 = 0;
const CONFIG: u8 = 1;
const FRAME: u8 = 2;
/// Frames a slow page may fall behind before it skips to the next key frame.
const QUEUE: usize = 90;
/// Packets held while an earlier one is late: about 10 ms of video.
const REORDER: usize = 8;

type Message = Arc<Vec<u8>>;

fn message(kind: u8, body: &[u8]) -> Message {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(kind);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
    Arc::new(out)
}

fn failure(text: &str) -> Message {
    message(STATUS, json!({"state": "error", "message": text}).to_string().as_bytes())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Udp(u16),
    Rtsp(String),
}

pub fn ask(body: &serde_json::Value) -> Result<Ask, &'static str> {
    match body["kind"].as_str() {
        Some("udp") => match body["port"].as_u64() {
            Some(port @ 1..=65535) => Ok(Ask::Udp(port as u16)),
            _ => Err("Bad port"),
        },
        Some("rtsp") => {
            let url = body["url"].as_str().unwrap_or("").trim();
            Address::parse(url).map(|_| Ask::Rtsp(url.to_string()))
        }
        _ => Err("Bad request"),
    }
}

// ---- One source, many windows: a UDP port opens once, and cameras limit their RTSP clients.

struct Viewer {
    tx: SyncSender<Message>,
    /// It has missed a frame, or has just come: the decoder can start only at a key frame.
    wait_key: bool,
}

#[derive(Default)]
struct Source {
    viewers: Mutex<Vec<Viewer>>,
    config: Mutex<Option<Message>>,
}

fn sources() -> &'static Mutex<HashMap<String, Arc<Source>>> {
    static SOURCES: OnceLock<Mutex<HashMap<String, Arc<Source>>>> = OnceLock::new();
    SOURCES.get_or_init(Default::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn watch(ask: Ask) -> Receiver<Message> {
    let (tx, rx) = sync_channel(QUEUE);
    let key = format!("{ask:?}");
    let mut all = lock(sources());
    if let Some(source) = all.get(&key) {
        if let Some(config) = lock(&source.config).clone() {
            let _ = tx.try_send(config);
        }
        lock(&source.viewers).push(Viewer { tx, wait_key: true });
        return rx;
    }
    let source = Arc::new(Source::default());
    lock(&source.viewers).push(Viewer { tx, wait_key: true });
    all.insert(key.clone(), source.clone());
    drop(all);
    std::thread::spawn(move || {
        let mut feed = Feed { source, key, depack: Depack::default(), order: Reorder::default(), beat: Instant::now() };
        let result = match ask {
            Ask::Udp(port) => run_udp(port, &mut feed),
            Ask::Rtsp(url) => run_rtsp(&url, &mut feed),
        };
        let mut all = lock(sources());
        all.remove(&feed.key);
        if let Err(text) = result {
            feed.source.send(&failure(&text), None);
        }
    });
    rx
}

impl Source {
    /// `frame` is whether a frame is a key frame; None for a message that every viewer gets.
    fn send(&self, msg: &Message, frame: Option<bool>) {
        lock(&self.viewers).retain_mut(|v| {
            match frame {
                Some(true) => v.wait_key = false,
                Some(false) if v.wait_key => return true,
                _ => {}
            }
            match v.tx.try_send(msg.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    v.wait_key |= frame.is_some();
                    true
                }
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }
}

struct Feed {
    source: Arc<Source>,
    key: String,
    depack: Depack,
    order: Reorder,
    beat: Instant,
}

impl Feed {
    /// Once a second: a status line, which also finds the viewers that have gone. False when none is left.
    fn alive(&mut self) -> bool {
        if self.beat.elapsed() < Duration::from_secs(1) {
            return true;
        }
        self.beat = Instant::now();
        self.source.send(&message(STATUS, json!({"state": "open", "lost": self.order.lost}).to_string().as_bytes()), None);
        // Under the lock of all sources, so that no viewer joins a source that is about to end.
        let mut all = lock(sources());
        let empty = lock(&self.source.viewers).is_empty();
        if empty {
            all.remove(&self.key);
        }
        !empty
    }

    fn packet(&mut self, p: Rtp) {
        let mut frames = Vec::new();
        for (p, gap) in self.order.push(p) {
            self.depack.push(&p, gap, &mut frames);
        }
        for f in frames {
            if let Some(codec) = self.depack.new_config.take() {
                let msg = message(CONFIG, json!({"codec": codec}).to_string().as_bytes());
                *lock(&self.source.config) = Some(msg.clone());
                self.source.send(&msg, None);
            }
            let mut body = Vec::with_capacity(f.data.len() + 9);
            body.push(f.key as u8);
            body.extend_from_slice(&f.micros.to_be_bytes());
            body.extend_from_slice(&f.data);
            self.source.send(&message(FRAME, &body), Some(f.key));
        }
    }
}

// ---- RTP

#[derive(Clone, Debug, PartialEq)]
struct Rtp {
    kind: u8,
    marker: bool,
    seq: u16,
    ts: u32,
    ssrc: u32,
    data: Vec<u8>,
}

impl Rtp {
    fn parse(b: &[u8]) -> Option<Rtp> {
        if b.len() < 12 || b[0] >> 6 != 2 {
            return None;
        }
        let mut at = 12 + 4 * (b[0] & 15) as usize;
        if b[0] & 0x10 != 0 {
            at += 4 + 4 * u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]) as usize;
        }
        let mut end = b.len();
        if b[0] & 0x20 != 0 {
            end = end.checked_sub(b[end - 1] as usize)?;
        }
        Some(Rtp {
            kind: b[1] & 127,
            marker: b[1] & 128 != 0,
            seq: u16::from_be_bytes([b[2], b[3]]),
            ts: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
            ssrc: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
            data: b.get(at..end)?.to_vec(),
        })
    }
}

/// Packets back in order. The flag says that packets before this one are lost.
#[derive(Default)]
struct Reorder {
    next: Option<u16>,
    held: Vec<Rtp>,
    lost: u64,
}

impl Reorder {
    fn push(&mut self, p: Rtp) -> Vec<(Rtp, bool)> {
        let mut out = Vec::new();
        let next = self.next.unwrap_or(p.seq);
        let ahead = p.seq.wrapping_sub(next) as i16;
        // A far jump is a sender that started again, not a late packet.
        if ahead.unsigned_abs() > 1000 {
            self.held.clear();
            self.next = Some(p.seq.wrapping_add(1));
            return vec![(p, true)];
        }
        self.next = Some(next);
        if ahead < 0 || self.held.iter().any(|h| h.seq == p.seq) {
            return out;
        }
        self.held.push(p);
        while let Some(next) = self.next {
            let Some(i) = (0..self.held.len()).min_by_key(|&i| self.held[i].seq.wrapping_sub(next)) else { break };
            let gap = self.held[i].seq.wrapping_sub(next);
            if gap > 0 && self.held.len() <= REORDER {
                break;
            }
            self.lost += gap as u64;
            let p = self.held.swap_remove(i);
            self.next = Some(p.seq.wrapping_add(1));
            out.push((p, gap > 0));
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Codec {
    H264,
    H265,
}

/// The codec of a stream that came without a description, from a packet that can belong to only one of them.
fn sniff(d: &[u8]) -> Option<Codec> {
    let (a, b) = (*d.first()?, *d.get(1)?);
    // H.265 parameter sets, their aggregate, and a fragment, all of layer 0 and temporal layer 1.
    if b == 1 && matches!(a, 0x40 | 0x42 | 0x44 | 0x60 | 0x62) {
        return Some(Codec::H265);
    }
    // H.264 SPS, aggregate, fragment. As H.265 these bytes are reserved types.
    (a & 0x80 == 0 && matches!(a & 31, 7 | 24 | 28)).then_some(Codec::H264)
}

struct Frame {
    key: bool,
    micros: u64,
    data: Vec<u8>,
}

/// RTP payloads (RFC 6184, RFC 7798) into frames in Annex B form.
#[derive(Default)]
struct Depack {
    codec: Option<Codec>,
    /// VPS (H.265), SPS, PPS. A key frame that comes without them gets these.
    sets: [Vec<u8>; 3],
    /// A decoder string not sent yet.
    new_config: Option<String>,
    config: String,
    au: Vec<u8>,
    key: bool,
    has_sets: bool,
    fragment: Option<Vec<u8>>,
    broken: bool,
    /// A key frame was lost, so the frames after it have no base.
    wait_key: bool,
    ts: Option<u32>,
    ticks: i64,
}

impl Depack {
    fn push(&mut self, p: &Rtp, gap: bool, out: &mut Vec<Frame>) {
        if self.codec.is_none() {
            self.codec = sniff(&p.data);
        }
        let Some(codec) = self.codec else { return };
        if gap {
            self.fragment = None;
            self.broken = true;
        }
        match self.ts {
            Some(ts) if ts != p.ts => {
                // The marker packet of the frame before did not come.
                self.finish(out);
                self.ticks += p.ts.wrapping_sub(ts) as i32 as i64;
            }
            _ => {}
        }
        self.ts = Some(p.ts);
        match codec {
            Codec::H264 => self.h264(&p.data),
            Codec::H265 => self.h265(&p.data),
        }
        if p.marker {
            self.finish(out);
        }
    }

    fn h264(&mut self, d: &[u8]) {
        match d.first().map(|b| b & 31) {
            Some(1..=23) => self.unit(d),
            Some(24) => self.aggregate(&d[1..]),
            Some(28) if d.len() > 2 => self.piece(d[1], &[d[0] & 0xE0 | d[1] & 31], &d[2..]),
            _ => {}
        }
    }

    fn h265(&mut self, d: &[u8]) {
        if d.len() < 3 {
            return;
        }
        match d[0] >> 1 & 63 {
            0..=47 => self.unit(d),
            48 => self.aggregate(&d[2..]),
            49 => self.piece(d[2], &[d[0] & 0x81 | (d[2] & 63) << 1, d[1]], &d[3..]),
            _ => {}
        }
    }

    fn aggregate(&mut self, mut d: &[u8]) {
        while d.len() > 2 {
            let n = u16::from_be_bytes([d[0], d[1]]) as usize;
            let Some(unit) = d.get(2..2 + n) else {
                self.broken = true;
                return;
            };
            self.unit(unit);
            d = &d[2 + n..];
        }
    }

    fn piece(&mut self, flags: u8, head: &[u8], d: &[u8]) {
        if flags & 0x80 != 0 {
            self.fragment = Some([head, d].concat());
        } else if let Some(f) = &mut self.fragment {
            f.extend_from_slice(d);
        } else {
            self.broken = true;
            // The type is known even when the start is lost: a key frame without it must hold the rest back.
            self.key |= self.is_key(head);
        }
        if flags & 0x40 != 0 {
            if let Some(f) = self.fragment.take() {
                self.unit(&f);
            }
        }
    }

    fn is_key(&self, unit: &[u8]) -> bool {
        match self.codec {
            Some(Codec::H265) => (16..=21).contains(&(unit[0] >> 1 & 63)),
            _ => unit[0] & 31 == 5,
        }
    }

    fn unit(&mut self, unit: &[u8]) {
        let Some(&first) = unit.first() else { return };
        let set = match self.codec {
            Some(Codec::H265) => match first >> 1 & 63 {
                n @ 32..=34 => Some(n as usize - 32),
                _ => None,
            },
            _ => match first & 31 {
                n @ 7..=8 => Some(n as usize - 6),
                _ => None,
            },
        };
        if let Some(i) = set {
            self.set(i, unit);
            self.has_sets |= i == 1;
        }
        self.key |= self.is_key(unit);
        self.au.extend_from_slice(&[0, 0, 0, 1]);
        self.au.extend_from_slice(unit);
    }

    fn set(&mut self, i: usize, unit: &[u8]) {
        if self.sets[i] == unit {
            return;
        }
        self.sets[i] = unit.to_vec();
        if i != 1 {
            return;
        }
        let name = match self.codec {
            Some(Codec::H265) => h265_name(unit),
            _ => unit.get(1..4).map(|b| format!("avc1.{:02x}{:02x}{:02x}", b[0], b[1], b[2])),
        };
        if let Some(name) = name.filter(|n| *n != self.config) {
            self.config = name.clone();
            self.new_config = Some(name);
        }
    }

    fn finish(&mut self, out: &mut Vec<Frame>) {
        let data = std::mem::take(&mut self.au);
        let key = std::mem::take(&mut self.key);
        let has_sets = std::mem::take(&mut self.has_sets);
        self.fragment = None;
        if std::mem::take(&mut self.broken) {
            self.wait_key |= key;
            return;
        }
        // Without an SPS there is nothing to configure the decoder with yet.
        if data.is_empty() || self.config.is_empty() || (self.wait_key && !key) {
            return;
        }
        self.wait_key = false;
        let mut whole = Vec::new();
        if key && !has_sets {
            for set in self.sets.iter().filter(|s| !s.is_empty()) {
                whole.extend_from_slice(&[0, 0, 0, 1]);
                whole.extend_from_slice(set);
            }
        }
        whole.extend_from_slice(&data);
        out.push(Frame { key, micros: (self.ticks.max(0) as u64) * 1000 / 90, data: whole });
    }
}

/// The WebCodecs name of an H.265 stream from its SPS, ISO/IEC 14496-15 annex E.
fn h265_name(sps: &[u8]) -> Option<String> {
    let mut b = Vec::new();
    let mut zeros = 0;
    for &x in sps.iter().take(24) {
        // 00 00 03 in the unit stands for 00 00.
        if x == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if x == 0 { zeros + 1 } else { 0 };
        b.push(x);
    }
    let p = b.get(3..15)?;
    let space = ["", "A", "B", "C"][(p[0] >> 6) as usize];
    let tier = if p[0] & 0x20 != 0 { 'H' } else { 'L' };
    let compat = u32::from_be_bytes([p[1], p[2], p[3], p[4]]).reverse_bits();
    let mut name = format!("hev1.{space}{}.{compat:X}.{tier}{}", p[0] & 31, p[11]);
    let used = p[5..11].iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
    for x in &p[5..5 + used] {
        name.push_str(&format!(".{x:X}"));
    }
    Some(name)
}

// ---- UDP

/// A key frame comes as one burst that the system's own buffer (64 KB on Windows) does not hold.
fn roomy(socket: &UdpSocket) {
    if let Err(e) = socket2::SockRef::from(socket).set_recv_buffer_size(4 << 20) {
        log::warn!("video UDP buffer: {e}");
    }
}

fn run_udp(port: u16, feed: &mut Feed) -> Result<(), String> {
    let socket = UdpSocket::bind(("0.0.0.0", port)).map_err(|e| {
        log::warn!("video UDP {port}: {e}");
        if e.kind() == std::io::ErrorKind::AddrInUse { "Another program uses this UDP port." } else { "This UDP port cannot be opened." }.to_string()
    })?;
    socket.set_read_timeout(Some(Duration::from_millis(200))).ok();
    roomy(&socket);
    let mut buf = vec![0u8; 65_536];
    // Sound can come on the same port as another payload type.
    let mut stream: Option<(u8, u32)> = None;
    let mut said = Instant::now();
    while feed.alive() {
        // A timeout, or Windows telling of an unreachable port: both mean wait for the next one.
        let Ok(n) = socket.recv(&mut buf) else { continue };
        let Some(p) = Rtp::parse(&buf[..n]) else {
            if stream.is_none() && said.elapsed() > Duration::from_secs(1) {
                said = Instant::now();
                feed.source.send(&message(STATUS, json!({"state": "open", "note": "Data comes to this port, but it is not RTP video."}).to_string().as_bytes()), None);
            }
            continue;
        };
        match stream {
            Some((kind, ssrc)) if p.kind == kind => {
                if p.ssrc != ssrc {
                    // The sender started again, maybe with another codec.
                    feed.order = Reorder::default();
                    feed.depack = Depack::default();
                    stream = Some((kind, p.ssrc));
                }
            }
            _ => match sniff(&p.data) {
                // A new payload type takes over only after a parameter set or fragment of a known codec.
                Some(codec) if stream.is_none() || feed.depack.codec != Some(codec) => {
                    feed.order = Reorder::default();
                    feed.depack = Depack::default();
                    stream = Some((p.kind, p.ssrc));
                }
                _ => continue,
            },
        }
        feed.packet(p);
    }
    Ok(())
}

// ---- RTSP

#[derive(Debug, PartialEq)]
struct Address {
    host: String,
    port: u16,
    user: String,
    pass: String,
    /// The URL without the name and password.
    url: String,
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `user:pass@` cut out of a URL's authority.
fn split_login(authority: &str) -> (String, String, &str) {
    match authority.rsplit_once('@') {
        Some((login, host)) => {
            let (user, pass) = login.split_once(':').unwrap_or((login, ""));
            (unescape(user), unescape(pass), host)
        }
        None => (String::new(), String::new(), authority),
    }
}

impl Address {
    fn parse(url: &str) -> Result<Address, &'static str> {
        const BAD: &str = "The address must start with rtsp:// and name a host.";
        if url.chars().any(|c| c.is_control() || c == ' ') {
            return Err(BAD);
        }
        let rest = url.get(..7).filter(|s| s.eq_ignore_ascii_case("rtsp://")).map(|_| &url[7..]).ok_or(BAD)?;
        let cut = rest.find(['/', '?']).unwrap_or(rest.len());
        let (user, pass, place) = split_login(&rest[..cut]);
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => (host, port.parse().map_err(|_| BAD)?),
            _ => (place, 554),
        };
        if host.is_empty() {
            return Err(BAD);
        }
        Ok(Address { host: host.trim_matches(['[', ']']).into(), port, user, pass, url: format!("rtsp://{place}{}", &rest[cut..]) })
    }
}

#[derive(Default, Debug)]
struct Track {
    codec: Option<Codec>,
    control: String,
    sets: Vec<Vec<u8>>,
}

/// The first video track of a session description.
fn video_track(sdp: &str) -> Option<Track> {
    let mut lines = sdp.lines().map(str::trim).skip_while(|l| !l.starts_with("m=video"));
    lines.next()?;
    let mut track = Track::default();
    for line in lines.take_while(|l| !l.starts_with("m=")) {
        if let Some(c) = line.strip_prefix("a=control:") {
            track.control = c.into();
        } else if line.starts_with("a=rtpmap:") {
            let line = line.to_ascii_uppercase();
            if line.contains(" H264/") {
                track.codec = Some(Codec::H264);
            } else if line.contains(" H265/") || line.contains(" HEVC/") {
                track.codec = Some(Codec::H265);
            }
        } else if let Some((_, args)) = line.strip_prefix("a=fmtp:").and_then(|l| l.split_once(' ')) {
            for (name, value) in args.split(';').filter_map(|a| a.trim().split_once('=')) {
                if name.starts_with("sprop-") {
                    track.sets.extend(value.split(',').filter_map(|v| B64.decode(v).or_else(|_| B64_BARE.decode(v)).ok()).filter(|v| !v.is_empty()));
                }
            }
        }
    }
    Some(track)
}

fn md5_hex(text: &str) -> String {
    use md5::Digest;
    md5::Md5::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// One `name="value"` or `name=value` of a challenge.
fn challenge<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split([',', ' ']).map(str::trim).find_map(|part| {
        let (k, _) = part.split_once('=')?;
        k.eq_ignore_ascii_case(name).then_some(())?;
        // Quoted values may hold spaces and commas, so take them from the whole line.
        let at = part.as_ptr() as usize - line.as_ptr() as usize + k.len() + 1;
        let value = &line[at..];
        Some(match value.strip_prefix('"') {
            Some(v) => v.split('"').next().unwrap_or(""),
            None => value.split([',', ' ']).next().unwrap_or(""),
        })
    })
}

fn authorization(line: &str, at: &Address, method: &str, uri: &str) -> String {
    if line.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("digest")) {
        let realm = challenge(line, "realm").unwrap_or("");
        let nonce = challenge(line, "nonce").unwrap_or("");
        let a1 = md5_hex(&format!("{}:{realm}:{}", at.user, at.pass));
        let a2 = md5_hex(&format!("{method}:{uri}"));
        let head = format!("Digest username=\"{}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\"", at.user);
        return if challenge(line, "qop").is_some() {
            let cnonce = uuid::Uuid::new_v4().simple().to_string();
            let answer = md5_hex(&format!("{a1}:{nonce}:00000001:{cnonce}:auth:{a2}"));
            format!("{head}, qop=auth, nc=00000001, cnonce=\"{cnonce}\", response=\"{answer}\"")
        } else {
            format!("{head}, response=\"{}\"", md5_hex(&format!("{a1}:{nonce}:{a2}")))
        };
    }
    format!("Basic {}", B64.encode(format!("{}:{}", at.user, at.pass)))
}

struct Reply {
    code: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

enum Part {
    Reply(Reply),
    Data(u8, Vec<u8>),
}

/// The next whole reply or interleaved packet at the start of `buf`.
fn take_part(buf: &mut Vec<u8>) -> Option<Part> {
    // Some cameras put stray bytes between packets.
    let start = buf.iter().position(|&b| b == b'$' || b.is_ascii_uppercase()).unwrap_or(buf.len());
    buf.drain(..start);
    if *buf.first()? == b'$' {
        let n = u16::from_be_bytes([*buf.get(2)?, *buf.get(3)?]) as usize;
        if buf.len() < 4 + n {
            return None;
        }
        let part = Part::Data(buf[1], buf[4..4 + n].to_vec());
        buf.drain(..4 + n);
        return Some(part);
    }
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    // A request from the server (rare) reads as code 0 and is passed over.
    let code = lines.next().filter(|l| l.starts_with("RTSP/")).and_then(|l| l.split(' ').nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers: Vec<_> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let n = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0).min(65_536);
    if buf.len() < end + 4 + n {
        return None;
    }
    let body = String::from_utf8_lossy(&buf[end + 4..end + 4 + n]).into_owned();
    buf.drain(..end + 4 + n);
    Some(Part::Reply(Reply { code, headers, body }))
}

struct Rtsp {
    at: Address,
    socket: TcpStream,
    buf: Vec<u8>,
    seq: u32,
    login: Option<String>,
    session: String,
}

const STOPPED: &str = "The camera stopped sending.";

impl Rtsp {
    fn open(url: &str) -> Result<Rtsp, String> {
        let at = Address::parse(url)?;
        let places = (at.host.as_str(), at.port).to_socket_addrs().map_err(|_| "This host was not found.")?;
        let socket = places.into_iter().find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(4)).ok()).ok_or("The camera does not answer at this address.")?;
        socket.set_nodelay(true).ok();
        socket.set_read_timeout(Some(Duration::from_millis(200))).ok();
        socket.set_write_timeout(Some(Duration::from_secs(4))).ok();
        Ok(Rtsp { at, socket, buf: Vec::new(), seq: 0, login: None, session: String::new() })
    }

    /// The bytes that are there now; false after a quiet 200 ms.
    fn fill(&mut self) -> Result<bool, String> {
        let mut b = [0u8; 16_384];
        match self.socket.read(&mut b) {
            Ok(0) => Err(STOPPED.into()),
            Ok(n) => {
                self.buf.extend_from_slice(&b[..n]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => Ok(false),
            Err(_) => Err(STOPPED.into()),
        }
    }

    fn send(&mut self, method: &str, uri: &str, extra: &str) -> Result<(), String> {
        self.seq += 1;
        let mut text = format!("{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: ArduLoops\r\n{extra}", self.seq);
        if !self.session.is_empty() {
            text += &format!("Session: {}\r\n", self.session);
        }
        if let Some(line) = &self.login {
            text += &format!("Authorization: {}\r\n", authorization(line, &self.at, method, uri));
        }
        self.socket.write_all((text + "\r\n").as_bytes()).map_err(|_| STOPPED.to_string())
    }

    fn call(&mut self, method: &str, uri: &str, extra: &str) -> Result<Reply, String> {
        for _ in 0..2 {
            self.send(method, uri, extra)?;
            let started = Instant::now();
            let reply = loop {
                match take_part(&mut self.buf) {
                    Some(Part::Reply(r)) if r.code >= 200 && r.header("cseq").is_none_or(|c| c == self.seq.to_string()) => break r,
                    Some(_) => continue,
                    None if started.elapsed() > Duration::from_secs(6) => return Err("The camera does not answer at this address.".into()),
                    None => {
                        self.fill()?;
                    }
                }
            };
            if reply.code != 401 {
                return Ok(reply);
            }
            let ask: Vec<_> = reply.headers.iter().filter(|(k, _)| k == "www-authenticate").map(|(_, v)| v.clone()).collect();
            let line = ask.iter().find(|v| v.to_ascii_lowercase().starts_with("digest")).or(ask.first()).cloned();
            // The same answer again is a wrong password; a new nonce gets one more try.
            if self.at.user.is_empty() || line.is_none() || line == self.login {
                break;
            }
            self.login = line;
        }
        Err("The camera wants a name and password: rtsp://name:password@host/…".into())
    }
}

fn refused(reply: &Reply) -> Result<(), String> {
    match reply.code {
        200..=299 => Ok(()),
        404 => Err("The camera has no stream at this path.".into()),
        code => {
            log::warn!("video RTSP: the camera answered {code}");
            Err("The camera refused the stream.".into())
        }
    }
}

fn udp_pair() -> Option<(UdpSocket, UdpSocket, u16)> {
    (0..20).find_map(|_| {
        let a = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
        let port = a.local_addr().ok()?.port();
        (port % 2 == 0 && port < u16::MAX).then_some(())?;
        Some((a, UdpSocket::bind(("0.0.0.0", port + 1)).ok()?, port))
    })
}

fn run_rtsp(url: &str, feed: &mut Feed) -> Result<(), String> {
    let mut c = Rtsp::open(url)?;
    let page = c.at.url.clone();
    let reply = c.call("DESCRIBE", &page, "Accept: application/sdp\r\n")?;
    refused(&reply)?;
    let track = video_track(&reply.body).ok_or("This stream has no video.")?;
    if track.codec.is_none() {
        return Err("This video is neither H.264 nor H.265.".into());
    }
    let base = reply.header("content-base").or(reply.header("content-location")).unwrap_or(&page).trim_end_matches('/').to_string();
    let control = match track.control.as_str() {
        "" | "*" => page.clone(),
        c if c.to_ascii_lowercase().starts_with("rtsp://") => c.to_string(),
        c => format!("{base}/{}", c.trim_start_matches('/')),
    };
    feed.depack.codec = track.codec;
    for set in &track.sets {
        feed.depack.unit(set);
    }
    // The description's sets are only stored; the first frame starts clean.
    feed.depack.au.clear();
    feed.depack.has_sets = false;

    // Over the same connection first: it passes firewalls and loses nothing.
    let mut udp = None;
    let mut setup = c.call("SETUP", &control, "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n")?;
    if setup.code == 461 {
        let (a, b, port) = udp_pair().ok_or("This UDP port cannot be opened.")?;
        setup = c.call("SETUP", &control, &format!("Transport: RTP/AVP;unicast;client_port={port}-{}\r\n", port + 1))?;
        a.set_read_timeout(Some(Duration::from_millis(100))).ok();
        roomy(&a);
        c.socket.set_nonblocking(true).ok();
        udp = Some((a, b));
    }
    refused(&setup)?;
    let session = setup.header("session").unwrap_or("").to_string();
    c.session = session.split(';').next().unwrap_or("").trim().to_string();
    let hold = challenge(&session.replace(';', ","), "timeout").and_then(|v| v.parse::<u64>().ok()).unwrap_or(60).clamp(10, 120);
    let channel = setup.header("transport").and_then(|t| t.split("interleaved=").nth(1)).and_then(|t| t.split(['-', ';', ',']).next()).and_then(|n| n.trim().parse::<u8>().ok()).unwrap_or(0);
    let peer: Option<IpAddr> = c.socket.peer_addr().ok().map(|a| a.ip());
    refused(&c.call("PLAY", &base, "Range: npt=0.000-\r\n")?)?;

    let mut kept = Instant::now();
    let mut heard = Instant::now();
    let mut kind: Option<u8> = None;
    let mut buf = vec![0u8; 65_536];
    while feed.alive() {
        if kept.elapsed() > Duration::from_secs(hold / 2) {
            kept = Instant::now();
            c.send("OPTIONS", &page, "")?;
        }
        if heard.elapsed() > Duration::from_secs(8) {
            return Err(STOPPED.into());
        }
        let mut packets = Vec::new();
        if let Some((socket, _)) = &udp {
            if let Ok((n, from)) = socket.recv_from(&mut buf) {
                if Some(from.ip()) == peer {
                    packets.push(buf[..n].to_vec());
                }
            }
            // The control connection only has replies to read, and it must not hold the video.
            c.fill()?;
            while take_part(&mut c.buf).is_some() {}
        } else {
            c.fill()?;
            while let Some(part) = take_part(&mut c.buf) {
                match part {
                    Part::Data(ch, data) if ch == channel => packets.push(data),
                    _ => {}
                }
            }
        }
        for p in packets.iter().filter_map(|b| Rtp::parse(b)) {
            heard = Instant::now();
            if *kind.get_or_insert(p.kind) == p.kind {
                feed.packet(p);
            }
        }
    }
    let _ = c.send("TEARDOWN", &base, "");
    Ok(())
}

// ---- WebRTC: the page makes the connection, the bridge only passes the offer (WHEP), so that a server
// without CORS headers and an address with a password work too.

pub fn whep(url: &str, offer: &str) -> Result<String, String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").filter(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")).ok_or("The address must start with http:// or https://.")?;
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (user, pass, host) = split_login(&rest[..cut]);
    let mut call = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build().post(&format!("{scheme}://{host}{}", &rest[cut..])).set("Content-Type", "application/sdp").set("Accept", "application/sdp");
    if !user.is_empty() {
        call = call.set("Authorization", &format!("Basic {}", B64.encode(format!("{user}:{pass}"))));
    }
    match call.send_string(offer) {
        Ok(r) => r.into_string().ok().filter(|s| s.starts_with("v=")).ok_or_else(|| "This address does not answer as a WebRTC (WHEP) server.".into()),
        Err(ureq::Error::Status(401 | 403, _)) => Err("The server wants a name and password: http://name:password@host/…".into()),
        Err(ureq::Error::Status(404, _)) => Err("The server has no stream at this path, or nothing is sent to it now.".into()),
        Err(ureq::Error::Status(..)) => Err("This address does not answer as a WebRTC (WHEP) server.".into()),
        Err(_) => Err("The server does not answer at this address.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtp(seq: u16, ts: u32, marker: bool, data: &[u8]) -> Rtp {
        Rtp { kind: 96, marker, seq, ts, ssrc: 1, data: data.to_vec() }
    }

    fn run(packets: &[Rtp]) -> (Depack, Vec<Frame>) {
        let (mut order, mut depack, mut out) = (Reorder::default(), Depack::default(), Vec::new());
        for p in packets {
            for (p, gap) in order.push(p.clone()) {
                depack.push(&p, gap, &mut out);
            }
        }
        (depack, out)
    }

    const SPS: [u8; 5] = [0x67, 0x42, 0xC0, 0x1F, 0x8C];

    #[test]
    fn rtp_header_with_extension_and_padding() {
        let mut b = vec![0xB0, 0xE0, 0, 7, 0, 0, 0, 9, 0, 0, 0, 1, 0xBE, 0xDE, 0, 1, 1, 2, 3, 4, 0x65, 0x88];
        b.extend([0, 2]);
        let p = Rtp::parse(&b).unwrap();
        assert_eq!((p.kind, p.marker, p.seq, p.ts, p.data), (96, true, 7, 9, vec![0x65, 0x88]));
        assert!(Rtp::parse(&[0, 0, 0, 1, 0x67, 1, 2, 3, 4, 5, 6, 7, 8]).is_none());
        assert!(Rtp::parse(&[0xB0; 12]).is_none());
    }

    #[test]
    fn h264_frames_from_single_aggregate_and_fragments() {
        let stap = [&[0x78, 0, 5][..], &SPS, &[0, 2, 0x68, 0xCE]].concat();
        let (d, out) = run(&[
            rtp(1, 0, false, &stap),
            rtp(2, 0, false, &[0x7C, 0x85, 1, 2]),
            rtp(4, 0, true, &[0x7C, 0x45, 5, 6]), // out of order
            rtp(3, 0, false, &[0x7C, 0x05, 3, 4]),
            rtp(5, 3000, true, &[0x41, 9]),
            rtp(6, 6000, true, &[0x65, 7]), // a key frame without its own sets
        ]);
        assert_eq!(d.config, "avc1.42c01f");
        assert_eq!(out.iter().map(|f| (f.key, f.micros)).collect::<Vec<_>>(), [(true, 0), (false, 33_333), (true, 66_666)]);
        let sets = [&[0, 0, 0, 1][..], &SPS, &[0, 0, 0, 1, 0x68, 0xCE, 0, 0, 0, 1]].concat();
        assert_eq!(out[0].data, [&sets[..], &[0x65, 1, 2, 3, 4, 5, 6]].concat());
        assert_eq!(out[1].data, [0, 0, 0, 1, 0x41, 9]);
        assert_eq!(out[2].data, [&sets[..], &[0x65, 7]].concat());
    }

    #[test]
    fn a_lost_key_frame_holds_the_frames_after_it() {
        let mut p = vec![rtp(1, 0, false, &SPS), rtp(2, 0, true, &[0x65, 1]), rtp(3, 3000, false, &[0x7C, 0x85, 1])];
        // 4 is lost
        p.push(rtp(5, 3000, true, &[0x7C, 0x45, 3]));
        p.extend((6..15).map(|n| rtp(n, 3000 * (n as u32 - 4), true, &[0x41, n as u8])));
        p.push(rtp(15, 60_000, true, &[0x65, 2]));
        let (_, out) = run(&p);
        assert_eq!(out.iter().map(|f| f.key).collect::<Vec<_>>(), [true, true]);
    }

    #[test]
    fn a_lost_plain_frame_costs_only_itself() {
        let mut p = vec![rtp(65_534, 0, false, &SPS), rtp(65_535, 0, true, &[0x65, 1])];
        p.extend((1..12).map(|n| rtp(n, 3000 * n as u32, true, &[0x41, n as u8])));
        let (mut order, mut lost) = (Reorder::default(), 0);
        for x in &p {
            order.push(x.clone());
            lost = order.lost;
        }
        assert_eq!(lost, 1);
        let (_, out) = run(&p);
        assert!(out.len() >= 10, "{}", out.len());
    }

    #[test]
    fn h265_names_and_fragments() {
        // Main profile, level 4.0, as x265 writes it.
        let sps = [0x42, 1, 1, 1, 0x60, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 3, 0, 0x78, 0xA0, 3, 0xC0, 0x80, 0x10, 0xE5];
        assert_eq!(h265_name(&sps).as_deref(), Some("hev1.1.6.L120.90"));
        assert_eq!(sniff(&[0x40, 1, 0xC]), Some(Codec::H265));
        assert_eq!(sniff(&SPS), Some(Codec::H264));
        assert_eq!(sniff(&[0x02, 1, 0xC]), None);
        let (_, out) = run(&[rtp(1, 0, false, &sps), rtp(2, 0, false, &[0x62, 1, 0x93, 7]), rtp(3, 0, true, &[0x62, 1, 0x53, 8]), rtp(4, 3000, true, &[0x02, 1, 9])]);
        assert_eq!(out.iter().map(|f| f.key).collect::<Vec<_>>(), [true, false]);
        assert!(out[0].data.ends_with(&[0, 0, 0, 1, 0x26, 1, 7, 8]));
    }

    #[test]
    fn rtsp_address_login_and_description() {
        let a = Address::parse("rtsp://me:p%40s@10.0.0.2/live?x=1").unwrap();
        assert_eq!((a.host.as_str(), a.port, a.user.as_str(), a.pass.as_str(), a.url.as_str()), ("10.0.0.2", 554, "me", "p@s", "rtsp://10.0.0.2/live?x=1"));
        assert_eq!(Address::parse("RTSP://cam:8554").unwrap().port, 8554);
        for bad in ["http://x/", "rtsp://", "rtsp://a b/", "rtsp://h/\r\nX: 1"] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
        // RFC 2617's own example, without qop.
        let line = "Digest realm=\"testrealm@host.com\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\"";
        let at = Address { host: String::new(), port: 0, user: "Mufasa".into(), pass: "Circle Of Life".into(), url: String::new() };
        assert!(authorization(line, &at, "GET", "/dir/index.html").ends_with("response=\"670fd8c2df070c60b045671b8b24ff02\""));
        let t = video_track("v=0\r\nm=audio 0 RTP/AVP 0\r\na=control:a\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1; sprop-parameter-sets=Z0LAH4w=,aM4=\r\na=control:trackID=1\r\n").unwrap();
        assert_eq!((t.codec, t.control.as_str(), t.sets.len()), (Some(Codec::H264), "trackID=1", 2));
        assert_eq!(t.sets[0], SPS);
        assert!(video_track("m=audio 0 RTP/AVP 0").is_none());
    }

    #[test]
    fn replies_and_packets_share_the_connection() {
        let mut b = b"$\x00\x00\x02ab$\x01\x00\x01cRTSP/1.0 200 OK\r\nCSeq: 3\r\nContent-Length: 2\r\n\r\nhi$\x00\x00".to_vec();
        assert!(matches!(take_part(&mut b), Some(Part::Data(0, d)) if d == b"ab"));
        assert!(matches!(take_part(&mut b), Some(Part::Data(1, _))));
        assert!(matches!(take_part(&mut b), Some(Part::Reply(r)) if r.code == 200 && r.body == "hi" && r.header("cseq") == Some("3")));
        assert!(take_part(&mut b).is_none());
        assert_eq!(b.len(), 3);
    }

    #[test]
    fn asks() {
        assert_eq!(ask(&json!({"kind": "udp", "port": 5600})), Ok(Ask::Udp(5600)));
        assert!(ask(&json!({"kind": "udp", "port": 0})).is_err());
        assert!(ask(&json!({"kind": "rtsp", "url": "http://x"})).is_err());
        assert!(ask(&json!({})).is_err());
    }
}
