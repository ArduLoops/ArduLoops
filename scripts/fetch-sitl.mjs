#!/usr/bin/env node
// Puts the ArduPilot simulator (SITL) where the app build and `npm run dev` take it from:
//   src-tauri/resources/sitl/          the programs of this desktop platform, packed into the installer
//   src-tauri/resources/sitl-android/  the programs for the APK
//   public/sitl/                       the WebAssembly build
// The archives come from the release of the tag in src-tauri/sitl/sitl.json, built by .github/workflows/sitl.yml,
// and must match the SHA-256 in that file. What is already in place is not downloaded again.
//
//   node scripts/fetch-sitl.mjs                    this computer's platform (in a Tauri build, the target's) and wasm
//   node scripts/fetch-sitl.mjs android-arm64 ...  these platforms
//   node scripts/fetch-sitl.mjs --pin              write the SHA-256 of a new release into sitl.json

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const pinFile = join(root, "src-tauri", "sitl", "sitl.json");
const pin = JSON.parse(readFileSync(pinFile, "utf8"));
const RELEASE = `https://github.com/ArduLoops/ArduLoops/releases/download/${pin.tag}`;

const DESKTOP = join(root, "src-tauri", "resources", "sitl");
const PLACES = {
  "windows-x64": DESKTOP,
  "linux-x64": DESKTOP,
  "macos-arm64": DESKTOP,
  "macos-x64": DESKTOP,
  "android-arm64": join(root, "src-tauri", "resources", "sitl-android"),
  wasm: join(root, "public", "sitl"),
};
const TARGETS = {
  "x86_64-pc-windows-msvc": "windows-x64",
  "x86_64-unknown-linux-gnu": "linux-x64",
  "aarch64-apple-darwin": "macos-arm64",
  "x86_64-apple-darwin": "macos-x64",
  "aarch64-linux-android": "android-arm64",
};
const HOSTS = { "win32-x64": "windows-x64", "linux-x64": "linux-x64", "darwin-arm64": "macos-arm64", "darwin-x64": "macos-x64" };

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const archive = (platform) => `sitl-${platform}.tar.gz`;
// Which archive a folder was unpacked from. Beside the folders, so that it is not packed into the app.
const stampFile = (platform) => join(root, "src-tauri", "sitl", ".fetched", platform === "wasm" || platform === "android-arm64" ? platform : "desktop");

async function download(platform) {
  const url = `${RELEASE}/${archive(platform)}`;
  let why;
  for (let attempt = 0; attempt < 3; attempt++) {
    if (attempt) await new Promise((r) => setTimeout(r, 2000 * attempt));
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(120_000) });
      if (res.ok) return Buffer.from(await res.arrayBuffer());
      why = `HTTP ${res.status}`;
      if (res.status === 404) break;
    } catch (e) {
      why = e.cause?.message ?? e.message;
    }
  }
  throw new Error(`${url}: ${why}`);
}

async function place(platform) {
  const want = pin.sha256[archive(platform)];
  if (!want) throw new Error(`no SHA-256 of ${archive(platform)} in src-tauri/sitl/sitl.json; run with --pin after the release is built`);
  const dir = PLACES[platform];
  const stamp = stampFile(platform);
  if (existsSync(join(dir, "NOTICE.txt")) && existsSync(stamp) && readFileSync(stamp, "utf8") === want) return;
  const bytes = await download(platform);
  const got = sha256(bytes);
  if (got !== want) throw new Error(`${archive(platform)}: SHA-256 is ${got}, sitl.json has ${want}`);
  rmSync(stamp, { force: true });
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  // From stdin: GNU tar takes the "C:" of a Windows path for a host name.
  const tar = spawnSync("tar", ["-xzf", "-"], { cwd: dir, input: bytes, maxBuffer: 1 << 28 });
  if (tar.status !== 0) throw new Error(`tar: ${tar.error?.message ?? tar.stderr}`);
  mkdirSync(dirname(stamp), { recursive: true });
  writeFileSync(stamp, want);
  console.log(`SITL ${pin.release}: ${platform}`);
}

async function writePin() {
  const sums = await Promise.all(Object.keys(PLACES).map(async (p) => [archive(p), sha256(await download(p))]));
  pin.sha256 = Object.fromEntries(sums);
  writeFileSync(pinFile, `${JSON.stringify(pin, null, 2)}\n`);
  console.log(`sitl.json: ${sums.length} archives of ${pin.tag}`);
}

const args = process.argv.slice(2);
try {
  if (args.includes("--pin")) {
    await writePin();
  } else {
    const triple = process.env.TAURI_ENV_TARGET_TRIPLE;
    // Without a native build (Linux on ARM) the app starts the WebAssembly one.
    const platforms = args.length ? args : [triple ? TARGETS[triple] : HOSTS[`${process.platform}-${process.arch}`], "wasm"].filter(Boolean);
    const unknown = platforms.filter((p) => !PLACES[p]);
    if (unknown.length) throw new Error(`unknown platform ${unknown.join(", ")}; known: ${Object.keys(PLACES).join(", ")}`);
    await Promise.all(platforms.map(place));
    if (!platforms.some((p) => PLACES[p] === DESKTOP) && !existsSync(DESKTOP)) {
      // The app config packs this folder, and an empty one stops the build.
      mkdirSync(DESKTOP, { recursive: true });
      writeFileSync(join(DESKTOP, "NOTICE.txt"), "This platform has no native simulator. The app runs the WebAssembly one.\n");
    }
  }
} catch (e) {
  console.error(`fetch-sitl: ${e.message}`);
  process.exit(1);
}
