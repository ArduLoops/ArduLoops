// What the firmware itself reported in the log: a failsafe that acted, a check that fired, an arming it refused, and the
// bugs of the release that wrote it.

/// One thing the firmware reports with an ERR record, or with the reason of a mode change (ArduPlane writes no ERR for
/// its failsafes). The numbers are LogErrorSubsystem and ModeReason of ArduPilot; both only grow.
struct FirmwareReport {
    err: u64,
    mode_reason: Option<u64>,
    say: &'static str,
    severity: &'static str,
    category: &'static str,
    /// Read outside the flight too: the fault is not the flight's.
    anytime: bool,
    recommendation: &'static str,
}

const ERR_THRUST_LOSS: u64 = 25;

/// MANUAL, ACRO, STEERING and HOLD: the EKF check of a rover does nothing in a mode that needs no position. A rover is
/// often armed in one of them before its GPS has a fix.
fn rover_drives_without_position(mode: Option<u64>) -> bool {
    matches!(mode, Some(0 | 1 | 3 | 4))
}

const FIRMWARE_REPORTS: [FirmwareReport; 10] = [
    FirmwareReport {
        err: 19, mode_reason: None, say: "audit.cpu_failsafe", severity: "critical", category: "hardware", anytime: false,
        recommendation: "ArduCopter's main loop did not run for 2 s, and the motors went to their minimum. Look at PM (Load, MaxT, NLon) before that time, at Lua scripts and at the drivers that were in use, and update the firmware.",
    },
    FirmwareReport {
        err: ERR_THRUST_LOSS, mode_reason: None, say: "audit.thrust_loss", severity: "warning", category: "motors", anytime: false,
        recommendation: "One motor named each time points at that motor, its ESC and its propeller. Motors that change, with a low battery voltage, point at the thrust of the whole vehicle: its weight and the voltage under load.",
    },
    FirmwareReport {
        err: 6, mode_reason: Some(4), say: "audit.fs_battery", severity: "warning", category: "power", anytime: false,
        recommendation: "A stage starts at BATT_LOW_VOLT or BATT_LOW_MAH, the second at BATT_CRT_VOLT or BATT_CRT_MAH, and does BATT_FS_LOW_ACT or BATT_FS_CRT_ACT. BATT_FS_VOLTSRC 0 reads the voltage under load, 1 the voltage without the sag.",
    },
    FirmwareReport {
        err: 5, mode_reason: Some(3), say: "audit.fs_radio", severity: "warning", category: "safety", anytime: false,
        recommendation: "The receiver reported a failsafe, or the throttle channel fell below FS_THR_VALUE (THR_FS_VALUE on ArduPlane). Look at RSSI and the link quality (RCIN, RSSI, CRSF) before that time, at the antennas, and at the range.",
    },
    FirmwareReport {
        err: 8, mode_reason: Some(5), say: "audit.fs_gcs", severity: "warning", category: "safety", anytime: false,
        recommendation: "The heartbeat of the ground station did not arrive for FS_GCS_TIMEOUT. Look at the telemetry link (RAD) and at the ground station.",
    },
    FirmwareReport {
        err: 9, mode_reason: Some(10), say: "audit.fs_fence", severity: "warning", category: "safety", anytime: false,
        recommendation: "ERR.ECode is a mask of the fences: 1 maximum altitude, 2 circle, 4 polygon, 8 minimum altitude. FENCE_ACTION is what the vehicle does then.",
    },
    FirmwareReport {
        err: 23, mode_reason: Some(11), say: "audit.fs_terrain", severity: "warning", category: "safety", anytime: false,
        recommendation: "The mission or the return follows the terrain, and the height above it was unknown. Look at TERR (Status, Pending) and at the rangefinder (RFND).",
    },
    FirmwareReport {
        err: 31, mode_reason: Some(50), say: "audit.fs_deadreckon", severity: "warning", category: "gps", anytime: false,
        recommendation: "The EKF had lost its position source and flew on the wind estimate. Look at the GPS and at the EKF test ratios before that time.",
    },
    FirmwareReport {
        err: 29, mode_reason: None, say: "audit.vibe_failsafe", severity: "warning", category: "vibration", anytime: false,
        recommendation: "The vertical velocity of the EKF did not fit its measurements, which is how an accelerometer upset by vibration looks. Until it ends the height control uses softer gains.",
    },
    FirmwareReport {
        err: 30, mode_reason: None, say: "audit.internal_error", severity: "warning", category: "hardware", anytime: true,
        recommendation: "The MSG record \"Internal Errors 0x..\" holds the mask of what failed, by the bits of AP_InternalError::error_t, and PM.InE and PM.ErrL the mask and the line. It refuses the next arming until a restart.",
    },
];

