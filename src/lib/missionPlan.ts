// The mission plan: points with a navigation kind, the actions and conditions that
// follow each point, and how that becomes ArduPilot mission items.
//
// ArduPilot semantics this follows (AP_Mission::advance_current_nav_cmd):
// - DO and CONDITION items after point N start when point N is reached, while the
//   vehicle flies on to the next point. They do not stop the vehicle.
// - A CONDITION holds the actions after it (until the next point) until it is met.
//   CONDITION_DISTANCE counts down the distance to the next point.
// - DO_JUMP sends the mission back (or forward) to a point, a number of times.
// - To wait at a place, the point itself loiters: LOITER_TIME or LOITER_TURNS.
//
// A board mission comes back whole: every command of missionCommands.json has a place in
// the plan (a point, an action, or an action before the first point), with the params the
// board keeps, so an unedited plan uploads back as the same mission.

import type { MissionItem } from "../mav/cmd";
import { VEHICLES, type Vehicle } from "./vehicle";
import {
  COMMANDS,
  cmdById,
  cmdByKind,
  isNav,
  keptParams,
  runsOn,
  sameValue,
  storedOn,
  type CmdSpec,
  type Params,
} from "./missionCommands";

export type LatLon = { lat: number; lon: number };
/** `none`: the mission ends at its last item, as a board mission may. */
export type Finish = "rtl" | "loiter" | "none";
/** An altitude other than above home. */
export type Frame = "absolute" | "terrain";
export type Place = LatLon & { alt: number; frame?: Frame };
/** `cmd`: another navigation command with a place, named by `Pt.cmd`. */
export type PointKind = "wp" | "spline" | "time" | "turns" | "land" | "cmd";
export type ActKind =
  | "speed"
  | "servo"
  | "relay"
  | "cam_dist"
  | "jump"
  | "roi"
  | "land_start"
  | "delay"
  | "distance"
  | "yaw"
  | "set_reverse"
  | "cmd";

/**
 * `a` and `b` mean what ACTS says for the kind. Point references are 0-based indices.
 * `p` keeps the board's params that `a` and `b` do not set. A `cmd` act is any other command
 * of missionCommands.json: `cmd` names it, `p` holds its params, `xyz` its x, y, z values and
 * `at` its place. `at` on `roi` or `land_start` is the board's own place for it.
 */
export type Act = { kind: ActKind; a: number; b: number; cmd?: string; p?: Params; xyz?: [number, number, number]; at?: Place };
/** `alt` overrides the plan altitude; `p` keeps the command's params; `cmd` names a `cmd` point's command. */
export type Pt = LatLon & { kind?: PointKind; hold?: number; acts?: Act[]; alt?: number; frame?: Frame; cmd?: string; p?: Params };
/**
 * `pre`: items between the takeoff and the first point. `takeoff`: false when the mission has
 * no takeoff as its first item; `p1` is the takeoff's param1 (ArduPlane's minimum pitch).
 * A rover never has one, whatever the plan says.
 */
export type Plan = { points: Pt[]; alt: number; finish: Finish; pre?: Act[]; takeoff?: { p1: number } | false };
export type { Vehicle };

export const MAX_POINTS = 100;
export const MAX_ACTS = 16;

type Field = { label: string; min: number; max: number; step: number; def: number; point?: boolean };
export type ActSpec = {
  /** English source phrase for the menu and the list. */
  label: string;
  cond?: boolean;
  only?: Vehicle[];
  a?: Field;
  b?: Field;
  /** Which param `a` and `b` set. */
  pa?: "p1" | "p2";
  pb?: "p2";
};

