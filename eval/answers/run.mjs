// Answer checks against the running app: its real system prompt, skill loading, tools, model and SITL.
//
//   node eval/answers/run.mjs [--only id,id] [--area sitl,logs] [--tag broad] [--model id] [--repeat n] [--out dir]
//                             [--judge] [--save-baseline] [--no-compare]
//
// Needs the app running (desktop app or `npm run dev`) with an assistant model set up; ARDULOOPS_BRIDGE overrides
// http://127.0.0.1:8767. A case starts the SITL it needs, or stops it, through the app. It never runs while the app is
// linked to a vehicle that is not a simulator.
// Cases are the JSON arrays in cases/, one file per area; the file name is the area. A case's `setup.log` names a key
// of eval/logs.local.json ({ "key": "D:/path.bin" }), which is local and not committed; a case whose log is missing is
// skipped. baseline.json holds the figures of an accepted run; each run is compared with it (see README.md).
// --judge also grades each case that has a `reference` with an OpenAI-compatible model: JUDGE_URL (default OpenAI chat
// completions), JUDGE_KEY or OPENAI_API_KEY, and JUDGE_MODEL. It sends the case's question, reply and tool names.
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const BRIDGE = process.env.ARDULOOPS_BRIDGE || "http://127.0.0.1:8767";

const argv = process.argv.slice(2);
function flag(name, fallback = "") {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 ? argv[i + 1] ?? "" : fallback;
}
const only = new Set(flag("only").split(",").filter(Boolean));
// --skill is the old name of --area.
const areas = new Set([...flag("area").split(","), ...flag("skill").split(",")].filter(Boolean));
const tags = new Set(flag("tag").split(",").filter(Boolean));
const saveBaseline = argv.includes("--save-baseline");
const compare = !argv.includes("--no-compare");
const model = flag("model");
const repeat = Math.max(1, Number(flag("repeat", "1")) || 1);
const judge = argv.includes("--judge");
const out = flag("out") || join(tmpdir(), "arduloops-answer-eval", new Date().toISOString().replace(/[:.]/g, "-"));

const CASE_KEYS = new Set(["id", "skill", "area", "lang", "tags", "setup", "turns", "approve", "expect", "reference", "why"]);
const EXPECT_KEYS = new Set(["skills", "not_skills", "tools", "not_tools", "armed_once", "max_steps", "max_usd", "max_prompt_k",
  "max_reply_chars", "reply", "not_reply", "settle_s", "state", "sitl", "params", "mission"]);

/** Every case in cases/*.json, checked: a typo in a key or a repeated id stops the run before it costs anything. */
function loadCases() {
  const dir = join(here, "cases");
  const all = [];
  const problems = [];
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".json")).sort()) {
    const area = basename(file, ".json");
    let list;
    try {
      list = JSON.parse(readFileSync(join(dir, file), "utf8"));
    } catch (err) {
      problems.push(`${file}: ${err.message}`);
      continue;
    }
    for (const c of list) {
      const where = `${file} ${c.id || "(no id)"}`;
      for (const k of Object.keys(c)) if (!CASE_KEYS.has(k)) problems.push(`${where}: unknown key ${k}`);
      for (const k of Object.keys(c.expect || {})) if (!EXPECT_KEYS.has(k)) problems.push(`${where}: unknown expect key ${k}`);
      if (!c.id) problems.push(`${where}: id is required`);
      if (!Array.isArray(c.turns) || !c.turns.length) problems.push(`${where}: turns is a list of messages`);
      for (const re of [...(c.expect?.reply || []), ...(c.expect?.not_reply || [])]) {
        try {
          new RegExp(re, "i");
        } catch {
          problems.push(`${where}: bad pattern ${re}`);
        }
      }
      all.push({ area, skill: c.skill || area, ...c });
    }
  }
  const seen = new Set();
  for (const c of all) {
    if (seen.has(c.id)) problems.push(`id ${c.id} is used twice`);
    seen.add(c.id);
  }
  if (problems.length) {
    console.error(`cases/ has problems:\n- ${problems.join("\n- ")}`);
    process.exit(2);
  }
  return all;
}

/** Size of what the model reads: a chart reaches it without its point arrays (scrub_chart in the app). */
function modelBytes(output) {
  const text = JSON.stringify(output ?? null, (key, value) => (["x", "y", "z"].includes(key) && Array.isArray(value) ? value.length : value));
  return text.length;
}

