import "./VehicleLogs.css";
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import { useT } from "../i18n/i18n";
import { argsText, askAboutLog, askToCompare, findingText, FINDING_COLOR, FindingsWindow, FLAG_LABEL, HOT, spanText, toolLabel, type Finding, type Findings, type Flag } from "./LogFindings";
import { FlightHistory, type Flight } from "./FlightHistory";
import type { Change, FlightScore } from "../lib/flightScore";
import { pokeCloud, resumeUploads, uploadLog, useCloudSync, useCloudUploads } from "../lib/cloudSync";
import { boardTitle, boardsChanged, onBoardsChanged, fetchBoards, fetchBoardSync, setBoardSync, type BoardSync } from "../lib/boards";
import { joinNote, splitNote } from "../lib/vehicleHeader";
import { ProfileForm, profileStart } from "./ProfileForm";
import { readProfile, type VehicleProfile } from "../lib/vehicleProfile";
import { navigate } from "../lib/nav";
import { addLog } from "../log";
import { BoardSyncSection } from "./BoardCloud";
import { AUTO_STARTED, autoDownloadOn, cancelDownload, enqueueDownloads, setAutoDownload, useAutoDownload, useLogQueue } from "../lib/logQueue";
import { APP_HTTP } from "../mav/link";
import { noteUi, writeParam } from "../mav/cmd";
import { getLatest } from "../mav/store";
import { useStorePicked, useVehicle } from "../mav/view";
import { asVehicle } from "../lib/vehicle";

type Tr = (key: string, vars?: Record<string, string | number>) => string;

type OnboardLog = { id: number; size: number; time_utc: number; num_logs?: number; last_log_num?: number };
type LogBrief = { id: number; size: number; firmware: string; frame: string; start_utc: string; duration_us: number; error: string; head_hash?: string };
type Scan = { firmware: string; frame: string; start_utc: string; duration_us: number; armed_s: number | null; flights: number | null; flags: Flag[]; measures?: { air_s: number; autotune?: boolean } | null };
type LocalLog = {
  id: string;
  bytes: number;
  hash: string | null;
  vehicle: string;
  onboard_id?: number | null;
  /** SHA-256 of the file's first 64 KiB, as the board's brief has it for its logs. */
  head_hash?: string | null;
  saved_at?: string | null;
  flight_utc?: string | null;
  flight_stamp?: string;
  original_name?: string;
  scan: Scan | null;
  star: boolean;
  note: string;
  changes?: Change;
  /** This log stands for one flight of its board, the nth: a log with no flight, or a shorter copy, has none. */
  flight?: { n: number; stamp?: string; saved_at?: string | null };
  /** `changes`, but against the flight before. */
  flight_changes?: Change;
  score?: FlightScore | null;
  /** The local log tools' findings, null until they ran; `findings_pending` while they run. */
  findings?: Findings | null;
  findings_pending?: boolean;
};
type CloudLog = { hash: string; name: string; board: string; onboard_id: number | null; bytes: number; stored_bytes: number; stored: boolean; uploaded_at: string | null; meta: { star: boolean; note: string; updated_at: number } };
type CloudState = { signed_in: boolean; mode: "off" | "starred" | "all"; used?: number; limit?: number; plan?: string; logs: CloudLog[]; error?: string };
type Row = {
  key: string;
  log?: OnboardLog;
  file?: LocalLog;
  cloud?: CloudLog;
  num: number | null;
  hash: string | null;
  at: Date | null;
  star: boolean;
  note: string;
  scan: Scan | null;
  brief?: LogBrief;
  changes?: Change;
  size: number;
  board: string;
  name: string;
};
type Filter = "all" | "star" | "board" | "pc" | "cloud" | "missing";
type SortKey = "log" | "date" | "armed" | "size";
type Status = { tone: "" | "ok" | "bad" | "amber"; text: string; action?: { label: string; run: () => void }; ask?: { label: string; run: () => void }; sticky?: boolean } | null;
type Dialog =
  | null
  | { kind: "erase" }
  | { kind: "share"; rows: Row[] }
  | { kind: "clean" }
  | { kind: "cloud" }
  | { kind: "delete"; rows: Row[] }
  | { kind: "uncloud"; row: Row }
  | { kind: "board"; id: string };
type Menu = null | { kind: "row"; key: string; x: number; y: number } | { kind: "bar"; x: number; y: number };
type Pop = null | { kind: "flags" | "changes"; key: string; x: number; y: number };

const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "star", label: "★ Favorites" },
  { id: "board", label: "On board" },
  { id: "pc", label: "Saved" },
  { id: "cloud", label: "Cloud" },
  { id: "missing", label: "Not saved" },
];
/** The flags of the scan and the findings of the log tools, as one mark: labels when wide, one count when narrow. */
function Marks({ flags, findings, compact }: { flags: Flag[]; findings: Finding[]; compact: boolean }) {
  const t = useT();
  if (!flags.length && !findings.length) return <i className="log-nil">—</i>;
  const worst = FINDING_COLOR[(["critical", "warning"] as const).find((severity) => findings.some((f) => f.severity === severity)) ?? "info"];
  if (compact) return <span className={`log-flag ${flags.some((f) => HOT.has(f.kind)) ? "hot" : flags.length && worst === "plain" ? "amber" : worst}`}>{flags.length + findings.length}</span>;
  return (
    <>
      {flags.map((f) => <span key={f.kind} className={`log-flag ${HOT.has(f.kind) ? "hot" : "amber"}`}>{t(FLAG_LABEL[f.kind])}{f.count > 1 ? ` ${f.count}` : ""}</span>)}
      {findings.length ? <span className={`log-flag ${worst}`}>✦ {findings.length}</span> : null}
    </>
  );
}

const LAST_BOARD = "arduloops.logs.lastBoard";
const VIEW = "arduloops.logs.view";
type View = "flights" | "table";
const STATUS_MS = 6000;
/** A hop shorter than this has no stretch to compare. */
const FLOWN_S = 10;

