#!/usr/bin/env node
// The checks to run before a pull request or a release tag: TypeScript types, UI translations, the
// release post, and the Rust library tests. No CI job runs them.
//
//   npm run check            all of them
//   npm run check -- --fast  without the Rust tests
//
// On Windows the test program needs the Common Controls manifest, or it stops at start with
// STATUS_ENTRYPOINT_NOT_FOUND; `cargo test` cannot pass link arguments to the library tests alone.

import { spawnSync } from "node:child_process";
import { readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const tauri = join(root, "src-tauri");
const fast = process.argv.includes("--fast");
const failed = [];

function step(name, cmd, args, cwd = root) {
  console.log(`\n== ${name}`);
  const run = spawnSync(cmd, args, { cwd, stdio: "inherit", shell: process.platform === "win32" && cmd === "npx" });
  if (run.status !== 0) failed.push(name);
  return run.status === 0;
}

const node = process.execPath;
step("types", "npx", ["tsc", "--noEmit", "-p", "."]);
step("translations", node, ["scripts/check-i18n.mjs"]);
step("release post", node, ["scripts/news.mjs"]);

if (!fast) {
  // The desktop build lists the simulator files as resources and does not compile without them.
  step("simulator files", node, ["scripts/fetch-sitl.mjs"]);
  const cargo = [node, [join(root, "scripts", "with-cargo.mjs"), "cargo"]];
  if (process.platform === "win32") {
    const manifest = "/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'";
    const built = step("Rust tests: build", cargo[0], [...cargo[1], "rustc", "--lib", "--profile", "test", "--", "-C", "link-arg=/MANIFEST:EMBED", "-C", `link-arg=${manifest}`], tauri);
    if (built) {
      const deps = join(tauri, "target", "debug", "deps");
      const exe = readdirSync(deps)
        .filter((f) => /^arduloops_lib-[0-9a-f]+\.exe$/.test(f))
        .map((f) => join(deps, f))
        .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
      step("Rust tests", exe, [], tauri);
    }
  } else {
    step("Rust tests", cargo[0], [...cargo[1], "test", "--lib"], tauri);
  }
}

console.log(failed.length ? `\ncheck: FAILED: ${failed.join(", ")}` : "\ncheck: all passed");
process.exit(failed.length ? 1 : 0);
