// FilterReview: Gyro noise analysis, harmonic notch parameter optimization and virtual filter simulation.

/// Computes the complex frequency response H(f) of a digital biquad notch filter,
/// exactly matching ArduPilot WebTools FilterReview.js and ArduPilot HarmonicNotchFilter.
#[cfg(test)]
pub fn notch_response(f0: f64, bw: f64, fs: f64, f: f64) -> (f64, f64) {
    notch_response_att(f0, bw, 40.0, fs, f)
}

/// The same notch with its depth set by `att_db` (INS_HNTCH_ATT): A = 10^(-att/40).
pub fn notch_response_att(f0: f64, bw: f64, att_db: f64, fs: f64, f: f64) -> (f64, f64) {
    if fs <= 0.0 || f0 <= 0.0 || bw <= 0.0 || f0 <= 0.5 * bw || f0 >= 0.5 * fs {
        return (1.0, 0.0);
    }
    let pi = std::f64::consts::PI;
    let octaves = (f0 / (f0 - bw * 0.5)).log2() * 2.0;
    let pow2 = 2.0f64.powf(octaves);
    let q = (pow2.sqrt() / (pow2 - 1.0)).clamp(0.1, 100.0);

    // Attenuation: -40 dB -> A = 10^(-40/40) = 0.1
    let a = 10f64.powf(-att_db / 40.0);
    let a_sq = a * a;

    let omega0 = 2.0 * pi * f0 / fs;
    let alpha = omega0.sin() / (2.0 * q);

    let b0 = 1.0 + alpha * a_sq;
    let b1 = -2.0 * omega0.cos();
    let b2 = 1.0 - alpha * a_sq;
    let a0 = 1.0 + alpha;
    let a1 = b1;
    let a2 = 1.0 - alpha;

    let w = 2.0 * pi * f / fs;
    let cos_w = w.cos();
    let sin_w = w.sin();
    let cos_2w = (2.0 * w).cos();
    let sin_2w = (2.0 * w).sin();

    let num_re = b0 + b1 * cos_w + b2 * cos_2w;
    let num_im = -b1 * sin_w - b2 * sin_2w;

    let den_re = a0 + a1 * cos_w + a2 * cos_2w;
    let den_im = -a1 * sin_w - a2 * sin_2w;

    let den_mag2 = den_re * den_re + den_im * den_im;
    if den_mag2 < 1e-12 {
        return (0.0, 0.0);
    }

    let h_re = (num_re * den_re + num_im * den_im) / den_mag2;
    let h_im = (num_im * den_re - num_re * den_im) / den_mag2;
    let gain = (h_re * h_re + h_im * h_im).sqrt();
    let phase = h_im.atan2(h_re);
    (gain, phase)
}

/// Computes the frequency response of a 2nd order Butterworth Low-Pass Filter,
/// matching ArduPilot DigitalBiquadFilter in WebTools FilterReview.js.
pub fn lpf_response(cutoff_hz: f64, fs: f64, f: f64) -> (f64, f64) {
    if fs <= 0.0 || cutoff_hz <= 0.0 || cutoff_hz >= fs * 0.5 {
        return (1.0, 0.0);
    }
    let pi = std::f64::consts::PI;
    let fr = fs / cutoff_hz;
    let ohm = (pi / fr).tan();
    let c = 1.0 + 2.0 * (pi / 4.0).cos() * ohm + ohm * ohm;

    let b0 = (ohm * ohm) / c;
    let b1 = 2.0 * b0;
    let b2 = b0;
    let a1 = 2.0 * (ohm * ohm - 1.0) / c;
    let a2 = (1.0 - 2.0 * (pi / 4.0).cos() * ohm + ohm * ohm) / c;

    let w = 2.0 * pi * f / fs;
    let cos_w = w.cos();
    let sin_w = w.sin();
    let cos_2w = (2.0 * w).cos();
    let sin_2w = (2.0 * w).sin();

    let num_re = b0 + b1 * cos_w + b2 * cos_2w;
    let num_im = -b1 * sin_w - b2 * sin_2w;

    let den_re = 1.0 + a1 * cos_w + a2 * cos_2w;
    let den_im = -a1 * sin_w - a2 * sin_2w;

    let den_mag2 = den_re * den_re + den_im * den_im;
    if den_mag2 < 1e-12 {
        return (0.0, 0.0);
    }

    let h_re = (num_re * den_re + num_im * den_im) / den_mag2;
    let h_im = (num_im * den_re - num_re * den_im) / den_mag2;
    let gain = (h_re * h_re + h_im * h_im).sqrt();
    let phase = h_im.atan2(h_re);
    (gain, phase)
}

/// Simulated harmonic notch filter performance.
#[derive(Clone, Debug)]
pub struct FilterSimResult {
    pub noise_attenuation_db: f64,
    pub phase_delay_at_30hz_ms: f64,
}

