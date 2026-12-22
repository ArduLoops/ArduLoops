import "./Cascade.css";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  EDGES,
  NODES,
  edgeLiveIn,
  edgeShownIn,
  edgeRoute,
  isBandId,
  LAYERS,
  layoutCopter,
  nodeBand,
  nodesLiveIn,
  isTuneNode,
  isLaterNode,
  cardMarks,
  hasKnobs,
  type Band,
  type NodeDef,
} from "../cascade";
import { fitScale, mapObstacles, placeEdgeLabels, preferredLayoutWidth } from "../lib/layout";
import { FrameGuide } from "./FrameGuide";
import { ModelKey, markedKind } from "./ModelTag";
import { t, useT } from "../i18n/i18n";
import { axisTar, axisView, type Axis } from "../mav/axis";
import { usePicked } from "../mav/view";
import { LiveParts, SLOT, livePart, sameParts, type LivePart } from "./LiveNum";
import type { Sample } from "../mav/types";

/** One figure on the map card. Outer PSC stays as units — we don't have NE pos/vel. */
function cardLive(node: NodeDef, s: Sample, axis: Axis): LivePart[] | null {
  if (!node.live?.length) return null;
  const v = axisView(s, axis);
  const tar = axisTar(v);
  if (node.id === "pilot") return [livePart(t("{v}{unit}", { v: SLOT, unit: v.cmdUnit === "°/s" ? t("°/s") : v.cmdUnit }), v.cmd, 1, 6)];
  if (node.id === "atc_ang") return [livePart(`${SLOT}°`, tar, 1, 6)];
  if (node.id === "atc_rat") return [livePart(t("{v} °/s", { v: SLOT }), v.rate, 1, 6)];
  if (node.id === "psc_d_pos" && s.alt != null) return [livePart(t("{v} m", { v: SLOT }), s.alt, 1, 6)];
  if (node.id === "psc_d_vel" && s.climb != null) return [livePart(t("{v} m/s", { v: SLOT }), s.climb, 2, 6)];
  if (node.id === "motors") {
    if (axis === "d") return [livePart(t("{v}%", { v: SLOT }), v.cmd, 0, 4)];
    return [livePart(`${SLOT}°`, v.ang, 1, 6)];
  }
  return null;
}

