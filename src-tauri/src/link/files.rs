// Files on the vehicle over MAVLink file transfer: the file browser and the assistant's file tool.
// ArduPilot serves its own filesystems by prefix (@SYS, @ROMFS, @PARAM, @MISSION) next to the SD card
// or flash filesystem when the board has one.

/// The largest file read in one job. `@SYS/flash.bin` on a 2 MB part is the biggest file a board serves.
pub const FILE_READ_MAX: usize = 4 * 1024 * 1024;
/// The largest file written in one job.
pub const FILE_WRITE_MAX: usize = 1024 * 1024;
/// The filesystems ArduPilot serves by prefix. Listing `/` names them only when the board has a root filesystem.
pub const VIRTUAL_ROOTS: &[&str] = &["@SYS", "@ROMFS", "@PARAM", "@MISSION"];

#[derive(Debug)]
pub enum FileJob {
    List { path: String },
    Read { path: String },
    Write { path: String, body: Vec<u8> },
    Remove { path: String },
    Mkdir { path: String },
}

pub fn file_path_ok(raw: &str) -> Result<String, String> {
    let path = raw.trim();
    if path.len() > 200 {
        return Err("Path is longer than 200 characters".into());
    }
    if path.split('/').any(|part| part == "..") {
        return Err("Path may not contain ..".into());
    }
    if path.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("Path has a control character".into());
    }
    Ok(path.to_string())
}

impl<'a> Ftp<'a> {
    /// Every entry of a directory, without `.` and `..`.
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        let mut offset = 0u32;
        let mut out = Vec::new();
        loop {
            match self.list_page(path, offset) {
                Ok(page) => {
                    if page.is_empty() {
                        break;
                    }
                    // "." and ".." count toward the offset: the vehicle skips that many entries.
                    offset += page.len() as u32;
                    out.extend(page.into_iter().filter(|e| e.name != "." && e.name != ".." && e.kind != 'S'));
                    if offset > 4_000 {
                        break;
                    }
                }
                Err(ListEnd::Eof) => break,
                Err(ListEnd::Missing) => return Err("Directory was not found".into()),
                Err(ListEnd::Fail(message)) => return Err(message),
            }
        }
        out.sort_by(|a, b| (a.kind != 'D').cmp(&(b.kind != 'D')).then(a.name.cmp(&b.name)));
        Ok(out)
    }
}

fn entry_json(e: &DirEntry) -> serde_json::Value {
    serde_json::json!({ "name": e.name, "kind": if e.kind == 'D' { "dir" } else { "file" }, "bytes": e.bytes })
}

fn run_file_job(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    job: FileJob,
    on_sample: &OnSample,
    latest: &std::sync::Mutex<Sample>,
    sitl: &SitlCtl,
) -> Result<serde_json::Value, String> {
    if !st.sample.ok {
        return Err("Disconnected".into());
    }
    // Long reads keep the link alive: telemetry is read and the heartbeat goes on.
    let mut ftp = Ftp::new(conn, st, on_sample, latest, sitl, true, None);
    ftp.reset()?;
    let result = match job {
        FileJob::List { path } => {
            let path = file_path_ok(&path)?;
            let root = path.is_empty() || path == "/";
            match ftp.list_dir(if root { "/" } else { &path }) {
                Ok(entries) => {
                    let mut list: Vec<serde_json::Value> = entries.iter().map(entry_json).collect();
                    // A root without the prefixed filesystems (an older firmware) gets them added; the browser
                    // finds out on opening which ones answer.
                    if root {
                        for name in VIRTUAL_ROOTS {
                            if !entries.iter().any(|e| e.name == *name) {
                                list.push(serde_json::json!({ "name": name, "kind": "dir", "bytes": 0, "probed": false }));
                            }
                        }
                    }
                    Ok(serde_json::json!({ "path": if root { "/" } else { path.as_str() }, "entries": list }))
                }
                // No root filesystem (no SD card, no flash filesystem): only the prefixed ones.
                Err(_) if root => Ok(serde_json::json!({
                    "path": "/",
                    "root_fs": false,
                    "entries": VIRTUAL_ROOTS.iter().map(|name| serde_json::json!({ "name": name, "kind": "dir", "bytes": 0, "probed": false })).collect::<Vec<_>>(),
                })),
                Err(error) => Err(error),
            }
        }
        FileJob::Read { path } => {
            let path = file_path_ok(&path)?;
            let deadline = Instant::now() + Duration::from_secs(110);
            ftp.until = Some(deadline);
            let mut outcome = ftp.read_to_end(&path, deadline, FILE_READ_MAX);
            // Right after the link comes up the vehicle can miss the open; one more try after a reset.
            if matches!(&outcome, Err(e) if e == FTP_SILENT) {
                let _ = ftp.reset();
                outcome = ftp.read_to_end(&path, deadline, FILE_READ_MAX);
            }
            ftp.until = Some(Instant::now() + Duration::from_millis(500));
            let _ = ftp.exchange(OP_TERMINATE, &[], 0, 0);
            let (bytes, _, _) = outcome?;
            use base64::Engine as _;
            Ok(serde_json::json!({ "path": path, "bytes": bytes.len(), "data": base64_engine().encode(&bytes) }))
        }
        FileJob::Write { path, body } => {
            let path = file_path_ok(&path)?;
            if body.len() > FILE_WRITE_MAX {
                return Err("File is larger than 1 MB".into());
            }
            ftp.write_file(&path, &body)?;
            Ok(serde_json::json!({ "ok": true, "path": path, "bytes": body.len() }))
        }
        FileJob::Remove { path } => {
            let path = file_path_ok(&path)?;
            ftp.remove_file(&path)?;
            Ok(serde_json::json!({ "ok": true, "path": path }))
        }
        FileJob::Mkdir { path } => {
            let path = file_path_ok(&path)?;
            ftp.mkdir(&path)?;
            Ok(serde_json::json!({ "ok": true, "path": path }))
        }
    };
    result
}

fn base64_engine() -> base64::engine::general_purpose::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}