/// Main entry point for log_filter_review calculation from log bytes. It reads the time in flight: a motor that idles on
/// the ground has another frequency, and its noise is not what the filters face.
pub fn filter_review_bytes(
    bytes: &[u8],
    start_us: Option<u64>,
    end_us: Option<u64>,
) -> Value {
    let formats = parse_formats(bytes);
    if formats.is_empty() {
        return json!({ "ok": false, "error": "No message format headers found in log" });
    }

    let mut parms: BTreeMap<String, f64> = BTreeMap::new();
    let mut ftn_freqs = Vec::new();
    let mut throttles = Vec::new();
    let mut motor_rpm: BTreeMap<u64, Vec<(u64, f64)>> = BTreeMap::new();
    // FTNS per notch: I is the notch number from 0
    let mut tracked_by: BTreeMap<u64, Vec<(u64, f64)>> = BTreeMap::new();
    let mut first_tho_us = 0u64;
    let mut last_tho_us = 0u64;

    let flight = flight_time(bytes, &formats);
    let judged = |us: u64| {
        flight.as_ref().is_none_or(|spans| spans.iter().any(|(from, to)| (*from..=*to).contains(&us)))
            && start_us.is_none_or(|s| us >= s) && end_us.is_none_or(|e| us <= e)
    };

    let mut incomplete = false;
    walk_only(bytes, &formats, &["PARM", "FTN1", "CTUN", "THR", "ESC", "FTNS"], |fmt, _, values| {
        // Parameters are written at the start of the log, before any interval.
        if fmt.name == "PARM" {
            if let (Some(name), Some(val)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                if name.starts_with("INS_HNTC") || name.starts_with("INS_GYRO_FILTER") || name == "RLL2SRV_TCONST" || name == "Q_ENABLE" || name == "ATC_STR_RAT_P" {
                    parms.insert(name, val);
                }
            }
            return;
        }
        let Some(us) = time_us(fmt, values) else { return };
        if !judged(us) {
            return;
        }

        if fmt.name == "FTN1" {
            if let Some(freq) = field_f64(fmt, values, "PkAvg")
                .or_else(|| field_f64(fmt, values, "Freq"))
                .or_else(|| field_f64(fmt, values, "NF"))
            {
                if freq > 30.0 && freq < 600.0 {
                    ftn_freqs.push(freq);
                }
            }
        } else if fmt.name == "CTUN" || fmt.name == "THR" {
            // A rover's throttle notch follows the size of the throttle, forward or reverse (AP_Vehicle::update_throttle_notch).
            let tho = if fmt.name == "THR" { field_f64(fmt, values, "ThrOut").map(|v| v.abs() / 100.0) } else { throttle_out(fmt, values) };
            if let Some(tho) = tho {
                if tho > 0.05 && tho < 0.95 {
                    if first_tho_us == 0 {
                        first_tho_us = us;
                    }
                    last_tho_us = us;
                    throttles.push((us, tho));
                }
            }
        } else if fmt.name == "ESC" {
            if let Some(rpm) = field_f64(fmt, values, "RPM") {
                if rpm > 500.0 {
                    let motor = field_u64(fmt, values, "Instance").unwrap_or(0);
                    motor_rpm.entry(motor).or_default().push((us, rpm));
                }
            }
        } else if fmt.name == "FTNS" {
            if let Some(nf) = field_f64(fmt, values, "NF") {
                if nf > 0.0 {
                    tracked_by.entry(field_u64(fmt, values, "I").unwrap_or(0)).or_default().push((us, nf));
                }
            }
        }
    }, &mut incomplete);

    // If batch gyro sampling is present, run gyro_batch_fft to get exact spectral envelope
    let scan = scan_gyro_in(bytes, &judged);
    let views = classify_captures(&scan.groups, &scan.parms, &scan.source);
    // Raw GYR logged after the filters only: the noise the filters face is not in the log, so nothing to simulate.
    if views.first().is_some_and(|view| view["capture"].as_str() == Some("post-filter")) {
        return json!({
            "ok": false,
            "source": source_text(&scan.source, &views),
            "error": "The log holds the gyro after the filters only (INS_RAW_LOG_OPT bit 2 without bit 3). The noise before the filters is not in it, so the filters cannot be simulated or proposed. INS_RAW_LOG_OPT bit 3 logs each gyro before and after the filters; param_doc says what each bit does on this firmware. The log_signal fft of GYR still shows what reached the controller.",
        });
    }

    let median = |values: &mut Vec<f64>| -> Option<f64> {
        if values.is_empty() {
            return None;
        }
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        Some(values[values.len() / 2])
    };
    // Only the gyro before the filters shows the noise they face. RATE and IMU hold the gyro after them, and FTN1 holds
    // the frequency of one peak without its level: neither can be filtered again, so there is nothing to simulate.
    let Some(primary) = views.first() else {
        if scan.source.kind != "" {
            return json!({
                "ok": false,
                "error": "No gyro records in flight: the gyro batches or raw IMU (GYR) of this log are from the ground, or outside start_us..end_us. Motors that idle on the ground have another frequency and level than in flight.",
            });
        }
        let mut out = json!({
            "ok": false,
            "error": "No gyro vibration data in this log: no gyro batches (ISBH, ISBD) or raw IMU (GYR). RATE and IMU hold the gyro after the filters, so the noise before them cannot be read from it. Gyro batch logging is set by INS_LOG_BAT_MASK and INS_LOG_BAT_OPT, raw IMU logging by INS_RAW_LOG_OPT; param_doc says what each does on this firmware."
        });
        if let Some(hz) = median(&mut ftn_freqs) {
            out["in_flight_fft_peak_hz"] = json!((hz * 10.0).round() / 10.0);
        }
        return out;
    };
    let sample_hz = primary["sample_hz"].as_f64().unwrap_or(1000.0);
    let detected_peak_hz = primary["fundamental_hz"].as_f64().unwrap_or(0.0);
    let bin_hz = primary["resolution_hz"].as_f64().unwrap_or(1.0);
    let spectrum: Vec<(f64, f64)> = primary["envelope"].as_array().into_iter().flatten().enumerate()
        .filter_map(|(idx, val)| Some((idx as f64 * bin_hz, val.as_f64()?)))
        .collect();

    // The hover throttle if available; for a rover the usual throttle while it drives.
    let rover = parms.contains_key("ATC_STR_RAT_P");
    let hover_tho = if throttles.is_empty() {
        0.30
    } else {
        let mut sorted_tho: Vec<f64> = throttles.iter().map(|t| t.1).collect();
        sorted_tho.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        sorted_tho[sorted_tho.len() / 2]
    };

    let (fundamental_amp, resolution) = spectrum_peak(&spectrum, detected_peak_hz);
    let post_view = views.iter().find(|view| view["capture"].as_str() == Some("post-filter")).cloned();
    let tracked = tracked_by.get(&0).cloned().unwrap_or_default();
    let tracked_hz = median(&mut tracked.iter().map(|(_, hz)| *hz).collect());

    let get = |name: &str, default: f64| parms.get(name).copied().unwrap_or(default);
    let lpf = get("INS_GYRO_FILTER", 20.0);
    let cur = notch_plan(&parms, NOTCH_PREFIXES[0], lpf);
    // The second to fourth notches stay as they are on the vehicle: the proposal changes the first only.
    let others: Vec<(&str, NotchPlan, Vec<(u64, f64)>)> = NOTCH_PREFIXES.iter().enumerate().skip(1)
        .map(|(i, prefix)| (*prefix, notch_plan(&parms, prefix, lpf), tracked_by.get(&(i as u64)).cloned().unwrap_or_default()))
        .filter(|(_, plan, _)| plan.enable)
        .collect();

    let motor_hz: Vec<f64> = motor_rpm.values().filter_map(|rows| median(&mut rows.iter().map(|(_, rpm)| *rpm).collect())).map(|rpm| rpm / 60.0).collect();
    let hover = (!throttles.is_empty()).then_some(hover_tho);
    // Where the notch sits in flight, as AP_Vehicle::update_dynamic_notch puts it.
    let base_hz = notch_base(&cur, tracked_hz, hover, detected_peak_hz, &motor_hz);
    let cur_centres = notch_centres(&cur, base_hz, &motor_hz, sample_hz);
    // The other notches where they sat over the log, for the delay and the harmonics they cover.
    let other_centres: Vec<NotchAt> = others.iter().flat_map(|(_, plan, rows)| {
        let at = median(&mut rows.iter().map(|(_, hz)| *hz).collect());
        let base = notch_base(plan, at, hover, detected_peak_hz, &motor_hz);
        notch_centres(plan, base, &motor_hz, sample_hz)
    }).collect();
    let other_delay_ms = {
        let phase: f64 = other_centres.iter().map(|at| at.response(sample_hz, 30.0).1).sum();
        (-phase / (2.0 * std::f64::consts::PI * 30.0) * 1000.0).max(0.0)
    };
    // The batches the simulation runs on: each pre-filter batch with the notches where they were then.
    let other_tracks: Vec<(NotchPlan, Vec<(u64, f64)>)> = others.iter().map(|(_, plan, rows)| (plan.clone(), rows.clone())).collect();
    let batches = BatchSet::new(&scan, views.first(), &spectrum, sample_hz, &tracked, &motor_rpm, &other_tracks);
    let spread_hz = if motor_hz.len() >= 2 {
        motor_hz.iter().copied().fold(f64::MIN, f64::max) - motor_hz.iter().copied().fold(f64::MAX, f64::min)
    } else {
        0.0
    };

    // Each harmonic of the motor line: its level against the fundamental and whether a notch covers it.
    let nyquist = sample_hz * 0.5;
    let mut harmonics = Vec::new();
    for n in 1..=6u32 {
        let hz = detected_peak_hz * n as f64;
        if detected_peak_hz <= 0.0 || hz >= nyquist * 0.9 {
            break;
        }
        // A narrow window: the line itself, not the broadband noise around it.
        let (amp, _) = spectrum_peak_near(&spectrum, hz, (hz * 0.04).max(resolution * 2.0));
        let level = if amp <= 0.0 || fundamental_amp <= 0.0 { -120.0 } else { 20.0 * (amp / fundamental_amp).log10() };
        // Covered when some notch stands on the line, within half its bandwidth. It can be another harmonic of the notch:
        // the second one of a notch at 45 Hz covers a motor line at 88 Hz.
        let covered = cur_centres.iter().chain(&other_centres).any(|at| (at.hz - hz).abs() <= (at.bw * 0.5).max(resolution * 2.0));
        harmonics.push(json!({ "n": n, "hz": (hz * 10.0).round() / 10.0, "level_db": (level * 10.0).round() / 10.0, "notched": covered }));
    }

    // Proposal: of the settings that leave no more noise after the filters than now, the one with the least delay at
    // 30 Hz (fewest notches on a tie), when that takes off real delay. It may move the notch to the motor line, add
    // notches on loud harmonics, use Multi-Source (ESC RPM only), and raise the gyro low-pass.
    // A notch beside the line takes off some broadband noise there. Moving it to the line gives that back, so a move
    // alone may leave a little more; the low-pass is raised only up to the noise of now.
    let cur_left = batches.after_notches(&cur, base_hz, &motor_hz);
    let cur_noise = batches.residual(&cur_left, cur.lpf);
    let cur_delay = plan_result(&cur, &cur_centres, sample_hz, &spectrum).phase_delay_at_30hz_ms + other_delay_ms;
    let hover_ref = ((hover_tho * 100.0).round() / 100.0).max(0.1);
    // The motor line itself: by ESC RPM when that is there, else the peak of the spectrum.
    let line_hz = if motor_hz.is_empty() { detected_peak_hz } else { motor_hz.iter().sum::<f64>() / motor_hz.len() as f64 };
    // The line a notch of this mode follows: the in-flight FFT and an RPM sensor follow the frequency they measured, and
    // the FFT can sit on the second harmonic of the motors, where the propeller blades are louder than the turn.
    let measured_hz = tracked_hz.filter(|_| cur.enable && cur.reference > 0.0);
    let followed = |mode: u32| match mode {
        3 => line_hz,
        2 | 4 | 5 if cur.mode == mode => measured_hz.unwrap_or(detected_peak_hz),
        _ => detected_peak_hz,
    };
    // FREQ and BW of a notch half as wide as the line's frequency when it stands on the line. FREQ is also the lowest
    // frequency the notch goes to, so a notch that follows a measured frequency has it at half the line.
    let place = |plan: &mut NotchPlan| {
        let line = followed(plan.mode);
        plan.freq = if plan.mode > 1 { (line * 0.5).round() } else { line.round() };
        plan.bw = ((line * 0.5).max(20.0) * plan.freq / line).round();
    };
    let mut starts: Vec<NotchPlan> = Vec::new();
    if cur.enable {
        starts.push(cur.clone());
    }
    // A line under 30 Hz is not a motor in flight, and a notch there takes the control signal with it.
    if detected_peak_hz > 30.0 && line_hz > 30.0 {
        let mut moved = NotchPlan { enable: true, moved: true, ..cur.clone() };
        // A fixed wing without VTOL motors has no motor throttle, so a throttle notch does not follow it
        // (AP_Vehicle::update_throttle_notch): there the notch is static without ESC RPM.
        let has_vtol = parms.get("Q_ENABLE").is_some_and(|v| *v != 0.0);
        let fixed_wing = parms.contains_key("RLL2SRV_TCONST") && !has_vtol;
        if !cur.enable {
            moved.mode = if !motor_hz.is_empty() { 3 } else if fixed_wing || (rover && throttles.is_empty()) { 0 } else { 1 };
            moved.att = 40.0;
            moved.hmncs = 1;
            moved.opts = 0;
            place(&mut moved);
            moved.reference = if moved.mode == 1 { hover_ref } else { 1.0 };
            starts.push(moved);
        } else if cur.mode > 1 && (cur.reference <= 0.0 || cur.freq > followed(cur.mode)) {
            // REF 0 holds a tracking notch at FREQ, and one with FREQ above the line cannot come down to it. REF 1
            // follows the measured frequency.
            if cur.reference <= 0.0 {
                moved.reference = 1.0;
                starts.push(moved.clone());
            }
            place(&mut moved);
            starts.push(moved);
        } else if cur.mode <= 1 && (base_hz - detected_peak_hz).abs() > resolution * 2.0 {
            // FREQ is the line at hover and REF the hover throttle, so the notch stands on the line at hover and
            // follows it with the throttle.
            place(&mut moved);
            if moved.mode == 1 {
                moved.reference = hover_ref;
            }
            starts.push(moved);
        }
    }
    let max_lpf = (sample_hz * 0.25).min(LPF_CEILING_HZ);
    let misplaced = cur.enable && harmonics.first().is_some_and(|line| line["notched"] == json!(false));
    let mut best: Option<(NotchPlan, f64, usize)> = None;
    for start in &starts {
        let start_hz = if start.moved { notch_base(start, None, hover, followed(start.mode), &motor_hz) } else { base_hz };
        // The harmonics count from where the notch sits: the fourth of the motor line is the second of a notch that
        // follows its second.
        let mut extra: Vec<u32> = Vec::new();
        for row in &harmonics {
            let (Some(n), Some(hz), Some(level)) = (row["n"].as_f64(), row["hz"].as_f64(), row["level_db"].as_f64()) else { continue };
            let n = if (start_hz - detected_peak_hz).abs() <= detected_peak_hz * 0.25 { n } else { (hz / start_hz.max(1.0)).round() };
            let on_line = (start_hz * n - hz).abs() <= hz * 0.25;
            if level >= HARMONIC_LOUD_DB && (1.0..=16.0).contains(&n) && on_line {
                let bit = 1u32 << (n as u32 - 1);
                if start.hmncs & bit == 0 && !extra.contains(&bit) && extra.len() < 4 {
                    extra.push(bit);
                }
            }
        }
        let multi_options: &[bool] = if start.mode == 3 && motor_hz.len() >= 2 { &[false, true] } else { &[false] };
        for subset in 0..(1u32 << extra.len()) {
            let mask = extra.iter().enumerate().filter(|(i, _)| subset & (1 << i) != 0).fold(start.hmncs, |mask, (_, bit)| mask | bit);
            for &multi in multi_options {
                let mut plan = start.clone();
                plan.hmncs = mask;
                plan.opts = if multi { start.opts | MULTI_SOURCE } else { start.opts & !MULTI_SOURCE };
                let centres = notch_centres(&plan, start_hz, &motor_hz, sample_hz);
                let left = batches.after_notches(&plan, start_hz, &motor_hz);
                let slack = if misplaced && plan.moved { MOVE_NOISE_SLACK } else { 1.0001 };
                if batches.residual(&left, plan.lpf) > cur_noise * slack {
                    continue;
                }
                // In steps of 5 Hz, and of 1 Hz below 40 Hz, where 5 Hz is more than a millisecond.
                for step in (5..=max_lpf as u32).filter(|hz| *hz as f64 > cur.lpf && (*hz < 40 || hz % 5 == 0)) {
                    if batches.residual(&left, step as f64) <= cur_noise {
                        plan.lpf = step as f64;
                    }
                }
                let delay = plan_result(&plan, &centres, sample_hz, &spectrum).phase_delay_at_30hz_ms + other_delay_ms;
                let better = best.as_ref().is_none_or(|(_, kept, notches)| delay < kept - 0.05 || ((delay - kept).abs() <= 0.05 && centres.len() < *notches));
                if better {
                    best = Some((plan, delay, centres.len()));
                }
            }
        }
    }
    let rec = best.filter(|(_, delay, _)| *delay < cur_delay - MIN_DELAY_GAIN_MS).map_or_else(|| cur.clone(), |(plan, ..)| plan);
    let rec_base = if rec.moved { notch_base(&rec, None, hover, followed(rec.mode), &motor_hz) } else { base_hz };
    let rec_centres = notch_centres(&rec, rec_base, &motor_hz, sample_hz);
    let rec_left = batches.after_notches(&rec, rec_base, &motor_hz);
    let cur_sim = FilterSimResult {
        noise_attenuation_db: batches.attenuation_db(&cur_left, cur.lpf),
        phase_delay_at_30hz_ms: (cur_delay * 10.0).round() / 10.0,
    };
    let rec_sim = FilterSimResult {
        noise_attenuation_db: batches.attenuation_db(&rec_left, rec.lpf),
        phase_delay_at_30hz_ms: ((plan_result(&rec, &rec_centres, sample_hz, &spectrum).phase_delay_at_30hz_ms + other_delay_ms) * 10.0).round() / 10.0,
    };

    // Every value of the recommended setting, the unchanged ones too: a measured result always
    // proposes, and an empty proposal is left for a log that could not be measured.
    let mut proposed = serde_json::Map::new();
    let mut needs_update = false;
    let mut put = |name: &str, now: f64, next: f64| {
        needs_update |= (now - next).abs() > 1e-6;
        proposed.insert(name.to_string(), json!(next));
    };
    put("INS_HNTCH_ENABLE", if cur.enable { 1.0 } else { 0.0 }, if rec.enable { 1.0 } else { 0.0 });
    put("INS_HNTCH_MODE", cur.mode as f64, rec.mode as f64);
    put("INS_HNTCH_FREQ", cur.freq, rec.freq);
    put("INS_HNTCH_BW", cur.bw, rec.bw);
    put("INS_HNTCH_HMNCS", cur.hmncs as f64, rec.hmncs as f64);
    put("INS_HNTCH_OPTS", cur.opts as f64, rec.opts as f64);
    put("INS_GYRO_FILTER", cur.lpf, rec.lpf);
    if rec.mode != 0 {
        put("INS_HNTCH_REF", cur.reference, rec.reference);
    }

    let measured = post_view.map(|view| json!({
        "attenuation_db": view["attenuation_db"],
        "harmonic_attenuation_db": view["harmonic_attenuation_db"],
    }));

    let source = source_text(&scan.source, &views);
    json!({
        "ok": true,
        "source": source,
        "hover_interval": {
            "start_us": first_tho_us,
            "end_us": last_tho_us
        },
        "sample_rate_hz": (sample_hz * 10.0).round() / 10.0,
        "primary_peak_hz": (detected_peak_hz * 10.0).round() / 10.0,
        "tracked_notch_hz": tracked_hz.map(|hz| (hz * 10.0).round() / 10.0),
        "motor_hz": motor_hz.iter().map(|hz| (hz * 10.0).round() / 10.0).collect::<Vec<_>>(),
        "motor_spread_hz": (spread_hz * 10.0).round() / 10.0,
        (if rover { "driving_throttle" } else { "estimated_hover_throttle" }): (!rover || !throttles.is_empty()).then(|| (hover_tho * 100.0).round() / 100.0),
        "harmonics": harmonics,
        "current_params": {
            "INS_HNTCH_ENABLE": cur.enable as u32,
            "INS_HNTCH_MODE": cur.mode,
            "INS_HNTCH_FREQ": cur.freq,
            "INS_HNTCH_BW": cur.bw,
            "INS_HNTCH_ATT": cur.att,
            "INS_HNTCH_HMNCS": cur.hmncs,
            "INS_HNTCH_OPTS": cur.opts,
            "INS_HNTCH_REF": cur.reference,
            "INS_GYRO_FILTER": cur.lpf
        },
        "other_notches": others.iter().map(|(prefix, plan, rows)| json!({
            "prefix": prefix,
            "mode": plan.mode,
            "freq": plan.freq,
            "bw": plan.bw,
            "hmncs": plan.hmncs,
            "ref": plan.reference,
            "tracked_hz": median(&mut rows.iter().map(|(_, hz)| *hz).collect()).map(|hz| (hz * 10.0).round() / 10.0),
        })).collect::<Vec<_>>(),
        "proposed_params": Value::Object(proposed),
        "simulation": {
            "current_attenuation_db": cur_sim.noise_attenuation_db,
            "current_phase_delay_ms": cur_sim.phase_delay_at_30hz_ms,
            "proposed_attenuation_db": rec_sim.noise_attenuation_db,
            "proposed_phase_delay_ms": rec_sim.phase_delay_at_30hz_ms
        },
        "measured_post_filter": measured,
        "needs_update": needs_update,
        "note": note!(
            "The spectrum and every value beside it are of the time in flight, inside start_us..end_us when they are given; a log without arming records is read whole.",
            "`source`: what the spectrum rests on: gyro batches, or raw GYR windows (how they were cut).",
            "`harmonics`: each multiple of the motor line in the pre-filter spectrum, level_db against the fundamental, and notched when a harmonic of an enabled notch sits on it; a harmonic that is not notched reaches the controller through the gyro low-pass only.",
            "`other_notches`: the enabled second to fourth notches (INS_HNTC2_ to INS_HNTC4_). They are in every simulation as they are on the vehicle; proposed_params changes the first notch only.",
            "`motor_hz`: each motor's median ESC RPM / 60; motor_spread_hz is the gap between the fastest and slowest. One notch at their average leaves the edges of the peak; Multi-Source (INS_HNTCH_OPTS bit 1) puts one notch on each motor and needs the ESC RPM source.",
            "`proposed_params`: the whole recommended setting, each value against current_params; needs_update is true when one of them differs. Of the settings that leave no more simulated noise after all filters than the current ones, it is the one with the least delay at 30 Hz: it may move the notch to the motor line, notch harmonics louder than -30 dB, turn on Multi-Source, and raise INS_GYRO_FILTER up to 120 Hz. A notch moved to a motor line that no notch stood on may leave up to 0.5 dB more. The current setting stays when no other takes off more than 0.2 ms. INS_HNTCH_FREQ is the lowest frequency a tracking notch goes to, so with ESC RPM it is proposed at half the motor line, with the bandwidth that keeps the notch half as wide as the line's frequency.",
            "`simulation`: attenuation_db is the noise above 20 Hz removed by all filters together, simulated batch by batch with the notch where it tracked at that moment, as WebTools FilterReview does; phase_delay_ms is their delay at 30 Hz, the lag the rate loop sees. A simulation uses one log; the next flight's spectrum is what confirms a change.",
            "`measured_post_filter`: the post-filter capture (batch or raw GYR), measured not simulated: attenuation of the motor line and of each harmonic between the raw and the filtered gyro.",
        ),
    })
}

