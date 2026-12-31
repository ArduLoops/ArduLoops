// Parameter reads, writes, and stream requests.


fn param_id(name: &str) -> mavlink::types::CharArray<16> {
    let mut id = [0u8; 16];
    let bytes = name.as_bytes();
    let n = bytes.len().min(16);
    id[..n].copy_from_slice(&bytes[..n]);
    id.into()
}

fn param_name(id: &[u8]) -> String {
    let end = id.iter().position(|&b| b == 0).unwrap_or(id.len());
    String::from_utf8_lossy(&id[..end]).trim().to_string()
}

fn frame_of(mavtype: MavType) -> String {
    match mavtype {
        MavType::MAV_TYPE_QUADROTOR
        | MavType::MAV_TYPE_COAXIAL
        | MavType::MAV_TYPE_HELICOPTER
        | MavType::MAV_TYPE_HEXAROTOR
        | MavType::MAV_TYPE_OCTOROTOR
        | MavType::MAV_TYPE_TRICOPTER
        | MavType::MAV_TYPE_DECAROTOR
        | MavType::MAV_TYPE_DODECAROTOR => "copter".into(),
        MavType::MAV_TYPE_FIXED_WING
        | MavType::MAV_TYPE_FLAPPING_WING
        | MavType::MAV_TYPE_VTOL_TILTROTOR
        | MavType::MAV_TYPE_VTOL_TAILSITTER_DUOROTOR
        | MavType::MAV_TYPE_VTOL_TAILSITTER_QUADROTOR
        | MavType::MAV_TYPE_VTOL_FIXEDROTOR
        | MavType::MAV_TYPE_VTOL_TAILSITTER
        | MavType::MAV_TYPE_VTOL_TILTWING
        | MavType::MAV_TYPE_VTOL_RESERVED5 => "plane".into(),
        // ArduRover sends the boat type for FRAME_CLASS 2, and the ground type for the rest.
        MavType::MAV_TYPE_GROUND_ROVER | MavType::MAV_TYPE_SURFACE_BOAT => "rover".into(),
        _ => String::new(),
    }
}

/// ArduCopter's mode names by number, as in ArduCopter/mode.h.
pub(crate) fn copter_mode(custom: u32) -> String {
    match custom {
        0 => "STABILIZE",
        1 => "ACRO",
        2 => "ALT_HOLD",
        3 => "AUTO",
        4 => "GUIDED",
        5 => "LOITER",
        6 => "RTL",
        7 => "CIRCLE",
        9 => "LAND",
        11 => "DRIFT",
        13 => "SPORT",
        14 => "FLIP",
        15 => "AUTOTUNE",
        16 => "POSHOLD",
        17 => "BRAKE",
        18 => "THROW",
        19 => "AVOID_ADSB",
        20 => "GUIDED_NOGPS",
        21 => "SMART_RTL",
        22 => "FLOWHOLD",
        23 => "FOLLOW",
        24 => "ZIGZAG",
        25 => "SYSTEMID",
        26 => "AUTOROTATE",
        27 => "AUTO_RTL",
        28 => "TURTLE",
        _ => return format!("mode{custom}"),
    }
    .into()
}

/// ArduPlane's mode names by number, as in ArduPlane/mode.h.
pub(crate) fn plane_mode(custom: u32) -> String {
    match custom {
        0 => "MANUAL",
        1 => "CIRCLE",
        2 => "STABILIZE",
        3 => "TRAINING",
        4 => "ACRO",
        5 => "FBWA",
        6 => "FBWB",
        7 => "CRUISE",
        8 => "AUTOTUNE",
        10 => "AUTO",
        11 => "RTL",
        12 => "LOITER",
        13 => "TAKEOFF",
        14 => "AVOID_ADSB",
        15 => "GUIDED",
        16 => "INIT",
        17 => "QSTABILIZE",
        18 => "QHOVER",
        19 => "QLOITER",
        20 => "QLAND",
        21 => "QRTL",
        22 => "QAUTOTUNE",
        23 => "QACRO",
        24 => "THERMAL",
        25 => "LOITER_ALT_QLAND",
        26 => "AUTOLAND",
        _ => return format!("mode{custom}"),
    }
    .into()
}

/// ArduRover's mode names by number, as in Rover/mode.h.
pub(crate) fn rover_mode(custom: u32) -> String {
    match custom {
        0 => "MANUAL",
        1 => "ACRO",
        3 => "STEERING",
        4 => "HOLD",
        5 => "LOITER",
        6 => "FOLLOW",
        7 => "SIMPLE",
        8 => "DOCK",
        9 => "CIRCLE",
        10 => "AUTO",
        11 => "RTL",
        12 => "SMART_RTL",
        15 => "GUIDED",
        16 => "INITIALISING",
        _ => return format!("mode{custom}"),
    }
    .into()
}

