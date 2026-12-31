import standCopter from "./stand-copter.parm?raw";
import standPlane from "./stand-plane.parm?raw";
import standRover from "./stand-rover.parm?raw";
import { asVehicle, VEHICLE_NAME, type Vehicle } from "../lib/vehicle";

/** Stock stand dump + lab overlay. No sensor IDs. */
export function parseParmFile(
  text: string,
  allow?: Record<string, number>,
): Record<string, number> {
  const out: Record<string, number> = {};
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith("#") || line.startsWith("//")) continue;
    const parts = line.split(/[,\s=]+/);
    if (parts.length < 2) continue;
    const name = parts[0];
    const val = Number(parts[1]);
    if (!name || !Number.isFinite(val)) continue;
    if (allow && allow[name] == null) continue;
    out[name] = val;
  }
  return out;
}

export const COPTER_STAND = parseParmFile(standCopter);
export const PLANE_STAND = parseParmFile(standPlane);
export const ROVER_STAND = parseParmFile(standRover);
const STANDS: Record<Vehicle, Record<string, number>> = { copter: COPTER_STAND, plane: PLANE_STAND, rover: ROVER_STAND };

/** Init writes the stand dump. Frame applies live (no reboot). */
export function runtimeLabParams(
  frame: Vehicle | "" = "copter",
): Record<string, number> {
  return { ...STANDS[asVehicle(frame) || "copter"] };
}

function fmtNum(v: number): string {
  if (!Number.isFinite(v)) return "0";
  if (Math.abs(v - Math.round(v)) < 1e-6) return String(Math.round(v));
  return String(Number(v.toPrecision(7)));
}

export function formatParm(params: Record<string, number>, frame: Vehicle): string {
  const lines = [
    `# ArduLoops · ${VEHICLE_NAME[frame]}, live values of the parameters that Init writes`,
    "",
  ];
  for (const key of Object.keys(STANDS[frame])) {
    if (params[key] == null || !Number.isFinite(params[key])) continue;
    lines.push(key.padEnd(16) + " " + fmtNum(params[key]));
  }
  return lines.join("\n") + "\n";
}

export function downloadParm(params: Record<string, number>, frame: Vehicle): void {
  const blob = new Blob([formatParm(params, frame)], { type: "text/plain" });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = "arduloops-lab.parm";
  a.click();
  URL.revokeObjectURL(a.href);
}

/** The live values of the parameters in this vehicle's stand. */
export function pickLiveLab(live: Record<string, number> | undefined, frame: Vehicle): Record<string, number> {
  const out: Record<string, number> = {};
  if (!live) return out;
  for (const key of Object.keys(STANDS[frame])) {
    const v = live[key];
    if (v != null && Number.isFinite(v)) out[key] = v;
  }
  return out;
}
