// Sample, commands, modes, and link state.


const STOCK_P: f64 = 0.135;
const STOCK_I: f64 = 0.135;
const STOCK_D: f64 = 0.0036;
const STOCK_ANG: f64 = 4.5;
const STOCK_TC: f64 = 0.10;
const STOCK_ACC: f64 = 1100.0;
const STOCK_RMAX: f64 = 0.0;

pub const DEFAULT_URL: &str = "tcpout:127.0.0.1:5763";

const MSG_ATTITUDE: f32 = 30.0;
const MSG_PID_TUNING: f32 = 194.0;
const MSG_ATTITUDE_TARGET: f32 = 83.0;
const MSG_NAV_CONTROLLER_OUTPUT: f32 = 62.0;
const MSG_RC_CHANNELS: f32 = 65.0;
const MSG_SERVO_OUTPUT_RAW: f32 = 36.0;
const MSG_GPS_RAW_INT: f32 = 24.0;
const MSG_GLOBAL_POSITION_INT: f32 = 33.0;
const MSG_MISSION_CURRENT: f32 = 42.0;
const MSG_VFR_HUD: f32 = 74.0;
const MSG_SIM_STATE: f32 = 108.0;
const MSG_SIMSTATE: f32 = 164.0;
const MSG_HOME_POSITION: f32 = 242.0;
const MSG_SCALED_IMU: f32 = 26.0;
const MSG_SCALED_IMU2: f32 = 116.0;
const MSG_SCALED_IMU3: f32 = 129.0;
const MSG_MAG_CAL_PROGRESS: f32 = 191.0;
const MSG_MAG_CAL_REPORT: f32 = 192.0;
const MSG_EKF_STATUS_REPORT: f32 = 193.0;
const MSG_SYS_STATUS: f32 = 1.0;
const MSG_BATTERY_STATUS: f32 = 147.0;
const MSG_MEMINFO: f32 = 152.0;
const MSG_AHRS2: f32 = 178.0;
const LOG_BLOCK: usize = 90;
const MAX_LOG_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct OnboardLog {
    pub id: u16,
    pub num_logs: u16,
    pub last_log_num: u16,
    pub time_utc: u32,
    pub size: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogDownload {
    pub id: u16,
    pub size: u32,
    pub received: u32,
    pub complete: bool,
    pub path: String,
    pub error: String,
    pub updated_at: f64,
}

/// Header facts for one on-board log. Not part of the live sample stream.
#[derive(Debug, Clone, Serialize)]
pub struct LogBrief {
    pub id: u16,
    pub size: u32,
    pub firmware: String,
    pub frame: String,
    pub start_utc: String,
    pub duration_us: u64,
    pub error: String,
    /// `crate::dflog::head_hash` of the log's first bytes, read from the board. A copy on this computer
    /// with the same head is this log even when the board lists another size for it, as the block
    /// logger does. Empty when the head was not read.
    #[serde(default)]
    pub head_hash: String,
    #[serde(skip)]
    pub updated_at: f64,
}

struct ActiveLogDownload {
    id: u16,
    size: usize,
    bytes: Vec<u8>,
    received: Vec<u64>,
    received_chunks: usize,
    started: Instant,
    last_data: Instant,
    last_request: Instant,
    /// The byte range [start, end) of the last LOG_REQUEST_DATA.
    requested: (usize, usize),
    /// The last chunk of that range has arrived. ArduPilot sends a range in order, so its transfer
    /// is over then, even with chunks lost on the way.
    tail_seen: bool,
    /// Bytes kept from the start. Zero means the whole file is being downloaded.
    peek_head: usize,
    peek_tail: usize,
    /// No chunk before this one is still wanted and missing. Chunks are only ever marked received,
    /// so the search for the next gap starts here instead of at 0; a rescan from 0 on every message
    /// cost more the further the download got, and on a long log it slowed the download itself.
    scan_from: std::cell::Cell<usize>,
}

const LOG_PEEK_HEAD: usize = 96 * 1024;
const LOG_PEEK_TAIL: usize = 8 * 1024;

/// One `PreArm:` STATUSTEXT and when it last arrived. ArduPilot repeats each failing
/// check while disarmed, so `at` says whether the failure is still current.
#[derive(Debug, Clone, Serialize)]
pub struct PreArmLine {
    pub text: String,
    pub at: f64,
}

/// Face the vehicle is asking for during a six-face accelerometer calibration.
#[derive(Debug, Clone, Serialize, Default)]
pub struct AccelCal {
    pub pos: u32,
    pub at: f64,
}

/// One compass while MAG_CAL_PROGRESS / MAG_CAL_REPORT are arriving.
#[derive(Debug, Clone, Serialize)]
pub struct MagCalSlot {
    pub id: u8,
    pub status: u8,
    pub attempt: u8,
    pub pct: u8,
    pub mask: [u8; 10],
    pub fitness: Option<f64>,
    pub ofs: [f64; 3],
    pub diag: [f64; 3],
    pub offdiag: [f64; 3],
    pub autosaved: Option<u8>,
}

impl MagCalSlot {
    fn fresh(id: u8) -> Self {
        Self {
            id,
            status: 0,
            attempt: 0,
            pct: 0,
            mask: [0; 10],
            fitness: None,
            ofs: [0.0; 3],
            diag: [0.0; 3],
            offdiag: [0.0; 3],
            autosaved: None,
        }
    }
}

/// One reason the board needs a reboot: `param` (a parameter ArduPilot reads at boot changed; `name`),
/// `log_list` (the block logger cannot find where a log ends), or `vehicle` (the board said so; `text`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RebootNeed {
    pub kind: &'static str,
    pub name: String,
    pub text: String,
    pub at: f64,
}

