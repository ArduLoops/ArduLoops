/**
 * SITL physics models (`-M`) per vehicle, with the parameters each needs on a fresh EEPROM, and the keys of a JSON
 * model file. All of it is `sitlCatalog.json`, built by `scripts/gen-sitl-catalog.mjs` from the ArduPilot tree; the
 * bridge (`sitl_catalog.rs`) and the assistant's SITL tools read the same file. Init writes a model's parameters over
 * the stand dump. Copter labels are frame names and stay as they are; the other labels and field labels are UI phrases.
 */
import catalog from "./sitlCatalog.json";
import { VEHICLES, type Vehicle } from "./vehicle";

/** `layout`: the plane surface layout the physics has, as `classifyLayout` names it. */
export type SitlModel = {
  vehicle: Vehicle;
  /** The app's id, stored by the rail; `model` is the `-M` name. */
  id: string;
  model: string;
  label: string;
  group: string;
  /** The vehicle base sim_vehicle.py loads first (`copter`, `plane`, `rover`); the bridge writes it before `params`. */
  base?: string | null;
  params: Record<string, number>;
  motors?: number | null;
  /** Per motor in ArduPilot order: angle in degrees from the nose, clockwise seen from above, and yaw factor (1 CCW, -1 CW). */
  motor_layout?: [number, number][];
  /** Reads frame and motor keys from a model file. */
  frame_json?: boolean;
  /** Reads plane coefficients from a model file. */
  aero_json?: boolean;
  /** Reads the plane options from its name. */
  options?: boolean;
  layout?: "conventional" | "wing" | "vtail";
};

export type SitlField = { key: string; label: string; unit: string; def?: number | number[] | null; param?: string | null; vector?: boolean };
export type SitlOption = { suffix: string; label: string };
/** A model file: each key a number or [x, y, z]. */
export type ModelFile = Record<string, number | number[]>;

const MODELS = catalog.models as SitlModel[];

export const SITL_MODELS = Object.fromEntries(VEHICLES.map((v) => [v, MODELS.filter((m) => m.vehicle === v)])) as Record<Vehicle, SitlModel[]>;

export const PLANE_OPTIONS = catalog.plane_options as SitlOption[];
export const FRAME_FIELDS = catalog.frame_fields as SitlField[];
export const MOTOR_FIELDS = catalog.motor_fields as SitlField[];
export const AERO_FIELDS = catalog.aero_fields as SitlField[];

/** The physics the rail shows as buttons: the first release's set. The rest are in the Physics section. */
export const FEATURED_SITL_MODELS: Record<Vehicle, string[]> = {
  copter: ["+", "x", "bfx", "hexa", "hexax", "octa"],
  plane: ["plane", "plane-elevon", "plane-vtail"],
  rover: ["rover", "rover-skid", "motorboat"],
};

export const DEFAULT_SITL_MODEL: Record<Vehicle, string> = { copter: "x", plane: "plane", rover: "rover" };

/** A model's label on screen: a copter's is its frame name and stays as it is. */
export function sitlLabel(m: SitlModel, t: (s: string) => string): string {
  return m.vehicle === "copter" ? m.label : t(m.label);
}

export function sitlModel(vehicle: Vehicle, id: string | undefined): SitlModel | null {
  const key = (id || "").toLowerCase();
  return SITL_MODELS[vehicle].find((m) => m.id.toLowerCase() === key) ?? null;
}

/** The keys this physics reads from a model file, as the bridge checks them. */
export function modelFileKeys(m: SitlModel): string[] {
  const keys: string[] = [];
  if (m.frame_json) {
    keys.push(...FRAME_FIELDS.map((f) => f.key));
    for (let i = 1; i <= (m.motors ?? 0); i++) keys.push(...MOTOR_FIELDS.map((f) => `motor${i}_${f.key}`));
  }
  if (m.aero_json) keys.push(...AERO_FIELDS.map((f) => f.key));
  return keys;
}

/** The part of `file` this physics reads; null when nothing is left. */
export function fileFor(m: SitlModel, file: ModelFile | undefined): ModelFile | null {
  if (!file) return null;
  const keys = new Set(modelFileKeys(m));
  const out: ModelFile = {};
  for (const [k, v] of Object.entries(file)) if (keys.has(k)) out[k] = v;
  return Object.keys(out).length ? out : null;
}
