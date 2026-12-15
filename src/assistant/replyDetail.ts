/** The user's choice of reply length for the assistant: short (the default) or detailed. Kept on this computer. */
const KEY = "arduloops.ai.detailed";

export function getDetailedReplies(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

export function setDetailedReplies(on: boolean): void {
  try {
    if (on) localStorage.setItem(KEY, "1");
    else localStorage.removeItem(KEY);
  } catch {
    // Storage blocked: the choice lasts until the window closes.
  }
}