/// One flight mode the vehicle reports in AVAILABLE_MODES: its number, the name this app uses for it,
/// and whether a ground station may pick it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModeRow {
    /// AVAILABLE_MODES.mode_index (from 1): the vehicle's order.
    #[serde(skip)]
    pub at: u8,
    pub n: u32,
    pub name: String,
    pub pick: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub ok: bool,
    pub detail: String,
    pub t: f64,
    pub mode: String,
    pub armed: bool,
    pub roll: f64,
    pub pitch: f64,
    pub yaw: f64,
    pub rate: f64,
    pub pitch_rate: f64,
    pub yaw_rate: f64,
    pub des: Option<f64>,
    pub pitch_des: Option<f64>,
    pub yaw_des: Option<f64>,
    pub p: Option<f64>,
    pub i: Option<f64>,
    pub d: Option<f64>,
    pub pitch_p: Option<f64>,
    pub pitch_i: Option<f64>,
    pub pitch_d: Option<f64>,
    pub yaw_p: Option<f64>,
    pub yaw_i: Option<f64>,
    pub yaw_d: Option<f64>,
    /// PID_TUNING.FF on the yaw axis: most of a rover's steering output is this feed-forward.
    pub yaw_ff: Option<f64>,
    /// A rover's speed controller (PID_TUNING on the ACCZ axis), m/s along the nose; reverse is below zero.
    /// `spd_ff` includes the base throttle from CRUISE_THROTTLE and CRUISE_SPEED.
    pub spd_des: Option<f64>,
    pub spd: Option<f64>,
    pub spd_p: Option<f64>,
    pub spd_i: Option<f64>,
    pub spd_d: Option<f64>,
    pub spd_ff: Option<f64>,
    pub gain_p: Option<f64>,
    pub gain_i: Option<f64>,
    pub gain_d: Option<f64>,
    pub input_tc: Option<f64>,
    pub acc_max: Option<f64>,
    pub rate_max: Option<f64>,
    /// Pilot sticks as an angle demand, degrees; on a rover, percent: `cmd` steers and `yaw_cmd` is the lateral stick.
    pub cmd: f64,
    pub pitch_cmd: f64,
    pub yaw_cmd: f64,
    pub tar: Option<f64>,
    pub pitch_tar: Option<f64>,
    pub yaw_tar: Option<f64>,
    pub alt: Option<f64>,
    pub alt_tar: Option<f64>,
    pub climb: Option<f64>,
    pub climb_des: Option<f64>,
    pub thr_cmd: f64,
    /// The app's virtual sticks are overriding RC channels (RC_CHANNELS_OVERRIDE), so RC_CHANNELS shows them, not the receiver.
    pub rc_override: bool,
    pub aspd: Option<f64>,
    pub gspd: Option<f64>,
    pub hdg: Option<f64>,
    /// GLOBAL_POSITION_INT, degrees. Where the EKF says the vehicle is.
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    /// GPS_RAW_INT, degrees. The fix the receiver is reporting.
    #[serde(default)]
    pub gps_lat: Option<f64>,
    #[serde(default)]
    pub gps_lon: Option<f64>,
    #[serde(default)]
    pub gps_sats: Option<u8>,
    #[serde(default)]
    pub gps_fix: Option<u8>,
    /// SITL ground truth (SIMSTATE / SIM_STATE), degrees. Absent on a real board.
    #[serde(default)]
    pub truth_lat: Option<f64>,
    #[serde(default)]
    pub truth_lon: Option<f64>,
    #[serde(default)]
    pub home_lat: Option<f64>,
    #[serde(default)]
    pub home_lon: Option<f64>,
    /// HOME_POSITION altitude, metres AMSL. Mission item 0 needs this absolute value.
    #[serde(default)]
    pub home_alt_m: Option<f64>,
    /// MISSION_CURRENT sequence, including the home item at 0.
    #[serde(default)]
    pub wp_seq: Option<u16>,
    /// NAV_CONTROLLER_OUTPUT distance to the active waypoint, metres.
    #[serde(default)]
    pub wp_dist: Option<f64>,
    /// NAV_CONTROLLER_OUTPUT of a rover in an autopilot mode: metres off the line between waypoints, and the
    /// heading it steers to, degrees.
    #[serde(default)]
    pub xtrack: Option<f64>,
    #[serde(default)]
    pub nav_hdg: Option<f64>,
    pub thr_out: Option<f64>,
    /// Rangefinder distance, metres. DISTANCE_SENSOR is centimetres on the wire.
    pub rng_m: Option<f64>,
    /// RANGEFINDER voltage.
    pub rng_v: Option<f64>,
    /// Free heap in bytes from MEMINFO (freemem32, else the 16-bit freemem).
    #[serde(default)]
    pub free_mem: Option<u32>,
    /// OPTICAL_FLOW flow_comp_m_x. ArduPilot sends the flow rate minus the body rate about X there, rad/s, not m/s.
    pub flow_x: Option<f64>,
    /// OPTICAL_FLOW flow_comp_m_y. ArduPilot sends the flow rate minus the body rate about Y there, rad/s, not m/s.
    pub flow_y: Option<f64>,
    /// OPTICAL_FLOW quality, 0–255.
    pub flow_q: Option<f64>,
    pub att_hz: u32,
    pub rx: String,
    pub frame: String,
    /// Board identity announced in the ArduPilot boot banner. Keep it after
    /// COMMAND_ACK events push the banner out of the short diagnostics queue.
    pub board_name: String,
    pub boot_uid: String,
    /// The vehicle's flight modes from AVAILABLE_MODES (ArduPilot 4.6 and later), in its order; empty
    /// until they arrive, and on firmware that does not send them.
    pub modes: Vec<ModeRow>,
    /// Off the ground by the vehicle's own account (HEARTBEAT.system_status): STANDBY is landed, ACTIVE
    /// is flying. A failsafe replaces both states, so the last known answer stays; `None` before any, and on a
    /// rover, which reports STANDBY for HOLD and ACTIVE for every other mode.
    pub flying: Option<bool>,
    /// Folder under logs/ that downloads from this board go into: the boot uid, or system-{id} without one.
    pub log_dir: String,
    pub params: HashMap<String, f64>,
    /// RC_CHANNELS raw PWM, channel 1 first.
    pub rc: Vec<u16>,
    /// The firmware's own default of each parameter on this board, as its parameter file gives it. Empty when the
    /// firmware sends the file without defaults, or the parameters came one by one.
    #[serde(skip)]
    pub param_defaults: HashMap<String, f64>,
    #[serde(skip)]
    pub param_received: HashMap<String, f64>,
    #[serde(skip)]
    pub param_indices: HashSet<u16>,
    pub param_count: u16,
    /// The parameter file download: empty until tried, then "<n> in <ms> ms" or why it failed.
    #[serde(default)]
    pub param_file: String,
    pub heartbeat_at: f64,
    /// A reboot we sent is still waiting for the board to come back.
    #[serde(default)]
    pub rebooting: bool,
    /// What this boot of the board waits on a reboot for. Cleared when the board boots again.
    #[serde(default)]
    pub reboot_needed: Vec<RebootNeed>,
    #[serde(skip)]
    pub telemetry: HashMap<String, serde_json::Value>,
    /// Numeric MAVLink fields seen on this link, keyed `MESSAGE.field`.
    #[serde(default)]
    pub live_nums: HashMap<String, f64>,
    #[serde(skip)]
    pub events: Vec<serde_json::Value>,
    /// Newest first. STATUSTEXT from the vehicle.
    pub texts: Vec<String>,
    /// How many lines `texts` has received on this link, the dropped ones included: a tool tells the lines
    /// that arrived during its action by this count, which a line repeated word for word does not confuse.
    #[serde(default)]
    pub texts_seen: u64,
    /// Distinct `PreArm:` lines with the time each last arrived. Newest first.
    pub prearm: Vec<PreArmLine>,
    /// `PreArm:` lines of checks skipped in ARMING_SKIPCHK: ArduPilot still reports them, at DEBUG severity,
    /// and they do not stop arming. Kept apart so `prearm` stays the list of what blocks.
    pub prearm_skipped: Vec<PreArmLine>,
    /// Compass calibration progress and the latest report, one slot per compass id.
    #[serde(default)]
    pub mag_cal: Vec<MagCalSlot>,
    /// Full accelerometer calibration. `pos` is the face the vehicle is asking for.
    #[serde(default)]
    pub accel_cal: AccelCal,
    /// Init dump progress. `init_total == 0` means not running.
    pub init_done: u32,
    pub init_total: u32,
    #[serde(default)]
    pub sitl_phase: String,
    #[serde(default)]
    pub sitl_detail: String,
    #[serde(default)]
    pub sitl_vehicle: String,
    #[serde(default)]
    pub sitl_running: bool,
    #[serde(default)]
    pub sitl_cpu: f32,
    #[serde(default)]
    pub sitl_rss_mb: f32,
    /// Outbound IPv4 of this computer, so another GCS can open TCP 5760.
    #[serde(default)]
    pub sitl_lan: String,
    /// "native" or "wasm" for the SITL this app started.
    #[serde(default)]
    pub sitl_engine: String,
    /// SITL physics model (`-M`): "plane", a copter frame such as "x" or "hexa", or a rover such as "rover-skid".
    #[serde(default)]
    pub sitl_model: String,
    /// The `-M` value of this run: model, options, and `:model.json` when a model file went with it.
    #[serde(default)]
    pub sitl_model_arg: String,
    /// The model file of this run, as written; empty for none.
    #[serde(default)]
    pub sitl_model_json: String,
    /// When the current SITL run was started, unix ms; 0 for none. `GET /sitl/launch` has what it started with.
    #[serde(default)]
    pub sitl_launch_at: u64,
    /// SITL builds this app can start, the default first.
    #[serde(default)]
    pub sitl_engines: Vec<String>,
    pub logs: Vec<OnboardLog>,
    pub log_list_expected: Option<u16>,
    pub log_list_at: f64,
    pub log_download: Option<LogDownload>,
    #[serde(skip)]
    pub log_briefs: Vec<LogBrief>,
}

