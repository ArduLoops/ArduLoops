import { useSyncExternalStore } from "react";

/**
 * Starred parameters: names the user keeps at hand in the Parameters list. One list for every board, as
 * the names are the same; kept in localStorage, so other windows of the app see a change.
 */

const STORE = "arduloops.paramStars";

function read(): ReadonlySet<string> {
  try {
    const raw = JSON.parse(localStorage.getItem(STORE) ?? "[]");
    return new Set(Array.isArray(raw) ? raw.filter((v): v is string => typeof v === "string") : []);
  } catch {
    return new Set();
  }
}

let stars = read();
const listeners = new Set<() => void>();

function notify(): void {
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

if (typeof window !== "undefined") {
  window.addEventListener("storage", (ev) => {
    if (ev.key !== STORE) return;
    stars = read();
    notify();
  });
}

export function toggleParamStar(name: string): void {
  const next = new Set(stars);
  if (next.has(name)) next.delete(name);
  else next.add(name);
  stars = next;
  try {
    localStorage.setItem(STORE, JSON.stringify([...next].sort()));
  } catch {
    /* ignore */
  }
  notify();
}

export function useParamStars(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, () => stars, () => stars);
}
