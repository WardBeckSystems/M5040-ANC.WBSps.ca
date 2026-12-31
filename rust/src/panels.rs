// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The ANC (ancillary data) receivers of the intercom: one for each M7886 announcer turret (stn1 … 8) and each M7880 panel (pnl1 … 8).
//!
//! Why: the user asked for it (user, 2026-12-16: on the announcer turret "a read only display of a chat", a "big long
//! dot matrix"; on the M7880 "below the masking tape … the ANC receiver for this panel as well", "each panel needs an
//! ANC receiver"). A touch on the message opens its history and "a place to reply to the production senders and the
//! group they are in".
//!
//! Each receiver listens to one address, as a seat of the chat room does (chat.rs parse_addr); at the start, to this
//! Tap's own chat room. It shows, in this order:
//! - the last chat line (DID (Data Identifier) 0x50 / SDID (Secondary Data Identifier) 0x02), for five minutes: "chat", with who said it;
//! - the metadata text (0x50 / 0x01) while the stream carries it: "meta";
//! - the last full caption row (0x61 / 0x01) while the stream carries captions: "caption".
//!
//! It keeps its last 50 chat lines (the history) and the people that it heard in the last five minutes (the group).
//! The receivers on the same group and port share one socket.
//!
//! The M5040R of the intercom subscribes to all of them (log_json, ?panel=all): each line that a receiver takes or says
//! goes into one log too. It needs no setting and does not depend on the chat room being on, so it is always connected
//! (user, 2026-12-16: "each panel to be subscribed to by the ADR-40 … so it can always be connected").
//!
//! A reply goes out as a chat line under the panel's own sender and name: through the room (chat::reply: my group and
//! my MXL (Media eXchange Layer) flow), and also to the group that the panel listens to when that is another Tap's.
//!
//! Used by lib.rs (the API (Application Programming Interface), the devices, the start), store.rs (the settings) and plugin.rs (the route, the parameters).

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_anc_wire::destination::Mark;
use wbs_anc_wire::{decode, grain_packets};
use wbs_plugin::services;

use crate::chat::{self, hear_all, rtp_packets, seat_json, seat_load, seat_post, seat_socket, Line, Seat, MXL, OWN, REPEATS, TICK};
use crate::st2110_40::{self, AncPacket, CHAT_SDID, TEXT_DID};
use crate::{direct, lock, receiver, DEFAULT_PORT, PAYLOAD_TYPE};

/// The turrets, and the panels. Why: the intercom has eight of each.
const EACH: usize = 8;
/// The chat lines that each receiver keeps. Why: the overlay shows them as the history.
const KEEP: usize = 50;
/// The lines that the M5040R's log keeps. Why: its window shows the last ones of all sixteen.
const KEEP_ALL: usize = 200;
/// How long a chat line stays on the display, and a person in the group, in seconds. Why: an old "STAND BY" must not stay.
const HOLD: f64 = 300.0;
/// How long the metadata and the captions stay after the stream stops to carry them, in seconds.
const CARRIED: f64 = 10.0;
/// The time before a failed join is tried again.
const RETRY: Duration = Duration::from_secs(5);

/// One receiver: where it listens, what came, its history and its group.
struct Panel {
    seat: Seat,
    data: receiver::Receiver,
    lines: VecDeque<Line>,
    /// The people heard: sender → (name, last time).
    people: BTreeMap<u32, (String, f64)>,
    /// The SENDER of the lines that this panel's person said (0: none yet). Why: the display shows what others say.
    voice: u32,
}

