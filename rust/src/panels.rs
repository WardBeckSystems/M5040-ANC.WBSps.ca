// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The ANC receivers of the intercom: one for each M7886 announcer turret (stn1 … 8) and each M7880 panel (pnl1 … 8).
//!
//! Why: the user asked for it (user, 2026-12-16: on the announcer turret "a read only display of a chat", a "big long
//! dot matrix"; on the M7880 "below the masking tape … the ANC receiver for this panel as well", "each panel needs an
//! ANC receiver"). A touch on the message opens its history and "a place to reply to the production senders and the
//! group they are in".
//!
//! Each receiver listens to one address, as a seat of the chat room does (chat.rs parse_addr); at the start, to this
//! Tap's own chat room. It shows, in this order:
//! - the last chat line (DID 0x50 / SDID 0x02), for five minutes: "chat", with who said it;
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
//! my MXL flow), and also to the group that the panel listens to when that is another Tap's.
//!
//! Used by lib.rs (the API, the devices, the start), store.rs (the settings) and plugin.rs (the route, the parameters).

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
use crate::{direct, lock, receiver, DEFAULT_PORT, PT};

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
        self.seat.group.parse().ok().map(|g| (g, self.seat.port))
    }
    /// Takes the chat packets: the people, and the new lines. Why: the network and the MXL receivers share it.
    fn chat(&mut self, pkts: &[AncPacket], now: f64) {
        for m in pkts.iter().filter_map(|p| decode(&p.udw)).filter(|m| !m.name.is_empty()) {
            self.people.insert(m.sender, (m.name, now));
        }
        self.people.retain(|_, (_, at)| now - *at < HOLD);
        for l in hear_all(pkts, &mut self.seat, 0, now) {
            self.keep(l);
        }
    }
    /// Keeps a line in the history (the last KEEP). Why: the overlay shows them.
    fn keep(&mut self, l: Line) {
        log_add(&mut lock(&LOG), &l);
        self.lines.push_back(l);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }
    /// Gives what the display shows now: (kind, from, text). Why: the API and the tests.
    fn shown(&self, now: f64) -> (&'static str, &str, &str) {
        if let Some(l) = self.lines.iter().rev().find(|l| !(l.mark.spoken && l.sender == self.voice)).filter(|l| now - l.heard < HOLD) {
            ("chat", &l.name, &l.text)
        } else if let Some(t) = self.data.text_now(now, CARRIED) {
            ("meta", "", t)
        } else if let Some(t) = self.data.caption_now(now, CARRIED) {
            ("caption", "", t)
        } else {
            ("", "", "")
        }
    }
    /// Gives the receiver for the API; with `all`, also its history and its group. Why: the displays poll the short
    /// form, an open overlay polls the long one.
    fn json(&self, i: usize, now: f64, all: bool) -> Value {
        let (kind, from, text) = self.shown(now);
        let at = self.data.heard_at();
        let mut v = json!({
            "addr": self.seat.addr(), "src": self.seat.src, "src_name": self.seat.src_name, "group": self.seat.group, "port": self.seat.port,
            "kind": kind, "from": from, "text": text, "error": self.seat.error,
            // The stream is there (a packet in the last CARRIED seconds).
            "live": at > 0.0 && now - at < CARRIED,
        });
        if all {
            v["id"] = json!(id(i));
            v["sender"] = json!(chat::hex(sender(i)));
            v["lines"] = self.lines.iter().map(Line::json).collect();
            v["people"] = self.people.iter().map(|(s, (n, _))| json!({"sender": chat::hex(*s), "name": n})).collect();
        }
        v
    }
}

