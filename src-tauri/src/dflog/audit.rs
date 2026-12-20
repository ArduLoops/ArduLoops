// Hardware report, crash detection and flight safety diagnostics from DataFlash logs.

/// Summary of an identified safety issue.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AuditIssue {
    pub severity: String, // "critical", "warning", "info"
    pub category: String, // "vibration", "power", "ekf", "crash", "hardware", "gps", "motors", "safety"
    pub message: String,
    pub recommendation: String,
}

/// Attitude error that counts as control lost: ArduPilot's crash check angle, held for this long.
const ATT_LOST_DEG: f64 = 30.0;
const ATT_LOST_S: f64 = 1.0;

/// LogEvent ids of ArduCopter's land detector (Copter::set_land_complete logs each change).
const EV_LAND_COMPLETE: u64 = 18;
const EV_NOT_LANDED: u64 = 28;

/// VIBE limits of ArduPilot's "Measuring Vibration" page, read on the 95th percentile of the
/// in-flight samples so that a hard landing or one gust is not the level.
const VIBE_WARN: f64 = 30.0;
const VIBE_CRIT: f64 = 60.0;
const VIBE_PERCENTILE: f64 = 95.0;
/// Clip counts: "low numbers (<100) are likely ok especially if they occur during hard landings".
const CLIP_WARN: u64 = 100;

/// XKF4/NKF4 SV, SP, SH and SM are square roots of the innovation test ratios: above 1 the
/// measurement is rejected. Copter's EKF check acts on 1 s of bad variances
/// (EKF_CHECK_ITERATIONS_MAX 10 at 10 Hz); a shorter rejection is reported as info.
const EKF_REJECT_HELD_S: f64 = 1.0;
/// nav_filter_status bit 14 (gps_glitching) in XKF4.SS.
const EKF_SS_GPS_GLITCHING: u64 = 1 << 14;
/// NavFilterFaultBit 0 and 1 in XKF4.FS: attitude or velocity estimate is NaN.
const EKF_FS_NAN: u64 = 1 | 2;

/// Board voltage range ArduPilot's arming check accepts: BRD_VBUS_MIN (default
/// BOARD_CONFIG_BOARD_VOLTAGE_MIN 4.3 V; 0 turns the check off) to AP_ARMING_BOARD_VOLTAGE_MAX 5.8 V.
const VBUS_MIN_DEFAULT: f64 = 4.3;
const VBUS_MAX: f64 = 5.8;
/// POWR.Flags bits (AP_HAL::AnalogIn::PowerStatusFlag).
const POWER_USB_CONNECTED: u64 = 4;
const POWER_OVERCURRENT: u64 = 8 | 16;

/// Battery limits from FlightMD: sag at the peak load per cell, and the current held for 1 s
/// against BATTn_CAPACITY. ArduPilot sets no limit for either.
const SAG_WARN_PER_CELL: f64 = 0.5;
const SAG_CRIT_PER_CELL: f64 = 1.0;
const C_RATE_WARN: f64 = 30.0;
/// The highest voltage of a charged cell (high-voltage LiPo). The cell count is at least the
/// resting voltage over this: a 10.5 V pack cannot be 2S.
const CELL_MAX_V: f64 = 4.35;
/// GPS HDop is judged on its median over 2 s, as FlightMD does, so one sample is not the level.
const HDOP_HELD_US: u64 = 2_000_000;

/// The `p`th percentile of `values`, interpolated between neighbours (as numpy's default).
fn percentile_lerp(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let rank = p / 100.0 * (v.len() - 1) as f64;
    let (lo, hi) = (rank.floor() as usize, rank.ceil() as usize);
    Some(v[lo] + (v[hi] - v[lo]) * (rank - lo as f64))
}

/// The highest median of the samples within `window_us` around each sample, and its time:
/// the level that held for that long rather than one sample.
fn sustained_peak(samples: &[(u64, f64)], window_us: u64) -> Option<(u64, f64)> {
    let mut samples = samples.to_vec();
    samples.sort_by_key(|s| s.0);
    let samples = samples.as_slice();
    let half = window_us / 2;
    let (mut lo, mut hi) = (0usize, 0usize);
    let mut best: Option<(u64, f64)> = None;
    for &(t, _) in samples {
        while samples[lo].0 + half < t { lo += 1; }
        while hi < samples.len() && samples[hi].0 <= t + half { hi += 1; }
        let window: Vec<f64> = samples[lo..hi].iter().map(|s| s.1).collect();
        let median = percentile_lerp(&window, 50.0)?;
        if best.is_none_or(|(_, b)| median > b) {
            best = Some((t, median));
        }
    }
    best
}

/// Parameter prefix of battery instance `index` (0-based): BATT_, BATT2_ .. BATT9_, then BATTA_.
fn batt_prefix(index: usize) -> String {
    match index {
        0 => "BATT_".to_string(),
        1..=8 => format!("BATT{}_", index + 1),
        _ => format!("BATT{}_", (b'A' + (index - 9) as u8) as char),
    }
}

/// What one battery instance logged in flight.
#[derive(Default)]
struct BatSeen {
    /// (TimeUS, VoltR - Volt): the sag ArduPilot's own resistance estimate gives at that current.
    sag: Vec<(u64, f64)>,
    current: Vec<(u64, f64)>,
    max_rest_v: f64,
    max_res: f64,
}

/// XKF4 / NKF4 of the primary core while armed.
#[derive(Default)]
struct EkfSeen {
    samples: usize,
    max_ratio: f64,
    reject_since: Option<u64>,
    last_us: u64,
    rejected: usize,
    /// Longest rejection: (start, seconds, peak ratio in it).
    longest: Option<(u64, f64, f64)>,
    run_peak: f64,
    glitching: usize,
    first_glitch_us: u64,
    nan_faults: usize,
    first_nan_us: u64,
}

impl EkfSeen {
    fn add(&mut self, us: u64, ratio: f64, ss: Option<u64>, fs: Option<u64>) {
        self.samples += 1;
        self.max_ratio = self.max_ratio.max(ratio);
        if ratio > 1.0 {
            self.rejected += 1;
            self.reject_since.get_or_insert(us);
            self.run_peak = self.run_peak.max(ratio);
        } else {
            self.close_run(us);
        }
        self.last_us = us;
        if ss.is_some_and(|ss| ss & EKF_SS_GPS_GLITCHING != 0) {
            if self.glitching == 0 { self.first_glitch_us = us; }
            self.glitching += 1;
        }
        if fs.is_some_and(|fs| fs & EKF_FS_NAN != 0) {
            if self.nan_faults == 0 { self.first_nan_us = us; }
            self.nan_faults += 1;
        }
    }

    /// Ends a rejection at `us`, the first sample that was accepted again (or the last one seen).
    fn close_run(&mut self, us: u64) {
        if let Some(since) = self.reject_since.take() {
            let held = us.saturating_sub(since) as f64 / 1e6;
            if self.longest.is_none_or(|(_, h, _)| held > h) {
                self.longest = Some((since, held, self.run_peak));
            }
            self.run_peak = 0.0;
        }
    }
}

/// IMU instances ArduPilot stores parameters for (INS_MAX_INSTANCES with the two auxiliary ones).
const INS_INSTANCES: usize = 5;
/// AccelCalibrator::accept_result: an offset above 1 g or a scale outside 0.8..1.2 fails the calibration.
const ACC_OFFS_MAX: f64 = 9.80665;
const ACC_SCAL_MIN: f64 = 0.8;
const ACC_SCAL_MAX: f64 = 1.2;

/// Parameter names of IMU instance `index` (0-based), as AP_InertialSensor names them:
/// INS_ACCOFFS_X, INS_ACC2OFFS_X, INS_TCAL2_TMIN for the first three; INS4_ACCOFFS_X, INS4_TCAL_TMIN for the others.
struct InsParamNames {
    acc_id: String,
    acc_offs: [String; 3],
    acc_scal: [String; 3],
    tcal_enable: String,
    tcal_tmin: String,
    tcal_tmax: String,
    tcal_acc: Vec<String>,
    tcal_gyr: Vec<String>,
}

fn ins_param_names(index: usize) -> InsParamNames {
    let n = index + 1;
    let (prefix, num, tcal_num) = match n {
        1 => ("INS".to_string(), String::new(), "1".to_string()),
        2 | 3 => ("INS".to_string(), n.to_string(), n.to_string()),
        _ => (format!("INS{n}"), String::new(), String::new()),
    };
    let acc = format!("{prefix}_ACC{num}");
    let tcal = format!("{prefix}_TCAL{tcal_num}_");
    let xyz = |base: &str| ["X", "Y", "Z"].map(|a| format!("{base}{a}"));
    let coeffs = |kind: &str| (1..=3).flat_map(|k| xyz(&format!("{tcal}{kind}{k}_"))).collect();
    InsParamNames {
        acc_id: format!("{acc}_ID"),
        acc_offs: xyz(&format!("{acc}OFFS_")),
        acc_scal: xyz(&format!("{acc}SCAL_")),
        tcal_enable: format!("{tcal}ENABLE"),
        tcal_tmin: format!("{tcal}TMIN"),
        tcal_tmax: format!("{tcal}TMAX"),
        tcal_acc: coeffs("ACC"),
        tcal_gyr: coeffs("GYR"),
    }
}

/// What the IMU messages of one instance showed while armed, or in the whole log when it has no arming.
#[derive(Clone, Copy, Default)]
struct ImuSeen {
    samples: usize,
    temp_min: Option<(f64, u64)>,
    temp_max: Option<(f64, u64)>,
    acc_unhealthy: usize,
    gyr_unhealthy: usize,
    first_acc_unhealthy_us: u64,
    first_gyr_unhealthy_us: u64,
}

