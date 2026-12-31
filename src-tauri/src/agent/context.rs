// Folded chat context and the recent-turn window.


const RECENT_TURNS: usize = 6;
const RECENT_FLOOR: usize = 2;
const RECENT_BUDGET: usize = 160_000;
const NOTE_CAP: usize = 10_000;

struct MsgRow {
    id: i64,
    role: String,
    body: String,
}

struct ContextPlan {
    opening: Option<String>,
    later_turns: usize,
    summary: Option<String>,
    recent: Vec<(String, String)>,
}

fn prepare_context(c: &Connection, chat: &str) -> String {
    let rows = load_chat_rows(c, chat);
    let plan = plan_context(&rows);
    if let Some(note) = plan.summary.clone() {
        live_note(&note);
        save_context(c, chat, &note);
    }
    format!("{}{}", render_context(&plan), open_work_plan(&rows))
}

/// The result of a `work_plan` call, or nothing for any other row.
fn work_plan_row(row: &MsgRow) -> Option<Value> {
    if row.role != "tool" || !row.body.contains("\"work_plan\"") {
        return None;
    }
    let mut value: Value = serde_json::from_str(&row.body).ok()?;
    (value["name"] == "work_plan").then(|| value["output"].take())
}

/// The plan of a turn that is going on after a card, as its own block. It ends with the run that gave the reply:
/// that run's `work` row does not say `waits`. A turn cut off by a restart has only its notice. A pause at the tool
/// limit is not an end: the work goes on with the next message. A finished plan sends nothing.
fn open_work_plan(rows: &[MsgRow]) -> String {
    let mut paused = false;
    let mut over = |row: &MsgRow| match row.role.as_str() {
        "work" => !std::mem::take(&mut paused) && serde_json::from_str::<Value>(&row.body).map_or(true, |work| work["waits"] != json!(true)),
        "assistant" => {
            paused = row.body == PAUSED_TURN;
            row.body == STOPPED_TURN
        }
        _ => false,
    };
    let latest = rows.iter().rev().take_while(|row| !over(row)).filter_map(work_plan_row).find(|plan| plan["ok"] == json!(true));
    let Some(steps) = latest.as_ref().and_then(|plan| plan["steps"].as_array()) else { return String::new() };
    if !steps.iter().any(plan_step_open) {
        return String::new();
    }
    let lines: Vec<String> = steps.iter().enumerate().map(|(i, step)| {
        format!("{}. [{}] {}", i + 1, step["status"].as_str().unwrap_or("pending"), step["text"].as_str().unwrap_or(""))
    }).collect();
    xml_block("work_plan", &lines.join("\n"))
}

fn save_context(c: &Connection, chat: &str, note: &str) {
    let note = note.trim();
    if note.is_empty() {
        return;
    }
    c.execute(
        "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'context', ?2, ?3)",
        params![chat, note, now()],
    ).ok();
}

struct CompactJobs {
    running: HashSet<String>,
    again: HashSet<String>,
}

static COMPACT_JOBS: LazyLock<Mutex<CompactJobs>> = LazyLock::new(|| Mutex::new(CompactJobs { running: HashSet::new(), again: HashSet::new() }));

fn schedule_compact(chat: &str, provider: &str, model: &str, key: &str) {
    if chat.is_empty() || provider.is_empty() {
        return;
    }
    let mut jobs = match COMPACT_JOBS.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    if !jobs.running.insert(chat.to_string()) {
        jobs.again.insert(chat.to_string());
        return;
    }
    drop(jobs);
    let chat = chat.to_string();
    let provider = provider.to_string();
    let model = model.to_string();
    let key = key.to_string();
    thread::spawn(move || {
        loop {
            fold_pending(&chat, &provider, &model, &key);
            let Ok(mut jobs) = COMPACT_JOBS.lock() else { break };
            if jobs.again.remove(&chat) {
                continue;
            }
            jobs.running.remove(&chat);
            break;
        }
    });
}

