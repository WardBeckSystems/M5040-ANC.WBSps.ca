// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! Tests of the automation system's end of an SCTE (Society of Cable Telecommunications Engineers) 104 connection, on the loopback address and a free
//! port. The injector is a script, or the listener of this module.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use wbs_anc_wire::scte104::frames::Frames;

const NOW: f64 = 1_800_000_000.0;
const PATIENCE: Patience = Patience { answer: Duration::from_millis(80), alive_every: Duration::from_millis(30) };
const CALM: Patience = Patience { answer: Duration::from_secs(5), alive_every: Duration::from_secs(5) };

/// The injector of a test: it does only what the test says.
struct Injector {
    stream: TcpStream,
    frames: Frames,
}

fn pair(patience: Patience) -> (Client, Injector) {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let target = Target { address: Some(Ipv4Addr::LOCALHOST), port: socket.local_addr().unwrap().port(), automation_system_index: 3, splice_process_identifier_index: 4000 };
    let client = Client::open(target, patience).unwrap();
    let (stream, _) = socket.accept().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    (client, Injector { stream, frames: Frames::new(4096) })
}

impl Injector {
    fn read(&mut self) -> Vec<u8> {
        loop {
            if let Some(message) = self.frames.take_message().unwrap() {
                return message;
            }
            let mut buffer = [0u8; 256];
            let length = self.stream.read(&mut buffer).unwrap();
            assert!(length > 0, "closed");
            self.frames.push(&buffer[..length]);
        }
    }

    fn answer(&mut self, result: u16, operation: SingleOperation) {
        self.stream.write_all(&SingleMessage { result, ..SingleMessage::request(1, operation) }.encode()).unwrap();
    }
}

/// Turns the client until it reports something or ends.
fn turn_until_report(client: &mut Client) -> Result<Vec<Report>, String> {
    let end = Instant::now() + Duration::from_secs(2);
    let mut reports = Vec::new();
    while reports.is_empty() {
        assert!(Instant::now() < end, "nothing in two seconds");
        client.turn(Vec::new(), NOW, &mut reports)?;
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(reports)
}

fn opened(patience: Patience) -> (Client, Injector) {
    let (mut client, mut injector) = pair(patience);
    let request = SingleMessage::decode(&injector.read()).unwrap();
    assert_eq!((request.operation, request.automation_system_index, request.splice_process_identifier_index), (SingleOperation::InitialiseRequest, 3, 4000));
    injector.answer(100, SingleOperation::InitialiseResponse);
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Open]));
    (client, injector)
}

fn order() -> Order {
    Order { operations: vec![Operation::TimeSignal { lead_time_milliseconds: 5000 }], summary: "SIGNAL".into() }
}

#[test]
fn an_order_goes_out_and_its_answers_are_told() {
    let (mut client, mut injector) = opened(CALM);
    let mut reports = Vec::new();
    client.turn(vec![order(), order()], NOW, &mut reports).unwrap();
    assert_eq!(reports, [Report::Sent, Report::Sent]);
    let (first, _) = scte104::decode(&injector.read()).unwrap();
    let (second, _) = scte104::decode(&injector.read()).unwrap();
    assert_eq!((first.automation_system_index, first.splice_process_identifier_index, &first.operations), (3, 4000, &order().operations));
    assert_ne!(first.message_number, second.message_number);
    injector.answer(100, SingleOperation::InjectResponse { message_number: first.message_number });
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Accepted("MESSAGE 2 100 SUCCESS: SIGNAL".into())]));
    injector.answer(122, SingleOperation::InjectResponse { message_number: second.message_number });
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Refused("MESSAGE 3 122 SPLICE REQUEST TOO LATE: PRE-ROLL TOO SMALL: SIGNAL".into())]));
    injector.answer(100, SingleOperation::InjectCompleteResponse { message_number: first.message_number, cue_message_count: 2 });
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Note("MESSAGE 2 DONE, 100 SUCCESS, 2 SCTE 35 MESSAGES".into())]));
}

