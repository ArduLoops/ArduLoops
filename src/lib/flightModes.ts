import { useEffect, useMemo, useState } from "react";
import { APP_HTTP } from "../mav/link";
import { outputFunctions } from "./outputPlan";
import type { Vehicle } from "./vehicle";

/**
 * ArduPilot's modes by number (ArduCopter/mode.h, ArduPlane/mode.h, Rover/mode.h), and what each needs to work: nothing beyond the IMU, a position (GPS, or
 * optical flow for local position), GPS itself, or optical flow; on a rover also a speed (GPS or wheel encoders). The six switch positions follow
 * ArduPilot's PWM bands.
 */
export type Needs = "none" | "position" | "gps" | "flow" | "speed";
export type Mode = { n: number; name: string; needs: Needs };

export const COPTER_MODES: Mode[] = [
  { n: 0, name: "Stabilize", needs: "none" }, { n: 1, name: "Acro", needs: "none" }, { n: 2, name: "AltHold", needs: "none" },
  { n: 3, name: "Auto", needs: "gps" }, { n: 4, name: "Guided", needs: "gps" }, { n: 5, name: "Loiter", needs: "position" },
  { n: 6, name: "RTL", needs: "gps" }, { n: 7, name: "Circle", needs: "position" }, { n: 9, name: "Land", needs: "none" },
  { n: 11, name: "Drift", needs: "position" }, { n: 13, name: "Sport", needs: "none" }, { n: 14, name: "Flip", needs: "none" },
  { n: 15, name: "AutoTune", needs: "none" }, { n: 16, name: "PosHold", needs: "position" }, { n: 17, name: "Brake", needs: "position" },
  { n: 18, name: "Throw", needs: "position" }, { n: 20, name: "GuidedNoGPS", needs: "none" }, { n: 21, name: "SmartRTL", needs: "gps" },
  { n: 22, name: "FlowHold", needs: "flow" }, { n: 23, name: "Follow", needs: "gps" }, { n: 24, name: "ZigZag", needs: "position" },
  { n: 25, name: "SystemID", needs: "none" }, { n: 26, name: "AutoRotate", needs: "none" }, { n: 28, name: "Turtle", needs: "none" },
];

export const PLANE_MODES: Mode[] = [
  { n: 0, name: "Manual", needs: "none" }, { n: 1, name: "Circle", needs: "none" }, { n: 2, name: "Stabilize", needs: "none" },
  { n: 3, name: "Training", needs: "none" }, { n: 4, name: "Acro", needs: "none" }, { n: 5, name: "FBWA", needs: "none" },
  { n: 6, name: "FBWB", needs: "none" }, { n: 7, name: "Cruise", needs: "gps" }, { n: 8, name: "AutoTune", needs: "none" },
  { n: 10, name: "Auto", needs: "gps" }, { n: 11, name: "RTL", needs: "gps" }, { n: 12, name: "Loiter", needs: "gps" },
  { n: 13, name: "Takeoff", needs: "gps" }, { n: 15, name: "Guided", needs: "gps" }, { n: 17, name: "QStabilize", needs: "none" },
  { n: 18, name: "QHover", needs: "none" }, { n: 19, name: "QLoiter", needs: "position" }, { n: 20, name: "QLand", needs: "none" },
  { n: 21, name: "QRTL", needs: "gps" }, { n: 22, name: "QAutoTune", needs: "none" }, { n: 23, name: "QAcro", needs: "none" },
  { n: 24, name: "Thermal", needs: "gps" }, { n: 26, name: "AutoLand", needs: "gps" },
];

/** `Mode::requires_position` and `requires_velocity` of Rover/mode.h. Acro asks for a speed unless the rover steers by its two sides. */
export const ROVER_MODES: Mode[] = [
  { n: 0, name: "Manual", needs: "none" }, { n: 1, name: "Acro", needs: "speed" }, { n: 3, name: "Steering", needs: "speed" },
  { n: 4, name: "Hold", needs: "none" }, { n: 5, name: "Loiter", needs: "position" }, { n: 6, name: "Follow", needs: "gps" },
  { n: 7, name: "Simple", needs: "position" }, { n: 8, name: "Dock", needs: "position" }, { n: 9, name: "Circle", needs: "position" },
  { n: 10, name: "Auto", needs: "gps" }, { n: 11, name: "RTL", needs: "gps" }, { n: 12, name: "SmartRTL", needs: "gps" },
  { n: 15, name: "Guided", needs: "position" },
];

const MODES: Record<Vehicle, Mode[]> = { copter: COPTER_MODES, plane: PLANE_MODES, rover: ROVER_MODES };

export function modesFor(vehicle: Vehicle): Mode[] {
  return MODES[vehicle];
}

