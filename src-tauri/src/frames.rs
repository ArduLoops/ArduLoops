// Motor layouts of ArduPilot's built-in multicopter frames, and what a mixer does on a given geometry: `frame_layout`.
//
// `resources/motor-layouts.json` is written by scripts/gen-motor-layouts.mjs from AP_MotorsMatrix.cpp at a stable
// Copter tag, which the file names. A row there is the source's own row; its place in the array is the motor number.
//
// The geometry model is the one the mixer itself assumes: each motor gives thrust along body z at (x forward, y right)
// and a drag torque about z of the sign of its spin. A command's effect on an axis is the sum over motors of its factor
// times that motor's lever on the axis: roll -y, pitch x, yaw spin, throttle 1. Arms, tilt and the wake of a coaxial
// rotor are outside that model.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

const AXES: [&str; 4] = ["roll", "pitch", "yaw", "throttle"];
const EPS: f64 = 1e-9;

fn layouts() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(include_str!("../resources/motor-layouts.json")).unwrap_or(Value::Null))
}

#[derive(Clone, Debug)]
struct Motor {
    n: usize,
    x: f64,
    y: f64,
    /// Drag torque sign: 1 counter-clockwise, -1 clockwise, 0 none.
    spin: f64,
    /// Roll, pitch and yaw factors before normalisation.
    f: [f64; 3],
    /// Throttle factor: 1, or less for the layer a co-rotating frame runs slower.
    throttle: f64,
    order: u32,
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    let r = (v * k).round() / k;
    if r == 0.0 { 0.0 } else { r }
}

fn spin_name(spin: f64) -> &'static str {
    if spin > 0.0 { "ccw" } else if spin < 0.0 { "cw" } else { "none" }
}

/// Bearing from the nose, clockwise seen from above, and a side name for it.
fn side(x: f64, y: f64) -> (f64, &'static str) {
    if x.abs() < EPS && y.abs() < EPS {
        return (0.0, "centre");
    }
    let deg = y.atan2(x).to_degrees();
    let names = ["front", "front-right", "right", "rear-right", "rear", "rear-left", "left", "front-left"];
    let k = (((deg + 360.0 + 22.5) % 360.0) / 45.0) as usize % 8;
    (round(deg, 1), names[k])
}

/// The output function ArduPilot gives motor `n` (SERVOx_FUNCTION).
fn servo_function(n: usize) -> u32 {
    match n {
        1..=8 => 32 + n as u32,
        9..=12 => 73 + n as u32,
        _ => 147 + n as u32,
    }
}

fn test_letter(order: u32) -> String {
    if (1..=26).contains(&order) { ((b'A' + order as u8 - 1) as char).to_string() } else { order.to_string() }
}

/// A class or a type given as a number or a name.
fn pick(arg: &Value, names: &Value) -> Option<String> {
    if let Some(n) = arg.as_u64() {
        return Some(n.to_string());
    }
    let s = arg.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if s.parse::<u64>().is_ok() || s == "default" {
        return Some(s.to_string());
    }
    let want = s.to_ascii_uppercase().replace([' ', '-'], "_");
    names.as_object()?.iter().find_map(|(k, v)| {
        let name = v.as_str().unwrap_or("").split(' ').next().unwrap_or("");
        (name == want).then(|| k.clone())
    })
}

/// Motors of one built-in frame, with ArduPilot's factors and the direction of each motor.
fn table_motors(frame: &Value) -> Vec<Motor> {
    let rows = frame["motors"].as_array().cloned().unwrap_or_default();
    rows.iter().enumerate().map(|(i, r)| {
        let num = |k: &str| r[k].as_f64();
        let yaw = num("yaw").unwrap_or(0.0);
        let scale = num("scale").unwrap_or(1.0);
        let (roll, pitch, x, y) = if let Some(a) = num("angle") {
            let rad = a.to_radians();
            ((a + 90.0).to_radians().cos(), rad.cos(), rad.cos(), rad.sin())
        } else if let (Some(ra), Some(pa)) = (num("roll_angle"), num("pitch_angle")) {
            let roll = (ra + 90.0).to_radians().cos();
            let pitch = pa.to_radians().cos();
            (roll, pitch, pitch, -roll)
        } else {
            let roll = num("roll").unwrap_or(0.0);
            let pitch = num("pitch").unwrap_or(0.0);
            (roll, pitch, pitch, -roll)
        };
        Motor { n: i + 1, x, y, spin: yaw.signum() * (yaw != 0.0) as i32 as f64, f: [roll * scale, pitch * scale, yaw * scale], throttle: scale, order: r["order"].as_u64().unwrap_or(0) as u32 }
    }).collect()
}

