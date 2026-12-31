// Opening the link and the read loop.


/// Extra GCS ports. 5760 is SERIAL0; do not wander off it onto 5762/5763.
fn sitl_alt_urls(url: &str) -> Vec<String> {
    let Some(("tcpout", rest)) = url.split_once(':') else {
        return Vec::new();
    };
    let Some((host, port)) = rest.rsplit_once(':') else {
        return Vec::new();
    };
    if host != "127.0.0.1" && host != "localhost" {
        return Vec::new();
    }
    if port == "5760" || port == "5770" {
        return Vec::new();
    }
    ["5763", "5762"]
        .into_iter()
        .filter(|p| *p != port)
        .map(|p| format!("tcpout:{host}:{p}"))
        .collect()
}

#[derive(Clone, Copy)]
enum OpenErr {
    Connect,
    AddrInUse,
    NoHeartbeat,
}

fn open_conn(url: &str) -> Result<Box<dyn MavConnection<MavMessage> + Send + Sync>, OpenErr> {
    let udp = url.len() >= 3 && url[..3].eq_ignore_ascii_case("udp");
    let io_err = |err: std::io::Error| {
        if err.kind() == std::io::ErrorKind::AddrInUse {
            OpenErr::AddrInUse
        } else {
            OpenErr::Connect
        }
    };
    #[cfg(not(target_os = "android"))]
    if strip_prefix_ci(url, "serial:").is_some() {
        let conn = crate::serial_link::connect(url).map_err(io_err)?;
        return Ok(Box::new(crate::tlog::LoggedConn::new(conn)));
    }
    let conn = if udp {
        crate::udp::connect(url).map_err(io_err)?
    } else {
        Box::new(mavlink::connect::<MavMessage>(url).map_err(io_err)?)
    };
    Ok(Box::new(crate::tlog::LoggedConn::new(conn)))
}

fn try_open(url: &str) -> Result<Box<dyn MavConnection<MavMessage> + Send + Sync>, OpenErr> {
    let mut conn = open_conn(url)?;
    conn.set_protocol_version(mavlink::MavlinkVersion::V2);
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        let _ = conn.send(&header(), &gcs_heartbeat());
        match conn.recv() {
            Ok((_hdr, MavMessage::HEARTBEAT(hb))) => {
                if hb.mavtype != MavType::MAV_TYPE_GCS
                    && hb.autopilot == MavAutopilot::MAV_AUTOPILOT_ARDUPILOTMEGA
                {
                    return Ok(conn);
                }
            }
            Ok(_) => {}
            Err(mavlink::error::MessageReadError::Io(err))
                if crate::udp::no_data_yet(&err) => {}
            Err(_) => return Err(OpenErr::Connect),
        }
    }
    Err(OpenErr::NoHeartbeat)
}

fn is_udp(url: &str) -> bool {
    url.len() >= 3 && url[..3].eq_ignore_ascii_case("udp")
}

fn serial_url(url: &str) -> bool {
    strip_prefix_ci(url, "serial:").is_some()
}

/// Serial keeps the COM handle for the whole attempt. Retrying it forever
/// blocks the bootloader, so a failed or dropped COM link stays down.
fn give_up_serial(url: &Mutex<String>) {
    if let Ok(mut g) = url.lock() {
        if serial_url(&g) {
            g.clear();
        }
    }
}

fn open_link(
    url: &str,
) -> Result<(Box<dyn MavConnection<MavMessage> + Send + Sync>, String), OpenErr> {
    // UDP has no connect handshake. Keep the socket up and wait for HEARTBEAT in the read loop.
    // Closing it after a few seconds changes the source port, so the vehicle's reply is lost.
    if is_udp(url) {
        let conn = open_conn(url)?;
        crate::tlog::begin();
        return Ok((conn, url.to_string()));
    }
    let mut last = OpenErr::Connect;
    for candidate in std::iter::once(url.to_string()).chain(sitl_alt_urls(url)) {
        match try_open(&candidate) {
            Ok(conn) => {
                crate::tlog::begin();
                return Ok((conn, candidate));
            }
            Err(err) => last = err,
        }
    }
    Err(last)
}

