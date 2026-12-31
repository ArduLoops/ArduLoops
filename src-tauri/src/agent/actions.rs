// Parameter writes, firmware calls, and tool batches.


fn push_name(names: &mut Vec<String>, value: &Value) {
    if let Some(name) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        names.push(name.to_string());
    }
}

fn param_names(args: &Value) -> Vec<String> {
    let mut names = Vec::new();
    match args.get("names") {
        Some(Value::Array(list)) => {
            for item in list {
                push_name(&mut names, item);
            }
        }
        Some(value) => push_name(&mut names, value),
        None => {}
    }
    if names.is_empty() {
        if let Some(value) = args.get("name") {
            push_name(&mut names, value);
        }
    }
    names.truncate(40);
    names
}

struct ParamChange {
    name: String,
    value: f64,
    reason: String,
}

fn param_changes(args: &Value, require_reason: bool) -> Result<Vec<ParamChange>, String> {
    let shared = args["reason"].as_str().unwrap_or("").trim().to_string();
    if let Some(list) = args.get("changes").and_then(Value::as_array) {
        if list.is_empty() {
            return Err("changes is empty".into());
        }
        let mut out = Vec::new();
        for item in list {
            let name = item["name"].as_str().unwrap_or("").trim().to_string();
            let Some(value) = item["value"].as_f64() else {
                return Err(format!("value is required for {name}"));
            };
            let own = item["reason"].as_str().unwrap_or("").trim();
            let reason = if own.is_empty() { shared.clone() } else { own.to_string() };
            if name.is_empty() || (require_reason && reason.is_empty()) {
                return Err("each change needs a name and a reason".into());
            }
            out.push(ParamChange { name, value, reason });
        }
        return Ok(out);
    }
    let name = args["name"].as_str().unwrap_or("").trim().to_string();
    let Some(value) = args["value"].as_f64() else {
        return Err("name and value are required".into());
    };
    if name.is_empty() || (require_reason && shared.is_empty()) {
        return Err("name, value, and reason are required".into());
    }
    Ok(vec![ParamChange { name, value, reason: shared }])
}

fn connect_url(args: &Value) -> Result<String, String> {
    if let Some(url) = args["url"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(url.to_string());
    }
    let kind = args["kind"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    let host = args["host"].as_str().unwrap_or("").trim();
    let port = args["port"].as_u64().unwrap_or(0);
    let baud = args["baud"].as_u64().unwrap_or(115200).clamp(9600, 1_500_000);
    match kind.as_str() {
        "tcp" => {
            let host = if host.is_empty() { "127.0.0.1" } else { host };
            let port = if port == 0 { 5760 } else { port };
            if host.contains(':') {
                Ok(format!("tcpout:{host}"))
            } else {
                Ok(format!("tcpout:{host}:{port}"))
            }
        }
        "udp" => {
            if host.is_empty() {
                Ok(format!("udpin:0.0.0.0:{}", if port == 0 { 14550 } else { port }))
            } else if host.contains(':') {
                Ok(format!("udpout:{host}"))
            } else {
                Ok(format!("udpout:{host}:{}", if port == 0 { 14550 } else { port }))
            }
        }
        "serial" => {
            if host.is_empty() {
                return Err("serial needs the port name in host, such as COM11".into());
            }
            Ok(format!("serial:{host}:{baud}"))
        }
        _ => Err("pass url, or kind tcp, udp, or serial".into()),
    }
}

struct WizardSpec {
    name: &'static str,
    /// The vehicles that have this step, by `Sample::frame`.
    vehicles: &'static [&'static str],
}

const EVERY_VEHICLE: &[&str] = &["copter", "plane", "rover"];

const WIZARDS: &[WizardSpec] = &[
    WizardSpec { name: "accel", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "board_orientation", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "compass", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "compass_orient", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "compass_mot", vehicles: &["copter"] },
    WizardSpec { name: "motors", vehicles: &["copter", "rover"] },
    WizardSpec { name: "frame", vehicles: &["copter", "rover"] },
    WizardSpec { name: "arming_checks", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "radio_ends", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "radio_directions", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "modes", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "battery_sensor", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "battery_voltage", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "battery_current", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "failsafe", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "failsafe_test", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "servos", vehicles: &["plane"] },
    WizardSpec { name: "airspeed", vehicles: &["plane"] },
    WizardSpec { name: "airframe", vehicles: &["plane"] },
    WizardSpec { name: "flow_check", vehicles: EVERY_VEHICLE },
    WizardSpec { name: "osd", vehicles: EVERY_VEHICLE },
];

fn wizard_spec(name: &str) -> Option<&'static WizardSpec> {
    WIZARDS.iter().find(|item| item.name == name)
}

#[allow(dead_code)]
pub(crate) fn wizard_name_ok(name: &str) -> bool {
    wizard_spec(name).is_some()
}

fn wizard_list() -> String {
    WIZARDS.iter().map(|item| item.name).collect::<Vec<_>>().join(", ")
}

/// The vehicles of a wizard as words: "a copter or a rover".
fn wizard_vehicles(spec: &WizardSpec) -> String {
    let names: Vec<String> = spec.vehicles.iter().map(|v| format!("a {v}")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => "a vehicle".into(),
    }
}

