---
name: setup
when: Guided setup with the user: calibration wizards (accelerometer, compass, radio, motors, frame, battery, failsafe and others) and the vehicle profile card (props, battery, weight, span).
tools: wizard_widget, profile_widget
---
# Setup

## Reach

- `wizard_widget` shows a button that opens one wizard. The user runs it with the vehicle in hand; the wizard measures and writes what it found. The turn stops until the user finishes or cancels.
- `profile_widget` shows the vehicle profile card. Nothing is stored until the user saves it.
- `setup_status`, outside this skill, is the Setup tab's verdict per step. The open steps of this vehicle are the steps it does not report as done; a walk through setup starts with those, the ones that block arming or safety first, and a step it reports as done is not a step to do again.
- Which motor is where, its motor test letter and which way it spins, on any multicopter frame, is the docs skill's `frame_layout`.
- The `flow_check` wizard has two steps. Mounting: the user enters the sensor's position from the centre of gravity (`FLOW_POS_X/Y/Z`, and `RNGFND1_POS_X/Y/Z` when the rangefinder is in the same module) and `FLOW_ORIENT_YAW`; these are measured, not calibrated. Check: the user turns the vehicle by hand over a textured surface, and the wizard compares the flow rate with the body rate. It reports per axis the sign, the ratio of flow to body rate (1 is right) and how well they correlate; it shows the sensor's yaw as the least-squares fit over every rocking sample since the start, with its standard error, and offers `FLOW_ORIENT_YAW` from it when the error is 10° or more, or at least 1° and more than twice its standard error, then `FLOW_FXSCALER` / `FLOW_FYSCALER` from the ratio. It is a bench check of orientation and rough scale, not the in-flight calibration.
- The EKF uses the flow sensor's position relative to the IMU (`FLOW_POS_*` minus `INS_POS1_*`) to remove the flow a rotation makes when the sensor is off-centre, and to correct the height above ground on a tilt.

## Out of reach

- Running a calibration without the user: every wizard needs someone to move the vehicle, the sticks, or the transmitter.
- ESC calibration, receiver binding, wiring, and a motor's spin direction: those are done on the hardware or in the ESC's own configurator. The `motors` wizard shows which motor spins and which way; it does not change the direction.

## Facts

- A calibration value comes from a measurement of that vehicle. A typed offset or scale is not a calibration.
- Accelerometer and compass calibrations take effect after a reboot.
- What drives a rover is its output functions: a steering servo `SERVOn_FUNCTION` 26 with a throttle 70; two sides apart, 73 left and 74 right; an omni layout, motors 33 to 36 with `FRAME_TYPE`; a sail, 89 with `SAIL_ENABLE` 1. Without them the pre-arm check says `no motor, sail or scripting outputs defined`; with half of a pair, `check steering and throttle config` or `check skid steering config`.
- A rover's motor that runs backwards is `SERVOn_REVERSED` of its output. `SERVOn_TRIM` is the pulse at which it stands still, and an ESC without reverse cannot drive back whatever the parameters say.
- `CRUISE_THROTTLE` is the throttle at which the rover drives `CRUISE_SPEED`, and the speed loop starts from that pair. ArduPilot measures both with an RC switch whose `RCx_OPTION` is 50 (Learn Cruise Speed), driven in MANUAL.
- A rover's one action for a lost radio and a lost ground station is `FS_ACTION`, `FS_TIMEOUT` seconds after the loss is seen (for the ground station, `FS_GCS_TIMEOUT` seconds pass before that). RTL in it needs a position; without one the rover stops in HOLD.
- `RC3_TRIM` is where a rover stops, and reverse is the stick below it. A radio calibration finished with the throttle stick down can leave it at the low end, and then there is no reverse. With the trim back in the middle, a stick left at the bottom is full reverse from the moment the rover arms.
- A rover whose `FS_THR_ENABLE` goes to 0 while the radio is lost, or was never there, keeps it as lost until a reboot: it arms and changes modes, and no stick moves it.
- An OSD element is three parameters: `OSDn_<NAME>_EN`, `_X` and `_Y`, in character cells from the top left of screen n. Position and visibility take effect at once; `OSD_TYPE` and `SERIALn_PROTOCOL` take effect after a reboot. `setup_status` with section `osd` returns the layout of each screen. The `osd` wizard is the editor where the user moves the elements by hand; a named change, such as hiding the coordinates on screen 2, does not need it.
- `PreArm: Battery N unhealthy`, with nothing after it, means the battery type in `BATT_MONITOR` (`BATTn_MONITOR` for battery n) differs from the type the board started at boot, or no driver started for it. The type takes effect after a reboot. A reason after the battery number, such as a low voltage, comes from the monitor itself.
- ArduPilot's in-flight optical flow calibration starts from an RC switch with `RCx_OPTION = 158`. It takes the flow rate, the body rate and the EKF's predicted line-of-sight rate from the EKF's optical flow fusion, so the EKF must be fusing flow (`EK3_SRC1_VELXY = 5` in the active source set) with a height above ground. It does not use GPS and needs no particular flight mode. It needs roll and pitch rotations of at least 20° each with yaw rotation under 20°, and stops after 120 s. On success it saves `FLOW_FXSCALER` and `FLOW_FYSCALER` and reports `FlowCal: FLOW_FXSCALER=…, FLOW_FYSCALER=…`.
- ArduPilot's optical flow setup requires a downward rangefinder: the height above ground turns the flow rate into a velocity.
- In `OPTICAL_FLOW` from ArduPilot, `flow_rate_x` and `flow_rate_y` are the flow rate, and `flow_comp_m_x` and `flow_comp_m_y` are the flow rate minus the body rate, in rad/s, despite the field name. The body rate there is the AHRS gyro averaged over the sensor's frame. `quality` 0 means the sensor gives no flow: the flow rate is 0 whatever the motion.
- In ArduPilot's convention the sensor's flow rate of a pure rotation has the same sign as the body rate: the SITL flow sensor reads flow rate = body rate when not moving (AP_OpticalFlow_SITL.cpp), and the EKF negates the raw flow before it adds the body rate (AP_NavEKF3_Measurements.cpp). With the right orientation and scale, turning over a textured surface gives flow rate ≈ body rate, so `flow_comp_m` is near 0. In a dataflash log the same holds for `OF.flowX` against `OF.bodyX` and `OF.flowY` against `OF.bodyY`.
- Flow of the opposite sign to the body rate on both axes is the reading of a sensor turned 180° from `FLOW_ORIENT_YAW`. In Loiter or PosHold the EKF then reads a drift as a drift the other way, and the position controller tilts the vehicle away faster and faster. A wrong sign on one axis only is a mirrored sensor, which `FLOW_ORIENT_YAW` cannot correct.
- Large `XKF5.FIX` / `XKF5.FIY` while `OF.flowX` and `OF.flowY` follow `OF.bodyX` and `OF.bodyY` with the same sign are not an orientation error. `XKF5.NI` is 100 × the flow innovation test ratio: above 100 the EKF rejects the flow, and 255 is the cap. An EKF velocity already wrong when flow fusion starts (`XKF1.VN` / `VE` of metres per second on the ground or at takeoff) gives innovations that fail the gate, and the velocity then drifts on the accelerometers alone. Accelerometer clipping (`VIBE.Clip` rising) and vibration above 30 m/s/s (`VIBE.VibeX/Y/Z`) cause such a velocity error.
