// Findings for the Logs table: the local log tools run once on each stored log, in the
// background, and their results are cached per file hash in .findings/{hash}.json. The same
// cache answers the assistant's calls of these tools with the same arguments.

/// Bump with every change to what a log tool returns for the same log: a field, a value, a rule, or the `note`.
/// Without it a stored log keeps answering from the cache, and the change reaches no log already imported.
const FINDINGS_VERSION: u64 = 26;

/// Bump with every change to what a row carries. The row is made again from the cached results; no tool runs.
const ROW_VERSION: u64 = 2;

/// One writer at a time for .findings/.
static FINDINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One tool call: the tool, its arguments other than the file, and its result.
struct ToolRun {
    tool: &'static str,
    axis: Option<String>,
    start_us: Option<u64>,
    end_us: Option<u64>,
    result: Value,
}

impl ToolRun {
    fn args(&self) -> Value {
        tool_args(self.axis.as_deref(), self.start_us, self.end_us)
    }
}

fn tool_args(axis: Option<&str>, start_us: Option<u64>, end_us: Option<u64>) -> Value {
    let mut args = serde_json::Map::new();
    if let Some(axis) = axis {
        args.insert("axis".into(), json!(axis));
    }
    if let Some(us) = start_us {
        args.insert("start_us".into(), json!(us));
    }
    if let Some(us) = end_us {
        args.insert("end_us".into(), json!(us));
    }
    Value::Object(args)
}

/// The cache key of one call: the tool and its arguments other than the file.
fn tool_key(tool: &str, axis: Option<&str>, start_us: Option<u64>, end_us: Option<u64>) -> String {
    let axis = axis.map(str::to_ascii_lowercase).unwrap_or_default();
    let num = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_default();
    format!("{tool}|{axis}|{}|{}", num(start_us), num(end_us))
}

/// True when the log holds a gyro batch (ISBH/ISBD) or raw IMU (GYR), the inputs filter review reads.
fn has_gyro_batch(bytes: &[u8]) -> bool {
    let formats = parse_formats(bytes);
    let mut seen = false;
    let mut incomplete = false;
    walk_only(bytes, &formats, &["ISBH", "GYR"], |_, _, _| seen = true, &mut incomplete);
    seen
}

/// A call that was not made, with the reason. It is listed with the calls and is not cached.
fn skipped(reason: &str) -> Value {
    json!({ "ok": false, "skipped": true, "error": reason })
}

