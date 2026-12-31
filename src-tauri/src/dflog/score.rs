// Flight score for the Logs tab: how well one flight held its attitude, how much noise reached the
// motors or the surfaces, how much the frame shook, and what the outputs had left. The scan measures
// (`FlightMeter`), and the list turns the measures into 0..100 (`flight_score`).
//
// One rule for every part and vehicle, with no limit fitted to a set of logs. A disturbance takes a share u of
// what the vehicle itself has in reserve against it: its angle limit, the rate its controller may ask for, the
// room its motors have. The score is the damping ratio of the second-order loop that overshoots by that share,
// 100 ζ with ζ = -ln u / sqrt(π² + ln² u). Control theory gives the zones: ζ = 0.7 (a share of 4.6 %, the 5 %
// settling band) is the usual optimum, ζ = 0.4 (25 %) the quarter-amplitude decay, the least a loop is tuned to.
// Vibration has no reserve in the parameters, but ArduPilot names its limits, and they are the same for all.
//
// Every measure is one that any ArduCopter or ArduPlane log holds, at any logging rate, so that two flights of a
// board stay comparable after its logging was changed. Gyro batches and step fits are not used here:
// they are in some logs only.

/// The seconds after a takeoff and before a landing that are not judged: the ground effect and the touch-down.
const AIR_TRIM_US: u64 = 2_000_000;
/// A plane's: the climb-out and the flare.
const PLANE_TRIM_US: u64 = 5_000_000;
/// Less than this in the air after the trim is a hop, not a flight to judge.
const SCORED_AIR_S: f64 = 8.0;
/// Signals are read at 10 Hz whatever the log's rate: the difference of two samples depends on their distance.
const STEP_US: u64 = 95_000;
const NOISE_GAP_US: u64 = 250_000;
/// ATT is read at up to 50 Hz: a plane's asked angle is followed through its time constant.
const ATT_STEP_US: u64 = 19_000;
/// FLIP, AUTOTUNE, THROW, SYSTEMID, TURTLE: the target or the output there is a test signal, not flying.
const TEST_MODES: [u64; 5] = [14, 15, 18, 25, 28];
const AUTOTUNE_MODE: u64 = 15;
/// ArduPlane: MANUAL, TRAINING, ACRO, AUTOTUNE, INITIALISING, the Q modes, THERMAL. No angle is asked for, or it is a test.
const PLANE_TEST_MODES: [u64; 13] = [0, 3, 4, 8, 16, 17, 18, 19, 20, 21, 22, 23, 24];
const PLANE_AUTOTUNE_MODE: u64 = 8;
/// With the mean of the motors above this share of their range the pilot asked for full throttle:
/// a motor at its ceiling then is that demand, not a missing margin.
const FULL_THROTTLE: f64 = 0.9;
const AT_LIMIT: f64 = 0.98;
/// AETR holds a surface's command as ±4500.
const SURFACE_FULL: f64 = 4500.0;

#[derive(Default)]
struct FlightMeter {
    modes: Vec<(u64, u64)>,
    /// ArduPlane's own takeoffs (true) and landings, as `air_spans` takes them.
    flying: Vec<(u64, bool)>,
    /// Asked and flown roll, asked and flown pitch, degrees.
    attitude: Vec<(u64, [f64; 4])>,
    /// ATIS, ArduPlane from 4.8: the error of roll and pitch against the shaped target, degrees.
    shaped: Vec<(u64, [f64; 2])>,
    /// RATE: asked and flown roll and pitch rate, deg/s. A plane logs it only while its lift motors hold it.
    rates: Vec<(u64, [f64; 4])>,
    /// PIDR and PIDP, a plane's rate loops: asked and flown, deg/s.
    turns: [Vec<(u64, f64, f64)>; 2],
    /// RATE.ROut, POut, YOut (-1..1) and AOut (0..1).
    output: Vec<(u64, [f64; 4])>,
    /// AETR: aileron, elevator and rudder, -1..1.
    surfaces: Vec<(u64, [f64; 3])>,
    /// Per IMU: the worst axis of VIBE and the running clip counter.
    vibe: BTreeMap<u64, Vec<(u64, f64, f64)>>,
    pwm: Vec<(u64, [f64; 14])>,
}

/// What a vehicle's attitude loop has on one axis, from its parameters.
struct Loop {
    /// The largest angle it may ask for, degrees.
    angle: f64,
    /// The seconds in which it is to take an angle error out.
    response_s: f64,
    /// The highest rate it may ask for, deg/s.
    rate: f64,
}

/// Roll and pitch.
fn loops(params: &BTreeMap<String, f64>, plane: bool) -> [Loop; 2] {
    let above = |name: &str| params.get(name).copied().filter(|v| *v > 0.0);
    let make = |angle: f64, response_s: f64, limit: Option<f64>| {
        let rate = angle / response_s;
        Loop { angle, response_s, rate: limit.map_or(rate, |limit| rate.min(limit)) }
    };
    if plane {
        let roll = above("ROLL_LIMIT_DEG").or_else(|| above("LIM_ROLL_CD").map(|v| v / 100.0)).unwrap_or(45.0);
        let up = above("PTCH_LIM_MAX_DEG").or_else(|| above("LIM_PITCH_MAX").map(|v| v / 100.0)).unwrap_or(20.0);
        let down = |name: &str| params.get(name).map(|v| -v).filter(|v| *v > 0.0);
        let down = down("PTCH_LIM_MIN_DEG").or_else(|| down("LIM_PITCH_MIN").map(|v| v / 100.0)).unwrap_or(25.0);
        let time = |name: &str| above(name).unwrap_or(0.5);
        return [
            make(roll, time("RLL2SRV_TCONST"), above("RLL2SRV_RMAX")),
            make(up.min(down), time("PTCH2SRV_TCONST"), above("PTCH2SRV_RMAX_UP")),
        ];
    }
    let angle = above("ATC_ANGLE_MAX").or_else(|| above("ANGLE_MAX").map(|v| v / 100.0)).unwrap_or(30.0);
    let time = |name: &str| 1.0 / above(name).unwrap_or(4.5);
    [make(angle, time("ATC_ANG_RLL_P"), above("ATC_RATE_R_MAX")), make(angle, time("ATC_ANG_PIT_P"), above("ATC_RATE_P_MAX"))]
}

