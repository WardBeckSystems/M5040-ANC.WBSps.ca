// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The tests of chat.rs, in their own file so that both stay readable.

use super::*;
use wbs_anc_wire::{tag, FIXED, FORMAT};

/// Gives a chat line from BOB (sender 0xB0B), said at 13:45:07.870 UTC (Coordinated Universal Time) on 2026-12-14.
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
    // Slice 1's plain UDW (User Data Words) (sequence, name length, name, text) is not a record.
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
    // Through the ANC (ancillary data) packet and back: ST 291 carries all 255 bytes.
    let payload = st2110_40::payload(0, 0, &[AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw: encode(&TimedRecord { text: long, ..bob(7, "") }) }]);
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

/// An MXL (Media eXchange Layer) SDK (Software Development Kit) in memory: each flow keeps its grains by index. Why: the room's MXL path is tested without libmxl.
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
    let other = AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: 0x01, udw: b"SONG".to_vec() };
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
    // The same RTP (Real-time Transport Protocol) packet as chat_loop sends, to 127.0.0.1 (as in WBS_DRY_RUN), on a port of this test only.
    let port = 40_000 + (std::process::id() % 20_000) as u16;
    let receive_socket = receiver::in_socket(Ipv4Addr::LOCALHOST, port).unwrap();
    let mut chat_room = Room::new("ME".into());
    chat_room.say("TAKE TWO");
    let mut datagram = st2110_40::rtp_header(true, PAYLOAD_TYPE, 1, 0, 1).to_vec();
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
    assert!((heard[0].at - wbs_common::now_seconds()).abs() < 5.0, "stamped when it was said");
}

/// Gives a line from BOB that this machine heard `days` days before `now`.
fn line_of_age(now: f64, days: f64, text: &str) -> Line {
    let heard = now - days * 86_400.0;
    Line { at: heard, timecode: String::new(), heard, seat: 1, sender: 0xB0B, name: "BOB".into(), text: text.into(), sequence: 1, mark: Mark::default() }
}

