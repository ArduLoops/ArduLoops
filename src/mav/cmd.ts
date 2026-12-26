import { APP_HTTP } from "./link";
import type { Cmd } from "./types";

export type UiChange =
  | { kind: "param"; name: string; value: number; from: number | null }
  | { kind: "mode"; from: string; mode: string }
  | { kind: "arm"; on: boolean };

export function sameParam(left: number, right: number): boolean {
  return Math.round(left * 1e6) === Math.round(right * 1e6);
}

/** Record a settled interface change. The command itself was already sent. */
export function noteUi(changes: UiChange[]): void {
  const kept = changes.filter((change) => {
    if (change.kind === "param") return change.from == null || !sameParam(change.from, change.value);
    if (change.kind === "mode") return change.from !== change.mode && change.mode !== "";
    return true;
  });
  if (!kept.length) return;
  void fetch(`${APP_HTTP}/ai/note`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ changes: kept }),
  }).catch(() => {
    /* audit is best-effort; the command was already sent */
  });
}

/** Write one parameter. Null means the vehicle was asked. A string is the refusal. */
export async function writeParam(name: string, value: number): Promise<string | null> {
  const response = await fetch(`${APP_HTTP}/cmd`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ op: "param", name, value }),
  });
  if (response.status === 204) return null;
  const body = await response.json().catch(() => ({} as { error?: string }));
  return body.error || `HTTP ${response.status}`;
}

/** The value the vehicle itself reports for a parameter, asked now. Null when it does not answer. */
async function readFresh(name: string): Promise<number | null> {
  try {
    const response = await fetch(`${APP_HTTP}/param?name=${encodeURIComponent(name)}&fresh=1`, { cache: "no-store" });
    const body = (await response.json().catch(() => ({}))) as { value?: unknown };
    return response.ok && typeof body.value === "number" ? body.value : null;
  } catch {
    return null;
  }
}

/**
 * Write many parameters and read each one back. The bridge shows a sent value before the vehicle answers, so
 * a long list written blind can hide a lost packet. Works in small groups, so a slow telemetry link keeps up.
 */
export async function writeConfirmed(
  changes: { name: string; value: number; from: number | null }[],
  onProgress?: (done: number) => void,
): Promise<{ written: string[]; failed: string[]; error: string | null }> {
  const written: string[] = [];
  const failed: string[] = [];
  const GROUP = 6;
  for (let i = 0; i < changes.length; i += GROUP) {
    const group = changes.slice(i, i + GROUP);
    for (const change of group) {
      const error = await writeParam(change.name, change.value).catch(() => "No link");
      if (error) return { written, failed: [...failed, ...changes.slice(i).map((c) => c.name)], error };
    }
    const read = await Promise.all(group.map((change) => readFresh(change.name)));
    group.forEach((change, k) => {
      const got = read[k];
      if (got != null && sameParam(got, change.value)) {
        written.push(change.name);
        noteUi([{ kind: "param", name: change.name, value: change.value, from: change.from }]);
      } else failed.push(change.name);
    });
    onProgress?.(Math.min(changes.length, i + GROUP));
  }
  return { written, failed, error: null };
}

/** One upload item. `kind` is a command of lib/missionCommands.json; the bridge sends the params it keeps. */
export type MissionItem = {
  kind: string;
  lat: number;
  lon: number;
  alt: number;
  /** param1..param4 of the command. */
  p1?: number;
  p2?: number;
  p3?: number;
  p4?: number;
  /** The altitude of an item with a place: above home when absent. */
  frame?: "absolute" | "terrain";
  /** Values an item without a place carries in x, y, z (camera, gimbal, script arguments). */
  x?: number;
  y?: number;
  z?: number;
};

/** The mission on the vehicle, or the reason it could not be read. */
export async function readMission(): Promise<{ items: import("../lib/missionPlan").BoardItem[] } | { error: string }> {
  try {
    const response = await fetch(`${APP_HTTP}/mission`, { cache: "no-store" });
    const body = (await response.json().catch(() => ({}))) as { ok?: boolean; message?: string; items?: unknown };
    if (response.ok && body.ok && Array.isArray(body.items)) return { items: body.items as import("../lib/missionPlan").BoardItem[] };
    return { error: body.message || `HTTP ${response.status}` };
  } catch {
    return { error: "No link" };
  }
}

/** Null means the vehicle accepted the mission. A string is the refusal. */
export async function uploadMission(items: MissionItem[]): Promise<string | null> {
  try {
    const response = await fetch(`${APP_HTTP}/mission`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ items }),
    });
    const body = (await response.json().catch(() => ({}))) as { ok?: boolean; message?: string };
    if (response.ok && body.ok) return null;
    return body.message || `HTTP ${response.status}`;
  } catch {
    return "No link";
  }
}

export type GuidedAsk =
  /** `alt` is metres above home. */
  | { action: "goto"; lat: number; lon: number; alt: number }
  | { action: "takeoff"; alt: number }
  /** Ground speed on a copter, airspeed on a plane. */
  | { action: "speed"; ms: number }
  | { action: "look" | "home"; lat: number; lon: number }
  | { action: "look_off" | "photo" }
  /** Fly the mission in AUTO from this item. */
  | { action: "mission_from"; seq: number };

/** One order from the map. Null means the vehicle accepted; `text` is what it said about a refusal. */
export async function sendGuided(
  ask: GuidedAsk,
): Promise<{ message: string; text: string | null } | null> {
  try {
    const response = await fetch(`${APP_HTTP}/guided`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(ask),
    });
    const body = (await response.json().catch(() => ({}))) as { ok?: boolean; message?: string; text?: string | null };
    if (response.ok && body.ok) return null;
    return { message: body.message || `HTTP ${response.status}`, text: body.text ?? null };
  } catch {
    return { message: "No link", text: null };
  }
}

export function send(obj: Cmd): void {
  void fetch(`${APP_HTTP}/cmd`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(obj),
  }).catch(() => {
    /* HTTP still starting */
  });
}

export async function waitHttp(signal?: AbortSignal): Promise<boolean> {
  while (!signal?.aborted) {
    try {
      const r = await fetch(`${APP_HTTP}/health`, { cache: "no-store", signal });
      if (r.ok) return true;
    } catch {
      /* compile / restart */
    }
    await new Promise((r) => setTimeout(r, 1000));
  }
  return false;
}
