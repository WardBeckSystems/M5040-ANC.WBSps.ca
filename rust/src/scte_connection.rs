// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The automation system's end of SCTE (Society of Cable Telecommunications Engineers) 104 over TCP (Transmission Control Protocol): it opens a
//! connection to an injector or a splicer, and sends it each order of the generators (M5041S, M5041T, M5041B), which also go out as ancillary data.
//!
//! - It opens a connection only when a person asks for it (`connect: true`). It never opens one again by itself: not after a fault, not after a
//!   restart. Why: at the other end is a device that can take a programme off the air.
//! - An order that is given while no connection is open is not kept for later. Why: a late cue is worse than no cue.
//!
//! The session (ANSI/SCTE 104 2023, sections 8.4, 9.1 and 9.2): init_request, and with its answer the connection is open; an alive_request each
//! [`ALIVE_EVERY`] (the standard asks for one after 60 seconds without traffic; more often is our choice); each order waits for its
//! inject_response. An answer that does not come in [`LONGEST_ANSWER`] is a timeout (section 8.4: 5 seconds). After the timeout of an order an
//! alive_request goes out at once, and no answer to an alive_request or to init_request closes the connection (section 8.4). The standard says
//! to open it again then; this module does not, for the reason above.
//!
//! API (Application Programming Interface), in /api/scte: `{connection: {address, port, automation_system_index, splice_process_identifier_index,
//! connect}}`.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_anc_wire::scte104::frames::SESSION_PORT;
use wbs_anc_wire::scte104::single::{result, result_name, SessionTime, SingleMessage, SingleOperation};
use wbs_anc_wire::scte104::{self, Message, Operation, MULTIPLE_OPERATION};

use crate::lock;
use crate::scte::{clock_line, FARTHEST_CLOCK, KEEP};
use crate::scte_link::Link;

const ALIVE_EVERY: Duration = Duration::from_secs(10);
const LONGEST_ANSWER: Duration = Duration::from_secs(5);
/// How long opening the connection may take.
const LONGEST_OPENING: Duration = Duration::from_secs(3);
/// The most orders that wait to go out. Why: they go within one turn of the loop, so more than this is a fault.
const MOST_ORDERS: usize = 64;

/// One order of the generators, and its words for the log.
struct Order {
    operations: Vec<Operation>,
    summary: String,
}

/// Where the orders go, and how they are marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    address: Option<Ipv4Addr>,
    port: u16,
    automation_system_index: u8,
    splice_process_identifier_index: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off,
    /// The connection is wanted, and init_response did not come yet.
    Opening,
    Open,
}

/// The settings, and what the face shows.
struct Connection {
    target: Target,
    state: State,
    /// Changes with each request to open or close. Why: the loop must not mix two connections.
    generation: u64,
    orders: VecDeque<Order>,
    log: VecDeque<String>,
    sent: u64,
    accepted: u64,
    refused: u64,
    unanswered: u64,
    /// How far the injector's clock is from ours, in seconds, when an alive_response told it.
    clock_difference: Option<f64>,
    error: String,
}

impl Default for Connection {
    fn default() -> Self {
        Connection {
            target: Target { address: None, port: SESSION_PORT, automation_system_index: 0, splice_process_identifier_index: 0 },
            state: State::Off,
            generation: 0,
            orders: VecDeque::new(),
            log: VecDeque::new(),
            sent: 0,
            accepted: 0,
            refused: 0,
            unanswered: 0,
            clock_difference: None,
            error: String::new(),
        }
    }
}

fn connection_state() -> &'static Mutex<Connection> {
    static CONNECTION: OnceLock<Mutex<Connection>> = OnceLock::new();
    CONNECTION.get_or_init(Mutex::default)
}

/// Gives the connection's part of GET /api/scte.
pub(crate) fn connection_json() -> Value {
    let connection = lock(connection_state());
    json!({
        "address": connection.target.address.map_or(String::new(), |address| address.to_string()),
        "port": connection.target.port,
        "automation_system_index": connection.target.automation_system_index,
        "splice_process_identifier_index": connection.target.splice_process_identifier_index,
        "state": match connection.state { State::Off => "OFF", State::Opening => "OPENING", State::Open => "OPEN" },
        "sent": connection.sent,
        "accepted": connection.accepted,
        "refused": connection.refused,
        "unanswered": connection.unanswered,
        "clock_difference_seconds": connection.clock_difference,
        "error": connection.error,
        "log": connection.log.iter().cloned().collect::<Vec<_>>(),
    })
}

/// Gives what anc.json keeps of the connection. Why: store.rs saves it.
pub(crate) fn saved_json() -> Value {
    lock(connection_state()).saved()
}

