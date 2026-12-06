import mcuMemory from "./mcuMemory.json";

/**
 * Memory facts of a ChibiOS board, read from its hwdef.dat and the files it includes, the way
 * libraries/AP_HAL_ChibiOS/hwdef/scripts/chibios_hwdef.py reads them: `include` in place, `undef` drops what came
 * before, the last line for a name wins.
 */

export type RamRegion = { addr: string; kb: number; flags: number; name: string; note: string };
export type FlashPart = { kind: "boot" | "storage" | "app" | "end"; fromKb: number; kb: number };
export type StorageKind = "fram" | "flash" | "sd" | "none";

export type BoardMemory = {
  mcu: string;
  /** Internal flash, KB. */
  flashKb: number | null;
  /** Kept for the bootloader at the start of flash (FLASH_RESERVE_START_KB, 16 when not set). */
  reserveStartKb: number;
  reserveEndKb: number;
  /** Internal flash split as the firmware sees it; empty when the flash size or the MCU's page table is not known. */
  flash: FlashPart[];
  /** Room for the firmware image, KB. */
  appKb: number | null;
  extFlashMb: number;
  /** The firmware runs from external flash (EXT_FLASH_SIZE_MB, without INT_FLASH_PRIMARY). */
  runsFromExtFlash: boolean;
  storage: StorageKind;
  /** HAL_STORAGE_SIZE: parameters, mission, fence and rally points live in this many bytes. */
  storageBytes: number | null;
  storagePage: number | null;
  sd: "sdmmc" | "spi" | null;
  /** A flash chip on SPI for logs (SPIDEV dataflash, or littlefs on a SPI/QSPI flash). */
  logFlash: boolean;
  iomcu: boolean;
  romfs: string[];
  /**
   * Where a crash dump goes, as chibios_hwdef.py decides it: `flash` is the free part of the firmware area after the
   * image (the `.crash_log` section up to the end of that area); `sd` is a file on the card.
   */
  crashDump: { flash: boolean; sd: boolean };
  ram: RamRegion[];
  ramKb: number;
};

type Line = string[];

function joinPath(dir: string, rel: string): string {
  const out: string[] = dir ? dir.split("/") : [];
  for (const part of rel.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === ".." && out.length && out[out.length - 1] !== "..") out.pop();
    else out.push(part);
  }
  return out.join("/");
}

function dirOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at < 0 ? "" : path.slice(0, at);
}

