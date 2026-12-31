import { useEffect, useState } from "react";
import { LoopLiveBox, loopBoxHit } from "../components/LoopPids";
import { ModelTag } from "../components/ModelTag";
import { SchemeDoc, SchemeKey, SchemeKnobs, loopCls, namedGains, schemeHit } from "../components/SchemeKnobs";
import { PaneHead } from "../components/Studio";
import { useT } from "../i18n/i18n";
import { usePicked, useVehicle, useViewSample, viewBuffer } from "../mav/view";
import type { Sample } from "../mav/types";
import { NODES, nodesLiveIn } from "./cascade";
import { lateralMax, lateralNow, routeNow, type RouteNow } from "./drive";

const COL = { cyan: "#4fc3f7", amber: "#ffb74d", dim: "#8b98a8", line: "#3a4652", ok: "#81c784", ink: "#e8eef4", bg: "#0c0e11" };
const WIKI = "https://ardupilot.org/rover/docs/rover-tuning-navigation.html";
const G = 9.80665;
const RAD = Math.PI / 180;

/** The map in the scheme's own units: north up, the rover in the middle. */
const MAP = { x: 12, y: 8, w: 420, h: 314 };
const CX = MAP.x + MAP.w / 2;
const CY = MAP.y + MAP.h / 2;
const HALF = MAP.h / 2 - 12;
const TRAIL_S = 60;
/** Metres from the middle to the edge. */
const SCALES = [5, 8, 12, 20, 30, 50, 80, 120, 200, 400, 800, 1600];

/** Shown while no route is live: right of the line and turning back to it. */
const EXAMPLE: RouteNow = { target: { bearing: 38, dist: 13 }, want: 25, xtrack: -2.4, track: 48.6 };

function pickScale(m: number): number {
  return SCALES.find((s) => s >= m) ?? SCALES[SCALES.length - 1];
}

function trailPath(buf: Sample[], now: Sample, k: number): string {
  if (now.lat == null || now.lon == null) return "";
  const kE = 111320 * Math.cos(now.lat * RAD);
  let d = "";
  let last = -1;
  for (const p of buf) {
    if (p.t < now.t - TRAIL_S || p.t > now.t || p.lat == null || p.lon == null || p.t - last < 0.25) continue;
    last = p.t;
    d += `${d ? "L" : "M"}${(CX + (p.lon - now.lon) * kE * k).toFixed(1)} ${(CY - (p.lat - now.lat) * 111320 * k).toFixed(1)}`;
  }
  return d ? `${d}L${CX} ${CY}` : "";
}

type Hit = { picked: boolean; onPick: () => void };