/// Reads what anc.json kept of the connection. Why: store.rs loads it at the start.
pub(crate) fn load_json(saved: &Value) {
    lock(connection_state()).load(saved);
}

/// Applies the connection's part of POST /api/scte.
pub(crate) fn connection_post(body: &Map<String, Value>) -> Result<(), String> {
    lock(connection_state()).apply(body)
}

/// Gives an order of the generators to the connection, when it is open.
pub(crate) fn offer(operations: &[Operation], summary: &str) {
    lock(connection_state()).offer(operations, summary);
}

/// Reads a number that must fit, or gives the value from before when it is not there.
fn number<Number: TryFrom<u64>>(body: &Map<String, Value>, key: &str, before: Number, least: u64, most: u64) -> Result<Number, String> {
    let Some(value) = body.get(key) else { return Ok(before) };
    value.as_u64().filter(|number| (least..=most).contains(number)).and_then(|number| Number::try_from(number).ok()).ok_or(format!("connection.{key}: {least} to {most}"))
}

impl Connection {
    /// The injector and the two indexes, and not whether it is open: a connection never opens by itself.
    fn saved(&self) -> Value {
        json!({
            "address": self.target.address.map_or(String::new(), |address| address.to_string()),
            "port": self.target.port,
            "automation_system_index": self.target.automation_system_index,
            "splice_process_identifier_index": self.target.splice_process_identifier_index,
        })
    }

    /// Takes the injector and the two indexes only, whatever the file says: a saved file never opens a connection. A wrong value keeps the
    /// defaults.
    fn load(&mut self, saved: &Value) {
        let keys = ["address", "port", "automation_system_index", "splice_process_identifier_index"];
        let kept: Map<String, Value> = keys.iter().filter_map(|key| saved.get(*key).map(|value| (key.to_string(), value.clone()))).filter(|(_, value)| value.as_str() != Some("")).collect();
        let _ = self.apply(&kept);
    }

    /// Nothing changes when a value is wrong. Another target closes the connection: only `connect: true` opens one to it.
    fn apply(&mut self, body: &Map<String, Value>) -> Result<(), String> {
        let before = self.target;
        let address = match body.get("address") {
            None => before.address,
            Some(value) => Some(
                value
                    .as_str()
                    .and_then(|text| text.trim().parse::<Ipv4Addr>().ok())
                    .filter(|address| !address.is_unspecified() && !address.is_multicast() && !address.is_broadcast())
                    .ok_or("connection.address: the IPv4 address of the injector")?,
            ),
        };
        let target = Target {
            address,
            port: number(body, "port", before.port, 1, 65_535)?,
            automation_system_index: number(body, "automation_system_index", before.automation_system_index, 0, 255)?,
            splice_process_identifier_index: number(body, "splice_process_identifier_index", before.splice_process_identifier_index, 0, 65_535)?,
        };
        let connect = body.get("connect").and_then(Value::as_bool);
        if connect == Some(true) && address.is_none() {
            return Err("connection.address: the IPv4 address of the injector is needed first".into());
        }
        self.target = target;
        if (target != before || connect == Some(false)) && self.state != State::Off {
            self.stop("");
            self.note("CONNECTION CLOSED".into());
        }
        if connect == Some(true) && self.state == State::Off {
            self.generation += 1;
            self.state = State::Opening;
            self.error.clear();
        }
        Ok(())
    }

    fn offer(&mut self, operations: &[Operation], summary: &str) {
        match self.state {
            State::Off => {}
            State::Open if self.orders.len() < MOST_ORDERS => self.orders.push_back(Order { operations: operations.to_vec(), summary: summary.to_string() }),
            _ => self.note(format!("NOT SENT TO THE INJECTOR, NOT READY: {summary}")),
        }
    }

    fn stop(&mut self, error: &str) {
        self.generation += 1;
        self.state = State::Off;
        self.orders.clear();
        self.clock_difference = None;
        self.error = error.to_string();
    }

    fn note(&mut self, text: String) {
        self.log.push_front(clock_line(&text));
        self.log.truncate(KEEP);
    }

    fn take(&mut self, report: Report) {
        match report {
            Report::Open => {
                self.state = State::Open;
                self.note("CONNECTION OPEN".into());
            }
            Report::Sent => self.sent += 1,
            Report::Accepted(text) => {
                self.accepted += 1;
                self.note(text);
            }
            Report::Refused(text) => {
                self.refused += 1;
                self.note(text);
            }
            Report::Unanswered(text) => {
                self.unanswered += 1;
                self.note(text);
            }
            Report::Clock(difference) => {
                let was_far = self.clock_difference.is_some_and(|before| before.abs() > FARTHEST_CLOCK);
                if difference.abs() > FARTHEST_CLOCK && !was_far {
                    self.note(format!("THE INJECTOR'S CLOCK IS {difference:.1} S FROM OURS"));
                }
                self.clock_difference = Some(difference);
            }
            Report::Note(text) => self.note(text),
        }
    }
}

