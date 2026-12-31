import type { Vehicle } from "../lib/vehicle";

export type Sample = {
  ok: boolean;
  detail: string;
  t: number;
  mode: string;
  armed: boolean;
  roll: number;
  pitch: number;
  yaw: number;
  rate: number;
  pitch_rate: number;
  yaw_rate: number;
  des: number | null;
  pitch_des: number | null;
  yaw_des: number | null;
  p: number | null;
  i: number | null;
  d: number | null;
  pitch_p: number | null;
  pitch_i: number | null;
  pitch_d: number | null;
  yaw_p: number | null;
  yaw_i: number | null;
  yaw_d: number | null;
  /** PID_TUNING.FF on the yaw axis: most of a rover's steering. */
  yaw_ff?: number | null;
  /** A rover's speed controller (PID_TUNING on the ACCZ axis), m/s along the nose; reverse is below zero. */
  spd_des?: number | null;
  spd?: number | null;
  spd_p?: number | null;
  spd_i?: number | null;
  spd_d?: number | null;
  /** Includes the base throttle from CRUISE_THROTTLE and CRUISE_SPEED. */
  spd_ff?: number | null;
  gain_p: number | null;
  gain_i: number | null;
  gain_d: number | null;
  input_tc: number | null;
  acc_max: number | null;
  rate_max: number | null;
  /** Roll stick as an angle, °. On a rover it is the steering, −100…100 %. */
  cmd: number;
  pitch_cmd: number;
  /** On a rover, the sideways stick of an omni drive, %. */
  yaw_cmd: number;
  tar: number | null;
  pitch_tar: number | null;
  yaw_tar: number | null;
  alt: number | null;
  alt_tar: number | null;
  climb: number | null;
  /** Desired climb (up +), m/s. PSC_D_POS output ≈ P × height error. */
  climb_des: number | null;
  /** Throttle stick throw, % (−100…+100). 0 = mid / no override. */
  thr_cmd: number;
  /** The app's virtual sticks are overriding RC channels; RC_CHANNELS then shows them, not the receiver. */
  rc_override?: boolean;
  /** VFR_HUD airspeed m/s. Plane plant scaler. */
  aspd: number | null;
  gspd: number | null;
  hdg: number | null;
  /** GLOBAL_POSITION_INT, degrees. Where the EKF says the vehicle is. */
  lat?: number | null;
  lon?: number | null;
  /** GPS_RAW_INT, degrees. */
  gps_lat?: number | null;
  gps_lon?: number | null;
  gps_sats?: number | null;
  gps_fix?: number | null;
  /** SITL ground truth. Absent on a real board. */
  truth_lat?: number | null;
  truth_lon?: number | null;
  home_lat?: number | null;
  home_lon?: number | null;
  /** HOME_POSITION altitude above sea level, metres (the bridge already sends it). */
  home_alt_m?: number | null;
  /** MISSION_CURRENT sequence. Item 0 is home. */
  wp_seq?: number | null;
  /** NAV_CONTROLLER_OUTPUT distance to the active waypoint, metres. */
  wp_dist?: number | null;
  /** Metres off the line between waypoints, and the heading a rover steers to, °. Null outside its autopilot modes. */
  xtrack?: number | null;
  nav_hdg?: number | null;
  /** VFR_HUD throttle 0…100; −100…100 on a rover, whose sign the link takes from the live outputs. */
  thr_out: number | null;
  /** Rangefinder distance, metres. */
  rng_m?: number | null;
  /** RANGEFINDER voltage. */
  rng_v?: number | null;
  /** Free heap in bytes, from MEMINFO. */
  free_mem?: number | null;
  /** OPTICAL_FLOW flow_comp_m_x. ArduPilot sends the flow rate minus the body rate about X there, rad/s, not m/s. */
  flow_x?: number | null;
  /** OPTICAL_FLOW flow_comp_m_y. ArduPilot sends the flow rate minus the body rate about Y there, rad/s, not m/s. */
  flow_y?: number | null;
  /** OPTICAL_FLOW quality, 0–255. */
  flow_q?: number | null;
  /** MAVLink fields that have arrived, keyed `MESSAGE.field`. */
  live_nums?: Record<string, number>;
  att_hz: number;
  rx: string;
  /** The vehicle type of HEARTBEAT.type. Empty until the vehicle speaks. */
  frame: Vehicle | "";
  board_name?: string;
  boot_uid?: string;
  /** Off the ground by the vehicle's own account; null before it says. */
  flying?: boolean | null;
  /** The vehicle's flight modes from AVAILABLE_MODES (ArduPilot 4.6+), in its order; `pick` false when a ground station may not choose it. */
  modes?: { n: number; name: string; pick: boolean }[];
  /** The last message of each kind the bridge keeps by name, e.g. AUTOPILOT_VERSION. */
  telemetry?: Record<string, unknown>;
  /** Folder under logs/ that downloads from this board go into (boot uid, or system-{id}). */
  log_dir?: string;
  params: Record<string, number>;
  /** PARAM_VALUE count announced by the vehicle. The backup is full only when `params` reaches it. */
  param_count?: number;
  /** Parameter file download: empty until tried, then "<n> in <ms> ms" or why it failed. */
  param_file?: string;
  /** Unix seconds of the last HEARTBEAT. Optional on older samples. */
  heartbeat_at?: number;
  /** A reboot this app sent is still waiting for the board to come back. */
  rebooting?: boolean;
  /** What this boot of the board waits on a reboot for; empty after the board boots again. */
  reboot_needed?: RebootNeed[];
  /** RC_CHANNELS raw PWM, channel 1 first, up to 18. Empty until a frame arrives. */
  rc?: number[];
  /** STATUSTEXT, newest first. Optional so older bridge samples still parse. */
  texts?: string[];
  /** Distinct `PreArm:` lines and the unix time each last arrived, newest first. */
  prearm?: { text: string; at: number }[];
  /** PreArm lines of skipped checks (sent at DEBUG): they would fail but do not stop arming. */
  prearm_skipped?: { text: string; at: number }[];
  /** Face the vehicle is asking for during a six-face accelerometer calibration. */
  accel_cal?: { pos: number; at: number };
  /** Compass calibration progress and the latest report for each compass id. */
  mag_cal?: {
    id: number;
    status: number;
    attempt: number;
    pct: number;
    mask: number[];
    fitness: number | null;
    ofs: number[];
    diag: number[];
    offdiag: number[];
    autosaved: number | null;
  }[];
  /** Live DataFlash transfer. Absent until a download starts. */
  log_download?: {
    id: number;
    size: number;
    received: number;
    complete: boolean;
    path: string;
    error: string;
  };
  init_done?: number;
  init_total?: number;
  sitl_phase?: string;
  sitl_detail?: string;
  sitl_vehicle?: string;
  sitl_running?: boolean;
  sitl_cpu?: number;
  sitl_rss_mb?: number;
  sitl_lan?: string;
  /** "native" or "wasm" for the SITL this app started. */
  sitl_engine?: string;
  /** SITL physics model: "plane", or a copter frame such as "x". */
  sitl_model?: string;
  /** The `-M` value of the running SITL: model, options, and `:model.json` with a model file. */
  sitl_model_arg?: string;
  /** The model file of the running SITL, as written; empty for none. */
  sitl_model_json?: string;
  /** When the current SITL run was started, unix ms; 0 for none. `GET /sitl/launch` has what it started with. */
  sitl_launch_at?: number;
  /** SITL builds this app can start, the default first. */
  sitl_engines?: string[];
};

