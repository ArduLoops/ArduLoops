import type { AiAccount } from "../assistant/api";
import { CLOUD_SUPPORT_URL, IS_ANDROID } from "../config";
import { getLang } from "../i18n/i18n";
import { openExternal } from "./open";

/** "": not signed in, or the account did not answer. Then nothing is said about support. */
export type SupportState = "monthly" | "active" | "past" | "none" | "";

/** Credits for fewer typical requests than this are low: time to say what comes next. */
const LOW_REQUESTS = 3;
/** Until the API says what a typical request costs. */
const TYPICAL_CREDITS = 14;

export function supportState(account: AiAccount | null | undefined): SupportState {
  if (!account?.signed_in) return "";
  if (account.support) return account.support.state;
  // An API from before `support` answers with the badge only. Offline, the bridge sends neither.
  if (account.supporter == null) return "";
  if (!account.supporter) return "none";
  return account.plan === "supporter" ? "monthly" : "active";
}

/** The badge is on: red heart. After it ends the heart stays, grey. */
export function isSupporter(state: SupportState): boolean {
  return state === "monthly" || state === "active";
}

export function creditsLow(account: AiAccount | null | undefined): boolean {
  return account?.credits != null && account.credits.left < LOW_REQUESTS * (account.typicalCredits || TYPICAL_CREDITS);
}

const NAME_KEY = "arduloops.accountName";

/** The name set in the cabinet, or the start of the email. Offline the bridge knows only the email, so the last name is kept here. */
export function shownName(account: AiAccount): string {
  const email = account.email || "";
  let name = account.name;
  try {
    if (name != null) localStorage.setItem(NAME_KEY, JSON.stringify({ email, name }));
    else {
      const kept = JSON.parse(localStorage.getItem(NAME_KEY) || "null") as { email?: string; name?: string } | null;
      if (kept?.email === email) name = kept.name;
    }
  } catch {
    /* no storage: the email will do */
  }
  return name || email.split("@")[0];
}

/** Google Play does not allow a link to pay outside Play (config.ts IS_ANDROID): status yes, link no. */
export const CAN_SUPPORT = !IS_ANDROID;

export function openSupport(): void {
  openExternal(CLOUD_SUPPORT_URL);
}

const locale = () => (getLang() === "uk" ? "uk-UA" : "en-US");

export function shownCredits(left: number): string {
  return left.toLocaleString(locale());
}

/** Without the Ukrainian "р." after the year: the date often ends a sentence. */
export function shownDate(ms: number): string {
  return new Date(ms).toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" }).replace(/\s*р\.$/, "");
}
