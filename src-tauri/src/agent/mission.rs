// Mission tools: read the vehicle's mission, and edits that wait for a card.
//
// The mission that flies is the one on the board, so these tools read it over the link and
// upload a whole new mission once the user approves. The Mission screen follows the board
// after an approved upload.

/// Metres per degree of latitude, as the Mission screen uses.
const MISSION_M_PER_DEG: f64 = 111_320.0;

/// The item carries a place.
fn mission_positioned(kind: &str) -> bool {
    crate::mission_catalog::by_kind(kind).is_some_and(|c| c.loc)
}

/// Where the vehicle flies to: a navigation item with a place of its own. A takeoff climbs
/// where the vehicle is, so it is not one.
fn mission_nav(kind: &str) -> bool {
    !matches!(kind, "takeoff" | "vtol_takeoff") && crate::mission_catalog::by_kind(kind).is_some_and(|c| c.loc && c.nav())
}

/// MAV_FRAME of an altitude: 3 and 6 are above home, 0 and 5 above sea level, 10 and 11 above terrain.
fn mission_frame_name(frame: u64) -> &'static str {
    match frame {
        2 => "mission",
        3 | 6 => "relative",
        0 | 5 => "absolute",
        10 | 11 => "terrain",
        _ => "other",
    }
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

/// Mission fields travel as f32: 584.09 arrives as 584.0899658203125. Four decimals keep every real value.
fn tidy(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// A place given as 0, 0 means "here" to ArduPilot (a takeoff or a land where the vehicle is).
fn mission_here(lat: f64, lon: f64) -> bool {
    lat.abs() < 1e-7 && lon.abs() < 1e-7
}

/// The board's items as upload items. A command that is not in the catalog, or a frame the
/// upload cannot write, stops the edit: a rewrite must not drop or move anything silently.
fn mission_from_board(board: &[Value]) -> Result<Vec<Value>, String> {
    if board.is_empty() {
        return Err("The vehicle has no mission. Upload one from the Mission screen first.".into());
    }
    let mut items = Vec::with_capacity(board.len());
    for (i, it) in board.iter().enumerate() {
        let cmd = num(it, "cmd") as u32;
        let seq = it.get("seq").and_then(|v| v.as_u64()).unwrap_or(i as u64);
        let Some(c) = crate::mission_catalog::by_id(cmd) else {
            return Err(format!("Item {seq} is MAV_CMD {cmd}, which ArduPilot does not store in a mission. Edit this mission in a ground station that knows it."));
        };
        let mut item = json!({
            "kind": c.kind,
            "lat": num(it, "lat"),
            "lon": num(it, "lon"),
            "alt": if i == 0 { 0.0 } else { num(it, "alt") },
            "p1": num(it, "p1"),
            "p2": num(it, "p2"),
            "p3": num(it, "p3"),
            "p4": num(it, "p4"),
        });
        if c.loc && i > 0 {
            let frame = mission_frame_name(it.get("frame").and_then(|v| v.as_u64()).unwrap_or(3));
            if !matches!(frame, "relative" | "absolute" | "terrain") {
                return Err(format!("Item {seq} ({}) has a {frame} frame, which these tools cannot write.", c.kind));
            }
            if frame != "relative" {
                item["frame"] = json!(frame);
            }
        }
        if !c.loc {
            // Values an item without a place carries in x, y, z (camera, gimbal, script arguments).
            item["lat"] = json!(0.0);
            item["lon"] = json!(0.0);
            item["alt"] = json!(0.0);
            for f in &c.xyz {
                let v = match f.f.as_str() {
                    "x" => num(it, "x"),
                    "y" => num(it, "y"),
                    _ => num(it, "alt"),
                };
                item[f.f.as_str()] = json!(v);
            }
        }
        items.push(item);
    }
    Ok(items)
}

/// The mission for the model: each item named, with its frame and place, or the values it carries.
fn mission_listing(board: &[Value]) -> Vec<Value> {
    board
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let cmd = num(it, "cmd") as u32;
            let c = crate::mission_catalog::by_id(cmd);
            let mut row = json!({
                "seq": it.get("seq").and_then(|v| v.as_u64()).unwrap_or(i as u64),
                "kind": c.map(|c| json!(c.kind)).unwrap_or_else(|| json!(format!("MAV_CMD {cmd}"))),
                "p1": tidy(num(it, "p1")),
                "p2": tidy(num(it, "p2")),
                "p3": tidy(num(it, "p3")),
                "p4": tidy(num(it, "p4")),
            });
            if c.is_none_or(|c| c.loc) || i == 0 {
                row["frame"] = json!(mission_frame_name(it.get("frame").and_then(|v| v.as_u64()).unwrap_or(0)));
                row["lat"] = json!(num(it, "lat"));
                row["lon"] = json!(num(it, "lon"));
                row["alt"] = json!(tidy(num(it, "alt")));
            }
            if let Some(c) = c {
                for f in &c.xyz {
                    // x and y may be degrees: seven decimals, as MAVLink carries them.
                    let v = match f.f.as_str() {
                        "x" => (num(it, "x") * 1e7).round() / 1e7,
                        "y" => (num(it, "y") * 1e7).round() / 1e7,
                        _ => tidy(num(it, "alt")),
                    };
                    row[f.f.as_str()] = json!(v);
                }
            }
            row
        })
        .collect()
}

