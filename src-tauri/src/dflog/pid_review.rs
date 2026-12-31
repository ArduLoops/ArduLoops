// PIDReview: the measured closed-loop response of a rate loop.
// One transfer estimate, actual over target, gives the step response, the Bode plot, and the margins.

/// Axis name, RATE desired and actual columns, the ATC_RAT_ stem, the PID message, the ATT desired
/// angle, the quadplane VTOL PID message, and the fixed-wing gain prefix.
const PID_AXES: [(&str, &str, &str, &str, &str, &str, &str, &str); 3] = [
    ("roll", "RDes", "R", "RLL", "PIDR", "DesRoll", "PIQR", "RLL_RATE_"),
    ("pitch", "PDes", "P", "PIT", "PIDP", "DesPitch", "PIQP", "PTCH_RATE_"),
    ("yaw", "YDes", "Y", "YAW", "PIDY", "DesYaw", "PIQY", "YAW_RATE_"),
];
/// Rover's two loops. They take the places of yaw and pitch in the scan: the turn rate is the yaw rate, and the
/// speed is what a stick forward asks for.
const ROVER_LOOPS: [(&str, usize); 2] = [("steering", 2), ("speed", 1)];
/// The rate gains of every vehicle this reads: copter, quadplane VTOL, fixed wing, and rover.
const PID_GAIN_PREFIXES: [&str; 10] = [
    "ATC_RAT_", "Q_A_RAT_", "RLL_RATE_", "PTCH_RATE_", "YAW_RATE_", "ATC_STR_RAT_", "ATC_SPEED_", "RLL2SRV_", "PTCH2SRV_", "YAW2SRV_",
];
/// Where ArduPlane up to 4.0 keeps the gains of the same loops, by axis: the roll, pitch and yaw controllers themselves.
const WING_GAINS_OLD: [&str; 3] = ["RLL2SRV_", "PTCH2SRV_", "YAW2SRV_"];

/// Length of the step response that is estimated and drawn for a multicopter rate loop.
const PID_STEP_S: f64 = 0.5;
/// The same for a fixed-wing rate loop, which is slower.
const PID_STEP_WING_S: f64 = 1.0;
/// The same for a rover's speed, which its motors change in seconds.
const PID_STEP_SPEED_S: f64 = 4.0;
/// Below this sample rate a step response has too few points to draw.
const PID_STEP_MIN_HZ: f64 = 50.0;
/// The same for a rover: its main loop runs at 50 Hz, so its log is just under that at best.
const PID_STEP_MIN_ROVER_HZ: f64 = 40.0;
const PID_STEP_MIN_SPEED_HZ: f64 = 8.0;
/// The Bode plot stops here or at 0.45 of the sample rate.
const PID_BODE_MAX_HZ: f64 = 150.0;
/// Relative standard error up to which a point of the estimate is a measurement.
const PID_ERR_OK: f64 = 0.25;
/// The tighter limit for the points a margin is read from.
const PID_ERR_TIGHT: f64 = 0.15;

struct PidScan {
    parms: BTreeMap<String, f64>,
    /// RATE per axis: (us, desired, actual) in deg/s.
    rate: [Vec<(u64, f64, f64)>; 3],
    /// PIDR, PIDP, PIDY: (us, Tar, Act). In a rover log PIDS in deg/s and PIDA in m/s, at `ROVER_LOOPS`.
    pid: [Vec<(u64, f64, f64)>; 3],
    /// A rover wrote the log: it has no roll, pitch and yaw loops, and its PIDR and PIDP are a sail and a balance bot.
    rover: bool,
    /// Seconds of a rover's records that were left out because the loop did not run, per place in `pid`.
    idle_s: [f64; 3],
    /// What a rover's loop put out, -1 to 1: (us, the sum of its terms), for the records kept in `pid`.
    output: [Vec<(u64, f64)>; 3],
    /// PIQR, PIQP, PIQY, the quadplane VTOL loops: (us, Tar, Act).
    piq: [Vec<(u64, f64, f64)>; 3],
    /// ATT desired angle per axis: (us, degrees).
    att: [Vec<(u64, f64)>; 3],
    /// The firmware line the log starts with, such as "ArduCopter V4.6.2 (1234abcd)".
    firmware: String,
    /// ArduCopter System ID runs: (start_us, end_us, SID_AXIS), from "SystemID Starting: axis=N" to
    /// "SystemID Finished" or the change out of System ID mode, whichever comes first.
    system_id: Vec<(u64, u64, u64)>,
}

/// The records of a loop that ran, and the seconds of the others. Rover writes PIDS and PIDA in every mode: in MANUAL
/// and HOLD, and while it stands, they repeat the last values of a loop that no longer runs. A measured rate or speed
/// is never the same to the last bit four times in a row.
fn pid_live_records(rows: Vec<(u64, f64, f64)>) -> (Vec<(u64, f64, f64)>, f64) {
    let mut live = Vec::with_capacity(rows.len());
    let mut idle_us = 0u64;
    let mut i = 0;
    while i < rows.len() {
        let same = rows[i..].iter().take_while(|row| (row.1, row.2) == (rows[i].1, rows[i].2)).count();
        if same >= 4 {
            live.push(rows[i]);
            idle_us += rows[i + same - 1].0.saturating_sub(rows[i].0);
        } else {
            live.extend_from_slice(&rows[i..i + same]);
        }
        i += same;
    }
    (live, idle_us as f64 / 1e6)
}

/// The loops of the vehicle that wrote the log, by the name a call uses, each with its place in the scan.
fn pid_axes(scan: &PidScan) -> Vec<(&'static str, usize)> {
    if scan.rover { ROVER_LOOPS.to_vec() } else { PID_AXES.iter().enumerate().map(|(i, row)| (row.0, i)).collect() }
}

/// The loop a call names, or the first one. A rover's loops are not a copter's, so a name of the other is refused.
fn pid_axis(scan: &PidScan, axis: Option<&str>) -> Result<(&'static str, usize), String> {
    let axes = pid_axes(scan);
    let Some(name) = axis.map(str::to_ascii_lowercase).filter(|name| !name.is_empty()) else { return Ok(axes[0]) };
    axes.iter().find(|row| row.0 == name).copied().ok_or_else(|| {
        let names = axes.iter().map(|row| row.0).collect::<Vec<_>>().join(", ");
        format!("{} This log has the loops {names}.", if scan.rover { "A rover wrote this log." } else { "No rover wrote this log." })
    })
}

fn pid_scan(bytes: &[u8], start_us: Option<u64>, end_us: Option<u64>) -> Option<PidScan> {
    let formats = parse_formats(bytes);
    if formats.is_empty() {
        return None;
    }
    let mut scan = PidScan {
        parms: BTreeMap::new(),
        rate: [Vec::new(), Vec::new(), Vec::new()],
        pid: [Vec::new(), Vec::new(), Vec::new()],
        piq: [Vec::new(), Vec::new(), Vec::new()],
        att: [Vec::new(), Vec::new(), Vec::new()],
        rover: false,
        idle_s: [0.0; 3],
        output: [Vec::new(), Vec::new(), Vec::new()],
        firmware: String::new(),
        system_id: Vec::new(),
    };
    // PIDS and PIDA, kept only for a rover: a plane writes its nosewheel there and a copter its vertical acceleration.
    let mut drive: [Vec<(u64, f64, f64)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut incomplete = false;
    walk_only(bytes, &formats, &["MSG", "MODE", "PARM", "RATE", "ATT", "PIDR", "PIDP", "PIDY", "PIDS", "PIDA", "PIQR", "PIQP", "PIQY"], |fmt, _, values| {
        if fmt.name == "MSG" {
            let text = field_str(fmt, values, "Message").unwrap_or_default();
            if scan.firmware.is_empty() && text.starts_with("Ardu") {
                scan.firmware = text.clone();
            }
            let us = time_us(fmt, values).unwrap_or(0);
            if let Some(axis) = text.strip_prefix("SystemID Starting: axis=").and_then(|n| n.trim().parse::<u64>().ok()) {
                scan.system_id.push((us, 0, axis));
            } else if text.starts_with("SystemID Finished") {
                if let Some(run) = scan.system_id.last_mut().filter(|run| run.1 == 0) {
                    run.1 = us;
                }
            }
            return;
        }
        // Leaving System ID mode (25) ends a run whose "SystemID Finished" was not logged.
        if fmt.name == "MODE" {
            let mode = field_u64(fmt, values, "ModeNum").or_else(|| field_u64(fmt, values, "Mode"));
            if mode.is_some_and(|m| m != 25) {
                let us = time_us(fmt, values).unwrap_or(0);
                if let Some(run) = scan.system_id.last_mut().filter(|run| run.1 == 0) {
                    run.1 = us;
                }
            }
            return;
        }
        // Parameters are written at the start of the log, before any interval.
        if fmt.name == "PARM" {
            if let (Some(name), Some(val)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                if PID_GAIN_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) || PID_LOG_PARAMS.contains(&name.as_str()) || name == "SCHED_LOOP_RATE" {
                    scan.parms.insert(name, val);
                }
            }
            return;
        }
        let pid_axis = PID_AXES.iter().position(|row| row.4 == fmt.name || row.6 == fmt.name);
        let drive_axis = match fmt.name.as_str() { "PIDS" => Some(2), "PIDA" => Some(1), _ => None };
        if pid_axis.is_none() && drive_axis.is_none() && fmt.name != "RATE" && fmt.name != "ATT" {
            return;
        }
        let Some(us) = time_us(fmt, values) else { return };
        if start_us.is_some_and(|s| us < s) || end_us.is_some_and(|e| us > e) {
            return;
        }
        if let Some(axis) = drive_axis {
            // Rover logs the turn rate in rad/s.
            let scale = if axis == 2 { 180.0 / std::f64::consts::PI } else { 1.0 };
            if let (Some(tar), Some(act)) = (field_f64(fmt, values, "Tar"), field_f64(fmt, values, "Act")) {
                if tar.is_finite() && act.is_finite() {
                    drive[axis].push((us, tar * scale, act * scale));
                    // The throttle that CRUISE_THROTTLE gives for the speed is in PIDA's FF.
                    let terms: Option<Vec<f64>> = ["P", "I", "D", "FF"].iter().map(|name| field_f64(fmt, values, name)).collect();
                    if let Some(terms) = terms {
                        scan.output[axis].push((us, terms.iter().sum::<f64>() + field_f64(fmt, values, "DFF").unwrap_or(0.0)));
                    }
                }
            }
            return;
        }
        if let Some(axis) = pid_axis {
            if let (Some(tar), Some(act)) = (field_f64(fmt, values, "Tar"), field_f64(fmt, values, "Act")) {
                if tar.is_finite() && act.is_finite() {
                    let series = if fmt.name == PID_AXES[axis].6 { &mut scan.piq } else { &mut scan.pid };
                    series[axis].push((us, tar, act));
                }
            }
            return;
        }
        for (axis, row) in PID_AXES.iter().enumerate() {
            if fmt.name == "ATT" {
                if let Some(des) = field_f64(fmt, values, row.5).filter(|v| v.is_finite()) {
                    scan.att[axis].push((us, des));
                }
            } else if let (Some(des), Some(act)) = (field_f64(fmt, values, row.1), field_f64(fmt, values, row.2)) {
                if des.is_finite() && act.is_finite() {
                    scan.rate[axis].push((us, des, act));
                }
            }
        }
    }, &mut incomplete);
    scan.rover = if scan.firmware.is_empty() { scan.parms.contains_key("ATC_STR_RAT_P") } else { scan.firmware.contains("Rover") };
    if scan.rover {
        for (axis, rows) in drive.into_iter().enumerate() {
            (scan.pid[axis], scan.idle_s[axis]) = pid_live_records(rows);
            let mut kept = scan.pid[axis].iter().map(|row| row.0).peekable();
            scan.output[axis].retain(|row| {
                while kept.next_if(|us| *us < row.0).is_some() {}
                kept.peek() == Some(&row.0)
            });
        }
        // Rover's desired angles are not what its loops follow.
        scan.att = [Vec::new(), Vec::new(), Vec::new()];
    }
    Some(scan)
}

fn pid_median_dt(samples: &[(u64, f64, f64)]) -> Option<f64> {
    let mut dts: Vec<f64> = samples.windows(2)
        .map(|w| w[1].0.saturating_sub(w[0].0) as f64 / 1_000_000.0)
        .filter(|d| *d > 0.0)
        .collect();
    if dts.is_empty() {
        return None;
    }
    dts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(dts[dts.len() / 2])
}

/// One unbroken stretch on a uniform grid.
struct PidRun {
    /// (target, actual).
    xy: Vec<(f64, f64)>,
    /// The change of the desired angle per sample, when ATT covers this stretch.
    reference: Option<Vec<f64>>,
}

/// Uniformly sampled runs of (target, actual). Timestamp jitter and a few dropped rows are
/// interpolated; a gap of more than five sample periods ends a run.
fn pid_runs(samples: &[(u64, f64, f64)], att: &[(u64, f64)], dt: f64) -> Vec<PidRun> {
    let mut runs = Vec::new();
    let mut start = 0usize;
    for i in 1..=samples.len() {
        let gap = i == samples.len() || {
            let d = samples[i].0 as f64 / 1e6 - samples[i - 1].0 as f64 / 1e6;
            d <= 0.0 || d > dt * 5.0
        };
        if !gap {
            continue;
        }
        if i - start >= 2 {
            let xy = pid_resample(&samples[start..i], dt);
            let reference = pid_reference(att, samples[start].0 as f64 / 1e6, xy.len(), dt);
            runs.push(PidRun { xy, reference });
        }
        start = i;
    }
    runs
}