/// The mode name in this app's table for the vehicle type. An unknown type reads as a copter.
pub(crate) fn mode_name(frame: &str, custom: u32) -> String {
    match frame {
        "plane" => plane_mode(custom),
        "rover" => rover_mode(custom),
        _ => copter_mode(custom),
    }
}

/// The vehicle type of ArduPilot's parameter documentation for a frame: an unknown one reads as a copter.
pub(crate) fn doc_kind(frame: &str) -> &'static str {
    match frame {
        "plane" => "plane",
        "rover" => "rover",
        _ => "copter",
    }
}

/// The mode number for a name in this app's tables (ArduCopter/mode.h, ArduPlane/mode.h, Rover/mode.h), for
/// firmware that does not send AVAILABLE_MODES.
pub(crate) fn mode_custom(frame: &str, name: &str) -> Option<u32> {
    let name = match name {
        "FLY_BY_WIRE_A" => "FBWA",
        "FLY_BY_WIRE_B" => "FBWB",
        other => other,
    };
    (0..64).find(|&n| mode_name(frame, n) == name)
}

/// The name this app uses for a mode number: the table's, else the vehicle's own name in capitals
/// with underscores (a mode a Lua script adds).
pub(crate) fn mode_label(frame: &str, n: u32, reported: &str) -> String {
    let known = mode_name(frame, n);
    if !known.starts_with("mode") || reported.trim().is_empty() {
        return known;
    }
    reported.trim().to_ascii_uppercase().replace([' ', '-'], "_")
}

/// The mode number for a name: from the vehicle's own list when it sent one, else from the tables.
pub(crate) fn mode_number(sample: &Sample, name: &str) -> Option<u32> {
    if let Some(row) = sample.modes.iter().find(|row| row.name == name) {
        return Some(row.n);
    }
    if !sample.modes.is_empty() && name.starts_with("MODE") {
        return name[4..].parse().ok().filter(|n| sample.modes.iter().any(|row| row.n == *n));
    }
    mode_custom(&sample.frame, name)
}

fn pwm(value: f64, default: i32) -> i32 {
    let n = if value.is_finite() {
        value.round() as i32
    } else {
        default
    };
    n.clamp(1000, 2000)
}

fn quat_roll_deg(q: &[f32]) -> Option<f64> {
    let (w, x, y, z) = (*q.get(0)?, *q.get(1)?, *q.get(2)?, *q.get(3)?);
    let sinr = 2.0 * (w * x + y * z);
    let cosr = 1.0 - 2.0 * (x * x + y * y);
    Some(sinr.atan2(cosr).to_degrees() as f64)
}

fn quat_pitch_deg(q: &[f32]) -> Option<f64> {
    let (w, x, y, z) = (*q.get(0)?, *q.get(1)?, *q.get(2)?, *q.get(3)?);
    let sinp = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
    Some((sinp as f64).asin().to_degrees())
}

fn quat_yaw_deg(q: &[f32]) -> Option<f64> {
    let (w, x, y, z) = (*q.get(0)?, *q.get(1)?, *q.get(2)?, *q.get(3)?);
    let siny = 2.0 * (w * z + x * y);
    let cosy = 1.0 - 2.0 * (y * y + z * z);
    Some(siny.atan2(cosy).to_degrees() as f64)
}

fn header() -> MavHeader {
    MavHeader {
        system_id: 255,
        component_id: 190,
        sequence: 0,
    }
}

fn send_msg(conn: &dyn MavConnection<MavMessage>, msg: &MavMessage) {
    let _ = conn.send(&header(), msg);
}

fn command_long(
    conn: &dyn MavConnection<MavMessage>,
    sys: u8,
    comp: u8,
    command: MavCmd,
    p1: f32,
    p2: f32,
) {
    // param1 2 is "erase all parameters". Log erase is a different message
    // and must never be turned into this command.
    if command == MavCmd::MAV_CMD_PREFLIGHT_STORAGE && (p1.round() as i32) == 2 {
        return;
    }
    send_msg(
        conn,
        &MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
            param1: p1,
            param2: p2,
            param3: 0.0,
            param4: 0.0,
            param5: 0.0,
            param6: 0.0,
            param7: 0.0,
            command,
            target_system: sys,
            target_component: comp,
            confirmation: 0,
        }),
    );
}

