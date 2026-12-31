//! The assistant's and the app's calls for moving a board over: read, compare, translate, draft, and the DFU flash plan.
use super::{boards, draft, dump::{self, Dump}, hex, hw::{self, Hw}, translate};
use crate::firmware_native::{field, load, local, need, now, request, save, sha, Port};
use serde_json::{json, Value};
use std::fs;
use uuid::Uuid;

const FLASH_START: u32 = 0x0800_0000;

struct Record {
    id: String,
    meta: Value,
    text: String,
    dump: Dump,
}

fn record(a: &Value) -> Result<Record, String> {
    let id = field(a, "read_id")?.to_string();
    let dir = local("fc-reads", &id)?;
    let meta = load(&dir.join("record.json")).map_err(|_| "No such read_id; read the board first")?;
    let text = fs::read_to_string(dir.join("dump.txt")).map_err(|e| e.to_string())?;
    let mut dump = dump::parse(&text);
    dump.firmware = meta["firmware"].as_str().unwrap_or(&dump.firmware).into();
    dump.changed = fs::read_to_string(dir.join("diff.txt")).ok().map(|t| dump::changed(&t));
    Ok(Record { id, meta, text, dump })
}

/// The newest read of each board on this computer: after the flash, and in another chat, its settings are still here.
#[cfg(not(target_os = "android"))]
fn saved_reads() -> Value {
    let mut rows: Vec<Value> = fs::read_dir(crate::firmware_native::root().join("fc-reads")).into_iter().flatten().flatten()
        .filter_map(|e| load(&e.path().join("record.json")).ok())
        .filter(|m| m["uid"].as_str().is_some_and(|u| !u.is_empty()))
        .collect();
    rows.sort_by(|a, b| b["read_at"].as_f64().unwrap_or(0.).total_cmp(&a["read_at"].as_f64().unwrap_or(0.)));
    let mut seen = std::collections::BTreeSet::new();
    rows.retain(|m| seen.insert(m["uid"].to_string()));
    rows.iter().take(5).map(|m| json!({
        "read_id": m["read_id"], "firmware": m["firmware"], "board": m["board"],
        "controller_key": m["uid"].as_str().unwrap_or("").to_ascii_uppercase(),
        "days_ago": ((now() - m["read_at"].as_f64().unwrap_or(0.)) / 86400.).floor(),
    })).collect()
}

/// A write over DFU that got as far as its copy of the old flash: what this computer can put back.
struct Copied {
    plan_id: String,
    at: f64,
    uid: String,
    /// What the copy holds, or None when nobody knows.
    was: Option<String>,
    /// The copy is what an interrupted write left behind.
    partial: bool,
    /// What the write itself put on the chip; None when it did not finish.
    wrote: Option<String>,
}

/// Newest first.
fn copies() -> Vec<Copied> {
    let mut rows: Vec<Copied> = fs::read_dir(crate::firmware_native::root().join("flash-plans")).into_iter().flatten().flatten()
        .filter_map(|e| {
            let kept = load(&e.path().join("backup.json")).ok()?;
            let plan = load(&e.path().join("plan.json")).ok()?;
            let status = load(&e.path().join("status.json")).unwrap_or_default();
            Some(Copied {
                plan_id: plan["plan_id"].as_str()?.into(),
                at: kept["at"].as_f64().unwrap_or(0.),
                uid: plan["uid"].as_str().unwrap_or("").into(),
                was: kept["was"].as_str().map(Into::into),
                partial: kept["partial"] == true,
                wrote: (status["state"] == "written_verified").then(|| plan.pointer("/firmware/description").and_then(Value::as_str).unwrap_or("").into()),
            })
        })
        .collect();
    rows.sort_by(|a, b| b.at.total_cmp(&a.at));
    rows
}

/// What the flash of this chip holds before a write, for the name of its copy, and whether it is a broken image.
/// `read_at`: when the old firmware last answered on USB. It was whole then, so only a later write changes the answer.
fn contents(read: Option<&str>, read_at: f64, uid: &str, copies: &[Copied]) -> (Option<String>, bool) {
    let last = copies.iter().find(|c| !uid.is_empty() && c.uid == uid);
    match last {
        Some(c) if c.at > read_at => (c.wrote.clone(), c.wrote.is_none()),
        _ => (read.map(Into::into), false),
    }
}

