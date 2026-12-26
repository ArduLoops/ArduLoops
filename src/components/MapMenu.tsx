import "./MapMenu.css";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useT } from "../i18n/i18n";

/** Null when done, else the reason it was not. */
type Outcome = string | null | Promise<string | null>;

export type MenuForm = {
  /** What the press will do, when the label does not say it all. */
  text?: string;
  /** Without a field the form is a plain confirmation. */
  field?: { label: string; start: number; min: number; max: number };
  /** A free text field instead of a number. */
  line?: { label: string; hint: string };
  go: string;
  submit: (value: number, line: string) => Outcome;
};

export type MenuItem = {
  id: string;
  label: string;
  note?: string;
  /** Why it cannot be chosen now. */
  off?: string | null;
  danger?: boolean;
  /** Exactly one of these. */
  run?: () => Outcome;
  form?: MenuForm;
  items?: MenuItem[];
};

export type MenuGroup = { id: string; label?: string; text?: string | null; items: MenuItem[] };

const WIDTH = 236;

/** The map's context menu. An item acts at once, or opens its form or its own list in the same window. */
export function MapMenu({ at, title, groups, onClose }: { at: { x: number; y: number }; title: string; groups: MenuGroup[]; onClose: () => void }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(0);
  const [openId, setOpenId] = useState<string | null>(null);
  // The field keeps the height or speed it opened with: live telemetry must not change it under the hand.
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const open = openId ? groups.flatMap((g) => g.items).find((it) => it.id === openId) : undefined;

  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const key = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") close.current();
    };
    // The map closes the menu by itself, so that the click does not add a waypoint.
    const down = (ev: PointerEvent) => {
      const el = ev.target as Element | null;
      if (el && !ref.current?.contains(el) && !el.closest(".mission-map svg")) close.current();
    };
    window.addEventListener("keydown", key);
    window.addEventListener("pointerdown", down, true);
    return () => {
      window.removeEventListener("keydown", key);
      window.removeEventListener("pointerdown", down, true);
    };
  }, []);
  useLayoutEffect(() => {
    const h = ref.current?.offsetHeight ?? 0;
    if (h !== height) setHeight(h);
  });
  // The first item takes the focus, so the arrows work at once; in a form, its field.
  useEffect(() => {
    if (window.matchMedia("(pointer: coarse)").matches) return;
    const el = ref.current?.querySelector<HTMLElement>("input, .map-menu-go, .map-menu-item:not(:disabled)");
    el?.focus({ preventScroll: true });
    if (el instanceof HTMLInputElement) el.select();
  }, [openId]);

  async function settle(outcome: Outcome) {
    setError(null);
    setBusy(true);
    const reason = await outcome;
    setBusy(false);
    if (reason) setError(reason);
    else close.current();
  }

  function choose(it: MenuItem) {
    if (it.off || busy) return;
    if (it.run) {
      void settle(it.run());
      return;
    }
    setError(null);
    setText(it.form?.field ? String(it.form.field.start) : "");
    setOpenId(it.id);
  }

  function arrows(ev: ReactKeyboardEvent) {
    const step = ev.key === "ArrowDown" ? 1 : ev.key === "ArrowUp" ? -1 : 0;
    if (!step || (ev.target as Element).tagName === "INPUT") return;
    ev.preventDefault();
    const all = [...(ref.current?.querySelectorAll<HTMLElement>("button:not(:disabled)") ?? [])];
    const i = all.indexOf(document.activeElement as HTMLElement);
    all[(i + step + all.length) % all.length]?.focus();
  }

  const row = (it: MenuItem) => (
    <button
      key={it.id}
      type="button"
      role="menuitem"
      className={"map-menu-item" + (it.danger ? " danger" : "")}
      disabled={!!it.off || busy}
      title={it.off ?? undefined}
      onClick={() => choose(it)}
    >
      <span>{it.label}</span>
      {it.items ? <small aria-hidden="true">›</small> : it.note ? <small>{it.note}</small> : null}
    </button>
  );

  const field = open?.form?.field;
  const value = Number(text);
  const good = !field || (text.trim() !== "" && Number.isFinite(value) && value >= field.min && value <= field.max);
  const left = at.x + 12 + WIDTH <= window.innerWidth - 8 ? at.x + 12 : at.x - 12 - WIDTH;
  const place = {
    left: Math.max(8, Math.min(window.innerWidth - WIDTH - 8, left)),
    top: Math.max(8, Math.min(window.innerHeight - height - 8, at.y - 14)),
  };
  return (
    <div ref={ref} className="map-menu" style={place} role="menu" aria-label={title} onKeyDown={arrows} onContextMenu={(ev) => ev.preventDefault()}>
      {open ? (
        <>
          <button type="button" className="map-menu-item" disabled={busy} onClick={() => { setOpenId(null); setError(null); }}>
            <span>‹ {open.label}</span>
          </button>
          {open.items?.map(row)}
          {open.form ? (
            <form
              onSubmit={(ev) => {
                ev.preventDefault();
                if (!open.form || open.off || !good || busy) return;
                void settle(open.form.submit(value, text));
              }}
            >
              {open.form.text ? <p>{open.form.text}</p> : null}
              {field ? (
                <label>
                  {field.label}
                  <input type="number" step="any" min={field.min} max={field.max} value={text} onChange={(ev) => setText(ev.target.value)} />
                </label>
              ) : null}
              {open.form.line ? (
                <label className="wide">
                  {open.form.line.label}
                  <input type="text" placeholder={open.form.line.hint} value={text} onChange={(ev) => setText(ev.target.value)} />
                </label>
              ) : null}
              {field && !good ? <p className="warn">{t("From {a} to {b}.", { a: field.min, b: field.max })}</p> : null}
              {open.off ? <p className="warn">{open.off}</p> : null}
              <button type="submit" className="cyan map-menu-go" disabled={!good || !!open.off || busy}>
                {busy ? t("Sending…") : open.form.go}
              </button>
            </form>
          ) : null}
        </>
      ) : (
        <>
          <p>{title}</p>
          {groups.map((g) => (
            <div key={g.id} role="group" aria-label={g.label} style={{ display: "contents" }}>
              {g.label ? <div className="map-menu-group">{g.label}</div> : null}
              {g.text ? <p className="warn">{g.text}</p> : null}
              {g.items.map(row)}
            </div>
          ))}
        </>
      )}
      {error ? <p className="bad" role="alert">{error}</p> : null}
    </div>
  );
}
