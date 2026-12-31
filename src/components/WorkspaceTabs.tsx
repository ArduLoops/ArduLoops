import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useT } from "../i18n/i18n";
import { navigate, useNavParam, wsParam } from "../lib/nav";
import { usePhone } from "../lib/phone";
import { isSitl } from "../mav/sim";
import { usePicked, useStorePicked } from "../mav/view";

const TABS = [
  { id: "loops", label: "loops" },
  { id: "firmware", label: "controller" },
  { id: "mission", label: "mission" },
  { id: "scripts", label: "lua" },
  { id: "audit", label: "audit" },
] as const;

export type WorkspaceId = (typeof TABS)[number]["id"];

export const COPTER_WORKSPACES: WorkspaceId[] = ["loops", "firmware", "mission", "scripts", "audit"];
export const PLANE_WORKSPACES: WorkspaceId[] = ["loops", "firmware", "mission", "scripts", "audit"];
export const ROVER_WORKSPACES: WorkspaceId[] = ["loops", "firmware", "mission", "scripts", "audit"];

/**
 * A phone shows one pane at a time: the flight panel (in place of loops), the controller (parameters, logs,
 * chats), the mission, or the Lua scripts. Audit needs the desktop; there the flight panel shows.
 */
const PHONE_WORKSPACES: WorkspaceId[] = ["loops", "firmware", "mission", "scripts"];

/** How long a link may stay unknown (neither simulator nor board) before the tab falls back to loops. */
const UNKNOWN_HOLD_MS = 6000;

/**
 * The tab shown when the URL names none: controller for a real board on the link, loops otherwise
 * (SITL, or no vehicle). A simulator shows itself at once (the SITL this app started, or SIMSTATE);
 * a board by its MCU UID in AUTOPILOT_VERSION, before the parameters. Until one of them is known the
 * result is null, so the screen does not open one tab and then jump to the other.
 */
function useDefaultWorkspace(): WorkspaceId | null {
  // A phone opens on the flight panel.
  const phone = usePhone();
  const pick = useStorePicked((s): WorkspaceId | "unknown" | "reboot" => {
    // A reboot this app sent drops the link for a few seconds; the tab stays where it was.
    if (!s.ok) return s.rebooting ? "reboot" : "loops";
    const sim = !!s.sitl_running || s.truth_lat != null || s.truth_lon != null || isSitl(s.params);
    if (sim) return "loops";
    if (s.boot_uid || Object.keys(s.params || {}).length > 0) return "firmware";
    return "unknown";
  });
  const [late, setLate] = useState(false);
  const last = useRef<WorkspaceId>("loops");
  useEffect(() => {
    if (pick !== "unknown") {
      setLate(false);
      return;
    }
    const timer = window.setTimeout(() => setLate(true), UNKNOWN_HOLD_MS);
    return () => window.clearTimeout(timer);
  }, [pick]);
  if (phone) return "loops";
  if (pick === "reboot") return last.current;
  if (pick === "unknown") return late ? "loops" : null;
  last.current = pick;
  return pick;
}

/**
 * The workspace in the URL (`?ws=`). No id, or one this frame does not have, shows the default tab.
 * Null while the link is up but not yet known as a simulator or a board.
 */
export function useWorkspace(ids: WorkspaceId[]): [WorkspaceId | null, (id: WorkspaceId) => void] {
  const raw = useNavParam("ws");
  const fallback = useDefaultWorkspace();
  const current = ids.find((id) => id === raw) ?? fallback;
  // A picked tab goes in the URL, so it stays put when the default changes with the link.
  const select = (id: WorkspaceId) => navigate({ ws: wsParam(id) });
  return [current, select];
}

/**
 * On a phone the panes share the craft, the readouts, the controls and the tabs, each in a different place and
 * size. A view transition moves each one from its old place to its new one, so the eye follows it.
 */
function morph(change: () => void) {
  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (reduce || typeof document.startViewTransition !== "function") {
    change();
    return;
  }
  document.startViewTransition(() => flushSync(change));
}

export function WorkspaceTabs({
  current,
  ids,
  onSelect,
}: {
  current: WorkspaceId;
  ids: WorkspaceId[];
  onSelect: (id: WorkspaceId) => void;
}) {
  const t = useT();
  const phone = usePhone();
  const panel = usePicked((s) => (s.frame === "rover" ? "drive" : "flight"));
  const tabs = TABS.filter((tab) => ids.includes(tab.id) && (!phone || PHONE_WORKSPACES.includes(tab.id)));
  const shown = phone && !PHONE_WORKSPACES.includes(current) ? "loops" : current;
  return (
    <div className={phone ? "studio-tabs phone-tabs" : "studio-tabs"} role="tablist" aria-label={t("Workspace")}>
      {tabs.map((tab) => (
        <button key={tab.id} type="button" role="tab" aria-selected={shown === tab.id} onClick={() => (phone ? morph(() => onSelect(tab.id)) : onSelect(tab.id))}>
          <span>{t(phone && tab.id === "loops" ? panel : tab.label)}</span>
        </button>
      ))}
    </div>
  );
}

/** The phone's tabs above the flight panel; the mission and Lua panes show them in their own bar. */
export function PhoneWorkspaceTabs() {
  const phone = usePhone();
  const [current, select] = useWorkspace(PHONE_WORKSPACES);
  if (!phone) return null;
  return <WorkspaceTabs current={current ?? "loops"} ids={PHONE_WORKSPACES} onSelect={select} />;
}
