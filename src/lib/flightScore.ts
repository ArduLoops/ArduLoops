/** The flight score of /logs/local (src-tauri/src/dflog/score.rs) in words, and parameter changes by what they are about. */

type Tr = (key: string, vars?: Record<string, string | number>) => string;

export type PartId = "pid" | "filters" | "vibration" | "motors";
export type ScorePart = {
  id: PartId;
  score: number;
  /** The measure that costs this part the most, its value, and the value at the edge of this vehicle's good zone. */
  metric: "angle" | "rate" | "noise" | "level" | "clips" | "imbalance" | "limit" | "surface_noise" | "surface_trim" | "surface_limit";
  value: number;
  good: number;
  at: string | number | null;
};
export type FlightScore = { score: number; good: number; bad: number; parts: ScorePart[]; crashed: boolean };
export type ParamChange = { name: string; from: number; to: number };
export type Change = { since: string; since_onboard: number | null; count: number; params: ParamChange[]; firmware: { from: string; to: string } | null };

export const PARTS: PartId[] = ["pid", "filters", "vibration", "motors"];
const PART_LABEL: Record<PartId, string> = { pid: "PID", filters: "Filters", vibration: "Vibration", motors: "Motors" };
/** A plane's log is judged by its control surfaces where a copter's is by its motors. */
export const partLabel = (id: PartId, score?: FlightScore | null): string =>
  id === "motors" && score?.parts.some((part) => part.metric.startsWith("surface_")) ? "Servos" : PART_LABEL[id];

/** How a rate loop answered its target, measured by the PID review. It is beside the score: most flights have no moves to measure it by. */
export type AxisResponse = {
  axis: "roll" | "pitch" | "yaw" | "steering" | "speed";
  /** How the gains of this loop are named, such as "ATC_RAT_PIT_". */
  gains: string;
  /** "short" is a rover's: its feed-forward is far off, and it gets `reach_pct` of what was asked. */
  pace: "swings" | "slow" | "sound" | "short" | null;
  /** The zone of the overshoot, by the same damping as the score. A slow loop is at most fair. */
  zone?: Zone;
  rise_ms?: number | null;
  overshoot_pct?: number | null;
  reach_pct?: number;
  /** Why it is not measured: the log is too slow, the log has breaks, or there were no moves. */
  why?: "rate" | "gaps" | "moves";
};

export type Zone = "good" | "fair" | "bad";
const ZONE_WORD: Record<Zone, string> = { good: "Good", fair: "Fair", bad: "Poor" };
export const zoneOf = (score: number, limits: { good: number; bad: number }): Zone => (score >= limits.good ? "good" : score >= limits.bad ? "fair" : "bad");

/** The score as a word. The number itself is not shown: it reads as a mark out of 100, which no real flight can get. */
export const scoreWord = (score: number, limits: { good: number; bad: number }): string => ZONE_WORD[zoneOf(score, limits)];

const short = (value: number): number => +value.toFixed(value < 1 ? 2 : 1);

/** What the flight measured for a part: "1.2° of angle error left (pitch)". */
export function partValue(part: ScorePart, t: Tr): string {
  const v = short(part.value);
  const axis = typeof part.at === "string" ? ` (${t(part.at)})` : "";
  switch (part.metric) {
    case "angle": return t("{v}° of angle error left", { v }) + axis;
    case "rate": return t("{v}°/s of turning nobody asked for", { v }) + axis;
    case "noise": return t("{v}% noise in the motor commands", { v }) + axis;
    case "surface_noise": return t("{v}% noise in the surface commands", { v }) + axis;
    case "level": return t("{v} m/s² of vibration", { v });
    case "clips": return t("accelerometer clipping: {v}", { v });
    case "imbalance": return t("the motors work {v}% apart", { v });
    case "limit": return t("a motor was at its limit {v}% of the time", { v });
    case "surface_trim": return t("{v}% off centre on average", { v }) + axis;
    case "surface_limit": return t("at its limit {v}% of the time", { v }) + axis;
  }
}

function withUnit(value: number, metric: ScorePart["metric"], t: Tr): string {
  const unit = metric === "angle" ? "°" : metric === "rate" ? t("°/s") : metric === "level" ? ` ${t("m/s²")}` : metric === "clips" ? "" : "%";
  return `${short(value)}${unit}`;
}

/** The edge of the good zone for that measure on this vehicle: "good up to 1.4°". */
export const partLimit = (part: ScorePart, t: Tr): string => t("good up to {v}", { v: withUnit(part.good, part.metric, t) });

