---
name: scripts
when: Lua scripts on the vehicle's SD card: list, read, write, delete, and restart the scripting engine.
tools: script_list, script_read, script_write, script_delete, script_restart
---
# Scripts

## Reach

- `script_list` — the scripts directory on the vehicle, `enabled` (`SCR_ENABLE`), and `compiled` (Lua in this firmware).
- `script_read`, `script_write`, `script_delete` — one `.lua` file there. A write replaces the whole file.
- `script_restart` — the engine reads the directory again; a changed script runs from then.
- Messages a script sends with `gcs:send_text` arrive in `recent_status`.
- Factors for a scripted motor matrix (`MotorsMatrix:add_motor_raw`) on real motor positions come from the docs skill's `frame_layout`.

## Out of reach

- Running or checking Lua on this computer: a script is tried only on the vehicle or the simulator.
- Files outside the scripts directory.

## Facts

- When `enabled` is false, nothing runs until `SCR_ENABLE` is 1 and the vehicle reboots; the engine starts at boot. When `compiled` is false, this firmware has no Lua.
- The Lua functions the firmware binds, with their arguments and returns, are in `libraries/AP_Scripting/docs/docs.lua`; `source_browser` with that file in `cat` and a `grep` finds one. Examples are in `libraries/AP_Scripting/examples/` and `libraries/AP_Scripting/applets/`.
- A script error stops that script and shows in `recent_status` as `Lua:` text.
- On Copter, `rc:has_valid_input()` is false only while the radio failsafe is on, and a lost RC signal starts that failsafe only when `FS_THR_ENABLE` is not 0 (`ArduCopter/RC_Channel_Copter.cpp`, `ArduCopter/radio.cpp`). With `FS_THR_ENABLE` 0 it stays true after the signal is gone.