export const ACTS: Record<ActKind, ActSpec> = {
  speed: { label: "Change speed", a: { label: "m/s", min: 1, max: 60, step: 1, def: 15 }, pa: "p2" },
  servo: {
    label: "Set servo",
    a: { label: "channel", min: 1, max: 16, step: 1, def: 9 },
    b: { label: "PWM", min: 800, max: 2200, step: 10, def: 1900 },
    pa: "p1",
    pb: "p2",
  },
  relay: {
    label: "Set relay",
    a: { label: "relay", min: 0, max: 5, step: 1, def: 0 },
    b: { label: "on", min: 0, max: 1, step: 1, def: 1 },
    pa: "p1",
    pb: "p2",
  },
  cam_dist: { label: "Camera every", a: { label: "m", min: 0, max: 500, step: 5, def: 50 }, pa: "p1" },
  jump: {
    label: "Jump to point",
    a: { label: "point", min: 0, max: MAX_POINTS - 1, step: 1, def: 0, point: true },
    b: { label: "times", min: -1, max: 20, step: 1, def: 2 },
    pa: "p1",
    pb: "p2",
  },
  roi: { label: "Look at point", only: ["copter", "rover"], a: { label: "point", min: 0, max: MAX_POINTS - 1, step: 1, def: 0, point: true } },
  land_start: { label: "Landing starts here", only: ["plane"] },
  delay: { label: "Wait", cond: true, a: { label: "s", min: 0, max: 600, step: 1, def: 10 }, pa: "p1" },
  distance: { label: "Wait until near next point", cond: true, a: { label: "m", min: 0, max: 2000, step: 10, def: 100 }, pa: "p1" },
  yaw: { label: "Wait for heading", cond: true, only: ["copter"], a: { label: "deg", min: 0, max: 359, step: 5, def: 0 }, pa: "p1" },
  set_reverse: { label: "Drive in reverse", only: ["rover"], a: { label: "on", min: 0, max: 1, step: 1, def: 1 }, pa: "p1" },
  cmd: { label: "Other command" },
};

const ROVER_SPEED: ActSpec = { ...ACTS.speed, a: { label: "m/s", min: 0.1, max: 30, step: 0.1, def: 2 } };

/** What an action's fields may hold on this vehicle: a rover's speeds are slow and need a decimal. */
export function actSpec(kind: ActKind, vehicle: Vehicle): ActSpec {
  return kind === "speed" && vehicle === "rover" ? ROVER_SPEED : ACTS[kind];
}

function offers(only: Vehicle[] | undefined, vehicle: Vehicle): boolean {
  return !only || only.includes(vehicle);
}

/** `spline` is ArduCopter's NAV_SPLINE_WAYPOINT: a curved path through the point. ArduPlane does not fly it. */
export const POINT_KINDS: Record<PointKind, { label: string; hold?: Field; only?: Vehicle[] }> = {
  wp: { label: "Waypoint" },
  spline: { label: "Spline waypoint", only: ["copter"] },
  time: { label: "Circle for time", hold: { label: "s", min: 1, max: 3600, step: 5, def: 30 } },
  turns: { label: "Circle turns", hold: { label: "turns", min: 1, max: 100, step: 1, def: 2 } },
  land: { label: "Land", only: ["copter", "plane"] },
  cmd: { label: "Other command" },
};

/** A point kind's name: a rover stops at a LOITER_TIME point and waits, where the others circle it. */
export function pointLabel(kind: PointKind, vehicle: Vehicle): string {
  return kind === "time" && vehicle === "rover" ? "Stop and wait" : POINT_KINDS[kind].label;
}

/** What a new point of this kind holds. A rover takes a circle's radius of 0 as its TURN_RADIUS, so it gets one to see. */
export function newKind(kind: PointKind, vehicle: Vehicle): Partial<Pt> {
  if (kind === "wp") return {};
  const hold = POINT_KINDS[kind].hold;
  return { kind, ...(hold ? { hold: hold.def } : {}), ...(kind === "turns" && vehicle === "rover" ? { p: [hold!.def, 0, 10, 0] } : {}) };
}

/** The catalog command a point flies as (before the finish turns a last waypoint into a loiter). */
const POINT_CMD: Record<Exclude<PointKind, "cmd">, string> = {
  wp: "waypoint",
  spline: "spline",
  time: "loiter_time",
  turns: "loiter_turns",
  land: "land",
};

export function pointCmd(p: Pt): CmdSpec | undefined {
  const kind = p.kind ?? "wp";
  return cmdByKind(kind === "cmd" ? (p.cmd ?? "") : POINT_CMD[kind]);
}

export function actCmd(a: Act): CmdSpec | undefined {
  return cmdByKind(a.kind === "cmd" ? (a.cmd ?? "") : a.kind);
}

export function pointKindsFor(vehicle: Vehicle): PointKind[] {
  return (Object.keys(POINT_KINDS) as PointKind[]).filter((k) => k !== "cmd" && offers(POINT_KINDS[k].only, vehicle));
}

/** Navigation commands with a place that a point can be, beyond the point kinds. */
export function otherPointCmds(vehicle: Vehicle): CmdSpec[] {
  const own = new Set(Object.values(POINT_CMD));
  return COMMANDS.filter((c) => c.loc && isNav(c) && !own.has(c.kind) && c.kind !== "takeoff" && runsOn(c, vehicle));
}