/// Where the mission starts: the first place it flies to. A takeoff climbs where the vehicle is
/// (ArduPilot ignores its place, and the Mission screen stamps it with home), so it is not the start.
fn mission_start(items: &[Value]) -> Option<(f64, f64, usize)> {
    items.iter().enumerate().skip(1).find_map(|(i, it)| {
        let (lat, lon) = (num(it, "lat"), num(it, "lon"));
        (mission_nav(it["kind"].as_str().unwrap_or("")) && !mission_here(lat, lon)).then_some((lat, lon, i))
    })
}

fn mission_offset_m(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let north = (to.0 - from.0) * MISSION_M_PER_DEG;
    let east = (to.1 - from.1) * MISSION_M_PER_DEG * from.0.to_radians().cos();
    (east, north)
}

/// Every place moves with the start onto home, keeping its distance and bearing from the start
/// in metres. Altitudes are above home, so they stay as they are. Item 0 becomes home.
fn mission_to_home(items: &[Value], home: (f64, f64)) -> Result<(Vec<Value>, Value), String> {
    let Some((lat0, lon0, start_seq)) = mission_start(items) else {
        return Err("The mission has no place to move: no waypoint, loiter or landing with a place.".into());
    };
    if let Some((i, _)) = items.iter().enumerate().skip(1).find(|(_, it)| it["frame"] == "absolute" && !mission_here(num(it, "lat"), num(it, "lon"))) {
        return Err(format!("Item {i} has an altitude above sea level. Moved to another place it would not keep its height above the ground, so this mission is not moved."));
    }
    let (shift_e, shift_n) = mission_offset_m((lat0, lon0), home);
    let cos_home = home.0.to_radians().cos().max(1e-6);
    let mut moved = 0usize;
    let mut out = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let mut next = it.clone();
        let kind = it["kind"].as_str().unwrap_or("");
        if i == 0 || (kind == "takeoff" && !mission_here(num(it, "lat"), num(it, "lon"))) {
            // Home, and a takeoff with a place: both are where the vehicle starts, which is home.
            next["lat"] = json!(home.0);
            next["lon"] = json!(home.1);
        } else if mission_positioned(kind) && !mission_here(num(it, "lat"), num(it, "lon")) {
            let (e, n) = mission_offset_m((lat0, lon0), (num(it, "lat"), num(it, "lon")));
            let lat = home.0 + n / MISSION_M_PER_DEG;
            let mut lon = home.1 + e / (MISSION_M_PER_DEG * cos_home);
            if lon > 180.0 {
                lon -= 360.0;
            } else if lon < -180.0 {
                lon += 360.0;
            }
            if lat.abs() > 90.0 {
                return Err(format!("Item {i} would land past the pole."));
            }
            next["lat"] = json!(lat);
            next["lon"] = json!(lon);
            moved += 1;
        }
        out.push(next);
    }
    let distance = shift_e.hypot(shift_n);
    let bearing = (shift_e.atan2(shift_n).to_degrees() + 360.0) % 360.0;
    let start_to = (num(&out[start_seq], "lat"), num(&out[start_seq], "lon"));
    let takeoff = items.iter().skip(1).any(|it| it["kind"] == "takeoff");
    Ok((out, json!({
        "moved_items": moved,
        "start_item": start_seq,
        "start_kind": items[start_seq]["kind"],
        "start_from": { "lat": lat0, "lon": lon0 },
        "start_to": { "lat": start_to.0, "lon": start_to.1 },
        "takeoff": if takeoff { json!("at home") } else { Value::Null },
        "shift_m": (distance * 10.0).round() / 10.0,
        "shift_bearing_deg": bearing.round(),
        "altitudes": "unchanged (above home, or above terrain where the item says so)",
    })))
}

