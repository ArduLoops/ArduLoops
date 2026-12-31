// The last minute of live numbers. A key is the MAVLink field that arrived,
// `MESSAGE.field`. The scope plots keep their own sample fields.

const LIVE_SPAN: f64 = 60.0;
const LIVE_CAP: usize = 5_000;
const POINT_CAP: usize = 24;

struct Point {
    t: f64,
    v: HashMap<String, f32>,
}

struct LiveBuf {
    points: Vec<Point>,
}

static BUF: Mutex<LiveBuf> = Mutex::new(LiveBuf { points: Vec::new() });

fn with_buf<R>(f: impl FnOnce(&mut LiveBuf) -> R) -> R {
    let mut guard = BUF.lock().unwrap_or_else(|err| err.into_inner());
    f(&mut guard)
}

fn note_live(sample: &mut Sample) {
    let v = live_numbers(sample);
    with_buf(|buf| buf.push_values(v, wall_time()));
}

fn absorb_message(nums: &mut HashMap<String, f64>, msg: &MavMessage) {
    flag_numbers(nums, msg);
    let Ok(value) = serde_json::to_value(msg) else { return };
    let Some(obj) = value.as_object() else { return };
    let Some(message) = obj.get("type").and_then(|v| v.as_str()) else { return };
    if message.starts_with("PARAM_") || message.starts_with("LOG_") || message == "FILE_TRANSFER_PROTOCOL" {
        return;
    }
    if message == "NAMED_VALUE_FLOAT" || message == "NAMED_VALUE_INT" {
        if let Some((name, n)) = named_script_value(obj) {
            nums.insert(format!("{message}.{name}"), n);
        }
        return;
    }
    let axis = obj.get("axis").and_then(|v| v.as_str()).and_then(|s| s.rsplit('_').next());
    for (key, item) in obj {
        if key == "type" || key == "axis" {
            continue;
        }
        // Short number arrays (ESC_TELEMETRY_1_TO_4 voltage and current, BATTERY_STATUS cell voltages) become
        // one entry per item: `voltage0`, `voltage1`…
        if let Some(list) = item.as_array() {
            if list.len() <= 16 {
                for (i, v) in list.iter().enumerate() {
                    if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                        nums.insert(format!("{message}.{key}{i}"), n);
                    }
                }
            }
            continue;
        }
        // Bitflag fields serialize as names ("A | B"); `flag_numbers` adds their numbers.
        let Some(n) = item.as_f64() else { continue };
        if !n.is_finite() {
            continue;
        }
        nums.insert(format!("{message}.{key}"), n);
        if let Some(axis) = axis {
            nums.insert(format!("{message}.{axis}.{key}"), n);
        }
    }
}

/// Bitflag fields as numbers, so flags such as SYS_STATUS health or EKF_STATUS_REPORT.flags
/// reach the UI. In JSON they are flag names, which the live numbers cannot hold.
fn flag_numbers(nums: &mut HashMap<String, f64>, msg: &MavMessage) {
    let mut put = |key: &str, bits: u64| {
        nums.insert(key.to_string(), bits as f64);
    };
    match msg {
        MavMessage::SYS_STATUS(v) => {
            put("SYS_STATUS.onboard_control_sensors_present", v.onboard_control_sensors_present.bits() as u64);
            put("SYS_STATUS.onboard_control_sensors_enabled", v.onboard_control_sensors_enabled.bits() as u64);
            put("SYS_STATUS.onboard_control_sensors_health", v.onboard_control_sensors_health.bits() as u64);
        }
        MavMessage::EKF_STATUS_REPORT(v) => put("EKF_STATUS_REPORT.flags", v.flags.bits() as u64),
        MavMessage::ESTIMATOR_STATUS(v) => put("ESTIMATOR_STATUS.flags", v.flags.bits() as u64),
        MavMessage::HEARTBEAT(v) => put("HEARTBEAT.base_mode", v.base_mode.bits() as u64),
        _ => {}
    }
}

fn live_numbers(sample: &Sample) -> HashMap<String, f32> {
    sample.live_nums.iter().filter(|(_, n)| n.is_finite()).map(|(key, n)| (key.clone(), *n as f32)).collect()
}

fn live_name(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split('.').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts.iter().all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        && parts[0].bytes().next().is_some_and(|b| b.is_ascii_uppercase())
}

pub fn live_meta(raw: &str) -> Option<(String, String, String)> {
    let raw = raw.trim();
    if !live_name(raw) {
        return None;
    }
    let label = named_label(raw).unwrap_or_else(|| raw.to_string());
    Some((raw.to_string(), label, mavlink_unit(raw).to_string()))
}