fn fold_pending(chat: &str, provider: &str, model: &str, key: &str) {
    let Ok(c) = conn() else { return };
    for _ in 0..24 {
        let rows = load_chat_rows(&c, chat);
        let Some((through, lines)) = next_fold_turn(&rows) else { break };
        let plan = plan_context(&rows);
        let source = fold_source(plan.summary.as_deref(), &lines);
        let Ok(text) = compact_history(provider, model, key, &source) else { break };
        let note = clip_chars(&text, NOTE_CAP);
        if note.is_empty() {
            break;
        }
        let body = json!({ "through": through, "text": note }).to_string();
        if c.execute(
            "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'compact', ?2, ?3)",
            params![chat, body, now()],
        ).is_err() {
            break;
        }
    }
}

fn load_chat_rows(c: &Connection, chat: &str) -> Vec<MsgRow> {
    let mut rows = Vec::new();
    if let Ok(mut st) = c.prepare("SELECT id, role, body FROM ai_message WHERE chat_id=?1 ORDER BY id") {
        let _ = st.query_map([chat], |row| {
            Ok(MsgRow { id: row.get(0)?, role: row.get(1)?, body: row.get(2)? })
        }).map(|iter| {
            for item in iter.flatten() {
                rows.push(item);
            }
        });
    }
    rows
}

fn compact_note(body: &str) -> Option<(i64, String)> {
    let value: Value = serde_json::from_str(body).ok()?;
    let through = value["through"].as_i64()?;
    let text = value["text"].as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    Some((through, text.to_string()))
}

struct ChatIndex {
    visible: Vec<usize>,
    user_at: Vec<usize>,
    opening_at: Option<usize>,
}

fn chat_index(rows: &[MsgRow]) -> ChatIndex {
    let visible: Vec<usize> = rows.iter().enumerate()
        .filter(|(_, row)| !matches!(row.role.as_str(), "held" | "work" | "compact" | "context" | "skill" | "thought"))
        // This turn's plan has its own block; an earlier one is over.
        .filter(|(_, row)| work_plan_row(row).is_none())
        .map(|(i, _)| i)
        .collect();
    let user_at: Vec<usize> = visible.iter().copied().filter(|&i| rows[i].role == "user").collect();
    let opening_at = user_at.first().copied();
    ChatIndex { visible, user_at, opening_at }
}

fn recent_count(rows: &[MsgRow], index: &ChatIndex) -> usize {
    let n = index.user_at.len();
    if n == 0 {
        return 0;
    }
    if n <= RECENT_FLOOR {
        return n;
    }
    let mut turns = RECENT_TURNS.min(n);
    while turns > RECENT_FLOOR && window_chars(rows, index, turns) > RECENT_BUDGET {
        turns -= 1;
    }
    turns
}

fn recent_at(index: &ChatIndex, turns: usize) -> usize {
    let n = index.user_at.len();
    if n == 0 {
        return usize::MAX;
    }
    if n > turns {
        index.user_at[n - turns]
    } else {
        index.opening_at.unwrap_or(usize::MAX)
    }
}

fn window_chars(rows: &[MsgRow], index: &ChatIndex, turns: usize) -> usize {
    let start = recent_at(index, turns);
    index.visible.iter().filter(|&&i| start == usize::MAX || i >= start).filter(|&&i| index.opening_at != Some(i)).map(|&i| rows[i].body.chars().count()).sum()
}

fn plan_context(rows: &[MsgRow]) -> ContextPlan {
    let mut summary = None;
    let mut through = 0i64;
    for row in rows {
        if row.role == "compact" {
            if let Some((id, text)) = compact_note(&row.body) {
                if id >= through {
                    through = id;
                    summary = Some(clip_chars(&text, NOTE_CAP));
                }
            }
        }
    }
    let index = chat_index(rows);
    let opening = index.opening_at.map(|i| rows[i].body.trim().to_string()).filter(|text| !text.is_empty());
    let later_turns = index.user_at.len().saturating_sub(usize::from(opening.is_some()));
    let start = recent_at(&index, recent_count(rows, &index));
    let mut recent = Vec::new();
    for &i in &index.visible {
        if start == usize::MAX || i < start || index.opening_at == Some(i) {
            continue;
        }
        let row = &rows[i];
        recent.push((row.role.clone(), for_context(&row.role, &row.body)));
    }
    ContextPlan { opening, later_turns, summary, recent }
}

