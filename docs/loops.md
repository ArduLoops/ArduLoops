# Loops

After the heartbeat, copter, plane and rover share one page. The map is on the left. The card you select becomes a scheme at the top right, and the traces for that card sit under it. Drag a gutter to give one pane more room. The layout stays where you left it.

**Pause**, next to the title, freezes the picture. MAVLink keeps running, and the stand keeps about a minute of samples, so a longer plot window already has history when you select it. The window itself is 8, 15, 30, or 60 seconds, under **Options**.

On a narrow screen the sticks, modes, knobs, and the notes on the scheme fold away. The log under them keeps the height it had.

`?frame=plane`, `?frame=copter` or `?frame=rover` opens that shell before a vehicle is linked. The **View** menu in the header does the same for Home, Copter, Plane, and Rover.

Which live fields each card can actually see is listed in [scope-inventory.md](scope-inventory.md). If the wiki and a card disagree, follow the wiki.

## Copter

![Copter stand. The map is on the left, the scheme for the selected card is on the right, and the traces sit under the scheme.](copter-loops.png)

The map is the position controller outside and attitude inside. A dimmed block is one this mode is not closing. **All loops** sits on the map.

The scheme is the card you picked: rate and angle are AC_PID, height and position are PosControl P or PID. One rate block serves roll, pitch, yaw, and height, so the axis buttons switch which one you are looking at. Expand the pane when you want the formula and the extra knobs. Turn on **extend** to see the filters as blocks in the chain, the way AC_PID runs them: FLTT on the target, FLTE on the error, FLTD on D, and on the return the gyro notch (`INS_HNTCH_*`) and then the gyro low-pass (`INS_GYRO_FILTER`). Click a filter to see its response, a sample signal before and after, and the delay it adds at 10 Hz, near where a rate loop crosses over. All of it is computed with the firmware's filter formulas. A tracking notch shows the band its centre moves in. Its knob sits next to the view, also in the small pane.

Traces follow any block this mode closes. Custom Watch can add a live field that has arrived.

Rate is tuned in Stabilize. **Sluggish**, **Stock**, and **Overshoot** on the stand are a feel you can put on the rate loop. They are a starting point on the bench, and they are not a tuning procedure.

The gains you will meet here are `ATC_*` and `PSC_*`.

Wiki: [First Time Setup](https://ardupilot.org/copter/docs/initial-setup.html) · [Tuning Process](https://ardupilot.org/copter/docs/tuning-process-instructions.html)

## Plane

![Plane stand. L1 and TECS are the outer cards. Roll and pitch are separate loops.](plane-loops.png)

The map is L1 and TECS on the outside, then roll and pitch as two separate cards, the yaw damper from AHRS roll, ground steering, and the surfaces: throttle, nose, aileron, elevator, rudder. An empty map draws the path the current mode is flying.

The scheme matches the card. Rate is PID plus feedforward. L1 turns a track into a bank. TECS turns energy into pitch and throttle. Click a TECS block on the expanded scheme to see the extra limits.

Traces follow any block this mode closes. Rate comes from `PID_TUNING`. Angle is `nav_roll` or `nav_pitch` against `ATTITUDE`.

Inner loops are tuned in FBWA. Pitch numbers are independent of roll.

The gains you will meet here are `RLL_*`, `PTCH_*`, `YAW2SRV_*`, `NAVL1_*`, `TECS_*`, and `STEER2SRV_*`.

Wiki: [First Time Setup](https://ardupilot.org/plane/docs/first-time-setup.html) · [Tuning Quickstart](https://ardupilot.org/plane/docs/tuning-quickstart.html) · [Roll, pitch, and yaw](https://ardupilot.org/plane/docs/new-roll-and-pitch-tuning.html) · [TECS](https://ardupilot.org/plane/docs/tecs-total-energy-control-system-for-speed-height-tuning-guide.html) · [L1](https://ardupilot.org/plane/docs/navigation-tuning.html) · [Ground steering](https://ardupilot.org/plane/docs/tuning-ground-steering-for-a-plane.html)

## Rover

![Rover stand. The route and the position controller are the outer cards. Turn rate and speed are the two inner loops.](rover-loops.png)

This page is for everything that runs the Rover firmware: rovers with steered wheels or skid steering, omni platforms, boats, sailboats, and balance bots. A card that the vehicle does not have, such as the balance loop or the sail, is not on the map.

The map is the route, the position controller and the heading on the outside. Turn rate and speed are the two loops inside, and the mixer shares them between the outputs. In `MANUAL` the sticks go straight to the motors, so no card is live there. In `HOLD` the motors stand.

Turn rate is mostly feed-forward: `ATC_STR_RAT_FF` is the steering this vehicle needs for a unit of turn rate. Speed is the same with a pair: `CRUISE_THROTTLE` is the throttle that gives `CRUISE_SPEED`. Both are tuned in `ACRO`, the speed loop first. The controllers of `AUTO` come after them.

The driving stick on the page works in SITL as the transmitter does: the middle of the throttle is stop, and below it is reverse.

The gains you will meet here are `ATC_STR_*`, `ATC_SPEED_*`, `CRUISE_*`, `PSC_*`, `WP_*`, and `MOT_*`.

Wiki: [Rover setup](https://ardupilot.org/rover/docs/rover-code-configuration.html) · [Tuning process](https://ardupilot.org/rover/docs/rover-tuning-process.html) · [Turn rate](https://ardupilot.org/rover/docs/rover-tuning-steering-rate.html) · [Speed](https://ardupilot.org/rover/docs/rover-tuning-throttle-and-speed.html) · [Navigation](https://ardupilot.org/rover/docs/rover-tuning-navigation.html)