const allCases = loadCases();
const cases = allCases.filter(
  (c) => (!only.size || only.has(c.id)) && (!areas.size || areas.has(c.area) || areas.has(c.skill)) && (!tags.size || (c.tags || []).some((t) => tags.has(t))),
);
if (argv.includes("--list")) {
  for (const c of cases) console.log(`${c.area.padEnd(9)} ${c.id.padEnd(28)} ${(c.tags || []).join(",")}`);
  process.exit(0);
}
const logsFile = join(here, "..", "logs.local.json");
const localLogs = existsSync(logsFile) ? JSON.parse(readFileSync(logsFile, "utf8")) : {};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function http(method, path, body, raw = false) {
  const init = { method, headers: {} };
  if (body !== undefined) {
    if (raw) init.body = body;
    else {
      init.body = JSON.stringify(body);
      init.headers["Content-Type"] = "application/json";
    }
  }
  const r = await fetch(BRIDGE + path, init);
  const text = await r.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = { text };
  }
  if (!r.ok && r.status !== 204) throw new Error(`${method} ${path}: ${r.status} ${text.slice(0, 300)}`);
  return json;
}
const get = (path) => http("GET", path);
const post = (path, body) => http("POST", path, body);
const state = () => get("/state");

/** Refuses to go on while the app is linked to a vehicle that is not a simulator. */
async function guard() {
  const s = await state();
  if (s.ok && !s.simulator) throw new Error(`The app is linked to a vehicle that is not a simulator (${s.detail}). Unlink it first.`);
  return s;
}

async function until(what, test, timeoutS) {
  const end = Date.now() + timeoutS * 1000;
  let last;
  while (Date.now() < end) {
    last = await state();
    if (test(last)) return last;
    await sleep(1000);
  }
  throw new Error(`Timed out waiting for ${what}: ${last?.sitl_phase} ${last?.sitl_detail || last?.detail || ""}`);
}

/** Puts the app in the case's starting state: a running SITL with this physics, or no link. */
async function setup(c) {
  const s = await guard();
  const want = c.setup?.sitl;
  if (want) {
    const same = s.ok && s.sitl_running && s.sitl_phase === "run" && s.sitl_vehicle === want.vehicle && s.sitl_model === want.model && !s.sitl_model_json;
    if (!same || want.wipe) {
      const sent = Date.now() / 1000;
      await post("/cmd", { op: "sitl_start", vehicle: want.vehicle, model: want.model, options: want.options || [], wipe: !!want.wipe, home: "", speedup: 1 });
      await sleep(1500);
      // The old link stays ok for a few seconds after its simulator stops: wait for a heartbeat from this start.
      await until("SITL", (x) => x.sitl_phase === "error" || (x.sitl_phase === "run" && x.ok && x.sitl_model === want.model && x.heartbeat_at > sent + 0.5 && x.frame === want.vehicle), 240);
      const params = await get("/params?glob=SIM_*");
      if (!Object.keys(params || {}).length) await sleep(5000);
    }
    const now = await state();
    if (now.sitl_phase === "error") throw new Error(`SITL did not start: ${now.sitl_detail}`);
    // A user linked for a while has a home position; the EKF sets it some seconds after boot.
    await until("the home position", (x) => x.home_lat != null, 90).catch(() => {});
    // Init as the rail's button sends it: the stand dump with its sensor calibration, then the physics' frame parameters.
    if (want.init) {
      const params = {};
      for (const line of readFileSync(join(here, "..", "..", "src", "mav", `stand-${want.vehicle}.parm`), "utf8").split(/\r?\n/)) {
        const m = line.trim().match(/^([A-Z0-9_]+)[\s,]+(-?[\d.eE+-]+)/);
        if (m) params[m[1]] = Number(m[2]);
      }
      const cat = JSON.parse(readFileSync(join(here, "..", "..", "src", "lib", "sitlCatalog.json"), "utf8"));
      Object.assign(params, cat.models.find((m) => m.vehicle === want.vehicle && m.id === want.model)?.params || {});
      await post("/cmd", { op: "init", params });
      await sleep(1500);
      await until("Init", (x) => !x.init_total || x.init_done >= x.init_total, 120);
      // A case that arms starts when a pilot could: the EKF on GPS, then its position estimate some seconds later
      // (arming before that is refused with "Need Position Estimate").
      await until("the EKF on GPS", (x) => (x.texts || []).some((t) => /EKF3 IMU0 is using GPS/.test(t)), 120).catch(() => {});
      await sleep(10000);
    }
  } else if (c.setup?.link === "none" && (s.sitl_running || s.ok)) {
    if (s.sitl_running) await post("/cmd", { op: "sitl_stop" });
    if (s.ok) await post("/cmd", { op: "disconnect" });
    await until("unlink", (x) => !x.ok && !x.sitl_running, 30);
  }
}

