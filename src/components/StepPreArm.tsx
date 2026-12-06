import "./StepPreArm.css";
import { useEffect, useState } from "react";
import { useT } from "../i18n/i18n";
import { addLog } from "../log";
import { prearmStep } from "../lib/setupSteps";
import { FIX } from "../i18n/starters";
import { PREARM_FRESH_S } from "../lib/vehicleHeader";
import { send } from "../mav/cmd";
import { useStorePicked } from "../mav/view";
import { FixButton } from "./HardwareSetup";

/**
 * A PreArm line a reboot clears, and why. `Battery N unhealthy` with nothing after it is AP_BattMonitor's check that
 * the battery type set now is the type started at boot (or that a driver started at all).
 */
export function rebootReason(line: string): { param: string } | null {
  const battery = /^PreArm: Battery (\d+) unhealthy$/.exec(line.trim());
  if (!battery) return null;
  const n = Number(battery[1]);
  return { param: n <= 1 ? "BATT_MONITOR" : `BATT${n}_MONITOR` };
}

/** The vehicle's own PreArm lines that this step fixes, as ArduPilot sent them, each with Fix. */
export function StepPreArm({ step }: { step: string }) {
  const t = useT();
  const lines = useStorePicked(
    (s) => {
      if (!s.ok || s.armed) return [];
      const now = s.heartbeat_at ?? 0;
      return (s.prearm ?? []).filter((line) => now - line.at <= PREARM_FRESH_S && prearmStep(line.text) === step).map((line) => line.text);
    },
    (a, b) => a.length === b.length && a.every((line, i) => line === b[i]),
  );
  return (
    <>
      {lines.map((line) => {
        const reboot = rebootReason(line);
        return (
          <div key={line} className={`frs-note err sst-prearm${reboot ? " has-why" : ""}`}>
            <span className="sst-prearm-line">{line}</span>
            {reboot ? <RebootButton /> : null}
            <FixButton small text={t(FIX.line.text, { line })} focus={line.slice(0, 32)} />
            {reboot ? (
              <span className="sst-prearm-why">
                {t("{param} differs from the battery type the board started at boot. It takes effect after a reboot.", { param: reboot.param })}
              </span>
            ) : null}
          </div>
        );
      })}
    </>
  );
}

/** Reboot on a second click within 4 s, as in the vehicle header. */
function RebootButton() {
  const t = useT();
  const rebooting = useStorePicked((s) => !!s.rebooting);
  const [confirm, setConfirm] = useState(false);
  useEffect(() => {
    if (!confirm) return;
    const timer = window.setTimeout(() => setConfirm(false), 4000);
    return () => window.clearTimeout(timer);
  }, [confirm]);
  function click() {
    if (!confirm) {
      setConfirm(true);
      return;
    }
    setConfirm(false);
    send({ op: "reboot" });
    addLog(t("Reboot requested"), "cmd");
  }
  return (
    <button type="button" className={`setup-fix sm sst-reboot${confirm ? " confirm" : ""}`} disabled={rebooting} onClick={click}>
      {rebooting ? t("Rebooting…") : confirm ? t("Click again to reboot") : t("Reboot")}
    </button>
  );
}
