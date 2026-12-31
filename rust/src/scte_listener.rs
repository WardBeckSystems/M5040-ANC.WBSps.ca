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
//! The session, as far as the captures of m1tk4/wireshark-scte (MIT licence) show it, the rest from memory: init_request, init_response, then orders
//! (each has an inject_response, and an inject_complete_response when it is done) and an alive_request now and then. The number in an answer is that
//! of the request.
//!
//! API (Application Programming Interface), in /api/scte: `{listener: {enable, interface, port, clear}}`.

use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_anc_wire::scte104::frames::SESSION_PORT;
use wbs_anc_wire::scte104::single::{result, SessionTime, SingleMessage, SingleOperation};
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
    /// init_request came.
    initialised: bool,
    messages: u64,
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
        self.sessions.retain_mut(|session| {
            let Err(ended) = session.turn(judge, now, longest_silence, &mut events) else { return true };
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
            self.sessions.push(Session { link, peer, since: Instant::now(), talk: Talk { source: self.accepted, initialised: false, messages: 0 } });
        }
    }
}

impl Session {
    fn turn(&mut self, judge: &mut Judge, now: f64, longest_silence: Duration, events: &mut Vec<Event>) -> Result<(), Ended> {
        self.link.flush()?;
        let (messages, ended) = self.link.receive();
        for message in messages {
            let (answers, event) = self.talk.answer(&message, judge, now);
            events.extend(event);
            for answer in answers {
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
    fn answer(&mut self, bytes: &[u8], judge: &mut Judge, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        self.messages += 1;
        if bytes.starts_with(&MULTIPLE_OPERATION.to_be_bytes()) {
            return self.answer_order(bytes, judge, now);
        }
        match SingleMessage::decode(bytes) {
            Ok(message) => self.answer_single(message, now),
            // the size is already right, so only a header that is too short comes here, and the size limit keeps that away
            Err(error) => (Vec::new(), Some(Event::of(now, None, "UNREADABLE MESSAGE".into(), vec![warn(error.to_string())]))),
        }
    }

    fn answer_order(&mut self, bytes: &[u8], judge: &mut Judge, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        // The first 12 bytes are there: Frames gives no shorter message.
        let (automation_system_index, message_number) = (bytes[5], bytes[6]);
        let findings = if self.initialised { Vec::new() } else { vec![warn("an order before init_request")] };
        let event = judge.hear_message(bytes, self.source, findings, now);
        // the repeat of an order that was just judged was accepted or refused then; here it is only received
        let result = event.as_ref().map_or(result::SUCCESS, |event| event.result);
        let message = |operation| SingleMessage {
            result,
            automation_system_index,
            splice_process_identifier_index: u16::from_be_bytes([bytes[7], bytes[8]]),
            ..SingleMessage::request(message_number, operation)
        };
        let mut answers = vec![message(SingleOperation::InjectResponse { message_number })];
        if result == result::SUCCESS {
            // no SCTE 35 message is made here, so their number is 0
            answers.push(message(SingleOperation::InjectCompleteResponse { message_number, cue_message_count: 0 }));
        }
        (answers, event)
    }

    fn answer_single(&mut self, request: SingleMessage, now: f64) -> (Vec<SingleMessage>, Option<Event>) {
        let mut findings = Vec::new();
        let mut result = result::SUCCESS;
        if request.protocol_version != 0 {
            findings.push(warn(format!("protocol_version is {}: SCTE 104 defines 0", request.protocol_version)));
            result = result::INVALID_VERSION;
        }
        let (operation, summary) = match &request.operation {
            SingleOperation::InitialiseRequest => {
                self.initialised = result == result::SUCCESS;
                (SingleOperation::InitialiseResponse, "INIT REQUEST".to_string())
            }
            SingleOperation::AliveRequest { time } => {
                let difference = time.map_or(0.0, |time| time.coordinated_seconds() - now);
                if difference.abs() > FARTHEST_CLOCK {
                    findings.push(warn(format!("the clock of the automation system is {difference:.1} s from the clock here")));
                }
                (SingleOperation::AliveResponse { time: Some(SessionTime::from_coordinated(now)) }, "ALIVE REQUEST".to_string())
            }
            SingleOperation::Unknown { operation_identifier, data } => {
                findings.push(warn(format!("operation {operation_identifier:#06X} ({} data bytes) is not one that this listener knows, or its length is wrong", data.len())));
                result = result::UNKNOWN_OPERATION;
                (SingleOperation::GeneralResponse, format!("OPERATION {operation_identifier:#06X}"))
            }
            // An answer to an answer would never end.
            _ => return (Vec::new(), Some(Event::of(now, Some(request.message_number), "ANSWER WITH NO REQUEST".into(), vec![warn("this end sends no requests, so it expects no answers")]))),
        };
        // an alive_request with nothing wrong comes all the time, and tells nothing new
        let quiet = matches!(request.operation, SingleOperation::AliveRequest { .. }) && findings.is_empty();
        let event = (!quiet).then(|| Event::of(now, Some(request.message_number), summary, findings));
        (vec![SingleMessage { result, operation, protocol_version: 0, result_extension: SingleMessage::request(0, SingleOperation::InitialiseRequest).result_extension, ..request }], event)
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

/// Applies the listener's part of POST /api/scte.
pub(crate) fn listener_post(body: &Map<String, Value>) -> Result<(), String> {
    lock(listener_state()).apply(body)
}

impl Listener {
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
            server.sessions.iter().map(|session| json!({"peer": session.peer.to_string(), "seconds": session.since.elapsed().as_secs(), "messages": session.talk.messages, "initialised": session.talk.initialised})).collect()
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
