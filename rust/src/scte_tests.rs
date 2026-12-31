// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The tests of scte.rs.

use super::*;

fn bytes(message: &Message) -> Vec<u8> {
    scte104::user_data_words(message)
}

fn cue(splice_type: SpliceType, event: u32, lead_time: u16, tenths: u16, auto_return: bool) -> Message {
    Message::of(
        (event % 250) as u8,
        Operation::SpliceInsert(SpliceInsert { splice_type: splice_type as u8, event_identifier: event, unique_program_identifier: 1, lead_time_milliseconds: lead_time, break_duration_tenths: tenths, available_number: 0, availables_expected: 0, auto_return }),
    )
}

#[test]
fn a_good_break_is_ok_from_cue_out_to_cue_in() {
    let mut judge = Judge::default();
    let out = judge.hear(&bytes(&cue(SpliceType::StartNormal, 1, 4000, 300, false)), true, 100.0).unwrap();
    assert_eq!((out.verdict, out.summary.as_str()), (Verdict::Ok, "CUE OUT #1, 30.0 S"));
    assert!(judge.break_state(110.0).is_some());
    let back = judge.hear(&bytes(&cue(SpliceType::EndNormal, 1, 4000, 0, false)), true, 130.0).unwrap();
    assert_eq!(back.verdict, Verdict::Ok);
    assert!(judge.break_state(135.0).is_none());
    assert_eq!((judge.messages, judge.ok, judge.warnings, judge.faults), (2, 2, 0, 0));
}

#[test]
fn a_repeat_counts_once_and_a_reused_number_with_other_content_fails() {
    let mut judge = Judge::default();
    let message = bytes(&cue(SpliceType::StartNormal, 1, 4000, 300, false));
    assert!(judge.hear(&message, true, 1.0).is_some());
    assert!(judge.hear(&message, true, 1.02).is_none());
    assert!(judge.hear(&message, true, 1.04).is_none());
    assert_eq!((judge.messages, judge.repeats), (1, 2));
    let other = bytes(&Message { message_number: 1, ..cue(SpliceType::StartNormal, 2, 4000, 300, false) });
    let event = judge.hear(&other, true, 1.5).unwrap();
    assert_eq!(event.verdict, Verdict::Fail);
    assert!(event.reasons.iter().any(|reason| reason.contains("message number 1")));
}

#[test]
fn the_judge_tells_what_is_wrong() {
    let mut judge = Judge::default();
    let short = judge.hear(&bytes(&cue(SpliceType::StartNormal, 5, 1000, 300, false)), true, 1.0).unwrap();
    assert!(short.reasons.iter().any(|reason| reason.contains("pre-roll 1000 ms")));
    // the injector makes its message all the same and answers "pre-roll too small" (SCTE 104 section 9.3.1.2)
    assert_eq!((short.verdict, short.result), (Verdict::Warn, result::TOO_LATE));
    let again = judge.hear(&bytes(&cue(SpliceType::StartNormal, 5, 4000, 300, false)), true, 10.0).unwrap();
    assert!(again.reasons.iter().any(|reason| reason.contains("was used before")));
    assert!(again.reasons.iter().any(|reason| reason.contains("still open")));
    let mut other = Judge::default();
    let lonely = other.hear(&bytes(&cue(SpliceType::EndNormal, 9, 4000, 0, false)), true, 1.0).unwrap();
    assert_eq!(lonely.verdict, Verdict::Warn);
    let zero = other.hear(&bytes(&cue(SpliceType::StartNormal, 10, 4000, 0, true)), true, 2.0).unwrap();
    assert_eq!((zero.verdict, zero.result), (Verdict::Warn, result::SUCCESS), "auto_return counts only with a duration");
    assert!(other.tick(1000.0).is_none(), "and such a break has no length to be over");
    let damaged = other.hear(&bytes(&cue(SpliceType::StartNormal, 11, 4000, 300, false)), false, 3.0).unwrap();
    assert_eq!(damaged.verdict, Verdict::Fail);
    let nonsense = other.hear(&[1, 2, 3], true, 4.0).unwrap();
    assert_eq!(nonsense.summary, "UNREADABLE MESSAGE");
}

