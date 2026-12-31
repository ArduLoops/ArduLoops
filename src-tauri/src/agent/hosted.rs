// Hosted subscription. The provider key stays on arduloops-api.

use std::io::Write;

use futures_util::StreamExt;
use genai::chat::ToolCall;

pub const DEFAULT_AUTH_ORIGIN: &str = "https://arduloops.web.app";
pub const DEFAULT_HOSTED_API: &str = "https://api-qm4zps6yqa-ew.a.run.app";
pub const LOCAL_DEV_API: &str = "http://127.0.0.1:8788";
pub const AUTH_CALLBACK_MOBILE: &str = "arduloops://auth";
pub const AUTH_CALLBACK_DESKTOP: &str = "http://127.0.0.1:8767/auth/callback";

struct Session {
    refresh_token: String,
    id_token: String,
    email: String,
    plan: String,
}

fn local_host(url: &str) -> bool {
    url.contains("127.0.0.1") || url.contains("localhost")
}

fn api_base() -> String {
    // Hosting login posts the handoff to Cloud Run. A local ARDULOOPS_API is only
    // paired with a local cabinet (ARDULOOPS_AUTH_ORIGIN on 127.0.0.1).
    if local_host(&auth_origin()) {
        return std::env::var("ARDULOOPS_API").unwrap_or_else(|_| LOCAL_DEV_API.into());
    }
    std::env::var("ARDULOOPS_HOSTED_API").unwrap_or_else(|_| DEFAULT_HOSTED_API.into())
}

fn session_path() -> std::path::PathBuf {
    data_dir().join("ai-session.json")
}

fn load_session() -> Option<Session> {
    let bytes = fs::read(session_path()).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let refresh_token = value["refresh_token"].as_str()?.to_string();
    if refresh_token.is_empty() {
        return None;
    }
    Some(Session {
        refresh_token,
        id_token: value["id_token"].as_str().unwrap_or("").to_string(),
        email: value["email"].as_str().unwrap_or("").to_string(),
        plan: value["plan"].as_str().unwrap_or("free").to_string(),
    })
}

fn form_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn jwt_exp(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, payload).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value["exp"].as_u64()
}

fn session_id_token() -> Result<String, String> {
    let session = load_session().ok_or_else(|| "Sign in required.".to_string())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|item| item.as_secs()).unwrap_or(0);
    if let Some(exp) = jwt_exp(&session.id_token) {
        if exp > now + 120 {
            return Ok(session.id_token);
        }
    }
    let refreshed = match post_json(
        &format!("{}/v1/auth/refresh", api_base()),
        None,
        &json!({ "refresh_token": session.refresh_token }),
    ) {
        Ok(value) => value,
        Err(err) => {
            if err.contains("401") || err.contains("Sign in required") {
                clear_session();
            }
            return Err("Sign in required.".into());
        }
    };
    let id_token = refreshed["id_token"].as_str().unwrap_or("").to_string();
    if id_token.is_empty() {
        clear_session();
        return Err("Sign in required.".into());
    }
    let refresh_token = refreshed["refresh_token"].as_str().unwrap_or(&session.refresh_token).to_string();
    let mut stored = json!({
        "refresh_token": refresh_token,
        "id_token": id_token,
        "email": session.email,
        "plan": session.plan,
    });
    if let Ok(raw) = fs::read_to_string(session_path()) {
        if let Ok(prev) = serde_json::from_str::<Value>(&raw) {
            if prev["assistant"].is_string() {
                stored["assistant"] = prev["assistant"].clone();
            }
            if prev["uid"].is_string() {
                stored["uid"] = prev["uid"].clone();
            }
        }
    }
    save_session(&stored)?;
    Ok(id_token)
}