pub type OnSample = Arc<dyn Fn(&Sample) + Send + Sync>;

fn emit_sample(on_sample: &OnSample, latest: &Mutex<Sample>, st: &LinkState, sitl: &SitlCtl) {
    let rebooting = rebooting();
    let mut s = if let Ok(mut g) = latest.lock() {
        *g = st.sample.clone();
        g.rebooting = rebooting;
        sitl.write_into(&mut g);
        g.clone()
    } else {
        let mut s = st.sample.clone();
        s.rebooting = rebooting;
        sitl.write_into(&mut s);
        s
    };
    note_live(&mut s);
    on_sample(&s);
}

fn note_param_identity(st: &mut LinkState) {
    if st.sample.params.is_empty() {
        return;
    }
    let key = crate::db::vehicle_cache_key(&st.sample.frame, &st.sample.board_name, &st.sample.boot_uid);
    if key == st.params_cache_key {
        return;
    }
    st.params_cache_key = key;
    st.params_cache_full = false;
    let full = st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize;
    if full {
        remember_vehicle_params(st);
    }
}

fn store_received_param(st: &mut LinkState, name: &str, value: f64) {
    // The made-up vehicle of a test does not go into this computer's catalog.
    if cfg!(test) {
        return;
    }
    let key = crate::db::vehicle_cache_key(&st.sample.frame, &st.sample.board_name, &st.sample.boot_uid);
    if st.params_cache_key != key {
        st.params_cache_key = key;
        st.params_cache_full = false;
    }
    let full = st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize;
    if full && st.params_cache_full {
        let _ = crate::db::remember_param(&st.sample.frame, &st.sample.board_name, &st.sample.boot_uid, name, value);
        return;
    }
    remember_vehicle_params(st);
}

/// Read by name next to the list stream, so the live screens fill first.
const PRIORITY_PARAMS: &[&str] = &[
    "SCR_ENABLE",
    "SCR_HEAP_SIZE",
    "FRAME_CLASS",
    "FRAME_TYPE",
    "Q_ENABLE",
    "ATC_RAT_RLL_P",
    "ATC_RAT_RLL_I",
    "ATC_RAT_RLL_D",
    "ATC_ANG_RLL_P",
    "ATC_INPUT_TC",
    "ATC_ACC_R_MAX",
    "ATC_RATE_R_MAX",
    "ANGLE_MAX",
    "ATC_ANGLE_MAX",
    "RCMAP_ROLL",
    "RCMAP_PITCH",
    "RCMAP_THROTTLE",
    "RCMAP_YAW",
    "THR_DZ",
];

/// The same for a rover: a name it does not have would hold the later ones back.
const ROVER_PRIORITY_PARAMS: &[&str] = &[
    "SCR_ENABLE",
    "SCR_HEAP_SIZE",
    "FRAME_CLASS",
    "FRAME_TYPE",
    "ATC_STR_RAT_P",
    "ATC_STR_RAT_I",
    "ATC_STR_RAT_D",
    "ATC_STR_RAT_FF",
    "ATC_SPEED_P",
    "ATC_SPEED_I",
    "ATC_SPEED_D",
    "CRUISE_SPEED",
    "CRUISE_THROTTLE",
    "RCMAP_ROLL",
    "RCMAP_THROTTLE",
    "RCMAP_YAW",
];

fn priority_params(frame: &str) -> &'static [&'static str] {
    if frame == "rover" { ROVER_PRIORITY_PARAMS } else { PRIORITY_PARAMS }
}

const INDEX_BATCH: usize = 16;
const INDEX_GAP: Duration = Duration::from_millis(200);

/// The vehicle streams PARAM_REQUEST_LIST answers as fast as the link takes them; a pause this
/// long means the stream is over and the gaps are asked for by index.
const LIST_QUIET: Duration = Duration::from_millis(1000);
/// More gaps than this after the stream goes quiet: ask for the whole list again.
const LIST_AGAIN_ABOVE: usize = 100;

