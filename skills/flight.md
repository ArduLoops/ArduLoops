---
name: flight
when: Commanding the linked vehicle: flight mode, arm and disarm, MAVLink commands such as takeoff, RC stick overrides, and waiting for the vehicle to reach a state.
tools: set_mode, arm, disarm, wait, mav_command, rc_stick
---
# Flight commands

## Reach

- `set_mode` — a flight mode by its name (`LOITER`, `ALT_HOLD`, `POSHOLD`, `GUIDED`, `RTL`, `AUTO`). A mode number sent through `mav_command` is the same request without the name check.
- `arm` and `disarm` — the result is what the autopilot reports: `armed`, and on a refusal the pre-arm reasons in `status_text`.
- `mav_command` — one or more MAVLink commands, sent back to back with no pause between them. `ack` is the vehicle's answer to each: accepted is not finished, and a refused one stops the rest.
- `wait` — holds for some seconds, or until an altitude or a mode is reached. A climb or a mode change takes flight time; a command sent right after the first one meets the vehicle before that.
- `rc_stick` — virtual sticks through RC override. While it holds, RC_CHANNELS shows these values, not the receiver.

## Out of reach

- A real vehicle's surroundings: no tool sees obstacles, people, or the takeoff area. The simulator has no surroundings.
- A real flight's outcome: a command sent is not a flight check of the airframe.

## Facts

- On ArduCopter the ground pre-arm check refuses arming while throttle is above its minimum (`PreArm: Throttle too high`). `rc_stick` `zero_throttle` puts it at minimum.
- In LOITER, ALT_HOLD and POSHOLD, neutral throttle (1500) holds altitude; lower descends, higher climbs.
- GUIDED takeoff is `NAV_TAKEOFF` on an armed copter. AUTO flies the stored mission.
- A rover's throttle stick is at rest in the middle: `RC3_TRIM` is stop, the low end is full reverse. Its arming check wants every stick there (`Throttle (RC3) is not neutral`).
- A rover's modes are MANUAL, ACRO, STEERING, HOLD, LOITER, FOLLOW, SIMPLE, DOCK, CIRCLE, AUTO, RTL, SMART_RTL and GUIDED. What each does once it is on, and which way the rover then drives, is in the `rover` skill.
- An armed rover in AUTO starts its mission at once, with no takeoff and no throttle. AUTO is refused without a mission. RTL drives to home or the nearest rally point; there a boat goes on holding the place, and others stop.
- GUIDED drives to the point of a `DO_REPOSITION` in a straight line and stops, a boat holding the place. No command gives a heading and a speed: ArduPilot's builds since 4.6 leave out `NAV_SET_YAW_SPEED`. A place far enough along that heading does the same, and so do the sticks in STEERING or ACRO. What is in the way is seen only by a vehicle with its avoidance set up (`AVOID_`, `OA_`).
- `RC3_MIN`, `RC3_MAX` and `RC3_DZ` are the radio calibration of the throttle channel. Changing them does not command climb or descent; it changes how every later stick reads.
