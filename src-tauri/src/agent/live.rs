// Live turn: generation, stop, and the status the UI polls.


thread_local! {
    static THIS_TURN: Cell<u64> = const { Cell::new(0) };
}

static TURN_SEQ: AtomicU64 = AtomicU64::new(1);
static HOLD_SEQ: AtomicU64 = AtomicU64::new(0);

fn note_hold() {
    HOLD_SEQ.fetch_add(1, Ordering::Relaxed);
}
struct LiveTurn {
    gen: u64,
    /// The user stopped this turn; it ends at its next check.
    halted: bool,
    chat: String,
    tool: String,
    input: String,
    thought: String,
    /// Reasoning of the provider step that is still streaming. Sealed into `thought` when the next step starts.
    step: String,
    reply: String,
    note: String,
    docs: Vec<Value>,
    /// Unix ms when the turn began, and when the current tool or thinking step began.
    started_ms: i64,
    step_ms: i64,
    cost: f64,
    tokens: u64,
    step_cost: f64,
}

/// The turns now running, one per chat at most: chats run their turns side by side.
static LIVE: Mutex<Vec<LiveTurn>> = Mutex::new(Vec::new());

fn adopt_live(gen: u64) {
    THIS_TURN.with(|cell| cell.set(gen));
}

fn begin_live(chat: &str) -> u64 {
    let gen = TURN_SEQ.fetch_add(1, Ordering::Relaxed);
    adopt_live(gen);
    if let Ok(mut guard) = LIVE.lock() {
        guard.retain(|live| live.chat != chat);
        guard.push(LiveTurn {
            gen,
            halted: false,
            chat: chat.to_string(),
            tool: String::new(),
            input: String::new(),
            thought: String::new(),
            step: String::new(),
            reply: String::new(),
            note: String::new(),
            docs: Vec::new(),
            started_ms: now_ms(),
            step_ms: now_ms(),
            cost: 0.0,
            tokens: 0,
            step_cost: 0.0,
        });
    }
    gen
}

fn end_live(gen: u64) {
    THIS_TURN.with(|cell| {
        if cell.get() == gen {
            cell.set(0);
        }
    });
    if let Ok(mut guard) = LIVE.lock() {
        guard.retain(|live| live.gen != gen);
    }
}

/// Stops the turn of `chat`, or every running turn when `chat` is empty. The app always names the chat.
fn halt_turn(chat: &str) {
    // Leave the live row up until the turn thread notices and calls end_live.
    // Clearing it here let a new message start a second turn while this one was still blocked.
    if let Ok(mut guard) = LIVE.lock() {
        for live in guard.iter_mut().filter(|live| chat.is_empty() || live.chat == chat) {
            live.halted = true;
        }
    }
}

/// Whether the turn `gen` was stopped; read off the turn's thread. 0 is a caller that names no turn: any stopped turn counts.
pub(crate) fn turn_stop_requested(gen: u64) -> bool {
    if gen != 0 {
        return gen_halted(gen);
    }
    LIVE.lock().map(|guard| guard.iter().any(|live| live.halted)).unwrap_or(false)
}

fn turn_gen() -> u64 {
    THIS_TURN.with(|cell| cell.get())
}

fn turn_halted() -> bool {
    gen_halted(turn_gen())
}

fn gen_halted(gen: u64) -> bool {
    gen != 0 && LIVE.lock().map(|guard| guard.iter().any(|live| live.gen == gen && live.halted)).unwrap_or(false)
}

fn turn_is_live(chat: &str) -> bool {
    LIVE.lock().map(|guard| guard.iter().any(|live| live.chat == chat)).unwrap_or(false)
}

fn live_mut(f: impl FnOnce(&mut LiveTurn)) {
    let gen = THIS_TURN.with(|cell| cell.get());
    if gen == 0 {
        return;
    }
    if let Ok(mut guard) = LIVE.lock() {
        if let Some(live) = guard.iter_mut().find(|live| live.gen == gen) {
            f(live);
        }
    }
}

fn live_thinking() {
    live_mut(|live| {
        seal_step(live);
        if !live.tool.is_empty() {
            live.step_ms = now_ms();
        }
        live.tool.clear();
        live.input.clear();
        live.reply.clear();
    });
}

fn live_reply(text: &str) {
    if text.is_empty() {
        return;
    }
    let text: String = text.chars().take(16_000).collect();
    live_mut(|live| live.reply = text);
}

fn live_clear_reply() {
    live_mut(|live| live.reply.clear());
}

fn live_thought(text: &str) {
    if text.is_empty() {
        return;
    }
    let count = text.chars().count();
    let text: String = if count <= 4_000 { text.to_string() } else { text.chars().skip(count - 4_000).collect() };
    live_mut(|live| live.step = text);
}

