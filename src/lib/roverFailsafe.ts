/**
 * What a rover does in a failsafe (Rover/failsafe.cpp): one action, FS_ACTION, for the radio, the ground station and a
 * low battery's own BATT_FS_* values. A mode that cannot start falls back to Hold.
 */
export const ROVER_FS_ACTION: [number, string][] = [
  [0, "Nothing"], [1, "Return home"], [2, "Hold: stop"], [3, "SmartRTL or RTL"], [4, "SmartRTL or Hold"], [5, "Disarm"], [6, "Loiter or Hold"],
];
export const ROVER_BATT_ACTION: [number, string][] = [[0, "Warn only"], ...ROVER_FS_ACTION.slice(1)];
/** FS_THR_ENABLE and FS_GCS_ENABLE. */
export const ROVER_FS_ON: [number, string][] = [[0, "Disabled"], [1, "Enabled"], [2, "Enabled, keeps the mission in Auto"]];
export const ROVER_FS_EKF: [number, string][] = [[0, "Disabled"], [1, "Hold: stop"], [2, "Report only"]];
export const ROVER_FS_CRASH: [number, string][] = [[0, "Disabled"], [1, "Hold: stop"], [2, "Hold and disarm"]];
