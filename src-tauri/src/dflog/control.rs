// Loss of control of a multirotor, from its attitude records, and the part of the log that is only the result of it.

/// Attitude error that counts as control lost: ArduCopter's parachute check takes 30° off the target for 1 s as a loss
/// of control (PARACHUTE_CHECK_ANGLE_DEVIATION_DEG, PARACHUTE_CHECK_TRIGGER_SEC).
const ATT_LOST_DEG: f64 = 30.0;
const ATT_LOST_US: u64 = 1_000_000;
/// ArduCopter declares a crash after 2 s (CRASH_CHECK_TRIGGER_SEC) and a landing after 1 s (LAND_DETECTOR_TRIGGER_SEC).
/// A vehicle that holds its attitude for both, without either of them and above the ground, flies on.
const CRASH_CHECK_US: u64 = 2_000_000;
const RECOVERED_US: u64 = CRASH_CHECK_US + 1_000_000;
/// ACRO, FLIP and AUTOROTATE: ArduCopter does not run its crash check there. TURTLE flips the vehicle over on purpose.
const ATT_FREE_MODES: [u64; 4] = [1, 14, 26, 28];
/// Height over the takeoff point (CTUN.Alt) that is surely in the air. The land detector says "not landed" from the first
/// throttle on, on a bench too, and of a crashed vehicle that lies level with its motors on; a height drifts by less than
/// this in one flight.
const SURELY_ABOVE_M: f64 = 5.0;

/// What the first reading of a log collects for this, one entry per record in the order of the log.
#[derive(Clone, Copy)]
enum ControlRecord {
    Armed(bool),
    Landed(bool),
    Mode(u64),
    /// CTUN.Alt, m.
    Height(f64),
    /// Degrees between the desired and the actual direction of thrust.
    Error(f64),
    /// ERR 12: the crash check or the parachute check fired.
    Crash,
}

#[derive(Clone, Copy)]
struct ControlLoss {
    since: u64,
    held_s: f64,
    deg: f64,
    /// The vehicle came back to its desired attitude and flew on.
    recovered: bool,
}

#[derive(Default)]
struct Control {
    losses: Vec<ControlLoss>,
    /// From a loss of control to its end, and from the last one or a crash to the next arming. The records of that time
    /// show a vehicle that falls or lies on the ground: they are the result, and no check looks for a cause in them.
    aftermath: Vec<(u64, u64)>,
    armed_samples: usize,
    /// The log ends with the vehicle in the air, this far above the takeoff point.
    ends_above: Option<f64>,
}

impl Control {
    fn after_loss(&self, us: u64) -> bool {
        self.aftermath.iter().any(|(from, to)| (*from..*to).contains(&us))
    }

    /// The loss to report: one the vehicle did not come back from, or the largest.
    fn worst(&self) -> Option<ControlLoss> {
        self.losses.iter().copied().max_by(|a, b| (!a.recovered).cmp(&!b.recovered).then(a.deg.total_cmp(&b.deg)))
    }
}

/// The direction of thrust in the earth frame, for angles in degrees.
fn thrust_direction(roll: f64, pitch: f64, yaw: f64) -> [f64; 3] {
    let (r, p, y) = (roll.to_radians(), pitch.to_radians(), yaw.to_radians());
    [y.cos() * p.sin() * r.cos() + y.sin() * r.sin(), y.sin() * p.sin() * r.cos() - y.cos() * r.sin(), p.cos() * r.cos()]
}

/// The angle between the desired and the actual direction of thrust, as the crash check of ArduCopter measures it
/// (AC_AttitudeControl::thrust_vector_rotation_angles). Roll and pitch apart are not it: at 90° of pitch they change
/// places while the vehicle stays where it was.
fn thrust_error_deg(fmt: &Fmt, values: &[Value]) -> Option<f64> {
    let get = |name: &str| field_f64(fmt, values, name).filter(|v| v.is_finite());
    let (yaw, des_yaw) = get("Yaw").zip(get("DesYaw")).unwrap_or((0.0, 0.0));
    let actual = thrust_direction(get("Roll")?, get("Pitch")?, yaw);
    let desired = thrust_direction(get("DesRoll")?, get("DesPitch")?, des_yaw);
    let dot: f64 = actual.iter().zip(&desired).map(|(a, d)| a * d).sum();
    Some(dot.clamp(-1.0, 1.0).acos().to_degrees())
}

