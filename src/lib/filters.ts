// The filters ArduPilot puts around a rate PID, computed the way the firmware does, for the scheme's
// filter view: magnitude response, delay at low frequency and a sample signal before and after.
//   AC_PID FLTT / FLTE / FLTD: first-order low-pass at the loop rate (calc_lowpass_alpha_dt).
//   INS_GYRO_FILTER: two-pole Butterworth biquad at the gyro rate (LowPassFilter2p).
//   INS_HNTCH_*: notch biquads at the base frequency and its harmonics (NotchFilter, HarmonicNotchFilter).

/** A biquad section: y = (b0 x + b1 x1 + b2 x2 − a1 y1 − a2 y2), a0 = 1. */
export type Biquad = { b0: number; b1: number; b2: number; a1: number; a2: number };

export type FilterSpec =
  | { kind: "lpf1"; hz: number; fs: number }
  | { kind: "lpf2"; hz: number; fs: number }
  | {
      kind: "notch";
      hz: number;
      bw: number;
      att: number;
      harmonics: number;
      fs: number;
      /**
       * A tracking notch (INS_HNTCH_MODE ≠ 0 and REF > 0) moves its centre in flight; hz is then the
       * hover frequency. lo = FREQ·FM_RAT (it never goes lower); hi = full throttle, throttle mode only.
       */
      track?: { src: "throttle" | "RPM" | "ESC" | "FFT"; lo: number; hi?: number };
    };

const PASS: Biquad = { b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 };

/** AC_PID: alpha = dt / (dt + 1 / (2π fc)); y += alpha (x − y). 0 Hz is pass-through. */
export function lpf1(hz: number, fs: number): Biquad {
  if (!(hz > 0)) return PASS;
  const dt = 1 / fs;
  const a = dt / (dt + 1 / (2 * Math.PI * hz));
  return { b0: a, b1: 0, b2: 0, a1: -(1 - a), a2: 0 };
}

/** LowPassFilter2p (DigitalBiquadFilter::compute_params), cutoff capped at 0.4 fs. */
export function lpf2(hz: number, fs: number): Biquad {
  if (!(hz > 0)) return PASS;
  const fc = Math.min(hz, fs * 0.4);
  const ohm = Math.tan(Math.PI / (fs / fc));
  const c = 1 + 2 * Math.cos(Math.PI / 4) * ohm + ohm * ohm;
  const b0 = (ohm * ohm) / c;
  return { b0, b1: 2 * b0, b2: b0, a1: (2 * (ohm * ohm - 1)) / c, a2: (1 - 2 * Math.cos(Math.PI / 4) * ohm + ohm * ohm) / c };
}

/** NotchFilter::calculate_A_and_Q + init_with_A_and_Q. */
export function notch(hz: number, bw: number, att: number, fs: number): Biquad {
  if (!(hz > 0.5 * bw) || !(hz < 0.5 * fs)) return PASS;
  const A = 10 ** (-att / 40);
  const octaves = Math.log2(hz / (hz - bw / 2)) * 2;
  const Q = Math.sqrt(2 ** octaves) / (2 ** octaves - 1);
  const w = (2 * Math.PI * hz) / fs;
  const alpha = Math.sin(w) / (2 * Q);
  const a0 = 1 + alpha;
  return {
    b0: (1 + alpha * A * A) / a0,
    b1: (-2 * Math.cos(w)) / a0,
    b2: (1 - alpha * A * A) / a0,
    a1: (-2 * Math.cos(w)) / a0,
    a2: (1 - alpha) / a0,
  };
}

/** The biquads of one filter block; a harmonic notch puts one notch on each harmonic bit. */
export function sections(f: FilterSpec): Biquad[] {
  if (f.kind === "lpf1") return [lpf1(f.hz, f.fs)];
  if (f.kind === "lpf2") return [lpf2(f.hz, f.fs)];
  const out: Biquad[] = [];
  for (let n = 1; n <= 16; n++) {
    if (!(f.harmonics & (1 << (n - 1)))) continue;
    // HarmonicNotchFilter widens each harmonic's bandwidth with its frequency.
    if (f.hz * n < 0.5 * f.fs) out.push(notch(f.hz * n, f.bw * n, f.att, f.fs));
  }
  return out.length ? out : [PASS];
}