impl Sample {
    /// A status line, newest first, the list kept to 256.
    pub fn add_text(&mut self, line: String) {
        self.texts.insert(0, line);
        self.texts.truncate(256);
        self.texts_seen += 1;
    }

    pub fn empty() -> Self {
        Self {
            ok: false,
            detail: "немає лінку".into(),
            t: 0.0,
            mode: "?".into(),
            armed: false,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
            rate: 0.0,
            pitch_rate: 0.0,
            yaw_rate: 0.0,
            des: None,
            pitch_des: None,
            yaw_des: None,
            p: None,
            i: None,
            d: None,
            pitch_p: None,
            pitch_i: None,
            pitch_d: None,
            yaw_p: None,
            yaw_i: None,
            yaw_d: None,
            yaw_ff: None,
            spd_des: None,
            spd: None,
            spd_p: None,
            spd_i: None,
            spd_d: None,
            spd_ff: None,
            gain_p: None,
            gain_i: None,
            gain_d: None,
            input_tc: None,
            acc_max: None,
            rate_max: None,
            cmd: 0.0,
            pitch_cmd: 0.0,
            yaw_cmd: 0.0,
            tar: None,
            pitch_tar: None,
            yaw_tar: None,
            alt: None,
            alt_tar: None,
            climb: None,
            climb_des: None,
            thr_cmd: 0.0,
            rc_override: false,
            aspd: None,
            gspd: None,
            hdg: None,
            lat: None,
            lon: None,
            gps_lat: None,
            gps_lon: None,
            gps_sats: None,
            gps_fix: None,
            truth_lat: None,
            truth_lon: None,
            home_lat: None,
            home_lon: None,
            home_alt_m: None,
            wp_seq: None,
            wp_dist: None,
            xtrack: None,
            nav_hdg: None,
            thr_out: None,
            rng_m: None,
            rng_v: None,
            free_mem: None,
            flow_x: None,
            flow_y: None,
            flow_q: None,
            att_hz: 0,
            rx: String::new(),
            frame: String::new(),
            board_name: String::new(),
            boot_uid: String::new(),
            modes: Vec::new(),
            flying: None,
            log_dir: String::new(),
            params: HashMap::new(),
            rc: Vec::new(),
            param_defaults: HashMap::new(),
            param_received: HashMap::new(),
            param_indices: HashSet::new(),
            param_count: 0,
            param_file: String::new(),
            heartbeat_at: 0.0,
            rebooting: false,
            reboot_needed: Vec::new(),
            telemetry: HashMap::new(),
            live_nums: HashMap::new(),
            events: Vec::new(),
            texts: Vec::new(),
            texts_seen: 0,
            prearm: Vec::new(),
            prearm_skipped: Vec::new(),
            mag_cal: Vec::new(),
            accel_cal: AccelCal { pos: 0, at: 0.0 },
            init_done: 0,
            init_total: 0,
            sitl_phase: String::new(),
            sitl_detail: String::new(),
            sitl_vehicle: String::new(),
            sitl_running: false,
            sitl_cpu: 0.0,
            sitl_rss_mb: 0.0,
            sitl_lan: String::new(),
            sitl_engine: String::new(),
            sitl_model: String::new(),
            sitl_model_arg: String::new(),
            sitl_model_json: String::new(),
            sitl_launch_at: 0,
            sitl_engines: Vec::new(),
            logs: Vec::new(),
            log_list_expected: None,
            log_list_at: 0.0,
            log_download: None,
            log_briefs: Vec::new(),
        }
    }

