import { outputFunctions, planOutputs, type OutputUse, type Plan } from "./outputPlan";

/**
 * How a rover or a boat moves, read from its parameters as AP_MotorsUGV reads them: FRAME_CLASS says what it is,
 * FRAME_TYPE picks a mixer for omni wheels, and for the rest the functions on its outputs decide.
 */
export type RoverClass = "rover" | "boat" | "balancebot";
export type OmniDrive = "omni3" | "omnix" | "omniplus" | "omni3mecanum";
export type RoverDrive = "steer" | "skid" | "sail" | OmniDrive;
/** `other`: a mix this page does not draw, such as steering and separate sides together. */
export type DriveKind = RoverDrive | "other";

/** FRAME_CLASS (AP_MotorsUGV::frame_class). */
export const ROVER_CLASSES: Record<RoverClass, number> = { rover: 1, boat: 2, balancebot: 3 };
export const ROVER_CLASS_NAMES: Record<RoverClass, string> = { rover: "Rover", boat: "Boat", balancebot: "Balance bot" };
/** FRAME_TYPE (AP_MotorsUGV::frame_type); 0 leaves the mix to the output functions. */
export const OMNI_TYPES: Record<OmniDrive, number> = { omni3: 1, omnix: 2, omniplus: 3, omni3mecanum: 4 };

/** Wheel seats around an omni frame, degrees clockwise from the nose, in motor order: from the mix of AP_MotorsUGV::setup_omni. */
export const OMNI_SEATS: Partial<Record<DriveKind, number[]>> = { omni3: [60, 180, 300], omni3mecanum: [60, 180, 300], omnix: [45, 135, 225, 315], omniplus: [0, 90, 180, 270] };

/** How far the wheel at a seat is turned from straight ahead, degrees clockwise. */
export function omniTurn(drive: DriveKind, seat: number): number {
  return drive === "omnix" ? (seat % 180 === 45 ? -45 : 45) : seat + 90;
}

/** The drives each class can be set to here. A balance bot turns by its two wheels. */
export const DRIVES_OF: Record<RoverClass, RoverDrive[]> = {
  rover: ["steer", "skid", "omnix", "omniplus", "omni3", "omni3mecanum"],
  boat: ["steer", "skid", "omnix", "sail"],
  balancebot: ["skid"],
};

const STEERING: OutputUse = { key: "steering", title: "Steering", fn: 26 };
const THROTTLE: OutputUse = { key: "throttle", title: "Throttle", fn: 70 };
const LEFT: OutputUse = { key: "left", title: "Left motors", fn: 73 };
const RIGHT: OutputUse = { key: "right", title: "Right motors", fn: 74 };
const MAINSAIL: OutputUse = { key: "mainsail", title: "Main sail", fn: 89 };
const WINGSAIL: OutputUse = { key: "wingsail", title: "Wing sail", fn: 128 };
const MAST: OutputUse = { key: "mast", title: "Mast rotation", fn: 137 };
const MOTORS: OutputUse[] = [1, 2, 3, 4].map((n) => ({ key: `motor${n}`, title: `Motor ${n}`, fn: 32 + n }));
const SAILS = [MAINSAIL, WINGSAIL, MAST];

/** Every function a change of drive may move. */
const DRIVE_FNS = new Set([STEERING, THROTTLE, LEFT, RIGHT, ...SAILS, ...MOTORS].map((u) => u.fn));
/** Rover's own defaults (SERVO1 steering, SERVO3 throttle) and the wiring its documentation shows for the others. */
const DEFAULT_OUT: Record<number, number> = { 26: 1, 70: 3, 73: 1, 74: 3, 33: 1, 34: 2, 35: 3, 36: 4, 89: 4 };

/** DO_MOTOR_TEST instance of a use (AP_MotorsUGV::motor_test_order); a sail has none MAVLink accepts. */
export const TEST_SEQ: Record<string, number> = { throttle: 1, steering: 2, left: 3, right: 4, motor1: 1, motor2: 2, motor3: 3, motor4: 4 };

function whole(params: Record<string, number> | undefined, name: string): number | null {
  const v = params?.[name];
  return typeof v === "number" && Number.isFinite(v) ? Math.round(v) : null;
}

export function roverClass(params: Record<string, number> | undefined): RoverClass | null {
  const cls = whole(params, "FRAME_CLASS");
  return (Object.keys(ROVER_CLASSES) as RoverClass[]).find((k) => ROVER_CLASSES[k] === cls) ?? null;
}

/** The drive the board is set to; null when no output drives anything or the parameters are missing. */
export function roverDrive(params: Record<string, number> | undefined): DriveKind | null {
  if (!params) return null;
  const type = whole(params, "FRAME_TYPE") ?? 0;
  if (type !== 0) return (Object.keys(OMNI_TYPES) as OmniDrive[]).find((k) => OMNI_TYPES[k] === type) ?? "other";
  const fns = new Set(outputFunctions(params));
  const wheel = fns.has(STEERING.fn) || fns.has(THROTTLE.fn);
  const sail = SAILS.some((u) => fns.has(u.fn));
  if (fns.has(LEFT.fn) || fns.has(RIGHT.fn)) return wheel || sail ? "other" : "skid";
  if (sail) return "sail";
  return wheel ? "steer" : null;
}

export function isOmni(drive: DriveKind | null): drive is OmniDrive {
  return drive != null && drive in OMNI_TYPES;
}

