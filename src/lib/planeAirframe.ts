import { outputFunctions, planOutputs, type OutputUse, type Plan } from "./outputPlan";

/** Plane surface layouts as ArduPlane output functions (SRV_Channel.h). */
export type Layout = "conventional" | "wing" | "vtail";
export type LayoutKind = Layout | "other";

export type Surface = OutputUse;

const THROTTLE: Surface = { key: "throttle", title: "Throttle", fn: 70 };

/** What each layout puts on outputs. Throttle is listed so it is checked, but a layout change keeps it. */
export const LAYOUT_SURFACES: Record<Layout, Surface[]> = {
  conventional: [
    { key: "aileron", title: "Aileron", fn: 4 },
    { key: "elevator", title: "Elevator", fn: 19 },
    THROTTLE,
    { key: "rudder", title: "Rudder", fn: 21 },
  ],
  wing: [
    { key: "elevon_left", title: "Left elevon", fn: 77 },
    { key: "elevon_right", title: "Right elevon", fn: 78 },
    THROTTLE,
  ],
  vtail: [
    { key: "aileron", title: "Aileron", fn: 4 },
    { key: "vtail_left", title: "Left ruddervator", fn: 79 },
    { key: "vtail_right", title: "Right ruddervator", fn: 80 },
    THROTTLE,
  ],
};

export const LAYOUT_NAMES: Record<LayoutKind, string> = { conventional: "Conventional", wing: "Flying wing", vtail: "V-tail", other: "Other layout" };

/** Every function a layout change may move: the primary surfaces of all three layouts. */
const SURFACE_FNS = new Set([4, 19, 21, 77, 78, 79, 80]);
/** Flaperons and split throttles make a layout this page does not draw. */
const OTHER_FNS = new Set([24, 25, 73, 74]);
/** ArduPlane's default outputs: SERVO1 aileron, 2 elevator, 3 throttle, 4 rudder. */
const DEFAULT_OUT: Record<number, number> = { 4: 1, 19: 2, 70: 3, 21: 4, 77: 1, 78: 2, 79: 2, 80: 4 };

/** The layout the outputs describe now; null when the parameters are missing or no surface is on an output. */
export function classifyLayout(params: Record<string, number> | undefined): LayoutKind | null {
  if (!params) return null;
  const fns = new Set(outputFunctions(params).filter((f): f is number => f != null));
  if (!fns.size) return null;
  const has = (...list: number[]) => list.some((f) => fns.has(f));
  if (has(...OTHER_FNS)) return "other";
  const elevon = has(77, 78);
  const vtail = has(79, 80);
  const conv = has(4, 19, 21);
  if (elevon && (vtail || has(21, 19))) return "other";
  if (elevon) return "wing";
  if (vtail) return has(19, 21) ? "other" : "vtail";
  if (conv) return "conventional";
  return null;
}

/** Surfaces a step should list: the layout's own, or the conventional set for a layout that is not drawn. */
export function surfacesFor(kind: LayoutKind | null): Surface[] {
  return LAYOUT_SURFACES[kind && kind !== "other" ? kind : "conventional"];
}

/** Output changes for a layout. Throttle stays where it is, and never takes an output a surface leaves. */
export function outputPlan(params: Record<string, number>, layout: Layout): Plan {
  return planOutputs(params, LAYOUT_SURFACES[layout], SURFACE_FNS, DEFAULT_OUT, new Set([THROTTLE.fn]));
}
