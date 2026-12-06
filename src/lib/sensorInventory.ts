import { describeDevice } from "./sensorIds";

/**
 * Every sensor the board knows about, from two places:
 * - found: the firmware probed the bus at start and wrote the chip's device id (INS_ACC_ID, COMPASS_DEV_ID, BARO1_DEVID);
 * - set: a TYPE parameter names a sensor the firmware should look for (GPS1_TYPE, RNGFND1_TYPE, BATT_MONITOR, …).
 * Live health comes from SYS_STATUS: present, enabled and healthy bits per sensor kind.
 */

export type SensorKind = "imu" | "compass" | "baro" | "airspeed" | "gps" | "rangefinder" | "flow" | "proximity" | "battery" | "rpm" | "ahrs" | "viso";
/** ok and bad from SYS_STATUS; missing: set in parameters but the board does not report it; off: turned off in parameters. */
export type Health = "ok" | "bad" | "missing" | "off" | null;

export type SensorRow = {
  kind: SensorKind;
  /** Instance number, from 1. */
  n: number;
  /** Chip or driver name. */
  name: string;
  /** Bus and address, or the serial port. */
  where: string;
  source: "found" | "set";
  /** The parameter the row was read from. */
  param: string;
  health: Health;
  /** Extra facts: "gyro on another chip", "3D fix · 14 satellites". English, for t(). */
  notes: { text: string; vars?: Record<string, string | number> }[];
};

/** MAV_SYS_STATUS_SENSOR bits ArduPilot sets for each kind. */
const BIT: Partial<Record<SensorKind, number>> = {
  imu: 1 | 2,
  compass: 4,
  baro: 8,
  airspeed: 16,
  gps: 32,
  flow: 64,
  rangefinder: 256,
  battery: 1 << 25,
  proximity: 1 << 26,
};

export type SysStatus = { present: number | null; enabled: number | null; health: number | null };

function healthOf(kind: SensorKind, sys: SysStatus): Health {
  const bit = BIT[kind];
  if (bit == null || sys.present == null || sys.health == null) return null;
  if ((sys.present & bit) !== bit) return "missing";
  if (sys.enabled != null && (sys.enabled & bit) !== bit) return "off";
  return (sys.health & bit) === bit ? "ok" : "bad";
}

const FIX = ["No GPS", "No fix", "2D fix", "3D fix", "DGPS", "RTK float", "RTK fixed"];

type Values = Record<string, Record<string, string> | undefined>;

