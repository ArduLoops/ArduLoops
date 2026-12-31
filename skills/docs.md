---
name: docs
when: Reading ArduPilot documentation by topic, the ArduPilot source code, and a web page by its address; the motor layout of a multicopter frame (motor numbers, sides, spin, mixer factors) and what its mixer does on real arm lengths or a custom layout; flying or arming without GPS, and a GPS that is jammed or spoofed.
tools: ardupilot_doc, source_browser, web_fetch, frame_layout
---
# Documentation and source

## Reach

- `ardupilot_doc` — the official docs for the vehicle type, found by page title. It takes a short topic, such as the flight mode from `vehicle_state`, not a URL or a source path. A miss lists the closest titles.
- `source_browser` — the ArduPilot source at the release the vehicle on the link runs, or the latest stable release with no vehicle: `find`, `ls`, `cat`, and `grep` on that tree, with the code around each match when `context` is given.
- `web_fetch` — one public page by its address. An address from memory is often no longer there.
- `web_search`, a tool of ArduLoops Cloud, when it is in this conversation — a fact from the web without an address, with the links it came from: a maker's figure, other software, a forum thread.
- `frame_layout` — ArduPilot's motor table of a built-in frame at the same tag, and computed results on real positions: the coupling between axes, hover thrust, and decoupled factors with their Lua lines.

## Out of reach

- The source of a custom or development build on the board: the release tag or the master branch stands in for it.
- Docs of another firmware version, and pages behind a login.

## Facts

- A board's hardware definition is `libraries/AP_HAL_ChibiOS/hwdef/<board>/hwdef.dat` (and `hwdef-bl.dat` for its bootloader), the folder named as the firmware target, such as `MatekH743`: pins, ADC inputs with their voltage and current scales, UART order, where logs are stored (an SD card, or a `DATAFLASH` flash chip, which leaves the SD card unused), default parameters, the processor (`MCU`) and the flash size (`FLASH_SIZE_KB`), in that file or one it includes. A `*` glob of `hwdef/` with part of the name finds the folder.
- Lua scripts in the source are `libraries/AP_Scripting/applets/` (ready-made scripts with their `.md` documentation) and `libraries/AP_Scripting/examples/`.
- The docs are not versioned. The source is one release tag. Neither is a measurement of this vehicle. A doc page can be older than the code: where a page and the source read in this conversation differ, the source is what that tag's firmware does. A default or a limit a page states, such as a speed or an arming threshold, can be from an older release, and the source gives the check. The docs give the method, the approach and the explanation, not a parameter's name, unit, range or default on this firmware (see Evidence in the base instructions).
- A fixed-wing whose EKF3 has no horizontal position or velocity source runs on DCM: Plane falls back to it, and the pre-arm `AHRS: not using configured AHRS type` is the active estimator (DCM) against the configured one (`AHRS_EKF_TYPE` 3). `AHRS_EKF_TYPE` 0 makes DCM the configured estimator. An EKF3 source set to none gives EKF3 no position, so it does not end the fallback. DCM flies the attitude modes; a mode that needs a position does not work on it.
- GPS velocity enters the attitude estimate, not only the position: EKF3 fuses it while the GPS is its position source, and DCM corrects its accelerometer reference with it (on a Copter only while armed). A jammed or spoofed GPS that reports a false velocity can therefore tilt the horizon of a vehicle that stands still, and `Roll/Pitch inconsistent` compares those estimates (`AP_AHRS.cpp`). Closing off the GPS removes that input; turning the check off leaves the tilt.
- `RCx_OPTION` 65 (GPS Disable) with the switch high makes every GPS read as no fix, for EKF3 and DCM alike (`AP_GPS.h`). The position is also read when the RC starts, so a vehicle powered on with the switch high starts without GPS once its receiver delivers the channel; before that the GPS is in use. The switch returns GPS without a parameter write or a reboot. The function and the `EK3_SRC*` parameters are shared by all vehicle types; the vehicle type changes only what still flies without a position.
- `EK3_SRC1_POSXY` 0, `EK3_SRC1_VELXY` 0, `EK3_SRC1_VELZ` 0, `EK3_SRC1_POSZ` 1 and `EK3_SRC1_YAW` 1 are the permanent form: EKF3 flies on the IMU, barometer and compass. They act on that source set only; DCM still reads the GPS. The same values in `EK3_SRC2_*` with `RCx_OPTION` 90 (EKF source set, middle position) give a set to switch to.
- A Copter without a horizontal position source arms and flies in the modes that need no position, such as Stabilize and AltHold. Loiter, Auto and RTL are refused, a failsafe set to RTL becomes Land, which drifts with the wind, and a circle or polygon fence blocks arming. An estimate that is already tilted is not reset by closing off the GPS: it is usable once the horizon matches the vehicle's real attitude and the pre-arm message is gone, and a restart at rest with the GPS already closed off starts it anew.
- PosHold holds the place only while the roll and pitch sticks read zero, within `RCn_DZ` of `RCn_TRIM`. A stick that rests outside that is a commanded lean, as in AltHold, and the position hold does not start. Loiter makes a small speed of the same offset. A copter that slides in PosHold and stands in Loiter therefore has a stick centre that reads off, not a wrong GPS, compass or level: the channel with the stick released against `RCn_TRIM` shows it, and the transmitter's trims and the radio calibration set it. (ArduCopter/mode_poshold.cpp)
- `INS_GYR_CAL` 0 skips the gyro calibration at start and keeps the saved offsets, which suits a start on a moving platform. It does not act on the GPS or on its effect on the attitude, and saved offsets that no longer fit the temperature are a drift of their own.
- One serial port carries the RC input: with `SERIALn_PROTOCOL` 23 (RCIN) on two ports, the lower-numbered one is used and the other is refused as a duplicate. A board's hwdef sets which port has RCIN by default.
- An `[image: …]` line in a doc page is a picture, such as a wiring or motor-order diagram, named by its caption. What the picture shows is not in the page text.
- The motor-order pictures of a doc page are the motor tables of `AP_MotorsMatrix.cpp`. `frame_layout` gives the table of a frame named by its class and type, such as `QUAD` and `X`, with or without a linked vehicle.

