// The physics a copter, plane or rover SITL can start, and the JSON model file it can load. The table lives in
// src/lib/sitlCatalog.json (built by scripts/gen-sitl-catalog.mjs from the ArduPilot tree), which the SITL rail reads
// too, so the bridge, the assistant's tools and the screen agree.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, Deserialize)]
pub struct Model {
    pub vehicle: String,
    /// The app's name for this physics, stored by the rail.
    pub id: String,
    /// The `-M` model ArduPilot reads.
    pub model: String,
    pub label: String,
    /// The vehicle base this physics starts from in sim_vehicle.py (`copter`, `plane`, `rover`), or none when its own file is whole.
    #[serde(default)]
    pub base: Option<String>,
    /// Written as `--defaults` after the base: a fresh EEPROM takes them, a stored value stays.
    pub params: BTreeMap<String, f64>,
    /// Motors of the SIM_Frame frame, when this physics has one.
    #[serde(default)]
    pub motors: Option<u32>,
    /// It reads frame keys (mass, motor positions…) from a JSON model file.
    #[serde(default)]
    pub frame_json: bool,
    /// It reads plane coefficients from a JSON model file.
    #[serde(default)]
    pub aero_json: bool,
    /// It reads the plane options (`-catapult`…) from its model name.
    #[serde(default)]
    pub options: bool,
    /// The SIM_Frame motor table: [angle in degrees, yaw factor] per motor, in motor order.
    #[serde(default)]
    pub motor_layout: Option<Vec<[f64; 2]>>,
}

#[derive(Debug, Deserialize)]
pub struct PlaneOption {
    pub suffix: String,
    pub label: String,
    /// How SIM_Plane simulates it.
    #[serde(default)]
    pub does: String,
}

#[derive(Debug, Deserialize)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub vector: bool,
    #[serde(default)]
    pub param: Option<String>,
    /// ArduPilot's value when the model file leaves the key out.
    #[serde(default)]
    pub def: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    /// sim_vehicle.py's base defaults per vehicle: sensor calibration, RC ranges, battery monitor, flight modes.
    #[serde(default)]
    pub base: BTreeMap<String, BTreeMap<String, f64>>,
    pub models: Vec<Model>,
    pub plane_options: Vec<PlaneOption>,
    pub frame_fields: Vec<Field>,
    pub motor_fields: Vec<Field>,
    pub aero_fields: Vec<Field>,
}

pub static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../src/lib/sitlCatalog.json")).expect("sitlCatalog.json"));

/// The JSON model file next to the firmware. A bare name: the firmware opens it from its working directory, and the
/// Plane physics looks for its options in the whole model string, so the name has no dash.
pub const MODEL_JSON: &str = "model.json";

/// SIM_FRAME_MAX_ACTUATORS in libraries/SITL/SIM_Frame.h.
const MAX_MOTORS: u32 = 16;

pub fn models(vehicle: &str) -> impl Iterator<Item = &'static Model> {
    let vehicle = vehicle.to_string();
    CATALOG.models.iter().filter(move |m| m.vehicle == vehicle)
}

/// The physics `id` names for this vehicle; anything else is the vehicle's first.
pub fn model(vehicle: &str, id: &str) -> &'static Model {
    models(vehicle)
        .find(|m| m.id.eq_ignore_ascii_case(id))
        .or_else(|| models(vehicle).next())
        .expect("catalog has a model for each vehicle")
}

pub fn find(vehicle: &str, id: &str) -> Option<&'static Model> {
    models(vehicle).find(|m| m.id.eq_ignore_ascii_case(id))
}

/// What one start passes to the firmware.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    /// The `-M` value: model, options, and `:model.json` when a file goes with it.
    pub model_arg: String,
    /// `.parm` text for `--defaults`; empty for none.
    pub defaults: String,
    /// The JSON model file's text, when there is one.
    pub json: Option<String>,
}

