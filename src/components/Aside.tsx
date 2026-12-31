import "./Aside.css";
import { PhoneWorkspaceTabs } from "./WorkspaceTabs";
import { Readouts } from "./Readouts";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { tDetail, useT } from "../i18n/i18n";
import { addLog } from "../log";
import type { Axis } from "../mav/axis";
import { noteUi, send } from "../mav/cmd";
import { getLatest, getSetupSnapshot, subscribe } from "../mav/store";
import { motorFrame } from "../lib/motorFrames";
import { classifyLayout } from "../lib/planeAirframe";
import { isOmni, roverClass, roverDrive } from "../lib/roverDrive";
import { throttlePwm } from "../rover/drive";
import type { Vehicle } from "../lib/vehicle";
import type { CraftShape } from "./craft3d";
import { frameLive, usePicked } from "../mav/view";
import type { Sample } from "../mav/types";
import { Craft, camStickAxis, type CraftImu } from "./Craft";
import { gainEcho } from "./GainPresets";

const COPTER_MODES = ["STABILIZE", "ALT_HOLD", "LOITER", "POSHOLD", "ACRO", "LAND", "RTL"];

/** Modes nobody chooses: the plane's start-up state. */
const NOT_A_CHOICE = new Set(["INITIALISING", "INITIALIZING"]);

export type LogRow = { t: string; msg: string; kind: string };

const STATUS_KIND: Record<string, "ok" | "bad" | "dim"> = {
  EMERGENCY: "bad",
  ALERT: "bad",
  CRITICAL: "bad",
  ERROR: "bad",
  WARNING: "bad",
  NOTICE: "ok",
  INFO: "dim",
  DEBUG: "dim",
};

/** `texts` is newest-first. Return newly prepended rows, oldest first. */
function freshStatus(curr: string[], prev: string[]): string[] {
  if (!curr.length) return [];
  if (!prev.length) {
    const seen = new Set<string>();
    const uniq: string[] = [];
    for (const raw of curr.slice().reverse()) {
      if (seen.has(raw)) continue;
      seen.add(raw);
      uniq.push(raw);
    }
    return uniq;
  }
  for (let i = 0; i <= curr.length; i++) {
    const rest = curr.slice(i);
    if (rest.length <= prev.length && rest.every((v, j) => v === prev[j])) {
      return curr.slice(0, i).reverse();
    }
  }
  return curr.slice().reverse();
}

function logStatus(raw: string): void {
  const sp = raw.indexOf(" ");
  const sev = sp > 0 ? raw.slice(0, sp) : "";
  const kind = STATUS_KIND[sev];
  addLog(kind ? raw.slice(sp + 1) : raw, kind || "dim");
}

function pwmFromNorm(n: number): number {
  return Math.round(1500 + Math.max(-1, Math.min(1, n)) * 500);
}

type LinkSnap = {
  ok: boolean;
  detail: string;
  mode: string;
  armed: boolean;
  att: boolean;
  attHz: number;
  frame: string;
  grounded: boolean;
  texts: string[];
  gainP: number | null;
};

function linkSnap(s: Sample): LinkSnap {
  return {
    ok: s.ok,
    detail: s.detail || "",
    mode: s.mode,
    armed: !!s.armed,
    att: s.att_hz > 0,
    attHz: s.att_hz,
    frame: s.frame,
    grounded: s.frame !== "rover" && s.alt != null && !Number.isNaN(s.alt) && s.alt < 2,
    texts: s.texts || [],
    gainP: s.gain_p,
  };
}

function sameLink(a: LinkSnap, b: LinkSnap): boolean {
  if (
    a.ok !== b.ok ||
    a.detail !== b.detail ||
    a.mode !== b.mode ||
    a.armed !== b.armed ||
    a.att !== b.att ||
    a.frame !== b.frame ||
    a.grounded !== b.grounded ||
    a.gainP !== b.gainP ||
    a.texts.length !== b.texts.length
  ) {
    return false;
  }
  for (let i = 0; i < a.texts.length; i++) if (a.texts[i] !== b.texts[i]) return false;
  return true;
}

