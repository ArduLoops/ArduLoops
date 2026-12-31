import "./FlowCheck.css";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import { APP_HTTP } from "../mav/link";
import { getLatest, getSnapshot, subscribe } from "../mav/store";
import { useVehicle } from "../mav/view";
import { noteUi, sameParam, writeParam } from "../mav/cmd";
import { analyseFlow, wrapDeg, MIN_PEAK, YAW_FIRST_DEG, MIN_RATE, MIN_SAMPLES, suggestedScaler, suggestedYaw, yawError, type AxisResult, type FlowSample } from "../lib/flowCheck";
import type { WizardClose } from "../wizards/close";

type Tr = ReturnType<typeof useT>;
type Point = FlowSample & { at: number };

/** Seconds of history drawn in the live chart. */
const CHART_S = 6;
/** Samples kept for the chart: a little more than its window at 20 Hz. */
const KEEP_CHART = 200;
/** Moving samples kept for the verdict and the yaw: about 5 minutes of rocking at 20 Hz. Still samples add nothing. */
const KEEP_MOVING = 6000;
const DEG = 180 / Math.PI;
/** Messages in the moving average of each sample: 150 ms at 20 Hz. The same average on flow and body keeps their ratio. */
const SMOOTH = 3;
/** The verdict and the yaw are recalculated this often, ms. */
const SETTLE_MS = 1000;
/** The chart is drawn this far behind the clock, so the next read's points arrive before the line reaches them. */
const CHART_LAG_MS = 400;

/** MAV_CMD_SET_MESSAGE_INTERVAL for OPTICAL_FLOW (id 100). Changes only the stream rate on this link; nothing is saved. */
function flowInterval(us: number) {
  void fetch(`${APP_HTTP}/cmd`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ op: "command_long", command: 511, param1: 100, param2: us }),
  }).catch(() => {});
}

function num(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

type FlowRow = { seq: number; at: number; q: number; fx: number; fy: number; bx: number; by: number };

/**
 * Every OPTICAL_FLOW message while the window is open, read from the bridge's /flow buffer, so none is lost between
 * frames of the live stream. Each holds the flow rate and the body rate ArduPilot paired with it, averaged over the
 * last `SMOOTH` messages in a row. Messages with quality 0 carry no flow, break the average and are kept for the chart
 * only. `settled` is the moving samples as of the last `SETTLE_MS` tick, for the verdict.
 */
function useFlowSamples(running: boolean) {
  const [points, setPoints] = useState<Point[]>([]);
  const [moving, setMoving] = useState<Point[]>([]);
  const [settled, setSettled] = useState<Point[]>([]);
  const [lastAt, setLastAt] = useState(0);
  const seq = useRef<number | null>(null);
  const tail = useRef<FlowRow[]>([]);
  const movingNow = useRef(moving);
  movingNow.current = moving;
  useEffect(() => {
    const id = window.setInterval(() => setSettled(movingNow.current), SETTLE_MS);
    return () => window.clearInterval(id);
  }, []);
  useEffect(() => {
    // The live set asks for OPTICAL_FLOW only with the diagnostics at connect: 20 Hz while the check is open,
    // back to the 10 Hz of the diagnostics set after.
    flowInterval(50_000);
    return () => flowInterval(100_000);
  }, []);
  useEffect(() => {
    let stop = false;
    let timer = 0;
    const poll = async () => {
      try {
        const res = await fetch(`${APP_HTTP}/flow?since=${seq.current ?? 0}`);
        const body = (await res.json()) as { seq: number; rows: FlowRow[] };
        if (stop) return;
        // The first read only finds where the buffer is; samples start from the moment the check runs.
        const rows = seq.current == null ? [] : body.rows;
        seq.current = body.seq;
        if (rows.length) {
          setLastAt(Date.now());
          if (running) {
            const fresh = rows.map((r) => smooth(tail.current, r));
            setPoints((prev) => [...prev, ...fresh].slice(-KEEP_CHART));
            const live = fresh.filter((p) => p.q > 0 && (Math.abs(p.bx) >= MIN_RATE || Math.abs(p.by) >= MIN_RATE));
            if (live.length) setMoving((prev) => [...prev, ...live].slice(-KEEP_MOVING));
          }
        }
      } catch {
        /* the bridge is restarting; the next poll tries again */
      }
      if (!stop) timer = window.setTimeout(() => void poll(), 200);
    };
    void poll();
    return () => {
      stop = true;
      window.clearTimeout(timer);
    };
  }, [running]);
  return { points, settled, lastAt, clear: () => { setPoints([]); setMoving([]); setSettled([]); tail.current = []; } };
}

/** The message as a sample, averaged with the ones before it in `tail` (updated in place). */
function smooth(tail: FlowRow[], r: FlowRow): Point {
  const last = tail[tail.length - 1];
  if (r.q === 0 || (last && r.seq !== last.seq + 1)) tail.length = 0;
  if (r.q === 0) return { bx: r.bx, by: r.by, fx: r.fx, fy: r.fy, q: 0, at: r.at };
  tail.push(r);
  if (tail.length > SMOOTH) tail.shift();
  const mean = (pick: (x: FlowRow) => number) => tail.reduce((a, x) => a + pick(x), 0) / tail.length;
  return { bx: mean((x) => x.bx), by: mean((x) => x.by), fx: mean((x) => x.fx), fy: mean((x) => x.fy), q: r.q, at: r.at };
}

/** Time for the chart, every animation frame; held while `frozen`. */
function useFrameClock(frozen: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (frozen) return;
    let id = 0;
    const frame = () => {
      setNow(Date.now());
      id = window.requestAnimationFrame(frame);
    };
    id = window.requestAnimationFrame(frame);
    return () => window.cancelAnimationFrame(id);
  }, [frozen]);
  return now;
}

