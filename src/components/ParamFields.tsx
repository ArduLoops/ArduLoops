import "./ParamFields.css";
import { useT } from "../i18n/i18n";
import type { ParamDoc } from "../lib/paramMeta";
import { FieldAsk, pnum, type Draft } from "./OutputSetup";

type Docs = Record<string, ParamDoc | undefined>;

/** @RebootRequired in AP_SerialManager.cpp. */
export const PORT_PARAMS = Array.from({ length: 10 }, (_, i) => `SERIAL${i}_PROTOCOL`);

/** One parameter drawn from the firmware's own documentation: its name there, and a list when its values are named. */
export function DocField({ draft, name, doc, label, units }: { draft: Draft; name: string; doc?: ParamDoc; label?: string; units?: string }) {
  const value = draft.value(name);
  if (value == null) return null;
  const options = Object.entries(doc?.values ?? {}).map(([code, text]) => [Number(code), text] as [number, string]).sort((a, b) => a[0] - b[0]);
  if (options.length && !options.some(([code]) => code === value)) options.push([value, String(value)]);
  const unit = units ?? doc?.units;
  return (
    <label className="ops-field" title={doc?.doc}>
      <span className="ops-field-copy"><b>{label ?? (doc?.human || name)}</b><span>{name}</span></span>
      <FieldAsk name={name} />
      {options.length ? (
        <select value={value} onChange={(e) => draft.set(name, Number(e.target.value))}>
          {options.map(([code, text]) => <option key={code} value={code}>{text}</option>)}
        </select>
      ) : (
        <span className="ops-num">
          <input
            type="number"
            step="any"
            value={value}
            style={{ width: 74 }}
            onChange={(e) => {
              const n = Number(e.target.value);
              if (e.target.value !== "" && Number.isFinite(n)) draft.set(name, n);
            }}
          />
          {unit ? <i>{unit}</i> : null}
        </span>
      )}
    </label>
  );
}

/** The serial ports this board has. SERIAL0 is the USB port on most boards, so it is not offered. */
export function serialPorts(params: Record<string, number>): number[] {
  return PORT_PARAMS.map((_, n) => n).filter((n) => n > 0 && pnum(params, PORT_PARAMS[n]) != null);
}

/** The port that speaks a protocol in the draft. */
export function portOf(params: Record<string, number>, draft: Draft, protocol: number): number | undefined {
  return serialPorts(params).find((n) => draft.value(PORT_PARAMS[n]) === protocol);
}

/** Takes a protocol off its port. A port picked a moment ago gets its own protocol back; one that held it on the board is freed. */
export function freePort(params: Record<string, number>, draft: Draft, protocol: number) {
  const port = portOf(params, draft, protocol);
  if (port == null) return;
  const own = pnum(params, PORT_PARAMS[port]);
  draft.set(PORT_PARAMS[port], own == null || own === protocol ? -1 : own);
}

/** Which serial port a device is wired to: gives that port the protocol, and says when the port has another use. */
export function PortField({ draft, params, docs, protocol, label, none }: {
  draft: Draft;
  params: Record<string, number>;
  docs: Docs;
  protocol: number;
  label: string;
  /** What it means that no port has this protocol. */
  none: string;
}) {
  const t = useT();
  const current = portOf(params, draft, protocol);
  const was = current != null ? pnum(params, PORT_PARAMS[current]) : null;
  const nameOf = (n: number, value: number | null) => (value == null ? "" : docs[PORT_PARAMS[n]]?.values?.[String(value)] ?? String(value));
  return (
    <div className="pf-port">
      <label className="ops-field">
        <span className="ops-field-copy"><b>{label}</b><span>{`SERIALn_PROTOCOL ${protocol}`}</span></span>
        <select
          value={current ?? ""}
          onChange={(e) => {
            freePort(params, draft, protocol);
            draft.set(PORT_PARAMS[Number(e.target.value)], protocol);
          }}
        >
          <option value="" disabled>{t("Choose a port")}</option>
          {serialPorts(params).map((n) => <option key={n} value={n}>{`SERIAL${n} · ${nameOf(n, pnum(params, PORT_PARAMS[n]))}`}</option>)}
        </select>
      </label>
      {current == null ? <div className="frs-note warn">{none}</div> : null}
      {current != null && was != null && was !== protocol && was !== -1 ? (
        <div className="frs-note warn">{t("{port} is used for {what} now. Saving replaces that.", { port: `SERIAL${current}`, what: nameOf(current, was) })}</div>
      ) : null}
    </div>
  );
}