/** Commands an act can be, beyond ACTS: everything without a point of its own. */
export function otherActCmds(vehicle: Vehicle): CmdSpec[] {
  const own = new Set(Object.keys(ACTS));
  const points = new Set([...Object.values(POINT_CMD), ...VEHICLES.flatMap(otherPointCmds)].map((c) => (typeof c === "string" ? c : c.kind)));
  return COMMANDS.filter((c) => !own.has(c.kind) && !points.has(c.kind) && runsOn(c, vehicle));
}

export function actsFor(vehicle: Vehicle): ActKind[] {
  return (Object.keys(ACTS) as ActKind[]).filter((k) => k !== "cmd" && offers(ACTS[k].only, vehicle));
}

function clampField(v: unknown, f: Field | undefined): number {
  if (!f) return 0;
  const n = Number(v);
  if (!Number.isFinite(n)) return f.def;
  return Math.min(f.max, Math.max(f.min, f.step >= 1 ? Math.round(n) : n));
}

export function newAct(kind: ActKind, point: number, vehicle: Vehicle): Act {
  const spec = actSpec(kind, vehicle);
  // A jump goes back to the first point by default; a ROI looks at the next one.
  const a = spec.a?.point ? (kind === "roi" ? point + 1 : 0) : (spec.a?.def ?? 0);
  return { kind, a, b: spec.b?.def ?? 0 };
}

/** A `cmd` act for a catalog command, its fields at their lowest allowed value or 0. */
export function newCmdAct(c: CmdSpec, at?: Place): Act {
  const p: Params = [0, 0, 0, 0];
  for (const f of c.p) {
    const i = ["p1", "p2", "p3", "p4"].indexOf(f.f);
    if (i >= 0) p[i] = f.min != null && f.min > 0 ? f.min : 0;
  }
  const act: Act = { kind: "cmd", a: 0, b: 0, cmd: c.kind, p };
  if (c.xyz?.length) act.xyz = [0, 0, 0];
  if (c.loc) act.at = at ?? { lat: 0, lon: 0, alt: 0 };
  return act;
}

function num4(v: unknown): Params | undefined {
  if (!Array.isArray(v) || v.length !== 4) return undefined;
  const out = v.map(Number);
  return out.every(Number.isFinite) ? (out as Params) : undefined;
}

function cleanPlace(v: unknown): Place | undefined {
  if (!v || typeof v !== "object") return undefined;
  const r = v as Record<string, unknown>;
  const lat = Number(r.lat);
  const lon = Number(r.lon);
  const alt = Number(r.alt);
  if (![lat, lon, alt].every(Number.isFinite) || Math.abs(lat) > 90 || Math.abs(lon) > 180) return undefined;
  const place: Place = { lat, lon, alt };
  if (r.frame === "absolute" || r.frame === "terrain") place.frame = r.frame;
  return place;
}

/** Clean an act read from storage: a known kind or catalog command, with its kept values. */
export function cleanAct(raw: unknown, vehicle: Vehicle): Act | null {
  const o = raw as Record<string, unknown> | null;
  const k = o?.kind as ActKind;
  if (!o || !ACTS[k] || !offers(ACTS[k].only, vehicle)) return null;
  if (k === "cmd" && !cmdByKind(String(o.cmd ?? ""))) return null;
  const act: Act = k === "cmd" ? { kind: k, a: 0, b: 0, cmd: String(o.cmd) } : { kind: k, a: clampField(o.a, actSpec(k, vehicle).a), b: clampField(o.b, actSpec(k, vehicle).b) };
  const p = num4(o.p);
  if (p) act.p = p;
  const xyz = Array.isArray(o.xyz) && o.xyz.length === 3 && o.xyz.every((v) => Number.isFinite(Number(v))) ? (o.xyz.map(Number) as [number, number, number]) : undefined;
  if (xyz) act.xyz = xyz;
  const at = cleanPlace(o.at);
  if (at) act.at = at;
  return act;
}

