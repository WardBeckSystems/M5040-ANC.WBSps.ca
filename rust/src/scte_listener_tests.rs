// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! Tests of the injector's end of an SCTE (Society of Cable Telecommunications Engineers) 104 connection, on the loopback address and a free port.

use super::*;
use crate::scte::Verdict;
use std::io::{Read, Write};
use std::net::TcpStream;
use wbs_anc_wire::scte104::{encode, Addition, Message, Operation, SpliceInsert};

const NOW: f64 = 1_800_000_000.0;

fn server(longest_silence: Duration) -> (Server, SocketAddr) {
    let server = Server::open(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), longest_silence).unwrap();
    let address = server.socket.local_addr().unwrap();
    (server, address)
}

fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
    stream
}

/// Turns the server until `done` holds, at most two seconds. Gives the log lines.
fn turn_until(server: &mut Server, judge: &mut Judge, mut done: impl FnMut(&Server, &[Event]) -> bool) -> Vec<Event> {
    let end = Instant::now() + Duration::from_secs(2);
    let mut events = Vec::new();
    while !done(server, &events) {
        assert!(Instant::now() < end, "not in two seconds: {events:?}");
        events.extend(server.turn(judge, NOW));
        std::thread::sleep(Duration::from_millis(1));
    }
    events
}

/// Sends bytes and gives this many answers.
fn exchange(server: &mut Server, judge: &mut Judge, stream: &mut TcpStream, bytes: &[u8], count: usize) -> (Vec<SingleMessage>, Vec<Event>) {
    stream.write_all(bytes).unwrap();
    let mut frames = wbs_anc_wire::scte104::frames::Frames::new(4096);
    let mut answers = Vec::new();
    let events = turn_until(server, judge, |_, _| {
        let mut buffer = [0u8; 512];
        if let Ok(length) = stream.read(&mut buffer) {
            frames.push(&buffer[..length]);
        }
        while let Some(message) = frames.take_message().unwrap() {
            answers.push(SingleMessage::decode(&message).unwrap());
        }
        answers.len() >= count
    });
    (answers, events)
}

fn cue_out(message_number: u8, event_identifier: u32) -> Message {
    let splice = SpliceInsert { splice_type: 1, event_identifier, unique_program_identifier: 1, lead_time_milliseconds: 4000, break_duration_tenths: 300, available_number: 0, availables_expected: 0, auto_return: true };
    Message { automation_system_index: 3, splice_process_identifier_index: 4000, ..Message::of(message_number, Operation::SpliceInsert(splice)) }
}

#[test]
fn a_session_starts_stays_alive_and_takes_orders() {
    let (mut server, address) = server(Duration::from_secs(60));
    let mut judge = Judge::default();
    let mut stream = connect(address);
    let request = |number, operation| SingleMessage { automation_system_index: 3, splice_process_identifier_index: 4000, ..SingleMessage::request(number, operation) };
    let (answers, events) = exchange(&mut server, &mut judge, &mut stream, &request(1, SingleOperation::InitialiseRequest).encode(), 1);
    assert_eq!(answers, [SingleMessage { result: 100, ..request(1, SingleOperation::InitialiseResponse) }]);
    assert_eq!(events.last().unwrap().summary, "INIT REQUEST");
    let time = SessionTime::from_coordinated(NOW);
    let (answers, events) = exchange(&mut server, &mut judge, &mut stream, &request(2, SingleOperation::AliveRequest { time: Some(time) }).encode(), 1);
    assert_eq!(answers, [SingleMessage { result: 100, ..request(2, SingleOperation::AliveResponse { time: Some(time) }) }]);
    assert!(events.is_empty(), "a good alive_request is not logged");
    let (answers, events) = exchange(&mut server, &mut judge, &mut stream, &encode(&cue_out(3, 70)), 1);
    assert_eq!(answers, [SingleMessage { result: 100, ..request(3, SingleOperation::InjectResponse { message_number: 3 }) }]);
    assert_eq!((events[0].verdict, events[0].summary.as_str()), (Verdict::Ok, "CUE OUT #70, 30.0 S, AUTO RETURN"));
    // no inject_complete_response follows: no SCTE 35 message is made here (SCTE 104 section 9.6.3). The next answer is that of the next request
    let (answers, _) = exchange(&mut server, &mut judge, &mut stream, &request(4, SingleOperation::AliveRequest { time: None }).encode(), 1);
    assert_eq!(answers[0].message_number, 4);
    assert_eq!((server.sessions[0].talk.injector, server.sessions[0].talk.last_result), (Some(4000), Some(100)));
    drop(stream);
    let events = turn_until(&mut server, &mut judge, |server, _| server.sessions.is_empty());
    assert!(events.last().unwrap().summary.ends_with("ENDED"));
}

