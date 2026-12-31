import "./LinkChip.css";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type FormEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { tDetail, useT } from "../i18n/i18n";
import { APP_HTTP, formatLink, LINK_ASKED_EVENT, linkLabel, parseLink, type LinkKind } from "../mav/link";
import { splitNote } from "../lib/vehicleHeader";
import { VEHICLE_SAVED } from "./ControllerBoard";
import { useStorePicked } from "../mav/view";
import { usePhone } from "../lib/phone";
import { portTitle, usePorts } from "../lib/ports";
import type { Vehicle } from "../lib/vehicle";

type ChipState = "off" | "wait" | "boot" | "bad" | "on" | "other";
export type SerialPort = { name: string; label: string };

export function isIdleDetail(detail: string | undefined): boolean {
  return (
    detail === "відключено" ||
    detail === "немає лінку" ||
    detail === "Disconnected" ||
    detail === "No link"
  );
}

export function isWaitDetail(detail: string | undefined): boolean {
  return /^чекаємо HEARTBEAT \(/i.test(detail || "") || /^Waiting HEARTBEAT \(/i.test(detail || "");
}

function isBootDetail(detail: string | undefined): boolean {
  return detail === "ребут…" || detail === "Rebooting…";
}

function portChoice(name: string, label: string): string {
  const port = name.trim();
  let title = label.trim();
  const wrapped = `(${port})`;
  if (title.toLowerCase().endsWith(wrapped.toLowerCase())) {
    title = title.slice(0, title.length - wrapped.length).trim().replace(/[\s—-]+$/, "");
  } else if (title.toLowerCase().startsWith(port.toLowerCase())) {
    title = title.slice(port.length).replace(/^[\s—-]+/, "");
  }
  if (!title || title.toLowerCase() === port.toLowerCase()) return port;
  return `${port} — ${title}`;
}

/** One or two words for the chip. The panel shows the whole bridge detail. */
function shortReason(detail: string, t: ReturnType<typeof useT>): string {
  if (/^(порт зайнятий|port in use) \(/i.test(detail)) return t("Port in use");
  if (/^(немає|No) HEARTBEAT \(/i.test(detail)) return t("No HEARTBEAT");
  if (/^(немає|No) MAVLink \(/i.test(detail)) return t("No MAVLink");
  if (detail.includes("ATTITUDE")) return t("No ATTITUDE");
  if (/USB/i.test(detail)) return t("USB busy");
  return tDetail(detail);
}

type Telemetry = { hz: number; got: number; total: number; file: string };

function sameTelemetry(a: Telemetry, b: Telemetry): boolean {
  return a.hz === b.hz && a.got === b.got && a.total === b.total && a.file === b.file;
}

export function LinkChip({
  linked,
  detail,
  rebooting,
  armed,
  live,
  shell,
  away = false,
  sitl,
  sourceKnown,
  kind,
  value,
  serialPorts,
  history,
  android,
  onKind,
  onValue,
  onRefreshPorts,
  onLink,
  onStop,
  onShowFrame,
}: {
  linked: boolean;
  detail: string;
  rebooting: boolean;
  armed: boolean;
  live: Vehicle | null;
  shell: "home" | Vehicle;
  /** A board screen is open (saved, or the one on the link), not the live vehicle view. */
  away?: boolean;
  sitl: boolean;
  sourceKnown: boolean;
  kind: LinkKind;
  value: string;
  serialPorts: SerialPort[];
  history: string[];
  android: boolean;
  onKind: (kind: LinkKind) => void;
  onValue: (value: string) => void;
  onRefreshPorts: () => void;
  onLink: (kind: LinkKind, value: string) => void;
  onStop: () => void;
  onShowFrame: (frame: Vehicle) => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ top: number; right: number }>({ top: 48, right: 16 });
  const chip = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const main = useRef<HTMLButtonElement>(null);
  const tel = useStorePicked<Telemetry>(
    (s) => ({
      hz: s.ok ? s.att_hz || 0 : 0,
      got: s.ok ? Object.keys(s.params || {}).length : 0,
      total: s.ok ? s.param_count || 0 : 0,
      file: s.ok ? s.param_file || "" : "",
    }),
    sameTelemetry,
  );

  const real: ChipState = linked
    ? live && (away || (shell !== "home" && shell !== live))
      ? "other"
      : "on"
    : rebooting || isBootDetail(detail)
      ? "boot"
      : isWaitDetail(detail)
        ? "wait"
        : !detail || isIdleDetail(detail)
          ? "off"
          : "bad";
  // The link saved from last time is tried at start. Until the user asks for a link, or one has worked,
  // a link that does not answer reads "not linked" with the address, not an error they never caused.
  const [asked, setAsked] = useState(false);
  // The panel opens by itself once when a link the user asked for fails, never after one that worked.
  const shown = useRef(true);
  // The bridge detail when the user asked: an error still showing from before is not the answer.
  const askedOn = useRef<string | null>(null);
  const detailNow = useRef(detail);
  detailNow.current = detail;
  useEffect(() => {
    const onAsk = () => {
      setAsked(true);
      shown.current = false;
      askedOn.current = detailNow.current;
    };
    window.addEventListener(LINK_ASKED_EVENT, onAsk);
    return () => window.removeEventListener(LINK_ASKED_EVENT, onAsk);
  }, []);
  useEffect(() => {
    if (!linked) return;
    setAsked(true);
    shown.current = true;
  }, [linked]);
  const state: ChipState = !asked && !sitl && (real === "bad" || real === "wait") ? "off" : real;
  useEffect(() => {
    // Any new word from the bridge after the ask clears the old one, so the same error coming back counts.
    if (askedOn.current !== null && detail !== askedOn.current) askedOn.current = null;
    // A SITL that is still starting refuses the link for a few seconds; that is not a failure to show.
    if (state !== "bad" || shown.current || askedOn.current !== null || sitl) return;
    shown.current = true;
    setOpen(true);
  }, [state, detail, sitl]);
  const url = formatLink(kind, value);
  const [port, baud = "115200"] = value.split("@");
  const loading = linked && tel.total > 0 && tel.got < tel.total;
  const pct = loading ? Math.min(100, (100 * tel.got) / tel.total) : 0;
  // "1427 in 329 ms" when the set came as one file; anything else is why it did not.
  const fileMs = /^\d+(?: of \d+)? in (\d+) ms/.exec(tel.file)?.[1];
  const paramsHow = fileMs
    ? t("Loaded as one file in {s} s", { s: (Number(fileMs) / 1000).toFixed(1) })
    : tel.file
      ? t("Loading as a list: this link has no parameter file")
      : "";
  const source = sourceKnown ? (sitl ? t("SITL") : t("board")) : null;
  // On the chip, the controller by name: the note's first line, else the board name. A simulator
  // is shown by the lit SITL button instead.
  const name = useControllerName(linked && !sitl);

  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const box = chip.current?.getBoundingClientRect();
      if (box) setPos({ top: Math.round(box.bottom + 6), right: Math.max(8, Math.round(window.innerWidth - box.right)) });
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    panel.current?.focus({ preventScroll: true });
    const onDown = (ev: PointerEvent) => {
      const node = ev.target as Node;
      if (chip.current?.contains(node) || panel.current?.contains(node)) return;
      setOpen(false);
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key !== "Escape") return;
      setOpen(false);
      main.current?.focus();
    };
    document.addEventListener("pointerdown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  function connect(nextKind: LinkKind, nextValue: string) {
    onLink(nextKind, nextValue);
    setOpen(false);
  }

  function onSubmit(ev: FormEvent) {
    ev.preventDefault();
    connect(kind, value);
  }

  let label: ReactNode;
  let action: { text: string; run: () => void; icon?: "go" | "retry" } | null = null;
  const phone = usePhone();
  // The vehicle on the link is named by its board when it has a name; the frame word is the fallback.
  const who = name || (live ? t(live) : "");
  if (state === "on") {
    label = (
      <>
        {name ? <span className="lc-name" title={name}>{name}</span> : live ? <span className="lc-frame">{t(live)}</span> : null}
        {tel.hz ? <span className="lc-hz">{tel.hz} Hz</span> : null}
        {!live && !name && !tel.hz ? <span>{t("Linked")}</span> : null}
      </>
    );
    // On Home the vehicle on the link is one click away.
    if (live && shell === "home") action = { text: t("Open {frame}", { frame: who }), run: () => onShowFrame(live), icon: "go" };
  } else if (state === "other" && live) {
    label = <span title={name || undefined}>{t("{frame} on link", { frame: who })}</span>;
    action = { text: t("Show"), run: () => onShowFrame(live), icon: "go" };
  } else if (state === "wait") {
    label = <span>{t("Waiting HEARTBEAT")}</span>;
  } else if (state === "boot") {
    label = <span>{t("Rebooting…")}</span>;
  } else if (state === "bad") {
    label = <span>{shortReason(detail, t)}</span>;
    action = { text: t("Retry"), run: () => onLink(kind, value), icon: "retry" };
  } else {
    label = <span className="lc-url">{linkLabel(url)}</span>;
    action = { text: t("Link"), run: () => onLink(kind, value), icon: "go" };
  }
  // A phone header has room for the action's icon only; its label keeps the words.
  const iconOnly = phone && action?.icon ? action.icon : null;

  const title =
    state === "on" || state === "other"
      ? t("Linked · {frame}", { frame: live ? t(live) : "MAVLink" })
      : state === "wait"
        ? t("Waiting for HEARTBEAT")
        : state === "boot"
          ? t("Rebooting…")
          : state === "bad"
            ? t("No link")
            : t("Not connected");
  const sub = state === "on" || state === "other" ? [live ? t(live) : "", detail || url].filter(Boolean).join(" · ") : state === "off" ? url : tDetail(detail);
  // In the panel the field shows the address, so "off" needs no second line, and a refused connection says so in words.
  const panelSub =
    state === "off"
      ? ""
      : state === "bad" && /^(немає|No) MAVLink \(/i.test(detail)
        ? t("Nothing answers on {link}.", { link: linkLabel(url) })
        : sub;
  const recent = history.filter((u) => u.toLowerCase() !== url.toLowerCase() || linked);
  const ports = usePorts(open && !linked && !android);
  const found = linked ? [] : ports.filter((p) => p.ardupilot);

  return (
    <>
      <div ref={chip} className={`lc ${state}${armed && linked ? " armed" : ""}${open ? " open" : ""}`}>
        <button
          ref={main}
          type="button"
          className="lc-main"
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-label={`${t("Connection")}: ${title}`}
          title={sub}
          onClick={() => setOpen((on) => !on)}
        >
          {state === "wait" || state === "boot" ? <i className="lc-spin" aria-hidden="true" /> : <i className="lc-dot" aria-hidden="true" />}
          <span className="lc-text">{label}</span>
          <i className="lc-caret" aria-hidden="true" />
          {loading ? (
            <span
              className="lc-bar"
              role="progressbar"
              aria-valuemin={0}
              aria-valuemax={tel.total}
              aria-valuenow={tel.got}
              aria-label={t("Parameters {received} of {total}", { received: tel.got, total: tel.total })}
            >
              <span style={{ width: `${pct}%` }} />
            </span>
          ) : null}
        </button>
        {action ? (
          <button
            type="button"
            className="lc-act"
            onClick={action.run}
            title={iconOnly ? action.text : undefined}
            aria-label={iconOnly ? action.text : undefined}
          >
            {iconOnly ? (
              <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
                <path
                  d={iconOnly === "retry" ? "M9.8 4.2A4 4 0 1 0 10 7M10 1.8v2.6H7.4" : "M2 6h7M6 2.5 9.5 6 6 9.5"}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.6"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </svg>
            ) : (
              action.text
            )}
          </button>
        ) : null}
      </div>
      {open
        ? createPortal(
            <>
              <div className="lc-back" aria-hidden="true" onClick={() => setOpen(false)} />
              <div
                ref={panel}
                className={`lc-panel ${state}`}
                role="dialog"
                aria-label={t("Connection")}
                tabIndex={-1}
                style={{ "--lc-top": `${pos.top}px`, "--lc-right": `${pos.right}px` } as CSSProperties}
              >
                <i className="lc-grab" aria-hidden="true" />
                <div className="lc-head">
                  {state === "wait" || state === "boot" ? <i className="lc-spin" aria-hidden="true" /> : <i className="lc-dot" aria-hidden="true" />}
                  <div>
                    <b>
                      {title}
                      {armed && linked ? <span className="lc-armed"> · {t("armed")}</span> : null}
                    </b>
                    {panelSub ? <span>{panelSub}</span> : null}
                  </div>
                </div>
                {linked ? (
                  <div className="lc-tiles">
                    <div>
                      <span>{t("Source")}</span>
                      <b className={source ? (sitl ? "lc-src sitl" : "lc-src board") : undefined}>{source || "—"}</b>
                    </div>
                    <div>
                      <span>{t("Attitude")}</span>
                      <b>{tel.hz ? `${tel.hz} Hz` : "—"}</b>
                    </div>
                    <div title={paramsHow || undefined}>
                      <span>{t("Params")}</span>
                      <b>{tel.total ? (loading ? `${tel.got}/${tel.total}` : tel.total) : tel.got || "—"}</b>
                    </div>
                  </div>
                ) : null}
                {live && linked && (shell !== live || away) ? (
                  <button type="button" className="lc-wide" onClick={() => { onShowFrame(live); setOpen(false); }}>
                    {state === "other" ? t("Show {frame}", { frame: t(live) }) : t("Open {frame} view", { frame: t(live) })}
                  </button>
                ) : null}
                {found.length ? (
                  <div className="lc-found">
                    <span>{t("Found on USB")}</span>
                    {found.map((p) => (
                      <button key={p.name} type="button" onClick={() => connect("serial", `${p.name}@115200`)}>
                        <i className="lc-dot" aria-hidden="true" />
                        <b>ArduPilot · {p.name}</b>
                        {/* The device name, unless it only repeats "ArduPilot". */}
                        {portTitle(p) && portTitle(p).toLowerCase() !== "ardupilot" ? <small>{portTitle(p)}</small> : null}
                        <em>{t("Connect")}</em>
                      </button>
                    ))}
                  </div>
                ) : null}
                <form className="lc-form" onSubmit={onSubmit}>
                  <div className="lc-seg" role="radiogroup" aria-label="MAVLink">
                    {(android ? (["udp", "tcp"] as const) : (["serial", "udp", "tcp"] as const)).map((k) => (
                      <button key={k} type="button" role="radio" aria-checked={kind === k} className={kind === k ? "on" : undefined} onClick={() => onKind(k)}>
                        {k === "serial" ? "USB" : k.toUpperCase()}
                      </button>
                    ))}
                  </div>
                  <div className="lc-row">
                    {kind === "serial" ? (
                      <>
                        <select
                          className="lc-port"
                          aria-label={t("Serial port")}
                          value={port}
                          onPointerDown={onRefreshPorts}
                          onFocus={onRefreshPorts}
                          onChange={(ev) => onValue(`${ev.target.value}@${baud}`)}
                        >
                          {(serialPorts.length ? serialPorts : [{ name: port, label: port || "—" }]).map((p) => (
                            <option key={p.name || "none"} value={p.name}>
                              {portChoice(p.name, p.label) || "—"}
                            </option>
                          ))}
                        </select>
                        <input
                          className="lc-baud"
                          value={baud}
                          onChange={(ev) => onValue(`${port}@${ev.target.value.replace(/\D/g, "")}`)}
                          inputMode="numeric"
                          aria-label={t("Baud")}
                          placeholder="115200"
                        />
                      </>
                    ) : (
                      <input
                        value={value}
                        onChange={(ev) => onValue(ev.target.value)}
                        spellCheck={false}
                        autoComplete="off"
                        aria-label={kind === "udp" ? t("UDP port or host:port") : t("TCP host:port")}
                        placeholder={kind === "udp" ? "14550" : "127.0.0.1:5760"}
                      />
                    )}
                  </div>
                  {recent.length ? (
                    <div className="lc-recent">
                      <span>{t("Recent links")}</span>
                      <ul>
                        {recent.map((u) => {
                          const on = linked && u === detail;
                          return (
                            <li key={u}>
                              <button
                                type="button"
                                aria-current={on || undefined}
                                onClick={() => {
                                  const parsed = parseLink(u);
                                  connect(parsed.kind, parsed.value);
                                }}
                              >
                                <span>{linkLabel(u)}</span>
                                {on ? <em>{t("current")}</em> : null}
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    </div>
                  ) : null}
                  <div className="lc-btns">
                    <button type="submit" className="lc-go">
                      {state === "off" || state === "bad" ? t("Connect") : t("Reconnect")}
                    </button>
                    {state === "off" ? null : (
                      <button type="button" className="lc-stop" onClick={() => { onStop(); setOpen(false); }}>
                        {t("Disconnect")}
                      </button>
                    )}
                  </div>
                </form>
              </div>
            </>,
            document.body,
          )
        : null}
    </>
  );
}

/** The linked controller's name: its note's first line, else its board name. */
function useControllerName(on: boolean): string {
  const id = useStorePicked((s) => (s.ok ? `${s.boot_uid ?? ""}|${s.board_name ?? ""}` : ""));
  const board = id.split("|")[1] ?? "";
  const [title, setTitle] = useState("");
  useEffect(() => {
    if (!on || !id) {
      setTitle("");
      return;
    }
    let ac = new AbortController();
    const load = () => {
      ac.abort();
      ac = new AbortController();
      void fetch(`${APP_HTTP}/firmware-library`, { cache: "no-store", signal: ac.signal })
        .then((response) => (response.ok ? response.json() : null))
        .then((value: { controller?: { comment?: string } | null } | null) => setTitle(splitNote(value?.controller?.comment).title))
        .catch(() => {});
    };
    load();
    window.addEventListener(VEHICLE_SAVED, load);
    return () => {
      ac.abort();
      window.removeEventListener(VEHICLE_SAVED, load);
    };
  }, [on, id]);
  return on ? title || board : "";
}