/** Clean a point read from storage: known kinds, values inside the limits. */
export function cleanPoint(raw: unknown, vehicle: Vehicle): Pt | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  const lat = Number(r.lat);
  const lon = Number(r.lon);
  if (!Number.isFinite(lat) || !Number.isFinite(lon) || Math.abs(lat) > 90 || Math.abs(lon) > 180) return null;
  const cmd = r.kind === "cmd" ? cmdByKind(String(r.cmd ?? "")) : undefined;
  const kind: PointKind =
    r.kind === "time" || r.kind === "turns" || ((r.kind === "land" || r.kind === "spline") && offers(POINT_KINDS[r.kind].only, vehicle))
      ? r.kind
      : cmd && cmd.loc && isNav(cmd)
        ? "cmd"
        : "wp";
  const pt: Pt = { lat, lon };
  if (kind !== "wp") pt.kind = kind;
  if (kind === "cmd") pt.cmd = cmd!.kind;
  const hold = POINT_KINDS[kind].hold;
  if (hold) pt.hold = clampField(r.hold, hold);
  const alt = Number(r.alt);
  if (r.alt != null && Number.isFinite(alt) && Math.abs(alt) <= 10_000) pt.alt = alt;
  if (r.frame === "absolute" || r.frame === "terrain") pt.frame = r.frame;
  const p = num4(r.p);
  if (p) pt.p = p;
  const acts = Array.isArray(r.acts)
    ? (r.acts as unknown[])
        .map((x) => cleanAct(x, vehicle))
        .filter((x): x is Act => x != null)
        .slice(0, MAX_ACTS)
    : [];
  if (acts.length) pt.acts = acts;
  return pt;
}

export type SeqRole =
  | { role: "home" }
  | { role: "takeoff" }
  | { role: "pre"; act: number }
  | { role: "point"; point: number }
  | { role: "act"; point: number; act: number }
  | { role: "rtl" };

export type Built = { items: MissionItem[]; roles: SeqRole[]; pointSeq: number[] };

function withParams(item: MissionItem, p: Params): MissionItem {
  return { ...item, p1: p[0], p2: p[1], p3: p[2], p4: p[3] };
}

/** Whether the mission starts with a takeoff. A rover has none to start with. */
export function hasTakeoff(plan: Plan, vehicle: Vehicle): boolean {
  return vehicle !== "rover" && plan.takeoff !== false;
}

/** Item 0 home, then the takeoff, the actions before the first point, each point followed by its actions, then the finish. */
export function buildMission(origin: LatLon, plan: Plan, vehicle: Vehicle): Built {
  const { points, alt, finish } = plan;
  const pre = plan.pre ?? [];
  const takeoff = hasTakeoff(plan, vehicle);
  const pointSeq: number[] = [];
  let seq = 1 + (takeoff ? 1 : 0) + pre.length;
  points.forEach((p) => {
    pointSeq.push(seq);
    seq += 1 + (p.acts?.length ?? 0);
  });
  const items: MissionItem[] = [{ kind: "waypoint", lat: origin.lat, lon: origin.lon, alt: 0 }];
  const roles: SeqRole[] = [{ role: "home" }];
  if (takeoff) {
    items.push({ kind: "takeoff", lat: origin.lat, lon: origin.lon, alt, p1: plan.takeoff ? plan.takeoff.p1 : 0 });
    roles.push({ role: "takeoff" });
  }
  pre.forEach((act, j) => {
    roles.push({ role: "pre", act: j });
    items.push(actItem(act, undefined, points, pointSeq, alt, vehicle));
  });
  points.forEach((p, i) => {
    const last = i === points.length - 1;
    const kind = p.kind ?? "wp";
    const asLoiter = finish === "loiter" && last && kind === "wp";
    const c = asLoiter ? cmdByKind("loiter") : pointCmd(p);
    const params: Params = c ? keptParams(c, p.p ?? [0, 0, 0, 0]) : [0, 0, 0, 0];
    if (kind === "time") params[0] = p.hold ?? 30;
    if (kind === "turns") params[0] = p.hold ?? 2;
    const nav: MissionItem = withParams(
      { kind: c?.kind ?? "waypoint", lat: p.lat, lon: p.lon, alt: p.alt ?? (kind === "land" ? 0 : alt) },
      params,
    );
    if (p.frame) nav.frame = p.frame;
    items.push(nav);
    roles.push({ role: "point", point: i });
    (p.acts ?? []).forEach((act, j) => {
      roles.push({ role: "act", point: i, act: j });
      items.push(actItem(act, p, points, pointSeq, alt, vehicle));
    });
  });
  if (finish === "loiter" && points.length === 0) {
    items.push({ kind: "loiter", lat: origin.lat, lon: origin.lon, alt });
    roles.push({ role: "point", point: -1 });
  }
  // A mission that ends with a landing never reaches an RTL after it.
  if (finish === "rtl" && points[points.length - 1]?.kind !== "land") {
    items.push({ kind: "rtl", lat: 0, lon: 0, alt: 0 });
    roles.push({ role: "rtl" });
  }
  return { items, roles, pointSeq };
}

