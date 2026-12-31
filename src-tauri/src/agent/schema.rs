// Tool descriptions.
// Say what the tool is for, what distinctive information it returns, and how to call it.
// Distinctive information is the result keys the model needs before the call, so it can choose this tool.
// A parameter description says what to write: the pattern, the unit, and where the value comes from.
// A field-by-field reading stays in the `note` on the result: what a number means, and what it is not. Do not point at that note from here.
// Do not repeat a rule the root skill already states. Which tool owns another kind of name, and how to treat a document or a web page, stay there.
// One fact per line.

macro_rules! doc {
    ($($line:literal),+ $(,)?) => {
        concat!($($line, "\n"),+)
    };
}

fn tool_schema() -> Value {
    let mut tools = tool_schema_static();
    mission_kinds_into(&mut tools);
    sitl_tools_into(&mut tools);
    if let Some(list) = tools.as_array_mut() {
        list.push(skill_load_schema());
    }
    tools
}

/// `skill_load`: the names come from the embedded skills; the catalog itself is in the root skill.
fn skill_load_schema() -> Value {
    let names: Vec<&str> = SKILLS.iter().map(|s| s.name).collect();
    json!({
        "name": "skill_load",
        "description": doc!(
            "Load skills by name from the Skills list: their tools are declared from the next step.",
            "The result gives each skill's text and its tool names. A skill already loaded returns `already` true.",
        ),
        "parameters": {
            "type": "object",
            "properties": {
                "names": { "type": "array", "items": { "type": "string", "enum": names }, "description": "Skill names, as the Skills list names them." }
            },
            "required": ["names"]
        }
    })
}

/// The commands most missions use. `mission_edit`'s `kind` gives their fields in full; the
/// rest are listed by name, and the check names their fields when one is wrong.
const MISSION_COMMON_KINDS: &[&str] = &[
    "waypoint", "spline", "loiter", "loiter_turns", "loiter_time", "rtl", "land", "takeoff",
    "delay", "distance", "yaw", "jump", "speed", "servo", "relay", "roi", "land_start", "cam_dist",
    "digicam_control", "gimbal_pitchyaw", "set_reverse",
];

/// `mission_edit`'s `kind`: every command of `crate::mission_catalog`.
fn mission_kinds_into(tools: &mut Value) {
    use crate::mission_catalog::{fields_text, COMMANDS};
    let Some(kind) = tools
        .as_array_mut()
        .and_then(|list| list.iter_mut().find(|t| t["name"] == "mission_edit"))
        .and_then(|t| t.pointer_mut("/parameters/properties/items/items/properties/kind"))
    else {
        return;
    };
    let only = |c: &crate::mission_catalog::Command| match c.only.as_deref() {
        Some("copter") => " Copter only.",
        Some("plane") => " Plane only.",
        Some("rover") => " Rover only.",
        _ if !c.runs_on("rover") => " Not Rover.",
        _ => "",
    };
    let mut text = String::from(doc!(
        "The item's command, as `mission_read` names it. Unset fields are 0. `place` means lat, lon, alt and `frame`.",
        "Common kinds, with the fields ArduPilot keeps:",
    ));
    for c in COMMANDS.iter().filter(|c| MISSION_COMMON_KINDS.contains(&c.kind.as_str())) {
        text.push_str(&format!("- `{}` ({}): {}.{}\n", c.kind, c.mav, fields_text(c), only(c)));
    }
    text.push_str("Other kinds, by MAV_CMD; a wrong field is refused with the fields the kind keeps:\n");
    let rest: Vec<String> = COMMANDS
        .iter()
        .filter(|c| !MISSION_COMMON_KINDS.contains(&c.kind.as_str()))
        .map(|c| format!("`{}` {}{}", c.kind, c.mav, if c.loc { " (place)" } else { "" }))
        .collect();
    text.push_str(&rest.join(", "));
    text.push('\n');
    kind["enum"] = json!(COMMANDS.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>());
    kind["description"] = json!(text);
}