/// Runs the local log tools on one log: audit, filter review (with a gyro batch), motor balance,
/// MAGFit with its defaults (with compass records), PID review per axis, and PID review bounded to
/// each System ID run on that run's axis.
fn run_tools(bytes: &[u8]) -> Vec<ToolRun> {
    let mut runs = Vec::new();
    let run = |tool, axis: Option<&str>, start_us, end_us, result| ToolRun { tool, axis: axis.map(str::to_string), start_us, end_us, result };
    runs.push(run("log_audit", None, None, None, audit_bytes(bytes)));
    let filter = if has_gyro_batch(bytes) {
        filter_review_bytes(bytes, None, None)
    } else {
        skipped("The log has no gyro batch (ISBH, ISBD) or raw IMU (GYR). Gyro batch logging is set by INS_LOG_BAT_MASK and INS_LOG_BAT_OPT, raw IMU logging by INS_RAW_LOG_OPT; param_doc says what each does on this firmware.")
    };
    runs.push(run("log_filter_review", None, None, None, filter));
    runs.push(run("log_motor_balance", None, None, None, motor_balance_bytes(bytes, None, None)));
    let magfit = if parse_formats(bytes).values().any(|fmt| fmt.name == "MAG") {
        magfit_bytes(bytes, 1, "iron", "none", true, None, None, None, None)
    } else {
        skipped("The log has no MAG records.")
    };
    runs.push(run("log_magfit", None, None, None, magfit));
    let Some(scan) = pid_scan(bytes, None, None) else {
        return runs;
    };
    let mut sid_runs = Vec::new();
    for (axis, _) in pid_axes(&scan) {
        let result = pid_review_scan(&scan, Some(axis));
        if sid_runs.is_empty() {
            sid_runs = result["system_id_runs"].as_array().cloned().unwrap_or_default();
        }
        runs.push(run("log_pid_review", Some(axis), None, None, result));
    }
    drop(scan);
    for sid in sid_runs {
        let Some(axis) = sid["axis"].as_str().filter(|a| matches!(*a, "roll" | "pitch" | "yaw")) else { continue };
        let Some(start) = sid["start_us"].as_u64() else { continue };
        let end = sid["end_us"].as_u64();
        let Some(bounded) = pid_scan(bytes, Some(start), end) else { continue };
        runs.push(run("log_pid_review", Some(axis), Some(start), end, pid_review_scan(&bounded, Some(axis))));
    }
    runs
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn num_text(v: &Value) -> String {
    match v.as_f64() {
        Some(n) if n.fract() == 0.0 => format!("{n:.0}"),
        Some(n) => format!("{}", (n * 10000.0).round() / 10000.0),
        None => "—".into(),
    }
}

/// "NAME from → to", or "NAME → to" when the result does not carry the current value.
fn change_text(change: &Value) -> String {
    let name = change["name"].as_str().unwrap_or("");
    if change["from"].is_null() {
        format!("{name} → {}", num_text(&change["to"]))
    } else {
        format!("{name} {} → {}", num_text(&change["from"]), num_text(&change["to"]))
    }
}

/// Release series behind the latest stable from which the log's firmware is a finding.
const OLD_FIRMWARE_SERIES: u64 = 2;

/// One finding: its sentences (`say`), the same as one text for the assistant, and the numbers behind them.
fn finding(run: &ToolRun, severity: &str, kind: &str, says: Vec<Value>, values: Value) -> Value {
    json!({
        "tool": run.tool,
        "severity": severity,
        "kind": kind,
        "text": says.iter().map(say_text).collect::<Vec<_>>().join(" "),
        "say": says,
        "values": values,
        "args": run.args(),
    })
}

/// The findings of one tool call, taken from the tool's own numbers and its own rules. The PID reviews of a log are
/// read together, in `pid_findings`.
fn findings_of(run: &ToolRun) -> Vec<Value> {
    let res = &run.result;
    if res["ok"].as_bool() != Some(true) {
        return Vec::new();
    }
    match run.tool {
        "log_audit" => {
            let mut out: Vec<Value> = res["verdict"]["issues"].as_array().into_iter().flatten().map(|issue| {
                finding(run, issue["severity"].as_str().unwrap_or("warning"), "audit_issue", vec![issue["say"].clone()], json!({ "category": issue["category"] }))
            }).collect();
            let age = &res["hardware"]["firmware_age"];
            if let Some(behind) = age["series_behind"].as_u64().filter(|n| *n >= OLD_FIRMWARE_SERIES) {
                let text = say("firmware.age", json!({ "version": age["version"].as_str().unwrap_or("?"), "n": behind, "stable": age["latest_stable"].as_str().unwrap_or("?") }));
                out.push(finding(run, "info", "firmware_age", vec![text], age.clone()));
            }
            out
        }
        "log_filter_review" => {
            let changes = proposed_changes(res);
            if changes.is_empty() {
                return Vec::new();
            }
            let list: Vec<String> = changes.iter().map(change_text).collect();
            let peak = num_text(&res["primary_peak_hz"]);
            let noise = if res["tracked_notch_hz"].is_null() {
                say("filter.peak", json!({ "hz": peak }))
            } else {
                say("filter.peak_notch", json!({ "hz": peak, "notch": num_text(&res["tracked_notch_hz"]) }))
            };
            // A better setting is not a fault of this one: the same noise with less delay.
            let sim = &res["simulation"];
            let gain = say("filter.gain", json!({
                "from": num_text(&sim["current_phase_delay_ms"]), "to": num_text(&sim["proposed_phase_delay_ms"]),
                "off_from": num_text(&sim["current_attenuation_db"]), "off_to": num_text(&sim["proposed_attenuation_db"]),
            }));
            vec![finding(run, "info", "filter_proposal", vec![noise, say("filter.proposal", json!({ "changes": list })), gain], json!({
                "peak_hz": res["primary_peak_hz"],
                "tracked_notch_hz": res["tracked_notch_hz"],
                "changes": changes,
            }))]
        }
        "log_motor_balance" => {
            if res["issues"].as_array().is_none_or(|issues| issues.is_empty()) {
                return Vec::new();
            }
            let motors: Vec<Value> = res["motors"].as_array().into_iter().flatten()
                .map(|m| json!({ "motor": m["motor"], "diff_pct": m["diff_pct"] }))
                .collect();
            let list: Vec<String> = motors.iter().map(|m| format!("M{} {:+.1}%", m["motor"], m["diff_pct"].as_f64().unwrap_or(0.0))).collect();
            let b = &res["balance"];
            let mut says = vec![say("motors.output", json!({ "motors": list }))];
            let parts: Vec<Value> = [("cg_pitch_bias_pct", "motors.pitch"), ("cg_roll_bias_pct", "motors.roll"), ("yaw_twist_pct", "motors.yaw")].iter()
                .filter_map(|(key, id)| b[*key].as_f64().map(|v| say(id, json!({ "v": format!("{v:+.1}") }))))
                .collect();
            if !parts.is_empty() {
                says.push(say("motors.bias", json!({ "frame": res["frame"]["name"].as_str().unwrap_or(""), "parts": parts })));
            }
            vec![finding(run, "warning", "motor_balance", says, json!({
                "motors": motors,
                "cg_pitch_bias_pct": b["cg_pitch_bias_pct"],
                "cg_roll_bias_pct": b["cg_roll_bias_pct"],
                "yaw_twist_pct": b["yaw_twist_pct"],
            }))]
        }
        // MAGFit has two rules: the logged COMPASS_ORIENT against the best-fit rotation, and a field that follows the motors.
        "log_magfit" => {
            let o = &res["orientation"];
            if o["matches"].as_bool() != Some(false) {
                return motor_field_finding(run).into_iter().collect();
            }
            let text = say("magfit.orientation", json!({
                "logged": o["logged"].as_str().unwrap_or("?"), "best": o["best_fit"].as_str().unwrap_or("?"), "ratio": num_text(&o["cost_ratio"]),
            }));
            vec![finding(run, "warning", "magfit_orientation", vec![text], json!({
                "logged": o["logged"],
                "best_fit": o["best_fit"],
                "cost_ratio": o["cost_ratio"],
            }))]
        }
        _ => Vec::new(),
    }
}

/// The compass field follows the motors: with their current or throttle in the fit, offsets leave far less than without,
/// and far less than the calibration in use leaves. Read on the offsets, which have no iron matrix to hide it in.
fn motor_field_finding(run: &ToolRun) -> Option<Value> {
    const LEFT_SHARE: f64 = 0.7;
    const LEAST_GAIN_MGAUSS: f64 = 20.0;
    let res = &run.result;
    let offsets = |motor: &str| {
        res["fits"].as_array()?.iter().find(|fit| fit["fit_type"] == "offsets" && fit["motor_comp"] == motor)?["error_mgauss"].as_f64()
    };
    let (current, throttle) = (offsets("current"), offsets("throttle"));
    // The two go together in flight. The current is the closer measure of what makes the field, so it wins a draw.
    let (motor, with) = match (current, throttle) {
        (Some(amps), Some(out)) if out < amps * 0.95 => ("throttle", out),
        (Some(amps), _) => ("current", amps),
        (None, Some(out)) => ("throttle", out),
        (None, None) => return None,
    };
    let without = offsets("none")?;
    let in_use = res["orig_error_mgauss"].as_f64()?;
    let least = without.min(in_use);
    if with > least * LEFT_SHARE || least - with < LEAST_GAIN_MGAUSS {
        return None;
    }
    let key = if motor == "current" { "magfit.motor_current" } else { "magfit.motor_throttle" };
    let text = say(key, json!({ "n": num_text(&res["compass"]), "with": num_text(&json!(with)), "without": num_text(&json!(without)) }));
    Some(finding(run, "warning", "magfit_motor_field", vec![text], json!({
        "motor_comp": motor,
        "offsets_error_mgauss": without,
        "offsets_error_with_motor_mgauss": with,
        "orig_error_mgauss": in_use,
    })))
}

/// The review that tells how a loop answered: a System ID run comes after the review of the whole flight, so a run
/// that measured the loop wins. None when none of them measured it.
fn pid_measured<'a>(reviews: &[&'a Value]) -> Option<&'a Value> {
    reviews.iter().rev().find(|review| review["pace"].is_string()).copied()
}

