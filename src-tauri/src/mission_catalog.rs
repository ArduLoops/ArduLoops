// The mission commands ArduPilot stores (AP_Mission::mavlink_int_to_mission_cmd), with the
// params it keeps for each. The table lives in src/lib/missionCommands.json, which the
// Mission screen reads too, so the bridge, the assistant's tools and the screen agree.

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Debug, Deserialize)]
pub struct Field {
    /// `p1`..`p4`, or `x`, `y`, `z` for an item without a place.
    pub f: String,
    pub label: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub note: Option<String>,
    /// The vehicle type that makes nothing of it.
    #[serde(default)]
    pub not: Option<String>,
    /// The value is an item number of the same mission (DO_JUMP's target).
    #[serde(default)]
    pub item: bool,
}

#[derive(Debug, Deserialize)]
pub struct Command {
    pub id: u32,
    pub kind: String,
    pub mav: String,
    /// The item carries a place in x, y, z.
    pub loc: bool,
    /// The one vehicle type that runs it, when not every type does.
    #[serde(default, rename = "for")]
    pub only: Option<String>,
    /// The vehicle type that skips it ("Skipping invalid cmd").
    #[serde(default)]
    pub not: Option<String>,
    #[serde(default)]
    pub p: Vec<Field>,
    #[serde(default)]
    pub xyz: Vec<Field>,
}

impl Command {
    /// Whether this vehicle type runs it.
    pub fn runs_on(&self, vehicle: &str) -> bool {
        self.only.as_deref().is_none_or(|only| only == vehicle) && self.not.as_deref() != Some(vehicle)
    }

    /// A navigation command (AP_Mission::is_nav_cmd): the mission waits for it to finish.
    pub fn nav(&self) -> bool {
        self.id <= 95 || matches!(self.id, 213 | 42702 | 42703)
    }
}

#[derive(Deserialize)]
struct CatalogFile {
    commands: Vec<Command>,
}

pub static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    serde_json::from_str::<CatalogFile>(include_str!("../../src/lib/missionCommands.json"))
        .expect("src/lib/missionCommands.json is valid")
        .commands
});

pub fn by_kind(kind: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.kind == kind)
}

pub fn by_id(id: u32) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// 0..3 for `p1`..`p4`.
pub fn param_index(field: &str) -> Option<usize> {
    match field {
        "p1" => Some(0),
        "p2" => Some(1),
        "p3" => Some(2),
        "p4" => Some(3),
        _ => None,
    }
}

/// One field as a reader sees it: "p1 hold s, 0 to 65535 (not ArduPlane)".
pub fn field_text(field: &Field) -> String {
    let mut s = format!("{} {}", field.f, field.label);
    if let Some(unit) = &field.unit {
        s.push(' ');
        s.push_str(unit);
    }
    match (field.min, field.item, field.max) {
        (Some(lo), true, _) => s.push_str(&format!(", {lo} or more")),
        (Some(lo), false, Some(hi)) => s.push_str(&format!(", {lo} to {hi}")),
        (Some(lo), false, None) => s.push_str(&format!(", {lo} or more")),
        (None, _, Some(hi)) => s.push_str(&format!(", up to {hi}")),
        (None, _, None) => {}
    }
    let unused = (field.not.as_deref() == Some("rover")).then_some("not Rover");
    let notes: Vec<&str> = field.note.as_deref().into_iter().chain(unused).collect();
    if !notes.is_empty() {
        s.push_str(&format!(" ({})", notes.join("; ")));
    }
    s
}

/// Everything the command keeps, as a reader sees it: "place; p1 hold s, 0 to 65535 (not ArduPlane)".
pub fn fields_text(c: &Command) -> String {
    let mut fields: Vec<String> = Vec::new();
    if c.loc {
        fields.push("place".into());
    }
    fields.extend(c.p.iter().chain(c.xyz.iter()).map(field_text));
    if fields.is_empty() {
        "no fields".into()
    } else {
        fields.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_parses_and_every_id_and_kind_is_unique() {
        assert!(COMMANDS.len() >= 60);
        let rover = |kind: &str| by_kind(kind).unwrap().runs_on("rover");
        assert!(rover("waypoint") && rover("loiter_time") && rover("set_reverse") && rover("set_yaw_speed"));
        assert!(!rover("takeoff") && !rover("land") && !rover("spline") && !rover("yaw"));
        assert!(by_kind("takeoff").unwrap().runs_on("copter") && !by_kind("set_reverse").unwrap().runs_on("copter"));
        for (i, a) in COMMANDS.iter().enumerate() {
            for b in COMMANDS.iter().skip(i + 1) {
                assert_ne!(a.id, b.id, "{}", a.kind);
                assert_ne!(a.kind, b.kind);
            }
            for f in &a.p {
                assert!(param_index(&f.f).is_some(), "{} {}", a.kind, f.f);
            }
            for f in &a.xyz {
                assert!(matches!(f.f.as_str(), "x" | "y" | "z"), "{} {}", a.kind, f.f);
                assert!(!a.loc, "{} has a place and xyz values", a.kind);
            }
        }
    }
}