/// The sound a harmonic must have, against the fundamental, to be worth a notch.
const HARMONIC_LOUD_DB: f64 = -30.0;
/// INS_HNTCH_OPTS bit 1: one notch per ESC RPM source.
const MULTI_SOURCE: u32 = 1 << 1;
/// The gyro low-pass is not proposed above this.
const LPF_CEILING_HZ: f64 = 120.0;
/// A change that takes off less delay than this is not proposed.
const MIN_DELAY_GAIN_MS: f64 = 0.2;
/// The noise power that a notch moved to a motor line no notch stood on may leave over that of now: 0.5 dB.
const MOVE_NOISE_SLACK: f64 = 1.122;
/// HarmonicNotchFilter.cpp: HARMONIC_NYQUIST_CUTOFF, NOTCHFILTER_ATTENUATION_CUTOFF, HNF_MAX_HARMONICS.
const NOTCH_NYQUIST: f64 = 0.48;
const NOTCH_FADE_OUT: f64 = 0.25;
const NOTCH_HARMONICS: u32 = 16;

#[derive(Clone)]
struct NotchPlan {
    enable: bool,
    mode: u32,
    freq: f64,
    bw: f64,
    att: f64,
    hmncs: u32,
    opts: u32,
    /// INS_HNTCH_REF: 0 holds a tracking notch at FREQ.
    reference: f64,
    /// INS_HNTCH_FM_RAT: the notch does not go below this share of FREQ.
    min_ratio: f64,
    lpf: f64,
    /// A setting the vehicle did not fly with: the frequency its notch tracked in the log is not this one's.
    moved: bool,
}

