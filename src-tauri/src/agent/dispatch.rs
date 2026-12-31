// Tool dispatch and the log jobs.


struct SeenParam {
    value: f64,
    live: bool,
    /// The firmware's default on this board, from the parameter file of the live link.
    default: Option<f64>,
}

struct ParamBook {
    linked: bool,
    saved_at: Option<i64>,
    frame: String,
    board_name: String,
    values: HashMap<String, SeenParam>,
}

fn remember_live(sample: &Sample) {
    if sample.params.is_empty() {
        return;
    }
    static LAST: AtomicI64 = AtomicI64::new(0);
    let at = now();
    if at.saturating_sub(LAST.load(Ordering::Relaxed)) < 30 {
        return;
    }
    let full = sample.param_count > 0 && sample.param_indices.len() >= sample.param_count as usize;
    if crate::db::remember_params(&sample.frame, &sample.board_name, &sample.boot_uid, &sample.params, full).is_ok() {
        LAST.store(at, Ordering::Relaxed);
    }
}

fn param_book(sample: &Sample) -> ParamBook {
    remember_live(sample);
    // On the link: that vehicle's saved set under its live values. Off the link: the board open on screen, or nothing.
    let cached = if sample.ok {
        crate::db::params_for(&sample.frame, &sample.board_name, &sample.boot_uid).ok().flatten()
    } else {
        open_board_params()
    };
    let mut values = HashMap::new();
    let mut saved_at = None;
    let mut frame = String::new();
    let mut board_name = String::new();
    if let Some(cache) = cached {
        saved_at = Some(cache.saved_at);
        frame = cache.frame;
        board_name = cache.board_name;
        for (name, value) in cache.params {
            values.insert(name, SeenParam { value, live: false, default: None });
        }
    }
    for (name, value) in &sample.params {
        values.insert(name.clone(), SeenParam { value: *value, live: true, default: sample.param_defaults.get(name).copied() });
    }
    if !sample.frame.is_empty() {
        frame = sample.frame.clone();
    }
    if !sample.board_name.is_empty() {
        board_name = sample.board_name.clone();
    }
    ParamBook { linked: sample.ok, saved_at, frame, board_name, values }
}

/// With no vehicle on the link and no saved board open on screen, the parameter tools read nothing: a set saved
/// earlier is a vehicle or a simulator linked before, which need not be the one the question is about. The saved
/// boards are read through `board_list`. With a saved board open, they read its saved set.
fn unlinked_params(sample: &Sample) -> Option<Value> {
    if sample.ok || open_board_params().is_some() {
        return None;
    }
    Some(json!({
        "linked": false,
        "params": {},
        "note": "No vehicle is on the link, so nothing was read; no other read of the vehicle returns more until one is linked. The boards linked before, with their saved parameters, are in `board_list`; `board_summary` with a board's `key` reads its saved parameters. A saved board is the vehicle in the question only when the user said which one it is.",
    }))
}

/// Off the link, what a parameter read of the board open on screen stands on.
fn saved_set_note(sample: &Sample, out: &mut Value) {
    if sample.ok || !out.is_object() {
        return;
    }
    let (Some(key), Some(cache)) = (open_board(), open_board_params()) else { return };
    let from = match cache.source.as_str() {
        "cloud" => "the account's copy".to_string(),
        src if src.starts_with("log:") => format!("the flight log {}", &src[4..]),
        _ => "a link".to_string(),
    };
    out["linked"] = json!(false);
    out["board_key"] = json!(key);
    out["saved_at"] = json!(cache.saved_at);
    out["saved_from"] = json!(from);
    out["note"] = json!("No vehicle is on the link. These are the saved parameters of the board open on screen, as they were when the set was saved, not its values now; `source` cached marks each.");
}

/// The switch that keeps a parameter out of the vehicle's list, with its value there: the first one in front of the
/// parameter that is off, or that the vehicle does not list either.
fn switch_in_front(book: &ParamBook, name: &str) -> Option<(String, Option<f64>)> {
    let mut switches: Vec<(String, Option<f64>)> = crate::research::switches_of(&book.frame, name)
        .into_iter()
        .map(|s| (s.name.clone(), book.values.get(&s.name).map(|seen| seen.value)))
        .collect();
    let off = switches.iter().position(|(_, value)| value.is_none_or(|v| v == 0.0));
    off.map(|at| switches.swap_remove(at)).or_else(|| switches.pop())
}

fn param_rows(book: &ParamBook, names: &[String]) -> Value {
    let params: Vec<_> = names.iter().map(|pname| match book.values.get(pname) {
        Some(seen) => {
            let mut row = json!({
                "name": pname,
                "value": seen.value,
                "source": if seen.live { "live" } else { "cached" },
            });
            if let Some(default) = seen.default {
                row["default"] = json!(default);
            }
            row
        }
        None => {
            let mut row = json!({ "name": pname, "known": false });
            if let Some((switch, value)) = switch_in_front(book, pname) {
                row["group_switch"] = json!(switch);
                row["switch_value"] = json!(value);
            }
            row
        }
    }).collect();
    json!({
        "linked": book.linked,
        "saved_at": book.saved_at,
        "frame": book.frame,
        "board": book.board_name,
        "params": params,
        "note": note!(
            "`source`: live is the link; cached is the last saved set.",
            "`default`: what this firmware on this board holds before anyone changes it, read from the vehicle; a value that differs from it is a setting someone made. A row without it came from a vehicle that does not report defaults.",
            "`known`: false means that spelling is not on this vehicle: neither on the link nor in the saved set. With a `group_switch` in its row the firmware has the parameter, and the row says what keeps it out of the list.",
            "`group_switch`, `switch_value`: the parameter that turns on the group the name is in, and its value on this vehicle. At 0 the group is off and its names are left out of the list until the switch is set. At another value the switch selects a driver, and this name belongs to another driver of the group or appears after a reboot. With no value the vehicle does not list the switch either: this firmware build is without the feature.",
        ),
    })
}

/// A value that differs from its default by more than the rounding of a float parameter.
fn off_default(value: f64, default: f64) -> bool {
    (value - default).abs() > 1e-6 * default.abs().max(1.0)
}

struct MavCmdSpec {
    command_id: u16,
    title: String,
    param7: f32,
    reason: String,
    payload: Value,
}

fn mav_cmd_name(id: u16) -> &'static str {
    match id {
        16 => "Waypoint",
        17 => "Loiter",
        18 => "Loiter turns",
        19 => "Loiter time",
        20 => "Return to launch",
        21 => "Land",
        22 => "Takeoff",
        82 => "Spline waypoint",
        176 => "Set mode",
        177 => "Jump",
        178 => "Change speed",
        179 => "Set home",
        181 => "Set relay",
        182 => "Repeat relay",
        183 => "Set servo",
        184 => "Repeat servo",
        192 => "Reposition",
        194 => "Set reverse",
        195 => "Set ROI",
        203 => "Camera control",
        205 => "Mount control",
        207 => "Fence enable",
        208 => "Parachute",
        209 => "Motor test",
        210 => "Inverted flight",
        211 => "Gripper",
        212 => "Autotune enable",
        213 => "Set heading and speed",
        214 => "Camera trigger distance",
        241 => "Preflight calibration",
        246 => "Reboot/shutdown",
        400 => "Arm/disarm",
        511 => "Set message interval",
        512 => "Request message",
        3000 => "VTOL transition",
        _ => "COMMAND_LONG",
    }
}

fn resolve_mav_cmd(name: &str) -> Option<(u16, &'static str)> {
    if let Ok(id) = name.trim().parse::<u16>() {
        return Some((id, mav_cmd_name(id)));
    }
    let norm = name.trim().to_ascii_uppercase();
    let clean = norm
        .strip_prefix("MAV_CMD_")
        .or_else(|| norm.strip_prefix("CMD_"))
        .unwrap_or(&norm);

    match clean {
        "NAV_TAKEOFF" | "TAKEOFF" => Some((22, "Takeoff")),
        "NAV_LAND" | "LAND" => Some((21, "Land")),
        "NAV_RETURN_TO_LAUNCH" | "RTL" | "RETURN_TO_LAUNCH" => Some((20, "Return to launch")),
        "NAV_LOITER_UNLIM" | "LOITER_UNLIM" | "LOITER" => Some((17, "Loiter")),
        "NAV_LOITER_TURNS" => Some((18, "Loiter turns")),
        "NAV_LOITER_TIME" => Some((19, "Loiter time")),
        "NAV_WAYPOINT" | "WAYPOINT" => Some((16, "Waypoint")),
        "NAV_SPLINE_WAYPOINT" => Some((82, "Spline waypoint")),
        "DO_SET_MODE" | "SET_MODE" => Some((176, "Set mode")),
        "DO_JUMP" => Some((177, "Jump")),
        "DO_CHANGE_SPEED" | "CHANGE_SPEED" => Some((178, "Change speed")),
        "DO_SET_HOME" | "SET_HOME" => Some((179, "Set home")),
        "DO_SET_RELAY" => Some((181, "Set relay")),
        "DO_REPEAT_RELAY" => Some((182, "Repeat relay")),
        "DO_SET_SERVO" | "SET_SERVO" => Some((183, "Set servo")),
        "DO_REPEAT_SERVO" => Some((184, "Repeat servo")),
        "DO_REPOSITION" | "REPOSITION" => Some((192, "Reposition")),
        "DO_SET_REVERSE" | "SET_REVERSE" => Some((194, "Set reverse")),
        "DO_SET_ROI" => Some((195, "Set ROI")),
        "DO_DIGICAM_CONTROL" => Some((203, "Camera control")),
        "DO_MOUNT_CONTROL" => Some((205, "Mount control")),
        "DO_SET_CAM_TRIGG_DIST" => Some((214, "Camera trigger distance")),
        "DO_FENCE_ENABLE" => Some((207, "Fence enable")),
        "DO_PARACHUTE" => Some((208, "Parachute")),
        "DO_MOTOR_TEST" => Some((209, "Motor test")),
        "DO_INVERTED_FLIGHT" => Some((210, "Inverted flight")),
        "DO_GRIPPER" => Some((211, "Gripper")),
        "DO_AUTOTUNE_ENABLE" | "AUTOTUNE_ENABLE" => Some((212, "Autotune enable")),
        "DO_VTOL_TRANSITION" | "VTOL_TRANSITION" => Some((3000, "VTOL transition")),
        "COMPONENT_ARM_DISARM" | "ARM_DISARM" => Some((400, "Arm/disarm")),
        "PREFLIGHT_CALIBRATION" => Some((241, "Preflight calibration")),
        "PREFLIGHT_REBOOT_SHUTDOWN" => Some((246, "Reboot/shutdown")),
        "SET_MESSAGE_INTERVAL" => Some((511, "Set message interval")),
        "REQUEST_MESSAGE" => Some((512, "Request message")),
        _ => None,
    }
}

/// Commands that carry a place, with the frame of their altitude: 0 above sea level, 3 above home.
/// They go as COMMAND_INT: ArduPilot refuses a DO_REPOSITION sent as COMMAND_LONG.
fn place_frame(cmd: u16) -> Option<u8> {
    match cmd {
        179 => Some(0),
        192 | 195 | 201 => Some(3),
        _ => None,
    }
}

