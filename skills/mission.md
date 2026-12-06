---
name: mission
when: The vehicle's mission: read the stored items, and add, change, or remove waypoints and commands.
tools: mission_read, mission_edit
---
# Mission

## Reach

- `mission_read` is the mission stored on the board, the one that flies.
- `mission_edit` changes that mission on the board. Every change waits for the user's card, safe mode included, and needs a linked, disarmed vehicle.
- The Mission tab's plan, when the user is on that tab, arrives with the screen as `draft`. It is the editor's copy and can differ from the board until the user uploads it.

## Out of reach

- Geofence and rally points: no tool reads or writes them.
- The Mission tab's editor: no tool writes into it. After an approved upload the tab loads the board's mission.
- Flying the mission: AUTO and arming are the flight skill's `set_mode` and `arm`.

## Facts

- ArduCopter flies a mission from the ground only when it begins with a takeoff item.
- An altitude above terrain needs terrain data on the vehicle.
- A command only one vehicle type runs does nothing on the others, and `mission_edit` refuses it there.