function RouteScene({ hit, offOn, distOn }: { hit: Hit; offOn: boolean; distOn: boolean }) {
  const t = useT();
  const s = useViewSample();
  const buf = viewBuffer(useVehicle());
  const real = routeNow(s);
  const n = real ?? EXAMPLE;
  const radius = real ? s.params?.WP_RADIUS : 2;
  const want = pickScale(Math.max(Math.min(n.target.dist * 1.15, 60), Math.abs(n.xtrack) * 1.6, (radius ?? 0) * 2.2, 5));
  const [top, setTop] = useState(want);
  // Out at once; in only when the picture gets small, so the scale does not flicker.
  const next = want > top || want < top * 0.5 ? want : top;
  useEffect(() => {
    if (next !== top) setTop(next);
  }, [next, top]);
  const k = HALF / next;
  const at = (bearing: number, m: number) => ({ x: CX + Math.sin(bearing * RAD) * m * k, y: CY - Math.cos(bearing * RAD) * m * k });
  const wp = at(n.target.bearing, n.target.dist);
  const foot = n.track == null ? null : at(n.track + 90, n.xtrack);
  const far = n.track == null ? null : { x: Math.sin(n.track * RAD) * 900, y: -Math.cos(n.track * RAD) * 900 };
  const yaw = real ? s.yaw : 14;
  const aim = n.want == null ? null : { from: at(n.want, 26 / k), to: at(n.want, 74 / k) };
  const off = Math.abs(n.xtrack);
  const [says, tint] = !real
    ? [t("example"), COL.dim]
    : n.track == null
      ? [t("Drives to a point"), COL.amber]
      : off < 0.5
        ? [t("On the line"), COL.ok]
        : [t("Returns to the line"), COL.amber];
  const halo = { paintOrder: "stroke" as const, stroke: "#101418", strokeWidth: 3 };

  return (
    <g>
      <defs>
        <clipPath id="roverRouteMap"><rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" /></clipPath>
        <marker id="routeArr" markerWidth="7" markerHeight="7" refX="5" refY="3.5" orient="auto"><polygon points="0 0, 7 3.5, 0 7" fill={COL.amber} /></marker>
      </defs>
      <g {...loopBoxHit(hit.onPick)}><rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" fill="#141b22" /></g>
      <g clipPath="url(#roverRouteMap)" pointerEvents="none" opacity={real ? 1 : 0.6}>
        {real ? <path d={trailPath(buf, s, k)} fill="none" stroke={COL.cyan} strokeWidth="1.6" opacity="0.55" strokeLinejoin="round" /> : null}
        {foot && far ? <line x1={foot.x - far.x} y1={foot.y - far.y} x2={foot.x + far.x} y2={foot.y + far.y} stroke={offOn ? COL.amber : COL.ink} strokeWidth={offOn ? 2.8 : 2} opacity="0.85" /> : null}
        {foot && off * k > 6 ? <line x1={CX} y1={CY} x2={foot.x} y2={foot.y} stroke={offOn ? COL.amber : COL.dim} strokeWidth={offOn ? 2.4 : 1.3} strokeDasharray="3 3" /> : null}
        {radius != null && radius > 0 ? <circle cx={wp.x} cy={wp.y} r={radius * k} fill="none" stroke={COL.amber} strokeWidth={distOn ? 2 : 1.2} strokeDasharray="5 5" opacity={distOn ? 0.95 : 0.5} /> : null}
        <polygon points={`${wp.x},${wp.y - 6} ${wp.x + 6},${wp.y} ${wp.x},${wp.y + 6} ${wp.x - 6},${wp.y}`} fill={COL.bg} stroke={COL.ink} strokeWidth="1.6" />
        {aim ? <line x1={aim.from.x} y1={aim.from.y} x2={aim.to.x} y2={aim.to.y} stroke={COL.amber} strokeWidth="2.2" markerEnd="url(#routeArr)" /> : null}
        <g transform={`translate(${CX} ${CY}) rotate(${yaw})`} fill="#1a1e24" stroke={COL.cyan} strokeWidth="1.7" strokeLinejoin="round">
          <rect x="-8" y="-15" width="16" height="30" rx="3.5" />
          <polygon points="0,-12 -4,-5 4,-5" fill={COL.cyan} />
          {[[-11, -9], [11, -9], [-11, 9], [11, 9]].map(([x, y]) => <rect key={`${x}${y}`} x={x - 2.4} y={y - 5} width="4.8" height="10" rx="1.4" />)}
        </g>
      </g>
      <text x={MAP.x + 10} y={MAP.y + 18} fill={tint} fontSize="12" fontWeight="700" pointerEvents="none" {...halo}>{says}</text>
      <g pointerEvents="none">
        <line x1={MAP.x + 12} y1={MAP.y + MAP.h - 12} x2={MAP.x + 12 + (next / 4) * k} y2={MAP.y + MAP.h - 12} stroke={COL.dim} strokeWidth="2" />
        <text x={MAP.x + 12} y={MAP.y + MAP.h - 18} fill={COL.dim} fontSize="9" {...halo}>{t("{n} m", { n: next / 4 })}</text>
        <g transform={`translate(${MAP.x + MAP.w - 16} ${MAP.y + 16})`}>
          <polygon points="0,-9 4,2 0,-1 -4,2" fill={COL.dim} />
          <text y="13" textAnchor="middle" fill={COL.dim} fontSize="9">{t("N")}</text>
        </g>
      </g>
      <rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" fill="none" pointerEvents="none" stroke={hit.picked ? COL.amber : COL.line} strokeWidth={hit.picked ? 1.8 : 1.1} />
    </g>
  );
}

