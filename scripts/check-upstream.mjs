#!/usr/bin/env node

/**
 * ArduLoops Upstream Synchronization Monitor.
 *
 * Tracks synchronization baselines against upstream repositories and specifications.
 * Extensible by design: add any new component or tool to `PINNED_UPSTREAMS` below.
 *
 * Updating baseline records in this file marks a completed synchronization!
 *
 * It also compares OFFLINE_VERSION in src-tauri/src/research.rs, the release the parameter and source lookups
 * fall back to without a network, with the latest stable Copter release; `--write-stable` sets it to that release.
 */

import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

export const PINNED_UPSTREAMS = {
  ardupilot: {
    name: 'ArduPilot Core',
    repo: 'ArduPilot/ardupilot',
    branch: 'master',
    commit: '5e0714da7e4412cfc6b2333963697df169b90634',
    shortCommit: '5e0714da7e',
    tag: 'ArduPilot-4.6.0-beta1',
    date: '2026-12-11',
    localPath: 'src-tauri/src/dflog/',
    description: 'DataFlash binary formats, SITL models, parameter definitions',
    // Generated from this tree: run after moving the pin, then review the diff.
    regenerate: [
      'node scripts/gen-motor-frames.mjs ../ardupilot  # src/lib/motorFrameData.ts from AP_MotorsMatrix.cpp',
      'node scripts/gen-sitl-catalog.mjs ../ardupilot  # src/lib/sitlCatalog.json from SIM_Frame, SIM_Plane and SIM_QuadPlane',
      'node scripts/gen-board-catalog.mjs ../ardupilot  # src-tauri/resources/board-catalog.json from the hwdef files',
    ],
    // Checked by hand in the diff between the pin and the new commit.
    review: [
      'skills/legacy.md: parameter conversions and renames (git diff <pin>..<new> -G "PARAMETER_CONVERSION|convert_centi_parameter|convert_parameter_width|AP_GROUPINFO|SCALAR\\("), then the release notes and the diff by hand for behavior that changed; what belongs there is in .cursor/rules/instruction-maintainer.mdc',
    ],
  },
  sitl_wasm: {
    name: 'ArduPilot WASM SITL',
    repo: 'ArduPilot/ardupilot',
    branch: 'master',
    commit: '5e0714da7e4412cfc6b2333963697df169b90634',
    shortCommit: '5e0714da7e',
    date: '2026-12-11',
    localPath: 'public/sitl/',
    description: 'arducopter and arduplane built with --board wasm (scripts/build-sitl-wasm.sh)',
  },
  webtools: {
    name: 'ArduPilot WebTools',
    repo: 'ArduPilot/WebTools',
    branch: 'main',
    commit: '6a1e594e0d26f7905c6dcdbdbb68e4f529c58e49',
    shortCommit: '6a1e594e0d',
    date: '2026-12-07',
    description: 'In-browser diagnostic & tuning tools rewritten in native Rust',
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
    commit: 'c84e16f00c',
    shortCommit: 'c84e16f00c',
    date: '2026-12-12',
    description: 'Parameter documentation XML and metadata',
  },
  flightmd: {
    name: 'FlightMD Diagnostic Rules',
    repo: 'Praddyx15/FlightMD',
    branch: 'main',
    commit: '50a1eba9182f7fba7bce65b0368bbe1861c9aca2',
    shortCommit: '50a1eba918',
    date: '2026-12-12',
    rustModule: 'src-tauri/src/dflog/audit.rs',
    description: 'Reference deterministic rule-based health scoring and diagnostics',
  },
  ardupilot_mcp: {
    name: 'ArduPilot MCP Diagnostics',
    repo: 'furkanisikay/ardupilot-mcp',
    branch: 'main',
    commit: '94a4d50372e89133487574bd3f4e540048ace483',
    shortCommit: '94a4d50372',
    date: '2026-12-01',
    rustModule: 'src-tauri/src/dflog/audit.rs',
    description: 'Deterministic diagnostic engine with threshold mapping for ArduPilot logs',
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

async function fetchLatestCommit(repo, path = null) {
  const url = path
    ? `https://api.github.com/repos/${repo}/commits?path=${encodeURIComponent(path)}&per_page=3`
    : `https://api.github.com/repos/${repo}/commits?per_page=3`;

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
      const latest = await fetchLatestCommit(comp.repo);
      const isSync = latest ? latest.shortSha === comp.shortCommit : null;
      const status = latest ? (isSync ? 'IN_SYNC' : 'NEW_COMMITS_AVAILABLE') : 'OFFLINE';

      const entry = {
        key,
        name: comp.name,
        repo: comp.repo,
        pinned: {
          commit: comp.shortCommit,
          tag: comp.tag || null,
          date: comp.date,
        },
        upstream: latest ? { commit: latest.shortSha, date: latest.date, latestMessage: latest.message } : null,
        status,
        regenerate: comp.regenerate || [],
        review: comp.review || [],
      };

      if (Array.isArray(comp.submodules) && comp.submodules.length > 0) {
        entry.submodules = [];
        for (const sub of comp.submodules) {
          const subLatest = await fetchLatestCommit(comp.repo, sub.subpath);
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
      console.log(`  Upstream HEAD   : ${comp.upstream.commit} (${comp.upstream.date}) ${icon}`);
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
