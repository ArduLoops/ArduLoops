---
name: sitl
when: This app's simulator (ArduPilot SITL) for a copter, plane, QuadPlane, rover, boat or balance bot: start, restart with other physics, a custom frame (mass, motor positions, motor directions) or plane aerodynamics, and stop.
tools: sitl_status, sitl_start, sitl_stop
---
# Simulator

## Reach

- `sitl_start` — arducopter, arduplane (QuadPlane included) or ardurover (boats and the balance bot included) with one physics model, optional plane options, and an optional model file. The app links to it once it runs.
- `sitl_status` — the run that is up now, its `model_json`, and, for a given `model`, the keys its model file reads with units and ArduPilot's value when left out.
- `sitl_stop` — stops it; the link drops.
- Once linked, the flight, live, mission and scripts skills work on the simulator as on a vehicle.
- What the autopilot's mixer does on the motor positions of a model file is the docs skill's `frame_layout`.

## Out of reach

- Helicopter, sub and blimp physics: no model here.
- Starting while a real vehicle is linked: `sitl_start` refuses, because the link would move to the simulator.
- Sensors, wind, and failures beyond what the SIM_ parameters set.

## Facts

- The physics is what the simulator computes: the frame, where each motor sits and which way it turns, the mass, the plane's coefficients. The firmware's mixer and parameters are what the autopilot commands. A model file with a motor out of place and FRAME_CLASS, FRAME_TYPE or a Lua matrix on the vehicle can disagree; that disagreement is what such a test measures.
- A model file changes the physics only from the start it went with. Motor positions, motor directions and plane coefficients change only with another start. So do the frame scalars in ArduPilot 4.7; from 4.8 the SIM_FRM_ parameters change them while it runs.
- The rover models are kinematic: a top speed, a turning circle or a rate, no ground, slope or load. What is tuned on them holds for that model; a sailboat moves by `SIM_WIND_SPD` and `SIM_WIND_DIR`.
- A rover model has no model file: its physics comes from its name and the SIM_ parameters.
- A fresh EEPROM (`wipe`, or a first start) takes the parameters the physics needs; a stored value stays.
- `wipe` erases the parameters once, at that start. A reboot of the simulator keeps the stored parameters and the physics it was started with, as a board keeps its own; so does a later start without `wipe`.
- Parameters marked RebootRequired, `BATT_MONITOR` among them, take effect at the simulator's next boot, as on a board. A simulated battery is `BATT_MONITOR` 4, at `SIM_BATT_VOLTAGE`; 0 is no monitor.
- A simulator run is not a flight of the real airframe. Its result holds for the physics it ran, which the reply names.
