//! Betaflight and iNav settings as ArduPilot parameters. Every row says how far its value can be trusted.
use super::dump::{self, Dump};
use super::hw::Hw;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Row {
    pub from: String,
    pub param: String,
    pub value: Option<f64>,
    /// `direct`, `converted`, `starting_point`, `decide` or `not_moved`.
    pub kind: &'static str,
    pub note: String,
    /// One of its settings was changed by the user.
    pub changed: bool,
}

struct Rows<'a> {
    d: &'a Dump,
    out: Vec<Row>,
    named: std::collections::BTreeSet<String>,
}

fn round(v: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (v * k).round() / k
}

impl Rows<'_> {
    /// `from` is the names of the settings; their values are added.
    fn add(&mut self, from: &[&str], param: &str, value: impl Into<Option<f64>>, kind: &'static str, note: &str) {
        let changed = self.d.changed.as_ref().is_some_and(|c| from.iter().any(|k| c.contains(*k)));
        self.named.extend(from.iter().map(|k| k.to_string()));
        let from = from.iter().map(|k| match self.d.get(k) {
            Some(v) => format!("{k} = {v}"),
            None => k.to_string(),
        }).collect::<Vec<_>>().join(", ");
        self.out.push(Row { from, param: param.into(), value: value.into(), kind, note: note.into(), changed });
    }
}

/// Angular rate in deg/s at a stick position from 0 to 1, as Betaflight's rc.c computes it.
fn stick_rate(kind: &str, rc_rate: f64, srate: f64, expo: f64, x: f64) -> Option<f64> {
    let e = expo / 100.;
    let sup = |s: f64| 1. / (1. - x * s).clamp(0.01, 1.);
    let cubic = x.powi(3) * e + x * (1. - e);
    Some(match kind {
        "BETAFLIGHT" => {
            let x4 = x.powi(4) * e + x * (1. - e);
            let mut r = rc_rate / 100.;
            if r > 2. {
                r += 14.54 * (r - 2.);
            }
            200. * r * x4 * sup(srate / 100.)
        }
        "RACEFLIGHT" => {
            let c = (1. + e * (x * x - 1.)) * x;
            10. * rc_rate * c * (1. + c * srate / 100.)
        }
        "KISS" => 2000. * sup(srate / 100.) * cubic * rc_rate / 1000.,
        "ACTUAL" => {
            let center = rc_rate * 10.;
            x * center + (srate * 10. - center).max(0.) * x * (x.powi(5) * e + x * (1. - e))
        }
        "QUICK" => {
            let center = rc_rate * 2.;
            if center <= 0. {
                return None;
            }
            let max = (srate * 10.).max(center);
            center * cubic * sup(1. - center / max)
        }
        _ => return None,
    }.min(1998.))
}

/// ArduPilot's `input_expo` leaves the stick linear from 0.95 up.
const MAX_EXPO: f64 = 0.94;

/// Full-stick rate and the ArduPilot expo that keeps the rate near the stick center: its curve is (1-e)x/(1-e|x|).
fn rate_and_expo(at: impl Fn(f64) -> Option<f64>, limit: f64) -> Option<(f64, f64)> {
    let max = at(1.)?.min(limit);
    let center = at(0.01)? / 0.01;
    (max > 0. && center > 0.).then(|| (max.round(), round(1. - center / max, 2).clamp(-0.5, MAX_EXPO)))
}

/// Betaflight sums the terms in thousandths of the motor range with mixer factors of 1; ArduPilot takes radians and
/// factors of 0.5. So a gain is multiplied by the term's scale, by 57.3 deg/rad / 1000, and by 2.
const PID: f64 = 57.29578 / 1000. * 2.;
const P_SCALE: f64 = 0.032029;
const I_SCALE: f64 = 0.244381;
const D_SCALE: f64 = 0.000529;

fn protocol(function: &str) -> Option<(f64, &'static str)> {
    Some(match function {
        "msp" => (32., "MSP."),
        "gps" => (5., "GPS. The baud rate is found by itself."),
        "rx" => (23., "RC input. The receiver protocol is detected; RC_PROTOCOLS can limit it."),
        "mavlink" => (2., "MAVLink 2."),
        "smartport" => (10., "FrSky SmartPort in passthrough form, for the Yaapu script on the radio."),
        "ltm" => (25., "LTM telemetry."),
        "hott" => (27., "HoTT telemetry."),
        "ibus_telemetry" => (49., "i-BUS telemetry."),
        "esc_sensor" => (16., "ESC telemetry over a wire."),
        "smartaudio" => (37., "VTX control over SmartAudio."),
        "tramp" => (44., "VTX control over Tramp."),
        "vtx_msp" | "dji_osd" => (42., "Digital video goggles as an MSP DisplayPort. OSD_TYPE 5 selects it as the OSD."),
        "rcdevice" => (26., "RunCam camera control."),
        "optical_flow" => (18., "Optical flow; FLOW_TYPE names the sensor."),
        "rangefinder" => (9., "Rangefinder; RNGFND1_TYPE names the sensor."),
        _ => return None,
    })
}

