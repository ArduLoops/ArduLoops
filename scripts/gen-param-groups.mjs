#!/usr/bin/env node
// Writes src-tauri/resources/param-groups.json: which parameter turns on the group another parameter is in, for copter,
// plane and rover at the release the app pins (OFFLINE_VERSION in src-tauri/src/research.rs). `param_doc`, `get_param` and
// `list_params` read it when the source of the vehicle's release is not on disk.
//
// The table is worked out from ArduPilot's own parameter tables by src-tauri/src/param_groups.rs, the code the app runs
// on a release it has on disk. This script takes the source files of the three tags out of an ArduPilot checkout and
// runs that code's ignored test `write_the_shipped_table` on them.
//
//   node scripts/gen-param-groups.mjs ../ardupilot
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(process.argv[2] ?? join(root, "../ardupilot"));
const version = readFileSync(join(root, "src-tauri/src/research.rs"), "utf8").match(/const OFFLINE_VERSION: \(u32, u32, u32\) = \((\d+), (\d+), (\d+)\);/).slice(1, 4).join(".");
// A test program on Windows needs the Common Controls manifest that the app itself gets from its bundle.
const link = process.platform === "win32"
  ? ["-C", "link-arg=/MANIFEST:EMBED", "-C", "link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"]
  : [];

const source = mkdtempSync(join(tmpdir(), "param-groups-"));
try {
  for (const vehicle of ["Copter", "Plane", "Rover"]) {
    const tag = `${vehicle}-${version}`;
    const archive = join(source, `${tag}.tar`);
    execFileSync("git", ["-C", repo, "archive", `--prefix=${tag}/`, "-o", archive, tag, "--", ...["ArduCopter", "ArduPlane", "Rover", "libraries"].flatMap((dir) => [`:(glob)${dir}/**/*.cpp`, `:(glob)${dir}/**/*.h`])]);
    // Both sides relative: a `C:` in an archive name is a host name to GNU tar.
    execFileSync("tar", ["-xf", `${tag}.tar`], { cwd: source });
  }
  const cargo = join(root, "scripts/with-cargo.mjs");
  const built = execFileSync(process.execPath, [cargo, "cargo", "rustc", "--lib", "--profile", "test", "--message-format=json", "--", ...link], { cwd: join(root, "src-tauri"), encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] })
    .split("\n").filter((line) => line.startsWith("{")).map((line) => JSON.parse(line)).findLast((row) => row.executable)?.executable;
  execFileSync(built, ["write_the_shipped_table", "--ignored", "--nocapture"], { cwd: join(root, "src-tauri"), stdio: "inherit", env: { ...process.env, ARDULOOPS_SOURCE: source } });
} finally {
  rmSync(source, { recursive: true, force: true });
}