function SignalLog({
  vehicle,
  holdUntil,
  shownGain,
}: {
  vehicle: Vehicle;
  holdUntil: { current: number };
  shownGain: { current: string };
}) {
  const t = useT();
  const snap = usePicked(linkSnap, sameLink);
  const prev = useRef({
    mode: null as string | null,
    armed: null as boolean | null,
    ok: null as boolean | null,
    att: null as boolean | null,
    grounded: null as boolean | null,
    texts: [] as string[],
  });

  useEffect(() => {
    const texts = snap.texts;
    if (!snap.ok) {
      prev.current.texts = texts.slice();
      if (prev.current.ok) {
        addLog(t("No link · {detail}", { detail: tDetail(snap.detail) }), "bad");
        prev.current.ok = false;
      }
      return;
    }
    if (snap.gainP != null && Date.now() >= holdUntil.current) {
      const g = snap.gainP.toFixed(3);
      if (g !== shownGain.current) {
        if (shownGain.current) addLog("P " + shownGain.current + " → " + g);
        shownGain.current = g;
      }
    }
    if (prev.current.ok !== snap.ok) {
      addLog(
        snap.ok ? t("Link {url}", { url: snap.detail }) : t("No link · {detail}", { detail: tDetail(snap.detail) }),
        snap.ok ? "ok" : "bad",
      );
      prev.current.ok = snap.ok;
    }
    if (snap.mode && snap.mode !== prev.current.mode) {
      addLog(t("Mode {mode}", { mode: (prev.current.mode ? prev.current.mode + " → " : "") + snap.mode }));
      prev.current.mode = snap.mode;
    }
    if (prev.current.armed !== null && prev.current.armed !== snap.armed) {
      addLog(snap.armed ? "armed" : "disarm", snap.armed ? "ok" : "dim");
    }
    prev.current.armed = snap.armed;
    if (prev.current.att !== null && prev.current.att !== snap.att) {
      addLog(snap.att ? "ATT " + snap.attHz + " Hz" : "ATT 0 Hz", snap.att ? "ok" : "bad");
    }
    prev.current.att = snap.att;
    if (prev.current.grounded !== null && prev.current.grounded !== snap.grounded && vehicle !== "rover" && snap.frame !== "rover") {
      addLog(
        snap.grounded
          ? vehicle === "plane" || snap.frame === "plane"
            ? t("On the runway. MANUAL is the stick on the surface.")
            : t("On the ground · AGL < 2 m, sticks barely rotate the craft")
          : t("Airborne"),
        snap.grounded ? "bad" : "ok",
      );
    }
    prev.current.grounded = snap.grounded;
    for (const raw of freshStatus(texts, prev.current.texts)) logStatus(raw);
    prev.current.texts = texts.slice();
  }, [snap, vehicle, t, holdUntil, shownGain]);

  return null;
}

