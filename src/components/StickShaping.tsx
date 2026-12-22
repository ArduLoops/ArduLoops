import "./StickShaping.css";
import { useMemo } from "react";
import { NODES, type NodeDef } from "../cascade";
import { useT } from "../i18n/i18n";
import { stickStep } from "../lib/controlMath";
import { axisTar, axisView, type Axis } from "../mav/axis";
import { usePicked } from "../mav/view";
import { GainRow } from "./GainRow";
import { ModelTag } from "./ModelTag";
import { PaneHead } from "./Studio";

const W = 300;
const H = 120;
const PAD = { l: 30, r: 10, t: 10, b: 22 };

const EMPTY: Record<string, number> = {};

function sameParams(a: Record<string, number>, b: Record<string, number>): boolean {
  if (a === b) return true;
  const ak = Object.keys(a);
  if (ak.length !== Object.keys(b).length) return false;
  for (const k of ak) if (a[k] !== b[k]) return false;
  return true;
}

function num(v: number | undefined | null): number | null {
  return v == null || !Number.isFinite(v) ? null : v;
}

/** The roll or pitch limits the shaper reads, with the older cdeg names as a fallback. */
function shapeLimits(params: Record<string, number>, axis: Axis) {
  const k = axis === "pitch" ? "P" : "R";
  const acc = num(params[`ATC_ACC_${k}_MAX`]) ?? (num(params[`ATC_ACCEL_${k}_MAX`]) != null ? params[`ATC_ACCEL_${k}_MAX`] / 100 : null);
  const tc = num(params.ATC_INPUT_TC);
  const rate = num(params[`ATC_RATE_${k}_MAX`]) ?? 0;
  const full = num(params.ATC_ANGLE_MAX) ?? (num(params.ANGLE_MAX) != null ? params.ANGLE_MAX / 100 : 30);
  return { acc, tc, rate, full };
}

/** What the roll / pitch stick asks for in a copter mode (ArduCopter/mode_*.cpp). */
type StickKind = "angle" | "accel" | "rate" | "nav";
const ACCEL_MODES = new Set(["LOITER", "ZIGZAG"]);
const RATE_MODES = new Set(["ACRO", "SPORT"]);
const NAV_MODES = new Set(["AUTO", "GUIDED", "GUIDED_NOGPS", "RTL", "SMART_RTL", "AUTO_RTL", "LAND", "CIRCLE", "BRAKE", "FOLLOW", "THROW", "AVOID_ADSB"]);

function stickKind(mode: string | null | undefined): StickKind {
  const m = (mode ?? "").toUpperCase();
  if (ACCEL_MODES.has(m)) return "accel";
  if (RATE_MODES.has(m)) return "rate";
  if (NAV_MODES.has(m)) return "nav";
  return "angle";
}

function LiveStick({ axis, kind }: { axis: Axis; kind: StickKind }) {
  const t = useT();
  const text = usePicked((s) => {
    const v = axisView(s, axis);
    return kind === "angle"
      ? t("stick {c}° → target {r}°", { c: v.cmd.toFixed(1), r: axisTar(v).toFixed(1) })
      : t("target {r}°", { r: axisTar(v).toFixed(1) });
  });
  return <b className="ss-live">{text}</b>;
}

/**
 * The pilot block of the copter map: a full stick step and the angle target the firmware actually hands the
 * attitude loop. The curve is AC_AttitudeControl's command model run with the live TC, ACC and Rmax.
 */