fn parse_mav_cmd_spec(val: &Value, frame: &str) -> Result<MavCmdSpec, String> {
    let cmd_str = match val.get("command") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err("command must be a string name or integer ID".into()),
    };
    let (cmd_id, default_label) = resolve_mav_cmd(&cmd_str)
        .ok_or_else(|| format!("Unknown MAVLink command: {cmd_str}"))?;

    let p = val.get("params").unwrap_or(val);
    let mut p1 = p.get("param1").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let mut p2 = p.get("param2").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let p3 = p.get("param3").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let p4 = p.get("param4").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let p5 = p.get("param5").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let p6 = p.get("param6").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let mut p7 = p.get("param7").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;

    if cmd_id == 22 {
        if let Some(alt) = p.get("alt_m").or_else(|| p.get("alt")).or_else(|| p.get("altitude")).and_then(|v| v.as_f64()) {
            p7 = alt as f32;
        }
        if let Some(pitch) = p.get("pitch").and_then(|v| v.as_f64()) {
            p1 = pitch as f32;
        }
    } else if cmd_id == 178 {
        if let Some(spd) = p.get("speed_mps").or_else(|| p.get("speed")).and_then(|v| v.as_f64()) {
            p2 = spd as f32;
        }
    } else if cmd_id == 183 {
        if let Some(srv) = p.get("servo").and_then(|v| v.as_f64()) {
            p1 = srv as f32;
        }
        if let Some(pwm) = p.get("pwm").and_then(|v| v.as_f64()) {
            p2 = pwm as f32;
        }
    } else if cmd_id == 181 {
        if let Some(r) = p.get("relay").and_then(|v| v.as_f64()) {
            p1 = r as f32;
        }
        if let Some(on) = p.get("on").and_then(|v| v.as_bool()) {
            p2 = if on { 1.0 } else { 0.0 };
        }
    } else if cmd_id == 194 {
        // Without a direction it would be 0: forwards.
        match (p.get("on").and_then(|v| v.as_bool()), p.get("param1").is_some_and(Value::is_number)) {
            (Some(on), _) => p1 = if on { 1.0 } else { 0.0 },
            (None, true) => {}
            (None, false) => return Err("DO_SET_REVERSE needs `on`: true drives in reverse, false forwards".into()),
        }
    } else if cmd_id == 192 {
        // param1 is the ground speed, param2 the flags: 1 lets the vehicle change to GUIDED for it.
        if let Some(spd) = p.get("speed_mps").and_then(|v| v.as_f64()) {
            p1 = spd as f32;
        }
        if p.get("param2").is_none() {
            p2 = 1.0;
        }
    }
    let place = |word: &str, raw: &str| p.get(word).or_else(|| p.get(raw)).and_then(|v| v.as_f64());
    let (lat, lon) = (place("lat", "param5"), place("lon", "param6"));
    if place_frame(cmd_id).is_some() {
        if let Some(alt) = p.get("alt_m").or_else(|| p.get("alt")).and_then(|v| v.as_f64()) {
            p7 = alt as f32;
        }
    }
    // Home without an altitude would go to sea level.
    if cmd_id == 179 && (lat.is_some() || lon.is_some()) && !["alt_m", "alt", "param7"].iter().any(|key| p.get(key).is_some_and(Value::is_number)) {
        return Err("DO_SET_HOME at a place needs `alt_m`, in metres above sea level".into());
    }
    if cmd_id == 192 {
        if lat.is_none() || lon.is_none() {
            return Err("DO_REPOSITION needs `lat` and `lon`, in degrees".into());
        }
        if ["yaw_deg", "yaw"].iter().any(|key| p.get(key).is_some()) {
            return Err("DO_REPOSITION takes no heading: the vehicle turns to the place itself".into());
        }
        if frame != "rover" && ["speed_mps", "speed"].iter().any(|key| p.get(key).is_some()) {
            return Err("Only a rover takes a speed with DO_REPOSITION. DO_CHANGE_SPEED sets it for the others".into());
        }
        // Without an altitude it would be 0: down to the height of home.
        if frame != "rover" && !["alt_m", "alt", "param7"].iter().any(|key| p.get(key).is_some_and(Value::is_number)) {
            return Err("DO_REPOSITION needs `alt_m`, in metres above home".into());
        }
    }

    if cmd_id == 245 && (p1.round() as i32) == 2 {
        return Err("Refused: clearing storage is not allowed".into());
    }

    let title = if cmd_id == 22 && p7 > 0.0 {
        format!("Takeoff ({p7} m)")
    } else if cmd_id == 183 {
        format!("Set servo {p1} = {p2}")
    } else if cmd_id == 178 && p2 > 0.0 {
        format!("Change speed ({p2} m/s)")
    } else if cmd_id == 194 {
        if p1 == 1.0 { "Drive in reverse".to_string() } else { "Drive forwards".to_string() }
    } else if cmd_id == 176 {
        format!("Set mode (custom={p2})")
    } else {
        default_label.to_string()
    };

    let reason = val.get("reason").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

    let payload = match place_frame(cmd_id) {
        Some(frame) => json!({
            "op": "command_int",
            "command": cmd_id,
            "frame": frame,
            "param1": p1,
            "param2": p2,
            "param3": p3,
            "param4": p4,
            "lat": lat.unwrap_or(0.0),
            "lon": lon.unwrap_or(0.0),
            "alt": p7,
        }),
        None => json!({
            "op": "command_long",
            "command": cmd_id,
            "param1": p1,
            "param2": p2,
            "param3": p3,
            "param4": p4,
            "param5": p5,
            "param6": p6,
            "param7": p7,
        }),
    };

    Ok(MavCmdSpec {
        command_id: cmd_id,
        title,
        param7: p7,
        reason,
        payload,
    })
}

fn mav_command_tool(args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let safe = safe_on_for(c, sample);
    let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
    let raw_cmds = if let Some(arr) = args["commands"].as_array() {
        arr.clone()
    } else if args.get("command").is_some() {
        vec![args.clone()]
    } else {
        return json!({ "ok": false, "error": "commands is required" });
    };
    if raw_cmds.is_empty() {
        return json!({ "ok": false, "error": "commands array is empty" });
    }

    let mut parsed = Vec::new();
    for raw in &raw_cmds {
        match parse_mav_cmd_spec(raw, &sample.frame) {
            Ok(spec) => parsed.push(spec),
            Err(err) => return json!({ "ok": false, "error": err }),
        }
    }

    let mut results = Vec::new();
    for spec in parsed {
        if !safe {
            results.push(hold_change(
                c,
                chat,
                "mav_cmd",
                &spec.title,
                None,
                spec.param7 as f64,
                &spec.reason,
                &spec.payload.to_string(),
            ));
            continue;
        }

        audit(c, &format!("mav_cmd {}", spec.title), &spec.reason, "requested", actor);
        let before = state_texts(&bridge_get("/state", 2));
        let res = bridge_post("/command", &spec.payload, 15);
        let refused = action_failed(&res);
        // The vehicle's reason, or what the command started, comes as a status text beside the answer.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let texts = new_lines(&before, &state_texts(&bridge_get("/state", 2)), 3);
        let mut res_item = json!({ "command": spec.title, "id": spec.command_id, "ack": res["ack"] });
        if !texts.is_empty() {
            res_item["status_text"] = json!(texts);
        }
        if refused {
            res_item["status"] = json!("failed");
            res_item["error"] = json!(error_text(&res));
            results.push(res_item);
            break;
        } else {
            res_item["status"] = json!(if res["ack"].is_null() { "sent" } else { "applied" });
            record_applied_change(
                c,
                chat,
                "mav_cmd",
                &spec.title,
                None,
                spec.param7 as f64,
                &spec.reason,
                &spec.payload.to_string(),
            );
            results.push(res_item);
        }
    }

    if results.iter().any(|item| item.get("hold").and_then(|v| v.as_bool()) == Some(true)) {
        return json!({ "hold": true, "results": results });
    }
    if results.len() == 1 {
        return results.pop().unwrap_or(json!({ "status": "applied" }));
    }
    json!({ "status": "applied", "results": results })
}

