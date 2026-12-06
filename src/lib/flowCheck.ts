/**
 * Bench check of an optical flow sensor against the gyro.
 *
 * ArduPilot sends `OPTICAL_FLOW.flow_comp_m_x/y` as the flow rate minus the body rate (rad/s, despite the name), and
 * the body rate there is the AHRS gyro, the same as `ATTITUDE.rollspeed/pitchspeed`. So the flow rate is
 * `flow_comp + rollspeed` about X and `flow_comp + pitchspeed` about Y.
 *
 * In ArduPilot's convention a pure rotation gives a flow rate of the opposite sign to the body rate: the EKF fuses
 * `flow + body` (AP_NavEKF3_Measurements.cpp) and the flow calibrator's residual is `body + flow * scale - los_pred`
 * (AP_OpticalFlow_Calibrator.cpp). Turned by hand over a textured surface, about a point near the sensor, a sensor
 * with the right orientation and scale reads `flow = -body`. `ratio` here is `-flow / body`, so 1 is right.
 */

export type FlowSample = { gx: number; gy: number; cx: number; cy: number; q: number };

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
  /** Least-squares slope of −flow against the body rate about the same axis. 1 is right; negative is a wrong sign. */
  ratio: number | null;
  /** Correlation of −flow with the body rate about the same axis. */
  corr: number | null;
  /** Correlation of −flow with the body rate about the other axis. */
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
  const g = (s: FlowSample) => (which === "x" ? s.gx : s.gy);
  const other = (s: FlowSample) => (which === "x" ? s.gy : s.gx);
  // Negated: in ArduPilot's convention the flow rate of a pure rotation is the body rate with the opposite sign.
  const flow = (s: FlowSample) => -(which === "x" ? s.cx + s.gx : s.cy + s.gy);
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
 * `FLOW_FXSCALER` / `FLOW_FYSCALER` that would bring the measured ratio (−flow / body) to 1. ArduPilot multiplies the sensor rate by
 * (1 + scaler / 1000); the range is −800 to +800. Null when the result is outside that range.
 */
export function suggestedScaler(current: number, ratio: number): number | null {
  if (!(ratio > 0)) return null;
  const next = Math.round(((1 + current / 1000) / ratio - 1) * 1000);
  return next >= -800 && next <= 800 ? next : null;
}

/**
 * Yaw of the sensor against `FLOW_ORIENT_YAW`, from all samples. ArduPilot rotates the sensor's flow by
 * `FLOW_ORIENT_YAW` (`Vector2f::rotate`), so a sensor actually yawed by `true` reads `-flow = R(cfg - true) · body`.
 * The angle is the least-squares rotation from body rate to −flow; `fit` is 1 when −flow is exactly a rotated body
 * rate. Null until both axes have enough rotation.
 */
export function yawError(samples: FlowSample[]): { deg: number; fit: number } | null {
  const used = samples.filter((s) => Math.abs(s.gx) >= MIN_RATE || Math.abs(s.gy) >= MIN_RATE);
  const ax = used.filter((s) => Math.abs(s.gx) >= MIN_RATE).length;
  const ay = used.filter((s) => Math.abs(s.gy) >= MIN_RATE).length;
  if (ax < MIN_SAMPLES || ay < MIN_SAMPLES) return null;
  let dot = 0, cross = 0, gg = 0, ff = 0;
  for (const s of used) {
    const fx = -(s.cx + s.gx);
    const fy = -(s.cy + s.gy);
    dot += s.gx * fx + s.gy * fy;
    cross += s.gx * fy - s.gy * fx;
    gg += s.gx * s.gx + s.gy * s.gy;
    ff += fx * fx + fy * fy;
  }
  if (gg <= 0 || ff <= 0) return null;
  return { deg: (Math.atan2(cross, dot) * 180) / Math.PI, fit: Math.hypot(dot, cross) / Math.sqrt(gg * ff) };
}

/**
 * `FLOW_ORIENT_YAW` (centidegrees, −17999…18000) that removes a measured yaw error. The error is `cfg − true`, so the
 * new value is `cfg − error`, rounded to whole degrees. Null when the error is under 10° or the fit is poor.
 */
export function suggestedYaw(currentCd: number, error: { deg: number; fit: number } | null): number | null {
  if (!error || error.fit < 0.6 || Math.abs(error.deg) < 10) return null;
  let next = Math.round((currentCd / 100 - error.deg)) * 100;
  while (next > 18000) next -= 36000;
  while (next <= -18000) next += 36000;
  return next;
}
