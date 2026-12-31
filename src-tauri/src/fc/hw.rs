//! One shape for a board's wiring, from an ArduPilot hwdef, a Betaflight dump or an iNav target, and the comparison.
use super::dump::{self, Dump};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hw {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub board: String,
    pub mcu: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub board_id: u32,
    #[serde(skip_serializing_if = "is_zero")]
    pub flash_kb: u32,
    /// The motor and servo outputs in order: output 1 first.
    pub outputs: Vec<String>,
    /// Outputs that can read RPM back over DShot.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bidir: Vec<usize>,
    /// `UART1` -> `PA9/PA10` (TX/RX), `-` for a side that is not wired.
    pub uarts: BTreeMap<String, String>,
    /// UART numbers in SERIAL order, SERIAL0 first; 0 is USB, 255 an empty slot.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub serial_order: Vec<u8>,
    /// `SPI1` -> `PA5/PA6/PA7` (SCK/MISO/MOSI).
    pub spi: BTreeMap<String, String>,
    /// `I2C1` -> `PB8/PB9` (SCL/SDA).
    pub i2c: BTreeMap<String, String>,
    pub imus: Vec<Imu>,
    pub baros: Vec<String>,
    /// `osd`, `flash`, `sdcard`, `vbat`, `current`, `rssi`, `beeper` -> pin.
    pub pins: BTreeMap<String, String>,
    /// Outputs that switch something on the board: name -> pin.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub switches: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Imu {
    pub chip: String,
    pub bus: String,
    pub cs: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rotation: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Drivers and device names spell one chip in several ways.
fn chip_key(name: &str) -> String {
    let n: String = name.to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    for known in ["ICM42688", "ICM42605", "ICM42686", "ICM40609", "ICM45686", "ICM45605", "ICM20689", "ICM20649", "ICM20602", "ICM20608", "ICM20948", "MPU6000", "MPU6500", "MPU9250", "BMI270", "BMI088", "BMI055", "BMI160", "LSM6DSV", "IIM42652", "IIM42653"] {
        if n.contains(known) {
            return known.into();
        }
    }
    n
}

/// Barometers that answer to the same driver: DPS310, DPS368 and SPL06 share the chip id and the registers.
fn baro_key(name: &str) -> String {
    let n = chip_key(name);
    if n.starts_with("DPS3") || n.starts_with("SPL06") || n.starts_with("DPS280") {
        "DPS310/SPL06".into()
    } else if n.starts_with("BMP388") || n.starts_with("BMP390") {
        "BMP388/390".into()
    } else {
        n
    }
}

/// Lines of a hwdef with its `include` files in place, comments removed. `read` gets a path from the hwdef folder.
pub fn expand(path: &str, read: &dyn Fn(&str) -> Option<String>, depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = read(path) else { return out };
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inc) = line.strip_prefix("include ") {
            if depth < 6 {
                if let Some(next) = join(path, inc.trim()) {
                    out.extend(expand(&next, read, depth + 1));
                }
            }
            continue;
        }
        out.push(line.to_string());
    }
    out
}