fn pump_rx(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState) {
    // Cap: SITL never idles (ATTITUDE ~50 Hz). An unbounded recv loop
    // would stall Init at 0/N after the first PARAM_SET.
    for _ in 0..8 {
        match conn.recv() {
            Ok((hdr, msg)) => handle_msg(st, &hdr, msg),
            Err(mavlink::error::MessageReadError::Io(err))
                if crate::udp::no_data_yet(&err) =>
            {
                break;
            }
            Err(_) => break,
        }
    }
}

fn request_param_read(conn: &dyn MavConnection<MavMessage>, st: &LinkState, name: &str) {
    send_msg(
        conn,
        &MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
            param_index: -1,
            target_system: st.target_system,
            target_component: st.target_component,
            param_id: param_id(name),
        }),
    );
}

fn request_param_index(conn: &dyn MavConnection<MavMessage>, st: &LinkState, index: u16) {
    send_msg(
        conn,
        &MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
            param_index: index as i16,
            target_system: st.target_system,
            target_component: st.target_component,
            param_id: [0u8; 16].into(),
        }),
    );
}

fn param_close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.51
}

fn f32_same(a: f64, b: f64) -> bool {
    let x = a as f32;
    let y = b as f32;
    if x == y {
        return true;
    }
    let scale = 1.0 + x.abs().max(y.abs());
    (x - y).abs() <= 1e-4 * scale
}

#[derive(Clone, Serialize)]
pub struct RestoreReport {
    pub wrote: u32,
    pub unchanged: u32,
    pub missing: u32,
    /// Names of a driver this file turns on: the firmware has them only after the next boot.
    pub after_reboot: u32,
    pub failed: u32,
    pub refused: u32,
}

fn param_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    name.len() <= 16 && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Mission Planner `.param` text: `NAME,value`, optional `#` comments.
pub fn parse_param_file(text: &str) -> Result<Vec<(String, f64)>, String> {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(cut) = line.find(|c: char| c == ',' || c == ' ' || c == '\t') else {
            return Err("This file is not a parameter backup".into());
        };
        let name = line[..cut].trim();
        if !param_name_ok(name) {
            return Err("This file is not a parameter backup".into());
        }
        let mut rest = line[cut + 1..].trim();
        if let Some(hash) = rest.find(" #") {
            rest = rest[..hash].trim();
        }
        let token = rest
            .split(|c: char| c == ',' || c == ' ' || c == '\t')
            .next()
            .unwrap_or("");
        let value: f64 = match token.parse::<f64>() {
            Ok(value) if value.is_finite() => value,
            _ => return Err(format!("Line {} has no number", line_no + 1)),
        };
        if let Some(&at) = index.get(name) {
            out[at].1 = value;
        } else {
            index.insert(name.to_string(), out.len());
            out.push((name.to_string(), value));
        }
    }
    if out.is_empty() {
        return Err("No parameters in this file".into());
    }
    if out.len() > 8000 {
        return Err("Too many parameters".into());
    }
    Ok(out)
}

fn write_param_confirmed(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    name: &str,
    value: f64,
) -> bool {
    let previous = st.sample.params.get(name).copied();
    if !send_param_set(conn, st.target_system, st.target_component, name, value) {
        return false;
    }
    st.sample.params.remove(name);
    let until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < until {
        match conn.recv() {
            Ok((hdr, msg)) => {
                handle_msg(st, &hdr, msg);
                if st.sample.params.get(name).is_some_and(|got| f32_same(*got, value)) {
                    return true;
                }
            }
            Err(mavlink::error::MessageReadError::Io(err))
                if crate::udp::no_data_yet(&err) => {}
            Err(_) => break,
        }
    }
    if !st.sample.params.contains_key(name) {
        if let Some(previous) = previous {
            st.sample.params.insert(name.to_string(), previous);
        }
    }
    false
}

/// Every parameter the vehicle announced has been read on this link.
fn params_whole(st: &LinkState) -> bool {
    st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize
}

/// How many names are asked for at once: ArduPilot queues 20 such requests.
const UNLISTED_BATCH: usize = 16;

