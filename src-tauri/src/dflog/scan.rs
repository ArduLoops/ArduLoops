// Per-file scan for the Logs table: header, armed time, flags, and the parameter set
// used for changes against the previous log. Cached in .facts.json (scan) and
// .params/{hash}.json, both rebuilt from the file when it changes.

/// Bump when the scan's shape or rules change, so cached scans are read again.
const SCAN_VERSION: u64 = 9;

/// LogErrorSubsystem in libraries/AP_Logger/AP_Logger.h.
fn err_subsystem(code: u64) -> &'static str {
    match code {
        1 => "Main",
        2 => "Radio",
        3 => "Compass",
        5 => "Radio failsafe",
        6 => "Battery failsafe",
        7 => "GPS failsafe",
        8 => "GCS failsafe",
        9 => "Fence",
        10 => "Flight mode",
        11 => "GPS",
        12 => "Crash check",
        13 => "Flip",
        15 => "Parachute",
        16 => "EKF check",
        17 => "EKF failsafe",
        18 => "Baro",
        19 => "CPU",
        20 => "ADSB failsafe",
        21 => "Terrain",
        22 => "Navigation",
        23 => "Terrain failsafe",
        24 => "EKF primary changed",
        25 => "Thrust loss",
        26 => "Sensor failsafe",
        27 => "Leak failsafe",
        28 => "Pilot input",
        29 => "Vibration failsafe",
        30 => "Internal error",
        31 => "Dead reckoning failsafe",
        _ => "Error",
    }
}

fn err_kind(subsystem: u64) -> &'static str {
    match subsystem {
        12 => "crash",
        6 => "batt",
        5 | 7 | 8 | 9 | 17 | 20 | 23 | 26 | 27 | 29 | 31 => "fs",
        _ => "err",
    }
}

struct FlagTally {
    count: u64,
    first_s: f64,
    texts: Vec<String>,
}

/// Armed intervals: from an arming event to the next disarm, or to the end of the file.
fn armed_intervals(arm_events: &[(u64, bool)], auto_armed_us: Option<u64>, first_us: Option<u64>, last_us: Option<u64>) -> Vec<(u64, u64)> {
    let mut since: Option<u64> = None;
    let mut spans: Vec<(u64, u64)> = Vec::new();
    // The board logs arming only when it changes. With LOG_DISARMED 0 the file opens at the arming, often after that
    // record: a log whose first one is a disarm was armed from its start (log_audit reads it the same way).
    if arm_events.first().is_some_and(|(_, armed)| !armed) {
        since = first_us;
    }
    // Neither the arming nor the disarm is in the file (power lost in the air): armed since the throttle came up.
    if arm_events.is_empty() {
        since = auto_armed_us;
    }
    for (us, armed) in arm_events {
        match (*armed, since) {
            (true, None) => since = Some(*us),
            (false, Some(start)) => {
                spans.push((start, *us));
                since = None;
            }
            _ => {}
        }
    }
    if let (Some(start), Some(end)) = (since, last_us) {
        spans.push((start, end));
    }
    spans
}

