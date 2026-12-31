import { useMemo } from "react";
import { preferredLayoutWidth } from "../lib/layout";
import { t } from "../i18n/i18n";
import { axisTar, axisView, type Axis } from "../mav/axis";
import { SLOT, livePart, type LivePart } from "../components/LiveNum";
import { LoopMap, type LoopMapDef, type LoopMapProps } from "../components/LoopMap";
import type { Sample } from "../mav/types";
import { EDGES, LAYERS, NODES, edgeLiveIn, layoutPlane, nodeBand, nodesLiveIn, type NodeDef } from "./cascade";
import { PlaneGuide } from "./FrameGuide";

function nodeAxis(id: string): Axis {
  if (id === "ptch_ang" || id === "ptch_rate" || id === "elevator") return "pitch";
  if (id === "yaw_damp" || id === "rudder") return "yaw";
  return "roll";
}

function stickLive(s: Sample): LivePart[] {
  const r = axisView(s, "roll").cmd;
  const p = axisView(s, "pitch").cmd;
  const y = axisView(s, "yaw").cmd;
  const thr = ((s.thr_cmd ?? 0) + 100) / 2;
  return [livePart(`R${SLOT}°`, r, 0, 4), livePart(`P${SLOT}°`, p, 0, 4), livePart(`T${SLOT}`, thr, 0, 3), livePart(`Y${SLOT}`, y, 0, 4)];
}

function cardLive(node: NodeDef, s: Sample): LivePart[] | null {
  if (node.id === "pilot") return stickLive(s);
  const v = axisView(s, nodeAxis(node.id));
  const tar = axisTar(v);
  if (node.id === "rll_ang" || node.id === "ptch_ang") return [livePart(`${SLOT}°`, tar, 1, 6)];
  if (node.id === "rll_rate") return [livePart(t("{v} °/s", { v: SLOT }), s.rate || 0, 1, 6)];
  if (node.id === "ptch_rate") return [livePart(t("{v} °/s", { v: SLOT }), s.pitch_rate || 0, 1, 6)];
  if (node.id === "yaw_damp") return [livePart(t("{v} °/s", { v: SLOT }), s.yaw_rate || 0, 1, 6)];
  if (node.id === "ahrs") return [livePart(`${SLOT}°`, s.roll || 0, 1, 6)];
  if (node.id === "tecs" && s.aspd != null) return [livePart(t("{v} m/s", { v: SLOT }), s.aspd, 1, 5)];
  if (node.id === "throttle" && s.thr_out != null) return [livePart(t("thr {v}%", { v: SLOT }), s.thr_out, 0, 4)];
  if ((node.id === "aileron" || node.id === "elevator" || node.id === "rudder") && s.aspd != null) {
    return [livePart(t("{v} m/s", { v: SLOT }), s.aspd, 1, 5)];
  }
  return null;
}

const DEF: LoopMapDef = {
  id: "plane",
  nodes: NODES,
  edges: EDGES,
  live: nodesLiveIn,
  edgeLive: edgeLiveIn,
  bandOf: nodeBand,
  cardLive,
  boundary: "boundary · bank becomes desired angle",
  keyTune: "tune · FBWA first",
  keyLater: "sometimes · after rate",
};

export function PlaneMap(props: LoopMapProps) {
  const layout = useMemo(() => layoutPlane(preferredLayoutWidth(LAYERS), 0), []);
  return <LoopMap {...props} def={DEF} layout={layout} guide={(focus, band) => <PlaneGuide focus={focus} band={band} />} />;
}
