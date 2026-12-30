// The gains PIDReview proposes, calculated from the measured response instead of a fixed percentage.
//
// The log gives the closed loop T from target to actual, and the parameters give the controller: C on the error,
// F on the target. With the vehicle G, T = (C+F)G / (1+CG). Other gains C' on the same vehicle then give
// T' = (C'+F)T / (C+F+(C'-C)T), so the step response with them is calculated at every frequency that was measured,
// and G is never needed by itself. With the gains unchanged T' is T, exactly.

type Complex = (f64, f64);

fn c_add(a: Complex, b: Complex) -> Complex {
    (a.0 + b.0, a.1 + b.1)
}

fn c_mul(a: Complex, b: Complex) -> Complex {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn c_div(a: Complex, b: Complex) -> Complex {
    let d = (b.0 * b.0 + b.1 * b.1).max(1e-18);
    ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}

/// The gains of one rate loop, as ArduPilot's AC_PID applies them.
#[derive(Clone, Copy, Debug)]
struct PidGains {
    p: f64,
    i: f64,
    d: f64,
    ff: f64,
    d_ff: f64,
    /// The D filter in Hz, 0 for none.
    d_filter_hz: f64,
}

impl PidGains {
    /// The controller on the error at one frequency.
    fn on_error(&self, hz: f64) -> Complex {
        let w = 2.0 * std::f64::consts::PI * hz;
        // D j w / (1 + j f/fd), and I / j w.
        let lag = if self.d_filter_hz > 0.0 { hz / self.d_filter_hz } else { 0.0 };
        let d = c_div((0.0, self.d * w), (1.0, lag));
        (self.p + d.0, d.1 - self.i / w)
    }

    /// The feed-forward on the target at one frequency.
    fn on_target(&self, hz: f64) -> Complex {
        (self.ff, self.d_ff * 2.0 * std::f64::consts::PI * hz)
    }
}

/// How far one step takes a gain. The estimate ends at the highest measured frequency, so a step stays small
/// enough for the next log to measure the same loop again.
const PID_STEP_CUT: f64 = 0.30;
const PID_STEP_RAISE: f64 = 0.20;
/// The damping a lowered gain aims at: inside the fair zone, not on its edge.
const PID_AIM_DAMPING: f64 = 0.5;

/// The step response with other gains, from the measured one. `target_filter_hz` is set when the target in the log
/// is the one before the loop's target filter (RATE): that filter is not in the loop.
fn pid_predict(response: &PidResponse, now: &PidGains, then: &PidGains, target_filter_hz: Option<f64>) -> Option<PidStepMetrics> {
    let step = response.step.as_ref()?;
    let moved: Vec<Complex> = response.transfer.iter().enumerate().map(|(k, &t)| {
        if k == 0 || response.weights[k] <= 0.0 {
            return t;
        }
        let hz = k as f64 * response.fs / response.n as f64;
        let filter = (1.0, target_filter_hz.map_or(0.0, |f| hz / f));
        let t = c_mul(t, filter);
        let (c, c_new, f) = (now.on_error(hz), then.on_error(hz), now.on_target(hz));
        let change = (c_new.0 - c.0, c_new.1 - c.1);
        let closed = c_div(c_mul(c_add(c_new, f), t), c_add(c_add(c, f), c_mul(change, t)));
        c_div(closed, filter)
    }).collect();
    let mean = pid_step_curve(&pid_impulse(&moved, &response.weights, response.n), step.mean.len());
    pid_step_metrics(&PidStep { dt: step.dt, mean, band: None })
}

/// A change of gains and the response it is calculated to give.
struct PidAdvice {
    /// P, I or D with its new value; a gain that stays is not here.
    changes: Vec<(&'static str, f64)>,
    overshoot_pct: f64,
    rise_time_ms: Option<f64>,
    /// The calculated response is where the change aims. False: the step limit ended it before.
    reaches: bool,
}

/// Three significant digits: no gain is known better than that.
fn pid_round_gain(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let scale = 10f64.powi(2 - v.abs().log10().floor() as i32);
    (v * scale).round() / scale
}

/// The smallest cut of P and D that gives a swinging loop its damping back, by calculation. Where no cut within
/// one step does, the one that comes closest. None when lower gains do not make the response better.
fn pid_damp(response: &PidResponse, now: &PidGains, target_filter_hz: Option<f64>, measured_pct: f64) -> Option<PidAdvice> {
    let aim = overshoot(PID_AIM_DAMPING) * 100.0;
    let steps = 0..=6usize;
    let factor = |n: usize| 1.0 - PID_STEP_CUT * n as f64 / 6.0;
    let mut tried: Vec<(f64, f64, f64, PidStepMetrics)> = Vec::new();
    for p in steps.clone() {
        for d in steps.clone() {
            if (p == 0 && d == 0) || (p > 0 && now.p == 0.0) || (d > 0 && now.d == 0.0) {
                continue;
            }
            let (kp, kd) = (factor(p), factor(d));
            let then = PidGains { p: pid_round_gain(now.p * kp), d: pid_round_gain(now.d * kd), ..*now };
            if let Some(metrics) = pid_predict(response, now, &then, target_filter_hz) {
                tried.push((-(kp.ln() + kd.ln()), then.p, then.d, metrics));
            }
        }
    }
    let lowest = tried.iter().map(|t| t.3.overshoot_pct).fold(f64::INFINITY, f64::min);
    let reaches = lowest <= aim;
    // A tenth of the overshoot is the least that is worth a flight, and more than the estimate's own error.
    if !reaches && lowest > measured_pct * 0.9 {
        return None;
    }
    let bar = if reaches { aim } else { lowest + 2.0 };
    let (_, p, d, metrics) = tried.into_iter().filter(|t| t.3.overshoot_pct <= bar).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let changes = [("P", now.p, p), ("D", now.d, d)].into_iter().filter(|(_, a, b)| a != b).map(|(name, _, to)| (name, to)).collect();
    Some(PidAdvice { changes, overshoot_pct: metrics.overshoot_pct, rise_time_ms: metrics.rise_time_ms, reaches })
}

/// The largest common raise of P, I and D that keeps a slow loop in the good zone, by calculation.
fn pid_quicken(response: &PidResponse, now: &PidGains, target_filter_hz: Option<f64>) -> Option<PidAdvice> {
    let limit = overshoot(ZONE_GOOD / 100.0) * 100.0;
    (1..=4usize).rev().find_map(|n| {
        let k = 1.0 + PID_STEP_RAISE * n as f64 / 4.0;
        let then = PidGains { p: pid_round_gain(now.p * k), i: pid_round_gain(now.i * k), d: pid_round_gain(now.d * k), ..*now };
        let metrics = pid_predict(response, now, &then, target_filter_hz)?;
        let changes = [("P", now.p, then.p), ("I", now.i, then.i), ("D", now.d, then.d)].into_iter().filter(|(_, a, b)| a != b).map(|(name, _, to)| (name, to)).collect();
        (metrics.overshoot_pct <= limit).then_some(PidAdvice { changes, overshoot_pct: metrics.overshoot_pct, rise_time_ms: metrics.rise_time_ms, reaches: true })
    })
}

/// A steady oscillation of the tracking error: one narrow line of its spectrum.
#[derive(Clone, Copy, Debug)]
struct PidLine {
    start_us: u64,
    end_us: u64,
    hz: f64,
    /// Peak to peak, in deg/s.
    swing: f64,
    /// How far the line stands over the spectrum on both sides of it.
    over_db: f64,
}

/// Windows that are averaged to look for a line: about six seconds.
const PID_LINE_WINDOWS: usize = 8;
/// A line stands this far over its own surroundings. Noise alone, filtered as a gyro is, gave up to 17 dB in five
/// minutes at 100 Hz and up to 9 dB at 400 Hz; oscillations in flight logs give 25 to 50 dB.
const PID_LINE_DB: f64 = 20.0;
/// The least swing that is reported, peak to peak in deg/s.
const PID_LINE_SWING: f64 = 8.0;
/// Below this the error is the motion the stick and the outer loops asked for.
const PID_LINE_MIN_HZ: f64 = 8.0;
const PID_LINE_MAX_HZ: f64 = 65.0;

/// The steadiest oscillation of the error of one rate loop. Noise crosses zero at a regular pace too, so a count of
/// crossings does not tell the two apart; a narrow line in the spectrum does. `skip` is the time of System ID
/// runs: there the line is the test signal.
fn pid_oscillation(samples: &[(u64, f64, f64)], skip: &[(u64, u64)]) -> Option<PidLine> {
    let dt = pid_median_dt(samples)?;
    let fs = 1.0 / dt;
    if fs < 40.0 {
        return None;
    }
    let mut n = next_pow2((fs * 0.9) as usize).max(32);
    let windows = |n: usize| -> Vec<(u64, u64, Vec<f64>)> {
        let hann: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect();
        let mut out = Vec::new();
        let mut from = 0usize;
        while from + n <= samples.len() {
            let rows = &samples[from..from + n];
            if let Some(i) = rows.windows(2).rposition(|w| w[1].0.saturating_sub(w[0].0) as f64 / 1e6 > dt * 5.0) {
                from += i + 1;
                continue;
            }
            let (start, end) = (rows[0].0, rows[n - 1].0);
            from += n / 2;
            if skip.iter().any(|&(a, b)| start <= b && end >= a) {
                continue;
            }
            let mean = rows.iter().map(|r| r.2 - r.1).sum::<f64>() / n as f64;
            let mut re: Vec<f64> = rows.iter().zip(&hann).map(|(r, w)| (r.2 - r.1 - mean) * w).collect();
            let mut im = vec![0.0; n];
            fft(&mut re, &mut im, false);
            // The bins of a sine's Hann lobe add up to its mean square.
            let scale = 2.0 / (0.375 * (n * n) as f64);
            out.push((start, end, (0..=n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]) * scale).collect()));
        }
        out
    };
    let mut rows = windows(n);
    // A log with breaks holds only short stretches.
    if rows.len() < PID_LINE_WINDOWS {
        n /= 2;
        rows = windows(n);
    }
    if rows.len() < PID_LINE_WINDOWS {
        return None;
    }
    let hz = |k: f64| k * fs / n as f64;
    let top = PID_LINE_MAX_HZ.min(fs * 0.45);
    let line_at = |group: &[(u64, u64, Vec<f64>)]| -> Option<PidLine> {
        let power: Vec<f64> = (0..=n / 2).map(|k| group.iter().map(|w| w.2[k]).sum::<f64>() / group.len() as f64).collect();
        let db: Vec<f64> = power.iter().map(|p| 10.0 * (p + 1e-12).log10()).collect();
        let mut best: Option<PidLine> = None;
        for k in 2..n / 2 - 1 {
            let at = hz(k as f64);
            if at < PID_LINE_MIN_HZ || at > top || power[k] < power[k - 1] || power[k] < power[k + 1] {
                continue;
            }
            let swing = 2.0 * (2.0 * power[k - 1..=k + 1].iter().sum::<f64>()).sqrt();
            if swing < PID_LINE_SWING {
                continue;
            }
            // The level under the line: a straight line through both sides, so a sloping spectrum is not a peak.
            let sides: Vec<(f64, f64)> = (1..=n / 2).filter(|&j| {
                let f = hz(j as f64) / at;
                (0.5..=0.8).contains(&f) || (1.25..=2.0).contains(&f) && hz(j as f64) <= fs * 0.48
            }).map(|j| (hz(j as f64).ln(), db[j])).collect();
            if sides.len() < 4 {
                continue;
            }
            let count = sides.len() as f64;
            let (mx, my) = (sides.iter().map(|s| s.0).sum::<f64>() / count, sides.iter().map(|s| s.1).sum::<f64>() / count);
            let sxx: f64 = sides.iter().map(|s| (s.0 - mx).powi(2)).sum();
            let slope = if sxx > 1e-12 { sides.iter().map(|s| (s.0 - mx) * (s.1 - my)).sum::<f64>() / sxx } else { 0.0 };
            let over_db = db[k] - (my + slope * (at.ln() - mx));
            if over_db < PID_LINE_DB || best.is_some_and(|b| b.over_db >= over_db) {
                continue;
            }
            // The top of the parabola through the three bins.
            let bend = db[k - 1] - 2.0 * db[k] + db[k + 1];
            let shift = if bend < -1e-9 { (0.5 * (db[k - 1] - db[k + 1]) / bend).clamp(-0.5, 0.5) } else { 0.0 };
            best = Some(PidLine { start_us: group[0].0, end_us: group[group.len() - 1].1, hz: hz(k as f64 + shift), swing, over_db });
        }
        best
    };
    let found: Vec<Option<PidLine>> = rows.windows(PID_LINE_WINDOWS).map(line_at).collect();
    let (at, mut line) = found.iter().enumerate().filter_map(|(i, l)| Some((i, (*l)?))).max_by(|a, b| a.1.over_db.total_cmp(&b.1.over_db))?;
    // It lasts as long as the groups around it show the same line.
    let same = |l: &&Option<PidLine>| l.is_some_and(|l| (l.hz / line.hz - 1.0).abs() <= 0.1);
    let (before, after) = (found[..at].iter().rev().take_while(same).count(), found[at + 1..].iter().take_while(same).count());
    line.start_us = rows[at - before].0;
    line.end_us = rows[at + after + PID_LINE_WINDOWS - 1].1;
    Some(line)
}
