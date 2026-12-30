import "./SitlPhysics.css";
import { useMemo, useRef, useState } from "react";
import { useT } from "../i18n/i18n";
import { AERO_FIELDS, FRAME_FIELDS, PLANE_OPTIONS, SITL_MODELS, fileFor, sitlModel, type ModelFile, type SitlField, type SitlModel } from "../lib/sitlModels";

type Vehicle = "copter" | "plane";
type SetKey = (key: string, value: number | number[] | undefined) => void;
type ClearKeys = (keys: string[]) => void;

/** Frame values by what they describe. Mass and size stay outside the groups; a key not named here goes to the last group. */
const FRAME_GROUPS: [string, string[]][] = [
  ["Battery", ["maxVoltage", "battCapacityAh", "refBatRes"]],
  ["Hover point", ["refVoltage", "refCurrent", "hoverThrOut", "propExpo", "refAlt"]],
  ["Motors and ESC", ["pwmMin", "pwmMax", "spin_min", "spin_max", "slew_max", "refRotRate"]],
  ["Drag and inertia", ["refSpd", "refAngle", "disc_area", "mdrag_coef", "bbdrag_coef", "moment_inertia"]],
];
const FRAME_TOP = ["mass", "diagonal_size"];
/** ArduPilot 4.8 and later keep the frame values in SIM_FRM_ parameters too. */
const FRAME_PARAMS = FRAME_FIELDS.some((f) => f.param);
/** Plane coefficients by the force or moment they make. A key that matches none goes to the last group. */
const AERO_GROUPS: [string, (key: string) => boolean][] = [
  ["Wing and lift", (k) => ["s", "b", "c", "mcoeff", "oswald", "alpha_stall"].includes(k) || k.startsWith("c_lift")],
  ["Drag and side force", (k) => k.startsWith("c_drag") || k.startsWith("c_y_")],
  ["Roll, pitch and yaw moments", (k) => k.startsWith("c_l_") || k.startsWith("c_m_") || k.startsWith("c_n_")],
  ["Surfaces and balance", () => true],
];

/**
 * The physics of the next start: every model the catalog has, the plane options, and the JSON model file (frame
 * scalars, each motor's place and turn, plane coefficients). An empty field keeps ArduPilot's value, which shows as
 * the placeholder. All of it applies at Start.
 */
