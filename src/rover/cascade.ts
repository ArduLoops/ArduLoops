import type { Band, EdgeDef, Gain, NodeDef } from "../lib/gains";
import { layoutRanks, preferredLayoutWidth, type CascadeLayout, type LayerDef } from "../lib/layout";
import type { Sample } from "../mav/types";

export type BandId = "outer" | "inner";

export function isBandId(id: string | null | undefined): id is BandId {
  return id === "outer" || id === "inner";
}

export const BAND_LABEL: Record<Band, string> = {
  ends: "command · motors",
  outer: "Navigate",
  inner: "Motion",
};

export const BAND_COPY: Record<BandId, { kind: string; unit: string; does: string; more: string; trap: string }> = {
  outer: {
    kind: "PSC + heading",
    unit: "m · route",
    does: "The route gives a moving target. The position controller turns the distance to it into a speed and a sideways acceleration, and the sideways acceleration into a turn rate. Live in AUTO, GUIDED, RTL, SMART_RTL, CIRCLE and DOCK.",
    more: "Tune after the turn rate and speed loops. On the wiki PSC_VEL_P goes up until the corners are clean and the straights do not weave; PSC_POS_P stays at 0.2.",
    trap: "A rover that weaves on the straights often has a poor turn rate loop, not a poor position controller. Check the turn rate in ACRO first.",
  },
  inner: {
    kind: "ATC_STR_RAT / ATC_SPEED",
    unit: "°/s · m/s → motors",
    does: "Two loops drive every mode except MANUAL and HOLD: turn rate to steering, and speed to throttle. Most of each output is feed-forward: ATC_STR_RAT_FF for steering, CRUISE_THROTTLE at CRUISE_SPEED for throttle.",
    more: "On the wiki the speed loop comes first, then the turn rate. Both are tuned in ACRO.",
    trap: "In MANUAL the sticks go straight to the motors, so gains change nothing there.",
  },
};

const FLT = (stem: string): Gain[] => [
  { key: `${stem}_FLTT`, label: "FLTT", min: 0, max: 50, step: 1, digits: 0 },
  { key: `${stem}_FLTE`, label: "FLTE", min: 0, max: 50, step: 1, digits: 0 },
  { key: `${stem}_FLTD`, label: "FLTD", min: 0, max: 50, step: 1, digits: 0 },
  { key: `${stem}_IMAX`, label: "IMAX", min: 0, max: 1, step: 0.01, digits: 2 },
  { key: `${stem}_SMAX`, label: "SMAX", min: 0, max: 200, step: 0.5, digits: 1 },
];

