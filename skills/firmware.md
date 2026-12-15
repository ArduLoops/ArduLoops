---
name: firmware
when: ArduPilot firmware images: the official catalog, custom builds with chosen features, images downloaded on this computer, and flashing a board over USB.
tools: firmware_catalog, firmware_build, firmware_library, firmware_flash
---
# Firmware and custom builds

## Reach

- `firmware_catalog` — custom.ardupilot.org: vehicles, versions, boards, features, and the standard images.
- `firmware_build` — a custom build on the official build service. `plan` starts from catalog defaults or a given `features` list and applies `enable` and `disable`. `submit` queues it; its result is the finished state. `download` stores the image on this computer and does not flash it.
- `firmware_library` — images on this computer for the linked controller's board (`other_boards` counts the ones left out), the `running` image and its features, and `controller.comment`.
- `firmware_flash` — writes a downloaded image over USB. `start_bootloader` needs the exact phrase from `prepare` and a linked, disarmed vehicle; with safe mode off it waits for the user's card. Its result comes after the upload ends: `written_verified` or `failed`.
- An id is one a tool returned in this conversation.

## Out of reach

- Flashing over telemetry, CAN, or a network: only USB.
- Building on this computer, or a feature the catalog does not list for that board.
- A board in DFU with no ArduPilot bootloader: the flasher speaks to the ArduPilot bootloader only.

## Facts

- When `running.features` is present, a new plan can start from it and change only what was asked. When `running` is absent, the features on the board are unknown.
- The catalog gives boards as firmware targets, with versions and files; it holds no hardware of a board. The processor and flash size are in the board's hwdef (docs skill).
- Of a board's standard files, `.apj` is the one `firmware_flash` writes through the ArduPilot bootloader. `_with_bl.hex` also carries the bootloader, for a board flashed in DFU by other tools.
- A finished flash is not a flight test. Parameters stay across a flash of the same vehicle type.
