import "../components/AxisSwitch.css";
import { useT } from "../i18n/i18n";
import type { Axis } from "../mav/axis";

/** A rover drives two loops: the turn rate, on the yaw fields, and the speed. */
export type RoverAxis = "yaw" | "spd";

export const ROVER_AXIS_LABEL: Record<RoverAxis, string> = { yaw: "steering", spd: "speed" };

export function roverAxisOf(axis: Axis): RoverAxis {
  return axis === "spd" ? "spd" : "yaw";
}

export function RoverAxisSwitch({ axis, onAxis }: { axis: Axis; onAxis: (axis: Axis) => void }) {
  const t = useT();
  const on = roverAxisOf(axis);
  return (
    <div className="axis-sw" role="tablist" aria-label={t("Axis")}>
      {(["yaw", "spd"] as const).map((id) => (
        <button key={id} type="button" role="tab" aria-selected={on === id} className={on === id ? "on" : undefined} onClick={() => onAxis(id)}>
          {t(ROVER_AXIS_LABEL[id])}
        </button>
      ))}
    </div>
  );
}
