// Gyro spectrum and the FFT.


fn fft_peak(samples: &[(u64, f64)], incomplete: bool) -> Value {
    if samples.len() > 8192 {
        return json!({
            "ok": false,
            "error": "limit_exceeded",
            "limit": 8192,
            "count": samples.len(),
            "note": concat!(
                "This interval has more than 8192 samples. ",
                "The series was not shortened.",
            ),
        });
    }
    let n = next_pow2(samples.len()).max(8);
    if n > 8192 {
        return json!({ "ok": false, "error": "limit_exceeded", "limit": 8192, "count": samples.len() });
    }
    let dts: Vec<f64> = samples.windows(2).map(|w| (w[1].0.saturating_sub(w[0].0)) as f64 / 1_000_000.0).filter(|d| *d > 0.0).collect();
    if dts.is_empty() {
        return json!({ "ok": false, "error": "sample rate is unknown" });
    }
    let mut sorted = dts.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let dt = sorted[sorted.len() / 2];
    let rate = 1.0 / dt;
    let mut re = vec![0.0f64; n];
    let mut im = vec![0.0f64; n];
    let mean = samples.iter().map(|s| s.1).sum::<f64>() / samples.len() as f64;
    for (i, sample) in samples.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (samples.len() as f64)).cos();
        re[i] = (sample.1 - mean) * w;
    }
    fft(&mut re, &mut im, false);
    let mut peak_i = 1usize;
    let mut peak = 0.0f64;
    let bins = n / 2;
    for i in 1..bins {
        let mag = (re[i] * re[i] + im[i] * im[i]).sqrt() / n as f64;
        if mag > peak {
            peak = mag;
            peak_i = i;
        }
    }
    let peak_hz = rate * peak_i as f64 / n as f64;
    let mut out = json!({
        "ok": true,
        "op": "fft",
        "window": "hann",
        "count": samples.len(),
        "fft_n": n,
        "sample_hz": rate,
        "resolution_hz": rate / n as f64,
        "peak_hz": peak_hz,
        "peak_amplitude": peak,
        "coverage": "all finite samples in the interval",
        "tail_incomplete": incomplete,
    });
    if peak_hz < 20.0 {
        out["note"] = json!(concat!(
            "peak_hz is below 20 Hz. ",
            "That is aircraft motion, not a motor harmonic. ",
            "A motor line in this result is a peak at or above 20 Hz.",
        ));
    }
    out
}

fn gyro_spectrum_request(message: &str, field: &str) -> bool {
    let message = message.eq_ignore_ascii_case("IMU")
        || message.eq_ignore_ascii_case("ISBH")
        || message.eq_ignore_ascii_case("ISBD")
        || message.eq_ignore_ascii_case("GYR");
    let field = field.eq_ignore_ascii_case("GyrX")
        || field.eq_ignore_ascii_case("GyrY")
        || field.eq_ignore_ascii_case("GyrZ")
        || field.eq_ignore_ascii_case("x")
        || field.eq_ignore_ascii_case("y")
        || field.eq_ignore_ascii_case("z");
    message && field
}

struct GyroBatch {
    time_us: u64,
    instance: u64,
    mul: f64,
    count: usize,
    rate: f64,
    parts: BTreeMap<u16, [Vec<f64>; 3]>,
}

pub fn gyro_batch_fft(id: &str) -> Value {
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    gyro_batch_fft_bytes(&bytes)
}

struct GyroScan {
    groups: BTreeMap<u64, GyroGroup>,
    throttle: Vec<(u64, f64)>,
    rpm: Vec<(u64, f64)>,
    notch: Vec<(u64, f64)>,
    parms: BTreeMap<String, f64>,
    source: GyroSource,
}

/// What the gyro spectrum rests on, for a result to say.
#[derive(Clone, Default)]
struct GyroSource {
    /// "batch" (ISBH/ISBD), "raw" (GYR), or empty with neither.
    kind: &'static str,
    /// INS_RAW_LOG_OPT of a raw log: bit 2 logs each gyro after the filters only, bit 3 before and after.
    raw_opt: u64,
    /// The FFT windows (raw) or batches (batch) read, over all gyros.
    windows: usize,
    /// Raw: windows left out so that each gyro keeps RAW_WINDOW_CAP, evenly spaced.
    left_out: usize,
    /// Raw: seconds of continuous samples the windows came from, for the first gyro.
    seconds: f64,
}

/// One series the spectrum is taken over: a whole gyro batch, or one window of the raw GYR stream.
struct GyroWindow {
    instance: u64,
    time_us: u64,
    rate: f64,
    series: [Vec<f64>; 3],
}

/// The raw GYR samples of one gyro instance, in log order.
#[derive(Default)]
struct RawGyro {
    t: Vec<u64>,
    axes: [Vec<f64>; 3],
}

/// WebTools FilterReview for raw IMU: 1024-sample windows (its default), 50% overlap, Hann (in `magnitude`).
const RAW_WINDOW: usize = 1024;
/// WebTools raw_max_dt: a gap longer than this starts a new continuous section.
const RAW_MAX_DT_US: u64 = 45_000;
/// Windows kept per gyro; more are thinned evenly over the log. A 10-minute flight at 2 kHz has about 2300.
const RAW_WINDOW_CAP: usize = 4096;

/// The raw GYR stream cut as WebTools load_from_raw_log cuts it: continuous sections, split at a gap five
/// times the average so far or over 45 ms, of 64 samples or more, each with its own sample rate; then
/// RAW_WINDOW windows, half overlapping, inside each section.
fn raw_windows(raw: &BTreeMap<u64, RawGyro>, source: &mut GyroSource) -> Vec<GyroWindow> {
    let mut out = Vec::new();
    for (index, (instance, gyro)) in raw.iter().enumerate() {
        let len = gyro.t.len();
        let mut sections: Vec<(usize, usize, f64)> = Vec::new();
        let mut start = 0usize;
        let mut count = 0usize;
        for j in 1..len {
            count += 1;
            let gap = gyro.t[j].saturating_sub(gyro.t[j - 1]);
            let span = gyro.t[j].saturating_sub(gyro.t[start]);
            if (gap as f64) * (count as f64) > (span as f64) * 5.0 || gap > RAW_MAX_DT_US || j == len - 1 {
                let took = gyro.t[j - 1].saturating_sub(gyro.t[start]) as f64;
                if count >= 64 && took > 0.0 {
                    sections.push((start, j, 1_000_000.0 / (took / count as f64)));
                }
                start = j;
                count = 0;
            }
        }
        let mut found: Vec<(usize, f64)> = Vec::new();
        for (from, to, rate) in &sections {
            if index == 0 {
                source.seconds += (to - from) as f64 / rate;
            }
            let mut at = *from;
            while at + RAW_WINDOW <= *to {
                found.push((at, *rate));
                at += RAW_WINDOW / 2;
            }
        }
        let keep: Vec<(usize, f64)> = if found.len() > RAW_WINDOW_CAP {
            source.left_out += found.len() - RAW_WINDOW_CAP;
            (0..RAW_WINDOW_CAP).map(|k| found[k * found.len() / RAW_WINDOW_CAP]).collect()
        } else {
            found
        };
        for (at, rate) in keep {
            out.push(GyroWindow {
                instance: *instance,
                time_us: gyro.t[at],
                rate,
                series: [
                    gyro.axes[0][at..at + RAW_WINDOW].to_vec(),
                    gyro.axes[1][at..at + RAW_WINDOW].to_vec(),
                    gyro.axes[2][at..at + RAW_WINDOW].to_vec(),
                ],
            });
        }
    }
    out
}

fn gyro_batch_fft_bytes(bytes: &[u8]) -> Value {
    publish_fft(scan_gyro(bytes))
}

fn scan_gyro(bytes: &[u8]) -> GyroScan {
    scan_gyro_in(bytes, &|_| true)
}

