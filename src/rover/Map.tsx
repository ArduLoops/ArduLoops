import { useMemo } from "react";
import { SLOT, livePart, type LivePart } from "../components/LiveNum";
import { LoopMap, type LoopMapDef, type LoopMapProps } from "../components/LoopMap";
import { t } from "../i18n/i18n";
import type { NodeDef } from "../lib/gains";
import type { Sample } from "../mav/types";
import { usePicked } from "../mav/view";
import { EDGES, NODES, buildOf, edgeLiveIn, layoutRover, nodeBand, nodesLiveIn } from "./cascade";
import { lateralNow } from "./drive";
import { RoverGuide } from "./FrameGuide";

function cardLive(node: NodeDef, s: Sample): LivePart[] | null {
  const rate = t("{v} °/s", { v: SLOT });
  const speed = t("{v} m/s", { v: SLOT });
  switch (node.id) {
    case "pilot":
      return [livePart(t("str {v}%", { v: SLOT }), s.cmd, 0, 4), livePart(t("thr {v}%", { v: SLOT }), s.thr_cmd, 0, 4)];
    case "nav":
      return s.wp_dist == null ? null : [livePart(t("{v} m", { v: SLOT }), s.wp_dist, 0, 5)];
    case "pos":
      return s.xtrack == null ? null : [livePart(t("off {v} m", { v: SLOT }), s.xtrack, 1, 5)];
    case "hdg":
      return s.nav_hdg == null ? null : [livePart(`${SLOT}°`, s.nav_hdg, 0, 4)];
    case "turn": {
      const a = lateralNow(s);
      return a == null ? null : [livePart(`${SLOT} g`, a / 9.80665, 2, 5)];
    }
    case "str_rate":
      return [livePart(rate, s.yaw_rate, 1, 6)];
    case "speed": {
      const v = s.spd ?? s.gspd;
      return v == null ? null : [livePart(speed, v, 1, 5)];
    }
    case "bal":
      return [livePart(`${SLOT}°`, s.pitch, 1, 5)];
    case "mixer":
      return s.thr_out == null ? null : [livePart(t("thr {v}%", { v: SLOT }), s.thr_out, 0, 4)];
    case "sail":
      return [livePart(t("heel {v}°", { v: SLOT }), s.roll, 0, 4)];
    default:
      return null;
  }
}

const DEF: LoopMapDef = {
  id: "rover",
  nodes: NODES,
  edges: EDGES,
  live: nodesLiveIn,
  edgeLive: edgeLiveIn,
  bandOf: nodeBand,
  cardLive,
  boundary: "boundary · the route becomes a turn rate and a speed",
  keyTune: "tune · ACRO first",
  keyLater: "sometimes · after these",
};

export function RoverMap(props: LoopMapProps) {
  const build = usePicked((s) => buildOf(s.params ?? {}), (a, b) => a.bal === b.bal && a.sail === b.sail && a.boat === b.boat);
  const layout = useMemo(() => layoutRover(build), [build]);
  return <LoopMap {...props} def={DEF} layout={layout} guide={(focus, band) => <RoverGuide focus={focus} band={band} build={build} />} />;
}