function finite(value: number | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function imuOf(s: Sample): CraftImu {
  const nums = s.live_nums;
  const x = finite(nums?.["VIBRATION.vibration_x"]);
  const y = finite(nums?.["VIBRATION.vibration_y"]);
  const z = finite(nums?.["VIBRATION.vibration_z"]);
  const axes = [x, y, z].filter((value): value is number => value != null);
  const c0 = finite(nums?.["VIBRATION.clipping_0"]);
  const c1 = finite(nums?.["VIBRATION.clipping_1"]);
  const c2 = finite(nums?.["VIBRATION.clipping_2"]);
  const clips = [c0, c1, c2].filter((value): value is number => value != null);
  return {
    vibe: axes.length ? Math.max(...axes.map((value) => Math.abs(value))) : null,
    clip: clips.length ? clips.reduce((sum, value) => sum + value, 0) : null,
    x, y, z, c0, c1, c2,
  };
}

function sameImu(a: CraftImu, b: CraftImu): boolean {
  const near = (left: number | null, right: number | null) =>
    (left == null ? null : Math.round(left * 10)) === (right == null ? null : Math.round(right * 10));
  return near(a.vibe, b.vibe) && near(a.x, b.x) && near(a.y, b.y) && near(a.z, b.z)
    && a.clip === b.clip && a.c0 === b.c0 && a.c1 === b.c1 && a.c2 === b.c2;
}

function batteryOf(s: Sample): { volts: number | null; pct: number | null } {
  const mv = s.live_nums?.["SYS_STATUS.voltage_battery"];
  const pctRaw = s.live_nums?.["SYS_STATUS.battery_remaining"];
  const volts = typeof mv === "number" && mv >= 1000 && mv < 65535 ? Math.round(mv / 10) / 100 : null;
  const pct = typeof pctRaw === "number" && pctRaw >= 0 && pctRaw <= 100 ? Math.round(pctRaw) : null;
  return { volts, pct };
}

/** Metres from home to the vehicle, rounded; null without both positions. */
function homeDistance(s: { lat?: number | null; lon?: number | null; home_lat?: number | null; home_lon?: number | null }): number | null {
  if (s.lat == null || s.lon == null || s.home_lat == null || s.home_lon == null) return null;
  if (s.lat === 0 && s.lon === 0) return null;
  const r = 6371000;
  const k = Math.PI / 180;
  const x = (s.lon - s.home_lon) * k * Math.cos(((s.lat + s.home_lat) / 2) * k);
  const y = (s.lat - s.home_lat) * k;
  return Math.round(Math.hypot(x, y) * r);
}

/** The frame (copter), surface layout (plane) or drive (rover) the 3D view draws, from the parameters on the link. */
function craftShape(vehicle: Vehicle, params: Record<string, number>): CraftShape | null {
  if (vehicle === "rover") {
    const cls = roverClass(params) ?? "rover";
    const drive = roverDrive(params);
    return { key: `${cls}/${drive}`, rover: { cls, drive } };
  }
  if (vehicle === "plane") {
    const layout = classifyLayout(params);
    return layout && layout !== "other" ? { key: layout, layout } : null;
  }
  const frame = motorFrame(params.FRAME_CLASS, params.FRAME_TYPE);
  if (!frame) return null;
  const arms = new Map<string, { x: number; y: number; coax: boolean }>();
  for (const s of frame.spots) {
    const key = `${s.armX.toFixed(2)},${s.armY.toFixed(2)}`;
    arms.set(key, { x: s.armX, y: s.armY, coax: arms.has(key) || !!s.layer });
  }
  return { key: `${frame.cls}/${frame.type}`, arms: [...arms.values()] };
}

function CraftLive({
  axis,
  vehicle,
  onCam,
}: {
  axis: Axis;
  vehicle: Vehicle;
  onCam?: (cam: "rear" | "side" | "top") => void;
}) {
  const t = useT();
  const params = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot).params || {};
  const rover = vehicle === "rover";
  const shapeKey = rover
    ? `rover:${roverClass(params)}/${roverDrive(params)}`
    : vehicle === "plane"
      ? `plane:${classifyLayout(params)}`
      : `copter:${params.FRAME_CLASS}/${params.FRAME_TYPE}`;
  const shape = useMemo(() => craftShape(vehicle, params), [shapeKey]);
  const pose = usePicked(
    (s) => ({
      roll: s.roll || 0,
      pitch: s.pitch || 0,
      yaw: s.yaw || 0,
      // A rover has no roll or yaw target; a balance bot has a pitch one, and the autopilot modes a heading to steer to.
      tarRoll: rover ? s.roll || 0 : s.tar == null ? s.cmd || 0 : s.tar,
      tarPitch: rover ? (s.pitch_des ?? s.pitch ?? 0) : s.pitch_tar == null ? s.pitch_cmd || 0 : s.pitch_tar,
      tarYaw: rover ? (s.nav_hdg ?? s.yaw ?? 0) : s.yaw_tar == null ? s.yaw || 0 : s.yaw_tar,
      steer: rover ? Math.round((s.cmd || 0) * 0.3) : 0,
      speed: rover ? (s.gspd ?? null) : null,
      reversing: rover && (s.thr_out ?? 0) < 0,
      grounded: !rover && s.alt != null && !Number.isNaN(s.alt) && s.alt < 2,
      alt: s.alt ?? null,
      climb: s.climb || 0,
      status: s.texts?.[0] ?? "",
      alive: s.ok,
      battery: batteryOf(s),
      imu: imuOf(s),
      mode: s.mode ?? "",
      armed: !!s.armed,
      wpSeq: s.wp_seq ?? null,
      wpDist: s.wp_dist ?? null,
      home: homeDistance(s),
    }),
    (a, b) =>
      a.mode === b.mode &&
      a.armed === b.armed &&
      a.wpSeq === b.wpSeq &&
      a.wpDist === b.wpDist &&
      a.home === b.home &&
      a.roll === b.roll &&
      a.pitch === b.pitch &&
      a.yaw === b.yaw &&
      a.tarRoll === b.tarRoll &&
      a.tarPitch === b.tarPitch &&
      a.tarYaw === b.tarYaw &&
      a.steer === b.steer &&
      a.speed === b.speed &&
      a.reversing === b.reversing &&
      a.grounded === b.grounded &&
      a.alt === b.alt &&
      a.climb === b.climb &&
      a.status === b.status &&
      a.alive === b.alive &&
      a.battery.volts === b.battery.volts &&
      a.battery.pct === b.battery.pct &&
      sameImu(a.imu, b.imu),
  );
  let altLabel: ReactNode = t("AGL height");
  let altClass = "";
  if (rover) {
    const moving = (pose.speed ?? 0) >= 0.1;
    altLabel = pose.speed == null ? t("Speed") : !moving ? t("Standing") : pose.reversing ? t("Reversing") : t("Driving");
    // A reverse keeps its word: the number has no sign.
    altClass = moving && pose.reversing ? "dn" : "";
  } else if (pose.grounded) {
    altLabel = pose.climb > 0.15 ? t("takeoff ↑ {v} m/s", { v: pose.climb.toFixed(1) }) : t("Sitting");
    altClass = "gnd";
  } else if (pose.alt != null && !Number.isNaN(pose.alt)) {
    if (pose.climb > 0.15) {
      altLabel = t("↑ {v} m/s", { v: pose.climb.toFixed(1) });
      altClass = "up";
    } else if (pose.climb < -0.15) {
      altLabel = t("↓ {v} m/s", { v: Math.abs(pose.climb).toFixed(1) });
      altClass = "dn";
    } else altLabel = t("Holding");
  }
  // Steady, the line says where the vehicle is going: the mission waypoint in Auto, otherwise how far home is.
  const steady = altClass === "" || (altClass === "gnd" && pose.climb <= 0.15);
  if (steady && pose.mode === "AUTO" && pose.wpSeq != null && pose.wpSeq > 0) {
    altLabel = pose.wpDist != null && pose.wpDist > 0
      ? t("WP {n} · {d} m", { n: pose.wpSeq, d: Math.round(pose.wpDist) })
      : t("WP {n}", { n: pose.wpSeq });
  } else if (steady && pose.home != null) {
    altLabel = t("home {d}", { d: pose.home < 1000 ? `${pose.home} ${t("m")}` : `${(pose.home / 1000).toFixed(1)} ${t("km")}` });
  }
  return (
    <Craft
      roll={pose.roll}
      pitch={pose.pitch}
      yaw={pose.yaw}
      tarRoll={pose.tarRoll}
      tarPitch={pose.tarPitch}
      tarYaw={pose.tarYaw}
      steer={pose.steer}
      grounded={pose.grounded}
      alt={rover ? pose.speed : pose.alt}
      unit={rover ? "m/s" : "m"}
      altLabel={altLabel}
      altClass={altClass}
      axis={axis}
      status={pose.status}
      battery={pose.battery}
      imu={pose.imu}
      vehicle={vehicle}
      shape={shape}
      alive={pose.alive}
      mode={pose.mode}
      armed={pose.armed}
      onCam={onCam}
    />
  );
}