fn pid_resample(rows: &[(u64, f64, f64)], dt: f64) -> Vec<(f64, f64)> {
    let t0 = rows[0].0 as f64 / 1e6;
    let span = rows[rows.len() - 1].0 as f64 / 1e6 - t0;
    let n = (span / dt).floor() as usize + 1;
    let mut out = Vec::with_capacity(n);
    let mut j = 0usize;
    for i in 0..n {
        let t = t0 + i as f64 * dt;
        while j + 2 < rows.len() && rows[j + 1].0 as f64 / 1e6 <= t {
            j += 1;
        }
        let ta = rows[j].0 as f64 / 1e6;
        let tb = rows[j + 1].0 as f64 / 1e6;
        let f = if tb > ta { ((t - ta) / (tb - ta)).clamp(0.0, 1.0) } else { 0.0 };
        out.push((rows[j].1 + (rows[j + 1].1 - rows[j].1) * f, rows[j].2 + (rows[j + 1].2 - rows[j].2) * f));
    }
    out
}

fn pid_wrap_deg(delta: f64) -> f64 {
    (delta + 180.0).rem_euclid(360.0) - 180.0
}

/// The desired angle on the grid of one run, as its change per sample. None when ATT does not
/// cover the run at the same rate. A heading that crosses 0° is followed along the short arc.
fn pid_reference(att: &[(u64, f64)], t0: f64, n: usize, dt: f64) -> Option<Vec<f64>> {
    if att.len() < 2 || n < 2 {
        return None;
    }
    let time = |i: usize| att[i].0 as f64 / 1e6;
    let mut j = att.partition_point(|row| row.0 as f64 / 1e6 <= t0).saturating_sub(1).min(att.len() - 2);
    let mut out = Vec::with_capacity(n);
    let mut prev = 0.0;
    for i in 0..n {
        let t = t0 + i as f64 * dt;
        while j + 2 < att.len() && time(j + 1) <= t {
            j += 1;
        }
        let (ta, tb) = (time(j), time(j + 1));
        if tb - ta > dt * 5.0 || t < ta - dt || t > tb + dt {
            return None;
        }
        let f = if tb > ta { ((t - ta) / (tb - ta)).clamp(0.0, 1.0) } else { 0.0 };
        let value = att[j].1 + pid_wrap_deg(att[j + 1].1 - att[j].1) * f;
        out.push(if i == 0 { 0.0 } else { pid_wrap_deg(value - prev) });
        prev = value;
    }
    Some(out)
}

/// Spectra summed over windows, bins 0..=n/2. x is the target, y is the actual, and r is the
/// reference: the desired angle when the log has it, else the target itself.
/// The transfer estimate is (y against r) / (x against r). With r = x that is the usual cross
/// spectrum over the input spectrum. With the desired angle it stays true when the target is
/// partly the outer loop reacting to the vehicle, because wind and vibration are not in r.
#[derive(Clone)]
struct PidSum {
    srr: Vec<f64>,
    sxx: Vec<f64>,
    syy: Vec<f64>,
    num_re: Vec<f64>,
    num_im: Vec<f64>,
    den_re: Vec<f64>,
    den_im: Vec<f64>,
}

/// One frequency of the estimate, or one band of them.
#[derive(Clone, Copy, Default)]
struct PidPoint {
    re: f64,
    im: f64,
    /// The lower of the coherence of r with x and of r with y.
    coherence: f64,
    /// Relative standard error of the estimate; infinite where it is not a measurement.
    error: f64,
}

fn pid_point(srr: f64, sxx: f64, syy: f64, num: (f64, f64), den: (f64, f64), averages: f64) -> PidPoint {
    let den2 = den.0 * den.0 + den.1 * den.1;
    let num2 = num.0 * num.0 + num.1 * num.1;
    if srr <= 1e-30 || sxx <= 1e-30 || syy <= 1e-30 || den2 <= 1e-60 {
        return PidPoint { error: f64::INFINITY, ..Default::default() };
    }
    let coherence = (den2 / (srr * sxx)).min(num2 / (srr * syy)).clamp(0.0, 1.0);
    // Unrelated signals still show a coherence of about one over the number of averages.
    let floor = 1.0 / averages.max(2.0);
    let clean = (coherence - floor) / (1.0 - floor);
    let error = if clean <= 0.0 { f64::INFINITY } else { ((1.0 - clean) / (2.0 * averages * clean)).sqrt() };
    PidPoint {
        re: (num.0 * den.0 + num.1 * den.1) / den2,
        im: (num.1 * den.0 - num.0 * den.1) / den2,
        coherence,
        error,
    }
}

impl PidSum {
    fn new(bins: usize) -> Self {
        let zero = vec![0.0; bins];
        Self {
            srr: zero.clone(),
            sxx: zero.clone(),
            syy: zero.clone(),
            num_re: zero.clone(),
            num_im: zero.clone(),
            den_re: zero.clone(),
            den_im: zero,
        }
    }

    fn add(&mut self, other: &PidSum) {
        for k in 0..self.sxx.len() {
            self.srr[k] += other.srr[k];
            self.sxx[k] += other.sxx[k];
            self.syy[k] += other.syy[k];
            self.num_re[k] += other.num_re[k];
            self.num_im[k] += other.num_im[k];
            self.den_re[k] += other.den_re[k];
            self.den_im[k] += other.den_im[k];
        }
    }

    /// The sums without the windows of `other`.
    fn without(&self, other: &PidSum) -> PidSum {
        let mut out = self.clone();
        for k in 0..out.sxx.len() {
            out.srr[k] -= other.srr[k];
            out.sxx[k] -= other.sxx[k];
            out.syy[k] -= other.syy[k];
            out.num_re[k] -= other.num_re[k];
            out.num_im[k] -= other.num_im[k];
            out.den_re[k] -= other.den_re[k];
            out.den_im[k] -= other.den_im[k];
        }
        out
    }

    /// The estimate over bins `from..to`.
    fn point(&self, from: usize, to: usize, windows: usize) -> PidPoint {
        let sum = |v: &[f64]| v[from..to].iter().sum::<f64>();
        // Neighbouring bins of a Hann window overlap, so a band of them counts for half.
        let averages = windows as f64 * ((to - from) as f64 / 2.0).max(1.0);
        pid_point(
            sum(&self.srr),
            sum(&self.sxx),
            sum(&self.syy),
            (sum(&self.num_re), sum(&self.num_im)),
            (sum(&self.den_re), sum(&self.den_im)),
            averages,
        )
    }
}

struct PidSpectra {
    n: usize,
    /// Windows that entered the estimate.
    windows: usize,
    /// Windows the interval holds.
    windows_total: usize,
    /// RMS of the target over the windows that entered.
    target_rms: f64,
    total: PidSum,
    /// The same windows in up to six blocks in time order, for the standard error of the step response.
    groups: Vec<PidSum>,
}

fn pid_window_count(runs: &[PidRun], n: usize, referenced: bool) -> usize {
    runs.iter()
        .filter(|run| !referenced || run.reference.is_some())
        .map(|run| if run.xy.len() >= n { (run.xy.len() - n) / (n / 2) + 1 } else { 0 })
        .sum()
}

/// Which windows enter the estimate, and the mean square of the target in each. A window where
/// the target moved less than a tenth of the power of the third strongest window is left out:
/// there the target is mostly the outer loop reacting to the vehicle, and it would bend the
/// estimate at the frequencies where a commanded motion has little content.
fn pid_window_choice(runs: &[PidRun], n: usize, referenced: bool) -> (Vec<bool>, Vec<f64>) {
    let mut power = Vec::new();
    for run in runs {
        if referenced && run.reference.is_none() {
            continue;
        }
        let mut from = 0usize;
        while from + n <= run.xy.len() {
            power.push(run.xy[from..from + n].iter().map(|pair| pair.0 * pair.0).sum::<f64>() / n as f64);
            from += n / 2;
        }
    }
    let mut sorted = power.clone();
    sorted.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let bar = sorted.get(2.min(sorted.len().saturating_sub(1))).copied().unwrap_or(0.0) * 0.1;
    (power.iter().map(|p| *p >= bar).collect(), power)
}

/// Hann windows with half overlap. The mean stays in: bin 0 carries the gain at rest, and a Hann
/// window keeps it out of bin 2 and above.
fn pid_spectra(runs: &[PidRun], fs: f64, referenced: bool, window_s: f64) -> Option<PidSpectra> {
    let mut n = next_pow2((fs * window_s) as usize).clamp(64, 4096);
    while pid_window_count(runs, n, referenced) < 4 && n > 64 {
        n /= 2;
    }
    let windows_total = pid_window_count(runs, n, referenced);
    if windows_total < 2 {
        return None;
    }
    let (keep, power) = pid_window_choice(runs, n, referenced);
    let windows = keep.iter().filter(|kept| **kept).count();
    let target_rms = (keep.iter().zip(power.iter()).filter(|(kept, _)| **kept).map(|(_, p)| *p).sum::<f64>() / windows.max(1) as f64).sqrt();
    let half = n / 2;
    let group_count = (windows / 4).clamp(1, 6);
    let mut groups = vec![PidSum::new(half + 1); group_count];
    let hann: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect();
    let mut index = 0usize;
    let mut seen = 0usize;
    for run in runs {
        if referenced && run.reference.is_none() {
            continue;
        }
        let mut from = 0usize;
        while from + n <= run.xy.len() {
            seen += 1;
            if !keep[seen - 1] {
                from += half;
                continue;
            }
            let mut xr = vec![0.0; n];
            let mut xi = vec![0.0; n];
            let mut yr = vec![0.0; n];
            let mut yi = vec![0.0; n];
            for i in 0..n {
                xr[i] = run.xy[from + i].0 * hann[i];
                yr[i] = run.xy[from + i].1 * hann[i];
            }
            fft(&mut xr, &mut xi, false);
            fft(&mut yr, &mut yi, false);
            let (rr, ri) = match run.reference.as_ref().filter(|_| referenced) {
                Some(reference) => {
                    let mut rr: Vec<f64> = (0..n).map(|i| reference[from + i] * hann[i]).collect();
                    let mut ri = vec![0.0; n];
                    fft(&mut rr, &mut ri, false);
                    (rr, ri)
                }
                None => (xr.clone(), xi.clone()),
            };
            let group = &mut groups[(index * group_count / windows).min(group_count - 1)];
            for k in 0..=half {
                group.srr[k] += rr[k] * rr[k] + ri[k] * ri[k];
                group.sxx[k] += xr[k] * xr[k] + xi[k] * xi[k];
                group.syy[k] += yr[k] * yr[k] + yi[k] * yi[k];
                group.num_re[k] += yr[k] * rr[k] + yi[k] * ri[k];
                group.num_im[k] += yi[k] * rr[k] - yr[k] * ri[k];
                group.den_re[k] += xr[k] * rr[k] + xi[k] * ri[k];
                group.den_im[k] += xi[k] * rr[k] - xr[k] * ri[k];
            }
            index += 1;
            from += half;
        }
    }
    let mut total = PidSum::new(half + 1);
    for group in &groups {
        total.add(group);
    }
    Some(PidSpectra { n, windows, windows_total, target_rms, total, groups })
}

/// How much of each bin enters the step response: 1 where the estimate is a measurement,
/// 0 where it is noise, with a ramp between.
fn pid_bin_weights(sum: &PidSum, windows: usize, top_bin: usize) -> Vec<f64> {
    (0..sum.sxx.len()).map(|k| {
        if k > top_bin {
            return 0.0;
        }
        let error = sum.point(k, k + 1, windows).error;
        ((2.0 * PID_ERR_OK - error) / PID_ERR_OK).clamp(0.0, 1.0)
    }).collect()
}

/// The estimate bin by bin, as real and imaginary parts.
fn pid_transfer(sum: &PidSum) -> Vec<(f64, f64)> {
    (0..sum.sxx.len()).map(|k| {
        let point = sum.point(k, k + 1, 2);
        (point.re, point.im)
    }).collect()
}

/// A transfer as an impulse response over one window: lag 0 first, negative lags at the end.
fn pid_impulse(transfer: &[(f64, f64)], weights: &[f64], n: usize) -> Vec<f64> {
    let half = n / 2;
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    for k in 0..=half {
        if weights[k] <= 0.0 {
            continue;
        }
        let point = transfer[k];
        if !point.0.is_finite() || !point.1.is_finite() {
            continue;
        }
        re[k] = point.0 * weights[k];
        if k > 0 && k < half {
            im[k] = point.1 * weights[k];
            re[n - k] = re[k];
            im[n - k] = -im[k];
        }
    }
    fft(&mut re, &mut im, true);
    re.iter().map(|v| v / n as f64).collect()
}

/// The response to a unit step of the target: the running sum of the impulse response.
fn pid_step_curve(impulse: &[f64], len: usize) -> Vec<f64> {
    let mut acc = 0.0;
    impulse.iter().take(len).map(|v| {
        acc += v;
        acc
    }).collect()
}

/// The share of the impulse response that comes after the target moved. A loop that follows its
/// target is near 1. Near one half, the target was following the vehicle instead.
fn pid_causal_share(impulse: &[f64], len: usize) -> f64 {
    let after: f64 = impulse.iter().take(len).map(|v| v * v).sum();
    let before: f64 = impulse.iter().rev().take(len).map(|v| v * v).sum();
    if after + before <= 1e-30 { 0.0 } else { after / (after + before) }
}