function Chart({ t, points, which, frozen }: { t: Tr; points: Point[]; which: "x" | "y"; frozen: boolean }) {
  const clock = useFrameClock(frozen);
  const now = frozen && points.length ? points[points.length - 1].at : clock - CHART_LAG_MS;
  const shown = points.filter((p) => p.at <= now + 100 && now - p.at <= CHART_S * 1000 + 100);
  const w = 280, h = 70, top = 2.5; // rad/s at the edge
  const x = (at: number) => w - ((now - at) / (CHART_S * 1000)) * w;
  const y = (v: number) => h / 2 - (Math.max(-top, Math.min(top, v)) / top) * (h / 2 - 2);
  const line = (pick: (p: Point) => number) => shown.map((p) => `${x(p.at).toFixed(1)},${y(pick(p)).toFixed(1)}`).join(" ");
  const body = (p: Point) => (which === "x" ? p.bx : p.by);
  // The two lines lie on each other when orientation and scale are right.
  const flow = (p: Point) => (which === "x" ? p.fx : p.fy);
  return (
    <figure className="fc-chart">
      <figcaption>
        {which === "x" ? t("About X (roll)") : t("About Y (pitch)")}
        <span className="fc-key body">{t("body rate")}</span>
        <span className="fc-key flow">{t("flow rate")}</span>
      </figcaption>
      <svg viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
        <line x1="0" x2={w} y1={h / 2} y2={h / 2} className="fc-zero" />
        <polyline points={line(body)} className="fc-body" />
        <polyline points={line(flow)} className="fc-flow" />
      </svg>
    </figure>
  );
}

function verdictText(t: Tr, r: AxisResult): string {
  const pct = r.ratio == null ? 0 : Math.round(r.ratio * 100);
  switch (r.verdict) {
    case "turn_more":
      return t("Rock the vehicle about this axis: {n} of {need} samples, peak {peak} of {min} deg/s.", {
        n: r.n, need: MIN_SAMPLES, peak: Math.round(r.peak * DEG), min: Math.round(MIN_PEAK * DEG),
      });
    case "no_follow":
      return t("Flow does not follow the rotation (correlation {r}). Check the surface texture, the light, the height and the sensor's lens.", { r: (r.corr ?? 0).toFixed(2) });
    case "swapped":
      return t("Flow follows the other axis: the sensor is turned by 90° from what FLOW_ORIENT_YAW says.");
    case "reversed":
      return t("Flow has the wrong sign ({pct}%): the sensor's orientation does not match FLOW_ORIENT_YAW or its mounting.", { pct });
    case "off_scale":
      return t("Flow is {pct}% of the body rate: the scale is off.", { pct });
    default:
      return t("Flow matches the body rate: {pct}%.", { pct });
  }
}