fn save_session(value: &Value) -> Result<(), String> {
    let path = session_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let mut file = fs::File::create(path).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

fn clear_session() {
    let _ = fs::remove_file(session_path());
}

fn hosted_assistant_on() -> bool {
    let Ok(bytes) = fs::read(session_path()) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    value["assistant"].as_str() != Some("off")
}

fn set_hosted_assistant(on: bool) {
    let Ok(raw) = fs::read_to_string(session_path()) else {
        return;
    };
    let Ok(mut stored) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    stored["assistant"] = json!(if on { "on" } else { "off" });
    let _ = fs::write(session_path(), stored.to_string());
}

fn html_page(body: &str) -> String {
    format!("<!doctype html><meta charset=\"utf-8\"><title>ArduLoops</title><body style=\"font:16px sans-serif;background:#111;color:#eee;padding:32px\">{body}</body>")
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn finish_login(nonce: &str) -> String {
    match claim_session(nonce) {
        Ok(email) => html_page(&format!("<p>Signed in as {}.</p><p>You can close this window and return to ArduLoops.</p>", esc(&email))),
        Err(err) => html_page(&format!("<p>{}</p>", esc(&err))),
    }
}

fn nonce_from_auth_url(raw: &str) -> Option<&str> {
    let url = raw.split('#').next()?;
    let (base, query) = url.split_once('?')?;
    if base != "arduloops://auth"
        && base != "arduloops://auth/"
        && base != "intent://auth"
        && base != "intent://auth/"
    {
        return None;
    }
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == "nonce" && !value.is_empty()).then_some(value)
    })
}

pub fn complete_auth_url(raw: &str) {
    if let Some(nonce) = nonce_from_auth_url(raw) {
        let _ = claim_session(nonce);
    }
}

#[cfg(test)]
mod auth_url {
    #[test]
    fn a_mobile_return_carries_the_nonce() {
        assert_eq!(super::nonce_from_auth_url("arduloops://auth?nonce=deadbeef"), Some("deadbeef"));
        assert_eq!(super::nonce_from_auth_url("arduloops://auth/?nonce=deadbeef"), Some("deadbeef"));
        assert_eq!(
            super::nonce_from_auth_url("intent://auth?nonce=deadbeef#Intent;scheme=arduloops;package=com.iampm.arduloops;end"),
            Some("deadbeef")
        );
        assert_eq!(super::nonce_from_auth_url("http://127.0.0.1:8767/auth/callback?nonce=deadbeef"), None);
    }
}

fn api_block_on<T>(fut: impl std::future::Future<Output = T>) -> T {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    let runtime = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .thread_name("arduloops-api")
            .build()
            .expect("api runtime")
    });
    runtime.block_on(fut)
}

fn post_json(url: &str, token: Option<&str>, body: &Value) -> Result<Value, String> {
    post_json_within(url, token, body, 30)
}

fn post_json_within(url: &str, token: Option<&str>, body: &Value, timeout_s: u64) -> Result<Value, String> {
    let url = url.to_string();
    let token = token.map(str::to_string);
    let body = body.to_string();
    api_block_on(async move {
        let mut req = api_http(timeout_s).post(url).header("content-type", "application/json").body(body);
        if let Some(token) = token {
            req = req.header("authorization", format!("Bearer {token}"));
        }
        let resp = req.send().await.map_err(hosted_err)?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(json!({}));
        if status.is_success() {
            Ok(value)
        } else {
            Err(value["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("{status} {text}")))
        }
    })
}

fn claim_session(nonce: &str) -> Result<String, String> {
    if nonce.is_empty() {
        return Err("Sign-in did not return a code.".into());
    }
    let url = format!("{}/v1/auth/claim", api_base());
    let value = post_json(&url, None, &json!({"nonce": nonce}))?;
    if value["refresh_token"].as_str().unwrap_or("").is_empty() {
        return Err("Sign-in expired. Try again.".into());
    }
    save_session(&json!({
        "refresh_token": value["refresh_token"].as_str().unwrap_or(""),
        "id_token": value["id_token"].as_str().unwrap_or(""),
        "email": value["email"].as_str().unwrap_or(""),
        "uid": value["uid"].as_str().unwrap_or(""),
        "plan": value["plan"].as_str().unwrap_or("free"),
    }))?;
    if let Ok(c) = conn() {
        arm_default_hosted(&c);
    }
    Ok(value["email"].as_str().unwrap_or("").to_string())
}

pub fn signed_in() -> bool {
    load_session().is_some()
}

/// The signed-in account, from the session file (no request). Board sync keeps one account's copy.
pub fn session_email() -> Option<String> {
    load_session().map(|session| session.email)
}

fn api_post(path: &str, body: &Value) -> Result<Value, String> {
    let token = session_id_token()?;
    let url = format!("{}{path}", api_base());
    post_json(&url, Some(&token), body)
}

pub fn account_status() -> Value {
    let Some(session) = load_session() else {
        return json!({"signed_in": false});
    };
    match api_post("/v1/account", &json!({})) {
        Ok(mut value) => {
            if let Some(plan) = value["plan"].as_str() {
                if let Ok(mut raw) = fs::read_to_string(session_path()) {
                    if let Ok(mut stored) = serde_json::from_str::<Value>(&raw) {
                        stored["plan"] = json!(plan);
                        raw = stored.to_string();
                        let _ = fs::write(session_path(), raw);
                    }
                }
            }
            value["signed_in"] = json!(true);
            value
        }
        Err(_) => json!({
            "signed_in": true,
            "email": session.email,
            "plan": session.plan,
            "used": null,
            "limit": null,
            "models": {},
        }),
    }
}

fn auth_origin() -> String {
    std::env::var("ARDULOOPS_AUTH_ORIGIN")
        .unwrap_or_else(|_| DEFAULT_AUTH_ORIGIN.into())
}

fn login_return() -> &'static str {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        AUTH_CALLBACK_MOBILE
    } else {
        AUTH_CALLBACK_DESKTOP
    }
}

