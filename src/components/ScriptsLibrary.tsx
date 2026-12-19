import "./ScriptsLibrary.css";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import CodeMirror from "@uiw/react-codemirror";
import { StreamLanguage } from "@codemirror/language";
import { lua } from "@codemirror/legacy-modes/mode/lua";
import { RangeSet, StateEffect, StateField, type Text } from "@codemirror/state";
import { Decoration, EditorView, GutterMarker, gutterLineClass, type DecorationSet } from "@codemirror/view";
import { useT } from "../i18n/i18n";
import { getLuaQuote, setLuaQuote, subscribeLuaQuote } from "../luaQuote";
import { addLog } from "../log";
import { setScreenView } from "../lib/setupView";
import { useVehicle } from "../mav/view";
import { APP_HTTP } from "../mav/link";
import { send, writeParam } from "../mav/cmd";
import { usePhone } from "../lib/phone";
import { WorkspaceTabs, type WorkspaceId } from "./WorkspaceTabs";

class QuoteGutter extends GutterMarker {
  elementClass = "cm-lua-quote-gutter";
}

const quoteGutter = new QuoteGutter();
const quoteLine = Decoration.line({ class: "cm-lua-quote" });
const setQuoteLines = StateEffect.define<{ start: number; end: number } | null>();

type QuoteMarks = { start: number; end: number; lines: DecorationSet; gutters: RangeSet<GutterMarker> };

function quoteMarks(doc: Text, start: number, end: number): QuoteMarks | null {
  if (start < 1) return null;
  const from = Math.min(start, doc.lines);
  const to = Math.min(Math.max(start, end), doc.lines);
  const lines = [];
  const gutters = [];
  if (from >= 1) {
    for (let n = from; n <= to; n++) {
      const line = doc.line(n);
      lines.push(quoteLine.range(line.from));
      gutters.push(quoteGutter.range(line.from));
    }
  }
  return {
    start,
    end,
    lines: lines.length ? Decoration.set(lines) : Decoration.none,
    gutters: RangeSet.of(gutters),
  };
}

const quoteField = StateField.define<QuoteMarks | null>({
  create: () => null,
  update(value, tr) {
    let next = value;
    let set = false;
    for (const effect of tr.effects) {
      if (!effect.is(setQuoteLines)) continue;
      set = true;
      next = effect.value ? quoteMarks(tr.state.doc, effect.value.start, effect.value.end) : null;
    }
    if (!set && next && tr.docChanged) next = quoteMarks(tr.state.doc, next.start, next.end);
    return next;
  },
  provide: (field) => [
    EditorView.decorations.compute([field], (state) => state.field(field)?.lines ?? Decoration.none),
    gutterLineClass.compute([field], (state) => state.field(field)?.gutters ?? RangeSet.of([])),
  ],
});

const STARTER = `local function update()
  gcs:send_text(6, "lua: hello")
  return update, 1000
end

return update()
`;

type ScriptFile = { name: string; bytes: number };
type ScriptStatus = {
  linked: boolean;
  params_complete: boolean;
  compiled: boolean;
  enabled: boolean;
  heap: number | null;
  files: ScriptFile[];
  error?: string;
  busy?: boolean;
};

