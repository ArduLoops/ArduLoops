// Every command ArduPilot stores in a mission, with the params it keeps for each.
// The table is missionCommands.json, which the bridge and the assistant's tools read too.

import data from "./missionCommands.json";
import type { Vehicle } from "./vehicle";

export type ParamKey = "p1" | "p2" | "p3" | "p4";
export type XyzKey = "x" | "y" | "z";
export type CmdField = {
  f: ParamKey | XyzKey;
  /** English source phrase. */
  label: string;
  unit?: string;
  min?: number;
  max?: number;
  /** English source phrase. */
  note?: string;
  /** The value is an item number of the same mission (DO_JUMP's target). */
  item?: boolean;
  /** ArduPilot stores it only on this vehicle, or on every vehicle but this one. */
  only?: Vehicle;
  not?: Vehicle;
  /** Only the sign is stored. */
  sign?: boolean;
};
export type CmdSpec = {
  id: number;
  kind: string;
  mav: string;
  /** English source phrase. */
  label: string;
  /** The item carries a place. */
  loc: boolean;
  /** The one vehicle type that runs it, when not every type does. */
  for?: Vehicle;
  /** The vehicle type that skips it ("Skipping invalid cmd"). */
  not?: Vehicle;
  p: CmdField[];
  xyz?: CmdField[];
};

export const COMMANDS: CmdSpec[] = (data as { commands: CmdSpec[] }).commands;

const BY_KIND = new Map(COMMANDS.map((c) => [c.kind, c]));
const BY_ID = new Map(COMMANDS.map((c) => [c.id, c]));

export function cmdByKind(kind: string): CmdSpec | undefined {
  return BY_KIND.get(kind);
}

export function cmdById(id: number): CmdSpec | undefined {
  return BY_ID.get(id);
}

/** A navigation command (AP_Mission::is_nav_cmd): the mission waits for it to end. */
export function isNav(c: CmdSpec): boolean {
  return c.id <= 95 || c.id === 213 || c.id === 42702 || c.id === 42703;
}

export function runsOn(c: CmdSpec, vehicle: Vehicle): boolean {
  return (!c.for || c.for === vehicle) && c.not !== vehicle;
}

/** Whether ArduPilot keeps this field on this vehicle. */
export function storedOn(f: CmdField, vehicle: Vehicle): boolean {
  return (!f.only || f.only === vehicle) && f.not !== vehicle;
}

/** Whether a value read back from the board is the value that was sent. */
export function sameValue(c: CmdSpec, f: CmdField, sent: number, got: number): boolean {
  if (f.sign) return sent < 0 === got < 0;
  // LOITER_TURNS keeps a radius over 255 m in tens of metres.
  const tol = c.kind === "loiter_turns" && f.f === "p3" && Math.abs(sent) > 255 ? 10 : 0.01;
  return Math.abs(sent - got) <= tol;
}

export const PARAM_KEYS: ParamKey[] = ["p1", "p2", "p3", "p4"];

/** Params as an array of four; a missing one is 0. */
export type Params = [number, number, number, number];

export function paramIndex(f: ParamKey): number {
  return PARAM_KEYS.indexOf(f);
}

/** Only the params the command keeps, so a plan does not carry values ArduPilot drops. */
export function keptParams(c: CmdSpec, p: ArrayLike<number>): Params {
  const out: Params = [0, 0, 0, 0];
  for (const f of c.p) {
    const i = paramIndex(f.f as ParamKey);
    if (i >= 0) out[i] = Number(p[i]) || 0;
  }
  return out;
}

export function inRange(f: CmdField, v: number, lastItem?: number): boolean {
  if (!Number.isFinite(v)) return false;
  if (f.min != null && v < f.min) return false;
  const hi = f.item ? lastItem : f.max;
  return hi == null || v <= hi;
}
