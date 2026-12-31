//! Official ArduPilot parameter, wiki, and source lookups.
//! Missing fields stay unknown. Source and parameter metadata follow the firmware of the vehicle on the link;
//! with no vehicle, the latest stable release.

use crate::source_archive;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::db::data_dir;
use crate::outline::note;

/// The release used when neither the vehicle nor the network says which: offline only.
pub(crate) const OFFLINE_VERSION: (u32, u32, u32) = (4, 7, 3);

/// Firmware the vehicle on the link reported (AUTOPILOT_VERSION.flight_sw_version) and its kind; None with no vehicle.
static BOARD_FW: Mutex<Option<(&'static str, u32)>> = Mutex::new(None);

/// The link calls this when the vehicle reports its version, and with 0 when no vehicle is on the link.
pub fn note_board_firmware(frame: &str, flight_sw_version: u32) {
    if let Ok(mut guard) = BOARD_FW.lock() {
        *guard = (flight_sw_version > 0).then(|| (vehicle_kind(frame), flight_sw_version));
    }
}

/// Names one vehicle kind goes by: release tag prefix, the moving stable tag and its version file, the metadata folder.
fn kind_names(kind: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match kind {
        "plane" => ("Plane", "ArduPlane-stable", "ArduPlane/version.h", "ArduPlane"),
        "rover" => ("Rover", "APMrover2-stable", "Rover/version.h", "Rover"),
        _ => ("Copter", "ArduCopter-stable", "ArduCopter/version.h", "ArduCopter"),
    }
}

/// How long a lookup that failed is not tried again: without a network every call would wait for it.
const LOOKUP_RETRY_S: u64 = 120;

/// A small text cache with an age limit, for lookups that change rarely (the stable version, the metadata listing).
/// The last answer is also kept on disk: when the lookup fails, as it does without a network, that answer stands,
/// whatever its age, so the lookups choose the same release offline as they did online.
fn fresh_cached(key: &str, max_age_s: u64, fetch: impl FnOnce() -> Option<String>) -> Option<String> {
    use std::time::Instant;
    // Each entry: when it was read, for how long it holds, and the text (None: the lookup failed and nothing is kept).
    static CACHE: Mutex<Option<HashMap<String, (Instant, u64, Option<String>)>>> = Mutex::new(None);
    if let Ok(guard) = CACHE.lock() {
        if let Some((at, holds_s, text)) = guard.as_ref().and_then(|map| map.get(key)) {
            if at.elapsed().as_secs() < *holds_s {
                return text.clone();
            }
        }
    }
    let path = data_dir().join("cache").join(format!("lookup-{key}.txt"));
    let (text, holds_s) = match fetch() {
        Some(text) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).ok();
            }
            fs::write(&path, &text).ok();
            (Some(text), max_age_s)
        }
        None => (fs::read_to_string(&path).ok().filter(|text| !text.is_empty()), LOOKUP_RETRY_S),
    };
    if let Ok(mut guard) = CACHE.lock() {
        guard.get_or_insert_with(HashMap::new).insert(key.to_string(), (Instant::now(), holds_s, text.clone()));
    }
    text
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let at = text.find(" V").map(|i| i + 2)?;
    let mut parts = text[at..].split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).take(3).map(|p| p.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// The latest stable release of this kind, from the version file at ArduPilot's moving stable tag.
fn latest_stable(kind: &str) -> Option<(u32, u32, u32)> {
    let (_, stable_tag, version_file, _) = kind_names(kind);
    let text = fresh_cached(&format!("stable-{kind}"), 24 * 3600, || {
        let url = format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{stable_tag}/{version_file}");
        get_text(&url).ok().and_then(|t| t.lines().find(|l| l.contains("THISFIRMWARE")).map(str::to_string))
    })?;
    parse_version(&text)
}

/// How far `version` is from the latest stable release of its vehicle kind: release series (major.minor) between
/// them. None when the latest stable could not be read.
pub fn firmware_age(frame: &str, version: (u32, u32, u32)) -> Option<Value> {
    let latest = latest_stable(vehicle_kind(frame))?;
    Some(age_between(version, latest))
}

fn age_between(version: (u32, u32, u32), latest: (u32, u32, u32)) -> Value {
    // A series is major.minor; a major step counts as one series per minor of the newer major, at least one.
    let behind: i64 = if version.0 == latest.0 {
        latest.1 as i64 - version.1 as i64
    } else if version.0 < latest.0 {
        (latest.1 as i64).max(1) + 10 * (latest.0 as i64 - version.0 as i64 - 1)
    } else {
        -1
    };
    let mut out = json!({
        "version": format!("{}.{}.{}", version.0, version.1, version.2),
        "latest_stable": format!("{}.{}.{}", latest.0, latest.1, latest.2),
        "series_behind": behind.max(0),
    });
    if behind < 0 || (behind == 0 && (version.2) > latest.2) {
        out["newer_than_stable"] = json!(true);
    }
    out
}

/// The versioned parameter metadata of the newest stable release of the same major.minor at or below `version`.
/// The site publishes some releases late or not at all; None means there is none for that series.
fn versioned_pdef(kind: &str, version: (u32, u32, u32)) -> Option<(String, (u32, u32, u32))> {
    let folder = match kind {
        "plane" => "Plane",
        "rover" => "Rover",
        _ => "Copter",
    };
    let listing = fresh_cached(&format!("versioned-{kind}"), 24 * 3600, || {
        get_text(&format!("https://autotest.ardupilot.org/Parameters/versioned/{folder}/")).ok()
    })?;
    let best = listing
        .split("href=\"stable-")
        .skip(1)
        .filter_map(|rest| {
            let v: Vec<u32> = rest.split('/').next()?.split('.').filter_map(|p| p.parse().ok()).collect();
            (v.len() == 3).then(|| (v[0], v[1], v[2]))
        })
        .filter(|v| v.0 == version.0 && v.1 == version.1 && *v <= version)
        .max()?;
    Some((format!("https://autotest.ardupilot.org/Parameters/versioned/{folder}/stable-{}.{}.{}/apm.pdef.xml", best.0, best.1, best.2), best))
}

/// What the lookups read: the source tag, the parameter metadata, and a line saying which firmware that is and why.
struct Target {
    tag: String,
    pdef: String,
    pdef_key: String,
    label: String,
}

thread_local! {
    /// The release a call names (param_doc `firmware`), for the lookups made inside that call; patch 255 means the
    /// newest of the series.
    static ASKED_FW: std::cell::Cell<Option<(u32, u32, u32)>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with the lookups at `version` when it is Some.
fn at_release<T>(version: Option<(u32, u32, u32)>, f: impl FnOnce() -> T) -> T {
    let before = ASKED_FW.with(|cell| cell.replace(version));
    let out = f();
    ASKED_FW.with(|cell| cell.set(before));
    out
}

/// A release named in text: "4.6.3", "V4.6.3", "ArduCopter V4.6.3 (abc123)"; "4.6" is the newest of that series.
pub fn parse_release(text: &str) -> Option<(u32, u32, u32)> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let nums: Vec<u32> = text[start..]
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()?
        .split('.')
        .filter_map(|p| p.parse().ok())
        .collect();
    match nums.as_slice() {
        [major, minor, patch, ..] if *major > 0 => Some((*major, *minor, *patch)),
        [major, minor] if *major > 0 => Some((*major, *minor, 255)),
        _ => None,
    }
}

/// The release the vehicle on the link runs, when it is a stable one of this kind.
fn board_release(kind: &str) -> Option<(u32, u32, u32)> {
    let (k, sw) = BOARD_FW.lock().ok().and_then(|g| *g)?;
    (k == kind && sw & 0xff == 255).then(|| ((sw >> 24) & 0xff, (sw >> 16) & 0xff, (sw >> 8) & 0xff))
}

fn target(kind: &str) -> Target {
    let (prefix, _, _, master_dir) = kind_names(kind);
    let master_pdef = format!("https://autotest.ardupilot.org/Parameters/{master_dir}/apm.pdef.xml");
    let release = |v: (u32, u32, u32), why: String| -> Target {
        let (pdef, pdef_key, note) = match versioned_pdef(kind, v) {
            Some((url, m)) if m == v => (url, format!("stable-{}.{}.{}", m.0, m.1, m.2), String::new()),
            Some((url, m)) => (url, format!("stable-{}.{}.{}", m.0, m.1, m.2), format!("; parameter metadata of {}.{}.{}, the newest published for that series", m.0, m.1, m.2)),
            None => (master_pdef.clone(), "master".to_string(), "; no versioned parameter metadata for that series, so the development metadata".to_string()),
        };
        Target { tag: format!("{prefix}-{}.{}.{}", v.0, v.1, v.2), pdef, pdef_key, label: format!("{why}{note}") }
    };
    if let Some(asked) = ASKED_FW.with(|cell| cell.get()) {
        if asked.2 != 255 {
            return release(asked, format!("the firmware the call names, {}.{}.{}", asked.0, asked.1, asked.2));
        }
        // A series without its patch: the newest metadata published for it.
        return match versioned_pdef(kind, asked) {
            Some((_, m)) => release(m, format!("the firmware series the call names, {}.{}: its newest release {}.{}.{}", asked.0, asked.1, m.0, m.1, m.2)),
            None => release((asked.0, asked.1, 0), format!("the firmware series the call names, {}.{}", asked.0, asked.1)),
        };
    }
    let linked = BOARD_FW.lock().ok().and_then(|g| *g);
    let board = linked.filter(|(k, _)| *k == kind);
    if let Some((_, sw)) = board {
        let v = ((sw >> 24) & 0xff, (sw >> 16) & 0xff, (sw >> 8) & 0xff);
        return match sw & 0xff {
            255 => release(v, format!("the vehicle's firmware {}.{}.{}", v.0, v.1, v.2)),
            0 => Target {
                tag: "master".into(),
                pdef: master_pdef,
                pdef_key: "master".into(),
                label: format!("the vehicle runs a development build ({}.{}.{}-dev): the master branch", v.0, v.1, v.2),
            },
            _ => Target {
                tag: "master".into(),
                pdef: master_pdef,
                pdef_key: "master".into(),
                label: format!("the vehicle runs a pre-release of {}.{}.{}: the master branch, which can differ from it", v.0, v.1, v.2),
            },
        };
    }
    match latest_stable(kind) {
        Some(v) => release(v, match linked {
            // The call named another vehicle type than the one linked: its release says nothing about this type.
            Some((other, _)) => format!("the vehicle on the link is a {other}, not a {kind}: the latest stable {prefix} release {}.{}.{}", v.0, v.1, v.2),
            None => format!("no vehicle version on the link: the latest stable release {}.{}.{}", v.0, v.1, v.2),
        }),
        None => {
            let v = OFFLINE_VERSION;
            Target {
                tag: format!("{prefix}-{}.{}.{}", v.0, v.1, v.2),
                pdef: format!("https://autotest.ardupilot.org/Parameters/versioned/{}/stable-{}.{}.{}/apm.pdef.xml", if prefix == "Copter" { "Copter" } else { prefix }, v.0, v.1, v.2),
                pdef_key: format!("stable-{}.{}.{}", v.0, v.1, v.2),
                label: format!("the stable release could not be looked up: {}.{}.{}", v.0, v.1, v.2),
            }
        }
    }
}

/// A document result is text: one section named for what it is (`parameter`, `page`, `file`, `search`, `listing`,
/// `article`, or `call` for what a whole call resolved), its key lines, then `<text>` with the body when there is one.
/// `ok: true` and a key with no value are not written; a failed lookup has an `error` line. A `note` is one line per
/// statement, and a statement about a key is there only with that key (`outline`).
fn render_doc(tag: &str, lines: &[(&str, &str)], content: Option<&str>) -> Value {
    let mut out = format!("<{tag}>\n");
    let mut fields = crate::outline::Fields::default();
    for (key, value) in lines {
        fields.add(key, !value.is_empty());
    }
    for (key, value) in lines {
        if *key == "ok" || value.is_empty() {
            continue;
        }
        if *key == "note" {
            for line in crate::outline::note_lines(value, &fields) {
                out.push_str(&format!("note: {line}\n"));
            }
            continue;
        }
        out.push_str(key);
        out.push_str(": ");
        out.push_str(&value.replace('\n', " "));
        out.push('\n');
    }
    if let Some(body) = content.filter(|body| !body.is_empty()) {
        let body = body.replace("</text>", "< /text>");
        out.push_str("<text>\n");
        out.push_str(&body);
        if !body.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</text>\n");
    }
    out.push_str(&format!("</{tag}>\n"));
    Value::String(out)
}

/// Several sections of one call, with the key lines every one of them has the same moved to one `call` head.
/// `head` holds the call's own lines (such as `count`); a section's `<text>` body is never touched.
pub fn join_sections(head: &[(String, String)], sections: &[String]) -> String {
    fn keys(section: &str) -> Vec<String> {
        section.lines().skip(1).take_while(|line| *line != "<text>" && !line.starts_with("</")).map(str::to_string).collect()
    }
    let common: Vec<String> = if sections.len() > 1 {
        let first = keys(&sections[0]);
        // Only lines about the call itself move: the release read and the note. An item's own line (its range, its
        // `known`) stays with it even when every item has the same value.
        const CALL_KEYS: [&str; 6] = ["resolved", "vehicle", "firmware", "source", "default_from", "note"];
        first
            .into_iter()
            .filter(|line| CALL_KEYS.iter().any(|key| line.starts_with(&format!("{key}: "))))
            .filter(|line| sections[1..].iter().all(|s| keys(s).contains(line)))
            .collect()
    } else {
        Vec::new()
    };
    let mut out = String::from("<call>\n");
    for (key, value) in head {
        out.push_str(&format!("{key}: {value}\n"));
    }
    for line in &common {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("</call>\n");
    for section in sections {
        let mut in_text = false;
        for line in section.split_inclusive('\n') {
            let bare = line.trim_end_matches('\n');
            if bare == "<text>" {
                in_text = true;
            }
            if !in_text && common.iter().any(|c| c == bare) {
                continue;
            }
            if bare == "</text>" {
                in_text = false;
            }
            out.push_str(line);
        }
    }
    out
}

pub fn vehicle_kind(frame: &str) -> &'static str {
    let lower = frame.to_ascii_lowercase();
    if lower.contains("plane") {
        "plane"
    } else if lower.contains("rover") || lower.contains("boat") {
        "rover"
    } else {
        "copter"
    }
}

/// The value a fresh SITL holds for `name`, and the firmware it came from. The public metadata has no defaults;
/// `scripts/gen-param-defaults.mjs` writes this file.
fn sitl_default(kind: &str, name: &str) -> Option<(String, String)> {
    use std::sync::OnceLock;
    static DEFAULTS: OnceLock<Value> = OnceLock::new();
    let all = DEFAULTS.get_or_init(|| serde_json::from_str(include_str!("../resources/param-defaults.json")).unwrap_or(Value::Null));
    let set = all.get(kind)?;
    let value = set.get("params")?.get(name)?.as_f64()?;
    let version = set.get("version").and_then(Value::as_str).filter(|v| !v.is_empty()).unwrap_or("ArduPilot SITL");
    let shown = if value.fract() == 0.0 && value.abs() < 1e15 { format!("{}", value as i64) } else { format!("{value}") };
    Some((shown, format!("fresh SITL, {version}")))
}

/// The switches in front of a parameter, the outermost first: from the source of the release when it is on disk, else
/// from the table shipped with the app.
pub(crate) fn switches_of(frame: &str, name: &str) -> Vec<crate::param_groups::Switch> {
    with_groups(frame, |groups| groups.of(name))
}

/// Every parameter behind some switch, for the parameters a vehicle does not list.
pub(crate) fn switched_names(frame: &str) -> Vec<String> {
    with_groups(frame, |groups| groups.names().cloned().collect())
}

fn with_groups<T: Default>(frame: &str, read: impl Fn(&crate::param_groups::Groups) -> T) -> T {
    let (tag, kind) = source_tag(frame);
    match source_index(&tag) {
        Some(index) => index.groups.get(kind).map(read).unwrap_or_default(),
        None => crate::param_groups::shipped(kind).map(read).unwrap_or_default(),
    }
}

/// One parameter declaration in the source: the name after `@Param:`, its display name, the default the declaration
/// passes, and where it is.
#[derive(serde::Serialize, serde::Deserialize)]
struct DeclaredParam {
    display: String,
    default: String,
    at: String,
}

/// What one pass over a release's source gives the parameter tools: every parameter declaration by the name its
/// `@Param:` line gives (the full name, or its last part inside a group), every `#define` by name with each value it
/// can take, where the source uses the defines that board hwdefs set, and the switches of the parameter groups.
#[derive(serde::Serialize, serde::Deserialize)]
struct SourceIndex {
    params: HashMap<String, Vec<DeclaredParam>>,
    defines: HashMap<String, Vec<String>>,
    uses: HashMap<String, Vec<String>>,
    /// By vehicle type: which parameter turns on the group another one is in.
    groups: HashMap<String, crate::param_groups::Groups>,
}

/// The arguments of a macro call that starts at the first `(` of `text`, split at its own commas.
pub(crate) fn macro_args(text: &str) -> Vec<String> {
    let Some(open) = text.find('(') else { return Vec::new() };
    let mut args = vec![String::new()];
    let (mut depth, mut quoted) = (0usize, false);
    for ch in text[open..].chars() {
        match ch {
            '"' => quoted = !quoted,
            '(' if !quoted => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            ',' if !quoted && depth == 1 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(last) = args.last_mut() {
            last.push(ch);
        }
    }
    args.into_iter().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

/// The default a declaration passes: the fifth argument of the `AP_GROUPINFO` family, the third of `GSCALAR` and `ASCALAR`.
fn declared_default(decl: &str) -> Option<String> {
    let name = decl.trim_start().split('(').next()?.trim();
    let at = match name {
        "AP_GROUPINFO" | "AP_GROUPINFO_FLAGS" | "AP_GROUPINFO_FRAME" | "AP_GROUPINFO_FLAGS_FRAME" => 4,
        "GSCALAR" | "ASCALAR" => 2,
        _ => return None,
    };
    macro_args(decl).into_iter().nth(at).filter(|d| !d.is_empty())
}

/// The index of a release that is on disk, built on first use and kept. Libraries and the vehicle folders are read.
fn source_index(tag: &str) -> Option<std::sync::Arc<SourceIndex>> {
    use std::sync::{Arc, OnceLock};
    static BUILT: OnceLock<Mutex<HashMap<String, Arc<SourceIndex>>>> = OnceLock::new();
    let built = BUILT.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(index) = built.lock().ok()?.get(tag) {
        return Some(index.clone());
    }
    let files = source_archive::files(tag)?;
    // One check that the release is on disk, then plain reads: the per-file check reads the file list each time.
    let dir = source_archive::ready(tag)?;
    // The index is kept beside the release it was built from, so only the first question about a release pays for it.
    // Change the number in the file's name with what the index holds.
    let kept = dir.join("param-index-2.json");
    if let Some(index) = fs::read(&kept).ok().and_then(|bytes| serde_json::from_slice::<SourceIndex>(&bytes).ok()) {
        let index = Arc::new(index);
        built.lock().ok()?.insert(tag.to_string(), index.clone());
        return Some(index);
    }
    let read = |path: &str| fs::read_to_string(dir.join(path)).ok();
    // The names board hwdefs define: only their uses are worth keeping.
    let mut board_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    for path in files.iter().filter(|p| p.contains("/hwdef/") && p.ends_with(".dat")) {
        let Some(text) = read(path) else { continue };
        for line in text.lines() {
            let mut words = line.split_whitespace();
            if words.next() == Some("define") {
                if let Some(name) = words.next() {
                    board_names.insert(name.to_string());
                }
            }
        }
    }
    let mut index = SourceIndex { params: HashMap::new(), defines: HashMap::new(), uses: HashMap::new(), groups: HashMap::new() };
    let mut tables = crate::param_groups::Tables::default();
    for path in files.iter().filter(|p| (p.ends_with(".cpp") || p.ends_with(".h")) && !p.contains("/hwdef/")) {
        let Some(text) = read(path) else { continue };
        tables.read(path, &text);
        let lines: Vec<&str> = text.lines().collect();
        let mut pending: Option<(String, String)> = None;
        for (number, line) in lines.iter().enumerate() {
            let code = line.trim();
            let place = || format!("{path}:{}", number + 1);
            if let Some(comment) = code.strip_prefix("//") {
                let comment = comment.trim();
                if let Some(name) = comment.strip_prefix("@Param:") {
                    pending = Some((name.trim().to_string(), String::new()));
                } else if let (Some(display), Some(open)) = (comment.strip_prefix("@DisplayName:"), pending.as_mut()) {
                    open.1 = display.trim().to_string();
                }
                continue;
            }
            if code.is_empty() {
                continue;
            }
            if let Some((name, display)) = pending.take() {
                // A declaration can run over several lines.
                let decl = lines[number..lines.len().min(number + 6)].join(" ");
                if let Some(default) = declared_default(&decl) {
                    index.params.entry(name).or_default().push(DeclaredParam { display, default, at: place() });
                }
            }
            let directive = code.strip_prefix('#').map(str::trim_start);
            if let Some(rest) = directive.and_then(|d| d.strip_prefix("define")).filter(|rest| rest.starts_with(char::is_whitespace)) {
                let mut words = rest.split_whitespace();
                if let Some(name) = words.next().filter(|n| !n.contains('(')) {
                    let value = words.collect::<Vec<_>>().join(" ");
                    let value = value.split("//").next().unwrap_or("").trim().to_string();
                    if !value.is_empty() {
                        let seen = index.defines.entry(name.to_string()).or_default();
                        if seen.len() < 6 {
                            seen.push(format!("{value} ({})", place()));
                        }
                        // The define that takes a board's name carries it on: `# define AP_X_DEFAULT HAL_X` is a use of HAL_X.
                        for word in value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| board_names.contains(*w) && *w != name) {
                            let used = index.uses.entry(word.to_string()).or_default();
                            if used.len() < 2 {
                                used.push(format!("{}: {}", place(), code.chars().take(140).collect::<String>()));
                            }
                        }
                    }
                }
                continue;
            }
            if directive.is_some() || path.contains("AP_HAL/board/") {
                continue;
            }
            for word in code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| w.len() >= 5 && board_names.contains(*w)) {
                let used = index.uses.entry(word.to_string()).or_default();
                if used.len() < 2 && !used.iter().any(|u| u.starts_with(&format!("{}:", place()))) {
                    used.push(format!("{}: {}", place(), code.chars().take(140).collect::<String>()));
                }
            }
        }
    }
    index.groups = ["copter", "plane", "rover"].into_iter().map(|kind| (kind.to_string(), tables.groups(kind))).collect();
    if let Ok(bytes) = serde_json::to_vec(&index) {
        let _ = fs::write(&kept, bytes);
        // The file an earlier version of the app kept here.
        let _ = fs::remove_file(dir.join("param-index-1.json"));
    }
    let index = Arc::new(index);
    built.lock().ok()?.insert(tag.to_string(), index.clone());
    Some(index)
}

/// Where the source declares a parameter whose full name it does not hold: a group gives its parameters a prefix, so
/// `MOT_THST_EXPO` is written `THST_EXPO`. The longest ending of the name that some declaration carries, with each
/// place it is declared.
fn declared_as(tag: &str, kind: &str, name: &str) -> Option<String> {
    // Only a name the parameter metadata has: a compile-time define such as `AP_SCRIPTING_ENABLED` looks the same.
    let xml = fs::read_to_string(data_dir().join("cache").join(format!("pdef-{kind}.xml"))).ok()?;
    if !xml.contains(&format!(":{name}\"")) && !xml.contains(&format!("\"{name}\"")) {
        return None;
    }
    let index = source_index(tag)?;
    let own = match kind { "plane" => "ArduPlane/", "rover" => "Rover/", _ => "ArduCopter/" };
    let foreign = |at: &str| ["ArduCopter/", "ArduPlane/", "Rover/", "ArduSub/", "Blimp/", "AntennaTracker/"].iter().any(|dir| at.starts_with(dir) && *dir != own);
    for start in (1..name.len().saturating_sub(2)).filter(|i| name.is_char_boundary(*i)) {
        let tail = &name[start..];
        let Some(decls) = index.params.get(tail) else { continue };
        let places: Vec<String> = decls.iter().filter(|d| !foreign(&d.at)).take(4).map(|d| format!("{} ({})", d.at, d.display)).collect();
        if !places.is_empty() {
            return Some(format!("the source writes a parameter without its group's prefix; `{tail}` is declared at {}", places.join(", ")));
        }
    }
    None
}

/// The default the source of the release declares for a parameter, as written, with each `#define` it names resolved
/// one step and then again. The declaration is found by the name's ending and its display name, which the metadata
/// repeats; several declarations of that ending and display name are several drivers of one group, and all are given.
fn source_default(frame: &str, name: &str, human: &str) -> Option<(Vec<String>, Vec<String>, String)> {
    let (tag, kind) = source_tag(frame);
    let index = source_index(&tag)?;
    // A release holds every vehicle's folder; another vehicle's parameter of the same name is not this one.
    let own = match kind { "plane" => "ArduPlane/", "rover" => "Rover/", _ => "ArduCopter/" };
    let foreign = |at: &str| ["ArduCopter/", "ArduPlane/", "Rover/", "ArduSub/", "Blimp/", "AntennaTracker/"].iter().any(|dir| at.starts_with(dir) && *dir != own);
    let mut found: Vec<&DeclaredParam> = Vec::new();
    // The full name first, then each shorter ending: a group gives its parameters a prefix that can end anywhere,
    // as `PTCH` before `2SRV_TCONST` and `INS` before `_GYRO_FILTER`.
    for start in (0..name.len().saturating_sub(1)).filter(|i| name.is_char_boundary(*i)) {
        let tail = &name[start..];
        if let Some(decls) = index.params.get(tail) {
            found = decls.iter().filter(|d| !foreign(&d.at) && d.display.eq_ignore_ascii_case(human.trim())).collect();
            // Without the display name, only the vehicle's own declaration of the whole name: a library group
            // adds a prefix, so `GPS_TYPE` in the EKF2 library is `EK2_GPS_TYPE` and not this parameter.
            if found.is_empty() && start == 0 {
                found = decls.iter().filter(|d| d.at.starts_with(own)).collect();
            }
            if !found.is_empty() {
                break;
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    let declared: Vec<String> = found.iter().take(4).map(|d| format!("{} ({})", d.default, d.at)).collect();
    let mut resolved = Vec::new();
    let mut names: Vec<String> = found.iter().take(4).flat_map(|d| d.default.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(str::to_string).collect::<Vec<_>>()).collect();
    let mut step = 0;
    while step < names.len() && resolved.len() < 8 {
        let word = names[step].clone();
        step += 1;
        if let Some(values) = index.defines.get(&word) {
            // A header of another platform (the simulator, Linux, QURT) is not a ChibiOS board's value: it is left
            // out where the source gives the name a value of its own.
            let own: Vec<&String> = values.iter().filter(|v| !v.contains("AP_HAL/board/")).collect();
            if own.is_empty() {
                resolved.push(format!("{word}: set by the board's hwdef, with no value in the source for a board that does not set it"));
            } else {
                resolved.push(format!("{word} = {}", own.iter().map(|v| v.as_str()).collect::<Vec<_>>().join(" or ")));
            }
            for value in values {
                for next in value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    if next.len() >= 5 && index.defines.contains_key(next) && !names.iter().any(|n| n == next) {
                        names.push(next.to_string());
                    }
                }
            }
        }
    }
    Some((declared, resolved, tag))
}

/// What a board's own hardware definition says about one parameter's default, from the source at the release tag:
/// the value its `defaults.parm` sets, and the `define` lines whose name holds the parameter's name. The hwdef files a
/// board includes are read too, the board's own first.
fn board_default(frame: &str, board: &str, name: &str, chain: &[String]) -> Result<(Option<String>, Vec<String>, String), String> {
    let board = board.trim().trim_matches('/');
    if board.is_empty() || !board.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+') {
        return Err("board is a firmware target name, such as MatekH743".into());
    }
    let (tag, _) = source_tag(frame);
    // A release on disk answers for itself: a file it does not hold is not asked from the network again.
    let on_disk = source_archive::ready(&tag).is_some();
    let raw = |path: &str| match on_disk {
        true => source_archive::read(&tag, path).ok_or_else(|| "not in the release".to_string()),
        false => get_source(&format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{tag}/{path}")),
    };
    let root = "libraries/AP_HAL_ChibiOS/hwdef";
    let first = tree_spelling(&tag, &format!("{root}/{board}/hwdef.dat"));
    let mut folders = vec![first.trim_end_matches("/hwdef.dat").rsplit('/').next().unwrap_or(board).to_string()];
    let mut value = None;
    let mut defines = Vec::new();
    let mut at = 0;
    // A define is about this parameter when its name holds the parameter's name, or the name without its last word:
    // `HAL_BATT_VOLT_SCALE` sets the default of BATT_VOLT_MULT.
    let group = name.rsplit_once('_').map(|(group, _)| group).filter(|group| group.contains('_')).unwrap_or(name);
    // The same default of a further instance: `HAL_BATT2_VOLT_PIN` beside `HAL_BATT_VOLT_PIN`.
    let first = |define: &str| define.split('_').map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit())).collect::<Vec<_>>().join("_");
    while at < folders.len() && at < 4 {
        let folder = folders[at].clone();
        at += 1;
        let hwdef = match raw(&format!("{root}/{folder}/hwdef.dat")) {
            Ok(text) => text,
            Err(_) if at == 1 => return Err(format!("no hwdef folder named {board} at {tag}; `source_browser` with `ls` of `{root}/*` and part of the name lists the targets")),
            Err(_) => continue,
        };
        for line in hwdef.lines() {
            let line = line.trim();
            if let Some(included) = line.strip_prefix("include ../").and_then(|rest| rest.split('/').next()) {
                if !folders.iter().any(|f| f == included) {
                    folders.push(included.to_string());
                }
            }
            let mut words = line.split_whitespace();
            if words.next() == Some("define") {
                if let Some(define) = words.next().filter(|define| chain.iter().any(|c| c == define) || (name.len() >= 6 && [*define, first(define).as_str()].iter().any(|d| d.contains(name) || d.contains(group)))) {
                    let shown = format!("{define} {} ({folder}/hwdef.dat)", words.collect::<Vec<_>>().join(" "));
                    if !defines.iter().any(|d: &String| d.starts_with(&format!("{define} "))) {
                        defines.push(shown);
                    }
                }
            }
        }
        if value.is_none() {
            if let Ok(parm) = raw(&format!("{root}/{folder}/defaults.parm")) {
                value = parm.lines().find_map(|line| {
                    let mut words = line.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty());
                    (words.next() == Some(name)).then(|| words.next().map(|v| format!("{v} ({folder}/defaults.parm)"))).flatten()
                });
            }
        }
    }
    // Where the source uses each of those defines: the line that hands it to a parameter says which default it sets.
    // A release not on disk yet leaves the defines without it.
    if let Some(index) = source_index(&tag) {
        for define in defines.iter_mut() {
            let name = define.split(' ').next().unwrap_or("").to_string();
            if let Some(used) = index.uses.get(&name).filter(|used| !used.is_empty()) {
                define.push_str(&format!(", used at {}", used.join(" and ")));
            }
        }
    }
    Ok((value, defines, tag))
}

