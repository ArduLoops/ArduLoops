#!/usr/bin/env node
// Writes src-tauri/resources/motor-layouts.json: every built-in motor matrix of ArduPilot's AP_MotorsMatrix at the
// newest stable Copter tag, or at the tag given. `frame_layout` reads this file.
//
// For each FRAME_CLASS and FRAME_TYPE it keeps the rows as the source has them: an angle row {roll angle, pitch angle,
// yaw factor, test order} or a raw row {roll factor, pitch factor, yaw factor, test order}. The row order is the motor
// number; `scale` is what the source multiplies all four factors of that motor by after the table. It also keeps the line
// of each case and of the functions that use the table, so the tool can point at them.
//
//   node scripts/gen-motor-layouts.mjs [Copter-4.7.3]
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");

/** The newest release tag, Copter-x.y.z: a beta has a suffix. */
async function newestTag() {
  const res = await fetch("https://api.github.com/repos/ArduPilot/ardupilot/git/matching-refs/tags/Copter-", { signal: AbortSignal.timeout(30_000) });
  if (!res.ok) throw new Error(`release tags: HTTP ${res.status}`);
  const versions = (await res.json()).map((row) => row.ref.match(/^refs\/tags\/Copter-(\d+)\.(\d+)\.(\d+)$/)).filter(Boolean);
  versions.sort((a, b) => a[1] - b[1] || a[2] - b[2] || a[3] - b[3]);
  return `Copter-${versions.at(-1).slice(1).join(".")}`;
}
const TAG = process.argv[2] ?? (await newestTag());
const RAW = `https://raw.githubusercontent.com/ArduPilot/ardupilot/${TAG}/`;

async function fetchText(path) {
  const res = await fetch(RAW + path, { signal: AbortSignal.timeout(30_000) });
  if (!res.ok) throw new Error(`${path}: HTTP ${res.status}`);
  return res.text();
}
async function fetchMaybe(path) {
  try {
    return await fetchText(path);
  } catch {
    return null;
  }
}

const MATRIX = "libraries/AP_Motors/AP_MotorsMatrix.cpp";
const CLASSH = "libraries/AP_Motors/AP_Motors_Class.h";
const LUADOC = "libraries/AP_Scripting/docs/docs.lua";
const src = await fetchText(MATRIX);
const header = await fetchText(CLASSH);
const config = (await fetchMaybe("libraries/AP_Motors/AP_Motors_config.h")) ?? "";
const luadoc = await fetchText(LUADOC);
const lines = src.split("\n");
const lineOf = (index) => src.slice(0, index).split("\n").length;
const firstLine = (text, re) => {
  const i = text.split("\n").findIndex((l) => re.test(l));
  return i < 0 ? null : i + 1;
};

function enumValues(name) {
  const body = header.match(new RegExp(`enum ${name}\\s*\\{([\\s\\S]*?)\\};`))[1];
  const out = {};
  for (const m of body.matchAll(/MOTOR_FRAME_(?:TYPE_)?(\w+)\s*=\s*(\d+)\s*,?\s*(?:\/\/\s*(.*))?/g)) {
    out[m[2]] = { name: m[1], comment: (m[3] || "").trim() };
  }
  return out;
}
const classEnum = enumValues("motor_frame_class");
const typeEnum = enumValues("motor_frame_type");

// Which setup function each class calls.
const dispatch = {};
for (const m of src.matchAll(/case MOTOR_FRAME_(\w+):\s*\n\s*success = (setup_\w+_matrix)\(frame_type\);/g)) dispatch[m[1]] = m[2];

// The body of a function from its opening brace to the matching closing one.
function bodyFrom(index) {
  const open = src.indexOf("{", index);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return { start: open, end: i };
  }
  throw new Error("unbalanced braces");
}