/// Asks by name for parameters the vehicle did not list. It leaves a group that is off out of its list, but reads and
/// writes it by name, so those answers join the set and a restore does not pass them over. A name with no answer is not
/// in this firmware.
fn read_unlisted(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState, names: &[&str], mut tick: impl FnMut(&mut LinkState)) {
    for batch in names.chunks(UNLISTED_BATCH) {
        for name in batch {
            request_param_read(conn, st, name);
        }
        let left = |st: &LinkState| batch.iter().filter(|name| !st.sample.params.contains_key(**name)).count();
        let (mut waiting, mut heard) = (left(st), Instant::now());
        while waiting > 0 && heard.elapsed() < Duration::from_millis(800) {
            match conn.recv() {
                Ok((hdr, msg)) => handle_msg(st, &hdr, msg),
                Err(mavlink::error::MessageReadError::Io(err)) if crate::udp::no_data_yet(&err) => {}
                Err(_) => return,
            }
            let now = left(st);
            if now < waiting {
                (waiting, heard) = (now, Instant::now());
            }
        }
        tick(st);
    }
}

/// The name belongs to a driver that `wanted` turns on (`BATT2_VOLT_PIN` with `BATT2_MONITOR` 4): the firmware picks
/// drivers at boot, so the name comes after the next one. The table is the one in the app: `research::switches_of` can
/// build its own from the source on disk, which takes seconds, and the link has to read its heartbeats meanwhile.
fn comes_with_driver(frame: &str, name: &str, wanted: &HashMap<&str, f64>) -> bool {
    crate::param_groups::shipped(doc_kind(frame))
        .and_then(|groups| groups.of(name).pop())
        .is_some_and(|switch| switch.driver && wanted.get(switch.name.as_str()).is_some_and(|value| *value != 0.0))
}

fn restore_params(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    values: &[(String, f64)],
    mut tick: impl FnMut(&mut LinkState),
) -> Result<RestoreReport, String> {
    if !st.sample.ok || st.sample.armed || wall_time() - st.sample.heartbeat_at > 3.0 {
        return Err("Restore requires a fresh disarmed connection".into());
    }
    if !params_whole(st) {
        return Err("Parameter list is incomplete".into());
    }
    let mut report = RestoreReport {
        wrote: 0,
        unchanged: 0,
        missing: 0,
        after_reboot: 0,
        failed: 0,
        refused: 0,
    };
    let unlisted: Vec<&str> = values.iter().map(|(name, _)| name.as_str()).filter(|name| !st.sample.params.contains_key(*name)).collect();
    read_unlisted(conn, st, &unlisted, &mut tick);
    let wanted: HashMap<&str, f64> = values.iter().map(|(name, value)| (name.as_str(), *value)).collect();
    let mut touched = 0u32;
    for (name, value) in values {
        if !st.sample.ok || wall_time() - st.sample.heartbeat_at > 3.0 {
            tick(st);
            return Err("Connection lost during restore. Some parameters may already be written.".into());
        }
        if st.sample.armed {
            tick(st);
            return Err("Restore stopped because the vehicle armed. Some parameters may already be written.".into());
        }
        if storage_wipe_reason(name, *value).is_some() {
            report.refused += 1;
            continue;
        }
        match st.sample.params.get(name).copied() {
            None if comes_with_driver(&st.sample.frame, name, &wanted) => report.after_reboot += 1,
            None => report.missing += 1,
            Some(current) if f32_same(current, *value) => report.unchanged += 1,
            Some(_) => {
                if write_param_confirmed(conn, st, name, *value) {
                    report.wrote += 1;
                } else {
                    report.failed += 1;
                }
                touched += 1;
                if touched % 16 == 0 {
                    tick(st);
                }
            }
        }
    }
    tick(st);
    Ok(report)
}

/// Wait for a PARAM_VALUE from the vehicle. Does not trust the optimistic cache.
fn wait_param(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    name: &str,
    expect: f64,
    timeout: Duration,
) -> bool {
    st.sample.params.remove(name);
    request_param_read(conn, st, name);
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        match conn.recv() {
            Ok((hdr, msg)) => {
                handle_msg(st, &hdr, msg);
                if let Some(&v) = st.sample.params.get(name) {
                    if param_close(v, expect) {
                        return true;
                    }
                }
            }
            Err(mavlink::error::MessageReadError::Io(err))
                if crate::udp::no_data_yet(&err) => {}
            Err(_) => return false,
        }
    }
    false
}

/// A write that would wipe parameter storage or the whole internal flash.
/// `FORMAT_VERSION` 0 is the documented full parameter reset on the next boot.
/// `BRD_OPTIONS` bit 16 (value 16) erases the internal flash, firmware included.
pub fn storage_wipe_reason(name: &str, value: f64) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("FORMAT_VERSION") {
        return Some("Refused. Writing FORMAT_VERSION clears every parameter on the next boot.");
    }
    if name.eq_ignore_ascii_case("BRD_OPTIONS") {
        let bits = value as i64;
        if bits & 16 != 0 {
            return Some("Refused. This BRD_OPTIONS value erases the internal flash, including parameters and firmware.");
        }
    }
    None
}