#[test]
fn a_break_past_its_duration_is_a_fault_one_time() {
    let mut judge = Judge::default();
    judge.hear(&bytes(&cue(SpliceType::StartNormal, 7, 4000, 100, false)), true, 0.0).unwrap();
    assert!(judge.tick(10.0).is_none(), "4 s pre-roll + 10 s break: not yet over");
    let late = judge.tick(25.0).expect("over its duration");
    assert_eq!(late.verdict, Verdict::Fail);
    assert!(judge.tick(26.0).is_none(), "said once");
}

#[test]
fn an_auto_return_break_ends_by_itself() {
    let mut judge = Judge::default();
    judge.hear(&bytes(&cue(SpliceType::StartNormal, 1, 4000, 100, true)), true, 0.0).unwrap();
    let next = judge.hear(&bytes(&cue(SpliceType::StartNormal, 2, 4000, 100, true)), true, 15.0).unwrap();
    assert_eq!(next.verdict, Verdict::Ok, "{:?}", next.reasons);
    assert!(judge.tick(30.0).is_none());
    assert!(judge.break_state(40.0).is_some(), "4 s pre-roll + 10 s break + 5 s of grace from 15 s: still open at 30 s");
    assert!(judge.tick(34.0).is_none());
    assert!(judge.break_state(34.0).is_none());
}

#[test]
fn a_split_message_is_judged_once_and_its_faults_are_told() {
    use wbs_anc_wire::scte104::ProprietaryCommand;
    let long = Operation::Addition(Addition::Proprietary(ProprietaryCommand { identifier: 0x5742_5350, command: 1, data: vec![7; 600] }));
    let mut message = cue(SpliceType::StartNormal, 1, 4000, 300, true);
    message.operations.push(long);
    let parts = scte104::parts::split(&scte104::encode(&message)).unwrap();
    let mut judge = Judge::default();
    let mut events: Vec<Event> = Vec::new();
    for _ in 0..3 {
        events.extend(parts.iter().filter_map(|part| judge.hear(part, true, 1.0)));
    }
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!((events[0].verdict, events[0].summary.as_str()), (Verdict::Ok, "CUE OUT #1, 30.0 S, AUTO RETURN + PROPRIETARY COMMAND 0x01 OF 0x57425350"));
    assert_eq!((judge.messages, judge.repeats), (1, 2));
    // one part lost, then one never finished
    assert!(judge.hear(&parts[0], true, 5.0).is_none());
    assert!(judge.hear(&parts[2], true, 5.0).unwrap().reasons[0].contains("a part was lost"));
    assert!(judge.hear(&parts[0], true, 6.0).is_none());
    assert!(judge.tick(6.5).is_none());
    assert!(judge.tick(8.0).unwrap().reasons[0].contains("last part did not come"));
    // a damaged part makes the whole message a fault
    message.message_number = 9;
    let parts = scte104::parts::split(&scte104::encode(&message)).unwrap();
    let last = parts.iter().enumerate().filter_map(|(place, part)| judge.hear(part, place != 1, 60.0)).next().unwrap();
    assert_eq!(last.verdict, Verdict::Fail);
}

#[test]
fn a_duplicate_by_its_payload_descriptor_is_a_repeat() {
    let mut judge = Judge::default();
    let mut words = bytes(&cue(SpliceType::StartNormal, 1, 4000, 300, true));
    judge.hear(&words, true, 1.0).unwrap();
    words[0] |= 1;
    assert!(judge.hear(&words, true, 1.02).is_none());
    assert_eq!(judge.repeats, 1);
}