/// One notch in flight: its centre, width and depth (dB).
#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchAt {
    hz: f64,
    bw: f64,
    att: f64,
}

impl NotchAt {
    fn response(&self, rate: f64, f: f64) -> (f64, f64) {
        notch_response_att(self.hz, self.bw, self.att, rate, f)
    }
}

/// The four harmonic notches of ArduPilot, in the order of their FTNS instance.
const NOTCH_PREFIXES: [&str; 4] = ["INS_HNTCH_", "INS_HNTC2_", "INS_HNTC3_", "INS_HNTC4_"];

/// The notch parameters with ArduPilot's defaults (HarmonicNotchFilterParams).
fn notch_plan(parms: &BTreeMap<String, f64>, prefix: &str, lpf: f64) -> NotchPlan {
    let get = |name: &str, default: f64| parms.get(&format!("{prefix}{name}")).copied().unwrap_or(default);
    NotchPlan {
        enable: get("ENABLE", 0.0) >= 0.5,
        mode: get("MODE", 0.0).round() as u32,
        freq: get("FREQ", 80.0),
        bw: get("BW", 40.0),
        att: get("ATT", 40.0),
        hmncs: get("HMNCS", 3.0).round().max(0.0) as u32,
        opts: get("OPTS", 0.0).round().max(0.0) as u32,
        reference: get("REF", 0.0),
        min_ratio: get("FM_RAT", 1.0),
        lpf,
        moved: false,
    }
}

