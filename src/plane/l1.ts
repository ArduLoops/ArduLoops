import type { Sample } from "../mav/types";

const G = 9.80665;
const RAD = Math.PI / 180;
/** AP_L1_Control: 0.3183099 = 1/pi. */
const INV_PI = 0.3183099;
/** Seconds back to compare with, to tell a loiter from a line. */
const LOOK_BACK = 1.5;

/** What L1 is doing, from NAV_CONTROLLER_OUTPUT and the ground velocity. Angles in degrees, distances in metres. */
export type L1Now = {
  /** line: update_waypoint. capture, circle: the two branches of update_loiter. */
  phase: "line" | "capture" | "circle";
  speed: number;
  course: number;
  l1m: number;
  /** Bearing to the L1 point (to the centre of the circle in a loiter). */
  bearing: number;
  /** From the ground velocity to the L1 point, + is to the right. */
  nu: number;
  /** Line: + is left of the track. Loiter: + is outside the circle. */
  xtrack: number;
  /** Bearing of the line itself. */
  track: number;
  /** The waypoint, or the centre of the circle. */
  target: { bearing: number; dist: number } | null;
  /** Metres to the circle's centre less the error; null on a line. */
  radius: number | null;
};

const num = (v: number | null | undefined): number | null => (v == null || !Number.isFinite(v) ? null : v);
export const wrap180 = (deg: number): number => ((((deg + 180) % 360) + 360) % 360) - 180;
const clamp = (v: number, lim: number): number => Math.max(-lim, Math.min(lim, v));

function nav(s: Sample) {
  const n = s.live_nums;
  const bearing = num(n?.["NAV_CONTROLLER_OUTPUT.nav_bearing"]);
  const target = num(n?.["NAV_CONTROLLER_OUTPUT.target_bearing"]);
  const xtrack = num(n?.["NAV_CONTROLLER_OUTPUT.xtrack_error"]);
  const vn = num(n?.["GLOBAL_POSITION_INT.vx"]);
  const ve = num(n?.["GLOBAL_POSITION_INT.vy"]);
  const period = num(s.params?.NAVL1_PERIOD);
  const damp = num(s.params?.NAVL1_DAMPING);
  if (bearing == null || target == null || xtrack == null || vn == null || ve == null || period == null || damp == null) return null;
  const speed = Math.hypot(vn, ve) / 100;
  if (speed < 3) return null;
  const course = Math.atan2(ve, vn) / RAD;
  return { bearing, target, xtrack, speed, course, damp, l1m: INV_PI * damp * period * speed, nu: wrap180(bearing - course) };
}

type Nav = NonNullable<ReturnType<typeof nav>>;

/** a = K · V² / L1 · sin(Nu), K = 4 · DAMPING². */
function lineAccel(n: Nav): number {
  return ((4 * n.damp * n.damp * n.speed * n.speed) / Math.max(n.l1m, 0.1)) * Math.sin(clamp(n.nu, 90) * RAD);
}

/** The formula's bank against the bank that was asked for. On a circle the autopilot uses another law, and they part. */
function formulaFits(n: Nav, s: Sample): boolean {
  const lim = num(s.params?.ROLL_LIMIT_DEG) ?? 45;
  const asked = num(s.tar);
  return asked == null || Math.abs(clamp(Math.atan(lineAccel(n) / G) / RAD, lim) - asked) <= 6;
}

/** Lateral acceleration L1 asks for, m/s². Off the line formula (a circle) it is read back from the bank: g · tan(nav_roll). */
export function l1Accel(s: Sample): number | null {
  const n = nav(s);
  if (!n) return null;
  if (formulaFits(n, s)) return lineAccel(n);
  return G * Math.tan(clamp(num(s.tar) ?? 0, 80) * RAD);
}

/**
 * In a loiter the message carries the bearing to the centre twice, and the distance less the error stays the
 * radius while the plane moves round. On a line it does not.
 */
function loiterRadius(n: Nav, s: Sample, buf: Sample[]): number | null {
  const dist = num(s.wp_dist);
  if (dist == null || dist <= 0 || Math.abs(wrap180(n.bearing - n.target)) > 1.5) return null;
  for (let i = buf.length - 1; i >= 0; i--) {
    if (s.t - buf[i].t < LOOK_BACK) continue;
    const old = nav(buf[i]);
    const dist0 = num(buf[i].wp_dist);
    if (!old || dist0 == null || buf[i].mode !== s.mode || Math.abs(wrap180(old.bearing - old.target)) > 1.5) return null;
    const moved = Math.abs(dist - dist0) > 3 || Math.abs(wrap180(n.bearing - old.bearing)) > 8;
    const r = dist - n.xtrack;
    return moved && r > 1 && Math.abs(r - (dist0 - old.xtrack)) <= 3 ? r : null;
  }
  return null;
}

export function l1Now(s: Sample, buf: Sample[]): L1Now | null {
  const n = nav(s);
  if (!n) return null;
  const radius = loiterRadius(n, s, buf);
  const dist = num(s.wp_dist);
  // The capture angle is held to 45°: AP_L1_Control limits sin(Nu1) to 0.7071.
  const nu1 = Math.asin(clamp(n.xtrack / Math.max(n.l1m, 0.1), 0.7071)) / RAD;
  return {
    phase: radius == null ? "line" : formulaFits(n, s) && n.xtrack > 0 ? "capture" : "circle",
    speed: n.speed,
    course: n.course,
    l1m: n.l1m,
    bearing: n.bearing,
    nu: n.nu,
    xtrack: n.xtrack,
    track: wrap180(n.bearing - nu1),
    target: dist != null && dist > 0 ? { bearing: n.target, dist } : null,
    radius,
  };
}