impl Panel {
    /// Gives a receiver on `seat` that heard nothing. Why: the start, a load and a new address.
    fn new(seat: Seat) -> Panel {
        Panel { seat, data: receiver::Receiver::default(), lines: VecDeque::new(), people: BTreeMap::new(), voice: 0 }
    }
    /// Gives the group and port that it joins (None: empty, or an MXL flow). Why: the thread opens the sockets.
    fn net(&self) -> Option<(Ipv4Addr, u16)> {
        self.seat.group.parse().ok().map(|group| (group, self.seat.port))
    }
    /// Takes the chat packets: the people, and the new lines. Why: the network and the MXL receivers share it.
    fn chat(&mut self, packets: &[AncPacket], now: f64) {
        for record in packets.iter().filter_map(|packet| decode(&packet.udw)).filter(|candidate| !candidate.name.is_empty()) {
            self.people.insert(record.sender, (record.name, now));
        }
        self.people.retain(|_, (_, at)| now - *at < HOLD);
        for line in hear_all(packets, &mut self.seat, 0, now) {
            self.keep(line);
        }
    }
    /// Keeps a line in the history (the last KEEP). Why: the overlay shows them.
    fn keep(&mut self, line: Line) {
        log_add(&mut lock(&LOG), &line);
        self.lines.push_back(line);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }
    /// Gives what the display shows now: (kind, from, text). Why: the API and the tests.
    fn shown(&self, now: f64) -> (&'static str, &str, &str) {
        if let Some(latest) = self.lines.iter().rev().find(|candidate| !(candidate.mark.spoken && candidate.sender == self.voice)).filter(|candidate| now - candidate.heard < HOLD) {
            ("chat", &latest.name, &latest.text)
        } else if let Some(text) = self.data.text_now(now, CARRIED) {
            ("meta", "", text)
        } else if let Some(caption) = self.data.caption_now(now, CARRIED) {
            ("caption", "", caption)
        } else {
            ("", "", "")
        }
    }
    /// Gives the receiver for the API; with `all`, also its history and its group. Why: the displays poll the short
    /// form, an open overlay polls the long one.
    fn json(&self, panel_index: usize, now: f64, all: bool) -> Value {
        let (kind, from, text) = self.shown(now);
        let at = self.data.heard_at();
        let mut reply = json!({
            "addr": self.seat.address(), "src": self.seat.source, "src_name": self.seat.source_name, "group": self.seat.group, "port": self.seat.port,
            "kind": kind, "from": from, "text": text, "error": self.seat.error,
            // The stream is there (a packet in the last CARRIED seconds).
            "live": at > 0.0 && now - at < CARRIED,
        });
        if all {
            reply["id"] = json!(id(panel_index));
            reply["sender"] = json!(chat::sender_hexadecimal(sender(panel_index)));
            reply["lines"] = self.lines.iter().map(Line::json).collect();
            reply["people"] = self.people.iter().map(|(sender, (name, _))| json!({"sender": chat::sender_hexadecimal(*sender), "name": name})).collect();
        }
        reply
    }
}

/// Gives the id of receiver `i`: stn1 … 8, then pnl1 … 8. Why: the API, the settings and the parameters use it.
fn id(panel_index: usize) -> String {
    format!("{}{}", if panel_index < EACH { "stn" } else { "pnl" }, panel_index % EACH + 1)
}
/// Gives the name of receiver `i`. Why: its devices, its parameters, and a reply without a name.
fn name(panel_index: usize) -> String {
    format!("{} {}", if panel_index < EACH { "TURRET" } else { "PANEL" }, panel_index % EACH + 1)
}
/// Gives the index of a receiver by its id. Why: the API gives an id.
fn index(identifier: &str) -> Result<usize, String> {
    (0..2 * EACH).find(|panel_index| id(*panel_index) == identifier).ok_or_else(|| format!("no panel {identifier}: stn1 … stn{EACH}, pnl1 … pnl{EACH}"))
}
/// Gives each (id, name). Why: plugin.rs declares a parameter for each receiver.
pub(crate) fn names() -> Vec<(String, String)> {
    (0..2 * EACH).map(|panel_index| (id(panel_index), name(panel_index))).collect()
}
/// Gives the SENDER of receiver `i`, fixed for this Tap and this panel, never 0. Why: a reply is the panel's own line.
fn sender(panel_index: usize) -> u32 {
    direct::sender_of(&id(panel_index))
}

/// Gives the receivers (made on the first call). Why: the API, the thread and the settings share them.
fn panels() -> &'static Mutex<Vec<Panel>> {
    static PANELS: OnceLock<Mutex<Vec<Panel>>> = OnceLock::new();
    PANELS.get_or_init(|| Mutex::new((0..2 * EACH).map(|_| Panel::new(Seat::own())).collect()))
}
/// The log of the M5040R: the lines of every receiver, each one time. It stays when a receiver gets a new address.
/// Lock order: the receivers, then the log.
static LOG: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());

