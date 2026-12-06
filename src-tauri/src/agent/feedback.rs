// A rating of one assistant turn, sent to ArduLoops with the chat it rates.

/// Bodies longer than this (pictures, mostly) are replaced by their size in the chat sent with a rating.
const FEEDBACK_BODY_MAX: usize = 200_000;

/// The whole chat as the app holds it: every message row (tool calls and results, folded context, notes), the
/// cards with their outcomes, and which turn was rated (`rated_turn_at`, the time of its user message).
fn feedback_chat(c: &Connection, chat: &str, turn_at: i64) -> Result<Value, (u16, String)> {
    let mut rows = Vec::new();
    let mut st = c
        .prepare("SELECT id, role, body, created_at FROM ai_message WHERE chat_id=?1 ORDER BY id")
        .map_err(|e| (500, e.to_string()))?;
    let iter = st
        .query_map([chat], |row| {
            let body: String = row.get(2)?;
            let body = if body.len() > FEEDBACK_BODY_MAX { format!("[{} bytes left out]", body.len()) } else { body };
            Ok(json!({ "id": row.get::<_, i64>(0)?, "role": row.get::<_, String>(1)?, "body": body, "at": row.get::<_, i64>(3)? }))
        })
        .map_err(|e| (500, e.to_string()))?;
    rows.extend(iter.flatten());
    if rows.is_empty() {
        return Err((404, "No such chat".into()));
    }
    let shown = messages(c, chat)?;
    Ok(json!({
        "messages": rows,
        "proposals": shown["proposals"],
        "skills": shown["skills"],
        "rated_turn_at": turn_at,
    }))
}

fn active_model(c: &Connection) -> String {
    c.query_row("SELECT provider || '/' || model FROM ai_provider WHERE active=1 LIMIT 1", [], |r| r.get(0))
        .unwrap_or_default()
}

/// POST /ai/feedback {id, rating, chat?, turn_at?, model?}. `model` is what the chat shows. With `chat` the chat goes along. Needs no sign-in: the record carries no account.
fn send_feedback(c: &Connection, body: &Value) -> Result<Value, (u16, String)> {
    let mut out = json!({
        "id": body["id"],
        "rating": body["rating"],
        "app": env!("CARGO_PKG_VERSION"),
        "model": body["model"].as_str().filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| active_model(c)),
    });
    if let Some(chat) = body["chat"].as_str().filter(|s| !s.is_empty()) {
        out["chat"] = feedback_chat(c, chat, body["turn_at"].as_i64().unwrap_or(0))?;
    }
    post_json(&format!("{}/v1/feedback", api_base()), None, &out).map_err(|e| (502, e))
}
