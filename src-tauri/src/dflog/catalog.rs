// Local log list, inspect, schema, query, and the compute entry.


const HEAD1: u8 = 0xA3;
const HEAD2: u8 = 0x95;
const FMT_TYPE: u8 = 128;

struct Fmt {
    length: usize,
    name: String,
    format: String,
    labels: Vec<String>,
}

pub fn logs_root() -> PathBuf {
    data_dir().join("logs")
}

pub fn list_logs() -> Value {
    let root = logs_root();
    let mut rows = Vec::new();
    let before = read_facts();
    let mut facts = before.clone();
    let Ok(vehicles) = fs::read_dir(&root) else {
        return json!({ "source": "downloaded", "logs": rows });
    };
    let mut on_disk = std::collections::BTreeSet::new();
    for vehicle in vehicles.flatten() {
        let Ok(files) = fs::read_dir(vehicle.path()) else { continue };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                continue;
            }
            let Ok(rel) = path.strip_prefix(&root) else { continue };
            let id = rel.to_string_lossy().replace('\\', "/");
            let meta = file.metadata().ok();
            let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let saved_at = modified.and_then(system_rfc3339);
            let mtime = modified
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fact = log_fact(&mut facts, &path, &id, bytes, mtime);
            on_disk.insert(id.clone());
            rows.push(json!({
                "id": id,
                "bytes": bytes,
                "source": "downloaded",
                "onboard_id": onboard_id(&id),
                "saved_at": saved_at,
                "flight_utc": fact["flight_utc"],
                "board": fact["board"],
            }));
            if let Some(obj) = rows.last_mut().and_then(|row| row.as_object_mut()) {
                merge_name_parts(obj, &id);
            }
        }
    }
    let mut read_now = facts;
    read_now.retain(|id, fact| before.get(id) != Some(fact));
    if !read_now.is_empty() || before.keys().any(|id| !on_disk.contains(id)) {
        change_facts(|stored| {
            add_facts(stored, read_now);
            stored.retain(|id, _| on_disk.contains(id) || root.join(id).is_file());
        });
    }
    rows.sort_by(|a, b| {
        b["saved_at"].as_str().unwrap_or("").cmp(a["saved_at"].as_str().unwrap_or(""))
            .then(b["onboard_id"].as_u64().unwrap_or(0).cmp(&a["onboard_id"].as_u64().unwrap_or(0)))
    });
    json!({
        "source": "downloaded",
        "note": concat!(
            "These files are already on this computer. ",
            "The first row is the newest download. ",
            "A new id is {vehicle}/{sha256_16}_{YYYYMMDDHHMMSS}_{onboard_id}.bin. ",
            "sha256_16 is the hash of the file contents when the name carries it. ",
            "vehicle is the directory, the boot uid used when the file was stored. ",
            "A file loaded from this computer uses the boot uid written in that log. ",
            "A file loaded from this computer is named {sha256_16}_{its own file name}.bin, and original_name is that file name. ",
            "A log with no boot uid is stored under imported. ",
            "The stamp is the flight time in UTC, or the vehicle log time when the file has no GPS time. ",
            "onboard_id is the number on the vehicle, and the hash is the file contents, so the same onboard number does not replace a different recording. ",
            "Older files may still be named {sha256_16}-{onboard_id}.bin, log-#####.bin, or any user-provided name. ",
            "A log-##### name has no sha256_16. ",
            "saved_at is when it was stored here. ",
            "flight_utc is the first GPS time in the file, or null. ",
            "board is the board name in the startup line of that log, or null. ",
            "This is not the on-board list; that is vehicle_logs.",
        ),
        "logs": rows,
    })
}

const IMPORT_LIMIT: usize = 512 * 1024 * 1024;

/// Store a DataFlash file the user picked as `{sha256_16}_{its own name}.bin`, so the
/// user sees which file it is. SD cards reuse names like 00000045.BIN, and the hash
/// keeps those apart. The same bytes keep the id they already have.
pub fn import_log(bytes: &[u8], original: &str) -> Result<Value, String> {
    if bytes.len() < 3 || bytes[0] != HEAD1 || bytes[1] != HEAD2 {
        return Err("This file is not a DataFlash log.".into());
    }
    if bytes.len() > IMPORT_LIMIT {
        return Err("This log is larger than 512 MB.".into());
    }
    let auto = downloaded_log_name(0, bytes, 0);
    let hash = auto.split('_').next().unwrap_or("").to_string();
    if let Some(id) = find_stored_hash(&hash) {
        return Ok(json!({ "ok": true, "id": id }));
    }
    let name = match imported_stem(original) {
        Some(stem) if stem.starts_with(&hash) => format!("{stem}.bin"),
        Some(stem) => format!("{hash}_{stem}.bin"),
        None => auto,
    };
    let vehicle = vehicle_dir(bytes);
    let dir = logs_root().join(&vehicle);
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let path = dir.join(&name);
    fs::write(&path, bytes).map_err(|err| err.to_string())?;
    Ok(json!({ "ok": true, "id": format!("{vehicle}/{name}") }))
}