const fmt = (v: number | null | undefined, d: number): string => (v == null || !Number.isFinite(v) ? "—" : v.toFixed(d));

function doc(t: (key: string) => string, pick: string | null): string[] {
  switch (pick) {
    case "off":
      return [t("Metres from the line between the last waypoint and the next. The position controller turns this distance into a speed back to the line: PSC_POS_P metres per second for each metre."), t("A steady distance on a straight is a side wind, a slope or a compass that is off. A swing from side to side is weaving: PSC_VEL_P too high, or a turn rate loop that is not tuned.")];
    case "dist":
      return [t("Distance to the waypoint. The vehicle cuts the corner, but passes within WP_RADIUS or TURN_RADIUS of the point, whichever is larger. The higher the speed and the lower the acceleration limits, the more it cuts.")];
    case "speed":
      return [t("The route's speed: up to WP_SPEED, less before a corner so that the turn stays under ATC_TURN_MAX_G. WP_ACCEL 0 uses ATC_ACCEL_MAX and ATC_DECEL_MAX.")];
    case "rate":
      return [t("The turn rate the route asks for, and the one the gyro measures. In AUTO it comes from the sideways acceleration; in a pivot turn, from the heading error.")];
    case "lat":
      return [t("Sideways acceleration = speed × turn rate, in g. ATC_TURN_MAX_G is the most the vehicle may use. A tall or narrow vehicle tips over at less than a low one."), t("Turn rate = sideways acceleration ÷ speed. At twice the speed the same acceleration gives half the turn rate and four times the radius.")];
    case "pivot":
      return [t("A vehicle with skid steering stops at a corner sharper than WP_PIVOT_ANGLE and turns on the spot at up to WP_PIVOT_RATE. 0 turns it off. A vehicle with one steering servo cannot do it.")];
    default:
      return [
        t("The amber arrow is the heading the route asks for. The white line joins the last waypoint and the next, and the dashed circle is WP_RADIUS."),
        t("Tune the speed and turn rate loops in ACRO before this. On the wiki PSC_VEL_P goes up until the corners are clean without weaving on the straights."),
      ];
  }
}