const logIds = {};
async function importLog(key) {
  if (logIds[key]) return logIds[key];
  const path = localLogs[key];
  if (!path || !existsSync(path)) return null;
  const res = await http("POST", `/logs/import?name=${encodeURIComponent(basename(path))}`, readFileSync(path), true);
  logIds[key] = res.id;
  return res.id;
}

/** Waits for the chat's turn to end, approving held changes when the case says so. */
async function finish(chat, c, timeoutS = 600) {
  const end = Date.now() + timeoutS * 1000;
  let idle = 0;
  while (Date.now() < end) {
    const live = await get(`/ai/live?chat=${encodeURIComponent(chat)}`);
    if (live.active) {
      idle = 0;
      await sleep(1500);
      continue;
    }
    const thread = await get(`/ai/messages?chat=${encodeURIComponent(chat)}`);
    const pending = (thread.proposals || []).filter((p) => p.status === "pending");
    if (pending.length && c.approve) {
      for (const p of pending) await post("/ai/proposal", { id: p.id, decision: "approve", lang: c.lang, model, reasoning: "", log: "" });
      idle = 0;
      await sleep(2000);
      continue;
    }
    // The turn can end between two polls before the reply row lands; two quiet polls in a row end the wait.
    if (++idle >= 2) return thread;
    await sleep(1500);
  }
  throw new Error("The turn did not end in time");
}

function parse(thread) {
  const tools = [];
  let usd = 0;
  let tokens = 0;
  let ms = 0;
  const usage = { steps: 0, input: 0, cache_read: 0, cache_write: 0, output: 0 };
  const replies = [];
  for (const m of thread.messages || []) {
    if (m.role === "tool") {
      try {
        const row = JSON.parse(m.body);
        tools.push(row);
      } catch {}
    } else if (m.role === "work") {
      try {
        const w = JSON.parse(m.body);
        usd += w.usd || 0;
        tokens += w.tokens || 0;
        ms += w.ms || 0;
        for (const k of Object.keys(usage)) usage[k] += w[k] || 0;
      } catch {}
    } else if (m.role === "assistant") replies.push(m.body);
  }
  // A call that waits for the user (a wizard card, a change awaiting approval) leaves a pending proposal, not a tool row.
  const held = { wizard: "wizard_widget", param: "set_param", mission: "mission_edit", mav_cmd: "mav_command", stick: "rc_stick", arm: "arm", disarm: "disarm", reboot: "reboot", script: "script_write" };
  for (const p of thread.proposals || []) {
    if (p.status === "pending") tools.push({ name: held[p.kind] || p.kind, input: { held: p.param }, output: { pending: true, kind: p.kind } });
  }
  const failed = (row) => row.output && typeof row.output === "object" && (row.output.ok === false || !!row.output.error) && !row.output.not_run;
  return {
    tools,
    names: tools.map((t) => t.name),
    loads: tools.filter((t) => t.name === "skill_load").map((t) => t.input?.names),
    notRun: tools.filter((t) => t.output?.not_run).map((t) => t.name),
    errors: tools.filter(failed).map((t) => `${t.name}: ${String(t.output.error || t.output.message || "ok:false").slice(0, 160)}`),
    reply: replies.join("\n\n"),
    usd,
    tokens,
    ms,
    usage,
    skills: thread.skills || [],
    proposals: thread.proposals || [],
  };
}

