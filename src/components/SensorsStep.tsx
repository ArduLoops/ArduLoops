import "./SensorsStep.css";
import { useState } from "react";
import { FlowCheck } from "./FlowCheck";
import { WizardFrame } from "./WizardHost";
import { useT } from "../i18n/i18n";
import { useParamValues, type ParamValues } from "../lib/paramMeta";
import { useStorePicked, useVehicle } from "../mav/view";
import type { Sample } from "../mav/types";
import { sensorInventory, type Health, type SensorKind, type SensorRow } from "../lib/sensorInventory";
import type { Vehicle } from "../lib/vehicle";

type Values = ParamValues;

function liveNum(s: Sample, key: string): number | null {
  const v = s.live_nums?.[key];
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function pickRows(s: Sample, values: Values): SensorRow[] {
  if (!s.ok) return [];
  return sensorInventory(
    s.params || {},
    {
      present: liveNum(s, "SYS_STATUS.onboard_control_sensors_present"),
      enabled: liveNum(s, "SYS_STATUS.onboard_control_sensors_enabled"),
      health: liveNum(s, "SYS_STATUS.onboard_control_sensors_health"),
    },
    values,
    { fix: s.gps_fix ?? null, sats: s.gps_sats ?? null },
  );
}

const sameRows = (a: SensorRow[], b: SensorRow[]) => JSON.stringify(a) === JSON.stringify(b);

/** The sensor list for the rail label and the page: one copy of the reading. */
export function useSensorRows(): SensorRow[] {
  const vehicle = useVehicle();
  const values = useParamValues(vehicle);
  return useStorePicked((s) => pickRows(s, values), sameRows);
}

const KIND_ORDER: SensorKind[] = ["imu", "compass", "baro", "gps", "airspeed", "rangefinder", "flow", "proximity", "battery", "rpm", "ahrs", "viso"];

const KIND_LABEL: Record<SensorKind, string> = {
  imu: "IMU (accelerometer and gyro)",
  compass: "Compass",
  baro: "Barometer",
  gps: "GPS",
  airspeed: "Airspeed",
  rangefinder: "Rangefinder",
  flow: "Optical flow",
  proximity: "Proximity",
  battery: "Battery monitor",
  rpm: "RPM",
  ahrs: "External AHRS",
  viso: "Visual odometry",
};

/** The setup step that configures each kind, when there is one. */
const KIND_STEP: Partial<Record<SensorKind, string>> = { imu: "level", compass: "compass", battery: "battery", airspeed: "airspeed" };

const HEALTH_LABEL: Record<Exclude<Health, null>, string> = {
  ok: "Healthy",
  bad: "Not healthy",
  missing: "Not found",
  off: "Turned off",
};

/** Kinds every vehicle of this frame is expected to have; an empty one is named. */
const EXPECTED: Record<Vehicle, SensorKind[]> = {
  copter: ["imu", "compass", "baro", "gps", "battery"],
  plane: ["imu", "compass", "baro", "gps", "airspeed", "battery"],
  // A rover drives and holds its place without a barometer, but ArduPilot still expects the board's own.
  rover: ["imu", "compass", "baro", "gps", "battery"],
};

/** Expected kinds with no row at all: nothing found and nothing set. */
export function sensorsAbsent(rows: SensorRow[], frame: Vehicle): SensorKind[] {
  return EXPECTED[frame].filter((kind) => !rows.some((r) => r.kind === kind));
}

/** The sensor list as setup_status and vehicle_state give it to the assistant, in English. */
export function sensorsForAssistant(rows: SensorRow[], frame: Vehicle) {
  const fill = (text: string, vars?: Record<string, string | number>) => text.replace(/\{(\w+)\}/g, (_, k: string) => String(vars?.[k] ?? ""));
  return {
    rows: rows.map((r) => ({
      kind: r.kind,
      n: r.n,
      name: r.name,
      where: r.where || null,
      source: r.source,
      param: r.param,
      health: r.health ?? "unknown",
      notes: r.notes.map((note) => fill(note.text, note.vars)),
    })),
    absent: sensorsAbsent(rows, frame),
  };
}

export function sensorsAttention(rows: SensorRow[]): number {
  return rows.filter((r) => r.health === "bad" || r.health === "missing").length;
}

/**
 * Every sensor the board found when it started (its device ids) and every sensor the parameters ask for, with the
 * live health the vehicle reports for each kind.
 */
export function SensorsStep({ onOpen, steps }: { onOpen: (id: string) => void; steps: string[] }) {
  const t = useT();
  const vehicle = useVehicle();
  const rows = useSensorRows();
  const linked = useStorePicked((s) => !!s.ok);
  const [flowCheck, setFlowCheck] = useState(false);
  if (!linked) return <div className="frs-note info">{t("Connect a vehicle to see its hardware.")}</div>;

  const found = rows.filter((r) => r.source === "found").length;
  const set = rows.length - found;
  const missing = sensorsAbsent(rows, vehicle);
  const kinds = KIND_ORDER.filter((kind) => rows.some((r) => r.kind === kind));

  return (
    <div className="sns">
      <h4 className="sov-sect">{t("Sensors")}</h4>
      <p className="sns-lead">
        {t("{found} found by the board at start, {set} set in parameters.", { found, set })}{" "}
        <span>{t("Found: the firmware probed the bus and saved the chip's id. Set: a TYPE parameter tells the firmware to look for it.")}</span>
      </p>
      {missing.length ? (
        <div className="frs-note info">{t("None found or set: {list}.", { list: missing.map((kind) => t(KIND_LABEL[kind])).join(", ") })}</div>
      ) : null}
      {kinds.map((kind) => {
        const step = KIND_STEP[kind];
        return (
          <section className="sns-kind" key={kind}>
            <div className="sns-kind-head">
              <h5 className="sns-kind-title">{t(KIND_LABEL[kind])}</h5>
              {step && steps.includes(step) ? (
                <button type="button" className="sov-goto" onClick={() => onOpen(step)}>
                  {t("Set up")}
                  <svg className="sov-chev" viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3.5L10.5 8 6 12.5" /></svg>
                </button>
              ) : null}
              {kind === "flow" ? (
                <button type="button" className="sov-goto" onClick={() => setFlowCheck(true)}>
                  {t("Bench check")}
                  <svg className="sov-chev" viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3.5L10.5 8 6 12.5" /></svg>
                </button>
              ) : null}
            </div>
            <div className="sns-list">
              {rows.filter((r) => r.kind === kind).map((r) => (
                <div className={`sns-row ${r.health ?? ""}`} key={r.param}>
                  <span className="sns-n">{r.n}</span>
                  <span className="sns-copy">
                    <b>{r.name}</b>
                    <span>
                      {[r.where, ...r.notes.map((note) => t(note.text, note.vars))].filter(Boolean).join(" · ")}
                    </span>
                  </span>
                  <span className={`sns-src ${r.source}`} title={r.param}>{r.source === "found" ? t("found") : t("set")}</span>
                  {r.health ? <span className={`sns-health ${r.health}`}>{t(HEALTH_LABEL[r.health])}</span> : <span className="sns-health" />}
                </div>
              ))}
            </div>
          </section>
        );
      })}
      <p className="sns-foot">{t("Health is what the vehicle reports in SYS_STATUS, one flag per kind of sensor.")}</p>
      {flowCheck ? (
        <WizardFrame title={t("Optical flow check")} onClose={() => setFlowCheck(false)}>
          <FlowCheck onClose={() => setFlowCheck(false)} />
        </WizardFrame>
      ) : null}
    </div>
  );
}
