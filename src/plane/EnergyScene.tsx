import { useEffect, useRef, useState } from "react";
import { loopBoxHit } from "../components/LoopPids";
import { useT } from "../i18n/i18n";
import type { Sample } from "../mav/types";
import { useVehicle, useViewSample, viewBuffer } from "../mav/view";

const G = 9.80665;
const COL = { cyan: "#4fc3f7", amber: "#ffb74d", dim: "#8b98a8", line: "#3a4652", ok: "#81c784", bg: "#0c0e11" };

/** Layout in the scheme's own units. The sky and the stack share one vertical scale, so the plane flies at the top of the height part. */
const SKY = { x: 16, y: 8, w: 212, h: 216 };
const BAR = { x: 240, w: 36 };
const GROUND = 206;
const TOP = 20;
const PX = 88;
/** Tops of the scale, m of energy height. */
const SCALES = [40, 60, 90, 130, 190, 280, 400, 600, 900, 1300, 1900, 2800, 4000, 6000, 9000];
const TREND_S = 2;

const num = (v: number | null | undefined): number | null => (v == null || !Number.isFinite(v) ? null : v);

/** Speed as metres of height: V² / 2g. */
export function speedHeight(v: number | null | undefined): number | null {
  const n = num(v);
  return n == null ? null : (n * n) / (2 * G);
}

type Trend = "up" | "down" | "toSpeed" | "toHeight" | "hold";

/** What the energy did over the last seconds, from height and airspeed alone. */
export function energyTrend(buf: Sample[], now: Sample): Trend | null {
  const h1 = num(now.alt);
  const k1 = speedHeight(now.aspd);
  if (h1 == null || k1 == null || h1 < 2 || k1 < 1) return null;
  let old: Sample | null = null;
  for (let i = buf.length - 1; i >= 0; i--) {
    if (now.t - buf[i].t >= TREND_S) {
      old = buf[i];
      break;
    }
  }
  const h0 = num(old?.alt);
  const k0 = speedHeight(old?.aspd);
  if (!old || h0 == null || k0 == null) return null;
  const dt = now.t - old.t;
  if (dt > TREND_S * 2) return null;
  const dh = (h1 - h0) / dt;
  const dk = (k1 - k0) / dt;
  const sum = dh + dk;
  // One part feeds the other when they move apart and the sum moves less than either.
  if (dh * dk < 0 && Math.min(Math.abs(dh), Math.abs(dk)) > 0.5 && Math.abs(sum) < Math.min(Math.abs(dh), Math.abs(dk))) {
    return dh < 0 ? "toSpeed" : "toHeight";
  }
  if (sum > 0.7) return "up";
  if (sum < -0.7) return "down";
  return "hold";
}

/** The smallest scale that holds the value; it steps back only when the stack gets short, so it does not flicker. */
export function useScale(total: number): number {
  const [top, setTop] = useState(() => SCALES.find((s) => s >= total * 1.08) ?? SCALES[SCALES.length - 1]);
  const next = total > top * 0.96 || total < top * 0.6 ? (SCALES.find((s) => s >= total * 1.08) ?? SCALES[SCALES.length - 1]) : top;
  useEffect(() => {
    if (next !== top) setTop(next);
  }, [next, top]);
  return next;
}

type Hit = { picked: boolean; onPick: () => void };

/**
 * The plane at its height and the energy it holds, live. Height plus V² / 2g is the total that throttle holds;
 * the border between the two parts is what pitch moves.
 */
