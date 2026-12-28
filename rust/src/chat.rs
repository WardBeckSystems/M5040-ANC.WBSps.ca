// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040T ANC (ancillary data) chat room: me and five talkers. Each line goes out as SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 ancillary data, and every
//! line is logged.
//!
//! Why: ANC.WBSps.ca#1 asks for a chat room over ANC: me plus 5 talkers, the lines sent as ANC metadata, every line
//! logged, and the ANC written as MXL (Media eXchange Layer) flows ("so in this case there would be ANC being written and created as MXL
//! flows"). Slice 1 was the room over the network; slice 2 adds the MXL flows.
//!
//! Owner decisions (2026-12-14): the five talkers are other people; each seat is set by an ANC address or by a pointer
//! to a flow to read, and shows that person's lines. Every line is typed. A line goes on the wire as ANC metadata
//! (structured fields), not as plain text. A talker types a line and hits Enter, and it goes out over ANC at once;
//! the receiver keeps a time-stamped history, every line with its time and sender, oldest first.
//!
//! A chat line is one ANC packet, DID (Data Identifier) 0x50 / SDID (Secondary Data Identifier) 0x02 (st2110_40::CHAT_SDID; the M5040G's metadata is 50 / 01). Its
//! UDW (User Data Words) is a metadata record (encode / decode): the format byte (1), then fields, each a tag (u8), a length (u8) and
//! the value:
//!
//! | Tag | Field  | Value |
//! |-----|--------|-------|
//! | 1   | SENDER | u32, big-endian: the talker's id, fixed for each Tap (from its address); shown as 8 hexadecimal digits |
//! | 2   | SEQUENCE | u32, big-endian: the line's number; it starts from the clock, one up for each line |
//! | 3   | TIME   | u64, big-endian: when the line was said, UTC (Coordinated Universal Time) milliseconds since 1970 |
//! | 4   | NAME   | UTF-8, at most 32 bytes: the talker's name |
//! | 5   | TEXT   | UTF-8: the line, cut on a character so that the whole UDW stays within 255 bytes |
//!
//! SENDER and SEQUENCE must be there; a reader skips a tag it does not know. A record without TEXT is a presence packet: it
//! carries the sender and the name, once a second, so that each seat shows who talks there before the first line.
//!
//! The room sends to 239.40.<host octet 4>.2:5040 (127.0.0.1 in WBS_DRY_RUN), RTP (Real-time Transport Protocol) payload type 100. A line goes out
//! at once (the next 20 milliseconds turn of the loop), then each 100 milliseconds: 10 times in all (about 1 seconds), so that a lost packet
//! does not lose the line. A receiver drops the repeats by the sender and the sequence. Discovery announces the room
//! over SAP (Session Announcement Protocol; owner "anc-chat"). The send obeys the install profile (profile::refuse_transmit), as the M5040G does.
//!
//! Each seat listens to one talker, set by an address (parse_addr): an ANC address "<group>[:<port>]", a pointer to
//! an MXL data flow on this machine "mxl:<flow id>", this Tap's own room ("@own", a test on one box), or the
//! Discovery key of an ST 2110-40 stream (its SDP (Session Description Protocol) gives the group and port). "/<sender>" after an address keeps only
//! that person's lines (8 hexadecimal digits, the SENDER field). My own address is "<my group>:5040/<my sender>". Each network
//! seat has its own socket; an MXL seat reads its flow's new grains each 100 milliseconds.
//!
//! MXL (when `mxl` is on, the default): each talker's chat ANC is also written as an MXL data flow
//! (urn:x-nmos:format:data, video/smpte291, 100 grains a second, in domain-wbs-anc), one flow for me and one for each
//! network seat: six flows for the full room. A grain is the frame's RFC 8331 payload from its Length field on (the
//! 50 / 02 packets only). The flows' ids are fixed (made from the host and the seat), so a reader finds them again
//! after a restart. A seat that reads an MXL flow is not written again. The writes and reads go through
//! services::mxl_sdk() (apps/mxl-sdk, the SDK's (Software Development Kit) GrainWriter and GrainReader), so this crate does not depend on it.
//! Without libmxl the room works over the network alone and the face shows MXL off. MXL is local shared memory, not
//! a network transmitter: the install profile's refuse_transmit stops the network send only.
//!
//! Each new line (mine and each talker's) goes once into the Tap's log ("anc-chat", "<TC100> NAME: text", the TC100
//! of the line's TIME) and into anc-chat.jsonl beside the log: the whole transcript, with no five-minute cap. The room
//! keeps the last 200 lines in memory for the face. A line is kept 30 days (the owner, 2026-12-25): when the Tap
//! starts, and once a day after, older lines are removed from anc-chat.jsonl and from memory (the panels' histories and
//! their log too). The Tap's log has its own life and is not pruned here.
//!
//! Used by lib.rs (the API (Application Programming Interface), the devices list, the start), store.rs (the settings) and plugin.rs (the parameters).

use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, AncPacket, CHAT_SDID, TEXT_DID};
use wbs_anc_wire::destination::{encode_marked, mark, Mark};
use wbs_anc_wire::{chat_packets, cut, decode, encode, grain_of, grain_packets, TimedRecord, MAXIMUM_NAME_BYTES};
use crate::{lock, receiver, DEFAULT_PORT, FPS, PT, TC_NAME};

/// The Discovery owner name of the room's announcement. Why: Discovery replaces the announcements of one owner as a set.
const OWNER: &str = "anc-chat";
/// The talkers' seats beside mine. Why: the issue asks for me plus 5 talkers.
pub(crate) const SEATS: usize = 5;
/// The lines that the room keeps in memory for the face. The transcript file keeps each typed one for 30 days.
const KEEP: usize = 200;
/// The lines that GET /api/anc gives. Why: the face's transcript shows the last lines only.
const SHOWN: usize = 50;
/// How many times each line goes out, one each TICK (about 1 seconds). Why: a lost packet must not lose the line.
pub(crate) const REPEATS: u8 = 10;
/// The time between two sends of a repeating line (every 10th TC100 frame).
pub(crate) const TICK: Duration = Duration::from_millis(100);
/// The time between two presence packets while no line repeats.
const PRESENCE: Duration = Duration::from_secs(1);
/// How long a line is kept, in seconds: 30 days. Why: the owner's decision on the chat log (issue #1).
const RETENTION_SECONDS: f64 = 30.0 * 86_400.0;
/// How often the old lines are removed. Why: a line stays at most one day past its 30, and the file is read once a day.
const PRUNE_EVERY_SECONDS: f64 = 86_400.0;
/// Held over each write of the transcript. Why: a line added while the file is rewritten must not be lost.
static TRANSCRIPT: Mutex<()> = Mutex::new(());
/// The (sender, sequence) pairs that a seat keeps to drop repeats. Why: a line repeats 10 times; 64 is more than enough.
const SEEN: usize = 64;
/// Set when a line waits to go out at once. Why: the owner: a line goes out over ANC at once when Enter is hit.
static SAY_NOW: AtomicBool = AtomicBool::new(false);
/// The seat source that is this Tap's own room. Why: a test of the room on one box.
pub(crate) const OWN: &str = "@own";
/// The start of a seat source that is an MXL data flow ("mxl:<flow id>"). Why: a seat can listen to an MXL flow.
pub(crate) const MXL: &str = "mxl:";
/// The time between two looks for the MXL data flows on this machine. Why: the seat menu lists them.
const MXL_SCAN: Duration = Duration::from_secs(2);

/// Gives the key of one of the room's MXL flows: "adc40:<host>:me" or "adc40:<host>:seat-<n>" (n = 2 … 6).
/// Why: the SDK makes the flow id from it, the same after each restart.
fn mxl_key(seat: usize) -> String {
    let who = if seat == 0 { "me".to_string() } else { format!("seat-{}", seat + 1) };
    format!("adc40:{}:{who}", wbs_net::host_v4())
}

/// Gives 239.40.<host octet 4>.2: the room's group, beside the M5040G's .1. Why: the two streams must not mix.
pub fn chat_group() -> Ipv4Addr {
    Ipv4Addr::new(239, 40, wbs_net::host_v4().octets()[3], 2)
}

/// Gives the address that the room sends to: the group, or 127.0.0.1 in WBS_DRY_RUN. Why: a test Tap stays off the network.
pub(crate) fn destination() -> Ipv4Addr {
    if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { chat_group() }
}

/// Gives my sender id: a hash of this Tap's address, never 0. Why: the same talker after a restart or a rename.
pub(crate) fn my_sender() -> u32 {
    wbs_sdp::fnv(&format!("adc40-{}", wbs_net::host_v4())).max(1)
}

/// Gives a sender id as the 8 hexadecimal digits of an address. Why: the face, the API and the transcript show it.
pub(crate) fn sender_hexadecimal(sender: u32) -> String {
    format!("{sender:08X}")
}

/// Gives UTC milliseconds since 1970 now. Why: the TIME field of my lines.
fn utc_milliseconds() -> u64 {
    (wbs_common::now_f64() * 1000.0) as u64
}

/// One line of the transcript: when it was said (the sender's TIME) and its TC100 timecode, when it was heard, the
/// seat (0 = me, 1-5 = the talkers), the sender, who and what.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub(crate) at: f64,
    pub(crate) timecode: String,
    pub(crate) heard: f64,
    pub(crate) seat: usize,
    pub(crate) sender: u32,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) sequence: u32,
    /// Whom it is for, and if it was spoken (direct.rs).
    pub(crate) mark: Mark,
}

impl Line {
    /// Gives the line as JSON (JavaScript Object Notation). Why: the API and the transcript file write the same fields.
    pub(crate) fn json(&self) -> Value {
        let round_milliseconds = |seconds: f64| (seconds * 1000.0).round() / 1000.0;
        let mut reply = json!({"at": round_milliseconds(self.at), "tc": self.timecode, "heard": round_milliseconds(self.heard), "seat": self.seat, "sender": sender_hexadecimal(self.sender), "name": self.name, "text": self.text, "seq": self.sequence});
        if !self.mark.to.is_empty() {
            reply["to"] = json!(self.mark.to);
        }
        if self.mark.spoken {
            reply["spoken"] = json!(true);
        }
        reply
    }
}

/// Gives the text of a line in the Tap's log: "<TC100> NAME: text". Why: the log reads as a transcript.
pub(crate) fn log_text(line: &Line) -> String {
    format!("{} {}: {}", line.timecode, if line.name.is_empty() { "?" } else { &line.name }, line.text)
}