/// Plain waypoints become NAV_SPLINE_WAYPOINT, with their hold time. `only` limits it to those items.
fn mission_to_splines(items: &[Value], only: &[u64]) -> Result<(Vec<Value>, Value), String> {
    for seq in only {
        let kind = items.get(*seq as usize).and_then(|it| it["kind"].as_str()).unwrap_or("");
        if *seq == 0 || kind != "waypoint" {
            return Err(format!("Item {seq} is not a waypoint the mission flies through (it is {}).", if *seq == 0 { "home" } else if kind.is_empty() { "missing" } else { kind }));
        }
    }
    let mut converted = Vec::new();
    let out = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let mut next = it.clone();
            let pick = only.is_empty() || only.contains(&(i as u64));
            if i > 0 && pick && it["kind"] == "waypoint" && !mission_here(num(it, "lat"), num(it, "lon")) {
                next["kind"] = json!("spline");
                next["p2"] = json!(0.0);
                converted.push(i);
            }
            next
        })
        .collect::<Vec<_>>();
    if converted.is_empty() {
        return Err("There is no plain waypoint to turn into a spline.".into());
    }
    Ok((out, json!({ "converted_items": converted })))
}

/// A command only one vehicle type runs is refused on the others (a spline on ArduPlane is
/// refused by ArduPilot itself; the rest it would store and not fly).
fn mission_vehicle_check(items: &[Value], frame: &str) -> Result<(), String> {
    if !matches!(frame, "copter" | "plane" | "rover") {
        return Ok(());
    }
    for (i, it) in items.iter().enumerate() {
        let kind = it["kind"].as_str().unwrap_or("");
        let Some(c) = crate::mission_catalog::by_kind(kind).filter(|c| !c.runs_on(frame)) else {
            continue;
        };
        let name = |v: &str| match v {
            "copter" => "ArduCopter",
            "plane" => "ArduPlane",
            _ => "Rover",
        };
        return Err(match c.only.as_deref() {
            Some(only) => format!("Item {i}: `{kind}` is a {} command; this vehicle is {}.", name(only), name(frame)),
            None => format!("Item {i}: {} skips `{kind}` in a mission.", name(frame)),
        });
    }
    Ok(())
}

/// The items as the upload reads them, checked by the same rules as the Mission screen's upload.
fn mission_items_check(items: &[Value]) -> Result<(), String> {
    if items.len() < 2 {
        return Err("A mission needs home and at least one item.".into());
    }
    let parsed: Vec<crate::link::MissionItem> = items
        .iter()
        .map(|it| serde_json::from_value(it.clone()).map_err(|e| format!("Bad mission item: {e}")))
        .collect::<Result<_, _>>()?;
    crate::http::mission_items_ok(&parsed).map_err(|e| e.to_string())
}