export function sensorInventory(
  params: Record<string, number>,
  sys: SysStatus,
  /** Named values of the TYPE parameters, from ArduPilot's parameter metadata. */
  values: Values,
  gps: { fix: number | null; sats: number | null },
): SensorRow[] {
  const num = (name: string): number | null => (typeof params[name] === "number" && Number.isFinite(params[name]) ? params[name] : null);
  const rows: SensorRow[] = [];
  // Instances share one list: RNGFND3_TYPE reads RNGFND1_TYPE's, BATT2_MONITOR and ARSPD2_TYPE read the unnumbered one.
  const typeName = (param: string, v: number) =>
    [param, param.replace(/\d+(?=_)/, "1"), param.replace(/^(BATT|ARSPD)\d+_/, "$1_")].map((p) => values[p]?.[String(v)]).find(Boolean) ?? `${param} = ${v}`;

  // IMUs: accelerometer and gyro ids; the same id is one chip.
  const insId = (n: number, what: "ACC" | "GYR") => (n === 1 ? `INS_${what}_ID` : n <= 3 ? `INS_${what}${n}_ID` : `INS${n}_${what}_ID`);
  for (let n = 1; n <= 5; n++) {
    const acc = num(insId(n, "ACC"));
    const gyr = num(insId(n, "GYR"));
    const dev = describeDevice(acc, "imu") ?? describeDevice(gyr, "imu");
    if (!dev) continue;
    const notes: SensorRow["notes"] = [];
    const gdev = describeDevice(gyr, "imu");
    if (acc && gyr && acc !== gyr && gdev && (gdev.name !== dev.name || gdev.where !== dev.where)) notes.push({ text: "gyro: {name} · {where}", vars: { name: gdev.name, where: gdev.where } });
    else if (!acc) notes.push({ text: "gyro only" });
    else if (!gyr) notes.push({ text: "accelerometer only" });
    const use = num(n === 1 ? "INS_USE" : n <= 3 ? `INS_USE${n}` : `INS${n}_USE`);
    rows.push({ kind: "imu", n, name: dev.name, where: dev.where, source: "found", param: insId(n, acc ? "ACC" : "GYR"), health: use === 0 ? "off" : healthOf("imu", sys), notes });
  }

  // Compasses: slots 1–3 are used; 4–8 list other compasses the board saw.
  const compassOn = num("COMPASS_ENABLE") !== 0;
  for (let n = 1; n <= 8; n++) {
    const param = n === 1 ? "COMPASS_DEV_ID" : `COMPASS_DEV_ID${n}`;
    const dev = describeDevice(num(param), "compass");
    if (!dev) continue;
    const use = n <= 3 ? num(n === 1 ? "COMPASS_USE" : `COMPASS_USE${n}`) : null;
    const notes: SensorRow["notes"] = [];
    if (n > 3) notes.push({ text: "seen, not in the three used slots" });
    else if (num(n === 1 ? "COMPASS_EXTERNAL" : `COMPASS_EXTERN${n}`)) notes.push({ text: "external" });
    const off = !compassOn || use === 0 || n > 3;
    rows.push({ kind: "compass", n, name: dev.name, where: dev.where, source: "found", param, health: off ? "off" : healthOf("compass", sys), notes });
  }

  for (let n = 1; n <= 3; n++) {
    const param = `BARO${n}_DEVID`;
    const dev = describeDevice(num(param), "baro");
    if (dev) rows.push({ kind: "baro", n, name: dev.name, where: dev.where, source: "found", param, health: healthOf("baro", sys), notes: [] });
  }

  // GPS: the n-th serial port set to GPS (protocol 5) feeds the n-th receiver.
  const gpsPorts = Array.from({ length: 10 }, (_, i) => i).filter((i) => num(`SERIAL${i}_PROTOCOL`) === 5);
  for (let n = 1; n <= 2; n++) {
    const param = num(`GPS${n}_TYPE`) != null ? `GPS${n}_TYPE` : n === 1 ? "GPS_TYPE" : "GPS_TYPE2";
    const v = num(param);
    if (!v) continue;
    const can = v === 9 || v === 22;
    const where = can ? "DroneCAN" : gpsPorts[n - 1] != null ? `SERIAL${gpsPorts[n - 1]}` : "";
    const notes: SensorRow["notes"] = [];
    if (!can && gpsPorts[n - 1] == null) notes.push({ text: "no serial port is set to GPS" });
    if (n === 1 && gps.fix != null) notes.push({ text: FIX[gps.fix] ?? "No fix" }, { text: "{sats} satellites", vars: { sats: gps.sats ?? 0 } });
    rows.push({ kind: "gps", n, name: typeName(param, v), where, source: "set", param, health: n === 1 ? healthOf("gps", sys) : null, notes });
  }

  for (let n = 1; n <= 2; n++) {
    const pre = n === 1 ? "ARSPD" : "ARSPD2";
    const v = num(`${pre}_TYPE`);
    if (!v) continue;
    const dev = describeDevice(num(`${pre}_DEVID`), "airspeed");
    rows.push({ kind: "airspeed", n, name: typeName(`${pre}_TYPE`, v), where: dev?.where ?? "", source: "set", param: `${pre}_TYPE`, health: num("ARSPD_USE") === 0 && n === 1 ? "off" : healthOf("airspeed", sys), notes: [] });
  }

  const typed = (kind: SensorKind, params: string[]) => {
    params.forEach((param, i) => {
      const v = num(param);
      if (v) rows.push({ kind, n: i + 1, name: typeName(param, v), where: "", source: "set", param, health: healthOf(kind, sys), notes: [] });
    });
  };
  typed("rangefinder", Array.from({ length: 9 }, (_, i) => `RNGFND${i + 1}_TYPE`));
  typed("flow", ["FLOW_TYPE"]);
  typed("proximity", Array.from({ length: 5 }, (_, i) => `PRX${i + 1}_TYPE`));
  typed("battery", ["BATT_MONITOR", ...Array.from({ length: 8 }, (_, i) => `BATT${i + 2}_MONITOR`)]);
  typed("rpm", ["RPM1_TYPE", "RPM2_TYPE"]);
  typed("ahrs", ["EAHRS_TYPE"]);
  typed("viso", ["VISO_TYPE"]);
  return rows;
}