fn join(from: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

fn uart_no(word: &str) -> Option<u8> {
    word.strip_prefix("USART").or_else(|| word.strip_prefix("UART")).or_else(|| word.strip_prefix("LPUART")).and_then(|n| n.parse().ok())
}

fn pair(map: &mut BTreeMap<String, String>, key: String, slot: usize, slots: usize, pin: &str) {
    let row = map.entry(key).or_insert_with(|| vec!["-"; slots].join("/"));
    let mut parts: Vec<String> = row.split('/').map(str::to_string).collect();
    parts[slot] = pin.to_string();
    *row = parts.join("/");
}

/// Applies `undef` the way chibios_hwdef.py does: a pin, a label, a define or a whole keyword defined so far.
fn resolved(lines: Vec<String>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for line in lines {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        if words[0] == "undef" {
            for gone in &words[1..] {
                out.retain(|w| {
                    let first = w[0] == *gone;
                    let label = dump::pin(&w[0]).is_some() && w.get(1) == Some(gone);
                    let kind = dump::pin(&w[0]).is_some() && w.get(2) == Some(gone);
                    let define = w[0] == "define" && w.get(1) == Some(gone);
                    !(first || label || kind || define)
                });
            }
            continue;
        }
        // A later line for the same single-valued keyword replaces the earlier one.
        if matches!(words[0].as_str(), "MCU" | "APJ_BOARD_ID" | "FLASH_SIZE_KB" | "SERIAL_ORDER" | "I2C_ORDER" | "FLASH_RESERVE_START_KB" | "EXT_FLASH_SIZE_MB") {
            out.retain(|w| w[0] != words[0]);
        }
        out.push(words);
    }
    out
}

/// The battery inputs a board defines, each as the parameters its defines are the defaults of
/// (AP_BattMonitor_Analog.cpp): `HAL_BATT2_VOLT_SCALE 21.0` is BATT2_VOLT_MULT 21. `reads_up_to_v` is the battery
/// voltage at the top of the pin's range: 3.3 V at the converter (AnalogIn.cpp), times the pin's own `SCALE(n)`, times
/// the multiplier.
pub fn batteries(lines: &[String]) -> Vec<BTreeMap<String, f64>> {
    let rows = resolved(lines.to_vec());
    let value = |name: &str| rows.iter().rev().find(|w| w[0] == "define" && w.get(1).map(String::as_str) == Some(name)).and_then(|w| w.get(2)?.parse::<f64>().ok());
    ["BATT", "BATT2"].iter().filter_map(|batt| {
        let mut set: BTreeMap<String, f64> = [("MONITOR_DEFAULT", "MONITOR"), ("VOLT_PIN", "VOLT_PIN"), ("VOLT_SCALE", "VOLT_MULT"), ("CURR_PIN", "CURR_PIN"), ("CURR_SCALE", "AMP_PERVLT")]
            .iter().filter_map(|(define, param)| Some((format!("{batt}_{param}"), value(&format!("HAL_{batt}_{define}"))?))).collect();
        if let (Some(mult), true) = (set.get(&format!("{batt}_VOLT_MULT")).copied(), set.contains_key(&format!("{batt}_VOLT_PIN"))) {
            let label = format!("{batt}_VOLTAGE_SENS");
            let scale = rows.iter().rev().find(|w| w.get(1) == Some(&label)).and_then(|w| w.iter().find_map(|word| word.strip_prefix("SCALE(")?.strip_suffix(')')?.parse::<f64>().ok())).unwrap_or(1.0);
            set.insert("reads_up_to_v".into(), (3.3 * scale * mult * 10.0).round() / 10.0);
        }
        set.keys().any(|name| name.ends_with("_PIN")).then_some(set)
    }).collect()
}

pub fn from_hwdef(board: &str, lines: Vec<String>, ids: &BTreeMap<String, u32>) -> Hw {
    let rows = resolved(lines);
    let mut hw = Hw { board: board.into(), ..Hw::default() };
    let mut outputs: BTreeMap<usize, String> = BTreeMap::new();
    let mut cs: BTreeMap<String, String> = BTreeMap::new();
    let mut devices: BTreeMap<String, (String, String)> = BTreeMap::new();
    for w in &rows {
        let arg = |n: usize| w.get(n).map(String::as_str).unwrap_or("");
        match w[0].as_str() {
            "MCU" => hw.mcu = dump::mcu_name(if arg(2).is_empty() { arg(1) } else { arg(2) }),
            "APJ_BOARD_ID" => hw.board_id = arg(1).parse().ok().or_else(|| ids.get(arg(1)).copied()).unwrap_or(0),
            "FLASH_SIZE_KB" => hw.flash_kb = arg(1).parse().unwrap_or(0),
            "SERIAL_ORDER" => {
                hw.serial_order = w[1..].iter().map(|s| if s.starts_with("OTG") { 0 } else { uart_no(s).unwrap_or(255) }).collect()
            }
            "SPIDEV" => {
                devices.insert(arg(1).to_string(), (arg(2).to_string(), arg(4).to_string()));
            }
            _ => {}
        }
        let Some(pin) = dump::pin(&w[0]) else { continue };
        let label = arg(1);
        for word in &w[2..] {
            if let Some(n) = word.strip_prefix("PWM(").and_then(|r| r.strip_suffix(')')).and_then(|n| n.parse::<usize>().ok()) {
                outputs.insert(n, pin.clone());
                if w.iter().any(|x| x == "BIDIR") {
                    hw.bidir.push(n);
                }
            }
        }
        if arg(2) == "CS" {
            cs.insert(label.to_string(), pin.clone());
        }
        if let Some((bus, role)) = label.rsplit_once('_') {
            if let (Some(n), Some(slot)) = (uart_no(bus), ["TX", "RX"].iter().position(|r| *r == role)) {
                pair(&mut hw.uarts, format!("UART{n}"), slot, 2, &pin);
            }
            if let Some(slot) = ["SCK", "MISO", "MOSI"].iter().position(|r| *r == role).filter(|_| bus.starts_with("SPI")) {
                pair(&mut hw.spi, bus.to_string(), slot, 3, &pin);
            }
            if let Some(slot) = ["SCL", "SDA"].iter().position(|r| *r == role).filter(|_| bus.starts_with("I2C")) {
                pair(&mut hw.i2c, bus.to_string(), slot, 2, &pin);
            }
        }
        match label {
            "BATT_VOLTAGE_SENS" => {
                hw.pins.insert("vbat".into(), pin.clone());
            }
            "BATT_CURRENT_SENS" => {
                hw.pins.insert("current".into(), pin.clone());
            }
            "BUZZER" => {
                hw.pins.insert("beeper".into(), pin.clone());
            }
            l if l.starts_with("RSSI_ADC") => {
                hw.pins.insert("rssi".into(), pin.clone());
            }
            l if arg(2) == "OUTPUT" && !l.starts_with("LED") => {
                hw.switches.insert(l.to_string(), pin.clone());
            }
            _ => {}
        }
    }
    hw.bidir.sort_unstable();
    hw.outputs = outputs.into_values().collect();
    let bus_cs = |name: &str| devices.get(name).map(|(bus, label)| (bus.clone(), cs.get(label).cloned().unwrap_or_default()));
    for w in &rows {
        if w[0] == "IMU" && w.len() >= 3 {
            for part in w[2..].iter().filter_map(|p| p.strip_prefix("SPI:")) {
                if let Some((bus, cs)) = bus_cs(part) {
                    let chip = if chip_key(part).starts_with(|c: char| c.is_ascii_alphabetic()) && part.chars().any(|c| c.is_ascii_digit()) && part.len() > 5 { chip_key(part) } else { chip_key(&w[1]) };
                    let rotation = w.iter().find(|r| r.starts_with("ROTATION_")).cloned().unwrap_or_default();
                    hw.imus.push(Imu { chip, bus, cs, rotation });
                }
            }
        }
        if w[0] == "BARO" && w.len() >= 2 && !hw.baros.contains(&w[1]) {
            hw.baros.push(w[1].clone());
        }
    }
    for (name, (_, label)) in &devices {
        let key = match name.as_str() {
            "osd" => "osd",
            "dataflash" | "w25nxx" => "flash",
            "sdcard" => "sdcard",
            _ => continue,
        };
        if let Some(pin) = cs.get(label) {
            hw.pins.insert(key.into(), pin.clone());
        }
    }
    hw
}

pub fn from_dump(d: &Dump) -> Hw {
    let mut hw = Hw { board: d.board.clone(), mcu: d.mcu.clone(), ..Hw::default() };
    let get = |k: String| d.resources.get(&k).cloned();
    for n in 1..=16 {
        match get(format!("MOTOR {n}")) {
            Some(p) => hw.outputs.push(p),
            None => break,
        }
    }
    for n in 1..=10u8 {
        for (slot, role) in ["TX", "RX"].iter().enumerate() {
            if let Some(p) = get(format!("SERIAL_{role} {n}")) {
                pair(&mut hw.uarts, format!("UART{n}"), slot, 2, &p);
            }
        }
        for (slot, role) in ["SCK", "MISO", "MOSI"].iter().enumerate() {
            if let Some(p) = get(format!("SPI_{role} {n}")) {
                pair(&mut hw.spi, format!("SPI{n}"), slot, 3, &p);
            }
        }
        for (slot, role) in ["SCL", "SDA"].iter().enumerate() {
            if let Some(p) = get(format!("I2C_{role} {n}")) {
                pair(&mut hw.i2c, format!("I2C{n}"), slot, 2, &p);
            }
        }
        if let Some(p) = get(format!("PINIO {n}")) {
            hw.switches.insert(format!("PINIO{n}"), p);
        }
    }
    for n in 1..=2 {
        if let Some(cs) = get(format!("GYRO_CS {n}")) {
            let bus = d.get(&format!("gyro_{n}_spibus")).filter(|b| *b != "0").map(|b| format!("SPI{b}")).unwrap_or_default();
            // `status` names one detected chip; it is the first gyro.
            let chip = if n == 1 { d.gyro.as_deref().map(chip_key).unwrap_or_default() } else { String::new() };
            let rotation = d.get(&format!("gyro_{n}_sensor_align")).unwrap_or("").to_string();
            hw.imus.push(Imu { chip, bus, cs, rotation });
        }
    }
    hw.baros = d.baro.iter().cloned().collect();
    for (key, what) in [("osd", "OSD_CS 1"), ("flash", "FLASH_CS 1"), ("sdcard", "SDCARD_CS 1"), ("vbat", "ADC_BATT 1"), ("current", "ADC_CURR 1"), ("rssi", "ADC_RSSI 1"), ("beeper", "BEEPER 1")] {
        if let Some(p) = d.resources.get(what) {
            hw.pins.insert(key.into(), p.clone());
        }
    }
    hw
}

/// An iNav target: `target.h` holds the pins as defines, `target.c` the output timers in order.
pub fn from_inav(board: &str, mcu: &str, header: &str, source: &str) -> Hw {
    let mut defs: BTreeMap<String, String> = BTreeMap::new();
    for line in header.lines() {
        let line = line.split("//").next().unwrap_or("");
        let mut w = line.split_whitespace();
        if w.next() == Some("#define") {
            // A flag such as `USE_IMU_BMI270` has no value.
            if let Some(k) = w.next() {
                defs.entry(k.into()).or_insert_with(|| w.next().unwrap_or("").into());
            }
        }
    }
    let value = |k: &str| -> Option<String> {
        let mut v = defs.get(k)?.clone();
        for _ in 0..4 {
            match defs.get(&v) {
                Some(next) => v = next.clone(),
                None => break,
            }
        }
        Some(v)
    };
    let pin_of = |k: &str| value(k).and_then(|v| dump::pin(&v));
    let mut hw = Hw { board: board.into(), mcu: dump::mcu_name(mcu), ..Hw::default() };
    for n in 1..=10u8 {
        for (slot, role) in ["TX", "RX"].iter().enumerate() {
            if let Some(p) = pin_of(&format!("UART{n}_{role}_PIN")) {
                pair(&mut hw.uarts, format!("UART{n}"), slot, 2, &p);
            }
        }
        for (slot, role) in ["SCK", "MISO", "MOSI"].iter().enumerate() {
            if let Some(p) = pin_of(&format!("SPI{n}_{role}_PIN")) {
                pair(&mut hw.spi, format!("SPI{n}"), slot, 3, &p);
            }
        }
        for (slot, role) in ["SCL", "SDA"].iter().enumerate() {
            if let Some(p) = pin_of(&format!("I2C{n}_{role}")) {
                pair(&mut hw.i2c, format!("I2C{n}"), slot, 2, &p);
            }
        }
        if let Some(p) = pin_of(&format!("PINIO{n}_PIN")) {
            hw.switches.insert(format!("PINIO{n}"), p);
        }
    }
    for key in defs.keys() {
        let Some(chip) = key.strip_prefix("USE_IMU_") else { continue };
        if let Some(cs) = pin_of(&format!("{chip}_CS_PIN")) {
            let bus = value(&format!("{chip}_SPI_BUS")).unwrap_or_default().trim_start_matches("BUS_").to_string();
            let rotation = value(&format!("IMU_{chip}_ALIGN")).unwrap_or_default();
            hw.imus.push(Imu { chip: chip_key(chip), bus, cs, rotation });
        }
    }
    hw.baros = defs.keys().filter_map(|k| k.strip_prefix("USE_BARO_")).filter(|b| *b != "ALL").map(str::to_string).collect();
    let adc = |k: &str| value(k).and_then(|v| v.strip_prefix("ADC_CHN_").map(str::to_string)).and_then(|n| pin_of(&format!("ADC_CHANNEL_{n}_PIN")));
    for (key, pin) in [
        ("osd", pin_of("MAX7456_CS_PIN")), ("flash", pin_of("M25P16_CS_PIN").or_else(|| pin_of("W25N01G_CS_PIN"))), ("sdcard", pin_of("SDCARD_CS_PIN")),
        ("vbat", adc("VBAT_ADC_CHANNEL")), ("current", adc("CURRENT_METER_ADC_CHANNEL")), ("rssi", adc("RSSI_ADC_CHANNEL")), ("beeper", pin_of("BEEPER")),
    ] {
        if let Some(p) = pin {
            hw.pins.insert(key.into(), p);
        }
    }
    for line in source.lines() {
        let line = line.trim();
        let Some(args) = line.strip_prefix("DEF_TIM(") else { continue };
        let parts: Vec<&str> = args.split(',').map(str::trim).collect();
        if parts.len() > 3 && (parts[3].contains("OUTPUT_AUTO") || parts[3].contains("MOTOR") || parts[3].contains("SERVO")) {
            if let Some(p) = dump::pin(parts[2]) {
                hw.outputs.push(p);
            }
        }
    }
    hw
}

#[derive(Clone, Debug, Serialize)]
pub struct Diff {
    pub what: String,
    pub yours: Value,
    pub ardupilot: Value,
    /// `critical` stops a flash, `check` needs a look or a parameter.
    pub weight: &'static str,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Match {
    pub board: String,
    pub same_name: bool,
    pub verdict: &'static str,
    pub matched: Vec<String>,
    pub differences: Vec<Diff>,
    #[serde(skip)]
    pub score: i32,
}

pub fn plain_name(name: &str) -> String {
    name.to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// `motors` is how many outputs the airframe drives: those have to be the same pins in the same order.
pub fn compare(yours: &Hw, ap: &Hw, motors: usize) -> Match {
    let mut matched = Vec::new();
    let mut diffs: Vec<Diff> = Vec::new();
    let mut score = 0;
    let mut diff = |what: &str, y: Value, a: Value, weight: &'static str, note: &str| {
        diffs.push(Diff { what: what.into(), yours: y, ardupilot: a, weight, note: note.into() });
    };
    let mut unknown = false;
    if yours.mcu.is_empty() {
        unknown = true;
        diff("processor", Value::Null, json!(ap.mcu), "critical", "The dump does not name the processor.");
    } else if same_mcu(&yours.mcu, &ap.mcu) {
        matched.push(format!("processor {}", ap.mcu));
        score += 20;
    } else {
        diff("processor", json!(yours.mcu), json!(ap.mcu), "critical", "An image for another processor does not run.");
        score -= 100;
    }
    if yours.outputs.len() < motors.min(4) {
        unknown = true;
        diff("motor outputs", json!(yours.outputs), json!(ap.outputs), "critical", "The motor pins of this board are not known.");
    } else {
        let y = &yours.outputs[..motors.min(yours.outputs.len())];
        let a = &ap.outputs[..motors.min(ap.outputs.len())];
        if y == a {
            matched.push(format!("motor outputs 1-{motors}"));
            score += 40;
        } else {
            let same_set = y.iter().collect::<BTreeSet<_>>() == a.iter().collect::<BTreeSet<_>>();
            let note = if same_set { "The same pins in another order: motors would answer to each other's commands." } else { "A motor pad is on a pin this firmware does not drive as that output." };
            diff("motor outputs", json!(y), json!(a), "critical", note);
            score += y.iter().filter(|p| a.contains(p)).count() as i32 * 4;
        }
        let (rest_y, rest_a) = (&yours.outputs[y.len()..], ap.outputs.get(motors..).unwrap_or(&[]));
        if !rest_y.is_empty() && !rest_a.starts_with(rest_y) {
            diff("other outputs", json!(rest_y), json!(rest_a), "check", "Outputs after the motors are numbered differently.");
        }
    }
    match yours.imus.first() {
        None => {
            unknown = true;
            diff("gyro", Value::Null, json!(ap.imus), "critical", "The gyro of this board is not known.");
        }
        Some(_) => {
            // One of the board's gyros has to be on the same select pin and bus with a driver for its chip.
            let wired: Vec<&Imu> = ap.imus.iter().filter(|a| yours.imus.iter().any(|y| y.cs == a.cs && spi_pins(yours, &y.bus) == spi_pins(ap, &a.bus))).collect();
            let chip_known = yours.imus.iter().any(|y| !y.chip.is_empty());
            let chip_ok = wired.iter().any(|a| yours.imus.iter().any(|y| y.cs == a.cs && !y.chip.is_empty() && y.chip == a.chip));
            if wired.is_empty() {
                diff("gyro wiring", json!(yours.imus), json!(ap.imus), "critical", "The gyro is on another bus or select pin: ArduPilot would not find it.");
            } else if !chip_known {
                score += 15;
                matched.push("gyro wiring".into());
                diff("gyro chip", Value::Null, json!(ap.imus.iter().map(|i| &i.chip).collect::<BTreeSet<_>>()), "check", "The dump has no `status` text, so the gyro chip is not known.");
            } else if !chip_ok {
                diff("gyro chip", json!(yours.imus.iter().map(|i| &i.chip).collect::<Vec<_>>()), json!(ap.imus.iter().map(|i| &i.chip).collect::<BTreeSet<_>>()), "critical", "This firmware has no driver for the gyro at that place, so it would start without a gyro.");
                score += 10;
            } else {
                matched.push(format!("gyro {}", wired.iter().find(|a| yours.imus.iter().any(|y| y.chip == a.chip)).map(|a| a.chip.as_str()).unwrap_or("")));
                score += 25;
            }
        }
    }
    let shared: Vec<&String> = yours.uarts.keys().filter(|k| ap.uarts.contains_key(*k)).collect();
    let wrong: Vec<&&String> = shared.iter().filter(|k| yours.uarts[**k] != ap.uarts[**k]).collect();
    let missing: Vec<&String> = yours.uarts.keys().filter(|k| !ap.uarts.contains_key(*k)).collect();
    score += (shared.len() - wrong.len()) as i32 * 2;
    if !shared.is_empty() && wrong.is_empty() {
        matched.push(format!("{} serial ports", shared.len()));
    }
    for k in wrong {
        diff(&k.to_string(), json!(yours.uarts[*k]), json!(ap.uarts[*k]), "check", "TX/RX pins of this port differ.");
    }
    if !missing.is_empty() {
        diff("serial ports", json!(missing), Value::Null, "check", "ArduPilot does not define these ports on this board.");
    }
    for (key, label, weight, note) in [
        ("vbat", "battery voltage pin", "check", "The battery voltage and its failsafe read this pin."),
        ("current", "battery current pin", "check", "The current reading uses this pin."),
        ("osd", "OSD chip", "check", "The analog OSD would not start."),
        ("sdcard", "SD card", "check", "Logging would not find the card."),
        ("flash", "log flash", "check", "Logging would not find the flash chip."),
        ("beeper", "beeper", "check", "The beeper is on another pin."),
        ("rssi", "RSSI pin", "check", "Analog RSSI is on another pin."),
    ] {
        match (yours.pins.get(key), ap.pins.get(key)) {
            (Some(y), Some(a)) if y == a => {
                matched.push(label.into());
                score += 3;
            }
            (Some(y), a) => diff(label, json!(y), json!(a), weight, note),
            _ => {}
        }
    }
    if let Some(y) = yours.baros.first().filter(|_| yours.baros.len() == 1) {
        if ap.baros.iter().any(|a| baro_key(a) == baro_key(y)) {
            matched.push(format!("barometer {y}"));
            score += 2;
        } else {
            diff("barometer", json!(y), json!(ap.baros), "check", "ArduPilot lists other barometers for this board; it may start without one.");
        }
    }
    for (name, pin) in &yours.switches {
        if let Some((ap_name, _)) = ap.switches.iter().find(|(_, p)| *p == pin) {
            matched.push(format!("switched output {pin} ({ap_name})"));
        } else if ap.outputs.contains(pin) {
            diff(&format!("switched output {name}"), json!(pin), json!("a motor or servo output"), "critical", "This pin switches something on the board, such as a power rail.");
        } else {
            diff(&format!("switched output {name}"), json!(pin), Value::Null, "check", "Betaflight or iNav drives this pin to switch something on the board (a video transmitter, a camera, Bluetooth); ArduPilot leaves it alone.");
        }
    }
    let same_name = plain_name(&yours.board) == plain_name(&ap.board) && !ap.board.is_empty();
    if same_name {
        score += 10;
    }
    let critical = diffs.iter().any(|d| d.weight == "critical");
    let verdict = if unknown {
        "unknown"
    } else if critical {
        "different_board"
    } else if diffs.is_empty() {
        "same_wiring"
    } else {
        "same_wiring_with_notes"
    };
    Match { board: ap.board.clone(), same_name, verdict, matched, differences: diffs, score }
}

fn spi_pins<'a>(hw: &'a Hw, bus: &str) -> Option<&'a str> {
    hw.spi.get(bus).map(String::as_str)
}