fn wait_tool(args: &Value, c: &Connection, chat: &str) -> Value {
    let seconds = args["seconds"]
        .as_f64()
        .or_else(|| args["seconds"].as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(5.0)
        .clamp(0.5, 60.0);
    let reason = args["reason"].as_str().unwrap_or("").trim();
    let target_alt = args["target_alt_m"].as_f64();
    let target_mode = args["target_mode"].as_str().map(|s| s.trim().to_ascii_uppercase());

    let mut title_parts = Vec::new();
    if let Some(ref mode) = target_mode {
        title_parts.push(format!("mode {mode}"));
    }
    if let Some(alt) = target_alt {
        title_parts.push(format!("alt {alt}m"));
    }
    let card_title = if !title_parts.is_empty() {
        format!("Wait (target {} · max {:.0}s)", title_parts.join(", "), seconds)
    } else {
        format!("Wait {:.1}s", seconds)
    };

    let prop_id = if !chat.is_empty() {
        let id = Uuid::new_v4().to_string();
        let payload = json!({
            "seconds": seconds,
            "target_alt_m": target_alt,
            "target_mode": target_mode,
            "reason": reason,
        });
        c.execute(
            "INSERT INTO ai_proposal (id, chat_id, status, param, old_value, new_value, reason, created_at, kind, payload) VALUES (?1,?2,'waiting',?3,NULL,?4,?5,?6,'wait',?7)",
            params![id, chat, &card_title, seconds, reason, now(), payload.to_string()],
        ).ok();
        Some(id)
    } else {
        None
    };

    let start = std::time::Instant::now();
    let duration = std::time::Duration::from_secs_f64(seconds);
    let step = std::time::Duration::from_millis(250);

    let mut condition_met = false;
    let mut cancelled = false;
    let mut last_sample = bridge_get("/state", 5);
    let start_alt = last_sample.get("alt").and_then(Value::as_f64);
    let before = state_texts(&last_sample);

    while start.elapsed() < duration {
        let sleep_time = step.min(duration.saturating_sub(start.elapsed()));
        std::thread::sleep(sleep_time);

        if let Some(ref id) = prop_id {
            let is_rejected: bool = c.query_row(
                "SELECT status FROM ai_proposal WHERE id=?1",
                [id],
                |r| r.get::<_, String>(0),
            ).map(|st| st == "rejected_by_user").unwrap_or(false);
            if is_rejected {
                cancelled = true;
                break;
            }
        }

        last_sample = bridge_get("/state", 3);

        if let Some(ref want_mode) = target_mode {
            if let Some(cur_mode) = last_sample.get("mode").and_then(Value::as_str) {
                if cur_mode.eq_ignore_ascii_case(want_mode) {
                    condition_met = true;
                    break;
                }
            }
        }

        if let Some(want_alt) = target_alt {
            if let Some(alt) = last_sample.get("alt").and_then(Value::as_f64) {
                if alt_reached(start_alt, alt, want_alt) {
                    condition_met = true;
                    break;
                }
            }
        }
    }

    let elapsed = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;

    if let Some(ref id) = prop_id {
        if cancelled {
            let cancel_title = format!("Wait cancelled ({elapsed}s)");
            c.execute(
                "UPDATE ai_proposal SET status='cancelled', param=?1, new_value=?2 WHERE id=?3",
                params![cancel_title, elapsed, id],
            ).ok();
        } else {
            let done_title = if condition_met {
                format!("Condition reached in {elapsed}s")
            } else {
                format!("Waited {elapsed}s")
            };
            c.execute(
                "UPDATE ai_proposal SET status='completed', param=?1, new_value=?2 WHERE id=?3",
                params![done_title, elapsed, id],
            ).ok();
        }
    }

    let mut out = serde_json::Map::new();
    out.insert("ok".into(), json!(!cancelled));
    if cancelled {
        out.insert("cancelled".into(), json!(true));
    }
    out.insert("waited_s".into(), json!(elapsed));
    if !reason.is_empty() {
        out.insert("reason".into(), json!(reason));
    }
    if target_alt.is_some() || target_mode.is_some() {
        out.insert("condition_met".into(), json!(condition_met));
    }

    if let Some(obj) = last_sample.as_object() {
        out.insert("vehicle".into(), json!({
            "linked": obj.get("linked").unwrap_or(&Value::Bool(false)),
            "armed": obj.get("armed").unwrap_or(&Value::Bool(false)),
            "mode": obj.get("mode").unwrap_or(&Value::Null),
            "alt_m": round2(obj.get("alt")),
            "groundspeed_mps": round2(obj.get("groundspeed")),
            "climb_mps": round2(obj.get("climb")),
            "heading_deg": obj.get("heading").unwrap_or(&Value::Null),
            "status_text": new_lines(&before, &state_texts(&last_sample), 5),
        }));
    }

    Value::Object(out)
}

/// The status lines of a `/state` read, newest first, and how many the link has received (`texts_seen`).
pub(crate) struct Texts {
    pub(crate) lines: Vec<String>,
    pub(crate) seen: Option<u64>,
}

fn state_texts(state: &Value) -> Texts {
    Texts {
        lines: state.get("texts").and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default(),
        seen: state.get("texts_seen").and_then(Value::as_u64),
    }
}

/// The status lines (newest first) that arrived after `before` was read, at most `max`:
/// a tool reports what its own action caused, not the lines the model has already seen.
pub(crate) fn new_lines(before: &Texts, now: &Texts, max: usize) -> Vec<String> {
    let lines = &now.lines;
    let fresh = match (before.seen, now.seen) {
        // The link counts its lines: the difference is what arrived, however alike the lines are.
        // A count lower than before is a new link, whose lines are all new.
        (Some(was), Some(is)) if is >= was => ((is - was) as usize).min(lines.len()),
        (Some(_), Some(_)) => lines.len(),
        _ if before.lines.is_empty() => lines.len(),
        _ => (0..lines.len())
            .find(|&i| {
                let k = before.lines.len().min(lines.len() - i).min(3);
                lines[i..i + k] == before.lines[..k]
            })
            .unwrap_or(lines.len()),
    };
    // The same line again and again (a PreArm repeated each second) says it once.
    let mut out: Vec<String> = Vec::new();
    for line in &lines[..fresh] {
        if !out.contains(line) {
            out.push(line.clone());
        }
        if out.len() == max {
            break;
        }
    }
    out
}

fn round2(v: Option<&Value>) -> Value {
    match v.and_then(Value::as_f64) {
        Some(x) => json!((x * 100.0).round() / 100.0),
        None => Value::Null,
    }
}

/// The catalog for the assistant: ids the rows share said once, the repository url left out, and `boards` narrowed
/// to `board_id` when the call names one. The MCP server and the app keep the service's own shape.
pub(crate) fn catalog_brief(args: &Value, result: Value) -> Value {
    // A release name or `stable` in place of a version id is a 404 from the catalog.
    if result["ok"] == false && result["error"].as_str().is_some_and(|e| e.contains("/versions/") && e.contains("404")) {
        let mut result = result;
        result["note"] = json!("version_id is the `id` of a row from `versions`, such as ardupilot-93448b71…-1a3ca19e; a release name or `stable` is not one.");
        return result;
    }
    let Some(rows) = result.get("result").and_then(Value::as_array).or_else(|| result.as_array()) else {
        return result;
    };
    let resource = args["resource"].as_str().unwrap_or("");
    let mut out = serde_json::Map::new();
    let mut rows: Vec<Value> = rows.clone();
    for key in ["vehicle_id", "version_id"] {
        let first = rows.first().and_then(|row| row.get(key)).cloned();
        if let Some(value) = first.filter(|v| rows.iter().all(|row| row.get(key) == Some(v))) {
            out.insert(key.into(), value);
            for row in rows.iter_mut() {
                if let Some(obj) = row.as_object_mut() {
                    obj.remove(key);
                }
            }
        }
    }
    for row in rows.iter_mut() {
        if let Some(obj) = row.as_object_mut() {
            obj.remove("remote");
            obj.remove("commit_ref");
            // A board row is its name twice.
            if obj.get("id").is_some() && obj.get("id") == obj.get("name") && obj.len() == 2 {
                obj.remove("name");
            }
        }
    }
    if resource == "boards" {
        let mut names: Vec<String> = rows.iter().filter_map(|row| row["id"].as_str().map(String::from)).collect();
        let total = names.len();
        if let Some(want) = args["board_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let lower = want.to_ascii_lowercase();
            names.retain(|name| name.to_ascii_lowercase().contains(&lower));
            out.insert("board_id".into(), json!(want));
            out.insert("exact".into(), json!(names.iter().any(|name| name == want)));
            out.insert("note".into(), json!("`boards` are the names that contain `board_id`, out of `total` for this version. `exact` is whether that spelling itself is one."));
        }
        out.insert("total".into(), json!(total));
        out.insert("boards".into(), json!(names));
        return Value::Object(out);
    }
    if resource == "features" {
        return features_brief(args, &rows, out);
    }
    out.insert("count".into(), json!(rows.len()));
    out.insert("result".into(), json!(rows));
    Value::Object(out)
}

/// Pre-arm refusals a simulator clears by itself while its EKF settles after a start.
pub(crate) fn arm_warming_up(texts: &[String]) -> bool {
    const MARKS: &[&str] = &["waiting for home", "ekf", "gps", "need position estimate", "gyros", "accels inconsistent", "initialising"];
    texts.iter().any(|t| {
        let low = t.to_ascii_lowercase();
        MARKS.iter().any(|m| low.contains(m))
    })
}

/// Whether the simulator stopped within `wait` of its link closing.
fn sitl_exited_after_link(wait: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    loop {
        if crate::http::live_sample().is_some_and(|s| !s.sitl_running) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Feature ids by category and which are on by default; a `category` gives each one's description and dependencies.
fn features_brief(args: &Value, rows: &[Value], mut out: serde_json::Map<String, Value>) -> Value {
    let category_of = |row: &Value| row["category"]["id"].as_str().or_else(|| row["category"].as_str()).unwrap_or("other").to_string();
    let on = |row: &Value| row["default"]["enabled"].as_bool() == Some(true);
    out.insert("count".into(), json!(rows.len()));
    if let Some(want) = args["category"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let picked: Vec<Value> = rows.iter().filter(|row| category_of(row).eq_ignore_ascii_case(want)).map(|row| {
            let mut item = json!({ "id": row["id"], "description": row["description"], "default_on": on(row) });
            if row["dependencies"].as_array().is_some_and(|d| !d.is_empty()) {
                item["needs"] = row["dependencies"].clone();
            }
            item
        }).collect();
        out.insert("count".into(), json!(picked.len()));
        out.insert("category".into(), json!(want));
        out.insert("features".into(), json!(picked));
        out.insert("note".into(), json!("`features` are this category's features. `default_on` is whether the default build has it. `needs` are the features it depends on."));
        return Value::Object(out);
    }
    let mut categories: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for row in rows {
        categories.entry(category_of(row)).or_default().push(row["id"].clone());
    }
    let default_on: Vec<Value> = rows.iter().filter(|row| on(row)).map(|row| row["id"].clone()).collect();
    out.insert("categories".into(), json!(categories));
    out.insert("default_on".into(), json!(default_on));
    out.insert("note".into(), json!("`categories` are the feature ids by category. `default_on` are the ids the default build has. Pass `category` for each feature's description and dependencies."));
    Value::Object(out)
}

/// The firmware images without what the model cannot use: the copy of each row under `build`, file paths, the database path.
pub(crate) fn library_brief(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.remove("database");
    }
    let mut trim = |row: &mut Value| {
        if let Some(obj) = row.as_object_mut() {
            obj.remove("build");
            obj.remove("file_path");
        }
    };
    let linked = value.get("controller").is_some_and(|c| !c.is_null());
    let mut other_boards = 0;
    if let Some(rows) = value.get_mut("artifacts").and_then(Value::as_array_mut) {
        // With a controller linked, images for other boards cannot be flashed to it.
        if linked {
            let before = rows.len();
            rows.retain(|row| row["compatible"].as_bool() == Some(true));
            other_boards = before - rows.len();
        }
        rows.iter_mut().for_each(&mut trim);
        // The features of an image are read when it runs (`running`); a list of 300 names per file is not.
        for row in rows.iter_mut() {
            if let Some(Value::Array(features)) = row.as_object_mut().and_then(|row| row.remove("features")) {
                row["feature_count"] = json!(features.len());
            }
        }
        if linked {
            rows.iter_mut().filter_map(Value::as_object_mut).for_each(|row| {
                row.remove("compatible");
            });
        }
    }
    if linked {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("other_boards".into(), json!(other_boards));
        }
    }
    if let Some(running) = value.get_mut("running") {
        trim(running);
    }
    value
}

/// A build plan as its changes against the catalog defaults: the full selection is the plan itself, kept by `plan_id`.
pub(crate) fn plan_brief(mut value: Value) -> Value {
    let Some(obj) = value.as_object_mut() else { return value };
    if obj.get("plan_id").is_none() {
        return value;
    }
    let selected = obj.remove("selected_features").and_then(|v| v.as_array().map(Vec::len));
    if let Some(request) = obj.get_mut("request").and_then(Value::as_object_mut) {
        request.remove("selected_features");
    }
    if let Some(n) = selected {
        obj.insert("selected_count".into(), json!(n));
    }
    if let Some(t) = obj.get("created_at").and_then(Value::as_f64) {
        obj.insert("created_at".into(), json!(t as i64));
    }
    obj.insert("note".into(), json!("`added` and `removed` are the features this plan changes against the `default_count` catalog defaults; `selected_count` is how many it builds. `plan_id` is the plan for `submit`."));
    value
}

/// Downloaded logs for the model: `limit` newest rows, fields the id does not already say, and a short note.
pub(crate) fn list_logs_brief(mut listed: Value, args: &Value) -> Value {
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 200) as usize;
    let query = args["query"].as_str().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    let rows: Vec<Value> = listed.get_mut("logs").and_then(|v| v.as_array_mut()).map(std::mem::take).unwrap_or_default();
    let matched: Vec<Value> = rows.into_iter().filter(|row| match &query {
        Some(q) => ["id", "board", "vehicle", "original_name"].iter().any(|k| row[*k].as_str().is_some_and(|v| v.to_ascii_lowercase().contains(q))),
        None => true,
    }).collect();
    let count = matched.len();
    let logs: Vec<Value> = matched.into_iter().take(limit).map(|row| {
        let mut item = serde_json::Map::new();
        // A file loaded from this computer has its own name in the id already.
        let named = row["original_name"].as_str().is_some_and(|name| row["id"].as_str().is_some_and(|id| id.ends_with(&format!("_{name}"))));
        for key in ["id", "bytes", "saved_at", "flight_utc", "armed_s", "params_changed", "flight_before", "board", "original_name", "note"] {
            if !row[key].is_null() && !(named && key == "original_name") {
                item.insert(key.into(), row[key].clone());
            }
        }
        if row["source"] == "cloud" {
            item.insert("source".into(), json!("cloud"));
            item.insert("vehicle".into(), row["vehicle"].clone());
        }
        Value::Object(item)
    }).collect();
    let mut note = String::from(note!(
        "These files are on this computer, newest download first; `count` match and the first `limit` are listed. This is not the on-board list; that is vehicle_logs.",
        "An id is {vehicle}/{sha256_16}_{flight stamp}_{onboard_id}.bin: the vehicle's boot uid (or imported), the hash of the contents, the flight time in UTC, and the number the vehicle gave it.",
        "`flight_utc`: the first GPS time in the file; `board` is the board in its startup line. They are left out when the file has none.",
        "`armed_s`: how long the vehicle was armed; 0 is a log of the bench. It is left out when the log does not show its arming, or the app has not read that log yet.",
        "`params_changed`: counts the parameters that differ from the log before it of the same vehicle, a bench log included; it is left out when there is none before it.",
        "`flight_before`: the id of the flight before it of the same vehicle, by flight time; bench logs and second copies of one flight are passed over. It is left out when there is none before it on this computer, when the app has not read a log between the two yet, and for logs in imported/, which can be of different vehicles.",
        "`note` is what the user wrote about that flight.",
    ));
    if logs.iter().any(|row| row["source"] == "cloud") {
        note.push_str("An id starting with cloud: is only in the account's cloud storage; the first tool that reads it downloads it.\n");
    }
    json!({ "count": count, "limit": limit, "logs": logs, "note": note })
}

