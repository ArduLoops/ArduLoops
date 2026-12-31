// Heartbeat, sticks, and reboot.


fn gcs_heartbeat() -> MavMessage {
    MavMessage::HEARTBEAT(HEARTBEAT_DATA {
        custom_mode: 0,
        mavtype: MavType::MAV_TYPE_GCS,
        autopilot: MavAutopilot::MAV_AUTOPILOT_INVALID,
        base_mode: MavModeFlag::empty(),
        system_status: mavlink::dialects::ardupilotmega::MavState::MAV_STATE_ACTIVE,
        mavlink_version: 3,
    })
}

/// A stick as the angle it asks for; a rover's asks for a turn or a speed, so it is in percent.
fn stick_deg(st: &LinkState, word: &str, pwm: i32) -> f64 {
    if st.sample.frame == "rover" {
        return rover_stick(&st.sample, word, pwm);
    }
    (pwm as f64 - 1500.0) / 500.0 * st.angle_max
}

/// A rover's stick in percent as the board reads it (RC_Channel::pwm_to_angle_dz_trim): from the channel's trim, past its
/// dead zone, to its ends.
fn rover_stick(s: &Sample, word: &str, pwm: i32) -> f64 {
    let word = word.to_ascii_uppercase();
    let channel = s.params.get(&format!("RCMAP_{word}")).map_or(match word.as_str() { "ROLL" => 1, "PITCH" => 2, "THROTTLE" => 3, _ => 4 }, |v| v.round() as i64);
    let of = |name: &str, default: f64| s.params.get(&format!("RC{channel}_{name}")).copied().unwrap_or(default);
    let (min, max, trim, dz) = (of("MIN", 1000.0), of("MAX", 2000.0), of("TRIM", 1500.0), of("DZ", 0.0));
    let pwm = (pwm as f64).max(min).min(max);
    let (high, low) = (trim + dz, trim - dz);
    let part = if pwm > high && max > high {
        (pwm - high) / (max - high)
    } else if pwm < low && low > min {
        (pwm - low) / (low - min)
    } else {
        0.0
    };
    100.0 * if of("REVERSED", 0.0) == 1.0 { -part } else { part }
}

fn axis_pwm(st: &LinkState, pitch: bool) -> i32 {
    let pulsing = st.pulse_until.map(|t| Instant::now() < t).unwrap_or(false);
    if !pitch && pulsing {
        return st.pulse_roll;
    }
    if st.virtual_stick {
        return if pitch { st.rc.pitch } else { st.rc.roll };
    }
    if pitch {
        st.rc_in_pitch
    } else {
        st.rc_in_roll
    }
}

fn yaw_pwm(st: &LinkState) -> i32 {
    if st.virtual_stick {
        st.rc.yaw
    } else {
        st.rc_in_yaw
    }
}

fn thr_pwm(st: &LinkState) -> i32 {
    let raw = if st.virtual_stick {
        st.rc.thr
    } else {
        st.rc_in_thr
    };
    if (801..2200).contains(&raw) {
        raw
    } else {
        throttle_rest(&st.sample)
    }
}

fn thr_pct(st: &LinkState) -> f64 {
    let pwm = thr_pwm(st);
    if st.sample.frame == "rover" {
        return rover_stick(&st.sample, "throttle", pwm);
    }
    (pwm as f64 - 1500.0) / 5.0
}

fn param_ms(st: &LinkState, names: &[&str], fallback: f64) -> f64 {
    for name in names {
        if let Some(&v) = st.sample.params.get(*name) {
            // Older PILOT_SPEED_* were cm/s (~250). New PILOT_SPD_* are m/s (~2.5).
            return if v.abs() > 20.0 { v / 100.0 } else { v };
        }
    }
    fallback
}

/// AltHold / Loiter: throttle 0…1000 → climb m/s (up +). Matches Copter::get_pilot_desired_climb_rate_ms.
fn pilot_climb_ms(st: &LinkState) -> f64 {
    if !st.sample.armed {
        return 0.0;
    }
    let thr = (thr_pwm(st) as f64 - 1000.0).clamp(0.0, 1000.0);
    let mid = 500.0;
    let dz = st
        .sample
        .params
        .get("THR_DZ")
        .copied()
        .unwrap_or(100.0)
        .clamp(0.0, 400.0);
    let spd_up = param_ms(st, &["PILOT_SPD_UP", "PILOT_SPEED_UP"], 2.5).abs();
    let spd_dn = {
        let v = param_ms(st, &["PILOT_SPD_DN", "PILOT_SPEED_DN"], 0.0).abs();
        if v < 1e-6 {
            spd_up
        } else {
            v
        }
    };
    let top = mid + dz;
    let bot = (mid - dz).max(1.0);
    if thr < bot {
        spd_dn * (thr - bot) / bot
    } else if thr > top {
        spd_up * (thr - top) / (1000.0 - top).max(1.0)
    } else {
        0.0
    }
}

