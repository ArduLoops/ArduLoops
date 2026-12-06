// Every assistant tool, run once against the simulator, without a model.
//
//   node eval/tools/run.mjs [--only name,name] [--out dir]
//
// Needs the dev bridge (`npm run dev`, a debug build: it serves POST /ai/tool and GET /ai/tools).
// It starts its own SITL copter and stops it at the end; it refuses to run while a real vehicle is linked.
// Each case in cases.json runs one tool as a turn would and checks:
//   - the result is not an error (unless `may_fail` or `expect_error`), and `has` paths are there;
//   - `contains` strings are in it;
//   - what the model reads is at most `max_bytes` (default 10000);
//   - no f32 noise such as 0.0010000000474974513 and no float longer than 8 decimals.
// A case with `decide` approves or rejects the card the tool held; `wait_ready` first waits until the EKF uses GPS.
// Every declared tool must have a case (agent/tests.rs checks that too).
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const BRIDGE = process.env.ARDULOOPS_BRIDGE || "http://127.0.0.1:8767";
const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : undefined;
};
const only = opt("only")?.split(",").map((s) => s.trim()).filter(Boolean);
const out = opt("out") || join(tmpdir(), "arduloops-tool-eval");
const cases = JSON.parse(readFileSync(join(here, "cases.json"), "utf8"));

async function http(method, path, body, timeoutS = 60) {
  const res = await fetch(BRIDGE + path, {
    method,
    headers: body ? { "content-type": "application/json" } : {},
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(timeoutS * 1000),
  });
  const text = await res.text();
  if (!res.ok) throw new Error(`${method} ${path}: HTTP ${res.status} ${text.slice(0, 200)}`);
  return JSON.parse(text);
}
const get = (path, t) => http("GET", path, undefined, t);
const post = (path, body, t) => http("POST", path, body, t);

/** `a.b.0.c`; a negative index counts from the end; `list[key=value]` keeps the rows where key is value. */
function pick(value, path) {
  let v = value;
  for (const part of path.split(".")) {
    if (v == null) return undefined;
    const m = part.match(/^(\w*)\[(\w+)=([^\]]*)\]$/);
    if (m) {
      v = m[1] ? v[m[1]] : v;
      v = Array.isArray(v) ? v.filter((row) => String(row?.[m[2]]) === m[3]) : undefined;
    } else v = Array.isArray(v) && /^-?\d+$/.test(part) ? v.at(Number(part)) : v[part];
  }
  return v;
}

function fill(value, vars) {
  const text = JSON.stringify(value).replace(/"\{\{(\w+)\}\}"|\{\{(\w+)\}\}/g, (m, whole, inner) => {
    const v = vars[whole || inner];
    if (v === undefined) throw new Error(`no value for {{${whole || inner}}}`);
    return whole ? JSON.stringify(v) : String(v);
  });
  return JSON.parse(text);
}

const isError = (r) => r && typeof r === "object" && (r.ok === false || (r.error != null && r.error !== ""));

/** Numbers the model reads that carry f32 noise or more decimals than any measurement has. */
function noise(text) {
  const found = [];
  for (const m of text.matchAll(/-?\d+\.(\d+)/g)) {
    const frac = m[1];
    if (/0{6,}[1-9]\d*$|9{6,}\d*$/.test(frac) || frac.length > 8) found.push(m[0]);
  }
  return [...new Set(found)].slice(0, 5);
}

/** The log id for `copter_flight` in eval/logs.local.json: its path under the logs folder. */
function localLog() {
  try {
    const path = JSON.parse(readFileSync(join(here, "..", "logs.local.json"), "utf8")).copter_flight || "";
    const m = path.replaceAll("\\", "/").match(/\/logs\/(.+\.bin)$/i);
    return m ? m[1] : undefined;
  } catch {
    return undefined;
  }
}

async function guard() {
  const s = await get("/state");
  if (s.ok && !s.simulator) throw new Error("A vehicle that is not a simulator is linked. The tool test starts and drives SITL; disconnect first.");
}

/** Until the EKF uses GPS (what arming in GUIDED needs), at most `seconds`. */
async function ready(seconds = 120) {
  const until = Date.now() + seconds * 1000;
  while (Date.now() < until) {
    const s = await get("/state").catch(() => ({}));
    if ((s.texts || []).some((t) => /EKF3 IMU0 is using GPS/.test(t))) return true;
    await new Promise((r) => setTimeout(r, 1000));
  }
  return false;
}

