// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The injector's end of SCTE (Society of Cable Telecommunications Engineers) 104 over TCP (Transmission Control Protocol): it waits for an
//! automation system, answers it, and judges its orders with the rules of the receiver (scte.rs, Judge). It makes no SCTE 35 and splices nothing.
//!
//! - It is off until a person turns it on, and off again after a restart.
//! - It listens on the loopback address until a person chooses the address of an interface. An install profile that does not listen on the network
//!   (`local`) keeps it there.
//! - It has at most [`MOST_SESSIONS`] connections, takes messages of at most 4096 bytes, and closes a connection that sends no whole message for
//!   [`LONGEST_SILENCE`].
//!
//! The session (ANSI/SCTE 104 2023, sections 9.1, 9.2 and 9.6; the captures of m1tk4/wireshark-scte (MIT licence) show the same): init_request,
//! init_response, then orders and an alive_request now and then. The number in an answer is that of the request.
//!
//! - Each order has an inject_response (section 9.6.2). An inject_complete_response tells that the SCTE 35 messages of an order went out, and
//!   is not sent when there are none (section 9.6.3). This listener makes none, so it never sends one.
//! - One injector has one automation system at a time (section 9.1). The injector is named by the DPI_PID_index of init_request, so a second
//!   init_request with an index that another connection holds is answered "injector already in use" (result 110), and that connection can
//!   start no session with it. Connections with other indexes are served side by side.
//! - An init_request that asks for another protocol_version is accepted with version 0 in the answer: the lesser of the two counts
//!   (section 9.1). Any later message with another version is answered "version mismatch" (result 127).
//! - An operation that is not known is answered with result 125 and its identifier in the result extension (table 14-1). The standard names no
//!   answer for an unknown single_operation_message, and none for a size that cannot be right; general_response is our choice for both.
//! - The standard asks an automation system for an alive_request after 60 seconds without traffic (section 9.2). It names no time after which
//!   an injector closes a silent connection: [`LONGEST_SILENCE`] is our choice.
//!
//! API (Application Programming Interface), in /api/scte: `{listener: {enable, interface, port, clear}}`.

use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_anc_wire::scte104::frames::SESSION_PORT;
use wbs_anc_wire::scte104::single::{result, SessionTime, SingleMessage, SingleOperation, NO_RESULT};
use wbs_anc_wire::scte104::MULTIPLE_OPERATION;

use crate::lock;
use crate::scte::{warn, Event, Judge, FARTHEST_CLOCK, KEEP};
use crate::scte_link::{Ended, Link};

/// The most connections at one time. Our choice: a main and a backup automation system, and two to test with.
const MOST_SESSIONS: usize = 4;
/// How long a connection may send no whole message. Our choice. An automation system sends an alive_request more often than this.
const LONGEST_SILENCE: Duration = Duration::from_secs(120);

/// One connection of an automation system.
struct Session {
    link: Link,
    peer: SocketAddr,
    since: Instant,
    talk: Talk,
}

/// What the answers depend on.
struct Talk {
    /// The number of the connection. Why: two automation systems may use one message number at the same time.
    source: u64,
    /// The DPI_PID_index of the init_request that was accepted: the injector that this connection holds. None: no session yet.
    injector: Option<u16>,
    messages: u64,
    /// The last result that this end answered. None: no answer yet.
    last_result: Option<u16>,
}

/// The socket and its connections.
struct Server {
    socket: TcpListener,
    sessions: Vec<Session>,
    accepted: u64,
    refused: u64,
    longest_silence: Duration,
}

