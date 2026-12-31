# Setup

**Controller → Setup** is the walk-through before the first flight or drive. The steps follow the frame the heartbeat reported. The assistant can open the wizard that matches the vehicle on the link. See [Assistant](assistant.md) for a session that opened flight modes, read the six positions, and changed the switch channel from a card.

## Copter

1. **Frame.** Pick the picture that matches the frame and save it. The frame class is applied while the vehicle is disarmed.
2. **Motor numbering.** Propellers off. Spin an output and tap the arm that moved. That output becomes that motor, and the outputs are saved together. Then spin each motor and compare it with the arrow. A DShot ESC is reversed in software; a PWM ESC needs two motor wires swapped. Idle throttle and the ESC settings are behind the settings button. The drawing follows the frame on the vehicle: any ArduPilot matrix frame, or Tri.
3. **Radio.** See that the receiver sends, calibrate the stick ends in one sweep, and let the direction check reverse a stick that moves the wrong way.
4. **Level and sensors.** Propellers off. Pick a sensor, match the picture, and start.
5. **Compass.** The offsets on screen are the last calibration. Start runs a new one: turn the vehicle until every compass fills.
6. **Flight modes.** Find the switch channel, then give each position a mode you can fly.
7. **Failsafe.** Choose what the vehicle does when the radio or the battery is lost.
8. **Battery.** Say what measures the pack, then match the voltage to a meter and the current to the mAh a charger puts back. The assistant sets the thresholds and the capacity from the pack you name.
9. **Servos.** Output channel settings. The motor names belong to the motor step.

## Plane

1. **Servo outputs.** Name the four surfaces, and reverse one that moves the wrong way. ESC calibration stays in the wiki, with the propeller removed.
2. **Radio, level, compass, and flight modes.** The same steps as on a copter.
3. **Failsafe.** Radio or battery. The EKF threshold stays in the wiki.
4. **Airspeed.** If there is no airspeed sensor, say so here. The usual default expects a sensor that may not be fitted.
5. **Battery.** The same step as on a copter.

## Rover

1. **Vehicle and drive.** Say what it is (rover, boat or balance bot), how it steers (a steering servo, two sides, or an omni layout), and which output drives what. A sail is on the same step.
2. **Level, compass and battery.** The same steps as on a copter.
3. **Motors & outputs.** Wheels or propeller off the ground. ArduPilot arms the vehicle for the length of a motor test, and refuses it until the radio is calibrated. Run each motor and turn the steering, and reverse the output that goes the wrong way. The type of the ESC, the lowest and highest throttle, and the turning radius are on the same step.
4. **Radio.** The throttle stick is centred: its middle is stop, and its lower half is reverse.
5. **Driving modes.** The switch channel is `MODE_CH`. A mode that needs a position is marked.
6. **Failsafe.** One action answers a lost radio and a lost ground station. The battery has its own. The crash check is here too.

## OSD

**Extras → OSD** sets what the goggles or the monitor draw over the video, on a copter, a plane and a rover. ArduPilot draws this text; ArduLoops only places it.

1. **Display.** Pick the OSD type. For MSP and DisplayPort goggles, also pick the port they are wired to. These settings need a reboot, and the step says so.
2. **Screens.** There are up to four. ArduPilot lists the elements of a screen only while the screen is on, so the editor offers to turn it on and read them.
3. **Editor.** Drag an element, or select it and use the arrow keys. The list shows the elements that this board has, with a switch and a search. The editor names the elements that overlap and those that leave the screen. **Copy this screen to…** repeats the layout on another screen.
4. **Write.** Nothing goes to the board until **Review and write** lists the changes and you confirm them. The app then reads every value back and names the ones the board did not confirm. The vehicle must be disarmed.

The editor draws example values in its own characters. The goggles show their own font. On an analog OSD, an NTSC camera shows nothing below the dashed line.

**General** and **Warnings** hold the shared settings, such as the units and the battery voltage that starts to blink. ArduPilot: [OSD overview](https://ardupilot.org/copter/docs/common-osd-overview.html).

Copter: [First Time Setup](https://ardupilot.org/copter/docs/initial-setup.html). Plane: [First Time Setup](https://ardupilot.org/plane/docs/first-time-setup.html). Rover: [First Drive](https://ardupilot.org/rover/docs/rover-first-drive.html).

**Options → Init**, while the link is up and the vehicle is disarmed, writes the lab stand dump so a blank board can arm. That dump is for the stand. It is the wrong file to take outdoors.
