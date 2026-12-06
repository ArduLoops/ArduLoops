// MAVLink file transfer (FTP): the client every file job uses. Lua scripts, the parameter file and
// the file browser build on it.

const OP_TERMINATE: u8 = 1;
const OP_RESET: u8 = 2;
const OP_LIST: u8 = 3;
const OP_OPEN_RO: u8 = 4;
const OP_READ: u8 = 5;
const OP_CREATE: u8 = 6;
const OP_WRITE: u8 = 7;
const OP_REMOVE: u8 = 8;
const OP_MKDIR: u8 = 9;
const OP_ACK: u8 = 128;
const OP_NAK: u8 = 129;
const OP_BURST_READ: u8 = 15;
const ERR_EOF: u8 = 6;
const ERR_FAIL_ERRNO: u8 = 2;
const ERR_NOT_FOUND: u8 = 10;
const DATA_MAX: usize = 239;
const FTP_SILENT: &str = "The vehicle did not answer file transfer";

struct DirEntry {
    kind: char,
    name: String,
    bytes: u64,
}

fn parse_dir_entries(buf: &[u8]) -> Vec<DirEntry> {
    let mut out = Vec::new();
    for raw in buf.split(|b| *b == 0) {
        if raw.is_empty() {
            continue;
        }
        let kind = raw[0] as char;
        let text = String::from_utf8_lossy(&raw[1..]);
        let mut parts = text.split('\t');
        let name = parts.next().unwrap_or("").trim().to_string();
        let bytes = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        if name.is_empty() {
            continue;
        }
        out.push(DirEntry { kind, name, bytes });
    }
    out
}

fn nak_text(code: u8) -> String {
    match code {
        5 => "File transfer is busy".into(),
        7 => "This vehicle has no file transfer".into(),
        ERR_NOT_FOUND => "File was not found".into(),
        _ => format!("File transfer refused ({code})"),
    }
}

struct Reply {
    opcode: u8,
    data: Vec<u8>,
}

struct Ftp<'a> {
    conn: &'a dyn MavConnection<MavMessage>,
    st: &'a mut LinkState,
    on_sample: &'a OnSample,
    latest: &'a std::sync::Mutex<Sample>,
    sitl: &'a SitlCtl,
    seq: u16,
    session: u8,
    last_emit: Instant,
    /// Keep the link alive while waiting: every message is read as the main loop would, and
    /// the heartbeat and stick overrides keep going. Script transfers leave this off.
    live: bool,
    /// ATTITUDE messages in the current second while live, for `att_hz` as the main loop counts it.
    atts: u32,
    atts_from: Instant,
    last_hb: Instant,
    last_rc: Instant,
    /// No reply is waited for past this.
    until: Option<Instant>,
}