function sizeLabel(bytes: number): string {
  if (bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${Math.max(1, Math.ceil(bytes / 1024))} KB`;
}

function mbLabel(bytes: number): string {
  return bytes >= 1_000_000_000 ? `${(bytes / 1_000_000_000).toFixed(1)} GB` : `${Math.round(bytes / 1_000_000)} MB`;
}

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

/** Before this the clock was not set: ArduPilot without GPS time counts from 1994. */
const CLOCK_SET_FROM = Date.UTC(2015, 0, 1);

function dateOf(value: string | number | null | undefined): Date | null {
  if (!value) return null;
  const date = typeof value === "number" ? new Date(value * 1000) : new Date(value);
  return Number.isNaN(date.getTime()) || date.getTime() < CLOCK_SET_FROM ? null : date;
}

/** SITL logs are kept apart from real boards, in `sitl-copter`, `sitl-plane` (logs.rs). */
function sitlDir(dir: string | null | undefined): boolean {
  return !!dir && (dir === "sitl" || dir.startsWith("sitl-"));
}

/** The board's answer for a log it lists but cannot read (see `NO_LOG_DATA` in logs.rs). */
const NO_LOG_DATA = "The board has no data in this log";

function stampDate(stamp: string | undefined): Date | null {
  const m = /^(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})(\d{2})$/.exec(stamp ?? "");
  return m ? dateOf(`${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}Z`) : null;
}

/** The log is of a rover or a boat: it has drives where an aircraft has flights. */
const ofRover = (scan: Scan | null | undefined): boolean => !!scan && /ArduRover/.test(scan.firmware);

/** Armed time and flights, "no takeoff" for motors run on the ground, or never armed. Short: the time only. */
function armedText(row: Row, t: Tr, short: boolean): string {
  const scan = row.scan;
  if (!scan || scan.armed_s == null) return "";
  if (!scan.armed_s && !scan.flights) return t("never armed");
  const time = spanText(scan.armed_s, t);
  if (!scan.flights) return short ? time : `${time} · ${t("no takeoff")}`;
  if (short) return time;
  const count = ofRover(scan) ? (scan.flights === 1 ? "{n} drive" : "{n} drives") : scan.flights === 1 ? "{n} flight" : "{n} flights";
  return `${time} · ${t(count, { n: scan.flights })}`;
}

function bootKey(uid: string): string {
  return uid.replace(/[^0-9A-Za-z]/g, "");
}

function shortUid(folder: string): string {
  return folder.length <= 10 ? folder : `${folder.slice(0, 4)}…${folder.slice(-4)}`;
}

function fileName(id: string): string {
  return id.split(/[/\\]/).pop() || id;
}

/** A file on this computer is this board log when the board, the log number and the size agree, or
 * when its first bytes match the board's: ArduPilot's block logger can list another size for a log
 * than the file it gives (the end of the last log moves), and log numbers start again after an erase. */
function sameLog(file: LocalLog, board: string, log: { id: number; size: number }, brief?: LogBrief): boolean {
  if (file.vehicle !== board || file.onboard_id !== log.id) return false;
  return file.bytes === log.size || (!!brief?.head_hash && file.head_hash === brief.head_hash);
}

function newerTexts(curr: string[], prev: string[]): string[] {
  if (!curr.length) return [];
  for (let i = 0; i <= curr.length; i++) {
    const rest = curr.slice(i);
    if (rest.length <= prev.length && rest.every((value, index) => value === prev[index])) return curr.slice(0, i);
  }
  return curr;
}

function readLastBoard(): string {
  try {
    return localStorage.getItem(LAST_BOARD) || "";
  } catch {
    return "";
  }
}

function readView(): View | null {
  try {
    const raw = localStorage.getItem(VIEW);
    return raw === "flights" || raw === "table" ? raw : null;
  } catch {
    return null;
  }
}

async function getJson<R>(path: string, init?: RequestInit): Promise<R> {
  const response = await fetch(`${APP_HTTP}${path}`, init);
  const body = await response.json().catch(() => ({})) as R & { error?: string };
  if (!response.ok) throw new Error(body.error || `HTTP ${response.status}`);
  return body;
}

function postJson<R>(path: string, body: unknown): Promise<R> {
  return getJson<R>(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
}

const ICON = {
  board: <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round"><rect x="4" y="4" width="8" height="8" rx="1.2" /><path d="M6 2v2M10 2v2M6 12v2M10 12v2M2 6h2M2 10h2M12 6h2M12 10h2" /></svg>,
  pc: <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round"><rect x="2.5" y="3" width="11" height="7.5" rx="1" /><path d="M1.5 13h13" /></svg>,
  cloud: <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round"><path d="M4.6 12.5h6.9a2.9 2.9 0 0 0 .3-5.8A4 4 0 0 0 4.2 7.4a2.6 2.6 0 0 0 .4 5.1z" /></svg>,
};

/** Where the log is: board, this computer, cloud, each lit or dim. The cloud mark is dashed while it uploads. */
function Where({ row, up, other }: { row: Row; up: boolean; other: boolean }) {
  const t = useT();
  const places = [row.log ? t("the board") : "", row.file ? t("this computer") : "", row.cloud?.stored ? t("the cloud") : ""].filter(Boolean).join(", ");
  return (
    <span className="log-where" title={`${t("On {places}", { places })}${other ? ` · ${row.board}` : ""}`}>
      <i className={row.log ? "on board" : undefined}>{ICON.board}</i>
      <i className={row.file ? "on pc" : undefined}>{ICON.pc}</i>
      <i className={`${row.cloud?.stored ? "on cloud" : ""}${up ? " up" : ""}`}>{ICON.cloud}</i>
      {other ? <small>{shortUid(row.board)}</small> : null}
    </span>
  );
}


/** Percent of the board download in progress for this log, or -1 before the first byte. */
function useDownloadPct(id: number): number {
  return useStorePicked((s) => {
    const d = s.log_download;
    if (!d || d.id !== id || d.complete || !d.size) return -1;
    return Math.min(100, Math.round((d.received / d.size) * 100));
  });
}

/** Speed of the board download in progress, from the bytes received over the last 15 s, and the time left. */
function useDownloadRate(): { bps: number; left: number } | null {
  const key = useStorePicked((s) => {
    const d = s.log_download;
    return d && !d.complete && d.size ? `${d.id}|${d.received}|${d.size}` : "";
  });
  const samples = useRef<{ id: string; at: number; got: number }[]>([]);
  return useMemo(() => {
    if (!key) {
      samples.current = [];
      return null;
    }
    const [id, got, size] = key.split("|");
    const now = Date.now();
    const list = samples.current.filter((row) => row.id === id && now - row.at <= 15_000);
    list.push({ id, at: now, got: Number(got) });
    samples.current = list;
    const first = list[0];
    const span = (now - first.at) / 1000;
    if (span < 3) return null;
    const bps = (Number(got) - first.got) / span;
    return bps > 0 ? { bps, left: (Number(size) - Number(got)) / bps } : null;
  }, [key]);
}

function DownloadingAction({ id, onCancel }: { id: number; onCancel: () => void }) {
  const t = useT();
  const pct = useDownloadPct(id);
  return (
    <button type="button" className="log-act prog" title={t("Cancel")} onClick={onCancel}>
      {pct >= 0 ? `${pct}%` : "…"}<b aria-hidden="true">×</b>
    </button>
  );
}

function DownloadingLine({ id }: { id: number }) {
  const pct = useDownloadPct(id);
  return pct >= 0 ? <i className="log-progress" style={{ width: `${pct}%` }} /> : <i className="log-progress wait" />;
}

/** Mounted beside the Controller so new logs download on connect even with another tab open. */
export function LogAutoDownload() {
  const link = useStorePicked(
    (s) => ({ ok: s.ok, armed: !!s.armed, boot: s.log_dir || bootKey(s.boot_uid ?? "") }),
    (a, b) => a.ok === b.ok && a.armed === b.armed && a.boot === b.boot,
  );
  useAutoDownload(link.boot, link.ok, link.armed);
  useCloudSync();
  return null;
}

/** `board`: a board opened from the database, not on the link. Only its copies on this computer show. */
export function VehicleLogs({ active, board: opened }: { active: boolean; board?: string }) {
  const standsOn = useVehicle();
  const t = useT();
  const live = useStorePicked(
    (s) => ({ ok: s.ok, armed: !!s.armed, boot: s.log_dir || bootKey(s.boot_uid ?? "") }),
    (a, b) => a.ok === b.ok && a.armed === b.armed && a.boot === b.boot,
  );
  const link = opened ? { ok: false, armed: false, boot: opened } : live;
  const texts = useStorePicked(
    (s) => s.texts ?? [],
    (a, b) => a.length === b.length && a.every((line, i) => line === b[i]),
  );
  const key = link.boot;
  const [lastBoard, setLastBoard] = useState(readLastBoard);
  const board = key || lastBoard;
  const queue = useLogQueue();
  const sync = useCloudUploads();
  const uploading = sync.uploading;

  const [logs, setLogs] = useState<OnboardLog[]>([]);
  const [local, setLocal] = useState<LocalLog[]>([]);
  const [cloud, setCloud] = useState<CloudState>({ signed_in: false, mode: "off", logs: [] });
  const [loading, setLoading] = useState(false);
  const [briefs, setBriefs] = useState<Record<number, LogBrief>>({});
  const [reading, setReading] = useState(0);
  const [filter, setFilter] = useState<Filter>("all");
  // Which board's logs show: the one picked, else the board on the link (or opened from the database), else every board.
  const [pick, setPick] = useState<string | null>(null);
  const shownBoard = pick ?? (key || "all");
  const [boardNames, setBoardNames] = useState<Map<string, string>>(new Map());
  /** Saved boards by key, with where their parameters came from: "link", "log:<log id>", or "cloud" (never here). */
  const [savedBoards, setSavedBoards] = useState<Map<string, string>>(new Map());
  const [boardsSeen, setBoardsSeen] = useState(0);
  useEffect(() => onBoardsChanged(() => setBoardsSeen((n) => n + 1)), []);
  const [sort, setSort] = useState<{ key: SortKey; down: boolean }>({ key: "log", down: true });
  const [search, setSearch] = useState("");
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [pickedView, setPickedView] = useState<View | null>(readView);
  const [editing, setEditing] = useState<{ key: string; draft: string } | null>(null);
  const [status, setStatusRaw] = useState<Status>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [menu, setMenu] = useState<Menu>(null);
  const [findingsKey, setFindingsKey] = useState("");
  const [pop, setPop] = useState<Pop>(null);
  const [erasing, setErasing] = useState(false);
  const [fetching, setFetching] = useState("");
  const [autoOn, setAutoOn] = useState(false);
  const textsAtErase = useRef<string[]>([]);
  const ofShown = (vehicle: string) => shownBoard === "all" || vehicle === shownBoard;

  // Board names for the board picker: the name in the database, else the board type.
  useEffect(() => {
    if (!active) return;
    let stop = false;
    fetchBoards()
      .then((boards) => {
        if (stop) return;
        setBoardNames(new Map(boards.map((b) => [b.key, boardTitle(b, (c) => splitNote(c).title)])));
        setSavedBoards(new Map(boards.map((b) => [b.key, b.source === "cloud" ? "cloud" : b.params_origin ?? "link"])));
      })
      .catch(() => {});
    return () => { stop = true; };
  }, [active, boardsSeen]);
  const textsAtList = useRef<string[]>([]);
  const pendingMeta = useRef(new Map<string, { star?: boolean; note?: string }>());
  const statusTimer = useRef(0);
  const viewRef = useRef<HTMLDivElement>(null);

  const setStatus = useCallback((next: Status) => {
    window.clearTimeout(statusTimer.current);
    setStatusRaw(next);
    if (next && !next.sticky) statusTimer.current = window.setTimeout(() => setStatusRaw(null), STATUS_MS);
  }, []);

  useEffect(() => {
    if (!key) return;
    try {
      localStorage.setItem(LAST_BOARD, key);
    } catch {
      /* private window */
    }
    setLastBoard(key);
    setAutoOn(autoDownloadOn(key));
  }, [key]);

  // ---------- loading ----------

  const loadBoard = useCallback(() => {
    if (!link.ok || link.armed) return;
    textsAtList.current = getLatest().texts ?? [];
    setLoading(true);
    void getJson<{ logs?: OnboardLog[] }>("/logs?refresh=1")
      .then((body) => setLogs(Array.isArray(body.logs) ? body.logs : []))
      .catch((reason: Error) => {
        // While a download holds the link the list cannot be asked for again; the last list
        // the bridge streamed is still right, so the board's rows stay.
        const last = (getLatest() as { logs?: OnboardLog[] }).logs;
        if (Array.isArray(last) && last.length) setLogs(last);
        else setStatus({ tone: "bad", text: t(reason.message) });
      })
      .finally(() => setLoading(false));
  }, [link.ok, link.armed, setStatus, t]);

  const loadLocal = useCallback(() => {
    void getJson<{ logs?: LocalLog[] }>("/logs/local")
      .then((body) => setLocal(Array.isArray(body.logs) ? body.logs : []))
      .catch(() => {});
  }, []);

  const loadCloud = useCallback(() => {
    void getJson<CloudState>("/logs/cloud")
      .then((body) => setCloud({ ...body, logs: Array.isArray(body.logs) ? body.logs : [] }))
      .catch(() => {});
  }, []);

  const refresh = useCallback(() => {
    loadBoard();
    loadLocal();
    loadCloud();
  }, [loadBoard, loadLocal, loadCloud]);

  useEffect(() => {
    if (!active) return;
    loadLocal();
    loadCloud();
  }, [active, loadLocal, loadCloud]);

  useEffect(() => {
    if (!active) return;
    if (!link.ok) setLogs([]);
    loadBoard();
  }, [active, link.ok, link.armed, key, loadBoard]);

  // The board's own headers, one log at a time, for logs not yet on this computer. A failed read is tried twice.
  const briefTries = useRef(new Map<string, number>());
  useEffect(() => {
    if (!active || !link.ok || link.armed || logs.length === 0 || erasing || queue.current) return;
    const ac = new AbortController();
    void (async () => {
      for (const log of logs) {
        if (ac.signal.aborted) return;
        const known = briefs[log.id];
        if (known && known.size === log.size && (!known.error || (briefTries.current.get(`${log.id}:${log.size}`) ?? 0) >= 2)) continue;
        if (local.some((file) => sameLog(file, key, log))) continue;
        setReading(log.id);
        briefTries.current.set(`${log.id}:${log.size}`, (briefTries.current.get(`${log.id}:${log.size}`) ?? 0) + 1);
        try {
          const body = await getJson<LogBrief>(`/logs/brief?id=${log.id}`, { signal: ac.signal });
          if (!ac.signal.aborted) setBriefs((all) => ({ ...all, [log.id]: body }));
        } catch (reason) {
          if (ac.signal.aborted) return;
          const message = reason instanceof Error ? reason.message : "Could not read the log header";
          setBriefs((all) => ({ ...all, [log.id]: { id: log.id, size: log.size, firmware: "", frame: "", start_utc: "", duration_us: 0, error: message } }));
        }
      }
      if (!ac.signal.aborted) setReading(0);
    })();
    return () => ac.abort();
  }, [active, link.ok, link.armed, logs, local, key, erasing, queue.current]);

  // Each stored log is scanned once (armed time, flags, parameters); the bridge caches it.
  const scanned = useRef(new Set<string>());
  useEffect(() => {
    if (!active) return;
    const todo = local.filter((file) => !file.scan && !scanned.current.has(file.id) && ofShown(file.vehicle));
    if (!todo.length) return;
    let stop = false;
    void (async () => {
      for (const file of todo) {
        if (stop) return;
        scanned.current.add(file.id);
        try {
          const body = await getJson<{ scan: Scan }>(`/logs/scan?id=${encodeURIComponent(file.id)}`);
          if (!stop) setLocal((all) => all.map((item) => (item.id === file.id ? { ...item, scan: body.scan } : item)));
        } catch {
          /* unreadable: the row says so */
        }
      }
      // Changes need the scans of neighbouring logs, so read the list again once.
      if (!stop) loadLocal();
    })();
    return () => {
      stop = true;
    };
    // ofShown reads shownBoard, which is in the list.
  }, [active, local, shownBoard, loadLocal]);

  // The bridge runs the local log tools on each stored log in the background: read the list again while any run.
  const findingsPending = local.some((file) => file.findings_pending);
  useEffect(() => {
    if (!active || !findingsPending) return;
    const timer = window.setTimeout(loadLocal, 3000);
    return () => window.clearTimeout(timer);
  }, [active, findingsPending, local, loadLocal]);

  // ---------- downloads (queue) ----------

  const lastDone = useRef(queue.done);
  /** The log that came last, until its scan says whether it can be compared with a flight before it. */
  const fresh = useRef("");
  useEffect(() => {
    if (queue.done === lastDone.current) return;
    lastDone.current = queue.done;
    const saved = queue.saved;
    void getJson<{ logs?: LocalLog[] }>("/logs/local").then((body) => {
      const rows = Array.isArray(body.logs) ? body.logs : [];
      setLocal(rows);
      pokeCloud();
      if (!saved) return;
      const size = logs.find((l) => l.id === saved.id)?.size;
      const copy = rows.find((file) => file.vehicle === key && file.onboard_id === saved.id && (size == null || file.bytes === size));
      const pend = size != null ? pendingMeta.current.get(`${saved.id}:${size}`) : undefined;
      if (copy?.hash && pend) {
        pendingMeta.current.delete(`${saved.id}:${size}`);
        void saveMeta(copy, pend);
      }
      setStatus({ tone: "ok", text: t("Log {id} saved", { id: saved.id }), action: copy ? { label: t("Show"), run: () => void reveal(copy.id) } : undefined });
      fresh.current = copy?.id ?? "";
    }).catch(() => {});
    // saveMeta and reveal are stable enough for this one-shot reaction.
  }, [queue.done]);

  // The new log is scanned a moment later. When it is a flight with one before it, the question about both is one
  // click away, and stays until the next message.
  useEffect(() => {
    const file = fresh.current ? local.find((item) => item.id === fresh.current) : undefined;
    if (!file?.scan) return;
    if (!file.scan.flights || (file.scan.armed_s ?? 0) < FLOWN_S) {
      fresh.current = "";
      return;
    }
    // The other logs of the board may still be waiting for their scan; the first flight of a board has none to compare with.
    if (!local.some((item) => item.id !== file.id && item.vehicle === file.vehicle && item.scan?.flights)) return;
    fresh.current = "";
    setStatus({
      tone: "ok",
      text: t("Log {id} saved", { id: file.onboard_id ?? "" }),
      action: { label: t("Show"), run: () => void reveal(file.id) },
      ask: { label: t(ofRover(file.scan) ? "Compare with the previous drive" : "Compare with the previous flight"), run: () => askToCompare(file.id, t, ofRover(file.scan)) },
      sticky: true,
    });
  }, [local]);

  useEffect(() => {
    if (queue.error) setStatus({ tone: "bad", text: `${t("Log {id}", { id: queue.error.id })}: ${t(queue.error.text)}` });
  }, [queue.error, setStatus, t]);

  useEffect(() => {
    const started = (ev: Event) => setStatus({ tone: "", text: t("Found {n} new logs on the board", { n: Number((ev as CustomEvent<number>).detail) || 1 }) });
    window.addEventListener(AUTO_STARTED, started);
    return () => window.removeEventListener(AUTO_STARTED, started);
  }, [setStatus, t]);

  // ---------- erase ----------

  useEffect(() => {
    if (!erasing) return;
    if (!newerTexts(texts, textsAtErase.current).some((line) => line.includes("Chip erase complete"))) return;
    setErasing(false);
    setStatus({ tone: "ok", text: t("Board erased · parameters untouched") });
    loadBoard();
  }, [erasing, texts, loadBoard, setStatus, t]);

  useEffect(() => {
    if (!erasing) return;
    const timer = window.setTimeout(() => {
      setErasing(false);
      setStatus({ tone: "bad", text: t("The vehicle did not report that the erase finished.") });
      loadBoard();
    }, 90_000);
    return () => window.clearTimeout(timer);
  }, [erasing, loadBoard, setStatus, t]);

  async function erase() {
    setDialog(null);
    textsAtErase.current = getLatest().texts ?? [];
    setErasing(true);
    setStatus({ tone: "amber", text: t("Erasing the board…"), sticky: true });
    try {
      await postJson("/logs/erase", { confirm: true });
    } catch (reason) {
      setErasing(false);
      const message = reason instanceof Error ? reason.message : "";
      setStatus({
        tone: "bad",
        text: message === "A fresh disarmed vehicle heartbeat is required before erasing DataFlash logs" ? t(message) : t("Could not erase on-board logs"),
      });
    }
  }

  // ---------- star, note, reveal, delete, share ----------

  async function saveMeta(file: { hash: string | null; vehicle?: string; onboard_id?: number | null; bytes: number }, change: { star?: boolean; note?: string }) {
    if (!file.hash) return;
    try {
      const saved = await postJson<{ star: boolean; note: string }>("/logs/note", {
        hash: file.hash,
        board: file.vehicle ?? "",
        onboard_id: file.onboard_id ?? null,
        bytes: file.bytes,
        ...change,
      });
      setLocal((all) => all.map((item) => (item.hash === file.hash ? { ...item, star: saved.star, note: saved.note } : item)));
      if (change.star) pokeCloud();
      setCloud((c) => ({ ...c, logs: c.logs.map((item) => (item.hash === file.hash ? { ...item, meta: { ...item.meta, star: saved.star, note: saved.note } } : item)) }));
    } catch (reason) {
      setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not save the note") });
    }
  }

  function setMeta(row: Row, change: { star?: boolean; note?: string }) {
    if (row.hash) {
      void saveMeta({ hash: row.hash, vehicle: row.board, onboard_id: row.num, bytes: row.size }, change);
      return;
    }
    // A board-only log: the star and note belong to a file, so download it first.
    if (row.log) {
      const k = `${row.log.id}:${row.log.size}`;
      pendingMeta.current.set(k, { ...pendingMeta.current.get(k), ...change });
      enqueueDownloads([{ id: row.log.id, size: row.log.size }]);
      setStatus({ tone: "", text: t("Downloading log {id} to keep the star and note", { id: row.log.id }) });
    }
  }

  async function reveal(id: string) {
    try {
      const response = await fetch(`${APP_HTTP}/logs/reveal`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id }) });
      if (!response.ok) throw new Error();
    } catch {
      setStatus({ tone: "bad", text: t("Could not show that log in a folder") });
    }
  }

  async function deleteRows(rows: Row[], here: boolean, there: boolean) {
    setDialog(null);
    let removed = 0;
    let uncloud = 0;
    if (here) {
      const ids = rows.flatMap((row) => (row.file ? [row.file.id] : []));
      if (ids.length) {
        try {
          const out = await postJson<{ removed: string[]; failed: { error: string }[] }>("/logs/delete", { ids });
          removed = out.removed.length;
          if (out.failed.length) setStatus({ tone: "bad", text: t(out.failed[0].error) });
        } catch (reason) {
          setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not delete") });
        }
      }
    }
    if (there) {
      for (const row of rows) {
        if (!row.cloud?.stored) continue;
        try {
          await postJson("/logs/cloud/remove", { hash: row.cloud.hash });
          uncloud++;
        } catch (reason) {
          setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not remove from the cloud") });
        }
      }
    }
    setSel(new Set());
    loadLocal();
    loadCloud();
    if (there && sync.paused === "full") resumeUploads();
    if (removed || uncloud) {
      const parts = [removed ? t("{n} moved to the Recycle Bin", { n: removed }) : "", uncloud ? t("{n} removed from the cloud", { n: uncloud }) : ""].filter(Boolean);
      setStatus({ tone: "ok", text: parts.join(" · ") });
    }
  }

  async function share(rows: Row[], opts: Record<string, boolean>) {
    setDialog(null);
    const ids = rows.flatMap((row) => (row.file ? [row.file.id] : []));
    setStatus({ tone: "", text: t("Writing the shared copy…"), sticky: true });
    try {
      const out = await postJson<{ path: string; send?: boolean }>("/logs/share", { ids, ...opts });
      if (out.send) {
        // A phone has no folder to show: the copy goes straight to the share sheet (Telegram, mail…).
        const send = () =>
          void postJson("/logs/send-shared", { path: out.path, title: t("Send the anonymised copy") }).catch((reason) =>
            setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not open the share sheet") }),
          );
        setStatus({ tone: "ok", text: t("Anonymised copy ready"), sticky: true, action: { label: t("Send…"), run: send } });
        send();
        return;
      }
      // The path stays on screen until the next status: the copy is easy to miss in a busy Downloads folder.
      setStatus({
        tone: "ok",
        text: t("Anonymised copy saved: {path}", { path: out.path }),
        sticky: true,
        action: { label: t("Show"), run: () => void postJson("/logs/reveal-shared", { path: out.path }).catch(() => {}) },
      });
    } catch (reason) {
      setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not write the shared copy") });
    }
  }

  // ---------- cloud ----------

  async function cloudMode(mode: CloudState["mode"]) {
    try {
      await postJson("/logs/cloud/settings", { mode });
      setCloud((c) => ({ ...c, mode }));
      resumeUploads();
    } catch (reason) {
      setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Could not save") });
    }
  }

  function upload(file: LocalLog) {
    if (file.hash) void uploadLog(file.id, file.hash);
  }

  // Uploads run app-wide (useCloudSync); here they reload the cloud list and speak in the status slot.
  const lastUpload = useRef(sync.done);
  useEffect(() => {
    if (sync.done === lastUpload.current) return;
    lastUpload.current = sync.done;
    loadCloud();
    setStatus({ tone: "ok", text: t("Uploaded to the cloud") });
  }, [sync.done, loadCloud, setStatus, t]);
  useEffect(() => {
    if (sync.paused === "full") {
      setStatus({ tone: "amber", text: t("Cloud full. Uploads paused"), action: { label: t("Clean up"), run: () => setDialog({ kind: "clean" }) }, sticky: true });
    } else if (sync.paused === "error" && sync.error) {
      setStatus({ tone: "bad", text: t(sync.error), action: { label: t("Try again"), run: () => resumeUploads() } });
    }
  }, [sync.paused, sync.error, setStatus, t]);

  async function fetchCloud(row: Row) {
    if (!row.cloud) return;
    setFetching(row.cloud.hash);
    setStatus({ tone: "", text: t("Downloading log {id} from the cloud", { id: row.num ?? row.name }), sticky: true });
    try {
      await postJson("/logs/cloud/download", { hash: row.cloud.hash });
      setStatus({ tone: "ok", text: t("Downloaded from the cloud") });
      loadLocal();
    } catch (reason) {
      setStatus({ tone: "bad", text: reason instanceof Error ? t(reason.message) : t("Download failed") });
    } finally {
      setFetching("");
    }
  }

  function ask(row: Row) {
    const id = row.file ? row.file.id : row.cloud?.stored ? `cloud:${row.cloud.hash}` : "";
    if (!id) return;
    askAboutLog(id, t, row.file?.scan?.flags ?? [], row.file?.findings, row.changes?.count, ofRover(row.file?.scan));
  }

  // ---------- rows ----------

  const rows = useMemo<Row[]>(() => {
    const cloudBy = new Map(cloud.logs.map((c) => [c.hash, c]));
    const usedFiles = new Set<string>();
    const usedCloud = new Set<string>();
    const fromFile = (file: LocalLog): Partial<Row> => ({
      file,
      hash: file.hash,
      star: file.star,
      note: file.note,
      scan: file.scan,
      changes: file.changes,
      size: file.bytes,
      board: file.vehicle,
      name: file.original_name || fileName(file.id),
      at: dateOf(file.scan?.start_utc) ?? dateOf(file.flight_utc) ?? stampDate(file.flight_stamp) ?? dateOf(file.saved_at),
    });
    const boardRows: Row[] = (ofShown(key) ? [...logs] : []).sort((a, b) => b.id - a.id).map((log) => {
      const brief = briefs[log.id]?.size === log.size ? briefs[log.id] : undefined;
      // A log the board keeps writing to has older, shorter copies with the same head: the fullest one counts.
      const file = local.filter((f) => sameLog(f, key, log, brief)).sort((a, b) => b.bytes - a.bytes)[0];
      if (file) usedFiles.add(file.id);
      const cloudCopy = file?.hash ? cloudBy.get(file.hash) : cloud.logs.find((c) => c.board === key && c.onboard_id === log.id && c.bytes === log.size);
      if (cloudCopy) usedCloud.add(cloudCopy.hash);
      const base: Row = {
        key: `b${log.id}`,
        log,
        num: log.id,
        hash: cloudCopy?.hash ?? null,
        at: dateOf(brief?.start_utc) ?? dateOf(log.time_utc),
        star: cloudCopy?.meta.star ?? false,
        note: cloudCopy?.meta.note ?? "",
        scan: null,
        brief,
        size: log.size,
        board: key,
        name: "",
        cloud: cloudCopy,
      };
      return file ? { ...base, ...fromFile(file), key: `b${log.id}`, at: base.at ?? fromFile(file).at ?? null } as Row : base;
    });
    const fileRows: Row[] = local
      .filter((file) => !usedFiles.has(file.id) && ofShown(file.vehicle))
      .map((file) => {
        const cloudCopy = file.hash ? cloudBy.get(file.hash) : undefined;
        if (cloudCopy) usedCloud.add(cloudCopy.hash);
        return { key: `f${file.id}`, num: file.onboard_id ?? null, cloud: cloudCopy, ...fromFile(file) } as Row;
      });
    const cloudRows: Row[] = cloud.logs
      .filter((c) => c.stored && !usedCloud.has(c.hash) && !local.some((f) => f.hash === c.hash) && ofShown(c.board))
      .map((c) => ({
        key: `c${c.hash}`,
        cloud: c,
        num: c.onboard_id,
        hash: c.hash,
        at: stampDate(c.name.split("_")[1]) ?? dateOf(c.uploaded_at),
        star: c.meta.star,
        note: c.meta.note,
        scan: null,
        size: c.bytes,
        board: c.board,
        name: c.name,
      }));
    const rest = [...fileRows, ...cloudRows].sort((a, b) => (b.at?.getTime() ?? 0) - (a.at?.getTime() ?? 0));
    return [...boardRows, ...rest];
    // ofShown reads shownBoard, which is in the list.
  }, [logs, local, cloud.logs, briefs, key, shownBoard]);

  // The board picker: every board with logs on this computer or in the cloud, and the board on the link.
  const boardChoices = useMemo(() => {
    const counts = new Map<string, number>();
    const add = (vehicle: string) => counts.set(vehicle, (counts.get(vehicle) ?? 0) + 1);
    local.forEach((file) => add(file.vehicle));
    cloud.logs.forEach((c) => { if (c.stored && !local.some((f) => f.hash === c.hash)) add(c.board); });
    if (key && !counts.has(key)) counts.set(key, 0);
    if (pick && pick !== "all" && !counts.has(pick)) counts.set(pick, 0);
    const label = (vehicle: string) => vehicle === "imported" ? t("Imported")
      : sitlDir(vehicle) ? `SITL${vehicle.includes("-") ? ` · ${vehicle.slice(vehicle.indexOf("-") + 1)}` : ""}`
      : boardNames.get(vehicle) || shortUid(vehicle);
    // The board on the link first, then real boards by name, then SITL and imported logs.
    const rank = (vehicle: string) => vehicle === key ? 0 : vehicle === "imported" ? 3 : sitlDir(vehicle) ? 2 : 1;
    const list = [...counts].map(([vehicle, n]) => ({ vehicle, n, label: label(vehicle) }))
      .sort((a, b) => rank(a.vehicle) - rank(b.vehicle) || a.label.localeCompare(b.label));
    let total = 0;
    counts.forEach((n) => { total += n; });
    return { list, total };
  }, [local, cloud.logs, key, pick, boardNames, t]);

  // The flights view is about one board: with every board shown, the one that flew last.
  const flightBoard = useMemo(() => {
    if (shownBoard !== "all") return shownBoard;
    const flown = rows.filter((row) => row.file?.flight).sort((a, b) => Number(a.board === "imported") - Number(b.board === "imported") || (b.at?.getTime() ?? 0) - (a.at?.getTime() ?? 0));
    return flown[0]?.board ?? "";
  }, [rows, shownBoard]);
  const flights = useMemo<Flight[]>(() => rows
    .filter((row) => row.file?.flight && row.board === flightBoard)
    .sort((a, b) => (flightBoard === "imported" ? (b.at?.getTime() ?? 0) - (a.at?.getTime() ?? 0) : 0) || b.file!.flight!.n - a.file!.flight!.n)
    .map((row) => {
      const file = row.file!;
      const scan = row.scan;
      return {
        key: row.key,
        num: row.num,
        at: dateOf(scan?.start_utc) ?? dateOf(file.flight_utc) ?? stampDate(file.flight?.stamp) ?? dateOf(file.flight?.saved_at),
        airS: scan?.measures?.air_s ?? null,
        autotune: !!scan?.measures?.autotune,
        scorable: !scan?.firmware || /ArduCopter|ArduPlane/.test(scan.firmware),
        drive: ofRover(scan),
        drivenS: scan?.armed_s ?? null,
        score: file.score ?? null,
        change: file.flight_changes,
        flags: scan?.flags ?? [],
        findings: file.findings ?? null,
        pending: !!file.findings_pending,
        star: row.star,
        note: row.note,
        about: [t("Log {id}", { id: row.num ?? row.name }), sizeLabel(row.size), scan?.frame, scan?.firmware].filter(Boolean).join(" · "),
      };
    }), [rows, flightBoard, t]);
  // Until a view is picked, a board with no flights on this computer opens as the table: there is something to download.
  const view: View = pickedView ?? (rows.length && !flights.length ? "table" : "flights");
  function showView(next: View) {
    setPickedView(next);
    setSel(new Set());
    setPop(null);
    try {
      localStorage.setItem(VIEW, next);
    } catch {
      /* private window */
    }
  }

  const queuedIds = new Set(queue.waiting.map((w) => w.id));
  const missing = rows.filter((row) => row.log && !row.file);
  // A log the board lists but has no data for gives nothing to download.
  const fetchable = missing.filter((row) => row.brief?.error !== NO_LOG_DATA);
  const groups: Record<Filter, Row[]> = {
    all: rows,
    star: rows.filter((row) => row.star),
    board: rows.filter((row) => row.log),
    pc: rows.filter((row) => row.file),
    cloud: rows.filter((row) => row.cloud?.stored),
    missing,
  };
  const needle = search.trim().toLowerCase();
  const visible = (() => {
    let list = groups[filter];
    if (needle) {
      list = list.filter((row) => [String(row.num ?? ""), row.note, row.scan?.frame, row.scan?.firmware, row.brief?.frame, row.brief?.firmware, row.name]
        .some((text) => (text ?? "").toLowerCase().includes(needle)));
    }
    if (sort.key !== "log" || !sort.down) {
      const value = (row: Row): number => sort.key === "date" ? row.at?.getTime() ?? 0
        : sort.key === "armed" ? row.scan?.armed_s ?? -1
        : sort.key === "size" ? row.size
        : row.log ? 1e9 + row.log.id : row.num ?? 0;
      list = [...list].sort((a, b) => (sort.down ? value(b) - value(a) : value(a) - value(b)));
    }
    return list;
  })();

  const rate = useDownloadRate();
  // LOG_FILE_DSRMROT on the board: 1 closes the log at disarm, so each flight is its own log.
  // At 0 every flight until a reboot goes into the same log.
  const perFlight = useStorePicked((s) => (opened ? undefined : s.params?.LOG_FILE_DSRMROT));
  // A rover's logs hold drives. The logs of this board say it, else the vehicle on screen.
  const drives = flights[0]?.drive ?? standsOn === "rover";

  async function togglePerFlight() {
    if (perFlight == null) return;
    const next = perFlight >= 0.5 ? 0 : 1;
    const refused = await writeParam("LOG_FILE_DSRMROT", next);
    if (refused) {
      setStatus({ tone: "bad", text: t(refused) });
      return;
    }
    noteUi([{ kind: "param", name: "LOG_FILE_DSRMROT", value: next, from: perFlight }]);
    setStatus({ tone: "ok", text: next ? t(drives ? "Each drive now gets its own log." : "Each flight now gets its own log.") : t(drives ? "Drives now go into one log until a reboot." : "Flights now go into one log until a reboot.") });
  }
  const selected = visible.filter((row) => sel.has(row.key));
  // The queue speaks for itself while it runs, unless something newer is in the slot.
  const shown: Status = status ?? (uploading
    ? { tone: "", text: t("Uploading log {id} to the cloud · {pct}%", { id: local.find((f) => f.hash === uploading.hash)?.onboard_id ?? fileName(uploading.id), pct: uploading.pct }) }
    : queue.current
    ? { tone: "", text: [
        queue.waiting.length ? t("Downloading log {id} · {n} waiting", { id: queue.current.id, n: queue.waiting.length }) : t("Downloading log {id}", { id: queue.current.id }),
        rate ? t("{v} KB/s", { v: (rate.bps / 1024).toFixed(rate.bps < 10_240 ? 1 : 0) }) : "",
        rate ? (rate.left >= 90 ? t("about {n} min left", { n: Math.round(rate.left / 60) }) : t("about {n} s left", { n: Math.max(1, Math.round(rate.left)) })) : "",
        // A radio or Wi-Fi telemetry link moves a log at its serial speed; USB is usually many times faster.
        rate && rate.bps < 30_720 ? t("a USB cable is faster") : "",
      ].filter(Boolean).join(" · ") }
    : null);
  const canErase = link.ok && !link.armed && logs.length > 0 && !erasing;
  const busyRow = queue.current?.id ?? 0;

  function toggleSort(k: SortKey) {
    setSort((s) => (s.key === k ? { key: k, down: !s.down } : { key: k, down: true }));
  }

  function openMenu(ev: ReactMouseEvent, next: { kind: "row"; key: string } | { kind: "bar" }) {
    const box = (ev.currentTarget as HTMLElement).getBoundingClientRect();
    const view = viewRef.current?.getBoundingClientRect();
    setMenu({ ...next, x: box.right - (view?.left ?? 0), y: box.bottom - (view?.top ?? 0) } as Menu);
  }

  function showPop(ev: ReactMouseEvent, kind: "flags" | "changes", row: Row) {
    const box = (ev.currentTarget as HTMLElement).getBoundingClientRect();
    const view = viewRef.current?.getBoundingClientRect();
    // The popover keeps its width: near the right edge it moves left instead of narrowing.
    const left = box.left - (view?.left ?? 0);
    const room = (view?.width ?? Infinity) - 472;
    setPop({ kind, key: row.key, x: Math.max(8, Math.min(left, room)), y: box.bottom - (view?.top ?? 0) + 4 });
  }

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [menu]);

  // The board's messages, newest first. ArduPilot's block logger says "Chip full" when its flash is full;
  // until an erase, new flights are not logged.
  const storageFull = !opened && link.ok && (() => {
    const at = texts.findIndex((line) => line.includes("Chip full"));
    return at >= 0 && !texts.slice(0, at).some((line) => line.includes("Chip erase complete"));
  })();
  // "No last page of log N" answers a list request when the block logger cannot find where a log ends:
  // its list is wrong until the board scans its flash again at boot. Only an answer to the latest list counts.
  const indexBroken = !opened && link.ok && newerTexts(texts, textsAtList.current).some((line) => line.includes("No last page of log"));

  const gap = opened ? t("This board is not on the link. These are its logs on this computer.")
    : !link.ok
    ? (shownBoard === "all" ? t("No board on the link. These are the logs of every board on this computer.") : t("No board on the link. These are the copies of the picked board."))
    : link.armed ? t("Armed. Downloads and erase wait until the vehicle is disarmed.") : "";

  const emptyText = needle ? t("No log matches this search.")
    : filter === "missing" && logs.length > 0 ? t("Every board log is on this computer.")
    : filter === "star" ? t("No starred logs yet.")
    : filter === "cloud" ? (cloud.signed_in ? t("No logs in the cloud yet.") : t("Sign in to keep logs in the cloud."))
    : filter === "board" || filter === "missing" ? t("No on-board logs yet.")
    : t("No logs yet.");

  const menuRow = menu?.kind === "row" ? rows.find((row) => row.key === menu.key) : undefined;
  const findingsRow = findingsKey ? rows.find((row) => row.key === findingsKey) : undefined;
  const popRow = pop ? rows.find((row) => row.key === pop.key) : undefined;

  /**
   * What "save as a board" does for a log: "save" when its board is not saved, "update" when the board was made
   * from an older log, nothing when the board's parameters were read on a link (a log never replaces them) or
   * the board is the account's, never here. A log loaded from elsewhere is known only once it is read: "save".
   */
  function boardFromLog(file: LocalLog | undefined): "save" | "update" | null {
    if (!file) return null;
    const origin = savedBoards.get(file.vehicle);
    if (origin === undefined) return "save";
    if (!origin.startsWith("log:")) return null;
    const when = (f: LocalLog | undefined) => (f ? (dateOf(f.flight_utc) ?? dateOf(f.saved_at))?.getTime() ?? 0 : 0);
    const source = local.find((f) => f.id === origin.slice(4));
    if (source?.id === file.id) return null;
    return !source || when(file) > when(source) ? "update" : null;
  }

  function rowAction(row: Row): ReactNode {
    if (row.log && !row.file && busyRow === row.log.id) {
      return <DownloadingAction id={row.log.id} onCancel={() => void cancelDownload(row.log!.id)} />;
    }
    if (row.log && !row.file && queuedIds.has(row.log.id)) {
      return <button type="button" className="log-act ghost dim" onClick={() => void cancelDownload(row.log!.id)}>{t("Queued")}<b aria-hidden="true">×</b></button>;
    }
    if (row.file) return <button type="button" className="log-act ghost reveal" title={t("Show in folder")} onClick={() => void reveal(row.file!.id)}>{t("Show")}</button>;
    if (row.log && row.brief?.error === NO_LOG_DATA) {
      return <button type="button" className="log-act ghost dim" disabled title={t(NO_LOG_DATA)}>{t("Empty")}</button>;
    }
    if (row.log) {
      return (
        <button type="button" className="log-act get" disabled={erasing || link.armed || !link.ok} onClick={() => enqueueDownloads([{ id: row.log!.id, size: row.log!.size }])}>
          {t("Download")}
        </button>
      );
    }
    if (row.cloud?.stored) {
      return (
        <button type="button" className="log-act get" disabled={!!fetching} onClick={() => void fetchCloud(row)}>
          {fetching === row.cloud.hash ? "…" : t("Download")}
        </button>
      );
    }
    return null;
  }

  function details(row: Row): ReactNode {
    if (editing?.key === row.key) {
      return (
        <input
          className="log-edit"
          autoFocus
          value={editing.draft}
          maxLength={2000}
          aria-label={t("Note")}
          placeholder={t("Add a note")}
          onChange={(ev) => setEditing({ key: row.key, draft: ev.target.value })}
          onBlur={() => setEditing(null)}
          onKeyDown={(ev) => {
            if (ev.key === "Escape") setEditing(null);
            if (ev.key === "Enter") {
              setMeta(row, { note: editing.draft.trim() });
              setEditing(null);
            }
          }}
        />
      );
    }
    const brief = row.brief;
    const what = row.scan ? [row.scan.frame, row.scan.firmware].filter(Boolean).join(" · ") : brief && !brief.error ? [brief.frame, brief.firmware].filter(Boolean).join(" · ") : "";
    const open = () => setEditing({ key: row.key, draft: row.note });
    if (row.note) return <button type="button" className="log-note" title={row.note} onClick={open}>{row.note}</button>;
    if (brief?.error === NO_LOG_DATA && !row.scan) return <i className="log-bad" title={t(brief.error)}>{t("Empty log")}</i>;
    if (brief?.error && !row.scan) return <i className="log-bad" title={t(brief.error)}>{t("Header unreadable")}</i>;
    if (what) return <button type="button" className="log-fw" title={t("Add a note")} onClick={open}>{what}</button>;
    if (row.log && !brief && reading === row.log.id) return <i className="log-nil">{t("Reading the log header…")}</i>;
    if (!row.log && !row.scan && row.name) return <button type="button" className="log-fw mono" title={t("Add a note")} onClick={open}>{row.name}</button>;
    return <i className="log-nil">—</i>;
  }

  /** Size, frame, firmware, changes and note in one line, for a table too narrow for their columns. */
  function subLine(row: Row): string {
    const brief = row.brief;
    const parts = [sizeLabel(row.size)];
    if (brief?.error === NO_LOG_DATA && !row.scan) parts.push(t("Empty log"));
    else if (brief?.error && !row.scan) parts.push(t("Header unreadable"));
    else if (row.log && !brief && !row.scan && reading === row.log.id) parts.push(t("Reading the log header…"));
    const what = row.scan ? [row.scan.frame, row.scan.firmware] : brief && !brief.error ? [brief.frame, brief.firmware] : [];
    parts.push(...what.filter(Boolean));
    if (row.changes?.firmware) parts.push(`FW ${row.changes.firmware.from} → ${row.changes.firmware.to}`);
    else if (row.changes?.count) parts.push(t(row.changes.count === 1 ? "{n} param" : "{n} params", { n: row.changes.count }));
    if (row.file?.original_name) parts.push(t("from {name}", { name: row.file.original_name }));
    if (row.note) parts.push(`✎ ${row.note}`);
    if (!row.log && !row.scan && row.name && !row.file?.original_name && parts.length === 1) parts.push(row.name);
    return parts.join(" · ");
  }

  function dateCell(row: Row): ReactNode {
    if (row.at) return WHEN.format(row.at);
    // A board log with a time before the clock was set: the board had no GPS time.
    if (row.log && row.log.time_utc > 0) return <i className="log-nil" title={t("The board had no GPS time when it wrote this log")}>{t("No GPS time")}</i>;
    return <i className="log-nil">—</i>;
  }

  const notices = (
    <>
      {storageFull ? <div className="log-gap full" role="status">{ICON.board}<span>{t(drives ? "The board's log storage is full: new drives are not recorded. Download the logs you need, then erase the board." : "The board's log storage is full: new flights are not recorded. Download the logs you need, then erase the board.")}</span></div> : null}
      {indexBroken ? <div className="log-gap full" role="status">{ICON.board}<span>{t("The board cannot find where its last log ends, so this list is wrong. Reboot the flight controller: it scans its log storage again at boot.")}</span></div> : null}
    </>
  );
  const downloadAll = () => enqueueDownloads([...fetchable].reverse().map((row) => ({ id: row.log!.id, size: row.log!.size })));

  /** What the feed of flights leaves out, with the way to it. */
  function flightsFoot(): ReactNode {
    const here = rows.filter((row) => row.board === flightBoard);
    const unread = here.filter((row) => row.file && !row.scan).length;
    const ground = here.filter((row) => row.scan && !row.scan.flights).length;
    const onBoard = here.filter((row) => fetchable.includes(row)).length;
    return (
      <>
        {unread ? <span>{t("Reading the logs, {n} left…", { n: unread })}</span> : null}
        {onBoard ? <span>{t("Only on the board: {n}", { n: onBoard })}<button type="button" className="log-link" disabled={!link.ok || link.armed || erasing} onClick={downloadAll}>{t("Download")}</button></span> : null}
        {ground ? <span>{t(drives ? "Logs without a drive: {n}" : "Logs without a flight: {n}", { n: ground })}<button type="button" className="log-link" onClick={() => showView("table")}>{t("Show in the table")}</button></span> : null}
      </>
    );
  }
  const byKey = (k: string) => rows.find((row) => row.key === k);

  return (
    <div className="log-view" ref={viewRef}>
      {selected.length ? (
        <div className="log-bar log-selbar">
          <b>{t("{n} selected", { n: selected.length })}</b>
          <span className="log-dim">{sizeLabel(selected.reduce((sum, row) => sum + row.size, 0))}</span>
          <span className="log-grow" />
          <button type="button" className="log-act ghost" onClick={() => selected.forEach((row) => setMeta(row, { star: !selected.every((r) => r.star) }))}>★ {selected.every((r) => r.star) ? t("Unstar") : t("Star")}</button>
          <button type="button" className="log-act ghost" disabled={!selected.some((r) => r.file)} onClick={() => setDialog({ kind: "share", rows: selected.filter((r) => r.file) })}>{t("Anonymise…")}</button>
          <button type="button" className="log-act ai" disabled={!selected.some((r) => r.file || r.cloud?.stored)} onClick={() => ask(selected.find((r) => r.file || r.cloud?.stored)!)}>✦ {t("Ask")}</button>
          <button type="button" className="log-act danger" disabled={!selected.some((r) => r.file || r.cloud?.stored)} onClick={() => setDialog({ kind: "delete", rows: selected })}>{t("Delete…")}</button>
          <button type="button" className="log-act ghost" onClick={() => setSel(new Set())}>{t("Clear")}</button>
        </div>
      ) : (
        <div className="log-bar">
          <div className="log-seg log-views" role="tablist" aria-label={t("How to show the logs")}>
            <button type="button" role="tab" aria-selected={view === "flights"} className={view === "flights" ? "on" : ""} onClick={() => showView("flights")}>{t(drives ? "Drives" : "Flights")}</button>
            <button type="button" role="tab" aria-selected={view === "table"} className={view === "table" ? "on" : ""} onClick={() => showView("table")}>{t("Table")}</button>
          </div>
          {view === "table" ? <>
          <div className="log-seg" role="tablist" aria-label={t("Log filters")}>
            {FILTERS.map(({ id, label }) => (
              <button key={id} type="button" role="tab" aria-selected={filter === id} className={`${filter === id ? "on" : ""} f-${id}`} onClick={() => setFilter(id)}>
                {t(label)}<small>{groups[id].length}</small>
              </button>
            ))}
            <select className="log-more" aria-label={t("More")} value={filter} onChange={(ev) => setFilter(ev.target.value as Filter)}>
              {FILTERS.map(({ id, label }) => <option key={id} value={id}>{t(label)} · {groups[id].length}</option>)}
            </select>
          </div>
          <label className="log-search">
            <span aria-hidden="true">⌕</span>
            <input type="search" value={search} placeholder={t("Search number, note, firmware")} aria-label={t("Search logs")} onChange={(ev) => setSearch(ev.target.value)} />
          </label>
          </> : null}
          {opened ? null : (
            <select className="log-scope" aria-label={t("Which board")} value={view === "table" ? shownBoard : flightBoard} onChange={(ev) => setPick(ev.target.value)}>
              {view === "table" ? <option value="all">{t("All boards")} · {boardChoices.total}</option> : null}
              {boardChoices.list.map(({ vehicle, n, label }) => (
                <option key={vehicle} value={vehicle}>{vehicle === key ? t("{name} · on the link", { name: label }) : label} · {n}</option>
              ))}
            </select>
          )}
          <span className={`log-status ${shown?.tone ?? ""}`} role="status">
            <span>
              {shown?.tone === "amber" && erasing ? <i className="log-spin" aria-hidden="true"><b /></i> : null}
              {shown?.text}
              {shown?.action ? <button type="button" className="log-link" onClick={shown.action.run}>{shown.action.label}</button> : null}
              {shown?.ask ? <button type="button" className="log-link ai" onClick={shown.ask.run}>✦ {shown.ask.label}</button> : null}
            </span>
          </span>
          <span className="log-grow" />
          <button
            type="button"
            className="log-act get wide"
            disabled={!fetchable.length || !link.ok || link.armed || erasing}
            onClick={downloadAll}
          >
            {fetchable.length ? t("Download all · {n}", { n: fetchable.length }) : t("Download all")}
          </button>
          <button type="button" className="log-mini" aria-label={t("More actions")} onPointerDown={(ev) => ev.stopPropagation()} onClick={(ev) => (menu?.kind === "bar" ? setMenu(null) : openMenu(ev, { kind: "bar" }))}>⋯</button>
        </div>
      )}

      {view === "flights" ? (
        <>
          {storageFull || indexBroken ? <div className="log-notices">{notices}</div> : null}
          {flights.length ? (
            <FlightHistory
              flights={flights}
              mixed={flightBoard === "imported"}
              foot={flightsFoot()}
              editor={(k) => { const row = editing?.key === k ? byKey(k) : undefined; return row ? details(row) : null; }}
              onAsk={(k) => { const row = byKey(k); if (row) ask(row); }}
              onCompare={(k) => { const file = byKey(k)?.file; if (file) askToCompare(file.id, t, ofRover(file.scan)); }}
              onFindings={setFindingsKey}
              onMenu={(ev, k) => (menu?.kind === "row" && menu.key === k ? setMenu(null) : openMenu(ev, { kind: "row", key: k }))}
            />
          ) : (
            <div className="fh">
              <p className="fh-empty">{loading && !rows.length ? t("Refreshing…") : t(drives ? "No drives of this board on this computer yet. A drive shows here once its log is downloaded." : "No flights of this board on this computer yet. A flight shows here once its log is downloaded.")}</p>
              <div className="fh-foot">{flightsFoot()}</div>
            </div>
          )}
        </>
      ) : null}
      {view === "table" ? <div className="log-table" role="table" aria-label={t("Logs")}>
        <div className="log-head" role="row">
          <span className="c-sel" role="columnheader">
            <input type="checkbox" aria-label={t("Select all")} checked={visible.length > 0 && visible.every((row) => sel.has(row.key))} onChange={(ev) => setSel(ev.target.checked ? new Set(visible.map((row) => row.key)) : new Set())} />
          </span>
          <span role="columnheader" aria-label={t("Starred")}>★</span>
          <button type="button" role="columnheader" className={sort.key === "log" ? "sorted" : ""} onClick={() => toggleSort("log")}>{t("Log")}{sort.key === "log" ? (sort.down ? " ▾" : " ▴") : ""}</button>
          <button type="button" role="columnheader" className={sort.key === "date" ? "sorted" : ""} onClick={() => toggleSort("date")}>{t("Date")}{sort.key === "date" ? (sort.down ? " ▾" : " ▴") : ""}</button>
          <button type="button" role="columnheader" className={`c-armed${sort.key === "armed" ? " sorted" : ""}`} onClick={() => toggleSort("armed")}>{t("Armed")}{sort.key === "armed" ? (sort.down ? " ▾" : " ▴") : ""}</button>
          <span role="columnheader" className="c-flags"><span className="wide-only">{t("Flags")}</span><span className="narrow-only" aria-label={t("Flags")}>⚑</span></span>
          <span role="columnheader" className="c-chg">{t("Changes")}</span>
          <span role="columnheader" className="c-det">{t("Note / frame, firmware")}</span>
          <button type="button" role="columnheader" className={`c-size r${sort.key === "size" ? " sorted" : ""}`} onClick={() => toggleSort("size")}>{t("Size")}{sort.key === "size" ? (sort.down ? " ▾" : " ▴") : ""}</button>
          <span role="columnheader">{t("Where")}</span>
          <span role="columnheader" aria-hidden="true" />
        </div>
        <div className="log-body">
          {notices}
          {gap ? <div className="log-gap">{ICON.board}<span>{gap}</span></div> : null}
          {visible.length === 0 ? <p className="log-empty">{loading && !logs.length ? t("Refreshing…") : emptyText}</p> : visible.map((row) => {
            const other = shownBoard === "all" && !!row.board && row.board !== key;
            const boardRow = !!row.log;
            const fading = erasing && boardRow;
            const armed = armedText(row, t, false);
            const armedShort = armedText(row, t, true);
            const newest = row.log && (row.log.num_logs ?? 0) > 1 && row.log.id === row.log.last_log_num;
            const up = uploading && uploading.hash === row.hash;
            return (
              <div className={`log-row${sel.has(row.key) ? " sel" : ""}${fading ? " fading" : ""}`} role="row" key={row.key}>
                <span className="c-sel" role="cell">
                  <input type="checkbox" aria-label={t("Select log {id}", { id: row.num ?? row.name })} checked={sel.has(row.key)} onChange={(ev) => setSel((s) => { const next = new Set(s); if (ev.target.checked) next.add(row.key); else next.delete(row.key); return next; })} />
                </span>
                <span className="c-star" role="cell">
                  <button type="button" className={`log-star${row.star ? " on" : ""}`} aria-pressed={row.star} aria-label={row.star ? t("Unstar") : t("Star")} onClick={() => setMeta(row, { star: !row.star })}>{row.star ? "★" : "☆"}</button>
                </span>
                <span className="c-id" role="cell">
                  {row.num ?? "—"}{newest ? <em>{t("newest")}</em> : null}
                  {sitlDir(row.board) ? <em className="log-tag sitl" title={t("Written by ArduPilot SITL, not a real board")}>SITL</em> : null}
                  {row.file && (row.file.original_name || row.board === "imported") ? <em className="log-tag imp" title={t("Loaded from this computer: {name}", { name: row.file.original_name || row.name })}>{t("imported")}</em> : null}
                </span>
                <span className="c-date" role="cell">
                  <span className="log-date">{dateCell(row)}</span>
                  <small className="log-sub" title={subLine(row)}>{subLine(row)}</small>
                </span>
                <span className={`c-armed${armed === t("never armed") ? " log-nil" : ""}`} role="cell" title={armed || undefined}>
                  <span className="wide-only">{armed || <i className="log-nil">—</i>}</span><span className="narrow-only">{armedShort || <i className="log-nil">—</i>}</span>
                </span>
                <span className="c-flags" role="cell">
                  {row.scan?.flags.length || row.file?.findings?.findings.length ? (
                    <button type="button" className="log-marks" title={t("Flags and findings")} onMouseEnter={(ev) => showPop(ev, "flags", row)} onMouseLeave={() => setPop(null)} onClick={() => { setPop(null); setFindingsKey(row.key); }}>
                      <span className="wide-only"><Marks flags={row.scan?.flags ?? []} findings={row.file?.findings?.findings ?? []} compact={false} /></span>
                      <span className="narrow-only"><Marks flags={row.scan?.flags ?? []} findings={row.file?.findings?.findings ?? []} compact /></span>
                    </button>
                  ) : <i className="log-nil">—</i>}
                </span>
                <span className="c-chg" role="cell" onMouseEnter={(ev) => row.changes && (row.changes.count || row.changes.firmware) && showPop(ev, "changes", row)} onMouseLeave={() => setPop(null)}>
                  {row.changes?.firmware ? <span className="log-chg">FW {row.changes.firmware.from} → {row.changes.firmware.to}</span>
                    : row.changes?.count ? <span className="log-chg">{t(row.changes.count === 1 ? "{n} param" : "{n} params", { n: row.changes.count })}</span>
                    : <i className="log-nil">—</i>}
                </span>
                <span className="c-det" role="cell">{details(row)}</span>
                <span className="c-size r" role="cell">{sizeLabel(row.size)}</span>
                <span className="c-where" role="cell"><Where row={row} up={!!up} other={other} /></span>
                <span className="c-act" role="cell">
                  {rowAction(row)}
                  <button type="button" className="log-kebab" aria-label={t("More actions")} onPointerDown={(ev) => ev.stopPropagation()} onClick={(ev) => (menu?.kind === "row" && menu.key === row.key ? setMenu(null) : openMenu(ev, { kind: "row", key: row.key }))}>⋯</button>
                </span>
                {row.log && !row.file && busyRow === row.log.id ? <DownloadingLine id={row.log.id} /> : null}
                {up ? <i className="log-progress up" style={{ width: `${uploading.pct}%` }} /> : null}
              </div>
            );
          })}
        </div>
      </div> : null}

      {menu?.kind === "bar" ? (
        <div className="log-menu" style={{ right: `calc(100% - ${menu.x}px)`, top: menu.y + 4 }} onPointerDown={(ev) => ev.stopPropagation()}>
          <button type="button" disabled={loading || erasing} onClick={() => { setMenu(null); refresh(); }}>{loading ? t("Refreshing…") : t("Refresh")}</button>
          <button type="button" disabled={!key} onClick={() => { const on = !autoOn; setAutoDownload(key, on, Math.max(-1, ...logs.map((l) => l.id))); setAutoOn(on); setMenu(null); }}>
            <span>{autoOn ? "✓ " : ""}{t("Download new logs on connect")}</span><small>{t("this controller")}</small>
          </button>
          <button type="button" disabled={perFlight == null || !link.ok || link.armed} title={t(drives ? "Off: every drive until a reboot goes into one log. On: the board closes the log at disarm, so the next drive starts a new one." : "Off: every flight until a reboot goes into one log. On: the board closes the log at disarm, so the next flight starts a new one.")} onClick={() => { setMenu(null); void togglePerFlight(); }}>
            <span>{perFlight != null && perFlight >= 0.5 ? "✓ " : ""}{t(drives ? "A new log for each drive" : "A new log for each flight")}</span><small>LOG_FILE_DSRMROT</small>
          </button>
          <button type="button" onClick={() => { setMenu(null); setDialog({ kind: "cloud" }); }}>
            <span>{t("Cloud…")}</span>
            <small>{cloud.signed_in ? `${t(cloud.mode === "off" ? "Off" : cloud.mode === "starred" ? "Starred only" : "Every downloaded log")} · ${mbLabel(cloud.used ?? 0)} / ${mbLabel(cloud.limit ?? 0)}` : t("Not signed in")}</small>
          </button>
          <button type="button" onClick={() => { setMenu(null); setDialog({ kind: "clean" }); }}><span>{t("Clean up…")}</span><small>{t("this computer, cloud")}</small></button>
          <i className="log-menu-sep" />
          <button type="button" className="danger" disabled={!canErase} title={link.armed ? t("A fresh disarmed vehicle heartbeat is required before erasing DataFlash logs") : undefined} onClick={() => { setMenu(null); setDialog({ kind: "erase" }); }}>{t("Erase board…")}</button>
        </div>
      ) : null}

      {menu?.kind === "row" && menuRow ? (
        <div className="log-menu" style={{ right: `calc(100% - ${menu.x}px)`, top: menu.y + 4 }} onPointerDown={(ev) => ev.stopPropagation()}>
          <button type="button" className="ai" disabled={!menuRow.file && !menuRow.cloud?.stored} onClick={() => { setMenu(null); ask(menuRow); }}>✦ {t("Ask the assistant about this log")}</button>
          {menuRow.file?.findings?.findings.length ? (
            <button type="button" className="ai" onClick={() => { setMenu(null); ask(menuRow); }}>
              <span>✦ {t("Ask the assistant about these findings")}</span><small>{t(menuRow.file.findings.findings.length === 1 ? "{n} finding" : "{n} findings", { n: menuRow.file.findings.findings.length })}</small>
            </button>
          ) : null}
          <button type="button" disabled={!menuRow.file} onClick={() => { setMenu(null); setDialog({ kind: "share", rows: [menuRow] }); }}><span>{t("Anonymise…")}</span><small>{t("a copy to share")}</small></button>
          {boardFromLog(menuRow.file) ? (
            <button type="button" onClick={() => { setMenu(null); if (menuRow.file) setDialog({ kind: "board", id: menuRow.file.id }); }}>
              {boardFromLog(menuRow.file) === "update"
                ? <><span>{t("Update the board from this log…")}</span><small>{t("a newer log")}</small></>
                : <><span>{t("Save as a board…")}</span><small>{t("name, profile, parameters")}</small></>}
            </button>
          ) : null}
          <button type="button" onClick={() => { setMenu(null); setEditing({ key: menuRow.key, draft: menuRow.note }); }}>{t("Edit note")}</button>
          <button type="button" onClick={() => { setMenu(null); setMeta(menuRow, { star: !menuRow.star }); }}>★ {menuRow.star ? t("Unstar") : t("Star")}</button>
          <button type="button" disabled={!menuRow.file} onClick={() => { setMenu(null); if (menuRow.file) void reveal(menuRow.file.id); }}>{t("Show in folder")}</button>
          <i className="log-menu-sep" />
          <button type="button" disabled={!menuRow.file || !cloud.signed_in || !!menuRow.cloud?.stored || !!uploading} onClick={() => { setMenu(null); if (menuRow.file) void upload(menuRow.file); }}>
            <span>{t("Upload to the cloud")}</span><small>{cloud.signed_in ? sizeLabel(menuRow.size) : t("Not signed in")}</small>
          </button>
          <button type="button" className="danger" disabled={!menuRow.cloud?.stored} onClick={() => { setMenu(null); setDialog({ kind: "uncloud", row: menuRow }); }}>
            <span>{t("Remove from the cloud…")}</span><small>{t("keeps this computer's copy")}</small>
          </button>
          <button type="button" className="danger" disabled={!menuRow.file} onClick={() => { setMenu(null); setDialog({ kind: "delete", rows: [menuRow] }); }}>
            <span>{t("Delete from this computer…")}</span><small>{menuRow.cloud?.stored ? t("keeps the cloud copy") : t("Recycle Bin")}</small>
          </button>
        </div>
      ) : null}

      {pop && popRow ? (
        <div className="log-pop" style={{ left: pop.x, top: pop.y }}>
          {pop.kind === "flags" ? (
            <>
              <b>{t("Log {id} · flags and findings", { id: popRow.num ?? popRow.name })}</b>
              {(popRow.scan?.flags ?? []).map((f) => (
                <div className="log-pop-line" key={f.kind}>
                  <span className={`log-flag ${HOT.has(f.kind) ? "hot" : "amber"}`}>{t(FLAG_LABEL[f.kind])}{f.count > 1 ? ` ${f.count}` : ""}</span>
                  <span>{f.at_s ? `${spanText(f.at_s, t)} · ` : ""}{f.text}</span>
                </div>
              ))}
              {(popRow.file?.findings?.findings ?? []).map((f, i) => (
                <div className="log-pop-line" key={i}>
                  <span className={`log-flag ${FINDING_COLOR[f.severity]}`}>{toolLabel(f.tool, t)}</span>
                  <span>{argsText(f.args, t) ? `${argsText(f.args, t)} · ` : ""}{findingText(f, t)}</span>
                </div>
              ))}
              <span className="log-dim">{t("Click for the details and to analyze with the assistant.")}</span>
            </>
          ) : (
            <>
              <b>{popRow.changes?.count
                ? t("Log {id} · {n} parameters changed since log {since}", { id: popRow.num ?? "", n: popRow.changes.count, since: popRow.changes.since_onboard ?? "—" })
                : t("Log {id} · firmware changed", { id: popRow.num ?? "" })}</b>
              {popRow.changes?.firmware ? <div className="log-pc"><span className="mono">{t("Firmware")}</span><span className="log-dim">{popRow.changes.firmware.from}</span><span className="cyan">→ {popRow.changes.firmware.to}</span></div> : null}
              {(popRow.changes?.params ?? []).slice(0, 14).map((p) => (
                <div className="log-pc" key={p.name}><span className="mono">{p.name}</span><span className="log-dim">{+p.from.toPrecision(6)}</span><span className="cyan">→ {+p.to.toPrecision(6)}</span></div>
              ))}
              {(popRow.changes?.params.length ?? 0) > 14 ? <span className="log-dim">{t("+ {n} more", { n: (popRow.changes?.params.length ?? 0) - 14 })}</span> : null}
            </>
          )}
        </div>
      ) : null}

      {findingsRow?.file ? (
        <FindingsWindow
          data={{ id: findingsRow.file.id, name: String(findingsRow.num ?? findingsRow.name), flags: findingsRow.scan?.flags ?? [], findings: findingsRow.file.findings ?? null, pending: !!findingsRow.file.findings_pending, changed: findingsRow.changes?.count, drive: ofRover(findingsRow.scan) }}
          onClose={() => setFindingsKey("")}
        />
      ) : null}

      {dialog ? (
        <div className="log-scrim" onPointerDown={(ev) => { if (ev.target === ev.currentTarget) setDialog(null); }}>
          {dialog.kind === "erase" ? (
            <LogDialog title={t("Erase the board?")} onClose={() => setDialog(null)} foot={<>
              <span className="log-grow" />
              <button type="button" className="log-act ghost" onClick={() => setDialog(null)}>{t("Cancel")}</button>
              <button type="button" className="log-act danger" onClick={() => void erase()}>{t("Erase board")}</button>
            </>}>
              <p>{t("Deletes all {n} logs on the board. Your copies on this computer stay. Parameters are not touched.", { n: logs.length })}</p>
              {fetchable.length ? <p className="amber">{t(fetchable.length === 1 ? "Board log {list} is not saved yet." : "{n} board logs are not saved yet: {list}.", { n: fetchable.length, list: fetchable.map((r) => r.num).join(", ") })}</p> : null}
            </LogDialog>
          ) : null}
          {dialog.kind === "share" ? <ShareDialog rows={dialog.rows} onClose={() => setDialog(null)} onShare={(opts) => void share(dialog.rows, opts)} /> : null}
          {dialog.kind === "delete" ? <DeleteDialog rows={dialog.rows} onClose={() => setDialog(null)} onDelete={(here, there) => void deleteRows(dialog.rows, here, there)} /> : null}
          {dialog.kind === "uncloud" ? (
            <LogDialog title={t("Remove log {id} from the cloud?", { id: dialog.row.num ?? dialog.row.name })} onClose={() => setDialog(null)} foot={<>
              <span className="log-grow" />
              <button type="button" className="log-act ghost" onClick={() => setDialog(null)}>{t("Cancel")}</button>
              <button type="button" className="log-act danger" onClick={() => void deleteRows([dialog.row], false, true)}>{t("Remove from the cloud")}</button>
            </>}>
              <p>{t("It is deleted for every device. The copy on this computer stays, and so do its star and note.")}</p>
            </LogDialog>
          ) : null}
          {dialog.kind === "board" ? <BoardFromLogDialog id={dialog.id} onClose={() => setDialog(null)} /> : null}
          {dialog.kind === "cloud" ? <CloudDialog cloud={cloud} onClose={() => setDialog(null)} onMode={(m) => void cloudMode(m)} /> : null}
          {dialog.kind === "clean" ? (
            <CleanDialog rows={rows.filter((r) => r.file || r.cloud?.stored)} allLocal={local} board={board} signedIn={cloud.signed_in} onClose={() => setDialog(null)} onClean={(list, here, there) => void deleteRows(list, here, there)} />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function LogDialog({ title, children, foot, onClose, wide = false }: { title: string; children: ReactNode; foot: ReactNode; onClose: () => void; wide?: boolean }) {
  const t = useT();
  useEffect(() => {
    const key = (ev: KeyboardEvent) => { if (ev.key === "Escape") onClose(); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onClose]);
  return (
    <div className={`log-dlg${wide ? " wide" : ""}`} role="dialog" aria-modal="true" aria-label={title}>
      <div className="log-dlg-head"><b>{title}</b><button type="button" className="log-x" aria-label={t("Close")} onClick={onClose}>×</button></div>
      <div className="log-dlg-body">{children}</div>
      <div className="log-dlg-foot">{foot}</div>
    </div>
  );
}

type LogBoardPreview = {
  ok: boolean;
  key: string;
  board_name: string;
  vehicle: string;
  params_count: number;
  params: Record<string, number>;
  exists: boolean;
  comment: string;
  profile: unknown;
  error: string | null;
};

/**
 * A saved board from one log: the board that wrote it, named and described by the user, with the profile form
 * started from the log's parameters. The log's parameters become its saved set unless a set read from a link
 * is saved already. The board then opens, as the assistant's vehicle while none is linked.
 */
function BoardFromLogDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const t = useT();
  const [preview, setPreview] = useState<LogBoardPreview | null>(null);
  const [failed, setFailed] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    const ac = new AbortController();
    void getJson<LogBoardPreview>(`/boards/from-log?log=${encodeURIComponent(id)}`, { signal: ac.signal })
      .then((v) => {
        setPreview(v);
        setName(splitNote(v.comment).title || v.board_name);
      })
      .catch((e: unknown) => { if (!ac.signal.aborted) setFailed(e instanceof Error ? e.message : String(e)); });
    return () => ac.abort();
  }, [id]);
  const vehicle = asVehicle(preview?.vehicle ?? "");
  const start = useMemo(
    () => (preview ? profileStart(t, vehicle, preview.params, null, readProfile(preview.profile), preview.comment) : null),
    [preview, vehicle, t],
  );
  async function save(profile: VehicleProfile, note: string) {
    if (!preview) return;
    setBusy(true);
    setError("");
    try {
      const out = await postJson<{ key: string }>("/boards/from-log", { log: id, comment: joinNote(name, note), profile });
      addLog(t(preview.exists ? "Board updated from the log" : "Board saved from the log"), "ok");
      boardsChanged();
      onClose();
      navigate({ frame: "board", board: out.key });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  }
  const why = failed
    || (preview?.error === "no_id" ? t("This log does not say which board wrote it: it has no board id, so it cannot be saved as a board.") : "")
    || (preview?.error === "no_vehicle" ? t("This log does not name its vehicle type.") : "");
  return (
    <LogDialog title={t(preview?.exists ? "Update the board from this log" : "Save as a board")} onClose={onClose} wide foot={why ? <>
      <span className="log-grow" />
      <button type="button" className="log-act ghost" onClick={onClose}>{t("Close")}</button>
    </> : null}>
      {!preview && !failed ? <p className="dim">{t("Reading the log…")}</p> : null}
      {why ? <p className="amber">{why}</p> : null}
      {preview && start && !why ? (
        <div className="log-board">
          <p className="log-board-what">
            <b>{[preview.board_name, t(vehicle || preview.vehicle)].filter(Boolean).join(" · ")}</b>
            <small className="mono">{preview.key}</small>
          </p>
          <p className="dim">
            {preview.exists
              ? t("This board is saved already. Its name, description and profile are updated from this form. Its parameters become those of this log, unless they were read from the board on a link.")
              : t("The {n} parameters in this log become the board's saved set. The assistant reads them when this board is open and no vehicle is linked.", { n: preview.params_count })}
          </p>
          <label className="log-board-name">
            <span>{t("Name")}</span>
            <input value={name} maxLength={80} placeholder={preview.board_name} onChange={(ev) => setName(ev.target.value)} />
          </label>
          <ProfileForm
            start={start}
            busy={busy}
            error={error}
            saveLabel={t(preview.exists ? "Update board" : "Save board")}
            skipLabel={t("Cancel")}
            onSave={(profile, note) => void save(profile, note)}
            onSkip={onClose}
          />
        </div>
      ) : null}
    </LogDialog>
  );
}

function Opt({ on, onChange, title, sub, disabled = false }: { on: boolean; onChange: (on: boolean) => void; title: string; sub?: string; disabled?: boolean }) {
  return (
    <label className={`log-opt${disabled ? " off" : ""}`}>
      <input type="checkbox" checked={on} disabled={disabled} onChange={(ev) => onChange(ev.target.checked)} />
      <span><b>{title}</b>{sub ? <small>{sub}</small> : null}</span>
    </label>
  );
}

/** The Android app hands the copy to the share sheet (Telegram, mail…) instead of saving it to Downloads. */
const ANDROID = typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);

function ShareDialog({ rows, onClose, onShare }: { rows: Row[]; onClose: () => void; onShare: (opts: Record<string, boolean>) => void }) {
  const t = useT();
  const [opts, setOpts] = useState({ location: true, date: true, board: true, messages: false, note: false });
  const set = (k: keyof typeof opts) => (on: boolean) => setOpts((o) => ({ ...o, [k]: on }));
  const anyNote = rows.some((r) => r.note);
  return (
    <LogDialog title={rows.length === 1 ? t("Anonymise log {id}", { id: rows[0].num ?? rows[0].name }) : t("Anonymise {n} logs", { n: rows.length })} onClose={onClose} foot={<>
      <span className="log-dim log-grow">{t(ANDROID ? "The originals are not changed. The copy is one .zip to send." : "The originals are not changed. The copy goes to Downloads as one .zip.")}</span>
      <button type="button" className="log-act ghost" onClick={onClose}>{t("Cancel")}</button>
      <button type="button" className="log-act get" onClick={() => onShare(opts)}>{t(ANDROID ? "Send copy" : "Save copy")}</button>
    </>}>
      <div className="log-files">{rows.map((r) => <span key={r.key}>{t("Log {id}", { id: r.num ?? r.name })}{r.at ? ` · ${WHEN.format(r.at)}` : ""} · {sizeLabel(r.size)}</span>)}</div>
      <div className="log-sect">{t("Remove or change")}</div>
      <Opt on={opts.location} onChange={set("location")} title={t("Location")} sub={t("Move every position so home is at 0° N 0° E, and count altitudes from home. Clear raw GNSS data. Distances, heights and the track's shape stay.")} />
      <Opt on={opts.date} onChange={set("date")} title={t("Date and time")} sub={t("Start in the first week of 2000. Durations stay.")} />
      <Opt on={opts.board} onChange={set("board")} title={t("Board id")} sub={t("The board serial in the startup messages, in BRD_SERIAL_NUM, and the file name.")} />
      <Opt on={opts.messages} onChange={set("messages")} title={t("Messages")} sub={t("Clear every status line except firmware and frame.")} />
      <div className="log-sect">{t("Keep")}</div>
      <Opt on title={t("Parameters")} sub={t("Whoever helps you needs them. They hold no position.")} disabled onChange={() => {}} />
      <Opt on={opts.note} onChange={set("note")} title={t("Note")} sub={anyNote ? t("Your note as a text file next to the log.") : t("These logs have no note.")} disabled={!anyNote} />
    </LogDialog>
  );
}

function DeleteDialog({ rows, onClose, onDelete }: { rows: Row[]; onClose: () => void; onDelete: (here: boolean, there: boolean) => void }) {
  const t = useT();
  const files = rows.filter((r) => r.file);
  const clouds = rows.filter((r) => r.cloud?.stored);
  const [here, setHere] = useState(files.length > 0);
  const [there, setThere] = useState(false);
  const bytes = (list: Row[], cloud: boolean) => sizeLabel(list.reduce((sum, r) => sum + (cloud ? r.cloud?.stored_bytes ?? 0 : r.size), 0));
  const label = here && there ? t("Delete from both") : there ? t("Remove from the cloud") : t("Delete from this computer");
  return (
    <LogDialog title={rows.length === 1 ? t("Delete log {id}", { id: rows[0].num ?? rows[0].name }) : t("Delete {n} logs", { n: rows.length })} onClose={onClose} foot={<>
      <span className="log-grow" />
      <button type="button" className="log-act ghost" onClick={onClose}>{t("Cancel")}</button>
      <button type="button" className="log-act danger" disabled={!here && !there} onClick={() => onDelete(here, there)}>{label}</button>
    </>}>
      <Opt on={here} onChange={setHere} disabled={!files.length} title={t("From this computer")} sub={files.length ? t(files.length === 1 ? "1 file, {size}, to the Recycle Bin" : "{n} files, {size}, to the Recycle Bin", { n: files.length, size: bytes(files, false) }) : t("None of these is on this computer.")} />
      <Opt on={there} onChange={setThere} disabled={!clouds.length} title={t("From the cloud")} sub={clouds.length ? t("{n} in the cloud, {size}. Deleted for every device; this cannot be undone.", { n: clouds.length, size: bytes(clouds, true) }) : t("None of these is in the cloud.")} />
      <p className="log-dim">{t("Logs on the board are not touched; the board has Erase board.")}</p>
    </LogDialog>
  );
}

function CloudDialog({ cloud, onClose, onMode }: { cloud: CloudState; onClose: () => void; onMode: (mode: CloudState["mode"]) => void }) {
  const t = useT();
  const used = cloud.used ?? 0;
  const limit = cloud.limit ?? 0;
  const pct = limit ? Math.min(100, Math.round((used / limit) * 100)) : 0;
  const [boards, setBoards] = useState<BoardSync | null>(null);
  const [boardsBusy, setBoardsBusy] = useState(false);
  useEffect(() => {
    void fetchBoardSync().then(setBoards).catch(() => setBoards(null));
  }, []);
  const toggleBoards = (on: boolean) => {
    setBoardsBusy(true);
    void setBoardSync(on).then(setBoards).catch(() => {}).finally(() => setBoardsBusy(false));
  };
  return (
    <LogDialog title={t("Cloud")} onClose={onClose} foot={<><span className="log-grow" /><button type="button" className="log-act ghost" onClick={onClose}>{t("Close")}</button></>}>
      {!cloud.signed_in ? (
        <p>{t("Sign in from Options to keep logs in your account and see them on your other devices.")}</p>
      ) : (
        <>
          <div className="log-sect">{t("Upload log files")}</div>
          <div className="log-seg">
            {(["off", "starred", "all"] as const).map((m) => (
              <button key={m} type="button" className={cloud.mode === m ? "on" : ""} onClick={() => onMode(m)}>{t(m === "off" ? "Off" : m === "starred" ? "Starred only" : "Every downloaded log")}</button>
            ))}
          </div>
          <p className="log-dim">{t("Stars and notes sync in every case. They are a few KB each.")}</p>
          <div className="log-sect">{t("Storage · {plan} plan", { plan: cloud.plan ?? "free" })}</div>
          <div className="log-quota"><div><span>{t("{used} of {limit}", { used: mbLabel(used), limit: mbLabel(limit) })}</span><span className="log-dim">{pct}%</span></div><i className={pct >= 95 ? "amber" : ""}><b style={{ width: `${pct}%` }} /></i></div>
          <p className="log-dim">{t("Files are compressed; the limit counts stored bytes. Over the limit uploads pause and nothing is deleted.")}</p>
          {cloud.error ? <p className="log-bad">{t(cloud.error)}</p> : null}
          <BoardSyncSection sync={boards} busy={boardsBusy} onToggle={toggleBoards} />
        </>
      )}
      <div className="log-sect">{t("Privacy")}</div>
      <p className="log-dim">{t("The cloud keeps the original log, with position, date and board serial, and only you can read it. Anonymise writes a copy to share.")}</p>
    </LogDialog>
  );
}

type Age = "any" | "30" | "90";
function CleanDialog({ rows, allLocal, board, signedIn, onClose, onClean }: { rows: Row[]; allLocal: LocalLog[]; board: string; signedIn: boolean; onClose: () => void; onClean: (rows: Row[], here: boolean, there: boolean) => void }) {
  const t = useT();
  const [from, setFrom] = useState<"pc" | "cloud" | "both">("pc");
  const [starred, setStarred] = useState(false);
  const [boards, setBoards] = useState<"this" | "other" | "all">("this");
  const [age, setAge] = useState<Age>("30");
  const [never, setNever] = useState(true);
  const [short, setShort] = useState(true);
  const [shortS, setShortS] = useState(30);
  const [unreadable, setUnreadable] = useState(false);
  const [dupes, setDupes] = useState(true);
  const now = Date.now();
  const dupeIds = useMemo(() => {
    const seen = new Map<string, LocalLog>();
    const extra = new Set<string>();
    for (const file of [...allLocal].sort((a, b) => (b.saved_at ?? "").localeCompare(a.saved_at ?? ""))) {
      if (!file.hash) continue;
      if (seen.has(file.hash)) extra.add(file.id); else seen.set(file.hash, file);
    }
    return extra;
  }, [allLocal]);
  const picked = rows.flatMap((row) => {
    const inPlace = from === "pc" ? !!row.file : from === "cloud" ? !!row.cloud?.stored : true;
    if (!inPlace) return [];
    if (!starred && row.star) return [];
    if (boards === "this" && row.board !== board) return [];
    if (boards === "other" && row.board === board) return [];
    const why: string[] = [];
    const days = row.at ? (now - row.at.getTime()) / 86_400_000 : 0;
    if (age !== "any" && days > Number(age)) why.push(t("older than {n} days", { n: age }));
    if (never && row.scan && row.scan.armed_s === 0) why.push(t("never armed"));
    if (short && row.scan?.armed_s && row.scan.armed_s < shortS) why.push(t("armed {s} s", { s: row.scan.armed_s }));
    if (unreadable && row.file && !row.scan) why.push(t("header unreadable"));
    if (dupes && row.file && dupeIds.has(row.file.id)) why.push(t("duplicate"));
    const anyRule = age !== "any" || never || short || unreadable || dupes;
    if (!why.length && anyRule) return [];
    return [{ row, why: why.join(" · ") || t("every log") }];
  });
  const kept = rows.filter((row) => row.star && !starred).length;
  const total = picked.reduce((sum, p) => sum + (from === "cloud" ? p.row.cloud?.stored_bytes ?? 0 : p.row.size), 0);
  const here = from !== "cloud";
  const there = from !== "pc";
  return (
    <LogDialog wide title={t("Clean up logs")} onClose={onClose} foot={<>
      <span className="log-dim log-grow">{t("Logs on the board are not touched.")}</span>
      <button type="button" className="log-act ghost" onClick={onClose}>{t("Cancel")}</button>
      <button type="button" className="log-act danger" disabled={!picked.length} onClick={() => onClean(picked.map((p) => p.row), here, there)}>
        {here && !there ? t(picked.length === 1 ? "Move 1 file to the Recycle Bin" : "Move {n} files to the Recycle Bin", { n: picked.length }) : t("Delete {n} logs", { n: picked.length })}
      </button>
    </>}>
      <div className="log-cgrid">
        <span>{t("From")}</span>
        <div className="log-seg">
          {(["pc", "cloud", "both"] as const).map((v) => <button key={v} type="button" disabled={v !== "pc" && !signedIn} className={from === v ? "on" : ""} onClick={() => setFrom(v)}>{t(v === "pc" ? "This computer" : v === "cloud" ? "Cloud" : "Both")}</button>)}
        </div>
        <span>{t("Logs")}</span>
        <div className="log-seg">
          <button type="button" className={!starred ? "on" : ""} onClick={() => setStarred(false)}>{t("Not starred")}</button>
          <button type="button" className={starred ? "on" : ""} onClick={() => setStarred(true)}>{t("Starred too")}</button>
        </div>
        <span>{t("Boards")}</span>
        <div className="log-seg">
          {(["this", "other", "all"] as const).map((v) => <button key={v} type="button" className={boards === v ? "on" : ""} onClick={() => setBoards(v)}>{t(v === "this" ? "This controller" : v === "other" ? "Other boards" : "All")}</button>)}
        </div>
        <span>{t("Age")}</span>
        <div className="log-seg">
          {(["any", "30", "90"] as const).map((v) => <button key={v} type="button" className={age === v ? "on" : ""} onClick={() => setAge(v)}>{v === "any" ? t("Any") : t("Older than {n} days", { n: v })}</button>)}
        </div>
        <span>{t("Also")}</span>
        <div className="log-also">
          <Opt on={never} onChange={setNever} title={t("Never armed")} />
          <Opt on={short} onChange={setShort} title={t("Armed under")} />
          <input type="number" min={1} max={3600} value={shortS} aria-label={t("Seconds")} onChange={(ev) => setShortS(Math.max(1, Number(ev.target.value) || 1))} /><span className="log-dim">s</span>
          <Opt on={unreadable} onChange={setUnreadable} title={t("Header unreadable")} />
          <Opt on={dupes} onChange={setDupes} title={t("Duplicates")} />
        </div>
      </div>
      <div className="log-ctotal"><b>{t(picked.length === 1 ? "1 log · {size}" : "{n} logs · {size}", { n: picked.length, size: sizeLabel(total) })}</b>{kept ? <span className="log-dim">{t(kept === 1 ? "1 starred log is kept" : "{n} starred logs are kept", { n: kept })}</span> : null}</div>
      <div className="log-clist">
        {picked.slice(0, 40).map((p) => (
          <div key={p.row.key}><b>{p.row.num ?? "—"}</b><span>{p.row.at ? WHEN.format(p.row.at) : "—"}</span><span className="log-dim">{p.why}</span><span className="r log-dim">{sizeLabel(from === "cloud" ? p.row.cloud?.stored_bytes ?? 0 : p.row.size)}</span></div>
        ))}
        {picked.length > 40 ? <div className="log-dim">{t("+ {n} more", { n: picked.length - 40 })}</div> : null}
        {!picked.length ? <div className="log-dim">{t("Nothing matches these filters.")}</div> : null}
      </div>
    </LogDialog>
  );
}
