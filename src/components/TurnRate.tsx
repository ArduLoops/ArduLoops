import "./TurnRate.css";
import { useState, type ReactNode } from "react";
import { ai } from "../assistant/api";

type T = (k: string, vars?: Record<string, string | number>) => string;
type Saved = { id: string; rating: "up" | "down" };

const storeKey = (chat: string, turnAt: number) => `ai-feedback:${chat}:${turnAt}`;

function load(chat: string, turnAt: number): Saved | null {
  try {
    return JSON.parse(localStorage.getItem(storeKey(chat, turnAt)) || "null") as Saved | null;
  } catch {
    return null;
  }
}

function newId(): string {
  return crypto.randomUUID().replace(/-/g, "");
}

/**
 * Like and dislike for one turn. A vote sends the rating with the whole chat and no account; the same turn keeps
 * one record, so a changed vote updates it. The vote is remembered on this device.
 */
export function TurnRate({ t, chat, turnAt, model, lead, children }: { t: T; chat: string; turnAt: number; model?: string; lead?: ReactNode; children?: ReactNode }) {
  const [saved, setSaved] = useState<Saved | null>(() => load(chat, turnAt));
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function vote(rating: "up" | "down") {
    if (saved?.rating === rating) return;
    const next: Saved = { id: saved?.id ?? newId(), rating };
    setBusy(true);
    setError("");
    try {
      await ai.feedback({ id: next.id, rating, chat, turn_at: turnAt, model });
      localStorage.setItem(storeKey(chat, turnAt), JSON.stringify(next));
      setSaved(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tr">
      {lead}
      <button type="button" className={`tr-vote${saved?.rating === "up" ? " on" : ""}`} disabled={busy} aria-pressed={saved?.rating === "up"}
        title={t("Report feedback: good answer")} aria-label={t("Report feedback: good answer")} onClick={() => void vote("up")}>
        <svg viewBox="0 0 16 16" aria-hidden><path d="M5 7v7H2.5V7H5Zm1.5 7h5.2c.7 0 1.2-.4 1.4-1l1.3-4.3c.3-.9-.4-1.7-1.3-1.7H10l.5-2.6c.1-.8-.5-1.4-1.2-1.4L6.5 6.7V14Z" /></svg>
      </button>
      <button type="button" className={`tr-vote${saved?.rating === "down" ? " on bad" : ""}`} disabled={busy} aria-pressed={saved?.rating === "down"}
        title={t("Report feedback: bad answer")} aria-label={t("Report feedback: bad answer")} onClick={() => void vote("down")}>
        <svg viewBox="0 0 16 16" aria-hidden><path d="M11 9V2h2.5v7H11Zm-1.5-7H4.3c-.7 0-1.2.4-1.4 1L1.6 7.3C1.3 8.2 2 9 2.9 9H6l-.5 2.6c-.1.8.5 1.4 1.2 1.4l2.8-3.7V2Z" /></svg>
      </button>
      {saved && !error ? <span className="tr-thanks">{t("Feedback sent. Thank you.")}</span> : null}
      {error ? <span className="tr-error">{error}</span> : null}
      {children}
    </div>
  );
}