/// Without the parameter file, the way Mission Planner does it: one PARAM_REQUEST_LIST, the
/// vehicle streams the whole set, then whatever was lost is read by index.
fn fill_missing_params(
    conn: &dyn MavConnection<MavMessage>,
    st: &mut LinkState,
    now: Instant,
    streams_ok: bool,
) {
    if st.sample.heartbeat_at <= 0.0 || !streams_ok {
        return;
    }
    // The file comes first; a log download keeps the link and the file waits.
    if !st.params_file_tried && st.active_log_download.is_none() {
        return;
    }
    let full = st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize;
    if full {
        return;
    }
    let Some(list_at) = st.params_list_at else {
        log::info!("params: PARAM_REQUEST_LIST, {} of {} known", st.sample.param_indices.len(), st.sample.param_count);
        request_param_list(conn, st);
        st.params_list_at = Some(now);
        st.params_fill_at = now;
        return;
    };
    // Live-screen names next to the stream, so those pages fill before it reaches them.
    if st.params_priority_tries < 8 && now.duration_since(st.params_fill_at) >= Duration::from_millis(400) {
        st.params_fill_at = now;
        let names: Vec<&str> = priority_params(&st.sample.frame)
            .iter()
            .copied()
            .filter(|name| !st.sample.params.contains_key(*name))
            .take(4)
            .collect();
        if names.is_empty() {
            st.params_priority_tries = 8;
        } else {
            for name in names {
                request_param_read(conn, st, name);
            }
            st.params_priority_tries = st.params_priority_tries.saturating_add(1);
        }
        return;
    }
    let heard = st.params_heard_at.max(list_at);
    if now.duration_since(heard) < LIST_QUIET {
        return;
    }
    if st.sample.param_count == 0 {
        // The list request or its first answers were lost: ask again.
        if now.duration_since(list_at) >= Duration::from_secs(2) {
            request_param_list(conn, st);
            st.params_list_at = Some(now);
        }
        return;
    }
    if now.duration_since(st.params_fill_at) < INDEX_GAP {
        return;
    }
    st.params_fill_at = now;
    let total = st.sample.param_count as usize;
    let missing_n = total.saturating_sub(st.sample.param_indices.len());
    // A stream cut short (the link dropped out for a while) is cheaper to run again than
    // to read hundreds of values one by one over a narrow uplink.
    if missing_n > LIST_AGAIN_ABOVE && st.params_list_tries < 3 {
        st.params_list_tries += 1;
        request_param_list(conn, st);
        st.params_list_at = Some(now);
        return;
    }
    let missing: Vec<u16> = (0..st.sample.param_count)
        .filter(|index| !st.sample.param_indices.contains(index))
        .take(INDEX_BATCH)
        .collect();
    for index in missing {
        request_param_index(conn, st, index);
    }
}

fn remember_vehicle_params(st: &mut LinkState) {
    if st.sample.params.is_empty() {
        return;
    }
    let now = wall_time();
    let full = st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize;
    let just_full = full && !st.params_cache_full;
    if !just_full && now - st.params_cached_at < 2.0 {
        return;
    }
    let replace = just_full;
    if crate::db::remember_params(&st.sample.frame, &st.sample.board_name, &st.sample.boot_uid, &st.sample.params, replace).is_ok() {
        st.params_cached_at = now;
        if full {
            st.params_cache_full = true;
        }
    }
}

fn wall_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

enum Drain {
    None,
    Reconnect,
    Stop,
}