/// The loops a log may hold: three of an aircraft, two of a rover.
const LOOP_NAMES: [&str; 5] = ["roll", "pitch", "yaw", "steering", "speed"];

/// One finding per axis at most, from all the reviews of that axis: the response that was measured, when it is not
/// sound, a feed-forward of a rover's loop that is far off, a rover that turns against its steering, and a steady
/// oscillation. A response that was not
/// established is not a finding: it says nothing of the tune.
fn pid_findings(runs: &[ToolRun]) -> Vec<Value> {
    LOOP_NAMES.iter().filter_map(|axis| {
        let of_axis: Vec<&ToolRun> = runs.iter()
            .filter(|run| run.tool == "log_pid_review" && run.axis.as_deref() == Some(*axis) && run.result["ok"] == true)
            .collect();
        let reviews: Vec<&Value> = of_axis.iter().map(|run| &run.result).collect();
        let measured = pid_measured(&reviews).filter(|review| review["pace"] != "sound");
        let wave = reviews.iter().find(|review| review["key_intervals"]["oscillation_event"].is_object()).copied();
        let off = reviews.iter().find(|review| review["feed_forward"]["far"] == true || review["feed_forward"]["against"] == true).copied();
        let against = off.is_some_and(|review| review["feed_forward"]["against"] == true);
        let limit = reviews.iter().find(|review| review["feed_forward"]["at_limit"].is_object()).copied();
        let shown = measured.or(off).or(wave).or(limit)?;
        let run = of_axis.iter().find(|run| std::ptr::eq(&run.result, shown))?;
        // The sentences of both, when the response and the oscillation come from different reviews.
        let mut of_both = shown.clone();
        if measured.is_none() {
            of_both["pace"] = Value::Null;
        }
        if let Some(wave) = wave {
            of_both["key_intervals"] = wave["key_intervals"].clone();
        }
        if let Some(off) = off {
            of_both["feed_forward"] = off["feed_forward"].clone();
        }
        let m = &shown["metrics"];
        // A loop whose I term made up for the feed-forward still reached what was asked.
        let reached = off.is_some_and(|review| {
            let ff = &review["feed_forward"];
            ff["actual_mean"].as_f64().zip(ff["target_mean"].as_f64()).is_some_and(|(act, tar)| (act - tar).abs() <= 0.1 * tar.abs())
        });
        let only_limit = measured.or(off).or(wave).is_none();
        let mild = only_limit || wave.is_none() && !against && if measured.is_some() { measured.is_some_and(|review| review["pace"] == "slow") } else { reached };
        Some(finding(run, if mild { "info" } else { "warning" }, if against { "steering_against" } else if measured.is_some() { "pid_response" } else if off.is_some() { "pid_feed_forward" } else if only_limit { "drive_limit" } else { "pid_oscillation" }, pid_says(&of_both), json!({
            "axis": axis,
            "pace": of_both["pace"],
            "overshoot_pct": m["overshoot_pct"],
            "phase_margin_deg": m["phase_margin_deg"],
            "gain_margin_db": m["gain_margin_db"],
            "feed_forward": off.map(|review| &review["feed_forward"]),
            "oscillation_hz": wave.map(|review| &review["key_intervals"]["oscillation_event"]["frequency_hz"]),
            "changes": proposed_changes(shown),
            "predicted": shown["predicted"],
        })))
    }).collect()
}

/// Findings and the calls made, for one log's bytes. Returns the cache document.
fn findings_document(bytes: &[u8]) -> Value {
    let mut runs = run_tools(bytes);
    let mut findings: Vec<Value> = runs.iter().flat_map(findings_of).collect();
    findings.extend(pid_findings(&runs));
    for run in runs.iter_mut().filter(|run| run.tool == "log_audit") {
        run.result = audit_for_reading(run.result.take());
    }
    let calls: Vec<Value> = runs.iter().map(|run| {
        let mut call = json!({ "tool": run.tool, "args": run.args(), "ok": run.result["ok"].as_bool() == Some(true) });
        if let Some(error) = run.result["error"].as_str() {
            call["error"] = json!(error);
        }
        if run.result["skipped"].as_bool() == Some(true) {
            call["skipped"] = json!(true);
        }
        call
    }).collect();
    let mut results = serde_json::Map::new();
    // A call that was not made has no result: the assistant's own call of that tool runs it.
    for run in runs.into_iter().filter(|run| run.result["skipped"].as_bool() != Some(true)) {
        results.insert(tool_key(run.tool, run.axis.as_deref(), run.start_us, run.end_us), run.result);
    }
    json!({ "version": FINDINGS_VERSION, "findings": findings, "calls": calls, "results": results })
}

