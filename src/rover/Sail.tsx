import "../components/MotorMixer.css";
import "./Mixer.css";
import { useSyncExternalStore } from "react";
import { GainRow } from "../components/GainRow";
import { ModelTag } from "../components/ModelTag";
import { useLiveOutputs } from "../components/OutputSetup";
import { PaneHead } from "../components/Studio";
import { useT } from "../i18n/i18n";
import { usesNow } from "../lib/outputPlan";
import { usesFor } from "../lib/roverDrive";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { NODES } from "./cascade";
import { outputLevel } from "./Mixer";

const SAIL = NODES.find((n) => n.id === "sail")!;
const COL = { cyan: "#4fc3f7", amber: "#ffb74d", dim: "#8b98a8", line: "#3a4652", ink: "#e8eef4", hot: "#ef5350" };

const at = (deg: number, r: number): [number, number] => [Math.sin((deg * Math.PI) / 180) * r, -Math.cos((deg * Math.PI) / 180) * r];
const round = (v: number | null | undefined): number | null => (v == null || !Number.isFinite(v) ? null : Math.round(v));

/** The boat from above with the apparent wind, the no-go sector and the mainsail, and the limits of the trim. */
export function RoverSail({ compact }: { compact?: boolean }) {
  const t = useT();
  const params = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot).params || {};
  const outs = useLiveOutputs();
  const now = useStorePicked(
    (s) => ({
      dir: round(s.live_nums?.["NAMED_VALUE_FLOAT.AppWndDir"]),
      spd: s.live_nums?.["NAMED_VALUE_FLOAT.AppWndSpd"] == null ? null : Math.round(s.live_nums["NAMED_VALUE_FLOAT.AppWndSpd"] * 10) / 10,
      heel: round(s.roll),
      mode: s.mode,
    }),
    (a, b) => a.dir === b.dir && a.spd === b.spd && a.heel === b.heel && a.mode === b.mode,
  );
  const rows = usesNow(params, usesFor("sail", params)).filter((r) => r.key === "mainsail" || r.key === "wingsail" || r.key === "mast");
  const main = rows.find((r) => r.key === "mainsail");
  const pwm = main?.out == null ? null : outs[main.out - 1];
  // The mainsail servo runs from sheeted in (0) to let out (1); its angle between SAIL_ANGLE_MIN and SAIL_ANGLE_MAX.
  const out = main?.out == null || pwm == null ? null : Math.max(0, Math.min(1, (outputLevel(params, main.out, pwm) + 1) / 2));
  const lo = params.SAIL_ANGLE_MIN ?? 0;
  const hi = params.SAIL_ANGLE_MAX ?? 90;
  const boom = out == null ? 30 : lo + out * (hi - lo);
  const noGo = params.SAIL_NO_GO_ANGLE ?? 45;
  // + is wind over the starboard side: the boom swings to port, and the other way round.
  const side = (now.dir ?? 60) >= 0 ? -1 : 1;
  const wind = now.dir ?? 60;
  const [wx, wy] = at(wind, 92);
  const [vx, vy] = at(wind, 52);
  const [nl, nr] = [at(wind - noGo, 96), at(wind + noGo, 96)];
  const heelMax = params.SAIL_HEEL_MAX;
  const over = heelMax != null && now.heel != null && Math.abs(now.heel) > heelMax;
  const manual = now.mode === "MANUAL";

  return (
    <div className={compact ? "mm compact" : "mm"}>
      <PaneHead>
        <b>{t("Sail")}</b>
        <ModelTag kind={SAIL.model} />
      </PaneHead>
      <p className="mm-lead">{t("The autopilot reads the wind from the wind vane and lets the sheet out until the sail stands at SAIL_ANGLE_IDEAL to it.")}</p>
      <div className="mm-top">
        <svg className="rmx-sail" viewBox="-110 -110 220 220" role="img" aria-label={t("Wind and sail from above")} opacity={now.dir == null ? 0.6 : 1}>
          <circle r="96" fill="none" stroke={COL.line} />
          <path d={`M0 0L${nl.join(" ")}A96 96 0 0 1 ${nr.join(" ")}Z`} fill={COL.hot} opacity="0.12" />
          <path d="M0 -44C18 -22 20 0 18 34H-18C-20 0 -18 -22 0 -44z" fill="#1a1e24" stroke={COL.dim} strokeWidth="1.6" />
          <line x1="0" y1="-10" x2={side * Math.sin((boom * Math.PI) / 180) * 52} y2={-10 + Math.cos((boom * Math.PI) / 180) * 52} stroke={COL.cyan} strokeWidth="3.4" strokeLinecap="round" />
          <circle cy="-10" r="3" fill={COL.ink} />
          <line x1={wx} y1={wy} x2={vx} y2={vy} stroke={COL.amber} strokeWidth="2.4" />
          <polygon points="0,0 -6,-12 6,-12" fill={COL.amber} transform={`translate(${vx} ${vy}) rotate(${wind})`} />
        </svg>
        <div className="mm-ins">
          <span className="mm-cap">{t("Now")}</span>
          <span className="mm-sub">{now.dir == null ? t("No wind direction from the vehicle: set WNDVN_TYPE.") : t("Apparent wind {v} m/s, {a}° {side}", { v: now.spd == null ? "—" : now.spd.toFixed(1), a: Math.abs(now.dir), side: now.dir >= 0 ? t("over the starboard side") : t("over the port side") })}</span>
          <span className="mm-sub">{out == null ? t("No main sail on an output.") : t("Main sail let out {v}%", { v: Math.round(out * 100) })}</span>
          <span className={over ? "mm-sub rmx-warn" : "mm-sub"}>
            {heelMax == null ? t("Heel {v}°", { v: now.heel ?? "—" }) : t("Heel {v}° of SAIL_HEEL_MAX {m}°", { v: now.heel ?? "—", m: Math.round(heelMax) })}
            {over ? ` · ${t("the sail is let out")}` : ""}
          </span>
          {manual ? <span className="mm-sub">{t("In MANUAL the stick with the mainsail function sets it.")}</span> : null}
        </div>
      </div>
      <p className="mm-note">{t("The red sector is SAIL_NO_GO_ANGLE each side of the wind: a boat cannot sail into it, so the route is sailed in tacks.")}</p>
      {compact ? null : <div className="loop-xgain">{[...SAIL.gains, ...(SAIL.extras ?? [])].map((g) => <GainRow key={g.key} gain={g} node={SAIL} axis="yaw" />)}</div>}
    </div>
  );
}
