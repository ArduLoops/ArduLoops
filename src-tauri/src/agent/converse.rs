// The model loop and provider requests.

const TOOL_BUDGET: u32 = 100;

/// One run's reply, and what it spent. The spend counts on every exit, a card hold or a stop included.
struct RunOutcome {
    reply: Result<String, String>,
    cost: f64,
    tokens: u64,
    usage: TurnUsage,
}

fn converse(
    provider: &str,
    model: &str,
    key: &str,
    reasoning: &str,
    system: &str,
    lang: &str,
    prompt: &str,
    images: Vec<genai::chat::Binary>,
    sample: &Sample,
    c: &Connection,
    tx: &Sender<Cmd>,
    chat: &str,
    log_id: &str,
    skills: Vec<String>,
) -> RunOutcome {
    let mut cost = 0.0f64;
    let mut tokens = 0u64;
    usage_reset();
    let reply = converse_steps(provider, model, key, reasoning, system, lang, prompt, images, sample, c, tx, chat, log_id, skills, &mut cost, &mut tokens);
    RunOutcome { reply, cost, tokens, usage: usage_take() }
}

fn converse_steps(
    provider: &str,
    model: &str,
    key: &str,
    reasoning: &str,
    system: &str,
    lang: &str,
    prompt: &str,
    images: Vec<genai::chat::Binary>,
    sample: &Sample,
    c: &Connection,
    tx: &Sender<Cmd>,
    chat: &str,
    log_id: &str,
    mut skills: Vec<String>,
    total_cost: &mut f64,
    total_tokens: &mut u64,
) -> Result<String, String> {
    let mut messages = vec![user_message(prompt, images)];
    let mut steer_after = latest_message_id(c, chat);
    let mut turn_id: Option<String> = None;
    let mut seen: HashMap<String, Value> = HashMap::new();
    let mut repeat_streak = 0u32;
    let mut used = 0u32;
    let mut charts = ChartBook::default();
    let mut live_on = false;
    // The instructions carry an attached log's results with their notes.
    let mut said = crate::outline::Said::in_text(system);
    let hosted = key.is_empty();
    for _ in 0..TOOL_BUDGET {
        if turn_halted() {
            return Err("stopped".into());
        }
        if used >= TOOL_BUDGET {
            return Err("paused_limit".into());
        }
        if let Some(note) = drain_steers(c, chat, &mut steer_after) {
            append_steer(&mut messages, &note);
        }
        live_thinking();
        let quota = if turn_id.is_some() { "continue" } else { "turn" };
        let tools = turn_tools(&skills);
        let mut turn = if hosted {
            match hosted_turn(provider, model, reasoning, system, lang, &messages, &tools, quota, chat, &mut turn_id) {
                Ok(turn) => turn,
                Err(err) if is_step_limit(&err) => return Err("paused_limit".into()),
                Err(err) => return Err(err),
            }
        } else {
            provider_turn(provider, model, key, reasoning, system, &messages, &tools)?
        };
        apply_leaked_tools(&mut turn);
        *total_cost += turn.cost;
        *total_tokens += turn.tokens;
        // Words sent with tool calls are not the reply: they say what the step is for, and stay in its list of steps.
        let ends = turn.calls.is_empty() || only_closing(turn.calls.iter().map(|call| (call.fn_name.as_str(), &call.fn_arguments)));
        let spoken = if ends { "" } else { turn.text.as_str() };
        let step_row = save_thought(c, chat, &turn.thought, spoken);
        if turn.calls.is_empty() {
            if turn.text.trim().is_empty() {
                return Err("empty provider response".into());
            }
            return Ok(turn.text);
        }
        messages.push(turn.assistant.unwrap_or_else(|| assistant_from_calls(turn.calls.clone())));
        let planned: Vec<(String, Value)> = turn.calls.iter().map(|call| {
            (call.fn_name.clone(), call.fn_arguments.clone())
        }).collect();
        let began = now();
        let cost_per_call = if !planned.is_empty() { turn.cost / planned.len() as f64 } else { 0.0 };
        // The skill layer answers `skill_load` and calls to tools of skills not loaded yet; the rest run as usual.
        let answered: Vec<Option<Value>> = planned.iter().map(|(name, args)| {
            let value = skill_call(name, args, &mut skills, c, chat)?;
            record_tool(c, chat, name, args, &value, cost_per_call);
            Some(value)
        }).collect();
        let rest: Vec<(String, Value)> = planned.iter().zip(&answered).filter(|(_, a)| a.is_none()).map(|(p, _)| p.clone()).collect();
        let added = fresh_calls(&rest, &seen) + (planned.len() - rest.len()) as u32;
        let mut batch = if rest.is_empty() {
            ToolBatch { results: Vec::new(), all_repeat: false, waiting: false }
        } else {
            // The tools read the link as it is now, not as it was when the question was sent.
            let now = crate::http::live_sample();
            run_batch(&rest, &mut seen, now.as_ref().unwrap_or(sample), c, tx, chat, log_id, &mut charts, &mut live_on, cost_per_call)
        };
        if rest.len() < planned.len() {
            let mut ran = std::mem::take(&mut batch.results).into_iter();
            batch.results = answered.into_iter().map(|a| a.unwrap_or_else(|| ran.next().unwrap_or(Value::Null))).collect();
            batch.all_repeat = false;
        }
        used += added;
        let responses: Vec<genai::chat::ToolResponse> = turn.calls.iter().zip(batch.results.iter()).map(|(call, result)| {
            let text = if call.fn_name == "work_plan" { work_plan_brief(result, call.fn_arguments["with_reply"] == json!(true)).to_string() } else { tool_text(result, &mut said) };
            genai::chat::ToolResponse::from_tool_call(call, &text)
        }).collect();
        messages.push(genai::chat::ChatMessage::tool(responses));
        if batch.all_repeat {
            repeat_streak += 1;
            if repeat_streak >= 2 {
                // The same calls twice in a row: one more step without tools, so the reply comes from what they returned.
                messages.push(genai::chat::ChatMessage::user(answer_now(system)));
                let none = json!([]);
                let last = if hosted {
                    hosted_turn(provider, model, reasoning, system, lang, &messages, &none, "continue", chat, &mut turn_id)
                } else {
                    provider_turn(provider, model, key, reasoning, system, &messages, &none)
                };
                if let Ok(last) = last {
                    *total_cost += last.cost;
                    *total_tokens += last.tokens;
                    if !last.text.trim().is_empty() {
                        return Ok(last.text);
                    }
                }
                return Ok(polling_stopped(system));
            }
        } else {
            repeat_streak = 0;
        }
        if batch.waiting {
            // The words above a card are shown as the reply.
            if let Some(id) = step_row {
                unsay(c, id, &turn.thought);
            }
            save_assistant(c, chat, &turn.text);
            stamp_cards(c, chat, "pending", began);
            return Err("awaiting_confirmation".into());
        }
        // Buttons sent with the reply end the turn: another model step would only repeat that reply.
        if ends_with_buttons(&turn.text, &planned) {
            return Ok(turn.text);
        }
    }
    Err("paused_limit".into())
}