#[test]
fn a_bad_order_gets_its_result() {
    let mut judge = Judge::default();
    let mut talk = Talk { source: 1, injector: None, messages: 0, last_result: None };
    let mut extensions = Vec::new();
    let mut answer = |bytes: &[u8]| {
        let (answers, event) = talk.answer(bytes, &mut judge, &mut Vec::new(), NOW);
        extensions.extend(answers.iter().map(|answer| answer.result_extension));
        (answers.iter().map(|answer| answer.result).collect::<Vec<_>>(), event.map(|event| event.reasons.join(" ")).unwrap_or_default())
    };
    let (results, reasons) = answer(&encode(&cue_out(1, 1)));
    assert_eq!(results, [100]);
    assert!(reasons.contains("before init_request"));
    let mut wrong_type = encode(&cue_out(2, 2));
    wrong_type[16] = 9;
    assert_eq!(answer(&wrong_type).0, [121]);
    let mut wrong_version = encode(&cue_out(3, 3));
    wrong_version[4] = 1;
    assert_eq!(answer(&wrong_version).0, [127]);
    let mut wrong_time = encode(&cue_out(4, 4));
    wrong_time[10] = 7;
    assert_eq!(answer(&wrong_time).0, [123]);
    let mut truncated = encode(&cue_out(5, 5));
    truncated.truncate(20);
    truncated[3] = 20;
    assert_eq!(answer(&truncated).0, [115]);
    let after_an_order = |number, operation_identifier| encode(&Message { operations: vec![Operation::SpliceNull, Operation::Unknown { operation_identifier, data: vec![1] }], ..Message::of(number, Operation::SpliceNull) });
    assert_eq!(answer(&after_an_order(6, 0x0111)).0, [125]);
    assert_eq!(answer(&after_an_order(7, 0x010F)).0, [115]);
    let late = Message { timestamp: wbs_anc_wire::scte104::Timestamp::of_coordinated(NOW - 30.0), ..cue_out(8, 8) };
    assert_eq!(answer(&encode(&late)).0, [122]);
    let tier = Message { operations: vec![Operation::SpliceNull, Operation::Addition(Addition::Tier(0x1000))], ..cue_out(9, 9) };
    assert_eq!(answer(&encode(&tier)).0, [115]);
    let (results, _) = answer(&SingleMessage::request(10, SingleOperation::Unknown { operation_identifier: 0x0009, data: Vec::new() }).encode());
    assert_eq!(results, [125]);
    let (results, reasons) = answer(&SingleMessage::request(11, SingleOperation::InitialiseResponse).encode());
    assert!(results.is_empty() && reasons.contains("no answers"), "an answer is not answered");
    // the two answers "unknown operation" name the operation (table 14-1); the others tell nothing more
    assert_eq!(extensions, [0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x0111, 0xFFFF, 0xFFFF, 0xFFFF, 0x0009]);
}

