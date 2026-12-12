---
name: logs
when: DataFlash logs on this computer or on the vehicle: summary, rows and statistics, the WebTools reviews (HardwareReport, FilterReview, PIDReview, MAGFit, motor balance), and charts of a log.
tools: list_logs, log_inspect, log_params, log_schema, log_query, log_compute, log_magfit, log_filter_review, log_audit, log_motor_balance, log_pid_review, show_chart, show_spectrum, show_spectrogram, show_pid_response, vehicle_logs, download_vehicle_log, erase_vehicle_logs
---
# Logs

## Reach

The log tools read a DataFlash file and do what the ArduPilot WebTools do with it:
- `log_inspect` — file summary: firmware line, message list, logging quality, and the `modes` and `armed` time intervals. `log_schema` — columns and units of a message. `log_query` and `log_compute` — raw rows, statistics, tracking, and frequency response on one message and time interval (`start_us`..`end_us`). `log_params` — parameters recorded in the log.
- `log_audit` (HardwareReport) — safety audit, health score (0..100, or not assessed when the log has no flight time to judge), vibrations, clipping, board voltage, battery sag and C-rate, EKF lane switches and innovations, in-flight GPS quality, motor saturation, and safety parameters.
- `log_magfit` (MAGFit) — 3-axis compass calibration against World Magnetic Model. Lat/lon override for logs without GPS.
- `log_filter_review` (FilterReview) — gyro vibration noise, motor peaks, estimated hover throttle, and harmonic notch filter tuning.
- `log_pid_review` (PIDReview) — the measured response of one rate loop: step response with rise time and overshoot, frequency response with bandwidth, and phase and gain margins when the log supports them. It measures any interval where the target moved: stick motion, or the chirp ArduCopter's System ID mode (SYSTEMID, the SID_ parameters) puts on one axis.
- `log_motor_balance` — in-flight motor thrust balance, center of gravity (CG) offsets, and motor twist.

Precomputed `<log_tool_results>` and tool calls without `start_us` and `end_us` summarize the entire flight; when the user asks about a specific moment or phase (such as takeoff, liftoff, a mode transition, or a brief twitch), locate that stretch with `log_inspect` and inspect the interval with `log_query` or `log_compute`.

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

## Analysis reports

A report that covers several loops opens with the file, the stretch, and the modes in that stretch. A mode named there is measured or marked unknown. When the file summary returns logging, the report names that result with the file. A rejected-write count is a logging result. It is not a measurement of a loop. Rejected writes the summary did not return are unknown.

Each measured loop is its own part, in words a person can read. The first sentence says how that loop behaved: it followed, it ran past the command, the two columns line up only after a shift, it stayed quiet, or the rows were too sparse to tell. The numbers follow the reading order: the error, then `spread`, then `sides` when one was returned, then a frequency or a transient when one was returned, then `corr` and `lag_s` as the shape and the alignment. Name the `actual` and `desired` columns from that result. `beyond.mean` is how far actual sat past the command, and `short.mean` is how far it stayed short. The share says how often. `p95` is how far the larger samples on that side went. Each number sits with what it measured. The gains recorded in the file for that loop sit with those sentences. A result field that is not an ArduPilot name is said as what it measured. A loop with nothing returned is named as unknown.

The close says what held, what was the weak part, and the next step. A loop that followed stays as it is. A change names the parameter, the value on the vehicle now, and the value proposed, and only when a measurement returned in this conversation supports that change. When `sample_hz` is coarse beside that motion, the measurement does not support a gain change. The next step is then to log that message faster and fly the same stretch again. A further test names the maneuver and the measurement it would add, and only when a loop or an interval came back unknown or did not identify what was asked. When neither a change nor a further test is supported, the conclusion says so and does not invent a step.

## Charts for a decision

When a conclusion about a flight rests on a log measurement, `show_chart` draws the lines that measurement used. One chart is one claim. The axis caption is the log field on that axis, `message.field`. When several fields share an axis, the caption names each of them. Omit `name` so each line stays `message.field`. Do not replace either with another name. The sentence with the chart says what those lines showed in this file. When the next step is a change or a further flight, that sentence also says what the same lines would have to show for the step to hold. In a report, the charts sit with the detail of the loop they measure. A chart of lines the conclusion does not use is not part of the answer. A shape that no measurement or returned text supports is unknown.

`show_spectrum` draws the gyro spectrum, Hz against the amplitude in dB on each axis, as WebTools FilterReview does, when the conclusion is the frequency of that line. The filtered capture is on that chart when the log has one, and the gain of the configured filters is on the right axis when the log has them. `show_spectrogram` draws the time-frequency map of that capture when the conclusion is whether the line stays put or moves. Call the one the conclusion uses. A log without a gyro batch returns no chart. The axis names on those two charts stay as the tool drew them.

`show_pid_response` draws what `log_pid_review` measures: with `kind: step`, the response of the rate loops to a unit step of the target, and with `kind: bode`, the closed-loop gain and phase against frequency. Both are estimated from the whole interval, not from one manoeuvre. An axis whose target barely moved, or that is logged too slowly, is not drawn and the result says why.