export const NODES: NodeDef[] = [
  {
    id: "pilot",
    title: "Pilot sticks",
    param: "RC / sticks",
    kind: "command",
    unit: "stick",
    axes: "cmd",
    does: "Steering and throttle. In MANUAL they are the motors. In ACRO they ask for a turn rate and a speed, in STEERING for a sideways acceleration and a speed, in SIMPLE for a direction and a speed. AUTO and RTL take only a speed nudge.",
    trap: "Throttle is centred: the middle of the stick is stop, below it is reverse.",
    live: ["cmd"],
    gains: [
      { key: "ACRO_TURN_RATE", label: "Turn", min: 0, max: 360, step: 5, digits: 0 },
      { key: "MANUAL_STR_EXPO", label: "Expo", min: -0.5, max: 0.95, step: 0.05, digits: 2 },
    ],
  },
  {
    id: "nav",
    model: "math",
    title: "Route",
    param: "WP_*",
    kind: "targets",
    unit: "m · m/s",
    axes: "nav",
    does: "Plans a smooth path past the waypoints (S-curves) that keeps to WP_SPEED and to the acceleration limits, and moves a target along it. Corners are cut within WP_RADIUS or TURN_RADIUS, whichever is larger. A skid-steer vehicle can stop and turn on the spot (pivot turn).",
    trap: "Waypoints close together make the vehicle drive slowly: it cannot reach WP_SPEED between them.",
    later: true,
    gains: [
      { key: "WP_SPEED", label: "Speed", min: 0.1, max: 20, step: 0.1, digits: 1 },
      { key: "WP_RADIUS", label: "Radius", min: 0, max: 20, step: 0.1, digits: 1 },
    ],
    extras: [
      { key: "WP_ACCEL", label: "Accel", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "WP_JERK", label: "Jerk", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "TURN_RADIUS", label: "Turn R", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "WP_PIVOT_ANGLE", label: "Pivot °", min: 0, max: 360, step: 1, digits: 0 },
      { key: "WP_PIVOT_RATE", label: "Pivot °/s", min: 0, max: 360, step: 1, digits: 0 },
      { key: "WP_PIVOT_DELAY", label: "Pivot s", min: 0, max: 60, step: 0.1, digits: 1 },
    ],
  },
  {
    id: "pos",
    model: "math",
    title: "Position",
    param: "PSC_POS_P",
    kind: "P",
    unit: "m → m/s",
    axes: "ne",
    does: "Distance from the moving target becomes a speed towards it, added to the speed the route asks for.",
    trap: "On the wiki it stays at 0.2. A higher value pulls back to the line sooner, and too high makes the vehicle weave.",
    later: true,
    gains: [{ key: "PSC_POS_P", label: "P", min: 0.1, max: 2, step: 0.05, digits: 2 }],
  },
  {
    id: "vel",
    model: "math",
    title: "Velocity",
    param: "PSC_VEL_*",
    kind: "PID",
    unit: "m/s → m/s²",
    axes: "ne",
    does: "Velocity error north and east becomes an acceleration. The part along the nose is the desired speed; the part across it becomes the turn.",
    trap: "On the wiki: P until the corners are clean without weaving, D up to 10% of P, I about 20% of P, FF always 0.",
    later: true,
    gains: [
      { key: "PSC_VEL_P", label: "P", min: 0, max: 6, step: 0.05, digits: 2 },
      { key: "PSC_VEL_I", label: "I", min: 0, max: 2, step: 0.02, digits: 2 },
      { key: "PSC_VEL_D", label: "D", min: 0, max: 1, step: 0.01, digits: 2 },
    ],
    extras: [
      { key: "PSC_VEL_FF", label: "FF", min: 0, max: 6, step: 0.05, digits: 2 },
      { key: "PSC_VEL_FLTE", label: "FLTE", min: 0, max: 100, step: 1, digits: 0 },
      { key: "PSC_VEL_FLTD", label: "FLTD", min: 0, max: 100, step: 1, digits: 0 },
      { key: "PSC_VEL_IMAX", label: "IMAX", min: 0, max: 10, step: 0.1, digits: 1 },
    ],
  },
  {
    id: "hdg",
    model: "math",
    title: "Heading",
    param: "ATC_STR_ANG_P",
    kind: "P",
    unit: "° → °/s",
    axes: "yaw",
    does: "Heading error becomes a turn rate, limited by ATC_STR_RAT_MAX and ATC_STR_ACC_MAX. Runs in SIMPLE, LOITER and FOLLOW, in GUIDED with a heading, in pivot turns, and when a sailboat tacks.",
    trap: "It has no part in following a line in AUTO: there the turn rate comes from the position controller.",
    later: true,
    gains: [{ key: "ATC_STR_ANG_P", label: "P", min: 1, max: 10, step: 0.1, digits: 1 }],
  },
  {
    id: "turn",
    model: "law",
    title: "Turn by speed",
    param: "ATC_TURN_MAX_G",
    kind: "a / v",
    unit: "m/s² → °/s",
    axes: "yaw",
    does: "Turn rate = sideways acceleration ÷ speed, so the same acceleration is a sharp turn when slow and a wide one when fast. ATC_TURN_MAX_G is the most sideways acceleration it may ask for.",
    trap: "Set it below the point where the vehicle tips over or slides. The route slows down before corners to stay under it.",
    later: true,
    gains: [{ key: "ATC_TURN_MAX_G", label: "Max g", min: 0.1, max: 3, step: 0.01, digits: 2 }],
  },
  {
    id: "str_rate",
    model: "math",
    title: "Turn rate",
    param: "ATC_STR_RAT_*",
    kind: "rate + FF",
    inner: true,
    unit: "°/s · steering",
    axes: "steer",
    does: "Turns the demanded turn rate into steering. FF does most of the work: it is the steering this vehicle needs per unit of turn rate. P and I correct what is left. Every mode except MANUAL and HOLD uses it.",
    trap: "FF first, in ACRO. On the wiki P is about 20% of FF, I is the same as P, both stay below FF, and D stays 0.",
    live: ["des", "rate"],
    guide: true,
    gains: [
      { key: "ATC_STR_RAT_FF", label: "FF", min: 0, max: 3, step: 0.005, digits: 3 },
      { key: "ATC_STR_RAT_P", label: "P", min: 0, max: 2, step: 0.005, digits: 3 },
      { key: "ATC_STR_RAT_I", label: "I", min: 0, max: 2, step: 0.005, digits: 3 },
      { key: "ATC_STR_RAT_D", label: "D", min: 0, max: 0.4, step: 0.001, digits: 3 },
    ],
    extras: [
      ...FLT("ATC_STR_RAT"),
      { key: "ATC_STR_RAT_MAX", label: "Rmax", min: 0, max: 720, step: 5, digits: 0 },
      { key: "ATC_STR_ACC_MAX", label: "ACC", min: 0, max: 1000, step: 5, digits: 0 },
      { key: "ATC_STR_DEC_MAX", label: "DEC", min: 0, max: 1000, step: 5, digits: 0 },
    ],
  },
  {
    id: "speed",
    model: "math",
    title: "Speed",
    param: "ATC_SPEED_*",
    kind: "PID + base",
    inner: true,
    unit: "m/s · throttle",
    axes: "aspd",
    does: "Turns the demanded speed into throttle. The base is demanded speed × CRUISE_THROTTLE ÷ CRUISE_SPEED; P and I correct what is left. Every mode except MANUAL and HOLD uses it.",
    trap: "CRUISE_THROTTLE must be the throttle that really gives CRUISE_SPEED. If the pair is wrong, P and I fight the base instead of the ground.",
    live: ["des", "rate"],
    guide: true,
    gains: [
      { key: "CRUISE_THROTTLE", label: "Thr %", min: 5, max: 100, step: 1, digits: 0 },
      { key: "CRUISE_SPEED", label: "Speed", min: 0.1, max: 20, step: 0.1, digits: 1 },
      { key: "ATC_SPEED_P", label: "P", min: 0.01, max: 2, step: 0.01, digits: 2 },
      { key: "ATC_SPEED_I", label: "I", min: 0, max: 2, step: 0.01, digits: 2 },
      { key: "ATC_SPEED_D", label: "D", min: 0, max: 0.4, step: 0.001, digits: 3 },
    ],
    extras: [
      { key: "ATC_SPEED_FF", label: "FF", min: 0, max: 0.5, step: 0.01, digits: 2 },
      ...FLT("ATC_SPEED"),
      { key: "ATC_ACCEL_MAX", label: "ACC", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "ATC_DECEL_MAX", label: "DEC", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "ATC_BRAKE", label: "Brake", min: 0, max: 1, step: 1, digits: 0 },
      { key: "ATC_STOP_SPEED", label: "Stop", min: 0, max: 0.5, step: 0.01, digits: 2 },
    ],
  },
  {
    id: "bal",
    model: "math",
    title: "Balance",
    param: "ATC_BAL_*",
    kind: "PID",
    inner: true,
    unit: "° · throttle",
    axes: "lean",
    does: "Keeps a two-wheeled vehicle upright. The throttle asked for becomes a lean of up to BAL_PITCH_MAX, and this loop drives the wheels to hold that lean. It runs in every mode, HOLD and MANUAL too.",
    trap: "Tune it first, with a hand ready to catch the vehicle: without it no other loop has anything to stand on.",
    live: ["tar"],
    guide: true,
    gains: [
      { key: "ATC_BAL_P", label: "P", min: 0, max: 3, step: 0.01, digits: 2 },
      { key: "ATC_BAL_I", label: "I", min: 0, max: 3, step: 0.01, digits: 2 },
      { key: "ATC_BAL_D", label: "D", min: 0, max: 0.1, step: 0.001, digits: 3 },
    ],
    extras: [
      { key: "ATC_BAL_FF", label: "FF", min: 0, max: 0.5, step: 0.001, digits: 3 },
      ...FLT("ATC_BAL"),
      { key: "ATC_BAL_PIT_FF", label: "Pitch FF", min: 0, max: 1, step: 0.01, digits: 2 },
      { key: "BAL_PITCH_MAX", label: "Lean", min: 0, max: 15, step: 0.1, digits: 1 },
      { key: "BAL_PITCH_TRIM", label: "Trim", min: -2, max: 2, step: 0.1, digits: 1 },
    ],
  },
  {
    id: "mixer",
    model: "math",
    title: "Motors and steering",
    param: "MOT_*",
    kind: "mixer",
    unit: "outputs",
    axes: "mix",
    does: "Shares steering and throttle between the outputs. With one steering servo each goes to its own output. With skid steering the left side gets throttle plus steering and the right side throttle minus steering.",
    trap: "When both do not fit, MOT_STR_THR_MIX says which gives way: 0.5 is even, higher keeps the steering.",
    live: ["thr"],
    gains: [
      { key: "MOT_THR_MIN", label: "Min", min: 0, max: 20, step: 1, digits: 0 },
      { key: "MOT_THR_MAX", label: "Max", min: 5, max: 100, step: 1, digits: 0 },
      { key: "MOT_SLEWRATE", label: "Slew", min: 0, max: 1000, step: 10, digits: 0 },
    ],
    extras: [
      { key: "MOT_SPD_SCA_BASE", label: "Scale", min: 0, max: 10, step: 0.1, digits: 1 },
      { key: "MOT_STR_THR_MIX", label: "Mix", min: 0.2, max: 1, step: 0.01, digits: 2 },
      { key: "MOT_THST_EXPO", label: "Expo", min: -1, max: 1, step: 0.05, digits: 2 },
      { key: "MOT_THST_ASYM", label: "Rev", min: 1, max: 10, step: 0.1, digits: 1 },
      { key: "MOT_VEC_ANGLEMAX", label: "Angle", min: 0, max: 90, step: 1, digits: 0 },
    ],
  },
  {
    id: "sail",
    model: "heuristic",
    title: "Sail",
    param: "SAIL_*",
    kind: "trim",
    unit: "° · mainsail",
    axes: "mix",
    does: "Sets the mainsail from the wind: SAIL_ANGLE_IDEAL to the apparent wind, between SAIL_ANGLE_MIN and SAIL_ANGLE_MAX, and let out when the boat heels past SAIL_HEEL_MAX. In MANUAL the stick sets it.",
    trap: "It needs a wind direction (WNDVN_TYPE). Without a wind vane the vehicle does not arm.",
    gains: [
      { key: "SAIL_ANGLE_IDEAL", label: "Ideal", min: 0, max: 90, step: 1, digits: 0 },
      { key: "SAIL_HEEL_MAX", label: "Heel", min: 0, max: 90, step: 1, digits: 0 },
    ],
    extras: [
      { key: "SAIL_ANGLE_MIN", label: "Min", min: 0, max: 90, step: 1, digits: 0 },
      { key: "SAIL_ANGLE_MAX", label: "Max", min: 0, max: 90, step: 1, digits: 0 },
      { key: "SAIL_NO_GO_ANGLE", label: "No-go", min: 0, max: 90, step: 1, digits: 0 },
      { key: "ATC_SAIL_P", label: "Heel P", min: 0, max: 2, step: 0.01, digits: 2 },
      { key: "ATC_SAIL_I", label: "Heel I", min: 0, max: 2, step: 0.01, digits: 2 },
    ],
  },
];