fn send_param_set(conn: &dyn MavConnection<MavMessage>, sys: u8, comp: u8, name: &str, value: f64) -> bool {
    if storage_wipe_reason(name, value).is_some() {
        return false;
    }
    send_msg(
        conn,
        &MavMessage::PARAM_SET(PARAM_SET_DATA {
            param_value: value as f32,
            target_system: sys,
            target_component: comp,
            param_id: param_id(name),
            param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
        }),
    );
    true
}

fn set_param_now(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState, name: &str, value: f64) {
    set_param(conn, st, name, value);
    pump_rx(conn, st);
}

fn set_param_wait(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    name: &str,
    value: f64,
) -> bool {
    for comp in [st.target_component, 1, 0] {
        send_param_set(conn, st.target_system, comp, name, value);
    }
    wait_param(conn, st, name, value, Duration::from_millis(1500))
}

fn set_param(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState, name: &str, value: f64) {
    if !send_param_set(conn, st.target_system, st.target_component, name, value) {
        if let Some(reason) = storage_wipe_reason(name, value) {
            st.sample.add_text(format!("WARNING {reason}"));
        }
        return;
    }
    st.sample.params.insert(name.to_string(), value);
}

fn set_rate_pid(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    p: f64,
    i: f64,
    d: f64,
    ang: Option<f64>,
) {
    for axis in ["RLL", "PIT"] {
        set_param(conn, st, &format!("ATC_RAT_{axis}_P"), p);
        set_param(conn, st, &format!("ATC_RAT_{axis}_I"), i);
        set_param(conn, st, &format!("ATC_RAT_{axis}_D"), d);
        if let Some(a) = ang {
            set_param(conn, st, &format!("ATC_ANG_{axis}_P"), a);
        }
    }
    st.sample.gain_p = Some(p);
    st.sample.gain_i = Some(i);
    st.sample.gain_d = Some(d);
}

fn set_input_shape(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    tc: f64,
    acc: f64,
    rmax: f64,
) {
    set_param(conn, st, "ATC_INPUT_TC", tc);
    set_param(conn, st, "ATC_ACC_R_MAX", acc);
    set_param(conn, st, "ATC_ACC_P_MAX", acc);
    set_param(conn, st, "ATC_RATE_R_MAX", rmax);
    set_param(conn, st, "ATC_RATE_P_MAX", rmax);
    st.sample.input_tc = Some(tc);
    st.sample.acc_max = Some(acc);
    st.sample.rate_max = Some(rmax);
}

const STREAM_INTERVALS: &[(f32, f32)] = &[
    (MSG_PID_TUNING, 20_000.0),
    (MSG_ATTITUDE_TARGET, 20_000.0),
    (MSG_NAV_CONTROLLER_OUTPUT, 50_000.0),
    (MSG_RC_CHANNELS, 40_000.0),
    // Live output PWM for the Setup output tables (SERVO_OUTPUT_RAW.servoN_raw).
    (MSG_SERVO_OUTPUT_RAW, 100_000.0),
    (MSG_GPS_RAW_INT, 200_000.0),
    (MSG_GLOBAL_POSITION_INT, 100_000.0),
    (MSG_MISSION_CURRENT, 500_000.0),
    (MSG_VFR_HUD, 100_000.0),
    (MSG_SIM_STATE, 200_000.0),
    (MSG_SIMSTATE, 200_000.0),
    (MSG_HOME_POSITION, 1_000_000.0),
    (MSG_SCALED_IMU, 200_000.0),
    (MSG_SCALED_IMU2, 200_000.0),
    (MSG_SCALED_IMU3, 200_000.0),
    (MSG_MAG_CAL_PROGRESS, 250_000.0),
    (MSG_MAG_CAL_REPORT, 500_000.0),
    (MSG_EKF_STATUS_REPORT, 500_000.0),
    (MSG_SYS_STATUS, 1_000_000.0),
    (MSG_BATTERY_STATUS, 1_000_000.0),
    // Free heap for the board memory card; 1 s shares the bucket SYS_STATUS already uses.
    (MSG_MEMINFO, 1_000_000.0),
];