pub fn translate(d: &Dump, board: Option<&Hw>, vehicle: &str, cells: Option<u32>, prop_in: Option<f64>) -> Value {
    let (copter, rover) = (!matches!(vehicle, "plane" | "rover"), vehicle == "rover");
    let bf = d.firmware == "betaflight";
    let mut r = Rows { d, out: Vec::new(), named: Default::default() };
    if copter {
        frame(&mut r);
    }
    ports(&mut r, board);
    receiver(&mut r, rover);
    if rover {
        drive(&mut r);
    } else {
        motors(&mut r, copter);
    }
    battery(&mut r, bf, cells, copter);
    if copter {
        rates(&mut r, bf);
        if bf {
            gains(&mut r, prop_in);
            filters(&mut r, prop_in);
        } else {
            r.add(&["mc_p_roll", "mc_i_roll", "mc_d_roll"], "ATC_RAT_*", None, "not_moved", "iNav scales its gains and mixer differently from Betaflight and no checked conversion is known here. ArduPilot's defaults, or its values for the propeller size, are the start.");
        }
    } else if rover {
        r.add(&["p_yaw", "fw_ff_yaw"], "ATC_STR_RAT_*", None, "not_moved", "Gains of an aircraft say nothing about steering wheels or driving motors. Rover has a steering rate loop and a speed loop (ATC_SPEED_*, CRUISE_SPEED, CRUISE_THROTTLE), tuned on the ground.");
    } else {
        r.add(&["fw_p_roll", "fw_ff_roll"], "RLL_RATE_*", None, "not_moved", "Fixed-wing gains have no checked conversion. AUTOTUNE finds them in flight.");
    }
    switches(&mut r, copter, rover, bf);
    rest(&mut r, rover);
    // What the user changed and no row covers, so that it is not lost in silence.
    let left: Option<Vec<String>> = d.changed.as_ref().map(|c| {
        c.iter().filter(|k| !r.named.contains(*k)).filter_map(|k| Some(format!("{k} = {}", d.get(k)?))).take(60).collect()
    });
    // A preference left at the old firmware's default is nobody's choice: ArduPilot's own default stays. What describes
    // the hardware goes over either way, and so do the gains, which ArduPilot's defaults do not fit on small propellers.
    let mut kept = serde_json::Map::new();
    if d.changed.is_some() {
        r.out.retain(|row| {
            let choice = ["ACRO_", "MOT_SPIN_", "ATC_RAT_YAW_"].iter().any(|p| row.param.starts_with(p));
            if row.changed || !choice {
                return true;
            }
            if let Some(v) = row.value {
                kept.insert(row.param.clone(), number(v));
            }
            false
        });
    }
    json!({
        "left_at_default": kept,
        "changed_elsewhere": left,
        "firmware": d.firmware, "version": d.version, "board": d.board, "vehicle": if copter { "copter" } else { vehicle },
        "settings": grouped(&r.out, d.changed.is_some()),
        "note": crate::outline::note!(
            "`direct`: the same thing under another name.",
            "`converted`: computed from the formulas of both firmwares.",
            "`starting_point`: the right order of magnitude, to be tuned from a flight log.",
            "`decide`: the user chooses, a null value is open.",
            "`not_moved`: no equivalent, or copying the number would be wrong.",
            "`changed`: true when the user had moved one of its settings from the old firmware's default, false when all were at the default and are not the user's tuning; absent when the read does not tell. Roll and pitch gains and filters are here either way, because ArduPilot's defaults do not fit small propellers.",
            "`changed_elsewhere`: changed settings without an entry; null when the read does not tell what was changed.",
            "`left_at_default`: the user never changed these in the old firmware, so ArduPilot's own defaults stay; the numbers are what the old defaults would be here, for a user who wants the same feel.",
            "Nothing was written.",
        ),
    })
}

/// Rows that say the same about several parameters become one entry, by kind.
/// `known`: the read tells what the user had changed.
fn grouped(rows: &[Row], known: bool) -> Value {
    let mut out: BTreeMap<&str, Vec<(Vec<&str>, serde_json::Map<String, Value>, &str, bool)>> = BTreeMap::new();
    for row in rows {
        let list = out.entry(row.kind).or_default();
        let at = list.iter().position(|g| g.2 == row.note && g.3 == row.changed).unwrap_or_else(|| {
            list.push((Vec::new(), Default::default(), &row.note, row.changed));
            list.len() - 1
        });
        let group = &mut list[at];
        if !group.0.contains(&row.from.as_str()) {
            group.0.push(&row.from);
        }
        if !row.param.is_empty() {
            group.1.insert(row.param.clone(), row.value.map_or(Value::Null, number));
        }
    }
    out.into_iter().map(|(kind, list)| (kind.to_string(), list.into_iter().map(|(from, set, note, changed)| {
        let mut g = json!({ "from": from.join("; "), "set": set, "note": note });
        if known {
            g["changed"] = json!(changed);
        }
        g
    }).collect())).collect::<serde_json::Map<_, _>>().into()
}

fn number(v: f64) -> Value {
    if v.fract() == 0. { json!(v as i64) } else { json!(v) }
}

/// Splits the proposed values by what the linked vehicle holds: names it lacks, and values it already has.
pub fn against_vehicle(v: &mut Value, params: &std::collections::HashMap<String, f64>, complete: bool) {
    let (mut same, mut missing) = (Vec::new(), Vec::new());
    let Some(kinds) = v["settings"].as_object_mut() else { return };
    for group in kinds.values_mut().filter_map(Value::as_array_mut).flatten() {
        let Some(set) = group["set"].as_object_mut() else { continue };
        let mut now = serde_json::Map::new();
        set.retain(|name, want| match params.get(name) {
            Some(have) if want.as_f64().is_some_and(|w| (w - have).abs() <= 1e-4 * w.abs().max(0.01)) => {
                same.push(name.clone());
                false
            }
            None if complete && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') => {
                missing.push(name.clone());
                false
            }
            Some(have) => {
                // The link carries 32-bit values: 0.135 and not 0.13500000536.
                now.insert(name.clone(), number((*have as f32).to_string().parse().unwrap_or(*have)));
                true
            }
            None => true,
        });
        if !now.is_empty() {
            group["now"] = now.into();
        }
    }
    for list in kinds.values_mut().filter_map(Value::as_array_mut) {
        list.retain(|g| !g["from"].as_str().unwrap_or("").is_empty() && (g["set"].as_object().is_some_and(|s| !s.is_empty()) || g["note"].as_str().is_some_and(|n| n.starts_with(NO_PARAM))));
    }
    v["already_on_vehicle"] = json!(same);
    if !missing.is_empty() {
        v["not_in_this_firmware"] = json!(missing);
    }
}

/// Lines of the board's README that name one of the parameters, or the serial port a parameter belongs to.
pub fn readme_lines(v: &Value, readme: &str) -> Vec<String> {
    let mut names: Vec<&str> = Vec::new();
    for group in v["settings"].as_object().into_iter().flat_map(|k| k.values()).filter_map(Value::as_array).flatten() {
        for name in group["set"].as_object().into_iter().flat_map(|s| s.keys()) {
            names.push(name);
            names.extend(name.strip_suffix("_PROTOCOL"));
        }
    }
    readme.lines()
        .filter(|l| l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| names.contains(&w)))
        .map(|l| l.trim_start_matches(['-', '*', ' ']).trim().to_string())
        .collect()
}

/// Starts the note of a row that has no parameter to show.
const NO_PARAM: &str = "No equal:";

/// The motor rows of the usual quad X: rear right, front right, rear left, front left, as both projects number it.
fn quad_x(rows: &[[f64; 4]]) -> bool {
    let signs: Vec<[bool; 3]> = rows.iter().map(|m| [m[1] > 0., m[2] > 0., m[3] > 0.]).collect();
    signs == [[false, true, false], [false, false, true], [true, true, true], [true, false, false]]
}