/// `live` is the default the linked vehicle itself reports for this name; `board` is a firmware target whose hwdef
/// is read for it when no vehicle reports one.
///
/// `firmware` names a release for the lookup instead of the linked vehicle's; the vehicle's own default is then
/// kept only when it runs that release.
pub fn param_doc(frame: &str, name: &str, live: Option<(f64, &str)>, board: Option<&str>, firmware: Option<&str>) -> Value {
    let Some(text) = firmware.map(str::trim).filter(|t| !t.is_empty()) else {
        return param_doc_here(frame, name, live, board);
    };
    let Some(asked) = parse_release(text) else {
        return render_doc("parameter", &[("ok", "false"), ("name", name), ("error", &format!("`firmware` {text:?} names no release: pass it as 4.6.3, or 4.6 for the newest of that series"))], None);
    };
    let kind = vehicle_kind(frame);
    let same = board_release(kind).is_some_and(|v| v == asked || (asked.2 == 255 && (v.0, v.1) == (asked.0, asked.1)));
    let live = live.filter(|_| same);
    at_release(Some(asked), || param_doc_here(frame, name, live, board))
}

fn param_doc_here(frame: &str, name: &str, live: Option<(f64, &str)>, board: Option<&str>) -> Value {
    let name = name.trim().to_ascii_uppercase();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
        return render_doc("parameter", &[("ok", "false"), ("error", "parameter name is empty")], None);
    }
    let kind = vehicle_kind(frame);
    let xml = match cached_pdef(kind) {
        Ok(xml) => xml,
        Err(error) => return render_doc("parameter", &[
            ("ok", "false"),
            ("name", &name),
            ("known", "false"),
            ("error", &error),
        ], None),
    };
    let Some(at) = pdef_param_at(&xml, &name) else {
        let near = near_names(&xml, &name).join(", ");
        let firmware = firmware_basis(kind);
        let source = pdef_url(kind);
        let mut rows = vec![
            ("ok", "true"),
            ("name", name.as_str()),
            ("known", "false"),
            ("vehicle", kind),
            ("firmware", firmware.as_str()),
            ("source", source.as_str()),
        ];
        if !near.is_empty() {
            rows.push(("near", near.as_str()));
        }
        // The same name in another vehicle type's metadata: the question was about that vehicle, and the call did not say so.
        let elsewhere = ["copter", "plane", "rover"]
            .into_iter()
            .filter(|other| *other != kind)
            .filter(|other| cached_pdef(other).is_ok_and(|other_xml| pdef_param_at(&other_xml, &name).is_some()))
            .collect::<Vec<_>>()
            .join(", ");
        if !elsewhere.is_empty() {
            rows.push(("in_vehicle", elsewhere.as_str()));
        }
        rows.push(("note", note!(
            "This name is not in the parameter metadata of this firmware for `vehicle`. That does not say whether the vehicle has it. An old name renamed since is in the `legacy` skill.",
            "`in_vehicle`: the vehicle types whose metadata has it; a call with that `vehicle` reads it.",
            "`near`: similar names in this metadata, each a parameter of its own.",
        )));
        return render_doc("parameter", &rows, None);
    };
    let start = xml[..at].rfind("<param").unwrap_or(at);
    let end = xml[at..].find("</param>").map(|n| at + n).unwrap_or(xml.len().min(at + 4000));
    let block = &xml[start..end];
    let human = attr(block, "humanName");
    let documentation: String = attr(block, "documentation").chars().take(1500).collect();
    let range = field(block, "Range");
    let units = field(block, "Units");
    let reboot = field(block, "RebootRequired");
    // What each bit or each value means, as the metadata lists it: `bit:label` and `code:label`, comma-separated.
    let bitmask = unescape_xml(&field(block, "Bitmask"));
    let mut coded: Vec<(String, Value)> = value_list(block).into_iter().collect();
    coded.sort_by(|a, b| a.0.parse::<f64>().unwrap_or(f64::MAX).total_cmp(&b.0.parse::<f64>().unwrap_or(f64::MAX)));
    let values = coded.iter().map(|(code, label)| format!("{code}:{}", label.as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ");
    let mut lines = vec![
        ("ok", "true".to_string()),
        ("name", name.clone()),
        ("vehicle", kind.to_string()),
        ("firmware", firmware_basis(kind)),
        ("source", pdef_url(kind)),
    ];
    let number = |value: f64| if value.fract() == 0.0 && value.abs() < 1e15 { format!("{}", value as i64) } else { format!("{value}") };
    let (default, default_from) = match live {
        Some((value, "")) => (number(value), "the linked vehicle: this firmware on this board".to_string()),
        Some((value, vehicle)) => (number(value), format!("the linked vehicle, {vehicle}: this firmware on this board")),
        None => sitl_default(kind, &name).unwrap_or_default(),
    };
    let (mut board_sets, mut board_defines, mut board_error) = (String::new(), String::new(), String::new());
    let from_source = source_default(frame, &name, &human);
    // The names on the way from the parameter's declaration to its value: a board define among them sets this
    // default, whatever it is called (`HAL_BATT_CURR_SCALE` for BATT_AMP_PERVLT).
    let chain: Vec<String> = from_source.iter()
        .flat_map(|(declared, resolved, _)| declared.iter().chain(resolved.iter()))
        .flat_map(|text| text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(str::to_string).collect::<Vec<_>>())
        .filter(|word| word.len() >= 5 && word.contains('_') && word.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .collect();
    if let Some(board) = board.filter(|_| live.is_none()) {
        match board_default(frame, board, &name, &chain) {
            Ok((value, defines, tag)) => {
                board_sets = value.unwrap_or_else(|| format!("{board} at {tag} has no defaults.parm line for this name"));
                board_defines = defines.join(" | ");
            }
            Err(error) => board_error = error,
        }
    }
    // What the release's own source declares: exact for the version, and it names the define a board can set.
    let (mut source_declares, mut source_defines, mut default_differs) = (String::new(), String::new(), String::new());
    let (mut default, mut default_from) = (default, default_from);
    if let Some((declared, resolved, tag)) = from_source {
        // One number, or the same number in every declaration found: the declared default is known.
        let written: Vec<Option<f64>> = declared.iter().map(|d| d.split(" (").next().unwrap_or("").trim_end_matches('f').parse::<f64>().ok()).collect();
        let one = written.first().copied().flatten().filter(|first| written.iter().all(|w| w.is_some_and(|w| (w - first).abs() < 1e-9)));
        if let (None, Some(value)) = (live, one) {
            match default.parse::<f64>() {
                // The simulator holds another value: the code sets this default after the declaration (by frame or by
                // vehicle), or the vehicle writes the value itself, as a calibration. Neither number is given as the default.
                Ok(sim) if (sim - value).abs() > 1e-6 * sim.abs().max(1.0) => {
                    default_differs = format!("declared {}, a fresh simulator holds {}", number(value), number(sim));
                    default.clear();
                    default_from.clear();
                }
                _ => {
                    default = number(value);
                    default_from = format!("the source of {tag}");
                }
            }
        }
        source_declares = declared.join(" | ");
        source_defines = resolved.join(" | ");
    }
    // The metadata keeps a name an earlier release had and says so in its text: "Renamed in 4.6 and later to X".
    let renamed_to = documentation.to_ascii_lowercase().find("renamed in ").and_then(|at| {
        let rest = &documentation[at..];
        let after = &rest[rest.find(" to ")? + 4..];
        let word: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        (word.len() >= 3 && word.chars().any(|c| c == '_')).then_some(word)
    }).unwrap_or_default();
    // A parameter a fresh vehicle lists is behind no switch that is off, and the line would say nothing.
    let switches = if sitl_default(kind, &name).is_some() { Vec::new() } else { switches_of(frame, &name) };
    let switch = switches.iter().map(|s| format!("{}{}", s.name, if s.driver { " (this name is there only with its own driver or type of the group, which the firmware picks at boot)" } else { "" })).collect::<Vec<_>>().join(", then ");
    for (key, value) in [("renamed_to", renamed_to), ("group_switch", switch), ("human", human), ("range", range), ("units", units), ("reboot", reboot), ("bitmask", bitmask), ("values", values), ("default", default), ("default_from", default_from), ("default_differs", default_differs), ("source_default", source_declares), ("source_defines", source_defines), ("board_default", board_sets), ("board_defines", board_defines), ("board_error", board_error)] {
        if !value.is_empty() {
            lines.push((key, value));
        }
    }
    lines.push(("note", note!(
        "Metadata of the release named in `firmware`, not a reading of this board. A key that is absent was not in that metadata.",
        "`renamed_to`: this release keeps the name only to carry an old value over, and the parameter in use has the name given there (an `x` in it stands for the instance number).",
"`group_switch`: the parameter that turns on the group this one is in, the outermost first, as the parameter tables of the source have it. While it is 0 the firmware leaves this name out of the vehicle's parameter list.",
        "`default`: what default_from says: the linked vehicle, the source of the release, or a fresh SITL; a board's hwdef can set its own.",
        "`source_default`: the default as the source of that release declares it, with the file and line; several are the drivers of one group, each with its own, or parameters of the same short name in other groups, and the file says which.",
        "`default_differs`: stands in place of `default`: the code sets this default after the declaration, by frame or by vehicle type, or the vehicle writes the value itself, and the source or a linked vehicle settles it.",
        "`source_defines`: where the default is a name and not a number, each `#define` of that name with every value it has under the build's conditions; a board's hwdef picks among them by what it defines.",
        "`board_default`: the value that board's `defaults.parm` sets, which replaces the firmware default on it. A board can also set a default in ways neither this nor `board_defines` shows.",
        "`board_defines`: the `define` lines of the board's hwdef that `source_default` and `source_defines` lead to, or whose name holds this parameter's name or its name without the last word, each with the source lines that use it: a line that passes the define to this parameter, as its default or through another define, is the board's default for it, and a define used elsewhere is not. A define with a number after the first word of the name, such as `HAL_BATT2_VOLT_PIN` for BATT_VOLT_PIN, is the same default of that further instance: the board has a second input.",
        "The documentation may scale this value against another parameter. The magnitude alone does not say the value is low or high.",
    ).to_string()));
    let pairs: Vec<(&str, &str)> = lines.iter().map(|(key, value)| (*key, value.as_str())).collect();
    render_doc("parameter", &pairs, Some(&documentation))
}

static PARAM_INDEX: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);

/// Compact stable metadata for the parameter list. Empty fields mean the PDEF has no value.
pub fn param_index(kind: &str) -> Vec<u8> {
    let kind = match kind {
        "plane" | "rover" => kind,
        _ => "copter",
    };
    let key = format!("{kind}-{}", target(kind).pdef_key);
    if let Ok(guard) = PARAM_INDEX.lock() {
        if let Some(hit) = guard.as_ref().and_then(|map| map.get(&key)) {
            return hit.clone();
        }
    }
    let body = serde_json::to_vec(&build_param_index(kind)).unwrap_or_else(|_| b"{}".to_vec());
    let ok = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v.get("ok")?.as_bool()).unwrap_or(false);
    if ok {
        if let Ok(mut guard) = PARAM_INDEX.lock() {
            guard.get_or_insert_with(HashMap::new).insert(key, body.clone());
        }
    }
    body
}