pub fn audit_bytes(bytes: &[u8]) -> Value {
    let formats = parse_formats(bytes);
    if formats.is_empty() {
        return json!({ "ok": false, "error": "No message format headers found in log" });
    }

    // Flight phases. Armed time comes from ARM or the Armed/Disarmed events; in-air time is armed
    // time between ArduCopter's NotLanded and LandComplete events. A log without those events
    // (Plane, Rover, an older Copter) is in the air while armed, and a log with no arming at all
    // is judged as a whole.
    let mut has_arming = false;
    let mut first_land_event: Option<bool> = None;
    // true when the first arming record is an arm, false when it is a disarm.
    let mut first_arm_event: Option<bool> = None;
    let mut incomplete = false;
    walk_only(bytes, &formats, &["ARM", "EV"], |fmt, _, values| {
        if fmt.name == "ARM" {
            if let Some(state) = field_u64(fmt, values, "ArmState") {
                has_arming = true;
                first_arm_event.get_or_insert(state == 1);
            }
        } else {
            match field_u64(fmt, values, "Id") {
                Some(id @ (10 | 11 | 15)) => {
                    has_arming = true;
                    if id != 15 {
                        first_arm_event.get_or_insert(id == 10);
                    }
                }
                Some(EV_LAND_COMPLETE) if first_land_event.is_none() => first_land_event = Some(true),
                Some(EV_NOT_LANDED) if first_land_event.is_none() => first_land_event = Some(false),
                _ => {}
            }
        }
    }, &mut incomplete);
    // The land detector logs only changes: before its first event the vehicle was in the other state.
    let land_known = first_land_event.is_some();
    let mut landed = first_land_event.is_some_and(|first| !first);
    let in_air = |armed: bool, landed: bool| !has_arming || (armed && !(land_known && landed));
    let mut in_air_since: Option<u64> = None;
    let mut in_air_total_us = 0u64;
    let mut last_us = 0u64;

    let mut firmware_version = String::new();
    let mut frame_type = String::new();
    let mut parms: BTreeMap<String, f64> = BTreeMap::new();
    let mut messages: Vec<String> = Vec::new();

    // Arming state tracking. ArduPilot logs arming only when it changes: a log whose first record
    // of it is a disarm started while the vehicle was armed, for example a log file that a long
    // flight rotated.
    let armed_from_start = first_arm_event == Some(false);
    let mut is_armed = false;
    let mut first_armed_us = 0u64;
    let mut last_disarmed_us = 0u64;
    let mut armed_time_total_us = 0u64;
    let mut last_armed_start_us = 0u64;

    // Vibrations & clipping
    let mut max_vibe_x = 0.0f64;
    let mut max_vibe_y = 0.0f64;
    let mut max_vibe_z = 0.0f64;
    let mut worst_vibe_us = 0u64;
    // VIBE per IMU in flight: the worst axis of each sample, and how far the running clip
    // counter rose between in-flight samples. VIBE.IMU and VIBE.Clip since 4.1; an older log
    // writes one VIBE with Clip0..Clip2 for three IMUs.
    let mut vibe_levels: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    let mut clip_prev: BTreeMap<usize, (u64, bool)> = BTreeMap::new();
    let mut clips: BTreeMap<usize, u64> = BTreeMap::new();
    let mut worst_clip_us = 0u64;

    // Power (5V rail Vcc & Battery)
    let mut min_vcc = 100.0f64;
    let mut max_vcc = 0.0f64;
    let mut min_vcc_us = 0u64;
    let mut count_vcc = 0usize;
    let mut max_vcc_us = 0u64;
    let mut overcurrent = 0usize;
    let mut first_overcurrent_us = 0u64;
    let mut min_batt_v = 100.0f64;
    let mut min_batt_v_armed = 100.0f64;
    let mut max_batt_curr = 0.0f64;
    let mut batteries: BTreeMap<usize, BatSeen> = BTreeMap::new();

    // GPS (tracked overall and in-flight while armed)
    let mut overall_lowest_fix = 10u64;
    let mut armed_min_fix = 10u64;
    let mut armed_min_sats = 100u64;
    let mut hdop_samples: Vec<(u64, f64)> = Vec::new();
    let mut gps_samples = 0usize;
    let mut gps_had_3d = false;
    let mut first_gps_degrade_us = 0u64;
    let mut had_gps_fix_armed = false;
    let mut gps_glitches = 0usize;

    // EKF metrics and events
    let mut first_ekf_spike_us = 0u64;
    // The primary core of each EKF's XKF4-style message while armed, by message name.
    let mut ekf_seen: BTreeMap<String, EkfSeen> = BTreeMap::new();
    let mut max_ekf_vel = 0.0f64;
    let mut max_ekf_pos = 0.0f64;
    let mut max_ekf_hgt = 0.0f64;
    let mut max_ekf_mag = 0.0f64;
    let mut ekf_lane_switches = Vec::new();
    let mut ekf_errors = 0usize;
    let mut ekf_failsafes = 0usize;
    let mut ekf_yaw_resets = 0usize;
    // EKF3 aligns its yaw once in flight after takeoff ("in-flight yaw alignment complete"); the
    // EKFYawReset event at that moment is that alignment, not a reset away from a wrong heading.
    let mut yaw_reset_us: Vec<u64> = Vec::new();
    let mut yaw_alignment_us: Vec<u64> = Vec::new();
    // Attitude error while armed: ATT actual against desired, as ArduPilot's crash check measures it.
    let mut att_err_since: Option<u64> = None;
    let mut att_err_max = 0.0f64;
    let mut control_lost: Option<(u64, f64, f64)> = None;
    let mut ekf_alt_resets = 0usize;

    // Motors & actuators
    let mut motor_saturation_count = 0usize;
    let mut first_motor_saturation_us = 0u64;
    let mut last_motor_saturation_us = 0u64;
    // The throttle the controller asked for (CTUN.ThO, 0..1) at the saturated samples, in any mode: outputs at their
    // ceiling under a full throttle demand are that demand, and under a demand near hover they are a missing margin.
    let mut last_pilot_throttle: Option<f64> = None;
    // An output counts as saturated within 50 us of the log's own MOT_PWM_MAX; 2000 us where the log does not set one.
    let mut saturation_pwm = 1950.0f64;
    let (mut saturation_throttle_sum, mut saturation_throttle_count) = (0.0f64, 0usize);
    let mut hover_throttle_sum = 0.0f64;
    let mut hover_throttle_count = 0usize;
    let mut rcou_samples = 0usize;
    let mut att_armed_samples = 0usize;
    let mut mot_thh = None;

    // Crash & Watchdog
    let mut crash_detected = false;
    let mut crash_time_us = None;
    let mut watchdog_reset = false;

    // Event & error timelines
    let mut events: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let mut modes: Vec<(u64, String)> = Vec::new();

    // IMU temperature and health flags per instance
    let mut imu_seen = [ImuSeen::default(); INS_INSTANCES];
    // As for GPS: the figures before the first arming are dropped at that arming.
    let mut imu_armed_from_start = false;

    walk_only(bytes, &formats, &["ARM", "ATT", "BAT", "CTUN", "EKF4", "ERR", "EV", "GPS", "IMU", "IMU2", "IMU3", "MODE", "MOT", "MSG", "NKF4", "PARM", "PM", "POWR", "RCOU", "VER", "VIBE", "WDOG", "XKF4"], |fmt, _, values| {
        let us = time_us(fmt, values).unwrap_or(0);
        last_us = last_us.max(us);
        if armed_from_start && first_armed_us == 0 && us > 0 {
            is_armed = true;
            first_armed_us = us;
            last_armed_start_us = us;
            if in_air(true, landed) {
                in_air_since = Some(us);
            }
        }
        let flying = in_air(is_armed, landed);
        let armed_or_unknown = is_armed || !has_arming;

        if fmt.name.starts_with("IMU") {
            // IMU.I is the instance; a log from before 4.1 writes IMU2 and IMU3 instead.
            let inst = match fmt.name.as_str() {
                "IMU2" => 1,
                "IMU3" => 2,
                _ => field_u64(fmt, values, "I").unwrap_or(0) as usize,
            };
            if first_armed_us > 0 && !imu_armed_from_start {
                imu_armed_from_start = true;
                imu_seen = [ImuSeen::default(); INS_INSTANCES];
            }
            if inst < INS_INSTANCES && (is_armed || first_armed_us == 0) {
                let seen = &mut imu_seen[inst];
                seen.samples += 1;
                if let Some(t) = field_f64(fmt, values, "T") {
                    if seen.temp_min.is_none_or(|(m, _)| t < m) { seen.temp_min = Some((t, us)); }
                    if seen.temp_max.is_none_or(|(m, _)| t > m) { seen.temp_max = Some((t, us)); }
                }
                if field_u64(fmt, values, "AH") == Some(0) {
                    if seen.acc_unhealthy == 0 { seen.first_acc_unhealthy_us = us; }
                    seen.acc_unhealthy += 1;
                }
                if field_u64(fmt, values, "GH") == Some(0) {
                    if seen.gyr_unhealthy == 0 { seen.first_gyr_unhealthy_us = us; }
                    seen.gyr_unhealthy += 1;
                }
            }
        } else if fmt.name == "VER" {
            // VER.FWS is the same firmware line as the first MSG; a log can hold one without the other.
            if let Some(fws) = field_str(fmt, values, "FWS").filter(|f| !f.is_empty()) {
                firmware_version = fws;
            }
        } else if fmt.name == "MSG" {
            if let Some(msg) = field_str(fmt, values, "Message") {
                if firmware_version.is_empty() && (msg.contains("Ardu") || msg.contains("V4.") || msg.contains("V3.")) {
                    firmware_version = msg.clone();
                }
                if frame_type.is_empty() && (msg.contains("Frame") || msg.contains("QUAD") || msg.contains("HEXA") || msg.contains("OCTA") || msg.contains("HELI") || msg.contains("PLANE") || msg.contains("ROVER")) {
                    frame_type = msg.clone();
                }
                if msg.contains("yaw alignment complete") {
                    yaw_alignment_us.push(us);
                }
                if msg.contains("lane switch") || msg.contains("primary changed") {
                    ekf_errors += 1;
                    ekf_lane_switches.push(json!({ "time_us": us, "text": msg }));
                    if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                }
                if messages.len() < 30 {
                    messages.push(msg);
                }
            }
        } else if fmt.name == "PARM" {
            if let (Some(name), Some(val)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                parms.insert(name, val);
            }
        } else if fmt.name == "ARM" {
            if let Some(state) = field_u64(fmt, values, "ArmState") {
                if state == 1 && !is_armed {
                    is_armed = true;
                    last_armed_start_us = us;
                    if first_armed_us == 0 { first_armed_us = us; }
                } else if state == 0 && is_armed {
                    is_armed = false;
                    last_disarmed_us = us;
                    if last_armed_start_us > 0 {
                        armed_time_total_us += us.saturating_sub(last_armed_start_us);
                    }
                }
            }
        } else if fmt.name == "EV" {
            let id = field_u64(fmt, values, "Id").unwrap_or(0);
            let name = match id {
                10 => {
                    if !is_armed {
                        is_armed = true;
                        last_armed_start_us = us;
                        if first_armed_us == 0 { first_armed_us = us; }
                    }
                    "Armed"
                },
                11 => {
                    if is_armed {
                        is_armed = false;
                        last_disarmed_us = us;
                        if last_armed_start_us > 0 {
                            armed_time_total_us += us.saturating_sub(last_armed_start_us);
                        }
                    }
                    "Disarmed"
                },
                15 => {
                    if !is_armed {
                        is_armed = true;
                        last_armed_start_us = us;
                        if first_armed_us == 0 { first_armed_us = us; }
                    }
                    "AutoArmed"
                },
                17 => "LandCompleteMaybe",
                EV_LAND_COMPLETE => {
                    landed = true;
                    "LandComplete"
                },
                19 => {
                    gps_glitches += 1;
                    "LostGPS"
                },
                24 => {
                    crash_detected = true;
                    crash_time_us = Some(us);
                    "CrashDetected"
                },
                25 => "SetHome",
                EV_NOT_LANDED => {
                    landed = false;
                    "NotLanded"
                },
                30 => "AutoTuneInitialised",
                31 => "AutoTuneOff",
                33 => "AutoTuneSuccess",
                34 => "AutoTuneFailed",
                51 => "ParachuteReleased",
                54 => "MotorsEmergencyStopped",
                56 => "MotorsInterlockDisabled",
                57 => "MotorsInterlockEnabled",
                60 => {
                    ekf_alt_resets += 1;
                    "EKFAltReset"
                },
                62 => {
                    ekf_yaw_resets += 1;
                    // A reset on the ground before or between flights is not an in-flight one.
                    if is_armed {
                        yaw_reset_us.push(us);
                    }
                    if first_ekf_spike_us == 0 && us > 0 {
                        first_ekf_spike_us = us;
                    }
                    "EKFYawReset"
                },
                67 => "GPSPrimaryChanged",
                85 => "EK3SourcesSetToPrimary",
                86 => "EK3SourcesSetToSecondary",
                _ => "Event",
            };
            if events.len() < 30 {
                events.push(json!({ "time_us": us, "id": id, "name": name }));
            }
        } else if fmt.name == "VIBE" {
            let imu = field_u64(fmt, values, "IMU").unwrap_or(0) as usize;
            let counters: Vec<(usize, u64)> = match field_u64(fmt, values, "Clip") {
                Some(c) => vec![(imu, c)],
                None => (0..3).filter_map(|k| Some((k, field_u64(fmt, values, &format!("Clip{k}"))?))).collect(),
            };
            for (k, c) in counters {
                if let Some((prev, prev_flying)) = clip_prev.insert(k, (c, flying)) {
                    // A counter that drops has restarted; it is not a negative clip count.
                    if flying && prev_flying && c > prev {
                        *clips.entry(k).or_default() += c - prev;
                        if us > 0 { worst_clip_us = us; }
                    }
                }
            }
            if flying {
                let axes = ["VibeX", "VibeY", "VibeZ"].map(|a| field_f64(fmt, values, a).unwrap_or(0.0));
                max_vibe_x = max_vibe_x.max(axes[0]);
                max_vibe_y = max_vibe_y.max(axes[1]);
                max_vibe_z = max_vibe_z.max(axes[2]);
                let v_peak = axes[0].max(axes[1]).max(axes[2]);
                vibe_levels.entry(imu).or_default().push(v_peak);
                if v_peak >= max_vibe_x.max(max_vibe_y).max(max_vibe_z) && us > 0 {
                    worst_vibe_us = us;
                }
            }
        } else if fmt.name == "POWR" || fmt.name == "PM" {
            // The board voltage is POWR.Vcc. PM is read too for a log that carries Vcc there.
            // Only armed time counts, and not while USB powers the board: a bench supply says
            // nothing about the flight.
            let flags = field_u64(fmt, values, "Flags").unwrap_or(0);
            if armed_or_unknown && flags & POWER_OVERCURRENT != 0 {
                if overcurrent == 0 { first_overcurrent_us = us; }
                overcurrent += 1;
            }
            if let Some(vcc) = field_f64(fmt, values, "Vcc") {
                if vcc > 2.0 && vcc < 10.0 && armed_or_unknown && flags & POWER_USB_CONNECTED == 0 {
                    if vcc < min_vcc && us > 0 { min_vcc_us = us; }
                    if vcc > max_vcc && us > 0 { max_vcc_us = us; }
                    min_vcc = min_vcc.min(vcc);
                    max_vcc = max_vcc.max(vcc);
                    count_vcc += 1;
                }
            }
        } else if fmt.name == "BAT" {
            if let Some(v) = field_f64(fmt, values, "Volt") {
                if v > 1.0 {
                    min_batt_v = min_batt_v.min(v);
                    if is_armed {
                        min_batt_v_armed = min_batt_v_armed.min(v);
                    }
                }
            }
            if let Some(c) = field_f64(fmt, values, "Curr") {
                max_batt_curr = max_batt_curr.max(c);
            }
            // Per battery instance in flight: BAT.VoltR is ArduPilot's resting-voltage estimate,
            // Volt + Curr * Res (AP_BattMonitor_Backend::update_resistance_estimate).
            let volt = field_f64(fmt, values, "Volt").filter(|v| *v > 1.0);
            if let (true, Some(volt)) = (flying, volt) {
                let bat = batteries.entry(field_u64(fmt, values, "Inst").unwrap_or(0) as usize).or_default();
                if let Some(c) = field_f64(fmt, values, "Curr") {
                    bat.current.push((us, c));
                }
                if let Some(rest) = field_f64(fmt, values, "VoltR") {
                    bat.sag.push((us, (rest - volt).max(0.0)));
                    bat.max_rest_v = bat.max_rest_v.max(rest);
                } else {
                    bat.max_rest_v = bat.max_rest_v.max(volt);
                }
                bat.max_res = bat.max_res.max(field_f64(fmt, values, "Res").unwrap_or(0.0));
            }
        } else if fmt.name == "GPS" {
            // GPS.Status is the fix type since ArduPilot 3.x. FixType is read for an older log.
            let f = field_u64(fmt, values, "Status").or_else(|| field_u64(fmt, values, "FixType")).unwrap_or(0);
            let s = field_u64(fmt, values, "NSats").unwrap_or(0);
            let h = field_f64(fmt, values, "HDop").unwrap_or(99.0);
            if f > 0 { overall_lowest_fix = overall_lowest_fix.min(f); }

            // GPS quality in flight only: the fix being acquired on the pad is not a fault. A log
            // without arming is judged from its first 3D fix on.
            gps_had_3d |= f >= 3;
            if flying && (has_arming || gps_had_3d) {
                gps_samples += 1;
                if f > 0 { armed_min_fix = armed_min_fix.min(f); }
                if s > 0 { armed_min_sats = armed_min_sats.min(s); }
                // 99.99 and above are "no estimate"; HDop without a 3D fix is not judged.
                if f >= 3 && h > 0.0 && h < 50.0 { hdop_samples.push((us, h)); }

                if f >= 3 && s >= 8 && h < 2.0 {
                    had_gps_fix_armed = true;
                } else if had_gps_fix_armed && (f < 3 || s < 6 || h > 2.5) && first_gps_degrade_us == 0 && us > 0 {
                    first_gps_degrade_us = us;
                }
            }
        } else if fmt.name == "ERR" {
            // ERR.Subsys in ArduPilot logs; SubSys is read too for a log that spells it so.
            let sub = field_u64(fmt, values, "Subsys").or_else(|| field_u64(fmt, values, "SubSys")).unwrap_or(0);
            let code = field_u64(fmt, values, "ECode").unwrap_or(0);

            let sub_name = match sub {
                1 => "Main",
                2 => "Radio",
                3 => "Compass",
                5 => "Failsafe_Radio",
                6 => "Failsafe_Batt",
                7 => "Failsafe_GPS",
                8 => "Failsafe_GCS",
                9 => "Failsafe_Fence",
                10 => "Flight_Mode",
                11 => "GPS",
                12 => {
                    crash_detected = true;
                    if crash_time_us.is_none() { crash_time_us = Some(us); }
                    "Crash_Check"
                },
                15 => "Parachutes",
                16 => {
                    ekf_errors += 1;
                    if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    "EKF_Check"
                },
                17 => {
                    ekf_failsafes += 1;
                    if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    "Failsafe_EKF_INAV"
                },
                18 => "Baro",
                19 => "CPU",
                20 => "Failsafe_ADSB",
                21 => "Terrain",
                22 => "Navigation",
                24 => {
                    ekf_errors += 1;
                    if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    ekf_lane_switches.push(json!({ "time_us": us, "new_core": code }));
                    "EKF_Primary"
                },
                25 => "Thrust_Loss_Check",
                26 => "Failsafe_Sensors",
                29 => "Failsafe_Vibe",
                30 => "Internal_Error",
                _ => "Other",
            };

            if errors.len() < 25 {
                errors.push(json!({ "time_us": us, "subsys": sub_name, "code": code }));
            }
        } else if fmt.name == "XKF4" || fmt.name == "NKF4" || fmt.name == "EKF4" {
            let sv = field_f64(fmt, values, "SV").unwrap_or(0.0);
            let sp = field_f64(fmt, values, "SP").unwrap_or(0.0);
            let sh = field_f64(fmt, values, "SH").unwrap_or(0.0);
            let sm = field_f64(fmt, values, "SM").unwrap_or(0.0);

            max_ekf_vel = max_ekf_vel.max(sv);
            max_ekf_pos = max_ekf_pos.max(sp);
            max_ekf_hgt = max_ekf_hgt.max(sh);
            max_ekf_mag = max_ekf_mag.max(sm);

            // The innovation rule reads the core the vehicle flew on (C equal to PI), while armed.
            // A log from before PI was logged has one core.
            let core = field_f64(fmt, values, "C");
            let primary = field_f64(fmt, values, "PI").filter(|pi| *pi >= 0.0);
            let is_primary = match (core, primary) {
                (Some(c), Some(pi)) => c == pi,
                _ => true,
            };
            if armed_or_unknown && is_primary {
                let ratio = sv.max(sp).max(sh).max(sm);
                ekf_seen.entry(fmt.name.clone()).or_default()
                    .add(us, ratio, field_u64(fmt, values, "SS"), field_u64(fmt, values, "FS"));
                if ratio > 1.0 && first_ekf_spike_us == 0 && us > 0 {
                    first_ekf_spike_us = us;
                }
            } else if let (true, Some(seen)) = (is_primary, ekf_seen.get_mut(&fmt.name)) {
                // Disarmed: a rejection still open ends here.
                seen.close_run(us);
            }
        } else if fmt.name == "RCOU" {
            // Motor saturation and hover throttle in flight: spool-up on the ground is not hover.
            if flying {
                rcou_samples += 1;
                saturation_pwm = parms.get("MOT_PWM_MAX").copied().filter(|max| (1100.0..=2200.0).contains(max)).unwrap_or(2000.0) - 50.0;
                let mut sum_pwm = 0.0f64;
                let mut active_count = 0usize;
                for i in 1..=8 {
                    let col = format!("C{}", i);
                    if let Some(v) = field_f64(fmt, values, &col) {
                        if v > 900.0 && v < 2200.0 {
                            if v >= saturation_pwm {
                                motor_saturation_count += 1;
                                if first_motor_saturation_us == 0 && us > 0 {
                                    first_motor_saturation_us = us;
                                }
                                last_motor_saturation_us = us;
                                if let Some(thi) = last_pilot_throttle {
                                    saturation_throttle_sum += thi;
                                    saturation_throttle_count += 1;
                                }
                            }
                            sum_pwm += v;
                            active_count += 1;
                        }
                    }
                }
                if active_count >= 3 {
                    let avg = sum_pwm / active_count as f64;
                    if avg > 1150.0 {
                        hover_throttle_sum += avg;
                        hover_throttle_count += 1;
                    }
                }
            }
        } else if fmt.name == "MOT" || fmt.name == "CTUN" {
            // The hover throttle the firmware learned: Copter writes it in CTUN.ThH. The last row is the value it ended on.
            if let Some(thh) = field_f64(fmt, values, "ThH") {
                if thh > 0.05 && thh < 1.0 {
                    mot_thh = Some(thh);
                }
            }
            if fmt.name == "CTUN" {
                if let Some(thi) = field_f64(fmt, values, "ThO") {
                    last_pilot_throttle = Some(thi);
                }
            }
        } else if fmt.name == "WDOG" {
            watchdog_reset = true;
        } else if fmt.name == "ATT" {
            let err = |a: &str, d: &str| Some((field_f64(fmt, values, a)? - field_f64(fmt, values, d)?).abs());
            let e = err("Roll", "DesRoll").unwrap_or(0.0).max(err("Pitch", "DesPitch").unwrap_or(0.0));
            if is_armed { att_armed_samples += 1; }
            if is_armed && e > ATT_LOST_DEG && us > 0 {
                let since = *att_err_since.get_or_insert(us);
                att_err_max = att_err_max.max(e);
                let held = us.saturating_sub(since) as f64 / 1e6;
                if held >= ATT_LOST_S && control_lost.map_or(true, |(_, _, max)| att_err_max > max) {
                    control_lost = Some((since, held, att_err_max));
                }
            } else {
                att_err_since = None;
                att_err_max = 0.0;
            }
        } else if fmt.name == "MODE" {
            // MODE.Mode is the mode number; the name is resolved after the walk, when the vehicle is known.
            let mode = field_str(fmt, values, "Mode")
                .or_else(|| field_u64(fmt, values, "Mode").or_else(|| field_u64(fmt, values, "ModeNum")).map(|n| format!("#{n}")));
            if let Some(mode) = mode {
                if modes.last().map(|m| &m.1) != Some(&mode) {
                    modes.push((us, mode));
                }
            }
        }
        if fmt.name == "ARM" || fmt.name == "EV" {
            match (in_air(is_armed, landed), in_air_since) {
                (true, None) => in_air_since = Some(us),
                (false, Some(since)) => {
                    in_air_total_us += us.saturating_sub(since);
                    in_air_since = None;
                }
                _ => {}
            }
        }
    }, &mut incomplete);
    if let Some(since) = in_air_since {
        in_air_total_us += last_us.saturating_sub(since);
    }

    // Finalize armed time
    if is_armed && last_armed_start_us > 0 {
        armed_time_total_us += last_disarmed_us.max(last_armed_start_us).saturating_sub(last_armed_start_us);
    }

    // Identify servo functions; outputs 17 to 32 exist only with SERVO_32_ENABLE
    let mut servo_motors = Vec::new();
    let num_outputs = if parms.get("SERVO_32_ENABLE").is_some_and(|v| *v > 0.0) { 32 } else { 16 };
    for i in 1..=num_outputs {
        let key = format!("SERVO{}_FUNCTION", i);
        if let Some(&fn_val) = parms.get(&key) {
            let motor = match fn_val as i64 {
                f @ 33..=40 => f - 32,
                f @ 82..=85 => f - 73,
                f @ 160..=167 => f - 147,
                _ => continue,
            };
            servo_motors.push(json!({ "channel": i, "motor": motor }));
        }
    }

    let vcc_ripple = if max_vcc >= min_vcc && count_vcc > 0 { max_vcc - min_vcc } else { 0.0 };

    // The EKF the vehicle flew on: AHRS_EKF_TYPE 2 is EKF2 (NKF4), 3 is EKF3 (XKF4); without the
    // parameter, the one that logged. EKF4 is the EKF1 of a log from before 3.4.
    let ekf_pref = match parms.get("AHRS_EKF_TYPE").map(|v| *v as i64) {
        Some(2) => ["NKF4", "XKF4", "EKF4"],
        _ => ["XKF4", "NKF4", "EKF4"],
    };
    let mut ekf = ekf_pref.iter()
        .find_map(|name| ekf_seen.remove(*name).map(|seen| (*name, seen)))
        .unwrap_or(("XKF4", EkfSeen::default()));
    let last_ekf_us = ekf.1.last_us;
    ekf.1.close_run(last_ekf_us);
    let (ekf_source, ekf) = ekf;
    let max_ekf_ratio = ekf.max_ratio;

    // Diagnostic verdict and issues list
    let mut issues: Vec<AuditIssue> = Vec::new();

    // 1. Crash
    if crash_detected {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "crash".into(),
            message: format!("Crash detected by autopilot at TimeUS {}.", crash_time_us.unwrap_or(0)),
            recommendation: "Inspect log leading up to this timestamp for motor failure, battery brownout, or EKF disorientation.".into(),
        });
    }

    if let Some((since, held, max)) = control_lost {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "crash".into(),
            message: format!("Attitude control lost at TimeUS {since}: angle error up to {max:.0}° against the desired attitude for {held:.1} s."),
            recommendation: "The vehicle did not follow its desired attitude. Look at the motor outputs, the battery, and the events just before this time.".into(),
        });
    }

    // 2. Watchdog
    if watchdog_reset {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "hardware".into(),
            message: "Watchdog reset (WDOG) logged during operation.".into(),
            recommendation: "Firmware hung or high-priority task starved CPU. Check CPU load, loop times and update firmware.".into(),
        });
    }

    // 3. Vibrations & Clipping, in flight
    let where_flying = if !has_arming { "in the log (it has no arming)" } else if land_known { "in flight" } else { "while armed" };
    let total_clips: u64 = clips.values().sum();
    for (&imu, &n) in &clips {
        if n == 0 { continue; }
        let hard = n >= CLIP_WARN;
        issues.push(AuditIssue {
            severity: if hard { "warning" } else { "info" }.into(),
            category: "vibration".into(),
            message: format!("IMU {} accelerometer clipped {n} time(s) {where_flying} (VIBE clip counter{}).", imu + 1, if hard { format!(", {CLIP_WARN} or more is not a hard landing alone") } else { String::new() }),
            recommendation: "The accelerometer reached its range limit, which corrupts the attitude and height estimate. Look for a loose propeller, a damaged motor bell or a hard impact, and check the flight controller's damping mount.".into(),
        });
    }

    let max_vibe = max_vibe_x.max(max_vibe_y).max(max_vibe_z);
    let vibe_p95: BTreeMap<usize, f64> = vibe_levels.iter()
        .filter_map(|(imu, v)| Some((*imu, percentile_lerp(v, VIBE_PERCENTILE)?)))
        .collect();
    for (&imu, &level) in &vibe_p95 {
        if level <= VIBE_WARN { continue; }
        let critical = level > VIBE_CRIT;
        issues.push(AuditIssue {
            severity: if critical { "critical" } else { "warning" }.into(),
            category: "vibration".into(),
            message: format!(
                "IMU {} vibration {level:.1} m/s² {where_flying} (95th percentile of VIBE's worst axis; ArduPilot's limit is {VIBE_WARN} m/s², above {VIBE_CRIT} it is nearly always a problem). Peak {:.1} m/s².",
                imu + 1, vibe_levels[&imu].iter().cloned().fold(0.0, f64::max),
            ),
            recommendation: if critical {
                "Inspect the propellers for balance and damage, and check the motor bell screws, the frame arm bolts and the flight controller's damping mount before the next flight."
            } else {
                "Balance the propellers and check the motor mounts and the flight controller's damping mount."
            }.into(),
        });
    }

    // 4. Power Subsystem: the board voltage while armed, against the range ArduPilot arms in
    let vbus_min = parms.get("BRD_VBUS_MIN").copied().unwrap_or(VBUS_MIN_DEFAULT);
    let vcc_low = count_vcc > 0 && vbus_min > 0.0 && min_vcc < vbus_min;
    let vcc_high = count_vcc > 0 && max_vcc > VBUS_MAX;
    if vcc_low || vcc_high {
        let (v, at) = if vcc_low { (min_vcc, min_vcc_us) } else { (max_vcc, max_vcc_us) };
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "power".into(),
            message: format!(
                "Board voltage {} {v:.2} V at TimeUS {at} while armed, outside the {}..{VBUS_MAX} V that ArduPilot's arming check accepts (BRD_VBUS_MIN to 5.8 V). Range while armed {min_vcc:.2}..{max_vcc:.2} V.",
                if vcc_low { "fell to" } else { "rose to" },
                if vbus_min > 0.0 { format!("{vbus_min:.1}") } else { "0".to_string() },
            ),
            recommendation: "Check the power module and its cable, and move servos, LEDs and other loads off the flight controller's supply. A brown-out reboots the autopilot in the air.".into(),
        });
    }
    if overcurrent > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "power".into(),
            message: format!("Peripheral supply over-current flagged in {overcurrent} POWR record(s) while armed, first at TimeUS {first_overcurrent_us} (POWR.Flags)."),
            recommendation: "A device on the flight controller's peripheral ports draws too much current: check telemetry radios, GPS, cameras and LEDs, and power heavy loads separately.".into(),
        });
    }

    // Battery, per instance in flight: the sag ArduPilot's resistance estimate gives at the peak
    // load, and the current held for 1 s against BATTn_CAPACITY.
    let mut battery_report = Vec::new();
    for (&inst, bat) in &batteries {
        let prefix = batt_prefix(inst);
        let cells = ((bat.max_rest_v / CELL_MAX_V).ceil() as u32).max(1);
        let sag = sustained_peak(&bat.sag, 1_000_000);
        let peak_current = sustained_peak(&bat.current, 1_000_000);
        let capacity = parms.get(&format!("{prefix}CAPACITY")).copied().filter(|c| *c > 0.0);
        let c_rate = match (peak_current, capacity) {
            (Some((_, a)), Some(mah)) => Some(a / (mah / 1000.0)),
            _ => None,
        };
        if let Some((at, sag_v)) = sag {
            let per_cell = sag_v / cells as f64;
            if per_cell > SAG_WARN_PER_CELL {
                let critical = per_cell > SAG_CRIT_PER_CELL;
                issues.push(AuditIssue {
                    severity: if critical { "critical" } else { "warning" }.into(),
                    category: "power".into(),
                    message: format!(
                        "Battery {} sagged {per_cell:.2} V per cell at its peak load ({sag_v:.2} V on {cells}S, cell count estimated from {:.1} V resting) at TimeUS {at}: BAT.VoltR - BAT.Volt held for 1 s, from ArduPilot's internal resistance estimate (up to {:.0} mΩ). Limit {} V per cell.",
                        inst + 1, bat.max_rest_v, bat.max_res * 1000.0, if critical { SAG_CRIT_PER_CELL } else { SAG_WARN_PER_CELL },
                    ),
                    recommendation: "The pack's internal resistance is high for this load. Measure it on a charger and compare with earlier readings, check the connectors and wiring for a bad joint, and use a higher-rated pack if it confirms.".into(),
                });
            }
        }
        if let (Some(c), Some((at, amps)), Some(mah)) = (c_rate, peak_current, capacity) {
            if c > C_RATE_WARN {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "power".into(),
                    message: format!("Battery {} drew {amps:.1} A for 1 s at TimeUS {at}: {c:.1}C of {prefix}CAPACITY {mah:.0} mAh (limit {C_RATE_WARN}C).", inst + 1),
                    recommendation: format!("Check that the pack's continuous C rating covers this load and that {prefix}CAPACITY is the pack's rated capacity."),
                });
            }
        }
        battery_report.push(json!({
            "battery": inst + 1,
            "cells_estimated": cells,
            "peak_sag_v": sag.map(|(_, v)| (v * 100.0).round() / 100.0),
            "peak_sag_per_cell_v": sag.map(|(_, v)| (v / cells as f64 * 100.0).round() / 100.0),
            "max_resistance_mohm": if bat.max_res > 0.0 { json!((bat.max_res * 10000.0).round() / 10.0) } else { Value::Null },
            "peak_current_1s_a": peak_current.map(|(_, a)| (a * 10.0).round() / 10.0),
            "capacity_mah": capacity,
            "peak_c_rate": c_rate.map(|c| (c * 10.0).round() / 10.0),
        }));
    }

    // 5. EKF Health, Innovations & Lane Switches
    if ekf_failsafes > 0 {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "ekf".into(),
            message: format!("EKF failsafe triggered in flight (logged {} time(s)). Autonomous navigation lost.", ekf_failsafes),
            recommendation: "Investigate sensor disagreement. High risk of flyaway. Inspect GPS glitches, compass magnetic anomalies, and IMU clipping.".into(),
        });
    }

    if !ekf_lane_switches.is_empty() {
        let mut causes = Vec::new();
        if max_ekf_mag > 1.0 { causes.push(format!("Compass (variance {:.1})", max_ekf_mag)); }
        if max_ekf_vel > 1.0 { causes.push(format!("Velocity (variance {:.1})", max_ekf_vel)); }
        if max_ekf_pos > 1.0 { causes.push(format!("Position (variance {:.1})", max_ekf_pos)); }
        if max_ekf_hgt > 1.0 { causes.push(format!("Height (variance {:.1})", max_ekf_hgt)); }
        let cause_str = if causes.is_empty() { "Sensor/IMU inconsistency".to_string() } else { causes.join(", ") };

        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            message: format!("EKF primary core switched {} time(s). Primary innovation source: {}.", ekf_lane_switches.len(), cause_str),
            recommendation: "Compare primary vs secondary IMU and compass signals. Calibrate compasses or isolate magnetic interference.".into(),
        });
    } else if ekf_errors > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            message: format!("EKF logged {} subsystem check events.", ekf_errors),
            recommendation: "Check compass variance, GPS quality, and accelerometer vibrations.".into(),
        });
    }

    if let (Some((since, held, peak)), true, 0) = (ekf.longest, ekf_lane_switches.is_empty(), ekf_failsafes) {
        let sustained = held >= EKF_REJECT_HELD_S;
        issues.push(AuditIssue {
            severity: if sustained { "warning" } else { "info" }.into(),
            category: "ekf".into(),
            message: format!(
                "EKF rejected a measurement on its primary core while armed: {ekf_source} test ratio above 1.0 in {} record(s), longest {held:.1} s from TimeUS {since} (peak {peak:.2}).{}",
                ekf.rejected,
                if sustained { String::new() } else { format!(" Shorter than the {EKF_REJECT_HELD_S} s ArduPilot's EKF check waits before it acts.") },
            ),
            recommendation: "See which of SV, SP, SH and SM went above 1 and check that sensor: GPS for velocity and position, the barometer for height, the compass and magnetic interference from motor current for SM.".into(),
        });
    }
    if ekf.nan_faults > 0 {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "ekf".into(),
            message: format!("EKF attitude or velocity estimate was NaN in {} {ekf_source} record(s) while armed, first at TimeUS {} (FS bits 0-1).", ekf.nan_faults, ekf.first_nan_us),
            recommendation: "Do not fly again before the cause is found: check IMU health, vibration and the EKF messages around that time.".into(),
        });
    }
    if ekf.glitching > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            message: format!("EKF flagged GPS glitching in {} {ekf_source} record(s) while armed, first at TimeUS {} (SS bit 14).", ekf.glitching, ekf.first_glitch_us),
            recommendation: "The GPS jumped away from the EKF's own estimate. Check for multipath near structures and interference at the GPS, and review the flight path at that time.".into(),
        });
    }

    let yaw_realignments = yaw_reset_us.iter()
        .filter(|at| !yaw_alignment_us.iter().any(|al| al.abs_diff(**at) <= 1_000_000))
        .count();
    if yaw_realignments > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            message: format!("EKF performed {} in-flight yaw reset(s) after its initial alignment.", yaw_realignments),
            recommendation: "Autopilot re-aligned heading to compass. Indicates strong magnetic distortion or gyro yaw drift.".into(),
        });
    }

    // 6. GPS in flight. HDop is its median over 2 s, so one sample is not the level.
    let hdop_held = sustained_peak(&hdop_samples, HDOP_HELD_US);
    let armed_max_hdop = hdop_held.map_or(0.0, |(_, h)| h);
    if first_armed_us > 0 && armed_min_fix < 3 && armed_min_fix != 10 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "gps".into(),
            message: format!("GPS fix lost or degraded {where_flying} (minimum fix type: {}, min sats: {}).", armed_min_fix, if armed_min_sats == 100 { 0 } else { armed_min_sats }),
            recommendation: "Autonomous modes (Loiter, RTL, Auto) require reliable 3D Fix (type >= 3) and HDop < 1.5. Ensure clear view of sky.".into(),
        });
    } else if let (true, Some((at, h))) = (first_armed_us > 0, hdop_held.filter(|(_, h)| *h > 2.0)) {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "gps".into(),
            message: format!("Elevated GPS HDop {where_flying}: {h:.1} held for 2 s at TimeUS {at} (recommended < 1.5, min sats: {armed_min_sats})."),
            recommendation: "Poor satellite geometry during flight degrades horizontal hold accuracy.".into(),
        });
    }

    // 7. Motor Saturation & Thrust Headroom
    let saturation_pilot_throttle = (saturation_throttle_count > 0).then(|| saturation_throttle_sum / saturation_throttle_count as f64);
    if motor_saturation_count > 10 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "motors".into(),
            message: match saturation_pilot_throttle {
                Some(thi) => format!(
                    "Motor output saturation detected: {} samples at maximum output (>= {:.0} us), with the throttle demand at {:.0} % on average at those samples (CTUN.ThO).",
                    motor_saturation_count,
                    saturation_pwm,
                    thi * 100.0
                ),
                None => format!("Motor output saturation detected: {} samples at maximum output (>= {:.0} us).", motor_saturation_count, saturation_pwm),
            },
            recommendation: "An output at its ceiling has no room left for attitude control. Under a throttle demand near full it is that demand, from the pilot or from the controller; under a demand near the hover throttle it is a missing thrust margin.".into(),
        });
    }

    // The mean motor PWM is not the throttle: the thrust curve and the PWM range stand between them. It is reported
    // apart, as an output level, and no verdict on the thrust margin is built on it.
    let mean_output_pct = (hover_throttle_count > 0).then(|| {
        let avg_pwm = hover_throttle_sum / hover_throttle_count as f64;
        (((avg_pwm - 1000.0) / 10.0).clamp(0.0, 100.0) * 10.0).round() / 10.0
    });
    let (hover_pct, hover_source) = match (mot_thh, parms.get("MOT_THST_HOVER")) {
        (Some(thh), _) => (Some(((thh * 100.0) * 10.0).round() / 10.0), "ThH, the hover throttle the firmware learned, at the end of the log"),
        (None, Some(&p)) if p > 0.0 => (Some(((p * 100.0) * 10.0).round() / 10.0), "MOT_THST_HOVER in the log's parameters"),
        _ => (None, "not in this log"),
    };
    let estimated_hover_pct = hover_pct.unwrap_or(0.0);

    if estimated_hover_pct > 65.0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "motors".into(),
            message: format!("High estimated hover throttle ({:.1}%). Low thrust-to-weight margin.", estimated_hover_pct),
            recommendation: "Multirotor requires >35% thrust margin to recover from descents and fight wind gusts. Reduce takeoff weight or upgrade propulsion.".into(),
        });
    }

    // 8. Safety Configuration Parameters (AMC / ardupilot-mcp alignment)
    if let Some(&ac) = parms.get("ARMING_CHECK") {
        if ac == 0.0 {
            issues.push(AuditIssue {
                severity: "warning".into(),
                category: "safety".into(),
                message: "Arming checks are completely disabled (ARMING_CHECK = 0).".into(),
                recommendation: "Pre-arm hardware and sensor safety checks are bypassed. Enable ARMING_CHECK = 1 for safe operation.".into(),
            });
        }
    }
    if let Some(&fs_act) = parms.get("BATT_FS_LOW_ACT") {
        let bmon = parms.get("BATT_MONITOR").copied().unwrap_or(0.0);
        if bmon > 0.0 && fs_act == 0.0 {
            issues.push(AuditIssue {
                severity: "warning".into(),
                category: "safety".into(),
                message: "Low battery failsafe action is disabled (BATT_FS_LOW_ACT = 0).".into(),
                recommendation: "Autopilot will not automatically RTL or Land when battery depletes. Configure a non-zero failsafe action.".into(),
            });
        }
    }
    if let Some(&fs_thr) = parms.get("FS_THR_ENABLE") {
        if fs_thr == 0.0 {
            issues.push(AuditIssue {
                severity: "warning".into(),
                category: "safety".into(),
                message: "Radio throttle loss failsafe is disabled (FS_THR_ENABLE = 0).".into(),
                recommendation: "Loss of RC signal will not trigger RTL. Enable FS_THR_ENABLE = 1 to prevent lost-link flyaways.".into(),
            });
        }
    }

    // 9. IMU calibration and health, as the INS section of WebTools HardwareReport reads them
    let mut imu_report = Vec::new();
    for (index, seen) in imu_seen.iter().enumerate() {
        let names = ins_param_names(index);
        let imu = index + 1;
        let acc_present = parms.get(&names.acc_id).is_some_and(|id| *id != 0.0);
        let get3 = |keys: &[String; 3]| -> Option<[f64; 3]> {
            Some([*parms.get(&keys[0])?, *parms.get(&keys[1])?, *parms.get(&keys[2])?])
        };
        let offs = get3(&names.acc_offs);
        let scal = get3(&names.acc_scal);
        let mut acc_cal = Value::Null;
        if let (true, Some(offs), Some(scal)) = (acc_present, offs, scal) {
            // AP_InertialSensor::accel_calibrated_ok_all: offsets of exactly zero or a zero scale are no calibration.
            let uncalibrated = offs.iter().all(|v| *v == 0.0) || scal.iter().all(|v| *v == 0.0);
            let out_of_range = offs.iter().any(|v| v.abs() > ACC_OFFS_MAX) || scal.iter().any(|v| *v < ACC_SCAL_MIN || *v > ACC_SCAL_MAX);
            acc_cal = json!(if uncalibrated { "none" } else if out_of_range { "out_of_range" } else { "ok" });
            if uncalibrated {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    message: format!("IMU {imu} accelerometer is not calibrated: {} are all 0.", names.acc_offs[0].trim_end_matches('X').to_string() + "X/Y/Z"),
                    recommendation: "Do the accelerometer calibration. Without it the attitude estimate carries the sensor's own offset.".into(),
                });
            } else if out_of_range {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    message: format!(
                        "IMU {imu} accelerometer calibration is outside what ArduPilot's calibration accepts (offsets up to {ACC_OFFS_MAX} m/s², scale {ACC_SCAL_MIN}..{ACC_SCAL_MAX}): offsets {:.2}, {:.2}, {:.2}; scale {:.3}, {:.3}, {:.3}.",
                        offs[0], offs[1], offs[2], scal[0], scal[1], scal[2]
                    ),
                    recommendation: "These values did not come from a successful accelerometer calibration on this board. Do the accelerometer calibration again.".into(),
                });
            }
        }

        // TCAL ENABLE 1 applies the correction; 2 is learning, which applies none (AP_InertialSensor_TCal::correct_sensor).
        let tcal_on = parms.get(&names.tcal_enable).is_some_and(|v| *v == 1.0);
        let configured = |keys: &[String]| keys.iter().any(|k| parms.get(k).is_some_and(|v| *v != 0.0));
        let tcal_sensors: Vec<&str> = [("accelerometer", configured(&names.tcal_acc)), ("gyro", configured(&names.tcal_gyr))]
            .into_iter().filter(|(_, on)| tcal_on && *on).map(|(s, _)| s).collect();
        let tmin = parms.get(&names.tcal_tmin).copied();
        let tmax = parms.get(&names.tcal_tmax).copied();
        if let (false, Some(tmin), Some(tmax)) = (tcal_sensors.is_empty(), tmin, tmax) {
            let below = seen.temp_min.filter(|(t, _)| *t < tmin);
            let above = seen.temp_max.filter(|(t, _)| *t > tmax);
            for (t, at) in below.into_iter().chain(above) {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    message: format!(
                        "IMU {imu} temperature was {t:.1} °C at TimeUS {at}, outside its temperature calibration range {tmin:.1}..{tmax:.1} °C ({}). Outside that range ArduPilot holds the {} correction at its value for the nearest end of the range.",
                        names.tcal_enable.trim_end_matches("ENABLE").to_string() + "TMIN/TMAX",
                        tcal_sensors.join(" and "),
                    ),
                    recommendation: "Repeat the IMU temperature calibration over a range that covers the temperatures this vehicle flies at.".into(),
                });
            }
        }

        for (sensor, count, first) in [("accelerometer", seen.acc_unhealthy, seen.first_acc_unhealthy_us), ("gyro", seen.gyr_unhealthy, seen.first_gyr_unhealthy_us)] {
            if count > 0 {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    message: format!("IMU {imu} {sensor} reported unhealthy in {count} of {} IMU records {}, first at TimeUS {first}.", seen.samples, if first_armed_us > 0 { "while armed" } else { "in the log" }),
                    recommendation: format!(
                        "ArduPilot marks a {sensor} unhealthy when it stops delivering samples or keeps reporting errors (IMU.{} counts them). Check the board mounting and the wiring of an external IMU; if it repeats, the sensor or the board is failing.",
                        if sensor == "gyro" { "EG" } else { "EA" }
                    ),
                });
            }
        }

        if acc_present || seen.samples > 0 {
            imu_report.push(json!({
                "imu": imu,
                "accel_calibration": acc_cal,
                "temp_cal": tcal_sensors,
                "temp_cal_range_c": if tcal_sensors.is_empty() { Value::Null } else { json!([tmin, tmax]) },
                "temp_min_c": seen.temp_min.map(|(t, _)| (t * 10.0).round() / 10.0),
                "temp_max_c": seen.temp_max.map(|(t, _)| (t * 10.0).round() / 10.0),
                "accel_unhealthy_records": seen.acc_unhealthy,
                "gyro_unhealthy_records": seen.gyr_unhealthy,
            }));
        }
    }

    // Compute deterministic Health Score (0..100)
    let mut score = 100i32;
    for issue in &issues {
        if issue.severity == "critical" {
            score -= 30;
        } else if issue.severity == "warning" {
            score -= 10;
        }
    }
    let lost = crash_detected || control_lost.is_some();

    // What the log let each check measure. A check with no records in its window has nothing
    // to assess, and its PASS would be a guess.
    let ekf_events = ekf_errors + ekf_failsafes + ekf_lane_switches.len() + yaw_realignments;
    let assessed = [
        ("vibrations", !vibe_levels.is_empty() || total_clips > 0),
        ("ekf", ekf.samples > 0 || ekf_events > 0),
        ("power", count_vcc > 0 || !batteries.is_empty() || overcurrent > 0),
        ("gps", gps_samples > 0),
        ("motors", rcou_samples > 0 || mot_thh.is_some()),
        ("crash", att_armed_samples > 0 || lost),
    ];
    let flight_assessed = assessed.iter().any(|(_, a)| *a);
    let health_score = flight_assessed.then(|| score.clamp(0, 100) as u32);
    let overall_health = match health_score {
        None => "NOT_ASSESSED",
        Some(s) if s >= 85 && !lost => "PASS",
        Some(s) if s >= 60 && !lost => "WARN",
        Some(_) => "FAIL",
    };

    let critical = issues.iter().any(|i| i.severity == "critical");
    let is_safe = if flight_assessed || critical { json!(!critical) } else { Value::Null };

    // Key timeline intervals for graphing
    let mut key_intervals = BTreeMap::new();
    if worst_vibe_us > 0 {
        key_intervals.insert("vibration_peak".to_string(), json!({
            "start_us": worst_vibe_us.saturating_sub(3_000_000),
            "end_us": worst_vibe_us + 3_000_000,
            "peak_vibe_ms2": (max_vibe * 10.0).round() / 10.0
        }));
    }
    if worst_clip_us > 0 && total_clips > 0 {
        key_intervals.insert("clipping_event".to_string(), json!({
            "start_us": worst_clip_us.saturating_sub(3_000_000),
            "end_us": worst_clip_us + 3_000_000,
            "total_clips": total_clips
        }));
    }
    if first_ekf_spike_us > 0 {
        key_intervals.insert("ekf_spike".to_string(), json!({
            "start_us": first_ekf_spike_us.saturating_sub(3_000_000),
            "end_us": first_ekf_spike_us + 3_000_000,
            "max_ratio": if max_ekf_ratio > 0.0 { Some((max_ekf_ratio * 10.0).round() / 10.0) } else { None }
        }));
    }
    if first_gps_degrade_us > 0 {
        key_intervals.insert("gps_degradation".to_string(), json!({
            "start_us": first_gps_degrade_us.saturating_sub(3_000_000),
            "end_us": first_gps_degrade_us + 3_000_000,
            "lowest_fix": if armed_min_fix == 10 { overall_lowest_fix } else { armed_min_fix },
            "min_sats": if armed_min_sats == 100 { 0 } else { armed_min_sats }
        }));
    }
    if vcc_low && min_vcc_us > 0 {
        key_intervals.insert("power_dip".to_string(), json!({
            "start_us": min_vcc_us.saturating_sub(3_000_000),
            "end_us": min_vcc_us + 3_000_000,
            "min_vcc_v": (min_vcc * 100.0).round() / 100.0
        }));
    }
    if first_motor_saturation_us > 0 {
        key_intervals.insert("motor_saturation".to_string(), json!({
            "start_us": first_motor_saturation_us.saturating_sub(3_000_000),
            "end_us": first_motor_saturation_us + 3_000_000,
            "saturation_count": motor_saturation_count
        }));
    }
    if let Some(ct) = crash_time_us {
        key_intervals.insert("crash_event".to_string(), json!({
            "start_us": ct.saturating_sub(5_000_000),
            "end_us": ct + 3_000_000,
            "time_us": ct
        }));
    }

    let suggested_chart = if let Some(ct) = crash_time_us {
        json!({
            "title": "Flight Attitude Leading to Crash",
            "start_us": ct.saturating_sub(5_000_000),
            "end_us": ct + 2_000_000,
            "axes": [{
                "label": "deg",
                "lines": [
                    { "message": "ATT", "field": "Roll", "name": "Roll (deg)" },
                    { "message": "ATT", "field": "Pitch", "name": "Pitch (deg)" }
                ]
            }]
        })
    } else if total_clips > 0 || max_vibe > 30.0 {
        let t = if worst_vibe_us > 0 { worst_vibe_us } else { 3_000_000 };
        json!({
            "title": "Peak Vibration Profile (IMU)",
            "start_us": t.saturating_sub(3_000_000),
            "end_us": t + 3_000_000,
            "axes": [{
                "label": "m/s/s",
                "lines": [
                    { "message": "VIBE", "field": "VibeX", "name": "Vibe X" },
                    { "message": "VIBE", "field": "VibeY", "name": "Vibe Y" },
                    { "message": "VIBE", "field": "VibeZ", "name": "Vibe Z" }
                ]
            }]
        })
    } else if min_vcc_us > 0 {
        json!({
            "title": "5V Rail Voltage & Current",
            "start_us": if min_vcc_us > 0 { min_vcc_us.saturating_sub(5_000_000) } else { 0 },
            "end_us": if min_vcc_us > 0 { min_vcc_us + 5_000_000 } else { 10_000_000 },
            "axes": [
                {
                    "label": "Volts",
                    "lines": [{ "message": "POWR", "field": "Vcc", "name": "Vcc 5V" }]
                },
                {
                    "label": "Amps",
                    "lines": [{ "message": "BAT", "field": "Curr", "name": "Current" }]
                }
            ]
        })
    } else {
        // No board voltage in this log: no chart of it.
        Value::Null
    };

    // Subsystem status helper
    // Info issues are reported and do not change a status; a check with nothing to measure is NOT_ASSESSED.
    let cat_status = |cat: &str, measured: bool, missing: String| -> (&'static str, String) {
        let cat_issues: Vec<&AuditIssue> = issues.iter().filter(|i| i.category == cat).collect();
        let worst = |sev: &str| cat_issues.iter().find(|i| i.severity == sev).map(|i| i.message.clone());
        if let Some(m) = worst("critical") {
            ("FAIL", m)
        } else if let Some(m) = worst("warning") {
            ("WARN", m)
        } else if let Some(m) = worst("info") {
            ("PASS", m)
        } else if !measured {
            ("NOT_ASSESSED", missing)
        } else {
            ("PASS", "Nominal".to_string())
        }
    };
    let measured = |cat: &str| assessed.iter().any(|(c, a)| *c == cat && *a);

    let no_records = || format!("No records for this check {where_flying}");
    let (vibe_status, vibe_summary) = cat_status("vibration", measured("vibrations"), no_records());
    let (ekf_status, ekf_summary) = cat_status("ekf", measured("ekf"), no_records());
    let (power_status, power_summary) = cat_status("power", measured("power"), no_records());
    let (gps_status, gps_summary) = cat_status("gps", measured("gps"), no_records());
    let (motors_status, motors_summary) = cat_status("motors", measured("motors"), no_records());
    let (safety_status, safety_summary) = cat_status("safety", !parms.is_empty(), "No parameters in the log".to_string());

    json!({
        "ok": true,
        "health": {
            "score": health_score,
            "status": overall_health,
            "categories": {
                "vibrations": { "status": vibe_status, "summary": vibe_summary },
                "ekf": { "status": ekf_status, "summary": ekf_summary },
                "power": { "status": power_status, "summary": power_summary },
                "gps": { "status": gps_status, "summary": gps_summary },
                "motors": { "status": motors_status, "summary": motors_summary },
                "safety_params": { "status": safety_status, "summary": safety_summary },
                "crash": {
                    "status": if lost { "FAIL" } else if measured("crash") { "PASS" } else { "NOT_ASSESSED" },
                    "summary": if crash_detected { "Crash detected" } else if control_lost.is_some() { "Attitude control lost in flight" } else { "No crash logged" }
                }
            }
        },
        "key_intervals": Value::Object(key_intervals.into_iter().collect()),
        "suggested_chart": suggested_chart,
        "hardware": {
            "firmware": if firmware_version.is_empty() { "ArduPilot (from log)" } else { &firmware_version },
            "firmware_age": crate::research::parse_release(&firmware_version).and_then(|v| crate::research::firmware_age(&firmware_version, v)),
            "frame": if frame_type.is_empty() { "Generic" } else { &frame_type },
            "board_type": parms.get("BRD_TYPE").copied().unwrap_or(0.0) as u32,
            "servo_motors": servo_motors,
            "imu": imu_report
        },
        "vibrations": {
            "vibe_x_max": (max_vibe_x * 10.0).round() / 10.0,
            "vibe_y_max": (max_vibe_y * 10.0).round() / 10.0,
            "vibe_z_max": (max_vibe_z * 10.0).round() / 10.0,
            "p95_per_imu": vibe_p95.iter().map(|(imu, v)| json!({ "imu": imu + 1, "p95_ms2": (v * 10.0).round() / 10.0 })).collect::<Vec<_>>(),
            "clips_in_flight": clips.iter().map(|(imu, n)| json!({ "imu": imu + 1, "clips": n })).collect::<Vec<_>>(),
            "status": if vibe_status == "NOT_ASSESSED" { "not measured" } else if vibe_status == "FAIL" { "critical" } else if vibe_status == "WARN" { "warning" } else { "good" }
        },
        "power": {
            "vcc_min": if count_vcc > 0 { json!((min_vcc * 100.0).round() / 100.0) } else { Value::Null },
            "vcc_max": if count_vcc > 0 { json!((max_vcc * 100.0).round() / 100.0) } else { Value::Null },
            "vcc_ripple": if count_vcc > 0 { json!((vcc_ripple * 100.0).round() / 100.0) } else { Value::Null },
            "battery_min_volt": if min_batt_v < 100.0 { json!((min_batt_v * 10.0).round() / 10.0) } else { Value::Null },
            "battery_min_volt_armed": if min_batt_v_armed < 100.0 { json!((min_batt_v_armed * 10.0).round() / 10.0) } else { Value::Null },
            "battery_max_curr": (max_batt_curr * 10.0).round() / 10.0,
            "batteries": battery_report,
            "overcurrent_records": overcurrent,
            "status": if count_vcc == 0 { "not measured" } else if vcc_low || vcc_high { "critical" } else { "healthy" }
        },
        "navigation": {
            "ekf_errors": ekf_errors,
            "ekf_failsafes": ekf_failsafes,
            "ekf_lane_switches": ekf_lane_switches,
            "ekf_yaw_resets": ekf_yaw_resets,
            "ekf_yaw_alignments": yaw_alignment_us.len(),
            "max_ekf_ratio": (max_ekf_ratio * 10.0).round() / 10.0,
            "ekf_source": if ekf.samples > 0 { json!(ekf_source) } else { Value::Null },
            "ekf_rejected_records": ekf.rejected,
            "ekf_longest_rejection_s": ekf.longest.map(|(_, held, _)| (held * 10.0).round() / 10.0),
            "ekf_gps_glitching_records": ekf.glitching,
            "max_ekf_variance": {
                "velocity": (max_ekf_vel * 10.0).round() / 10.0,
                "position": (max_ekf_pos * 10.0).round() / 10.0,
                "height": (max_ekf_hgt * 10.0).round() / 10.0,
                "magnetometer": (max_ekf_mag * 10.0).round() / 10.0,
            },
            "armed_min_gps_sats": if armed_min_sats == 100 { Value::Null } else { json!(armed_min_sats) },
            "armed_max_gps_hdop": (armed_max_hdop * 10.0).round() / 10.0,
            "armed_min_fix_type": if armed_min_fix == 10 { Value::Null } else { json!(armed_min_fix) },
            "overall_min_fix_type": if overall_lowest_fix == 10 { Value::Null } else { json!(overall_lowest_fix) },
            "gps_glitches": gps_glitches,
        },
        "motors": {
            "saturation_count": motor_saturation_count,
            "hover_throttle_pct": hover_pct,
            "hover_throttle_from": hover_source,
            "mean_output_pct": mean_output_pct,
            "first_saturation_us": if first_motor_saturation_us > 0 { Some(first_motor_saturation_us) } else { None },
            "last_saturation_us": if last_motor_saturation_us > 0 { Some(last_motor_saturation_us) } else { None },
            "saturation_pwm_us": saturation_pwm,
            "saturation_throttle_demand_pct": saturation_pilot_throttle.map(|t| (t * 1000.0).round() / 10.0)
        },
        "flight": {
            "armed_detected": first_armed_us > 0,
            "first_armed_us": first_armed_us,
            "last_disarmed_us": last_disarmed_us,
            "armed_duration_s": ((armed_time_total_us as f64) / 100_000.0).round() / 10.0,
            "in_air_s": if has_arming { json!(((in_air_total_us as f64) / 100_000.0).round() / 10.0) } else { Value::Null },
            "phases": if !has_arming { "whole_log" } else if land_known { "armed_and_land_detector" } else { "armed" },
        },
        "modes": modes.into_iter().map(|(t, m)| {
            let name = match m.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
                Some(n) if firmware_version.contains("Plane") => crate::link::plane_mode(n),
                Some(n) => crate::link::copter_mode(n),
                None => m,
            };
            json!({ "time_us": t, "mode": name })
        }).collect::<Vec<_>>(),
        "recent_errors": errors,
        "recent_events": events,
        "verdict": {
            "safe_to_fly": is_safe,
            "health_score": health_score,
            "health_status": overall_health,
            "issues_count": issues.len(),
            "issues": issues
        },
        "note": concat!(
            "verdict.issues lists each rule that fired, with the number that fired it. A rule that did not fire is not in the list. ",
            "flight.phases says which time the rules read. armed_and_land_detector: armed time between ArduCopter's NotLanded and LandComplete events (flight.in_air_s); armed: armed time, for a log without those events; whole_log: a log with no arming. Vibration, clipping, battery, GPS and motor rules read that in-air time; board voltage, EKF and IMU rules read armed time. The navigation fields named armed_ read the in-air time too. ",
            "A check with no records in its time has nothing to assess: its status in health.categories is NOT_ASSESSED, and a null value in power or navigation is that case. When no flight check could be assessed, health.score and verdict.safe_to_fly are null and health.status is NOT_ASSESSED. ",
            "health.score starts at 100 and loses 30 for each critical issue and 10 for each warning; an info issue costs nothing and leaves its category PASS. It counts the rules that fired. It does not weigh them, and it is not a measurement. ",
            "health.status is PASS from 85, WARN from 60, and FAIL below that, when a crash was logged, or when attitude control was lost. ",
            "Vibration is the 95th percentile of VIBE's worst axis per IMU against ArduPilot's 30 and 60 m/s²; clips are the rise of each IMU's VIBE clip counter in flight, a warning from 100. ",
            "The EKF innovation rule reads XKF4 (NKF4 with AHRS_EKF_TYPE 2) of the primary core: SV, SP, SH and SM are square roots of the test ratios, above 1.0 the measurement is rejected, and a rejection held for 1 s is a warning, a shorter one info. ",
            "The board voltage counts armed time without USB power (POWR.Flags), against BRD_VBUS_MIN (4.3 V by default) to 5.8 V, the range ArduPilot's arming check accepts. ",
            "power.batteries is per battery instance: peak_sag_v is BAT.VoltR - BAT.Volt held for 1 s, from ArduPilot's own internal resistance estimate; cells_estimated is the highest resting voltage over 4.35 V, rounded up; peak_c_rate is the current held for 1 s over BATTn_CAPACITY. Sag above 0.5 V per cell is a warning and above 1.0 V critical, above 30C a warning: these limits are FlightMD's, ArduPilot sets none. ",
            "navigation.armed_max_gps_hdop is the highest HDop median over 2 s with a 3D fix. ",
            "motors.hover_throttle_pct is the throttle the vehicle hovers at, from the source motors.hover_throttle_from names; null when the log has neither. ",
            "motors.saturation_samples counts the motor outputs at saturation_pwm_us or above in flight (50 us under the log's MOT_PWM_MAX), between first_saturation_us and last_saturation_us; saturation_throttle_demand_pct is the mean throttle the controller asked for (CTUN.ThO) at those samples, in any mode. Outputs saturated under a demand near full are that demand; outputs saturated under a demand near hover_throttle_pct are a missing thrust margin. ",
            "motors.mean_output_pct is the mean motor PWM in flight as a share of 1000 to 2000 us. It is an output level and not the hover throttle: the thrust curve and the PWM range stand between the two. ",
            "Attitude control lost is ATT more than 30° from its desired roll or pitch for 1 s while armed, the angle ArduPilot's crash check uses. ",
            "navigation.ekf_yaw_resets counts every EKFYawReset event; ekf_yaw_alignments counts EKF3's initial in-flight yaw alignments. A reset at an alignment is that alignment, and it is not an issue. ",
            "verdict.safe_to_fly true means no critical rule fired in this log. It is not a clearance for the next flight. ",
            "hardware.firmware_age compares the firmware that wrote the log with the latest stable release of its vehicle type today: series_behind counts the major.minor series between them; newer_than_stable marks a development or beta build; null when the latest stable could not be read. The vehicle may run other firmware now. ",
            "hardware.imu is per IMU instance: accel_calibration is none (offsets all 0, as ArduPilot's pre-arm check reads it), out_of_range (outside what ArduPilot's accelerometer calibration accepts) or ok; temp_cal names the sensors whose temperature correction is enabled; temperatures and unhealthy records count armed time only, or the whole log when it has no arming. ",
            "key_intervals are the moments around the worst value of each kind, for a chart.",
        ),
    })
}

pub fn audit(id: &str) -> Value {
    let bytes = match read_id(id) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    audit_bytes(&bytes)
}