impl Server {
    fn open(address: SocketAddrV4, longest_silence: Duration) -> std::io::Result<Server> {
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Server { socket, sessions: Vec::new(), accepted: 0, refused: 0, longest_silence })
    }

    /// Takes new connections, reads, judges and answers. Gives the lines for the log. It never waits.
    fn turn(&mut self, judge: &mut Judge, now: f64) -> Vec<Event> {
        let mut events = Vec::new();
        self.accept(now, &mut events);
        let longest_silence = self.longest_silence;
        // who holds which injector: a session that starts in this turn is added, so that two cannot start with one index
        let mut held: Vec<(u64, u16)> = self.sessions.iter().filter_map(|session| Some((session.talk.source, session.talk.injector?))).collect();
        self.sessions.retain_mut(|session| {
            let Err(ended) = session.turn(judge, now, longest_silence, &mut held, &mut events) else { return true };
            events.push(Event::of(now, None, format!("CONNECTION FROM {} ENDED", session.peer), if ended == Ended::Closed { Vec::new() } else { vec![warn(ended.to_string())] }));
            false
        });
        events
    }

    fn accept(&mut self, now: f64, events: &mut Vec<Event>) {
        // a limited number each turn, so that a flood of connections cannot hold the loop
        for _ in 0..MOST_SESSIONS {
            let Ok((stream, peer)) = self.socket.accept() else { return };
            if self.sessions.len() >= MOST_SESSIONS {
                self.refused += 1;
                continue;
            }
            let Ok(link) = Link::new(stream) else { continue };
            self.accepted += 1;
            events.push(Event::of(now, None, format!("CONNECTION FROM {peer}"), Vec::new()));
            self.sessions.push(Session { link, peer, since: Instant::now(), talk: Talk { source: self.accepted, injector: None, messages: 0, last_result: None } });
        }
    }
}

impl Session {
    fn turn(&mut self, judge: &mut Judge, now: f64, longest_silence: Duration, held: &mut Vec<(u64, u16)>, events: &mut Vec<Event>) -> Result<(), Ended> {
        self.link.flush()?;
        let (messages, ended) = self.link.receive();
        for message in messages {
            let (answers, event) = self.talk.answer(&message, judge, held, now);
            events.extend(event);
            for answer in answers {
                self.talk.last_result = Some(answer.result);
                self.link.send(&answer.encode())?;
            }
        }
        if let Some(Ended::BadSize(_)) = ended {
            // tell it before the connection closes
            self.link.send(&SingleMessage { result: result::INVALID_MESSAGE_SIZE, ..SingleMessage::request(0, SingleOperation::GeneralResponse) }.encode())?;
        }
        if let Some(ended) = ended {
            return Err(ended);
        }
        if self.link.heard.elapsed() > longest_silence {
            return Err(Ended::Failed(format!("no whole message for {} s", longest_silence.as_secs())));
        }
        Ok(())
    }
}

impl Talk {
    /// Judges one whole message. Gives the answers and the line for the log.
    fn answer(&mut self, bytes: &[u8], judge: &mut Judge, held: &mut Vec<(u64, u16)>, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        self.messages += 1;
        if bytes.starts_with(&MULTIPLE_OPERATION.to_be_bytes()) {
            return self.answer_order(bytes, judge, now);
        }
        match SingleMessage::decode(bytes) {
            Ok(message) => self.answer_single(message, held, now),
            // the size is already right, so only a header that is too short comes here, and the size limit keeps that away
            Err(error) => (Vec::new(), Some(Event::of(now, None, "UNREADABLE MESSAGE".into(), vec![warn(error.to_string())]))),
        }
    }

    fn answer_order(&mut self, bytes: &[u8], judge: &mut Judge, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        // The first 12 bytes are there: Frames gives no shorter message.
        let (automation_system_index, message_number) = (bytes[5], bytes[6]);
        let findings = if self.injector.is_some() { Vec::new() } else { vec![warn("an order before init_request")] };
        let event = judge.hear_message(bytes, self.source, findings, now);
        // the repeat of an order that was just judged was accepted or refused then; here it is only received
        let (result, result_extension) = event.as_ref().map_or((result::SUCCESS, NO_RESULT), |event| (event.result, event.result_extension));
        // No inject_complete_response: it tells that SCTE 35 messages went out, and none is made here (section 9.6.3).
        let answer = SingleMessage {
            result,
            result_extension,
            automation_system_index,
            splice_process_identifier_index: u16::from_be_bytes([bytes[7], bytes[8]]),
            ..SingleMessage::request(message_number, SingleOperation::InjectResponse { message_number })
        };
        (vec![answer], event)
    }

    /// Answers init_request: the injector with this index is free, or this connection holds it already.
    fn start(&mut self, injector: u16, held: &mut Vec<(u64, u16)>, findings: &mut Vec<crate::scte::Finding>) -> u16 {
        if held.iter().any(|(source, index)| *index == injector && *source != self.source) {
            findings.push(warn(format!("another connection holds the injector with DPI_PID_index {injector}: one injector has one automation system at a time (SCTE 104 section 9.1)")));
            return result::INJECTOR_IN_USE;
        }
        held.retain(|(source, _)| *source != self.source);
        held.push((self.source, injector));
        self.injector = Some(injector);
        result::SUCCESS
    }