fn build_param_index(kind: &str) -> Value {
    let xml = match cached_pdef(kind) {
        Ok(xml) => xml,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let mut params = Map::new();
    let mut rest = xml.as_str();
    while let Some(at) = rest.find("<param ") {
        rest = &rest[at..];
        let end = rest.find("</param>").unwrap_or(rest.len().min(5000));
        let block = &rest[..end];
        rest = &rest[end..];
        // Vehicle parameters are named "ArduCopter:FLTMODE1" in apm.pdef.xml; the vehicle knows them as FLTMODE1.
        let full = attr(block, "name");
        let name = full.split_once(':').map(|(_, bare)| bare.to_string()).unwrap_or(full);
        if name.is_empty() {
            continue;
        }
        let range = field(block, "Range");
        let (min, max) = split_range(&range);
        let mut entry = json!({
            "human": attr(block, "humanName"),
            "doc": attr(block, "documentation").chars().take(240).collect::<String>(),
            "min": min,
            "max": max,
            "range": range,
            "units": field(block, "Units"),
        });
        // A parameter with named values (a mode, a type, an option) carries them: code to label.
        let values = value_list(block);
        if !values.is_empty() {
            entry["values"] = Value::Object(values);
        }
        params.insert(name, entry);
    }
    json!({ "ok": true, "vehicle": kind, "source": pdef_url(kind), "params": params })
}

/// Where the `<param>` named `name` is in apm.pdef.xml. Vehicle parameters carry the vehicle's
/// prefix there, such as "ArduCopter:FLTMODE1"; library parameters, such as INS_GYRO_FILTER, do not.
/// Every parameter name in apm.pdef.xml, without the `ArduCopter:` style prefix of vehicle parameters.
fn pdef_names(xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (at, _) in xml.match_indices("<param ") {
        let head = &xml[at..xml[at..].find('>').map(|n| at + n).unwrap_or(xml.len())];
        let Some(start) = head.find(" name=\"") else { continue };
        let rest = &head[start + 7..];
        let Some(end) = rest.find('"') else { continue };
        let full = &rest[..end];
        out.push(full.rsplit(':').next().unwrap_or(full));
    }
    out
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != b[j])).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Up to five names of the metadata that share the first word of `name` and are spelled like it: a few letters
/// apart, the same letters in another order (PSC_POSD_P, PSC_D_POS_P), one a shortening of the other
/// (COMPASS_PMOT_ENABLE, COMPASS_PMOT_EN), or all words but one in common (MOT_THST_BAT_MAX, MOT_BAT_VOLT_MAX).
fn near_names(xml: &str, name: &str) -> Vec<String> {
    let words: Vec<&str> = name.split('_').filter(|w| !w.is_empty()).collect();
    let Some(first) = words.first() else { return Vec::new() };
    let letters = |s: &str| {
        let mut v: Vec<char> = s.chars().filter(|c| *c != '_').collect();
        v.sort_unstable();
        v
    };
    let mine = letters(name);
    let mut found: Vec<(usize, String)> = Vec::new();
    for other in pdef_names(xml) {
        if other == name || found.iter().any(|(_, n)| n == other) {
            continue;
        }
        let theirs: Vec<&str> = other.split('_').collect();
        if theirs.first() != Some(first) {
            continue;
        }
        let distance = edit_distance(name, other);
        let shared = words.iter().filter(|w| theirs.contains(w)).count();
        let shortened = (other.starts_with(name) || name.starts_with(other)) && name.len().abs_diff(other.len()) <= 6;
        let near = distance <= (name.len() / 4).max(2)
            || letters(other) == mine
            || shortened
            || (words.len() >= 3 && shared + 1 >= words.len() && theirs.len() <= words.len() + 1);
        if near {
            found.push((distance, other.to_string()));
        }
    }
    found.sort();
    found.into_iter().take(5).map(|(_, n)| n).collect()
}

fn pdef_param_at(xml: &str, name: &str) -> Option<usize> {
    if let Some(at) = xml.find(&format!("name=\"{name}\"")) {
        return Some(at);
    }
    let suffix = format!(":{name}\"");
    xml.match_indices(&suffix).map(|(at, _)| at).find(|at| {
        xml[..*at].rfind("name=\"").is_some_and(|start| !xml[start + 6..*at].contains(['"', ' ', '>']))
    })
}

/// The `<value code="N">Label</value>` entries of one `<param>` block of apm.pdef.xml.
fn value_list(block: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(start) = block.find("<values>") else { return out };
    let end = block[start..].find("</values>").map(|n| start + n).unwrap_or(block.len());
    let mut rest = &block[start..end];
    while let Some(at) = rest.find("<value code=\"") {
        rest = &rest[at + 13..];
        let Some(q) = rest.find('"') else { break };
        let code = rest[..q].to_string();
        let Some(gt) = rest.find('>') else { break };
        let Some(close) = rest.find("</value>") else { break };
        if gt < close {
            out.insert(code, json!(unescape_xml(&rest[gt + 1..close])));
        }
        rest = &rest[close..];
    }
    out
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn split_range(range: &str) -> (String, String) {
    let parts: Vec<&str> = range.split_whitespace().filter(|part| !part.eq_ignore_ascii_case("to")).collect();
    if parts.len() == 2 && parts.iter().all(|part| part.parse::<f64>().is_ok()) {
        (parts[0].to_string(), parts[1].to_string())
    } else {
        (String::new(), String::new())
    }
}

pub fn wiki(frame: &str, query: &str, offset: Option<usize>) -> Value {
    let query = query.trim();
    if query.is_empty() {
        return render_doc("page", &[
            ("ok", "false"),
            ("error", "query is empty. query is a few words, such as a flight-mode name."),
        ], None);
    }
    // A page title can hold a slash, as `Speedy Bee F4 V3/V4` does: a path has one and no space.
    let path_like = query.contains('/') && !query.contains(char::is_whitespace);
    if query.contains("://") || path_like || query.contains(".html") || query.contains(".cpp") {
        return render_doc("page", &[
            ("ok", "false"),
            ("query", query),
            ("error", "query is a few words, not a URL or a file path."),
        ], None);
    }
    let site = match vehicle_kind(frame) {
        "plane" => "plane",
        "rover" => "rover",
        _ => "copter",
    };
    let pages = match wiki_pages(site) {
        Ok(pages) => pages,
        Err(error) => return render_doc("page", &[
            ("ok", "false"),
            ("query", query),
            ("error", &error),
            ("note", "The official docs index did not load. The page is unknown."),
        ], None),
    };
    let pages = current_pages(pages, query);
    // A title with every word first, then the page whose text has them, then a title with most of them:
    // "bi-directional dshot" is a section of DShot ESCs, not the FrSky page titled Bi-Directional.
    let mut titled = best_page(&pages, query, true);
    let found = match &titled {
        Some(_) => None,
        None => fulltext_page(site, query),
    };
    if titled.is_none() && found.is_none() {
        titled = best_page(&pages, query, false);
    }
    let Some((docname, title)) = titled.clone().or_else(|| found.as_ref().map(|(d, t, _)| (d.clone(), t.clone()))) else {
        let near = near_pages(&pages, query, 6);
        if near.is_empty() {
            return render_doc("page", &[
                ("ok", "true"),
                ("known", "false"),
                ("query", query),
                ("site", site),
                ("note", "No official page title has these words. The page is unknown."),
            ], None);
        }
        return render_doc("page", &[
            ("ok", "true"),
            ("known", "false"),
            ("query", query),
            ("site", site),
            ("note", "No page title has most of these words. content lists the closest page titles; one of them as `query` opens that page."),
        ], Some(&near.join("
")));
    };
    let url = format!("https://ardupilot.org/{site}/{docname}.html");
    let article = match found {
        Some((_, _, article)) => article,
        None => match get_text(&url) {
            Ok(html) => html_article(&html),
            Err(error) => return render_doc("page", &[
                ("ok", "false"),
                ("query", query),
                ("title", &title),
                ("error", &error),
                ("note", "The page did not load. The text is unknown."),
            ], None),
        },
    };
    let slice = article_window(&article, query, offset);
    let offset_s = if slice.offset == 0 { String::new() } else { slice.offset.to_string() };
    let next_s = slice.next_offset.map(|at| at.to_string()).unwrap_or_default();
    // The page has no date and no version. The parameters its text names are given with the default of the release
    // `param_doc` reads, so a figure the page states can be set against the firmware's own.
    let kind = vehicle_kind(frame);
    let mut named: Vec<String> = Vec::new();
    for word in slice.text.split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')) {
        if word.len() >= 5 && word.contains('_') && word.starts_with(|c: char| c.is_ascii_uppercase()) && !named.iter().any(|n| n.starts_with(&format!("{word} "))) {
            if let Some((value, _)) = sitl_default(kind, word) {
                named.push(format!("{word} {value}"));
            }
        }
        if named.len() >= 16 {
            break;
        }
    }
    let release_defaults = named.join(", ");
    // A page found by its text only mentions the words: the titles that share a word with the query are the other
    // pages the query can mean.
    let other_pages = if titled.is_none() {
        // One shared word out of three or more is a page about something else: `GPS` in a query about an EKF.
        let words = query.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 2).count();
        near_pages_sharing(&pages, query, 7, if words >= 3 { 2 } else { 1 }).into_iter().filter(|t| *t != title).take(6).collect::<Vec<_>>().join(" | ")
    } else {
        String::new()
    };
    let defaults_from = sitl_default(kind, "SCR_ENABLE").map(|(_, from)| from).unwrap_or_default();
    render_doc("page", &[
        ("ok", "true"),
        ("known", if slice.text.is_empty() { "false" } else { "" }),
        ("query", query),
        ("title", &title),
        ("site", site),
        ("found_by", if titled.is_some() { "" } else { "page text" }),
        ("source", &url),
        ("offset", &offset_s),
        ("next_offset", &next_s),
        ("other_pages", &other_pages),
        ("release_defaults", &release_defaults),
        ("release_defaults_from", if release_defaults.is_empty() { "" } else { &defaults_from }),
        ("note", note!(
            "Official docs text is a general reference, not tied to the installed firmware. The page carries no date and no version: a default or a limit it states can be from another release, and it can name a parameter, a unit or a value as an older release did; the `legacy` skill lists the renamed parameters.",
            "A method in that text is a general procedure. It does not show that a term caused an error in a log.",
            "`found_by`: no page title has the query's words, and this is the page whose text holds them, which can be a page that only mentions them.",
            "`other_pages`: the titles that share a word with the query; one of them as `query` opens that page.",
            "`release_defaults`: the default of each parameter the text names, as release_defaults_from holds it; where the page and that value differ, the value is the firmware's.",
            "`offset`: this slice starts there; offset 0 is the beginning of the page.",
            "`next_offset`: the rest of this same page: pass it as `offset` with the same query.",
            "`next_offset` null: this slice reached the end of the page.",
        )),
    ], Some(&slice.text))
}

/// Page names and the Sphinx term table of one docs site: each stemmed word and the pages that have it.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct TermIndex {
    docnames: Vec<String>,
    titles: Vec<String>,
    terms: HashMap<String, Vec<usize>>,
}

static WIKI_TERMS: Mutex<Option<HashMap<String, TermIndex>>> = Mutex::new(None);

fn wiki_terms(site: &str) -> Result<TermIndex, String> {
    if let Ok(guard) = WIKI_TERMS.lock() {
        if let Some(hit) = guard.as_ref().and_then(|map| map.get(site)) {
            return Ok(hit.clone());
        }
    }
    let path = data_dir().join("cache").join(format!("wiki-{site}-terms-v2.json"));
    let fresh = fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 7 * 24 * 3600);
    let cached = if fresh { fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<TermIndex>(&text).ok()) } else { None };
    let index = match cached {
        Some(index) => index,
        None => {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
            let response = agent.get(&format!("https://ardupilot.org/{site}/searchindex.js")).call().map_err(|e| e.to_string())?;
            let index = term_index(&read_body(response, 48 * 1024 * 1024)?)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).ok();
            }
            fs::write(&path, serde_json::to_string(&index).unwrap_or_default()).ok();
            index
        }
    };
    if let Ok(mut guard) = WIKI_TERMS.lock() {
        guard.get_or_insert_with(HashMap::new).insert(site.to_string(), index.clone());
    }
    Ok(index)
}