#[cfg(not(target_os = "android"))]
fn saved_firmware() -> Value {
    copies().iter().filter(|c| !c.partial && c.was.is_some()).take(5).map(|c| json!({
        "restore_plan_id": c.plan_id, "firmware": c.was, "controller_key": c.uid.to_ascii_uppercase(), "days_ago": ((now() - c.at) / 86400.).floor(),
    })).collect()
}

/// Whether the serial number a chip shows in DFU mode is that of the board that was read. Only the F4 bootloader is
/// known to compute it from the chip id; others, such as the H7, show one constant number on every chip, and there
/// a different number says nothing.
fn same_chip(mcu: &str, uid: &str, serial: &str) -> Option<bool> {
    let same = super::dfu::serial_of(uid)?.eq_ignore_ascii_case(serial);
    (same || mcu.starts_with("STM32F4")).then_some(same)
}

fn store(text: &str, diff: Option<&str>, dump: &Dump, port: Option<&Port>, uid: &str) -> Result<Value, String> {
    let id = Uuid::new_v4().simple().to_string();
    let dir = local("fc-reads", &id)?;
    let file = dir.join("dump.txt");
    fs::write(&file, text).map_err(|e| e.to_string())?;
    if let Some(diff) = diff {
        fs::write(dir.join("diff.txt"), diff).map_err(|e| e.to_string())?;
    }
    save(&dir.join("record.json"), &json!({ "read_id": id, "firmware": dump.firmware, "board": dump.board, "port": port, "uid": uid, "read_at": now() }))?;
    Ok(json!({
        "read_id": id, "firmware": dump.firmware, "version": dump.version, "board": dump.board, "maker": dump.manufacturer,
        "mcu": dump.mcu, "gyro": dump.gyro, "barometer": dump.baro, "mixer": dump.mixer, "motors": dump.motors(),
        "ports": dump.ports.iter().map(|(n, f)| (format!("UART{n}"), json!(f))).collect::<serde_json::Map<_, _>>(),
        "features": dump.features, "receiver": dump.get("serialrx_provider"), "switches": dump.aux.len(),
        "settings": dump.settings.len(), "file": file.display().to_string(),
        "note": crate::outline::note!(
            "The whole `dump all` text is saved in file on this computer; it restores the old setup when pasted into the command line of the same firmware. Nothing on the board changed.",
            "`gyro`, `barometer`: the chips the old firmware found.",
            "`gyro` null: the old firmware did not say.",
            "`barometer` null: the old firmware did not say.",
        ),
    }))
}

/// The wiring behind a dump. iNav does not print pins: they come from its source for this target and version.
fn wiring(d: &Dump) -> Result<Hw, String> {
    if d.firmware != "inav" {
        return Ok(hw::from_dump(d));
    }
    let clean = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && !s.contains("..");
    need(clean(&d.board) && clean(&d.version), "The dump names no iNav target or version")?;
    let base = format!("https://raw.githubusercontent.com/iNavFlight/inav/{}/src/main/target/{}", d.version, d.board);
    let get = |f: &str| crate::research::text_file(&format!("{base}/{f}"));
    let header = get("target.h").map_err(|e| format!("The iNav source has no folder for target {} at {} ({e}), so its wiring is not known", d.board, d.version))?;
    let source = get("target.c").unwrap_or_default();
    let mcu = if d.mcu.is_empty() { get("CMakeLists.txt").unwrap_or_default() } else { d.mcu.clone() };
    let mut hw = hw::from_inav(&d.board, &mcu, &header, &source);
    // The target lists every gyro that may be fitted; `status` names the one that is.
    if let Some(g) = &d.gyro {
        let fitted: Vec<_> = hw.imus.iter().filter(|i| i.chip == *g).cloned().collect();
        if !fitted.is_empty() {
            hw.imus = fitted;
        }
    }
    if let Some(b) = &d.baro {
        hw.baros = vec![b.clone()];
    }
    Ok(hw)
}

