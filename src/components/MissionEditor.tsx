import { useState, type ReactElement } from "react";
import { useT } from "../i18n/i18n";
import {
  ACTS,
  MAX_ACTS,
  POINT_KINDS,
  actCmd,
  actSpec,
  actsFor,
  conditionClobbered,
  newAct,
  newCmdAct,
  newKind,
  otherActCmds,
  otherPointCmds,
  pointCmd,
  pointKindsFor,
  pointLabel,
  type Act,
  type ActKind,
  type LatLon,
  type Plan,
  type PointKind,
  type Pt,
  type Vehicle,
  withoutPoint,
} from "../lib/missionPlan";
import { ActIcon } from "./actIcons";
import { cmdByKind, paramIndex, storedOn, type CmdField, type CmdSpec, type ParamKey, type Params } from "../lib/missionCommands";

type T = ReturnType<typeof useT>;

/** In flight: done, waiting on its condition (with what is left), or not yet. */
export type ActState = { state: "done" | "wait" | "pending"; left?: string } | null;

/** The params `a` and `b` do not set: what the board had, or what the build sends by default. */
function actParams(act: Act, vehicle: Vehicle): Params {
  if (act.p) return act.p;
  return act.kind === "speed" ? [vehicle === "plane" ? 0 : 1, 0, 0, 0] : [0, 0, 0, 0];
}

/** Fields of the act's command that `a` and `b` do not cover. */
function extraFields(act: Act, vehicle: Vehicle): CmdField[] {
  const c = actCmd(act);
  if (!c) return [];
  if (act.kind === "cmd") return [...c.p, ...(c.xyz ?? [])].filter((f) => f.f[0] !== "p" || storedOn(f, vehicle));
  const spec = ACTS[act.kind];
  const own = new Set([spec.pa, spec.pb].filter(Boolean));
  if (act.kind === "jump") own.add("p1").add("p2");
  return c.p.filter((f) => !own.has(f.f as "p1" | "p2") && storedOn(f, vehicle));
}

function fieldValue(act: Act, f: CmdField, vehicle: Vehicle): number {
  if (f.f === "x" || f.f === "y" || f.f === "z") return act.xyz?.["xyz".indexOf(f.f)] ?? 0;
  return actParams(act, vehicle)[paramIndex(f.f as ParamKey)];
}

function fmt(v: number): string {
  return String(Math.round(v * 1000) / 1000);
}

/** The fields that differ from 0, as "label value unit". */
function fieldsText(act: Act, fields: CmdField[], vehicle: Vehicle, t: T): string {
  return fields
    .map((f) => [f, fieldValue(act, f, vehicle)] as const)
    .filter(([, v]) => v !== 0)
    .map(([f, v]) => `${t(f.label)} ${fmt(v)}${f.unit ? ` ${t(f.unit)}` : ""}`)
    .join(", ");
}

function baseText(act: Act, t: T): string {
  switch (act.kind) {
    case "speed":
      return t("Speed {v} m/s", { v: fmt(act.a) });
    case "servo":
      return t("Servo {ch} to {pwm}", { ch: act.a, pwm: act.b });
    case "relay":
      return t(act.b ? "Relay {n} on" : "Relay {n} off", { n: act.a });
    case "cam_dist":
      return act.a > 0 ? t("Camera every {v} m", { v: act.a }) : t("Camera off");
    case "jump":
      return act.b < 0 ? t("Jump to point {n}, forever", { n: act.a + 1 }) : t("Jump to point {n}, {k} times", { n: act.a + 1, k: act.b });
    case "roi":
      return t("Look at point {n}", { n: act.a + 1 });
    case "land_start":
      return t("Landing starts here");
    case "delay":
      return t("Wait {v} s", { v: act.a });
    case "distance":
      return t("Wait until {v} m from the next point", { v: act.a });
    case "yaw":
      return t("Wait for heading {v}°", { v: act.a });
    case "set_reverse":
      return act.a ? t("Drive in reverse") : t("Drive forwards");
    case "cmd":
      return t(cmdByKind(act.cmd ?? "")?.label ?? "Other command");
  }
}