fn next_fold_turn(rows: &[MsgRow]) -> Option<(i64, Vec<(String, String)>)> {
    let mut through = 0i64;
    for row in rows {
        if row.role == "compact" {
            if let Some((id, _)) = compact_note(&row.body) {
                through = through.max(id);
            }
        }
    }
    let index = chat_index(rows);
    let turns = recent_count(rows, &index);
    if index.user_at.len() <= turns {
        return None;
    }
    let start = recent_at(&index, turns);
    let mut lines = Vec::new();
    let mut end = 0i64;
    let mut started = false;
    for &i in &index.visible {
        if i >= start {
            break;
        }
        let row = &rows[i];
        if index.opening_at == Some(i) || row.id <= through {
            continue;
        }
        if !matches!(row.role.as_str(), "user" | "steer" | "assistant" | "tool") {
            continue;
        }
        if started && row.role == "user" {
            break;
        }
        started = true;
        end = row.id;
        lines.push((row.role.clone(), for_context(&row.role, &row.body)));
    }
    if lines.is_empty() { None } else { Some((end, lines)) }
}

fn fold_source(summary: Option<&str>, lines: &[(String, String)]) -> String {
    let note = summary.unwrap_or("(none)");
    let body = lines.iter().map(|(role, text)| format!("{role}: {text}")).collect::<Vec<_>>().join("\n");
    format!("{}\n{}", xml_block("previous_note", note), xml_block("turns_to_fold", &body))
}

fn compact_prompt(source: &str) -> String {
    format!(
        "Update the note of this chat. previous_note is the note so far. turns_to_fold is the single next turn to add, and it is newer. Where they conflict, the turn replaces the note: a changed value, a new decision, or a limit the user restates wins. Where they do not conflict, keep the previous note. Write the note as plain headings, without those tags. Keep every heading below, in this order. If a heading has nothing, write none under it.\nConstraints: limits and refusals the user stated, in their words.\nDecisions: what was agreed, rejected, or already written, with parameter names and values.\nFindings: measurements and log results that a tool or a reply actually returned.\nVehicle: board, frame, link, and log ids that later turns still need.\nOpen: work that was started and is not finished.\nDo not invent a measurement. Do not add a method the user ruled out. Carry every constraint, decision, and finding from the previous note forward even when this turn does not repeat it. Stay under 8000 characters.\n\n{source}"
    )
}

fn compact_history(provider: &str, model: &str, key: &str, source: &str) -> Result<String, String> {
    call_provider(provider, model, key, &compact_prompt(source), &[])
}

fn clip_chars(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max).collect();
    out.push('…');
    out
}

fn xml_block(tag: &str, body: &str) -> String {
    let close = format!("</{tag}>");
    let safe = body.replace(&close, &format!("< /{tag}>"));
    format!("<{tag}>\n{safe}\n</{tag}>\n")
}

fn script_quote_body(value: &Value) -> Option<String> {
    let quote = value.get("script")?;
    let name = quote.get("name")?.as_str()?.trim();
    if name.is_empty()
        || name.len() > 64
        || !name.ends_with(".lua")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return None;
    }
    let selection = clip_chars(quote.get("selection")?.as_str()?.trim(), 96_000);
    let source = clip_chars(quote.get("body")?.as_str()?.trim(), 96_000);
    if selection.is_empty() || source.is_empty() {
        return None;
    }
    let start = quote.get("startLine").and_then(Value::as_u64).unwrap_or(0);
    let end = quote.get("endLine").and_then(Value::as_u64).unwrap_or(start);
    let dirty = quote.get("dirty").and_then(Value::as_bool).unwrap_or(false);
    Some(json!({
        "name": name,
        "start": start,
        "end": end,
        "selection": selection,
        "body": source,
        "dirty": dirty,
    }).to_string())
}

fn quote_for_model(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return body.to_string();
    };
    let name = value["name"].as_str().unwrap_or("script.lua");
    let start = value["start"].as_u64().unwrap_or(0);
    let end = value["end"].as_u64().unwrap_or(start);
    let selection = value["selection"].as_str().unwrap_or("");
    let source = value["body"].as_str().unwrap_or("");
    let state = if value["dirty"].as_bool().unwrap_or(false) {
        "The editor has unsaved edits, so this can differ from the file on the vehicle."
    } else {
        "The editor matches the last loaded or saved copy."
    };
    format!(
        "Lua file {name}, lines {start}-{end}. {state} Do not call script_read for {name}; the selection and the full source are below.\nselection:\n{selection}\nsource:\n{source}"
    )
}

