### What's new in 2.13.0

You can now see the board's hardware and files, a wizard sets up optical flow, and the assistant shows how flashing goes.

- **Hardware** — every sensor on the board with its state, I2C lidars included, and the board's flash map: how much the firmware takes and how much is left.
- **Optical flow check** — a bench wizard: sensor position and rotation, a direction and scale check against the gyro, and ready values in one click. For in-flight calibration you can now assign an RC channel to Optflow Calibration.
- **Files** — the board's files: SD card, @SYS, parameters and mission. A crash dump after a firmware fault is decoded: the fault type and where it happened.
- **Flashing with the assistant** — a card shows the stage and percent, and the assistant waits until flashing ends. The library shows only firmware for your board.
- **SITL physics** — change your frame and physics model before launch, and start recent runs in one click.
- **Rate an answer** — 👍 or 👎 under an assistant answer sends that chat to the developers, not linked to your account.