/// Betaflight names a family for some builds (`STM32F7X2`): X stands for any digit.
pub fn same_mcu(a: &str, b: &str) -> bool {
    !a.is_empty() && a.len() == b.len() && a.chars().zip(b.chars()).all(|(x, y)| x == y || x == 'X' || y == 'X')
}

#[cfg(test)]
mod tests {
    use super::*;

    const HWDEF: &str = "MCU STM32F4xx STM32F405xx\nAPJ_BOARD_ID AP_HW_T\nFLASH_SIZE_KB 1024\nSERIAL_ORDER OTG1 USART1 USART2\nPA5 SPI1_SCK SPI1\nPA6 SPI1_MISO SPI1\nPA7 SPI1_MOSI SPI1\nPA4 BMI270_CS CS\nPB12 MAX7456_CS CS\nPA15 SDCARD_CS CS\nPC0 BATT_VOLTAGE_SENS ADC1 SCALE(1)\nPC1 BATT_CURRENT_SENS ADC1 SCALE(1)\nPC2 RSSI_ADC_PIN ADC1\nPC5 BUZZER OUTPUT GPIO(80) LOW\nPA9 USART1_TX USART1\nPA10 USART1_RX USART1\nPB6 TIM4_CH1 TIM4 PWM(1) GPIO(50) BIDIR # M1\nPB7 TIM4_CH2 TIM4 PWM(2)\nPB8 TIM4_CH3 TIM4 PWM(3)\nPB9 TIM4_CH4 TIM4 PWM(4)\nSPIDEV bmi270 SPI1 DEVID1 BMI270_CS MODE3 1*MHZ 8*MHZ\nSPIDEV osd SPI2 DEVID1 MAX7456_CS MODE0 1 1\nSPIDEV sdcard SPI2 DEVID2 SDCARD_CS MODE0 1 1\nIMU BMI270 SPI:bmi270 ROTATION_ROLL_180\nBARO SPL06 I2C:0:0x76\n";