    /// This link is a simulator. A missing board id is not this signal.
    pub fn is_simulator(&self) -> bool {
        self.sitl_running
            || self.truth_lat.is_some()
            || self.truth_lon.is_some()
            || self.params.keys().any(|name| name.starts_with("SIM_"))
    }
}

/// One item in a mission upload. Item 0 is home and is written as absolute altitude.
/// `kind` is a command of `crate::mission_catalog`; `p1`..`p4` are its param1..param4.
/// `frame` (`relative`, `absolute`, `terrain`) applies to an item with a place; `x`, `y`, `z`
/// are values for an item without one (see `mission_shape`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MissionItem {
    pub kind: String,
    pub lat: f64,
    pub lon: f64,
    pub alt: f64,
    #[serde(default)]
    pub p1: f64,
    #[serde(default)]
    pub p2: f64,
    #[serde(default)]
    pub p3: f64,
    #[serde(default)]
    pub p4: f64,
    #[serde(default)]
    pub frame: Option<String>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub z: f64,
}

/// One item read back from the vehicle, as MISSION_ITEM_INT carries it.
#[derive(Debug, Clone, Serialize)]
pub struct BoardItem {
    pub seq: u16,
    pub cmd: u32,
    pub frame: u32,
    pub p1: f32,
    pub p2: f32,
    pub p3: f32,
    pub p4: f32,
    pub lat: f64,
    pub lon: f64,
    pub alt: f32,
    /// x and y as sent: an item without a place may carry values there.
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op")]
pub enum Cmd {
    #[serde(skip)]
    Calibrate { kind: String, reply: std::sync::mpsc::Sender<String> },
    /// `start`, `cancel`, or `accept` for MAV_CMD_DO_*_MAG_CAL. Not a parameter write.
    #[serde(skip)]
    MagCal { action: String, reply: std::sync::mpsc::Sender<String> },
    /// `start` or `pose` for the six-face accelerometer calibration.
    #[serde(skip)]
    AccelCalCmd { action: String, reply: std::sync::mpsc::Sender<String> },
    /// CompassMot. `start` asks the vehicle to arm and pass the throttle stick through. `finish` sends the ack that stops it.
    #[serde(skip)]
    CompassMot { action: String, reply: std::sync::mpsc::Sender<String> },
    /// Spin one motor for a few seconds, or `count` motors one after another from `seq`.
    /// Percent is of the output range, not a flight throttle.
    #[serde(skip)]
    MotorTest {
        seq: u8,
        percent: f32,
        seconds: f32,
        count: u8,
        reply: std::sync::mpsc::Sender<String>,
    },
    #[serde(rename = "param")]
    Param { name: String, value: f64 },
    /// Write a parameter file onto the vehicle. The reply channel is not JSON.
    #[serde(skip)]
    ParamsRestore {
        values: Vec<(String, f64)>,
        reply: std::sync::mpsc::Sender<Result<RestoreReport, String>>,
    },
    #[serde(rename = "preset")]
    Preset { name: String },
    #[serde(rename = "tune")]
    Tune { p: f64, i: f64, d: f64 },
    #[serde(rename = "mode")]
    Mode { mode: String },
    /// A command with a place, as COMMAND_INT. ArduPilot does not take a DO_REPOSITION as COMMAND_LONG, and the f32
    /// degrees there are metres off. `frame`: 0 for an altitude above sea level, else above home.
    #[serde(rename = "command_int")]
    CommandInt {
        command: u16,
        frame: u8,
        #[serde(default)]
        param1: f32,
        #[serde(default)]
        param2: f32,
        #[serde(default)]
        param3: f32,
        #[serde(default)]
        param4: f32,
        lat: f64,
        lon: f64,
        #[serde(default)]
        alt: f32,
    },
    #[serde(rename = "command_long")]
    CommandLong {
        command: u16,
        #[serde(default)]
        param1: f32,
        #[serde(default)]
        param2: f32,
        #[serde(default)]
        param3: f32,
        #[serde(default)]
        param4: f32,
        #[serde(default)]
        param5: f32,
        #[serde(default)]
        param6: f32,
        #[serde(default)]
        param7: f32,
    },
    /// Upload a mission, or clear it when `items` is empty. Not a JSON command.
    #[serde(skip)]
    Mission {
        items: Vec<MissionItem>,
        reply: std::sync::mpsc::Sender<String>,
    },
    /// Read the vehicle's mission back. Not a JSON command.
    #[serde(skip)]
    MissionRead {
        reply: std::sync::mpsc::Sender<Result<Vec<BoardItem>, String>>,
    },
    #[serde(rename = "arm")]
    Arm { on: bool },
    #[serde(rename = "hover")]
    Hover,
    #[serde(rename = "land")]
    Land,
    /// Ask for every flight mode again: which ones may be chosen follows the parameters.
    #[serde(rename = "modes_refresh")]
    ModesRefresh,
    /// A command from the map, as COMMAND_INT: COMMAND_LONG carries degrees in an f32, metres off.
    /// Only `/guided` makes it, after its checks.
    #[serde(skip)]
    Guided(GuidedOrder),
    #[serde(rename = "stick")]
    Stick {
        roll: f64,
        pitch: f64,
        yaw: f64,
        thr: f64,
    },
    #[serde(rename = "release")]
    Release,
    #[serde(rename = "connect")]
    Connect { url: String },
    #[serde(rename = "disconnect")]
    Disconnect,
    #[serde(rename = "init")]
    Init { params: HashMap<String, f64> },
    #[serde(rename = "param_read")]
    ParamRead { name: String },
    #[serde(rename = "params_list")]
    ParamsList,
    #[serde(rename = "diagnostics")]
    Diagnostics,
    #[serde(rename = "param_read_index")]
    ParamReadIndex { index: i16 },
    #[serde(rename = "reboot")]
    Reboot,
    #[serde(rename = "reboot_bootloader")]
    RebootBootloader,
    #[serde(rename = "log_list")]
    LogList,
    #[serde(rename = "log_download")]
    LogDownload { id: u16 },
    #[serde(skip)]
    LogPeek { id: u16, size: u32 },
    #[serde(rename = "log_erase")]
    LogErase,
    #[serde(rename = "log_end")]
    LogEnd,
    #[serde(rename = "log_cancel")]
    LogCancel,
    #[serde(rename = "sitl_start")]
    SitlStart {
        vehicle: String,
        wipe: bool,
        home: String,
        speedup: f64,
        /// "native", "wasm", or empty for the platform default.
        #[serde(default)]
        engine: String,
        /// Physics id from `sitl_catalog`; empty or unknown is the vehicle's first.
        #[serde(default)]
        model: String,
        /// Plane options appended to the model name, such as `-catapult`.
        #[serde(default)]
        options: Vec<String>,
        /// The JSON model file (frame, motors, plane coefficients); null for the built-in physics.
        #[serde(default)]
        model_json: Option<serde_json::Value>,
    },
    #[serde(rename = "sitl_stop")]
    SitlStop,
    /// List, read, write, or delete a Lua script, or reload the scripting engine.
    #[serde(skip)]
    Script {
        job: ScriptJob,
        reply: std::sync::mpsc::Sender<Result<serde_json::Value, String>>,
    },
    /// List, read, write, or delete a file on the vehicle.
    #[serde(skip)]
    Files {
        job: FileJob,
        reply: std::sync::mpsc::Sender<Result<serde_json::Value, String>>,
    },
}

#[cfg(test)]
mod sitl_id {
    use super::*;