/// A number that came from an f32 (a parameter, a log field) as its shortest decimal: 0.13500000536441803 is 0.135.
pub(crate) fn clean_f32(v: &mut Value) {
    match v {
        Value::Number(n) if n.is_f64() => {
            if let Some(x) = n.as_f64().filter(|x| x.is_finite() && x.fract() != 0.0) {
                let narrow = x as f32;
                if narrow as f64 == x {
                    let short = crate::link::param_f64(narrow);
                    if short != x {
                        if let Some(num) = serde_json::Number::from_f64(short) {
                            *n = num;
                        }
                    }
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(clean_f32),
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                // A unix time to the microsecond (`received_at`, `updated_at`) is a whole second to the model.
                if key.ends_with("_at") {
                    if let Some(t) = item.as_f64().filter(|t| t.fract() != 0.0 && *t > 1e9) {
                        *item = json!(t.round() as i64);
                        continue;
                    }
                }
                clean_f32(item);
            }
        }
        _ => {}
    }
}

/// The vehicle's log list, newest first: `limit` rows with `id`, `size`, `time` and `local`, the shared counters once.
pub(crate) fn vehicle_logs_brief(mut value: Value, limit: usize, sample: &Sample) -> Value {
    let Some(obj) = value.as_object_mut() else { return value };
    let mut rows: Vec<Value> = obj.remove("logs").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    rows.sort_by_key(|row| std::cmp::Reverse(row["id"].as_u64().unwrap_or(0)));
    let total = rows.len();
    let shown: Vec<Value> = rows.into_iter().take(limit).map(|row| {
        let id = row["id"].as_u64().unwrap_or(0);
        let size = row["size"].as_u64().unwrap_or(0);
        let mut out = json!({ "id": id, "size": size });
        // ArduPilot sends 0 when the board had no clock time for that log.
        out["time"] = match row["time_utc"].as_u64() {
            Some(t) if t > 0 => json!(crate::tlog::utc_iso(t)),
            _ => Value::Null,
        };
        if let Some(local) = crate::dflog::local_copy(id as u32, size) {
            out["local"] = local;
        }
        out
    }).collect();
    obj.insert("count".into(), json!(total));
    obj.insert("shown".into(), json!(shown.len()));
    obj.insert("logs".into(), json!(shown));
    obj.remove("source");
    insert_vehicle(obj, sample);
    obj.insert("note".into(), json!(note!(
        "These logs are on the vehicle: the newest `shown` of `count`; `limit` lists more. boot_uid, board, and frame are the linked vehicle.",
        "`time`: UTC.",
        "`time` null: the vehicle sent no clock time.",
        "`local`: a file already on this computer with this onboard id and this exact size. local.id is the file for the local tools, sha256_16 the hash of those bytes when the file name carries it, vehicle the directory, and flight_stamp the time in the file name. A different size is a different recording and has no `local`.",
    )));
    value
}

/// Fractional numbers to `sig` significant digits, everywhere in a result: a log float carries f32 noise
/// (0.006351059768348932). Integers, such as microsecond times, stay as they are, and so do integer digits.
pub(crate) fn round_floats(v: &mut Value, sig: i32) {
    match v {
        Value::Number(n) if n.is_f64() => {
            if let Some(x) = n.as_f64().filter(|x| x.is_finite() && x.fract() != 0.0) {
                // Decimals for `sig` digits, at least one: a large value keeps every integer digit.
                let mag = x.abs().log10().floor() as i32;
                let scale = 10f64.powi((sig - 1 - mag).max(1));
                let r = (x * scale).round() / scale;
                if let Some(num) = serde_json::Number::from_f64(r) {
                    *n = num;
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| round_floats(item, sig)),
        Value::Object(map) => map.values_mut().for_each(|item| round_floats(item, sig)),
        _ => {}
    }
}

/// A climb is reached from below and a descent from above; with no starting altitude, only nearness counts.
pub(crate) fn alt_reached(start: Option<f64>, alt: f64, want: f64) -> bool {
    let tol = (want.abs() * 0.05).clamp(0.3, 1.0);
    match start {
        Some(s) if s < want - tol => alt >= want - tol,
        Some(s) if s > want + tol => alt <= want + tol,
        _ => (alt - want).abs() <= tol,
    }
}

/// The throttle that holds a rover still: its throttle stick stops at the trim, and the low end is full reverse.
/// None on a vehicle whose throttle is zero at the low end.
fn stick_rest(sample: &Sample) -> Option<i32> {
    (sample.frame == "rover").then(|| crate::link::throttle_rest(sample))
}

/// A stick from -1 to 1 as PWM, where 0 is `rest`.
fn stick_pwm(at: f64, rest: i32) -> i32 {
    let rest = rest as f64;
    (rest + at * if at < 0.0 { rest - 1000.0 } else { 2000.0 - rest }).round() as i32
}

fn rc_stick_tool(args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let safe = safe_on_for(c, sample);
    let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };

    let preset = args.get("preset").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let is_release = preset == "release" || args.get("release").and_then(Value::as_bool).unwrap_or(false);
    let reason = args.get("reason").and_then(Value::as_str).unwrap_or("").trim();

    if is_release {
        let label = "Release sticks";
        if !safe {
            return hold_change(c, chat, "stick", label, None, 0.0, reason, "{\"op\":\"release\"}");
        }
        audit(c, "rc_stick release", reason, "requested", actor);
        let res = bridge_post("/cmd", &json!({"op": "release"}), 8);
        if !action_failed(&res) {
            record_applied_change(c, chat, "stick", label, None, 0.0, reason, "{\"op\":\"release\"}");
        }
        return json!({ "ok": true, "status": "applied", "released": true });
    }

    let rest = stick_rest(sample);
    // `def` is the stick at rest: a rover's throttle rests at its trim.
    let parse_pwm = |val: Option<&Value>, def: i32| -> i32 {
        let zero = if rest.is_some() { def } else { 1500 };
        match val {
            Some(Value::Number(n)) => {
                let v = n.as_f64().unwrap_or(def as f64);
                if v >= 800.0 && v <= 2200.0 {
                    v.round() as i32
                } else if v >= -1.0 && v <= 1.0 {
                    stick_pwm(v, zero)
                } else {
                    def
                }
            }
            Some(Value::String(s)) => {
                let s = s.trim().to_ascii_lowercase();
                match s.as_str() {
                    "neutral" | "center" | "mid" | "zero" | "idle" if rest.is_some() => def,
                    "neutral" | "center" | "hover" | "mid" => 1500,
                    "zero" | "min" | "down" | "bottom" | "idle" => 1000,
                    "max" | "up" | "top" => 2000,
                    "climb" => 1650,
                    "descend" => 1350,
                    _ => s.parse::<f64>().map(|v| {
                        if v >= 800.0 && v <= 2200.0 {
                            v.round() as i32
                        } else if v >= -1.0 && v <= 1.0 {
                            stick_pwm(v, zero)
                        } else {
                            def
                        }
                    }).unwrap_or(def)
                }
            }
            _ => def,
        }
    };

    let (mut roll, mut pitch, mut yaw, mut thr) = (1500, 1500, 1500, rest.unwrap_or(if preset == "zero_throttle" { 1000 } else { 1500 }));

    if let Some(v) = args.get("roll") { roll = parse_pwm(Some(v), roll); }
    if let Some(v) = args.get("pitch") { pitch = parse_pwm(Some(v), pitch); }
    if let Some(v) = args.get("yaw") { yaw = parse_pwm(Some(v), yaw); }
    if let Some(v) = args.get("thr").or_else(|| args.get("throttle")) { thr = parse_pwm(Some(v), thr); }

    let summary = if thr == rest.unwrap_or(1500) && roll == 1500 && pitch == 1500 && yaw == 1500 {
        format!("Sticks neutral (thr={thr})")
    } else if rest.is_some() {
        format!("Sticks (steering:{roll} throttle:{thr}{})", if yaw == 1500 { String::new() } else { format!(" sideways:{yaw}") })
    } else if thr == 1000 && roll == 1500 && pitch == 1500 && yaw == 1500 {
        "Sticks throttle zero (thr=1000)".to_string()
    } else {
        format!("Sticks (R:{roll} P:{pitch} Y:{yaw} T:{thr})")
    };

    let payload = json!({
        "op": "stick",
        "roll": roll,
        "pitch": pitch,
        "yaw": yaw,
        "thr": thr,
    });

    if !safe {
        return hold_change(c, chat, "stick", &summary, None, thr as f64, reason, &payload.to_string());
    }

    audit(c, &format!("rc_stick {summary}"), reason, "requested", actor);
    let res = bridge_post("/cmd", &payload, 8);
    if action_failed(&res) {
        return json!({ "ok": false, "error": error_text(&res) });
    }

    record_applied_change(c, chat, "stick", &summary, None, thr as f64, reason, &payload.to_string());

    json!({
        "ok": true,
        "status": "applied",
        "roll": roll,
        "pitch": pitch,
        "yaw": yaw,
        "thr": thr,
    })
}

/// The log a tool reads. A model can garble the long attached id by one character; an id that names no
/// stored log then means the attached one, rather than "log not found" for the rest of the turn.
fn log_file<'a>(args: &'a Value, log_id: &'a str) -> &'a str {
    let asked = args["file"].as_str().filter(|s| !s.is_empty()).unwrap_or(log_id);
    if asked != log_id && !log_id.is_empty() && crate::dflog::resolve(asked).is_err() {
        log_id
    } else {
        asked
    }
}

fn run_tool(
    name: &str,
    args: &Value,
    sample: &Sample,
    c: &Connection,
    tx: &Sender<Cmd>,
    chat: &str,
    log_id: &str,
) -> Value {
    let file = log_file(args, log_id);
    match name {
        "vehicle_state" => {
            let book = param_book(sample);
            let (controller_key, vehicle_comment) = crate::db::controller_note(sample);
            let (_, vehicle_profile) = crate::db::controller_profile(sample);
            // The turn snapshot is as old as the question; an arm or a takeoff earlier in the turn shows on the bridge.
            let live = bridge_get("/state", 2);
            let fresh = live.get("linked").is_some();
            let num = |key: &str, old: Value| if fresh { round2(live.get(key)) } else { round2(Some(&old)) };
            let texts = if fresh { state_texts(&live).lines } else { sample.texts.clone() };
            let mut out = json!({
                "linked": if fresh { live["linked"].as_bool().unwrap_or(false) } else { sample.ok },
                "detail": sample.detail,
                "frame": if sample.frame.is_empty() { book.frame } else { sample.frame.clone() },
                "board": book.board_name,
                "mode": if fresh { live["mode"].as_str().unwrap_or("").to_string() } else { sample.mode.clone() },
                "armed": if fresh { live["armed"].as_bool().unwrap_or(false) } else { sample.armed },
                "roll_deg": num("roll", json!(sample.roll)),
                "pitch_deg": num("pitch", json!(sample.pitch)),
                "yaw_deg": num("yaw", json!(sample.yaw)),
                "alt_m": num("alt", json!(sample.alt)),
                "climb_mps": num("climb", json!(sample.climb)),
                "groundspeed_mps": num("groundspeed", json!(sample.gspd)),
                "throttle_pct": sample.thr_out,
                "attitude_hz": sample.att_hz,
                "status_text": texts.into_iter().take(5).collect::<Vec<_>>(),
                "params_received": sample.params.len(),
                "params_expected": sample.param_count,
                "params_complete": sample.param_count > 0 && sample.param_indices.len() >= sample.param_count as usize,
                "params_saved": book.values.len(),
                "params_saved_at": book.saved_at,
                "controller_key": controller_key,
                "vehicle_comment": vehicle_comment,
                "vehicle_profile": vehicle_profile,
                "sitl": sample.is_simulator(),
                "sensors": stored_sensors(sample),
                "firmware_age": board_firmware_age(sample),
            });
            let mut note = String::from(note!(
                "`linked`: false means a change cannot be sent.",
                "`detail`: the url while the link is up.",
                "`sitl`: true when this link is a simulator; a null `controller_key` is not that signal.",
                "`controller_key`: the id for the vehicle_comment tool.",
                "`vehicle_comment` null: none is stored.",
                "`vehicle_profile` null: the user saved no airframe profile.",
                "`vehicle_profile`: what the user saved about the airframe: props_in (inches), blades, cells, chemistry, cell_v_max and cell_v_min (per cell, only when they differ from the chemistry's usual pair), capacity_mah, weight_g (ready to fly), span_mm (plane wingspan, copter motor-to-motor diagonal, rover or boat length), motors, style (copter), plane_type. A null field means not given.",
                "`firmware_age`: compares the firmware the linked vehicle reports with the latest stable release of its type: series_behind counts the major.minor series between them; newer_than_stable marks a development or beta build.",
            ));
            if !sample.ok && book.saved_at.is_some() {
                note.push_str("No vehicle is on the link: board, frame and params_saved are from the vehicle or simulator linked earlier, which is the vehicle in the question only when the user said so.\n");
            }
            note.push_str(SENSORS_NOTE);
            out["note"] = json!(note);
            out
        }
        "get_param" => {
            let names = param_names(args);
            if names.is_empty() {
                return json!({ "ok": false, "error": "names is required" });
            }
            if let Some(unlinked) = unlinked_params(sample) {
                return unlinked;
            }
            sync_board_firmware(sample);
            let mut out = param_rows(&param_book(sample), &names);
            saved_set_note(sample, &mut out);
            out
        }
        "list_params" => {
            if let Some(unlinked) = unlinked_params(sample) {
                return unlinked;
            }
            sync_board_firmware(sample);
            let book = param_book(sample);
            let glob = args["glob"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let prefix = args["prefix"].as_str().unwrap_or("").trim().to_ascii_uppercase();
            let only_changed = args["off_default"].as_bool().unwrap_or(false);
            let mut rows: Vec<_> = book.values.iter()
                .filter(|(k, _)| match glob {
                    Some(pattern) => crate::http::glob_match(pattern, k),
                    None => k.to_ascii_uppercase().starts_with(&prefix),
                })
                .filter(|(_, seen)| !only_changed || seen.default.is_some_and(|default| off_default(seen.value, default)))
                .collect();
            rows.sort_by(|a, b| a.0.cmp(b.0));
            let total = rows.len();
            let truncated = total > 2_000;
            rows.truncate(2_000);
            // One source for the set; only a mixed set names its cached values.
            let cached: Vec<&String> = rows.iter().filter(|(_, seen)| !seen.live).map(|(k, _)| *k).collect();
            let source = if cached.is_empty() { "live" } else if cached.len() == rows.len() { "cached" } else { "mixed" };
            let params: serde_json::Map<String, Value> = rows.iter().map(|(k, seen)| ((*k).clone(), json!(seen.value))).collect();
            // The defaults of the listed names that are not at their default: the settings someone made on this board.
            let changed: serde_json::Map<String, Value> = rows.iter()
                .filter_map(|(k, seen)| seen.default.filter(|default| off_default(seen.value, *default)).map(|default| ((*k).clone(), json!(default))))
                .collect();
            let defaults_known = rows.iter().any(|(_, seen)| seen.default.is_some());
            let mut out = json!({
                "linked": book.linked,
                "frame": book.frame,
                "count": total,
                "source": source,
                "params": params,
                "note": note!(
                    "`source`: live is the link; cached is the last saved set, saved at saved_at; mixed lists the cached names in cached.",
                    "`hidden`: groups that are off, each by the parameter that turns it on (0 now), with how many names that fit this search the vehicle leaves out of its list because of it.",
                    "`defaults_known`: true means the vehicle reported its defaults: off_default holds the default of each listed name whose value differs from it, and every other listed name is at its default. Sensor ids and calibration values are in it too: a board writes them itself.",
                ),
            });
            // What a search by name does not find because its group is off.
            if !only_changed && glob.map_or(!prefix.is_empty(), |pattern| pattern.chars().any(|c| c != '*')) {
                let mut hidden: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                for name in crate::research::switched_names(&book.frame) {
                    let asked = match glob {
                        Some(pattern) => crate::http::glob_match(pattern, &name),
                        None => name.starts_with(&prefix),
                    };
                    if !asked || book.values.contains_key(&name) {
                        continue;
                    }
                    if let Some((switch, _)) = switch_in_front(&book, &name).filter(|(_, value)| *value == Some(0.0)) {
                        *hidden.entry(switch).or_default() += 1;
                    }
                }
                if !hidden.is_empty() {
                    out["hidden"] = json!(hidden);
                }
            }
            out["defaults_known"] = json!(defaults_known);
            if defaults_known {
                out["off_default"] = json!(changed);
            }
            if source != "live" {
                out["saved_at"] = json!(book.saved_at);
            }
            if source == "mixed" {
                out["cached"] = json!(cached);
            }
            if truncated {
                out["truncated"] = json!(true);
            }
            if !book.board_name.is_empty() {
                out["board"] = json!(book.board_name);
            }
            saved_set_note(sample, &mut out);
            out
        }
        "suggest_next" => suggestions(args),
        "work_plan" => work_plan(args),
        "recent_status" => {
            let n = args["limit"].as_u64().or_else(|| args["n"].as_u64()).unwrap_or(10).clamp(1, 64) as usize;
            // The turn snapshot is as old as the question; the bridge has the lines since.
            let live = bridge_get("/state", 3);
            let lines: Vec<String> = match live.get("texts").and_then(Value::as_array) {
                Some(arr) => arr.iter().filter_map(Value::as_str).take(n).map(String::from).collect(),
                None => sample.texts.iter().take(n).cloned().collect(),
            };
            json!({ "limit": n, "lines": lines })
        }
        "propose_param" | "set_param" => set_param_tool(args, sample, c, chat),
        "list_logs" => list_logs_brief(crate::dflog::list_logs_for_assistant(), args),
        "log_inspect" => log_inspect_tool(args, file),
        "log_params" => log_params_tool(args, file),
        "log_schema" => log_schema_tool(args, file),
        "log_query" => log_query_tool(args, file),
        "log_compute" => {
            let mut out = log_compute_tool(args, file);
            round_floats(&mut out, 6);
            out
        }
        "log_magfit" => log_magfit_tool(args, file),
        "log_filter_review" => log_filter_review_tool(args, file),
        "log_audit" => log_audit_tool(file),
        "log_motor_balance" => log_motor_balance_tool(args, file),
        "board_from_log" => {
            let comment = args["comment"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let mut out = crate::dflog::board_from_log(file, comment, None);
            if out["ok"].as_bool() == Some(true) {
                out["note"] = json!(note!(
                    "`key`: the board's id for board_summary, vehicle_comment, and profile_widget. The board is in the view picker under the saved boards.",
                    "`created`: false means the board was already saved, and only what this call changed is new.",
                    "`params_saved`: counts the log parameters stored as its saved set; params_kept true means a set read from a link was kept instead.",
                ));
            }
            out
        }
        "log_pid_review" => log_pid_review_tool(args, file),
        "show_chart" => crate::dflog::chart(file, args),
        "show_spectrum" => crate::dflog::gyro_picture(file, "spectrum", args),
        "show_spectrogram" => crate::dflog::gyro_picture(file, "spectrogram", args),
        "show_pid_response" => crate::dflog::pid_picture(file, args),
        "show_live" => show_live(args, sample),
        "live_fields" => live_fields(args),
        "live_buffer" => live_buffer(args),
        "param_doc" | "ardupilot_doc" | "source_browser" if vehicle_unnamed(args, sample).is_some() => vehicle_unnamed(args, sample).unwrap_or(Value::Null),
        "param_doc" => {
            sync_board_firmware(sample);
            let names = param_names(args);
            if names.is_empty() {
                json!("<call>\nerror: Pass names: one exact parameter name, or a list of them, at most 40.\n</call>\n")
            } else {
                let blocks: Vec<String> = names.iter().map(|name| {
                    let live = sample.param_defaults.get(&name.trim().to_ascii_uppercase()).filter(|_| sample.ok && args["vehicle"].is_null()).map(|value| (*value, sample.board_name.as_str()));
                    crate::research::param_doc(&doc_frame(args, sample), name, live, args["board"].as_str(), args["firmware"].as_str()).as_str().unwrap_or("").to_string()
                }).collect();
                // What every name shares (the note, the release read) is given once, in the `call` head.
                let text = if blocks.len() == 1 {
                    blocks[0].clone()
                } else {
                    crate::research::join_sections(&[("count".to_string(), blocks.len().to_string())], &blocks)
                };
                json!(text)
            }
        },
        "frame_layout" => crate::frames::frame_layout(args, &sample.params),
        "ardupilot_doc" => crate::research::wiki(
            &doc_frame(args, sample),
            args["query"].as_str().unwrap_or(""),
            args.get("offset").and_then(|v| v.as_u64()).map(|n| n as usize),
        ),
        "web_fetch" => crate::research::web_fetch(args["url"].as_str().unwrap_or("")),
        "source_browser" => {
            sync_board_firmware(sample);
            source_read(&doc_frame(args, sample), args)
        }
        "firmware_catalog" => catalog_brief(args, firmware_call("catalog", args)),
        "firmware_build" => match args["action"].as_str() {
            Some("submit") => {
                audit(c, "firmware build", "submit custom firmware plan", "requested", "agent");
                let submitted = firmware_call("build", args);
                let build_id = submitted["build_id"].as_str().unwrap_or("").to_string();
                if build_id.is_empty() || submitted.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    submitted
                } else {
                    json!({ "build_id": build_id, "submitted": submitted, "build": await_firmware_build(&build_id) })
                }
            }
            Some("status") => {
                let build_id = args["build_id"].as_str().unwrap_or("").to_string();
                if build_id.is_empty() {
                    json!({ "ok": false, "error": "build_id is required" })
                } else {
                    await_firmware_build(&build_id)
                }
            }
            Some("logs") => {
                let build_id = args["build_id"].as_str().unwrap_or("").to_string();
                if build_id.is_empty() {
                    json!({ "ok": false, "error": "build_id is required" })
                } else {
                    let status = firmware_call("build", &json!({ "action": "status", "build_id": build_id }));
                    let state = build_progress_state(&status).unwrap_or("");
                    if !state.is_empty() && !build_finished(state) {
                        let _ = await_firmware_build(&build_id);
                    }
                    firmware_call("build", args)
                }
            }
            Some("plan") => plan_brief(firmware_call("build", args)),
            _ => firmware_call("build", args),
        }
        "board_catalog" => firmware_call("boards", args),
        "board_migration" => {
            let mut out = firmware_call("migrate", args);
            if args["action"] == "settings" && sample.ok && !sample.is_simulator() && !sample.params.is_empty() {
                let complete = sample.param_count > 0 && sample.param_indices.len() >= sample.param_count as usize;
                crate::fc::against_vehicle(&mut out, &sample.params, complete);
            }
            out
        }
        "firmware_library" => library_brief(bridge_get("/firmware-library", 15)),
        "board_list" => {
            let linked = if sample.ok { sample.boot_uid.as_str() } else { "" };
            let mut out = crate::board_sync::boards(linked).unwrap_or_else(|error| json!({ "boards": [], "error": error }));
            out["note"] = json!(note!(
                "`key`: the board's MCU UID, the id for board_summary. linked true is the board on the link now.",
                "`source`: cloud is a board from the user's account that was never linked on this device (read only; its logs and chats are on other devices).",
                "`cloud`: whether a board here is synced with the account.",
                "`params_source`: cloud means the newest saved parameters came from another device.",
                "`comment`: the user's note; its first line is the name.",
                "`profile`: what the user saved about the airframe.",
                "`params`: how many parameters were saved, and params_at when (unix seconds).",
                "`logs`: counts the logs on this computer, and chats the assistant chats about this board.",
                "`last_seen`: unix seconds.",
            ));
            out
        }
        "board_summary" => board_summary_tool(args, sample),
        "vehicle_comment" => {
            let comment = args.get("comment").and_then(|v| v.as_str()).unwrap_or("").trim();
            if comment.chars().count() > 2_000 {
                return json!({ "ok": false, "error": "Comment must contain at most 2000 characters" });
            }
            let key = args.get("controller_key").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
            let Some(key) = key else {
                return json!({ "ok": false, "error": "controller_key is required" });
            };
            if !crate::db::controller_known(key) {
                return json!({ "ok": false, "error": "No board with this controller_key; take `key` from board_list or `controller_key` from vehicle_state" });
            }
            let payload = json!({ "controller_key": key, "comment": comment }).to_string();
            hold_change(c, chat, "comment", "Vehicle comment", None, 0.0, "", &payload)
        }
        "profile_widget" => {
            let key = args.get("controller_key").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
            let Some(key) = key else {
                return json!({ "ok": false, "error": "controller_key is required" });
            };
            if !crate::db::controller_known(key) {
                return json!({ "ok": false, "error": "No board with this controller_key; take `key` from board_list or `controller_key` from vehicle_state" });
            }
            // The card starts from what the model filled in; the user edits it before anything is stored.
            let start = args.get("profile").cloned().unwrap_or_else(|| json!({}));
            let profile = match crate::db::clean_profile(&start) {
                Ok(profile) => profile,
                Err(error) => return json!({ "ok": false, "error": error }),
            };
            let payload = json!({ "controller_key": key, "profile": profile }).to_string();
            hold_change(c, chat, "profile", "Vehicle profile", None, 0.0, "", &payload)
        }
        "firmware_flash" => {
            let action = args["action"].as_str().unwrap_or("");
            // The linked vehicle (a simulator, say) is not the board a DFU plan writes to, so that one is always asked.
            let dfu = args["plan_id"].as_str().is_some_and(crate::fc::plan::is_dfu);
            if action == "start_bootloader" && (dfu || !safe_on_for(c, sample)) {
                return hold_change(c, chat, "flash", "Flash firmware", None, 0.0, "", &args.to_string());
            }
            if action == "start_bootloader" {
                let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
                audit(c, "firmware flash", "start bootloader", "requested", actor);
            }
            let res = bridge_post("/firmware/flash", args, 60);
            if action == "start_bootloader" && !action_failed(&res) {
                // The turn goes on only once the image is written and verified, or the upload failed.
                let end = if chat.is_empty() {
                    follow_flash(args["plan_id"].as_str().unwrap_or(""))
                } else {
                    let payload = args.to_string();
                    let id = open_wait(c, chat, "flash", "Flash firmware", &payload);
                    finish_flash(c, &id, &payload)["result"].take()
                };
                let ok = end["state"] == "written_verified";
                return json!({ "ok": ok, "state": end["state"], "flash": end, "error": if ok { Value::Null } else { end["error"].clone() } });
            }
            res
        }
        "vehicle_logs" => {
            let refresh = args["refresh"].as_bool().unwrap_or(true);
            let limit = args["limit"].as_u64().unwrap_or(30).clamp(1, 500) as usize;
            let value = bridge_get(&format!("/logs?refresh={}", if refresh { 1 } else { 0 }), 20);
            vehicle_logs_brief(value, limit, sample)
        }
        "download_vehicle_log" => {
            let id = args["log_id"].as_u64().unwrap_or(0);
            let size = onboard_log_size(id);
            let force = args["force_download"].as_bool() == Some(true);
            if !force {
                if let Some(local) = crate::dflog::local_copy(id as u32, size) {
                    let mut row = json!({
                        "ok": true,
                        "already": true,
                        "id": local["id"],
                        "file": local["id"],
                        "name": local["name"],
                        "path": local["path"],
                        "bytes": local["bytes"],
                        "note": note!(
                            "This recording is already on this computer. Nothing was transferred. force_download transfers it again, and only when the user asked to download this recording again.",
                            "`file`: the id for the local tools. sha256_16 is the hash of those bytes when the name carries it.",
                        ),
                    });
                    if let Some(obj) = row.as_object_mut() {
                        for key in ["sha256_16", "vehicle", "flight_stamp"] {
                            if let Some(value) = local.get(key).filter(|v| !v.is_null()) {
                                obj.insert(key.to_string(), value.clone());
                            }
                        }
                        insert_vehicle(obj, sample);
                    }
                    return row;
                }
            }
            let timeout = log_download_wait_s(size, args["timeout_s"].as_u64());
            let mut saved = bridge_get(&format!("/logs/download?id={id}&timeout_s={timeout}&turn={}", turn_gen()), timeout + 15);
            // No such log: the bridge read the list again and sent it; it reads as vehicle_logs does.
            if saved.get("error").is_some() && saved.get("logs").is_some_and(Value::is_array) {
                return vehicle_logs_brief(saved, 30, sample);
            }
            if let Some(obj) = saved.as_object_mut() {
                insert_vehicle(obj, sample);
                if let Some(path) = obj.get("path").and_then(|v| v.as_str()).map(str::to_string) {
                    if let Some(file) = crate::dflog::relative_log_id(&path) {
                        obj.insert("file".into(), json!(file));
                        if let Some(parts) = crate::dflog::stored_name_parts(&file).as_object().cloned() {
                            for (key, value) in parts {
                                obj.entry(key).or_insert(value);
                            }
                        }
                        let reading = "`file`: the id for the local tools. sha256_16 is the hash of the file contents when the name carries it. vehicle is the directory. flight_stamp is the time in that name.";
                        let note = match obj.get("note").and_then(|v| v.as_str()) {
                            Some(have) => crate::outline::add_line(have, reading),
                            None => reading.to_string(),
                        };
                        obj.insert("note".into(), json!(note));
                    }
                }
            }
            saved
        }
        "erase_vehicle_logs" => {
            if args["confirm"].as_bool() != Some(true) {
                return json!({ "ok": false, "error": "Erasing DataFlash logs is permanent; pass confirm true" });
            }
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "erase_logs", "Erase on-board logs", None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, "erase logs", "confirm true", "requested", actor);
            let res = bridge_post("/logs/erase", &json!({"confirm": true}), 15);
            if !action_failed(&res) {
                record_applied_change(c, chat, "erase_logs", "Erase on-board logs", None, 0.0, "", "");
            }
            res
        }
        "diagnostics" => {
            if args["refresh"].as_bool().unwrap_or(false) {
                bridge_post("/cmd", &json!({"op": "diagnostics"}), 8);
            }
            diagnostics_brief(&bridge_get("/diagnostics", 15))
        }
        "connect" => match connect_url(args) {
            Ok(url) => {
                let state = bridge_get("/state", 3);
                if connect_already_up(&state, &url, now_f64()) {
                    return already_up_result(&state);
                }
                let live = crate::http::live_sample().unwrap_or_else(|| sample.clone());
                if url == crate::sitl::LINK && !live.sitl_running {
                    return json!({ "ok": false, "error": "No simulator is running; this is its address. sitl_start starts one and links it." });
                }
                if !safe_on_for(c, sample) {
                    return hold_change(c, chat, "connect", "Connect", None, 0.0, "", &url);
                }
                let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
                audit(c, "connect", &url, "requested", actor);
                let res = run_link_wait(c, chat, "connect", "Connect", &url);
                if res.get("status").and_then(|v| v.as_str()) == Some("applied") {
                    record_applied_change(c, chat, "connect", "Connect", None, 0.0, "", &url);
                }
                res
            }
            Err(error) => json!({ "ok": false, "error": error }),
        },
        "set_mode" => {
            let mode = args["mode"].as_str().unwrap_or("").trim();
            if mode.is_empty() {
                return json!({ "ok": false, "error": "mode is required" });
            }
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "mode", mode, None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, &format!("mode {mode}"), "assistant mode", "requested", actor);
            let res = bridge_post("/cmd", &json!({"op": "mode", "mode": mode}), 15);
            if !action_failed(&res) {
                record_applied_change(c, chat, "mode", mode, None, 0.0, "", "");
            }
            res
        }
        "arm" => {
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "arm", "Arm", None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, "arm", "assistant arm", "requested", actor);
            let before = state_texts(&bridge_get("/state", 2));
            let res = bridge_post("/cmd", &json!({"op": "arm", "on": true}), 8);
            if action_failed(&res) {
                return json!({ "ok": false, "error": error_text(&res) });
            }
            let start = std::time::Instant::now();
            let mut armed = false;
            let mut latest_texts = Vec::new();
            let mut tries = 1;
            // The turn's sample can predate a simulator this same turn started.
            let simulator = sample.is_simulator() || crate::http::live_sample().is_some_and(|s| s.is_simulator());
            loop {
                let attempt = std::time::Instant::now();
                while attempt.elapsed() < std::time::Duration::from_millis(1800) {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    let cur = bridge_get("/state", 2);
                    latest_texts = new_lines(&before, &state_texts(&cur), 5);
                    if cur.get("armed").and_then(Value::as_bool) == Some(true) {
                        armed = true;
                        break;
                    }
                }
                // A simulator that has just started refuses until its EKF has a home; that passes on its own.
                if armed || !simulator || !arm_warming_up(&latest_texts) || start.elapsed() > std::time::Duration::from_secs(60) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
                let res = bridge_post("/cmd", &json!({"op": "arm", "on": true}), 8);
                if action_failed(&res) {
                    break;
                }
                tries += 1;
            }
            if armed {
                record_applied_change(c, chat, "arm", "Arm", None, 0.0, "", "");
                let mut out = json!({
                    "ok": true,
                    "armed": true,
                    "status": "applied",
                    "status_text": latest_texts,
                });
                if tries > 1 {
                    out["attempts"] = json!(tries);
                }
                out
            } else {
                json!({
                    "ok": false,
                    "armed": false,
                    "status": "failed",
                    "error": "Autopilot rejected arming. Vehicle is still disarmed.",
                    "status_text": latest_texts,
                    "tip": "Check pre-arm warnings in status_text. If the throttle is too high or not neutral, set rc_stick(preset: \"zero_throttle\") before arming.",
                })
            }
        }
        "disarm" => {
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "disarm", "Disarm", None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, "disarm", "assistant disarm", "requested", actor);
            let before = state_texts(&bridge_get("/state", 2));
            let res = bridge_post("/cmd", &json!({"op": "arm", "on": false}), 8);
            if action_failed(&res) {
                return json!({ "ok": false, "error": error_text(&res) });
            }
            let start = std::time::Instant::now();
            let mut disarmed = false;
            let mut latest_texts = Vec::new();
            while start.elapsed() < std::time::Duration::from_millis(1800) {
                std::thread::sleep(std::time::Duration::from_millis(150));
                let cur = bridge_get("/state", 2);
                latest_texts = new_lines(&before, &state_texts(&cur), 5);
                if cur.get("armed").and_then(Value::as_bool) == Some(false) {
                    disarmed = true;
                    break;
                }
            }
            if disarmed {
                record_applied_change(c, chat, "disarm", "Disarm", None, 0.0, "", "");
                json!({
                    "ok": true,
                    "armed": false,
                    "status": "applied",
                    "status_text": latest_texts,
                })
            } else {
                json!({
                    "ok": false,
                    "armed": true,
                    "status": "failed",
                    "error": "Autopilot rejected disarming.",
                    "status_text": latest_texts,
                })
            }
        }
        "reboot" => {
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "reboot", "Reboot", None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, "reboot", "assistant reboot", "requested", actor);
            let res = run_link_wait(c, chat, "reboot", "Reboot", "");
            if res.get("status").and_then(|v| v.as_str()) == Some("applied") {
                record_applied_change(c, chat, "reboot", "Reboot", None, 0.0, "", "");
            }
            res
        }
        "disconnect" => {
            if !safe_on_for(c, sample) {
                return hold_change(c, chat, "disconnect", "Disconnect", None, 0.0, "", "");
            }
            let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
            audit(c, "disconnect", "assistant disconnect", "requested", actor);
            let sim_up = crate::http::live_sample().unwrap_or_else(|| sample.clone()).sitl_running;
            let mut res = run_link_wait(c, chat, "disconnect", "Disconnect", "");
            if res.get("status").and_then(|v| v.as_str()) == Some("applied") {
                record_applied_change(c, chat, "disconnect", "Disconnect", None, 0.0, "", "");
                if sim_up && sitl_exited_after_link(std::time::Duration::from_secs(4)) {
                    res["simulator"] = json!("exited");
                    res["note"] = json!("ArduPilot's Windows simulator exits when its SERIAL0 link closes, so the simulator stopped with this link. sitl_start starts it again.");
                }
            }
            res
        },
        "script_list" => bridge_get("/scripts", 15),
        "script_read" => {
            let name = args["name"].as_str().unwrap_or("").trim();
            if name.is_empty() {
                return json!({ "ok": false, "error": "name is required" });
            }
            bridge_get(&format!("/scripts/file?name={}", url_query(name)), 20)
        }
        "script_write" | "script_delete" | "script_restart" => script_change_tool(name, args, sample, c, chat),
        "file_list" => bridge_get(&format!("/files?path={}", url_query(args["path"].as_str().unwrap_or("/"))), 25),
        "file_read" => file_read_tool(args),
        "file_write" | "file_delete" => file_change_tool(name, args, sample, c, chat),
        "crash_dump" => crate::crashdump::tool(),
        "mission_read" => mission_read_tool(sample),
        "mission_edit" => mission_edit_tool(args, sample, c, chat),
        "wizard_widget" => wizard_widget(args, sample, c, chat),
        "mav_command" => mav_command_tool(args, sample, c, chat),
        "wait" => wait_tool(args, c, chat),
        "rc_stick" => rc_stick_tool(args, sample, c, chat),
        "health" => bridge_get("/health", 8),
        "setup_status" => setup_status(args["section"].as_str().unwrap_or(""), sample),
        "sitl_status" => sitl_status_tool(args),
        "sitl_start" => sitl_start_tool(args, sample, tx),
        "sitl_stop" => sitl_stop_tool(tx),
        _ => json!({ "error": "unknown tool" }),
    }
}

