import "./BoardMemory.css";
import { useEffect, useMemo, useState } from "react";
import { useT } from "../i18n/i18n";
import { APP_HTTP } from "../mav/link";
import { usePicked } from "../mav/view";
import { RAM_FLAG, boardMemory, type BoardMemory as Memory, type FlashPart } from "../lib/boardMemory";
import { useLinkedBoardDoc } from "./BoardDoc";

type T = ReturnType<typeof useT>;

function kb(t: T, n: number): string {
  return n >= 1024 && n % 1024 === 0 ? t("{n} MB", { n: n / 1024 }) : t("{n} KB", { n: Math.round(n) });
}

const PART_LABEL: Record<FlashPart["kind"], string> = {
  boot: "Bootloader",
  storage: "Parameter pages",
  app: "Firmware",
  end: "Reserved",
};

/** The firmware image size of the running build, when the app built or downloaded it (firmware library). */
function useRunningImageKb(board: string): number | null {
  const [size, setSize] = useState<number | null>(null);
  useEffect(() => {
    const ac = new AbortController();
    void fetch(`${APP_HTTP}/firmware-library`, { cache: "no-store", signal: ac.signal })
      .then((r) => (r.ok ? r.json() : null))
      .then((v: { artifacts?: { running?: boolean; image_size?: number | null }[] } | null) => {
        const bytes = v?.artifacts?.find((a) => a.running)?.image_size;
        setSize(bytes ? bytes / 1024 : null);
      })
      .catch(() => {});
    return () => ac.abort();
  }, [board]);
  return size;
}

function FlashBar({ mem, imageKb }: { mem: Memory; imageKb: number | null }) {
  const t = useT();
  const total = mem.flashKb ?? 1;
  const app = mem.flash.find((p) => p.kind === "app");
  const used = imageKb != null && app ? Math.min(imageKb, app.kb) : null;
  const crash = mem.crashDump.flash && !!app;
  return (
    <div className="bm-row">
      <div className="bm-row-head">
        <b>{t("Internal flash")}</b>
        <span>{kb(t, total)}</span>
      </div>
      <div className="bm-bar">
        {mem.flash.map((p) => (
          <span
            key={p.fromKb}
            className={`bm-seg bm-${p.kind}`}
            style={{ flexGrow: p.kb }}
            title={`${t(PART_LABEL[p.kind])}: ${kb(t, p.kb)} · 0x${(0x08000000 + p.fromKb * 1024).toString(16)}`}
          >
            {p.kind === "app" && used != null ? <i className="bm-used" style={{ width: `${(used / p.kb) * 100}%` }} /> : null}
            {p.kind === "app" && used != null && crash ? <i className="bm-crash" style={{ left: `${(used / p.kb) * 100}%` }} title={t("Crash dump area: the free flash after the image")} /> : null}
          </span>
        ))}
      </div>
      <div className="bm-legend">
        {mem.flash.map((p) => (
          <span key={p.fromKb} className={`bm-key bm-${p.kind}`}>
            <i />
            {t(PART_LABEL[p.kind])} {kb(t, p.kb)}
            {p.kind === "app" && used != null ? <em>{t("image {used}, free {free}", { used: kb(t, used), free: kb(t, p.kb - used) })}</em> : null}
          </span>
        ))}
        {crash && used != null ? <span className="bm-key bm-crashkey"><i />{t("Crash dump area {n}", { n: kb(t, app!.kb - used) })}</span> : null}
      </div>
      {app && used == null ? (
        <p className="bm-note">{t("The board does not report its firmware size. It shows here when the running build came from the firmware library.")}</p>
      ) : null}
      {crash ? (
        <p className="bm-note">{t("A crash dump is written into the free part of the firmware area, after the image. Flashing firmware erases it.")}</p>
      ) : null}
    </div>
  );
}