/// One talker's seat: where it listens and what came.
#[derive(Default)]
pub(crate) struct Seat {
    /// The Discovery key of the talker's stream, OWN, or "" (the group and port below).
    pub(crate) source: String,
    pub(crate) source_name: String,
    /// The user's label for the seat ("" = the talker's own name).
    pub(crate) name: String,
    /// "" = an empty seat (or an MXL seat: `src` "mxl:<flow id>").
    pub(crate) group: String,
    pub(crate) port: u16,
    /// Only this person's lines (the SENDER field), or anyone's (None). Why: an address can carry "/<sender>".
    pub(crate) sender: Option<u32>,
    // What came.
    /// The MXL flow that this seat's lines are written to (a network seat), or that it reads (an MXL seat).
    mxl_flow: String,
    /// The last grain index that an MXL seat read (0: not read yet).
    pub(crate) mxl_last: u64,
    talker: String,
    /// The SENDER of the last packet that the seat took.
    heard_sender: Option<u32>,
    packets: u64,
    lines: u64,
    last_at: f64,
    line_at: f64,
    last_line: String,
    pub(crate) seen: VecDeque<(u32, u32)>,
    pub(crate) error: String,
}

impl Seat {
    /// Gives a seat on a group and port that heard nothing. Why: the panels' receivers (panels.rs) start with one.
    pub(crate) fn at(group: Ipv4Addr, port: u16) -> Seat {
        Seat { group: group.to_string(), port, ..Default::default() }
    }
    /// Gives a seat on this Tap's own chat room. Why: each panel's receiver starts there.
    pub(crate) fn own() -> Seat {
        Seat { source: OWN.into(), source_name: "THIS TAP".into(), ..Seat::at(destination(), DEFAULT_PORT) }
    }
    /// Forgets the text of the last line when it is past its 30 days at `now`. Why: the face and the API give it.
    pub(crate) fn forget_old_line(&mut self, now: f64) {
        if expired(self.line_at, now) {
            self.last_line.clear();
            self.line_at = 0.0;
        }
    }
    /// Sets the counts and readings to zero and keeps the settings. Why: a new source starts the seat again.
    fn clear(&mut self) {
        *self = Seat { source: std::mem::take(&mut self.source), source_name: std::mem::take(&mut self.source_name), name: std::mem::take(&mut self.name), group: std::mem::take(&mut self.group), port: self.port, sender: self.sender, ..Default::default() };
    }
    /// Gives the seat's address as parse_addr reads it: "@own", "mxl:<flow id>" or "<group>:<port>" (also for a
    /// Discovery stream), and "/<sender>" when the seat keeps one person's lines; "" for an empty seat. Why: the face
    /// shows it and gives it back to the keyboard; the API and the devices list give it.
    pub(crate) fn address(&self) -> String {
        let base = if self.source == OWN || self.mxl_id().is_some() {
            self.source.clone()
        } else if !self.group.is_empty() {
            format!("{}:{}", self.group, self.port)
        } else {
            String::new()
        };
        match self.sender {
            Some(sender) if !base.is_empty() => format!("{base}/{}", sender_hexadecimal(sender)),
            _ => base,
        }
    }
    /// Gives the MXL flow id of an MXL seat. Why: the chat loop reads it, and the network loop leaves it out.
    pub(crate) fn mxl_id(&self) -> Option<&str> {
        self.source.strip_prefix(MXL).filter(|id| !id.is_empty())
    }
    /// Tells if the seat listens to someone (a group, or an MXL flow). Why: an empty seat reads nothing.
    pub(crate) fn taken(&self) -> bool {
        !self.group.is_empty() || self.mxl_id().is_some()
    }
    /// Gives the name that the face shows: the label, else the talker's name, else the source. Why: the log too.
    pub(crate) fn shown(&self) -> String {
        [&self.name, &self.talker, &self.source_name].into_iter().find(|candidate| !candidate.is_empty()).cloned().unwrap_or_default()
    }
}

/// The room: my name, the five seats, the lines and what waits to go out.
///
/// Why: the API, the chat thread and the saved settings share this state through one mutex.
pub(crate) struct Room {
    pub(crate) enable: bool,
    pub(crate) name: String,
    pub(crate) seats: Vec<Seat>,
    /// My SENDER id (my_sender()).
    pub(crate) sender: u32,
    last_sequence: u32,
    lines: VecDeque<Line>,
    /// The lines that repeat: (sequence, UDW, sends left).
    outbox: VecDeque<(u32, Vec<u8>, u8)>,
    said: String,
    /// When I said it (UTC seconds). Why: it goes after its 30 days too.
    said_at: f64,
    sent: u64,
    error: String,
    /// Write each talker's lines as MXL data flows (a setting, on by default).
    pub(crate) mxl: bool,
    /// libmxl is loaded (the last look). Why: no write is tried without it.
    mxl_loaded: bool,
    /// My MXL flow id (after the first write), the grains written, the last MXL error.
    mxl_flow: String,
    mxl_grains: u64,
    mxl_error: String,
    /// The MXL data flows on this machine (the last look): [{id, label, domain}].
    mxl_sources: Vec<Value>,
}

impl Room {
    /// Gives an empty room named `name`. The first sequence comes from the clock, so that a restarted Tap is not
    /// taken for a repeat. Why: room() and the tests make rooms.
    fn new(name: String) -> Room {
        Room {
            enable: false,
            name,
            seats: (0..SEATS).map(|_| Seat { port: DEFAULT_PORT, ..Default::default() }).collect(),
            sender: my_sender(),
            last_sequence: utc_milliseconds() as u32,
            lines: VecDeque::new(),
            outbox: VecDeque::new(),
            said: String::new(),
            said_at: 0.0,
            sent: 0,
            error: String::new(),
            mxl: true,
            mxl_loaded: false,
            mxl_flow: String::new(),
            mxl_grains: 0,
            mxl_error: String::new(),
            mxl_sources: Vec::new(),
        }
    }

    /// Puts my line in the outbox as a metadata record, stamped now, and gives it as a Line (as the seats will read
    /// it: cut to fit). Why: a POST with a line and the tests say a line.
    fn say(&mut self, text: &str) -> Line {
        let name = self.name.clone();
        self.say_as(self.sender, &name, text, &Mark::default())
    }

    /// Puts a line of talker `sender` / `name` in the outbox (see say). Why: a turret or a panel replies to the group
    /// under its own name (panels.rs).
    fn say_as(&mut self, sender: u32, name: &str, text: &str, mark: &Mark) -> Line {
        self.last_sequence = self.last_sequence.wrapping_add(1);
        let now = utc_milliseconds();
        let udw = encode_marked(&TimedRecord { sender, sequence: self.last_sequence, time_milliseconds: now, name: name.to_string(), text: text.to_string() }, mark);
        let text = decode(&udw).map(|record| record.text).unwrap_or_default();
        self.outbox.push_back((self.last_sequence, udw, REPEATS));
        let at = now as f64 / 1000.0;
        self.said = text.clone();
        self.said_at = at;
        Line { at, timecode: timecode_of_milliseconds(now), heard: at, seat: 0, sender, name: cut(name, MAXIMUM_NAME_BYTES).to_string(), text, sequence: self.last_sequence, mark: mark.clone() }
    }

    /// Gives the ANC packets of one send: each line that repeats (one send less), else a presence packet when
    /// `presence`. Why: the chat thread sends them in one RTP packet.
    fn frame(&mut self, presence: bool) -> Vec<AncPacket> {
        let packet_of = |udw: Vec<u8>| AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw };
        let mut out = Vec::new();
        for (_, udw, left) in self.outbox.iter_mut() {
            out.push(packet_of(udw.clone()));
            *left -= 1;
        }
        self.outbox.retain(|(_, _, left)| *left > 0);
        if out.is_empty() && presence {
            out.push(packet_of(encode(&TimedRecord { sender: self.sender, sequence: self.last_sequence, time_milliseconds: utc_milliseconds(), name: self.name.clone(), text: String::new() })));
        }
        out
    }

    /// Gives my ANC address, "<my group>:5040/<my sender>". Why: the other people type it into one of their seats.
    fn address(&self) -> String {
        format!("{}:{DEFAULT_PORT}/{}", chat_group(), sender_hexadecimal(self.sender))
    }

    /// Keeps a line in memory (the last 200) and gives true, or gives false for a line that the room has already (the
    /// same sender and sequence: my own line heard back, or one talker on two seats). Why: the face shows each line
    /// once, and only a kept line is logged.
    fn keep(&mut self, line: Line) -> bool {
        if self.lines.iter().any(|kept| kept.sender == line.sender && kept.sequence == line.sequence) {
            return false;
        }
        self.lines.push_back(line);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
        true
    }
}

/// Gives the room (made on the first call). Why: the Tap has one M5040T. All threads and the API find it here.
pub(crate) fn room() -> &'static Mutex<Room> {
    static ROOM: OnceLock<Mutex<Room>> = OnceLock::new();
    ROOM.get_or_init(|| {
        let host = wbs_sdp::host_name();
        Mutex::new(Room::new(if host.is_empty() { "ME".into() } else { host.to_uppercase() }))
    })
}

/// Increases each time that the seats must join again. Why: the chat thread compares it to its own count.
static SEAT_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Takes one chat message on a seat. Another person's message (the seat keeps one sender), a presence packet or a
/// repeat gives None; a new line gives the Line, stamped with the sender's TIME (else `now`, when it was heard).
///
/// Why: each seat drops the repeats by the sender and the sequence, and shows only its person's lines.
fn hear(seat: &mut Seat, seat_index: usize, record: TimedRecord, now: f64) -> Option<Line> {
    if seat.sender.is_some_and(|expected| expected != record.sender) {
        return None;
    }
    seat.packets += 1;
    seat.last_at = now;
    seat.heard_sender = Some(record.sender);
    if !record.name.is_empty() {
        seat.talker = record.name.clone();
    }
    if record.text.is_empty() || seat.seen.contains(&(record.sender, record.sequence)) {
        return None;
    }
    seat.seen.push_back((record.sender, record.sequence));
    while seat.seen.len() > SEEN {
        seat.seen.pop_front();
    }
    seat.lines += 1;
    seat.line_at = now;
    seat.last_line = record.text.clone();
    let (at, tc) = if record.time_milliseconds > 0 { (record.time_milliseconds as f64 / 1000.0, timecode_of_milliseconds(record.time_milliseconds)) } else { (now, timecode_of_milliseconds((now * 1000.0) as u64)) };
    Some(Line { at, timecode: tc, heard: now, seat: seat_index + 1, sender: record.sender, name: if seat.name.is_empty() { record.name } else { seat.name.clone() }, text: record.text, sequence: record.sequence, mark: Mark::default() })
}