    #[test]
    fn a_missing_board_id_is_not_the_simulator() {
        let mut sample = Sample::empty();
        assert!(!sample.is_simulator());
        sample.sitl_running = true;
        assert!(sample.is_simulator());
        sample.sitl_running = false;
        sample.truth_lat = Some(-35.36);
        assert!(sample.is_simulator());
        sample.truth_lat = None;
        sample.params.insert("SIM_SPEEDUP".into(), 1.0);
        assert!(sample.is_simulator());
        sample.params.clear();
        sample.params.insert("FRAME_CLASS".into(), 2.0);
        assert!(!sample.is_simulator());
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

pub fn normalize_link(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return DEFAULT_URL.into();
    }
    if strip_prefix_ci(s, "tcpout:").is_some()
        || strip_prefix_ci(s, "tcpin:").is_some()
        || strip_prefix_ci(s, "udpout:").is_some()
        || strip_prefix_ci(s, "udpin:").is_some()
        || strip_prefix_ci(s, "udpbcast:").is_some()
        || strip_prefix_ci(s, "serial:").is_some()
    {
        return s.to_string();
    }
    if let Some(rest) = strip_prefix_ci(s, "tcp:") {
        return format!("tcpout:{rest}");
    }
    if let Some(rest) = strip_prefix_ci(s, "udp:") {
        if rest.contains(':') {
            return format!("udpin:{rest}");
        }
        return format!("udpin:0.0.0.0:{rest}");
    }
    // 14550/14551 are the GCS UDP ports. A bare host:port was opened as TCP and never heard the vehicle.
    if let Some((_, port)) = s.rsplit_once(':') {
        if port == "14550" || port == "14551" {
            return format!("udpout:{s}");
        }
    }
    format!("tcpout:{s}")
}

/// What the map's menu asks of the vehicle. `alt` is metres above home, `amsl` metres above sea level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuidedOrder {
    Goto { lat: f64, lon: f64, alt: f32 },
    Takeoff { alt: f32 },
    /// `air`: a plane's airspeed; else ground speed.
    Speed { ms: f32, air: bool },
    /// Keep the nose or the gimbal on a place.
    Look { lat: f64, lon: f64 },
    LookOff,
    Home { lat: f64, lon: f64, amsl: f32 },
    Photo,
    /// The mission goes on from this item.
    MissionItem { seq: u16 },
}

struct RcState {
    roll: i32,
    pitch: i32,
    yaw: i32,
    thr: i32,
}

struct LinkState {
    sample: Sample,
    rc: RcState,
    rcmap: HashMap<&'static str, u8>,
    virtual_stick: bool,
    /// When the last stick command arrived; a disarmed override with none for a while is released.
    stick_at: Option<Instant>,
    pulse_until: Option<Instant>,
    pulse_roll: i32,
    rc_in_roll: i32,
    rc_in_pitch: i32,
    rc_in_yaw: i32,
    /// 0 until the receiver sends one: then the stick is at rest.
    rc_in_thr: i32,
    angle_max: f64,
    /// Until when a motor test started here may keep the vehicle armed.
    motor_test_until: Option<Instant>,
    have_att_target: bool,
    /// NAV_CONTROLLER_OUTPUT.alt_error as it came; `alt_below_target` gives it one sign.
    alt_error: Option<f64>,
    /// flight_sw_version of AUTOPILOT_VERSION; `None` until it arrives.
    flight_sw: Option<u32>,
    target_system: u8,
    target_component: u8,
    active_log_download: Option<ActiveLogDownload>,
    /// A blocking exchange (mission download) quieted the streams and held the loop:
    /// the session restores the live rates and does not count the gap as lost ATTITUDE.
    after_quiet: bool,
    /// A log list was asked for and none of its LOG_ENTRY has come yet. The last list stays until
    /// then: emptied at the request, it read as "unknown log" to a download asked in that gap.
    log_list_pending: bool,
    params_cached_at: f64,
    params_cache_full: bool,
    params_cache_key: String,
    params_fill_at: Instant,
    params_priority_tries: u8,
    params_file_tried: bool,
    /// FTP bit of AUTOPILOT_VERSION as this link delivers it; `None` until it arrives.
    ftp_capable: Option<bool>,
    /// The last PARAM_VALUE (or file value) stored.
    params_heard_at: Instant,
    /// The largest time_boot_ms seen; a much smaller one is a new boot.
    boot_ms: u32,
    /// The board booted again on a link that stayed open (radio, UDP): it forgot the message
    /// intervals this app set, so the session sends them again.
    new_boot: bool,
    /// The same system id is another vehicle type now: a simulator or a board with other firmware behind an open link.
    other_vehicle: bool,
    /// When the one PARAM_REQUEST_LIST of the by-list fallback went out.
    params_list_at: Option<Instant>,
    /// Repeats of PARAM_REQUEST_LIST after a stream that left many gaps.
    params_list_tries: u8,
    /// When the parameter file is tried again after an unanswered start.
    params_file_retry_at: Option<Instant>,
    params_file_retries: u8,
    /// How many modes AVAILABLE_MODES says there are; missing ones are asked for one by one.
    modes_total: usize,
    /// AVAILABLE_MODES_MONITOR's sequence: a new value means the set changed (a script added a mode).
    modes_seq: Option<u8>,
    modes_asks: u16,
    modes_asked: Option<Instant>,
    /// The last mode index asked for, so the asks go round the missing ones.
    modes_cursor: u8,
    /// Mode indexes whose row is kept on screen while it is asked for again.
    modes_stale: Vec<u8>,
}

impl LinkState {
    fn new() -> Self {
        let mut rcmap = HashMap::new();
        rcmap.insert("roll", 1);
        rcmap.insert("pitch", 2);
        rcmap.insert("thr", 3);
        rcmap.insert("yaw", 4);
        Self {
            sample: Sample::empty(),
            rc: RcState {
                roll: 1500,
                pitch: 1500,
                yaw: 1500,
                thr: 1500,
            },
            rcmap,
            virtual_stick: false,
            stick_at: None,
            pulse_until: None,
            pulse_roll: 1740,
            rc_in_roll: 1500,
            rc_in_pitch: 1500,
            rc_in_yaw: 1500,
            rc_in_thr: 0,
            angle_max: 30.0,
            motor_test_until: None,
            have_att_target: false,
            alt_error: None,
            flight_sw: None,
            target_system: 1,
            target_component: 1,
            active_log_download: None,
            after_quiet: false,
            log_list_pending: false,
            params_cached_at: 0.0,
            params_cache_full: false,
            params_cache_key: String::new(),
            params_fill_at: Instant::now(),
            params_priority_tries: 0,
            params_file_tried: false,
            ftp_capable: None,
            params_heard_at: Instant::now(),
            boot_ms: 0,
            new_boot: false,
            other_vehicle: false,
            params_list_at: None,
            params_list_tries: 0,
            params_file_retry_at: None,
            params_file_retries: 0,
            modes_total: 0,
            modes_seq: None,
            modes_asks: 0,
            modes_asked: None,
            modes_cursor: 0,
            modes_stale: Vec::new(),
        }
    }
}