export const EDGES: EdgeDef[] = [
  { from: "pilot", to: "mixer", label: "MANUAL" },
  { from: "pilot", to: "str_rate", label: "ACRO turn rate" },
  { from: "pilot", to: "turn", label: "STEERING" },
  { from: "pilot", to: "hdg", label: "SIMPLE heading" },
  { from: "pilot", to: "speed", label: "speed" },
  { from: "pilot", to: "sail", label: "mainsail" },
  { from: "nav", to: "pos", label: "moving target" },
  { from: "nav", to: "hdg", label: "bearing" },
  { from: "nav", to: "speed", label: "speed" },
  { from: "nav", to: "sail", label: "speed" },
  { from: "pos", to: "vel", label: "velocity" },
  { from: "vel", to: "turn", label: "sideways accel" },
  { from: "vel", to: "speed", label: "forward speed" },
  { from: "turn", to: "str_rate", label: "desired turn rate" },
  { from: "hdg", to: "str_rate", label: "desired turn rate" },
  { from: "str_rate", to: "mixer", label: "steering" },
  { from: "speed", to: "mixer", label: "throttle" },
  { from: "speed", to: "bal", label: "lean" },
  { from: "pilot", to: "bal", label: "lean" },
  { from: "bal", to: "mixer", label: "throttle" },
];