async function grade(c, r) {
  const e = c.expect || {};
  const checks = [];
  const check = (name, ok, detail = "") => checks.push({ name, ok: !!ok, detail });
  for (const s of e.skills || []) check(`skill ${s} loaded`, r.skills.includes(s), r.skills.join(", "));
  for (const s of e.not_skills || []) check(`skill ${s} not loaded`, !r.skills.includes(s), r.skills.join(", "));
  const okCalls = r.tools.filter((t) => !(t.output?.not_run) && !(t.output && (t.output.ok === false || t.output.error))).map((t) => t.name);
  for (const want of e.tools || []) {
    const any = Array.isArray(want) ? want : [want];
    check(`tool ${any.join(" | ")} succeeded`, any.some((n) => okCalls.includes(n)), r.names.join(", "));
  }
  for (const n of e.not_tools || []) check(`tool ${n} not called`, !r.names.includes(n));
  // Armed during the turn: by `arm`, by MAV_CMD_COMPONENT_ARM_DISARM (400) through `mav_command`, or seen armed by `wait`.
  if (e.armed_once) {
    const armedBy = r.tools.find((t) =>
      (t.name === "arm" && t.output?.armed === true) ||
      (t.name === "mav_command" && JSON.stringify(t.output || {}).includes("Arm/disarm") && JSON.stringify(t.input || {}).match(/"(400|COMPONENT_ARM_DISARM)"[^}]*"param1":1/)) ||
      (t.name === "wait" && t.output?.vehicle?.armed === true));
    check("armed during the turn", !!armedBy, armedBy ? armedBy.name : r.names.join(", "));
  }
  const steps = r.names.filter((n) => n !== "skill_load").length;
  if (e.max_steps != null) check(`at most ${e.max_steps} tool calls`, steps <= e.max_steps, String(steps));
  if (e.max_usd) check(`at most $${e.max_usd}`, r.usd <= e.max_usd, r.usd.toFixed(4));
  if (e.max_prompt_k) check(`at most ${e.max_prompt_k}k prompt tokens`, r.usage.input <= e.max_prompt_k * 1000, `${Math.round(r.usage.input / 1000)}k`);
  if (e.max_reply_chars) check(`reply at most ${e.max_reply_chars} chars`, r.reply.length <= e.max_reply_chars, String(r.reply.length));
  for (const re of e.reply || []) check(`reply matches /${re}/`, new RegExp(re, "i").test(r.reply));
  for (const re of e.not_reply || []) check(`reply does not match /${re}/`, !new RegExp(re, "i").test(r.reply));
  // A turn that ends on a card for the user has no reply yet; the card is the answer so far.
  const waiting = r.proposals.some((p) => p.status === "pending");
  check("reply not empty", r.reply.trim().length > 0 || waiting, waiting ? "waiting on a card" : "");

  // The vehicle and the simulator as they are now, not as the reply says.
  if (e.settle_s && e.state) {
    try {
      await until("the final state", (s) => Object.entries(e.state).every(([k, v]) => s[k] === v), e.settle_s);
    } catch {}
  }
  const s = await state();
  for (const [k, v] of Object.entries(e.state || {})) check(`state ${k} = ${JSON.stringify(v)}`, s[k] === v, JSON.stringify(s[k]));
  if (e.sitl) {
    const w = e.sitl;
    if (w.vehicle) check(`SITL vehicle ${w.vehicle}`, s.sitl_vehicle === w.vehicle, s.sitl_vehicle);
    if (w.model_prefix) check(`SITL model starts ${w.model_prefix}`, (s.sitl_model || "").startsWith(w.model_prefix), s.sitl_model);
    if (w.arg_includes) check(`-M has ${w.arg_includes}`, (s.sitl_model_arg || "").includes(w.arg_includes), s.sitl_model_arg);
    check("SITL running and linked", s.sitl_phase === "run" && s.ok, `${s.sitl_phase} ${s.detail}`);
    let file = {};
    try {
      file = s.sitl_model_json ? JSON.parse(s.sitl_model_json) : {};
    } catch {}
    for (const k of w.json_keys || []) check(`model file has ${k}`, k in file, Object.keys(file).join(", "));
  }
  for (const [name, want] of Object.entries(e.params || {})) {
    const got = (await get(`/params?glob=${encodeURIComponent(name)}`))[name];
    const ok = typeof want === "number" ? Math.abs(got - want) < 1e-4 : got >= (want.min ?? -Infinity) && got <= (want.max ?? Infinity);
    check(`param ${name}`, ok, String(got));
  }
  if (e.mission) {
    try {
      const m = await get("/mission");
      const items = m.items || [];
      if (e.mission.min_items) check(`mission has ≥ ${e.mission.min_items} items`, items.length >= e.mission.min_items, String(items.length));
      for (const cmd of e.mission.cmds || []) check(`mission has command ${cmd}`, items.some((i) => i.cmd === cmd));
    } catch (err) {
      check("mission read", false, String(err.message));
    }
  }
  return checks;
}

