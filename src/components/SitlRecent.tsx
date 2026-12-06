import "./SitlRecent.css";
import { useEffect, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import { useSitlLaunch, type SitlLaunchInfo } from "../lib/sitlLaunch";
import { PLANE_OPTIONS, sitlModel, type ModelFile } from "../lib/sitlModels";

/**
 * The last SITL launches, so a previous simulation starts again in one click: vehicle, physics model, plane options,
 * model file, engine, home and speedup. Wipe is not kept: a relaunch never erases the parameters.
 */
export type SitlLaunchSetup = {
  vehicle: "copter" | "plane";
  /** Unset: the app's default build. */
  engine?: "native" | "wasm";
  model: string;
  options: string[];
  file: ModelFile | null;
  home: string;
  speedup: number;
};

type Entry = SitlLaunchSetup & { at: number; count: number; pinned?: boolean };

const KEY = "arduloops.sitl.recent";
/** Unpinned launches kept per vehicle. */
const KEEP = 10;
/** Pinned setups per vehicle: they stay on top and never drop off. */
export const PIN_MAX = 5;
/** Unpinned rows shown before More. */
const SHOWN = 3;
const EVENT = "arduloops:sitl-recent";

/** Same simulation: speedup and time are not part of it. */
function sameSim(a: SitlLaunchSetup, b: SitlLaunchSetup): boolean {
  return (
    a.vehicle === b.vehicle &&
    (a.engine ?? "native") === (b.engine ?? "native") &&
    a.model === b.model &&
    [...a.options].sort().join(",") === [...b.options].sort().join(",") &&
    JSON.stringify(a.file ?? null) === JSON.stringify(b.file ?? null) &&
    a.home.replace(/\s+/g, "") === b.home.replace(/\s+/g, "")
  );
}

let cache: Entry[] | null = null;

function load(): Entry[] {
  if (cache) return cache;
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) || "[]");
    cache = Array.isArray(raw)
      ? raw.filter((e): e is Entry => e && (e.vehicle === "copter" || e.vehicle === "plane") && typeof e.model === "string" && typeof e.home === "string")
      : [];
  } catch {
    cache = [];
  }
  return cache;
}

function save(list: Entry[]): void {
  cache = list;
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* ignore */
  }
  window.dispatchEvent(new Event(EVENT));
}

function subscribe(fn: () => void): () => void {
  const onStorage = (ev: StorageEvent) => {
    if (ev.key === KEY) {
      cache = null;
      fn();
    }
  };
  window.addEventListener(EVENT, fn);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(EVENT, fn);
    window.removeEventListener("storage", onStorage);
  };
}

/** Note a launch: the same simulation moves to the top; per vehicle, unpinned ones past the limit drop off. */
export function recordSitlLaunch(setup: SitlLaunchSetup): void {
  const list = load();
  const old = list.find((e) => sameSim(e, setup));
  const entry: Entry = { ...setup, options: [...setup.options], at: Date.now(), count: (old?.count ?? 0) + 1, pinned: old?.pinned };
  const rest = list.filter((e) => e !== old);
  const other = rest.filter((e) => e.vehicle !== setup.vehicle);
  const pinned = rest.filter((e) => e.vehicle === setup.vehicle && e.pinned);
  const loose = rest.filter((e) => e.vehicle === setup.vehicle && !e.pinned).sort((a, b) => b.at - a.at);
  save([entry, ...pinned, ...loose.slice(0, entry.pinned ? KEEP : KEEP - 1), ...other]);
}

const RECORDED = "arduloops.sitl.recorded";

/** The setup a bridge launch was made with, as the list keeps it. */
export function setupOfLaunch(info: SitlLaunchInfo): SitlLaunchSetup {
  const text = info.files.find((f) => f.name === "model.json")?.text;
  let file: ModelFile | null = null;
  try {
    file = text ? (JSON.parse(text) as ModelFile) : null;
  } catch {
    file = null;
  }
  return { vehicle: info.vehicle, engine: info.engine, model: info.model, options: [...info.options], file, home: info.home, speedup: info.speedup };
}

/**
 * Note each new SITL run once, whoever started it: the rail, the home page, or the assistant. The run's start time is
 * kept, so reloading the app does not count the same run again.
 */
export function useRecordSitlRuns(): void {
  const info = useSitlLaunch();
  useEffect(() => {
    if (!info) return;
    const key = String(info.started_ms);
    try {
      if (localStorage.getItem(RECORDED) === key) return;
      localStorage.setItem(RECORDED, key);
    } catch {
      /* ignore */
    }
    recordSitlLaunch(setupOfLaunch(info));
  }, [info]);
}

function update(target: Entry, change: (e: Entry) => Entry | null): void {
  save(load().flatMap((e) => (e === target ? (change(e) ?? []) : [e])));
}

function homeText(home: string): string {
  const [lat, lon] = home.split(",").map((v) => Number(v));
  return Number.isFinite(lat) && Number.isFinite(lon) ? `${lat.toFixed(4)}, ${lon.toFixed(4)}` : home;
}