pub fn login_url() -> String {
    // Google rejects the Cloud Run host. The button is served from Firebase Hosting.
    // Phone browsers cannot reach 127.0.0.1 in this app, so they return via arduloops://auth.
    format!("{}/login?return={}", auth_origin(), form_encode(login_return()))
}

pub fn cabinet_url() -> Result<String, String> {
    Ok(format!("{}/account", auth_origin()))
}

pub fn logout_session() {
    clear_session();
}

pub fn checkout_url(plan: &str) -> Result<String, String> {
    let value = api_post("/v1/checkout", &json!({"plan": plan}))?;
    value["url"].as_str().map(str::to_string).ok_or_else(|| "Checkout did not return a link.".into())
}

pub fn portal_url() -> Result<String, String> {
    let value = api_post("/v1/portal", &json!({}))?;
    value["url"].as_str().map(str::to_string).ok_or_else(|| "The subscription page did not return a link.".into())
}

fn doc_slug(raw: &str, prefix: &str) -> Option<String> {
    let path = raw.split(['?', '#']).next().unwrap_or(raw).trim_end_matches('/');
    let idx = path.find(prefix)?;
    let slug = &path[idx + prefix.len()..];
    if slug.is_empty() || slug.contains('/') {
        return None;
    }
    Some(slug.to_string())
}

pub fn fetch_doc(body: &Value) -> Result<Value, String> {
    let id = body["id"].as_str().unwrap_or("").trim().to_string();
    let url = body["url"].as_str().unwrap_or("").trim().to_string();
    if !id.is_empty() {
        return api_post("/v1/docs/get", &json!({ "id": id }));
    }
    if let Some(doc_id) = doc_slug(&url, "/d/") {
        return api_post("/v1/docs/get", &json!({ "id": doc_id }));
    }
    if let Some(token) = doc_slug(&url, "/s/") {
        let endpoint = format!("{}/v1/docs/get", api_base());
        return post_json(&endpoint, None, &json!({ "token": token }));
    }
    Err("Document not found.".into())
}

pub fn share_doc(body: &Value) -> Result<Value, String> {
    let id = body["id"].as_str().unwrap_or("").trim().to_string();
    let url = body["url"].as_str().unwrap_or("").trim().to_string();
    let doc_id = if !id.is_empty() {
        id
    } else if let Some(parsed) = doc_slug(&url, "/d/") {
        parsed
    } else {
        return Err("Document not found.".into());
    };
    api_post("/v1/docs/share", &json!({ "id": doc_id }))
}

pub fn unshare_doc(body: &Value) -> Result<Value, String> {
    let id = body["id"].as_str().unwrap_or("").trim().to_string();
    let url = body["url"].as_str().unwrap_or("").trim().to_string();
    let doc_id = if !id.is_empty() {
        id
    } else if let Some(parsed) = doc_slug(&url, "/d/") {
        parsed
    } else {
        return Err("Document not found.".into());
    };
    api_post("/v1/docs/unshare", &json!({ "id": doc_id }))
}

