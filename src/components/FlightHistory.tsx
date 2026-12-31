import "./FlightHistory.css";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import { useT } from "../i18n/i18n";
import { changeGroups, changeText, hasChange, partLabel, partLimit, partValue, paramText, PARTS, responseText, responseZone, scoreWord, tuneOf, tuneText, verdict, zoneOf, zoneWord, type AxisTune, type Change, type FlightScore, type PartId, type Zone } from "../lib/flightScore";
import { argsText, findingText, FLAG_LABEL, spanText, toolLabel, type Findings, type Flag, type FlagKind } from "./LogFindings";

/**
 * Controller → Logs → Flights: the flights of one board as a score graph with zones, and under it a feed
 * "flight, edits, flight". A flight and the edits before it are one line each; the measurements open on a click.
 */

export type Flight = {
  key: string;
  num: number | null;
  at: Date | null;
  /** Seconds in the air, or null when the log does not say. */
  airS: number | null;
  autotune: boolean;
  /** The vehicle has a score at all: a copter or a plane. */
  scorable: boolean;
  /** Of a rover or a boat: it has drives and no score. `drivenS`: how long it was armed. */
  drive: boolean;
  drivenS: number | null;
  score: FlightScore | null;
  /** Against the flight before. */
  change?: Change;
  flags: Flag[];
  findings: Findings | null;
  pending: boolean;
  star: boolean;
  note: string;
  /** Size, frame, firmware. */
  about: string;
};

type Series = "all" | PartId;
const SERIES: Series[] = ["all", ...PARTS];
const DAY_FORMAT = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short" });
const YEAR_FORMAT = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
/** The year only when it is not this one. */
const DAY = { format: (date: Date) => (date.getFullYear() === new Date().getFullYear() ? DAY_FORMAT : YEAR_FORMAT).format(date) };
const TIME = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });
/** What happened in the air. Errors and clipping are in the details: most logs have some. */
const EVENTS: FlagKind[] = ["crash", "fs", "batt"];
const WEIGHT = { critical: 0, warning: 1, info: 2 };
const HEIGHT = 168;
const TOP = 12;
const BOTTOM = 26;
const FEW = 5;
const MANY = 10;

const valueOf = (flight: Flight | undefined, series: Series): number | null =>
  !flight?.score ? null : series === "all" ? flight.score.score : flight.score.parts.find((p) => p.id === series)?.score ?? null;

/** The best flight of the board: the latest one with the top score, among those with as many parts as its logs give. */
function bestOf(flights: Flight[]): Flight | undefined {
  const most = Math.max(0, ...flights.map((f) => f.score?.parts.length ?? 0));
  const whole = flights.filter((f) => f.score && f.score.parts.length === most);
  if (whole.length < 3) return undefined;
  const best = whole.reduce((top, f) => (f.score!.score > top.score!.score ? f : top));
  return zoneOf(best.score!.score, best.score!) === "bad" ? undefined : best;
}

function useWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => setWidth(Math.round(el.clientWidth));
    read();
    const watch = new ResizeObserver(read);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);
  return [ref, width];
}

/** The date once per day, and the time. */
function whenText(flight: Flight, t: (key: string, vars?: Record<string, string | number>) => string): string {
  return flight.at ? `${DAY.format(flight.at)}, ${TIME.format(flight.at)}` : t("Log {id}", { id: flight.num ?? "—" });
}

