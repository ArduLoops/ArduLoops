import "./MotorsStep.css";
import "./PlaneOutputsStep.css";
import "./RoverOutputsStep.css";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import { outputFunctions, usesNow, type PlanRow } from "../lib/outputPlan";
import { TEST_SEQ, driveFault, driveName, isOmni, roverClass, roverDrive, usesFor, ROVER_CLASS_NAMES, type DriveKind, type RoverClass } from "../lib/roverDrive";
import { addLog } from "../log";
import { noteUi, writeParam } from "../mav/cmd";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { type WizardClose } from "../wizards/close";
import { Icon, Toggle, motorStop, motorTest } from "./MotorSetup";
import { NumField, OUTPUTS, OutputPicker, OutputsTable, PwmBar, SelectField, StepFooter, StepNum, Switch, SwitchField, pnum, useLiveOutputs, useParamDraft } from "./OutputSetup";
import { RoverArt } from "./RoverArt";
import { SensorWizard } from "./SensorWizard";

const GUIDE = "https://ardupilot.org/rover/docs/rover-motor-and-servo-configuration.html";

/** MOT_PWM_TYPE of Rover, from AP_MotorsUGV.cpp @Values: another list than Copter's. */
export const ROVER_PWM_TYPES: [number, string][] = [
  [0, "Normal PWM"], [1, "OneShot"], [2, "OneShot125"], [3, "Brushed with relay"], [4, "Brushed, bidirectional"], [5, "DShot150"], [6, "DShot300"], [7, "DShot600"], [8, "DShot1200"],
];
/** Take effect only after a reboot (@RebootRequired). */
const REBOOT = ["MOT_PWM_TYPE", "MOT_PWM_FREQ"];
/** With an ESC protocol other than PWM, an output gets its protocol for its function at boot (AP_MotorsUGV::setup_pwm_type). */
const REBOOT_OUTPUTS = [...REBOOT, ...Array.from({ length: OUTPUTS }, (_, i) => `SERVO${i + 1}_FUNCTION`)];
const SPIN_S = 2;
/** Percent of full travel for a steering test: enough to see which way it goes. */
const STEER_PCT = 50;

/** What a positive test must do, in the drawing's own words. Omni motors follow the mix of AP_MotorsUGV::setup_omni. */
function expectation(key: string, kind: DriveKind, cls: RoverClass): string {
  if (key === "steering") return cls === "boat" ? "Turns the boat to the right: the back edge of the rudder, or the push of the motor, goes right" : "The front wheels turn right";
  if (kind === "omniplus" && (key === "motor1" || key === "motor3")) return "Pushes the vehicle to the right";
  if (kind === "omni3" && key === "motor2") return "Pushes the vehicle to the right";
  if (kind === "omni3mecanum") return "Rolls clockwise around the vehicle, seen from above";
  return cls === "boat" ? "Pushes the boat forward" : "Drives forward";
}

function isSail(key: string): boolean {
  return key === "mainsail" || key === "wingsail" || key === "mast";
}

/**
 * Rover motors and outputs: each part of the drive with its live output against min, trim and max, the direction
 * wizard, the ESC settings and every other output. What is on the drive's outputs is picked on the Vehicle step.
 */
