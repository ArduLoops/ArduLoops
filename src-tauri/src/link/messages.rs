// Command dispatch and incoming MAVLink.

fn deg_e7(deg: f64) -> i32 {
    (deg * 1e7).round() as i32
}

/// SIMSTATE lat/lng are degrees×1e7. SIM_STATE's float is supposed to be degrees,
/// but ArduPilot writes degrees×1e7 there too. A value outside ±180 is that scaled form.
fn sim_deg(v: f32) -> f64 {
    let n = v as f64;
    if n.abs() > 180.0 { n / 1e7 } else { n }
}

/// The MAVLink shape of one plan item: command, frame, x/y/z and param1..param4.
///
/// `crate::mission_catalog` (src/lib/missionCommands.json) lists every command AP_Mission
/// stores and the params it keeps (`mavlink_int_to_mission_cmd`). Those params go out as given
/// and the others as 0, so a mission read from the board uploads back unchanged.
/// An item with a place sends it in x/y/z above home, or as `frame` says (`absolute`,
/// `terrain`). An item without one is MAV_FRAME_MISSION and sends the `x`, `y`, `z` values
/// its command uses (camera, gimbal, script arguments).
fn mission_shape(item: &MissionItem) -> (MavCmd, MavFrame, i32, i32, f32, [f32; 4]) {
    let fallback = (MavCmd::MAV_CMD_NAV_WAYPOINT, MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT_INT, 0, 0, 0.0, [0.0f32; 4]);
    let Some(c) = crate::mission_catalog::by_kind(&item.kind) else {
        return fallback;
    };
    let Some(cmd) = MavCmd::from_u32(c.id) else {
        return fallback;
    };
    let raw = [item.p1, item.p2, item.p3, item.p4];
    let mut params = [0.0f32; 4];
    for f in &c.p {
        if let Some(i) = crate::mission_catalog::param_index(&f.f) {
            params[i] = raw[i] as f32;
        }
    }
    if c.loc {
        let frame = match item.frame.as_deref() {
            Some("absolute") => MavFrame::MAV_FRAME_GLOBAL_INT,
            Some("terrain") => MavFrame::MAV_FRAME_GLOBAL_TERRAIN_ALT_INT,
            _ => MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT_INT,
        };
        return (cmd, frame, deg_e7(item.lat), deg_e7(item.lon), item.alt as f32, params);
    }
    let (mut x, mut y, mut z) = (0i32, 0i32, 0.0f32);
    for f in &c.xyz {
        match f.f.as_str() {
            "x" => x = item.x.round() as i32,
            "y" => y = item.y.round() as i32,
            "z" => z = item.z as f32,
            _ => {}
        }
    }
    (cmd, MavFrame::MAV_FRAME_MISSION, x, y, z, params)
}

/// ArduPilot still asks with MISSION_REQUEST, then warns and drops a MISSION_ITEM.
/// Always answer with MISSION_ITEM_INT. Item 0 is home, so its altitude is AMSL;
/// a relative home is what makes Mission Planner refuse the plan.
fn send_mission_item(conn: &dyn MavConnection<MavMessage>, st: &LinkState, item: &MissionItem, seq: u16) {
    let (command, mut frame, x, y, mut z, params) = mission_shape(item);
    let home = seq == 0 && command == MavCmd::MAV_CMD_NAV_WAYPOINT;
    if home {
        frame = MavFrame::MAV_FRAME_GLOBAL_INT;
        if z.abs() < 0.05 {
            if let Some(alt) = st.sample.home_alt_m {
                z = alt as f32;
            }
        }
    }
    send_msg(
        conn,
        &MavMessage::MISSION_ITEM_INT(MISSION_ITEM_INT_DATA {
            param1: params[0],
            param2: params[1],
            param3: params[2],
            param4: params[3],
            x,
            y,
            z,
            seq,
            command,
            target_system: st.target_system,
            target_component: st.target_component,
            frame,
            current: 0,
            autocontinue: 1,
            ..Default::default()
        }),
    );
}

