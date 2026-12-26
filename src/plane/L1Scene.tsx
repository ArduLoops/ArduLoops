import { loopBoxHit } from "../components/LoopPids";
import { useT } from "../i18n/i18n";
import { useVehicle, useViewSample, viewBuffer } from "../mav/view";
import type { Sample } from "../mav/types";
import { useScale } from "./EnergyScene";
import { l1Now, type L1Now } from "./l1";

const COL = { cyan: "#4fc3f7", amber: "#ffb74d", dim: "#8b98a8", line: "#3a4652", ok: "#81c784", ink: "#e8eef4", bg: "#0c0e11" };

/** Layout in the scheme's own units: a map with north up and the plane in the middle. */
export const MAP = { x: 12, y: 8, w: 420, h: 314 };
const CX = MAP.x + MAP.w / 2;
const CY = MAP.y + MAP.h / 2;
const HALF = MAP.h / 2 - 6;
const TRAIL_S = 30;
const RAD = Math.PI / 180;

/** Shown while L1 is not flying the plane: left of the line and on the way back. */
const EXAMPLE: L1Now = { phase: "line", speed: 22, course: 14, l1m: 89, bearing: 58, nu: 44, xtrack: 34, track: 35.5, target: null, radius: null };

function trailPath(buf: Sample[], now: Sample, pxPerM: number): string {
  if (now.lat == null || now.lon == null) return "";
  const kE = 111320 * Math.cos(now.lat * RAD);
  let d = "";
  let last = -1;
  for (const p of buf) {
    if (p.t < now.t - TRAIL_S || p.t > now.t || p.lat == null || p.lon == null || p.t - last < 0.25) continue;
    last = p.t;
    d += `${d ? "L" : "M"}${(CX + (p.lon - now.lon) * kE * pxPerM).toFixed(1)} ${(CY - (p.lat - now.lat) * 111320 * pxPerM).toFixed(1)}`;
  }
  return d ? `${d}L${CX} ${CY}` : "";
}

type Hit = { picked: boolean; onPick: () => void };