function actItem(act: Act, at: Pt | undefined, points: Pt[], pointSeq: number[], alt: number, vehicle: Vehicle): MissionItem {
  const c = actCmd(act);
  if (!c) return { kind: "delay", lat: 0, lon: 0, alt: 0 };
  const p: Params = keptParams(c, act.p ?? [0, 0, 0, 0]);
  const spec = ACTS[act.kind];
  const set = (key: "p1" | "p2" | undefined, v: number) => {
    if (key) p[key === "p1" ? 0 : 1] = v;
  };
  if (act.kind === "jump") {
    p[0] = pointSeq[Math.min(Math.max(0, act.a), pointSeq.length - 1)] ?? 2;
    p[1] = act.b;
  } else if (act.kind !== "cmd") {
    set(spec.pa, act.a);
    set(spec.pb, act.b);
  }
  // Plane: airspeed (0). Copter and rover: ground speed (1); each sets the horizontal speed.
  if (act.kind === "speed" && !act.p) p[0] = vehicle === "plane" ? 0 : 1;
  let place: Place = { lat: 0, lon: 0, alt: 0 };
  if (act.at) place = act.at;
  else if (act.kind === "roi") {
    const q = points[Math.min(Math.max(0, act.a), points.length - 1)] ?? at;
    if (q) place = { lat: q.lat, lon: q.lon, alt: 0 };
  } else if (act.kind === "land_start" && at) place = { lat: at.lat, lon: at.lon, alt };
  const item = withParams({ kind: c.kind, lat: c.loc ? place.lat : 0, lon: c.loc ? place.lon : 0, alt: c.loc ? place.alt : 0 }, p);
  if (c.loc && place.frame) item.frame = place.frame;
  for (const f of c.xyz ?? []) {
    const v = act.xyz?.["xyz".indexOf(f.f)] ?? 0;
    item[f.f as "x" | "y" | "z"] = v;
  }
  return item;
}

/** MAV_CMD ids, as MISSION_ITEM_INT.command carries them. */
export const CMD_ID: Record<string, number> = Object.fromEntries(COMMANDS.map((c) => [c.kind, c.id]));

export type BoardItem = {
  seq: number;
  cmd: number;
  frame: number;
  p1: number;
  p2: number;
  p3: number;
  p4: number;
  lat: number;
  lon: number;
  alt: number;
  /** x and y as sent; an item without a place may carry values there. */
  x?: number;
  y?: number;
};

function frameOf(frame: number): Frame | undefined {
  if (frame === 0 || frame === 5) return "absolute";
  if (frame === 10 || frame === 11) return "terrain";
  return undefined;
}

function boardParams(it: BoardItem): Params {
  return [it.p1, it.p2, it.p3, it.p4];
}

/** Whether the board holds this mission. Item 0 (home) is the board's own and is skipped. */
export function sameMission(built: MissionItem[], board: BoardItem[], vehicle: Vehicle = "copter"): boolean {
  if (built.length !== board.length) return false;
  for (let i = 1; i < built.length; i++) {
    const want = built[i];
    const got = board[i];
    const c = cmdByKind(want.kind);
    if (!c || c.id !== got.cmd) return false;
    if (c.loc) {
      if (want.kind !== "takeoff") {
        if (Math.abs(Math.round(want.lat * 1e7) - Math.round(got.lat * 1e7)) > 1) return false;
        if (Math.abs(Math.round(want.lon * 1e7) - Math.round(got.lon * 1e7)) > 1) return false;
      }
      if (want.kind !== "roi" && Math.abs(want.alt - got.alt) > 0.05) return false;
      if ((want.frame ?? undefined) !== frameOf(got.frame)) return false;
    }
    const sent: Params = [want.p1 ?? 0, want.p2 ?? 0, want.p3 ?? 0, want.p4 ?? 0];
    for (const f of c.p) {
      if (!storedOn(f, vehicle)) continue;
      const k = ["p1", "p2", "p3", "p4"].indexOf(f.f);
      if (!sameValue(c, f, sent[k], boardParams(got)[k])) return false;
    }
    for (const f of c.xyz ?? []) {
      const v = f.f === "x" ? got.x : f.f === "y" ? got.y : got.alt;
      if (!sameValue(c, f, want[f.f as "x" | "y" | "z"] ?? 0, Number(v ?? 0))) return false;
    }
  }
  return true;
}

function boardXyz(it: BoardItem): [number, number, number] {
  return [Number(it.x ?? Math.round(it.lat * 1e7)), Number(it.y ?? Math.round(it.lon * 1e7)), it.alt];
}

