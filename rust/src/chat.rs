// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040T ANC chat room: me and five talkers. Each line goes out as SMPTE ST 2110-40 ancillary data, and every
//! line is logged.
//!
//! Why: ANC.WBSps.ca#1 asks for a chat room over ANC: me plus 5 talkers, the lines sent as ANC metadata, every line
//! logged, and the ANC written as MXL flows ("so in this case there would be ANC being written and created as MXL
//! flows"). Slice 1 was the room over the network; slice 2 adds the MXL flows.
//!
//! Owner decisions (2026-12-14): the five talkers are other people; each seat is set by an ANC address or by a pointer
//! to a flow to read, and shows that person's lines. Every line is typed. A line goes on the wire as ANC metadata
//! (structured fields), not as plain text. A talker types a line and hits Enter, and it goes out over ANC at once;
//! the receiver keeps a time-stamped history, every line with its time and sender, oldest first.
//!
//! A chat line is one ANC packet, DID 0x50 / SDID 0x02 (st2110_40::CHAT_SDID; the M5040G's metadata is 50 / 01). Its
//! UDW is a metadata record (encode / decode): the format byte (1), then fields, each a tag (u8), a length (u8) and
//! the value:
//!
//! | Tag | Field  | Value |
//! |-----|--------|-------|
//! | 1   | SENDER | u32, big-endian: the talker's id, fixed for each Tap (from its address); shown as 8 hex digits |
//! | 2   | SEQ    | u32, big-endian: the line's number; it starts from the clock, one up for each line |
//! | 3   | TIME   | u64, big-endian: when the line was said, UTC milliseconds since 1970 |
//! | 4   | NAME   | UTF-8, max. 32 bytes: the talker's name |
//! | 5   | TEXT   | UTF-8: the line, cut on a character so that the whole UDW stays within 255 bytes |
//!
//! SENDER and SEQ must be there; a reader skips a tag it does not know. A record without TEXT is a presence packet: it
//! carries the sender and the name, once a second, so that each seat shows who talks there before the first line.
//!
//! The room sends to 239.40.<host octet 4>.2:5040 (127.0.0.1 in WBS_DRY_RUN), RTP payload type 100. A line goes out
//! at once (the next 20 ms turn of the loop), then each 100 ms: 10 times in all (about 1 s), so that a lost packet
//! does not lose the line. A receiver drops the repeats by the sender and the sequence. Discovery announces the room
//! over SAP (owner "anc-chat"). The send obeys the install profile (profile::refuse_transmit), as the M5040G does.
//!
//! Each seat listens to one talker, set by an address (parse_addr): an ANC address "<group>[:<port>]", a pointer to
//! an MXL data flow on this machine "mxl:<flow id>", this Tap's own room ("@own", a test on one box), or the
//! Discovery key of an ST 2110-40 stream (its SDP gives the group and port). "/<sender>" after an address keeps only
//! that person's lines (8 hex digits, the SENDER field). My own address is "<my group>:5040/<my sender>". Each network
//! seat has its own socket; an MXL seat reads its flow's new grains each 100 ms.
//!
//! MXL (when `mxl` is on, the default): each talker's chat ANC is also written as an MXL data flow
//! (urn:x-nmos:format:data, video/smpte291, 100 grains a second, in domain-wbs-anc), one flow for me and one for each
//! network seat: six flows for the full room. A grain is the frame's RFC 8331 payload from its Length field on (the
//! 50 / 02 packets only). The flows' ids are fixed (made from the host and the seat), so a reader finds them again
//! after a restart. A seat that reads an MXL flow is not written again. The writes and reads go through
//! services::mxl_sdk() (apps/mxl-sdk, the SDK's GrainWriter and GrainReader), so this crate does not depend on it.
//! Without libmxl the room works over the network alone and the face shows MXL off. MXL is local shared memory, not
//! a network transmitter: the install profile's refuse_transmit stops the network send only.
//!
//! Each new line (mine and each talker's) goes once into the Tap's log ("anc-chat", "<TC100> NAME: text", the TC100
//! of the line's TIME) and into anc-chat.jsonl beside the log: the whole transcript, with no five-minute cap. The room
//! keeps the last 200 lines in memory for the face. How long the log is kept is still open (the owner, 2026-12-14);
//! until then this stays as it was.
//!
//! Used by lib.rs (the API, the devices list, the start), store.rs (the settings) and plugin.rs (the parameters).

use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::Write;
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
/// The lines that the room keeps in memory for the face. The transcript file keeps them all.
const KEEP: usize = 200;
/// The lines that GET /api/anc gives. Why: the face's transcript shows the last lines only.
const SHOWN: usize = 50;
/// How many times each line goes out, one each TICK (about 1 s). Why: a lost packet must not lose the line.
pub(crate) const REPEATS: u8 = 10;
/// The time between two sends of a repeating line (every 10th TC100 frame).
pub(crate) const TICK: Duration = Duration::from_millis(100);
/// The time between two presence packets while no line repeats.
const PRESENCE: Duration = Duration::from_secs(1);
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
pub(crate) fn dest() -> Ipv4Addr {
    if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { chat_group() }
}

/// Gives my sender id: a hash of this Tap's address, never 0. Why: the same talker after a restart or a rename.
pub(crate) fn my_sender() -> u32 {
    wbs_sdp::fnv(&format!("adc40-{}", wbs_net::host_v4())).max(1)
}

/// Gives a sender id as the 8 hex digits of an address. Why: the face, the API and the transcript show it.
pub(crate) fn hex(sender: u32) -> String {
    format!("{sender:08X}")
}

/// Gives UTC milliseconds since 1970 now. Why: the TIME field of my lines.
fn utc_ms() -> u64 {
    (wbs_common::now_f64() * 1000.0) as u64
}

/// One line of the transcript: when it was said (the sender's TIME) and its TC100 timecode, when it was heard, the
/// seat (0 = me, 1-5 = the talkers), the sender, who and what.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub(crate) at: f64,
    pub(crate) tc: String,
    pub(crate) heard: f64,
    pub(crate) seat: usize,
    pub(crate) sender: u32,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) seq: u32,
    /// Whom it is for, and if it was spoken (direct.rs).
    pub(crate) mark: Mark,
}

impl Line {
    /// Gives the line as JSON. Why: the API and the transcript file write the same fields.
    pub(crate) fn json(&self) -> Value {
        let r = |t: f64| (t * 1000.0).round() / 1000.0;
        let mut v = json!({"at": r(self.at), "tc": self.tc, "heard": r(self.heard), "seat": self.seat, "sender": hex(self.sender), "name": self.name, "text": self.text, "seq": self.seq});
        if !self.mark.to.is_empty() {
            v["to"] = json!(self.mark.to);
        }
        if self.mark.spoken {
            v["spoken"] = json!(true);
        }
        v
    }
}

/// Gives the text of a line in the Tap's log: "<TC100> NAME: text". Why: the log reads as a transcript.
pub(crate) fn log_text(l: &Line) -> String {
    format!("{} {}: {}", l.tc, if l.name.is_empty() { "?" } else { &l.name }, l.text)
}

