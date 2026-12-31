// Which parameter turns on the group another parameter is in, worked out from the parameter tables of a release's
// source and not from how names look.
//
// ArduPilot writes its parameters as tables (`var_info[]`), and a row can include another table under a name prefix.
// A row with `AP_PARAM_FLAG_ENABLE` is the switch of its table: while it is 0, the firmware leaves every row after it,
// with the tables those rows include, out of the parameter list (`AP_Param::next_group`). The switch is often called
// `_ENABLE`, and as often `_TYPE`, `_MONITOR`, `_FUNCTION`, `_DRIVER` or `_AXIS`.
// `AP_SUBGROUPVARPTR` includes the table of the driver that runs: those parameters exist only with that driver.
//
// The release on disk is read when there is one (`research::source_index`). Without it, the table shipped with the
// app answers: `resources/param-groups.json`, of the releases the app pins. The ignored test below writes that file.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use crate::research::macro_args;

/// The switches of one vehicle's parameters.
#[derive(Default, Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Groups {
    /// Each switch with the parameters it is the nearest switch of. A switch can be behind another one.
    switches: BTreeMap<String, Vec<String>>,
    /// How the names of a driver's own parameters start, with the switch of that group.
    drivers: BTreeMap<String, String>,
}

/// One parameter that a name depends on.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Switch {
    pub name: String,
    /// The name is one driver's or one type's own, and the firmware picks among them at boot: a switch that is not 0 is
    /// not enough.
    pub driver: bool,
}

impl Groups {
    fn nearest(&self, name: &str) -> Option<Switch> {
        // A vector is one row in the table and three names on the vehicle.
        let row = ["_X", "_Y", "_Z"].iter().find_map(|axis| name.strip_suffix(axis));
        for wanted in [Some(name), row].into_iter().flatten() {
            if let Some((switch, _)) = self.switches.iter().find(|(_, names)| names.iter().any(|n| n == wanted)) {
                return Some(Switch { name: switch.clone(), driver: false });
            }
        }
        self.drivers.iter()
            .filter(|(prefix, switch)| name.starts_with(prefix.as_str()) && name != switch.as_str())
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, switch)| Switch { name: switch.clone(), driver: true })
    }

    /// The switches in front of `name`, the outermost first. Empty for a parameter the vehicle always lists.
    pub fn of(&self, name: &str) -> Vec<Switch> {
        let mut found: Vec<Switch> = Vec::new();
        while let Some(next) = self.nearest(found.first().map_or(name, |s| s.name.as_str())) {
            if found.len() >= 6 || found.iter().any(|s| s.name == next.name) {
                break;
            }
            found.insert(0, next);
        }
        found
    }

    /// The parameters behind some switch.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.switches.values().flatten()
    }
}

/// The table shipped with the app for a vehicle type.
pub(crate) fn shipped(kind: &str) -> Option<&'static Groups> {
    static SHIPPED: OnceLock<HashMap<String, Groups>> = OnceLock::new();
    SHIPPED.get_or_init(|| serde_json::from_str(include_str!("../resources/param-groups.json")).unwrap_or_default()).get(kind)
}

enum Row {
    Param { name: String, switch: bool },
    /// Another table under a prefix: the names it can have in the source, the likeliest first.
    Table { prefix: String, table: String },
    Driver { prefix: String },
}

/// What the source files say, gathered file by file.
#[derive(Default)]
pub(crate) struct Tables {
    /// `AP_Beacon::var_info` with the folder it is in: each vehicle folder has a `ParametersG2::var_info` of its own.
    rows: HashMap<String, Vec<(String, Vec<Row>)>>,
    /// The class a class is made from: one without a table of its own uses that one's.
    bases: HashMap<String, String>,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(_)) if quoted => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            ('/', Some('/')) if !quoted => {
                while chars.peek().is_some_and(|c| *c != '\n') {
                    chars.next();
                }
                continue;
            }
            ('/', Some('*')) if !quoted => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
                continue;
            }
            ('"', _) => quoted = !quoted,
            ('\n', _) => quoted = false,
            _ => {}
        }
        out.push(c);
    }
    out
}

/// Each word of `text` with the text after it.
fn words(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let start = rest.find(is_word)?;
        let from = &rest[start..];
        let end = from.find(|c| !is_word(c)).unwrap_or(from.len());
        rest = &from[end..];
        Some((&from[..end], rest))
    })
}