/// Calls that only close a reply: its buttons, or the last update of the plan. A plan update also opens work, so it
/// closes a reply only next to buttons or when it says so itself.
fn only_closing<'a>(calls: impl Iterator<Item = (&'a str, &'a Value)>) -> bool {
    let mut closes = false;
    for (name, args) in calls {
        match name {
            "suggest_next" => closes = true,
            "work_plan" => closes |= args["with_reply"] == json!(true),
            _ => return false,
        }
    }
    closes
}

/// A response that carries the reply text and only the calls that close it.
pub(crate) fn ends_with_buttons(text: &str, calls: &[(String, Value)]) -> bool {
    !text.trim().is_empty() && only_closing(calls.iter().map(|(name, args)| (name.as_str(), args)))
}

/// The server stops one request at its tool count or its cost limit. Continue opens a new request.
pub(crate) fn is_step_limit(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("too many tools") || lower.contains("cost limit")
}

/// What the model reads of a result. `said` holds the note lines this turn already has: a line is written once.
fn tool_text(result: &Value, said: &mut crate::outline::Said) -> String {
    if let Some(text) = result.as_str() {
        return crate::outline::text(text, said);
    }
    if result.get("chart").is_some() {
        let mut brief = result.clone();
        scrub_chart(&mut brief);
        return crate::outline::outline(&brief, said);
    }
    crate::outline::outline(result, said)
}

