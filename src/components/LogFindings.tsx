import "./LogFindings.css";
import { useEffect, useState } from "react";
import { useT } from "../i18n/i18n";
import { openAssistant } from "../lib/assistantAsk";
import { LOG_PRESETS, ROVER_LOG_PRESETS, type LogPreset } from "../i18n/starters";
import FINDING_TEXTS from "../lib/findingTexts.json";
import { WHY, type AxisResponse } from "../lib/flightScore";
import { APP_HTTP } from "../mav/link";
import { FloatWindow } from "./FloatWindow";

/** The findings of the local log tools for one stored log (/logs/local rows, /logs/findings), and their window. */

export type Tr = (key: string, vars?: Record<string, string | number>) => string;
export type FlagKind = "crash" | "err" | "fs" | "batt" | "clip";
export type Flag = { kind: FlagKind; count: number; at_s: number; text: string };
export type ToolArgs = { axis?: string; start_us?: number; end_us?: number };
/** A sentence of findingTexts.json with its numbers. `us` is a time in the log, in microseconds. */
type Say = { id: string; vars: Record<string, SayVar> };
type SayVar = string | number | { us: number } | Say | (string | Say)[];
/** The colour of a finding's badge: an "info" is no fault, so it has none of the warning colours. */
export const FINDING_COLOR = { critical: "hot", warning: "amber", info: "plain" } as const;
/** A rule a local log tool fired on this log. `text` is the English of `say`, for the assistant. */
export type Finding = { tool: string; severity: "critical" | "warning" | "info"; kind: string; text: string; say?: Say[]; args: ToolArgs };
export type ToolCall = { tool: string; args: ToolArgs; ok: boolean; error?: string; skipped?: boolean };
export type Findings = { findings: Finding[]; calls: ToolCall[]; response: AxisResponse[] };

export const FLAG_LABEL: Record<FlagKind, string> = { crash: "Crash", err: "Errors", fs: "Failsafe", batt: "Low battery", clip: "Clipping" };
export const HOT = new Set<FlagKind>(["crash", "err"]);
/** The WebTools review each local log tool does (motor balance is ArduLoops' own). Product names stay untranslated. */
const TOOL_LABEL: Record<string, string> = { log_audit: "HardwareReport", log_filter_review: "FilterReview", log_motor_balance: "Motor balance", log_magfit: "MAGFit", log_pid_review: "PIDReview" };
export const toolLabel = (tool: string, t: Tr) => (tool === "log_motor_balance" ? t(TOOL_LABEL[tool]) : TOOL_LABEL[tool] ?? tool);