/// Reads one datagram on a seat: the RTP header, each ANC packet, each 50 / 02 chat line. Gives the new lines.
///
/// Why: the tests read a datagram as the chat thread does (rtp_packets, then hear_all).
#[cfg(test)]
fn take(bytes: &[u8], seat: &mut Seat, seat_index: usize, now: f64) -> Vec<Line> {
    hear_all(&rtp_packets(bytes), seat, seat_index, now)
}

/// Gives the chat packets of one RTP datagram. Why: a network seat reads them, and writes them to its MXL flow.
pub(crate) fn rtp_packets(bytes: &[u8]) -> Vec<AncPacket> {
    st2110_40::parse_rtp(bytes).map(|(_, _, _, _, _, body)| chat_packets(body)).unwrap_or_default()
}

/// Takes chat packets on a seat and gives the new lines. Why: the network and the MXL seats share it.
pub(crate) fn hear_all(packets: &[AncPacket], seat: &mut Seat, seat_index: usize, now: f64) -> Vec<Line> {
    packets.iter().filter_map(|packet| decode(&packet.udw).and_then(|record| hear(seat, seat_index, record, now)).map(|line| Line { mark: mark(&packet.udw), ..line })).collect()
}

/// Gives the TC100 UTC timecode of a time (UTC milliseconds since 1970), as the TCG (Timecode Generator) labels it. Why: each line of the
/// log and the transcript starts with the timecode of the line's TIME.
fn timecode_of_milliseconds(milliseconds: u64) -> String {
    crate::tc100((milliseconds % 86_400_000) * FPS / 1000).to_string()
}

/// Gives the path of the transcript, anc-chat.jsonl beside the Tap's log. Why: the lines are kept there for 30 days.
pub(crate) fn transcript_path() -> PathBuf {
    wbs_log::log_path().with_file_name("anc-chat.jsonl")
}

/// Adds one line to a transcript file (one JSON object a line). Why: the chat stays after a restart.
fn append(path: &Path, line: &Line) -> std::io::Result<()> {
    let _held = TRANSCRIPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = std::fs::OpenOptions::new().create(true).read(true).append(true).open(path)?;
    // A write that stopped part of the way leaves a row with no line end: this line starts its own row, so that it can
    // be dated.
    let mut last = [b'\n'];
    if file.seek(SeekFrom::End(0))? > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let start = if last == [b'\n'] { "" } else { "\n" };
    file.write_all(format!("{start}{}\n", line.json()).as_bytes())
}

/// True when a line of the time `heard` (UTC seconds) is past its 30 days at `now`.
pub(crate) fn expired(heard: f64, now: f64) -> bool {
    now - heard > RETENTION_SECONDS
}

/// Removes the rows of a transcript file that are past their 30 days at `now`. Gives the number removed; a file that is
/// not there has none.
///
/// A row is dated by `heard` (this machine's clock), else by `at` (the sender's). A row that cannot be read, or has
/// neither, is kept: its age is not known. The new file is written beside the old one and renamed over it, so that a
/// stop part of the way through leaves the old one whole. A new file that such a stop left behind is removed. The new
/// file has the old one's permissions, and a link to the transcript stays a link.
fn prune(path: &Path, now: f64) -> std::io::Result<usize> {
    let _held = TRANSCRIPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // The file that a link points to: it is rewritten, not the link.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let beside = path.with_extension("jsonl.new");
    // What an earlier rewrite left behind holds old lines too.
    match std::fs::remove_file(&beside) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let transcript = match std::fs::read(&path) {
        Ok(transcript) => transcript,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut kept = Vec::with_capacity(transcript.len());
    let mut removed = 0;
    for row in transcript.split_inclusive(|byte| *byte == b'\n') {
        let dated = serde_json::from_slice::<Value>(row).ok().and_then(|line| line["heard"].as_f64().or_else(|| line["at"].as_f64()));
        if dated.is_some_and(|heard| expired(heard, now)) {
            removed += 1;
        } else {
            kept.extend_from_slice(row);
        }
    }
    if removed > 0 {
        let written = write_beside(&path, &beside, &kept).and_then(|()| std::fs::rename(&beside, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&beside);
        }
        written?;
    }
    Ok(removed)
}

/// Writes `kept` to the new file `beside`, with the permissions of `path`, and waits until it is on the disk. Why: the
/// rename over the old file comes after.
fn write_beside(path: &Path, beside: &Path, kept: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(beside)?;
    file.set_permissions(std::fs::metadata(path)?.permissions())?;
    file.write_all(kept)?;
    file.sync_all()
}

/// Tells if the old lines are due to be removed at `now`: at the start, then a day after the last time, or when the
/// clock went back. Why: the machine's clock also counts the time that it sleeps.
fn prune_due(last: Option<f64>, now: f64) -> bool {
    last.is_none_or(|pruned| now < pruned || now - pruned >= PRUNE_EVERY_SECONDS)
}

/// Removes the lines past their 30 days everywhere that holds them: the transcript file, the room's memory, the
/// panels' histories and the M5040R's log. Why: the chat thread makes one call.
fn remove_old_everywhere(room: &Mutex<Room>, path: &Path, now: f64) {
    remove_old_lines(room, path, now);
    crate::panels::remove_lines(now);
}

/// Removes the lines past their 30 days, from the transcript file and from the room's memory.
fn remove_old_lines(room: &Mutex<Room>, path: &Path, now: f64) {
    {
        let mut chat_room = lock(room);
        chat_room.lines.retain(|line| !expired(line.heard, now));
        if expired(chat_room.said_at, now) {
            chat_room.said.clear();
        }
        chat_room.seats.iter_mut().for_each(|seat| seat.forget_old_line(now));
    }
    if let Err(error) = prune(path, now) {
        wbs_log::warn("anc-chat", &format!("could not remove the old lines of {}: {error}", path.display()));
    }
}

/// Logs a new line once: the Tap's log and the transcript. Why: every line is logged (the issue).
fn record(line: &Line) {
    if line.mark.spoken {
        return; // What was said stays in memory only (direct.rs).
    }
    wbs_log::info("anc-chat", &log_text(line));
    if let Err(error) = append(&transcript_path(), line) {
        wbs_log::warn("anc-chat", &format!("could not write {}: {error}", transcript_path().display()));
    }
}

/// Gives the label of an MXL data flow from a list of `data_flows`, else "MXL <first 8 of the id>".
/// Why: a seat on an MXL flow shows its label.
fn mxl_label(sources: &[Value], id: &str) -> String {
    sources
        .iter()
        .find(|flow| flow["id"].as_str() == Some(id))
        .and_then(|flow| flow["label"].as_str())
        .map(String::from)
        .unwrap_or_else(|| format!("MXL {}", &id[..id.len().min(8)]))
}

/// What a seat's address points at (parse_addr).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// An empty seat ("" or NONE).
    Empty,
    /// This Tap's own room ("@own" or THIS TAP).
    Own,
    /// An MXL data flow on this machine ("mxl:<flow id>"; the id in small letters).
    Mxl(String),
    /// An ANC address: a group (or any IPv4 address) and a port ("<group>[:<port>]", the port 5040 when left out).
    Net(Ipv4Addr, u16),
    /// The Discovery key (or name) of an ST 2110-40 stream.
    Key(String),
}

/// Reads a seat's address: "<group>[:<port>]", "mxl:<flow id>", "@own" / "THIS TAP", "" / "NONE", else a Discovery
/// key; then "/<sender>" (1 to 8 hexadecimal digits) keeps only that person's lines. Letters may be in either case (the dot
/// keyboard types capitals). A "/…" after a Discovery key stays part of the key.
///
/// Why: the owner (2026-12-14): each seat is set by an ANC address, or by a pointer to a flow to read.
pub(crate) fn parse_address(text: &str) -> Result<(Target, Option<u32>), String> {
    let trimmed = text.trim();
    let (base, sender) = match trimmed.rsplit_once('/') {
        Some((base_text, hexadecimal_text)) if (1..=8).contains(&hexadecimal_text.len()) && hexadecimal_text.chars().all(|character| character.is_ascii_hexdigit()) => (base_text.trim(), u32::from_str_radix(hexadecimal_text, 16).ok()),
        _ => (trimmed, None),
    };
    let low = base.to_ascii_lowercase();
    let target = if base.is_empty() || low == "none" {
        Target::Empty
    } else if low == OWN || low == "this tap" {
        Target::Own
    } else if let Some(id) = low.strip_prefix(MXL) {
        let id = id.trim();
        if id.is_empty() {
            return Err("mxl: needs a flow id".into());
        }
        Target::Mxl(id.to_string())
    } else if let Ok(address) = base.parse::<SocketAddrV4>() {
        if address.port() == 0 {
            return Err("port 1 … 65535".into());
        }
        Target::Net(*address.ip(), address.port())
    } else if let Ok(ip) = base.parse::<Ipv4Addr>() {
        Target::Net(ip, DEFAULT_PORT)
    } else {
        // Not an address: the whole text is a Discovery key.
        return Ok((Target::Key(trimmed.to_string()), None));
    };
    let sender = if target == Target::Empty { None } else { sender };
    Ok((target, sender))
}

/// Points a seat at a target. `sources` are the MXL data flows of the last look. Why: seat_post sets a seat from an
/// address or from a pick in the face's list through it.
fn seat_set(seat: &mut Seat, target: Target, sources: &[Value]) -> Result<(), String> {
    match target {
        Target::Empty => {
            seat.source.clear();
            seat.source_name.clear();
            seat.group.clear();
            seat.sender = None;
        }
        Target::Mxl(id) => {
            // An MXL data flow on this machine: its label from the last look, else the id.
            seat.source_name = mxl_label(sources, &id);
            seat.source = format!("{MXL}{id}");
            seat.group.clear();
        }
        Target::Own => {
            seat.source = OWN.into();
            seat.source_name = "THIS TAP".into();
            seat.group = destination().to_string();
            seat.port = DEFAULT_PORT;
        }
        Target::Net(g, p) => {
            seat.source.clear();
            seat.source_name.clear();
            seat.group = g.to_string();
            seat.port = p;
        }
        Target::Key(key) => {
            let found = receiver::anc_sources().into_iter().find(|candidate| candidate["key"].as_str() == Some(&key) || candidate["name"].as_str() == Some(&key));
            let found = found.ok_or_else(|| format!("no ST 2110-40 stream {key} heard"))?;
            let (group, port) = receiver::sdp_destination(found["sdp"].as_str().unwrap_or_default()).ok_or("its SDP has no group and port")?;
            seat.source = found["key"].as_str().unwrap_or(&key).to_string();
            seat.source_name = found["name"].as_str().unwrap_or(&key).to_string();
            seat.group = group.to_string();
            seat.port = port;
        }
    }
    Ok(())
}