/// The Setup tab's own verdicts, published by the app whenever they change. The rules live in the app;
/// this keeps the last copy so the chat and the screen give one answer.
static SETUP_STATUS: LazyLock<Mutex<Option<(Value, i64)>>> = LazyLock::new(|| Mutex::new(None));

fn publish_setup_status(body: &Value) -> Result<Value, (u16, String)> {
    if !body["steps"].is_array() {
        return Err((400, "steps required".into()));
    }
    if let Ok(mut slot) = SETUP_STATUS.lock() {
        *slot = Some((body.clone(), now()));
    }
    Ok(json!({ "ok": true }))
}

const SENSORS_NOTE: &str = note!(
    "`sensors`: the list on the Hardware page of Setup. Each row: kind, n (instance), name (chip from the device id, or the driver the TYPE parameter names), where (bus and address, or serial port), source (found: the firmware probed it at boot and saved its device id; set: a TYPE parameter tells the firmware to look for it), param (the parameter the row comes from), health (ok and bad from SYS_STATUS; missing: set but the vehicle does not report it; off: turned off in parameters; unknown: no SYS_STATUS flag for this kind), notes. SYS_STATUS has one flag per kind, so every row of a kind has the same health. Rangefinders, optical flow and similar sensors are probed only when their TYPE is set, and only at boot. absent lists the usual kinds with no row: nothing found and nothing set.",
    "`sensors` null: no vehicle is linked or the app has not published it.",
);