/// The time the vehicle flew: armed time between the takeoffs and landings that ArduCopter's land detector or
/// ArduPlane's STAT logged, and all armed time in a log without them. None for a log that says nothing of arming.
fn flight_time(bytes: &[u8], formats: &BTreeMap<u8, Fmt>) -> Option<Vec<(u64, u64)>> {
    let (mut first_us, mut last_us): (Option<u64>, Option<u64>) = (None, None);
    let mut from_arm: Vec<(u64, bool)> = Vec::new();
    let mut from_ev: Vec<(u64, bool)> = Vec::new();
    let mut auto_armed_us: Option<u64> = None;
    let mut takeoffs: Vec<(u64, bool)> = Vec::new();
    let mut stat: Vec<(u64, bool)> = Vec::new();
    let mut incomplete = false;
    let mut copter = false;
    let mut parms: BTreeMap<String, f64> = BTreeMap::new();
    walk_only(bytes, formats, &["ARM", "ATT", "EV", "MSG", "PARM", "STAT"], |fmt, _, values| {
        let Some(us) = time_us(fmt, values) else { return };
        first_us.get_or_insert(us);
        last_us = Some(us);
        match fmt.name.as_str() {
            "ARM" => {
                if let Some(state) = field_u64(fmt, values, "ArmState") {
                    from_arm.push((us, state == 1));
                }
            }
            "EV" => match field_u64(fmt, values, "Id") {
                Some(id @ (EV_NOT_LANDED | EV_LAND_COMPLETE)) => takeoffs.push((us, id == EV_NOT_LANDED)),
                Some(id @ (10 | 11)) => from_ev.push((us, id == 10)),
                Some(15) => {
                    auto_armed_us.get_or_insert(us);
                }
                _ => {}
            },
            "MSG" => copter |= field_str(fmt, values, "Message").is_some_and(|msg| msg.starts_with("ArduCopter")),
            "PARM" => {
                if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                    parms.entry(name).or_insert(value);
                }
            }
            "STAT" => {
                if let (Some(flying), Some(armed)) = (field_u64(fmt, values, "isFlying"), field_u64(fmt, values, "Armed")) {
                    let up = flying > 0 && armed > 0;
                    if up != stat.last().is_some_and(|row| row.1) {
                        stat.push((us, up));
                    }
                }
            }
            _ => {}
        }
    }, &mut incomplete);
    let mut arm_events = if from_arm.is_empty() { from_ev } else { from_arm };
    if arm_events.is_empty() && needs_no_arming(&parms) {
        arm_events.extend(first_us.map(|us| (us, true)));
    }
    if arm_events.is_empty() && auto_armed_us.is_none() {
        return None;
    }
    if copter_stayed_down(copter, arm_events.iter().any(|(_, armed)| !armed), !takeoffs.is_empty()) {
        return Some(Vec::new());
    }
    let armed = armed_intervals(&arm_events, auto_armed_us, first_us, last_us);
    let up = if takeoffs.is_empty() { &stat } else { &takeoffs };
    Some(if up.is_empty() { armed } else { air_spans(up, &armed, first_us, last_us) })
}

