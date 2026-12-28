//! Reads the text that Betaflight and iNav print for `dump all`, `diff all`, `version` and `status`.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Dump {
    /// `betaflight`, `inav`, or `` when the text names neither.
    pub firmware: String,
    pub version: String,
    /// The board as the firmware names it: `board_name`, or the target of an iNav build.
    pub board: String,
    pub manufacturer: String,
    /// `STM32F405`, without the package suffix.
    pub mcu: String,
    /// Chips the firmware detected on this board, from `status`.
    pub gyro: Option<String>,
    pub baro: Option<String>,
    /// `MOTOR 1` -> `PB6`. Betaflight only: iNav fixes the pins in its target.
    pub resources: BTreeMap<String, String>,
    /// `PB6` -> `TIM4_CH1`.
    pub timers: BTreeMap<String, String>,
    pub features: BTreeSet<String>,
    /// UART number -> functions, named as in `FUNCTIONS`.
    pub ports: BTreeMap<u8, Vec<String>>,
    pub baud: BTreeMap<u8, u32>,
    pub settings: BTreeMap<String, String>,
    /// Settings the user moved from the defaults, as the firmware's own `diff all` lists them. None when it was not read.
    pub changed: Option<BTreeSet<String>>,
    pub aux: Vec<Aux>,
    pub map: String,
    pub mixer: String,
    /// The motor rows of a custom mixer, and of every iNav one: throttle, roll, pitch, yaw.
    pub mmix: Vec<[f64; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aux {
    pub mode: u32,
    /// RC channel, 1-based (AUX1 is channel 5).
    pub channel: u32,
    pub low: u32,
    pub high: u32,
}

const BF_FUNCTIONS: &[(u32, &str)] = &[
    (0, "msp"), (1, "gps"), (2, "frsky_hub"), (3, "hott"), (4, "ltm"), (5, "smartport"), (6, "rx"), (7, "blackbox"),
    (9, "mavlink"), (10, "esc_sensor"), (11, "smartaudio"), (12, "ibus_telemetry"), (13, "tramp"), (14, "rcdevice"),
    (15, "rangefinder"), (17, "vtx_msp"), (18, "gimbal"),
];
const INAV_FUNCTIONS: &[(u32, &str)] = &[
    (0, "msp"), (1, "gps"), (3, "hott"), (4, "ltm"), (5, "smartport"), (6, "rx"), (7, "blackbox"), (8, "mavlink"),
    (9, "ibus_telemetry"), (10, "rcdevice"), (11, "smartaudio"), (12, "tramp"), (14, "optical_flow"), (16, "rangefinder"),
    (18, "esc_sensor"), (21, "dji_osd"), (25, "vtx_msp"), (26, "gimbal"),
];

/// `B06`, `PB6` or `PB06` as ArduPilot writes it: `PB6`. `NONE` and anything else is None.
pub fn pin(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let body = raw.strip_prefix('P').filter(|r| r.len() >= 2).unwrap_or(raw);
    let mut chars = body.chars();
    let port = chars.next().filter(|c| ('A'..='K').contains(c))?;
    let number: u8 = chars.as_str().parse().ok().filter(|n| *n < 16)?;
    Some(format!("P{port}{number}"))
}

/// `STM32F405xx`, `STM32F40X`, `S405` … to the family and number: `STM32F405`.
pub fn mcu_name(raw: &str) -> String {
    let up = raw.trim().to_ascii_uppercase();
    let Some(at) = up.find("STM32").or_else(|| up.find("AT32")).or_else(|| up.find("APM32")).or_else(|| up.find("RP2350")) else {
        return String::new();
    };
    let word: String = up[at..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    if word.starts_with("STM32") {
        word.chars().take(9).collect()
    } else {
        word
    }
}

fn chip(line: &str) -> Option<String> {
    let text = line.split_once(':')?.1.trim();
    // `(1) BMI270 enabled locked dma`, `BMI270`, `ICM42688P`.
    text.split_whitespace()
        .find(|w| !w.starts_with('(') && w.chars().any(|c| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(|w| w.to_ascii_uppercase())
}

/// `msp_2` and `msp_3` are further MSP ports.
fn plain_port(name: &str) -> String {
    name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('_').to_string()
}

/// Which profile a `set` line belongs to.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Master,
    Profile(&'static str, u32),
}

fn uart_number(name: &str) -> Option<u8> {
    let up = name.to_ascii_uppercase();
    up.strip_prefix("UART").or_else(|| up.strip_prefix("USART")).and_then(|n| n.parse().ok())
}

/// The names in a `diff all`: those of the profiles in use, as in `parse`.
pub fn changed(diff: &str) -> BTreeSet<String> {
    parse(diff).settings.into_keys().collect()
}

pub fn parse(text: &str) -> Dump {
    let mut d = Dump::default();
    let mut scope = Scope::Master;
    let mut active: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut scoped: BTreeMap<(Scope, String), String> = BTreeMap::new();
    let mut functions: Vec<(u8, u32)> = Vec::new();
    // iNav keeps the rows in its mixer profiles.
    let mut mixers: BTreeMap<u32, BTreeMap<u32, [f64; 4]>> = BTreeMap::new();
    let mut mixer_profile = 0;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        // Some versions echo the prompt in front of the first line.
        let line = line.strip_prefix("# #").map(|r| format!("#{r}")).unwrap_or_else(|| line.to_string());
        let line = line.as_str();
        if let Some(rest) = line.strip_prefix("# ") {
            let rest = rest.trim();
            if d.firmware.is_empty() && (rest.starts_with("Betaflight") || rest.starts_with("INAV") || rest.starts_with("iNav")) {
                header(&mut d, rest);
            } else if let Some(names) = rest.strip_prefix("board:") {
                for part in names.split(',') {
                    if let Some((k, v)) = part.split_once(':') {
                        match k.trim() {
                            "manufacturer_id" => d.manufacturer = v.trim().into(),
                            "board_name" => d.board = v.trim().into(),
                            _ => {}
                        }
                    }
                }
            } else if let Some(at) = rest.strip_prefix("pin ") {
                // `# pin B06: TIM4 CH1 (AF2)`
                if let Some((p, t)) = at.split_once(':') {
                    let mut words = t.split_whitespace();
                    if let (Some(p), Some(tim), Some(ch)) = (pin(p), words.next(), words.next()) {
                        if tim.starts_with("TIM") && ch.starts_with("CH") {
                            d.timers.entry(p).or_insert_with(|| format!("{tim}_{ch}"));
                        }
                    }
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("MCU:").or_else(|| line.strip_prefix("MCU ")) {
            let name = mcu_name(rest);
            if !name.is_empty() {
                d.mcu = name;
            }
            continue;
        }
        if line.starts_with("GYRO:") || line.starts_with("GYRO=") {
            d.gyro = d.gyro.or_else(|| chip(line));
            continue;
        }
        if line.starts_with("BARO:") {
            d.baro = d.baro.or_else(|| chip(line));
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(head) = words.next() else { continue };
        let args: Vec<&str> = words.collect();
        match head {
            "board_name" if !args.is_empty() => d.board = args[0].into(),
            "manufacturer_id" if !args.is_empty() => d.manufacturer = args[0].into(),
            "resource" if args.len() >= 3 => {
                let what = match args[0] {
                    // Names of 2025 and later.
                    "SPI_SDO" => "SPI_MOSI",
                    "SPI_SDI" => "SPI_MISO",
                    other => other,
                };
                let key = format!("{what} {}", args[1]);
                match pin(args[2]) {
                    Some(p) => {
                        d.resources.insert(key, p);
                    }
                    None => {
                        d.resources.remove(&key);
                    }
                }
            }
            "feature" if !args.is_empty() => {
                if let Some(off) = args[0].strip_prefix('-') {
                    d.features.remove(off);
                } else {
                    d.features.insert(args[0].into());
                }
            }
            "mixer" if !args.is_empty() => d.mixer = args[0].into(),
            "mmix" if args.first() == Some(&"reset") => {
                mixers.remove(&mixer_profile);
            }
            "mmix" if args.len() >= 5 => {
                let n: Vec<f64> = args[1..5].iter().filter_map(|a| a.parse().ok()).collect();
                // A row without throttle is an empty one.
                if let (Ok(motor), Ok(row)) = (args[0].parse(), <[f64; 4]>::try_from(n).map_err(|_| ()).and_then(|r| if r[0] == 0. { Err(()) } else { Ok(r) })) {
                    mixers.entry(mixer_profile).or_default().insert(motor, row);
                }
            }
            "map" if !args.is_empty() => d.map = args[0].into(),
            "aux" if args.len() >= 5 => {
                let n: Vec<u32> = args.iter().filter_map(|a| a.parse().ok()).collect();
                if n.len() >= 5 && n[3] < n[4] {
                    d.aux.push(Aux { mode: n[1], channel: n[2] + 5, low: n[3], high: n[4] });
                }
            }
            "serial" if args.len() >= 2 => {
                // `serial 0 64 …` (USART1 is 0), or `serial UART1 64 …` since 2025.
                let uart = uart_number(args[0]).or_else(|| args[0].parse::<u8>().ok().filter(|n| *n < 10).map(|n| n + 1));
                if let (Some(uart), Ok(mask)) = (uart, args[1].parse()) {
                    functions.push((uart, mask));
                }
            }
            "profile" | "control_profile" | "rateprofile" | "battery_profile" | "mixer_profile" if !args.is_empty() => {
                if let Ok(n) = args[0].parse::<u32>() {
                    let kind = match head {
                        "rateprofile" => "rate",
                        "battery_profile" => "battery",
                        "mixer_profile" => "mixer",
                        _ => "pid",
                    };
                    active.insert(kind, n);
                    if kind == "mixer" {
                        mixer_profile = n;
                    }
                    scope = Scope::Profile(kind, n);
                }
            }
            "set" => {
                if let Some((name, value)) = line[3..].split_once('=') {
                    scoped.insert((scope.clone(), name.trim().to_ascii_lowercase()), value.trim().into());
                }
            }
            _ => {}
        }
    }
    // The profile selected last is the one in use; settings of the others are left out.
    for ((scope, name), value) in scoped {
        match scope {
            Scope::Master => {}
            Scope::Profile(kind, n) if active.get(kind) == Some(&n) => {}
            _ => continue,
        }
        d.settings.insert(name, value);
    }
    // Betaflight reads the rows only with a custom mixer; iNav has no other kind.
    if d.mixer.is_empty() || d.mixer.to_ascii_uppercase().starts_with("CUSTOM") {
        d.mmix = mixers.remove(&active.get("mixer").copied().unwrap_or(0)).map(|m| m.into_values().collect()).unwrap_or_default();
    }
    let table = if d.firmware == "inav" { INAV_FUNCTIONS } else { BF_FUNCTIONS };
    for (uart, mask) in functions {
        let names: Vec<String> = table.iter().filter(|(bit, _)| mask & (1 << bit) != 0).map(|(_, n)| n.to_string()).collect();
        if !names.is_empty() {
            d.ports.insert(uart, names);
        }
    }
    // Betaflight 2026 dropped the `serial` lines: every feature names its own port, `rx_uart = UART2`.
    let named: Vec<(String, u8)> = d
        .settings
        .iter()
        .filter_map(|(k, v)| Some((plain_port(k.strip_suffix("_uart")?), uart_number(v)?)))
        .collect();
    for (what, uart) in named {
        let function = match what.as_str() {
            "vtx" => match d.settings.get("vtx_type").map(|v| v.to_ascii_uppercase()) {
                Some(v) if v.contains("TRAMP") => "tramp",
                Some(v) if v.contains("MSP") => "vtx_msp",
                _ => "smartaudio",
            }
            .to_string(),
            "osd" | "osd_displayport" => "vtx_msp".into(),
            other => other.into(),
        };
        if let Some(b) = d.settings.get(&format!("{what}_baud")).and_then(|b| b.parse().ok()) {
            d.baud.insert(uart, b);
        }
        let row = d.ports.entry(uart).or_default();
        if !row.contains(&function) {
            row.push(function);
        }
    }
    d
}

/// `Betaflight / STM32F405 (F405) 2026.12.2 …`, `INAV/SPEEDYBEEF405V3 8.0.0 …`.
fn header(d: &mut Dump, text: &str) {
    d.firmware = if text.starts_with("Betaflight") { "betaflight" } else { "inav" }.into();
    d.version = text
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.matches('.').count() >= 2)
        .unwrap_or("")
        .trim_end_matches(',')
        .into();
    let target = text.split_once('/').map(|(_, r)| r.trim()).unwrap_or("");
    let target = target.split_whitespace().next().unwrap_or("");
    let mcu = mcu_name(target);
    if mcu.is_empty() {
        if d.board.is_empty() {
            d.board = target.into();
        }
    } else {
        d.mcu = mcu;
    }
}

impl Dump {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.settings.get(name).map(String::as_str)
    }
    pub fn num(&self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }
    /// The motor count of the mixer, 4 when it has no rows and is not one of the known names.
    pub fn motors(&self) -> usize {
        if !self.mmix.is_empty() {
            return self.mmix.len();
        }
        let m = self.mixer.to_ascii_uppercase();
        if m.starts_with("HEX") || m.starts_with("Y6") {
            6
        } else if m.starts_with("OCTO") || m.starts_with("X8") {
            8
        } else if m.starts_with("TRI") || m == "BICOPTER" {
            3
        } else {
            4
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub const BF: &str = include_str!("testdata/speedybeef405v3_bf2026.txt");

    #[test]
    fn the_motor_rows_of_the_mixer_in_use_are_counted() {
        let six: String = (0..6).map(|m| format!("mmix {m}  1.000 -0.500  0.866  1.000\n")).collect();
        let d = parse(&format!("# INAV/SPEEDYBEEF405V3 8.0.0 Jan 1 2025 / 00:00:00 (abc)\n# mixer_profile\nmixer_profile 1\n\nmmix reset\n\n{six}mmix 6 0.000 0.000 0.000 0.000\nmixer_profile 2\nmmix 0 1.000 0.000 0.000 0.000\nmixer_profile 1\n"));
        assert_eq!((d.firmware.as_str(), d.motors()), ("inav", 6));
        assert_eq!(parse(&format!("mixer QUADX\n{six}")).motors(), 4, "left over from an earlier custom mixer");
        assert_eq!(parse(&format!("mixer CUSTOM\n{six}")).motors(), 6);
    }

    #[test]
    fn a_2026_dump_gives_board_pins_and_ports() {
        let d = parse(BF);
        assert_eq!((d.firmware.as_str(), d.version.as_str()), ("betaflight", "2026.12.2"));
        assert_eq!((d.board.as_str(), d.mcu.as_str()), ("SPEEDYBEEF405V3", "STM32F405"));
        assert_eq!(d.resources["MOTOR 1"], "PB6");
        assert_eq!(d.resources["SPI_MOSI 1"], "PA7");
        assert_eq!(d.timers["PB6"], "TIM4_CH1");
        assert_eq!(d.ports[&2], vec!["rx"]);
        assert!(d.features.contains("OSD") && !d.features.contains("GPS"));
        assert!(d.aux.is_empty());
        assert_eq!(d.get("p_roll"), Some("45"));
    }

    #[test]
    fn the_selected_profile_wins_and_old_serial_lines_are_read() {
        let d = parse("# Betaflight / STM32F7X2 (S7X2) 4.5.1 Jul 27 2024 / 1 (x) MSP API: 1.46\nserial 0 64 115200 57600 0 115200\nserial UART3 2048 115200 57600 0 115200\naux 0 0 0 1700 2100 0 0\nprofile 0\nset p_roll = 40\nprofile 1\nset p_roll = 60\nprofile 1\nrateprofile 0\nset roll_srate = 70\n");
        assert_eq!(d.get("p_roll"), Some("60"));
        assert_eq!(d.ports[&1], vec!["rx"]);
        assert_eq!(d.ports[&3], vec!["smartaudio"]);
        assert_eq!(d.aux[0].channel, 5);
        assert_eq!(d.mcu, "STM32F7X2");
    }

    #[test]
    fn inav_header_and_functions() {
        let d = parse("# INAV/SPEEDYBEEF405V3 8.0.0 Jan 1 2026 / 10:00:00 (abcd)\n# GCC-13\nserial 1 64 115200 115200 0 115200\nserial 5 2 115200 115200 0 115200\nset mc_p_roll = 40\n");
        assert_eq!((d.firmware.as_str(), d.board.as_str(), d.version.as_str()), ("inav", "SPEEDYBEEF405V3", "8.0.0"));
        assert_eq!(d.ports[&2], vec!["rx"]);
        assert_eq!(d.ports[&6], vec!["gps"]);
    }

    #[test]
    fn status_names_the_chips() {
        let d = parse("MCU: STM32F405xx CLK=168MHz\nGYRO: (1) BMI270 enabled locked dma\nBARO: DPS310\n");
        assert_eq!((d.mcu.as_str(), d.gyro.as_deref(), d.baro.as_deref()), ("STM32F405", Some("BMI270"), Some("DPS310")));
        assert_eq!(pin("C05").as_deref(), Some("PC5"));
        assert_eq!(pin("NONE"), None);
    }
}