/// Sets one seat from a POST object: `addr` (an address, see parse_address), or `src` (a source: a Discovery key, OWN,
/// "mxl:<flow id>", or "" = empty), sender (8 hexadecimal digits, "" = anyone), name (the seat's label), group, port.
/// `sources` are the MXL data flows of the last look.
///
/// Why: the face sets a seat by a typed address or a pick in its list, and a script can give a group and port.
pub(crate) fn seat_post(seat: &mut Seat, body: &Map<String, Value>, sources: &[Value]) -> Result<bool, String> {
    let mut rejoin = false;
    if let Some(value) = body.get("name").and_then(Value::as_str) {
        seat.name = cut(value.trim(), MAXIMUM_NAME_BYTES).to_string();
    }
    if let Some(address_text) = body.get("addr").and_then(Value::as_str) {
        let (target, sender) = parse_address(address_text)?;
        seat_set(seat, target, sources)?;
        if !seat.source.is_empty() || !seat.group.is_empty() {
            seat.sender = sender;
        }
        rejoin = true;
    } else if let Some(source) = body.get("src").and_then(Value::as_str) {
        let target = if source.is_empty() {
            Target::Empty
        } else if source == OWN {
            Target::Own
        } else if let Some(id) = source.strip_prefix(MXL).filter(|id| !id.is_empty()) {
            Target::Mxl(id.to_string())
        } else {
            Target::Key(source.to_string())
        };
        seat_set(seat, target, sources)?;
        // A pick from the list is a new talker: the person a typed address kept goes (a "sender" below sets one).
        seat.sender = None;
        rejoin = true;
    }
    if let Some(value) = body.get("sender").and_then(Value::as_str) {
        let trimmed = value.trim();
        seat.sender = if trimmed.is_empty() { None } else { Some(u32::from_str_radix(trimmed, 16).map_err(|_| format!("sender {trimmed}: 8 hexadecimal digits"))?) };
        rejoin = true;
    }
    if let Some(value) = body.get("group").and_then(Value::as_str) {
        if value.trim().is_empty() {
            seat.group.clear();
        } else {
            let ip: Ipv4Addr = value.trim().parse().map_err(|_| format!("group {value}: not an IPv4 address"))?;
            seat.group = ip.to_string();
        }
        seat.source.clear();
        seat.source_name.clear();
        rejoin = true;
    }
    if let Some(port) = body.get("port").and_then(Value::as_u64) {
        seat.port = u16::try_from(port).ok().filter(|candidate| *candidate > 0).ok_or("port 1 … 65535")?;
        rejoin = true;
    }
    if rejoin {
        seat.clear();
    }
    Ok(rejoin)
}