export function StickShaping({ axis, compact }: { axis: Axis; compact?: boolean }) {
  const t = useT();
  const node = NODES.find((n) => n.id === "pilot") as NodeDef;
  const params = usePicked((s) => s.params ?? EMPTY, sameParams);
  const mode = usePicked((s) => (s.ok ? s.mode : null));
  const kind = stickKind(mode);
  const lead =
    kind === "accel"
      ? t("In {mode} the stick asks for acceleration (LOIT_ACC_MAX). Navigation turns it into a lean; TC smooths that lean.", { mode: mode ?? "" })
      : kind === "nav"
        ? t("In {mode} the stick does not steer roll and pitch. Navigation sets the lean; TC smooths it.", { mode: mode ?? "" })
        : kind === "rate"
          ? t("In {mode} the stick sets a rotation rate, not an angle. The curve is for the angle modes.", { mode: mode ?? "" })
          : t("The stick jumps. The target follows a curve the copter can fly: rate, acceleration and jerk are limited.");
  const lim = shapeLimits(params, axis);
  const span = Math.max(0.6, Math.min(3, 5 * (lim.tc ?? 0.15)));
  const shape = useMemo(
    () => (lim.acc == null || lim.tc == null ? null : stickStep(lim.full, lim.tc, lim.acc, lim.rate, span)),
    [lim.acc, lim.tc, lim.rate, lim.full, span],
  );
  const sx = (s: number) => PAD.l + (s / span) * (W - PAD.l - PAD.r);
  const sy = (a: number) => H - PAD.b - (a / (lim.full * 1.1)) * (H - PAD.t - PAD.b);
  const path = shape ? shape.t.map((s, i) => `${i ? "L" : "M"} ${sx(s).toFixed(1)} ${sy(shape.angle[i]).toFixed(1)}`).join(" ") : "";
  const knobs = node.gains.filter((g) => ["ATC_INPUT_TC", "ATC_ACC_R_MAX", "ATC_RATE_R_MAX"].includes(g.key));
  return (
    <div className={compact ? "ss compact" : "ss"}>
      <PaneHead>
        <b>{t(node.title)}</b>
        <ModelTag kind={node.model} />
      </PaneHead>
      <p className={kind === "angle" ? "ss-lead" : "ss-lead mode"}>{lead}</p>
      <div className="ss-board">
        {shape ? (
          <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t("Stick step and shaped target")}>
            <line x1={PAD.l} y1={H - PAD.b} x2={W - PAD.r} y2={H - PAD.b} className="ss-axis" />
            <line x1={PAD.l} y1={PAD.t} x2={PAD.l} y2={H - PAD.b} className="ss-axis" />
            <path d={`M ${sx(0)} ${sy(0)} L ${sx(0)} ${sy(lim.full)} L ${sx(span)} ${sy(lim.full)}`} className="ss-step" />
            <path d={path} className="ss-curve" />
            {shape.settle != null ? (
              <>
                <line x1={sx(shape.settle)} y1={sy(lim.full * 0.9)} x2={sx(shape.settle)} y2={H - PAD.b} className="ss-mark" />
                <text x={sx(shape.settle) + 4} y={H - PAD.b - 4} className="ss-tx">
                  {t("90% in {s} s", { s: shape.settle.toFixed(2) })}
                </text>
              </>
            ) : null}
            <text x={PAD.l - 4} y={sy(lim.full) + 3} textAnchor="end" className="ss-tx">
              {Math.round(lim.full)}°
            </text>
            <text x={W - PAD.r} y={H - 6} textAnchor="end" className="ss-tx">
              {t("{s} s", { s: span.toFixed(1) })}
            </text>
          </svg>
        ) : (
          <p className="ss-wait">{t("Waiting for ATC_INPUT_TC and ATC_ACC_*_MAX.")}</p>
        )}
      </div>
      <div className="ss-keyrow">
        <span className="k-step">{kind === "angle" ? t("stick: full step") : t("lean from navigation: step")}</span>
        <span className="k-curve">{t("target the angle loop gets")}</span>
        <LiveStick axis={axis} kind={kind} />
      </div>
      {!compact ? (
        <>
          <p className="ss-note">{t("Larger TC: softer. ACC and Rmax are the ceilings; they set feel, not stability.")}</p>
          <div className="loop-xgain">
            {knobs.map((g) => (
              <GainRow key={g.key} gain={g} node={node} axis={axis} />
            ))}
          </div>
        </>
      ) : null}
    </div>
  );
}