fn drain_cmds(
    cmds: &Mutex<Receiver<Cmd>>,
    url: &Mutex<String>,
    conn: Option<&dyn MavConnection<MavMessage>>,
    st: &mut LinkState,
    on_sample: &OnSample,
    latest: &Arc<Mutex<Sample>>,
    sitl: &Arc<SitlCtl>,
) -> Drain {
    if let Some(u) = sitl.take_connect() {
        let mut g = url.lock().unwrap();
        // Cygwin SITL dies when its only TCP client disconnects. The link is
        // often already retrying this port, so a second connect to the same
        // URL would drop the live socket and kill the sim.
        if conn.is_some() && *g == u {
            return Drain::None;
        }
        *g = u;
        return Drain::Reconnect;
    }
    let rx = cmds.lock().unwrap();
    loop {
        match rx.try_recv() {
            Ok(Cmd::Connect { url: u }) => {
                let n = normalize_link(&u);
                let mut g = url.lock().unwrap();
                *g = n;
                return Drain::Reconnect;
            }
            Ok(Cmd::Disconnect) => {
                let mut g = url.lock().unwrap();
                if g.is_empty() {
                    continue;
                }
                g.clear();
                return Drain::Reconnect;
            }
            Ok(Cmd::SitlStart {
                vehicle,
                wipe,
                home,
                speedup,
                engine,
                model,
                options,
                model_json,
            }) => {
                sitl.start(
                    SitlOpts {
                        vehicle,
                        wipe,
                        home,
                        speedup,
                        engine,
                        model,
                        options,
                        model_json,
                    },
                    Arc::clone(latest),
                );
                sitl.write_into(&mut st.sample);
                emit_sample(on_sample, latest, st, sitl);
            }
            Ok(Cmd::RebootBootloader) => {
                if let Some(conn) = conn {
                    reboot_to_bootloader(conn, st);
                }
                // USB telemetry and the uploader cannot share the port. Drop it
                // and leave the address in place; the outer loop waits until the
                // flash lock is gone, then connects again.
                if serial_url(&url.lock().map(|g| g.clone()).unwrap_or_default()) {
                    st.sample.ok = false;
                    st.sample.detail = "USB зайнятий прошивкою".into();
                    emit_sample(on_sample, latest, st, sitl);
                    give_up_serial(url);
                    return Drain::Reconnect;
                }
            }
            Ok(Cmd::SitlStop) => {
                sitl.stop();
                sitl.write_into(&mut st.sample);
                emit_sample(on_sample, latest, st, sitl);
                let mut g = url.lock().unwrap();
                g.clear();
                return Drain::Reconnect;
            }
            Ok(cmd) => {
                if let Some(conn) = conn {
                    apply_cmd(conn, st, cmd, on_sample, latest, sitl);
                } else {
                    match cmd {
                        Cmd::ParamsRestore { reply, .. } => {
                            let _ = reply.send(Err("Restore requires a fresh disarmed connection".into()));
                        }
                        Cmd::Mission { reply, .. } => {
                            let _ = reply.send("No link".into());
                        }
                        Cmd::MissionRead { reply } => {
                            let _ = reply.send(Err("No link".into()));
                        }
                        _ => {}
                    }
                }
            }
            Err(TryRecvError::Empty) => return Drain::None,
            Err(TryRecvError::Disconnected) => return Drain::Stop,
        }
    }
}

