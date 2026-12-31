//! Small SQLite catalog shared by the firmware tools, the assistant, and the local UI.
//! The parameter cache is the last set received from a vehicle, not a live link.
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::link::Sample;

static APP_DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The Tauri runtime supplies the platform-owned app-data directory on desktop
/// and Android. The headless bridge retains the environment-based fallback.
#[cfg(feature = "desktop")]
pub fn set_app_data_dir(path: PathBuf) {
    let _ = APP_DATA_DIR.set(path);
}

pub fn record_firmware(manifest: &Value) -> Result<(), String> {
    let conn = open()?;
    store_firmware(&conn, manifest)
}

fn store_firmware(conn: &Connection, manifest: &Value) -> Result<(), String> {
    let request = manifest
        .get("request")
        .ok_or("Firmware manifest has no request")?;
    let artifact_id = manifest["artifact_id"]
        .as_str()
        .ok_or("Firmware manifest has no artifact ID")?;
    let built_at = manifest_build_time(manifest);
    conn.execute(
        "INSERT INTO firmware_artifacts (artifact_id, build_id, vehicle_id, board_name, board_id, version_id, git_identity, image_size, description, file_path, features_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)
         ON CONFLICT(artifact_id) DO UPDATE SET build_id=excluded.build_id, vehicle_id=excluded.vehicle_id,
           board_name=excluded.board_name, board_id=excluded.board_id, version_id=excluded.version_id,
           git_identity=excluded.git_identity, image_size=excluded.image_size, description=excluded.description,
           file_path=excluded.file_path, features_json=excluded.features_json,
           created_at=excluded.created_at, updated_at=excluded.updated_at",
        params![
            artifact_id,
            manifest["build_id"].as_str(),
            request["vehicle_id"].as_str(),
            request["board_id"].as_str(),
            manifest["board_id"].as_i64(),
            request["version_id"].as_str(),
            manifest["git_identity"].as_str(),
            manifest["image_size"].as_i64(),
            manifest["description"].as_str(),
            manifest["path"].as_str(),
            serde_json::to_string(&request["selected_features"]).map_err(|e| e.to_string())?,
            built_at,
        ],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Return the build-service timestamp.  Older local manifests did not retain
/// it, so recover it from the accompanying response before falling back to the
/// import time.
fn manifest_build_time(manifest: &Value) -> i64 {
    manifest["built_at"]
        .as_f64()
        .map(|value| value as i64)
        .or_else(|| {
            let image = manifest["path"].as_str()?;
            let status = fs::read(PathBuf::from(image).parent()?.join("build.json")).ok()?;
            serde_json::from_slice::<Value>(&status).ok()?["time_created"]
                .as_f64()
                .map(|value| value as i64)
        })
        .unwrap_or_else(now)
}

fn same_source(vehicle_git: &str, artifact_git: &str) -> bool {
    let vehicle: String = vehicle_git
        .chars()
        .filter(|c| *c != '\0' && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    vehicle.len() >= 7 && artifact_git.to_ascii_lowercase().contains(&vehicle)
}

fn mark_flashed(conn: &Connection, identity: &Value, artifact_id: &str, vehicle_id: &str) -> Result<(), String> {
    let board_id = identity["board_id"].as_i64().unwrap_or(0);
    let system_id = identity["system_id"].as_i64().unwrap_or(1);
    let component_id = identity["component_id"].as_i64().unwrap_or(1);
    let uid = identity
        .pointer("/version/uid")
        .and_then(Value::as_u64)
        .filter(|id| *id != 0)
        .map(|id| format!("{id:016x}"));
    let key = uid.clone().unwrap_or_else(|| format!("{vehicle_id}:{board_id}:{system_id}:{component_id}"));
    let at = now();
    let by_uid = if let Some(uid) = &uid {
        conn.execute(
            "UPDATE controllers SET flashed_artifact_id=?1, last_seen=?2 WHERE uid=?3",
            params![artifact_id, at, uid],
        )
        .map_err(|e| e.to_string())?
    } else {
        0
    };
    let by_key = conn
        .execute(
            "UPDATE controllers SET flashed_artifact_id=?1, last_seen=?2 WHERE controller_key=?3",
            params![artifact_id, at, key],
        )
        .map_err(|e| e.to_string())?;
    if by_uid == 0 && by_key == 0 {
        conn.execute(
            "INSERT INTO controllers (controller_key, board_id, vehicle_id, system_id, component_id, uid, flashed_artifact_id, first_seen, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![key, board_id, vehicle_id, system_id, component_id, uid, artifact_id, at],
        )
        .map_err(|e| e.to_string())?;
    }
    let matches: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM controllers WHERE board_id=?1 AND vehicle_id=?2",
            params![board_id, vehicle_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if matches == 1 {
        conn.execute(
            "UPDATE controllers SET flashed_artifact_id=?1 WHERE board_id=?2 AND vehicle_id=?3",
            params![artifact_id, board_id, vehicle_id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn note_flashed(identity: &Value, artifact_id: &str, vehicle_id: &str) -> Result<(), String> {
    let conn = open()?;
    mark_flashed(&conn, identity, artifact_id, vehicle_id)
}

pub fn library(sample: &Sample) -> Result<Value, String> {
    let conn = open()?;
    let connected = connected_board(sample, &conn);
    let controller = connected
        .as_ref()
        .map(|identity| upsert_controller(&conn, identity))
        .transpose()?;
    let flashed_id: Option<String> = connected.as_ref().and_then(|board| {
        conn.query_row(
            "SELECT flashed_artifact_id FROM controllers WHERE controller_key=?1",
            [&board.key],
            |row| row.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
    });
    let live_git = connected.as_ref().and_then(|board| board.git_identity.clone());
    let mut statement = conn.prepare(
        "SELECT artifact_id, build_id, vehicle_id, board_name, board_id, version_id, git_identity, image_size, description, file_path, features_json, created_at, updated_at, comment
         FROM firmware_artifacts ORDER BY updated_at DESC"
    ).map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    let mut artifacts = Vec::new();
    let mut running_image = None;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let board_id: i64 = row.get(4).map_err(|e| e.to_string())?;
        let vehicle: String = row.get(2).map_err(|e| e.to_string())?;
        let board_name: Option<String> = row.get(3).map_err(|e| e.to_string())?;
        let compatible = connected.as_ref().is_some_and(|board| {
            board.vehicle == vehicle
                && (board.board_id == board_id || board.board_name.as_ref() == board_name.as_ref())
        });
        let artifact_id = row.get::<_, String>(0).map_err(|e| e.to_string())?;
        let build_id = row.get::<_, Option<String>>(1).map_err(|e| e.to_string())?;
        let version_id = row.get::<_, Option<String>>(5).map_err(|e| e.to_string())?;
        let git_identity = row.get::<_, Option<String>>(6).map_err(|e| e.to_string())?;
        let features: Value = serde_json::from_str(&row.get::<_, String>(10).map_err(|e| e.to_string())?).unwrap_or_else(|_| json!([]));
        let hash_matches = live_git.as_deref().zip(git_identity.as_deref()).is_some_and(|(live, stored)| same_source(live, stored));
        let running = flashed_id.as_deref() == Some(artifact_id.as_str()) && hash_matches;
        let image_size = row.get::<_, Option<i64>>(7).map_err(|e| e.to_string())?;
        let description = row.get::<_, Option<String>>(8).map_err(|e| e.to_string())?;
        let file_path = row.get::<_, Option<String>>(9).map_err(|e| e.to_string())?;
        let created_at = row.get::<_, i64>(11).map_err(|e| e.to_string())?;
        let updated_at = row.get::<_, i64>(12).map_err(|e| e.to_string())?;
        let comment = row.get::<_, String>(13).map_err(|e| e.to_string())?;
        if running {
            running_image = Some(json!({
                "artifact_id": artifact_id,
                "build_id": build_id,
                "vehicle_id": vehicle,
                "board_id": board_id,
                "version_id": version_id,
                "git_identity": git_identity,
                "features": features.clone(),
            }));
        }
        artifacts.push(json!({
            "artifact_id": artifact_id,
            "build_id": build_id,
            "vehicle_id": vehicle,
            "board_name": board_name,
            "board_id": board_id,
            "version_id": version_id,
            "git_identity": git_identity,
            "image_size": image_size,
            "description": description,
            "file_path": file_path,
            "features": features,
            "created_at": created_at,
            "updated_at": updated_at,
            "comment": comment,
            "build": {"id": build_id, "version_id": version_id, "git_identity": git_identity,
                "features": features.clone(), "image_size": image_size, "description": description,
                "created_at": created_at, "updated_at": updated_at, "comment": comment},
            "compatible": compatible,
            "running": running,
        }));
    }
    Ok(json!({"database": database_path(), "controller": controller, "running": running_image, "artifacts": artifacts}))
}

pub fn controller_note(sample: &Sample) -> (Option<String>, String) {
    let Ok(conn) = open() else {
        return (None, String::new());
    };
    let Some(board) = connected_board(sample, &conn) else {
        return (None, String::new());
    };
    let comment = conn
        .query_row(
            "SELECT comment FROM controllers WHERE controller_key=?1",
            [&board.key],
            |row| row.get::<_, String>(0),
        )
        .unwrap_or_default();
    (Some(board.key), comment)
}

pub fn set_controller_comment(key: &str, comment: &str) -> Result<Value, String> {
    let conn = open()?;
    let comment = user_comment(comment)?;
    let changed = conn
        .execute(
            "UPDATE controllers SET comment=?1, comment_at=?3 WHERE controller_key=?2",
            params![comment, key, now()],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Controller is not in the local catalog".into());
    }
    Ok(json!({"key": key, "comment": comment}))
}

pub fn set_firmware_comment(artifact_id: &str, comment: &str) -> Result<Value, String> {
    let conn = open()?;
    let comment = user_comment(comment)?;
    let changed = conn
        .execute(
            "UPDATE firmware_artifacts SET comment=?1 WHERE artifact_id=?2",
            params![comment, artifact_id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Firmware artifact is not in the local catalog".into());
    }
    Ok(json!({"artifact_id": artifact_id, "comment": comment}))
}

/// Star and note per log, keyed by the sha256_16 of the file contents.
pub fn log_notes() -> Result<std::collections::HashMap<String, (bool, String, i64)>, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare("SELECT hash, star, note, updated_at FROM log_notes")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, (row.get::<_, i64>(1)? != 0, row.get::<_, String>(2)?, row.get::<_, i64>(3)?)))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Every stored note with what identifies its log: hash, board, onboard id, bytes, star, note, updated_at.
pub fn log_notes_full() -> Result<Vec<Value>, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare("SELECT hash, board, onboard_id, bytes, star, note, updated_at FROM log_notes")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "hash": row.get::<_, String>(0)?,
                "board": row.get::<_, String>(1)?,
                "onboard_id": row.get::<_, Option<i64>>(2)?,
                "bytes": row.get::<_, i64>(3)?,
                "star": row.get::<_, i64>(4)? != 0,
                "note": row.get::<_, String>(5)?,
                "updated_at": row.get::<_, i64>(6)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Sets the star, the note, or both. A field left as None keeps what is stored.
pub fn set_log_note(hash: &str, board: &str, onboard_id: Option<i64>, bytes: i64, star: Option<bool>, note: Option<&str>) -> Result<Value, String> {
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("hash must be 16 hex characters".into());
    }
    let note = note.map(user_comment).transpose()?;
    let conn = open()?;
    conn.execute(
        "INSERT INTO log_notes (hash, board, onboard_id, bytes, star, note, updated_at)
         VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 0), COALESCE(?6, ''), ?7)
         ON CONFLICT(hash) DO UPDATE SET
           board = CASE WHEN ?2 = '' THEN board ELSE ?2 END,
           onboard_id = COALESCE(?3, onboard_id),
           bytes = CASE WHEN ?4 = 0 THEN bytes ELSE ?4 END,
           star = COALESCE(?5, star),
           note = COALESCE(?6, note),
           updated_at = ?7",
        params![hash, board, onboard_id, bytes, star.map(i64::from), note, now()],
    )
    .map_err(|e| e.to_string())?;
    let (star, note, updated_at) = conn
        .query_row("SELECT star, note, updated_at FROM log_notes WHERE hash=?1", params![hash], |row| {
            Ok((row.get::<_, i64>(0)? != 0, row.get::<_, String>(1)?, row.get::<_, i64>(2)?))
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({"hash": hash, "star": star, "note": note, "updated_at": updated_at}))
}

/// Applies a note from another device when it is newer than the one here.
pub fn merge_log_note(hash: &str, star: bool, note: &str, updated_at: i64) -> Result<bool, String> {
    let conn = open()?;
    let changed = conn
        .execute(
            "INSERT INTO log_notes (hash, star, note, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(hash) DO UPDATE SET star = ?2, note = ?3, updated_at = ?4 WHERE log_notes.updated_at < ?4",
            params![hash, i64::from(star), user_comment(note)?, updated_at],
        )
        .map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

fn user_comment(value: &str) -> Result<String, String> {
    let comment = value.trim();
    if comment.chars().count() > 2_000 {
        return Err("Comment must contain at most 2000 characters".into());
    }
    Ok(comment.into())
}

#[derive(Clone)]
struct Controller {
    key: String,
    board_id: i64,
    vehicle: String,
    system_id: i64,
    component_id: i64,
    vendor_id: Option<i64>,
    product_id: Option<i64>,
    uid: Option<String>,
    flight_version: Option<i64>,
    git_identity: Option<String>,
    board_name: Option<String>,
}

fn connected_board(sample: &Sample, conn: &Connection) -> Option<Controller> {
    if !sample.ok {
        return None;
    }
    let version = sample.telemetry.get("AUTOPILOT_VERSION");
    let data = version.and_then(|value| value.get("data"));
    // The link reads both from the boot banner (and asks for it on connect).
    let board_name = (!sample.board_name.is_empty()).then(|| sample.board_name.clone());
    let boot_uid = (!sample.boot_uid.is_empty()).then(|| sample.boot_uid.clone());
    let board_id = data.and_then(|value| value.get("board_version")).and_then(Value::as_u64)
        .map(|value| (value >> 16) as i64)
        .filter(|value| *value > 0)
        .or_else(|| board_name.as_ref().and_then(|name| conn.query_row(
            "SELECT board_id FROM firmware_artifacts WHERE board_name=?1 ORDER BY updated_at DESC LIMIT 1", [name], |row| row.get(0)).ok()))?;
    let uid = data
        .and_then(|value| value.get("uid"))
        .and_then(Value::as_u64)
        .filter(|id| *id != 0)
        .map(|id| format!("{id:016x}"))
        .or(boot_uid);
    let system_id = version
        .and_then(|value| value.get("system_id"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let component_id = version
        .and_then(|value| value.get("component_id"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let vendor_id = data
        .and_then(|value| value.get("vendor_id"))
        .and_then(Value::as_i64);
    let product_id = data
        .and_then(|value| value.get("product_id"))
        .and_then(Value::as_i64);
    let git_identity = data
        .and_then(|value| value.get("flight_custom_version"))
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(Value::as_u64)
                .map(|byte| byte as u8 as char)
                .collect::<String>()
        })
        .filter(|text| !text.trim_matches('\0').is_empty());
    let key = uid
        .clone()
        .unwrap_or_else(|| format!("{}:{board_id}:{system_id}:{component_id}", sample.frame));
    Some(Controller {
        key,
        board_id,
        vehicle: sample.frame.clone(),
        system_id,
        component_id,
        vendor_id,
        product_id,
        uid,
        flight_version: data
            .and_then(|value| value.get("flight_sw_version"))
            .and_then(Value::as_i64),
        git_identity,
        board_name,
    })
}

fn upsert_controller(conn: &Connection, controller: &Controller) -> Result<Value, String> {
    let at = now();
    conn.execute(
        "INSERT INTO controllers (controller_key, board_id, vehicle_id, system_id, component_id, vendor_id, product_id, uid, flight_version, git_identity, first_seen, last_seen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
         ON CONFLICT(controller_key) DO UPDATE SET board_id=excluded.board_id, vehicle_id=excluded.vehicle_id,
         system_id=excluded.system_id, component_id=excluded.component_id, vendor_id=excluded.vendor_id,
         product_id=excluded.product_id, uid=excluded.uid, flight_version=excluded.flight_version,
         git_identity=excluded.git_identity, last_seen=excluded.last_seen",
        params![controller.key, controller.board_id, controller.vehicle, controller.system_id, controller.component_id,
            controller.vendor_id, controller.product_id, controller.uid, controller.flight_version, controller.git_identity, at],
    ).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO controller_seen (controller_key, seen_at) VALUES (?1, ?2)",
        params![controller.key, at],
    )
    .map_err(|e| e.to_string())?;
    let (comment, profile): (String, String) = conn
        .query_row(
            "SELECT comment, profile FROM controllers WHERE controller_key=?1",
            [&controller.key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"key": controller.key, "board_id": controller.board_id, "vehicle_id": controller.vehicle,
        "system_id": controller.system_id, "component_id": controller.component_id, "vendor_id": controller.vendor_id,
        "product_id": controller.product_id, "uid": controller.uid, "flight_version": controller.flight_version, "board_name": controller.board_name,
        "git_identity": controller.git_identity, "last_seen": at, "comment": comment,
        "profile": profile_value(&profile)}),
    )
}

/// The stored profile JSON as a value; null when nothing is saved.
fn profile_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The vehicle profile saved for a controller, or null.
fn stored_profile(conn: &Connection, key: &str) -> Value {
    conn.query_row("SELECT profile FROM controllers WHERE controller_key=?1", [key], |row| row.get::<_, String>(0))
        .map(|text| profile_value(&text))
        .unwrap_or(Value::Null)
}

/// The boards this computer has seen with their MCU UID, newest first: note, profile, and what
/// is kept for each (saved parameters, logs on this computer, assistant chats). `linked` is the
/// UID of the board on the link now, or "".
/// Whether a controller row has this key, or the account has a board with it.
pub fn controller_known(key: &str) -> bool {
    let local = open().ok().is_some_and(|conn| {
        conn.query_row("SELECT 1 FROM controllers WHERE controller_key=?1", [key], |_| Ok(())).is_ok()
    });
    local || cloud_boards().unwrap_or_default().iter().any(|row| row["key"] == key || row["controller_key"] == key)
}

pub fn boards(linked: &str) -> Result<Value, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare(
            "SELECT controller_key, board_id, vehicle_id, comment, profile, first_seen, last_seen FROM controllers
             WHERE uid IS NOT NULL AND uid != '' AND controller_key = uid ORDER BY MAX(last_seen, first_seen) DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, i64, String, String, String, i64, i64)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?)))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    let logs_root = data_dir().join("logs");
    let mut out = Vec::new();
    for (key, board_id, vehicle, comment, profile, first_seen, last_seen) in rows {
        let (board_name, params, params_at, params_origin) = conn
            .query_row(
                "SELECT board_name, count, saved_at, source FROM param_cache_meta WHERE vehicle_key=?1",
                [&key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?)),
            )
            .unwrap_or_default();
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM ai_chat WHERE vehicle_key=?1 AND archived=0", [&key], |row| row.get(0))
            .unwrap_or(0);
        let logs = fs::read_dir(logs_root.join(&key))
            .map(|dir| dir.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "bin")).count())
            .unwrap_or(0);
        out.push(json!({
            "key": key,
            "board_id": board_id,
            "board_name": board_name,
            "vehicle": vehicle,
            "comment": comment,
            "profile": profile_value(&profile),
            "first_seen": first_seen,
            "last_seen": last_seen,
            "linked": !linked.is_empty() && key == linked,
            "params": params,
            "params_at": params_at,
            "logs": logs,
            "chats": chats,
            // Where the saved set came from: "log:<log id>" for a board made from a log, else a link.
            "params_origin": if params_origin.starts_with("log:") { params_origin.as_str() } else { "link" },
        }));
    }
    Ok(json!({ "boards": out }))
}