/// ArduPlane: its roll loop's time constant. A log with no firmware line is told by it.
fn is_plane(params: &BTreeMap<String, f64>) -> bool {
    params.contains_key("RLL2SRV_TCONST")
}

fn found(part: &str, metric: &str, at: Value, value: f64, reserve: f64) -> Value {
    json!({ "part": part, "metric": metric, "at": at, "value": r3(value), "reserve": r3(reserve) })
}

const AXES: [&str; 3] = ["roll", "pitch", "yaw"];

impl FlightMeter {
    fn take(&mut self, fmt: &Fmt, values: &[Value], us: u64) {
        let num = |label: &str| field_f64(fmt, values, label).filter(|v| v.is_finite());
        let due = |last: Option<u64>, step: u64| last.is_none_or(|last| us >= last.saturating_add(step));
        match fmt.name.as_str() {
            "MODE" => {
                if let Some(mode) = field_u64(fmt, values, "ModeNum").or_else(|| field_u64(fmt, values, "Mode")) {
                    self.modes.push((us, mode));
                }
            }
            "STAT" => {
                if let (Some(flying), Some(armed)) = (num("isFlying"), num("Armed")) {
                    let up = flying > 0.0 && armed > 0.0;
                    if up != self.flying.last().is_some_and(|row| row.1) {
                        self.flying.push((us, up));
                    }
                }
            }
            "ATT" if due(self.attitude.last().map(|row| row.0), ATT_STEP_US) => {
                if let (Some(dr), Some(r), Some(dp), Some(p)) = (num("DesRoll"), num("Roll"), num("DesPitch"), num("Pitch")) {
                    self.attitude.push((us, [dr, r, dp, p]));
                }
            }
            "ATIS" if due(self.shaped.last().map(|row| row.0), STEP_US) => {
                if let (Some(r), Some(p)) = (num("rErr"), num("pErr")) {
                    self.shaped.push((us, [r, p]));
                }
            }
            "RATE" if due(self.output.last().map(|row| row.0), STEP_US) => {
                if let (Some(r), Some(p), Some(y)) = (num("ROut"), num("POut"), num("YOut")) {
                    self.output.push((us, [r, p, y, num("AOut").unwrap_or(0.0)]));
                }
                if let (Some(dr), Some(r), Some(dp), Some(p)) = (num("RDes"), num("R"), num("PDes"), num("P")) {
                    self.rates.push((us, [dr, r, dp, p]));
                }
            }
            "PIDR" | "PIDP" => {
                let rows = &mut self.turns[usize::from(fmt.name == "PIDP")];
                if due(rows.last().map(|row| row.0), STEP_US) {
                    if let (Some(asked), Some(flown)) = (num("Tar"), num("Act")) {
                        rows.push((us, asked, flown));
                    }
                }
            }
            "AETR" if due(self.surfaces.last().map(|row| row.0), STEP_US) => {
                if let (Some(a), Some(e), Some(r)) = (num("Ail"), num("Elev"), num("Rudd")) {
                    // A 'c' column is stored in hundredths, and the parser has divided it.
                    let hundredths = fmt.labels.iter().position(|l| l == "Ail").and_then(|i| fmt.format.chars().nth(i)) == Some('c');
                    let full = if hundredths { SURFACE_FULL / 100.0 } else { SURFACE_FULL };
                    self.surfaces.push((us, [a / full, e / full, r / full]));
                }
            }
            "VIBE" => {
                if let (Some(x), Some(y), Some(z)) = (num("VibeX"), num("VibeY"), num("VibeZ")) {
                    let imu = field_u64(fmt, values, "IMU").unwrap_or(0);
                    let clip = num("Clip").or_else(|| num("Clip0")).unwrap_or(0.0);
                    self.vibe.entry(imu).or_default().push((us, x.max(y).max(z), clip));
                }
            }
            "RCOU" => {
                let mut row = [0.0; 14];
                for (i, cell) in row.iter_mut().enumerate() {
                    *cell = num(&format!("C{}", i + 1)).unwrap_or(0.0);
                }
                self.pwm.push((us, row));
            }
            _ => {}
        }
    }

    fn mode_at(&self, us: u64) -> Option<u64> {
        let next = self.modes.partition_point(|(at, _)| *at <= us);
        next.checked_sub(1).map(|i| self.modes[i].1)
    }

    /// The lift motors of a QuadPlane hold it, or did a second ago or later: RATE is logged only then.
    fn lifted(&self, us: u64) -> bool {
        let next = self.output.partition_point(|(at, _)| *at + 1_000_000 < us);
        self.output.get(next).is_some_and(|(at, _)| *at <= us + 1_000_000)
    }

    /// The measures over the time in the air. `air` is the whole time in the air, untrimmed.
    fn measures(&self, air: &[(u64, u64)], params: &BTreeMap<String, f64>) -> Value {
        let plane = is_plane(params);
        let trim = if plane { PLANE_TRIM_US } else { AIR_TRIM_US };
        let seconds = |spans: &[(u64, u64)]| spans.iter().map(|(a, b)| b.saturating_sub(*a)).sum::<u64>() as f64 / 1_000_000.0;
        let spans: Vec<(u64, u64)> = air
            .iter()
            .map(|(a, b)| (a + trim, b.saturating_sub(trim)))
            .filter(|(a, b)| b > a)
            .collect();
        let mut out = json!({ "air_s": r1(seconds(air)) });
        if seconds(&spans) < SCORED_AIR_S {
            return out;
        }
        let (tests, autotune): (&[u64], u64) = if plane { (&PLANE_TEST_MODES, PLANE_AUTOTUNE_MODE) } else { (&TEST_MODES, AUTOTUNE_MODE) };
        let flying = |us: u64| spans.iter().any(|(a, b)| us >= *a && us <= *b);
        let judged = |us: u64| flying(us) && !self.mode_at(us).is_some_and(|mode| tests.contains(&mode)) && !(plane && self.lifted(us));
        out["autotune"] = json!(self.modes.iter().any(|(us, mode)| *mode == autotune && flying(*us)));

        let mut list = Vec::new();
        self.attitude_measures(&judged, params, plane, &mut list);
        if plane {
            self.surface_measures(&judged, &mut list);
        } else {
            self.noise_measure(&judged, &mut list);
            self.motor_measures(&flying, params, &mut list);
        }
        self.vibration_measures(&spans, &mut list);
        out["found"] = json!(list);
        out
    }