fn wizard_frame_ok(name: &str, frame: &str) -> Result<&'static WizardSpec, String> {
    let Some(spec) = wizard_spec(name) else {
        return Err(format!("wizard must be {}.", wizard_list()));
    };
    if spec.vehicles.contains(&frame) {
        return Ok(spec);
    }
    let need = wizard_vehicles(spec);
    if EVERY_VEHICLE.contains(&frame) {
        Err(format!("{name} is for {need}."))
    } else {
        Err(format!("{name} needs {need} heartbeat."))
    }
}

fn motor_wizard_frame(sample: &Sample) -> Result<(), &'static str> {
    let cls = sample.params.get("FRAME_CLASS").copied();
    let kind = sample.params.get("FRAME_TYPE").copied();
    let (Some(cls), Some(_)) = (cls, kind) else {
        return Err("Frame parameters have not arrived.");
    };
    // A rover's window tests the outputs its drive uses.
    if sample.frame == "rover" {
        return Ok(());
    }
    // Matrix frames (the window draws them from AP_MotorsMatrix) and Tri.
    if matches!(cls.round() as i64, 1 | 2 | 3 | 4 | 5 | 7 | 12 | 14) {
        Ok(())
    } else {
        Err("This frame has no motor setup wizard.")
    }
}

/// `steps` and `motors` for the motor window. Both optional.
fn motor_scope(args: &Value) -> Result<(Vec<String>, Vec<u8>), String> {
    let mut steps = Vec::new();
    if let Some(list) = args.get("steps").filter(|v| !v.is_null()) {
        let Some(list) = list.as_array() else {
            return Err("steps must be a list of order, direction, idle.".into());
        };
        for item in list {
            match item.as_str() {
                Some(step @ ("order" | "direction" | "idle")) if !steps.iter().any(|s| s == step) => steps.push(step.to_string()),
                Some("order" | "direction" | "idle") => {}
                _ => return Err("steps must be a list of order, direction, idle.".into()),
            }
        }
    }
    let mut motors = Vec::new();
    if let Some(list) = args.get("motors").filter(|v| !v.is_null()) {
        let Some(list) = list.as_array() else {
            return Err("motors must be a list of motor numbers 1 to 12.".into());
        };
        for item in list {
            match item.as_u64() {
                Some(n @ 1..=12) if !motors.contains(&(n as u8)) => motors.push(n as u8),
                Some(1..=12) => {}
                _ => return Err("motors must be a list of motor numbers 1 to 12.".into()),
            }
        }
    }
    Ok((steps, motors))
}

fn wizard_line(args: &Value, key: &str, max: usize) -> Result<String, String> {
    let text = args[key].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(format!("Pass {key} in the user's language."));
    }
    if text.chars().count() > max {
        return Err(format!("{key} is longer than {max} characters."));
    }
    Ok(text)
}

fn wizard_widget(args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let wizard = args["wizard"].as_str().unwrap_or("").trim();
    let spec = match wizard_frame_ok(wizard, &sample.frame) {
        Ok(spec) => spec,
        Err(error) => return json!({ "status": "failed", "error": error }),
    };
    let title = match wizard_line(args, "title", 80) {
        Ok(title) => title,
        Err(error) => return json!({ "status": "failed", "error": error }),
    };
    let description = match wizard_line(args, "description", 280) {
        Ok(description) => description,
        Err(error) => return json!({ "status": "failed", "error": error }),
    };
    let mut payload = json!({ "wizard": wizard, "title": title, "vehicles": spec.vehicles });
    if wizard == "motors" {
        if let Err(error) = motor_wizard_frame(sample) {
            return json!({ "status": "failed", "error": error, "wizard": "motors" });
        }
        let (steps, motors) = match motor_scope(args) {
            Ok(scope) => scope,
            Err(error) => return json!({ "status": "failed", "error": error, "wizard": "motors" }),
        };
        if sample.frame == "rover" && !(steps.is_empty() && motors.is_empty()) {
            return json!({ "status": "failed", "error": "`steps` and `motors` are for a copter. On a rover the window tests every output of the drive.", "wizard": "motors" });
        }
        if !steps.is_empty() {
            payload["steps"] = json!(steps);
        }
        if !motors.is_empty() {
            payload["motors"] = json!(motors);
        }
    }
    hold_change(c, chat, "wizard", wizard, None, 0.0, &description, &payload.to_string())
}

/// Text up to this many characters comes back whole; a longer file comes back clipped with `clipped: true`.
const FILE_TEXT_MAX: usize = 60_000;