/// The assistant chats kept for one board, newest first, without the archived ones.
pub fn board_chats(key: &str) -> Result<Value, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare("SELECT id, title, updated_at FROM ai_chat WHERE vehicle_key=?1 AND archived=0 ORDER BY updated_at DESC LIMIT 200")
        .map_err(|e| e.to_string())?;
    let chats: Vec<Value> = stmt
        .query_map([key], |row| Ok(json!({ "id": row.get::<_, String>(0)?, "title": row.get::<_, String>(1)?, "updated_at": row.get::<_, i64>(2)? })))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    Ok(json!({ "key": key, "chats": chats }))
}

/// The parameters saved for one board, with when they were saved.
pub fn board_params(key: &str) -> Result<Value, String> {
    Ok(match load_cache_key(key)? {
        Some(cache) => json!({ "key": key, "saved_at": cache.saved_at, "frame": cache.frame, "board_name": cache.board_name, "params": cache.params, "origin": cache.source }),
        None => json!({ "key": key, "saved_at": 0, "params": {} }),
    })
}

/// The profile for the linked vehicle, next to its note: (controller_key, profile).
pub fn controller_profile(sample: &Sample) -> (Option<String>, Value) {
    let Ok(conn) = open() else {
        return (None, Value::Null);
    };
    let Some(board) = connected_board(sample, &conn) else {
        return (None, Value::Null);
    };
    let profile = stored_profile(&conn, &board.key);
    (Some(board.key), profile)
}

