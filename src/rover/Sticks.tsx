import "../components/MotorMixer.css";
import "./Sticks.css";
import { GainRow } from "../components/GainRow";
import { PaneHead } from "../components/Studio";
import { useT } from "../i18n/i18n";
import { useStorePicked } from "../mav/view";
import type { Sample } from "../mav/types";
import { NODES, buildOf } from "./cascade";
import { steeringAccelMax, stickSpeedMax } from "./drive";

const PILOT = NODES.find((n) => n.id === "pilot")!;

type Row = { mode: string; steer: string; thr: string; needs: string };

const ROWS: Row[] = [
  { mode: "MANUAL", steer: "straight to the steering", thr: "straight to the motors", needs: "" },
  { mode: "ACRO", steer: "a turn rate, up to ACRO_TURN_RATE", thr: "a speed", needs: "needs a speed source" },
  { mode: "STEERING", steer: "a sideways acceleration, up to ATC_TURN_MAX_G", thr: "a speed", needs: "needs a speed source" },
  { mode: "SIMPLE", steer: "a direction, with the throttle stick", thr: "a speed", needs: "needs a position" },
  { mode: "HOLD", steer: "no effect", thr: "no effect", needs: "" },
];

/** A parameter name may break after its underscores: the card is narrow. */
function soft(text: string) {
  return text.split("_").flatMap((part, i) => (i ? ["_", <wbr key={i} />, part] : [part]));
}

const n0 = (v: number | null | undefined, d = 0): string => (v == null || !Number.isFinite(v) ? "—" : v.toFixed(d));

/** What the sticks ask for right now, in the mode's own units. */
function asks(s: Sample): { steer: number | null; steerUnit: string; speed: number | null } {
  const p = s.params ?? {};
  const max = stickSpeedMax(p);
  const speed = max == null ? null : (s.thr_cmd / 100) * max;
  if (s.mode === "ACRO") return { steer: p.ACRO_TURN_RATE == null ? null : (s.cmd / 100) * p.ACRO_TURN_RATE, steerUnit: "°/s", speed };
  if (s.mode === "STEERING") {
    const lim = steeringAccelMax(p, s.spd ?? s.gspd ?? 0);
    return { steer: lim == null ? null : (s.cmd / 100) * lim, steerUnit: "m/s²", speed };
  }
  if (s.mode === "SIMPLE") return { steer: null, steerUnit: "", speed: max == null ? null : (Math.min(100, Math.hypot(s.cmd, s.thr_cmd)) / 100) * max };
  return { steer: null, steerUnit: "", speed: null };
}

function StickBar({ name, v }: { name: string; v: number }) {
  const x = Math.max(-100, Math.min(100, v));
  return (
    <div className="mm-in on">
      <span className="mm-in-name">{name}</span>
      <span className="mm-track bi"><i style={{ left: `${x < 0 ? 50 + x / 2 : 50}%`, width: `${Math.abs(x) / 2}%` }} /></span>
      <b>{Math.round(v)}%</b>
    </div>
  );
}

/** The sticks card of the loop map: what steering and throttle mean in each mode, and what they ask for now. */
export function RoverSticks({ compact }: { compact?: boolean }) {
  const t = useT();
  const now = useStorePicked(
    (s) => {
      const a = asks(s);
      return { mode: s.mode, cmd: Math.round(s.cmd), thr: Math.round(s.thr_cmd), steer: a.steer == null ? null : Math.round(a.steer * 10) / 10, unit: a.steerUnit, speed: a.speed == null ? null : Math.round(a.speed * 10) / 10, max: stickSpeedMax(s.params ?? {}), own: (s.params?.SPEED_MAX ?? 0) > 0, bal: buildOf(s.params ?? {}).bal };
    },
    (a, b) => a.mode === b.mode && a.cmd === b.cmd && a.thr === b.thr && a.steer === b.steer && a.speed === b.speed && a.max === b.max && a.own === b.own && a.bal === b.bal,
  );
  const auto = !ROWS.some((r) => r.mode === now.mode);
  return (
    <div className={compact ? "mm compact" : "mm"}>
      <PaneHead><b>{t("Pilot sticks")}</b></PaneHead>
      <p className="mm-lead">{t("The same stick means different things: in MANUAL it is the motor, in the other modes it is a request that a loop carries out.")}</p>
      <div className="mm-ins">
        <StickBar name={t("Steering")} v={now.cmd} />
        <StickBar name={t("Throttle")} v={now.thr} />
        <span className="mm-sub">
          {now.steer != null
            ? t("Asks for {v} {unit} and {s} m/s now.", { v: n0(now.steer, 1), unit: t(now.unit), s: n0(now.speed, 1) })
            : now.speed != null
              ? t("Asks for {s} m/s now.", { s: n0(now.speed, 1) })
              : auto
                ? t("In {mode} the route drives. The throttle stick can only speed it up.", { mode: now.mode || t("this mode") })
                : null}
        </span>
      </div>
      <table className="mm-table rst-table">
        <thead><tr><th>{t("Mode")}</th><th>{t("Steering stick")}</th><th>{t("Throttle stick")}</th></tr></thead>
        <tbody>
          {ROWS.map((r) => (
            <tr key={r.mode} className={r.mode === now.mode ? "on" : undefined}>
              <td className="mm-n">{r.mode}{r.needs ? <small>{t(r.needs)}</small> : null}</td>
              <td>{soft(t(r.steer))}</td>
              <td>{t(now.bal && r.mode === "MANUAL" ? "a lean angle" : r.thr)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {now.bal ? <p className="mm-note">{t("A balance bot in MANUAL leans by the throttle stick and nothing holds its speed: it speeds up until it falls. ACRO and STEERING hold the speed.")}</p> : null}
      <p className="mm-note">
        {now.max == null
          ? t("Full throttle asks for CRUISE_SPEED ÷ CRUISE_THROTTLE, or for SPEED_MAX when it is set.")
          : now.own
            ? t("Full throttle asks for {v} m/s: SPEED_MAX.", { v: n0(now.max, 1) })
            : t("Full throttle asks for {v} m/s: CRUISE_SPEED ÷ CRUISE_THROTTLE.", { v: n0(now.max, 1) })}
      </p>
      {compact ? null : <div className="loop-xgain">{PILOT.gains.map((g) => <GainRow key={g.key} gain={g} node={PILOT} axis="yaw" />)}</div>}
    </div>
  );
}