/// Applies the `chat` object of POST /api/anc: `{enable, name, mxl, seats: [{src, name, group, port} | null, …], line, clear}`
/// (`src`: the source). A line turns the room on. Why: the face, the parameters and the scripts change the room through it.
pub(crate) fn chat_post(body: &Map<String, Value>) -> Result<(), String> {
    let said = {
        let mut chat_room = lock(room());
        if let Some(value) = body.get("name").and_then(Value::as_str) {
            let trimmed_name = cut(value.trim(), MAXIMUM_NAME_BYTES);
            if !trimmed_name.is_empty() {
                chat_room.name = trimmed_name.to_string();
            }
        }
        if let Some(seats) = body.get("seats").and_then(Value::as_array) {
            if seats.len() > SEATS {
                return Err(format!("{SEATS} seats at most"));
            }
            let mut rejoin = false;
            let sources = chat_room.mxl_sources.clone();
            for (seat_index, entry) in seats.iter().enumerate() {
                if let Some(fields) = entry.as_object() {
                    rejoin |= seat_post(&mut chat_room.seats[seat_index], fields, &sources)?;
                }
            }
            if rejoin {
                SEAT_GENERATION.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(value) = body.get("enable").and_then(Value::as_bool) {
            chat_room.enable = value;
            if !value {
                chat_room.outbox.clear();
            }
            SEAT_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(value) = body.get("mxl").and_then(Value::as_bool) {
            chat_room.mxl = value;
            chat_room.mxl_error.clear();
        }
        if body.get("clear").and_then(Value::as_bool) == Some(true) {
            chat_room.lines.clear();
            chat_room.seats.iter_mut().for_each(Seat::clear);
        }
        match body.get("line").and_then(Value::as_str).map(str::trim).filter(|candidate| !candidate.is_empty()) {
            Some(text) => {
                if !chat_room.enable {
                    chat_room.enable = true;
                    SEAT_GENERATION.fetch_add(1, Ordering::Relaxed);
                }
                let line = chat_room.say(text);
                chat_room.keep(line.clone());
                SAY_NOW.store(true, Ordering::Relaxed);
                Some(line)
            }
            None => None,
        }
    };
    if let Some(line) = said {
        record(&line);
    }
    Ok(())
}

/// Says a reply of a turret or panel in the room: it goes out on my group and my MXL flow as my own lines do, under the
/// panel's sender and name. A reply turns the room on, as a typed line does. Gives the line and its UDW.
///
/// Why: the panels' overlay replies to the production and to the group (user, 2026-12-16). One outbox sends it all.
pub(crate) fn reply(sender: u32, name: &str, text: &str, mark: &Mark) -> (Line, Vec<u8>) {
    let (line, udw, heard) = {
        let mut chat_room = lock(room());
        if !chat_room.enable {
            chat_room.enable = true;
            SEAT_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
        let said_line = chat_room.say_as(sender, name, text, mark);
        let udw = chat_room.outbox.back().map(|entry| entry.1.clone()).unwrap_or_default();
        // A seat on this Tap's own room hears the line from the wire, keeps it and logs it: not two times.
        let heard = chat_room.seats.iter().any(|seat| seat.source == OWN && seat.sender.is_none_or(|heard_sender| heard_sender == sender));
        if !heard {
            chat_room.keep(said_line.clone());
        }
        (said_line, udw, heard)
    };
    SAY_NOW.store(true, Ordering::Relaxed);
    if !heard {
        record(&line);
    }
    (line, udw)
}

/// Gives if the room is on, and the lines that it keeps. Why: the M5040R's log (panels.rs) has the room's lines too.
pub(crate) fn heard_lines() -> (bool, Vec<Line>) {
    let chat_room = lock(room());
    (chat_room.enable, chat_room.lines.iter().cloned().collect())
}

/// Gives the MXL data flows of the last look. Why: a panel's address can point to one, and its overlay lists them.
pub(crate) fn mxl_sources() -> Vec<Value> {
    lock(room()).mxl_sources.clone()
}

/// Opens a seat's socket (receiver::in_socket: joined on each interface) and makes it non-blocking.
///
/// Why: one thread reads the five seats in turn.
pub(crate) fn seat_socket(group: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let socket = receiver::in_socket(group, port)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// Writes one grain to one of the room's MXL flows (seat 0 = me) when MXL is on and libmxl is loaded, and keeps the
/// flow id, the count or the error. The write is outside the room's lock (in a Tap of one process per job it is a
/// call to the mxl-sdk process). Why: each talker's chat ANC is also an MXL flow.
fn mxl_write(seat: usize, packets: &[AncPacket]) {
    mxl_write_in(room(), services::mxl_sdk(), seat, packets);
}

/// Writes one grain of `room` through `sdk` (see mxl_write). Why: the test gives its own room and SDK.
fn mxl_write_in(room: &Mutex<Room>, sdk: &dyn services::MxlSdk, seat: usize, packets: &[AncPacket]) {
    let label = {
        let chat_room = lock(room);
        if !chat_room.mxl || !chat_room.mxl_loaded || packets.is_empty() {
            return;
        }
        if seat == 0 {
            format!("M5040T {}", chat_room.name)
        } else {
            let st = &chat_room.seats[seat - 1];
            format!("M5040T SEAT {} {}", seat + 1, [st.shown(), st.group.clone()].into_iter().find(|candidate| !candidate.is_empty()).unwrap_or_default())
        }
    };
    let result = sdk.data_write(&mxl_key(seat), &label, &grain_of(packets));
    let mut chat_room = lock(room);
    match result {
        Ok(id) => {
            chat_room.mxl_grains += 1;
            chat_room.mxl_error.clear();
            if seat == 0 {
                chat_room.mxl_flow = id;
            } else {
                chat_room.seats[seat - 1].mxl_flow = id;
            }
        }
        Err(error) => chat_room.mxl_error = error,
    }
}

/// Reads the new grains of each MXL seat and takes their chat lines. The first read of a seat starts at the flow's
/// head (no old lines). The reads are outside the room's lock. Why: a seat can listen to an MXL data flow.
fn mxl_read_seats() {
    mxl_read_in(room(), services::mxl_sdk()).iter().for_each(record);
}

/// Reads the MXL seats of `room` through `sdk` (see mxl_read_seats) and gives the new lines, to be logged.
/// Why: the test gives its own room and SDK, and logs nothing.
fn mxl_read_in(room: &Mutex<Room>, sdk: &dyn services::MxlSdk) -> Vec<Line> {
    let mut all = Vec::new();
    let want: Vec<(usize, String, u64)> = {
        let chat_room = lock(room);
        if !chat_room.mxl_loaded {
            return all;
        }
        chat_room.seats.iter().enumerate().filter_map(|(seat_index, seat)| seat.mxl_id().map(|id| (seat_index, id.to_string(), seat.mxl_last))).collect()
    };
    for (seat_index, id, last) in want {
        let result = sdk.data_read(&id, last);
        let now = wbs_common::now_f64();
        let new = {
            let mut chat_room = lock(room);
            // The seat may have changed while the read ran.
            if chat_room.seats[seat_index].mxl_id() != Some(id.as_str()) {
                continue;
            }
            let mut lines = Vec::new();
            match result {
                Ok((head, grains)) => {
                    let seat = &mut chat_room.seats[seat_index];
                    seat.mxl_last = head;
                    seat.mxl_flow = id.clone();
                    seat.error.clear();
                    for grain in grains {
                        lines.extend(hear_all(&grain_packets(&grain), seat, seat_index, now));
                    }
                }
                Err(error) => chat_room.seats[seat_index].error = error,
            }
            lines.retain(|line| chat_room.keep(line.clone()));
            lines
        };
        all.extend(new);
    }
    all
}

/// Looks again whether libmxl is loaded and which MXL data flows are on this machine. Why: the seat menu and the
/// writes need them; the call is outside the room's lock.
fn mxl_scan() {
    mxl_scan_in(room(), services::mxl_sdk());
}

/// Looks through `sdk` into `room` (see mxl_scan). Why: the test gives its own room and SDK.
fn mxl_scan_in(room: &Mutex<Room>, sdk: &dyn services::MxlSdk) {
    let (loaded, flows) = (sdk.sdk_loaded(), sdk.data_flows());
    let mut chat_room = lock(room);
    chat_room.mxl_loaded = loaded;
    chat_room.mxl_sources = flows;
}

/// Sends the repeating lines and the presence, reads the seats and writes the MXL flows, while the room is on.
///
/// Why: this thread is the room. It joins the seats again when SEAT_GEN changes.
pub(crate) fn chat_loop() {
    let mut out: Option<UdpSocket> = None;
    let mut socks: Vec<Option<UdpSocket>> = (0..SEATS).map(|_| None).collect();
    let mut joined = u64::MAX;
    let mut buffer = vec![0u8; 9000];
    let (mut rtp_sequence, ssrc) = (0u16, wbs_sdp::fnv(&format!("adc40-{}", wbs_net::host_v4())));
    let mut last_tick = Instant::now();
    let mut last_presence: Option<Instant> = None;
    let mut last_scan: Option<Instant> = None;
    let mut last_prune: Option<f64> = None;
    loop {
        // Old lines go while the room is off too: the 30 days run all the same.
        let now = wbs_common::now_f64();
        if prune_due(last_prune, now) {
            last_prune = Some(now);
            remove_old_everywhere(room(), &transcript_path(), now);
        }
        // The MXL look runs while the room is off too: the seat menu lists the MXL flows.
        if last_scan.is_none_or(|scanned| scanned.elapsed() >= MXL_SCAN) {
            last_scan = Some(Instant::now());
            mxl_scan();
        }
        if !lock(room()).enable {
            out = None;
            socks.iter_mut().for_each(|socket| *socket = None);
            joined = u64::MAX;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let generation_now = SEAT_GENERATION.load(Ordering::Relaxed);
        if generation_now != joined {
            joined = generation_now;
            let want: Vec<Option<(Ipv4Addr, u16)>> = lock(room()).seats.iter().map(|seat| seat.group.parse().ok().map(|group| (group, seat.port))).collect();
            for (seat_index, wanted) in want.into_iter().enumerate() {
                socks[seat_index] = None;
                let Some((g, p)) = wanted else { continue };
                match seat_socket(g, p) {
                    Ok(socket) => {
                        socks[seat_index] = Some(socket);
                        lock(room()).seats[seat_index].error.clear();
                    }
                    Err(error) => lock(room()).seats[seat_index].error = format!("join {g}:{p}: {error}"),
                }
            }
        }
        // Read each network seat until it is empty; its chat packets also go to its MXL flow.
        for (seat_index, socket) in socks.iter().enumerate() {
            let Some(open_socket) = socket else { continue };
            while let Ok((n, _)) = open_socket.recv_from(&mut buffer) {
                let now = wbs_common::now_f64();
                let packets = rtp_packets(&buffer[..n]);
                if packets.is_empty() {
                    continue;
                }
                let new = {
                    let mut chat_room = lock(room());
                    let mut lines = hear_all(&packets, &mut chat_room.seats[seat_index], seat_index, now);
                    lines.retain(|line| chat_room.keep(line.clone()));
                    lines
                };
                new.iter().for_each(record);
                mxl_write(seat_index + 1, &packets);
            }
        }
        // Each TICK: read the MXL seats, then send my frame to the network (unless the install profile allows no
        // transmitter) and to my MXL flow.
        // A line just said goes out at once (the owner: Enter, and it goes out over ANC at once).
        if last_tick.elapsed() >= TICK || SAY_NOW.swap(false, Ordering::Relaxed) {
            last_tick = Instant::now();
            mxl_read_seats();
            let presence = last_presence.is_none_or(|sent| sent.elapsed() >= PRESENCE);
            let packets = lock(room()).frame(presence);
            if !packets.is_empty() {
                if presence {
                    last_presence = Some(Instant::now());
                }
                if wbs_common::profile::refuse_transmit().is_none() {
                    if out.is_none() {
                        out = wbs_anc_wire::out_socket().map_err(|error| lock(room()).error = format!("socket: {error}")).ok();
                    }
                    if let Some(socket) = out.as_ref() {
                        let timestamp = ((wbs_common::current_tai_ns() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
                        let mut datagram = st2110_40::rtp_header(true, PT, rtp_sequence, timestamp, ssrc).to_vec();
                        datagram.extend_from_slice(&st2110_40::payload(0, 0, &packets));
                        rtp_sequence = rtp_sequence.wrapping_add(1);
                        let result = socket.send_to(&datagram, SocketAddrV4::new(destination(), DEFAULT_PORT));
                        let mut chat_room = lock(room());
                        match result {
                            Ok(_) => {
                                chat_room.sent += 1;
                                chat_room.error.clear();
                            }
                            Err(error) => chat_room.error = format!("send to {}:{DEFAULT_PORT}: {error}", destination()),
                        }
                    }
                }
                mxl_write(0, &packets);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Gives the room's SDP (ST 2110-40, DID_SDID={0x50,0x02}). Why: Discovery announces it, so that other rooms find it.
fn chat_sdp(name: &str) -> String {
    let host = wbs_net::host_v4();
    let group = chat_group();
    let session_id = wbs_sdp::fnv(&format!("chat{group}{DEFAULT_PORT}"));
    let reference_clock = wbs_net::refclk(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {session_id} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040T ANC chat room: chat lines as ST 2110-40 ancillary data (DID 50 / SDID 02)\r\n\
         c=IN IP4 {group}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {DEFAULT_PORT} RTP/AVP {PT}\r\nc=IN IP4 {group}/32\r\n\
         a=source-filter: incl IN IP4 {group} {host}\r\na=rtpmap:{PT} smpte291/90000\r\na=fmtp:{PT} DID_SDID={{0x50,0x02}};exactframerate={FPS}\r\n\
         a=ts-refclk:{reference_clock}\r\na=mediaclk:direct=0\r\n",
    )
}

/// Gives the room's announcement to Discovery. There is none while the room is off, or while the install profile
/// allows no transmitter. Why: a POST, the start, the SAP thread and a change of the profile make it current.
pub(crate) fn announce() {
    let (on, name) = {
        let chat_room = lock(room());
        (chat_room.enable, chat_room.name.clone())
    };
    let outputs = if on && wbs_common::profile::refuse_transmit().is_none() {
        let session_name = format!("{name} CHAT");
        vec![json!({"id": "anc-adc40", "name": session_name, "from": "", "src": "M5040T", "sdp": chat_sdp(&session_name), "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned(OWNER, outputs);
}

/// Gives the room's part of GET /api/anc. Why: the face draws the M5040T from it.
pub(crate) fn chat_json() -> Value {
    chat_json_of(&lock(room()))
}

/// Gives the API part of a room (see chat_json). Why: the tests read their own rooms.
fn chat_json_of(chat_room: &Room) -> Value {
    let now = wbs_common::now_f64();
    let age = |time: f64| if time > 0.0 { ((now - time) * 10.0).round() / 10.0 } else { -1.0 };
    json!({
        "enable": chat_room.enable, "name": chat_room.name, "line": chat_room.said, "group": chat_group().to_string(), "port": DEFAULT_PORT,
        // My address (what the other people type into a seat) and my SENDER id.
        "addr": chat_room.address(), "sender": sender_hexadecimal(chat_room.sender),
        "dest": format!("{}:{DEFAULT_PORT}", destination()), "sent": chat_room.sent, "error": chat_room.error, "rate": TC_NAME,
        "refused": wbs_common::profile::refuse_transmit(),
        // MXL: `mxl` is the setting; `mxl_on` = it writes (the setting and libmxl loaded).
        "mxl": chat_room.mxl, "mxl_on": chat_room.mxl && chat_room.mxl_loaded, "mxl_loaded": chat_room.mxl_loaded, "mxl_flow": chat_room.mxl_flow,
        "mxl_grains": chat_room.mxl_grains, "mxl_error": chat_room.mxl_error,
        "mxl_sources": chat_room.mxl_sources.iter().map(|flow| json!({"key": format!("{MXL}{}", flow["id"].as_str().unwrap_or_default()), "name": flow["label"], "protocol": "MXL"})).collect::<Vec<_>>(),
        "transcript": transcript_path().display().to_string(),
        "seats": chat_room.seats.iter().map(|seat| json!({
            "src": seat.source, "src_name": seat.source_name, "name": seat.name, "talker": seat.talker, "shown": seat.shown(),
            "group": seat.group, "port": seat.port, "packets": seat.packets, "lines": seat.lines,
            "age_s": age(seat.last_at), "line_age_s": age(seat.line_at), "last_line": seat.last_line, "error": seat.error,
            "kind": if seat.mxl_id().is_some() { "mxl" } else if seat.group.is_empty() { "" } else { "net" }, "mxl_flow": seat.mxl_flow,
            // The address as typed (parse_addr), the person it keeps ("" = anyone) and the sender last heard.
            "addr": seat.address(), "sender": seat.sender.map(sender_hexadecimal).unwrap_or_default(), "heard_sender": seat.heard_sender.map(sender_hexadecimal).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "lines": chat_room.lines.iter().rev().take(SHOWN).rev().map(Line::json).collect::<Vec<_>>(),
    })
}

/// Gives the settings that anc.json keeps: on, my name and the seats. Why: store.rs saves them.
pub(crate) fn save_json(chat_room: &Room) -> Value {
    json!({
        "enable": chat_room.enable, "name": chat_room.name, "mxl": chat_room.mxl,
        "seats": chat_room.seats.iter().map(seat_json).collect::<Vec<_>>(),
    })
}

/// Gives the saved settings of one seat. Why: the room's seats and the panels' receivers keep the same fields.
pub(crate) fn seat_json(seat: &Seat) -> Value {
    json!({"src": seat.source, "src_name": seat.source_name, "name": seat.name, "group": seat.group, "port": seat.port, "sender": seat.sender.map(sender_hexadecimal).unwrap_or_default()})
}

/// Reads the saved settings into a room. A seat keeps its group and port as saved (Discovery may not have heard
/// the stream yet), or its MXL flow, and the person it keeps. A bad group or port leaves the seat empty. MXL is on unless saved off. Why: store.rs loads them at the start.
pub(crate) fn load_json(chat_room: &mut Room, saved: &Value) {
    if let Some(name) = saved["name"].as_str().map(str::trim).filter(|candidate| !candidate.is_empty()) {
        chat_room.name = cut(name, MAXIMUM_NAME_BYTES).to_string();
    }
    chat_room.enable = saved["enable"].as_bool().unwrap_or(false);
    chat_room.mxl = saved["mxl"].as_bool().unwrap_or(true);
    for (seat, saved_seat) in chat_room.seats.iter_mut().zip(saved["seats"].as_array().into_iter().flatten()) {
        *seat = seat_load(saved_seat);
    }
    SEAT_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Reads the saved settings of one seat (see load_json). Why: the panels' receivers load the same fields.
pub(crate) fn seat_load(saved: &Value) -> Seat {
    let text_of = |value_object: &Value, key: &str| value_object[key].as_str().unwrap_or_default().to_string();
    let group = text_of(saved, "group");
    let port = saved["port"].as_u64().and_then(|port_number| u16::try_from(port_number).ok()).filter(|candidate| *candidate > 0);
    let mxl = text_of(saved, "src").strip_prefix(MXL).is_some_and(|id| !id.is_empty());
    let ok = mxl || (group.parse::<Ipv4Addr>().is_ok() && port.is_some());
    Seat {
        source: if ok { text_of(saved, "src") } else { String::new() },
        source_name: if ok { text_of(saved, "src_name") } else { String::new() },
        name: cut(&text_of(saved, "name"), MAXIMUM_NAME_BYTES).to_string(),
        group: if ok && !mxl { group } else { String::new() },
        port: port.unwrap_or(DEFAULT_PORT),
        sender: if ok { u32::from_str_radix(saved["sender"].as_str().unwrap_or_default(), 16).ok() } else { None },
        ..Default::default()
    }
}

/// Gives the room as a device of the plugin: where it sends, what each seat reads, and the MXL flows it writes.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let chat_room = lock(room());
    let gp = format!("{}:{DEFAULT_PORT}", chat_group());
    wbs_plugin::Device {
        id: "adc-40".into(),
        label: "M5040T".into(),
        kind: "anc-chat".into(),
        on: chat_room.enable,
        reads: if chat_room.enable { chat_room.seats.iter().filter(|seat| seat.taken()).map(Seat::address).collect() } else { Vec::new() },
        writes: std::iter::once(&chat_room.mxl_flow).chain(chat_room.seats.iter().filter(|seat| seat.mxl_id().is_none()).map(|seat| &seat.mxl_flow)).filter(|flow| !flow.is_empty()).cloned().collect(),
        endpoints: vec!["/api/anc#chat".into()],
        extra: json!({"group": chat_group().to_string(), "port": DEFAULT_PORT, "group_port": gp, "dest": format!("{}:{DEFAULT_PORT}", destination()), "name": chat_room.name, "enabled": chat_room.enable, "sent": chat_room.sent, "error": chat_room.error, "mxl": chat_room.mxl && chat_room.mxl_loaded, "mxl_flow": chat_room.mxl_flow}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_anc_wire::{tag, FIXED, FORMAT};

    /// Gives a chat line from BOB (sender 0xB0B), said at 13:45:07.870 UTC on 2026-12-14.
    fn bob(sequence: u32, text: &str) -> TimedRecord {
        TimedRecord { sender: 0xB0B, sequence, time_milliseconds: 1_797_255_907_870, name: "BOB".into(), text: text.into() }
    }

    #[test]
    fn a_line_is_metadata_fields_and_round_trips_with_utf8() {
        let record = TimedRecord { sender: 0xDEAD_BEEF, sequence: 70_000, time_milliseconds: 1_797_255_907_870, name: "ANTHONY".into(), text: "Café ☕ on air".into() };
        let record_bytes = encode(&record);
        // The format byte, then each field as tag, length, value.
        assert_eq!(record_bytes[0], FORMAT);
        assert_eq!(&record_bytes[1..7], &[tag::SENDER, 4, 0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(&record_bytes[7..13], &[tag::SEQUENCE, 4, 0, 1, 0x11, 0x70]);
        assert_eq!(&record_bytes[13..15], &[tag::TIME, 8]);
        assert_eq!(u64::from_be_bytes(record_bytes[15..23].try_into().unwrap()), 1_797_255_907_870);
        assert_eq!(&record_bytes[23..25], &[tag::NAME, 7]);
        assert_eq!(&record_bytes[25..32], b"ANTHONY");
        assert_eq!(&record_bytes[32..34], &[tag::TEXT, "Café ☕ on air".len() as u8]);
        assert_eq!(&record_bytes[34..], "Café ☕ on air".as_bytes(), "the text is a field, not the whole UDW");
        assert_eq!(decode(&record_bytes), Some(record));
    }

    #[test]
    fn a_record_built_by_hand_decodes_and_bad_ones_do_not() {
        // Fields in another order and a tag that this reader does not know (9): it is skipped.
        let mut record_bytes = vec![FORMAT, tag::NAME, 3, b'B', b'O', b'B', 9, 2, 0xAA, 0xBB, tag::SEQUENCE, 4, 0, 0, 0, 5, tag::SENDER, 4, 0, 0, 0x0B, 0x0B];
        record_bytes.extend_from_slice(&[tag::TEXT, 2, b'H', b'I']);
        assert_eq!(decode(&record_bytes), Some(TimedRecord { sender: 0xB0B, sequence: 5, time_milliseconds: 0, name: "BOB".into(), text: "HI".into() }), "no TIME: 0");
        // A presence record: no TEXT field.
        let presence = encode(&bob(5, ""));
        assert_eq!(decode(&presence).unwrap().text, "");
        assert_eq!(decode(&[]), None, "empty");
        assert_eq!(decode(&[2, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "another format");
        assert_eq!(decode(&[FORMAT, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "no SENDER");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 4, 0, 0, 0, 1]), None, "no SEQ");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 2, 0, 1, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "a SENDER of 2 bytes");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 4, 0, 0, 0, 1, tag::SEQUENCE, 4, 0, 0, 0, 1, tag::TEXT, 9, b'A']), None, "a field past the end");
        // Slice 1's plain UDW (sequence, name length, name, text) is not a record.
        assert_eq!(decode(&[2, 1, 3, b'B', b'O', b'B', b'H', b'I']), None);
    }

    #[test]
    fn a_long_line_is_cut_to_255_bytes_on_a_character() {
        let long = "é".repeat(300);
        let record_bytes = encode(&TimedRecord { text: long.clone(), name: "ME".into(), ..bob(1, "") });
        assert_eq!(record_bytes.len(), 255, "the whole UDW fills 255 bytes, even");
        let record = decode(&record_bytes).unwrap();
        assert!(record.text.chars().all(|character| character == 'é'), "no character cut in half");
        assert_eq!(record.text.len(), 255 - FIXED - 2);
        let record_bytes = encode(&TimedRecord { name: "N".repeat(80), ..bob(1, "x") });
        assert_eq!(decode(&record_bytes).unwrap().name.len(), MAXIMUM_NAME_BYTES);
        let record_bytes = encode(&TimedRecord { name: "N".repeat(80), ..bob(1, &long) });
        assert!(record_bytes.len() <= 255, "{} bytes", record_bytes.len());
        // Through the ANC packet and back: ST 291 carries all 255 bytes.
        let payload = st2110_40::payload(0, 0, &[AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw: encode(&TimedRecord { text: long, ..bob(7, "") }) }]);
        let back = st2110_40::parse_payload(&payload).unwrap();
        assert!(back.packets[0].checksum_ok);
        let record = decode(&back.packets[0].packet.udw).unwrap();
        assert_eq!((record.sender, record.sequence, record.name.as_str()), (0xB0B, 7, "BOB"));
    }

    #[test]
    fn a_line_heard_on_two_seats_is_kept_once() {
        let mut chat_room = Room::new("ME".into());
        let (mut first, mut second) = (Seat::default(), Seat::default());
        let line = hear(&mut first, 0, bob(5, "HI"), 1.0).unwrap();
        assert!(chat_room.keep(line));
        let again = hear(&mut second, 1, bob(5, "HI"), 1.1).unwrap();
        assert!(!chat_room.keep(again), "the same line on another seat");
        assert_eq!((second.lines, second.last_line.as_str()), (1, "HI"), "its row still shows it");
        let said = chat_room.say("MINE");
        assert!(chat_room.keep(said.clone()));
        assert!(!chat_room.keep(Line { seat: 1, ..said }), "my own line heard back");
        assert_eq!(chat_room.lines.len(), 2);
    }

    #[test]
    fn repeats_and_presence_are_not_new_lines() {
        let mut seat = Seat::default();
        assert!(hear(&mut seat, 1, bob(4, ""), 1.0).is_none(), "presence");
        assert_eq!(seat.shown(), "BOB", "presence names the seat");
        let line = hear(&mut seat, 1, bob(5, "HI"), 1.0).unwrap();
        assert_eq!((line.seat, line.name.as_str(), line.text.as_str(), line.sender), (2, "BOB", "HI", 0xB0B));
        assert_eq!((line.at, line.timecode.as_str(), line.heard), (1_797_255_907.87, "13:45:07:87", 1.0), "stamped with the sender's TIME");
        for _ in 0..9 {
            assert!(hear(&mut seat, 1, bob(5, "HI"), 1.1).is_none(), "a repeat");
        }
        assert!(hear(&mut seat, 1, bob(6, "HI"), 1.2).is_some(), "the same text again is a new line");
        // Another person with the same sequence on the same address is not a repeat.
        assert!(hear(&mut seat, 1, TimedRecord { sender: 0xA1A, name: "AL".into(), ..bob(6, "HI") }, 1.3).is_some());
        assert_eq!((seat.lines, seat.packets), (3, 13));
    }

    #[test]
    fn a_seat_with_a_sender_shows_only_that_persons_lines() {
        let mut seat = Seat { sender: Some(0xB0B), ..Default::default() };
        assert!(hear(&mut seat, 0, TimedRecord { sender: 0xA1A, name: "AL".into(), ..bob(1, "NOT FOR THIS SEAT") }, 1.0).is_none());
        assert_eq!((seat.packets, seat.shown().as_str()), (0, ""), "the other person is not counted and does not name the seat");
        assert_eq!(hear(&mut seat, 0, bob(2, "FOR THIS SEAT"), 1.0).unwrap().text, "FOR THIS SEAT");
    }

    #[test]
    fn a_seat_is_set_by_an_anc_address_or_a_flow_pointer() {
        use Target::*;
        let parse = |text: &str| parse_address(text).unwrap();
        assert_eq!(parse("239.40.7.2:5041"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5041), None));
        assert_eq!(parse(" 239.40.7.2 "), (Net(Ipv4Addr::new(239, 40, 7, 2), DEFAULT_PORT), None), "the port 5040 when left out");
        assert_eq!(parse("239.40.7.2:5040/00000B0B"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5040), Some(0xB0B)));
        assert_eq!(parse("239.40.7.2/b0b"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5040), Some(0xB0B)), "small letters, short");
        assert_eq!(parse("MXL:4D584C00-0000-8000-8000-000000000001"), (Mxl("4d584c00-0000-8000-8000-000000000001".into()), None), "the dot keyboard types capitals");
        assert_eq!(parse("mxl:abc/DEADBEEF"), (Mxl("abc".into()), Some(0xDEAD_BEEF)));
        assert_eq!(parse("@OWN"), (Own, None));
        assert_eq!(parse("THIS TAP/12"), (Own, Some(0x12)));
        assert_eq!((parse(""), parse("NONE/12")), ((Empty, None), (Empty, None)));
        assert_eq!(parse("sap:abc/def"), (Key("sap:abc/def".into()), None), "a / after a key stays in the key");
        assert!(parse_address("239.40.7.2:0").is_err() && parse_address("mxl:").is_err());
        // Through the POST: the seat takes the address and gives it back the same.
        let mut seat = Seat { port: DEFAULT_PORT, ..Default::default() };
        let post = |target_seat: &mut Seat, value: Value| seat_post(target_seat, value.as_object().unwrap(), &[]);
        assert!(post(&mut seat, json!({"addr": "239.40.7.2:5040/B0B", "name": "PRODUCER"})).unwrap());
        assert_eq!((seat.group.as_str(), seat.port, seat.sender, seat.name.as_str(), seat.taken()), ("239.40.7.2", 5040, Some(0xB0B), "PRODUCER", true));
        assert_eq!(seat.address(), "239.40.7.2:5040/00000B0B");
        assert!(post(&mut seat, json!({"addr": "MXL:ABC"})).unwrap());
        assert_eq!((seat.mxl_id(), seat.group.as_str(), seat.sender, seat.address().as_str()), (Some("abc"), "", None, "mxl:abc"));
        assert!(post(&mut seat, json!({"sender": "A1A"})).unwrap());
        assert_eq!(seat.address(), "mxl:abc/00000A1A");
        assert!(post(&mut seat, json!({"addr": "@own/B0B"})).unwrap());
        assert!(post(&mut seat, json!({"src": "mxl:abc"})).unwrap());
        assert_eq!((seat.sender, seat.address().as_str()), (None, "mxl:abc"), "a pick from the list does not keep the typed person");
        assert!(post(&mut seat, json!({"addr": "NONE"})).unwrap());
        assert_eq!((seat.taken(), seat.sender, seat.address().as_str()), (false, None, ""));
        assert!(post(&mut seat, json!({"addr": "no such stream"})).is_err(), "a key that Discovery did not hear");
        assert!(post(&mut seat, json!({"sender": "XYZ"})).is_err());
    }

    #[test]
    fn a_line_repeats_ten_times_then_presence() {
        let mut chat_room = Room::new("ME".into());
        let line = chat_room.say("HELLO");
        assert_eq!((line.seat, line.text.as_str()), (0, "HELLO"));
        for _ in 0..REPEATS {
            let frame_packets = chat_room.frame(true);
            assert_eq!(frame_packets.len(), 1);
            assert_eq!(decode(&frame_packets[0].udw).unwrap().text, "HELLO");
        }
        let frame_packets = chat_room.frame(true);
        assert_eq!(decode(&frame_packets[0].udw).unwrap().text, "", "presence after the repeats");
        assert!(chat_room.frame(false).is_empty());
    }

    #[test]
    fn a_seat_survives_the_save_and_the_load() {
        let mut chat_room = Room::new("ANTHONY".into());
        chat_room.enable = true;
        chat_room.seats[2] = Seat { source: "sap:abc".into(), source_name: "STUDIO B CHAT".into(), name: "PRODUCER".into(), group: "239.40.7.2".into(), port: 5040, sender: Some(0xB0B), talker: "X".into(), ..Default::default() };
        let saved = serde_json::from_str::<Value>(&serde_json::to_string(&save_json(&chat_room)).unwrap()).unwrap();
        let mut back = Room::new("OTHER".into());
        load_json(&mut back, &saved);
        assert_eq!((back.name.as_str(), back.enable), ("ANTHONY", true));
        let seat = &back.seats[2];
        assert_eq!((seat.source.as_str(), seat.source_name.as_str(), seat.name.as_str(), seat.group.as_str(), seat.port), ("sap:abc", "STUDIO B CHAT", "PRODUCER", "239.40.7.2", 5040));
        assert_eq!((seat.sender, seat.address().as_str()), (Some(0xB0B), "239.40.7.2:5040/00000B0B"), "the person it keeps");
        assert!(back.seats[0].group.is_empty(), "an empty seat stays empty");
        let mut bad = Room::new("X".into());
        load_json(&mut bad, &json!({"seats": [{"group": "nope", "port": 5040, "src": "k"}]}));
        assert!(bad.seats[0].group.is_empty() && bad.seats[0].source.is_empty());
    }

    #[test]
    fn lines_older_than_30_days_are_removed_from_the_file_and_from_memory() {
        let now = 1_800_000_000.0;
        let old = Line { at: now - 31.0 * 86_400.0, timecode: "00:00:00:00".into(), heard: now - 31.0 * 86_400.0, seat: 1, sender: 0xB0B, name: "BOB".into(), text: "OLD".into(), sequence: 1, mark: Mark::default() };
        let new = Line { at: now - 29.0 * 86_400.0, heard: now - 29.0 * 86_400.0, text: "NEW".into(), sequence: 2, ..old.clone() };
        // A sender with a wrong clock: the time it was heard here counts.
        let wrong_clock = Line { at: 5.0, heard: now, text: "WRONG CLOCK".into(), sequence: 3, ..old.clone() };
        let path = std::env::temp_dir().join(format!("wbs-anc-chat-prune-test-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(prune(&path, now).unwrap(), 0, "no file");
        assert!(!path.exists(), "and none is made");
        for line in [&old, &new, &wrong_clock] {
            append(&path, line).unwrap();
        }
        // Rows with no known age stay as they are, the last one with no line end too.
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"not JSON\n{\"at\": 1.0}\n{\"text\": \"no time\"}").unwrap();
        drop(file);
        let room = Mutex::new(Room::new("ME".into()));
        assert!(lock(&room).keep(old.clone()) && lock(&room).keep(new.clone()));
        remove_old_lines(&room, &path, now);
        assert_eq!(lock(&room).lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["NEW"]);
        let transcript = std::fs::read_to_string(&path).unwrap();
        assert_eq!(transcript, format!("{}\n{}\nnot JSON\n{{\"text\": \"no time\"}}", new.json(), wrong_clock.json()));
        assert_eq!(prune(&path, now).unwrap(), 0, "nothing more to remove");
        assert_eq!(prune(&path, now + 31.0 * 86_400.0).unwrap(), 2, "both pass their 30 days");
        assert!(!path.with_extension("jsonl.new").exists());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn my_line_and_each_seat_row_go_after_30_days() {
        let mut chat_room = Room::new("ME".into());
        let said = chat_room.say("MINE");
        hear(&mut chat_room.seats[0], 0, bob(1, "THEIRS"), said.heard);
        let room = Mutex::new(chat_room);
        let path = std::env::temp_dir().join(format!("wbs-anc-chat-rows-test-{}.jsonl", std::process::id()));
        remove_old_everywhere(&room, &path, said.heard + RETENTION_SECONDS);
        let reply = chat_json_of(&lock(&room));
        assert_eq!((reply["line"].as_str(), reply["seats"][0]["last_line"].as_str()), (Some("MINE"), Some("THEIRS")), "30 days are kept");
        remove_old_everywhere(&room, &path, said.heard + RETENTION_SECONDS + 1.0);
        let reply = chat_json_of(&lock(&room));
        assert_eq!((reply["line"].as_str(), reply["seats"][0]["last_line"].as_str()), (Some(""), Some("")));
        assert_eq!(reply["seats"][0]["line_age_s"], -1.0);
    }

    #[test]
    fn a_stopped_write_and_a_stopped_rewrite_keep_no_old_line() {
        let now = 1_800_000_000.0;
        let old = Line { at: now - 31.0 * 86_400.0, timecode: String::new(), heard: now - 31.0 * 86_400.0, seat: 1, sender: 0xB0B, name: "BOB".into(), text: "OLD".into(), sequence: 1, mark: Mark::default() };
        let folder = std::env::temp_dir().join(format!("wbs-anc-chat-stop-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("anc-chat.jsonl");
        std::fs::write(&path, "{\"hea").unwrap();
        append(&path, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{{\"hea\n{}\n", old.json()), "a row of its own");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let beside = path.with_extension("jsonl.new");
        std::fs::write(&beside, "LEFT BEHIND").unwrap();
        assert_eq!(prune(&path, now).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"hea\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            let link = folder.join("link.jsonl");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            append(&link, &old).unwrap();
            assert_eq!(prune(&link, now).unwrap(), 1);
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        }
        std::fs::write(&beside, "LEFT BEHIND").unwrap();
        assert_eq!(prune(&path, now).unwrap(), 0);
        assert!(!beside.exists(), "removed when nothing else is, too");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn old_lines_are_due_at_the_start_and_each_day() {
        assert!(prune_due(None, 1000.0));
        assert!(!prune_due(Some(1000.0), 1000.0 + PRUNE_EVERY_SECONDS - 1.0));
        assert!(prune_due(Some(1000.0), 1000.0 + PRUNE_EVERY_SECONDS));
        assert!(prune_due(Some(1000.0), 999.0), "the clock went back");
    }

    #[test]
    fn the_log_line_and_the_transcript() {
        let line = Line { at: 1.5, timecode: "13:45:07:87".into(), heard: 1.6, seat: 3, sender: 0xB0B, name: "BOB".into(), text: "STAND BY".into(), sequence: 9, mark: Mark::default() };
        assert_eq!(log_text(&line), "13:45:07:87 BOB: STAND BY");
        let path = std::env::temp_dir().join(format!("wbs-anc-chat-test-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        append(&path, &line).unwrap();
        append(&path, &Line { text: "GO".into(), sequence: 10, ..line.clone() }).unwrap();
        let transcript = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let rows: Vec<Value> = transcript.lines().map(|row| serde_json::from_str(row).unwrap()).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0]["name"].as_str(), rows[0]["text"].as_str(), rows[0]["seat"].as_u64()), (Some("BOB"), Some("STAND BY"), Some(3)));
        assert_eq!((rows[0]["sender"].as_str(), rows[0]["at"].as_f64(), rows[0]["heard"].as_f64()), (Some("00000B0B"), Some(1.5), Some(1.6)), "who and when");
        assert_eq!(rows[1]["text"], "GO");
    }

    /// An MXL SDK in memory: each flow keeps its grains by index. Why: the room's MXL path is tested without libmxl.
    #[derive(Default)]
    struct FakeSdk {
        flows: Mutex<std::collections::HashMap<String, (String, Vec<(u64, Vec<u8>)>)>>,
        loaded: bool,
    }
    impl services::MxlSdk for FakeSdk {
        fn sdk_loaded(&self) -> bool {
            self.loaded
        }
        fn data_write(&self, key: &str, label: &str, grain: &[u8]) -> Result<String, String> {
            let mut flows = self.flows.lock().unwrap();
            let entry = flows.entry(format!("id-{key}")).or_insert_with(|| (label.to_string(), Vec::new()));
            let next = entry.1.last().map(|grain| grain.0 + 1).unwrap_or(1000);
            entry.1.push((next, grain.to_vec()));
            Ok(format!("id-{key}"))
        }
        fn data_flows(&self) -> Vec<Value> {
            self.flows.lock().unwrap().iter().map(|(id, (label, _))| json!({"id": id, "label": label, "domain": "domain-wbs-anc"})).collect()
        }
        fn data_read(&self, flow_id: &str, after: u64) -> Result<(u64, Vec<Vec<u8>>), String> {
            let flows = self.flows.lock().unwrap();
            let (_, grains) = flows.get(flow_id).ok_or("no flow")?;
            let head = grains.last().map(|grain| grain.0).unwrap_or(0);
            if after == 0 {
                return Ok((head, Vec::new()));
            }
            Ok((head, grains.iter().filter(|grain| grain.0 > after).map(|grain| grain.1.clone()).collect()))
        }
    }

    #[test]
    fn a_grain_is_the_payload_from_its_length_field() {
        let mut chat_room = Room::new("ME".into());
        chat_room.say("ROLL VT");
        let packets = chat_room.frame(false);
        let grain = grain_of(&packets);
        let full = st2110_40::payload(0, 0, &packets);
        assert_eq!(&grain[..], &full[2..], "no extended sequence number");
        assert_eq!(u16::from_be_bytes([grain[0], grain[1]]) as usize, grain.len() - 6, "Length = the packet bytes after the header");
        assert_eq!(grain[2], 1, "ANC_Count");
        // The SDK keeps 4096-byte grains: the zeros after the payload do not matter.
        let mut padded = grain.clone();
        padded.resize(4096, 0);
        let back = grain_packets(&padded);
        assert_eq!(back.len(), 1);
        assert_eq!(decode(&back[0].udw).unwrap().text, "ROLL VT");
        // Another ANC packet in the grain (the M5040G's metadata, 50 / 01) is not a chat line.
        let other = AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: 0x01, udw: b"SONG".to_vec() };
        assert_eq!(grain_packets(&grain_of(&[other, packets[0].clone()])).len(), 1);
    }

    #[test]
    fn the_room_writes_mxl_flows_and_a_seat_reads_one() {
        let sdk = FakeSdk { loaded: true, ..Default::default() };
        let room = Mutex::new(Room::new("ANTHONY".into()));
        lock(&room).enable = true;
        mxl_scan_in(&room, &sdk);
        assert!(lock(&room).mxl_loaded && lock(&room).mxl_sources.is_empty());
        // My first line goes to my MXL flow.
        let packets = {
            let mut chat_room = lock(&room);
            chat_room.say("HELLO ROOM");
            chat_room.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &packets);
        let me = lock(&room).mxl_flow.clone();
        assert_eq!(me, format!("id-{}", mxl_key(0)));
        mxl_scan_in(&room, &sdk);
        let source = chat_json_of(&lock(&room))["mxl_sources"][0]["key"].as_str().unwrap().to_string();
        assert_eq!(source, format!("{MXL}{me}"));
        assert_eq!(sdk.flows.lock().unwrap()[&me].0, "M5040T ANTHONY", "the flow's label");
        // Seat 2 listens to my MXL flow: the first read starts at the head, so the old line is not heard again.
        {
            let mut chat_room = lock(&room);
            let sources = chat_room.mxl_sources.clone();
            assert!(seat_post(&mut chat_room.seats[0], json!({"src": source}).as_object().unwrap(), &sources).unwrap());
            assert_eq!((chat_room.seats[0].source_name.as_str(), chat_room.seats[0].group.as_str()), ("M5040T ANTHONY", ""));
        }
        assert!(mxl_read_in(&room, &sdk).is_empty(), "the head only");
        // Two more frames: the line and its repeat. The seat hears the line once. (The first line's repeats are done.)
        let packets = {
            let mut chat_room = lock(&room);
            chat_room.outbox.clear();
            chat_room.say("STAND BY");
            chat_room.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &packets);
        mxl_write_in(&room, &sdk, 0, &packets);
        let heard = mxl_read_in(&room, &sdk);
        assert_eq!(heard.len(), 1, "the repeat is dropped");
        assert_eq!((heard[0].seat, heard[0].name.as_str(), heard[0].text.as_str()), (1, "ANTHONY", "STAND BY"), "seat 1 = the first talker");
        assert!(mxl_read_in(&room, &sdk).is_empty(), "nothing new");
        // An MXL seat is not written again; a network seat is, to its own flow.
        lock(&room).seats[1] = Seat { group: "239.40.7.2".into(), port: 5040, talker: "BOB".into(), ..Default::default() };
        mxl_write_in(&room, &sdk, 2, &packets);
        let reply = chat_json_of(&lock(&room));
        assert_eq!(reply["seats"][0]["kind"], "mxl");
        assert_eq!(reply["seats"][1]["kind"], "net");
        assert_eq!(reply["seats"][1]["mxl_flow"].as_str(), Some(format!("id-{}", mxl_key(2)).as_str()));
        assert_eq!(sdk.flows.lock().unwrap()[&format!("id-{}", mxl_key(2))].0, "M5040T SEAT 3 BOB");
        assert_eq!((reply["mxl"].as_bool(), reply["mxl_on"].as_bool(), reply["mxl_grains"].as_u64()), (Some(true), Some(true), Some(4)));
        // MXL off: nothing more is written.
        lock(&room).mxl = false;
        mxl_write_in(&room, &sdk, 0, &packets);
        assert_eq!(sdk.flows.lock().unwrap()[&me].1.len(), 3);
    }

    #[test]
    fn without_libmxl_the_room_writes_no_mxl() {
        let sdk = FakeSdk::default();
        let room = Mutex::new(Room::new("ME".into()));
        mxl_scan_in(&room, &sdk);
        let packets = {
            let mut chat_room = lock(&room);
            chat_room.say("HI");
            chat_room.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &packets);
        assert!(sdk.flows.lock().unwrap().is_empty());
        let reply = chat_json_of(&lock(&room));
        assert_eq!((reply["mxl"].as_bool(), reply["mxl_on"].as_bool()), (Some(true), Some(false)), "the setting stays on, the face shows MXL off");
    }

    #[test]
    fn an_mxl_seat_and_the_mxl_setting_survive_the_save_and_the_load() {
        let mut chat_room = Room::new("ME".into());
        chat_room.mxl = false;
        chat_room.seats[4] = Seat { source: format!("{MXL}4d584c00-0000-8000-8000-000000000001"), source_name: "M5040T STUDIO B".into(), ..Default::default() };
        let saved = serde_json::from_str::<Value>(&serde_json::to_string(&save_json(&chat_room)).unwrap()).unwrap();
        let mut back = Room::new("X".into());
        load_json(&mut back, &saved);
        assert!(!back.mxl);
        assert_eq!(back.seats[4].mxl_id(), Some("4d584c00-0000-8000-8000-000000000001"));
        assert_eq!((back.seats[4].source_name.as_str(), back.seats[4].group.as_str()), ("M5040T STUDIO B", ""));
        let mut old = Room::new("X".into());
        load_json(&mut old, &json!({"name": "ME"}));
        assert!(old.mxl, "a room saved before slice 2 writes MXL");
    }

    #[test]
    fn a_line_sent_on_loopback_is_heard_on_a_seat() {
        // The same RTP packet as chat_loop sends, to 127.0.0.1 (as in WBS_DRY_RUN), on a port of this test only.
        let port = 40_000 + (std::process::id() % 20_000) as u16;
        let receive_socket = receiver::in_socket(Ipv4Addr::LOCALHOST, port).unwrap();
        let mut chat_room = Room::new("ME".into());
        chat_room.say("TAKE TWO");
        let mut datagram = st2110_40::rtp_header(true, PT, 1, 0, 1).to_vec();
        datagram.extend_from_slice(&st2110_40::payload(0, 0, &chat_room.frame(true)));
        let transmit_socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        transmit_socket.send_to(&datagram, (Ipv4Addr::LOCALHOST, port)).unwrap();
        transmit_socket.send_to(&datagram, (Ipv4Addr::LOCALHOST, port)).unwrap();
        let mut buffer = vec![0u8; 9000];
        let mut seat = Seat::default();
        let mut heard = Vec::new();
        for _ in 0..2 {
            let (byte_count, _) = receive_socket.recv_from(&mut buffer).unwrap();
            heard.extend(take(&buffer[..byte_count], &mut seat, 0, 1.0));
        }
        assert_eq!(heard.len(), 1, "the repeat is dropped");
        assert_eq!((heard[0].name.as_str(), heard[0].text.as_str(), heard[0].seat), ("ME", "TAKE TWO", 1));
        assert_eq!((heard[0].sender, heard[0].sequence), (chat_room.sender, chat_room.last_sequence), "the sender and the sequence came as fields");
        assert!((heard[0].at - wbs_common::now_f64()).abs() < 5.0, "stamped when it was said");
    }
}
