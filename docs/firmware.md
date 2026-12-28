# Firmware

**Controller → firmware** is the `.apj` images stored on this computer. **Compatible** keeps the ones that match the board on the link. **All local** shows the rest. **Add firmware** imports a file from this computer, up to 16 MB. A comment on an image, and the comment on the controller card, stay on this computer.

## Flash

Propellers off. Leave the vehicle on its telemetry link, and leave the board’s USB port free. No other program should be holding that port.

1. Pick an image and a USB port.
2. **Prepare** checks the live board, saves a parameter backup and the diagnostics, and returns a confirmation phrase. The plan lasts about ten minutes.
3. Read the image, the port, and the backup. Type that phrase and start. The app asks the vehicle to reboot into the ArduPilot serial bootloader, then erases, writes, and checks the write.
4. **Status** is the phase. A verified write means the uploader checked the image. It does not mean the vehicle is ready to fly. Reconnect and check the firmware, the parameters, the sensors, the modes, and prearm.

This path is the ArduPilot serial bootloader. A board that never had ArduPilot goes the way below. An interrupted write is not rolled back. A parameter backup is not restored on its own when the version changes.

## A board with Betaflight or iNav

**Move to ArduPilot** on this page, or in an empty chat, asks the assistant to do this over USB, on a computer. The button only fills in the question; you send it.

1. The assistant reads the board: its name, processor, sensors, and the whole `dump all`. The text is saved on this computer. Nothing on the board changes.
2. It compares the wiring with the ArduPilot boards: processor, motor pins, gyro, serial ports, power pins. A different name does not matter; different motor pins do.
3. It lists the old settings as ArduPilot parameters. Ports, channel order, battery scales and stick rates are converted. PID gains and filters are a starting point for the tuning. What has no equal is listed too.
4. You confirm the flash on a card. The app restarts the board in DFU mode, copies its whole flash to this computer, erases it, writes ArduPilot with its bootloader, and reads it back. The app refuses an image whose wiring differs from the board where it matters.
5. After the restart, connect to the board on its new USB port. Then come the parameters, calibration, and a motor test without propellers.

Windows needs the WinUSB driver for `STM32 BOOTLOADER`; Betaflight Configurator users often have it, and [Zadig](https://zadig.akeo.ie) installs it. When the board does not enter DFU by itself, hold its BOOT button while you plug in the cable.

The saved copy of the old firmware can be written back the same way. For a board ArduPilot does not have, the assistant can draft a board definition (`hwdef.dat`). That is the start of a port, not a firmware.

Building a custom image — the catalog, the feature list, submit, and download — is the firmware tools described in [CLI and Cursor](cli.md). The call-by-call protocol is [FIRMWARE_MCP.md](FIRMWARE_MCP.md). A finished download shows up in this library.
