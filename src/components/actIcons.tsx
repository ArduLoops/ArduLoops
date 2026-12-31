// Icons for mission actions and conditions: one per group of commands, so the point list and the map
// show what an action does at a glance. The full text stays in the tooltip and in the open point.

import type { ReactElement } from "react";
import type { Act } from "../lib/missionPlan";

export type ActGroup =
  | "camera"
  | "target"
  | "payload"
  | "switch"
  | "speed"
  | "clock"
  | "distance"
  | "heading"
  | "reverse"
  | "loop"
  | "land"
  | "script"
  | "config";

const GROUP: Record<string, ActGroup> = {
  digicam_configure: "camera",
  digicam_control: "camera",
  cam_dist: "camera",
  camera_zoom: "camera",
  camera_focus: "camera",
  camera_source: "camera",
  image_start: "camera",
  image_stop: "camera",
  video_start: "camera",
  video_stop: "camera",
  roi: "target",
  roi_location: "target",
  roi_wpnext_offset: "target",
  roi_none: "target",
  mount_control: "target",
  gimbal_pitchyaw: "target",
  gripper: "payload",
  winch: "payload",
  sprayer: "payload",
  parachute: "payload",
  payload_place: "payload",
  relay: "switch",
  repeat_relay: "switch",
  servo: "switch",
  repeat_servo: "switch",
  aux_function: "switch",
  engine_control: "switch",
  speed: "speed",
  set_yaw_speed: "speed",
  guided_limits: "speed",
  delay: "clock",
  nav_delay: "clock",
  altitude_wait: "clock",
  distance: "distance",
  yaw: "heading",
  set_reverse: "reverse",
  jump: "loop",
  jump_tag: "loop",
  do_jump_tag: "loop",
  resume_repeat_dist: "loop",
  pause_continue: "loop",
  return_path_start: "loop",
  land_start: "land",
  go_around: "land",
  script_message: "script",
  script_time: "script",
};

export function actGroup(act: Act): ActGroup {
  return GROUP[act.kind === "cmd" ? (act.cmd ?? "") : act.kind] ?? "config";
}

/** 16 x 16 strokes, drawn with `currentColor` in HTML and with an explicit stroke on the map. */
export const ACT_ICON: Record<ActGroup, ReactElement> = {
  camera: (
    <>
      <path d="M2.5 5.5h2.2l1.2-1.8h4.2l1.2 1.8h2.2v7h-11z" />
      <circle cx="8" cy="9" r="2.2" />
    </>
  ),
  target: (
    <>
      <circle cx="8" cy="8" r="5" />
      <circle cx="8" cy="8" r="1.4" />
      <path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2" />
    </>
  ),
  payload: (
    <>
      <path d="M8 2v4" />
      <path d="M4 6.5h8l-1 7H5z" />
    </>
  ),
  switch: (
    <>
      <rect x="2" y="5" width="12" height="6" rx="3" />
      <circle cx="11" cy="8" r="1.6" />
    </>
  ),
  speed: (
    <>
      <path d="M2.5 11.5a5.5 5.5 0 1 1 11 0" />
      <path d="M8 11.5l3-4" />
    </>
  ),
  clock: (
    <>
      <circle cx="8" cy="8" r="5.6" />
      <path d="M8 4.8V8l2.2 1.6" />
    </>
  ),
  distance: <path d="M2 8h12M4.5 5.5 2 8l2.5 2.5M11.5 5.5 14 8l-2.5 2.5" />,
  heading: (
    <>
      <circle cx="8" cy="8" r="5.6" />
      <path d="M8 3.8 9.6 9H6.4z" />
    </>
  ),
  reverse: <path d="M5 13V4M2.5 6.5 5 4l2.5 2.5M11 3v9M8.5 9.5 11 12l2.5-2.5" />,
  loop: (
    <>
      <path d="M13 8.5a5 5 0 1 1-1.6-4.2" />
      <path d="M12 1.8v2.8H9.2" />
    </>
  ),
  land: <path d="M8 2v8M5 7l3 3 3-3M2.5 13.5h11" />,
  script: <path d="M5.5 4.5 2 8l3.5 3.5M10.5 4.5 14 8l-3.5 3.5" />,
  config: (
    <>
      <circle cx="8" cy="8" r="2" />
      <path d="M8 1.8v2M8 12.2v2M1.8 8h2M12.2 8h2M3.6 3.6l1.4 1.4M11 11l1.4 1.4M3.6 12.4 5 11M11 5l1.4-1.4" />
    </>
  ),
};

export function ActIcon({ act, label }: { act: Act; label?: string }) {
  return (
    <svg className={`mission-act-icon ${actGroup(act)}`} viewBox="0 0 16 16" aria-hidden={label ? undefined : true} role={label ? "img" : undefined} aria-label={label}>
      {ACT_ICON[actGroup(act)]}
    </svg>
  );
}