const STYLES: &[&str] = &["freestyle", "cinematic", "long_range", "racing", "heavy_lift"];
const CHEMISTRY: &[&str] = &["lipo", "lihv", "liion"];
const PLANE_TYPES: &[&str] = &["trainer", "sport", "glider", "fpv_wing", "vtol"];

fn ranged(value: &Value, key: &str, min: f64, max: f64) -> Result<Value, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() && n >= min && n <= max => Ok(json!(n)),
            _ => Err(format!("{key} must be between {min} and {max}")),
        },
    }
}

/// Keeps only the known profile fields, each checked; anything else is dropped.
pub(crate) fn clean_profile(value: &Value) -> Result<Value, String> {
    if !value.is_object() {
        return Err("profile must be an object".into());
    }
    let chemistry = match value.get("chemistry").and_then(Value::as_str) {
        None => Value::Null,
        Some(c) if CHEMISTRY.contains(&c) => json!(c),
        Some(_) => return Err("chemistry must be lipo, lihv or liion".into()),
    };
    let plane_type = match value.get("plane_type").and_then(Value::as_str) {
        None => Value::Null,
        Some(k) if PLANE_TYPES.contains(&k) => json!(k),
        Some(_) => return Err("plane_type must be trainer, sport, glider, fpv_wing or vtol".into()),
    };
    let style: Vec<&str> = value
        .get("style")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).filter(|s| STYLES.contains(s)).collect())
        .unwrap_or_default();
    let motors = value.get("motors").and_then(Value::as_str).unwrap_or("").trim();
    if motors.chars().count() > 80 {
        return Err("motors must contain at most 80 characters".into());
    }
    Ok(json!({
        "props_in": ranged(value, "props_in", 1.0, 40.0)?,
        "blades": ranged(value, "blades", 2.0, 8.0)?,
        "cells": ranged(value, "cells", 1.0, 16.0)?,
        "chemistry": chemistry,
        "cell_v_max": ranged(value, "cell_v_max", 3.5, 4.5)?,
        "cell_v_min": ranged(value, "cell_v_min", 2.5, 3.8)?,
        "capacity_mah": ranged(value, "capacity_mah", 50.0, 1_000_000.0)?,
        "weight_g": ranged(value, "weight_g", 10.0, 2_000_000.0)?,
        "span_mm": ranged(value, "span_mm", 50.0, 20_000.0)?,
        "motors": motors,
        "style": style,
        "plane_type": plane_type,
    }))
}