/// Checks a start and builds what the firmware gets. The error names what was wrong and what is allowed.
pub fn launch(vehicle: &str, id: &str, options: &[String], json: Option<&Value>) -> Result<Launch, String> {
    let m = find(vehicle, id).ok_or_else(|| {
        let ids: Vec<&str> = models(vehicle).map(|m| m.id.as_str()).collect();
        format!("No {vehicle} physics `{id}`. Physics: {}.", ids.join(", "))
    })?;
    let mut model_arg = m.model.clone();
    for opt in options {
        if !m.options {
            return Err(format!("`{}` takes no options.", m.id));
        }
        let Some(o) = CATALOG.plane_options.iter().find(|o| o.suffix == *opt || o.suffix.trim_start_matches('-') == opt) else {
            let all: Vec<&str> = CATALOG.plane_options.iter().map(|o| o.suffix.as_str()).collect();
            return Err(format!("No option `{opt}`. Options: {}.", all.join(", ")));
        };
        if !model_arg.contains(&o.suffix) {
            model_arg.push_str(&o.suffix);
        }
    }
    let json = match json {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) if map.is_empty() => None,
        Some(Value::Object(map)) => Some(check_json(m, map)?),
        Some(_) => return Err("The model file is a JSON object of keys and numbers.".into()),
    };
    if json.is_some() {
        model_arg.push(':');
        model_arg.push_str(MODEL_JSON);
    }
    Ok(Launch { model_arg, defaults: defaults_text(m), json })
}

/// The `--defaults` text: the vehicle base as sim_vehicle.py loads it, then this physics' own values, each name once.
fn defaults_text(m: &Model) -> String {
    let mut out = String::new();
    if let Some(base) = m.base.as_deref().and_then(|b| CATALOG.base.get(b)) {
        let file = match m.base.as_deref() {
            Some("plane") => "models/plane.parm",
            Some("rover") => "default_params/rover.parm",
            _ => "default_params/copter.parm",
        };
        out.push_str(&format!("# ArduPilot SITL base, Tools/autotest/{file}\n"));
        for (name, value) in base.iter().filter(|(name, _)| !m.params.contains_key(*name)) {
            out.push_str(&format!("{name} {value}\n"));
        }
        if m.vehicle == "rover" {
            // SITL has no receiver. ArduRover booted with the radio failsafe on takes the radio for lost, and switching
            // the failsafe off later leaves it so until a reboot: no stick moves the vehicle.
            out.push_str("# No receiver here\nFS_THR_ENABLE 0\n");
        }
        out.push_str(&format!("# {}\n", m.label));
    }
    for (name, value) in &m.params {
        out.push_str(&format!("{name} {value}\n"));
    }
    out
}

/// The keys this physics reads from a model file.
pub fn allowed_keys(m: &Model) -> Vec<String> {
    let mut keys = Vec::new();
    if m.frame_json {
        keys.extend(CATALOG.frame_fields.iter().map(|f| f.key.clone()));
        let n = m.motors.unwrap_or(MAX_MOTORS).min(MAX_MOTORS);
        for i in 1..=n {
            keys.extend(CATALOG.motor_fields.iter().map(|f| format!("motor{i}_{}", f.key)));
        }
    }
    if m.aero_json {
        keys.extend(CATALOG.aero_fields.iter().map(|f| f.key.clone()));
    }
    keys
}

fn field_of(key: &str) -> Option<&'static Field> {
    if let Some(rest) = key.strip_prefix("motor") {
        let (_, name) = rest.split_once('_')?;
        return CATALOG.motor_fields.iter().find(|f| f.key == name);
    }
    CATALOG.frame_fields.iter().chain(CATALOG.aero_fields.iter()).find(|f| f.key == key)
}

