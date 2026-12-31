# Missions

**Mission** draws a route on the live position and uploads it to the vehicle.

Click the map to add a waypoint. Set the altitude in metres: 2 to 120 on a copter, 2 to 400 on a plane. A rover has no altitudes, so its editor shows none. **End with RTL** finishes at home. Clear it and the route ends in a loiter. **Loiter here**, **North leg**, and **Square** drop a preset around where you are. **Upload mission** writes the plan. **AUTO** starts it. **RTL** sends the vehicle home. **Erase mission** clears the plan on the vehicle.

Right-click the map or a waypoint, or hold a finger on it, to open the menu. It has three parts.

- **Vehicle**: **Fly here**, **Stay where it is now**, and **Change altitude** work in `GUIDED`; altitudes are metres above home. **Take off** shows for a copter on the ground; it needs an armed vehicle. **Change speed** and **Turn the nose here** work in `GUIDED` and `AUTO`. With a gimbal set up, the nose item points the camera. **Take a photo** shows when a camera is set up. **Set home here** moves the place `RTL` returns to; the home height stays the same.
- **Mission**: add a point of any type, insert one into the route, or remove all points. On a waypoint: change its altitude or type, remove it, or fly the mission from it. The last one needs the plan on the vehicle.
- **Map**: measure a distance, copy the coordinates, go to coordinates, centre on the vehicle, clear the track.

A purple mark shows the `GUIDED` target. When the vehicle refuses, the menu shows its reason. A plane takes off in `TAKEOFF` or `AUTO` first.

The map marks the board, the GPS fix, the true position when the simulator has one, and home. **Fit map** frames whatever of those you have. Until a position arrives, the map says so.

On a plane, **Show L1 track** draws the look-ahead: the L1 circle, Nu, and the cross-track error. The picture uses `NAVL1_PERIOD`, `NAVL1_DAMPING`, `WP_RADIUS`, and cruise speed.

On a rover the menu says **Drive here** and **Drive the mission from here**. `GUIDED` drives straight to the place and stops there; it does not know what is in the way. A rover needs no takeoff item, and `AUTO` starts the mission as soon as the vehicle is armed. When the route ends without RTL, `MIS_DONE_BEHAVE` says what comes next: the default is to stop.