    fn ap(text: &str) -> Hw {
        let text = text.to_string();
        let lines = expand("T/hwdef.dat", &|p| (p == "T/hwdef.dat").then(|| text.clone()), 0);
        from_hwdef("speedybeef4v3", lines, &[("AP_HW_T".to_string(), 1082)].into())
    }
    fn mine() -> Hw {
        let mut d = dump::parse(dump::tests::BF);
        d.gyro = Some("BMI270".into());
        d.baro = Some("DPS310".into());
        from_dump(&d)
    }

    #[test]
    fn the_battery_inputs_of_a_board_are_parameters() {
        let lines: Vec<String> = ["define HAL_BATT_MONITOR_DEFAULT 4", "define HAL_BATT_VOLT_PIN 10", "define HAL_BATT_CURR_PIN 11", "define HAL_BATT_VOLT_SCALE 11.0", "define HAL_BATT_CURR_SCALE 66.7", "PA4 BATT2_VOLTAGE_SENS ADC1 SCALE(1)", "define HAL_BATT2_VOLT_PIN 18", "define HAL_BATT2_VOLT_SCALE 21.0"].map(str::to_string).to_vec();
        let found = batteries(&lines);
        assert_eq!(found[0]["reads_up_to_v"], 36.3);
        let doubled: Vec<String> = lines.iter().map(|line| line.replace("SCALE(1)", "SCALE(2)")).collect();
        assert_eq!(batteries(&doubled)[1]["reads_up_to_v"], 138.6);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0]["BATT_VOLT_MULT"], found[0]["BATT_AMP_PERVLT"], found[0]["BATT_MONITOR"]), (11.0, 66.7, 4.0));
        assert_eq!(found[1], BTreeMap::from([("BATT2_VOLT_PIN".to_string(), 18.0), ("BATT2_VOLT_MULT".to_string(), 21.0), ("reads_up_to_v".to_string(), 69.3)]));
        // A board that takes the pins of the one it includes away has no input left.
        let gone: Vec<String> = lines.iter().cloned().chain(["undef HAL_BATT_VOLT_PIN HAL_BATT_CURR_PIN HAL_BATT2_VOLT_PIN".to_string()]).collect();
        assert!(batteries(&gone).is_empty());
    }

    #[test]
    fn a_hwdef_is_read_and_a_real_dump_matches_it() {
        let ap = ap(HWDEF);
        assert_eq!((ap.board_id, ap.flash_kb, ap.mcu.as_str()), (1082, 1024, "STM32F405"));
        assert_eq!(ap.bidir, vec![1]);
        assert_eq!(ap.imus[0], Imu { chip: "BMI270".into(), bus: "SPI1".into(), cs: "PA4".into(), rotation: "ROTATION_ROLL_180".into() });
        let m = compare(&mine(), &ap, 4);
        assert_eq!(m.verdict, "same_wiring_with_notes", "{:?}", m.differences);
        assert!(m.matched.iter().any(|x| x == "barometer DPS310"));
    }

    #[test]
    fn motors_gyro_and_processor_stop_a_flash() {
        for (from, to, what) in [
            ("PB6 TIM4_CH1 TIM4 PWM(1)", "PB6 TIM4_CH1 TIM4 PWM(9)", "motor outputs"),
            ("PA4 BMI270_CS CS", "PA3 BMI270_CS CS", "gyro wiring"),
            ("IMU BMI270 SPI:bmi270", "IMU Invensense SPI:mpu6000", "gyro wiring"),
            ("STM32F405xx", "STM32F745xx", "processor"),
        ] {
            let m = compare(&mine(), &ap(&HWDEF.replace(from, to)), 4);
            assert_eq!(m.verdict, "different_board", "{what}");
            assert!(m.differences.iter().any(|d| d.what == what && d.weight == "critical"), "{what}: {:?}", m.differences);
        }
    }

    #[test]
    fn a_dump_without_pins_is_not_a_match() {
        let m = compare(&Hw { mcu: "STM32F405".into(), ..Hw::default() }, &ap(HWDEF), 4);
        assert_eq!(m.verdict, "unknown");
    }

    #[test]
    fn undef_and_include_follow_the_generator() {
        let lines = expand("B/hwdef.dat", &|p| match p {
            "B/hwdef.dat" => Some("include ../A/hwdef.dat\nundef PB6 IMU\nPC9 TIM8_CH4 TIM8 PWM(1)\n".into()),
            "A/hwdef.dat" => Some(HWDEF.into()),
            _ => None,
        }, 0);
        let hw = from_hwdef("B", lines, &BTreeMap::new());
        assert_eq!(hw.outputs[0], "PC9");
        assert!(hw.imus.is_empty());
    }

    #[test]
    fn an_inav_target_gives_the_same_wiring() {
        let h = "#define UART1_TX_PIN PA9\n#define UART1_RX_PIN PA10\n#define SPI1_SCK_PIN PA5\n#define SPI1_MISO_PIN PA6\n#define SPI1_MOSI_PIN PA7\n#define USE_IMU_BMI270\n#define BMI270_SPI_BUS BUS_SPI1\n#define BMI270_CS_PIN PA4\n#define ADC_CHANNEL_1_PIN PC0\n#define VBAT_ADC_CHANNEL ADC_CHN_1\n#define USE_BARO_DPS310\n";
        let c = "    DEF_TIM(TIM4, CH1, PB6,  TIM_USE_OUTPUT_AUTO, 0, 0), // S1\n    DEF_TIM(TIM4, CH2, PB7,  TIM_USE_OUTPUT_AUTO, 0, 0),\n    DEF_TIM(TIM4, CH3, PB8,  TIM_USE_OUTPUT_AUTO, 0, 0),\n    DEF_TIM(TIM4, CH4, PB9,  TIM_USE_OUTPUT_AUTO, 0, 0),\n    DEF_TIM(TIM8, CH4, PC9,  TIM_USE_LED, 0, 0),\n";
        let hw = from_inav("X", "STM32F405xG", h, c);
        assert_eq!(hw.outputs, ["PB6", "PB7", "PB8", "PB9"]);
        assert_eq!(compare(&hw, &ap(HWDEF), 4).verdict, "same_wiring");
    }

    #[test]
    fn a_family_name_matches_its_members() {
        assert!(same_mcu("STM32F7X2", "STM32F722"));
        assert!(!same_mcu("STM32F405", "STM32F411"));
        assert!(!same_mcu("", ""));
    }
}
