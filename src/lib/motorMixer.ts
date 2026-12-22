/**
 * The copter motor mixer as AP_MotorsMatrix runs it, for drawing. Each motor's thrust is
 * throttle + roll·Kr + pitch·Kp + yaw·Ky. The factors come from the motor positions and spin of the frame
 * (AP_MotorsMatrix::add_motor, then normalise_rpy_factors: each axis scaled to ±0.5).
 *
 * MAVLink sends no mixer inputs, only the outputs (SERVO_OUTPUT_RAW). The outputs are turned back into thrust with
 * Thrust_Linearization::actuator_to_thrust, and throttle, roll, pitch and yaw are the least-squares fit of the factors
 * to those thrusts. With battery compensation on (MOT_BAT_VOLT_MAX), the board scales thrust by voltage; the fit then
 * reads a little off.
 */
import { motorOfFunction, type MotorFrame } from "./motorFrames";

export type MixAxis = "thr" | "roll" | "pitch" | "yaw";
export const MIX_AXES: MixAxis[] = ["thr", "roll", "pitch", "yaw"];

export type MixFactor = { n: number; roll: number; pitch: number; yaw: number };

/** Per-motor factors, each axis scaled so its largest is 0.5. Null for a frame whose mixer a script sets. */
export function mixFactors(frame: MotorFrame): MixFactor[] | null {
  if (frame.custom || !frame.spots.length) return null;
  // x = sin(angle), y = cos(angle): add_motor gives roll cos(angle + 90°) = −x and pitch cos(angle) = y.
  const raw = frame.spots.map((s) => ({ n: s.n, roll: -s.x, pitch: s.y, yaw: s.yaw as number }));
  const scale = (k: "roll" | "pitch" | "yaw") => {
    const most = Math.max(...raw.map((m) => Math.abs(m[k])));
    return most > 1e-6 ? 0.5 / most : 0;
  };
  const sr = scale("roll");
  const sp = scale("pitch");
  const sy = scale("yaw");
  return raw.map((m) => ({ n: m.n, roll: clean(m.roll * sr), pitch: clean(m.pitch * sp), yaw: clean(m.yaw * sy) }));
}

function clean(v: number): number {
  const r = Math.round(v * 1e4) / 1e4;
  return Object.is(r, -0) ? 0 : r;
}

export type ThrustModel = { lo: number; hi: number; spinMin: number; spinMax: number; expo: number };

/** MOT_PWM_MIN/MAX (1000–2000 µs when 0), MOT_SPIN_MIN/MAX and MOT_THST_EXPO, with ArduPilot's defaults. */
export function thrustModel(params: Record<string, number>): ThrustModel {
  const lo = params.MOT_PWM_MIN > 0 ? params.MOT_PWM_MIN : 1000;
  const hi = params.MOT_PWM_MAX > lo ? params.MOT_PWM_MAX : 2000;
  return {
    lo,
    hi,
    spinMin: params.MOT_SPIN_MIN ?? 0.15,
    spinMax: params.MOT_SPIN_MAX ?? 0.95,
    expo: Math.max(-1, Math.min(1, params.MOT_THST_EXPO ?? 0.65)),
  };
}

/** PWM to the 0…1 actuator level. */
export function actuatorOf(pwm: number, m: ThrustModel): number {
  return (pwm - m.lo) / (m.hi - m.lo);
}

/** Thrust_Linearization::actuator_to_thrust with no battery scaling: the actuator level back to 0…1 thrust. */
export function thrustOf(actuator: number, m: ThrustModel): number {
  const throttle = (actuator - m.spinMin) / (m.spinMax - m.spinMin);
  if (Math.abs(m.expo) < 1e-6) return clamp01(throttle);
  const e = m.expo;
  const t = throttle * 2 * e - (e - 1);
  return clamp01((t * t - (1 - e) * (1 - e)) / (4 * e));
}

function clamp01(v: number): number {
  return Math.max(0, Math.min(1, v));
}

/** PWM of each motor, from the output whose SERVOn_FUNCTION is Motor n. */
export function motorPwm(frame: MotorFrame, params: Record<string, number>, live: (number | null)[]): Record<number, number | null> {
  const out: Record<number, number | null> = {};
  for (const s of frame.spots) {
    out[s.n] = null;
    for (let o = 1; o <= live.length; o += 1) {
      if (motorOfFunction(params[`SERVO${o}_FUNCTION`] ?? 0) === s.n) {
        out[s.n] = live[o - 1];
        break;
      }
    }
  }
  return out;
}

export type MixFit = Record<MixAxis, number> & { residual: number };

/**
 * Throttle, roll, pitch and yaw that best give these thrusts through the factors. An axis no motor moves is 0.
 * Null with fewer motors than unknowns, or when the factors cannot tell the axes apart.
 */