export function EnergyScene({
  spe,
  ske,
  hOn,
  vOn,
  addOn,
  wOn,
  toThrottle,
  toPitch,
}: {
  spe: Hit;
  ske: Hit;
  hOn: boolean;
  vOn: boolean;
  addOn: boolean;
  wOn: boolean;
  /** Where the total goes: the left edge of the TIME_CONST chip. */
  toThrottle: { x: number; y: number };
  /** Where the split goes: the left edge of the W chip. */
  toPitch: { x: number; y: number };
}) {
  const t = useT();
  const s = useViewSample();
  const vehicle = useVehicle();
  const alt = num(s.alt);
  const v = num(s.aspd);
  const h = Math.max(0, alt ?? 0);
  const k = speedHeight(v) ?? 0;
  const top = useScale(h + k);
  const y = (m: number) => GROUND - (m / top) * (GROUND - TOP);
  const yH = y(h);
  const yE = y(h + k);
  const target = num(s.alt_tar);
  const yT = target != null && target > 0 && target <= top ? y(target) : null;
  const pitch = Math.max(-45, Math.min(45, num(s.pitch) ?? 0));
  const thr = Math.max(0, Math.min(100, num(s.thr_out) ?? 0));
  const planeY = Math.min(GROUND - 9, yH);
  const arrow = v == null ? 0 : Math.min(56, v * 1.7);
  const trend = energyTrend(viewBuffer(vehicle), s);
  const says: Record<Trend, [string, string]> = {
    up: [t("Total energy grows"), COL.ok],
    down: [t("Total energy falls"), COL.ok],
    toSpeed: [t("Height → speed"), COL.cyan],
    toHeight: [t("Speed → height"), COL.amber],
    hold: [t("Total energy holds"), COL.ok],
  };

  // The ground runs by at the airspeed.
  const run = useRef({ t: s.t, d: 0 });
  const dt = s.t - run.current.t;
  if (dt !== 0) run.current = { t: s.t, d: dt > 0 && dt < 1 ? (run.current.d + dt * (v ?? 0) * 3) % 48 : run.current.d };
  const drift = run.current.d;

  const thin = yH - yE < 26;
  const yV = thin ? yE - 5 : (yE + yH) / 2 + 4;
  const yHt = Math.min(GROUND - 4, Math.max(yH + 16, (yH + GROUND) / 2 + 4));
  const right = BAR.x + BAR.w;
  const halo = { paintOrder: "stroke" as const, stroke: "#101418", strokeWidth: 3 };

  return (
    <g>
      <defs>
        <clipPath id="tecsSky">
          <rect x={SKY.x} y={SKY.y} width={SKY.w} height={SKY.h} rx="6" />
        </clipPath>
        <linearGradient id="tecsSkyFill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#17324a" />
          <stop offset="1" stopColor="#1a2530" />
        </linearGradient>
      </defs>
      <g {...loopBoxHit(spe.onPick)}>
        <rect x={SKY.x} y={SKY.y} width={SKY.w} height={SKY.h} rx="6" fill="url(#tecsSkyFill)" />
        <g clipPath="url(#tecsSky)">
          <line x1={SKY.x} y1={GROUND} x2={SKY.x + SKY.w} y2={GROUND} stroke={COL.dim} strokeWidth="1.2" />
          {yT != null ? (
            <g>
              <line x1={SKY.x} y1={yT} x2={SKY.x + SKY.w} y2={yT} stroke={COL.dim} strokeWidth="1.1" strokeDasharray="4 4" />
              <text x={SKY.x + SKY.w - 5} y={yT - 4} textAnchor="end" fill={COL.dim} fontSize="9">
                {t("altitude target")}
              </text>
            </g>
          ) : null}
          {alt != null ? (
            <line x1={PX} y1={planeY + 8} x2={PX} y2={GROUND} stroke={COL.amber} strokeWidth={hOn ? 2 : 1.3} strokeDasharray="3 3" />
          ) : null}
          <g transform={`translate(${PX} ${planeY}) rotate(${-pitch})`} color={COL.amber}>
            {arrow > 4 ? (
              <line x1={44} y1={0} x2={44 + arrow} y2={0} stroke={COL.cyan} strokeWidth={vOn ? 2.8 : 2} markerEnd="url(#tecsArrC)" />
            ) : null}
            <g transform="scale(0.86)">
              <TecsPlane />
            </g>
          </g>
        </g>
        <text x={SKY.x + 8} y={SKY.y + 15} fill={trend ? says[trend][1] : COL.dim} fontSize="11" fontWeight="700" {...halo}>
          {trend ? says[trend][0] : ""}
        </text>
        <rect x={SKY.x} y={SKY.y} width={SKY.w} height={SKY.h} rx="6" fill="none" stroke={hOn ? COL.amber : COL.line} strokeWidth={hOn ? 1.8 : 1.1} />
      </g>

      <path d={`M ${right + 4} ${yE} H 322 V ${toThrottle.y} H ${toThrottle.x}`} fill="none" stroke={addOn ? COL.ok : COL.line} strokeWidth="1.4" />
      <path d={`M ${right} ${yH} H 336 V ${toPitch.y} H ${toPitch.x}`} fill="none" stroke={wOn ? COL.amber : COL.line} strokeWidth="1.4" />

      <g {...loopBoxHit(spe.onPick)}>
        <rect x={BAR.x} y={TOP - 8} width={BAR.w} height={GROUND - TOP + 8} rx="3" fill={COL.bg} stroke={COL.line} strokeWidth="1" />
        <rect x={BAR.x + 1} y={yH} width={BAR.w - 2} height={Math.max(0, GROUND - yH)} fill={COL.amber} opacity={hOn ? 1 : 0.8} />
        <text x={right + 5} y={yHt} fill={COL.amber} fontSize="12" fontWeight="700" {...halo}>
          {alt == null ? "—" : alt.toFixed(0)} {t("m")}
        </text>
      </g>
      <g {...loopBoxHit(ske.onPick)}>
        <rect x={BAR.x + 1} y={yE} width={BAR.w - 2} height={Math.max(0, yH - yE - 1)} fill={COL.cyan} opacity={vOn ? 1 : 0.85} />
        <text x={right + 5} y={yV} fill={COL.cyan} fontSize="12" fontWeight="700" {...halo}>
          {v == null ? "—" : v.toFixed(0)} {t("m/s")}
        </text>
      </g>
      {v != null ? <line x1={BAR.x - 4} y1={yE} x2={right + 4} y2={yE} stroke={COL.ok} strokeWidth={addOn ? 3.4 : 2.4} strokeLinecap="round" /> : null}
      <text x={BAR.x + BAR.w / 2} y={GROUND + 14} textAnchor="middle" fill={addOn ? COL.ok : COL.dim} fontSize="10" fontWeight="700">
        SPE+SKE
      </text>

      <g pointerEvents="none" clipPath="url(#tecsSky)">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <line
            key={i}
            x1={SKY.x + i * 48 - drift}
            x2={SKY.x + i * 48 - drift + 20}
            y1={GROUND + 9}
            y2={GROUND + 9}
            stroke={COL.line}
            strokeWidth="2.4"
            strokeLinecap="round"
          />
        ))}
      </g>
      <g pointerEvents="none">
        <rect x={SKY.x + 8} y={SKY.y + 24} width={60} height={5} rx="2.5" fill="#e8eef4" opacity="0.15" />
        <rect x={SKY.x + 8} y={SKY.y + 24} width={thr * 0.6} height={5} rx="2.5" fill={COL.ok} />
        <text x={SKY.x + 73} y={SKY.y + 30} fill={COL.dim} fontSize="9">
          {t("throttle")}
        </text>
      </g>
    </g>
  );
}

function TecsPlane() {
  return (
    <g fill="#1a1e24" stroke="currentColor" strokeWidth="1.55" strokeLinejoin="round">
      <polygon points="-40,4 -34,-18 -24,4" />
      <polygon points="-42,-5.5 28,-5.5 50,0 28,5.5 -42,5.5" />
      <polygon points="-12,5.5 28,5.5 18,16 -10,16" />
    </g>
  );
}