/// Adds a line to a log if it is not there (the last KEEP_ALL). Why: a line for the room comes to all sixteen.
fn log_add(log: &mut VecDeque<Line>, line: &Line) {
    if log.iter().any(|kept| (kept.sender, kept.sequence) == (line.sender, line.sequence)) {
        return;
    }
    log.push_back(line.clone());
    while log.len() > KEEP_ALL {
        log.pop_front();
    }
}

/// Removes the lines past their 30 days at `now` from every receiver's history and from the M5040R's log.
fn drop_lines(receivers: &mut [Panel], log: &mut VecDeque<Line>, now: f64) {
    for panel in receivers {
        panel.lines.retain(|line| !chat::expired(line.heard, now));
        panel.seat.forget_old_line(now);
    }
    log.retain(|line| !chat::expired(line.heard, now));
}

/// Removes the old lines from the histories and the log held here. Why: the chat's 30 days cover them too (issue #1).
pub(crate) fn remove_lines(now: f64) {
    let mut receivers = lock(panels());
    drop_lines(&mut receivers, &mut lock(&LOG), now);
}

/// Gives GET /api/anc/panels?panel=all: every line of the intercom, oldest first, and the state of each subscription.
/// The room's own lines are in it too: a line from or for a line of the M451 comes to no panel. Why: the M5040R.
fn log_json() -> Value {
    let (room_on, room_lines) = chat::heard_lines();
    let subs: Vec<Value> = lock(panels()).iter().enumerate().map(|(panel_index, panel)| {
        json!({"id": id(panel_index), "addr": panel.seat.address(), "connected": panel.seat.taken() && panel.seat.error.is_empty(), "error": panel.seat.error})
    }).collect();
    let mut all = lock(&LOG).clone();
    room_lines.iter().for_each(|line| log_add(&mut all, line));
    let mut lines: Vec<Line> = all.into();
    lines.sort_by(|first, second| first.heard.total_cmp(&second.heard));
    let from = lines.len().saturating_sub(KEEP);
    json!({
        "id": "all", "room_on": room_on,
        "connected": subs.iter().filter(|panel_status| panel_status["connected"] == true).count(), "of": subs.len(),
        "subscriptions": subs, "lines": lines[from..].iter().map(Line::json).collect::<Vec<_>>(),
    })
}

/// Increases each time that a receiver has a new address. Why: the thread joins again.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// One reply that repeats to another Tap's group: the group, the UDW (User Data Words) and the sends left.
type Out = (SocketAddrV4, Vec<u8>, u8);
/// The replies for another Tap's group. Why: the room itself sends only to my group.
static OUTBOX: Mutex<Vec<Out>> = Mutex::new(Vec::new());

/// Gives GET /api/anc/panels: each receiver, short; or one (`one` = its id) with its history and group, or the log of them all (`one` = all). Why: the route.
pub(crate) fn json(one: &str) -> Result<Value, String> {
    let now = wbs_common::now_seconds();
    if one == "all" {
        return Ok(log_json());
    }
    if !one.is_empty() {
        let panel_index = index(one)?;
        // What it can listen to: the ST 2110-40 streams heard, and the MXL data flows. Before the lock.
        let mut sources: Vec<Value> = receiver::anc_sources().iter().map(|source| json!({"key": source["key"], "name": source["name"]})).collect();
        sources.extend(chat::mxl_sources().iter().map(|flow| json!({"key": format!("{MXL}{}", flow["id"].as_str().unwrap_or_default()), "name": flow["label"]})));
        let mut reply = lock(panels())[panel_index].json(panel_index, now, true);
        reply["sources"] = json!(sources);
        return Ok(reply);
    }
    let all_panels = lock(panels());
    Ok(json!({"panels": all_panels.iter().enumerate().map(|(panel_index, panel)| (id(panel_index), panel.json(panel_index, now, false))).collect::<Map<String, Value>>()}))
}