/** The plane, the line and the L1 point it aims at, live. The plane has left the trail behind it. */
export function L1Scene({ live, hit, l1On, nuOn, xOn, vOn }: { live: boolean; hit: Hit; l1On: boolean; nuOn: boolean; xOn: boolean; vOn: boolean }) {
  const t = useT();
  const s = useViewSample();
  const vehicle = useVehicle();
  const buf = viewBuffer(vehicle);
  const real = live ? l1Now(s, buf) : null;
  const n = real ?? EXAMPLE;
  const top = useScale(Math.max(n.l1m, Math.min(Math.abs(n.xtrack), n.l1m * 3), n.radius != null ? Math.min(n.radius * 1.4, n.l1m * 4) : 0));
  const k = HALF / top;
  /** Page point at a bearing and a distance in metres from the plane. */
  const at = (bearing: number, m: number) => ({ x: CX + Math.sin(bearing * RAD) * m * k, y: CY - Math.cos(bearing * RAD) * m * k });

  const circle = n.phase === "circle";
  const p1 = at(n.bearing, n.l1m);
  const foot = at(n.track + 90, n.xtrack);
  const far = { x: Math.sin(n.track * RAD) * 900, y: -Math.cos(n.track * RAD) * 900 };
  // The name goes past the point and to the side of the line the plane is not on.
  const side = n.xtrack >= 0 ? 90 : -90;
  const name = { x: p1.x + Math.sin((n.track + side) * RAD) * 17, y: p1.y - Math.cos((n.track + side) * RAD) * 17 };
  const wp = n.target && n.target.dist * k < 900 ? at(n.target.bearing, n.target.dist) : null;
  const nuR = Math.min(46, n.l1m * k * 0.6);
  const arcA = at(n.course, nuR / k);
  const arcB = at(n.bearing, nuR / k);
  const nuMid = at(n.course + n.nu / 2, (nuR + 13) / k);
  const nose = at(n.course, 25 / k);
  const tip = at(n.course, (25 + Math.min(54, n.speed * 1.8)) / k);
  const yaw = real ? s.yaw : n.course;
  const off = Math.abs(n.xtrack);
  const [says, tint] = !real
    ? [t("example"), COL.dim]
    : n.phase === "circle"
      ? [t("Holds the circle"), COL.ok]
      : n.phase === "capture"
        ? [t("Flies to the circle"), COL.amber]
        : off < 4 && Math.abs(n.nu) < 6
          ? [t("On the line"), COL.ok]
          : [t("Returns to the line"), COL.amber];
  const halo = { paintOrder: "stroke" as const, stroke: "#101418", strokeWidth: 3 };

  return (
    <g>
      <defs>
        <clipPath id="l1Map">
          <rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" />
        </clipPath>
      </defs>
      {/* The line runs far past the frame: only the frame takes the click. */}
      <g {...loopBoxHit(hit.onPick)}>
        <rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" fill="#141b22" />
      </g>
      <g clipPath="url(#l1Map)" pointerEvents="none" opacity={real ? 1 : 0.6}>
        {real ? <path d={trailPath(buf, s, k)} fill="none" stroke={COL.cyan} strokeWidth="1.6" opacity="0.55" strokeLinejoin="round" /> : null}
        {n.radius != null && wp ? (
          <circle cx={wp.x} cy={wp.y} r={n.radius * k} fill="none" stroke={xOn ? COL.amber : COL.ink} strokeWidth={xOn ? 2.8 : 2} opacity="0.85" />
        ) : (
          <line x1={foot.x - far.x} y1={foot.y - far.y} x2={foot.x + far.x} y2={foot.y + far.y} stroke={xOn ? COL.amber : COL.ink} strokeWidth={xOn ? 2.8 : 2} opacity="0.85" />
        )}
        {n.phase === "line" && off * k > 5 ? (
          <line x1={CX} y1={CY} x2={foot.x} y2={foot.y} stroke={xOn ? COL.amber : COL.dim} strokeWidth={xOn ? 2.4 : 1.3} strokeDasharray="3 3" />
        ) : null}
        {wp ? <polygon points={`${wp.x},${wp.y - 6} ${wp.x + 6},${wp.y} ${wp.x},${wp.y + 6} ${wp.x - 6},${wp.y}`} fill={COL.bg} stroke={COL.ink} strokeWidth="1.6" /> : null}
        {!circle ? (
          <g>
            <circle cx={CX} cy={CY} r={n.l1m * k} fill="none" stroke={COL.amber} strokeWidth={l1On ? 2 : 1.2} strokeDasharray="5 5" opacity={l1On ? 0.95 : 0.5} />
            <line x1={CX} y1={CY} x2={p1.x} y2={p1.y} stroke={COL.amber} strokeWidth={l1On ? 3 : 2} />
            <circle cx={p1.x} cy={p1.y} r="5.5" fill={COL.amber} stroke={COL.bg} strokeWidth="1.4" />
            <text x={name.x} y={name.y + 4} textAnchor="middle" fill={COL.amber} fontSize="13" fontWeight="700" {...halo}>
              L1
            </text>
          </g>
        ) : null}
        <line x1={nose.x} y1={nose.y} x2={tip.x} y2={tip.y} stroke={COL.cyan} strokeWidth={vOn ? 3 : 2} strokeLinecap="round" markerEnd="url(#l1ArrC)" />
        {!circle && Math.abs(n.nu) > 7 ? (
          <g>
            <path
              d={`M ${arcA.x.toFixed(1)} ${arcA.y.toFixed(1)} A ${nuR} ${nuR} 0 ${Math.abs(n.nu) > 180 ? 1 : 0} ${n.nu > 0 ? 1 : 0} ${arcB.x.toFixed(1)} ${arcB.y.toFixed(1)}`}
              fill="none"
              stroke={nuOn ? COL.amber : COL.ink}
              strokeWidth={nuOn ? 3 : 1.8}
            />
            <text x={nuMid.x} y={nuMid.y + 4} textAnchor="middle" fill={nuOn ? COL.amber : COL.ink} fontSize="12" fontWeight="700" {...halo}>
              Nu
            </text>
          </g>
        ) : null}
        <g transform={`translate(${CX} ${CY}) rotate(${yaw}) scale(0.82)`} color={COL.amber}>
          <TopPlane />
        </g>
      </g>
      <text x={MAP.x + 10} y={MAP.y + 18} fill={tint} fontSize="12" fontWeight="700" pointerEvents="none" {...halo}>
        {says}
      </text>
      <g transform={`translate(${MAP.x + MAP.w - 16} ${MAP.y + 16})`} pointerEvents="none">
        <polygon points="0,-9 4,2 0,-1 -4,2" fill={COL.dim} />
        <text y="13" textAnchor="middle" fill={COL.dim} fontSize="9">
          {t("N")}
        </text>
      </g>
      <rect x={MAP.x} y={MAP.y} width={MAP.w} height={MAP.h} rx="6" fill="none" pointerEvents="none" stroke={hit.picked ? COL.amber : COL.line} strokeWidth={hit.picked ? 1.8 : 1.1} />
    </g>
  );
}

function TopPlane() {
  return (
    <g fill="#1a1e24" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
      <polygon points="0,-26 -4,-13 4,-13" />
      <rect x="-3.4" y="-13" width="6.8" height="38" rx="2" />
      <polygon points="-38,-1 0,-10 38,-1 0,5" />
      <polygon points="-12,17 0,14 12,17 0,23" />
    </g>
  );
}
