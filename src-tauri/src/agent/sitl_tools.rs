// The simulator this app runs: what is running, start it with a physics and a model file, and stop it.

/// The vehicles this app has a simulator of.
const SITL_VEHICLES: [&str; 3] = ["copter", "plane", "rover"];

/// `sitl_status`, `sitl_start` and `sitl_stop`, with the physics ids of `crate::sitl_catalog` in `sitl_start`.
fn sitl_tools_into(tools: &mut Value) {
    use crate::sitl_catalog::{models, CATALOG};
    let Some(list) = tools.as_array_mut() else { return };
    let ids = |vehicle: &str| models(vehicle).map(|m| m.id.clone()).collect::<Vec<_>>();
    let describe = |vehicle: &str| {
        models(vehicle)
            .map(|m| {
                let mut tags = Vec::new();
                if let Some(n) = m.motors {
                    tags.push(format!("{n} motors"));
                }
                if m.frame_json {
                    tags.push("frame file".to_string());
                }
                if m.aero_json {
                    tags.push("plane file".to_string());
                }
                if m.options {
                    tags.push("options".to_string());
                }
                format!("`{}` {}{}", m.id, m.label, if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) })
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let all_ids: Vec<String> = SITL_VEHICLES.iter().flat_map(|v| ids(v)).collect();
    let options: Vec<String> = CATALOG.plane_options.iter().map(|o| o.suffix.clone()).collect();
    let option_text: Vec<String> = CATALOG.plane_options.iter().map(|o| format!("`{}` {}: {}", o.suffix, o.label, o.does)).collect();
    list.push(json!({
        "name": "sitl_status",
        "description": doc!(
            "The simulator this app runs: `running`, `phase` (start, run, error, idle), `detail`, vehicle, the physics `model` and its `label`, `model_arg` (the -M value with options and the model file), `model_json` (the model file of this run), and `engine` (native or WebAssembly).",
            "Pass `model` (and `vehicle`) to get the keys that physics reads from a model file, with units and ArduPilot's value when a key is left out: frame keys, motor keys, and plane coefficients. `param`, where this ArduPilot has one, is the parameter that changes the key while the simulator runs. For a frame it also gives `frame_motors`: each motor's angle, yaw factor and the position the physics gives it.",
        ),
        "parameters": {
            "type": "object",
            "properties": {
                "vehicle": { "type": "string", "enum": SITL_VEHICLES, "description": "The vehicle `model` belongs to." },
                "model": { "type": "string", "enum": all_ids, "description": "A physics id from `sitl_start`, for its model file keys." }
            }
        }
    }));
    list.push(json!({
        "name": "sitl_start",
        "description": doc!(
            "Start this app's simulator (ArduPilot SITL), or restart it with other physics. The app links to it once it runs. The result is the status after the start, or the phase it is still in.",
            "The physics is fixed at start; parameters do not change it. A fresh EEPROM (`wipe`, or a first start) takes the parameters that physics needs, such as FRAME_CLASS and FRAME_TYPE; a stored value stays.",
            "`model_json` is the JSON model file ArduPilot loads with the physics. Frame keys (mass, diagonal_size, hoverThrOut…) are the frame's physics; for a key with a `param` in `sitl_status` the file sets that parameter's default, and a value stored in the EEPROM wins. Motor keys `motorN_position` [x forward, y right, z down in metres from the centre of gravity], `motorN_vector` and `motorN_yaw` (-1 clockwise, 1 counter-clockwise) place each motor of the frame, in the frame's own motor order; a motor left out keeps the frame's place. Plane keys are the aerodynamic coefficients and `CGOffset`. A key the physics does not read, or a value that is not a number or [x, y, z], is refused and nothing starts.",
            "It refuses while the app is linked to a vehicle that is not a simulator: the link would move to the simulator.",
        ),
        "parameters": {
            "type": "object",
            "properties": {
                "vehicle": { "type": "string", "enum": SITL_VEHICLES, "description": "`copter` runs arducopter, `plane` runs arduplane (also QuadPlane), `rover` runs ardurover (also boats and the balance bot)." },
                "model": { "type": "string", "enum": all_ids, "description": format!("The physics. Copter: {}. Plane: {}. Rover: {}.", describe("copter"), describe("plane"), describe("rover")) },
                "options": { "type": "array", "items": { "type": "string", "enum": options }, "description": format!("Plane options added to the physics name, for physics marked options: {}.", option_text.join("; ")) },
                "model_json": { "type": "object", "description": "The model file: keys from `sitl_status` with `model`, each a number or [x, y, z]. Omit for the built-in physics." },
                "home": { "type": "string", "description": "Home as `lat,lon,alt_m,heading_deg`. Omit for the app's default home." },
                "speedup": { "type": "number", "description": "Simulation speed, 1 to 10. Omit for 1." },
                "wipe": { "type": "boolean", "description": "Erase the stored parameters at this start, so the physics' parameters and the model file's frame defaults apply. Omit to keep them. A later reboot keeps the parameters either way." },
                "init": { "type": "boolean", "description": "After the start, write the app's stand parameters as the rail's Init does: sensor calibration and a usable tune, then the physics' frame parameters. A fresh EEPROM has no accelerometer calibration and refuses to arm without it." },
                "reason": { "type": "string", "description": "Why, in the user's language, for the chat." }
            },
            "required": ["vehicle", "model", "reason"]
        }
    }));
    list.push(json!({
        "name": "sitl_stop",
        "description": doc!("Stop this app's simulator. The link to it drops."),
        "parameters": { "type": "object", "properties": { "reason": { "type": "string", "description": "Why, in the user's language, for the chat." } }, "required": ["reason"] }
    }));
}

fn sitl_state_json(state: &Value) -> Value {
    let vehicle = state["sitl_vehicle"].as_str().unwrap_or("");
    let model = state["sitl_model"].as_str().unwrap_or("");
    let label = crate::sitl_catalog::find(vehicle, model).map(|m| m.label.clone());
    let model_json = state["sitl_model_json"].as_str().filter(|s| !s.is_empty()).and_then(|s| serde_json::from_str::<Value>(s).ok());
    // While idle the model fields still hold the last run; they do not describe a simulator.
    if state["sitl_phase"] == "idle" && state["sitl_running"].as_bool() != Some(true) {
        return json!({
            "running": false,
            "phase": "idle",
            "engines": state["sitl_engines"].clone(),
            "linked": state["ok"].as_bool().unwrap_or(false),
            "link": state["detail"].clone(),
        });
    }
    json!({
        "running": state["sitl_running"].as_bool().unwrap_or(false),
        "phase": state["sitl_phase"].clone(),
        "detail": state["sitl_detail"].clone(),
        "vehicle": vehicle,
        "model": model,
        "label": label,
        "model_arg": state["sitl_model_arg"].clone(),
        "model_json": model_json,
        "engine": state["sitl_engine"].clone(),
        "engines": state["sitl_engines"].clone(),
        "linked": state["ok"].as_bool().unwrap_or(false),
        "link": state["detail"].clone(),
    })
}

fn sitl_status_tool(args: &Value) -> Value {
    let mut out = sitl_state_json(&bridge_get("/state", 3));
    if let Some(id) = args["model"].as_str().filter(|s| !s.is_empty()) {
        let vehicle = args["vehicle"].as_str().filter(|v| !v.is_empty()).map(str::to_string).unwrap_or_else(|| {
            SITL_VEHICLES.iter().find(|v| crate::sitl_catalog::find(v, id).is_some()).unwrap_or(&"plane").to_string()
        });
        match crate::sitl_catalog::find(&vehicle, id) {
            Some(m) => {
                out["model_file"] = json!({
                    "model": m.id,
                    "label": m.label,
                    "motors": m.motors,
                    "frame_motors": crate::sitl_catalog::frame_motors(m),
                    "keys": crate::sitl_catalog::fields_json(m),
                    "params": m.params.len(),
                });
            }
            None => out["error"] = json!(format!("No {vehicle} physics `{id}`.")),
        }
    }
    out
}

fn sitl_start_tool(args: &Value, sample: &Sample, tx: &Sender<Cmd>) -> Value {
    if sample.ok && !sample.is_simulator() {
        return json!({ "ok": false, "error": "The app is linked to a vehicle that is not a simulator. Starting SITL would move the link to it. Disconnect first, when the user asks for that." });
    }
    let Some(vehicle) = SITL_VEHICLES.iter().copied().find(|v| args["vehicle"].as_str() == Some(*v)) else {
        return json!({ "ok": false, "error": "`vehicle` is copter, plane or rover." });
    };
    let id = args["model"].as_str().unwrap_or("").trim();
    let options: Vec<String> = args["options"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let model_json = args.get("model_json").cloned().filter(|v| !v.is_null());
    let launch = match crate::sitl_catalog::launch(vehicle, id, &options, model_json.as_ref()) {
        Ok(l) => l,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    let speedup = args["speedup"].as_f64().unwrap_or(1.0).clamp(1.0, 10.0);
    let state = bridge_get("/state", 3);
    let home = args["home"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| crate::sitl::DEFAULT_HOME.to_string());
    let cmd = Cmd::SitlStart {
        vehicle: vehicle.into(),
        wipe: args["wipe"].as_bool().unwrap_or(false),
        home,
        speedup,
        engine: state["sitl_engine"].as_str().unwrap_or("").to_string(),
        model: id.into(),
        options,
        model_json,
    };
    if tx.send(cmd).is_err() {
        return json!({ "ok": false, "error": "The link loop is not running." });
    }
    // A start that takes longer than the wait below is reported as the phase it reached.
    // The old simulator's link stays `ok` for a few seconds after it stops: only a heartbeat newer than this start counts.
    let sent_at = now_f64();
    let started = std::time::Instant::now();
    let mut last = state;
    while started.elapsed() < std::time::Duration::from_secs(40) {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if turn_halted() {
            break;
        }
        last = bridge_get("/state", 3);
        let phase = last["sitl_phase"].as_str().unwrap_or("");
        let fresh = last["heartbeat_at"].as_f64().unwrap_or(0.0) > sent_at + 0.5 && last["frame"].as_str() == Some(vehicle);
        let up = phase == "run" && last["ok"].as_bool() == Some(true) && fresh && last["sitl_model_arg"].as_str() == Some(launch.model_arg.as_str());
        if up || phase == "error" {
            break;
        }
    }
    let up = last["sitl_phase"] == "run" && last["ok"].as_bool() == Some(true) && last["heartbeat_at"].as_f64().unwrap_or(0.0) > sent_at + 0.5;
    let init = if args["init"].as_bool() == Some(true) && up { Some(sitl_init(vehicle, id, tx)) } else { None };
    let mut out = sitl_state_json(&bridge_get("/state", 3));
    out["ok"] = json!(out["phase"] != "error");
    out["requested"] = json!(launch.model_arg);
    let applied: Vec<Value> = catalog_options().filter(|o| launch.model_arg.contains(o.suffix.as_str())).map(|o| json!({ "option": o.suffix, "does": o.does })).collect();
    if !applied.is_empty() {
        out["options"] = json!(applied);
    }
    if let Some(init) = init {
        out["init"] = init;
    }
    // A model file that moves motors changes the simulated airframe, not the vehicle's mixer.
    let moved = args["model_json"].as_object().is_some_and(|o| o.keys().any(|k| k.starts_with("motor") && k != "num_motors"));
    if moved {
        let p = bridge_get("/params?glob=FRAME_*", 3);
        out["mixer"] = json!({
            "FRAME_CLASS": p["FRAME_CLASS"], "FRAME_TYPE": p["FRAME_TYPE"],
            "note": "The motors moved in the simulated airframe only. The vehicle mixes for the FRAME_CLASS and FRAME_TYPE layout, unless a scripted mixer (FRAME_CLASS 15, a Lua MotorsMatrix) gives it the same geometry.",
        });
    }
    out
}

fn catalog_options() -> impl Iterator<Item = &'static crate::sitl_catalog::PlaneOption> {
    crate::sitl_catalog::CATALOG.plane_options.iter()
}

/// The rail's Init: the stand dump (sensor calibration, a usable tune), then the physics' frame parameters.
fn sitl_init(vehicle: &str, id: &str, tx: &Sender<Cmd>) -> Value {
    let dump = match vehicle {
        "plane" => include_str!("../../../src/mav/stand-plane.parm"),
        "rover" => include_str!("../../../src/mav/stand-rover.parm"),
        _ => include_str!("../../../src/mav/stand-copter.parm"),
    };
    let mut params = std::collections::HashMap::new();
    for line in dump.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut parts = line.split(|c: char| c.is_whitespace() || c == ',').filter(|p| !p.is_empty());
        if let (Some(name), Some(value)) = (parts.next(), parts.next()) {
            if let Ok(v) = value.parse::<f64>() {
                params.insert(name.to_string(), v);
            }
        }
    }
    if let Some(m) = crate::sitl_catalog::find(vehicle, id) {
        params.extend(m.params.iter().map(|(k, v)| (k.clone(), *v)));
    }
    let total = params.len();
    if tx.send(Cmd::Init { params }).is_err() {
        return json!({ "ok": false, "error": "The link loop is not running." });
    }
    let started = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(800));
    while started.elapsed() < std::time::Duration::from_secs(90) {
        let s = bridge_get("/state", 3);
        let left = s["init_total"].as_u64().unwrap_or(0);
        if left == 0 || s["init_done"].as_u64().unwrap_or(0) >= left {
            // Init reboots the simulator when it changed a parameter that is read at boot. The start is over only when
            // the vehicle is back: a tool called during that reboot finds no link.
            return match init_reboot_wait() {
                Some(true) => json!({ "ok": true, "written": total, "rebooted": true }),
                Some(false) => json!({ "ok": false, "written": total, "rebooted": true, "error": "The simulator did not come back from the reboot that applies the Init parameters in 60 s." }),
                None => json!({ "ok": true, "written": total }),
            };
        }
        if turn_halted() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    json!({ "ok": false, "written": total, "error": "Init did not finish in 90 s." })
}

/// Waits out the reboot that follows Init, when there is one. None: no reboot began. Some(true): the vehicle is back
/// with its parameters read again.
fn init_reboot_wait() -> Option<bool> {
    let step = std::time::Duration::from_millis(100);
    let down = |s: &Value| s["rebooting"].as_bool() == Some(true) || s["ok"].as_bool() != Some(true);
    // The reboot is sent a moment after the last write is reported.
    let began = std::time::Instant::now();
    loop {
        if down(&bridge_get("/state", 3)) {
            break;
        }
        if began.elapsed() > std::time::Duration::from_millis(2500) {
            return None;
        }
        std::thread::sleep(step);
    }
    let started = std::time::Instant::now();
    let mut back = None;
    while started.elapsed() < std::time::Duration::from_secs(60) && !turn_halted() {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let s = bridge_get("/state", 3);
        if down(&s) {
            continue;
        }
        // Back on the link. The parameters are read again after a boot; a slow read does not fail the start.
        let since = *back.get_or_insert_with(std::time::Instant::now);
        if s["params_complete"].as_bool() == Some(true) || since.elapsed() > std::time::Duration::from_secs(20) {
            return Some(true);
        }
    }
    back.map(|_| true).or(Some(false))
}

fn sitl_stop_tool(tx: &Sender<Cmd>) -> Value {
    if tx.send(Cmd::SitlStop).is_err() {
        return json!({ "ok": false, "error": "The link loop is not running." });
    }
    std::thread::sleep(std::time::Duration::from_millis(800));
    let mut out = sitl_state_json(&bridge_get("/state", 3));
    out["ok"] = json!(true);
    out
}
