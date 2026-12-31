#!/usr/bin/env node
// Starts the arducopter, arduplane and ardurover SITL programs of a folder and waits for their MAVLink heartbeats.
//
//   node scripts/sitl-smoke.mjs <folder>

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";

const dir = resolve(process.argv[2] ?? "src-tauri/resources/sitl");
const LIMIT_S = 60;
const HEARTBEATS = 3;
const PORT = 5870;
// MAV_TYPE of the heartbeat: 2 is a quadrotor, 1 a fixed wing, 10 a ground rover.
const VEHICLES = [
  { name: "arducopter", model: "+", type: 2 },
  { name: "arduplane", model: "plane", type: 1 },
  { name: "ardurover", model: "rover", type: 10 },
];

/** Heartbeats of an ArduPilot vehicle of this type in a stream of MAVLink frames, version 1 or 2. */
function heartbeats(bytes, type) {
  let count = 0;
  for (let i = 0; i + 12 < bytes.length; i++) {
    const v2 = bytes[i] === 0xfd;
    if (!v2 && bytes[i] !== 0xfe) continue;
    const id = v2 ? bytes.readUIntLE(i + 7, 3) : bytes[i + 5];
    const payload = i + (v2 ? 10 : 6);
    if (id !== 0 || bytes[i + 1] !== 9 || payload + 9 > bytes.length) continue;
    // HEARTBEAT: custom_mode (4 bytes), type, autopilot (3 is ArduPilot).
    if (bytes[payload + 4] === type && bytes[payload + 5] === 3) count++;
  }
  return count;
}

async function check({ name, model, type }, port) {
  const exe = [join(dir, `${name}.exe`), join(dir, name)].find(existsSync);
  if (!exe) throw new Error(`no ${name} in ${dir}`);
  const cwd = mkdtempSync(join(tmpdir(), `${name}-`));
  const args = [`-M${model}`, "-O-35.363261,149.165230,584,353", "--serial0", `tcp:${port}`, "--serial1", `tcp:${port + 1}`, "--serial2", `tcp:${port + 2}`];
  const child = spawn(exe, args, { cwd, env: { ...process.env, HOME: cwd, PATH: `${dir}${delimiter}${process.env.PATH}` } });
  let log = "";
  let ended = null;
  for (const out of [child.stdout, child.stderr]) out.on("data", (d) => (log += d));
  child.on("error", (e) => (ended = e.message));
  child.on("exit", (code, signal) => (ended ??= `exit ${code ?? signal}`));
  let got = Buffer.alloc(0);
  let sock = null;
  const dial = () => {
    sock = connect(port, "127.0.0.1");
    sock.on("data", (d) => (got = Buffer.concat([got, d])));
    sock.on("error", () => setTimeout(() => ended || dial(), 500));
  };
  dial();
  const t0 = Date.now();
  try {
    while (heartbeats(got, type) < HEARTBEATS) {
      if (ended) throw new Error(`${name}: ${ended}\n${log}`);
      if (Date.now() - t0 > LIMIT_S * 1000) throw new Error(`${name}: ${heartbeats(got, type)} heartbeats in ${LIMIT_S} s, ${got.length} bytes\n${log}`);
      await new Promise((r) => setTimeout(r, 250));
    }
    console.log(`${name}: ${HEARTBEATS} heartbeats in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  } finally {
    const gone = ended ? null : new Promise((r) => child.once("exit", r));
    sock?.destroy();
    child.kill("SIGKILL");
    await gone;
    rmSync(cwd, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

try {
  await Promise.all(VEHICLES.map((v, i) => check(v, PORT + i * 10)));
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
process.exit(0);