/// How each rate loop answered its target in the flight, from the PID reviews this app made of the log.
/// `zone` is that of the flight score, by the damping of a loop that overshoots so. `gains` is how the loop's gains
/// are named: the answer holds until one of them changes. An axis with no measured answer says `why` instead.
fn responses(calls: &Value, results: &Value) -> Vec<Value> {
    LOOP_NAMES.iter().filter_map(|axis| {
        let axis = *axis;
        let row = PID_AXES.iter().find(|row| row.0 == axis);
        let reviews: Vec<&Value> = calls.as_array().into_iter().flatten()
            .filter(|call| call["tool"] == "log_pid_review" && call["args"]["axis"] == axis)
            .filter_map(|call| results.get(tool_key("log_pid_review", Some(axis), call["args"]["start_us"].as_u64(), call["args"]["end_us"].as_u64())))
            .filter(|review| review["ok"] == true)
            .collect();
        let review = pid_measured(&reviews).or(reviews.first().copied())?;
        let gains = match (row, review["controller"].as_str()) {
            (None, _) => if axis == "speed" { "ATC_SPEED_" } else { "ATC_STR_RAT_" }.to_string(),
            // The gains the review read: ArduPlane up to 4.0 has other names.
            (Some(row), Some("fixed wing")) => review["current_params"].as_object().into_iter().flatten()
                .find_map(|(name, _)| WING_GAINS_OLD.iter().find(|old| name.starts_with(**old)).map(|old| old.to_string()))
                .unwrap_or_else(|| row.7.to_string()),
            (Some(row), Some("quadplane VTOL")) => format!("Q_A_RAT_{}_", row.3),
            (Some(row), _) => format!("ATC_RAT_{}_", row.3),
        };
        if review["pace"].is_null() {
            // A rover's loop with a wrong feed-forward has no step response, and its turns still say how far it gets.
            let ff = &review["feed_forward"];
            let reach = ff["actual_mean"].as_f64().zip(ff["target_mean"].as_f64()).filter(|(_, tar)| *tar > 0.0).map(|(act, tar)| act / tar);
            if let Some(reach) = reach.filter(|reach| ff["far"] == true && (reach - 1.0).abs() > 0.1) {
                let zone = if (reach - 1.0).abs() > 0.2 { "bad" } else { "fair" };
                return Some(json!({ "axis": axis, "gains": gains, "pace": "short", "zone": zone, "reach_pct": (reach * 100.0).round() }));
            }
            return Some(json!({ "axis": axis, "gains": gains, "pace": null, "why": review["unmeasured"] }));
        }
        let m = &review["metrics"];
        let score = damping(m["overshoot_pct"].as_f64().unwrap_or(0.0) / 100.0) * 100.0;
        let zone = if score < ZONE_BAD { "bad" } else if score < ZONE_GOOD || review["pace"] == "slow" { "fair" } else { "good" };
        Some(json!({ "axis": axis, "gains": gains, "pace": review["pace"], "zone": zone, "rise_ms": m["rise_time_ms"], "overshoot_pct": m["overshoot_pct"] }))
    }).collect()
}

fn findings_dir() -> PathBuf {
    logs_root().join(".findings")
}

fn read_findings_file(hash: &str) -> Option<Value> {
    if !is_hex16(hash) {
        return None;
    }
    let raw = fs::read(findings_dir().join(format!("{hash}.json"))).ok()?;
    let doc: Value = serde_json::from_slice(&raw).ok()?;
    (doc["version"].as_u64() == Some(FINDINGS_VERSION)).then_some(doc)
}

fn write_findings_file(hash: &str, doc: &Value) {
    let _ = fs::create_dir_all(findings_dir());
    let path = findings_dir().join(format!("{hash}.json"));
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, doc.to_string()).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

/// The findings, the calls and the response of a log, without the full results: what a /logs/local row carries.
/// Kept in its own small file, so the list does not parse every cached result.
fn findings_summary(hash: &str) -> Value {
    if !is_hex16(hash) {
        return Value::Null;
    }
    fs::read(findings_dir().join(format!("{hash}.row.json")))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .filter(|row| row["version"].as_u64() == Some(FINDINGS_VERSION) && row["row"].as_u64() == Some(ROW_VERSION) && row["findings"].is_array())
        .map(|row| json!({ "findings": row["findings"], "calls": row["calls"], "response": row["response"] }))
        .unwrap_or(Value::Null)
}

fn write_findings_row(hash: &str, doc: &Value) {
    let row = json!({
        "version": FINDINGS_VERSION,
        "row": ROW_VERSION,
        "findings": doc["findings"],
        "calls": doc["calls"],
        "response": responses(&doc["calls"], &doc["results"]),
    });
    let path = findings_dir().join(format!("{hash}.row.json"));
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, row.to_string()).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

