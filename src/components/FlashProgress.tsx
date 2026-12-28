import "./FlashProgress.css";
import { useEffect, useState } from "react";
import { cardError } from "../lib/cardError";
import { APP_HTTP } from "../mav/link";
import type { Proposal } from "../assistant/api";

type Tr = (k: string, vars?: Record<string, string | number>) => string;

/** `status.json` of a flash plan, as the uploader writes it, with the image and port from the plan. */
export type FlashStatus = {
  state?: string;
  stage?: string;
  done?: number;
  total?: number;
  error?: string;
  programming_started?: boolean;
  /** `dfu` for the first flash of a board without an ArduPilot bootloader. */
  method?: string | null;
  warnings?: string[];
  old_firmware?: string | null;
  port?: string | null;
  firmware?: { description?: string | null; git_identity?: string | null; image_size?: number | null;
    /** The old firmware goes back from the copy made before a flash. */
    restore?: boolean };
};

const FINAL = new Set(["written_verified", "failed"]);

function planOf(item?: Proposal): { plan_id?: string; port?: string; error?: string } {
  try {
    return JSON.parse(item?.payload || "{}") as { plan_id?: string; port?: string; error?: string };
  } catch {
    return {};
  }
}

/**
 * The uploader's state for a flash card. It reads once for a card still waiting for approval or already closed,
 * and once a second after approval until the image is written and verified or the upload fails.
 */
export function useFlashStatus(item?: Proposal): FlashStatus | null {
  const plan = planOf(item).plan_id;
  // `waiting`: the bridge holds the approval until the upload ends; `applied` right after the click, before the
  // thread reloads.
  const following = item?.status === "waiting" || item?.status === "applied";
  const [value, setValue] = useState<FlashStatus | null>(null);
  useEffect(() => {
    if (!plan) return;
    let stop = false;
    let timer = 0;
    const read = async () => {
      try {
        const r = await fetch(`${APP_HTTP}/firmware/flash`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ action: "status", plan_id: plan }),
        });
        const v = (await r.json()) as FlashStatus;
        if (!stop && v.state) setValue(v);
        if (!stop && following && !FINAL.has(v.state ?? "")) timer = window.setTimeout(read, 1000);
      } catch {
        // The bridge restarts or the status file is being rewritten: try again while the upload can still run.
        if (!stop && following) timer = window.setTimeout(read, 1500);
      }
    };
    void read();
    return () => {
      stop = true;
      window.clearTimeout(timer);
    };
  }, [plan, following]);
  return value;
}

/** The short state shown at the right of the card head, or null to keep the card's own outcome. */
export function flashHeadLabel(t: Tr, s: FlashStatus | null, item?: Proposal): string | null {
  if (item?.status === "waiting" && (!s || !FINAL.has(s.state ?? ""))) return t("Flashing…");
  if (!s || item?.status === "pending" || item?.status === "rejected_by_user" || item?.status === "cancelled") return null;
  if (s.state === "written_verified") return t("Flashed");
  if (s.state === "failed") return t("Failed");
  if (s.state === "prepared") return null;
  return t("Flashing…");
}

function stageLine(t: Tr, s: FlashStatus): string {
  if (s.state === "waiting_for_bootloader") return t("Restarting the controller into the bootloader…");
  if (s.stage === "backing_up") return t("Saving the old firmware…");
  if (s.stage === "erasing") return t("Erasing flash…");
  if (s.stage === "writing") return t("Writing firmware");
  if (s.stage === "restarting") return t("Restarting…");
  if (s.stage === "verifying") return t("Verifying…");
  return t("Bootloader found");
}

/** A warning of the plan: a sentence, or `part of the board: what differs`. Both are source phrases in fc/hw.rs and fc/plan.rs. */
function warningText(t: Tr, text: string): string {
  const cut = text.indexOf(": ");
  if (cut < 0) return t(text);
  const part = text.slice(0, cut);
  const output = /^switched output (.+)$/.exec(part);
  const name = output ? t("switched output {name}", { name: output[1] }) : /^[A-Z]+\d+$/.test(part) ? part : t(part);
  return `${name}: ${t(text.slice(cut + 2))}`;
}

/** Body of a flash card: which image goes to which port, then the upload as it runs. */
export function FlashProgress({ t, item, status }: { t: Tr; item?: Proposal; status: FlashStatus | null }) {
  const plan = planOf(item);
  const port = status?.port || plan.port || "";
  const name = status?.firmware?.description || "";
  const kb = status?.firmware?.image_size ? `${Math.round(status.firmware.image_size / 1024)} KB` : "";
  const restore = !!status?.firmware?.restore;
  const what = [name, restore ? t("saved copy") : "", kb].filter(Boolean).join(" · ");
  const state = status?.state;
  const running = !!state && state !== "prepared" && !FINAL.has(state);
  const pct = status?.total ? Math.min(100, Math.round(((status.done ?? 0) * 100) / status.total)) : 0;
  return (
    <div className="flash-card">
      {what || port ? (
        <p className="flash-what">
          {what ? <b>{what}</b> : null}
          {port ? <span>{t("USB port {port}", { port })}</span> : null}
        </p>
      ) : null}
      {item?.status === "pending" && state === "prepared" ? (
        <p className="flash-note">{status?.method === "dfu"
          ? restore
            ? t("The firmware on the board is copied to this computer, then the whole chip is erased and the saved copy is written. Propellers off, power from USB only.")
            : t("The old firmware is copied to this computer, then the whole chip is erased and ArduPilot is written. Propellers off, power from USB only.")
          : t("Parameters were saved to this computer before flashing.")}</p>
      ) : null}
      {item?.status === "pending" && status?.warnings?.length ? (
        <ul className="flash-warnings">{status.warnings.map((w) => <li key={w}>{warningText(t, w)}</li>)}</ul>
      ) : null}
      {running && status ? (
        <>
          <p className="flash-stage">
            <span>{stageLine(t, status)}</span>
            {status.stage === "writing" || status.stage === "backing_up" ? <span className="flash-pct">{pct}%</span> : null}
          </p>
          {status.stage === "writing" || status.stage === "verifying" || status.stage === "backing_up" ? (
            <div className="flash-bar">
              <i style={{ width: `${status.stage === "verifying" ? 100 : pct}%` }} />
            </div>
          ) : (
            <div className="flash-bar busy"><i /></div>
          )}
        </>
      ) : null}
      {state === "written_verified" ? (
        <p className="flash-done">{t("Written and verified. The controller restarts with the new firmware; check parameters, sensors and pre-arm messages after it reconnects.")}</p>
      ) : null}
      {state === "failed" ? (
        <>
          <p className="flash-error">{cardError(t, status?.error || plan.error || "")}</p>
          {status?.programming_started ? <p className="flash-note">{status.method === "dfu"
            ? t("The old firmware was already erased. The controller stays in DFU mode and can be flashed again; its old firmware is saved on this computer.")
            : t("Writing had started, so the controller can stay in the bootloader until it is flashed again.")}</p> : null}
        </>
      ) : null}
      {!state && plan.error ? <p className="flash-error">{cardError(t, plan.error)}</p> : null}
    </div>
  );
}