/// What a turn of the client tells.
#[derive(Clone, Debug, PartialEq)]
enum Report {
    /// init_response came with a good result.
    Open,
    Sent,
    Accepted(String),
    Refused(String),
    Unanswered(String),
    /// The difference of the clocks in seconds.
    Clock(f64),
    Note(String),
}

/// How long the client waits, and how often it asks. Why a structure: the tests do not wait ten seconds.
#[derive(Clone, Copy)]
struct Patience {
    answer: Duration,
    alive_every: Duration,
}

/// An open connection as the automation system.
struct Client {
    link: Link,
    target: Target,
    patience: Patience,
    open: bool,
    last_number: u8,
    /// The init_request or alive_request that has no answer yet.
    asked_at: Option<Instant>,
    last_alive: Instant,
    /// The orders with no inject_response yet, by message number.
    waiting: BTreeMap<u8, (String, Instant)>,
}

impl Client {
    /// Opens the connection and sends init_request.
    fn open(target: Target, patience: Patience) -> Result<Client, String> {
        let address = SocketAddrV4::new(target.address.ok_or("no address")?, target.port);
        let opening = |error: std::io::Error| format!("connect to {address}: {error}");
        let stream = TcpStream::connect_timeout(&address.into(), LONGEST_OPENING).map_err(opening)?;
        let link = Link::new(stream).map_err(opening)?;
        let mut client = Client { link, target, patience, open: false, last_number: 0, asked_at: None, last_alive: Instant::now(), waiting: BTreeMap::new() };
        client.ask(SingleOperation::InitialiseRequest)?;
        Ok(client)
    }

    fn new_number(&mut self) -> u8 {
        self.last_number = self.last_number.wrapping_add(1);
        self.last_number
    }

    fn ask(&mut self, operation: SingleOperation) -> Result<(), String> {
        let message = SingleMessage {
            automation_system_index: self.target.automation_system_index,
            splice_process_identifier_index: self.target.splice_process_identifier_index,
            ..SingleMessage::request(self.new_number(), operation)
        };
        self.asked_at = Some(Instant::now());
        self.link.send(&message.encode()).map_err(|ended| ended.to_string())
    }

    /// Sends the orders, reads the answers and keeps the session alive. An error ends the connection. It never waits.
    fn turn(&mut self, orders: Vec<Order>, now: f64, reports: &mut Vec<Report>) -> Result<(), String> {
        self.link.flush().map_err(|ended| ended.to_string())?;
        for order in orders {
            self.send_order(order, reports)?;
        }
        let (messages, ended) = self.link.receive();
        for message in messages {
            self.hear(&message, now, reports)?;
        }
        if let Some(ended) = ended {
            return Err(ended.to_string());
        }
        if self.asked_at.is_some_and(|asked| asked.elapsed() > self.patience.answer) {
            return Err(format!("no answer to {} in {} s", if self.open { "alive_request" } else { "init_request" }, self.patience.answer.as_secs_f64()));
        }
        if self.open && self.asked_at.is_none() && self.last_alive.elapsed() >= self.patience.alive_every {
            self.last_alive = Instant::now();
            self.ask(SingleOperation::AliveRequest { time: Some(SessionTime::from_coordinated(now)) })?;
        }
        let answer = self.patience.answer;
        let waited = self.waiting.len();
        self.waiting.retain(|number, (summary, sent)| {
            let in_time = sent.elapsed() <= answer;
            if !in_time {
                reports.push(Report::Unanswered(format!("NO ANSWER TO MESSAGE {number}: {summary}")));
            }
            in_time
        });
        if self.waiting.len() < waited && self.open && self.asked_at.is_none() {
            // an order timed out: ask at once if the injector is still there (section 8.4)
            self.last_alive = Instant::now();
            self.ask(SingleOperation::AliveRequest { time: Some(SessionTime::from_coordinated(now)) })?;
        }
        Ok(())
    }

    /// Tells each order that will get no answer now. Why: the connection ended, and nobody knows if the injector did them.
    fn give_up(&mut self, reports: &mut Vec<Report>) {
        for (number, (summary, _)) in std::mem::take(&mut self.waiting) {
            reports.push(Report::Unanswered(format!("NO ANSWER TO MESSAGE {number}: {summary}")));
        }
    }