fn next_session() -> u8 {
    static SESSION: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
    loop {
        let id = SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

impl<'a> Ftp<'a> {
    fn new(
        conn: &'a dyn MavConnection<MavMessage>,
        st: &'a mut LinkState,
        on_sample: &'a OnSample,
        latest: &'a std::sync::Mutex<Sample>,
        sitl: &'a SitlCtl,
        live: bool,
        until: Option<Instant>,
    ) -> Self {
        Ftp {
            conn,
            st,
            on_sample,
            latest,
            sitl,
            seq: 1,
            session: next_session(),
            last_emit: Instant::now(),
            live,
            atts: 0,
            atts_from: Instant::now(),
            last_hb: Instant::now(),
            last_rc: Instant::now(),
            until,
        }
    }

    fn exchange(&mut self, opcode: u8, data: &[u8], offset: u32, size: u8) -> Result<Reply, String> {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let mut payload = [0u8; 251];
        payload[0..2].copy_from_slice(&seq.to_le_bytes());
        payload[2] = self.session;
        payload[3] = opcode;
        payload[4] = size;
        payload[8..12].copy_from_slice(&offset.to_le_bytes());
        let n = data.len().min(DATA_MAX);
        payload[12..12 + n].copy_from_slice(&data[..n]);
        send_msg(
            self.conn,
            &MavMessage::FILE_TRANSFER_PROTOCOL(mavlink::dialects::ardupilotmega::FILE_TRANSFER_PROTOCOL_DATA {
                target_network: 0,
                target_system: self.st.target_system,
                target_component: self.st.target_component,
                payload,
            }),
        );
        // A busy radio link delays replies, so the parameter download waits longer, but never
        // past its own time budget.
        let mut deadline = Instant::now() + Duration::from_millis(if self.live { 5000 } else { 2500 });
        if let Some(until) = self.until {
            deadline = deadline.min(until);
        }
        while Instant::now() < deadline {
            if let Some(payload) = self.next_payload()? {
                let got = u16::from_le_bytes([payload[0], payload[1]]);
                // A late reply from a burst can carry this sequence number too; the reply also
                // names the request it answers.
                if got == seq.wrapping_add(1) && payload[5] == opcode {
                    let size = payload[4] as usize;
                    return Ok(Reply {
                        opcode: payload[3],
                        data: payload[12..12 + size.min(DATA_MAX)].to_vec(),
                    });
                }
            }
        }
        Err(FTP_SILENT.into())
    }

    /// One message off the link: a file-transfer payload for this session, or `None`.
    fn next_payload(&mut self) -> Result<Option<[u8; 251]>, String> {
        match self.conn.recv() {
            Ok((hdr, msg)) => {
                let ftp = match &msg {
                    MavMessage::FILE_TRANSFER_PROTOCOL(v) => Some(v.payload),
                    _ => None,
                };
                // High-rate telemetry must not be decoded here. That copy
                // falls behind the socket, and the file-transfer reply
                // stays stuck behind it until this wait gives up.
                if self.live {
                    if matches!(msg, MavMessage::ATTITUDE(_)) {
                        self.atts += 1;
                    }
                    if !matches!(msg, MavMessage::FILE_TRANSFER_PROTOCOL(_)) {
                        handle_msg(self.st, &hdr, msg);
                    }
                } else if matches!(
                    &msg,
                    MavMessage::STATUSTEXT(_) | MavMessage::HEARTBEAT(_) | MavMessage::COMMAND_ACK(_)
                ) {
                    handle_msg(self.st, &hdr, msg);
                }
                if self.live {
                    if self.atts_from.elapsed() >= Duration::from_secs(1) {
                        self.st.sample.att_hz = self.atts;
                        self.atts = 0;
                        self.atts_from = Instant::now();
                    }
                    if self.last_rc.elapsed() >= Duration::from_millis(50) {
                        expire_virtual_sticks(self.conn, self.st);
                        send_rc(self.conn, self.st);
                        self.last_rc = Instant::now();
                    }
                    if self.last_hb.elapsed() >= Duration::from_secs(1) {
                        send_msg(self.conn, &gcs_heartbeat());
                        self.last_hb = Instant::now();
                    }
                }
                let every = Duration::from_millis(if self.live { 40 } else { 200 });
                if self.last_emit.elapsed() >= every {
                    emit_sample(self.on_sample, self.latest, self.st, self.sitl);
                    self.last_emit = Instant::now();
                }
                Ok(ftp.filter(|payload| payload[2] == self.session))
            }
            Err(mavlink::error::MessageReadError::Io(err))
                if err.kind() == std::io::ErrorKind::TimedOut || err.kind() == std::io::ErrorKind::WouldBlock =>
            {
                Ok(None)
            }
            Err(_) => Err("Connection lost during file transfer".into()),
        }
    }

    fn reset(&mut self) -> Result<(), String> {
        let reply = self.exchange(OP_RESET, &[], 0, 0)?;
        if reply.opcode == OP_NAK {
            return Err(nak_text(reply.data.first().copied().unwrap_or(0)));
        }
        Ok(())
    }

    fn list_page(&mut self, path: &str, offset: u32) -> Result<Vec<DirEntry>, ListEnd> {
        let reply = self
            .exchange(OP_LIST, path.as_bytes(), offset, path.len() as u8)
            .map_err(ListEnd::Fail)?;
        if reply.opcode == OP_NAK {
            let code = reply.data.first().copied().unwrap_or(0);
            return Err(match code {
                ERR_EOF => ListEnd::Eof,
                ERR_FAIL_ERRNO | ERR_NOT_FOUND => ListEnd::Missing,
                _ => ListEnd::Fail(nak_text(code)),
            });
        }
        if reply.opcode != OP_ACK {
            return Err(ListEnd::Fail("File transfer refused".into()));
        }
        Ok(parse_dir_entries(&reply.data))
    }

    fn read_file(&mut self, path: &str, max: usize) -> Result<Vec<u8>, String> {
        let outcome = self.read_open(path, max);
        let _ = self.exchange(OP_TERMINATE, &[], 0, 0);
        outcome
    }

    fn read_open(&mut self, path: &str, max: usize) -> Result<Vec<u8>, String> {
        let open = self.exchange(OP_OPEN_RO, path.as_bytes(), 0, path.len() as u8)?;
        if open.opcode == OP_NAK {
            return Err(nak_text(open.data.first().copied().unwrap_or(0)));
        }
        let total = if open.data.len() >= 4 {
            u32::from_le_bytes([open.data[0], open.data[1], open.data[2], open.data[3]]) as usize
        } else {
            0
        };
        if total > max {
            return Err(format!("File is larger than {} KB", max / 1024));
        }
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            let want = (total - out.len()).min(DATA_MAX) as u8;
            let page = self.exchange(OP_READ, &[], out.len() as u32, want)?;
            if page.opcode == OP_NAK {
                let code = page.data.first().copied().unwrap_or(0);
                if code == ERR_EOF {
                    break;
                }
                return Err(nak_text(code));
            }
            if page.data.is_empty() {
                break;
            }
            out.extend_from_slice(&page.data);
        }
        Ok(out)
    }

    fn write_file(&mut self, path: &str, body: &[u8]) -> Result<(), String> {
        let outcome = self.write_open(path, body);
        let _ = self.exchange(OP_TERMINATE, &[], 0, 0);
        outcome
    }

    fn write_open(&mut self, path: &str, body: &[u8]) -> Result<(), String> {
        let created = self.exchange(OP_CREATE, path.as_bytes(), 0, path.len() as u8)?;
        if created.opcode == OP_NAK {
            return Err(nak_text(created.data.first().copied().unwrap_or(0)));
        }
        let mut offset = 0usize;
        while offset < body.len() {
            let n = (body.len() - offset).min(DATA_MAX);
            let page = self.exchange(OP_WRITE, &body[offset..offset + n], offset as u32, n as u8)?;
            if page.opcode == OP_NAK {
                return Err(nak_text(page.data.first().copied().unwrap_or(0)));
            }
            offset += n;
        }
        Ok(())
    }

    fn remove_file(&mut self, path: &str) -> Result<(), String> {
        let reply = self.exchange(OP_REMOVE, path.as_bytes(), 0, path.len() as u8)?;
        if reply.opcode == OP_NAK {
            return Err(nak_text(reply.data.first().copied().unwrap_or(0)));
        }
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        let reply = self.exchange(OP_MKDIR, path.as_bytes(), 0, path.len() as u8)?;
        if reply.opcode == OP_NAK {
            let code = reply.data.first().copied().unwrap_or(0);
            if code != ERR_FAIL_ERRNO {
                return Err(nak_text(code));
            }
        }
        Ok(())
    }
}

/// What a burst left: the pieces by offset, and where the file ends when the vehicle said so.
#[derive(Default)]
struct Burst {
    pieces: std::collections::BTreeMap<u32, Vec<u8>>,
    eof: Option<u32>,
    /// Parameters already stored while the file was still arriving.
    applied: usize,
    shown_at: Option<Instant>,
}

impl Burst {
    /// The first offset with no data yet, from the start.
    fn first_gap(&self) -> u32 {
        let mut at = 0u32;
        for (offset, data) in &self.pieces {
            if *offset > at {
                break;
            }
            at = at.max(offset + data.len() as u32);
        }
        at
    }

    /// The file from the start up to the first gap. Pieces may overlap when a burst restarts.
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (offset, data) in &self.pieces {
            let (offset, done) = (*offset as usize, out.len());
            if offset <= done && offset + data.len() > done {
                out.extend_from_slice(&data[done - offset..]);
            }
        }
        out
    }
}