fn frame(r: &mut Rows) {
    let mixer = r.d.mixer.to_ascii_uppercase();
    let reversed = r.d.get("yaw_motors_reversed").or_else(|| r.d.get("motor_direction_inverted")) == Some("ON");
    let from = format!("mixer {}", if mixer.is_empty() { "?" } else { &mixer });
    let moved = r.d.get("motor_output_reordering").is_some_and(|v| v != "0,1,2,3,4,5,6,7" && v.split(',').enumerate().any(|(i, n)| n.trim().parse() != Ok(i)));
    let rows = r.d.mmix.len();
    let from = if rows > 0 { format!("{rows} motors in mmix") } else { from };
    if (mixer == "QUADX" && rows == 0) || quad_x(&r.d.mmix) {
        r.add(&[&from], "FRAME_CLASS", 1., "direct", "Quad.");
        r.add(&["yaw_motors_reversed"], "FRAME_TYPE", if reversed { 18. } else { 12. }, "direct", if reversed {
            "BetaFlightX with the motors reversed (props out): motors stay on their pads."
        } else {
            "BetaFlightX: motors stay on their pads and keep their spin direction. The motor test confirms the order, without propellers."
        });
    } else {
        r.add(&[&from], "FRAME_CLASS", None, "decide", "ArduPilot numbers the motors of this frame in its own order; the frame and SERVOx_FUNCTION have to be set by position.");
    }
    if moved {
        r.add(&["motor_output_reordering"], "SERVOx_FUNCTION", None, "decide", "The motors were remapped in software. The same swap goes into SERVO1_FUNCTION and on (33 is motor 1).");
    }
    for (axis, param) in [("align_board_roll", "roll"), ("align_board_pitch", "pitch"), ("align_board_yaw", "yaw")] {
        if r.d.num(axis).is_some_and(|v| v != 0.) {
            r.add(&[axis], "AHRS_ORIENTATION", None, "decide", &format!("The board is mounted turned in {param}. ArduPilot has a list of orientations; the horizon has to follow the frame when it is tilted by hand."));
        }
    }
}

fn ports(r: &mut Rows, board: Option<&Hw>) {
    let ports = r.d.ports.clone();
    for (uart, functions) in ports {
        let from = format!("UART{uart}: {}", functions.join(" + "));
        let slot = board.and_then(|b| b.serial_order.iter().position(|u| *u == uart));
        let name = match slot {
            Some(n) => format!("SERIAL{n}_PROTOCOL"),
            None => format!("SERIALx_PROTOCOL of UART{uart}"),
        };
        if board.is_some() && slot.is_none() {
            r.add(&[&from], &name, None, "decide", "ArduPilot does not define this port on this board; the device has to move to another one.");
            continue;
        }
        // Telemetry of a CRSF or FPort receiver shares its port; the main function decides.
        let main = functions.iter().find(|f| *f != "msp").or(functions.first());
        match main.and_then(|f| protocol(f).map(|p| (f, p))) {
            Some((f, (value, note))) => {
                r.add(&[&from], &name, value, "direct", note);
                if let (Some(n), Some(baud)) = (slot, r.d.baud.get(&uart).copied().filter(|_| f == "mavlink")) {
                    r.add(&[&from], &format!("SERIAL{n}_BAUD"), (baud / 1000) as f64, "direct", "In thousands.");
                }
            }
            None => r.add(&[&from], &name, None, "not_moved", "ArduPilot has no such device on a serial port."),
        }
    }
}

fn receiver(r: &mut Rows, rover: bool) {
    if let Some(kind) = r.d.get("serialrx_provider").map(str::to_ascii_uppercase) {
        if kind == "CRSF" || kind == "ELRS" {
            r.add(&["serialrx_provider"], "RSSI_TYPE", 3., "direct", "Link quality comes with the CRSF frames. Telemetry to the radio works over the same port.");
        } else {
            r.add(&["serialrx_provider"], "RC_PROTOCOLS", 1., "direct", "All protocols, the default: the receiver is detected.");
        }
    }
    // A `diff` leaves the default order out.
    let map = if r.d.map.is_empty() { "AETR1234".to_string() } else { r.d.map.clone() };
    let letters: Vec<char> = map.chars().take(4).collect();
    if letters.len() == 4 {
        for (letter, param) in [('A', "RCMAP_ROLL"), ('E', "RCMAP_PITCH"), ('T', "RCMAP_THROTTLE"), ('R', "RCMAP_YAW")] {
            if let Some(at) = letters.iter().position(|c| *c == letter) {
                r.add(&[&format!("map {map}")], param, (at + 1) as f64, "direct", if rover {
                    "Channel order. On a rover the roll stick steers, and the throttle stick is centred at zero speed."
                } else {
                    "Channel order. The pitch stick direction is checked in the radio calibration."
                });
            }
        }
        if rover {
            return;
        }
        let pitch = letters.iter().position(|c| *c == 'E').map_or("RCn_REVERSED of the pitch channel".into(), |at| format!("RC{}_REVERSED", at + 1));
        r.add(&[&format!("map {map}")], &pitch, 1., "converted", "A radio set up for Betaflight sends more for stick forward; ArduPilot expects less. Pulling the stick back has to raise the nose on the attitude display before the first flight.");
    }
}

fn motors(r: &mut Rows, copter: bool) {
    let kind = r.d.get("motor_pwm_protocol").unwrap_or("").to_ascii_uppercase();
    let value = match kind.as_str() {
        "DSHOT150" => Some(4.),
        "DSHOT300" => Some(5.),
        "DSHOT600" => Some(6.),
        "ONESHOT125" => Some(2.),
        "BRUSHED" => Some(3.),
        "PWM" | "STANDARD" => Some(0.),
        _ => None,
    };
    let param = if copter { "MOT_PWM_TYPE" } else { "SERVO_DSHOT_RATE / Q_M_PWM_TYPE" };
    match value {
        Some(6.) => r.add(&["motor_pwm_protocol"], param, 5., "starting_point", "DShot300 in place of DShot600: ArduPilot's loop does not use the higher rate and the slower signal is less open to noise. 6 is DShot600."),
        Some(v) => r.add(&["motor_pwm_protocol"], param, v, "direct", "The ESC protocol."),
        None if !kind.is_empty() => r.add(&["motor_pwm_protocol"], param, None, "decide", "ArduPilot does not have this ESC protocol; DShot300 suits most ESCs that have it."),
        None => {}
    }
    if r.d.get("dshot_bidir") == Some("ON") {
        let mask = (1u32 << r.d.motors()) - 1;
        r.add(&["dshot_bidir"], "SERVO_BLH_BDMASK", mask as f64, "direct", "RPM from the ESCs over the signal wire. It needs a firmware build whose outputs support it; the board detail lists them as `bidir`.");
    }
    if r.d.num("motor_poles").is_some() {
        let poles = r.d.num("motor_poles");
        r.add(&["motor_poles"], "SERVO_BLH_POLES", poles, "direct", "For the RPM that the ESCs report.");
    }
    if !copter {
        return;
    }
    // Percent in hundredths: `motor_idle` since 2025, `dshot_idle_value` before.
    for name in ["motor_idle", "dshot_idle_value"] {
        if let Some(v) = r.d.num(name).filter(|v| *v > 0. && *v <= 2000.) {
            let arm = round(v / 10_000., 3);
            r.add(&[name], "MOT_SPIN_ARM", arm, "starting_point", "The idle on the ground. The motor test shows the lowest value at which every motor starts cleanly.");
            r.add(&[name], "MOT_SPIN_MIN", round((arm + 0.03).max(0.07), 3), "starting_point", "The lowest output in flight, kept above MOT_SPIN_ARM.");
            break;
        }
    }
    if r.d.num("thrust_linear").is_some_and(|v| v > 0.) {
        r.add(&["thrust_linear"], "MOT_THST_EXPO", None, "not_moved", "Both straighten the thrust curve, with different formulas. The ArduPilot value follows the propeller size.");
    }
}