function AxisRow({ t, label, param, r, yawFirst, onApplied }: { t: Tr; label: string; param: "FLOW_FXSCALER" | "FLOW_FYSCALER"; r: AxisResult; yawFirst: boolean; onApplied: (name: string, value: number) => void }) {
  const current = num(getSnapshot().params[param]) ?? 0;
  const next = !yawFirst && r.verdict === "off_scale" && r.ratio != null ? suggestedScaler(current, r.ratio) : null;
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  return (
    <div className={`fc-axis ${r.verdict}`}>
      <b>{label}</b>
      <p>{verdictText(t, r)}</p>
      {r.verdict === "off_scale" && next == null ? <p className="fc-warn">{t("The correction needed is outside {param}'s range of −800 to +800: check the sensor and the height first.", { param })}</p> : null}
      {next != null && !sameParam(current, next) ? (
        <div className="fc-apply">
          <button
            type="button"
            className="frs-btn"
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              setNote("");
              const err = await writeParam(param, next);
              setBusy(false);
              if (err) {
                setNote(err);
                return;
              }
              noteUi([{ kind: "param", name: param, value: next, from: current }]);
              onApplied(param, next);
            }}
          >
            {t("Set {param} = {value}", { param, value: next })}
          </button>
          <span className="fc-was">{t("now {value}", { value: current })}</span>
          {note ? <span className="fc-warn">{note}</span> : null}
        </div>
      ) : null}
    </div>
  );
}

/** Writes the pairs that differ from the vehicle's values; the first refusal stops it. */
async function writePairs(pairs: [string, number][]): Promise<string | null> {
  const params = getSnapshot().params;
  for (const [name, value] of pairs) {
    const from = num(params[name]);
    if (from != null && sameParam(from, value)) continue;
    const err = await writeParam(name, value);
    if (err) return `${name}: ${err}`;
    noteUi([{ kind: "param", name, value, from }]);
  }
  return null;
}

const YAWS = [0, 45, 90, 135, 180, -135, -90, -45];

/** Top view: the nose up, the sensor's spot from FLOW_POS_X/Y, and its X axis turned by FLOW_ORIENT_YAW. */
function MountView({ x, y, yaw }: { x: number; y: number; yaw: number }) {
  const span = 25; // cm at the edge of the body square
  const px = 60 + (Math.max(-span, Math.min(span, y)) / span) * 34;
  const py = 60 - (Math.max(-span, Math.min(span, x)) / span) * 34;
  return (
    <svg className="fc-mount" viewBox="0 0 120 120" aria-hidden="true">
      <rect x="22" y="22" width="76" height="76" rx="10" className="fc-frame" />
      <path d="M60 6 L66 18 L54 18 Z" className="fc-nose" />
      <line x1="60" y1="60" x2="60" y2="30" className="fc-axis-x" />
      <line x1="60" y1="60" x2="90" y2="60" className="fc-axis-y" />
      <text x="63" y="31" className="fc-lbl">X</text>
      <text x="86" y="56" className="fc-lbl">Y</text>
      <g transform={`translate(${px} ${py}) rotate(${yaw})`}>
        <rect x="-6" y="-6" width="12" height="12" rx="2" className="fc-sensor" />
        <line x1="0" y1="0" x2="0" y2="-14" className="fc-sensor-x" />
      </g>
    </svg>
  );
}

