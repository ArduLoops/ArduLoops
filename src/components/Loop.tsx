import "./Loop.css";
import { useState } from "react";
import { GYRO_LPF, GYRO_NOTCH, pidTerms, type Gain, type NodeDef } from "../lib/gains";
import { t, useT } from "../i18n/i18n";
import { axisTar, axisView, remapGainKey, wrap180, type Axis } from "../mav/axis";
import { LoopLiveBox, LoopPidBlock, LoopSumBlock, LoopFrame, loopBoxHit, type LoopMark } from "./LoopPids";
import { SchemeKey, SchemeKnobs, loopCls, schemeHit } from "./SchemeKnobs";
import { GainRow, fmtGain, liveGain, paramOf, paramUi } from "./GainRow";
import { getLatest, isPaused } from "../mav/store";
import { usePicked, useVehicle } from "../mav/view";
import type { Vehicle } from "../lib/vehicle";
import { liveSet, vehicleNodes } from "../lib/watch";
import { hasSteering, steeringScale } from "../rover/drive";
import type { Sample } from "../mav/types";
import { PaneHead } from "./Studio";
import { FilterView } from "./FilterView";
import { GainPresets } from "./GainPresets";
import type { FilterSpec } from "../lib/filters";
import { planeAngleGain, sqrtController } from "../lib/controlMath";
import { ModelTag } from "./ModelTag";
import { SqrtCurve, SqrtPBlock, angleSqrtLimits } from "./SqrtCurve";
import { EkfBlock, YawImbalance } from "./LoopChecks";

const COL = {
  ink: "#e8eef4",
  dim: "#8b98a8",
  cyan: "#4fc3f7",
  amber: "#ffb74d",
  white: "rgba(255,255,255,0.92)",
  gray: "#6b7884",
  panel: "#1a1e24",
  line: "#3a4652",
  hot: "#ef5350",
};

function fmt(v: number | null, d: number): string {
  if (v == null || Number.isNaN(v)) return "—";
  return v.toFixed(d);
}

const EMPTY_PARAMS: Record<string, number> = {};

/** The loop shown when the selection has none of its own. */
const DEFAULT_NODE: Record<Vehicle, string> = { copter: "atc_rat", plane: "rll_rate", rover: "str_rate" };

function closedKey(vehicle: Vehicle, s: Sample): string {
  return [...liveSet(vehicle, s)].sort().join(",");
}

function gainOf(node: NodeDef, letter: "P" | "I" | "D", s: Sample, axis: Axis): { text: string; key: string; v: number | null } | null {
  const g = node.gains.find((x) => x.label.replace(/^ANG\s+/i, "").trim() === letter);
  if (!g) return null;
  const key = remapGainKey(g.key, axis);
  const v = paramOf(s, key);
  return { key, text: v == null ? "—" : fmtGain(g, v, key), v };
}

function extraOf(
  node: NodeDef,
  label: string,
  s: Sample,
  axis: Axis,
): { g: Gain; key: string; text: string; v: number | null } | null {
  const g = node.extras?.find((x) => x.label === label) ?? node.gains.find((x) => x.label === label);
  if (!g) return null;
  const { name } = liveGain(g, s, axis);
  const v = paramUi(s, g, axis);
  return { g, key: name, text: v == null ? "—" : fmtGain(g, v, name), v };
}

type Wire = {
  ref: number | null;
  act: number | null;
  unit: string;
  digits: number;
  refName: string;
  actName: string;
  refColor: string;
  outName: string;
  outUnit?: string;
  pTerm: number | null;
  iTerm: number | null;
  dTerm: number | null;
  /** Feed-forward from telemetry, when the vehicle reports it. */
  ffTerm?: number | null;
  /** A heading: its error is the shorter way round. */
  wrap?: boolean;
};

function errorOf(w: Wire): number | null {
  if (w.ref == null || w.act == null || Number.isNaN(w.ref) || Number.isNaN(w.act)) return null;
  return w.wrap ? wrap180(w.ref - w.act) : w.ref - w.act;
}

/** The loops of a rover. Its position loop works on a moving target; telemetry has only the distance off the line. */
function roverWires(id: string, s: Sample): Wire | null {
  const none = { refColor: COL.amber, pTerm: null, iTerm: null, dTerm: null };
  switch (id) {
    case "str_rate":
      return { ...none, ref: s.yaw_des, act: s.yaw_rate, unit: t("°/s"), digits: 1, refName: t("rate command"), actName: t("actual rate"), outName: t("steering"), pTerm: s.yaw_p, iTerm: s.yaw_i, dTerm: s.yaw_d, ffTerm: s.yaw_ff };
    case "speed":
      return { ...none, ref: s.spd_des ?? null, act: s.spd ?? s.gspd ?? null, unit: t("m/s"), digits: 2, refName: t("speed target"), actName: t("actual speed"), outName: t("throttle"), pTerm: s.spd_p ?? null, iTerm: s.spd_i ?? null, dTerm: s.spd_d ?? null, ffTerm: s.spd_ff };
    case "bal":
      return { ...none, ref: s.pitch_des, act: s.pitch, unit: "°", digits: 1, refName: t("lean target"), actName: t("actual lean"), outName: t("throttle"), pTerm: s.pitch_p, iTerm: s.pitch_i, dTerm: s.pitch_d };
    case "hdg":
      return { ...none, ref: s.nav_hdg ?? null, act: s.yaw, unit: "°", digits: 0, refName: t("heading target"), actName: t("heading"), outName: t("desired rate"), wrap: true };
    case "pos":
      return { ...none, ref: s.xtrack == null ? null : 0, act: s.xtrack ?? null, unit: "m", digits: 2, refName: t("the line"), actName: t("off the line"), outName: t("desired speed"), outUnit: t("m/s") };
    case "vel":
      return { ...none, ref: null, act: null, unit: t("m/s"), digits: 2, refName: t("speed target"), actName: t("NE vel"), outName: t("accel NE"), outUnit: t("m/s²") };
    default:
      return null;
  }
}

