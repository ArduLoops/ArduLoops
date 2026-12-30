---
name: logs
when: DataFlash logs on this computer or on the vehicle: summary, rows and statistics, the WebTools reviews (HardwareReport, FilterReview, PIDReview, MAGFit, motor balance), and charts of a log.
tools: list_logs, log_inspect, log_params, log_schema, log_query, log_compute, log_magfit, log_filter_review, log_audit, log_motor_balance, log_pid_review, board_from_log, show_chart, show_spectrum, show_spectrogram, show_pid_response, vehicle_logs, download_vehicle_log, erase_vehicle_logs
---
# Logs

## Reach

The log tools read a DataFlash file and do what the ArduPilot WebTools do with it:
- `log_inspect` — file summary: firmware line, message list, logging quality, and the `modes` and `armed` time intervals. `log_schema` — columns and units of a message. `log_query` and `log_compute` — raw rows, statistics, tracking, and frequency response on one message and time interval (`start_us`..`end_us`). `log_params` — parameters recorded in the log, by name or by pattern, or what differs from another log, with the default the firmware recorded beside each, and the set that is not at its default.
- `log_audit` (HardwareReport) — safety audit, health score (0..100, or not assessed when the log has no flight time to judge), vibrations, clipping, board voltage, battery sag and C-rate, EKF lane switches and innovations, in-flight GPS quality, motor saturation, loss of control, failsafes and errors the autopilot reported, known bugs of the firmware release, and safety parameters. It is made for the flight: what happens on the ground or after disarming is not an issue in it. A log with no arming is the exception: it names the checks that refused it.
- `log_magfit` (MAGFit) — 3-axis compass calibration against World Magnetic Model. Lat/lon override for logs without GPS.
- `log_filter_review` (FilterReview) — gyro vibration noise in flight, motor peaks, estimated hover throttle, and harmonic notch filter tuning. It needs gyro batches or raw IMU: `RATE` and `IMU` hold the gyro after the filters, so a line in them is what the filters let through, not where a notch belongs.
- `log_pid_review` (PIDReview) — the measured response of one rate loop: step response with rise time and overshoot, frequency response with bandwidth, and phase and gain margins when the log supports them; new P, I and D calculated from that response for a loop that swings or is slow, with the overshoot they should give; and a steady oscillation of the tracking error. It measures any interval where the target moved (below).
- `log_motor_balance` — in-flight motor thrust balance, center of gravity (CG) offsets, and motor twist.
- `board_from_log` — a saved board made from a log: the board that wrote it, with the log's parameters as its saved set. A saved board open on screen is what the assistant reads as the vehicle when none is linked, so a tuning chain goes on from a log without the vehicle.

A flight holds a rate-loop response only where the target moved; a hover without stick input holds none. Sharp, held stick steps on one axis at a time give one. ArduCopter's System ID mode (SYSTEMID, mode 25) gives a cleaner one: it adds a frequency sweep to one loop while the pilot flies. `SID_AXIS` 7, 8, and 9 sweep the roll, pitch, and yaw rate loops, by `SID_MAGNITUDE` deg/s from `SID_F_START_HZ` to `SID_F_STOP_HZ` over `SID_T_REC` s (defaults 15 deg/s, 0.5 to 40 Hz, 70 s). The vehicle enters it in flight and only from a mode with manual throttle (Stabilize, Acro) for axes 1 to 13, or from Loiter for 14 to 19; throttle and the sticks stay with the pilot, and leaving the mode ends the sweep. One run sweeps one axis. The response needs the PID messages at the loop rate (`LOG_BITMASK` bits 0 and 12 on ArduCopter).

Precomputed `<log_tool_results>` and tool calls without `start_us` and `end_us` summarize the entire flight: a moment or a phase (takeoff, liftoff, a mode transition, a brief twitch) is averaged into that summary and does not show in it. The `modes` and `armed` intervals of `log_inspect` give `start_us` and `end_us` for `log_query` and `log_compute`.

Local files and on-board files are not the same log. `list_logs` is this computer. `vehicle_logs` is the vehicle. A download is a local file only after `download_vehicle_log` returns an id, or when `vehicle_logs` already names that file as `local`. That id is `file` for the local tools. Pass it through; do not rebuild it. `erase_vehicle_logs` clears every log on the vehicle and cannot be undone.

## Out of reach

- A telemetry log (`.tlog`) and logs of other autopilots: the tools read ArduPilot DataFlash `.bin` files.
- A message the vehicle did not log, or logged too slowly for the question: no tool recovers it; the LOG_ parameters decide it for the next flight.
- The live link: numbers arriving now are the live skill.
- Which output is which motor, and where it sits: `RCOU.Cn` is output n, and the docs skill's `frame_layout` gives the motor of each output function and its side.

