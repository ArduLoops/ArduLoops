import "../components/MotorMixer.css";
import "./Mixer.css";
import { useSyncExternalStore } from "react";
import { RoverArt } from "../components/RoverArt";
import { ModelTag } from "../components/ModelTag";
import { useLiveOutputs } from "../components/OutputSetup";
import { PaneHead } from "../components/Studio";
import { useT } from "../i18n/i18n";
import { usesNow } from "../lib/outputPlan";
import { driveFault, driveName, roverClass, roverDrive, usesFor } from "../lib/roverDrive";
import type { Sample } from "../mav/types";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { steeringScale } from "./drive";

const sum = (...v: (number | null | undefined)[]): number | null => (v.every((x) => x == null) ? null : v.reduce<number>((a, x) => a + (x ?? 0), 0));

/** What goes into the mixer, −1…1: the sticks in MANUAL, the turn rate loop's output in the other modes. */
function steeringIn(s: Sample): number | null {
  if (s.mode === "HOLD" || s.mode === "INITIALISING") return 0;
  const v = s.mode === "MANUAL" ? s.cmd / 100 : sum(s.yaw_ff, s.yaw_p, s.yaw_i, s.yaw_d);
  return v == null ? null : Math.round(Math.max(-1, Math.min(1, v)) * 100) / 100;
}

function Bar({ name, value, tone }: { name: string; value: number | null; tone: string }) {
  const v = Math.max(-1, Math.min(1, value ?? 0));
  return (
    <div className={`mm-in ${tone} on`}>
      <span className="mm-in-name">{name}</span>
      <span className="mm-track bi">{value == null ? null : <i style={{ left: `${v < 0 ? 50 + v * 50 : 50}%`, width: `${Math.abs(v) * 50}%` }} />}</span>
      <b>{value == null ? "—" : `${Math.round(value * 100)}%`}</b>
    </div>
  );
}

/** An output's place between its MIN, TRIM and MAX, −1…1; SERVOn_REVERSED turns it round. */
export function outputLevel(params: Record<string, number>, out: number, pwm: number): number {
  const trim = params[`SERVO${out}_TRIM`] ?? 1500;
  const min = params[`SERVO${out}_MIN`] ?? 1100;
  const max = params[`SERVO${out}_MAX`] ?? 1900;
  const v = pwm >= trim ? (pwm - trim) / Math.max(1, max - trim) : (pwm - trim) / Math.max(1, trim - min);
  return Math.max(-1, Math.min(1, params[`SERVO${out}_REVERSED`] ? -v : v));
}

/** Steering and throttle shared between the outputs. Opened from the Motors and steering card of the loop map. */
export function RoverMixer({ compact }: { compact?: boolean }) {
  const t = useT();
  const params = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot).params || {};
  const live = useLiveOutputs();
  const now = useStorePicked(
    (s) => ({ armed: !!s.armed, mode: s.mode, steer: steeringIn(s), thr: s.thr_out == null ? null : Math.round(s.thr_out) / 100, spd: s.spd == null && s.gspd == null ? null : Math.round((s.spd ?? s.gspd ?? 0) * 10) / 10 }),
    (a, b) => a.armed === b.armed && a.mode === b.mode && a.steer === b.steer && a.thr === b.thr && a.spd === b.spd,
  );
  const drive = roverDrive(params);
  const cls = roverClass(params) ?? "rover";
  const rows = usesNow(params, usesFor(drive, params));
  const fault = Object.keys(params).length ? driveFault(params) : null;
  // MANUAL reduces the steering with speed only when bit 0 of MANUAL_OPTIONS is set.
  const scale = now.mode === "MANUAL" && !((params.MANUAL_OPTIONS ?? 0) & 1) ? 1 : steeringScale(params, now.spd);
  const mix = params.MOT_STR_THR_MIX ?? 0.5;
  // Both together ask for more than an output has: one of them, or both, give way.
  const over = now.steer != null && now.thr != null && Math.abs(now.steer) + Math.abs(now.thr) > 1;

  return (
    <div className={compact ? "mm compact" : "mm"}>
      <PaneHead>
        <b>{t("Motors and steering")}</b>
        <ModelTag kind="math" />
        {drive ? <span className="mm-frame">{t(driveName(drive, cls))}</span> : null}
      </PaneHead>
      <p className="mm-lead">
        {drive === "skid"
          ? t("The left side gets throttle plus steering, the right side throttle minus steering, so the vehicle turns by the difference.")
          : drive === "steer"
            ? t("Steering and throttle each go to their own output. The faster the vehicle goes, the less the steering turns.")
            : t("Every output gets its share of steering, throttle and sideways motion, by where it sits.")}
      </p>
      {drive === "skid" ? <code className="mm-eq">L = T + S &nbsp;·&nbsp; R = T − S</code> : null}
      {fault ? <p className="mm-note rmx-bad">{t(fault.text, fault.vars)}</p> : null}
      <div className="mm-top">
        <div className="rmx-art"><RoverArt kind={drive} cls={cls} rows={rows} /></div>
        <div className="mm-ins">
          <span className="mm-cap">{t("Mixer input")}</span>
          <Bar name={t("Steering")} value={now.steer} tone="mm-yaw" />
          <Bar name={t("Throttle")} value={now.thr} tone="mm-thr" />
          <span className="mm-sub">
            {!now.armed
              ? t("Disarmed: the motors get no throttle. The steering still moves.")
              : now.mode === "MANUAL"
                ? t("In MANUAL both come straight from the sticks.")
                : now.mode === "HOLD"
                  ? t("In HOLD the throttle is zero and the steering is centred.")
                  : t("Steering is the output of the turn rate loop, throttle the output of the speed loop.")}
          </span>
          {drive === "steer" && scale < 1 ? (
            <span className="mm-sub">{t("At {v} m/s the wheels turn by {pct}% of this: above MOT_SPD_SCA_BASE the steering is reduced with speed.", { v: (now.spd ?? 0).toFixed(1), pct: Math.round(scale * 100) })}</span>
          ) : null}
          {drive === "skid" && over ? (
            <span className="mm-sub rmx-warn">
              {mix > 0.55 ? t("Both do not fit: the throttle gives way (MOT_STR_THR_MIX {v}).", { v: mix.toFixed(2) }) : mix < 0.45 ? t("Both do not fit: the steering gives way (MOT_STR_THR_MIX {v}).", { v: mix.toFixed(2) }) : t("Both do not fit: steering and throttle are reduced alike (MOT_STR_THR_MIX {v}).", { v: mix.toFixed(2) })}
            </span>
          ) : null}
        </div>
      </div>
      {rows.length ? (
        <table className="mm-table">
          <thead><tr><th>{t("Drives")}</th><th>{t("Output")}</th><th className="mm-wide">{t("Reverse, stop, forward")}</th><th>PWM</th></tr></thead>
          <tbody>
            {rows.map((row) => {
              const pwm = row.out == null ? null : live[row.out - 1];
              const v = row.out == null || pwm == null ? null : outputLevel(params, row.out, pwm);
              return (
                <tr key={row.key}>
                  <td>{t(row.title)}</td>
                  <td className="mm-n">{row.out ?? "—"}</td>
                  <td className="mm-wide">
                    <span className={`mm-track bi rmx-track ${row.key === "steering" ? "mm-yaw" : "mm-thr"}`}>
                      {v == null ? null : <i style={{ left: `${v < 0 ? 50 + v * 50 : 50}%`, width: `${Math.abs(v) * 50}%` }} />}
                    </span>
                  </td>
                  <td className="mm-out">{pwm ?? "—"}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      ) : null}
    </div>
  );
}
