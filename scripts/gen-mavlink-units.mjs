// Field units of every MAVLink message the app decodes, from the dialect XML of the `mavlink` crate it builds with.
//
//   node scripts/gen-mavlink-units.mjs <mavlink crate>/mavlink/message_definitions/v1.0
//
// Writes src-tauri/src/link/mavlink_units.json: { MESSAGE: { field: unit } }, fields without a unit left out.
// The live tools read it, so a live value comes with the unit the message defines.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = process.argv[2];
if (!dir) throw new Error("usage: node scripts/gen-mavlink-units.mjs <message_definitions/v1.0>");
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const seen = new Set();
const units = {};
function load(file) {
  if (seen.has(file)) return;
  seen.add(file);
  // Comments name messages defined in another file (`<!-- <message ... name="AUTOPILOT_VERSION"> in standard.xml -->`).
  const xml = readFileSync(join(dir, file), "utf8").replace(/<!--[\s\S]*?-->/g, "");
  for (const m of xml.matchAll(/<include>([^<]+)<\/include>/g)) load(m[1].trim());
  for (const msg of xml.matchAll(/<message\s[^>]*name="(\w+)"[^>]*>([\s\S]*?)<\/message>/g)) {
    const fields = {};
    for (const f of msg[2].matchAll(/<field\s([^>]*)>/g)) {
      const name = f[1].match(/\bname="(\w+)"/)?.[1];
      const unit = f[1].match(/\bunits="([^"]+)"/)?.[1];
      if (name && unit) fields[name] = unit;
    }
    if (Object.keys(fields).length) units[msg[1]] = fields;
  }
}
load("ardupilotmega.xml");
const out = join(root, "src-tauri", "src", "link", "mavlink_units.json");
writeFileSync(out, JSON.stringify(units) + "\n");
console.log(`${out}: ${Object.keys(units).length} messages from ${[...seen].join(", ")}`);
