import type { SetupView } from "../lib/setupView";
import { IS_ANDROID } from "../config";
import type { StepState } from "../lib/setupSteps";
import { asVehicle, type Vehicle } from "../lib/vehicle";

/**
 * Every phrase the app offers to the assistant, in one place: the empty-chat starters, the screen starters,
 * the log presets, Ask, Fix and the buttons on the setup steps.
 *
 * None of them is ever sent by itself: a click only puts the text in the composer (see assistantAsk.ts).
 * These are English source phrases and the keys of their translations, which live beside this file in uk_starters.ts.
 * Keep each phrase a string literal after `label:` or `text:`: scripts/check-i18n.mjs reads them from this file.
 * `{name}` placeholders are filled when the phrase is translated.
 */

/** A short button label and the longer text it puts in the composer; `id` is the English label once the phrase is translated. */
export type Phrase = { label: string; text: string; id?: string };
/** A phrase whose button label is the text itself, or lives elsewhere. */
export type Text = { text: string };

type Tr = (s: string, vars?: Record<string, string | number>) => string;

// ── Empty chat, vehicle linked ───────────────────────────────────────────────

/** Four starts: before the first flight, tuning after it, the WebTools check, and a review of the last flight. */
const EMPTY_LINKED: Record<Vehicle | "other", Phrase[]> = {
  plane: [
    { label: "Prepare for the first flight", text: "Get this plane ready for its first flight. Read the Setup status first and skip what is already done; name only what is still missing or wrong, and help me finish it. Check and set up logging so the next log can be read by the WebTools reviews." },
    { label: "Tune from the newest log", text: "Download the newest log from the board, review the control loops and filters of this plane, and make the changes that give the best result. Then get the plane and me ready for the next test flight: what to fly and what to watch. When the tune is done, say so and suggest ending the tuning phase." },
    { label: "WebTools check", text: "Download the newest log from the board and check this plane with the WebTools that apply to it: HardwareReport, FilterReview, PIDReview, and MAGFit when a compass is fitted. Skip a review this plane or the log cannot support and say why. Give each finding with its number and the parameter it points to, and fix what needs fixing." },
    { label: "Review the last flight", text: "Download the newest log from the board and review that flight of this plane: what it did, every warning, failsafe, and error, vibration and power, and what changed since the previous log. Fix what needs fixing." },
  ],
  copter: [
    { label: "Prepare for the first flight", text: "Get this copter ready for its first flight. Read the Setup status first and skip what is already done; name only what is still missing or wrong, and help me finish it. Check and set up logging so the next log can be read by the WebTools reviews." },
    { label: "Tune from the newest log", text: "Download the newest log from the board, review the PID loops and filters of this copter, and make the changes that give the best result. Then get the copter and me ready for the next test flight: what to fly and what to watch. When the tune is done, say so and suggest ending the tuning phase." },
    { label: "WebTools check", text: "Download the newest log from the board and check this copter with the WebTools that apply to it: HardwareReport, FilterReview, PIDReview, motor balance, and MAGFit when a compass is fitted. Skip a review this copter or the log cannot support and say why. Give each finding with its number and the parameter it points to, and fix what needs fixing." },
    { label: "Review the last flight", text: "Download the newest log from the board and review that flight of this copter: what it did, every warning, failsafe, and error, vibration and power, and what changed since the previous log. Fix what needs fixing." },
  ],
  rover: [
    { label: "Prepare for the first drive", text: "Get this rover ready for its first drive. Read the Setup status first and skip what is already done; name only what is still missing or wrong, and help me finish it. Check and set up logging so the next log can show how the steering and speed loops answer." },
    { label: "Tune from the newest log", text: "Download the newest log from the board, review the steering and speed loops of this rover, and make the changes that give the best result. Then get the rover and me ready for the next test drive: what to drive and what to watch. When the tune is done, say so and suggest ending the tuning phase." },
    { label: "WebTools check", text: "Download the newest log from the board and check this rover with the WebTools that apply to it: HardwareReport, PIDReview for steering and speed, and MAGFit when a compass is fitted. Skip a review this rover or the log cannot support and say why. Give each finding with its number and the parameter it points to, and fix what needs fixing." },
    { label: "Review the last drive", text: "Download the newest log from the board and review that drive of this rover: what it did, every warning, failsafe, and error, power, how well it held its speed and its path, and what changed since the previous log. Fix what needs fixing." },
  ],
  other: [
    { label: "Prepare for the first flight", text: "Get this vehicle ready for its first flight. Read the Setup status first and skip what is already done; name only what is still missing or wrong, and help me finish it. Check and set up logging so the next log can be read by the WebTools reviews." },
    { label: "Tune from the newest log", text: "Download the newest log from the board, review the control loops and filters, and make the changes that give the best result. Then get the vehicle and me ready for the next test flight: what to fly and what to watch. When the tune is done, say so and suggest ending the tuning phase." },
    { label: "WebTools check", text: "Download the newest log from the board and check this vehicle with the WebTools that apply to it. Skip a review this vehicle or the log cannot support and say why. Give each finding with its number and the parameter it points to, and fix what needs fixing." },
    { label: "Review the last flight", text: "Download the newest log from the board and review that flight: what it did, every warning, failsafe, and error, vibration and power, and what changed since the previous log. Fix what needs fixing." },
  ],
};