/// One point of the Bode plot: the transfer estimate over a band about a fifth of an octave wide.
struct PidBand {
    hz: f64,
    re: f64,
    im: f64,
    coherence: f64,
    error: f64,
}

impl PidBand {
    fn gain_db(&self) -> f64 {
        let gain = (self.re * self.re + self.im * self.im).sqrt();
        if gain <= 1e-6 { -120.0 } else { 20.0 * gain.log10() }
    }

    fn phase_deg(&self) -> f64 {
        self.im.atan2(self.re).to_degrees()
    }

    fn ok(&self) -> bool {
        self.error <= PID_ERR_OK
    }
}

fn pid_bands(sum: &PidSum, n: usize, fs: f64, windows: usize) -> Vec<PidBand> {
    let half = n / 2;
    let top = (((fs * 0.45).min(PID_BODE_MAX_HZ) * n as f64 / fs) as usize).min(half.saturating_sub(1));
    let mut bands = Vec::new();
    let mut k = 2usize;
    while k <= top {
        let width = ((k as f64 * 0.15) as usize).max(1);
        let end = (k + width).min(top + 1);
        let point = sum.point(k, end, windows);
        bands.push(PidBand {
            hz: fs * (k + end - 1) as f64 / 2.0 / n as f64,
            re: point.re,
            im: point.im,
            coherence: point.coherence,
            error: point.error,
        });
        k = end;
    }
    bands
}

/// Phase in degrees along the bands, each within 180° of the one before.
fn pid_unwrap(phases: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for mut phase in phases {
        if let Some(prev) = out.last() {
            while phase - prev > 180.0 { phase -= 360.0; }
            while prev - phase > 180.0 { phase += 360.0; }
        }
        out.push(phase);
    }
    out
}

/// Keeps the longest run of measured bands and marks every band outside it as not measured.
/// One unmeasured band inside a run does not end it. A lone band that passes far from the run
/// is chance, or the target reacting to vibration, and nothing is read from it.
/// Returns the top of the run in Hz.
fn pid_keep_measured_run(bands: &mut [PidBand]) -> Option<f64> {
    let mut best: Option<(usize, usize, usize)> = None;
    let mut i = 0usize;
    while i < bands.len() {
        if !bands[i].ok() {
            i += 1;
            continue;
        }
        let (start, mut end, mut good) = (i, i, 1usize);
        let mut j = i + 1;
        while j < bands.len() && (bands[j].ok() || (j + 1 < bands.len() && bands[j + 1].ok())) {
            if bands[j].ok() {
                end = j;
                good += 1;
            }
            j += 1;
        }
        if best.is_none_or(|kept| good > kept.2) {
            best = Some((start, end, good));
        }
        i = end + 1;
    }
    let (start, end, _) = best?;
    for (index, band) in bands.iter_mut().enumerate() {
        if index < start || index > end {
            band.error = f64::INFINITY;
        }
    }
    Some(bands[end].hz)
}

/// Why the low end of the estimate is not a loop following its target, if it is not.
/// A rate loop passes a slow target through: gain near 0 dB and little phase.
fn pid_not_following(bands: &[PidBand]) -> Option<String> {
    let low: Vec<&PidBand> = bands.iter().filter(|band| band.ok() && band.hz <= 8.0).take(3).collect();
    let Some(first) = low.first() else {
        return Some("no frequency below 8 Hz is measured: the target barely moved in this interval, or the log holds it only in short stretches.".into());
    };
    let mut gains: Vec<f64> = low.iter().map(|band| band.gain_db()).collect();
    gains.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let gain = gains[gains.len() / 2];
    let phase = first.phase_deg();
    if gain.abs() > 3.0 || phase.abs() > 45.0 {
        return Some(format!(
            "at {:.1} Hz actual is {gain:.1} dB and {phase:.0}° against the target. A loop that follows its target is near 0 dB and 0° there, so in this interval the estimate is not the loop following a commanded motion.",
            first.hz,
        ));
    }
    None
}

fn pid_cross(x0: f64, x1: f64, y0: f64, y1: f64, level: f64) -> f64 {
    if (y1 - y0).abs() < 1e-12 { x0 } else { x0 + (x1 - x0) * (level - y0) / (y1 - y0) }
}

#[derive(Default)]
struct PidClosedLoop {
    low_gain_db: Option<f64>,
    bandwidth_hz: Option<f64>,
    peak_gain_db: Option<f64>,
    peak_hz: Option<f64>,
}

fn pid_closed_loop(bands: &[PidBand]) -> PidClosedLoop {
    let good: Vec<&PidBand> = bands.iter().filter(|band| band.ok()).collect();
    if good.len() < 3 {
        return PidClosedLoop::default();
    }
    let mut low: Vec<f64> = good.iter().take(3).map(|band| band.gain_db()).collect();
    low.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let reference = low[1];
    let mut out = PidClosedLoop { low_gain_db: Some(reference), ..Default::default() };
    for band in &good {
        if out.peak_gain_db.is_none_or(|peak| band.gain_db() > peak) {
            out.peak_gain_db = Some(band.gain_db());
            out.peak_hz = Some(band.hz);
        }
    }
    for pair in bands.windows(2) {
        if !pair[0].ok() || !pair[1].ok() {
            continue;
        }
        let (a, b) = (pair[0].gain_db(), pair[1].gain_db());
        if a > reference - 3.0 && b <= reference - 3.0 {
            out.bandwidth_hz = Some(pid_cross(pair[0].hz.ln(), pair[1].hz.ln(), a, b, reference - 3.0).exp());
            break;
        }
    }
    out
}

#[derive(Default)]
struct PidMargins {
    gain_crossover_hz: Option<f64>,
    phase_margin_deg: Option<f64>,
    phase_crossover_hz: Option<f64>,
    gain_margin_db: Option<f64>,
    sensitivity_peak_db: Option<f64>,
    sensitivity_peak_hz: Option<f64>,
}

/// Margins of the open loop L = T / (1 - T). That identity holds for a loop whose only path from
/// target to output is through the error, so the caller checks the source and the feed-forward gains.
fn pid_margins(bands: &[PidBand]) -> PidMargins {
    let mut out = PidMargins::default();
    let good: Vec<(usize, &PidBand)> = bands.iter().enumerate().filter(|(_, band)| band.error <= PID_ERR_TIGHT).collect();
    if good.len() < 4 {
        return out;
    }
    let open: Vec<(f64, f64)> = good.iter().map(|(_, band)| {
        let (c, d) = (1.0 - band.re, -band.im);
        let den = (c * c + d * d).max(1e-12);
        let re = (band.re * c + band.im * d) / den;
        let im = (band.im * c - band.re * d) / den;
        (20.0 * (re * re + im * im).sqrt().max(1e-6).log10(), im.atan2(re).to_degrees())
    }).collect();
    let mut first = open[0].1;
    if first > 90.0 {
        first -= 360.0;
    }
    let phase = pid_unwrap(std::iter::once(first).chain(open.iter().skip(1).map(|row| row.1)));
    for (i, (_, band)) in good.iter().enumerate() {
        let sensitivity = ((1.0 - band.re).powi(2) + band.im.powi(2)).sqrt();
        let db = 20.0 * sensitivity.max(1e-6).log10();
        if out.sensitivity_peak_db.is_none_or(|peak| db > peak) {
            out.sensitivity_peak_db = Some(db);
            out.sensitivity_peak_hz = Some(band.hz);
        }
        if i == 0 || good[i].0 != good[i - 1].0 + 1 {
            continue;
        }
        let (x0, x1) = (good[i - 1].1.hz.ln(), band.hz.ln());
        let (db0, db1) = (open[i - 1].0, open[i].0);
        if out.gain_crossover_hz.is_none() && db0 >= 0.0 && db1 < 0.0 {
            let x = pid_cross(x0, x1, db0, db1, 0.0);
            let at = phase[i - 1] + (phase[i] - phase[i - 1]) * (x - x0) / (x1 - x0);
            out.gain_crossover_hz = Some(x.exp());
            out.phase_margin_deg = Some(180.0 + at);
        }
        if out.phase_crossover_hz.is_none() && phase[i - 1] > -180.0 && phase[i] <= -180.0 {
            let x = pid_cross(x0, x1, phase[i - 1], phase[i], -180.0);
            let at = db0 + (db1 - db0) * (x - x0) / (x1 - x0);
            out.phase_crossover_hz = Some(x.exp());
            out.gain_margin_db = Some(-at);
        }
    }
    out
}

struct PidStep {
    dt: f64,
    mean: Vec<f64>,
    /// The curve minus and plus its standard error, when the flight gives three blocks or more.
    band: Option<(Vec<f64>, Vec<f64>)>,
}

struct PidStepMetrics {
    steady_state: f64,
    peak: f64,
    peak_time_ms: f64,
    overshoot_pct: f64,
    t50_ms: Option<f64>,
    rise_time_ms: Option<f64>,
    settling_time_ms: Option<f64>,
    spread: Option<f64>,
}

fn pid_first_reach(curve: &[f64], dt: f64, level: f64) -> Option<f64> {
    if curve.first().is_some_and(|v| *v >= level) {
        return Some(0.0);
    }
    for i in 1..curve.len() {
        if curve[i - 1] < level && curve[i] >= level {
            return Some(pid_cross((i - 1) as f64 * dt, i as f64 * dt, curve[i - 1], curve[i], level));
        }
    }
    None
}

/// The numbers of the step response. The target is 1: overshoot is the peak above 1, the rise
/// is from 0.1 to 0.9, and settled is within 0.1 of 1 to the end of the curve.
/// `steady_state` is where the curve sits over its last fifth.
fn pid_step_metrics(step: &PidStep) -> Option<PidStepMetrics> {
    let curve = &step.mean;
    let tail = (curve.len() / 5).max(1);
    let steady = curve[curve.len() - tail..].iter().sum::<f64>() / tail as f64;
    if !(steady.is_finite() && steady > 0.2) {
        return None;
    }
    let (peak_i, peak) = curve.iter().copied().enumerate()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    let t10 = pid_first_reach(curve, step.dt, 0.1);
    let t90 = pid_first_reach(curve, step.dt, 0.9);
    let settled = curve.iter().rposition(|v| (v - 1.0).abs() > 0.1)
        .map(|i| i + 1)
        .unwrap_or(0);
    Some(PidStepMetrics {
        steady_state: steady,
        peak,
        peak_time_ms: peak_i as f64 * step.dt * 1000.0,
        overshoot_pct: ((peak - 1.0) * 100.0).max(0.0),
        t50_ms: pid_first_reach(curve, step.dt, 0.5).map(|t| t * 1000.0),
        rise_time_ms: match (t10, t90) {
            (Some(a), Some(b)) if b >= a => Some((b - a) * 1000.0),
            _ => None,
        },
        settling_time_ms: (settled + tail < curve.len()).then_some(settled as f64 * step.dt * 1000.0),
        spread: step.band.as_ref().map(|(low, high)| {
            low.iter().zip(high.iter()).map(|(a, b)| (b - a) / 2.0).sum::<f64>() / low.len().max(1) as f64
        }),
    })
}

/// A curve that the blocks of the flight agree on and that ends near the target. The end of the
/// curve is where a target that partly reacted to the vehicle bends the estimate first.
fn pid_established(m: &PidStepMetrics) -> bool {
    pid_agrees(m.spread, m.steady_state)
}

fn pid_agrees(spread: Option<f64>, steady_state: f64) -> bool {
    spread.is_some_and(|spread| spread <= 0.05) && (steady_state - 1.0).abs() <= 0.2
}

/// What an established step response says of its rate loop. The gain proposals and the response line
/// of a flight read the same limits.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PidPace {
    Swings,
    Slow,
    Sound,
}

impl PidPace {
    fn name(self) -> &'static str {
        match self {
            PidPace::Swings => "swings",
            PidPace::Slow => "slow",
            PidPace::Sound => "sound",
        }
    }
}

/// A loop swings when it overshoots like a loop in the poor zone of the flight score: the same damping, the same edge.
fn pid_pace(overshoot_pct: f64, rise_time_ms: Option<f64>, phase_margin_deg: Option<f64>) -> PidPace {
    if overshoot_pct > overshoot(ZONE_BAD / 100.0) * 100.0 {
        PidPace::Swings
    } else if phase_margin_deg.is_some_and(|v| v > 52.0) && rise_time_ms.is_some_and(|v| v > 90.0) && overshoot_pct < 6.0 {
        PidPace::Slow
    } else {
        PidPace::Sound
    }
}

struct PidResponse {
    /// The message the pair came from: RATE, or PIDR, PIDP, PIDY.
    source: String,
    target: String,
    actual: String,
    /// The ATT column used as the reference, or None when the target itself was.
    reference: Option<String>,
    count: usize,
    fs: f64,
    window_s: f64,
    windows: usize,
    windows_total: usize,
    target_rms: f64,
    bands: Vec<PidBand>,
    measured_to_hz: Option<f64>,
    /// The window length in samples, and for each bin the estimate and how much of it enters the step response.
    n: usize,
    transfer: Vec<(f64, f64)>,
    weights: Vec<f64>,
    /// Why the estimate is not the response of a loop to its target, when it is not.
    /// Then no number and no chart is read from it.
    not_measured: Option<String>,
    step: Option<PidStep>,
    /// Why `step` is absent.
    step_missing: Option<String>,
}