    fn send_order(&mut self, order: Order, reports: &mut Vec<Report>) -> Result<(), String> {
        let number = self.new_number();
        let message = Message {
            operations: order.operations,
            automation_system_index: self.target.automation_system_index,
            splice_process_identifier_index: self.target.splice_process_identifier_index,
            ..Message::of(number, Operation::SpliceNull)
        };
        self.link.send(&scte104::encode(&message)).map_err(|ended| ended.to_string())?;
        reports.push(Report::Sent);
        if let Some((summary, _)) = self.waiting.insert(number, (order.summary, Instant::now())) {
            reports.push(Report::Unanswered(format!("NO ANSWER TO MESSAGE {number}: {summary}")));
        }
        Ok(())
    }

    fn hear(&mut self, bytes: &[u8], now: f64, reports: &mut Vec<Report>) -> Result<(), String> {
        if bytes.starts_with(&MULTIPLE_OPERATION.to_be_bytes()) {
            reports.push(Report::Note("THE INJECTOR SENT AN ORDER: IGNORED".into()));
            return Ok(());
        }
        let message = SingleMessage::decode(bytes).map_err(|error| error.to_string())?;
        let words = result_words(message.result);
        match message.operation {
            SingleOperation::InitialiseResponse if message.result != result::SUCCESS => return Err(format!("the injector refused init_request: {words}")),
            SingleOperation::InitialiseResponse if self.open => {}
            SingleOperation::InitialiseResponse => {
                (self.open, self.asked_at, self.last_alive) = (true, None, Instant::now());
                reports.push(Report::Open);
            }
            SingleOperation::AliveResponse { time } => {
                if self.open {
                    self.asked_at = None;
                }
                // a time of all zero: the injector does not use it (section 9.2.2.1)
                reports.extend(time.filter(|time| time.is_told()).map(|time| Report::Clock(time.coordinated_seconds() - now)));
            }
            SingleOperation::InjectResponse { message_number } => {
                let summary = self.waiting.remove(&message_number).map_or("NOT ONE THAT WAITS".into(), |(summary, _)| summary);
                let text = format!("MESSAGE {message_number} {words}: {summary}");
                reports.push(if message.result == result::SUCCESS { Report::Accepted(text) } else { Report::Refused(text) });
            }
            SingleOperation::InjectCompleteResponse { message_number, cue_message_count } => {
                reports.push(Report::Note(format!("MESSAGE {message_number} DONE, {words}, {cue_message_count} SCTE 35 MESSAGES")));
            }
            SingleOperation::GeneralResponse => reports.push(Report::Note(format!("GENERAL RESPONSE {words}"))),
            SingleOperation::InitialiseRequest | SingleOperation::AliveRequest { .. } | SingleOperation::Unknown { .. } => {
                reports.push(Report::Note("THE INJECTOR SENT A MESSAGE THAT IS NO ANSWER: IGNORED".into()));
            }
        }
        Ok(())
    }
}

/// Gives a result as its number and its meaning.
fn result_words(number: u16) -> String {
    format!("{number} {}", match result_name(number) { "" => "UNKNOWN RESULT", name => name })
}

/// Runs the connection. Why a thread of its own: opening one can take three seconds.
pub(crate) fn connection_loop() {
    let patience = Patience { answer: LONGEST_ANSWER, alive_every: ALIVE_EVERY };
    let mut client: Option<(Client, u64)> = None;
    loop {
        let (state, generation, target, orders) = {
            let mut connection = lock(connection_state());
            if connection.state != State::Off {
                if let Some(why) = wbs_common::profile::refuse_transmit() {
                    connection.stop(&why.to_string());
                }
            }
            (connection.state, connection.generation, connection.target, connection.orders.drain(..).collect::<Vec<_>>())
        };
        client = client.filter(|(_, opened)| state != State::Off && *opened == generation);
        if state == State::Off {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let mut reports = Vec::new();
        let outcome = match client.as_mut() {
            Some((client, _)) => client.turn(orders, wbs_common::now_seconds(), &mut reports),
            None => Client::open(target, patience).map(|new| client = Some((new, generation))),
        };
        if let (Err(_), Some((client, _))) = (&outcome, client.as_mut()) {
            client.give_up(&mut reports);
        }
        {
            let mut connection = lock(connection_state());
            // a POST may have closed or changed the connection in the meantime
            if connection.generation == generation {
                reports.into_iter().for_each(|report| connection.take(report));
                if let Err(reason) = outcome {
                    connection.stop(&reason);
                    connection.note(format!("CONNECTION ENDED: {reason}"));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
#[path = "scte_connection_tests.rs"]
mod tests;
