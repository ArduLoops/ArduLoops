// Waiting for a USB flash to finish before the turn goes on.

/// Longest wait: the uploader looks for the bootloader for 60 s, then erases and writes the image.
const FLASH_WAIT_S: f64 = 300.0;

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

/// Reads the uploader once a second until it reports `written_verified` or `failed`, or the wait runs out.
/// Returns the last status without its log; on time-out `state` is `failed` with an `error` saying so.
fn follow_flash(plan: &str) -> Value {
    let deadline = now_f64() + FLASH_WAIT_S;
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
            (_, Some("writing")) => {
                let done = last["done"].as_f64().unwrap_or(0.0);
                let total = last["total"].as_f64().unwrap_or(0.0).max(1.0);
                format!("writing {}%", (done * 100.0 / total).round())
            }
            (_, Some(stage)) => stage.to_string(),
            _ => "waiting".to_string(),
        };
        live_tool("flash", &json!({ "action": phase }));
        if now_f64() >= deadline {
            return json!({
                "state": "failed",
                "plan_id": plan,
                "error": "The upload did not finish within 5 minutes; `firmware_flash` `status` reads where it stopped",
                "last": last,
            });
        }
    }
}