/// While a log downloads. ArduPilot sends LOG_DATA only into the room telemetry leaves; on a
/// 115200 radio the live streams take all of it and the log came at ~1.7 KB/s. -1 stops a
/// message; the rest keep the header and the battery alive (the ATTITUDE watchdog is off
/// during a download).
const LOG_QUIET_INTERVALS: &[(f32, f32)] = &[
    (MSG_ATTITUDE, 1_000_000.0),
    (MSG_PID_TUNING, -1.0),
    (MSG_ATTITUDE_TARGET, -1.0),
    (MSG_NAV_CONTROLLER_OUTPUT, -1.0),
    (MSG_RC_CHANNELS, 1_000_000.0),
    (MSG_SERVO_OUTPUT_RAW, -1.0),
    (MSG_GPS_RAW_INT, 1_000_000.0),
    (MSG_GLOBAL_POSITION_INT, 1_000_000.0),
    (MSG_VFR_HUD, 1_000_000.0),
    (MSG_MISSION_CURRENT, -1.0),
    (MSG_EKF_STATUS_REPORT, 1_000_000.0),
    (MSG_SYS_STATUS, 1_000_000.0),
    (MSG_BATTERY_STATUS, 1_000_000.0),
    (MSG_SIM_STATE, -1.0),
    (MSG_SIMSTATE, -1.0),
    (MSG_SCALED_IMU, -1.0),
    (MSG_SCALED_IMU2, -1.0),
    (MSG_SCALED_IMU3, -1.0),
    (MSG_AHRS2, -1.0),
];

/// The quiet rates as (message, interval) commands. Only intervals the live set also uses
/// (1 s) or "off": ArduPilot has 10 interval buckets per link, and a new interval would take
/// one that the live rates need back.
fn quiet_interval_cmds() -> Vec<(f32, f32)> {
    LOG_QUIET_INTERVALS.to_vec()
}

/// The live rates again, ATTITUDE first; 0 gives AHRS2 back to its SR group rate.
fn restore_interval_cmds() -> Vec<(f32, f32)> {
    let mut cmds = vec![(MSG_ATTITUDE, 20_000.0)];
    cmds.extend_from_slice(STREAM_INTERVALS);
    cmds.push((MSG_AHRS2, 0.0));
    cmds
}

/// After the board booted again on an open link: the live set, then the diagnostics intervals.
/// Interval commands only; no parameter writes.
fn reboot_interval_cmds() -> Vec<(f32, f32)> {
    let mut cmds = restore_interval_cmds();
    cmds.extend_from_slice(DIAG_INTERVALS);
    cmds
}

/// The interval the board accepts for this one. ArduPilot refuses a message asked for more often than 0.8 of its main
/// loop rate (GCS_MAVLINK::cap_message_interval): on a rover, 50 loops a second by default, ATTITUDE at 50 Hz is
/// refused and keeps the rate it had, which after a log download is the quiet one. 0, "the rate of its group", is
/// refused the same way: the group is EXTRA1, which this app runs at 50 Hz.
fn board_interval(st: &LinkState, us: f32) -> f32 {
    if us < 0.0 {
        return us;
    }
    let known = st.sample.params.get("SCHED_LOOP_RATE").copied().filter(|hz| *hz >= 50.0);
    match known.or((st.sample.frame == "rover").then_some(50.0)) {
        Some(hz) => {
            let least = (1_250.0 / hz).ceil() as f32 * 1_000.0;
            if us == 0.0 && least <= 20_000.0 { 0.0 } else { us.max(least) }
        }
        None => us,
    }
}

fn set_interval(conn: &dyn MavConnection<MavMessage>, st: &LinkState, mid: f32, us: f32) {
    command_long(conn, st.target_system, st.target_component, MavCmd::MAV_CMD_SET_MESSAGE_INTERVAL, mid, board_interval(st, us));
}

/// Interval commands one at a time. Two full sets back to back (a log that fails at once)
/// were ~1.8 KB in a few ms; the board's serial receive buffer dropped part of them and the
/// rates stayed wherever the lost commands left them.
#[derive(Default)]
struct IntervalQueue {
    cmds: std::collections::VecDeque<(f32, f32)>,
    sent_at: Option<Instant>,
}

const INTERVAL_GAP: Duration = Duration::from_millis(20);

impl IntervalQueue {
    /// A new set replaces what is still waiting: only the latest rates count.
    fn replace(&mut self, cmds: Vec<(f32, f32)>) {
        self.cmds = cmds.into();
    }

    /// One more command at the end, unless the same message already waits.
    fn push(&mut self, cmd: (f32, f32)) {
        if !self.cmds.iter().any(|(mid, _)| *mid == cmd.0) {
            self.cmds.push_back(cmd);
        }
    }

    fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    fn drive(&mut self, conn: &dyn MavConnection<MavMessage>, st: &LinkState, now: Instant) {
        if self.sent_at.is_some_and(|at| now.duration_since(at) < INTERVAL_GAP) {
            return;
        }
        let Some((mid, us)) = self.cmds.pop_front() else {
            return;
        };
        set_interval(conn, st, mid, us);
        self.sent_at = Some(now);
    }
}

/// Messages every ArduPilot board sends once asked, whatever its hardware, and that the UI reads.
/// The rest of the live set may rightly never come (SIM_STATE on a real board, MAG_CAL outside a
/// calibration, a second IMU, HOME before a fix), so it is not watched.
const WATCHED_STREAMS: &[f32] = &[MSG_RC_CHANNELS, MSG_SERVO_OUTPUT_RAW, MSG_VFR_HUD, MSG_GLOBAL_POSITION_INT, MSG_SYS_STATUS];

/// Silence after a set was queued that is not counted: the board needs time to start the streams.
const WATCH_GRACE: Duration = Duration::from_secs(5);
/// A watched message is silent after max(3 intervals, this).
const WATCH_MIN_SILENCE: Duration = Duration::from_secs(3);
/// Gaps before the 2nd, 3rd... repeat of one message. After the last, that message is left alone
/// until it arrives again or a new set is queued: a board that refuses it (no free interval slot)
/// costs at most 5 commands.
const WATCH_BACKOFF: [Duration; 4] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(60),
];

/// Asks again for a watched message that stopped or never started: a SET_MESSAGE_INTERVAL lost on
/// the link, or refused by the board. One command per message, with growing gaps and a cap.
#[derive(Default)]
struct StreamWatch {
    /// When the live set was last queued; `None` while the streams are quieted on purpose.
    since: Option<Instant>,
    last_seen: HashMap<u32, Instant>,
    /// Repeats sent for a message since it was last seen, and when the last one went out.
    tries: HashMap<u32, (usize, Instant)>,
}

impl StreamWatch {
    fn watched(id: u32) -> bool {
        WATCHED_STREAMS.iter().any(|mid| *mid as u32 == id)
    }

    fn seen(&mut self, id: u32, now: Instant) {
        if Self::watched(id) {
            self.last_seen.insert(id, now);
            self.tries.remove(&id);
        }
    }

    /// A full live set was just queued or sent: silence counts from now, repeats start over.
    fn start(&mut self, now: Instant) {
        self.since = Some(now);
        self.tries.clear();
    }

    /// The streams are quieted on purpose (a log download): watch nothing.
    fn pause(&mut self) {
        self.since = None;
    }

    /// Interval commands for the watched messages that are silent and due a repeat.
    fn due(&mut self, now: Instant) -> Vec<(f32, f32)> {
        let Some(since) = self.since else { return Vec::new() };
        if now.duration_since(since) < WATCH_GRACE {
            return Vec::new();
        }
        let mut cmds = Vec::new();
        for &mid in WATCHED_STREAMS {
            let id = mid as u32;
            let Some(&(_, us)) = STREAM_INTERVALS.iter().find(|(m, _)| *m == mid) else { continue };
            let limit = Duration::from_micros((us as u64).saturating_mul(3)).max(WATCH_MIN_SILENCE);
            let quiet_from = self.last_seen.get(&id).map_or(since, |t| (*t).max(since));
            if now.duration_since(quiet_from) < limit {
                continue;
            }
            let ask = match self.tries.get(&id) {
                None => true,
                Some(&(n, at)) => n <= WATCH_BACKOFF.len() && now.duration_since(at) >= WATCH_BACKOFF[n - 1],
            };
            if ask {
                let n = self.tries.get(&id).map_or(0, |t| t.0) + 1;
                log::info!("streams: message {id} silent, asking again ({n})");
                self.tries.insert(id, (n, now));
                cmds.push((mid, us));
            }
        }
        cmds
    }
}

/// ATTITUDE only. A full stream/param dump on first HEARTBEAT starves the TCP
/// session; Cygwin SITL then exits when this client reconnects.
fn request_attitude_stream(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    let sys = st.target_system;
    let comp = st.target_component;
    send_msg(
        conn,
        &MavMessage::REQUEST_DATA_STREAM(REQUEST_DATA_STREAM_DATA {
            target_system: sys,
            target_component: comp,
            req_stream_id: mavlink::dialects::ardupilotmega::MavDataStream::MAV_DATA_STREAM_EXTRA1,
            req_message_rate: 50,
            start_stop: 1,
        }),
    );
    set_interval(conn, st, MSG_ATTITUDE, 20_000.0);
}