export function fitMix(factors: MixFactor[], thrust: Record<number, number>): MixFit | null {
  const rows = factors.filter((f) => Number.isFinite(thrust[f.n]));
  const axes = MIX_AXES.filter((a) => a === "thr" || rows.some((f) => Math.abs(f[a]) > 1e-6));
  if (rows.length < axes.length) return null;
  const col = (f: MixFactor, a: MixAxis) => (a === "thr" ? 1 : f[a]);
  const k = axes.length;
  const ata = Array.from({ length: k }, () => new Array<number>(k + 1).fill(0));
  for (const f of rows) {
    for (let i = 0; i < k; i += 1) {
      for (let j = 0; j < k; j += 1) ata[i][j] += col(f, axes[i]) * col(f, axes[j]);
      ata[i][k] += col(f, axes[i]) * thrust[f.n];
    }
  }
  const x = solve(ata);
  if (!x) return null;
  const fit: MixFit = { thr: 0, roll: 0, pitch: 0, yaw: 0, residual: 0 };
  axes.forEach((a, i) => (fit[a] = x[i]));
  let sq = 0;
  for (const f of rows) {
    const d = thrust[f.n] - mixOut(f, fit);
    sq += d * d;
  }
  fit.residual = Math.sqrt(sq / rows.length);
  return fit;
}

/** `partial`: more may give way than the outputs can show. */
export type MixLimits = { yaw: boolean; scaled: boolean; throttle: boolean; partial: boolean };

/**
 * What AP_MotorsMatrix::output_armed_stabilizing is giving up now, worked back from the thrusts and their fit.
 * - yaw: the yaw left in the outputs is the most the firmware lets through: the motors' room at its best throttle, or
 *   MOT_YAW_HEADROOM. That can happen with no motor at 0 or 1.
 * - scaled: roll, pitch and yaw fill the whole 0…1, or hold a motor at 0 with throttle at hover or more. Yaw above
 *   MOT_YAW_HEADROOM is cut to fit first, so more yaw than that in the outputs means a yaw cut and no scaling.
 * - throttle: a motor is held at 0 or 1 because throttle was moved to fit roll, pitch and yaw.
 * The requested throttle is not known. Below hover a motor held at 0 therefore reads as a throttle shift alone, though
 * yaw may be cut or all three scaled as well.
 * Motor-loss boost is not modelled.
 */
export function mixLimits(factors: MixFactor[], thrust: Record<number, number>, fit: MixFit, hover: number, headroom: number): MixLimits {
  const none = { yaw: false, scaled: false, throttle: false, partial: false };
  const outs = factors.map((f) => thrust[f.n]).filter((v) => Number.isFinite(v));
  // At idle every motor sits at the floor because nothing is asked, not because the mixer ran out.
  if (!outs.length || fit.thr < 0.08) return none;
  const hi = Math.max(...outs);
  const lo = Math.min(...outs);
  const apart = hi - lo > 0.05;
  const atTop = apart && hi >= 0.99;
  const atFloor = apart && lo <= 0.01;
  // Battery and air-density compensation raise the hover thrust above MOT_THST_HOVER by some per cent.
  const hoverThrust = Math.min(0.5, (hover > 0 ? hover : 0.5) * 1.1);
  const yaw = Math.abs(fit.yaw);
  const full = atFloor && (atTop || fit.thr >= hoverThrust);
  // With yaw above its headroom the top motor is fitted at the requested throttle, so throttle below 0.5 has not moved.
  const kept = yaw > headroom + 0.01 && fit.thr < 0.495;
  return {
    yaw: full ? yaw >= headroom - 0.01 : yawAtCap(factors, fit, atTop, atFloor, hoverThrust, headroom),
    scaled: full && yaw < headroom - 0.005,
    throttle: (atTop && !kept) || (atFloor && !full),
    partial: atFloor && !full,
  };
}

function yawAtCap(factors: MixFactor[], fit: MixFit, atTop: boolean, atFloor: boolean, hoverThrust: number, headroom: number): boolean {
  const yaw = Math.abs(fit.yaw);
  if (yaw < 0.02) return false;
  // throttle_thrust_best_rpy = min(0.5, average maximum throttle). The average is the requested throttle, or between it
  // and hover when it is lower. A throttle shift hides the request: it was below fit.thr at the floor, above it at the top.
  const t = Math.min(0.5, fit.thr);
  const from = atFloor ? 0 : t;
  const to = atTop ? 0.5 : Math.max(t, hoverThrust);
  let cap = Math.min(1, headroom);
  for (let i = 0; i <= 10; i += 1) {
    const best = from + ((to - from) * i) / 10;
    let room = 1;
    for (const f of factors) {
      if (Math.abs(f.yaw) < 1e-6) continue;
      const at = best + fit.roll * f.roll + fit.pitch * f.pitch;
      room = Math.min(room, Math.max(0, fit.yaw * f.yaw > 0 ? 1 - at : at) / Math.abs(f.yaw));
    }
    cap = Math.max(cap, room);
  }
  return yaw >= cap - 0.01;
}

/** One motor's thrust from the mixer inputs. */
export function mixOut(f: MixFactor, mix: Record<MixAxis, number>): number {
  return mix.thr + mix.roll * f.roll + mix.pitch * f.pitch + mix.yaw * f.yaw;
}

/** Gaussian elimination with partial pivoting on an augmented k×(k+1) matrix. */
function solve(m: number[][]): number[] | null {
  const k = m.length;
  for (let c = 0; c < k; c += 1) {
    let p = c;
    for (let r = c + 1; r < k; r += 1) if (Math.abs(m[r][c]) > Math.abs(m[p][c])) p = r;
    if (Math.abs(m[p][c]) < 1e-9) return null;
    [m[c], m[p]] = [m[p], m[c]];
    for (let r = 0; r < k; r += 1) {
      if (r === c) continue;
      const f = m[r][c] / m[c][c];
      for (let j = c; j <= k; j += 1) m[r][j] -= f * m[c][j];
    }
  }
  return m.map((row, i) => row[k] / row[i]);
}