/// The Setup view chip sent with a message: the step, the field asked about, and the unwritten draft.
/// Only these keys are kept, and each is clipped, so a stored view stays well under 1 KB.
fn setup_view_body(value: &Value) -> Option<String> {
    let view = value.get("view")?;
    match view.get("view").and_then(Value::as_str) {
        Some("mission") => return mission_view_body(view),
        Some("lua") => return lua_view_body(view),
        _ => {}
    }
    let step = view.get("step")?.as_str()?.trim();
    if step.is_empty() || step.len() > 32 {
        return None;
    }
    let title = clip_chars(view["title"].as_str().unwrap_or(step).trim(), 64);
    let vehicle = clip_chars(view["vehicle"].as_str().unwrap_or("").trim(), 16);
    let focus = clip_chars(view["focus"].as_str().unwrap_or("").trim(), 32);
    let draft: Vec<Value> = view["draft"].as_array().map(|list| {
        list.iter().take(24).filter_map(|item| {
            let param = item.get("param")?.as_str()?.trim();
            if param.is_empty() || param.len() > 32 {
                return None;
            }
            Some(json!({ "param": param, "from": item.get("from").and_then(Value::as_f64), "to": item.get("to")?.as_f64()? }))
        }).collect()
    }).unwrap_or_default();
    let warnings: Vec<String> = view["warnings"].as_array().map(|list| {
        list.iter().take(8).filter_map(|item| item.as_str().map(|text| clip_chars(text.trim(), 64))).collect()
    }).unwrap_or_default();
    Some(json!({
        "view": "setup",
        "vehicle": vehicle,
        "step": step,
        "title": title,
        "focus": if focus.is_empty() { Value::Null } else { json!(focus) },
        "draft": draft,
        "warnings": warnings,
    }).to_string())
}

/// The Mission screen: the plan in numbers (no coordinates), the plane's navigation settings, mode and target.
fn mission_view_body(view: &Value) -> Option<String> {
    let detail = view.get("detail")?;
    let num = |key: &str| detail.get(key).and_then(Value::as_f64);
    let legs: Vec<f64> = detail["legs_m"].as_array().map(|list| list.iter().take(40).filter_map(Value::as_f64).collect()).unwrap_or_default();
    let finish = match detail["finish"].as_str() { Some("loiter") => "loiter", Some("none") => "none", _ => "rtl" };
    let nav = detail.get("nav").and_then(Value::as_object).map(|nav| {
        let keep: &[&str] = if view["vehicle"] == "rover" {
            &["WP_SPEED", "WP_RADIUS", "WP_PIVOT_ANGLE", "TURN_RADIUS", "ATC_TURN_MAX_G"]
        } else {
            &["NAVL1_PERIOD", "NAVL1_DAMPING", "WP_RADIUS", "AIRSPEED_CRUISE"]
        };
        Value::Object(keep.iter().map(|k| (k.to_string(), nav.get(*k).and_then(Value::as_f64).map_or(Value::Null, |v| json!(v)))).collect())
    });
    Some(json!({
        "view": "mission",
        "vehicle": clip_chars(view["vehicle"].as_str().unwrap_or("").trim(), 16),
        "step": "mission",
        "title": "Mission",
        "detail": {
            "points": num("points")?,
            "alt_m": num("alt_m"),
            "finish": finish,
            "legs_m": legs,
            "total_m": num("total_m"),
            "sharpest_turn_deg": num("sharpest_turn_deg"),
            "nav": nav,
            "mode": clip_chars(detail["mode"].as_str().unwrap_or("").trim(), 24),
            "current_wp": num("current_wp"),
        },
        "draft": [],
        "warnings": [],
    }).to_string())
}