/// What drives a rover: the ESC protocol, by Rover's own MOT_PWM_TYPE numbers. The mixer of an aircraft does not carry over.
fn drive(r: &mut Rows) {
    r.add(&["mixer"], "SERVOx_FUNCTION", None, "decide", "The mixer of an aircraft does not fit a rover. Steered wheels take GroundSteering (26) and Throttle (70); separate left and right motors take ThrottleLeft (73) and ThrottleRight (74).");
    let kind = r.d.get("motor_pwm_protocol").unwrap_or("").to_ascii_uppercase();
    let value = match kind.as_str() {
        "PWM" | "STANDARD" => Some(0.),
        "ONESHOT125" => Some(2.),
        "DSHOT150" => Some(5.),
        "DSHOT300" => Some(6.),
        "DSHOT600" => Some(7.),
        _ => None,
    };
    if kind.is_empty() {
        return;
    }
    let note = "Rover has its own numbers for MOT_PWM_TYPE. An ESC that has to drive backwards needs its 3D (reversible) mode, or a brushed type of this parameter.";
    r.add(&["motor_pwm_protocol"], "MOT_PWM_TYPE", value, if value.is_some() { "starting_point" } else { "decide" }, note);
}

fn battery(r: &mut Rows, bf: bool, cells: Option<u32>, copter: bool) {
    let (scale, div, mult) = (r.d.num("vbat_scale"), r.d.num("vbat_divider"), r.d.num("vbat_multiplier"));
    if let Some(s) = scale {
        // Betaflight: volts at the pin * scale / divider / multiplier. iNav keeps the ratio in hundredths.
        let v = if bf { s / div.unwrap_or(10.).max(1.) / mult.unwrap_or(1.).max(1.) } else { s / 100. };
        r.add(&["vbat_scale", if bf { "vbat_divider" } else { "vbat_meter_type" }], "BATT_VOLT_MULT", round(v, 3), "converted", "The divider of the voltage input. A multimeter reading confirms it.");
    }
    let name = if bf { "ibata_scale" } else { "current_meter_scale" };
    if let Some(s) = r.d.num(name).filter(|s| *s > 0.) {
        r.add(&[name], "BATT_AMP_PERVLT", round(10_000. / s, 2), "converted", "Amperes per volt of the current sensor. It belongs to the ESC, so ArduPilot's default for the board, set for some other ESC, can be far from it. A charger's mAh after a flight confirms it.");
    }
    if r.d.num("ibata_offset").is_some_and(|v| v != 0.) {
        r.add(&["ibata_offset"], "BATT_AMP_OFFSET", None, "decide", "The offset is in other units. The current shown with the motors stopped gives it.");
    }
    if let Some(v) = ["bat_capacity", "battery_capacity"].iter().find_map(|k| r.d.num(k).filter(|v| *v > 0.).map(|v| (*k, v))) {
        r.add(&[v.0], "BATT_CAPACITY", v.1, "direct", "mAh.");
    }
    let forced = r.d.num("force_battery_cell_count").filter(|n| *n > 0.);
    let cells = cells.map(f64::from).or(forced);
    let volts = |k: &str| r.d.num(k).map(|v| if v > 50. { v / 100. } else { v / 10. });
    let (max, warn, min) = (volts("vbat_max_cell_voltage"), volts("vbat_warning_cell_voltage"), volts("vbat_min_cell_voltage"));
    for (key, cell, param, note) in [
        ("vbat_max_cell_voltage", max, "MOT_BAT_VOLT_MAX", "Full battery: gains are scaled by the voltage between this and MOT_BAT_VOLT_MIN."),
        ("vbat_min_cell_voltage", min, "MOT_BAT_VOLT_MIN", "Empty battery, for the same scaling."),
        ("vbat_warning_cell_voltage", warn, "BATT_LOW_VOLT", "The first battery failsafe. ArduPilot acts on it: BATT_FS_LOW_ACT chooses what it does, 0 is a warning only."),
        ("vbat_min_cell_voltage", min, "BATT_CRT_VOLT", "The second battery failsafe, with BATT_FS_CRT_ACT."),
    ] {
        let Some(cell) = cell else { continue };
        // Only the copter's motors are scaled by these.
        if !copter && param.starts_with("MOT_") {
            continue;
        }
        match cells {
            Some(n) => r.add(&[key], param, round(cell * n, 1), "converted", &format!("{note} {n} cells.")),
            None => r.add(&[key], param, None, "decide", "Volts per cell, times the number of cells: `cells` in the call gives them."),
        }
    }
}

fn rates(r: &mut Rows, bf: bool) {
    let kind = r.d.get("rates_type").unwrap_or(if bf { "BETAFLIGHT" } else { "INAV" }).to_ascii_uppercase();
    let curve = |axis: &str| {
        let n = |k: String| r.d.num(&k);
        if bf {
            let (rc, s, e) = (n(format!("{axis}_rc_rate"))?, n(format!("{axis}_srate"))?, n(format!("{axis}_expo")).unwrap_or(0.));
            let kind = kind.clone();
            rate_and_expo(move |x| stick_rate(&kind, rc, s, e, x), if axis == "yaw" { 360. } else { 1080. })
        } else {
            // Tens of deg/s at full stick, with a cubic expo.
            let max = n(format!("{axis}_rate"))? * 10.;
            let e = n(if axis == "yaw" { "rc_yaw_expo".into() } else { "rc_expo".to_string() }).unwrap_or(0.) / 100.;
            rate_and_expo(move |x| Some(max * (x.powi(3) * e + x * (1. - e))), if axis == "yaw" { 360. } else { 1080. })
        }
    };
    let (roll, pitch, yaw) = (curve("roll"), curve("pitch"), curve("yaw"));
    let names = |axis: &str| if bf { vec!["rates_type".to_string(), format!("{axis}_rc_rate"), format!("{axis}_srate"), format!("{axis}_expo")] } else { vec![format!("{axis}_rate"), "rc_expo".into()] };
    for (axis, got, params) in [("roll", roll, ("ACRO_RP_RATE", "ACRO_RP_EXPO")), ("yaw", yaw, ("ACRO_Y_RATE", "ACRO_Y_EXPO"))] {
        let from = names(axis);
        let from: Vec<&str> = from.iter().map(String::as_str).collect();
        match got {
            Some((max, expo)) => {
                let note = if axis == "yaw" && max >= 360. { "deg/s at full stick, limited to the documented 360." } else { "deg/s at full stick, in Acro." };
                r.add(&from, params.0, max, "converted", note);
                r.add(&from, params.1, expo, "converted", "Keeps the rate near the stick center; the curve between is close, not equal.");
            }
            None => r.add(&from, params.0, None, "decide", "This rate type is not converted."),
        }
    }
    if let (Some(a), Some(b)) = (roll, pitch) {
        if a != b {
            r.add(&["pitch_rc_rate", "pitch_srate", "pitch_rate"], "ACRO_RP_RATE", None, "decide", "Roll and pitch differ here and share one rate in ArduPilot; the roll values were used.");
        }
    }
}