fn wire_message(message: &genai::chat::ChatMessage) -> Value {
    let role = match message.role {
        genai::chat::ChatRole::System => "system",
        genai::chat::ChatRole::User => "user",
        genai::chat::ChatRole::Assistant => "assistant",
        genai::chat::ChatRole::Tool => "tool",
    };
    let tools: Vec<Value> = message.content.tool_calls().into_iter().map(|call| json!({
        "id": call.call_id,
        "name": call.fn_name,
        "arguments": tool_args(call.fn_arguments.clone()),
    })).collect();
    let results: Vec<Value> = message.content.tool_responses().into_iter().map(|item| json!({
        "id": item.call_id,
        "name": item.fn_name,
        "text": item.content,
    })).collect();
    let images: Vec<Value> = message.content.binaries().into_iter().filter_map(|item| match &item.source {
        genai::chat::BinarySource::Base64(data) if item.is_image() => Some(json!({
            "media_type": item.content_type,
            "data": data.as_ref(),
        })),
        _ => None,
    }).collect();
    json!({
        "role": role,
        "text": message.content.texts().join(""),
        "images": images,
        "tools": tools,
        "thought_signatures": message.content.thought_signatures(),
        "tool_results": results,
    })
}

fn hosted_err(err: reqwest::Error) -> String {
    if err.is_timeout() {
        return "timed out".into();
    }
    let mut detail = err.to_string();
    let mut source = std::error::Error::source(&err);
    while let Some(next) = source {
        let text = next.to_string();
        if !detail.contains(&text) {
            detail.push_str(": ");
            detail.push_str(&text);
        }
        source = std::error::Error::source(next);
    }
    detail
}

fn api_http(timeout_s: u64) -> reqwest::Client {
    install_tls();
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_s))
        .use_preconfigured_tls(mozilla_tls())
        .build()
        .expect("subscription client")
}

fn hosted_client() -> reqwest::Client {
    // One request carries the whole chat stream. Cloud Run allows 900s. A shorter
    // deadline closes the body early, and reqwest reports that as a decode error.
    api_http(900)
}

fn tool_from_event(value: &Value) -> ToolCall {
    let signatures = value["thought_signatures"].as_array().map(|items| {
        items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect::<Vec<_>>()
    }).filter(|items| !items.is_empty());
    ToolCall {
        call_id: value["id"].as_str().unwrap_or("call").to_string(),
        fn_name: value["name"].as_str().unwrap_or("").to_string(),
        fn_arguments: tool_args(value["arguments"].clone()),
        thought_signatures: signatures,
    }
}

fn apply_sse(buf: &mut String, text: &mut String, thought: &mut String, calls: &mut Vec<ToolCall>, turn_id: &mut Option<String>, turn_cost: &mut f64, turn_tokens: &mut u64) -> Result<(), String> {
    while let Some(cut) = buf.find("\n\n") {
        let block = buf[..cut].to_string();
        *buf = buf[cut + 2..].to_string();
        let mut event = String::from("message");
        let mut data = String::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("event:") {
                event = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.trim());
            }
        }
        if data.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(&data).unwrap_or(json!({}));
        match event.as_str() {
            "meta" => {
                if let Some(id) = value["turn_id"].as_str().filter(|id| !id.is_empty()) {
                    *turn_id = Some(id.to_string());
                }
            }
            "text" => {
                text.push_str(value["text"].as_str().unwrap_or(""));
                if calls.is_empty() {
                    live_reply(&shown_reply(text));
                }
            }
            "reasoning" => {
                thought.push_str(value["text"].as_str().unwrap_or(""));
                live_thought(thought);
            }
            "tool" => {
                calls.push(tool_from_event(&value));
            }
            "document" => live_document(&value),
            // A tool that runs in the cloud, such as a web search: the chat shows it as the step that runs.
            "server_tool" => live_tool(value["name"].as_str().unwrap_or(""), &value["arguments"]),
            "usage" => {
                let usd = value["usd"].as_f64().unwrap_or(0.0);
                let toks = value["totalTokens"].as_u64().or_else(|| value["tokens"].as_u64()).unwrap_or(0);
                let n = |k: &str| value[k].as_u64().unwrap_or(0);
                usage_add(StepTokens { input: n("inputTokens"), cache_read: n("cacheReadTokens"), cache_write: n("cacheWriteTokens"), output: n("outputTokens") });
                live_add_usage(usd, toks);
                *turn_cost += usd;
                *turn_tokens += toks;
            }
            "error" => return Err(value["message"].as_str().unwrap_or("The model request failed.").to_string()),
            _ => {}
        }
    }
    Ok(())
}

/// Chats a local test made through the debug bridge (`POST /ai/chats` with `test: true`). Their turns tell the server
/// so, and it keeps their first messages out of the questions people asked; usage and spend count as usual.
static TEST_CHATS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn mark_test_chat(id: &str) {
    if let Ok(mut list) = TEST_CHATS.lock() {
        list.push(id.to_string());
    }
}