export function RoverOutputsStep() {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const armed = useStorePicked((s) => !!s.armed);
  const mode = useStorePicked((s) => (s.ok ? s.mode ?? "" : ""));
  // Only MANUAL passes the sticks straight to the outputs.
  const manual = mode === "MANUAL";
  const params = sample.params || {};
  const draft = useParamDraft(params);
  const live = useLiveOutputs();
  const [wizard, setWizard] = useState(false);
  const cls = roverClass(params) ?? "rover";
  const drive = roverDrive(params);
  const fault = sample.ok ? driveFault(params) : null;
  const uses = usesFor(drive, params);
  const outOf = (fn: number) => {
    for (let o = 1; o <= OUTPUTS; o += 1) if (Math.round(draft.value(`SERVO${o}_FUNCTION`) ?? -1) === fn) return o;
    return null;
  };
  const alsoOn = (fn: number, first: number) => Array.from({ length: OUTPUTS }, (_, i) => i + 1).filter((o) => o !== first && Math.round(draft.value(`SERVO${o}_FUNCTION`) ?? -1) === fn);
  const placed = new Set(uses.map((u) => u.fn));
  const val = (name: string) => {
    const v = draft.value(name);
    return v == null ? null : Math.round(v);
  };
  const rows = usesNow(params, uses);
  const onOutputs = rows.filter((r) => r.out != null).length;
  const steered = uses.some((u) => u.key === "steering");
  const sided = drive === "skid" || drive === "other";
  const safety = pnum(params, "BRD_SAFETY_DEFLT");
  const pwmType = val("MOT_PWM_TYPE");

  return (
    <div className="frs">
      {!sample.ok ? <div className="frs-note info">{t("Connect a vehicle to read its motors and outputs.")}</div> : null}
      {fault ? <div className="frs-note warn">{t(fault.text, fault.vars)} {t("Pick the drive on the Vehicle step, or set the outputs below.")}</div> : null}
      <div className="ms-top">
        <div className="ms-art fs-art">
          <RoverArt kind={sample.ok ? drive : null} cls={cls} rows={rows} />
          <span>{sample.ok && drive ? `${t(ROVER_CLASS_NAMES[cls])} · ${t(driveName(drive, cls))}` : ""}</span>
        </div>
        <div className="ms-cards">
          <div className="ms-card">
            <div className="ms-card-head">
              <b>{t("Motor directions")}</b>
              <button type="button" className="frs-btn primary sm" disabled={!sample.ok || armed || !!fault || !rows.length || draft.changes.length > 0} onClick={() => setWizard(true)}>{t("Open")}</button>
            </div>
            <div className="ms-wstep">
              <StepNum n={1} state={fault ? "warn" : onOutputs ? "done" : "todo"} />
              <span className="ms-wstep-copy"><b>{t("Outputs")}</b><span>{fault ? t("Not complete yet") : rows.map((r) => `${t(r.title)} SERVO${r.out ?? "—"}`).join(", ")}</span></span>
            </div>
            <div className="ms-wstep">
              <StepNum n={2} state="todo" />
              <span className="ms-wstep-copy"><b>{t("Direction")}</b><span>{t("Run each motor for two seconds and turn the steering: a wrong one is reversed on the board.")}</span></span>
            </div>
            <span className="ms-hint">
              {t("ArduPilot arms the vehicle for each test and disarms it after, so the arming checks must pass.")}
              {safety != null && safety !== 0 ? ` ${t("The safety switch must be pressed before a motor spins.")}` : ""}
            </span>
          </div>
          <div className="ms-card">
            <div className="ms-card-head"><b>{t("ESC")}</b></div>
            <SelectField draft={draft} name="MOT_PWM_TYPE" label="Protocol" options={ROVER_PWM_TYPES} />
            {pwmType === 3 || pwmType === 4 ? <NumField draft={draft} name="MOT_PWM_FREQ" label="PWM frequency" unit="kHz" /> : null}
            {pwmType === 3 ? <span className="ms-hint">{t("Direction is a relay for each motor: RELAYn_FUNCTION 5 to 8.")}</span> : null}
            <SwitchField draft={draft} name="MOT_SAFE_DISARM" label="No pulses while disarmed" />
          </div>
        </div>
      </div>

      <h4 className="sov-sect pas-sect">
        <span>{t("Drive")}</span>
        <span className="pas-src">{t("in MANUAL the sticks move these outputs; motors only when armed")}</span>
      </h4>
      <div className="po-srvs">
        {uses.map((u) => {
          const o = outOf(u.fn);
          if (o == null) {
            return (
              <div key={u.key} className="po-srv missing">
                <b>{t(u.title)}</b>
                <span className="po-dim">{t("Not on an output yet. Pick the drive on the Vehicle step.")}</span>
              </div>
            );
          }
          const mn = val(`SERVO${o}_MIN`), tr = val(`SERVO${o}_TRIM`), mx = val(`SERVO${o}_MAX`), rev = val(`SERVO${o}_REVERSED`);
          const pwm = live[o - 1];
          const also = alsoOn(u.fn, o);
          return (
            <div key={u.key} className="po-srv">
              <div className="po-srv-head">
                <span className="po-srv-name"><b>{t(u.title)}</b><OutputPicker vehicle="rover" draft={draft} out={o} label={t("Output of {name}", { name: t(u.title) })} /></span>
                <span className="po-live">{pwm != null ? `${pwm} µs` : "—"}</span>
              </div>
              <PwmBar min={mn} trim={tr} max={mx} live={pwm} />
              <div className="rvo-mtm">
                {(["MIN", "TRIM", "MAX"] as const).map((k) => {
                  const name = `SERVO${o}_${k}`;
                  const v = val(name);
                  return v == null ? <span key={k}>—</span> : (
                    <label key={k}>
                      <span>{t(k === "MIN" ? "min" : k === "TRIM" ? "trim" : "max")}</span>
                      <input type="number" aria-label={name} title={name} value={v} onChange={(e) => {
                        const n = Number(e.target.value);
                        if (e.target.value !== "" && Number.isFinite(n)) draft.set(name, Math.round(n));
                      }} />
                    </label>
                  );
                })}
              </div>
              {also.length ? <span className="po-also">{t("Also on {list}, listed under Other outputs.", { list: also.map((n) => `SERVO${n}`).join(", ") })}</span> : null}
              {drive && !isSail(u.key) ? <span className="po-dim">{t("Positive:")} {t(expectation(u.key, drive, cls))}</span> : null}
              <div className="po-srv-foot">
                <span className="po-rev">
                  {rev != null ? <Switch on={rev === 1} label={t("Reverse {name}", { name: t(u.title) })} onChange={(on) => draft.set(`SERVO${o}_REVERSED`, on ? 1 : 0)} /> : null}
                  {t("Reverse")}
                </span>
                {u.key === "steering" ? (
                  <button
                    type="button"
                    className="frs-btn link"
                    disabled={pwm == null || !manual}
                    title={manual ? t("Sets SERVO{n}_TRIM to the live output, with the stick centred.", { n: o }) : t("Switch to MANUAL first: in other modes the output is not the stick.")}
                    onClick={() => pwm != null && draft.set(`SERVO${o}_TRIM`, pwm)}
                  >
                    {t("Trim from stick")}
                  </button>
                ) : null}
              </div>
            </div>
          );
        })}
      </div>

      <h4 className="sov-sect pas-sect"><span>{t("Limits and mix")}</span><span className="pas-src">MOT_*</span></h4>
      <div className="po-grid2">
        <div className="ms-card">
          <NumField draft={draft} name="MOT_THR_MIN" label="Lowest throttle that turns the motors" unit="%" />
          <NumField draft={draft} name="MOT_THR_MAX" label="Throttle limit" unit="%" />
          <NumField draft={draft} name="MOT_SLEWRATE" label="Throttle change limit, 0 for none" unit="%/s" width={80} />
          <NumField draft={draft} name="MOT_REV_DELAY" label="Pause before a motor reverses" unit="s" step={0.1} />
        </div>
        <div className="ms-card">
          {steered ? <NumField draft={draft} name="MOT_SPD_SCA_BASE" label="Less steering travel above" unit="m/s" step={0.5} /> : null}
          {steered ? <NumField draft={draft} name="MOT_VEC_ANGLEMAX" label="The motor turns with the steering, up to (0: it does not)" unit="°" /> : null}
          {sided || isOmni(drive) ? <NumField draft={draft} name="MOT_STR_THR_MIX" label="Steering over throttle when a motor is at its limit" step={0.05} /> : null}
          {sided ? <NumField draft={draft} name="MOT_THST_ASYM" label="Forward thrust over reverse thrust" step={0.1} /> : null}
          <NumField draft={draft} name="MOT_THST_EXPO" label="Thrust curve, 0 for linear" step={0.05} />
          {drive === "steer" ? <NumField draft={draft} name="TURN_RADIUS" label="Tightest turn radius" unit="m" step={0.1} /> : null}
        </div>
      </div>

      {drive === "sail" ? (
        <>
          <h4 className="sov-sect pas-sect"><span>{t("Sail")}</span><span className="pas-src">SAIL_*</span></h4>
          <div className="po-grid2">
            <div className="ms-card">
              <NumField draft={draft} name="SAIL_ANGLE_MIN" label="Sail closest to the centre line" unit="°" />
              <NumField draft={draft} name="SAIL_ANGLE_MAX" label="Sail furthest out" unit="°" />
              <NumField draft={draft} name="SAIL_ANGLE_IDEAL" label="Best sail angle to the wind" unit="°" />
            </div>
            <div className="ms-card">
              <NumField draft={draft} name="SAIL_HEEL_MAX" label="Most heel in automatic modes" unit="°" />
              <NumField draft={draft} name="SAIL_NO_GO_ANGLE" label="Closest course to the wind" unit="°" />
              <span className="ms-hint">{t("A sailboat needs a wind vane (WNDVN_TYPE) to arm.")}</span>
            </div>
          </div>
        </>
      ) : null}

      <h4 className="sov-sect pas-sect">
        <span>{t("Other outputs")}</span>
        <span className="pas-src">{t("the drive's outputs are above")}</span>
      </h4>
      <OutputsTable vehicle="rover" draft={draft} live={live} kind={(o, fn) => (placed.has(fn) && outOf(fn) === o ? "skip" : "row")} />

      <details className="ms-fold">
        <summary>{t("PWM ESC: calibrate once, wheels off the ground")}<span>{t("wiki steps · forward, neutral and reverse")}</span></summary>
        <p>{t("An ESC with reverse learns three points: full forward, neutral and full reverse. Lift the wheels and follow the steps for your ESC. Neutral must match SERVOn_TRIM, or the motors creep.")}</p>
      </details>

      {wizard ? <RoverMotorWizard onClose={() => setWizard(false)} /> : null}
      <StepFooter draft={draft} armed={armed} ok={sample.ok} guide={GUIDE} guideLabel="Rover: motor and servo configuration" rebootNames={pwmType ? REBOOT_OUTPUTS : REBOOT} />
    </div>
  );
}