/// Runs the tools on one stored log and caches the document under its hash. False when the log
/// could not be read.
fn analyze_log(id: &str) -> bool {
    let Ok(path) = resolve(id) else { return false };
    let Ok(bytes) = fs::read(&path) else { return false };
    // The key the Logs table reads the row by (the hash in the stored name, or of the bytes).
    let hash = stored_hash(id).unwrap_or_else(|| {
        let mut digest = Sha256::new();
        digest.update(&bytes);
        hex_prefix(&digest.finalize())
    });
    if let Some(doc) = read_findings_file(&hash).filter(|doc| doc["findings"].is_array()) {
        if findings_summary(&hash).is_null() {
            write_findings_row(&hash, &doc);
        }
        return true;
    }
    let doc = findings_document(&bytes);
    drop(bytes);
    let _guard = FINDINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Keep results the assistant cached meanwhile; the tools' own runs replace the same keys.
    let mut merged = read_findings_file(&hash).unwrap_or_else(|| json!({ "version": FINDINGS_VERSION, "results": {} }));
    if let (Some(into), Some(from)) = (merged["results"].as_object_mut(), doc["results"].as_object()) {
        for (key, value) in from {
            into.insert(key.clone(), value.clone());
        }
    }
    merged["findings"] = doc["findings"].clone();
    merged["calls"] = doc["calls"].clone();
    write_findings_file(&hash, &merged);
    write_findings_row(&hash, &doc);
    true
}

/// Logs the tools could not read in this session: not queued again until the app restarts.
static FINDINGS_FAILED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The background queue: one worker, one log at a time.
struct FindingsQueue {
    pending: std::collections::VecDeque<String>,
    running: Option<String>,
    worker: bool,
}

static FINDINGS_QUEUE: std::sync::Mutex<FindingsQueue> = std::sync::Mutex::new(FindingsQueue {
    pending: std::collections::VecDeque::new(),
    running: None,
    worker: false,
});

/// Queues a stored log for the findings run. A log already queued or running is not queued again.
pub fn queue_findings(id: &str) {
    if id.is_empty() || id.starts_with("cloud:") {
        return;
    }
    if FINDINGS_FAILED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|f| f == id) {
        return;
    }
    let mut queue = FINDINGS_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if queue.running.as_deref() == Some(id) || queue.pending.iter().any(|q| q == id) {
        return;
    }
    queue.pending.push_back(id.to_string());
    if !queue.worker {
        queue.worker = true;
        let spawned = std::thread::Builder::new().name("log-findings".into()).spawn(findings_worker);
        if spawned.is_err() {
            queue.worker = false;
        }
    }
}

fn findings_worker() {
    loop {
        let id = {
            let mut queue = FINDINGS_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            match queue.pending.pop_front() {
                Some(id) => {
                    queue.running = Some(id.clone());
                    id
                }
                None => {
                    queue.running = None;
                    queue.worker = false;
                    return;
                }
            }
        };
        // A log the tools cannot read, or a panic in one tool, leaves that log without findings; the worker goes on.
        if !std::panic::catch_unwind(|| analyze_log(&id)).unwrap_or(false) {
            FINDINGS_FAILED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
        }
    }
}

/// True while the log waits in the queue or is being analyzed.
fn findings_pending(id: &str) -> bool {
    let queue = FINDINGS_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    queue.running.as_deref() == Some(id) || queue.pending.iter().any(|q| q == id)
}

/// The content hash of a stored log id, as the Logs table keys it.
fn stored_hash(id: &str) -> Option<String> {
    if id.starts_with("cloud:") {
        return id.strip_prefix("cloud:").filter(|h| is_hex16(h)).map(str::to_ascii_lowercase);
    }
    let facts = read_facts();
    content_hash(id, facts.get(id).unwrap_or(&Value::Null))
}

/// A cached result of one log tool call on this file, or the result of `compute`, which is then
/// cached. Only a result with ok true is kept.
pub fn cached_tool(
    file: &str,
    tool: &str,
    axis: Option<&str>,
    start_us: Option<u64>,
    end_us: Option<u64>,
    compute: impl FnOnce() -> Value,
) -> Value {
    let Some(hash) = stored_hash(file) else {
        return compute();
    };
    let key = tool_key(tool, axis, start_us, end_us);
    if let Some(hit) = read_findings_file(&hash).and_then(|doc| doc["results"].get(&key).cloned()) {
        return hit;
    }
    let value = compute();
    if value["ok"].as_bool() == Some(true) {
        let _guard = FINDINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut doc = read_findings_file(&hash).unwrap_or_else(|| json!({ "version": FINDINGS_VERSION, "results": {} }));
        if !doc["results"].is_object() {
            doc["results"] = json!({});
        }
        doc["results"][key.as_str()] = value.clone();
        write_findings_file(&hash, &doc);
    }
    value
}

/// The row fields for /logs/local: `findings` (null until the run is done) and `findings_pending`.
/// A scanned log without findings is queued.
fn findings_row(id: &str, hash: Option<&str>, scanned: bool) -> (Value, bool) {
    let summary = hash.map(findings_summary).unwrap_or(Value::Null);
    if summary.is_null() && scanned && !id.starts_with("cloud:") {
        queue_findings(id);
    }
    let pending = summary.is_null() && findings_pending(id);
    (summary, pending)
}

