### What's new in 2.20.0

See how your loops really work in flight: the schemes now follow the ArduPilot firmware step by step, with live values.

- **Inside the motor mixer** — see how throttle, roll, pitch and yaw add up on each motor, how much yaw room is left, and what gives way when thrust runs out.
- **What your stick becomes** — the "Pilot stick" block draws the angle the copter will follow after a full stick step, with your own settings.
- **How far you can lean** — the "lean angle" block shows how much throttle a lean costs and the angle where the copter can no longer hold height.
- **The angle loop, live** — watch the error move along the firmware's own curve, and see whether the EKF trusts its sensors.
- **More for planes** — turn rate, the bank limit before a stall, and how airspeed scales the surfaces.
- **A clearer filter chart** — frequencies from 0 to 300 Hz on an even scale, as in FilterReview.