/// One talker's seat: where it listens and what came.
#[derive(Default)]
pub(crate) struct Seat {
    /// The Discovery key of the talker's stream, OWN, or "" (the group and port below).
    pub(crate) src: String,
    pub(crate) src_name: String,
    /// The user's label for the seat ("" = the talker's own name).
    pub(crate) name: String,
    /// "" = an empty seat (or an MXL seat: src "mxl:<flow id>").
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
        Seat { src: OWN.into(), src_name: "THIS TAP".into(), ..Seat::at(dest(), DEFAULT_PORT) }
    }
    /// Sets the counts and readings to zero and keeps the settings. Why: a new source starts the seat again.
    fn clear(&mut self) {
        *self = Seat { src: std::mem::take(&mut self.src), src_name: std::mem::take(&mut self.src_name), name: std::mem::take(&mut self.name), group: std::mem::take(&mut self.group), port: self.port, sender: self.sender, ..Default::default() };
    }
    /// Gives the seat's address as parse_addr reads it: "@own", "mxl:<flow id>" or "<group>:<port>" (also for a
    /// Discovery stream), and "/<sender>" when the seat keeps one person's lines; "" for an empty seat. Why: the face
    /// shows it and gives it back to the keyboard; the API and the devices list give it.
    pub(crate) fn addr(&self) -> String {
        let base = if self.src == OWN || self.mxl_id().is_some() {
            self.src.clone()
        } else if !self.group.is_empty() {
            format!("{}:{}", self.group, self.port)
        } else {
            String::new()
        };
        match self.sender {
            Some(s) if !base.is_empty() => format!("{base}/{}", hex(s)),
            _ => base,
        }
    }
    /// Gives the MXL flow id of an MXL seat. Why: the chat loop reads it, and the network loop leaves it out.
    pub(crate) fn mxl_id(&self) -> Option<&str> {
        self.src.strip_prefix(MXL).filter(|id| !id.is_empty())
    }
    /// Tells if the seat listens to someone (a group, or an MXL flow). Why: an empty seat reads nothing.
    pub(crate) fn taken(&self) -> bool {
        !self.group.is_empty() || self.mxl_id().is_some()
    }
    /// Gives the name that the face shows: the label, else the talker's name, else the source. Why: the log too.
    pub(crate) fn shown(&self) -> String {
        [&self.name, &self.talker, &self.src_name].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default()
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
    seq: u32,
    lines: VecDeque<Line>,
    /// The lines that repeat: (seq, UDW, sends left).
    outbox: VecDeque<(u32, Vec<u8>, u8)>,
    said: String,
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
            seq: utc_ms() as u32,
            lines: VecDeque::new(),
            outbox: VecDeque::new(),
            said: String::new(),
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
        self.seq = self.seq.wrapping_add(1);
        let now = utc_ms();
        let udw = encode_marked(&TimedRecord { sender, sequence: self.seq, time_milliseconds: now, name: name.to_string(), text: text.to_string() }, mark);
        let text = decode(&udw).map(|m| m.text).unwrap_or_default();
        self.outbox.push_back((self.seq, udw, REPEATS));
        self.said = text.clone();
        let at = now as f64 / 1000.0;
        Line { at, tc: tc_of_ms(now), heard: at, seat: 0, sender, name: cut(name, MAXIMUM_NAME_BYTES).to_string(), text, seq: self.seq, mark: mark.clone() }
    }

    /// Gives the ANC packets of one send: each line that repeats (one send less), else a presence packet when
    /// `presence`. Why: the chat thread sends them in one RTP packet.
    fn frame(&mut self, presence: bool) -> Vec<AncPacket> {
        let pkt = |udw: Vec<u8>| AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw };
        let mut out = Vec::new();
        for (_, udw, left) in self.outbox.iter_mut() {
            out.push(pkt(udw.clone()));
            *left -= 1;
        }
        self.outbox.retain(|(_, _, left)| *left > 0);
        if out.is_empty() && presence {
            out.push(pkt(encode(&TimedRecord { sender: self.sender, sequence: self.seq, time_milliseconds: utc_ms(), name: self.name.clone(), text: String::new() })));
        }
        out
    }

    /// Gives my ANC address, "<my group>:5040/<my sender>". Why: the other people type it into one of their seats.
    fn addr(&self) -> String {
        format!("{}:{DEFAULT_PORT}/{}", chat_group(), hex(self.sender))
    }

    /// Keeps a line in memory (the last 200). Why: the face shows the last lines.
    fn keep(&mut self, l: Line) {
        self.lines.push_back(l);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }
}

/// Gives the room (made on the first call). Why: the Tap has one M5040T. All threads and the API find it here.
pub(crate) fn room() -> &'static Mutex<Room> {
    static R: OnceLock<Mutex<Room>> = OnceLock::new();
    R.get_or_init(|| {
        let h = wbs_sdp::host_name();
        Mutex::new(Room::new(if h.is_empty() { "ME".into() } else { h.to_uppercase() }))
    })
}

/// Increases each time that the seats must join again. Why: the chat thread compares it to its own count.
static SEAT_GEN: AtomicU64 = AtomicU64::new(0);

/// Takes one chat message on a seat. Another person's message (the seat keeps one sender), a presence packet or a
/// repeat gives None; a new line gives the Line, stamped with the sender's TIME (else `now`, when it was heard).
///
/// Why: each seat drops the repeats by the sender and the sequence, and shows only its person's lines.
fn hear(seat: &mut Seat, idx: usize, m: TimedRecord, now: f64) -> Option<Line> {
    if seat.sender.is_some_and(|s| s != m.sender) {
        return None;
    }
    seat.packets += 1;
    seat.last_at = now;
    seat.heard_sender = Some(m.sender);
    if !m.name.is_empty() {
        seat.talker = m.name.clone();
    }
    if m.text.is_empty() || seat.seen.contains(&(m.sender, m.sequence)) {
        return None;
    }
    seat.seen.push_back((m.sender, m.sequence));
    while seat.seen.len() > SEEN {
        seat.seen.pop_front();
    }
    seat.lines += 1;
    seat.line_at = now;
    seat.last_line = m.text.clone();
    let (at, tc) = if m.time_milliseconds > 0 { (m.time_milliseconds as f64 / 1000.0, tc_of_ms(m.time_milliseconds)) } else { (now, tc_of_ms((now * 1000.0) as u64)) };
    Some(Line { at, tc, heard: now, seat: idx + 1, sender: m.sender, name: if seat.name.is_empty() { m.name } else { seat.name.clone() }, text: m.text, seq: m.sequence, mark: Mark::default() })
}

/// Reads one datagram on a seat: the RTP header, each ANC packet, each 50 / 02 chat line. Gives the new lines.
///
/// Why: the tests read a datagram as the chat thread does (rtp_packets, then hear_all).
#[cfg(test)]
fn take(b: &[u8], seat: &mut Seat, idx: usize, now: f64) -> Vec<Line> {
    hear_all(&rtp_packets(b), seat, idx, now)
}

/// Gives the chat packets of one RTP datagram. Why: a network seat reads them, and writes them to its MXL flow.
pub(crate) fn rtp_packets(b: &[u8]) -> Vec<AncPacket> {
    st2110_40::parse_rtp(b).map(|(_, _, _, _, _, body)| chat_packets(body)).unwrap_or_default()
}

/// Takes chat packets on a seat and gives the new lines. Why: the network and the MXL seats share it.
pub(crate) fn hear_all(pkts: &[AncPacket], seat: &mut Seat, idx: usize, now: f64) -> Vec<Line> {
    pkts.iter().filter_map(|p| decode(&p.udw).and_then(|m| hear(seat, idx, m, now)).map(|l| Line { mark: mark(&p.udw), ..l })).collect()
}

/// Gives the TC100 UTC timecode of a time (UTC milliseconds since 1970), as the TCG labels it. Why: each line of the
/// log and the transcript starts with the timecode of the line's TIME.
fn tc_of_ms(ms: u64) -> String {
    crate::tc100((ms % 86_400_000) * FPS / 1000).to_string()
}

/// Gives the path of the transcript, anc-chat.jsonl beside the Tap's log. Why: every line is kept there.
pub(crate) fn transcript_path() -> PathBuf {
    wbs_log::log_path().with_file_name("anc-chat.jsonl")
}