/// The Lua screen: the file open in the editor and whether it has unsaved edits.
fn lua_view_body(view: &Value) -> Option<String> {
    let detail = view.get("detail")?;
    let file = clip_chars(detail["file"].as_str().unwrap_or("").trim(), 64);
    if file.contains('/') || file.contains('\\') || file.contains("..") {
        return None;
    }
    Some(json!({
        "view": "lua",
        "vehicle": clip_chars(view["vehicle"].as_str().unwrap_or("").trim(), 16),
        "step": "lua",
        "title": "Lua",
        "detail": { "file": file, "unsaved": detail["unsaved"].as_bool().unwrap_or(false) },
        "draft": [],
        "warnings": [],
    }).to_string())
}

fn mission_view_for_model(value: &Value) -> String {
    let d = &value["detail"];
    let points = d["points"].as_f64().unwrap_or(0.0) as u64;
    let mut out = format!("The user is on the Mission screen with a plan of {points} waypoint(s)");
    if let Some(alt) = d["alt_m"].as_f64() {
        out.push_str(&format!(" at {} m above home", short_num(alt)));
    }
    out.push_str(match d["finish"].as_str() {
        Some("loiter") if value["vehicle"] == "rover" => ", ending with a stop at the last point.",
        Some("loiter") => ", ending in a loiter at the last point.",
        Some("none") => ", ending at its last item.",
        _ => ", ending with RTL.",
    });
    let legs: Vec<String> = d["legs_m"].as_array().map(|l| l.iter().filter_map(Value::as_f64).map(short_num).collect()).unwrap_or_default();
    if !legs.is_empty() {
        out.push_str(&format!(" Legs from home, in metres: {}; total {} m.", legs.join(", "), d["total_m"].as_f64().map(short_num).unwrap_or_default()));
    }
    if let Some(turn) = d["sharpest_turn_deg"].as_f64() {
        out.push_str(&format!(" Sharpest turn {}°.", short_num(turn)));
    }
    if let Some(nav) = d["nav"].as_object() {
        let parts: Vec<String> = nav.iter().map(|(k, v)| format!("{k} {}", v.as_f64().map(short_num).unwrap_or_else(|| "not read".into()))).collect();
        out.push_str(&format!(" Navigation settings: {}.", parts.join(", ")));
    }
    if let Some(mode) = d["mode"].as_str().filter(|m| !m.is_empty()) {
        out.push_str(&format!(" Mode {mode}"));
        if let Some(wp) = d["current_wp"].as_f64() {
            out.push_str(&format!(", target waypoint {}", wp as u64));
        }
        out.push('.');
    }
    out.push_str(" The plan is drawn on screen; it is on the vehicle only after the user uploads it.");
    out
}

fn lua_view_for_model(value: &Value) -> String {
    let d = &value["detail"];
    let file = d["file"].as_str().unwrap_or("");
    if file.is_empty() {
        return "The user is on the Lua screen with no file open. Call script_list for the scripts on the vehicle.".into();
    }
    let unsaved = if d["unsaved"].as_bool().unwrap_or(false) {
        " It has unsaved edits in the editor, so the copy on the vehicle can differ."
    } else {
        ""
    };
    format!("The user is on the Lua screen with {file} open in the editor.{unsaved} Call script_read for its source unless a Lua selection is attached.")
}

fn short_num(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" { "0".into() } else { text.to_string() }
}