/// Every key must be one this physics reads, with a finite number or an [x, y, z] of them. ArduPilot stops the
/// simulator on a value of the wrong type, so a wrong file is refused here instead.
fn check_json(m: &Model, map: &Map<String, Value>) -> Result<String, String> {
    if !m.frame_json && !m.aero_json {
        return Err(format!("`{}` reads no model file.", m.id));
    }
    let allowed = allowed_keys(m);
    let mut out = Map::new();
    for (key, value) in map {
        if !allowed.contains(key) {
            let what = match (m.frame_json, m.aero_json) {
                (true, true) => "frame, motor and plane keys",
                (true, false) => "frame and motor keys",
                _ => "plane keys",
            };
            let motors = m.motors.map(|n| format!(" Motors are motor1..motor{n}.")).unwrap_or_default();
            return Err(format!("`{key}` is not a key `{}` reads. It reads {what}, such as {}.{motors}", m.id, sample_keys(m)));
        }
        let field = field_of(key).ok_or_else(|| format!("`{key}` has no field"))?;
        let num = |v: &Value| v.as_f64().filter(|n| n.is_finite() && n.abs() < 1.0e6);
        let clean = if field.vector {
            let list = value.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("`{key}` is [x, y, z]."))?;
            let nums: Option<Vec<f64>> = list.iter().map(num).collect();
            Value::from(nums.ok_or_else(|| format!("`{key}` is three numbers."))?)
        } else {
            Value::from(num(value).ok_or_else(|| format!("`{key}` is one number."))?)
        };
        if matches!(key.as_str(), "mass" | "diagonal_size" | "disc_area" | "s" | "b" | "c") && clean.as_f64().unwrap_or(0.0) <= 0.0 {
            return Err(format!("`{key}` must be above 0."));
        }
        if key == "num_motors" && clean.as_f64() != m.motors.map(f64::from) {
            return Err(format!("`num_motors` is the frame's motor count: {} for `{}`.", m.motors.unwrap_or(0), m.id));
        }
        out.insert(key.clone(), clean);
    }
    serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())
}

fn sample_keys(m: &Model) -> String {
    let mut keys = Vec::new();
    if m.frame_json {
        keys.extend(["mass", "diagonal_size", "hoverThrOut", "motor1_position", "motor1_yaw"]);
    }
    if m.aero_json {
        keys.extend(["s", "b", "c_lift_a", "c_m_a", "CGOffset"]);
    }
    keys.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ")
}

/// Where the physics puts each motor the model file leaves out: SIM_Motor places it at its table angle, `diagonal_size`
/// from the centre (`SIM_Motor.cpp` setup_params), with the table's yaw factor.
pub fn frame_motors(m: &Model) -> Option<Value> {
    let layout = m.motor_layout.as_ref()?;
    let diag = CATALOG.frame_fields.iter().find(|f| f.key == "diagonal_size").and_then(|f| f.def.as_ref()).and_then(Value::as_f64).unwrap_or(0.35);
    let round = |v: f64| (v * 10_000.0).round() / 10_000.0;
    let rows: Vec<Value> = layout
        .iter()
        .enumerate()
        .map(|(i, [angle, yaw])| {
            let r = angle.to_radians();
            serde_json::json!({ "motor": i + 1, "angle_deg": angle, "yaw": yaw, "position": [round(r.cos() * diag), round(r.sin() * diag), 0.0] })
        })
        .collect();
    Some(serde_json::json!({ "diagonal_size": diag, "motors": rows }))
}