export function actText(act: Act, t: T, vehicle: Vehicle = "copter"): string {
  const more = fieldsText(act, extraFields(act, vehicle), vehicle, t);
  return more ? `${baseText(act, t)} · ${more}` : baseText(act, t);
}

/** A few characters for the map badge. */
/**
 * A short value beside the action's icon, in the list and on the map: what tells two actions of one
 * group apart. Empty when the icon says enough; the full text is in the tooltip.
 */
export function actBadge(act: Act, t: T, vehicle: Vehicle = "copter"): string {
  switch (act.kind) {
    case "speed":
      return t("{v} m/s", { v: fmt(act.a) });
    case "servo":
      return `${act.a}·${act.b}`;
    case "relay":
      return `${act.a}${act.b ? "+" : "−"}`;
    case "cam_dist":
      return act.a > 0 ? t("{v} m", { v: act.a }) : "×";
    case "jump":
      return `→${act.a + 1} ${act.b < 0 ? "∞" : `×${act.b}`}`;
    case "roi":
      return `→${act.a + 1}`;
    case "land_start":
      return "";
    case "delay":
      return t("{v} s", { v: act.a });
    case "distance":
      return t("{v} m", { v: act.a });
    case "yaw":
      return `${act.a}°`;
    case "set_reverse":
      return act.a ? "" : "×";
    case "cmd": {
      // The first field with a unit that is set: the gimbal's pitch, the winch's length.
      const f = extraFields(act, vehicle).find((f) => f.unit && fieldValue(act, f, vehicle) !== 0);
      if (!f) return "";
      const v = fmt(fieldValue(act, f, vehicle));
      return f.unit === "deg" ? `${v}°` : `${v} ${t(f.unit!)}`;
    }
  }
}

/**
 * Which actions a condition holds back: each runs after the nearest condition before it.
 * A jump is not held: AP_Mission follows it while picking the next point, at once.
 */
export function gatedBy(acts: Act[]): (number | null)[] {
  let cond: number | null = null;
  return acts.map((a, i) => {
    const g = a.kind === "jump" ? null : cond;
    if (ACTS[a.kind].cond) cond = i;
    return g;
  });
}

/** Where a list of acts lives: after a point, or between the takeoff and the first point. */
type Owner = number | "pre";