fn view_for_model(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    match value["view"].as_str() {
        Some("mission") => return mission_view_for_model(&value),
        Some("lua") => return lua_view_for_model(&value),
        _ => {}
    }
    let title = value["title"].as_str().unwrap_or("");
    let step = value["step"].as_str().unwrap_or("overview");
    let mut out = format!("The user is on Controller › Setup › {title}");
    if let Some(focus) = value["focus"].as_str() {
        out.push_str(&format!(", looking at {focus}"));
    }
    out.push('.');
    let draft: Vec<String> = value["draft"].as_array().map(|list| {
        list.iter().filter_map(|item| {
            let param = item["param"].as_str()?;
            let to = item["to"].as_f64()?;
            let from = item["from"].as_f64().map(short_num).unwrap_or_else(|| "not set".into());
            Some(format!("{param} {from} → {}", short_num(to)))
        }).collect()
    }).unwrap_or_default();
    if draft.is_empty() {
        out.push_str(" No unwritten changes.");
    } else {
        out.push_str(&format!(" Unwritten draft, not on the vehicle: {}.", draft.join("; ")));
    }
    let warnings: Vec<&str> = value["warnings"].as_array().map(|list| list.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if !warnings.is_empty() {
        out.push_str(&format!(" Warnings on screen: {}.", warnings.join(", ")));
    }
    out.push_str(&format!(" Call setup_status(section: \"{step}\") for the vehicle state."));
    out
}

fn for_context(role: &str, body: &str) -> String {
    let body = body.trim();
    if role == "quote" {
        return quote_for_model(body);
    }
    if role == "view" {
        return view_for_model(body);
    }
    if role == "doc" {
        return format!("A document link was saved for this account: {body}");
    }
    if role == "attach" {
        return format!("The user attached local log {body} to this message.");
    }
    if role == "image" {
        return format!("The user attached an image, {body}. The picture goes only with the request of the turn it was sent in.");
    }
    if role != "tool" {
        return body.to_string();
    }
    let Ok(mut value) = serde_json::from_str::<Value>(body) else {
        return body.to_string();
    };
    drop_long_notes(&mut value);
    drop_skill_texts(&mut value);
    // A result is replayed as the text the model read, after the call line.
    if let (Some(name), Some(text)) = (value.get("name").and_then(Value::as_str), value.get("output").and_then(Value::as_str)) {
        let input = value.get("input").map(Value::to_string).unwrap_or_default();
        return format!("{name} {input}\n{text}");
    }
    if let Some(output) = value.get_mut("output") {
        scrub_chart(output);
    }
    match (value.get("name").and_then(Value::as_str), value.get("output")) {
        (Some(name), Some(output)) => {
            let input = value.get("input").map(Value::to_string).unwrap_or_default();
            format!("{name} {input}\n{}", crate::outline::outline(output, &mut Default::default()))
        }
        _ => value.to_string(),
    }
}

/// A loaded skill's text is in the system prompt of every later turn, so the history keeps only its first line.
fn drop_skill_texts(value: &mut Value) {
    if value.get("name").and_then(Value::as_str) == Some("skill_load") {
        if let Some(text) = value.get("output").and_then(Value::as_str).map(str::to_string) {
            // Each `<skill …>` section keeps only its opening tag: the text is in the system prompt now. A line
            // outside the sections (an unknown name) stays.
            let mut short = Vec::new();
            let mut inside = false;
            for line in text.lines() {
                if line.starts_with("<skill name=") {
                    if line.ends_with("</skill>") {
                        short.push(line.to_string());
                    } else {
                        let open = line.replace("state=\"loaded\"", "state=\"loaded, text in the instructions\"");
                        short.push(format!("{open}</skill>"));
                        inside = true;
                    }
                } else if line == "</skill>" {
                    inside = false;
                } else if !inside && !line.trim().is_empty() {
                    short.push(line.to_string());
                }
            }
            value["output"] = Value::String(short.join("\n"));
        }
    }
}

fn drop_long_notes(value: &mut Value) {
    let Some(obj) = value.as_object_mut() else {
        if let Some(list) = value.as_array_mut() {
            for child in list {
                drop_long_notes(child);
            }
        }
        return;
    };
    if obj.get("note").and_then(|item| item.as_str()).is_some_and(|text| text.chars().count() > 400) {
        obj.remove("note");
    }
    for child in obj.values_mut() {
        drop_long_notes(child);
    }
}

fn render_lines(lines: &[(String, String)]) -> String {
    let mut out = String::new();
    for (role, body) in lines {
        out.push_str(role);
        out.push_str(": ");
        out.push_str(body);
        out.push('\n');
    }
    out
}

fn render_context(plan: &ContextPlan) -> String {
    let mut out = String::new();
    if let Some(opening) = &plan.opening {
        let body = if plan.later_turns == 0 {
            format!("user: {opening}")
        } else {
            format!(
                "The first message, unchanged. {} user turns follow it. Act on the latest user message in recent_turns.\nuser: {opening}",
                plan.later_turns
            )
        };
        out.push_str(&xml_block("opening_request", &body));
    }
    if let Some(summary) = &plan.summary {
        out.push_str(&xml_block("folded_turns", summary));
    }
    if !plan.recent.is_empty() {
        out.push_str(&xml_block("recent_turns", &render_lines(&plan.recent)));
    }
    out
}