/// Where a notch sits, as AP_Vehicle::update_dynamic_notch puts it: FREQ when static or REF is 0, the motors' average ESC
/// frequency times REF with ESC tracking, FREQ * sqrt(throttle / REF) with throttle tracking, else the tracked frequency.
fn notch_base(plan: &NotchPlan, tracked: Option<f64>, throttle: Option<f64>, fallback_hz: f64, motors: &[f64]) -> f64 {
    if plan.mode == 0 || plan.reference <= 0.0 {
        return plan.freq;
    }
    if plan.mode == 3 && !motors.is_empty() {
        return motors.iter().sum::<f64>() / motors.len() as f64 * plan.reference;
    }
    let tracked = tracked.filter(|_| !plan.moved);
    let by_throttle = throttle.filter(|_| plan.mode == 1).map(|thr| plan.freq * (thr.max(0.0) / plan.reference).sqrt());
    tracked.or(by_throttle).unwrap_or(fallback_hz)
}

/// The notches in flight: each enabled harmonic of the base (or of each motor with Multi-Source), as
/// HarmonicNotchFilter places them. The quality factor is fixed across harmonics, so a width scales with its centre.
/// No notch goes below FREQ * FM_RAT; one that would fades out on the way down to a quarter of it.
fn notch_centres(plan: &NotchPlan, base_hz: f64, motor_hz: &[f64], rate: f64) -> Vec<NotchAt> {
    if !plan.enable || plan.freq <= 0.0 || plan.bw <= 0.0 {
        return Vec::new();
    }
    let sources: Vec<f64> = if plan.opts & MULTI_SOURCE != 0 && plan.mode == 3 && !motor_hz.is_empty() {
        motor_hz.to_vec()
    } else {
        vec![base_hz]
    };
    // OPTS bits 0, 4 and 6: two, three or five narrower notches side by side in place of one.
    let composite = if plan.opts & (1 << 6) != 0 { 5 } else if plan.opts & (1 << 4) != 0 { 3 } else if plan.opts & 1 != 0 { 2 } else { 1 };
    let low_as_min = plan.opts & (1 << 5) != 0;
    let nyquist = rate * NOTCH_NYQUIST;
    let design_hz = plan.freq.min(nyquist).max(plan.bw * 0.52);
    let relative_bw = plan.bw / composite as f64 / design_hz;
    let spread = plan.bw / (32.0 * design_hz);
    let offsets: &[f64] = match composite {
        5 => &[0.0, -1.0, 1.0, -2.0, 2.0],
        3 => &[0.0, -1.0, 1.0],
        2 => &[-1.0, 1.0],
        _ => &[0.0],
    };
    let mut out = Vec::new();
    for source in sources {
        for n in (1..=NOTCH_HARMONICS).filter(|n| plan.hmncs & (1 << (n - 1)) != 0) {
            let mut centre = source.clamp(0.0, nyquist) * n as f64;
            if centre >= nyquist {
                continue;
            }
            let lowest = plan.freq * plan.min_ratio * if low_as_min { n as f64 } else { 1.0 };
            let mut att = plan.att;
            if !low_as_min && centre < lowest {
                let off = lowest * NOTCH_FADE_OUT;
                if centre < off {
                    continue;
                }
                let a = 10f64.powf(-plan.att / 40.0);
                att = -40.0 * (a + (1.0 - a) * (lowest - centre) / (lowest - off)).log10();
            }
            centre = centre.max(lowest);
            out.extend(offsets.iter().map(|k| centre * (1.0 + k * spread)).map(|hz| NotchAt { hz, bw: hz * relative_bw, att }));
        }
    }
    out
}