/// Gives the id of receiver `i`: stn1 … 8, then pnl1 … 8. Why: the API, the settings and the parameters use it.
fn id(i: usize) -> String {
    format!("{}{}", if i < EACH { "stn" } else { "pnl" }, i % EACH + 1)
}
/// Gives the name of receiver `i`. Why: its devices, its parameters, and a reply without a name.
fn name(i: usize) -> String {
    format!("{} {}", if i < EACH { "TURRET" } else { "PANEL" }, i % EACH + 1)
}
/// Gives the index of a receiver by its id. Why: the API gives an id.
fn index(s: &str) -> Result<usize, String> {
    (0..2 * EACH).find(|i| id(*i) == s).ok_or_else(|| format!("no panel {s}: stn1 … stn{EACH}, pnl1 … pnl{EACH}"))
}
/// Gives each (id, name). Why: plugin.rs declares a parameter for each receiver.
pub(crate) fn names() -> Vec<(String, String)> {
    (0..2 * EACH).map(|i| (id(i), name(i))).collect()
}
/// Gives the SENDER of receiver `i`, fixed for this Tap and this panel, never 0. Why: a reply is the panel's own line.
fn sender(i: usize) -> u32 {
    direct::sender_of(&id(i))
}

/// Gives the receivers (made on the first call). Why: the API, the thread and the settings share them.
fn panels() -> &'static Mutex<Vec<Panel>> {
    static P: OnceLock<Mutex<Vec<Panel>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new((0..2 * EACH).map(|_| Panel::new(Seat::own())).collect()))
}
/// The log of the M5040R: the lines of every receiver, each one time. It stays when a receiver gets a new address.
/// Lock order: the receivers, then the log.
static LOG: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());

/// Adds a line to a log if it is not there (the last KEEP_ALL). Why: a line for the room comes to all sixteen.
fn log_add(log: &mut VecDeque<Line>, l: &Line) {
    if log.iter().any(|x| (x.sender, x.seq) == (l.sender, l.seq)) {
        return;
    }
    log.push_back(l.clone());
    while log.len() > KEEP_ALL {
        log.pop_front();
    }
}

/// Gives GET /api/anc/panels?panel=all: every line of the intercom, oldest first, and the state of each subscription.
/// The room's own lines are in it too: a line from or for a line of the M451 comes to no panel. Why: the M5040R.
fn log_json() -> Value {
    let (room_on, room_lines) = chat::heard_lines();
    let subs: Vec<Value> = lock(panels()).iter().enumerate().map(|(i, p)| {
        json!({"id": id(i), "addr": p.seat.addr(), "connected": p.seat.taken() && p.seat.error.is_empty(), "error": p.seat.error})
    }).collect();
    let mut all = lock(&LOG).clone();
    room_lines.iter().for_each(|l| log_add(&mut all, l));
    let mut lines: Vec<Line> = all.into();
    lines.sort_by(|a, b| a.heard.total_cmp(&b.heard));
    let from = lines.len().saturating_sub(KEEP);
    json!({
        "id": "all", "room_on": room_on,
        "connected": subs.iter().filter(|s| s["connected"] == true).count(), "of": subs.len(),
        "subscriptions": subs, "lines": lines[from..].iter().map(Line::json).collect::<Vec<_>>(),
    })
}

/// Increases each time that a receiver has a new address. Why: the thread joins again.
static GEN: AtomicU64 = AtomicU64::new(0);
/// One reply that repeats to another Tap's group: the group, the UDW and the sends left.
type Out = (SocketAddrV4, Vec<u8>, u8);
/// The replies for another Tap's group. Why: the room itself sends only to my group.
static OUTBOX: Mutex<Vec<Out>> = Mutex::new(Vec::new());