/// Target − actual altitude from NAV_CONTROLLER_OUTPUT.alt_error, above zero below the target.
/// ArduPilot sends it with that sign, except Copter 4.7.0 to 4.7.3: they send the error along D, which is the
/// opposite (fixed for 4.7.4 in ArduPilot PR 34952). A copter gives nothing until its version is known.
fn alt_below_target(st: &LinkState) -> Option<f64> {
    let err = st.alt_error?;
    if st.sample.frame != "copter" {
        return Some(err);
    }
    let [major, minor, patch, _] = st.flight_sw?.to_be_bytes();
    Some(if (major, minor) == (4, 7) && patch < 4 { -err } else { err })
}

fn apply_d_targets(st: &mut LinkState) {
    if st.sample.frame == "rover" {
        // Nothing holds a height on the ground.
        st.sample.alt_tar = None;
        st.sample.climb_des = None;
        return;
    }
    st.sample.alt_tar = match (st.sample.alt, alt_below_target(st)) {
        (Some(alt), Some(err)) => Some(alt + err),
        _ => None,
    };
    st.sample.climb_des = Some(pilot_climb_ms(st));
}

fn override_channels(st: &LinkState, roll: i32, pitch: i32, thr: i32, yaw: i32) -> [u16; 8] {
    let mut ch = [0u16; 8];
    let put = |ch: &mut [u16; 8], axis: &str, pwm: i32| {
        if let Some(&n) = st.rcmap.get(axis) {
            if (1..=8).contains(&n) {
                ch[(n - 1) as usize] = pwm as u16;
            }
        }
    };
    put(&mut ch, "roll", roll);
    put(&mut ch, "pitch", pitch);
    put(&mut ch, "thr", thr);
    put(&mut ch, "yaw", yaw);
    ch
}

/// Seconds a disarmed vehicle keeps a virtual-stick override with no new stick command.
const STICK_IDLE_S: u64 = 10;

/// Release the virtual sticks once they sit unused on a disarmed vehicle, so the receiver is not hidden for good.
/// In flight they hold: letting go there would hand the vehicle to whatever the receiver says.
fn expire_virtual_sticks(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState) {
    if st.virtual_stick && !st.sample.armed && st.stick_at.map_or(true, |t| t.elapsed() > Duration::from_secs(STICK_IDLE_S)) {
        release_sticks(conn, st);
    }
    st.sample.rc_override = st.virtual_stick;
}

/// Stop overriding: every channel back to the receiver (0 = release in RC_CHANNELS_OVERRIDE).
fn release_sticks(conn: &dyn MavConnection<MavMessage>, st: &mut LinkState) {
    st.virtual_stick = false;
    st.pulse_until = None;
    st.stick_at = None;
    st.rc.thr = 1500;
    st.rc.roll = 1500;
    st.rc.pitch = 1500;
    st.rc.yaw = 1500;
    st.sample.rc_override = false;
    send_msg(
        conn,
        &MavMessage::RC_CHANNELS_OVERRIDE(RC_CHANNELS_OVERRIDE_DATA {
            target_system: st.target_system,
            target_component: st.target_component,
            ..Default::default()
        }),
    );
}

/// The throttle that lets go of the vehicle. A rover's stick rests at its channel's trim, wherever that is: 1500 is almost half
/// ahead for one that rests low. The other vehicles hold their height at 1500.
pub(crate) fn throttle_rest(s: &Sample) -> i32 {
    if s.frame != "rover" {
        return 1500;
    }
    let channel = s.params.get("RCMAP_THROTTLE").map_or(3, |v| v.round() as i64);
    let trim = s.params.get(&format!("RC{channel}_TRIM")).map_or(1500, |v| v.round() as i32);
    if (800..=2200).contains(&trim) { trim } else { 1500 }
}