/// The gyro low-pass for a propeller: 80 Hz at 5 in, 40 at 10, 20 at 20 (ArduPilot's "Setting the aircraft up for
/// tuning"). With no size known it is that of 10 in: more delay than a smaller one needs, and the gains allow for it.
fn gyro_filter(prop_in: Option<f64>) -> f64 {
    (400. / prop_in.unwrap_or(10.)).clamp(20., 100.).round()
}

/// One rate loop: gains, the filters in front of them in Hz, and the delay of the code in seconds.
struct Loop<'a> {
    p: f64,
    i: f64,
    d: f64,
    gyro_pt1: &'a [f64],
    gyro_biquad: Option<f64>,
    dterm_pt1: &'a [f64],
    delay: f64,
}

/// How strongly an airframe may answer before this loop oscillates by itself. The motor lag is a common one for small
/// motors; it hardly moves the ratio of two loops, and only the ratio is used.
fn gain_limit(l: &Loop) -> Option<f64> {
    const MOTOR_LAG: f64 = 0.035;
    let lag = |hz: &[f64], w: f64| {
        hz.iter().filter(|h| **h > 0.).fold((1., 0.), |(mag, ph), h| {
            let x = w / (std::f64::consts::TAU * h);
            (mag / x.hypot(1.), ph - x.atan())
        })
    };
    // Down from 400 Hz to where the phase comes back over -180 degrees.
    let mut hz = 400.;
    while hz > 1. {
        let w = std::f64::consts::TAU * hz;
        let (dm, dp) = lag(l.dterm_pt1, w);
        let (re, im) = (l.p - l.d * w * dm * dp.sin(), l.d * w * dm * dp.cos() - l.i / w);
        let (gm, gp) = lag(l.gyro_pt1, w);
        let (bm, bp) = l.gyro_biquad.map_or((1., 0.), |f| {
            let x = hz / f;
            let (a, b) = (1. - x * x, std::f64::consts::SQRT_2 * x);
            (1. / a.hypot(b), -b.atan2(a))
        });
        let phase = im.atan2(re) + gp + bp - w * l.delay - (w * MOTOR_LAG).atan() - std::f64::consts::FRAC_PI_2;
        if phase > -std::f64::consts::PI {
            return Some(w * (w * MOTOR_LAG).hypot(1.) / (re.hypot(im) * gm * bm));
        }
        hz /= 1.002;
    }
    None
}

/// The same gain is less stable behind ArduPilot's slower loop and lower filters. This is the share of the Betaflight
/// roll or pitch gains that keeps the distance to oscillation they had there.
fn same_margin(r: &Rows, axis: &str, p: f64, d: f64, prop_in: Option<f64>) -> Option<f64> {
    // A `diff` leaves out what is at the default, so a filter that is not named is on, at Betaflight's default.
    let hz = |names: &[&str], default: f64| {
        let set: Vec<f64> = names.iter().filter_map(|k| r.d.num(k)).collect();
        set.iter().copied().find(|v| *v > 0.).unwrap_or(if set.is_empty() { default } else { 0. })
    };
    let there = gain_limit(&Loop {
        p, d,
        i: r.d.num(&format!("i_{axis}")).unwrap_or(80.) * I_SCALE * PID,
        gyro_pt1: &[hz(&["gyro_lpf1_dyn_min_hz", "gyro_lpf1_static_hz"], 250.), hz(&["gyro_lpf2_static_hz"], 500.)],
        gyro_biquad: None,
        dterm_pt1: &[hz(&["dterm_lpf1_dyn_min_hz", "dterm_lpf1_static_hz"], 75.), hz(&["dterm_lpf2_static_hz"], 150.)],
        delay: 0.0015,
    })?;
    let gyro = gyro_filter(prop_in);
    // Scaling all gains by a share divides the limit by it. 400 Hz loop: one and a half periods.
    let here = gain_limit(&Loop { p, i: p, d, gyro_pt1: &[], gyro_biquad: Some(gyro), dterm_pt1: &[gyro / 2.], delay: 0.004 })?;
    Some((here / there).min(1.))
}

fn gains(r: &mut Rows, prop_in: Option<f64>) {
    // Until 4.5 `d_roll` was the peak and `d_min_roll` the resting value; later `d_roll` rests and `d_max_roll` peaks.
    let old = r.d.settings.contains_key("d_min_roll");
    for (axis, p) in [("roll", "RLL"), ("pitch", "PIT"), ("yaw", "YAW")] {
        let pk = format!("p_{axis}");
        let Some(gain) = r.d.num(&pk) else { continue };
        let low = format!("d_min_{axis}");
        let dk = if old && r.d.num(&low).is_some_and(|v| v > 0.) { low } else { format!("d_{axis}") };
        let full = gain * P_SCALE * PID;
        let d = r.d.num(&dk).map(|d| d * D_SCALE * PID);
        let keep = if axis == "yaw" { Some(1.) } else { same_margin(r, axis, full, d.unwrap_or(0.), prop_in) };
        let Some(keep) = keep else {
            r.add(&[&pk], &format!("ATC_RAT_{p}_P"), None, "decide", "The stability of this loop could not be compared with ArduPilot's.");
            continue;
        };
        let gain = round(full * keep, 3);
        let note = if axis == "yaw" {
            "Same proportional action per degree per second."
        } else {
            "The same action per degree per second would oscillate: ArduPilot's loop and gyro filter are slower. P and D are lowered together, to keep the distance to oscillation they had, for the INS_GYRO_FILTER given here; they do not fit the old value of that filter."
        };
        r.add(&[&pk], &format!("ATC_RAT_{p}_P"), gain, "starting_point", note);
        let ik = format!("i_{axis}");
        let (share, value) = if axis == "yaw" { ("a tenth of P", round(gain / 10., 4)) } else { ("equal to P", gain) };
        r.add(&[&ik], &format!("ATC_RAT_{p}_I"), value, "starting_point", &format!("ArduPilot's rule, {share}. The Betaflight number is not copied: it converts to many times more, which works there only with I-term relax."));
        if axis != "yaw" {
            if let Some(d) = d {
                r.add(&[&dk], &format!("ATC_RAT_{p}_D"), round(d * keep, 5), "starting_point", "The resting D, lowered with P. Too much of it heats the motors before anything is seen in the air.");
            }
        }
    }
    r.add(&["f_roll", "d_max_gain", "tpa_rate"], "", None, "not_moved", "No equal: feedforward, D max boost and TPA. ArduPilot shapes the target rate, has no D boost, and scales gains by battery voltage and thrust.");
}

