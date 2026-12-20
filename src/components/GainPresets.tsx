import "./GainPresets.css";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useT } from "../i18n/i18n";
import { addLog } from "../log";
import { noteUi, send } from "../mav/cmd";
import { isSitl } from "../mav/sim";
import { getLatest } from "../mav/store";
import { frameLive, usePicked } from "../mav/view";
import { paramOf } from "./GainRow";

type PresetName = "wool" | "stock" | "hot";

const PRESET = {
  // Sluggish (2026-12-09): P×0.2 still tracked on the SITL quad (roll reached 90% in 0.72 s against 0.55 s);
  // at about 1/20 the actual rate peaks at half the desired and the return to level is slow, visibly.
  wool: { p: 0.006, i: 0.004, d: 0.0005 },
  stock: { p: 0.135, i: 0.135, d: 0.0036, tc: 0.1, acc: 1100, rmax: 0 },
  hot: { p: 0.675, i: 0.135, d: 0.0036 },
};

/**
 * The log line "P a → b" for a rate P change. A preset writes its own log line, so the echo waits until
 * `holdUntil` and takes the preset's P as already shown.
 */
export const gainEcho = { holdUntil: { current: 0 }, shownGain: { current: "" } };

function applyPreset(name: PresetName, t: ReturnType<typeof useT>) {
  const before = getLatest();
  if (!frameLive("copter", before) || !(isSitl(before.params) || before.sitl_running)) return;
  const pset = PRESET[name];
  const ang = name === "wool" ? 2 : 4.5;
  const written: { name: string; value: number }[] = [];
  for (const axis of ["RLL", "PIT"]) {
    written.push({ name: `ATC_RAT_${axis}_P`, value: pset.p });
    written.push({ name: `ATC_RAT_${axis}_I`, value: pset.i });
    written.push({ name: `ATC_RAT_${axis}_D`, value: pset.d });
    written.push({ name: `ATC_ANG_${axis}_P`, value: ang });
  }
  if ("tc" in pset && pset.tc != null) {
    written.push({ name: "ATC_INPUT_TC", value: pset.tc });
    written.push({ name: "ATC_ACC_R_MAX", value: pset.acc });
    written.push({ name: "ATC_ACC_P_MAX", value: pset.acc });
    written.push({ name: "ATC_RATE_R_MAX", value: pset.rmax });
    written.push({ name: "ATC_RATE_P_MAX", value: pset.rmax });
  }
  gainEcho.holdUntil.current = Date.now() + 1500;
  send({ op: "preset", name });
  noteUi(written.map((row) => ({ kind: "param", name: row.name, value: row.value, from: paramOf(before, row.name) })));
  gainEcho.shownGain.current = pset.p.toFixed(3);
  if ("tc" in pset && pset.tc != null) {
    addLog(
      t("Stock · P {p} I {i} D {d} · TC {tc} ACC {acc} Rmax {rmax}", {
        p: pset.p,
        i: pset.i,
        d: pset.d,
        tc: pset.tc.toFixed(2),
        acc: Math.round(pset.acc),
        rmax: pset.rmax <= 0 ? t("off") : Math.round(pset.rmax),
      }),
      "cmd",
    );
  } else if (name === "wool") {
    addLog(t("Sluggish · P {p} I {i} D {d}", { p: pset.p, i: pset.i, d: pset.d }), "cmd");
  } else {
    addLog(t("Overshoot · P {p} I {i} D {d}", { p: pset.p, i: pset.i, d: pset.d }), "cmd");
  }
}

const ITEMS: { name: PresetName; label: string; cls: string }[] = [
  { name: "wool", label: "Sluggish", cls: "cyan" },
  { name: "stock", label: "Stock", cls: "" },
  { name: "hot", label: "Overshoot", cls: "hot" },
];

function presetOf(p: number): PresetName {
  return p < 0.1 ? "wool" : p < 0.4 ? "stock" : "hot";
}

/** Three roll and pitch PID sets for the copter in SITL, behind a "⋯" menu: a sluggish, the stock and an overshooting attitude. */
export function GainPresets() {
  const t = useT();
  const on = usePicked((s) => s.ok && frameLive("copter", s) && (isSitl(s.params) || !!s.sitl_running));
  const gainP = usePicked((s) => s.gain_p);
  const [held, setHeld] = useState<number | null>(null);
  const [at, setAt] = useState<{ right: number; top: number; bottom: number } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!at) return;
    const away = (ev: PointerEvent) => {
      const el = ev.target as Node;
      if (menu.current?.contains(el) || btn.current?.contains(el)) return;
      setAt(null);
    };
    const key = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") setAt(null);
    };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("keydown", key);
    };
  }, [at]);
  if (!on) return null;
  const now = presetOf(held ?? gainP ?? PRESET.stock.p);
  function pick(name: PresetName) {
    setHeld(PRESET[name].p);
    window.setTimeout(() => setHeld(null), 1500);
    applyPreset(name, t);
    setAt(null);
  }
  return (
    <>
      <button
        ref={btn}
        type="button"
        className={at ? "gain-presets-btn on" : "gain-presets-btn"}
        aria-haspopup="menu"
        aria-expanded={!!at}
        aria-label={t("PID set")}
        title={t("PID set")}
        onClick={(ev) => {
          ev.stopPropagation();
          const box = ev.currentTarget.getBoundingClientRect();
          setAt(at ? null : { right: window.innerWidth - box.right, top: box.bottom + 4, bottom: window.innerHeight - box.top + 4 });
        }}
      >
        ⋯
      </button>
      {at
        ? createPortal(
            <div
              ref={menu}
              className="gain-presets-menu"
              role="menu"
              aria-label={t("PID set")}
              // Below the button; above it when the window has no room underneath.
              style={at.top + 150 > window.innerHeight ? { right: at.right, bottom: at.bottom } : { right: at.right, top: at.top }}
            >
              <div className="gain-presets-h">{t("PID set")}</div>
              {ITEMS.map((it) => (
                <button key={it.name} type="button" role="menuitemradio" aria-checked={now === it.name} className={`${it.cls}${now === it.name ? " on" : ""}`} onClick={() => pick(it.name)}>
                  {t(it.label)}
                </button>
              ))}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