/// Saves the profile and, when given, the whole note in one go.
pub fn set_controller_profile(key: &str, profile: &Value, comment: Option<&str>) -> Result<Value, String> {
    let mut conn = open()?;
    let profile = clean_profile(profile)?;
    let comment = comment.map(user_comment).transpose()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let changed = tx
        .execute("UPDATE controllers SET profile=?1, profile_at=?3 WHERE controller_key=?2", params![profile.to_string(), key, now()])
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Controller is not in the local catalog".into());
    }
    if let Some(comment) = &comment {
        tx.execute("UPDATE controllers SET comment=?1, comment_at=?3 WHERE controller_key=?2", params![comment, key, now()])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({"key": key, "profile": profile, "comment": comment}))
}

// ---------- board sync (board_sync.rs) ----------

/// Local boards as sync compares them: identity, the note and the profile with their edit times,
/// and the saved parameter set's time and size. Only boards known by their hardware id.
pub fn board_sync_rows() -> Result<Vec<Value>, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare(
            "SELECT c.controller_key, c.board_id, c.vehicle_id, c.comment, c.comment_at, c.profile, c.profile_at,
                    c.first_seen, c.last_seen, COALESCE(m.board_name, ''), COALESCE(m.saved_at, 0), COALESCE(m.count, 0), COALESCE(m.frame, '')
             FROM controllers c LEFT JOIN param_cache_meta m ON m.vehicle_key = c.controller_key
             WHERE c.uid IS NOT NULL AND c.uid != '' AND c.controller_key = c.uid",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "key": row.get::<_, String>(0)?,
                "board_id": row.get::<_, i64>(1)?,
                "vehicle": row.get::<_, String>(2)?,
                "comment": row.get::<_, String>(3)?,
                "comment_at": row.get::<_, i64>(4)?,
                "profile": profile_value(&row.get::<_, String>(5)?),
                "profile_at": row.get::<_, i64>(6)?,
                "first_seen": row.get::<_, i64>(7)?,
                "last_seen": row.get::<_, i64>(8)?,
                "board_name": row.get::<_, String>(9)?,
                "params_at": row.get::<_, i64>(10)?,
                "params_count": row.get::<_, i64>(11)?,
                "params_frame": row.get::<_, String>(12)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Applies a note and a profile from the account to a board known here, each only when it is newer
/// than the one here (last writer wins, as for log notes). Returns whether anything changed.
pub fn merge_board_note(key: &str, comment: &str, comment_at: i64, profile: &Value, profile_at: i64) -> Result<bool, String> {
    let conn = open()?;
    let mut changed = conn
        .execute(
            "UPDATE controllers SET comment=?1, comment_at=?2 WHERE controller_key=?3 AND comment_at < ?2",
            params![user_comment(comment)?, comment_at, key],
        )
        .map_err(|e| e.to_string())?;
    let profile = if profile.is_object() { clean_profile(profile)?.to_string() } else { String::new() };
    changed += conn
        .execute(
            "UPDATE controllers SET profile=?1, profile_at=?2 WHERE controller_key=?3 AND profile_at < ?2",
            params![profile, profile_at, key],
        )
        .map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

/// The saved parameter set of a board here as a JSON object, with when it was saved and its frame.
pub fn local_board_params(key: &str) -> Result<Option<(serde_json::Map<String, Value>, i64, String)>, String> {
    Ok(load_cache_key(key)?.map(|cache| {
        let map = cache.params.into_iter().map(|(name, value)| (name, json!(value))).collect();
        (map, cache.saved_at, cache.frame)
    }))
}

const CLOUD_BOARD_COLUMNS: &str = "key, board_id, board_name, vehicle, first_seen, last_seen, comment, comment_at, profile, profile_at,
    params_at, params_count, params_frame, deleted_at, updated_at";

fn cloud_board_row(row: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "key": row.get::<_, String>(0)?,
        "board_id": row.get::<_, i64>(1)?,
        "board_name": row.get::<_, String>(2)?,
        "vehicle": row.get::<_, String>(3)?,
        "first_seen": row.get::<_, i64>(4)?,
        "last_seen": row.get::<_, i64>(5)?,
        "comment": row.get::<_, String>(6)?,
        "comment_at": row.get::<_, i64>(7)?,
        "profile": profile_value(&row.get::<_, String>(8)?),
        "profile_at": row.get::<_, i64>(9)?,
        "params_at": row.get::<_, i64>(10)?,
        "params_count": row.get::<_, i64>(11)?,
        "params_frame": row.get::<_, String>(12)?,
        "deleted_at": row.get::<_, i64>(13)?,
        "updated_at": row.get::<_, i64>(14)?,
    }))
}

