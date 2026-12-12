// Log analysis regression check: every log tool on every log, against a saved baseline.
//
//   node eval/logs/run.mjs check                  dump this tree and compare with the baselines
//   node eval/logs/run.mjs baseline [--ref TAG]   dump TAG (default: this tree) and save it as the baseline
//   node eval/logs/run.mjs diff <base> <new>      compare two dump folders
//
// Corpus: the SITL test logs (src-tauri/src/dflog/testdata/sitl) and the folders in
// eval/logs/corpus.local.json, which is not committed (corpus.local.example.json shows the shape).
// The SITL baseline is committed in eval/logs/baseline/; the baseline of local logs stays in
// eval/logs/baseline.local/, because those logs hold positions and board serial numbers.
// The dump is the ignored Rust test dflog::corpus_dump::log_corpus_dump (src-tauri/src/dflog/corpus.rs).
// See eval/logs/README.md.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync, appendFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : undefined;
};
const SITL_BASE = join(here, "baseline");
const LOCAL_BASE = join(here, "baseline.local");
const OUT = join(here, "out.local");

// The Common Controls manifest: without it the lib test exe exits with 0xc0000139 on Windows.
const MANIFEST = process.platform === "win32"
  ? ["-C", "link-arg=/MANIFEST:EMBED", "-C", "link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"]
  : [];

function corpus(tree) {
  const entries = [["sitl", join(tree, "src-tauri/src/dflog/testdata/sitl")]];
  const file = join(here, "corpus.local.json");
  if (existsSync(file)) {
    for (const [label, dir] of Object.entries(JSON.parse(readFileSync(file, "utf8")))) entries.push([label, dir]);
  }
  return entries;
}

function newestExe(tree) {
  const deps = join(tree, "src-tauri/target/debug/deps");
  const exes = readdirSync(deps)
    .filter((f) => /^arduloops_lib-[0-9a-f]+(\.exe)?$/.test(f))
    .map((f) => join(deps, f))
    .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
  if (!exes.length) throw new Error(`no test exe in ${deps}`);
  return exes[0];
}

function dump(tree, out) {
  console.log(`build ${tree}`);
  execFileSync("cargo", ["rustc", "--lib", "--profile", "test", "--", ...MANIFEST], { cwd: join(tree, "src-tauri"), stdio: "inherit" });
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const entries = corpus(tree);
  console.log(`dump ${entries.map(([l, d]) => `${l}=${d}`).join(" ")}`);
  execFileSync(newestExe(tree), ["corpus_dump::log_corpus_dump", "--ignored", "--nocapture", "--test-threads", "1"], {
    stdio: ["ignore", "inherit", "inherit"],
    env: { ...process.env, ARDULOOPS_CORPUS: entries.map(([l, d]) => `${l}=${d}`).join(";"), ARDULOOPS_CORPUS_OUT: out },
  });
}

/** A worktree at `ref` with this tree's corpus.rs added, so an old tag can be dumped. */
function withRef(ref, fn) {
  const dir = join(tmpdir(), `arduloops-logs-${ref.replace(/[^\w.-]/g, "_")}`);
  if (!existsSync(dir)) execFileSync("git", ["worktree", "add", "--detach", dir, ref], { cwd: root, stdio: "inherit" });
  const dflog = join(dir, "src-tauri/src/dflog");
  copyFileSync(join(root, "src-tauri/src/dflog/corpus.rs"), join(dflog, "corpus.rs"));
  const mod = readFileSync(join(dflog, "mod.rs"), "utf8");
  if (!mod.includes('include!("corpus.rs")')) appendFileSync(join(dflog, "mod.rs"), '\ninclude!("corpus.rs");\n');
  try {
    return fn(dir);
  } finally {
    if (!args.includes("--keep")) execFileSync("git", ["worktree", "remove", "--force", dir], { cwd: root, stdio: "inherit" });
  }
}

function files(dir, base = dir, out = []) {
  if (!existsSync(dir)) return out;
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) files(p, base, out);
    else if (name.endsWith(".json") && name !== "_timing.json") out.push(relative(base, p).replace(/\\/g, "/"));
  }
  return out;
}

/** Split a dump into the committed SITL part and the local part. */
function save(from) {
  for (const [dest, keep] of [[SITL_BASE, (f) => f.startsWith("sitl/")], [LOCAL_BASE, (f) => !f.startsWith("sitl/")]]) {
    rmSync(dest, { recursive: true, force: true });
    for (const f of files(from).filter(keep)) {
      mkdirSync(dirname(join(dest, f)), { recursive: true });
      copyFileSync(join(from, f), join(dest, f));
    }
  }
  const timing = join(from, "_timing.json");
  if (existsSync(timing)) copyFileSync(timing, join(LOCAL_BASE, "_timing.json"));
}

// ---- diff ----

const close = (a, b) => a === b || Math.abs(a - b) <= 1e-6 * Math.max(1, Math.abs(a), Math.abs(b));

/** Paths that differ; arrays of objects are compared by index. */
function walk(a, b, path, out) {
  if (typeof a === "number" && typeof b === "number") {
    if (!close(a, b)) out.push([path, a, b]);
    return;
  }
  if (a && b && typeof a === "object" && typeof b === "object" && Array.isArray(a) === Array.isArray(b)) {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const k of keys) walk(a[k], b[k], Array.isArray(a) ? `${path}[${k}]` : path ? `${path}.${k}` : k, out);
    return;
  }
  if (JSON.stringify(a) !== JSON.stringify(b)) out.push([path, a, b]);
}

