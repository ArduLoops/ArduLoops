// Skills: the tools and the text of one area, declared only once the chat loaded that skill.
//
// `skills/ROOT.md` goes out on every turn with the tools that belong to no skill, and names each skill with its tools.
// A skill is loaded by `skill_load`, by a call to one of its tools, or at the start of a turn from what the user is
// looking at. A loaded skill stays loaded for the rest of the chat, stored as an `ai_message` row with role `skill`.
// The tool list only grows within a chat, in load order, so a provider's cached prefix breaks once per load.

/// One `skills/*.md` file other than ROOT.md, embedded by build.rs. A skill with no tools holds only its text.
struct SkillDoc {
    name: &'static str,
    when: &'static str,
    tools: &'static [&'static str],
    body: &'static str,
}

fn skill_doc(name: &str) -> Option<&'static SkillDoc> {
    SKILLS.iter().find(|s| s.name == name)
}

fn skill_of_tool(tool: &str) -> Option<&'static SkillDoc> {
    SKILLS.iter().find(|s| s.tools.contains(&tool))
}

/// Tools declared on a step: every tool outside a skill in schema order, then each loaded skill's tools in load order.
fn turn_tools(loaded: &[String]) -> Value {
    let all = tool_schema();
    let Some(items) = all.as_array() else { return json!([]) };
    let name = |item: &Value| item["name"].as_str().unwrap_or("").to_string();
    let mut out: Vec<Value> = items.iter().filter(|item| skill_of_tool(&name(item)).is_none()).cloned().collect();
    for skill in loaded.iter().filter_map(|s| skill_doc(s)) {
        for tool in skill.tools {
            if let Some(item) = items.iter().find(|item| name(item) == *tool) {
                out.push(item.clone());
            }
        }
    }
    Value::Array(out)
}