/// Gives GET /api/anc/panels: each receiver, short; or one (`one` = its id) with its history and group, or the log of them all (`one` = all). Why: the route.
pub(crate) fn json(one: &str) -> Result<Value, String> {
    let now = wbs_common::now_f64();
    if one == "all" {
        return Ok(log_json());
    }
    if !one.is_empty() {
        let i = index(one)?;
        // What it can listen to: the ST 2110-40 streams heard, and the MXL data flows. Before the lock.
        let mut src: Vec<Value> = receiver::anc_sources().iter().map(|s| json!({"key": s["key"], "name": s["name"]})).collect();
        src.extend(chat::mxl_sources().iter().map(|f| json!({"key": format!("{MXL}{}", f["id"].as_str().unwrap_or_default()), "name": f["label"]})));
        let mut v = lock(panels())[i].json(i, now, true);
        v["sources"] = json!(src);
        return Ok(v);
    }
    let p = lock(panels());
    Ok(json!({"panels": p.iter().enumerate().map(|(i, p)| (id(i), p.json(i, now, false))).collect::<Map<String, Value>>()}))
}

/// Applies the `panels` object of POST /api/anc: {<id>: {addr | src, sender, group, port, line, name}}. Why: the
/// overlay sets the address and sends a reply.
pub(crate) fn post(o: &Map<String, Value>) -> Result<(), String> {
    for (k, v) in o {
        let i = index(k)?;
        let Some(v) = v.as_object() else { continue };
        let mut set = v.clone();
        let who = set.remove("name"); // The name is the name of the reply, not a label of the seat.
        let sources = chat::mxl_sources();
        {
            let mut p = lock(panels());
            if seat_post(&mut p[i].seat, &set, &sources)? {
                let seat = std::mem::take(&mut p[i].seat);
                p[i] = Panel::new(seat);
                GEN.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(text) = v.get("line").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
            let who = who.as_ref().and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| name(i), String::from);
            // It goes where the voice goes: the `to` given, else whom the panel talks to now. A room of another Tap has
            // other ids: there a reply is for the room.
            let home = lock(panels())[i].net().is_none_or(|n| n == (chat::dest(), DEFAULT_PORT));
            let to = match v.get("to") {
                _ if !home => Vec::new(),
                Some(t) => direct::ids(t),
                None => direct::talks_to(k),
            };
            let (l, udw) = chat::reply(sender(i), &who, text, &Mark { to, spoken: false });
            let mut p = lock(panels());
            // Its own line comes back from the wire: it is in the history already.
            p[i].seat.seen.push_back((l.sender, l.seq));
            p[i].keep(l);
            if let Some((g, port)) = p[i].net().filter(|n| *n != (chat::dest(), DEFAULT_PORT) && !wbs_common::dry_run()) {
                lock(&OUTBOX).push((SocketAddrV4::new(g, port), udw, REPEATS));
            }
        }
    }
    Ok(())
}

/// Keeps a line that the person of panel `id` said in the panel's history (a line of the M451 has no panel). Why: the
/// history has both sides of a talk; the display keeps what the others say.
pub(crate) fn own(id: &str, l: Line) {
    let Ok(i) = index(id) else { return };
    let mut p = lock(panels());
    p[i].voice = l.sender;
    let key = (l.sender, l.seq);
    if !p[i].seat.seen.contains(&key) {
        p[i].seat.seen.push_back(key);
        p[i].keep(l);
    }
}
/// Tells if a SENDER is a person of this Tap's intercom: a turret, a panel or a line of the M451. Why: direct.rs.
fn ours(s: u32) -> bool {
    (0..2 * EACH).any(|i| sender(i) == s) || (1..=EACH).any(|n| direct::sender_of(&format!("line{n}")) == s)
}