/// The sensor list the app last published with the Setup state.
fn stored_sensors(sample: &Sample) -> Value {
    if !sample.ok {
        return Value::Null;
    }
    SETUP_STATUS.lock().ok().and_then(|slot| slot.as_ref().map(|(status, _)| status["sensors"].clone())).unwrap_or(Value::Null)
}

/// The app's window posts the Setup verdicts every 20 s (SetupStatusFeed); an older copy is from a closed or sleeping window.
const SETUP_STALE_S: i64 = 60;
const SETUP_STALE_NOTE: &str = "`age_s`: the app's window has not published for this long, so the state, reason and prearm are as they were then, before any later change; params are the values on the link now.\n";

fn setup_status(section: &str, sample: &Sample) -> Value {
    let stored = SETUP_STATUS.lock().ok().and_then(|slot| slot.clone());
    let Some((status, at)) = stored else {
        return json!({ "ok": false, "error": "The app has not published a setup state yet." });
    };
    if !sample.ok {
        return json!({ "ok": false, "linked": false, "error": "No vehicle is linked." });
    }
    let age_s = now() - at;
    let steps = status["steps"].as_array().cloned().unwrap_or_default();
    let section = section.trim();
    if section.is_empty() || section == "overview" {
        let lines: Vec<Value> = steps.iter().map(|step| json!({
            "id": step["id"],
            "title": step["title"],
            "group": step["group"],
            "state": step["state"],
            "reason": step["reason"],
            "optional": step["optional"],
            "prearm": step["prearm"],
            "wizard": step["wizard"],
        })).collect();
        return json!({
            "vehicle": status["vehicle"],
            "ready_to_arm": status["ready_to_arm"],
            "armed": sample.armed,
            "done": status["done"],
            "required": status["required"],
            "prearm": status["prearm"],
            "hidden": status["hidden"],
            "steps": lines,
            "sensors": status["sensors"],
            "age_s": age_s,
            "note": format!("{}{}{SENSORS_NOTE}", note!(
                "`state`: done, warn (needs attention), fail (a current PreArm line blocks arming), todo, or opt (optional, not counted). reason is the text the Setup list shows.",
                "`prearm`: ArduPilot's own text; the step it sits on is the app's match by keyword.",
                "`ready_to_arm`: ready, failing, armed, or unknown (no report yet).",
                "`hidden`: these steps have no parameters on this firmware.",
            ), if age_s > SETUP_STALE_S { SETUP_STALE_NOTE } else { "" }),
        });
    }
    if section == "hardware" {
        return json!({
            "id": "hardware",
            "title": "Hardware",
            "sensors": status["sensors"],
            "age_s": age_s,
            "note": format!("The Hardware page lists the sensors, the board memory read from its hwdef.dat, and its README.\n{SENSORS_NOTE}"),
        });
    }
    let Some(step) = steps.iter().find(|step| step["id"].as_str() == Some(section)) else {
        let ids: Vec<&str> = steps.iter().filter_map(|step| step["id"].as_str()).collect();
        return json!({ "ok": false, "error": format!("No step `{section}`."), "steps": ids });
    };
    let mut names: Vec<String> = step["params"].as_array().map(|list| list.iter().filter_map(|name| name.as_str().map(str::to_string)).collect()).unwrap_or_default();
    // Three parameters an element on four screens is too many to list: the screens are given as a layout.
    let screens = (section == "osd").then(|| osd_screens(&sample.params));
    if screens.is_some() {
        names = sample.params.keys().filter(|name| name.starts_with("OSD_")).cloned().collect();
        names.sort();
    }
    let params: serde_json::Map<String, Value> = names.iter().map(|name| (name.clone(), sample.params.get(name).map(|v| json!(v)).unwrap_or(Value::Null))).collect();
    let downloaded = sample.param_count > 0 && sample.param_indices.len() >= sample.param_count as usize;
    let mut note = String::from(note!(
        "`params`: the names this step reads, with the value on the link now; null means it has not arrived. At most 160 names are listed; list_params finds the rest.",
        "`wizard`: the wizard_widget id for this step.",
    ));
    if age_s > SETUP_STALE_S {
        note.push_str(SETUP_STALE_NOTE);
    }
    if !downloaded {
        note.push_str("`params_complete`: false means the parameter download is still running, so a step can list fewer names than it reads.\n");
    }
    if screens.is_some() {
        note.push_str("`params`: here the shared `OSD_*` settings.\n`screens`: each display screen: `shown` maps an element to its [X, Y] character cell from the top left, `not_shown` lists the elements this board has but does not draw. The parameters of element E on screen n are `OSDn_E_EN`, `OSDn_E_X` and `OSDn_E_Y`. ArduPilot hides the elements of a screen that is off (`OSDn_ENABLE` 0), and every other OSD parameter while `OSD_TYPE` is 0, so their absence then does not mean the firmware lacks them. `ARMING`, `BATTBAR`, `CELLVOLT`, `CRSSHAIR`, `HOMEDIR`, `HOMEDIST` and `POWER` are drawn only by `OSD_TYPE` 3 (MSP), whatever `_EN` says.\n");
    }
    let mut out = json!({
        "id": step["id"],
        "title": step["title"],
        "group": step["group"],
        "state": step["state"],
        "reason": step["reason"],
        "optional": step["optional"],
        "prearm": step["prearm"],
        "wizard": step["wizard"],
        "params": params,
        "params_complete": downloaded,
        "age_s": age_s,
        "note": note,
    });
    if let Some(screens) = screens {
        out["screens"] = screens;
    }
    out
}