fn seal_step(live: &mut LiveTurn) {
    if live.step.is_empty() {
        return;
    }
    if !live.thought.is_empty() {
        live.thought.push_str("\n\n");
    }
    live.thought.push_str(&live.step);
    live.step.clear();
    let cap = 12_000usize;
    let count = live.thought.chars().count();
    if count > cap {
        live.thought = live.thought.chars().skip(count - cap).collect();
    }
}

fn thought_text(live: &LiveTurn) -> String {
    if live.step.is_empty() {
        live.thought.clone()
    } else if live.thought.is_empty() {
        live.step.clone()
    } else {
        format!("{}\n\n{}", live.thought, live.step)
    }
}

fn live_note(text: &str) {
    live_mut(|live| live.note = text.to_string());
}

pub(crate) fn live_add_usage(usd: f64, tokens: u64) {
    live_mut(|live| {
        live.cost = (live.cost + usd).max(0.0);
        live.tokens = live.tokens.saturating_add(tokens);
        live.step_cost = usd.max(0.0);
    });
}

fn live_tool(name: &str, args: &Value) {
    let name = name.to_string();
    let input = live_args(args);
    live_mut(|live| {
        if live.tool != name || live.input != input {
            live.step_ms = now_ms();
        }
        live.tool = name;
        live.input = input;
    });
}

fn live_args(args: &Value) -> String {
    let Some(obj) = args.as_object() else { return String::new() };
    let mut keep = serde_json::Map::new();
    for key in ["file", "message", "messages", "names", "name", "glob", "query", "field", "op", "log_id", "prefix", "action"] {
        if let Some(value) = obj.get(key) {
            keep.insert(key.to_string(), value.clone());
        }
    }
    if let Some(jobs) = obj.get("jobs").and_then(Value::as_array) {
        let brief: Vec<Value> = jobs.iter().take(6).map(|job| json!({
            "field": job.get("field").cloned().unwrap_or(Value::Null),
            "op": job.get("op").cloned().unwrap_or(Value::Null),
        })).collect();
        keep.insert("jobs".to_string(), json!(brief));
    }
    if keep.is_empty() {
        return brief_args(args);
    }
    serde_json::to_string(&Value::Object(keep)).unwrap_or_default()
}

fn brief_args(args: &Value) -> String {
    let Some(obj) = args.as_object() else { return String::new() };
    if obj.is_empty() {
        return String::new();
    }
    if obj.len() == 1 {
        if let Some((_, value)) = obj.iter().next() {
            return brief_value(value);
        }
    }
    args.to_string().chars().take(80).collect()
}

fn brief_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.chars().take(80).collect(),
        Value::Array(items) => items.iter().filter_map(|item| item.as_str()).take(4).collect::<Vec<_>>().join(", "),
        other => other.to_string().chars().take(80).collect(),
    }
}

fn live_document(doc: &Value) {
    let url = doc["url"].as_str().unwrap_or("").trim().to_string();
    if url.is_empty() {
        return;
    }
    let id = doc["id"].as_str().unwrap_or("").trim().to_string();
    let title = doc["title"].as_str().unwrap_or("Document").trim().to_string();
    let format = doc["format"].as_str().unwrap_or("").trim().to_string();
    let mut entry = json!({ "title": title, "format": format, "url": url });
    if !id.is_empty() {
        entry["id"] = json!(id);
    }
    let mut chat = String::new();
    let mut fresh = false;
    live_mut(|live| {
        chat = live.chat.clone();
        if live.docs.iter().any(|item| item["url"].as_str() == Some(url.as_str())) {
            return;
        }
        live.docs.push(entry.clone());
        fresh = true;
    });
    if !fresh || chat.is_empty() {
        return;
    }
    if let Ok(c) = conn() {
        note_doc(&c, &chat, &entry);
    }
}

/// The chats whose turn is running now, for the chat list.
fn live_chats() -> Value {
    let chats: Vec<String> = LIVE.lock().map(|guard| guard.iter().map(|live| live.chat.clone()).collect()).unwrap_or_default();
    json!({ "chats": chats })
}

fn live_status(chat: &str) -> Value {
    let guard = LIVE.lock().ok();
    let Some(live) = guard.as_ref().and_then(|guard| guard.iter().find(|live| live.chat == chat)) else {
        return json!({ "active": false });
    };
    json!({ "active": true, "tool": live.tool, "input": live.input, "thought": thought_text(live), "reply": live.reply, "note": live.note, "docs": live.docs, "holds": HOLD_SEQ.load(Ordering::Relaxed), "started_ms": live.started_ms, "step_ms": live.step_ms, "now_ms": now_ms(), "cost": live.cost, "tokens": live.tokens, "step_cost": live.step_cost })
}