/// Applies the `panels` object of POST /api/anc: `{<id>: {addr | src, sender, group, port, line, name}}` (`addr`: the address, `src`: the source). Why: the
/// overlay sets the address and sends a reply.
pub(crate) fn post(body: &Map<String, Value>) -> Result<(), String> {
    for (key, value) in body {
        let panel_index = index(key)?;
        let Some(fields) = value.as_object() else { continue };
        let mut set = fields.clone();
        let who = set.remove("name"); // The name is the name of the reply, not a label of the seat.
        let sources = chat::mxl_sources();
        {
            let mut all_panels = lock(panels());
            if seat_post(&mut all_panels[panel_index].seat, &set, &sources)? {
                let seat = std::mem::take(&mut all_panels[panel_index].seat);
                all_panels[panel_index] = Panel::new(seat);
                GENERATION.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(text) = fields.get("line").and_then(Value::as_str).map(str::trim).filter(|candidate| !candidate.is_empty()) {
            let who = who.as_ref().and_then(Value::as_str).map(str::trim).filter(|candidate| !candidate.is_empty()).map_or_else(|| name(panel_index), String::from);
            // It goes where the voice goes: the `to` given, else whom the panel talks to now. A room of another Tap has
            // other ids: there a reply is for the room.
            let home = lock(panels())[panel_index].net().is_none_or(|address| address == (chat::destination(), DEFAULT_PORT));
            let to = match fields.get("to") {
                _ if !home => Vec::new(),
                Some(targets) => direct::ids(targets),
                None => direct::talks_to(key),
            };
            let (line, udw) = chat::reply(sender(panel_index), &who, text, &Mark { to, spoken: false });
            let mut all_panels = lock(panels());
            // Its own line comes back from the wire: it is in the history already.
            all_panels[panel_index].seat.seen.push_back((line.sender, line.sequence));
            all_panels[panel_index].keep(line);
            if let Some((group, port)) = all_panels[panel_index].net().filter(|address| *address != (chat::destination(), DEFAULT_PORT) && !wbs_common::dry_run()) {
                lock(&OUTBOX).push((SocketAddrV4::new(group, port), udw, REPEATS));
            }
        }
    }
    Ok(())
}

/// Keeps a line that the person of panel `id` said in the panel's history (a line of the M451 has no panel). Why: the
/// history has both sides of a talk; the display keeps what the others say.
pub(crate) fn own(id: &str, line: Line) {
    let Ok(panel_index) = index(id) else { return };
    let mut all_panels = lock(panels());
    all_panels[panel_index].voice = line.sender;
    let key = (line.sender, line.sequence);
    if !all_panels[panel_index].seat.seen.contains(&key) {
        all_panels[panel_index].seat.seen.push_back(key);
        all_panels[panel_index].keep(line);
    }
}
/// Tells if a SENDER is a person of this Tap's intercom: a turret, a panel or a line of the M451. Why: direct.rs.
fn ours(heard_sender: u32) -> bool {
    (0..2 * EACH).any(|panel_index| sender(panel_index) == heard_sender) || (1..=EACH).any(|number| direct::sender_of(&format!("line{number}")) == heard_sender)
}

/// Gives the settings that anc.json keeps: the address of each receiver. Why: store.rs saves them.
pub(crate) fn save_json() -> Value {
    lock(panels()).iter().enumerate().map(|(panel_index, panel)| (id(panel_index), seat_json(&panel.seat))).collect::<Map<String, Value>>().into()
}
/// Reads the saved settings. A receiver that the file does not have stays on this Tap's room, and so does a saved "THIS
/// TAP" (its group follows this machine's address). Why: store.rs loads them at the start.
pub(crate) fn load_json(saved: &Value) {
    let mut all_panels = lock(panels());
    for (panel_index, panel) in all_panels.iter_mut().enumerate() {
        let saved_panel = &saved[id(panel_index)];
        if !saved_panel.is_object() {
            continue;
        }
        let mut seat = seat_load(saved_panel);
        if seat.source == OWN {
            let keep = seat.sender;
            seat = Seat::own();
            seat.sender = keep;
        }
        *panel = Panel::new(seat);
    }
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Gives each receiver as a device of the plugin. Why: GET /api/plugins, Discovery and the NMOS (Networked Media Open Specifications) modules list them.
pub(crate) fn devices() -> Vec<wbs_plugin::Device> {
    lock(panels())
        .iter()
        .enumerate()
        .map(|(panel_index, panel)| wbs_plugin::Device {
            id: format!("anc-{}", id(panel_index)),
            label: format!("{} ANC", name(panel_index)),
            kind: "anc-receiver".into(),
            on: panel.seat.taken(),
            reads: if panel.seat.taken() { vec![panel.seat.address()] } else { Vec::new() },
            endpoints: vec![format!("/api/anc/panels#{}", id(panel_index))],
            extra: json!({"group": panel.seat.group, "port": panel.seat.port, "src": panel.seat.source, "sap": panel.seat.source_name, "error": panel.seat.error}),
            ..Default::default()
        })
        .collect()
}

/// Gives one datagram to each receiver on this group and port. Why: they share its socket.
fn take(list: &mut [Panel], to: (Ipv4Addr, u16), bytes: &[u8], from: &str, now: f64) {
    let packets = rtp_packets(bytes);
    for (panel_index, panel) in list.iter_mut().enumerate().filter(|(_, candidate)| candidate.net() == Some(to)) {
        receiver::read(&mut panel.data, bytes, from, now);
        panel.chat(&direct::for_panel(&id(panel_index), &packets, &ours), now);
    }
}

/// Reads the new grains of each receiver on an MXL flow. The reads are outside the lock. Why: the M5040C's captions
/// and the rooms on this machine are MXL flows too.
fn read_mxl() {
    let want: Vec<(usize, String, u64)> = lock(panels()).iter().enumerate().filter_map(|(panel_index, panel)| panel.seat.mxl_id().map(|flow_id| (panel_index, flow_id.to_string(), panel.seat.mxl_last))).collect();
    for (panel_index, flow, last) in want {
        let result = services::mxl_sdk().data_read(&flow, last);
        let now = wbs_common::now_seconds();
        let mut all_panels = lock(panels());
        let panel = &mut all_panels[panel_index];
        if panel.seat.mxl_id() != Some(flow.as_str()) {
            continue; // The address changed while the read ran.
        }
        match result {
            Ok((head, grains)) => {
                panel.seat.mxl_last = head;
                panel.seat.error.clear();
                for grain in grains {
                    // A grain is the payload from its Length field on: the two bytes before it are not kept.
                    receiver::read_payload(&mut panel.data, &[&[0, 0], grain.as_slice()].concat(), now);
                    panel.chat(&direct::for_panel(&id(panel_index), &grain_packets(&grain), &ours), now);
                }
            }
            Err(error) => panel.seat.error = error,
        }
    }
}

/// Opens the sockets that the receivers need and closes the others. Gives false when a join failed. Why: the thread
/// calls it when an address changes, and again after a failure.
fn join(socks: &mut Vec<((Ipv4Addr, u16), UdpSocket)>) -> bool {
    let want: Vec<(Ipv4Addr, u16)> = lock(panels()).iter().filter_map(Panel::net).collect();
    socks.retain(|(address, _)| want.contains(address));
    let mut ok = true;
    for address in want {
        if socks.iter().any(|(open_address, _)| *open_address == address) {
            continue;
        }
        let error_text = match seat_socket(address.0, address.1) {
            Ok(socket) => {
                socks.push((address, socket));
                String::new()
            }
            Err(error) => {
                ok = false;
                format!("join {}:{}: {error}", address.0, address.1)
            }
        };
        lock(panels()).iter_mut().filter(|candidate| candidate.net() == Some(address)).for_each(|panel| panel.seat.error = error_text.clone());
    }
    ok
}

/// Sends the waiting replies one time each to the other Taps' groups. Why: a reply repeats, as each chat line does.
fn send(socket: &mut Option<UdpSocket>, sequence: &mut u16, ssrc: u32) {
    let due: Vec<(SocketAddrV4, Vec<u8>)> = {
        let mut outbox = lock(&OUTBOX);
        let due = outbox.iter().map(|entry| (entry.0, entry.1.clone())).collect();
        outbox.iter_mut().for_each(|entry| entry.2 -= 1);
        outbox.retain(|entry| entry.2 > 0);
        due
    };
    if due.is_empty() || wbs_common::profile::refuse_transmit().is_some() {
        return;
    }
    if socket.is_none() {
        *socket = wbs_anc_wire::out_socket().map_err(|error| wbs_log::warn("anc-panels", &format!("socket: {error}"))).ok();
    }
    let Some(open_socket) = socket.as_ref() else { return };
    for (to, udw) in due {
        let packet = AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw };
        let timestamp = ((wbs_common::current_tai_nanoseconds() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
        let mut datagram = st2110_40::rtp_header(true, PAYLOAD_TYPE, *sequence, timestamp, ssrc).to_vec();
        datagram.extend_from_slice(&st2110_40::payload(0, 0, &[packet]));
        *sequence = sequence.wrapping_add(1);
        if let Err(error) = open_socket.send_to(&datagram, to) {
            wbs_log::warn("anc-panels", &format!("send to {to}: {error}"));
        }
    }
}

/// Runs the receivers: the sockets, the MXL flows and the replies. Why: one thread serves all sixteen.
pub(crate) fn panels_loop() {
    let mut socks: Vec<((Ipv4Addr, u16), UdpSocket)> = Vec::new();
    let mut joined = u64::MAX;
    let mut retry: Option<Instant> = None;
    let mut tick = Instant::now();
    let mut buffer = vec![0u8; 9000];
    let (mut out, mut sequence, ssrc) = (None, 0u16, wbs_sdp::fnv(&format!("adc40-panels-{}", wbs_net::host_ip_version_4())));
    loop {
        let generation = GENERATION.load(Ordering::Relaxed);
        if generation != joined || retry.is_some_and(|tried| tried.elapsed() >= RETRY) {
            joined = generation;
            retry = (!join(&mut socks)).then(Instant::now);
        }
        for (to, socket) in &socks {
            while let Ok((n, from)) = socket.recv_from(&mut buffer) {
                take(&mut lock(panels()), *to, &buffer[..n], &from.to_string(), wbs_common::now_seconds());
            }
        }
        if tick.elapsed() >= TICK {
            tick = Instant::now();
            read_mxl();
            send(&mut out, &mut sequence, ssrc);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_anc_wire::{encode, TimedRecord};

    const ADDRESS: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 40, 9, 2), 5040);

    /// Gives a datagram with one ANC packet (DID 0x50). Why: the tests feed the receivers.
    fn rtp(sdid: u8, udw: Vec<u8>) -> Vec<u8> {
        let mut datagram = st2110_40::rtp_header(true, PAYLOAD_TYPE, 1, 0, 1).to_vec();
        datagram.extend_from_slice(&st2110_40::payload(0, 0, &[AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid, udw }]));
        datagram
    }
    fn said(name: &str, sequence: u32, text: &str) -> Vec<u8> {
        rtp(CHAT_SDID, encode(&TimedRecord { sender: 0xB0B, sequence, time_milliseconds: 1_797_255_907_870, name: name.into(), text: text.into() }))
    }
    fn on(address: (Ipv4Addr, u16)) -> Panel {
        Panel::new(Seat::at(address.0, address.1))
    }

    #[test]
    fn a_line_shows_one_time_on_each_panel_of_its_group() {
        let mut list = vec![on(ADDRESS), on(ADDRESS), on((ADDRESS.0, 6000))];
        for _ in 0..10 {
            take(&mut list, ADDRESS, &said("PRODUCER", 1, "STAND BY"), "10.0.0.1:5040", 100.0);
        }
        for panel in &list[..2] {
            assert_eq!(panel.shown(101.0), ("chat", "PRODUCER", "STAND BY"));
            assert_eq!((panel.lines.len(), panel.people.len()), (1, 1));
        }
        assert_eq!(list[2].shown(101.0).0, "", "another port hears nothing");
        assert_eq!(list[0].shown(100.0 + HOLD).0, "", "an old line leaves the display");
        assert_eq!(list[0].lines.len(), 1, "and stays in the history");
    }

    #[test]
    fn my_own_voice_does_not_cover_what_others_say() {
        let mut panel = on(ADDRESS);
        panel.voice = 7;
        let line = |sender, text: &str, spoken| Line { at: 100.0, timecode: String::new(), heard: 100.0, seat: 1, sender, name: "X".into(), text: text.into(), sequence: 1, mark: Mark { to: vec!["stn1".into()], spoken } };
        panel.keep(line(9, "ARE YOU READY", true));
        panel.keep(line(7, "yes we are", true));
        assert_eq!(panel.shown(101.0).2, "ARE YOU READY");
        panel.keep(line(7, "TYPED", false));
        assert_eq!(panel.shown(101.0).2, "TYPED", "a typed reply shows that it went");
    }

    #[test]
    fn a_chat_line_goes_over_the_metadata() {
        let mut list = vec![on(ADDRESS)];
        take(&mut list, ADDRESS, &rtp(st2110_40::TEXT_SDID, b"A SONG".to_vec()), "10.0.0.1:5040", 100.0);
        assert_eq!(list[0].shown(101.0), ("meta", "", "A SONG"));
        take(&mut list, ADDRESS, &said("PRODUCER", 1, "GO"), "10.0.0.1:5040", 102.0);
        assert_eq!(list[0].shown(103.0), ("chat", "PRODUCER", "GO"));
        assert_eq!(list[0].shown(102.0 + HOLD).0, "", "the metadata is not carried now");
    }

    #[test]
    fn old_lines_leave_the_histories_and_the_log() {
        let line = |heard: f64, sequence| Line { at: heard, timecode: String::new(), heard, seat: 1, sender: 9, name: "X".into(), text: "GO".into(), sequence, mark: Mark::default() };
        let mut list = vec![on(ADDRESS)];
        list[0].lines.extend([line(1.0, 1), line(100.0, 2)]);
        let mut log: VecDeque<Line> = [line(1.0, 1), line(100.0, 2)].into();
        drop_lines(&mut list, &mut log, 50.0 + 30.0 * 86_400.0);
        assert_eq!(list[0].lines.iter().map(|kept| kept.sequence).collect::<Vec<_>>(), [2]);
        assert_eq!(log.iter().map(|kept| kept.sequence).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn remove_lines_reaches_the_log_of_the_tap() {
        // Heard before time 0, so that no other test's line is old at time 0.
        let line = Line { at: 0.0, timecode: String::new(), heard: -31.0 * 86_400.0, seat: 1, sender: 9, name: "X".into(), text: "GO".into(), sequence: 88_001, mark: Mark::default() };
        log_add(&mut lock(&LOG), &line);
        remove_lines(0.0);
        assert!(!lock(&LOG).iter().any(|kept| kept.sequence == 88_001));
    }

    #[test]
    fn the_history_keeps_fifty_lines() {
        let mut list = vec![on(ADDRESS)];
        for number in 0..60 {
            take(&mut list, ADDRESS, &said("P", number, "X"), "10.0.0.1:5040", 100.0);
        }
        assert_eq!(list[0].lines.len(), KEEP);
    }

    #[test]
    fn the_log_has_each_line_of_every_panel_one_time() {
        let line = |sender, sequence| Line { at: 100.0, timecode: String::new(), heard: 100.0, seat: 1, sender, name: "X".into(), text: "GO".into(), sequence, mark: Mark::default() };
        let mut log = VecDeque::new();
        for (sender, sequence) in [(1, 1), (1, 1), (2, 1), (1, 2)] {
            log_add(&mut log, &line(sender, sequence));
        }
        assert_eq!(log.iter().map(|line| (line.sender, line.sequence)).collect::<Vec<_>>(), [(1, 1), (2, 1), (1, 2)]);
        (0..300).for_each(|number| log_add(&mut log, &line(9, number)));
        assert_eq!(log.len(), KEEP_ALL);
    }

    #[test]
    fn the_log_subscribes_to_every_panel() {
        // A line that only one panel takes is in the log of all; no chat room is on.
        let mut list = vec![on(ADDRESS)];
        // Heard far in the future, so that no other test's clock makes it old.
        take(&mut list, ADDRESS, &said("LOG TEST", 77_001, "ONE PANEL"), "10.0.0.1:5040", 1.0e12);
        list[0] = on((ADDRESS.0, 6000)); // A new address clears the panel's history, not the log.
        let reply = json("all").unwrap();
        assert_eq!(reply["of"], 2 * EACH);
        assert_eq!(reply["subscriptions"][15]["id"], "pnl8");
        assert!(lock(&LOG).iter().any(|line| line.name == "LOG TEST" && line.sequence == 77_001));
    }

    #[test]
    fn ids_and_senders() {
        assert_eq!((id(0), id(7), id(8), id(15)), ("stn1".into(), "stn8".into(), "pnl1".into(), "pnl8".into()));
        assert!(index("stn9").is_err() && index("pnl3") == Ok(10));
        let mut senders: Vec<u32> = (0..2 * EACH).map(sender).collect();
        senders.push(chat::my_sender());
        senders.sort_unstable();
        senders.dedup();
        assert_eq!(senders.len(), 2 * EACH + 1, "each panel is a talker of its own");
    }
}
