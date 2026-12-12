### What's new in 2.15.0

See the filters on the loop scheme, and get a log audit that judges the flight, not the bench.

- **Filters on the loop scheme** — FLTT, FLTE, FLTD, the gyro notch and low-pass are blocks on the rate scheme. Click one: what it passes, what it cuts, and the delay it adds.
- **Audit of the flight** — vibration, GPS, motors and battery are judged in the air only, so spool-up and landing do not count.
- **More found in logs** — accelerometer clipping in new firmware, IMU calibration and health, battery sag and C-rate for each battery.
- **Not assessed** — a check with no data in the log says so, instead of a pass.
- **Filter review** — second to fourth notch filters are counted, and the motor line is found under a louder harmonic.