pub fn migrate(a: &Value) -> Result<Value, String> {
    match field(a, "action")? {
        #[cfg(not(target_os = "android"))]
        "devices" => {
            let mut v = super::usb::devices();
            v["saved_reads"] = saved_reads();
            v["saved_firmware"] = saved_firmware();
            Ok(v)
        }
        #[cfg(not(target_os = "android"))]
        "read" => {
            let r = super::usb::read(field(a, "port")?)?;
            store(&r.text, Some(&r.diff), &r.dump, Some(&r.port), &r.identity.uid)
        }
        #[cfg(target_os = "android")]
        "devices" | "read" => Err("Reading a Betaflight or iNav board needs a computer; `import` takes the text of a dump".into()),
        "import" => {
            let text = field(a, "text")?;
            need(text.len() < 1_000_000, "The text is too long")?;
            let d = dump::parse(text);
            need(!d.firmware.is_empty() && !d.settings.is_empty(), "This is not a `dump all` or `diff all` of Betaflight or iNav")?;
            // A pasted `diff` is itself the list of what the user changed; a dump does not tell.
            let is_diff = text.lines().any(|l| l.trim_start_matches(['#', ' ']).starts_with("diff"));
            store(text, is_diff.then_some(text), &d, None, "")
        }
        "compare" => compare(a),
        "settings" => {
            let r = record(a)?;
            let vehicle = a["vehicle"].as_str().unwrap_or("copter");
            let board = match a["board"].as_str() {
                Some(name) => Some(boards::find(name).ok_or_else(|| format!("ArduPilot has no board {name}"))?),
                None => None,
            };
            let mut v = translate::translate(&r.dump, board, vehicle, a["cells"].as_u64().filter(|c| (1..=14).contains(c)).map(|c| c as u32), a["prop_in"].as_f64().filter(|p| (1. ..=40.).contains(p)));
            v["read_id"] = json!(r.id);
            if let Some(text) = board.and_then(|b| boards::readme(&b.board)) {
                v["board_readme"] = json!(translate::readme_lines(&v, &text));
            }
            Ok(v)
        }
        "hwdef_draft" => {
            let r = record(a)?;
            let hw = wiring(&r.dump)?;
            let files = draft::draft(&r.dump, &hw, &boards::donors(&hw)?)?;
            let dir = local("fc-reads", &r.id)?.join("hwdef");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::write(dir.join("hwdef.dat"), &files.hwdef).map_err(|e| e.to_string())?;
            fs::write(dir.join("hwdef-bl.dat"), &files.bootloader).map_err(|e| e.to_string())?;
            Ok(json!({
                "read_id": r.id, "folder": dir.display().to_string(), "hwdef": files.hwdef, "hwdef_bl": files.bootloader, "open_points": files.open, "taken_from": files.donors,
                "note": crate::outline::note!(
                    "A draft for a new port, not a firmware. The official build service builds only the boards of its catalog, so a new board is built from the ArduPilot source with these two files in `libraries/AP_HAL_ChibiOS/hwdef/<name>/`: first the bootloader (`Tools/scripts/build_bootloaders.py <name>`), then the vehicle.",
                    "`open_points`: what a person has to settle on the bench before a motor is connected.",
                ),
            }))
        }
        _ => Err("Unknown migration action".into()),
    }
}

