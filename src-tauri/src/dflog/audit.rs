// Hardware report, crash detection and flight safety diagnostics from DataFlash logs.

/// Summary of an identified safety issue.
#[derive(Clone, Debug)]
pub struct AuditIssue {
    pub severity: String, // "critical", "warning", "info"
    pub category: String, // "vibration", "power", "ekf", "crash", "hardware", "gps", "motors", "safety"
    /// The sentence with its numbers (`say`).
    pub say: Value,
    pub recommendation: String,
}

/// The records of one lane switch (the EKF3 text, the AHRS text and ERR 24) are written within this time.
const LANE_RECORDS_US: u64 = 1_000_000;
/// The time before a lane switch in which its cause is looked for.
const LANE_CAUSE_US: u64 = 2_000_000;
/// A yaw reset and the EKF's text about it are written within this time.
const YAW_TEXT_US: u64 = 1_000_000;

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
/// nav_filter_status bit 14 (gps_glitching) in XKF4.SS: gpsAccuracyGood is false while the EKF flies on GPS. That is a
/// GPS speed accuracy worse than 1.5 m/s, or innovations that failed for 1 s (NavEKF3_core::calcGpsGoodForFlight).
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
/// The charge drawn since the start over BATTn_CAPACITY from which that parameter is not the pack's capacity, as FlightMD
/// takes it: no pack gives half more than its rated charge.
const CAPACITY_OVERDRAWN: f64 = 1.5;
/// The highest voltage of a charged cell (high-voltage LiPo). The cell count is at least the
/// resting voltage over this: a 10.5 V pack cannot be 2S.
const CELL_MAX_V: f64 = 4.35;
/// GPS HDop is judged on its median over 2 s, as FlightMD does, so one sample is not the level.
const HDOP_HELD_US: u64 = 2_000_000;

/// One change of the primary EKF core in flight, and the highest test ratios of the core left in the time before it:
/// velocity, position, height, compass.
struct LaneSwitch {
    us: u64,
    core: u64,
    ratios: [f64; 4],
}

/// Takes one record of a lane switch. The same switch is written up to three times: "EKF3 lane switch 1",
/// "EKF3 primary changed:1" and ERR 24 with the core as its code.
fn take_lane_switch(list: &mut Vec<LaneSwitch>, recent: &std::collections::VecDeque<(u64, [f64; 4])>, us: u64, core: u64) {
    if list.iter().any(|seen| seen.core == core && us.abs_diff(seen.us) <= LANE_RECORDS_US) {
        return;
    }
    let mut ratios = [0.0f64; 4];
    for (_, row) in recent.iter().filter(|(at, _)| us.saturating_sub(*at) <= LANE_CAUSE_US) {
        for (kept, value) in ratios.iter_mut().zip(row) {
            *kept = kept.max(*value);
        }
    }
    list.push(LaneSwitch { us, core, ratios });
}