/**
 * Turn a board mission back into a plan that builds the same items. Every command of
 * missionCommands.json is kept: a navigation command with a place is a point, anything else
 * an action of the point before it (or of `pre`). Only items past the plan's limits, or
 * commands ArduPilot does not store in a mission, are counted in `skipped`.
 */
export function boardToPlan(board: BoardItem[], vehicle: Vehicle, fallbackAlt: number): { plan: Plan; skipped: number } {
  let items = board.slice(1);
  let skipped = 0;
  let alt = fallbackAlt;
  let takeoff: Plan["takeoff"] = false;
  if (vehicle !== "rover" && items[0]?.cmd === 22) {
    if (items[0].alt > 0) alt = items[0].alt;
    takeoff = items[0].p1 ? { p1: items[0].p1 } : undefined;
    items = items.slice(1);
  }
  const isPoint = (it: BoardItem) => {
    const c = cmdById(it.cmd);
    return !!c && c.loc && isNav(c) && c.kind !== "takeoff" && !(Math.abs(it.lat) < 1e-7 && Math.abs(it.lon) < 1e-7);
  };
  const pointIdx = items.map((it, i) => (isPoint(it) ? i : -1)).filter((i) => i >= 0);
  const lastPoint = pointIdx[pointIdx.length - 1] ?? -1;
  // How the mission ends: a final RTL (unless it follows a landing), or a last loiter point.
  let finish: Finish = "none";
  if (items.length && items[items.length - 1].cmd === 20 && (lastPoint < 0 || items[lastPoint].cmd !== 21 || vehicle === "rover")) {
    finish = "rtl";
    items = items.slice(0, -1);
  } else if (lastPoint >= 0 && items[lastPoint].cmd === 17 && lastPoint === items.length - 1) {
    finish = "loiter";
  }
  if (takeoff === false && pointIdx.length && !items.some((it) => it.cmd === 22)) {
    const first = items[pointIdx[0]];
    if (first.alt > 0) alt = first.alt;
  }
  const points: Pt[] = [];
  const pre: Act[] = [];
  const seqPoint = new Map<number, number>();
  const pending: { act: Act; target?: number }[] = [];
  items.forEach((it, i) => {
    const c = cmdById(it.cmd);
    if (!c) {
      skipped++;
      return;
    }
    if (isPoint(it)) {
      if (points.length >= MAX_POINTS) {
        skipped++;
        return;
      }
      const p: Pt = { lat: it.lat, lon: it.lon };
      const kept = keptParams(c, boardParams(it));
      if (it.cmd === 19) Object.assign(p, { kind: "time", hold: it.p1 });
      else if (it.cmd === 18) Object.assign(p, { kind: "turns", hold: it.p1 });
      else if (it.cmd === 21 && vehicle !== "rover") p.kind = "land";
      else if (it.cmd === 82 && vehicle === "copter") p.kind = "spline";
      else if (it.cmd === 17 && finish === "loiter" && i === lastPoint) {
        /* a waypoint the finish turns into this loiter */
      } else if (it.cmd !== 16) Object.assign(p, { kind: "cmd", cmd: c.kind });
      if (kept.some((v) => v !== 0)) p.p = kept;
      const base = it.cmd === 21 ? 0 : alt;
      if (Math.abs(it.alt - base) > 0.05) p.alt = it.alt;
      const frame = frameOf(it.frame);
      if (frame) p.frame = frame;
      seqPoint.set(it.seq, points.length);
      points.push(p);
      return;
    }
    const act = boardAct(it, c, vehicle);
    const owner = points.length ? (points[points.length - 1].acts ??= []) : pre;
    if (owner.length >= MAX_ACTS) {
      skipped++;
      return;
    }
    owner.push(act);
    if (act.kind === "jump") pending.push({ act, target: it.p1 });
  });
  for (const { act, target } of pending) {
    const point = seqPoint.get(target ?? -1);
    if (point != null) act.a = point;
    else Object.assign(act, { kind: "cmd", cmd: "jump", a: 0, b: 0 });
  }
  for (const p of points) if (p.acts && !p.acts.length) delete p.acts;
  const plan: Plan = { points, alt, finish };
  if (pre.length) plan.pre = pre;
  if (takeoff !== undefined) plan.takeoff = takeoff;
  return { plan, skipped };
}