export const weakest = (score: FlightScore): ScorePart => score.parts.reduce((low, part) => (part.score < low.score ? part : low));

/** What was measured of a loop: "overshoots its target by 59%". */
function paceText(r: AxisResponse, t: Tr): string {
  const time = { v: Math.round(r.rise_ms ?? 0) };
  if (r.pace === "short") return t("reaches {v}% of its target", { v: Math.round(r.reach_pct ?? 0) });
  if (r.pace === "slow") return t("answers slowly, in {v} ms", time);
  if (r.zone !== "good") return t("overshoots its target by {v}%", { v: Math.round(r.overshoot_pct ?? 0) });
  return r.rise_ms == null ? t("follows its target") : t("answers in {v} ms and does not overshoot", time);
}

export const WHY = {
  rate: "not measured, the log is written too slowly for it",
  gaps: "not measured, the log has breaks",
  moves: "not measured, too few sharp stick moves",
};

/** The response in one line: the measured axes first, then the others by what was missing. */
export function responseText(response: AxisResponse[], t: Tr): string {
  const parts = response.filter((r) => r.pace).map((r) => `${t(r.axis)} ${paceText(r, t)}`);
  for (const why of ["rate", "gaps", "moves"] as const) {
    const axes = response.filter((r) => !r.pace && r.why === why);
    if (axes.length) parts.push(axes.length === response.length ? t(WHY[why]) : `${axes.map((r) => t(r.axis)).join(", ")}: ${t(WHY[why])}`);
  }
  return parts.join(" · ");
}

const RANK: Record<Zone, number> = { bad: 0, fair: 1, good: 2 };
/** The worst axis measured in the flight. */
export const responseZone = (response: AxisResponse[]): Zone | null =>
  response.reduce<Zone | null>((low, r) => (r.zone && (!low || RANK[r.zone] < RANK[low]) ? r.zone : low), null);
export const zoneWord = (zone: Zone): string => ZONE_WORD[zone];

/** Parameters that change how a rate loop answers, beside the loop's own gains. */
const LOOP_FILTERS = /^(INS_(GYRO_FILTER|HNT)|FILT\d|SCHED_LOOP_RATE)/;
const LOOP_MOTORS = /^(Q_M|MOT)_(THST_EXPO|SPIN_|BAT_VOLT_|PWM_|SPD_SCA_|STR_THR_MIX|THST_ASYM)/;
/** A rover's speed loop takes its feed forward from the cruise pair, and brakes and accelerates by these. */
const LOOP_SPEED = /^(CRUISE_|ATC_(ACCEL|DECEL)_MAX|ATC_BRAKE)/;

/**
 * The last measured response of one axis. It belongs to the tune and not to a flight, so it holds until a parameter
 * of the loop changes.
 */
export type AxisTune = {
  axis: AxisResponse["axis"];
  response: AxisResponse;
  /** The flight that measured it, as an index in the list. */
  from: number;
  /** The parameters of the loop that differ since then. */
  changed: ParamChange[];
  /** The loop is not the one that was measured, or it can be: more parameters changed than the log rows carry. */
  stale: boolean;
};

/** The measured axes. `flights`: the newest first, each with what changed before it. */
export function tuneOf(flights: { change?: Change; response: AxisResponse[] }[]): AxisTune[] {
  return (["roll", "pitch", "yaw", "steering", "speed"] as const).flatMap((axis) => {
    const net = new Map<string, ParamChange>();
    let unsure = false;
    for (const [from, flight] of flights.entries()) {
      const response = flight.response.find((r) => r.axis === axis && r.pace);
      if (response) {
        const ofLoop = (name: string) => (name.startsWith(response.gains) && !name.endsWith("IMAX")) || LOOP_FILTERS.test(name) || LOOP_MOTORS.test(name) || (axis === "speed" && LOOP_SPEED.test(name));
        const changed = [...net.values()].filter((p) => p.from !== p.to && ofLoop(p.name));
        return [{ axis, response, from, changed, stale: unsure || changed.length > 0 }];
      }
      if (!flight.change) continue;
      // Going back in time: the newest value stays, the old one is replaced by an older one.
      for (const p of flight.change.params) net.set(p.name, { name: p.name, from: p.from, to: net.get(p.name)?.to ?? p.to });
      unsure ||= flight.change.count > flight.change.params.length;
    }
    return [];
  });
}

/** "pitch overshoots its target by 59%". */
export const tuneText = (tune: AxisTune, t: Tr): string => `${t(tune.axis)} ${paceText(tune.response, t)}`;

