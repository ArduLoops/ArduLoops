import {
  EDGES as COPTER_EDGES,
  NODES as COPTER_NODES,
  edgeShownIn as copterEdge,
  isBandId as copterBand,
  nodeBand as copterNodeBand,
  nodesLiveIn as copterLive,
} from "../cascade";
import type { EdgeDef, NodeDef } from "./gains";
import type { Sample } from "../mav/types";
import {
  EDGES as PLANE_EDGES,
  NODES as PLANE_NODES,
  edgeLiveIn as planeEdge,
  isBandId as planeBand,
  nodeBand as planeNodeBand,
  nodesLiveIn as planeLive,
} from "../plane/cascade";
import {
  EDGES as ROVER_EDGES,
  NODES as ROVER_NODES,
  buildOf,
  edgeLiveIn as roverEdge,
  isBandId as roverBand,
  nodeBand as roverNodeBand,
  nodesLiveIn as roverLive,
} from "../rover/cascade";
import type { Vehicle } from "./vehicle";

type LoopMap = {
  nodes: NodeDef[];
  edges: EdgeDef[];
  live: (s: Sample) => Set<string>;
  edgeOn: (e: EdgeDef, mode: string, live: Set<string>) => boolean;
  isBand: (id: string) => boolean;
  bandOf: (id: string) => string;
};

/** Each vehicle type's loop map, behind one set of questions. */
const MAPS: Record<Vehicle, LoopMap> = {
  copter: { nodes: COPTER_NODES, edges: COPTER_EDGES, live: (s) => copterLive(s.mode), edgeOn: copterEdge, isBand: copterBand, bandOf: copterNodeBand },
  plane: { nodes: PLANE_NODES, edges: PLANE_EDGES, live: (s) => planeLive(s.mode, s), edgeOn: planeEdge, isBand: planeBand, bandOf: planeNodeBand },
  rover: { nodes: ROVER_NODES, edges: ROVER_EDGES, live: (s) => roverLive(s.mode, s), edgeOn: roverEdge, isBand: roverBand, bandOf: roverNodeBand },
};

export function vehicleNodes(frame: Vehicle): NodeDef[] {
  return MAPS[frame].nodes;
}

/** The blocks the current mode runs. */
export function liveSet(frame: Vehicle, s: Sample): Set<string> {
  return MAPS[frame].live(s);
}

export function isScopeBand(frame: Vehicle, id: string | null): boolean {
  return !!id && MAPS[frame].isBand(id);
}

/** Cascade order, only blocks this mode actually closes. */
export function liveNodes(frame: Vehicle, s: Sample): NodeDef[] {
  const live = liveSet(frame, s);
  return MAPS[frame].nodes.filter((n) => live.has(n.id));
}

export function neighborIds(frame: Vehicle, sel: string | null, s: Sample): Set<string> {
  const out = new Set<string>();
  if (!sel || isScopeBand(frame, sel)) return out;
  const live = liveSet(frame, s);
  const { edges, edgeOn } = MAPS[frame];
  for (const e of edges) {
    if (!edgeOn(e, s.mode, live)) continue;
    if (e.from === sel && live.has(e.to)) out.add(e.to);
    if (e.to === sel && live.has(e.from)) out.add(e.from);
  }
  return out;
}

export function defaultWatch(frame: Vehicle, sel: string | null, s: Sample): string[] {
  const live = liveSet(frame, s);
  if (!sel) return [];
  const { nodes, bandOf } = MAPS[frame];
  if (isScopeBand(frame, sel)) return nodes.filter((n) => live.has(n.id) && bandOf(n.id) === sel).map((n) => n.id);
  if (!live.has(sel)) return [];
  return [sel, ...neighborIds(frame, sel, s)];
}

/** What rebuilds the picker: the mode, a plane on the ground (runway steer), a rover's extra loops. */
export function watchModeKey(frame: Vehicle, s: Sample): string {
  if (frame === "plane") return `${s.mode}:${liveSet(frame, s).has("steer") ? 1 : 0}`;
  if (frame === "rover") {
    const b = buildOf(s.params ?? {});
    return `${s.mode}:${b.bal ? 1 : 0}${b.sail ? 1 : 0}`;
  }
  return s.mode || "";
}