/** Complex response of the sections at frequency f (Hz). */
function response(bq: Biquad[], f: number, fs: number): { re: number; im: number } {
  const w = (2 * Math.PI * f) / fs;
  let re = 1;
  let im = 0;
  for (const q of bq) {
    // H(e^jw) = (b0 + b1 e^-jw + b2 e^-2jw) / (1 + a1 e^-jw + a2 e^-2jw)
    const nr = q.b0 + q.b1 * Math.cos(w) + q.b2 * Math.cos(2 * w);
    const ni = -q.b1 * Math.sin(w) - q.b2 * Math.sin(2 * w);
    const dr = 1 + q.a1 * Math.cos(w) + q.a2 * Math.cos(2 * w);
    const di = -q.a1 * Math.sin(w) - q.a2 * Math.sin(2 * w);
    const d = dr * dr + di * di;
    const hr = (nr * dr + ni * di) / d;
    const hi = (ni * dr - nr * di) / d;
    const r = re * hr - im * hi;
    im = re * hi + im * hr;
    re = r;
  }
  return { re, im };
}

/** Gain in dB at f. */
export function gainDb(f: FilterSpec, hz: number): number {
  const { re, im } = response(sections(f), hz, f.fs);
  return 20 * Math.log10(Math.max(1e-6, Math.hypot(re, im)));
}

/** The frequency the delay is quoted at: near where a rate loop crosses over, where lag costs margin. */
export const DELAY_HZ = 10;

/** Delay (ms) the filter adds at `hz`: phase delay. */
export function delayMs(f: FilterSpec, hz = DELAY_HZ): number {
  const { re, im } = response(sections(f), hz, f.fs);
  return (-Math.atan2(im, re) / (2 * Math.PI * hz)) * 1000;
}

/** Centre frequencies of a notch block (one per harmonic bit), for drawing the exact dips. */
export function centres(f: FilterSpec): number[] {
  if (f.kind !== "notch" || !(f.hz > 0)) return [];
  const out: number[] = [];
  for (let n = 1; n <= 16; n++) if (f.harmonics & (1 << (n - 1)) && f.hz * n < 0.5 * f.fs) out.push(f.hz * n);
  return out;
}

/** Runs a signal through the filter, sample by sample, as the firmware does. */
export function run(f: FilterSpec, x: number[]): number[] {
  let y = x;
  for (const q of sections(f)) {
    const out: number[] = new Array(y.length);
    let x1 = y[0] ?? 0;
    let x2 = x1;
    // Start settled on the first sample, like the firmware's reset to the input.
    const dc = (q.b0 + q.b1 + q.b2) / (1 + q.a1 + q.a2);
    let y1 = x1 * dc;
    let y2 = y1;
    for (let n = 0; n < y.length; n++) {
      const v = q.b0 * y[n] + q.b1 * x1 + q.b2 * x2 - q.a1 * y1 - q.a2 * y2;
      x2 = x1;
      x1 = y[n];
      y2 = y1;
      y1 = v;
      out[n] = v;
    }
    y = out;
  }
  return y;
}

/** Lead-in run through the filter and dropped, so the shown part has no start-up transient. */
const LEAD_S = 0.4;

/**
 * A sample input for the view: a smooth stick move (a 1.5 Hz swing) plus noise. For a low-pass
 * the noise is broadband vibration; for a notch it is a motor tone at the notch frequency.
 * Seeded, so the picture does not flicker between renders. `out` is the settled filter output.
 */
export function sampleSignal(f: FilterSpec, seconds = 0.8): { t: number[]; clean: number[]; noisy: number[]; out: number[] } {
  const all = rawSignal(f, seconds + LEAD_S);
  const out = run(f, all.noisy);
  const k = all.t.length - Math.round(seconds * f.fs);
  return { t: all.t.slice(k).map((s) => s - LEAD_S), clean: all.clean.slice(k), noisy: all.noisy.slice(k), out: out.slice(k) };
}

function rawSignal(f: FilterSpec, seconds: number): { t: number[]; clean: number[]; noisy: number[] } {
  const fs = f.fs;
  const n = Math.round(seconds * fs);
  let seed = 7;
  const rnd = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647 - 0.5;
  };
  const t: number[] = [];
  const clean: number[] = [];
  const noisy: number[] = [];
  const tone = f.kind === "notch" ? f.hz : 0;
  for (let i = 0; i < n; i++) {
    const s = i / fs;
    const move = Math.sin(2 * Math.PI * 1.5 * s);
    const noise =
      tone > 0
        ? 0.35 * Math.sin(2 * Math.PI * tone * s) + 0.15 * Math.sin(2 * Math.PI * 2 * tone * s + 0.7)
        : 0.22 * Math.sin(2 * Math.PI * 47 * s) + 0.18 * Math.sin(2 * Math.PI * 83 * s + 1.1) + 0.35 * rnd();
    t.push(s);
    clean.push(move);
    noisy.push(move + noise);
  }
  return { t, clean, noisy };
}