/// The records of one report. The same failsafe can be in an ERR record and in the mode change that follows.
#[derive(Clone, Copy, Default)]
struct ReportSeen {
    errs: usize,
    mode_changes: usize,
    first_us: u64,
}

#[derive(Default)]
struct Reports {
    seen: [ReportSeen; FIRMWARE_REPORTS.len()],
    /// The motors that "Potential Thrust Loss (n)" named, and how many times.
    lost_motors: BTreeMap<u32, usize>,
    /// The last texts that said why the vehicle does not arm.
    refusals: Vec<(u64, String)>,
    arm_refused: bool,
    /// The firmware found the memory dump of an earlier failure.
    crash_dump: bool,
    /// The RC receiver speaks CRSF (Crossfire, ELRS).
    crsf: bool,
}

/// ArduPilot repeats what blocks the arming every 30 s (PREARM_DISPLAY_PERIOD).
const REFUSAL_PERIOD_US: u64 = 31_000_000;

impl Reports {
    fn take(&mut self, us: u64, flying: bool, of: impl Fn(&FirmwareReport) -> bool, count: impl Fn(&mut ReportSeen)) {
        for (report, seen) in FIRMWARE_REPORTS.iter().zip(&mut self.seen) {
            if of(report) && (flying || report.anytime) {
                if seen.errs + seen.mode_changes == 0 {
                    seen.first_us = us;
                }
                count(seen);
            }
        }
    }

    /// An ERR record. Code 0 is the end of a failure.
    fn take_err(&mut self, us: u64, flying: bool, subsystem: u64, code: u64) {
        if code != 0 {
            self.take(us, flying, |report| report.err == subsystem, |seen| seen.errs += 1);
        }
    }

    fn take_mode_reason(&mut self, us: u64, flying: bool, reason: u64) {
        self.take(us, flying, |report| report.mode_reason == Some(reason), |seen| seen.mode_changes += 1);
    }

    fn take_text(&mut self, us: u64, flying: bool, msg: &str) {
        // ArduCopter's words, and those of a quadplane.
        let lost = msg.strip_prefix("Potential Thrust Loss (").or_else(|| msg.strip_prefix("Potential VTOL Thrust Loss ("));
        if let (true, Some(motor)) = (flying, lost.and_then(|rest| rest.trim_end_matches(')').parse().ok())) {
            *self.lost_motors.entry(motor).or_default() += 1;
        }
        // Rover writes no ERR for these two, and one reason of a mode change for both.
        let lost_link = match msg {
            "Radio Failsafe" => Some("audit.fs_radio"),
            "GCS Failsafe" => Some("audit.fs_gcs"),
            _ => None,
        };
        if let Some(say) = lost_link {
            self.take(us, flying, |report| report.say == say, |seen| seen.mode_changes += 1);
        }
        self.crash_dump |= msg.contains("CrashDump data detected");
        if let Some(protocol) = msg.strip_prefix("RC Protocol: ").or_else(|| msg.strip_prefix("RCInput: decoding ")) {
            self.crsf |= protocol.starts_with("CRSF") || protocol.starts_with("ELRS");
        }
        let attempt = msg.strip_prefix("Arm: ");
        if let Some(reason) = attempt.or_else(|| msg.strip_prefix("PreArm: ")) {
            self.arm_refused |= attempt.is_some();
            self.refusals.retain(|(_, seen)| seen != reason);
            self.refusals.push((us, reason.to_string()));
        }
    }