/// The names an estimate reports.
struct PidNames {
    source: String,
    target: String,
    actual: String,
    reference: String,
}

/// The rate loop of one axis that the log holds: where its samples are and how its gains are named.
struct PidLoop<'a> {
    /// `copter`, `quadplane VTOL`, `fixed wing`, or `rover`.
    controller: &'static str,
    pid_msg: &'static str,
    /// The gain names without their last part, such as `ATC_RAT_RLL_` or `RLL_RATE_`.
    prefix: String,
    pid: &'a [(u64, f64, f64)],
    /// RATE, which belongs to the multicopter loops only.
    rate: &'a [(u64, f64, f64)],
    step_s: f64,
    /// The sample rate a step response needs.
    min_hz: f64,
    /// What Tar and Act are in.
    unit: &'static str,
    /// A change of P is proposed from the step response. Not on a fixed wing or a rover, where the
    /// feed-forward gain carries most of the response.
    proposes: bool,
}

/// ArduPilot's rover-quicktune applet (libraries/AP_Scripting/applets/rover-quicktune.lua) takes the feed-forward of a
/// rover's loop from the output that went out per turn rate or speed that came back. These are its numbers: the
/// samples it takes (steering, then speed) and what it sets from them.
const FF_TURN_MIN_DEG_S: f64 = 10.0;
const FF_STEERING_MIN: f64 = 0.10;
const FF_SPEED_MIN: f64 = 0.5;
const FF_THROTTLE_MIN: f64 = 0.20;
const FF_NEED_S: f64 = 10.0;
const FF_STEERING_RATIO: f64 = 0.9;
const FF_STEERING_PI_RATIO: f64 = 0.5;
/// A feed-forward within this part of the measured one is left alone: the rest is for P and I. The limit is this app's.
const FF_FAR: f64 = 0.3;

/// A rover that turns against its steering output for this part of the time has a fault no gain answers. In logs of
/// real rovers it was 2 to 3 % where the outputs fit the drive, from the lag at each change of side; 53 to 67 % on two
/// rovers that turn on the spot and were set up with a steering servo, as ArduPilot reverses that output while the
/// measured speed is negative (AP_MotorsUGV::output_regular), at a standstill every other moment; and 100 % where the
/// left and the right output were swapped.
const FF_AGAINST: f64 = 0.2;
const FF_AGAINST_ALL: f64 = 0.9;
const FF_AGAINST_NEED_S: f64 = 5.0;
/// With the output at its limit, or this near it, for this long and less coming back than was asked, the vehicle
/// itself is the limit.
const FF_FULL: f64 = 0.95;
const FF_FULL_NEED_S: f64 = 5.0;
/// ATC_STR_RAT_MAX this much above the turn rate the rover reached with full steering is a limit it cannot turn at.
const FF_TURN_OVER: f64 = 1.1;

/// The feed-forward of a rover's loop as the log shows it. None when the log lacks the terms of the loop.
fn pid_feed_forward(scan: &PidScan, axis: usize) -> Option<Value> {
    if !scan.rover || scan.output[axis].is_empty() {
        return None;
    }
    let steering = axis == 2;
    let (act_min, out_min) = if steering { (FF_TURN_MIN_DEG_S, FF_STEERING_MIN) } else { (FF_SPEED_MIN, FF_THROTTLE_MIN) };
    let mut out = scan.output[axis].iter().peekable();
    let (mut n, mut sums) = (0usize, [0.0f64; 3]);
    let (mut turning, mut against) = (0usize, 0usize);
    let (mut full, mut full_tar) = (Vec::new(), 0.0f64);
    for (us, tar, act) in &scan.pid[axis] {
        while out.next_if(|row| row.0 < *us).is_some() {}
        let Some((_, put)) = out.peek().filter(|row| row.0 == *us) else { continue };
        if steering && act.abs() > act_min && put.abs() >= out_min {
            turning += 1;
            against += usize::from(act * put < 0.0);
        }
        if put.abs() >= FF_FULL && act * put > 0.0 && tar * put > 0.0 && tar.abs() > act.abs() {
            full.push(act.abs());
            full_tar += tar.abs();
        }
        // Turns to both sides count alike. A speed counts forward only, as in the applet: braking says nothing of it.
        let side = if steering { act.signum() } else { 1.0 };
        let (act, put, tar) = (act * side, put * side, tar * side);
        // Past 1 the output is cut off, and what came back belongs to less than what was asked.
        if act > act_min && put >= out_min && put <= 1.0 {
            n += 1;
            for (sum, value) in sums.iter_mut().zip([tar, act, put]) {
                *sum += value;
            }
        }
    }
    let dt = pid_median_dt(&scan.pid[axis])?;
    let seconds = n as f64 * dt;
    let turning_s = turning as f64 * dt;
    let against = (steering && turning_s >= FF_AGAINST_NEED_S).then(|| against as f64 / turning as f64);
    if let Some(part) = against.filter(|part| *part >= FF_AGAINST) {
        return Some(json!({ "seconds": pid_r1(turning_s), "against_pct": pid_r1(part * 100.0), "against": true }));
    }
    // What the vehicle reaches with the output at its limit: nine tenths of those records are below it, the rest is
    // a wheel that slipped or a slope.
    full.sort_by(f64::total_cmp);
    let at_limit = (full.len() as f64 * dt >= FF_FULL_NEED_S).then(|| json!({
        "seconds": pid_r1(full.len() as f64 * dt),
        "target_mean": pid_r1(full_tar / full.len() as f64),
        "reached": if steering { full[full.len() * 9 / 10].round() } else { (full[full.len() * 9 / 10] * 100.0).round() / 100.0 },
    }));
    if seconds < FF_NEED_S {
        return Some(json!({ "seconds": pid_r1(seconds), "need_s": FF_NEED_S, "against_pct": against.map(|part| pid_r1(part * 100.0)), "at_limit": at_limit }));
    }
    let [tar, act, put] = sums.map(|sum| sum / n as f64);
    let param = |name: &str| scan.parms.get(name).copied();
    // Per rad/s, or per m/s: what the loop gives before any error.
    let (per, in_use) = if steering {
        (put / act.to_radians(), param("ATC_STR_RAT_FF"))
    } else {
        let base = param("CRUISE_THROTTLE").zip(param("CRUISE_SPEED")).filter(|(_, speed)| *speed > 0.0).map(|(throttle, speed)| throttle / 100.0 / speed);
        (put / act, base.map(|base| base + param("ATC_SPEED_FF").unwrap_or(0.0)))
    };
    let set: Vec<(&str, f64)> = if steering {
        let ff = per * FF_STEERING_RATIO;
        vec![("ATC_STR_RAT_FF", pid_r3(ff)), ("ATC_STR_RAT_P", pid_r3(ff * FF_STEERING_PI_RATIO)), ("ATC_STR_RAT_I", pid_r3(ff * FF_STEERING_PI_RATIO))]
    } else {
        vec![("CRUISE_SPEED", (act * 100.0).round() / 100.0), ("CRUISE_THROTTLE", (put * 100.0).round()), ("ATC_SPEED_P", pid_r3(per)), ("ATC_SPEED_I", pid_r3(per))]
    };
    Some(json!({
        "seconds": pid_r1(seconds),
        "need_s": FF_NEED_S,
        "target_mean": pid_r3(tar),
        "actual_mean": pid_r3(act),
        "output_mean_pct": pid_r1(put * 100.0),
        "measured": pid_r3(per),
        "in_use": in_use.map(pid_r3),
        "against_pct": against.map(|part| pid_r1(part * 100.0)),
        "at_limit": at_limit,
        "far": in_use.map(|now| (now / per - 1.0).abs() > FF_FAR),
        "quicktune_params": set.into_iter().map(|(name, value)| (name.to_string(), json!(value))).collect::<serde_json::Map<_, _>>(),
    }))
}

/// A plane log names its fixed-wing gains RLL_RATE_ and PTCH_RATE_, or up to ArduPlane 4.0 RLL2SRV_ and PTCH2SRV_; every
/// plane has the time constant RLL2SRV_TCONST. On a quadplane both sets of loops can be in one log; the one with more
/// samples in the interval is read.
fn pid_loop(scan: &PidScan, axis: usize) -> PidLoop<'_> {
    let row = PID_AXES[axis];
    if scan.rover {
        let steering = axis == 2;
        return PidLoop {
            controller: "rover",
            pid_msg: if steering { "PIDS" } else { "PIDA" },
            prefix: if steering { "ATC_STR_RAT_" } else { "ATC_SPEED_" }.to_string(),
            pid: &scan.pid[axis],
            rate: &[],
            step_s: if steering { PID_STEP_WING_S } else { PID_STEP_SPEED_S },
            min_hz: if steering { PID_STEP_MIN_ROVER_HZ } else { PID_STEP_MIN_SPEED_HZ },
            unit: if steering { "deg/s" } else { "m/s" },
            proposes: false,
        };
    }
    let rate_gains = scan.parms.keys().any(|name| name.starts_with("RLL_RATE_") || name.starts_with("PTCH_RATE_"));
    let plane = rate_gains || scan.parms.contains_key("RLL2SRV_TCONST");
    if !plane {
        return PidLoop { controller: "copter", pid_msg: row.4, prefix: format!("ATC_RAT_{}_", row.3), pid: &scan.pid[axis], rate: &scan.rate[axis], step_s: PID_STEP_S, min_hz: PID_STEP_MIN_HZ, unit: "deg/s", proposes: true };
    }
    if scan.piq[axis].len().max(scan.rate[axis].len()) > scan.pid[axis].len() {
        return PidLoop { controller: "quadplane VTOL", pid_msg: row.6, prefix: format!("Q_A_RAT_{}_", row.3), pid: &scan.piq[axis], rate: &scan.rate[axis], step_s: PID_STEP_S, min_hz: PID_STEP_MIN_HZ, unit: "deg/s", proposes: true };
    }
    let gains = if rate_gains { row.7 } else { WING_GAINS_OLD[axis] };
    PidLoop { controller: "fixed wing", pid_msg: row.4, prefix: gains.to_string(), pid: &scan.pid[axis], rate: &[], step_s: PID_STEP_WING_S, min_hz: PID_STEP_MIN_HZ, unit: "deg/s", proposes: false }
}

fn pid_response(scan: &PidScan, axis: usize) -> Result<PidResponse, String> {
    let row = PID_AXES[axis];
    let chosen = pid_loop(scan, axis);
    let (rate, pid) = (chosen.rate, chosen.pid);
    // The PID message carries the target the loop itself subtracts from; RATE's desired is before the target filter.
    let from_pid = scan.rover || (pid.len() >= 256 && pid.len() * 5 >= rate.len() * 4);
    let (source, target, actual, samples) = if from_pid { (chosen.pid_msg, "Tar", "Act", pid) } else { ("RATE", row.1, row.2, rate) };
    let need = if chosen.min_hz < PID_STEP_MIN_HZ { 128 } else { 256 };
    if scan.rover && samples.len() < need {
        return Err(format!(
            "too few samples: {} rows of {} in this interval were written while the loop ran, and in {:.0} s it did not run. A response needs at least {need}. The loop runs in every mode but MANUAL and HOLD, while the rover moves.",
            pid.len(), chosen.pid_msg, scan.idle_s[axis],
        ));
    }
    if samples.len() < need {
        return Err(format!(
            "too few samples: {} rows of RATE and {} of {} on the {} axis in this interval. A response needs at least 256.",
            rate.len(), pid.len(), chosen.pid_msg, row.0,
        ));
    }
    let Some(dt) = pid_median_dt(samples) else {
        return Err("sample rate is unknown".into());
    };
    let fs = 1.0 / dt;
    let runs = pid_runs(samples, &scan.att[axis], dt);
    let all: usize = runs.iter().map(|run| run.xy.len()).sum();
    let covered: usize = runs.iter().filter(|run| run.reference.is_some()).map(|run| run.xy.len()).sum();
    let names = PidNames { source: source.to_string(), target: target.to_string(), actual: actual.to_string(), reference: row.5.to_string() };
    let names = &names;
    let step_s = chosen.step_s;
    // Tied to the desired angle when the log has it at this rate. When that holds no response,
    // such as a flight without stick motion, the target itself is tried, and it must pass the
    // same tests of a loop that follows.
    let tied = if covered >= 256 && covered * 5 >= all * 4 { pid_estimate(names, &runs, fs, dt, true, step_s, Some(chosen.min_hz)) } else { None };
    let tied = match tied {
        Some(response) if response.not_measured.is_none() => return Ok(response),
        other => other,
    };
    match (pid_estimate(names, &runs, fs, dt, false, step_s, Some(chosen.min_hz)), tied) {
        (Some(direct), _) if direct.not_measured.is_none() => Ok(direct),
        (_, Some(tied)) => Ok(tied),
        (Some(direct), None) => Ok(direct),
        (None, None) => Err(format!(
            "no unbroken stretch of {source} is long enough: {} rows at {fs:.0} Hz. A response needs two windows of {:.1} s.",
            samples.len(), 64.0 / fs,
        )),
    }
}

