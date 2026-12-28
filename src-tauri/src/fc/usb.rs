//! Talks to a board that runs Betaflight or iNav: MSP for its identity, its command line for the whole configuration.
use super::dump::{self, Dump};
use crate::firmware_native::{need, port, ports, Port};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

const MSP_FC_VARIANT: u8 = 2;
const MSP_FC_VERSION: u8 = 3;
const MSP_BOARD_INFO: u8 = 4;
const MSP_REBOOT: u8 = 68;
const MSP_UID: u8 = 160;

pub struct Identity {
    pub variant: String,
    pub version: String,
    pub board: String,
    pub uid: String,
}

type Serial = Box<dyn serialport::SerialPort>;

fn open(name: &str) -> Result<Serial, String> {
    serialport::new(name, 115_200).timeout(Duration::from_millis(100)).open().map_err(|e| {
        format!("{name} could not be opened ({e}). Another program may hold it: Betaflight Configurator, a ground station, or this app's own link")
    })
}

fn frame(command: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'$', b'M', b'<', payload.len() as u8, command];
    out.extend_from_slice(payload);
    let sum = out[3..].iter().fold(0, |a, b| a ^ b);
    out.push(sum);
    out
}

/// Finds one reply to `command` in what arrived: Ok(None) while it is incomplete.
fn reply(bytes: &[u8], command: u8) -> Result<Option<Vec<u8>>, String> {
    let mut at = 0;
    while let Some(i) = bytes[at..].windows(2).position(|w| w == b"$M") {
        let f = &bytes[at + i..];
        if f.len() < 6 {
            return Ok(None);
        }
        let len = f[3] as usize;
        if f.len() < 6 + len {
            return Ok(None);
        }
        let good = f[3..5 + len].iter().fold(0, |a, b| a ^ b) == f[5 + len];
        if good && f[4] == command {
            return if f[2] == b'>' { Ok(Some(f[5..5 + len].to_vec())) } else { Err(format!("The board refused MSP command {command}")) };
        }
        at += i + 2;
    }
    Ok(None)
}

fn msp(s: &mut Serial, command: u8, payload: &[u8]) -> Result<Vec<u8>, String> {
    s.write_all(&frame(command, payload)).map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_millis(1500);
    let (mut got, mut buf) = (Vec::new(), [0u8; 512]);
    while Instant::now() < end {
        if let Ok(n) = s.read(&mut buf) {
            got.extend_from_slice(&buf[..n]);
        }
        if let Some(r) = reply(&got, command)? {
            return Ok(r);
        }
    }
    Err("No MSP reply: this port is not a board that runs Betaflight or iNav, or its command line is open".into())
}

/// `BOARD_INFO`: 4 characters, revision, type, capabilities, then the target, board and maker names with their lengths.
fn board_name(info: &[u8]) -> String {
    let mut at = 8;
    let mut next = || {
        let len = *info.get(at)? as usize;
        let text = info.get(at + 1..at + 1 + len)?;
        at += 1 + len;
        Some(String::from_utf8_lossy(text).to_string())
    };
    let target = next().unwrap_or_default();
    match next() {
        Some(name) if !name.is_empty() => name,
        _ => target,
    }
}

fn identify(s: &mut Serial) -> Result<Identity, String> {
    let _ = s.clear(serialport::ClearBuffer::All);
    let variant = String::from_utf8_lossy(&msp(s, MSP_FC_VARIANT, &[])?).to_string();
    let v = msp(s, MSP_FC_VERSION, &[])?;
    let version = match v.as_slice() {
        // 2025 and later: a two-digit year, then the text form.
        [_, _, _, len, rest @ ..] if *len as usize == rest.len() && !rest.is_empty() => String::from_utf8_lossy(rest).to_string(),
        [a, b, c, ..] => format!("{a}.{b}.{c}"),
        _ => String::new(),
    };
    let board = board_name(&msp(s, MSP_BOARD_INFO, &[])?);
    let uid = msp(s, MSP_UID, &[]).map(|b| b.chunks(4).map(|w| w.iter().rev().map(|x| format!("{x:02x}")).collect::<String>()).collect()).unwrap_or_default();
    Ok(Identity { variant, version, board, uid })
}

pub fn firmware_of(variant: &str) -> &'static str {
    match variant {
        "BTFL" => "betaflight",
        "INAV" => "inav",
        "ARDU" => "ardupilot",
        _ => "other",
    }
}

/// Sends one command and reads until the prompt comes back.
fn cli(s: &mut Serial, command: &str) -> Result<String, String> {
    s.write_all(format!("{command}\n").as_bytes()).map_err(|e| e.to_string())?;
    read_prompt(s)
}

