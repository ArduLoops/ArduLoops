import { Loop } from "../components/Loop";
import type { Axis } from "../mav/axis";
import { roverAxisOf } from "./AxisSwitch";
import { RoverMixer } from "./Mixer";
import { RouteScheme } from "./Route";
import { RoverSail } from "./Sail";
import { RoverSticks } from "./Sticks";

const PID = new Set(["str_rate", "speed", "hdg", "pos", "vel", "bal"]);

/** The block's own picture: a PID as a closed loop, the route, the mixer, the sticks or the sail as what they are. */
export function RoverLoopView({ sel, axis, compact }: { sel: string | null; axis: Axis; compact?: boolean }) {
  if (sel === "pilot") return <RoverSticks compact={compact} />;
  if (sel === "nav" || sel === "outer" || sel === "turn") return <RouteScheme sel={sel === "turn" ? "turn" : "nav"} compact={compact} />;
  if (sel === "mixer") return <RoverMixer compact={compact} />;
  if (sel === "sail") return <RoverSail compact={compact} />;
  const on = roverAxisOf(axis);
  const id = sel && PID.has(sel) ? sel : on === "spd" ? "speed" : "str_rate";
  return <Loop sel={id} axis={id === "speed" ? "spd" : "yaw"} compact={compact} />;
}