/** One board item that is not a point, as an act: a known kind where the screen edits it, else a `cmd` act. */
function boardAct(it: BoardItem, c: CmdSpec, vehicle: Vehicle): Act {
  const p = keptParams(c, boardParams(it));
  const known = (Object.keys(ACTS) as ActKind[]).includes(c.kind as ActKind) ? (c.kind as ActKind) : null;
  const allowed = known && known !== "cmd" && offers(ACTS[known].only, vehicle);
  const place: Place | undefined = c.loc ? { lat: it.lat, lon: it.lon, alt: it.alt, ...(frameOf(it.frame) ? { frame: frameOf(it.frame) } : {}) } : undefined;
  if (allowed && known) {
    const spec = ACTS[known];
    const get = (key: "p1" | "p2" | undefined) => (key ? p[key === "p1" ? 0 : 1] : 0);
    const act: Act = { kind: known, a: get(spec.pa), b: get(spec.pb), p };
    if (known === "jump") act.b = it.p2;
    if (place) act.at = place;
    return act;
  }
  const act: Act = { kind: "cmd", a: 0, b: 0, cmd: c.kind, p };
  if (c.xyz?.length) act.xyz = boardXyz(it);
  if (place) act.at = place;
  return act;
}

/**
 * ArduPlane keeps CONDITION_DELAY and CONDITION_DISTANCE in condition_value, and starting a
 * LOITER_TIME or LOITER_TURNS point sets condition_value = 1 (commands_logic.cpp). A condition
 * after point i is overwritten when the vehicle heads next for such a circle: a distance then
 * never holds, a delay ends at once, and the actions after it may never run.
 */
/** Whether the plan flies home at the end: RTL is on and the last point is not a landing. */
/** The plan with every jump's and ROI's point moved by `to`; an act whose point is gone (null) goes too. */
function movedRefs(plan: Plan, points: Pt[], to: (i: number) => number | null): Plan {
  const fix = (acts: Act[]) =>
    acts.flatMap((a) => {
      if (!ACTS[a.kind].a?.point) return [a];
      const next = to(a.a);
      return next == null ? [] : [{ ...a, a: next }];
    });
  return {
    ...plan,
    ...(plan.pre ? { pre: fix(plan.pre) } : {}),
    points: points.map((pt) => (pt.acts ? { ...pt, acts: fix(pt.acts) } : pt)),
  };
}

export function withoutPoint(plan: Plan, i: number): Plan {
  return movedRefs(plan, plan.points.filter((_, j) => j !== i), (k) => (k === i ? null : k > i ? k - 1 : k));
}

/** The plan with `pt` placed before point `i`; at the length of the list, after the last one. */
export function withPoint(plan: Plan, i: number, pt: Pt): Plan {
  if (plan.points.length >= MAX_POINTS) return plan;
  const next = movedRefs(plan, plan.points, (k) => (k >= i ? k + 1 : k));
  return { ...next, points: [...next.points.slice(0, i), pt, ...next.points.slice(i)] };
}

export function endsHome(plan: Plan): boolean {
  return plan.finish === "rtl" && plan.points[plan.points.length - 1]?.kind !== "land";
}

export function conditionClobbered(plan: Plan, i: number, vehicle: Vehicle): boolean {
  if (vehicle !== "plane") return false;
  const acts = plan.points[i]?.acts ?? [];
  if (!acts.some((a) => a.kind === "delay" || a.kind === "distance")) return false;
  const circles = (k: number) => {
    const kind = plan.points[k]?.kind;
    return kind === "time" || kind === "turns";
  };
  const jump = acts.find((a) => a.kind === "jump");
  return (jump != null && jump.b !== 0 && circles(jump.a)) || circles(i + 1);
}

const AGENT_UPLOAD = "arduloops:mission-agent-upload";
const AGENT_UPLOAD_KEY = "arduloops.mission.agentUpload";

/** The assistant uploaded a mission the user approved. A detached chat window reaches the main one through storage. */
export function noteAgentMissionUpload(): void {
  window.dispatchEvent(new Event(AGENT_UPLOAD));
  try {
    localStorage.setItem(AGENT_UPLOAD_KEY, String(Date.now()));
  } catch {
    /* the event still reaches this window */
  }
}

export function onAgentMissionUpload(fn: () => void): () => void {
  const onStorage = (ev: StorageEvent) => {
    if (ev.key === AGENT_UPLOAD_KEY) fn();
  };
  window.addEventListener(AGENT_UPLOAD, fn);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(AGENT_UPLOAD, fn);
    window.removeEventListener("storage", onStorage);
  };
}

type V2 = { e: number; n: number };