/// The display screens (1 to 4; 5 and 6 edit parameters) as the board's parameters describe them.
/// Any `OSDn_<NAME>_EN` with `_X` and `_Y` is an element, as in `src/lib/osd.ts`.
pub(crate) fn osd_screens(params: &std::collections::HashMap<String, f64>) -> Value {
    let mut out = Vec::new();
    for n in 1..=4 {
        let head = format!("OSD{n}_");
        let Some(on) = params.get(&format!("{head}ENABLE")) else { continue };
        let mut names: Vec<&str> = params.keys().filter_map(|name| name.strip_prefix(&head)?.strip_suffix("_EN")).collect();
        names.sort_unstable();
        let mut shown = serde_json::Map::new();
        let mut not_shown = Vec::new();
        for name in names {
            let (Some(x), Some(y)) = (params.get(&format!("{head}{name}_X")), params.get(&format!("{head}{name}_Y"))) else { continue };
            if params.get(&format!("{head}{name}_EN")).is_some_and(|v| *v != 0.0) {
                shown.insert(name.to_string(), json!([*x as i64, *y as i64]));
            } else {
                not_shown.push(name);
            }
        }
        out.push(json!({ "screen": n, "on": *on != 0.0, "text_resolution": params.get(&format!("{head}TXT_RES")), "shown": shown, "not_shown": not_shown }));
    }
    json!(out)
}

fn arg_strings(args: &Value, plural: &str, single: &str, limit: usize) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(list) = args.get(plural).and_then(Value::as_array) {
        for item in list {
            if let Some(name) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                names.push(name.to_string());
            }
        }
    }
    if names.is_empty() {
        if let Some(name) = args[single].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            names.push(name.to_string());
        }
    }
    names.truncate(limit);
    names
}

/// One board from the database: note, profile, saved parameters (all, filtered, or only those
/// that differ from the board on the link) and its logs on this computer.
fn board_summary_tool(args: &Value, sample: &Sample) -> Value {
    let key = args["key"].as_str().unwrap_or("").trim();
    if key.is_empty() {
        return json!({ "ok": false, "error": "key is required; take it from board_list" });
    }
    let linked = if sample.ok { sample.boot_uid.as_str() } else { "" };
    let boards = crate::board_sync::boards(linked).unwrap_or_else(|_| json!({ "boards": [] }));
    let Some(board) = boards["boards"].as_array().and_then(|rows| rows.iter().find(|row| row["key"] == key)).cloned() else {
        return json!({ "ok": false, "error": "No board with this key; take it from board_list" });
    };
    let saved = crate::board_sync::board_params(key).unwrap_or_else(|_| json!({ "params": {} }));
    let empty = serde_json::Map::new();
    let values = saved["params"].as_object().unwrap_or(&empty);
    let glob = args["glob"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let prefix = args["prefix"].as_str().unwrap_or("").trim().to_ascii_uppercase();
    let wanted = |name: &str| match glob {
        Some(pattern) => crate::http::glob_match(pattern, name),
        None => name.to_ascii_uppercase().starts_with(&prefix),
    };
    let compare = args["compare"].as_bool().unwrap_or(false);
    let mut rows: Vec<Value> = Vec::new();
    if compare {
        let book = param_book(sample);
        let mut names: Vec<&String> = values.keys().chain(book.values.keys()).collect();
        names.sort();
        names.dedup();
        for name in names {
            if !wanted(name) {
                continue;
            }
            let there = values.get(name).and_then(Value::as_f64);
            let here = book.values.get(name).map(|seen| seen.value);
            let same = matches!((there, here), (Some(a), Some(b)) if (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0));
            if !same {
                rows.push(json!({ "name": name, "saved": there, "linked": here }));
            }
        }
    } else {
        let mut names: Vec<&String> = values.keys().filter(|name| wanted(name)).collect();
        names.sort();
        rows = names.into_iter().map(|name| json!({ "name": name, "value": values[name] })).collect();
    }
    let total = rows.len();
    rows.truncate(2_000);
    let logs: Vec<Value> = crate::dflog::local_logs()["logs"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter(|log| log["vehicle"] == key)
                .take(20)
                .map(|log| json!({ "id": log["id"], "saved_at": log["saved_at"], "flight_utc": log["flight_utc"], "bytes": log["bytes"], "note": log["note"] }))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "board": board,
        "params_saved_at": saved["saved_at"],
        "params_source": saved["source"],
        "compare": compare,
        "linked_board": linked,
        "count": total,
        "truncated": total > 2_000,
        "params": rows,
        "logs": logs,
        "note": note!(
            "`params`: the values saved when this board was last linked, not live values. A change to the board on the link goes through set_param, vehicle_comment, or profile_widget.",
            "`params_source`: cloud means they were saved on another device and came through the user's account.",
            "`compare`: each row has saved (this board) and linked (the board on the link now); null means that board has no such parameter. With no board on the link, linked is the last saved set of the link.",
            "`logs`: the newest 20 on this computer; id goes to the log tools.",
        ),
    })
}

fn log_inspect_tool(args: &Value, file: &str) -> Value {
    let files = arg_strings(args, "files", "file", 4);
    let files = if files.is_empty() && !file.is_empty() { vec![file.to_string()] } else { files };
    if files.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    if files.len() == 1 {
        return crate::dflog::inspect(&files[0]);
    }
    let logs: Vec<Value> = files.iter().map(|id| crate::dflog::inspect(id)).collect();
    json!({ "ok": true, "count": logs.len(), "logs": logs })
}

fn log_params_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let names = arg_strings(args, "names", "name", 40);
    if let Some(other) = args["compare"].as_str().map(str::trim).filter(|other| !other.is_empty()) {
        return crate::dflog::log_params_between(file, other, &names);
    }
    crate::dflog::log_params(file, &names, args["off_default"].as_bool().unwrap_or(false))
}

fn with_log_hash(file: &str, mut value: Value) -> Value {
    let Some(hash) = crate::dflog::file_hash(file) else { return value };
    if let Some(obj) = value.as_object_mut() {
        obj.entry("sha256_16").or_insert(json!(hash));
    }
    value
}

fn log_schema_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. Use an id from list_logs." });
    }
    let messages = arg_strings(args, "messages", "message", 12);
    if messages.is_empty() {
        return crate::dflog::schema(file, "");
    }
    if messages.len() == 1 {
        return with_log_hash(file, crate::dflog::schema(file, &messages[0]));
    }
    let schemas: Vec<Value> = messages.iter().map(|message| crate::dflog::schema(file, message)).collect();
    with_log_hash(file, json!({ "ok": true, "file": file, "count": schemas.len(), "schemas": schemas }))
}

fn log_query_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. Use an id from list_logs." });
    }
    if let Some(list) = args.get("queries").and_then(Value::as_array) {
        if list.is_empty() {
            return json!({ "ok": false, "error": "queries is empty. Each item needs message." });
        }
        if list.len() > 16 {
            return json!({ "ok": false, "error": "at most 16 queries in one call." });
        }
        let results: Vec<Value> = list.iter().map(|item| {
            crate::dflog::query(
                file,
                item["message"].as_str().unwrap_or(""),
                item["start_us"].as_u64(),
                item["end_us"].as_u64(),
                item["cursor"].as_u64().unwrap_or(0),
                item["limit"].as_u64().unwrap_or(50),
            )
        }).collect();
        return with_log_hash(file, json!({ "ok": true, "file": file, "count": results.len(), "results": results }));
    }
    with_log_hash(file, crate::dflog::query(
        file,
        args["message"].as_str().unwrap_or(""),
        args["start_us"].as_u64(),
        args["end_us"].as_u64(),
        args["cursor"].as_u64().unwrap_or(0),
        args["limit"].as_u64().unwrap_or(50),
    ))
}

fn note_interval(obj: &mut serde_json::Map<String, Value>) {
    if obj.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return;
    }
    let Some(note) = obj.get("note").and_then(|v| v.as_str()) else { return };
    if note.contains("does not describe one of those stretches") {
        return;
    }
    let note = crate::outline::add_line(note, "Every number is the interval of this job. Time outside start_us and end_us is not in the number. An interval that contains more than one mode stretch does not describe one of those stretches.");
    obj.insert("note".into(), json!(note));
}

fn log_compute_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    if let Some(list) = args.get("jobs").and_then(Value::as_array) {
        if list.is_empty() {
            return json!({ "ok": false, "error": "jobs is empty. Each item needs message, field, and op." });
        }
        if list.len() > 16 {
            return json!({ "ok": false, "error": "at most 16 jobs in one call." });
        }
        let batch = list.len() > 1;
        let mut seen_ops = HashSet::new();
        let results: Vec<Value> = list.iter().map(|item| {
            let message = item["message"].as_str().unwrap_or("");
            let field = item["field"].as_str().unwrap_or("");
            let op = item["op"].as_str().unwrap_or("");
            let mut value = crate::dflog::compute_in(
                file,
                message,
                field,
                op,
                item["start_us"].as_u64().or_else(|| args["start_us"].as_u64()),
                item["end_us"].as_u64().or_else(|| args["end_us"].as_u64()),
                item["instance"].as_u64(),
            );
            if let Some(obj) = value.as_object_mut() {
                obj.insert("message".into(), json!(message));
                obj.insert("field".into(), json!(field));
                note_interval(obj);
                if batch && !seen_ops.insert(op.to_ascii_lowercase()) {
                    obj.remove("note");
                }
            }
            value
        }).collect();
        return with_log_hash(file, json!({ "ok": true, "file": file, "count": results.len(), "results": results }));
    }
    let mut value = crate::dflog::compute_in(
        file,
        args["message"].as_str().unwrap_or(""),
        args["field"].as_str().unwrap_or(""),
        args["op"].as_str().unwrap_or(""),
        args["start_us"].as_u64(),
        args["end_us"].as_u64(),
        args["instance"].as_u64(),
    );
    if let Some(obj) = value.as_object_mut() {
        note_interval(obj);
    }
    with_log_hash(file, value)
}

fn log_magfit_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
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

    let run = || crate::dflog::magfit(
        file,
        compass,
        fit_type,
        motor_comp,
        check_orientation,
        start_us,
        end_us,
        lat,
        lon,
    );
    // The Logs table runs MAGFit with its defaults; that call is answered from the cache.
    let defaults = compass.is_none_or(|c| c == 1)
        && fit_type.is_none_or(|f| f == "iron")
        && motor_comp.is_none_or(|m| m == "none")
        && check_orientation.is_none_or(|c| c)
        && lat.is_none()
        && lon.is_none();
    let val = if defaults { crate::dflog::cached_tool(file, "log_magfit", None, start_us, end_us, run) } else { run() };
    with_log_hash(file, val)
}

fn log_filter_review_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let start_us = args.get("start_us").and_then(|v| v.as_u64());
    let end_us = args.get("end_us").and_then(|v| v.as_u64());
    let val = crate::dflog::cached_tool(file, "log_filter_review", None, start_us, end_us, || crate::dflog::filter_review(file, start_us, end_us));
    with_log_hash(file, val)
}

fn log_audit_tool(file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let val = crate::dflog::cached_tool(file, "log_audit", None, None, None, || crate::dflog::audit(file));
    with_log_hash(file, val)
}

fn log_motor_balance_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let start_us = args.get("start_us").and_then(|v| v.as_u64());
    let end_us = args.get("end_us").and_then(|v| v.as_u64());
    let val = crate::dflog::cached_tool(file, "log_motor_balance", None, start_us, end_us, || crate::dflog::motor_balance(file, start_us, end_us));
    with_log_hash(file, val)
}

fn log_pid_review_tool(args: &Value, file: &str) -> Value {
    if file.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let axis = args.get("axis").and_then(|v| v.as_str());
    let start_us = args.get("start_us").and_then(|v| v.as_u64());
    let end_us = args.get("end_us").and_then(|v| v.as_u64());
    // With no axis the review reads the first loop of the vehicle: roll, or a rover's steering.
    let axis = axis.map(str::to_ascii_lowercase).filter(|axis| !axis.is_empty());
    let axis = axis.as_deref();
    let val = crate::dflog::cached_tool(file, "log_pid_review", axis, start_us, end_us, || crate::dflog::pid_review(file, axis, start_us, end_us));
    with_log_hash(file, val)
}

const LIVE_CHARTS: usize = 5;
const LIVE_LINES: usize = 8;

/// The bridge's `/diagnostics` for the model: the same facts, each once. The raw reply repeats the telemetry inside
/// `state`, keeps every STATUSTEXT and COMMAND_ACK with link bookkeeping, and spells sensor masks in full.
/// The firmware the docs and source lookups follow: the vehicle on the link, or none (then the latest stable release).
/// The linked vehicle's firmware against the latest stable release; null with no vehicle or no version.
fn board_firmware_age(sample: &Sample) -> Value {
    if !sample.ok {
        return Value::Null;
    }
    let sw = sample.telemetry.get("AUTOPILOT_VERSION").and_then(|v| v["data"]["flight_sw_version"].as_u64()).unwrap_or(0) as u32;
    if sw == 0 {
        return Value::Null;
    }
    let version = ((sw >> 24) & 0xff, (sw >> 16) & 0xff, (sw >> 8) & 0xff);
    crate::research::firmware_age(&sample.frame, version).unwrap_or(Value::Null)
}