/// The model file fields, for the assistant: what each key is, its unit, and the SIM_FRM_ parameter (ArduPilot 4.8
/// and later) that changes it while the simulator runs.
pub fn fields_json(m: &Model) -> Value {
    let row = |f: &Field| {
        let mut v = serde_json::json!({ "key": f.key, "what": f.label });
        if !f.unit.is_empty() {
            v["unit"] = f.unit.clone().into();
        }
        if f.vector {
            v["vector"] = true.into();
        }
        if let Some(p) = &f.param {
            v["param"] = p.clone().into();
        }
        if let Some(d) = f.def.as_ref().filter(|d| !d.is_null()) {
            v["default"] = d.clone();
        }
        v
    };
    let mut out = serde_json::json!({});
    if m.frame_json {
        out["frame"] = CATALOG.frame_fields.iter().map(row).collect::<Vec<_>>().into();
        out["motor"] = CATALOG.motor_fields.iter().map(row).collect::<Vec<_>>().into();
    }
    if m.aero_json {
        out["plane"] = CATALOG.aero_fields.iter().map(row).collect::<Vec<_>>().into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn first_release_ids_still_name_the_same_physics() {
        for (vehicle, id, model) in [("copter", "+", "+"), ("copter", "x", "x"), ("copter", "hexax", "hexax"), ("plane", "plane-elevon", "plane-elevon")] {
            assert_eq!(find(vehicle, id).map(|m| m.model.as_str()), Some(model));
        }
        assert_eq!(model("copter", "nope").id, "+");
        assert_eq!(find("copter", "hexa").unwrap().params.get("FRAME_CLASS"), Some(&2.0));
        assert_eq!(find("plane", "plane-elevon").unwrap().params.get("SERVO4_FUNCTION"), Some(&0.0));
    }

    #[test]
    fn a_frame_file_goes_with_the_model_name() {
        let l = launch("copter", "hexax", &[], Some(&json!({ "mass": 2.8, "motor1_position": [0.0, 0.18, 0.0], "motor1_yaw": -1 }))).unwrap();
        assert_eq!(l.model_arg, "hexax:model.json");
        assert!(l.json.unwrap().contains("\"motor1_position\""));
        assert!(l.defaults.contains("FRAME_CLASS 2\n"));
        // The copter base comes first: the small accel offsets mark the IMU calibrated, as under sim_vehicle.py.
        assert!(l.defaults.contains("INS_ACCOFFS_X 0.001\n"));
        assert!(l.defaults.contains("RC1_MIN 1000\n"));
        assert_eq!(l.defaults.matches("FRAME_CLASS ").count(), 1);
    }

    #[test]
    fn a_wrong_file_is_refused_with_what_is_allowed() {
        let e = launch("copter", "hexax", &[], Some(&json!({ "motor7_position": [0, 0, 0] }))).unwrap_err();
        assert!(e.contains("motor1..motor6"), "{e}");
        let e = launch("copter", "x", &[], Some(&json!({ "c_lift_a": 5 }))).unwrap_err();
        assert!(e.contains("frame and motor keys"), "{e}");
        assert!(launch("copter", "x", &[], Some(&json!({ "motor1_position": [0, 1] }))).is_err());
        assert!(launch("copter", "x", &[], Some(&json!({ "mass": "3" }))).is_err());
        assert!(launch("copter", "x", &[], Some(&json!({ "mass": 0 }))).is_err());
    }

    #[test]
    fn plane_options_and_coefficients() {
        let opts = vec!["catapult".to_string(), "-heavy".to_string()];
        let l = launch("plane", "plane-vtail", &opts, Some(&json!({ "c_lift_a": 5.5, "CGOffset": [-0.1, 0, -0.05] }))).unwrap();
        assert_eq!(l.model_arg, "plane-vtail-catapult-heavy:model.json");
        assert!(launch("plane", "glider", &opts, None).is_err());
        assert!(launch("plane", "plane", &["-wings".to_string()], None).is_err());
        let q = launch("plane", "quadplane", &[], Some(&json!({ "mass": 4.0, "c_lift_a": 6.0 }))).unwrap();
        assert_eq!(q.model_arg, "quadplane:model.json");
    }

    #[test]
    fn a_rover_starts_from_its_own_base() {
        assert_eq!(model("rover", "nope").id, "rover");
        let l = launch("rover", "rover-skid", &[], None).unwrap();
        assert_eq!(l.model_arg, "rover-skid");
        assert!(l.defaults.contains("default_params/rover.parm") && l.defaults.contains("INS_ACCOFFS_X 0.001\n"));
        // The physics' own value wins over the base's.
        assert!(l.defaults.contains("CRUISE_SPEED 3\n") && !l.defaults.contains("CRUISE_SPEED 5\n"));
        assert!(l.defaults.contains("FS_THR_ENABLE 0\n"));
        assert!(!launch("copter", "x", &[], None).unwrap().defaults.contains("FS_THR_ENABLE 0"));
        assert_eq!(find("rover", "motorboat").unwrap().params.get("FRAME_CLASS"), Some(&2.0));
        assert!(launch("rover", "rover", &[], Some(&json!({ "mass": 2.0 }))).unwrap_err().contains("reads no model file"));
        assert!(launch("rover", "rover", &["catapult".to_string()], None).is_err());
    }
}