fn scrub_chart(value: &mut Value) {
    if let Some(axes) = value.get_mut("chart").and_then(|chart| chart.get_mut("axes")).and_then(|axes| axes.as_array_mut()) {
        for axis in axes {
            let Some(lines) = axis.get_mut("lines").and_then(|lines| lines.as_array_mut()) else { continue };
            for line in lines {
                let Some(obj) = line.as_object_mut() else { continue };
                let (x_n, x_min, x_max) = series_span(obj.get("x"));
                let (y_n, y_min, y_max) = series_span(obj.get("y"));
                obj.remove("x");
                obj.remove("y");
                obj.insert("points".into(), json!(if x_n > 0 { x_n } else { y_n }));
                obj.insert("x_min".into(), json_num(x_min));
                obj.insert("x_max".into(), json_num(x_max));
                obj.insert("y_min".into(), json_num(y_min));
                obj.insert("y_max".into(), json_num(y_max));
            }
        }
    }
    let Some(heat) = value.get_mut("chart").and_then(|chart| chart.get_mut("heatmap")).and_then(|heat| heat.as_object_mut()) else { return };
    let (x_n, x_min, x_max) = series_span(heat.get("x"));
    let (y_n, y_min, y_max) = series_span(heat.get("y"));
    let (z_n, z_min, z_max) = matrix_span(heat.get("z"));
    heat.remove("x");
    heat.remove("y");
    heat.remove("z");
    heat.insert("times".into(), json!(x_n));
    heat.insert("bins".into(), json!(y_n));
    heat.insert("cells".into(), json!(z_n));
    heat.insert("x_min".into(), json_num(x_min));
    heat.insert("x_max".into(), json_num(x_max));
    heat.insert("y_min".into(), json_num(y_min));
    heat.insert("y_max".into(), json_num(y_max));
    heat.insert("db_min".into(), json_num(z_min));
    heat.insert("db_max".into(), json_num(z_max));
}

fn series_span(values: Option<&Value>) -> (usize, Option<f64>, Option<f64>) {
    let Some(rows) = values.and_then(|value| value.as_array()) else { return (0, None, None) };
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut count = 0usize;
    for row in rows {
        let Some(number) = row.as_f64().filter(|number| number.is_finite()) else { continue };
        count += 1;
        min = min.min(number);
        max = max.max(number);
    }
    if count == 0 { (0, None, None) } else { (count, Some(min), Some(max)) }
}

fn matrix_span(values: Option<&Value>) -> (usize, Option<f64>, Option<f64>) {
    let Some(rows) = values.and_then(|value| value.as_array()) else { return (0, None, None) };
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut count = 0usize;
    for row in rows {
        let Some(cols) = row.as_array() else { continue };
        for cell in cols {
            let Some(number) = cell.as_f64().filter(|number| number.is_finite()) else { continue };
            count += 1;
            min = min.min(number);
            max = max.max(number);
        }
    }
    if count == 0 { (0, None, None) } else { (count, Some(min), Some(max)) }
}

fn json_num(value: Option<f64>) -> Value {
    value.map(|number| json!(number)).unwrap_or(Value::Null)
}

fn reply_language(lang: &str) -> &'static str {
    match lang {
        "uk" => "Ukrainian",
        _ => "English",
    }
}

/// `earlier` is a log attached to a previous message of this chat, not to this one.
fn attached_log_note(log_id: &str, earlier: bool) -> String {
    if log_id.is_empty() {
        String::new()
    } else if earlier {
        format!("The user attached a local log earlier in this chat. file is {log_id}. That id is the file argument for the local log tools. A later request may not name it again.")
    } else {
        format!("The user attached a local log for this turn. file is {log_id}. That id is the file argument for the local log tools. The request text may not repeat it.")
    }
}

/// The board uid a stored log id carries in its directory. `imported` has none.
fn log_board(log_id: &str) -> Option<String> {
    let (dir, _) = log_id.rsplit_once(['/', '\\'])?;
    let dir = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    let key = board_key(dir);
    (!key.is_empty() && dir != "imported").then_some(key)
}

fn board_key(uid: &str) -> String {
    uid.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase()
}

/// Whether the attached log and the vehicle the parameter tools read are the same board.
/// `vehicle` is the linked board, or the board of the saved parameter set.
fn attached_log_board_note(log_id: &str, vehicle: Option<(&str, &str)>) -> String {
    let Some((what, uid)) = vehicle else { return String::new() };
    let uid = board_key(uid);
    let tools = format!("get_param, list_params, and vehicle_state read {what}");
    match log_board(log_id) {
        Some(log) if !uid.is_empty() && log == uid => format!("This log carries board uid {log}, the same board as {what}."),
        Some(log) if !uid.is_empty() => format!(
            "This log carries board uid {log}. The board uid of {what} is {uid}, a different board. {tools}, not the board that recorded this log. The parameters of this flight are log_params of this file."
        ),
        Some(log) => format!(
            "This log carries board uid {log}. The board uid of {what} is unknown, so whether they are the same board is unknown. {tools}. The parameters of this flight are log_params of this file."
        ),
        None => format!(
            "This log carries no board uid, so whether {what} recorded it is unknown. {tools}. The parameters of this flight are log_params of this file."
        ),
    }
}