/// Header, armed time, flights, flags and the parameter set of one log.
fn scan_bytes(bytes: &[u8]) -> (Value, BTreeMap<String, f64>) {
    let summary = summarize_log(bytes, &[]);
    let formats = parse_formats(bytes);
    let mut first_us: Option<u64> = None;
    let mut arm_events: Vec<(u64, bool)> = Vec::new();
    let mut has_arm = false;
    // ArduCopter's land detector: when, and true at a takeoff, false at a landing.
    let mut takeoffs: Vec<(u64, bool)> = Vec::new();
    // ArduCopter's AutoArmed event: armed with the throttle up.
    let mut auto_armed_us: Option<u64> = None;
    let mut flags: BTreeMap<&'static str, FlagTally> = BTreeMap::new();
    let mut clip_first: BTreeMap<String, f64> = BTreeMap::new();
    let mut clip_last: BTreeMap<String, f64> = BTreeMap::new();
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    let mut last_us = None;
    let mut incomplete = false;
    let rover = summary.firmware.contains("ArduRover");
    let mut mode_number: Option<u64> = None;
    let mut raise = |kind: &'static str, first_s: f64, text: String| {
        let entry = flags.entry(kind).or_insert(FlagTally { count: 0, first_s, texts: Vec::new() });
        entry.count += 1;
        if !entry.texts.contains(&text) && entry.texts.len() < 6 {
            entry.texts.push(text);
        }
    };
    // The score knows the attitude loops of ArduCopter and ArduPlane.
    let scored = |firmware: &str| firmware.is_empty() || firmware.contains("ArduCopter") || firmware.contains("ArduPlane");
    let mut meter = scored(&summary.firmware).then(FlightMeter::default);
    walk(bytes, &formats, |fmt, _, values| {
        let us = time_us(fmt, values);
        if let Some(us) = us {
            first_us.get_or_insert(us);
            last_us = Some(us);
            if let Some(meter) = meter.as_mut() {
                meter.take(fmt, values, us);
            }
        }
        let at = |us: Option<u64>| match (us, first_us) {
            (Some(us), Some(origin)) if us >= origin => ((us - origin) as f64 / 1_000_000.0 * 10.0).round() / 10.0,
            _ => 0.0,
        };
        match fmt.name.as_str() {
            "ARM" => {
                has_arm = true;
                if let (Some(us), Some(state)) = (us, field_f64(fmt, values, "ArmState")) {
                    arm_events.push((us, state.round() as i64 == 1));
                }
            }
            "EV" => {
                if let (Some(us), Some(id)) = (us, field_u64(fmt, values, "Id")) {
                    if id == EV_NOT_LANDED || id == EV_LAND_COMPLETE {
                        takeoffs.push((us, id == EV_NOT_LANDED));
                    }
                    if id == 15 {
                        auto_armed_us.get_or_insert(us);
                    }
                    if !has_arm && (id == 10 || id == 11) {
                        arm_events.push((us, id == 10));
                    }
                }
            }
            "ERR" => {
                let subsystem = field_u64(fmt, values, "Subsys").unwrap_or(0);
                let code = field_u64(fmt, values, "ECode").unwrap_or(0);
                if code == 0 {
                    return;
                }
                if rover && matches!(subsystem, 16 | 17) && rover_drives_without_position(mode_number) {
                    return;
                }
                raise(err_kind(subsystem), at(us), format!("{} ({code})", err_subsystem(subsystem)));
            }
            // Rover writes no ERR for a lost radio, a lost ground station or a low battery.
            "MSG" if rover => match field_str(fmt, values, "Message").as_deref() {
                Some("Radio Failsafe") => raise("fs", at(us), err_subsystem(5).into()),
                Some("GCS Failsafe") => raise("fs", at(us), err_subsystem(8).into()),
                _ => {}
            },
            "MODE" if rover => {
                mode_number = field_u64(fmt, values, "ModeNum").or_else(|| field_u64(fmt, values, "Mode"));
                if field_u64(fmt, values, "Rsn") == Some(4) {
                    raise("batt", at(us), err_subsystem(6).into());
                }
            }
            "VIBE" => {
                let instance = field_u64(fmt, values, "IMU").map(|n| n.to_string()).unwrap_or_default();
                for label in ["Clip", "Clip0", "Clip1", "Clip2"] {
                    if let Some(value) = field_f64(fmt, values, label) {
                        let key = format!("{instance}{label}");
                        clip_first.entry(key.clone()).or_insert(value);
                        clip_last.insert(key, value);
                    }
                }
            }
            "PARM" => {
                if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                    if value.is_finite() {
                        params.insert(name, value);
                    }
                }
            }
            _ => {}
        }
    }, &mut incomplete);

    let clip_rise: f64 = clip_last.iter().map(|(key, last)| (last - clip_first.get(key).copied().unwrap_or(*last)).max(0.0)).sum();
    if clip_rise > 0.0 {
        flags.insert("clip", FlagTally { count: 0, first_s: 0.0, texts: vec![format!("Vibration clipping rose by {}", clip_rise.round())] });
    }

    if arm_events.is_empty() && needs_no_arming(&params) {
        arm_events.extend(first_us.map(|us| (us, true)));
    }
    let armed_spans = armed_intervals(&arm_events, auto_armed_us, first_us, last_us);
    let armed_us: u64 = armed_spans.iter().map(|(start, end)| end.saturating_sub(*start)).sum();
    // A flight is an armed interval with a takeoff in it: arming and disarming on the ground is not one. The land
    // detector logs only changes, so a landing with no takeoff before it is a flight that began before the file did.
    // Other vehicles log no takeoff, and there every armed interval counts.
    let knows_takeoff = summary.firmware.contains("ArduCopter") && formats.values().any(|fmt| fmt.name == "EV");
    let landed_first = takeoffs.first().and_then(|(us, up)| (!up).then_some(*us));
    let flights = armed_spans
        .iter()
        .filter(|(start, end)| {
            let within = |us: u64| us >= *start && us <= *end;
            !knows_takeoff || landed_first.is_some_and(within) || takeoffs.iter().any(|(us, up)| *up && within(*us))
        })
        .count();
    // No arming record in a log that has the format means it never armed. With LOG_DISARMED 0 the board writes such a
    // file for 15 s after a refused arming; a longer one was open for another reason, and its arming is not known.
    let no_record = arm_events.is_empty() && auto_armed_us.is_none();
    let unexplained = no_record && params.get("LOG_DISARMED") == Some(&0.0) && summary.duration_us > 20_000_000;
    let knows_arming = !unexplained && (!no_record || formats.values().any(|fmt| fmt.name == "ARM"));

    let order = ["crash", "err", "fs", "batt", "clip"];
    let flag_rows: Vec<Value> = order
        .iter()
        .filter_map(|kind| flags.get(kind).map(|tally| json!({
            "kind": kind,
            "count": tally.count,
            "at_s": tally.first_s,
            "text": tally.texts.join(" · "),
        })))
        .collect();

    // A log without its firmware line: ATC_RAT_RLL_P is a copter's parameter (and a Sub's, which logs no takeoff).
    let meter = meter.filter(|_| !summary.firmware.is_empty() || params.contains_key("ATC_RAT_RLL_P") || is_plane(&params));

    let value = json!({
        "version": SCAN_VERSION,
        "firmware": summary.firmware,
        "frame": summary.frame,
        "start_utc": summary.start_utc,
        "duration_us": summary.duration_us,
        "armed_s": if knows_arming { json!((armed_us as f64 / 1_000_000.0).round()) } else { Value::Null },
        "flights": if knows_arming { json!(flights) } else { Value::Null },
        "flags": flag_rows,
        "params": params.len(),
        "tail_incomplete": incomplete,
        "measures": meter.map(|meter| {
            // ArduPlane has no land detector event: its STAT says when it flies.
            let up = if is_plane(&params) { &meter.flying } else { &takeoffs };
            meter.measures(&air_spans(up, &armed_spans, first_us, last_us), &params)
        }),
    });
    (value, params)
}