/// The picked file's name without its folder and .bin. Characters other than
/// letters, digits, '-', '_' and '.' become '_'.
fn imported_stem(original: &str) -> Option<String> {
    let name = original.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("bin") => stem,
        _ => name,
    };
    let clean: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .take(80)
        .collect();
    let clean = clean.trim_matches(['.', '_']).to_string();
    (!clean.is_empty()).then_some(clean)
}

/// The board name and boot uid of the startup line, such as
/// `JHEM_JHEF405 002F0035 4D535012 20303932`. That line is not always near the
/// start: stored logs have it anywhere from 80 KB to 10 MB in.
fn boot_line(bytes: &[u8]) -> Option<(String, String)> {
    let formats = parse_formats(bytes);
    let mut found = None;
    find_record(bytes, &formats, "MSG", |fmt, values| {
        let Some(text) = field_str(fmt, values, "Message") else { return false };
        let Some(identity) = crate::link::boot_identity(&text) else { return false };
        found = Some(identity);
        true
    });
    found
}

/// Directory name for a file the user loaded: the boot uid written in the log.
pub(crate) fn vehicle_dir(bytes: &[u8]) -> String {
    let uid = boot_line(bytes).map(|(_, uid)| uid).unwrap_or_default();
    let key: String = uid.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if key.is_empty() { "imported".to_string() } else { key }
}

/// What the log list shows that needs a whole-file read: the first GPS time and
/// the board name. Kept in `logs/.facts.json` while the size and mtime match.
fn facts_path() -> PathBuf {
    logs_root().join(".facts.json")
}

