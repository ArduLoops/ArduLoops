/** Something an output drives: a plane's surface, a rover's steering or motor, as a SERVOn_FUNCTION value. */
export type OutputUse = { key: string; title: string; fn: number };

export type PlanRow = OutputUse & { out: number | null; from: number | null; changed: boolean };
export type Plan = { rows: PlanRow[]; writes: [string, number][]; cleared: number[]; missing: OutputUse[] };

export const OUTPUTS = 16;

/** SERVO1_FUNCTION to SERVO16_FUNCTION; null for one that has not arrived. */
export function outputFunctions(params: Record<string, number>): (number | null)[] {
  return Array.from({ length: OUTPUTS }, (_, i) => {
    const v = params[`SERVO${i + 1}_FUNCTION`];
    return typeof v === "number" && Number.isFinite(v) ? Math.round(v) : null;
  });
}

/** The first output each use is on now. */
export function usesNow(params: Record<string, number>, uses: OutputUse[]): PlanRow[] {
  const now = outputFunctions(params);
  return uses.map((s) => {
    const at = now.indexOf(s.fn);
    return { ...s, out: at < 0 ? null : at + 1, from: s.fn, changed: false };
  });
}

/**
 * Output changes for a new layout. A function already on an output stays; the outputs of the old layout that the new
 * one does not use go to the new functions in output order; what is still missing takes its default output when that is
 * free, else the first free one. Outputs of the old layout left over are set to 0.
 *
 * `owned`: every function a layout change may move. `keepOut`: functions that take only a free output, never one the
 * old layout leaves.
 */
export function planOutputs(params: Record<string, number>, want: OutputUse[], owned: Set<number>, defaults: Record<number, number>, keepOut: Set<number> = new Set()): Plan {
  const now = outputFunctions(params);
  const next = [...now];
  const placed = new Map<number, number>();
  for (const s of want) {
    const at = now.indexOf(s.fn);
    if (at >= 0) placed.set(s.fn, at + 1);
  }
  const spare = now
    .map((f, i) => ({ f, out: i + 1 }))
    .filter(({ f }) => f != null && owned.has(f) && !want.some((s) => s.fn === f))
    .map(({ out }) => out);
  for (const s of want) {
    if (placed.has(s.fn) || keepOut.has(s.fn)) continue;
    const out = spare.shift();
    if (out == null) continue;
    placed.set(s.fn, out);
    next[out - 1] = s.fn;
  }
  const free = (out: number) => next[out - 1] === 0 && ![...placed.values()].includes(out);
  for (const s of want) {
    if (placed.has(s.fn)) continue;
    const pref = defaults[s.fn];
    let out = pref && free(pref) ? pref : null;
    for (let o = 1; out == null && o <= OUTPUTS; o += 1) if (free(o)) out = o;
    if (out == null) continue;
    placed.set(s.fn, out);
    next[out - 1] = s.fn;
  }
  for (const out of spare) next[out - 1] = 0;

  const writes: [string, number][] = [];
  next.forEach((f, i) => {
    if (f != null && f !== now[i]) writes.push([`SERVO${i + 1}_FUNCTION`, f]);
  });
  const rows = want.map((s) => {
    const out = placed.get(s.fn) ?? null;
    const from = out != null ? now[out - 1] : null;
    return { ...s, out, from, changed: out != null && from !== s.fn };
  });
  return { rows, writes, cleared: spare, missing: want.filter((s) => !placed.has(s.fn)) };
}