fn filters(r: &mut Rows, prop_in: Option<f64>) {
    let gyro = gyro_filter(prop_in);
    if let Some(hz) = ["dterm_lpf1_dyn_min_hz", "dterm_lpf1_static_hz"].iter().find_map(|k| r.d.num(k).filter(|v| *v > 0.).map(|v| (*k, v))) {
        for p in ["RLL", "PIT"] {
            r.add(&[hz.0], &format!("ATC_RAT_{p}_FLTD"), hz.1.min(gyro / 2.), "starting_point", "The D low-pass: half of INS_GYRO_FILTER, ArduPilot's rule, or the old one when it is lower.");
        }
    }
    r.add(&["gyro_lpf1_static_hz", "gyro_lpf1_dyn_min_hz", "gyro_lpf2_static_hz"], "INS_GYRO_FILTER", gyro, "starting_point", if prop_in.is_some() {
        "ArduPilot's value for the propeller size. Betaflight leaves the gyro nearly open because its notches run first."
    } else {
        "ArduPilot's value for 10 in propellers, as the size is not known: `prop_in` in the call gives it, and the roll and pitch gains follow. For larger propellers this is too high."
    });
    if r.d.get("dshot_bidir") == Some("ON") && r.d.num("rpm_filter_harmonics").is_some_and(|v| v > 0.) {
        let n = r.d.num("rpm_filter_harmonics").unwrap_or(3.).min(8.) as u32;
        let low = r.d.num("rpm_filter_min_hz").unwrap_or(100.);
        let from = ["rpm_filter_harmonics", "rpm_filter_min_hz"];
        r.add(&from, "INS_HNTCH_ENABLE", 1., "direct", "The harmonic notch is the RPM filter.");
        r.add(&from, "INS_HNTCH_MODE", 3., "direct", "It follows the RPM from the ESCs, with SERVO_BLH_BDMASK set.");
        r.add(&from, "INS_HNTCH_REF", 1., "direct", "It turns the tracking on: at 0, the default, the notch stays at INS_HNTCH_FREQ.");
        r.add(&from, "INS_HNTCH_HMNCS", ((1u32 << n) - 1) as f64, "direct", "The same harmonics, as bits.");
        r.add(&from, "INS_HNTCH_FREQ", low, "starting_point", "The lowest frequency the notch goes down to.");
        r.add(&from, "INS_HNTCH_BW", round(low / 2., 0), "starting_point", "Half of the frequency.");
        r.add(&from, "INS_HNTCH_OPTS", 2., "starting_point", "One notch per motor, as in Betaflight. It costs processor time.");
    } else if r.d.num("dyn_notch_count").is_some_and(|v| v > 0.) {
        r.add(&["dyn_notch_count", "dyn_notch_min_hz", "dyn_notch_max_hz"], "INS_HNTCH_*", None, "decide", "The dynamic notch finds noise by itself. ArduPilot's harmonic notch follows the throttle, the RPM or, on processors with room for it, an FFT; its frequency comes from a hover log.");
    }
}

fn switches(r: &mut Rows, copter: bool, rover: bool, bf: bool) {
    let aux = r.d.aux.clone();
    // The channel ArduPilot takes flight modes from by default. A switch function on it stops arming.
    let modes = if copter { 5 } else { 8 };
    let (mode_channel, mode_slots) = if rover { ("MODE_CH", "MODEn") } else { ("FLTMODE_CH", "FLTMODEn") };
    let is_mode = |a: &dump::Aux| a.mode == 1 || a.mode == 2;
    if let Some(taken) = aux.iter().find(|a| a.channel == modes && !is_mode(a)) {
        let own = aux.iter().find(|a| is_mode(a) && !aux.iter().any(|b| b.channel == a.channel && !is_mode(b))).map(|a| a.channel as f64);
        let from = format!("AUX{} {}-{}: mode id {}", taken.channel - 4, taken.low, taken.high, taken.mode);
        r.add(&[&from], mode_channel, own, if own.is_some() { "converted" } else { "decide" }, &format!(
            "Channel {modes} is ArduPilot's flight mode channel by default, and a switch function on the same channel stops arming (`Mode channel and RC{modes}_OPTION conflict`). {mode_channel} is {}{}.",
            if own.is_some() { "the channel of the old mode switch" } else { "a channel with no other function" },
            // Rover has no value for "no mode channel".
            if rover { "" } else { ", or 0 for none" }));
    }
    for a in aux {
        let from = format!("AUX{} {}-{}", a.channel - 4, a.low, a.high);
        let option = format!("RC{}_OPTION", a.channel);
        // Permanent ids: Betaflight's rc_modes / msp_box, iNav's fc_msp_box.
        match (a.mode, bf) {
            (0, _) => r.add(&[&format!("{from}: ARM")], &option, 153., "direct", "Arm and disarm on the switch, high to arm. The yaw stick also arms unless ARMING_RUDDER is 0."),
            (1 | 2, _) if rover => r.add(&[&format!("{from}: ANGLE or HORIZON")], mode_slots, None, "decide", "A rover has no such mode. Its stick modes are Manual, Acro and Steering, and Hold stops it."),
            (35, true) if rover => r.add(&[&format!("{from}: FLIP OVER AFTER CRASH")], &option, None, "not_moved", "Turtle mode is only for a copter."),
            (1, _) => r.add(&[&format!("{from}: ANGLE")], "FLTMODEn", 0., "decide", "Angle is Stabilize. ArduPilot takes modes from one channel, FLTMODE_CH, in six positions; without a switch position for Acro it stays in the mode of that channel."),
            (2, _) => r.add(&[&format!("{from}: HORIZON")], "FLTMODEn", 1., "decide", "Nearest is Acro with ACRO_TRAINER."),
            (13, _) => r.add(&[&format!("{from}: BEEPER")], &option, None, "decide", "ArduPilot sounds the lost-vehicle alarm from the sticks or with option 30."),
            (35, true) => r.add(&[&format!("{from}: FLIP OVER AFTER CRASH")], &option, 151., "direct", "Turtle mode. It needs DShot."),
            (46, true) | (10, false) | (11, false) => r.add(&[&format!("{from}: return or position hold")], &option, 4., "decide", "Option 4 is RTL; Loiter and PosHold are flight modes. All of them need a GPS fix and a compass or a moving-yaw estimate."),
            (id, _) => r.add(&[&format!("{from}: mode id {id}")], &option, None, "decide", "This switch has no automatic match."),
        }
    }
}

