import { outputFunctions } from "../lib/outputPlan";
import type { Sample } from "../mav/types";

const G = 9.80665;
const RAD = Math.PI / 180;

const num = (v: number | null | undefined): number | null => (v == null || !Number.isFinite(v) ? null : v);
const wrap180 = (deg: number): number => ((((deg + 180) % 360) + 360) % 360) - 180;

/** The speed a full throttle stick asks for, m/s (Mode::calc_speed_max). */
export function stickSpeedMax(params: Record<string, number>): number | null {
  const speed = num(params.CRUISE_SPEED);
  const thr = num(params.CRUISE_THROTTLE);
  if (speed == null || thr == null) return null;
  if (thr > 100 || thr < 5) return Math.min(100, speed);
  const max = num(params.SPEED_MAX);
  return Math.min(100, max != null && max > 0 ? max : (speed * 100) / thr);
}

/** Sideways acceleration limit, m/s² (AR_AttitudeControl::get_turn_lat_accel_max). */
export function lateralMax(params: Record<string, number>): number | null {
  const g = num(params.ATC_TURN_MAX_G);
  return g == null ? null : Math.max(g, 0.1) * G;
}

/** What a full steering stick asks for in STEERING at this speed, m/s²: v² / TURN_RADIUS, up to the limit. */
export function steeringAccelMax(params: Record<string, number>, speed: number): number | null {
  const lim = lateralMax(params);
  const r = num(params.TURN_RADIUS);
  if (lim == null || r == null) return null;
  return Math.min(Math.max((speed * speed) / Math.max(r, 0.1), 0.1), lim);
}

/** The sideways acceleration of the turn the vehicle is in, m/s²: speed × turn rate. */
export function lateralNow(s: Sample): number | null {
  const v = num(s.spd) ?? num(s.gspd);
  const r = num(s.yaw_rate);
  return v == null || r == null ? null : v * r * RAD;
}

/** A servo turns the wheels, the rudder or the motor: k_steering is on an output. */
export function hasSteering(params: Record<string, number>): boolean {
  return outputFunctions(params).includes(26);
}

/** The throttle channel of a stick from −1 to 1. It stops at the channel's trim, wherever that is: 1500 is almost half ahead for a stick that rests low. */
export function throttlePwm(params: Record<string, number>, at: number): number {
  const trim = num(params[`RC${Math.round(num(params.RCMAP_THROTTLE) ?? 3)}_TRIM`]) ?? 1500;
  const rest = trim >= 800 && trim <= 2200 ? trim : 1500;
  const v = Math.max(-1, Math.min(1, at));
  return Math.round(rest + v * (v < 0 ? rest - 1000 : 2000 - rest));
}

/** How much of the steering reaches the wheel at this speed (AP_MotorsUGV::output_regular); 1 when it is not reduced, as on skid steering and omni wheels. */
export function steeringScale(params: Record<string, number>, speed: number | null): number {
  if (!hasSteering(params)) return 1;
  const base = num(params.MOT_SPD_SCA_BASE) ?? 0;
  const v = Math.abs(speed ?? 0);
  return base > 0 && v > base && !((num(params.MOT_VEC_ANGLEMAX) ?? 0) > 0) ? base / v : 1;
}

/** Where the rover is on its route, from NAV_CONTROLLER_OUTPUT. Angles in degrees, distances in metres. */
export type RouteNow = {
  target: { bearing: number; dist: number };
  /** The heading the autopilot asks for; null when the message has none. */
  want: number | null;
  /** + is left of the line. */
  xtrack: number;
  /** Bearing of the line; null when the mode drives to a point, not along a line. */
  track: number | null;
};

/** Modes that follow a line between two points. */
const LINE = new Set(["AUTO", "GUIDED", "RTL", "SMART_RTL"]);

export function routeNow(s: Sample): RouteNow | null {
  const bearing = num(s.live_nums?.["NAV_CONTROLLER_OUTPUT.target_bearing"]);
  const dist = num(s.wp_dist);
  const xtrack = num(s.xtrack);
  if (bearing == null || dist == null || xtrack == null) return null;
  const line = LINE.has(s.mode) && dist > 0.5;
  // The line runs through the waypoint, and the vehicle is `xtrack` metres off it.
  const off = Math.asin(Math.max(-1, Math.min(1, xtrack / Math.max(dist, 0.1)))) / RAD;
  return { target: { bearing, dist }, want: num(s.nav_hdg), xtrack, track: line ? wrap180(bearing - off) : null };
}
