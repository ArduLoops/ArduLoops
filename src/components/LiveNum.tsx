import "./LiveNum.css";
import { Fragment } from "react";

/** Where the number goes in a phrase translated for a live readout: t("{v} °/s", { v: SLOT }). */
export const SLOT = "\u0001";

/** toFixed, without the minus on a value that rounds to zero, so a still value does not flicker between 0.0 and -0.0. */
export function fixed(v: number, digits: number): string {
  const s = v.toFixed(digits);
  return /^-0(\.0+)?$/.test(s) ? s.slice(1) : s;
}

/** One live figure in its phrase. `ch` is the widest the number gets, in digit widths, sign included. */
export type LivePart = { text: string; num: string; ch: number };

export function livePart(text: string, v: number, digits: number, ch: number): LivePart {
  return { text, num: fixed(v, digits), ch };
}

export function sameParts(a: LivePart[] | null, b: LivePart[] | null): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  return a.every((p, i) => p.text === b[i].text && p.num === b[i].num && p.ch === b[i].ch);
}

/**
 * Live phrases whose numbers sit right-aligned in a fixed width: the digits stay put as the value changes sign or
 * size, and the text around them does not move.
 */
export function LiveParts({ parts, sep = " · " }: { parts: LivePart[]; sep?: string }) {
  return (
    <>
      {parts.map((p, i) => {
        const at = p.text.indexOf(SLOT);
        const before = at < 0 ? p.text : p.text.slice(0, at);
        const after = at < 0 ? "" : p.text.slice(at + SLOT.length);
        return (
          <Fragment key={i}>
            {i ? sep : null}
            {before}
            <span className="live-num" style={{ minWidth: `${p.ch}ch` }}>{p.num}</span>
            {after}
          </Fragment>
        );
      })}
    </>
  );
}