// ── Empty chat, no link ──────────────────────────────────────────────────────

/** Moving a board over. The firmware screen offers it too. Not on Android: it needs a USB port and DFU. */
export const MIGRATE: Phrase = { label: "Move to ArduPilot", text: "I have a flight controller with Betaflight or iNav connected over USB. Find out whether ArduPilot runs on this board. If it does, tell me what will and will not carry over from my settings, help me flash it, and then transfer everything that can be transferred, with PIDs, filters and motor idle as starting values." };

/** Nothing can be read from the board, so they start the simulator to try the app, or work on the log attached to the chat. */
const EMPTY_OFFLINE: Phrase[] = [
  { label: "Try it in the simulator", text: "Start the simulator with a copter and link ArduLoops to it, so I can try the app without a vehicle." },
  { label: "Review the log", text: "Review the attached log: what the vehicle did, every warning, failsafe and error, vibration and power, and how well the control loops and filters are tuned. What should be fixed, and why? I will write the changes when the vehicle is linked." },
  ...(IS_ANDROID ? [] : [MIGRATE]),
  { label: "WebTools check of the log", text: "Check the attached log with the WebTools that apply to it. Give each finding with its number and the parameter it points to." },
];

/** Any vehicle: what the changes since the last flight did. */
const COMPARE: Phrase = { label: "Compare with the previous flight", text: "Download the newest log from the board and compare that flight with the flight before it: which parameters changed, and what got better, worse or cannot be compared (response, vibration, motor noise, motor balance, hover throttle). Name the change that most likely did it. If something got worse, propose the old values. Then say what to change or fly next, and check that the next flight will be logged so it can be measured." };

const COMPARE_ROVER: Phrase = { label: "Compare with the previous drive", text: "Download the newest log from the board and compare that drive with the drive before it: which parameters changed, and what got better, worse or cannot be compared (steering and speed response, distance off the path, throttle for the same speed). Name the change that most likely did it. If something got worse, propose the old values. Then say what to change or drive next, and check that the next drive will be logged so it can be measured." };

/** The empty-chat starters, untranslated. `newLog`: a log came from the board just now, so comparing it is the first offer. */
export function emptyStarters(frame: string | undefined, linked: boolean, newLog = false): Phrase[] {
  if (!linked) return EMPTY_OFFLINE;
  const vehicle = asVehicle(frame);
  const rest = EMPTY_LINKED[vehicle || "other"];
  const compare = vehicle === "rover" ? COMPARE_ROVER : COMPARE;
  return newLog ? [compare, ...rest] : [...rest, compare];
}

// ── Screens the assistant sees ───────────────────────────────────────────────

const MISSION: Phrase[] = [
  { label: "Check the mission", text: "Check this mission for this vehicle: altitude, leg lengths and turns against the navigation settings. What would go wrong, and what should I change?" },
];
/** A rover's mission has no altitudes. */
const MISSION_ROVER: Phrase[] = [
  { label: "Check the mission", text: "Check this mission for this rover: speed, leg lengths and turns against the navigation settings. What would go wrong, and what should I change?" },
  { label: "Move the mission to home", text: "Move the whole mission on the rover to the current home position: shift every point by the offset between the mission's start and home, keeping its shape. Show me the change to approve." },
];
/** Copter only: ArduPlane does not fly spline waypoints. */
const MISSION_SPLINES: Phrase = { label: "Convert the waypoints to splines", text: "Convert the waypoints of the mission on the vehicle to spline waypoints, so it flies smooth curves through them. Keep the takeoff, loiters, landing and actions as they are, and show me the change to approve." };
const MISSION_HOME: Phrase = { label: "Move the mission to home", text: "Move the whole mission on the vehicle to the current home position: shift every point by the offset between the mission's start and home, keeping its shape and the altitudes above home. Show me the change to approve." };