fn row(call: &str, args: &[String]) -> Option<Row> {
    let text = |at: usize| args.get(at).and_then(|a| a.strip_prefix('"')?.strip_suffix('"')).map(str::to_string);
    let class = |at: usize, table: &str| args.get(at).map(|class| format!("{class}::{table}"));
    let included = |prefix: Option<String>, table: Option<String>| Some(Row::Table { prefix: prefix?, table: table? });
    match call {
        "AP_NESTEDGROUPINFO" => included(Some(String::new()), class(0, "var_info")),
        // The class and its further table, or another class's table by its whole name.
        "AP_SUBGROUPEXTENSION" => included(text(0), args.get(3).and_then(|table| if table.contains("::") { Some(table.clone()) } else { class(2, table) })),
        "AP_SUBGROUPVARPTR" => Some(Row::Driver { prefix: text(1)? }),
        "AP_SUBGROUPPTR" => included(text(1), class(4, "var_info")),
        "GGROUP" | "GOBJECT" | "GOBJECTPTR" => included(text(1), class(2, "var_info")),
        "GOBJECTN" => included(text(2), class(3, "var_info")),
        "PARAM_VEHICLE_INFO" => Some(Row::Table { prefix: String::new(), table: "AP_Vehicle::var_info".into() }),
        // `AP_SUBGROUPINFO2` is the OSD's own macro for the second table of a screen.
        _ if call.starts_with("AP_SUBGROUPINFO") => included(text(1), class(4, &format!("var_info{}", &call["AP_SUBGROUPINFO".len()..]))),
        _ if call.starts_with("AP_GROUPINFO") => Some(Row::Param { name: text(0)?, switch: args.iter().skip(5).any(|a| a.contains("AP_PARAM_FLAG_ENABLE")) }),
        _ => None,
    }
}

impl Tables {
    pub fn read(&mut self, path: &str, source: &str) {
        if path.ends_with(".h") {
            for rest in source.lines().filter_map(|line| line.trim_start().strip_prefix("class ")) {
                let head = rest.split(['{', ';']).next().unwrap_or("").replace("::", "\u{1}");
                let Some((name, from)) = head.split_once(':') else { continue };
                let name = name.split_whitespace().next().unwrap_or("");
                let base = from.split(',').next().unwrap_or("").split_whitespace().find(|w| !matches!(*w, "public" | "protected" | "private" | "virtual"));
                if let Some(base) = base.filter(|_| !name.is_empty()) {
                    self.bases.entry(name.to_string()).or_insert_with(|| base.replace('\u{1}', "::"));
                }
            }
        }
        if !source.contains("var_info") {
            return;
        }
        let text = without_comments(source);
        for (_, rest) in words(&text).filter(|(word, _)| matches!(*word, "GroupInfo" | "Info")) {
            // `const AP_Param::GroupInfo AP_Beacon::var_info[] = {`; some leave the `=` out.
            let rest = rest.trim_start();
            let name = &rest[..rest.find(|c| !is_word(c) && c != ':').unwrap_or(rest.len())];
            let Some(body) = rest[name.len()..].trim_start().strip_prefix('[').and_then(|r| r.trim_start().strip_prefix(']')) else { continue };
            let Some(body) = body.trim_start().trim_start_matches('=').trim_start().strip_prefix('{') else { continue };
            let body = &body[..body.find("};").unwrap_or(body.len())];
            let rows: Vec<Row> = words(body)
                .filter_map(|(call, after)| row(call, &if after.trim_start().starts_with('(') { macro_args(after) } else { Vec::new() }))
                .collect();
            let folder = path.split('/').next().unwrap_or("").to_string();
            self.rows.entry(name.to_string()).or_default().push((folder, rows));
        }
    }

    /// A table by the name a row gives it: as written, inside the class of the table that has the row, or without the
    /// namespaces in front. A vehicle's own folder comes before the libraries, and another vehicle's is not used.
    fn find(&self, table: &str, inside: &str, own: &str) -> Option<(&str, &Vec<Row>)> {
        let mut names = Vec::new();
        let mut scope = inside;
        while !scope.is_empty() {
            names.push(format!("{scope}::{table}"));
            scope = scope.rsplit_once("::").map_or("", |(outer, _)| outer);
        }
        let mut short = table;
        names.push(short.to_string());
        while let Some((_, rest)) = short.split_once("::").filter(|(_, rest)| rest.contains("::")) {
            names.push(rest.to_string());
            short = rest;
        }
        names.iter().find_map(|name| {
            let (key, found) = self.rows.get_key_value(name)?;
            let of = |folder: &str| found.iter().find(|(f, _)| f == folder).map(|(_, rows)| (key.as_str(), rows));
            of(own).or_else(|| of("libraries"))
        })
    }

    fn find_or_inherited(&self, table: &str, inside: &str, own: &str) -> Option<(&str, &Vec<Row>)> {
        let (class, last) = table.rsplit_once("::")?;
        let mut class = class.to_string();
        for _ in 0..5 {
            if let Some(found) = self.find(&format!("{class}::{last}"), inside, own) {
                return Some(found);
            }
            class = self.bases.get(class.rsplit("::").next()?)?.clone();
        }
        None
    }