/// The unit the MAVLink definition gives `MESSAGE.field`, or "" when it gives none.
fn mavlink_unit(id: &str) -> &'static str {
    static UNITS: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let units = UNITS.get_or_init(|| serde_json::from_str(include_str!("mavlink_units.json")).unwrap_or_default());
    let Some((msg, field)) = id.split_once('.') else { return "" };
    // An array field arrives as one id per element (`rpm0`..`rpm3`); the definition names the array (`rpm`).
    units[msg][field].as_str()
        .or_else(|| units[msg][field.trim_end_matches(|ch: char| ch.is_ascii_digit())].as_str())
        .unwrap_or("")
}

fn named_script_value(obj: &serde_json::Map<String, serde_json::Value>) -> Option<(String, f64)> {
    let n = obj.get("value")?.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    let name = script_name(obj.get("name")?)?;
    Some((name, n))
}

fn script_name(item: &serde_json::Value) -> Option<String> {
    let raw = if let Some(text) = item.as_str() {
        text.as_bytes().to_vec()
    } else {
        let rows = item.as_array()?;
        rows.iter().filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok())).collect()
    };
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    let bytes = &raw[..end];
    if bytes.is_empty() || bytes.len() > 10 {
        return None;
    }
    if !bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}


fn named_label(raw: &str) -> Option<String> {
    let (msg, name) = raw.split_once('.')?;
    if msg != "NAMED_VALUE_FLOAT" && msg != "NAMED_VALUE_INT" {
        return None;
    }
    if name.is_empty() || name.contains('.') {
        return None;
    }
    Some(name.to_string())
}

pub fn live_catalog() -> serde_json::Value {
    with_buf(|buf| buf.catalog())
}

pub fn query_live(names: &[String], seconds: f64) -> serde_json::Value {
    with_buf(|buf| buf.query(names, seconds))
}

fn round_to(v: f64, places: f64) -> f64 {
    (v * places).round() / places
}

impl LiveBuf {
    fn push_values(&mut self, v: HashMap<String, f32>, t: f64) {
        self.trim(t);
        if let Some(last) = self.points.last_mut() {
            if t >= last.t && t - last.t < 0.02 {
                last.t = t;
                last.v = v;
                return;
            }
        }
        self.points.push(Point { t, v });
        if self.points.len() > LIVE_CAP {
            let drop_n = self.points.len() - LIVE_CAP;
            self.points.drain(0..drop_n);
        }
    }

    #[cfg(test)]
    fn push_at(&mut self, sample: &Sample, t: f64) {
        let v = live_numbers(sample);
        self.push_values(v, t);
    }

    fn trim(&mut self, now: f64) {
        let cut = now - LIVE_SPAN;
        let keep = self.points.iter().position(|p| p.t >= cut).unwrap_or(self.points.len());
        if keep > 0 {
            self.points.drain(0..keep);
        }
    }