fn sync_board_firmware(sample: &Sample) {
    let version = sample.telemetry.get("AUTOPILOT_VERSION").and_then(|v| v["data"]["flight_sw_version"].as_u64()).unwrap_or(0);
    crate::research::note_board_firmware(&sample.frame, if sample.ok { version as u32 } else { 0 });
}

fn diagnostics_brief(raw: &Value) -> Value {
    if raw.get("state").is_none() {
        return raw.clone();
    }
    let state = &raw["state"];
    let tel = &raw["telemetry"];
    let short = |s: &str| s.trim().trim_start_matches("MAV_SYS_STATUS_SENSOR_").trim_start_matches("MAV_SYS_STATUS_").trim_start_matches("EKF_").to_string();
    let mask = |v: &Value| -> Vec<String> { v.as_str().unwrap_or("").split('|').map(short).filter(|s| !s.is_empty()).collect() };
    let mut out = json!({
        "link": {
            "linked": state["ok"], "detail": state["detail"], "mode": state["mode"], "armed": state["armed"],
            "frame": state["frame"], "attitude_hz": state["att_hz"], "simulator": state["simulator"],
        },
        "params": raw["params"],
    });
    let ver = &tel["AUTOPILOT_VERSION"]["data"];
    if let Some(v) = ver["flight_sw_version"].as_u64().filter(|v| *v > 0) {
        let kind = match v & 0xff { 0 => "dev", 64 => "alpha", 128 => "beta", 192 => "rc", 255 => "official", _ => "" };
        let git: String = ver["flight_custom_version"].as_array().map(|a| a.iter().filter_map(|b| b.as_u64()).filter(|b| *b > 0).map(|b| b as u8 as char).collect()).unwrap_or_default();
        out["firmware"] = json!({ "version": format!("{}.{}.{}", (v >> 24) & 0xff, (v >> 16) & 0xff, (v >> 8) & 0xff), "type": kind, "git": git, "board_version": ver["board_version"] });
    }
    let sys = &tel["SYS_STATUS"]["data"];
    if sys.is_object() {
        let present = mask(&sys["onboard_control_sensors_present"]);
        let enabled = mask(&sys["onboard_control_sensors_enabled"]);
        let health = mask(&sys["onboard_control_sensors_health"]);
        let unhealthy: Vec<&String> = present.iter().filter(|s| enabled.contains(s) && !health.contains(s)).collect();
        let off: Vec<&String> = present.iter().filter(|s| !enabled.contains(s)).collect();
        out["sensors"] = json!({ "present": present, "unhealthy": unhealthy, "not_enabled": off });
        let mv = sys["voltage_battery"].as_i64().unwrap_or(0);
        let ca = sys["current_battery"].as_i64().unwrap_or(-1);
        out["battery"] = json!({
            "voltage_v": if mv > 0 && mv != 65535 { json!(mv as f64 / 1000.0) } else { Value::Null },
            "current_a": if ca >= 0 { json!(ca as f64 / 100.0) } else { Value::Null },
            "remaining_pct": if sys["battery_remaining"].as_i64().unwrap_or(-1) >= 0 { sys["battery_remaining"].clone() } else { Value::Null },
        });
        out["comm"] = json!({ "load_pct": sys["load"].as_f64().map(|l| l / 10.0), "drop_rate_pct": sys["drop_rate_comm"].as_f64().map(|d| d / 100.0), "errors": sys["errors_comm"] });
    }
    let ekf = &tel["EKF_STATUS_REPORT"]["data"];
    if ekf.is_object() {
        let round = |v: &Value| v.as_f64().map(|x| (x * 10_000.0).round() / 10_000.0);
        out["ekf"] = json!({
            "flags": mask(&ekf["flags"]),
            "velocity_variance": round(&ekf["velocity_variance"]), "pos_horiz_variance": round(&ekf["pos_horiz_variance"]),
            "pos_vert_variance": round(&ekf["pos_vert_variance"]), "compass_variance": round(&ekf["compass_variance"]),
            "terrain_alt_variance": round(&ekf["terrain_alt_variance"]),
        });
    }
    // Each status line once, newest first, with how often it came; command ACKs counted per command and result.
    let mut texts: Vec<(String, String, u32)> = Vec::new();
    let mut acks: Vec<(String, String, u32)> = Vec::new();
    for e in raw["events"].as_array().into_iter().flatten() {
        let d = &e["data"];
        match e["message"].as_str() {
            Some("STATUSTEXT") => {
                let text = d["text"].as_str().unwrap_or("").to_string();
                let sev = d["severity"].as_str().unwrap_or("").trim_start_matches("MAV_SEVERITY_").to_string();
                match texts.iter_mut().find(|(t, _, _)| *t == text) { Some(row) => row.2 += 1, None => texts.push((text, sev, 1)) }
            }
            Some("COMMAND_ACK") => {
                let cmd = d["command"].as_str().unwrap_or("").trim_start_matches("MAV_CMD_").to_string();
                let res = d["result"].as_str().unwrap_or("").trim_start_matches("MAV_RESULT_").to_string();
                match acks.iter_mut().find(|(c, r, _)| *c == cmd && *r == res) { Some(row) => row.2 += 1, None => acks.push((cmd, res, 1)) }
            }
            _ => {}
        }
    }
    texts.truncate(30);
    out["status_text"] = json!(texts.iter().map(|(t, s, n)| if *n > 1 { json!({ "text": t, "severity": s, "times": n }) } else { json!({ "text": t, "severity": s }) }).collect::<Vec<_>>());
    out["command_acks"] = json!(acks.iter().map(|(c, r, n)| json!({ "command": c, "result": r, "times": n })).collect::<Vec<_>>());
    out
}

fn live_fields(_args: &Value) -> Value {
    crate::link::live_catalog()
}

fn live_buffer(args: &Value) -> Value {
    let names = match args.get("lines").and_then(|v| v.as_array()) {
        Some(rows) => rows.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>(),
        None => args.get("line").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]).unwrap_or_default(),
    };
    if names.is_empty() {
        return json!({ "ok": false, "error": "Pass lines, at most 8 live field ids." });
    }
    if names.len() > LIVE_LINES {
        return json!({ "ok": false, "error": "At most 8 lines." });
    }
    let seconds = args.get("seconds").and_then(|v| v.as_f64()).unwrap_or(8.0);
    crate::link::query_live(&names, seconds)
}

fn show_live(args: &Value, sample: &Sample) -> Value {
    let Some(charts) = args.get("charts").and_then(|v| v.as_array()) else {
        return json!({ "ok": false, "error": "Pass charts. At most 5. Each chart has a title and lines." });
    };
    if charts.is_empty() {
        return json!({ "ok": false, "error": "Pass charts. At most 5. Each chart has a title and lines." });
    }
    if charts.len() > LIVE_CHARTS {
        return json!({ "ok": false, "error": "At most 5 charts." });
    }
    let book = param_book(sample);
    let mut drawn = Vec::new();
    let mut missing = Vec::new();
    for chart in charts {
        let Some(lines) = chart.get("lines").and_then(|v| v.as_array()) else {
            return json!({ "ok": false, "error": "Each chart needs lines." });
        };
        if lines.is_empty() {
            return json!({ "ok": false, "error": "Each chart needs lines." });
        }
        if lines.len() > LIVE_LINES {
            return json!({ "ok": false, "error": "At most 8 lines on one chart." });
        }
        let title = chart.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
        let mut kept = Vec::new();
        let mut seen = HashSet::new();
        for line in lines {
            let Some(raw) = line.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                missing.push("(not a name)".to_string());
                continue;
            };
            let Some(hit) = resolve_live_line(raw, &book) else {
                missing.push(raw.to_string());
                continue;
            };
            if !seen.insert(hit.0.to_string()) {
                continue;
            }
            kept.push(json!({ "id": hit.0, "label": hit.1, "kind": hit.2 }));
        }
        if kept.is_empty() {
            continue;
        }
        let title = if title.is_empty() {
            kept.iter().filter_map(|row| row["label"].as_str()).collect::<Vec<_>>().join(", ")
        } else {
            title.chars().take(80).collect()
        };
        drawn.push(json!({ "title": title, "lines": kept }));
    }
    if drawn.is_empty() {
        return json!({
            "ok": false,
            "error": "None of the lines can be drawn.",
            "missing": missing,
        });
    }
    json!({ "ok": true, "charts": drawn, "missing": missing })
}

fn resolve_live_line<'a>(raw: &str, book: &'a ParamBook) -> Option<(String, String, &'static str)> {
    if let Some((id, label, _)) = crate::link::live_meta(raw) {
        return Some((id, label, "live"));
    }
    let name = raw.strip_prefix("p:").unwrap_or(raw).trim();
    let hit = book.values.keys().find(|key| key.eq_ignore_ascii_case(name))?;
    Some((format!("p:{hit}"), hit.clone(), "param"))
}

/// Buttons under the reply: the first six complete items, of either kind.
/// The plan the model sent, cleaned. The latest one of a turn is that turn's plan; nothing else stores it.
fn work_plan(args: &Value) -> Value {
    let Some(list) = args["steps"].as_array() else {
        return json!({ "ok": false, "error": "steps is the whole list, each with text and status" });
    };
    let mut open = false;
    let steps: Vec<Value> = list.iter().filter_map(|item| {
        let text = item["text"].as_str().map(str::trim).filter(|text| !text.is_empty())?;
        let status = match item["status"].as_str() {
            // One step is open at a time: a second `active` waits for its turn.
            Some("active") if !open => {
                open = true;
                "active"
            }
            Some(status @ ("done" | "dropped")) => status,
            _ => "pending",
        };
        Some(json!({ "text": clip_chars(text, 200), "status": status }))
    }).take(30).collect();
    if steps.is_empty() && !list.is_empty() {
        return json!({ "ok": false, "error": "no step has a text" });
    }
    let mut out = json!({ "ok": true, "steps": steps });
    if let Some(change) = args["change"].as_str().map(str::trim).filter(|text| !text.is_empty()) {
        out["change"] = json!(clip_chars(change, 300));
    }
    out
}

/// What the model reads back: it has just written the steps, so they are not repeated to it.
fn work_plan_brief(result: &Value, with_reply: bool) -> Value {
    if result["ok"] != json!(true) {
        return result.clone();
    }
    let left = result["steps"].as_array().map_or(0, |steps| steps.iter().filter(|step| plan_step_open(step)).count());
    let mut out = json!({ "ok": true, "steps_left": left });
    if left > 0 && !with_reply {
        out["note"] = json!("The user sees these statuses until the next call, and the chat keeps the last ones. Steps finished or found by then are in the plan only if the reply comes with a `work_plan` call, `with_reply` true.");
    }
    out
}

fn plan_step_open(step: &Value) -> bool {
    matches!(step["status"].as_str(), Some("pending" | "active"))
}

fn suggestions(args: &Value) -> Value {
    let complete: Vec<&Value> = args["items"].as_array().into_iter().flatten()
        .filter(|item| matches!(item["kind"].as_str(), Some("ask" | "offer")))
        .filter(|item| ["label", "prompt"].iter().all(|key| item[*key].as_str().is_some_and(|text| !text.trim().is_empty())))
        .take(6)
        .collect();
    let pick = |kind: &str| -> Vec<Value> {
        complete.iter().filter(|item| item["kind"].as_str() == Some(kind)).filter_map(|item| {
            let label = item["label"].as_str().map(str::trim).filter(|text| !text.is_empty())?;
            let prompt = item["prompt"].as_str().map(str::trim).filter(|text| !text.is_empty())?;
            Some(json!({
                "label": label.chars().take(60).collect::<String>(),
                "prompt": prompt.chars().take(2_000).collect::<String>(),
            }))
        }).collect()
    };
    let ask = pick("ask");
    let offer = pick("offer");
    if ask.is_empty() && offer.is_empty() {
        return json!({ "ok": false, "error": "items needs an ask or offer item with label and prompt" });
    }
    json!({ "ok": true, "ask": ask, "offer": offer, "note": "The buttons are under the reply. Nothing was sent." })
}

/// The vehicle type the docs, parameter metadata and source tools read for: the `vehicle` the call names, or the
/// vehicle on the link (the last one seen with no link). A question about a plane with no plane linked names it.
/// With no vehicle on the link, the docs, parameter metadata and source tools need the type named: the last vehicle
/// linked is not what the question is about.
fn vehicle_unnamed(args: &Value, sample: &Sample) -> Option<Value> {
    if sample.ok || matches!(args["vehicle"].as_str(), Some("copter" | "plane" | "rover")) {
        return None;
    }
    Some(json!("<call>\nerror: No vehicle is linked, so the call names the vehicle type the question is about: pass `vehicle` as copter, plane or rover (plane covers QuadPlane and tailsitters).\n</call>\n"))
}

fn doc_frame(args: &Value, sample: &Sample) -> String {
    match args["vehicle"].as_str() {
        Some(kind @ ("copter" | "plane" | "rover")) => kind.to_string(),
        _ => sample.frame.clone(),
    }
}
