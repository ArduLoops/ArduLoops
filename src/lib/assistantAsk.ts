import { detachedFromUrl, focusWindow, MAIN_LABEL, postWindowMsg } from "./detach";

/**
 * Fired by buttons outside the chat. Each starts a new conversation.
 * Nothing is ever sent from here: `text` goes into the composer and the user sends it (Fix, Walk me through setup, Ask);
 * `starters` are offered as one-tap questions, which also only fill the composer.
 */
export const ASK_ASSISTANT = "arduloops:assistant-ask";

/**
 * A one-tap question: a plain phrase, or a short button label with the longer prompt it puts in the composer.
 * `id` names the phrase in the questions statistics in every language: its English label or source text.
 */
export type Starter = string | { label: string; text: string; id?: string };

/** `id` names the button that put `text` in the composer, for the questions statistics. */
export type AskDetail = { text: string; id?: string; starters?: Starter[]; keep?: boolean; log?: string; chat?: string };

/** The Ask goes to this window's assistant, or, from a detached window without one, to the main window. */
function dispatchAsk(detail: AskDetail): void {
  const here = detachedFromUrl();
  if (here && here.kind !== "assistant") {
    postWindowMsg({ type: "main-ask", detail });
    void focusWindow(MAIN_LABEL);
    return;
  }
  window.dispatchEvent(new CustomEvent<AskDetail>(ASK_ASSISTANT, { detail }));
}

/** Opens a new chat with `text` in the composer, focused. The user reads it and sends it. `id` names the button (its English label). */
export function askAssistant(text: string, id = "ask"): void {
  focusWanted = true;
  dispatchAsk({ text, id });
}

let focusWanted = false;

/** The composer takes focus once it is ready (an Ask forwarded to the detached assistant). */
export function requestComposerFocus(): void {
  focusWanted = true;
}

/** True once after Ask: the composer takes focus when the chat pane is ready, even if it mounts after the event. */
export function takeFocusRequest(): boolean {
  const wanted = focusWanted;
  focusWanted = false;
  return wanted;
}

/** `log` attaches a stored log to the new chat (an id from /ai/logs, or cloud:{hash}). `draft` is put in the composer, not sent; `id` names its button (its English label). */
export function openAssistant(starters: Starter[] = [], log = "", draft = "", id?: string): void {
  focusWanted = true;
  dispatchAsk({ text: draft, id, starters, log });
}

/** Opens the assistant on one stored conversation, e.g. a chat of a board opened from the database. */
export function openAssistantChat(chat: string): void {
  dispatchAsk({ text: "", chat });
}

/** Opens the chat on the conversation already there, e.g. where an assistant card waits. */
export function showAssistant(): void {
  dispatchAsk({ text: "", keep: true });
}