type Answer = "ok" | "reversed";

/**
 * Runs each motor forward and turns the steering right, one at a time, and asks what happened. A wrong direction flips
 * SERVOn_REVERSED at once, then the same part is tested again. ArduPilot arms the vehicle for a rover motor test and
 * disarms it at the end.
 */
export function RoverMotorWizard({ onClose, fromAssistant }: { onClose: (report?: WizardClose) => void; fromAssistant?: boolean }) {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const linkArmed = useStorePicked((s) => !!s.armed);
  const said = useStorePicked((s) => s.texts?.[0] ?? "");
  const params = sample.params || {};
  const cls = roverClass(params) ?? "rover";
  const drive = roverDrive(params);
  const rows = usesNow(params, usesFor(drive, params)).filter((r) => r.out != null && TEST_SEQ[r.key] != null);
  const [phase, setPhase] = useState<"ready" | "test" | "done">("ready");
  const [safe, setSafe] = useState(false);
  const [at, setAt] = useState(0);
  const [pct, setPct] = useState(10);
  const [ran, setRan] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [answers, setAnswers] = useState<Record<string, Answer>>({});
  // The vehicle arms for its own test: that is not a pilot arming it.
  const [spinUntil, setSpinUntil] = useState(0);
  const [, tick] = useState(0);
  const spinning = Date.now() < spinUntil;
  const armed = linkArmed && Date.now() > spinUntil + 3000;
  const timer = useRef<number | null>(null);
  useEffect(() => () => { if (timer.current != null) window.clearTimeout(timer.current); }, []);

  const row: PlanRow | undefined = rows[Math.min(at, rows.length - 1)];
  const steering = row?.key === "steering";
  const power = steering ? STEER_PCT : pct;
  // Every output with this function: a test runs them all, so all of them are reversed.
  const outs = row ? outputFunctions(params).flatMap((fn, i) => (fn === row.fn ? [i + 1] : [])) : [];

  const leave = () => {
    if (spinning) motorStop();
    onClose({
      outcome: phase === "done" ? "completed" : "cancelled",
      measures: { drive, ...Object.fromEntries(rows.map((r) => [`${r.key}_output`, r.out])), ...Object.fromEntries(rows.map((r) => [`${r.key}_direction`, answers[r.key] ?? "not tested"])) },
    });
  };

  async function run() {
    if (!row || busy || spinning) return;
    setBusy(true);
    setError("");
    const message = await motorTest(TEST_SEQ[row.key], power, 1, SPIN_S);
    setBusy(false);
    if (message !== "Motor test started") {
      setError(message);
      return;
    }
    setRan(true);
    setSpinUntil(Date.now() + SPIN_S * 1000 + 200);
    if (timer.current != null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => tick((n) => n + 1), SPIN_S * 1000 + 250);
  }

  function next(answer: Answer) {
    if (!row) return;
    setAnswers((all) => ({ ...all, [row.key]: answer }));
    setRan(false);
    setError("");
    if (at + 1 >= rows.length) setPhase("done");
    else setAt(at + 1);
  }

  async function reverse() {
    if (!row || !outs.length) return;
    setBusy(true);
    setError("");
    for (const out of outs) {
      const name = `SERVO${out}_REVERSED`;
      const to = Math.round(pnum(params, name) ?? 0) === 1 ? 0 : 1;
      const err = await writeParam(name, to);
      if (err) {
        setBusy(false);
        setError(err);
        return;
      }
      noteUi([{ kind: "param", name, value: to, from: to ? 0 : 1 }]);
      addLog(t("{name} reversed: {param} {value}", { name: t(row.title), param: name, value: to }), "ok");
    }
    setBusy(false);
    setAnswers((all) => ({ ...all, [row.key]: "reversed" }));
    setRan(false);
  }

  const left = phase === "ready" ? (
    <div className="mw-safety">
      <Toggle on={safe} icon={Icon.propOff} label={t(cls === "boat" ? "Propellers clear" : "Wheels off the ground")} sub={t(cls === "boat" ? "Nothing near the propellers, the boat held" : "It must not drive off the bench")} onToggle={() => setSafe(!safe)} />
    </div>
  ) : (
    <div className="sw-art">
      <RoverArt kind={drive} cls={cls} rows={rows.map((r) => ({ ...r, changed: phase === "test" && r.key === row?.key }))} />
      <b>{phase === "test" && row ? `${t(row.title)} · ${outs.map((o) => `SERVO${o}`).join(", ")}` : ""}</b>
    </div>
  );
  let body;
  let footer;
  if (phase === "ready") {
    body = (
      <>
        <div className="mw-headline"><h3>{t("Check each motor's direction")}</h3><p>{t(cls === "boat" ? "Each motor runs for two seconds. Hold the boat, keep hands clear of the propellers." : "Each motor runs for two seconds. Put the vehicle on a stand so the wheels turn free.")}</p></div>
        <div className="mw-note">{t("ArduPilot arms the vehicle for each test and disarms it after, so the arming checks must pass.")}</div>
      </>
    );
    footer = (<><button type="button" className="mw-btn text" onClick={leave}>{t("Cancel")}</button><button type="button" className="mw-btn primary" disabled={!safe || !rows.length || !sample.ok || armed} onClick={() => setPhase("test")}><span>{t("Start")}</span>{Icon.chevR()}</button></>);
  } else if (phase === "test" && row && drive) {
    body = (
      <>
        <div className="mw-headline"><h3>{t(steering ? "Turn the steering right" : "Run {name}", { name: t(row.title) })}</h3><p>{t("It should do this:")} {t(expectation(row.key, drive, cls))}.</p></div>
        {steering ? null : (
          <label className="rvo-power">
            <span>{t("Throttle")}</span>
            <input type="range" min={5} max={25} value={pct} onChange={(e) => setPct(Number(e.target.value))} aria-label={t("Throttle")} />
            <b>{pct}%</b>
          </label>
        )}
        <button type="button" className="mw-btn primary" disabled={busy || armed || !sample.ok} onClick={() => (spinning ? (motorStop(), setSpinUntil(Date.now())) : void run())}>
          {spinning ? Icon.stop() : Icon.play()}<span>{spinning ? t("Stop") : t(ran ? "Again" : "Run")}</span>
        </button>
        {ran && !spinning ? <span className="mw-dim mw-sm">{t("Did it do that? If nothing moved, raise the throttle and run it again.")}</span> : null}
        {outs.length > 1 ? <span className="mw-dim mw-sm">{t("{list} run together and are reversed together. If only one of them goes the wrong way, reverse that one on the Motors & outputs step.", { list: outs.map((o) => `SERVO${o}`).join(", ") })}</span> : null}
        {answers[row.key] === "reversed" && !ran ? <div className="mw-note ok">{Icon.check("var(--ok)", 14)}<span>{t("Reversed on the board. Run it once more to see.")}</span></div> : null}
      </>
    );
    footer = (
      <>
        <button type="button" className="mw-btn text" disabled={busy || !ran || spinning} onClick={() => void reverse()}>{t("No, reverse it")}</button>
        <button type="button" className="mw-btn primary" disabled={busy || !ran || spinning} onClick={() => next(answers[row.key] ?? "ok")}><span>{t("Yes")}</span>{Icon.chevR()}</button>
      </>
    );
  } else {
    body = (
      <>
        <div className="mw-headline"><h3>{t("Directions checked")}</h3><p>{t("In MANUAL, push the throttle a little and steer: it must go where the sticks say.")}</p></div>
        <div className="mw-sums">
          {rows.map((r) => <div key={r.key} className="mw-sum"><span className="mw-dim mw-sm">{t(r.title)} · SERVO{r.out}</span><b>{t(answers[r.key] === "reversed" ? "Reversed" : "Correct")}</b></div>)}
        </div>
      </>
    );
    footer = (<><span /><button type="button" className="mw-btn primary" onClick={leave}>{t("Close")}</button></>);
  }
  return (
    <SensorWizard
      title={t("Motor directions")}
      fromAssistant={fromAssistant}
      steps={[t("Ready"), t("Test"), t("Result")]}
      step={phase === "ready" ? 0 : phase === "test" ? 1 : 2}
      left={left}
      body={<>{body}{error ? <div className="mw-note warn">{Icon.warn()}<span>{t(error)}{said ? ` ${said}` : ""}</span></div> : null}</>}
      footer={footer}
      blocker={phase === "done" ? null : !sample.ok ? "lost" : armed ? "armed" : null}
      busy={busy}
      onClose={leave}
    />
  );
}
