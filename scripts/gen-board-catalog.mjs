// Writes src-tauri/resources/board-catalog.json: the wiring of every ArduPilot flight controller, from an ArduPilot
// checkout (../ardupilot by default). The parser is the bridge's own (src-tauri/src/fc/hw.rs), so the index and what
// the app reads at a chosen version agree. Run it after the ArduPilot pin moves or the parser changes.
//   node scripts/gen-board-catalog.mjs [path to ardupilot]
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const tree = resolve(process.argv[2] ?? join(root, "../ardupilot"));
const revision = execFileSync("git", ["-C", tree, "rev-parse", "--short=10", "HEAD"], { encoding: "utf8" }).trim();
const out = execFileSync(
  "cargo",
  ["run", "--quiet", "--no-default-features", "--bin", "arduloops-bridge", "--manifest-path", join(root, "src-tauri/Cargo.toml"), "--target-dir", join(root, "src-tauri/target/catalog"), "--", "--gen-board-catalog", tree, revision],
  { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
);
const count = JSON.parse(out).boards.length;
if (count < 200) throw new Error(`only ${count} boards were read from ${tree}`);
writeFileSync(join(root, "src-tauri/resources/board-catalog.json"), out);
console.log(`${count} boards at ${revision}`);