fn params_dir() -> PathBuf {
    logs_root().join(".params")
}

fn stored_params(hash: &str) -> Option<BTreeMap<String, f64>> {
    let raw = fs::read(params_dir().join(format!("{hash}.json"))).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// The content key of a stored log: the hash in its name, or the hash of its bytes.
/// How much of a log's start `head_hash` reads: formats, parameters and the first messages, which
/// differ between flights.
pub const HEAD_HASH_BYTES: usize = 64 * 1024;

/// SHA-256 of a log's first HEAD_HASH_BYTES (or all of a shorter log), as 16 hex digits.
pub fn head_hash(head: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(&head[..head.len().min(HEAD_HASH_BYTES)]);
    hex_prefix(&digest.finalize())
}

/// `head_hash` of a stored log, read from its first bytes.
fn file_head_hash(id: &str) -> Option<String> {
    use std::io::Read;
    let mut file = fs::File::open(resolve(id).ok()?).ok()?;
    let mut head = vec![0u8; HEAD_HASH_BYTES];
    let mut got = 0;
    while got < head.len() {
        let n = file.read(&mut head[got..]).ok()?;
        if n == 0 {
            break;
        }
        got += n;
    }
    Some(head_hash(&head[..got]))
}

fn content_hash(id: &str, fact: &Value) -> Option<String> {
    let name = id.rsplit(['/', '\\']).next().unwrap_or(id);
    let head = name.get(..16).unwrap_or("");
    let mark = name.as_bytes().get(16).copied();
    if is_hex16(head) && (mark == Some(b'_') || mark == Some(b'-')) {
        return Some(head.to_ascii_lowercase());
    }
    if let Some(hash) = fact["hash"].as_str() {
        return Some(hash.to_string());
    }
    file_hash(id)
}

/// Scans one stored log and caches the result. Returns the scan.
pub fn scan_log(id: &str) -> Value {
    let path = match resolve(id) {
        Ok(path) => path,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error.to_string() }),
    };
    let (scan, params) = scan_bytes(&bytes);
    let mut digest = Sha256::new();
    digest.update(&bytes);
    let hash = hex_prefix(&digest.finalize());
    let _ = fs::create_dir_all(params_dir());
    let _ = fs::write(params_dir().join(format!("{hash}.json")), serde_json::to_vec(&params).unwrap_or_default());
    let (_, mtime) = file_stamp(&path);
    change_facts(|facts| {
        let entry = facts.entry(id.to_string()).or_insert_with(|| json!({}));
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("bytes".into(), json!(bytes.len()));
            obj.insert("mtime".into(), json!(mtime));
            obj.insert("hash".into(), json!(hash));
            obj.insert("scan".into(), scan.clone());
        }
    });
    queue_findings(id);
    json!({ "ok": true, "id": id, "hash": hash, "scan": scan })
}

fn param_changes(before: &BTreeMap<String, f64>, after: &BTreeMap<String, f64>) -> Vec<Value> {
    after
        .iter()
        .filter(|(name, _)| !boot_written(name))
        .filter_map(|(name, value)| {
            let old = before.get(name)?;
            let same = (old - value).abs() <= 1e-6 * old.abs().max(value.abs()).max(1.0);
            (!same).then(|| json!({ "name": name, "from": old, "to": value }))
        })
        .collect()
}