function Graph({ flights, mixed, series, focus, best, limits, rough, onFocus, onPick }: {
  /** Oldest first. */
  flights: Flight[];
  /** Of different boards: points with no line and no edits between them. */
  mixed: boolean;
  series: Series;
  focus: string;
  /** The best flight of the board. It can be older than the flights of the graph. */
  best: Flight | undefined;
  limits: { good: number; bad: number };
  rough: Set<string>;
  onFocus: (key: string) => void;
  onPick: (key: string) => void;
}) {
  const t = useT();
  const [ref, width] = useWidth();
  const left = width < 520 ? 14 : 58;
  const plot = Math.max(0, width - left - 10);
  const step = plot / Math.max(1, flights.length);
  const x = (i: number) => left + (i + 0.5) * step;
  const y = (score: number) => TOP + (1 - score / 100) * (HEIGHT - TOP - BOTTOM);
  const points = flights.map((flight, i) => ({ flight, i, value: valueOf(flight, series) }));
  const line = points.filter((p) => p.value != null).map((p, n) => `${n ? "L" : "M"}${x(p.i).toFixed(1)} ${y(p.value!).toFixed(1)}`).join(" ");
  const bands: { zone: Zone; from: number; to: number; label: string }[] = [
    { zone: "good", from: limits.good, to: 100, label: t("good") },
    { zone: "fair", from: limits.bad, to: limits.good, label: t("fair") },
    { zone: "bad", from: 0, to: limits.bad, label: t("poor") },
  ];
  const shown = points.find((p) => p.flight.key === focus);
  const level = series === "all" && best && !flights.some((f) => f.key === best.key) ? best.score!.score : null;
  return (
    <div className="fh-graph" ref={ref} onMouseLeave={() => onFocus("")}>
      {width ? (
        <svg width={width} height={HEIGHT} aria-hidden="true">
          {bands.map((band) => (
            <g key={band.zone}>
              <rect className={`fh-band ${band.zone}`} x={left} y={y(band.to)} width={plot} height={y(band.from) - y(band.to)} />
              {left > 20 ? <text className="fh-axis" x={left - 10} y={(y(band.from) + y(band.to)) / 2 + 4} textAnchor="end">{band.label}</text> : null}
            </g>
          ))}
          {points.map(({ flight, i }) => (i && !mixed && hasChange(flight.change) ? (
            <g key={flight.key} className={`fh-edit${flight.key === focus ? " on" : ""}`}>
              <line x1={left + i * step} x2={left + i * step} y1={TOP} y2={HEIGHT - BOTTOM} />
              <text x={left + i * step} y={HEIGHT - BOTTOM - 5} textAnchor="middle">✎{flight.change.count || ""}</text>
            </g>
          ) : null))}
          {level != null ? (
            <g className="fh-level">
              <line x1={left} x2={left + plot} y1={y(level)} y2={y(level)} />
              <text x={left + 8} y={y(level) + (level > 88 ? 13 : -5)}>{t("best, {date}", { date: best!.at ? DAY.format(best!.at) : `№${best!.num ?? "—"}` })}</text>
            </g>
          ) : null}
          {mixed ? null : <path className="fh-line" d={line} />}
          {points.map(({ flight, i, value }) => {
            const on = flight.key === focus;
            if (value == null) return <circle key={flight.key} className="fh-none" cx={x(i)} cy={HEIGHT - BOTTOM} r={3} />;
            const whole = series !== "all" || flight.score!.parts.length === PARTS.length;
            const top = series === "all" && flight.key === best?.key;
            return (
              <g key={flight.key} className={`fh-point ${zoneOf(value, limits)}${whole ? "" : " part"}`}>
                <circle cx={x(i)} cy={y(value)} r={on ? 7 : 5} />
                {top ? <text x={x(i)} y={y(value) + 19} textAnchor="middle">{t("best")}</text> : null}
              </g>
            );
          })}
          {points.map(({ flight, i }) => {
            const day = flight.at ? DAY.format(flight.at) : "";
            const first = !i || !flights[i - 1].at || DAY.format(flights[i - 1].at!) !== day;
            return <text key={flight.key} className={`fh-axis${first ? " day" : ""}`} x={x(i)} y={HEIGHT - 9} textAnchor="middle">{!flight.at ? `№${flight.num ?? "—"}` : first ? day : TIME.format(flight.at)}</text>;
          })}
        </svg>
      ) : null}
      {width ? points.map(({ flight, i, value }) => (
        <button
          key={flight.key}
          type="button"
          className={`fh-hit${flight.key === focus ? " on" : ""}`}
          style={{ left: left + i * step, width: step }}
          aria-label={`${whenText(flight, t)}: ${value == null ? t("no score") : t(scoreWord(value, limits))}`}
          onMouseEnter={() => onFocus(flight.key)}
          onFocus={() => onFocus(flight.key)}
          onBlur={() => onFocus("")}
          onClick={() => onPick(flight.key)}
        />
      )) : null}
      {shown ? <Tip flight={shown.flight} before={mixed ? undefined : flights[shown.i - 1]} rough={rough.has(shown.flight.key)} style={{ left: Math.max(0, Math.min(x(shown.i) - 130, width - 260)) }} /> : null}
    </div>
  );
}