    fn issues(&self, where_flying: &Value) -> Vec<AuditIssue> {
        FIRMWARE_REPORTS.iter().zip(&self.seen).filter_map(|(report, seen)| {
            let n = if seen.errs > 0 { seen.errs } else { seen.mode_changes };
            let mut vars = json!({ "n": n, "at": at(seen.first_us), "where": where_flying });
            let mut id = report.say;
            if report.err == ERR_THRUST_LOSS && !self.lost_motors.is_empty() {
                id = "audit.thrust_loss_motor";
                vars["motors"] = json!(self.lost_motors.iter().map(|(motor, times)| format!("M{motor} ×{times}")).collect::<Vec<_>>());
            }
            (n > 0).then(|| AuditIssue {
                severity: report.severity.into(),
                category: report.category.into(),
                say: say(id, vars),
                recommendation: report.recommendation.into(),
            })
        }).collect()
    }

    /// What blocked the arming at the end of a log that has none.
    fn last_refusals(&self) -> Vec<String> {
        let last = self.refusals.last().map_or(0, |(us, _)| *us);
        self.refusals.iter().filter(|(us, _)| last.saturating_sub(*us) <= REFUSAL_PERIOD_US).map(|(_, text)| text.clone()).collect()
    }
}

type Release = (u32, u32, u32);

/// A bug of released firmware that can bring the vehicle down, and that this vehicle is set up to meet. The releases
/// were read in the source of the release tags; a bug that is only a nuisance is not here.
struct KnownBug {
    say: &'static str,
    /// Vehicle, the first release with the bug, the release that fixed it.
    releases: &'static [(&'static str, Release, Release)],
    applies: fn(&BTreeMap<String, f64>, &Reports) -> bool,
    recommendation: &'static str,
}

const KNOWN_BUGS: [KnownBug; 3] = [
    // AP_RCProtocol_CRSF::check_frame takes the checksum over a length below zero (fixed by 253e51a5c6).
    KnownBug {
        say: "bug.crsf",
        releases: &[("ArduCopter", (4, 5, 0), (4, 5, 1)), ("ArduPlane", (4, 5, 0), (4, 5, 1)), ("ArduRover", (4, 5, 0), (4, 5, 1))],
        applies: |_, reports| reports.crsf,
        recommendation: "The release notes of 4.5.1 name it a critical bug that can crash the vehicle. Do not fly this release with a CRSF receiver.",
    },
    // AP_RCProtocol_CRSF::decode_variable_bit_channels writes past its buffer (fixed by 159b50c41a).
    KnownBug {
        say: "bug.crsf",
        releases: &[("ArduCopter", (4, 2, 0), (4, 2, 2)), ("ArduPlane", (4, 2, 0), (4, 2, 2)), ("ArduRover", (4, 2, 0), (4, 2, 2))],
        applies: |_, reports| reports.crsf,
        recommendation: "The release notes of 4.2.2: \"CRSF protection against watchdog on bad frames\". Do not fly this release with a CRSF receiver.",
    },
    // RCOutput timed DShot in 32 bits of microseconds (fixed by eb49e2ef17); the notes of 4.4.0 name a more complete fix
    // for H7 boards.
    KnownBug {
        say: "bug.bdshot",
        releases: &[("ArduCopter", (4, 1, 0), (4, 3, 6)), ("ArduPlane", (4, 1, 0), (4, 3, 5))],
        applies: |parms, _| parms.get("SERVO_BLH_BDMASK").is_some_and(|mask| *mask > 0.0),
        recommendation: "Until the update, restart the flight controller before each flight, or set SERVO_BLH_BDMASK to 0. The fix for H7 boards is complete from 4.4.0 on.",
    },
];

/// The bugs of this release that the vehicle's setup can meet. A development build can hold the bug, the fix or neither.
fn known_bug_issues(firmware: &str, parms: &BTreeMap<String, f64>, reports: &Reports) -> Vec<AuditIssue> {
    let Some(version) = crate::research::parse_release(firmware).filter(|_| !firmware.contains("-dev")) else { return Vec::new() };
    KNOWN_BUGS.iter().filter_map(|bug| {
        let (_, _, fixed) = bug.releases.iter().find(|(vehicle, from, fixed)| firmware.starts_with(vehicle) && (*from..*fixed).contains(&version))?;
        let text = |v: Release| format!("{}.{}.{}", v.0, v.1, v.2);
        (bug.applies)(parms, reports).then(|| AuditIssue {
            severity: "warning".into(),
            category: "safety".into(),
            say: say(bug.say, json!({ "version": text(version), "fixed": text(*fixed) })),
            recommendation: bug.recommendation.into(),
        })
    }).collect()
}