/// One estimate over the runs: with `referenced`, tied to the desired angle; without, to the target itself.
/// `rate_loop` adds what holds for a rate loop, with the sample rate its step response needs: it passes a slow target
/// through unchanged, and it has a step response worth drawing. Any pair of command and response has to answer after its
/// command, and that is tested either way.
fn pid_estimate(names: &PidNames, runs: &[PidRun], fs: f64, dt: f64, referenced: bool, step_s: f64, rate_loop: Option<f64>) -> Option<PidResponse> {
    let source = names.source.as_str();
    let min_hz = rate_loop.unwrap_or(PID_STEP_MIN_HZ);
    let rate_loop = rate_loop.is_some();
    // Two step lengths, and 2 s at least.
    let spectra = pid_spectra(runs, fs, referenced, 2.0 * step_s.max(1.0))?;
    let n = spectra.n;
    let window_s = n as f64 / fs;
    let count: usize = runs.iter().filter(|run| !referenced || run.reference.is_some()).map(|run| run.xy.len()).sum();
    let mut bands = pid_bands(&spectra.total, n, fs, spectra.windows);
    let measured_to_hz = pid_keep_measured_run(&mut bands);
    let mut not_measured = if rate_loop {
        pid_not_following(&bands)
    } else if measured_to_hz.is_none() {
        Some("no frequency is measured: the command barely moved in this interval, or the log holds it only in short stretches.".to_string())
    } else {
        None
    };
    let len = ((step_s * fs).round() as usize + 1).min(n / 2);
    let top_bin = (measured_to_hz.unwrap_or(0.0) * n as f64 / fs).ceil() as usize;
    let weights = pid_bin_weights(&spectra.total, spectra.windows, top_bin);
    let transfer = pid_transfer(&spectra.total);
    let impulse = pid_impulse(&transfer, &weights, n);
    if not_measured.is_none() {
        // A rate loop answers within the step length. Another pair may be slower: a quarter window.
        let causal = pid_causal_share(&impulse, if rate_loop { len.max(4) } else { n / 4 });
        if causal < 0.75 {
            not_measured = Some(format!("only {:.0}% of the estimated response comes after the command moved, so in this interval the estimate is not the loop following a commanded motion.", causal * 100.0));
        }
    }
    let mut step = None;
    let mut step_missing = None;
    if not_measured.is_some() {
        step_missing = not_measured.clone();
    } else if !rate_loop {
        step_missing = Some("no step response is estimated for this pair.".to_string());
    } else if fs < min_hz {
        step_missing = Some(format!("{source} is logged at {fs:.0} Hz. A step response of {step_s} s needs {min_hz:.0} Hz or more."));
    } else if window_s < 2.0 * step_s {
        step_missing = Some(format!("{source} is logged at {fs:.0} Hz only in stretches too short for windows longer than {window_s:.2} s. A step response of {step_s} s needs windows of {:.0} s.", 2.0 * step_s));
    } else {
        {
            let mean = pid_step_curve(&impulse, len);
            let band = (spectra.groups.len() >= 3).then(|| {
                // Jackknife: the curve again without each block in turn. How far those curves
                // scatter is the standard error of the curve from all the blocks.
                let curves: Vec<Vec<f64>> = spectra.groups.iter()
                    .map(|group| pid_step_curve(&pid_impulse(&pid_transfer(&spectra.total.without(group)), &weights, n), len))
                    .collect();
                let blocks = curves.len() as f64;
                let mut low = Vec::with_capacity(len);
                let mut high = Vec::with_capacity(len);
                for i in 0..len {
                    let m = curves.iter().map(|c| c[i]).sum::<f64>() / blocks;
                    let error = ((blocks - 1.0) / blocks * curves.iter().map(|c| (c[i] - m).powi(2)).sum::<f64>()).sqrt();
                    low.push(mean[i] - error);
                    high.push(mean[i] + error);
                }
                (low, high)
            });
            step = Some(PidStep { dt, mean, band });
        }
    }
    Some(PidResponse {
        source: names.source.clone(),
        target: names.target.clone(),
        actual: names.actual.clone(),
        reference: referenced.then(|| names.reference.clone()),
        count,
        fs,
        window_s,
        windows: spectra.windows,
        windows_total: spectra.windows_total,
        target_rms: spectra.target_rms,
        bands,
        measured_to_hz,
        n,
        transfer,
        weights,
        not_measured,
        step,
        step_missing,
    })
}

fn pid_r1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn pid_r3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn pid_opt(value: Option<f64>, round: fn(f64) -> f64) -> Value {
    value.filter(|v| v.is_finite()).map(|v| json!(round(v))).unwrap_or(Value::Null)
}

/// Stick steps and the worst tracking moment, from RATE in deg/s.
#[derive(Default)]
struct PidEvents {
    steps: usize,
    best_step: Option<(u64, u64, f64)>,
    worst_tracking: Option<(u64, f64)>,
}

fn pid_events(rate_samples: &[(u64, f64, f64)]) -> PidEvents {
    let mut out = PidEvents::default();
    let mut in_step = false;
    let mut step_start_idx = 0usize;
    let mut step_target = 0.0f64;
    let mut step_base = 0.0f64;
    for i in 1..rate_samples.len() {
        let d_delta = (rate_samples[i].1 - rate_samples[i - 1].1).abs();
        let dt = (rate_samples[i].0.saturating_sub(rate_samples[i - 1].0)) as f64 / 1_000_000.0;
        let rate_deriv = if dt > 0.0 { d_delta / dt } else { 0.0 };
        if !in_step && rate_deriv > 100.0 && rate_samples[i].1.abs() > 10.0 {
            in_step = true;
            step_start_idx = i;
            step_base = rate_samples[i - 1].2;
            step_target = rate_samples[i].1;
        } else if in_step {
            let elapsed_ms = (rate_samples[i].0.saturating_sub(rate_samples[step_start_idx].0)) as f64 / 1000.0;
            if elapsed_ms > 400.0 || (rate_samples[i].1 - step_target).abs() > (step_target - step_base).abs() * 0.3 {
                let delta = (step_target - step_base).abs();
                if delta > 15.0 {
                    out.steps += 1;
                    if out.best_step.is_none_or(|best| delta > best.2) {
                        out.best_step = Some((rate_samples[step_start_idx].0, rate_samples[i].0, delta));
                    }
                }
                in_step = false;
            }
        }
    }
    for s in rate_samples {
        let err = (s.1 - s.2).abs();
        if out.worst_tracking.is_none_or(|worst| err > worst.1) {
            out.worst_tracking = Some((s.0, err));
        }
    }
    out
}

/// The delay that lines actual up with target, from the peak of their cross-correlation.
fn pid_tracking_lag_ms(samples: &[(u64, f64, f64)], dt: f64) -> Option<f64> {
    let n = samples.len().min(4000);
    if n < 100 {
        return None;
    }
    let mut best_lag = 0usize;
    let mut best = f64::NEG_INFINITY;
    for lag in 0..50 {
        let sum: f64 = (0..n - lag).map(|i| samples[i].1 * samples[i + lag].2).sum();
        if sum > best {
            best = sum;
            best_lag = lag;
        }
    }
    (best > 0.0).then_some(best_lag as f64 * dt * 1000.0)
}

/// The logging parameters that set how fast, and how completely, the rate loops reach the log.
const PID_LOG_PARAMS: [&str; 6] = ["LOG_BITMASK", "LOG_FILE_RATEMAX", "LOG_BLK_RATEMAX", "LOG_BACKEND_TYPE", "CRUISE_SPEED", "CRUISE_THROTTLE"];

/// What the log says about its own logging: the parameters above, the LOG_BITMASK bits that are set,
/// and where the bit list and the logging rates are documented for this vehicle.
fn pid_logging(scan: &PidScan, controller: &str, series: &[(u64, f64, f64)]) -> Value {
    let plane = !matches!(controller, "copter" | "rover");
    let mut out = serde_json::Map::new();
    // Breaks in the source message: longer than five sample periods, as the estimate's windows end.
    let dts: Vec<u64> = series.windows(2).map(|w| w[1].0.saturating_sub(w[0].0)).filter(|dt| *dt > 0).collect();
    if !dts.is_empty() {
        let mut sorted = dts;
        sorted.sort_unstable();
        let period = sorted[sorted.len() / 2];
        let mut longest = 0u64;
        let mut since = series[0].0;
        let mut gaps = 0usize;
        for w in series.windows(2) {
            if w[1].0.saturating_sub(w[0].0) > period * 5 {
                gaps += 1;
                longest = longest.max(w[0].0.saturating_sub(since));
                since = w[1].0;
            }
        }
        longest = longest.max(series[series.len() - 1].0.saturating_sub(since));
        out.insert("gaps".into(), json!(gaps));
        out.insert("longest_unbroken_s".into(), json!((longest as f64 / 1e5).round() / 10.0));
    }
    if !scan.firmware.is_empty() {
        out.insert("firmware".into(), json!(scan.firmware));
    }
    for name in PID_LOG_PARAMS {
        if let Some(value) = scan.parms.get(name) {
            out.insert(name.to_string(), json!(value));
        }
    }
    if let Some(mask) = scan.parms.get("LOG_BITMASK").map(|v| *v as u64) {
        out.insert("bits_set".into(), json!((0..32).filter(|bit| mask & (1 << bit) != 0).collect::<Vec<u32>>()));
        out.insert("attitude_fast".into(), json!(mask & 1 != 0));
        out.insert("attitude_med".into(), json!(mask & 2 != 0));
        if plane {
            out.insert("attitude_fullrate".into(), json!(mask & (1 << 20) != 0));
        } else if !scan.rover {
            out.insert("pid".into(), json!(mask & (1 << 12) != 0));
        }
    }
    let vehicle = if scan.rover { "rover" } else if plane { "plane" } else { "copter" };
    out.insert("docs".into(), json!({
        "LOG_BITMASK": format!("https://ardupilot.org/{vehicle}/docs/parameters.html#log-bitmask"),
        "rates": if scan.rover {
            "https://github.com/ArduPilot/ardupilot/blob/master/Rover/Rover.cpp"
        } else if plane {
            "https://github.com/ArduPilot/ardupilot/blob/master/ArduPlane/Log.cpp"
        } else {
            "https://github.com/ArduPilot/ardupilot/blob/master/ArduCopter/Copter.cpp"
        },
    }));
    Value::Object(out)
}

/// The System ID runs in the log, each with the axis its SID_AXIS excites.
fn pid_system_id_runs(scan: &PidScan) -> Value {
    json!(scan.system_id.iter().map(|&(start, end, axis)| json!({
        "sid_axis": axis,
        "axis": match axis { 1 | 4 | 7 | 10 => "roll", 2 | 5 | 8 | 11 => "pitch", 3 | 6 | 9 | 12 => "yaw", 13 => "throttle", _ => "other" },
        "start_us": start,
        "end_us": if end > 0 { json!(end) } else { Value::Null },
    })).collect::<Vec<_>>())
}

/// How a firmware writes the rate loops, by the controller of the review.
fn pid_logging_note(controller: &str) -> &'static str {
    match controller {
        "rover" => note!(
            "`bits_set`: attitude_fast and attitude_med read bits 0 and 1 of LOG_BITMASK with the numbers of ArduPilot 4.x; for another firmware the list at docs.LOG_BITMASK is the reference. In the 4.x source (docs.rates) Rover writes PIDS and PIDA at its main loop rate, 50 Hz by default, with bit 0, and at 10 Hz with only bit 1.",
        ),
        "copter" => note!(
            "`bits_set`: attitude_fast, attitude_med and pid read bits 0, 1 and 12 of LOG_BITMASK with the numbers of ArduPilot 4.x; for another firmware the list at docs.LOG_BITMASK is the reference. In the 4.x source (docs.rates) ArduCopter writes RATE and PIDR, PIDP, PIDY at the main loop rate with bit 0, and at 10 Hz with only bit 1; the PID messages also need bit 12.",
        ),
        _ => note!(
            "`bits_set`: attitude_fast, attitude_med and attitude_fullrate read bits 0, 1 and 20 of LOG_BITMASK with the numbers of ArduPilot 4.x; for another firmware the list at docs.LOG_BITMASK is the reference. In the 4.x source (docs.rates) ArduPlane writes its rate loops at the main loop rate with bit 20, at 25 Hz with bit 0, and at 10 Hz with bit 1.",
        ),
    }
}

const PID_REVIEW_ROVER_NOTE: &str = note!(
    "The axis steering is PIDS, the turn rate, in deg/s here, with the gains ATC_STR_RAT_, and the axis speed is PIDA in m/s, with the gains ATC_SPEED_. Both answer mostly through a feed-forward: ATC_STR_RAT_FF, and CRUISE_THROTTLE over CRUISE_SPEED for the speed. On a rover pace is not slow, and no gains are proposed from the step response.",
    "`proposed_params`: on a rover it holds feed_forward.quicktune_params when feed_forward.far is true; for the steering also ATC_STR_RAT_MAX at the rate at_limit.reached, when the parameter is over 10 % above it or 0 (no limit), and ATC_STR_RAT_P and ATC_STR_RAT_I at half of ATC_STR_RAT_FF, the applet's ratio, when both are 0.",
    "`feed_forward`: measured as ArduPilot's rover-quicktune applet does it: the mean output over the mean turn rate, or over the mean speed, of the records with more than 10 deg/s and 10 % of steering, or 0.5 m/s and 20 % of throttle, forward. seconds is their time, and it needs need_s. Tyre slip, a slope and the battery are in these numbers. A steering feed-forward far too low reads as an actual far below the target, and step_response is then not_measured.",
    "`measured`: with in_use, the output (0 to 1) per rad/s, or per m/s; in_use is ATC_STR_RAT_FF, or CRUISE_THROTTLE over CRUISE_SPEED plus ATC_SPEED_FF. quicktune_params is what the applet would set: 0.9 of the measured steering feed-forward with P and I at half of it; the mean speed and throttle, with P and I equal to the measured feed-forward. far is a feed-forward more than 30 % off the measured one, a limit of this app.",
    "`against_pct`: the part of the turning time, above 10 deg/s and 10 % of steering, in which the rover turned the other way than its steering output; from 20 % on, a limit of this app, against is true and nothing is measured or proposed, as no gain answers it.",
    "`at_limit`: the time the output of the loop was at 95 % or more and less than the target came back: reached is what the vehicle did there (nine tenths of the records are below it), and more than that it does not reach with any gains.",
    "`idle_s`: Rover writes both messages in every mode, and a loop that does not run repeats its last values: in MANUAL and HOLD, and while the rover stands. Those records are left out of every number here; this is their time, and each such stretch counts as a gap.",
);

