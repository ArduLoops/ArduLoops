---
name: rover
when: A rover, boat, sailboat or balance bot, on the link or only in the question: what its modes do, and why it drifts, wanders, turns, stops, backs up or falls in one of them. LOITER, CIRCLE, AUTO, RTL, HOLD, STEERING, driving in reverse, avoidance.
tools:
---
# What a rover does in its modes

The outputs, the radio and the other failsafes of a rover are in the `setup` skill, its two inner loops and their tune in `logs`, and the commands to a linked one in `flight`.

## Facts

- HOLD stops a rover with the motors at zero. MANUAL sends the sticks to the outputs with no turn rate or speed loop, no position and no avoidance, so a fault it does not show lies in one of those; a balance bot still holds its lean in it.
- LOITER holds a place: pushed out of `LOIT_RADIUS`, it drives back at the distance times `LOIT_SPEED_GAIN`. Inside the radius its motors are not off: it keeps the heading and asks for zero speed, so it brakes. A vehicle that glides across the circle has no braking at the wheels or propellers: an ESC without reverse, a dead zone wider than the small throttle asked for (`MOT_THR_MIN`, and `SERVOn_TRIM` off the middle of it), or `ATC_SPEED_I` at 0.
- STEERING needs a speed estimate, and so does ACRO of a rover with steered wheels; LOITER, FOLLOW, SIMPLE, DOCK, CIRCLE, AUTO, RTL, SMART_RTL and GUIDED need a position.
- CIRCLE counter-clockwise (`CIRC_DIR` 1, a mission's counter-clockwise `loiter_turns` too) is broken in Rover 4.7.3 and earlier: the target goes round one way and the velocity asked goes the other, so the rover wanders, all but stops and reports `Circle: cannot keep up`. Clockwise works. (Rover/mode_circle.cpp)
- RTL, SMART_RTL and GUIDED start forwards: entering them clears the direction that `DO_SET_REVERSE` set. Sent once such a mode is on, the command drives the way backwards; no parameter does that. AUTO clears it only with `MIS_RESTART` 1. With the default 0 it goes on in the direction set last.
- `FS_THR_ENABLE` 2 goes on with the mission only when the mode is AUTO at the moment the failsafe acts; in any other mode `FS_ACTION` runs. A receiver with a failsafe of its own puts its stored values on every channel when the link is lost, the mode channel too, and can take the vehicle out of AUTO before that moment. The log then has a MODE record before the one of `FS_ACTION`. What a receiver sends on a lost link is set in the receiver: no pulses, or, on the mode channel, the stored value that selects AUTO.
- With `AVOID_ENABLE` and a proximity sensor (`PRX1_TYPE`) an armed rover backs away from anything nearer than `AVOID_MARGIN`, at up to `AVOID_BACKUP_SPD`, with no stick moved, in every mode that controls the speed. MANUAL does not. A sensor that sees the rover itself or the ground keeps it backing up.
- On a balance bot the throttle stick in MANUAL sets the lean, and nothing holds the speed: it speeds up until the motors have no more to give and it falls, with any tune, and ArduPilot reports `Crash: Disarming`. HOLD asks for no lean, which does not brake it either. ACRO, STEERING and LOITER hold the speed.