async function readJson<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`${APP_HTTP}${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", ...(init?.headers || {}) },
  });
  const body = (await response.json()) as T & { error?: string };
  if (!response.ok) throw new Error(body.error || `HTTP ${response.status}`);
  return body;
}

function luaName(raw: string): string | null {
  let name = raw.trim();
  if (!name.toLowerCase().endsWith(".lua")) name += ".lua";
  if (name.length > 64 || name.includes("..") || !/^[A-Za-z0-9_-][A-Za-z0-9_.-]*\.lua$/.test(name)) return null;
  return name;
}

/** A 16-px line icon for the script bar. */
function LuaIcon({ d }: { d: string }) {
  return (
    <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
      <path d={d} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function FilesPanelIcon({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M2.2 2.4h11.6v11.2H2.2z" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <path d="M6 2.4v11.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <path
        d={open ? "M10.4 5.8 8.2 8l2.2 2.2" : "M8.2 5.8 10.4 8 8.2 10.2"}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function ScriptsLibrary({
  current,
  ids,
  onWorkspace,
}: {
  current: WorkspaceId;
  ids: WorkspaceId[];
  onWorkspace: (id: WorkspaceId) => void;
}) {
  const t = useT();
  // A phone shows the script list, or one open script with a way back to the list.
  const phone = usePhone();
  const [status, setStatus] = useState<ScriptStatus | null>(null);
  const [err, setErr] = useState("");
  const [loading, setLoading] = useState(false);
  const [reading, setReading] = useState(false);
  const readingRef = useRef(false);
  readingRef.current = reading;
  const [name, setName] = useState("");
  const [draft, setDraft] = useState("");
  const [saved, setSaved] = useState("");
  const [creating, setCreating] = useState("");
  const [askDelete, setAskDelete] = useState(false);
  const [filesOpen, setFilesOpen] = useState(true);
  const [note, setNote] = useState("");
  const dirty = name !== "" && draft !== saved;
  const fileRef = useRef({ name: "", saved: "" });
  fileRef.current = { name, saved };
  const viewRef = useRef<EditorView | null>(null);
  const quote = useSyncExternalStore(subscribeLuaQuote, getLuaQuote, getLuaQuote);
  const vehicle = useVehicle();
  // The assistant sees which file is open; it reads the source with script_read, or from a quote.
  useEffect(() => {
    setScreenView({ view: "lua", vehicle, detail: { file: name, unsaved: dirty } });
  }, [vehicle, name, dirty]);
  useEffect(() => () => setScreenView(null), []);
  const extensions = useMemo(() => [
    StreamLanguage.define(lua),
    quoteField,
    EditorView.updateListener.of((update) => {
      if (readingRef.current) return;
      if (!update.selectionSet && !update.docChanged) return;
      const file = fileRef.current.name;
      if (!file) return;
      const source = update.state.doc.toString();
      const unsaved = source !== fileRef.current.saved;
      const sel = update.state.selection.main;
      if (!sel.empty) {
        const selection = update.state.sliceDoc(sel.from, sel.to);
        if (!selection.trim()) return;
        const startLine = update.state.doc.lineAt(sel.from).number;
        const endLine = update.state.doc.lineAt(Math.max(sel.from, sel.to - 1)).number;
        const next = { name: file, startLine, endLine, selection, body: source, dirty: unsaved };
        const prev = getLuaQuote();
        if (
          prev
          && prev.name === next.name
          && prev.startLine === next.startLine
          && prev.endLine === next.endLine
          && prev.selection === next.selection
          && prev.body === next.body
          && prev.dirty === next.dirty
        ) return;
        setLuaQuote(next);
        return;
      }
      if (!update.docChanged) return;
      const current = getLuaQuote();
      if (!current || current.name !== file || (current.body === source && current.dirty === unsaved)) return;
      setLuaQuote({ ...current, body: source, dirty: unsaved });
    }),
  ], []);

  useEffect(() => {
    const current = getLuaQuote();
    if (current && current.name !== name) setLuaQuote(null);
  }, [name]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view?.dom.isConnected) return;
    const range = quote && quote.name === name ? { start: quote.startLine, end: quote.endLine } : null;
    const held = view.state.field(quoteField);
    if (!range && !held) return;
    if (range && held && held.start === range.start && held.end === range.end) return;
    view.dispatch({ effects: setQuoteLines.of(range) });
  }, [quote, name]);

  async function loadList(): Promise<ScriptStatus | null> {
    const next = await readJson<ScriptStatus>("/scripts");
    if (next.busy) return null;
    setStatus(next);
    setErr(next.error || "");
    return next;
  }

  async function openFile(file: string, body?: string) {
    setAskDelete(false);
    setNote("");
    if (body != null) {
      setName(file);
      setDraft(body);
      setSaved("");
      return;
    }
    const previous = { name, draft, saved };
    setReading(true);
    setName(file);
    setDraft("");
    setSaved("");
    try {
      const loaded = await readJson<{ body: string }>(`/scripts/file?name=${encodeURIComponent(file)}`);
      setDraft(loaded.body);
      setSaved(loaded.body);
    } catch (error) {
      setName(previous.name);
      setDraft(previous.draft);
      setSaved(previous.saved);
      throw error;
    } finally {
      setReading(false);
    }
  }

  useEffect(() => {
    let stop = false;
    setLoading(true);
    loadList()
      .catch((error: Error) => { if (!stop) setErr(error.message); })
      .finally(() => { if (!stop) setLoading(false); });
    send({ op: "param_read", name: "SCR_ENABLE" });
    send({ op: "param_read", name: "SCR_HEAP_SIZE" });
    let pending = false;
    const timer = window.setInterval(() => {
      if (stop || pending) return;
      pending = true;
      loadList()
        .catch(() => {})
        .finally(() => {
          pending = false;
        });
    }, 3000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, []);

  function pick(file: string) {
    if (reading || file === name) return;
    if (dirty && !window.confirm(t("Discard unsaved changes?"))) return;
    openFile(file).catch((error: Error) => setErr(error.message));
  }

  function closeFile() {
    if (dirty && !window.confirm(t("Discard unsaved changes?"))) return;
    setName("");
    setDraft("");
    setSaved("");
    setAskDelete(false);
  }

  async function onCreate() {
    const file = luaName(creating);
    if (!file) {
      setErr(t("Script name must end with .lua"));
      return;
    }
    if (status?.files.some((item) => item.name === file)) {
      setCreating("");
      pick(file);
      return;
    }
    setCreating("");
    setErr("");
    await openFile(file, STARTER);
  }

  async function onSave() {
    if (!name) return;
    setErr("");
    try {
      await readJson("/scripts/file", { method: "POST", body: JSON.stringify({ name, body: draft }) });
      setSaved(draft);
      setNote(t("Saved. Reload scripting so the vehicle runs this file."));
      addLog(t("Write {name}", { name }), "cmd");
      await loadList();
    } catch (error) {
      setErr(error instanceof Error ? error.message : t("Could not load scripts"));
    }
  }

  async function onDelete() {
    if (!name) return;
    setErr("");
    try {
      await readJson("/scripts/delete", { method: "POST", body: JSON.stringify({ name }) });
      addLog(t("Delete {name}", { name }), "cmd");
      setName("");
      setDraft("");
      setSaved("");
      setAskDelete(false);
      setNote("");
      await loadList();
    } catch (error) {
      setErr(error instanceof Error ? error.message : t("Could not load scripts"));
    }
  }

  async function onReload() {
    setErr("");
    try {
      await readJson("/scripts/restart", { method: "POST", body: "{}" });
      setNote(t("Scripting reloaded."));
      addLog(t("Reload Lua scripting"), "cmd");
    } catch (error) {
      setErr(error instanceof Error ? error.message : t("Could not load scripts"));
    }
  }

  async function onEnable() {
    setErr("");
    const refused = await writeParam("SCR_ENABLE", 1);
    if (refused) {
      setErr(refused);
      return;
    }
    addLog(t("Enable scripting"), "cmd");
    setNote(t("Turn scripting on, then restart the vehicle. The engine starts at boot."));
    window.setTimeout(() => { loadList().catch(() => {}); }, 600);
  }

  const ready = status?.linked && status.compiled && status.enabled;
  const heap = status?.heap != null ? t("Heap {kb} KB", { kb: Math.round(status.heap / 1024) }) : "";
  function refresh() {
    setLoading(true);
    loadList().finally(() => setLoading(false));
  }
  const barNote = err === "File transfer is busy" ? t("File transfer is busy") : err;
  const editor = (
    <div className={`lua-editor${reading ? " busy" : ""}`}>
      <CodeMirror
        value={draft}
        height="100%"
        theme="dark"
        extensions={extensions}
        basicSetup
        editable={!reading}
        readOnly={reading}
        onCreateEditor={(view) => { viewRef.current = view; }}
        onChange={setDraft}
      />
    </div>
  );
  const createForm = (
    <form className="lua-name" onSubmit={(ev) => { ev.preventDefault(); void onCreate(); }}>
      <input value={creating} onChange={(ev) => setCreating(ev.target.value)} placeholder={t("Script name")} aria-label={t("Script name")} autoFocus spellCheck={false} />
      <button type="submit">{t("Create")}</button>
    </form>
  );
  const deleteAsk = (
    <div className="lua-ask">
      <span>{t("Delete {name}?", { name })}</span>
      <button type="button" onClick={() => setAskDelete(false)}>{t("Cancel")}</button>
      <button type="button" className="cyan" onClick={() => void onDelete()}>{t("Delete")}</button>
    </div>
  );

  return (
    <section className="scope work scripts">
      <div className="work-bar">
        <WorkspaceTabs current={current} ids={ids} onSelect={onWorkspace} />
        {barNote ? <span className="lua-bar-note" title={barNote}>{barNote}</span> : null}
        {phone && ready ? null : (
          <button type="button" className="firmware-refresh" onClick={refresh} disabled={loading}>
            {loading ? t("Refreshing…") : t("Refresh")}
          </button>
        )}
      </div>
      {!status?.linked ? <p className="lua-lead">{t("Connect a vehicle to read its scripts.")}</p> : null}
      {status?.linked && !status.params_complete && !status.compiled ? <p className="lua-lead">{t("Waiting for parameters…")}</p> : null}
      {status?.linked && status.params_complete && !status.compiled ? <p className="lua-lead">{t("This firmware has no Lua scripting.")}</p> : null}
      {status?.linked && status.compiled && !status.enabled ? (
        <div className="lua-lead">
          <p>{t("Scripting is off")}</p>
          <p>{t("Turn scripting on, then restart the vehicle. The engine starts at boot.")}</p>
          <button type="button" className="cyan" onClick={() => void onEnable()}>{t("Enable scripting")}</button>
        </div>
      ) : null}
      {ready && phone ? (
        name ? (
          <div className="lua-phone">
            <div className="lua-phone-bar">
              <button type="button" className="lua-back" onClick={closeFile}>
                <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M7.5 2.5 4 6l3.5 3.5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
                {t("Scripts")}
              </button>
              <b className="lua-phone-name" title={name}>{name}{reading ? <i className="lua-spin" role="status" aria-label={t("Refreshing…")} /> : null}</b>
              <button type="button" className={dirty ? "cyan" : undefined} disabled={!dirty} onClick={() => void onSave()}>{t("Save")}</button>
              <button
                type="button"
                className="lua-icon"
                disabled={!status.files.some((file) => file.name === name)}
                onClick={() => setAskDelete(true)}
                title={t("Delete")}
                aria-label={t("Delete")}
              >
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round" /></svg>
              </button>
            </div>
            {askDelete ? deleteAsk : null}
            {note ? <p className="lua-lead">{note}</p> : null}
            {editor}
          </div>
        ) : (
          <div className="lua-phone">
            <div className="lua-phone-bar">
              <b>{t("Scripts")} <small>{status.files.length}</small></b>
              <button
                type="button"
                className="lua-icon"
                onClick={refresh}
                disabled={loading}
                title={loading ? t("Refreshing…") : t("Refresh")}
                aria-label={loading ? t("Refreshing…") : t("Refresh")}
              >
                <svg viewBox="0 0 12 12" width="13" height="13" aria-hidden="true"><path d="M9.8 4.2A4 4 0 1 0 10 7M10 1.8v2.6H7.4" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" /></svg>
              </button>
              {creating !== "" ? createForm : (
                <button type="button" className="cyan" onClick={() => setCreating("hello.lua")}>+ {t("New script")}</button>
              )}
            </div>
            {note ? <p className="lua-lead">{note}</p> : null}
            {status.files.length ? (
              <ul className="lua-phone-list">
                {status.files.map((file) => (
                  <li key={file.name}>
                    <button type="button" disabled={reading} onClick={() => pick(file.name)}>
                      <span>{file.name}</span>
                      <small>{t("{bytes} B", { bytes: file.bytes })}</small>
                      <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M4.5 2.5 8 6 4.5 9.5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
                    </button>
                  </li>
                ))}
              </ul>
            ) : <p className="work-empty">{t("No scripts yet.")}</p>}
            <button type="button" className="lua-phone-reload" onClick={() => void onReload()}>{t("Reload scripts")}</button>
          </div>
        )
      ) : ready ? (
        <div className={`split lua-split${filesOpen ? "" : " shut"}`}>
          <nav className={`side-nav${filesOpen ? "" : " shut"}`} aria-label={t("lua")}>
            <div className="lua-files-head">
              {filesOpen ? <b>{t("Scripts")}</b> : null}
              <button
                type="button"
                className="lua-files-toggle"
                aria-label={filesOpen ? t("Hide scripts") : t("Show scripts")}
                aria-expanded={filesOpen}
                title={filesOpen ? t("Hide scripts") : t("Show scripts")}
                onClick={() => setFilesOpen((open) => !open)}
              >
                <FilesPanelIcon open={filesOpen} />
              </button>
            </div>
            {filesOpen ? status.files.map((file) => (
              <button key={file.name} type="button" className={file.name === name ? "on" : undefined} disabled={reading} onClick={() => pick(file.name)}>
                <span>{file.name}</span>
                <small>{t("{bytes} B", { bytes: file.bytes })}</small>
              </button>
            )) : null}
            {filesOpen && status.files.length === 0 ? <p className="work-empty">{t("No scripts yet.")}</p> : null}
          </nav>
          <div className="param-main lua-main">
            <div className="table-tools lua-bar">
              <b className="lua-file">
                {name || t("lua")}
                {dirty ? <i className="lua-dirty" title={t("Unsaved changes")} aria-label={t("Unsaved changes")} /> : null}
                {reading ? <i className="lua-spin" role="status" aria-label={t("Refreshing…")} /> : null}
              </b>
              {heap ? <span className="lua-heap" title={t("Lua heap (SCR_HEAP_SIZE)")}>{heap}</span> : null}
              <span className="lua-acts">
                {creating !== "" ? createForm : (
                  <button type="button" className="lua-act" onClick={() => setCreating("hello.lua")}><LuaIcon d="M8 3.5v9M3.5 8h9" />{t("New script")}</button>
                )}
                <button type="button" className="lua-act icon" title={t("Reload scripts")} aria-label={t("Reload scripts")} onClick={() => void onReload()}>
                  <LuaIcon d="M12.6 6.2A4.6 4.6 0 1 1 11.4 3.6M11.2 1.8v2.6h2.6" />
                </button>
                {askDelete ? (
                  <span className="lua-ask">
                    {t("Delete {name}?", { name })}
                    <button type="button" className="lua-act" onClick={() => setAskDelete(false)}>{t("Cancel")}</button>
                    <button type="button" className="lua-act hot" onClick={() => void onDelete()}>{t("Delete")}</button>
                  </span>
                ) : (
                  <button
                    type="button"
                    className="lua-act icon del"
                    title={t("Delete")}
                    aria-label={t("Delete")}
                    disabled={!name || !status.files.some((file) => file.name === name)}
                    onClick={() => setAskDelete(true)}
                  >
                    <LuaIcon d="M4 4.2h8M6.2 4.2V3h3.6v1.2M5.2 6v6.2h5.6V6" />
                  </button>
                )}
                <button type="button" className={`lua-act save${dirty ? " ready" : ""}`} disabled={!name || !dirty} onClick={() => void onSave()}>{t("Save")}</button>
              </span>
            </div>
            <div className="lua-body">
              {note ? <p className="lua-lead">{note}</p> : null}
              {name ? editor : <p className="work-empty">{t("Select a script from the list, or create a new one.")}</p>}
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