/**
 * One line on a flight: its weak part, else what moved since the flight before, else that all is good. The response
 * of the loops is not here: it belongs to the tune. `clean`: the log tools ran and found nothing to act on.
 */
export function verdict(score: FlightScore, before: FlightScore | null, clean: boolean, t: Tr): string {
  if (score.crashed) return t("Ended in a crash.");
  const weak = weakest(score);
  if (weak.score < score.good) return `${t(partLabel(weak.id, score))}: ${partValue(weak, t)}, ${partLimit(weak, t)}.`;
  const good = t(score.parts.length === PARTS.length ? "All four parts are good." : "Everything this log measured is good.");
  const moved = before && !before.crashed ? score.score - before.score : 0;
  if (before && Math.abs(moved) >= 5) {
    const shifts = score.parts.flatMap((part) => {
      const was = before.parts.find((p) => p.id === part.id);
      return was ? [{ part, was, by: part.score - was.score }] : [];
    });
    const top = shifts.filter((s) => Math.sign(s.by) === Math.sign(moved)).sort((a, b) => Math.abs(b.by) - Math.abs(a.by))[0];
    if (top) {
      const { part, was } = top;
      // The old value only when it is the same measure and it moved the way the score did.
      const from = was.metric === part.metric && Math.sign(short(was.value) - short(part.value)) === Math.sign(moved) ? `, ${t("it was {v}", { v: withUnit(was.value, was.metric, t) })}` : "";
      return `${t(moved > 0 ? "Better than the flight before." : "Good, but below the flight before.")} ${t(partLabel(part.id, score))}: ${partValue(part, t)}${from}.`;
    }
  }
  return clean ? `${good} ${t("Nothing to fix.")}` : good;
}

const GROUPS: { label: string; test: RegExp }[] = [
  { label: "PID", test: /^(Q_A|ATC)_|^(Q_P|PSC)_|^AUTOTUNE_|^CRUISE_/ },
  { label: "Filters", test: /^INS_(HNTC|GYRO_FILTER|ACCEL_FILTER)|^FFT_/ },
  { label: "Motors", test: /^(Q_M|MOT|SERVO|ESC|H)_|^SERVO\d/ },
  { label: "Battery", test: /^BATT/ },
  { label: "Compass", test: /^COMPASS_/ },
  { label: "Accelerometer", test: /^INS\d?_ACC\d?(OFFS|SCAL)|^AHRS_TRIM/ },
  { label: "Position and modes", test: /^(WPNAV|LOIT|RTL|EK2|EK3|AHRS|GPS|FLTMODE|PHLD|LAND|PILOT|WP|CIRCLE|GUID|SIMPLE|SUPER_SIMPLE|FLOW|RNGFND|MODE|INITIAL_MODE|SRTL|CIRC_|TURN_|ACRO_|SPEED_MAX|FOLL|DOCK)/ },
  { label: "Safety", test: /^(FS|FENCE|ARMING|DISARM|BRD_SAFETY)/ },
  { label: "Logging", test: /^(LOG|INS_LOG|INS_RAW_LOG)_/ },
  { label: "Telemetry", test: /^(MAV\d*|SR\d|SERIAL\d)_/ },
];
const OTHER = "Other";

/** The changed parameters by what they are about, in a fixed order, tuning first. */
export function changeGroups(params: ParamChange[]): { label: string; params: ParamChange[] }[] {
  const by = new Map<string, ParamChange[]>();
  for (const param of params) {
    const label = GROUPS.find((group) => group.test.test(param.name))?.label ?? OTHER;
    by.set(label, [...(by.get(label) ?? []), param]);
  }
  return [...GROUPS.map((group) => group.label), OTHER].flatMap((label) => (by.has(label) ? [{ label, params: by.get(label)! }] : []));
}

export const paramText = (value: number): string => String(+value.toPrecision(6));

export const hasChange = (change: Change | undefined): change is Change => !!change && (change.count > 0 || !!change.firmware);

/** What changed between two flights in one line: the parameters themselves when few, else how many of each group. */
export function changeText(change: Change, t: Tr): string {
  const parts = change.firmware ? [t("firmware {from} → {to}", change.firmware)] : [];
  if (change.count <= 2) parts.push(...change.params.map((p) => `${p.name} ${paramText(p.from)} → ${paramText(p.to)}`));
  else if (change.count > change.params.length) parts.push(t("{n} params", { n: change.count }));
  else parts.push(...changeGroups(change.params).map((group) => `${t(group.label)} ${group.params.length}`));
  return parts.join(" · ");
}
