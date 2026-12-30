import "./AccountRow.css";
import type { AiAccount } from "../assistant/api";
import { useT } from "../i18n/i18n";
import { CAN_SUPPORT, creditsLow, isSupporter, openSupport, shownCredits, shownDate, shownName, supportState } from "../lib/support";

type T = (key: string, vars?: Record<string, string | number>) => string;

/** Red while the supporter badge is on, grey after it ended or for a pack without one. */
export function Heart({ on }: { on: boolean }) {
  return (
    <svg className={on ? "heart on" : "heart"} viewBox="0 0 24 24" width="13" height="13" aria-hidden="true">
      <path fill="currentColor" d="M12 21s-7.5-4.7-10-9.3C.3 8.4 2 4.5 5.6 4c2.5-.3 4.6.9 6.4 3.2C13.800 4.900 15.900 3.700 18.400 4c3.600.5 5.300 4.400 3.600 7.700C19.500 16.300 12 21 12 21z" />
    </svg>
  );
}

/** One sentence on where the user stands with support, for Options. */
export function supportLine(account: AiAccount | null, t: T): string {
  const state = supportState(account);
  const until = account?.support?.until || 0;
  if (state === "monthly") return t("You support ArduLoops monthly. Thank you!");
  if (state === "active") return until ? t("You support ArduLoops. The badge is on until {date}.", { date: shownDate(until) }) : t("You support ArduLoops. Thank you!");
  if (state === "past") return t("You have supported ArduLoops. Thank you!");
  if (state === "none") return t("You use ArduLoops for free.");
  return "";
}

/** The account under the chat list: who is signed in, support, and AI credits. It opens Options. */
export function AccountRow({ account, onOpen }: { account: AiAccount; onOpen: () => void }) {
  const t = useT();
  const state = supportState(account);
  const name = shownName(account) || t("Account");
  const low = creditsLow(account);
  const status = isSupporter(state) ? t("Supporter") : state === "past" ? t("Thank you!") : state === "none" ? t("Free") : "";
  // The link asks only a user who never paid, or anyone whose credits run out.
  const ask = CAN_SUPPORT && (low || state === "none");
  return (
    <div className="account-row">
      <button type="button" className="account-main" title={[account.email, supportLine(account, t)].filter(Boolean).join("\n")} onClick={onOpen}>
        <span className="account-mark" aria-hidden="true">{name.slice(0, 1).toUpperCase()}</span>
        <span className="account-name">{name}</span>
        {isSupporter(state) || state === "past" ? <Heart on={isSupporter(state)} /> : null}
        {status ? <span className="account-state">{status}</span> : null}
        {account.credits ? <span className={low ? "account-state low" : "account-state"}>{t("AI credits: {n}", { n: shownCredits(account.credits.left) })}</span> : null}
      </button>
      {ask ? <button type="button" className="account-ask" onClick={openSupport}>{low ? t("Add credits") : t("Support the project")}</button> : null}
    </div>
  );
}