fn compare(a: &Value) -> Result<Value, String> {
    let r = record(a)?;
    let yours = wiring(&r.dump)?;
    let motors = r.dump.motors();
    let images = boards::images().unwrap_or_default();
    let vehicle = a["vehicle"].as_str().unwrap_or("copter");
    let has = |b: &str| images.iter().find(|i| i.board == b && i.vehicle == vehicle && i.kind == "stable").map(|i| i.version.clone());
    let switches = (!yours.switches.is_empty()).then(|| json!({
        "pinio_config": r.dump.get("pinio_config"), "pinio_box": r.dump.get("pinio_box"),
        "note": "One value per PINIO, in order: `pinio_box` is the id of the mode that switches the pin (0 ARM, 255 none), and 128 added in `pinio_config` inverts it.",
    }));
    let note = crate::outline::note!(
        "`verdict`: same_wiring and same_wiring_with_notes have the processor, the motor pins and the gyro in the same places; different_board has a critical difference and the app refuses to flash it; unknown lacks data. Two revisions with the same pins look equal.",
        "`differences`: one with the weight check does not stop a flash and is looked at after it.",
        "`stable_image`: the newest official image that can go on a board without an ArduPilot bootloader.",
    );
    if let Some(name) = a["board"].as_str() {
        let board = boards::find(name).map(|b| b.board.clone()).unwrap_or_else(|| name.to_string());
        let rev = match boards::pick(&images, &board, vehicle, a["version"].as_str().unwrap_or("")) {
            Ok(i) => i.git.clone(),
            Err(_) => a["version"].as_str().unwrap_or("master").to_string(),
        };
        let at = boards::at_revision(&board, &rev)?;
        return Ok(json!({ "read_id": r.id, "yours": yours, "source_revision": rev, "match": hw::compare(&yours, &at.hw, motors), "stable_image": has(&board), "switches": switches, "note": note }));
    }
    let found = boards::candidates(&yours, motors, a["limit"].as_u64().unwrap_or(4).clamp(1, 10) as usize);
    let same_mcu = boards::catalog().boards.iter().filter(|b| hw::same_mcu(&yours.mcu, &b.mcu)).count();
    let rows: Vec<Value> = found.iter().map(|m| {
        let mut v = json!(m);
        if m.verdict == "different_board" {
            // What rules the board out is enough.
            v = json!({ "board": m.board, "verdict": m.verdict, "differences": m.differences.iter().filter(|d| d.weight == "critical").map(|d| json!({ "what": d.what, "ardupilot": d.ardupilot, "note": d.note })).collect::<Vec<_>>() });
        }
        v["stable_image"] = json!(has(&m.board));
        v
    }).collect();
    // The board's own pins matter when nothing fits: then they are what a port starts from.
    let yours = (!found.iter().any(|m| m.verdict.starts_with("same_wiring"))).then_some(yours);
    Ok(json!({ "read_id": r.id, "yours": yours, "boards_on_this_processor": same_mcu, "candidates": rows, "switches": switches, "note": note }))
}

fn local_image(path: &str) -> Result<Vec<u8>, String> {
    need(path.to_ascii_lowercase().ends_with("_with_bl.hex"), "A local image has to be a `_with_bl.hex` file: the others have no bootloader")?;
    let size = fs::metadata(path).map_err(|e| format!("{path}: {e}"))?.len();
    need(size < 64 * 1024 * 1024, "The file is too large")?;
    fs::read(path).map_err(|e| e.to_string())
}