function CardReadout({ node, axis, on }: { node: NodeDef; axis: Axis; on: boolean }) {
  const tr = useT();
  const parts = usePicked((s) => (on ? cardLive(node, s, axis) : null), sameParts);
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

export function Cascade({
  sel,
  onSel,
  axis,
  showAll,
  onShowAll,
}: {
  sel: string | null;
  onSel: (id: string | null) => void;
  axis: Axis;
  showAll: boolean;
  onShowAll: (on: boolean) => void;
}) {
  const t = useT();
  const link = usePicked(
    (s) => ({ ok: s.ok, mode: s.mode }),
    (a, b) => a.ok === b.ok && a.mode === b.mode,
  );
  // PosControl and Attitude both run in the fast loop, every SCHED_LOOP_RATE cycle (ArduCopter/Copter.cpp).
  const loopHz = usePicked((s) => s.params?.SCHED_LOOP_RATE ?? null);
  // PosHold gives an axis to the pilot while its stick is out of the dead zone; roll and pitch switch on their own.
  const stick = usePicked((s) => {
    if (!s.ok || (s.mode || "").toUpperCase() !== "POSHOLD") return null;
    const out = (a: Axis) => Math.abs(axisView(s, a).cmd) > 0.5;
    return axis === "roll" || axis === "pitch" ? out(axis) : out("roll") || out("pitch");
  });
  const wrapRef = useRef<HTMLDivElement>(null);
  const prefW = useMemo(() => preferredLayoutWidth(LAYERS), []);
  const [box, setBox] = useState({ w: 0, h: 0 });
  const layout = useMemo(() => layoutCopter(prefW, 0), [prefW]);
  const scale = fitScale(box.w, box.h, layout.width, layout.height);
  const modeKey = showAll ? "ALL" : link.mode;
  const closed = nodesLiveIn(modeKey);
  const live = !link.ok ? new Set<string>() : closed;
  const band = isBandId(sel) ? sel : null;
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
      if (!edgeShownIn(e, modeKey, closed, stick)) continue;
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
                <marker id="arr" markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto" markerUnits="userSpaceOnUse">
                  <polygon points="0 0, 8 4, 0 8" fill="#6b7884" />
                </marker>
                <marker id="arrHot" markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto" markerUnits="userSpaceOnUse">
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
                      {loopHz ? t("{band} · {hz} Hz", { band: t(g.label), hz: Math.round(loopHz) }) : t(g.label)}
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
                  {t("boundary · lean becomes desired angle")}
                </text>
              ) : null}
              {(() => {
                const vis = EDGES.flatMap((e) => {
                  const a = boxById.get(e.from);
                  const b = boxById.get(e.to);
                  if (!a || !b || !edgeShownIn(e, modeKey, closed, stick)) return [];
                  const on = link.ok && edgeLiveIn(e, modeKey, closed, stick);
                  const hot = !band && sel != null && (e.from === sel || e.to === sel);
                  const bandEdge = !!band && (nodeBand(e.from) === band || nodeBand(e.to) === band);
                  return [{ e, a, b, r: edgeRoute(a, b), on, hot, bandEdge, key: `${e.from}-${e.to}-${e.label}` }];
                });
                const seen = new Set<string>();
                const reqs = vis.flatMap((v) => {
                  const text = t(v.e.label);
                  if (!v.hot || seen.has(`${v.e.from}|${text}`)) return [];
                  seen.add(`${v.e.from}|${text}`);
                  return [{ key: v.key, text, a: v.a, b: v.b }];
                });
                const at = placeEdgeLabels(
                  reqs,
                  layout.nodes,
                  mapObstacles(layout, (l) => t(l), t("boundary · lean becomes desired angle")),
                  { w: layout.width, h: layout.height },
                );
                return (
                  <>
                    {vis.map((v) => (
                      <path
                        key={v.key}
                        d={v.r.d}
                        fill="none"
                        stroke={v.hot ? "#4fc3f7" : v.on ? "#6b7884" : "#2a333c"}
                        strokeWidth={v.hot ? 2.2 : 1.2}
                        strokeDasharray={v.on ? undefined : "4 4"}
                        opacity={sel && !v.hot && !v.bandEdge ? 0.22 : 1}
                        markerEnd={v.hot ? "url(#arrHot)" : v.on ? "url(#arr)" : undefined}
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
              const tune = isTuneNode(n);
              const later = isLaterNode(n);
              const cls = [
                "cnode",
                nodeBand(n.id),
                sel === n.id ? "sel" : inBand || neighbors.has(n.id) ? "rel" : "",
                !on || (band != null && !inBand) ? "dim" : "",
                marks.length ? "has-pid" : "",
                !knobs ? "struct" : tune ? "tune" : later ? "later" : "",
                axis === "d" && n.axes === "d" ? "d-on" : "",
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
                  <CardReadout node={n} axis={axis} on={on} />
                </button>
              );
            })}
          </div>
            </div>
          </div>
        </div>
        <div className="cmap-bar">
        <div className="cmap-key" aria-hidden="true">
          <span className="k-tune">{t("tune · manuals")}</span>
          <span className="k-later">{t("sometimes · Loiter")}</span>
          {NODES.some((n) => !hasKnobs(n)) ? <span className="k-struct">{t("dashed · no knobs")}</span> : null}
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
        <FrameGuide
          focus={
            band === "outer"
              ? axis === "d"
                ? "d"
                : "ne"
              : band === "inner"
                ? "att"
                : axis === "d"
                  ? "d"
                  : node?.axes ?? null
          }
        />
      </div>
    </div>
  );
}
