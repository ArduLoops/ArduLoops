# SITL

**SITL** in the header opens a rail on the left. Pick a copter or a plane and press **Start**. The app then links `tcpout:127.0.0.1:5770`.

![SITL rail. Choose copter or plane, then Start. Home and speed-up sit under that.](sitl.png)

The buttons under the vehicle pick the physics: Quad +, X, BF X, Hexa +, Hexa X, or Octa + for a copter; conventional, flying wing, or V-tail for a plane. The physics is fixed at **Start**. Parameters do not change it. A fresh EEPROM gets the matching FRAME_CLASS and FRAME_TYPE, or the matching surface outputs, and **Init** writes them over the stand dump. When the saved frame or surfaces differ from the physics, the Frame or Airframe step says so.

The collapsed **Physics** section lists every copter frame and plane model the pinned ArduPilot tree has, heli and rover aside. A plane model can add launch and airframe options, such as a catapult or a heavy airframe. The section holds the JSON model file the physics reads at **Start**. For a copter, mass and diagonal come first, then a top view of the frame: each motor at its place, cyan for counter-clockwise and amber for clockwise. Clicking a motor opens its turn, place and thrust direction. The other frame values are grouped (battery, hover point, motors and ESC, drag and inertia). For a plane the aerodynamic coefficients are grouped by the force or moment they make. An empty field keeps ArduPilot's value, shown grey; a changed field is highlighted and its × sets it back. Each group and the footer count the changes, and **Reset all** clears them. A frame value becomes the default of its `SIM_FRM_` parameter, so a stored `SIM_FRM_` value wins until **wipe**. **Import** and **Export** read and write the same JSON as `-M model:file.json`. The model file changes the simulated airframe only; the firmware mixer still follows FRAME_CLASS, FRAME_TYPE or a scripted mixer. The list and the keys come from `src/lib/sitlCatalog.json`, built by `node scripts/gen-sitl-catalog.mjs ../ardupilot`.

**All SIM_ parameters**, at the bottom of the rail, lists and edits every `SIM_` parameter of the running vehicle.

The assistant has the same controls as SITL tools: it reads the status and the model-file keys, starts a model with options and a model file, and stops it. It refuses to start SITL while linked to a vehicle that is not a simulator.

What **Start** launches depends on the machine:

| OS | What runs |
| --- | --- |
| Windows | The Mission Planner SITL build, downloaded the first time |
| Linux x86_64 | `arducopter` or `arduplane`, downloaded the first time |
| Linux on ARM | ArduPilot SITL built as WebAssembly, in a hidden window of the app |
| macOS | The SITL binaries packed into the release (`Copter-4.7.0`, in `src-tauri/sitl/macos`) |
| Android arm64 | `arducopter` or `arduplane` built with the Android NDK, packed into the APK (`src-tauri/sitl/android`) |

Where a native build exists, the **WASM** switch next to **wipe** starts the WebAssembly build instead. The Android WebView gives no SharedArrayBuffer, so Android runs only the native build.

The macOS and Android binaries are committed, and the release copies them into the app. To build them again, run `scripts/build-sitl-macos.sh <target>` on a Mac, or `bash scripts/build-sitl-android.sh` on Linux or in WSL (the same ArduPilot commit as the WebAssembly build).

On a phone the simulation rail opens over the screen from the header's SITL button; a tap beside it closes it. **Start copter SITL** and **Start plane SITL** are also on the home page.

### WebAssembly SITL

The app includes `arducopter` and `arduplane` built with `--board wasm` from ArduPilot master (`public/sitl`, about 1.5 MB each when compressed). The commit is `sitl_wasm` in `scripts/check-upstream.mjs`. To build them again on Linux or in WSL, change that commit and run `bash scripts/build-sitl-wasm.sh`.

The firmware runs in the app's WebView. The app makes it look like native SITL: SERIAL0 on TCP `127.0.0.1:5770` (this app), SERIAL1 on TCP 5760 (another ground station), and SERIAL2 to UDP `127.0.0.1:14550`. The WebView must give SharedArrayBuffer to a cross-origin isolated page. If it does not, **Start** shows that error.

Parameters stay from one start to the next. The app keeps the firmware's `eeprom.bin` as `eeprom-wasm.bin` in the SITL folder of each vehicle, apart from the native build's `eeprom.bin`. **wipe** deletes it before the start.

On Linux the app sets `JSC_useSharedArrayBuffer=1`. Without it, WebKitGTK gives no SharedArrayBuffer.

- `ARDULOOPS_SITL=wasm` turns the **WASM** switch on by default. `ARDULOOPS_SITL=native` turns it off.
- `ARDULOOPS_SITL_SHOW=1` shows the SITL window.
- The headless bridge (`npm run dev`) has no window. It opens the SITL page in the system browser (Chrome, Edge or Firefox). `ARDULOOPS_SITL_OPEN=none` only writes the page address to the log.

While SITL is up, **Start** becomes **Stop**. **Pause** and **Reset** sit next to the speed-up. Wind, GPS, a radio failure, the motors, and the IMU are `SIM_*` parameters. **Reset** puts those back to the values from the start of the link.

One TCP port takes one ground station. If the browser app is already on 5770, the desktop app needs another port, or the other way around.

## SITL you start yourself

Build the tree first: [Setting up the build environment](https://ardupilot.org/dev/docs/building-the-code.html). If ArduLoops is the only ground station, start without MAVProxy:

```bash
cd ~/ardupilot
python3 Tools/autotest/sim_vehicle.py -v ArduCopter --no-mavproxy
# or:  -v ArduPlane --no-mavproxy
```

Link `tcpout:127.0.0.1:5760`. The wiki default (`--map --console`) starts MAVProxy, and ArduLoops then usually wants `tcpout:127.0.0.1:5763`. If that port is taken, try `5762`.

On Windows, follow [SITL on WSL](https://ardupilot.org/dev/docs/sitl-on-windows-wsl.html). WSL2 usually publishes port 5760 on the Windows side. If Link fails, use the address from `hostname -I` inside WSL. An `--out` aimed at `127.0.0.1` stays inside WSL. Use the Windows host address, or `--out udpbcast:0.0.0.0:14550`.