#[test]
fn the_session_is_kept_alive_and_ends_without_answers() {
    let (mut client, mut injector) = opened(PATIENCE);
    let reader = std::thread::spawn(move || {
        let request = SingleMessage::decode(&injector.read()).unwrap();
        injector.answer(100, SingleOperation::AliveResponse { time: Some(SessionTime::from_coordinated(NOW + 40.0)) });
        (request, injector)
    });
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Clock(40.0)]));
    let (request, _injector) = reader.join().unwrap();
    assert_eq!(request.operation, SingleOperation::AliveRequest { time: Some(SessionTime::from_coordinated(NOW)) });
    // the next alive_request gets no answer
    assert!(turn_until_report(&mut client).unwrap_err().contains("no answer to alive_request"));
}

#[test]
fn a_start_that_is_refused_or_not_answered_ends_the_connection() {
    let (mut client, mut injector) = pair(CALM);
    injector.answer(111, SingleOperation::InitialiseResponse);
    assert!(turn_until_report(&mut client).unwrap_err().contains("111 INJECTOR DOES NOT SERVE THIS AUTOMATION SYSTEM"));
    let (mut client, _injector) = pair(PATIENCE);
    assert!(turn_until_report(&mut client).unwrap_err().contains("no answer to init_request"));
}

#[test]
fn an_order_without_an_answer_is_told() {
    let (mut client, mut injector) = opened(Patience { answer: Duration::from_millis(50), ..CALM });
    client.turn(vec![order()], NOW, &mut Vec::new()).unwrap();
    assert!(scte104::decode(&injector.read()).is_ok());
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Unanswered("NO ANSWER TO MESSAGE 2: SIGNAL".into())]));
    // after the timeout of an order the client asks at once if the injector is there (SCTE 104 section 8.4): message 3
    let asked = SingleMessage::decode(&injector.read()).unwrap();
    assert_eq!((asked.operation, asked.message_number), (SingleOperation::AliveRequest { time: Some(SessionTime::from_coordinated(NOW)) }, 3));
    injector.answer(100, SingleOperation::AliveResponse { time: None });
    let mut reports = Vec::new();
    client.turn(vec![order()], NOW, &mut reports).unwrap();
    client.give_up(&mut reports);
    assert_eq!(reports, [Report::Sent, Report::Unanswered("NO ANSWER TO MESSAGE 4: SIGNAL".into())]);
}

#[test]
fn what_an_injector_should_not_send_does_no_harm() {
    let (mut client, mut injector) = opened(CALM);
    injector.stream.write_all(&scte104::encode(&Message::of(1, Operation::SpliceNull))).unwrap();
    assert!(matches!(&turn_until_report(&mut client).unwrap()[..], [Report::Note(_)]));
    injector.answer(100, SingleOperation::AliveRequest { time: None });
    assert!(matches!(&turn_until_report(&mut client).unwrap()[..], [Report::Note(_)]));
    injector.answer(100, SingleOperation::InjectResponse { message_number: 200 });
    assert_eq!(turn_until_report(&mut client), Ok(vec![Report::Accepted("MESSAGE 200 100 SUCCESS: NOT ONE THAT WAITS".into())]));
    injector.stream.write_all(&[0, 7, 0, 1]).unwrap();
    assert!(turn_until_report(&mut client).unwrap_err().contains("message_size 1"));
}