fn rest(r: &mut Rows, rover: bool) {
    if rover && r.d.get("failsafe_procedure").is_some() {
        r.add(&["failsafe_procedure"], "FS_ACTION", None, "decide", "A lost radio on a rover acts by FS_ACTION, after FS_TIMEOUT: 2 is Hold, which stops it, and is the default; 1 is RTL with a position.");
    } else if r.d.get("failsafe_procedure").is_some() {
        r.add(&["failsafe_procedure"], "FS_THR_ENABLE", None, "decide", "Betaflight drops by default. ArduPilot returns or lands: 1 is RTL with a position, 3 always lands. Without a GPS, landing is what is left.");
    }
    if r.d.features.contains("GPS") {
        r.add(&["gps_provider"], "GPS1_TYPE", 1., "direct", "Detected by itself.");
    }
    if r.d.num("vtx_freq").is_some_and(|v| v > 0.) {
        let f = r.d.num("vtx_freq");
        r.add(&["vtx_freq"], "VTX_FREQ", f, "direct", "MHz, with VTX_ENABLE 1 and SmartAudio or Tramp on its port.");
        r.add(&["vtx_power"], "VTX_POWER", None, "decide", "In mW in ArduPilot; the level number means what the video transmitter's table says.");
    }
    if r.d.features.contains("OSD") {
        r.add(&["feature OSD"], "OSD1_*", None, "not_moved", "Positions of the OSD elements use another grid and list. The OSD editor lays them out.");
    }
    if r.d.features.contains("LED_STRIP") {
        r.add(&["feature LED_STRIP"], "SERVOx_FUNCTION", 120., "decide", "120 is NeoPixel 1 on the output that drives the LED pad, with NTF_LED_TYPES including NeoPixel.");
    }
}

#[cfg(test)]
mod tests {
    use super::super::{boards, dump};
    use super::*;

    fn row(v: &Value, param: &str) -> Value {
        for (kind, list) in v["settings"].as_object().unwrap() {
            for g in list.as_array().unwrap() {
                if let Some(value) = g["set"].get(param) {
                    return json!({ "kind": kind, "value": value });
                }
            }
        }
        panic!("{param} missing")
    }

