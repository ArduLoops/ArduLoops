import "./SitlLaunchStep.css";
import { useState } from "react";
import { useT } from "../i18n/i18n";
import type { SitlLaunchFile, SitlLaunchInfo } from "../lib/sitlLaunch";
import { PLANE_OPTIONS, sitlModel } from "../lib/sitlModels";
import { CodeView, type CodeLang } from "./CodeView";

/** The settings of a run in the shape `sitl_start` takes, the model file as an object. */
function settingsOf(info: SitlLaunchInfo): Record<string, unknown> {
  const text = info.files.find((f) => f.name === "model.json")?.text;
  let modelJson: unknown = null;
  try {
    modelJson = text ? JSON.parse(text) : null;
  } catch {
    modelJson = text ?? null;
  }
  return {
    vehicle: info.vehicle,
    model: info.model,
    options: info.options,
    model_json: modelJson,
    home: info.home,
    speedup: info.speedup,
    wipe: info.wipe,
    engine: info.engine,
  };
}

/** JSON indented; anything else as it is. */
function pretty(file: SitlLaunchFile): string {
  if (!file.name.endsWith(".json")) return file.text;
  try {
    return JSON.stringify(JSON.parse(file.text), null, 2);
  } catch {
    return file.text;
  }
}

function langOf(name: string): CodeLang {
  return name.endsWith(".json") ? "json" : "parm";
}

function saveText(name: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain;charset=utf-8" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

function CopyIcon() {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <rect x="5.4" y="5.4" width="7.8" height="7.8" rx="1.6" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <path d="M10.6 5.4V4.2a1.4 1.4 0 0 0-1.4-1.4H4.2a1.4 1.4 0 0 0-1.4 1.4v5a1.4 1.4 0 0 0 1.4 1.4h1.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M3.4 8.4 6.6 11.4 12.6 4.8" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function SaveIcon() {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M8 2.6v7.2M4.8 6.8 8 10l3.2-3.2M3 12.8h10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

/** An icon button; `tag` is a short word after the icon, such as JSON, when one card has more than one copy. */
function CopyButton({ text, label, tag }: { text: string; label: string; tag?: string }) {
  const t = useT();
  const [done, setDone] = useState(false);
  const name = done ? t("Copied") : t(label);
  return (
    <button
      type="button"
      className={`sls-ico${done ? " done" : ""}`}
      title={name}
      aria-label={name}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(text);
          setDone(true);
          window.setTimeout(() => setDone(false), 1400);
        } catch {
          /* clipboard unavailable */
        }
      }}
    >
      {done ? <CheckIcon /> : <CopyIcon />}
      {tag ? <span>{tag}</span> : null}
    </button>
  );
}

/** What the running simulation was started with: its settings, the command, and every file it reads, in full. */
export function SitlLaunchStep({ info, running }: { info: SitlLaunchInfo | null; running: boolean }) {
  const t = useT();
  if (!info) return <div className="frs-note info">{t("No simulation has been started from this app yet.")}</div>;
  const model = sitlModel(info.vehicle, info.model);
  const modelName = model ? (info.vehicle === "plane" ? t(model.label) : model.label) : info.model;
  const opts = info.options.map((o) => t(PLANE_OPTIONS.find((p) => p.suffix === o)?.label ?? o));
  const settings = JSON.stringify(settingsOf(info), null, 2);
  const shellLang: CodeLang = info.command.startsWith("Set-Location") ? "powershell" : "shell";
  const stamp = new Date(info.started_ms);
  const rows: [string, string][] = [
    [t("Vehicle"), info.vehicle === "plane" ? t("Plane") : t("Copter")],
    [t("Physics"), `${modelName} · -M${info.model_arg}`],
    ...(opts.length ? ([[t("Options"), opts.join(", ")]] as [string, string][]) : []),
    [t("Build"), info.engine === "wasm" ? "WebAssembly" : t("native")],
    [t("home"), info.home],
    [t("speedup"), `${info.speedup}×`],
    [t("Wipe"), info.wipe ? t("yes · parameters erased at start") : t("no")],
    [t("Started"), stamp.toLocaleString()],
  ];
  const base = `sitl-${info.vehicle}-${info.model}`;

  return (
    <div className="frs sls">
      {!running ? <div className="frs-note info">{t("This simulation has stopped. Below is what it was started with.")}</div> : null}
      <section className="ms-card">
        <div className="ms-card-head">
          <b>{t("Settings")}</b>
          <span className="sls-acts">
            <CopyButton text={settings} label="Copy as JSON" tag="JSON" />
          </span>
        </div>
        <dl className="sls-grid">
          {rows.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      </section>

      <section className="ms-card">
        <div className="ms-card-head">
          <b>{t("Command")}</b>
          <span className="sls-acts">
            {info.command ? <CopyButton text={info.command} label="Copy command" tag={t("command")} /> : null}
            <CopyButton text={info.args.join(" ")} label="Copy arguments" tag={t("arguments")} />
          </span>
        </div>
        {info.command ? (
          <CodeView value={info.command} lang={shellLang} />
        ) : (
          <>
            <span className="sls-note">{t("The WebAssembly build runs in a window of this app; there is no shell command. {program} gets these arguments:", { program: info.program })}</span>
            <CodeView value={info.args.join("\n")} lang="shell" />
          </>
        )}
        {info.cwd ? <span className="sls-note">{t("Working folder: {path}", { path: info.cwd })}</span> : null}
      </section>

      {info.files.map((file) => {
        const text = pretty(file);
        return (
          <section className="ms-card" key={file.name}>
            <div className="ms-card-head">
              <b className="sls-file">{file.name}</b>
              <span className="sls-acts">
                <CopyButton text={text} label="Copy" />
                <button type="button" className="sls-ico" title={t("Save to disk")} aria-label={t("Save to disk")} onClick={() => saveText(`${base}-${file.name}`, text)}>
                  <SaveIcon />
                </button>
              </span>
            </div>
            {file.path ? <span className="sls-note">{file.path}</span> : null}
            <span className="sls-note">
              {file.name.endsWith(".json")
                ? t("The model file: the physics reads it at start.")
                : t("Defaults for a fresh EEPROM (--defaults). A value the EEPROM already holds stays.")}
            </span>
            <CodeView value={text} lang={langOf(file.name)} />
          </section>
        );
      })}
      {!info.files.length ? <span className="sls-note">{t("No model file and no defaults: the built-in physics with the parameters already in the EEPROM.")}</span> : null}
    </div>
  );
}