/// `Search.setIndex({...})` to the page names, titles, and term table. A term maps to one page number or a list.
fn term_index(raw: &str) -> Result<TermIndex, String> {
    let from = raw.find('(').map(|i| i + 1).unwrap_or(0);
    let to = raw.rfind(')').filter(|&i| i > from).unwrap_or(raw.len());
    let index: Value = serde_json::from_str(&raw[from..to]).map_err(|e| format!("docs index: {e}"))?;
    let strings = |key: &str| -> Vec<String> {
        index[key].as_array().map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
    };
    let page_list = |pages: &Value| -> Vec<usize> {
        match pages {
            Value::Array(items) => items.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect(),
            other => other.as_u64().map(|n| vec![n as usize]).unwrap_or_default(),
        }
    };
    let mut terms: HashMap<String, Vec<usize>> = index["terms"]
        .as_object()
        .ok_or_else(|| "docs index has no term table".to_string())?
        .iter()
        .map(|(term, pages)| (term.clone(), page_list(pages)))
        .collect();
    // Sphinx keeps the words of titles and headings apart: "DShot ESCs" is under `dshot` only in `titleterms`.
    if let Some(titled) = index["titleterms"].as_object() {
        for (term, pages) in titled {
            let list = terms.entry(term.clone()).or_default();
            for page in page_list(pages) {
                if !list.contains(&page) {
                    list.push(page);
                }
            }
        }
    }
    Ok(TermIndex { docnames: strings("docnames"), titles: strings("titles"), terms })
}

const STOP_WORDS: &[&str] = &["a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "it", "not", "of", "on", "or", "the", "this", "to", "was", "with"];

/// The term the index keeps for a word. Sphinx keeps Porter stems: the word itself, the word cut by a suffix of up
/// to four letters, or with a last y as i (battery is batteri).
fn index_term<'a>(terms: &'a HashMap<String, Vec<usize>>, word: &str) -> Option<&'a str> {
    if let Some((term, _)) = terms.get_key_value(word) {
        return Some(term);
    }
    if let Some(stem) = word.strip_suffix('y') {
        if let Some((term, _)) = terms.get_key_value(&format!("{stem}i")) {
            return Some(term);
        }
    }
    let chars: Vec<char> = word.chars().collect();
    for cut in 1..=4usize.min(chars.len().saturating_sub(2)) {
        let stem: String = chars[..chars.len() - cut].iter().collect();
        if let Some((term, _)) = terms.get_key_value(&stem) {
            return Some(term);
        }
    }
    None
}

/// Pages that have all or all but one of the query's words, rarer words counting more. Words on most pages say nothing.
fn fulltext_candidates(index: &TermIndex, query: &str, n: usize) -> Vec<usize> {
    let total = index.docnames.len().max(1) as f64;
    let mut words: Vec<String> = query
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| w.len() > 1 && !STOP_WORDS.contains(w))
        .map(str::to_string)
        .collect();
    words.dedup();
    let mut cover: HashMap<usize, (usize, f64)> = HashMap::new();
    let mut used = 0usize;
    for word in &words {
        let Some(term) = index_term(&index.terms, word) else { continue };
        let pages = &index.terms[term];
        if pages.is_empty() || pages.len() as f64 > total * 0.6 {
            continue;
        }
        used += 1;
        let weight = (total / pages.len() as f64).ln();
        for &page in pages {
            let entry = cover.entry(page).or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += weight;
        }
    }
    let Some(best) = cover.values().map(|(hits, _)| *hits).max() else { return Vec::new() };
    if used == 0 || best * 3 < used * 2 {
        return Vec::new();
    }
    // The term table misses words now and then (a page that says "AHRS type" may lack `type`), so a page may miss one.
    let need = best.saturating_sub(1).max(used.div_ceil(3) * 2).clamp(1, best);
    let mut ranked: Vec<(usize, f64)> = cover.into_iter().filter(|(_, (hits, _))| *hits >= need).map(|(page, (_, weight))| (page, weight)).collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    // Many pages mention "bi-directional DShot" in passing and one is titled DShot ESCs: up to 8 pages whose title has
    // a query word come first and win a tie of text scores; the rarest-word pages follow, so a message text still
    // finds the page that quotes it.
    let titled: Vec<usize> = ranked
        .iter()
        .filter(|(page, _)| {
            let title = tokens(index.titles.get(*page).map(String::as_str).unwrap_or(""));
            words.iter().any(|word| title.iter().any(|t| t == word || (word.len() >= 4 && t.starts_with(word.as_str()))))
        })
        .take(8)
        .map(|(page, _)| *page)
        .collect();
    let mut picked = titled.clone();
    picked.extend(ranked.iter().map(|(page, _)| *page).filter(|page| !titled.contains(page)).take(n));
    picked
}

static ARTICLES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The text of a docs page, kept for the last pages read: a text search reads the same few pages again.
fn cached_article(url: &str) -> Option<String> {
    if let Some((_, article)) = ARTICLES.lock().ok()?.iter().find(|(u, _)| u == url) {
        return Some(article.clone());
    }
    let article = html_article(&get_text(url).ok()?);
    if let Ok(mut kept) = ARTICLES.lock() {
        if kept.len() >= 64 {
            kept.remove(0);
        }
        kept.push((url.to_string(), article.clone()));
    }
    Some(article)
}

/// A page whose text has the query, when no title does: the term table picks a few pages, and the page whose own text
/// holds the whole phrase, or else the paragraph with the most of its words, is the one opened.
fn fulltext_page(site: &str, query: &str) -> Option<(String, String, String)> {
    let index = wiki_terms(site).ok()?;
    let keep_archived = wants_archived(query);
    let picked: Vec<usize> = fulltext_candidates(&index, query, 24)
        .into_iter()
        .filter(|page| keep_archived || !index.titles.get(*page).is_some_and(|title| archived(title)))
        .collect();
    let fetched: Vec<Option<(i32, usize, String)>> = std::thread::scope(|scope| {
        let jobs: Vec<_> = picked
            .iter()
            .map(|&page| {
                let docname = index.docnames.get(page).cloned();
                scope.spawn(move || {
                    let docname = docname?;
                    let article = cached_article(&format!("https://ardupilot.org/{site}/{docname}.html"))?;
                    let (score, _) = best_line(&article, query)?;
                    Some((score, page, article))
                })
            })
            .collect();
        jobs.into_iter().map(|job| job.join().ok().flatten()).collect()
    });
    // Between pages whose best line is as good, the one whose title has a word of the query is the page about it:
    // a board page says "powering the flight controller" in one line, and `Powering the Pixhawk` is the topic.
    // Then the first candidate wins: candidates come with the rarest words first.
    let words: Vec<String> = query.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 3).map(str::to_ascii_lowercase).collect();
    let in_title = |page: usize| -> i32 {
        let title = index.titles.get(page).map(|t| t.to_ascii_lowercase()).unwrap_or_default();
        words.iter().filter(|w| title.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t.starts_with(w.as_str()))).count() as i32
    };
    let (_, page, article) = fetched.into_iter().flatten().fold(None::<(i32, usize, String)>, |best, next| match best {
        Some(top) if (top.0, in_title(top.1)) >= (next.0, in_title(next.1)) => Some(top),
        _ => Some(next),
    })?;
    let docname = index.docnames.get(page)?.clone();
    let title = index.titles.get(page).cloned().unwrap_or_else(|| docname.clone());
    Some((docname, title, article))
}

static WIKI_PAGES: Mutex<Option<HashMap<String, Vec<(String, String)>>>> = Mutex::new(None);

fn wiki_pages(site: &str) -> Result<Vec<(String, String)>, String> {
    if let Ok(guard) = WIKI_PAGES.lock() {
        if let Some(hit) = guard.as_ref().and_then(|map| map.get(site)) {
            return Ok(hit.clone());
        }
    }
    let raw = cached_searchindex(site)?;
    let docs = json_string_array(&raw, "docnames").ok_or_else(|| "docs index has no page names".to_string())?;
    let titles = json_string_array(&raw, "titles").unwrap_or_default();
    let pages: Vec<(String, String)> = docs.into_iter().enumerate().map(|(i, doc)| {
        let title = titles.get(i).cloned().unwrap_or_else(|| doc.clone());
        (doc, title)
    }).collect();
    if pages.is_empty() {
        return Err("docs index has no pages".into());
    }
    if let Ok(mut guard) = WIKI_PAGES.lock() {
        guard.get_or_insert_with(HashMap::new).insert(site.to_string(), pages.clone());
    }
    Ok(pages)
}

fn cached_searchindex(site: &str) -> Result<String, String> {
    let path = data_dir().join("cache").join(format!("wiki-{site}-pages.json"));
    let legacy = data_dir().join("cache").join(format!("wiki-{site}-searchindex.js"));
    if let Some(text) = fresh_page_list(&path).or_else(|| fresh_page_list(&legacy)) {
        if legacy.exists() && path != legacy {
            fs::write(&path, &text).ok();
            fs::remove_file(&legacy).ok();
        }
        return Ok(text);
    }
    let url = format!("https://ardupilot.org/{site}/searchindex.js");
    let text = fetch_index_head(&url)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&path, &text).map_err(|e| e.to_string())?;
    fs::remove_file(&legacy).ok();
    Ok(text)
}

fn fresh_page_list(path: &std::path::Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    if modified.elapsed().map(|d| d.as_secs() >= 7 * 24 * 3600).unwrap_or(true) {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    read_index_head(file).ok()
}

fn fetch_index_head(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build();
    match agent.get(url).call() {
        Ok(response) => read_index_head(response.into_reader()),
        Err(ureq::Error::Status(code, _)) => Err(format!("http {code}")),
        Err(err) => Err(err.to_string()),
    }
}

/// Page names and titles only. The Sphinx term table is the rest of the file and is not kept.
fn read_index_head(mut reader: impl Read) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let cap = 3 * 1024 * 1024;
    loop {
        let n = reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if head_ready(&buf) || buf.len() >= cap {
            break;
        }
    }
    compact_index(&String::from_utf8_lossy(&buf))
}

fn head_ready(buf: &[u8]) -> bool {
    let text = String::from_utf8_lossy(buf);
    json_string_array(&text, "docnames").is_some() && json_string_array(&text, "titles").is_some()
}

fn compact_index(text: &str) -> Result<String, String> {
    let docs = json_string_array(text, "docnames").ok_or_else(|| "docs index has no page names".to_string())?;
    let titles = json_string_array(text, "titles").unwrap_or_default();
    if docs.is_empty() {
        return Err("docs index has no pages".into());
    }
    Ok(json!({ "docnames": docs, "titles": titles }).to_string())
}

/// An "Archived:" page describes hardware or firmware ArduPilot no longer supports.
fn archived(title: &str) -> bool {
    title.trim_start().to_ascii_lowercase().starts_with("archived")
}

/// A query that names the archive may open archived pages.
fn wants_archived(query: &str) -> bool {
    query.to_ascii_lowercase().contains("archive")
}

/// The pages a query may open: archived pages only when the query asks for them.
fn current_pages(pages: Vec<(String, String)>, query: &str) -> Vec<(String, String)> {
    if wants_archived(query) {
        return pages;
    }
    pages.into_iter().filter(|(_, title)| !archived(title)).collect()
}

/// The page whose title (or docname) has the query's words. `all` asks for every word; without it most of them do.
/// A tie goes to the shorter title: "ESC Telemetry" before "ESC Telemetry Based Harmonic Notch Setup".
fn best_page(pages: &[(String, String)], query: &str, all: bool) -> Option<(String, String)> {
    let q = query.to_ascii_lowercase();
    let words: Vec<&str> = q.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 1).collect();
    let mut best: Option<(i32, usize)> = None;
    let mut matched_all = false;
    for (i, (doc, title)) in pages.iter().enumerate() {
        let hay = format!("{title} {doc}").to_ascii_lowercase();
        // Whole words: `rat` from ATC_RAT_RLL_SMAX is not inside `configuration`. A word of four letters or more
        // also matches the start of a longer one (`stabilize` in `stabilize-mode`, `oscillat` in `oscillation`).
        let tokens: Vec<&str> = hay.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
        let has = |word: &str| tokens.iter().any(|t| *t == word || (word.len() >= 4 && t.starts_with(word)));
        let mut score = 0;
        if hay.contains(&q) {
            score += 40;
        }
        if title.eq_ignore_ascii_case(query) {
            score += 20;
        }
        let found = words.iter().filter(|word| has(word)).count();
        score += 8 * found as i32;
        if doc.contains("mode") && words.iter().any(|word| has(word)) {
            score += 12;
        }
        if all && found < words.len() {
            continue;
        }
        let shorter = best.is_some_and(|(s, at)| s == score && title.len() < pages[at].1.len());
        if score > best.map(|(s, _)| s).unwrap_or(0) || shorter {
            best = Some((score, i));
            matched_all = found == words.len();
        }
    }
    if all && !matched_all {
        return None;
    }
    // Most of the words: "lua battery" is not a page about some battery that never says Lua.
    let need = 8 * (words.len() / 2 + 1) as i32;
    best.filter(|(score, _)| *score >= need).map(|(_, i)| pages[i].clone())
}

/// Page titles that share at least one word with the query, most shared first.
fn near_pages(pages: &[(String, String)], query: &str, n: usize) -> Vec<String> {
    near_pages_sharing(pages, query, n, 1)
}