    fn answer_single(&mut self, request: SingleMessage, held: &mut Vec<(u64, u16)>, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        let mut findings = Vec::new();
        let mut result = result::SUCCESS;
        let mut result_extension = NO_RESULT;
        let other_version = request.protocol_version != 0;
        if other_version && request.operation != SingleOperation::InitialiseRequest {
            findings.push(warn(format!("protocol_version is {}: SCTE 104 defines 0", request.protocol_version)));
            result = result::VERSION_MISMATCH;
        }
        let (operation, summary) = match &request.operation {
            SingleOperation::InitialiseRequest => {
                if other_version {
                    findings.push(warn(format!("init_request asks for protocol_version {}: this end has 0, and the lesser of the two counts (SCTE 104 section 9.1)", request.protocol_version)));
                }
                result = self.start(request.splice_process_identifier_index, held, &mut findings);
                (SingleOperation::InitialiseResponse, "INIT REQUEST".to_string())
            }
            SingleOperation::AliveRequest { time } => {
                // a time of all zero: the sender does not use it (section 9.2.1.1)
                let difference = time.filter(|time| time.is_told()).map_or(0.0, |time| time.coordinated_seconds() - now);
                if difference.abs() > FARTHEST_CLOCK {
                    findings.push(warn(format!("the clock of the automation system is {difference:.1} s from the clock here")));
                }
                (SingleOperation::AliveResponse { time: Some(SessionTime::from_coordinated(now)) }, "ALIVE REQUEST".to_string())
            }
            SingleOperation::Unknown { operation_identifier, data } => {
                findings.push(warn(format!("operation {operation_identifier:#06X} ({} data bytes) is not one that this listener knows, or its length is wrong", data.len())));
                (result, result_extension) = (result::UNKNOWN_OPERATION, *operation_identifier);
                (SingleOperation::GeneralResponse, format!("OPERATION {operation_identifier:#06X}"))
            }
            // An answer to an answer would never end.
            _ => return (Vec::new(), Some(Event::of(now, Some(request.message_number), "ANSWER WITH NO REQUEST".into(), vec![warn("this end sends no requests, so it expects no answers")]))),
        };
        // an alive_request with nothing wrong comes all the time, and tells nothing new
        let quiet = matches!(request.operation, SingleOperation::AliveRequest { .. }) && findings.is_empty();
        let event = (!quiet).then(|| Event::of(now, Some(request.message_number), summary, findings));
        (vec![SingleMessage { result, operation, protocol_version: 0, result_extension, ..request }], event)
    }
}

/// The settings, and what the face shows.
struct Listener {
    enable: bool,
    interface: Ipv4Addr,
    port: u16,
    generation: u64,
    judge: Judge,
    events: VecDeque<Event>,
    sessions: Vec<Value>,
    listening: bool,
    accepted: u64,
    refused: u64,
    error: String,
}

impl Default for Listener {
    fn default() -> Self {
        Listener {
            enable: false,
            interface: Ipv4Addr::LOCALHOST,
            port: SESSION_PORT,
            generation: 0,
            judge: Judge::default(),
            events: VecDeque::new(),
            sessions: Vec::new(),
            listening: false,
            accepted: 0,
            refused: 0,
            error: String::new(),
        }
    }
}

fn listener_state() -> &'static Mutex<Listener> {
    static LISTENER: OnceLock<Mutex<Listener>> = OnceLock::new();
    LISTENER.get_or_init(Mutex::default)
}

/// Gives the listener's part of GET /api/scte.
pub(crate) fn listener_json() -> Value {
    let listener = lock(listener_state());
    json!({
        "enable": listener.enable,
        "interface": listener.interface.to_string(),
        "port": listener.port,
        "listening": listener.listening,
        "sessions": listener.sessions,
        "most_sessions": MOST_SESSIONS,
        "accepted": listener.accepted,
        "refused": listener.refused,
        "messages": listener.judge.messages,
        "repeats": listener.judge.repeats,
        "ok": listener.judge.ok,
        "warnings": listener.judge.warnings,
        "faults": listener.judge.faults,
        "forgotten": listener.judge.forgotten,
        "error": listener.error,
        "events": listener.events.iter().map(Event::json).collect::<Vec<_>>(),
    })
}

/// Gives what anc.json keeps of the listener. Why: store.rs saves it.
pub(crate) fn saved_json() -> Value {
    lock(listener_state()).saved()
}

