/**
 * SITL physics models (`-M`) per vehicle, with the parameters that match each. Same list as `MODELS` in `sitl.rs`,
 * which loads them as defaults on a fresh EEPROM; Init writes them over the stand dump.
 * Copter labels are frame names and stay as they are; plane labels are UI phrases.
 * The elevon wing also clears SERVO4 (rudder in the plane defaults): the physics has no rudder there.
 */
/** `layout`: the plane surface layout the physics has, as `classifyLayout` names it. */
export type SitlModel = { model: string; label: string; params: Record<string, number>; layout?: "conventional" | "wing" | "vtail" };

export const SITL_MODELS: Record<"copter" | "plane", SitlModel[]> = {
  copter: [
    { model: "+", label: "Quad +", params: { FRAME_CLASS: 1, FRAME_TYPE: 0 } },
    { model: "x", label: "Quad X", params: { FRAME_CLASS: 1, FRAME_TYPE: 1 } },
    { model: "bfx", label: "Quad BF X", params: { FRAME_CLASS: 1, FRAME_TYPE: 12 } },
    { model: "hexa", label: "Hexa +", params: { FRAME_CLASS: 2, FRAME_TYPE: 0 } },
    { model: "hexax", label: "Hexa X", params: { FRAME_CLASS: 2, FRAME_TYPE: 1 } },
    { model: "octa", label: "Octa +", params: { FRAME_CLASS: 3, FRAME_TYPE: 0 } },
  ],
  plane: [
    { model: "plane", label: "Conventional", params: {}, layout: "conventional" },
    { model: "plane-elevon", label: "Flying wing", params: { SERVO1_FUNCTION: 78, SERVO2_FUNCTION: 77, SERVO1_REVERSED: 1, SERVO2_REVERSED: 1, SERVO4_FUNCTION: 0 }, layout: "wing" },
    { model: "plane-vtail", label: "V-tail", params: { SERVO2_FUNCTION: 80, SERVO4_FUNCTION: 79, SERVO2_REVERSED: 1 }, layout: "vtail" },
  ],
};

export const DEFAULT_SITL_MODEL = { copter: "x", plane: "plane" } as const;

export function sitlModel(vehicle: "copter" | "plane", model: string | undefined): SitlModel | null {
  return SITL_MODELS[vehicle].find((m) => m.model === model) ?? null;
}
