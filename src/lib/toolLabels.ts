/** How a tool of the assistant is named in the chat's steps. A tool that is not here shows its own name. */
export type ToolKind =
  | "book" | "chart" | "chip" | "sliders" | "pulse" | "link" | "power" | "file" | "pen" | "trash"
  | "map" | "code" | "globe" | "clock" | "move" | "download" | "alert" | "tool";

type ToolFace = { kind: ToolKind; label: string };

/** Labels are English source phrases: scripts/check-i18n.mjs reads them from here, uk_tools.ts translates them. */
const FACES: Record<string, ToolFace> = {
  ardupilot_doc: { kind: "book", label: "ArduPilot documentation" },
  arm: { kind: "power", label: "Arm" },
  board_catalog: { kind: "chip", label: "Board catalog" },
  board_from_log: { kind: "chip", label: "Board from the log" },
  board_list: { kind: "chip", label: "Saved boards" },
  board_migration: { kind: "move", label: "Betaflight or iNav migration" },
  board_summary: { kind: "chip", label: "Board summary" },
  connect: { kind: "link", label: "Connect to the vehicle" },
  crash_dump: { kind: "alert", label: "Crash dump" },
  diagnostics: { kind: "pulse", label: "Diagnostics" },
  disarm: { kind: "power", label: "Disarm" },
  disconnect: { kind: "link", label: "Disconnect from the vehicle" },
  download_vehicle_log: { kind: "download", label: "Download a log from the vehicle" },
  erase_vehicle_logs: { kind: "trash", label: "Erase the logs on the vehicle" },
  file_delete: { kind: "trash", label: "Delete a file on the vehicle" },
  file_list: { kind: "file", label: "Files on the vehicle" },
  file_read: { kind: "file", label: "Read a file from the vehicle" },
  file_write: { kind: "pen", label: "Write a file to the vehicle" },
  firmware_build: { kind: "chip", label: "Build firmware" },
  firmware_catalog: { kind: "chip", label: "Firmware catalog" },
  firmware_flash: { kind: "chip", label: "Get ready to flash" },
  firmware_library: { kind: "chip", label: "Saved firmware" },
  flash: { kind: "chip", label: "Write the firmware" },
  frame_layout: { kind: "chip", label: "Motor layout" },
  get_param: { kind: "sliders", label: "Read a parameter" },
  health: { kind: "pulse", label: "Vehicle health" },
  list_logs: { kind: "file", label: "Logs on this computer" },
  list_params: { kind: "sliders", label: "Read parameters" },
  live_buffer: { kind: "pulse", label: "Recent telemetry" },
  live_fields: { kind: "pulse", label: "Telemetry fields" },
  log_audit: { kind: "chart", label: "Log review" },
  log_compute: { kind: "chart", label: "Calculation over the log" },
  log_filter_review: { kind: "chart", label: "Filters in the log" },
  log_inspect: { kind: "chart", label: "Look into the log" },
  log_magfit: { kind: "chart", label: "Compass fit from the log" },
  log_motor_balance: { kind: "chart", label: "Motor balance in the log" },
  log_params: { kind: "sliders", label: "Parameters in the log" },
  log_pid_review: { kind: "chart", label: "PID response in the log" },
  log_query: { kind: "chart", label: "Data from the log" },
  log_schema: { kind: "chart", label: "What the log holds" },
  mav_command: { kind: "link", label: "MAVLink command" },
  mission_edit: { kind: "map", label: "Change the mission" },
  mission_read: { kind: "map", label: "Read the mission" },
  param_doc: { kind: "book", label: "Parameter reference" },
  profile_widget: { kind: "sliders", label: "Vehicle profile" },
  rc_stick: { kind: "pulse", label: "Stick movement" },
  reboot: { kind: "power", label: "Reboot the board" },
  recent_status: { kind: "pulse", label: "Recent vehicle messages" },
  script_delete: { kind: "trash", label: "Delete a script" },
  script_list: { kind: "file", label: "Scripts on the vehicle" },
  script_read: { kind: "file", label: "Read a script" },
  script_restart: { kind: "power", label: "Restart scripts" },
  script_write: { kind: "pen", label: "Write a script" },
  set_mode: { kind: "power", label: "Change the flight mode" },
  set_param: { kind: "pen", label: "Change parameters" },
  setup_status: { kind: "sliders", label: "Setup progress" },
  show_chart: { kind: "chart", label: "Draw a chart" },
  show_live: { kind: "pulse", label: "Live chart" },
  show_pid_response: { kind: "chart", label: "Draw the PID response" },
  show_spectrogram: { kind: "chart", label: "Draw a spectrogram" },
  show_spectrum: { kind: "chart", label: "Draw a spectrum" },
  sitl_start: { kind: "power", label: "Start the simulation" },
  sitl_status: { kind: "pulse", label: "Simulation state" },
  sitl_stop: { kind: "power", label: "Stop the simulation" },
  skill_load: { kind: "book", label: "Open a guide" },
  source_browser: { kind: "code", label: "ArduPilot source code" },
  vehicle_comment: { kind: "pen", label: "Note about the vehicle" },
  vehicle_logs: { kind: "file", label: "Logs on the vehicle" },
  work_plan: { kind: "pen", label: "Plan" },
  vehicle_state: { kind: "pulse", label: "Vehicle state" },
  wait: { kind: "clock", label: "Wait" },
  web_fetch: { kind: "globe", label: "Open a web page" },
  web_search: { kind: "globe", label: "Web search" },
  wizard_widget: { kind: "sliders", label: "Setup wizard" },
  document_guide: { kind: "book", label: "Document style" },
  save_document: { kind: "file", label: "Save a document" },
};

/** Steps of one tool that come in a row and differ only by `action`: each gets its own name. */
const ACTIONS: Record<string, Record<string, ToolFace>> = {
  board_migration: {
    devices: { kind: "link", label: "Find the board on USB" },
    read: { kind: "download", label: "Read the old firmware's settings" },
    compare: { kind: "chip", label: "Compare the board with ArduPilot targets" },
    settings: { kind: "sliders", label: "Work out which settings carry over" },
  },
};

/** The name and icon of a step. `named`: the label already says the action. */
export function toolFace(name: string, input?: string): ToolFace & { named?: boolean } {
  if (input && Object.hasOwn(ACTIONS, name)) {
    try {
      const { action } = JSON.parse(input) as { action?: unknown };
      if (typeof action === "string" && Object.hasOwn(ACTIONS[name], action)) return { ...ACTIONS[name][action], named: true };
    } catch {
      /* the live input can be a plain line */
    }
  }
  return Object.hasOwn(FACES, name) ? FACES[name] : { kind: "tool", label: name };
}