fn upload_mission(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    items: &[MissionItem],
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> String {
    if items.is_empty() {
        send_msg(
            conn,
            &MavMessage::MISSION_CLEAR_ALL(MISSION_CLEAR_ALL_DATA {
                target_system: st.target_system,
                target_component: st.target_component,
                ..Default::default()
            }),
        );
    } else {
        send_msg(
            conn,
            &MavMessage::MISSION_COUNT(MISSION_COUNT_DATA {
                count: items.len() as u16,
                target_system: st.target_system,
                target_component: st.target_component,
                ..Default::default()
            }),
        );
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut emitted_at = Instant::now();
    // ArduPilot checks each item as it arrives; a refusal names the last item sent.
    let mut last_sent: Option<u16> = None;
    while Instant::now() < deadline {
        match conn.recv() {
            Ok((hdr, msg)) => {
                let request = match &msg {
                    MavMessage::MISSION_REQUEST_INT(v) => Some(v.seq),
                    MavMessage::MISSION_REQUEST(v) => Some(v.seq),
                    _ => None,
                };
                let ack = match &msg {
                    MavMessage::MISSION_ACK(v) => Some(v.mavtype),
                    _ => None,
                };
                handle_msg(st, &hdr, msg);
                if emitted_at.elapsed() >= Duration::from_millis(100) {
                    emit_sample(on_sample, latest, st, sitl);
                    emitted_at = Instant::now();
                }
                if let Some(seq) = request {
                    let Some(item) = items.get(seq as usize) else {
                        return "Mission rejected".into();
                    };
                    send_mission_item(conn, st, item, seq);
                    last_sent = Some(seq);
                }
                if let Some(result) = ack {
                    if result == MavMissionResult::MAV_MISSION_ACCEPTED {
                        return if items.is_empty() {
                            "Mission cleared".into()
                        } else {
                            "Mission uploaded".into()
                        };
                    }
                    let at = last_sent.and_then(|seq| items.get(seq as usize).map(|it| format!(" at item {seq} ({})", it.kind))).unwrap_or_default();
                    return format!("Mission rejected: {result:?}{at}");
                }
            }
            Err(mavlink::error::MessageReadError::Io(e))
                if crate::udp::no_data_yet(&e) => {}
            Err(_) => return "Connection lost during mission upload".into(),
        }
    }
    "Mission upload timed out".into()
}

/// MISSION_REQUEST_LIST, then each item with MISSION_REQUEST_INT, then MISSION_ACK.
fn read_mission(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> Result<Vec<BoardItem>, String> {
    fn request(conn: &dyn MavConnection<MavMessage>, st: &LinkState, seq: Option<u16>) {
        let msg = match seq {
            None => MavMessage::MISSION_REQUEST_LIST(MISSION_REQUEST_LIST_DATA {
                target_system: st.target_system,
                target_component: st.target_component,
                ..Default::default()
            }),
            Some(seq) => MavMessage::MISSION_REQUEST_INT(MISSION_REQUEST_INT_DATA {
                seq,
                target_system: st.target_system,
                target_component: st.target_component,
                ..Default::default()
            }),
        };
        send_msg(conn, &msg);
    }
    // Like a log download: the live streams leave mission replies seconds behind on a
    // busy link, so hold them at the quiet rates until the mission is in.
    let mut quiet: std::collections::VecDeque<(f32, f32)> = quiet_interval_cmds().into();
    let mut quiet_at = Instant::now() - INTERVAL_GAP;
    st.after_quiet = true;
    request(conn, st, None);
    let mut count: Option<u16> = None;
    let mut items: Vec<BoardItem> = Vec::new();
    let mut asked_at = Instant::now();
    let mut emitted_at = Instant::now();
    // The telemetry streams keep the link busy, so a reply can take seconds. Asking again
    // too soon only queues duplicate replies ahead of the one we need.
    let started = Instant::now();
    let mut deadline = started + Duration::from_secs(15);
    while Instant::now() < deadline {
        if !quiet.is_empty() && quiet_at.elapsed() >= INTERVAL_GAP {
            if let Some((mid, us)) = quiet.pop_front() {
                command_long(conn, st.target_system, st.target_component, MavCmd::MAV_CMD_SET_MESSAGE_INTERVAL, mid, us);
            }
            quiet_at = Instant::now();
        }
        match conn.recv() {
            Ok((hdr, msg)) => {
                let mut got = false;
                match &msg {
                    MavMessage::MISSION_COUNT(v) if hdr.system_id as u32 == st.target_system as u32 && count.is_none() => {
                        count = Some(v.count);
                        deadline = started + Duration::from_secs(15 + 3 * v.count as u64).min(Duration::from_secs(170));
                        got = true;
                    }
                    MavMessage::MISSION_ITEM_INT(v)
                        if hdr.system_id as u32 == st.target_system as u32 && count.is_some() && v.seq as usize == items.len() =>
                    {
                        items.push(BoardItem {
                            seq: v.seq,
                            cmd: v.command as u32,
                            frame: v.frame as u32,
                            p1: v.param1,
                            p2: v.param2,
                            p3: v.param3,
                            p4: v.param4,
                            lat: v.x as f64 / 1e7,
                            lon: v.y as f64 / 1e7,
                            alt: v.z,
                            x: v.x,
                            y: v.y,
                        });
                        got = true;
                    }
                    _ => {}
                }
                handle_msg(st, &hdr, msg);
                // A full sample per message is slower than the link: replies would queue
                // behind unread telemetry. Ten a second keeps the screen alive.
                if emitted_at.elapsed() >= Duration::from_millis(100) {
                    emit_sample(on_sample, latest, st, sitl);
                    emitted_at = Instant::now();
                }
                if got {
                    if items.len() as u16 >= count.unwrap_or(0) {
                        send_msg(
                            conn,
                            &MavMessage::MISSION_ACK(MISSION_ACK_DATA {
                                target_system: st.target_system,
                                target_component: st.target_component,
                                mavtype: MavMissionResult::MAV_MISSION_ACCEPTED,
                                ..Default::default()
                            }),
                        );
                        return Ok(items);
                    }
                    request(conn, st, Some(items.len() as u16));
                    asked_at = Instant::now();
                }
            }
            Err(mavlink::error::MessageReadError::Io(e))
                if crate::udp::no_data_yet(&e) => {}
            Err(_) => return Err("Connection lost during mission download".into()),
        }
        // A request or its reply can still drop: ask again after a quiet spell.
        if asked_at.elapsed() > Duration::from_millis(1000) {
            request(conn, st, count.map(|_| items.len() as u16));
            asked_at = Instant::now();
        }
    }
    Err("Mission download timed out".into())
}

/// The order as ArduPilot takes it. ArduCopter accepts NAV_TAKEOFF only in the relative-altitude frame.
/// The command a raw request may send: one this MAVLink dialect knows, and not the storage erase.
pub(crate) fn sendable(command: u16, param1: f32) -> Option<MavCmd> {
    if command == 245 && (param1.round() as i32) == 2 {
        return None;
    }
    MavCmd::from_u32(command as u32)
}

pub(crate) fn guided_command(target_system: u8, target_component: u8, order: GuidedOrder) -> COMMAND_INT_DATA {
    let mut cmd = COMMAND_INT_DATA {
        frame: MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT,
        target_system,
        target_component,
        ..Default::default()
    };
    let place = |cmd: &mut COMMAND_INT_DATA, lat: f64, lon: f64| {
        cmd.x = (lat * 1e7).round() as i32;
        cmd.y = (lon * 1e7).round() as i32;
    };
    match order {
        GuidedOrder::Goto { lat, lon, alt } => {
            cmd.command = MavCmd::MAV_CMD_DO_REPOSITION;
            cmd.param1 = -1.0; // the vehicle's own speed
            cmd.param2 = 1.0; // MAV_DO_REPOSITION_FLAGS_CHANGE_MODE
            cmd.param4 = f32::NAN; // no yaw; on a plane, a clockwise circle
            place(&mut cmd, lat, lon);
            cmd.z = alt;
        }
        GuidedOrder::Takeoff { alt } => {
            cmd.command = MavCmd::MAV_CMD_NAV_TAKEOFF;
            cmd.z = alt;
        }
        GuidedOrder::Speed { ms, air } => {
            cmd.command = MavCmd::MAV_CMD_DO_CHANGE_SPEED;
            cmd.param1 = if air { 0.0 } else { 1.0 };
            cmd.param2 = ms;
            cmd.param3 = -1.0; // throttle unchanged
        }
        GuidedOrder::Look { lat, lon } => {
            cmd.command = MavCmd::MAV_CMD_DO_SET_ROI_LOCATION;
            place(&mut cmd, lat, lon);
        }
        GuidedOrder::LookOff => cmd.command = MavCmd::MAV_CMD_DO_SET_ROI_NONE,
        GuidedOrder::Home { lat, lon, amsl } => {
            cmd.command = MavCmd::MAV_CMD_DO_SET_HOME;
            cmd.frame = MavFrame::MAV_FRAME_GLOBAL;
            place(&mut cmd, lat, lon);
            cmd.z = amsl;
        }
        GuidedOrder::Photo => {
            cmd.command = MavCmd::MAV_CMD_DO_DIGICAM_CONTROL;
            cmd.x = 1; // shoot
        }
        GuidedOrder::MissionItem { seq } => {
            cmd.command = MavCmd::MAV_CMD_DO_SET_MISSION_CURRENT;
            cmd.param1 = seq as f32;
        }
    }
    cmd
}

fn apply_cmd(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    cmd: Cmd,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) {
    match cmd {
        Cmd::Param { name, value } => set_param(conn, st, &name, value),
        Cmd::ParamsRestore { values, reply } => {
            let result = restore_params(conn, st, &values, |st| {
                emit_sample(on_sample, latest, st, sitl);
            });
            let _ = reply.send(result);
        }
        Cmd::ParamRead { name } => {
            send_msg(
                conn,
                &MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
                    param_index: -1,
                    target_system: st.target_system,
                    target_component: st.target_component,
                    param_id: param_id(&name),
                }),
            );
        }
        Cmd::Calibrate { kind, reply } => {
            if !st.sample.ok || st.sample.armed || wall_time() - st.sample.heartbeat_at > 3.0 {
                let _ = reply.send("Calibration requires a fresh disarmed connection".into());
                return;
            }
            let (param1, param3, param5) = match kind.as_str() {
                "gyro" => (1.0, 0.0, 0.0),
                "level" => (0.0, 0.0, 2.0),
                "baro" => (0.0, 1.0, 0.0),
                "accel" => (0.0, 0.0, 4.0),
                _ => {
                    let _ = reply.send("Unsupported calibration".into());
                    return;
                }
            };
            let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
                command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
                target_system: st.target_system, target_component: st.target_component,
                confirmation: 0, param1, param2: 0.0, param3, param4: 0.0,
                param5, param6: 0.0, param7: 0.0,
            });
            if conn.send(&header(), &message).is_err() {
                let _ = reply.send("Could not send calibration command".into());
                return;
            }
            let deadline = Instant::now() + Duration::from_secs(35);
            let mut result = "Calibration timed out; check vehicle messages before retrying".to_string();
            while Instant::now() < deadline {
                match conn.recv() {
                    Ok((hdr, msg)) => {
                        let ack = if hdr.system_id == u32::from(st.target_system) && hdr.component_id == st.target_component {
                            if let MavMessage::COMMAND_ACK(v) = &msg {
                                (v.command == MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION).then_some(v.result as u8)
                            } else { None }
                        } else { None };
                        handle_msg(st, &hdr, msg);
                        emit_sample(on_sample, latest, st, sitl);
                        if let Some(code) = ack {
                            if code == 0 { result = "Calibration completed".into(); break; }
                            if code != 5 { result = "Calibration rejected or failed; check vehicle messages".into(); break; }
                        }
                    }
                    Err(mavlink::error::MessageReadError::Io(e)) if crate::udp::no_data_yet(&e) => {},
                    Err(_) => { result = "Connection lost during calibration".into(); break; }
                }
            }
            let _ = reply.send(result);
        }
        Cmd::MagCal { action, reply } => {
            let result = compass_cal(conn, st, &action, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::AccelCalCmd { action, reply } => {
            let result = accel_cal(conn, st, &action, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::CompassMot { action, reply } => {
            let result = compass_mot(conn, st, &action, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::MotorTest { seq, percent, seconds, count, reply } => {
            let result = motor_test(conn, st, seq, percent, seconds, count, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::ParamsList => request_param_list(conn, st),
        Cmd::Diagnostics => request_diagnostics(conn, st),
        Cmd::LogList => request_log_list(conn, st),
        Cmd::LogEnd => end_log_request(conn, st),
        Cmd::LogCancel => {
            let full = st.active_log_download.as_ref().is_some_and(|active| active.peek_head == 0);
            if full {
                st.active_log_download = None;
                end_log_request(conn, st);
                if let Some(report) = st.sample.log_download.as_mut() {
                    if !report.complete {
                        report.complete = true;
                        report.error = "Download cancelled".into();
                        report.updated_at = wall_time();
                    }
                }
            }
        }
        Cmd::LogErase => {
            // LOG_ERASE clears the log dataflash only. It is not a parameter reset.
            send_msg(
                conn,
                &MavMessage::LOG_ERASE(LOG_ERASE_DATA {
                    target_system: st.target_system,
                    target_component: st.target_component,
                }),
            );
        }
        Cmd::LogPeek { id, size } => {
            if st.active_log_download.as_ref().is_some_and(|active| active.peek_head == 0) {
                return;
            }
            if st.active_log_download.as_ref().is_some_and(|active| active.id == id && active.peek_head > 0) {
                return;
            }
            if size == 0 {
                fail_log_peek(st, id, 0, "Log is empty");
                return;
            }
            let size = size as usize;
            let peek_head = size.min(LOG_PEEK_HEAD);
            let peek_tail = if size > peek_head {
                (size - peek_head).min(LOG_PEEK_TAIL)
            } else {
                0
            };
            let chunks = size.div_ceil(LOG_BLOCK);
            let now = Instant::now();
            st.active_log_download = Some(ActiveLogDownload {
                id,
                size,
                bytes: vec![0; peek_head + peek_tail],
                received: vec![0; chunks.div_ceil(64)],
                received_chunks: 0,
                started: now,
                last_data: now,
                last_request: now,
                requested: (0, 0),
                tail_seen: false,
                peek_head,
                peek_tail,
                scan_from: std::cell::Cell::new(0),
            });
            request_log_range(conn, st, id, 0, peek_head);
        }
        Cmd::LogDownload { id } => {
            let Some(entry) = st.sample.logs.iter().find(|entry| entry.id == id).cloned() else {
                st.sample.log_download = Some(LogDownload {
                    id,
                    size: 0,
                    received: 0,
                    complete: true,
                    path: String::new(),
                    error: "Unknown log ID; refresh the log list first".into(),
                    updated_at: wall_time(),
                });
                return;
            };
            let size = entry.size as usize;
            if size == 0 || size > MAX_LOG_BYTES {
                st.sample.log_download = Some(LogDownload {
                    id,
                    size: entry.size,
                    received: 0,
                    complete: true,
                    path: String::new(),
                    error: if size == 0 {
                        "Log is empty".into()
                    } else {
                        "Log exceeds the 512 MiB download limit".into()
                    },
                    updated_at: wall_time(),
                });
                return;
            }
            if st.active_log_download.as_ref().is_some_and(|active| active.id == id && active.peek_head == 0) {
                update_log_download_report(st, String::new());
                return;
            }
            let chunks = size.div_ceil(LOG_BLOCK);
            let now = Instant::now();
            st.active_log_download = Some(ActiveLogDownload {
                id,
                size,
                bytes: vec![0; size],
                received: vec![0; chunks.div_ceil(64)],
                received_chunks: 0,
                started: now,
                last_data: now,
                last_request: now,
                // The first request runs to the end; once its last chunk is in, the gaps go out at once.
                requested: (0, size),
                tail_seen: false,
                peek_head: 0,
                peek_tail: 0,
                scan_from: std::cell::Cell::new(0),
            });
            update_log_download_report(st, String::new());
            request_log_range(conn, st, id, 0, size);
        }
        Cmd::ParamReadIndex { index } => send_msg(
            conn,
            &MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
                param_index: index,
                target_system: st.target_system,
                target_component: st.target_component,
                param_id: [0u8; 16].into(),
            }),
        ),
        Cmd::Init { params } => {
            if st.sample.armed {
                return;
            }
            let mut names: Vec<String> = params.keys().cloned().collect();
            names.sort();
            // Frame first. Confirm FRAME_CLASS from the vehicle (not the local
            // cache). Do not reboot: Mission Planner SITL often relaunches with
            // -w, EEPROM is empty, boot prints Frame: UNSUPPORTED. Copter
            // re-inits motors from FRAME_CLASS at 1 Hz while disarmed.
            let mut ordered: Vec<String> = Vec::new();
            for must in ["FRAME_CLASS", "FRAME_TYPE"] {
                if names.iter().any(|n| n == must) {
                    ordered.push(must.to_string());
                }
            }
            ordered.extend(
                names
                    .into_iter()
                    .filter(|n| n != "FRAME_CLASS" && n != "FRAME_TYPE"),
            );
            // Values before the writes: a parameter that only takes effect at boot and changes here needs a reboot.
            let at_boot = init_reboot_names(&ordered, &params, &st.sample.params, params_whole(st), |name| waits_for_boot(st, name, params[name]));
            let extra = usize::from(params.contains_key("FRAME_CLASS"));
            let total = (ordered.len() + extra) as u32;
            let mut done = 0u32;
            st.sample.init_done = 0;
            st.sample.init_total = total;
            emit_sample(on_sample, latest, st, sitl);
            for name in &ordered {
                if let Some(&value) = params.get(name) {
                    if name == "FRAME_CLASS" || name == "FRAME_TYPE" {
                        if !set_param_wait(conn, st, name, value) {
                            st.sample.add_text(format!("WARNING Init: {name} not confirmed"));
                        }
                    } else {
                        set_param_now(conn, st, name, value);
                    }
                    done += 1;
                    st.sample.init_done = done;
                    emit_sample(on_sample, latest, st, sitl);
                }
            }
            if let Some(&v) = params.get("FRAME_CLASS") {
                if !set_param_wait(conn, st, "FRAME_CLASS", v) {
                    st.sample.add_text("WARNING Init: FRAME_CLASS not confirmed".into());
                }
                done += 1;
                st.sample.init_done = done;
                emit_sample(on_sample, latest, st, sitl);
            }
            let settle = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < settle {
                pump_rx(conn, st);
                std::thread::sleep(Duration::from_millis(50));
            }
            st.sample.init_done = 0;
            st.sample.init_total = 0;
            // On the simulator a boot-time parameter Init changed is applied by a reboot: until then, a battery type
            // that differs from the one the firmware started refuses arming. A real board keeps the reboot to the user.
            if !at_boot.is_empty() && st.sample.is_simulator() && !st.sample.armed {
                st.sample.add_text(format!("INFO Init: rebooting SITL to apply {}", at_boot.join(", ")));
                emit_sample(on_sample, latest, st, sitl);
                reboot_fc(conn, st);
            }
            emit_sample(on_sample, latest, st, sitl);
        }
        Cmd::Preset { name } => {
            let (p, i, d, ang, shape) = match name.as_str() {
                "wool" => (0.006, 0.004, 0.0005, 2.0, false),
                "hot" => (0.675, STOCK_I, STOCK_D, STOCK_ANG, false),
                _ => (STOCK_P, STOCK_I, STOCK_D, STOCK_ANG, true),
            };
            set_rate_pid(conn, st, p, i, d, Some(ang));
            if shape || name == "stock" {
                set_input_shape(conn, st, STOCK_TC, STOCK_ACC, STOCK_RMAX);
            }
        }
        Cmd::Tune { p, i, d } => set_rate_pid(conn, st, p, i, d, None),
        Cmd::Mission { items, reply } => {
            let result = upload_mission(conn, st, &items, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::MissionRead { reply } => {
            let result = read_mission(conn, st, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::Mode { mode } => {
            if let Some(custom) = mode_number(&st.sample, &mode) {
                command_long(
                    conn,
                    st.target_system,
                    st.target_component,
                    MavCmd::MAV_CMD_DO_SET_MODE,
                    1.0,
                    custom as f32,
                );
            }
        }
        Cmd::ModesRefresh => refresh_modes(st),
        Cmd::Guided(order) => {
            send_msg(conn, &MavMessage::COMMAND_INT(guided_command(st.target_system, st.target_component, order)));
        }
        Cmd::CommandLong {
            command,
            param1,
            param2,
            param3,
            param4,
            param5,
            param6,
            param7,
        } => {
            if let Some(mav_cmd) = sendable(command, param1) {
                send_msg(
                    conn,
                    &MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
                        param1,
                        param2,
                        param3,
                        param4,
                        param5,
                        param6,
                        param7,
                        command: mav_cmd,
                        target_system: st.target_system,
                        target_component: st.target_component,
                        confirmation: 0,
                    }),
                );
            }
        }
        Cmd::CommandInt { command, frame, param1, param2, param3, param4, lat, lon, alt } => {
            if let Some(command) = sendable(command, param1) {
                send_msg(
                    conn,
                    &MavMessage::COMMAND_INT(COMMAND_INT_DATA {
                        command,
                        frame: if frame == 0 { MavFrame::MAV_FRAME_GLOBAL } else { MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT },
                        param1,
                        param2,
                        param3,
                        param4,
                        x: (lat * 1e7).round() as i32,
                        y: (lon * 1e7).round() as i32,
                        z: alt,
                        target_system: st.target_system,
                        target_component: st.target_component,
                        ..Default::default()
                    }),
                );
            }
        }
        Cmd::Arm { on } => {
            // GCS disarm is refused while Copter !land_complete / Plane is_flying.
            // 21196 is ArduPilot's force-disarm magic (GCS.h magic_force_arm_disarm_value).
            if !on {
                st.virtual_stick = false;
                st.pulse_until = None;
                st.rc.thr = 0;
            }
            let force = if on { 0.0 } else { 21196.0 };
            for comp in [st.target_component, 1, 0] {
                command_long(
                    conn,
                    st.target_system,
                    comp,
                    MavCmd::MAV_CMD_COMPONENT_ARM_DISARM,
                    if on { 1.0 } else { 0.0 },
                    force,
                );
            }
        }
        Cmd::Hover => {
            st.virtual_stick = true;
            st.stick_at = Some(Instant::now());
            st.rc.thr = throttle_rest(&st.sample);
            st.rc.roll = 1500;
            st.rc.pitch = 1500;
            st.rc.yaw = 1500;
        }
        Cmd::Land => {
            st.virtual_stick = true;
            st.stick_at = Some(Instant::now());
            // Low throttle descends a copter and backs a rover up.
            st.rc.thr = if st.sample.frame == "rover" { throttle_rest(&st.sample) } else { 1100 };
            st.rc.roll = 1500;
            st.rc.pitch = 1500;
            st.rc.yaw = 1500;
        }
        Cmd::Stick {
            roll,
            pitch,
            yaw,
            thr,
        } => {
            st.virtual_stick = true;
            st.stick_at = Some(Instant::now());
            st.rc.roll = pwm(roll, 1500);
            st.rc.pitch = pwm(pitch, 1500);
            st.rc.yaw = pwm(yaw, 1500);
            st.rc.thr = if thr >= 800.0 && thr <= 2200.0 {
                thr.round() as i32
            } else {
                throttle_rest(&st.sample)
            };
        }
        Cmd::Release => release_sticks(conn, st),
        Cmd::Connect { .. } | Cmd::Disconnect | Cmd::SitlStart { .. } | Cmd::SitlStop => {}
        Cmd::Reboot => reboot_fc(conn, st),
        Cmd::RebootBootloader => reboot_to_bootloader(conn, st),
        Cmd::Script { job, reply } => {
            let result = run_script_job(conn, st, job, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
        Cmd::Files { job, reply } => {
            let result = run_file_job(conn, st, job, on_sample, latest, sitl);
            let _ = reply.send(result);
        }
    }
}

fn note_rc(st: &mut LinkState, chans: &[u16]) {
    if st.sample.rc.len() < chans.len() {
        st.sample.rc.resize(chans.len(), 0);
    }
    st.sample.rc[..chans.len()].copy_from_slice(chans);
    if let Some(raw) = read_rc_chan(st, chans, "roll") {
        if (801..2200).contains(&raw) {
            st.rc_in_roll = raw as i32;
        }
    }
    if let Some(raw) = read_rc_chan(st, chans, "pitch") {
        if (801..2200).contains(&raw) {
            st.rc_in_pitch = raw as i32;
        }
    }
    if let Some(raw) = read_rc_chan(st, chans, "yaw") {
        if (801..2200).contains(&raw) {
            st.rc_in_yaw = raw as i32;
        }
    }
    if let Some(raw) = read_rc_chan(st, chans, "thr") {
        if (801..2200).contains(&raw) {
            st.rc_in_thr = raw as i32;
        }
    }
}

fn read_rc_chan(st: &LinkState, msg_chans: &[u16], axis: &str) -> Option<u16> {
    let fallback = match axis {
        "pitch" => 2,
        "yaw" => 4,
        "thr" => 3,
        _ => 1,
    };
    let n = (*st.rcmap.get(axis).unwrap_or(&fallback) as usize).clamp(1, msg_chans.len());
    msg_chans.get(n - 1).copied()
}

fn mag_slot(sample: &mut Sample, id: u8) -> &mut MagCalSlot {
    if let Some(pos) = sample.mag_cal.iter().position(|slot| slot.id == id) {
        return &mut sample.mag_cal[pos];
    }
    sample.mag_cal.push(MagCalSlot::fresh(id));
    let last = sample.mag_cal.len() - 1;
    &mut sample.mag_cal[last]
}

fn note_mag_progress(sample: &mut Sample, id: u8, status: u8, attempt: u8, pct: u8, mask: [u8; 10]) {
    let slot = mag_slot(sample, id);
    slot.status = status;
    slot.attempt = attempt;
    slot.pct = pct;
    slot.mask = mask;
}

fn note_mag_report(
    sample: &mut Sample,
    id: u8,
    status: u8,
    autosaved: u8,
    fitness: f32,
    ofs: [f32; 3],
    diag: [f32; 3],
    offdiag: [f32; 3],
) {
    let slot = mag_slot(sample, id);
    slot.status = status;
    if status == 4 {
        slot.pct = 100;
    }
    slot.fitness = Some(fitness as f64);
    slot.ofs = [ofs[0] as f64, ofs[1] as f64, ofs[2] as f64];
    slot.diag = [diag[0] as f64, diag[1] as f64, diag[2] as f64];
    slot.offdiag = [offdiag[0] as f64, offdiag[1] as f64, offdiag[2] as f64];
    slot.autosaved = Some(autosaved);
}

const ACCEL_POS_SUCCESS: u32 = 16_777_215;
const ACCEL_POS_FAILED: u32 = 16_777_216;

fn accel_face(pos: u32) -> bool {
    (1..=6).contains(&pos) || pos == ACCEL_POS_SUCCESS || pos == ACCEL_POS_FAILED
}

/// Keep one entry per distinct PreArm line, newest first. A line not repeated for
/// two minutes is dropped; the UI decides which entries still count as current.
fn note_prearm(lines: &mut Vec<PreArmLine>, text: &str, at: f64) {
    lines.retain(|line| line.text != text && at - line.at < 120.0);
    lines.insert(0, PreArmLine { text: text.to_owned(), at });
    lines.truncate(32);
}

fn note_accel_pos(sample: &mut Sample, pos: u32, at: f64) {
    if !accel_face(pos) {
        return;
    }
    sample.accel_cal.pos = pos;
    sample.accel_cal.at = at;
}

fn accel_cal(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    action: &str,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> String {
    if !st.sample.ok || st.sample.armed || wall_time() - st.sample.heartbeat_at > 3.0 {
        return "Calibration requires a fresh disarmed connection".into();
    }
    if action == "pose" {
        let pos = st.sample.accel_cal.pos;
        if !(1..=6).contains(&pos) {
            return "The vehicle is not asking for a face".into();
        }
        let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
            command: MavCmd::MAV_CMD_ACCELCAL_VEHICLE_POS,
            target_system: st.target_system,
            target_component: st.target_component,
            confirmation: 0,
            param1: pos as f32,
            param2: 0.0,
            param3: 0.0,
            param4: 0.0,
            param5: 0.0,
            param6: 0.0,
            param7: 0.0,
        });
        if conn.send(&header(), &message).is_err() {
            return "Could not send calibration command".into();
        }
        return wait_cmd_ack(conn, st, on_sample, latest, sitl, MavCmd::MAV_CMD_ACCELCAL_VEHICLE_POS, 5, "Face accepted");
    }
    if action != "start" {
        return "Unsupported calibration".into();
    }
    st.sample.accel_cal = AccelCal { pos: 0, at: 0.0 };
    emit_sample(on_sample, latest, st, sitl);
    let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
        target_system: st.target_system,
        target_component: st.target_component,
        confirmation: 0,
        param1: 0.0,
        param2: 0.0,
        param3: 0.0,
        param4: 0.0,
        param5: 1.0,
        param6: 0.0,
        param7: 0.0,
    });
    if conn.send(&header(), &message).is_err() {
        return "Could not send calibration command".into();
    }
    wait_cmd_ack(
        conn,
        st,
        on_sample,
        latest,
        sitl,
        MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
        45,
        "Accelerometer calibration started",
    )
}

fn wait_cmd_ack(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
    command: MavCmd,
    seconds: u64,
    ok_message: &str,
) -> String {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut result = "Calibration timed out; check vehicle messages before retrying".to_string();
    while Instant::now() < deadline {
        match conn.recv() {
            Ok((hdr, msg)) => {
                let ack = if hdr.system_id == u32::from(st.target_system) && hdr.component_id == st.target_component {
                    if let MavMessage::COMMAND_ACK(v) = &msg {
                        (v.command == command).then_some(v.result as u8)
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
                        result = ok_message.into();
                        break;
                    }
                    if code != 5 {
                        result = "Calibration rejected or failed; check vehicle messages".into();
                        break;
                    }
                }
            }
            Err(mavlink::error::MessageReadError::Io(e))
                if crate::udp::no_data_yet(&e) => {}
            Err(_) => {
                result = "Connection lost during calibration".into();
                break;
            }
        }
    }
    result
}

fn compass_mot(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    action: &str,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> String {
    if action == "finish" {
        let message = MavMessage::COMMAND_ACK(COMMAND_ACK_DATA {
            command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
            result: MavResult::MAV_RESULT_ACCEPTED,
            ..Default::default()
        });
        if conn.send(&header(), &message).is_err() {
            return "Could not send calibration command".into();
        }
        return "CompassMot finish sent".into();
    }
    if action != "start" {
        return "Unsupported calibration".into();
    }
    if !st.sample.ok || st.sample.armed || wall_time() - st.sample.heartbeat_at > 3.0 {
        return "Calibration requires a fresh disarmed connection".into();
    }
    let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
        target_system: st.target_system,
        target_component: st.target_component,
        confirmation: 0,
        param1: 0.0,
        param2: 0.0,
        param3: 0.0,
        param4: 0.0,
        param5: 0.0,
        param6: 1.0,
        param7: 0.0,
    });
    if conn.send(&header(), &message).is_err() {
        return "Could not send calibration command".into();
    }
    wait_cmd_ack(conn, st, on_sample, latest, sitl, MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION, 8, "CompassMot started")
}

/// A motor test within the app's limits: up to 25% for 1 to 3 seconds. ArduRover numbers its outputs by role
/// (1 throttle, 2 steering, 3 left, 4 right; on an omni frame, motors 1 to 4), runs them backwards too, and its
/// steering servo may go to the end of its travel.
/// Whether a rover's motors push backwards now, from the live outputs of its throttle or its motors against their trims.
/// Omni motors count by the throttle factors of AP_MotorsUGV::setup_omni.
fn drives_back(s: &Sample) -> bool {
    if s.frame != "rover" {
        return false;
    }
    let param = |name: String| s.params.get(&name).copied();
    let omni: [f64; 4] = match s.params.get("FRAME_TYPE").map_or(0, |v| v.round() as i64) {
        1 => [1.0, 0.0, 1.0, 0.0],
        2 => [1.0; 4],
        3 => [0.0, 1.0, 0.0, 1.0],
        4 => [-1.0, 0.732, 0.268, 0.0],
        _ => [0.0; 4],
    };
    let mut push = 0.0;
    for out in 1..=16 {
        let share = match param(format!("SERVO{out}_FUNCTION")).map_or(0, |v| v.round() as i64) {
            70 | 73 | 74 => 1.0,
            motor @ 33..=36 => omni[(motor - 33) as usize],
            _ => 0.0,
        };
        let Some(pwm) = s.live_nums.get(&format!("SERVO_OUTPUT_RAW.servo{out}_raw")).filter(|pwm| **pwm > 0.0) else { continue };
        let off = pwm - param(format!("SERVO{out}_TRIM")).unwrap_or(1500.0);
        push += share * if param(format!("SERVO{out}_REVERSED")) == Some(1.0) { -off } else { off };
    }
    push < 0.0
}

pub(crate) fn motor_test_fits(s: &Sample, seq: u8, percent: f32, seconds: f32) -> bool {
    if !(1.0..=3.0).contains(&seconds) {
        return false;
    }
    if s.frame != "rover" {
        return (1..=12).contains(&seq) && (1.0..=25.0).contains(&percent);
    }
    let drives = |function: f64| s.params.iter().any(|(name, v)| *v == function && name.starts_with("SERVO") && name.ends_with("_FUNCTION"));
    let top = if seq == 2 && drives(26.0) && !drives(34.0) { 100.0 } else { 25.0 };
    (1..=4).contains(&seq) && (1.0..=top).contains(&percent.abs())
}

fn motor_test(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    seq: u8,
    percent: f32,
    seconds: f32,
    count: u8,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> String {
    if !st.sample.ok || wall_time() - st.sample.heartbeat_at > 3.0 {
        return "Calibration requires a fresh disarmed connection".into();
    }
    // The vehicle is armed while its own test runs, and a stop or the next motor comes then.
    let testing = st.motor_test_until.is_some_and(|until| Instant::now() < until);
    if st.sample.armed && !testing {
        return "Disarm before a motor test".into();
    }
    // Zero throttle and zero timeout is a stop: the vehicle ends the test on its next loop.
    let stop = percent == 0.0 && seconds == 0.0;
    if !stop && !motor_test_fits(&st.sample, seq, percent, seconds) {
        return "Motor test rejected. Check the vehicle message.".into();
    }
    let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        command: MavCmd::MAV_CMD_DO_MOTOR_TEST,
        target_system: st.target_system,
        target_component: st.target_component,
        confirmation: 0,
        param1: seq as f32,
        param2: 0.0,
        param3: percent,
        param4: seconds,
        param5: count.max(1) as f32,
        param6: 0.0,
        param7: 0.0,
    });
    if conn.send(&header(), &message).is_err() {
        return "Could not send calibration command".into();
    }
    // A heartbeat that still says armed may follow the end of the test by a second. Rover tests one motor, whatever the count.
    let runs = if stop { 0.0 } else if st.sample.frame == "rover" { seconds } else { seconds * count.max(1) as f32 };
    st.motor_test_until = Some(Instant::now() + Duration::from_secs_f32(runs + 1.5));
    let ok = if stop { "Motor test stopped" } else { "Motor test started" };
    let result = wait_cmd_ack(conn, st, on_sample, latest, sitl, MavCmd::MAV_CMD_DO_MOTOR_TEST, 8, ok);
    // A refused test does not run, so an armed vehicle after it was armed by the pilot.
    if result != ok {
        st.motor_test_until = None;
    }
    if result == "Calibration rejected or failed; check vehicle messages" {
        return "Motor test rejected. Check the vehicle message.".into();
    }
    if result.starts_with("Calibration timed out") {
        return "Motor test timed out".into();
    }
    result
}

fn compass_cal(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    action: &str,
    on_sample: &OnSample,
    latest: &Mutex<Sample>,
    sitl: &SitlCtl,
) -> String {
    if !st.sample.ok || st.sample.armed || wall_time() - st.sample.heartbeat_at > 3.0 {
        return "Calibration requires a fresh disarmed connection".into();
    }
    let (command, p1, p2, p3) = match action {
        "start" => (MavCmd::MAV_CMD_DO_START_MAG_CAL, 0.0, 1.0, 1.0),
        "cancel" => (MavCmd::MAV_CMD_DO_CANCEL_MAG_CAL, 0.0, 0.0, 0.0),
        "accept" => (MavCmd::MAV_CMD_DO_ACCEPT_MAG_CAL, 0.0, 0.0, 0.0),
        _ => return "Unsupported calibration".into(),
    };
    for (mid, us) in [(MSG_MAG_CAL_PROGRESS, 250_000.0), (MSG_MAG_CAL_REPORT, 500_000.0)] {
        command_long(
            conn,
            st.target_system,
            st.target_component,
            MavCmd::MAV_CMD_SET_MESSAGE_INTERVAL,
            mid,
            us,
        );
    }
    let message = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        command,
        target_system: st.target_system,
        target_component: st.target_component,
        confirmation: 0,
        param1: p1,
        param2: p2,
        param3: p3,
        param4: 0.0,
        param5: 0.0,
        param6: 0.0,
        param7: 0.0,
    });
    if conn.send(&header(), &message).is_err() {
        return "Could not send compass calibration".into();
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut result = "Compass calibration timed out".to_string();
    while Instant::now() < deadline {
        match conn.recv() {
            Ok((hdr, msg)) => {
                let ack = if hdr.system_id == u32::from(st.target_system) && hdr.component_id == st.target_component {
                    if let MavMessage::COMMAND_ACK(v) = &msg {
                        (v.command == command).then_some(v.result as u8)
                    } else {
                        None
                    }
                } else {
                    None
                };
                handle_msg(st, &hdr, msg);
                emit_sample(on_sample, latest, st, sitl);
                if let Some(code) = ack {
                    let ok = code == 0 || (action == "start" && code == 5);
                    if ok && action == "start" {
                        st.sample.mag_cal.clear();
                        result = "Compass calibration started".into();
                    } else if ok && action == "cancel" {
                        for slot in &mut st.sample.mag_cal {
                            if slot.status == 1 || slot.status == 2 || slot.status == 3 {
                                slot.status = 0;
                            }
                        }
                        result = "Compass calibration cancelled".into();
                    } else if ok {
                        result = "Compass calibration accepted".into();
                    } else {
                        result = "Compass calibration was not accepted".into();
                    }
                    emit_sample(on_sample, latest, st, sitl);
                    break;
                }
            }
            Err(mavlink::error::MessageReadError::Io(e))
                if crate::udp::no_data_yet(&e) => {}
            Err(_) => {
                result = "Connection lost during calibration".into();
                break;
            }
        }
    }
    result
}

fn handle_msg(st: &mut LinkState, header: &MavHeader, msg: MavMessage) {
    // Ignore telemetry from other vehicles and GCS processes on a shared UDP link.
    if !matches!(&msg, MavMessage::HEARTBEAT(_))
        && (header.system_id != u32::from(st.target_system) || header.component_id != st.target_component)
    {
        return;
    }
    absorb_message(&mut st.sample.live_nums, &msg);
    match &msg {
        MavMessage::COMMAND_LONG(v) if v.command == MavCmd::MAV_CMD_ACCELCAL_VEHICLE_POS => {
            note_accel_pos(&mut st.sample, v.param1.round() as u32, wall_time());
        }
        MavMessage::AUTOPILOT_VERSION(v) if header.component_id == st.target_component => {
            // Set: the parameter file can start without waiting. Clear proves nothing; some
            // links clear it and still carry file transfer.
            st.ftp_capable = Some(v.capabilities.contains(MavProtocolCapability::MAV_PROTOCOL_CAPABILITY_FTP));
            if let Some(uid) = mcu_uid(&v.uid2) {
                st.sample.boot_uid = uid;
                st.sample.log_dir = log_dir_key(st);
            }
            log::info!("params: AUTOPILOT_VERSION ftp={:?}", st.ftp_capable);
            st.flight_sw = Some(v.flight_sw_version);
            // Docs and source lookups follow this firmware.
            crate::research::note_board_firmware(&st.sample.frame, v.flight_sw_version);
        }
        MavMessage::MAG_CAL_PROGRESS(v) => note_mag_progress(
            &mut st.sample,
            v.compass_id,
            v.cal_status as u8,
            v.attempt,
            v.completion_pct,
            v.completion_mask,
        ),
        MavMessage::MAG_CAL_REPORT(v) => note_mag_report(
            &mut st.sample,
            v.compass_id,
            v.cal_status as u8,
            v.autosaved,
            v.fitness,
            [v.ofs_x, v.ofs_y, v.ofs_z],
            [v.diag_x, v.diag_y, v.diag_z],
            [v.offdiag_x, v.offdiag_y, v.offdiag_z],
        ),
        _ => {}
    }
    let diagnostic = match &msg {
        MavMessage::AUTOPILOT_VERSION(v) => Some(("AUTOPILOT_VERSION", serde_json::json!(v))),
        MavMessage::OPTICAL_FLOW(v) => {
            st.sample.flow_x = Some(v.flow_comp_m_x as f64);
            st.sample.flow_y = Some(v.flow_comp_m_y as f64);
            st.sample.flow_q = Some(v.quality as f64);
            flow::push(v);
            Some(("OPTICAL_FLOW", serde_json::json!(v)))
        }
        MavMessage::OPTICAL_FLOW_RAD(v) => Some(("OPTICAL_FLOW_RAD", serde_json::json!(v))),
        MavMessage::DISTANCE_SENSOR(v) => {
            st.sample.rng_m = Some(v.current_distance as f64 / 100.0);
            Some(("DISTANCE_SENSOR", serde_json::json!(v)))
        }
        MavMessage::RANGEFINDER(v) => {
            st.sample.rng_m = Some(v.distance as f64);
            st.sample.rng_v = Some(v.voltage as f64);
            Some(("RANGEFINDER", serde_json::json!(v)))
        }
        MavMessage::SYS_STATUS(v) => Some(("SYS_STATUS", serde_json::json!(v))),
        MavMessage::MEMINFO(v) => {
            st.sample.free_mem = Some(if v.freemem32 > 0 { v.freemem32 } else { v.freemem as u32 });
            Some(("MEMINFO", serde_json::json!(v)))
        }
        MavMessage::EKF_STATUS_REPORT(v) => Some(("EKF_STATUS_REPORT", serde_json::json!(v))),
        MavMessage::COMMAND_ACK(v) => Some((
            "COMMAND_ACK",
            serde_json::json!({
                "command": format!("{:?}", v.command), "command_id": v.command as u32,
                "result": format!("{:?}", v.result), "result_id": v.result as u8
            }),
        )),
        MavMessage::STATUSTEXT(v) => Some((
            "STATUSTEXT",
            serde_json::json!({
                "severity": format!("{:?}", v.severity), "text": param_name(&v.text[..])
            }),
        )),
        _ => None,
    };
    if let Some((kind, data)) = diagnostic {
        let count = st
            .sample
            .telemetry
            .get(kind)
            .and_then(|v| v["count"].as_u64())
            .unwrap_or(0)
            + 1;
        let event = serde_json::json!({"message": kind, "received_at": wall_time(),
            "system_id": header.system_id, "component_id": header.component_id,
            "count": count, "data": data});
        st.sample.telemetry.insert(kind.into(), event.clone());
        if kind == "STATUSTEXT" || kind == "COMMAND_ACK" {
            st.sample.events.insert(0, event);
            st.sample.events.truncate(256);
        }
    }
    st.sample.rx = msg_name(&msg).into();
    match msg {
        MavMessage::HEARTBEAT(HEARTBEAT_DATA {
            custom_mode,
            mavtype,
            autopilot,
            base_mode,
            system_status,
            ..
        }) => {
            if mavtype == MavType::MAV_TYPE_GCS {
                return;
            }
            if autopilot != MavAutopilot::MAV_AUTOPILOT_ARDUPILOTMEGA {
                return;
            }
            let frame = frame_of(mavtype);
            if frame.is_empty() {
                return;
            }
            if !st.sample.frame.is_empty() && st.sample.frame != frame && header.system_id == u32::from(st.target_system) {
                st.other_vehicle = true;
            }
            if header.system_id != 0 {
                st.target_system = u8::try_from(header.system_id).unwrap_or(st.target_system);
            }
            st.sample.log_dir = log_dir_key(st);
            if header.component_id != 0 {
                st.target_component = header.component_id;
            }
            st.sample.ok = true;
            st.sample.heartbeat_at = wall_time();
            st.sample.frame = frame;
            st.sample.mode = match st.sample.modes.iter().find(|row| row.n == custom_mode) {
                Some(row) => row.name.clone(),
                None => mode_name(&st.sample.frame, custom_mode),
            };
            // A rover sends NAV_CONTROLLER_OUTPUT only while the autopilot drives; the last one is not a target after that.
            if st.sample.frame == "rover" && !base_mode.contains(MavModeFlag::MAV_MODE_FLAG_GUIDED_ENABLED) {
                st.sample.wp_dist = None;
                st.sample.xtrack = None;
                st.sample.nav_hdg = None;
                st.sample.pitch_tar = None;
            }
            st.sample.armed = base_mode.contains(MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED);
            match system_status {
                // STANDBY is a rover in HOLD, driving or not, so its state says nothing about the ground.
                _ if st.sample.frame == "rover" => st.sample.flying = None,
                MavState::MAV_STATE_ACTIVE => st.sample.flying = Some(true),
                MavState::MAV_STATE_STANDBY => st.sample.flying = Some(false),
                _ => {}
            }
        }
        MavMessage::ATTITUDE(ATTITUDE_DATA {
            time_boot_ms,
            roll,
            pitch,
            yaw,
            rollspeed,
            pitchspeed,
            yawspeed,
        }) => {
            note_boot_time(st, time_boot_ms);
            st.sample.roll = (roll as f64).to_degrees();
            st.sample.pitch = (pitch as f64).to_degrees();
            st.sample.yaw = (yaw as f64).to_degrees();
            if st.sample.des.is_none() {
                st.sample.rate = (rollspeed as f64).to_degrees();
            }
            if st.sample.pitch_des.is_none() {
                st.sample.pitch_rate = (pitchspeed as f64).to_degrees();
            }
            if st.sample.yaw_des.is_none() {
                st.sample.yaw_rate = (yawspeed as f64).to_degrees();
            }
        }
        MavMessage::ATTITUDE_TARGET(ATTITUDE_TARGET_DATA { q, .. }) => {
            // Plane's ATTITUDE_TARGET is QuadPlane-only. Fixed-wing angle
            // setpoint is NAV_CONTROLLER_OUTPUT.nav_roll / nav_pitch. A rover sends none.
            if !matches!(st.sample.frame.as_str(), "plane" | "rover") {
                if let Some(ang) = quat_roll_deg(&q) {
                    st.sample.tar = Some(ang);
                    st.have_att_target = true;
                }
                if let Some(ang) = quat_pitch_deg(&q) {
                    st.sample.pitch_tar = Some(ang);
                    st.have_att_target = true;
                }
                if let Some(ang) = quat_yaw_deg(&q) {
                    st.sample.yaw_tar = Some(ang);
                    st.have_att_target = true;
                }
            }
        }
        MavMessage::NAV_CONTROLLER_OUTPUT(NAV_CONTROLLER_OUTPUT_DATA {
            nav_roll,
            nav_pitch,
            nav_bearing,
            alt_error,
            wp_dist,
            xtrack_error,
            ..
        }) => {
            st.sample.wp_dist = Some(wp_dist as f64);
            if st.sample.frame == "rover" {
                // Its roll and altitude fields are always zero, and its pitch is the lean a balance bot asks for.
                st.sample.xtrack = Some(xtrack_error as f64);
                st.sample.nav_hdg = Some((nav_bearing as f64).rem_euclid(360.0));
                st.sample.pitch_tar = (st.sample.params.get("FRAME_CLASS") == Some(&3.0)).then_some(nav_pitch as f64);
            } else {
                if st.sample.frame == "plane" || !st.have_att_target {
                    st.sample.tar = Some(nav_roll as f64);
                    st.sample.pitch_tar = Some(nav_pitch as f64);
                }
                st.alt_error = Some(alt_error as f64);
                apply_d_targets(st);
            }
        }
        MavMessage::PID_TUNING(PID_TUNING_DATA {
            axis,
            desired,
            achieved,
            P,
            I,
            D,
            FF,
            ..
        }) => {
            // Copter's rate PIDs run in rad/s and send PID_TUNING in rad/s; Plane's fixed-wing rate
            // controllers run in deg/s (GCS_MAVLink_Copter / _Plane send_pid_tuning). The app shows °/s,
            // like ATTITUDE above. (A QuadPlane in a VTOL mode sends its copter rate PIDs in rad/s too.)
            // Rover converts the steering rate and the balance pitch to degrees before it sends them, and its
            // speed controller comes on the ACCZ axis in m/s.
            let k = if matches!(st.sample.frame.as_str(), "plane" | "rover") { 1.0 } else { 180.0 / std::f64::consts::PI };
            let desired = desired as f64 * k;
            let achieved = achieved as f64 * k;
            match axis {
                PidTuningAxis::PID_TUNING_ROLL => {
                    st.sample.des = Some(desired);
                    st.sample.rate = achieved;
                    st.sample.p = Some(P as f64);
                    st.sample.i = Some(I as f64);
                    st.sample.d = Some(D as f64);
                }
                PidTuningAxis::PID_TUNING_PITCH => {
                    st.sample.pitch_des = Some(desired);
                    st.sample.pitch_rate = achieved;
                    st.sample.pitch_p = Some(P as f64);
                    st.sample.pitch_i = Some(I as f64);
                    st.sample.pitch_d = Some(D as f64);
                }
                PidTuningAxis::PID_TUNING_ACCZ if st.sample.frame == "rover" => {
                    st.sample.spd_des = Some(desired);
                    st.sample.spd = Some(achieved);
                    st.sample.spd_p = Some(P as f64);
                    st.sample.spd_i = Some(I as f64);
                    st.sample.spd_d = Some(D as f64);
                    st.sample.spd_ff = Some(FF as f64);
                }
                // A rover's steering is its turn rate, so it shares the yaw fields. A plane's STEER is its nosewheel.
                PidTuningAxis::PID_TUNING_STEER if st.sample.frame != "rover" => {}
                PidTuningAxis::PID_TUNING_YAW | PidTuningAxis::PID_TUNING_STEER => {
                    st.sample.yaw_des = Some(desired);
                    st.sample.yaw_rate = achieved;
                    st.sample.yaw_p = Some(P as f64);
                    st.sample.yaw_i = Some(I as f64);
                    st.sample.yaw_d = Some(D as f64);
                    st.sample.yaw_ff = Some(FF as f64);
                }
                _ => {}
            }
        }
        MavMessage::GLOBAL_POSITION_INT(GLOBAL_POSITION_INT_DATA {
            lat,
            lon,
            relative_alt,
            vz,
            ..
        }) => {
            if lat != 0 || lon != 0 {
                st.sample.lat = Some(lat as f64 / 1e7);
                st.sample.lon = Some(lon as f64 / 1e7);
            }
            st.sample.alt = Some(relative_alt as f64 / 1000.0);
            st.sample.climb = Some(-(vz as f64) / 100.0);
            apply_d_targets(st);
        }
        MavMessage::GPS_RAW_INT(GPS_RAW_INT_DATA {
            lat,
            lon,
            fix_type,
            satellites_visible,
            ..
        }) => {
            let fix = fix_type as u8;
            st.sample.gps_fix = Some(fix);
            st.sample.gps_sats = Some(satellites_visible);
            if fix >= 2 && (lat != 0 || lon != 0) {
                st.sample.gps_lat = Some(lat as f64 / 1e7);
                st.sample.gps_lon = Some(lon as f64 / 1e7);
            } else {
                st.sample.gps_lat = None;
                st.sample.gps_lon = None;
            }
        }
        MavMessage::SIMSTATE(SIMSTATE_DATA { lat, lng, .. }) => {
            if lat != 0 || lng != 0 {
                st.sample.truth_lat = Some(lat as f64 / 1e7);
                st.sample.truth_lon = Some(lng as f64 / 1e7);
            }
        }
        MavMessage::SIM_STATE(SIM_STATE_DATA { lat, lon, .. }) => {
            if lat != 0.0 || lon != 0.0 {
                st.sample.truth_lat = Some(sim_deg(lat));
                st.sample.truth_lon = Some(sim_deg(lon));
            }
        }
        MavMessage::HOME_POSITION(HOME_POSITION_DATA {
            latitude, longitude, altitude, ..
        }) => {
            if latitude != 0 || longitude != 0 {
                st.sample.home_lat = Some(latitude as f64 / 1e7);
                st.sample.home_lon = Some(longitude as f64 / 1e7);
            }
            // Wire altitude is millimetres AMSL.
            if altitude != 0 {
                st.sample.home_alt_m = Some(altitude as f64 / 1000.0);
            }
        }
        MavMessage::MISSION_CURRENT(MISSION_CURRENT_DATA { seq, .. }) => {
            st.sample.wp_seq = Some(seq);
        }
        MavMessage::VFR_HUD(VFR_HUD_DATA {
            airspeed,
            groundspeed,
            heading,
            throttle,
            climb,
            ..
        }) => {
            st.sample.aspd = Some(airspeed as f64);
            st.sample.gspd = Some(groundspeed as f64);
            st.sample.hdg = Some(heading as f64);
            // A rover sends the size of its throttle without the sign.
            st.sample.thr_out = Some(if drives_back(&st.sample) { -(throttle as f64) } else { throttle as f64 });
            if st.sample.climb.is_none() {
                st.sample.climb = Some(climb as f64);
            }
        }
        MavMessage::RC_CHANNELS(RC_CHANNELS_DATA {
            chan1_raw,
            chan2_raw,
            chan3_raw,
            chan4_raw,
            chan5_raw,
            chan6_raw,
            chan7_raw,
            chan8_raw,
            chan9_raw,
            chan10_raw,
            chan11_raw,
            chan12_raw,
            chan13_raw,
            chan14_raw,
            chan15_raw,
            chan16_raw,
            chan17_raw,
            chan18_raw,
            ..
        }) => {
            note_rc(
                st,
                &[
                    chan1_raw, chan2_raw, chan3_raw, chan4_raw, chan5_raw, chan6_raw, chan7_raw,
                    chan8_raw, chan9_raw, chan10_raw, chan11_raw, chan12_raw, chan13_raw, chan14_raw,
                    chan15_raw, chan16_raw, chan17_raw, chan18_raw,
                ],
            );
        }
        MavMessage::RC_CHANNELS_RAW(RC_CHANNELS_RAW_DATA {
            chan1_raw,
            chan2_raw,
            chan3_raw,
            chan4_raw,
            chan5_raw,
            chan6_raw,
            chan7_raw,
            chan8_raw,
            ..
        }) => {
            note_rc(
                st,
                &[
                    chan1_raw, chan2_raw, chan3_raw, chan4_raw, chan5_raw, chan6_raw, chan7_raw,
                    chan8_raw,
                ],
            );
        }
        MavMessage::LOG_ENTRY(LOG_ENTRY_DATA {
            id,
            num_logs,
            last_log_num,
            time_utc,
            size,
        }) => {
            if std::mem::take(&mut st.log_list_pending) {
                st.sample.logs.clear();
            }
            st.sample.log_list_at = wall_time();
            st.sample.log_list_expected = Some(num_logs);
            if num_logs == 0 {
                st.sample.logs.clear();
                return;
            }
            let entry = OnboardLog {
                id,
                num_logs,
                last_log_num,
                time_utc,
                size,
            };
            if let Some(existing) = st.sample.logs.iter_mut().find(|item| item.id == id) {
                *existing = entry;
            } else {
                st.sample.logs.push(entry);
                st.sample.logs.sort_by_key(|item| item.id);
            }
        }
        MavMessage::LOG_DATA(LOG_DATA_DATA {
            id,
            ofs,
            count,
            data,
        }) => {
            let Some(active) = st.active_log_download.as_mut() else {
                return;
            };
            if id != active.id {
                return;
            }
            let offset = ofs as usize;
            if count == 0 {
                // ArduPilot's end of file: nothing more can be read here. Asking again only
                // gets the same answer until the download times out.
                log_data_ended(st, offset);
                return;
            }
            if offset >= active.size {
                return;
            }
            let end = (offset + count as usize)
                .min(active.size)
                .min(offset + data.len());
            if end <= offset {
                return;
            }
            write_log_bytes(active, offset, &data[..end - offset]);
            let first_chunk = offset / LOG_BLOCK;
            let last_chunk = (end - 1) / LOG_BLOCK;
            for chunk in first_chunk..=last_chunk {
                if mark_log_bit(&mut active.received, chunk) {
                    active.received_chunks += 1;
                }
            }
            let (start, stop) = active.requested;
            if stop > start && (first_chunk..=last_chunk).contains(&((stop - 1) / LOG_BLOCK)) {
                active.tail_seen = true;
            }
            active.last_data = Instant::now();
            update_log_download_report(st, String::new());
        }
        // Before the first heartbeat the vehicle type is unknown, and a number would take a copter's name. The list is asked for again after it.
        MavMessage::AVAILABLE_MODES(v) if header.component_id == st.target_component && !st.sample.frame.is_empty() => {
            let name = mode_label(&st.sample.frame, v.custom_mode, &param_name(&v.mode_name[..]));
            let row = ModeRow {
                at: v.mode_index,
                n: v.custom_mode,
                name,
                pick: !v.properties.contains(MavModeProperty::MAV_MODE_PROPERTY_NOT_USER_SELECTABLE),
            };
            st.modes_total = v.number_modes as usize;
            st.modes_stale.retain(|at| *at != row.at && *at <= v.number_modes);
            st.sample.modes.retain(|old| old.n != row.n && old.at != row.at && old.at <= v.number_modes);
            st.sample.modes.push(row);
            st.sample.modes.sort_by_key(|row| row.at);
        }
        MavMessage::AVAILABLE_MODES_MONITOR(v) if header.component_id == st.target_component => {
            // ArduPilot starts this message only after a change, so the first one is news too.
            if st.modes_seq != Some(v.seq) {
                refresh_modes(st);
            }
            st.modes_seq = Some(v.seq);
        }
        MavMessage::STATUSTEXT(STATUSTEXT_DATA { severity, text, .. }) => {
            let msg = param_name(&text[..]);
            if msg.is_empty() {
                return;
            }
            if let Some((name, uid)) = boot_identity(&msg) {
                st.sample.board_name = name;
                st.sample.boot_uid = uid;
                st.sample.log_dir = log_dir_key(st);
            }
            let sev = format!("{severity:?}").replace("MAV_SEVERITY_", "");
            if msg.starts_with("PreArm:") {
                // A skipped check's failure comes at DEBUG (AP_Arming::check_failed); it does not block arming.
                let list = if sev == "DEBUG" { &mut st.sample.prearm_skipped } else { &mut st.sample.prearm };
                note_prearm(list, &msg, wall_time());
            }
            note_reboot_text(st, &msg);
            st.sample.add_text(format!("{sev} {msg}"));
        }
        MavMessage::PARAM_VALUE(PARAM_VALUE_DATA {
            param_id,
            param_value,
            param_count,
            param_index,
            ..
        }) => {
            let name = param_name(&param_id[..]);
            if name.is_empty() {
                return;
            }
            let before = st.sample.params.get(&name).copied();
            let value = param_f64(param_value);
            apply_param(st, &name, value, param_index, param_count);
            note_reboot_param(st, &name, before, value);
        }
        _ => {}
    }
}

/// A time_boot_ms well below the largest seen is a new boot: what the last boot waited on is done.
fn note_boot_time(st: &mut LinkState, time_boot_ms: u32) {
    // A reboot this app asked for needs less proof than one that comes by itself.
    let back_by = if rebooting() { 1_000 } else { 5_000 };
    if st.boot_ms > 0 && time_boot_ms.saturating_add(back_by) < st.boot_ms {
        st.sample.reboot_needed.clear();
        st.new_boot = true;
        // Another boot may be other firmware: its modes are asked again.
        st.sample.modes.clear();
        st.modes_total = 0;
        st.modes_stale.clear();
        st.modes_seq = None;
        st.sample.flying = None;
        st.modes_asks = 0;
    }
    st.boot_ms = time_boot_ms;
}

fn need_reboot(st: &mut LinkState, need: RebootNeed) {
    if !st.sample.reboot_needed.iter().any(|have| have.kind == need.kind && have.name == need.name && have.text == need.text) {
        st.sample.reboot_needed.push(need);
    }
}

/// The parameters an Init write changes that take effect only at boot. A value not read yet counts as a change; once
/// the whole set is read (`whole`), a name that is not in it is a parameter this vehicle does not have.
pub(crate) fn init_reboot_names(
    names: &[String],
    params: &std::collections::HashMap<String, f64>,
    now: &std::collections::HashMap<String, f64>,
    whole: bool,
    at_boot: impl Fn(&str) -> bool,
) -> Vec<String> {
    names
        .iter()
        .filter(|name| at_boot(name))
        .filter(|name| match (params.get(*name), now.get(*name)) {
            (Some(next), Some(before)) => (next - before).abs() > 1e-6 * before.abs().max(1.0),
            (Some(_), None) => !whole,
            _ => false,
        })
        .cloned()
        .collect()
}

/// Whether this value of a parameter does its work only after a reboot: ArduPilot's metadata says so, or a rover's radio
/// failsafe is switched off while no radio is heard. ArduRover then stops checking and keeps the radio as lost
/// (Rover/radio.cpp, radio_failsafe_check), which leaves the pilot's sticks without effect. The metadata comes from the
/// network, so on the very first link of a vehicle type it is not there yet; BATT_MONITOR, which Init writes, is known.
fn waits_for_boot(st: &LinkState, name: &str, value: f64) -> bool {
    if st.sample.frame == "rover" && name == "FS_THR_ENABLE" && value == 0.0 {
        let lost_below = st.sample.params.get("FS_THR_VALUE").copied().unwrap_or(910.0);
        let throttle = st.rcmap.get("thr").copied().unwrap_or(3).max(1) as usize;
        let heard = st.sample.rc.get(throttle - 1).is_some_and(|pwm| f64::from(*pwm) >= lost_below);
        return !heard && !st.virtual_stick;
    }
    name == "BATT_MONITOR" || crate::research::reboot_required(doc_kind(&st.sample.frame), name)
}

/// A changed value of a parameter that ArduPilot's metadata marks RebootRequired. The first value of a
/// parameter on this link is not a change.
fn note_reboot_param(st: &mut LinkState, name: &str, before: Option<f64>, after: f64) {
    let Some(before) = before else { return };
    if (before - after).abs() <= 1e-6 * before.abs().max(1.0) {
        return;
    }
    if waits_for_boot(st, name, after) {
        need_reboot(st, RebootNeed { kind: "param", name: name.to_string(), text: String::new(), at: wall_time() });
    }
}

/// The board's own word: the block logger's "No last page of log", or a message that asks for a reboot.
fn note_reboot_text(st: &mut LinkState, msg: &str) {
    if msg.contains("No last page of log") {
        need_reboot(st, RebootNeed { kind: "log_list", name: String::new(), text: String::new(), at: wall_time() });
    } else if msg.to_ascii_lowercase().contains("reboot") {
        need_reboot(st, RebootNeed { kind: "vehicle", name: String::new(), text: msg.to_string(), at: wall_time() });
    }
}

/// One parameter value from the vehicle, by `PARAM_VALUE` or from the packed file.
/// A parameter travels as f32: 0.001 arrives as 0.0010000000474974513 when widened. The shortest decimal that
/// gives back the same f32 is the value the vehicle holds, and it goes back as the same f32 on a write.
pub(crate) fn param_f64(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(v as f64)
}

fn apply_param(st: &mut LinkState, name: &str, val: f64, index: u16, count: u16) {
    st.sample.params.insert(name.to_string(), val);
    st.sample.param_received.insert(name.to_string(), wall_time());
    st.params_heard_at = Instant::now();
    if st.sample.param_indices.len() + 1 == count as usize && !st.sample.param_indices.contains(&index) && index < count {
        log::info!("params: set complete ({count})");
    }
    st.sample.param_count = count;
    if index < count {
        st.sample.param_indices.insert(index);
    }
    store_received_param(st, name, val);
    match name {
        "ATC_RAT_RLL_P" => st.sample.gain_p = Some(val),
        "ATC_RAT_RLL_I" => st.sample.gain_i = Some(val),
        "ATC_RAT_RLL_D" => st.sample.gain_d = Some(val),
        "ANGLE_MAX" | "ATC_ANGLE_MAX" => {
            if val > 50.0 {
                st.angle_max = val / 100.0;
            } else {
                st.angle_max = val;
            }
        }
        "RCMAP_ROLL" => {
            st.rcmap.insert("roll", val as u8);
        }
        "RCMAP_PITCH" => {
            st.rcmap.insert("pitch", val as u8);
        }
        "RCMAP_THROTTLE" => {
            st.rcmap.insert("thr", val as u8);
        }
        "RCMAP_YAW" => {
            st.rcmap.insert("yaw", val as u8);
        }
        "ATC_INPUT_TC" => st.sample.input_tc = Some(val),
        "ATC_ACC_R_MAX" => st.sample.acc_max = Some(val),
        "ATC_RATE_R_MAX" => st.sample.rate_max = Some(val),
        _ => {}
    }
}

/// The board UID from AUTOPILOT_VERSION.uid2: the 96-bit MCU UID that ChibiOS puts there
/// (`get_system_id_unformatted`), written as the boot banner writes it, three 32-bit words in
/// hex (`004B0039 30345115 37393339` -> `004B00393034511537393339`), so the key matches the
/// banner in the board's DataFlash logs. SITL fills all 18 bytes with its machine id text,
/// which is not a board.
fn mcu_uid(uid2: &[u8; 18]) -> Option<String> {
    let (uid, rest) = uid2.split_at(12);
    if rest.iter().any(|b| *b != 0) || uid.iter().all(|b| *b == 0) {
        return None;
    }
    Some(uid.chunks(4).flat_map(|word| word.iter().rev()).map(|b| format!("{b:02X}")).collect())
}

/// The board line of the boot banner: `<board> XXXXXXXX XXXXXXXX XXXXXXXX`, the short board
/// name and the 96-bit MCU UID (AP_HAL_ChibiOS `Util::get_system_id`). Many board names have no
/// underscore (DAKEFPVH743, MatekH743); the exact UID words keep the other banner lines out.
pub(crate) fn boot_identity(message: &str) -> Option<(String, String)> {
    let mut words = message.split_whitespace();
    let name = words.next()?;
    let name_ok = name.len() <= 23
        && name.bytes().any(|byte| byte.is_ascii_alphabetic())
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !name_ok {
        return None;
    }
    let parts: Vec<&str> = words.collect();
    let uid_ok = (2..=4).contains(&parts.len())
        && parts.iter().all(|part| part.len() == 8 && part.bytes().all(|byte| byte.is_ascii_hexdigit()));
    uid_ok.then(|| (name.to_owned(), parts.concat()))
}

fn msg_name(msg: &MavMessage) -> &'static str {
    match msg {
        MavMessage::HEARTBEAT(_) => "HEARTBEAT",
        MavMessage::ATTITUDE(_) => "ATTITUDE",
        MavMessage::ATTITUDE_TARGET(_) => "ATTITUDE_TARGET",
        MavMessage::PID_TUNING(_) => "PID_TUNING",
        MavMessage::PARAM_VALUE(_) => "PARAM_VALUE",
        MavMessage::STATUSTEXT(_) => "STATUSTEXT",
        MavMessage::GLOBAL_POSITION_INT(_) => "GLOBAL_POSITION_INT",
        MavMessage::VFR_HUD(_) => "VFR_HUD",
        MavMessage::RC_CHANNELS(_) => "RC_CHANNELS",
        MavMessage::NAV_CONTROLLER_OUTPUT(_) => "NAV_CONTROLLER_OUTPUT",
        _ => "MSG",
    }
}