const num = (s) => Number(String(s).replace(/f$/, ""));
const yawOf = (s) => (s === "AP_MOTORS_MATRIX_YAW_FACTOR_CW" ? -1 : s === "AP_MOTORS_MATRIX_YAW_FACTOR_CCW" ? 1 : num(s));
const N = String.raw`-?[\d.]+f?`;
const defineOf = (name) => {
  // 4.7 has the define in the config header, a newer source in the class header.
  const m = [config, header].map((text) => text.match(new RegExp(String.raw`#define\s+${name}\s+(${N})`))).find(Boolean);
  if (!m) throw new Error(`${name} is not defined in ${CLASSH} or AP_Motors_config.h`);
  return num(m[1]);
};
const YAW = String.raw`AP_MOTORS_MATRIX_YAW_FACTOR_CCW|AP_MOTORS_MATRIX_YAW_FACTOR_CW|${N}`;

function motorsOf(block) {
  const motors = [];
  // Arrays: the declared struct says which row shape it is.
  for (const arr of block.matchAll(/(MotorDefRaw|MotorDef)\s+motors\[\]\s*\{([\s\S]*?)\};/g)) {
    const raw = arr[1] === "MotorDefRaw";
    const rowRe = raw ? new RegExp(String.raw`\{\s*(${N})\s*,\s*(${N})\s*,\s*(${YAW})\s*,\s*(\d+)\s*\}`, "g") : new RegExp(String.raw`\{\s*(${N})\s*,\s*(${YAW})\s*,\s*(\d+)\s*\}`, "g");
    for (const r of arr[2].matchAll(rowRe)) {
      motors.push(raw ? { roll: num(r[1]), pitch: num(r[2]), yaw: yawOf(r[3]), order: Number(r[4]) } : { angle: num(r[1]), yaw: yawOf(r[2]), order: Number(r[3]) });
    }
  }
  // Single calls with an explicit motor number.
  const calls = [];
  for (const c of block.matchAll(new RegExp(String.raw`add_motor\(AP_MOTORS_MOT_(\d+),\s*(${N}),\s*(${N}),\s*(${YAW}),\s*(\d+)\)`, "g"))) {
    calls.push({ n: Number(c[1]), m: { roll_angle: num(c[2]), pitch_angle: num(c[3]), yaw: yawOf(c[4]), order: Number(c[5]) } });
  }
  for (const c of block.matchAll(new RegExp(String.raw`add_motor\(AP_MOTORS_MOT_(\d+),\s*(${N}),\s*(${YAW}),\s*(\d+)\)`, "g"))) {
    calls.push({ n: Number(c[1]), m: { angle: num(c[2]), yaw: yawOf(c[3]), order: Number(c[4]) } });
  }
  for (const c of block.matchAll(new RegExp(String.raw`add_motor_raw\(AP_MOTORS_MOT_(\d+),\s*(${N}),\s*(${N}),\s*(${YAW}),\s*(\d+)\)`, "g"))) {
    calls.push({ n: Number(c[1]), m: { roll: num(c[2]), pitch: num(c[3]), yaw: yawOf(c[4]), order: Number(c[5]) } });
  }
  calls.sort((a, b) => a.n - b.n);
  for (const c of calls) motors[c.n - 1] = c.m;
  // A loop after the table that scales all the factors of some motors: the co-rotating frames.
  for (const loop of block.matchAll(/for \(uint8_t i\s*=\s*(\d+); i\s*<\s*(\d+); i(?:\+\+|\s*\+=\s*(\d+))\)\s*\{([\s\S]*?)\}/g)) {
    const factors = [...loop[4].matchAll(/_(roll|pitch|yaw|throttle)_factor\[i\]\s*\*=\s*(\w+);/g)];
    if (new Set(factors.map((f) => f[1])).size !== 4 || new Set(factors.map((f) => f[2])).size !== 1) throw new Error(`a loop over the factors that is not understood: ${loop[0]}`);
    for (let i = Number(loop[1]); i < Number(loop[2]); i += Number(loop[3] ?? 1)) motors[i].scale = defineOf(factors[0][2]);
  }
  return motors.filter(Boolean);
}