fn chat_skills(c: &Connection, chat: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(mut st) = c.prepare("SELECT body FROM ai_message WHERE chat_id=?1 AND role='skill' ORDER BY id") {
        if let Ok(rows) = st.query_map([chat], |row| row.get::<_, String>(0)) {
            for name in rows.flatten() {
                if skill_doc(&name).is_some() && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// Adds `name` to the chat's skills. False when it was already loaded or is not a skill.
fn add_skill(c: &Connection, chat: &str, loaded: &mut Vec<String>, name: &str) -> bool {
    if skill_doc(name).is_none() || loaded.iter().any(|s| s == name) {
        return false;
    }
    loaded.push(name.to_string());
    if !chat.is_empty() {
        c.execute(
            "INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'skill', ?2, ?3)",
            params![chat, name, now()],
        ).ok();
    }
    true
}

/// Skills that what the user is looking at already calls for: the screen sent with the message, a log in this chat,
/// a simulator link, and a rover on the link.
fn preload_skills(body: &Value, sample: &Sample, log_id: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    if !log_id.is_empty() {
        out.push("logs");
    }
    match body.pointer("/view/view").and_then(Value::as_str) {
        Some("mission") => out.push("mission"),
        Some("lua") => out.push("scripts"),
        _ if body.pointer("/view/step").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) => out.push("setup"),
        _ => {}
    }
    if sample.is_simulator() {
        out.push("sitl");
        out.push("flight");
    }
    if sample.ok && sample.frame == "rover" {
        out.push("rover");
    }
    out
}

/// The chat's skills for this turn: those it already loaded, then the preloads it did not have yet.
fn turn_skills(c: &Connection, chat: &str, body: &Value, sample: &Sample, log_id: &str) -> Vec<String> {
    let mut loaded = chat_skills(c, chat);
    for name in preload_skills(body, sample, log_id) {
        add_skill(c, chat, &mut loaded, name);
    }
    loaded
}

/// The text of the loaded skills, for the system prompt after ROOT.md.
fn skill_texts(loaded: &[String]) -> String {
    let texts: Vec<String> = loaded
        .iter()
        .filter_map(|s| skill_doc(s))
        .map(|s| xml_block(&format!("skill_{}", s.name), s.body))
        .collect();
    if texts.is_empty() {
        return String::new();
    }
    format!("Loaded skills. Their tools are declared.\n\n{}", texts.join("\n\n"))
}

/// What `skill_load` returns for one skill: a line, then the skill text when it was not loaded before.
fn skill_text(skill: &SkillDoc, fresh: bool) -> String {
    if !fresh {
        return format!("<skill name=\"{}\" state=\"already loaded\">Its text is in the instructions.</skill>", skill.name);
    }
    format!("<skill name=\"{}\" state=\"loaded\">\n{}\n</skill>", skill.name, skill.body.trim_end())
}

fn skill_result(skill: &SkillDoc, fresh: bool) -> Value {
    json!({
        "skill": skill.name,
        "when": skill.when,
        "loaded": true,
        "already": !fresh,
        "tools": skill.tools,
        "text": skill.body,
    })
}

/// A call the skill layer answers itself: `skill_load`, or a tool of a skill this chat has not loaded yet, which
/// loads that skill and asks for the call again now that its arguments are declared. None runs the tool as usual.
fn skill_call(name: &str, args: &Value, loaded: &mut Vec<String>, c: &Connection, chat: &str) -> Option<Value> {
    if name == "skill_load" {
        let names = arg_strings(args, "names", "name", 16);
        if names.is_empty() {
            return Some(json!({ "ok": false, "error": "Pass `names`: skill names from the Skills list." }));
        }
        let mut skills = Vec::new();
        let mut unknown = Vec::new();
        for n in &names {
            match skill_doc(n) {
                Some(skill) => {
                    let fresh = add_skill(c, chat, loaded, skill.name);
                    skills.push(skill_text(skill, fresh));
                }
                None => unknown.push(n.clone()),
            }
        }
        // Plain Markdown, not JSON: the skill text reaches the model and the tool window as it is written.
        let mut parts = skills;
        if !unknown.is_empty() {
            let error = format!(
                "Not a skill: {}. Skills: {}.",
                unknown.join(", "),
                SKILLS.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
            );
            if parts.is_empty() {
                return Some(json!({ "ok": false, "error": error }));
            }
            parts.push(error);
        }
        return Some(Value::String(parts.join("\n\n")));
    }
    let skill = skill_of_tool(name)?;
    if loaded.iter().any(|s| s == skill.name) {
        return None;
    }
    add_skill(c, chat, loaded, skill.name);
    Some(json!({
        "ok": false,
        "not_run": true,
        "error": format!("`{name}` belongs to the `{}` skill, which was not loaded. It is loaded now and its tools are declared from the next step. Nothing ran: call `{name}` again with its declared arguments.", skill.name),
        "skills": [skill_result(skill, true)],
    }))
}

#[cfg(test)]
mod skill_tests {

    use super::*;

    fn names(tools: &Value) -> Vec<String> {
        tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn every_skill_tool_is_declared_once_and_in_one_skill() {
        let all = names(&tool_schema());
        let mut seen = HashSet::new();
        for skill in SKILLS {
            assert!(!skill.when.is_empty(), "{} has no `when`", skill.name);
            for tool in skill.tools {
                assert!(all.iter().any(|n| n == tool), "skill {} lists `{tool}`, which is not a tool", skill.name);
                assert!(seen.insert(*tool), "`{tool}` is in two skills");
            }
        }
        assert!(skill_of_tool("skill_load").is_none(), "skill_load must always be declared");
        assert!(SKILL_ROOT.contains("- `sitl` —") && SKILL_ROOT.contains("`sitl_start`"), "the catalog is in the root skill");
        assert!(!SKILL_ROOT.contains("<!-- skills -->"));
    }

    #[test]
    fn every_skill_says_what_its_tools_reach_and_what_they_do_not() {
        for skill in SKILLS.iter().filter(|s| !s.tools.is_empty()) {
            for section in ["\n## Reach\n", "\n## Out of reach\n"] {
                assert!(skill.body.contains(section), "{} has no {}", skill.name, section.trim());
            }
        }
    }

    #[test]
    fn a_turn_declares_core_tools_then_loaded_skills_in_load_order() {
        let core = names(&turn_tools(&[]));
        assert!(core.contains(&"set_param".to_string()) && core.contains(&"skill_load".to_string()));
        assert!(!core.contains(&"log_query".to_string()) && !core.contains(&"mission_edit".to_string()));
        let loaded = names(&turn_tools(&["mission".into(), "logs".into()]));
        assert_eq!(&loaded[..core.len()], &core[..], "loading only appends");
        let mission_at = loaded.iter().position(|n| n == "mission_read").unwrap();
        let logs_at = loaded.iter().position(|n| n == "log_query").unwrap();
        assert!(core.len() <= mission_at && mission_at < logs_at);
        let all = names(&tool_schema());
        let every: Vec<String> = SKILLS.iter().map(|s| s.name.to_string()).collect();
        assert_eq!(names(&turn_tools(&every)).len(), all.len());
    }

    #[test]
    fn screen_log_and_simulator_preload_skills() {
        let mut sample = Sample::empty();
        assert!(preload_skills(&json!({}), &sample, "").is_empty());
        assert_eq!(preload_skills(&json!({}), &sample, "imported/a.bin"), vec!["logs"]);
        assert_eq!(preload_skills(&json!({ "view": { "view": "mission" } }), &sample, ""), vec!["mission"]);
        assert_eq!(preload_skills(&json!({ "view": { "view": "lua" } }), &sample, ""), vec!["scripts"]);
        assert_eq!(preload_skills(&json!({ "view": { "step": "compass" } }), &sample, ""), vec!["setup"]);
        sample.frame = "rover".into();
        assert!(preload_skills(&json!({}), &sample, "").is_empty(), "no link");
        sample.ok = true;
        assert_eq!(preload_skills(&json!({}), &sample, ""), vec!["rover"]);
        sample.frame = "copter".into();
        assert!(preload_skills(&json!({}), &sample, "").is_empty());
        sample.sitl_running = true;
        if sample.is_simulator() {
            assert!(preload_skills(&json!({}), &sample, "").contains(&"sitl"));
        }
    }

    #[test]
    fn skill_calls_load_and_a_tool_of_an_unloaded_skill_is_not_run() {
        let c = Connection::open_in_memory().unwrap();
        let mut loaded = Vec::new();
        let r = skill_call("skill_load", &json!({ "names": ["logs", "nope"] }), &mut loaded, &c, "").unwrap();
        assert_eq!(loaded, vec!["logs".to_string()]);
        let text = r.as_str().unwrap();
        assert!(text.starts_with("<skill name=\"logs\" state=\"loaded\">\n# "), "plain text, not JSON");
        assert!(text.contains(super::skill_doc("logs").unwrap().body));
        assert!(text.contains("Not a skill: nope"));
        let again = skill_call("skill_load", &json!({ "names": ["logs"] }), &mut loaded, &c, "").unwrap();
        assert_eq!(again.as_str().unwrap(), "<skill name=\"logs\" state=\"already loaded\">Its text is in the instructions.</skill>");
        let none = skill_call("skill_load", &json!({ "names": ["nope"] }), &mut loaded, &c, "").unwrap();
        assert_eq!(none["ok"], false);
        assert!(skill_call("log_query", &json!({}), &mut loaded, &c, "").is_none(), "a loaded skill's tool runs");
        let r = skill_call("mission_edit", &json!({}), &mut loaded, &c, "").unwrap();
        assert_eq!(r["not_run"], true);
        assert_eq!(loaded, vec!["logs".to_string(), "mission".to_string()]);
        assert!(skill_call("get_param", &json!({}), &mut loaded, &c, "").is_none());
    }

    #[test]
    fn loaded_skill_text_goes_into_the_system_prompt() {
        let text = skill_texts(&["logs".into()]);
        assert!(text.contains("<skill_logs>") && text.contains("Read one loop in this order."));
        assert!(skill_texts(&[]).is_empty());
    }
}

/// Bytes each part of a request takes: the root skill, the tools every turn declares, and each skill's text and tools.
/// cargo test --lib skill_sizes -- --ignored --nocapture
#[cfg(test)]
#[test]
#[ignore]
fn skill_sizes() {
    let all = tool_schema().to_string().len();
    let core = turn_tools(&[]).to_string().len();
    println!("root skill {} B, core tools {} B, all tools {} B", SKILL_ROOT.len(), core, all);
    for s in SKILLS {
        let tools = turn_tools(&[s.name.to_string()]).to_string().len() - core;
        println!("{:10} text {:6} B, tools {:6} B", s.name, s.body.len(), tools);
    }
}