## Reading a loop

A metric supports only the property its result field describes. Correlation, error, spread, lag, frequency response, transients, and PID shares are not interchangeable. Shape agreement (`corr`) is not tuning quality, and sample alignment (`lag_s`) is not controller phase delay. An interval whose desired barely moves does not support a tuning conclusion for that loop.

Read one loop in this order.

- `error_rms` and `error_p95` are how far actual sat from desired.
- `spread` is whether actual varied more or less than desired.
- A frequency reading of that same pair is `frf`: `gain_db`, `phase_deg`, `coherence`, and `bandwidth_hz`. `corr` and `lag_s` do not stand in for it. `frf` and `log_pid_review` are one method, so they agree on a pair; `not_measured` on either means the interval holds no response.
- A transient is an entry of `holds`: one command that changed and then stayed. Each entry stays separate. The entries are not an average. When more commands held than `holds` lists, `hold_count` is the full number, and the listed ones are those that were steady before the change and held longest after it. `zeta` on an entry is present only when that hold was identified. A null `step` and a `hold_count` of zero mean no such command was in the interval.
- `sides` splits the samples in `active_count` into `beyond` and `short`. Each has `share`, `mean`, and `p95`. `beyond` is actual past the command in the same direction. `short` is actual still short of it. A null `mean` means that side had no samples. `spread`, `past_command`, and `holds` do not stand in for it. The columns are `actual` and `desired` on that result.
- `past_command` is one row, not that response.
- `corr` says whether the two shapes agree. It is not the quality of the tune, and it is not a ranking of loops. A modest `corr` beside a small error is a hold.
- `lag_s` is the shift, in whole samples of `sample_hz`, at which the two columns line up. The sentence says that alignment. It does not say the controller delayed by that time.
- A PID share says which term's square was larger here. A large `d_share` is the D column following faster changes. It is not evidence that D is high.

A poor match of desired and actual in one message, beside a small error on an outer loop of the same stretch, is a mismatch of those logged columns. It does not say that inner controller is poorly tuned. The cause stays unknown until a measurement separates the controller, the estimate, the filter, and the logging.

## Loops in cascade

The `desired` column of a message is the target of that controller after its own shaping and limits. It is not what the loop outside it asked for. A close match of actual and desired in `ATT` says the attitude followed the attitude target. It does not say the attitude followed the position controller, and it does not say there is no delay between the two loops.

The delay between two loops is measured across them: from the outer loop's output to the inner loop's actual. On Copter the horizontal position controller's output is the target acceleration, `PSCN.TAN` and `PSCE.TAE`, and `AN` and `AE` are the acceleration the vehicle made. The attitude controller shapes that request into `ATT.DesRoll` and `ATT.DesPitch` under `ATC_INPUT_TC`, `ATC_ACC_R_MAX`, `ATC_ACC_P_MAX`, `ATC_RATE_R_MAX`, and `ATC_RATE_P_MAX`, in every mode the position controller flies. A delay from `TAN` to `AN` beside none from `DesRoll` to `Roll` sits in that shaping, not in the rate loops and not in the position gains.

A limit acted in a flight only where the logged command reached it: a rate limit where `RATE.RDes` or `RATE.PDes` sat at it, an angle limit where `ATT.DesRoll` or `ATT.DesPitch` did. A limit the command stayed under changed nothing in that flight. A time constant acts on every sample. `ATC_INPUT_TC` is the time constant of a second-order shaping: a slow request leaves it about two of its values later, 0.5 s at 0.25. The delay an answer states is the one the log measured, and a share given to one parameter adds up to it. A faster shaping asks for more angular rate and acceleration from the same request, so a limit the command stayed under with the slow one can be reached with the fast one.

A slow oscillation of an outer loop while the inner loop follows its own target has two candidate causes that a log separates: the outer gains, and the delay between the outer loop's output and the vehicle's response. Lower outer gains or softer limits hide a delay and leave it in place. A cause named for that oscillation is one the measurement across the loops showed. The outer gains and limits in the log flew with that delay. What they do without it is known only from a flight without it, so a lower position gain or a softer Loiter limit proposed in the same change as the removal of the delay rests on no measurement.

Added mass or a changed airframe shows in the loops that move it: `RATE` and `ATT` tracking, and the hover throttle. The shaping between two loops is arithmetic on the request. It is the same with and without a payload, so a delay found there is a setting, not the payload. No Copter controller scales its gains with the mass of the vehicle. `MOT_THST_HOVER` moves the throttle and not the attitude gains, and `ATC_THR_G_BOOST` raises the gains only while the throttle rises fast.