fn plan_gain(centres: &[NotchAt], lpf: f64, rate: f64, f: f64) -> (f64, f64) {
    let mut gain = 1.0;
    let mut phase = 0.0;
    for at in centres {
        let (g, p) = at.response(rate, f);
        gain *= g;
        phase += p;
    }
    if lpf > 0.0 {
        let (g, p) = lpf_response(lpf, rate, f);
        gain *= g;
        phase += p;
    }
    (gain, phase)
}

/// The noise power above 20 Hz left after the filters.
fn residual_power(centres: &[NotchAt], lpf: f64, rate: f64, spectrum: &[(f64, f64)]) -> f64 {
    spectrum.iter().filter(|(f, _)| *f >= 20.0).map(|(f, amp)| {
        let (gain, _) = plan_gain(centres, lpf, rate, *f);
        amp * amp * gain * gain
    }).sum()
}

fn plan_result(plan: &NotchPlan, centres: &[NotchAt], rate: f64, spectrum: &[(f64, f64)]) -> FilterSimResult {
    let input: f64 = spectrum.iter().filter(|(f, _)| *f >= 20.0).map(|(_, amp)| amp * amp).sum();
    let output = residual_power(centres, plan.lpf, rate, spectrum);
    let attenuation = if input > 1e-12 && output > 1e-12 { 10.0 * (input / output).log10() } else { 0.0 };
    let (_, phase) = plan_gain(centres, plan.lpf, rate, 30.0);
    let delay_ms = (-phase / (2.0 * std::f64::consts::PI * 30.0) * 1000.0).max(0.0);
    FilterSimResult {
        noise_attenuation_db: (attenuation * 10.0).round() / 10.0,
        phase_delay_at_30hz_ms: (delay_ms * 10.0).round() / 10.0,
    }
}

