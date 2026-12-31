#!/usr/bin/env node

/**
 * ArduLoops Upstream Synchronization Monitor.
 *
 * Tracks synchronization baselines against upstream repositories and specifications.
 * Extensible by design: add any new component or tool to `PINNED_UPSTREAMS` below.
 *
 * Updating baseline records in this file marks a completed synchronization!
 *
 * `knownIssues` of a component holds the errors found in the upstream itself, each checked against ArduPilot's source,
 * so that a later synchronization does not bring them in. Remove one when the upstream has fixed it.
 * `onNextStable` holds what the pinned development tree changed and no stable release has yet: it goes to
 * skills/legacy.md with that release.
 *
 * It also compares OFFLINE_VERSION in src-tauri/src/research.rs, the release the parameter and source lookups
 * fall back to without a network, with the latest stable Copter release; `--write-stable` sets it to that release.
 */

import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const SITL = JSON.parse(readFileSync(new URL('../src-tauri/sitl/sitl.json', import.meta.url), 'utf8'));

export const PINNED_UPSTREAMS = {
  ardupilot: {
    name: 'ArduPilot Core',
    repo: 'ArduPilot/ardupilot',
    branch: 'master',
    commit: 'c48f309951ac40de8e596585094d78eda64bd524',
    shortCommit: 'c48f309951',
    date: '2026-12-29',
    localPath: 'src-tauri/src/dflog/',
    description: 'DataFlash binary formats, parameter definitions',
    // Generated from this tree: run after moving the pin, then review the diff.
    regenerate: [
      'node scripts/gen-motor-frames.mjs ../ardupilot  # src/lib/motorFrameData.ts from AP_MotorsMatrix.cpp',
      'node scripts/gen-board-catalog.mjs ../ardupilot  # src-tauri/resources/board-catalog.json from the hwdef files',
      'node scripts/gen-servo-functions.mjs ../ardupilot  # src/lib/servoFunctionData.ts from SRV_Channel',
      'node scripts/gen-mcu-memory.mjs ../ardupilot  # src/lib/mcuMemory.json from the ChibiOS RAM maps',
    ],
    // Checked by hand in the diff between the pin and the new commit.
    review: [
      'skills/legacy.md: parameter conversions and renames (git diff <pin>..<new> -G "PARAMETER_CONVERSION|convert_centi_parameter|convert_parameter_width|AP_GROUPINFO|SCALAR\\("), then the release notes and the diff by hand for behavior that changed; what belongs there is in .cursor/rules/instruction-maintainer.mdc',
      'src/lib/sensorIds.ts: DEVTYPE_ of AP_Compass_Backend.h, AP_InertialSensor_Backend.h and AP_Baro_Backend.h, and DriverType of AP_Compass.h',
      'src-tauri/src/dflog/reports.rs: LogErrorSubsystem (AP_Logger.h) and ModeReason (AP_Vehicle/ModeReason.h)',
    ],
    onNextStable: [
      'INS_ENABLE_MASK: on a board whose hwdef numbers its IMUs (INSTANCE), bit N is IMU N; the other probes take the bits after those. Before, each probe attempt took a bit, so a saved mask can now mean another IMU (de0d81e797, AP_InertialSensor.cpp).',
      'Plane FBWA taildragger takeoff: starts when the switch goes high, ends by itself with the tail hold, and needs the switch low before it starts again. Before, it was on for as long as the channel was high (22630f3cd7, cdda6e222b, mode_fbwa.cpp).',
      'COMMAND_INT with a frame the command does not take is answered with MAV_RESULT_COMMAND_UNSUPPORTED_MAV_FRAME and no longer with DENIED (0f3d53c646, GCS_Common.cpp).',
      'Board target Lectron-Pi5-H7 is Lectron-Pi5-Pro.',
    ],
  },
  sitl: {
    name: 'ArduPilot stable release: the simulator in the app',
    repo: 'ArduPilot/ardupilot',
    // The moving tag of the latest stable Copter release.
    ref: 'ArduCopter-stable',
    // The release is in this file, which the simulator build, the app builds and gen-sitl-catalog.mjs read too.
    commit: SITL.commit,
    shortCommit: SITL.commit.slice(0, 10),
    tag: `Copter-${SITL.release}`,
    date: SITL.date,
    localPath: 'src-tauri/sitl/sitl.json',
    description: 'arducopter, arduplane and ardurover for every platform and as WebAssembly (.github/workflows/sitl.yml), and the physics models they offer',
    regenerate: [
      'src-tauri/sitl/sitl.json: release, commit and date of the new Copter tag (Plane and Rover have the same commit), tag sitl-<release>, sha256 {}; push that tag: GitHub builds every platform',
      'node scripts/fetch-sitl.mjs --pin && node scripts/fetch-sitl.mjs',
      'node scripts/gen-param-groups.mjs ../ardupilot  # src-tauri/resources/param-groups.json from the parameter tables, after OFFLINE_VERSION is moved',
      'node scripts/gen-sitl-catalog.mjs ../ardupilot  # src/lib/sitlCatalog.json from SIM_Frame, SIM_Plane, SIM_QuadPlane and SIM_Rover of that release',
    ],
    review: [
      'start every model of the catalog, fly a copter and a plane and drive a rover, native and WASM, once with the parameters an older simulator left',
      'src-tauri/sitl/wasm-4.7.patch: git apply --check on a 4.7 release; from 4.8 on ArduPilot has the wasm board, so delete it',
    ],
  },
  webtools: {
    name: 'ArduPilot WebTools',
    repo: 'ArduPilot/WebTools',
    branch: 'main',
    commit: '3e58f09a3bb01bae2160f170f41a16a75239057c',
    shortCommit: '3e58f09a3b',
    date: '2026-12-19',
    description: 'In-browser diagnostic & tuning tools rewritten in native Rust',
    knownIssues: [
      'FilterReview, FilterTool, AnalyticTune: the quality factor of the harmonic notch is calculated again at the tracked frequency. The firmware calculates it once, from INS_HNTCH_FREQ and INS_HNTCH_BW (NotchFilter::calculate_A_and_Q), so the drawn notch is too narrow above that frequency and its delay too small. Reported: https://github.com/ArduPilot/WebTools/pull/413',
      'FilterReview: with INS_HNTCH_OPTS bit 5 the notch still fades out below its minimum frequency. The firmware does not fade it then.',
      'FilterReview: a notch is dropped from 0.5 of the sample rate on. The firmware stops at 0.48 (HARMONIC_NYQUIST_CUTOFF).',
      'LogFinder: arming checks count as off when ARMING_SKIPCHK > 0. The value that skips all of them is -1, and a log with it is not marked. Reported: https://github.com/ArduPilot/WebTools/pull/414',
      'Libraries/DecodeDevID.js: no names for the compasses 0x1A (AF9838) and 0x1B (AK09940A), the IMUs 0x18 (LSM9DS1) and 0x40 to 0x44 (ADIS16607, SCH16T, LSM6DSV32X, LSM6DSK320X, ICM-56686) and the airspeed type 0x0C (scripting). The current RM3100 (0x11) is shown as RM3100_OLD, and the MMC5983 (0x13) as MMC5883. Reported: https://github.com/ArduPilot/WebTools/pull/414 and, with the names from devid.json, https://github.com/ArduPilot/WebTools/pull/415',
    ],
    submodules: [
      {
        name: 'MAGFit',
        subpath: 'MAGFit',
        commit: '74c7a9f837',
        date: '2026-11-22',
        rustModule: 'src-tauri/src/dflog/magfit.rs',
        description: 'Least-squares 3-axis compass calibration with motor compensation and WMM',
      },
      {
        name: 'FilterReview',
        subpath: 'FilterReview',
        commit: '50d1e84cf4',
        date: '2026-11-22',
        rustModule: 'src-tauri/src/dflog/filter_review.rs',
        description: 'Audio EQ Cookbook biquad harmonic notch and gyro noise spectrum',
      },
      {
        name: 'PIDReview',
        subpath: 'PIDReview',
        commit: '33348b79e7',
        date: '2026-11-22',
        rustModule: 'src-tauri/src/dflog/pid_review.rs',
        description: 'Closed-loop transfer estimate of the rate loops: step response, Bode, and margins',
      },
      {
        name: 'HardwareReport',
        subpath: 'HardwareReport',
        commit: 'a05d9790ac',
        date: '2026-11-22',
        rustModule: 'src-tauri/src/dflog/audit.rs',
        description: 'Flight safety audit, crash detection, brownouts, vibration clipping',
      },
    ],
  },
  missionplanner: {
    name: 'Mission Planner',
    repo: 'ArduPilot/MissionPlanner',
    branch: 'master',
    commit: '3cf4b999895246ed68089062aeca2c7e2178355d',
    shortCommit: '3cf4b99989',
    date: '2026-12-28',
    description: 'Parameter documentation XML and metadata',
  },
  flightmd: {
    name: 'FlightMD Diagnostic Rules',
    repo: 'Praddyx15/FlightMD',
    branch: 'main',
    commit: '50a517e1fc9701bf0dcef46d519e877fc10c268e',
    shortCommit: '50a517e1fc',
    date: '2026-12-22',
    rustModule: 'src-tauri/src/dflog/audit.rs',
    description: 'Reference deterministic rule-based health scoring and diagnostics',
    knownIssues: [
      'analysers/parameters.py: arming checks count as off only for ARMING_CHECK = 0. From 4.7 the parameter is ARMING_SKIPCHK, and -1 skips all of them.',
    ],
  },
  ardupilot_mcp: {
    name: 'ArduPilot MCP Diagnostics',
    repo: 'furkanisikay/ardupilot-mcp',
    branch: 'main',
    commit: 'ab2db0ea976b472420b7e05a20f89b7eabc7ef37',
    shortCommit: 'ab2db0ea97',
    date: '2026-12-24',
    rustModule: 'src-tauri/src/dflog/audit.rs',
    description: 'Deterministic diagnostic engine with threshold mapping for ArduPilot logs',
    // AGPL-3.0: take a rule from ArduPilot's own source and write it here. Do not copy code or data tables.
    knownIssues: [
      'checks/attitude.py: the attitude error is the hypotenuse of the roll and pitch differences. ArduPilot takes the angle between the two thrust directions (AC_AttitudeControl::thrust_vector_rotation_angles); near 90 degrees of pitch the two disagree.',
      'checks/known_bugs.py: the 71.6 minute bug of bidirectional DShot counts as fixed in Copter 4.3.6. The release notes of 4.4.0 name a more complete fix for H7 boards.',
    ],
  },
  wmm: {
    name: 'World Magnetic Model',
    provider: 'NOAA NCEI',
    version: 'WMM2025',
    validity: '2025.0 - 2030.0',
    rustModule: 'src-tauri/src/dflog/wmm.rs',
    description: 'Degree 12 spherical harmonic expansion for geomagnetic field vectors',
  },
};