/** Under the graph, over the feed: what the point in focus is. */
function Tip({ flight, before, rough, style }: { flight: Flight; before?: Flight; rough: boolean; style: React.CSSProperties }) {
  const t = useT();
  return (
    <div className="fh-tip" style={style}>
      <b>{whenText(flight, t)}{flight.score ? <> · <Mark score={flight.score} /></> : null}</b>
      <span>{storyOf(flight, before, rough, t)}</span>
      {before && hasChange(flight.change) ? <span className="fh-edits"><b>✎</b> <em>{changeText(flight.change, t)}</em></span> : null}
    </div>
  );
}

/** `rough`: the last measured response of the tune it flew with was poor. */
function storyOf(flight: Flight, before: Flight | undefined, rough: boolean, t: (key: string, vars?: Record<string, string | number>) => string): string {
  if (flight.score) {
    const clean = !rough && !!flight.findings && flight.findings.findings.every((f) => f.severity === "info");
    return verdict(flight.score, before?.score ?? null, clean, t);
  }
  if (!flight.scorable) {
    // With no score the line tells what the PID review measured of the loops.
    const measured = flight.findings?.response.filter((r) => r.pace) ?? [];
    return measured.length ? responseText(measured, t) : t("The score is for copters and planes.");
  }
  if (flight.airS != null && flight.airS < 12) return t("Too short to score.");
  return t("The log has too little data for a score.");
}

/** How the flight was, in a word. */
function Mark({ score }: { score: FlightScore }) {
  const t = useT();
  return <span className="fh-mark">{t(scoreWord(score.score, score))}</span>;
}

const MOUTH = { good: "M12.5 23.5 Q20 31 27.5 23.5", fair: "M13.5 26 H26.5", bad: "M12.5 28.5 Q20 21 27.5 28.5" };

/** The zone as a face. The word stands beside it. */
function Face({ score }: { score: FlightScore | null }) {
  const zone = score ? zoneOf(score.score, score) : null;
  return (
    <svg className={`fh-face ${zone ?? "none"}`} width="40" height="40" viewBox="0 0 40 40" aria-hidden="true">
      <circle className="head" cx="20" cy="20" r="17" />
      {zone ? (
        <>
          <circle className="eye" cx="14.2" cy="16.5" r="2.1" />
          <circle className="eye" cx="25.8" cy="16.5" r="2.1" />
          <path className="mouth" d={MOUTH[zone]} />
        </>
      ) : null}
    </svg>
  );
}

