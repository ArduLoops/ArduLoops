// Builds src/lib/mcuMemory.json from ArduPilot's ChibiOS MCU tables: the RAM regions of each MCU type, as the
// firmware's heap uses them, for the board memory card.
// Usage: node scripts/gen-mcu-memory.mjs [path/to/ardupilot]
//
// Source: libraries/AP_HAL_ChibiOS/hwdef/scripts/<MCU>.py, the `mcu` dict: RAM_MAP, plus RAM_MAP_EXTERNAL_FLASH
// (boards that run from external flash) and ALT_RAM_MAP (USE_ALT_RAM_MAP 1 in hwdef). Each region is
// (address, size in KB, flags); flags from hwdef/common/malloc.c: 1 DMA, 2 fast, 4 AXI bus (SDMMC DMA), 8 Ethernet DMA.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { execSync } from "node:child_process";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const ardupilot = resolve(process.argv[2] ?? join(root, "..", "ardupilot"));
const dir = join(ardupilot, "libraries", "AP_HAL_ChibiOS", "hwdef", "scripts");

/** The region's name from its comment: what comes before the first explanation ("DTCM, tightly coupled" → "DTCM"). */
function regionName(comment) {
  const head = comment
    .replace(/[,\s-]*(not\s+)?DMA safe/gi, "")
    .replace(/^main memory[,\s-]*/i, "")
    .split(/\.\s|\.$|,\s+(?=[a-z]|DMA)|\s+DMA|\s+-\s+|\s+\(/)[0]
    .replace(/\s*memory$/i, "")
    .replace(/,\s+(?=[A-Z])/g, "/")
    .trim();
  return head || "SRAM";
}

function regions(text, key) {
  const start = text.search(new RegExp(`['"]${key}['"]\\s*:\\s*\\[`));
  if (start < 0) return null;
  const body = text.slice(start, text.indexOf("]", text.indexOf("[", start)));
  const out = [];
  for (const m of body.matchAll(/\(\s*(0x[0-9a-fA-F]+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)\s*,?\s*(?:#\s*(.*))?/g)) {
    const note = (m[4] ?? "").trim();
    out.push({ addr: m[1].toLowerCase(), kb: Number(m[2]), flags: Number(m[3]), name: regionName(note) || "RAM", note });
  }
  return out.length ? out : null;
}

const mcus = {};
for (const file of readdirSync(dir).filter((f) => /^[A-Z0-9]+xx\.py$/.test(f)).sort()) {
  const text = readFileSync(join(dir, file), "utf8");
  const ram = regions(text, "RAM_MAP");
  if (!ram) continue;
  const entry = { ram };
  const ext = regions(text, "RAM_MAP_EXTERNAL_FLASH");
  if (ext) entry.ramExtFlash = ext;
  const alt = regions(text, "ALT_RAM_MAP");
  if (alt) entry.ramAlt = alt;
  mcus[file.replace(/\.py$/, "")] = entry;
}

let commit = "unknown";
try {
  commit = execSync("git rev-parse --short=10 HEAD", { cwd: ardupilot }).toString().trim();
} catch {
  // not a git checkout
}
const out = {
  source: `ardupilot ${commit}: libraries/AP_HAL_ChibiOS/hwdef/scripts/*.py RAM maps. Regenerate with node scripts/gen-mcu-memory.mjs ../ardupilot`,
  mcus,
};
writeFileSync(join(root, "src", "lib", "mcuMemory.json"), JSON.stringify(out, null, 1) + "\n");
console.log(`${Object.keys(mcus).length} MCU types`);