/// "Quad 5\" (MatekH743-bdshot, copter, uid 0031…)": how the prompt names a saved board.
fn board_label(key: &str) -> String {
    match crate::db::board_brief(key) {
        Some((title, board_name, vehicle)) => {
            let parts: Vec<&str> = [board_name.as_str(), vehicle.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
            let name = if title.is_empty() { "a board with no name".to_string() } else { format!("\"{title}\"") };
            format!("{name} ({}uid {key})", parts.iter().map(|p| format!("{p}, ")).collect::<String>())
        }
        None => format!("uid {key}"),
    }
}

/// The vehicle line with no vehicle on the link: the saved board open on screen, or none.
fn open_board_text() -> String {
    let common = "A tool whose description requires `vehicle` with no vehicle on the link refuses a call without it. A change needs a link.";
    let Some(key) = open_board() else {
        return format!(
            "No vehicle is linked, and no saved board is open on screen, so a tool that reads the vehicle reads nothing. {common} A question that does not say the vehicle type is answered when the answer is the same for every type, or differs between them in a line that the reply names: a relay, a battery monitor, a filter, a calibration, a check on the bench. A call for such an answer may name any of the types. The type is a question to the user when it decides the whole answer, such as the firmware to flash."
        );
    };
    let label = board_label(&key);
    match open_board_params() {
        Some(cache) => {
            let from = match cache.source.as_str() {
                "cloud" => "from the account's copy".to_string(),
                src if src.starts_with("log:") => format!("from the flight log {}", &src[4..]),
                _ => "from a link".to_string(),
            };
            format!(
                "No vehicle is linked. The board open on screen is {label}, and this chat is about it. `get_param` and `list_params` read its saved parameter set ({} parameters, saved {from} at unix {}): the values as they were then, not the board's values now. `board_summary` gives its note and profile. {common}",
                cache.params.len(),
                cache.saved_at
            )
        }
        None => format!(
            "No vehicle is linked. The board open on screen is {label}, and this chat is about it. No parameter set is saved for it, so the parameter tools read nothing. `board_summary` gives its note and profile. {common}"
        ),
    }
}

fn conversation_prompt(history: &str, log_id: &str, earlier: bool) -> String {
    let note = attached_log_note(log_id, earlier);
    if note.is_empty() {
        return format!("Conversation:\n{history}");
    }
    format!("Conversation:\n{history}\n{}", xml_block("attached_log", &note))
}

fn system_prompt(lang: &str, sample: &Sample, bench: bool, log_id: &str, earlier: bool, skills: &[String], detailed: bool) -> String {
    let language = reply_language(lang);
    let mut log = attached_log_note(log_id, earlier);
    if !log_id.is_empty() {
        let open = if sample.ok { None } else { open_board() };
        let board = if sample.ok {
            Some(("the linked vehicle", sample.boot_uid.as_str()))
        } else {
            open.as_deref().map(|key| ("the board open on screen", key))
        };
        let note = attached_log_board_note(log_id, board);
        if !note.is_empty() {
            log = format!("{log} {note}");
        }
        if let Some(results) = crate::dflog::findings_context(log_id) {
            log = format!("{log}\n\n{}", xml_block("log_tool_results", &results));
        }
    }
    let vehicle = if !sample.ok {
        open_board_text()
    } else {
        let frame = if sample.frame.is_empty() { "unknown" } else { sample.frame.as_str() };
        let mode = if sample.mode.is_empty() { "unknown" } else { sample.mode.as_str() };
        let armed = if sample.armed { "armed" } else { "disarmed" };
        let other = open_board().filter(|key| *key != board_key(&sample.boot_uid)).map(|key| {
            format!(" The board open on screen is {}, a saved board, not the linked vehicle; the tools read the linked vehicle.", board_label(&key))
        });
        format!("Vehicle: {frame}, mode {mode}, {armed}.{}", other.unwrap_or_default())
    };
    let loaded = skill_texts(skills);
    let loaded = if loaded.is_empty() { String::new() } else { format!("\n\n{loaded}") };
    format!(
        "{SKILL_ROOT}{loaded}\n\nRespond only in {language}. Keep parameter names and MAVLink terms in their original spelling.\n\nLines marked steer are notes the user wrote while this turn is still running, including while a confirmation card is open. Use them on the next step. They do not replace the tool result.\n\n{vehicle} {log}\n\n{}\n\n{}",
        safe_mode_clause(bench),
        user_preferences(detailed)
    )
}

/// The choices the user made in Options, as the `<user_preferences>` block: each one its own element.
/// `reply_format` is short (the default) or detailed.
fn user_preferences(detailed: bool) -> String {
    // Other parts of the instructions ask for explanations, every cause, caveats, and checks; how much of that is in the
    // reply text, and how much is left to buttons, is this choice.
    let scope = "Other parts of these instructions ask a reply to explain, to name the causes and how to tell them apart, to say what a measurement cannot support, or to give a check or a next step. Each of those says what a full reply can hold; this choice says how much of it goes into the reply text. Asking for data the answer depends on is not one of those: a reply that needs it asks for it in either format.";
    let text = if detailed {
        format!("{scope} The user chose detailed replies in Options. The reply holds it all: the answer and what it rests on, the explanation and the reasoning, the causes and how to tell them apart, and the other ways with when each fits. It has no set length. `suggest_next` buttons offer what the user can do next.")
    } else {
        format!("{scope} The user chose short replies in Options, so the reply is short and to the point: the answer and what it rests on, usually within about 1500 characters, or about that much for each part of a question in several parts; a report takes a short paragraph or list per conclusion. A question asked for a short answer, or one a sentence or two settle, gets that and not 1500 characters. Where several causes or ways fit, the reply gives them briefly, the most likely or the recommended one first. The explanation, the reasoning, how to tell the causes apart, the other ways in detail, background the question did not ask for, and deeper checks are `suggest_next` buttons the user can choose.")
    };
    xml_block("user_preferences", &xml_block("reply_format", &text))
}

fn safe_mode_clause(on: bool) -> &'static str {
    if on {
        "Safe mode is on for this turn. The vehicle is a simulator (SITL) or the test bench checklist is confirmed. Every change to the connected vehicle runs at once, without an approval card, and is shown in the chat as an applied card. An applied change is not a flight validation. Say when the vehicle is armed. Do not refuse an action only because it is armed."
    } else {
        "Safe mode is off. Every change to the connected vehicle waits for the user's card, and the turn stops until the user decides. A read runs at once."
    }
}