/** Every line of hwdef.dat with its includes expanded in place, comments dropped, as word lists. */
function expand(files: Map<string, string>, path: string, seen: Set<string>, out: Line[]) {
  const text = files.get(path);
  if (text == null || seen.has(path)) return;
  seen.add(path);
  for (const raw of text.split(/\r?\n/)) {
    const words = raw.replace(/#.*/, "").trim().split(/\s+/).filter(Boolean);
    if (!words.length) continue;
    if (words[0] === "include" && words[1]) expand(files, joinPath(dirOf(path), words[1]), seen, out);
    else out.push(words);
  }
}

/** The name a line sets: `define X`, `undef X` and the like name their second word; a pin line names its label. */
function lineKey(words: Line): string {
  if (words[0] === "define") return words[1] ?? "";
  if (/^P[A-K]\d+$/.test(words[0])) return words[1] ?? "";
  return words[0];
}

function flashPages(series: string, mcu: string, flashKb: number): number[] | null {
  const f4 = [16, 16, 16, 16, 64];
  if (series.startsWith("STM32F4")) {
    if (flashKb === 512 || flashKb === 1024 || flashKb === 2048) return [...f4, ...Array((flashKb - 128) / 128).fill(128)];
    return null;
  }
  if (series.startsWith("STM32F7")) {
    if (flashKb === 512) return [16, 16, 16, 16, 64, 128, 128, 128];
    if (flashKb === 1024) return [32, 32, 32, 32, 128, 256, 256, 256];
    if (flashKb === 2048) return [32, 32, 32, 32, 128, 256, 256, 256, 256, 256, 256, 256];
    return null;
  }
  if (mcu.startsWith("STM32H7A")) return Array(flashKb / 8).fill(8);
  if (series.startsWith("STM32H7")) return Array(flashKb / 128).fill(128);
  if (series.startsWith("STM32L4") && mcu.startsWith("STM32L4R")) return Array(flashKb / 4).fill(4);
  if (series.startsWith("STM32G4") || series.startsWith("STM32L4") || series.startsWith("STM32F3")) return Array(flashKb / 2).fill(2);
  return null;
}

/** Bootloader, parameter pages and firmware along the internal flash. */
function flashLayout(pages: number[] | null, flashKb: number, startKb: number, endKb: number, storagePage: number | null, doublePage: boolean): FlashPart[] {
  if (!pages || pages.reduce((a, b) => a + b, 0) !== flashKb) return [];
  let storage: { from: number; to: number } | null = null;
  if (storagePage != null && storagePage + 1 < pages.length) {
    const from = pages.slice(0, storagePage).reduce((a, b) => a + b, 0);
    // AP_FlashStorage keeps two sectors and writes to one while the other is erased; double-page boards use four.
    const count = doublePage ? 4 : 2;
    const to = from + pages.slice(storagePage, storagePage + count).reduce((a, b) => a + b, 0);
    storage = { from, to };
  }
  const cuts = new Set([0, startKb, flashKb - endKb, flashKb]);
  if (storage) {
    cuts.add(storage.from);
    cuts.add(storage.to);
  }
  const points = [...cuts].filter((x) => x >= 0 && x <= flashKb).sort((a, b) => a - b);
  const parts: FlashPart[] = [];
  for (let i = 0; i + 1 < points.length; i++) {
    const from = points[i];
    const to = points[i + 1];
    const kind: FlashPart["kind"] = storage && from >= storage.from && to <= storage.to
      ? "storage"
      : from < startKb ? "boot" : to > flashKb - endKb ? "end" : "app";
    const last = parts[parts.length - 1];
    if (last && last.kind === kind) last.kb += to - from;
    else parts.push({ kind, fromKb: from, kb: to - from });
  }
  return parts;
}

type McuEntry = { ram: RamRegion[]; ramExtFlash?: RamRegion[]; ramAlt?: RamRegion[] };
const MCUS = (mcuMemory as { mcus: Record<string, McuEntry> }).mcus;

export function boardMemory(files: { path: string; text: string }[]): BoardMemory | null {
  const map = new Map(files.map((f) => [f.path, f.text]));
  if (!map.has("hwdef.dat")) return null;
  const lines: Line[] = [];
  expand(map, "hwdef.dat", new Set(), lines);

  const kept: Line[] = [];
  for (const words of lines) {
    if (words[0] === "undef") {
      const names = new Set(words.slice(1));
      for (let i = kept.length - 1; i >= 0; i--) {
        if (names.has(lineKey(kept[i])) || (kept[i][0] === "SPIDEV" && names.has(kept[i][1]))) kept.splice(i, 1);
      }
      continue;
    }
    kept.push(words);
  }
  const last = (key: string) => {
    for (let i = kept.length - 1; i >= 0; i--) if (lineKey(kept[i]) === key && kept[i][0] !== "define") return kept[i];
    return null;
  };
  const define = (key: string): string | null => {
    for (let i = kept.length - 1; i >= 0; i--) if (kept[i][0] === "define" && kept[i][1] === key) return kept[i][2] ?? "1";
    return null;
  };
  const num = (v: string | null | undefined) => {
    if (v == null) return null;
    const n = Number(v);
    return Number.isFinite(n) ? n : null;
  };
  // Some boards write a setting as `define STORAGE_FLASH_PAGE 1`; the C code reads both forms the same way.
  const config = (key: string) => num(last(key)?.[1]) ?? num(define(key));
  const spidev = (name: string) => kept.some((w) => w[0] === "SPIDEV" && w[1] === name);

  const mcuLine = last("MCU");
  const series = mcuLine?.[1] ?? "";
  const mcu = mcuLine?.[2] ?? "";
  const flashKb = config("FLASH_SIZE_KB");
  const reserveStartKb = config("FLASH_RESERVE_START_KB") ?? 16;
  const reserveEndKb = config("FLASH_RESERVE_END_KB") ?? 0;
  const storagePage = config("STORAGE_FLASH_PAGE");
  const extFlashMb = config("EXT_FLASH_SIZE_MB") ?? 0;
  const runsFromExtFlash = extFlashMb > 0 && !(config("INT_FLASH_PRIMARY") ?? 0);
  const ramtron = num(define("HAL_WITH_RAMTRON")) === 1;
  const fatfs = num(define("HAL_OS_FATFS_IO")) === 1;
  const sdmmc = kept.some((w) => /^P[A-K]\d+$/.test(w[0]) && /^(SDMMC\d*|SDIO)$/.test(w[2] ?? ""));
  const sd = sdmmc ? "sdmmc" : spidev("sdcard") ? "spi" : fatfs ? "sdmmc" : null;
  const storage: StorageKind = ramtron ? "fram" : storagePage != null ? "flash" : sd ? "sd" : "none";
  const flash = flashKb && !runsFromExtFlash
    ? flashLayout(flashPages(series, mcu, flashKb), flashKb, reserveStartKb, reserveEndKb, storage === "flash" ? storagePage : null, num(define("AP_FLASH_STORAGE_DOUBLE_PAGE")) === 1)
    : [];
  const appKb = flash.length ? flash.filter((p) => p.kind === "app").reduce((a, p) => a + p.kb, 0) : flashKb ? flashKb - reserveStartKb - reserveEndKb : null;
  // chibios_hwdef.py write_crashdump_config: on by default from 2 MB of flash; on the card when the board has a card it
  // can write from the fault handler, otherwise in flash.
  const legacy = num(define("AP_CRASHDUMP_ENABLED"));
  const crashDefault = legacy == null ? (flashKb ?? 0) >= 2048 : legacy === 1;
  const crashAllowed = legacy == null || legacy === 1;
  const hasSdio = kept.some((w) => /^P[A-K]\d+$/.test(w[0]) && /^SDIO$/.test(w[2] ?? ""));
  const hasSdmmc = kept.some((w) => /^P[A-K]\d+$/.test(w[0]) && /^SDMMC\d*$/.test(w[2] ?? ""));
  const fatfsCard = !kept.some((w) => w[0] === "DATAFLASH") && (hasSdmmc || hasSdio || spidev("sdcard"));
  const supportedSdc = (/^STM32(H7|F7|L4)/.test(series) && hasSdmmc) || (series.startsWith("STM32F4") && hasSdio);
  const supportedSpi = /^STM32(H7|F7|F4|L4)/.test(series) && spidev("sdcard");
  const fatfsSupported = fatfsCard && (supportedSdc || supportedSpi);
  const flashAsked = num(define("AP_CRASHDUMP_FLASH_ENABLED"));
  const fatfsAsked = num(define("AP_CRASHDUMP_FATFS_ENABLED"));
  const crashDump = {
    sd: (fatfsAsked != null ? fatfsAsked === 1 : crashDefault && fatfsSupported && flashAsked !== 1) && fatfsSupported && crashAllowed,
    flash: (flashAsked != null ? flashAsked === 1 : crashDefault && !fatfsSupported) && crashAllowed,
  };
  const entry = MCUS[mcu];
  const ram = entry
    ? (runsFromExtFlash && entry.ramExtFlash) || (config("USE_ALT_RAM_MAP") === 1 && entry.ramAlt) || entry.ram
    : [];
  return {
    mcu,
    flashKb,
    reserveStartKb,
    reserveEndKb,
    flash,
    appKb,
    extFlashMb,
    runsFromExtFlash,
    storage,
    storageBytes: num(define("HAL_STORAGE_SIZE")),
    storagePage,
    sd,
    logFlash: spidev("dataflash") || num(define("HAL_LOGGING_DATAFLASH_ENABLED")) === 1 || num(define("AP_FILESYSTEM_LITTLEFS_ENABLED")) === 1,
    iomcu: !!last("IOMCU_UART"),
    romfs: kept.filter((w) => w[0] === "ROMFS" && w[1]).map((w) => w[1]),
    crashDump,
    ram,
    ramKb: ram.reduce((a, r) => a + r.kb, 0),
  };
}

/** The RAM flags of malloc.c that matter for a reader: DMA reach and speed. */
export const RAM_FLAG = { dma: 1, fast: 2, axi: 4, eth: 8 } as const;