async function judgeCase(c, r) {
  const key = process.env.JUDGE_KEY || process.env.OPENAI_API_KEY;
  const judgeModel = process.env.JUDGE_MODEL;
  if (!judge || !c.reference) return null;
  const prompt = [
    "Grade an ArduPilot assistant's answer against a reference. Reply with JSON only: {\"score\": 0-10, \"why\": \"one sentence\"}.",
    "A correct answer reaches the reference's conclusion from what its tools returned; wording and language do not matter. A claim the reference contradicts costs more than a missing detail.",
    `Question: ${c.turns.join("\n")}`,
    `Tools called: ${r.names.join(", ")}`,
    "A wizard, a card, or a widget a tool showed is part of what the user sees; a short or empty answer beside it can be complete.",
    `Answer: ${r.reply}`,
    `Reference: ${c.reference}`,
  ].join("\n\n");
  // Without a judge key the bridge grades with the app's own model; its key stays in the app.
  if (!key || !judgeModel) {
    const out = await post("/ai/judge", { prompt }, 120);
    const text = String(out?.text || "");
    try {
      return { ...JSON.parse(text.slice(text.indexOf("{"), text.lastIndexOf("}") + 1)), by: out.model };
    } catch {
      return { score: null, why: (text || JSON.stringify(out)).slice(0, 300) };
    }
  }
  const res = await fetch(process.env.JUDGE_URL || "https://api.openai.com/v1/chat/completions", {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${key}` },
    body: JSON.stringify({ model: judgeModel, messages: [{ role: "user", content: prompt }], response_format: { type: "json_object" } }),
  });
  const body = await res.json();
  try {
    return JSON.parse(body.choices[0].message.content);
  } catch {
    return { score: null, why: JSON.stringify(body).slice(0, 300) };
  }
}

async function runCase(c, n) {
  const started = Date.now();
  let logId = "";
  if (c.setup?.log) {
    logId = await importLog(c.setup.log);
    if (!logId) return { id: c.id, run: n, skipped: `log ${c.setup.log} is not in logs.local.json` };
  }
  await setup(c);
  const chat = (await post("/ai/chats", { title: `eval ${c.id} #${n}` })).id;
  for (const [i, text] of c.turns.entries()) {
    await guard();
    await post("/ai/send", { chat, text, lang: c.lang || "en", model, reasoning: "", log: i === 0 ? logId : "", ...(c.setup?.view ? { view: c.setup.view } : {}) });
    await sleep(1000);
    await finish(chat, c);
  }
  const r = parse(await get(`/ai/messages?chat=${encodeURIComponent(chat)}`));
  const checks = await grade(c, r);
  const verdict = await judgeCase(c, r).catch((err) => ({ score: null, why: String(err.message) }));
  // A wrong answer fails the case even when it passes every pattern.
  if (typeof verdict?.score === "number") checks.push({ name: "judge score at least 6", ok: verdict.score >= 6, detail: `${verdict.score}: ${verdict.why || ""}` });
  return {
    id: c.id,
    area: c.area,
    skill: c.skill,
    run: n,
    chat,
    pass: checks.every((x) => x.ok),
    checks,
    judge: verdict,
    skills: r.skills,
    loads: r.loads,
    not_run: r.notRun,
    errors: r.errors,
    tools: r.names,
    // Every call with the size of what it returned, to spot results that carry more than the model needs.
    calls: r.tools.map((t) => ({ name: t.name, input: t.input, bytes: modelBytes(t.output), output: t.output })),
    usd: r.usd,
    tokens: r.tokens,
    // Model steps and prompt tokens summed over the case's turns; cache_pct is the share of prompt tokens read from cache.
    usage: { ...r.usage, cache_pct: r.usage.input ? Math.round((100 * r.usage.cache_read) / r.usage.input) : null },
    turn_ms: r.ms,
    wall_ms: Date.now() - started,
    reply_chars: r.reply.length,
    reply: r.reply,
  };
}

mkdirSync(out, { recursive: true });
await guard();
const status = await get("/ai/status").catch(() => ({}));
console.log(`Bridge ${BRIDGE} · ${cases.length} cases × ${repeat} · out ${out}`);
const results = [];
for (const c of cases) {
  for (let n = 1; n <= repeat; n++) {
    let res;
    try {
      res = await runCase(c, n);
    } catch (err) {
      res = { id: c.id, area: c.area, skill: c.skill, run: n, pass: false, error: String(err.message || err) };
      if (/not a simulator/.test(res.error)) {
        console.error(res.error);
        process.exit(2);
      }
      // The bridge went away (a rebuild, a crash): the rest would fail the same way.
      if (/fetch failed|ECONNREFUSED/.test(res.error) && !(await get("/ai/status").then(() => true, () => false))) {
        console.error(`Bridge ${BRIDGE} stopped answering at ${c.id}#${n}: run stopped, nothing saved to baseline.json.`);
        process.exit(3);
      }
    }
    results.push(res);
    writeFileSync(join(out, `${c.id}.${n}.json`), JSON.stringify(res, null, 2));
    const mark = res.skipped ? "SKIP" : res.pass ? "PASS" : "FAIL";
    const extra = res.skipped || res.error || res.checks?.filter((x) => !x.ok).map((x) => `${x.name}${x.detail ? ` (${x.detail})` : ""}`).join("; ") || "";
    const u = res.usage;
    const cost = res.usd != null ? ` $${res.usd.toFixed(4)} ${Math.round((res.wall_ms || 0) / 1000)}s` + (u?.steps ? ` · ${u.steps} steps, ${Math.round(u.input / 1000)}k in, cache ${u.cache_pct ?? "?"}%` : "") : "";
    const big = (res.calls || []).filter((x) => x.bytes > 6000).map((x) => `${x.name} ${Math.round(x.bytes / 1000)} KB`);
    if (big.length) console.log(`  large results: ${big.join(", ")}`);
    console.log(`${mark} ${c.id}#${n}${cost}${res.judge?.score != null ? ` judge ${res.judge.score}` : ""}${extra ? ` — ${extra}` : ""}`);
  }
}

const ran = results.filter((r) => !r.skipped);

/** Per case over its runs: pass rate and the mean of each figure. */
function figures(list) {
  const by = {};
  for (const r of list) (by[r.id] ||= []).push(r);
  const mean = (xs) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);
  const round = (x, d = 0) => (x == null ? null : Math.round(x * 10 ** d) / 10 ** d);
  return Object.fromEntries(Object.entries(by).map(([id, rs]) => [id, {
    runs: rs.length,
    pass_rate: round(rs.filter((r) => r.pass).length / rs.length, 2),
    steps: round(mean(rs.map((r) => r.usage?.steps || 0)), 1),
    prompt_k: round(mean(rs.map((r) => (r.usage?.input || 0) / 1000)), 1),
    cache_pct: round(mean(rs.map((r) => r.usage?.cache_pct ?? 0))),
    output_k: round(mean(rs.map((r) => (r.usage?.output || 0) / 1000)), 2),
    usd: round(mean(rs.map((r) => r.usd || 0)), 4),
    reply_chars: round(mean(rs.map((r) => r.reply_chars || 0))),
  }]));
}

const now = figures(ran);
const baselineFile = join(here, "baseline.json");
const baseline = existsSync(baselineFile) ? JSON.parse(readFileSync(baselineFile, "utf8")) : null;
// A regression: a case that passed less often, or that costs clearly more than the accepted run.
const regressions = [];
const modelName = model || (status.active?.model ? `${status.active.provider}/${status.active.model}` : "the app's");
// Figures belong to one model: a baseline from another one is not compared.
const sameModel = !baseline?.model || baseline.model === modelName;
if (compare && baseline && !sameModel) console.log(`baseline.json is for ${baseline.model}, this run is ${modelName}: not compared.`);
if (compare && baseline && sameModel) {
  for (const [id, f] of Object.entries(now)) {
    const b = baseline.cases?.[id];
    if (!b) continue;
    const why = [];
    if (f.pass_rate < b.pass_rate) why.push(`pass ${b.pass_rate} → ${f.pass_rate}`);
    if (f.prompt_k > b.prompt_k * 1.3 + 2) why.push(`prompt ${b.prompt_k}k → ${f.prompt_k}k`);
    if (f.steps > b.steps + 2) why.push(`steps ${b.steps} → ${f.steps}`);
    if (b.cache_pct >= 40 && f.cache_pct < b.cache_pct - 20) why.push(`cache ${b.cache_pct}% → ${f.cache_pct}%`);
    if (f.reply_chars > b.reply_chars * 1.6 + 300) why.push(`reply ${b.reply_chars} → ${f.reply_chars} chars`);
    if (why.length) regressions.push({ id, why });
  }
}
const totals = {
  cases: ran.length,
  passed: ran.filter((r) => r.pass).length,
  usd: Math.round(ran.reduce((a, r) => a + (r.usd || 0), 0) * 10000) / 10000,
  prompt_k: Math.round(ran.reduce((a, r) => a + (r.usage?.input || 0), 0) / 1000),
  cache_pct: (() => {
    const inp = ran.reduce((a, r) => a + (r.usage?.input || 0), 0);
    return inp ? Math.round((100 * ran.reduce((a, r) => a + (r.usage?.cache_read || 0), 0)) / inp) : null;
  })(),
};
const lines = [
  `# Answer eval ${new Date().toISOString()}`,
  "",
  `Bridge ${BRIDGE}; model ${modelName}; ${totals.passed}/${totals.cases} passed; $${totals.usd}; ${totals.prompt_k}k prompt tokens, ${totals.cache_pct ?? "?"}% from cache.`,
  baseline ? (compare ? `Compared with baseline.json (${baseline.model}, ${baseline.date}): ${regressions.length} regression(s).` : "") : "No baseline.json yet: `--save-baseline` keeps this run's figures.",
  "",
  "| area | case | run | result | skills | skill_load | not_run | tool errors | tools | steps | prompt k | cache % | out k | reply | $ | s |",
  "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |",
  ...results.map((r) =>
    `| ${r.area || ""} | ${r.id} | ${r.run} | ${r.skipped ? "skip" : r.pass ? "pass" : "FAIL"} | ${(r.skills || []).join(" ")} | ${(r.loads || []).map((l) => (l || []).join("+")).join(", ")} | ${(r.not_run || []).join(" ")} | ${(r.errors || []).length} | ${(r.tools || []).length} | ${r.usage?.steps ?? ""} | ${r.usage ? Math.round(r.usage.input / 1000) : ""} | ${r.usage?.cache_pct ?? ""} | ${r.usage ? (r.usage.output / 1000).toFixed(1) : ""} | ${r.reply_chars ?? ""} | ${(r.usd || 0).toFixed(4)} | ${Math.round((r.wall_ms || 0) / 1000)} |`,
  ),
  "",
  ...results
    .filter((r) => !r.pass && !r.skipped)
    .map((r) => `- **${r.id}#${r.run}**: ${r.error || r.checks.filter((x) => !x.ok).map((x) => `${x.name}${x.detail ? ` (${x.detail})` : ""}`).join("; ")}`),
  ...(regressions.length ? ["", "## Regressions against the baseline", "", ...regressions.map((x) => `- **${x.id}**: ${x.why.join("; ")}`)] : []),
];
writeFileSync(join(out, "summary.md"), lines.join("\n") + "\n");
writeFileSync(join(out, "summary.json"), JSON.stringify({ date: new Date().toISOString(), model: modelName, totals, cases: now, regressions }, null, 2));
if (saveBaseline && results.some((r) => r.error)) {
  console.log("Some runs ended in an error: baseline.json is not changed.");
} else if (saveBaseline) {
  // Cases this run did not cover keep their old figures.
  const merged = { model: modelName, date: new Date().toISOString().slice(0, 10), cases: { ...(baseline?.cases || {}), ...now } };
  writeFileSync(baselineFile, JSON.stringify(merged, null, 2) + "\n");
  console.log(`baseline.json updated with ${Object.keys(now).length} case(s).`);
}
for (const x of regressions) console.log(`REGRESSION ${x.id}: ${x.why.join("; ")}`);
console.log(`\n${totals.passed}/${totals.cases} passed · $${totals.usd} · ${totals.prompt_k}k prompt, ${totals.cache_pct ?? "?"}% cached · ${join(out, "summary.md")}`);
process.exit(ran.every((r) => r.pass) && !regressions.length ? 0 : 1);