function RamBar({ mem, freeKb }: { mem: Memory; freeKb: number | null }) {
  const t = useT();
  const usedPct = freeKb != null && mem.ramKb ? Math.max(0, Math.min(100, (1 - freeKb / mem.ramKb) * 100)) : null;
  return (
    <div className="bm-row">
      <div className="bm-row-head">
        <b>{t("RAM")}</b>
        <span>{kb(t, mem.ramKb)}</span>
        {freeKb != null ? <span className="bm-live">{t("free now {n}", { n: kb(t, freeKb) })}</span> : null}
      </div>
      <div className="bm-bar ram">
        {mem.ram.map((r) => (
          <span
            key={r.addr}
            className={`bm-seg bm-ram${r.flags & RAM_FLAG.fast ? " fast" : ""}${r.flags & (RAM_FLAG.dma | RAM_FLAG.axi | RAM_FLAG.eth) ? " dma" : ""}`}
            style={{ flexGrow: r.kb }}
            title={`${r.name}: ${kb(t, r.kb)} · ${r.addr}${r.note ? ` · ${r.note}` : ""}`}
          >
            {r.kb / mem.ramKb > 0.09 ? <small>{r.name}</small> : null}
          </span>
        ))}
      </div>
      {usedPct != null ? (
        <div className="bm-heap" title={t("MEMINFO: free heap across all RAM regions")}>
          <i style={{ width: `${usedPct}%` }} />
        </div>
      ) : null}
      <div className="bm-legend">
        <span className="bm-key bm-ram dma"><i />{t("DMA can reach it (sensors, serial, SD)")}</span>
        <span className="bm-key bm-ram fast"><i />{t("Fast, CPU only (EKF, control loops)")}</span>
        {usedPct != null ? <span className="bm-key bm-heapkey"><i />{t("In use: static data, stacks and heap")}</span> : null}
      </div>
      {freeKb == null ? <p className="bm-note">{t("Free RAM comes in MEMINFO about once a second; it has not arrived yet.")}</p> : null}
    </div>
  );
}

function Store({ title, sub, body, tone }: { title: string; sub: string; body: string; tone: string }) {
  return (
    <div className={`bm-store ${tone}`}>
      <b>{title}</b>
      <span className="bm-store-sub">{sub}</span>
      <p>{body}</p>
    </div>
  );
}

/**
 * Where the firmware, the parameters and the logs live on the linked board, from its hwdef.dat and ArduPilot's MCU
 * table, with the free RAM the board reports.
 */