fn file_read_tool(args: &Value) -> Value {
    let path = args["path"].as_str().unwrap_or("").trim();
    if path.is_empty() {
        return json!({ "ok": false, "error": "path is required" });
    }
    let mut res = bridge_get(&format!("/files/read?path={}", url_query(path)), 125);
    if let Some(text) = res.get("text").and_then(Value::as_str).map(str::to_string) {
        if text.chars().count() > FILE_TEXT_MAX {
            res["text"] = json!(text.chars().take(FILE_TEXT_MAX).collect::<String>());
            res["clipped"] = json!(true);
        }
        return res;
    }
    // A binary file: its size and the first bytes, not the whole file.
    if let Some(data) = res.get("data").and_then(Value::as_str).map(str::to_string) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
        let head: Vec<String> = bytes.iter().take(256).map(|b| format!("{b:02x}")).collect();
        if let Some(obj) = res.as_object_mut() {
            obj.remove("data");
            obj.insert("binary".into(), json!(true));
            obj.insert("head_hex".into(), json!(head.join(" ")));
            obj.insert("note".into(), json!("A binary file: `bytes` is its size and `head_hex` its first 256 bytes. `@SYS/crash_dump.bin` is decoded by `crash_dump`."));
        }
    }
    res
}

fn file_change_tool(name: &str, args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let path = match crate::link::file_path_ok(args["path"].as_str().unwrap_or("")) {
        Ok(path) if !path.is_empty() && path != "/" => path,
        Ok(_) => return json!({ "ok": false, "error": "path is required" }),
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let reason = args["reason"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() {
        return json!({ "ok": false, "error": "reason is required" });
    }
    let (op, body) = match name {
        "file_write" => {
            let body = args["body"].as_str().unwrap_or("");
            if body.len() > crate::link::FILE_WRITE_MAX {
                return json!({ "ok": false, "error": "body is larger than 1 MB" });
            }
            ("write", body.to_string())
        }
        "file_delete" => ("delete", String::new()),
        _ => return json!({ "ok": false, "error": "Unknown file action" }),
    };
    let payload = json!({ "op": op, "path": path, "body": body }).to_string();
    let mut result = apply_or_hold(c, sample, chat, "file", &path, None, body.len() as f64, &reason, &payload);
    if is_held(&result) {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("note".into(), json!("Nothing was sent. The user approves or rejects the card in the chat."));
        }
    }
    result
}

fn script_change_tool(name: &str, args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let op = match name {
        "script_write" => "write",
        "script_delete" => "delete",
        "script_restart" => "restart",
        _ => return json!({ "ok": false, "error": "Unknown script action" }),
    };
    if safe_on_for(c, sample) {
        let checked = script_request(
            op,
            args["name"].as_str().unwrap_or(""),
            args["body"].as_str().unwrap_or(""),
            args["reason"].as_str().unwrap_or(""),
        );
        return match checked {
            Ok((title, stored, reason)) => {
                let payload = json!({ "op": op, "name": title, "body": stored }).to_string();
                apply_or_hold(c, sample, chat, "script", &title, None, stored.len() as f64, &reason, &payload)
            }
            Err(error) => json!({ "ok": false, "error": error }),
        };
    }
    match propose_script(
        chat,
        op,
        args["name"].as_str().unwrap_or(""),
        args["body"].as_str().unwrap_or(""),
        args["reason"].as_str().unwrap_or(""),
    ) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn set_param_tool(args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let changes = match param_changes(args, true) {
        Ok(changes) => changes,
        Err(error) => return json!({ "status": "failed", "error": error }),
    };
    let live = safe_on_for(c, sample);
    let book = param_book(sample);
    let began = now();
    let mut results = Vec::new();
    for change in changes {
        if let Some(reason) = crate::link::storage_wipe_reason(&change.name, change.value) {
            results.push(json!({"name": change.name, "status": "failed", "error": reason}));
            continue;
        }
        if !live {
            let old = book.values.get(&change.name).map(|seen| seen.value);
            results.push(hold_change(c, chat, "param", &change.name, old, change.value, &change.reason, ""));
            continue;
        }
        let actor = if sample.is_simulator() { "agent (sitl)" } else { "agent (safe_mode)" };
        audit(c, &format!("param {}", change.name), "direct write", "requested", actor);
        let sent = send_param(&change.name, change.value);
        if sent.get("status").and_then(|v| v.as_str()) == Some("applied") {
            let old = book.values.get(&change.name).map(|seen| seen.value);
            record_applied_change(c, chat, "param", &change.name, old, change.value, &change.reason, "");
        }
        results.push(sent);
    }
    if results.iter().any(|item| item.get("hold").and_then(|v| v.as_bool()) == Some(true)) {
        return json!({ "hold": true, "results": results });
    }
    stamp_cards(c, chat, "applied", began);
    rollup(results)
}

fn send_param(name: &str, value: f64) -> Value {
    let sent = bridge_post("/cmd", &json!({"op": "param", "name": name, "value": value}), 8);
    if action_failed(&sent) {
        return json!({"name": name, "status": "failed", "error": error_text(&sent)});
    }
    let read = bridge_get(&format!("/param?name={}&fresh=1", url_query(name)), 15);
    if action_failed(&read) {
        return json!({"name": name, "status": "failed", "error": error_text(&read)});
    }
    json!({"name": name, "status": "applied", "value": value, "result": read})
}

fn error_text(value: &Value) -> String {
    value.get("error").and_then(|v| v.as_str()).unwrap_or("The vehicle refused the change").to_string()
}

fn firmware_call(operation: &str, args: &Value) -> Value {
    match crate::firmware::call(operation, args) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn build_progress_state(value: &Value) -> Option<&str> {
    value.get("progress").and_then(|progress| progress.get("state")).and_then(|state| state.as_str())
}

fn build_finished(state: &str) -> bool {
    matches!(state, "SUCCESS" | "FAILURE" | "ERROR" | "TIMED_OUT")
}

fn await_firmware_build(build_id: &str) -> Value {
    let deadline = now().saturating_add(20 * 60);
    let mut failures = 0u32;
    loop {
        if turn_halted() {
            return json!({ "ok": false, "stopped": true, "build_id": build_id, "error": "stopped" });
        }
        let status = firmware_call("build", &json!({ "action": "status", "build_id": build_id }));
        let state = build_progress_state(&status).unwrap_or("").to_string();
        let percent = status.pointer("/progress/percent").and_then(|value| value.as_i64());
        let label = match (state.is_empty(), percent) {
            (false, Some(percent)) => format!("{build_id} {state} {percent}%"),
            (false, None) => format!("{build_id} {state}"),
            _ => format!("{build_id} waiting"),
        };
        live_tool("firmware_build", &json!({ "action": label }));
        if status.get("ok").and_then(|value| value.as_bool()) == Some(false) && state.is_empty() {
            failures += 1;
            if failures >= 5 {
                return status;
            }
        } else {
            failures = 0;
            if build_finished(&state) {
                let mut done = status;
                if state != "SUCCESS" {
                    let logs = firmware_call("build", &json!({ "action": "logs", "build_id": build_id, "tail": 80 }));
                    if let Some(text) = logs.get("logs").and_then(|value| value.as_str()) {
                        let count = text.chars().count();
                        let tail: String = text.chars().skip(count.saturating_sub(6000)).collect();
                        if let Some(obj) = done.as_object_mut() {
                            obj.insert("logs".into(), json!(tail));
                        }
                    }
                }
                if let Some(obj) = done.as_object_mut() {
                    obj.insert("waited".into(), json!(true));
                }
                return done;
            }
        }
        if now() >= deadline {
            let mut status = status;
            if let Some(obj) = status.as_object_mut() {
                obj.insert("waited".into(), json!(true));
                obj.insert("note".into(), json!("The build was still running when the wait ended."));
            }
            return status;
        }
        for _ in 0..10 {
            if turn_halted() {
                return json!({ "ok": false, "stopped": true, "build_id": build_id, "error": "stopped" });
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

fn bridge_get(path: &str, timeout_s: u64) -> Value {
    match crate::cli::http_get_timeout(path, timeout_s) {
        Ok(text) => parse_bridge(&text),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn bridge_post(path: &str, body: &Value, timeout_s: u64) -> Value {
    match crate::cli::http_post_timeout(path, &body.to_string(), timeout_s) {
        Ok(text) => parse_bridge(&text),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn parse_bridge(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "ok" {
        return json!({ "ok": true });
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) if value.is_object() => value,
        Ok(value) => json!({ "result": value }),
        Err(_) => json!({ "ok": true, "text": trimmed }),
    }
}

fn url_query(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

const RESULT_CAP: usize = 256_000;

fn kept_whole(name: &str) -> bool {
    matches!(
        name,
        "log_filter_review"
            | "log_audit"
            | "log_motor_balance"
            | "log_pid_review"
            | "log_magfit"
            | "log_compute"
            | "log_query"
            | "log_schema"
            | "log_inspect"
            | "log_params"
            | "list_params"
            | "get_param"
            | "board_summary"
    )
}

fn fit_result(name: &str, mut result: Value) -> Value {
    clean_f32(&mut result);
    if kept_whole(name) || result.get("chart").is_some() {
        return result;
    }
    // A text result (docs, search, source, parameter metadata) reaches the model and the tool window as it is written.
    if let Some(text) = result.as_str() {
        if text.len() <= RESULT_CAP {
            return result;
        }
        let head: String = text.chars().take(8_000).collect();
        return Value::String(format!(
            "{head}\n\n[Result was too large: {} bytes, the first 8000 characters are shown. Ask for a narrower page, file, line range or search.]",
            text.len()
        ));
    }
    let result = if result.is_object() {
        result
    } else {
        json!({ "result": result })
    };
    let text = result.to_string();
    if text.len() <= RESULT_CAP {
        return result;
    }
    json!({
        "truncated": true,
        "bytes": text.len(),
        "note": concat!(
            "Result was too large. ",
            "Ask for a narrower catalog resource, board, log field, or tail.",
        ),
        "preview": text.chars().take(8_000).collect::<String>(),
    })
}

fn is_hold(value: &Value) -> bool {
    value.get("hold").and_then(|v| v.as_bool()) == Some(true)
}

fn confirmation_pending(result: &Value) -> bool {
    is_hold(result) || result.get("results").and_then(|v| v.as_array()).is_some_and(|rows| rows.iter().any(is_hold))
}

fn hold_ids(result: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    fn take(value: &Value, ids: &mut Vec<String>) {
        if is_hold(value) {
            if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                ids.push(id.to_string());
            }
        }
        if let Some(rows) = value.get("results").and_then(|v| v.as_array()) {
            for row in rows {
                take(row, ids);
            }
        }
    }
    take(result, &mut ids);
    ids
}

fn note_held(c: &Connection, chat: &str, tool: &str, ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let body = json!({"tool": tool, "ids": ids}).to_string();
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'held', ?2, ?3)",
        params![chat, body, now()],
    ).ok();
}

fn record_tool(c: &Connection, chat: &str, name: &str, args: &Value, result: &Value, cost: f64) {
    if confirmation_pending(result) {
        note_held(c, chat, name, &hold_ids(result));
        return;
    }
    note_tool(c, chat, name, args, result, cost);
}

fn note_doc(c: &Connection, chat: &str, doc: &Value) {
    let url = doc["url"].as_str().unwrap_or("").trim();
    if url.is_empty() {
        return;
    }
    let mut row = json!({
        "title": doc["title"].as_str().unwrap_or("Document").trim(),
        "format": doc["format"].as_str().unwrap_or("").trim(),
        "url": url,
    });
    let id = doc["id"].as_str().unwrap_or("").trim();
    if !id.is_empty() {
        row["id"] = json!(id);
    }
    let body = row.to_string();
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'doc', ?2, ?3)",
        params![chat, body, now()],
    ).ok();
}

fn save_assistant(c: &Connection, chat: &str, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'assistant', ?2, ?3)",
        params![chat, text, now()],
    ).ok();
}

fn note_tool(c: &Connection, chat: &str, name: &str, args: &Value, result: &Value, cost: f64) {
    let mut output = result.clone();
    let mut line_obj = json!({ "name": name, "input": args, "output": output });
    if cost > 0.0 {
        line_obj["usd"] = json!((cost * 1e6).round() / 1e6);
    }
    let mut line = line_obj.to_string();
    if result.get("chart").is_none() && !kept_whole(name) && line.chars().count() > RESULT_CAP {
        output = match result.as_str() {
            Some(text) => {
                let preview: String = text.chars().take(8_000).collect();
                Value::String(format!("{preview}\n[truncated]\n"))
            }
            None => {
                let preview: String = result.to_string().chars().take(4_000).collect();
                json!({ "truncated": true, "preview": preview })
            }
        };
        line_obj["output"] = output;
        line = line_obj.to_string();
    }
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'tool', ?2, ?3)",
        params![chat, line, now()],
    ).ok();
    live_mut(|live| live.rows += 1);
}

/// What one model step thought and said before its tools ran, kept for the user's list of steps. The model does not
/// read it back. A step with neither leaves no row.
fn save_thought(c: &Connection, chat: &str, thought: &str, said: &str) -> Option<i64> {
    let mut body = serde_json::Map::new();
    for (key, text) in [("thought", thought), ("said", said)] {
        let text = text.trim();
        if !text.is_empty() {
            body.insert(key.into(), json!(text.chars().take(20_000).collect::<String>()));
        }
    }
    if body.is_empty() {
        return None;
    }
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'thought', ?2, ?3)",
        params![chat, Value::Object(body).to_string(), now()],
    ).ok()?;
    let id = c.last_insert_rowid();
    live_mut(|live| live.rows += 1);
    Some(id)
}

