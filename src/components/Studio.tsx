import "./Studio.css";
import { createContext, useContext, useEffect, useRef, useState, type PointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useT } from "../i18n/i18n";
import { popStudioPane, returnStudioPane, usePoppedPanes, type StudioPane } from "../lib/studioFocus";
import type { Vehicle } from "../lib/vehicle";

const PaneHeadCtx = createContext<HTMLElement | null>(null);

/** Renders into the current pane header (title row), so tools sit next to Expand. */
export function PaneHead({ children }: { children: ReactNode }) {
  const el = useContext(PaneHeadCtx);
  if (!el) return <div className="plot-head">{children}</div>;
  return createPortal(children, el);
}

export type StudioExpand = null | "loop" | "scope";

/** Moves a pane into a floating window that stays on every tab (components/StudioWindows.tsx). */
function PopButton({ pane, className = "pane-exp" }: { pane: StudioPane; className?: string }) {
  const t = useT();
  return (
    <button type="button" className={className} aria-label={t("Open in window")} title={t("Open in window")} onClick={() => popStudioPane(pane)}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <rect x="2" y="4.5" width="9.5" height="9.5" rx="1.3" fill="none" stroke="currentColor" strokeWidth="1.4" />
        <path d="M9 2h5v5M14 2 8.2 7.8" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </button>
  );
}

/** What a pane shows while it is in a window. */
function PaneAway({ pane }: { pane: StudioPane }) {
  const t = useT();
  return (
    <div className="pane-away">
      <span>{t("Shown in a window")}</span>
      <button type="button" className="frs-btn quiet" onClick={() => returnStudioPane(pane)}>{t("Back here")}</button>
    </div>
  );
}

type Saved = {
  col1Rest: number;
  col1Expand: number;
  rightSplit: number;
  col1RowSplit: number;
  expand: StudioExpand;
  /** The user dragged the column gutter: their width wins over the small-screen cap in Studio.css. */
  sized: boolean;
};

type Drag =
  | { kind: "col"; startX: number; startW: number; total: number; next: number; frame: number }
  | { kind: "row"; startY: number; startFr: number; total: number; next: number; frame: number };

const MIN_COL1 = 280;
const MIN_COL2 = 260;
const MIN_ROW = 110;
const GUTTER = 8;

function clampSplit(v: number): number {
  return Math.min(0.78, Math.max(0.22, v));
}

function storeKey(frame: string): string {
  return "arduloops.studio.v1." + frame;
}

function load(frame: string, defaults: Saved): Saved {
  try {
    const raw = JSON.parse(localStorage.getItem(storeKey(frame)) || "") as Partial<Saved>;
    if (!raw || typeof raw !== "object") return defaults;
    const col1Rest = Number(raw.col1Rest);
    const col1Expand = Number(raw.col1Expand);
    const rightSplit = Number(raw.rightSplit);
    const col1RowSplit = Number(raw.col1RowSplit);
    const expand = raw.expand === "loop" || raw.expand === "scope" ? raw.expand : null;
    return {
      col1Rest: Number.isFinite(col1Rest) ? col1Rest : defaults.col1Rest,
      col1Expand: Number.isFinite(col1Expand) ? col1Expand : defaults.col1Expand,
      rightSplit: Number.isFinite(rightSplit) ? clampSplit(rightSplit) : defaults.rightSplit,
      col1RowSplit: Number.isFinite(col1RowSplit) ? clampSplit(col1RowSplit) : defaults.col1RowSplit,
      expand,
      sized: raw.sized === true,
    };
  } catch {
    return defaults;
  }
}

function save(frame: string, s: Saved): void {
  try {
    localStorage.setItem(storeKey(frame), JSON.stringify(s));
  } catch {
    /* ignore */
  }
}