    #[test]
    fn a_linked_vehicle_leaves_only_what_changes() {
        let d = dump::parse(dump::tests::BF);
        let mut v = translate(&d, boards::find("speedybeef4v3"), "copter", Some(6), None);
        let before = v.to_string().len();
        let params = [("FRAME_TYPE", 12.), ("FRAME_CLASS", 0.), ("ATC_RAT_RLL_P", 0.135)].map(|(k, x)| (k.to_string(), x)).into();
        against_vehicle(&mut v, &params, true);
        assert_eq!(v["already_on_vehicle"], json!(["FRAME_TYPE"]));
        assert!(v["not_in_this_firmware"].as_array().unwrap().contains(&json!("MOT_PWM_TYPE")));
        assert_eq!(row(&v, "FRAME_CLASS")["value"].as_f64(), Some(1.));
        assert!(v.to_string().contains(r#""now":{"FRAME_CLASS":0}"#) && v.to_string().contains(r#""ATC_RAT_RLL_P":0.135"#));
        assert!(v["settings"]["not_moved"].to_string().contains("feedforward"));
        assert!(v.to_string().len() < before);
    }

    #[test]
    fn a_real_dump_becomes_parameters() {
        let d = dump::parse(dump::tests::BF);
        let v = translate(&d, boards::find("speedybeef4v3"), "copter", Some(6), None);
        for (param, value) in [
            ("FRAME_TYPE", 12.), ("SERIAL1_PROTOCOL", 42.), ("SERIAL2_PROTOCOL", 23.), ("SERIAL4_PROTOCOL", 32.), ("RSSI_TYPE", 3.), ("RCMAP_THROTTLE", 3.), ("MOT_PWM_TYPE", 5.),
            ("BATT_VOLT_MULT", 11.), ("BATT_AMP_PERVLT", 25.91), ("BATT_LOW_VOLT", 21.), ("MOT_BAT_VOLT_MAX", 25.8),
            ("ACRO_RP_RATE", 670.), ("ACRO_RP_EXPO", 0.89), ("ACRO_Y_RATE", 360.),
            ("ATC_RAT_RLL_P", 0.031), ("ATC_RAT_RLL_I", 0.031), ("ATC_RAT_RLL_D", 0.00035), ("MOT_SPIN_ARM", 0.055),
        ] {
            assert_eq!(row(&v, param)["value"].as_f64(), Some(value), "{param}");
        }
        assert_eq!(row(&v, "INS_GYRO_FILTER")["value"].as_f64(), Some(40.));
    }

    #[test]
    fn the_readme_adds_what_it_says_about_the_same_ports() {
        let v = translate(&dump::parse(dump::tests::BF), boards::find("speedybeef4v3"), "copter", None, None);
        let readme = "## UARTs\n- SERIAL3 -> UART3 (CAM)\n- SERIAL4 -> UART4 (Bluetooth)\n- BATT_AMP_PERVLT 52.7\n- BATT_MONITOR 4\n";
        assert_eq!(readme_lines(&v, readme), ["SERIAL4 -> UART4 (Bluetooth)", "BATT_AMP_PERVLT 52.7"]);
    }

    #[test]
    fn a_dump_moves_to_a_rover_without_the_gains_of_an_aircraft() {
        let v = translate(&dump::parse(dump::tests::BF), boards::find("speedybeef4v3"), "rover", Some(6), None);
        // The board's ports and battery carry over; a frame, stick rates and gains of a quad do not.
        for (param, value) in [("SERIAL1_PROTOCOL", 42.), ("BATT_VOLT_MULT", 11.), ("BATT_LOW_VOLT", 21.)] {
            assert_eq!(row(&v, param)["value"].as_f64(), Some(value), "{param}");
        }
        let text = v["settings"].to_string();
        for absent in ["\"FRAME_TYPE\"", "\"ATC_RAT_RLL_P\"", "\"ACRO_RP_RATE\"", "\"MOT_SPIN_ARM\"", "\"FLTMODE_CH\"", "\"MOT_BAT_VOLT_MAX\""] {
            assert!(!text.contains(absent), "{absent} in {text}");
        }
        assert!(text.contains("ATC_STR_RAT_*"), "{text}");
    }

    fn entry_in(v: &Value, kind: &str, p: &str) -> Value {
        v["settings"][kind].as_array().unwrap().iter().find(|g| g["set"].get(p).is_some()).unwrap().clone()
    }

    #[test]
    fn what_the_user_changed_is_marked() {
        let mut d = dump::parse(dump::tests::BF);
        d.changed = Some(dump::changed("# diff all\nset small_angle = 180\nprofile 0\nset p_roll = 60\nprofile 1\nset d_roll = 50\nprofile 0\n"));
        d.settings.insert("p_roll".into(), "60".into());
        let v = translate(&d, None, "copter", None, None);
        let entry = |p: &str| v["settings"]["starting_point"].as_array().unwrap().iter().find(|g| g["set"].get(p).is_some()).unwrap().clone();
        assert_eq!(entry("ATC_RAT_RLL_P")["changed"], json!(true));
        // Never touched there: ArduPilot's default stays, and the frame, which is hardware, still goes over.
        assert_eq!(v["left_at_default"]["MOT_SPIN_ARM"].as_f64(), Some(0.055));
        assert!(v["left_at_default"].get("ACRO_RP_RATE").is_some() && !v["settings"].to_string().contains("ACRO_RP_RATE"));
        assert_eq!(entry_in(&v, "direct", "FRAME_CLASS")["set"]["FRAME_CLASS"], json!(1));
        // Another profile's change is not the one in use, and the pitch gain was left alone.
        assert!(entry("ATC_RAT_RLL_D")["changed"] == json!(false) && entry("ATC_RAT_PIT_P")["changed"] == json!(false));
        assert!(v["changed_elsewhere"][0].as_str().unwrap().starts_with("small_angle"));
    }

    #[test]
    fn the_gains_keep_the_margin_they_had() {
        let of = |prop| {
            let v = translate(&dump::parse(dump::tests::BF), None, "copter", None, prop);
            let n = |p: &str| row(&v, p)["value"].as_f64().unwrap();
            println!("{prop:?}: P {} I {} D {} gyro {} fltd {}", n("ATC_RAT_RLL_P"), n("ATC_RAT_RLL_I"), n("ATC_RAT_RLL_D"), n("INS_GYRO_FILTER"), n("ATC_RAT_RLL_FLTD"));
            (n("ATC_RAT_RLL_P"), n("ATC_RAT_RLL_D"), n("INS_GYRO_FILTER"))
        };
        let (five, none, seven) = (of(Some(5.)), of(None), of(Some(7.)));
        // ArduPilot's own files for tuned 5 in frames (QAV250, KOSPI1) hold 0.037 to 0.074 and up to 0.0019.
        assert!((0.037..=0.074).contains(&five.0) && five.1 < 0.0019 && five.2 == 80.);
        assert!(none.0 < seven.0 && seven.0 < five.0 && none.2 == 40.);
    }

    #[test]
    fn without_cells_the_battery_limits_stay_open() {
        let d = dump::parse(dump::tests::BF);
        let v = translate(&d, None, "copter", None, None);
        assert!(row(&v, "BATT_LOW_VOLT")["value"].is_null());
        assert_eq!(row(&v, "SERIALx_PROTOCOL of UART2")["value"].as_f64(), Some(23.));
    }

    #[test]
    fn rate_curves_match_betaflight() {
        // Betaflight defaults of 4.2: rc_rate 1.0, super 0.70 gives 667 deg/s at full stick and 200 at the center.
        let (max, expo) = rate_and_expo(|x| stick_rate("BETAFLIGHT", 100., 70., 0., x), 1080.).unwrap();
        assert_eq!((max, expo), (667., 0.7));
        assert_eq!(stick_rate("ACTUAL", 7., 67., 0., 1.), Some(670.));
        assert_eq!(stick_rate("QUICK", 100., 67., 0., 1.).map(f64::round), Some(670.));
        assert_eq!(stick_rate("OTHER", 1., 1., 0., 1.), None);
        // From 0.95 up ArduPilot takes the stick as linear.
        assert_eq!(rate_and_expo(|x| stick_rate("ACTUAL", 1., 100., 0., x), 1080.).unwrap().1, 0.94);
    }

    #[test]
    fn old_d_min_is_the_resting_d() {
        let d = dump::parse("# Betaflight / STM32F405 (S405) 4.5.1 x\nset p_roll = 45\nset d_roll = 40\nset d_min_roll = 30\n");
        let v = translate(&d, None, "copter", None, None);
        assert_eq!(row(&v, "ATC_RAT_RLL_D")["value"].as_f64(), Some(0.00035));
    }

    #[test]
    fn rpm_filter_and_switches() {
        let d = dump::parse("# Betaflight / STM32F405 (S405) 4.5.1 x\nmixer QUADX\naux 0 0 0 1700 2100 0 0\naux 1 35 2 1700 2100 0 0\nset dshot_bidir = ON\nset rpm_filter_harmonics = 3\nset rpm_filter_min_hz = 100\n");
        let v = translate(&d, None, "copter", None, None);
        assert_eq!(row(&v, "INS_HNTCH_HMNCS")["value"].as_f64(), Some(7.));
        assert_eq!(row(&v, "INS_HNTCH_REF")["value"].as_f64(), Some(1.));
        assert_eq!(row(&v, "SERVO_BLH_BDMASK")["value"].as_f64(), Some(15.));
        assert_eq!(row(&v, "RC5_OPTION")["value"].as_f64(), Some(153.));
        assert_eq!(row(&v, "RC7_OPTION")["value"].as_f64(), Some(151.));
        // The arm switch sits on ArduPilot's mode channel, and there is no mode switch to take over.
        assert_eq!(row(&v, "FLTMODE_CH"), json!({ "kind": "decide", "value": null }));
        let d = dump::parse("# Betaflight / STM32F405 (S405) 4.5.1 x\nmixer QUADX\naux 0 0 0 1700 2100 0 0\naux 1 1 1 1700 2100 0 0\n");
        assert_eq!(row(&translate(&d, None, "copter", None, None), "FLTMODE_CH"), json!({ "kind": "converted", "value": 6 }));
        let d = dump::parse("# Betaflight / STM32F405 (S405) 4.5.1 x\nmixer QUADX\naux 0 0 1 1700 2100 0 0\n");
        assert!(!translate(&d, None, "copter", None, None).to_string().contains("FLTMODE_CH"));
    }

    #[test]
    fn pitch_is_reversed_on_the_channel_that_carries_it() {
        let of = |map: &str| translate(&dump::parse(&format!("# Betaflight / STM32F405 (S405) 4.5.1 x\nmixer QUADX\n{map}")), None, "copter", None, None);
        assert_eq!(row(&of("map TAER1234\n"), "RC3_REVERSED")["value"].as_f64(), Some(1.));
        assert_eq!(row(&of("map AETR1234\n"), "RC2_REVERSED")["value"].as_f64(), Some(1.));
        assert_eq!(row(&of(""), "RC2_REVERSED")["value"].as_f64(), Some(1.));
    }

    #[test]
    fn an_inav_frame_comes_from_its_motor_rows() {
        let head = "# INAV/SPEEDYBEEF405V3 8.0.0 Jan 1 2025 / 00:00:00 (abc)\nmixer_profile 1\n";
        let quad = "mmix 0 1.000 -1.000 1.000 -1.000\nmmix 1 1.000 -1.000 -1.000 1.000\nmmix 2 1.000 1.000 1.000 1.000\nmmix 3 1.000 1.000 -1.000 -1.000\n";
        let of = |rows: &str| translate(&dump::parse(&format!("{head}{rows}")), None, "copter", None, None);
        assert_eq!(row(&of(quad), "FRAME_CLASS")["value"].as_f64(), Some(1.));
        let six: String = (0..6).map(|m| format!("mmix {m} 1.000 -0.500 0.866 1.000\n")).collect();
        assert_eq!(row(&of(&six), "FRAME_CLASS"), json!({ "kind": "decide", "value": null }));
    }
}
