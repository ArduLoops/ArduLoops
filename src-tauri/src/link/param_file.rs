// Every parameter in one file over MAVLink file transfer, as Mission Planner does.
// ArduPilot 4.1+ serves `@PARAM/param.pck` (AP_Filesystem_Param.cpp). A vehicle
// without it keeps the PARAM_REQUEST_READ path in `fill_missing_params`.

// `withdefaults=1` adds the default beside each value that differs from it (4.3 and later; older firmware ignores it).
const PARAM_FILE: &str = "@PARAM/param.pck?withdefaults=1";
const PCK_MAGIC: u16 = 0x671b;
const PCK_MAGIC_DEFAULTS: u16 = 0x671c;
/// A slow radio link still finishes well inside this; the ATTITUDE watchdog is 12 s.
const PARAM_FILE_BUDGET: Duration = Duration::from_secs(10);
const PARAM_FILE_MAX: usize = 256 * 1024;
/// The first request: tries and the wait for each before the vehicle counts as silent.
const PROBE_TRIES: usize = 2;
const PROBE_WAIT: Duration = Duration::from_millis(1200);
/// Later tries of the file after an unanswered start, and the pause before each.
const PARAM_FILE_RETRIES: u8 = 2;
const PARAM_FILE_RETRY_GAP: Duration = Duration::from_secs(4);

#[derive(Debug, PartialEq)]
struct ParamPack {
    /// Parameters on the vehicle (`param_count` in PARAM_VALUE).
    total: u16,
    /// In index order from 0, so the position is the parameter index.
    values: Vec<(String, f64)>,
    /// The default of each parameter in `values`, same order; empty when the file came without defaults.
    defaults: Vec<f64>,
}

/// Packed format: header `magic u16, num_params u16, total_params u16`, then per parameter
/// `type:4 flags:4, common_len:4 name_len-1:4, name bytes, value` (value twice when flag bit 0
/// says a default follows). Zero bytes before an entry are padding.
fn parse_param_pack(buf: &[u8]) -> Result<ParamPack, String> {
    if buf.len() < 6 {
        return Err("Parameter file is too short".into());
    }
    let word = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]);
    let magic = word(0);
    if magic != PCK_MAGIC && magic != PCK_MAGIC_DEFAULTS {
        return Err(format!("Parameter file has an unknown header {magic:#06x}"));
    }
    let num = word(2) as usize;
    let total = word(4);
    let mut values = Vec::with_capacity(num);
    let mut defaults = Vec::new();
    let mut last = String::new();
    let mut at = 6;
    while values.len() < num {
        while at < buf.len() && buf[at] == 0 {
            at += 1;
        }
        if at + 2 > buf.len() {
            break;
        }
        let kind = buf[at] & 0x0f;
        let with_default = buf[at] >> 4 & 1 == 1;
        let common = (buf[at + 1] & 0x0f) as usize;
        let name_len = (buf[at + 1] >> 4) as usize + 1;
        at += 2;
        let size = match kind {
            1 => 1,
            2 => 2,
            3 | 4 => 4,
            _ => return Err(format!("Parameter file has an unknown type {kind}")),
        };
        if common > last.len() || at + name_len + size > buf.len() {
            break;
        }
        let mut name = last[..common].to_string();
        name.push_str(&String::from_utf8_lossy(&buf[at..at + name_len]));
        at += name_len;
        let read = |raw: &[u8]| match kind {
            1 => raw[0] as i8 as f64,
            2 => i16::from_le_bytes([raw[0], raw[1]]) as f64,
            3 => i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as f64,
            _ => param_f64(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
        };
        let value = read(&buf[at..at + size]);
        if with_default && at + size * 2 > buf.len() {
            break;
        }
        if magic == PCK_MAGIC_DEFAULTS {
            // The file gives a default only where the value differs from it.
            defaults.push(if with_default { read(&buf[at + size..at + size * 2]) } else { value });
        }
        at += size * if with_default { 2 } else { 1 };
        last = name.clone();
        values.push((name, value));
    }
    Ok(ParamPack { total, values, defaults })
}

impl<'a> Ftp<'a> {
    /// Stores the parameters that have arrived whole, a few times a second, so the
    /// parameter bar fills while the file is still coming and pages can use early values.
    fn show_progress(&mut self, file: &mut Burst) {
        if file.shown_at.is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
            return;
        }
        file.shown_at = Some(Instant::now());
        if let Ok(pack) = parse_param_pack(&file.bytes()) {
            apply_pack(self.st, &pack, &mut file.applied);
        }
    }
}

/// Stores the values of a pack from `applied` on. The position in the file is the index.
fn apply_pack(st: &mut LinkState, pack: &ParamPack, applied: &mut usize) {
    // Count first, so the set is seen as complete when the last value lands.
    st.sample.param_count = pack.total;
    for (index, (name, value)) in pack.values.iter().enumerate().skip(*applied) {
        apply_param(st, name, *value, index as u16, pack.total);
        if let Some(default) = pack.defaults.get(index) {
            st.sample.param_defaults.insert(name.clone(), *default);
        }
    }
    *applied = (*applied).max(pack.values.len());
}

/// Downloads every parameter in one file and stores them as if each came by PARAM_VALUE.
/// Returns how many arrived and how many pieces needed a single read; an error leaves the by-index path to do the work.
fn download_param_file(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    on_sample: &OnSample,
    latest: &std::sync::Mutex<Sample>,
    sitl: &SitlCtl,
    budget: Duration,
) -> Result<(usize, usize), String> {
    let deadline = Instant::now() + budget;
    let (bytes, singles, mut applied) = {
        let mut ftp = Ftp::new(conn, &mut *st, on_sample, latest, sitl, true, Some(deadline));
        // A link without file transfer never answers. Short tries find that out quickly; a
        // slow radio that does carry it still answers one small reply well inside each.
        let mut probe = Err(String::new());
        for _ in 0..PROBE_TRIES {
            ftp.until = Some(deadline.min(Instant::now() + PROBE_WAIT));
            probe = ftp.reset();
            if probe.is_ok() {
                break;
            }
        }
        ftp.until = Some(deadline);
        let outcome = probe.and_then(|_| ftp.read_to_end(PARAM_FILE, deadline, PARAM_FILE_MAX));
        // Closing the session gets a short wait of its own after the budget.
        ftp.until = Some(Instant::now() + Duration::from_millis(500));
        let _ = ftp.exchange(OP_TERMINATE, &[], 0, 0);
        outcome?
    };
    let pack = parse_param_pack(&bytes)?;
    apply_pack(st, &pack, &mut applied);
    Ok((pack.values.len(), singles))
}
