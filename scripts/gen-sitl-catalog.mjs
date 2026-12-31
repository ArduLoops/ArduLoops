// Builds src/lib/sitlCatalog.json from ArduPilot's SITL sources: the physics models a copter, plane or rover SITL can start,
// the parameters each one needs on a fresh EEPROM, and the fields of a JSON model file (frame and plane aerodynamics).
// Usage: node scripts/gen-sitl-catalog.mjs [path/to/ardupilot]
//
// Read from the commit in src-tauri/sitl/sitl.json, which the app's SITL is built from. The clone has to hold that
// commit; what it has checked out does not matter. Sources:
// - Tools/autotest/pysim/vehicleinfo.json (vehicleinfo.py before 4.8): frame name → `-M` model and the .parm files sim_vehicle.py loads with it.
// - Tools/autotest/default_params/*.parm, Tools/autotest/models/*.parm: those parameters.
// - libraries/SITL/SIM_Frame.cpp and SIM_Frame.h: motor count per frame, SIM_FRM_ parameter defaults, JSON keys.
// - libraries/SITL/SIM_Plane.h / SIM_Plane.cpp: plane coefficient defaults, JSON keys, model-name options.
// The labels, units and the list of what this app offers are written here.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const ardupilot = resolve(process.argv[2] ?? join(root, "..", "ardupilot"));
const autotest = "Tools/autotest";
const sitlDir = "libraries/SITL";
const { commit } = JSON.parse(readFileSync(join(root, "src-tauri", "sitl", "sitl.json"), "utf8"));
const git = (...args) => execFileSync("git", ["-C", ardupilot, ...args], { encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "pipe"] });
try {
  git("cat-file", "-e", `${commit}^{commit}`);
} catch {
  console.error(`${ardupilot} does not have ${commit}. Fetch it: git -C ${ardupilot} fetch https://github.com/ArduPilot/ardupilot.git ${commit}`);
  process.exit(1);
}
const read = (...p) => git("show", `${commit}:${p.join("/")}`);

/** The frames sim_vehicle.py knows. Before 4.8 they are a Python dictionary, which Python prints as JSON. */
function vehicleInfo() {
  const dir = `${autotest}/pysim`;
  if (git("ls-tree", "--name-only", commit, `${dir}/vehicleinfo.json`)) return JSON.parse(read(dir, "vehicleinfo.json"));
  const dump = "import json,sys; ns={}; exec(sys.stdin.read(), ns); print(json.dumps(ns['VehicleInfo']().options))";
  return JSON.parse(execFileSync("python", ["-c", dump], { input: read(dir, "vehicleinfo.py"), encoding: "utf8", maxBuffer: 1 << 26 }));
}
const info = vehicleInfo();
const frameCpp = read(sitlDir, "SIM_Frame.cpp");
const planeH = read(sitlDir, "SIM_Plane.h");
const planeCpp = read(sitlDir, "SIM_Plane.cpp");

