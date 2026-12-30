// The sentences of the findings. src/lib/findingTexts.json holds them as English source phrases, and the app
// translates them by the same phrases, so a finding carries which sentence it is and its numbers beside the English
// text that the assistant reads.

static FINDING_TEXTS: std::sync::LazyLock<BTreeMap<String, String>> =
    std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../../../src/lib/findingTexts.json")).expect("src/lib/findingTexts.json is valid"));

/// One sentence with its numbers. A number is text that is ready to print; `at(us)` is a time in the log, another
/// `say` a phrase inside this one, and an array a list of phrases.
fn say(id: &str, vars: Value) -> Value {
    #[cfg(debug_assertions)]
    {
        let template = FINDING_TEXTS.get(id).unwrap_or_else(|| panic!("{id} is not in findingTexts.json"));
        for name in template.split('{').skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name) {
            assert!(!vars[name].is_null(), "{id} has no {name}: {vars}");
        }
    }
    json!({ "id": id, "vars": vars })
}

/// A moment of the log. The assistant reads its TimeUS, which the log tools take; the app shows seconds.
fn at(us: u64) -> Value {
    json!({ "us": us })
}

fn say_text(say: &Value) -> String {
    match say {
        Value::String(text) => text.clone(),
        Value::Array(list) => list.iter().map(say_text).collect::<Vec<_>>().join(", "),
        Value::Object(map) => {
            if let Some(us) = map.get("us") {
                return format!("TimeUS {us}");
            }
            let template = say["id"].as_str().and_then(|id| FINDING_TEXTS.get(id)).map(String::as_str).unwrap_or("");
            let mut out = String::new();
            let mut rest = template;
            while let Some((before, name, after)) = rest.split_once('{').and_then(|(before, tail)| tail.split_once('}').map(|(name, after)| (before, name, after))) {
                out.push_str(before);
                out.push_str(&say_text(&say["vars"][name]));
                rest = after;
            }
            out.push_str(rest);
            out
        }
        other => other.to_string(),
    }
}