/// The core number at the end of a lane switch text.
fn lane_of(msg: &str) -> Option<u64> {
    let tail = msg.split_once("lane switch ").or_else(|| msg.split_once("primary changed:"))?.1;
    tail.trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// What the EKF wrote about a yaw reset.
#[derive(Clone, Copy, PartialEq)]
enum YawText {
    /// The first alignment, or one to a source other than the compass.
    Aligned,
    /// The compass field near the ground differed from the field higher up.
    GroundAnomaly,
    /// The heading did not fit the GPS velocity, and the EKF took it from GPS.
    Emergency,
}

fn yaw_text(msg: &str) -> Option<YawText> {
    if msg.contains("emergency yaw reset") {
        Some(YawText::Emergency)
    } else if msg.contains("yaw re-aligned") {
        Some(YawText::GroundAnomaly)
    } else if msg.contains("yaw alignment complete") || msg.contains("yaw aligned") {
        Some(YawText::Aligned)
    } else {
        None
    }
}

/// ArduCopter logs each takeoff, and a landing when it disarms in the air (Copter::set_land_complete). A log with a
/// disarm and neither of them is from the ground.
fn copter_stayed_down(copter: bool, has_disarm: bool, has_land_event: bool) -> bool {
    copter && has_disarm && !has_land_event
}

/// With ARMING_REQUIRE 0 a rover or a plane is armed from power-on (AP_Arming::is_armed) and writes no record of it.
fn needs_no_arming(parms: &BTreeMap<String, f64>) -> bool {
    parms.get("ARMING_REQUIRE") == Some(&0.0)
}

/// What a rover's log says the vehicle is, by FRAME_CLASS. None for another vehicle.
fn rover_class(parms: &BTreeMap<String, f64>) -> Option<String> {
    let class = parms.get("ATC_STR_RAT_P").and(parms.get("FRAME_CLASS"))?;
    let name = match *class as i64 {
        1 => "Rover",
        2 => "Boat",
        3 => "Balance bot",
        _ => "Undefined",
    };
    Some(format!("{name} (FRAME_CLASS {class})"))
}

/// The outputs that drive the motors of a multirotor, by SERVOn_FUNCTION. None for a log without those parameters.
/// An omni rover gives its wheels the same functions, and a wheel at full output is a fast rover.
fn motor_outputs(parms: &BTreeMap<String, f64>) -> Option<Vec<u32>> {
    if parms.contains_key("ATC_STR_RAT_P") {
        return Some(Vec::new());
    }
    let functions: Vec<(u32, f64)> = (1..=32).filter_map(|i| Some((i, *parms.get(&format!("SERVO{i}_FUNCTION"))?))).collect();
    (!functions.is_empty()).then(|| functions.into_iter().filter(|(_, f)| motor_of(*f).is_some()).map(|(i, _)| i).collect())
}

/// The PWM of a motor at full thrust: MOT_SPIN_MAX of the way from MOT_PWM_MIN to MOT_PWM_MAX
/// (AP_MotorsMulticopter::output_to_pwm, Thrust_Linearization::thrust_to_actuator). Q_M_ on a quadplane.
fn full_thrust_pwm(parms: &BTreeMap<String, f64>) -> f64 {
    let get = |name: &str, low: f64, high: f64, default: f64| {
        ["MOT_", "Q_M_"].iter().find_map(|prefix| parms.get(&format!("{prefix}{name}"))).copied().filter(|v| (low..=high).contains(v)).unwrap_or(default)
    };
    let (min, max) = (get("PWM_MIN", 500.0, 1500.0, 1000.0), get("PWM_MAX", 1100.0, 2200.0, 2000.0));
    min + (max - min) * get("SPIN_MAX", 0.5, 1.0, 0.95)
}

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
    /// BAT.CurrTot, mAh since the start.
    used_mah: f64,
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
    let mut has_disarm = false;
    let mut copter = false;
    // The parameters the log starts with. A log that opens in flight writes its first outputs before them.
    let mut first_parms: BTreeMap<String, f64> = BTreeMap::new();
    let mut incomplete = false;
    // The attitude error and what decides whether it counts, for `control_of`.
    let mut control_records: Vec<(u64, ControlRecord)> = Vec::new();
    let mut other_vehicle = false;
    walk_only(bytes, &formats, &["ARM", "ATT", "CTUN", "ERR", "EV", "MODE", "MSG", "PARM", "VER"], |fmt, _, values| {
        let us = time_us(fmt, values).unwrap_or(0);
        if fmt.name == "ATT" {
            if let Some(deg) = thrust_error_deg(fmt, values).filter(|_| us > 0) {
                control_records.push((us, ControlRecord::Error(deg)));
            }
        } else if fmt.name == "CTUN" {
            if let Some(height) = field_f64(fmt, values, "Alt").filter(|height| height.is_finite()) {
                control_records.push((us, ControlRecord::Height(height)));
            }
        } else if fmt.name == "MODE" {
            if let Some(mode) = field_u64(fmt, values, "Mode").or_else(|| field_u64(fmt, values, "ModeNum")) {
                control_records.push((us, ControlRecord::Mode(mode)));
            }
        } else if fmt.name == "ERR" {
            let sub = field_u64(fmt, values, "Subsys").or_else(|| field_u64(fmt, values, "SubSys"));
            if sub == Some(12) && field_u64(fmt, values, "ECode") != Some(0) {
                control_records.push((us, ControlRecord::Crash));
            }
        } else if fmt.name == "VER" {
            other_vehicle |= field_str(fmt, values, "FWS").is_some_and(|fws| names_other_vehicle(&fws));
        } else if fmt.name == "PARM" {
            if let (Some(name), Some(value)) = (field_str(fmt, values, "Name"), field_f64(fmt, values, "Value")) {
                first_parms.entry(name).or_insert(value);
            }
        } else if fmt.name == "MSG" {
            if let Some(msg) = field_str(fmt, values, "Message") {
                copter |= msg.starts_with("ArduCopter");
                other_vehicle |= names_other_vehicle(&msg);
            }
        } else if fmt.name == "ARM" {
            if let Some(state) = field_u64(fmt, values, "ArmState") {
                control_records.push((us, ControlRecord::Armed(state == 1)));
                has_arming = true;
                has_disarm |= state != 1;
                first_arm_event.get_or_insert(state == 1);
            }
        } else {
            match field_u64(fmt, values, "Id") {
                Some(id @ (EV_LAND_COMPLETE | EV_NOT_LANDED)) => control_records.push((us, ControlRecord::Landed(id == EV_LAND_COMPLETE))),
                Some(id @ (10 | 11 | 15)) => control_records.push((us, ControlRecord::Armed(id != 11))),
                _ => {}
            }
            match field_u64(fmt, values, "Id") {
                Some(id @ (10 | 11 | 15)) => {
                    has_arming = true;
                    if id != 15 {
                        has_disarm |= id == 11;
                        first_arm_event.get_or_insert(id == 10);
                    }
                }
                Some(EV_LAND_COMPLETE) if first_land_event.is_none() => first_land_event = Some(true),
                Some(EV_NOT_LANDED) if first_land_event.is_none() => first_land_event = Some(false),
                _ => {}
            }
        }
    }, &mut incomplete);
    let always_armed = !has_arming && needs_no_arming(&first_parms);
    has_arming |= always_armed;
    // The land detector logs only changes: before its first event the vehicle was in the other state.
    let never_flew = copter_stayed_down(copter, has_disarm, first_land_event.is_some());
    let land_known = first_land_event.is_some() || never_flew;
    let mut landed = first_land_event.is_some_and(|first| !first) || never_flew;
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
    let armed_from_start = always_armed || first_arm_event == Some(false);
    // ArduPlane's desired roll is a navigation demand that the roll loop follows at its own rate: a quick stick reversal
    // puts it 100° ahead of a healthy plane. ArduPilot has this check on ArduCopter only.
    let control = control_of(&control_records, !other_vehicle, armed_from_start, landed, in_air);
    drop(control_records);
    let mut reports = Reports::default();
    let mut armed_by_force: Option<u64> = None;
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

    // GPS (tracked overall and in-flight while armed), of the receiver in use
    let mut overall_lowest_fix = 10u64;
    let mut armed_min_fix = 10u64;
    // The worst moment in flight: fix, satellites then, and when.
    let mut worst_fix: Option<(u64, u64, u64)> = None;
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
    let mut ekf_lanes: Vec<LaneSwitch> = Vec::new();
    let mut ekf_recent: std::collections::VecDeque<(u64, [f64; 4])> = std::collections::VecDeque::new();
    let mut ekf_errors = 0usize;
    let mut ekf_failsafes = 0usize;
    let mut first_ekf_failsafe_us = 0u64;
    // The same of a rover in a mode that needs no position.
    let rover = first_parms.contains_key("ATC_STR_RAT_P");
    let mut mode_number: Option<u64> = None;
    let mut ekf_unneeded = 0usize;
    let mut first_ekf_unneeded_us = 0u64;
    let mut ekf_yaw_resets = 0usize;
    // The EKFYawReset event says only that the yaw estimate jumped. The EKF's text at that moment says why: its first
    // alignment after takeoff, an anomaly near the ground, or an emergency. A lane switch writes the event too.
    let mut yaw_reset_us: Vec<u64> = Vec::new();
    let mut yaw_texts: Vec<(u64, YawText)> = Vec::new();
    let mut ekf_alt_resets = 0usize;

    // Motors & actuators
    let mut motor_saturation_count = 0usize;
    let mut first_motor_saturation_us = 0u64;
    let mut last_motor_saturation_us = 0u64;
    // The throttle the controller asked for (CTUN.ThO, 0..1) at the saturated samples, in any mode: outputs at their
    // ceiling under a full throttle demand are that demand, and under a demand near hover they are a missing margin.
    let mut last_pilot_throttle: Option<f64> = None;
    // The motor outputs, and their PWM at full thrust: 1949 and 1950 are both that for 1950, as the output is cut to
    // whole microseconds. A log that does not name the
    // functions of its outputs is judged on the first eight.
    let motor_columns: Vec<String> = motor_outputs(&first_parms).unwrap_or_else(|| (1..=8).collect()).into_iter().map(|i| format!("C{i}")).collect();
    let saturation_pwm = full_thrust_pwm(&first_parms).round() - 1.0;
    let (mut saturation_throttle_sum, mut saturation_throttle_count) = (0.0f64, 0usize);
    let mut hover_throttle_sum = 0.0f64;
    let mut hover_throttle_count = 0usize;
    let mut rcou_samples = 0usize;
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

    walk_only(bytes, &formats, &["ARM", "BAT", "CTUN", "EKF4", "ERR", "EV", "GPS", "IMU", "IMU2", "IMU3", "MODE", "MOT", "MSG", "NKF4", "PARM", "PM", "POWR", "RCO2", "RCO3", "RCOU", "VER", "VIBE", "WDOG", "XKF4"], |fmt, _, values| {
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
        // What the records say after control was lost is its result, and no cause.
        let judged = !control.after_loss(us);
        let flying = in_air(is_armed, landed) && judged;
        let armed_or_unknown = (is_armed || !has_arming) && judged;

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
            if inst < INS_INSTANCES && judged && (is_armed || first_armed_us == 0) {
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
                if let Some(text) = yaw_text(&msg) {
                    yaw_texts.push((us, text));
                }
                reports.take_text(us, flying, &msg);
                // On the ground after disarming the EKF goes back to its first core: that is not a fault.
                if let (true, Some(core)) = (flying, lane_of(&msg)) {
                    take_lane_switch(&mut ekf_lanes, &ekf_recent, us, core);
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
                if state == 1 && field_u64(fmt, values, "Forced") == Some(1) {
                    armed_by_force.get_or_insert(us);
                }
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
                    // A reset on the ground before or between flights is not an in-flight one. A log without arming
                    // records does not say which this is, and the first one after boot is the alignment.
                    if flying && has_arming {
                        yaw_reset_us.push(us);
                        if first_ekf_spike_us == 0 && us > 0 {
                            first_ekf_spike_us = us;
                        }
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
                bat.used_mah = bat.used_mah.max(field_f64(fmt, values, "CurrTot").unwrap_or(0.0));
            }
        } else if fmt.name == "GPS" {
            // GPS.Status is the fix type since ArduPilot 3.x. FixType is read for an older log.
            let f = field_u64(fmt, values, "Status").or_else(|| field_u64(fmt, values, "FixType")).unwrap_or(0);
            let s = field_u64(fmt, values, "NSats").unwrap_or(0);
            let h = field_f64(fmt, values, "HDop").unwrap_or(99.0);
            // GPS.U marks the receiver in use; a second one without a fix says nothing about the flight. A log from
            // before that field is read by its first receiver.
            let in_use = field_u64(fmt, values, "U").map_or_else(|| field_u64(fmt, values, "I").unwrap_or(0) == 0, |u| u != 0);
            if !in_use {
                return;
            }
            if f > 0 { overall_lowest_fix = overall_lowest_fix.min(f); }

            // GPS quality in flight only: the fix being acquired on the pad is not a fault. A log
            // without arming is judged from its first 3D fix on.
            gps_had_3d |= f >= 3;
            if flying && (has_arming || gps_had_3d) {
                gps_samples += 1;
                // Status 0 is no receiver: a loss when this one had a fix before.
                if f > 0 || gps_had_3d {
                    armed_min_fix = armed_min_fix.min(f);
                    if worst_fix.is_none_or(|(fix, sats, _)| (f, s) < (fix, sats)) {
                        worst_fix = Some((f, s, us));
                    }
                }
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
            reports.take_err(us, flying, sub, code);

            let sub_name = match sub {
                1 => "Main",
                2 => "Radio",
                3 => "Compass",
                4 => "OptFlow",
                5 => "Failsafe_Radio",
                6 => "Failsafe_Batt",
                7 => "Failsafe_GPS",
                8 => "Failsafe_GCS",
                9 => "Failsafe_Fence",
                10 => "Flight_Mode",
                11 => "GPS",
                12 if code != 0 => {
                    crash_detected = true;
                    if crash_time_us.is_none() { crash_time_us = Some(us); }
                    "Crash_Check"
                },
                12 => "Crash_Check",
                13 => "Flip",
                14 => "AutoTune",
                15 => "Parachutes",
                17 if code != 0 && flying && rover && rover_drives_without_position(mode_number) => {
                    ekf_unneeded += 1;
                    if first_ekf_unneeded_us == 0 { first_ekf_unneeded_us = us; }
                    "Failsafe_EKF_INAV"
                },
                16 if rover && rover_drives_without_position(mode_number) => "EKF_Check",
                // Code 0 is the end of a failure, not one more of it.
                16 => {
                    if code != 0 && flying {
                        ekf_errors += 1;
                        if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    }
                    "EKF_Check"
                },
                17 => {
                    if code != 0 && flying {
                        ekf_failsafes += 1;
                        if first_ekf_failsafe_us == 0 { first_ekf_failsafe_us = us; }
                        if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    }
                    "Failsafe_EKF_INAV"
                },
                18 => "Baro",
                19 => "CPU",
                20 => "Failsafe_ADSB",
                21 => "Terrain",
                22 => "Navigation",
                23 => "Failsafe_Terrain",
                // Here the code is the new core, and 0 is a core too.
                24 => {
                    if flying {
                        take_lane_switch(&mut ekf_lanes, &ekf_recent, us, code);
                        if first_ekf_spike_us == 0 && us > 0 { first_ekf_spike_us = us; }
                    }
                    "EKF_Primary"
                },
                25 => "Thrust_Loss_Check",
                26 => "Failsafe_Sensors",
                27 => "Failsafe_Leak",
                28 => "Pilot_Input",
                29 => "Failsafe_Vibe",
                30 => "Internal_Error",
                31 => "Failsafe_DeadReckon",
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
                ekf_recent.push_back((us, [sv, sp, sh, sm]));
                while ekf_recent.front().is_some_and(|(at, _)| us.saturating_sub(*at) > LANE_CAUSE_US) {
                    ekf_recent.pop_front();
                }
                ekf_seen.entry(fmt.name.clone()).or_default()
                    .add(us, ratio, field_u64(fmt, values, "SS"), field_u64(fmt, values, "FS"));
                if ratio > 1.0 && first_ekf_spike_us == 0 && us > 0 {
                    first_ekf_spike_us = us;
                }
            } else if let (true, Some(seen)) = (is_primary, ekf_seen.get_mut(&fmt.name)) {
                // Disarmed: a rejection still open ends here.
                seen.close_run(us);
            }
        } else if fmt.name == "RCOU" || fmt.name == "RCO2" || fmt.name == "RCO3" {
            // Motor saturation and hover throttle in flight: spool-up on the ground is not hover. Only the outputs that
            // drive motors count: a servo or a gimbal at its end stop is not a motor without margin.
            if flying {
                let mut sum_pwm = 0.0f64;
                let mut active_count = 0usize;
                for col in &motor_columns {
                    if let Some(v) = field_f64(fmt, values, col) {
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
                if active_count > 0 { rcou_samples += 1; }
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
                if let Some(thi) = throttle_out(fmt, values) {
                    last_pilot_throttle = Some(thi);
                }
            }
        } else if fmt.name == "WDOG" {
            watchdog_reset = true;
        } else if fmt.name == "MODE" {
            if let Some(reason) = field_u64(fmt, values, "Rsn") {
                reports.take_mode_reason(us, flying, reason);
            }
            mode_number = field_u64(fmt, values, "ModeNum").or_else(|| field_u64(fmt, values, "Mode"));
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
    // Only ArduCopter's land detector tells the air from the ground.
    let ends_above = control.ends_above.filter(|_| land_known && has_arming);

    // Finalize armed time: a log that ends armed (power lost, a cut file) was armed to its end.
    if is_armed && last_armed_start_us > 0 {
        armed_time_total_us += last_us.saturating_sub(last_armed_start_us);
    }

    // Identify servo functions; outputs 17 to 32 exist only with SERVO_32_ENABLE
    let mut servo_motors = Vec::new();
    let num_outputs = if parms.get("SERVO_32_ENABLE").is_some_and(|v| *v > 0.0) { 32 } else { 16 };
    for i in 1..=num_outputs {
        if let Some(motor) = parms.get(&format!("SERVO{i}_FUNCTION")).and_then(|f| motor_of(*f)) {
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
            say: say("audit.crash", json!({ "at": at(crash_time_us.unwrap_or(0)) })),
            recommendation: "Inspect log leading up to this timestamp for motor failure, battery brownout, or EKF disorientation.".into(),
        });
    }

    let control_lost = control.worst();
    if let Some(loss) = control_lost {
        issues.push(AuditIssue {
            severity: if loss.recovered { "warning" } else { "critical" }.into(),
            category: "crash".into(),
            say: say(if loss.recovered { "audit.control_regained" } else { "audit.control_lost" }, json!({ "at": at(loss.since), "deg": format!("{:.0}", loss.deg), "sec": format!("{:.1}", loss.held_s) })),
            recommendation: "The vehicle did not follow its desired attitude. Look at the motor outputs, the battery, and the events just before this time.".into(),
        });
    }
    let control_lost = control_lost.filter(|loss| !loss.recovered);
    if let Some(height) = ends_above {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "hardware".into(),
            say: say("audit.ends_in_air", json!({ "at": at(last_us), "height": format!("{height:.0}") })),
            recommendation: "Either the flight controller lost its power or stopped there, or the file is not the whole log: a download that broke off, or a log read while the vehicle was still armed. The next log of the board says which: WDOG, or a start in the air.".into(),
        });
    }

    // What the firmware reported by itself
    let where_flying = say(if !has_arming { "where.log_unarmed" } else if land_known { "where.flight" } else { "where.armed" }, json!({}));
    issues.extend(reports.issues(&where_flying));
    let refusals = if has_arming { Vec::new() } else { reports.last_refusals() };
    if !refusals.is_empty() {
        issues.push(AuditIssue {
            // An attempt that failed is what the log is about; the checks of a vehicle that only stood there are a note.
            severity: if reports.arm_refused { "warning" } else { "info" }.into(),
            category: "safety".into(),
            say: say("audit.arm_refused", json!({ "reasons": refusals })),
            recommendation: "The texts are the firmware's own (MSG). \"Arm:\" answers an attempt to arm, \"PreArm:\" is repeated while the vehicle stands.".into(),
        });
    }
    if let Some(us) = armed_by_force {
        issues.push(AuditIssue {
            severity: "info".into(),
            category: "safety".into(),
            say: say("audit.arm_forced", json!({ "at": at(us) })),
            recommendation: "A forced arming skips the arming checks (ARM.Forced). What they would have said is not in the log.".into(),
        });
    }
    if reports.crash_dump {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "hardware".into(),
            say: say("audit.crash_dump", json!({})),
            recommendation: "The firmware stopped in an earlier start, and the dump of that moment is still on the board as @SYS/crash_dump.bin. The arming checks refuse to arm while it is there, unless ARMING_CRSDP_IGN is 1. The ArduPilot developers can read the cause from it.".into(),
        });
    }
    issues.extend(known_bug_issues(&firmware_version, &parms, &reports));

    // 2. Watchdog
    if watchdog_reset {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "hardware".into(),
            say: say("audit.watchdog", json!({})),
            recommendation: "The firmware stopped answering and the watchdog restarted the board. The WDOG record names the task and the line (Task, IE, IEL, FL): search for them with the firmware version, and update the firmware.".into(),
        });
    }

    // 3. Vibrations & Clipping, in flight
    let total_clips: u64 = clips.values().sum();
    for (&imu, &n) in &clips {
        if n == 0 { continue; }
        let hard = n >= CLIP_WARN;
        issues.push(AuditIssue {
            severity: if hard { "warning" } else { "info" }.into(),
            category: "vibration".into(),
            say: say(if hard { "audit.clips_many" } else { "audit.clips" }, json!({ "imu": imu + 1, "n": n, "where": where_flying, "limit": CLIP_WARN })),
            recommendation: if rover {
                "The accelerometer reached its range limit, which corrupts the attitude and position estimate. Look for a hard impact with the ground, a loose or damaged wheel, propeller or motor mount, and check the flight controller's damping mount."
            } else {
                "The accelerometer reached its range limit, which corrupts the attitude and height estimate. Look for a loose propeller, a damaged motor bell or a hard impact, and check the flight controller's damping mount."
            }.into(),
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
            say: say("audit.vibration", json!({
                "imu": imu + 1, "level": format!("{level:.1}"), "where": where_flying, "warn": format!("{VIBE_WARN}"), "crit": format!("{VIBE_CRIT}"),
                "peak": format!("{:.1}", vibe_levels[&imu].iter().cloned().fold(0.0, f64::max)),
            })),
            recommendation: if rover {
                "Check the flight controller's damping mount, then look for a loose motor mount and a bent axle or propeller shaft. Rough ground, tracks and a gearbox shake a rover too."
            } else if critical {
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
        let (v, us) = if vcc_low { (min_vcc, min_vcc_us) } else { (max_vcc, max_vcc_us) };
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "power".into(),
            say: say(if vcc_low { "audit.vcc_low" } else { "audit.vcc_high" }, json!({
                "v": format!("{v:.2}"), "at": at(us), "low": if vbus_min > 0.0 { format!("{vbus_min:.1}") } else { "0".to_string() }, "high": format!("{VBUS_MAX}"),
                "min": format!("{min_vcc:.2}"), "max": format!("{max_vcc:.2}"),
            })),
            recommendation: "Check the power module and its cable, and move servos, LEDs and other loads off the flight controller's supply. A brown-out reboots the autopilot while the vehicle is moving.".into(),
        });
    }
    if overcurrent > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "power".into(),
            say: say("audit.overcurrent", json!({ "n": overcurrent, "at": at(first_overcurrent_us) })),
            recommendation: "A device on the flight controller's peripheral ports draws too much current: check telemetry radios, GPS, cameras and LEDs, and power heavy loads separately.".into(),
        });
    }

    // Battery, per instance in flight: the sag ArduPilot's resistance estimate gives at the peak
    // load, and the current held for 1 s against BATTn_CAPACITY.
    let mut battery_report = Vec::new();
    for (&inst, bat) in &batteries {
        let prefix = batt_prefix(inst);
        // MOT_BAT_VOLT_MAX is set to 4.2 V per cell of the pack that drives the motors: it tells a big pack that took off
        // half empty from a smaller one.
        let from_param = if inst == 0 { ["MOT_BAT_VOLT_MAX", "Q_M_BAT_VOLT_MAX"].iter().find_map(|name| parms.get(*name)).map_or(0, |v| (v / 4.2).round() as u32) } else { 0 };
        let cells = ((bat.max_rest_v / CELL_MAX_V).ceil() as u32).max(from_param).max(1);
        let sag = sustained_peak(&bat.sag, 1_000_000);
        let peak_current = sustained_peak(&bat.current, 1_000_000);
        let capacity = parms.get(&format!("{prefix}CAPACITY")).copied().filter(|c| *c > 0.0);
        let overdrawn = capacity.filter(|mah| bat.used_mah > CAPACITY_OVERDRAWN * mah);
        if let Some(mah) = overdrawn {
            issues.push(AuditIssue {
                severity: "warning".into(),
                category: "power".into(),
                say: say("audit.capacity_wrong", json!({ "battery": inst + 1, "used": format!("{:.0}", bat.used_mah), "param": format!("{prefix}CAPACITY"), "mah": format!("{mah:.0}") })),
                recommendation: format!("The remaining charge the ground station and the OSD show is calculated from {prefix}CAPACITY, and {prefix}LOW_MAH counts down from it. Set the capacity of the pack. If it is right, the current sensor reads too much ({prefix}AMP_PERVLT, {prefix}AMP_OFFSET)."),
            });
        }
        let c_rate = match (peak_current, capacity.filter(|_| overdrawn.is_none())) {
            (Some((_, a)), Some(mah)) => Some(a / (mah / 1000.0)),
            _ => None,
        };
        if let Some((us, sag_v)) = sag {
            let per_cell = sag_v / cells as f64;
            if per_cell > SAG_WARN_PER_CELL {
                let critical = per_cell > SAG_CRIT_PER_CELL;
                issues.push(AuditIssue {
                    severity: if critical { "critical" } else { "warning" }.into(),
                    category: "power".into(),
                    say: say("audit.sag", json!({
                        "battery": inst + 1, "cell": format!("{per_cell:.2}"), "sag": format!("{sag_v:.2}"), "cells": cells, "rest": format!("{:.1}", bat.max_rest_v), "at": at(us),
                        "res": format!("{:.0}", bat.max_res * 1000.0), "limit": format!("{}", if critical { SAG_CRIT_PER_CELL } else { SAG_WARN_PER_CELL }),
                    })),
                    recommendation: "The pack's internal resistance is high for this load. Measure it on a charger and compare with earlier readings, check the connectors and wiring for a bad joint, and use a higher-rated pack if it confirms.".into(),
                });
            }
        }
        if let (Some(c), Some((us, amps)), Some(mah)) = (c_rate, peak_current, capacity) {
            if c > C_RATE_WARN {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "power".into(),
                    say: say("audit.c_rate", json!({
                        "battery": inst + 1, "amps": format!("{amps:.1}"), "at": at(us), "c": format!("{c:.1}"), "param": format!("{prefix}CAPACITY"), "mah": format!("{mah:.0}"), "limit": format!("{C_RATE_WARN}"),
                    })),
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
            say: say("audit.ekf_failsafe", json!({ "n": ekf_failsafes, "where": where_flying, "at": at(first_ekf_failsafe_us) })),
            recommendation: "FS_EKF_ACTION sets what the vehicle does then. Look at the GPS, the compass and the clipping of the accelerometers just before this time.".into(),
        });
    }

    if ekf_unneeded > 0 {
        issues.push(AuditIssue {
            severity: "info".into(),
            category: "ekf".into(),
            say: say("audit.ekf_unneeded", json!({ "n": ekf_unneeded, "where": where_flying, "at": at(first_ekf_unneeded_us) })),
            recommendation: "The rover did not react: MANUAL, ACRO, STEERING and HOLD need no position. The other modes are refused until the EKF has one.".into(),
        });
    }

    if !ekf_lanes.is_empty() {
        let mut causes = Vec::new();
        for (i, id) in ["ekf.velocity", "ekf.position", "ekf.height", "ekf.compass"].into_iter().enumerate() {
            let ratio = ekf_lanes.iter().map(|lane| lane.ratios[i]).fold(0.0, f64::max);
            if ratio > 1.0 {
                causes.push(say(id, json!({ "v": format!("{ratio:.1}") })));
            }
        }
        if causes.is_empty() {
            causes.push(say("ekf.none", json!({})));
        }

        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            say: say("audit.ekf_lanes", json!({ "n": ekf_lanes.len(), "where": where_flying, "at": at(ekf_lanes[0].us), "sec": LANE_CAUSE_US / 1_000_000, "causes": causes })),
            recommendation: "The EKF leaves a core when another core fits its measurements better. Compare the IMUs of the two cores (IMU, XKF1 and XKF4 by C) just before the switch.".into(),
        });
    } else if ekf_errors > 0 && ekf_failsafes == 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            say: say("audit.ekf_errors", json!({ "n": ekf_errors, "where": where_flying })),
            recommendation: "Check compass variance, GPS quality, and accelerometer vibrations.".into(),
        });
    }

    if let (Some((since, held, peak)), true, 0) = (ekf.longest, ekf_lanes.is_empty(), ekf_failsafes) {
        let sustained = held >= EKF_REJECT_HELD_S;
        issues.push(AuditIssue {
            severity: if sustained { "warning" } else { "info" }.into(),
            category: "ekf".into(),
            say: say(if sustained { "audit.ekf_rejected" } else { "audit.ekf_rejected_briefly" }, json!({
                "source": ekf_source, "n": ekf.rejected, "sec": format!("{held:.1}"), "at": at(since), "peak": format!("{peak:.2}"), "held": format!("{EKF_REJECT_HELD_S}"),
            })),
            recommendation: "See which of SV, SP, SH and SM went above 1 and check that sensor: GPS for velocity and position, the barometer for height, the compass and magnetic interference from motor current for SM.".into(),
        });
    }
    if ekf.nan_faults > 0 {
        issues.push(AuditIssue {
            severity: "critical".into(),
            category: "ekf".into(),
            say: say("audit.ekf_nan", json!({ "n": ekf.nan_faults, "source": ekf_source, "at": at(ekf.first_nan_us) })),
            recommendation: "Do not arm again before the cause is found: check IMU health, vibration and the EKF messages around that time.".into(),
        });
    }
    if ekf.glitching > 0 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            say: say("audit.ekf_glitch", json!({ "n": ekf.glitching, "source": ekf_source, "at": at(ekf.first_glitch_us) })),
            recommendation: "Compare GPA.SAcc with 1.5 m/s and XKF4 SV and SP with 1 at that time. Usual causes are a weak sky view, reflections from structures, and interference from electronics near the GPS.".into(),
        });
    }

    // Each reset once, by what the EKF wrote about it. The heading jumps at a lane switch too, and that is reported above.
    let mut yaw_resets: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    for us in &yaw_reset_us {
        if ekf_lanes.iter().any(|lane| lane.us.abs_diff(*us) <= LANE_RECORDS_US) {
            continue;
        }
        let texts: Vec<YawText> = yaw_texts.iter().filter(|(at, _)| at.abs_diff(*us) <= YAW_TEXT_US).map(|(_, text)| *text).collect();
        let id = if texts.contains(&YawText::Emergency) {
            "audit.yaw_emergency"
        } else if texts.contains(&YawText::GroundAnomaly) {
            "audit.yaw_ground"
        } else if texts.contains(&YawText::Aligned) {
            continue;
        } else {
            "audit.yaw_reset"
        };
        yaw_resets.entry(id).or_insert((0, *us)).0 += 1;
    }
    let yaw_realignments: usize = yaw_resets.values().map(|(n, _)| n).sum();
    for (id, (n, first)) in &yaw_resets {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "ekf".into(),
            say: say(id, json!({ "n": n, "where": where_flying, "at": at(*first) })),
            recommendation: match *id {
                "audit.yaw_emergency" => "The compass gave a wrong heading: calibrate it, and look for current-carrying wires and magnets near it.",
                "audit.yaw_ground" => "Metal or a cable near the takeoff point distorts the compass until the vehicle climbs. If it repeats at a clear place, the source is on the vehicle: calibrate the compass and move it away from the power wires.",
                _ => "Look at the MSG records and the compass (MAG, XKF3 innovations) at that time.",
            }.into(),
        });
    }

    // 6. GPS in flight. HDop is its median over 2 s, so one sample is not the level.
    let hdop_held = sustained_peak(&hdop_samples, HDOP_HELD_US);
    let armed_max_hdop = hdop_held.map_or(0.0, |(_, h)| h);
    // A vehicle whose EKF takes its position and velocity from another source flies without GPS: a poor fix is no fault
    // there. EK3_SRCn_POSXY and _VELXY 3 are GPS, the default of the first set.
    let ekf_sources: Vec<f64> = (1..=3).flat_map(|n| ["POSXY", "VELXY"].map(|kind| format!("EK3_SRC{n}_{kind}"))).filter_map(|name| parms.get(&name).copied()).collect();
    let flies_on_gps = ekf_sources.is_empty() || ekf_sources.contains(&3.0);
    if let (true, true, Some((fix, sats, us))) = (first_armed_us > 0, flies_on_gps, worst_fix.filter(|(fix, ..)| *fix < 3)) {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "gps".into(),
            say: say("audit.gps_fix", json!({ "where": where_flying, "at": at(us), "fix": fix, "sats": sats })),
            recommendation: "The modes that hold a position (Loiter, RTL, Auto) need a 3D fix (type 3 or more). Give the GPS a clear view of the sky, away from electronics that radiate.".into(),
        });
    } else if let (true, true, Some((us, h))) = (first_armed_us > 0, flies_on_gps, hdop_held.filter(|(_, h)| *h > 2.0)) {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "gps".into(),
            say: say("audit.gps_hdop", json!({ "where": where_flying, "hdop": format!("{h:.1}"), "at": at(us), "sats": armed_min_sats })),
            recommendation: "Poor satellite geometry makes the horizontal position less accurate.".into(),
        });
    }

    // 7. Motor Saturation & Thrust Headroom
    let saturation_pilot_throttle = (saturation_throttle_count > 0).then(|| saturation_throttle_sum / saturation_throttle_count as f64);
    if motor_saturation_count > 10 {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "motors".into(),
            say: match saturation_pilot_throttle {
                Some(thi) => say("audit.saturation_demand", json!({ "n": motor_saturation_count, "pwm": format!("{saturation_pwm:.0}"), "demand": format!("{:.0}", thi * 100.0) })),
                None => say("audit.saturation", json!({ "n": motor_saturation_count, "pwm": format!("{saturation_pwm:.0}") })),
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
            say: say("audit.hover_high", json!({ "v": format!("{estimated_hover_pct:.1}") })),
            recommendation: "Multirotor requires >35% thrust margin to recover from descents and fight wind gusts. Reduce takeoff weight or upgrade propulsion.".into(),
        });
    }

    // 8. Safety Configuration Parameters (AMC / ardupilot-mcp alignment)
    // ARMING_CHECK names the checks to do until 4.6, ARMING_SKIPCHK the checks to skip since 4.7 (-1 is all of them).
    let checks_off = [("ARMING_CHECK", 0.0), ("ARMING_SKIPCHK", -1.0)].into_iter().find(|(name, off)| parms.get(*name) == Some(off));
    if let Some((name, off)) = checks_off {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "safety".into(),
            say: say("audit.arming_off", json!({ "param": name, "v": format!("{off}") })),
            recommendation: format!("The vehicle arms with a fault that these checks would find. Set {name} to its default, {}.", if name == "ARMING_CHECK" { "1 (all checks)" } else { "0 (nothing skipped)" }),
        });
    }
    // The battery failsafe has two stages. A stage acts when it has an action and a voltage or a capacity to act at.
    if parms.get("BATT_MONITOR").is_some_and(|monitor| *monitor > 0.0) && parms.contains_key("BATT_FS_LOW_ACT") {
        let stage = |act: &str, volt: &str, mah: &str| {
            let action = parms.get(act).is_some_and(|v| *v != 0.0);
            (action, action && !(parms.get(volt) == Some(&0.0) && parms.get(mah) == Some(&0.0)))
        };
        let (low, critical) = (stage("BATT_FS_LOW_ACT", "BATT_LOW_VOLT", "BATT_LOW_MAH"), stage("BATT_FS_CRT_ACT", "BATT_CRT_VOLT", "BATT_CRT_MAH"));
        if !low.1 && !critical.1 {
            issues.push(AuditIssue {
                severity: "warning".into(),
                category: "safety".into(),
                say: say(if low.0 || critical.0 { "audit.battery_fs_never" } else { "audit.battery_fs_off" }, json!({})),
                recommendation: "The autopilot does not return, land or stop by itself when the battery runs low. Set the action and the voltage of a stage: BATT_FS_LOW_ACT with BATT_LOW_VOLT, BATT_FS_CRT_ACT with BATT_CRT_VOLT.".into(),
            });
        }
    }
    // FS_THR_ENABLE on ArduCopter and Rover. ArduPlane's THR_FAILSAFE 2 ignores the lost input and starts no failsafe.
    let radio_off = parms.get("FS_THR_ENABLE").filter(|v| **v == 0.0).map(|v| ("FS_THR_ENABLE", *v))
        .or_else(|| parms.get("THR_FAILSAFE").filter(|v| **v == 0.0 || **v == 2.0).map(|v| ("THR_FAILSAFE", *v)))
        // Rover's one action for a lost radio and a lost ground station.
        .or_else(|| parms.get("FS_ACTION").filter(|v| **v == 0.0).map(|v| ("FS_ACTION", *v)));
    if let Some((name, value)) = radio_off {
        issues.push(AuditIssue {
            severity: "warning".into(),
            category: "safety".into(),
            say: say("audit.radio_fs_off", json!({ "param": name, "v": format!("{value}") })),
            recommendation: if name == "FS_ACTION" {
                "The autopilot does nothing by itself when the RC signal is lost. FS_ACTION = 2, the default, is Hold: the rover stops.".into()
            } else {
                format!("The autopilot does nothing by itself when the RC signal is lost. {name} = 1 turns the failsafe on.")
            },
        });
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
                    say: say("audit.accel_uncalibrated", json!({ "imu": imu, "params": names.acc_offs[0].trim_end_matches('X').to_string() + "X/Y/Z" })),
                    recommendation: "Do the accelerometer calibration. Without it the attitude estimate carries the sensor's own offset.".into(),
                });
            } else if out_of_range {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    say: say("audit.accel_out_of_range", json!({
                        "imu": imu, "offs_max": format!("{ACC_OFFS_MAX}"), "scale_min": format!("{ACC_SCAL_MIN}"), "scale_max": format!("{ACC_SCAL_MAX}"),
                        "offsets": format!("{:.2}, {:.2}, {:.2}", offs[0], offs[1], offs[2]), "scale": format!("{:.3}, {:.3}, {:.3}", scal[0], scal[1], scal[2]),
                    })),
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
            for (t, us) in below.into_iter().chain(above) {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    say: say("audit.temperature", json!({
                        "imu": imu, "t": format!("{t:.1}"), "at": at(us), "min": format!("{tmin:.1}"), "max": format!("{tmax:.1}"),
                        "params": names.tcal_enable.trim_end_matches("ENABLE").to_string() + "TMIN/TMAX",
                        "sensors": tcal_sensors.iter().map(|s| sensor_say(s)).collect::<Vec<_>>(),
                    })),
                    recommendation: "Repeat the IMU temperature calibration over a range that covers the temperatures this vehicle flies at.".into(),
                });
            }
        }

        for (sensor, count, first) in [("accelerometer", seen.acc_unhealthy, seen.first_acc_unhealthy_us), ("gyro", seen.gyr_unhealthy, seen.first_gyr_unhealthy_us)] {
            if count > 0 {
                issues.push(AuditIssue {
                    severity: "warning".into(),
                    category: "hardware".into(),
                    say: say("audit.imu_unhealthy", json!({ "imu": imu, "sensor": sensor_say(sensor), "n": count, "of": seen.samples, "where": say(if first_armed_us > 0 { "where.armed" } else { "where.log" }, json!({})), "at": at(first) })),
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
    let ekf_events = ekf_errors + ekf_failsafes + ekf_lanes.len() + yaw_realignments;
    let assessed = [
        ("vibrations", !vibe_levels.is_empty() || total_clips > 0),
        ("ekf", ekf.samples > 0 || ekf_events > 0),
        ("power", count_vcc > 0 || !batteries.is_empty() || overcurrent > 0),
        ("gps", gps_samples > 0),
        ("motors", rcou_samples > 0 || mot_thh.is_some()),
        ("crash", control.armed_samples > 0 || lost),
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

    // Subsystem status helper
    // Info issues are reported and do not change a status; a check with nothing to measure is NOT_ASSESSED.
    let cat_status = |cat: &str, measured: bool, missing: String| -> (&'static str, String) {
        let cat_issues: Vec<&AuditIssue> = issues.iter().filter(|i| i.category == cat).collect();
        let worst = |sev: &str| cat_issues.iter().find(|i| i.severity == sev).map(|i| say_text(&i.say));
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

    let no_records = || format!("No records for this check {}", say_text(&where_flying));
    let (vibe_status, vibe_summary) = cat_status("vibration", measured("vibrations"), no_records());
    let (ekf_status, ekf_summary) = cat_status("ekf", measured("ekf"), no_records());
    let (power_status, power_summary) = cat_status("power", measured("power"), no_records());
    let (gps_status, gps_summary) = cat_status("gps", measured("gps"), no_records());
    let no_motors = motor_outputs(&parms).is_some_and(|outputs| outputs.is_empty());
    let (motors_status, motors_summary) = cat_status("motors", measured("motors"), if no_motors { "No output drives a multirotor motor (SERVOn_FUNCTION)".to_string() } else { no_records() });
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
        "hardware": {
            "firmware": if firmware_version.is_empty() { "ArduPilot (from log)" } else { &firmware_version },
            "firmware_age": crate::research::parse_release(&firmware_version).and_then(|v| crate::research::firmware_age(&firmware_version, v)),
            "frame": rover_class(&parms).unwrap_or(if frame_type.is_empty() { "Generic".into() } else { frame_type }),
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
            "ekf_lane_switches": ekf_lanes.iter().map(|lane| json!({ "time_us": lane.us, "new_core": lane.core })).collect::<Vec<_>>(),
            "ekf_yaw_resets": ekf_yaw_resets,
            "ekf_yaw_alignments": yaw_texts.iter().filter(|(_, text)| *text == YawText::Aligned).count(),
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
                Some(n) if firmware_version.contains("Rover") => crate::link::rover_mode(n),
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
            "issues": issues.iter().map(|i| json!({
                "severity": i.severity, "category": i.category, "message": say_text(&i.say), "recommendation": i.recommendation, "say": i.say,
            })).collect::<Vec<_>>()
        },
        "note": audit_note(ekf_events > 0, issues.iter().any(|issue| issue.category == "crash")),
    })
}

/// The lines about EKF events and about a lost attitude come only with a log that has them.
fn audit_note(ekf_events: bool, crash: bool) -> String {
    let mut text = String::from(note!(
        "`issues`: each rule that fired, with the number that fired it. A rule that did not fire is not in the list.",
        "`issues` null: no rule fired.",
        "`phases`: which time the rules read. armed_and_land_detector: armed time between ArduCopter's NotLanded and LandComplete events (in_air_s); armed: armed time, for a log without those events; whole_log: a log with no arming. Vibration, clipping, battery, GPS and motor rules read that in-air time, and so do the navigation fields named armed_; board voltage, EKF and IMU rules read armed time.",
        "A check with no records in its time has nothing to assess: its status in health.categories is NOT_ASSESSED, and a null value in power or navigation is that case. When no flight check could be assessed, health.score and verdict.safe_to_fly are null and health.status is NOT_ASSESSED.",
        "`score`: starts at 100 and loses 30 for each critical issue and 10 for each warning; an info issue costs nothing and leaves its category PASS. It counts the rules that fired. It does not weigh them, and it is not a measurement. The status is PASS from 85, WARN from 60, and FAIL below that, when a crash was logged, or when attitude control was lost and did not come back.",
        "`p95_per_imu`: the 95th percentile of VIBE's worst axis per IMU against ArduPilot's 30 and 60 m/s²; clips are the rise of each IMU's VIBE clip counter in flight, a warning from 100.",
        "`ekf_source`: the innovation rule reads this message of the primary core: SV, SP, SH and SM are square roots of the test ratios, above 1.0 the measurement is rejected, and a rejection held for 1 s is a warning, a shorter one info.",
        "`vcc_min`: the board voltage counts armed time without USB power (POWR.Flags), against BRD_VBUS_MIN (4.3 V by default) to 5.8 V, the range ArduPilot's arming check accepts.",
        "`batteries`: per battery instance: peak_sag_v is BAT.VoltR - BAT.Volt held for 1 s, from ArduPilot's own internal resistance estimate; cells_estimated is the highest resting voltage over 4.35 V, rounded up, or MOT_BAT_VOLT_MAX over 4.2 V when that is more; peak_c_rate is the current held for 1 s over BATTn_CAPACITY, and null when the battery gave over 1.5 times that capacity: then the capacity or the current sensor in the log is wrong. Sag above 0.5 V per cell is a warning and above 1.0 V critical, above 30C a warning: these limits are FlightMD's, ArduPilot sets none.",
        "`armed_max_gps_hdop`: the highest HDop median over 2 s with a 3D fix. GPS values are of the receiver in use (GPS.U). With EK3_SRCn set to another position source, GPS quality is no issue.",
        "`hover_throttle_pct`: the throttle the vehicle hovers at, from the source hover_throttle_from names.",
        "`hover_throttle_pct` null: the log has neither source of it.",
        "`first_saturation_us`: saturation_count counts the samples of the motor outputs (SERVOn_FUNCTION) at saturation_pwm_us or above in flight, the PWM of full thrust by MOT_PWM_MIN, MOT_PWM_MAX and MOT_SPIN_MAX, between first_saturation_us and last_saturation_us; saturation_throttle_demand_pct is the mean throttle the controller asked for (CTUN.ThO) at those samples, in any mode. Outputs saturated under a demand near full are that demand; outputs saturated under a demand near hover_throttle_pct are a missing thrust margin.",
        "`mean_output_pct`: the mean motor PWM in flight as a share of 1000 to 2000 us. It is an output level and not the hover throttle: the thrust curve and the PWM range stand between the two.",
        "`recent_errors`: a failsafe or an error the autopilot reported itself (ERR, the failsafe reason of a MODE change, MSG) is an issue when it came in flight, and an internal error at any time.",
        "`safe_to_fly`: true means no critical rule fired in this log. It is not a clearance for the next flight.",
        "`firmware_age`: the firmware that wrote the log against the latest stable release of its vehicle type today: series_behind counts the major.minor series between them; newer_than_stable marks a development or beta build. The vehicle may run other firmware now. A known bug of the release is an issue only when the log has the receiver protocol or the parameter it acts on.",
        "`imu`: per IMU instance: accel_calibration is none (offsets all 0, as ArduPilot's pre-arm check reads it), out_of_range (outside what ArduPilot's accelerometer calibration accepts) or ok; temp_cal names the sensors whose temperature correction is enabled; temperatures and unhealthy records count armed time only, or the whole log when it has no arming.",
        "`key_intervals`: the moments around the worst value of each kind.",
    ));
    if ekf_events {
        text.push_str(note!(
            "`ekf_lane_switches`: each change of the primary EKF core in flight once; the return to the first core after disarming is not in it.",
            "`ekf_errors`, `ekf_failsafes`: ekf_errors counts the EKF check failures (ERR 16) and ekf_failsafes the EKF failsafes (ERR 17) in flight, without the records that they ended.",
            "`ekf_yaw_resets`: counts every EKFYawReset event; ekf_yaw_alignments counts the EKF's own yaw alignments. A reset at an alignment or at a lane switch is that event, and it is not an issue of its own.",
        ));
    }
    if crash {
        text.push_str(note!(
            "Attitude control lost is an angle over 30° between the desired and the actual direction of thrust for 1 s in flight, from ATT: the angle and the limit of ArduCopter's parachute check. It is read on multirotors only, and not in ACRO, FLIP, AUTOROTATE and TURTLE. A loss the vehicle flew on from, 3 s on its target and more than 5 m above the takeoff point, is a warning.",
            "The records from a loss to its end, and from the last loss or a crash to the next arming, show the fall and not its cause. The rules for measured values do not read them.",
        ));
    }
    text
}

/// The audit as the assistant reads it: an issue's message is its sentence, and `say` holds the same one for the app.
fn audit_for_reading(mut res: Value) -> Value {
    for issue in res["verdict"]["issues"].as_array_mut().into_iter().flatten() {
        if let Some(issue) = issue.as_object_mut() {
            issue.remove("say");
        }
    }
    res
}

/// A firmware line of a vehicle that is not a copter.
fn names_other_vehicle(line: &str) -> bool {
    line.starts_with("Ardu") && ["Plane", "Rover", "Sub"].iter().any(|v| line.contains(v)) || line.starts_with("Blimp") || line.starts_with("AntennaTracker")
}

fn sensor_say(sensor: &str) -> Value {
    say(if sensor == "gyro" { "sensor.gyro" } else { "sensor.accelerometer" }, json!({}))
}

pub fn audit(id: &str) -> Value {
    let bytes = match read_id(id) {
        Ok(b) => b,
        Err(e) => return json!({ "ok": false, "error": e }),
    };
    audit_for_reading(audit_bytes(&bytes))
}
