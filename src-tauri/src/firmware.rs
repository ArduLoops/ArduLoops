//! Firmware operations are independent of MAVLink; USB writes use an explicit plan.
use serde_json::{json, Value};

pub fn call(operation: &str, arguments: &Value) -> Result<Value, String> {
    crate::firmware_native::call(operation, arguments)
}

pub fn import_local(bytes: &[u8], vehicle: &str) -> Result<Value, String> {
    crate::firmware_native::import_local(bytes, vehicle)
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"ardupilot_firmware_catalog",
            "description":concat!(
                "Read the official custom.ardupilot.org vehicle/version/board/features catalog. ",
                "Feature IDs and defaults come from the selected board/version. ",
                "No device changes.",
            ),
            "inputSchema":{"type":"object","required":["resource"],"additionalProperties":false,"properties":{
                "resource":{"type":"string","enum":["vehicles","versions","boards","features","standard_artifacts"]},
                "vehicle_id":{"type":"string"},"version_id":{"type":"string"},"board_id":{"type":"string"}}}}),
        json!({"name":"ardupilot_firmware_build",
            "description":concat!(
                "plan starts from catalog defaults, or from features when that selected list is passed, then applies enable/disable and closes dependencies. ",
                "submit queues that saved plan with the official build service (no automatic retry on uncertainty). ",
                "status/logs inspect a build. ",
                "download accepts successful locally submitted builds, validates the APJ and saves its SHA256. ",
                "Only board/version/features are sent; no vehicle telemetry. ",
                "Does not flash.",
            ),
            "inputSchema":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
                "action":{"type":"string","enum":["plan","submit","status","logs","download"]},
                "vehicle_id":{"type":"string"},"version_id":{"type":"string"},"board_id":{"type":"string"},
                "features":{"type":"array","items":{"type":"string"}},
                "enable":{"type":"array","items":{"type":"string"}},"disable":{"type":"array","items":{"type":"string"}},
                "plan_id":{"type":"string"},"build_id":{"type":"string"},"tail":{"type":"integer","minimum":1,"maximum":1000}}}}),
        json!({"name":"ardupilot_board_catalog",
            "description":concat!(
                "The flight controllers ArduPilot supports. list: short rows filtered by query, mcu, sensor, vehicle, min_uarts, min_outputs. ",
                "detail: one board at one version (stable, beta, dev, a release or a source branch): pins, serial order, sensors, missing features, versions. ",
                "No device changes.",
            ),
            "inputSchema":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
                "action":{"type":"string","enum":["list","detail"]},
                "query":{"type":"string"},"mcu":{"type":"string"},"sensor":{"type":"string"},"vehicle":{"type":"string","enum":["copter","plane","rover"]},
                "min_uarts":{"type":"integer"},"min_outputs":{"type":"integer"},"limit":{"type":"integer"},"offset":{"type":"integer"},
                "board":{"type":"string"},"version":{"type":"string"}}}}),
        json!({"name":"ardupilot_board_migration",
            "description":concat!(
                "Read a USB board that runs Betaflight or iNav and work out its move to ArduPilot. Never writes to the board. ",
                "devices lists ports, boards in DFU mode and the saved read of each board; read saves the whole dump of the board on port and returns read_id; import takes dump text; ",
                "compare sets its wiring against ArduPilot boards; settings gives its settings as ArduPilot parameters; hwdef_draft writes a first board definition.",
            ),
            "inputSchema":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
                "action":{"type":"string","enum":["devices","read","import","compare","settings","hwdef_draft"]},
                "port":{"type":"string"},"text":{"type":"string"},"read_id":{"type":"string"},"board":{"type":"string"},"version":{"type":"string"},
                "vehicle":{"type":"string","enum":["copter","plane","rover"]},"cells":{"type":"integer"},"prop_in":{"type":"number"},"limit":{"type":"integer"}}}}),
        json!({"name":"ardupilot_firmware_flash",
            "description":concat!(
                "ports lists USB devices. ",
                "prepare validates a downloaded artifact against the live disarmed vehicle, backs up all parameters and returns an expiring plan. ",
                "start_bootloader IRREVERSIBLY WRITES FIRMWARE using the native Rust ArduPilot serial bootloader client. ",
                "Call only after explicit user authorization for this image/device with the exact confirmation from prepare. ",
                "It requires separate UDP telemetry and a USB serial identity, but no Python, pyserial, or ArduPilot checkout. ",
                "prepare_dfu plans the first flash of a board without an ArduPilot bootloader (board, vehicle, version, read_id from ardupilot_board_migration), or puts the saved old firmware back (restore_plan_id, from saved_firmware of ardupilot_board_migration devices); start_bootloader then copies the whole old flash to this computer, erases it and writes. ",
                "No UDP flashing. ",
                "status returns worker progress/logs. ",
                "A verified write still requires reconnecting and checking sensors/modes/pre-arm; it is not proof of flight readiness.",
            ),
            "inputSchema":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
                "action":{"type":"string","enum":["ports","prepare","prepare_dfu","start_bootloader","status"]},
                "read_id":{"type":"string"},"board":{"type":"string"},"vehicle":{"type":"string","enum":["copter","plane","rover"]},"version":{"type":"string"},
                "image_path":{"type":"string"},"restore_plan_id":{"type":"string"},
                "artifact_id":{"type":"string"},"port":{"type":"string"},"plan_id":{"type":"string"},
                "confirmation":{"type":"string"}}}}),
    ]
}