#[test]
fn one_injector_has_one_automation_system_at_a_time() {
    let mut judge = Judge::default();
    let mut held = Vec::new();
    let talk = |source| Talk { source, injector: None, messages: 0, last_result: None };
    let (mut first, mut second, mut third) = (talk(1), talk(2), talk(3));
    let initialise = |index: u16, version: u8| SingleMessage { splice_process_identifier_index: index, protocol_version: version, ..SingleMessage::request(1, SingleOperation::InitialiseRequest) }.encode();
    let mut start = |talk: &mut Talk, index: u16, version: u8, held: &mut Vec<(u64, u16)>| {
        let (answers, event) = talk.answer(&initialise(index, version), &mut judge, held, NOW);
        (answers[0].result, answers[0].protocol_version, event.unwrap().reasons.join(" "))
    };
    assert_eq!(start(&mut first, 7, 0, &mut held).0, 100);
    let (result, _, reasons) = start(&mut second, 7, 0, &mut held);
    assert!(result == 110 && reasons.contains("another connection holds"), "{result} {reasons}");
    assert_eq!(second.injector, None);
    assert_eq!(start(&mut second, 8, 0, &mut held).0, 100, "another injector is free");
    assert_eq!(start(&mut first, 7, 0, &mut held).0, 100, "the same automation system may start again");
    // another version: the lesser of the two counts, and that is 0
    let (result, version, reasons) = start(&mut third, 9, 2, &mut held);
    assert!(result == 100 && version == 0 && reasons.contains("the lesser"), "{result} {version} {reasons}");
    assert_eq!(held, [(2, 8), (1, 7), (3, 9)]);
    // an alive_request with another version, and one with a time of all zero
    let alive = |version: u8, time| SingleMessage { protocol_version: version, ..SingleMessage::request(2, SingleOperation::AliveRequest { time }) }.encode();
    assert_eq!(third.answer(&alive(2, None), &mut judge, &mut held, NOW).0[0].result, 127);
    let (answers, event) = third.answer(&alive(0, Some(SessionTime { seconds: 0, microseconds: 0 })), &mut judge, &mut held, NOW);
    assert!(answers[0].result == 100 && event.is_none(), "a time of zero is no clock that is wrong");
}

#[test]
fn two_automation_systems_may_use_one_message_number() {
    let mut judge = Judge::default();
    for source in 1..3 {
        let mut talk = Talk { source, injector: Some(source as u16), messages: 0, last_result: None };
        let (_, event) = talk.answer(&encode(&Message { operations: vec![Operation::SpliceNull; source as usize], ..cue_out(5, 5) }), &mut judge, &mut Vec::new(), NOW);
        assert_eq!(event.unwrap().verdict, Verdict::Ok);
    }
}

#[test]
fn connections_over_the_limit_are_closed() {
    let (mut server, address) = server(Duration::from_secs(60));
    let mut judge = Judge::default();
    let streams: Vec<TcpStream> = (0..MOST_SESSIONS + 3).map(|_| connect(address)).collect();
    turn_until(&mut server, &mut judge, |server, _| server.refused == 3);
    assert_eq!((server.sessions.len(), server.accepted), (MOST_SESSIONS, MOST_SESSIONS as u64));
    drop(streams);
    turn_until(&mut server, &mut judge, |server, _| server.sessions.is_empty());
    let mut later = connect(address);
    let (answers, _) = exchange(&mut server, &mut judge, &mut later, &SingleMessage::request(1, SingleOperation::InitialiseRequest).encode(), 1);
    assert_eq!(answers[0].result, 100, "the places are free again");
}

#[test]
fn a_message_over_the_limit_closes_the_connection() {
    let (mut server, address) = server(Duration::from_secs(60));
    let mut judge = Judge::default();
    let mut stream = connect(address);
    let (answers, _) = exchange(&mut server, &mut judge, &mut stream, &[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 1], 1);
    assert_eq!((answers[0].operation.clone(), answers[0].result), (SingleOperation::GeneralResponse, 114));
    turn_until(&mut server, &mut judge, |server, _| server.sessions.is_empty());
}

#[test]
fn a_silent_connection_is_closed_also_when_single_bytes_come() {
    let (mut server, address) = server(Duration::from_millis(60));
    let mut judge = Judge::default();
    let mut stream = connect(address);
    turn_until(&mut server, &mut judge, |server, _| server.sessions.len() == 1);
    let begun = Instant::now();
    let events = turn_until(&mut server, &mut judge, |server, _| {
        // a message that never ends: 0xFFFF, size 4096, zeros
        let _ = stream.write_all(if begun.elapsed() < Duration::from_millis(10) { &[0xFF, 0xFF, 0x10, 0x00] } else { &[0] });
        server.sessions.is_empty()
    });
    assert!(begun.elapsed() < Duration::from_secs(1), "{events:?}");
}

