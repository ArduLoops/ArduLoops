// Lua scripts on the vehicle, over MAVLink file transfer.
// SITL keeps them in ./scripts. A board keeps them in /APM/scripts.

const SCRIPT_MAX: usize = 96 * 1024;
const ROOTS: &[&str] = &["scripts", "/APM/scripts", "APM/scripts"];

#[derive(Debug)]
pub enum ScriptJob {
    List,
    Read { name: String },
    Write { name: String, body: String },
    Delete { name: String },
    Restart,
}

pub fn script_file_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.len() < 5 || name.len() > 64 || !name.to_ascii_lowercase().ends_with(".lua") {
        return Err("Script name must end with .lua and be at most 64 characters".into());
    }
    let stem = &name[..name.len() - 4];
    if stem.is_empty() || stem.starts_with('.') || name.contains("..") {
        return Err("Script name must end with .lua".into());
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.') {
        return Err("Script name may use letters, digits, underscore, hyphen, and dot".into());
    }
    Ok(name.to_string())
}

impl<'a> Ftp<'a> {
    fn find_root(&mut self) -> Result<(&'static str, bool), String> {
        self.reset()?;
        for path in ROOTS {
            match self.list_page(path, 0) {
                Ok(_) | Err(ListEnd::Eof) => return Ok((*path, true)),
                Err(ListEnd::Missing) => continue,
                Err(ListEnd::Fail(message)) => return Err(message),
            }
        }
        Ok(("scripts", false))
    }

    fn list_lua(&mut self, path: &str) -> Result<Vec<serde_json::Value>, String> {
        let mut offset = 0u32;
        let mut files = Vec::new();
        loop {
            match self.list_page(path, offset) {
                Ok(page) => {
                    if page.is_empty() {
                        break;
                    }
                    offset += page.len() as u32;
                    for entry in page {
                        // "." and ".." still count toward the next offset. The
                        // vehicle skips that many directory entries, not files.
                        if entry.name == "." || entry.name == ".." {
                            continue;
                        }
                        if entry.kind == 'F' && script_file_name(&entry.name).is_ok() {
                            files.push(serde_json::json!({ "name": entry.name, "bytes": entry.bytes }));
                        }
                    }
                    if offset > 4_000 {
                        break;
                    }
                }
                Err(ListEnd::Eof) => break,
                Err(ListEnd::Missing) => return Err("Scripts directory was not found".into()),
                Err(ListEnd::Fail(message)) => return Err(message),
            }
        }
        files.sort_by(|a, b| a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")));
        Ok(files)
    }
}

fn script_path(root: &str, name: &str) -> String {
    format!("{}/{}", root.trim_end_matches('/'), name)
}

fn run_script_job(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    job: ScriptJob,
    on_sample: &OnSample,
    latest: &std::sync::Mutex<Sample>,
    sitl: &SitlCtl,
) -> Result<serde_json::Value, String> {
    if !st.sample.ok {
        return Err("Disconnected".into());
    }
    if let ScriptJob::Restart = job {
        return reload_scripts(conn, st, on_sample, latest, sitl);
    }
    let mut ftp = Ftp::new(conn, st, on_sample, latest, sitl, false, None);
    match job {
        ScriptJob::List => {
            let (root, exists) = ftp.find_root()?;
            if !exists {
                return Ok(serde_json::json!({ "files": [] }));
            }
            let files = ftp.list_lua(root)?;
            Ok(serde_json::json!({ "files": files }))
        }
        ScriptJob::Read { name } => {
            let name = script_file_name(&name)?;
            let (root, exists) = ftp.find_root()?;
            if !exists {
                return Err("Script was not found".into());
            }
            let bytes = ftp.read_file(&script_path(root, &name), SCRIPT_MAX)?;
            let body = String::from_utf8(bytes).map_err(|_| "Script is not UTF-8 text".to_string())?;
            Ok(serde_json::json!({ "name": name, "body": body, "bytes": body.len() }))
        }
        ScriptJob::Write { name, body } => {
            let name = script_file_name(&name)?;
            if body.len() > SCRIPT_MAX {
                return Err("Script is larger than 96 KB".into());
            }
            if body.contains('\0') {
                return Err("Script must be text".into());
            }
            let (root, exists) = ftp.find_root()?;
            if !exists {
                ftp.mkdir(root)?;
            }
            ftp.write_file(&script_path(root, &name), body.as_bytes())?;
            Ok(serde_json::json!({ "ok": true, "name": name, "bytes": body.len() }))
        }
        ScriptJob::Delete { name } => {
            let name = script_file_name(&name)?;
            let (root, exists) = ftp.find_root()?;
            if !exists {
                return Err("Script was not found".into());
            }
            ftp.remove_file(&script_path(root, &name))?;
            Ok(serde_json::json!({ "ok": true, "name": name }))
        }
        ScriptJob::Restart => unreachable!(),
    }
}

fn reload_scripts(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    on_sample: &OnSample,
    latest: &std::sync::Mutex<Sample>,
    sitl: &SitlCtl,
) -> Result<serde_json::Value, String> {
    command_long(
        conn,
        st.target_system,
        st.target_component,
        mavlink::dialects::ardupilotmega::MavCmd::MAV_CMD_SCRIPTING,
        3.0,
        0.0,
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        match conn.recv() {
            Ok((hdr, msg)) => {
                let ack = if hdr.system_id == u32::from(st.target_system) && hdr.component_id == st.target_component {
                    if let MavMessage::COMMAND_ACK(v) = &msg {
                        (v.command == mavlink::dialects::ardupilotmega::MavCmd::MAV_CMD_SCRIPTING).then_some(v.result as u8)
                    } else {
                        None
                    }
                } else {
                    None
                };
                handle_msg(st, &hdr, msg);
                emit_sample(on_sample, latest, st, sitl);
                if let Some(code) = ack {
                    if code == 0 {
                        return Ok(serde_json::json!({ "ok": true }));
                    }
                    if code != 5 {
                        return Err("The vehicle refused to reload scripts".into());
                    }
                }
            }
            Err(mavlink::error::MessageReadError::Io(err))
                if err.kind() == std::io::ErrorKind::TimedOut
                    || err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return Err("Connection lost during reload".into()),
        }
    }
    Err("The vehicle did not answer the reload".into())
}

pub fn scripting_flags(sample: &Sample) -> serde_json::Value {
    let compiled = sample.params.contains_key("SCR_ENABLE");
    let enable = sample.params.get("SCR_ENABLE").copied().unwrap_or(0.0);
    let complete = sample.param_count > 0 && sample.param_indices.len() >= sample.param_count as usize;
    serde_json::json!({
        "linked": sample.ok,
        "params_complete": complete,
        "compiled": compiled,
        "enabled": compiled && enable != 0.0,
        "heap": sample.params.get("SCR_HEAP_SIZE").copied(),
    })
}
