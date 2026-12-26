/**
 * ArduPilot's on-screen display as its parameters describe it. The elements are not listed here: any
 * `OSDn_<NAME>_EN` with `_X` and `_Y` on the board is an element, so an element that a firmware adds or
 * a build leaves out needs no change in the app.
 */

type Params = Record<string, number>;
type Read = (name: string) => number | null;

/** AP_OSD_NUM_DISPLAY_SCREENS. Screens 5 and 6 edit parameters and hold no display elements. */
export const OSD_SCREENS = [1, 2, 3, 4];

/** OSD_TYPE values that change the grid or need a serial port. */
export const OSD_TYPE = { max7456: 1, sitl: 2, msp: 3, displayport: 5 } as const;

/** The SERIALn_PROTOCOL an OSD type talks over. The other types use SPI or share the transmitter's line. */
export const OSD_PROTOCOL: Partial<Record<number, number>> = { [OSD_TYPE.msp]: 32, [OSD_TYPE.displayport]: 42 };

export function osdParam(screen: number, id: string, field: "EN" | "X" | "Y"): string {
  return `OSD${screen}_${id}_${field}`;
}

/** Element names of one screen on this board, sorted. Empty while the screen is off: ArduPilot hides them then. */
export function osdElements(params: Params, screen: number): string[] {
  const head = `OSD${screen}_`;
  return Object.keys(params)
    .filter((name) => name.startsWith(head) && name.endsWith("_EN"))
    .map((name) => name.slice(head.length, -3))
    .filter((id) => id && osdParam(screen, id, "X") in params && osdParam(screen, id, "Y") in params)
    .sort();
}

/**
 * Some elements are drawn by the MSP type alone, and ArduPilot enables them on every board. Its documentation
 * of the element says so ("MSP OSD only"); on another type they take no place on the screen.
 */
export function osdDrawn(doc: string | undefined, read: Read): boolean {
  return !/MSP OSD only/i.test(doc ?? "") || [read("OSD_TYPE"), read("OSD_TYPE2")].includes(OSD_TYPE.msp);
}

export type Grid = { cols: number; rows: number };

/** OSDn_TXT_RES, used by MSP DisplayPort only. Every other backend is 30 × 16. */
export const TXT_RES: Grid[] = [{ cols: 30, rows: 16 }, { cols: 50, rows: 18 }, { cols: 60, rows: 22 }];

export function osdGrid(read: Read, screen: number): Grid {
  const types = [read("OSD_TYPE"), read("OSD_TYPE2")];
  if (types.includes(OSD_TYPE.displayport)) return TXT_RES[Math.round(read(`OSD${screen}_TXT_RES`) ?? 0)] ?? TXT_RES[0];
  if (types.includes(OSD_TYPE.sitl)) return { cols: read("SIM_OSD_COLUMNS") ?? 30, rows: read("SIM_OSD_ROWS") ?? 16 };
  return TXT_RES[0];
}

/**
 * How an element looks with ordinary values: its lines, and where they start from X, Y. A space is a cell the
 * firmware pads. Widths follow the formats in AP_OSD_Screen.cpp. An element that is not here still works: it is
 * drawn by its name and its size is not checked.
 */
type Look = { lines: string[]; dx?: number; dy?: number; over?: boolean };