/** The route: where the rover is against its line, and what the navigation asks the two inner loops for. */
export function RouteScheme({ sel, compact }: { sel: "nav" | "turn"; compact?: boolean }) {
  const t = useT();
  const node = NODES.find((n) => n.id === sel)!;
  const nav = NODES.find((n) => n.id === "nav")!;
  const face = usePicked(
    (s) => ({ mode: s.mode, idle: s.ok && !nodesLiveIn(s.mode, s).has(sel), turnG: s.params?.ATC_TURN_MAX_G, pivot: s.params?.WP_PIVOT_ANGLE, radius: s.params?.WP_RADIUS, wp: s.params?.WP_SPEED }),
    (a, b) => a.mode === b.mode && a.idle === b.idle && a.turnG === b.turnG && a.pivot === b.pivot && a.radius === b.radius && a.wp === b.wp,
  );
  const [pick, setPick] = useState<string | null>(sel === "turn" ? "lat" : null);
  useEffect(() => setPick(sel === "turn" ? "lat" : null), [sel]);
  const hit = (id: string) => schemeHit(id, pick, setPick);
  const keys: Record<string, string[]> = {
    off: ["PSC_POS_P"],
    dist: ["WP_RADIUS", "TURN_RADIUS"],
    speed: ["WP_SPEED", "WP_ACCEL", "WP_JERK"],
    rate: ["ATC_STR_RAT_MAX", "ATC_STR_ACC_MAX"],
    lat: ["ATC_TURN_MAX_G"],
    pivot: ["WP_PIVOT_ANGLE", "WP_PIVOT_RATE", "WP_PIVOT_DELAY"],
  };
  const knobs = namedGains(NODES.flatMap((n) => [n.gains, n.extras ?? []]), pick ? keys[pick] ?? [] : []);
  const box = (i: number) => ({ x: 450 + (i % 2) * 222, y: 8 + Math.floor(i / 2) * 107, w: 212, h: 98 });
  const g = (s: Sample) => {
    const a = lateralNow(s);
    return a == null ? null : a / G;
  };

  return (
    <div className={loopCls(compact)}>
      {face.idle && !compact ? (
        <p className="warn">
          {t("In {mode} this loop is not running: the autopilot is not turning it. You can inspect gains, but they will not change behaviour until the mode closes the loop.", { mode: face.mode || t("this mode") })}
        </p>
      ) : null}
      <PaneHead>
        <b>{sel === "turn" ? t("Turn by speed · ATC_TURN_MAX_G") : t("Route · WP")}</b>
        <ModelTag kind={node.model} />
      </PaneHead>
      {compact ? null : <p className="loop-lead">{t("The route asks for two things: a turn rate and a speed. The two inner loops deliver them.")}</p>}
      <div className="loop-board" onClick={() => setPick(null)}>
        <svg viewBox="0 0 900 330" style={{ aspectRatio: "900 / 330" }} preserveAspectRatio="xMidYMid meet" role="img" aria-label={t("Route")}>
          <RouteScene hit={hit("map")} offOn={pick === "off"} distOn={pick === "dist"} />
          <LoopLiveBox {...box(0)} stroke={COL.amber} title={t("off the line")} sub={`PSC_POS_P`} value="—" liveText={(n) => t("{v} m", { v: fmt(n, 2) })} pick={(p) => p.xtrack ?? null} fit="abs" spanMin={1} mark="later" {...hit("off")} />
          <LoopLiveBox {...box(1)} stroke={COL.ink} title={t("to the waypoint")} sub={`WP_RADIUS ${fmt(face.radius, 1)} m`} value="—" liveText={(n) => t("{v} m", { v: fmt(n, 0) })} pick={(p) => p.wp_dist ?? null} mark="later" {...hit("dist")} />
          <LoopLiveBox {...box(2)} stroke={COL.cyan} stroke2={COL.amber} title={t("speed")} sub={`WP_SPEED ${fmt(face.wp, 1)} m/s`} value="—" liveText={(n) => t("{v} m/s", { v: fmt(n, 1) })} pick={(p) => p.spd ?? p.gspd} pick2={(p) => p.spd_des ?? null} fit="band" spanMin={1} mark="later" {...hit("speed")} />
          <LoopLiveBox {...box(3)} stroke={COL.cyan} stroke2={COL.amber} title={t("turn rate")} sub={t("amber: asked for")} value="—" liveText={(n) => t("{v} °/s", { v: fmt(n, 0) })} pick={(p) => p.yaw_rate} pick2={(p) => p.yaw_des} fit="abs" spanMin={10} mark="struct" {...hit("rate")} />
          <LoopLiveBox
            {...box(4)}
            stroke={COL.cyan}
            title={t("sideways acceleration")}
            note={(p) => {
              const lim = lateralMax(p.params ?? {});
              const a = lateralNow(p);
              return lim == null ? "ATC_TURN_MAX_G" : a == null ? t("limit {g} g", { g: fmt(lim / G, 2) }) : t("{pct}% of ATC_TURN_MAX_G {g}", { pct: Math.round((Math.abs(a) / lim) * 100), g: fmt(lim / G, 2) });
            }}
            value="—"
            liveText={(n) => `${fmt(n, 2)} g`}
            pick={g}
            fit="abs"
            spanMin={0.1}
            mark="tune"
            {...hit("lat")}
          />
          <LoopLiveBox {...box(5)} stroke={COL.dim} title={t("pivot turn")} sub={t("skid steering only")} value={face.pivot == null ? "—" : face.pivot > 0 ? t("from {v}°", { v: Math.round(face.pivot) }) : t("off")} pick={() => null} mark="later" {...hit("pivot")} />
        </svg>
      </div>
      <SchemeKey />
      {compact ? null : (
        <>
          <SchemeKnobs node={sel === "turn" ? node : nav} axis="yaw" gains={knobs} picked={pick === "map" ? null : pick} quiet />
          <SchemeDoc lines={doc(t, pick)} href={WIKI} wiki="Tuning Navigation" />
        </>
      )}
    </div>
  );
}
