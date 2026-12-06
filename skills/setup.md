---
name: setup
when: Guided setup with the user: calibration wizards (accelerometer, compass, radio, motors, frame, battery, failsafe and others) and the vehicle profile card (props, battery, weight, span).
tools: wizard_widget, profile_widget
---
# Setup

## Reach

- `wizard_widget` shows a button that opens one wizard. The user runs it with the vehicle in hand; the wizard measures and writes what it found. The turn stops until the user finishes or cancels.
- `profile_widget` shows the vehicle profile card. Nothing is stored until the user saves it.
- `setup_status`, outside this skill, is the Setup tab's verdict per step.
- Which motor is where and which way it spins on the vehicle's frame is the docs skill's `frame_layout`.
- The `flow_check` wizard has two steps. Mounting: the user enters the sensor's position from the centre of gravity (`FLOW_POS_X/Y/Z`, and `RNGFND1_POS_X/Y/Z` when the rangefinder is in the same module) and `FLOW_ORIENT_YAW`; these are measured, not calibrated. Check: the user turns the vehicle by hand over a textured surface, and the wizard compares the flow rate with the body rate. It reports per axis the sign, the ratio of −flow to body rate (1 is right) and how well they correlate; it offers `FLOW_ORIENT_YAW` from the measured yaw error, then `FLOW_FXSCALER` / `FLOW_FYSCALER` from the ratio. It is a bench check of orientation and rough scale, not the in-flight calibration.
- The EKF uses the flow sensor's position relative to the IMU (`FLOW_POS_*` minus `INS_POS1_*`) to remove the flow a rotation makes when the sensor is off-centre, and to correct the height above ground on a tilt.

## Out of reach

- Running a calibration without the user: every wizard needs someone to move the vehicle, the sticks, or the transmitter.
- ESC calibration, receiver binding, wiring, and a motor's spin direction: those are done on the hardware or in the ESC's own configurator. The `motors` wizard shows which motor spins and which way; it does not change the direction.

## Facts

- A calibration value comes from a measurement of that vehicle. A typed offset or scale is not a calibration.
- Accelerometer and compass calibrations take effect after a reboot.
- `PreArm: Battery N unhealthy`, with nothing after it, means the battery type in `BATT_MONITOR` (`BATTn_MONITOR` for battery n) differs from the type the board started at boot, or no driver started for it. The type takes effect after a reboot. A reason after the battery number, such as a low voltage, comes from the monitor itself.
- ArduPilot's in-flight optical flow calibration starts from an RC switch with `RCx_OPTION = 158`. It takes the flow rate, the body rate and the EKF's predicted line-of-sight rate from the EKF's optical flow fusion, so the EKF must be fusing flow (`EK3_SRC1_VELXY = 5` in the active source set) with a height above ground. It does not use GPS and needs no particular flight mode. It needs roll and pitch rotations of at least 20° each with yaw rotation under 20°, and stops after 120 s. On success it saves `FLOW_FXSCALER` and `FLOW_FYSCALER` and reports `FlowCal: FLOW_FXSCALER=…, FLOW_FYSCALER=…`.
- ArduPilot's optical flow setup requires a downward rangefinder: the height above ground turns the flow rate into a velocity.
- In `OPTICAL_FLOW` from ArduPilot, `flow_comp_m_x` and `flow_comp_m_y` are the flow rate minus the body rate, in rad/s, despite the field name. The body rate there is the AHRS gyro, the same as `ATTITUDE.rollspeed` and `pitchspeed`.
- In ArduPilot's convention a pure rotation gives a flow rate of the opposite sign to the body rate: the EKF fuses flow rate plus body rate, and the flow calibrator minimises body rate + flow rate × scale − predicted line-of-sight rate. With the right orientation and scale, turning over a textured surface gives flow rate = −body rate, so `flow_comp_m` is about −2 × body rate.