    /// The angle error and the turning nobody asked for, less what no loop could have stopped (`foreseeable`).
    fn attitude_measures(&self, judged: &dyn Fn(u64) -> bool, params: &BTreeMap<String, f64>, plane: bool, list: &mut Vec<Value>) {
        for (axis, hold) in loops(params, plane).iter().enumerate() {
            let shaped: Vec<(u64, f64)> = self.shaped.iter().filter(|(us, _)| judged(*us)).map(|(us, e)| (*us, e[axis])).collect();
            let angle = if plane && !shaped.is_empty() {
                shaped
            } else {
                let mut rows: Vec<(u64, f64, f64)> = self.attitude.iter().filter(|(us, _)| judged(*us)).map(|(us, v)| (*us, v[2 * axis], v[2 * axis + 1])).collect();
                if plane {
                    // The pitch loop aims above the asked angle by the trim.
                    let trim = params.get("PTCH_TRIM_DEG").copied().or_else(|| params.get("TRIM_PITCH_CD").map(|v| v / 100.0)).unwrap_or(0.0);
                    followed(&mut rows, hold, if axis == 1 { trim } else { 0.0 });
                }
                let mut kept: Vec<(u64, f64)> = Vec::new();
                for (us, asked, flown) in rows {
                    if kept.last().is_none_or(|last| us >= last.0 + STEP_US) {
                        kept.push((us, arc_error(asked, flown, true)));
                    }
                }
                kept
            };
            if let Some(value) = foreseeable(&angle, hold.response_s) {
                list.push(found("pid", "angle", json!(AXES[axis]), value, hold.angle));
            }
            let rates: Vec<(u64, f64, f64)> = if plane {
                self.turns[axis].iter().filter(|(us, ..)| judged(*us)).copied().collect()
            } else {
                self.rates.iter().filter(|(us, _)| judged(*us)).map(|(us, v)| (*us, v[2 * axis], v[2 * axis + 1])).collect()
            };
            if let Some(value) = foreseeable(&unasked(&rates, hold.response_s), hold.response_s) {
                list.push(found("pid", "rate", json!(AXES[axis]), value, hold.rate));
            }
        }
    }

    /// What jitters in one motor's command, against the room between the hover throttle and the nearer end of the range.
    fn noise_measure(&self, judged: &dyn Fn(u64) -> bool, list: &mut Vec<Value>) {
        let rows: Vec<(u64, [f64; 4])> = self.output.iter().filter(|(us, _)| judged(*us)).copied().collect();
        let Some(jitter) = jitter(&rows) else { return };
        let hover = percentile(&rows.iter().map(|row| row.1[3]).collect::<Vec<_>>(), 0.5);
        let hover = if (0.02..0.98).contains(&hover) { hover } else { 0.5 };
        // An axis moves a motor by half its command (the mixer's factors); the axes are independent, so their squares add.
        let total = 0.5 * jitter[..3].iter().map(|v| v * v).sum::<f64>().sqrt();
        let top = (0..3).max_by(|a, b| jitter[*a].total_cmp(&jitter[*b])).unwrap_or(0);
        list.push(found("filters", "noise", json!(AXES[top]), total * 100.0, hover.min(1.0 - hover) * 100.0));
    }

    /// Each surface: the noise in its command, how far off its centre it flies, the time it spends at its limit.
    fn surface_measures(&self, judged: &dyn Fn(u64) -> bool, list: &mut Vec<Value>) {
        let rows: Vec<(u64, [f64; 3])> = self.surfaces.iter().filter(|(us, _)| judged(*us)).copied().collect();
        let Some(jitter) = jitter(&rows) else { return };
        for (i, name) in ["aileron", "elevator", "rudder"].into_iter().enumerate() {
            let column: Vec<f64> = rows.iter().map(|row| row.1[i]).collect();
            // A plane without that surface.
            if column.iter().all(|v| *v == column[0]) {
                continue;
            }
            let trim = (column.iter().sum::<f64>() / column.len() as f64).abs().min(1.0);
            list.push(found("filters", "surface_noise", json!(name), jitter[i] * 100.0, (1.0 - trim).max(0.05) * 100.0));
            list.push(found("motors", "surface_trim", json!(name), trim * 100.0, 100.0));
            let held = column.iter().filter(|v| v.abs() >= AT_LIMIT).count() as f64 / column.len() as f64;
            list.push(found("motors", "surface_limit", json!(name), held * 100.0, 100.0));
        }
    }

    fn vibration_measures(&self, spans: &[(u64, u64)], list: &mut Vec<Value>) {
        let span_of = |us: u64| spans.iter().position(|(a, b)| us >= *a && us <= *b);
        let mut worst: Option<(u64, f64)> = None;
        let mut clips = 0.0f64;
        for (imu, rows) in &self.vibe {
            let flying: Vec<&(u64, f64, f64)> = rows.iter().filter(|(us, ..)| span_of(*us).is_some()).collect();
            if flying.len() < 10 {
                continue;
            }
            let level = percentile(&flying.iter().map(|row| row.1).collect::<Vec<_>>(), 0.95);
            if worst.is_none_or(|(_, kept)| level > kept) {
                worst = Some((*imu, level));
            }
            // The counter runs from the boot: only its rise inside a span counts. The worst IMU stands for the frame.
            let rise: f64 = flying.windows(2).filter(|pair| span_of(pair[0].0) == span_of(pair[1].0)).map(|pair| (pair[1].2 - pair[0].2).max(0.0)).sum();
            clips = clips.max(rise);
        }
        if let Some((imu, level)) = worst {
            list.push(found("vibration", "level", json!(imu + 1), level, VIBE_CRIT));
            list.push(found("vibration", "clips", json!(imu + 1), clips.round(), CLIP_WARN as f64));
        }
    }

