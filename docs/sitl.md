# SITL

**SITL** in the header opens a rail on the left. Pick a copter, a plane or a rover and press **Start**. The app then links `tcpout:127.0.0.1:5770`.

![SITL rail. Choose the vehicle, then Start. Home and speed-up sit under that.](sitl.png)

The buttons under the vehicle pick the physics: Quad +, X, BF X, Hexa +, Hexa X, or Octa + for a copter; conventional, flying wing, or V-tail for a plane; steered wheels, skid steering, or a motorboat for a rover. The physics is fixed at **Start**. Parameters do not change it. A fresh EEPROM gets the matching FRAME_CLASS and FRAME_TYPE, the matching surface outputs, or the matching drive, and **Init** writes them over the stand dump. When the saved frame, surfaces or drive differ from the physics, the first setup step says so.

The collapsed **Physics** section lists every copter frame, plane and rover model that ArduPilot release has, helicopters aside. Among the rovers are an omni platform, a balance bot, boats and sailboats; a sailboat moves by the wind of `SIM_WIND_SPD`. The rover models have no model file: a rover's physics is its name and the `SIM_` parameters. A plane model can add launch and airframe options, such as a catapult or a heavy airframe. The section holds the JSON model file the physics reads at **Start**. For a copter, mass and diagonal come first, then a top view of the frame: each motor at its place, cyan for counter-clockwise and amber for clockwise. Clicking a motor opens its turn, place and thrust direction. The other frame values are grouped (battery, hover point, motors and ESC, drag and inertia). For a plane the aerodynamic coefficients are grouped by the force or moment they make. An empty field keeps ArduPilot's value, shown grey; a changed field is highlighted and its × sets it back. Each group and the footer count the changes, and **Reset all** clears them. From ArduPilot 4.8 a frame value becomes the default of its `SIM_FRM_` parameter, so a stored `SIM_FRM_` value wins until **wipe**. **Import** and **Export** read and write the same JSON as `-M model:file.json`. The model file changes the simulated airframe only; the firmware mixer still follows FRAME_CLASS, FRAME_TYPE or a scripted mixer. The list and the keys come from `src/lib/sitlCatalog.json`, built by `node scripts/gen-sitl-catalog.mjs ../ardupilot`.

**All SIM_ parameters**, at the bottom of the rail, lists and edits every `SIM_` parameter of the running vehicle.

The assistant has the same controls as SITL tools: it reads the status and the model-file keys, starts a model with options and a model file, and stops it. It refuses to start SITL while linked to a vehicle that is not a simulator.

The simulator comes with the app, so the first **Start** needs no network. What **Start** launches depends on the machine:

| OS | What runs |
| --- | --- |
| Windows, macOS, Linux x86_64 | `arducopter`, `arduplane` or `ardurover` for that system, packed into the installer |
| Android arm64 | The same programs built with the Android NDK, packed into the APK |
| Linux on ARM | ArduPilot SITL built as WebAssembly, in a hidden window of the app |

All of them are built from the latest stable ArduPilot release, now 4.7.3, so the simulator behaves like a vehicle with that firmware, the same on every platform. An app update brings the new simulator and keeps its parameters.

Where a native build exists, the **WASM** switch next to **wipe** starts the WebAssembly build instead. The Android WebView gives no SharedArrayBuffer, so Android runs only the native build.

On a phone the simulation rail opens over the screen from the header's SITL button; a tap beside it closes it. **Start copter SITL**, **Start plane SITL** and **Start rover SITL** are also on the home page.

### WebAssembly SITL

The app includes `arducopter`, `arduplane` and `ardurover` built with `--board wasm` from the same ArduPilot release as the native programs (about 1.5 MB each when compressed). ArduPilot has this board from 4.8 on; for 4.7 the build adds it with `src-tauri/sitl/wasm-4.7.patch`, together with a fix from 4.8 without which this copter does not take off.