/** What a drive needs on outputs. A sailboat keeps its motor and the sail it has; a new one gets a main sail. */
export function driveUses(drive: RoverDrive, params: Record<string, number>): OutputUse[] {
  if (drive === "steer") return [STEERING, THROTTLE];
  if (drive === "skid") return [LEFT, RIGHT];
  if (drive === "sail") {
    const fns = new Set(outputFunctions(params));
    const sails = SAILS.filter((u) => fns.has(u.fn));
    return [STEERING, ...(sails.length ? sails : [MAINSAIL]), ...(fns.has(THROTTLE.fn) ? [THROTTLE] : [])];
  }
  return drive === "omni3" || drive === "omni3mecanum" ? MOTORS.slice(0, 3) : MOTORS;
}

/** What drives the vehicle now, for a list: the drive's own, or for `other` whatever of it is on an output. */
export function usesFor(drive: DriveKind | null, params: Record<string, number>): OutputUse[] {
  if (drive && drive !== "other") return driveUses(drive, params);
  const fns = new Set(outputFunctions(params));
  return [STEERING, THROTTLE, LEFT, RIGHT, ...SAILS, ...MOTORS].filter((u) => fns.has(u.fn));
}

export function drivePlan(params: Record<string, number>, drive: RoverDrive): Plan {
  return planOutputs(params, driveUses(drive, params), DRIVE_FNS, DEFAULT_OUT);
}

/** Motor functions, and the ones ArduPilot moves while the vehicle is disarmed. */
const MOTOR_FNS = new Set([THROTTLE, LEFT, RIGHT, ...MOTORS].map((u) => u.fn));
const MOVES_DISARMED = new Set([STEERING, ...SAILS].map((u) => u.fn));

/**
 * Outputs that drove a motor and get the steering or a sail. AP_MotorsUGV moves those while disarmed, and a sail rests at
 * its far end, so an ESC still wired there can run its motor.
 */
export function liveEscs(plan: Plan): number[] {
  return plan.rows.filter((r) => r.changed && r.out != null && r.from != null && MOTOR_FNS.has(r.from) && MOVES_DISARMED.has(r.fn)).map((r) => r.out!);
}

/**
 * The parameters of a class and drive that differ from the board's: the outputs, FRAME_CLASS, FRAME_TYPE and
 * SAIL_ENABLE. ArduPilot reads the last two at boot, and gives each motor output its ESC protocol (MOT_PWM_TYPE) there.
 */
export function driveWrites(params: Record<string, number>, cls: RoverClass, drive: RoverDrive): { plan: Plan; writes: [string, number][]; reboot: boolean } {
  const plan = drivePlan(params, drive);
  const writes: [string, number][] = [];
  const add = (name: string, value: number) => {
    if (whole(params, name) !== value) writes.push([name, value]);
  };
  add("FRAME_CLASS", ROVER_CLASSES[cls]);
  add("FRAME_TYPE", isOmni(drive) ? OMNI_TYPES[drive] : 0);
  // Firmware without sailboat support has no SAIL_ENABLE.
  if (whole(params, "SAIL_ENABLE") != null) add("SAIL_ENABLE", drive === "sail" ? 1 : 0);
  const reboot = writes.some(([name]) => name === "FRAME_TYPE" || name === "SAIL_ENABLE") || (plan.writes.length > 0 && (whole(params, "MOT_PWM_TYPE") ?? 0) !== 0);
  return { plan, writes: [...writes, ...plan.writes], reboot };
}

/** What stops arming in the drive's outputs, as AP_MotorsUGV::pre_arm_check finds it; null when it is complete. */
export function driveFault(params: Record<string, number>): { text: string; vars?: Record<string, string | number> } | null {
  const fns = new Set(outputFunctions(params));
  const type = whole(params, "FRAME_TYPE") ?? 0;
  const drive = roverDrive(params);
  if (type === 0 && drive == null) return { text: "No motor or steering is on an output yet." };
  if (fns.has(LEFT.fn) !== fns.has(RIGHT.fn)) return { text: "Only one side is on an output. Skid steering needs both." };
  const sail = SAILS.some((u) => fns.has(u.fn));
  if ((sail || fns.has(THROTTLE.fn)) !== fns.has(STEERING.fn)) {
    return { text: fns.has(STEERING.fn) ? "Steering is on an output, throttle is not." : sail && !fns.has(THROTTLE.fn) ? "The sail is on an output, steering is not." : "Throttle is on an output, steering is not." };
  }
  if (isOmni(drive)) {
    const missing = driveUses(drive, params).filter((u) => !fns.has(u.fn));
    if (missing.length) return { text: "Not on an output: {list}.", vars: { list: missing.map((u) => u.title).join(", ") } };
  }
  return null;
}

/** A drive's name; wheels and hulls are named apart. */
export function driveName(drive: DriveKind, cls: RoverClass | null): string {
  if (drive === "steer") return cls === "boat" ? "Motor and rudder" : "Steered wheels";
  if (drive === "skid") return cls === "boat" ? "Two motors" : cls === "balancebot" ? "Two wheels" : "Skid steering";
  return { sail: "Sail and rudder", omni3: "Omni, 3 wheels", omnix: cls === "boat" ? "Four thrusters, X" : "Omni, X", omniplus: "Omni, plus", omni3mecanum: "Omni, 3 mecanum wheels", other: "Other drive" }[drive];
}