fn upsert_cloud_board(conn: &Connection, row: &Value) -> Result<(), String> {
    let key = row["key"].as_str().unwrap_or("");
    if key.is_empty() {
        return Ok(());
    }
    let profile = if row["profile"].is_object() { row["profile"].to_string() } else { String::new() };
    let int = |name: &str| row[name].as_i64().unwrap_or(0);
    let text = |name: &str| row[name].as_str().unwrap_or("").to_string();
    // A snapshot fetched earlier stays while the account's snapshot is the same one.
    conn.execute(
        "INSERT INTO cloud_boards (key, board_id, board_name, vehicle, first_seen, last_seen, comment, comment_at, profile, profile_at,
            params_at, params_count, params_frame, deleted_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(key) DO UPDATE SET board_id=excluded.board_id, board_name=excluded.board_name, vehicle=excluded.vehicle,
           first_seen=excluded.first_seen, last_seen=excluded.last_seen, comment=excluded.comment, comment_at=excluded.comment_at,
           profile=excluded.profile, profile_at=excluded.profile_at,
           params = CASE WHEN cloud_boards.params_at = excluded.params_at THEN cloud_boards.params ELSE '' END,
           params_fetched_at = CASE WHEN cloud_boards.params_at = excluded.params_at THEN cloud_boards.params_fetched_at ELSE 0 END,
           params_at=excluded.params_at, params_count=excluded.params_count, params_frame=excluded.params_frame,
           deleted_at=excluded.deleted_at, updated_at=excluded.updated_at",
        params![key, int("board_id"), text("board_name"), text("vehicle"), int("first_seen"), int("last_seen"), text("comment"),
            int("comment_at"), profile, int("profile_at"), int("params_at"), int("params_count"), text("params_frame"),
            int("deleted_at"), int("updated_at")],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Replaces the copy of the account's board list. Rows the account no longer lists go.
pub fn store_cloud_boards(rows: &[Value]) -> Result<(), String> {
    let mut conn = open()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let keys: Vec<&str> = rows.iter().filter_map(|row| row["key"].as_str()).collect();
    let existing: Vec<String> = {
        let mut stmt = tx.prepare("SELECT key FROM cloud_boards").map_err(|e| e.to_string())?;
        let found = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?.flatten().collect();
        found
    };
    for key in existing.iter().filter(|key| !keys.contains(&key.as_str())) {
        tx.execute("DELETE FROM cloud_boards WHERE key=?1", [key]).map_err(|e| e.to_string())?;
    }
    for row in rows {
        upsert_cloud_board(&tx, row)?;
    }
    tx.commit().map_err(|e| e.to_string())
}

/// Updates one row of the copy, after a push or a removal.
pub fn store_cloud_board(row: &Value) -> Result<(), String> {
    upsert_cloud_board(&open()?, row)
}

/// Keeps the account's parameter snapshot for a board, for showing it offline.
pub fn store_cloud_params(key: &str, params: &Value, params_at: i64) -> Result<(), String> {
    let conn = open()?;
    conn.execute(
        "UPDATE cloud_boards SET params=?1, params_fetched_at=?2 WHERE key=?3 AND params_at=?4",
        params![params.to_string(), now(), key, params_at],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The copy of the account's boards, removed ones included (`deleted_at` > 0).
pub fn cloud_boards() -> Result<Vec<Value>, String> {
    let conn = open()?;
    let mut stmt = conn
        .prepare(&format!("SELECT {CLOUD_BOARD_COLUMNS} FROM cloud_boards ORDER BY last_seen DESC"))
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], cloud_board_row).map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// The account's snapshot for one board as kept here: (params, params_at, frame). None when it was
/// never fetched or the account's snapshot changed since.
pub fn cloud_board_params(key: &str) -> Result<Option<(Value, i64, String)>, String> {
    let conn = open()?;
    let found = conn.query_row(
        "SELECT params, params_at, params_frame FROM cloud_boards WHERE key=?1 AND deleted_at = 0",
        [key],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)),
    );
    let Ok((text, at, frame)) = found else {
        return Ok(None);
    };
    Ok(serde_json::from_str::<Value>(&text).ok().filter(Value::is_object).map(|params| (params, at, frame)))
}

/// Forgets the copy of the account's boards: on sign-out, another account, or sync turned off.
pub fn clear_cloud_boards() -> Result<(), String> {
    open()?.execute("DELETE FROM cloud_boards", []).map_err(|e| e.to_string())?;
    Ok(())
}

/// Logs stored here for a board.
pub fn board_log_count(key: &str) -> usize {
    fs::read_dir(data_dir().join("logs").join(key))
        .map(|dir| dir.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "bin")).count())
        .unwrap_or(0)
}