/// Gives the settings that anc.json keeps: the address of each receiver. Why: store.rs saves them.
pub(crate) fn save_json() -> Value {
    lock(panels()).iter().enumerate().map(|(i, p)| (id(i), seat_json(&p.seat))).collect::<Map<String, Value>>().into()
}
/// Reads the saved settings. A receiver that the file does not have stays on this Tap's room, and so does a saved "THIS
/// TAP" (its group follows this machine's address). Why: store.rs loads them at the start.
pub(crate) fn load_json(v: &Value) {
    let mut p = lock(panels());
    for (i, p) in p.iter_mut().enumerate() {
        let o = &v[id(i)];
        if !o.is_object() {
            continue;
        }
        let mut s = seat_load(o);
        if s.src == OWN {
            let keep = s.sender;
            s = Seat::own();
            s.sender = keep;
        }
        *p = Panel::new(s);
    }
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Gives each receiver as a device of the plugin. Why: GET /api/plugins, Discovery and the NMOS modules list them.
pub(crate) fn devices() -> Vec<wbs_plugin::Device> {
    lock(panels())
        .iter()
        .enumerate()
        .map(|(i, p)| wbs_plugin::Device {
            id: format!("anc-{}", id(i)),
            label: format!("{} ANC", name(i)),
            kind: "anc-receiver".into(),
            on: p.seat.taken(),
            reads: if p.seat.taken() { vec![p.seat.addr()] } else { Vec::new() },
            endpoints: vec![format!("/api/anc/panels#{}", id(i))],
            extra: json!({"group": p.seat.group, "port": p.seat.port, "src": p.seat.src, "sap": p.seat.src_name, "error": p.seat.error}),
            ..Default::default()
        })
        .collect()
}

/// Gives one datagram to each receiver on this group and port. Why: they share its socket.
fn take(list: &mut [Panel], to: (Ipv4Addr, u16), b: &[u8], from: &str, now: f64) {
    let pkts = rtp_packets(b);
    for (i, p) in list.iter_mut().enumerate().filter(|(_, p)| p.net() == Some(to)) {
        receiver::read(&mut p.data, b, from, now);
        p.chat(&direct::for_panel(&id(i), &pkts, &ours), now);
    }
}

/// Reads the new grains of each receiver on an MXL flow. The reads are outside the lock. Why: the M5040C's captions
/// and the rooms on this machine are MXL flows too.
fn read_mxl() {
    let want: Vec<(usize, String, u64)> = lock(panels()).iter().enumerate().filter_map(|(i, p)| p.seat.mxl_id().map(|f| (i, f.to_string(), p.seat.mxl_last))).collect();
    for (i, flow, last) in want {
        let res = services::mxl_sdk().data_read(&flow, last);
        let now = wbs_common::now_f64();
        let mut l = lock(panels());
        let p = &mut l[i];
        if p.seat.mxl_id() != Some(flow.as_str()) {
            continue; // The address changed while the read ran.
        }
        match res {
            Ok((head, grains)) => {
                p.seat.mxl_last = head;
                p.seat.error.clear();
                for g in grains {
                    // A grain is the payload from its Length field on: the two bytes before it are not kept.
                    receiver::read_payload(&mut p.data, &[&[0, 0], g.as_slice()].concat(), now);
                    p.chat(&direct::for_panel(&id(i), &grain_packets(&g), &ours), now);
                }
            }
            Err(e) => p.seat.error = e,
        }
    }
}

/// Opens the sockets that the receivers need and closes the others. Gives false when a join failed. Why: the thread
/// calls it when an address changes, and again after a failure.
fn join(socks: &mut Vec<((Ipv4Addr, u16), UdpSocket)>) -> bool {
    let want: Vec<(Ipv4Addr, u16)> = lock(panels()).iter().filter_map(Panel::net).collect();
    socks.retain(|(a, _)| want.contains(a));
    let mut ok = true;
    for a in want {
        if socks.iter().any(|(b, _)| *b == a) {
            continue;
        }
        let err = match seat_socket(a.0, a.1) {
            Ok(s) => {
                socks.push((a, s));
                String::new()
            }
            Err(e) => {
                ok = false;
                format!("join {}:{}: {e}", a.0, a.1)
            }
        };
        lock(panels()).iter_mut().filter(|p| p.net() == Some(a)).for_each(|p| p.seat.error = err.clone());
    }
    ok
}

/// Sends the waiting replies one time each to the other Taps' groups. Why: a reply repeats, as each chat line does.
fn send(sock: &mut Option<UdpSocket>, seq: &mut u16, ssrc: u32) {
    let due: Vec<(SocketAddrV4, Vec<u8>)> = {
        let mut o = lock(&OUTBOX);
        let due = o.iter().map(|x| (x.0, x.1.clone())).collect();
        o.iter_mut().for_each(|x| x.2 -= 1);
        o.retain(|x| x.2 > 0);
        due
    };
    if due.is_empty() || wbs_common::profile::refuse_transmit().is_some() {
        return;
    }
    if sock.is_none() {
        *sock = wbs_anc_wire::out_socket().map_err(|e| wbs_log::warn("anc-panels", &format!("socket: {e}"))).ok();
    }
    let Some(s) = sock.as_ref() else { return };
    for (to, udw) in due {
        let pkt = AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw };
        let ts = ((wbs_common::current_tai_ns() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
        let mut b = st2110_40::rtp_header(true, PT, *seq, ts, ssrc).to_vec();
        b.extend_from_slice(&st2110_40::payload(0, 0, &[pkt]));
        *seq = seq.wrapping_add(1);
        if let Err(e) = s.send_to(&b, to) {
            wbs_log::warn("anc-panels", &format!("send to {to}: {e}"));
        }
    }
}

/// Runs the receivers: the sockets, the MXL flows and the replies. Why: one thread serves all sixteen.
pub(crate) fn panels_loop() {
    let mut socks: Vec<((Ipv4Addr, u16), UdpSocket)> = Vec::new();
    let mut joined = u64::MAX;
    let mut retry: Option<Instant> = None;
    let mut tick = Instant::now();
    let mut buf = vec![0u8; 9000];
    let (mut out, mut seq, ssrc) = (None, 0u16, wbs_sdp::fnv(&format!("adc40-panels-{}", wbs_net::host_v4())));
    loop {
        let g = GEN.load(Ordering::Relaxed);
        if g != joined || retry.is_some_and(|t| t.elapsed() >= RETRY) {
            joined = g;
            retry = (!join(&mut socks)).then(Instant::now);
        }
        for (to, s) in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                take(&mut lock(panels()), *to, &buf[..n], &from.to_string(), wbs_common::now_f64());
            }
        }
        if tick.elapsed() >= TICK {
            tick = Instant::now();
            read_mxl();
            send(&mut out, &mut seq, ssrc);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_anc_wire::{encode, TimedRecord};

    const A: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 40, 9, 2), 5040);

    /// Gives a datagram with one ANC packet (DID 0x50). Why: the tests feed the receivers.
    fn rtp(sdid: u8, udw: Vec<u8>) -> Vec<u8> {
        let mut b = st2110_40::rtp_header(true, PT, 1, 0, 1).to_vec();
        b.extend_from_slice(&st2110_40::payload(0, 0, &[AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid, udw }]));
        b
    }
    fn said(name: &str, seq: u32, text: &str) -> Vec<u8> {
        rtp(CHAT_SDID, encode(&TimedRecord { sender: 0xB0B, sequence: seq, time_milliseconds: 1_797_255_907_870, name: name.into(), text: text.into() }))
    }
    fn on(a: (Ipv4Addr, u16)) -> Panel {
        Panel::new(Seat::at(a.0, a.1))
    }

    #[test]
    fn a_line_shows_one_time_on_each_panel_of_its_group() {
        let mut l = vec![on(A), on(A), on((A.0, 6000))];
        for _ in 0..10 {
            take(&mut l, A, &said("PRODUCER", 1, "STAND BY"), "10.0.0.1:5040", 100.0);
        }
        for p in &l[..2] {
            assert_eq!(p.shown(101.0), ("chat", "PRODUCER", "STAND BY"));
            assert_eq!((p.lines.len(), p.people.len()), (1, 1));
        }
        assert_eq!(l[2].shown(101.0).0, "", "another port hears nothing");
        assert_eq!(l[0].shown(100.0 + HOLD).0, "", "an old line leaves the display");
        assert_eq!(l[0].lines.len(), 1, "and stays in the history");
    }

    #[test]
    fn my_own_voice_does_not_cover_what_others_say() {
        let mut p = on(A);
        p.voice = 7;
        let line = |sender, text: &str, spoken| Line { at: 100.0, tc: String::new(), heard: 100.0, seat: 1, sender, name: "X".into(), text: text.into(), seq: 1, mark: Mark { to: vec!["stn1".into()], spoken } };
        p.keep(line(9, "ARE YOU READY", true));
        p.keep(line(7, "yes we are", true));
        assert_eq!(p.shown(101.0).2, "ARE YOU READY");
        p.keep(line(7, "TYPED", false));
        assert_eq!(p.shown(101.0).2, "TYPED", "a typed reply shows that it went");
    }

    #[test]
    fn a_chat_line_goes_over_the_metadata() {
        let mut l = vec![on(A)];
        take(&mut l, A, &rtp(st2110_40::TEXT_SDID, b"A SONG".to_vec()), "10.0.0.1:5040", 100.0);
        assert_eq!(l[0].shown(101.0), ("meta", "", "A SONG"));
        take(&mut l, A, &said("PRODUCER", 1, "GO"), "10.0.0.1:5040", 102.0);
        assert_eq!(l[0].shown(103.0), ("chat", "PRODUCER", "GO"));
        assert_eq!(l[0].shown(102.0 + HOLD).0, "", "the metadata is not carried now");
    }

    #[test]
    fn the_history_keeps_fifty_lines() {
        let mut l = vec![on(A)];
        for n in 0..60 {
            take(&mut l, A, &said("P", n, "X"), "10.0.0.1:5040", 100.0);
        }
        assert_eq!(l[0].lines.len(), KEEP);
    }

    #[test]
    fn the_log_has_each_line_of_every_panel_one_time() {
        let line = |sender, seq| Line { at: 100.0, tc: String::new(), heard: 100.0, seat: 1, sender, name: "X".into(), text: "GO".into(), seq, mark: Mark::default() };
        let mut log = VecDeque::new();
        for (s, q) in [(1, 1), (1, 1), (2, 1), (1, 2)] {
            log_add(&mut log, &line(s, q));
        }
        assert_eq!(log.iter().map(|l| (l.sender, l.seq)).collect::<Vec<_>>(), [(1, 1), (2, 1), (1, 2)]);
        (0..300).for_each(|n| log_add(&mut log, &line(9, n)));
        assert_eq!(log.len(), KEEP_ALL);
    }

    #[test]
    fn the_log_subscribes_to_every_panel() {
        // A line that only one panel takes is in the log of all; no chat room is on.
        let mut l = vec![on(A)];
        take(&mut l, A, &said("LOG TEST", 77_001, "ONE PANEL"), "10.0.0.1:5040", 100.0);
        l[0] = on((A.0, 6000)); // A new address clears the panel's history, not the log.
        let v = json("all").unwrap();
        assert_eq!(v["of"], 2 * EACH);
        assert_eq!(v["subscriptions"][15]["id"], "pnl8");
        assert!(lock(&LOG).iter().any(|l| l.name == "LOG TEST" && l.seq == 77_001));
    }

    #[test]
    fn ids_and_senders() {
        assert_eq!((id(0), id(7), id(8), id(15)), ("stn1".into(), "stn8".into(), "pnl1".into(), "pnl8".into()));
        assert!(index("stn9").is_err() && index("pnl3") == Ok(10));
        let mut s: Vec<u32> = (0..2 * EACH).map(sender).collect();
        s.push(chat::my_sender());
        s.sort_unstable();
        s.dedup();
        assert_eq!(s.len(), 2 * EACH + 1, "each panel is a talker of its own");
    }
}