function Details({ flight, onAsk, onCompare, onFindings, comparable }: { flight: Flight; onAsk: () => void; onCompare: () => void; onFindings: () => void; comparable: boolean }) {
  const t = useT();
  const response = flight.findings?.response ?? [];
  const zone = responseZone(response);
  const found = [...(flight.findings?.findings ?? [])].sort((a, b) => WEIGHT[a.severity] - WEIGHT[b.severity]);
  const loops = response.length ? (
    <div className="fh-response">
      <span>{t("Loop response")}</span>
      <b><i className={zone ?? "none"} />{zone ? t(zoneWord(zone)) : "–"}</b>
      <small>{responseText(response, t)}</small>
    </div>
  ) : null;
  return (
    <div className="fh-details">
      {flight.score ? (
        <div className="fh-parts">
          {PARTS.map((id) => {
            const part = flight.score!.parts.find((p) => p.id === id);
            return (
              <div key={id} className={part ? "" : "none"}>
                <span>{t(partLabel(id, flight.score))}</span>
                <b><i className={part ? zoneOf(part.score, flight.score!) : "none"} />{part ? t(scoreWord(part.score, flight.score!)) : "–"}</b>
                <small>{part ? `${partValue(part, t)}, ${partLimit(part, t)}` : t("not in this log")}</small>
              </div>
            );
          })}
          {loops}
        </div>
      ) : flight.drive && loops ? <div className="fh-parts">{loops}</div> : null}
      {found.length ? (
        <ul className="fh-found">
          {found.slice(0, 3).map((f, i) => <li key={i} className={f.severity}><span>{toolLabel(f.tool, t)}{argsText(f.args, t) ? ` · ${argsText(f.args, t)}` : ""}</span> {findingText(f, t)}</li>)}
        </ul>
      ) : flight.pending ? <p className="fh-dim">{t("The log tools are running…")}</p> : null}
      <div className="fh-acts">
        <button type="button" className="log-act ai" onClick={onAsk}>✦ {t(flight.drive ? "Ask about this drive" : "Ask about this flight")}</button>
        {comparable ? <button type="button" className="log-act ghost" onClick={onCompare}>{t(flight.drive ? "Compare with the previous drive" : "Compare with the previous flight")}</button> : null}
        {found.length ? <button type="button" className="log-act ghost" onClick={onFindings}>{t("All findings · {n}", { n: found.length })}</button> : null}
        <span className="fh-dim">{flight.about}</span>
      </div>
    </div>
  );
}

const isRough = (tune: AxisTune): boolean => tune.response.zone === "bad";

/** A loop whose last measured response was poor. The other axes are only in the flight that measured them. */
function RoughLoop({ tune, flight, onPick }: { tune: AxisTune; flight: Flight; onPick: (key: string) => void }) {
  const t = useT();
  return (
    <button type="button" className="fh-rough" title={tune.changed.map((p) => `${p.name} ${paramText(p.from)} → ${paramText(p.to)}`).join("\n") || undefined} onClick={() => onPick(flight.key)}>
      <i className={`bad${tune.stale ? " old" : ""}`} />
      <span>{tuneText(tune, t)}</span>
      <small>{t("measured {date}", { date: flight.at ? DAY.format(flight.at) : `№${flight.num ?? "—"}` })}{tune.stale ? `, ${t("not checked since the changes")}` : ""}</small>
    </button>
  );
}

function Edits({ change }: { change: Change }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  // One or two parameters are already in the line.
  const more = change.count > 2;
  return (
    <div className="fh-edit-node">
      <button type="button" disabled={!more} aria-expanded={more ? open : undefined} onClick={() => setOpen((v) => !v)}>
        <span className="fh-edits"><b>✎</b> {t("Changed:")} <em>{changeText(change, t)}</em></span>{more ? <i aria-hidden="true">{open ? "▴" : "▾"}</i> : null}
      </button>
      {open ? (
        <div className="fh-params">
          {changeGroups(change.params).map((group) => (
            <div key={group.label}>
              <b>{t(group.label)}</b>
              {group.params.map((p) => <div key={p.name}><span>{p.name}</span><span>{paramText(p.from)} → {paramText(p.to)}</span></div>)}
            </div>
          ))}
          {change.count > change.params.length ? <span className="fh-dim">{t("+ {n} more", { n: change.count - change.params.length })}</span> : null}
        </div>
      ) : null}
    </div>
  );
}