export function BoardMemory() {
  const t = useT();
  const doc = useLinkedBoardDoc();
  const simulator = usePicked((s) => !!s.sitl_running || s.truth_lat != null);
  const linked = usePicked((s) => !!s.ok);
  const freeKb = usePicked((s) => (s.free_mem ? Math.round(s.free_mem / 1024) : null));
  const files = doc?.files;
  const mem = useMemo(() => (files ? boardMemory(files) : null), [files]);
  const imageKb = useRunningImageKb(doc?.board ?? "");
  if (!linked || !doc || doc.state === "off") return null;

  const head = <h4 className="sov-sect">{t("Memory and storage")}</h4>;
  if (simulator) {
    return (
      <>
        {head}
        <div className="bm">
          <p className="bm-note">
            {t("SITL has no board memory: the firmware runs as a program on this computer, parameters live in the eeprom.bin file next to it, and logs go to its logs folder.")}
          </p>
        </div>
      </>
    );
  }
  if (!mem) return null;

  const storageSize = mem.storageBytes ? kb(t, mem.storageBytes / 1024) : "";
  const storageWhat = t("Parameters, mission, fence and rally points{size}.", { size: storageSize ? ` (${storageSize})` : "" });
  const store =
    mem.storage === "fram"
      ? { title: "FRAM", sub: t("Parameter storage, a separate chip on SPI"), body: `${storageWhat} ${t("Flashing firmware does not touch it; it is read into RAM at start and written back as values change.")}` }
      : mem.storage === "flash"
        ? { title: t("Flash pages {a} and {b}", { a: mem.storagePage ?? 0, b: (mem.storagePage ?? 0) + 1 }), sub: t("Parameter storage inside the MCU flash"), body: `${storageWhat} ${t("The bootloader skips these pages, so flashing firmware keeps them; a full chip erase (DFU) clears them.")}` }
        : mem.storage === "sd"
          ? { title: "microSD", sub: t("Parameter storage in a file on the card"), body: `${storageWhat} ${t("Without the card the board has no parameters.")}` }
          : { title: t("None"), sub: t("No parameter storage"), body: t("This build keeps nothing between restarts.") };
  const sdBody = mem.sd
    ? [
        t("Logs (.BIN), terrain data and Lua scripts."),
        mem.storage !== "sd" ? t("At each start the parameter storage is copied to APM/STRG_BAK, so an old copy can be restored.") : "",
      ].filter(Boolean).join(" ")
    : mem.logFlash
      ? t("No card slot: logs go to a flash chip on the board, and there is no room for terrain data or scripts.")
      : t("No card and no log chip: this board keeps no logs.");

  return (
    <>
      {head}
      <div className="bm">
        <div className="bm-head">
          <svg className="bd-glyph" viewBox="0 0 16 16" aria-hidden="true">
            <rect x="4" y="4" width="8" height="8" rx="1.2" />
            <path d="M6 1.5v2.5M10 1.5v2.5M6 12v2.5M10 12v2.5M1.5 6h2.5M1.5 10h2.5M12 6h2.5M12 10h2.5" />
          </svg>
          <div className="bd-name">
            <b>{mem.mcu.replace(/xx$/, "") || t("Unknown MCU")}</b>
            <span>{t("From the board's hwdef.dat and ArduPilot's table for this MCU.")}</span>
          </div>
        </div>

        {mem.runsFromExtFlash ? (
          <p className="bm-note">{t("The firmware runs from a {n} MB external flash chip; the MCU's own flash holds only the bootloader.", { n: mem.extFlashMb })}</p>
        ) : mem.flash.length ? (
          <FlashBar mem={mem} imageKb={imageKb} />
        ) : mem.flashKb ? (
          <p className="bm-note">{t("Flash {total}: bootloader {boot}, firmware up to {app}.", { total: kb(t, mem.flashKb), boot: kb(t, mem.reserveStartKb), app: kb(t, mem.appKb ?? 0) })}</p>
        ) : null}
        {mem.ram.length ? <RamBar mem={mem} freeKb={freeKb} /> : null}

        <div className="bm-stores">
          <Store tone="store" title={store.title} sub={store.sub} body={store.body} />
          <Store tone={mem.sd ? "sd" : "off"} title={mem.sd ? "microSD" : mem.logFlash ? t("Log flash") : t("No microSD")} sub={mem.sd === "spi" ? t("Card on SPI") : mem.sd ? t("Card on SDMMC") : t("Logs")} body={sdBody} />
          {mem.iomcu ? (
            <Store
              tone="io"
              title="IOMCU"
              sub={t("A second processor for the outputs")}
              body={t("Reads the RC receiver, drives the MAIN outputs and the safety switch, and sets the outputs to their failsafe values if the main processor stops talking to it. Its firmware is built into the main one and is updated at start when it differs.")}
            />
          ) : null}
        </div>

        <ol className="bm-steps">
          <li>{t("Bootloader checks the firmware")}</li>
          <li>{t("Firmware starts from flash")}</li>
          <li>{mem.storage === "fram" ? t("Parameters from FRAM into RAM") : mem.storage === "flash" ? t("Parameters from flash pages into RAM") : t("Parameters into RAM")}</li>
          {mem.iomcu ? <li>{t("IOMCU firmware checked")}</li> : null}
          {mem.sd ? <li>{t("Card mounted, logging ready")}</li> : null}
        </ol>
        {mem.romfs.length ? (
          <p className="bm-note">{t("Built into the firmware (ROMFS): {files}.", { files: mem.romfs.join(", ") })}</p>
        ) : null}
      </div>
    </>
  );
}