impl<'a> Ftp<'a> {
    /// Reads a file of unknown length to its end. The size from open is only an estimate for
    /// `param.pck`. The vehicle streams it in one burst; pieces lost on the way are read one by
    /// one. Every read asks for the same size, because `param.pck` pads values to that size.
    /// Returns the file, how many pieces needed a single read, and, for `param.pck`, how many values are stored.
    fn read_to_end(&mut self, path: &str, deadline: Instant, max: usize) -> Result<(Vec<u8>, usize, usize), String> {
        let open = self.exchange(OP_OPEN_RO, path.as_bytes(), 0, path.len() as u8)?;
        if open.opcode == OP_NAK {
            return Err(nak_text(open.data.first().copied().unwrap_or(0)));
        }
        let mut file = Burst::default();
        // A burst stops after 2000 packets or when the link goes quiet; the next one starts at
        // the first gap. Two that bring nothing new hand over to single reads.
        let mut idle_bursts = 0;
        while file.eof.is_none() && idle_bursts < 2 && Instant::now() < deadline {
            let before = file.pieces.len();
            if !self.burst(path, &mut file, deadline)? {
                break;
            }
            idle_bursts = if file.pieces.len() == before { idle_bursts + 1 } else { 0 };
        }
        let mut singles = 0;
        loop {
            // Out of time: keep what arrived whole; the by-index path reads the rest.
            if Instant::now() > deadline {
                break;
            }
            let at = file.first_gap();
            if file.eof.is_some_and(|end| at >= end) {
                break;
            }
            if at as usize > max {
                return Err(format!("File is larger than {} KB", max / 1024));
            }
            // One lost packet is asked for again, not the whole file.
            singles += 1;
            let mut page = None;
            for _ in 0..3 {
                if let Ok(reply) = self.exchange(OP_READ, &[], at, DATA_MAX as u8) {
                    page = Some(reply);
                    break;
                }
            }
            let Some(page) = page else {
                break;
            };
            if page.opcode == OP_NAK {
                let code = page.data.first().copied().unwrap_or(0);
                if code != ERR_EOF {
                    return Err(nak_text(code));
                }
                file.eof = Some(at);
                break;
            }
            if page.data.is_empty() {
                file.eof = Some(at);
                break;
            }
            file.pieces.insert(at, page.data);
            if path == PARAM_FILE {
                self.show_progress(&mut file);
            }
        }
        Ok((file.bytes(), singles, file.applied))
    }