const LUA_ENABLE: Phrase = { label: "Enable Lua scripts", text: "Enable Lua scripts on my vehicle if this board supports them." };
const LUA_WRITE: Phrase = { label: "Write a script", text: "Help me write a Lua script for this vehicle. Ask what it should do first." };
/** With a script open; `{file}` is its name. */
const LUA_FILE: Phrase[] = [
  { label: "Explain the script", text: "Explain what {file} does, how it is configured, and what it changes on the vehicle." },
  { label: "Is it working?", text: "Is {file} running correctly? Check its messages and errors, tell me what is wrong, and fix the errors if there are any." },
  { label: "Change the script", text: "Help me change {file}. Ask what behavior I want first, then propose the edit." },
];

/** One-tap questions for the screen the assistant sees; null where the screen has none of its own. Already translated. */
export function screenStarters(v: SetupView, linked: boolean, t: Tr): Phrase[] | null {
  const tr = (p: Phrase, vars?: Record<string, string>) => ({ label: t(p.label), text: t(p.text, vars), id: p.label });
  if (v.view === "mission" && v.vehicle === "rover") return MISSION_ROVER.map((p) => tr(p));
  if (v.view === "mission") return [...MISSION, ...(v.vehicle === "copter" ? [MISSION_SPLINES] : []), MISSION_HOME].map((p) => tr(p));
  if (v.view === "lua") {
    const file = v.detail && "file" in v.detail ? v.detail.file : "";
    if (!file) return [...(linked ? [tr(LUA_ENABLE)] : []), tr(LUA_WRITE)];
    return LUA_FILE.map((p) => tr(p, { file }));
  }
  return null;
}

// ── Log analysis ─────────────────────────────────────────────────────────────

export type LogPreset = "review" | "compare" | "incident" | "tuneQuality" | "tune" | "hardware";

/** The questions offered for an attached log. The order is picked from the findings in LogFindings.tsx. */
export const LOG_PRESETS: Record<LogPreset, Phrase> = {
  review: { label: "Flight review", text: "What happened in this flight, and what in the log tool results is worth fixing? Start with the most important." },
  compare: { label: "Compare with the previous flight", text: "Compare this flight with the flight before it of the same vehicle: which parameters changed, and what got better, worse or cannot be compared (response, vibration, motor noise, motor balance, hover throttle). Name the change that most likely did it. If something got worse, propose the old values. Then say what to change or fly next, and check that the next flight will be logged so it can be measured." },
  incident: { label: "Incident", text: "Analyze what happened before and during the event: the timeline, the most likely cause (mechanics, power, failsafe, EKF, control), and what to check on the vehicle before the next flight." },
  tuneQuality: { label: "Tune quality", text: "How well is this vehicle tuned? Look at the response on each axis, filters and noise, and vibrations. Does it need a retune, and if so, of what? Prepare the vehicle for the retune." },
  tune: { label: "Tune", text: "From this log, propose parameter changes (notch, filters, PID) as a proposal, with the reason for each change. Then prepare the vehicle for the check flight." },
  hardware: { label: "Hardware and safety", text: "Check hardware and safety: vibrations, power, motor balance and center of gravity, compass, failsafe settings. What must be fixed before the next flight? Make the changes." },
};

/** The same questions for the log of a rover or a boat. */
export const ROVER_LOG_PRESETS: Record<LogPreset, Phrase> = {
  review: { label: "Drive review", text: "What happened in this drive, and what in the log tool results is worth fixing? Start with the most important." },
  compare: { label: "Compare with the previous drive", text: "Compare this drive with the drive before it of the same vehicle: which parameters changed, and what got better, worse or cannot be compared (steering and speed response, distance off the path, throttle for the same speed). Name the change that most likely did it. If something got worse, propose the old values. Then say what to change or drive next, and check that the next drive will be logged so it can be measured." },
  incident: { label: "Incident", text: "Analyze what happened before and during the event: the timeline, the most likely cause (mechanics, power, failsafe, EKF, control), and what to check on the vehicle before the next drive." },
  tuneQuality: { label: "Tune quality", text: "How well is this rover tuned? Look at the response of the steering and speed loops and at how close it keeps to its path. Does it need a retune, and if so, of what? Prepare the rover for the retune." },
  tune: { label: "Tune", text: "From this log, propose parameter changes (cruise speed and throttle, speed PID, steering PID, navigation) as a proposal, with the reason for each change. Then prepare the rover for the check drive." },
  hardware: { label: "Hardware and safety", text: "Check hardware and safety: power, vibrations, compass, steering and drive outputs, failsafe settings. What must be fixed before the next drive? Make the changes." },
};