/// The scan over the batches and raw windows that `keep` takes by their time.
fn scan_gyro_in(bytes: &[u8], keep: &dyn Fn(u64) -> bool) -> GyroScan {
    let formats = parse_formats(bytes);
    let mut batches: BTreeMap<u16, GyroBatch> = BTreeMap::new();
    let mut throttle = Vec::new();
    let mut rpm = Vec::new();
    let mut notch = Vec::new();
    let mut parms: BTreeMap<String, f64> = BTreeMap::new();
    let mut raw: BTreeMap<u64, RawGyro> = BTreeMap::new();
    let mut incomplete = false;
    walk_only(bytes, &formats, &["ISBH", "ISBD", "CTUN", "ESC", "PARM", "FTNS", "GYR"], |fmt, _, values| {
        if fmt.name == "GYR" {
            let (Some(x), Some(y), Some(z)) = (field_f64(fmt, values, "GyrX"), field_f64(fmt, values, "GyrY"), field_f64(fmt, values, "GyrZ")) else { return };
            let Some(t) = field_u64(fmt, values, "SampleUS").or_else(|| time_us(fmt, values)) else { return };
            let gyro = raw.entry(field_u64(fmt, values, "I").unwrap_or(0)).or_default();
            gyro.t.push(t);
            gyro.axes[0].push(x);
            gyro.axes[1].push(y);
            gyro.axes[2].push(z);
            return;
        }
        if fmt.name == "ISBH" {
            let Some(n) = field_u64(fmt, values, "N") else { return };
            let type_ = field_u64(fmt, values, "type").unwrap_or(255);
            if type_ != 1 || n > u16::MAX as u64 {
                return;
            }
            let instance = field_u64(fmt, values, "instance").unwrap_or(0);
            let mul = field_u64(fmt, values, "mul").unwrap_or(0) as f64;
            let count = field_u64(fmt, values, "smp_cnt").unwrap_or(0) as usize;
            let rate = field_f64(fmt, values, "smp_rate").unwrap_or(0.0);
            if mul <= 0.0 || count < 32 || rate < 40.0 {
                return;
            }
            batches.insert(n as u16, GyroBatch {
                time_us: time_us(fmt, values).unwrap_or(0),
                mul,
                count,
                rate,
                instance,
                parts: BTreeMap::new(),
            });
        } else if fmt.name == "CTUN" {
            if let (Some(t), Some(v)) = (time_us(fmt, values), throttle_out(fmt, values)) {
                if v.is_finite() {
                    throttle.push((t, v));
                }
            }
        } else if fmt.name == "ESC" {
            if let (Some(t), Some(v)) = (time_us(fmt, values), field_f64(fmt, values, "RPM")) {
                if v.is_finite() && v > 0.0 {
                    rpm.push((t, v));
                }
            }
        } else if fmt.name == "PARM" {
            if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                if value.is_finite() && (name.starts_with("INS_HNTCH_") || name.starts_with("INS_HNTC2_") || name == "INS_GYRO_FILTER" || name == "INS_LOG_BAT_OPT" || name == "INS_RAW_LOG_OPT" || (name.starts_with("INS_GYR") && name.ends_with("_ID"))) {
                    parms.insert(name, value);
                }
            }
        } else if fmt.name == "FTNS" {
            if let (Some(t), Some(v)) = (time_us(fmt, values), field_f64(fmt, values, "NF")) {
                if v.is_finite() && v > 0.0 {
                    notch.push((t, v));
                }
            }
        } else if fmt.name == "ISBD" {
            let Some(n) = field_u64(fmt, values, "N") else { return };
            let Some(batch) = batches.get_mut(&(n as u16)) else { return };
            let seq = field_u64(fmt, values, "seqno").unwrap_or(u64::MAX);
            if seq > u16::MAX as u64 {
                return;
            }
            let axes = [
                axis_samples(fmt, values, "x", batch.mul),
                axis_samples(fmt, values, "y", batch.mul),
                axis_samples(fmt, values, "z", batch.mul),
            ];
            batch.parts.insert(seq as u16, axes);
        }
    }, &mut incomplete);
    // The gyro batch when the log has one (WebTools reads it first too); else the raw GYR stream.
    let mut source = GyroSource::default();
    let mut windows: Vec<GyroWindow> = batches
        .values()
        .filter_map(|batch| batch.series().map(|series| GyroWindow { instance: batch.instance, time_us: batch.time_us, rate: batch.rate, series }))
        .collect();
    if !windows.is_empty() {
        source.kind = "batch";
    } else if !raw.is_empty() {
        source.kind = "raw";
        source.raw_opt = parms.get("INS_RAW_LOG_OPT").map(|v| *v as u64).unwrap_or(0);
        windows = raw_windows(&raw, &mut source);
    }
    drop(raw);
    let found = windows.len();
    windows.retain(|window| keep(window.time_us));
    if source.kind == "raw" && windows.len() < found {
        let first = windows.first().map(|window| window.instance);
        source.seconds = windows.iter().filter(|window| Some(window.instance) == first).map(|window| (RAW_WINDOW / 2) as f64 / window.rate).sum();
    }
    source.windows = windows.len();
    let mut groups: BTreeMap<u64, GyroGroup> = BTreeMap::new();
    for batch in &windows {
        let series = &batch.series;
        let fft_n = series[0].len().next_power_of_two().clamp(8, 8192);
        let group = groups.entry(batch.instance).or_insert_with(|| GyroGroup {
            instance: batch.instance,
            rate: batch.rate,
            fft_n,
            used: 0,
            spec: [Vec::new(), Vec::new(), Vec::new()],
            ridge: Vec::new(),
            frames: Vec::new(),
            power: Vec::new(),
        });
        // The measured sample rate drifts over a flight (2003 to 1993 Hz in one log). A batch
        // within 2% joins the average; the group's rate is the mean of the batches in it.
        if (group.rate - batch.rate).abs() > group.rate * 0.02 || group.fft_n != fft_n {
            continue;
        }
        let mut mags: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for axis in 0..3 {
            mags[axis] = magnitude(&series[axis], fft_n);
        }
        let column = heat_amps(&mags);
        let power: Vec<f64> = (0..mags[0].len())
            .map(|i| (0..3).map(|axis| mags[axis].get(i).map(|m| m * m).unwrap_or(0.0)).sum())
            .collect();
        let min_bin = ((20.0 * fft_n as f64 / batch.rate).ceil() as usize).clamp(1, mags[0].len().saturating_sub(1));
        let env = |k: usize| mags[0][k].max(mags[1].get(k).copied().unwrap_or(0.0)).max(mags[2].get(k).copied().unwrap_or(0.0));
        let mut ranked = Vec::new();
        for i in min_bin..mags[0].len().saturating_sub(1) {
            let here = env(i);
            if here <= 0.0 || here < env(i - 1) || here < env(i + 1) {
                continue;
            }
            ranked.push((i, here));
        }
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut picked = Vec::new();
        for (i, amp) in ranked {
            if picked.iter().any(|(j, _)| i.abs_diff(*j) <= 3) {
                continue;
            }
            picked.push((i, amp));
            if picked.len() == 3 {
                break;
            }
        }
        if let Some((peak_i, peak)) = picked.first() {
            let hz_of = |i: usize| batch.rate * i as f64 / fft_n as f64;
            group.ridge.push(RidgePoint {
                time_us: batch.time_us,
                hz: hz_of(*peak_i),
                amp: *peak,
                more: [
                    picked.get(1).map(|(i, amp)| (hz_of(*i), *amp)).unwrap_or((0.0, 0.0)),
                    picked.get(2).map(|(i, amp)| (hz_of(*i), *amp)).unwrap_or((0.0, 0.0)),
                ],
            });
        }
        for axis in 0..3 {
            if group.spec[axis].is_empty() {
                group.spec[axis] = std::mem::take(&mut mags[axis]);
            } else {
                for (bin, value) in group.spec[axis].iter_mut().zip(mags[axis].iter()) {
                    *bin += *value;
                }
            }
        }
        group.frames.push(SpecFrame { time_us: batch.time_us, amp: column });
        group.power.push((batch.time_us, power));
        group.rate = (group.rate * group.used as f64 + batch.rate) / (group.used as f64 + 1.0);
        group.used += 1;
    }
    GyroScan { groups, throttle, rpm, notch, parms, source }
}