function MountStep({ t, onNext }: { t: Tr; onNext: (applied: Record<string, number>) => void }) {
  const params = getSnapshot().params;
  const cm = (name: string) => Math.round((num(params[name]) ?? 0) * 1000) / 10;
  const [pos, setPos] = useState({ x: cm("FLOW_POS_X"), y: cm("FLOW_POS_Y"), z: cm("FLOW_POS_Z") });
  const [yaw, setYaw] = useState(Math.round((num(params.FLOW_ORIENT_YAW) ?? 0) / 100));
  const rangefinder = (num(params.RNGFND1_TYPE) ?? 0) !== 0;
  const [sameModule, setSameModule] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const imu = { x: cm("INS_POS1_X"), y: cm("INS_POS1_Y"), z: cm("INS_POS1_Z") };
  const field = (key: "x" | "y" | "z", label: string) => (
    <label className="fc-field">
      <span>{label}</span>
      <input
        type="number"
        step="0.5"
        value={Number.isFinite(pos[key]) ? pos[key] : ""}
        onChange={(ev) => setPos((p) => ({ ...p, [key]: ev.target.value === "" ? 0 : Number(ev.target.value) }))}
      />
      <em>{t("cm")}</em>
    </label>
  );
  const save = async () => {
    setBusy(true);
    setError("");
    const m = (v: number) => Math.round(v * 10) / 1000;
    const pairs: [string, number][] = [
      ["FLOW_POS_X", m(pos.x)], ["FLOW_POS_Y", m(pos.y)], ["FLOW_POS_Z", m(pos.z)],
      ["FLOW_ORIENT_YAW", yaw * 100],
    ];
    if (rangefinder && sameModule) pairs.push(["RNGFND1_POS_X", m(pos.x)], ["RNGFND1_POS_Y", m(pos.y)], ["RNGFND1_POS_Z", m(pos.z)]);
    const before = getSnapshot().params;
    const changed = pairs.filter(([name, value]) => !(num(before[name]) != null && sameParam(num(before[name]) as number, value)));
    const err = await writePairs(pairs);
    setBusy(false);
    if (err) {
      setError(err);
      return;
    }
    onNext(Object.fromEntries(changed));
  };
  const yaws = YAWS.includes(yaw) ? YAWS : [yaw, ...YAWS];
  return (
    <div className="fc">
      <p className="fc-how">{t("Where the sensor's lens is, measured from the vehicle's centre of gravity: X forward, Y right, Z down. ArduPilot uses it to remove the flow a rotation makes when the sensor is off-centre, and to correct the height on a tilt. Measure it with a ruler; it is not calibrated.")}</p>
      <div className="fc-mount-row">
        <MountView x={pos.x} y={pos.y} yaw={yaw} />
        <div className="fc-fields">
          {field("x", t("X, forward"))}
          {field("y", t("Y, right"))}
          {field("z", t("Z, down"))}
          <label className="fc-field">
            <span>FLOW_ORIENT_YAW</span>
            <select value={yaw} onChange={(ev) => setYaw(Number(ev.target.value))}>
              {yaws.map((d) => <option key={d} value={d}>{d}°</option>)}
            </select>
          </label>
          <p className="fc-note">{t("The sensor's X axis against the nose; turned to the right is positive. The check on the next step measures it.")}</p>
        </div>
      </div>
      <p className="fc-note">
        {imu.x || imu.y || imu.z
          ? t("IMU position INS_POS1: {x}, {y}, {z} cm. The EKF uses the sensor's position relative to it.", imu)
          : t("INS_POS1 is 0: the IMU is taken to be at the centre of gravity.")}
      </p>
      {rangefinder ? (
        <label className="fc-check">
          <input type="checkbox" checked={sameModule} onChange={(ev) => setSameModule(ev.target.checked)} />
          {t("The rangefinder is in the same module: set RNGFND1_POS_X/Y/Z to the same position.")}
        </label>
      ) : null}
      {error ? <p className="fc-warn">{error}</p> : null}
      <div className="fc-buttons">
        <button type="button" className="frs-btn quiet" disabled={busy} onClick={() => onNext({})}>{t("Skip")}</button>
        <span className="fc-grow" />
        <button type="button" className="frs-btn" disabled={busy} onClick={() => void save()}>{busy ? t("Saving…") : t("Save and check")}</button>
      </div>
    </div>
  );
}