The firmware runs in the app's WebView. The app makes it look like native SITL: SERIAL0 on TCP `127.0.0.1:5770` (this app), SERIAL1 on TCP 5760 (another ground station), and SERIAL2 to UDP `127.0.0.1:14550`. The WebView must give SharedArrayBuffer to a cross-origin isolated page. If it does not, **Start** shows that error.

Parameters stay from one start to the next. The app keeps the firmware's `eeprom.bin` as `eeprom-wasm.bin` in the SITL folder of each vehicle, apart from the native build's `eeprom.bin`. **wipe** deletes it before the start. WebAssembly cannot start itself again, so the firmware ends on a reboot command and the page starts it anew with the saved parameters; the link closes and opens again, as with a native build.

On Linux the app sets `JSC_useSharedArrayBuffer=1`. Without it, WebKitGTK gives no SharedArrayBuffer.

- `ARDULOOPS_SITL=wasm` turns the **WASM** switch on by default. `ARDULOOPS_SITL=native` turns it off.
- `ARDULOOPS_SITL_SHOW=1` shows the SITL window.
- The headless bridge (`npm run dev`) has no window. It opens the SITL page in the system browser (Chrome, Edge or Firefox). `ARDULOOPS_SITL_OPEN=none` only writes the page address to the log.

While SITL is up, **Start** becomes **Stop**. **Pause** and **Reset** sit next to the speed-up. Wind, GPS, a radio failure, the motors, and the IMU are `SIM_*` parameters. **Reset** puts those back to the values from the start of the link.

One TCP port takes one ground station. If the browser app is already on 5770, the desktop app needs another port, or the other way around.

## How the simulator is built

`src-tauri/sitl/sitl.json` names the ArduPilot release and its commit, the tag `sitl-<release>`, and the SHA-256 of each archive. The programs are not in the repository:

1. Pushing that tag starts `.github/workflows/sitl.yml`. It runs `scripts/build-sitl.sh` for every platform, starts the Windows, macOS and Linux programs until they send heartbeats, and puts the archives on a pre-release of that tag. The tag starts no app release. The platforms build at the same time, and a failed download is tried three times. If a build fails for another reason, such as no free macOS machine, `gh run rerun <run id> --failed` repeats only the failed ones.

   The Android programs are linked for 16 KB memory pages, which newer phones have; they also run with 4 KB pages. The build checks the alignment.
2. `node scripts/fetch-sitl.mjs --pin` writes the SHA-256 of the new archives into `sitl.json`.
3. `scripts/fetch-sitl.mjs` downloads the archives of one platform and checks them. `npm run dev`, `npm run build` and the release run it. What is already in place is not downloaded again.

To build the same release again, for example after a change in `build-sitl.sh`, give `sitl.json` a new tag, such as `sitl-4.7.3-2`. Published versions of the app keep their archives.

`node scripts/check-upstream.mjs` compares the release with the latest stable one and lists the steps to move to it. The list of physics models comes from the same release: `node scripts/gen-sitl-catalog.mjs ../ardupilot` reads that commit from the clone, whatever it has checked out.

## SITL you start yourself

Build the tree first: [Setting up the build environment](https://ardupilot.org/dev/docs/building-the-code.html). If ArduLoops is the only ground station, start without MAVProxy:

```bash
cd ~/ardupilot
python3 Tools/autotest/sim_vehicle.py -v ArduCopter --no-mavproxy
# or:  -v ArduPlane --no-mavproxy
# or:  -v Rover --no-mavproxy
```

Link `tcpout:127.0.0.1:5760`. The wiki default (`--map --console`) starts MAVProxy, and ArduLoops then usually wants `tcpout:127.0.0.1:5763`. If that port is taken, try `5762`.

On Windows, follow [SITL on WSL](https://ardupilot.org/dev/docs/sitl-on-windows-wsl.html). WSL2 usually publishes port 5760 on the Windows side. If Link fails, use the address from `hostname -I` inside WSL. An `--out` aimed at `127.0.0.1` stays inside WSL. Use the Windows host address, or `--out udpbcast:0.0.0.0:14550`.