/** What decides the map: a balance bot has one more loop, a sailboat one more output. */
export type RoverBuild = { bal: boolean; sail: boolean; boat?: boolean };

export function buildOf(params: Record<string, number>): RoverBuild {
  const cls = Math.round(params.FRAME_CLASS ?? 0);
  return { bal: cls === 3, sail: Math.round(params.SAIL_ENABLE ?? 0) === 1, boat: cls === 2 };
}

export function layersOf(b: RoverBuild): LayerDef[] {
  return [
    { label: "command", ids: ["pilot", "nav"], band: "ends" },
    { label: "position", ids: ["pos", "vel"], band: "outer" },
    { label: "heading", ids: ["hdg", "turn"], band: "outer" },
    { label: "rates", ids: ["str_rate", "speed"], band: "inner" },
    ...(b.bal ? [{ label: "balance", ids: ["bal"], band: "inner" as const }] : []),
    { label: "outputs", ids: b.sail ? ["mixer", "sail"] : ["mixer"], band: "ends" },
  ];
}

export const LAYERS = layersOf({ bal: true, sail: true });

const NAV_MODES = ["nav", "pos", "vel", "turn", "str_rate", "speed", "mixer"];
const HEADING_MODES = ["hdg", "str_rate", "speed", "mixer"];

