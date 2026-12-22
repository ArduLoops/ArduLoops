import "./SqrtCurve.css";
import { useT } from "../i18n/i18n";
import { angleSqrtLimits, sqrtController, sqrtLinearEnd } from "../lib/controlMath";

export { angleSqrtLimits };
import { axisTar, axisView, type Axis } from "../mav/axis";
import { usePicked } from "../mav/view";
import { LoopFrame, PID_COL, loopBoxHit } from "./LoopPids";

const W = 300;
const H = 118;
const PAD = { l: 48, r: 10, t: 8, b: 22 };

/** Error range drawn: four times the linear zone, within 60–180°. */
function errRange(lin: number | null): number {
  return Math.max(60, Math.min(180, lin ? lin * 4 : 90));
}

function liveErr(axis: Axis) {
  return (s: Parameters<typeof axisView>[0]) => {
    const v = axisView(s, axis);
    const e = axisTar(v) - v.ang;
    return Number.isFinite(e) ? Math.round(e * 1000) / 1000 : null;
  };
}

function SqrtLive({ axis, p, a, x, y, max, vx, vy }: { axis: Axis; p: number; a: number; x: (e: number) => number; y: (r: number) => number; max: number; vx: number; vy: number }) {
  const err = usePicked(liveErr(axis));
  if (err == null) return null;
  const e = Math.min(Math.abs(err), max);
  const r = sqrtController(err, p, a);
  return (
    <>
      <circle cx={x(e)} cy={y(sqrtController(e, p, a))} r="3.5" fill={PID_COL.amber} stroke={PID_COL.struct} strokeWidth="1" />
      <text x={vx} y={vy} textAnchor="end" fill={PID_COL.pid} fontSize="11" fontWeight="650">
        {`${r.toFixed(Math.abs(r) < 10 ? 2 : 1)} °/s`}
      </text>
    </>
  );
}

/**
 * The angle loop's P block on the loop scheme: the firmware runs sqrt_controller, not plain P. Dashed line is P · e,
 * the solid curve is what is sent; the dot is the live error.
 */
export function SqrtPBlock({
  axis,
  params,
  x,
  y,
  w,
  h,
  picked,
  onPick,
}: {
  axis: Axis;
  params: Record<string, number>;
  x: number;
  y: number;
  w: number;
  h: number;
  picked?: boolean;
  onPick?: () => void;
}) {
  const { p, a } = angleSqrtLimits(params, axis);
  const on = p != null && p > 0;
  const lin = on ? sqrtLinearEnd(p, a) : null;
  const max = errRange(lin);
  const px = { l: x + 10, r: x + w - 10, t: y + 22, b: y + h - 8 };
  const rMax = on ? p * max : 1;
  const sx = (e: number) => px.l + (e / max) * (px.r - px.l);
  const sy = (r: number) => px.b - (Math.min(r, rMax) / rMax) * (px.b - px.t);
  const pts = (f: (e: number) => number) =>
    Array.from({ length: 41 }, (_, i) => (max * i) / 40)
      .map((e, i) => `${i ? "L" : "M"} ${sx(e).toFixed(1)} ${sy(f(e)).toFixed(1)}`)
      .join(" ");
  return (
    <g {...loopBoxHit(onPick)}>
      <LoopFrame x={x} y={y} w={w} h={h} color={PID_COL.pid} mark="tune" picked={picked} />
      <text x={x + 10} y={y + 14} fill={PID_COL.pid} fontSize="11" fontWeight="700">
        {a > 0 ? "P → √" : "P"}
      </text>
      <line x1={px.l} y1={px.b} x2={px.r} y2={px.b} stroke={PID_COL.line} />
      <line x1={px.l} y1={px.t} x2={px.l} y2={px.b} stroke={PID_COL.line} />
      {on ? (
        <>
          {a > 0 ? <path d={pts((e) => p * e)} fill="none" stroke={PID_COL.gray} strokeWidth="1.2" strokeDasharray="3 3" /> : null}
          <path d={pts((e) => sqrtController(e, p, a))} fill="none" stroke={PID_COL.pid} strokeWidth="1.8" />
          {lin != null && lin < max ? (
            <>
              <line x1={sx(lin)} y1={px.t} x2={sx(lin)} y2={px.b} stroke={PID_COL.line} strokeDasharray="2 3" />
              <text x={sx(lin) + 3} y={px.b - 3} fill={PID_COL.dim} fontSize="9">
                {`${Math.round(lin)}°`}
              </text>
            </>
          ) : null}
          <SqrtLive axis={axis} p={p} a={a} x={sx} y={sy} max={max} vx={x + w - 8} vy={y + 14} />
        </>
      ) : null}
    </g>
  );
}