/// One pre-filter batch and what the vehicle did at its moment.
struct BatchRow {
    /// Power per bin.
    power: Vec<f64>,
    /// The base frequency the notch tracked (FTNS), in Hz.
    tracked: Option<f64>,
    /// The throttle the controller asked for, 0..1.
    throttle: Option<f64>,
    /// Each motor's frequency by its ESC, in Hz.
    motors: Vec<f64>,
}

/// The pre-filter batches with the notch frequency of their moment. Without batches it is one: the averaged spectrum at
/// the median notch frequency.
struct BatchSet {
    rate: f64,
    hz: Vec<f64>,
    rows: Vec<BatchRow>,
    /// The other notches on the vehicle, and per batch where each was tracked.
    others: Vec<NotchPlan>,
    other_rows: Vec<Vec<Option<f64>>>,
}

impl BatchSet {
    fn new(
        scan: &GyroScan,
        primary: Option<&Value>,
        spectrum: &[(f64, f64)],
        rate: f64,
        tracked: &[(u64, f64)],
        motor_rpm: &BTreeMap<u64, Vec<(u64, f64)>>,
        others: &[(NotchPlan, Vec<(u64, f64)>)],
    ) -> Self {
        let others_sorted: Vec<Vec<(u64, f64)>> = others.iter().map(|(_, rows)| {
            let mut rows = rows.clone();
            rows.sort_by_key(|row| row.0);
            rows
        }).collect();
        let plans: Vec<NotchPlan> = others.iter().map(|(plan, _)| plan.clone()).collect();
        let mut tracked = tracked.to_vec();
        tracked.sort_by_key(|row| row.0);
        let motors: Vec<Vec<(u64, f64)>> = motor_rpm.values().map(|rows| {
            let mut rows = rows.clone();
            rows.sort_by_key(|row| row.0);
            rows
        }).collect();
        let mut throttle = scan.throttle.clone();
        throttle.sort_by_key(|row| row.0);
        let group = primary.and_then(|view| view["instance"].as_u64()).and_then(|id| scan.groups.get(&id));
        if let Some(group) = group.filter(|group| !group.power.is_empty()) {
            let bins = group.power[0].1.len();
            let hz = (0..bins).map(|i| group.rate * i as f64 / group.fft_n as f64).collect();
            let kept: Vec<&(u64, Vec<f64>)> = group.power.iter().filter(|(_, p)| p.len() == bins).collect();
            let rows = kept.iter().map(|(t, p)| BatchRow {
                power: p.clone(),
                tracked: nearest(&tracked, *t, 500_000),
                throttle: nearest(&throttle, *t, 500_000),
                motors: motors.iter().filter_map(|rows| nearest(rows, *t, 500_000).map(|rpm| rpm / 60.0)).collect(),
            }).collect();
            let other_rows = kept.iter().map(|(t, _)| others_sorted.iter().map(|rows| nearest(rows, *t, 500_000)).collect()).collect();
            return BatchSet { rate: group.rate, hz, rows, others: plans, other_rows };
        }
        let other_rows = vec![others_sorted.iter().map(|rows| {
            let mut hz: Vec<f64> = rows.iter().map(|(_, hz)| *hz).collect();
            hz.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            hz.get(hz.len() / 2).copied()
        }).collect()];
        BatchSet {
            rate,
            hz: spectrum.iter().map(|(f, _)| *f).collect(),
            rows: vec![BatchRow { power: spectrum.iter().map(|(_, a)| a * a).collect(), tracked: None, throttle: None, motors: Vec::new() }],
            others: plans,
            other_rows,
        }
    }

    /// Power per bin left after the notches, summed over the batches. Each batch has the notch
    /// where it was then: the tracked frequency, or each motor's with Multi-Source.
    fn after_notches(&self, plan: &NotchPlan, fallback_hz: f64, fallback_motors: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; self.hz.len()];
        for (row, other_at) in self.rows.iter().zip(&self.other_rows) {
            let motors = if row.motors.is_empty() { fallback_motors } else { row.motors.as_slice() };
            // An ESC notch follows the motors' average RPM. Without this, a log flown with the notch
            // off (no FTNS) pinned a proposed single notch to one frequency while the line moved with
            // throttle, and Multi-Source, which follows each motor, won with more delay.
            let base = notch_base(plan, row.tracked, row.throttle, fallback_hz, motors);
            let mut centres = notch_centres(plan, base, motors, self.rate);
            for (other, at) in self.others.iter().zip(other_at) {
                centres.extend(notch_centres(other, notch_base(other, *at, row.throttle, fallback_hz, motors), motors, self.rate));
            }
            for (i, f) in self.hz.iter().enumerate() {
                if *f < 20.0 {
                    continue;
                }
                let gain: f64 = centres.iter().map(|at| at.response(self.rate, *f).0).product();
                out[i] += row.power[i] * gain * gain;
            }
        }
        out
    }

    /// The noise power above 20 Hz after the notches and the gyro low-pass.
    fn residual(&self, after_notches: &[f64], lpf: f64) -> f64 {
        self.hz.iter().zip(after_notches).filter(|(f, _)| **f >= 20.0).map(|(f, p)| {
            let g = if lpf > 0.0 { lpf_response(lpf, self.rate, *f).0 } else { 1.0 };
            p * g * g
        }).sum()
    }

    fn attenuation_db(&self, after_notches: &[f64], lpf: f64) -> f64 {
        let input: f64 = self.rows.iter().map(|row| {
            self.hz.iter().zip(&row.power).filter(|(f, _)| **f >= 20.0).map(|(_, v)| *v).sum::<f64>()
        }).sum();
        let output = self.residual(after_notches, lpf);
        let db = if input > 1e-18 && output > 1e-18 { 10.0 * (input / output).log10() } else { 0.0 };
        (db * 10.0).round() / 10.0
    }
}