pub fn database_path() -> String {
    data_dir().join("catalog.sqlite3").display().to_string()
}

fn open() -> Result<Connection, String> {
    let path = data_dir().join("catalog.sqlite3");
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    crate::migrate::apply(&conn)?;
    import_existing_artifacts(&conn);
    Ok(conn)
}

fn import_existing_artifacts(conn: &Connection) {
    let root = data_dir().join("firmware").join("artifacts");
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let manifest = entry.path().join("manifest.json");
        let Ok(bytes) = fs::read(&manifest) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice(&bytes) else {
            continue;
        };
        let _ = store_firmware(conn, &value);
    }
}

pub(crate) fn data_dir() -> PathBuf {
    if let Some(path) = APP_DATA_DIR.get() {
        let _ = fs::create_dir_all(path);
        return path.clone();
    }
    // A second headless bridge (a second "device" for trying sync) keeps its own catalog and session.
    if let Some(path) = std::env::var_os("ARDULOOPS_DATA_DIR").filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        let _ = fs::create_dir_all(&path);
        return path;
    }
    let root = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir())
    } else if let Some(value) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(value)
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(".local/share")
    };
    let path = root.join("ArduLoops");
    let _ = fs::create_dir_all(&path);
    path
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct ParamCache {
    pub frame: String,
    pub board_name: String,
    pub saved_at: i64,
    pub params: HashMap<String, f64>,
    /// Where the set came from: "link", "log:<log id>", "cloud" (the account's snapshot), or "" (a link, before this was kept).
    pub source: String,
}

pub(crate) fn vehicle_cache_key(frame: &str, board_name: &str, boot_uid: &str) -> String {
    if !boot_uid.is_empty() {
        return boot_uid.to_string();
    }
    if !board_name.is_empty() {
        return format!("board:{board_name}");
    }
    if !frame.is_empty() {
        return format!("frame:{frame}");
    }
    "last".into()
}

/// Stores the parameters received from a vehicle. A complete download replaces that vehicle's rows.
pub fn remember_params(
    frame: &str,
    board_name: &str,
    boot_uid: &str,
    params: &HashMap<String, f64>,
    replace_all: bool,
) -> Result<(), String> {
    if params.is_empty() {
        return Ok(());
    }
    let mut conn = open()?;
    // One commit for the whole set: a commit per row costs seconds for a full download.
    let conn = conn.transaction().map_err(|e| e.to_string())?;
    let key = vehicle_cache_key(frame, board_name, boot_uid);
    let at = now();
    if replace_all {
        conn.execute("DELETE FROM param_cache WHERE vehicle_key=?1", [&key])
            .map_err(|e| e.to_string())?;
    }
    let mut insert = conn
        .prepare(
            "INSERT INTO param_cache (vehicle_key, name, value, saved_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(vehicle_key, name) DO UPDATE SET value=excluded.value, saved_at=excluded.saved_at",
        )
        .map_err(|e| e.to_string())?;
    for (name, value) in params {
        insert.execute(params![key, name, value, at]).map_err(|e| e.to_string())?;
    }
    drop(insert);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM param_cache WHERE vehicle_key=?1", [&key], |row| row.get(0))
        .unwrap_or(params.len() as i64);
    conn.execute(
        "INSERT INTO param_cache_meta (vehicle_key, frame, board_name, boot_uid, saved_at, count, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'link')
         ON CONFLICT(vehicle_key) DO UPDATE SET frame=excluded.frame, board_name=excluded.board_name, boot_uid=excluded.boot_uid, saved_at=excluded.saved_at, count=excluded.count, source='link'",
        params![key, frame, board_name, boot_uid, at, count],
    )
    .map_err(|e| e.to_string())?;
    conn.commit().map_err(|e| e.to_string())?;
    // The account gets the new snapshot once the download (or a run of edits) settles.
    crate::board_sync::poke(20);
    Ok(())
}

/// One parameter changed after the full set was saved.
pub fn remember_param(frame: &str, board_name: &str, boot_uid: &str, name: &str, value: f64) -> Result<(), String> {
    if name.is_empty() {
        return Ok(());
    }
    let mut one = HashMap::new();
    one.insert(name.to_string(), value);
    remember_params(frame, board_name, boot_uid, &one, false)
}

/// Saved parameters for this vehicle identity. Empty when that vehicle has never been cached.
pub fn params_for(frame: &str, board_name: &str, boot_uid: &str) -> Result<Option<ParamCache>, String> {
    load_cache_key(&vehicle_cache_key(frame, board_name, boot_uid))
}

fn load_cache_key(key: &str) -> Result<Option<ParamCache>, String> {
    let conn = open()?;
    let meta = conn.query_row(
        "SELECT frame, board_name, saved_at, source FROM param_cache_meta WHERE vehicle_key=?1",
        [key],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?)),
    );
    let Ok((frame, board_name, saved_at, source)) = meta else {
        return Ok(None);
    };
    let mut params = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT name, value FROM param_cache WHERE vehicle_key=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([key], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))
        .map_err(|e| e.to_string())?;
    for row in rows.flatten() {
        params.insert(row.0, row.1);
    }
    if params.is_empty() {
        return Ok(None);
    }
    Ok(Some(ParamCache { frame, board_name, saved_at, params, source }))
}