function FlightBar({
  modes,
  vehicle,
  onDisarm,
}: {
  modes: string[];
  vehicle: Vehicle;
  onDisarm: () => void;
}) {
  const t = useT();
  const face = usePicked(
    (s) => ({ ok: s.ok, mode: s.mode, armed: !!s.armed }),
    (a, b) => a.ok === b.ok && a.mode === b.mode && a.armed === b.armed,
  );
  // The modes this vehicle offers, when it sends them; the app's short list stays first, the rest go below.
  const board = usePicked(
    (s) => (s.modes ?? []).filter((m) => m.pick).map((m) => m.name),
    (a, b) => a.length === b.length && a.every((name, i) => name === b[i]),
  );
  // Modes the vehicle has but its own settings switch off: listed, so a missing one is not a riddle.
  const off = usePicked(
    (s) => (s.modes ?? []).filter((m) => !m.pick && !NOT_A_CHOICE.has(m.name)).map((m) => m.name),
    (a, b) => a.length === b.length && a.every((name, i) => name === b[i]),
  );
  const first = board.length ? modes.filter((m) => board.includes(m)) : modes;
  const rest = board.filter((m) => !first.includes(m));
  const known = [...first, ...rest];
  // Which modes may be chosen follows the parameters, so opening the menu asks the vehicle again.
  const refresh = () => {
    if (frameLive(vehicle, getLatest())) send({ op: "modes_refresh" });
  };
  const modeOptions = known.includes(face.mode) || face.mode === "?" ? first : [...first, face.mode];
  return (
    <div className="flight">
      <select
        title={t(vehicle === "rover" ? "Driving mode" : "Flight mode")}
        aria-label={t("Mode")}
        disabled={!face.ok}
        onPointerDown={refresh}
        onKeyDown={(ev) => {
          if (ev.key === " " || ev.key === "Enter" || ev.key === "F4" || ev.key.startsWith("Arrow")) refresh();
        }}
        value={modeOptions.includes(face.mode) || rest.includes(face.mode) ? face.mode : modeOptions[0] ?? face.mode}
        onChange={(ev) => {
          const before = getLatest();
          if (!frameLive(vehicle, before)) return;
          send({ op: "mode", mode: ev.target.value });
          noteUi([{ kind: "mode", from: before.mode, mode: ev.target.value }]);
          addLog(t("Mode {mode}", { mode: ev.target.value }), "cmd");
        }}
      >
        {modeOptions.map((m) => (
          <option key={m} value={m}>{m}</option>
        ))}
        {rest.length ? (
          <optgroup label={t("Other modes")}>
            {rest.map((m) => (
              <option key={m} value={m}>{m}</option>
            ))}
          </optgroup>
        ) : null}
        {off.filter((m) => !modeOptions.includes(m)).length ? (
          <optgroup label={t("Off in the vehicle's settings")}>
            {off.filter((m) => !modeOptions.includes(m)).map((m) => (
              <option key={m} value={m} disabled>{m}</option>
            ))}
          </optgroup>
        ) : null}
      </select>
      <button
        type="button"
        className={face.armed ? "arm-sw on" : "arm-sw"}
        aria-pressed={face.armed}
        disabled={!face.ok}
        title={t("Arm / force disarm")}
        onClick={() => {
          if (!frameLive(vehicle, getLatest())) return;
          if (face.armed) {
            send({ op: "arm", on: false });
            send({ op: "release" });
            noteUi([{ kind: "arm", on: false }]);
            onDisarm();
            addLog("disarm", "cmd");
            return;
          }
          send({ op: "arm", on: true });
          noteUi([{ kind: "arm", on: true }]);
          addLog(t("arm · {mode}", { mode: face.mode }), "cmd");
        }}
      >
        {face.armed ? "armed" : "disarm"}
      </button>
    </div>
  );
}