/// Gives a new folder of one test and the transcript path in it.
fn transcript_folder(name: &str) -> (PathBuf, PathBuf) {
    let folder = std::env::temp_dir().join(format!("wbs-anc-chat-{name}-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("anc-chat.jsonl");
    (folder, path)
}

/// Why: without the removal call in chat_loop no line ever goes. The transcript is beside the test's own log.
#[test]
fn the_chat_thread_removes_old_lines_when_it_starts() {
    let path = transcript_path();
    assert!(path.starts_with(std::env::temp_dir()), "a test never touches the Tap's own transcript: {path:?}");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    append(&path, &line_of_age(wbs_common::now_seconds(), 31.0, "OLD FOR THE THREAD")).unwrap();
    // The last removal was an hour ago, so the clock is trusted at the start.
    std::fs::write(RemovalClock::kept_path(&path), format!("{}\n", wbs_common::now_seconds() - 3600.0)).unwrap();
    std::thread::spawn(chat_loop);
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(&path).unwrap().contains("OLD FOR THE THREAD") {
        assert!(Instant::now() < deadline, "the old line is still there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Gives a removal clock of one test whose last removal was at `last_removal`.
fn removal_clock(folder: &Path, last_removal: Option<f64>) -> RemovalClock {
    let path = folder.join("anc-chat.jsonl");
    if let Some(seconds) = last_removal {
        std::fs::write(RemovalClock::kept_path(&path), format!("{seconds}\n")).unwrap();
    }
    RemovalClock::read(&path)
}

/// Why: a Tap that starts with its clock set far ahead would remove every dated line, and that cannot be undone.
#[test]
fn a_clock_far_ahead_removes_nothing_and_is_trusted_after_an_even_hour() {
    let (folder, path) = transcript_folder("clock-ahead");
    let now = 1_800_000_000.0;
    append(&path, &line_of_age(now, 1.0, "YESTERDAY")).unwrap();
    let mut clock = removal_clock(&folder, Some(now));
    let room = Mutex::new(Room::new("TEST".into()));
    // The Tap starts and the clock reads one year later.
    let ahead = now + 365.0 * 86_400.0;
    clock.pass(&room, &path, ahead, 0.0);
    clock.pass(&room, &path, ahead + 1800.0, 1800.0);
    assert!(std::fs::read_to_string(&path).unwrap().contains("YESTERDAY"), "kept while the clock is doubted");
    // The network time sets it right: the proof starts over, and the line is one day old when it ends.
    clock.pass(&room, &path, now + 1900.0, 1900.0);
    clock.pass(&room, &path, now + 1900.0 + CLOCK_PROOF_SECONDS, 1900.0 + CLOCK_PROOF_SECONDS);
    assert!(std::fs::read_to_string(&path).unwrap().contains("YESTERDAY"), "kept: it is not 30 days old");
    assert_eq!(std::fs::read_to_string(RemovalClock::kept_path(&path)).unwrap().trim().parse::<f64>().unwrap(), now + 1900.0 + CLOCK_PROOF_SECONDS, "the removal that was trusted is kept");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Why: the rule in one place: back, far ahead and unknown are doubted; a day later is trusted.
#[test]
fn the_removal_clock_trusts_a_day_and_doubts_a_jump() {
    let (folder, _path) = transcript_folder("clock-rule");
    let now = 1_800_000_000.0;
    assert!(removal_clock(&folder, Some(now)).allows(now + 5.0, 0.0), "a restart soon after");
    assert!(removal_clock(&folder, Some(now)).allows(now + CLOCK_FORWARD_LIMIT_SECONDS, 0.0), "a day and an hour");
    assert!(!removal_clock(&folder, Some(now)).allows(now + CLOCK_FORWARD_LIMIT_SECONDS + 1.0, 0.0), "more than that");
    assert!(!removal_clock(&folder, Some(now)).allows(now - CLOCK_STEP_SECONDS - 1.0, 0.0), "the clock went back");
    std::fs::write(RemovalClock::kept_path(&folder.join("anc-chat.jsonl")), "NOT A TIME").unwrap();
    assert!(!RemovalClock::read(&folder.join("anc-chat.jsonl")).allows(now, 0.0), "a time that cannot be read");
    std::fs::remove_file(RemovalClock::kept_path(&folder.join("anc-chat.jsonl"))).unwrap();
    let mut unknown = removal_clock(&folder, None);
    assert!(!unknown.allows(now, 0.0), "no removal is known: a first start");
    assert!(!unknown.allows(now + CLOCK_PROOF_SECONDS - 1.0, CLOCK_PROOF_SECONDS - 1.0), "the hour is not over");
    assert!(unknown.allows(now + CLOCK_PROOF_SECONDS, CLOCK_PROOF_SECONDS), "an even hour");
    // In one run: not due before a day, due and trusted after it, and doubted when the clock went back.
    assert!(!unknown.allows(now + CLOCK_PROOF_SECONDS + 10.0, CLOCK_PROOF_SECONDS + 10.0));
    let next_day = now + CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS;
    assert!(unknown.allows(next_day, CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS));
    assert!(!unknown.allows(next_day - 7200.0, CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS + 1.0), "back two hours");
    // A sleep during the proof: the clock moved and the steady counter did not, so the hour starts again.
    assert!(!unknown.allows(next_day + 7200.0, CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS + 2.0));
    assert!(!unknown.allows(next_day + 7200.0 + CLOCK_PROOF_SECONDS - 5.0, 2.0 * CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS - 3.0));
    assert!(unknown.allows(next_day + 7200.0 + CLOCK_PROOF_SECONDS, 2.0 * CLOCK_PROOF_SECONDS + PRUNE_EVERY_SECONDS + 2.0));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Why: an old line does go once the clock is trusted, and stays while it is doubted.
#[test]
fn a_doubted_clock_keeps_an_old_line_until_its_hour_is_over() {
    let (folder, path) = transcript_folder("clock-proof");
    let now = 1_800_000_000.0;
    append(&path, &line_of_age(now, 31.0, "OLD")).unwrap();
    let mut clock = removal_clock(&folder, None);
    let room = Mutex::new(Room::new("TEST".into()));
    clock.pass(&room, &path, now, 0.0);
    assert!(std::fs::read_to_string(&path).unwrap().contains("OLD"));
    assert!(!RemovalClock::kept_path(&path).exists(), "no removal, so no time is kept");
    clock.pass(&room, &path, now + CLOCK_PROOF_SECONDS, CLOCK_PROOF_SECONDS);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("OLD"));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Why: a line appended during a rewrite that did not hold the lock would be lost.
#[test]
fn an_append_and_a_rewrite_wait_for_the_lock_of_the_transcript() {
    let (folder, path) = transcript_folder("lock");
    let now = 1_800_000_000.0;
    append(&path, &line_of_age(now, 31.0, "OLD")).unwrap();
    let held = TRANSCRIPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (append_path, prune_path) = (path.clone(), path.clone());
    let appending = std::thread::spawn(move || append(&append_path, &line_of_age(now, 0.0, "NEW")).unwrap());
    let pruning = std::thread::spawn(move || prune(&prune_path, now).unwrap());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!appending.is_finished() && !pruning.is_finished(), "both wait");
    drop(held);
    appending.join().unwrap();
    assert_eq!(pruning.join().unwrap(), 1);
    assert!(std::fs::read_to_string(&path).unwrap().contains("NEW"));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Why: a rewrite in place that stopped part of the way would lose lines. A second name of the old file shows that the
/// old file is never written.
#[test]
fn a_rewrite_replaces_the_transcript_and_never_writes_into_it() {
    let (folder, path) = transcript_folder("rename");
    let now = 1_800_000_000.0;
    for (days, text) in [(31.0, "OLD"), (1.0, "NEW")] {
        append(&path, &line_of_age(now, days, text)).unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let second_name = folder.join("second-name.jsonl");
    std::fs::hard_link(&path, &second_name).unwrap();
    assert_eq!(prune(&path, now).unwrap(), 1);
    assert_eq!(std::fs::read(&second_name).unwrap(), before);
    assert_ne!(std::fs::read(&path).unwrap(), before);
    // A rewrite that cannot make its new file leaves the transcript as it was.
    let kept = std::fs::read(&path).unwrap();
    std::fs::create_dir(path.with_extension("jsonl.new")).unwrap();
    assert!(prune(&path, now + 31.0 * 86_400.0).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), kept);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Why: lines arrive while the old ones are removed; none of them may be lost.
#[test]
fn no_line_is_lost_when_lines_arrive_during_rewrites() {
    let (folder, path) = transcript_folder("load");
    let now = 1_800_000_000.0;
    let append_path = path.clone();
    let appending = std::thread::spawn(move || {
        for _ in 0..500 {
            append(&append_path, &line_of_age(now, 31.0, "OLD")).unwrap();
            append(&append_path, &line_of_age(now, 0.0, "NEW")).unwrap();
        }
    });
    while !appending.is_finished() {
        prune(&path, now).unwrap();
    }
    appending.join().unwrap();
    prune(&path, now).unwrap();
    let transcript = std::fs::read_to_string(&path).unwrap();
    assert_eq!((transcript.matches("\"NEW\"").count(), transcript.matches("\"OLD\"").count()), (500, 0));
    std::fs::remove_dir_all(&folder).unwrap();
}