function Pane({
  area,
  title,
  expanded,
  onToggle,
  children,
}: {
  area: "loop" | "scope";
  title?: string;
  expanded: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const [slot, setSlot] = useState<HTMLDivElement | null>(null);
  const away = usePoppedPanes().includes(area);
  return (
    <div className={"pane pane-" + area}>
      <div className="pane-head">
        {title ? <b>{title}</b> : null}
        <div className="pane-slot" ref={setSlot} />
        {away ? null : <PopButton pane={area} />}
        <button
          type="button"
          className={expanded ? "pane-exp on" : "pane-exp"}
          aria-pressed={expanded}
          aria-label={expanded ? t("Collapse") : t("Expand")}
          title={expanded ? t("Collapse") : t("Expand")}
          onClick={onToggle}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            {expanded ? (
              <path
                d="M2 6h4V2M14 6h-4V2M2 10h4v4M14 10h-4v4"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            ) : (
              <path
                d="M6 2H2v4M10 2h4v4M6 14H2v-4M10 14h4v-4"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            )}
          </svg>
        </button>
      </div>
      <PaneHeadCtx.Provider value={slot}>
        <div className="pane-body">{away ? <PaneAway pane={area} /> : children}</div>
      </PaneHeadCtx.Provider>
    </div>
  );
}

export function Studio({
  frame,
  col1Default,
  scheme,
  loop,
  scope,
  toolbar,
}: {
  frame: Vehicle;
  col1Default: number;
  scheme: ReactNode;
  loop: (compact: boolean) => ReactNode;
  scope: ReactNode;
  toolbar?: ReactNode;
}) {
  const t = useT();
  const defaults: Saved = {
    col1Rest: col1Default,
    col1Expand: Math.round(col1Default * 0.78),
    rightSplit: 0.5,
    col1RowSplit: 0.72,
    expand: null,
    sized: false,
  };
  const [layout, setLayout] = useState<Saved>(() => load(frame, defaults));
  const schemeAway = usePoppedPanes().includes("scheme");
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const expand = layout.expand;
  const col1Raw = expand ? layout.col1Expand : layout.col1Rest;
  const rowTopFr = expand ? layout.col1RowSplit : layout.rightSplit;

  useEffect(() => {
    save(frame, layout);
  }, [frame, layout]);

  function onColDown(ev: PointerEvent<HTMLDivElement>) {
    const root = box.current;
    if (!root) return;
    ev.preventDefault();
    try {
      ev.currentTarget.setPointerCapture(ev.pointerId);
    } catch {
      /* untrusted / synthetic pointer */
    }
    // Start from the width on screen: CSS may cap the saved one on a narrow window.
    const shown = root.querySelector<HTMLElement>(":scope > .pane-scheme")?.getBoundingClientRect().width ?? col1Raw;
    const startW = Math.round(shown);
    drag.current = { kind: "col", startX: ev.clientX, startW, total: root.clientWidth, next: startW, frame: 0 };
  }

  function onRowDown(ev: PointerEvent<HTMLDivElement>) {
    const root = box.current;
    if (!root) return;
    ev.preventDefault();
    try {
      ev.currentTarget.setPointerCapture(ev.pointerId);
    } catch {
      /* untrusted / synthetic pointer */
    }
    drag.current = { kind: "row", startY: ev.clientY, startFr: rowTopFr, total: root.clientHeight, next: rowTopFr, frame: 0 };
  }

  const mode = expand === "loop" ? "loop" : expand === "scope" ? "scope" : "rest";

  // While dragging, write the grid tracks once per frame. The layout state, its saved copy and the --studio-*
  // custom properties change on release: an inherited custom property would restyle every node in the panes.
  function paint(d: Drag) {
    const root = box.current;
    if (!root) return;
    if (d.kind === "col") {
      root.style.gridTemplateColumns = `${d.next}px ${GUTTER}px minmax(0, 1fr)`;
    } else {
      const bottom = mode === "rest" ? "0" : `${MIN_ROW}px`;
      root.style.gridTemplateRows = `minmax(0, ${d.next}fr) ${GUTTER}px minmax(${bottom}, ${1 - d.next}fr)`;
    }
  }

  function onSplitMove(ev: PointerEvent<HTMLDivElement>) {
    const d = drag.current;
    if (!d) return;
    if (d.kind === "col") {
      const max = Math.max(MIN_COL1, d.total - MIN_COL2 - GUTTER);
      d.next = Math.min(max, Math.max(MIN_COL1, d.startW + (ev.clientX - d.startX)));
    } else {
      const usable = Math.max(1, d.total - GUTTER);
      const minFr = Math.min(0.45, MIN_ROW / usable);
      d.next = clampSplit(Math.min(1 - minFr, Math.max(minFr, d.startFr + (ev.clientY - d.startY) / usable)));
    }
    if (d.frame) return;
    d.frame = requestAnimationFrame(() => {
      d.frame = 0;
      paint(d);
    });
  }

  function onSplitUp() {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (d.frame) cancelAnimationFrame(d.frame);
    const next = d.next;
    const root = box.current;
    if (root) {
      if (d.kind === "col") root.style.setProperty("--studio-col1", `${next}px`);
      else {
        root.style.setProperty("--studio-row-top", `${next}fr`);
        root.style.setProperty("--studio-row-bot", `${1 - next}fr`);
      }
      root.style.gridTemplateColumns = "";
      root.style.gridTemplateRows = "";
    }
    if (d.kind === "col") {
      root?.classList.add("sized");
      setLayout((s) => (s.expand ? { ...s, col1Expand: next, sized: true } : { ...s, col1Rest: next, sized: true }));
    }
    else setLayout((s) => (s.expand ? { ...s, col1RowSplit: next } : { ...s, rightSplit: next }));
  }


  return (
    <div className="studio-wrap">
      {toolbar ? <div className="studio-bar">{toolbar}</div> : null}
      <div
        ref={box}
        className={"studio is-" + mode + (layout.sized ? " sized" : "")}
        style={{
          ["--studio-col1" as string]: `${col1Raw}px`,
          ["--studio-row-top" as string]: `${rowTopFr}fr`,
          ["--studio-row-bot" as string]: `${1 - rowTopFr}fr`,
        }}
      >
        <div className="pane pane-scheme">
          {schemeAway ? null : <PopButton pane="scheme" className="pane-exp pane-pop-corner" />}
          <div className="pane-body">{schemeAway ? <PaneAway pane="scheme" /> : scheme}</div>
        </div>
        <div
          className="studio-gutter"
          role="separator"
          aria-orientation="vertical"
          aria-label={t("Resize columns")}
          onPointerDown={onColDown}
          onPointerMove={onSplitMove}
          onPointerUp={onSplitUp}
          onPointerCancel={onSplitUp}
        />
        <div
          className="studio-gutter is-row"
          role="separator"
          aria-orientation="horizontal"
          aria-label={t("Resize rows")}
          onPointerDown={onRowDown}
          onPointerMove={onSplitMove}
          onPointerUp={onSplitUp}
          onPointerCancel={onSplitUp}
        />
        <Pane
          area="loop"
          expanded={expand === "loop"}
          onToggle={() => setLayout((s) => ({ ...s, expand: s.expand === "loop" ? null : "loop" }))}
        >
          {loop(expand !== "loop")}
        </Pane>
        <Pane
          area="scope"
          title={t("Scope")}
          expanded={expand === "scope"}
          onToggle={() => setLayout((s) => ({ ...s, expand: s.expand === "scope" ? null : "scope" }))}
        >
          {scope}
        </Pane>
      </div>
    </div>
  );
}