struct ProviderTurn {
    text: String,
    thought: String,
    calls: Vec<genai::chat::ToolCall>,
    assistant: Option<genai::chat::ChatMessage>,
    cost: f64,
    tokens: u64,
}

fn provider_model(provider: &str, model: &str) -> Result<genai::ModelIden, String> {
    let kind = match provider {
        "gemini" => genai::adapter::AdapterKind::Gemini,
        "openai" => genai::adapter::AdapterKind::OpenAI,
        "xai" => genai::adapter::AdapterKind::Xai,
        "anthropic" => genai::adapter::AdapterKind::Anthropic,
        _ => return Err("Unknown provider".into()),
    };
    Ok(genai::ModelIden::new(kind, model))
}

fn chat_tools(schema: &Value) -> Vec<genai::chat::Tool> {
    let Some(items) = schema.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(|item| {
        let name = item["name"].as_str()?;
        let mut tool = genai::chat::Tool::new(name);
        if let Some(description) = item["description"].as_str() {
            tool = tool.with_description(description);
        }
        if !item["parameters"].is_null() {
            tool = tool.with_schema(item["parameters"].clone());
        }
        Some(tool)
    }).collect()
}

fn reasoning_effort(provider: &str, model: &str, reasoning: &str) -> Option<genai::chat::ReasoningEffort> {
    if (provider == "openai" || provider == "xai") && (model == "gpt-6-sol" || model == "gpt-6-luna") {
        return Some(genai::chat::ReasoningEffort::None);
    }
    // gpt-6.1-sol rejects none with a 400. OpenAI names low as its replacement.
    if provider == "openai" && model == "gpt-6.1-sol" {
        return Some(genai::chat::ReasoningEffort::Low);
    }
    if provider == "gemini" {
        return match reasoning {
            "low" => Some(genai::chat::ReasoningEffort::Low),
            "medium" => Some(genai::chat::ReasoningEffort::Medium),
            "high" => Some(genai::chat::ReasoningEffort::High),
            _ => None,
        };
    }
    None
}

fn turn_options(provider: &str, model: &str, reasoning: &str) -> genai::chat::ChatOptions {
    let mut options = genai::chat::ChatOptions::default()
        .with_capture_content(true)
        .with_capture_tool_calls(true)
        .with_capture_reasoning_content(true)
        .with_capture_usage(true);
    if let Some(effort) = reasoning_effort(provider, model, reasoning) {
        options = options.with_reasoning_effort(effort);
    }
    options
}

fn install_tls() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn mozilla_tls() -> rustls::ClientConfig {
    install_tls();
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn provider_client(key: &str, timeout_s: u64) -> genai::Client {
    install_tls();
    let key = key.to_string();
    let mut builder = genai::Client::builder();
    // Desktop keeps the OS trust store (corporate proxies). Phone builds have no
    // platform verifier unless Kotlin/Swift wires it up, so they use Mozilla roots.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(mozilla_tls())
            .timeout(std::time::Duration::from_secs(timeout_s))
            .build()
            .expect("model client");
        builder = builder.with_reqwest(http);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.with_web_config(
            genai::WebConfig::default().with_timeout(std::time::Duration::from_secs(timeout_s)),
        );
    }
    builder
        .with_auth_resolver_fn(move |_model: genai::ModelIden| -> genai::resolver::Result<Option<genai::resolver::AuthData>> {
            Ok(Some(genai::resolver::AuthData::from_single(key.clone())))
        })
        .build()
}