const MODE_NODES: Record<string, string[]> = {
  MANUAL: ["pilot", "mixer"],
  // Hold stops the motors and centres the steering: nothing is regulated, except the lean of a balance bot.
  HOLD: [],
  INITIALISING: [],
  ACRO: ["pilot", "str_rate", "speed", "mixer"],
  STEERING: ["pilot", "turn", "str_rate", "speed", "mixer"],
  SIMPLE: ["pilot", ...HEADING_MODES],
  LOITER: ["nav", ...HEADING_MODES],
  FOLLOW: ["nav", ...HEADING_MODES],
  AUTO: [...NAV_MODES, "hdg"],
  GUIDED: [...NAV_MODES, "hdg"],
  RTL: [...NAV_MODES, "hdg"],
  SMART_RTL: [...NAV_MODES, "hdg"],
  CIRCLE: NAV_MODES,
  DOCK: NAV_MODES,
};

/** Modes where the route gives the speed itself: the position controller does not run. */
const HEADING_NAV = new Set(["LOITER", "FOLLOW"]);

export function nodeBand(id: string): Band {
  return LAYERS.find((l) => l.ids.includes(id))?.band ?? "outer";
}

export function layoutRover(b: RoverBuild): CascadeLayout {
  const layers = layersOf(b);
  return layoutRanks(layers, preferredLayoutWidth(layers), BAND_LABEL, 0);
}