// ── Setup ────────────────────────────────────────────────────────────────────

const STEP_ASK = {
  drafted: { text: "Are my unwritten changes right for this {frame}?" },
  fail: { text: "Why does “{reason}” stop arming, and how do I fix it?" },
  warn: { text: "What does “{reason}” mean here?" },
  todo: { text: "What do I need to do on {step}?" },
  /** Only when the step has nothing of its own to ask about (it is done). */
  explain: { text: "Explain the {step} step for this {frame}." },
};

/** Questions offered when Ask opens the chat on a setup step, from what the step shows now. Translated. */
export function stepAskStarters(t: Tr, title: string, frame: string, st: { state: StepState; reason: string } | undefined, drafted: boolean): Phrase[] {
  const out: Phrase[] = [];
  const add = (key: keyof typeof STEP_ASK, vars: Record<string, string>) => {
    const text = t(STEP_ASK[key].text, vars);
    out.push({ label: text, text, id: STEP_ASK[key].text });
  };
  if (drafted) add("drafted", { frame: t(frame) });
  if (st?.state === "fail") add("fail", { reason: st.reason });
  else if (st?.state === "warn" && st.reason) add("warn", { reason: st.reason });
  else if (st?.state === "todo") add("todo", { step: t(title) });
  if (!out.length) add("explain", { step: t(title), frame: t(frame) });
  return out;
}

/** The Overview's button. The assistant reads the Setup status itself, so the text carries no counts or lists. */
export const WALK: Phrase = { label: "Walk me through setup", text: "Walk me through setup for this {frame}." };

/** What Fix puts in the composer. `{step}`, `{reason}` and `{line}` (a PreArm line) are filled in. */
export const FIX = {
  step: { text: "{step}: {reason}. Explain why it happens, give links to the documentation, and propose a fix if one is possible." },
  line: { text: "{line}. Explain why it happens, give links to the documentation, and propose a fix if one is possible." },
  /** A PreArm line about GPS that no setup step owns. */
  gps: { text: "Fix: {line}. Check the GPS: whether a serial port is set to it, whether it reports a fix, and whether the EKF sources (EK3_SRC*) match the sensors this vehicle has. Propose the changes." },
  /** A PreArm line about the EKF, AHRS or position that no setup step owns. */
  ekf: { text: "Fix: {line}. Find what the EKF is waiting for on this vehicle (sensors, sources, health) and propose the changes." },
};

/** Buttons inside the setup steps: the label on the button and the text it puts in the composer. */
export const STEP_BUTTONS = {
  /** Battery: a voltage-only sensor while the ESCs report current. */
  escCurrent: { label: "Use ESC current", text: "This board has a voltage-only battery sensor and the ESCs report current. Use the ESC current for mAh and capacity, and propose the parameters." },
  /** Battery: thresholds and capacity. */
  batteryLimits: { label: "Change", text: "Set the battery thresholds and capacity from my vehicle profile. If the profile is missing something, ask me." },
  /** Battery sensor wizard: a power module or ESC pad; `{what}` is its name. Scales are calibrated by the wizards. */
  batteryPins: { label: "Set its pins", text: "I use a {what} for the battery. Set its voltage and current pins for this board and propose the parameters. I will calibrate the scales with the battery wizards." },
  /** Battery voltage wizard: the meter and the board disagree a lot; `{a}` board volts, `{b}` meter volts. */
  batteryMeter: { label: "Check the sensor", text: "My battery voltage reads {a} V but a meter shows {b} V. Check the battery sensor type, pins and scale." },
  /** Radio: nothing from the receiver. */
  receiver: { label: "Find the receiver", text: "The board gets nothing from my RC receiver. Check the receiver port, protocol and RCMAP, and tell me what to check on the receiver." },
  /** Compass: motor interference fitted from a flight log. */
  magfit: { label: "From a flight", text: "Fit the compass motor interference from my latest flight log with MAGFit, and propose the parameters." },
  magfitDrive: { label: "From a drive", text: "Fit the compass motor interference from the log of my latest drive with MAGFit, and propose the parameters." },
};

/** The sparkle beside a parameter field; `{name}` is the parameter. */
const PARAM_RIGHT: Text = { text: "Is my value for {name} right for this vehicle?" };
const PARAM_FLIGHT: Text = { text: "What does {name} change in flight?" };
const PARAM_DRIVE: Text = { text: "What does {name} change while driving?" };
export const paramAsk = (frame: string | undefined): Text[] => [PARAM_RIGHT, frame === "rover" ? PARAM_DRIVE : PARAM_FLIGHT];