const PID_REVIEW_NOTE: &str = note!(
    "`step_response`, `frequency_response`, `metrics`: one estimate of how actual followed target, averaged over every window of the interval. They describe the loop as it flew in this interval. A null field was not measured. It is not zero.",
    "`reference`: the ATT desired angle the estimate is tied to: only motion that was asked for counts, and wind or vibration does not.",
    "`reference` null: the target itself is used, and a target that mostly reacted to the vehicle is rejected.",
    "`not_measured`: why this interval holds no response; every number of the response is then null, and it is not a finding about the tune.",
    "`step_response`: points is the response to a unit step of the target: 1 is the target. overshoot_pct is the peak above the target, rise_time_ms is from 0.1 to 0.9, and settling_time_ms is when the curve stays within 0.1 of the target; steady_state is where it sits at the end of the curve.",
    "`windows`: of windows_total entered the estimate: a window where the target barely moved is left out.",
    "`step_response`, `spread`: spread is the standard error of the curve, in units of the step, from leaving out one block of the flight at a time. Above 0.05, or null, or with steady_state more than 0.2 from the target, the curve is not established and proposed_params stays empty.",
    "`pace`: sums up an established curve: swings is an overshoot above 25.4 %, that of a loop with a damping ratio below 0.4; slow is a rise above 90 ms with less than 6 % of overshoot and more than 52° of phase margin; sound is neither.",
    "`pace` null: the curve is not established.",
    "`steady_state`: the slow end of the curve is the part a gust bends first: a steady_state below 1 in a flight with little stick motion is not a finding about the I gain.",
    "`measured_to_hz`: how high the estimate is a measurement. Detail faster than that is not measured.",
    "`frequency_response`: gain_db is 0 where actual equals target. A row with measured false is not a measurement.",
    "`phase_margin_deg`, `gain_margin_db`, `sensitivity_peak_db`: of the open loop L = T/(1-T). That holds when the pair is Tar and Act of the PID message and the feed-forward gains are zero.",
    "`margins_unavailable`: the condition for the margins that failed.",
    "`proposed_params`: the gains this tool proposes from a measured response: changed values for a loop that swings or is slow, the values of current_params, the gains recorded in the log, for a sound one. A change is calculated, not a fixed percentage: the measured response and the logged gains give the response with other gains at every measured frequency. For a loop that swings it is the smallest cut of P and D that brings the overshoot down to 16 %, at most 30 % per gain in one step; for a slow one the largest common raise of P, I and D, up to 20 %, that keeps it under 4.6 %.",
    "`proposed_params` null: there is no proposal: the response was not measured, not established, this controller is not one the tool tunes, or no change of its gains helps by calculation; diagnosis says which.",
    "`predicted`: the step response calculated for proposed_params, with the same filters and the same vehicle. It is a calculation: the next measured flight is what confirms it. reaches false means that the step limit ended the change before the overshoot was down to 16 %.",
    "`logging`: the log's own logging setup: firmware is the firmware that wrote it, and sample_hz the rate the source message was written at.",
    "`LOG_FILE_RATEMAX`, `LOG_BLK_RATEMAX`: a non-zero value caps the rate of each message; LOG_BLK_RATEMAX is for block flash (LOG_BACKEND_TYPE 4).",
    "`gaps`: breaks in the source message longer than five sample periods, and longest_unbroken_s is the longest stretch without one. A logger that does not keep up writes gaps, not a slower rate; with many gaps, few windows enter the estimate, and not_measured then says more about the log than about the flight.",
    "`oscillation_event`: one narrow line in the spectrum of the tracking error, 20 dB or more over the level on both sides of it, averaged over about 6 s; broad noise is not one, and the System ID runs are left out. swing_deg_s is its peak to peak.",
    "`alias_hz`: the other frequency oscillation_event can be: the log is written slower than the loop runs, and the two look the same in it.",
    "`system_id_runs`: the ArduCopter System ID chirps in the whole log, each with the axis it excited and its TimeUS bounds (end_us null when the log ends during the run). An interval bounded to one run holds that axis's excitation without the rest of the flight.",
);

#[cfg(test)]
pub fn pid_review_bytes(
    bytes: &[u8],
    axis: Option<&str>,
    start_us: Option<u64>,
    end_us: Option<u64>,
) -> Value {
    let Some(scan) = pid_scan(bytes, start_us, end_us) else {
        return json!({ "ok": false, "error": "No message format headers found in log" });
    };
    pid_review_scan(&scan, axis)
}