/// One line on what the gyro spectrum rests on: the records, the captures, and for raw GYR how it was cut.
fn source_text(source: &GyroSource, views: &[Value]) -> String {
    let captures = if views.iter().any(|view| view["capture"].as_str() == Some("post-filter")) {
        if views.iter().any(|view| view["capture"].as_str() == Some("pre-filter")) { "before and after the filters" } else { "after the filters only" }
    } else {
        "before the filters"
    };
    let gyros = views.len();
    match source.kind {
        "raw" => {
            let mut line = format!(
                "raw IMU GYR (INS_RAW_LOG_OPT {}), the gyro {captures}, {gyros} capture(s); {}-sample Hann windows with 50% overlap inside continuous sections, {} windows over {:.0} s, averaged, as WebTools FilterReview does for raw IMU",
                source.raw_opt, RAW_WINDOW, source.windows, source.seconds,
            );
            if source.left_out > 0 {
                line.push_str(&format!("; {} windows left out, evenly spaced, to keep {} per gyro", source.left_out, RAW_WINDOW_CAP));
            }
            line
        }
        "batch" => format!("gyro batch ISBH/ISBD, the gyro {captures}, {gyros} capture(s), {} batches averaged", source.windows),
        _ => String::new(),
    }
}

fn classify_captures(groups: &BTreeMap<u64, GyroGroup>, parms: &BTreeMap<String, f64>, source: &GyroSource) -> Vec<Value> {
    let mut views: Vec<Value> = groups.values().filter(|group| group.used > 0).map(gyro_group_view).collect();
    if views.is_empty() {
        return views;
    }
    // Raw GYR with INS_RAW_LOG_OPT bit 2 and not bit 3: every capture is after the filters.
    if source.kind == "raw" && source.raw_opt & 4 != 0 && source.raw_opt & 8 == 0 {
        for view in &mut views {
            view["capture"] = json!("post-filter");
        }
        return views;
    }
    // INS_LOG_BAT_OPT bit 2 (batch) or INS_RAW_LOG_OPT bit 3 (raw): each gyro is logged before and after the
    // filters, the filtered one as instance + gyro count. Then the post-filter capture is known, whatever the
    // filters did to it.
    let both = if source.kind == "raw" {
        source.raw_opt & 8 != 0
    } else {
        parms.get("INS_LOG_BAT_OPT").is_some_and(|v| (*v as u64) & 4 != 0)
    };
    // The gyro count is the number of gyros with an ID; without those parameters, half the instances.
    let ids = ["INS_GYR_ID", "INS_GYR2_ID", "INS_GYR3_ID"].iter().filter(|name| parms.get(**name).is_some_and(|id| *id != 0.0)).count() as u64;
    let count = if ids > 0 { ids } else { groups.keys().max().map(|top| (top + 1) / 2).unwrap_or(0) };
    let used = |id: u64| groups.get(&id).is_some_and(|group| group.used > 0);
    let paired = both && count > 0 && used(0) && used(count);
    if paired {
        views.sort_by_key(|view| match view["instance"].as_u64().unwrap_or(0) {
            0 => 0,
            id if id == count => 1,
            id => 2 + id,
        });
    } else {
        views.sort_by(|a, b| {
            b["fundamental_amplitude"].as_f64().unwrap_or(0.0)
                .partial_cmp(&a["fundamental_amplitude"].as_f64().unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    let reference_amp = views[0]["fundamental_amplitude"].as_f64().unwrap_or(0.0);
    let reference_bin = views[0]["fundamental_bin"].as_u64().unwrap_or(0) as usize;
    let reference_hz = views[0]["fundamental_hz"].as_f64().unwrap_or(0.0);
    let reference = views[0].clone();
    let harmonic_hz: Vec<(u64, f64)> = reference["harmonics"].as_array().map(|rows| {
        rows.iter().filter_map(|row| Some((row["n"].as_u64()?, row["hz"].as_f64()?))).collect()
    }).unwrap_or_default();
    for view in views.iter_mut().skip(1) {
        let amp = view["envelope"].as_array().and_then(|bins| bins.get(reference_bin)).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let depth = if amp <= 1e-12 { 80.0 } else { 20.0 * (reference_amp / amp).log10() };
        let depth = (depth * 10.0).round() / 10.0;
        view["attenuation_db"] = json!(depth);
        let rows: Vec<Value> = harmonic_hz.iter().filter_map(|(n, hz)| {
            let loud = envelope_at(&reference, *hz)?;
            let quiet = envelope_at(view, *hz)?;
            let db = if quiet <= 1e-12 { 80.0 } else { (20.0 * (loud / quiet).log10() * 10.0).round() / 10.0 };
            Some(json!({ "n": n, "hz": hz, "db": db }))
        }).collect();
        view["harmonic_attenuation_db"] = json!(rows);
        let other_hz = view["fundamental_hz"].as_f64().unwrap_or(0.0);
        let is_post = if paired {
            view["instance"].as_u64() == Some(count)
        } else {
            depth >= 10.0 && (other_hz - reference_hz).abs() <= 15.0
        };
        if is_post {
            view["capture"] = json!("post-filter");
        }
    }
    if views.get(1).and_then(|view| view["capture"].as_str()) == Some("post-filter") {
        views[0]["capture"] = json!("pre-filter");
    }
    views
}

fn publish_fft(mut scan: GyroScan) -> Value {
    let views = classify_captures(&scan.groups, &scan.parms, &scan.source);
    if views.is_empty() {
        return json!({ "ok": false, "error": "no gyro batch (ISBH, ISBD) or raw IMU (GYR) in this log" });
    }
    let primary = views[0].clone();
    scan.throttle.sort_by_key(|row| row.0);
    scan.rpm.sort_by_key(|row| row.0);
    scan.notch.sort_by_key(|row| row.0);
    let post = views.iter().find(|view| view["capture"].as_str() == Some("post-filter")).map(|view| {
        let mut body = public_capture(view);
        body["spectrogram"] = spectrogram_of(
            scan.groups.get(&view["instance"].as_u64().unwrap_or(0)).map(|group| &group.ridge),
            &scan.throttle,
            &scan.rpm,
            &scan.notch,
        );
        body
    });
    json!({
        "ok": true,
        "op": "fft",
        "source": source_text(&scan.source, &views),
        "type": "gyro",
        "instance": primary["instance"],
        "sample_hz": primary["sample_hz"],
        "resolution_hz": primary["resolution_hz"],
        "batches": primary["batches"],
        "fft_n": primary["fft_n"],
        "band_min_hz": 20,
        "peak_hz": primary["fundamental_hz"],
        "width_3db_hz": primary["width_3db_hz"],
        "harmonics": primary["harmonics"],
        "harmonic_attenuation_db": views.iter().find_map(|view| view.get("harmonic_attenuation_db").filter(|v| v.as_array().is_some_and(|rows| !rows.is_empty()))).cloned().unwrap_or(Value::Null),
        "peaks": primary["peaks"],
        "spectrum": primary["spectrum"],
        "spectrogram": spectrogram_of(scan.groups.get(&primary["instance"].as_u64().unwrap_or(0)).map(|group| &group.ridge), &scan.throttle, &scan.rpm, &scan.notch),
        "axes": primary["axes"],
        "post": post,
        "instances": views.iter().map(public_capture).collect::<Vec<_>>(),
        "note": note!(
            "`source`: what the spectrum rests on: gyro batches or the raw GYR stream, and which captures (before, after the filters) the log holds.",
            "`peak_hz`: with harmonics, peaks, spectrum, and the spectrogram, it describes the first capture: the pre-filter one when the log has it.",
            "`post`: the filtered capture with the same fields: its peak_hz is the loudest line that remains, not the raw motor line. A post peak above the raw peak is leftover energy above the raw line.",
            "`post` null: the log holds one gyro capture.",
            "`harmonics`: db is how far a line sits below that capture's own peak. It is not how many dB a filter removed.",
            "`attenuation_db`, `harmonic_attenuation_db`: how much quieter the filtered capture is.",
            "`width_3db_hz`: the width of that capture's line.",
            "`columns`: the peak of each batch through the file: t_s, hz, and db against the loudest batch, plus throttle, rpm, or notch_hz when the log has them.",
            "`hz_median`: with hz_min and hz_max, of the batches within 15 dB of that loudest peak, not paired with a throttle.",
            "`tracking`: uses those loud batches that have a throttle: lowest_hz, highest_hz, at_min_throttle, and at_max_throttle are four batches, and throttle_hz_r is their correlation.",
            "`lines`: the loud frequencies across batches, not only the single peak. follows_throttle true means that line's frequency moved with throttle, false that it stayed put, null that the batches had no throttle.",
        ),
    })
}

struct RidgePoint {
    time_us: u64,
    hz: f64,
    amp: f64,
    more: [(f64, f64); 2],
}

struct SpecFrame {
    time_us: u64,
    amp: Vec<f64>,
}

struct GyroGroup {
    instance: u64,
    rate: f64,
    fft_n: usize,
    used: u32,
    spec: [Vec<f64>; 3],
    ridge: Vec<RidgePoint>,
    frames: Vec<SpecFrame>,
    /// Per batch: its time and the power per FFT bin summed over X, Y, and Z.
    power: Vec<(u64, Vec<f64>)>,
}

fn public_capture(view: &Value) -> Value {
    json!({
        "instance": view["instance"],
        "capture": view["capture"],
        "batches": view["batches"],
        "sample_hz": view["sample_hz"],
        "resolution_hz": view["resolution_hz"],
        "peak_hz": view["fundamental_hz"],
        "width_3db_hz": view["width_3db_hz"],
        "harmonics": view["harmonics"],
        "peaks": view["peaks"],
        "spectrum": view["spectrum"],
        "axes": view["axes"],
        "attenuation_db": view["attenuation_db"],
        "harmonic_attenuation_db": view["harmonic_attenuation_db"],
    })
}

fn envelope_at(view: &Value, hz: f64) -> Option<f64> {
    let rate = view["sample_hz"].as_f64()?;
    let n = view["fft_n"].as_u64()? as f64;
    if rate <= 0.0 || n <= 0.0 {
        return None;
    }
    let bins = view["envelope"].as_array()?;
    if bins.is_empty() {
        return None;
    }
    let bin = ((hz * n / rate).round() as usize).min(bins.len() - 1);
    bins.get(bin)?.as_f64()
}

/// The line at a k-th of the bin `loud`: within 12 dB of it, or a clear line down to 30 dB below it. A clear line stands
/// 10 dB above the middle of the spectrum around it and 3 dB above everything there; a slope of the noise has no such
/// peak, and is not a line however loud it is.
fn line_under(envelope: &[f64], loud: usize, k: usize, min_bin: usize) -> Option<usize> {
    let at = loud as f64 / k as f64;
    // The two lines of a flight with a changing throttle are not at an exact ratio, because the louder throttle weighs
    // more in the harmonic: up to 13 % off at a half. A third has other lines close to it, so it is held to one bin.
    let half = if k == 2 { (at * 0.13).round().max(2.0) } else { 1.0 };
    let from = ((at - half).round() as usize).max(min_bin).max(1);
    let to = ((at + half).round() as usize).min(envelope.len().saturating_sub(2));
    // A peak of its own: the largest value of a slope is at the edge of the search, and is no line.
    let i = (from..=to)
        .filter(|i| envelope[*i] >= envelope[i - 1] && envelope[*i] >= envelope[i + 1])
        .max_by(|&a, &b| envelope[a].partial_cmp(&envelope[b]).unwrap_or(std::cmp::Ordering::Equal))?;
    let level = |db: f64| envelope[loud] * 10f64.powf(db / 20.0);
    let skirt = (at * 0.08).max(3.0);
    let mut around: Vec<f64> = ((at * 0.7) as usize..=(at * 1.4) as usize)
        .filter(|j| (*j as f64 - i as f64).abs() > skirt)
        .filter_map(|j| envelope.get(j).copied())
        .collect();
    around.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let clear = match (around.get(around.len() / 2), around.last()) {
        (Some(middle), Some(top)) => envelope[i] >= middle * 10f64.powf(10.0 / 20.0) && envelope[i] >= top * 10f64.powf(3.0 / 20.0),
        _ => false,
    };
    (envelope[i] >= level(-30.0) && clear || k == 2 && envelope[i] >= level(-12.0)).then_some(i)
}

fn gyro_group_view(group: &GyroGroup) -> Value {
    let bins = group.fft_n / 2;
    let mut envelope = vec![0.0f64; bins];
    for axis in &group.spec {
        for (bin, mag) in envelope.iter_mut().zip(axis.iter()) {
            *bin = (*bin).max(mag / group.used as f64);
        }
    }
    let min_bin = ((20.0 * group.fft_n as f64 / group.rate).ceil() as usize).clamp(1, bins.saturating_sub(1));
    let mut fund_i = min_bin;
    let mut fund = 0.0;
    for (i, mag) in envelope.iter().enumerate().take(bins).skip(min_bin) {
        if *mag > fund {
            fund = *mag;
            fund_i = i;
        }
    }
    // The loudest line can be a harmonic: a two-blade propeller passes twice per turn, and on a large copter that
    // second harmonic can be 25 dB above the line of the turn itself. A line at half of it (at a third with three
    // blades) is the motor line; with the harmonic taken for it, the notch stood on the harmonic and left the motor
    // line in the control band.
    let bin_hz = group.rate / group.fft_n as f64;
    for k in [2usize, 3] {
        let hz = bin_hz * fund_i as f64 / k as f64;
        if hz < 30.0 {
            continue;
        }
        if let Some(i) = line_under(&envelope, fund_i, k, min_bin) {
            fund_i = i;
            fund = envelope[i];
            break;
        }
    }
    let fund_hz = group.rate * fund_i as f64 / group.fft_n as f64;
    let mut axes = Vec::new();
    for (axis, name) in group.spec.iter().zip(["GyrX", "GyrY", "GyrZ"]) {
        let mut peak_i = min_bin;
        let mut peak = 0.0;
        for (i, mag) in axis.iter().enumerate().take(bins).skip(min_bin) {
            let mag = mag / group.used as f64;
            if mag > peak {
                peak = mag;
                peak_i = i;
            }
        }
        axes.push(json!({
            "field": name,
            "peak_hz": group.rate * peak_i as f64 / group.fft_n as f64,
            "peak_amplitude": peak,
        }));
    }
    let mut harmonics = Vec::new();
    for n in 1..=3 {
        let hz = fund_hz * n as f64;
        if hz >= group.rate * 0.45 {
            break;
        }
        let center = ((hz * group.fft_n as f64 / group.rate).round() as usize).min(bins.saturating_sub(1));
        let from = center.saturating_sub(2).max(1);
        let to = (center + 2).min(bins.saturating_sub(1));
        let bin = (from..=to).max_by(|&a, &b| envelope[a].partial_cmp(&envelope[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(center);
        harmonics.push(json!({
            "n": n,
            "hz": (group.rate * bin as f64 / group.fft_n as f64 * 10.0).round() / 10.0,
            "db": (db_rel(envelope[bin], fund) * 10.0).round() / 10.0,
        }));
    }
    let mut peaks = Vec::new();
    let floor = fund * 10f64.powf(-25.0 / 20.0);
    for i in min_bin..bins.saturating_sub(1) {
        if envelope[i] < floor || envelope[i] < envelope[i - 1] || envelope[i] < envelope[i + 1] {
            continue;
        }
        let hz = group.rate * i as f64 / group.fft_n as f64;
        let harmonic = (1..=6).find(|n| {
            let target = fund_hz * *n as f64;
            (hz - target).abs() <= (group.rate / group.fft_n as f64) * 1.5
        });
        peaks.push(json!({
            "hz": (hz * 10.0).round() / 10.0,
            "db": (db_rel(envelope[i], fund) * 10.0).round() / 10.0,
            "harmonic": harmonic,
        }));
    }
    peaks.sort_by(|a, b| {
        b["db"].as_f64().unwrap_or(-80.0).partial_cmp(&a["db"].as_f64().unwrap_or(-80.0)).unwrap_or(std::cmp::Ordering::Equal)
    });
    peaks.truncate(8);
    let mut spectrum = Vec::new();
    let end = (bins - 1).max(min_bin + 1);
    let buckets = 32usize;
    let span = (end - min_bin).max(1);
    for bucket in 0..buckets {
        let from = min_bin + span * bucket / buckets;
        let to = min_bin + span * (bucket + 1) / buckets;
        let (center, mag) = envelope[from..to.max(from + 1)].iter().enumerate().max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or((0, &0.0));
        let bin = from + center;
        spectrum.push(json!({
            "hz": (group.rate * bin as f64 / group.fft_n as f64).round(),
            "db": (db_rel(*mag, fund) * 10.0).round() / 10.0,
        }));
    }
    json!({
        "instance": group.instance,
        "sample_hz": group.rate,
        "resolution_hz": group.rate / group.fft_n as f64,
        "batches": group.used,
        "fft_n": group.fft_n,
        "fundamental_hz": fund_hz,
        "fundamental_amplitude": fund,
        "fundamental_bin": fund_i,
        "width_3db_hz": (width_db(&envelope, fund_i, group.rate, group.fft_n, 3.0) * 10.0).round() / 10.0,
        "harmonics": harmonics,
        "peaks": peaks,
        "spectrum": spectrum,
        "axes": axes,
        "envelope": envelope,
        "attenuation_db": Value::Null,
    })
}

fn spectrogram_of(ridge: Option<&Vec<RidgePoint>>, throttle: &[(u64, f64)], rpm: &[(u64, f64)], notch: &[(u64, f64)]) -> Value {
    let mut points: Vec<&RidgePoint> = ridge.map(|rows| rows.iter().collect()).unwrap_or_default();
    points.sort_by_key(|row| row.time_us);
    if points.is_empty() {
        return json!({ "columns": [] });
    }
    let amp_max = points.iter().map(|row| row.amp).fold(0.0, f64::max);
    let loud: Vec<f64> = points.iter().filter(|row| db_rel(row.amp, amp_max) >= -15.0).map(|row| row.hz).collect();
    let span = if loud.is_empty() { points.iter().map(|row| row.hz).collect() } else { loud };
    let mut hz = span;
    let hz_min = hz.iter().copied().fold(f64::INFINITY, f64::min);
    let hz_max = hz.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    hz.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = hz.len() / 2;
    let hz_median = if hz.len() % 2 == 1 { hz[mid] } else { (hz[mid - 1] + hz[mid]) / 2.0 };
    let t0 = points[0].time_us;
    let cap = 48usize;
    let indexes: Vec<usize> = if points.len() <= cap {
        (0..points.len()).collect()
    } else {
        (0..cap).map(|i| i * (points.len() - 1) / (cap - 1)).collect()
    };
    let columns: Vec<Value> = indexes.into_iter().map(|i| {
        let row = points[i];
        let mut column = json!({
            "t_s": ((row.time_us.saturating_sub(t0)) as f64 / 1e6 * 10.0).round() / 10.0,
            "hz": (row.hz * 10.0).round() / 10.0,
            "db": (db_rel(row.amp, amp_max) * 10.0).round() / 10.0,
        });
        if let Some(v) = nearest(throttle, row.time_us, 500_000) {
            column["throttle"] = json!((v * 1000.0).round() / 1000.0);
        }
        if let Some(v) = max_in_window(rpm, row.time_us, 200_000) {
            column["rpm"] = json!(v.round());
        }
        if let Some(v) = nearest(notch, row.time_us, 500_000) {
            column["notch_hz"] = json!((v * 10.0).round() / 10.0);
        }
        column
    }).collect();
    json!({
        "hz_min": (hz_min * 10.0).round() / 10.0,
        "hz_max": (hz_max * 10.0).round() / 10.0,
        "hz_median": (hz_median * 10.0).round() / 10.0,
        "columns": columns,
        "tracking": tracking_of(&columns),
        "lines": spectrum_lines(&points, throttle),
    })
}

fn spectrum_lines(points: &[&RidgePoint], throttle: &[(u64, f64)]) -> Vec<Value> {
    let mut hits = Vec::new();
    for row in points {
        hits.push((row.hz, row.amp, nearest(throttle, row.time_us, 500_000)));
        for (hz, amp) in row.more {
            if hz > 0.0 && amp > 0.0 {
                hits.push((hz, amp, nearest(throttle, row.time_us, 500_000)));
            }
        }
    }
    if hits.is_empty() {
        return Vec::new();
    }
    let amp_max = hits.iter().map(|hit| hit.1).fold(0.0, f64::max);
    let mut kept: Vec<(f64, f64, Option<f64>)> = hits.into_iter().filter(|hit| db_rel(hit.1, amp_max) >= -15.0).collect();
    kept.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut clusters: Vec<Vec<(f64, f64, Option<f64>)>> = Vec::new();
    for hit in kept {
        let join = clusters.last().is_some_and(|cluster| {
            let mid = cluster[cluster.len() / 2].0;
            (hit.0 - mid).abs() <= 12.0_f64.max(0.08 * mid)
        });
        if join {
            clusters.last_mut().unwrap().push(hit);
        } else {
            clusters.push(vec![hit]);
        }
    }
    let mut lines: Vec<(f64, Value)> = clusters.into_iter().filter(|cluster| cluster.len() >= 3).map(|cluster| {
        let amp = cluster.iter().map(|hit| hit.1).fold(0.0, f64::max);
        let mut hz: Vec<f64> = cluster.iter().map(|hit| hit.0).collect();
        hz.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = hz[hz.len() / 2];
        let mut with_thr: Vec<(f64, f64)> = cluster.iter().filter_map(|hit| hit.2.map(|throttle| (throttle, hit.0))).collect();
        let (hz_low, hz_high, follows) = if with_thr.len() >= 3 {
            with_thr.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let third = (with_thr.len() / 3).max(1);
            let low = median_hz(&with_thr.iter().take(third).map(|hit| hit.1).collect::<Vec<_>>());
            let high = median_hz(&with_thr.iter().rev().take(third).map(|hit| hit.1).collect::<Vec<_>>());
            let span = with_thr.last().unwrap().0 - with_thr.first().unwrap().0;
            let moved = (high - low).abs();
            let follows = span >= 0.08 && moved >= 10.0 && moved >= 0.12 * low.max(1.0);
            (low, high, json!(follows))
        } else {
            (median, median, Value::Null)
        };
        (amp, json!({
            "hz": (median * 10.0).round() / 10.0,
            "hz_low": (hz_low * 10.0).round() / 10.0,
            "hz_high": (hz_high * 10.0).round() / 10.0,
            "hits": cluster.len(),
            "follows_throttle": follows,
        }))
    }).collect();
    lines.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    lines.truncate(4);
    lines.into_iter().map(|(_, line)| line).collect()
}

fn median_hz(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut copy = values.to_vec();
    copy.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    copy[copy.len() / 2]
}

fn tracking_of(columns: &[Value]) -> Value {
    let loud: Vec<&Value> = columns.iter().filter(|column| {
        column["db"].as_f64().unwrap_or(-100.0) >= -15.0 && column.get("throttle").and_then(Value::as_f64).is_some()
    }).collect();
    if loud.len() < 2 {
        return Value::Null;
    }
    let hz_of = |column: &Value| column["hz"].as_f64().unwrap_or(0.0);
    let throttle_of = |column: &Value| column["throttle"].as_f64().unwrap_or(0.0);
    let point = |column: &Value| json!({
        "hz": column["hz"],
        "throttle": column["throttle"],
        "t_s": column["t_s"],
    });
    let mut lowest = loud[0];
    let mut highest = loud[0];
    let mut at_min = loud[0];
    let mut at_max = loud[0];
    for column in &loud {
        if hz_of(column) < hz_of(lowest) { lowest = column; }
        if hz_of(column) > hz_of(highest) { highest = column; }
        if throttle_of(column) < throttle_of(at_min) { at_min = column; }
        if throttle_of(column) > throttle_of(at_max) { at_max = column; }
    }
    let n = loud.len() as f64;
    let mean_x = loud.iter().map(|column| throttle_of(column)).sum::<f64>() / n;
    let mean_y = loud.iter().map(|column| hz_of(column)).sum::<f64>() / n;
    let mut num = 0.0;
    let mut dx = 0.0;
    let mut dy = 0.0;
    for column in &loud {
        let x = throttle_of(column) - mean_x;
        let y = hz_of(column) - mean_y;
        num += x * y;
        dx += x * x;
        dy += y * y;
    }
    let correlation = if dx > 0.0 && dy > 0.0 { (num / (dx * dy).sqrt() * 100.0).round() / 100.0 } else { 0.0 };
    json!({
        "loud_columns": loud.len(),
        "throttle_hz_r": correlation,
        "lowest_hz": point(lowest),
        "highest_hz": point(highest),
        "at_min_throttle": point(at_min),
        "at_max_throttle": point(at_max),
    })
}

fn nearest(series: &[(u64, f64)], t: u64, window: u64) -> Option<f64> {
    if series.is_empty() {
        return None;
    }
    let i = series.partition_point(|row| row.0 < t).min(series.len() - 1);
    let left = i.saturating_sub(1);
    let (dt, value) = [left, i].into_iter().map(|j| (series[j].0.abs_diff(t), series[j].1)).min_by_key(|row| row.0)?;
    (dt <= window).then_some(value)
}

fn max_in_window(series: &[(u64, f64)], t: u64, window: u64) -> Option<f64> {
    let start = series.partition_point(|row| row.0 < t.saturating_sub(window));
    let end = series.partition_point(|row| row.0 <= t.saturating_add(window));
    series[start..end].iter().map(|row| row.1).filter(|v| v.is_finite() && *v > 0.0).reduce(f64::max)
}

/// `magnitude` gives |FFT|/N with a Hann window. WebTools FilterReview scales the same FFT by 2/N
/// and by 1/mean(window) = 2, so its amplitude is 4 times this.
const WEBTOOLS_AMPLITUDE: f64 = 4.0;

/// 20·log10 of the amplitude in the logged gyro units, as WebTools FilterReview draws it.
fn db_abs(mag: f64) -> f64 {
    20.0 * (mag * WEBTOOLS_AMPLITUDE).max(1e-9).log10()
}

fn db_rel(amp: f64, reference: f64) -> f64 {
    if amp <= 1e-12 || reference <= 1e-12 {
        return -80.0;
    }
    (20.0 * (amp / reference).log10()).clamp(-80.0, 40.0)
}

fn width_db(mag: &[f64], peak_i: usize, rate: f64, n: usize, db: f64) -> f64 {
    let floor = mag.get(peak_i).copied().unwrap_or(0.0) * 10f64.powf(-db / 20.0);
    let mut left = peak_i;
    while left > 0 && mag[left] >= floor {
        left -= 1;
    }
    let mut right = peak_i;
    while right + 1 < mag.len() && mag[right] >= floor {
        right += 1;
    }
    rate * (right.saturating_sub(left)) as f64 / n as f64
}

impl GyroBatch {
    fn series(&self) -> Option<[Vec<f64>; 3]> {
        if self.parts.is_empty() {
            return None;
        }
        let mut out = [Vec::new(), Vec::new(), Vec::new()];
        for (step, seq) in (0..self.parts.len() as u16).enumerate() {
            let Some(part) = self.parts.get(&seq) else { return None };
            if step != seq as usize {
                return None;
            }
            for axis in 0..3 {
                out[axis].extend_from_slice(&part[axis]);
            }
        }
        for axis in &mut out {
            axis.truncate(self.count.min(8192));
            if axis.len() < 32 {
                return None;
            }
        }
        Some(out)
    }
}

fn next_pow2(n: usize) -> usize {
    n.next_power_of_two()
}

fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = 2.0 * std::f64::consts::PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let mut i = 0;
        while i < n {
            let mut w_re = 1.0;
            let mut w_im = 0.0;
            for k in 0..len / 2 {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + len / 2] * w_re - im[i + k + len / 2] * w_im;
                let v_im = re[i + k + len / 2] * w_im + im[i + k + len / 2] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + len / 2] = u_re - v_re;
                im[i + k + len / 2] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

const LINE_POINTS: usize = 1200;
const HEAT_BINS: usize = 160;
const HEAT_COLS: usize = 200;

pub fn gyro_picture(id: &str, kind: &str, spec: &Value) -> Value {
    if id.is_empty() {
        return json!({ "ok": false, "error": "file is required. file is an id from list_logs, or local.id from vehicle_logs." });
    }
    let bytes = match read_id(id) {
        Ok(bytes) => bytes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    picture_bytes(&bytes, kind, spec)
}

fn picture_bytes(bytes: &[u8], kind: &str, spec: &Value) -> Value {
    let mut scan = scan_gyro(bytes);
    scan.notch.sort_by_key(|row| row.0);
    let views = classify_captures(&scan.groups, &scan.parms, &scan.source);
    if views.is_empty() {
        return json!({ "ok": false, "error": "no gyro batch (ISBH, ISBD) or raw IMU (GYR) in this log" });
    }
    let title = spec.get("title").and_then(Value::as_str).unwrap_or("").trim();
    let primary_id = views[0]["instance"].as_u64().unwrap_or(0);
    let post_id = views.iter()
        .find(|view| view["capture"].as_str() == Some("post-filter"))
        .and_then(|view| view["instance"].as_u64());
    let built = match kind {
        "spectrum" => {
            let Some(primary) = scan.groups.get(&primary_id) else {
                return json!({ "ok": false, "error": "no gyro batch in this log" });
            };
            let tracked = tracked_notch_hz(primary, &scan.notch);
            spectrum_chart(primary, post_id.and_then(|id| scan.groups.get(&id)), &scan.parms, tracked, title)
        }
        "spectrogram" => {
            let Some(primary) = scan.groups.get(&primary_id) else {
                return json!({ "ok": false, "error": "no gyro batch in this log" });
            };
            spectrogram_chart(primary, &scan.notch, title)
        }
        _ => return json!({ "ok": false, "error": "kind is spectrum or spectrogram." }),
    };
    let Some((title, chart, note)) = built else {
        return json!({ "ok": false, "error": "no gyro batch in this log" });
    };
    let mut out = json!({
        "ok": true,
        "title": title,
        "chart": chart,
        "note": note,
    });
    if let Some(slug) = chart_slug(spec) {
        out["slug"] = json!(slug);
        out["chart"]["slug"] = json!(slug);
    }
    out
}

fn spectrum_chart(group: &GyroGroup, post: Option<&GyroGroup>, parms: &BTreeMap<String, f64>, tracked: Option<f64>, title: &str) -> Option<(String, Value, String)> {
    let mut lines = Vec::new();
    let mut x0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
        let Some((x, y)) = axis_line(group, axis) else { continue };
        if let (Some(first), Some(last)) = (x.first(), x.last()) {
            x0 = x0.min(*first);
            x1 = x1.max(*last);
        }
        // Before the filters is the faint dashed reference when the filtered capture is there too.
        if post.is_some() {
            lines.push(json!({ "name": format!("{name} pre-filter"), "x": x, "y": y, "hue": axis, "dash": "dash", "faint": true }));
        } else {
            lines.push(json!({ "name": name, "x": x, "y": y, "hue": axis }));
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut note = String::from(note!(
        "The chart is drawn under the reply. The samples themselves are not in this text.",
        "x is frequency in Hz across the FFT bins. X, Y, and Z are the amplitude on each gyro axis in dB, 20·log10 of the logged gyro units, averaged over every batch with a Hann window as WebTools FilterReview does. They are absolute, not against a peak; below 20 Hz is the aircraft's own motion.",
    ));
    if let Some(post) = post {
        let mut filtered = false;
        for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
            let Some((x, y)) = axis_line(post, axis) else { continue };
            lines.push(json!({ "name": format!("{name} post-filter"), "x": x, "y": y, "hue": axis }));
            filtered = true;
        }
        if filtered {
            note.push_str("The faint dashed lines, named pre-filter, are the raw capture; the solid lines, named post-filter, are that scale on the filtered capture, what reaches the controller.\n");
        }
    }
    let mut filter_line = None;
    let mut marks: Vec<Value> = Vec::new();
    if x0.is_finite() && x1 > x0 {
        if let Some((notched, open)) = harmonic_marks(parms, tracked, x1) {
            let segments = |hz: &[f64]| -> (Vec<Value>, Vec<Value>) {
                let mut x = Vec::new();
                let mut y = Vec::new();
                for f in hz {
                    x.extend([json!((f * 10.0).round() / 10.0), json!((f * 10.0).round() / 10.0), Value::Null]);
                    y.extend([json!(-62.0), json!(4.0), Value::Null]);
                }
                (x, y)
            };
            if !notched.is_empty() {
                let (x, y) = segments(&notched);
                marks.push(json!({ "name": "harmonic, notched", "x": x, "y": y, "hue": 5, "faint": true }));
            }
            if !open.is_empty() {
                let (x, y) = segments(&open);
                marks.push(json!({ "name": "harmonic, not notched", "x": x, "y": y, "hue": 3, "dash": "dash", "faint": true }));
            }
            if !marks.is_empty() {
                note.push_str("Vertical lines mark each multiple of the motor frequency the notch follows: harmonic, notched where INS_HNTCH_HMNCS covers it, harmonic, not notched where only the low-pass attenuates it. ");
            }
        }
        if let Some((x, y, parts)) = filter_curve(parms, tracked, group.rate, x0, x1) {
            filter_line = Some(json!({ "name": "filters", "x": x, "y": y, "hue": 5, "dash": "dot" }));
            note.push_str(&format!(
                "The dotted line, on the right axis, is the gain of the gyro filters in dB ({}), like the WebTools FilterReview Bode plot: 0 passes, lower attenuates. It is computed from the parameters in the log, not measured. ",
                parts.join(", "),
            ));
            if let Some(hz) = tracked {
                note.push_str(&format!("A dynamic notch sits where it tracked in flight, the median {hz:.1} Hz from FTNS. "));
            }
        }
    }
    let title = if title.is_empty() { "spectrum".to_string() } else { title.to_string() };
    Some((title.clone(), json!({
        "title": title,
        "x_label": "Hz",
        "axes": match filter_line {
            Some(line) => {
                let mut right = marks;
                right.push(line);
                json!([{ "label": "amplitude, dB", "lines": lines }, { "label": "filters, dB", "lines": right, "range": [-62.0, 4.0], "dtick": 10 }])
            }
            None => json!([{ "label": "amplitude, dB", "lines": lines }]),
        },
    }), note))
}

fn spectrogram_chart(group: &GyroGroup, notch: &[(u64, f64)], title: &str) -> Option<(String, Value, String)> {
    let (x, y, z, top) = heat_matrix(group)?;
    let mut note = String::from(note!(
        "The chart is drawn under the reply. The samples themselves are not in this text.",
        "x is seconds from the first batch, y is frequency in Hz. Color is the amplitude in dB, 20·log10 of the logged gyro units, as WebTools FilterReview draws it. The color scale runs 50 dB down from the loudest cell from 20 Hz up; below 20 Hz is the aircraft's own motion.",
    ));
    let mut axes = Vec::new();
    if let Some((nx, ny)) = notch_line(group, notch) {
        axes.push(json!({ "label": "Hz", "lines": [{ "name": "notch", "x": nx, "y": ny }] }));
        note.push_str("notch is the notch frequency the log recorded.\n");
    }
    let title = if title.is_empty() { "spectrogram".to_string() } else { title.to_string() };
    Some((title.clone(), json!({
        "title": title,
        "x_label": "s",
        "heatmap": {
            "y_label": "Hz",
            "z_label": "dB",
            "z_min": top - 50.0,
            "z_max": top,
            "x": x,
            "y": y,
            "z": z,
        },
        "axes": axes,
    }), note))
}

fn axis_line(group: &GyroGroup, axis: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    let spec = group.spec.get(axis)?;
    let used = group.used.max(1) as f64;
    let n = (group.fft_n / 2).min(spec.len());
    if n < 2 {
        return None;
    }
    let (min_bin, max_bin) = display_bins(n);
    let span = (max_bin - min_bin).max(1);
    let cells = span.min(LINE_POINTS);
    let mut x = Vec::with_capacity(cells);
    let mut y = Vec::with_capacity(cells);
    for cell in 0..cells {
        let from = min_bin + span * cell / cells;
        let to = (min_bin + span * (cell + 1) / cells).max(from + 1).min(n);
        let mut best_i = from;
        let mut best = 0.0;
        for i in from..to {
            let mag = spec.get(i).copied().unwrap_or(0.0) / used;
            if mag >= best {
                best = mag;
                best_i = i;
            }
        }
        x.push((group.rate * best_i as f64 / group.fft_n as f64 * 10.0).round() / 10.0);
        y.push((db_abs(best) * 10.0).round() / 10.0);
    }
    (x.len() >= 2).then_some((x, y))
}

/// Multiples of the motor frequency the notch follows, up to `top` Hz: those a harmonic notch
/// covers and those it does not.
fn harmonic_marks(parms: &BTreeMap<String, f64>, tracked: Option<f64>, top: f64) -> Option<(Vec<f64>, Vec<f64>)> {
    let setup = notch_setup(parms, "HNTCH")?;
    let base = if setup.dynamic { tracked.unwrap_or(setup.freq) } else { setup.freq };
    if base <= 0.0 {
        return None;
    }
    let mut notched = Vec::new();
    let mut open = Vec::new();
    for n in 1..=8u32 {
        let hz = base * n as f64;
        if hz > top {
            break;
        }
        if setup.harmonics & (1 << (n - 1)) != 0 {
            notched.push(hz);
        } else {
            open.push(hz);
        }
    }
    Some((notched, open))
}

/// The median notch frequency the log recorded (FTNS) over this capture's batches.
fn tracked_notch_hz(group: &GyroGroup, notch: &[(u64, f64)]) -> Option<f64> {
    let (Some(first), Some(last)) = (group.frames.iter().map(|f| f.time_us).min(), group.frames.iter().map(|f| f.time_us).max()) else {
        return None;
    };
    let mut values: Vec<f64> = notch.iter().filter(|(t, v)| *t >= first && *t <= last && *v > 0.0).map(|(_, v)| *v).collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(values[values.len() / 2])
}

/// The gyro filters' combined response in dB across [x0, x1]: each enabled harmonic of each
/// harmonic notch (Q fixed across harmonics, so the width scales with the centre) and the static
/// low-pass INS_GYRO_FILTER. A dynamic notch is centred where it tracked.
fn filter_curve(parms: &BTreeMap<String, f64>, tracked: Option<f64>, rate: f64, x0: f64, x1: f64) -> Option<(Vec<f64>, Vec<f64>, Vec<String>)> {
    let mut notches: Vec<(f64, f64, f64)> = Vec::new();
    let mut parts = Vec::new();
    for (prefix, label) in [("HNTCH", "harmonic notch"), ("HNTC2", "second harmonic notch")] {
        let Some(setup) = notch_setup(parms, prefix) else { continue };
        let base = if setup.dynamic { tracked.unwrap_or(setup.freq) } else { setup.freq };
        let mut any = false;
        for bit in 0..16 {
            if setup.harmonics & (1 << bit) == 0 {
                continue;
            }
            let center = base * (bit as f64 + 1.0);
            if center >= rate * 0.5 {
                continue;
            }
            notches.push((center, center * setup.bw / setup.freq, setup.att));
            any = true;
        }
        if any {
            parts.push(label.to_string());
        }
    }
    let lpf = parms.get("INS_GYRO_FILTER").copied().filter(|hz| *hz > 0.0 && *hz < rate * 0.5);
    if let Some(hz) = lpf {
        parts.push(format!("low-pass {hz:.0} Hz"));
    }
    if parts.is_empty() {
        return None;
    }
    let points = 600;
    let mut x = Vec::with_capacity(points);
    let mut y = Vec::with_capacity(points);
    for i in 0..points {
        let f = x0 + (x1 - x0) * i as f64 / (points - 1) as f64;
        let mut gain: f64 = 1.0;
        for (center, bw, att) in &notches {
            gain *= notch_response_att(*center, *bw, *att, rate, f).0;
        }
        if let Some(hz) = lpf {
            gain *= lpf_response(hz, rate, f).0;
        }
        let db = if gain <= 1e-6 { -120.0 } else { 20.0 * gain.log10() };
        x.push((f * 10.0).round() / 10.0);
        y.push((db.max(-60.0) * 10.0).round() / 10.0);
    }
    Some((x, y, parts))
}

struct NotchSetup {
    freq: f64,
    bw: f64,
    att: f64,
    harmonics: u32,
    dynamic: bool,
}

fn notch_setup(parms: &BTreeMap<String, f64>, prefix: &str) -> Option<NotchSetup> {
    let enable = parms.get(&format!("INS_{prefix}_ENABLE")).copied()?;
    if enable < 0.5 {
        return None;
    }
    let freq = parms.get(&format!("INS_{prefix}_FREQ")).copied()?;
    let bw = parms.get(&format!("INS_{prefix}_BW")).copied()?;
    if !(10.0..=495.0).contains(&freq) || !(5.0..=250.0).contains(&bw) {
        return None;
    }
    let att = parms.get(&format!("INS_{prefix}_ATT")).copied().filter(|value| (5.0..=50.0).contains(value)).unwrap_or(40.0);
    let harmonics = parms.get(&format!("INS_{prefix}_HMNCS")).copied().map(|value| value.round().max(0.0) as u32).unwrap_or(1);
    if harmonics == 0 {
        return None;
    }
    let dynamic = parms.get(&format!("INS_{prefix}_MODE")).copied().is_some_and(|mode| mode.round() as i32 != 0);
    Some(NotchSetup { freq, bw, att, harmonics, dynamic })
}

fn heat_matrix(group: &GyroGroup) -> Option<(Vec<f64>, Vec<f64>, Vec<Vec<f64>>, f64)> {
    if group.frames.is_empty() {
        return None;
    }
    let mut order: Vec<usize> = (0..group.frames.len()).collect();
    order.sort_by_key(|&index| group.frames[index].time_us);
    let cells = group.frames[order[0]].amp.len();
    if cells < 2 {
        return None;
    }
    let y = heat_hz(group.rate, group.fft_n, cells);
    if y.len() != cells {
        return None;
    }
    let picked = take_indexes(order.len(), HEAT_COLS);
    let t0 = group.frames[order[picked[0]]].time_us;
    let mut x = Vec::new();
    let mut columns = Vec::new();
    let mut loud = 0.0f64;
    for index in picked {
        let frame = &group.frames[order[index]];
        if frame.amp.len() != cells {
            continue;
        }
        loud = loud.max(frame.amp.iter().zip(&y).filter(|(_, hz)| **hz >= 20.0).map(|(amp, _)| *amp).fold(0.0, f64::max));
        x.push((frame.time_us.saturating_sub(t0) as f64 / 1e6 * 100.0).round() / 100.0);
        columns.push(&frame.amp);
    }
    if x.is_empty() {
        return None;
    }
    let z = (0..cells).map(|bin| {
        columns.iter().map(|column| (db_abs(column[bin]) * 10.0).round() / 10.0).collect()
    }).collect();
    let top = (db_abs(loud) / 5.0).ceil() * 5.0;
    Some((x, y, z, top))
}

fn notch_line(group: &GyroGroup, notch: &[(u64, f64)]) -> Option<(Vec<f64>, Vec<f64>)> {
    if notch.is_empty() || group.frames.is_empty() {
        return None;
    }
    let mut order: Vec<usize> = (0..group.frames.len()).collect();
    order.sort_by_key(|&index| group.frames[index].time_us);
    let picked = take_indexes(order.len(), HEAT_COLS);
    let t0 = group.frames[order[picked[0]]].time_us;
    let mut x = Vec::new();
    let mut y = Vec::new();
    for index in picked {
        let frame = &group.frames[order[index]];
        let Some(hz) = nearest(notch, frame.time_us, 500_000) else { continue };
        x.push((frame.time_us.saturating_sub(t0) as f64 / 1e6 * 100.0).round() / 100.0);
        y.push((hz * 10.0).round() / 10.0);
    }
    (x.len() >= 2).then_some((x, y))
}

fn heat_amps(mags: &[Vec<f64>; 3]) -> Vec<f64> {
    let n = mags[0].len();
    if n < 2 {
        return Vec::new();
    }
    let (min_bin, max_bin) = display_bins(n);
    let span = (max_bin - min_bin).max(1);
    let cells = span.min(HEAT_BINS);
    let mut out = vec![0.0; cells];
    for cell in 0..cells {
        let from = min_bin + span * cell / cells;
        let to = (min_bin + span * (cell + 1) / cells).max(from + 1).min(n);
        let mut peak = 0.0;
        for i in from..to {
            let value = mags[0][i]
                .max(mags[1].get(i).copied().unwrap_or(0.0))
                .max(mags[2].get(i).copied().unwrap_or(0.0));
            if value > peak {
                peak = value;
            }
        }
        out[cell] = peak;
    }
    out
}

fn heat_hz(rate: f64, fft_n: usize, cells: usize) -> Vec<f64> {
    let (min_bin, max_bin) = display_bins(fft_n / 2);
    let span = (max_bin - min_bin).max(1);
    (0..cells).map(|cell| {
        let from = min_bin + span * cell / cells;
        let to = (min_bin + span * (cell + 1) / cells).max(from + 1);
        let mid = (from as f64 + (to.saturating_sub(1)) as f64) / 2.0;
        (rate * mid / fft_n as f64 * 10.0).round() / 10.0
    }).collect()
}

/// The bins a chart draws: from the first above DC, as WebTools does. Below 20 Hz is the aircraft's
/// own motion; it is drawn but does not set the spectrogram's colour range.
fn display_bins(bin_count: usize) -> (usize, usize) {
    let last = bin_count.saturating_sub(1);
    (1.min(last), last.max(1))
}

fn take_indexes(count: usize, cap: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    if count <= cap {
        return (0..count).collect();
    }
    let mut indexes: Vec<usize> = (0..cap).map(|i| i * (count - 1) / (cap - 1)).collect();
    indexes.dedup();
    indexes
}
