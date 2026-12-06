---
name: flight
when: Commanding the linked vehicle: flight mode, arm and disarm, MAVLink commands such as takeoff, RC stick overrides, and waiting for the vehicle to reach a state.
tools: set_mode, arm, disarm, wait, mav_command, rc_stick
---
# Flight commands

## Reach

- `set_mode` — a flight mode by its name (`LOITER`, `ALT_HOLD`, `POSHOLD`, `GUIDED`, `RTL`, `AUTO`). A mode number sent through `mav_command` is the same request without the name check.
- `arm` and `disarm` — the result is what the autopilot reports: `armed`, and on a refusal the pre-arm reasons in `status_text`.
- `mav_command` — one or more COMMAND_LONG, sent back to back with no pause between them.
- `wait` — holds for some seconds, or until an altitude or a mode is reached. A climb or a mode change takes flight time; a command sent right after the first one meets the vehicle before that.
- `rc_stick` — virtual sticks through RC override. While it holds, RC_CHANNELS shows these values, not the receiver.
- With safe mode on, or in the simulator, these run at once and appear as applied cards. With safe mode off, each waits for the user's card and the turn stops.

## Out of reach

- A real vehicle's surroundings: no tool sees obstacles, people, or the takeoff area. The simulator has no surroundings.
- A real flight's outcome: a command sent is not a flight check of the airframe.

## Facts

- On ArduCopter the ground pre-arm check refuses arming while throttle is above its minimum (`PreArm: Throttle too high`). `rc_stick` `zero_throttle` puts it at minimum.
- In LOITER, ALT_HOLD and POSHOLD, neutral throttle (1500) holds altitude; lower descends, higher climbs.
- GUIDED takeoff is `NAV_TAKEOFF` on an armed copter. AUTO flies the stored mission.
- `RC3_MIN`, `RC3_MAX` and `RC3_DZ` are the radio calibration of the throttle channel. Changing them does not command climb or descent; it changes how every later stick reads.
