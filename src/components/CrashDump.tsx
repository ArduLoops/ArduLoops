import "./CrashDump.css";
import { useCallback, useEffect, useState } from "react";
import { useT } from "../i18n/i18n";
import { APP_HTTP } from "../mav/link";
import { useStorePicked } from "../mav/view";

type Place = { addr: string; function?: string | null; source?: string | null };
export type CrashInfo = {
  ok: boolean;
  error?: string;
  supported?: boolean;
  present?: boolean;
  bytes?: number;
  exception?: string;
  fault?: string[];
  pc?: Place;
  lr?: Place;
  bfar?: string;
  mmfar?: string;
  stack?: Place[];
  symbols?: boolean;
  elf_missing?: string | null;
  persistent?: string | null;
  crash_catcher_stack_overflow?: boolean;
};

/** Saves the raw dump as the board serves it. */
export async function downloadFile(path: string, name: string): Promise<void> {
  const response = await fetch(`${APP_HTTP}/files/read?path=${encodeURIComponent(path)}&raw=1`);
  if (!response.ok) throw new Error((await response.json().catch(() => ({})))?.error ?? response.statusText);
  const url = URL.createObjectURL(await response.blob());
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

function PlaceRow({ label, place }: { label: string; place?: Place }) {
  if (!place) return null;
  return (
    <div className="cd-place">
      <span className="cd-k">{label}</span>
      <code>{place.addr}</code>
      {place.function ? <b>{place.function}</b> : null}
      {place.source ? <span className="cd-src">{place.source}</span> : null}
    </div>
  );
}

/**
 * The crash dump on the linked board: whether there is one, what fault it records, and the raw file to keep.
 * Reading it takes a file transfer, so it runs when the card opens and on Refresh.
 */
export function CrashDump() {
  const t = useT();
  const linked = useStorePicked((s) => !!s.ok);
  const sitl = useStorePicked((s) => !!s.sitl_running || s.truth_lat != null);
  const [info, setInfo] = useState<CrashInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState("");
  const load = useCallback(() => {
    setBusy(true);
    void fetch(`${APP_HTTP}/crashdump`, { cache: "no-store" })
      .then((r) => r.json())
      .then((v: CrashInfo) => setInfo(v))
      .catch((e: unknown) => setInfo({ ok: false, error: String(e) }))
      .finally(() => setBusy(false));
  }, []);
  useEffect(() => {
    if (linked && !sitl) load();
    else setInfo(null);
  }, [linked, sitl, load]);
  if (!linked || sitl) return null;

  const present = !!info?.present;
  return (
    <>
      <h4 className="sov-sect">{t("Crash dump")}</h4>
      <div className={`cd ${present ? "hot" : ""}`}>
        <div className="cd-head">
          <span className="cd-state">
            {busy && !info
              ? t("Reading @SYS over file transfer…")
              : !info
                ? ""
                : !info.ok
                  ? t("Could not read: {error}", { error: info.error ?? "" })
                  : info.supported === false
                    ? t("This firmware keeps no crash dump in flash.")
                    : present
                      ? t("A crash dump is on the board ({n} bytes): the running firmware faulted and the processor reset.", { n: info.bytes ?? 0 })
                      : t("No crash dump on the board.")}
          </span>
          {present ? (
            <button
              type="button"
              className="frs-btn quiet"
              onClick={() => {
                setSaveError("");
                downloadFile("@SYS/crash_dump.bin", "crash_dump.bin").catch((e: unknown) => setSaveError(String(e)));
              }}
            >
              {t("Download")}
            </button>
          ) : null}
          <button type="button" className="frs-btn quiet" disabled={busy} onClick={load}>{busy ? t("Reading…") : t("Refresh")}</button>
        </div>
        {saveError ? <p className="cd-note hot">{saveError}</p> : null}
        {present && info?.ok ? (
          <>
            <div className="cd-fault">
              <b>{info.exception}</b>
              {info.crash_catcher_stack_overflow ? <span className="cd-tag">{t("stack overflow while dumping")}</span> : null}
              <ul>{(info.fault ?? []).map((line) => <li key={line}>{line}</li>)}</ul>
              {info.bfar ? <span className="cd-k">BFAR <code>{info.bfar}</code></span> : null}
              {info.mmfar ? <span className="cd-k">MMFAR <code>{info.mmfar}</code></span> : null}
            </div>
            <PlaceRow label="PC" place={info.pc} />
            <PlaceRow label="LR" place={info.lr} />
            {info.stack?.length ? (
              <details className="cd-stack">
                <summary>{t("Return-address candidates on the stack: {n}", { n: info.stack.length })}</summary>
                {info.stack.map((p, i) => <PlaceRow key={`${p.addr}-${i}`} label={String(i + 1)} place={p} />)}
              </details>
            ) : null}
            {!info.symbols ? <p className="cd-note">{info.elf_missing ? t(info.elf_missing) : ""} {t("Without the ELF the addresses are only numbers.")}</p> : null}
            <p className="cd-note">{t("Flashing firmware erases the dump, the same build included. Download it first if it is needed for a report.")}</p>
          </>
        ) : null}
        {info?.persistent ? (
          <details className="cd-stack">
            <summary>{t("Fault record kept across the reset (persistent.parm)")}</summary>
            <pre>{info.persistent}</pre>
          </details>
        ) : null}
      </div>
    </>
  );
}