/// Overrides go out only while the virtual sticks are on (or a roll pulse runs). Nothing is sent otherwise,
/// so a physical receiver always shows through.
fn send_rc(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    let pulsing = st.pulse_until.map(|t| Instant::now() < t).unwrap_or(false);
    if !st.virtual_stick && !pulsing {
        return;
    }
    let (mut roll, mut pitch, mut yaw, mut thr) = (0, 0, 0, 0);
    if st.virtual_stick {
        roll = st.rc.roll;
        pitch = st.rc.pitch;
        yaw = st.rc.yaw;
        thr = if st.rc.thr >= 800 && st.rc.thr <= 2200 { st.rc.thr } else { throttle_rest(&st.sample) };
    }
    if pulsing {
        roll = st.pulse_roll;
    }
    let ch = override_channels(st, roll, pitch, thr, yaw);
    send_msg(
        conn,
        &MavMessage::RC_CHANNELS_OVERRIDE(RC_CHANNELS_OVERRIDE_DATA {
            chan1_raw: ch[0],
            chan2_raw: ch[1],
            chan3_raw: ch[2],
            chan4_raw: ch[3],
            chan5_raw: ch[4],
            chan6_raw: ch[5],
            chan7_raw: ch[6],
            chan8_raw: ch[7],
            target_system: st.target_system,
            target_component: st.target_component,
            // chan9..18 = 0: not overridden, as when the fields were not sent.
            ..Default::default()
        }),
    );
}

fn reboot_fc(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    // One COMMAND_LONG. Sending to 1 and 0 as well used to triple-boot
    // Mission Planner SITL (often with -w), which wiped FRAME_CLASS.
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN,
        1.0,
        0.0,
    );
    reboot_started();
}

// A reboot we asked for. The link drops or goes quiet, then the board comes
// back on the same address. While this runs, a dropped serial port is retried
// instead of given up, and the sample says `rebooting`.
// 0 = idle, 1 = sent, 2 = link gone or quiet.
static REBOOT_PHASE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static REBOOT_DEADLINE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REBOOT_GAP_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// When the board came back after the last reboot we asked for (wall ms), 0 before any.
static REBOOT_BACK_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const REBOOT_WAIT_MS: u64 = 60_000;

fn wall_ms() -> u64 {
    (wall_time() * 1000.0) as u64
}

fn reboot_started() {
    use std::sync::atomic::Ordering;
    REBOOT_DEADLINE_MS.store(wall_ms() + REBOOT_WAIT_MS, Ordering::Relaxed);
    REBOOT_PHASE.store(1, Ordering::Relaxed);
}

fn rebooting() -> bool {
    use std::sync::atomic::Ordering;
    if REBOOT_PHASE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    if wall_ms() > REBOOT_DEADLINE_MS.load(Ordering::Relaxed) {
        REBOOT_PHASE.store(0, Ordering::Relaxed);
        return false;
    }
    true
}

/// A reboot this app sent is still waiting for the board to come back.
pub(crate) fn reboot_pending() -> bool {
    rebooting()
}

/// The link dropped or the heartbeat stopped after the reboot command.
fn reboot_gap() {
    use std::sync::atomic::Ordering;
    if REBOOT_PHASE.compare_exchange(1, 2, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        REBOOT_GAP_MS.store(wall_ms(), Ordering::Relaxed);
    }
}

/// A heartbeat newer than the gap means the board is back.
fn reboot_heartbeat(heartbeat_at: f64) {
    use std::sync::atomic::Ordering;
    if REBOOT_PHASE.load(Ordering::Relaxed) == 2 && (heartbeat_at * 1000.0) as u64 > REBOOT_GAP_MS.load(Ordering::Relaxed) + 300 {
        REBOOT_PHASE.store(0, Ordering::Relaxed);
        REBOOT_BACK_MS.store(wall_ms(), Ordering::Relaxed);
    }
}

/// The board's clock started again, so the reboot is over, even when no silence was seen: a simulator is back in
/// less than a second.
fn reboot_clock() {
    use std::sync::atomic::Ordering;
    if REBOOT_PHASE.swap(0, Ordering::Relaxed) != 0 {
        REBOOT_BACK_MS.store(wall_ms(), Ordering::Relaxed);
    }
}

/// Wall seconds when the board came back after the last reboot this app sent, or 0. A fast
/// board (an H7 over a UDP radio) can be silent for less than the 3 s that marks a link as
/// stale, so a caller waiting for the reboot reads this instead of watching for a drop.
pub(crate) fn reboot_back_at() -> f64 {
    REBOOT_BACK_MS.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0
}

fn reboot_to_bootloader(conn: &dyn MavConnection<MavMessage>, st: &LinkState) {
    // MAVLink REBOOT_SHUTDOWN_ACTION_REBOOT_TO_BOOTLOADER. This is the same
    // preflight command used by ground stations; never force it while armed.
    command_long(
        conn,
        st.target_system,
        st.target_component,
        MavCmd::MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN,
        3.0,
        0.0,
    );
}