function YawRow({ t, points, onApplied }: { t: Tr; points: Point[]; onApplied: (value: number) => void }) {
  const current = num(getSnapshot().params.FLOW_ORIENT_YAW) ?? 0;
  const error = yawError(points);
  const next = suggestedYaw(current, error);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  if (!error) return null;
  if (error.fit < 0.6) return null;
  const raw = wrapDeg(Math.round((current / 100 - error.deg) * 10) / 10).toFixed(1);
  const first = Math.abs(error.deg) >= YAW_FIRST_DEG;
  const spread = error.spread == null ? null : Math.max(0.1, error.spread).toFixed(1);
  const line = spread == null
    ? t("Sensor yaw from {n} samples: {deg}°. Keep rocking; the value settles as samples add up.", { n: error.n, deg: raw })
    : t("Sensor yaw from {n} samples: {deg}° ± {spread}°. Keep rocking; the value settles as samples add up.", { n: error.n, deg: raw, spread });
  return (
    <div className={`fc-axis ${next == null ? "ok" : first ? "reversed" : "off_scale"}`}>
      <b>{t("Yaw")}</b>
      <p>{line}</p>
      {next != null ? (
        <>
          <p>{first
            ? t("FLOW_ORIENT_YAW is {now}°. Fix the yaw first; the scale is checked again after it.", { now: Math.round(current / 100) })
            : t("FLOW_ORIENT_YAW is {now}°. The difference is small; setting it starts the check again.", { now: Math.round(current / 100) })}</p>
          <div className="fc-apply">
            <button
              type="button"
              className="frs-btn"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                setNote("");
                const err = await writePairs([["FLOW_ORIENT_YAW", next]]);
                setBusy(false);
                if (err) setNote(err);
                else onApplied(next);
              }}
            >
              {t("Set FLOW_ORIENT_YAW = {deg}°", { deg: next / 100 })}
            </button>
            {note ? <span className="fc-warn">{note}</span> : null}
          </div>
        </>
      ) : null}
    </div>
  );
}

/**
 * Optical flow sensor setup and bench check. Mounting: the sensor's position (FLOW_POS_X/Y/Z, and RNGFND1_POS_* for
 * a rangefinder in the same module) and yaw. Check: the vehicle is rocked by hand over a textured surface and the
 * flow rate is compared with the gyro, which finds a turned sensor (FLOW_ORIENT_YAW) and a rough scale error
 * (FLOW_FXSCALER/FYSCALER). The precise scale comes from ArduPilot's in-flight calibration.
 */