    /// One burst read from the first gap: the vehicle sends packet after packet until the end
    /// of the file or 2000 packets, without a request for each. False when the vehicle refuses
    /// bursts, so single reads do the rest.
    fn burst(&mut self, path: &str, file: &mut Burst, deadline: Instant) -> Result<bool, String> {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let mut payload = [0u8; 251];
        payload[0..2].copy_from_slice(&seq.to_le_bytes());
        payload[2] = self.session;
        payload[3] = OP_BURST_READ;
        payload[4] = DATA_MAX as u8;
        payload[8..12].copy_from_slice(&file.first_gap().to_le_bytes());
        send_msg(
            self.conn,
            &MavMessage::FILE_TRANSFER_PROTOCOL(mavlink::dialects::ardupilotmega::FILE_TRANSFER_PROTOCOL_DATA {
                target_network: 0,
                target_system: self.st.target_system,
                target_component: self.st.target_component,
                payload,
            }),
        );
        let mut refused = false;
        let mut heard = Instant::now();
        let mut last_seq = seq;
        while heard.elapsed() < Duration::from_millis(1000) && Instant::now() < deadline {
            let Some(reply) = self.next_payload()? else {
                continue;
            };
            let got = u16::from_le_bytes([reply[0], reply[1]]);
            // Replies to this burst count up from its request.
            if reply[5] != OP_BURST_READ || got.wrapping_sub(seq) == 0 || got.wrapping_sub(seq) > 2001 {
                continue;
            }
            heard = Instant::now();
            last_seq = if got.wrapping_sub(seq) > last_seq.wrapping_sub(seq) { got } else { last_seq };
            let offset = u32::from_le_bytes([reply[8], reply[9], reply[10], reply[11]]);
            let size = (reply[4] as usize).min(DATA_MAX);
            if reply[3] == OP_NAK {
                if reply[12] == ERR_EOF {
                    file.eof = Some(offset);
                } else {
                    refused = true;
                }
                break;
            }
            if reply[3] == OP_ACK && size > 0 {
                file.pieces.insert(offset, reply[12..12 + size].to_vec());
                if path == PARAM_FILE {
                    self.show_progress(file);
                }
            }
            if reply[6] == 1 {
                break;
            }
        }
        // The vehicle answers a repeated sequence number with its last reply, so the next
        // request must not reuse one from this burst.
        self.seq = last_seq.wrapping_add(1);
        Ok(!refused)
    }
}

enum ListEnd {
    Eof,
    Missing,
    Fail(String),
}