    fn motor_measures(&self, flying: &dyn Fn(u64) -> bool, params: &BTreeMap<String, f64>, list: &mut Vec<Value>) {
        let get = |name: &str, default: f64| params.get(name).copied().unwrap_or(default);
        // Helicopter frames: the outputs are a swashplate and a rotor speed.
        if matches!(get("FRAME_CLASS", 1.0) as i64, 6 | 11 | 13) {
            return;
        }
        let channels: Vec<usize> = (1..=32usize).filter(|ch| motor_of(get(&format!("SERVO{ch}_FUNCTION"), 0.0)).is_some()).collect();
        if channels.len() < 3 || channels.iter().any(|ch| *ch > 14) {
            return;
        }
        // MOT_PWM_MIN and MAX at 0 are the throttle channel's range.
        let or = |name: &str, other: &str, default: f64| Some(get(name, 0.0)).filter(|v| *v > 0.0).unwrap_or_else(|| get(other, default));
        let low = or("MOT_PWM_MIN", "RC3_MIN", 1000.0);
        let high = or("MOT_PWM_MAX", "RC3_MAX", 2000.0);
        let range = (high - low) * get("MOT_SPIN_MAX", 0.95).clamp(0.5, 1.0);
        if range < 200.0 {
            return;
        }
        let share = |pwm: f64| ((pwm - low) / range).clamp(0.0, 1.0);
        let rows: Vec<Vec<f64>> = self.pwm.iter().filter(|(us, _)| flying(*us)).map(|(_, row)| channels.iter().map(|ch| share(row[ch - 1])).collect()).collect();
        if rows.len() < 16 {
            return;
        }
        let n = channels.len() as f64;
        let mean_of = |row: &[f64]| row.iter().sum::<f64>() / n;
        let means: Vec<f64> = (0..channels.len()).map(|i| rows.iter().map(|row| row[i]).sum::<f64>() / rows.len() as f64).collect();
        let hover = mean_of(&means);
        let apart = (means.iter().map(|m| (m - hover).powi(2)).sum::<f64>() / n).sqrt();
        let calm: Vec<&Vec<f64>> = rows.iter().filter(|row| mean_of(row) < FULL_THROTTLE).collect();
        let judged: Vec<&Vec<f64>> = if calm.len() * 2 >= rows.len() { calm } else { rows.iter().collect() };
        let held = judged.iter().filter(|row| row.iter().any(|v| *v >= AT_LIMIT)).count() as f64 / judged.len() as f64;
        list.push(found("motors", "imbalance", Value::Null, apart * 100.0, hover.min(1.0 - hover).max(0.02) * 100.0));
        list.push(found("motors", "limit", Value::Null, held * 100.0, 100.0));
    }
}

/// Puts the angle that an ideal ArduPlane loop would fly in the place of the asked one: the asked angle through the
/// time constant and the rate limit.
fn followed(rows: &mut [(u64, f64, f64)], hold: &Loop, trim: f64) {
    let mut before: Option<(u64, f64, f64)> = None;
    for row in rows.iter_mut() {
        let asked = row.1 + trim;
        let ideal = match before {
            Some((us, was_asked, was)) if row.0 > us && row.0 - us <= 1_000_000 => {
                let dt = (row.0 - us) as f64 / 1_000_000.0;
                let steps = (dt / 0.02).ceil().max(1.0);
                (0..steps as usize).fold(was, |angle, _| angle + ((was_asked - angle) / hold.response_s).clamp(-hold.rate, hold.rate) * dt / steps)
            }
            _ => asked,
        };
        before = Some((row.0, asked, ideal));
        row.1 = ideal;
    }
}

/// Columns of a least-squares fit; the unused ones stay zero.
type Terms = [f64; 8];

/// What the columns say of `y`: the least-squares fit at every row.
fn fitted(rows: &[Terms], y: &[f64]) -> Option<Vec<f64>> {
    let mut a = [[0.0; 8]; 8];
    let mut b = [0.0; 8];
    for (row, y) in rows.iter().zip(y) {
        for i in 0..8 {
            b[i] += row[i] * y;
            for j in 0..8 {
                a[i][j] += row[i] * row[j];
            }
        }
    }
    // A trace of ridge: an empty column, or a target that never moved, must not make the system singular.
    let ridge = 1e-9 * (1.0 + (0..8).map(|i| a[i][i]).sum::<f64>());
    for (i, row) in a.iter_mut().enumerate() {
        row[i] += ridge;
    }
    let k = solve_linear_system(a, b)?;
    Some(rows.iter().map(|row| row.iter().zip(&k).map(|(x, k)| x * k).sum()).collect())
}

/// The turning that the asked rate does not explain, now or over the response time: a frame that follows late or
/// a little less than asked is judged by its angle, not here.
fn unasked(rows: &[(u64, f64, f64)], response_s: f64) -> Vec<(u64, f64)> {
    let lags = (response_s * 1_000_000.0 / STEP_US as f64).round().clamp(1.0, 6.0) as usize;
    let whole = |i: &usize| rows[*i].0 - rows[i - lags].0 <= lags as u64 * 150_000;
    let (lags, kept): (usize, Vec<usize>) = match (lags..rows.len()).filter(whole).collect::<Vec<_>>() {
        kept if kept.len() >= 50 => (lags, kept),
        _ => (0, (0..rows.len()).collect()),
    };
    let terms: Vec<Terms> = kept.iter().map(|i| {
        let mut row = [0.0; 8];
        row[0] = 1.0;
        for j in 0..=lags {
            row[j + 1] = rows[i - j].1;
        }
        row
    }).collect();
    let flown: Vec<f64> = kept.iter().map(|i| rows[*i].2).collect();
    let Some(fit) = fitted(&terms, &flown) else { return Vec::new() };
    kept.iter().zip(flown.iter().zip(fit)).map(|(i, (y, fit))| (rows[*i].0, y - fit)).collect()
}

/// The RMS of the part of an error that the loop had the time to take out: what a linear prediction from the values
/// one response time old and older still gets right. A gust is new and not foreseeable; an offset, a slow
/// oscillation or a target that is not reached is. This is the minimum-variance measure of control performance
/// (Harris, 1989), kept in the error's own unit. None for a log with too few samples in a row.
fn foreseeable(rows: &[(u64, f64)], response_s: f64) -> Option<f64> {
    if rows.len() < 16 {
        return None;
    }
    let steps: Vec<f64> = rows.windows(2).map(|pair| (pair[1].0 - pair[0].0) as f64).collect();
    let step = percentile(&steps, 0.5).max(1.0);
    let delay = (response_s * 1_000_000.0 / step).round().max(1.0) as usize;
    // Ten rows for a coefficient; a log too sparse for six of them gives one.
    for (order, least) in [(6, 60), (1, 16)] {
        let back = delay + order;
        let kept: Vec<usize> = (back..rows.len()).filter(|i| ((rows[*i].0 - rows[i - back].0) as f64) < back as f64 * step * 1.6).collect();
        if kept.len() < least {
            continue;
        }
        let terms: Vec<Terms> = kept.iter().map(|i| {
            let mut row = [0.0; 8];
            row[0] = 1.0;
            for j in 0..order {
                row[j + 1] = rows[i - delay - j].1;
            }
            row
        }).collect();
        let fit = fitted(&terms, &kept.iter().map(|i| rows[*i].1).collect::<Vec<_>>())?;
        return Some(spread(&fit));
    }
    None
}