export function FlowCheck({ onClose }: { onClose: (report?: WizardClose) => void }) {
  const t = useT();
  const rover = useVehicle() === "rover";
  const sample = useSyncExternalStore(subscribe, getLatest, getLatest);
  const [step, setStep] = useState<"mount" | "check" | "done">("mount");
  const [running, setRunning] = useState(true);
  const { points, settled, lastAt, clear } = useFlowSamples(running && step === "check");
  const [applied, setApplied] = useState<Record<string, number>>({});
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(id);
  }, []);
  const note = (pairs: Record<string, number>) => setApplied((a) => ({ ...a, ...pairs }));
  const type = num(sample.params?.FLOW_TYPE);
  const silent = now - lastAt > 3000;
  const recent = points.filter((p) => now - p.at <= 2000);
  const blind = recent.length >= 5 && recent.every((p) => p.q === 0);
  const result = analyseFlow(settled);
  const yawNow = yawError(settled);
  const yawFirst = suggestedYaw(num(getSnapshot().params.FLOW_ORIENT_YAW) ?? 0, yawNow) != null && Math.abs(yawNow?.deg ?? 0) >= YAW_FIRST_DEG;
  const report = (): WizardClose => ({
    outcome: result.x.verdict !== "turn_more" && result.y.verdict !== "turn_more" ? "completed" : "cancelled",
    measures: {
      flow_ratio_x: result.x.ratio == null ? null : Math.round(result.x.ratio * 1000) / 1000,
      flow_ratio_y: result.y.ratio == null ? null : Math.round(result.y.ratio * 1000) / 1000,
      flow_corr_x: result.x.corr == null ? null : Math.round(result.x.corr * 100) / 100,
      flow_corr_y: result.y.corr == null ? null : Math.round(result.y.corr * 100) / 100,
      verdict_x: result.x.verdict,
      verdict_y: result.y.verdict,
      quality: result.quality == null ? null : Math.round(result.quality),
      ...applied,
    },
  });
  const warnings = (
    <>
      {type === 0 ? <p className="fc-warn">{t("FLOW_TYPE is 0: no optical flow sensor is set.")}</p> : null}
      {sample.armed ? <p className="fc-warn">{t("The vehicle is armed. Disarm it before holding it in the hand.")}</p> : null}
    </>
  );
  const steps = (
    <ol className="fc-steps">
      {(["mount", "check", "done"] as const).map((id) => (
        <li key={id} className={id === step ? "on" : ""}>{id === "mount" ? t("Mounting") : id === "check" ? t("Check") : t("Result")}</li>
      ))}
    </ol>
  );

  if (step === "mount") {
    return (
      <div className="fc">
        {steps}
        {warnings}
        <MountStep t={t} onNext={(pairs) => { note(pairs); setStep("check"); }} />
      </div>
    );
  }
  if (step === "done") {
    const names = Object.keys(applied);
    return (
      <div className="fc">
        {steps}
        {names.length ? (
          <ul className="fc-summary">
            {names.map((name) => <li key={name}><code>{name}</code> = {applied[name]}</li>)}
          </ul>
        ) : <p className="fc-how">{t("No parameter was changed.")}</p>}
        <p className="fc-note">{t(rover ? "ArduPilot's own calibration gives the precise scale: an RC switch with RCx_OPTION = 158, the EKF fusing flow with the rangefinder's height, and the vehicle rocked by hand at least 20° in roll and in pitch. It saves FLOW_FXSCALER and FLOW_FYSCALER itself." : "ArduPilot's in-flight calibration gives the precise scale: an RC switch with RCx_OPTION = 158, the EKF fusing flow with the rangefinder's height, and the vehicle rocked at least 20° in roll and in pitch. It saves FLOW_FXSCALER and FLOW_FYSCALER itself.")}</p>
        <div className="fc-buttons">
          <button type="button" className="frs-btn quiet" onClick={() => setStep("check")}>{t("Back")}</button>
          <span className="fc-grow" />
          <button type="button" className="frs-btn" onClick={() => onClose(report())}>{t("Done")}</button>
        </div>
      </div>
    );
  }
  return (
    <div className="fc">
      {steps}
      <p className="fc-how">{t(rover ? "Disarmed. Hold the vehicle 20–50 cm above a textured, well-lit surface with the sensor looking down. Rock it in roll, then in pitch, about once a second, turning about the sensor and keeping the nose still." : "Props off. Hold the vehicle 20–50 cm above a textured, well-lit surface with the sensor looking down. Rock it in roll, then in pitch, about once a second, turning about the sensor and keeping the nose still.")}</p>
      {warnings}
      {type !== 0 && silent ? <p className="fc-warn">{t("No OPTICAL_FLOW from the board. ArduPilot sends it only while the flow sensor is healthy.")}</p> : null}
      {!silent && blind ? <p className="fc-warn">{t("The sensor reports quality 0: it gives no flow, and these samples are not used. Hold it 20–50 cm above a textured, well-lit surface; if it stays at 0, check the lens and the sensor's connection.")}</p> : null}
      <div className="fc-charts">
        <Chart t={t} points={points} which="x" frozen={!running} />
        <Chart t={t} points={points} which="y" frozen={!running} />
      </div>
      <div className="fc-axes">
        <YawRow t={t} points={settled} onApplied={(v) => { note({ FLOW_ORIENT_YAW: v }); clear(); }} />
        <AxisRow t={t} label={t("X (roll)")} param="FLOW_FXSCALER" r={result.x} yawFirst={yawFirst} onApplied={(n, v) => note({ [n]: v })} />
        <AxisRow t={t} label={t("Y (pitch)")} param="FLOW_FYSCALER" r={result.y} yawFirst={yawFirst} onApplied={(n, v) => note({ [n]: v })} />
      </div>
      {result.quality != null ? <p className="fc-note">{t("Average sensor quality {q} of 255.", { q: Math.round(result.quality) })}</p> : null}
      <p className="fc-note">{t(rover ? "This is a bench check: moving the sensor sideways adds flow that the rotation does not, so the scale here is rough. ArduPilot's own calibration (an RC switch with RCx_OPTION = 158) gives the precise scale." : "This is a bench check: moving the sensor sideways adds flow that the rotation does not, so the scale here is rough. ArduPilot's in-flight calibration (an RC switch with RCx_OPTION = 158) gives the precise scale.")}</p>
      <div className="fc-buttons">
        <button type="button" className="frs-btn quiet" onClick={() => setStep("mount")}>{t("Back")}</button>
        <button type="button" className="frs-btn quiet" onClick={() => setRunning((r) => !r)}>{running ? t("Pause") : t("Resume")}</button>
        <button type="button" className="frs-btn quiet" onClick={clear}>{t("Start over")}</button>
        <span className="fc-grow" />
        <button type="button" className="frs-btn" onClick={() => setStep("done")}>{t("Next")}</button>
      </div>
    </div>
  );
}