const SAMPLES: Record<string, Look> = {
  ALTITUDE: { lines: ["  42m"] },
  BAT_VOLT: { lines: ["▮16.2V"] },
  RESTVOLT: { lines: ["▮16.4V"] },
  AVGCELLV: { lines: ["▮4.05V"] },
  ACRVOLT: { lines: ["▮4.10V"] },
  BAT2_VLT: { lines: ["▮16.1V"] },
  RSSI: { lines: ["▂98"] },
  LINK_Q: { lines: ["◉99"] },
  CURRENT: { lines: ["12.4A"] },
  CURRENT2: { lines: ["11.8A"] },
  BATUSED: { lines: [" 850㎃"] },
  BAT2USED: { lines: [" 790㎃"] },
  SATS: { lines: ["◖◗17"] },
  FLTMODE: { lines: ["LOIT✓"] },
  MESSAGE: { lines: ["EKF3 IMU0 IS USING GPS"] },
  GSPEED: { lines: ["G↑ 12㎧"] },
  WIND: { lines: ["W↗  4㎧"] },
  ASPEED: { lines: ["A  14㎧"] },
  ASPD1: { lines: ["A  14㎧"] },
  ASPD2: { lines: ["A  14㎧"] },
  VSPEED: { lines: ["↑ 1㎧"] },
  HORIZON: { lines: ["───╶┼╴───"], dx: -4, over: true },
  COMPASS: { lines: ["|·|·N·|·|"], dx: -4 },
  SIDEBARS: { lines: ["    ┤           ├", "    ┤           ├", "    ┤           ├", " 12㎧▸           ◂42m", "    ┤           ├", "    ┤           ├", "    ┤           ├"], over: true },
  HOME: { lines: ["⌂↑ 120m"] },
  HEADING: { lines: [" 87°"] },
  THROTTLE: { lines: [" 38%"] },
  ESCTEMP: { lines: [" 46℃"] },
  ESCRPM: { lines: ["9.8KR"] },
  ESCAMPS: { lines: [" 3.1A"] },
  RPM: { lines: ["5400R"] },
  GPSLAT: { lines: ["φ  50.4501000"] },
  GPSLONG: { lines: ["λ  30.5234000"] },
  ROLL: { lines: ["↻  3°"] },
  PITCH: { lines: ["↥  2°"] },
  TEMP: { lines: [" 31℃"] },
  BTEMP: { lines: [" 31℃"] },
  ATEMP: { lines: [" 24℃"] },
  HDOP: { lines: ["HD0.72"] },
  WAYPOINT: { lines: ["⚑ 3↑"] },
  XTRACK: { lines: ["X 1.8m"] },
  DIST: { lines: ["⇢1240m"] },
  STATS: { lines: ["  MAX", "G  18㎧", " 32.5A", "  120m", "⌂ 640m", "⇢1240m"] },
  FLTIME: { lines: ["◷  4:32"] },
  CLIMBEFF: { lines: ["↥E1.8m"] },
  EFF: { lines: ["E210㎃"] },
  CLK: { lines: ["◷14:05"] },
  PLUSCODE: { lines: ["9G2GFG2F+XX"] },
  CALLSIGN: { lines: ["CALLSIGN"] },
  VTX_PWR: { lines: [" 200㎽"] },
  TER_HGT: { lines: ["  38m▲"] },
  FENCE: { lines: ["▣"] },
  RNGF: { lines: ["⊥ 3.2m"] },
  RC_PWR: { lines: ["100㎽"] },
  RSSIDBM: { lines: ["▂ -67㏈"] },
  RC_SNR: { lines: ["S 12㏈"] },
  RC_ANT: { lines: ["⟟1"] },
  RC_LQ: { lines: ["◉99"] },
};

export type Cell = { x: number; y: number; ch: string };

export type Placed = {
  id: string;
  x: number;
  y: number;
  /** The characters, on the screen's grid. */
  cells: Cell[];
  /** The box around them. */
  box: { x: number; y: number; w: number; h: number };
  /** The app knows how this element looks; without it only its first cell is certain. */
  known: boolean;
  /** Drawn under the others on purpose (the horizon, the side ladders), so it does not count as an overlap. */
  over: boolean;
};

export function placeElement(id: string, x: number, y: number): Placed {
  const look = SAMPLES[id];
  const lines = look?.lines ?? [id];
  const left = x + (look?.dx ?? 0);
  const top = y + (look?.dy ?? 0);
  const cells = lines.flatMap((line, row) => [...line].map((ch, col) => ({ x: left + col, y: top + row, ch })));
  return {
    id,
    x,
    y,
    cells,
    box: { x: left, y: top, w: Math.max(...lines.map((line) => [...line].length)), h: lines.length },
    known: !!look,
    over: !!look?.over,
  };
}

/** The elements that share a cell with another one, and those that leave the grid. */
export function osdConflicts(placed: Placed[], grid: Grid): { overlap: Set<string>; outside: Set<string> } {
  const overlap = new Set<string>();
  const outside = new Set<string>();
  const owner = new Map<string, string>();
  for (const item of placed) {
    // An element of unknown size is only known to start at its own cell.
    const cells = item.known ? item.cells : item.cells.slice(0, 1);
    for (const cell of cells) {
      if (cell.x < 0 || cell.y < 0 || cell.x >= grid.cols || cell.y >= grid.rows) outside.add(item.id);
      if (item.over) continue;
      const key = `${cell.x},${cell.y}`;
      const other = owner.get(key);
      if (other && other !== item.id) {
        overlap.add(other);
        overlap.add(item.id);
      } else owner.set(key, item.id);
    }
  }
  return { overlap, outside };
}

/** Changes that make `to` look like `from`: every element both have, and the grid the positions were made for. */
export function copyScreen(read: Read, params: Params, from: number, to: number): [string, number][] {
  const out: [string, number][] = [];
  const have = new Set(osdElements(params, to));
  for (const id of osdElements(params, from)) {
    if (!have.has(id)) continue;
    for (const field of ["EN", "X", "Y"] as const) {
      const value = read(osdParam(from, id, field));
      if (value != null) out.push([osdParam(to, id, field), value]);
    }
  }
  for (const name of ["TXT_RES", "FONT"]) {
    const value = read(`OSD${from}_${name}`);
    if (value != null && `OSD${to}_${name}` in params) out.push([`OSD${to}_${name}`, value]);
  }
  return out;
}

/** The shared settings (`OSD_*`) that this board has, without the types, which have their own fields. */
export function osdSettings(params: Params): { general: string[]; warnings: string[] } {
  const names = Object.keys(params).filter((name) => name.startsWith("OSD_") && !/^OSD_TYPE2?$/.test(name)).sort();
  return { general: names.filter((name) => !name.startsWith("OSD_W_")), warnings: names.filter((name) => name.startsWith("OSD_W_")) };
}
