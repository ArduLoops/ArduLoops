import "./OsdEditor.css";
import { useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type PointerEvent } from "react";
import { useT } from "../i18n/i18n";
import { addLog } from "../log";
import { copyScreen, OSD_SCREENS, OSD_TYPE, osdConflicts, osdDrawn, osdElements, osdGrid, osdParam, placeElement, TXT_RES, type Placed } from "../lib/osd";
import { useParamDocs } from "../lib/paramMeta";
import { send, writeConfirmed } from "../mav/cmd";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import type { WizardClose } from "../wizards/close";
import { FloatWindow } from "./FloatWindow";
import { NumField, pnum, Switch, useParamDraft } from "./OutputSetup";
import { vehicleOf } from "../lib/vehicle";

/** One character cell in SVG units: the MAX7456 character is 12 × 18 pixels. */
const CW = 12;
const CH = 18;
/** Rows an NTSC picture shows on a MAX7456; PAL shows all 16. */
const NTSC_ROWS = 13;

const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

/**
 * The OSD screens on their character grid. Elements come from the board's own parameters. Every edit stays a
 * draft until Write, which first lists what will change and then reads each value back.
 */
export function OsdEditor({ onClose, start = 1 }: { onClose: (report?: WizardClose) => void; start?: number }) {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const armed = useStorePicked((s) => !!s.armed);
  const params = sample.params || {};
  const docs = useParamDocs(vehicleOf(sample.frame));
  const draft = useParamDraft(params);
  const [screen, setScreen] = useState(start);
  const [picked, setPicked] = useState<string | null>(null);
  const [find, setFind] = useState("");
  const [review, setReview] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [progress, setProgress] = useState<number | null>(null);
  const [note, setNote] = useState<{ tone: "ok" | "err"; text: string } | null>(null);
  const [asked, setAsked] = useState(false);
  const written = useRef(0);
  const hold = useRef<{ id: string; px: number; py: number; x: number; y: number; w: number; h: number } | null>(null);

  const busy = progress != null;
  const ids = useMemo(() => osdElements(params, screen), [params, screen]);
  const grid = osdGrid(draft.value, screen);
  const enable = `OSD${screen}_ENABLE`;
  const live = pnum(params, enable);
  const shown = live !== 0 && ids.length > 0;
  const canWrite = sample.ok && !armed && !busy;

  const on = (id: string) => (draft.value(osdParam(screen, id, "EN")) ?? 0) !== 0;
  const at = (id: string) => ({ x: Math.round(draft.value(osdParam(screen, id, "X")) ?? 0), y: Math.round(draft.value(osdParam(screen, id, "Y")) ?? 0) });
  const about = (id: string) => docs[osdParam(screen, id, "EN")]?.doc ?? "";
  const drawn = (id: string) => osdDrawn(about(id), draft.value);
  // The wide ones that others sit on are drawn first, so they never cover what is on top of them.
  const placed: Placed[] = ids.filter((id) => on(id) && drawn(id)).map((id) => placeElement(id, at(id).x, at(id).y)).sort((a, b) => Number(b.over) - Number(a.over));
  const { overlap, outside } = osdConflicts(placed, grid);
  const query = find.trim().toUpperCase();
  const listed = ids.filter((id) => !query || id.includes(query) || about(id).toUpperCase().includes(query));
  const chosen = picked && ids.includes(picked) ? picked : null;
  const isHd = [draft.value("OSD_TYPE"), draft.value("OSD_TYPE2")].includes(OSD_TYPE.displayport);
  const isAnalog = draft.value("OSD_TYPE") === OSD_TYPE.max7456;
  const targets = OSD_SCREENS.filter((n) => n !== screen && pnum(params, `OSD${n}_ENABLE`) !== 0 && osdElements(params, n).length);

  function move(id: string, x: number, y: number) {
    if (busy) return;
    const now = at(id);
    const nx = Math.min(grid.cols - 1, Math.max(0, Math.round(x)));
    const ny = Math.min(grid.rows - 1, Math.max(0, Math.round(y)));
    if (nx !== now.x) draft.set(osdParam(screen, id, "X"), nx);
    if (ny !== now.y) draft.set(osdParam(screen, id, "Y"), ny);
    setNote(null);
  }

  function toggle(id: string, next: boolean) {
    if (busy) return;
    draft.set(osdParam(screen, id, "EN"), next ? 1 : 0);
    setPicked(id);
    setNote(null);
  }

  function grab(ev: PointerEvent<SVGGElement>, id: string) {
    if (ev.button !== 0 || busy) return;
    const svg = ev.currentTarget.ownerSVGElement?.getScreenCTM();
    if (!svg) return;
    setPicked(id);
    hold.current = { id, px: ev.clientX, py: ev.clientY, ...at(id), w: svg.a * CW, h: svg.d * CH };
    ev.currentTarget.setPointerCapture(ev.pointerId);
  }

  function drag(ev: PointerEvent<SVGGElement>) {
    const h = hold.current;
    if (h) move(h.id, h.x + (ev.clientX - h.px) / h.w, h.y + (ev.clientY - h.py) / h.h);
  }

  function key(ev: KeyboardEvent, id: string) {
    const step = ARROWS[ev.key];
    if (!step) return;
    ev.preventDefault();
    const now = at(id);
    move(id, now.x + step[0], now.y + step[1]);
  }

  async function write() {
    const changes = draft.changes.map(([name, value]) => ({ name, value, from: pnum(params, name) }));
    setProgress(0);
    setNote(null);
    const result = await writeConfirmed(changes, setProgress);
    setProgress(null);
    written.current += result.written.length;
    if (result.error || result.failed.length) {
      const text = result.error ? t(result.error) : t("The board did not confirm: {list}. Check the link and write again.", { list: result.failed.join(", ") });
      setNote({ tone: "err", text });
      addLog(text, "bad");
      // A value the bridge only assumes would hide the change: keep the draft and read the board again.
      for (const name of result.failed) send({ op: "param_read", name });
      return;
    }
    draft.discard();
    setReview(false);
    setNote({ tone: "ok", text: t("Saved. The board confirmed {n} values.", { n: result.written.length }) });
    addLog(t("Saved."), "ok");
  }

  /** ArduPilot hides a screen's elements until the screen is on, so they can be read only after this write. */
  async function turnOn() {
    setProgress(0);
    setNote(null);
    const result = live === 0 ? await writeConfirmed([{ name: enable, value: 1, from: 0 }]) : null;
    setProgress(null);
    if (result && !result.written.length) {
      setNote({ tone: "err", text: t(result.error ?? "The board did not confirm the change. Check the link and try again.") });
      return;
    }
    written.current += result?.written.length ?? 0;
    send({ op: "params_list" });
    setAsked(true);
  }

  function leave() {
    onClose({ outcome: written.current ? "completed" : "cancelled", measures: { written: written.current, screen } });
  }

  function requestClose() {
    if (busy) return;
    if (draft.changes.length) setLeaving(true);
    else leave();
  }

  const count = draft.changes.length;
  return (
    <FloatWindow title={t("OSD screens")} className="osd-win" onClose={requestClose}>
      <div className="osd">
        <div className="osd-bar">
          <div className="osd-tabs" role="tablist" aria-label={t("OSD screens")}>
            {OSD_SCREENS.filter((n) => `OSD${n}_ENABLE` in params).map((n) => (
              <button key={n} type="button" role="tab" aria-selected={n === screen} className={`frs-pill${n === screen ? " on" : ""}`} onClick={() => { setScreen(n); setAsked(false); }}>
                {t("Screen {n}", { n })}
                {(draft.value(`OSD${n}_ENABLE`) ?? 0) === 0 ? <i>{t("Off")}</i> : null}
              </button>
            ))}
          </div>
          {shown ? (
            <>
              {screen > 1 ? (
                <span className="osd-on">
                  <Switch on={(draft.value(enable) ?? 0) !== 0} label={t("Screen {n}", { n: screen })} disabled={busy} onChange={(next) => draft.set(enable, next ? 1 : 0)} />
                  {t("Screen on")}
                </span>
              ) : null}
              {isHd && draft.value(`OSD${screen}_TXT_RES`) != null ? (
                <select aria-label={t("Grid")} title={`OSD${screen}_TXT_RES`} disabled={busy} value={Math.round(draft.value(`OSD${screen}_TXT_RES`) ?? 0)} onChange={(e) => draft.set(`OSD${screen}_TXT_RES`, Number(e.target.value))}>
                  {TXT_RES.map((g, i) => <option key={i} value={i}>{`${g.cols} × ${g.rows}`}</option>)}
                </select>
              ) : <span className="osd-dim">{`${grid.cols} × ${grid.rows}`}</span>}
              {targets.length ? (
                <select aria-label={t("Copy this screen to…")} disabled={busy} value="" onChange={(e) => { for (const [name, value] of copyScreen(draft.value, params, screen, Number(e.target.value))) draft.set(name, value); }}>
                  <option value="" disabled>{t("Copy this screen to…")}</option>
                  {targets.map((n) => <option key={n} value={n}>{t("Screen {n}", { n })}</option>)}
                </select>
              ) : null}
            </>
          ) : null}
        </div>

        {!sample.ok ? <div className="frs-note info">{t("Connect a vehicle to read its OSD.")}</div> : null}

        {shown ? (
          <div className="osd-main">
            <div className="osd-list">
              <input type="search" value={find} onChange={(e) => setFind(e.target.value)} placeholder={t("Find an element")} aria-label={t("Find an element")} />
              <ul>
                {listed.map((id) => (
                  <li key={id} className={`${id === chosen ? "sel" : ""}${on(id) && drawn(id) ? " on" : ""}${drawn(id) ? "" : " inert"}`}>
                    <button type="button" className="osd-item" title={about(id)} onClick={() => setPicked(id)}>
                      <b>{id}</b>
                      <span>{about(id)}</span>
                    </button>
                    <Switch on={on(id)} label={id} disabled={busy} onChange={(next) => toggle(id, next)} />
                  </li>
                ))}
              </ul>
            </div>
            <div className="osd-stage">
              <svg className="osd-screen" viewBox={`0 0 ${grid.cols * CW} ${grid.rows * CH}`} style={{ aspectRatio: `${grid.cols * CW} / ${grid.rows * CH}`, width: `min(100%, calc(56dvh * ${(grid.cols * CW) / (grid.rows * CH)}))` }} role="group" aria-label={t("Screen {n}", { n: screen })}>
                <defs>
                  <pattern id="osd-cells" width={CW} height={CH} patternUnits="userSpaceOnUse"><path d={`M${CW} 0H0V${CH}`} className="osd-grid" /></pattern>
                </defs>
                <rect width="100%" height="100%" fill="url(#osd-cells)" />
                {isAnalog ? <line x1={0} x2={grid.cols * CW} y1={NTSC_ROWS * CH} y2={NTSC_ROWS * CH} className="osd-ntsc" /> : null}
                {placed.map((item) => (
                  <g
                    key={item.id}
                    tabIndex={0}
                    role="button"
                    aria-label={`${item.id} ${item.x}, ${item.y}`}
                    className={`osd-el${item.id === chosen ? " sel" : ""}${overlap.has(item.id) || outside.has(item.id) ? " bad" : ""}${item.known ? "" : " raw"}`}
                    onPointerDown={(ev) => grab(ev, item.id)}
                    onPointerMove={drag}
                    onPointerUp={() => { hold.current = null; }}
                    onPointerCancel={() => { hold.current = null; }}
                    onFocus={() => setPicked(item.id)}
                    onKeyDown={(ev) => key(ev, item.id)}
                  >
                    <title>{item.id}</title>
                    <rect x={item.box.x * CW} y={item.box.y * CH} width={item.box.w * CW} height={item.box.h * CH} />
                    {item.cells.map((cell, i) => cell.ch === " " ? null : (
                      <text key={i} x={(cell.x + 0.5) * CW} y={(cell.y + 0.76) * CH}>{cell.ch}</text>
                    ))}
                  </g>
                ))}
              </svg>
              <div className="osd-under">
                {chosen ? (
                  <div className="osd-pick">
                    <b>{chosen}</b>
                    {(["X", "Y"] as const).map((axis) => (
                      <label key={axis}>
                        {axis}
                        <input
                          type="number"
                          min={0}
                          max={(axis === "X" ? grid.cols : grid.rows) - 1}
                          disabled={busy}
                          value={axis === "X" ? at(chosen).x : at(chosen).y}
                          onChange={(e) => {
                            const v = Number(e.target.value);
                            if (e.target.value !== "" && Number.isFinite(v)) move(chosen, axis === "X" ? v : at(chosen).x, axis === "Y" ? v : at(chosen).y);
                          }}
                        />
                      </label>
                    ))}
                    {!on(chosen) && drawn(chosen) ? <button type="button" className="frs-btn quiet" disabled={busy} onClick={() => toggle(chosen, true)}>{t("Show it")}</button> : null}
                    <span className="osd-dim">{about(chosen)}{drawn(chosen) ? "" : ` ${t("This OSD type does not draw it.")}`}</span>
                  </div>
                ) : <span className="osd-dim">{t("Drag an element, or select it and use the arrow keys.")}</span>}
                {outside.size ? <div className="frs-note warn">{t("Outside the screen: {list}", { list: [...outside].join(", ") })}</div> : null}
                {overlap.size ? <div className="frs-note warn">{t("On top of each other: {list}", { list: [...overlap].join(", ") })}</div> : null}
                <span className="osd-dim">
                  {t("Example values in the app's own characters. The goggles or the monitor show the real font.")}
                  {isAnalog ? ` ${t("Below the dashed line an NTSC camera shows nothing.")}` : ""}
                </span>
                {draft.value("OSD_SW_METHOD") === 1 ? (
                  <div className="osd-pwm">
                    <NumField draft={draft} name={`OSD${screen}_CHAN_MIN`} label="Shown from" unit="µs" />
                    <NumField draft={draft} name={`OSD${screen}_CHAN_MAX`} label="Shown to" unit="µs" />
                  </div>
                ) : null}
              </div>
            </div>
          </div>
        ) : sample.ok ? (
          <div className="osd-off">
            <b>{live === 0 ? t("Screen {n} is off", { n: screen }) : t("The elements of screen {n} have not arrived", { n: screen })}</b>
            <span>{t("ArduPilot lists a screen's elements only while the screen is on.")}</span>
            <button type="button" className="frs-btn primary" disabled={!canWrite} onClick={() => void turnOn()}>
              {busy ? t("Writing…") : live === 0 ? t("Turn on and read the elements") : t("Read the elements")}
            </button>
            {armed ? <span className="osd-dim">{t("Disarm to write.")}</span> : asked ? <span className="osd-dim">{t("Reading the parameters from the board…")}</span> : null}
          </div>
        ) : null}

        {review && count ? (
          <div className="osd-review">
            <b>{t("These values will be written to the board")}</b>
            <ul>
              {draft.changes.map(([name, value]) => <li key={name}><span>{name}</span><span>{`${pnum(params, name) ?? "—"} → ${value}`}</span></li>)}
            </ul>
          </div>
        ) : null}
        {note ? <div className={`frs-note ${note.tone}`} role="status">{note.text}</div> : null}
        {leaving && count ? (
          <div className="frs-foot osd-foot">
            <span>{t("The changes are not on the board yet.")}</span>
            <div className="frs-foot-actions">
              <button type="button" className="frs-btn text" onClick={() => setLeaving(false)}>{t("Keep editing")}</button>
              <button type="button" className="frs-btn warn-solid" onClick={leave}>{t("Close without writing")}</button>
            </div>
          </div>
        ) : (
          <div className="frs-foot osd-foot">
            <span className="osd-dim">{armed ? t("Disarm to write.") : ""}</span>
            <div className="frs-foot-actions">
              {count ? (
                <>
                  <span className="frs-changes">{count === 1 ? t("1 change") : t("{n} changes", { n: count })}</span>
                  <button type="button" className="frs-btn text" disabled={busy} onClick={() => { draft.discard(); setReview(false); setNote(null); }}>{t("Discard")}</button>
                </>
              ) : null}
              <button type="button" className="frs-btn primary" disabled={!canWrite || !count} onClick={() => (review ? void write() : setReview(true))}>
                {busy ? t("Writing {done} of {n}…", { done: progress ?? 0, n: Math.max(1, count) }) : !count ? t("Saved") : review ? t("Write to the board") : t("Review and write")}
              </button>
            </div>
          </div>
        )}
      </div>
    </FloatWindow>
  );
}