/// The saved parameter set of one board by its key: this device's copy, else the account's snapshot.
pub fn board_saved_params(key: &str) -> Result<Option<ParamCache>, String> {
    if let Some(cache) = load_cache_key(key)? {
        return Ok(Some(cache));
    }
    let Some((params, saved_at, frame)) = cloud_board_params(key)? else { return Ok(None) };
    let board_name = open()?
        .query_row("SELECT board_name FROM cloud_boards WHERE key=?1", [key], |row| row.get::<_, String>(0))
        .unwrap_or_default();
    let params: HashMap<String, f64> = params.as_object().into_iter().flatten()
        .filter_map(|(name, value)| value.as_f64().map(|v| (name.clone(), v)))
        .collect();
    if params.is_empty() {
        return Ok(None);
    }
    Ok(Some(ParamCache { frame, board_name, saved_at, params, source: "cloud".into() }))
}

/// The note and profile saved for a board on this device, if it is saved here.
pub fn saved_board_note(key: &str) -> Option<(String, Value)> {
    open().ok()?
        .query_row("SELECT comment, profile FROM controllers WHERE controller_key=?1", [key], |row| {
            Ok((row.get::<_, String>(0)?, profile_value(&row.get::<_, String>(1)?)))
        })
        .ok()
}

/// A saved board as the assistant names it: the note's first line, the board name, and the vehicle type.
/// Local boards first, then the account's.
pub fn board_brief(key: &str) -> Option<(String, String, String)> {
    let conn = open().ok()?;
    let local = conn.query_row(
        "SELECT c.comment, c.vehicle_id, COALESCE(m.board_name, '') FROM controllers c LEFT JOIN param_cache_meta m ON m.vehicle_key = c.controller_key WHERE c.controller_key=?1",
        [key],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
    );
    let (comment, vehicle, board_name) = match local {
        Ok(row) => row,
        Err(_) => conn
            .query_row("SELECT comment, vehicle, board_name FROM cloud_boards WHERE key=?1 AND deleted_at = 0", [key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })
            .ok()?,
    };
    let title = comment.lines().next().unwrap_or("").trim().to_string();
    Some((title, board_name, vehicle))
}

/// What a flight log says about the board that wrote it (dflog::log_identity).
pub struct LogBoard {
    pub key: String,
    pub board_name: String,
    pub board_id: i64,
    pub vehicle: String,
    pub params: HashMap<String, f64>,
}

/// Makes a saved board from a flight log, or brings an existing one up to that log. The board is
/// known by the hardware id the log carries, like a board seen on a link, so its logs, chats, and
/// note find it, and board sync takes it to the account. The log's parameters become the board's
/// saved set unless a set read from a link is already there. `comment` is the whole note (name on
/// the first line); `profile` replaces the profile when given.
pub fn board_from_log(board: &LogBoard, log_id: &str, comment: Option<&str>, profile: Option<&Value>) -> Result<Value, String> {
    if board.key.is_empty() {
        return Err("The log carries no board hardware id.".into());
    }
    let mut conn = open()?;
    let out = board_from_log_in(&mut conn, board, log_id, comment, profile)?;
    crate::board_sync::poke(5);
    Ok(out)
}

