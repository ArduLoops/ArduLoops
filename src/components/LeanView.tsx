import "./LeanView.css";
import { NODES, type NodeDef } from "../cascade";
import { useT } from "../i18n/i18n";
import { accelOfLean, boostOf } from "../lib/controlMath";
import type { Axis } from "../mav/axis";
import type { Sample } from "../mav/types";
import { usePicked } from "../mav/view";
import { GainRow } from "./GainRow";
import { ModelTag } from "./ModelTag";
import { PaneHead } from "./Studio";

const RAD = Math.PI / 180;

/** Target lean on this axis, or the tilt of the thrust from both targets. */
function leanOf(s: Sample, axis: Axis): number | null {
  const r = s.tar;
  const p = s.pitch_tar;
  if (axis === "pitch") return p ?? null;
  if (axis === "roll") return r ?? null;
  if (r == null || p == null) return null;
  return Math.acos(Math.cos(r * RAD) * Math.cos(p * RAD)) / RAD;
}

function fmt(v: number | null | undefined, d: number): string {
  return v == null || !Number.isFinite(v) ? "—" : v.toFixed(d);
}

/** The frame, its thrust and the two parts of the thrust at the live lean. */
function Tilt({ axis }: { axis: Axis }) {
  const t = useT();
  const deg = usePicked((s) => {
    const v = leanOf(s, axis);
    return v == null ? null : Math.round(v * 2) / 2;
  });
  const th = Math.max(-60, Math.min(60, deg ?? 0)) * RAD;
  const cx = 150;
  const cy = 118;
  const len = 78;
  const tx = cx + len * Math.sin(th);
  const ty = cy - len * Math.cos(th);
  const arm = 46;
  const ax = arm * Math.cos(th);
  const ay = arm * Math.sin(th);
  return (
    <svg className="lean-svg" viewBox="0 0 300 150" role="img" aria-label={t("Thrust and its two parts")}>
      <defs>
        <marker id="leanArr" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
          <polygon points="0 0, 7 3.5, 0 7" fill="var(--cyan)" />
        </marker>
      </defs>
      <line x1={cx} y1={cy} x2={cx} y2={ty} className="lean-up" />
      <line x1={cx} y1={ty} x2={tx} y2={ty} className="lean-side" />
      <line x1={cx} y1={cy} x2={tx} y2={ty} className="lean-thrust" markerEnd="url(#leanArr)" />
      <line x1={cx - ax} y1={cy - ay} x2={cx + ax} y2={cy + ay} className="lean-body" />
      <circle cx={cx - ax} cy={cy - ay} r="5" className="lean-motor" />
      <circle cx={cx + ax} cy={cy + ay} r="5" className="lean-motor" />
      <text x={tx + (th >= 0 ? 6 : -6)} y={ty - 4} textAnchor={th >= 0 ? "start" : "end"} className="lean-t">
        T
      </text>
      <text x={cx - 6} y={(cy + ty) / 2} textAnchor="end" className="lean-t up">
        T·cos θ = m·g
      </text>
      {Math.abs(th) > 4 * RAD ? (
        <text x={(cx + tx) / 2} y={ty - 6} textAnchor="middle" className="lean-t side">
          T·sin θ = m·a
        </text>
      ) : null}
      <text x={8} y={142} className="lean-t">
        θ {deg == null ? "—" : `${fmt(deg, 1)}°`}
      </text>
    </svg>
  );
}

function LiveB({ read }: { read: (s: Sample) => string }) {
  return <b>{usePicked(read)}</b>;
}

/**
 * The lean block of the copter map. Not a regulator: NE acceleration becomes a lean by θ = atan(a / g), and the
 * throttle is divided by cos θ so the vertical part of the thrust still holds the weight (angle boost).
 */
export function LeanView({ axis, compact }: { axis: Axis; compact?: boolean }) {
  const t = useT();
  const node = NODES.find((n) => n.id === "lean") as NodeDef;
  const hover = usePicked((s) => s.params?.MOT_THST_HOVER ?? null);
  const boostOn = usePicked((s) => (s.params?.ATC_ANGLE_BOOST ?? 1) >= 0.5);
  const maxLevel = hover != null && hover > 0 && hover < 1 ? Math.acos(hover) / RAD : null;
  return (
    <div className={compact ? "lean compact" : "lean"}>
      <PaneHead>
        <b>{t(node.title)}</b>
        <ModelTag kind={node.model} />
      </PaneHead>
      <p className="lean-lead">{t("Thrust only pushes along the frame. To speed up sideways the copter tilts, and adds throttle so it does not sink.")}</p>
      <div className="lean-board">
        <Tilt axis={axis} />
      </div>
      <div className="loop-form lean-form">
        <div className="frow">
          <span>θ</span>
          <code>atan(a / g)</code>
          <LiveB
            read={(s) => {
              const v = leanOf(s, axis);
              return v == null ? "—" : t("a {a} m/s² → {th}°", { a: fmt(accelOfLean(Math.abs(v)), 1), th: fmt(Math.abs(v), 1) });
            }}
          />
        </div>
        <div className="frow">
          <span>{t("boost")}</span>
          <code>{t("throttle / cos θ")}</code>
          {boostOn ? (
            <LiveB
              read={(s) => {
                const v = leanOf(s, "yaw");
                return v == null ? "—" : t("× {k} throttle", { k: fmt(boostOf(v), 2) });
              }}
            />
          ) : (
            <b className="off">{t("off · ATC_ANGLE_BOOST = 0")}</b>
          )}
        </div>
        <div className="frow">
          <span>{t("ceiling")}</span>
          <code>cos θ = hover</code>
          <b>{maxLevel == null ? "—" : t("up to {deg}° (hover {h})", { h: fmt(hover, 2), deg: Math.round(maxLevel) })}</b>
        </div>
      </div>
      {!compact ? (
        <>
          <p className="lean-note">{t("No gain here: this is Newton's second law. Thrust/weight 2:1 holds height up to 60°; ATC_ANGLE_MAX only caps the lean.")}</p>
          <div className="loop-xgain">
            {node.gains.map((g) => (
              <GainRow key={g.key} gain={g} node={node} axis={axis} />
            ))}
          </div>
        </>
      ) : null}
    </div>
  );
}