fn block_on<T>(fut: impl std::future::Future<Output = T>) -> T {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    let runtime = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("arduloops-genai")
            .build()
            .expect("genai runtime")
    });
    runtime.block_on(fut)
}

fn shown_reply(text: &str) -> String {
    let shown = strip_proposal_tag(text);
    let shown = hide_leaked_tools(&shown);
    if let Some(start) = shown.rfind("[[propose") {
        if !shown[start..].contains("]]") {
            return shown[..start].trim().to_string();
        }
    }
    shown
}

fn close_at(text: &str, open: char, close: char) -> Option<usize> {
    if !text.starts_with(open) {
        return None;
    }
    let mut depth = 0;
    for (i, ch) in text.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn quote_bare_keys(item: &str) -> String {
    let chars: Vec<char> = item.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '{' || ch == ',' {
            out.push(ch);
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                out.push(chars[i]);
                i += 1;
            }
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if !name.is_empty() && j < chars.len() && chars[j] == ':' {
                out.push('"');
                out.push_str(&name);
                out.push('"');
                continue;
            }
            out.push_str(&name);
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn parse_leaked_args(raw: &str) -> Value {
    let text = raw.trim();
    if text.is_empty() {
        return json!({});
    }
    let colon = text.replace('=', ":");
    let variants = [text.to_string(), format!("{{{text}}}"), format!("{{{colon}}}")];
    for item in &variants {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(item) {
            return Value::Object(map);
        }
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&quote_bare_keys(item)) {
            return Value::Object(map);
        }
    }
    json!({})
}

fn declared_tool(name: &str) -> bool {
    tool_schema().as_array().is_some_and(|items| items.iter().any(|item| item["name"].as_str() == Some(name)))
}

fn leaked_call(name: &str, args: Value, index: usize) -> genai::chat::ToolCall {
    genai::chat::ToolCall {
        call_id: format!("leak_{}", index + 1),
        fn_name: name.to_string(),
        fn_arguments: args,
        thought_signatures: None,
    }
}

fn take_leaked_calls(text: &str) -> (String, Vec<genai::chat::ToolCall>) {
    // Gemini writes a call as text in two spellings: `tool:default_api:name{…}` and `call:default_api:name{…}`.
    let text: &str = &text.replace("call:default_api:", "tool:default_api:");
    let mut calls = Vec::new();
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let gemini = rest.find("tool:default_api:");
        let printed = rest.find("print(default_api.");
        let (at, kind) = match (gemini, printed) {
            (Some(g), Some(p)) if g <= p => (g, "gemini"),
            (Some(g), None) => (g, "gemini"),
            (None, Some(p)) => (p, "print"),
            (Some(_), Some(p)) => (p, "print"),
            (None, None) => {
                out.push_str(rest);
                break;
            }
        };
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if kind == "gemini" {
            rest = &rest["tool:default_api:".len()..];
            let name_len = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
            let name = &rest[..name_len];
            rest = &rest[name_len..];
            if let Some(end) = close_at(rest, '{', '}') {
                if declared_tool(name) {
                    calls.push(leaked_call(name, parse_leaked_args(&rest[1..end]), calls.len()));
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push_str("tool:default_api:");
            out.push_str(name);
            continue;
        }
        rest = &rest["print(default_api.".len()..];
        let name_len = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        let name = &rest[..name_len];
        rest = &rest[name_len..];
        if let Some(end) = close_at(rest, '(', ')') {
            if declared_tool(name) {
                calls.push(leaked_call(name, parse_leaked_args(&rest[1..end]), calls.len()));
                rest = &rest[end + 1..];
                if rest.starts_with(')') {
                    rest = &rest[1..];
                }
                continue;
            }
        }
        out.push_str("print(default_api.");
        out.push_str(name);
    }
    (strip_tool_fences(&out).trim().to_string(), calls)
}

/// Removes the fences that held a leaked call. Other code blocks in the reply stay.
fn strip_tool_fences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("```tool") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "```tool".len()..];
        let after = after.strip_prefix("_code").unwrap_or(after);
        let body = after.trim_start();
        rest = match body.strip_prefix("```") {
            Some(tail) => tail,
            None => after,
        };
    }
    out.push_str(rest);
    out
}

fn unfinished_leak(tail: &str) -> bool {
    let t = tail.trim_start();
    if t.starts_with("tool:default_api:") || t.starts_with("call:default_api:") || t.starts_with("print(default_api") || t.starts_with("```tool") {
        return true;
    }
    const MARKS: &[&str] = &["tool:default_api:", "call:default_api:", "print(default_api.", "```tool_code"];
    t.len() >= 8 && MARKS.iter().any(|mark| mark.starts_with(t))
}

