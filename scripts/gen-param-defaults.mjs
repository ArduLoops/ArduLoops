#!/usr/bin/env node
// Writes src-tauri/resources/param-defaults.json: every parameter a fresh SITL copter, plane and rover hold, which is the
// firmware default. The public parameter metadata has no defaults, so `param_doc` reads them from this file.
//
// Needs the dev bridge (`npm run dev`). It starts SITL with a wiped EEPROM and no stand init, reads the parameters,
// and stops it. Keys that describe the simulator or its hardware are left out: SIM_*, STAT_*, sensor ids, and the
// frame keys the model sets on a fresh EEPROM, every key of the SITL base file the simulator starts with (its value is
// the simulator's, not the firmware default), the relay keys, which the SITL board presets, and the keys this app
// itself writes when it links. The main keys of a rover are in its base file, so their defaults are read in the source.
//
//   node scripts/gen-param-defaults.mjs
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const BRIDGE = process.env.BRIDGE || "http://127.0.0.1:8767";
const catalog = JSON.parse(readFileSync(join(root, "src/lib/sitlCatalog.json"), "utf8"));
const RUNS = [
  { vehicle: "copter", model: "x" },
  { vehicle: "plane", model: "plane" },
  { vehicle: "rover", model: "rover" },
];
const SKIP = [/^SIM_/, /^STAT_/, /^FORMAT_VERSION$/, /_DEV_?ID\d*$/, /_ID\d*$/, /^SYSID_SW_/, /^LOG_LASTFILE$/, /^RELAY\d*_/, /^GCS_PID_MASK$/, /^MAV\d_EXTRA1$/, /^MIS_TOTAL$/];
// Firmware defaults of keys the start of the simulator sets, from the source of the release (Rover-4.7.3).
const SOURCE = {
  rover: {
    ATC_SPEED_P: 0.2, // libraries/APM_Control/AR_AttitudeControl.cpp, AR_ATTCONTROL_THR_SPEED_P
    ATC_STR_RAT_FF: 0.2, // the same file, AR_ATTCONTROL_STEER_RATE_FF
    CRUISE_SPEED: 2, // Rover/config.h
    CRUISE_THROTTLE: 50, // Rover/Parameters.cpp
    FRAME_CLASS: 1, // Rover/Parameters.cpp
    FRAME_TYPE: 0, // Rover/Parameters.cpp
    FS_THR_ENABLE: 1, // Rover/Parameters.cpp, FS_THR_ENABLED; this app starts a rover's SITL with 0
    WP_RADIUS: 2, // libraries/AR_WPNav/AR_WPNav.cpp
    WP_SPEED: 2, // libraries/AR_WPNav/AR_WPNav.cpp
  },
};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function get(path) {
  const res = await fetch(BRIDGE + path, { signal: AbortSignal.timeout(10_000) });
  return res.json();
}
let chat;
async function tool(name, args) {
  const res = await fetch(BRIDGE + "/ai/tool", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name, args, chat }),
    signal: AbortSignal.timeout(300_000),
  });
  const out = await res.json();
  chat = out.chat || chat;
  return out;
}

async function readDefaults({ vehicle, model }) {
  const start = await tool("sitl_start", { vehicle, model, init: false, wipe: true, reason: "parameter defaults" });
  if (!JSON.stringify(start).includes("running")) throw new Error(`sitl_start ${vehicle}: ${JSON.stringify(start).slice(0, 300)}`);
  let last = 0;
  let stable = 0;
  let params = {};
  let version = "";
  for (let i = 0; i < 120 && stable < 5; i++) {
    await sleep(2000);
    params = await get("/params");
    const n = Object.keys(params).length;
    stable = n > 300 && n === last ? stable + 1 : 0;
    last = n;
    if (!version) {
      const state = await get("/state");
      const text = JSON.stringify(state.texts || state.statustext || []);
      version = (text.match(/Ardu\w+ V[\w.\-]+(?: \([0-9a-f]+\))?/) || [""])[0];
    }
  }
  await tool("sitl_stop", { reason: "parameter defaults read" });
  if (stable < 5) throw new Error(`${vehicle}: the parameter list did not settle (${last})`);
  const picked = catalog.models.find((m) => m.vehicle === vehicle && m.id === model);
  const frameKeys = new Set([...Object.keys(picked?.params || {}), ...Object.keys(catalog.base?.[picked?.base] || {})]);
  const out = {};
  for (const [k, v] of Object.entries(params).sort(([a], [b]) => a.localeCompare(b))) {
    if (frameKeys.has(k) || SKIP.some((re) => re.test(k))) continue;
    out[k] = Math.round(Number(v) * 1e6) / 1e6;
  }
  Object.assign(out, SOURCE[vehicle]);
  console.log(`${vehicle}: ${Object.keys(out).length} of ${last} parameters · ${version || "version not seen"}`);
  return { version, params: Object.fromEntries(Object.entries(out).sort(([a], [b]) => a.localeCompare(b))) };
}

const result = { note: "Parameters of a fresh SITL (wiped EEPROM, no stand init). Built by scripts/gen-param-defaults.mjs." };
// The SITL tools are declared once the chat has the sitl skill.
await tool("skill_load", { names: ["sitl"] });
for (const run of RUNS) result[run.vehicle] = await readDefaults(run);
const dest = join(root, "src-tauri/resources/param-defaults.json");
mkdirSync(dirname(dest), { recursive: true });
writeFileSync(dest, JSON.stringify(result) + "\n");
console.log(`wrote ${dest}`);