export function modeKeyOf(mode: string): string {
  const m = (mode || "").toUpperCase();
  if (m === "ALL") return "ALL";
  return MODE_NODES[m] ? m : "MANUAL";
}

export function nodesLiveIn(mode: string, s?: Pick<Sample, "params">): Set<string> {
  const m = modeKeyOf(mode);
  const b = buildOf(s?.params ?? {});
  const has = (id: string) => (id !== "bal" || b.bal) && (id !== "sail" || b.sail);
  if (m === "ALL") return new Set(NODES.map((n) => n.id).filter(has));
  const set = new Set(MODE_NODES[m]);
  if (b.bal && m !== "INITIALISING") {
    set.add("bal");
    set.add("mixer");
  }
  if (b.sail && set.size) set.add("sail");
  return set;
}

export function edgeLiveIn(edge: EdgeDef, mode: string, live: Set<string>): boolean {
  if (!live.has(edge.from) || !live.has(edge.to)) return false;
  const m = modeKeyOf(mode);
  if (m === "ALL") return true;
  if (edge.from === "pilot" && edge.to === "mixer") return m === "MANUAL";
  if (edge.from === "pilot" && edge.to === "str_rate") return m === "ACRO";
  if (edge.from === "pilot" && edge.to === "turn") return m === "STEERING";
  if (edge.from === "pilot" && edge.to === "hdg") return m === "SIMPLE";
  if (edge.from === "pilot" && edge.to === "bal") return m === "MANUAL";
  if (edge.from === "nav" && edge.to === "speed") return HEADING_NAV.has(m);
  // On a balance bot the speed loop asks for a lean, and the balance loop has the throttle.
  if (edge.from === "speed" && edge.to === "mixer") return !live.has("bal");
  return true;
}

const SOURCES = new Set(["pilot", "nav"]);
const SINKS = new Set(["mixer", "sail"]);

/** Live graph for a mode: every block sits on a path from the sticks or the route to an output. */
export function auditModeGraph(mode: string, s?: Pick<Sample, "params">): string[] {
  const live = nodesLiveIn(mode, s);
  const edges = EDGES.filter((e) => edgeLiveIn(e, mode, live));
  const issues: string[] = [];
  const hold = modeKeyOf(mode) === "HOLD";
  const reach = new Set<string>();
  const stack = [...live].filter((id) => SOURCES.has(id) || (hold && id === "bal"));
  while (stack.length) {
    const id = stack.pop()!;
    if (reach.has(id)) continue;
    reach.add(id);
    for (const e of edges) if (e.from === id) stack.push(e.to);
  }
  for (const id of live) {
    if (!reach.has(id)) issues.push(`${mode}: ${id} unreachable from the command`);
    if (!SINKS.has(id) && !edges.some((e) => e.from === id)) issues.push(`${mode}: ${id} has no out`);
  }
  return issues;
}

export function auditAllModes(): string[] {
  const builds = [{}, { FRAME_CLASS: 3 }, { SAIL_ENABLE: 1 }];
  return builds.flatMap((params) => ["ALL", ...Object.keys(MODE_NODES)].flatMap((m) => auditModeGraph(m, { params: params as Record<string, number> })));
}

/** The modes on the quick buttons. */
export const MODES = ["MANUAL", "HOLD", "ACRO", "STEERING", "AUTO", "GUIDED", "RTL", "SMART_RTL"];