function PinIcon({ on }: { on: boolean }) {
  return (
    <svg viewBox="0 0 12 12" aria-hidden="true">
      <path d="M4.2 1.5h3.6l-.5 3.3 1.9 1.6v.9H2.8v-.9l1.9-1.6zM6 7.3v3.4" fill={on ? "currentColor" : "none"} />
    </svg>
  );
}

export function SitlRecent({
  vehicle,
  current,
  defaultHome,
  running,
  disabled,
  onPick,
}: {
  /** The vehicle picked in the rail; only its launches are listed. */
  vehicle: "copter" | "plane";
  /** The rail's settings now; the matching row is marked. */
  current: SitlLaunchSetup;
  defaultHome: string;
  /** A start stops the running simulation first. */
  running: boolean;
  disabled: boolean;
  onPick: (setup: SitlLaunchSetup) => void;
}) {
  const t = useT();
  const all = useSyncExternalStore(subscribe, load, load).filter((e) => e.vehicle === vehicle);
  const [more, setMore] = useState(false);
  if (!all.length) return null;
  const pinned = all.filter((e) => e.pinned).sort((a, b) => b.at - a.at);
  const loose = all.filter((e) => !e.pinned).sort((a, b) => b.at - a.at);
  const full = pinned.length >= PIN_MAX;
  const shown = [...pinned, ...(more ? loose : loose.slice(0, SHOWN))];
  const homeOf = (e: Entry) => e.home.replace(/\s+/g, "");
  // A tag on a row only for a setting that differs between the listed rows: it tells them apart.
  const varies = (pick: (e: Entry) => unknown) => new Set(shown.map(pick)).size > 1;
  const vary = { engine: varies((e) => e.engine ?? ""), speed: varies((e) => e.speedup), home: varies(homeOf) };

  return (
    <section className="sitl-recent" aria-label={t("Recent simulations")}>
      <h5>{t("Recent simulations")}</h5>
      <ul>
        {shown.map((e) => {
          const model = sitlModel(e.vehicle, e.model);
          const name = model ? (e.vehicle === "plane" ? t(model.label) : model.label) : e.model;
          const opts = e.options.map((o) => t(PLANE_OPTIONS.find((p) => p.suffix === o)?.label ?? o));
          const file = e.file ? (typeof e.file.mass === "number" ? t("own file · {kg} kg", { kg: e.file.mass }) : t("own file")) : "";
          // Only what differs from a plain start goes on the row; everything is in the tooltip.
          const tags = [
            vary.engine ? (e.engine === "wasm" ? "WASM" : t("native")) : "",
            vary.speed ? `${e.speedup}×` : "",
            vary.home ? (homeOf(e) === defaultHome ? t("default home") : t("own home")) : "",
          ].filter(Boolean);
          const label = [name, ...opts, file].filter(Boolean).join(" · ");
          const tip = [
            label,
            t("home {home}", { home: homeText(e.home) }),
            t("speedup {n}×", { n: e.speedup }),
            e.engine === "wasm" ? "WASM" : "",
            e.count > 1 ? t("started {n} times", { n: e.count }) : "",
            running ? t("Stop the running simulation and start this one") : t("Start this simulation again"),
          ].filter(Boolean).join("\n");
          const now = sameSim(e, current);
          const pinOff = !e.pinned && full;
          return (
            <li key={`${e.at}-${e.model}`} className={[now && "now", e.pinned && "pinned"].filter(Boolean).join(" ") || undefined}>
              <button type="button" className="sitl-recent-go" disabled={disabled} title={tip} onClick={() => onPick(e)}>
                <span className="sitl-recent-play" aria-hidden="true">▶</span>
                <b>{label}</b>
                {tags.length ? <span className="sitl-recent-tags">{tags.join(" · ")}</span> : null}
              </button>
              <button
                type="button"
                className={`sitl-recent-ico pin${e.pinned ? " on" : ""}`}
                aria-pressed={!!e.pinned}
                aria-label={e.pinned ? t("Unpin") : t("Pin")}
                disabled={pinOff}
                title={e.pinned ? t("Unpin") : pinOff ? t("Up to {n} pinned. Unpin one first.", { n: PIN_MAX }) : t("Pin: keep it at the top")}
                onClick={() => update(e, (x) => ({ ...x, pinned: !x.pinned }))}
              >
                <PinIcon on={!!e.pinned} />
              </button>
              <button type="button" className="sitl-recent-ico" aria-label={t("Remove from the list")} title={t("Remove from the list")} onClick={() => update(e, () => null)}>
                ×
              </button>
            </li>
          );
        })}
      </ul>
      {loose.length > SHOWN ? (
        <button type="button" className="sitl-recent-more" aria-expanded={more} onClick={() => setMore(!more)}>
          {more ? t("Show fewer") : t("More… ({n})", { n: loose.length - SHOWN })}
        </button>
      ) : null}
    </section>
  );
}
