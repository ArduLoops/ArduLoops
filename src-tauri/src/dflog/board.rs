// A board made from a flight log: what the log says about the board that wrote it.

/// The board a log was written by: the hardware id and board name from the boot message
/// ("MatekH743-bdshot 00310049 32335117 37353639"), the board id (VER.APJ), the vehicle type from the
/// firmware line, and the last value of every PARM row.
pub fn log_identity_bytes(bytes: &[u8]) -> Result<crate::db::LogBoard, String> {
    let formats = parse_formats(bytes);
    if formats.is_empty() {
        return Err("No message format headers found in log".into());
    }
    let mut incomplete = false;
    let mut params: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    let (mut key, mut board_name, mut firmware, mut board_id) = (String::new(), String::new(), String::new(), 0i64);
    walk_only(bytes, &formats, &["MSG", "PARM", "VER"], |fmt, _, values| match fmt.name.as_str() {
        "PARM" => {
            if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                params.insert(name, value);
            }
        }
        "VER" => {
            if let Some(fws) = field_str(fmt, values, "FWS").filter(|s| !s.is_empty()) {
                firmware = fws;
            }
            if let Some(apj) = field_f64(fmt, values, "APJ").filter(|v| *v > 0.0) {
                board_id = apj as i64;
            }
        }
        "MSG" => {
            let Some(text) = field_str(fmt, values, "Message") else { return };
            if firmware.is_empty() && text.starts_with("Ardu") {
                firmware = text.clone();
            }
            if key.is_empty() {
                if let Some((name, uid)) = boot_board_line(&text) {
                    board_name = name;
                    key = uid;
                }
            }
        }
        _ => {}
    }, &mut incomplete);
    let vehicle = if firmware.contains("Plane") {
        "plane"
    } else if firmware.contains("Copter") {
        "copter"
    } else if firmware.contains("Rover") {
        "rover"
    } else if firmware.contains("Sub") {
        "sub"
    } else {
        ""
    };
    Ok(crate::db::LogBoard { key, board_name, board_id, vehicle: vehicle.to_string(), params })
}

/// "MatekH743-bdshot 00310049 32335117 37353639" → ("MatekH743-bdshot", "003100493233511737353639"):
/// a board name, then the hardware id as groups of hex digits.
fn boot_board_line(text: &str) -> Option<(String, String)> {
    let mut words = text.split_whitespace();
    let name = words.next()?;
    let groups: Vec<&str> = words.collect();
    if groups.len() < 2 || !groups.iter().all(|g| g.len() == 8 && g.chars().all(|c| c.is_ascii_hexdigit())) {
        return None;
    }
    if name.contains(':') {
        return None;
    }
    Some((name.to_string(), groups.concat().to_ascii_uppercase()))
}

/// The board a stored log would make, for the form before it is made: its id, name, vehicle type,
/// what is saved for it already, and the log parameters the profile form starts from.
pub fn board_from_log_preview(id: &str) -> Value {
    let bytes = match read_id(id) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    let mut board = match log_identity_bytes(&bytes) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    if board.key.is_empty() {
        board.key = folder_key(id);
    }
    let keep = |name: &str| {
        matches!(name, "FRAME_CLASS" | "FRAME_TYPE" | "Q_ENABLE" | "BATT_CAPACITY" | "MOT_BAT_VOLT_MAX" | "ARSPD_TYPE" | "ARSPD_USE")
            || (name.starts_with("SERVO") && name.ends_with("_FUNCTION"))
    };
    let params: serde_json::Map<String, Value> = board.params.iter().filter(|(n, _)| keep(n)).map(|(n, v)| (n.clone(), json!(v))).collect();
    let saved = if board.key.is_empty() { None } else { crate::db::saved_board_note(&board.key) };
    json!({
        "ok": !board.key.is_empty() && !board.vehicle.is_empty(),
        "key": board.key,
        "board_name": board.board_name,
        "vehicle": board.vehicle,
        "params_count": board.params.len(),
        "params": params,
        "exists": saved.is_some(),
        "comment": saved.as_ref().map(|s| s.0.clone()).unwrap_or_default(),
        "profile": saved.map(|s| s.1).unwrap_or(Value::Null),
        "error": if board.key.is_empty() { json!("no_id") } else if board.vehicle.is_empty() { json!("no_vehicle") } else { Value::Null },
    })
}

/// The board id a downloaded log's folder names (logs/<uid>/…), or "" for a log loaded from elsewhere.
fn folder_key(id: &str) -> String {
    let dir = id.rsplit_once(['/', '\\']).map(|(d, _)| d.rsplit(['/', '\\']).next().unwrap_or(d)).unwrap_or("");
    let key: String = dir.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
    if dir == "imported" || key.len() < 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) { String::new() } else { key }
}

/// Makes a saved board from a stored log (db::board_from_log). A log loaded from elsewhere
/// (`imported/…`) is also copied under the board's folder, so the board's Logs list has it.
pub fn board_from_log(id: &str, comment: Option<&str>, profile: Option<&Value>) -> Value {
    let id = id.replace('\\', "/");
    let id = id.as_str();
    let bytes = match read_id(id) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    let mut board = match log_identity_bytes(&bytes) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    // A log with no boot line is known by the board folder it was downloaded into.
    if board.key.is_empty() {
        board.key = folder_key(id);
    }
    let dir = id.rsplit_once(['/', '\\']).map(|(d, _)| d.rsplit(['/', '\\']).next().unwrap_or(d)).unwrap_or("");
    if board.key.is_empty() {
        return json!({ "ok": false, "error": "The log carries no board hardware id (no boot line with the board's id, and it is not in a board's folder), so it cannot be told which board wrote it." });
    }
    if board.vehicle.is_empty() {
        return json!({ "ok": false, "error": "The log names no vehicle type (no VER or firmware line)." });
    }
    let mut copied = Value::Null;
    if dir == "imported" {
        if let (Ok(src), Some((_, file))) = (resolve(id), id.rsplit_once(['/', '\\'])) {
            let target = logs_root().join(&board.key).join(file);
            if !target.exists() && fs::create_dir_all(logs_root().join(&board.key)).is_ok() && fs::copy(&src, &target).is_ok() {
                copied = json!(format!("{}/{}", board.key, file));
            }
        }
    }
    match crate::db::board_from_log(&board, id, comment, profile) {
        Ok(mut out) => {
            out["ok"] = json!(true);
            if !copied.is_null() {
                out["log_copied_to"] = copied;
            }
            out
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}