export function FlightHistory({ flights, mixed, foot, editor, onAsk, onCompare, onFindings, onMenu }: {
  /** Newest first. */
  flights: Flight[];
  /** Logs from files: they can be of different boards, so nothing compares them. */
  mixed: boolean;
  /** Under the feed: what is not in it. */
  foot: ReactNode;
  /** The note field of a flight while its note is edited. */
  editor: (key: string) => ReactNode;
  onAsk: (key: string) => void;
  onCompare: (key: string) => void;
  onFindings: (key: string) => void;
  onMenu: (ev: ReactMouseEvent, key: string) => void;
}) {
  const t = useT();
  const [series, setSeries] = useState<Series>("all");
  const [focus, setFocus] = useState("");
  const [open, setOpen] = useState("");
  const [help, setHelp] = useState(false);
  const [extra, setExtra] = useState(0);
  const [ref, width] = useWidth();
  const many = Math.max(FEW, Math.min(MANY, Math.floor(width / 72)));
  const graph = flights.slice(0, many).reverse();
  const feed = flights.slice(0, many + extra);
  const limits = flights.find((f) => f.score)?.score ?? { good: 70, bad: 40 };
  const latest = flights.find((f) => f.score);
  const best = mixed ? undefined : bestOf(flights);
  // The tiles read the flight in focus, else the latest scored one.
  const told = graph.find((f) => f.key === focus) ?? latest;
  const items = useRef(new Map<string, HTMLDivElement>());
  // The tune as it was at each flight, the newest first. Logs from files have no order to follow it by.
  const tunes = useMemo(() => {
    const steps = flights.map((f) => ({ change: f.change, response: f.findings?.response ?? [] }));
    return mixed ? [] : steps.map((_, i) => tuneOf(steps.slice(i)));
  }, [flights, mixed]);
  const rough = useMemo(() => new Set(flights.filter((_, i) => tunes[i]?.some(isRough)).map((f) => f.key)), [flights, tunes]);

  // The board changed: nothing of the old one stays open.
  const board = flights[flights.length - 1]?.key;
  useEffect(() => {
    setOpen("");
    setFocus("");
    setExtra(0);
  }, [board]);

  // A point opens its flight in the feed, and the feed goes there once the flight has its full height.
  const [sought, setSought] = useState({ key: "" });
  useEffect(() => {
    if (sought.key) items.current.get(sought.key)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [sought]);
  function pick(key: string) {
    // The flight that measured the tune can be older than the feed shows.
    setExtra((n) => Math.max(n, flights.findIndex((f) => f.key === key) + 1 - many));
    setOpen(key);
    setSought({ key });
  }

  return (
    <div className="fh" ref={ref}>
      {latest ? (
        <div className="fh-top">
          <div className="fh-tiles" role="tablist" aria-label={t("What the graph shows")}>
            {SERIES.map((id) => {
              const value = valueOf(told, id);
              return (
                <button key={id} type="button" role="tab" aria-selected={series === id} className={series === id ? "on" : ""} onClick={() => setSeries(id)}>
                  <span>{id === "all" ? t("Overall") : t(partLabel(id, told?.score))}</span>
                  <b><i className={value == null ? "none" : zoneOf(value, limits)} /><span>{value == null ? "–" : t(scoreWord(value, limits))}</span></b>
                </button>
              );
            })}
            <span className="fh-when">{told ? whenText(told, t) : ""}{told === latest ? <small>{t("the latest flight")}</small> : null}</span>
            <button type="button" className="fh-help" aria-expanded={help} aria-label={t("How the score is made")} title={t("How the score is made")} onClick={() => setHelp((v) => !v)}>?</button>
          </div>
          {help ? (
            <div className="fh-how">
              <p>{t("The word tells how the flight was: good, fair or poor. The higher a point is on the graph, the better the flight. The top edge is a flight with no disturbance at all, so no real vehicle gets there.")}</p>
              <p><b>{t("PID")}</b> {t("The angle error and the unasked turning that the controller had the time to stop and did not, against the angle limit of this vehicle. Fresh gusts and AutoTune are left out.")}</p>
              <p><b>{t("Filters")}</b> {t("How much noise is left in the motor or surface commands, against the room they have.")}</p>
              <p><b>{t("Vibration")}</b> {t("The accelerometer's vibration and clipping, by ArduPilot's own limits.")}</p>
              <p><b>{t("Motors")}</b> {t("How even the motors work, and how often one is at its limit. On a plane: how far the control surfaces fly off centre.")}</p>
              <p><b>{t("Loop response")}</b> {t("How fast each axis follows its command, and whether it overshoots. It is in the details of a flight that measured it: that takes sharp, held stick moves or System ID, and a fast log. A poor one stays above the graph until a new measurement.")}</p>
              <p>{t("Each part is the share of this vehicle's own reserve that a disturbance takes. A control loop that overshoots by that share has a known damping, and the score is that damping: from 0.7 it is good, the textbook range, and below 0.4 it is poor, the loop swings. Overall counts all the shares, and the largest weighs the most.")}</p>
              <p>{t("A hollow point: the log lacks some of the parts. Strong wind still lowers the score, so compare similar flights.")}</p>
            </div>
          ) : null}
          {tunes[0]?.filter(isRough).map((tune) => <RoughLoop key={tune.axis} tune={tune} flight={flights[tune.from]} onPick={pick} />)}
          <Graph flights={graph} mixed={mixed} series={series} focus={focus} best={best} limits={limits} rough={rough} onFocus={setFocus} onPick={pick} />
        </div>
      ) : null}
      {mixed ? <p className="fh-mixed">{t("These logs were loaded from files and can be of different boards, so they are not compared with each other.")}</p> : null}
      <div className="fh-feed">
        {feed.map((flight, i) => {
          const before = mixed ? undefined : flights[i + 1];
          const events = EVENTS.flatMap((kind) => flight.flags.filter((f) => f.kind === kind));
          const field = editor(flight.key);
          return (
            <div key={flight.key} ref={(el) => { if (el) items.current.set(flight.key, el); else items.current.delete(flight.key); }}>
              <div className={`fh-item${focus === flight.key ? " on" : ""}${open === flight.key ? " open" : ""}`} onMouseEnter={() => setFocus(flight.key)} onMouseLeave={() => setFocus("")}>
                <button type="button" className="fh-row" aria-expanded={open === flight.key} onClick={() => setOpen((v) => (v === flight.key ? "" : flight.key))}>
                  <Face score={flight.score} />
                  <span className="fh-text">
                    <span className="fh-title">
                      <b>{whenText(flight, t)}</b>
                      {flight.score ? <Mark score={flight.score} /> : null}
                      {flight.key === best?.key ? <span className="log-flag fh-best">{t("Best flight")}</span> : null}
                      {flight.airS ? <span>{t("{time} in the air", { time: spanText(flight.airS, t) })}</span> : null}
                      {flight.drive && flight.drivenS ? <span>{t("armed for {time}", { time: spanText(flight.drivenS, t) })}</span> : null}
                      {flight.star ? <span className="fh-star">★</span> : null}
                      {events.map((f) => <span key={f.kind} className={`log-flag ${f.kind === "crash" ? "hot" : "amber"}`}>{t(FLAG_LABEL[f.kind])}</span>)}
                      {flight.autotune ? <span className="log-flag fh-tag">AutoTune</span> : null}
                    </span>
                    <span className="fh-story">{storyOf(flight, before, rough.has(flight.key), t)}</span>
                    {flight.note && !field ? <span className="fh-note">{flight.note}</span> : null}
                  </span>
                </button>
                <button type="button" className="log-kebab" aria-label={t("More actions")} onPointerDown={(ev) => ev.stopPropagation()} onClick={(ev) => onMenu(ev, flight.key)}>⋯</button>
                {field ? <div className="fh-editor">{field}</div> : null}
                {open === flight.key ? <Details flight={flight} comparable={!!before} onAsk={() => onAsk(flight.key)} onCompare={() => onCompare(flight.key)} onFindings={() => onFindings(flight.key)} /> : null}
              </div>
              {before && hasChange(flight.change) ? <Edits change={flight.change} /> : null}
            </div>
          );
        })}
      </div>
      <div className="fh-foot">
        {flights.length > feed.length ? <button type="button" className="log-act ghost" onClick={() => setExtra((n) => n + MANY)}>{t(flights[0].drive ? "Earlier drives · {n}" : "Earlier flights · {n}", { n: flights.length - feed.length })}</button> : null}
        {foot}
      </div>
    </div>
  );
}