/// Checks everything that can be checked before the board is touched, stores the image and returns the plan.
pub fn prepare(a: &Value) -> Result<Value, String> {
    let read = if a["read_id"].is_string() { Some(record(a)?) } else { None };
    let id = Uuid::new_v4().simple().to_string();
    let mut warnings: Vec<String> = Vec::new();
    let vehicle = a["vehicle"].as_str().unwrap_or("copter").to_string();
    let mut expect_serial = Value::Null;
    let mcu: String;
    let (image, info) = if let Some(old) = a["restore_plan_id"].as_str() {
        let dir = local("flash-plans", old)?;
        let kept = load(&dir.join("backup.json")).map_err(|_| "That flash has no saved copy of the old firmware")?;
        let bytes = fs::read(dir.join("backup.bin")).map_err(|e| e.to_string())?;
        need(kept["sha256"].as_str() == Some(&sha(&bytes)), "The saved copy is damaged")?;
        need(kept["partial"] != true, "That copy was taken after an interrupted write and is not a whole firmware. `saved_firmware` of `devices` lists the copies that are")?;
        expect_serial = kept["dfu_serial"].clone();
        mcu = kept["mcu"].as_str().unwrap_or("").into();
        (bytes, json!({ "description": kept["was"].as_str().unwrap_or("Old firmware"), "restore": true }))
    } else {
        let name = field(a, "board")?;
        mcu = boards::find(name).map(|b| b.mcu.clone()).or_else(|| read.as_ref().map(|r| r.dump.mcu.clone())).unwrap_or_default();
        let (raw, mut info, rev) = if let Some(path) = a["image_path"].as_str() {
            warnings.push("The image is a local file, and nothing confirms which board it was built for.".into());
            (local_image(path)?, json!({ "description": format!("{name} · {}", path.rsplit(['/', '\\']).next().unwrap_or(path)) }), None)
        } else if let Some(artifact) = a["artifact_id"].as_str() {
            let (m, img, path) = crate::firmware_native::artifact(artifact)?;
            let built = m.pointer("/request/board_id").and_then(Value::as_str).unwrap_or("");
            need(built == name, format!("That build is for {built}, not for {name}"))?;
            let hex = path.with_file_name("firmware_with_bl.hex");
            let raw = fs::read(&hex).map_err(|_| "That build was stored without its bootloader image; download it again")?;
            let git = m["git_identity"].as_str().unwrap_or("").to_string();
            (raw, json!({ "description": format!("{name} · custom build"), "git_identity": git, "board_id": img.board }), Some(git))
        } else {
            let images = boards::images()?;
            let image = boards::pick(&images, name, &vehicle, a["version"].as_str().unwrap_or(""))?;
            let raw = request(&image.url, None, true)?;
            (raw, json!({ "description": format!("Ardu{}{} {} · {}", vehicle[..1].to_ascii_uppercase(), &vehicle[1..], image.version, image.board), "git_identity": image.git, "url": image.url, "version": image.version }), Some(image.git.clone()))
        };
        let hex = hex::parse(std::str::from_utf8(&raw).map_err(|_| "The image is not a HEX file")?)?;
        need(hex.address == FLASH_START, "The image does not start at the beginning of flash, so it has no bootloader")?;
        match (&read, rev.filter(|r| !r.is_empty())) {
            (Some(r), Some(rev)) => {
                let at = boards::at_revision(name, &rev)?;
                let m = hw::compare(&wiring(&r.dump)?, &at.hw, r.dump.motors());
                let stop: Vec<String> = m.differences.iter().filter(|d| d.weight == "critical").map(|d| format!("{}: {} here, {} in ArduPilot. {}", d.what, d.yours, d.ardupilot, d.note)).collect();
                need(m.verdict.starts_with("same_wiring"), format!("{name} does not match this board, so nothing is written. {}", stop.join(" ")))?;
                warnings.extend(m.differences.iter().map(|d| format!("{}: {}", d.what, d.note)));
                info["board_id"] = json!(at.hw.board_id);
                info["min_flash_kb"] = json!(at.hw.flash_kb);
            }
            (Some(_), None) => warnings.push("The wiring was not compared with this image.".into()),
            (None, rev) => {
                warnings.push("The board was not read, so only you can tell that the image is for it.".into());
                if let Some(rev) = rev {
                    info["min_flash_kb"] = json!(boards::at_revision(name, &rev)?.hw.flash_kb);
                }
            }
        }
        (hex.bytes, info)
    };
    let mut info = info;
    info["image_size"] = json!(image.len());
    let port: Value = read.as_ref().map(|r| r.meta["port"].clone()).unwrap_or(Value::Null);
    let waiting = super::dfu::present()?;
    let port = if waiting.is_empty() { port } else { Value::Null };
    if waiting.is_empty() {
        need(!port.is_null(), "No board is in DFU mode. Hold its BOOT button while the USB cable goes in, or read the board while it still runs the old firmware")?;
        let p: Port = serde_json::from_value(port.clone()).map_err(|e| e.to_string())?;
        need(crate::firmware_native::port(&p.port)? == p, "The board that was read is no longer on this port")?;
    } else {
        need(waiting.len() == 1, "More than one board is in DFU mode; leave only one connected")?;
        need(waiting[0]["driver_ready"] == true, "Windows has no WinUSB driver for the board in DFU mode. Zadig (zadig.akeo.ie) installs it for `STM32 BOOTLOADER`")?;
        let uid = read.as_ref().and_then(|r| r.meta["uid"].as_str()).unwrap_or("");
        match same_chip(&mcu, uid, waiting[0]["serial"].as_str().unwrap_or("")) {
            Some(same) => need(same, "The board in DFU mode is not the board that was read")?,
            None if read.is_some() || !expect_serial.is_null() && !mcu.starts_with("STM32F4") => {
                warnings.push("The board was already in DFU mode, where this chip does not show which board it is. Only you can tell that it is the right one.".into());
            }
            None => {}
        }
    }
    let dir = local("flash-plans", &id)?;
    fs::write(dir.join("image.bin"), &image).map_err(|e| e.to_string())?;
    if let Some(r) = &read {
        fs::write(dir.join("old-config.txt"), &r.text).map_err(|e| e.to_string())?;
    }
    let was = read.as_ref().map(|r| format!("{} {} · {}", r.dump.firmware, r.dump.version, r.dump.board));
    let plan = json!({
        "plan_id": id, "method": "dfu", "port": port, "uid": read.as_ref().map(|r| r.meta["uid"].clone()), "was": was, "read_at": read.as_ref().map(|r| r.meta["read_at"].clone()),
        "expect_serial": expect_serial, "mcu": mcu, "firmware": info, "sha256": sha(&image), "vehicle": vehicle, "warnings": warnings,
        "expires_at": now() + 600., "confirmation": format!("FLASH {id}"),
        "next_step": "start_bootloader with this confirmation. The whole flash is first copied to this computer, then erased, written and read back. Propellers off; the board is powered from USB only.",
    });
    save(&dir.join("plan.json"), &plan)?;
    save(&dir.join("status.json"), &json!({ "state": "prepared", "plan_id": id, "method": "dfu", "warnings": plan["warnings"] }))?;
    Ok(plan)
}

