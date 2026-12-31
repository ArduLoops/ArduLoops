import { useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { cardMarks, hasKnobs, type AxisFocus, type Band, type EdgeDef, type NodeDef } from "../lib/gains";
import { ModelKey, markedKind } from "./ModelTag";
import { edgeRoute, fitScale, mapObstacles, placeEdgeLabels, type CascadeLayout } from "../lib/layout";
import { useT } from "../i18n/i18n";
import { usePicked } from "../mav/view";
import { LiveParts, sameParts, type LivePart } from "./LiveNum";
import type { Sample } from "../mav/types";

function CardReadout({ node, on, cardLive }: { node: NodeDef; on: boolean; cardLive: LoopMapDef["cardLive"] }) {
  const tr = useT();
  const parts = usePicked((s) => (on ? cardLive(node, s) : null), sameParts);
  return <span className={parts ? "p live" : "p"}>{parts ? <LiveParts parts={parts} /> : tr(node.unit)}</span>;
}

function rankFill(band: Band): string {
  if (band === "ends") return "#1a2428";
  if (band === "outer") return "#221c14";
  return "#152028";
}

function rankInk(band: Band): string {
  if (band === "ends") return "#90a4ae";
  if (band === "outer") return "#ffb74d";
  return "#4fc3f7";
}

/** What a vehicle type's map shows: its blocks, where they sit, and which of them a mode runs. */
export type LoopMapDef = {
  /** Unique on the page: the arrow heads are named after it. */
  id: string;
  nodes: NodeDef[];
  edges: EdgeDef[];
  live: (mode: string, s: Sample) => Set<string>;
  edgeLive: (e: EdgeDef, mode: string, live: Set<string>) => boolean;
  bandOf: (id: string) => Band;
  /** The live numbers on a card; null shows its unit. */
  cardLive: (node: NodeDef, s: Sample) => LivePart[] | null;
  /** The line between the navigation and the inner loops. */
  boundary: string;
  /** The legend's first two entries. */
  keyTune: string;
  keyLater: string;
};

export type LoopMapProps = {
  sel: string | null;
  onSel: (id: string | null) => void;
  showAll: boolean;
  onShowAll: (on: boolean) => void;
};

/** The map of a vehicle's loops: every block from the command to the outputs, the live ones lit. */
export function LoopMap({
  def,
  layout,
  guide,
  sel,
  onSel,
  showAll,
  onShowAll,
}: LoopMapProps & {
  def: LoopMapDef;
  layout: CascadeLayout;
  /** The picture under the map, for the picked block or band. */
  guide: (focus: AxisFocus | null, band: Band | null) => ReactNode;
}) {
  const t = useT();
  const { nodes: NODES, edges: EDGES, edgeLive: edgeLiveIn, bandOf: nodeBand } = def;
  const link = usePicked(
    (s) => {
      const mode = showAll ? "ALL" : s.mode;
      return {
        ok: s.ok,
        mode,
        ids: s.ok ? [...def.live(mode, s)].sort().join(",") : "",
      };
    },
    (a, b) => a.ok === b.ok && a.mode === b.mode && a.ids === b.ids,
  );
  const wrapRef = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });
  const scale = fitScale(box.w, box.h, layout.width, layout.height);
  const modeKey = link.mode;
  const live = link.ids ? new Set(link.ids.split(",")) : new Set<string>();
  const band = sel === "outer" || sel === "inner" ? sel : null;
  const node = band ? null : NODES.find((n) => n.id === sel) ?? null;
  const boxById = useMemo(() => {
    const m = new Map<string, (typeof layout.nodes)[0]>();
    for (const b of layout.nodes) m.set(b.id, b);
    return m;
  }, [layout]);
  const neighbors = new Set<string>();
  if (sel) {
    neighbors.add(sel);
    for (const e of EDGES) {
      if (!edgeLiveIn(e, modeKey, live)) continue;
      if (e.from === sel) neighbors.add(e.to);
      if (e.to === sel) neighbors.add(e.from);
    }
  }

  useLayoutEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const sync = () => setBox({ w: el.clientWidth, h: el.clientHeight });
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  return (
    <div className="map-wrap">
      <div className="map-col">
        <div className="cmap" onClick={() => onSel(null)}>
          <div className="cmap-fit" ref={wrapRef}>
            <div
              className="cmap-shell"
              style={{ width: layout.width * scale, height: layout.height * scale }}
            >
          <div
            className="cmap-inner"
            style={{ width: layout.width, height: layout.height, transform: `scale(${scale})` }}
          >
            <svg className="cmap-edges" width={layout.width} height={layout.height} aria-hidden="true">
              <defs>
                <marker id={`${def.id}Arr`} markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto" markerUnits="userSpaceOnUse">
                  <polygon points="0 0, 8 4, 0 8" fill="#6b7884" />
                </marker>
                <marker id={`${def.id}ArrHot`} markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto" markerUnits="userSpaceOnUse">
                  <polygon points="0 0, 8 4, 0 8" fill="#4fc3f7" />
                </marker>
              </defs>
              {layout.groups.map((g) => {
                const cx = g.x + g.w / 2;
                const cy = g.y + g.h / 2;
                const on = g.band === band;
                const ink = g.band === "outer" ? "#ffb74d" : "#4fc3f7";
                const fill = g.band === "outer" ? "rgba(255,183,77,0.12)" : "rgba(79,195,247,0.12)";
                return (
                  <g key={g.band}>
                    <rect
                      x={g.x}
                      y={g.y}
                      width={g.w}
                      height={g.h}
                      rx="5"
                      fill={fill}
                      stroke={ink}
                      strokeOpacity={on ? 0.95 : 0.45}
                      strokeWidth={on ? 1.6 : 1}
                    />
                    <text
                      x={cx}
                      y={cy}
                      fill={ink}
                      fontSize="10"
                      fontWeight="650"
                      textAnchor="middle"
                      dominantBaseline="middle"
                      transform={`rotate(-90 ${cx} ${cy})`}
                    >
                      {t(g.label)}
                    </text>
                  </g>
                );
              })}
              {layout.ranks.map((r) => (
                <g key={r.label}>
                  <rect x={r.x + 22} y={r.y} width={r.w - 22} height={r.h} rx="6" fill={rankFill(r.band)} />
                  <text x={r.x + 30} y={r.y + 16} fill={rankInk(r.band)} fontSize="10">
                    {t(r.label)}
                  </text>
                </g>
              ))}
              {layout.cutY != null ? (
                <text
                  x={(layout.ranks[0]?.x ?? 0) + (layout.ranks[0]?.w ?? layout.width) / 2}
                  y={layout.cutY + 4}
                  textAnchor="middle"
                  fill="#8b98a8"
                  fontSize="10"
                >
                  {t(def.boundary)}
                </text>
              ) : null}
              {(() => {
                const vis = EDGES.flatMap((e) => {
                  const a = boxById.get(e.from);
                  const b = boxById.get(e.to);
                  if (!a || !b) return [];
                  const on = edgeLiveIn(e, modeKey, live);
                  const io = !!node && (e.from === sel || e.to === sel);
                  const bandHit = !!band && (nodeBand(e.from) === band || nodeBand(e.to) === band);
                  const hot = on && (node ? io : band ? bandHit : true);
                  const label = hot && (!!node || !!band);
                  return [{ e, a, b, r: edgeRoute(a, b), on, hot, label, key: `${e.from}-${e.to}-${e.label}` }];
                });
                const seen = new Set<string>();
                const reqs = vis.flatMap((v) => {
                  const text = t(v.e.label);
                  if (!v.label || seen.has(`${v.e.from}|${text}`)) return [];
                  seen.add(`${v.e.from}|${text}`);
                  return [{ key: v.key, text, a: v.a, b: v.b }];
                });
                const at = placeEdgeLabels(
                  reqs,
                  layout.nodes,
                  mapObstacles(layout, (l) => t(l), t(def.boundary)),
                  { w: layout.width, h: layout.height },
                );
                const sel2 = !!node || !!band;
                return (
                  <>
                    {vis.map((v) => (
                      <path
                        key={v.key}
                        d={v.r.d}
                        fill="none"
                        stroke={v.hot ? (sel2 ? "#4fc3f7" : "#8b98a8") : v.on ? "#3a4650" : "#2a333c"}
                        strokeWidth={v.hot ? (sel2 ? 2.2 : 1.8) : 1.2}
                        strokeDasharray={v.on ? undefined : "4 4"}
                        opacity={v.hot ? 1 : v.on ? 0.28 : sel2 ? 0.12 : 0.45}
                        markerEnd={v.hot ? `url(#${def.id}Arr${sel2 ? "Hot" : ""})` : undefined}
                      />
                    ))}
                    {reqs.map((q) => {
                      const p = at.get(q.key);
                      return p ? (
                        <text
                          key={q.key}
                          x={p.x}
                          y={p.y}
                          textAnchor="middle"
                          fill="#4fc3f7"
                          fontSize="10"
                          stroke="#0c0e11"
                          strokeWidth="3"
                          paintOrder="stroke"
                        >
                          {q.text}
                        </text>
                      ) : null;
                    })}
                  </>
                );
              })()}
            </svg>
            {layout.groups.map((g) => (
              <button
                key={g.band}
                type="button"
                className={["cband", g.band, band === g.band ? "sel" : ""].filter(Boolean).join(" ")}
                style={{ left: g.x, top: g.y, width: g.w, height: g.h }}
                aria-pressed={band === g.band}
                aria-label={t(g.label)}
                title={t(g.label)}
                onClick={(ev) => {
                  ev.stopPropagation();
                  onSel(g.band === sel ? null : g.band);
                }}
              />
            ))}
            {NODES.map((n) => {
              const box = boxById.get(n.id);
              if (!box) return null;
              const on = live.has(n.id);
              const inBand = band != null && nodeBand(n.id) === band;
              const marks = cardMarks(n);
              const knobs = hasKnobs(n);
              const tune = !!n.guide;
              const later = !!n.later;
              const cls = [
                "cnode",
                nodeBand(n.id),
                sel === n.id ? "sel" : inBand || neighbors.has(n.id) ? "rel" : "",
                !on || (band != null && !inBand) ? "dim" : "",
                marks.length ? "has-pid" : "",
                box.w < 110 ? "dense" : "",
                !knobs ? "struct" : tune ? "tune" : later ? "later" : "",
              ]
                .filter(Boolean)
                .join(" ");
              return (
                <button
                  key={n.id}
                  type="button"
                  className={cls}
                  aria-pressed={sel === n.id}
                  title={n.param}
                  style={{ left: box.x, top: box.y, width: box.w, height: box.h }}
                  onClick={(ev) => {
                    ev.stopPropagation();
                    onSel(n.id === sel ? null : n.id);
                  }}
                >
                  {marks.length ? (
                    <span className="pid" aria-hidden="true">
                      {marks.map((k) => (
                        <span key={k}>{k}</span>
                      ))}
                    </span>
                  ) : null}
                  <span className="t">{t(n.title)}</span>
                  {markedKind(n.model) ? <span className={`mdot mk-${n.model}`} aria-hidden="true" /> : null}
                  <CardReadout node={n} on={on} cardLive={def.cardLive} />
                </button>
              );
            })}
          </div>
            </div>
          </div>
        </div>
        <div className="cmap-bar">
        <div className="cmap-key" aria-hidden="true">
          <span className="k-tune">{t(def.keyTune)}</span>
          <span className="k-later">{t(def.keyLater)}</span>
          <span className="k-struct">{t("dashed · no knobs")}</span>
          <ModelKey kinds={NODES.flatMap((n) => (n.model ? [n.model] : []))} />
        </div>
          <button
            type="button"
            className={showAll ? "map-sw on" : "map-sw"}
            aria-pressed={showAll}
            onClick={() => onShowAll(!showAll)}
          >
            <span className="track" aria-hidden="true" />
            {t("all loops")}
          </button>
        </div>
        {guide(node?.axes ?? null, band)}
      </div>
    </div>
  );
}