export const EMPTY: Sample = {
  ok: false,
  detail: "немає лінку",
  t: 0,
  mode: "?",
  armed: false,
  roll: 0,
  pitch: 0,
  yaw: 0,
  rate: 0,
  pitch_rate: 0,
  yaw_rate: 0,
  des: null,
  pitch_des: null,
  yaw_des: null,
  p: null,
  i: null,
  d: null,
  pitch_p: null,
  pitch_i: null,
  pitch_d: null,
  yaw_p: null,
  yaw_i: null,
  yaw_d: null,
  gain_p: null,
  gain_i: null,
  gain_d: null,
  input_tc: null,
  acc_max: null,
  rate_max: null,
  cmd: 0,
  pitch_cmd: 0,
  yaw_cmd: 0,
  tar: null,
  pitch_tar: null,
  yaw_tar: null,
  alt: null,
  alt_tar: null,
  climb: null,
  climb_des: null,
  thr_cmd: 0,
  aspd: null,
  gspd: null,
  hdg: null,
  thr_out: null,
  att_hz: 0,
  rx: "",
  frame: "",
  params: {},
};

export type Cmd =
  | { op: "param"; name: string; value: number }
  | { op: "preset"; name: string }
  | { op: "tune"; p: number; i: number; d: number }
  | { op: "mode"; mode: string }
  | { op: "modes_refresh" }
  | { op: "arm"; on: boolean }
  | { op: "hover" }
  | { op: "land" }
  | { op: "stick"; roll: number; pitch: number; yaw: number; thr: number }
  | { op: "release" }
  | { op: "connect"; url: string }
  | { op: "disconnect" }
  | { op: "init"; params: Record<string, number> }
  | { op: "param_read"; name: string }
  | { op: "params_list" }
  | { op: "reboot" }
  | {
      op: "sitl_start";
      vehicle: Vehicle;
      wipe: boolean;
      home: string;
      speedup: number;
      engine?: "native" | "wasm";
      /** Physics id from `sitlCatalog.json`. */
      model?: string;
      /** Plane options added to the model name, such as `-catapult`. */
      options?: string[];
      /** The JSON model file; null for the built-in physics. */
      model_json?: Record<string, number | number[]> | null;
    }
  | { op: "sitl_stop" };

/** `param`: a parameter ArduPilot reads at boot changed (`name`). `log_list`: the block logger cannot find where a log ends. `vehicle`: the board asked for a reboot (`text`). */
export type RebootNeed = { kind: "param" | "log_list" | "vehicle"; name: string; text: string; at: number };