pub fn is_dfu(plan_id: &str) -> bool {
    local("flash-plans", plan_id).and_then(|d| load(&d.join("plan.json"))).is_ok_and(|p| p["method"] == "dfu")
}

/// Runs in the worker process. The result is in status.json either way.
#[cfg(not(target_os = "android"))]
pub fn work(id: &str, dir: &std::path::Path, plan: &Value) -> Result<(), String> {
    use super::dfu::{self, Chip};
    use std::time::Duration;
    let mut erased = false;
    let mut shown = (String::new(), usize::MAX);
    let mut say = |stage: &str, done: usize, total: usize| {
        let step = (done * 50).checked_div(total).unwrap_or(0);
        if shown.0 != stage || shown.1 != step {
            shown = (stage.to_string(), step);
            let _ = save(&dir.join("status.json"), &json!({ "state": "programming", "method": "dfu", "stage": stage, "done": done, "total": total, "plan_id": id }));
        }
    };
    let backup = dir.join("backup.bin");
    let mut new_port = None;
    let result = (|| -> Result<(), String> {
        let image = fs::read(dir.join("image.bin")).map_err(|e| e.to_string())?;
        need(plan["sha256"].as_str() == Some(&sha(&image)), "The prepared image changed on disk")?;
        if !plan["port"].is_null() {
            need(dfu::present()?.is_empty(), "Another board is already in DFU mode; disconnect it")?;
            let p: Port = serde_json::from_value(plan["port"].clone()).map_err(|e| e.to_string())?;
            super::usb::reboot_to_dfu(&p, plan["uid"].as_str().unwrap_or(""))?;
        }
        let mut chip = dfu::wait_open(Duration::from_secs(20)).map_err(|e| format!("The board did not come back in DFU mode: {e}"))?;
        // Where the serial number names the chip, a board that was swapped meanwhile is noticed.
        let (mcu, uid) = (plan["mcu"].as_str().unwrap_or(""), plan["uid"].as_str().unwrap_or(""));
        let same = match plan["expect_serial"].as_str() {
            Some(want) => want.eq_ignore_ascii_case(&chip.serial),
            None => same_chip(mcu, uid, &chip.serial) != Some(false),
        };
        need(same, "The board in DFU mode is not the board of this plan")?;
        let size = chip.flash_size();
        need(image.len() <= size, format!("The image needs {} KB and the chip has {} KB", image.len() / 1024, size / 1024))?;
        let least = plan.pointer("/firmware/min_flash_kb").and_then(Value::as_u64).unwrap_or(0) as usize;
        need(size / 1024 >= least, format!("ArduPilot expects {least} KB of flash on this board and the chip has {} KB", size / 1024))?;
        need(chip.sectors.iter().all(|s| s.readable && s.writable), "The chip's flash is protected")?;
        let start = chip.sectors[0].address;
        need(start == FLASH_START, "Unexpected flash address")?;
        say("backing_up", 0, size);
        let old = chip.read(start, size, &mut |n| say("backing_up", n, size))?;
        need(old.len() == size, "The old firmware could not be read completely, so nothing was erased")?;
        // A board this worker restarted ran the old firmware until now.
        let read_at = if plan["port"].is_null() { plan["read_at"].as_f64().unwrap_or(0.) } else { now() };
        let (was, partial) = contents(plan["was"].as_str(), read_at, uid, &copies());
        // The erase comes next: the copy has to be on the disk, not in the system's cache.
        fs::File::create(&backup).and_then(|mut f| std::io::Write::write_all(&mut f, &old).and_then(|_| f.sync_all()))
            .map_err(|e| format!("The old firmware could not be saved, so nothing was erased: {e}"))?;
        save(&dir.join("backup.json"), &json!({ "sha256": sha(&old), "size": size, "dfu_serial": chip.serial, "mcu": mcu, "was": was, "partial": partial, "at": now() }))?;
        erased = true;
        let sectors = chip.sectors.clone();
        dfu::program(&mut chip, &sectors, &image, &mut say)?;
        let before = crate::firmware_native::ports();
        chip.leave();
        say("restarting", 0, 0);
        new_port = appeared(&before, Duration::from_secs(30));
        Ok(())
    })();
    // After an interrupted write the copy of this one is no firmware; the whole one is with an earlier plan.
    let partial = load(&dir.join("backup.json")).is_ok_and(|b| b["partial"] == true);
    let kept = if partial {
        copies().into_iter().find(|c| !c.partial && Some(c.uid.as_str()) == plan["uid"].as_str()).and_then(|c| local("flash-plans", &c.plan_id).ok()).map(|d| d.join("backup.bin"))
    } else {
        Some(backup.clone())
    };
    let kept = kept.filter(|p| p.is_file()).map(|p| p.display().to_string());
    let status = match result {
        Ok(()) => json!({ "state": "written_verified", "method": "dfu", "plan_id": id, "sha256": plan["sha256"], "old_firmware": kept, "port": new_port,
            "next_step": format!("`port` is where the board came back; null when none appeared. {} Flight readiness is not established.",
                if plan["firmware"]["restore"] == true { "The old firmware is back with the settings it had when the copy was made." } else { "The new firmware starts with its default parameters." }) }),
        Err(e) => json!({ "state": "failed", "method": "dfu", "plan_id": id, "error": e, "programming_started": erased,
            "old_firmware": kept }),
    };
    save(&dir.join("status.json"), &status)
}