export function SitlPhysics({
  vehicle,
  modelId,
  options,
  file,
  disabled,
  runningArg,
  runningFile,
  onModel,
  onOptions,
  onFile,
}: {
  vehicle: Vehicle;
  modelId: string;
  options: string[];
  file: ModelFile | undefined;
  disabled: boolean;
  /** `-M` value of the run that is up, when there is one. */
  runningArg: string;
  runningFile: string;
  onModel: (id: string) => void;
  onOptions: (next: string[]) => void;
  onFile: (next: ModelFile | undefined) => void;
}) {
  const t = useT();
  const model = sitlModel(vehicle, modelId) ?? SITL_MODELS[vehicle][0];
  const groups = useMemo(() => {
    const out = new Map<string, SitlModel[]>();
    for (const m of SITL_MODELS[vehicle]) out.set(m.group, [...(out.get(m.group) ?? []), m]);
    return [...out.entries()];
  }, [vehicle]);
  const used = fileFor(model, file);
  const fileInput = useRef<HTMLInputElement>(null);
  const [err, setErr] = useState("");
  const label = (m: SitlModel) => (m.vehicle === "plane" ? t(m.label) : m.label);
  const changed = used ? Object.keys(used).length : 0;

  const setKey: SetKey = (key, value) => {
    const next: ModelFile = { ...(file ?? {}) };
    if (value === undefined) delete next[key];
    else next[key] = value;
    onFile(Object.keys(next).length ? next : undefined);
  };
  const clearKeys: ClearKeys = (keys) => {
    const next: ModelFile = { ...(file ?? {}) };
    for (const k of keys) delete next[k];
    onFile(Object.keys(next).length ? next : undefined);
  };

  function onImport(ev: React.ChangeEvent<HTMLInputElement>) {
    const f = ev.target.files?.[0];
    ev.target.value = "";
    if (!f) return;
    f.text().then((text) => {
      try {
        // ArduPilot's example files open with # comment lines before the object.
        const body = text.replace(/^\s*#.*$/gm, "");
        const parsed = JSON.parse(body) as Record<string, unknown>;
        const clean: ModelFile = {};
        for (const [k, v] of Object.entries(parsed)) {
          if (typeof v === "number" && Number.isFinite(v)) clean[k] = v;
          else if (Array.isArray(v) && v.length === 3 && v.every((n) => typeof n === "number" && Number.isFinite(n))) clean[k] = v as number[];
        }
        const kept = fileFor(model, clean);
        setErr(kept ? "" : t("This file has no key {model} reads.", { model: label(model) }));
        if (kept) onFile({ ...(file ?? {}), ...kept });
      } catch {
        setErr(t("Not a JSON model file."));
      }
    });
  }

  function onExport() {
    if (!used) return;
    const blob = new Blob([JSON.stringify(used, null, 2) + "\n"], {
      type: "application/json",
    });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `${model.id}.json`;
    a.click();
    URL.revokeObjectURL(a.href);
  }

  const reads = model.frame_json || model.aero_json;
  return (
    <div className="sitl-phys">
      <select className="sitl-phys-model" value={model.id} disabled={disabled} aria-label={t("Physics")} onChange={(ev) => onModel(ev.target.value)}>
        {groups.map(([group, list]) => (
          <optgroup key={group} label={vehicle === "plane" ? t(group) : group}>
            {list.map((m) => (
              <option key={m.id} value={m.id}>
                {label(m)}
              </option>
            ))}
          </optgroup>
        ))}
      </select>
      <p
        className="sim-note"
        title={t("-M {model} · {n} parameters on a fresh EEPROM", {
          model: model.model,
          n: Object.keys(model.params).length,
        })}
      >
        {model.motors ? t("{n} motors", { n: model.motors }) : label(model)}
        {" · "}
        {t("applies at the next Start")}
      </p>
      {model.options ? (
        <div className="sitl-phys-opts" role="group" aria-label={t("Plane options")}>
          {PLANE_OPTIONS.map((o) => {
            const on = options.includes(o.suffix);
            return (
              <label key={o.suffix} className="sitl-phys-check">
                <input
                  type="checkbox"
                  checked={on}
                  disabled={disabled}
                  onChange={() => onOptions(on ? options.filter((x) => x !== o.suffix) : [...options, o.suffix])}
                />
                {t(o.label)}
              </label>
            );
          })}
        </div>
      ) : null}
      {model.frame_json ? <FramePanel model={model} file={file} disabled={disabled} setKey={setKey} clearKeys={clearKeys} /> : null}
      {model.aero_json ? <AeroGroups file={file} disabled={disabled} setKey={setKey} /> : null}
      {reads ? (
        <div className="sitl-phys-foot">
          <span className={changed ? "sitl-phys-count on" : "sitl-phys-count"}>{changed ? t("{n} changed", { n: changed }) : t("ArduPilot's values")}</span>
          {changed ? (
            <button type="button" className="sitl-phys-link" disabled={disabled} onClick={() => onFile(undefined)}>
              {t("Reset all")}
            </button>
          ) : null}
          <span className="sitl-phys-io">
            <button type="button" disabled={disabled} onClick={() => fileInput.current?.click()} title={t("Load a JSON model file")}>
              {t("Import")}
            </button>
            <button type="button" disabled={!used} onClick={onExport} title={t("Save these keys as a JSON model file")}>
              {t("Export")}
            </button>
          </span>
          <input ref={fileInput} type="file" accept=".json,application/json" hidden onChange={onImport} />
        </div>
      ) : (
        <p className="sim-note">{t("This physics reads no model file.")}</p>
      )}
      {err ? <p className="sim-note hot">{err}</p> : null}
      {runningArg ? (
        <p className="sim-note" title={runningFile || undefined}>
          {t("Running: -M {arg}", { arg: runningArg })}
        </p>
      ) : null}
    </div>
  );
}

function num(raw: string): number | undefined {
  if (!raw.trim()) return undefined;
  const n = Number(raw);
  return Number.isFinite(n) ? n : undefined;
}

const round = (n: number) => Math.round(n * 1000) / 1000;

/** Mass and size, the motor diagram with the chosen motor's editor, and the other frame values in groups. */
function FramePanel({
  model,
  file,
  disabled,
  setKey,
  clearKeys,
}: {
  model: SitlModel;
  file: ModelFile | undefined;
  disabled: boolean;
  setKey: SetKey;
  clearKeys: ClearKeys;
}) {
  const t = useT();
  const byKey = new Map(FRAME_FIELDS.map((f) => [f.key, f]));
  const listed = new Set([...FRAME_TOP, ...FRAME_GROUPS.flatMap(([, keys]) => keys), "num_motors"]);
  const rest = FRAME_FIELDS.filter((f) => !listed.has(f.key));
  const grouped = FRAME_GROUPS.map(([title, keys], i) => {
    const fields = keys.map((k) => byKey.get(k)).filter((f): f is SitlField => !!f);
    return [title, i === FRAME_GROUPS.length - 1 ? [...fields, ...rest] : fields] as const;
  });
  return (
    <div className="sitl-phys-frame">
      {FRAME_TOP.map((k) => byKey.get(k)).map((f) =>
        f ? <FieldRow key={f.key} field={f} value={file?.[f.key]} disabled={disabled} onChange={(v) => setKey(f.key, v)} /> : null,
      )}
      <MotorMap model={model} file={file} disabled={disabled} setKey={setKey} clearKeys={clearKeys} />
      {grouped.map(([title, fields]) => (
        <FieldGroup key={title} title={t(title)} fields={fields} file={file} disabled={disabled} setKey={setKey} />
      ))}
      {FRAME_PARAMS && file && Object.keys(file).length ? (
        <p className="sim-note">{t("A frame value becomes the default of its SIM_FRM_ parameter; a stored SIM_FRM_ value wins. Wipe applies it.")}</p>
      ) : null}
    </div>
  );
}

/** The plane coefficients, split by the force or moment each one makes. */
function AeroGroups({ file, disabled, setKey }: { file: ModelFile | undefined; disabled: boolean; setKey: SetKey }) {
  const t = useT();
  const taken = new Set<string>();
  const groups = AERO_GROUPS.map(([title, test]) => {
    const fields = AERO_FIELDS.filter((f) => !taken.has(f.key) && test(f.key));
    for (const f of fields) taken.add(f.key);
    return [title, fields] as const;
  });
  return (
    <div className="sitl-phys-aero">
      <b>{t("Aerodynamics")}</b>
      {groups.map(([title, fields]) =>
        fields.length ? <FieldGroup key={title} title={t(title)} fields={fields} file={file} disabled={disabled} setKey={setKey} /> : null,
      )}
    </div>
  );
}

/** A collapsible list of fields; the summary counts the ones set. */
function FieldGroup({
  title,
  fields,
  file,
  disabled,
  setKey,
}: {
  title: string;
  fields: SitlField[];
  file: ModelFile | undefined;
  disabled: boolean;
  setKey: SetKey;
}) {
  const t = useT();
  const set = fields.filter((f) => file?.[f.key] !== undefined).length;
  return (
    <details className="sitl-phys-grp">
      <summary>
        {title}
        {set ? <span className="sitl-phys-badge">{t("{n} changed", { n: set })}</span> : null}
      </summary>
      {fields.map((f) => (
        <FieldRow key={f.key} field={f} value={file?.[f.key]} disabled={disabled} onChange={(v) => setKey(f.key, v)} />
      ))}
    </details>
  );
}

function FieldRow({
  field,
  value,
  disabled,
  onChange,
}: {
  field: SitlField;
  value: number | number[] | undefined;
  disabled: boolean;
  onChange: (v: number | number[] | undefined) => void;
}) {
  const t = useT();
  const title = [t(field.label), field.unit, field.param].filter(Boolean).join(" · ");
  const set = value !== undefined;
  return (
    <div className={set ? "sitl-phys-field set" : "sitl-phys-field"} title={title}>
      <label>
        <span>
          {t(field.label)}
          {field.unit ? <i> {field.unit}</i> : null}
        </span>
        {field.vector ? (
          <VectorInput
            value={Array.isArray(value) ? value : undefined}
            def={Array.isArray(field.def) ? field.def : [0, 0, 0]}
            disabled={disabled}
            onChange={onChange}
          />
        ) : (
          <input
            type="number"
            step="any"
            value={typeof value === "number" ? value : ""}
            placeholder={typeof field.def === "number" ? String(field.def) : ""}
            disabled={disabled}
            onChange={(ev) => onChange(num(ev.target.value))}
          />
        )}
      </label>
      <ResetButton show={set} disabled={disabled} onClick={() => onChange(undefined)} />
    </div>
  );
}

function ResetButton({ show, disabled, onClick }: { show: boolean; disabled: boolean; onClick: () => void }) {
  const t = useT();
  if (!show) return <span className="sitl-phys-x" aria-hidden="true" />;
  return (
    <button
      type="button"
      className="sitl-phys-x"
      disabled={disabled}
      onClick={onClick}
      title={t("Back to ArduPilot's value")}
      aria-label={t("Back to ArduPilot's value")}
    >
      ×
    </button>
  );
}

/** x, y, z. Clearing all three removes the key; one filled fills the others with the default. */
function VectorInput({
  value,
  def,
  disabled,
  onChange,
}: {
  value: number[] | undefined;
  def: number[];
  disabled: boolean;
  onChange: (v: number[] | undefined) => void;
}) {
  return (
    <span className="sitl-phys-vec">
      {[0, 1, 2].map((i) => (
        <input
          key={i}
          type="number"
          step="any"
          value={value ? value[i] : ""}
          placeholder={String(def[i] ?? 0)}
          disabled={disabled}
          aria-label={["x", "y", "z"][i]}
          onChange={(ev) => {
            const n = num(ev.target.value);
            const base = value ? [...value] : [...def];
            if (n === undefined) {
              base[i] = def[i] ?? 0;
              const same = base.every((x, k) => x === (def[k] ?? 0));
              onChange(same ? undefined : base);
              return;
            }
            base[i] = n;
            onChange(base);
          }}
        />
      ))}
    </span>
  );
}

type MotorDot = {
  i: number;
  x: number;
  y: number;
  z: number;
  yaw: number;
  moved: boolean;
  turned: boolean;
  tilted: boolean;
};

/** Each motor where the physics puts it: the frame's angle at the diagonal, or the file's position. x forward, y right. */
function motorDots(model: SitlModel, file: ModelFile | undefined): MotorDot[] {
  const n = model.motors ?? 0;
  const layout = model.motor_layout ?? [];
  const diag = typeof file?.diagonal_size === "number" ? file.diagonal_size : Number(FRAME_FIELDS.find((f) => f.key === "diagonal_size")?.def ?? 0.35);
  return Array.from({ length: n }, (_, k) => {
    const i = k + 1;
    const [angle, frameYaw] = layout[k] ?? [(360 / n) * k, k % 2 ? -1 : 1];
    const a = (angle * Math.PI) / 180;
    const pos = file?.[`motor${i}_position`];
    const yaw = file?.[`motor${i}_yaw`];
    const vec = file?.[`motor${i}_vector`];
    const moved = Array.isArray(pos) && pos.some((v) => v !== 0);
    const [x, y, z] = moved ? (pos as number[]) : [Math.cos(a) * diag, Math.sin(a) * diag, 0];
    const turned = typeof yaw === "number" && yaw !== 0;
    return {
      i,
      x,
      y,
      z,
      yaw: turned ? (yaw as number) : frameYaw,
      moved,
      turned,
      tilted: Array.isArray(vec) && vec.some((v) => v !== 0),
    };
  });
}

/** Top view of the frame. Clicking a motor opens its turn, place and thrust direction. */
function MotorMap({
  model,
  file,
  disabled,
  setKey,
  clearKeys,
}: {
  model: SitlModel;
  file: ModelFile | undefined;
  disabled: boolean;
  setKey: SetKey;
  clearKeys: ClearKeys;
}) {
  const t = useT();
  const [sel, setSel] = useState(0);
  const dots = motorDots(model, file);
  if (!dots.length) return null;
  const reach = Math.max(0.05, ...dots.map((d) => Math.hypot(d.x, d.y)));
  const keyOf = (d: MotorDot) => `${round(d.x)},${round(d.y)}`;
  const coaxial = new Set(dots.map(keyOf)).size < dots.length;
  const scale = (coaxial ? 52 : 70) / reach;
  // Coaxial motors share a place: the later one is drawn further out along its arm.
  const seen = new Map<string, number>();
  const placed = dots.map((d) => {
    const key = keyOf(d);
    const stack = seen.get(key) ?? 0;
    seen.set(key, stack + 1);
    const len = Math.hypot(d.x, d.y) * scale;
    const out = len > 1 ? 1 + (stack * 26) / len : 1;
    return { ...d, sx: d.y * scale * out, sy: -d.x * scale * out, r: coaxial ? 10 : 12, stack };
  });
  const current = dots.find((d) => d.i === sel);
  const edits = dots.filter((d) => d.moved || d.turned || d.tilted).length;
  return (
    <div className="sitl-phys-map">
      <div className="sitl-phys-maphead">
        <b>{t("Motors")}</b>
        {edits ? <span className="sitl-phys-badge">{t("{n} changed", { n: edits })}</span> : null}
      </div>
      <svg viewBox="-100 -100 200 200" role="group" aria-label={t("Motor layout, top view")}>
        <path className="sitl-phys-nose" d="M0 -96 L7 -84 L-7 -84 Z" />
        <text className="sitl-phys-front" x="0" y="-74">
          {t("front")}
        </text>
        <rect className="sitl-phys-body" x="-11" y="-14" width="22" height="28" rx="5" />
        {placed
          .filter((d) => !d.stack || coaxial)
          .map((d) => (
            <line key={`arm${d.i}`} className="sitl-phys-arm" x1="0" y1="0" x2={d.sx} y2={d.sy} />
          ))}
        {placed.map((d) => {
          const on = d.i === sel;
          const cls = ["sitl-phys-motor", d.yaw < 0 ? "cw" : "ccw", on ? "on" : "", d.moved || d.turned || d.tilted ? "set" : ""].join(" ");
          // Arc arrow around the motor in its turning direction: CW is clockwise on the screen.
          const r = d.r + 4;
          const dir = d.yaw < 0 ? 1 : 0;
          const ex = d.sx + r * Math.cos(dir ? 0.6 : 2.54);
          const ey = d.sy - r * Math.sin(dir ? 0.6 : 2.54);
          return (
            <g
              key={d.i}
              className={cls}
              tabIndex={disabled ? -1 : 0}
              role="button"
              aria-pressed={on}
              aria-label={t("Motor {n}", { n: d.i })}
              onClick={() => setSel(on ? 0 : d.i)}
              onKeyDown={(ev) => {
                if (ev.key === "Enter" || ev.key === " ") {
                  ev.preventDefault();
                  setSel(on ? 0 : d.i);
                }
              }}
            >
              <path className="spin" d={`M ${d.sx} ${d.sy - r} A ${r} ${r} 0 0 ${dir} ${ex} ${ey}`} />
              <circle cx={d.sx} cy={d.sy} r={d.r} />
              <text x={d.sx} y={d.sy + 3.5}>
                {d.i}
              </text>
            </g>
          );
        })}
      </svg>
      <span className="sitl-phys-legend">
        <i className="ccw" /> {t("CCW")} <i className="cw" /> {t("CW")}
      </span>
      {current ? (
        <MotorEditor model={model} dot={current} file={file} disabled={disabled} setKey={setKey} clearKeys={clearKeys} />
      ) : (
        <p className="sim-note">{t("Click a motor to change its turn, place or thrust direction.")}</p>
      )}
    </div>
  );
}

function MotorEditor({
  model,
  dot,
  file,
  disabled,
  setKey,
  clearKeys,
}: {
  model: SitlModel;
  dot: MotorDot;
  file: ModelFile | undefined;
  disabled: boolean;
  setKey: SetKey;
  clearKeys: ClearKeys;
}) {
  const t = useT();
  const i = dot.i;
  const frameYaw = (model.motor_layout ?? [])[i - 1]?.[1] ?? 1;
  const base = motorDots(model, {
    ...(file ?? {}),
    [`motor${i}_position`]: [0, 0, 0],
  }).find((d) => d.i === i);
  const def = base ? [round(base.x), round(base.y), 0] : [0, 0, 0];
  const pos = file?.[`motor${i}_position`];
  const vec = file?.[`motor${i}_vector`];
  const any = dot.moved || dot.turned || dot.tilted;
  const turn = (yaw: number) => setKey(`motor${i}_yaw`, yaw === frameYaw ? undefined : yaw);
  return (
    <div className="sitl-phys-motored">
      <div className="sitl-phys-motorhead">
        <b>{t("Motor {n}", { n: i })}</b>
        <span className="sitl-phys-seg" role="group" aria-label={t("Turn")}>
          <button type="button" className={dot.yaw > 0 ? "on" : ""} disabled={disabled} onClick={() => turn(1)} title={t("Counter-clockwise")}>
            ⟲ {t("CCW")}
          </button>
          <button type="button" className={dot.yaw < 0 ? "on" : ""} disabled={disabled} onClick={() => turn(-1)} title={t("Clockwise")}>
            ⟳ {t("CW")}
          </button>
        </span>
      </div>
      <div
        className={dot.moved ? "sitl-phys-field set" : "sitl-phys-field"}
        title={t("Position in metres from the centre of gravity: x forward, y right, z down.")}
      >
        <label>
          <span>
            {t("Place")}
            <i> m</i>
          </span>
          <VectorInput value={Array.isArray(pos) ? pos : undefined} def={def} disabled={disabled} onChange={(v) => setKey(`motor${i}_position`, v)} />
        </label>
        <ResetButton show={dot.moved} disabled={disabled} onClick={() => setKey(`motor${i}_position`, undefined)} />
      </div>
      <div className={dot.tilted ? "sitl-phys-field set" : "sitl-phys-field"} title={t("Thrust direction (0, 0, 0 is straight up)")}>
        <label>
          <span>{t("Thrust direction")}</span>
          <VectorInput value={Array.isArray(vec) ? vec : undefined} def={[0, 0, 0]} disabled={disabled} onChange={(v) => setKey(`motor${i}_vector`, v)} />
        </label>
        <ResetButton show={dot.tilted} disabled={disabled} onClick={() => setKey(`motor${i}_vector`, undefined)} />
      </div>
      {any ? (
        <button
          type="button"
          className="sitl-phys-link"
          disabled={disabled}
          onClick={() => clearKeys(["position", "yaw", "vector"].map((k) => `motor${i}_${k}`))}
        >
          {t("Reset this motor")}
        </button>
      ) : null}
    </div>
  );
}