/// Explicit items for `replace`, starting with home: a catalog kind, its place or values, and params.
fn mission_replace_items(args: &Value, home: Option<(f64, f64)>) -> Result<Vec<Value>, String> {
    let Some(list) = args.get("items").and_then(|v| v.as_array()) else {
        return Err("`replace` needs `items`, starting with item 0 (home).".into());
    };
    let mut out = Vec::with_capacity(list.len());
    for (i, it) in list.iter().enumerate() {
        let kind = it["kind"].as_str().unwrap_or("");
        let Some(c) = crate::mission_catalog::by_kind(kind) else {
            return Err(format!("Item {i}: `{kind}` is not a mission kind. The `kind` enum of `mission_edit` lists them."));
        };
        let mut item = json!({
            "kind": kind,
            "lat": if c.loc { num(it, "lat") } else { 0.0 },
            "lon": if c.loc { num(it, "lon") } else { 0.0 },
            "alt": if i == 0 || !c.loc { 0.0 } else { num(it, "alt") },
            "p1": num(it, "p1"),
            "p2": num(it, "p2"),
            "p3": num(it, "p3"),
            "p4": num(it, "p4"),
        });
        if c.loc && i > 0 {
            if let Some(frame) = it["frame"].as_str().filter(|f| *f != "relative") {
                item["frame"] = json!(frame);
            }
        }
        for f in &c.xyz {
            item[f.f.as_str()] = json!(num(it, f.f.as_str()));
        }
        if i == 0 {
            if kind != "waypoint" {
                return Err("Item 0 is home and must be a waypoint.".into());
            }
            if let Some((lat, lon)) = home {
                item["lat"] = json!(lat);
                item["lon"] = json!(lon);
            }
        }
        out.push(item);
    }
    Ok(out)
}

fn mission_home(sample: &Sample) -> Option<(f64, f64)> {
    match (sample.home_lat, sample.home_lon) {
        (Some(lat), Some(lon)) if lat.is_finite() && lon.is_finite() && !mission_here(lat, lon) => Some((lat, lon)),
        _ => None,
    }
}

fn mission_board() -> Result<Vec<Value>, String> {
    let got = bridge_get("/mission", 190);
    if got.get("ok") == Some(&Value::Bool(true)) {
        return Ok(got.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default());
    }
    Err(got.get("message").or_else(|| got.get("error")).and_then(|v| v.as_str()).unwrap_or("Could not read the mission").to_string())
}

fn mission_read_tool(sample: &Sample) -> Value {
    if !sample.ok {
        return json!({ "ok": false, "error": "No vehicle is linked." });
    }
    let board = match mission_board() {
        Ok(board) => board,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    // The turn's sample is taken when the message is sent; HOME_POSITION can arrive after that.
    let home = mission_home(sample).or_else(|| {
        let s = bridge_get("/state", 3);
        match (s["home_lat"].as_f64(), s["home_lon"].as_f64()) {
            (Some(lat), Some(lon)) if !mission_here(lat, lon) => Some((lat, lon)),
            _ => None,
        }
    });
    let mut out = json!({
        "ok": true,
        "count": board.len(),
        "items": mission_listing(&board),
        "home": home.map(|(lat, lon)| json!({ "lat": lat, "lon": lon })),
        "vehicle": sample.frame,
    });
    if let Ok(items) = mission_from_board(&board) {
        out["editable"] = json!(true);
        if let Some((lat, lon, seq)) = mission_start(&items) {
            out["start"] = json!({ "item": seq, "lat": lat, "lon": lon });
            if let Some(h) = home {
                let (e, n) = mission_offset_m(h, (lat, lon));
                out["start_from_home_m"] = json!((e.hypot(n) * 10.0).round() / 10.0);
            }
        }
    } else if let Err(error) = mission_from_board(&board) {
        out["editable"] = json!(false);
        out["why_not_editable"] = json!(error);
    }
    out
}

/// Builds the new mission and holds it for the card. Nothing is uploaded here.
fn mission_edit_plan(op: &str, args: &Value, board: &[Value], frame: &str, home: Option<(f64, f64)>) -> Result<(Vec<Value>, Value), String> {
    let (items, mut summary) = match op {
        "splines" => {
            if frame != "copter" {
                return Err("Spline waypoints are an ArduCopter feature. ArduPlane and Rover do not fly NAV_SPLINE_WAYPOINT.".into());
            }
            let only: Vec<u64> = args.get("seqs").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).collect()).unwrap_or_default();
            mission_to_splines(&mission_from_board(board)?, &only)?
        }
        "move_to_home" => {
            let Some(home) = home else {
                return Err("The vehicle has no home position yet. Wait for a GPS fix, or set home first.".into());
            };
            mission_to_home(&mission_from_board(board)?, home)?
        }
        "replace" => (mission_replace_items(args, home)?, json!({})),
        _ => return Err("op must be splines, move_to_home, or replace".into()),
    };
    mission_vehicle_check(&items, frame)?;
    mission_items_check(&items)?;
    summary["op"] = json!(op);
    // A replacement does not read the mission it takes the place of.
    if op != "replace" {
        summary["items_before"] = json!(board.len());
    }
    summary["items_after"] = json!(items.len());
    Ok((items, summary))
}