/// The fields of a tool's result that the assistant's context carries: its numbers, without the
/// chart, the curve samples and the note.
fn result_digest(tool: &str, res: &Value) -> Value {
    if res["ok"].as_bool() != Some(true) {
        return json!({ "ok": false, "skipped": res["skipped"], "error": res["error"], "not_measured": res["not_measured"] });
    }
    let keys: &[&str] = match tool {
        "log_audit" => &["health", "vibrations", "power", "navigation", "motors", "flight", "modes", "verdict"],
        "log_filter_review" => &["sample_rate_hz", "primary_peak_hz", "tracked_notch_hz", "motor_hz", "motor_spread_hz", "estimated_hover_throttle", "driving_throttle", "harmonics", "current_params", "proposed_params", "simulation", "measured_post_filter", "needs_update"],
        "log_motor_balance" => &["hover_interval", "motors_count", "overall_avg_pwm", "motors", "balance", "issues"],
        "log_magfit" => &["compass", "fit_type", "motor_comp", "samples", "coverage_pct", "orig_error_mgauss", "fit_error_mgauss", "reduction_pct", "orientation", "params", "within_limits", "outside_limits", "fits", "coordinates", "analyzed_interval"],
        "log_pid_review" => &["axis", "controller", "source", "reference", "sample_hz", "idle_s", "logging", "system_id_runs", "windows", "windows_total", "not_measured", "measured_to_hz", "step_response_unavailable", "metrics", "margins_unavailable", "pace", "unmeasured", "feed_forward", "current_params", "proposed_params", "predicted", "diagnosis", "key_intervals"],
        _ => &[],
    };
    let mut out = serde_json::Map::new();
    for key in keys {
        if let Some(value) = res.get(*key).filter(|v| !v.is_null()) {
            out.insert((*key).to_string(), value.clone());
        }
    }
    if tool == "log_audit" {
        // The lane switch list can be long; its length is in verdict and navigation counts.
        if let Some(nav) = out.get_mut("navigation").and_then(Value::as_object_mut) {
            if let Some(n) = nav.get("ekf_lane_switches").and_then(Value::as_array).map(Vec::len) {
                nav.insert("ekf_lane_switches".into(), json!(n));
            }
        }
    }
    Value::Object(out)
}

/// The cached tool results of a log, as text for the assistant's context: each call with its
/// arguments and its numbers, the findings, and each tool's note once. A log that is not stored on
/// this computer, or that the tools cannot read, has none. Runs the tools when they have not run.
/// The proposed values that differ from the logged ones. A review proposes the values it keeps
/// too, so a value equal to `current_params` is not a change.
fn proposed_changes(res: &Value) -> Vec<Value> {
    let current = &res["current_params"];
    res["proposed_params"].as_object().into_iter().flatten().filter_map(|(name, to)| {
        let from = current.get(name).cloned().unwrap_or(Value::Null);
        let same = match (from.as_f64(), to.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() <= 1e-6 * a.abs().max(1.0),
            _ => from == *to,
        };
        (!same).then(|| json!({ "name": name, "from": from, "to": to }))
    }).collect()
}

pub fn findings_context(id: &str) -> Option<String> {
    let mut body = findings_detail(id, true)?;
    // `say` is the finding's text once more, in parts for the app to translate.
    for finding in body["findings"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        finding.remove("say");
    }
    // A tool's note goes with its first call.
    let mut notes = std::mem::take(&mut body["notes"]);
    if let Some(body) = body.as_object_mut() {
        body.remove("notes");
    }
    for call in body["calls"].as_array_mut().into_iter().flatten() {
        let tool = call["tool"].as_str().unwrap_or("").to_string();
        if let Some(note) = notes.as_object_mut().and_then(|notes| notes.remove(&tool)) {
            call["note"] = note;
        }
    }
    Some(format!(
        "ArduLoops ran the local log tools on this file when it was stored. calls lists each call with its arguments and the numbers it returned; the chart and curve samples are left out. Calls without start_us and end_us cover the whole file and do not isolate a single phase or brief event such as takeoff or landing; inspect that interval with log_inspect and log_query or log_compute when the question is about a specific moment. The same call with the same arguments returns the full cached result. A call with skipped true was not made, and error says why. log_magfit ran with its defaults: compass 1, fit_type iron, motor_comp none. findings lists the rules those results fired, in the tools' own words and numbers; an empty list means none fired. current_params in a result are the logged settings that tool read. proposed_params is what that tool proposes from a measurement: a value equal to current_params is one the measurement supports, and an empty proposed_params means that the tool has no proposal; that result says why. The note lines under the first call of a tool are that tool's own reading of its fields.\n{}",
        crate::outline::outline(&body, &mut Default::default())
    ))
}

/// The findings of a stored log with each call's numbers (`result_digest`), for the assistant's
/// context and the Logs tab's findings window. `analyze` runs the tools when they have not run.
pub fn findings_detail(id: &str, analyze: bool) -> Option<Value> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let hash = stored_hash(id)?;
    let mut doc = read_findings_file(&hash).filter(|doc| doc["findings"].is_array());
    if analyze && doc.is_none() && !id.starts_with("cloud:") && resolve(id).is_ok() {
        analyze_log(id);
        doc = read_findings_file(&hash).filter(|doc| doc["findings"].is_array());
    }
    let doc = doc?;
    let results = doc["results"].as_object()?;
    let mut notes = serde_json::Map::new();
    let calls: Vec<Value> = doc["calls"].as_array().into_iter().flatten().map(|call| {
        let tool = call["tool"].as_str().unwrap_or("");
        let args = &call["args"];
        let key = tool_key(tool, args["axis"].as_str(), args["start_us"].as_u64(), args["end_us"].as_u64());
        let res = results.get(&key).cloned().unwrap_or_else(|| json!({ "ok": false, "skipped": call["skipped"], "error": call["error"] }));
        if let Some(note) = res["note"].as_str() {
            notes.entry(tool.to_string()).or_insert_with(|| json!(note));
        }
        let mut shown = args.clone();
        shown["file"] = json!(id);
        json!({ "tool": tool, "args": shown, "result": result_digest(tool, &res) })
    }).collect();
    let findings: Vec<Value> = doc["findings"].as_array().into_iter().flatten().map(|f| json!({
        "tool": f["tool"],
        "severity": f["severity"],
        "text": f["text"],
        "say": f["say"],
        "args": f["args"],
    })).collect();
    Some(json!({ "file": id, "findings": findings, "calls": calls, "notes": notes }))
}