/// A built-in matrix frame by FRAME_CLASS and FRAME_TYPE: its name and each motor's roll, pitch, and yaw
/// factor, in motor-number order. Roll is positive for a motor left of centre, pitch for one ahead of it,
/// yaw for one that spins counter-clockwise. None for a class that is not a motor matrix.
pub fn matrix_factors(class: i64, ftype: i64) -> Option<(String, Vec<[f64; 3]>)> {
    let data = layouts();
    let c = class.to_string();
    let cls = data["classes"].get(&c)?;
    let entry = cls["types"].get(ftype.to_string()).or_else(|| cls["types"].get("default"))?;
    let name = format!("{} {}", data["class_names"][&c].as_str().unwrap_or(""), entry["label"].as_str().unwrap_or(""));
    Some((name.trim().to_string(), table_motors(entry).iter().map(|m| m.f).collect()))
}

fn spin_arg(v: &Value) -> Option<f64> {
    match v.as_str()?.to_ascii_lowercase().as_str() {
        "cw" => Some(-1.0),
        "ccw" => Some(1.0),
        "none" => Some(0.0),
        _ => None,
    }
}

/// Solves a·x = b for a small square system; None when it is singular.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    let scale = a.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs())).max(1.0);
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-9 * scale {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for row in 0..n {
            if row != col {
                let k = a[row][col] / a[col][col];
                for c in col..n {
                    a[row][c] -= k * a[col][c];
                }
                b[row] -= k * b[col];
            }
        }
    }
    Some((0..n).map(|i| b[i] / a[i][i]).collect())
}

/// The lever of each motor on each axis: roll -y, pitch x, yaw spin, throttle 1.
fn levers(m: &[Motor]) -> [Vec<f64>; 4] {
    [m.iter().map(|m| -m.y).collect(), m.iter().map(|m| m.x).collect(), m.iter().map(|m| m.spin).collect(), vec![1.0; m.len()]]
}

/// The minimum-norm factors that give `target` on the four axes and nothing on the others: Gᵀ (G Gᵀ)⁻¹ target.
fn least_factors(g: &[Vec<f64>; 4], target: [f64; 4]) -> Option<Vec<f64>> {
    let gg: Vec<Vec<f64>> = (0..4).map(|a| (0..4).map(|b| g[a].iter().zip(&g[b]).map(|(p, q)| p * q).sum()).collect()).collect();
    let w = solve(gg, target.to_vec())?;
    Some((0..g[0].len()).map(|i| (0..4).map(|a| g[a][i] * w[a]).sum()).collect())
}

/// ArduPilot's normalise_rpy_factors: each axis scaled so its largest factor is 0.5.
fn normalise(col: &[f64]) -> Vec<f64> {
    let max = col.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if max < EPS { col.to_vec() } else { col.iter().map(|v| 0.5 * v / max).collect() }
}

fn effect(lever: &[f64], factors: &[f64]) -> f64 {
    lever.iter().zip(factors).map(|(a, b)| a * b).sum()
}

/// What each command does on every axis, as a share of what that axis's own command gives.
fn couplings(g: &[Vec<f64>; 4], cols: &[Vec<f64>; 4]) -> Vec<Value> {
    let mut out = Vec::new();
    for b in 0..3 {
        let own = effect(&g[b], &cols[b]);
        if own.abs() < EPS {
            continue;
        }
        for a in 0..4 {
            if a == b {
                continue;
            }
            let share = effect(&g[b], &cols[a]) / own;
            // Throttle on an axis is reported by `hover`; here only the attitude commands.
            if a == 3 || share.abs() < 0.02 {
                continue;
            }
            out.push(json!({ "command": AXES[a], "adds": AXES[b], "share": round(share, 3) }));
        }
    }
    out
}

fn code_ref(path: &str, line: Option<u64>, what: &str, tag: &str) -> Value {
    let url = match line {
        Some(l) => format!("https://github.com/ArduPilot/ardupilot/blob/{tag}/{path}#L{l}"),
        None => format!("https://github.com/ArduPilot/ardupilot/blob/{tag}/{path}"),
    };
    json!({ "what": what, "url": url })
}

fn fail(text: impl Into<String>) -> Value {
    json!({ "ok": false, "error": text.into() })
}

