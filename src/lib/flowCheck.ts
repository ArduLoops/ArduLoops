/**
 * Bench check of an optical flow sensor against the gyro.
 *
 * A sample is one OPTICAL_FLOW message: the flow rate (`fx`, `fy`) from `flow_rate_x/y` and the body rate ArduPilot
 * paired with it (`bx`, `by`), which is `flow_rate − flow_comp_m` (the bridge's /flow). Both are rad/s.
 *
 * In ArduPilot's convention a pure rotation gives a flow rate of the same sign as the body rate: the SITL sensor
 * reads `flowRate = gyro` when not moving (AP_OpticalFlow_SITL.cpp), and the EKF negates the raw flow before it adds
 * the body rate (`flowRadXY = -rawFlowRates`, AP_NavEKF3_Measurements.cpp). Turned by hand over a textured surface,
 * about a point near the sensor, a sensor with the right orientation and scale reads `flow = body`. `ratio` here is
 * `flow / body`, so 1 is right; a negative ratio on both axes is a sensor turned 180°.
 */

export type FlowSample = { bx: number; by: number; fx: number; fy: number; q: number };

/** Body rate below this (rad/s, about 6 deg/s) is not used: it is mostly noise. */
export const MIN_RATE = 0.1;
/** Samples above MIN_RATE needed per axis. */
export const MIN_SAMPLES = 25;
/** Peak body rate needed per axis, rad/s (about 34 deg/s). */
export const MIN_PEAK = 0.6;

export type AxisVerdict = "turn_more" | "no_follow" | "reversed" | "swapped" | "off_scale" | "ok";

export type AxisResult = {
  /** Samples with enough body rate about this axis. */
  n: number;
  /** Peak body rate, rad/s. */
  peak: number;
  /** Least-squares slope of the flow against the body rate about the same axis. 1 is right; negative is a wrong sign. */
  ratio: number | null;
  /** Correlation of the flow with the body rate about the same axis. */
  corr: number | null;
  /** Correlation of the flow with the body rate about the other axis. */
  cross: number | null;
  verdict: AxisVerdict;
};

function fit(xs: number[], ys: number[]): { slope: number; corr: number } | null {
  const n = xs.length;
  if (n < 3) return null;
  let sxx = 0, syy = 0, sxy = 0;
  for (let i = 0; i < n; i++) {
    sxx += xs[i] * xs[i];
    syy += ys[i] * ys[i];
    sxy += xs[i] * ys[i];
  }
  if (sxx <= 0 || syy <= 0) return null;
  // Through the origin: zero rotation is zero flow.
  return { slope: sxy / sxx, corr: sxy / Math.sqrt(sxx * syy) };
}

function axis(samples: FlowSample[], which: "x" | "y"): AxisResult {
  const g = (s: FlowSample) => (which === "x" ? s.bx : s.by);
  const other = (s: FlowSample) => (which === "x" ? s.by : s.bx);
  const flow = (s: FlowSample) => (which === "x" ? s.fx : s.fy);
  const used = samples.filter((s) => Math.abs(g(s)) >= MIN_RATE);
  const peak = samples.reduce((m, s) => Math.max(m, Math.abs(g(s))), 0);
  const same = fit(used.map(g), used.map(flow));
  const crossUsed = samples.filter((s) => Math.abs(other(s)) >= MIN_RATE);
  const cross = fit(crossUsed.map(other), crossUsed.map(flow));
  const result: AxisResult = { n: used.length, peak, ratio: same?.slope ?? null, corr: same?.corr ?? null, cross: cross?.corr ?? null, verdict: "turn_more" };
  if (used.length < MIN_SAMPLES || peak < MIN_PEAK || !same) return result;
  if (Math.abs(same.corr) < 0.6) {
    result.verdict = cross && Math.abs(cross.corr) >= 0.8 ? "swapped" : "no_follow";
    return result;
  }
  if (same.slope < 0) result.verdict = "reversed";
  else if (same.slope < 0.85 || same.slope > 1.15) result.verdict = "off_scale";
  else result.verdict = "ok";
  return result;
}

export function analyseFlow(samples: FlowSample[]): { x: AxisResult; y: AxisResult; quality: number | null } {
  const quality = samples.length ? samples.reduce((a, s) => a + s.q, 0) / samples.length : null;
  return { x: axis(samples, "x"), y: axis(samples, "y"), quality };
}