export function spanText(seconds: number, t: Tr): string {
  const total = Math.max(1, Math.round(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h) return t("{h} h {m} min", { h, m });
  if (m && s) return t("{m} min {s} s", { m, s });
  if (m) return t("{m} min", { m });
  return t("{s} s", { s });
}

/** Axis and interval of a finding: "pitch · 54.0–83.0 s". */
export function argsText(args: ToolArgs, t: Tr): string {
  const parts: string[] = [];
  if (args.axis) parts.push(t(args.axis));
  if (args.start_us != null) parts.push(t("{s} s", { s: `${(args.start_us / 1e6).toFixed(1)}–${args.end_us != null ? (args.end_us / 1e6).toFixed(1) : "…"}` }));
  return parts.join(" · ");
}

function sayText(say: SayVar, t: Tr): string {
  if (typeof say === "string" || typeof say === "number") return String(say);
  if (Array.isArray(say)) return say.map((part) => sayText(part, t)).join(", ");
  if ("us" in say) return spanText(say.us / 1e6, t);
  const phrase = (FINDING_TEXTS as Record<string, string>)[say.id] ?? say.id;
  return t(phrase, Object.fromEntries(Object.entries(say.vars).map(([name, value]) => [name, sayText(value, t)])));
}

/** What a finding says, in the language of the app. */
export const findingText = (f: Finding, t: Tr): string => (f.say?.length ? f.say.map((say) => sayText(say, t)).join(" ") : f.text);

const TUNING_TOOLS = new Set(["log_filter_review", "log_pid_review"]);
const INCIDENT_FLAGS = new Set<FlagKind>(["crash", "fs", "err"]);

/**
 * The presets in the order this log calls for: an incident first after a crash, failsafe or errors; then what the
 * changes since the flight before did; tuning first when tuning rules fired. `changed`: how many parameters differ
 * from the log before of the same board; undefined when there is none, and then there is nothing to compare with.
 */
function presetOrder(flags: Flag[], findings: Finding[], changed?: number): LogPreset[] {
  const incident = flags.some((f) => INCIDENT_FLAGS.has(f.kind));
  const tuning = findings.some((f) => TUNING_TOOLS.has(f.tool));
  const hardware = findings.some((f) => !TUNING_TOOLS.has(f.tool)) || flags.some((f) => f.kind === "batt" || f.kind === "clip");
  const order: LogPreset[] = [];
  if (incident) order.push("incident");
  if (changed) order.push("compare");
  if (tuning) order.push("tuneQuality", "tune");
  if (hardware) order.push("hardware");
  order.push("review", ...(changed == null ? [] : ["compare" as const]), "incident", "tuneQuality", "tune", "hardware");
  return [...new Set(order)];
}

/**
 * Opens the assistant with the log attached and the log presets as one-tap questions; nothing is sent.
 * The backend puts every tool call, its numbers and the findings in the assistant's context
 * (log_tool_results) while the log is attached, so the prompts carry the intent, not the data. `drive`: a log of a rover.
 */
export function askAboutLog(id: string, t: Tr, flags: Flag[] = [], found?: Findings | null, changed?: number, drive = false): void {
  const phrases = drive ? ROVER_LOG_PRESETS : LOG_PRESETS;
  const starters = presetOrder(flags, found?.findings ?? [], changed).map((key) => ({ label: t(phrases[key].label), text: t(phrases[key].text), id: phrases[key].label }));
  openAssistant(starters, id);
}

/** Opens the assistant with the log attached and the question about the flight or drive before it in the composer, not sent. */
export function askToCompare(id: string, t: Tr, drive = false): void {
  const { label, text } = (drive ? ROVER_LOG_PRESETS : LOG_PRESETS).compare;
  openAssistant([], id, t(text), label);
}

type CallDetail = { tool: string; args: ToolArgs & { file?: string }; result: Record<string, any> };
type FindingsDetail = { file: string; findings: Finding[]; calls: CallDetail[] };

/** Why a tool gave nothing, by how its own message for the assistant starts. */
function noResult(error: string | undefined, t: Tr): string {
  if (!error) return t("no result");
  if (/^(The log has no gyro batch|No gyro vibration data)/.test(error)) return t("the log has no gyro records for it");
  if (error.startsWith("The log holds the gyro after the filters only")) return t("the log has the gyro only after the filters");
  if (error.startsWith("The log has no MAG")) return t("the log has no compass records");
  if (/^too few samples.*MANUAL and HOLD/.test(error)) return t("the loop hardly ran: it does not run in MANUAL or HOLD, or while the vehicle stands");
  if (error.startsWith("A rover wrote this log.")) return t("a rover's motors do not hold it up, so there is no thrust balance to measure");
  if (/^(No gyro records in flight|Insufficient armed in-flight|too few samples|no unbroken stretch)/.test(error)) return t("too few records in flight for it");
  if (error.startsWith("No GPS or origin")) return t("the log has no GPS position");
  if (error.startsWith("Singular matrix")) return t("too few turns to calibrate the compass by");
  return error;
}

const r1 = (v: unknown) => (typeof v === "number" ? +v.toFixed(1) : null);

/** The numbers of one tool call that the findings window shows, from the tool's own result. */
function callNumbers(call: CallDetail, t: Tr): string {
  const r = call.result;
  if (r.skipped) return `${t("Not run")}: ${noResult(r.error, t)}`;
  if (r.ok === false) return noResult(r.error, t);
  const parts: string[] = [];
  const add = (label: string, value: unknown, unit = "") => {
    const n = r1(value);
    if (n != null) parts.push(`${t(label)} ${n}${unit}`);
  };
  if (call.tool === "log_audit") {
    if (r.health) parts.push(r.health.score == null ? `${t("Health")}: ${t("Not assessed")}` : `${t("Health")} ${r.health.status} · ${r.health.score}`);
    const v = r.vibrations ?? {};
    const vmax = Math.max(v.vibe_x_max ?? 0, v.vibe_y_max ?? 0, v.vibe_z_max ?? 0);
    if (vmax) parts.push(`${t("Vibration")} ${r1(vmax)} m/s²`);
    add("Vcc min", r.power?.vcc_min, " V");
    add("Battery min", r.power?.battery_min_volt_armed, " V");
  } else if (call.tool === "log_filter_review") {
    add("Noise peak", r.primary_peak_hz, " Hz");
    add("Notch at", r.tracked_notch_hz, " Hz");
    const s = r.simulation ?? {};
    if (s.current_attenuation_db != null) {
      const now = `${r1(s.current_attenuation_db)} dB`;
      parts.push(`${t("Attenuation")} ${r.needs_update ? `${now} → ${r1(s.proposed_attenuation_db)} dB` : now}`);
    }
    if (s.current_phase_delay_ms != null) {
      const now = `${r1(s.current_phase_delay_ms)} ms`;
      parts.push(`${t("Delay at 30 Hz")} ${r.needs_update ? `${now} → ${r1(s.proposed_phase_delay_ms)} ms` : now}`);
    }
  } else if (call.tool === "log_motor_balance") {
    for (const m of r.motors ?? []) parts.push(`M${m.motor} ${m.diff_pct > 0 ? "+" : ""}${r1(m.diff_pct)} %`);
    if (r.motors_count === 4) add("Yaw twist", r.balance?.yaw_twist_pct, " %");
  } else if (call.tool === "log_magfit") {
    if (r.orig_error_mgauss != null) parts.push(`${t("Field error")} ${r1(r.orig_error_mgauss)} → ${r1(r.fit_error_mgauss)} mGauss`);
    add("Coverage", r.coverage_pct, " %");
    if (r.orientation?.logged) parts.push(`COMPASS_ORIENT ${r.orientation.logged}${r.orientation.matches === false ? ` → ${r.orientation.best_fit}` : " ✓"}`);
  } else if (call.tool === "log_pid_review") {
    const why: keyof typeof WHY | undefined = r.unmeasured;
    if (why) return t(WHY[why]);
    const m = r.metrics ?? {};
    add("Overshoot", m.overshoot_pct, " %");
    add("Rise", m.rise_time_ms, " ms");
    add("Phase margin", m.phase_margin_deg, "°");
    add("Gain margin", m.gain_margin_db, " dB");
    add("Bandwidth", m.bandwidth_hz, " Hz");
  }
  return parts.join(" · ") || "—";
}

/** What the findings window shows: the stored log, its scan flags and the findings. Also the payload of its detached window. */
export type FindingsData = { id: string; name: string; flags: Flag[]; findings: Findings | null; pending: boolean; changed?: number; drive?: boolean };

/** One log's flags and findings, with the numbers of each tool call, and the way to the assistant. */
export function FindingsWindow({ data, onClose, detached = false }: { data: FindingsData; onClose: () => void; detached?: boolean }) {
  const t = useT();
  const [detail, setDetail] = useState<FindingsDetail | null>(null);
  const [error, setError] = useState("");
  const version = data.findings ? data.findings.calls.length * 1000 + data.findings.findings.length : -1;
  useEffect(() => {
    if (!data.id || !data.findings) return;
    let stop = false;
    void fetch(`${APP_HTTP}/logs/findings?id=${encodeURIComponent(data.id)}`)
      .then(async (res) => {
        const body = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(body.error || `HTTP ${res.status}`);
        if (!stop) setDetail(body as FindingsDetail);
      })
      .catch((reason: Error) => !stop && setError(reason.message));
    return () => {
      stop = true;
    };
  }, [data.id, version]);
  const findings = data.findings?.findings ?? [];
  const title = t("Log {id} · flags and findings", { id: data.name });
  return (
    <FloatWindow
      title={title}
      className="findings"
      onClose={onClose}
      detached={detached}
      detach={{ kind: "findings", payload: data, title, key: data.id }}
    >
      <div className="log-fd-body">
        {data.flags.length ? (
          <section className="log-fd">
            <h4>{t("Flags")}</h4>
            {data.flags.map((f) => (
              <div className="log-pop-line" key={f.kind}>
                <span className={`log-flag ${HOT.has(f.kind) ? "hot" : "amber"}`}>{t(FLAG_LABEL[f.kind])}{f.count > 1 ? ` ${f.count}` : ""}</span>
                <span>{f.at_s ? `${spanText(f.at_s, t)} · ` : ""}{f.text}</span>
              </div>
            ))}
          </section>
        ) : null}
        <section className="log-fd">
          <h4>{t("Findings of the local log tools")}</h4>
          {data.pending ? <p className="log-dim">{t("The log tools are reading this log…")}</p>
            : !data.findings ? <p className="log-dim">{t("The log tools have not run on this log yet")}</p>
            : !findings.length ? <p className="log-dim">{t("No rule of the log tools fired on this log.")}</p>
            : findings.map((f, i) => (
              <div className="log-pop-line" key={i}>
                <span className={`log-flag ${FINDING_COLOR[f.severity]}`} title={f.tool}>{toolLabel(f.tool, t)}</span>
                <span>{argsText(f.args, t) ? `${argsText(f.args, t)} · ` : ""}{findingText(f, t)}</span>
              </div>
            ))}
        </section>
        {detail?.calls.length ? (
          <section className="log-fd">
            <h4>{t("Tool results")}</h4>
            {detail.calls.map((c, i) => (
              <div className={`log-fd-call${c.result.ok === false ? " off" : ""}`} key={i}>
                <span><b>{toolLabel(c.tool, t)}</b>{argsText(c.args, t) ? ` · ${argsText(c.args, t)}` : ""}<small className="mono">{c.tool}</small></span>
                <span>{callNumbers(c, t)}</span>
              </div>
            ))}
            <p className="log-dim">{t("The assistant gets these results with the log, so it does not run the same tools again.")}</p>
          </section>
        ) : error ? <p className="log-dim">{t(error)}</p> : null}
      </div>
      <footer className="log-fd-foot">
        <button type="button" className="log-act ai" onClick={() => askAboutLog(data.id, t, data.flags, data.findings, data.changed, data.drive)}>✦ {t("Analyze with the assistant")}</button>
      </footer>
    </FloatWindow>
  );
}
