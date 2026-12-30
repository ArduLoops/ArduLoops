import "./SupportNote.css";
import { useEffect, useState } from "react";
import { ai, type AiAccount } from "../assistant/api";
import { useT } from "../i18n/i18n";
import { CAN_SUPPORT, isSupporter, openSupport, supportState } from "../lib/support";
import { Heart } from "./AccountRow";

/** One line under the release post: thanks to those who paid, a quiet link to the others. */
export function SupportNote() {
  const t = useT();
  const [account, setAccount] = useState<AiAccount | null>(null);
  useEffect(() => {
    let live = true;
    ai.status().then((s) => { if (live) setAccount(s.account ?? { signed_in: false }); }).catch(() => {});
    return () => { live = false; };
  }, []);
  if (!account) return null;
  const state = supportState(account);
  if (isSupporter(state)) return <p className="support-note"><Heart on />{t("This release is out thanks to you too. Thank you!")}</p>;
  if (state === "past") return <p className="support-note"><Heart on={false} />{t("Your support helped new versions come out. Thank you!")}</p>;
  // Signed in but the account did not answer: it may be a supporter, so ask nothing.
  if (!CAN_SUPPORT || (account.signed_in && !state)) return null;
  return (
    <p className="support-note">
      {t("ArduLoops is free and grows with pilots' support.")}
      <button type="button" onClick={openSupport}>{t("Support the project")}</button>
    </p>
  );
}