/// The RMS of a signal, its top 5 % held at the 95th percentile: a touch-down or a flip is a few large samples
/// and does not carry it.
fn spread(values: &[f64]) -> f64 {
    let sizes: Vec<f64> = values.iter().map(|v| v.abs()).collect();
    if sizes.is_empty() {
        return 0.0;
    }
    let top = percentile(&sizes, 0.95);
    (sizes.iter().map(|v| v.min(top).powi(2)).sum::<f64>() / sizes.len() as f64).sqrt()
}

/// The noise in each column: the spread of the difference between two samples, from its median. A stick move or a gust
/// is a few large differences, and the noise is in all of them.
fn jitter<const N: usize>(rows: &[(u64, [f64; N])]) -> Option<[f64; N]> {
    let steps: Vec<[f64; N]> = rows
        .windows(2)
        .filter(|pair| pair[1].0 - pair[0].0 <= NOISE_GAP_US)
        .map(|pair| std::array::from_fn(|i| (pair[1].1[i] - pair[0].1[i]).abs()))
        .collect();
    (steps.len() >= 50).then(|| std::array::from_fn(|i| percentile(&steps.iter().map(|s| s[i]).collect::<Vec<_>>(), 0.5) * 1.4826 / std::f64::consts::SQRT_2))
}

/// The time in the air: between the land detector's takeoff and landing, inside armed time.
fn air_spans(takeoffs: &[(u64, bool)], armed: &[(u64, u64)], first_us: Option<u64>, last_us: Option<u64>) -> Vec<(u64, u64)> {
    let mut up: Vec<(u64, u64)> = Vec::new();
    // A log whose first event is a landing began in the air.
    let mut since = takeoffs.first().filter(|(_, takeoff)| !takeoff).and(first_us);
    for (us, takeoff) in takeoffs {
        match (*takeoff, since) {
            (true, None) => since = Some(*us),
            (false, Some(start)) => {
                up.push((start, *us));
                since = None;
            }
            _ => {}
        }
    }
    if let (Some(start), Some(end)) = (since, last_us) {
        up.push((start, end));
    }
    let mut out = Vec::new();
    for (a, b) in &up {
        for (c, d) in armed {
            let (start, end) = (*a.max(c), *b.min(d));
            if end > start {
                out.push((start, end));
            }
        }
    }
    out
}

/// The damping ratios at the edges of the zones, as a score.
const ZONE_GOOD: f64 = 70.0;
const ZONE_BAD: f64 = 40.0;
/// A flight that ended in a crash is in the bad zone whatever the rest measured.
const CRASH_CAP: f64 = 30.0;

/// The damping ratio of the second-order loop that overshoots a step by this share of it.
fn damping(share: f64) -> f64 {
    if share >= 1.0 {
        return 0.0;
    }
    let l = -share.max(1e-9).ln();
    l / (std::f64::consts::PI.powi(2) + l * l).sqrt()
}

/// The other way round: the share that a loop with this damping ratio overshoots by.
fn overshoot(damping: f64) -> f64 {
    let z = damping.clamp(0.0, 0.999_999);
    (-std::f64::consts::PI * z / (1.0 - z * z).sqrt()).exp()
}

/// One measure: the share of the reserve it takes, and the value at the edge of the good zone.
fn judge(metric: &str, value: f64, reserve: f64) -> (f64, f64) {
    let good = overshoot(ZONE_GOOD / 100.0);
    match metric {
        // ArduPilot's critical limit is the edge of the bad zone, and nothing at all is 100. Its warning, half of the
        // critical limit, then lies on the edge of the good zone.
        "level" | "clips" => (overshoot(1.0 - (1.0 - ZONE_BAD / 100.0) * value / reserve), reserve * (1.0 - ZONE_GOOD / 100.0) / (1.0 - ZONE_BAD / 100.0)),
        // Percent of the time at the limit: the RMS of a signal that is there or not is the root of that share.
        "limit" | "surface_limit" => ((value / reserve).sqrt(), reserve * good * good),
        _ => (value / reserve, reserve * good),
    }
}

