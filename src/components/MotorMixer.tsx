import "./MotorMixer.css";
import { useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import type { Axis } from "../mav/axis";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { frameFromParams } from "../lib/motorFrames";
import { MIX_AXES, actuatorOf, fitMix, mixFactors, motorPwm, thrustModel, thrustOf, type MixAxis, type MixFactor, type MixFit } from "../lib/motorMixer";
import { MotorDiagram, motorLevels } from "./MotorDiagram";
import { useLiveOutputs } from "./OutputSetup";
import { PaneHead } from "./Studio";

const AXIS_LABEL: Record<MixAxis, string> = { thr: "Throttle", roll: "Roll", pitch: "Pitch", yaw: "Yaw" };
const AXIS_OF: Record<Axis, MixAxis> = { roll: "roll", pitch: "pitch", yaw: "yaw", d: "thr" };

function pct(v: number): string {
  return `${Math.round(v * 100)}%`;
}

function signed(v: number, digits = 2): string {
  const s = v.toFixed(digits);
  return v > 0 ? `+${s}` : s;
}

/** One mixer input: throttle 0…1 from the left, roll / pitch / yaw ±1 from the middle. */
function InputBar({ axis, value, on }: { axis: MixAxis; value: number | null; on: boolean }) {
  const t = useT();
  const bipolar = axis !== "thr";
  const v = value ?? 0;
  const span = bipolar ? Math.max(-1, Math.min(1, v)) : Math.max(0, Math.min(1, v));
  const left = bipolar ? (span < 0 ? 50 + span * 50 : 50) : 0;
  const width = bipolar ? Math.abs(span) * 50 : span * 100;
  return (
    <div className={`mm-in mm-${axis}${on ? " on" : ""}`}>
      <span className="mm-in-name">{t(AXIS_LABEL[axis])}</span>
      <span className={`mm-track${bipolar ? " bi" : ""}`}>
        {value == null ? null : <i style={{ left: `${left}%`, width: `${width}%` }} />}
      </span>
      <b>{value == null ? "—" : bipolar ? signed(v) : pct(v)}</b>
    </div>
  );
}

/** Where the motor's thrust comes from: throttle, then what roll, pitch and yaw add or take, on 0…1. */
function Build({ f, fit, thrust }: { f: MixFactor; fit: MixFit | null; thrust: number | null }) {
  const parts = fit
    ? (["roll", "pitch", "yaw"] as const).map((a) => ({ a, d: fit[a] * f[a] })).filter((p) => Math.abs(p.d) > 0.002)
    : [];
  const base = fit ? Math.max(0, Math.min(1, fit.thr)) : null;
  let at = base ?? 0;
  return (
    <span className="mm-build">
      {base == null ? null : <i className="mm-base" style={{ width: `${base * 100}%` }} />}
      {parts.map(({ a, d }) => {
        const from = at;
        at += d;
        const lo = Math.max(0, Math.min(1, Math.min(from, at)));
        const hi = Math.max(0, Math.min(1, Math.max(from, at)));
        return <i key={a} className={`mm-part mm-${a}${d < 0 ? " neg" : ""}`} style={{ left: `${lo * 100}%`, width: `${(hi - lo) * 100}%` }} />;
      })}
      {thrust == null ? null : <i className="mm-mark" style={{ left: `${Math.max(0, Math.min(1, thrust)) * 100}%` }} />}
    </span>
  );
}

/**
 * The motor mixer: the frame's factors, what each motor gets, and the throttle, roll, pitch and yaw that the outputs
 * show. Opened from the Motors card of the loop map.
 */
export function MotorMixer({ axis, compact }: { axis: Axis; compact?: boolean }) {
  const t = useT();
  const params = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot).params || {};
  const live = useLiveOutputs();
  const armed = useStorePicked((s) => !!s.armed);
  const frame = frameFromParams(params);
  const head = (
    <PaneHead>
      <b>{t("Motor mixer")}</b>
      {frame ? <span className="mm-frame">{frame.title}</span> : null}
    </PaneHead>
  );
  if (!frame) {
    return (
      <div className={compact ? "mm compact" : "mm"}>
        {head}
        <p className="mm-note">{t("No motor frame to draw: FRAME_CLASS and FRAME_TYPE are not read yet, or this class has no motor matrix.")}</p>
      </div>
    );
  }
  const factors = mixFactors(frame);
  const model = thrustModel(params);
  const pwm = motorPwm(frame, params, live);
  const act: Record<number, number | null> = {};
  const thrust: Record<number, number> = {};
  for (const s of frame.spots) {
    const p = pwm[s.n];
    act[s.n] = p == null ? null : actuatorOf(p, model);
    if (p != null) thrust[s.n] = thrustOf(act[s.n] as number, model);
  }
  const fit = armed && factors ? fitMix(factors, thrust) : null;
  const sel = AXIS_OF[axis];
  const shown = MIX_AXES.filter((a) => a === "thr" || !factors || factors.some((f) => Math.abs(f[a]) > 1e-6));
  const top = (n: number) => act[n] != null && (act[n] as number) >= model.spinMax - 0.005;
  const floor = (n: number) => armed && act[n] != null && (act[n] as number) <= model.spinMin + 0.005;

  return (
    <div className={compact ? "mm compact" : "mm"}>
      {head}
      <p className="mm-lead">
        {t("Each motor gets throttle plus roll, pitch and yaw, each times that motor's factor. The factors come from where the motor sits and which way it spins.")}
      </p>
      <code className="mm-eq">
        {t("motor")}<sub>i</sub> = T + R·K<sub>roll,i</sub> + P·K<sub>pitch,i</sub> + Y·K<sub>yaw,i</sub>
      </code>
      <div className="mm-top">
        <MotorDiagram
          frame={frame}
          size={compact ? 170 : 210}
          marks={Object.fromEntries(frame.spots.filter((s) => top(s.n) || floor(s.n)).map((s) => [s.n, "warn" as const]))}
          arrows
          letters
          levels={motorLevels(frame, params, live)}
          label={(n) => t("Motor {n}", { n })}
          servoLabel={t("Servo")}
        />
        <div className="mm-ins">
          <span className="mm-cap">{t("Mixer input")}</span>
          {shown.map((a) => (
            <InputBar key={a} axis={a} value={fit ? fit[a] : null} on={a === sel} />
          ))}
          <span className="mm-sub">
            {!factors
              ? t("A script sets this frame's mixer, so its factors are not known here.")
              : !armed
                ? t("Disarmed: the outputs sit at minimum and the mixer is not running.")
                : fit
                  ? t("Worked out from the motor outputs (MAVLink does not send the mixer input). Fit error {e}.", { e: pct(fit.residual) })
                  : t("Waiting for motor outputs (SERVO_OUTPUT_RAW).")}
          </span>
        </div>
      </div>

      {factors ? (
        <table className="mm-table">
          <thead>
            <tr>
              <th>{t("Motor")}</th>
              {shown.filter((a) => a !== "thr").map((a) => (
                <th key={a} className={`mm-k mm-${a}${a === sel ? " on" : ""}`}>K {t(AXIS_LABEL[a]).toLowerCase()}</th>
              ))}
              <th className="mm-wide">{t("Thrust: throttle, then what each axis adds or takes")}</th>
              <th>{t("Output")}</th>
            </tr>
          </thead>
          <tbody>
            {factors.map((f) => {
              const p = pwm[f.n];
              const a = act[f.n];
              return (
                <tr key={f.n} className={top(f.n) ? "sat" : floor(f.n) ? "low" : undefined}>
                  <td className="mm-n">{f.n}</td>
                  {shown.filter((x) => x !== "thr").map((x) => (
                    <td key={x} className={`mm-k mm-${x}${x === sel ? " on" : ""}${f[x] > 0 ? " pos" : f[x] < 0 ? " neg" : ""}`}>{signed(f[x])}</td>
                  ))}
                  <td className="mm-wide"><Build f={f} fit={fit} thrust={thrust[f.n] ?? null} /></td>
                  <td className="mm-out" title={p == null ? undefined : t("{pwm} µs", { pwm: p })}>
                    {a == null ? "—" : pct(Math.max(0, a))}
                    {top(f.n) ? <em>{t("max")}</em> : floor(f.n) ? <em>{t("min")}</em> : null}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      ) : null}

      {factors && !compact ? (
        <p className="mm-note">
          {t("When motors run out of room, roll and pitch come first. Yaw gets what is left, at least MOT_YAW_HEADROOM; if that still does not fit, roll, pitch and yaw are scaled down together and throttle shifts to make room. Output is PWM between MOT_PWM_MIN and MOT_PWM_MAX; thrust is that output through MOT_SPIN_MIN/MAX and MOT_THST_EXPO.")}
        </p>
      ) : null}
    </div>
  );
}