const short = (v) => {
  const s = v === undefined ? "∅" : JSON.stringify(v);
  return s.length > 120 ? s.slice(0, 117) + "…" : s;
};

/** Audit issues as "severity category: message" lines with numbers masked, to match them across versions. */
function issues(audit) {
  const list = audit?.verdict?.issues || [];
  return new Set(list.map((i) => `${i.severity} ${i.category}: ${String(i.message || i.text || "").replace(/-?\d+(\.\d+)?/g, "#")}`));
}

function diff(baseDir, newDir) {
  const a = new Set(files(baseDir));
  const b = new Set(files(newDir));
  const report = { only_base: [...a].filter((f) => !b.has(f)), only_new: [...b].filter((f) => !a.has(f)), tools: {}, logs: {} };
  const both = [...a].filter((f) => b.has(f)).sort();
  for (const f of both) {
    const A = JSON.parse(readFileSync(join(baseDir, f), "utf8"));
    const B = JSON.parse(readFileSync(join(newDir, f), "utf8"));
    for (const tool of new Set([...Object.keys(A), ...Object.keys(B)])) {
      const t = (report.tools[tool] ||= { logs: 0, changed: 0, broke: [], fixed: [], panics: [], paths: {}, added: {}, removed: {} });
      t.logs++;
      const x = A[tool], y = B[tool];
      const okA = x && !x.panic && x.ok !== false, okB = y && !y.panic && y.ok !== false;
      if (y?.panic) t.panics.push(`${f}: ${y.panic}`);
      if (okA && !okB) t.broke.push(`${f}: ${short(y?.error || y?.panic)}`);
      if (!okA && okB) t.fixed.push(`${f}: was ${short(x?.error || x?.panic)}`);
      const d = [];
      walk(x, y, "", d);
      if (!d.length) continue;
      t.changed++;
      for (const [p, va, vb] of d) {
        const key = p.replace(/\[\d+\]/g, "[]");
        const e = (t.paths[key] ||= { n: 0, ex: [] });
        e.n++;
        if (e.ex.length < 3) e.ex.push(`${f}: ${short(va)} → ${short(vb)}`);
      }
      if (tool === "audit") {
        const ia = issues(x), ib = issues(y);
        for (const s of ib) if (!ia.has(s)) (t.added[s] ||= []).push(f);
        for (const s of ia) if (!ib.has(s)) (t.removed[s] ||= []).push(f);
      }
    }
  }
  return report;
}

function print(report) {
  const lines = [];
  if (report.only_base.length) lines.push(`Only in baseline: ${report.only_base.join(", ")}`);
  if (report.only_new.length) lines.push(`Only in new: ${report.only_new.join(", ")}`);
  for (const [tool, t] of Object.entries(report.tools)) {
    lines.push(`\n## ${tool}: ${t.changed} of ${t.logs} logs changed`);
    for (const s of t.panics) lines.push(`  PANIC ${s}`);
    for (const s of t.broke) lines.push(`  BROKE ${s}`);
    for (const s of t.fixed) lines.push(`  FIXED ${s}`);
    for (const [s, fs] of Object.entries(t.added).sort((p, q) => q[1].length - p[1].length)) lines.push(`  + ${s}  (${fs.length}: ${fs.slice(0, 3).join(", ")})`);
    for (const [s, fs] of Object.entries(t.removed).sort((p, q) => q[1].length - p[1].length)) lines.push(`  - ${s}  (${fs.length}: ${fs.slice(0, 3).join(", ")})`);
    for (const [p, e] of Object.entries(t.paths).sort((p, q) => q[1].n - p[1].n)) {
      lines.push(`  ${p}  ×${e.n}`);
      for (const ex of e.ex) lines.push(`      ${ex}`);
    }
  }
  return lines.join("\n");
}

function merged(dir) {
  // A baseline is the committed SITL part plus the local part.
  const tmp = join(OUT, "baseline");
  rmSync(tmp, { recursive: true, force: true });
  for (const src of [SITL_BASE, LOCAL_BASE]) {
    for (const f of files(src)) {
      mkdirSync(dirname(join(tmp, f)), { recursive: true });
      copyFileSync(join(src, f), join(tmp, f));
    }
  }
  return tmp;
}

const cmd = args[0];
if (cmd === "baseline") {
  const ref = opt("ref");
  const out = join(OUT, "dump-baseline");
  if (ref) withRef(ref, (tree) => dump(tree, out));
  else dump(root, out);
  save(out);
  console.log(`saved ${SITL_BASE} and ${LOCAL_BASE}`);
} else if (cmd === "check") {
  const out = join(OUT, "current");
  if (!args.includes("--no-dump")) dump(root, out);
  const report = diff(merged(), out);
  const text = print(report);
  writeFileSync(join(OUT, "report.txt"), text);
  writeFileSync(join(OUT, "report.json"), JSON.stringify(report, null, 1));
  console.log(text);
  console.log(`\nreport: ${join(OUT, "report.txt")}`);
} else if (cmd === "diff") {
  console.log(print(diff(args[1], args[2])));
} else {
  console.log("usage: node eval/logs/run.mjs check | baseline [--ref TAG] [--keep] | diff <base> <new>");
  process.exit(2);
}