/** The newest commits of a repository: of its default branch, of `path` there, or of the branch or tag `ref`. */
async function fetchLatestCommit(repo, { path = '', ref = '' } = {}) {
  const query = new URLSearchParams({ per_page: '3', ...(path && { path }), ...(ref && { sha: ref }) });
  const url = `https://api.github.com/repos/${repo}/commits?${query}`;

  try {
    const res = await fetch(url, {
      headers: {
        'User-Agent': 'ArduLoops-Sync-Monitor',
        'Accept': 'application/vnd.github.v3+json',
      },
      signal: AbortSignal.timeout(5000),
    });
    if (!res.ok) return null;
    const data = await res.json();
    if (!Array.isArray(data) || data.length === 0) return null;

    return {
      sha: data[0].sha,
      shortSha: data[0].sha.slice(0, 10),
      date: data[0].commit?.committer?.date?.slice(0, 10) || '',
      message: data[0].commit?.message?.split('\n')[0] || '',
      recent: data.map(c => ({
        shortSha: c.sha.slice(0, 10),
        date: c.commit?.committer?.date?.slice(0, 10),
        message: c.commit?.message?.split('\n')[0],
      })),
    };
  } catch {
    return null;
  }
}

const RESEARCH_RS = fileURLToPath(new URL('../src-tauri/src/research.rs', import.meta.url));
const OFFLINE_RE = /const OFFLINE_VERSION: \(u32, u32, u32\) = \((\d+), (\d+), (\d+)\);/;