/// `param_changes` without the hover throttle that the vehicle learns and saves at each disarm: it differs
/// after almost every flight, and would hide the flights with no change by the user.
fn made_changes(before: &BTreeMap<String, f64>, after: &BTreeMap<String, f64>) -> Vec<Value> {
    const LEARN_AND_SAVE: f64 = 2.0;
    let learned = |hover: &str, learn: &str| after.get(learn) == Some(&LEARN_AND_SAVE) && after.contains_key(hover);
    let copter = learned("MOT_THST_HOVER", "MOT_HOVER_LEARN");
    let quadplane = learned("Q_M_THST_HOVER", "Q_M_HOVER_LEARN");
    let mut rows = param_changes(before, after);
    rows.retain(|row| !(copter && row["name"] == "MOT_THST_HOVER" || quadplane && row["name"] == "Q_M_THST_HOVER"));
    rows
}

/// When a log was flown, as YYYYMMDDHHMMSS: its first GPS time, the time in the name the app gave it, or when it was
/// stored here. A log from the SD card keeps its own name, so only one downloaded from the vehicle has a time in it.
fn flown_at(row: &Value) -> String {
    [&row["scan"]["start_utc"], &row["flight_utc"], &row["flight_stamp"], &row["saved_at"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(|text| text.chars().filter(char::is_ascii_digit).take(14).collect::<String>())
        .find(|digits| digits.len() == 14)
        .unwrap_or_default()
}

/// The logs of one board (row indexes, oldest first) that hold a flight, each flight once, as (log, first copy).
/// A log the board kept writing to is stored again with the same start each time it is downloaded: the longest
/// copy stands for the flight, at the time of the first one.
fn flown_logs(rows: &[Value], list: &[usize]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for i in list.iter().copied().filter(|i| rows[*i]["scan"]["flights"].as_u64().unwrap_or(0) > 0) {
        let head = rows[i]["head_hash"].as_str();
        let copy = out.iter_mut().find(|(kept, _)| head.is_some() && rows[*kept]["head_hash"].as_str() == head);
        match copy {
            Some(entry) => {
                if rows[i]["bytes"].as_u64() > rows[entry.0]["bytes"].as_u64() {
                    entry.0 = i;
                }
            }
            None => out.push((i, i)),
        }
    }
    out
}

/// What differs between two logs of one board: parameters (60 at most, with the full count) and firmware.
/// None for two copies of the same log.
fn log_change(prev: &Value, cur: &Value, loaded: &mut BTreeMap<String, Option<BTreeMap<String, f64>>>) -> Option<Value> {
    let (ph, ch) = (prev["hash"].as_str()?, cur["hash"].as_str()?);
    if ph == ch {
        return None;
    }
    for hash in [ph, ch] {
        loaded.entry(hash.to_string()).or_insert_with(|| stored_params(hash));
    }
    let params = match (&loaded[ph], &loaded[ch]) {
        (Some(before), Some(after)) => made_changes(before, after),
        _ => Vec::new(),
    };
    let fw_before = firmware_version(prev["scan"]["firmware"].as_str().unwrap_or(""));
    let fw_after = firmware_version(cur["scan"]["firmware"].as_str().unwrap_or(""));
    let firmware = if !fw_before.is_empty() && !fw_after.is_empty() && fw_before != fw_after {
        json!({ "from": fw_before, "to": fw_after })
    } else {
        Value::Null
    };
    Some(json!({
        "since": prev["id"],
        "since_onboard": prev["onboard_id"],
        "count": params.len(),
        "params": params.into_iter().take(60).collect::<Vec<_>>(),
        "firmware": firmware,
    }))
}

/// Parameters the firmware writes itself at boot or in flight (ground pressure, calibration
/// temperatures, the gyro offsets of each start, counters). A change in them is not a change the user made.
fn boot_written(name: &str) -> bool {
    name.starts_with("STAT_")
        || (name.contains("GYR") && name.contains("OFFS_"))
        || name.ends_with("_GND_PRESS")
        || name.ends_with("_GND_TEMP")
        || name.contains("CALTEMP")
        || matches!(name, "GND_ABS_PRESS" | "GND_TEMP" | "SYS_NUM_RESETS")
}

/// `boot_written`, and what a board stores of its sensors: their device ids and the accelerometer calibration.
fn device_written(name: &str) -> bool {
    boot_written(name)
        || (["INS_", "COMPASS_", "BARO", "GND_"].iter().any(|group| name.starts_with(group)) && (name.ends_with("_ID") || name.ends_with("DEVID")))
        || (name.starts_with("INS_ACC") && (name.contains("OFFS_") || name.contains("SCAL_")))
}

fn firmware_version(firmware: &str) -> String {
    firmware.split_whitespace().nth(1).unwrap_or(firmware).trim_start_matches('V').to_string()
}

/// The stored logs for the Logs tab: list_logs rows plus scan, score, hash, star, note,
/// and changes against the previous log from the same board.
pub fn local_logs() -> Value {
    let listed = list_logs();
    let facts = read_facts();
    let notes = crate::db::log_notes().unwrap_or_default();
    let mut rows: Vec<Value> = listed["logs"].as_array().cloned().unwrap_or_default();
    let mut hashed = false;
    for row in rows.iter_mut() {
        let id = row["id"].as_str().unwrap_or("").to_string();
        let fact = facts.get(&id).cloned().unwrap_or(Value::Null);
        let hash = content_hash(&id, &fact);
        if hash.is_some() && fact["hash"].is_null() && !is_hex16(id.rsplit('/').next().unwrap_or("").get(..16).unwrap_or("")) {
            hashed = true;
        }
        let head = fact["head_hash"].as_str().map(str::to_string).or_else(|| {
            hashed = true;
            file_head_hash(&id)
        });
        let scan = fact.get("scan").filter(|s| s["version"].as_u64() == Some(SCAN_VERSION)).cloned().unwrap_or(Value::Null);
        let (star, note, updated) = hash.as_ref().and_then(|h| notes.get(h)).cloned().unwrap_or((false, String::new(), 0));
        let (findings, findings_pending) = findings_row(&id, hash.as_deref(), scan.is_object());
        let score = flight_score(&scan);
        if let Some(obj) = row.as_object_mut() {
            obj.insert("hash".into(), json!(hash));
            obj.insert("head_hash".into(), json!(head));
            obj.insert("vehicle".into(), json!(id.split('/').next().unwrap_or("")));
            obj.insert("scan".into(), scan);
            obj.insert("score".into(), score);
            obj.insert("star".into(), json!(star));
            obj.insert("note".into(), json!(note));
            obj.insert("note_at".into(), json!(updated));
            obj.insert("findings".into(), findings);
            obj.insert("findings_pending".into(), json!(findings_pending));
        }
    }
    if hashed {
        // Remember hashes worked out from file bytes, so the next list does not read the files again.
        change_facts(|fresh| {
            for row in &rows {
                if let (Some(id), Some(hash)) = (row["id"].as_str(), row["hash"].as_str()) {
                    if let Some(obj) = fresh.get_mut(id).and_then(Value::as_object_mut) {
                        obj.entry("hash").or_insert(json!(hash));
                    }
                }
                if let (Some(id), Some(head)) = (row["id"].as_str(), row["head_hash"].as_str()) {
                    if let Some(obj) = fresh.get_mut(id).and_then(Value::as_object_mut) {
                        obj.entry("head_hash").or_insert(json!(head));
                    }
                }
            }
        });
    }

    // Changes: each scanned log against the scanned log before it from the same board.
    let mut by_vehicle: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        if row["scan"].is_object() {
            by_vehicle.entry(row["vehicle"].as_str().unwrap_or("").to_string()).or_default().push(i);
        }
    }
    // A log's parameters are read from disk once, however many pairs it is in.
    let mut loaded: BTreeMap<String, Option<BTreeMap<String, f64>>> = BTreeMap::new();
    let mut changes: Vec<(usize, &str, Value)> = Vec::new();
    let mut flights: Vec<(usize, Value)> = Vec::new();
    for (vehicle, mut list) in by_vehicle {
        list.sort_by_key(|i| (flown_at(&rows[*i]), rows[*i]["saved_at"].as_str().unwrap_or("").to_string()));
        let flown = flown_logs(&rows, &list);
        flights.extend(flown.iter().enumerate().map(|(n, (i, first))| (*i, json!({ "n": n + 1, "stamp": rows[*first]["flight_stamp"], "saved_at": rows[*first]["saved_at"] }))));
        // Imported logs can be of different boards.
        if vehicle == "imported" {
            continue;
        }
        for pair in list.windows(2) {
            if let Some(change) = log_change(&rows[pair[0]], &rows[pair[1]], &mut loaded) {
                changes.push((pair[1], "changes", change));
            }
        }
        // The same against the flight before: the logs without a flight between the two are passed over.
        for pair in flown.windows(2) {
            if let Some(change) = log_change(&rows[pair[0].0], &rows[pair[1].0], &mut loaded) {
                changes.push((pair[1].0, "flight_changes", change));
            }
        }
    }
    for (i, flight) in flights {
        if let Some(obj) = rows[i].as_object_mut() {
            obj.insert("flight".into(), flight);
        }
    }
    for (i, field, change) in changes {
        if let Some(obj) = rows[i].as_object_mut() {
            obj.insert(field.into(), change);
        }
    }
    json!({ "logs": rows })
}

/// Scans one stored log, unless its scan is there already: an import of a file the app has returns the stored one.
pub fn scan_unread_log(id: &str) {
    let Ok(path) = resolve(id) else { return };
    let (bytes, mtime) = file_stamp(&path);
    if !read_facts().get(id).is_some_and(|fact| has_scan_of(fact, bytes, mtime)) {
        scan_log(id);
    }
}

/// Whether a fact has the present kind of scan, made of the file as it is now.
fn has_scan_of(fact: &Value, bytes: u64, mtime: u64) -> bool {
    fact["scan"]["version"].as_u64() == Some(SCAN_VERSION) && fact["bytes"].as_u64() == Some(bytes) && fact["mtime"].as_u64() == Some(mtime)
}

/// The size of a file and when it was last written, in seconds: what its facts are kept for.
fn file_stamp(path: &std::path::Path) -> (u64, u64) {
    let meta = fs::metadata(path).ok();
    let mtime = meta.as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (meta.map(|m| m.len()).unwrap_or(0), mtime)
}

/// True while the stored logs without a scan are being read.
static CATCHING_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Reads the stored logs that have no scan yet, newest first, beside the caller, and waits for it at most `budget`. An
/// imported log is scanned right after the import, so this is for the logs an older app left unread: there can be a
/// hundred, and the list then says less about the oldest until the next time it is asked for.
fn scan_unread(budget: std::time::Duration) {
    use std::sync::atomic::Ordering;
    let started = std::time::Instant::now();
    if !CATCHING_UP.swap(true, Ordering::SeqCst) {
        let unread: Vec<String> = local_logs()["logs"].as_array().into_iter().flatten()
            .filter(|row| !row["scan"].is_object())
            .filter_map(|row| row["id"].as_str().map(str::to_string))
            .collect();
        let read_all = move || {
            for id in &unread {
                // A log no tool can read does not keep the others from being read.
                let _ = std::panic::catch_unwind(|| scan_unread_log(id));
            }
            CATCHING_UP.store(false, Ordering::SeqCst);
        };
        if std::thread::Builder::new().name("log-catch-up".into()).spawn(read_all).is_err() {
            CATCHING_UP.store(false, Ordering::SeqCst);
        }
    }
    while CATCHING_UP.load(Ordering::SeqCst) && started.elapsed() < budget {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The rows of `list_logs_with_cloud` with what the Logs table knows about each local flight:
/// `armed_s`, `params_changed` against the log before it from the same board, `flight_before` (the log of the
/// flight before it from the same board), and the user's `note`.
pub fn list_logs_for_assistant() -> Value {
    scan_unread(std::time::Duration::from_secs(3));
    add_flight_facts(list_logs_with_cloud(), &local_logs())
}

fn add_flight_facts(mut listed: Value, local: &Value) -> Value {
    let facts: BTreeMap<&str, &Value> = local["logs"].as_array().into_iter().flatten().filter_map(|row| Some((row["id"].as_str()?, row))).collect();
    // A log the app has not read yet may be a flight between the two.
    let unread: Vec<(&Value, String)> = facts.values().filter(|row| !row["scan"].is_object()).map(|row| (&row["vehicle"], flown_at(row))).collect();
    let flight_before = |fact: &Value| {
        let since = fact["flight_changes"]["since"].as_str()?;
        let (from, to) = (flown_at(facts.get(since)?), flown_at(fact));
        let gap = unread.iter().any(|(vehicle, at)| **vehicle == fact["vehicle"] && *at >= from && *at <= to);
        (!gap).then(|| since.to_string())
    };
    for row in listed["logs"].as_array_mut().into_iter().flatten() {
        let Some(fact) = row["id"].as_str().and_then(|id| facts.get(id)) else { continue };
        let Some(obj) = row.as_object_mut() else { continue };
        obj.insert("armed_s".into(), fact["scan"]["armed_s"].clone());
        obj.insert("params_changed".into(), fact["changes"]["count"].clone());
        obj.insert("flight_before".into(), json!(flight_before(fact)));
        // The list looks for the time in the start of the file only; the scan read all of it.
        if obj.get("flight_utc").is_none_or(Value::is_null) {
            let start = &fact["scan"]["start_utc"];
            obj.insert("flight_utc".into(), if start.as_str().is_some_and(|text| !text.is_empty()) { start.clone() } else { Value::Null });
        }
        obj.insert("note".into(), fact["note"].as_str().filter(|note| !note.is_empty()).map_or(Value::Null, |note| json!(note)));
    }
    listed
}

/// Moves stored logs to the Recycle Bin (a .trash folder where there is none).
pub fn delete_logs(ids: &[String]) -> Value {
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    let mut paths = Vec::new();
    for id in ids {
        match resolve(id) {
            Ok(path) => paths.push((id.clone(), path)),
            Err(error) => failed.push(json!({ "id": id, "error": error })),
        }
    }
    for (id, path) in paths {
        match to_trash(&path) {
            Ok(()) => removed.push(id),
            Err(error) => failed.push(json!({ "id": id, "error": error })),
        }
    }
    if !removed.is_empty() {
        change_facts(|facts| {
            for id in &removed {
                facts.remove(id);
            }
        });
    }
    json!({ "ok": failed.is_empty(), "removed": removed, "failed": failed })
}

#[cfg(windows)]
fn to_trash(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW};
    // The shell does not take a \\?\ path (resolve canonicalizes to one), and pFrom is a
    // list of paths ended by an empty one: two NULs at the end.
    let text = path.as_os_str().to_string_lossy();
    let plain = std::ffi::OsStr::new(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let mut from: Vec<u16> = plain.encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 {
        return Err(format!("Could not move the file to the Recycle Bin ({code})"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn to_trash(path: &std::path::Path) -> Result<(), String> {
    let trash = logs_root().join(".trash");
    fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    let name = path.file_name().ok_or("no file name")?;
    fs::rename(path, trash.join(name)).map_err(|e| e.to_string())
}

/// The number the log had on the vehicle, from its stored name.
pub fn onboard_number(id: &str) -> Option<u32> {
    onboard_id(id)
}

/// list_logs plus the account's logs that are only in the cloud, as `cloud:{hash}`.
/// Reading one of those through a log tool downloads it first (see resolve).
pub fn list_logs_with_cloud() -> Value {
    let mut listed = list_logs();
    let local: std::collections::HashSet<String> = listed["logs"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|row| row["id"].as_str().map(|id| id.rsplit('/').next().unwrap_or(id).get(..16).unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    let extra: Vec<Value> = crate::cloud::cached_logs()
        .into_iter()
        .filter(|row| row["stored"].as_bool() == Some(true))
        .filter_map(|row| {
            let hash = row["hash"].as_str()?.to_string();
            if local.contains(&hash) {
                return None;
            }
            Some(json!({
                "id": format!("cloud:{hash}"),
                "bytes": row["bytes"],
                "source": "cloud",
                "onboard_id": row["onboard_id"],
                "saved_at": row["uploaded_at"],
                "flight_utc": Value::Null,
                "board": Value::Null,
                "vehicle": row["board"],
                "original_name": row["name"],
            }))
        })
        .collect();
    if !extra.is_empty() {
        if let Some(rows) = listed["logs"].as_array_mut() {
            rows.extend(extra);
        }
        if let Some(note) = listed["note"].as_str() {
            listed["note"] = json!(crate::outline::add_line(note, "A row whose id starts with cloud: is only in the account's cloud storage; the first tool that reads it downloads it to this computer, which takes a moment."));
        }
    }
    listed
}