/// Adds one line to a transcript file (one JSON object a line). Why: the whole chat stays after a restart.
fn append(path: &Path, l: &Line) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", l.json())
}

/// Logs a new line once: the Tap's log and the transcript. Why: every line is logged (the issue).
fn record(l: &Line) {
    if l.mark.spoken {
        return; // What was said stays in memory only (direct.rs).
    }
    wbs_log::info("anc-chat", &log_text(l));
    if let Err(e) = append(&transcript_path(), l) {
        wbs_log::warn("anc-chat", &format!("could not write {}: {e}", transcript_path().display()));
    }
}

/// Gives the label of an MXL data flow from a list of `data_flows`, else "MXL <first 8 of the id>".
/// Why: a seat on an MXL flow shows its label.
fn mxl_label(sources: &[Value], id: &str) -> String {
    sources
        .iter()
        .find(|f| f["id"].as_str() == Some(id))
        .and_then(|f| f["label"].as_str())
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
/// key; then "/<sender>" (1 to 8 hex digits) keeps only that person's lines. Letters may be in either case (the dot
/// keyboard types capitals). A "/…" after a Discovery key stays part of the key.
///
/// Why: the owner (2026-12-14): each seat is set by an ANC address, or by a pointer to a flow to read.
pub(crate) fn parse_addr(s: &str) -> Result<(Target, Option<u32>), String> {
    let t = s.trim();
    let (base, sender) = match t.rsplit_once('/') {
        Some((b, h)) if (1..=8).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit()) => (b.trim(), u32::from_str_radix(h, 16).ok()),
        _ => (t, None),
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
    } else if let Ok(a) = base.parse::<SocketAddrV4>() {
        if a.port() == 0 {
            return Err("port 1 … 65535".into());
        }
        Target::Net(*a.ip(), a.port())
    } else if let Ok(ip) = base.parse::<Ipv4Addr>() {
        Target::Net(ip, DEFAULT_PORT)
    } else {
        // Not an address: the whole text is a Discovery key.
        return Ok((Target::Key(t.to_string()), None));
    };
    let sender = if target == Target::Empty { None } else { sender };
    Ok((target, sender))
}

/// Points a seat at a target. `sources` are the MXL data flows of the last look. Why: seat_post sets a seat from an
/// address or from a pick in the face's list through it.
fn seat_set(s: &mut Seat, target: Target, sources: &[Value]) -> Result<(), String> {
    match target {
        Target::Empty => {
            s.src.clear();
            s.src_name.clear();
            s.group.clear();
            s.sender = None;
        }
        Target::Mxl(id) => {
            // An MXL data flow on this machine: its label from the last look, else the id.
            s.src_name = mxl_label(sources, &id);
            s.src = format!("{MXL}{id}");
            s.group.clear();
        }
        Target::Own => {
            s.src = OWN.into();
            s.src_name = "THIS TAP".into();
            s.group = dest().to_string();
            s.port = DEFAULT_PORT;
        }
        Target::Net(g, p) => {
            s.src.clear();
            s.src_name.clear();
            s.group = g.to_string();
            s.port = p;
        }
        Target::Key(src) => {
            let found = receiver::anc_sources().into_iter().find(|x| x["key"].as_str() == Some(&src) || x["name"].as_str() == Some(&src));
            let found = found.ok_or_else(|| format!("no ST 2110-40 stream {src} heard"))?;
            let (g, p) = receiver::sdp_destination(found["sdp"].as_str().unwrap_or_default()).ok_or("its SDP has no group and port")?;
            s.src = found["key"].as_str().unwrap_or(&src).to_string();
            s.src_name = found["name"].as_str().unwrap_or(&src).to_string();
            s.group = g.to_string();
            s.port = p;
        }
    }
    Ok(())
}

/// Sets one seat from a POST object: addr (an address, see parse_addr), or src (a Discovery key, OWN,
/// "mxl:<flow id>", or "" = empty), sender (8 hex digits, "" = anyone), name (the seat's label), group, port.
/// `sources` are the MXL data flows of the last look.
///
/// Why: the face sets a seat by a typed address or a pick in its list, and a script can give a group and port.
pub(crate) fn seat_post(s: &mut Seat, o: &Map<String, Value>, sources: &[Value]) -> Result<bool, String> {
    let mut rejoin = false;
    if let Some(v) = o.get("name").and_then(Value::as_str) {
        s.name = cut(v.trim(), MAXIMUM_NAME_BYTES).to_string();
    }
    if let Some(a) = o.get("addr").and_then(Value::as_str) {
        let (target, sender) = parse_addr(a)?;
        seat_set(s, target, sources)?;
        if !s.src.is_empty() || !s.group.is_empty() {
            s.sender = sender;
        }
        rejoin = true;
    } else if let Some(src) = o.get("src").and_then(Value::as_str) {
        let target = if src.is_empty() {
            Target::Empty
        } else if src == OWN {
            Target::Own
        } else if let Some(id) = src.strip_prefix(MXL).filter(|id| !id.is_empty()) {
            Target::Mxl(id.to_string())
        } else {
            Target::Key(src.to_string())
        };
        seat_set(s, target, sources)?;
        // A pick from the list is a new talker: the person a typed address kept goes (a "sender" below sets one).
        s.sender = None;
        rejoin = true;
    }
    if let Some(v) = o.get("sender").and_then(Value::as_str) {
        let v = v.trim();
        s.sender = if v.is_empty() { None } else { Some(u32::from_str_radix(v, 16).map_err(|_| format!("sender {v}: 8 hex digits"))?) };
        rejoin = true;
    }
    if let Some(v) = o.get("group").and_then(Value::as_str) {
        if v.trim().is_empty() {
            s.group.clear();
        } else {
            let ip: Ipv4Addr = v.trim().parse().map_err(|_| format!("group {v}: not an IPv4 address"))?;
            s.group = ip.to_string();
        }
        s.src.clear();
        s.src_name.clear();
        rejoin = true;
    }
    if let Some(p) = o.get("port").and_then(Value::as_u64) {
        s.port = u16::try_from(p).ok().filter(|p| *p > 0).ok_or("port 1 … 65535")?;
        rejoin = true;
    }
    if rejoin {
        s.clear();
    }
    Ok(rejoin)
}