fn tool_schema_static() -> Value {
    json!([
        {
            "name": "vehicle_state",
            "description": doc!(
                "Whether the link is up, and the live flight picture: frame, mode, armed, attitude, and altitude.",
                "It also says whether the parameter set on the link is complete.",
                "It returns `controller_key` and `vehicle_comment`, the local note stored for this vehicle.",
                "It returns `sitl`, true when this link is a simulator.",
                "It returns `sensors`: each sensor the board found at boot or a TYPE parameter sets, with its bus and live health.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "setup_status",
            "description": doc!(
                "The setup state of the linked vehicle as the Setup tab shows it: each step with its state and reason, and whether it can arm.",
                "The states come from the same rules as the Setup list, including PreArm lines matched to steps.",
                "Without `section` it returns one line per step and the sensor list. With a step id it returns that step with the parameters it reads and their values.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    // Step ids are defined in ArduLoops `src/components/HardwareSetup.tsx` (COPTER, PLANE, ROVER). Keep both lists the same.
                    "section": {
                        "type": "string",
                        "enum": ["overview", "hardware", "frame", "motors", "airframe", "servos", "level", "compass", "airspeed", "battery", "radio", "modes", "osd", "failsafe"],
                        "description": doc!(
                            "`overview`, `hardware` (the sensor list), or one step. Every vehicle: `level` (accelerometer), `compass`, `battery`, `radio`, `modes`, `osd`, `failsafe`.",
                            "Copter and rover: `frame` (on a rover the vehicle and its drive), `motors` (motors and outputs). Plane only: `airframe` (airframe type), `airspeed`, `servos` (outputs).",
                            "A step this vehicle does not have returns the ids it does have.",
                        ),
                    }
                }
            }
        },
        {
            "name": "get_param",
            "description": doc!(
                "The current value of parameter names whose spelling is already known, with the default this firmware holds on this board when the vehicle reports it.",
                "Pass `names`, at most 40, or one `name`.",
                "A shorter name or a guess is a different spelling.",
                "With no vehicle on the link, it reads the saved set of the board open on screen, if one is open.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "names": { "type": "array", "items": { "type": "string" }, "description": "Exact parameter names, at most 40." },
                    "name": { "type": "string", "description": "One exact name, if `names` is omitted." }
                }
            }
        },
        {
            "name": "list_params",
            "description": doc!(
                "Find parameter names on the vehicle now, when the spelling is not known yet, and which of them are not at their default.",
                "Pass `glob` or `prefix`.",
                "A vehicle that reports its defaults (ArduPilot 4.3 and later) gives `off_default`: the default of each listed name whose value differs from it, as this firmware holds it on this board.",
                "Uses the live link. With no vehicle on the link it reads the saved set of the board open on screen, or nothing when no board is open; the boards linked before are in `board_list`.",
                "At most 2000 rows.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "prefix": { "type": "string", "description": doc!(
                        "The start of a parameter name, such as `ATC_RAT_`.",
                        "Case is ignored.",
                        "An empty prefix lists every name, up to 2000.",
                        "It is not used when `glob` is set.",
                    ) },
                    "glob": { "type": "string", "description": doc!(
                        "A parameter-name pattern.",
                        "`*` matches any text, so `ATC_*` starts with ATC_ and `*RAT*` contains RAT.",
                        "Case is ignored.",
                        "When this is set, `prefix` is not used.",
                    ) },
                    "off_default": { "type": "boolean", "description": "True lists only the names whose value differs from the default the vehicle reports: the settings made on this board. With a `glob` such as `ATC_*`, the changed settings of one group." }
                }
            }
        },
        {
            "name": "recent_status",
            "description": doc!(
                "Latest `STATUSTEXT` lines from the vehicle, newest first.",
                "`limit` defaults to 10 and is at most 64.",
            ),
            "parameters": {
                "type": "object",
                "properties": { "limit": { "type": "number", "description": doc!(
                    "How many lines.",
                    "Default 10, at most 64.",
                ) } }
            }
        },
        {
            "name": "list_logs",
            "description": doc!(
                "Downloaded DataFlash .bin files on this computer, newest first, with how long each flight was armed, how many parameters changed before it, and which log holds the flight before it of the same vehicle.",
                "An `id` from here is the `file` for the local log tools.",
            ),
            "parameters": { "type": "object", "properties": {
                "limit": { "type": "number", "description": "How many rows. Default 20, at most 200." },
                "query": { "type": "string", "description": "Only rows whose id, board, or original name contains this text." }
            } }
        },
        {
            "name": "log_inspect",
            "description": doc!(
                "The overview of a local DataFlash log: what was recorded, how long it spans, which modes were armed, and the logging quality.",
                "Pass `file` for one id, or `files` for up to 4 ids, in one call.",
                "`logging` is the write-buffer picture for the whole file.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "One id from `list_logs`." },
                    "files": { "type": "array", "items": { "type": "string" }, "description": "Up to 4 ids in this one call." }
                }
            }
        },
        {
            "name": "log_params",
            "description": doc!(
                "Parameter values as they were recorded in that flight, including a value that changed during the log, and the default the firmware wrote beside each.",
                "Pass `names`, at most 40: exact spellings, or patterns with `*` such as `ATC_*`, which need no knowledge of the spelling in that release.",
                "`off_default` true keeps only the parameters that are not at their default: with `names`, among those; without `names`, in the whole log.",
                "A result for names also lists the other parameters of the same groups that are not at their default.",
                "`compare` with the id of another log returns what differs between the two flights: `from` in that log, `to` in `file`. `names` narrows it.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "names": { "type": "array", "items": { "type": "string" }, "description": "Parameter names or `*` patterns, at most 40. Optional with `off_default` and with `compare`." },
                    "off_default": { "type": "boolean", "description": "True lists only the parameters whose value in the log is not the default. Defaults to false." },
                    "compare": { "type": "string", "description": "An id of another log, such as the flight before: lists only the parameters whose values differ. `off_default` is not used with it." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_schema",
            "description": doc!(
                "The columns of DataFlash messages in one local log, including the unit that log recorded.",
                "Pass `messages`, every name, in one call, at most 12.",
                "One message name is accepted when `messages` is omitted.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "message": { "type": "string", "description": "One DataFlash message name, such as `RATE`, if `messages` is omitted." },
                    "messages": { "type": "array", "items": { "type": "string" }, "description": doc!(
                        "Every message name in this one call.",
                        "At most 12.",
                    ) }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_query",
            "description": doc!(
                "The raw rows of a message, when a summary is not enough.",
                "Pass `queries`, a list of {`message`, `start_us`, `end_us`, `cursor`, `limit`}, in one call.",
                "`message` is required.",
                "At most 500 rows per message.",
                "No silent downsampling.",
                "When more rows remain, the next call continues from `next_cursor`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "message": { "type": "string", "description": "One DataFlash message name, such as `RATE`, if `queries` is omitted." },
                    "queries": {
                        "type": "array",
                        "description": doc!(
                            "Every message to read, in this one call.",
                            "At most 16.",
                        ),
                        "items": {
                            "type": "object",
                            "properties": {
                                "message": { "type": "string", "description": "A DataFlash message name from `log_schema`, such as `RATE`." },
                                "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                                "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." },
                                "cursor": { "type": "number", "description": "How many matching rows to skip. `0` is the first row. The next page uses `next_cursor`." },
                                "limit": { "type": "number", "description": "How many rows to return, at most 500. Defaults to 50." }
                            },
                            "required": ["message"]
                        }
                    },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds, if `queries` is omitted." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds, if `queries` is omitted." },
                    "cursor": { "type": "number", "description": "How many matching rows to skip, if `queries` is omitted. `0` is the first row." },
                    "limit": { "type": "number", "description": "How many rows to return, at most 500, if `queries` is omitted. Defaults to 50." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_compute",
            "description": doc!(
                "Numbers for series in one local log.",
                "`op` is `min`, `max`, `mean`, `rms`, `count`, `fft`, `track`, or `frf`.",
                "`min`, `max`, `mean`, `rms`, and `count` each return `value` for one column, and also `min`, `max`, `mean`, `rms`, and `count`.",
                "`fft` on one column returns `peak_hz`.",
                "`fft` on a gyro axis (`GyrX`, `GyrY`, `GyrZ`, or `x`, `y`, `z`) of `IMU`, `ISBH`, `ISBD`, or `GYR` also returns harmonics and a `spectrogram`.",
                "A `spectrogram` line can include `follows_throttle`.",
                "`track` measures how actual followed the command.",
                "`track` returns `error_rms`, `error_p95`, `corr`, `spread`, `lag_s`, `peak_error`, `past_command`, `release`, `active_error_rms`, `sample_hz`, `step`, `holds`, `hold_count`, `sides`, `error_peak_hz`, and `error_peak_share`.",
                "`step`, when one command held, returns `zeta`, `wn_hz`, and `fit_rms`.",
                "Rise time, percent overshoot, and settling time are not separate fields.",
                "`holds` lists each command that changed and then stayed, up to ten, in time order. `hold_count` is the full number.",
                "Each entry has `from`, `command`, `hold_s`, `overshoot`, and `reached`.",
                "`sides` returns `beyond` and `short`. Each has `count`, `share`, `mean`, and `p95`.",
                "On a message with Tar and Act, `track` also returns `p_rms`, `i_rms`, `d_rms`, `ff_rms`, and `p_share`, `i_share`, `d_share`, `ff_share`.",
                "`frf` returns a bin for each measured frequency with `gain_db`, `phase_deg`, and `coherence`, plus `bandwidth_hz` and `group_delay_s`, or `not_measured` when the interval holds no response.",
                "Pass `jobs`, a list of {`message`, `field`, `op`, `start_us`, `end_us`}, at most 16, all on `file`.",
                "`message`, `field`, and `op` are required.",
                "`start_us` and `end_us` bound that job.",
                "For `track` and `frf`, pass the actual column.",
                "The command is that name with Des before or after it, dem after it, or Tar when the actual column is Act.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "jobs": {
                        "type": "array",
                        "description": doc!(
                            "Every series in this one call.",
                            "At most 16.",
                            "Each item needs `message`, `field`, and `op`.",
                        ),
                        "items": {
                            "type": "object",
                            "properties": {
                                "message": { "type": "string", "description": "A DataFlash message name from `log_schema`, such as `RATE`." },
                                "field": { "type": "string", "description": "A column of that message. For `track` and `frf`, the actual column." },
                                "op": { "type": "string", "description": "`min`, `max`, `mean`, `rms`, `count`, `fft`, `track`, or `frf`." },
                                "instance": { "type": "number", "description": "For a message with one row per sensor (VIBE `IMU`, BARO `I`): that one. Omit it for all of them, pooled and in `by_instance`." },
                                "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                                "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." }
                            },
                            "required": ["message", "field", "op"]
                        }
                    },
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "message": { "type": "string", "description": "One DataFlash message name, if `jobs` is omitted." },
                    "field": { "type": "string", "description": "A column of that message, if `jobs` is omitted. For `track` and `frf`, the actual column." },
                    "op": { "type": "string", "description": "`min`, `max`, `mean`, `rms`, `count`, `fft`, `track`, or `frf`, if `jobs` is omitted." },
                    "instance": { "type": "number", "description": "One sensor's rows of that message, if `jobs` is omitted." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds, if `jobs` is omitted." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds, if `jobs` is omitted." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_magfit",
            "description": doc!(
                "Fits compass calibration parameters to one local log by least squares against the World Magnetic Model, as ArduPilot WebTools MAGFit does.",
                "Returns `orig_error_mgauss`, `fit_error_mgauss`, `reduction_pct`, `coverage_pct`, `orientation` (logged, best_fit, matches), and `params` (offsets, diagonals, off-diagonals, scale, motor compensation, and orientation). `fits` has the error of every `fit_type` with every `motor_comp` on the same samples.",
                "`compass` is the compass index: 1 (default), 2, or 3.",
                "`fit_type` is `offsets`, `scale`, or `iron` (default).",
                "`motor_comp` is `none` (default), `throttle`, or `current`.",
                "`check_orientation` verifies mounting rotation against the standard ArduPilot orientations. Defaults to true.",
                "`start_us` and `end_us` bound the analyzed flight interval.",
                "`lat` and `lon` are optional latitude and longitude (in degrees). Provide them if the log does not contain GPS or origin records (e.g. indoor flights or bench tests).",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "compass": { "type": "integer", "description": "Compass index (1, 2, or 3). Defaults to 1." },
                    "fit_type": { "type": "string", "enum": ["offsets", "scale", "iron"], "description": "Calibration model: `offsets`, `scale`, or `iron`. Defaults to `iron`." },
                    "motor_comp": { "type": "string", "enum": ["none", "throttle", "current"], "description": "Motor interference compensation: `none`, `throttle`, or `current`. Defaults to `none`." },
                    "check_orientation": { "type": "boolean", "description": "Whether to check mounting rotation against standard ArduPilot orientations. Defaults to true." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." },
                    "lat": { "type": "number", "description": "Flight location latitude in degrees. Optional; overrides or provides coordinates if GPS is missing from the log." },
                    "lon": { "type": "number", "description": "Flight location longitude in degrees. Optional; overrides or provides coordinates if GPS is missing from the log." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_filter_review",
            "description": doc!(
                "Analyzes gyro vibration noise and the harmonic notch and gyro low-pass from a DataFlash log (equivalent to ArduPilot WebTools FilterReview).",
                "Simulates the filters batch by batch, with the notch where it tracked at that moment, for the noise left after them and their phase delay at 30 Hz.",
                "Returns the motor line, each harmonic's level and whether a notch covers it, each motor's frequency, the measured post-filter capture when the log has one, and the settings that leave no more noise than now with the least delay.",
                "It reads the gyro batch (`ISBH`, `ISBD`) when the log has one, else the raw IMU stream (`GYR`), all axes together and only the time in flight; `source` in the result says which records and captures the spectrum rests on.",
                "A log with neither gives no result: `RATE` and `IMU` hold the gyro after the filters.",
                "`start_us` and `end_us` bound the analyzed flight interval.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_audit",
            "description": doc!(
                "Checks one local log against a fixed set of rules for vibration, clipping, board voltage, battery sag, EKF, GPS, motor saturation, crashes and loss of control, the failsafes and errors the autopilot reported, refused arming, known bugs of the firmware release, and failsafe parameters, as ArduPilot WebTools HardwareReport does with FlightMD and ardupilot-mcp rules.",
                "The rules read the time in flight, the outputs that drive motors (`SERVOn_FUNCTION`), and the GPS in use.",
                "Returns the measured extremes of each subsystem, each rule that fired as an issue with its number, a score counted from those issues, and the intervals around the worst moments.",
                "A value the log has no records for is null.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "board_from_log",
            "description": doc!(
                "Make a saved board from one local log, or bring the saved board that wrote it up to that log.",
                "The board is known by the hardware id the log carries (the boot line with the board name and id, or the board folder a downloaded log is in), like a board seen on a link: its logs, chats, note, and profile find it, and board sync takes it to the user's account.",
                "The log's parameters become the board's saved set, unless a set read from a link is already saved for it; a set from a link is newer than any log of it and is kept.",
                "A log loaded from elsewhere is also copied into that board's logs.",
                "`comment` is the board's whole note, its first line the name. A profile is saved through `profile_widget` with the returned `key`.",
                "It writes this computer's board catalog only. Nothing is sent to a vehicle.",
                "A log with no board hardware id cannot make a board.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "comment": { "type": "string", "description": "The board's note as the user gave it: a name on the first line, then any description. Omit it to keep the note as it is." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_motor_balance",
            "description": doc!(
                "Compares the average output of each motor in flight in one local log.",
                "Returns each motor's average `RCOU` output and its difference from the mean, with ESC RPM, current, and temperature when the log has them.",
                "It also returns the front-rear, left-right, and CW-CCW differences, grouped by the motor matrix of the log's FRAME_CLASS and FRAME_TYPE.",
                "`start_us` and `end_us` bound the analyzed flight interval.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "log_pid_review",
            "description": doc!(
                "Measures how one rate loop, or a rover's speed loop, followed its target in a DataFlash log, as ArduPilot WebTools PIDReview does.",
                "Estimates the closed-loop response from the whole interval and returns it as a step response, with rise time, overshoot, and settling time, and as a frequency response, with bandwidth and coherence.",
                "Returns phase margin, gain margin, and the sensitivity peak when the log supports them, the rate gains in the log, and gains calculated from the measured response with the overshoot they should give.",
                "Names a steady oscillation of the tracking error, with its frequency and interval.",
                "It reads the copter loops, the quadplane VTOL loops, or the fixed-wing loops, whichever the log holds more of in the interval, and names that in `controller`. A rover's log has two other loops, `steering` (turn rate) and `speed`. For them `feed_forward` is what ArduPilot's rover-quicktune applet would measure and set from the same drive.",
                "A value the log does not support is null.",
                "`axis` is `roll` (default), `pitch`, or `yaw`; in a rover's log `steering` (default) or `speed`.",
                "`start_us` and `end_us` bound the analyzed interval.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "axis": { "type": "string", "enum": ["roll", "pitch", "yaw", "steering", "speed"], "description": "Loop to review: `roll` (default), `pitch`, or `yaw`; in a rover's log `steering` (default) or `speed`." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." }
                },
                "required": ["file"]
            }
        },
        {
            "name": "work_plan",
            "description": doc!(
                "Show the user the plan of a long task, and keep it current while the work goes on.",
                "It is for work in several stages that the user follows or approves, such as moving a board to ArduPilot, the first setup of a vehicle, or a log review that ends in changes. A question, one change, or a few reads need no plan.",
                "Pass `steps`, the whole list in order; it replaces the previous one. A plan usually has 3 to 7 steps, and each is a result the user would recognise, not a tool call.",
                "The plan covers this turn: the work up to the reply, with the cards the user approves on the way. What the task still needs after the reply is said in the reply. Writing the reply is not a step.",
                "The plan follows what the work finds. A step that turned out to be needed, such as an open question a later step depends on, is added where it belongs, a step that is not needed becomes `dropped`, and `change` says why in a few words.",
                "A step is `done` when a result in this conversation shows it. A step that waits for the user's card stays `active`.",
                "The call goes in the same response as the first calls of the step it opens, so it takes no step of its own. An unchanged plan is not sent again.",
                "The plan ends with the reply. The next user message starts without one.",
                "The last update of a turn goes in the same response as the reply text, with `with_reply` true, alone or next to `suggest_next`. That response ends the turn.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "with_reply": { "type": "boolean", "description": "True when the text of this response is the reply to the user." },
                    "steps": {
                        "type": "array",
                        "description": "Every step of the plan, in order.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": { "type": "string", "description": "A few words, in the reply language." },
                                "status": { "type": "string", "enum": ["pending", "active", "done", "dropped"], "description": "At most one step is `active`." }
                            },
                            "required": ["text", "status"]
                        }
                    },
                    "change": { "type": "string", "description": "Why steps were added, dropped or reworded, in the reply language. Left out when only a status changed." }
                },
                "required": ["steps"]
            }
        },
        {
            "name": "suggest_next",
            "description": doc!(
                "Show buttons under the reply for what the user may do next.",
                "A button puts its full `prompt` into the message box. The user edits it or sends it; nothing is sent by the call.",
                "Pass `items`, at most 6 in all.",
                "`kind: ask` is a question the user may want to ask about what this reply found, such as why a point holds, an alternative, or a detail the reply left out.",
                "`kind: offer` is a next step you recommend, such as a further measurement. A parameter change is proposed by `set_param` itself: its card shows the values and the user approves or rejects them there, while an offer button only puts a request into the message box.",
                "A mix of both kinds usually serves the user best.",
                "The buttons replace such questions at the end of the reply text.",
                "What a short reply leaves out, such as the full explanation, the reasoning, the alternatives, and further checks, is offered here, so the reply text need not hold it.",
                "For example, after a detailed analysis, an offer can be an interactive HTML report made with `save_document`, when that tool is in this conversation.",
                "A later call in the same turn replaces the buttons.",
                "Sent in the same response as the reply text, with no other call, it ends the turn.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "description": "The buttons, at most 6 in all.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "kind": { "type": "string", "enum": ["ask", "offer"], "description": "`ask` for a question the user may ask, `offer` for a next step you recommend." },
                                "label": { "type": "string", "description": "A few words on the button, in the reply language." },
                                "prompt": { "type": "string", "description": "The full request the button puts into the message box, in the reply language." }
                            },
                            "required": ["kind", "label", "prompt"]
                        }
                    }
                },
                "required": ["items"]
            }
        },
        {
            "name": "show_chart",
            "description": doc!(
                "Draw a chart under the reply for the user.",
                "Pass `title` and `axes`.",
                "Each axis has a `label` and `lines`.",
                "Each line names a `message` and a `field` in `file`.",
                "`name` is the label on that line.",
                "When `name` is omitted the line is `message.field`.",
                "`x` is TimeUS, in seconds.",
                "`start_us` and `end_us` bound every line.",
                "At most 2 axes and 8 lines.",
                "`slug` names the chart in this turn.",
                "A later call with the same `slug` replaces that chart.",
                "That call does not add a chart.",
                "`remove: true` with that slug removes the chart.",
                "`file` and `axes` are not used when `remove` is true.",
                "A chart without a `slug` cannot be replaced or removed.",
                "At most 5 charts are shown in one turn.",
                "Every finite sample in the interval is drawn.",
                "The result names each line, how many points were drawn, and the minimum and maximum of that line.",
                "It does not include the samples.",
                "A field that is not in the log is named and is not drawn.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`." },
                    "title": { "type": "string", "description": "The heading shown on the chart." },
                    "slug": { "type": "string", "description": "A short name for this chart in the turn. The same slug replaces it." },
                    "remove": { "type": "boolean", "description": "Remove the chart with this `slug`. `file` and `axes` are not used." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." },
                    "axes": {
                        "type": "array",
                        "description": "At most 2. Each axis has a `label` and `lines`.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "label": { "type": "string", "description": "The axis caption." },
                                "lines": {
                                    "type": "array",
                                    "description": "At most 8 lines on this axis.",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "message": { "type": "string", "description": "A DataFlash message name in `file`." },
                                            "field": { "type": "string", "description": "A column of that message." },
                                            "instance": { "type": "number", "description": "For a message with one row per sensor (VIBE `IMU`, BARO `I`): that one. Omit it for a line per instance." },
                                            "name": { "type": "string", "description": "The legend label. Omit it to use `message.field`." }
                                        },
                                        "required": ["message", "field"]
                                    }
                                }
                            },
                            "required": ["lines"]
                        }
                    }
                },
                "required": []
            }
        },
        {
            "name": "show_spectrum",
            "description": doc!(
                "Draw the gyro spectrum under the reply.",
                "`x` is Hz across the FFT bins.",
                "`X`, `Y`, and `Z` are the amplitude on each gyro axis in dB, averaged over every gyro batch, or over the windows of the raw IMU stream (`GYR`) when the log has no batch, as WebTools FilterReview draws it.",
                "When the log also has a filtered capture, the raw lines are named `X pre-filter` and drawn faint and dashed, and `X post-filter` are the filtered ones.",
                "`filters`, on the right axis, is the gain of the harmonic notches and the gyro low-pass configured in the log, drawn only when the log has them.",
                "`harmonic, notched` and `harmonic, not notched` mark the multiples of the motor frequency the notch follows.",
                "Slug, remove, and the five-chart limit work as on `show_chart`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`. Omit it for the log already selected." },
                    "title": { "type": "string", "description": "The heading shown on the chart. Omit it for `spectrum`." },
                    "slug": { "type": "string", "description": "A short name for this chart in the turn. The same slug replaces it." },
                    "remove": { "type": "boolean", "description": "Remove the chart with this `slug`. `file` is not used." }
                }
            }
        },
        {
            "name": "show_spectrogram",
            "description": doc!(
                "Draw the gyro spectrogram under the reply.",
                "The map is time against frequency.",
                "Color is the amplitude in dB of the raw pre-filter capture, on a scale that runs 50 dB down from the loudest cell at or above 20 Hz.",
                "`notch` is the notch frequency the log recorded, drawn on that map, and only when that column is present.",
                "Slug, remove, and the five-chart limit work as on `show_chart`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`. Omit it for the log already selected." },
                    "title": { "type": "string", "description": "The heading shown on the chart. Omit it for `spectrogram`." },
                    "slug": { "type": "string", "description": "A short name for this chart in the turn. The same slug replaces it." },
                    "remove": { "type": "boolean", "description": "Remove the chart with this `slug`. `file` is not used." }
                }
            }
        },
        {
            "name": "show_pid_response",
            "description": doc!(
                "Draw the measured response of the rate loops, or of a rover's steering and speed loops, under the reply.",
                "`kind: step` is the response to a unit step of the target against milliseconds, estimated from the whole interval.",
                "`kind: bode` is the closed-loop gain in dB and phase in degrees against Hz.",
                "`axis` is `all` (default), `roll`, `pitch`, or `yaw`; in a rover's log `all`, `steering`, or `speed`.",
                "The step chart shades the standard error of each curve and the band of 0.9 to 1.1 around the target; the Bode chart shades −3 to +3 dB.",
                "The legend of each axis carries its overshoot and rise time, or its resonance and bandwidth.",
                "`start_us` and `end_us` bound the interval the estimate uses.",
                "The result names each axis drawn with its numbers, and each axis not drawn with the reason.",
                "Slug, remove, and the five-chart limit work as on `show_chart`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "An id from `list_logs`, or `local.id` from `vehicle_logs`. Omit it for the log already selected." },
                    "kind": { "type": "string", "enum": ["step", "bode"], "description": "`step` (default) or `bode`." },
                    "axis": { "type": "string", "enum": ["all", "roll", "pitch", "yaw", "steering", "speed"], "description": "Loop to draw. `steering` and `speed` are a rover's. Defaults to `all`." },
                    "start_us": { "type": "number", "description": "TimeUS lower bound, in microseconds. Omit it for no lower bound." },
                    "end_us": { "type": "number", "description": "TimeUS upper bound, in microseconds. Omit it for no upper bound." },
                    "title": { "type": "string", "description": "The heading shown on the chart. Omit it for the default." },
                    "slug": { "type": "string", "description": "A short name for this chart in the turn. The same slug replaces it." },
                    "remove": { "type": "boolean", "description": "Remove the chart with this `slug`. `file` is not used." }
                }
            }
        },
        {
            "name": "show_live",
            "description": doc!(
                "Show the live lines in one window under the reply.",
                "`charts` is the whole view.",
                "At most 5 charts.",
                "Each chart has a `title` and `lines`.",
                "At most 8 lines on one chart.",
                "A line is a MAVLink field name from `live_fields`, `MESSAGE.field`, or an exact parameter name from `list_params`.",
                "This call is the whole view.",
                "A later call replaces this view.",
                "It does not add a chart.",
                "The window draws the lines from the live link.",
                "The result names each line that will be drawn.",
                "It does not include samples.",
                "A line that is not a live field and not a parameter on this vehicle is named and is not drawn.",
                "A `gcs:send_named_float` name is `NAMED_VALUE_FLOAT.NAME` from `live_fields`.",
                "A `gcs:send_named_int` name is `NAMED_VALUE_INT.NAME` from `live_fields`.",
                "Do not plot `NAMED_VALUE_FLOAT.value` or `NAMED_VALUE_INT.value`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "charts": {
                        "type": "array",
                        "description": doc!(
                            "The charts in the one live window, at most 5.",
                            "A later `show_live` call replaces this array.",
                        ),
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string", "description": "The chart heading. Omit it and the line names are used." },
                                "lines": {
                                    "type": "array",
                                    "description": "MAVLink field names from `live_fields`, or exact parameter names, at most 8.",
                                    "items": { "type": "string" }
                                }
                            },
                            "required": ["lines"]
                        }
                    }
                },
                "required": ["charts"]
            }
        },
        {
            "name": "live_fields",
            "description": doc!(
                "Which live `MESSAGE.field` names have arrived on the link.",
                "`fields` is an object: each key is a message, each entry a field with its MAVLink unit. `MESSAGE.field` is the id for `live_buffer` and `show_live`.",
                "A field that has not arrived is not listed.",
                "A `gcs:send_named_float` name arrives as `NAMED_VALUE_FLOAT.NAME`.",
                "A `gcs:send_named_int` name arrives as `NAMED_VALUE_INT.NAME`.",
                "`NAMED_VALUE_FLOAT.value` and `NAMED_VALUE_INT.value` are not script names.",
            ),
            "parameters": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "live_buffer",
            "description": doc!(
                "Recent numbers for live fields: the latest value, the range, and a short trace.",
                "The buffer keeps about the last 60 seconds.",
                "`lines` are MAVLink field names from `live_fields`, `MESSAGE.field`, at most 8.",
                "`line` is one id when `lines` is omitted.",
                "`seconds` is the window, from 1 to 60, and defaults to 8.",
                "Each line has `n`, `latest`, `min`, `max`, `mean`, `unit`, and a short `points` list.",
                "It does not return every sample.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "lines": {
                        "type": "array",
                        "description": "MAVLink field names from `live_fields`, `MESSAGE.field`, at most 8.",
                        "items": { "type": "string" }
                    },
                    "line": { "type": "string", "description": "One live field id, if `lines` is omitted." },
                    "seconds": { "type": "number", "description": "Window length, from 1 to 60. Defaults to 8." }
                },
                "required": []
            }
        },
        {
            "name": "frame_layout",
            "description": doc!(
                "The motor table of an ArduPilot multicopter frame: each motor's number, position, output function, spin and motor test letter, with its mixer factors.",
                "It reads AP_MotorsMatrix at the stable tag the result names and needs no linked vehicle; without `frame_class` it takes the linked vehicle's FRAME_CLASS and FRAME_TYPE.",
                "A motor's position, spin, test letter or mixer factor is known from this result or the source, not from memory: motor order, propeller direction, a motor test, wiring outputs to motors, an asymmetric or custom frame, a Lua mixer.",
                "With `motors` it takes the real geometry: arm lengths or x and y for some built-in motors, or every motor with its spin for a custom frame.",
                "On that geometry it computes how much each command moves the other axes, each motor's share of hover thrust, and decoupled factors with their Lua lines.",
                "`code` lists the source lines that define the layout and the mix.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "frame_class": { "description": "FRAME_CLASS: a number or a name such as `HEXA`. 15 or none with `motors` is a custom layout.", "anyOf": [{ "type": "integer" }, { "type": "string" }] },
                    "frame_type": { "description": "FRAME_TYPE: a number or a name such as `X` or `H`.", "anyOf": [{ "type": "integer" }, { "type": "string" }] },
                    "motors": {
                        "type": "array",
                        "description": "Real positions, in one unit for all. With a built-in frame each entry changes the motor of that `number`: `arm` keeps its direction, `x` and `y` set the point. Without one, every motor needs a position and `spin`.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "number": { "type": "integer", "description": "ArduPilot motor number, from 1." },
                                "x": { "type": "number", "description": "Forward of the centre of gravity." },
                                "y": { "type": "number", "description": "Right of the centre of gravity." },
                                "arm": { "type": "number", "description": "Distance from the centre." },
                                "angle": { "type": "number", "description": "Degrees from the nose, clockwise seen from above; with `arm`." },
                                "spin": { "type": "string", "enum": ["cw", "ccw", "none"], "description": "Propeller spin seen from above." },
                                "roll": { "type": "number", "description": "A roll factor already in use, for a custom frame." },
                                "pitch": { "type": "number", "description": "A pitch factor already in use, for a custom frame." },
                                "yaw": { "type": "number", "description": "A yaw factor already in use, for a custom frame." },
                                "order": { "type": "integer", "description": "Motor test order." }
                            }
                        }
                    },
                    "arm_length": { "type": "number", "description": "Distance from the centre for built-in motors not in `motors`, in the same unit." },
                    "cg": { "type": "array", "items": { "type": "number" }, "description": "Centre of gravity [x, y] from the frame centre, in the same unit." }
                },
                "required": []
            }
        },
        {
            "name": "param_doc",
            "description": doc!(
                "The official description, range, units, and the meaning of each bit or value for exact parameter names, at the release `firmware` names, else the release the vehicle on the link runs, else the latest stable release; `firmware` in the result names the release read and why.",
                "Pass `names`: one exact name, or a list of them, at most 40.",
                "The result is text.",
                "Each name is its own `parameter` section; several names come after one `call` section with their `count` and the lines they all share.",
                "Its `text` is that parameter's documentation when the metadata has it.",
                "`default` is the firmware's own value, and `default_from` says where it was read: the linked vehicle (exact for its board and firmware), or a fresh simulator of the release.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "names": {
                        "description": doc!(
                            "One exact parameter name, or a list of them.",
                            "At most 40.",
                            "One call for every name.",
                        ),
                        "anyOf": [
                            { "type": "string" },
                            { "type": "array", "items": { "type": "string" } }
                        ]
                    },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "The vehicle type the question is about; plane covers QuadPlane and tailsitters. Required with no vehicle on the link: the call is refused without it. With a link, omit it to read for the linked vehicle." },
                    "board": { "type": "string", "description": "A firmware target the question names, such as `MatekH743` or `StellarH7V2`, with no such board on the link: the result adds what that board's hardware definition sets for these names (`board_default`, `board_defines`). A board changes the default of some parameters, such as the battery monitor pins and scales." },
                    "firmware": { "type": "string", "description": "A release such as `4.6.3`, or `4.6` for the newest of that series: the documentation at that release, for a question about other firmware than the vehicle on the link runs, such as the firmware a log was written by. Releases differ in names, ranges, and bits. `default` from the linked vehicle is given only when it runs that release." }
                },
                "required": ["names"]
            }
        },
        {
            "name": "ardupilot_doc",
            "description": doc!(
                "Search the official vehicle docs. They are not versioned: a page describes the current documentation, not the release on the board.",
                "The first result starts at the paragraph that mentions the `query` and is at most 8000 characters.",
                "`offset` continues that same page: pass `next_offset` from the previous result with the same `query`.",
                "`query` is a few words.",
                "The result is text.",
                "A `page` section names the page, `offset`, and `next_offset`; its `text` is the page text.",
                "An error or an unmatched query has an `error` line and no text.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Two to four words. A page is found by its title first: the name of a mode, a feature, a sensor, a board or a procedure as the docs title it, such as `Compass Calibration`, `Initial Tuning Flight`, `Non-GPS Navigation`; or one parameter name; or a message text as the vehicle printed it. A query that matches no page title opens the page whose text has those words, which can be a page that only mentions them: a question, a sentence or several topics in one query lands there. Not a URL and not a file path." },
                    "offset": { "type": "number", "description": doc!(
                        "Character index into this page.",
                        "Omit it to start at the matching paragraph.",
                        "0 is the beginning.",
                        "`next_offset` continues.",
                    ) },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "The vehicle type the question is about; plane covers QuadPlane and tailsitters. Required with no vehicle on the link: the call is refused without it. With a link, omit it to read for the linked vehicle." }
                },
                "required": ["query"]
            }
        },
        {
            "name": "web_fetch",
            "description": doc!(
                "Read one public http or https page as Markdown.",
                "A reader service returns the article, without the site menu; a site the reader cannot open is read directly, as the page text from its main part on.",
                "Local and private addresses are refused.",
                "The result is text.",
                "An `article` section names the url; its `text` is the article, at most 8000 characters.",
                "An error has an `error` line and no text; a page the site answers as missing (http 404) is an error.",
            ),
            "parameters": {
                "type": "object",
                "properties": { "url": { "type": "string", "description": "One public http or https address." } },
                "required": ["url"]
            }
        },
        {
            "name": "source_browser",
            "description": doc!(
                "The ArduPilot source tree at the release the vehicle on the link runs, or the latest stable release with no vehicle; a file in ArduPlane, ArduCopter or Rover is at that vehicle's release. `firmware` in the result names it.",
                "It shows how the code computes something; what a parameter or a mode does is in `param_doc` and `ardupilot_doc`.",
                "Its arguments are four shell commands on that tree. `grep` added to `ls` or `cat` searches what they name. `find` beside the others runs on its own, and its `listing` comes before their result.",
                "`find` is `find -iname`: every file and folder whose name holds that text, anywhere in the tree or under the folder `in`, at most 60. `find: PitchController` gives `libraries/APM_Control/AP_PitchController.cpp`. A name no file or folder has, such as a function, comes back as the `grep` of that text.",
                "`ls` is a folder, such as `libraries/AP_Motors/`, or a folder and a name with `*`, such as `libraries/AP_Motors/*.cpp`: the files, and the folders with a trailing `/`, without reading them.",
                "`cat` is the files to read, at most 8. A path is one a previous result already named, or one `find` or `ls` listed, starting with `ArduCopter/`, `ArduPlane/`, `Rover/`, or `libraries/`. A guessed path is often not in the tree; a path that is not gives `same_name_elsewhere`, the files of that name in other folders.",
                "`grep` is `grep -i` over the `cat` files, the files `ls` names, the folder `in` with its subfolders, or, with none of them, the whole source: one `path:line: text` per hit, at most 80. With `context`, each hit comes with that many lines around it. Without it, 3 hits or fewer in all come each with the whole function around it, up to 150 lines. `grep: Class::function(` finds where a function is defined, `grep: function(` where it is called. The first search over the whole source or a folder of folders waits up to a minute while that release's source downloads to this device, once.",
                "`*` is any run of characters within one name, not across `/`, and case does not matter.",
                "One file without `end_line` is read whole up to 600 lines; `next_line` continues a longer file. Several files share 500 lines unless `end_line` is given. A range shorter than 150 lines is widened to 150 lines around it. `start_line` and `end_line` are inclusive.",
                "The result is text: a `file` section names the file, the tag, the line range, `next_line`, and `line_count`, and its `text` is the file text. An error has an `error` line and no text. Several files are several `file` sections after one `call` section with `count`, `remaining`, and the lines they all share. `grep` gives a `search` section, `find` and a glob a `listing`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "find": { "type": "string", "description": "Part of a file or folder name, such as `PitchController` or `tailsitter`, or a name with `*`." },
                    "in": { "type": "string", "description": "With `find` or `grep`: the folder to look under with its subfolders, such as `ArduPlane/` or `libraries/`. Without it, `find` and `grep` look in the whole tree." },
                    "ls": { "type": "string", "description": "A folder, such as `libraries/AP_HAL_ChibiOS/hwdef/`, or a folder and a name with `*`, such as `libraries/AP_HAL_ChibiOS/hwdef/*Matek*/hwdef.dat`." },
                    "cat": { "type": "array", "items": { "type": "string" }, "description": "The repository paths to read, at most 8, such as `[\"ArduPlane/tailsitter.cpp\"]`." },
                    "grep": { "type": "string", "description": "Text to find, case-insensitive, `|` between alternatives, such as `output_to_pwm|thr_lin`, in the `cat` files, the files `ls` names, the folder `in`, or the whole source." },
                    "context": { "type": "number", "description": "With `grep`: lines shown before and after each hit, from 20 up to 40. Omit it for the hit lines only, or each hit's function when there are 3 hits or fewer." },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "The vehicle type the question is about; plane covers QuadPlane and tailsitters. Required with no vehicle on the link: the call is refused without it. With a link, omit it to read for the linked vehicle." },
                    "start_line": { "type": "number", "description": "With one `cat` file: the first line, inclusive. Defaults to 1." },
                    "end_line": { "type": "number", "description": "With `cat`: the last line, inclusive. Omit it to read one file whole, up to 600 lines." }
                }
            }
        },
        {
            "name": "firmware_catalog",
            "description": doc!(
                "Read the official custom.ardupilot.org catalog.",
                "`resource` is `vehicles`, `versions`, `boards`, `features`, or `standard_artifacts`.",
                "No device changes.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "resource": { "type": "string", "description": "`vehicles`, `versions`, `boards`, `features`, or `standard_artifacts`." },
                    "vehicle_id": { "type": "string", "description": "An id from `vehicles`, such as `copter`. Required except for `vehicles`." },
                    "version_id": { "type": "string", "description": "An id from `versions`. Required for `boards`, `features`, and `standard_artifacts`." },
                    "board_id": { "type": "string", "description": "A board name from `boards`, such as `JHEM_JHEF405`. Required for `features` and `standard_artifacts`." },
                    "category": { "type": "string", "description": "For `features`: one category id, such as `AHRS`, for each feature's description and dependencies." }
                },
                "required": ["resource"]
            }
        },
        {
            "name": "firmware_build",
            "description": doc!(
                "Custom firmware on the official build service.",
                "`action` is `plan`, `submit`, `status`, `logs`, or `download`.",
                "`plan` starts from catalog defaults, or from `features` when that selected list is passed, then applies `enable` and `disable`.",
                "`submit` queues that plan and waits until the build finishes.",
                "`status` waits the same way.",
                "The result is the finished state.",
                "`logs` reads the text after that.",
                "`download` saves a validated APJ and does not flash.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "description": "`plan`, `submit`, `status`, `logs`, or `download`." },
                    "vehicle_id": { "type": "string", "description": "An id from `firmware_catalog` `vehicles`, such as `copter`. Required for `plan`." },
                    "version_id": { "type": "string", "description": "An id from `firmware_catalog` `versions`. Required for `plan`." },
                    "board_id": { "type": "string", "description": "A board name from `firmware_catalog` `boards`. Required for `plan`." },
                    "features": { "type": "array", "items": { "type": "string" }, "description": "Feature ids that replace the catalog defaults. Omit it to start from those defaults." },
                    "enable": { "type": "array", "items": { "type": "string" }, "description": "Feature ids to add." },
                    "disable": { "type": "array", "items": { "type": "string" }, "description": "Feature ids to remove." },
                    "plan_id": { "type": "string", "description": "The `plan_id` from `plan`. Required for `submit`." },
                    "build_id": { "type": "string", "description": "The `build_id` from `submit`. Required for `status`, `logs`, and `download`." },
                    "tail": { "type": "number", "description": "How many build-log lines to return, from 1 to 1000. Defaults to 100." }
                },
                "required": ["action"]
            }
        },
        {
            "name": "board_catalog",
            "description": doc!(
                "The flight controllers ArduPilot supports.",
                "`list` gives a short row per board: processor, flash, gyros, barometers, outputs, serial ports, OSD, and the newest stable, beta and dev version for copter, plane and rover. It filters by the words of `query`, `mcu`, `sensor`, `vehicle`, `min_uarts` and `min_outputs`.",
                "`detail` reads one board at one `version`: pins, serial order, sensors with their rotation, outputs that read RPM over DShot, features the board leaves out, and the versions that have an image.",
                "No device is touched.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "detail"], "description": "`list` or `detail`." },
                    "query": { "type": "string", "description": "For `list`: words of the board's name, maker or processor, such as `speedybee f405`." },
                    "mcu": { "type": "string", "description": "For `list`: part of the processor name, such as `H743`." },
                    "sensor": { "type": "string", "description": "For `list`: a gyro or barometer, such as `ICM42688`." },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "For `list`: only boards with an image for it. For `detail`: whose versions to read. Defaults to `copter`." },
                    "min_uarts": { "type": "integer", "description": "For `list`: at least this many serial ports besides USB." },
                    "min_outputs": { "type": "integer", "description": "For `list`: at least this many motor and servo outputs." },
                    "limit": { "type": "integer", "description": "For `list`: rows to return, 1 to 100. Defaults to 12." },
                    "offset": { "type": "integer", "description": "For `list`: rows to skip." },
                    "board": { "type": "string", "description": "For `detail`: the `board` of a `list` row." },
                    "version": { "type": "string", "description": "For `detail`: `stable`, `beta`, `dev`, a release such as `4.6.3`, or a source branch such as `Copter-4.7`. A series such as `4.7` is its newest release. Defaults to `stable`." }
                },
                "required": ["action"]
            }
        },
        {
            "name": "board_migration",
            "description": doc!(
                "Reads a USB board that runs Betaflight or iNav, and works out its move to ArduPilot. It never writes to the board.",
                "`devices` lists the USB ports with the firmware that answers on each, boards that wait in DFU mode, and the saved read of each board by its `controller_key`.",
                "`read` saves the identity and the whole `dump all` of the board on `port` and returns a `read_id`; `import` does the same from pasted dump text.",
                "`compare` sets the wiring of a read against ArduPilot boards: the closest ones, or one `board` at one `version`.",
                "`settings` gives the old settings as ArduPilot parameters, grouped by how far the value can be trusted; with the vehicle linked, only those that would change, with the present value as `now`. `board_readme` is what the ArduPilot page of the board says about the same ports and parameters.",
                "`hwdef_draft` writes a first board definition for a board ArduPilot does not have.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["devices", "read", "import", "compare", "settings", "hwdef_draft"], "description": "What to do." },
                    "port": { "type": "string", "description": "For `read`: a port from `devices`, such as `COM16`." },
                    "text": { "type": "string", "description": "For `import`: the whole text of `dump all`. A `diff all` works for `settings` and holds no pins." },
                    "read_id": { "type": "string", "description": "From `read` or `import`. Required for `compare`, `settings` and `hwdef_draft`." },
                    "board": { "type": "string", "description": "For `compare` and `settings`: an ArduPilot board name. `settings` needs it to name the serial ports." },
                    "version": { "type": "string", "description": "For `compare` with `board`: as in `board_catalog`." },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "Defaults to `copter`." },
                    "cells": { "type": "integer", "description": "For `settings`: battery cells in series, for the voltage limits." },
                    "prop_in": { "type": "number", "description": "For `settings`: propeller diameter in inches, for the gyro filter and the gains that go with it." },
                    "limit": { "type": "integer", "description": "For `compare` without `board`: candidates to return, 1 to 10. Defaults to 4." }
                },
                "required": ["action"]
            }
        },
        {
            "name": "firmware_library",
            "description": doc!(
                "Local downloaded firmware images.",
                "With a controller linked, `artifacts` holds only the images for its board and vehicle; `other_boards` counts the images for other boards, which are left out.",
                "With no controller linked, `artifacts` holds every image, each with `compatible: false`.",
                "`running` is the image this app last wrote to the connected controller, and only while the firmware hash on the controller still matches that image.",
                "`running.features` is that image's customization list.",
                "The controller does not report features.",
                "`controller.comment` is the local note typed for this controller.",
                "A hash by itself is the source commit.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "profile_widget",
            "description": doc!(
                "Show the vehicle profile form as a card: props and blades, battery cells, chemistry, per-cell voltages and capacity, ready-to-fly weight, span (plane wingspan, copter frame size, or the length of a rover or a boat), motors, and how it flies.",
                "Pass `controller_key` from `vehicle_state` and `profile` with the facts the user already gave in this chat; the card fills the rest from the board.",
                "This always stops the turn.",
                "Nothing is stored until the user saves the card. The user can edit every field, and the note, before it is stored.",
                "The saved profile comes back in `vehicle_state` as `vehicle_profile`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "controller_key": { "type": "string", "description": "The `controller_key` from `vehicle_state`." },
                    "profile": {
                        "type": "object",
                        "description": "Facts the user stated. Leave out what was not said.",
                        "properties": {
                            "props_in": { "type": "number", "description": "Propeller diameter in inches, decimals allowed. An `8330` prop is 8.3." },
                            "blades": { "type": "integer", "description": "Blades per propeller." },
                            "cells": { "type": "integer", "description": "Battery cells in series." },
                            "chemistry": { "type": "string", "enum": ["lipo", "lihv", "liion"], "description": "Battery chemistry: LiPo, high-voltage LiPo, or Li-ion." },
                            "cell_v_max": { "type": "number", "description": "Full voltage per cell, only when the user gave one." },
                            "cell_v_min": { "type": "number", "description": "Empty voltage per cell, only when the user gave one." },
                            "span_mm": { "type": "number", "description": "Plane: wingspan in mm. Copter: frame size, motor to motor across the diagonal, in mm. Rover and boat: length in mm." },
                            "plane_type": { "type": "string", "enum": ["trainer", "sport", "glider", "fpv_wing", "vtol"], "description": "Plane only: what kind of plane." },
                            "capacity_mah": { "type": "number", "description": "Battery capacity in mAh." },
                            "weight_g": { "type": "number", "description": "Ready-to-fly weight with the battery, in grams." },
                            "motors": { "type": "string", "description": "Motor size and KV as the user wrote it, such as `2207 1950KV`." },
                            "style": { "type": "array", "items": { "type": "string", "enum": ["freestyle", "cinematic", "long_range", "racing", "heavy_lift"] }, "description": "Copter only: how it is flown, one or more." }
                        }
                    }
                },
                "required": ["controller_key"]
            }
        },
        {
            "name": "board_list",
            "description": doc!(
                "List the boards this computer has seen, by MCU UID, newest first.",
                "Each has its note, profile, board name, frame, when it was last on the link, and how many saved parameters, logs on this computer, and chats it has.",
                "One of them can be the board on the link now.",
                "Nothing is read from a vehicle.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "board_summary",
            "description": doc!(
                "Read one board from the database by `key` from `board_list`, also a board that is not on the link.",
                "Returns its note, profile, the parameters saved the last time it was linked, and its logs on this computer (ids for the log tools).",
                "Pass `prefix` or `glob` to limit the parameters, or `compare` true for only the parameters that differ from the board on the link.",
                "Nothing is written. On the board on the link, its parameters change through `set_param`, its note through `vehicle_comment`, and its profile through `profile_widget`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "The board `key` from `board_list`." },
                    "prefix": { "type": "string", "description": "The start of a parameter name, such as `ATC_RAT_`. Case is ignored." },
                    "glob": { "type": "string", "description": "A parameter-name pattern such as `INS_HNTCH_*`. Case is ignored. When set, `prefix` is not used." },
                    "compare": { "type": "boolean", "description": "Only the parameters whose saved value differs from the board on the link, or that one of the two does not have." }
                },
                "required": ["key"]
            }
        },
        {
            "name": "vehicle_comment",
            "description": doc!(
                "Replace the local note on this vehicle.",
                "Pass `controller_key` from `vehicle_state` and `comment`, the whole note.",
                "It does not append.",
                "This always stops the turn.",
                "Nothing is stored until the user saves the card.",
                "The user can edit the note on that card before it is stored.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "controller_key": { "type": "string", "description": "The `controller_key` from `vehicle_state`." },
                    "comment": { "type": "string", "description": "The whole note the card starts with. At most 2000 characters." }
                },
                "required": ["controller_key", "comment"]
            }
        },
        {
            "name": "firmware_flash",
            "description": doc!(
                "USB flash of an ArduPilot image.",
                "`action` is `ports`, `prepare`, `prepare_dfu`, `start_bootloader`, or `status`.",
                "`prepare` plans a downloaded artifact for the linked, disarmed vehicle, through its ArduPilot bootloader.",
                "`prepare_dfu` plans the first flash of a board that has no ArduPilot bootloader, or writes the saved old firmware back. It compares the wiring of `read_id` with `board` and refuses a critical difference; its `warnings` are for the user.",
                "The prepare actions, `ports`, and `status` always run and write nothing to the board.",
                "`start_bootloader` carries out a plan only when `confirmation` is the exact phrase that came with it. A DFU plan always waits for the user's card, copies the whole old flash to this computer, and then erases it.",
                "`start_bootloader` can wait for the user's card; then this turn stops and nothing is sent until the user approves it.",
                "`start_bootloader` returns, directly or through the card, only after the upload ends: `state` is `written_verified` or `failed`, with `error` on failure.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "description": "`ports`, `prepare`, `prepare_dfu`, `start_bootloader`, or `status`." },
                    "artifact_id": { "type": "string", "description": "An image id from `firmware_library`. With `prepare_dfu`: a custom build to use in place of the official image." },
                    "read_id": { "type": "string", "description": "For `prepare_dfu`: the board as `board_migration` read it. Without it nothing checks that the image fits, and the plan says so." },
                    "board": { "type": "string", "description": "For `prepare_dfu`: the ArduPilot board name. Required except with `restore_plan_id`." },
                    "vehicle": { "type": "string", "enum": ["copter", "plane", "rover"], "description": "For `prepare_dfu`. Defaults to `copter`." },
                    "version": { "type": "string", "description": "For `prepare_dfu`: `stable`, `beta`, `dev`, or a release such as `4.6.3`. Defaults to `stable`." },
                    "image_path": { "type": "string", "description": "For `prepare_dfu`: a `_with_bl.hex` file on this computer that the user built and named." },
                    "restore_plan_id": { "type": "string", "description": "For `prepare_dfu`: the `restore_plan_id` of a copy in `saved_firmware` of `board_migration` `devices`, to put that firmware back." },
                    "port": { "type": "string", "description": "A USB port name from `ports`, such as `COM11`." },
                    "plan_id": { "type": "string", "description": "The `plan_id` from a prepare action. Required for `start_bootloader` and `status`." },
                    "confirmation": { "type": "string", "description": "The exact `confirmation` phrase of the plan." }
                },
                "required": ["action"]
            }
        },
        {
            "name": "vehicle_logs",
            "description": doc!(
                "Logs still stored on the vehicle, newest first, and which of them already has a local copy of the same size.",
                "Each row has `id`, `size`, and `time`.",
                "This list does not download bytes.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "refresh": { "type": "boolean", "description": "When true, ask the vehicle again. Defaults to true." },
                    "limit": { "type": "number", "description": "How many of the newest logs to list. Defaults to 30, at most 500." }
                }
            }
        },
        {
            "name": "download_vehicle_log",
            "description": doc!(
                "Download one on-board DataFlash log into local storage and return its `file` id.",
                "Requires a fresh disarmed heartbeat.",
                "When a local file already has this onboard id and this exact size, the result is that file and nothing is transferred.",
                "`force_download` transfers the bytes again even then.",
                "Set `force_download` only when the user asked to download this recording again.",
                "A request to fetch the newest log still uses the local file when one is already stored.",
                "Otherwise the call waits until the transfer ends, the link times out, or the user cancels.",
                "Progress is on screen.",
                "Do not tell the user to start the download again.",
                "The returned `file` is the id for the local log tools.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "log_id": { "type": "number", "description": "The onboard log number from `vehicle_logs`, the row `id`. This is not a local file id." },
                    "force_download": { "type": "boolean", "description": doc!(
                        "Transfer again even when a local file of this size exists.",
                        "Set only when the user asked to download this recording again.",
                    ) },
                    "timeout_s": { "type": "number", "description": "How many seconds to wait, from 5 to 3600. Omit it and the wait follows the file size." }
                },
                "required": ["log_id"]
            }
        },
        {
            "name": "erase_vehicle_logs",
            "description": doc!(
                "Permanently erase every on-board DataFlash log.",
                "This clears the log chip only and does not change parameters.",
                "Requires `confirm: true`, a linked vehicle, and a fresh disarmed heartbeat.",
                "This can wait for the user's card; then this turn stops and nothing is erased until the user approves it.",
            ),
            "parameters": {
                "type": "object",
                "properties": { "confirm": { "type": "boolean", "description": "Must be `true`. Nothing is erased otherwise." } },
                "required": ["confirm"]
            }
        },
        {
            "name": "diagnostics",
            "description": doc!(
                "Firmware identity, sensor health (present, unhealthy, not enabled), battery, EKF flags and variances, link load, `STATUSTEXT` lines (each once, newest first), command ACKs counted per command and result, and parameter download completeness.",
                "`params.missing` is how many parameter slots have not arrived. It is not a list of names.",
            ),
            "parameters": {
                "type": "object",
                "properties": { "refresh": { "type": "boolean", "description": "When true, request a fresh sample before reading. Defaults to false." } }
            }
        },
        {
            "name": "connect",
            "description": doc!(
                "Point the link at the vehicle.",
                "Pass `kind` `tcp`, `udp`, or `serial`, plus `host`, `port`, and `baud`.",
                "`tcp` uses `tcpout:host:port` (default `127.0.0.1:5760`).",
                "`udp` with no host listens (`udpin`, default port 14550); `udp` with a host sends (`udpout:host:port`).",
                "`serial` uses the port name in `host`, such as `COM11`, and `baud` (default 115200).",
                "A full `url` is accepted instead.",
                "If this url is already the live link, the result is `applied` with `already_linked: true` and the link was not opened again.",
                "The result is `applied`, `rejected_by_user`, or `failed`, and includes `linked`, `detail`, `frame`, `mode`, and `armed`.",
                "A card can stop the turn only when the link is not already up.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "description": "`tcp`, `udp`, or `serial`." },
                    "host": { "type": "string", "description": doc!(
                        "TCP or UDP host.",
                        "For `serial`, the port name such as `COM11`.",
                    ) },
                    "port": { "type": "number", "description": "TCP or UDP port. `tcp` defaults to 5760. `udp` with no host defaults to 14550." },
                    "baud": { "type": "number", "description": "Serial speed. Defaults to 115200." },
                    "url": { "type": "string", "description": "Full MAVLink URL, if `kind` is omitted." }
                }
            }
        },
        {
            "name": "set_mode",
            "description": doc!(
                "Set the flight or driving mode by name.",
                "It can wait for the user's card; then this turn stops and the mode does not change until the user approves it.",
            ),
            "parameters": {
                "type": "object",
                "properties": { "mode": { "type": "string", "description": "A mode name the vehicle uses, such as `LOITER` or `ALT_HOLD`, or `HOLD` or `STEERING` on a rover." } },
                "required": ["mode"]
            }
        },
        {
            "name": "set_param",
            "description": doc!(
                "Write one or more parameters.",
                "Pass `changes` as a list of {`name`, `value`, `reason`}, or one `name`, `value`, and `reason`.",
                "`failed` with `Disconnected` means nothing was written.",
                "A write that would erase parameter storage or the internal flash is refused and nothing is sent.",
                "A write can wait for the user's card; then the turn stops until the user decides.",
                "The result is `applied`, `rejected_by_user`, or `failed` with `error`.",
                "`applied` includes `results` when a readback exists.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "changes": {
                        "type": "array",
                        "description": "Each write in this call; one call is one card for the user. Each item needs `name`, `value`, and `reason`.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "description": "The exact parameter name." },
                                "value": { "type": "number", "description": "The number to write." },
                                "reason": { "type": "string", "description": "Why this value is written, in a short phrase." }
                            },
                            "required": ["name", "value", "reason"]
                        }
                    },
                    "name": { "type": "string", "description": "One exact parameter name, if `changes` is omitted." },
                    "value": { "type": "number", "description": "The number to write, if `changes` is omitted." },
                    "reason": { "type": "string", "description": "Why this value is written. Required." }
                }
            }
        },
        {
            "name": "arm",
            "description": doc!(
                "Arm the vehicle.",
                "Verifies actual arming with the autopilot when it runs.",
                "NOTE: On ArduPilot Copter, arming on the ground requires zero throttle. Call `rc_stick(preset: \"zero_throttle\")` before `arm` to prevent PreArm throttle rejection. On a rover the throttle is at rest in the middle of its travel, and the same preset puts it there.",
                "A rover arms only in a mode that allows it; RTL, SMART_RTL and INITIALISING answer `Mode not armable`.",
                "Returns `armed: true` when confirmed by the autopilot, or `armed: false` with `status_text` containing pre-arm failure reasons.",
                "It can wait for the user's card; then the turn stops until the user decides.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "disarm",
            "description": doc!(
                "Disarm the vehicle.",
                "Verifies actual disarming with the autopilot when it runs.",
                "Returns `armed: false` when confirmed by the autopilot.",
                "It can wait for the user's card; then the turn stops until the user decides.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "mav_command",
            "description": doc!(
                "Sends one or more MAVLink commands to the connected vehicle.",
                "Pass an array of one or more commands in `commands`.",
                "Supported commands: `NAV_TAKEOFF` (takeoff with `alt_m`), `NAV_LAND`, `NAV_RETURN_TO_LAUNCH`, `DO_REPOSITION`, `DO_SET_SERVO` (`servo`, `pwm`), `DO_CHANGE_SPEED` (`speed_mps`), `DO_VTOL_TRANSITION`, `DO_SET_REVERSE` (`on`; Rover), `DO_SET_HOME` (`lat`, `lon`, `alt_m` above sea level, or `param1` 1 for the place where the vehicle is), or numeric command IDs.",
                "`DO_REPOSITION` (`lat`, `lon`, `alt_m` in metres above home) switches to GUIDED and goes to the place. Rover has no takeoff and no landing: its `DO_REPOSITION` drives there on the ground without `alt_m`, at `speed_mps` when given. Rover takes `DO_CHANGE_SPEED` while a mode drives it to a place, along a route or around a circle, and answers `FAILED` when it stands with nowhere to go.",
                "`ack` is the vehicle's answer. `applied` is a command it accepted, not one it finished: a drive or a climb goes on after it. `failed` is one it refused, such as `DENIED` or `UNSUPPORTED`, and the commands after it are not sent. `sent` with a null `ack` is one it did not answer in 2 seconds.",
                "Timing: Commands in `commands` execute immediately in sequence without pauses.",
                "If time is needed between actions (such as climbing to altitude after takeoff or settling), use the `wait` tool between commands.",
                "It can wait for the user's card; then the turn stops until the user approves it.",
                "A command that runs is recorded as an applied card.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "commands": {
                        "type": "array",
                        "description": "List of MAVLink commands to execute in sequence. Each item specifies `command`, optional `params`, and optional `reason`.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "command": {
                                    "type": "string",
                                    "description": "MAVLink command name or numeric ID (e.g. `NAV_TAKEOFF`, `NAV_LAND`, `NAV_RETURN_TO_LAUNCH`, `DO_REPOSITION`, `DO_SET_SERVO`, `DO_CHANGE_SPEED`, `DO_VTOL_TRANSITION`, `DO_SET_REVERSE`, `DO_SET_HOME`)."
                                },
                                "params": {
                                    "type": "object",
                                    "description": "Parameters for the command: `alt_m` (for takeoff/reposition), `speed_mps` (for speed, and for a rover's reposition), `servo` & `pwm` (for DO_SET_SERVO), `lat` & `lon` (for reposition/home), `on` (for DO_SET_REVERSE), or raw `param1`..`param7`."
                                },
                                "reason": {
                                    "type": "string",
                                    "description": "Engineering rationale for why this command is being sent."
                                }
                            },
                            "required": ["command"]
                        }
                    }
                },
                "required": ["commands"]
            }
        },
        {
            "name": "wait",
            "description": doc!(
                "Pause execution for a specified duration in seconds or until an altitude or flight mode condition is met.",
                "Displays a live waiting proposal card in chat showing what is being waited for, which completes when the condition is met.",
                "Use this tool to introduce necessary delays between sequential commands (such as waiting for climb after takeoff, spool-up time, or mode settling).",
                "Returns fresh vehicle state (`alt_m`, `mode`, `armed`, `groundspeed_mps`, `climb_mps`, `status_text`) upon completion.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "seconds": {
                        "type": "number",
                        "description": "Duration to wait in seconds (1.0 to 60.0). Defaults to 5.0."
                    },
                    "reason": {
                        "type": "string",
                        "description": "Engineering reason for the pause (e.g. 'Wait for altitude climb to 100m')."
                    },
                    "target_alt_m": {
                        "type": "number",
                        "description": "Optional target altitude in meters. If set, the wait finishes when the vehicle comes within 5 % of it (at least 0.3 m, at most 1 m) from the side it started on: `condition_met` with `alt_m` 9.5 for a target of 10 is that band, and `climb_mps` says whether it is still moving. A time that counts from the altitude itself starts when `climb_mps` is near zero."
                    },
                    "target_mode": {
                        "type": "string",
                        "description": "Optional target flight mode (e.g. 'LOITER', 'AUTO'). If set, wait finishes early when mode matches."
                    }
                },
                "required": ["seconds"]
            }
        },
        {
            "name": "rc_stick",
            "description": doc!(
                "Controls virtual pilot RC sticks (Roll, Pitch, Throttle, Yaw) sent via MAVLink RC override.",
                "In Copter modes where altitude is controlled by pilot throttle (such as LOITER, ALT_HOLD, and POSHOLD), neutral throttle (1500 PWM) holds altitude. Throttle below 1500 commands descent, and above 1500 commands climb.",
                "Use `preset: \"neutral\"` or `throttle: 1500` to maintain altitude in LOITER/ALT_HOLD.",
                "Use `preset: \"zero_throttle\"` or `throttle: 1000` to command zero throttle on the ground.",
                "On a rover or a boat `roll` is the steering, above 1500 to the right, and `throttle` drives forward above the middle and backwards below it: the middle, `RC3_TRIM` (1500 unless calibrated otherwise), is stop, and 1000 is full reverse. `neutral` and `zero_throttle` both stop it. `yaw` moves an omni drive sideways, and `pitch` is not used.",
                "Use `preset: \"release\"` to clear stick override and return control to physical RC. While the override holds, RC_CHANNELS reports these values, not the receiver. On a disarmed vehicle the bridge releases it by itself after 10 seconds without a new stick command; on an armed one it holds until released.",
                "It can wait for the user's card; then the turn stops until the user approves it.",
                "A stick change that runs is recorded as an applied card.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "enum": ["neutral", "zero_throttle", "release"],
                        "description": "Convenient stick preset: `neutral` (all sticks at 1500, a rover's throttle at its trim: a copter holds altitude, a rover stops), `zero_throttle` (throttle 1000, others 1500; on a rover the throttle's middle), or `release` (clear override)."
                    },
                    "throttle": {
                        "type": "number",
                        "description": "Throttle PWM (1000 to 2000). Copter: 1500 is neutral/hold altitude, 1000 is zero/down, 2000 is full climb. Rover: the channel's trim, 1500 unless calibrated otherwise, is stop, 1000 is full reverse, 2000 is full ahead."
                    },
                    "roll": {
                        "type": "number",
                        "description": "Roll PWM (1000 to 2000). 1500 is centered neutral. On a rover this is the steering."
                    },
                    "pitch": {
                        "type": "number",
                        "description": "Pitch PWM (1000 to 2000). 1500 is centered neutral."
                    },
                    "yaw": {
                        "type": "number",
                        "description": "Yaw PWM (1000 to 2000). 1500 is centered neutral."
                    },
                    "reason": {
                        "type": "string",
                        "description": "Engineering rationale for this stick command (e.g. 'Set throttle to neutral 1500 to hold altitude in LOITER')."
                    }
                }
            }
        },
        {
            "name": "reboot",
            "description": doc!(
                "Reboot the flight controller.",
                "This drops the link and does not enter the firmware bootloader.",
                "The turn waits until the link drops and a fresh heartbeat returns.",
                "The result is `applied`, `rejected_by_user`, or `failed`.",
                "It can wait for the user's card; then the turn stops before the reboot is sent.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "disconnect",
            "description": doc!(
                "Drop the MAVLink link without rebooting the vehicle.",
                "The turn waits until the link is down.",
                "The result is `applied`, `rejected_by_user`, or `failed`.",
                "It can wait for the user's card; then the turn stops before the link is dropped.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "wizard_widget",
            "description": doc!(
                "Show a button that opens one setup wizard.",
                "Each name is for the vehicles named with it. The call fails when the heartbeat is missing or is another vehicle.",
                "Copter, plane and rover: `accel` (six-face accelerometer: the gyros, then the six resting faces in ArduPilot's order, each taken once the vehicle rests in it; ArduPilot needs a reboot after it), `board_orientation` (finds `AHRS_ORIENTATION` from two still poses, level then nose down; when it differs, the user's Save & reboot writes it and reboots the board, and level must be set again after), `compass` (offsets and diagonals of every compass at once, with each one's fitness against `COMPASS_CAL_FIT`; ArduPilot needs a reboot after it), `compass_orient` (the mount angle of the first external compass from a nose-north pose and a level full turn, then a nose-north heading check; a named `COMPASS_ORIENT` is written at once, the exact angles are a custom rotation written with a reboot; an internal compass follows `AHRS_ORIENTATION`), `radio_ends` (`RCn_MIN`, `RCn_TRIM`, `RCn_MAX` from one sweep of every stick and switch and a still centre; the throttle's trim is its low end, and on a rover its middle), `radio_directions` (one stick at a time, judged by which way the raw channel moves against ArduPilot's expectation: roll right, throttle up and yaw right raise it, pitch forward lowers it; the reversed ones are written as `RCn_REVERSED`), `modes` (finds the mode switch channel by the channel that moves, then the six positions; the list follows the heartbeat and says which modes need a position; on a rover the parameters are `MODE_CH` and `MODE1` to `MODE6`), `battery_sensor` (what measures the battery; a change is written as `BATT_MONITOR` with Save & reboot, since ArduPilot reads it at boot), `battery_voltage` (`BATT_VOLT_MULT` from one meter reading of the pack against the board's steady reading; analog sensors only), `battery_current` (`BATT_AMP_PERVLT` from the mAh the board counted for a flight and the mAh a balance charger put back; under 3% apart it changes nothing), `failsafe` (radio-loss and low-battery actions, on a rover with the ground station loss and the crash check; the parameters follow the heartbeat), `arming_checks` (one checkbox per ArduPilot arming check with its state now; writes `ARMING_SKIPCHK`, or `ARMING_CHECK` on older firmware), `failsafe_test` (the user switches the transmitter off; it passes when the receiver stops sending or sends throttle below the failsafe value, then the signal returns; it writes nothing), `osd` (the four OSD screens on their character grid: the user drags elements, turns them on or off, copies one screen to another, and writes the changes; it needs `OSD_TYPE` above 0).",
                "Copter only: `compass_mot` (motor interference: props reversed, vehicle taped down, the throttle stick runs the motors while ArduPilot fits `COMPASS_MOT_*` from current), `motors` (which output drives which motor, spin direction, and idle; any matrix frame or Tri), `frame` (`FRAME_CLASS` and `FRAME_TYPE` picked from drawings; a change is written with Save & reboot, then the motors step is needed again).",
                "Rover: `frame` (rover, boat or balance bot, then how it steers: a steering servo, the two sides apart, an omni layout, or a sail; it writes `FRAME_CLASS`, `FRAME_TYPE`, `SAIL_ENABLE` and the output functions, with Save & reboot when a value takes effect at boot), `motors` (each motor runs forward for two seconds and the steering turns right, one at a time; the user says whether the direction was right, and a wrong one flips `SERVOn_REVERSED`; ArduPilot arms the vehicle for each of these tests, so the arming checks must pass). `compass_mot` is not on Rover.",
                "For a copter's `motors`, `steps` limits the run to some of `order`, `direction`, and `idle`, and `motors` limits order and direction to those motor numbers. Without them the whole setup runs. The window always starts with a safety check, ends with a summary, and adds `order` when a listed motor has no output.",
                "Plane only: `servos` (four surfaces, reverse, and free outputs), `airspeed` (no sensor, or leave the sensor that is already set), `airframe` (the surface layout picked from drawings, then QuadPlane on or off; the output functions follow the layout and are written with Write, a QuadPlane change with Save & reboot; each surface's direction is then checked on the Outputs step).",
                "The radio wizards do not change the receiver port, `RCMAP_*`, the flight-mode switch, aux functions, or the failsafe. `modes` and the battery wizards do not change the failsafe or the thresholds.",
                "Pass `title` and `description` in the user's language. The card shows the title, then why this run is needed.",
                "The turn stops until the user finishes that wizard or cancels the card. This does not start the wizard.",
                "The button only opens the window. The user presses every step inside it, including any step that spins a motor.",
                "`completed` means they reached the end. `result.measures` holds the values that screen can read, such as offsets, fitness, idle, compensation, or the six modes of the switch. For `accel` it holds the new `INS_ACCOFFS_*` and `INS_ACCSCAL_*` and whether the board rebooted. For `compass` it lists each compass with ok or failed and its fitness. For `compass_orient` it holds `current` and `nearest` (`COMPASS_ORIENT` values with names), `nearest_deg`, the measured roll, pitch and yaw, and `custom` when the exact angles were saved (the board then rebooted). For `battery_sensor`, `frame` and `airframe` it holds the values (for `airframe` the `layout` and `Q_ENABLE`) and `written` and `rebooted`, which are 1 when the user saved. For `osd` it holds `written`, the number of values the board confirmed. For `compass_mot` it holds `COMPASS_MOT_*`, `COMPASS_MOTCT` and the highest interference in percent. For `board_orientation` it holds `current` and `detected` (`AHRS_ORIENTATION` values with names) and the fit error of each pose in degrees; `detected` is null when no named orientation fits within about 18°, and `closest` is then the nearest; `written` and `rebooted` are 1 when the user saved it. For `motors` it lists the steps that ran, the outputs (`output:motor`), each direction answer, motors still waiting for a wire swap, and whether the board rebooted. On a rover `frame` holds `vehicle_class`, `drive` and `FRAME_CLASS`, and `motors` holds `drive` and, for each part, its output and `ok`, `reversed` or `not tested`.",
                "`cancelled` means they closed the window or rejected the card before the end. Measures may still show the current values.",
                "`failed` means the procedure ended in failure, the heartbeat is the wrong vehicle, or this frame has no motor wizard.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "wizard": {
                        "type": "string",
                        "enum": ["accel", "board_orientation", "compass", "compass_orient", "compass_mot", "motors", "radio_ends", "radio_directions", "modes", "failsafe_test", "frame", "arming_checks", "battery_sensor", "battery_voltage", "battery_current", "failsafe", "servos", "airspeed", "airframe", "flow_check", "osd"],
                        "description": "Which wizard window to open. Copter, plane and rover: `accel`, `board_orientation`, `compass`, `compass_orient`, `radio_ends`, `radio_directions`, `modes`, `failsafe_test`, `battery_sensor`, `battery_voltage`, `battery_current`, `failsafe`, `arming_checks`, `flow_check`, `osd`. Copter and rover: `motors`, `frame`. Copter only: `compass_mot`. Plane only: `servos`, `airspeed`, `airframe`."
                    },
                    "title": {
                        "type": "string",
                        "description": "A few words on the card, in the user's language. Name this run, such as `Калібрування компаса`."
                    },
                    "description": {
                        "type": "string",
                        "description": "One or two sentences on the card, in the user's language: what the user will do in the window and why."
                    },
                    "steps": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["order", "direction", "idle"] },
                        "description": "`motors` on a copter only. The steps to run. Omit for the whole setup."
                    },
                    "motors": {
                        "type": "array",
                        "items": { "type": "integer", "minimum": 1, "maximum": 12 },
                        "description": "`motors` on a copter only. Motor numbers for the order and direction steps. Omit for every motor."
                    }
                },
                "required": ["wizard", "title", "description"]
            }
        },
        {
            "name": "script_list",
            "description": doc!(
                "Lua scripts on the connected vehicle, and whether scripting is compiled in and turned on.",
                "`compiled` is whether `SCR_ENABLE` exists. `enabled` is whether that parameter is not 0.",
                "`files` lists `name` and `bytes` for each `.lua` file in the scripts directory.",
                "A module used by `require` is not in this list.",
                "`heap` is `SCR_HEAP_SIZE` when the vehicle has sent it.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "script_read",
            "description": doc!(
                "The text of one Lua script on the vehicle.",
                "Pass `name`, the file name from `script_list`, such as `hello.lua`.",
                "The result is `name`, `body`, and `bytes`.",
                "If a user message already includes a Lua editor quote for that file, use the quote. Do not call this tool for it.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A file name from `script_list`, such as `hello.lua`." }
                },
                "required": ["name"]
            }
        },
        {
            "name": "script_write",
            "description": doc!(
                "Create a Lua script or replace one that already exists.",
                "Pass `name`, ending in `.lua`, the full `body`, and `reason`.",
                "The result is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
                "The vehicle keeps running the previous copy until `script_restart`.",
                "Every string the script prints is English ASCII, including `gcs:send_text` and logger text.",
                "The status log has no Cyrillic glyphs, so another language is drawn as broken characters.",
                "Only comments may be in the user's language. Identifiers and string literals stay English ASCII.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "File name ending in `.lua`, such as `hello.lua`. Letters, digits, `_`, `-`, and `.` only." },
                    "body": { "type": "string", "description": "The full Lua source to store, at most 96 KB. Printed strings are English ASCII. Only comments may be in the user's language." },
                    "reason": { "type": "string", "description": "Why this file is written, in a short phrase the user can read on the card." }
                },
                "required": ["name", "body", "reason"]
            }
        },
        {
            "name": "script_delete",
            "description": doc!(
                "Delete one Lua script from the vehicle.",
                "Pass `name` from `script_list`, and `reason`.",
                "The result is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A file name from `script_list`, such as `hello.lua`." },
                    "reason": { "type": "string", "description": "Why this file is deleted, in a short phrase the user can read on the card." }
                },
                "required": ["name", "reason"]
            }
        },
        {
            "name": "script_restart",
            "description": doc!(
                "Reload Lua on the vehicle so it reads the scripts directory again.",
                "Pass `reason`.",
                "The result is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
                "The first time `SCR_ENABLE` is turned on, reload is not enough: the engine starts at the next boot.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Why scripting should reload, in a short phrase the user can read on the card." }
                },
                "required": ["reason"]
            }
        },
        {
            "name": "file_list",
            "description": doc!(
                "The entries of one directory on the connected vehicle, over MAVLink file transfer.",
                "Pass `path`. `/` lists the root: the SD card or flash filesystem when the board has one, and ArduPilot's own filesystems `@SYS`, `@ROMFS`, `@PARAM` and `@MISSION`.",
                "Each entry has `name`, `kind` (`file` or `dir`) and `bytes`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "A directory, such as `/`, `@SYS` or `APM/LOGS`." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "file_read",
            "description": doc!(
                "One file from the connected vehicle, over MAVLink file transfer.",
                "Pass `path`, such as `@SYS/threads.txt`, `@SYS/tasks.txt`, `@SYS/memory.txt`, `@SYS/uarts.txt` or `@SYS/persistent.parm`.",
                "Text comes back as `text`, at most 60000 characters. A binary file comes back as its size and its first 256 bytes in hex.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "A file path from `file_list`." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "file_write",
            "description": doc!(
                "Create a text file on the vehicle or replace one that already exists.",
                "Pass `path`, the full `body`, and `reason`.",
                "The result is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file to write, such as `APM/notes.txt`." },
                    "body": { "type": "string", "description": "The whole text of the file, at most 1 MB." },
                    "reason": { "type": "string", "description": "Why this file is written, in a short phrase the user can read on the card." }
                },
                "required": ["path", "body", "reason"]
            }
        },
        {
            "name": "file_delete",
            "description": doc!(
                "Delete one file on the vehicle.",
                "Pass `path` and `reason`.",
                "The result is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "A file path from `file_list`." },
                    "reason": { "type": "string", "description": "Why this file is deleted, in a short phrase the user can read on the card." }
                },
                "required": ["path", "reason"]
            }
        },
        {
            "name": "crash_dump",
            "description": doc!(
                "The crash dump on the connected board, decoded: the exception, the fault status bits, the registers, and return-address candidates from the stack.",
                "With the ELF of the running build in the firmware library, each address also has its function and source line.",
                "It also returns `@SYS/persistent.parm`, the fault record the firmware keeps across the reset.",
                "`present: false` means the board holds no dump.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "mission_read",
            "description": doc!(
                "The mission on the connected vehicle, read over the link. This is the mission that flies.",
                "The `mission` tab's view shows the plan in its editor, in numbers. It may differ from the board until the user uploads it.",
                "`items` lists each item: `seq`, `kind` (as `mission_edit` names it) and `p1`..`p4`. An item with a place adds `frame`, `lat`, `lon`, `alt` (metres; above home when `frame` is `relative`). An item without one adds the `x`, `y` or `z` values its kind uses. Item 0 is home.",
                "`editable` says whether `mission_edit` can rewrite this mission; when false, `why_not_editable` names the item, such as a command ArduPilot does not store in a mission (`kind` `MAV_CMD 31000`).",
                "`home` is the vehicle's home now. `start` is the first place the mission flies to (a waypoint, loiter or landing; a takeoff climbs where the vehicle is). `start_from_home_m` is how far that is from home.",
            ),
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "mission_edit",
            "description": doc!(
                "Change the mission on the connected vehicle. It reads the board's mission, builds the new one, and uploads it.",
                "The result, with a `summary`, is `applied` or `failed`, or `hold` when the change waits for the user's card; after the card it is `applied`, `rejected_by_user`, or `failed`.",
                "After an upload the `mission` tab loads the board's mission into its editor.",
                "`op` `splines` turns plain waypoints into `MAV_CMD_NAV_SPLINE_WAYPOINT`, keeping place, altitude and hold time. ArduCopter only: ArduPlane and Rover do not fly spline waypoints. `seqs` limits it to those items; omit it for every waypoint. Takeoff, loiters, landings and actions stay as they are.",
                "`op` `move_to_home` moves the whole mission so its start, the first place it flies to, lands on the vehicle's home now. Every place keeps its distance and bearing from the start, so the shape stays the same. A takeoff with a place is put at home. Altitudes stay as they are. A mission with an altitude above sea level is refused: at another place it would not keep its height above the ground. It needs a home position. `change` on the result says which item is the start, from where to where, and how far everything moved.",
                "`op` `replace` uploads `items` as the whole new mission. It builds a mission from nothing or makes any other edit; to change a mission, read it first and keep what was not asked to change. Item 0 is home: `waypoint`. The tool writes the vehicle's home there when it has one. ArduPilot keeps its own home and does not take it from the upload. A rover's mission has no takeoff and no landing, and its altitudes are not used.",
                "Navigation items fly in order. An action or condition after a navigation item runs once that item is reached, while the vehicle flies to the next one. A condition holds only the actions after it, until the next navigation item. A navigation item without a place, such as `nav_delay`, holds the mission until it ends. `jump` goes back to an item by its number in this list.",
                "`kind` lists every command ArduPilot stores in a mission, with the fields it keeps. Other fields upload as 0. A value outside its range is refused with the item and the field. A command this vehicle type does not run is refused. At most 400 items.",
                "A board mission with a command ArduPilot does not store in a mission is refused rather than changed.",
                "The vehicle must be linked and disarmed.",
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "op": { "type": "string", "enum": ["splines", "move_to_home", "replace"], "description": "What to change." },
                    "seqs": {
                        "type": "array",
                        "items": { "type": "integer", "minimum": 1 },
                        "description": "`splines` only. Item numbers from `mission_read` to convert. Omit for every plain waypoint."
                    },
                    "items": {
                        "type": "array",
                        "description": "`replace` only. The whole mission, item 0 first.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "kind": { "type": "string", "description": "Filled from the mission command table." },
                                "lat": { "type": "number", "description": "Latitude in degrees; 0 for an item without a place." },
                                "lon": { "type": "number", "description": "Longitude in degrees; 0 for an item without a place." },
                                "alt": { "type": "number", "description": "Metres above home, or as `frame` says; 0 for an item without a place." },
                                "frame": { "type": "string", "enum": ["relative", "absolute", "terrain"], "description": "The altitude of an item with a place: above home (the default), above sea level, or above terrain (needs terrain data on the vehicle)." },
                                "x": { "type": "number", "description": "For a kind whose fields list `x`: that value." },
                                "y": { "type": "number", "description": "For a kind whose fields list `y`: that value." },
                                "z": { "type": "number", "description": "For a kind whose fields list `z`: that value." },
                                "p1": { "type": "number", "description": "param1: see `kind`." },
                                "p2": { "type": "number", "description": "param2: see `kind`." },
                                "p3": { "type": "number", "description": "param3: see `kind`." },
                                "p4": { "type": "number", "description": "param4: see `kind`." }
                            },
                            "required": ["kind", "lat", "lon", "alt"]
                        }
                    },
                    "reason": { "type": "string", "description": "Why the mission changes, in a short phrase the user can read on the card." }
                },
                "required": ["op", "reason"]
            }
        },
        {
            "name": "health",
            "description": doc!(
                "Whether the ArduLoops link process is serving.",
            ),
            "parameters": { "type": "object", "properties": {} }
        }
    ])
}
