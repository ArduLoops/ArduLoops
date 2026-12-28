// Waiting for a USB flash to finish before the turn goes on.

/// Longest wait: the uploader looks for the bootloader for 60 s, then erases and writes the image.
const FLASH_WAIT_S: f64 = 300.0;
/// DFU also copies the old firmware and erases the whole chip: 2 MB take several minutes.
const DFU_WAIT_S: f64 = 1200.0;

/// Whether a flash card's payload names a DFU plan.
fn dfu_plan(payload: &str) -> bool {
    serde_json::from_str::<Value>(payload).ok().and_then(|v| v["plan_id"].as_str().map(crate::fc::plan::is_dfu)).unwrap_or(false)
}

/// Starts the approved flash and blocks until the uploader reports `written_verified` or `failed`. The card stays
/// `waiting` meanwhile and cannot be rejected: an upload that has started is not stopped halfway.
fn await_flash(c: &Connection, id: &str, payload: &str) -> Value {
    let _ = c.execute("UPDATE ai_proposal SET status='waiting' WHERE id=?1 AND status='pending'", params![id]);
    live_tool("flash", &json!({ "action": "starting" }));
    let args: Value = serde_json::from_str(payload).unwrap_or_else(|_| json!({}));
    let sent = bridge_post("/firmware/flash", &args, 60);
    if action_failed(&sent) {
        let error = sent.get("error").and_then(|v| v.as_str()).unwrap_or("The flash did not start");
        set_wait_status(c, id, "failed", Some(error));
        return json!({ "status": "failed", "action": "flash", "error": error });
    }
    finish_flash(c, id, payload)
}

/// Follows a started upload to its end and stores that end on its `waiting` card.
fn finish_flash(c: &Connection, id: &str, payload: &str) -> Value {
    let args: Value = serde_json::from_str(payload).unwrap_or_else(|_| json!({}));
    let end = follow_flash(args["plan_id"].as_str().unwrap_or(""));
    if end["state"] == "written_verified" {
        let stored = merge_payload(payload, "result", end.clone());
        c.execute(
            "UPDATE ai_proposal SET status='applied', payload=?1 WHERE id=?2 AND status='waiting'",
            params![stored, id],
        ).ok();
        return json!({ "status": "applied", "action": "flash", "result": end });
    }
    let error = end["error"].as_str().unwrap_or("The upload failed").to_string();
    set_wait_status(c, id, "failed", Some(&error));
    json!({ "status": "failed", "action": "flash", "error": error, "result": end })
}

/// Cards left `waiting` when the app closed: no turn answers them any more. An upload runs in its own process, so its
/// card still gets the result.
fn settle_waits(c: &Connection) {
    let Ok(mut st) = c.prepare("SELECT id, kind, payload FROM ai_proposal WHERE status='waiting'") else { return };
    let rows: Vec<(String, String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|rows| rows.flatten().collect()).unwrap_or_default();
    for (id, kind, payload) in rows {
        if kind != "flash" {
            set_wait_status(c, &id, "failed", Some("The app was closed before this finished."));
            continue;
        }
        std::thread::spawn(move || {
            if let Ok(c) = conn() {
                finish_flash(&c, &id, &payload);
            }
        });
    }
}

/// Reads the uploader once a second until it reports `written_verified` or `failed`, or the wait runs out.
/// Returns the last status without its log; on time-out `state` is `failed` with an `error` saying so.
fn follow_flash(plan: &str) -> Value {
    let wait = if crate::fc::plan::is_dfu(plan) { DFU_WAIT_S } else { FLASH_WAIT_S };
    let deadline = now_f64() + wait;
    let mut last = Value::Null;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let status = bridge_post("/firmware/flash", &json!({ "action": "status", "plan_id": plan }), 10);
        let state = status["state"].as_str().unwrap_or("").to_string();
        if !state.is_empty() {
            last = status;
            if let Some(obj) = last.as_object_mut() {
                obj.remove("log_tail");
            }
        }
        if state == "written_verified" || state == "failed" {
            return last;
        }
        let phase = match (state.as_str(), last["stage"].as_str()) {
            ("waiting_for_bootloader", _) => "waiting for the bootloader".to_string(),
            (_, Some(stage @ ("writing" | "backing_up" | "verifying"))) if last["total"].as_f64().is_some_and(|t| t > 0.0) => {
                let done = last["done"].as_f64().unwrap_or(0.0);
                let total = last["total"].as_f64().unwrap_or(0.0).max(1.0);
                format!("{} {}%", stage.replace('_', " "), (done * 100.0 / total).round())
            }
            (_, Some(stage)) => stage.to_string(),
            _ => "waiting".to_string(),
        };
        live_tool("flash", &json!({ "action": phase }));
        if now_f64() >= deadline {
            return json!({
                "state": "failed",
                "plan_id": plan,
                "error": "The upload did not finish in time; `firmware_flash` `status` reads where it stopped",
                "last": last,
            });
        }
    }
}