/** `NAME value` lines of a .parm file; comments, `=` and trailing notes dropped. */
function parm(rel) {
  const out = {};
  for (const raw of read(autotest, rel).split(/\r?\n/)) {
    const line = raw.replace(/#.*/, "").replace("=", " ").trim();
    if (!line) continue;
    const [name, value] = line.split(/\s+/);
    const n = Number(value);
    if (name && Number.isFinite(n)) out[name] = n;
  }
  return out;
}
const files = (f) => (Array.isArray(f) ? f : f ? [f] : []);

/**
 * The base file each vehicle's frames start from in sim_vehicle.py: sensor calibration, RC ranges, a battery monitor,
 * flight modes. A model names its base with `base`; the bridge writes the base before the model's own values.
 */
const BASE_FILES = { copter: "default_params/copter.parm", plane: "models/plane.parm", rover: "default_params/rover.parm" };
const base = Object.fromEntries(Object.entries(BASE_FILES).map(([k, rel]) => [k, parm(rel)]));
const baseOf = (list) => Object.keys(BASE_FILES).find((k) => list.includes(BASE_FILES[k])) ?? null;

/** Each motor table of SIM_Frame.cpp: [angle in degrees, yaw factor] per motor, in motor order. */
const TABLES = {};
for (const t of frameCpp.matchAll(/static Motor (\w+)\[\]\s*=\s*\{([\s\S]*?)\};/g)) {
  TABLES[t[1]] = [...t[2].matchAll(/Motor\(AP_MOTORS_MOT_\d+,\s*(-?[\d.]+)f?,\s*AP_MOTORS_MATRIX_YAW_FACTOR_(CW|CCW)/g)].map((m) => [Number(m[1]), m[2] === "CW" ? -1 : 1]);
}
/** The motor table of a frame that reads a model file: the model needs it to place the motors it leaves out. */
function motorLayout(frame, id) {
  if (!LAYOUT[frame]) throw new Error(`No motor table for SIM_Frame ${frame} (${id})`);
  return LAYOUT[frame];
}
/** Motor count and motor table of each SIM_Frame.cpp frame, by name. */
const MOTORS = {};
const LAYOUT = {};
for (const m of frameCpp.matchAll(/\{\s*"([\w\-+]+)",\s*(\d+),\s*(\w+)\s*\}/g)) {
  MOTORS[m[1]] = Number(m[2]);
  if (TABLES[m[3]]?.length === Number(m[2])) LAYOUT[m[1]] = TABLES[m[3]];
}

// ── Copter ────────────────────────────────────────────────────────────────────
const CLASS = { 1: "Quad", 2: "Hexa", 3: "Octa", 4: "OctaQuad", 5: "Y6", 7: "Tri", 8: "Single", 9: "Coax", 12: "Dodeca-Hexa", 14: "Deca", 15: "Scripting", 16: "6DoF", 17: "Dynamic", 18: "Hexadeca-Octa", 19: "Dotriaconta-OctaQuad" };
const TYPE = {
  0: "+", 1: "X", 2: "V", 3: "H", 4: "V-tail", 5: "A-tail", 6: "+ reversed", 10: "Y6B", 11: "Y6F",
  12: "BF X", 13: "DJI X", 14: "CW X", 15: "I", 16: "NYT +", 17: "NYT X", 18: "BF X reversed", 19: "Y4",
  20: "X co-rotating", 21: "CW X co-rotating",
};
/** Frames this app does not offer: another firmware (heli), external simulators, and test or peripheral setups. */
// Scripting-matrix frames (FRAME_CLASS 15) also need a Lua mixer on the vehicle, which a fresh SITL does not have.
const SKIP_COPTER = /^(heli|IrisRos|gazebo|airsim|scrimmage|calibration|Callisto|quad-can|copter-PPP|copter-periph|freestyle|dotriaconta|hexadeca)/;
/** App ids kept from the first release of the SITL rail, so a stored choice still names the same physics. */
const COPTER_ID = { "+": "+", quad: null, X: "x" };

const copter = [];
for (const [frame, f] of Object.entries(info.ArduCopter.frames)) {
  if (SKIP_COPTER.test(frame) || f.external) continue;
  const id = frame in COPTER_ID ? COPTER_ID[frame] : frame;
  if (id === null) continue;
  const list = files(f.default_params_filename);
  const merged = Object.assign({}, ...list.map(parm));
  // copter.parm is the base every frame starts from; only the frame's own files are its defaults, plus the frame itself.
  const own = Object.assign({}, ...list.filter((p) => !p.endsWith("/copter.parm")).map(parm));
  const params = { FRAME_CLASS: merged.FRAME_CLASS ?? 1, FRAME_TYPE: merged.FRAME_TYPE ?? 0, ...own };
  const model = (f.model || frame).toLowerCase();
  const simFrame = Object.keys(MOTORS).find((name) => model.startsWith(name.toLowerCase()));
  const cls = CLASS[params.FRAME_CLASS] ?? `Class ${params.FRAME_CLASS}`;
  const single = params.FRAME_CLASS === 8 || params.FRAME_CLASS === 9;
  // Tri, Single and Coax have no layout type; Y6 reads only 10 (Y6B) and 11 (Y6F), anything else is the default Y6.
  const typed = !single && params.FRAME_CLASS !== 7 && !(params.FRAME_CLASS === 5 && ![10, 11].includes(params.FRAME_TYPE));
  const label = typed ? `${cls} ${TYPE[params.FRAME_TYPE] ?? params.FRAME_TYPE}` : cls;
  copter.push({ vehicle: "copter", id, model, label, group: cls, base: baseOf(list), params, motors: simFrame ? MOTORS[simFrame] : null, motor_layout: simFrame ? motorLayout(simFrame, id) : null, frame_json: Boolean(simFrame) });
}

// ── Plane ─────────────────────────────────────────────────────────────────────
/** Plane physics this app offers, with the label and the surface layout `classifyLayout` names. */
const PLANE = {
  plane: { label: "Conventional", group: "Plane", layout: "conventional" },
  "plane-elevon": { label: "Flying wing", group: "Plane", layout: "wing" },
  "plane-vtail": { label: "V-tail", group: "Plane", layout: "vtail" },
  "plane-dspoilers": { label: "Differential spoilers", group: "Plane" },
  "plane-elevrev": { label: "Reversed pitch and yaw", group: "Plane" },
  "plane-redundant": { label: "Redundant surfaces", group: "Plane" },
  "plane-3d": { label: "3D aerobatic", group: "Plane" },
  "plane-jet": { label: "Jet (22 kg)", group: "Plane" },
  "plane-ice": { label: "Combustion engine", group: "Plane" },
  "plane-soaring": { label: "Soaring", group: "Plane" },
  "plane-tailsitter": { label: "Tailsitter", group: "Plane" },
  glider: { label: "Glider (balloon drop)", group: "Plane", noOptions: true, noAero: true },
  quadplane: { label: "QuadPlane X", group: "QuadPlane" },
  "quadplane-tri": { label: "QuadPlane Tri", group: "QuadPlane" },
  "quadplane-tilttri": { label: "Tilt-rotor Tri", group: "QuadPlane" },
  "quadplane-tilttrivec": { label: "Tilt-rotor Tri, vectored yaw", group: "QuadPlane" },
  "quadplane-tilthvec": { label: "Tilt-rotor H, vectored yaw", group: "QuadPlane" },
  "quadplane-tilt": { label: "Tilt-rotor quad", group: "QuadPlane" },
  "quadplane-cl84": { label: "Tilt-wing CL-84", group: "QuadPlane" },
  "quadplane-copter_tailsitter": { label: "Copter tailsitter", group: "QuadPlane" },
  "quadplane-ice": { label: "QuadPlane, combustion engine", group: "QuadPlane" },
  firefly: { label: "Firefly tilt-rotor Y6", group: "QuadPlane" },
};
/** Extra values the app writes over ArduPilot's for one physics. */
const PLANE_EXTRA = {
  // The plane defaults put a rudder on SERVO4; this physics has none, so the wing clears it.
  "plane-elevon": { SERVO4_FUNCTION: 0 },
};

/** QuadPlane's SIM_Frame frame: the first `strstr(frame_str, …)` of SIM_QuadPlane.cpp that the model name holds, else "x". */
const quadCpp = read(sitlDir, "SIM_QuadPlane.cpp");
const QUAD_FRAME = [...quadCpp.matchAll(/strstr\(frame_str, "([^"]+)"\)\) \{\s*frame_type = "([^"]+)";/g)].map((m) => [m[1], m[2]]);
const quadFrame = (model) => (QUAD_FRAME.find(([needle]) => model.includes(needle)) ?? [null, "x"])[1];

const plane = [];
for (const [id, meta] of Object.entries(PLANE)) {
  const f = info.ArduPlane.frames[id];
  if (!f) {
    console.warn(`left out ${id}: this ArduPilot has no such ArduPlane frame`);
    continue;
  }
  // models/plane.parm is the base of every plane; quadplane.parm and the rest belong to the physics.
  const list = files(f.default_params_filename);
  const own = Object.assign({}, ...list.filter((p) => !p.endsWith("models/plane.parm")).map(parm), PLANE_EXTRA[id] ?? {});
  const quad = id.startsWith("quadplane") || id === "firefly";
  const entry = { vehicle: "plane", id, model: f.model || id, label: meta.label, group: meta.group, base: baseOf(list), params: own };
  if (meta.layout) entry.layout = meta.layout;
  entry.frame_json = quad;
  if (quad) {
    const frame = quadFrame(entry.model);
    if (!(frame in MOTORS)) throw new Error(`SIM_Frame.cpp has no frame ${frame} for ${id}`);
    entry.motors = MOTORS[frame];
    entry.motor_layout = motorLayout(frame, id);
  }
  entry.aero_json = !meta.noAero;
  entry.options = !meta.noOptions;
  plane.push(entry);
}

// ── Rover ─────────────────────────────────────────────────────────────────────
/** Rover physics this app offers: all of ArduPilot's own, without the external simulators. None reads a model file. */
const ROVER = {
  rover: { label: "Steered wheels", group: "Rover" },
  "rover-skid": { label: "Skid steering", group: "Rover" },
  "rover-omni3mecanum": { label: "Omni, 3 wheels", group: "Rover" },
  "rover-vectored": { label: "Vectored thrust", group: "Rover" },
  balancebot: { label: "Balance bot", group: "Rover" },
  motorboat: { label: "Motorboat", group: "Boat" },
  "motorboat-skid": { label: "Motorboat, two motors", group: "Boat" },
  sailboat: { label: "Sailboat", group: "Boat" },
  "sailboat-motor": { label: "Sailboat with a motor", group: "Boat" },
};
const rover = [];
for (const [id, meta] of Object.entries(ROVER)) {
  const f = info.Rover.frames[id];
  if (!f) throw new Error(`vehicleinfo has no Rover frame ${id}`);
  const list = files(f.default_params_filename);
  // rover.parm is the base of every rover; the frame class and type name the vehicle even when they are the defaults.
  const own = Object.assign({}, ...list.filter((p) => !p.endsWith("/rover.parm")).map(parm));
  rover.push({ vehicle: "rover", id, model: f.model || id, label: meta.label, group: meta.group, base: baseOf(list), params: { FRAME_CLASS: 1, FRAME_TYPE: 0, ...own } });
}
for (const [frame, f] of Object.entries(info.Rover.frames)) {
  if (!f.external && !(frame in ROVER)) console.warn(`left out ${frame}: a Rover frame without a label here`);
}

/** Model-name options the Plane physics reads with strstr(), with what each does. Checked against SIM_Plane.cpp. */
// `does` is how SIM_Plane.cpp simulates it: the launcher fires while servo output 7 is above 1700 µs (`input.servos[6]`),
// pushing forward at the acceleration and up at a third of it; steering reads output 5 (`input.servos[4]`).
// What makes output 7 move and what the takeoff waits for: the same for every launcher.
const LAUNCH_SETUP = "A DO_SET_SERVO command sets output 7 while SERVO7_FUNCTION is 0. In an AUTO takeoff, TKOFF_THR_MINACC above 0 holds the motor until that forward acceleration is measured.";
const PLANE_OPTIONS = [
  { suffix: "-catapult", label: "Catapult launch", does: `Servo output 7 above 1700 µs fires the launcher: 15 m/s² forward for 2 s. ${LAUNCH_SETUP}` },
  { suffix: "-bungee", label: "Bungee launch", does: `Servo output 7 above 1700 µs fires the launcher: 7 m/s² forward for 4 s. ${LAUNCH_SETUP}` },
  { suffix: "-throw", label: "Hand launch", does: `Servo output 7 above 1700 µs fires the launcher: 25 m/s² forward for 0.4 s. ${LAUNCH_SETUP}` },
  { suffix: "-heavy", label: "Heavy airframe (8 kg)", does: "The airframe weighs 8 kg." },
  { suffix: "-revthrust", label: "Reverse thrust", does: "Throttle output 3 runs both ways: below its trim the motor pushes backwards." },
  { suffix: "-steering", label: "Ground steering", does: "Servo output 5 steers the plane on the ground." },
];
for (const o of PLANE_OPTIONS) {
  if (!planeCpp.includes(`strstr(frame_str, "${o.suffix}")`)) throw new Error(`SIM_Plane.cpp no longer reads ${o.suffix}`);
}
// The trigger outputs `does` names, as SIM_Plane.cpp reads them.
for (const read of ["input.servos[6] > 1700", "filtered_servo_angle(input, 4)", "launch_accel = 15", "launch_accel = 7", "launch_accel = 25", "mass = 8"]) {
  if (!planeCpp.includes(read)) throw new Error(`SIM_Plane.cpp no longer has ${read}: check the option texts`);
}

// ── JSON model fields ─────────────────────────────────────────────────────────
/** SIM_Frame.cpp FRAME_VAR keys → default, and the SIM_FRM_ parameter that holds it. Before 4.8 there is no parameter: SIM_Frame.h has the default. */
const FRM = {};
const frameH = read(sitlDir, "SIM_Frame.h");
for (const m of frameH.slice(frameH.indexOf("struct Model {")).matchAll(/^\s*float (\w+) = ([\d.*]+);/gm)) {
  FRM[m[1]] ??= { param: null, def: Number(m[2].split("*").reduce((a, b) => a * Number(b), 1).toFixed(6)) };
}
for (const m of frameCpp.matchAll(/AP_GROUPINFO\("(\w+)",\s*\d+,\s*Frame,\s*model\.(\w+),\s*([^)]+)\)/g)) FRM[m[2]] = { param: `SIM_FRM_${m[1]}`, def: Number(m[3]) };
const FRAME_LABEL = {
  mass: ["Mass", "kg"], diagonal_size: ["Motor-to-motor diagonal", "m"], refSpd: ["Reference speed (drag test)", "m/s"],
  refAngle: ["Reference tilt (drag test)", "°"], refVoltage: ["Battery voltage at hover", "V"], refCurrent: ["Current at hover", "A"],
  refAlt: ["Altitude of the reference test", "m AMSL"], refBatRes: ["Battery resistance", "Ω"], maxVoltage: ["Full pack voltage", "V"],
  battCapacityAh: ["Battery capacity (0 unlimited)", "Ah"], hoverThrOut: ["Hover throttle output", "0..1"], propExpo: ["Thrust curve expo (MOT_THST_EXPO)", ""],
  refRotRate: ["Yaw rate at full yaw", "°/s"], pwmMin: ["Motor PWM min", "µs"], pwmMax: ["Motor PWM max", "µs"], spin_min: ["Spin min", "0..1"],
  spin_max: ["Spin max", "0..1"], slew_max: ["Motor slew limit", "%/s"], disc_area: ["Total rotor disc area", "m²"],
  mdrag_coef: ["Momentum drag coefficient", ""], bbdrag_coef: ["Bluff body drag scale", ""],
};
/** Left out here: num_motors is in frame_extra below, and nothing in the physics uses refTempC. */
const NOT_LISTED = ["num_motors", "refTempC"];
const frameVars = [...frameCpp.matchAll(/^\s*FRAME_VAR\((\w+)\),/gm)].map((m) => m[1]).filter((key) => !NOT_LISTED.includes(key));
const frame_fields = frameVars.map((key) => {
  const [label, unit] = FRAME_LABEL[key] ?? [key, ""];
  if (!FRAME_LABEL[key]) throw new Error(`No label for frame field ${key}`);
  return { key, label, unit, def: Number.isFinite(FRM[key]?.def) ? FRM[key].def : null, param: FRM[key]?.param ?? null };
});
for (const key of ["moment_inertia", "num_motors"]) if (!frameCpp.includes(`"${key}"`) && !frameCpp.includes(`FRAME_VAR(${key})`)) throw new Error(`SIM_Frame.cpp has no ${key}`);
const frame_extra = [
  { key: "moment_inertia", label: "Moment of inertia x, y, z (0 estimates it from mass)", unit: "kg·m²", vector: true },
  { key: "num_motors", label: "Motor count", unit: "" },
];
const motor_fields = [
  { key: "position", label: "Position x forward, y right, z down (0, 0, 0 keeps the frame's place)", unit: "m", vector: true },
  { key: "vector", label: "Thrust direction (0, 0, 0 is straight up)", unit: "", vector: true },
  { key: "yaw", label: "Yaw factor: -1 clockwise, 1 counter-clockwise (0 keeps the frame's)", unit: "" },
];
for (const f of motor_fields) if (!frameCpp.includes(`{"${f.key}", &model.`)) throw new Error(`SIM_Frame.cpp has no motor ${f.key}`);

const AERO_LABEL = {
  s: ["Wing area", "m²"], b: ["Wing span", "m"], c: ["Mean chord", "m"],
  c_lift_0: ["Lift at zero angle of attack", ""], c_lift_deltae: ["Lift per elevator", "1/rad"], c_lift_a: ["Lift slope", "1/rad"], c_lift_q: ["Lift per pitch rate", ""],
  mcoeff: ["Stall blending sharpness", ""], oswald: ["Oswald efficiency", ""], alpha_stall: ["Stall angle of attack", "rad"],
  c_drag_q: ["Drag per pitch rate", ""], c_drag_deltae: ["Drag per elevator", "1/rad"], c_drag_p: ["Parasitic drag", ""],
  c_y_0: ["Side force at zero", ""], c_y_b: ["Side force per sideslip", "1/rad"], c_y_p: ["Side force per roll rate", ""], c_y_r: ["Side force per yaw rate", ""],
  c_y_deltaa: ["Side force per aileron", "1/rad"], c_y_deltar: ["Side force per rudder", "1/rad"],
  c_l_0: ["Roll moment at zero", ""], c_l_p: ["Roll damping", ""], c_l_b: ["Roll per sideslip (dihedral)", "1/rad"], c_l_r: ["Roll per yaw rate", ""],
  c_l_deltaa: ["Roll per aileron", "1/rad"], c_l_deltar: ["Roll per rudder", "1/rad"],
  c_m_0: ["Pitch moment at zero", ""], c_m_a: ["Pitch stability", "1/rad"], c_m_q: ["Pitch damping", ""], c_m_deltae: ["Pitch per elevator", "1/rad"],
  c_n_0: ["Yaw moment at zero", ""], c_n_b: ["Yaw stability (weathervane)", "1/rad"], c_n_p: ["Yaw per roll rate", ""], c_n_r: ["Yaw damping", ""],
  c_n_deltaa: ["Yaw per aileron (adverse yaw)", "1/rad"], c_n_deltar: ["Yaw per rudder", "1/rad"],
  deltaa_max: ["Aileron travel", "rad"], deltae_max: ["Elevator travel", "rad"], deltar_max: ["Rudder travel", "rad"],
};
const coeffBlock = planeH.slice(planeH.indexOf("struct Coefficients {"), planeH.indexOf("} default_coefficients;"));
const AERO_DEF = {};
for (const m of coeffBlock.matchAll(/float (\w+) = (-?[\d.]+);/g)) AERO_DEF[m[1]] = Number(m[2]);
const cg = coeffBlock.match(/CGOffset\{([^}]+)\}/)[1].split(",").map(Number);
const aero_fields = [...planeCpp.matchAll(/^\s*COFF_FLOAT\((\w+)\),/gm)].map((m) => m[1]).map((key) => {
  if (!AERO_LABEL[key]) throw new Error(`No label for plane field ${key}`);
  const [label, unit] = AERO_LABEL[key];
  return { key, label, unit, def: AERO_DEF[key] ?? 0 };
});
aero_fields.push({ key: "CGOffset", label: "Centre of gravity offset x, y, z", unit: "m", vector: true, def: cg });

const catalog = {
  source: `ardupilot ${commit.slice(0, 10)}: Tools/autotest/pysim/vehicleinfo, Tools/autotest default_params and models, libraries/SITL. Regenerate with node scripts/gen-sitl-catalog.mjs ../ardupilot`,
  base,
  models: [...copter, ...plane, ...rover],
  plane_options: PLANE_OPTIONS,
  frame_fields: [...frame_fields, ...frame_extra],
  motor_fields,
  aero_fields,
};
const out = join(root, "src", "lib", "sitlCatalog.json");
writeFileSync(out, JSON.stringify(catalog, null, 1) + "\n");
console.log(`${out}: ${copter.length} copter, ${plane.length} plane and ${rover.length} rover models, ${frame_fields.length} frame and ${aero_fields.length} plane fields`);