pub fn frame_layout(args: &Value, params: &HashMap<String, f64>) -> Value {
    let data = layouts();
    if data.is_null() {
        return fail("The frame table is missing from this build.");
    }
    let tag = data["tag"].as_str().unwrap_or("");
    let custom = args["motors"].as_array().filter(|m| !m.is_empty()).cloned();

    // The frame: the arguments, or the linked vehicle's FRAME_CLASS and FRAME_TYPE.
    let mut from = "arguments";
    let mut class = pick(&args["frame_class"], &data["class_names"]);
    let mut ftype = pick(&args["frame_type"], &data["type_names"]);
    if args.get("frame_class").is_some_and(|v| !v.is_null()) && class.is_none() {
        return fail(format!("Unknown frame_class. Classes: {}", data["class_names"]));
    }
    if class.is_none() && custom.is_none() {
        // Rover has parameters of the same names: there they are the vehicle (rover, boat, balance bot) and its omni layout.
        if params.contains_key("ATC_STR_RAT_P") {
            return fail("The vehicle is a rover: its FRAME_CLASS and FRAME_TYPE are not a multicopter frame, and its motors are the outputs with the throttle functions. Pass frame_class for a multicopter.");
        }
        if let Some(c) = params.get("FRAME_CLASS") {
            class = Some((*c as i64).to_string());
            ftype = params.get("FRAME_TYPE").map(|t| (*t as i64).to_string());
            from = "vehicle FRAME_CLASS and FRAME_TYPE";
        } else {
            return fail("Pass frame_class (and frame_type), or motors for a custom layout. No vehicle FRAME_CLASS is known.");
        }
    }
    let scripting = matches!(class.as_deref(), Some("15") | Some("17"));
    let mut frame = Map::new();
    let mut code = Vec::new();
    let mut base: Vec<Motor> = Vec::new();
    let mut siblings: Vec<Value> = Vec::new();
    let matrix = data["code"]["matrix"].as_str().unwrap_or("libraries/AP_Motors/AP_MotorsMatrix.cpp");

    if let Some(c) = class.as_deref().filter(|_| !scripting) {
        let class_name = data["class_names"][c].as_str().unwrap_or("").to_string();
        let Some(cls) = data["classes"].get(c) else {
            let file = data["code"]["other_classes"][&class_name].as_str().unwrap_or("libraries/AP_Motors/");
            return json!({
                "ok": false,
                "frame_class": c, "class_name": class_name, "from": from,
                "error": "This class is not a motor matrix: its mixing is its own code.",
                "code": [code_ref(file, None, "the mixer of this frame class", tag)],
            });
        };
        let t = ftype.clone().unwrap_or_else(|| "1".into());
        let (t, entry) = match cls["types"].get(&t) {
            Some(e) => (t, e),
            None => match cls["types"].get("default") {
                Some(e) => ("default".to_string(), e),
                None => {
                    let have: Vec<String> = cls["types"].as_object().map(|o| o.iter().map(|(k, v)| format!("{k} {}", v["name"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                    return fail(format!("{class_name} has no FRAME_TYPE {t} in ArduPilot; the motors do not set up. Types: {}", have.join(", ")));
                }
            },
        };
        frame.insert("frame_class".into(), json!(c.parse::<u64>().unwrap_or(0)));
        frame.insert("class_name".into(), json!(class_name));
        frame.insert("frame_type".into(), t.parse::<u64>().map(|v| json!(v)).unwrap_or_else(|_| json!(t)));
        frame.insert("type_name".into(), json!(entry["label"]));
        if let Some(comment) = entry["comment"].as_str().filter(|s| !s.is_empty()) {
            frame.insert("comment".into(), json!(comment));
        }
        base = table_motors(entry);
        // The class's other types, for a geometry that one of them already describes.
        if let Some(all) = cls["types"].as_object() {
            for (k, v) in all.iter().filter(|(k, _)| **k != t) {
                let mut row = json!({ "frame_type": k.parse::<u64>().map(|n| json!(n)).unwrap_or_else(|_| json!(k)), "name": v["label"] });
                if let Some(cm) = v["comment"].as_str().filter(|s| !s.is_empty()) {
                    row["comment"] = json!(cm);
                }
                siblings.push(row);
            }
        }
        code.push(code_ref(matrix, entry["line"].as_u64(), "this frame's rows: the row order is the motor number, each row {angle or roll and pitch factor, yaw factor, test order}", tag));
        code.push(code_ref(matrix, cls["line"].as_u64(), "every frame type of this class", tag));
    } else {
        frame.insert("class_name".into(), json!(if scripting { "SCRIPTING_MATRIX" } else { "custom" }));
    }
    if custom.is_some() && !siblings.is_empty() {
        frame.insert("other_types".into(), json!(siblings));
    }
    frame.insert("from".into(), json!(from));
    frame.insert("tag".into(), json!(tag));

    // A custom layout: positions for the built-in motors, or a whole frame of its own.
    let mut warnings: Vec<String> = Vec::new();
    let mut geometry = false;
    let mut motors = base.clone();
    let arm_default = args["arm_length"].as_f64();
    if let Some(list) = &custom {
        geometry = true;
        if base.is_empty() {
            for (i, m) in list.iter().enumerate() {
                let n = m["number"].as_u64().map(|v| v as usize).unwrap_or(i + 1);
                let (x, y) = match (m["x"].as_f64(), m["y"].as_f64(), m["arm"].as_f64(), m["angle"].as_f64()) {
                    (Some(x), Some(y), _, _) => (x, y),
                    (_, _, Some(arm), Some(a)) => (arm * a.to_radians().cos(), arm * a.to_radians().sin()),
                    _ => return fail(format!("motor {n}: pass x and y, or arm and angle")),
                };
                let spin = spin_arg(&m["spin"]).or_else(|| m["yaw"].as_f64().map(|v| v.signum()));
                let Some(spin) = spin else { return fail(format!("motor {n}: pass spin (cw or ccw)")) };
                let given = [m["roll"].as_f64(), m["pitch"].as_f64(), m["yaw"].as_f64()];
                let f = [given[0].unwrap_or(-y), given[1].unwrap_or(x), given[2].unwrap_or(spin)];
                motors.push(Motor { n, x, y, spin, f, throttle: 1.0, order: m["order"].as_u64().unwrap_or(n as u64) as u32 });
            }
            motors.sort_by_key(|m| m.n);
        } else {
            let listed: Vec<usize> = list.iter().enumerate().map(|(i, m)| m["number"].as_u64().map(|v| v as usize).unwrap_or(i + 1)).collect();
            for (m, &n) in list.iter().zip(&listed) {
                let Some(motor) = motors.iter_mut().find(|x| x.n == n) else {
                    return fail(format!("motor {n} is not in this frame ({} motors)", base.len()));
                };
                let dir = (motor.x.hypot(motor.y)).max(EPS);
                let (ux, uy) = (motor.x / dir, motor.y / dir);
                match (m["x"].as_f64(), m["y"].as_f64(), m["arm"].as_f64()) {
                    (Some(x), Some(y), _) => (motor.x, motor.y) = (x, y),
                    (_, _, Some(arm)) => {
                        let (ax, ay) = match m["angle"].as_f64() {
                            Some(a) => (a.to_radians().cos(), a.to_radians().sin()),
                            None => (ux, uy),
                        };
                        (motor.x, motor.y) = (arm * ax, arm * ay);
                    }
                    _ => {}
                }
                if let Some(s) = spin_arg(&m["spin"]) {
                    if s != motor.spin {
                        warnings.push(format!("motor {n} spins {} on this frame in ArduPilot; the layout given says {}", spin_name(motor.spin), spin_name(s)));
                        motor.spin = s;
                    }
                }
            }
            if let Some(arm) = arm_default {
                for motor in motors.iter_mut().filter(|m| !listed.contains(&m.n)) {
                    let d = motor.x.hypot(motor.y).max(EPS);
                    (motor.x, motor.y) = (arm * motor.x / d, arm * motor.y / d);
                }
            }
        }
    }
    if motors.is_empty() {
        return fail("Pass frame_class and frame_type of a built-in frame, or motors with positions and spin.");
    }
    if let Some(cg) = args["cg"].as_array() {
        let (cx, cy) = (cg.first().and_then(Value::as_f64).unwrap_or(0.0), cg.get(1).and_then(Value::as_f64).unwrap_or(0.0));
        for m in motors.iter_mut() {
            m.x -= cx;
            m.y -= cy;
        }
        geometry = true;
    }

    let n = motors.len();
    let g = levers(&motors);
    // The mixer in use: ArduPilot's factors, normalised as the firmware does.
    let cols: [Vec<f64>; 4] = [
        normalise(&motors.iter().map(|m| m.f[0]).collect::<Vec<_>>()),
        normalise(&motors.iter().map(|m| m.f[1]).collect::<Vec<_>>()),
        normalise(&motors.iter().map(|m| m.f[2]).collect::<Vec<_>>()),
        motors.iter().map(|m| m.throttle).collect(),
    ];
    let coupling = couplings(&g, &cols);

    let mut findings: Vec<String> = Vec::new();
    let cw = motors.iter().filter(|m| m.spin < 0.0).count();
    let ccw = motors.iter().filter(|m| m.spin > 0.0).count();
    if cw + ccw < n {
        findings.push(format!("{} motor(s) have yaw factor 0: yaw does not come from their drag torque", n - cw - ccw));
    }
    for c in &coupling {
        findings.push(format!(
            "A {} command adds {} on {} ({:.0}% of what a {} command of the same size gives).",
            c["command"].as_str().unwrap_or(""),
            if c["share"].as_f64().unwrap_or(0.0) > 0.0 { "a positive moment" } else { "a negative moment" },
            c["adds"].as_str().unwrap_or(""),
            c["share"].as_f64().unwrap_or(0.0).abs() * 100.0,
            c["adds"].as_str().unwrap_or(""),
        ));
    }
    // Motors at one point: a coaxial pair.
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let scale = motors[i].x.hypot(motors[i].y).max(motors[j].x.hypot(motors[j].y)).max(EPS);
            if (motors[i].x - motors[j].x).hypot(motors[i].y - motors[j].y) < 1e-3 * scale {
                pairs.push(json!([motors[i].n, motors[j].n]));
            }
        }
    }
    if !pairs.is_empty() {
        findings.push("Some motors share a position (coaxial): the model gives each its full thrust, which a lower rotor in the upper rotor's wake does not make.".into());
    }

    // Hover: the thrust shares that hold no moment, and what equal thrust (equal throttle factor) leaves for the
    // attitude controller to hold.
    let hover = least_factors(&g, [0.0, 0.0, 0.0, 1.0]).map(|t| {
        let mean = 1.0 / n as f64;
        let mut trim = Map::new();
        for b in 0..3 {
            let own = effect(&g[b], &cols[b]);
            if own.abs() > EPS {
                let held = -effect(&g[b], &cols[3]) / own * mean;
                if held.abs() >= 0.01 {
                    trim.insert(AXES[b].into(), json!(round(held, 3)));
                }
            }
        }
        let shares: Vec<Value> = motors.iter().zip(&t).map(|(m, v)| json!({ "motor": m.n, "share": round(v / mean, 3) })).collect();
        let unequal = t.iter().any(|v| (v / mean - 1.0).abs() > 0.02);
        if t.iter().any(|v| *v < 0.0) {
            findings.push("Hover without a moment needs negative thrust on a motor: this layout cannot hover level on thrust alone.".into());
        } else if t.iter().any(|v| (v / mean - 1.0).abs() > 0.05) {
            findings.push("Hovering without a moment needs unequal thrust: see hover.shares (1 is the mean).".into());
        }
        if !trim.is_empty() {
            findings.push("With equal thrust the controller holds a steady command at hover: see hover.held.".into());
        }
        // Equal thrust that holds no moment says nothing: the block is left out.
        if !unequal && trim.is_empty() {
            return Value::Null;
        }
        let mut h = json!({ "shares": shares });
        if !trim.is_empty() {
            h["held"] = Value::Object(trim);
        }
        h
    }).filter(|h| !h.is_null());

    // Factors that give each attitude axis alone on this geometry.
    let mut suggestion = Value::Null;
    if geometry || !coupling.is_empty() {
        let solved: Option<Vec<Vec<f64>>> = (0..3).map(|a| {
            let mut target = [0.0; 4];
            target[a] = 1.0;
            least_factors(&g, target).map(|c| normalise(&c))
        }).collect();
        match solved {
            Some(s) => {
                let flips: Vec<usize> = motors.iter().zip(&s[2]).filter(|(m, y)| m.spin != 0.0 && m.spin * **y < 0.0).map(|(m, _)| m.n).collect();
                let yaw_now = effect(&g[2], &cols[2]);
                let yaw_new = effect(&g[2], &s[2]);
                let rows: Vec<Value> = motors.iter().enumerate().map(|(i, m)| json!({
                    "motor": m.n, "roll": round(s[0][i], 3), "pitch": round(s[1][i], 3), "yaw": round(s[2][i], 3),
                })).collect();
                let mut lua: Vec<String> = motors.iter().enumerate().map(|(i, m)| format!(
                    "MotorsMatrix:add_motor_raw({}, {:.3}, {:.3}, {:.3}, {})", m.n - 1, s[0][i], s[1][i], s[2][i], m.order
                )).collect();
                lua.push(format!("assert(MotorsMatrix:init({n}), \"Failed to init MotorsMatrix\")"));
                lua.push("motors:set_frame_string(\"custom\")".into());
                let mut v = json!({
                    "factors": rows,
                    "yaw_authority": if yaw_now.abs() > EPS { json!(round(yaw_new / yaw_now, 3)) } else { Value::Null },
                    "lua": lua.join("\n"),
                    "params": { "FRAME_CLASS": 15, "SCR_ENABLE": 1 },
                });
                if !flips.is_empty() {
                    v["yaw_against_spin"] = json!(flips);
                    findings.push("In the decoupled factors some motors' yaw factor is against their spin: see suggestion.yaw_against_spin.".into());
                }
                if let Some(a) = v["yaw_authority"].as_f64().filter(|a| (a - 1.0).abs() > 0.02) {
                    findings.push(format!("The decoupled factors give {:.0}% of the yaw torque the factors in use give at full command.", a * 100.0));
                }
                suggestion = v;
            }
            None => findings.push("Roll, pitch, yaw and throttle are not independent on this layout: no factors give each axis alone.".into()),
        }
    }
    if geometry && base.len() == n && !base.is_empty() && !coupling.is_empty() {
        findings.push(format!("ArduPilot's {} factors take the built-in positions; on these positions they couple axes.", frame.get("type_name").and_then(Value::as_str).unwrap_or("frame")));
    }
    findings.extend(warnings);

    let rows: Vec<Value> = motors.iter().enumerate().map(|(i, m)| {
        let (bearing, side_name) = side(m.x, m.y);
        let mut row = json!({
            "motor": m.n,
            "servo_function": servo_function(m.n),
            "bearing_deg": bearing,
            "side": side_name,
            "x": round(m.x, 4),
            "y": round(m.y, 4),
            "spin": spin_name(m.spin),
            "test": test_letter(m.order),
            "roll": round(cols[0][i], 3),
            "pitch": round(cols[1][i], 3),
            "yaw": round(cols[2][i], 3),
        });
        if motors.iter().any(|m| m.throttle != 1.0) {
            row["throttle"] = json!(m.throttle);
        }
        row
    }).collect();

    let c = &data["code"];
    let luadoc = c["luadoc"].as_str().unwrap_or("libraries/AP_Scripting/docs/docs.lua");
    code.push(code_ref(matrix, c["add_motor"].as_u64(), "an angle becomes roll factor cos(angle+90°) and pitch factor cos(angle): every motor at one radius", tag));
    code.push(code_ref(matrix, c["normalise_rpy_factors"].as_u64(), "each axis scaled so its largest factor is 0.5", tag));
    code.push(code_ref(matrix, c["output_armed_stabilizing"].as_u64(), "the mix: yaw is cut to what fits beside roll and pitch (yaw_allowed); the motor with least room per yaw factor sets it", tag));
    if !suggestion.is_null() || scripting {
        code.push(code_ref(luadoc, c["luadoc_motors_matrix"].as_u64(), "MotorsMatrix in Lua: add_motor_raw(motor_num from 0, roll, pitch, yaw, testing_order), init(count), set_throttle_factor", tag));
        if let Some(ex) = c["examples"].as_object() {
            for path in ex.values().filter_map(Value::as_str) {
                code.push(code_ref(path, None, "a scripted motor matrix", tag));
            }
        }
    }

    let mut out = json!({
        "ok": true,
        "frame": Value::Object(frame),
        "motors": rows,
        "couplings": coupling,
        "findings": findings,
        "code": code,
        "note": doc_note(),
    });
    if !pairs.is_empty() {
        out["coaxial"] = json!(pairs);
    }
    if let Some(h) = hover {
        out["hover"] = h;
    }
    if !suggestion.is_null() {
        out["suggestion"] = suggestion;
    }
    out
}

fn doc_note() -> &'static str {
    crate::outline::note!(
        "`motors`: ArduPilot's numbering: motor N is output function servo_function. bearing_deg is from the nose, clockwise seen from above; x forward and y right are the positions used here: the ones given, or the direction the built-in row implies at radius 1. roll, pitch, yaw are the factors the mixer uses, normalised as the firmware does. test is the letter in the motor test.",
        "`other_types`: the class's other built-in types with the source's comment, given with real positions.",
        "`couplings`: what one attitude command adds on another axis, as a share of that axis's own command.",
        "`couplings` null: none on these positions.",
        "`hover`: shares is each motor's thrust, against the mean, that hovers with no moment; held is the command the controller holds when thrust is equal. No `hover` means equal thrust hovers with no moment.",
        "`suggestion`: the least-change set of factors that gives each axis alone on these positions, with the Lua that sets it; yaw_authority is its yaw torque against the factors in use at full command.",
        "The model is thrust along body z and a drag torque of the motor's spin; arm flex, motor tilt and the wake of a coaxial rotor are outside it.",
        "`code`: where the source shows each part, at the stable tag in frame.tag.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: Value) -> Value {
        frame_layout(&args, &HashMap::new())
    }

    fn motor(out: &Value, n: u64) -> Value {
        out["motors"].as_array().unwrap().iter().find(|m| m["motor"] == n).cloned().unwrap()
    }

    #[test]
    fn matrix_factors_place_each_motor_by_its_frame_type() {
        // Quad X motor 1 is front right, counter-clockwise; on BF_X_REV (type 18) motor 1 is rear right.
        let (name, x) = matrix_factors(1, 1).unwrap();
        assert_eq!(name, "QUAD X");
        assert!(x[0][0] < 0.0 && x[0][1] > 0.0 && x[0][2] > 0.0, "{x:?}");
        let (name, rev) = matrix_factors(1, 18).unwrap();
        assert_eq!(name, "QUAD X_REV");
        assert!(rev[0][0] < 0.0 && rev[0][1] < 0.0 && rev[0][2] > 0.0, "{rev:?}");
        assert!(rev[1][1] > 0.0 && rev[1][2] < 0.0, "{rev:?}");
        assert!(matrix_factors(6, 0).is_none(), "a helicopter is not a motor matrix");
    }

    #[test]
    fn a_co_rotating_octaquad_runs_its_top_layer_slower() {
        // 4.7 added types 20 and 21: one motor of each arm has all its factors at 0.9.
        for (ftype, slower) in [(20, [1, 2, 3, 4]), (21, [1, 3, 5, 7])] {
            let out = run(json!({ "frame_class": 4, "frame_type": ftype }));
            assert_eq!(out["ok"], true, "{out}");
            for n in 1..=8u64 {
                let m = motor(&out, n);
                let (share, factor) = if slower.contains(&n) { (0.9, 0.45) } else { (1.0, 0.5) };
                assert_eq!(m["throttle"], share, "type {ftype} motor {n}: {m}");
                assert_eq!(m["roll"].as_f64().unwrap().abs(), factor, "type {ftype} motor {n}: {m}");
            }
            assert!(out["couplings"].as_array().unwrap().is_empty(), "{out}");
        }
        assert!(motor(&run(json!({ "frame_class": 4, "frame_type": 1 })), 1).get("throttle").is_none());
    }

    #[test]
    fn hexa_x_motor_one_is_the_right_side_motor_and_the_frame_has_no_coupling() {
        let out = run(json!({ "frame_class": 2, "frame_type": 1 }));
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["frame"]["class_name"], "HEXA");
        let m1 = motor(&out, 1);
        assert_eq!(m1["side"], "right");
        assert_eq!(m1["spin"], "cw");
        assert_eq!(m1["servo_function"], 33);
        assert_eq!(m1["test"], "B");
        assert_eq!(motor(&out, 2)["side"], "left");
        assert_eq!(motor(&out, 2)["spin"], "ccw");
        assert_eq!(m1["roll"], -0.5);
        assert!(out["couplings"].as_array().unwrap().is_empty(), "{out}");
        assert!(out.get("suggestion").is_none());
    }

    #[test]
    fn short_side_arms_on_a_hexa_x_couple_yaw_into_roll_and_the_suggestion_removes_it() {
        let out = run(json!({ "frame_class": "hexa", "frame_type": "x", "arm_length": 0.35,
            "motors": [{ "number": 1, "arm": 0.2 }, { "number": 2, "arm": 0.2 }] }));
        assert_eq!(out["ok"], true, "{out}");
        let c = out["couplings"].as_array().unwrap();
        let yaw_roll = c.iter().find(|c| c["command"] == "yaw" && c["adds"] == "roll").expect("yaw adds roll");
        assert!(yaw_roll["share"].as_f64().unwrap().abs() > 0.05, "{yaw_roll}");
        assert!(!c.iter().any(|c| c["command"] == "yaw" && c["adds"] == "pitch"), "{c:?}");
        // The suggested factors put more yaw on the short-arm motors and nothing on roll.
        let f = out["suggestion"]["factors"].as_array().unwrap();
        let yaw = |n: u64| f.iter().find(|r| r["motor"] == n).unwrap()["yaw"].as_f64().unwrap().abs();
        assert!(yaw(1) > yaw(3), "{f:?}");
        assert!(out["suggestion"]["lua"].as_str().unwrap().starts_with("MotorsMatrix:add_motor_raw(0, "));
        let others = out["frame"]["other_types"].as_array().unwrap();
        assert!(others.iter().any(|o| o["name"] == "H" && o["comment"].as_str().unwrap().contains("closer to center")), "{others:?}");
        let m: Vec<Motor> = out["motors"].as_array().unwrap().iter().map(|r| Motor {
            n: r["motor"].as_u64().unwrap() as usize, x: r["x"].as_f64().unwrap(), y: r["y"].as_f64().unwrap(),
            spin: if r["spin"] == "cw" { -1.0 } else { 1.0 }, f: [0.0; 3], throttle: 1.0, order: 0,
        }).collect();
        let g = levers(&m);
        let ys: Vec<f64> = f.iter().map(|r| r["yaw"].as_f64().unwrap()).collect();
        assert!(effect(&g[0], &ys).abs() < 1e-2, "decoupled yaw adds no roll");
    }

    #[test]
    fn the_suggestion_on_a_symmetric_frame_is_ardupilots_own() {
        let out = run(json!({ "frame_class": 1, "frame_type": 1, "arm_length": 0.25 }));
        assert!(out.get("suggestion").is_none(), "no coupling, nothing to suggest");
        let out = run(json!({ "motors": [
            { "x": 1, "y": 1, "spin": "ccw" }, { "x": -1, "y": -1, "spin": "ccw" },
            { "x": 1, "y": -1, "spin": "cw" }, { "x": -1, "y": 1, "spin": "cw" }] }));
        assert_eq!(out["ok"], true, "{out}");
        let quad_x = run(json!({ "frame_class": 1, "frame_type": 1 }));
        for (s, q) in out["suggestion"]["factors"].as_array().unwrap().iter().zip(quad_x["motors"].as_array().unwrap()) {
            for k in ["roll", "pitch", "yaw"] {
                assert!((s[k].as_f64().unwrap() - q[k].as_f64().unwrap()).abs() < 1e-3, "{k}: {s} {q}");
            }
        }
    }

    #[test]
    fn a_rovers_frame_is_not_read_as_a_quad() {
        let params: HashMap<String, f64> = [("FRAME_CLASS", 1.0), ("FRAME_TYPE", 0.0), ("ATC_STR_RAT_P", 0.2)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let out = frame_layout(&json!({}), &params);
        assert!(out["ok"] == false && out["error"].as_str().unwrap().contains("rover"), "{out}");
        assert_eq!(frame_layout(&json!({ "frame_class": 1, "frame_type": 1 }), &params)["ok"], true);
    }

    #[test]
    fn the_linked_vehicle_frame_is_used_and_a_missing_type_says_so() {
        let mut params = HashMap::new();
        params.insert("FRAME_CLASS".to_string(), 2.0);
        params.insert("FRAME_TYPE".to_string(), 3.0);
        let out = frame_layout(&json!({}), &params);
        assert_eq!(out["frame"]["type_name"], "H");
        assert!(out["frame"]["from"].as_str().unwrap().contains("vehicle"));
        assert!(out["frame"]["comment"].as_str().unwrap().contains("closer to center"));
        let missing = run(json!({ "frame_class": 2, "frame_type": 19 }));
        assert_eq!(missing["ok"], false);
        assert!(missing["error"].as_str().unwrap().contains("Types:"));
        let heli = run(json!({ "frame_class": 6 }));
        assert_eq!(heli["ok"], false);
        assert!(heli["code"][0]["url"].as_str().unwrap().contains("Heli"));
    }

    #[test]
    fn a_cg_offset_shows_as_unequal_hover_thrust_and_y6_as_coaxial_pairs() {
        let out = run(json!({ "frame_class": 1, "frame_type": 1, "cg": [0.2, 0.0] }));
        let held = &out["hover"]["held"];
        assert!(held["pitch"].as_f64().is_some(), "{out}");
        let y6 = run(json!({ "frame_class": 5, "frame_type": 10 }));
        assert_eq!(y6["coaxial"].as_array().unwrap().len(), 3, "{y6}");
        assert!(run(json!({ "frame_class": 1, "frame_type": 16 }))["findings"][0].as_str().unwrap().contains("yaw factor 0"));
    }

    #[test]
    fn every_built_in_frame_reads_and_points_at_its_case() {
        let data = layouts();
        assert!(data["tag"].as_str().unwrap().starts_with("Copter-"));
        for (c, cls) in data["classes"].as_object().unwrap() {
            for t in cls["types"].as_object().unwrap().keys() {
                let out = run(json!({ "frame_class": c.parse::<u64>().unwrap(), "frame_type": t }));
                assert_eq!(out["ok"], true, "{c}/{t}: {out}");
                assert!(out["code"][0]["url"].as_str().unwrap().contains("#L"), "{c}/{t}");
                assert_eq!(servo_function(9), 82);
                assert_eq!(servo_function(13), 160);
            }
        }
    }
}
