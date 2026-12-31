---
name: firmware
when: ArduPilot firmware images and the boards they run on: which flight controllers ArduPilot supports and how they are wired, moving a board from Betaflight or iNav to ArduPilot with its settings, the official catalog, custom builds with chosen features, images downloaded on this computer, and flashing a board over USB.
tools: board_catalog, board_migration, firmware_catalog, firmware_build, firmware_library, firmware_flash
---
# Firmware, boards and custom builds

## Reach

- `board_catalog` — every flight controller in the ArduPilot source, and one of them at a chosen version or branch.
- `board_migration` — a USB board that runs Betaflight or iNav: its identity, its whole configuration, the ArduPilot boards with the same wiring, its settings as parameters, and a first hwdef for a board ArduPilot does not have. It reads the board and writes only files on this computer.
- `firmware_catalog` — custom.ardupilot.org: vehicles, versions, boards, features, and the standard images.
- `firmware_build` — a custom build on the official build service. `plan` starts from catalog defaults or a given `features` list and applies `enable` and `disable`. `submit` queues it; its result is the finished state. `download` stores the image on this computer and does not flash it.
- `firmware_library` — images on this computer for the linked controller's board (`other_boards` counts the ones left out), the `running` image and its features, and `controller.comment`.
- `firmware_flash` — writes an image over USB: through the ArduPilot bootloader of a linked, disarmed vehicle, or through DFU for a board that has no ArduPilot bootloader. Its result comes after the upload ends: `written_verified` or `failed`.
- An id is one a tool returned in this conversation.
- Parameters are written with `set_param` once the board runs ArduPilot and is linked.
- The page of the board's maker or seller, with its pinout and revision, is read by the docs skill's `web_fetch`; `web_search`, when it is in this conversation, finds what the maker states without the address.

## Out of reach

- Flashing over telemetry, CAN, or a network: only USB. DFU needs a computer, not a phone.
- Building on this computer, a feature the catalog does not list for that board, or a board that is not in the catalog.
- Installing the Windows driver for DFU, and pressing the BOOT button.

## Facts

- When `running.features` is present, a new plan can start from it and change only what was asked. When `running` is absent, the features on the board are unknown.
- `firmware_catalog` gives boards as build targets, with versions and files; `board_catalog` holds their hardware. The names are the same.
- Of a board's standard files, `.apj` goes through the ArduPilot bootloader. `_with_bl.hex` also carries the bootloader, for the first flash in DFU. After that first flash the board takes `.apj` like any other.
- A finished flash is not a flight test. Parameters stay across a flash of the same vehicle type; a DFU flash erases the whole chip, stored parameters included.

## A board from Betaflight or iNav

- The two projects name the same board differently, and a similar name can be another revision. `compare` without a `board` finds the match by its pins.
- DFU shows only the chip. An image for another board on the same chip is written without an error, and then drives motor and power pins that do something else there. A dump read before the flash is what makes the check possible; in DFU mode it is too late to read one.
- When no ArduPilot board uses the processor, the board cannot run ArduPilot, whatever its pins are.
- A seller's page says what a model has; the dump says what the old firmware found on this board.
- The old firmware goes back in two ways: the saved copy of the flash from the DFU plan, listed in `saved_firmware` of `devices`, or the old firmware's own image and the saved dump text.
- The dump holds neither the propeller size nor the cells of the battery; the user knows both, and the battery stays unplugged for the read and the flash. The gains and the gyro filter rest on the first, the battery limits on the second. Without the cells the low-battery limit stays at ArduPilot's default, far too low for a battery of many cells, so no warning comes. Both are asked for in the first reply about the move, together, and a profile that holds them answers for the user.
- A setting that changes how the vehicle flies is a starting value until a log confirms it.
- Transferred gains are first tried in a hover of 10 to 20 seconds in Stabilize, and the motors are felt after landing. Hot motors or a buzz are the loop oscillating, and P, I and D of roll and pitch at half are ArduPilot's own remedy. The reply that ends the transfer says this beside the bench checks.
- Gains, filters and the motor idle that `settings` marks `changed` are the user's own tuning, and they carry over as starting values unless the user says otherwise. With `changed` false they are the old firmware's defaults, which the user never touched: the roll and pitch gains and filters still go over, because ArduPilot's defaults do not fit small propellers, and the rest stays at ArduPilot's own values. When the request does not say whether the tuning goes over, that is the user's choice to make: the reply asks, and names what was changed.
- A request to transfer the tuning covers every value in `settings` and fits one card with the rest. The gyro filter and the roll and pitch gains belong together: one without the other can oscillate, which overheats motors. Only an entry with a null value waits for the user's answer, and it does not hold back the others.
- After the flash the board is on a new USB port and holds default parameters. `settings` for the same `read_id`, asked while that board is linked, leaves out what it already has and what its firmware lacks. `read_id` stays valid.
- Some parameters appear only after another one is set and the board has restarted, and the serial ports and the output protocol take effect at a restart.
- The dump holds no accelerometer or radio calibration that ArduPilot can use. Motor order, stick directions, the horizon and the failsafe follow other conventions there, and show on the bench without propellers.
- An `hwdef_draft` is text for a new port. A wrong gyro rotation in it flips the vehicle at takeoff, and a wrong crystal or power pin can leave the board dark.