## How to read

- Reads that do not depend on each other go in one response. That batch holds the reads the question needs, not every file a listing or a search named.
- A file whose folder is not known is found by `find` with part of its name, such as a class name: a guessed path is often not in the tree.
- A `grep` with `context` over an `ls` folder finds a function and the code around it in one call. Reading a long file in slices to find a name costs one call per slice.
- Each library's `LogStructure.h` defines its DataFlash log messages, with their names and fields, such as `XKF1`–`XKF5` of EKF3, `RCOU` and `POWR`.
- A board that resets for any reason other than the watchdog leaves no record: its log ends. After a watchdog reset the board sends a `WDG:` text at the next boot (`AP_Vehicle.cpp`).
- A board's pins, ADC scales, UART order and log storage are in its `hwdef.dat`: one `ls` and one `cat`. A vendor's web page adds what the hwdef and the docs do not hold.
- A vehicle that does not do what it was told, such as not arming or not climbing, is first what the vehicle returns: its status text, its parameters, and its state. The source explains a check only after a returned line names it.

## Reading the source

- A statement about what the firmware does holds when lines read in this conversation show it, and the reply names that file. What no read line shows is unknown, and the reply says it is unknown. A condition the read lines already settle, such as which way a motor spins, is stated as read, not as "if".
- A comment beside the code is part of what was read. It names cases the code covers, such as a frame type made for a given geometry.
- A function name or a parameter name says what the code is about, not what it computes. What it computes is in its body.

## Motor tables in AP_MotorsMatrix.cpp

- `setup_<class>_matrix` holds one `case` per FRAME_TYPE of that FRAME_CLASS.
- In a `MotorDef` or `MotorDefRaw` array the row order is the motor number: the first row is motor 1 (output function Motor1), the second motor 2, and so on.
- A `MotorDef` row is {angle, yaw factor, test order}. The angle is in degrees from the nose, clockwise seen from above: 90 is the right side, -90 the left, 180 the tail. `AP_MOTORS_MATRIX_YAW_FACTOR_CW` (-1) and `_CCW` (1) are the propeller's spin. The test order is the motor's place in the motor test sequence, which can differ from its number.
- `add_motor` turns an angle into a roll factor cos(angle + 90°) and a pitch factor cos(angle): every motor is taken at the same distance from the centre. A `MotorDefRaw` row, and `add_motor_raw` in Lua, gives roll, pitch and yaw factors directly. `normalise_rpy_factors` scales each axis so its largest factor is 0.5.
- A yaw command raises thrust on the motors of one spin and lowers it on the other. It adds no roll moment only when the sum of yaw factor × lateral position (y, right positive) over the real motor positions is zero, and no pitch moment only when the same sum over forward position (x) is zero. Equal yaw factors on arms of different length leave that sum non-zero.