    /// The switches of a vehicle type: its tables are walked from the vehicle's own, as the firmware walks them.
    pub fn groups(&self, kind: &str) -> Groups {
        let (vehicle, own) = match kind { "plane" => ("Plane", "ArduPlane"), "rover" => ("Rover", "Rover"), _ => ("Copter", "ArduCopter") };
        let mut walk = Walk { tables: self, own, groups: Groups::default(), switches: Vec::new(), drivers: Vec::new() };
        walk.table(&format!("{vehicle}::var_info"), "", "", None, 0);
        // A driver's switch stands in the table beside it, under the same prefix or a shorter one: `BATT_MONITOR` for
        // the `BATT_` of the driver's table.
        for (prefix, before) in std::mem::take(&mut walk.drivers) {
            let beside = walk.switches.iter().filter(|(at, _)| !at.is_empty() && prefix.starts_with(at.as_str())).max_by_key(|(at, _)| at.len()).map(|(_, name)| name.clone());
            if let Some(switch) = beside.or(before) {
                walk.groups.drivers.entry(prefix).or_insert(switch);
            }
        }
        walk.groups
    }
}

struct Walk<'a> {
    tables: &'a Tables,
    own: &'a str,
    groups: Groups,
    /// Every switch met, with the prefix of its table.
    switches: Vec<(String, String)>,
    /// Every driver's table met, with the switch in front of it.
    drivers: Vec<(String, Option<String>)>,
}