const classes = {};
for (const [value, cls] of Object.entries(classEnum)) {
  const fn = dispatch[cls.name];
  if (!fn) continue;
  const at = src.indexOf(`bool AP_MotorsMatrix::${fn}(`);
  if (at < 0) continue;
  const { start, end } = bodyFrom(at);
  const body = src.slice(start, end);
  const types = {};
  const labels = [...body.matchAll(/^\s*(?:case MOTOR_FRAME_TYPE_(\w+)|(default))\s*:/gm)];
  let pending = [];
  labels.forEach((lab, i) => {
    const from = lab.index;
    const to = i + 1 < labels.length ? labels[i + 1].index : body.length;
    const block = body.slice(from, to);
    const name = lab[1] || "default";
    pending.push({ name, line: lineOf(start + from) });
    const motors = motorsOf(block);
    if (!motors.length) return; // falls through to the next label
    const label = block.match(/_frame_type_string\s*=\s*"([^"]*)"/)?.[1] || name;
    const comment = [...block.matchAll(/\/\/\s*(.+)/g)].map((m) => m[1].trim()).join(" ");
    for (const p of pending) {
      const typeValue = p.name === "default" ? "default" : Object.entries(typeEnum).find(([, t]) => t.name === p.name)?.[0];
      if (typeValue === undefined) continue;
      types[typeValue] = { name: p.name, label, line: p.line, comment, motors };
    }
    pending = [];
  });
  classes[value] = { name: cls.name, function: fn, line: lineOf(at), types };
}

const examples = {};
for (const f of ["MotorMatrix_setup.lua", "MotorMatrix_fault_tolerant_hex.lua", "Motor_mixer_dynamic_setup.lua", "MotorMatrix_hexadeca_octa.lua"]) {
  if (await fetchMaybe(`libraries/AP_Scripting/examples/${f}`)) examples[f] = `libraries/AP_Scripting/examples/${f}`;
}

const code = {
  matrix: MATRIX,
  add_motor: firstLine(src, /^void AP_MotorsMatrix::add_motor\(int8_t motor_num, float roll_factor_in_degrees/),
  add_motor_raw: firstLine(src, /^void AP_MotorsMatrix::add_motor_raw\(/),
  normalise_rpy_factors: firstLine(src, /^void AP_MotorsMatrix::normalise_rpy_factors\(/),
  output_armed_stabilizing: firstLine(src, /^void AP_MotorsMatrix::output_armed_stabilizing\(/),
  setup_motors: firstLine(src, /^void AP_MotorsMatrix::setup_motors\(/),
  luadoc: LUADOC,
  luadoc_motors_matrix: firstLine(luadoc, /^MotorsMatrix = \{\}/),
  examples,
  other_classes: {
    HELI: "libraries/AP_Motors/AP_MotorsHeli_Single.cpp",
    TRI: "libraries/AP_Motors/AP_MotorsTri.cpp",
    SINGLE: "libraries/AP_Motors/AP_MotorsSingle.cpp",
    COAX: "libraries/AP_Motors/AP_MotorsCoax.cpp",
    TAILSITTER: "libraries/AP_Motors/AP_MotorsTailsitter.cpp",
    HELI_DUAL: "libraries/AP_Motors/AP_MotorsHeli_Dual.cpp",
    HELI_QUAD: "libraries/AP_Motors/AP_MotorsHeli_Quad.cpp",
    SCRIPTING_MATRIX: "libraries/AP_Scripting/examples/MotorMatrix_setup.lua",
    "6DOF_SCRIPTING": "libraries/AP_Motors/AP_Motors6DOF.cpp",
    DYNAMIC_SCRIPTING_MATRIX: "libraries/AP_Motors/AP_MotorsMatrix_Scripting_Dynamic.cpp",
  },
};

const out = {
  tag: TAG,
  source: RAW + MATRIX,
  class_names: Object.fromEntries(Object.entries(classEnum).map(([v, c]) => [v, c.name])),
  type_names: Object.fromEntries(Object.entries(typeEnum).map(([v, t]) => [v, t.comment ? `${t.name} (${t.comment})` : t.name])),
  classes,
  code,
};
const file = join(root, "src-tauri/resources/motor-layouts.json");
writeFileSync(file, JSON.stringify(out, null, 1) + "\n");
const count = Object.values(classes).reduce((n, c) => n + Object.keys(c.types).length, 0);
console.log(`${file}: ${Object.keys(classes).length} classes, ${count} frame types, tag ${TAG}`);
for (const [v, c] of Object.entries(classes)) console.log(`  ${v} ${c.name}: ${Object.entries(c.types).map(([t, x]) => `${t}=${x.label}(${x.motors.length})`).join(" ")}`);
