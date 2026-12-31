import { lazy, Suspense, type ReactNode } from "react";
import { Aside, type LogRow } from "../components/Aside";
import { AuditLibrary } from "../components/AuditLibrary";
import { ControllerView } from "../components/ControllerView";
import { MainSplit } from "../components/MainSplit";
import { MissionView } from "../components/MissionView";
import { Scope } from "../components/Scope";
import { Studio } from "../components/Studio";
import { StudioWindowsHost } from "../components/StudioWindows";
import { ROVER_WORKSPACES, useWorkspace, WorkspaceTabs } from "../components/WorkspaceTabs";
import { useT } from "../i18n/i18n";
import { preferredLayoutWidth } from "../lib/layout";
import { roverAxis, roverPick, setStudioFocus, useStudioFocus } from "../lib/studioFocus";
import { addLog } from "../log";
import type { Axis } from "../mav/axis";
import { ROVER_AXIS_LABEL, RoverAxisSwitch, roverAxisOf } from "./AxisSwitch";
import { LAYERS, MODES } from "./cascade";
import { RoverLoopView } from "./LoopView";
import { RoverMap } from "./Map";

const ScriptsLibrary = lazy(() => import("../components/ScriptsLibrary").then((mod) => ({ default: mod.ScriptsLibrary })));
const COL1 = preferredLayoutWidth(LAYERS);

export function RoverApp({ log }: { log: LogRow[] }) {
  const { axis } = useStudioFocus();
  return (
    <>
      <MainSplit>
        <RoverWorkspace />
        <Aside log={log} axis={roverAxisOf(axis)} modes={MODES} vehicle="rover" />
      </MainSplit>
      <StudioWindowsHost frame="rover" />
    </>
  );
}

function RoverWorkspace(): ReactNode {
  const t = useT();
  // The selected card and axis are the app's, so the studio's panes in windows follow them (lib/studioFocus.ts).
  const { sel, axis, showAll } = useStudioFocus();
  const [workspace, setWorkspace] = useWorkspace(ROVER_WORKSPACES);
  const loopAxis = roverAxisOf(axis);
  const tabs = { ids: ROVER_WORKSPACES, onWorkspace: setWorkspace };

  function onAxis(next: Axis) {
    roverAxis(next);
    addLog(t("Axis · {axis}", { axis: t(ROVER_AXIS_LABEL[roverAxisOf(next)]) }), "cmd");
  }

  // The link is up but not yet known as a simulator or a board: no tab yet, so the screen does not jump.
  if (workspace === null) return <section className="scope work"><p className="work-empty">{t("Connecting")}…</p></section>;
  if (workspace === "mission") return <MissionView current="mission" {...tabs} />;
  if (workspace === "firmware") return <ControllerView {...tabs} />;
  if (workspace === "audit") return <AuditLibrary current="audit" {...tabs} />;
  if (workspace === "scripts") {
    return (
      // The placeholder has the scripts class, so the phone keeps its strip layout while the code loads.
      <Suspense fallback={<section className="scope work scripts"><p className="work-empty">…</p></section>}>
        <ScriptsLibrary current="scripts" {...tabs} />
      </Suspense>
    );
  }
  return (
    <section className="scope">
      <Studio
        frame="rover"
        col1Default={COL1}
        toolbar={
          <>
            <WorkspaceTabs current="loops" ids={ROVER_WORKSPACES} onSelect={setWorkspace} />
            <RoverAxisSwitch axis={loopAxis} onAxis={onAxis} />
          </>
        }
        scheme={<RoverMap sel={sel} onSel={roverPick} showAll={showAll} onShowAll={(on) => setStudioFocus({ showAll: on })} />}
        loop={(compact) => <RoverLoopView sel={sel} axis={loopAxis} compact={compact} />}
        scope={<Scope sel={sel} onSel={roverPick} axis={loopAxis} />}
      />
    </section>
  );
}