impl Walk<'_> {
    fn table(&mut self, table: &str, inside: &str, prefix: &str, switch: Option<String>, depth: usize) {
        let Some((key, rows)) = self.tables.find_or_inherited(table, inside, self.own).filter(|_| depth < 12) else { return };
        let class = key.rsplit_once("::").map_or("", |(class, _)| class);
        let mut switch = switch;
        for row in rows {
            match row {
                Row::Param { name, switch: turns_on } => {
                    let name = format!("{prefix}{name}");
                    if let Some(before) = switch.as_ref().filter(|before| **before != name) {
                        let names = self.groups.switches.entry(before.clone()).or_default();
                        if !names.contains(&name) {
                            names.push(name.clone());
                        }
                    }
                    if *turns_on {
                        self.switches.push((prefix.to_string(), name.clone()));
                        switch = Some(name);
                    }
                }
                Row::Table { prefix: more, table } => self.table(table, class, &format!("{prefix}{more}"), switch.clone(), depth + 1),
                Row::Driver { prefix: more } => self.drivers.push((format!("{prefix}{more}"), switch.clone())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(groups: &Groups, name: &str) -> Vec<(String, bool)> {
        groups.of(name).into_iter().map(|s| (s.name, s.driver)).collect()
    }

    #[test]
    fn a_switch_covers_what_stands_after_it_in_its_table() {
        let mut tables = Tables::default();
        tables.read("ArduCopter/Parameters.cpp", r#"
            const AP_Param::Info Copter::var_info[] = {
                GSCALAR(format_version, "FORMAT_VERSION", 0),
                // @Group: ROT
                GOBJECT(rotations, "ROT", NS::Rotations),
                GOBJECTN(battery, pname, "BATT", Battery),
                PARAM_VEHICLE_INFO,
                AP_VAREND
            };
            const AP_Param::GroupInfo ParametersG2::var_info[] = { AP_GROUPINFO("WRONG", 1, ParametersG2, x, 0), AP_GROUPEND };
        "#);
        tables.read("ArduPlane/Parameters.cpp", r#"const AP_Param::Info Plane::var_info[] = { GOBJECT(rotations, "PL", Rotations), AP_VAREND };"#);
        tables.read("libraries/a.cpp", r#"
            const AP_Param::GroupInfo Rotations::var_info[] {
                AP_GROUPINFO("_FIRST", 9, Rotations, first, 0),
                AP_GROUPINFO_FLAGS("_AXIS", 1, Rotations, axis, 0, AP_PARAM_FLAG_ENABLE | AP_PARAM_FLAG_HIDDEN),
                AP_GROUPINFO("_OFS", 2, Rotations, offset, 0), /* AP_GROUPINFO("_OLD", 3, Rotations, old, 0), */
                AP_SUBGROUPINFO(params[0], "1_", 3, Rotations, Params),
                AP_GROUPEND
            };
            const AP_Param::GroupInfo Rotations::Params::var_info[] = {
                AP_GROUPINFO_FLAGS("EN", 1, Params, enable, int8_t(Type::NONE), AP_PARAM_FLAG_ENABLE),
                AP_GROUPINFO("YAW", 2, Params, yaw, 0),
                AP_GROUPEND
            };
            const AP_Param::GroupInfo Battery::var_info[] = {
                AP_SUBGROUPINFO(params[0], "_", 1, Battery, Battery_Params),
                AP_SUBGROUPVARPTR(drivers[0], "_", 2, Battery, backend_var_info[0]),
                AP_GROUPEND
            };
            const AP_Param::GroupInfo Battery_Base::var_info[] = {
                AP_GROUPINFO_FLAGS("MONITOR", 1, Battery_Params, type, 0, AP_PARAM_FLAG_ENABLE),
                AP_GROUPINFO("CAPACITY", 2, Battery_Params, capacity, 0),
                AP_GROUPEND
            };
        "#);
        tables.read("libraries/a.h", "class Battery_Params : public Battery_Base { };");
        let copter = tables.groups("copter");
        let one = |switch: &str| vec![(switch.to_string(), false)];
        assert_eq!(names(&copter, "ROT_OFS_X"), one("ROT_AXIS"));
        assert_eq!(names(&copter, "ROT1_YAW"), vec![("ROT_AXIS".to_string(), false), ("ROT1_EN".to_string(), false)]);
        assert_eq!(names(&copter, "BATT_CAPACITY"), one("BATT_MONITOR"));
        assert_eq!(names(&copter, "BATT_VOLT_PIN"), vec![("BATT_MONITOR".to_string(), true)]);
        for free in ["ROT_FIRST", "ROT_AXIS", "ROT_OLD", "BATT_MONITOR", "FORMAT_VERSION"] {
            assert_eq!(names(&copter, free), vec![], "{free}");
        }
        assert_eq!(names(&tables.groups("plane"), "PL1_YAW").len(), 2);
    }

    #[test]
    fn the_shipped_table_names_the_switches_of_real_parameters() {
        let of = |kind: &str, name: &str| shipped(kind).expect("shipped").of(name).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(of("copter", "CUST_ROT1_YAW"), ["CUST_ROT_ENABLE"]);
        assert_eq!(of("copter", "INS_HNTCH_FREQ"), ["INS_HNTCH_ENABLE"]);
        assert_eq!(of("copter", "RELAY2_PIN"), ["RELAY2_FUNCTION"]);
        assert_eq!(of("copter", "BATT2_CAPACITY"), ["BATT2_MONITOR"]);
        assert_eq!(of("copter", "BATT_VOLT_PIN"), ["BATT_MONITOR"]);
        assert_eq!(of("copter", "SID_MAGNITUDE"), ["SID_AXIS"]);
        assert_eq!(of("copter", "OSD1_TXT_RES"), ["OSD_TYPE", "OSD1_ENABLE"]);
        assert_eq!(of("plane", "Q_TAILSIT_ANGLE"), ["Q_ENABLE", "Q_TAILSIT_ENABLE"]);
        assert_eq!(of("rover", "SAIL_ANGLE_MIN"), ["SAIL_ENABLE"]);
        for listed in ["FS_GCS_TIMEOUT", "ATC_RAT_RLL_P", "FENCE_ALT_MAX", "SERVO1_FUNCTION", "GPS1_TYPE"] {
            assert!(of("copter", listed).is_empty(), "{listed}");
        }
    }

    fn source_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("the source of the release").flatten() {
            let path = entry.path();
            if path.is_dir() {
                source_files(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "cpp" || ext == "h") {
                found.push(path);
            }
        }
    }

    /// Writes `resources/param-groups.json`. `scripts/gen-param-groups.mjs` runs it on the releases the app pins:
    /// `ARDULOOPS_SOURCE` is the folder that holds `Copter-4.7.3` and its like.
    #[test]
    #[ignore]
    fn write_the_shipped_table() {
        let root = std::path::PathBuf::from(std::env::var("ARDULOOPS_SOURCE").expect("ARDULOOPS_SOURCE"));
        let mut all: BTreeMap<&str, Groups> = BTreeMap::new();
        for kind in ["copter", "plane", "rover"] {
            let (a, b, c) = crate::research::OFFLINE_VERSION;
            let dir = root.join(format!("{}{}-{a}.{b}.{c}", kind[..1].to_uppercase(), &kind[1..]));
            let mut tables = Tables::default();
            let mut files = Vec::new();
            source_files(&dir, &mut files);
            files.sort();
            for file in files {
                let path = file.strip_prefix(&dir).expect("inside").to_string_lossy().replace('\\', "/");
                tables.read(&path, &String::from_utf8_lossy(&std::fs::read(&file).expect("read")));
            }
            let groups = tables.groups(kind);
            println!("{kind}: {} switches, {} parameters behind them, {} drivers", groups.switches.len(), groups.names().count(), groups.drivers.len());
            all.insert(kind, groups);
        }
        std::fs::write("resources/param-groups.json", serde_json::to_string(&all).expect("json")).expect("write");
    }
}