/** The latest stable Copter release, from version.h at ArduPilot's moving stable tag; null offline. */
async function fetchStableCopter() {
  try {
    const res = await fetch('https://raw.githubusercontent.com/ArduPilot/ardupilot/ArduCopter-stable/ArduCopter/version.h', {
      headers: { 'User-Agent': 'ArduLoops-Sync-Monitor' },
      signal: AbortSignal.timeout(5000),
    });
    if (!res.ok) return null;
    const m = (await res.text()).match(/THISFIRMWARE\s+"ArduCopter V(\d+)\.(\d+)\.(\d+)/);
    return m ? m.slice(1, 4).map(Number) : null;
  } catch {
    return null;
  }
}

/** OFFLINE_VERSION against the latest stable release; with --write-stable, sets it to that release. */
async function checkOfflineVersion() {
  const text = readFileSync(RESEARCH_RS, 'utf8');
  const m = text.match(OFFLINE_RE);
  if (!m) return { status: 'MISSING', offline: null, stable: null };
  const offline = m.slice(1, 4).map(Number);
  const stable = await fetchStableCopter();
  if (!stable) return { status: 'OFFLINE', offline: offline.join('.'), stable: null };
  const same = offline.join('.') === stable.join('.');
  if (!same && process.argv.includes('--write-stable')) {
    writeFileSync(RESEARCH_RS, text.replace(OFFLINE_RE, `const OFFLINE_VERSION: (u32, u32, u32) = (${stable.join(', ')});`));
    return { status: 'WRITTEN', offline: stable.join('.'), stable: stable.join('.'), was: offline.join('.') };
  }
  return { status: same ? 'IN_SYNC' : 'BEHIND', offline: offline.join('.'), stable: stable.join('.') };
}

async function runCheck() {
  const isJson = process.argv.includes('--json');
  const results = {
    checkedAt: new Date().toISOString(),
    components: [],
  };

  // Dynamically iterate over all components in PINNED_UPSTREAMS
  for (const [key, comp] of Object.entries(PINNED_UPSTREAMS)) {
    if (comp.repo) {
      const latest = await fetchLatestCommit(comp.repo, { ref: comp.ref });
      const isSync = latest ? latest.shortSha === comp.shortCommit : null;
      const status = latest ? (isSync ? 'IN_SYNC' : 'NEW_COMMITS_AVAILABLE') : 'OFFLINE';

      const entry = {
        key,
        name: comp.name,
        repo: comp.repo,
        ref: comp.ref || null,
        pinned: {
          commit: comp.shortCommit,
          tag: comp.tag || null,
          date: comp.date,
        },
        upstream: latest ? { commit: latest.shortSha, date: latest.date, latestMessage: latest.message } : null,
        status,
        regenerate: comp.regenerate || [],
        review: comp.review || [],
        knownIssues: comp.knownIssues || [],
        onNextStable: comp.onNextStable || [],
      };

      if (Array.isArray(comp.submodules) && comp.submodules.length > 0) {
        entry.submodules = [];
        for (const sub of comp.submodules) {
          const subLatest = await fetchLatestCommit(comp.repo, { path: sub.subpath });
          const subStatus = subLatest
            ? (subLatest.shortSha === sub.commit ? 'IN_SYNC' : 'NEW_COMMITS_AVAILABLE')
            : 'OFFLINE';

          entry.submodules.push({
            name: sub.name,
            subpath: sub.subpath,
            rustModule: sub.rustModule,
            pinnedCommit: sub.commit,
            pinnedDate: sub.date,
            upstreamCommit: subLatest?.shortSha || null,
            upstreamDate: subLatest?.date || null,
            latestMessage: subLatest?.message || null,
            status: subStatus,
          });
        }
      }

      results.components.push(entry);
    } else {
      // Non-git standard or external specification
      results.components.push({
        key,
        name: comp.name,
        provider: comp.provider || null,
        version: comp.version || null,
        validity: comp.validity || null,
        rustModule: comp.rustModule || null,
        description: comp.description || null,
        status: 'IN_SYNC',
      });
    }
  }

  results.offlineVersion = await checkOfflineVersion();

  if (isJson) {
    console.log(JSON.stringify(results, null, 2));
    return;
  }

  // Formatted Console Output
  console.log('\n=== ArduLoops Upstream Synchronization Status ===');
  console.log(`Checked at: ${results.checkedAt}\n`);

  for (const comp of results.components) {
    if (!comp.repo) {
      console.log(`[OK] ${comp.name}: ${comp.version || comp.provider || ''} (${comp.validity || 'verified'}) — IN SYNC\n`);
      continue;
    }

    console.log(`--- ${comp.name} (${comp.repo}) ---`);
    console.log(`  Pinned baseline : ${comp.pinned.commit} (${comp.pinned.date}) ${comp.pinned.tag ? `[${comp.pinned.tag}]` : ''}`);

    if (comp.upstream) {
      const icon = comp.pinned.commit === comp.upstream.commit ? '[OK]' : '[UPDATE AVAILABLE]';
      console.log(`  ${comp.ref ? 'Latest stable  ' : 'Upstream HEAD  '} : ${comp.upstream.commit} (${comp.upstream.date}) ${icon}`);
      if (comp.upstream.latestMessage) {
        console.log(`  Latest commit   : "${comp.upstream.latestMessage}"`);
      }
    } else {
      console.log(`  Upstream HEAD   : (offline / check skipped)`);
    }

    if (comp.submodules) {
      console.log(`  Tracked modules (local mirrors):`);
      for (const s of comp.submodules) {
        const icon = s.status === 'IN_SYNC' ? '✓' : (s.status === 'OFFLINE' ? '?' : '▲');
        console.log(`    ${icon} ${s.name.padEnd(15)} : synced ${s.pinnedCommit} (${s.pinnedDate}) -> upstream ${s.upstreamCommit || 'N/A'}`);
        if (s.status === 'NEW_COMMITS_AVAILABLE') {
          console.log(`      └─ Upstream change: "${s.latestMessage}"`);
        }
      }
    }
    for (const cmd of comp.regenerate || []) console.log(`  After update    : ${cmd}`);
    for (const item of comp.review || []) console.log(`  Review in diff  : ${item}`);
    for (const item of comp.onNextStable || []) console.log(`  On next stable  : ${item}`);
    for (const item of comp.knownIssues || []) console.log(`  Upstream error  : ${item}`);
    console.log('');
  }

  const ov = results.offlineVersion;
  console.log('--- Latest stable release (research.rs OFFLINE_VERSION) ---');
  if (ov.status === 'IN_SYNC') console.log(`  OFFLINE_VERSION : ${ov.offline} [OK]`);
  else if (ov.status === 'BEHIND') console.log(`  OFFLINE_VERSION : ${ov.offline}, latest stable ${ov.stable} [UPDATE AVAILABLE: run with --write-stable]`);
  else if (ov.status === 'WRITTEN') console.log(`  OFFLINE_VERSION : ${ov.was} -> ${ov.offline} [WRITTEN]`);
  else if (ov.status === 'OFFLINE') console.log(`  OFFLINE_VERSION : ${ov.offline} (offline / check skipped)`);
  else console.log('  OFFLINE_VERSION : not found in src-tauri/src/research.rs');
  console.log('');
}

runCheck().catch(err => {
  console.error('Error checking upstream status:', err);
  process.exit(1);
});
