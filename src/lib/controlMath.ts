/**
 * Small ports of ArduPilot's control maths (AP_Math/control.cpp, AC_AttitudeControl), for drawing what the
 * firmware does with the live parameters. Units follow the caller: the functions do not care about degrees or radians.
 */

export const GRAVITY = 9.80665;

/**
 * sqrt_controller without the last-step clamp: linear P near the target, then the speed from which the
 * acceleration limit can still stop at the target. With no limit it is plain P.
 */
export function sqrtController(error: number, p: number, lim: number): number {
  if (!(lim > 0)) return error * p;
  if (!(p > 0)) return Math.sign(error) * Math.sqrt(2 * lim * Math.abs(error));
  const linear = lim / (p * p);
  if (error > linear) return Math.sqrt(2 * lim * (error - linear / 2));
  if (error < -linear) return -Math.sqrt(2 * lim * (-error - linear / 2));
  return error * p;
}

/** Where the linear part ends: error = lim / P². Null with no limit. */
export function sqrtLinearEnd(p: number, lim: number): number | null {
  return lim > 0 && p > 0 ? lim / (p * p) : null;
}

function sqrtControllerAccel(error: number, rateCmd: number, rateState: number, p: number, lim: number): number {
  if (!(rateCmd * rateState > 0)) return 0;
  if (!(lim > 0)) return -p * rateState;
  if (!(p > 0)) return rateCmd === 0 ? 0 : -(lim / Math.abs(rateCmd)) * rateState;
  if (Math.abs(error) <= lim / (p * p)) return -p * rateState;
  return rateCmd === 0 ? 0 : -(lim / Math.abs(rateCmd)) * rateState;
}

/** One step of shape_pos_vel_accel with no desired velocity or acceleration; returns the new acceleration. */
function shapeStep(posError: number, vel: number, accel: number, velMax: number, accelMax: number, jerkMax: number, dt: number): number {
  const kv = jerkMax / accelMax;
  let velCmd = sqrtController(posError, kv, accelMax);
  if (dt > 0) velCmd = Math.max(-Math.abs(posError) / dt, Math.min(Math.abs(posError) / dt, velCmd));
  velCmd += sqrtControllerAccel(posError, velCmd, vel, kv, accelMax) / kv;
  if (velMax > 0) velCmd = Math.max(-velMax, Math.min(velMax, velCmd));
  let accelTarget = (velCmd - vel) * kv;
  accelTarget = Math.max(-accelMax, Math.min(accelMax, accelTarget));
  const step = Math.max(-jerkMax * dt, Math.min(jerkMax * dt, accelTarget - accel));
  return accel + step;
}

export type StickShape = { t: number[]; angle: number[]; settle: number | null };

/**
 * The angle target after a stick step, as AC_AttitudeControl::attitude_command_model shapes it: rate limited to
 * rateMax, acceleration to accelMax, jerk to accelMax / inputTc. Degrees in, degrees out.
 */
export function stickStep(step: number, inputTc: number, accelMax: number, rateMax: number, span = 1.2, dt = 0.0025): StickShape {
  const acc = accelMax > 0 ? accelMax : 1800;
  const tc = inputTc > 0 ? inputTc : dt * 10;
  const jerk = acc / tc;
  let ang = 0;
  let vel = 0;
  let accel = 0;
  const t: number[] = [];
  const angle: number[] = [];
  let settle: number | null = null;
  const n = Math.round(span / dt);
  for (let i = 0; i <= n; i += 1) {
    if (i % 4 === 0) {
      t.push(i * dt);
      angle.push(ang);
    }
    if (settle == null && Math.abs(step - ang) <= Math.abs(step) * 0.1) settle = i * dt;
    accel = shapeStep(step - ang, vel, accel, rateMax, acc, jerk, dt);
    vel += accel * dt;
    ang += vel * dt;
  }
  return { t, angle, settle };
}

/** Lean for a horizontal acceleration: θ = atan(a / g), degrees. */
export function leanOf(accel: number): number {
  return (Math.atan(accel / GRAVITY) * 180) / Math.PI;
}

/** Horizontal acceleration a lean gives while the climb is held: a = g · tan θ. */
export function accelOfLean(deg: number): number {
  return GRAVITY * Math.tan((deg * Math.PI) / 180);
}

/** AC_AttitudeControl_Multi::get_throttle_boosted: throttle × 1 / cos(tilt), cos clamped to 0.1…1. */
export function boostOf(deg: number): number {
  const c = Math.cos((deg * Math.PI) / 180);
  return 1 / Math.max(0.1, Math.min(1, c));
}

/** Thrust_Linearization: thrust from the 0…1 throttle on the curve (1 − e)·x + e·x². */
export function thrustCurve(x: number, expo: number): number {
  return (1 - expo) * x + expo * x * x;
}

/**
 * The plane's angle gain and deceleration limit (AP_FW_Controller::run_angle_control). With an acceleration limit set
 * the target is shaped and sqrt_controller runs with ANGLE_P, or 1 / TCONST when that is 0. With none it is error / TCONST.
 */
export function planeAngleGain(params: Record<string, number>, nodeId: string): { p: number | null; a: number; fromTc: boolean } {
  const pre = nodeId === "ptch_ang" ? "PTCH" : "RLL";
  const accel = params[`${pre}2SRV_ACCEL`] ?? 0;
  const angleP = params[`${pre}_ANGLE_P`] ?? 0;
  if (accel > 0 && angleP > 0) return { p: angleP, a: accel / 2, fromTc: false };
  const tc = params[`${pre}2SRV_TCONST`];
  return { p: tc == null ? null : 1 / Math.max(0.05, tc), a: accel > 0 ? accel / 2 : 0, fromTc: true };
}

/** Angle P and the deceleration limit AC_AttitudeControl hands to sqrt_controller (accel max / 2, clamped). */
export function angleSqrtLimits(params: Record<string, number>, axis: string): { p: number | null; a: number; axisKey: string } {
  const yaw = axis === "yaw";
  const key = yaw ? "YAW" : axis === "pitch" ? "PIT" : "RLL";
  const accKey = yaw ? "Y" : axis === "pitch" ? "P" : "R";
  const p = params[`ATC_ANG_${key}_P`] ?? null;
  const acc = params[`ATC_ACC_${accKey}_MAX`] ?? (params[`ATC_ACCEL_${accKey}_MAX`] != null ? params[`ATC_ACCEL_${accKey}_MAX`] / 100 : 0);
  const half = acc / 2;
  const a = acc > 0 ? (yaw ? Math.max(10, Math.min(120, half)) : Math.max(40, Math.min(720, half))) : 0;
  return { p, a, axisKey: key };
}