/// The score of one flight from its scan: its parts and the whole. Null for a log with nothing to judge.
/// Of several measures of one part, the one that takes the largest share stands for it. The whole is the same rule on
/// the RMS of the parts' shares: the large ones carry it, so one bad part is not averaged away.
fn flight_score(scan: &Value) -> Value {
    let mut parts: Vec<(f64, Value)> = Vec::new();
    for id in ["pid", "filters", "vibration", "motors"] {
        let worst = scan["measures"]["found"].as_array().into_iter().flatten().filter(|m| m["part"] == json!(id)).filter_map(|m| {
            let (metric, value) = (m["metric"].as_str()?, m["value"].as_f64()?);
            let (share, good) = judge(metric, value, m["reserve"].as_f64().filter(|r| *r > 0.0)?);
            let share = share.min(1.0);
            Some((share, json!({ "id": id, "score": (damping(share) * 100.0).round(), "metric": metric, "value": value, "good": r3(good), "at": m["at"] })))
        }).max_by(|a, b| a.0.total_cmp(&b.0));
        parts.extend(worst);
    }
    if parts.len() < 2 {
        return Value::Null;
    }
    let whole = damping((parts.iter().map(|(share, _)| share * share).sum::<f64>() / parts.len() as f64).sqrt()) * 100.0;
    let crashed = scan["flags"].as_array().is_some_and(|flags| flags.iter().any(|f| f["kind"] == json!("crash")));
    let whole = if crashed { whole.min(CRASH_CAP) } else { whole };
    json!({ "score": whole.round(), "good": ZONE_GOOD, "bad": ZONE_BAD, "parts": parts.into_iter().map(|(_, part)| part).collect::<Vec<_>>(), "crashed": crashed })
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod score_tests {
    use super::*;

    const S: u64 = 1_000_000;
    const AIR: [(u64, u64); 1] = [(5 * S, 65 * S)];

    /// 60 s in the air, 10 Hz: an attitude error and an output noise of the given size, outputs near 1400 us.
    fn meter(error_deg: f64, noise: f64, vibe: f64) -> FlightMeter {
        let mut m = FlightMeter::default();
        m.modes.push((0, 2));
        for i in 0..700u64 {
            let us = i * 100_000;
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            m.attitude.push((us, [0.0, error_deg * sign, 0.0, 0.1]));
            m.output.push((us, [noise * sign, 0.0, 0.0, 0.4]));
            m.vibe.entry(0).or_default().push((us, vibe, 0.0));
            let mut row = [0.0; 14];
            row[..4].copy_from_slice(&[1400.0, 1410.0, 1390.0, 1400.0]);
            m.pwm.push((us, row));
        }
        m
    }

    fn quad() -> BTreeMap<String, f64> {
        let mut p: BTreeMap<String, f64> = (1..=4).map(|i| (format!("SERVO{i}_FUNCTION"), 32.0 + i as f64)).collect();
        for (name, value) in [("MOT_PWM_MIN", 1000.0), ("MOT_PWM_MAX", 2000.0), ("FRAME_CLASS", 1.0), ("ATC_ANGLE_MAX", 30.0)] {
            p.insert(name.into(), value);
        }
        p
    }

    fn plane() -> BTreeMap<String, f64> {
        [("RLL2SRV_TCONST", 0.5), ("PTCH2SRV_TCONST", 0.5), ("ROLL_LIMIT_DEG", 45.0), ("PTCH_LIM_MAX_DEG", 20.0), ("PTCH_LIM_MIN_DEG", -25.0)]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }

    /// A plane that flies a roll of ±20°, a turn each 3 s, through a loop with this time constant. Its own is 0.5 s.
    fn plane_meter(response_s: f64) -> FlightMeter {
        let mut m = FlightMeter::default();
        m.modes.push((0, 5));
        let mut roll = 0.0;
        for i in 0..1400u64 {
            let us = i * 50_000;
            let asked = if (i / 60) % 2 == 0 { 20.0 } else { -20.0 };
            m.attitude.push((us, [asked, roll, 0.0, 0.0]));
            roll += (asked - roll) / response_s * 0.05;
            if i % 2 == 0 {
                m.surfaces.push((us, [asked / 45.0, 0.001 * (i % 4) as f64, 0.0]));
            }
        }
        m
    }

    fn measured(v: &Value, metric: &str, at: &str) -> Value {
        v["found"].as_array().unwrap().iter().find(|m| m["metric"] == json!(metric) && (at.is_empty() || m["at"] == json!(at))).cloned().unwrap_or(Value::Null)
    }

    fn value(v: &Value, metric: &str, at: &str) -> f64 {
        measured(v, metric, at)["value"].as_f64().unwrap_or_else(|| panic!("no {metric} {at} in {v}"))
    }

    fn scored(m: &FlightMeter, flags: Value) -> Value {
        flight_score(&json!({ "measures": m.measures(&AIR, &quad()), "flags": flags }))
    }

    fn part(score: &Value, id: &str) -> Value {
        score["parts"].as_array().unwrap().iter().find(|p| p["id"] == json!(id)).cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn the_edges_of_the_zones_are_damping_ratios() {
        // Textbook overshoots of a second-order step response.
        for (z, over) in [(0.7, 0.046), (0.4, 0.254)] {
            assert!((overshoot(z) - over).abs() < 0.001, "{z}: {}", overshoot(z));
            assert!((damping(overshoot(z)) - z).abs() < 1e-9);
        }
        assert!(damping(0.0) > 0.98 && damping(1.0) == 0.0 && damping(5.0) == 0.0);
        // The value shown as the edge of the good zone is worth its score, whatever the measure and the reserve.
        for (metric, reserve) in [("angle", 30.0), ("noise", 22.0), ("imbalance", 40.0), ("limit", 100.0), ("level", VIBE_CRIT), ("clips", CLIP_WARN as f64)] {
            let (_, good) = judge(metric, 0.0, reserve);
            assert!((damping(judge(metric, good, reserve).0) * 100.0 - ZONE_GOOD).abs() < 1e-6, "{metric} {good}");
        }
        assert!((judge("level", 0.0, VIBE_CRIT).1 - VIBE_WARN).abs() < 1e-9, "ArduPilot's warning is the edge of the good zone");
        assert!((damping(judge("level", VIBE_CRIT, VIBE_CRIT).0) * 100.0 - ZONE_BAD).abs() < 1e-6);
    }

    #[test]
    fn a_clean_flight_is_in_the_good_zone_and_one_bad_part_takes_it_out() {
        let good = scored(&meter(0.3, 0.003, 12.0), json!([]));
        assert!(good["score"].as_f64().unwrap() >= ZONE_GOOD, "{good}");
        assert_eq!(good["parts"].as_array().unwrap().len(), 4, "{good}");
        let noisy = scored(&meter(0.3, 0.3, 12.0), json!([]));
        assert!(part(&noisy, "filters")["score"].as_f64().unwrap() < ZONE_BAD, "{noisy}");
        assert!(noisy["score"].as_f64().unwrap() < 55.0, "{noisy}");
        assert_eq!(part(&noisy, "pid")["score"], part(&good, "pid")["score"], "{noisy}");
    }

    #[test]
    fn the_same_error_costs_more_with_less_in_reserve() {
        let m = meter(1.5, 0.003, 12.0);
        let pid = |angle: f64| {
            let mut p = quad();
            p.insert("ATC_ANGLE_MAX".into(), angle);
            part(&flight_score(&json!({ "measures": m.measures(&AIR, &p), "flags": [] })), "pid")
        };
        let (narrow, wide) = (pid(20.0), pid(60.0));
        assert_eq!(narrow["value"], wide["value"]);
        assert!(narrow["score"].as_f64() < wide["score"].as_f64(), "{narrow} {wide}");
        assert!((wide["good"].as_f64().unwrap() - 3.0 * narrow["good"].as_f64().unwrap()).abs() < 0.01, "{narrow} {wide}");
    }

    #[test]
    fn a_gust_is_not_the_loops_fault_and_an_offset_is() {
        // Repeatable noise with no memory: each value is new.
        let mut seed = 7u64;
        let mut noise = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0
        };
        let gusts: Vec<(u64, f64)> = (0..600).map(|i| (i * 100_000, 5.0 * noise())).collect();
        assert!(foreseeable(&gusts, 0.22).unwrap() < 0.8, "{:?}", foreseeable(&gusts, 0.22));
        let offset: Vec<(u64, f64)> = gusts.iter().map(|(us, v)| (*us, 3.0 + v * 0.1)).collect();
        assert!((foreseeable(&offset, 0.22).unwrap() - 3.0).abs() < 0.2);
        let slow: Vec<(u64, f64)> = (0..600).map(|i| (i * 100_000, 4.0 * (i as f64 * 0.3).sin())).collect();
        assert!((foreseeable(&slow, 0.22).unwrap() - 4.0 / 2f64.sqrt()).abs() < 0.2);
        // 1 Hz with a dropout: still a measure. Too few rows: none.
        let sparse: Vec<(u64, f64)> = (0..40).filter(|i| *i != 20).map(|i| (i * S, 3.0)).collect();
        assert!((foreseeable(&sparse, 0.22).unwrap() - 3.0).abs() < 0.01);
        assert!(foreseeable(&sparse[..10], 0.22).is_none());
    }

    #[test]
    fn a_late_answer_to_the_stick_is_not_unasked_turning() {
        let asked = |i: u64| 40.0 * (i as f64 * 0.4).sin();
        let rows: Vec<(u64, f64, f64)> = (0..600u64).map(|i| (i * 100_000, asked(i), 0.9 * asked(i.saturating_sub(1)))).collect();
        assert!(spread(&unasked(&rows, 0.22).iter().map(|r| r.1).collect::<Vec<_>>()) < 0.5);
        let shaking: Vec<(u64, f64, f64)> = rows.iter().enumerate().map(|(i, (us, a, f))| (*us, *a, f + if i % 2 == 0 { 20.0 } else { -20.0 })).collect();
        assert!(foreseeable(&unasked(&shaking, 0.22), 0.22).unwrap() > 15.0);
    }

    #[test]
    fn a_crash_is_never_a_good_flight() {
        let score = scored(&meter(0.3, 0.003, 12.0), json!([{ "kind": "crash", "count": 1 }]));
        assert_eq!(score["score"], json!(CRASH_CAP), "{score}");
    }

    #[test]
    fn autotune_twitches_are_not_a_tracking_error() {
        let mut m = meter(0.3, 0.003, 12.0);
        m.modes.push((30 * S, AUTOTUNE_MODE));
        m.modes.push((50 * S, 2));
        for (us, e) in m.attitude.iter_mut() {
            if (30 * S..50 * S).contains(us) { e[3] = 20.0; }
        }
        let v = m.measures(&AIR, &quad());
        assert_eq!(v["autotune"], json!(true), "{v}");
        assert!((value(&v, "angle", "pitch") - 0.1).abs() < 0.01, "{v}");
    }

    #[test]
    fn a_few_stick_moves_are_not_noise() {
        let mut m = meter(0.3, 0.003, 12.0);
        for (i, (_, out)) in m.output.iter_mut().enumerate() {
            if i % 25 < 4 { out[0] += 0.4; }
        }
        let v = m.measures(&AIR, &quad());
        assert!(value(&v, "noise", "roll") < 1.0, "{v}");
    }

    #[test]
    fn a_motor_at_its_ceiling_counts_unless_all_were_asked_for_full_throttle() {
        let mut one = meter(0.3, 0.003, 12.0);
        for (us, row) in one.pwm.iter_mut() { if *us > 55 * S { row[0] = 1950.0; } }
        let v = one.measures(&AIR, &quad());
        assert!(value(&v, "limit", "") > 10.0, "{v}");
        let mut all = meter(0.3, 0.003, 12.0);
        for (us, row) in all.pwm.iter_mut() { if *us > 55 * S { row[..4].fill(1950.0); } }
        let v = all.measures(&AIR, &quad());
        assert_eq!(value(&v, "limit", ""), 0.0, "{v}");
        let mut heli = quad();
        heli.insert("FRAME_CLASS".into(), 6.0);
        assert!(measured(&one.measures(&AIR, &heli), "limit", "").is_null());
    }

    #[test]
    fn a_plane_is_judged_against_its_own_time_constant() {
        // The asked angle jumps, and an ideal loop needs its time constant: that lag is not an error.
        let good = plane_meter(0.5).measures(&AIR, &plane());
        assert!(value(&good, "angle", "roll") < 0.5, "{good}");
        assert!(flight_score(&json!({ "measures": good, "flags": [] }))["score"].as_f64().unwrap() >= ZONE_GOOD, "{good}");
        let slow = plane_meter(1.5).measures(&AIR, &plane());
        assert!(value(&slow, "angle", "roll") > 4.0, "{slow}");
        assert!(part(&flight_score(&json!({ "measures": slow, "flags": [] })), "pid")["score"].as_f64().unwrap() < ZONE_GOOD, "{slow}");
    }

    #[test]
    fn a_plane_is_not_judged_in_manual_nor_on_its_lift_motors() {
        let mut manual = plane_meter(1.5);
        manual.modes[0].1 = 0;
        assert_eq!(manual.measures(&AIR, &plane())["found"], json!([]));
        let mut lifted = plane_meter(1.5);
        for i in 0..700u64 { lifted.output.push((i * 100_000, [0.0; 4])); }
        assert_eq!(lifted.measures(&AIR, &plane())["found"], json!([]));
    }

    #[test]
    fn a_surface_off_its_centre_costs_and_one_that_never_moves_does_not() {
        let mut m = plane_meter(0.5);
        for (_, row) in m.surfaces.iter_mut() { row[1] -= 0.3; }
        let v = m.measures(&AIR, &plane());
        assert!((value(&v, "surface_trim", "elevator") - 30.0).abs() < 0.5, "{v}");
        assert!(measured(&v, "surface_trim", "rudder").is_null(), "{v}");
        let score = flight_score(&json!({ "measures": v, "flags": [] }));
        assert_eq!(part(&score, "motors")["at"], json!("elevator"), "{score}");
        assert!(part(&score, "motors")["score"].as_f64().unwrap() < ZONE_BAD, "{score}");
    }

    #[test]
    fn a_hop_and_a_log_with_one_measure_have_no_score() {
        let m = meter(0.3, 0.003, 12.0);
        let hop = m.measures(&[(5 * S, 14 * S)], &quad());
        assert_eq!(hop, json!({ "air_s": 9.0 }));
        assert!(flight_score(&json!({ "measures": hop, "flags": [] })).is_null());
        assert!(flight_score(&json!({ "measures": { "air_s": 60.0, "found": [found("vibration", "level", json!(1), 12.0, VIBE_CRIT)] }, "flags": [] })).is_null());
        assert!(flight_score(&json!({ "measures": null, "flags": [] })).is_null());
    }

    #[test]
    fn time_in_the_air_follows_the_land_detector_inside_armed_time() {
        let air = |takeoffs: &[(u64, bool)], armed: &[(u64, u64)]| air_spans(takeoffs, armed, Some(1), Some(100));
        assert_eq!(air(&[(10, true), (40, false), (60, true)], &[(5, 45), (55, 80)]), vec![(10, 40), (60, 80)]);
        // The log began in the air.
        assert_eq!(air(&[(20, false)], &[(1, 25)]), vec![(1, 20)]);
        assert!(air(&[], &[(5, 45)]).is_empty());
    }

    #[test]
    fn sitl_flights_are_scored() {
        let read = |name: &str| std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dflog/testdata/sitl").join(format!("{name}.bin"))).unwrap();
        let score = |name: &str| { let (scan, _) = scan_bytes(&read(name)); (flight_score(&scan), scan) };
        let (healthy, scan) = score("healthy");
        assert!(healthy["score"].as_f64().unwrap() >= ZONE_GOOD, "{healthy} {}", scan["measures"]);
        let (shaken, scan) = score("vibration");
        assert!(part(&shaken, "vibration")["score"].as_f64().unwrap() < ZONE_GOOD, "{shaken} {}", scan["measures"]);
        let (crash, scan) = score("crash");
        assert!(crash.is_null() || crash["score"].as_f64().unwrap() <= CRASH_CAP, "{crash} {}", scan["measures"]);
        let (plane, scan) = score("plane_flight");
        assert_eq!(plane["parts"].as_array().map(Vec::len), Some(4), "{plane} {}", scan["measures"]);
        assert!(part(&plane, "pid")["score"].as_f64().unwrap() > ZONE_BAD, "{plane} {}", scan["measures"]);
        assert!(plane["score"].as_f64().unwrap() > 60.0, "{plane}");
    }

    /// Prints the score of every log in a folder: SCORE_DIR=... , `score_dump --ignored --nocapture`.
    #[test]
    #[ignore]
    fn score_dump() {
        let dir = std::env::var("SCORE_DIR").expect("SCORE_DIR");
        for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "bin")) {
            let score = flight_score(&scan_bytes(&std::fs::read(&path).unwrap()).0);
            let parts: Vec<String> = score["parts"].as_array().into_iter().flatten().map(|p| format!("{} {} ({} {} {})", p["id"], p["score"], p["metric"], p["value"], p["at"])).collect();
            println!("{:<14} {:>5}  {}", path.file_stem().unwrap().to_string_lossy(), score["score"].to_string(), parts.join("  ").replace('"', ""));
        }
    }

    #[test]
    fn copies_of_one_log_are_one_flight() {
        let row = |head: &str, bytes: u64, flights: u64| json!({ "head_hash": head, "bytes": bytes, "scan": { "flights": flights } });
        let rows = vec![row("a", 10, 1), row("b", 5, 0), row("c", 7, 1), row("a", 30, 1), row("a", 30, 1), row("d", 9, 2)];
        assert_eq!(flown_logs(&rows, &[0, 1, 2, 3, 4, 5]), vec![(3, 0), (2, 2), (5, 5)]);
    }

    #[test]
    fn the_flight_before_is_left_out_while_a_log_between_is_unread() {
        let row = |id: &str, utc: &str, scan: Value, since: Value| json!({ "id": id, "vehicle": "B1", "scan": scan, "flight_utc": null, "flight_stamp": utc, "flight_changes": { "since": since } });
        let read = |utc: &str| json!({ "flights": 1, "armed_s": 60, "start_utc": utc });
        let mut local = json!({ "logs": [
            row("B1/c", "20260503100000", read("2026-05-03T10:00:00Z"), json!("B1/a")),
            row("B1/a", "20260501100000", read(""), Value::Null),
        ] });
        let listed = json!({ "logs": [{ "id": "B1/c", "flight_utc": null }, { "id": "B1/a", "flight_utc": null }] });
        let out = add_flight_facts(listed.clone(), &local);
        assert_eq!(out["logs"][0]["flight_before"], json!("B1/a"), "{out}");
        assert_eq!(out["logs"][0]["flight_utc"], json!("2026-05-03T10:00:00Z"), "{out}");
        assert_eq!((&out["logs"][1]["flight_before"], &out["logs"][1]["flight_utc"]), (&Value::Null, &Value::Null), "{out}");
        // The app has a log of the day between the two and has not read it: it may be the flight before.
        local["logs"].as_array_mut().unwrap().push(row("B1/b", "20260502100000", Value::Null, Value::Null));
        assert!(add_flight_facts(listed.clone(), &local)["logs"][0]["flight_before"].is_null());
        // One of another day changes nothing.
        local["logs"][2]["flight_stamp"] = json!("20260504100000");
        assert_eq!(add_flight_facts(listed, &local)["logs"][0]["flight_before"], json!("B1/a"));
    }

    #[test]
    fn logs_from_the_card_and_from_the_link_are_in_one_order_of_flight() {
        // A file from the SD card has the GPS time, a downloaded one also a time in its name; without either there is
        // only the time it was stored.
        let card = json!({ "flight_utc": "2026-05-02T10:00:00Z", "saved_at": "2026-05-09T08:00:00Z" });
        let link = json!({ "flight_stamp": "20260501120000", "saved_at": "2026-05-09T09:00:00Z" });
        let scanned = json!({ "scan": { "start_utc": "2026-05-03T10:00:00Z" }, "flight_stamp": "19800106000000", "saved_at": "2026-05-09T07:00:00Z" });
        let bare = json!({ "flight_stamp": "", "saved_at": "2026-05-04T07:00:00Z" });
        let mut rows = vec![bare, scanned, card, link];
        rows.sort_by_key(flown_at);
        let order: Vec<&str> = rows.iter().map(|row| row["saved_at"].as_str().unwrap()).collect();
        assert_eq!(order, vec!["2026-05-09T09:00:00Z", "2026-05-09T08:00:00Z", "2026-05-09T07:00:00Z", "2026-05-04T07:00:00Z"]);
    }
}