/**
 * The path ArduCopter flies through the plan, for drawing: straight legs stay two points, a leg into a
 * spline point is sampled along AC_WPNav's spline, as AC_WPNav::set_spline_destination_NED_m and
 * ModeAuto::get_spline_from_cmd / set_next_wp set it up. That spline (SplineCurve) is a cubic Hermite from
 * the leg's origin to its destination.
 * - Origin tangent: zero when the vehicle stopped at the origin (home after takeoff, a circle, a land). After a
 *   point it flies through, it is the previous spline's end tangent as given (unscaled), or the previous
 *   straight leg (origin − point before it).
 * - End tangent: from the next nav command's place, whatever its kind: next − origin when it is a spline,
 *   next − destination otherwise; zero when nothing follows (the end, or RTL, which has no place of its own).
 * - When the two tangents together are longer than 4× the leg (SPLINE_FACTOR), both are scaled down to that.
 */
export function flownPath(origin: LatLon, plan: Plan, steps = 24): LatLon[] {
  const legs = flownLegs(origin, plan, steps);
  return [origin, ...legs.flatMap((leg) => leg.slice(1))];
}

/** The same path per leg: leg j runs from home (j = 0) or point j − 1 to the next place, both ends included. */
export function flownLegs(origin: LatLon, plan: Plan, steps = 24): LatLon[][] {
  const cos = Math.cos((origin.lat * Math.PI) / 180) || 1e-6;
  const toV = (p: LatLon): V2 => ({ e: (p.lon - origin.lon) * M_PER_DEG_PLAN * cos, n: (p.lat - origin.lat) * M_PER_DEG_PLAN });
  const toLL = (v: V2): LatLon => ({ lat: origin.lat + v.n / M_PER_DEG_PLAN, lon: origin.lon + v.e / (M_PER_DEG_PLAN * cos) });
  const pts = plan.points;
  const verts: LatLon[] = [origin, ...pts, ...(endsHome(plan) && pts.length ? [origin] : [])];
  const spline = (k: number) => k >= 1 && k <= pts.length && pts[k - 1].kind === "spline";
  // Point k is flown through without stopping: a waypoint or spline with no delay (p1). Circles and land stop.
  const through = (k: number) => {
    const p = k >= 1 && k <= pts.length ? pts[k - 1] : undefined;
    return !!p && (p.kind === undefined || p.kind === "wp" || p.kind === "spline") && !((p.hold ?? 0) > 0);
  };
  const zero: V2 = { e: 0, n: 0 };
  const out: LatLon[][] = [];
  let endVel: V2 = zero; // the last spline's end tangent, unscaled (SplineCurve::get_destination_vel)
  for (let k = 1; k < verts.length; k++) {
    if (!spline(k)) {
      out.push([verts[k - 1], verts[k]]);
      continue;
    }
    const o = toV(verts[k - 1]);
    const d = toV(verts[k]);
    let ov: V2 = zero;
    if (through(k - 1)) {
      if (spline(k - 1)) ov = endVel;
      else {
        const before = toV(verts[k - 2]);
        ov = { e: o.e - before.e, n: o.n - before.n };
      }
    }
    // The next nav command's place, of any kind; none after a delay, at the end, or before RTL (no place).
    const next = through(k) && k < pts.length ? toV(verts[k + 1]) : null;
    let dv: V2 = !next ? zero : spline(k + 1) ? { e: next.e - o.e, n: next.n - o.n } : { e: next.e - d.e, n: next.n - d.n };
    endVel = dv;
    const velLen = Math.hypot(ov.e, ov.n) + Math.hypot(dv.e, dv.n);
    const posLen = Math.hypot(d.e - o.e, d.n - o.n) * 4;
    if (velLen > posLen && velLen > 0) {
      const s = posLen / velLen;
      ov = { e: ov.e * s, n: ov.n * s };
      dv = { e: dv.e * s, n: dv.n * s };
    }
    const leg: LatLon[] = [verts[k - 1]];
    for (let i = 1; i <= steps; i++) {
      const t = i / steps;
      const t2 = t * t;
      const t3 = t2 * t;
      const at = (a: number, av: number, b: number, bv: number) =>
        a + av * t + (-3 * a - 2 * av + 3 * b - bv) * t2 + (2 * a + av - 2 * b + bv) * t3;
      leg.push(i === steps ? verts[k] : toLL({ e: at(o.e, ov.e, d.e, dv.e), n: at(o.n, ov.n, d.n, dv.n) }));
    }
    out.push(leg);
  }
  return out;
}

const M_PER_DEG_PLAN = 111_320;