function LivePoint({ axis, x, y, max }: { axis: Axis; x: (e: number) => number; y: (r: number) => number; max: number }) {
  const err = usePicked((s) => {
    const v = axisView(s, axis);
    const e = axisTar(v) - v.ang;
    return Number.isFinite(e) ? Math.round(Math.abs(e) * 10) / 10 : null;
  });
  if (err == null) return null;
  const e = Math.min(err, max);
  return <circle cx={x(e)} cy={y(e)} r="4" className="sq-pt" />;
}

/**
 * Desired rate against angle error on the angle loop: straight P near the target, then the speed from which the
 * copter can still stop (√(2·a·e)). The dot is the live error.
 */
export function SqrtCurve({ axis, params }: { axis: Axis; params: Record<string, number> }) {
  const t = useT();
  const { p, a, axisKey } = angleSqrtLimits(params, axis);
  if (p == null || !(p > 0)) return null;
  const lin = sqrtLinearEnd(p, a);
  const max = errRange(lin);
  const rMax = p * max;
  const sx = (e: number) => PAD.l + (e / max) * (W - PAD.l - PAD.r);
  const sy = (r: number) => H - PAD.b - (Math.min(r, rMax) / rMax) * (H - PAD.t - PAD.b);
  const pts = (f: (e: number) => number) =>
    Array.from({ length: 61 }, (_, i) => (max * i) / 60)
      .map((e, i) => `${i ? "L" : "M"} ${sx(e).toFixed(1)} ${sy(f(e)).toFixed(1)}`)
      .join(" ");
  const ySqrt = (e: number) => sqrtController(e, p, a);
  return (
    <div className="sq">
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t("Desired rate against angle error")}>
        <line x1={PAD.l} y1={H - PAD.b} x2={W - PAD.r} y2={H - PAD.b} className="sq-axis" />
        <line x1={PAD.l} y1={PAD.t} x2={PAD.l} y2={H - PAD.b} className="sq-axis" />
        <path d={pts((e) => p * e)} className="sq-p" />
        <path d={pts(ySqrt)} className="sq-curve" />
        {lin != null && lin < max ? (
          <>
            <line x1={sx(lin)} y1={PAD.t} x2={sx(lin)} y2={H - PAD.b} className="sq-lin" />
            <text x={sx(lin) + 3} y={PAD.t + 9} className="sq-tx">
              {t("{e}°: P ends", { e: Math.round(lin) })}
            </text>
          </>
        ) : null}
        <text x={W - PAD.r} y={H - 6} textAnchor="end" className="sq-tx">
          {t("angle error, °")}
        </text>
        <text x={PAD.l - 4} y={PAD.t + 8} textAnchor="end" className="sq-tx">
          {t("{v} °/s", { v: Math.round(rMax) })}
        </text>
        <text x={PAD.l - 4} y={H - PAD.b} textAnchor="end" className="sq-tx">
          0
        </text>
        <LivePoint axis={axis} x={sx} y={(e) => sy(ySqrt(e))} max={max} />
      </svg>
      <div className="sq-key">
        <span className="k-p">{t("P alone: P · e")}</span>
        <span className="k-c">{a > 0 ? t("firmware: √(2·a·e) far from the target") : t("ATC_ACC_*_MAX = 0: P alone")}</span>
        <span className="k-n">{a > 0 ? `a = ATC_ACC_${axisKey === "YAW" ? "Y" : axisKey === "PIT" ? "P" : "R"}_MAX / 2 = ${Math.round(a)} °/s²` : null}</span>
      </div>
    </div>
  );
}