/// Drops the words of a step row that became the reply.
fn unsay(c: &Connection, id: i64, thought: &str) {
    let thought = thought.trim();
    if thought.is_empty() {
        c.execute("DELETE FROM ai_message WHERE id=?1 AND role='thought'", [id]).ok();
    } else {
        c.execute("UPDATE ai_message SET body=?2 WHERE id=?1 AND role='thought'", params![id, json!({ "thought": thought }).to_string()]).ok();
    }
}

/// One run's work record. `hosted` marks a run on ArduLoops Cloud, whose cost the chat shows in AI credits.
fn save_work(c: &Connection, chat: &str, ms: i64, cost: f64, tokens: u64, usage: TurnUsage, hosted: bool, waits: bool) {
    let mut body = json!({ "ms": ms.max(0), "hosted": hosted });
    // The run stopped at a card: the same turn goes on when the user decides.
    if waits {
        body["waits"] = json!(true);
    }
    if usage.steps > 0 {
        body["steps"] = json!(usage.steps);
        body["input"] = json!(usage.input);
        body["cache_read"] = json!(usage.cache_read);
        body["cache_write"] = json!(usage.cache_write);
        body["output"] = json!(usage.output);
    }
    if cost > 0.0 {
        body["usd"] = json!((cost * 1e6).round() / 1e6);
    }
    if tokens > 0 {
        body["tokens"] = json!(tokens);
    }
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'work', ?2, ?3)",
        params![chat, body.to_string(), now()],
    ).ok();
}