/** The parameter of a switch position, 1 to 6: Rover has its own names for the same six. */
export function modeParam(vehicle: Vehicle, position: number): string {
  return vehicle === "rover" ? `MODE${position}` : `FLTMODE${position}`;
}

/** The parameter with the mode channel, and the channel ArduPilot starts with. */
export function modeChannel(vehicle: Vehicle): { param: string; def: number } {
  return { param: vehicle === "rover" ? "MODE_CH" : "FLTMODE_CH", def: vehicle === "copter" ? 5 : 8 };
}

/** The first position's named values from ArduPilot's parameter metadata, per vehicle, fetched once. */
const fromMeta: Partial<Record<Vehicle, Promise<Record<string, string> | null>>> = {};

function metaModes(vehicle: Vehicle): Promise<Record<string, string> | null> {
  fromMeta[vehicle] ??= fetch(`${APP_HTTP}/param-meta?vehicle=${vehicle}`)
    .then((response) => (response.ok ? response.json() : null))
    .then((body: { params?: Record<string, { values?: Record<string, string> }> } | null) => body?.params?.[modeParam(vehicle, 1)]?.values ?? null)
    .catch(() => null);
  return fromMeta[vehicle]!;
}

/** The modes ArduPilot documents for this vehicle (every number in FLTMODE1's or MODE1's list), with what each
 * needs from the table above; a mode the table does not know needs nothing it can name. Until the
 * metadata arrives, or without it, the table. */
export function mergeModes(vehicle: Vehicle, values: Record<string, string> | null): Mode[] {
  const table = modesFor(vehicle);
  if (!values) return table;
  const rows = Object.entries(values)
    .map(([code, label]) => ({ n: Number(code), label }))
    .filter((row) => Number.isInteger(row.n) && row.n >= 0)
    .sort((a, b) => a.n - b.n);
  if (!rows.length) return table;
  return rows.map(({ n, label }) => table.find((m) => m.n === n) ?? { n, name: label, needs: "none" as Needs });
}

export function useModes(vehicle: Vehicle): Mode[] {
  const [values, setValues] = useState<Record<string, string> | null>(null);
  useEffect(() => {
    let live = true;
    void metaModes(vehicle).then((v) => { if (live) setValues(v); });
    return () => { live = false; };
  }, [vehicle]);
  return useMemo(() => mergeModes(vehicle, values), [vehicle, values]);
}

/** ArduPilot's six switch positions: below 1231, 1231–1360, 1361–1490, 1491–1620, 1621–1749, 1750 and above. */
export const SLOT_BANDS: [number, number][] = [[900, 1230], [1231, 1360], [1361, 1490], [1491, 1620], [1621, 1749], [1750, 2100]];

export function modeSlot(pwm: number): number | null {
  if (pwm < 800 || pwm > 2200) return null;
  const i = SLOT_BANDS.findIndex(([, hi]) => pwm <= hi);
  return i < 0 ? 5 : i;
}

export type Sources = { gps: boolean; flow: boolean; wheels: boolean };

/** What this vehicle can give a mode: GPS from a GPS type; flow and wheel encoders when the EKF takes velocity from them. */
export function sources(params: Record<string, number> | undefined): Sources {
  const n = (k: string) => params?.[k];
  const gpsType = n("GPS1_TYPE") ?? n("GPS_TYPE") ?? 0;
  const flow = (n("FLOW_TYPE") ?? 0) > 0 && (n("EK3_SRC1_VELXY") === 5 || n("EK3_SRC1_POSXY") === 5);
  return { gps: gpsType > 0, flow, wheels: (n("WENC_TYPE") ?? 0) > 0 && n("EK3_SRC1_VELXY") === 7 };
}

/** The modes with what they need on this vehicle: Acro of a rover that steers by its sides asks for no speed (ModeAcro::requires_velocity). */
export function modesOn(vehicle: Vehicle, list: Mode[], params: Record<string, number> | undefined): Mode[] {
  if (vehicle !== "rover" || !params) return list;
  const fns = outputFunctions(params);
  const sides = (fns.includes(73) && fns.includes(74)) || (params.FRAME_TYPE ?? 0) > 0;
  return sides ? list.map((m) => (m.n === 1 ? { ...m, needs: "none" } : m)) : list;
}

export function canFly(mode: Mode | undefined, src: Sources): boolean {
  if (!mode) return true;
  if (mode.needs === "none") return true;
  if (mode.needs === "gps") return src.gps;
  if (mode.needs === "flow") return src.flow;
  if (mode.needs === "speed") return src.gps || src.flow || src.wheels;
  return src.gps || src.flow || src.wheels;
}

export const NEEDS_TEXT: Record<Needs, string> = { none: "no GPS needed", position: "needs GPS or flow", gps: "needs GPS", flow: "needs optical flow", speed: "needs GPS or wheel encoders" };