/// Reads what anc.json kept of the listener. Why: store.rs loads it at the start.
pub(crate) fn load_json(saved: &Value) {
    lock(listener_state()).load(saved);
}

/// Applies the listener's part of POST /api/scte.
pub(crate) fn listener_post(body: &Map<String, Value>) -> Result<(), String> {
    lock(listener_state()).apply(body)
}

impl Listener {
    /// Where it listens, and not `enable`: the listener is off at each start.
    fn saved(&self) -> Value {
        json!({"interface": self.interface.to_string(), "port": self.port})
    }

    /// Takes the interface and the port only, whatever the file says: a saved file never opens a port. A wrong value keeps the defaults.
    fn load(&mut self, saved: &Value) {
        let kept: Map<String, Value> = ["interface", "port"].iter().filter_map(|key| saved.get(*key).map(|value| (key.to_string(), value.clone()))).collect();
        let _ = self.apply(&kept);
    }

    /// Nothing changes when a value is wrong.
    fn apply(&mut self, body: &Map<String, Value>) -> Result<(), String> {
        let interface = match body.get("interface") {
            None => self.interface,
            Some(value) => value
                .as_str()
                .and_then(|text| text.trim().parse::<Ipv4Addr>().ok())
                .filter(|address| !address.is_unspecified() && !address.is_multicast() && !address.is_broadcast())
                .ok_or("listener.interface: the IPv4 address of one interface of this computer (127.0.0.1: this computer only)")?,
        };
        let port = match body.get("port") {
            None => self.port,
            Some(value) => value.as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0).ok_or("listener.port: 1 to 65535")?,
        };
        let enable = body.get("enable").and_then(Value::as_bool).unwrap_or(self.enable);
        if (interface, port, enable) != (self.interface, self.port, self.enable) {
            (self.interface, self.port, self.enable) = (interface, port, enable);
            self.generation += 1;
        }
        if body.get("clear").and_then(Value::as_bool) == Some(true) {
            self.judge.clear();
            self.events.clear();
        }
        Ok(())
    }

    /// Gives the reason why the install profile keeps the listener off the network. The loopback address is always allowed.
    fn refusal(&self) -> Option<String> {
        if !self.enable || self.interface.is_loopback() {
            return None;
        }
        wbs_common::profile::refuse_receive()
    }

    fn show(&mut self, server: Option<&Server>) {
        self.listening = server.is_some();
        self.sessions = server.map_or(Vec::new(), |server| {
            server.sessions.iter().map(|session| json!({"peer": session.peer.to_string(), "seconds": session.since.elapsed().as_secs(), "messages": session.talk.messages, "initialised": session.talk.injector.is_some(),
                    "splice_process_identifier_index": session.talk.injector, "last_result": session.talk.last_result,
                    "last_result_name": session.talk.last_result.map(wbs_anc_wire::scte104::single::result_name)})).collect()
        });
        if let Some(server) = server {
            (self.accepted, self.refused) = (server.accepted, server.refused);
        }
    }

    fn keep(&mut self, events: Vec<Event>) {
        for event in events {
            self.events.push_front(event);
        }
        self.events.truncate(KEEP);
    }
}

/// Runs the listener: one thread for the socket and all its connections.
pub(crate) fn listener_loop() {
    let mut server: Option<Server> = None;
    let mut opened = u64::MAX;
    loop {
        let pause = {
            let mut listener = lock(listener_state());
            if let Some(why) = listener.refusal() {
                listener.error = why;
                server = None;
                opened = u64::MAX;
            } else if opened != listener.generation {
                opened = listener.generation;
                // the old socket and its connections close here, before the new one opens
                drop(server.take());
                listener.error.clear();
                if listener.enable {
                    match Server::open(SocketAddrV4::new(listener.interface, listener.port), LONGEST_SILENCE) {
                        Ok(new) => server = Some(new),
                        Err(error) => listener.error = format!("listen on {}:{}: {error}", listener.interface, listener.port),
                    }
                }
            }
            if let Some(server) = server.as_mut() {
                let now = wbs_common::now_seconds();
                let mut events = server.turn(&mut listener.judge, now);
                events.extend(listener.judge.tick(now));
                listener.keep(events);
            }
            listener.show(server.as_ref());
            Duration::from_millis(if server.is_some() { 10 } else { 100 })
        };
        std::thread::sleep(pause);
    }
}

#[cfg(test)]
#[path = "scte_listener_tests.rs"]
mod tests;