    fn query(&mut self, names: &[String], seconds: f64) -> serde_json::Value {
        let now = wall_time();
        self.trim(now);
        let seconds = seconds.clamp(1.0, LIVE_SPAN);
        let start = now - seconds;
        let window: Vec<&Point> = self.points.iter().filter(|p| p.t >= start && p.t <= now).collect();
        let t0 = window.first().map(|p| p.t).unwrap_or(now);
        let mut lines = Vec::new();
        let mut absent = Vec::new();
        let mut missing = Vec::new();
        let mut seen = HashSet::new();
        for raw in names {
            let raw = raw.trim();
            if raw.is_empty() {
                missing.push("(not a name)".to_string());
                continue;
            }
            let Some((id, label, unit)) = live_meta(raw) else {
                missing.push(raw.to_string());
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let series: Vec<(f64, f64)> = window
                .iter()
                .filter_map(|p| p.v.get(&id).map(|y| (p.t, f64::from(*y))))
                .collect();
            if series.is_empty() {
                absent.push(serde_json::json!({ "id": id, "label": label }));
                continue;
            }
            let n = series.len();
            let latest = series[n - 1].1;
            let min = series.iter().map(|(_, y)| *y).fold(f64::INFINITY, f64::min);
            let max = series.iter().map(|(_, y)| *y).fold(f64::NEG_INFINITY, f64::max);
            let mean = series.iter().map(|(_, y)| *y).sum::<f64>() / n as f64;
            let mut line = serde_json::json!({
                "id": id,
                "n": n,
                "latest": round_to(latest, 10000.0),
            });
            if label != id {
                line["label"] = label.into();
            }
            if !unit.is_empty() {
                line["unit"] = unit.into();
            }
            // A value that did not move is its latest number; points would repeat it.
            if round_to(max, 10000.0) > round_to(min, 10000.0) {
                let drawn = downsample(&series, POINT_CAP);
                let points: Vec<serde_json::Value> = drawn
                    .iter()
                    .map(|(t, y)| serde_json::json!({ "t": round_to(t - t0, 1000.0), "y": round_to(*y, 10000.0) }))
                    .collect();
                line["min"] = round_to(min, 10000.0).into();
                line["max"] = round_to(max, 10000.0).into();
                line["mean"] = round_to(mean, 10000.0).into();
                line["points"] = points.into();
            } else {
                line["constant"] = true.into();
            }
            lines.push(line);
        }
        serde_json::json!({
            "ok": true,
            "seconds": seconds,
            "samples": window.len(),
            "lines": lines,
            "absent": absent,
            "missing": missing,
            "note": crate::outline::note!(
                "`unit`: the MAVLink definition's unit; a line without one has no unit there.",
                "`constant`: true means every sample in the window was latest.",
                "`points`: not every sample.",
                "`absent`: a known live field with no sample in the window.",
                "`missing`: this is not a live field.",
            ),
        })
    }

    fn catalog(&mut self) -> serde_json::Value {
        let now = wall_time();
        self.trim(now);
        let start = now - LIVE_SPAN;
        let mut ids = std::collections::BTreeSet::new();
        for point in &self.points {
            if point.t >= start && point.t <= now {
                ids.extend(point.v.keys().cloned());
            }
        }
        // Grouped by message: one key per message, each field once, with its unit when the definition gives one.
        // Numbered fields of one kind (`rpm0`..`rpm3`, `flight_custom_version0`..`7`) are one entry, `rpm0..3`.
        let mut grouped: std::collections::BTreeMap<String, Vec<(String, String, Option<u32>, String)>> = std::collections::BTreeMap::new();
        for id in ids {
            let Some((msg, field)) = id.split_once('.') else { continue };
            let digits = field.len() - field.trim_end_matches(|ch: char| ch.is_ascii_digit()).len();
            let (base, num) = if digits > 0 && digits < field.len() {
                (field[..field.len() - digits].to_string(), field[field.len() - digits..].parse::<u32>().ok())
            } else {
                (field.to_string(), None)
            };
            grouped.entry(msg.to_string()).or_default().push((base, mavlink_unit(&id).to_string(), num, field.to_string()));
        }
        let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        for (msg, items) in grouped {
            let mut out: Vec<String> = Vec::new();
            let mut done = std::collections::HashSet::new();
            for (base, unit, num, original) in &items {
                let name = match num {
                    None => base.clone(),
                    Some(n) => {
                        if !done.insert((base.clone(), unit.clone())) {
                            continue;
                        }
                        let nums: Vec<u32> = items.iter().filter(|(b, u, _, _)| b == base && u == unit).filter_map(|(_, _, k, _)| *k).collect();
                        let (lo, hi) = (*nums.iter().min().unwrap_or(n), *nums.iter().max().unwrap_or(n));
                        let originals: Vec<&str> = items.iter().filter(|(b, u, _, _)| b == base && u == unit).map(|(_, _, _, o)| o.as_str()).collect();
                        if nums.len() > 1 && (hi - lo) as usize + 1 == nums.len() && originals.iter().all(|o| !o[base.len()..].starts_with('0') || o.len() == base.len() + 1) {
                            format!("{base}{lo}..{hi}")
                        } else if nums.len() > 1 {
                            originals.join(", ")
                        } else {
                            original.clone()
                        }
                    }
                };
                out.push(if unit.is_empty() { name } else { format!("{name} {unit}") });
            }
            fields.insert(msg, out.into());
        }
        serde_json::json!({
            "ok": true,
            "fields": fields,
            "note": crate::outline::note!(
                "The key is the message; each entry is a field, then its MAVLink unit when it has one. `rpm0..3` stands for the fields rpm0, rpm1, rpm2 and rpm3. The id for live_buffer and show_live is MESSAGE.field, such as ESC_TELEMETRY_1_TO_4.rpm2. A field that has not arrived is not listed.",
            ),
        })
    }
}

fn downsample(pts: &[(f64, f64)], cap: usize) -> Vec<(f64, f64)> {
    if pts.len() <= cap || cap < 2 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(cap);
    for i in 0..cap {
        let idx = i * (pts.len() - 1) / (cap - 1);
        out.push(pts[idx]);
    }
    out
}

#[cfg(test)]
fn with_live_cleared<R>(f: impl FnOnce(&mut LiveBuf) -> R) -> R {
    with_buf(|buf| {
        buf.points.clear();
        let out = f(buf);
        buf.points.clear();
        out
    })
}