pub fn run_loop(
    on_sample: OnSample,
    cmds: Receiver<Cmd>,
    latest: Arc<Mutex<Sample>>,
    url: Arc<Mutex<String>>,
    sitl: Arc<SitlCtl>,
) {
    let cmds = Mutex::new(cmds);
    sitl.adopt(Arc::clone(&latest));
    loop {
        let mut st = LinkState::new();
        let target = url.lock().map(|g| g.clone()).unwrap_or_default();
        if target.is_empty() {
            st.sample.ok = false;
            st.sample.detail = "відключено".into();
            emit_sample(&on_sample, &latest, &st, &sitl);
            loop {
                match drain_cmds(&cmds, &url, None, &mut st, &on_sample, &latest, &sitl) {
                    Drain::None => std::thread::sleep(Duration::from_millis(50)),
                    Drain::Reconnect => break,
                    Drain::Stop => return,
                }
            }
            continue;
        }
        if serial_url(&target) && crate::firmware_native::flash_in_progress() {
            st.sample.ok = false;
            st.sample.detail = "USB зайнятий прошивкою".into();
            emit_sample(&on_sample, &latest, &st, &sitl);
            let mut user_left = false;
            loop {
                match drain_cmds(&cmds, &url, None, &mut st, &on_sample, &latest, &sitl) {
                    Drain::None => std::thread::sleep(Duration::from_millis(50)),
                    Drain::Reconnect => {
                        user_left = true;
                        break;
                    }
                    Drain::Stop => return,
                }
                if !crate::firmware_native::flash_in_progress() {
                    break;
                }
            }
            if !user_left {
                give_up_serial(&url);
            }
            continue;
        }
        st.sample.ok = false;
        st.sample.detail = format!("чекаємо HEARTBEAT ({target})");
        emit_sample(&on_sample, &latest, &st, &sitl);
        let conn = match open_link(&target) {
            Ok((c, actual)) => {
                if actual != target {
                    if let Ok(mut g) = url.lock() {
                        *g = actual.clone();
                    }
                }
                if is_udp(&actual) {
                    st.sample.ok = false;
                    st.sample.detail = format!("чекаємо HEARTBEAT ({actual})");
                } else {
                    st.sample.detail = actual;
                    st.sample.rx = "heartbeat".into();
                    st.sample.ok = true;
                }
                Some(c)
            }
            Err(OpenErr::NoHeartbeat) => {
                st.sample.ok = false;
                st.sample.detail = format!("немає HEARTBEAT ({target})");
                None
            }
            Err(OpenErr::AddrInUse) => {
                st.sample.ok = false;
                st.sample.detail = format!("порт зайнятий ({target})");
                None
            }
            Err(OpenErr::Connect) => {
                st.sample.ok = false;
                st.sample.detail = format!("немає MAVLink ({target})");
                None
            }
        };
        let Some(conn) = conn else {
            // After our own reboot the port may be gone for a few seconds (USB
            // re-enumerates). Keep the address and retry instead of giving up.
            let back_soon = rebooting();
            if back_soon {
                reboot_gap();
                st.sample.detail = "ребут…".into();
            }
            emit_sample(&on_sample, &latest, &st, &sitl);
            if serial_url(&target) && !back_soon {
                give_up_serial(&url);
                continue;
            }
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                match drain_cmds(&cmds, &url, None, &mut st, &on_sample, &latest, &sitl) {
                    Drain::None => std::thread::sleep(Duration::from_millis(50)),
                    Drain::Reconnect => break,
                    Drain::Stop => return,
                }
            }
            continue;
        };

        // UDP has no learned peer until a heartbeat arrives. Initial broadcast
        // parameter requests used to be lost, leaving an almost empty cache.
        let mut requested_initial = false;
        let mut stream_followup = false;
        let mut first_hb_at: Option<Instant> = None;

        let mut last_rc = Instant::now() - Duration::from_millis(50);
        let mut last_stream = Instant::now();
        let mut last_hb = Instant::now();
        let mut last_emit = Instant::now() - Duration::from_millis(40);
        let mut att_n = 0u32;
        let mut att_t0 = Instant::now();
        let mut last_att: Option<Instant> = None;
        // The one AUTOPILOT_VERSION request with the stream set-up can be lost (a busy serial link at connect).
        let mut version_asked = Instant::now();
        let mut version_asks = 0u32;
        // The boot banner names the board (AUTOPILOT_VERSION.uid2 has its UID, not its name).
        // ArduPilot sends it at boot; a link made later asks for it.
        let mut banner_asked = Instant::now();
        let mut banner_asks = 0u32;
        let mut log_quiet = false;
        let mut intervals = IntervalQueue::default();
        let mut watch = StreamWatch::default();
        let mut last_tick = Instant::now();
        let mut restore_again = false;
        let mut log_rates_at = Instant::now();

        loop {
            match drain_cmds(
                &cmds,
                &url,
                Some(&*conn),
                &mut st,
                &on_sample,
                &latest,
                &sitl,
            ) {
                Drain::None => {}
                Drain::Reconnect => break,
                Drain::Stop => {
                    crate::tlog::end();
                    return;
                }
            }

            let now = Instant::now();
            // A blocking exchange (file transfer, mission upload) held the loop: messages that
            // came meanwhile were not read, so that gap is not silence of the streams.
            if now.duration_since(last_tick) > Duration::from_secs(1) && watch.since.is_some() {
                watch.start(now);
            }
            last_tick = now;
            st.sample.t = wall_time();
            // Radios and UDP keep the socket through a reboot; the heartbeat just stops.
            if st.sample.heartbeat_at > 0.0 && st.sample.t - st.sample.heartbeat_at > 1.5 {
                reboot_gap();
            }
            st.sample.cmd = stick_deg(&st, "roll", axis_pwm(&st, false));
            st.sample.pitch_cmd = stick_deg(&st, "pitch", axis_pwm(&st, true));
            // Same ±ANGLE_MAX throw as roll. Upper yaw plot adds this to heading
            // so the grey line sits on actual at rest and peels off with the stick.
            st.sample.yaw_cmd = stick_deg(&st, "yaw", yaw_pwm(&st));
            st.sample.thr_cmd = thr_pct(&st);
            apply_d_targets(&mut st);
            if now.duration_since(att_t0) >= Duration::from_secs(1) {
                st.sample.att_hz = att_n;
                att_n = 0;
                att_t0 = now;
            }
            // While a log downloads ATTITUDE is held at 1 Hz on purpose, so a 0 Hz second is not
            // a lost stream; asking for 50 Hz here would undo the quiet rates and crowd the log out.
            if st.sample.heartbeat_at > 0.0
                && !log_quiet
                && now.duration_since(last_stream) > Duration::from_secs(3)
                && st.sample.att_hz == 0
            {
                request_attitude_stream(&*conn, &st);
                last_stream = now;
            }
            // Log bytes can crowd ATTITUDE off a slow serial link. That is not a dead port.
            if st.active_log_download.is_some() {
                last_att = Some(now);
            }
            if std::mem::take(&mut st.after_quiet) {
                last_att = Some(now);
                log_rates_at = now;
                intervals.replace(restore_interval_cmds());
                watch.start(now);
                restore_again = true;
            }
            // The board booted again but the link stayed (radio, UDP): ATTITUDE may come back
            // from its saved MAVn_EXTRA1 rate while every interval this app set is gone.
            if std::mem::take(&mut st.new_boot) && stream_followup && !log_quiet {
                log::info!("streams: board booted again, sending the intervals again");
                log_rates_at = now;
                intervals.replace(reboot_interval_cmds());
                watch.start(now);
                restore_again = true;
            }
            // Its parameters, modes and rates are the old vehicle's: start the session again.
            if std::mem::take(&mut st.other_vehicle) {
                log::info!("link: another vehicle type answers, connecting again");
                st.sample.ok = false;
                emit_sample(&on_sample, &latest, &st, &sitl);
                break;
            }
            let att_gone = if st.active_log_download.is_some() {
                false
            } else if let Some(t) = last_att {
                now.duration_since(t) > Duration::from_secs(12)
            } else if let Some(hb) = first_hb_at {
                now.duration_since(hb) > Duration::from_secs(20)
            } else {
                false
            };
            if att_gone {
                st.sample.ok = false;
                let serial = url.lock().ok().is_some_and(|g| serial_url(&g));
                st.sample.detail = if serial {
                    "немає ATTITUDE".into()
                } else {
                    "немає ATTITUDE, reconnect".into()
                };
                emit_sample(&on_sample, &latest, &st, &sitl);
                if serial && !rebooting() {
                    give_up_serial(&url);
                }
                break;
            }
            if now.duration_since(last_rc) > Duration::from_millis(50) {
                expire_virtual_sticks(&*conn, &mut st);
                send_rc(&*conn, &st);
                last_rc = now;
            }
            if now.duration_since(last_hb) > Duration::from_secs(1) {
                send_msg(&*conn, &gcs_heartbeat());
                last_hb = now;
            }
            drive_log_download(&*conn, &mut st);
            // A full log gets the link to itself; a header peek is too short to bother.
            let log_wants_quiet = st.active_log_download.as_ref().is_some_and(|a| a.peek_head == 0);
            // Commands can be lost on a radio: the quiet rates go again every 5 s, the live
            // rates once more 3 s after the log.
            if log_wants_quiet != log_quiet {
                log_quiet = log_wants_quiet;
                log_rates_at = now;
                if log_quiet {
                    intervals.replace(quiet_interval_cmds());
                    watch.pause();
                } else {
                    intervals.replace(restore_interval_cmds());
                    watch.start(now);
                    restore_again = true;
                }
            } else if log_quiet && now.duration_since(log_rates_at) > Duration::from_secs(5) {
                log_rates_at = now;
                intervals.replace(quiet_interval_cmds());
            } else if restore_again && now.duration_since(log_rates_at) > Duration::from_secs(3) {
                restore_again = false;
                intervals.replace(restore_interval_cmds());
                watch.start(now);
            }
            // Only on a link that is otherwise healthy and idle: ATTITUDE flowing, no set or log
            // in progress. A starved link gets no extra commands.
            let att_fresh = last_att.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1));
            if stream_followup
                && att_fresh
                && !log_quiet
                && !restore_again
                && st.active_log_download.is_none()
                && !rebooting()
                && intervals.is_empty()
            {
                for cmd in watch.due(now) {
                    intervals.push(cmd);
                }
            }
            intervals.drive(&*conn, &st, now);
            // Without it the board has no id, so the header shows no name or note. Ask again every 3 s, up to 10 times.
            if stream_followup
                && version_asks < 10
                && !st.sample.telemetry.contains_key("AUTOPILOT_VERSION")
                && now.duration_since(version_asked) > Duration::from_secs(3)
            {
                request_autopilot_version(&*conn, &st);
                version_asked = now;
                version_asks += 1;
            }
            // AVAILABLE_MODES: the vehicle's own mode list. Index 1 first, five times 3 s apart: firmware before 4.6
            // does not answer, and the mode menu keeps the app's list. Then each missing index, 50 ms apart,
            // up to three rounds of the list.
            if stream_followup {
                let (gap, cap) = if st.modes_total == 0 {
                    (Duration::from_secs(3), MODES_FIRST_TRIES)
                } else {
                    (Duration::from_millis(50), MODES_FIRST_TRIES + 3 * st.modes_total as u16)
                };
                if st.modes_asks < cap && st.modes_asked.is_none_or(|at| now.duration_since(at) > gap) {
                    if let Some(index) = next_mode_index(&st) {
                        request_available_mode(&*conn, &st, index);
                        st.modes_cursor = index;
                        st.modes_asked = Some(now);
                        st.modes_asks += 1;
                    }
                }
            }
            if stream_followup
                && banner_asks < 10
                && (st.sample.boot_uid.is_empty() || st.sample.board_name.is_empty())
                && !sitl_link(&st)
                && now.duration_since(banner_asked) > Duration::from_secs(if banner_asks == 0 { 0 } else { 3 })
            {
                request_banner(&*conn, &st);
                banner_asked = now;
                banner_asks += 1;
            }
            if requested_initial {
                note_param_identity(&mut st);
                let streams_ok = last_att
                    .map(|t| now.duration_since(t) < Duration::from_millis(800))
                    .unwrap_or(false);
                // ATTITUDE flows first; then the whole set in one file. Telemetry, the heartbeat
                // and stick overrides keep going while it arrives.
                let full = st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize;
                // With the FTP bit seen the file starts at once; otherwise AUTOPILOT_VERSION gets
                // a short wait. A cleared bit is not trusted: some links clear it and still carry
                // file transfer, so the short probe decides.
                let version_wait = first_hb_at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(2));
                // The first request is sometimes lost while the streams start; the list then
                // runs, and the file is tried again while most of the set is still missing.
                let missing = (st.sample.param_count as usize).saturating_sub(st.sample.param_indices.len());
                let retry_due = st.params_file_tried
                    && st.params_file_retry_at.is_some_and(|at| now >= at)
                    && (st.sample.param_count == 0 || missing * 10 > st.sample.param_count as usize * 3);
                if streams_ok
                    && (!st.params_file_tried || retry_due)
                    && !full
                    && st.active_log_download.is_none()
                    && (st.ftp_capable == Some(true) || !version_wait)
                {
                    if st.params_file_tried {
                        st.params_file_retries += 1;
                    }
                    st.params_file_tried = true;
                    st.params_file_retry_at = None;
                    log::info!("params: file transfer, ftp={:?}", st.ftp_capable);
                    let started = Instant::now();
                    st.sample.param_file = match download_param_file(&*conn, &mut st, &on_sample, &latest, &sitl, PARAM_FILE_BUDGET) {
                        Ok((n, singles)) => {
                            let total = st.sample.param_count;
                            let got = if n < total as usize { format!("{n} of {total}") } else { n.to_string() };
                            let again = if singles > 0 { format!(", {singles} pieces read again") } else { String::new() };
                            format!("{got} in {} ms{again}", started.elapsed().as_millis())
                        }
                        Err(why) => {
                            // Only an unanswered start is worth another try; a refusal is final.
                            if why == FTP_SILENT && st.params_file_retries < PARAM_FILE_RETRIES {
                                st.params_file_retry_at = Some(Instant::now() + PARAM_FILE_RETRY_GAP);
                            }
                            why
                        }
                    };
                    last_att = Some(Instant::now());
                    last_hb = Instant::now();
                    watch.start(Instant::now());
                    emit_sample(&on_sample, &latest, &st, &sitl);
                    last_emit = Instant::now();
                }
                fill_missing_params(&*conn, &mut st, now, streams_ok);
            }

            match conn.recv() {
                Ok((hdr, msg)) => {
                    let is_att = matches!(msg, MavMessage::ATTITUDE(_));
                    watch.seen(mavlink::Message::message_id(&msg), Instant::now());
                    handle_msg(&mut st, &hdr, msg);
                    reboot_heartbeat(st.sample.heartbeat_at);
                    if st.new_boot {
                        reboot_clock();
                    }
                    if !requested_initial && st.sample.heartbeat_at > 0.0 {
                        request_attitude_stream(&*conn, &st);
                        requested_initial = true;
                        first_hb_at = Some(Instant::now());
                    }
                    if st.sample.ok && st.sample.detail.starts_with("чекаємо HEARTBEAT") {
                        st.sample.detail = target.clone();
                    }
                    if is_att {
                        att_n += 1;
                        last_att = Some(Instant::now());
                        if !stream_followup {
                            // This ATTITUDE may also be the one that saw a new boot; the full set goes now anyway.
                            st.new_boot = false;
                            watch.start(Instant::now());
                            request_streams(&*conn, &st);
                            apply_stream_rates(&*conn, &st);
                            request_diagnostics(&*conn, &st);
                            stream_followup = true;
                        }
                    }
                }
                Err(mavlink::error::MessageReadError::Io(err))
                    if crate::udp::no_data_yet(&err) => {}
                Err(_) => {
                    reboot_gap();
                    st.sample.ok = false;
                    st.sample.detail = if rebooting() { "ребут…".into() } else { "лінк обірвався".into() };
                    emit_sample(&on_sample, &latest, &st, &sitl);
                    break;
                }
            }

            if now.duration_since(last_emit) >= Duration::from_millis(40) {
                emit_sample(&on_sample, &latest, &st, &sitl);
                last_emit = now;
            }
        }
        crate::tlog::end();
    }
}