fn read_prompt(s: &mut Serial) -> Result<String, String> {
    let begin = Instant::now();
    let (mut got, mut buf, mut last) = (Vec::new(), [0u8; 4096], Instant::now());
    loop {
        match s.read(&mut buf) {
            Ok(n) if n > 0 => {
                got.extend_from_slice(&buf[..n]);
                last = Instant::now();
            }
            Err(e) if e.kind() != std::io::ErrorKind::TimedOut => return Err(format!("The board stopped answering: {e}")),
            _ => {}
        }
        let quiet = last.elapsed();
        if got.ends_with(b"\n# ") && quiet > Duration::from_millis(250) {
            break;
        }
        if quiet > Duration::from_secs(3) || begin.elapsed() > Duration::from_secs(45) {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&got).replace('\r', ""))
}

pub struct Reading {
    pub port: Port,
    pub identity: Identity,
    pub text: String,
    pub diff: String,
    pub dump: Dump,
}

/// Reads the identity and the whole configuration. Nothing on the board is changed.
pub fn read(name: &str) -> Result<Reading, String> {
    let port = port(name)?;
    let mut s = open(name)?;
    let identity = identify(&mut s)?;
    let firmware = firmware_of(&identity.variant);
    need(firmware != "ardupilot", "This board already runs ArduPilot")?;
    need(firmware != "other", format!("The board reports firmware `{}`; only Betaflight and iNav are read", identity.variant))?;
    s.write_all(b"#").map_err(|e| e.to_string())?;
    let hello = read_prompt(&mut s)?;
    need(hello.contains("CLI"), "The board did not open its command line")?;
    let body = (|| {
        let mut text = cli(&mut s, "version")?;
        text.push_str(&cli(&mut s, "status")?);
        // `dump all` holds every profile; a version without it answers `dump` the same way.
        text.push_str(&cli(&mut s, "dump all")?);
        let diff = cli(&mut s, "diff all")?;
        Ok::<_, String>((text, diff))
    })();
    // `noreboot` is known since Betaflight 4.4. Others restart without saving, which also changes nothing.
    let _ = s.write_all(b"exit noreboot\n");
    std::thread::sleep(Duration::from_millis(300));
    let (text, diff) = body?;
    let mut dump = dump::parse(&text);
    dump.changed = Some(dump::changed(&diff));
    dump.firmware = firmware.into();
    if dump.board.is_empty() {
        dump.board = identity.board.clone();
    }
    need(dump.settings.len() > 100, "The configuration came back incomplete; read it again")?;
    Ok(Reading { port, identity, text, diff, dump })
}

/// Restarts the board into the STM32 ROM bootloader, after checking that it is still the board of the plan.
pub fn reboot_to_dfu(expected: &Port, uid: &str) -> Result<(), String> {
    let now = port(&expected.port)?;
    need(now == *expected, "Another USB device is on this port now; read the board again")?;
    let mut s = open(&expected.port)?;
    let id = identify(&mut s)?;
    need(uid.is_empty() || id.uid == uid, "Another board is on this port now; read the board again")?;
    if firmware_of(&id.variant) == "inav" {
        s.write_all(b"#").map_err(|e| e.to_string())?;
        read_prompt(&mut s)?;
        s.write_all(b"dfu\n").map_err(|e| e.to_string())?;
    } else {
        // 1 is the ROM bootloader.
        s.write_all(&frame(MSP_REBOOT, &[1])).map_err(|e| e.to_string())?;
    }
    let _ = s.flush();
    std::thread::sleep(Duration::from_millis(400));
    Ok(())
}

/// USB serial ports, each with the firmware that answers on it, and boards that wait in DFU.
pub fn devices() -> Value {
    let rows: Vec<Value> = ports()
        .into_iter()
        .map(|p| {
            let answer = open(&p.port).and_then(|mut s| identify(&mut s));
            match answer {
                Ok(id) => json!({ "port": p.port, "description": p.description, "firmware": firmware_of(&id.variant), "version": id.version, "board": id.board }),
                Err(e) => json!({ "port": p.port, "description": p.description, "firmware": Value::Null, "reason": e }),
            }
        })
        .collect();
    let (dfu, problem) = match super::dfu::present() {
        Ok(list) => (list, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    json!({ "ports": rows, "dfu": dfu, "dfu_error": problem })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msp_frames_are_built_and_found() {
        assert_eq!(frame(2, &[]), b"$M<\x00\x02\x02");
        let mut r = b"noise$M>\x04\x02BTFL".to_vec();
        r.push(r[8..].iter().fold(0, |a, b| a ^ b));
        assert_eq!(reply(&r, 2).unwrap().unwrap(), b"BTFL");
        assert!(reply(&r[..10], 2).unwrap().is_none());
        assert!(reply(b"$M!\x00\x44\x44", 0x44).is_err());
    }

    #[test]
    fn board_info_of_a_real_board() {
        let info = b"F405\x00\x00\x02A\tSTM32F405\x0fSPEEDYBEEF405V3\x04SPBE";
        assert_eq!(board_name(info), "SPEEDYBEEF405V3");
        assert_eq!(board_name(b"SB43\x00\x00\x00\x00\x0fSPEEDYBEEF405V3"), "SPEEDYBEEF405V3");
    }
}