/// One parse of the log serves every axis and both charts. The last scan is kept, keyed by the
/// file and the interval; calls that arrive together wait for the first one to finish.
fn pid_scan_cached(id: &str, start_us: Option<u64>, end_us: Option<u64>) -> Result<std::sync::Arc<PidScan>, String> {
    type Key = (String, u64, Option<std::time::SystemTime>, Option<u64>, Option<u64>);
    static LAST: std::sync::Mutex<Option<(Key, std::sync::Arc<PidScan>)>> = std::sync::Mutex::new(None);
    let path = resolve(id)?;
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    let key: Key = (id.to_string(), meta.len(), meta.modified().ok(), start_us, end_us);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((kept, scan)) = last.as_ref() {
        if *kept == key {
            return Ok(scan.clone());
        }
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let scan = std::sync::Arc::new(pid_scan(&bytes, start_us, end_us).ok_or("No message format headers found in log")?);
    *last = Some((key, scan.clone()));
    Ok(scan)
}

fn pid_review_scan(scan: &PidScan, axis: Option<&str>) -> Value {
    let (target_axis, index) = match pid_axis(scan, axis) {
        Ok(found) => found,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let (_, des_col, _, _, _, _, _, _) = PID_AXES[index];
    let chosen = pid_loop(scan, index);
    let (pid_msg, prefix) = (chosen.pid_msg, chosen.prefix.as_str());
    let (rate_samples, step_s) = (chosen.rate, chosen.step_s);
    let response = match pid_response(scan, index) {
        Ok(response) => response,
        Err(error) => return json!({ "ok": false, "axis": target_axis, "error": error }),
    };
    let measured = response.not_measured.is_none();

    let param = |suffix: &str| scan.parms.get(&format!("{prefix}{suffix}")).copied();
    let (p_cur, i_cur, d_cur) = (param("P"), param("I"), param("D"));
    let ff_cur = param("FF");
    let dff_cur = param("D_FF");

    let closed = if measured { pid_closed_loop(&response.bands) } else { PidClosedLoop::default() };
    let feed_forward = ff_cur.is_some_and(|v| v.abs() > 1e-9) || dff_cur.is_some_and(|v| v.abs() > 1e-9);
    let margins_unavailable = if !measured {
        response.not_measured.clone()
    } else if response.step.is_none() {
        response.step_missing.clone()
    } else if response.source == "RATE" {
        Some(format!("{pid_msg} is not in this log at the rate of RATE. RATE.{des_col} is the target before the target filter, so T/(1-T) is not the open loop."))
    } else if feed_forward {
        Some(format!("{prefix}FF or {prefix}D_FF is not zero, so part of the output does not pass through the error."))
    } else if scan.rover {
        Some("part of the output of this loop is a feed-forward and does not pass through the error, so T/(1-T) is not the open loop.".to_string())
    } else if !chosen.proposes {
        Some(format!("the {} loop adds feed-forward and a gain that scales with airspeed, so T/(1-T) is not the open loop.", chosen.controller))
    } else {
        None
    };
    let margins = if margins_unavailable.is_none() { pid_margins(&response.bands) } else { PidMargins::default() };
    let step_metrics = response.step.as_ref().and_then(pid_step_metrics);

    let events = pid_events(rate_samples);
    let lag_samples = if rate_samples.len() >= 100 { rate_samples } else { chosen.pid };
    // During a System ID run the steady line in the error is the test signal.
    let test_signal: Vec<(u64, u64)> = scan.system_id.iter().map(|&(start, end, _)| (start, if end > 0 { end } else { u64::MAX })).collect();
    let oscillation = if chosen.unit == "deg/s" { pid_oscillation(lag_samples, &test_signal) } else { None };
    let tracking_lag_ms = pid_median_dt(lag_samples).and_then(|dt| pid_tracking_lag_ms(lag_samples, dt));

    let mut proposed = serde_json::Map::new();
    let mut advice = None;
    // Why a loop that is not sound gets no proposal: "gains" (not in the log) or "calculation" (none helps).
    let mut no_proposal = None;
    // A change is proposed only from a curve that the blocks of the flight agree on, for a loop where P shapes the step.
    let settled = step_metrics.as_ref().filter(|m| pid_established(m));
    let pace = settled.map(|m| pid_pace(m.overshoot_pct, m.rise_time_ms, margins.phase_margin_deg));
    if let (Some(m), Some(pace), true) = (settled, pace, chosen.proposes) {
        if pace == PidPace::Sound {
            // Measured and sound: the gains in the log are the proposal.
            for (name, cur) in [("P", p_cur), ("I", i_cur), ("D", d_cur)] {
                if let (Some(cur), Some(_)) = (cur, p_cur) {
                    proposed.insert(format!("{prefix}{name}"), json!(cur));
                }
            }
        } else if let Some((now, target_filter_hz)) = pid_logged_gains(&param, &response.source) {
            advice = if pace == PidPace::Swings { pid_damp(&response, &now, target_filter_hz, m.overshoot_pct) } else { pid_quicken(&response, &now, target_filter_hz) };
            for (name, to) in advice.iter().flat_map(|a| a.changes.iter()) {
                proposed.insert(format!("{prefix}{name}"), json!(to));
            }
            no_proposal = advice.is_none().then_some("calculation");
        } else {
            no_proposal = Some("gains");
        }
    }
    let feed_forward = pid_feed_forward(scan, index);
    if let Some(set) = feed_forward.as_ref().filter(|ff| ff["far"] == true).and_then(|ff| ff["quicktune_params"].as_object()) {
        proposed = set.clone();
    }
    // What the steering of a rover shows besides its feed-forward: a limit above what the drive can do, and a loop
    // with no gains on the error at all.
    if let Some(ff) = feed_forward.as_ref().filter(|ff| chosen.pid_msg == "PIDS" && ff["against"] != true) {
        let max = scan.parms.get("ATC_STR_RAT_MAX").copied();
        if let Some((reached, _)) = ff["at_limit"]["reached"].as_f64().zip(max).filter(|(reached, max)| *max <= 0.0 || *max > reached * FF_TURN_OVER) {
            proposed.insert("ATC_STR_RAT_MAX".into(), json!(reached));
        }
        if let Some(gain) = ff_cur.filter(|gain| *gain > 0.0 && ff["far"] != true && p_cur == Some(0.0) && i_cur.unwrap_or(0.0) == 0.0) {
            for name in ["ATC_STR_RAT_P", "ATC_STR_RAT_I"] {
                proposed.insert(name.into(), json!(pid_r3(gain * FF_STEERING_PI_RATIO)));
            }
        }
    }

    let mut key_intervals = serde_json::Map::new();
    if let Some((start, end, delta)) = events.best_step {
        key_intervals.insert("best_step_maneuver".into(), json!({
            "start_us": start.saturating_sub(150_000),
            "end_us": end + 400_000,
            "step_delta_deg_s": pid_r1(delta),
        }));
    }
    if let Some((us, err)) = events.worst_tracking.filter(|row| row.1 > 0.0) {
        key_intervals.insert("worst_tracking".into(), json!({
            "start_us": us.saturating_sub(1_500_000),
            "end_us": us + 1_500_000,
            "max_error_deg_s": pid_r1(err),
        }));
    }
    if let Some(line) = &oscillation {
        // A log written slower than the loop runs shows a faster oscillation mirrored at half its rate.
        let fs = pid_median_dt(lag_samples).map_or(0.0, |dt| 1.0 / dt);
        let alias = scan.parms.get("SCHED_LOOP_RATE").is_some_and(|rate| *rate > fs * 1.2).then(|| pid_r1(fs - line.hz));
        key_intervals.insert("oscillation_event".into(), json!({
            "start_us": line.start_us,
            "end_us": line.end_us,
            "frequency_hz": pid_r1(line.hz),
            "swing_deg_s": pid_r1(line.swing),
            "over_db": pid_r1(line.over_db),
            "alias_hz": alias,
            "sample_hz": pid_r1(fs),
        }));
    }

    let step_json = match (&response.step, &step_metrics) {
        (Some(step), Some(m)) => {
            let stride = (step.mean.len() / 25).max(1);
            let points: Vec<Value> = step.mean.iter().enumerate().step_by(stride)
                .map(|(i, v)| json!({ "t_ms": pid_r1(i as f64 * step.dt * 1000.0), "value": pid_r3(*v) }))
                .collect();
            json!({
                "steady_state": pid_r3(m.steady_state),
                "peak": pid_r3(m.peak),
                "peak_time_ms": pid_r1(m.peak_time_ms),
                "overshoot_pct": pid_r1(m.overshoot_pct),
                "t50_ms": pid_opt(m.t50_ms, pid_r1),
                "rise_time_ms": pid_opt(m.rise_time_ms, pid_r1),
                "settling_time_ms": pid_opt(m.settling_time_ms, pid_r1),
                "spread": pid_opt(m.spread, pid_r3),
                "points": points,
            })
        }
        _ => Value::Null,
    };
    let frequency_response: Vec<Value> = if measured {
        let stride = response.bands.len().div_ceil(24).max(1);
        let phases = pid_unwrap(response.bands.iter().map(PidBand::phase_deg));
        response.bands.iter().zip(phases.iter()).step_by(stride).map(|(band, phase)| json!({
            "hz": pid_r1(band.hz),
            "gain_db": pid_r1(band.gain_db()),
            "phase_deg": pid_r1(*phase),
            "coherence": (band.coherence * 100.0).round() / 100.0,
            "measured": band.ok(),
        })).collect()
    } else {
        Vec::new()
    };

    let mut current = serde_json::Map::new();
    for (suffix, value) in [("P", p_cur), ("I", i_cur), ("D", d_cur), ("FF", ff_cur), ("D_FF", dff_cur)] {
        if let Some(value) = value {
            current.insert(format!("{prefix}{suffix}"), json!(value));
        }
    }
    if let Some(value) = scan.parms.get("ATC_STR_RAT_MAX").filter(|_| scan.rover && chosen.pid_msg == "PIDS") {
        current.insert("ATC_STR_RAT_MAX".into(), json!(value));
    }
    if scan.rover && chosen.pid_msg == "PIDA" {
        for name in ["CRUISE_SPEED", "CRUISE_THROTTLE"] {
            if let Some(value) = scan.parms.get(name) {
                current.insert(name.to_string(), json!(value));
            }
        }
    }

    let mut out = json!({
        "ok": true,
        "axis": target_axis,
        "controller": chosen.controller,
        "source": response.source,
        "target": response.target,
        "actual": response.actual,
        "reference": response.reference.as_ref().map(|column| format!("ATT.{column}")),
        "samples_analyzed": response.count,
        "sample_hz": pid_r1(response.fs),
        "unit": chosen.unit,
        "idle_s": scan.rover.then(|| pid_r1(scan.idle_s[index])),
        "logging": pid_logging(scan, chosen.controller, if response.source == "RATE" { chosen.rate } else { chosen.pid }),
        "system_id_runs": pid_system_id_runs(scan),
        "window_s": pid_r3(response.window_s),
        "windows": response.windows,
        "windows_total": response.windows_total,
        "target_rms": pid_r3(response.target_rms),
        "not_measured": response.not_measured,
        "measured_to_hz": if measured { pid_opt(response.measured_to_hz, pid_r1) } else { Value::Null },
        "step_response": step_json,
        "step_response_unavailable": if step_metrics.is_some() { Value::Null } else {
            json!(response.step_missing.clone().unwrap_or_else(|| "the estimated response did not settle near a steady value".into()))
        },
        "frequency_response": frequency_response,
        "metrics": {
            "rise_time_ms": pid_opt(step_metrics.as_ref().and_then(|m| m.rise_time_ms), pid_r1),
            "overshoot_pct": pid_opt(step_metrics.as_ref().map(|m| m.overshoot_pct), pid_r1),
            "settling_time_ms": pid_opt(step_metrics.as_ref().and_then(|m| m.settling_time_ms), pid_r1),
            "bandwidth_hz": pid_opt(closed.bandwidth_hz, pid_r1),
            "low_gain_db": pid_opt(closed.low_gain_db, pid_r1),
            "peak_gain_db": pid_opt(closed.peak_gain_db, pid_r1),
            "peak_hz": pid_opt(closed.peak_hz, pid_r1),
            "phase_margin_deg": pid_opt(margins.phase_margin_deg, pid_r1),
            "gain_crossover_hz": pid_opt(margins.gain_crossover_hz, pid_r1),
            "gain_margin_db": pid_opt(margins.gain_margin_db, pid_r1),
            "phase_crossover_hz": pid_opt(margins.phase_crossover_hz, pid_r1),
            "sensitivity_peak_db": pid_opt(margins.sensitivity_peak_db, pid_r1),
            "sensitivity_peak_hz": pid_opt(margins.sensitivity_peak_hz, pid_r1),
            "tracking_lag_ms": pid_opt(tracking_lag_ms, pid_r1),
        },
        "margins_unavailable": margins_unavailable,
        "step_maneuvers_detected": events.steps,
        "key_intervals": Value::Object(key_intervals),
        "current_params": Value::Object(current),
        "pace": pace.map(PidPace::name),
        "feed_forward": feed_forward,
        "proposed_params": Value::Object(proposed),
        "no_proposal": no_proposal,
        "predicted": advice.as_ref().map(|a| json!({
            "overshoot_pct": pid_r1(a.overshoot_pct),
            "rise_time_ms": pid_opt(a.rise_time_ms, pid_r1),
            "reaches": a.reaches,
        })),
        "unmeasured": if settled.is_some() { None } else { Some(pid_unmeasured(&response, step_s, chosen.min_hz)) },
        "note": format!("{PID_REVIEW_NOTE}{}{}", pid_logging_note(chosen.controller), if scan.rover { PID_REVIEW_ROVER_NOTE } else { "" }),
    });
    let mut diagnosis: Vec<String> = pid_says(&out).iter().map(say_text).collect();
    match &step_metrics {
        Some(_) if settled.is_some() => {}
        Some(m) => diagnosis.insert(0, format!(
            "The {target_axis} step response is not established (standard error {}, ends at {:.2} of the target), so no gain change follows from its overshoot of {:.1}%. {}",
            m.spread.map(|v| format!("{v:.2}")).unwrap_or_else(|| "not measured: too few windows".into()), m.steady_state, m.overshoot_pct,
            if scan.rover {
                "More held turns and speed changes in Acro or Steering, and a longer drive, give the blocks of the log a response to agree on."
            } else {
                "More held stick inputs on this axis, a longer flight, or System ID mode on it give the blocks of the flight a response to agree on."
            },
        )),
        None => {
            let mut text = format!(
                "No step response is measured on the {target_axis} axis: {}",
                response.step_missing.clone().unwrap_or_else(|| "the estimate did not settle near a steady value in this interval.".into()),
            );
            if response.fs < chosen.min_hz {
                text.push_str(if scan.rover {
                    " On Rover, LOG_BITMASK bit 0 writes PIDS and PIDA at the main loop rate, 50 Hz by default."
                } else if chosen.controller == "copter" {
                    " On ArduCopter, LOG_BITMASK bit 0 writes RATE and the PID messages at the main loop rate; the PID messages also need bit 12."
                } else {
                    " On ArduPlane, LOG_BITMASK bit 20 writes the rate loops at the main loop rate."
                });
            } else if response.not_measured.is_some() && (out["feed_forward"]["far"] == true || out["feed_forward"]["against"] == true || out["feed_forward"]["at_limit"].is_object()) {
                // The turns were there; what follows says why the rover did not follow them.
            } else if response.not_measured.is_some() && scan.rover {
                text.push_str(" Held turns and speed changes in Acro or Steering give the loop a commanded motion to measure. In Manual the sticks go straight to the motors and neither loop runs.");
            } else if response.not_measured.is_some() {
                text.push_str(" Sharp, held stick inputs on this axis, or System ID mode on it, give the loop a commanded motion to measure.");
            }
            diagnosis.insert(0, text);
        }
    }
    out["diagnosis"] = json!(diagnosis);
    out
}

/// What keeps a review from an established response: "rate" (the log is too slow for it), "gaps" (the log has
/// breaks) or "moves" (no command to measure the loop by).
fn pid_unmeasured(response: &PidResponse, step_s: f64, min_hz: f64) -> &'static str {
    if response.fs < min_hz {
        "rate"
    } else if response.window_s < 2.0 * step_s {
        "gaps"
    } else {
        "moves"
    }
}

/// The gains of a loop as the log names them, with the target filter that RATE's target has not passed yet.
/// None when the log lacks one that the calculation of other gains needs.
fn pid_logged_gains(param: &impl Fn(&str) -> Option<f64>, source: &str) -> Option<(PidGains, Option<f64>)> {
    let on = |name: &str| param(name).is_some_and(|v| v != 0.0);
    let (ff, d_ff) = (param("FF").unwrap_or(0.0), param("D_FF").unwrap_or(0.0));
    let d = param("D").unwrap_or(0.0);
    let d_filter_hz = match param("FLTD") {
        Some(hz) => hz,
        None if d == 0.0 => 0.0,
        None => return None,
    };
    // A filter on the error is in the old and the new loop alike, so it cancels, except beside a feed-forward.
    if (ff != 0.0 || d_ff != 0.0) && (on("FLTE") || on("NEF")) {
        return None;
    }
    let target_filter_hz = if source == "RATE" {
        if on("NTF") {
            return None;
        }
        Some(param("FLTT")?).filter(|hz| *hz > 0.0)
    } else {
        None
    };
    Some((PidGains { p: param("P")?, i: param("I").unwrap_or(0.0), d, ff, d_ff, d_filter_hz }, target_filter_hz))
}

/// What a review found on its axis, as sentences with their numbers: the established response, the gains it leads
/// to, and an oscillation. The diagnosis and the findings are the same sentences.
fn pid_says(review: &Value) -> Vec<Value> {
    let axis = say(match review["axis"].as_str() { Some("pitch") => "axis.pitch", Some("yaw") => "axis.yaw", Some("steering") => "axis.steering", Some("speed") => "axis.speed", _ => "axis.roll" }, json!({}));
    let m = &review["metrics"];
    let n = |v: &Value, digits: usize| v.as_f64().map_or("?".to_string(), |v| format!("{v:.digits$}"));
    let (limits, changes): (Vec<Value>, Vec<Value>) = proposed_changes(review).into_iter().partition(|change| change["name"] == "ATC_STR_RAT_MAX");
    let [limits, changes] = [limits, changes].map(|list| list.iter().map(change_text).collect::<Vec<String>>());
    let (then, cut) = (&review["predicted"], format!("{:.0}", PID_STEP_CUT * 100.0));
    let mut out = Vec::new();
    match review["pace"].as_str() {
        Some("swings") => {
            out.push(say("pid.swings", json!({ "axis": axis, "over": n(&m["overshoot_pct"], 0) })));
            match (m["phase_margin_deg"].is_null(), m["gain_margin_db"].is_null()) {
                (false, false) => out.push(say("pid.margins", json!({ "pm": n(&m["phase_margin_deg"], 0), "gm": n(&m["gain_margin_db"], 1) }))),
                (false, true) => out.push(say("pid.margin", json!({ "pm": n(&m["phase_margin_deg"], 0) }))),
                _ => {}
            }
            match review["no_proposal"].as_str() {
                Some("gains") => out.push(say("pid.no_gains", json!({}))),
                Some(_) => out.push(say("pid.no_cut", json!({ "cut": cut }))),
                None if !changes.is_empty() && then.is_object() => {
                    out.push(say("pid.damp", json!({ "changes": changes, "over": n(&then["overshoot_pct"], 0) })));
                    if then["reaches"] == false {
                        out.push(say("pid.step", json!({ "cut": cut })));
                    }
                }
                None => {}
            }
        }
        Some("slow") => {
            out.push(say("pid.slow", json!({ "axis": axis, "rise": n(&m["rise_time_ms"], 0), "over": n(&m["overshoot_pct"], 0), "pm": n(&m["phase_margin_deg"], 0) })));
            if !changes.is_empty() && then.is_object() {
                out.push(say("pid.quicken", json!({ "changes": changes, "rise": n(&then["rise_time_ms"], 0), "over": n(&then["overshoot_pct"], 0) })));
            }
        }
        Some(_) => out.push(say("pid.sound", json!({ "axis": axis, "rise": n(&m["rise_time_ms"], 0), "over": n(&m["overshoot_pct"], 0) }))),
        None => {}
    }
    let ff = &review["feed_forward"];
    if ff["against"] == true {
        let all = ff["against_pct"].as_f64().is_some_and(|pct| pct >= FF_AGAINST_ALL * 100.0);
        out.push(say(if all { "pid.against_all" } else { "pid.against" }, json!({ "pct": n(&ff["against_pct"], 0), "sec": n(&ff["seconds"], 0) })));
    }
    let limit = &ff["at_limit"];
    if limit.is_object() {
        let steering = review["axis"] == "steering";
        out.push(say(if steering { "pid.full_turn" } else { "pid.full_speed" }, json!({
            "sec": n(&limit["seconds"], 0),
            "tar": n(&limit["target_mean"], if steering { 0 } else { 1 }),
            "act": n(&limit["reached"], if steering { 0 } else { 2 }),
            "max": if steering { n(&review["current_params"]["ATC_STR_RAT_MAX"], 0) } else { String::new() },
        })));
        if !limits.is_empty() {
            out.push(say("pid.turn_max", json!({ "changes": limits })));
        }
    }
    if review["axis"] == "steering" && ff.is_object() && ff["far"] != true && review["current_params"]["ATC_STR_RAT_P"].as_f64() == Some(0.0) && !changes.is_empty() {
        out.push(say("pid.no_pi", json!({ "changes": changes })));
    }
    if ff["far"] == true {
        let steering = review["axis"] == "steering";
        let digits = if steering { 0 } else { 1 };
        out.push(say(if steering { "pid.turns" } else { "pid.drives" }, json!({ "act": n(&ff["actual_mean"], digits), "tar": n(&ff["target_mean"], digits), "sec": n(&ff["seconds"], 0) })));
        out.push(if steering {
            say("pid.steer_ff", json!({ "need": n(&ff["measured"], 2), "now": n(&ff["in_use"], 2), "changes": changes }))
        } else {
            let base = ff["in_use"].as_f64().zip(ff["actual_mean"].as_f64()).map_or(Value::Null, |(per, speed)| json!(per * speed * 100.0));
            say("pid.speed_ff", json!({ "act": n(&ff["actual_mean"], 1), "need": n(&ff["output_mean_pct"], 0), "now": n(&base, 0), "changes": changes }))
        });
    }
    if let Some(wave) = review["key_intervals"].get("oscillation_event") {
        let seconds = wave["end_us"].as_f64().unwrap_or(0.0) - wave["start_us"].as_f64().unwrap_or(0.0);
        out.push(say("pid.wave", json!({ "axis": axis, "hz": n(&wave["frequency_hz"], 1), "swing": n(&wave["swing_deg_s"], 0), "sec": format!("{:.0}", seconds / 1e6), "at": at(wave["start_us"].as_u64().unwrap_or(0)) })));
        if !wave["alias_hz"].is_null() {
            out.push(say("pid.alias", json!({ "fs": n(&wave["sample_hz"], 0), "hz": n(&wave["alias_hz"], 1) })));
        }
    }
    out
}

pub fn pid_review(
    id: &str,
    axis: Option<&str>,
    start_us: Option<u64>,
    end_us: Option<u64>,
) -> Value {
    match pid_scan_cached(id, start_us, end_us) {
        Ok(scan) => pid_review_scan(&scan, axis),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

/// The chart for `show_pid_response`: `kind` is `step` or `bode`, `axis` is `all` or one axis.
pub fn pid_picture(id: &str, spec: &Value) -> Value {
    if id.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let (start_us, end_us) = pid_spec_interval(spec);
    match pid_scan_cached(id, start_us, end_us) {
        Ok(scan) => pid_picture_scan(&scan, spec),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn pid_spec_interval(spec: &Value) -> (Option<u64>, Option<u64>) {
    (spec.get("start_us").and_then(Value::as_u64), spec.get("end_us").and_then(Value::as_u64))
}

#[cfg(test)]
fn pid_picture_bytes(bytes: &[u8], spec: &Value) -> Value {
    let (start_us, end_us) = pid_spec_interval(spec);
    match pid_scan(bytes, start_us, end_us) {
        Some(scan) => pid_picture_scan(&scan, spec),
        None => json!({ "ok": false, "error": "No message format headers found in log" }),
    }
}

fn pid_picture_scan(scan: &PidScan, spec: &Value) -> Value {
    let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("step").to_ascii_lowercase();
    if kind != "step" && kind != "bode" {
        return json!({ "ok": false, "error": "kind is step or bode." });
    }
    let axis = spec.get("axis").and_then(Value::as_str).unwrap_or("all").to_ascii_lowercase();
    let wanted: Vec<(&'static str, usize)> = if axis == "all" {
        pid_axes(scan)
    } else {
        match pid_axis(scan, Some(&axis)) {
            Ok(found) => vec![found],
            Err(error) => return json!({ "ok": false, "error": format!("{error} axis is one of them, or all.") }),
        }
    };
    let mut left = Vec::new();
    let mut under = Vec::new();
    let mut right = Vec::new();
    let mut drawn = Vec::new();
    let mut missing = Vec::new();
    let mut x_end = 0.0f64;
    let mut hz_span = (f64::INFINITY, 0.0f64);
    let mut phase_span = (0.0f64, 0.0f64);
    for (name, index) in wanted {
        let response = match pid_response(scan, index) {
            Ok(response) => response,
            Err(error) => {
                missing.push(json!({ "axis": name, "reason": error }));
                continue;
            }
        };
        if let Some(reason) = &response.not_measured {
            missing.push(json!({ "axis": name, "reason": reason }));
            continue;
        }
        let mut row = json!({
            "axis": name,
            "controller": pid_loop(scan, index).controller,
            "source": response.source,
            "reference": response.reference.as_ref().map(|column| format!("ATT.{column}")),
            "sample_hz": pid_r1(response.fs),
            "windows": response.windows,
            "measured_to_hz": pid_opt(response.measured_to_hz, pid_r1),
        });
        if kind == "step" {
            let Some(step) = &response.step else {
                missing.push(json!({ "axis": name, "reason": response.step_missing }));
                continue;
            };
            let x: Vec<f64> = (0..step.mean.len()).map(|i| pid_r1(i as f64 * step.dt * 1000.0)).collect();
            x_end = x_end.max(x.last().copied().unwrap_or(0.0));
            let y = |curve: &[f64]| curve.iter().map(|v| pid_r3(*v)).collect::<Vec<f64>>();
            if let Some((low, high)) = &step.band {
                under.push(json!({ "name": format!("{name} −1σ"), "x": x, "y": y(low), "hue": index, "quiet": true }));
                under.push(json!({ "name": format!("{name} +1σ"), "x": x, "y": y(high), "hue": index, "quiet": true, "fill": true }));
            }
            let metrics = pid_step_metrics(step);
            // The legend carries the two numbers the curve is read for. A curve that is not
            // established is dashed.
            let mut label = name.to_string();
            let mut solid = false;
            if let Some(m) = &metrics {
                label.push_str(&format!(" · +{:.0} %", m.overshoot_pct));
                if let Some(rise) = m.rise_time_ms {
                    label.push_str(&format!(" · {rise:.0} ms"));
                }
                solid = pid_established(m);
            }
            let mut line = json!({ "name": label, "x": x, "y": y(&step.mean), "hue": index });
            if !solid {
                line["dash"] = json!("dash");
            }
            left.push(line);
            row["established"] = json!(solid);
            if let Some(m) = metrics {
                row["steady_state"] = json!(pid_r3(m.steady_state));
                row["peak"] = json!(pid_r3(m.peak));
                row["overshoot_pct"] = json!(pid_r1(m.overshoot_pct));
                row["rise_time_ms"] = pid_opt(m.rise_time_ms, pid_r1);
                row["settling_time_ms"] = pid_opt(m.settling_time_ms, pid_r1);
                row["spread"] = pid_opt(m.spread, pid_r3);
            }
        } else {
            let phases = pid_unwrap(response.bands.iter().map(PidBand::phase_deg));
            let mut x = Vec::new();
            let mut gain = Vec::new();
            let mut phase = Vec::new();
            // Only the measured run is drawn. A band inside it that is not a measurement is a gap.
            let first = response.bands.iter().position(PidBand::ok);
            let last = response.bands.iter().rposition(PidBand::ok);
            let (Some(first), Some(last)) = (first, last) else {
                missing.push(json!({ "axis": name, "reason": "fewer than two frequencies are measured in this interval." }));
                continue;
            };
            for (band, deg) in response.bands.iter().zip(phases.iter()).skip(first).take(last + 1 - first) {
                x.push(json!(pid_r3(band.hz)));
                if band.ok() {
                    gain.push(json!(pid_r1(band.gain_db())));
                    phase.push(json!(pid_r1(*deg)));
                    hz_span = (hz_span.0.min(band.hz), hz_span.1.max(band.hz));
                    phase_span = (phase_span.0.min(*deg), phase_span.1.max(*deg));
                } else {
                    gain.push(Value::Null);
                    phase.push(Value::Null);
                }
            }
            if gain.iter().filter(|v| !v.is_null()).count() < 2 {
                missing.push(json!({ "axis": name, "reason": "fewer than two frequencies are measured in this interval." }));
                continue;
            }
            let closed = pid_closed_loop(&response.bands);
            // The legend carries the resonance, when the gain rises above its low-frequency
            // level, and the bandwidth.
            let mut label = name.to_string();
            if let (Some(peak), Some(hz), Some(low)) = (closed.peak_gain_db, closed.peak_hz, closed.low_gain_db) {
                if peak > low + 0.5 {
                    label.push_str(&format!(" · peak {peak:+.1} dB at {hz:.1} Hz"));
                }
            }
            if let Some(hz) = closed.bandwidth_hz {
                label.push_str(&format!(" · −3 dB at {hz:.1} Hz"));
            }
            left.push(json!({ "name": label, "x": x, "y": gain, "hue": index }));
            right.push(json!({ "name": format!("{name} phase"), "x": x, "y": phase, "hue": index, "unlisted": true }));
            row["low_gain_db"] = pid_opt(closed.low_gain_db, pid_r1);
            row["bandwidth_hz"] = pid_opt(closed.bandwidth_hz, pid_r1);
            row["peak_gain_db"] = pid_opt(closed.peak_gain_db, pid_r1);
            row["peak_hz"] = pid_opt(closed.peak_hz, pid_r1);
        }
        drawn.push(row);
    }
    if drawn.is_empty() {
        return json!({
            "ok": false,
            "error": "this interval holds no measured response, so no chart is drawn.",
            "missing": missing,
            "note": "Each reason in missing is about what the log holds. It is not a finding about the tune.",
        });
    }
    let asked = spec.get("title").and_then(Value::as_str).unwrap_or("").trim();
    let (chart, note) = if kind == "step" {
        let mut lines = vec![
            json!({ "name": "target −10 %", "x": [0.0, x_end], "y": [0.9, 0.9], "hue": 2, "quiet": true }),
            json!({ "name": "target +10 %", "x": [0.0, x_end], "y": [1.1, 1.1], "hue": 2, "quiet": true, "fill": true }),
        ];
        lines.append(&mut under);
        lines.push(json!({ "name": "target", "x": [0.0, x_end], "y": [1.0, 1.0], "hue": 2, "dash": "dot", "faint": true }));
        lines.append(&mut left);
        let left = lines;
        let title = if asked.is_empty() { "rate step response".to_string() } else { asked.to_string() };
        (json!({
            "title": title,
            "x_label": "ms",
            "axes": [{ "label": "response to a unit step", "lines": left }],
        }), concat!(
            "The chart is drawn under the reply. ",
            "x is milliseconds after a unit step of the rate target. 1, the dotted line, is the target, and the grey band is 0.9 to 1.1, the band settling_time_ms uses. ",
            "Each line is estimated from the whole interval, not one manoeuvre. ",
            "The legend of each axis carries its overshoot and its rise time. ",
            "The shaded band around a line is the standard error of the curve, from leaving out one block of the flight at a time; a line without one had too few windows for it. ",
            "A dashed line has established false: its band is wide or it ends far from the target, and its overshoot is not a finding about the tune. ",
            "measured_to_hz is how high the estimate is a measurement; detail faster than that is not measured. ",
            "An axis in missing was not drawn, with the reason. That reason is about what the log holds, not about the tune. ",
            "The samples themselves are not in this text.",
        ))
    } else {
        let title = if asked.is_empty() { "rate loop frequency response".to_string() } else { asked.to_string() };
        let ends = [pid_r3(hz_span.0), pid_r3(hz_span.1)];
        let mut lines = vec![
            json!({ "name": "−3 dB", "x": ends, "y": [-3.0, -3.0], "hue": 2, "quiet": true }),
            json!({ "name": "+3 dB", "x": ends, "y": [3.0, 3.0], "hue": 2, "quiet": true, "fill": true }),
            json!({ "name": "target", "x": ends, "y": [0.0, 0.0], "hue": 2, "dash": "dot", "faint": true }),
        ];
        lines.append(&mut left);
        let phase_low = (phase_span.0 / 45.0).floor() * 45.0;
        let phase_high = ((phase_span.1 / 45.0).ceil() * 45.0).max(0.0);
        (json!({
            "title": title,
            "x_label": "Hz",
            "x_log": true,
            "stack": true,
            "axes": [
                { "label": "gain, dB", "lines": lines },
                { "label": "phase, °", "lines": right, "range": [phase_low, phase_high], "dtick": 45 },
            ],
        }), concat!(
            "The chart is drawn under the reply. ",
            "It is the closed loop, actual over target, in two panels over one frequency axis in Hz on a log scale: gain in dB above, phase in degrees below, one colour per axis. ",
            "0 dB, the dotted line, is actual equal to target, and the grey band is −3 to +3 dB. ",
            "The legend of each axis carries its resonance, peak_gain_db at peak_hz, when the gain rises above low_gain_db, and bandwidth_hz, where the gain falls 3 dB below low_gain_db. ",
            "A line ends where the measurement ends. ",
            "A gap in a line is a band that is not a measurement. ",
            "This is not the open loop: a phase margin or a gain margin is not read off this chart. ",
            "An axis in missing was not drawn, with the reason. That reason is about what the log holds, not about the tune. ",
            "The samples themselves are not in this text.",
        ))
    };
    let mut out = json!({
        "ok": true,
        "kind": kind,
        "title": chart["title"],
        "chart": chart,
        "axes": drawn,
        "missing": missing,
        "note": note,
    });
    if let Some(slug) = chart_slug(spec) {
        out["slug"] = json!(slug);
        out["chart"]["slug"] = json!(slug);
    }
    out
}