fn is_test_chat(id: &str) -> bool {
    !id.is_empty() && TEST_CHATS.lock().map(|list| list.iter().any(|c| c == id)).unwrap_or(false)
}

/// The phrase the app offered that this chat's current turn was sent from: `{id, edited}`, id the English label
/// (a starter, a log preset, a setup button), `edited` true when the user changed the text before sending. The server
/// keeps it with the chat's first question, so the questions show which came from a starter and which were typed.
static TURN_STARTERS: std::sync::Mutex<Vec<(String, Value)>> = std::sync::Mutex::new(Vec::new());

/// Note the starter of this turn, or that it was typed (`starter` null or without an id).
fn set_turn_starter(chat: &str, starter: &Value) {
    let Ok(mut list) = TURN_STARTERS.lock() else { return };
    list.retain(|(c, _)| c != chat);
    let id = starter["id"].as_str().map(str::trim).filter(|s| !s.is_empty());
    if let (false, Some(id)) = (chat.is_empty(), id) {
        let id: String = id.chars().take(80).collect();
        list.push((chat.to_string(), json!({ "id": id, "edited": starter["edited"].as_bool().unwrap_or(false) })));
    }
}

fn turn_starter(chat: &str) -> Option<Value> {
    TURN_STARTERS.lock().ok()?.iter().find(|(c, _)| c == chat).map(|(_, v)| v.clone())
}

fn hosted_request(provider: &str, model: &str, reasoning: &str, system: &str, lang: &str, messages: &[genai::chat::ChatMessage], tools: &Value, quota: &str, chat_id: &str, turn_id: &Option<String>) -> Value {
    let wire: Vec<Value> = messages.iter().map(wire_message).collect();
    let mut body = json!({
        "provider": provider,
        "model": model,
        "reasoning": reasoning,
        "system": system,
        "lang": lang,
        "quota": quota,
        "chat_id": chat_id,
        "turn_id": turn_id,
        "messages": wire,
        "tools": tools,
    });
    if is_test_chat(chat_id) {
        body["test"] = json!(true);
    }
    if let Some(starter) = turn_starter(chat_id) {
        body["starter"] = starter;
    }
    body
}

async fn read_hosted(resp: reqwest::Response, gen: u64, turn_slot: &mut Option<String>) -> Result<ProviderTurn, String> {
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(json!({}));
        let message = value["message"].as_str().unwrap_or(text.as_str());
        return Err(format!("{status} {message}"));
    }
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls = Vec::new();
    let mut turn_cost = 0.0f64;
    let mut turn_tokens = 0u64;
    while let Some(item) = stream.next().await {
        if gen_halted(gen) {
            return Err("stopped".into());
        }
        let chunk = item.map_err(hosted_err)?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
        apply_sse(&mut buf, &mut text, &mut thought, &mut calls, turn_slot, &mut turn_cost, &mut turn_tokens)?;
    }
    apply_sse(&mut buf, &mut text, &mut thought, &mut calls, turn_slot, &mut turn_cost, &mut turn_tokens)?;
    let assistant = if calls.is_empty() { None } else { Some(assistant_from_calls(calls.clone())) };
    Ok(ProviderTurn { text, thought, calls, assistant, cost: turn_cost, tokens: turn_tokens })
}

fn hosted_turn(provider: &str, model: &str, reasoning: &str, system: &str, lang: &str, messages: &[genai::chat::ChatMessage], tools: &Value, quota: &str, chat_id: &str, turn_slot: &mut Option<String>) -> Result<ProviderTurn, String> {
    let token = session_id_token()?;
    let body = hosted_request(provider, model, reasoning, system, lang, messages, tools, quota, chat_id, turn_slot);
    let client = hosted_client();
    let url = format!("{}/v1/chat", api_base());
    let gen = turn_gen();
    block_on(async move {
        let resp = client.post(url)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(hosted_err)?;
        read_hosted(resp, gen, turn_slot).await
    })
}

fn hosted_complete(provider: &str, model: &str, prompt: &str) -> Result<String, String> {
    let mut slot = None;
    let messages = vec![genai::chat::ChatMessage::user(prompt)];
    let turn = hosted_turn(provider, model, "", "", "", &messages, &turn_tools(&[]), "fold", "", &mut slot)?;
    if turn.text.trim().is_empty() {
        return Err("empty provider response".into());
    }
    Ok(turn.text)
}