/// The losses of control in flight. `judged` is false for a vehicle whose desired attitude is a navigation demand and
/// not a target it must hold (a plane): its records are only counted.
fn control_of(records: &[(u64, ControlRecord)], judged: bool, mut armed: bool, mut landed: bool, in_air: impl Fn(bool, bool) -> bool) -> Control {
    let mut out = Control::default();
    let mut free = false;
    // The error is over the limit, or was until `calm_since`.
    let mut run: Option<ControlLoss> = None;
    let mut calm_since: Option<u64> = None;
    // The start of a loss the vehicle did not come back from.
    let mut down_since: Option<u64> = None;
    let (mut takeoff, mut above): (Option<f64>, f64) = (None, 0.0);
    for &(us, record) in records {
        let was_flying = in_air(armed, landed);
        match record {
            ControlRecord::Armed(on) => {
                if on && !armed {
                    out.aftermath.extend(down_since.take().map(|since| (since, us)));
                }
                armed = on;
            }
            ControlRecord::Landed(on) => landed = on,
            ControlRecord::Mode(mode) => free = ATT_FREE_MODES.contains(&mode),
            ControlRecord::Height(height) => {
                if !was_flying || takeoff.is_none() {
                    takeoff = Some(height);
                }
                above = height - takeoff.unwrap_or(height);
            }
            ControlRecord::Error(_) if armed => out.armed_samples += 1,
            _ => {}
        }
        if !judged && !matches!(record, ControlRecord::Crash) {
            continue;
        }
        let flying = in_air(armed, landed);
        match record {
            ControlRecord::Error(deg) if flying && down_since.is_none() => {
                if deg > ATT_LOST_DEG && !free {
                    let loss = run.get_or_insert(ControlLoss { since: us, held_s: 0.0, deg, recovered: false });
                    loss.held_s = us.saturating_sub(loss.since) as f64 / 1e6;
                    loss.deg = loss.deg.max(deg);
                    calm_since = None;
                } else if run.is_some() {
                    calm_since.get_or_insert(us);
                }
            }
            _ => {}
        }
        let held = run.filter(|loss| loss.held_s * 1e6 >= ATT_LOST_US as f64);
        if matches!(record, ControlRecord::Crash) {
            down_since.get_or_insert(held.map_or(us.saturating_sub(CRASH_CHECK_US), |loss| loss.since));
            out.losses.extend(held);
            (run, calm_since) = (None, None);
        } else if let Some(calm) = calm_since {
            match held {
                None => (run, calm_since) = (None, None),
                Some(loss) if us.saturating_sub(calm) >= RECOVERED_US && above > SURELY_ABOVE_M => {
                    out.losses.push(ControlLoss { recovered: true, ..loss });
                    out.aftermath.push((loss.since, calm));
                    (run, calm_since) = (None, None);
                }
                _ => {}
            }
        }
        if was_flying && !flying {
            if let Some(loss) = run.take().filter(|loss| loss.held_s * 1e6 >= ATT_LOST_US as f64) {
                out.losses.push(loss);
                down_since = Some(loss.since);
            }
            calm_since = None;
        }
    }
    if let Some(loss) = run.filter(|loss| loss.held_s * 1e6 >= ATT_LOST_US as f64) {
        out.losses.push(loss);
        down_since = Some(loss.since);
    }
    out.ends_above = Some(above).filter(|above| *above > SURELY_ABOVE_M && down_since.is_none() && in_air(armed, landed));
    out.aftermath.extend(down_since.map(|since| (since, u64::MAX)));
    out
}