/// The USB port that came up after the restart. ArduPilot's bootloader shows a port of its own for a few seconds first,
/// so the port counts once it has stayed.
#[cfg(not(target_os = "android"))]
fn appeared(before: &[Port], wait: std::time::Duration) -> Option<String> {
    let end = std::time::Instant::now() + wait;
    let mut seen: Option<(Port, u32)> = None;
    while std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let fresh = crate::firmware_native::ports().into_iter().find(|p| !before.contains(p));
        seen = match (fresh, seen) {
            (Some(p), Some((old, n))) if p == old => Some((p, n + 1)),
            (Some(p), _) => Some((p, 1)),
            (None, _) => None,
        };
        if let Some((p, 8)) = &seen {
            return Some(p.port.clone());
        }
    }
    seen.map(|s| s.0.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(plan_id: &str, at: f64, was: Option<&str>, partial: bool, wrote: Option<&str>) -> Copied {
        Copied { plan_id: plan_id.into(), at, uid: "aa".into(), was: was.map(Into::into), partial, wrote: wrote.map(Into::into) }
    }

    #[test]
    fn a_copy_is_named_by_what_is_on_the_chip() {
        let bf = Some("betaflight 4.5.1");
        assert_eq!(contents(bf, 10., "aa", &[]), (bf.map(Into::into), false));
        // The first write broke off: the chip holds neither firmware now.
        let broken = [copy("1", 20., bf, false, None)];
        assert_eq!(contents(bf, 10., "aa", &broken), (None, true));
        assert_eq!(contents(bf, 10., "bb", &broken), (bf.map(Into::into), false), "another board");
        // It ended, so the chip holds what it wrote, until the board is read with something else on it.
        let done = [copy("1", 20., bf, false, Some("ArduCopter 4.7.3"))];
        assert_eq!(contents(bf, 10., "aa", &done), (Some("ArduCopter 4.7.3".into()), false));
        assert_eq!(contents(bf, 30., "aa", &done), (bf.map(Into::into), false));
    }

    #[test]
    fn only_a_serial_that_names_the_chip_rules_a_board_out() {
        let uid = "04030201080706050c0b0a09";
        assert_eq!(same_chip("STM32F405", uid, "0c0e0a0a0807"), Some(true));
        assert_eq!(same_chip("STM32F405", uid, "0C0E0A0A0808"), Some(false));
        // Every H7 shows this number.
        assert_eq!(same_chip("STM32H743", uid, "200364500000"), None);
        assert_eq!(same_chip("STM32F405", "", "0C0E0A0A0807"), None);
    }
}