#[cfg(test)]
mod cloud_and_own_key {
    #[test]
    fn hosted_body_sends_lang_and_no_provider_key() {
        let messages = vec![genai::chat::ChatMessage::user("hi")];
        let body = super::hosted_request("gemini", "gemini-2.5-flash", "", "sys", "uk", &messages, &super::turn_tools(&[]), "turn", "c1", &None);
        assert_eq!(body["lang"], "uk");
        assert_eq!(body["provider"], "gemini");
        assert!(body.get("test").is_none());
        super::mark_test_chat("c1");
        let body = super::hosted_request("gemini", "gemini-2.5-flash", "", "sys", "uk", &messages, &super::turn_tools(&[]), "turn", "c1", &None);
        assert_eq!(body["test"], true);
        assert!(body.get("key").is_none());
        assert!(body.get("api_key").is_none());
    }

    #[test]
    fn hosted_body_carries_the_turn_starter() {
        let messages = vec![genai::chat::ChatMessage::user("hi")];
        let body = |chat: &str| super::hosted_request("openai", "", "", "sys", "en", &messages, &super::turn_tools(&[]), "turn", chat, &None);
        super::set_turn_starter("s1", &serde_json::json!({ "id": "Review the log", "edited": true }));
        assert_eq!(body("s1")["starter"], serde_json::json!({ "id": "Review the log", "edited": true }));
        assert!(body("s2").get("starter").is_none());
        // The next turn of the chat was typed.
        super::set_turn_starter("s1", &serde_json::Value::Null);
        assert!(body("s1").get("starter").is_none());
    }

    #[test]
    fn cloud_api_defaults_to_run_app() {
        let base = super::api_base();
        assert!(base.contains("run.app") || super::local_host(&base), "{base}");
    }

    #[test]
    fn cloud_http_client_builds_with_mozilla_roots() {
        let _client = super::api_http(5);
        let _stream = super::hosted_client();
    }

    #[test]
    fn cloud_tls_reaches_run_app() {
        if super::local_host(&super::auth_origin()) {
            return;
        }
        let client = super::api_http(20);
        let url = format!("{}/health", super::api_base());
        let ok = super::api_block_on(async move {
            let resp = client.get(url).send().await.ok()?;
            let value: serde_json::Value = resp.json().await.ok()?;
            Some(value["ok"] == true)
        });
        assert_eq!(ok, Some(true));
    }
}

/// Signed-in account calls for log sync (crate::cloud). The same session and API as the assistant.
pub(crate) fn cloud_post(path: &str, body: &Value) -> Result<Value, String> {
    api_post(path, body)
}

/// `cloud_post` for a call that may take minutes on the server, such as preparing a release's source.
pub(crate) fn cloud_post_within(path: &str, body: &Value, timeout_s: u64) -> Result<Value, String> {
    let token = session_id_token()?;
    post_json_within(&format!("{}{path}", api_base()), Some(&token), body, timeout_s)
}

/// PUT a body to a signed upload URL, reporting bytes sent.
pub(crate) fn cloud_put(url: &str, body: Vec<u8>, content_type: &str, progress: impl Fn(u64, u64) + Send + Sync + 'static) -> Result<(), String> {
    let url = url.to_string();
    let kind = content_type.to_string();
    let total = body.len() as u64;
    api_block_on(async move {
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = body.chunks(256 * 1024).map(|c| Ok(c.to_vec())).collect();
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counter = sent.clone();
        let stream = futures_util::stream::iter(chunks).map(move |chunk| {
            if let Ok(bytes) = &chunk {
                let now = counter.fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed) + bytes.len() as u64;
                progress(now, total);
            }
            chunk
        });
        let resp = api_http(1_800)
            .put(url)
            .header("content-type", kind)
            .header("content-length", total.to_string())
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await
            .map_err(hosted_err)?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status();
            Err(format!("Upload failed: {status} {}", resp.text().await.unwrap_or_default()))
        }
    })
}

/// GET a signed download URL.
pub(crate) fn cloud_get(url: &str) -> Result<Vec<u8>, String> {
    let url = url.to_string();
    api_block_on(async move {
        let resp = api_http(1_800).get(url).send().await.map_err(hosted_err)?;
        let status = resp.status();
        let bytes = resp.bytes().await.map_err(hosted_err)?;
        if status.is_success() {
            Ok(bytes.to_vec())
        } else {
            Err(format!("Download failed: {status}"))
        }
    })
}
