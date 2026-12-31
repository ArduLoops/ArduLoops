import "./FrameStep.css";
import "./PlaneAirframeStep.css";
import { useRef, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import { usesNow } from "../lib/outputPlan";
import { DRIVES_OF, ROVER_CLASSES, ROVER_CLASS_NAMES, driveFault, driveName, driveWrites, liveEscs, roverClass, roverDrive, usesFor, type RoverClass, type RoverDrive } from "../lib/roverDrive";
import { sitlModel } from "../lib/sitlModels";
import { addLog } from "../log";
import { noteUi, sameParam, send as sendCmd, writeParam } from "../mav/cmd";
import { isSitl } from "../mav/sim";
import { getSetupSnapshot, getSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { type WizardClose } from "../wizards/close";
import { editVehicle, useVehicleFacts } from "./ControllerBoard";
import { Icon, Toggle } from "./MotorSetup";
import { OUTPUTS, StepNum, pnum } from "./OutputSetup";
import { RoverArt, RoverMark } from "./RoverArt";
import { SensorWizard } from "./SensorWizard";

const GUIDE = "https://ardupilot.org/rover/docs/rover-motor-and-servo-configuration.html";
const CLASSES = Object.keys(ROVER_CLASSES) as RoverClass[];

const CLASS_DETAIL: Record<RoverClass, string> = { rover: "On wheels or tracks", boat: "On the water, with a motor or a sail", balancebot: "Stands on two wheels" };

function driveDetail(drive: RoverDrive, cls: RoverClass): string {
  if (drive === "steer") return cls === "boat" ? "A servo turns the rudder or the motor" : "A servo turns the front wheels";
  if (drive === "skid") return cls === "boat" ? "Turns by the difference of two motors" : "Turns by the difference of its two sides, wheels or tracks";
  if (drive === "sail") return "A rudder servo and a sail winch";
  if (drive === "omnix") return cls === "boat" ? "Four motors, moves sideways too" : "Four mecanum or omni wheels, moves sideways too";
  return "Moves sideways too";
}

/** "12/900" while the outputs are still arriving; an output not read yet is unknown, not free. */
function useDriveLoading(): string {
  return useStorePicked((s) => {
    if (!s.ok) return "";
    const params = s.params ?? {};
    const needed = ["FRAME_CLASS", "FRAME_TYPE", ...Array.from({ length: OUTPUTS }, (_, i) => `SERVO${i + 1}_FUNCTION`)];
    return needed.every((name) => name in params) ? "" : `${Object.keys(params).length}/${s.param_count ?? 0}`;
  });
}

/**
 * What the vehicle is and how it drives, in the common step layout: the saved one drawn on the left with each output,
 * and three jobs: 1 rover, boat or balance bot, 2 the drive, 3 the vehicle profile. The wizard writes FRAME_CLASS,
 * FRAME_TYPE, SAIL_ENABLE and the output functions.
 */
export function RoverFrameStep() {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const armed = useStorePicked((s) => !!s.armed);
  const loading = useDriveLoading();
  const facts = useVehicleFacts();
  const [wizard, setWizard] = useState<"class" | "drive" | null>(null);
  const params = sample.params || {};
  // The setup view can show a rover while the link is another vehicle: write only to a rover.
  const rover = sample.ok && sample.frame === "rover";
  const known = rover && !loading;
  const cls = known ? roverClass(params) : null;
  const drive = known ? roverDrive(params) : null;
  const fault = known ? driveFault(params) : null;
  const rows = usesNow(params, usesFor(drive, params));
  const ready = known && !armed;
  const sim = sitlModel("rover", useStorePicked((s) => s.sitl_model));
  // Rover's own output defaults, for a physics that lists only what it changes.
  const simParams = sim ? { SERVO1_FUNCTION: 26, SERVO3_FUNCTION: 70, ...sim.params } : null;
  const simOff = known && isSitl(params) && simParams != null && (roverDrive(simParams) !== drive || roverClass(simParams) !== cls);
  const shown = cls ?? "rover";

  return (
    <div className="frs">
      {!rover ? <div className="frs-note info">{t("Connect a rover to read its outputs.")}</div> : null}
      {loading && rover ? <div className="frs-note info">{t("Reading parameters from the board ({n}). The drive shows when they have all arrived.", { n: loading })}</div> : null}
      {simOff && sim ? <div className="frs-note warn">{t("SITL simulates {model}. The drive here follows FRAME_CLASS and SERVOn_FUNCTION, so it does not match the physics.", { model: t(sim.label) })}</div> : null}
      <div className="ms-top">
        <div className="ms-art fs-art">
          <RoverArt kind={drive} cls={shown} rows={rows} />
          <span>{drive ? `${t(ROVER_CLASS_NAMES[shown])} · ${t(driveName(drive, shown))}` : ""}</span>
        </div>
        <div className="ms-cards">
          <div className="ms-card">
            <div className="ms-card-head"><b>{t("Vehicle")}</b><span className="ms-fix">{t("Omni wheels and a sail need a reboot")}</span></div>
            <div className="ms-wstep">
              <StepNum n={1} state={cls ? "done" : "todo"} />
              <span className="ms-wstep-copy"><b>{t("What it is")}</b><span>{cls ? `${t(ROVER_CLASS_NAMES[cls])} · FRAME_CLASS ${ROVER_CLASSES[cls]}` : t("Rover, boat or balance bot")}</span></span>
              <button type="button" className={`frs-btn ${known && !cls ? "primary sm" : "quiet"}`} disabled={!ready} onClick={() => setWizard("class")}>{t(known && !cls ? "Pick" : "Change")}</button>
            </div>
            <div className="ms-wstep">
              <StepNum n={2} state={!known || !drive ? "todo" : fault ? "warn" : "done"} />
              <span className="ms-wstep-copy"><b>{t("Drive")}</b><span>{!known ? t("How it steers and what drives it")
                : fault ? t(fault.text, fault.vars)
                  : drive ? `${t(driveName(drive, shown))} · ${rows.map((r) => `${t(r.title)} SERVO${r.out}`).join(", ")}` : ""}</span></span>
              <button type="button" className={`frs-btn ${known && !drive ? "primary sm" : "quiet"}`} disabled={!ready} onClick={() => setWizard(cls ? "drive" : "class")}>{t(known && !drive ? "Pick" : "Change")}</button>
            </div>
            <div className="ms-wstep">
              <StepNum n={3} state={facts.profiled ? "done" : "todo"} />
              <span className="ms-wstep-copy"><b>{t("Vehicle profile")}</b><span>{facts.chips.length ? facts.chips.join(" · ") : t("Size, cells, weight and motors")}</span></span>
              <button type="button" className={`frs-btn ${facts.profiled ? "quiet" : "primary sm"}`} disabled={!facts.canEdit} onClick={() => editVehicle("profile")}>{t(facts.profiled ? "Edit" : "Add")}</button>
            </div>
            <span className="ms-hint">{drive === "other" ? t("These outputs are not one of the drives here. Set each output on the Motors & outputs step.") : t("A new drive means each motor's direction must be checked again on the Motors & outputs step.")}</span>
          </div>
        </div>
      </div>
      {armed ? <div className="frs-note info">{t("Disarm to change the drive.")}</div> : null}
      <div className="frs-foot">
        <a href={GUIDE} target="_blank" rel="noreferrer">{t("Rover: motor and servo configuration")} ↗</a>
      </div>
      {wizard ? <RoverFrameWizard start={wizard} onClose={() => setWizard(null)} /> : null}
    </div>
  );
}

/**
 * Pick what it is, then the drive, then write: functions already on an output stay, the outputs of the old drive go to
 * the new one, leftovers are freed. FRAME_TYPE and SAIL_ENABLE are read at boot, so a change of either ends in a reboot.
 */
export function RoverFrameWizard({ start, onClose, fromAssistant }: { start: "class" | "drive"; onClose: (report?: WizardClose) => void; fromAssistant?: boolean }) {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const armed = useStorePicked((s) => !!s.armed);
  const loading = useDriveLoading();
  const params = sample.params || {};
  const savedCls = roverClass(params);
  const saved = roverDrive(params);
  const [clsPick, setCls] = useState<RoverClass | null>(null);
  const [drivePick, setDrive] = useState<RoverDrive | null>(null);
  const [phase, setPhase] = useState<"class" | "drive" | "write">(start === "drive" && savedCls ? "drive" : "class");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const cls = clsPick ?? savedCls;
  const drives = cls ? DRIVES_OF[cls] : [];
  const wanted = drivePick ?? (saved !== "other" ? saved : null);
  // A drive the new class cannot have is not kept; a class with one drive has it picked.
  const drive = wanted && drives.includes(wanted) ? wanted : drives.length === 1 ? drives[0] : null;
  const next = cls && drive ? driveWrites(params, cls, drive) : null;
  const writes = next?.writes ?? [];
  const blocked = !!next?.plan.missing.length;
  const escs = next ? liveEscs(next.plan) : [];
  // The outputs whose ESC the user says is unplugged: another drive asks again.
  const [unplugged, setUnplugged] = useState("");
  const wired = escs.length > 0 && unplugged !== escs.join();
  // A write that failed halfway leaves the rest for a second try; what it wrote still needs its reboot.
  const owesReboot = useRef(false);
  const shown = cls ?? "rover";
  const kind = drive ?? (clsPick == null ? saved : null);

  const close = (written = false, rebooted = false) => onClose({
    outcome: written ? "completed" : "cancelled",
    measures: { vehicle_class: written ? cls : savedCls, drive: written ? drive : saved, FRAME_CLASS: written && cls ? ROVER_CLASSES[cls] : pnum(params, "FRAME_CLASS"), written: written ? 1 : 0, rebooted: rebooted ? 1 : 0 },
  });

  async function save() {
    if (!next) return;
    setBusy(true);
    setError("");
    try {
      const live = getSnapshot().params;
      const reboot = next.reboot || owesReboot.current;
      owesReboot.current = reboot;
      for (const [name, value] of writes) {
        const from = live[name];
        if (typeof from === "number" && sameParam(from, value)) continue;
        const err = await writeParam(name, value);
        if (err) {
          setError(err);
          addLog(t(err), "bad");
          return;
        }
        noteUi([{ kind: "param", name, value, from: typeof from === "number" ? from : null }]);
      }
      addLog(t(reboot ? "Saved. Rebooting the board to apply the drive." : "Saved. Check each motor's direction on the Motors & outputs step."), "ok");
      if (reboot) sendCmd({ op: "reboot" });
      close(true, reboot);
    } finally {
      setBusy(false);
    }
  }

  const left = (
    <div className="sw-art">
      <RoverArt kind={kind} cls={shown} rows={next ? next.plan.rows : usesNow(params, usesFor(kind, params))} />
      <b>{kind ? `${t(ROVER_CLASS_NAMES[shown])} · ${t(driveName(kind, shown))}` : t(ROVER_CLASS_NAMES[shown])}</b>
    </div>
  );
  let body;
  let footer;
  if (phase === "class") {
    body = (
      <>
        <div className="mw-headline"><h3>{t("What is it?")}</h3><p>{t("ArduPilot drives all three with the Rover firmware. A boat holds its place by moving, a balance bot by its two wheels.")}</p></div>
        {loading ? <div className="mw-note">{t("Reading parameters from the board ({n}). The drive shows when they have all arrived.", { n: loading })}</div> : null}
        <div className="pas-cards" role="listbox" aria-label={t("What it is")}>
          {CLASSES.map((c) => (
            <button key={c} type="button" role="option" aria-selected={cls === c} className={`pas-card${cls === c ? " on" : ""}`} disabled={!!loading} onClick={() => { setError(""); setCls(c); }}>
              <RoverMark kind={c === "balancebot" ? "skid" : "steer"} cls={c} />
              <b>{t(ROVER_CLASS_NAMES[c])}</b>
              <span>{t(CLASS_DETAIL[c])}</span>
            </button>
          ))}
        </div>
      </>
    );
    footer = (
      <>
        <button type="button" className="mw-btn text" onClick={() => close()}>{t("Cancel")}</button>
        <button type="button" className="mw-btn primary" disabled={!cls || !!loading} onClick={() => setPhase("drive")}><span>{t("Next")}</span>{Icon.chevR()}</button>
      </>
    );
  } else if (phase === "drive") {
    body = (
      <>
        <div className="mw-headline"><h3>{t("How does it steer?")}</h3><p>{t("The outputs follow the drive.")}</p></div>
        <div className="pas-cards" role="listbox" aria-label={t("Drive")}>
          {drives.map((d) => (
            <button key={d} type="button" role="option" aria-selected={drive === d} className={`pas-card${drive === d ? " on" : ""}`} onClick={() => { setError(""); setDrive(d); }}>
              <RoverMark kind={d} cls={shown} />
              <b>{t(driveName(d, shown))}</b>
              <span>{t(driveDetail(d, shown))}</span>
            </button>
          ))}
        </div>
        <span className="mw-dim mw-sm">{t("Another mix is set output by output on the Motors & outputs step.")}</span>
      </>
    );
    footer = (
      <>
        <button type="button" className="mw-btn text" onClick={() => setPhase("class")}>{t("Back")}</button>
        <button type="button" className="mw-btn primary" disabled={!drive} onClick={() => setPhase("write")}><span>{t("Next")}</span>{Icon.chevR()}</button>
      </>
    );
  } else {
    const frame = writes.filter(([name]) => !name.startsWith("SERVO"));
    const rows = next?.plan.rows ?? [];
    body = (
      <>
        <div className="mw-headline">
          <h3>{writes.length ? t("Write these changes?") : t("This is the drive already set")}</h3>
          <p>{t(!writes.length ? "Nothing to change." : next?.reboot ? "Save & reboot writes them and restarts the board. Then check each motor's direction on the Motors & outputs step." : "Write saves them. Then check each motor's direction on the Motors & outputs step.")}</p>
        </div>
        <div className="pas-omap">
          {[...rows].sort((a, b) => (a.out ?? 99) - (b.out ?? 99)).map((row) => (
            <div key={row.key} className={`pas-orow${row.changed ? " changed" : ""}${row.out == null ? " missing" : ""}`}>
              <span className="pas-out">{row.out != null ? `SERVO${row.out}` : "—"}</span>
              <b>{t(row.title)}</b>
              <span className="pas-fn">{row.changed && row.from != null ? `${row.from} → ` : ""}{row.fn}</span>
              <span className="pas-ok" aria-hidden="true">{row.out == null ? "!" : row.changed ? "•" : "✓"}</span>
            </div>
          ))}
          {next?.plan.cleared.length ? (
            <div className="pas-orow changed">
              <span className="pas-out">{next.plan.cleared.map((o) => `SERVO${o}`).join(", ")}</span>
              <b>{t("Freed")}</b>
              <span className="pas-fn">→ 0</span>
              <span className="pas-ok" aria-hidden="true">•</span>
            </div>
          ) : null}
        </div>
        {frame.length ? (
          <div className="mw-sums">
            {frame.map(([name, to]) => <div key={name} className="mw-sum"><span className="mw-dim mw-sm">{name}</span><b>{`${pnum(params, name) ?? "—"} → ${to}`}</b></div>)}
          </div>
        ) : null}
        {escs.length ? (
          <>
            <div className="mw-note warn">{Icon.warn()}<span>{t("{list} drove a motor. Steering and a sail move while the vehicle is disarmed, so an ESC still wired there can start its motor.", { list: escs.map((o) => `SERVO${o}`).join(", ") })}</span></div>
            <Toggle on={!wired} icon={Icon.propOff} label={t("No ESC on {list}", { list: escs.map((o) => `SERVO${o}`).join(", ") })} sub={t("Unplugged, or its battery is off")} onToggle={() => setUnplugged(wired ? escs.join() : "")} />
          </>
        ) : null}
        {blocked && next ? <div className="mw-note warn">{Icon.warn()}<span>{t("No free output for: {list}.", { list: next.plan.missing.map((m) => t(m.title)).join(", ") })}</span></div> : null}
      </>
    );
    footer = (
      <>
        <button type="button" className="mw-btn text" onClick={() => setPhase("drive")}>{t("Back")}</button>
        {writes.length ? (
          <button type="button" className={`mw-btn ${next?.reboot ? "warn-solid" : "primary"}`} disabled={busy || blocked || wired || !sample.ok || sample.frame !== "rover" || armed} onClick={() => void save()}>
            {next?.reboot ? Icon.power() : null}<span>{busy ? t("Writing…") : next?.reboot ? t("Save & reboot") : t("Write")}</span>
          </button>
        ) : <button type="button" className="mw-btn primary" onClick={() => close()}>{t("Close")}</button>}
      </>
    );
  }
  return (
    <SensorWizard
      title={t("Vehicle and drive")}
      fromAssistant={fromAssistant}
      steps={[t("Vehicle"), t("Drive"), t("Write")]}
      step={phase === "class" ? 0 : phase === "drive" ? 1 : 2}
      left={left}
      body={<>{body}{error ? <div className="mw-note warn">{Icon.warn()}<span>{t(error)}</span></div> : null}</>}
      footer={footer}
      blocker={sample.ok && sample.frame === "rover" ? (armed ? "armed" : null) : "lost"}
      busy={busy}
      onClose={() => close()}
    />
  );
}