fn read_facts() -> serde_json::Map<String, Value> {
    fs::read(facts_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// Adds what a list read from the files. A row stored meanwhile for the same file stays: it may have a scan by now.
fn add_facts(stored: &mut serde_json::Map<String, Value>, read_now: serde_json::Map<String, Value>) {
    for (id, fact) in read_now {
        let same_file = |old: &Value| old["bytes"] == fact["bytes"] && old["mtime"] == fact["mtime"];
        if !stored.get(&id).is_some_and(same_file) {
            stored.insert(id, fact);
        }
    }
}

/// Changes the stored facts, one writer at a time. The file is put in place whole: a reader beside it sees the old
/// facts or the new ones, never a part of them, which would read as no facts at all.
fn change_facts(change: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    static FACTS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = FACTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut facts = read_facts();
    change(&mut facts);
    let path = facts_path();
    let tmp = path.with_extension("json.tmp");
    let raw = Value::Object(facts).to_string();
    if fs::write(&tmp, &raw).is_err() || fs::rename(&tmp, &path).is_err() {
        let _ = fs::write(&path, raw);
    }
}

fn log_fact(facts: &mut serde_json::Map<String, Value>, path: &std::path::Path, id: &str, bytes: u64, mtime: u64) -> Value {
    if let Some(hit) = facts.get(id) {
        if hit["bytes"].as_u64() == Some(bytes) && hit["mtime"].as_u64() == Some(mtime) {
            return hit.clone();
        }
    }
    let data = fs::read(path).unwrap_or_default();
    let fact = json!({
        "bytes": bytes,
        "mtime": mtime,
        "flight_utc": first_flight_utc(&data),
        "board": boot_line(&data).map(|(name, _)| name).filter(|name| !name.is_empty()),
    });
    facts.insert(id.to_string(), fact.clone());
    fact
}

fn find_stored_hash(hash: &str) -> Option<String> {
    if hash.len() != 16 {
        return None;
    }
    stored_hash_under(&logs_root(), hash)
}

fn stored_hash_under(root: &std::path::Path, hash: &str) -> Option<String> {
    for vehicle in fs::read_dir(root).ok()?.flatten() {
        // `.facts.json` stands beside the vehicle folders.
        let Ok(files) = fs::read_dir(vehicle.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let mark = name.as_bytes().get(hash.len()).copied();
            if name.starts_with(hash) && (mark == Some(b'_') || mark == Some(b'-')) && name.ends_with(".bin") {
                let path = file.path();
                let rel = path.strip_prefix(root).ok()?;
                return Some(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

/// Open the system file browser with this downloaded log selected.
pub fn reveal(id: &str) -> Result<(), String> {
    let path = resolve(id)?;
    reveal_path(&path).map_err(|err| err.to_string())
}

#[cfg(windows)]
fn reveal_path(path: &std::path::Path) -> std::io::Result<()> {
    std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
fn reveal_path(path: &std::path::Path) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(path);
    std::process::Command::new("xdg-open").arg(dir).spawn().map(|_| ())
}

pub fn resolve(id: &str) -> Result<PathBuf, String> {
    // A log that is only in the account's cloud storage is downloaded when something reads it.
    if let Some(hash) = id.strip_prefix("cloud:") {
        let local = crate::cloud::download(hash)?;
        return resolve(&local);
    }
    if id.is_empty() || id.contains("..") || id.contains(':') || id.starts_with('/') || id.starts_with('\\') {
        return Err("log id is not in local storage".into());
    }
    let path = logs_root().join(id);
    if path.extension().and_then(|e| e.to_str()) != Some("bin") {
        return Err("log id is not in local storage".into());
    }
    let root = logs_root().canonicalize().map_err(|_| "log not found".to_string())?;
    let full = path.canonicalize().map_err(|_| "log not found".to_string())?;
    if !full.starts_with(&root) {
        return Err("log id is not in local storage".into());
    }
    Ok(full)
}

pub fn file_hash(id: &str) -> Option<String> {
    let bytes = read_id(id).ok()?;
    let mut hash = Sha256::new();
    hash.update(&bytes);
    Some(hex_prefix(&hash.finalize()))
}

pub fn inspect(id: &str) -> Value {
    let path = match resolve(id) {
        Ok(path) => path,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error.to_string() }),
    };
    let formats = parse_formats(&bytes);
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut first_us: Option<u64> = None;
    let mut last_us: Option<u64> = None;
    let mut incomplete = false;
    walk(&bytes, &formats, |fmt, _body, values| {
        *counts.entry(fmt.name.clone()).or_insert(0) += 1;
        if let Some(us) = time_us(fmt, values) {
            first_us.get_or_insert(us);
            last_us = Some(us);
        }
    }, &mut incomplete);
    let logging = logging_of(&bytes);
    let mut hash = Sha256::new();
    hash.update(&bytes);
    let digest = hex_prefix(&hash.finalize());
    let (modes, armed) = flight_intervals(&bytes);
    json!({
        "ok": true,
        "id": id,
        "bytes": bytes.len(),
        "sha256_16": digest,
        "counts": counts,
        "first_us": first_us,
        "last_us": last_us,
        "duration_s": match (first_us, last_us) {
            (Some(a), Some(b)) if b >= a => json!((b - a) as f64 / 1_000_000.0),
            _ => Value::Null,
        },
        "tail_incomplete": incomplete,
        "logging": logging,
        "modes": modes,
        "armed": armed,
        "limits": { "query_rows": 200, "fft_samples": 8192 },
        "note": note!(
            "`modes`, `armed`: intervals. state is the number stored in the log, not a flight-mode name; start_us and end_us are the bounds of that stretch, and a later interval with the same state is a separate stretch. The flight in a mode is the overlap of that mode interval and an armed interval. A later compute that passes wider bounds returns that wider interval, not this stretch.",
            "`modes`, `armed` null: that message has no rows.",
            "`counts`: the rows of each message that was written. One that was not does not say the vehicle cannot estimate that quantity, and it does not say another message's controller was off.",
            "`tail_incomplete`: true means the file ended inside a message.",
        ),
    })
}

/// DSF over the whole file. Dp counts writes the backend rejected since this log started.
fn logging_of(bytes: &[u8]) -> Value {
    let formats = parse_formats(bytes);
    let mut rows = 0u64;
    let mut first = None;
    let mut last = None;
    let mut rose = true;
    let mut fmn_min = None;
    let mut incomplete = false;
    walk(bytes, &formats, |fmt, _, values| {
        if fmt.name != "DSF" {
            return;
        }
        rows += 1;
        let Some(dp) = field_u64(fmt, values, "Dp") else { return };
        if last.is_some_and(|prev| dp < prev) {
            rose = false;
        }
        first.get_or_insert(dp);
        last = Some(dp);
        if let Some(fmn) = field_u64(fmt, values, "FMn") {
            fmn_min = Some(fmn_min.map_or(fmn, |have: u64| have.min(fmn)));
        }
    }, &mut incomplete);
    if rows == 0 {
        return json!({
            "message": "DSF",
            "rows": 0,
            "note": note!(
                "DSF was not written. Rejected writes are unknown. That is not a count of zero.",
            ),
        });
    }
    let increase = if rose {
        match (first, last) {
            (Some(a), Some(b)) if b >= a => Value::from(b - a),
            _ => Value::Null,
        }
    } else {
        Value::Null
    };
    let mut note = String::from(note!(
        "`dp_first`: with dp_last, Dp on the first and the last DSF row: the number of writes the backend rejected, counted since this log started. dp_increase is their difference when the counter did not fall. It does not name which message was rejected. It does not say the storage failed. An increase of zero does not mean every requested message is in the file.",
        "`fmn_min`: the smallest free space in the write buffer (DSF.FMn), in bytes. It does not name a full buffer, and it does not name a parameter.",
        "These figures cover the whole file. An interval of DSF is a log_compute on that message.",
    ));
    if !rose {
        note = crate::outline::add_line(&note, "dp_increase is absent because the counter fell. The first and last counts are still dp_first and dp_last.");
    }
    json!({
        "message": "DSF",
        "rows": rows,
        "dp_first": first,
        "dp_last": last,
        "dp_increase": increase,
        "fmn_min": fmn_min,
        "note": note,
    })
}

fn flight_intervals(bytes: &[u8]) -> (Value, Value) {
    let formats = parse_formats(bytes);
    let mut modes: Vec<(u64, i64)> = Vec::new();
    let mut armed: Vec<(u64, i64)> = Vec::new();
    let mut last_us = None;
    let mut incomplete = false;
    walk(bytes, &formats, |fmt, _, values| {
        let Some(us) = time_us(fmt, values) else { return };
        last_us = Some(us);
        let fields: &[&str] = if fmt.name == "MODE" { &["ModeNum", "Mode"] } else if fmt.name == "ARM" { &["ArmState"] } else { return };
        let Some(state) = fields.iter().find_map(|label| field_f64(fmt, values, label)).filter(|n| n.is_finite()) else { return };
        let state = state.round() as i64;
        let events = if fmt.name == "MODE" { &mut modes } else { &mut armed };
        if events.last().is_some_and(|(_, kept)| *kept == state) {
            return;
        }
        events.push((us, state));
    }, &mut incomplete);
    (phase_rows(&modes, last_us), phase_rows(&armed, last_us))
}

fn phase_rows(events: &[(u64, i64)], last_us: Option<u64>) -> Value {
    if events.is_empty() {
        return json!([]);
    }
    let end_default = last_us.unwrap_or(events[events.len() - 1].0);
    let rows: Vec<Value> = events.iter().enumerate().map(|(i, (start, state))| {
        let end = events.get(i + 1).map(|(us, _)| *us).unwrap_or(end_default.max(*start));
        json!({
            "state": state,
            "start_us": start,
            "end_us": end,
            "start_s": (*start as f64 / 1_000_000.0 * 100.0).round() / 100.0,
            "end_s": (end as f64 / 1_000_000.0 * 100.0).round() / 100.0,
        })
    }).collect();
    Value::Array(rows)
}

pub fn schema(id: &str, message: &str) -> Value {
    if let Some(error) = missing_message(message) {
        return error;
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let formats = parse_formats(&bytes);
    let Some(fmt) = formats.values().find(|f| f.name.eq_ignore_ascii_case(message)) else {
        return json!({ "ok": false, "error": "message is not in this log", "known": false });
    };
    let units = column_units(&bytes, message);
    let fields: Vec<_> = fmt.labels.iter().zip(fmt.format.chars()).map(|(label, kind)| {
        let mut field = json!({ "name": label, "type": type_name(kind) });
        if let Some(unit) = units.get(label) {
            field["unit"] = json!(unit);
        }
        field
    }).collect();
    json!({
        "ok": true,
        "message": fmt.name,
        "fields": fields,
        "note": note!(
            "unit is the name this log recorded for that column. A column without one has no unit in the log, and its unit is unknown.",
        ),
    })
}

fn round_logged(value: &Value) -> Value {
    if value.as_i64().is_some() || value.as_u64().is_some() {
        return value.clone();
    }
    let Some(number) = value.as_f64() else {
        return value.clone();
    };
    if !number.is_finite() {
        return Value::Null;
    }
    let text = format!("{number:.4}");
    let trimmed = match text.split_once('.') {
        Some((whole, frac)) => {
            let frac = frac.trim_end_matches('0');
            if frac.is_empty() { whole.to_string() } else { format!("{whole}.{frac}") }
        }
        None => text,
    };
    serde_json::from_str(&trimmed).unwrap_or(Value::Null)
}

pub fn query(id: &str, message: &str, start_us: Option<u64>, end_us: Option<u64>, cursor: u64, limit: u64) -> Value {
    if let Some(error) = missing_message(message) {
        return error;
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let formats = parse_formats(&bytes);
    let Some(wanted) = formats.values().find(|f| f.name.eq_ignore_ascii_case(message)).map(|f| f.name.clone()) else {
        return json!({ "ok": false, "error": "message is not in this log" });
    };
    let limit = limit.clamp(1, 500);
    let mut seen = 0u64;
    let mut rows = Vec::new();
    let mut incomplete = false;
    walk(&bytes, &formats, |fmt, _body, values| {
        if fmt.name != wanted {
            return;
        }
        if let Some(us) = time_us(fmt, values) {
            if start_us.is_some_and(|s| us < s) || end_us.is_some_and(|e| us > e) {
                return;
            }
        }
        if seen >= cursor && (seen - cursor) < limit {
            let mut row = serde_json::Map::new();
            for (label, value) in fmt.labels.iter().zip(values.iter()) {
                row.insert(label.clone(), round_logged(value));
            }
            rows.push(Value::Object(row));
        }
        seen += 1;
    }, &mut incomplete);
    let next = cursor + rows.len() as u64;
    let mut out = json!({
        "ok": true,
        "message": wanted,
        "matched": seen,
        "tail_incomplete": incomplete,
        "rows": rows,
        "note": note!(
            "`next_cursor`: more rows matched than are here; the next page starts there.",
            "`tail_incomplete`: true means the file ended inside a message.",
            "A float is rounded to 4 decimal places. In metres that is 0.1 mm. An integer is unchanged.",
        ),
    });
    if next < seen {
        out["next_cursor"] = json!(next);
    }
    out
}

/// Values recorded in the file's PARM rows. The live set is `list_params`.
pub fn log_params(id: &str, names: &[String], off_default: bool) -> Value {
    if names.is_empty() && !off_default {
        return json!({ "ok": false, "error": "names is required, or off_default true for every parameter that is not at its default, or compare for what differs from another log." });
    }
    if names.len() > 40 {
        return json!({ "ok": false, "error": "at most 40 names" });
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    parm_bytes(&bytes, names, off_default)
}

/// The parameters whose values differ between two logs: `from` in `other`, `to` in `id`.
pub fn log_params_between(id: &str, other: &str, names: &[String]) -> Value {
    let read = |id: &str| read_id(id).map(|bytes| parm_last(&bytes));
    match (read(other), read(id)) {
        (Ok(before), Ok(after)) => {
            let mut out = parm_between(&before, &after, names);
            out["file"] = json!(id);
            out["compare"] = json!(other);
            out
        }
        (Err(error), _) | (_, Err(error)) => json!({ "ok": false, "error": error }),
    }
}

/// The last value each parameter had in a log.
fn parm_last(bytes: &[u8]) -> BTreeMap<String, f64> {
    let mut last = BTreeMap::new();
    let mut incomplete = false;
    walk(bytes, &parse_formats(bytes), |fmt, _, values| {
        if fmt.name != "PARM" {
            return;
        }
        if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value").filter(|value| value.is_finite())) {
            last.insert(name, value);
        }
    }, &mut incomplete);
    last
}

fn parm_between(before: &BTreeMap<String, f64>, after: &BTreeMap<String, f64>, names: &[String]) -> Value {
    if before.is_empty() || after.is_empty() {
        return json!({ "ok": false, "error": "one of the two logs has no parameters in it", "known": false });
    }
    let asked = |name: &str| names.is_empty() || names.iter().any(|pattern| parm_glob(pattern, name));
    let rows: Vec<Value> = param_changes(before, after).into_iter().filter(|row| row["name"].as_str().is_some_and(asked)).collect();
    let only = |a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>| a.keys().filter(|name| !b.contains_key(*name) && asked(name)).count();
    json!({
        "ok": true,
        "differ": rows.len(),
        "params": rows.iter().take(PARM_ROWS_MAX).collect::<Vec<_>>(),
        "truncated": rows.len() > PARM_ROWS_MAX,
        "only_in_compare": only(before, after),
        "only_in_file": only(after, before),
        "note": note!(
            "`from`, `to`: from is the last value in the log named by compare, to the last value in file. Neither is the live value; that is get_param.",
            "Values the firmware writes itself at a start are left out: gyro offsets, ground pressure, calibration temperatures, counters. Values it learns in flight are in the list and are results, not settings someone made: MOT_THST_HOVER, and the COMPASS_OFS values when COMPASS_LEARN is on.",
            "`only_in_compare`, `only_in_file`: names that one of the logs does not have: another firmware release, or a feature that was switched on or off.",
            "`truncated`: true means more parameters differ than are listed; names with a pattern reaches the rest.",
        ),
    })
}

/// The most parameters one `log_params` result lists.
const PARM_ROWS_MAX: usize = 150;
/// The most parameters `also_off_default` lists.
const PARM_ALSO_MAX: usize = 80;

/// `name` against a pattern where `*` stands for any run of characters; letter case is ignored.
fn parm_glob(pattern: &str, name: &str) -> bool {
    let pattern = pattern.to_ascii_uppercase();
    let name = name.to_ascii_uppercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let mut rest = name.as_str();
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(after) = rest.strip_prefix(part) else { return false };
            rest = after;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
    }
    true
}

fn parm_bytes(bytes: &[u8], names: &[String], off_default: bool) -> Value {
    let formats = parse_formats(bytes);
    let Some(wanted) = formats.values().find(|fmt| fmt.name == "PARM").map(|fmt| fmt.name.clone()) else {
        return json!({ "ok": false, "error": "PARM is not in this log", "known": false });
    };
    struct Seen {
        first: f64,
        last: f64,
        default: Option<f64>,
    }
    impl Seen {
        /// Whether the value in the log is away from the default that log recorded; None without one.
        fn off_default(&self) -> Option<bool> {
            self.default.map(|default| (self.last - default).abs() > 1e-6 * default.abs().max(1.0))
        }
        fn row(&self, name: &str) -> Value {
            let mut row = json!({ "name": name, "value": self.last });
            if self.first != self.last {
                row["first"] = json!(self.first);
            }
            if let (Some(default), Some(off)) = (self.default, self.off_default()) {
                row["default"] = json!(default);
                if off {
                    row["off_default"] = json!(true);
                }
            }
            row
        }
    }
    let mut found: BTreeMap<String, Seen> = BTreeMap::new();
    let mut incomplete = false;
    walk(bytes, &formats, |fmt, _, values| {
        if fmt.name != wanted {
            return;
        }
        let Some(name) = field_str(fmt, values, "Name") else { return };
        let Some(value) = field_f64(fmt, values, "Value").filter(|value| value.is_finite()) else { return };
        let default = field_f64(fmt, values, "Default").filter(|default| default.is_finite());
        found.entry(name).and_modify(|seen| {
            seen.last = value;
            if default.is_some() {
                seen.default = default;
            }
        }).or_insert(Seen { first: value, last: value, default });
    }, &mut incomplete);
    let has_defaults = found.values().any(|seen| seen.default.is_some());
    if off_default && !has_defaults {
        return json!({
            "ok": false,
            "error": "This log recorded no defaults with its parameters, so off_default has nothing to compare. names reads the values; param_doc gives a default of a release.",
        });
    }
    let keep = |seen: &Seen| !off_default || seen.off_default() == Some(true);
    let mut params: Vec<Value> = Vec::new();
    let mut matched = 0usize;
    let mut push = |row: Value, params: &mut Vec<Value>| {
        matched += 1;
        if params.len() < PARM_ROWS_MAX {
            params.push(row);
        }
    };
    if names.is_empty() {
        for (name, seen) in found.iter().filter(|(_, seen)| keep(seen)) {
            push(seen.row(name), &mut params);
        }
    }
    for name in names {
        if name.contains('*') {
            let mut any = false;
            for (found_name, seen) in found.iter().filter(|(found_name, _)| parm_glob(name, found_name)) {
                any = true;
                if keep(seen) {
                    push(seen.row(found_name), &mut params);
                }
            }
            if !any {
                push(json!({ "name": name, "known": false }), &mut params);
            }
            continue;
        }
        match found.get(name) {
            Some(seen) if keep(seen) => push(seen.row(name), &mut params),
            Some(_) => {}
            None => push(json!({ "name": name, "known": false }), &mut params),
        }
    }
    // The settings of the same groups that were not asked for: a list of names holds only what was thought of.
    let mut also: Vec<Value> = Vec::new();
    let mut also_more = false;
    if has_defaults && !off_default {
        let group = |name: &str| name.split('_').next().unwrap_or("").to_ascii_uppercase();
        let groups: std::collections::BTreeSet<String> = names.iter().map(|name| group(name)).filter(|g| !g.is_empty() && !g.contains('*')).collect();
        let listed: std::collections::BTreeSet<&str> = params.iter().filter_map(|row| row["name"].as_str()).collect();
        for (name, seen) in &found {
            if seen.off_default() != Some(true) || listed.contains(name.as_str()) || !groups.contains(&group(name)) || device_written(name) {
                continue;
            }
            if also.len() >= PARM_ALSO_MAX {
                also_more = true;
                break;
            }
            also.push(json!({ "name": name, "value": seen.last, "default": seen.default }));
        }
    }
    json!({
        "ok": true,
        "params": params,
        "also_off_default": also,
        "also_off_default_truncated": also_more,
        "matched": (matched > params.len()).then_some(matched),
        "truncated": matched > params.len(),
        "tail_incomplete": incomplete,
        "note": note!(
            "`value`: the last PARM row for that name in this file: the value recorded in the log, not the live set from list_params or get_param.",
            "`first`: the first PARM row, when the value changed during the log.",
            "`known`: false means that name, or a name of that pattern, was not written into this file.",
            "`default`: the default this firmware build wrote into the log beside the value. off_default true means value is not that default: someone or something set it. It is a setting to account for, not a fault.",
            "`truncated`: true means more parameters matched than this result lists; a narrower pattern reaches the rest.",
            "`also_off_default`: every other parameter of the same groups (the part of a name before its first `_`) that is not at its default in this log, without the sensor ids and calibrations a board writes itself. Those were not asked for. They are settings of the same controllers, and a reading of the asked ones that leaves them out is incomplete.",
        ),
    })
}

#[cfg(test)]
pub fn compute(id: &str, message: &str, field: &str, op: &str, start_us: Option<u64>, end_us: Option<u64>) -> Value {
    compute_in(id, message, field, op, start_us, end_us, None)
}

/// The column a message numbers its instances by (`IMU` on VIBE, `I` on BARO), from its `#` unit.
fn instance_column(bytes: &[u8], message: &str) -> Option<String> {
    column_units(bytes, message).into_iter().find(|(_, unit)| unit == "instance").map(|(name, _)| name)
}

/// `compute` on one instance of a message that has several; None pools them and adds `by_instance`.
pub fn compute_in(id: &str, message: &str, field: &str, op: &str, start_us: Option<u64>, end_us: Option<u64>, instance: Option<u64>) -> Value {
    if let Some(error) = missing_message(message) {
        return error;
    }
    if field.trim().is_empty() {
        return json!({ "ok": false, "error": "field is required." });
    }
    if op.trim().is_empty() {
        return json!({ "ok": false, "error": "op is required: min, max, mean, rms, count, fft, track, or frf." });
    }
    if op.eq_ignore_ascii_case("frf") {
        let bytes = match read_id(id) {
            Ok(bytes) => bytes,
            Err(error) => return json!({ "ok": false, "error": error }),
        };
        return frf_bytes(&bytes, message, field, start_us, end_us);
    }
    if op.eq_ignore_ascii_case("track") {
        let bytes = match read_id(id) {
            Ok(bytes) => bytes,
            Err(error) => return json!({ "ok": false, "error": error }),
        };
        return track_bytes(&bytes, message, field, start_us, end_us);
    }
    if op.eq_ignore_ascii_case("fft") && gyro_spectrum_request(message, field) {
        let batch = gyro_batch_fft(id);
        if batch.get("ok").and_then(Value::as_bool) == Some(true) {
            return batch;
        }
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let formats = parse_formats(&bytes);
    let Some(wanted) = formats.values().find(|f| f.name.eq_ignore_ascii_case(message)).map(|f| f.name.clone()) else {
        return json!({ "ok": false, "error": "message is not in this log" });
    };
    let mut samples: Vec<(u64, f64)> = Vec::new();
    let mut per_instance: BTreeMap<u64, Vec<(u64, f64)>> = BTreeMap::new();
    let inst_col = instance_column(&bytes, &wanted);
    if instance.is_some() && inst_col.is_none() {
        return json!({ "ok": false, "error": format!("{wanted} has one instance; leave instance out.") });
    }
    let mut missing_field = true;
    let mut incomplete = false;
    walk(&bytes, &formats, |fmt, _body, values| {
        if fmt.name != wanted {
            return;
        }
        let Some(idx) = fmt.labels.iter().position(|l| l == field) else { return };
        missing_field = false;
        let Some(us) = time_us(fmt, values) else { return };
        if start_us.is_some_and(|s| us < s) || end_us.is_some_and(|e| us > e) {
            return;
        }
        let inst = inst_col.as_deref().and_then(|col| field_u64(fmt, values, col));
        if instance.is_some() && inst != instance {
            return;
        }
        if let Some(n) = values.get(idx).and_then(Value::as_f64) {
            if n.is_finite() {
                samples.push((us, n));
                if let Some(i) = inst {
                    per_instance.entry(i).or_default().push((us, n));
                }
            }
        }
    }, &mut incomplete);
    if missing_field {
        return json!({ "ok": false, "error": "field is not in this message" });
    }
    if samples.is_empty() {
        return json!({ "ok": true, "op": op, "count": 0, "note": "No finite samples in the requested interval." });
    }
    match op {
        "min" | "max" | "mean" | "rms" | "count" => {
            let mut out = stats(&samples, op, incomplete);
            let units = column_units(&bytes, &wanted);
            out["unit"] = units.get(field).cloned().map(Value::String).unwrap_or(Value::Null);
            if let Some(i) = instance {
                out["instance"] = json!(i);
            } else if per_instance.len() > 1 {
                let col = inst_col.clone().unwrap_or_default();
                let rows: Vec<Value> = per_instance.iter().map(|(i, part)| {
                    let one = stats(part, op, incomplete);
                    json!({ "instance": i, "count": one["count"], "value": one["value"], "min": one["min"], "max": one["max"], "mean": one["mean"], "rms": one["rms"] })
                }).collect();
                out["instance_field"] = json!(col);
                out["by_instance"] = json!(rows);
                if let Some(note) = out["note"].as_str() {
                    out["note"] = json!(crate::outline::add_line(note, &format!("This message has one row per {col}: the top-level figures pool every instance, and by_instance has each one; `instance` asks for one.")));
                }
            }
            out
        }
        "fft" => fft_peak(&samples, incomplete),
        _ => json!({ "ok": false, "error": "op must be min, max, mean, rms, count, fft, track, or frf" }),
    }
}

fn stats(samples: &[(u64, f64)], op: &str, incomplete: bool) -> Value {
    let n = samples.len() as f64;
    let min = samples.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
    let max = samples.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
    let sum: f64 = samples.iter().map(|s| s.1).sum();
    let mean = sum / n;
    let rms = (samples.iter().map(|s| s.1 * s.1).sum::<f64>() / n).sqrt();
    let value = match op {
        "min" => min,
        "max" => max,
        "mean" => mean,
        "rms" => rms,
        _ => n,
    };
    json!({
        "ok": true,
        "op": op,
        "count": samples.len(),
        "value": value,
        "min": min,
        "max": max,
        "mean": mean,
        "rms": rms,
        "tail_incomplete": incomplete,
        "note": note!(
            "`min`, `max`: the two extremes of this series. The amplitude is the larger of their absolute values, not whichever of min or max was requested.",
            "`unit`: the name this log recorded for the column.",
            "`unit` null: the log named no unit. A unit that was not recorded is unknown.",
        ),
    })
}

const CHART_AXES: usize = 2;
const CHART_LINES: usize = 8;

struct ChartLine {
    message: String,
    field: String,
    name: String,
    axis: usize,
    axis_label: String,
    /// The one instance asked for; None draws each instance the message has as its own line.
    instance: Option<u64>,
    samples: BTreeMap<Option<u64>, Vec<(f64, f64)>>,
}

/// Time series for a user chart. x is TimeUS in seconds. Every finite sample in the interval is drawn.
pub fn chart(id: &str, spec: &Value) -> Value {
    if id.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    chart_bytes(&bytes, spec)
}

fn chart_bytes(bytes: &[u8], spec: &Value) -> Value {
    let mut lines = match chart_lines(spec) {
        Ok(lines) => lines,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let formats = parse_formats(bytes);
    let mut absent = Vec::new();
    for line in &mut lines {
        let Some(fmt) = formats.values().find(|fmt| fmt.name.eq_ignore_ascii_case(&line.message)) else {
            absent.push(format!("{} is not in this log", line.message));
            continue;
        };
        if !fmt.labels.iter().any(|label| label.eq_ignore_ascii_case(&line.field)) {
            absent.push(format!("{}.{} is not in this log", fmt.name, line.field));
        }
        line.message = fmt.name.clone();
    }
    let start_us = spec.get("start_us").and_then(|v| v.as_u64());
    let end_us = spec.get("end_us").and_then(|v| v.as_u64());
    let mut inst_cols: BTreeMap<String, Option<String>> = BTreeMap::new();
    for line in &lines {
        if !inst_cols.contains_key(&line.message) {
            inst_cols.insert(line.message.clone(), instance_column(bytes, &line.message));
        }
    }
    let mut incomplete = false;
    walk(bytes, &formats, |fmt, _, values| {
        let Some(us) = time_us(fmt, values) else { return };
        if start_us.is_some_and(|s| us < s) || end_us.is_some_and(|e| us > e) {
            return;
        }
        let t = (us as f64 / 1_000_000.0 * 1000.0).round() / 1000.0;
        for line in &mut lines {
            if !fmt.name.eq_ignore_ascii_case(&line.message) {
                continue;
            }
            let Some(y) = field_f64(fmt, values, &line.field).filter(|n| n.is_finite()) else { continue };
            let inst = inst_cols.get(&line.message).and_then(|col| col.as_deref()).and_then(|col| field_u64(fmt, values, col));
            if line.instance.is_some() && inst != line.instance {
                continue;
            }
            line.samples.entry(inst).or_default().push((t, (y * 10_000.0).round() / 10_000.0));
        }
    }, &mut incomplete);
    let title = spec.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
    let mut axes_out = Vec::new();
    let mut drawn = 0usize;
    let axis_count = lines.iter().map(|line| line.axis).max().unwrap_or(0) + 1;
    for axis in 0..axis_count {
        let label = lines.iter().find(|line| line.axis == axis).map(|line| line.axis_label.clone()).unwrap_or_default();
        let mut series = Vec::new();
        for line in lines.iter().filter(|line| line.axis == axis) {
            let split = line.samples.len() > 1;
            for (inst, samples) in &line.samples {
                if samples.is_empty() {
                    continue;
                }
                let (x, y): (Vec<f64>, Vec<f64>) = samples.iter().copied().unzip();
                drawn += 1;
                let name = match inst {
                    Some(i) if split => format!("{} #{i}", line.name),
                    _ => line.name.clone(),
                };
                let mut item = json!({
                    "name": name,
                    "message": line.message,
                    "field": line.field,
                    "x": x,
                    "y": y,
                });
                if let Some(i) = inst.filter(|_| split || line.instance.is_some()) {
                    item["instance"] = json!(i);
                }
                series.push(item);
            }
        }
        if !series.is_empty() {
            axes_out.push(json!({ "label": label, "lines": series }));
        }
    }
    if drawn == 0 {
        let why = if absent.is_empty() { "No samples in this interval.".to_string() } else { absent.join(". ") };
        return json!({ "ok": false, "error": why });
    }
    let mut note = String::from(note!(
        "The chart is drawn under the reply. Each line is that field on that message, x is TimeUS in seconds, and points counts every finite sample of the interval: all are drawn. The samples themselves are not in this text.",
        "A message with several instances (VIBE per IMU, BARO per sensor) is one line per instance, named with #n, unless the line asks for one `instance`.",
    ));
    if !absent.is_empty() {
        note.push_str(&absent.join(". "));
        note.push_str(". A field that is not in the log is not drawn.");
    }
    let mut out = json!({
        "ok": true,
        "title": title,
        "chart": {
            "title": title,
            "x_label": "s",
            "axes": axes_out,
        },
        "note": note,
    });
    if let Some(slug) = chart_slug(spec) {
        out["slug"] = json!(slug);
        out["chart"]["slug"] = json!(slug);
    }
    out
}

fn chart_slug(spec: &Value) -> Option<String> {
    spec.get("slug").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn chart_lines(spec: &Value) -> Result<Vec<ChartLine>, String> {
    let Some(axes) = spec.get("axes").and_then(|v| v.as_array()) else {
        return Err("axes is required. Each axis has a label and lines.".into());
    };
    if axes.is_empty() {
        return Err("axes is required. Each axis has a label and lines.".into());
    }
    if axes.len() > CHART_AXES {
        return Err(format!("at most {CHART_AXES} axes"));
    }
    let mut lines = Vec::new();
    for (axis, item) in axes.iter().enumerate() {
        let label = item.get("label").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let Some(series) = item.get("lines").and_then(|v| v.as_array()) else {
            return Err("each axis needs lines. A line has message and field.".into());
        };
        if series.is_empty() {
            return Err("each axis needs lines. A line has message and field.".into());
        }
        for series in series {
            let message = series.get("message").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let field = series.get("field").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if message.is_empty() || field.is_empty() {
                return Err("a line needs message and field.".into());
            }
            let name = series.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{message}.{field}"));
            let instance = series.get("instance").and_then(|v| v.as_u64());
            lines.push(ChartLine { message, field, name, axis, axis_label: label.clone(), instance, samples: BTreeMap::new() });
        }
    }
    if lines.len() > CHART_LINES {
        return Err(format!("at most {CHART_LINES} lines"));
    }
    Ok(lines)
}