A parameter that is not at its default is a setting someone made, and it is part of the flight that was logged. `log_params` with `off_default` and a pattern such as `ATC_*` returns that set without a name being known in advance; a list of names returns only what was thought of. Every such setting in the path between the loop that oscillates and the motors belongs to an answer about that oscillation, with the default beside its value. A proposal from another person is read the same way: each value against the value in the log and the default, and each stated cause against a measurement.

## Two flights

A difference between two flights has three sources: what was changed on the vehicle, the conditions (wind, battery, payload, damage, how it was flown), and how each log was written. `log_params` with `compare` gives the first one for the parameters. A mechanical change shows in no parameter; the user's `note` on a log may name it. When several settings changed between two flights, the pair does not say which of them made the difference.

A number compares only with the same number measured the same way: the same message at a similar `sample_hz`, in a stretch of the same mode flown alike, such as hover against hover. A maximum over a whole flight follows what was flown in it. A `log_pid_review` that is `not_measured`, or whose response is not established, on either flight leaves the response of that pair unknown; it is not better and not worse. Vibration, the motor line, the noise left after the filters, and the hover throttle are usually measured in both, because a hover is enough for them.

The `from` values of that comparison are what the vehicle flew with before. They are the way back when the later flight is worse.

## Analysis reports

A report that covers several loops opens with the file, the stretch, and the modes in that stretch. A mode named there is measured or marked unknown. When the file summary returns logging, the report names that result with the file. A rejected-write count is a logging result. It is not a measurement of a loop. Rejected writes the summary did not return are unknown.

Each measured loop is its own part, in words a person can read. The first sentence says how that loop behaved: it followed, it ran past the command, the two columns line up only after a shift, it stayed quiet, or the rows were too sparse to tell. The numbers follow the reading order: the error, then `spread`, then `sides` when one was returned, then a frequency or a transient when one was returned, then `corr` and `lag_s` as the shape and the alignment. Name the `actual` and `desired` columns from that result. `beyond.mean` is how far actual sat past the command, and `short.mean` is how far it stayed short. The share says how often. `p95` is how far the larger samples on that side went. Each number sits with what it measured. The gains recorded in the file for that loop sit with those sentences. A result field that is not an ArduPilot name is said as what it measured. A loop with nothing returned is named as unknown.

The close says what held, what was the weak part, and the next step. A loop that followed stays as it is. A change names the parameter, the value on the vehicle now, and the value proposed, and only when a measurement returned in this conversation supports that change. When `sample_hz` is coarse beside that motion, the measurement does not support a gain change. The next step is then to log that message faster and fly the same stretch again. A further test names the maneuver and the measurement it would add, and only when a loop or an interval came back unknown or did not identify what was asked. When neither a change nor a further test is supported, the conclusion says so and does not invent a step.

## Charts for a decision

When a conclusion about a flight rests on a log measurement, `show_chart` draws the lines that measurement used. One chart is one claim. The axis caption is the log field on that axis, `message.field`. When several fields share an axis, the caption names each of them. Omit `name` so each line stays `message.field`. Do not replace either with another name. The sentence with the chart says what those lines showed in this file. When the next step is a change or a further flight, that sentence also says what the same lines would have to show for the step to hold. In a report, the charts sit with the detail of the loop they measure. A chart of lines the conclusion does not use is not part of the answer. A shape that no measurement or returned text supports is unknown.

`show_spectrum` draws the gyro spectrum, Hz against the amplitude in dB on each axis, as WebTools FilterReview does, when the conclusion is the frequency of that line. The filtered capture is on that chart when the log has one, and the gain of the configured filters is on the right axis when the log has them. `show_spectrogram` draws the time-frequency map of that capture when the conclusion is whether the line stays put or moves. Call the one the conclusion uses. A log with neither a gyro batch nor raw IMU (`GYR`) returns no chart. The gyro batch is written when `INS_LOG_BAT_MASK` names an IMU, from the next boot; raw IMU is written with the Raw IMU bit of `LOG_BITMASK` (bit 19 on ArduCopter), and `INS_RAW_LOG_OPT` picks the gyros and whether they are logged before the filters, after them, or both. The axis names on those two charts stay as the tool drew them.

`show_pid_response` draws what `log_pid_review` measures: with `kind: step`, the response of the rate loops to a unit step of the target, and with `kind: bode`, the closed-loop gain and phase against frequency. Both are estimated from the whole interval, not from one manoeuvre. An axis whose target barely moved, or that is logged too slowly, is not drawn and the result says why.
