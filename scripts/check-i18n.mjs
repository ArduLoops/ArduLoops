import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "src");

function walk(dir) {
  const out = [];
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, ent.name);
    if (ent.isDirectory()) out.push(...walk(p));
    else if (/\.(ts|tsx)$/.test(ent.name)) out.push(p);
  }
  return out;
}

// uk_starters.ts, uk_mission.ts, uk_sitl.ts, uk_tools.ts, uk_findings.ts and uk_rover.ts are merged into uk (uk.ts), so their keys count as uk keys.
const ukSrc = ["uk.ts", "uk_starters.ts", "uk_mission.ts", "uk_sitl.ts", "uk_tools.ts", "uk_findings.ts", "uk_rover.ts"].map((f) => readFileSync(join(root, "i18n", f), "utf8")).join("\n");
const ukKeys = new Set();
{
  const re = /(?:^|\n)\s*(?:(\w+)|"((?:\\.|[^"\\])*)")\s*:/g;
  let m;
  while ((m = re.exec(ukSrc))) ukKeys.add(m[1] || m[2].replace(/\\"/g, '"'));
}

const used = new Set();
const tRe = /\bt\(\s*"((?:\\.|[^"\\])*)"/g;
// The two phrases of a choice: t(rover ? "Drive here" : "Fly here").
const pickRe = /\bt\((?:[^()"?]|"[^"\n]*"(?=\s*[|&)?])|\([^()]*\))*\?\s*"((?:\\.|[^"\\])*)"\s*:\s*"((?:\\.|[^"\\])*)"\s*[,)]/g;
for (const file of walk(root)) {
  if (/i18n\/uk(_starters|_mission|_sitl|_tools|_findings|_rover)?\.ts$/.test(file.replace(/\\/g, "/"))) continue;
  const src = readFileSync(file, "utf8");
  tRe.lastIndex = 0;
  let m;
  while ((m = tRe.exec(src))) used.add(m[1].replace(/\\"/g, '"'));
  for (const pick of src.matchAll(pickRe)) for (const phrase of [pick[1], pick[2]]) if (phrase) used.add(phrase.replace(/\\"/g, '"'));
}

for (const rel of ["cascade.ts", "mav/axis.ts", "plane/cascade.ts", "rover/cascade.ts"]) {
  const src = readFileSync(join(root, rel), "utf8");
  const re = /(?:title|kind|unit|does|trap|more|name|rateName):\s*"((?:\\.|[^"\\])*)"/g;
  let m;
  while ((m = re.exec(src))) {
    if (m[1].length > 1) used.add(m[1]);
  }
}
{
  // Assistant starters: every phrase is a literal after `label:` or `text:`.
  const src = readFileSync(join(root, "i18n/starters.ts"), "utf8");
  const re = /(?:label|text):\s*"((?:\\.|[^"\\])*)"/g;
  let m;
  while ((m = re.exec(src))) used.add(m[1].replace(/\\"/g, '"'));
}
{
  // Names of the assistant's tools in the chat's steps.
  const src = readFileSync(join(root, "lib/toolLabels.ts"), "utf8");
  for (const m of src.matchAll(/label:\s*"((?:\\.|[^"\\])*)"/g)) used.add(m[1]);
}
{
  const src = readFileSync(join(root, "lib/traces.ts"), "utf8");
  const re = /(?:title|hint):\s*"((?:\\.|[^"\\])*)"/g;
  let m;
  while ((m = re.exec(src))) used.add(m[1]);
  // The pane helpers take the hint as an argument: every sentence in the file is one.
  for (const h of src.matchAll(/"((?:\\.|[^"\\\n])* (?:\\.|[^"\\\n])*\.)"/g)) used.add(h[1]);
}
{
  const src = readFileSync(join(root, "mav/sim.ts"), "utf8");
  const re = /(?:title|label):\s*"((?:\\.|[^"\\])*)"/g;
  let m;
  while ((m = re.exec(src))) used.add(m[1]);
}
{
  for (const rel of ["cascade.ts", "plane/cascade.ts", "rover/cascade.ts"]) {
    const src = readFileSync(join(root, rel), "utf8");
    const re = /(?:EDGES|LAYERS|layersOf|BAND_LABEL)[\s\S]*?;/g;
    const blocks = src.match(re) || [];
    const lab = /label:\s*"((?:\\.|[^"\\])*)"/g;
    for (const block of blocks) {
      lab.lastIndex = 0;
      let m;
      while ((m = lab.exec(block))) used.add(m[1]);
    }
    for (const m of src.matchAll(/ends:\s*"((?:\\.|[^"\\])*)"|outer:\s*"((?:\\.|[^"\\])*)"|inner:\s*"((?:\\.|[^"\\])*)"/g)) {
      used.add(m[1] || m[2] || m[3]);
    }
  }
}
{
  // Mission commands: every label, unit and note of the catalog is shown on the Mission screen.
  const cat = JSON.parse(readFileSync(join(root, "lib/missionCommands.json"), "utf8"));
  for (const c of cat.commands) {
    used.add(c.label);
    for (const f of [...(c.p || []), ...(c.xyz || [])]) {
      for (const k of ["label", "unit", "note"]) if (f[k]) used.add(f[k]);
    }
  }
}

{
  // SITL physics: plane and rover labels and groups, plane options, and every model file field are shown in the SITL rail.
  // Copter labels and groups are frame names and stay as they are.
  const cat = JSON.parse(readFileSync(join(root, "lib/sitlCatalog.json"), "utf8"));
  for (const m of cat.models) if (m.vehicle !== "copter") { used.add(m.label); used.add(m.group); }
  for (const o of cat.plane_options) used.add(o.label);
  for (const f of [...cat.frame_fields, ...cat.motor_fields, ...cat.aero_fields]) used.add(f.label);
}

{
  // Findings of the local log tools: the backend names a sentence of this catalog and gives its numbers.
  for (const text of Object.values(JSON.parse(readFileSync(join(root, "lib/findingTexts.json"), "utf8")))) used.add(text);
}

{
  // Warnings on a flash card: sentences of the plan, and what differs in the wiring as `part: sentence`.
  const fc = join(root, "..", "src-tauri", "src", "fc");
  for (const m of readFileSync(join(fc, "plan.rs"), "utf8").matchAll(/warnings\.push\("((?:\\.|[^"\\])*)"/g)) used.add(m[1]);
  const hw = readFileSync(join(fc, "hw.rs"), "utf8");
  const compare = hw.slice(hw.indexOf("pub fn compare("), hw.indexOf("fn spi_pins"));
  for (const m of compare.matchAll(/"check",\s*"((?:\\.|[^"\\])*)"/g)) used.add(m[1]);
  for (const m of compare.matchAll(/(?:diff\(|\("\w+", )"((?:\\.|[^"\\])*)",[^;\n]*"check"/g)) used.add(m[1]);
}

const missing = [...used].filter((k) => !ukKeys.has(k)).sort();
const unused = [...ukKeys].filter((k) => !used.has(k)).sort();

if (missing.length) {
  console.log("Missing uk keys (" + missing.length + "):");
  for (const k of missing) console.log("  - " + JSON.stringify(k));
} else {
  console.log("All " + used.size + " used keys exist in uk.ts");
}
if (unused.length) {
  console.log("Unused uk keys (" + unused.length + ", ok if used dynamically):");
  for (const k of unused) console.log("  ~ " + JSON.stringify(k));
}
process.exit(missing.length ? 1 : 0);