/// The same, with the least number of query words a title has to share.
fn near_pages_sharing(pages: &[(String, String)], query: &str, n: usize, least: usize) -> Vec<String> {
    let q = query.to_ascii_lowercase();
    let words: Vec<&str> = q.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 2).collect();
    let mut scored: Vec<(usize, &str)> = pages
        .iter()
        .filter_map(|(doc, title)| {
            let hay = format!("{title} {doc}").to_ascii_lowercase();
            let tokens: Vec<&str> = hay.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
            // A word of the query can be a title word run together with another, as `compassmot` holds `compass`.
            let hits = words.iter().filter(|w| tokens.iter().any(|t| t == *w || (w.len() >= 4 && t.starts_with(*w)) || (t.len() >= 5 && w.starts_with(t)))).count();
            (hits >= least.min(words.len()).max(1)).then_some((hits, title.as_str()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    let mut out: Vec<String> = Vec::new();
    for (_, title) in scored {
        if !out.iter().any(|t| t == title) {
            out.push(title.to_string());
        }
        if out.len() >= n {
            break;
        }
    }
    out
}

fn json_string_array(text: &str, key: &str) -> Option<Vec<String>> {
    let marker = format!("\"{key}\":");
    let at = text.find(&marker)?;
    let rest = text.get(at + marker.len()..)?;
    let start = rest.find('[')?;
    let slice = rest.get(start..)?;
    let end = match_json_bracket(slice)?;
    serde_json::from_str(&slice[..=end]).ok()
}

fn match_json_bracket(slice: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escape = false;
    for (i, c) in slice.char_indices() {
        if in_str {
            if escape {
                escape = false;
                continue;
            }
            if c == '\\' {
                escape = true;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn html_article(html: &str) -> String {
    let start = html.find("role=\"main\"").and_then(|at| Some(at + html[at..].find('>')? + 1)).unwrap_or(0);
    let slice = &html[start..];
    let end = slice.find("<footer").unwrap_or(slice.len());
    html_text(&slice[..end])
}

const EXCERPT_CAP: usize = 8_000;

struct DocSlice {
    text: String,
    offset: usize,
    next_offset: Option<usize>,
}

/// The first slice starts at the paragraph that mentions the query. A later offset continues through the page.
fn article_window(article: &str, query: &str, offset: Option<usize>) -> DocSlice {
    let total = article.chars().count();
    let start = match offset {
        Some(at) => at.min(total),
        None => best_line(article, query).map(|(_, at)| at).unwrap_or(0),
    };
    let end = (start + EXCERPT_CAP).min(total);
    let text: String = article.chars().skip(start).take(end - start).collect();
    DocSlice {
        text,
        offset: start,
        next_offset: (end < total).then_some(end),
    }
}

fn tokens(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well three lines of a page hold the query: each query word they have, and twice the longest run of query
/// words in the query's order ("GPS x: Bad fix" has the run "bad fix" of "GPS 1: Bad fix").
fn lines_score(lines: &[String], query: &[String]) -> i32 {
    let words: Vec<&String> = query.iter().filter(|w| w.len() > 1 && !STOP_WORDS.contains(&w.as_str())).collect();
    let have: Vec<String> = lines.iter().flat_map(|line| tokens(line)).collect();
    let found = words.iter().filter(|w| have.contains(w)).count() as i32;
    if found == 0 {
        return 0;
    }
    let mut run = 0;
    for line in lines {
        let line = tokens(line);
        for from in 0..query.len() {
            for to in (from + run + 1)..=query.len() {
                if line.windows(to - from).any(|w| w == &query[from..to]) {
                    run = to - from;
                } else {
                    break;
                }
            }
        }
    }
    found + 2 * run as i32
}

/// The line of the page that best holds the query, with its score and its character offset, starting up to two short
/// lines before it for context. The page text has a line per cell or sentence, so a line is a better unit than a paragraph.
fn best_line(article: &str, query: &str) -> Option<(i32, usize)> {
    let query = tokens(query);
    let lines: Vec<&str> = article.lines().collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0usize;
    for line in &lines {
        starts.push(at);
        at += line.chars().count() + 1;
    }
    let mut best: Option<(i32, usize)> = None;
    for i in 0..lines.len() {
        // A window starts at a line that has a query word, so the excerpt does not open on text before the match.
        if lines_score(&[lines[i].to_string()], &query) == 0 {
            continue;
        }
        let window: Vec<String> = lines[i..(i + 3).min(lines.len())].iter().map(|l| l.to_string()).collect();
        let score = lines_score(&window, &query);
        if score > 0 && best.is_none_or(|(top, _)| score > top) {
            // Up to two lines before it, unless they are long: the match stays near the top of the excerpt.
            let from = (i.saturating_sub(2)..=i).find(|&j| starts[i] - starts[j] <= 300).unwrap_or(i);
            best = Some((score, starts[from]));
        }
    }
    best
}

pub fn source(frame: &str, path: &str, start_line: i64, end_line: Option<i64>) -> Value {
    let path = path.trim().trim_start_matches('/');
    if !allowed_path(path) {
        return render_doc("file", &[
            ("ok", "false"),
            ("error", "path must stay inside ArduCopter, ArduPlane, Rover, or libraries"),
        ], None);
    }
    let (tag, vehicle) = source_tag(path_frame(frame, path));
    let tag = tag.as_str();
    let spelled = tree_spelling(tag, path);
    let path = spelled.as_str();
    let url = format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{tag}/{path}");
    let text = match get_source(&url) {
        Ok(text) => text,
        Err(error) => {
            // A path that is not in the tree: the files of that name elsewhere, so the next call reads the right one.
            let name = path.rsplit('/').next().unwrap_or(path);
            let stem = name.split('.').next().unwrap_or(name);
            let near = source_tree(tag)
                .map(|tree| tree.into_iter().filter(|p| allowed_path(p) && !p.ends_with('/') && glob_name(p, &format!("*{stem}*"))).take(10).collect::<Vec<_>>())
                .unwrap_or_default();
            let near = near.join(", ");
            let mut rows = vec![("ok", "false"), ("error", error.as_str()), ("requested", path), ("resolved", tag)];
            if !near.is_empty() {
                rows.push(("same_name_elsewhere", near.as_str()));
            }
            return render_doc("file", &rows, None);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let slice = line_window(&lines, start_line, end_line);
    source_slice(path, tag, vehicle, &url, &slice)
}

const FIND_CAP: usize = 60;

/// Like `find -iname`: the files and folders whose name matches, anywhere under a folder (or the whole source), from the
/// tag's tree that is already cached, so a class or a feature is found by its name instead of a guessed path.
/// With no file or folder of that name, a name that can be a function, a variable or a message (letters, digits,
/// `_` and `::`) is searched for in the text, as `grep` would, and the result says so.
pub fn source_find(frame: &str, under: &str, name: &str, progress: &dyn Fn(&str) -> bool) -> Value {
    let under = under.trim().trim_start_matches('/');
    let (tag, _) = source_tag(path_frame(frame, under));
    let tag = tag.as_str();
    let glob = if name.contains('*') { name.to_string() } else { format!("*{name}*") };
    let tree = match source_tree(tag) {
        Ok(tree) => tree,
        Err(error) => return render_doc("listing", &[("ok", "false"), ("error", &error), ("find", name), ("resolved", tag)], None),
    };
    let prefix = if under.is_empty() { String::new() } else { format!("{}/", under.trim_end_matches('/')) };
    let found: Vec<String> = tree
        .into_iter()
        .filter(|p| allowed_path(p) && p.starts_with(&prefix) && glob_name(p, &glob))
        .filter(|p| !p.contains("/examples/") && !p.contains("/tests/"))
        .collect();
    if found.is_empty() {
        let symbol = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':');
        if symbol {
            let place: Vec<String> = if prefix.is_empty() { Vec::new() } else { vec![prefix.clone()] };
            let searched = source_search(frame, &place, None, name, 0, progress);
            if let Some(text) = searched.as_str() {
                let said = format!("<search>\nfind: {name}\nfound_by: grep, as no file or folder has that name\n");
                return Value::String(text.replacen("<search>\n", &said, 1));
            }
            return searched;
        }
        return render_doc("listing", &[
            ("ok", "false"),
            ("error", "no file or folder of that name"),
            ("find", name),
            ("under", under),
            ("resolved", tag),
        ], None);
    }
    let count = found.len().to_string();
    let more = found.len() > FIND_CAP;
    let names = found.into_iter().take(FIND_CAP).collect::<Vec<_>>().join("\n");
    let mut rows = vec![("ok", "true"), ("find", name), ("resolved", tag), ("count", count.as_str())];
    if more {
        rows.push(("note", "only the first 60 are listed: a longer name or a folder narrows it"));
    }
    render_doc("listing", &rows, Some(&names))
}

fn source_slice(path: &str, tag: &str, vehicle: &str, url: &str, slice: &LineSlice) -> Value {
    let start = slice.start.to_string();
    let end = slice.end.to_string();
    let next = slice.next_line.map(|line| line.to_string()).unwrap_or_default();
    let count = slice.line_count.to_string();
    render_doc("file", &[
        ("ok", "true"),
        ("requested", path),
        ("resolved", tag),
        ("vehicle", vehicle),
        ("firmware", &firmware_basis(vehicle)),
        ("source", url),
        ("start_line", &start),
        ("end_line", &end),
        ("next_line", &next),
        ("line_count", &count),
        ("note", note!(
            "`firmware`: which release this tag is and why. A custom build on the vehicle can differ from it.",
            "`next_line`: the following line in this file; line_count is the whole file.",
        )),
    ], Some(&slice.text))
}

/// Lines one file read returns at most: most ArduPilot source files fit whole.
const SOURCE_LINES: usize = 600;
const MIN_WINDOW: usize = 150;

struct LineSlice {
    start: usize,
    end: usize,
    text: String,
    next_line: Option<usize>,
    line_count: usize,
}

fn line_window(lines: &[&str], start_line: i64, end_line: Option<i64>) -> LineSlice {
    let line_count = lines.len();
    if line_count == 0 {
        return LineSlice { start: 1, end: 0, text: String::new(), next_line: None, line_count: 0 };
    }
    let mut start = (start_line.max(1) as usize).min(line_count);
    let mut requested_end = end_line
        .map(|line| (line.max(start_line.max(1)) as usize).max(start))
        .unwrap_or(start + SOURCE_LINES - 1)
        .min(line_count);
    // A narrow range is widened around its middle: reading a function 40 lines at a time costs a call per window.
    if requested_end + 1 - start < MIN_WINDOW {
        let middle = (start + requested_end) / 2;
        start = middle.saturating_sub(MIN_WINDOW / 2).max(1);
        requested_end = (start + MIN_WINDOW - 1).min(line_count);
        start = requested_end.saturating_sub(MIN_WINDOW - 1).max(1);
    }
    let end = (start + SOURCE_LINES - 1).min(requested_end);
    let text = lines[start - 1..end].join("\n");
    let next_line = (end < line_count).then_some(end + 1);
    LineSlice { start, end, text, next_line, line_count }
}

const SOURCE_CAP: usize = 8;

pub fn source_many(frame: &str, paths: &[(String, i64, Option<i64>)]) -> Value {
    if paths.is_empty() {
        return render_doc("call", &[("ok", "false"), ("error", "pass at least one path")], None);
    }
    let take = paths.len().min(SOURCE_CAP);
    // Several files share the one-call budget of 500 lines; a file given its own `end_line` keeps it.
    let share = (500 / take.max(1)).max(60) as i64;
    let files: Vec<Value> = paths.iter().take(take)
        .map(|(path, line, end)| source(frame, path, *line, end.or(if take > 1 { Some(line + share - 1) } else { None })))
        .collect();
    let remaining = paths.iter().skip(take).map(|(path, _, _)| path.as_str()).collect::<Vec<_>>().join(", ");
    let sections: Vec<String> = files.iter().filter_map(|file| file.as_str().map(str::to_string)).collect();
    // One file needs no head: the file section says it all.
    if sections.len() == 1 && remaining.is_empty() {
        return Value::String(sections[0].clone());
    }
    let mut head = vec![("count".to_string(), sections.len().to_string())];
    if !remaining.is_empty() {
        head.push(("remaining".to_string(), remaining));
    }
    Value::String(join_sections(&head, &sections))
}

/// Whether `path`, written without a trailing `/`, is a folder of the tree: `libraries/AP_Motors` is listed, not read.
/// When the tree cannot be read, a last name without a `.` counts as a folder.
pub fn source_is_folder(frame: &str, path: &str) -> bool {
    let path = path.trim().trim_start_matches('/').trim_end_matches('/');
    if path.is_empty() || path.contains('*') {
        return false;
    }
    let folder = format!("{path}/");
    let (tag, _) = source_tag(path_frame(frame, &folder));
    match source_tree(&tag) {
        Ok(tree) => tree.iter().any(|p| p.eq_ignore_ascii_case(&folder)),
        Err(_) => !path.rsplit('/').next().unwrap_or(path).contains('.'),
    }
}

pub fn source_glob(frame: &str, pattern: &str) -> Value {
    let (tag, _) = source_tag(path_frame(frame, pattern));
    let tag = tag.as_str();
    let (dir, file_glob) = match split_glob(pattern) {
        Ok(parts) => parts,
        Err(error) => return render_doc("listing", &[("ok", "false"), ("error", &error), ("glob", pattern)], None),
    };
    let matched = match glob_files(tag, &dir, &file_glob) {
        Ok(paths) => paths,
        Err(error) => return render_doc("listing", &[
            ("ok", "false"),
            ("error", &error),
            ("glob", pattern),
            ("resolved", tag),
        ], None),
    };
    if matched.is_empty() {
        return render_doc("listing", &[
            ("ok", "false"),
            ("error", "no files matched"),
            ("glob", pattern),
            ("resolved", tag),
        ], None);
    }
    // A glob names the files; reading them is `path` or `paths`, so one call does not pour out a directory.
    let count = matched.len().to_string();
    let names = matched.join("
");
    render_doc("listing", &[
        ("ok", "true"),
        ("glob", pattern),
        ("resolved", tag),
        ("count", &count),
        ("note", "content lists the matching files, one repository path per line. Each is a `path` for this tool. A path ending in `/` is a folder: list it with a glob of that folder."),
    ], Some(&names))
}

/// Files one search reads, fetched side by side: a vehicle folder such as `ArduCopter/` has about a hundred.
const SEARCH_FILES: usize = 150;
const SEARCH_HITS: usize = 80;
/// Lines shown around each hit at most, and lines a search with context returns in all.
const SEARCH_CONTEXT: usize = 40;
const SEARCH_MIN_CONTEXT: usize = 20;
/// Hits in all that come with their whole function, without `context`.
const FEW_HITS: usize = 3;
const NEAR_LINES: usize = 10;

/// The lines of the function or block around line `i`: from its signature, a line at the left margin, to the `}` at
/// the left margin that closes it, at most 150 lines; ten lines either side when the block is longer or has no such edges.
fn enclosing_block(lines: &[&str], i: usize) -> (usize, usize) {
    let last = lines.len().saturating_sub(1);
    let at_margin = |line: &str| line.chars().next().is_some_and(|c| !c.is_whitespace());
    let mut start = None;
    for j in (i.saturating_sub(MIN_WINDOW)..=i).rev() {
        let line = lines[j];
        if j < i && line.starts_with('}') {
            start = Some(j + 1);
            break;
        }
        if at_margin(line) && !line.starts_with(['#', '/', '{', '}', '*']) && line.contains('(') {
            start = Some(j);
            break;
        }
    }
    let end = (i..=(i + MIN_WINDOW).min(last)).find(|&k| lines[k].starts_with('}'));
    match (start, end) {
        (Some(from), Some(to)) if to - from < MIN_WINDOW => (from, to),
        // A declaration in a header, a table, or a function longer than the window: the lines near the hit.
        _ => (i.saturating_sub(NEAR_LINES), (i + NEAR_LINES).min(last)),
    }
}
const SEARCH_LINES: usize = 300;

/// The lines of these files, or of the files a glob lists, that contain the pattern: case-insensitive text, `|` between
/// alternatives. Each hit is `path:line: text`, so the model reads around a line instead of paging through a file.
/// `progress` gets a line to show while the release's source downloads, and returns false to stop waiting.
pub fn source_search(frame: &str, paths: &[String], glob: Option<&str>, pattern: &str, context: usize, progress: &dyn Fn(&str) -> bool) -> Value {
    let context = if context == 0 { 0 } else { context.clamp(SEARCH_MIN_CONTEXT, SEARCH_CONTEXT) };
    let first = paths.first().map(String::as_str).or(glob).unwrap_or("");
    let (tag, kind) = source_tag(path_frame(frame, first));
    let tag = tag.as_str();
    let needles: Vec<String> = pattern.split('|').map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty()).collect();
    if needles.is_empty() {
        return render_doc("search", &[("ok", "false"), ("error", "pattern is empty")], None);
    }
    let shown = |bytes: u64, total: u64| match total {
        0 => progress(&format!("preparing the source of {tag}, once for this release")),
        _ => progress(&format!("downloading the source of {tag}: {} of about {total} MB", bytes / 1_000_000)),
    };
    let mut files: Vec<String> = Vec::new();
    for path in paths.iter().map(|p| p.trim().trim_start_matches('/').to_string()) {
        // A folder given as a path is searched as its files.
        if path.ends_with('/') {
            if let Some(all) = local_files(tag, &path) {
                files.extend(all);
                continue;
            }
            match list_dir(tag, &path) {
                Ok(listed) if listed.iter().any(|p| !p.ends_with('/')) => files.extend(listed.into_iter().filter(|p| !p.ends_with('/'))),
                Ok(_) => match source_archive::wait_ready(tag, WHOLE_TREE_WAIT, &shown).ok().and_then(|_| local_files(tag, &path)) {
                    Some(all) => files.extend(all),
                    None => return render_doc("search", &[("ok", "false"), ("error", "this folder holds only folders, and its files are not on this device yet; a glob such as `folder/*/name` searches inside them"), ("path", &path), ("resolved", tag)], None),
                },
                Err(error) => return render_doc("search", &[("ok", "false"), ("error", &error), ("path", &path), ("resolved", tag)], None),
            }
        } else {
            files.push(tree_spelling(tag, &path));
        }
    }
    if let Some(glob) = glob {
        let (dir, file_glob) = match split_glob(glob) {
            Ok(parts) => parts,
            Err(error) => return render_doc("search", &[("ok", "false"), ("error", &error), ("glob", glob)], None),
        };
        match glob_files(tag, &dir, &file_glob) {
            Ok(listed) => files.extend(listed.into_iter().filter(|path| !path.ends_with('/'))),
            Err(error) => return render_doc("search", &[("ok", "false"), ("error", &error), ("glob", glob), ("resolved", tag)], None),
        }
    }
    let named = !files.is_empty() || glob.is_some();
    if !named {
        match source_archive::wait_ready(tag, WHOLE_TREE_WAIT, &shown) {
            Ok(_) => files = local_files(tag, "").unwrap_or_default(),
            Err(error) => {
                let error = format!("{error}; a folder in `in`, such as `libraries/AP_Motors/`, searches now");
                return render_doc("search", &[("ok", "false"), ("error", &error), ("pattern", pattern), ("resolved", tag)], None);
            }
        }
    }
    files.retain(|path| allowed_path(path) && !binary_path(path));
    if files.is_empty() {
        return render_doc("search", &[("ok", "false"), ("error", "the files to search are inside ArduCopter, ArduPlane, Rover, or libraries")], None);
    }
    // Files on disk are searched all; files fetched one by one are capped.
    let local = source_archive::ready(tag).is_some();
    let skipped: Vec<String> = if local { Vec::new() } else { files.split_off(files.len().min(SEARCH_FILES)) };
    let mut hits: Vec<String> = Vec::new();
    let mut found = 0usize;
    let mut more = 0usize;
    let mut failed: Vec<String> = Vec::new();
    let mut read: Vec<(String, String, Vec<usize>)> = Vec::new();
    let fetched: Vec<(String, Result<String, String>)> = if local {
        files
            .iter()
            .map(|path| {
                let text = source_archive::read(tag, path)
                    .map(Ok)
                    .unwrap_or_else(|| get_source(&format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{tag}/{path}")));
                (path.clone(), text)
            })
            .collect()
    } else { std::thread::scope(|scope| {
        let mut out = Vec::new();
        for chunk in files.chunks(16) {
            let jobs: Vec<_> = chunk
                .iter()
                .map(|path| {
                    let url = format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{tag}/{path}");
                    (path.clone(), scope.spawn(move || get_source(&url)))
                })
                .collect();
            out.extend(jobs.into_iter().map(|(path, job)| (path, job.join().unwrap_or_else(|_| Err("read failed".into())))));
        }
        out
    }) };
    for (path, text) in fetched {
        let Ok(text) = text else {
            failed.push(path.clone());
            continue;
        };
        let matched: Vec<usize> = text
            .lines()
            .enumerate()
            .filter(|(_, line)| {
                let low = line.to_ascii_lowercase();
                needles.iter().any(|n| low.contains(n.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
        read.push((path, text, matched));
    }
    // A few hits come with the function around each: the model read that function with a second call anyway.
    let whole = context == 0 && (1..=FEW_HITS).contains(&read.iter().map(|(_, _, m)| m.len()).sum::<usize>());
    // Three whole functions fit; a search with context over many hits stops sooner and says how many it left out.
    let line_cap = if whole { FEW_HITS * MIN_WINDOW } else { SEARCH_LINES };
    for (path, text, matched) in &read {
        let lines: Vec<&str> = text.lines().collect();
        let matched = matched.clone();
        if context == 0 && !whole {
            for i in matched {
                if found >= SEARCH_HITS {
                    more += 1;
                    continue;
                }
                found += 1;
                let shown: String = lines[i].trim().chars().take(200).collect();
                hits.push(format!("{path}:{}: {shown}", i + 1));
            }
            continue;
        }
        // With context: each hit with the lines around it; ranges that touch are one block, `--` between blocks.
        // Hit lines read `path:N: text`, the lines around them `path:N- text`, as grep prints them.
        let mut last_end: Option<usize> = None;
        for i in matched {
            if found >= SEARCH_HITS || hits.len() >= line_cap {
                more += 1;
                continue;
            }
            found += 1;
            let (from, to) = if whole {
                enclosing_block(&lines, i)
            } else {
                (i.saturating_sub(context), (i + context).min(lines.len().saturating_sub(1)))
            };
            let from = from.max(last_end.map_or(0, |e| e + 1));
            if last_end.is_some_and(|e| from > e + 1) || (last_end.is_none() && !hits.is_empty()) {
                hits.push("--".into());
            }
            for (j, line) in lines.iter().enumerate().take(to + 1).skip(from) {
                if hits.len() >= line_cap {
                    break;
                }
                let low = line.to_ascii_lowercase();
                let mark = if needles.iter().any(|n| low.contains(n.as_str())) { ':' } else { '-' };
                let shown: String = line.trim_end().chars().take(200).collect();
                hits.push(format!("{path}:{}{mark} {shown}", j + 1));
            }
            last_end = Some(to.max(last_end.unwrap_or(0)));
        }
    }
    let count = found.to_string();
    let searched = files.len().to_string();
    let more_text = more.to_string();
    // A wide glob can leave hundreds of files out: their count and a few names, not the whole list.
    let skipped_text = if skipped.len() > 8 {
        format!("{} files, such as {}; a narrower glob or `paths` reaches them", skipped.len(), skipped[..3].join(", "))
    } else {
        skipped.join(", ")
    };
    let failed_text = failed.join(", ");
    let mut meta = vec![
        ("ok", "true"),
        ("pattern", pattern),
        ("resolved", tag),
        ("files_searched", searched.as_str()),
        ("hits", count.as_str()),
    ];
    if more > 0 {
        meta.push(("more_hits", more_text.as_str()));
    }
    if !skipped.is_empty() {
        meta.push(("not_searched", skipped_text.as_str()));
    }
    if !failed.is_empty() {
        meta.push(("unreadable", failed_text.as_str()));
    }
    // A parameter's full name: the source declares it under its short name, so the hits, if any, are mentions.
    let name = pattern.trim();
    let named = name.len() >= 6 && name.contains('_') && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    let declared = if named { declared_as(tag, kind, name).unwrap_or_default() } else { String::new() };
    if !declared.is_empty() {
        meta.push(("parameter_declared", declared.as_str()));
    }
    let context_text = context.to_string();
    if whole {
        meta.push(("shown", "each hit with the function around it"));
        meta.push(("note", "the text is each hit with the function around it, up to 150 lines: `path:line: text` is a hit, `path:line- text` a line around it, `--` separates blocks."));
    } else if context > 0 {
        meta.push(("context", context_text.as_str()));
        meta.push(("note", "the text is each hit with the lines around it: `path:line: text` is a hit, `path:line- text` a line around it, `--` separates blocks."));
    } else {
        meta.push(("note", "the text is one hit per line: path:line: text. `path` with `start_line` reads around a hit."));
    }
    render_doc("search", &meta, Some(&hits.join("
")))
}

fn source_tag(frame: &str) -> (String, &'static str) {
    let kind = vehicle_kind(frame);
    (target(kind).tag, kind)
}

/// A vehicle folder names its vehicle: `ArduPlane/...` is read from the plane release whatever vehicle is linked.
/// A path in `libraries` keeps the frame's vehicle.
fn path_frame<'a>(frame: &'a str, path: &str) -> &'a str {
    let path = path.trim().trim_start_matches('/');
    if path.starts_with("ArduPlane/") {
        "plane"
    } else if path.starts_with("Rover/") {
        "rover"
    } else if path.starts_with("ArduCopter/") {
        "copter"
    } else {
        frame
    }
}

fn split_glob(pattern: &str) -> Result<(String, String), String> {
    let pattern = pattern.trim().trim_start_matches('/');
    if pattern.contains("**") || pattern.contains('\\') || pattern.contains("..") {
        return Err("glob is one directory and a name pattern, such as libraries/AP_Motors/*.cpp".into());
    }
    let Some((dir, file)) = pattern.rsplit_once('/') else {
        return Err("glob needs a directory, such as libraries/AP_Motors/*.cpp".into());
    };
    if !allowed_path(&format!("{dir}/file")) || dir.split('/').next().is_some_and(|root| root.contains('*')) {
        return Err("glob starts in ArduCopter, ArduPlane, Rover, or libraries".into());
    }
    // A folder alone lists the folder.
    if file.is_empty() {
        return Ok((dir.to_string(), "*".to_string()));
    }
    if !pattern.contains('*') {
        return Err("glob needs a `*` in a name, such as libraries/AP_Motors/*.cpp".into());
    }
    Ok((dir.to_string(), file.to_string()))
}

/// The files and folders a glob names. A `*` in a folder name, such as `hwdef/*Matek*/hwdef.dat`, is matched against
/// the source tree one name per level; otherwise the one folder is listed.
fn glob_files(tag: &str, dir: &str, file_glob: &str) -> Result<Vec<String>, String> {
    if !dir.contains('*') {
        return Ok(list_dir(tag, dir)?.into_iter().filter(|path| glob_name(path, file_glob)).collect());
    }
    let tree = source_tree(tag)?;
    let globs: Vec<&str> = dir.split('/').chain(std::iter::once(file_glob)).collect();
    Ok(tree
        .into_iter()
        .filter(|path| {
            let names: Vec<&str> = path.trim_end_matches('/').split('/').collect();
            names.len() == globs.len() && names.iter().zip(&globs).all(|(name, glob)| glob_name(name, glob))
        })
        .filter(|path| allowed_path(path))
        .collect())
}

/// The last part of a path against a name pattern: `*` is any run of characters, and case does not matter, so
/// `*stellar*` finds the `StellarH7V2` board folder.
fn glob_name(path: &str, file_glob: &str) -> bool {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let glob = file_glob.to_ascii_lowercase();
    let parts: Vec<&str> = glob.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return name == glob;
    }
    if !name.starts_with(first) || !name[first.len()..].ends_with(last) || name.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

static SOURCE_TREES: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

/// Every file and folder of a release tag, folders with a trailing `/`. GitHub lists a whole tree in one request and
/// allows 60 requests an hour without sign-in, so the tree is read once per tag and kept on disk: a tag does not change.
/// The `master` branch does: its listing on disk holds for a day, and in memory until the app closes.
/// The tree's spelling of a path given in another letter case, as `attitude.cpp` for `Attitude.cpp`: raw file reads are
/// case-sensitive. The path as given when the tree has it, or has no other spelling of it.
fn tree_spelling(tag: &str, path: &str) -> String {
    match source_tree(tag) {
        Ok(tree) if !tree.iter().any(|p| p == path) => tree.into_iter().find(|p| p.eq_ignore_ascii_case(path)).unwrap_or_else(|| path.to_string()),
        _ => path.to_string(),
    }
}

/// How long a search over the whole source waits for its first download.
const WHOLE_TREE_WAIT: Duration = Duration::from_secs(90);

/// The files of the tag on disk under a folder (`""` for all), at any depth. None when the tag is not on disk.
fn local_files(tag: &str, folder: &str) -> Option<Vec<String>> {
    let prefix = folder.trim_start_matches('/');
    Some(source_archive::files(tag)?.into_iter().filter(|p| p.starts_with(prefix)).collect())
}

/// The files of the tag on disk with every folder above them, as the tree listing gives them.
fn local_tree(tag: &str) -> Option<Vec<String>> {
    let files = source_archive::files(tag)?;
    let mut folders = std::collections::BTreeSet::new();
    for path in &files {
        let mut at = 0;
        while let Some(i) = path[at..].find('/') {
            at += i + 1;
            folders.insert(path[..at].to_string());
        }
    }
    let mut tree = files;
    tree.extend(folders);
    Some(tree)
}

fn source_tree(tag: &str) -> Result<Vec<String>, String> {
    if let Some(tree) = SOURCE_TREES.lock().ok().and_then(|map| map.as_ref().and_then(|m| m.get(tag).cloned())) {
        return Ok(tree);
    }
    if let Some(tree) = local_tree(tag) {
        if let Ok(mut map) = SOURCE_TREES.lock() {
            map.get_or_insert_with(HashMap::new).insert(tag.to_string(), tree.clone());
        }
        return Ok(tree);
    }
    let name: String = tag.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    let path = data_dir().join("cache").join(format!("source-tree-{name}.json"));
    // A branch's listing is read again after a day; a release tag's stands.
    let cached = source_archive::still_stands(tag, &path, Duration::from_secs(24 * 3600))
        .then(|| fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok()))
        .flatten();
    let tree = match cached {
        Some(tree) => tree,
        None => {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
            let url = format!("https://api.github.com/repos/ArduPilot/ardupilot/git/trees/{tag}?recursive=1");
            let response = match agent.get(&url).call() {
                Ok(response) => response,
                Err(ureq::Error::Status(403 | 429, _)) => return Err(RATE_LIMITED.into()),
                Err(err) => return Err(err.to_string()),
            };
            let value: Value = serde_json::from_str(&read_body(response, 64 * 1024 * 1024)?).map_err(|e| e.to_string())?;
            if value["truncated"].as_bool() == Some(true) {
                return Err("the source tree listing was cut short".into());
            }
            let tree: Vec<String> = value["tree"]
                .as_array()
                .ok_or_else(|| "the source tree listing has no entries".to_string())?
                .iter()
                .filter_map(|row| match (row["path"].as_str(), row["type"].as_str()) {
                    (Some(path), Some("blob")) => Some(path.to_string()),
                    (Some(path), Some("tree")) => Some(format!("{path}/")),
                    _ => None,
                })
                .collect();
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).ok();
            }
            fs::write(&path, serde_json::to_string(&tree).unwrap_or_default()).ok();
            tree
        }
    };
    if let Ok(mut map) = SOURCE_TREES.lock() {
        map.get_or_insert_with(HashMap::new).insert(tag.to_string(), tree.clone());
    }
    Ok(tree)
}

const RATE_LIMITED: &str = "GitHub allows 60 folder listings an hour without sign-in, and that limit is reached. A file read by its path still works.";

/// The entries of one folder of the tree: its files, and its folders with a trailing `/`.
fn folder_entries(tree: &[String], dir: &str) -> Vec<String> {
    let dir = dir.trim_end_matches('/');
    tree.iter()
        .filter(|path| {
            let path = path.trim_end_matches('/');
            path.rsplit_once('/').map_or(dir.is_empty(), |(parent, _)| parent == dir)
        })
        .cloned()
        .collect()
}

fn list_dir(tag: &str, dir: &str) -> Result<Vec<String>, String> {
    match source_tree(tag) {
        Ok(tree) => {
            let folder = format!("{}/", dir.trim_end_matches('/'));
            if !tree.contains(&folder) {
                return Err(format!("there is no folder {folder} in {tag}"));
            }
            return Ok(folder_entries(&tree, dir).into_iter().filter(|path| allowed_path(path)).collect());
        }
        Err(error) if error == RATE_LIMITED => return Err(error),
        Err(_) => {}
    }
    let url = format!("https://api.github.com/repos/ArduPilot/ardupilot/contents/{dir}?ref={tag}");
    let text = get_text(&url).map_err(|error| if error.starts_with("http 403") { RATE_LIMITED.to_string() } else { error })?;
    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let rows = value.as_array().ok_or_else(|| "directory listing was not a list of files".to_string())?;
    // A folder is listed with a trailing `/`, so a board folder under hwdef/ can be found and then listed itself.
    Ok(rows.iter()
        .filter_map(|row| {
            let path = row["path"].as_str()?;
            match row["type"].as_str() {
                Some("file") => Some(path.to_string()),
                Some("dir") => Some(format!("{path}/")),
                _ => None,
            }
        })
        .filter(|path| allowed_path(path))
        .collect())
}

fn allowed_path(path: &str) -> bool {
    if path.contains("..") || path.contains('\\') || path.contains('?') {
        return false;
    }
    path.starts_with("ArduCopter/") || path.starts_with("ArduPlane/") || path.starts_with("Rover/") || path.starts_with("libraries/")
}

fn cached_pdef(kind: &str) -> Result<String, String> {
    let t = target(kind);
    let path = data_dir().join("cache").join(format!("pdef-{kind}-{}.xml", t.pdef_key));
    if let Ok(meta) = fs::metadata(&path) {
        if let Ok(modified) = meta.modified() {
            if modified.elapsed().map(|d| d.as_secs() < 7 * 24 * 3600).unwrap_or(false) {
                return fs::read_to_string(&path).map_err(|e| e.to_string());
            }
        }
    }
    let last = data_dir().join("cache").join(format!("pdef-{kind}.xml"));
    let xml = match get_text(&t.pdef) {
        Ok(xml) if xml.contains("<param") => xml,
        // Without a network: this release's file past its age, or else the last metadata read for this vehicle type.
        // The parameter screens keep their descriptions; a newer or older release differs in a few names.
        refused => match fs::read_to_string(&path).or_else(|_| fs::read_to_string(&last)) {
            Ok(kept) if kept.contains("<param") => return Ok(kept),
            _ => return Err(refused.err().unwrap_or_else(|| "parameter metadata did not look like a PDEF file".into())),
        },
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&path, &xml).map_err(|e| e.to_string())?;
    // The last metadata read for this kind, for reboot_required, which reads the cache only.
    let _ = fs::write(&last, &xml);
    Ok(xml)
}

/// Whether apm.pdef.xml marks this parameter RebootRequired. Reads the cached file only; without it, false.
pub fn reboot_required(kind: &str, name: &str) -> bool {
    static SETS: Mutex<Option<HashMap<String, std::collections::HashSet<String>>>> = Mutex::new(None);
    let Ok(mut guard) = SETS.lock() else { return false };
    let sets = guard.get_or_insert_with(HashMap::new);
    if !sets.contains_key(kind) {
        let Ok(xml) = fs::read_to_string(data_dir().join("cache").join(format!("pdef-{kind}.xml"))) else { return false };
        sets.insert(kind.to_string(), reboot_set(&xml));
    }
    sets.get(kind).is_some_and(|set| set.contains(name))
}

/// The bare names of every `<param>` whose RebootRequired field is True.
fn reboot_set(xml: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<param ") {
        rest = &rest[at..];
        let end = rest.find("</param>").unwrap_or(rest.len());
        let block = &rest[..end];
        rest = &rest[end..];
        if field(block, "RebootRequired").eq_ignore_ascii_case("true") {
            let full = attr(block, "name");
            out.insert(full.split_once(':').map(|(_, bare)| bare.to_string()).unwrap_or(full));
        }
    }
    out
}

fn pdef_url(kind: &str) -> String {
    target(kind).pdef
}

/// Which firmware the source and metadata are for, and why: a line for the result metadata.
pub fn firmware_basis(frame: &str) -> String {
    target(vehicle_kind(frame)).label
}

const GET_TEXT_LIMIT: u64 = 8 * 1024 * 1024;

/// A file at a pinned tag never changes, so one read serves the rest of the session.
/// Pictures, archives and firmware images sit beside the source (a board's photo in its hwdef folder): no text to read.
pub(crate) fn is_binary_path(path: &str) -> bool {
    binary_path(path)
}

fn binary_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico" | "webp" | "pdf" | "zip" | "gz" | "bin" | "apj" | "hex" | "elf" | "abin" | "so" | "a" | "o" | "dfu" | "ttf" | "woff" | "woff2")
}

/// One file of the ArduPilot tree at a tag, branch or commit.
pub(crate) fn tree_file(rev: &str, path: &str) -> Result<String, String> {
    get_source(&format!("https://raw.githubusercontent.com/ArduPilot/ardupilot/{rev}/{path}"))
}

/// A text file at a fixed public address this app builds itself.
pub(crate) fn text_file(url: &str) -> Result<String, String> {
    get_source(url)
}

fn get_source(url: &str) -> Result<String, String> {
    if binary_path(url) {
        return Err("a binary file (a picture or an image), not text".into());
    }
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(text) = cache.lock().ok().and_then(|map| map.get(url).cloned()) {
        return Ok(text);
    }
    if let Some((tag, path)) = url.strip_prefix("https://raw.githubusercontent.com/ArduPilot/ardupilot/").and_then(|rest| rest.split_once('/')) {
        if let Some(text) = source_archive::read(tag, path) {
            return Ok(text);
        }
    }
    let text = get_text(url)?;
    if text.contains('\0') || text.chars().take(2000).filter(|c| *c == '\u{FFFD}').count() > 20 {
        return Err("a binary file, not text".into());
    }
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 1000 {
            map.clear();
        }
        map.insert(url.to_string(), text.clone());
    }
    Ok(text)
}

fn get_text(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(25)).build();
    match agent.get(url).call() {
        Ok(response) => read_body(response, GET_TEXT_LIMIT),
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            let trimmed = body.trim_start();
            if trimmed.starts_with('<') {
                Err(format!("http {code}"))
            } else {
                Err(format!("http {code} {}", body.chars().take(160).collect::<String>()))
            }
        }
        Err(err) => Err(err.to_string()),
    }
}

fn attr(block: &str, name: &str) -> String {
    let key = format!("{name}=\"");
    let Some(at) = block.find(&key) else { return String::new() };
    let rest = &block[at + key.len()..];
    rest.split('"').next().unwrap_or("").replace("&quot;", "\"").replace("&amp;", "&").replace("&lt;", "<")
}

fn field(block: &str, name: &str) -> String {
    let key = format!("name=\"{name}\"");
    let Some(at) = block.find(&key) else { return String::new() };
    let rest = &block[at..];
    let Some(open) = rest.find('>') else { return String::new() };
    let rest = &rest[open + 1..];
    rest.split('<').next().unwrap_or("").trim().to_string()
}

pub fn web_fetch(raw: &str) -> Value {
    let raw = raw.trim();
    // A site that sends the address on to another site answered with that site's page, not the one asked for.
    let site = |address: &str| http_host(address).map(|(host, _)| host.trim_start_matches("www.").to_ascii_lowercase()).unwrap_or_default();
    let read = match jina_read(raw) {
        Ok(page) => Ok(page),
        // The reader times out on some sites that answer a plain request: the site is then read directly. What the
        // reader met stays in the error: "no page at this address" says more than a redirect after it.
        Err(reader) => match direct_read(raw) {
            Ok((url, _)) if site(&url) != site(raw) => Err(format!("{reader}; read directly: the address led to another site, {url}")),
            Ok(page) => Ok(page),
            Err(direct) => Err(format!("{reader}; read directly: {direct}")),
        },
    };
    match read {
        Ok((url, text)) => {
            if site(&url) != site(raw) {
                return render_doc("article", &[
                    ("ok", "false"),
                    ("requested", raw),
                    ("url", &url),
                    ("error", "the address led to another site"),
                    ("note", "The page asked for was not read. What it says is unknown."),
                ], None);
            }
            render_doc("article", &[("ok", "true"), ("url", &url)], Some(&text))
        }
        Err(error) => render_doc("article", &[("ok", "false"), ("error", &error), ("note", "The page was not read. What it says is unknown.")], None),
    }
}

/// The page fetched from the site itself, as text from its main part on. One redirect to a public host is followed.
fn direct_read(raw: &str) -> Result<(String, String), String> {
    checked_public(raw)?;
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).redirects(0).build();
    let get = |url: &str| {
        agent.get(url).set("User-Agent", "Mozilla/5.0 (compatible; ArduLoops)").set("Accept", "text/html").call().map_err(|err| match err {
            ureq::Error::Status(406, _) => "the address holds a file, not a page with text (http 406)".into(),
            ureq::Error::Status(code, _) => format!("http {code}"),
            other => other.to_string(),
        })
    };
    let mut url = raw.to_string();
    let mut response = get(&url)?;
    if (300..400).contains(&response.status()) {
        let to = response.header("Location").unwrap_or("").to_string();
        if !to.starts_with("http") {
            return Err("a redirect with no full address".into());
        }
        checked_public(&to)?;
        url = to;
        response = get(&url)?;
    }
    if response.status() != 200 {
        return Err(format!("http {}", response.status()));
    }
    let kind = response.content_type().to_ascii_lowercase();
    if !kind.starts_with("text/") && !kind.contains("html") && !kind.contains("xml") && !kind.contains("json") {
        return Err(format!("the address is a file of type {kind}, not a page with text"));
    }
    let html = read_body(response, 2_000_000)?;
    let lower = html.to_ascii_lowercase();
    let start = ["<main", "<article", "<h1"].iter().find_map(|mark| lower.find(mark)).unwrap_or(0);
    let content = html_text(&html[start..]);
    let content = content.trim();
    if content.is_empty() {
        return Err("the page has no text".into());
    }
    let mut text: String = content.chars().take(8000).collect();
    if content.chars().count() > 8000 {
        text.push_str("\n…");
    }
    Ok((url, text))
}

fn jina_read(raw: &str) -> Result<(String, String), String> {
    checked_public(raw)?;
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).redirects(2).build();
    let response = agent
        .get(&format!("https://r.jina.ai/{raw}"))
        .set("User-Agent", "ArduLoops")
        .set("Accept", "application/json")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => format!("http {code}"),
            other => other.to_string(),
        })?;
    let body = read_body(response, 1_000_000)?;
    let parsed: Value = serde_json::from_str(&body).map_err(|_| "the reader returned no page text".to_string())?;
    if parsed["code"].as_u64().is_some_and(|code| code != 200) {
        let message = parsed["message"].as_str().unwrap_or("the reader returned no page text");
        return Err(message.to_string());
    }
    // The reader answers 200 for a page the site says is missing; its own status says so.
    if let Some(code) = parsed["data"]["httpStatus"].as_u64().filter(|code| *code >= 400) {
        return Err(format!("the site answered http {code}: no page at this address"));
    }
    let content = parsed["data"]["content"].as_str().map(str::trim).filter(|text| !text.is_empty())
        .ok_or_else(|| "the reader returned no page text".to_string())?;
    let url = parsed["data"]["url"].as_str().filter(|text| !text.is_empty()).unwrap_or(raw);
    checked_public(url)?;
    let mut text: String = content.chars().take(8000).collect();
    if content.chars().count() > 8000 {
        text.push_str("\n…");
    }
    Ok((url.to_string(), text))
}

fn checked_public(raw: &str) -> Result<(), String> {
    let (host, port) = http_host(raw)?;
    ensure_public(&host)?;
    if port != 80 && port != 443 {
        return Err("only ports 80 and 443".into());
    }
    Ok(())
}

fn read_body(response: ureq::Response, limit: u64) -> Result<String, String> {
    let mut buf = Vec::new();
    response.into_reader().take(limit + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > limit {
        return Err(format!("response is larger than {limit} bytes"));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn http_host(raw: &str) -> Result<(String, u16), String> {
    let raw = raw.trim();
    let (scheme, rest) = if let Some(rest) = raw.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = raw.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err("only http and https URLs".into());
    };
    if rest.contains('@') {
        return Err("URLs with a user name are refused".into());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("missing host".into());
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| "bad host".to_string())?;
        let port = tail.strip_prefix(':').map(|p| p.parse::<u16>().map_err(|_| "bad port".to_string())).transpose()?;
        (host.to_string(), port.unwrap_or(if scheme == "https" { 443 } else { 80 }))
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host.to_string(), port.parse::<u16>().map_err(|_| "bad port".to_string())?)
    } else {
        (authority.to_string(), if scheme == "https" { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err("missing host".into());
    }
    Ok((host, port))
}

fn ensure_public(host: &str) -> Result<(), String> {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".internal") {
        return Err("local addresses are not fetched".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return if ip_is_public(ip) { Ok(()) } else { Err("private addresses are not fetched".into()) };
    }
    let mut any = false;
    for addr in (host, 443u16).to_socket_addrs().map_err(|e| e.to_string())? {
        any = true;
        if !ip_is_public(addr.ip()) {
            return Err("that host resolves to a private address".into());
        }
    }
    if !any {
        return Err("no address for that host".into());
    }
    Ok(())
}

fn ip_is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_broadcast()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !is_cgnat(v4)
        }
        IpAddr::V6(v6) => {
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_ula(v6)
                && !(v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

fn is_cgnat(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    a == 100 && (64..128).contains(&b)
}

fn is_ula(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xfe00) == 0xfc00
}

/// The alt text of an `<img>` tag, or the file name when the alt text is a path.
fn image_alt(tag: &str) -> String {
    let lower = tag.to_ascii_lowercase();
    let Some(at) = lower.find("alt=") else { return String::new() };
    let rest = &tag[at + 4..];
    let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else { return String::new() };
    let value = rest[1..].split(quote).next().unwrap_or("");
    let value = value.rsplit('/').next().unwrap_or(value);
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text of a page: a line per paragraph, list item (`- `), heading (`## `) or table row (cells apart by ` | `).
fn html_text(input: &str) -> String {
    // A mark opens a line; the paragraph inside a list item does not start another one.
    fn new_line(out: &mut String, in_cell: bool) {
        if in_cell {
            out.push(' ');
            return;
        }
        let line = out.rsplit('\n').next().unwrap_or("").trim();
        if !line.is_empty() && line != "-" && !line.chars().all(|c| c == '#') {
            out.push('\n');
        }
    }
    // The text after the closing tag `close`. It looks only as far as that tag: a page of parameters has megabytes
    // and thousands of headings.
    fn after<'a>(rest: &'a str, close: &str) -> &'a str {
        rest.match_indices('<')
            .map(|(at, _)| at)
            .find(|&at| rest.as_bytes()[at..].get(..close.len()).is_some_and(|tag| tag.eq_ignore_ascii_case(close.as_bytes())))
            .and_then(|at| Some(&rest[at + rest[at..].find('>')? + 1..]))
            .unwrap_or("")
    }
    let mut out = String::new();
    let mut rest = input;
    let (mut in_pre, mut in_cell, mut first_cell) = (false, false, true);
    loop {
        let at = rest.find('<').unwrap_or(rest.len());
        for ch in rest[..at].chars() {
            match ch {
                '\n' if in_pre => new_line(&mut out, in_cell),
                ch if ch.is_whitespace() => out.push(' '),
                ch => out.push(ch),
            }
        }
        rest = &rest[at..];
        if rest.is_empty() {
            break;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map(|end| &comment[end + 3..]).unwrap_or("");
            continue;
        }
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            out.push('<');
            rest = &rest[1..];
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let opens = !tag.starts_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("").to_ascii_lowercase();
        match name.as_str() {
            "script" | "style" if opens => rest = after(rest, &format!("</{name}")),
            // The mark beside a Sphinx heading that links to it.
            "a" if opens && tag.contains("headerlink") => rest = after(rest, "</a"),
            "img" => {
                let alt = image_alt(tag);
                if !alt.is_empty() {
                    new_line(&mut out, in_cell);
                    out.push_str(&format!("[image: {alt}]"));
                    new_line(&mut out, in_cell);
                }
            }
            "a" | "abbr" | "b" | "big" | "cite" | "code" | "del" | "dfn" | "em" | "font" | "i" | "ins" | "kbd" | "label" | "mark" | "q" | "s" | "samp"
            | "small" | "span" | "strong" | "sub" | "sup" | "time" | "tt" | "u" | "var" | "wbr" => {}
            "pre" => {
                in_pre = opens;
                new_line(&mut out, in_cell);
            }
            "tr" => {
                (in_cell, first_cell) = (false, true);
                new_line(&mut out, false);
            }
            "td" | "th" => {
                in_cell = opens;
                if opens && !std::mem::take(&mut first_cell) {
                    out.push_str(" | ");
                }
            }
            "li" if opens => {
                new_line(&mut out, in_cell);
                out.push_str("- ");
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if opens => {
                new_line(&mut out, in_cell);
                if !in_cell {
                    out.push_str(&"#".repeat(name[1..].parse().unwrap_or(1)));
                    out.push(' ');
                }
            }
            _ => new_line(&mut out, in_cell),
        }
    }
    let mut text = String::new();
    for line in unescape_xml(&out.replace("&nbsp;", " ").replace("&#39;", "'")).lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.chars().all(|c| matches!(c, '-' | '#' | '|' | ' ')) {
            text.push_str(&line);
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn firmware_age_counts_release_series() {
        let age = |v, l| super::age_between(v, l);
        assert_eq!(age((4, 6, 3), (4, 7, 3))["series_behind"], serde_json::json!(1));
        assert_eq!(age((4, 4, 4), (4, 7, 3))["series_behind"], serde_json::json!(3));
        assert_eq!(age((4, 7, 3), (4, 7, 3))["series_behind"], serde_json::json!(0));
        assert!(age((4, 7, 3), (4, 7, 3)).get("newer_than_stable").is_none());
        assert_eq!(age((4, 8, 0), (4, 7, 3))["newer_than_stable"], serde_json::json!(true));
        assert_eq!(age((3, 6, 12), (4, 1, 0))["series_behind"], serde_json::json!(1));
        assert_eq!(age((3, 6, 12), (4, 7, 3))["series_behind"], serde_json::json!(7));
    }

    #[test]
    fn a_release_is_read_from_how_logs_and_people_write_it() {
        assert_eq!(super::parse_release("4.6.3"), Some((4, 6, 3)));
        assert_eq!(super::parse_release("V4.6.3"), Some((4, 6, 3)));
        assert_eq!(super::parse_release("ArduCopter V4.6.3 (3fc7011a)"), Some((4, 6, 3)));
        assert_eq!(super::parse_release("4.6"), Some((4, 6, 255)));
        assert_eq!(super::parse_release("latest"), None);
        assert_eq!(super::parse_release("0.1"), None);
    }

    /// Reads autotest.ardupilot.org: a log of 4.6.x is documented with 4.6.x metadata, not the latest stable.
    #[test]
    #[ignore = "network"]
    fn a_named_release_reads_its_own_metadata() {
        let doc = super::param_doc("copter", "INS_RAW_LOG_OPT", None, None, Some("ArduCopter V4.6.3 (3fc7011a)"));
        let text = doc.as_str().unwrap();
        assert!(text.contains("firmware: the firmware the call names, 4.6.3"), "{text}");
        assert!(text.contains("/stable-4.6."), "{text}");
        let series = super::param_doc("copter", "INS_RAW_LOG_OPT", None, None, Some("4.6"));
        assert!(series.as_str().unwrap().contains("the firmware series the call names, 4.6: its newest release 4.6."), "{series}");
        // The override ends with the call.
        let plain = super::param_doc("copter", "INS_RAW_LOG_OPT", None, None, None);
        assert!(!plain.as_str().unwrap().contains("the call names"), "{plain}");
    }

    #[test]
    fn reboot_required_parameters_are_read_from_the_metadata() {
        let xml = r#"<param name="ArduCopter:FRAME_CLASS" humanName="Frame Class"><field name="RebootRequired">True</field></param><param name="INS_GYRO_FILTER" humanName="Gyro"><field name="Range">0 256</field></param><param name="BATT_MONITOR" humanName="Monitor"><field name="RebootRequired">True</field></param>"#;
        let set = super::reboot_set(xml);
        assert!(set.contains("FRAME_CLASS"));
        assert!(set.contains("BATT_MONITOR"));
        assert!(!set.contains("INS_GYRO_FILTER"));
    }

    #[test]
    fn a_vehicle_parameter_is_found_without_its_prefix() {
        let xml = r#"<param humanName="Gyro" name="INS_GYRO_FILTER" documentation="a"></param><param humanName="Flight Mode 1" name="ArduCopter:FLTMODE1" documentation="b"></param><param humanName="Other" name="ArduCopter:XFLTMODE1" documentation="c"></param>"#;
        let at = super::pdef_param_at(xml, "FLTMODE1").unwrap();
        assert!(xml[..at].ends_with("name=\"ArduCopter"), "{}", &xml[at - 20..at + 10]);
        assert!(super::pdef_param_at(xml, "INS_GYRO_FILTER").is_some());
        assert!(super::pdef_param_at(xml, "MODE1").is_none());
    }

    #[test]
    fn a_parameter_block_gives_its_named_values() {
        let block = r#"<param humanName="Flight Mode 1" name="ArduCopter:FLTMODE1" documentation="x"><values><value code="0">Stabilize</value><value code="25">SystemID</value><value code="27">Auto RTL</value><value code="3">A &amp; B</value></values><field name="Range">0 28</field></param>"#;
        let values = super::value_list(block);
        assert_eq!(values.get("0").and_then(|v| v.as_str()), Some("Stabilize"));
        assert_eq!(values.get("25").and_then(|v| v.as_str()), Some("SystemID"));
        assert_eq!(values.get("27").and_then(|v| v.as_str()), Some("Auto RTL"));
        assert_eq!(values.get("3").and_then(|v| v.as_str()), Some("A & B"));
        assert!(super::value_list(r#"<param name="X"><field name="Range">0 1</field></param>"#).is_empty());
    }

    use super::{article_window, best_page, compact_index, near_pages, sitl_default, glob_name, json_string_array, line_window, read_index_head, source, source_slice, split_glob, LineSlice};

    #[test]
    fn a_lookup_that_fails_keeps_its_last_answer() {
        let key = format!("test-{}", std::process::id());
        let file = crate::db::data_dir().join("cache").join(format!("lookup-{key}.txt"));
        assert_eq!(super::fresh_cached(&key, 0, || None), None, "nothing was ever read");
        // An answer that is already too old in memory (age limit 0) is read again; the failed read falls back to disk.
        assert_eq!(super::fresh_cached(&format!("{key}-b"), 0, || Some("4.7.3".into())).as_deref(), Some("4.7.3"));
        assert_eq!(super::fresh_cached(&format!("{key}-b"), 0, || None).as_deref(), Some("4.7.3"));
        // A failed lookup is not tried again at once.
        assert_eq!(super::fresh_cached(&format!("{key}-b"), 0, || panic!("asked again")).as_deref(), Some("4.7.3"));
        std::fs::remove_file(&file).ok();
        std::fs::remove_file(crate::db::data_dir().join("cache").join(format!("lookup-{key}-b.txt"))).ok();
    }

    #[test]
    fn a_page_image_stays_as_its_caption() {
        let html = r#"<p>QUAD FRAMES</p><img alt="QUAD X" height="296" src="../_images/m_01_01_quad_x1.svg" /><img src="a.png"><IMG ALT='../_images/Pixhwak_outputs.jpg' src="x"><p>next</p>"#;
        assert_eq!(super::html_text(html), "QUAD FRAMES\n[image: QUAD X]\n[image: Pixhwak_outputs.jpg]\nnext\n");
    }

    #[test]
    fn a_page_keeps_a_sentence_on_one_line_and_a_table_row_on_another() {
        let html = concat!(
            "<html><body><div role=\"main\" class=\"document\" itemscope=\"itemscope\">\n<section id=\"osd\"><h2>OSD Support<a class=\"headerlink\" href=\"#osd\" title=\"Link\">¶</a></h2>\n",
            "<p>The board has an OSD using <a class=\"reference\" href=\"x\"><span class=\"std\">OSD_TYPE</span></a> = 1\n(MAX7456) &amp; more.</p>\n",
            "<ul class=\"simple\"><li><p>PWM 1-4 in <strong>group1</strong></p></li>\n<li><p>a &lt; 5</p></li></ul>\n",
            "<table><tbody><tr class=\"row\"><td><p>UART1</p></td><td></td><td><p>GPS</p></td></tr></tbody></table>\n",
            "<pre><span>one</span>\ntwo</pre><!-- a > b --></section></div><footer>f</footer>",
        );
        assert_eq!(super::html_article(html), "## OSD Support\nThe board has an OSD using OSD_TYPE = 1 (MAX7456) & more.\n- PWM 1-4 in group1\n- a < 5\nUART1 | | GPS\none\ntwo\n");
    }

    /// A quadratic pass over a page as long as the parameter list (6 MB) took minutes.
    #[test]
    fn a_page_of_thousands_of_headings_is_read_in_one_pass() {
        let one = format!("<h3>PARAM_1<a class=\"headerlink\" href=\"#p\">¶</a></h3><p>{}</p><table><tr><td><p>1</p></td><td>2</td></tr></table>", "text ".repeat(100));
        let text = super::html_text(&one.repeat(5_000));
        assert_eq!(text.lines().count(), 15_000);
        assert!(!text.contains('¶'));
    }

    #[test]
    fn search_index_arrays_match_a_mode_title() {
        let raw = r#"Search.setIndex({"docnames": ["docs/stabilize-mode", "docs/acro-mode"], "titles": ["Stabilize Mode", "Acro Mode"], "terms": {"a": [1]}})"#;
        let index = super::term_index(r#"Search.setIndex({"docnames": ["a", "b"], "titles": ["A", "DShot"], "terms": {"dshot": 0}, "titleterms": {"dshot": 1}})"#).unwrap();
        assert_eq!(index.terms["dshot"], vec![0, 1], "a title word counts as a page word");
        let docs = json_string_array(raw, "docnames").unwrap();
        let titles = json_string_array(raw, "titles").unwrap();
        let pages: Vec<(String, String)> = docs.into_iter().zip(titles).collect();
        let (doc, title) = best_page(&pages, "STABILIZE", false).unwrap();
        assert_eq!(doc, "docs/stabilize-mode");
        assert_eq!(title, "Stabilize Mode");
    }

    #[test]
    fn a_word_fragment_inside_a_longer_word_is_not_a_match() {
        let pages = vec![
            ("docs/common-rc-transmitter-flight-mode-configuration".to_string(), "RC Transmitter Flight Mode Configuration".to_string()),
            ("docs/loiter-mode".to_string(), "Loiter Mode".to_string()),
        ];
        // `rat` is inside `configuration`; no page is about ATC_RAT_RLL_SMAX.
        assert!(best_page(&pages, "ATC_RAT_RLL_SMAX", false).is_none());
        assert_eq!(best_page(&pages, "loiter", false).unwrap().0, "docs/loiter-mode");
        let pages = vec![
            ("docs/common-aerotate-dronecan-battery".to_string(), "Aerotate DroneCAN Battery".to_string()),
            ("docs/common-lua-scripts".to_string(), "Lua Scripts".to_string()),
        ];
        assert!(best_page(&pages, "lua battery", false).is_none());
        assert_eq!(best_page(&pages, "lua scripts", false).unwrap().0, "docs/common-lua-scripts");
        assert!(best_page(&pages, "smart battery health telemetry", false).is_none());
    }

    #[test]
    fn a_missed_query_lists_the_closest_titles_and_a_title_opens_its_page() {
        let pages = vec![
            ("docs/common-compass-calibration-in-mission-planner".to_string(), "Compass Calibration".to_string()),
            ("docs/common-prearm-safety-checks".to_string(), "Pre-Arm Safety Checks".to_string()),
            ("docs/loiter-mode".to_string(), "Loiter Mode".to_string()),
        ];
        assert!(best_page(&pages, "Compass not calibrated arming", false).is_none());
        let near = near_pages(&pages, "Compass not calibrated arming", 6);
        assert_eq!(near.first().map(String::as_str), Some("Compass Calibration"));
        assert!(!near.iter().any(|t| t == "Loiter Mode"));
        assert_eq!(best_page(&pages, "Pre-Arm Safety Checks", false).unwrap().0, "docs/common-prearm-safety-checks");
    }

    #[test]
    fn a_title_with_every_word_wins_and_a_tie_goes_to_the_shorter_title() {
        let pages = vec![
            ("docs/common-esc-telem-based-notch".to_string(), "ESC Telemetry Based Harmonic Notch Setup".to_string()),
            ("docs/common-esc-telemetry".to_string(), "ESC Telemetry".to_string()),
            ("docs/common-frsky-yaapu".to_string(), "Yaapu FrSky GCS using FrSky Bi-Directional Telemetry".to_string()),
            ("docs/common-dshot-escs".to_string(), "DShot ESCs".to_string()),
        ];
        assert_eq!(best_page(&pages, "esc telemetry", true).unwrap().0, "docs/common-esc-telemetry");
        let with_archive = vec![
            ("docs/common-powering-the-apm2".to_string(), "Archived:Powering the APM2".to_string()),
            ("docs/common-powering-the-pixhawk".to_string(), "Powering the Pixhawk".to_string()),
        ];
        let current = super::current_pages(with_archive.clone(), "powering");
        assert_eq!(current.len(), 1, "an archived page is not opened unless asked for");
        assert_eq!(super::current_pages(with_archive, "archived powering").len(), 2);
        // Two of three words in a title are not enough before the page text has been searched.
        assert!(best_page(&pages, "bi-directional dshot", true).is_none());
        assert!(best_page(&pages, "bi-directional dshot", false).is_some());
    }

    #[test]
    fn a_parameter_default_comes_from_the_fresh_sitl_table() {
        let (value, from) = sitl_default("copter", "MOT_SPIN_MIN").expect("default");
        assert_eq!(value, "0.15");
        assert!(from.starts_with("fresh SITL"));
        assert!(sitl_default("copter", "SIM_SPEEDUP").is_none());
    }

    #[test]
    fn an_unknown_parameter_name_lists_the_names_spelled_like_it() {
        let xml = ["ArduCopter:PSC_D_POS_P", "COMPASS_PMOT_EN", "COMPASS_PMOT1_X", "MOT_BAT_VOLT_MAX", "MOT_THST_EXPO", "ATC_ACC_P_MAX"]
            .iter()
            .map(|n| format!("<param humanName=\"x\" name=\"{n}\" documentation=\"y\"></param>"))
            .collect::<String>();
        assert_eq!(super::near_names(&xml, "PSC_POSD_P"), vec!["PSC_D_POS_P"]);
        assert_eq!(super::near_names(&xml, "COMPASS_PMOT_ENABLE"), vec!["COMPASS_PMOT_EN"]);
        assert_eq!(super::near_names(&xml, "COMPASS_PMOT_X"), vec!["COMPASS_PMOT1_X", "COMPASS_PMOT_EN"]);
        assert_eq!(super::near_names(&xml, "MOT_THST_BAT_MAX"), vec!["MOT_BAT_VOLT_MAX"]);
        assert!(super::near_names(&xml, "GPS_TYPE").is_empty());
    }

    #[test]
    fn excerpt_starts_at_the_match_and_the_next_offset_continues() {
        let filler = "x".repeat(10_000);
        let article = format!("{filler}\n\nALT_HOLD oscillates when the altitude controller is too stiff.\n\n{filler}");
        let first = article_window(&article, "altitude hold oscillation", None);
        assert!(first.text.trim_start().starts_with("ALT_HOLD"));
        assert_eq!(first.text.chars().count(), super::EXCERPT_CAP);
        let next = first.next_offset.expect("the page continues");
        assert_eq!(next, first.offset + first.text.chars().count());
        let second = article_window(&article, "altitude hold oscillation", Some(next));
        assert_eq!(second.offset, next);
        assert!(!second.text.contains("ALT_HOLD"));
        let beginning = article_window(&article, "altitude hold oscillation", Some(0));
        assert!(beginning.text.starts_with('x'));
    }

    #[test]
    fn a_line_range_is_inclusive_and_names_the_following_line() {
        let owned: Vec<String> = (1..=400).map(|n| format!("line {n}")).collect();
        let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
        let slice = line_window(&lines, 10, Some(199));
        assert_eq!(slice.start, 10);
        assert_eq!(slice.end, 199);
        assert_eq!(slice.text.lines().count(), 190);
        assert!(slice.text.contains("line 10"));
        assert!(slice.text.contains("line 199"));
        assert_eq!(slice.next_line, Some(200));
        assert_eq!(slice.line_count, 400);
        let tail = line_window(&lines, 396, None);
        assert_eq!(tail.end, 400);
        let owned: Vec<String> = (1..=100).map(|n| format!("line {n}")).collect();
        let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
        let tail = line_window(&lines, 96, None);
        assert_eq!(tail.end, 100);
        assert_eq!(tail.next_line, None);
        let owned_long: Vec<String> = (1..=1300).map(|n| format!("line {n}")).collect();
        let long: Vec<&str> = owned_long.iter().map(String::as_str).collect();
        let chunk = line_window(&long, 1, None);
        assert_eq!(chunk.start, 1);
        assert_eq!(chunk.end, 600);
        assert_eq!(chunk.next_line, Some(601));
        let wide: Vec<String> = (0..40).map(|_| "y".repeat(1_000)).collect();
        let wide_lines: Vec<&str> = wide.iter().map(String::as_str).collect();
        let wide_slice = line_window(&wide_lines, 1, None);
        assert_eq!(wide_slice.end, 40);
        assert_eq!(wide_slice.text.lines().count(), 40);
        assert!(wide_slice.text.chars().count() > 32_000);
        assert_eq!(wide_slice.next_line, None);
    }

    #[test]
    fn index_head_keeps_page_names_and_drops_terms() {
        let head = r#"Search.setIndex({"docnames":["docs/althold-mode"],"filenames":["docs/althold-mode"],"titles":["Altitude Hold Mode"],"terms":{"oscillation":[0]}}"#;
        let mut body = head.to_string();
        body.push_str(&" ".repeat(80_000));
        let compact = read_index_head(std::io::Cursor::new(body.into_bytes())).unwrap();
        assert!(compact.contains("althold-mode"));
        assert!(compact.contains("Altitude Hold Mode"));
        assert!(!compact.contains("oscillation"));
        assert!(compact.len() < 1_000);
        let again = compact_index(&compact).unwrap();
        assert_eq!(again, compact);
    }

    #[test]
    fn lines_every_section_shares_move_to_the_call_head() {
        let a = "<file>\npath: a.cpp\nresolved: T\n<text>\nresolved: T\n</text>\n</file>\n".to_string();
        let b = "<file>\npath: b.cpp\nresolved: T\n<text>\nx\n</text>\n</file>\n".to_string();
        let text = super::join_sections(&[("count".into(), "2".into())], &[a, b]);
        assert_eq!(
            text,
            "<call>\ncount: 2\nresolved: T\n</call>\n<file>\npath: a.cpp\n<text>\nresolved: T\n</text>\n</file>\n<file>\npath: b.cpp\n<text>\nx\n</text>\n</file>\n",
            "a shared line leaves each head, never a body"
        );
    }

    #[test]
    fn a_rejected_source_path_is_metadata_without_a_body() {
        let text = source("copter", "../secret", 1, None).as_str().unwrap().to_string();
        assert!(text.starts_with("<file>\n"));
        assert!(text.contains("\nerror: "));
        assert!(!text.contains("ok: "), "ok is not written");
        assert!(!text.contains("<text>"));
    }

    #[test]
    fn a_file_slice_keeps_the_source_text_outside_metadata() {
        let slice = LineSlice {
            start: 10,
            end: 11,
            text: "int x = 1; // {\"a\": true}".into(),
            next_line: Some(12),
            line_count: 40,
        };
        let text = source_slice("libraries/AP_Logger/AP_Logger.cpp", "Copter-4.6.2", "copter", "https://example/file", &slice)
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.contains("start_line: 10\n"));
        assert!(text.contains("next_line: 12\n"));
        assert!(text.starts_with("<file>\n") && text.ends_with("</file>\n"));
        assert!(text.contains("<text>\nint x = 1; // {\"a\": true}\n</text>\n"));
        assert!(!text.contains("\\\"a\\\""));
        let tail = LineSlice { next_line: None, ..slice };
        let tail_text = source_slice("libraries/AP_Logger/AP_Logger.cpp", "Copter-4.6.2", "copter", "https://example/file", &tail)
            .as_str()
            .unwrap()
            .to_string();
        assert!(!tail_text.contains("next_line"), "{tail_text}");
    }

    #[test]
    fn web_fetch_refuses_a_private_address() {
        let text = super::web_fetch("http://127.0.0.1/secret").as_str().unwrap().to_string();
        assert!(text.contains("\nerror: "), "{text}");
        assert!(text.contains("private addresses are not fetched"), "{text}");
        assert!(!text.contains("<text>"), "{text}");
    }

    #[test]
    fn a_message_text_finds_the_page_that_has_its_words() {
        let raw = r#"Search.setIndex({"docnames":["docs/arming","docs/common-prearm-safety-checks","docs/loiter-mode"],"titles":["Arming","Pre-Arm Safety Checks","Loiter Mode"],"terms":{"ekf3":[0,1],"yaw":[1,2],"inconsist":1,"us":[0,1,2],"batteri":0}})"#;
        let index = super::term_index(raw).unwrap();
        assert_eq!(super::index_term(&index.terms, "inconsistent"), Some("inconsist"));
        assert_eq!(super::index_term(&index.terms, "battery"), Some("batteri"));
        assert_eq!(super::fulltext_candidates(&index, "EKF3 Yaw inconsistent", 6), vec![1]);
        assert!(super::fulltext_candidates(&index, "using", 6).is_empty(), "a word on every page picks nothing");
    }

    #[test]
    fn a_folder_lists_its_own_entries() {
        let tree: Vec<String> = ["ArduCopter/", "ArduCopter/mode.cpp", "ArduCopter/mode.h", "ArduCopter/sub/", "ArduCopter/sub/x.cpp", "libraries/"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(super::folder_entries(&tree, "ArduCopter/"), vec!["ArduCopter/mode.cpp", "ArduCopter/mode.h", "ArduCopter/sub/"]);
        assert_eq!(super::folder_entries(&tree, ""), vec!["ArduCopter/", "libraries/"]);
    }

    #[test]
    fn a_hit_comes_with_its_function() {
        let text = "int a;\n\nvoid AP_X::check()\n{\n    int b = 1;\n    if (b) {\n        fail(\"Bad fix\");\n    }\n}\n\nvoid AP_X::other()\n{\n}\n";
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(super::enclosing_block(&lines, 6), (2, 8));
        let header: Vec<String> = (0..100).map(|n| format!("    void member_{n}();")).collect();
        let header: Vec<&str> = header.iter().map(String::as_str).collect();
        assert_eq!(super::enclosing_block(&header, 50), (40, 60), "a declaration has no function around it");
    }

    #[test]
    fn a_narrow_source_range_is_widened() {
        let lines: Vec<String> = (1..=1000).map(|n| n.to_string()).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let slice = super::line_window(&lines, 500, Some(540));
        assert_eq!((slice.start, slice.end), (445, 594));
        let head = super::line_window(&lines, 1, Some(20));
        assert_eq!((head.start, head.end), (1, 150));
    }

    #[test]
    fn a_source_glob_is_one_directory() {
        let (dir, file) = split_glob("libraries/AP_Motors/*.cpp").unwrap();
        assert_eq!(dir, "libraries/AP_Motors");
        assert_eq!(file, "*.cpp");
        assert!(glob_name("libraries/AP_Motors/AP_MotorsMulticopter.cpp", &file));
        assert!(!glob_name("libraries/AP_Motors/README.md", &file));
        assert!(split_glob("libraries/**/*.cpp").is_err());
        assert!(split_glob("libraries/AP_HAL_ChibiOS/hwdef/*Matek*/hwdef.dat").is_ok());
        assert!(split_glob("*/hwdef.dat").is_err());
        assert!(super::binary_path("libraries/AP_HAL_ChibiOS/hwdef/StellarF4/StellarF4-bot.png"));
        assert!(!super::binary_path("libraries/AP_HAL_ChibiOS/hwdef/StellarF4/hwdef.dat"));
        assert_eq!(super::path_frame("copter", "ArduPlane/tailsitter.cpp"), "plane");
        assert_eq!(super::path_frame("plane", "libraries/AP_GPS/AP_GPS.cpp"), "plane");
        assert_eq!(super::path_frame("copter", "Rover/mode.cpp"), "rover");
        assert!(split_glob("*.cpp").is_err());
        // A board folder by part of its name, whatever the case.
        let (_, board) = split_glob("libraries/AP_HAL_ChibiOS/hwdef/*stellar*").unwrap();
        assert!(glob_name("libraries/AP_HAL_ChibiOS/hwdef/StellarH7V2/", &board));
        assert!(!glob_name("libraries/AP_HAL_ChibiOS/hwdef/MatekH743/", &board));
        assert!(glob_name("libraries/AP_HAL_ChibiOS/hwdef/StellarH7V2/hwdef.dat", "hwdef*.dat"));
    }
}