fn hide_leaked_tools(text: &str) -> String {
    let (clean, _) = take_leaked_calls(text);
    let start = clean.rfind(['\n', ' ']).map(|i| i + 1).unwrap_or(0);
    if unfinished_leak(&clean[start..]) {
        return clean[..start].trim_end().to_string();
    }
    clean
}

fn apply_leaked_tools(turn: &mut ProviderTurn) {
    let (clean, leaked) = take_leaked_calls(&turn.text);
    if leaked.is_empty() {
        turn.text = hide_leaked_tools(&clean);
        return;
    }
    turn.text = clean;
    turn.calls.extend(leaked);
    turn.assistant = Some(assistant_from_calls(turn.calls.clone()));
    live_mut(|live| live.reply = shown_reply(&turn.text));
}

/// Streams carry tool arguments as JSON text, and a cut stream leaves that text
/// incomplete. Every provider accepts tool arguments back only as an object.
fn tool_args(value: Value) -> Value {
    let args = match value {
        Value::Object(_) => value,
        Value::String(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => Value::Object(map),
            _ => json!({}),
        },
        _ => json!({}),
    };
    unquoted_keys(args)
}

/// A model can send a key with its quotes inside it (`"\"cat\""`): no tool knows that name, and the call is
/// refused. The quotes are dropped, at every level, so the call runs and the history the model rereads is clean.
fn unquoted_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| {
                    let trimmed = key.trim();
                    let bare = trimmed
                        .strip_prefix('"')
                        .and_then(|k| k.strip_suffix('"'))
                        .or_else(|| trimmed.strip_prefix("\\\"").and_then(|k| k.strip_suffix("\\\"")))
                        .filter(|k| !k.is_empty())
                        .map(str::to_string)
                        .unwrap_or(key);
                    (bare, unquoted_keys(item))
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(unquoted_keys).collect()),
        other => other,
    }
}

fn settled_call(mut call: genai::chat::ToolCall) -> genai::chat::ToolCall {
    call.fn_arguments = tool_args(call.fn_arguments);
    call
}

fn settled_message(mut message: genai::chat::ChatMessage) -> genai::chat::ChatMessage {
    let parts = std::mem::replace(&mut message.content, genai::chat::MessageContent::from_parts(Vec::new()))
        .into_parts()
        .into_iter()
        .map(|part| match part {
            genai::chat::ContentPart::ToolCall(call) => genai::chat::ContentPart::ToolCall(settled_call(call)),
            other => other,
        })
        .collect::<Vec<_>>();
    message.content = genai::chat::MessageContent::from_parts(parts);
    message
}

/// Each chunk repeats the call with all arguments so far. Keep the last one per call.
fn keep_call_chunk(calls: &mut Vec<genai::chat::ToolCall>, chunk: genai::chat::ToolCall) {
    match calls.iter_mut().find(|call| call.call_id == chunk.call_id) {
        Some(call) => *call = chunk,
        None => calls.push(chunk),
    }
}

fn assistant_from_calls(calls: Vec<genai::chat::ToolCall>) -> genai::chat::ChatMessage {
    let signatures = calls.first().and_then(|call| call.thought_signatures.clone()).unwrap_or_default();
    genai::chat::ChatMessage::assistant_tool_calls_with_thoughts(calls, signatures)
}

fn provider_turn(
    provider: &str,
    model: &str,
    key: &str,
    reasoning: &str,
    system: &str,
    messages: &[genai::chat::ChatMessage],
    tools: &Value,
) -> Result<ProviderTurn, String> {
    let iden = provider_model(provider, model)?;
    let options = turn_options(provider, model, reasoning);
    let request = genai::chat::ChatRequest::new(messages.iter().cloned().map(settled_message).collect())
        .with_system(system)
        .with_tools(chat_tools(tools));
    let client = provider_client(key, 90);
    block_on(stream_turn(client, iden, request, options, turn_gen()))
}

/// Poll a provider future often enough that Stop is seen while the socket is quiet.
/// `gen` is the turn on the caller thread. The wait itself runs on the genai runtime.
async fn until_halt<T>(gen: u64, fut: impl std::future::Future<Output = T> + Send) -> Result<T, String> {
    let mut fut = std::pin::pin!(fut);
    loop {
        if gen_halted(gen) {
            return Err("stopped".into());
        }
        let pause = std::pin::pin!(tokio::time::sleep(std::time::Duration::from_millis(200)));
        match futures_util::future::select(fut.as_mut(), pause).await {
            futures_util::future::Either::Left((value, _)) => return Ok(value),
            futures_util::future::Either::Right((_, _)) => {}
        }
    }
}