fn mission_edit_tool(args: &Value, sample: &Sample, c: &Connection, chat: &str) -> Value {
    let op = args["op"].as_str().unwrap_or("").trim();
    let reason = args["reason"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() {
        return json!({ "ok": false, "error": "reason is required" });
    }
    if reason.chars().count() > 400 {
        return json!({ "ok": false, "error": "reason is longer than 400 characters" });
    }
    if !sample.ok {
        return json!({ "ok": false, "error": "No vehicle is linked." });
    }
    if sample.armed {
        return json!({ "ok": false, "error": "The vehicle is armed. Change the mission on the ground, disarmed." });
    }
    let board = if op == "replace" {
        Vec::new()
    } else {
        match mission_board() {
            Ok(board) => board,
            Err(error) => return json!({ "ok": false, "error": error }),
        }
    };
    let (items, summary) = match mission_edit_plan(op, args, &board, &sample.frame, mission_home(sample)) {
        Ok(plan) => plan,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let payload = json!({ "op": op, "items": items, "summary": summary }).to_string();
    let old = (op != "replace").then_some(board.len() as f64);
    let mut result = apply_or_hold(c, sample, chat, "mission", op, old, items.len() as f64, &reason, &payload);
    let held = is_held(&result);
    let change = mission_change_text(&summary);
    if let Some(obj) = result.as_object_mut() {
        obj.insert("summary".into(), summary);
        obj.insert("change".into(), json!(change));
        if held {
            obj.insert("note".into(), json!("Nothing was uploaded. Approve or reject the card in the ArduLoops chat."));
        }
    }
    result
}

/// One sentence on what the held edit changes, for the model to pass on.
fn mission_change_text(summary: &Value) -> String {
    match summary["op"].as_str().unwrap_or("") {
        "move_to_home" => format!(
            "The start, item {} ({}), moves from {:.6}, {:.6} onto home {:.6}, {:.6}: {} m toward {}°. Every other place moves the same way ({} items moved).{} Altitudes are unchanged.",
            summary["start_item"],
            summary["start_kind"].as_str().unwrap_or("waypoint"),
            num(&summary["start_from"], "lat"),
            num(&summary["start_from"], "lon"),
            num(&summary["start_to"], "lat"),
            num(&summary["start_to"], "lon"),
            num(summary, "shift_m"),
            num(summary, "shift_bearing_deg"),
            summary["moved_items"],
            if summary["takeoff"].is_null() { "" } else { " The takeoff is at home." },
        ),
        "splines" => format!(
            "Items {} become spline waypoints. Places, altitudes and hold times are unchanged.",
            summary["converted_items"].as_array().map(|a| a.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default()
        ),
        _ => format!("The whole mission is replaced. It has {} items now, home (item 0) included.", summary["items_after"]),
    }
}

/// Uploads a held mission once the user approved it.
fn mission_upload(payload: &str) -> Value {
    let args: Value = serde_json::from_str(payload).unwrap_or_else(|_| json!({}));
    let items = args.get("items").cloned().unwrap_or_else(|| json!([]));
    if let Err(error) = mission_items_check(items.as_array().map(Vec::as_slice).unwrap_or(&[])) {
        return json!({ "ok": false, "error": error });
    }
    let sent = bridge_post("/mission", &json!({ "items": items }), 20);
    if sent.get("ok") == Some(&Value::Bool(true)) {
        return json!({ "ok": true, "message": "Mission uploaded" });
    }
    let error = sent.get("message").or_else(|| sent.get("error")).and_then(|v| v.as_str()).unwrap_or("The vehicle refused the mission");
    json!({ "ok": false, "error": error })
}