#[test]
fn the_memory_has_a_limit_without_a_clear() {
    let mut judge = Judge::default();
    let segment = |number: u8, event: u32| {
        let body = serde_json::from_str::<Map<String, Value>>(&format!(r#"{{"type_identifier": 48, "event_identifier": {event}}}"#)).unwrap();
        let mut generator = generator_state_for_test();
        generator.message_number = number.wrapping_sub(1);
        generator.segment(&body).unwrap();
        generator.pending.pop_front().unwrap().udw
    };
    for event in 0..20_000u32 {
        let now = f64::from(event) * 0.5;
        judge.hear(&bytes(&Message { message_number: event as u8, ..cue(SpliceType::StartNormal, event, 4000, 10, true) }), true, now).unwrap();
        judge.hear(&segment(event as u8 ^ 0x80, event), true, now + 0.1).unwrap();
        assert!(judge.seen_events.entries.len() <= MOST_REMEMBERED && judge.open_segments.entries.len() <= MOST_REMEMBERED);
        assert!(judge.last_by_number.len() <= 12);
    }
    assert_eq!(judge.forgotten, 2 * (20_000 - MOST_REMEMBERED as u64));
    assert!(judge.seen_events.get(&19_999).is_some() && judge.seen_events.get(&(19_999 - MOST_REMEMBERED as u32)).is_none(), "the oldest goes first");
    judge.tick(10_000.0 + LONGEST_REMEMBERED);
    assert!(judge.seen_events.entries.is_empty() && judge.open_segments.entries.is_empty() && judge.last_by_number.is_empty(), "a day later");
}

#[test]
fn a_timestamp_moves_the_break_and_a_late_order_is_a_fault() {
    let now = 1_800_000_000.0;
    let at = |number: u8, timestamp| bytes(&Message { message_number: number, timestamp, ..cue(SpliceType::StartNormal, u32::from(number), 4000, 300, false) });
    let mut judge = Judge::default();
    let ahead = judge.hear(&at(1, Timestamp::of_coordinated(now + 60.0)), true, now).unwrap();
    assert_eq!(ahead.verdict, Verdict::Ok, "{:?}", ahead.reasons);
    assert_eq!(judge.break_state(now).unwrap().1, -64.0, "60 s and the pre-roll from now");
    // a count from 1970 is read as the sender means it, and told
    let mut judge = Judge::default();
    let from_1970 = judge.hear(&at(9, Timestamp::Utc { seconds: now as u32 + 60, microseconds: 0 }), true, now).unwrap();
    assert_eq!((from_1970.verdict, from_1970.result), (Verdict::Warn, result::SUCCESS));
    assert!(from_1970.reasons[0].contains("counts from 1970"), "{:?}", from_1970.reasons);
    assert_eq!(judge.break_state(now).unwrap().1, -64.0);
    let mut judge = Judge::default();
    let late = judge.hear(&at(2, Timestamp::of_coordinated(now - 30.0)), true, now).unwrap();
    assert_eq!((late.verdict, late.result), (Verdict::Fail, result::TOO_LATE));
    assert!(late.reasons[0].contains("26.0 s after"), "{:?}", late.reasons);
    // 6 s late: late, or a sender without the 18 leap seconds. The judge cannot tell, so it does not refuse
    let doubt = judge.hear(&at(10, Timestamp::of_coordinated(now - 10.0)), true, now).unwrap();
    assert_eq!((doubt.verdict, doubt.result), (Verdict::Warn, result::SUCCESS));
    assert!(doubt.reasons[0].contains("leap seconds"), "{:?}", doubt.reasons);
    let old = judge.hear(&at(3, Timestamp::Utc { seconds: 1, microseconds: 0 }), true, now).unwrap();
    assert!(old.reasons[0].contains("days from the time here"));
    // the timecode of the stream places a VITC timestamp
    let vitc = |minutes| Timestamp::Vitc { hours: 10, minutes, seconds: 0, frames: 0 };
    let mut judge = Judge::default();
    assert!(judge.hear(&at(4, vitc(1)), true, now).unwrap().reasons[0].contains("no timecode"));
    let mut judge = Judge::default();
    judge.hear_timecode(&crate::st2110_40::Timecode { hours: 10, minutes: 0, seconds: 0, frames: 0, drop_frame: false }, now);
    assert_eq!(judge.hear(&at(5, vitc(1)), true, now).unwrap().verdict, Verdict::Ok);
    assert_eq!(judge.break_state(now).unwrap().1, -64.0);
    assert_eq!(judge.hear(&at(6, Timestamp::Vitc { hours: 9, minutes: 59, seconds: 50, frames: 0 }), true, now).unwrap().result, result::TOO_LATE);
    assert_eq!(judge.hear(&at(7, Timestamp::Vitc { hours: 24, minutes: 0, seconds: 0, frames: 0 }), true, now).unwrap().result, result::INVALID_MESSAGE_SYNTAX);
    assert!(judge.hear(&at(8, Timestamp::Gpi { number: 5, edge: 1 }), true, now).unwrap().reasons.iter().any(|reason| reason.contains("contact 5")));
    assert_eq!(judge.hear(&at(11, Timestamp::Gpi { number: 5, edge: 2 }), true, now).unwrap().result, result::INVALID_MESSAGE_SYNTAX);
}

#[test]
fn the_operations_beside_a_splice_are_judged() {
    use wbs_anc_wire::scte104::{InsertDescriptor, TimeOfDay, Tones};
    let now = 1_800_000_000.0;
    let judged = |operations: Vec<Operation>| {
        let mut judge = Judge::default();
        let event = judge.hear(&bytes(&Message { operations, ..Message::of(1, Operation::SpliceNull) }), true, now).unwrap();
        (event.verdict, event.summary, event.reasons.join(" "))
    };
    let beside = |addition: Addition| judged(vec![Operation::SpliceNull, Operation::Addition(addition)]);
    let time = TimeOfDay { seconds: now as u64 + 37, nanoseconds: 0, coordinated_universal_time_offset: 37 };
    for good in [
        Addition::Tier(LARGEST_TIER),
        Addition::Time(time),
        Addition::Tones(Tones { lead_time_tenths: 15, keys: b"1234#".to_vec() }),
        Addition::Availables(vec![1]),
        Addition::Descriptor(InsertDescriptor { count: 1, images: vec![0xF0, 4, 1, 2, 3, 4] }),
    ] {
        assert_eq!(beside(good.clone()).0, Verdict::Ok, "{good:?}");
    }
    for (bad, verdict) in [
        (Addition::Tier(0x1000), Verdict::Fail),
        (Addition::Time(TimeOfDay { seconds: now as u64, ..time }), Verdict::Warn),
        (Addition::Time(TimeOfDay { nanoseconds: 1_000_000_000, ..time }), Verdict::Fail),
        (Addition::Tones(Tones { lead_time_tenths: 15, keys: b"12345678".to_vec() }), Verdict::Fail),
        (Addition::Tones(Tones { lead_time_tenths: 15, keys: vec![0x1B] }), Verdict::Fail),
        (Addition::Availables(Vec::new()), Verdict::Warn),
        (Addition::Descriptor(InsertDescriptor { count: 2, images: vec![0xF0, 4, 1, 2, 3, 4] }), Verdict::Fail),
    ] {
        assert_eq!(beside(bad.clone()).0, verdict, "{bad:?}");
    }
    // a message begins with an order (SCTE 104 section 8.2.3.1)
    let alone = judged(vec![Operation::Addition(Addition::Tier(1))]);
    assert!(alone.0 == Verdict::Fail && alone.2.contains("begins with operation 0x010F"), "{alone:?}");
    // a proprietary command is an order of its own (table 8-4), so a tier may follow it, and a time descriptor should not
    let command = || Operation::Addition(Addition::Proprietary(wbs_anc_wire::scte104::ProprietaryCommand { identifier: 1, command: 2, data: Vec::new() }));
    assert_eq!(judged(vec![command()]).0, Verdict::Ok);
    assert_eq!(judged(vec![command(), Operation::Addition(Addition::Tier(1))]).0, Verdict::Ok);
    assert!(judged(vec![command(), Operation::Addition(Addition::Time(time))]).2.contains("belongs to a splice"));
    // the keys A to D are in SCTE 104
    assert_eq!(beside(Addition::Tones(Tones { lead_time_tenths: 15, keys: b"12AD".to_vec() })).0, Verdict::Warn);
    // the tones end before the splice: 5 s of tones on a pre-roll of 4 s
    let splice = |lead_time| Operation::SpliceInsert(SpliceInsert { splice_type: 1, event_identifier: 1, unique_program_identifier: 1, lead_time_milliseconds: lead_time, break_duration_tenths: 300, available_number: 0, availables_expected: 0, auto_return: true });
    let tones = |tenths| Operation::Addition(Addition::Tones(Tones { lead_time_tenths: tenths, keys: b"12".to_vec() }));
    assert_eq!(judged(vec![splice(4000), tones(40)]).0, Verdict::Ok);
    assert!(judged(vec![splice(4000), tones(50)]).2.contains("the tones end 5000 ms before"));
    // an operation that is not known is named in the answer (table 14-1)
    let mut judge = Judge::default();
    let unknown = judge.hear(&bytes(&Message { operations: vec![Operation::SpliceNull, Operation::Unknown { operation_identifier: 0x0111, data: vec![0] }], ..Message::of(1, Operation::SpliceNull) }), true, now).unwrap();
    assert_eq!((unknown.result, unknown.result_extension), (result::UNKNOWN_OPERATION, 0x0111));
    let version = judge.hear(&bytes(&Message { protocol_version: 1, ..Message::of(2, Operation::SpliceNull) }), true, now).unwrap();
    assert_eq!(version.result, result::VERSION_MISMATCH);
    let section_version = judge.hear(&bytes(&Message { scte35_protocol_version: 1, ..Message::of(3, Operation::SpliceNull) }), true, now).unwrap();
    assert_eq!((section_version.verdict, section_version.result), (Verdict::Fail, result::INVALID_MESSAGE_SYNTAX));
}

#[test]
fn the_generator_sends_sub_segments() {
    let mut generator = generator_state_for_test();
    let body = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
    generator.segment(&body(r#"{"type_identifier": 52, "sub_segment_number": 1, "sub_segments_expected": 2}"#)).unwrap();
    let (message, _) = scte104::read_user_data_words(&generator.pending[0].udw).unwrap();
    let Operation::Segmentation(segmentation) = &message.operations[1] else { panic!("{message:?}") };
    assert_eq!(segmentation.sub_segments, Some(SubSegments { number: 1, expected: 2 }));
    for wrong in [r#"{"type_identifier": 52, "sub_segment_number": 1}"#, r#"{"type_identifier": 52, "sub_segment_number": 256, "sub_segments_expected": 2}"#] {
        assert!(generator.segment(&body(wrong)).is_err());
    }
    let mut judge = Judge::default();
    assert_eq!(judge.hear(&generator.pending[0].udw, true, 1.0).unwrap().verdict, Verdict::Ok);
    generator.segment(&body(r#"{"type_identifier": 16, "sub_segment_number": 3, "sub_segments_expected": 2}"#)).unwrap();
    assert_eq!(judge.hear(&generator.pending[1].udw, true, 2.0).unwrap().reasons.len(), 2);
}

#[test]
fn a_upid_too_long_for_one_packet_is_refused() {
    let mut generator = generator_state_for_test();
    let body = |length: usize| serde_json::from_str::<Map<String, Value>>(&format!(r#"{{"type_identifier": 48, "upid": "{}"}}"#, "A".repeat(length))).unwrap();
    assert!(generator.segment(&body(LONGEST_UPID + 1)).is_err());
    generator.segment(&body(LONGEST_UPID)).unwrap();
    assert!(generator.pending[0].udw.len() <= 255);
}

#[test]
fn a_time_signal_needs_its_descriptor_and_an_end_needs_its_start() {
    let mut judge = Judge::default();
    let bare = judge.hear(&bytes(&Message::of(1, Operation::TimeSignal { lead_time_milliseconds: 5000 })), true, 1.0).unwrap();
    assert_eq!(bare.verdict, Verdict::Warn);
    let descriptor = |type_identifier: u8, event: u32| Segmentation {
        event_identifier: event, cancel: false, duration_seconds: 30, upid_type: 0, upid: Vec::new(), type_identifier, segment_number: 1, segments_expected: 1, duration_extension_frames: 0,
        delivery_not_restricted: true, web_delivery_allowed: true, no_regional_blackout: true, archive_allowed: true, device_restrictions: 3, sub_segments: None,
    };
    let message = |number: u8, type_identifier: u8, event: u32| Message { message_number: number, operations: vec![Operation::TimeSignal { lead_time_milliseconds: 5000 }, Operation::Segmentation(descriptor(type_identifier, event))], ..Message::of(number, Operation::SpliceNull) };
    let start = judge.hear(&bytes(&message(2, 0x30, 70)), true, 5.0).unwrap();
    assert_eq!((start.verdict, start.summary.as_str()), (Verdict::Ok, "TIME SIGNAL, PRE-ROLL 5000 MS + PROVIDER ADVERTISEMENT START #70, 30 S"));
    assert_eq!(judge.hear(&bytes(&message(3, 0x31, 70)), true, 40.0).unwrap().verdict, Verdict::Ok);
    assert_eq!(judge.hear(&bytes(&message(4, 0x31, 71)), true, 50.0).unwrap().verdict, Verdict::Warn);
}

#[test]
fn the_generator_makes_orders_that_the_judge_accepts() {
    let mut generator = generator_state_for_test();
    generator.splice("cue_out", 30.0, 4000, false, None).unwrap();
    let out_event = generator.last_event_identifier;
    generator.splice("cue_in", 0.0, 4000, false, None).unwrap();
    generator.segment(&serde_json::from_str::<Map<String, Value>>(r#"{"type_identifier": 48, "duration_seconds": 30}"#).unwrap()).unwrap();
    generator.segment(&serde_json::from_str::<Map<String, Value>>(r#"{"type_identifier": 49}"#).unwrap()).unwrap();
    assert!(generator.splice("explode", 1.0, 0, false, None).is_err());
    let mut judge = Judge::default();
    let mut now = -30.0;
    let sent: Vec<Vec<u8>> = generator.pending.iter().map(|pending| pending.udw.clone()).collect();
    assert_eq!(sent.len(), 4);
    for udw in &sent {
        now += 30.0;
        let event = judge.hear(udw, true, now).expect("a new number each");
        assert_eq!(event.verdict, Verdict::Ok, "{}: {:?}", event.summary, event.reasons);
    }
    assert!(judge.break_state(now).is_none(), "the cue in names event {out_event}");
}

/// Gives a generator that is not the process-wide one. Why: a test must not share state with another.
fn generator_state_for_test() -> Generator {
    Generator {
        enable: true, heartbeat: false, automation_system_index: 0, message_number: 0, next_event_identifier: 100, last_event_identifier: 0, pending: VecDeque::new(), orders: Vec::new(), sent: 0,
        error: String::new(), log: VecDeque::new(),
        sequencer: Sequencer { enable: false, break_seconds: 30, every_seconds: 120, lead_time_milliseconds: 4000, next_cue_out: None, cue_in_at: None },
        last_heartbeat: None,
    }
}

#[test]
fn the_sequencer_cues_out_and_back_in() {
    let mut generator = generator_state_for_test();
    generator.sequencer = Sequencer { enable: true, break_seconds: 10, every_seconds: 60, lead_time_milliseconds: 4000, next_cue_out: Some(Instant::now()), cue_in_at: None };
    generator.tick(Instant::now());
    assert_eq!(generator.pending.len(), 1, "the cue out");
    assert!(generator.sequencer.cue_in_at.is_some());
    let at = generator.sequencer.cue_in_at.unwrap().0;
    generator.tick(at + Duration::from_millis(1));
    assert_eq!(generator.pending.len(), 2, "the cue in");
    assert!(generator.sequencer.cue_in_at.is_none());
}

#[test]
fn the_generator_sends_each_addition_beside_its_order_and_reads_it_back() {
    use wbs_anc_wire::scte104::{InsertDescriptor, ProprietaryCommand, TimeOfDay, Tones};
    let body = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
    let mut generator = generator_state_for_test();
    let additions = r#"{"tier": 12, "avail_identifiers": [1001, 4294967295], "tones": {"keys": "12*#"}, "descriptors": ["f0 04 57425350", "0008435545490000002A"],
        "time": {"tai_seconds": 1800000037, "tai_nanoseconds": 500000000, "utc_offset": 37}}"#;
    let request = body(&format!(r#"{{"additions": {additions}}}"#));
    generator.splice_with("cue_out", (30.0, 4000, true), Some(7), scte_additions::additions_of(&request, 4000).unwrap()).unwrap();
    let (message, _) = scte104::read_user_data_words(&generator.pending[0].udw).unwrap();
    let beside = vec![
        Addition::Tier(12),
        Addition::Availables(vec![1001, u32::MAX]),
        // the tones get the pre-roll of the splice: 4000 milliseconds are 40 tenths
        Addition::Tones(Tones { lead_time_tenths: 40, keys: b"12*#".to_vec() }),
        Addition::Descriptor(InsertDescriptor { count: 2, images: vec![0xF0, 4, b'W', b'B', b'S', b'P', 0, 8, b'C', b'U', b'E', b'I', 0, 0, 0, 42] }),
        Addition::Time(TimeOfDay { seconds: 1_800_000_037, nanoseconds: 500_000_000, coordinated_universal_time_offset: 37 }),
    ];
    assert!(matches!(message.operations[0], Operation::SpliceInsert(_)), "the order is first");
    assert_eq!(message.operations[1..], beside.iter().cloned().map(Operation::Addition).collect::<Vec<_>>());
    assert!(generator.log[0].ends_with("SENT CUE OUT #7, 30.0 S + TIER 12 + 2 AVAIL + TONES 12*# + 2 DESCRIPTORS + TIME"), "{}", generator.log[0]);
    assert_eq!(generator.orders[0].0, message.operations, "the connection to an injector gets the same");
    let mut judge = Judge::default();
    let event = judge.hear(&generator.pending[0].udw, true, 1_800_000_000.0).unwrap();
    assert_eq!(event.verdict, Verdict::Ok, "{:?}", event.reasons);

    // beside a time signal, after its segmentation descriptor
    generator.segment(&body(r#"{"type_identifier": 48, "additions": {"tier": 4095, "time": true}}"#)).unwrap();
    let (message, _) = scte104::read_user_data_words(&generator.pending[1].udw).unwrap();
    assert!(matches!(message.operations[..], [Operation::TimeSignal { .. }, Operation::Segmentation(_), Operation::Addition(Addition::Tier(4095)), Operation::Addition(Addition::Time(_))]), "{message:?}");
    let event = judge.hear(&generator.pending[1].udw, true, wbs_common::now_seconds()).unwrap();
    assert_eq!(event.verdict, Verdict::Ok, "the time is the time here: {:?}", event.reasons);

    // a proprietary command is an order of its own
    generator.proprietary(&body(r#"{"identifier": 1234567, "command": 123, "data": "596F21"}"#)).unwrap();
    let (message, _) = scte104::read_user_data_words(&generator.pending[2].udw).unwrap();
    assert_eq!(message.operations, [Operation::Addition(Addition::Proprietary(ProprietaryCommand { identifier: 1_234_567, command: 123, data: b"Yo!".to_vec() }))]);
    assert_eq!(judge.hear(&generator.pending[2].udw, true, 5.0).unwrap().verdict, Verdict::Ok);
    assert!(would_start(&body(r#"{"generator": {"proprietary": {"identifier": 1, "command": 2}}}"#)));
}

#[test]
fn the_generator_refuses_what_the_standard_forbids_and_sends_nothing() {
    let body = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
    let mut generator = generator_state_for_test();
    for wrong in [
        r#"{"tier": 4096}"#,
        r#"{"tier": -1}"#,
        r#"{"avail_identifiers": []}"#,
        r#"{"avail_identifiers": [4294967296]}"#,
        r#"{"avail_identifiers": 5}"#,
        r#"{"tones": {"keys": ""}}"#,
        r#"{"tones": {"keys": "12345678"}}"#,
        r#"{"tones": {"keys": "12E"}}"#,
        r#"{"tones": {"keys": "12", "pre_roll_tenths": 256}}"#,
        r#"{"tones": "12"}"#,
        r#"{"descriptors": []}"#,
        r#"{"descriptors": ["F0"]}"#,
        r#"{"descriptors": ["F00457425350FF"]}"#,
        r#"{"descriptors": ["F0045742535"]}"#,
        r#"{"descriptors": ["F0 04 57 42 53 ZZ"]}"#,
        r#"{"time": false}"#,
        r#"{"time": {"tai_seconds": 1, "tai_nanoseconds": 1000000000, "utc_offset": 37}}"#,
        r#"{"time": {"tai_seconds": 281474976710656, "tai_nanoseconds": 0, "utc_offset": 37}}"#,
        r#"{"time": {"tai_seconds": 1}}"#,
        r#"{"teir": 1}"#,
        r#"[1]"#,
    ] {
        let request = body(&format!(r#"{{"type_identifier": 48, "additions": {wrong}}}"#));
        assert!(scte_additions::additions_of(&request, 4000).is_err(), "{wrong}");
        assert!(generator.segment(&request).is_err(), "{wrong}");
    }
    for wrong in [r#"{"command": 1}"#, r#"{"identifier": 4294967296, "command": 1}"#, r#"{"identifier": 1, "command": 256}"#, r#"{"identifier": 1, "command": 1, "data": "ABC"}"#, r#"{"identifier": 1, "command": 1, "data": 5}"#] {
        assert!(generator.proprietary(&body(wrong)).is_err(), "{wrong}");
    }
    // a message that does not fit in one packet
    let long = format!(r#"{{"identifier": 1, "command": 1, "data": "{}"}}"#, "00".repeat(234));
    assert!(generator.proprietary(&body(&long)).unwrap_err().contains("255 bytes"));
    generator.proprietary(&body(&long.replacen("00", "", 1))).unwrap();
    assert_eq!(generator.pending.len(), 1, "254 bytes fit, and nothing else was sent");
    assert_eq!((generator.pending[0].udw.len(), generator.message_number, generator.next_event_identifier), (255, 1, 100), "no number was used by what was refused");
    let many = body(r#"{"additions": {"avail_identifiers": [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56]}}"#);
    let additions = scte_additions::additions_of(&many, 4000).unwrap();
    assert!(generator.splice_with("cue_out", (30.0, 4000, true), Some(1), additions).unwrap_err().contains("one ancillary packet"));
    assert_eq!(generator.pending.len(), 1);
}