async fn stream_turn(
    client: genai::Client,
    model: genai::ModelIden,
    request: genai::chat::ChatRequest,
    options: genai::chat::ChatOptions,
    gen: u64,
) -> Result<ProviderTurn, String> {
    use futures_util::StreamExt;
    let started = until_halt(gen, client.exec_chat_stream(model.clone(), request, Some(&options))).await?
        .map_err(|err| err.to_string())?;
    let mut stream = started.stream;
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls: Vec<genai::chat::ToolCall> = Vec::new();
    let mut assistant: Option<genai::chat::ChatMessage> = None;
    let mut step_tokens = 0u64;
    let mut step_cost = 0.0f64;
    loop {
        let Some(item) = until_halt(gen, stream.next()).await? else {
            break;
        };
        match item.map_err(|err| err.to_string())? {
            genai::chat::ChatStreamEvent::Start => {}
            genai::chat::ChatStreamEvent::Chunk(chunk) => {
                text.push_str(&chunk.content);
                if calls.is_empty() {
                    live_reply(&shown_reply(&text));
                }
            }
            genai::chat::ChatStreamEvent::ReasoningChunk(chunk) => {
                thought.push_str(&chunk.content);
                live_thought(&thought);
            }
            genai::chat::ChatStreamEvent::ThoughtSignatureChunk(_) => {}
            genai::chat::ChatStreamEvent::ToolCallChunk(chunk) => {
                keep_call_chunk(&mut calls, chunk.tool_call);
            }
            genai::chat::ChatStreamEvent::End(end) => {
                if let Some(captured) = end.captured_texts() {
                    let joined = captured.join("\n");
                    if !joined.is_empty() {
                        text = joined;
                    }
                }
                if let Some(captured) = end.captured_reasoning_content.as_deref() {
                    if !captured.is_empty() {
                        thought = captured.to_string();
                        live_thought(&thought);
                    }
                }
                if let Some(captured) = end.captured_tool_calls() {
                    if !captured.is_empty() {
                        calls = captured.into_iter().cloned().collect();
                    }
                }
                live_reply(&shown_reply(&text));
                if let Some(usage) = end.captured_usage.as_ref() {
                    // genai counts every prompt token in `prompt_tokens` (cache reads and writes included)
                    // and thinking in `completion_tokens`, for every provider.
                    let count = |v: Option<i32>| v.unwrap_or(0).max(0) as u64;
                    let details = usage.prompt_tokens_details.as_ref();
                    let tokens = StepTokens {
                        input: count(usage.prompt_tokens),
                        cache_read: count(details.and_then(|d| d.cached_tokens)),
                        cache_write: count(details.and_then(|d| d.cache_creation_tokens)),
                        output: count(usage.completion_tokens),
                    };
                    step_tokens = tokens.input + tokens.output;
                    usage_add(tokens);
                    let provider = match model.adapter_kind.as_lower_str() {
                        "openai_resp" => "openai",
                        other => other,
                    };
                    step_cost = step_cost_usd(provider, model.model_name.as_str(), tokens, unix_now());
                    if step_tokens > 0 {
                        live_add_usage(step_cost, step_tokens);
                    }
                }
                assistant = end.into_assistant_message_for_tool_use().map(settled_message);
            }
        }
    }
    let calls: Vec<genai::chat::ToolCall> = calls.into_iter().map(settled_call).collect();
    if assistant.is_none() && !calls.is_empty() {
        assistant = Some(assistant_from_calls(calls.clone()));
    }
    Ok(ProviderTurn { text, thought, calls, assistant, cost: step_cost, tokens: step_tokens })
}

fn call_provider(provider: &str, model: &str, key: &str, prompt: &str, _tools: &[()]) -> Result<String, String> {
    if key.is_empty() {
        return hosted_complete(provider, model, prompt);
    }
    let iden = provider_model(provider, model)?;
    let options = genai::chat::ChatOptions::default().with_capture_content(true);
    let request = genai::chat::ChatRequest::from_user(prompt);
    let client = provider_client(key, 40);
    let response = block_on(client.exec_chat(iden, request, Some(&options))).map_err(|err| err.to_string())?;
    let text = response.into_first_text().unwrap_or_default();
    if text.trim().is_empty() {
        return Err("empty provider response".into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::provider_client;

    #[test]
    fn a_model_client_builds_with_ring() {
        let _client = provider_client("key", 5);
    }

    #[test]
    fn mozilla_roots_build_a_rustls_client() {
        let _config = super::mozilla_tls();
    }

    #[test]
    fn a_turn_stops_at_one_hundred_tools() {
        assert_eq!(super::TOOL_BUDGET, 100);
    }
}