fn board_from_log_in(conn: &mut Connection, board: &LogBoard, log_id: &str, comment: Option<&str>, profile: Option<&Value>) -> Result<Value, String> {
    let comment = comment.map(user_comment).transpose()?;
    let profile = profile.filter(|p| !p.is_null()).map(clean_profile).transpose()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let at = now();
    let created = tx
        .execute(
            "INSERT INTO controllers (controller_key, board_id, vehicle_id, system_id, component_id, uid, first_seen, last_seen)
             VALUES (?1, ?2, ?3, 0, 0, ?1, ?4, 0) ON CONFLICT(controller_key) DO NOTHING",
            params![board.key, board.board_id, board.vehicle, at],
        )
        .map_err(|e| e.to_string())?
        > 0;
    if let Some(comment) = &comment {
        tx.execute("UPDATE controllers SET comment=?1, comment_at=?3 WHERE controller_key=?2", params![comment, board.key, at])
            .map_err(|e| e.to_string())?;
    }
    if let Some(profile) = &profile {
        tx.execute("UPDATE controllers SET profile=?1, profile_at=?3 WHERE controller_key=?2", params![profile.to_string(), board.key, at])
            .map_err(|e| e.to_string())?;
    }
    let held: Option<String> = tx
        .query_row("SELECT source FROM param_cache_meta WHERE vehicle_key=?1", [&board.key], |row| row.get(0))
        .ok();
    let from_link = held.as_deref().is_some_and(|s| s.is_empty() || s == "link");
    let source = format!("log:{log_id}");
    let params_written = !from_link && !board.params.is_empty();
    if params_written {
        tx.execute("DELETE FROM param_cache WHERE vehicle_key=?1", [&board.key]).map_err(|e| e.to_string())?;
        let mut insert = tx
            .prepare("INSERT INTO param_cache (vehicle_key, name, value, saved_at) VALUES (?1, ?2, ?3, ?4)")
            .map_err(|e| e.to_string())?;
        for (name, value) in &board.params {
            insert.execute(params![board.key, name, value, at]).map_err(|e| e.to_string())?;
        }
        drop(insert);
        tx.execute(
            "INSERT INTO param_cache_meta (vehicle_key, frame, board_name, boot_uid, saved_at, count, source) VALUES (?1, ?2, ?3, ?1, ?4, ?5, ?6)
             ON CONFLICT(vehicle_key) DO UPDATE SET frame=excluded.frame, board_name=excluded.board_name, boot_uid=excluded.boot_uid,
               saved_at=excluded.saved_at, count=excluded.count, source=excluded.source",
            params![board.key, board.vehicle, board.board_name, at, board.params.len() as i64, source],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({
        "key": board.key,
        "created": created,
        "board_name": board.board_name,
        "vehicle": board.vehicle,
        "params_saved": if params_written { json!(board.params.len()) } else { json!(0) },
        "params_kept": from_link,
        "comment": comment,
        "profile": profile,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identifies_numeric_board_and_short_git() {
        let mut s = Sample::empty();
        s.ok = true;
        s.frame = "copter".into();
        s.telemetry.insert("AUTOPILOT_VERSION".into(), json!({"system_id":1,"component_id":1,"data":{
            "board_version": 1081_u64 << 16, "flight_custom_version":[100,98,101,101,55,57,50,49]}}));
        let conn = Connection::open_in_memory().unwrap();
        let c = connected_board(&s, &conn).unwrap();
        assert_eq!(c.board_id, 1081);
        assert_eq!(c.git_identity.as_deref(), Some("dbee7921"));
    }

    #[test]
    fn uses_boot_message_identifier_when_mavlink_uid_is_zero() {
        let mut s = Sample::empty();
        s.ok = true;
        s.frame = "copter".into();
        let (name, uid) = crate::link::boot_identity("JHEM_JHEF405 002F0035 4D535012 20303932").unwrap();
        s.board_name = name;
        s.boot_uid = uid;
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE firmware_artifacts (board_name TEXT, board_id INTEGER, updated_at INTEGER);") .unwrap();
        conn.execute(
            "INSERT INTO firmware_artifacts VALUES ('JHEM_JHEF405', 1081, 1)",
            [],
        )
        .unwrap();
        let c = connected_board(&s, &conn).unwrap();
        assert_eq!(c.board_id, 1081);
        assert_eq!(c.uid.as_deref(), Some("002F00354D53501220303932"));
    }

    #[test]
    fn source_hash_matches_the_build_hash() {
        assert!(same_source("dbe79216", "dbe792162d06cab66c3475fd5556bf7a120f119e"));
        assert!(same_source("dbe79216", "ArduCopter V4.6.3 (dbe79216)"));
        assert!(!same_source("dbe79216", "aaaaaaaa"));
        assert!(!same_source("", "dbe79216"));
    }

    #[test]
    fn recorded_flash_follows_the_controller_uid() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE controllers (
                controller_key TEXT PRIMARY KEY, board_id INTEGER NOT NULL, vehicle_id TEXT NOT NULL,
                system_id INTEGER NOT NULL, component_id INTEGER NOT NULL, uid TEXT,
                flashed_artifact_id TEXT, first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL)",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO controllers VALUES ('abc', 1081, 'copter', 1, 1, '0000000000000001', NULL, 1, 1)",
            [],
        )
        .unwrap();
        mark_flashed(
            &conn,
            &json!({"board_id":1081,"system_id":1,"component_id":1,"version":{"uid":1}}),
            "artifact-a",
            "copter",
        )
        .unwrap();
        let stored: String = conn
            .query_row("SELECT flashed_artifact_id FROM controllers WHERE controller_key='abc'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stored, "artifact-a");
    }

    #[test]
    fn a_profile_keeps_known_fields_and_rejects_bad_numbers() {
        let clean = super::clean_profile(&serde_json::json!({
            "props_in": 5, "cells": 6, "chemistry": "lipo", "weight_g": 650, "style": ["freestyle", "dance"], "extra": 1,
        }))
        .unwrap();
        assert_eq!(clean["props_in"], 5.0);
        assert_eq!(clean["style"], serde_json::json!(["freestyle"]));
        assert!(clean.get("extra").is_none());
        assert!(super::clean_profile(&serde_json::json!({ "cells": 40 })).is_err());
        assert!(super::clean_profile(&serde_json::json!({ "chemistry": "nimh" })).is_err());
        let plane = super::clean_profile(&serde_json::json!({ "span_mm": 1200, "plane_type": "glider", "cell_v_min": 2.8 })).unwrap();
        assert_eq!(plane["span_mm"], 1200.0);
        assert_eq!(plane["plane_type"], "glider");
        assert!(super::clean_profile(&serde_json::json!({ "cell_v_max": 5.0 })).is_err());
    }

    #[test]
    fn user_comment_is_trimmed_and_limited() {
        assert_eq!(user_comment("  Field test  ").unwrap(), "Field test");
        assert!(user_comment(&"a".repeat(2_001)).is_err());
    }
}

#[cfg(test)]
mod board_from_log_tests {
    use super::*;

    fn catalog() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrate::apply(&conn).unwrap();
        conn
    }

    fn board(params: &[(&str, f64)]) -> LogBoard {
        LogBoard {
            key: "003100493233511737353639".into(),
            board_name: "MatekH743-bdshot".into(),
            board_id: 1013,
            vehicle: "copter".into(),
            params: params.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
        }
    }

    fn saved(conn: &Connection, name: &str) -> Option<f64> {
        conn.query_row("SELECT value FROM param_cache WHERE vehicle_key=?1 AND name=?2", params!["003100493233511737353639", name], |r| r.get(0)).ok()
    }

    #[test]
    fn a_log_makes_a_board_with_its_parameters_and_note() {
        let mut conn = catalog();
        let out = board_from_log_in(&mut conn, &board(&[("ATC_RAT_RLL_P", 0.12), ("FRAME_TYPE", 18.0)]), "003100493233511737353639/a.bin", Some("Quad 7\nlong range"), None).unwrap();
        assert_eq!(out["created"], json!(true));
        assert_eq!(out["params_saved"], json!(2));
        let (uid, vehicle, comment): (String, String, String) = conn
            .query_row("SELECT uid, vehicle_id, comment FROM controllers WHERE controller_key=?1", ["003100493233511737353639"], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((uid.as_str(), vehicle.as_str(), comment.as_str()), ("003100493233511737353639", "copter", "Quad 7\nlong range"));
        let source: String = conn.query_row("SELECT source FROM param_cache_meta WHERE vehicle_key=?1", ["003100493233511737353639"], |r| r.get(0)).unwrap();
        assert_eq!(source, "log:003100493233511737353639/a.bin");
        assert_eq!(saved(&conn, "ATC_RAT_RLL_P"), Some(0.12));

        // A later log replaces a set that came from a log; the board is not made twice.
        let again = board_from_log_in(&mut conn, &board(&[("ATC_RAT_RLL_P", 0.15)]), "003100493233511737353639/b.bin", None, None).unwrap();
        assert_eq!(again["created"], json!(false));
        assert_eq!(saved(&conn, "ATC_RAT_RLL_P"), Some(0.15));
        assert_eq!(saved(&conn, "FRAME_TYPE"), None);
    }

    #[test]
    fn a_set_read_from_a_link_is_kept() {
        let mut conn = catalog();
        board_from_log_in(&mut conn, &board(&[("ATC_RAT_RLL_P", 0.12)]), "x/a.bin", None, None).unwrap();
        conn.execute("UPDATE param_cache_meta SET source='link' WHERE vehicle_key=?1", ["003100493233511737353639"]).unwrap();
        let out = board_from_log_in(&mut conn, &board(&[("ATC_RAT_RLL_P", 0.2)]), "x/b.bin", None, None).unwrap();
        assert_eq!(out["params_kept"], json!(true));
        assert_eq!(out["params_saved"], json!(0));
        assert_eq!(saved(&conn, "ATC_RAT_RLL_P"), Some(0.12));
    }
}