#[cfg(test)]
mod findings_tests {
    use super::*;

    fn sitl(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dflog/testdata/sitl").join(format!("{name}.bin"));
        std::fs::read(&path).unwrap()
    }

    #[test]
    fn old_firmware_is_a_finding_from_two_series_behind() {
        let audit = |behind: u64| ToolRun {
            tool: "log_audit",
            axis: None,
            start_us: None,
            end_us: None,
            result: json!({ "ok": true, "verdict": { "issues": [] }, "hardware": { "firmware_age": {
                "version": "4.4.4", "latest_stable": "4.7.3", "series_behind": behind,
            } } }),
        };
        let found = findings_of(&audit(3));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["severity"], json!("info"));
        assert_eq!(found[0]["kind"], json!("firmware_age"));
        assert!(found[0]["text"].as_str().unwrap().contains("4.4.4, 3 release series behind the latest stable 4.7.3"), "{}", found[0]);
        assert!(findings_of(&audit(1)).is_empty());
    }

    fn kinds(doc: &Value) -> Vec<(String, String)> {
        doc["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap().to_string(), f["values"]["category"].as_str().unwrap_or("").to_string())).collect()
    }

    fn has(doc: &Value, kind: &str, category: &str) -> bool {
        kinds(doc).iter().any(|(k, c)| k == kind && (category.is_empty() || c == category))
    }

    #[test]
    fn a_kept_value_is_not_a_change() {
        let res = json!({
            "current_params": { "ATC_RAT_RLL_P": 0.135, "ATC_RAT_RLL_I": 0.135 },
            "proposed_params": { "ATC_RAT_RLL_P": 0.1620000000001, "ATC_RAT_RLL_I": 0.135 },
        });
        let changes = proposed_changes(&res);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0]["name"], json!("ATC_RAT_RLL_P"));
        let kept = json!({ "current_params": { "INS_GYRO_FILTER": 20 }, "proposed_params": { "INS_GYRO_FILTER": 20.0 } });
        assert!(proposed_changes(&kept).is_empty());
    }

    #[test]
    fn healthy_flight_has_no_findings() {
        let doc = findings_document(&sitl("healthy"));
        assert_eq!(doc["findings"], json!([]), "{}", doc["findings"]);
        // Every tool ran, and each result is cached under the key the assistant's call uses.
        let tools: Vec<&str> = doc["calls"].as_array().unwrap().iter().map(|c| c["tool"].as_str().unwrap()).collect();
        for tool in ["log_audit", "log_filter_review", "log_motor_balance"] {
            assert!(tools.contains(&tool), "{tools:?}");
        }
        assert_eq!(tools.iter().filter(|t| **t == "log_pid_review").count(), 3, "{tools:?}");
        let results = doc["results"].as_object().unwrap();
        for key in [tool_key("log_audit", None, None, None), tool_key("log_filter_review", None, None, None), tool_key("log_motor_balance", None, None, None), tool_key("log_pid_review", Some("Roll"), None, None)] {
            assert!(results.contains_key(&key), "{key}: {:?}", results.keys().collect::<Vec<_>>());
        }
    }

    #[test]
    fn each_fault_log_shows_its_finding() {
        let notch = findings_document(&sitl("notch"));
        let filter = notch["findings"].as_array().unwrap().iter().find(|f| f["kind"] == json!("filter_proposal")).expect("filter finding");
        assert!(filter["values"]["changes"].as_array().unwrap().iter().any(|c| c["name"] == json!("INS_HNTCH_FREQ")), "{filter}");
        assert!(filter["text"].as_str().unwrap().contains("INS_HNTCH_FREQ 60 → "), "{filter}");
        assert_eq!(filter["say"][0]["id"], json!("filter.peak_notch"), "{filter}");

        assert!(has(&findings_document(&sitl("vibration")), "audit_issue", "vibration"));
        assert!(has(&findings_document(&sitl("ekf_lane")), "audit_issue", "ekf"));
        let gps = findings_document(&sitl("gps_loss"));
        assert!(has(&gps, "audit_issue", "ekf") && has(&gps, "audit_issue", "gps"), "{:?}", kinds(&gps));
        let crash = findings_document(&sitl("crash"));
        let lost = crash["findings"].as_array().unwrap().iter().find(|f| f["values"]["category"] == json!("crash")).expect("crash finding");
        assert_eq!(lost["severity"], json!("critical"), "{lost}");
        // The assistant's copy of the audit has the sentence once.
        let audit = &crash["results"][tool_key("log_audit", None, None, None).as_str()];
        assert!(audit["verdict"]["issues"][0]["message"].is_string() && audit["verdict"]["issues"][0].get("say").is_none(), "{}", audit["verdict"]);

        // The PID finding carries the tool's margins, its proposal and what that is calculated to give.
        let pid = findings_document(&sitl("pid"));
        let tune = pid["findings"].as_array().unwrap().iter().find(|f| f["tool"] == json!("log_pid_review")).expect("pid finding");
        assert_eq!(tune["kind"], json!("pid_response"), "{tune}");
        assert!(tune["values"]["phase_margin_deg"].is_number() && tune["args"]["axis"].is_string(), "{tune}");
        assert!(!tune["values"]["changes"].as_array().unwrap().is_empty(), "{tune}");
        assert!(tune["values"]["predicted"]["overshoot_pct"].as_f64() < tune["values"]["overshoot_pct"].as_f64(), "{tune}");
    }

    #[test]
    fn one_pid_finding_per_axis_from_the_review_that_measured_it() {
        let run = |axis: &str, start: Option<u64>, result: Value| ToolRun { tool: "log_pid_review", axis: Some(axis.into()), start_us: start, end_us: start.map(|s| s + 10), result };
        let wave = json!({ "oscillation_event": { "start_us": 1_000_000, "end_us": 9_000_000, "frequency_hz": 14.1, "swing_deg_s": 22.0, "sample_hz": 100.0, "alias_hz": 85.9 } });
        let runs = vec![
            // The whole flight did not settle on an answer; its overshoot is no finding.
            run("roll", None, json!({ "ok": true, "axis": "roll", "pace": null, "metrics": { "overshoot_pct": 70.0 }, "key_intervals": {} })),
            run("pitch", None, json!({ "ok": true, "axis": "pitch", "pace": null, "metrics": { "overshoot_pct": 70.0 }, "key_intervals": wave })),
            run("yaw", None, json!({ "ok": true, "axis": "yaw", "pace": "sound", "metrics": { "overshoot_pct": 3.0 }, "key_intervals": {} })),
            run("pitch", Some(5), json!({
                "ok": true, "axis": "pitch", "pace": "swings", "key_intervals": {},
                "metrics": { "overshoot_pct": 59.4, "phase_margin_deg": 22.2, "gain_margin_db": 3.1 },
                "current_params": { "ATC_RAT_PIT_P": 0.06, "ATC_RAT_PIT_D": 0.005 }, "proposed_params": { "ATC_RAT_PIT_D": 0.0035 },
                "predicted": { "overshoot_pct": 27.0, "rise_time_ms": 18.0, "reaches": false },
            })),
        ];
        let found = pid_findings(&runs);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["args"]["start_us"], json!(5), "{}", found[0]);
        assert_eq!(found[0]["kind"], json!("pid_response"));
        assert_eq!(found[0]["severity"], json!("warning"));
        let text = found[0]["text"].as_str().unwrap();
        for part in ["overshoots its target by 59%", "Phase margin 22°, gain margin 3.1 dB", "ATC_RAT_PIT_D 0.005 → 0.0035", "27%", "14.1 Hz", "85.9 Hz"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("70"), "{text}");
        // The app builds the same text from the sentences.
        assert_eq!(found[0]["say"].as_array().unwrap().iter().map(say_text).collect::<Vec<_>>().join(" "), text);
    }

    #[test]
    fn system_id_runs_are_reviewed_on_their_own_axis_and_interval() {
        let doc = findings_document(&sitl("sysid"));
        let bounded: Vec<&Value> = doc["calls"].as_array().unwrap().iter().filter(|c| c["args"]["start_us"].is_u64()).collect();
        assert_eq!(bounded.iter().map(|c| c["args"]["axis"].as_str().unwrap()).collect::<Vec<_>>(), ["roll", "pitch"], "{}", doc["calls"]);
        assert!(bounded.iter().all(|c| c["ok"] == json!(true) && c["args"]["end_us"].as_u64() > c["args"]["start_us"].as_u64()), "{}", doc["calls"]);
        // SITL's rate loops track cleanly in the chirps: no PID rule fires.
        assert!(!doc["findings"].as_array().unwrap().iter().any(|f| f["tool"] == json!("log_pid_review")), "{}", doc["findings"]);
    }

    #[test]
    fn magfit_runs_with_its_defaults_and_a_skipped_call_is_not_cached() {
        // MAGFit fits the offsets of magfit.bin; its orientation check matches, so no rule fires.
        let doc = findings_document(&sitl("magfit"));
        let call = doc["calls"].as_array().unwrap().iter().find(|c| c["tool"] == json!("log_magfit")).expect("magfit call");
        assert_eq!(call["ok"], json!(true), "{call}");
        let res = &doc["results"][tool_key("log_magfit", None, None, None).as_str()];
        assert!(res["fit_error_mgauss"].as_f64().unwrap() < res["orig_error_mgauss"].as_f64().unwrap(), "{res}");
        assert!(result_digest("log_magfit", res)["params"].is_object());
        assert!(!doc["findings"].as_array().unwrap().iter().any(|f| f["tool"] == json!("log_magfit")), "{}", doc["findings"]);
        // Without a gyro batch the filter review is listed as not made, and nothing is cached for it.
        let filter = doc["calls"].as_array().unwrap().iter().find(|c| c["tool"] == json!("log_filter_review")).unwrap();
        assert_eq!(filter["skipped"], json!(true), "{filter}");
        assert!(doc["results"].get(tool_key("log_filter_review", None, None, None)).is_none());
    }

    #[test]
    fn the_assistant_digest_keeps_the_numbers_and_drops_the_curves() {
        let doc = findings_document(&sitl("pid"));
        let res = &doc["results"][tool_key("log_pid_review", Some("pitch"), None, None).as_str()];
        let digest = result_digest("log_pid_review", res);
        assert!(digest["metrics"]["phase_margin_deg"].is_number(), "{digest}");
        assert!(digest.get("frequency_response").is_none() && digest.get("step_response").is_none() && digest.get("note").is_none(), "{digest}");
        assert!(digest.to_string().len() * 2 < res.to_string().len(), "{} vs {}", digest.to_string().len(), res.to_string().len());
    }

    #[test]
    #[ignore]
    fn findings_dump() {
        for name in ["healthy", "notch", "vibration", "ekf_lane", "gps_loss", "crash", "magfit", "motors", "pid", "sysid", "plane_pid"] {
            let doc = findings_document(&sitl(name));
            println!("== {name}\n{}\n{}",serde_json::to_string_pretty(&doc["findings"]).unwrap(), doc["calls"]);
        }
    }
}