export function Aside({
  log,
  axis,
  modes = COPTER_MODES,
  vehicle = "copter",
}: {
  log: LogRow[];
  axis: Axis;
  modes?: string[];
  vehicle?: Vehicle;
}) {
  const t = useT();
  const alive = usePicked((s) => s.ok);
  const [planeCam, setPlaneCam] = useState<"rear" | "side" | "top">("rear");
  const rover = vehicle === "rover";
  // One stick drives a rover; one that can also move sideways has a second for it.
  const sideways = usePicked((s) => vehicle === "rover" && isOmni(roverDrive(s.params)));
  const stickTimer = useRef(0);
  const rc = useRef({ roll: 1500, pitch: 1500, yaw: 1500, thr: 1500 });
  const leftN = useRef({ x: 0, y: 0 });
  const rightN = useRef({ x: 0, y: 0 });
  const stickL = useRef<HTMLDivElement>(null);
  const stickR = useRef<HTMLDivElement>(null);
  const knobL = useRef<HTMLDivElement>(null);
  const knobR = useRef<HTMLDivElement>(null);
  const logEl = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = logEl.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [log]);


  function setKnob(el: HTMLDivElement | null, nx: number, ny: number) {
    if (!el) return;
    el.style.left = 50 + nx * 38 + "%";
    el.style.top = 50 - ny * 38 + "%";
  }

  function pushStick(immediate: boolean) {
    if (!frameLive(vehicle, getLatest())) return;
    const fire = () => {
      // A rover's throttle is centred on its channel's trim: ahead above the middle, backwards below, and letting go stops it.
      if (rover) rc.current.thr = throttlePwm(getLatest().params ?? {}, rightN.current.y);
      send({ op: "stick", ...rc.current });
    };
    if (immediate) {
      window.clearTimeout(stickTimer.current);
      stickTimer.current = 0;
      fire();
      return;
    }
    if (stickTimer.current) return;
    stickTimer.current = window.setTimeout(() => {
      stickTimer.current = 0;
      fire();
    }, 40);
  }

  function resetSticks() {
    rc.current = { roll: 1500, pitch: 1500, yaw: 1500, thr: 1500 };
    leftN.current = { x: 0, y: 0 };
    rightN.current = { x: 0, y: 0 };
    setKnob(knobL.current, 0, 0);
    setKnob(knobR.current, 0, 0);
  }

  useEffect(() => {
    function bind(
      el: HTMLDivElement | null,
      onMove: (nx: number, ny: number) => void,
      onEnd: () => void,
    ) {
      if (!el) return () => {};
      let down = false;
      const read = (ev: PointerEvent) => {
        const r = el.getBoundingClientRect();
        let nx = (ev.clientX - (r.left + r.width / 2)) / (r.width * 0.42);
        let ny = (r.top + r.height / 2 - ev.clientY) / (r.height * 0.42);
        const mag = Math.hypot(nx, ny);
        if (mag > 1) {
          nx /= mag;
          ny /= mag;
        }
        if (Math.abs(nx) < 0.08) nx = 0;
        if (Math.abs(ny) < 0.08) ny = 0;
        return [nx, ny] as const;
      };
      const downH = (ev: PointerEvent) => {
        ev.preventDefault();
        down = true;
        el.setPointerCapture(ev.pointerId);
        const [nx, ny] = read(ev);
        onMove(nx, ny);
      };
      const moveH = (ev: PointerEvent) => {
        if (!down) return;
        const [nx, ny] = read(ev);
        onMove(nx, ny);
      };
      const endH = () => {
        if (!down) return;
        down = false;
        onEnd();
      };
      el.addEventListener("pointerdown", downH);
      el.addEventListener("pointermove", moveH);
      el.addEventListener("pointerup", endH);
      el.addEventListener("pointercancel", endH);
      return () => {
        el.removeEventListener("pointerdown", downH);
        el.removeEventListener("pointermove", moveH);
        el.removeEventListener("pointerup", endH);
        el.removeEventListener("pointercancel", endH);
      };
    }
    const u1 = bind(stickL.current, (nx, ny) => {
      leftN.current = { x: nx, y: rover ? 0 : ny };
      rc.current.yaw = pwmFromNorm(nx);
      if (!rover) rc.current.thr = pwmFromNorm(ny);
      setKnob(knobL.current, nx, leftN.current.y);
      pushStick(false);
    }, () => {
      leftN.current.x = 0;
      rc.current.yaw = 1500;
      setKnob(knobL.current, 0, leftN.current.y);
      pushStick(true);
    });
    const u2 = bind(stickR.current, (nx, ny) => {
      rightN.current = { x: nx, y: ny };
      rc.current.roll = pwmFromNorm(nx);
      if (!rover) rc.current.pitch = pwmFromNorm(-ny);
      setKnob(knobR.current, nx, ny);
      pushStick(false);
    }, () => {
      rightN.current = { x: 0, y: 0 };
      rc.current.roll = 1500;
      rc.current.pitch = 1500;
      setKnob(knobR.current, 0, 0);
      pushStick(true);
    });
    return () => {
      u1();
      u2();
    };
  }, [vehicle, sideways]);


  const stickAxis = vehicle === "plane" ? camStickAxis(planeCam) : axis;
  const [controlsOpen, setControlsOpen] = useState(false);

  return (
    <aside className={alive ? undefined : "idle"}>
      <PhoneWorkspaceTabs />
      <SignalLog vehicle={vehicle} holdUntil={gainEcho.holdUntil} shownGain={gainEcho.shownGain} />
      <div className="aside-hud">
        <CraftLive axis={axis} vehicle={vehicle} onCam={vehicle === "plane" ? setPlaneCam : undefined} />
        <Readouts vehicle={vehicle} />
      </div>
      <div className="aside-rest">
      <button
        type="button"
        className={controlsOpen ? "controls-toggle on" : "controls-toggle"}
        aria-expanded={controlsOpen}
        onClick={() => setControlsOpen((open) => !open)}
      >
        {t("Controls")}
      </button>
      <div className="controls" hidden={!controlsOpen}>
      <FlightBar modes={modes} vehicle={vehicle} onDisarm={resetSticks} />
      {rover ? (
        <div className={`sticks drive${sideways ? "" : " one"} axis-${stickAxis}`} aria-label={t("Virtual driving stick")}>
          {sideways ? (
            <div className="stick thr" ref={stickL} role="button" tabIndex={0} title={t("Left stick: sideways")}>
              <div className="cross" />
              <span className="tag w">{t("Left")}</span>
              <span className="tag e">{t("Right")}</span>
              <div className="knob" ref={knobL} />
            </div>
          ) : null}
          <div className="stick" ref={stickR} role="button" tabIndex={0} title={t("Up drives ahead, down backwards, left and right steer. Let go to stop.")}>
            <div className="cross" />
            <span className="tag n">{t("Ahead")}</span>
            <span className="tag s">{t("Backwards")}</span>
            <span className="tag w">{t("Left")}</span>
            <span className="tag e">{t("Right")}</span>
            <div className="knob" ref={knobR} />
          </div>
        </div>
      ) : (
      <div className={`sticks axis-${stickAxis}`} aria-label={t("Virtual Mode 2 sticks")}>
        <div className="stick thr" ref={stickL} role="button" tabIndex={0} title={stickAxis === "d" ? t("Left stick: throttle (up-down)") : stickAxis === "yaw" ? t("Left stick: yaw (left-right)") : t("Left stick: throttle and yaw")}>
          <div className="cross" />
          <span className="tag n">{t("Thr")}</span>
          <span className="tag s">{t("Thr−")}</span>
          <span className="tag w">{t("Yaw−")}</span>
          <span className="tag e">{t("Yaw+")}</span>
          <div className="knob" ref={knobL} />
        </div>
        <div className="stick" ref={stickR} role="button" tabIndex={0} title={stickAxis === "pitch" ? t("Right stick: pitch (up-down)") : t("Right stick: roll (left-right)")}>
          <div className="cross" />
          <span className="tag n">{t("pitch")}</span>
          <span className="tag s">{t("pitch")}</span>
          <span className="tag w">{t("Roll−")}</span>
          <span className="tag e">{t("Roll+")}</span>
          <div className="knob" ref={knobR} />
        </div>
      </div>
      )}
      </div>
      <div className="log-label">{t("Log")}</div>
      <div className="log" ref={logEl}>
        {log.map((row, idx) => (
          <div className="row" key={idx}>
            <span className="t">{row.t}</span>
            <span className={row.kind} title={row.msg}>{row.msg}</span>
          </div>
        ))}
      </div>
      </div>
    </aside>
  );
}