#[test]
fn a_connection_opens_only_when_a_person_asks() {
    let body = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
    let mut connection = Connection::default();
    assert_eq!((connection.state, connection.target.address, connection.target.port), (State::Off, None, 5167));
    assert!(connection.apply(&body(r#"{"connect": true}"#)).is_err(), "no address");
    for wrong in [r#"{"address": "0.0.0.0", "connect": true}"#, r#"{"address": "injector", "connect": true}"#, r#"{"port": 0}"#, r#"{"automation_system_index": 256}"#, r#"{"splice_process_identifier_index": 65536}"#] {
        assert!(connection.apply(&body(wrong)).is_err(), "{wrong}");
    }
    connection.apply(&body(r#"{"address": "192.0.2.1", "port": 6000}"#)).unwrap();
    assert_eq!(connection.state, State::Off, "an address alone opens nothing");
    connection.offer(&order().operations, "SIGNAL");
    assert!(connection.orders.is_empty() && connection.log.is_empty());
    connection.apply(&body(r#"{"connect": true}"#)).unwrap();
    assert_eq!(connection.state, State::Opening);
    connection.offer(&order().operations, "SIGNAL");
    assert!(connection.orders.is_empty() && connection.log[0].contains("NOT SENT"), "an early order is not kept for later");
    connection.take(Report::Open);
    for _ in 0..MOST_ORDERS + 5 {
        connection.offer(&order().operations, "SIGNAL");
    }
    assert_eq!(connection.orders.len(), MOST_ORDERS);
    connection.apply(&body(r#"{"address": "192.0.2.2"}"#)).unwrap();
    assert_eq!((connection.state, connection.orders.len()), (State::Off, 0), "another address closes, and opens nothing");
    assert!(crate::scte::would_start(&body(r#"{"connection": {"connect": true}}"#)));
    assert!(!crate::scte::would_start(&body(r#"{"connection": {"connect": false, "address": "192.0.2.1"}, "listener": {"enable": true}}"#)));
}

/// The two loops and the API (Application Programming Interface) together: an order of the generator reaches the listener of this module and is
/// answered. The only test that uses the state of the process, so it does all its steps itself.
#[test]
fn an_order_of_the_api_goes_through_both_ends() {
    use wbs_common::profile::{self, Profile};
    let _one_at_a_time = profile::serial();
    let before = profile::current();
    profile::set_unsaved(Profile::Full);
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    std::thread::spawn(crate::scte_listener::listener_loop);
    std::thread::spawn(connection_loop);
    let listener = |text: String| crate::scte_listener::listener_post(&serde_json::from_str(&text).unwrap()).unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "{what}: {} {}", crate::scte_listener::listener_json()["error"], connection_json()["error"]);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    listener(format!(r#"{{"enable": true, "port": {free}}}"#));
    wait("listening", &|| crate::scte_listener::listener_json()["listening"] == true);
    connection_post(&serde_json::from_str(&format!(r#"{{"address": "127.0.0.1", "port": {free}, "connect": true}}"#)).unwrap()).unwrap();
    wait("open", &|| connection_json()["state"] == "OPEN");
    offer(&order().operations, "SIGNAL");
    wait("accepted", &|| connection_json()["accepted"] == 1);
    assert_eq!(crate::scte_listener::listener_json()["events"][0]["summary"], "TIME SIGNAL, PRE-ROLL 5000 MS");
    listener(r#"{"enable": false}"#.into());
    wait("closed", &|| connection_json()["state"] == "OFF");
    std::thread::sleep(Duration::from_millis(150));
    listener(r#"{"enable": true}"#.into());
    wait("listening again", &|| crate::scte_listener::listener_json()["listening"] == true);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!((&connection_json()["state"], &crate::scte_listener::listener_json()["sessions"]), (&json!("OFF"), &json!([])), "it does not come back by itself");
    // a profile without transmitters ends an open connection
    connection_post(&serde_json::from_str(r#"{"connect": true}"#).unwrap()).unwrap();
    wait("open again", &|| connection_json()["state"] == "OPEN");
    profile::set_unsaved(Profile::Listen);
    wait("ended by the profile", &|| connection_json()["state"] == "OFF");
    profile::set_unsaved(before);
    listener(r#"{"enable": false}"#.into());
}

#[test]
fn the_saved_injector_comes_back_and_the_connection_stays_closed() {
    let mut connection = Connection::default();
    assert_eq!(connection.saved()["address"], "", "no injector yet");
    connection.apply(&serde_json::from_str(r#"{"address": "10.0.0.9", "port": 5168, "automation_system_index": 3, "splice_process_identifier_index": 7, "connect": true}"#).unwrap()).unwrap();
    assert_eq!(connection.state, State::Opening);
    let saved = connection.saved();
    assert_eq!(saved, json!({"address": "10.0.0.9", "port": 5168, "automation_system_index": 3, "splice_process_identifier_index": 7}), "whether it is open is not kept");
    let mut again = Connection::default();
    again.load(&saved);
    assert_eq!((again.target, again.state), (connection.target, State::Off));
    // a file that asks for a connection gets none, and a file with no injector or a wrong value keeps the defaults
    again.load(&json!({"address": "10.0.0.10", "connect": true}));
    assert_eq!((again.target.address, again.state), (Some(Ipv4Addr::new(10, 0, 0, 10)), State::Off));
    let mut empty = Connection::default();
    empty.load(&Connection::default().saved());
    empty.load(&json!({"port": 0}));
    empty.load(&Value::Null);
    assert_eq!((empty.target, empty.state), (Connection::default().target, State::Off));
}