fn request_streams(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    for &(mid, us) in STREAM_INTERVALS {
        set_interval(conn, st, mid, us);
    }
}

/// SR_* PARAM_SET after ATTITUDE is flowing — writing them on HEARTBEAT
/// competes with the interval that keeps the TCP session up.
fn apply_stream_rates(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    let sys = st.target_system;
    for (name, val) in [
        ("SR0_EXTRA1", 50.0),
        ("SR1_EXTRA1", 50.0),
        ("SR2_EXTRA1", 50.0),
        ("SR0_EXTRA2", 20.0),
        ("SR1_EXTRA2", 20.0),
        ("SR2_EXTRA2", 20.0),
        ("GCS_PID_MASK", 7.0),
    ] {
        send_msg(
            conn,
            &MavMessage::PARAM_SET(PARAM_SET_DATA {
                param_value: val,
                target_system: sys,
                target_component: st.target_component,
                param_id: param_id(name),
                param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
            }),
        );
    }
}

/// Diagnostics intervals: SYS_STATUS, OPTICAL_FLOW, OPTICAL_FLOW_RAD, DISTANCE_SENSOR,
/// RANGEFINDER (the voltage reading), EKF_STATUS_REPORT.
const DIAG_INTERVALS: &[(f32, f32)] = &[
    (1.0, 1_000_000.0),
    (100.0, 100_000.0),
    (106.0, 100_000.0),
    (132.0, 200_000.0),
    (173.0, 200_000.0),
    (193.0, 500_000.0),
];

fn request_diagnostics(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    // Read-only requests; do not change persistent sensor/stream parameters.
    for &(id, interval) in DIAG_INTERVALS {
        command_long(
            conn,
            st.target_system,
            st.target_component,
            MavCmd::MAV_CMD_SET_MESSAGE_INTERVAL,
            id,
            interval,
        );
        command_long(
            conn,
            st.target_system,
            st.target_component,
            MavCmd::MAV_CMD_REQUEST_MESSAGE,
            id,
            0.0,
        );
    }
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_REQUEST_MESSAGE,
        148.0,
        0.0,
    );
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_REQUEST_MESSAGE,
        253.0,
        0.0,
    );
}

/// AVAILABLE_MODES (435) for one mode index (from 1). ArduPilot answers a single index at once; index 0
/// ("all") goes out one mode per PARAMS stream slot, and this app runs that stream at 0.
fn request_available_mode(conn: &dyn MavConnection<MavMessage>, st: &LinkState, index: u8) {
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_REQUEST_MESSAGE,
        435.0,
        index as f32,
    );
}

/// Asks for index 1 before the app takes it that the firmware has no AVAILABLE_MODES.
const MODES_FIRST_TRIES: u16 = 5;

/// The next mode index to ask for: none while the list is whole, index 1 until the count is known.
fn next_mode_index(st: &LinkState) -> Option<u8> {
    if st.modes_total == 0 {
        return Some(1);
    }
    let total = st.modes_total.min(u8::MAX as usize) as u8;
    (1..=total)
        .map(|k| ((st.modes_cursor as usize + k as usize - 1) % total as usize) as u8 + 1)
        .find(|&k| st.modes_stale.contains(&k) || !st.sample.modes.iter().any(|row| row.at == k))
}

/// Ask for the whole mode list again. The rows stay until their answers come, so the menu does not blink.
fn refresh_modes(st: &mut LinkState) {
    if st.modes_total == 0 {
        // No list yet: two more tries. Firmware before 4.6 does not answer.
        st.modes_asks = st.modes_asks.min(MODES_FIRST_TRIES - 2);
        return;
    }
    st.modes_stale = st.sample.modes.iter().map(|row| row.at).collect();
    st.modes_asks = 0;
}

/// AUTOPILOT_VERSION names the board (board id, uid, firmware); the header and the controller library need it.
fn request_autopilot_version(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_REQUEST_MESSAGE,
        148.0,
        0.0,
    );
}

/// MAV_CMD_DO_SEND_BANNER: ArduPilot sends its boot lines again (firmware, board name and UID).
fn request_banner(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    command_long(conn, st.target_system, st.target_component, MavCmd::MAV_CMD_DO_SEND_BANNER, 0.0, 0.0);
}

fn request_param_list(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    send_msg(
        conn,
        &MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
            target_system: st.target_system,
            target_component: st.target_component,
        }),
    );
}