export function MissionEditor({
  plan,
  setPlan,
  vehicle,
  origin,
  sel,
  onSelect,
  livePoint,
  actState,
}: {
  plan: Plan;
  setPlan: (fn: (p: Plan) => Plan) => void;
  vehicle: Vehicle;
  origin: LatLon | null;
  sel: number | null;
  onSelect: (i: number | null) => void;
  livePoint: number | null;
  actState: (point: number, act: number) => ActState;
}) {
  const t = useT();
  const rover = vehicle === "rover";
  const kinds = actsFor(vehicle);
  const others = otherActCmds(vehicle);
  const n = plan.points.length;
  const [preOpen, setPreOpen] = useState(false);
  /** The action whose fields are open, as "owner:index"; one at a time keeps the panel short. */
  const [openAct, setOpenAct] = useState<string | null>(null);
  const [showAll, setShowAll] = useState<Set<string>>(() => new Set());
  function toggleAll(key: string) {
    setShowAll((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  function editPoint(i: number, fn: (p: Pt) => Pt) {
    setPlan((p) => ({ ...p, points: p.points.map((pt, j) => (j === i ? fn(pt) : pt)) }));
  }

  function editActs(owner: Owner, fn: (acts: Act[]) => Act[]) {
    if (owner === "pre") {
      setPlan((p) => {
        const pre = fn(p.pre ?? []);
        const { pre: _old, ...rest } = p;
        return pre.length ? { ...rest, pre } : rest;
      });
      return;
    }
    editPoint(owner, (pt) => {
      const acts = fn(pt.acts ?? []);
      const { acts: _old, ...rest } = pt;
      return acts.length ? { ...rest, acts } : rest;
    });
  }

  function removePoint(i: number) {
    setPlan((p) => withoutPoint(p, i));
    if (sel === i) onSelect(null);
    else if (sel != null && sel > i) onSelect(sel - 1);
  }

  /** `value` is a point kind, or `cmd:<kind>` for another navigation command. */
  function setKind(i: number, value: string) {
    editPoint(i, (pt) => {
      const { hold: _h, cmd: _c, p: _p, kind: _k, ...next } = pt;
      if (value.startsWith("cmd:")) {
        const c = cmdByKind(value.slice(4));
        if (!c) return pt;
        return { ...next, kind: "cmd", cmd: c.kind, p: newCmdAct(c).p };
      }
      return { ...next, ...newKind(value as PointKind, vehicle) };
    });
  }

  function addAct(owner: Owner, value: string) {
    const at = owner === "pre" ? origin : plan.points[owner];
    let act: Act;
    if (value.startsWith("cmd:")) {
      const c = cmdByKind(value.slice(4));
      if (!c) return;
      act = newCmdAct(c, at ? { lat: at.lat, lon: at.lon, alt: plan.alt } : undefined);
    } else act = newAct(value as ActKind, owner === "pre" ? 0 : owner, vehicle);
    const count = (owner === "pre" ? plan.pre : plan.points[owner]?.acts)?.length ?? 0;
    editActs(owner, (acts) => [...acts, act].slice(0, MAX_ACTS));
    if (count < MAX_ACTS) setOpenAct(`${owner}:${count}`);
  }

  function setActField(owner: Owner, j: number, f: CmdField, v: number) {
    editActs(owner, (acts) =>
      acts.map((a, k) => {
        if (k !== j) return a;
        if (f.f === "x" || f.f === "y" || f.f === "z") {
          const xyz: [number, number, number] = [...(a.xyz ?? [0, 0, 0])] as [number, number, number];
          xyz["xyz".indexOf(f.f)] = v;
          return { ...a, xyz };
        }
        const p = [...actParams(a, vehicle)] as Params;
        p[paramIndex(f.f as ParamKey)] = v;
        return { ...a, p };
      }),
    );
  }

  function moveAct(owner: Owner, j: number, dir: -1 | 1) {
    editActs(owner, (list) => {
      const acts = [...list];
      const k = j + dir;
      if (k < 0 || k >= acts.length) return list;
      [acts[j], acts[k]] = [acts[k], acts[j]];
      return acts;
    });
    // The open action moves with its row.
    if (openAct === `${owner}:${j}`) setOpenAct(`${owner}:${j + dir}`);
    else if (openAct === `${owner}:${j + dir}`) setOpenAct(`${owner}:${j}`);
  }

  function numInput(value: number, f: NonNullable<(typeof ACTS)[ActKind]["a"]>, onChange: (v: number) => void, label: string) {
    if (f.point) {
      return (
        <select aria-label={label} value={Math.min(value, Math.max(0, n - 1))} onChange={(ev) => onChange(Number(ev.target.value))}>
          {plan.points.map((_, k) => (
            <option key={k} value={k}>
              {k + 1}
            </option>
          ))}
        </select>
      );
    }
    return <NumberBox value={value} min={f.min} max={f.max} step={f.step} label={label} onChange={onChange} />;
  }

  function fieldInput(f: CmdField, value: number, onChange: (v: number) => void, lastItem: number) {
    const label = `${t(f.label)}${f.unit ? `, ${t(f.unit)}` : ""}`;
    return (
      <label key={f.f} title={f.note ? t(f.note) : undefined}>
        {label}
        <NumberBox value={value} min={f.min} max={f.item ? lastItem : f.max} label={label} onChange={onChange} />
      </label>
    );
  }

  function addMenu(owner: Owner, count: number) {
    return (
      <select
        aria-label={t("Add an action")}
        value=""
        disabled={count >= MAX_ACTS}
        onChange={(ev) => {
          if (ev.target.value) addAct(owner, ev.target.value);
        }}
      >
        <option value="">{t("+ action or condition")}</option>
        <optgroup label={t("Actions")}>
          {kinds
            .filter((k) => !ACTS[k].cond)
            .map((k) => (
              <option key={k} value={k}>
                {t(ACTS[k].label)}
              </option>
            ))}
        </optgroup>
        <optgroup label={t("Conditions")}>
          {kinds
            .filter((k) => ACTS[k].cond)
            .map((k) => (
              <option key={k} value={k}>
                {t(ACTS[k].label)}
              </option>
            ))}
        </optgroup>
        <optgroup label={t("Other commands")}>
          {others.map((c) => (
            <option key={c.kind} value={`cmd:${c.kind}`}>
              {t(c.label)}
            </option>
          ))}
        </optgroup>
      </select>
    );
  }

  const lastItem = 400;

  function actList(owner: Owner, acts: Act[], open: boolean) {
    if (!acts.length) return null;
    const gates = gatedBy(acts);
    if (!open) {
      // A closed point shows its actions as chips: the icon and a short value, the full text on hover.
      return (
        <ul className="mission-act-chips">
          {acts.map((a, j) => {
            const st = owner === "pre" ? null : actState(owner, j);
            const text = actText(a, t, vehicle);
            const short = actBadge(a, t, vehicle);
            const cls = ["mission-act-chip", ACTS[a.kind].cond ? "cond" : "", gates[j] != null ? "gated" : "", st ? st.state : ""].filter(Boolean).join(" ");
            return (
              <li key={j} className={cls} title={st?.state === "wait" && st.left ? `${text} · ${st.left}` : text}>
                <ActIcon act={a} label={text} />
                {short ? <span>{short}</span> : null}
              </li>
            );
          })}
        </ul>
      );
    }
    return (
      <ul className="mission-acts-list">
        {acts.map((a, j) => {
          const spec = actSpec(a.kind, vehicle);
          const c = actCmd(a);
          const st = owner === "pre" ? null : actState(owner, j);
          const key = `${owner}:${j}`;
          const expanded = openAct === key;
          const cls = ["mission-act", spec.cond ? "cond" : "", gates[j] != null ? "gated" : "", st ? st.state : "", expanded ? "open" : ""]
            .filter(Boolean)
            .join(" ");
          // Fields left at 0 wait behind "more", so an action shows what it was set to.
          const extra = expanded ? extraFields(a, vehicle) : [];
          const set = extra.filter((f) => fieldValue(a, f, vehicle) !== 0);
          const lead = set.length || spec.a ? set : extra.slice(0, 1);
          const shown = showAll.has(key) ? extra : lead;
          const hidden = extra.length - shown.length;
          return (
            <li key={j} className={cls}>
              <div className="mission-act-row">
                <button
                  type="button"
                  className="mission-act-head"
                  aria-expanded={expanded}
                  onClick={() => setOpenAct(expanded ? null : key)}
                  title={c ? `MAV_CMD_${c.mav}` : undefined}
                >
                  <ActIcon act={a} />
                  <span className="mission-act-text">
                    {st?.state === "done" ? "✓ " : ""}
                    {expanded ? baseText(a, t) : actText(a, t, vehicle)}
                    {st?.state === "wait" && st.left ? ` · ${st.left}` : ""}
                  </span>
                </button>
                <span className="mission-act-tools">
                  <button type="button" aria-label={t("Move up")} disabled={j === 0} onClick={() => moveAct(owner, j, -1)}>
                    ↑
                  </button>
                  <button type="button" aria-label={t("Move down")} disabled={j === acts.length - 1} onClick={() => moveAct(owner, j, 1)}>
                    ↓
                  </button>
                  <button
                    type="button"
                    aria-label={t("Remove action")}
                    onClick={() => {
                      setOpenAct(null);
                      editActs(owner, (list) => list.filter((_, k) => k !== j));
                    }}
                  >
                    ×
                  </button>
                </span>
              </div>
              {expanded && a.kind === "land_start" ? (
                <p className="mission-hint">{t("ArduPlane will not arm with this in the mission unless RTL_AUTOLAND is set.")}</p>
              ) : null}
              {expanded && (spec.a || spec.b || extra.length || (a.at && c?.loc)) ? (
                <div className="mission-act-fields">
                  {spec.a ? (
                    <label>
                      {t(spec.a.label)}
                      {numInput(a.a, spec.a, (v) => editActs(owner, (list) => list.map((x, k) => (k === j ? { ...x, a: v, ...(a.kind === "roi" ? { at: undefined } : {}) } : x))), t(spec.a.label))}
                    </label>
                  ) : null}
                  {spec.b ? (
                    <label>
                      {t(spec.b.label)}
                      {numInput(a.b, spec.b, (v) => editActs(owner, (list) => list.map((x, k) => (k === j ? { ...x, b: v } : x))), t(spec.b.label))}
                    </label>
                  ) : null}
                  {shown.map((f) => fieldInput(f, fieldValue(a, f, vehicle), (v) => setActField(owner, j, f, v), lastItem))}
                  {a.at && c?.loc && a.kind === "cmd" ? (
                    <label>
                      {t("Altitude, m")}
                      <NumberBox
                        value={a.at.alt}
                        min={-10000}
                        max={10000}
                        label={t("Altitude, m")}
                        onChange={(v) => editActs(owner, (list) => list.map((x, k) => (k === j && x.at ? { ...x, at: { ...x.at, alt: v } } : x)))}
                      />
                    </label>
                  ) : null}
                  {a.at && c?.loc && origin ? <span className="mission-hint">{placeText(a.at, origin, t)}</span> : null}
                  {hidden > 0 || showAll.has(key) ? (
                    <button type="button" className="mission-act-more" onClick={() => toggleAll(key)}>
                      {hidden > 0 ? t("{n} more fields", { n: hidden }) : t("Fewer fields")}
                    </button>
                  ) : null}
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>
    );
  }

  const pre = plan.pre ?? [];

  return (
    <ol className="mission-pts">
      <li className={preOpen ? "sel mission-pre" : "mission-pre"}>
        <div className="mission-pt-row">
          <button type="button" className="mission-pt-name" aria-expanded={preOpen} onClick={() => setPreOpen((v) => !v)}>
            <span className="mission-pt-num mission-pt-num-start">0</span>
            <KindIcon kind={rover ? "start" : "takeoff"} label={rover ? t("Start") : t("Take off")} />
            <span className="mission-pt-pos">{rover ? t("Start") : plan.takeoff === false ? t("No takeoff item") : t("Take off")}</span>
            {pre.length ? (
              <span className="mission-pt-hold" title={t("{n} before the first point", { n: pre.length })}>
                +{pre.length}
              </span>
            ) : null}
          </button>
        </div>
        {preOpen && plan.takeoff !== false && vehicle === "plane" ? (
          <div className="mission-pt-edit">
            <label>
              {t("minimum pitch")}, {t("deg")}
              <NumberBox
                value={plan.takeoff?.p1 ?? 0}
                min={0}
                max={90}
                label={t("minimum pitch")}
                onChange={(v) => setPlan((p) => ({ ...p, takeoff: { p1: v } }))}
              />
            </label>
          </div>
        ) : null}
        {preOpen ? <div className="mission-section">{t("Actions")}</div> : null}
        {actList("pre", pre, preOpen)}
        {preOpen ? (
          <div className="mission-pt-edit">
            {addMenu("pre", pre.length)}
            <p className="mission-hint">
              {rover
                ? t("Runs when the mission starts, before the vehicle drives to the first point.")
                : t("Runs right after the takeoff, before the vehicle flies to the first point.")}
            </p>
          </div>
        ) : null}
      </li>
      {plan.points.map((p, i) => {
        const rel = origin ? toNE(p, origin) : null;
        const kind = p.kind ?? "wp";
        const acts = p.acts ?? [];
        const open = sel === i;
        const c = pointCmd(p);
        const name = kind === "cmd" ? t(c?.label ?? "Other command") : t(pointLabel(kind, vehicle));
        const defAlt = kind === "land" ? 0 : plan.alt;
        const fields = open && c ? c.p.filter((f) => storedOn(f, vehicle) && !(POINT_KINDS[kind].hold && f.f === "p1")) : [];
        return (
          <li key={i} className={(livePoint === i ? "on " : "") + (open ? "sel" : "")}>
            <div className="mission-pt-row">
              <button
                type="button"
                className="mission-pt-name"
                aria-expanded={open}
                onClick={() => onSelect(open ? null : i)}
                title={c ? `${name} · MAV_CMD_${c.mav}` : name}
                aria-label={[t("Waypoint {n}", { n: i + 1 }), name, rel ? posText(rel).join(" · ") : ""].filter(Boolean).join(" · ")}
              >
                <span className="mission-pt-num">{i + 1}</span>
                <KindIcon kind={kind} label={name} />
                <span className="mission-pt-pos">
                  {rel ? (
                    <>
                      <span>{posText(rel)[0]}</span>
                      <span>{posText(rel)[1]}</span>
                    </>
                  ) : null}
                </span>
                {p.alt != null && !rover ? <span className="mission-pt-alt">{t("{v} m", { v: fmt(p.alt) })}</span> : null}
                {(kind === "wp" || kind === "spline") && vehicle !== "plane" && p.p?.[0] ? <span className="mission-pt-hold">{t("{v} s", { v: p.p[0] })}</span> : null}
                {p.hold != null && POINT_KINDS[kind].hold ? (
                  <span className="mission-pt-hold">{kind === "time" ? t("{v} s", { v: p.hold }) : `×${p.hold}`}</span>
                ) : null}
              </button>
              <button type="button" className="mission-pt-del" aria-label={t("Remove waypoint")} title={t("Remove waypoint")} onClick={() => removePoint(i)}>
                ×
              </button>
            </div>
            {open ? (
              <div className="mission-pt-edit">
                <label>
                  {t("Point type")}
                  <select value={kind === "cmd" ? `cmd:${p.cmd}` : kind} onChange={(ev) => setKind(i, ev.target.value)}>
                    {pointKindsFor(vehicle).map((k) => (
                      <option key={k} value={k}>
                        {t(pointLabel(k, vehicle))}
                      </option>
                    ))}
                    <optgroup label={t("Other commands")}>
                      {pointChoices(vehicle, c).map((o) => (
                        <option key={o.kind} value={`cmd:${o.kind}`}>
                          {t(o.label)}
                        </option>
                      ))}
                    </optgroup>
                  </select>
                </label>
                {POINT_KINDS[kind].hold ? (
                  <label>
                    {t(POINT_KINDS[kind].hold!.label)}
                    {numInput(p.hold ?? POINT_KINDS[kind].hold!.def, POINT_KINDS[kind].hold!, (v) => editPoint(i, (pt) => ({ ...pt, hold: v })), t(POINT_KINDS[kind].hold!.label))}
                  </label>
                ) : null}
                {rover ? null : (
                  <label title={p.alt == null ? t("Follows the plan altitude") : undefined}>
                    {p.frame === "absolute" ? t("Altitude above sea level, m") : p.frame === "terrain" ? t("Altitude above terrain, m") : t("Altitude, m")}
                    <NumberBox
                      value={p.alt ?? defAlt}
                      min={-10000}
                      max={10000}
                      label={t("Altitude, m")}
                      onChange={(v) =>
                        editPoint(i, (pt) => {
                          const { alt: _a, ...rest } = pt;
                          return v === defAlt && !pt.frame ? rest : { ...rest, alt: v };
                        })
                      }
                    />
                  </label>
                )}
                {fields.map((f) =>
                  fieldInput(
                    f,
                    (p.p ?? [0, 0, 0, 0])[paramIndex(f.f as ParamKey)],
                    (v) =>
                      editPoint(i, (pt) => {
                        const next = [...(pt.p ?? [0, 0, 0, 0])] as Params;
                        next[paramIndex(f.f as ParamKey)] = v;
                        return { ...pt, p: next };
                      }),
                    lastItem,
                  ),
                )}
              </div>
            ) : null}
            {conditionClobbered(plan, i, vehicle) ? (
              <p className="mission-hint mission-warn">
                {t("ArduPlane: the circle at the next point overwrites this condition, so the actions after it may never run.")}
              </p>
            ) : null}
            {open ? <div className="mission-section">{t("Actions")}</div> : null}
            {actList(i, acts, open)}
            {open ? (
              <div className="mission-pt-edit">
                {addMenu(i, acts.length)}
                <p className="mission-hint">
                  {rover
                    ? t("Runs when this point is reached, while the vehicle drives on. A condition holds only the actions below it.")
                    : t("Runs when this point is reached, while the vehicle flies on. A condition holds only the actions below it.")}
                </p>
              </div>
            ) : null}
          </li>
        );
      })}
    </ol>
  );
}

/** Other navigation commands a point can be; the current one stays listed even on another vehicle. */
function pointChoices(vehicle: Vehicle, current: CmdSpec | undefined): CmdSpec[] {
  const list = otherPointCmds(vehicle);
  return current && !list.includes(current) && !["waypoint", "spline", "loiter_time", "loiter_turns", "land"].includes(current.kind) ? [current, ...list] : list;
}

/** A number field that only reports values inside its range, and shows the value again when left. */
function NumberBox({ value, min, max, step, label, onChange }: { value: number; min?: number; max?: number; step?: number; label: string; onChange: (v: number) => void }) {
  return (
    <input
      type="number"
      aria-label={label}
      min={min}
      max={max}
      step={step ?? "any"}
      value={value}
      onChange={(ev) => {
        const v = Number(ev.target.value);
        if (ev.target.value.trim() !== "" && Number.isFinite(v) && (min == null || v >= min) && (max == null || v <= max)) onChange(v);
      }}
      onBlur={(ev) => {
        ev.currentTarget.value = String(value);
      }}
    />
  );
}

function placeText(at: LatLon & { alt: number }, origin: LatLon, t: T): string {
  if (Math.abs(at.lat) < 1e-7 && Math.abs(at.lon) < 1e-7) return t("Where the vehicle is");
  return posText(toNE(at, origin)).join(" · ");
}

/** Metres from home, with the side instead of a minus: "40 W" reads better than "-40 E". */
function posText(rel: { n: number; e: number }): [string, string] {
  return [rel.n < 0 ? `${-rel.n} S` : `${rel.n} N`, rel.e < 0 ? `${-rel.e} W` : `${rel.e} E`];
}

const KIND_SHAPES: Record<PointKind | "takeoff" | "start", ReactElement> = {
  wp: <circle cx="8" cy="8" r="2.6" fill="currentColor" stroke="none" />,
  spline: <path d="M1.5 10c2-4.5 4.5-4.5 6.5 0s4.5 4.5 6.5 0" />,
  time: (
    <>
      <circle cx="8" cy="8" r="5.6" />
      <path d="M8 4.8V8l2.2 1.6" />
    </>
  ),
  turns: (
    <>
      <path d="M13.4 8.6a5.5 5.5 0 1 1-1.7-4.5" />
      <path d="M12.2 1.6v3h-3" />
    </>
  ),
  land: <path d="M8 2v8M5 7l3 3 3-3M2.5 13.5h11" />,
  cmd: <path d="M8 2.5 13.5 8 8 13.5 2.5 8Z" />,
  takeoff: <path d="M8 14V6M5 9l3-3 3 3M2.5 2.5h11" />,
  start: <path d="M4 14V2.5M4 3h8.5l-2 3 2 3H4" />,
};

function KindIcon({ kind, label }: { kind: PointKind | "takeoff" | "start"; label: string }) {
  return (
    <svg className={`mission-kind ${kind}`} viewBox="0 0 16 16" role="img" aria-label={label}>
      {KIND_SHAPES[kind]}
    </svg>
  );
}

function toNE(p: LatLon, origin: LatLon): { n: number; e: number } {
  const north = (p.lat - origin.lat) * 111_320;
  const east = (p.lon - origin.lon) * 111_320 * Math.cos((origin.lat * Math.PI) / 180);
  return { n: Math.round(north), e: Math.round(east) };
}
