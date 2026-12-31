---
name: mission
when: The vehicle's mission: read the stored items, and add, change, or remove waypoints and commands.
tools: mission_read, mission_edit
---
# Mission

## Reach

- `mission_read` is the mission stored on the board, the one that flies.
- `mission_edit` changes that mission on the board and needs a linked, disarmed vehicle.
- The Mission tab's plan, when the user is on that tab, arrives with the screen as `draft`. It is the editor's copy and can differ from the board until the user uploads it.

## Out of reach

- Geofence and rally points: no tool reads or writes them.
- The Mission tab's editor: no tool writes into it. After an upload the tab loads the board's mission.
- Flying the mission: AUTO and arming are the flight skill's `set_mode` and `arm`.

## Facts

- ArduCopter flies a mission from the ground only when it begins with a takeoff item.
- Rover has no takeoff, landing or spline item, and does not use altitudes. A `waypoint` hold time (`p1`) is a stop at the point. `loiter_time` and `loiter` stop and wait there, and a boat keeps its place; `loiter_turns` drives a circle. `set_reverse` turns the driving direction for the items after it. `speed` holds until the next one, except on the way home: an `rtl` item drives at `RTL_SPEED`, or at `WP_SPEED` when that is 0.
- Rover does at the end of a mission what `MIS_DONE_BEHAVE` says: 0, the default, is Hold.
- How far a rover cuts or overshoots a corner comes from `WP_RADIUS`, `TURN_RADIUS` and `ATC_TURN_MAX_G`; with `WP_PIVOT_ANGLE` above 0 a skid-steered one stops and turns on the spot at sharper corners.
- An altitude above terrain needs terrain data on the vehicle.
- A command a vehicle type does not run does nothing there (Rover reports `Skipping invalid cmd`), and `mission_edit` refuses it.
