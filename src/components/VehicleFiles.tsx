import "./VehicleFiles.css";
import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "../i18n/i18n";
import { APP_HTTP } from "../mav/link";
import { useStorePicked } from "../mav/view";
import { downloadFile } from "./CrashDump";

type Entry = { name: string; kind: "file" | "dir"; bytes: number; probed?: boolean };
type Listing = { ok: boolean; path?: string; entries?: Entry[]; root_fs?: boolean; error?: string };
type Opened = { path: string; text?: string; bytes?: number; data?: string; error?: string };

function join(dir: string, name: string): string {
  if (dir === "/" || dir === "") return name.startsWith("@") ? name : `/${name}`;
  return `${dir.replace(/\/$/, "")}/${name}`;
}

function parent(path: string): string {
  const at = path.replace(/\/$/, "").lastIndexOf("/");
  return at <= 0 ? "/" : path.slice(0, at);
}

function size(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(2)} MB`;
}

function hexHead(b64: string): string {
  const raw = atob(b64);
  const lines: string[] = [];
  for (let i = 0; i < Math.min(raw.length, 512); i += 16) {
    const row = Array.from(raw.slice(i, i + 16), (c) => c.charCodeAt(0).toString(16).padStart(2, "0")).join(" ");
    lines.push(`${i.toString(16).padStart(6, "0")}  ${row}`);
  }
  return lines.join("\n");
}

/**
 * The files the linked vehicle serves over MAVLink file transfer: the SD card or flash filesystem when the board has
 * one, and ArduPilot's own @SYS, @ROMFS, @PARAM and @MISSION.
 */
export function VehicleFiles() {
  const t = useT();
  const linked = useStorePicked((s) => !!s.ok);
  const [dir, setDir] = useState("/");
  const [listing, setListing] = useState<Listing | null>(null);
  const [busy, setBusy] = useState(false);
  const [opened, setOpened] = useState<Opened | null>(null);
  const [notice, setNotice] = useState("");
  const upload = useRef<HTMLInputElement>(null);

  const list = useCallback((path: string) => {
    setBusy(true);
    setNotice("");
    void fetch(`${APP_HTTP}/files?path=${encodeURIComponent(path)}`, { cache: "no-store" })
      .then((r) => r.json())
      .then((v: Listing) => setListing(v))
      .catch((e: unknown) => setListing({ ok: false, error: String(e) }))
      .finally(() => setBusy(false));
  }, []);
  useEffect(() => {
    if (linked) list(dir);
  }, [linked, dir, list]);

  async function open(path: string) {
    setOpened({ path });
    try {
      const v = (await fetch(`${APP_HTTP}/files/read?path=${encodeURIComponent(path)}`).then((r) => r.json())) as Opened & { ok?: boolean };
      setOpened(v.ok === false ? { path, error: v.error } : { ...v, path });
    } catch (e) {
      setOpened({ path, error: String(e) });
    }
  }

  async function post(route: string, body: object): Promise<boolean> {
    const v = (await fetch(`${APP_HTTP}${route}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }).then((r) => r.json())) as { ok?: boolean; error?: string };
    if (v.ok === false) setNotice(v.error ?? t("The vehicle refused"));
    return v.ok !== false;
  }

  if (!linked) return <div className="frs-note info">{t("Connect a vehicle to see its files.")}</div>;

  const entries = listing?.entries ?? [];
  const crumbs = dir === "/" ? [] : dir.split("/").filter(Boolean);
  const writable = !dir.startsWith("@") && dir !== "/";
  return (
    <div className="vf">
      <div className="vf-list">
        <div className="vf-bar">
          <button type="button" className="vf-crumb" onClick={() => setDir("/")}>/</button>
          {crumbs.map((part, i) => {
            const path = (dir.startsWith("/") ? "/" : "") + crumbs.slice(0, i + 1).join("/");
            return (
              <button key={path} type="button" className="vf-crumb" onClick={() => setDir(path)}>{part}</button>
            );
          })}
          <span className="vf-grow" />
          {writable ? (
            <>
              <button type="button" className="frs-btn quiet" onClick={() => upload.current?.click()}>{t("Upload")}</button>
              <input
                ref={upload}
                type="file"
                hidden
                onChange={async (ev) => {
                  const file = ev.target.files?.[0];
                  ev.target.value = "";
                  if (!file) return;
                  const bytes = new Uint8Array(await file.arrayBuffer());
                  let bin = "";
                  bytes.forEach((b) => (bin += String.fromCharCode(b)));
                  if (await post("/files/write", { path: join(dir, file.name), base64: btoa(bin) })) list(dir);
                }}
              />
            </>
          ) : null}
          <button type="button" className="frs-btn quiet" disabled={busy} onClick={() => list(dir)}>{busy ? t("Reading…") : t("Refresh")}</button>
        </div>
        {listing && !listing.ok ? <div className="frs-note warn">{listing.error}</div> : null}
        {listing?.root_fs === false ? <p className="vf-note">{t("This board has no SD card or flash filesystem: only ArduPilot's own filesystems answer.")}</p> : null}
        {notice ? <div className="frs-note warn">{notice}</div> : null}
        <div className="vf-rows">
          {dir !== "/" ? (
            <button type="button" className="vf-row dir" onClick={() => setDir(parent(dir))}>
              <span className="vf-ico">↰</span><span className="vf-name">..</span>
            </button>
          ) : null}
          {entries.map((e) => {
            const path = join(dir, e.name);
            return (
              <button
                key={e.name}
                type="button"
                className={`vf-row ${e.kind}${opened?.path === path ? " on" : ""}`}
                onClick={() => (e.kind === "dir" ? setDir(path) : void open(path))}
              >
                <span className="vf-ico">{e.kind === "dir" ? "▸" : "·"}</span>
                <span className="vf-name">{e.name}</span>
                {e.kind === "file" ? <span className="vf-size">{size(e.bytes)}</span> : null}
              </button>
            );
          })}
          {listing?.ok && !entries.length ? <p className="vf-note">{t("Empty directory.")}</p> : null}
        </div>
      </div>
      <div className="vf-view">
        {opened ? (
          <>
            <div className="vf-bar">
              <code className="vf-path">{opened.path}</code>
              <span className="vf-grow" />
              <button type="button" className="frs-btn quiet" onClick={() => downloadFile(opened.path, opened.path.split("/").pop() || "file").catch((e: unknown) => setNotice(String(e)))}>{t("Download")}</button>
              {!opened.path.startsWith("@") ? (
                <button
                  type="button"
                  className="frs-btn quiet"
                  onClick={async () => {
                    if (!window.confirm(t("Delete {path} from the vehicle?", { path: opened.path }))) return;
                    if (await post("/files/remove", { path: opened.path })) {
                      setOpened(null);
                      list(dir);
                    }
                  }}
                >
                  {t("Delete")}
                </button>
              ) : null}
            </div>
            {opened.error ? <div className="frs-note warn">{opened.error}</div> : null}
            {opened.text != null ? <pre className="vf-text">{opened.text}</pre> : null}
            {opened.data != null ? (
              <>
                <p className="vf-note">{t("Binary file, {size}. The first 512 bytes:", { size: size(opened.bytes ?? 0) })}</p>
                <pre className="vf-text">{hexHead(opened.data)}</pre>
              </>
            ) : null}
            {opened.text == null && opened.data == null && !opened.error ? <p className="vf-note">{t("Reading…")}</p> : null}
          </>
        ) : (
          <p className="vf-note">{t("Open a file to see it here. @SYS files are made by the firmware when read: threads, task timing, memory, serial ports.")}</p>
        )}
      </div>
    </div>
  );
}