/**
 * `FLOW_FXSCALER` / `FLOW_FYSCALER` that would bring the measured ratio (flow / body) to 1. ArduPilot multiplies the sensor rate by
 * (1 + scaler / 1000); the range is −800 to +800. Null when the result is outside that range.
 */
export function suggestedScaler(current: number, ratio: number): number | null {
  if (!(ratio > 0)) return null;
  const next = Math.round(((1 + current / 1000) / ratio - 1) * 1000);
  return next >= -800 && next <= 800 ? next : null;
}

/** Moving samples per block for the yaw spread: about 2 s at 20 Hz. */
export const YAW_BLOCK = 40;

export type YawError = {
  /** `FLOW_ORIENT_YAW` minus the sensor's actual yaw, degrees. */
  deg: number;
  /** 1 when the flow is exactly a rotated body rate. */
  fit: number;
  /** Standard error of `deg` from the spread between blocks, degrees; null with fewer than 3 blocks. */
  spread: number | null;
  /** Samples used. */
  n: number;
};

/** Degrees wrapped to (−180, 180]. */
export function wrapDeg(d: number): number {
  const w = ((((d + 180) % 360) + 360) % 360) - 180;
  return w === -180 ? 180 : w;
}

/**
 * Yaw of the sensor against `FLOW_ORIENT_YAW`, from all moving samples. ArduPilot rotates the sensor's flow by
 * `FLOW_ORIENT_YAW` (`Vector2f::rotate`), so a sensor actually yawed by `true` reads `flow = R(cfg - true) · body`.
 * The angle is the least-squares rotation from body rate to flow over every sample, so it settles as more rocking
 * comes in. `spread` is the standard error of the angles of consecutive blocks of `YAW_BLOCK` samples around it.
 * Null until both axes have enough rotation.
 */
export function yawError(samples: FlowSample[]): YawError | null {
  const used = samples.filter((s) => Math.abs(s.bx) >= MIN_RATE || Math.abs(s.by) >= MIN_RATE);
  const ax = used.filter((s) => Math.abs(s.bx) >= MIN_RATE).length;
  const ay = used.filter((s) => Math.abs(s.by) >= MIN_RATE).length;
  if (ax < MIN_SAMPLES || ay < MIN_SAMPLES) return null;
  let dot = 0, cross = 0, gg = 0, ff = 0;
  const blocks: number[] = [];
  let bDot = 0, bCross = 0, bN = 0;
  for (const s of used) {
    const d = s.bx * s.fx + s.by * s.fy;
    const c = s.bx * s.fy - s.by * s.fx;
    dot += d;
    cross += c;
    gg += s.bx * s.bx + s.by * s.by;
    ff += s.fx * s.fx + s.fy * s.fy;
    bDot += d;
    bCross += c;
    if (++bN === YAW_BLOCK) {
      blocks.push((Math.atan2(bCross, bDot) * 180) / Math.PI);
      bDot = bCross = bN = 0;
    }
  }
  if (gg <= 0 || ff <= 0) return null;
  const deg = (Math.atan2(cross, dot) * 180) / Math.PI;
  let spread: number | null = null;
  if (blocks.length >= 3) {
    const sq = blocks.reduce((a, b) => a + wrapDeg(b - deg) ** 2, 0);
    spread = Math.sqrt(sq / (blocks.length - 1) / blocks.length);
  }
  return { deg, fit: Math.hypot(dot, cross) / Math.sqrt(gg * ff), spread, n: used.length };
}

/** A yaw error at least this big is fixed before the scale is judged: it moves flow from one axis to the other. */
export const YAW_FIRST_DEG = 10;

/**
 * `FLOW_ORIENT_YAW` (centidegrees, −17999…18000) for the measured yaw, rounded to whole degrees. Offered for an error
 * of `YAW_FIRST_DEG` or more, or for a smaller one of at least 1° that is more than twice its standard error. Null
 * when the fit is poor or the value would not change.
 */
export function suggestedYaw(currentCd: number, error: YawError | null): number | null {
  if (!error || error.fit < 0.6) return null;
  const off = Math.abs(error.deg);
  const sure = error.spread != null && off >= 1 && off > 2 * error.spread;
  if (off < YAW_FIRST_DEG && !sure) return null;
  let next = Math.round(currentCd / 100 - error.deg) * 100;
  while (next > 18000) next -= 36000;
  while (next <= -18000) next += 36000;
  return next === Math.round(currentCd) ? null : next;
}