fn call_key(name: &str, args: &Value) -> String {
    format!("{name}\n{args}")
}

fn fresh_calls(planned: &[(String, Value)], seen: &HashMap<String, Value>) -> u32 {
    planned.iter().filter(|(name, args)| !seen.contains_key(&call_key(name, args))).count() as u32
}

fn source_read(frame: &str, args: &Value) -> Value {
    let given = |key: &str| match &args[key] {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(list) => !list.is_empty(),
        _ => false,
    };
    // `find` beside `grep`, `ls` or `cat` runs as a call of its own, and both results come back, each in its section.
    if given("find") && ["grep", "ls", "cat"].into_iter().any(|key| given(key)) {
        let mut find_args = json!({ "find": args["find"].clone() });
        let mut rest = args.clone();
        if let Some(obj) = rest.as_object_mut() {
            obj.remove("find");
        }
        // `in` scopes `find`; it scopes `grep` too unless `ls` or `cat` already names the files.
        if given("in") {
            find_args["in"] = args["in"].clone();
            if given("ls") || given("cat") {
                if let Some(obj) = rest.as_object_mut() {
                    obj.remove("in");
                }
            }
        }
        let text = |value: Value| value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
        return Value::String(format!("{}{}", text(source_read(frame, &find_args)), text(source_read(frame, &rest))));
    }
    if let Some(name) = args["find"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let under = args["in"].as_str().unwrap_or("");
        let progress = |label: &str| {
            live_tool("source_browser", &json!({ "action": label }));
            !turn_halted()
        };
        return crate::research::source_find(frame, under, name, &progress);
    }
    // The model's arguments are shell commands (`ls`, `cat`, `grep`); the readers below take the older names.
    let mut args = args.clone();
    if let Some(obj) = args.as_object_mut() {
        if let Some(ls) = obj.remove("ls") {
            // A folder named without its trailing `/` is listed as a folder, not read as a file.
            let ls = match ls.as_str().map(str::trim) {
                Some(name) if !name.ends_with('/') && crate::research::source_is_folder(frame, name) => Value::String(format!("{name}/")),
                _ => ls,
            };
            obj.insert("glob".into(), ls);
        }
        if let Some(grep) = obj.remove("grep") {
            obj.insert("pattern".into(), grep);
        }
        match obj.remove("cat") {
            Some(Value::Array(list)) if list.len() == 1 && list[0].is_string() => {
                obj.insert("path".into(), list[0].clone());
            }
            Some(Value::Array(list)) => {
                obj.insert("paths".into(), Value::Array(list));
            }
            Some(Value::String(one)) => {
                obj.insert("path".into(), Value::String(one));
            }
            _ => {}
        }
    }
    let args = &args;
    let start = args["start_line"].as_i64().unwrap_or(1);
    let end = args["end_line"].as_i64();
    if let Some(pattern) = args["pattern"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let mut paths: Vec<String> = args["paths"].as_array().map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if let Some(path) = args["path"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            paths.push(path.to_string());
        }
        // `in` scopes a `grep` as it scopes a `find`.
        if let Some(under) = args["in"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            // A file given as `in` is that file, not a folder of that name: a folder that does not exist would
            // widen the search to the whole tree.
            let is_file = !under.ends_with('/') && under.rsplit('/').next().is_some_and(|last| last.contains('.'));
            paths.push(if is_file { under.to_string() } else { format!("{}/", under.trim_end_matches('/')) });
        }
        let mut glob = args["glob"].as_str().map(str::trim).filter(|s| !s.is_empty());
        // A glob without `*` names one file or folder: it is read as a path.
        if let Some(named) = glob.filter(|g| !g.contains('*')) {
            paths.push(named.to_string());
            glob = None;
        }
        let context = args["context"].as_u64().unwrap_or(0) as usize;
        let progress = |label: &str| {
            live_tool("source_browser", &json!({ "action": label }));
            !turn_halted()
        };
        return crate::research::source_search(frame, &paths, glob, pattern, context, &progress);
    }
    if let Some(glob) = args["glob"].as_str().map(str::trim).filter(|s| !s.is_empty() && (s.contains('*') || s.ends_with('/'))) {
        return crate::research::source_glob(frame, glob);
    }
    let named_glob = args["glob"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let mut paths: Vec<(String, i64, Option<i64>)> = Vec::new();
    if let Some(list) = args["paths"].as_array() {
        for item in list {
            if let Some(path) = item.as_str() {
                paths.push((path.to_string(), start, end));
            } else if let Some(path) = item.get("path").and_then(|v| v.as_str()) {
                let line = item.get("start_line").and_then(|v| v.as_i64()).unwrap_or(start);
                let line_end = item.get("end_line").and_then(|v| v.as_i64()).or(end);
                paths.push((path.to_string(), line, line_end));
            }
        }
    }
    if let Some(path) = args["path"].as_str().map(str::trim).filter(|s| !s.is_empty()).or(named_glob) {
        paths.push((path.to_string(), start, end));
    }
    if paths.is_empty() {
        return json!({ "ok": false, "error": "pass `find`, `ls` such as libraries/AP_Motors/*.cpp, or `cat` with the paths to read" });
    }
    if paths.len() == 1 && args.get("paths").is_none() {
        return crate::research::source(frame, &paths[0].0, paths[0].1, paths[0].2);
    }
    crate::research::source_many(frame, &paths)
}

fn runs_in_parallel(name: &str, args: &Value) -> bool {
    match name {
        "set_param" | "set_mode" | "arm" | "disarm" | "reboot" | "erase_vehicle_logs" | "connect"
        | "disconnect" | "vehicle_comment" | "profile_widget" | "download_vehicle_log" | "show_live"
        | "script_list" | "script_read" | "script_write" | "script_delete" | "script_restart"
        | "file_list" | "file_read" | "file_write" | "file_delete" | "crash_dump"
        | "mav_command" | "wait" | "rc_stick" | "mission_read" | "mission_edit" => false,
        "firmware_build" => !matches!(args["action"].as_str(), Some("submit") | Some("status") | Some("logs") | Some("download")),
        "firmware_flash" => !matches!(args["action"].as_str(), Some("start_bootloader") | Some("prepare") | Some("prepare_dfu")),
        "board_migration" => matches!(args["action"].as_str(), Some("compare") | Some("settings")),
        _ => true,
    }
}

fn log_download_wait_s(size: u64, requested: Option<u64>) -> u64 {
    if let Some(seconds) = requested {
        return seconds.clamp(5, 3_600);
    }
    if size == 0 {
        return 180;
    }
    (size / 6_000).clamp(180, 3_600) + 90
}

fn insert_vehicle(obj: &mut serde_json::Map<String, Value>, sample: &Sample) {
    if !sample.boot_uid.is_empty() {
        obj.entry("boot_uid").or_insert(json!(sample.boot_uid));
    }
    if !sample.board_name.is_empty() {
        obj.entry("board").or_insert(json!(sample.board_name));
    }
    if !sample.frame.is_empty() {
        obj.entry("frame").or_insert(json!(sample.frame));
    }
}

fn onboard_log_size(id: u64) -> u64 {
    let list = bridge_get("/logs?refresh=0", 10);
    list["logs"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"].as_u64() == Some(id)))
        .and_then(|row| row["size"].as_u64())
        .unwrap_or(0)
}

fn call_again(value: &Value) -> bool {
    value
        .get("error")
        .and_then(|v| v.as_str())
        .is_some_and(|text| text.contains("still in progress"))
}

fn polling_stopped(system: &str) -> String {
    if system.contains("Ukrainian") {
        "Ці виклики вже повернули результат у цьому ході. Поточний стан — у них, тож я їх не повторюю.".into()
    } else {
        "Those calls already returned in this turn. Their result is the current state, so I am not calling them again.".into()
    }
}

/// The note before the last step of a turn that repeated its calls: no tools are declared for that step.
fn answer_now(system: &str) -> String {
    let lang = if system.contains("Ukrainian") { "Ukrainian" } else { "the user's language" };
    format!("The last calls repeated earlier ones and returned the same results. No tools are available for this step. Answer the user now in {lang} from the results above.")
}

struct ToolBatch {
    results: Vec<Value>,
    waiting: bool,
    all_repeat: bool,
}

const CHARTS_PER_TURN: u32 = 5;

struct ChartBook {
    n: u32,
    slugs: HashSet<String>,
}

impl Default for ChartBook {
    fn default() -> Self {
        Self { n: 0, slugs: HashSet::new() }
    }
}

enum ChartSlot {
    Keep,
    Full,
    Remove { known: bool },
}

/// Every tool the assistant calls goes through here: `run_tool`, with a panic inside the tool
/// turned into its error result. Without this a tool that hits a log it did not expect leaves
/// the turn with no result at all.
fn run_tool_guarded(name: &str, args: &Value, sample: &Sample, c: &Connection, tx: &Sender<Cmd>, chat: &str, log_id: &str) -> Value {
    guard_tool(|| run_tool(name, args, sample, c, tx, chat, log_id))
}

fn guard_tool(run: impl FnOnce() -> Value) -> Value {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(value) => value,
        Err(panic) => {
            let detail = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("no detail");
            json!({
                "ok": false,
                "error": "tool_failed",
                "detail": detail,
                "note": "This tool stopped on an internal error with these arguments. It is not a finding about the log or the vehicle. The same call fails the same way.",
            })
        }
    }
}

fn draws_chart(name: &str) -> bool {
    matches!(name, "show_chart" | "show_spectrum" | "show_spectrogram" | "show_pid_response")
}

fn chart_slug_arg(args: &Value) -> Option<String> {
    args.get("slug").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn admit_chart(book: &mut ChartBook, args: &Value) -> Result<ChartSlot, String> {
    let slug = chart_slug_arg(args);
    let remove = args.get("remove").and_then(|v| v.as_bool()) == Some(true);
    if remove {
        let Some(slug) = slug else {
            return Err("slug is required to remove a chart.".into());
        };
        let known = book.slugs.remove(&slug);
        if known {
            book.n = book.n.saturating_sub(1);
        }
        return Ok(ChartSlot::Remove { known });
    }
    if let Some(slug) = slug {
        if book.slugs.contains(&slug) {
            return Ok(ChartSlot::Keep);
        }
        if book.n >= CHARTS_PER_TURN {
            return Ok(ChartSlot::Full);
        }
        book.slugs.insert(slug);
        book.n += 1;
        return Ok(ChartSlot::Keep);
    }
    if book.n >= CHARTS_PER_TURN {
        return Ok(ChartSlot::Full);
    }
    book.n += 1;
    Ok(ChartSlot::Keep)
}

fn stamp_live(name: &str, value: &mut Value, live_on: &mut bool) {
    if name != "show_live" || value.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return;
    }
    let replaced = *live_on;
    *live_on = true;
    let Some(obj) = value.as_object_mut() else { return };
    obj.insert("replaced".into(), json!(replaced));
    obj.insert(
        "note".into(),
        json!(if replaced {
            "This call replaces the previous live view. A name in missing is not a live field and not a parameter on this vehicle, and it is not drawn."
        } else {
            "This is the live view. A later show_live call replaces it. A name in missing is not a live field and not a parameter on this vehicle, and it is not drawn."
        }),
    );
}

fn run_batch(
    planned: &[(String, Value)],
    seen: &mut HashMap<String, Value>,
    sample: &Sample,
    c: &Connection,
    tx: &Sender<Cmd>,
    chat: &str,
    log_id: &str,
    charts: &mut ChartBook,
    live_on: &mut bool,
    cost_per_call: f64,
) -> ToolBatch {
    let repeat = json!({
        "ok": true,
        "repeat": true,
        "note": "This call already returned in this turn."
    });
    let mut results = vec![Value::Null; planned.len()];
    let mut fresh = Vec::new();
    let mut queued: HashMap<String, usize> = HashMap::new();
    let mut alias = Vec::new();
    for (i, (name, args)) in planned.iter().enumerate() {
        let key = call_key(name, args);
        if seen.get(&key).is_some_and(|prev| !call_again(prev)) {
            results[i] = repeat.clone();
        } else if let Some(&first) = queued.get(&key) {
            alias.push((i, first));
        } else if draws_chart(name) {
            match admit_chart(charts, args) {
                Ok(ChartSlot::Keep) => {
                    queued.insert(key, i);
                    fresh.push(i);
                }
                Ok(ChartSlot::Full) => {
                    let value = json!({ "ok": false, "error": "This turn already has 5 charts." });
                    seen.insert(key, value.clone());
                    record_tool(c, chat, name, args, &value, cost_per_call);
                    results[i] = value;
                }
                Ok(ChartSlot::Remove { known }) => {
                    let slug = chart_slug_arg(args).unwrap_or_default();
                    let value = if known {
                        json!({
                            "ok": true,
                            "removed": true,
                            "slug": slug,
                            "note": "The chart with this slug is removed. It is not drawn.",
                        })
                    } else {
                        json!({
                            "ok": true,
                            "removed": false,
                            "slug": slug,
                            "note": "No chart in this turn has this slug.",
                        })
                    };
                    seen.insert(key, value.clone());
                    record_tool(c, chat, name, args, &value, cost_per_call);
                    results[i] = value;
                }
                Err(error) => {
                    let value = json!({ "ok": false, "error": error });
                    seen.insert(key, value.clone());
                    record_tool(c, chat, name, args, &value, cost_per_call);
                    results[i] = value;
                }
            }
        } else {
            queued.insert(key, i);
            fresh.push(i);
        }
    }
    let parallel = fresh.len() > 1 && fresh.iter().all(|&i| runs_in_parallel(&planned[i].0, &planned[i].1));
    if parallel {
        let label = fresh.iter().map(|&i| planned[i].0.as_str()).collect::<Vec<_>>().join(", ");
        live_tool(&label, &json!({ "n": fresh.len() }));
        let computed: Vec<(usize, Value)> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for &i in &fresh {
                let name = planned[i].0.clone();
                let args = planned[i].1.clone();
                let sample = sample.clone();
                let tx = tx.clone();
                let chat = chat.to_string();
                let log_id = log_id.to_string();
                handles.push(scope.spawn(move || {
                    let value = match conn() {
                        Ok(conn) => fit_result(&name, run_tool_guarded(&name, &args, &sample, &conn, &tx, &chat, &log_id)),
                        Err(error) => json!({ "ok": false, "error": error }),
                    };
                    (i, value)
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap_or_else(|_| (usize::MAX, json!({ "ok": false, "error": "tool thread failed" }))))
                .filter(|(i, _)| *i != usize::MAX)
                .collect()
        });
        for (i, value) in computed {
            seen.insert(call_key(&planned[i].0, &planned[i].1), value.clone());
            record_tool(c, chat, &planned[i].0, &planned[i].1, &value, cost_per_call);
            results[i] = value;
        }
    } else {
        for &i in &fresh {
            let (name, args) = &planned[i];
            live_tool(name, args);
            // A call after `sitl_start` or an arm in this batch reads the link as that call left it.
            let now = if i == fresh[0] { None } else { crate::http::live_sample() };
            let mut value = fit_result(name, run_tool_guarded(name, args, now.as_ref().unwrap_or(sample), c, tx, chat, log_id));
            stamp_live(name, &mut value, live_on);
            seen.insert(call_key(name, args), value.clone());
            record_tool(c, chat, name, args, &value, cost_per_call);
            results[i] = value;
        }
    }
    for (i, _) in alias {
        results[i] = repeat.clone();
    }
    let waiting = results.iter().any(confirmation_pending);
    let all_repeat = !results.is_empty() && results.iter().all(|r| r.get("repeat").and_then(|v| v.as_bool()) == Some(true));
    ToolBatch { results, waiting, all_repeat }
}