#[test]
fn noise_never_stops_the_server() {
    let (mut server, address) = server(Duration::from_secs(60));
    let mut judge = Judge::default();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for round in 0..200 {
        let mut stream = connect(address);
        let mut noise: Vec<u8> = (0..200)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        if round % 2 == 0 {
            noise[..4].copy_from_slice(&[if round % 4 == 0 { 0xFF } else { 0 }, if round % 4 == 0 { 0xFF } else { round as u8 }, 0, 40]);
        }
        stream.write_all(&noise).unwrap();
        drop(stream);
        turn_until(&mut server, &mut judge, |server, _| server.accepted == round + 1 && server.sessions.is_empty());
    }
}

#[test]
fn the_listener_is_off_and_on_the_loopback_address_until_a_person_changes_it() {
    let mut listener = Listener::default();
    assert_eq!((listener.enable, listener.interface, listener.port), (false, Ipv4Addr::LOCALHOST, 5167));
    let body = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
    for wrong in [r#"{"interface": "0.0.0.0"}"#, r#"{"interface": "239.1.1.1"}"#, r#"{"interface": 5}"#, r#"{"enable": true, "port": 0}"#, r#"{"port": 65536, "enable": true}"#, r#"{"interface": "x"}"#] {
        assert!(listener.apply(&body(wrong)).is_err(), "{wrong}");
        assert_eq!((listener.enable, listener.generation), (false, 0), "nothing changed: {wrong}");
    }
    listener.apply(&body(r#"{"enable": true, "interface": "192.0.2.1", "port": 6000}"#)).unwrap();
    assert_eq!((listener.enable, listener.interface, listener.port, listener.generation), (true, Ipv4Addr::new(192, 0, 2, 1), 6000, 1));
    listener.apply(&body(r#"{"enable": true}"#)).unwrap();
    assert_eq!(listener.generation, 1, "the connections stay when nothing changes");
}

#[test]
fn a_profile_of_this_computer_only_keeps_the_listener_off_the_network() {
    use wbs_common::profile::{self, Profile};
    let _one_at_a_time = profile::serial();
    let before = profile::current();
    let at = |interface, enable| Listener { enable, interface, ..Listener::default() }.refusal();
    profile::set_unsaved(Profile::Local);
    assert!(at(Ipv4Addr::new(192, 0, 2, 1), true).is_some());
    assert_eq!((at(Ipv4Addr::LOCALHOST, true), at(Ipv4Addr::new(192, 0, 2, 1), false)), (None, None));
    profile::set_unsaved(Profile::Listen);
    assert_eq!(at(Ipv4Addr::new(192, 0, 2, 1), true), None);
    profile::set_unsaved(before);
}

#[test]
fn the_saved_place_comes_back_and_the_listener_stays_off() {
    let mut listener = Listener::default();
    listener.apply(&serde_json::from_str(r#"{"interface": "192.168.1.5", "port": 6000, "enable": true}"#).unwrap()).unwrap();
    let saved = listener.saved();
    assert_eq!(saved, json!({"interface": "192.168.1.5", "port": 6000}), "`enable` is not kept");
    let mut again = Listener::default();
    again.load(&saved);
    assert_eq!((again.interface, again.port, again.enable), (Ipv4Addr::new(192, 168, 1, 5), 6000, false));
    // a file that asks for more gets no more, and a wrong file keeps the defaults
    again.load(&json!({"interface": "192.168.1.6", "port": 6001, "enable": true}));
    assert_eq!((again.interface, again.port, again.enable), (Ipv4Addr::new(192, 168, 1, 6), 6001, false));
    let mut wrong = Listener::default();
    wrong.load(&json!({"interface": "0.0.0.0", "port": 6000}));
    wrong.load(&Value::Null);
    assert_eq!((wrong.interface, wrong.port, wrong.enable), (Ipv4Addr::LOCALHOST, SESSION_PORT, false));
}