/// The amplitude of the spectrum at `hz` and its bin width.
fn spectrum_peak(spectrum: &[(f64, f64)], hz: f64) -> (f64, f64) {
    let resolution = spectrum.windows(2).next().map(|w| w[1].0 - w[0].0).unwrap_or(1.0).max(1e-6);
    (spectrum_peak_near(spectrum, hz, resolution * 2.0).0, resolution)
}

/// The largest amplitude within `half` Hz of `hz`.
fn spectrum_peak_near(spectrum: &[(f64, f64)], hz: f64, half: f64) -> (f64, f64) {
    spectrum.iter().filter(|(f, _)| (*f - hz).abs() <= half).fold((0.0, hz), |best, (f, amp)| if *amp > best.0 { (*amp, *f) } else { best })
}

/// Public API called by agent or catalog.
pub fn filter_review(
    id: &str,
    start_us: Option<u64>,
    end_us: Option<u64>,
) -> Value {
    let bytes = match read_id(id) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    filter_review_bytes(&bytes, start_us, end_us)
}

#[cfg(test)]
mod filter_review_notch_tests {
    use super::*;

    fn plan(mode: u32, reference: f64) -> NotchPlan {
        NotchPlan { enable: true, mode, freq: 80.0, bw: 40.0, att: 40.0, hmncs: 1, opts: 0, reference, min_ratio: 1.0, lpf: 0.0, moved: false }
    }

    #[test]
    fn a_notch_sits_where_ardupilot_puts_it() {
        let motors = [100.0, 110.0];
        // Static, or any tracking with REF 0: FREQ.
        assert_eq!(notch_base(&plan(0, 1.0), Some(120.0), None, 90.0, &motors), 80.0);
        assert_eq!(notch_base(&plan(3, 0.0), Some(120.0), None, 90.0, &motors), 80.0);
        assert_eq!(notch_base(&plan(1, 0.0), Some(120.0), Some(0.3), 90.0, &motors), 80.0);
        // ESC: the motors' average times REF.
        assert_eq!(notch_base(&plan(3, 1.0), None, None, 90.0, &motors), 105.0);
        assert_eq!(notch_base(&plan(3, 0.5), None, None, 90.0, &motors), 52.5);
        // Throttle: the tracked frequency, else FREQ * sqrt(throttle / REF), else the fallback.
        assert_eq!(notch_base(&plan(1, 0.3), Some(120.0), Some(0.3), 90.0, &motors), 120.0);
        assert_eq!(notch_base(&plan(1, 0.1), None, Some(0.4), 90.0, &motors), 160.0);
        assert_eq!(notch_base(&plan(1, 0.3), None, None, 90.0, &motors), 90.0);
        // A setting that did not fly has no tracked frequency in the log.
        assert_eq!(notch_base(&NotchPlan { moved: true, ..plan(1, 0.1) }, Some(120.0), Some(0.4), 90.0, &motors), 160.0);
    }

    #[test]
    fn notches_have_ardupilots_harmonics_limits_and_composites() {
        let at = |plan: &NotchPlan, base: f64| notch_centres(plan, base, &[], 1000.0);
        // Two harmonics; the third, at 480 Hz, is at 0.48 of the sample rate and off.
        assert_eq!(at(&NotchPlan { hmncs: 7, ..plan(1, 0.3) }, 160.0).iter().map(|n| (n.hz, n.bw)).collect::<Vec<_>>(), [(160.0, 80.0), (320.0, 160.0)]);
        // Below FREQ the notch stays at FREQ and fades: halfway to a quarter of FREQ, A is halfway from 0.1 to 1.
        let low = at(&plan(1, 0.3), 50.0);
        assert_eq!(low.len(), 1);
        assert_eq!(low[0].hz, 80.0);
        assert!((10f64.powf(-low[0].att / 40.0) - 0.55).abs() < 1e-9, "{low:?}");
        assert!(at(&plan(1, 0.3), 19.0).is_empty());
        // FM_RAT 0.5 lets it follow down to 40 Hz at full depth.
        assert_eq!(at(&NotchPlan { min_ratio: 0.5, ..plan(1, 0.3) }, 50.0), [NotchAt { hz: 50.0, bw: 25.0, att: 40.0 }]);
        // A triple notch: three of a third of the width, spread by BW / (32 FREQ).
        let triple = at(&NotchPlan { opts: 1 << 4, ..plan(1, 0.3) }, 80.0);
        assert_eq!(triple.iter().map(|n| n.hz).collect::<Vec<_>>(), [80.0, 78.75, 81.25]);
        assert!((triple[0].bw - 40.0 / 3.0).abs() < 1e-9, "{triple:?}");
    }

    #[test]
    fn a_second_notch_on_the_vehicle_is_in_the_simulation() {
        // Lines at 100 and 170 Hz. The first notch is on 100 Hz; a static second notch on 170 Hz
        // leaves less noise than the first alone.
        let spectrum: Vec<(f64, f64)> = (20..500).map(|f| {
            let f = f as f64;
            (f, if (f - 100.0).abs() < 3.0 || (f - 170.0).abs() < 3.0 { 10.0 } else { 0.01 })
        }).collect();
        let scan = GyroScan { groups: BTreeMap::new(), throttle: Vec::new(), rpm: Vec::new(), notch: Vec::new(), parms: BTreeMap::new(), source: GyroSource::default() };
        let first = NotchPlan { freq: 100.0, ..plan(0, 0.0) };
        let second = NotchPlan { freq: 170.0, bw: 60.0, ..plan(0, 0.0) };
        let alone = BatchSet::new(&scan, None, &spectrum, 1000.0, &[], &BTreeMap::new(), &[]);
        let both = BatchSet::new(&scan, None, &spectrum, 1000.0, &[], &BTreeMap::new(), &[(second, Vec::new())]);
        let left_alone = alone.residual(&alone.after_notches(&first, 100.0, &[]), 0.0);
        let left_both = both.residual(&both.after_notches(&first, 100.0, &[]), 0.0);
        assert!(left_both < left_alone * 0.6, "{left_both} {left_alone}");
    }
}