function wiresOf(node: NodeDef, s: Sample, axis: Axis): Wire {
  const rover = roverWires(node.id, s);
  if (rover) return rover;
  if (node.id === "psc_d_pos") {
    return {
      ref: s.alt_tar ?? null,
      act: s.alt,
      unit: "m",
      digits: 2,
      refName: t("altitude target"),
      actName: t("AGL"),
      refColor: COL.amber,
      outName: t("desired Vd"),
      outUnit: t("m/s"),
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  if (node.id === "psc_d_vel") {
    return {
      ref: s.climb_des ?? null,
      act: s.climb,
      unit: t("m/s"),
      digits: 2,
      refName: t("climb target"),
      actName: t("climb Act"),
      refColor: COL.amber,
      outName: t("desired ad"),
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  if (node.id === "psc_d_acc") {
    return {
      ref: null,
      act: null,
      unit: t("m/s²"),
      digits: 2,
      refName: t("accel target"),
      actName: t("accel Act"),
      refColor: COL.amber,
      outName: t("throttle"),
      outUnit: "%",
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  if (node.id === "psc_ne_pos") {
    return {
      ref: null,
      act: null,
      unit: "m",
      digits: 2,
      refName: t("NE target"),
      actName: t("NE pos"),
      refColor: COL.amber,
      outName: t("desired Vxy"),
      outUnit: t("m/s"),
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  if (node.id === "psc_ne_vel") {
    return {
      ref: null,
      act: null,
      unit: t("m/s"),
      digits: 2,
      refName: t("speed target"),
      actName: t("NE vel"),
      refColor: COL.amber,
      outName: t("accel NE"),
      outUnit: t("m/s²"),
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  const v = axisView(s, axis === "d" && node.inner ? "roll" : axis);
  if (node.id === "atc_rat" || node.id === "rll_rate" || node.id === "ptch_rate") {
    return {
      ref: v.des,
      act: v.rate,
      unit: t("°/s"),
      digits: 1,
      refName: t("rate command"),
      actName: t("actual rate"),
      refColor: COL.amber,
      outName: node.id === "ptch_rate" ? t("elevator") : node.id === "rll_rate" ? t("aileron") : t("torque"),
      pTerm: v.p,
      iTerm: v.i,
      dTerm: v.d,
    };
  }
  if (node.id === "atc_ang" || node.id === "rll_ang" || node.id === "ptch_ang") {
    const vv = node.id === "ptch_ang" ? axisView(s, "pitch") : node.id === "rll_ang" ? axisView(s, "roll") : v;
    const tarr = axisTar(vv);
    return {
      ref: tarr,
      act: vv.ang,
      unit: "°",
      digits: 1,
      refName: t("angle target"),
      actName: t("Actual {name}", { name: t(vv.name) }),
      refColor: COL.amber,
      outName: t("desired rate"),
      pTerm: null,
      iTerm: null,
      dTerm: null,
    };
  }
  return {
    ref: null,
    act: null,
    unit: t(node.unit),
    digits: 2,
    refName: t("setpoint"),
    actName: t("actual"),
    refColor: node.inner ? COL.cyan : COL.amber,
    outName: t("output"),
    pTerm: null,
    iTerm: null,
    dTerm: null,
  };
}

const HNTCH_MODE = ["fixed", "throttle", "RPM", "ESC", "FFT", "RPM2"] as const;

function notchOf(s: Sample): { on: boolean; ready: boolean; freq: string; bw: string; mode: string; live: string } {
  const en = paramOf(s, "INS_HNTCH_ENABLE");
  const freq = paramOf(s, "INS_HNTCH_FREQ");
  const bw = paramOf(s, "INS_HNTCH_BW");
  const mode = paramOf(s, "INS_HNTCH_MODE");
  const ready = en != null;
  const on = ready && en >= 0.5;
  const freqTxt = freq == null ? "—" : `${Math.round(freq)} Hz`;
  const bwTxt = bw == null ? "—" : `${Math.round(bw)} Hz`;
  const modeTxt = mode != null && mode >= 0 && mode < HNTCH_MODE.length ? HNTCH_MODE[Math.round(mode)] : "—";
  const live = !ready ? "—" : on ? `${freqTxt} · BW ${bwTxt}` : "off";
  return { on, ready, freq: freqTxt, bw: bwTxt, mode: modeTxt, live };
}

type FormRow = { name: string; tex: string; live: string; extra?: boolean };

/** Plane::calc_speed_scaler: surfaces move less as airspeed grows, clamped to the firmware's limits. */
function speedScaler(s: Sample): string {
  const ss = paramOf(s, "SCALING_SPEED");
  const v = s.aspd;
  if (ss == null || v == null || !(v > 0.5)) return "—";
  const min = paramOf(s, "AIRSPEED_MIN") ?? paramOf(s, "ARSPD_FBW_MIN") ?? 9;
  const max = paramOf(s, "AIRSPEED_MAX") ?? paramOf(s, "ARSPD_FBW_MAX") ?? 22;
  const k = Math.max(Math.min(0.5, ss / (2 * max)), Math.min(Math.max(2, ss / (0.7 * Math.max(min, 5))), ss / v));
  return t("{ss} / {v} → deflection × {k}", { ss: fmt(ss, 0), v: fmt(v, 1), k: fmt(k, 2) });
}

/** How a tracking notch moves (AP_Vehicle::update_dynamic_notch); undefined when it is fixed. */
function notchTrack(s: Sample): { src: "throttle" | "RPM" | "ESC" | "FFT"; lo: number; hi?: number } | undefined {
  const freq = paramOf(s, "INS_HNTCH_FREQ");
  const mode = Math.round(paramOf(s, "INS_HNTCH_MODE") ?? 0);
  const ref = paramOf(s, "INS_HNTCH_REF") ?? 0;
  if (!(freq && freq > 0) || mode === 0 || !(ref > 0)) return undefined;
  const lo = freq * (paramOf(s, "INS_HNTCH_FM_RAT") ?? 1);
  // Throttle mode: centre = FREQ·sqrt(throttle / REF), so full throttle gives FREQ / sqrt(REF).
  if (mode === 1) return { src: "throttle", lo, hi: freq / Math.sqrt(ref) };
  return { src: mode === 3 ? "ESC" : mode === 4 ? "FFT" : "RPM", lo };
}

function formulaRows(node: NodeDef, w: Wire, err: number | null, s: Sample, axis: Axis, extend: boolean): FormRow[] {
  const terms = pidTerms(node);
  const Kp = gainOf(node, "P", s, axis);
  const Ki = gainOf(node, "I", s, axis);
  const Kd = gainOf(node, "D", s, axis);
  const r = fmt(w.ref, w.digits);
  const y = fmt(w.act, w.digits);
  const eLive = fmt(err, Math.max(w.digits, 2));
  const yTex = w.act != null && w.act < 0 ? `(${y})` : y;
  const rows: FormRow[] = [
    {
      name: t("error"),
      tex: "e = r − y",
      live: w.ref == null || w.act == null ? `${w.unit}` : `${r} − ${yTex} = ${eLive} ${w.unit}`,
    },
  ];
  if (terms.includes("P") && !terms.includes("I") && !terms.includes("D")) {
    const prod =
      Kp?.v != null && err != null && !Number.isNaN(err)
        ? `${Kp.text} × ${eLive} = ${fmt(Kp.v * err, 2)} ${w.unit === "°" ? t("°/s") : w.outUnit ?? w.unit}`
        : "—";
    if (node.id === "atc_ang") {
      // AC_AttitudeControl: sqrt_controller, linear P near the target and √(2·a·e) beyond lim / P².
      const { p, a } = angleSqrtLimits(s.params ?? {}, axis);
      const live =
        p != null && err != null && !Number.isNaN(err)
          ? `${fmt(sqrtController(err, p, a), 1)} ${t("°/s")}`
          : "—";
      rows.push({ name: "P", tex: a > 0 ? "ω* = sqrt(e, P, a)" : "ω* = P · e", live });
    } else if (node.id === "rll_ang" || node.id === "ptch_ang") {
      const { p, a, fromTc } = planeAngleGain(s.params ?? {}, node.id);
      const live =
        p != null && err != null && !Number.isNaN(err)
          ? `${fromTc ? `P = 1 / TC = ${fmt(p, 1)}` : `P = ${fmt(p, 1)}`} → ${fmt(sqrtController(err, p, a), 2)} ${t("°/s")}`
          : "—";
      rows.push({ name: "P", tex: a > 0 ? "ω* = sqrt(e, P, a)" : "ω* = P · e", live });
    } else {
      rows.push({ name: "P", tex: node.id.startsWith("psc_") || node.id === "pos" ? t("v* = P · e near, √ far") : "ω* = P · e", live: prod });
    }
    if (extend) rows.push({ name: "HNTCH", tex: t("gyro IMU"), live: notchOf(s).live, extra: true });
    return rows;
  }
  const mix =
    node.id === "atc_rat"
      ? ` ${t("(−1…+1 mixer)")}`
      : node.id === "rll_rate" || node.id === "ptch_rate"
        ? ` ${t("(−1…+1 servo)")}`
        : node.id === "str_rate"
          ? ` ${t("(−1…+1 steering)")}`
          : node.id === "speed" || node.id === "bal"
            ? ` ${t("(−1…+1 throttle)")}`
            : "";
  if (terms.includes("P")) {
    const prod =
      w.pTerm != null
        ? fmt(w.pTerm, 3)
        : Kp?.v != null && err != null
          ? fmt(Kp.v * err, 3)
          : "—";
    rows.push({ name: "P", tex: "P = Kp · e", live: `${Kp?.text ?? "Kp"} × ${eLive} → ${prod}${mix}` });
  }
  if (terms.includes("I")) {
    rows.push({
      name: "I",
      tex: "I ← I + Ki · e · Δt",
      live: w.iTerm != null ? t("now {v}{mix}", { v: fmt(w.iTerm, 3), mix }) : `${Ki?.text ?? "Ki"} · e · Δt, |I| ≤ IMAX`,
    });
  }
  if (terms.includes("D")) {
    rows.push({
      name: "D",
      tex: extend && extraOf(node, "FLTD", s, axis) ? "D = Kd · LPF(de/dt)" : "D = Kd · de/dt",
      live: w.dTerm != null ? `${fmt(w.dTerm, 4)}${mix}` : `${Kd?.text ?? "Kd"} · de/dt`,
    });
  }
  if (node.id === "rll_rate" || node.id === "ptch_rate") rows.push({ name: t("scale"), tex: "SCALING_SPEED / V", live: speedScaler(s) });
  if (node.id === "str_rate" || node.id === "speed") {
    rows.push({
      name: "FF",
      tex: node.id === "speed" ? "FF = r · CRUISE_THROTTLE / CRUISE_SPEED" : "FF = Kff · r",
      live: w.ffTerm != null ? `${fmt(w.ffTerm, 3)}${mix}` : "—",
    });
  }
  if (node.id === "bal") {
    const k = paramOf(s, "ATC_BAL_PIT_FF");
    rows.push({ name: "FF", tex: "FF = PIT_FF · sin θ", live: k == null || w.act == null ? "—" : `${fmt(k * Math.sin((w.act * Math.PI) / 180), 3)}${mix}` });
  }
  if (node.id === "str_rate" && hasSteering(s.params ?? {})) {
    const v = s.spd ?? s.gspd;
    const k = steeringScale(s.params ?? {}, v);
    rows.push({ name: t("scale"), tex: "MOT_SPD_SCA_BASE / V", live: v == null ? "—" : k < 1 ? t("at {v} m/s → wheels × {k}", { v: fmt(v, 1), k: fmt(k, 2) }) : t("× 1: slower than MOT_SPD_SCA_BASE") });
  }
  if (terms.length > 1) {
    const ff = extraOf(node, "FF", s, axis);
    const ffLead = node.gains.some((g) => g.label === "FF") || w.ffTerm !== undefined;
    const u =
      w.pTerm != null && w.iTerm != null && w.dTerm != null
        ? `${fmt(w.pTerm + w.iTerm + w.dTerm + (w.ffTerm ?? 0), 3)}${mix}`
        : "P + I + D";
    rows.push({
      name: t("output"),
      tex: node.id === "speed" ? "u = P + I + D + FF" : (extend || ffLead) && ff ? "u = P + I + D + FF·r" : "u = P + I + D",
      live: u,
    });
  }
  if (extend) {
    for (const label of ["FLTT", "FLTE", "FLTD", "IMAX", "SMAX", "FF"] as const) {
      const x = extraOf(node, label, s, axis);
      if (!x) continue;
      const tex =
        label === "FLTT"
          ? "LPF(r)"
          : label === "FLTE"
            ? "LPF(e)"
            : label === "FLTD"
              ? "LPF(D)"
              : label === "IMAX"
                ? "|I| ≤ IMAX"
                : label === "SMAX"
                  ? "slew(P+D)"
                  : "FF · r";
      rows.push({ name: label, tex, live: x.text, extra: true });
    }
    rows.push({ name: "HNTCH", tex: t("gyro IMU"), live: notchOf(s).live, extra: true });
    const lp = paramOf(s, "INS_GYRO_FILTER");
    rows.push({ name: "GYRO LPF", tex: "LPF₂(ω)", live: lp == null ? "—" : lp > 0 ? `${Math.round(lp)} Hz` : "off", extra: true });
  }
  return rows;
}

function Box({
  x,
  y,
  w,
  h,
  stroke,
  title,
  sub,
  value,
  dashed,
  dim,
  picked,
  onPick,
  mark,
}: {
  x: number;
  y: number;
  w: number;
  h: number;
  stroke: string;
  title: string;
  sub?: string;
  value?: string;
  dashed?: boolean;
  dim?: boolean;
  picked?: boolean;
  onPick?: () => void;
  mark?: LoopMark;
}) {
  const kind: LoopMark | undefined = mark ?? (dashed ? "struct" : undefined);
  return (
    <g opacity={dim ? 0.45 : 1} {...loopBoxHit(onPick)}>
      <LoopFrame x={x} y={y} w={w} h={h} color={stroke} mark={kind} picked={picked} />
      <text x={x + w / 2} y={y + 16} textAnchor="middle" fill={COL.dim} fontSize="10">
        {title}
      </text>
      {value ? (
        <text x={x + w / 2} y={y + (sub ? 34 : 38)} textAnchor="middle" fill={stroke} fontSize="13" fontWeight="700">
          {value}
        </text>
      ) : null}
      {sub ? (
        <text x={x + w / 2} y={y + h - 10} textAnchor="middle" fill={COL.dim} fontSize="9">
          {sub}
        </text>
      ) : null}
    </g>
  );
}

function Pill({
  x,
  y,
  title,
  value,
  stroke,
  picked,
  onPick,
}: {
  x: number;
  y: number;
  title: string;
  value: string;
  stroke: string;
  picked?: boolean;
  onPick?: () => void;
}) {
  const w = 54;
  const h = 32;
  return (
    <g {...loopBoxHit(onPick)}>
      <LoopFrame x={x} y={y} w={w} h={h} rx={6} color={stroke} mark="later" picked={picked} />
      <text x={x + w / 2} y={y + 13} textAnchor="middle" fill={COL.dim} fontSize="9">
        {title}
      </text>
      <text x={x + w / 2} y={y + 25} textAnchor="middle" fill={stroke} fontSize="10" fontWeight="700">
        {value}
      </text>
    </g>
  );
}

/** Width of a filter block on the scheme. */
const CHIP = 58;
/** Filter blocks use the violet accent (--violet). */
const FILT = "#c4b5fd";

/** Block positions: the simple loop, and the extended one with the filters as blocks in the chain. */
const BASE = {
  vw: 900,
  want: { x: 12, w: 108 },
  fltt: 0,
  sumC: 158,
  err: { x: 196, w: 102 },
  flte: 0,
  pid: 322,
  fltd: 0,
  sum: { x: 508 },
  plant: { x: 650, w: 100 },
  act: { x: 764, w: 114 },
  notch: 0,
  glpf: 0,
};
const EXT = {
  vw: 1074,
  want: { x: 12, w: 100 },
  fltt: 124,
  sumC: 222,
  err: { x: 260, w: 100 },
  flte: 372,
  pid: 452,
  fltd: 636,
  sum: { x: 706 },
  plant: { x: 852, w: 96 },
  act: { x: 962, w: 100 },
  notch: 700,
  glpf: 520,
};

/** A filter as a block in the chain: its name, a sketch of its response, its frequency. */
function FilterChip({
  x,
  y,
  w,
  h,
  kind,
  label,
  value,
  off,
  picked,
  onPick,
}: {
  x: number;
  y: number;
  w: number;
  h: number;
  kind: "lpf" | "notch";
  label: string;
  value: string;
  off?: boolean;
  picked?: boolean;
  onPick?: () => void;
}) {
  const color = off ? COL.gray : FILT;
  const ix = x + w / 2 - 16;
  const iy = y + h / 2 - 3;
  const icon =
    kind === "lpf"
      ? `M ${ix} ${iy} L ${ix + 16} ${iy} Q ${ix + 22} ${iy} ${ix + 32} ${iy + 9}`
      : `M ${ix} ${iy} L ${ix + 12} ${iy} L ${ix + 16} ${iy + 10} L ${ix + 20} ${iy} L ${ix + 32} ${iy}`;
  return (
    <g {...loopBoxHit(onPick)}>
      <LoopFrame x={x} y={y} w={w} h={h} rx={8} color={color} mark="later" picked={picked} />
      <text x={x + w / 2} y={y + 12} textAnchor="middle" fill={COL.dim} fontSize="9">
        {label}
      </text>
      <path d={icon} fill="none" stroke={color} strokeWidth="1.6" strokeLinecap="round" opacity={off ? 0.6 : 1} />
      <text x={x + w / 2} y={y + h - 6} textAnchor="middle" fill={color} fontSize="10.5" fontWeight="700">
        {value}
      </text>
    </g>
  );
}

/** What to know about each loop of a rover, under its scheme. */
const ROVER_CAP: Record<string, string> = {
  str_rate: "FF does most of the work: it is the steering this vehicle needs per unit of turn rate. P and I correct what is left. The same angle of the wheels turns a fast rover more, so a rover with steered wheels gets less of the output above MOT_SPD_SCA_BASE.",
  speed: "The base throttle does most of the work: demanded speed × CRUISE_THROTTLE ÷ CRUISE_SPEED. P and I correct what is left: a slope, grass, a low battery.",
  bal: "This loop holds the lean, not the speed. The speed loop asks for a lean, and the vehicle drives to stay under its own weight.",
  hdg: "Only P: heading error × P is the turn rate, limited by ATC_STR_RAT_MAX and ATC_STR_ACC_MAX. The turn rate loop does the rest.",
  pos: "The controller works on the distance to a target that moves along the path. Telemetry has only the part across the line, so that is the error shown here.",
  vel: "This loop's numbers come only when GCS_PID_MASK has bits 64 and 128. They are in the log as PIDN and PIDE.",
};

export function Loop({
  sel,
  axis,
  embed,
  compact,
}: {
  sel: string | null;
  axis: Axis;
  embed?: boolean;
  compact?: boolean;
}) {
  const t = useT();
  const [extend, setExtend] = useState(false);
  const [pick, setPick] = useState<string | null>(null);
  const vehicle = useVehicle();
  const link = usePicked(
    (s) => ({
      ok: s.ok,
      mode: s.mode,
      closed: closedKey(vehicle, s),
    }),
    (a, b) => a.ok === b.ok && a.mode === b.mode && a.closed === b.closed,
  );
  const params = usePicked(
    (s) => s.params || EMPTY_PARAMS,
    (a, b) => {
      const ak = Object.keys(a);
      if (ak.length !== Object.keys(b).length) return false;
      for (const k of ak) if (a[k] !== b[k]) return false;
      return true;
    },
  );
  const s = { ...getLatest(), params };
  const plane = vehicle === "plane";
  const rover = vehicle === "rover";
  const nodes = vehicleNodes(vehicle);
  const node = nodes.find((n) => n.id === sel) ?? nodes.find((n) => n.id === DEFAULT_NODE[vehicle]) ?? nodes[0];
  // The PID sets write roll and pitch rate and angle, so they sit on those two loops only.
  const presetsHere = vehicle === "copter" && (node.id === "atc_rat" || node.id === "atc_ang") && (axis === "roll" || axis === "pitch");
  const terms = pidTerms(node);
  const w = wiresOf(node, s, axis);
  const err = errorOf(w);
  const regulator = terms.length > 0;
  const extras = node.extras ?? [];
  const paused = isPaused();
  const fltt = extraOf(node, "FLTT", s, axis);
  const flte = extraOf(node, "FLTE", s, axis);
  const fltd = extraOf(node, "FLTD", s, axis);
  const imax = extraOf(node, "IMAX", s, axis);
  const smax = extraOf(node, "SMAX", s, axis);
  const ff = extraOf(node, "FF", s, axis);
  const ffLead = node.gains.some((g) => g.label === "FF");
  // A rover's speed loop starts from the base throttle, and ATC_SPEED_FF adds to it.
  const base = node.id === "speed";
  const showFf = !!ff && (extend || ffLead || base);
  const cruise = { thr: paramOf(s, "CRUISE_THROTTLE"), spd: paramOf(s, "CRUISE_SPEED") };
  const ffText = base
    ? `${t("base throttle")} · r  ${cruise.thr == null || !cruise.spd ? "—" : t("{v}% per m/s", { v: fmt(cruise.thr / cruise.spd, 0) })}`
    : `FF · r  ${ff?.text ?? ""}`;
  const ffOn = base ? !!cruise.thr && !!cruise.spd : !!ff?.v && ff.v > 0;
  const notch = notchOf(s);
  const glpf = paramOf(s, "INS_GYRO_FILTER");
  const L = extend ? EXT : BASE;
  const actCx = L.act.x + L.act.w / 2;
  const split = extend && flte ? L.flte + CHIP : L.err.x + L.err.w;
  const ffFrom = extend && fltt ? L.fltt + CHIP / 2 : L.want.x + L.want.w / 2;
  const idle = link.ok && !link.closed.split(",").includes(node.id);
  const scale = paramOf(s, "SCALING_SPEED");
  const filterCap = t("Filters are the violet blocks: FLTT smooths the target, FLTE the error, FLTD the D term. On the return the gyro goes through the notch, then the low-pass, before the PID sees it. Pick a filter: what it passes, what it cuts, and the delay it adds.");
  const cap = rover
    ? extend && node.id === "str_rate"
      ? filterCap
      : ROVER_CAP[node.id]
        ? t(ROVER_CAP[node.id])
        : null
    : plane
    ? extend
      ? filterCap
      : t("FF is the lead into the servo. P/I/D trim the error. Same FF at two speeds is a different plant because authority grows with airspeed² around SCALING_SPEED.")
    : extend
      ? extras.length
        ? filterCap
        : t("This stage is P only. Harmonic notch is still on the IMU return.")
      : t("This is a simplification of AC_PID / AC_P. Firmware also has target and D filters (FLTT / FLTE / FLTD), integrator ceiling IMAX and slew limits (SMAX). On the wing, FF · r is added.");

  const hit = (id: string) => schemeHit(id, pick, setPick);
  // Rate loops read the gyro; angle and position loops read the EKF's estimate.
  const ekfFed = node.id === "atc_ang" || node.id === "rll_ang" || node.id === "ptch_ang" || node.id.startsWith("psc_") || (rover && node.id !== "str_rate");
  const extraGain = (label: string) => extras.find((x) => x.label === label);
  const knobGains = (() => {
    if (pick === "I") return extraGain("IMAX") ? [extraGain("IMAX")!] : [];
    if (pick === "D") return extraGain("FLTD") ? [extraGain("FLTD")!] : [];
    if (pick === "sum") return extras;
    if (pick === "ff") return extraGain("FF") ? [extraGain("FF")!] : [];
    if (pick === "want" || pick === "fltt") return extraGain("FLTT") ? [extraGain("FLTT")!] : [];
    if (pick === "err" || pick === "flte") return extraGain("FLTE") ? [extraGain("FLTE")!] : [];
    if (pick === "fltd") return extraGain("FLTD") ? [extraGain("FLTD")!] : [];
    if (pick === "glpf") return [GYRO_LPF];
    // The other INS_HNTCH_* exist only once the notch is enabled (and the board rebooted).
    if (pick === "notch")
      return GYRO_NOTCH.filter((g) =>
        (notch.on ? ["INS_HNTCH_ENABLE", "INS_HNTCH_FREQ", "INS_HNTCH_BW", "INS_HNTCH_ATT"] : ["INS_HNTCH_ENABLE"]).includes(g.key),
      );
    if (pick === "smax") return extraGain("SMAX") ? [extraGain("SMAX")!] : [];
    return [];
  })();

  // The picked filter, computed from the live parameters (FilterView). AC_PID filters run at the loop
  // rate; the gyro filters at the gyro rate (shown at 1 kHz, the response below 300 Hz barely moves).
  const loopHz = paramOf(s, "SCHED_LOOP_RATE") ?? (rover ? 50 : 400);
  const pidFilter = (x: ReturnType<typeof extraOf>, title: string): { spec: FilterSpec; title: string } | null =>
    x ? { spec: { kind: "lpf1", hz: x.v ?? NaN, fs: loopHz }, title: `${title} · ${x.key}` } : null;
  const filterPick: { spec: FilterSpec; title: string } | null =
    pick === "fltt" || (pick === "want" && extend)
      ? pidFilter(fltt, t("target filter"))
      : pick === "flte" || (pick === "err" && extend)
        ? pidFilter(flte, t("error filter"))
        : pick === "fltd" || pick === "D"
          ? pidFilter(fltd, t("D filter"))
          : pick === "glpf"
            ? { spec: { kind: "lpf2", hz: glpf ?? NaN, fs: 1000 }, title: `${t("gyro low-pass")} · INS_GYRO_FILTER` }
            : pick === "notch"
              ? {
                  spec: {
                    kind: "notch",
                    hz: !notch.ready ? NaN : notch.on ? paramOf(s, "INS_HNTCH_FREQ") ?? NaN : 0,
                    bw: paramOf(s, "INS_HNTCH_BW") ?? 40,
                    att: paramOf(s, "INS_HNTCH_ATT") ?? 40,
                    harmonics: Math.round(paramOf(s, "INS_HNTCH_HMNCS") ?? 3),
                    fs: 1000,
                    track: notchTrack(s),
                  },
                  title: `${t("harmonic notch")} · INS_HNTCH`,
                }
              : null;

  return (
    <div className={loopCls(compact, embed)}>
      {idle && !compact ? (
        <p className="warn">
          {t("In {mode} this loop is not running: the autopilot is not turning it. You can inspect gains, but they will not change behaviour until the mode closes the loop.", {
            mode: s.mode || t("this mode"),
          })}
        </p>
      ) : null}
      <PaneHead>
        <b>{t(node.title)}</b>
        <ModelTag kind={node.model} />
        <button
          type="button"
          className={extend ? "map-sw on hot" : "map-sw"}
          aria-pressed={extend}
          onClick={() => setExtend((v) => !v)}
        >
          <span className="track" aria-hidden="true" />
          {t("extend")}
        </button>
      </PaneHead>
      {compact ? null : (
        <p className="loop-lead">{t("A loop because the output is compared to the command again.")}</p>
      )}
      {!regulator ? (
        <p className="loop-note">
          {t("This block is not a PID. Below is a closed regulator loop (the same one on the map with P / I / D). Pick angle → rate or rate → torque to see live numbers.")}
        </p>
      ) : null}
      <div className={!s.ok ? "loop-board idle" : paused ? "loop-board paused" : "loop-board"} onClick={() => setPick(null)}>
        <svg
          viewBox={`0 0 ${L.vw} 330`}
          style={{ aspectRatio: `${L.vw} / 330` }}
          preserveAspectRatio="xMidYMid meet"
          role="img"
          aria-label={t("Closed PID loop")}
        >
          <defs>
            <marker id="loopArr" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
              <polygon points="0 0, 7 3.5, 0 7" fill={COL.line} />
            </marker>
            <marker id="loopArrC" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
              <polygon points="0 0, 7 3.5, 0 7" fill={COL.cyan} />
            </marker>
            <marker id="loopArrA" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
              <polygon points="0 0, 7 3.5, 0 7" fill={w.refColor} />
            </marker>
            <marker id="loopArrX" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
              <polygon points="0 0, 7 3.5, 0 7" fill={COL.hot} />
            </marker>
          </defs>

          {extend ? (
            <>
              <path
                d={`M ${actCx} 154 L ${actCx} 304 L ${L.notch + 120} 304`}
                fill="none"
                stroke={COL.cyan}
                strokeWidth="1.8"
                markerEnd="url(#loopArrC)"
              />
              <path d={`M ${L.notch} 304 L ${L.glpf + 120} 304`} fill="none" stroke={COL.cyan} strokeWidth="1.8" markerEnd="url(#loopArrC)" />
              <path
                d={`M ${L.glpf} 304 L ${L.sumC} 304 L ${L.sumC} 138`}
                fill="none"
                stroke={COL.cyan}
                strokeWidth="1.8"
                markerEnd="url(#loopArrC)"
              />
              <FilterChip
                x={L.notch}
                y={282}
                w={120}
                h={44}
                kind="notch"
                label={t("harmonic notch")}
                value={notch.ready ? (notch.on ? notch.freq : "off") : "—"}
                off={!notch.on}
                {...hit("notch")}
              />
              <FilterChip
                x={L.glpf}
                y={282}
                w={120}
                h={44}
                kind="lpf"
                label={t("gyro low-pass")}
                value={glpf == null ? "—" : glpf > 0 ? `${Math.round(glpf)} Hz` : "off"}
                off={glpf != null && glpf <= 0}
                {...hit("glpf")}
              />
              <text x={((ekfFed ? 360 : L.glpf) + L.sumC) / 2} y="298" textAnchor="middle" fill={COL.cyan} fontSize="11" fontWeight="650">
                {t("feedback")}
              </text>
              {ekfFed ? <EkfBlock x={360} y={282} w={140} h={44} /> : null}
            </>
          ) : (
            <>
              <path
                d={`M ${actCx} 154 L ${actCx} 304 L ${L.sumC} 304 L ${L.sumC} 138`}
                fill="none"
                stroke={COL.cyan}
                strokeWidth="1.8"
                markerEnd="url(#loopArrC)"
              />
              <text x={ekfFed ? 340 : 470} y="320" textAnchor="middle" fill={COL.cyan} fontSize="11" fontWeight="650">
                {t("feedback — that is why it is a loop")}
              </text>
              {ekfFed ? <EkfBlock x={560} y={282} w={150} h={44} /> : null}
            </>
          )}

          <LoopLiveBox
            x={L.want.x}
            y={82}
            w={L.want.w}
            h={72}
            stroke={w.refColor}
            title={t("want")}
            sub="setpoint"
            value={`${fmt(w.ref, w.digits)} ${w.unit}`}
            liveText={(n) => `${fmt(n, w.digits)} ${w.unit}`}
            pick={(p) => wiresOf(node, p, axis).ref}
            mark="struct"
            {...hit("want")}
          />
          <text x={L.want.x + L.want.w / 2} y={168} textAnchor="middle" fill={w.refColor} fontSize="10">
            {w.refName}
          </text>
          {extend && fltt ? (
            <>
              <path d={`M ${L.want.x + L.want.w} 118 L ${L.fltt} 118`} fill="none" stroke={w.refColor} strokeWidth="1.8" />
              <FilterChip x={L.fltt} y={94} w={CHIP} h={48} kind="lpf" label="FLTT" value={fltt.text} off={!(fltt.v && fltt.v > 0)} {...hit("fltt")} />
              <path d={`M ${L.fltt + CHIP} 118 L ${L.sumC - 20} 118`} fill="none" stroke={w.refColor} strokeWidth="1.8" markerEnd="url(#loopArrA)" />
            </>
          ) : (
            <path d={`M ${L.want.x + L.want.w} 118 L ${L.sumC - 20} 118`} fill="none" stroke={w.refColor} strokeWidth="1.8" markerEnd="url(#loopArrA)" />
          )}

          <circle cx={L.sumC} cy={118} r={20} fill={COL.panel} stroke={COL.ink} strokeWidth="1.4" />
          <text x={L.sumC - 12} y={122} textAnchor="middle" fill={COL.ink} fontSize="15" fontWeight="700">
            +
          </text>
          <text x={L.sumC + 12} y={146} textAnchor="middle" fill={COL.cyan} fontSize="14" fontWeight="700">
            −
          </text>

          <path d={`M ${L.sumC + 20} 118 L ${L.err.x} 118`} fill="none" stroke={COL.ink} strokeWidth="1.6" markerEnd="url(#loopArr)" />
          <LoopLiveBox
            x={L.err.x}
            y={82}
            w={L.err.w}
            h={72}
            stroke={COL.ink}
            title={t("error")}
            sub="e = r − y"
            value={`${fmt(err, w.digits)} ${w.unit}`}
            liveText={(n) => `${fmt(n, w.digits)} ${w.unit}`}
            pick={(p) => errorOf(wiresOf(node, p, axis))}
            mark="struct"
            {...hit("err")}
          />
          {extend && flte ? (
            <>
              <path d={`M ${L.err.x + L.err.w} 118 L ${L.flte} 118`} fill="none" stroke={COL.ink} strokeWidth="1.6" />
              <FilterChip x={L.flte} y={94} w={CHIP} h={48} kind="lpf" label="FLTE" value={flte.text} off={!(flte.v && flte.v > 0)} {...hit("flte")} />
            </>
          ) : null}

          <path
            d={`M ${split} 118 L ${L.pid} 50 M ${split} 118 L ${L.pid} 140 M ${split} 118 L ${L.pid} 230`}
            fill="none"
            stroke={COL.line}
            strokeWidth="1.4"
          />

          {(["P", "I", "D"] as const).map((letter, i) => {
            const g = gainOf(node, letter, s, axis);
            const angleP = letter === "P" && (node.id === "rll_ang" || node.id === "ptch_ang") ? planeAngleGain(s.params ?? {}, node.id).p : null;
            const extra = extend && letter === "I" && imax ? `IMAX ${imax.text}` : angleP != null ? fmt(angleP, 1) : g?.text ?? null;
            const extraHot = extend && letter === "I" && !!imax;
            if (letter === "P" && node.id === "atc_ang") {
              return <SqrtPBlock key="P" axis={axis} params={params} x={L.pid} y={8} w={170} h={84} {...hit("P")} />;
            }
            return (
              <LoopPidBlock
                key={letter}
                letter={letter}
                x={L.pid}
                y={8 + i * 90}
                w={170}
                h={84}
                node={node}
                axis={axis}
                extra={extra}
                extraHot={extraHot}
                {...hit(letter)}
              />
            );
          })}

          {extend && fltd ? (
            <>
              <path
                d={`M ${L.pid + 170} 50 L ${L.sum.x} 90 M ${L.pid + 170} 140 L ${L.sum.x} 118 M ${L.pid + 170} 230 L ${L.fltd} 230`}
                fill="none"
                stroke={COL.line}
                strokeWidth="1.4"
              />
              <FilterChip x={L.fltd} y={206} w={CHIP} h={48} kind="lpf" label="FLTD" value={fltd.text} off={!(fltd.v && fltd.v > 0)} {...hit("fltd")} />
              <path d={`M ${L.fltd + CHIP} 230 L ${L.sum.x} 146`} fill="none" stroke={COL.line} strokeWidth="1.4" />
            </>
          ) : (
            <path
              d={`M ${L.pid + 170} 50 L ${L.sum.x} 90 M ${L.pid + 170} 140 L ${L.sum.x} 118 M ${L.pid + 170} 230 L ${L.sum.x} 146`}
              fill="none"
              stroke={COL.line}
              strokeWidth="1.4"
            />
          )}
          <LoopSumBlock
            x={L.sum.x}
            y={72}
            w={128}
            h={92}
            node={node}
            axis={axis}
            label="P+I+D"
            extra={showFf ? (base ? `+${t("base")}` : "+FF") : null}
            mark={extras.length ? "later" : "struct"}
            {...hit("sum")}
          />

          {showFf ? (
            <>
              <path
                d={`M ${ffFrom} ${extend && fltt ? 94 : 82} L ${ffFrom} 5 L ${L.sum.x + 64} 5 L ${L.sum.x + 64} 70`}
                fill="none"
                stroke={COL.hot}
                strokeWidth="1.3"
                strokeDasharray="5 4"
                opacity={ffOn ? 0.9 : 0.38}
                markerEnd="url(#loopArrX)"
              />
              <g {...loopBoxHit(hit("ff").onPick)}>
                <text
                  x={(ffFrom + L.pid) / 2}
                  y="14"
                  textAnchor="middle"
                  fill={COL.hot}
                  fontSize="10"
                  opacity={pick === "ff" ? 1 : 0.85}
                  fontWeight={pick === "ff" ? 700 : 400}
                >
                  {ffText}
                </text>
              </g>
            </>
          ) : null}

          {extend && smax ? (
            // SMAX scales P and D only (AC_PID slew limiter), not I.
            <Pill x={L.pid + 170 + 6} y={156} title="SMAX · P+D" value={smax.text} stroke={COL.hot} {...hit("smax")} />
          ) : null}
          <path d={`M ${L.sum.x + 128} 118 L ${L.plant.x} 118`} fill="none" stroke={COL.line} strokeWidth="1.6" markerEnd="url(#loopArr)" />
          <Box
            x={L.plant.x}
            y={90}
            w={L.plant.w}
            h={56}
            stroke={COL.gray}
            title={t("plant")}
            sub={
              plane
                ? s.aspd != null && scale != null
                  ? `V ${s.aspd.toFixed(0)} / SS ${scale.toFixed(0)}`
                  : t("plant · servo / air")
                : rover
                  ? t("plant · wheels / ground")
                  : t("plant · motors / body")
            }
            value={w.outName}
            mark="struct"
            {...hit("plant")}
          />
          <path d={`M ${L.plant.x + L.plant.w} 118 L ${L.act.x} 118`} fill="none" stroke={COL.cyan} strokeWidth="1.8" markerEnd="url(#loopArrC)" />
          <LoopLiveBox
            x={L.act.x}
            y={82}
            w={L.act.w}
            h={72}
            stroke={COL.cyan}
            title={t("actual")}
            sub="process variable"
            value={`${fmt(w.act, w.digits)} ${w.unit}`}
            liveText={(n) => `${fmt(n, w.digits)} ${w.unit}`}
            pick={(p) => wiresOf(node, p, axis).act}
            mark="struct"
            {...hit("act")}
          />
          <text x={actCx} y={168} textAnchor="middle" fill={COL.cyan} fontSize="10">
            {w.actName}
          </text>
        </svg>
      </div>
      {pick === "P" && node.id === "atc_ang" && !compact ? (
        <div className="loop-sqrt" onClick={(e) => e.stopPropagation()}>
          <SqrtCurve axis={axis} params={params} />
        </div>
      ) : null}
      {filterPick ? (
        <div className="loop-filter" onClick={(e) => e.stopPropagation()}>
          <FilterView spec={filterPick.spec} title={filterPick.title} accent={FILT} />
          <div className="loop-xgain">
            {knobGains.map((g) => (
              <GainRow key={g.key} gain={g} node={node} axis={axis} />
            ))}
          </div>
        </div>
      ) : null}
      <div className="loop-keyrow">
        <SchemeKey />
        {presetsHere ? <GainPresets /> : null}
      </div>
      {!compact ? (
      <div className="loop-rest">
      {node.id === "atc_rat" && axis === "yaw" ? <YawImbalance /> : null}
      <div className="loop-legend">
        <span>
          <i className={w.refColor === COL.white ? "w" : w.refColor === COL.cyan ? "c" : "a"} />
          {t("want")}
        </span>
        <span>
          <i className="c" />
          {t("actual")}
        </span>
        <span>
          <i className="e" />
          {t("error")}
        </span>
        <span>
          <i className="pid" />
          {t("PID")}
        </span>
        {extend ? (
          <span>
            <i className="x" />
            {t("extend")}
          </span>
        ) : null}
      </div>
      <div className="loop-form">
        {formulaRows(node, w, err, s, axis, extend).map((row) => (
          <div className={row.extra ? "frow extra" : "frow"} key={row.name}>
            <span>{row.name}</span>
            <code>{row.tex}</code>
            <b>{row.live}</b>
          </div>
        ))}
      </div>
      {filterPick ? null : (
        <SchemeKnobs
          node={pick === "notch" ? { ...node, param: "INS_HNTCH_*" } : node}
          axis={axis}
          gains={knobGains}
          picked={pick}
        />
      )}
      {cap ? <p className="loop-cap">{cap}</p> : null}
      </div>
      ) : null}
    </div>
  );
}