/// Applies the `chat` object of POST /api/anc: {enable, name, mxl, seats: [{src, name, group, port} | null, …],
/// line, clear}. A line turns the room on. Why: the face, the parameters and the scripts change the room through it.
pub(crate) fn chat_post(o: &Map<String, Value>) -> Result<(), String> {
    let said = {
        let mut r = lock(room());
        if let Some(v) = o.get("name").and_then(Value::as_str) {
            let v = cut(v.trim(), MAXIMUM_NAME_BYTES);
            if !v.is_empty() {
                r.name = v.to_string();
            }
        }
        if let Some(seats) = o.get("seats").and_then(Value::as_array) {
            if seats.len() > SEATS {
                return Err(format!("{SEATS} seats at most"));
            }
            let mut rejoin = false;
            let sources = r.mxl_sources.clone();
            for (i, s) in seats.iter().enumerate() {
                if let Some(s) = s.as_object() {
                    rejoin |= seat_post(&mut r.seats[i], s, &sources)?;
                }
            }
            if rejoin {
                SEAT_GEN.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(v) = o.get("enable").and_then(Value::as_bool) {
            r.enable = v;
            if !v {
                r.outbox.clear();
            }
            SEAT_GEN.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(v) = o.get("mxl").and_then(Value::as_bool) {
            r.mxl = v;
            r.mxl_error.clear();
        }
        if o.get("clear").and_then(Value::as_bool) == Some(true) {
            r.lines.clear();
            r.seats.iter_mut().for_each(Seat::clear);
        }
        match o.get("line").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => {
                if !r.enable {
                    r.enable = true;
                    SEAT_GEN.fetch_add(1, Ordering::Relaxed);
                }
                let l = r.say(text);
                r.keep(l.clone());
                SAY_NOW.store(true, Ordering::Relaxed);
                Some(l)
            }
            None => None,
        }
    };
    if let Some(l) = said {
        record(&l);
    }
    Ok(())
}

/// Says a reply of a turret or panel in the room: it goes out on my group and my MXL flow as my own lines do, under the
/// panel's sender and name. A reply turns the room on, as a typed line does. Gives the line and its UDW.
///
/// Why: the panels' overlay replies to the production and to the group (user, 2026-12-16). One outbox sends it all.
pub(crate) fn reply(sender: u32, name: &str, text: &str, mark: &Mark) -> (Line, Vec<u8>) {
    let (l, udw, heard) = {
        let mut r = lock(room());
        if !r.enable {
            r.enable = true;
            SEAT_GEN.fetch_add(1, Ordering::Relaxed);
        }
        let l = r.say_as(sender, name, text, mark);
        let udw = r.outbox.back().map(|o| o.1.clone()).unwrap_or_default();
        // A seat on this Tap's own room hears the line from the wire, keeps it and logs it: not two times.
        let heard = r.seats.iter().any(|s| s.src == OWN && s.sender.is_none_or(|x| x == sender));
        if !heard {
            r.keep(l.clone());
        }
        (l, udw, heard)
    };
    SAY_NOW.store(true, Ordering::Relaxed);
    if !heard {
        record(&l);
    }
    (l, udw)
}

/// Gives if the room is on, and the lines that it keeps. Why: the M5040R's log (panels.rs) has the room's lines too.
pub(crate) fn heard_lines() -> (bool, Vec<Line>) {
    let r = lock(room());
    (r.enable, r.lines.iter().cloned().collect())
}

/// Gives the MXL data flows of the last look. Why: a panel's address can point to one, and its overlay lists them.
pub(crate) fn mxl_sources() -> Vec<Value> {
    lock(room()).mxl_sources.clone()
}

/// Opens a seat's socket (receiver::in_socket: joined on each interface) and makes it non-blocking.
///
/// Why: one thread reads the five seats in turn.
pub(crate) fn seat_socket(group: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let s = receiver::in_socket(group, port)?;
    s.set_nonblocking(true)?;
    Ok(s)
}

/// Writes one grain to one of the room's MXL flows (seat 0 = me) when MXL is on and libmxl is loaded, and keeps the
/// flow id, the count or the error. The write is outside the room's lock (in a Tap of one process per job it is a
/// call to the mxl-sdk process). Why: each talker's chat ANC is also an MXL flow.
fn mxl_write(seat: usize, pkts: &[AncPacket]) {
    mxl_write_in(room(), services::mxl_sdk(), seat, pkts);
}

/// Writes one grain of `room` through `sdk` (see mxl_write). Why: the test gives its own room and SDK.
fn mxl_write_in(room: &Mutex<Room>, sdk: &dyn services::MxlSdk, seat: usize, pkts: &[AncPacket]) {
    let label = {
        let r = lock(room);
        if !r.mxl || !r.mxl_loaded || pkts.is_empty() {
            return;
        }
        if seat == 0 {
            format!("M5040T {}", r.name)
        } else {
            let st = &r.seats[seat - 1];
            format!("M5040T SEAT {} {}", seat + 1, [st.shown(), st.group.clone()].into_iter().find(|x| !x.is_empty()).unwrap_or_default())
        }
    };
    let res = sdk.data_write(&mxl_key(seat), &label, &grain_of(pkts));
    let mut r = lock(room);
    match res {
        Ok(id) => {
            r.mxl_grains += 1;
            r.mxl_error.clear();
            if seat == 0 {
                r.mxl_flow = id;
            } else {
                r.seats[seat - 1].mxl_flow = id;
            }
        }
        Err(e) => r.mxl_error = e,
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
        let r = lock(room);
        if !r.mxl_loaded {
            return all;
        }
        r.seats.iter().enumerate().filter_map(|(i, s)| s.mxl_id().map(|id| (i, id.to_string(), s.mxl_last))).collect()
    };
    for (i, id, last) in want {
        let res = sdk.data_read(&id, last);
        let now = wbs_common::now_f64();
        let new = {
            let mut r = lock(room);
            // The seat may have changed while the read ran.
            if r.seats[i].mxl_id() != Some(id.as_str()) {
                continue;
            }
            let mut lines = Vec::new();
            match res {
                Ok((head, grains)) => {
                    let seat = &mut r.seats[i];
                    seat.mxl_last = head;
                    seat.mxl_flow = id.clone();
                    seat.error.clear();
                    for g in grains {
                        lines.extend(hear_all(&grain_packets(&g), seat, i, now));
                    }
                }
                Err(e) => r.seats[i].error = e,
            }
            for l in &lines {
                r.keep(l.clone());
            }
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
    let mut r = lock(room);
    r.mxl_loaded = loaded;
    r.mxl_sources = flows;
}

/// Sends the repeating lines and the presence, reads the seats and writes the MXL flows, while the room is on.
///
/// Why: this thread is the room. It joins the seats again when SEAT_GEN changes.
pub(crate) fn chat_loop() {
    let mut out: Option<UdpSocket> = None;
    let mut socks: Vec<Option<UdpSocket>> = (0..SEATS).map(|_| None).collect();
    let mut joined = u64::MAX;
    let mut buf = vec![0u8; 9000];
    let (mut rtp_seq, ssrc) = (0u16, wbs_sdp::fnv(&format!("adc40-{}", wbs_net::host_v4())));
    let mut last_tick = Instant::now();
    let mut last_presence: Option<Instant> = None;
    let mut last_scan: Option<Instant> = None;
    loop {
        // The MXL look runs while the room is off too: the seat menu lists the MXL flows.
        if last_scan.is_none_or(|t| t.elapsed() >= MXL_SCAN) {
            last_scan = Some(Instant::now());
            mxl_scan();
        }
        if !lock(room()).enable {
            out = None;
            socks.iter_mut().for_each(|s| *s = None);
            joined = u64::MAX;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let gen_now = SEAT_GEN.load(Ordering::Relaxed);
        if gen_now != joined {
            joined = gen_now;
            let want: Vec<Option<(Ipv4Addr, u16)>> = lock(room()).seats.iter().map(|s| s.group.parse().ok().map(|g| (g, s.port))).collect();
            for (i, w) in want.into_iter().enumerate() {
                socks[i] = None;
                let Some((g, p)) = w else { continue };
                match seat_socket(g, p) {
                    Ok(s) => {
                        socks[i] = Some(s);
                        lock(room()).seats[i].error.clear();
                    }
                    Err(e) => lock(room()).seats[i].error = format!("join {g}:{p}: {e}"),
                }
            }
        }
        // Read each network seat until it is empty; its chat packets also go to its MXL flow.
        for (i, s) in socks.iter().enumerate() {
            let Some(s) = s else { continue };
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                let now = wbs_common::now_f64();
                let pkts = rtp_packets(&buf[..n]);
                if pkts.is_empty() {
                    continue;
                }
                let new = {
                    let mut r = lock(room());
                    let lines = hear_all(&pkts, &mut r.seats[i], i, now);
                    for l in &lines {
                        r.keep(l.clone());
                    }
                    lines
                };
                new.iter().for_each(record);
                mxl_write(i + 1, &pkts);
            }
        }
        // Each TICK: read the MXL seats, then send my frame to the network (unless the install profile allows no
        // transmitter) and to my MXL flow.
        // A line just said goes out at once (the owner: Enter, and it goes out over ANC at once).
        if last_tick.elapsed() >= TICK || SAY_NOW.swap(false, Ordering::Relaxed) {
            last_tick = Instant::now();
            mxl_read_seats();
            let presence = last_presence.is_none_or(|t| t.elapsed() >= PRESENCE);
            let pkts = lock(room()).frame(presence);
            if !pkts.is_empty() {
                if presence {
                    last_presence = Some(Instant::now());
                }
                if wbs_common::profile::refuse_transmit().is_none() {
                    if out.is_none() {
                        out = wbs_anc_wire::out_socket().map_err(|e| lock(room()).error = format!("socket: {e}")).ok();
                    }
                    if let Some(s) = out.as_ref() {
                        let ts = ((wbs_common::current_tai_ns() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
                        let mut p = st2110_40::rtp_header(true, PT, rtp_seq, ts, ssrc).to_vec();
                        p.extend_from_slice(&st2110_40::payload(0, 0, &pkts));
                        rtp_seq = rtp_seq.wrapping_add(1);
                        let res = s.send_to(&p, SocketAddrV4::new(dest(), DEFAULT_PORT));
                        let mut r = lock(room());
                        match res {
                            Ok(_) => {
                                r.sent += 1;
                                r.error.clear();
                            }
                            Err(e) => r.error = format!("send to {}:{DEFAULT_PORT}: {e}", dest()),
                        }
                    }
                }
                mxl_write(0, &pkts);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Gives the room's SDP (ST 2110-40, DID_SDID={0x50,0x02}). Why: Discovery announces it, so that other rooms find it.
fn chat_sdp(name: &str) -> String {
    let host = wbs_net::host_v4();
    let grp = chat_group();
    let sess = wbs_sdp::fnv(&format!("chat{grp}{DEFAULT_PORT}"));
    let refclk = wbs_net::refclk(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {sess} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040T ANC chat room: chat lines as ST 2110-40 ancillary data (DID 50 / SDID 02)\r\n\
         c=IN IP4 {grp}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {DEFAULT_PORT} RTP/AVP {PT}\r\nc=IN IP4 {grp}/32\r\n\
         a=source-filter: incl IN IP4 {grp} {host}\r\na=rtpmap:{PT} smpte291/90000\r\na=fmtp:{PT} DID_SDID={{0x50,0x02}};exactframerate={FPS}\r\n\
         a=ts-refclk:{refclk}\r\na=mediaclk:direct=0\r\n",
    )
}

/// Gives the room's announcement to Discovery. There is none while the room is off, or while the install profile
/// allows no transmitter. Why: a POST, the start, the SAP thread and a change of the profile make it current.
pub(crate) fn announce() {
    let (on, name) = {
        let r = lock(room());
        (r.enable, r.name.clone())
    };
    let outs = if on && wbs_common::profile::refuse_transmit().is_none() {
        let s = format!("{name} CHAT");
        vec![json!({"id": "anc-adc40", "name": s, "from": "", "src": "M5040T", "sdp": chat_sdp(&s), "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned(OWNER, outs);
}

/// Gives the room's part of GET /api/anc. Why: the face draws the M5040T from it.
pub(crate) fn chat_json() -> Value {
    chat_json_of(&lock(room()))
}

/// Gives the API part of a room (see chat_json). Why: the tests read their own rooms.
fn chat_json_of(r: &Room) -> Value {
    let now = wbs_common::now_f64();
    let age = |t: f64| if t > 0.0 { ((now - t) * 10.0).round() / 10.0 } else { -1.0 };
    json!({
        "enable": r.enable, "name": r.name, "line": r.said, "group": chat_group().to_string(), "port": DEFAULT_PORT,
        // My address (what the other people type into a seat) and my SENDER id.
        "addr": r.addr(), "sender": hex(r.sender),
        "dest": format!("{}:{DEFAULT_PORT}", dest()), "sent": r.sent, "error": r.error, "rate": TC_NAME,
        "refused": wbs_common::profile::refuse_transmit(),
        // MXL: `mxl` is the setting; `mxl_on` = it writes (the setting and libmxl loaded).
        "mxl": r.mxl, "mxl_on": r.mxl && r.mxl_loaded, "mxl_loaded": r.mxl_loaded, "mxl_flow": r.mxl_flow,
        "mxl_grains": r.mxl_grains, "mxl_error": r.mxl_error,
        "mxl_sources": r.mxl_sources.iter().map(|f| json!({"key": format!("{MXL}{}", f["id"].as_str().unwrap_or_default()), "name": f["label"], "protocol": "MXL"})).collect::<Vec<_>>(),
        "transcript": transcript_path().display().to_string(),
        "seats": r.seats.iter().map(|s| json!({
            "src": s.src, "src_name": s.src_name, "name": s.name, "talker": s.talker, "shown": s.shown(),
            "group": s.group, "port": s.port, "packets": s.packets, "lines": s.lines,
            "age_s": age(s.last_at), "line_age_s": age(s.line_at), "last_line": s.last_line, "error": s.error,
            "kind": if s.mxl_id().is_some() { "mxl" } else if s.group.is_empty() { "" } else { "net" }, "mxl_flow": s.mxl_flow,
            // The address as typed (parse_addr), the person it keeps ("" = anyone) and the sender last heard.
            "addr": s.addr(), "sender": s.sender.map(hex).unwrap_or_default(), "heard_sender": s.heard_sender.map(hex).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "lines": r.lines.iter().rev().take(SHOWN).rev().map(Line::json).collect::<Vec<_>>(),
    })
}

/// Gives the settings that anc.json keeps: on, my name and the seats. Why: store.rs saves them.
pub(crate) fn save_json(r: &Room) -> Value {
    json!({
        "enable": r.enable, "name": r.name, "mxl": r.mxl,
        "seats": r.seats.iter().map(seat_json).collect::<Vec<_>>(),
    })
}

/// Gives the saved settings of one seat. Why: the room's seats and the panels' receivers keep the same fields.
pub(crate) fn seat_json(s: &Seat) -> Value {
    json!({"src": s.src, "src_name": s.src_name, "name": s.name, "group": s.group, "port": s.port, "sender": s.sender.map(hex).unwrap_or_default()})
}

/// Reads the saved settings into a room. A seat keeps its group and port as saved (Discovery may not have heard
/// the stream yet), or its MXL flow, and the person it keeps. A bad group or port leaves the seat empty. MXL is on unless saved off. Why: store.rs loads them at the start.
pub(crate) fn load_json(r: &mut Room, v: &Value) {
    if let Some(n) = v["name"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
        r.name = cut(n, MAXIMUM_NAME_BYTES).to_string();
    }
    r.enable = v["enable"].as_bool().unwrap_or(false);
    r.mxl = v["mxl"].as_bool().unwrap_or(true);
    for (seat, o) in r.seats.iter_mut().zip(v["seats"].as_array().into_iter().flatten()) {
        *seat = seat_load(o);
    }
    SEAT_GEN.fetch_add(1, Ordering::Relaxed);
}

/// Reads the saved settings of one seat (see load_json). Why: the panels' receivers load the same fields.
pub(crate) fn seat_load(o: &Value) -> Seat {
    let st = |o: &Value, k: &str| o[k].as_str().unwrap_or_default().to_string();
    let group = st(o, "group");
    let port = o["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0);
    let mxl = st(o, "src").strip_prefix(MXL).is_some_and(|id| !id.is_empty());
    let ok = mxl || (group.parse::<Ipv4Addr>().is_ok() && port.is_some());
    Seat {
        src: if ok { st(o, "src") } else { String::new() },
        src_name: if ok { st(o, "src_name") } else { String::new() },
        name: cut(&st(o, "name"), MAXIMUM_NAME_BYTES).to_string(),
        group: if ok && !mxl { group } else { String::new() },
        port: port.unwrap_or(DEFAULT_PORT),
        sender: if ok { u32::from_str_radix(o["sender"].as_str().unwrap_or_default(), 16).ok() } else { None },
        ..Default::default()
    }
}

/// Gives the room as a device of the plugin: where it sends, what each seat reads, and the MXL flows it writes.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let r = lock(room());
    let gp = format!("{}:{DEFAULT_PORT}", chat_group());
    wbs_plugin::Device {
        id: "adc-40".into(),
        label: "M5040T".into(),
        kind: "anc-chat".into(),
        on: r.enable,
        reads: if r.enable { r.seats.iter().filter(|s| s.taken()).map(Seat::addr).collect() } else { Vec::new() },
        writes: std::iter::once(&r.mxl_flow).chain(r.seats.iter().filter(|s| s.mxl_id().is_none()).map(|s| &s.mxl_flow)).filter(|f| !f.is_empty()).cloned().collect(),
        endpoints: vec!["/api/anc#chat".into()],
        extra: json!({"group": chat_group().to_string(), "port": DEFAULT_PORT, "group_port": gp, "dest": format!("{}:{DEFAULT_PORT}", dest()), "name": r.name, "enabled": r.enable, "sent": r.sent, "error": r.error, "mxl": r.mxl && r.mxl_loaded, "mxl_flow": r.mxl_flow}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_anc_wire::{tag, FIXED, FORMAT};

    /// Gives a chat line from BOB (sender 0xB0B), said at 13:45:07.870 UTC on 2026-12-14.
    fn bob(seq: u32, text: &str) -> TimedRecord {
        TimedRecord { sender: 0xB0B, sequence: seq, time_milliseconds: 1_797_255_907_870, name: "BOB".into(), text: text.into() }
    }

    #[test]
    fn a_line_is_metadata_fields_and_round_trips_with_utf8() {
        let m = TimedRecord { sender: 0xDEAD_BEEF, sequence: 70_000, time_milliseconds: 1_797_255_907_870, name: "ANTHONY".into(), text: "Café ☕ on air".into() };
        let b = encode(&m);
        // The format byte, then each field as tag, length, value.
        assert_eq!(b[0], FORMAT);
        assert_eq!(&b[1..7], &[tag::SENDER, 4, 0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(&b[7..13], &[tag::SEQUENCE, 4, 0, 1, 0x11, 0x70]);
        assert_eq!(&b[13..15], &[tag::TIME, 8]);
        assert_eq!(u64::from_be_bytes(b[15..23].try_into().unwrap()), 1_797_255_907_870);
        assert_eq!(&b[23..25], &[tag::NAME, 7]);
        assert_eq!(&b[25..32], b"ANTHONY");
        assert_eq!(&b[32..34], &[tag::TEXT, "Café ☕ on air".len() as u8]);
        assert_eq!(&b[34..], "Café ☕ on air".as_bytes(), "the text is a field, not the whole UDW");
        assert_eq!(decode(&b), Some(m));
    }

    #[test]
    fn a_record_built_by_hand_decodes_and_bad_ones_do_not() {
        // Fields in another order and a tag that this reader does not know (9): it is skipped.
        let mut b = vec![FORMAT, tag::NAME, 3, b'B', b'O', b'B', 9, 2, 0xAA, 0xBB, tag::SEQUENCE, 4, 0, 0, 0, 5, tag::SENDER, 4, 0, 0, 0x0B, 0x0B];
        b.extend_from_slice(&[tag::TEXT, 2, b'H', b'I']);
        assert_eq!(decode(&b), Some(TimedRecord { sender: 0xB0B, sequence: 5, time_milliseconds: 0, name: "BOB".into(), text: "HI".into() }), "no TIME: 0");
        // A presence record: no TEXT field.
        let p = encode(&bob(5, ""));
        assert_eq!(decode(&p).unwrap().text, "");
        assert_eq!(decode(&[]), None, "empty");
        assert_eq!(decode(&[2, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "another format");
        assert_eq!(decode(&[FORMAT, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "no SENDER");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 4, 0, 0, 0, 1]), None, "no SEQ");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 2, 0, 1, tag::SEQUENCE, 4, 0, 0, 0, 1]), None, "a SENDER of 2 bytes");
        assert_eq!(decode(&[FORMAT, tag::SENDER, 4, 0, 0, 0, 1, tag::SEQUENCE, 4, 0, 0, 0, 1, tag::TEXT, 9, b'A']), None, "a field past the end");
        // Slice 1's plain UDW (seq, name length, name, text) is not a record.
        assert_eq!(decode(&[2, 1, 3, b'B', b'O', b'B', b'H', b'I']), None);
    }

    #[test]
    fn a_long_line_is_cut_to_255_bytes_on_a_character() {
        let long = "é".repeat(300);
        let b = encode(&TimedRecord { text: long.clone(), name: "ME".into(), ..bob(1, "") });
        assert_eq!(b.len(), 255, "the whole UDW fills 255 bytes, even");
        let m = decode(&b).unwrap();
        assert!(m.text.chars().all(|c| c == 'é'), "no character cut in half");
        assert_eq!(m.text.len(), 255 - FIXED - 2);
        let b = encode(&TimedRecord { name: "N".repeat(80), ..bob(1, "x") });
        assert_eq!(decode(&b).unwrap().name.len(), MAXIMUM_NAME_BYTES);
        let b = encode(&TimedRecord { name: "N".repeat(80), ..bob(1, &long) });
        assert!(b.len() <= 255, "{} bytes", b.len());
        // Through the ANC packet and back: ST 291 carries all 255 bytes.
        let p = st2110_40::payload(0, 0, &[AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw: encode(&TimedRecord { text: long, ..bob(7, "") }) }]);
        let back = st2110_40::parse_payload(&p).unwrap();
        assert!(back.packets[0].checksum_ok);
        let m = decode(&back.packets[0].packet.udw).unwrap();
        assert_eq!((m.sender, m.sequence, m.name.as_str()), (0xB0B, 7, "BOB"));
    }

    #[test]
    fn repeats_and_presence_are_not_new_lines() {
        let mut s = Seat::default();
        assert!(hear(&mut s, 1, bob(4, ""), 1.0).is_none(), "presence");
        assert_eq!(s.shown(), "BOB", "presence names the seat");
        let l = hear(&mut s, 1, bob(5, "HI"), 1.0).unwrap();
        assert_eq!((l.seat, l.name.as_str(), l.text.as_str(), l.sender), (2, "BOB", "HI", 0xB0B));
        assert_eq!((l.at, l.tc.as_str(), l.heard), (1_797_255_907.87, "13:45:07:87", 1.0), "stamped with the sender's TIME");
        for _ in 0..9 {
            assert!(hear(&mut s, 1, bob(5, "HI"), 1.1).is_none(), "a repeat");
        }
        assert!(hear(&mut s, 1, bob(6, "HI"), 1.2).is_some(), "the same text again is a new line");
        // Another person with the same sequence on the same address is not a repeat.
        assert!(hear(&mut s, 1, TimedRecord { sender: 0xA1A, name: "AL".into(), ..bob(6, "HI") }, 1.3).is_some());
        assert_eq!((s.lines, s.packets), (3, 13));
    }

    #[test]
    fn a_seat_with_a_sender_shows_only_that_persons_lines() {
        let mut s = Seat { sender: Some(0xB0B), ..Default::default() };
        assert!(hear(&mut s, 0, TimedRecord { sender: 0xA1A, name: "AL".into(), ..bob(1, "NOT FOR THIS SEAT") }, 1.0).is_none());
        assert_eq!((s.packets, s.shown().as_str()), (0, ""), "the other person is not counted and does not name the seat");
        assert_eq!(hear(&mut s, 0, bob(2, "FOR THIS SEAT"), 1.0).unwrap().text, "FOR THIS SEAT");
    }

    #[test]
    fn a_seat_is_set_by_an_anc_address_or_a_flow_pointer() {
        use Target::*;
        let p = |s: &str| parse_addr(s).unwrap();
        assert_eq!(p("239.40.7.2:5041"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5041), None));
        assert_eq!(p(" 239.40.7.2 "), (Net(Ipv4Addr::new(239, 40, 7, 2), DEFAULT_PORT), None), "the port 5040 when left out");
        assert_eq!(p("239.40.7.2:5040/00000B0B"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5040), Some(0xB0B)));
        assert_eq!(p("239.40.7.2/b0b"), (Net(Ipv4Addr::new(239, 40, 7, 2), 5040), Some(0xB0B)), "small letters, short");
        assert_eq!(p("MXL:4D584C00-0000-8000-8000-000000000001"), (Mxl("4d584c00-0000-8000-8000-000000000001".into()), None), "the dot keyboard types capitals");
        assert_eq!(p("mxl:abc/DEADBEEF"), (Mxl("abc".into()), Some(0xDEAD_BEEF)));
        assert_eq!(p("@OWN"), (Own, None));
        assert_eq!(p("THIS TAP/12"), (Own, Some(0x12)));
        assert_eq!((p(""), p("NONE/12")), ((Empty, None), (Empty, None)));
        assert_eq!(p("sap:abc/def"), (Key("sap:abc/def".into()), None), "a / after a key stays in the key");
        assert!(parse_addr("239.40.7.2:0").is_err() && parse_addr("mxl:").is_err());
        // Through the POST: the seat takes the address and gives it back the same.
        let mut s = Seat { port: DEFAULT_PORT, ..Default::default() };
        let post = |s: &mut Seat, v: Value| seat_post(s, v.as_object().unwrap(), &[]);
        assert!(post(&mut s, json!({"addr": "239.40.7.2:5040/B0B", "name": "PRODUCER"})).unwrap());
        assert_eq!((s.group.as_str(), s.port, s.sender, s.name.as_str(), s.taken()), ("239.40.7.2", 5040, Some(0xB0B), "PRODUCER", true));
        assert_eq!(s.addr(), "239.40.7.2:5040/00000B0B");
        assert!(post(&mut s, json!({"addr": "MXL:ABC"})).unwrap());
        assert_eq!((s.mxl_id(), s.group.as_str(), s.sender, s.addr().as_str()), (Some("abc"), "", None, "mxl:abc"));
        assert!(post(&mut s, json!({"sender": "A1A"})).unwrap());
        assert_eq!(s.addr(), "mxl:abc/00000A1A");
        assert!(post(&mut s, json!({"addr": "@own/B0B"})).unwrap());
        assert!(post(&mut s, json!({"src": "mxl:abc"})).unwrap());
        assert_eq!((s.sender, s.addr().as_str()), (None, "mxl:abc"), "a pick from the list does not keep the typed person");
        assert!(post(&mut s, json!({"addr": "NONE"})).unwrap());
        assert_eq!((s.taken(), s.sender, s.addr().as_str()), (false, None, ""));
        assert!(post(&mut s, json!({"addr": "no such stream"})).is_err(), "a key that Discovery did not hear");
        assert!(post(&mut s, json!({"sender": "XYZ"})).is_err());
    }

    #[test]
    fn a_line_repeats_ten_times_then_presence() {
        let mut r = Room::new("ME".into());
        let l = r.say("HELLO");
        assert_eq!((l.seat, l.text.as_str()), (0, "HELLO"));
        for _ in 0..REPEATS {
            let f = r.frame(true);
            assert_eq!(f.len(), 1);
            assert_eq!(decode(&f[0].udw).unwrap().text, "HELLO");
        }
        let f = r.frame(true);
        assert_eq!(decode(&f[0].udw).unwrap().text, "", "presence after the repeats");
        assert!(r.frame(false).is_empty());
    }

    #[test]
    fn a_seat_survives_the_save_and_the_load() {
        let mut r = Room::new("ANTHONY".into());
        r.enable = true;
        r.seats[2] = Seat { src: "sap:abc".into(), src_name: "STUDIO B CHAT".into(), name: "PRODUCER".into(), group: "239.40.7.2".into(), port: 5040, sender: Some(0xB0B), talker: "X".into(), ..Default::default() };
        let saved = serde_json::from_str::<Value>(&serde_json::to_string(&save_json(&r)).unwrap()).unwrap();
        let mut back = Room::new("OTHER".into());
        load_json(&mut back, &saved);
        assert_eq!((back.name.as_str(), back.enable), ("ANTHONY", true));
        let s = &back.seats[2];
        assert_eq!((s.src.as_str(), s.src_name.as_str(), s.name.as_str(), s.group.as_str(), s.port), ("sap:abc", "STUDIO B CHAT", "PRODUCER", "239.40.7.2", 5040));
        assert_eq!((s.sender, s.addr().as_str()), (Some(0xB0B), "239.40.7.2:5040/00000B0B"), "the person it keeps");
        assert!(back.seats[0].group.is_empty(), "an empty seat stays empty");
        let mut bad = Room::new("X".into());
        load_json(&mut bad, &json!({"seats": [{"group": "nope", "port": 5040, "src": "k"}]}));
        assert!(bad.seats[0].group.is_empty() && bad.seats[0].src.is_empty());
    }

    #[test]
    fn the_log_line_and_the_transcript() {
        let l = Line { at: 1.5, tc: "13:45:07:87".into(), heard: 1.6, seat: 3, sender: 0xB0B, name: "BOB".into(), text: "STAND BY".into(), seq: 9, mark: Mark::default() };
        assert_eq!(log_text(&l), "13:45:07:87 BOB: STAND BY");
        let path = std::env::temp_dir().join(format!("wbs-anc-chat-test-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        append(&path, &l).unwrap();
        append(&path, &Line { text: "GO".into(), seq: 10, ..l.clone() }).unwrap();
        let t = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let rows: Vec<Value> = t.lines().map(|x| serde_json::from_str(x).unwrap()).collect();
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
            let mut f = self.flows.lock().unwrap();
            let e = f.entry(format!("id-{key}")).or_insert_with(|| (label.to_string(), Vec::new()));
            let next = e.1.last().map(|g| g.0 + 1).unwrap_or(1000);
            e.1.push((next, grain.to_vec()));
            Ok(format!("id-{key}"))
        }
        fn data_flows(&self) -> Vec<Value> {
            self.flows.lock().unwrap().iter().map(|(id, (label, _))| json!({"id": id, "label": label, "domain": "domain-wbs-anc"})).collect()
        }
        fn data_read(&self, flow_id: &str, after: u64) -> Result<(u64, Vec<Vec<u8>>), String> {
            let f = self.flows.lock().unwrap();
            let (_, g) = f.get(flow_id).ok_or("no flow")?;
            let head = g.last().map(|x| x.0).unwrap_or(0);
            if after == 0 {
                return Ok((head, Vec::new()));
            }
            Ok((head, g.iter().filter(|x| x.0 > after).map(|x| x.1.clone()).collect()))
        }
    }

    #[test]
    fn a_grain_is_the_payload_from_its_length_field() {
        let mut r = Room::new("ME".into());
        r.say("ROLL VT");
        let pkts = r.frame(false);
        let g = grain_of(&pkts);
        let full = st2110_40::payload(0, 0, &pkts);
        assert_eq!(&g[..], &full[2..], "no extended sequence number");
        assert_eq!(u16::from_be_bytes([g[0], g[1]]) as usize, g.len() - 6, "Length = the packet bytes after the header");
        assert_eq!(g[2], 1, "ANC_Count");
        // The SDK keeps 4096-byte grains: the zeros after the payload do not matter.
        let mut padded = g.clone();
        padded.resize(4096, 0);
        let back = grain_packets(&padded);
        assert_eq!(back.len(), 1);
        assert_eq!(decode(&back[0].udw).unwrap().text, "ROLL VT");
        // Another ANC packet in the grain (the M5040G's metadata, 50 / 01) is not a chat line.
        let other = AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: 0x01, udw: b"SONG".to_vec() };
        assert_eq!(grain_packets(&grain_of(&[other, pkts[0].clone()])).len(), 1);
    }

    #[test]
    fn the_room_writes_mxl_flows_and_a_seat_reads_one() {
        let sdk = FakeSdk { loaded: true, ..Default::default() };
        let room = Mutex::new(Room::new("ANTHONY".into()));
        lock(&room).enable = true;
        mxl_scan_in(&room, &sdk);
        assert!(lock(&room).mxl_loaded && lock(&room).mxl_sources.is_empty());
        // My first line goes to my MXL flow.
        let pkts = {
            let mut r = lock(&room);
            r.say("HELLO ROOM");
            r.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &pkts);
        let me = lock(&room).mxl_flow.clone();
        assert_eq!(me, format!("id-{}", mxl_key(0)));
        mxl_scan_in(&room, &sdk);
        let src = chat_json_of(&lock(&room))["mxl_sources"][0]["key"].as_str().unwrap().to_string();
        assert_eq!(src, format!("{MXL}{me}"));
        assert_eq!(sdk.flows.lock().unwrap()[&me].0, "M5040T ANTHONY", "the flow's label");
        // Seat 2 listens to my MXL flow: the first read starts at the head, so the old line is not heard again.
        {
            let mut r = lock(&room);
            let sources = r.mxl_sources.clone();
            assert!(seat_post(&mut r.seats[0], json!({"src": src}).as_object().unwrap(), &sources).unwrap());
            assert_eq!((r.seats[0].src_name.as_str(), r.seats[0].group.as_str()), ("M5040T ANTHONY", ""));
        }
        assert!(mxl_read_in(&room, &sdk).is_empty(), "the head only");
        // Two more frames: the line and its repeat. The seat hears the line once. (The first line's repeats are done.)
        let pkts = {
            let mut r = lock(&room);
            r.outbox.clear();
            r.say("STAND BY");
            r.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &pkts);
        mxl_write_in(&room, &sdk, 0, &pkts);
        let heard = mxl_read_in(&room, &sdk);
        assert_eq!(heard.len(), 1, "the repeat is dropped");
        assert_eq!((heard[0].seat, heard[0].name.as_str(), heard[0].text.as_str()), (1, "ANTHONY", "STAND BY"), "seat 1 = the first talker");
        assert!(mxl_read_in(&room, &sdk).is_empty(), "nothing new");
        // An MXL seat is not written again; a network seat is, to its own flow.
        lock(&room).seats[1] = Seat { group: "239.40.7.2".into(), port: 5040, talker: "BOB".into(), ..Default::default() };
        mxl_write_in(&room, &sdk, 2, &pkts);
        let j = chat_json_of(&lock(&room));
        assert_eq!(j["seats"][0]["kind"], "mxl");
        assert_eq!(j["seats"][1]["kind"], "net");
        assert_eq!(j["seats"][1]["mxl_flow"].as_str(), Some(format!("id-{}", mxl_key(2)).as_str()));
        assert_eq!(sdk.flows.lock().unwrap()[&format!("id-{}", mxl_key(2))].0, "M5040T SEAT 3 BOB");
        assert_eq!((j["mxl"].as_bool(), j["mxl_on"].as_bool(), j["mxl_grains"].as_u64()), (Some(true), Some(true), Some(4)));
        // MXL off: nothing more is written.
        lock(&room).mxl = false;
        mxl_write_in(&room, &sdk, 0, &pkts);
        assert_eq!(sdk.flows.lock().unwrap()[&me].1.len(), 3);
    }

    #[test]
    fn without_libmxl_the_room_writes_no_mxl() {
        let sdk = FakeSdk::default();
        let room = Mutex::new(Room::new("ME".into()));
        mxl_scan_in(&room, &sdk);
        let pkts = {
            let mut r = lock(&room);
            r.say("HI");
            r.frame(false)
        };
        mxl_write_in(&room, &sdk, 0, &pkts);
        assert!(sdk.flows.lock().unwrap().is_empty());
        let j = chat_json_of(&lock(&room));
        assert_eq!((j["mxl"].as_bool(), j["mxl_on"].as_bool()), (Some(true), Some(false)), "the setting stays on, the face shows MXL off");
    }

    #[test]
    fn an_mxl_seat_and_the_mxl_setting_survive_the_save_and_the_load() {
        let mut r = Room::new("ME".into());
        r.mxl = false;
        r.seats[4] = Seat { src: format!("{MXL}4d584c00-0000-8000-8000-000000000001"), src_name: "M5040T STUDIO B".into(), ..Default::default() };
        let saved = serde_json::from_str::<Value>(&serde_json::to_string(&save_json(&r)).unwrap()).unwrap();
        let mut back = Room::new("X".into());
        load_json(&mut back, &saved);
        assert!(!back.mxl);
        assert_eq!(back.seats[4].mxl_id(), Some("4d584c00-0000-8000-8000-000000000001"));
        assert_eq!((back.seats[4].src_name.as_str(), back.seats[4].group.as_str()), ("M5040T STUDIO B", ""));
        let mut old = Room::new("X".into());
        load_json(&mut old, &json!({"name": "ME"}));
        assert!(old.mxl, "a room saved before slice 2 writes MXL");
    }

    #[test]
    fn a_line_sent_on_loopback_is_heard_on_a_seat() {
        // The same RTP packet as chat_loop sends, to 127.0.0.1 (as in WBS_DRY_RUN), on a port of this test only.
        let port = 40_000 + (std::process::id() % 20_000) as u16;
        let rx_sock = receiver::in_socket(Ipv4Addr::LOCALHOST, port).unwrap();
        let mut r = Room::new("ME".into());
        r.say("TAKE TWO");
        let mut p = st2110_40::rtp_header(true, PT, 1, 0, 1).to_vec();
        p.extend_from_slice(&st2110_40::payload(0, 0, &r.frame(true)));
        let tx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        tx.send_to(&p, (Ipv4Addr::LOCALHOST, port)).unwrap();
        tx.send_to(&p, (Ipv4Addr::LOCALHOST, port)).unwrap();
        let mut buf = vec![0u8; 9000];
        let mut seat = Seat::default();
        let mut heard = Vec::new();
        for _ in 0..2 {
            let (n, _) = rx_sock.recv_from(&mut buf).unwrap();
            heard.extend(take(&buf[..n], &mut seat, 0, 1.0));
        }
        assert_eq!(heard.len(), 1, "the repeat is dropped");
        assert_eq!((heard[0].name.as_str(), heard[0].text.as_str(), heard[0].seat), ("ME", "TAKE TWO", 1));
        assert_eq!((heard[0].sender, heard[0].seq), (r.sender, r.seq), "the sender and the sequence came as fields");
        assert!((heard[0].at - wbs_common::now_f64()).abs() < 5.0, "stamped when it was said");
    }
}