async function decide(chat, decision) {
  const thread = await get(`/ai/messages?chat=${encodeURIComponent(chat)}`);
  const pending = (thread.proposals || []).filter((p) => p.status === "pending");
  for (const p of pending) await post("/ai/proposal", { id: p.id, decision, lang: "en", model: "", reasoning: "", log: "" }, 120);
  return pending.length;
}

async function main() {
  await guard();
  mkdirSync(out, { recursive: true });
  const declared = (await get("/ai/tools")).map((t) => t.name);
  const covered = new Set(cases.map((c) => c.tool));
  const missing = declared.filter((n) => !covered.has(n));
  const unknown = [...covered].filter((n) => !declared.includes(n));

  // The log tools read one fixed log when eval/logs.local.json names it: each run downloads a new
  // SITL log, which would otherwise become the newest and change what the log cases read.
  const vars = {};
  const fixedLog = localLog();
  if (fixedLog) vars.file = fixedLog;
  let chat = "";
  const rows = [];
  for (const c of cases) {
    if (only && !only.includes(c.tool) && c.tool !== "skill_load") continue;
    const row = { tool: c.tool, args: c.args, checks: [] };
    const check = (name, ok, detail = "") => row.checks.push({ name, ok: !!ok, detail });
    try {
      if (c.wait_ready && !(await ready())) check("vehicle ready", false, "the EKF did not report GPS use in 120 s");
      const res = await post("/ai/tool", { name: c.tool, args: fill(c.args, vars), chat }, c.timeout_s || 90);
      chat = res.chat;
      const r = res.result;
      row.ms = res.ms;
      row.bytes = res.model_bytes;
      row.result = r;
      const text = typeof r === "string" ? r : JSON.stringify(r);
      if (c.expect_error) check("refused", isError(r), text.slice(0, 160));
      else if (!c.may_fail) check("no error", !isError(r), isError(r) ? String(r.error || r.message || "ok:false").slice(0, 200) : "");
      else if (isError(r)) row.note = `allowed failure: ${String(r.error || r.message || "ok:false").slice(0, 160)}`;
      const skipShape = c.may_fail && isError(r);
      if (!skipShape) for (const p of c.has || []) check(`has ${p}`, pick(r, p) !== undefined, "");
      for (const s of c.contains || []) check(`contains ${s}`, text.includes(s));
      const max = c.max_bytes || 10000;
      check(`≤ ${max} B to the model`, res.model_bytes <= max, String(res.model_bytes));
      const n = noise(text);
      check("no float noise", n.length === 0, n.join(" "));
      for (const [name, path] of Object.entries(c.save || {})) {
        if (name === "file" && fixedLog) continue;
        const v = pick(r, path);
        if (v !== undefined && v !== null) vars[name] = v;
      }
      if (c.decide) {
        const n = await decide(chat, c.decide);
        row.decided = `${c.decide} ${n}`;
      }
    } catch (e) {
      check("ran", false, String(e.message || e).slice(0, 200));
    }
    row.pass = row.checks.every((x) => x.ok);
    rows.push(row);
    const failed = row.checks.filter((x) => !x.ok).map((x) => `${x.name}${x.detail ? ` (${x.detail})` : ""}`);
    console.log(`${row.pass ? "PASS" : "FAIL"} ${c.tool.padEnd(22)} ${String(row.bytes ?? "-").padStart(6)} B ${String(row.ms ?? "-").padStart(6)} ms${failed.length ? " — " + failed.join("; ") : ""}${row.note ? ` · ${row.note}` : ""}`);
  }
  if (!only) {
    console.log(missing.length ? `NOT COVERED: ${missing.join(", ")}` : `All ${declared.length} declared tools have a case.`);
    if (unknown.length) console.log(`Cases for tools that are not declared: ${unknown.join(", ")}`);
  }
  const passed = rows.filter((r) => r.pass).length;
  writeFileSync(join(out, "results.json"), JSON.stringify({ rows, missing, unknown, chat }, null, 2));
  console.log(`\n${passed}/${rows.length} passed · ${join(out, "results.json")}`);
  process.exitCode = passed === rows.length && (only || (!missing.length && !unknown.length)) ? 0 : 1;
}

main().catch((e) => {
  console.error(e.message || e);
  process.exitCode = 1;
});
