---
name: docs
when: Reading ArduPilot documentation by topic, the ArduPilot source code, and a web page by its address; the motor layout of a multicopter frame (motor numbers, sides, spin, mixer factors) and what its mixer does on real arm lengths or a custom layout.
tools: ardupilot_doc, firmware_source_read, web_fetch, frame_layout
---
# Documentation and source

## Reach

- `ardupilot_doc` — the official docs for the vehicle type, found by page title. It takes a short topic, such as the flight mode from `vehicle_state`, not a URL or a source path. A miss lists the closest titles.
- `firmware_source_read` — the ArduPilot source at the release the vehicle on the link runs, or the latest stable release with no vehicle: a file listing, a line range, or the lines that match a `pattern`, with the code around each match when `context` is given.
- `web_fetch` — one public page by its address.
- `frame_layout` — ArduPilot's motor table of a built-in frame at the same tag, and computed results on real positions: the coupling between axes, hover thrust, and decoupled factors with their Lua lines.

## Out of reach

- The source of a custom or development build on the board: the release tag or the master branch stands in for it.
- Docs of another firmware version, and pages behind a login.

## Facts

- A board's hardware definition is `libraries/AP_HAL_ChibiOS/hwdef/<board>/hwdef.dat` (and `hwdef-bl.dat` for its bootloader), the folder named as the firmware target, such as `MatekH743`: pins, ADC inputs with their voltage and current scales, UART order, where logs are stored (an SD card, or a `DATAFLASH` flash chip, which leaves the SD card unused), default parameters. A `*` glob of `hwdef/` with part of the name finds the folder.
- Lua scripts in the source are `libraries/AP_Scripting/applets/` (ready-made scripts with their `.md` documentation) and `libraries/AP_Scripting/examples/`.
- The docs are not versioned. The source is one release tag. Neither is a measurement of this vehicle. A doc page can be older than the code: where a page and the source read in this conversation differ, the source is what that tag's firmware does.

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
