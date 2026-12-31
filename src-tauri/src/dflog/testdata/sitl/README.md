# SITL test logs

DataFlash logs from ArduPilot SITL, each flown with one known fault (or none), for the log-tool
tests in `src/dflog/tests.rs`. They are recorded by `scripts/sitl-test-logs.py` and trimmed to the
messages the tests read. Location is ArduPilot's CMAC test field; the SITL host name is replaced
with `sitl`.

| File | Vehicle | Fault | Read by |
|---|---|---|---|
| `healthy.bin` | Quad X | None: a throttle notch on the motor line, failsafes set. A rule that fires here is wrong | `log_audit`, `log_filter_review`, `log_motor_balance` |
| `notch.bin` | Quad X | Motor noise near 155 Hz; throttle notch at 60 Hz, REF 0.3; gyro batch before and after the filters | `log_filter_review` |
| `notch_off.bin` | Quad X | Motor noise near 85 Hz and an equally loud second harmonic (`SIM_VIB_MOT_MAX` 150, `SIM_VIB_MOT_HMNC` 3, `SIM_GYR1_RND` 20); notch off, gyro low-pass 20 Hz; a 3 m AltHold hover with small roll doublets, no wind. Flown in the app's own SITL, not by the script, and trimmed with its `trim()`: a recording by the script did not show the fault (the proposal used to pick Multi-Source with more delay) | `log_filter_review` |
| `notch_raw.bin` | Quad X | The `notch.bin` fault with raw IMU instead of the gyro batch: `GYR` of the primary gyro before and after the filters (`INS_RAW_LOG_OPT` 9), the middle of the GYR records only (the hover) | `log_filter_review` |
| `vibration.bin` | Quad X | Accelerometer vibration near 95 Hz on both IMUs | `log_audit` |
| `ekf_lane.bin` | Quad X | Accelerometer bias on IMU 1 in Loiter: EKF3 lane switch | `log_audit` |
| `gps_loss.bin` | Quad X | GPS off in Loiter: EKF failsafe, Land without position | `log_audit` |
| `crash.bin` | Quad X | Motor 1 stops in a hover: the vehicle falls | `log_audit` |
| `magfit.bin` | Quad X | Compass offsets 120, -80, 60 unknown to the board; yaw turns with banks | `log_magfit` |
| `motors.bin` | Quad X | Motor 1 gives 8% less thrust | `log_motor_balance` |
| `pid.bin` | Quad X | Stick doublets on each axis in AltHold, rate PIDs at 100 Hz | `log_pid_review` |
| `sysid.bin` | Quad X | System ID mode chirps on the roll and pitch angle input, from Stabilize | `log_pid_review` |
| `plane_pid.bin` | Plane | Aileron and elevator doublets in FBWA | `log_pid_review` |
| `plane_flight.bin` | Plane | None: the flight of `plane_pid.bin` at 10 Hz | the flight score |
| `rover.bin` | Steered rover | `CRUISE_SPEED` 5 with `CRUISE_THROTTLE` 60, a pair that does not match the vehicle; a stretch in Manual, steering and speed steps in Acro, RTL, Hold | `log_audit`, `log_pid_review`, and what the other tools say to a rover's log |

SITL limits that the tests take into account:

- SITL on Windows drops stretches of records above about 200 Hz, and faster than real time. The PID logs are written at 100 Hz, in real time.
- SITL levels a vehicle that hits the ground, so ArduPilot's crash check does not fire in `crash.bin`.
- An ESC-RPM notch (`INS_HNTCH_MODE` 3) follows the motors only with `INS_HNTCH_REF` 1; with the default 0 it stays at `INS_HNTCH_FREQ`. SITL's ESC RPM also sits a few per cent off its simulated vibration line, so a narrow notch on it misses the line's centre; `healthy.bin` uses a throttle notch.

To record them again: `python scripts/sitl-test-logs.py [scenario ...]`. A new recording is a
different flight, so check the test bounds after it.
