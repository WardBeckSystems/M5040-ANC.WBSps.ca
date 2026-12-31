// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! SCTE (Society of Cable Telecommunications Engineers) 104 messages: the captures of m1tk4/wireshark-scte (MIT licence, see NOTICE), every operation
//! there and back, messages split over packets, messages of a connection, timestamps, and damaged bytes.

use std::collections::BTreeMap;

use wbs_anc_wire::scte104::frames::Frames;
use wbs_anc_wire::scte104::parts::{split, PartError, Reassembly, Whole, LONGEST_REASSEMBLY_SECONDS};
use wbs_anc_wire::scte104::operation::{usage, Usage};
use wbs_anc_wire::scte104::single::{result_name, SessionTime, SingleMessage, SingleOperation, NO_RESULT};
use wbs_anc_wire::scte104::time::Count;
use wbs_anc_wire::scte104::{
    decode, encode, Addition, DecodeError, InsertDescriptor, Message, Operation, ProprietaryCommand, Segmentation, SpliceInsert, SubSegments, TimeOfDay, Timestamp, Tones,
    MAXIMUM_MESSAGE_BYTES, MULTIPLE_OPERATION,
};

fn captures() -> BTreeMap<&'static str, Vec<u8>> {
    include_str!("reference/wireshark-scte.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let (name, digits) = line.split_once('\t').unwrap();
            (name, (0..digits.len()).step_by(2).map(|place| u8::from_str_radix(&digits[place..place + 2], 16).unwrap()).collect())
        })
        .collect()
}

fn order(name: &str) -> Message {
    let bytes = &captures()[name];
    let (message, size) = decode(bytes).unwrap();
    assert_eq!(usize::from(size), bytes.len());
    message
}

fn single(name: &str) -> SingleMessage {
    SingleMessage::decode(&captures()[name]).unwrap()
}

fn segmentation(sub_segments: Option<SubSegments>) -> Segmentation {
    Segmentation {
        event_identifier: 7,
        cancel: false,
        duration_seconds: 30,
        upid_type: 0x0C,
        upid: b"WBSP1".to_vec(),
        type_identifier: 0x34,
        segment_number: 1,
        segments_expected: 2,
        duration_extension_frames: 3,
        delivery_not_restricted: false,
        web_delivery_allowed: true,
        no_regional_blackout: false,
        archive_allowed: true,
        device_restrictions: 2,
        sub_segments,
    }
}

/// A message of 21 bytes and this many more.
fn long_message(proprietary_bytes: usize) -> Message {
    let data = (0..proprietary_bytes).map(|place| place as u8).collect();
    Message::of(9, Operation::Addition(Addition::Proprietary(ProprietaryCommand { identifier: 1, command: 2, data })))
}

#[test]
fn every_capture_is_read_and_written_again_byte_for_byte() {
    let captures = captures();
    assert_eq!(captures.len(), 22);
    for (name, bytes) in &captures {
        if bytes.starts_with(&MULTIPLE_OPERATION.to_be_bytes()) {
            let (message, _) = decode(bytes).unwrap();
            assert!(message.operations.iter().all(|operation| !matches!(operation, Operation::Unknown { .. })), "{name}: {message:?}");
            assert_eq!(&encode(&message), bytes, "{name}");
        } else {
            let message = SingleMessage::decode(bytes).unwrap();
            assert!(!matches!(message.operation, SingleOperation::Unknown { .. }), "{name}: {message:?}");
            assert_eq!(&message.encode(), bytes, "{name}");
        }
    }
}

#[test]
fn the_captured_operations_have_the_values_that_the_dissector_shows() {
    let operations = order("misc-descriptors").operations;
    assert_eq!(operations[1], Operation::Addition(Addition::Availables(vec![1001, 1002, 1003])));
    let time = TimeOfDay { seconds: 1_768_324_496, nanoseconds: 500_000_000, coordinated_universal_time_offset: 37 };
    assert_eq!(operations[2], Operation::Addition(Addition::Time(time)));
    assert_eq!(time.coordinated_seconds(), 1_768_324_459.5);
    assert_eq!(operations[3], Operation::Addition(Addition::Tones(Tones { lead_time_tenths: 15, keys: b"1234#".to_vec() })));
    let command = ProprietaryCommand { identifier: 1_234_567, command: 123, data: b"Yo!Yo!Yo!Some Data Here!".to_vec() };
    assert_eq!(operations[4], Operation::Addition(Addition::Proprietary(command)));
    assert_eq!(order("tier").operations[1], Operation::Addition(Addition::Tier(12)));
    let Operation::Segmentation(long) = &order("time_signal-pas-long").operations[1] else { panic!() };
    assert_eq!((long.type_identifier, long.upid_type, long.sub_segments), (0x30, 0x01, Some(SubSegments { number: 1, expected: 2 })));
    let Operation::Segmentation(short) = &order("time_signal-chapter-start-companion").operations[1] else { panic!() };
    assert_eq!((short.type_identifier, short.sub_segments), (0x20, None));
}

#[test]
fn the_captured_session_messages_have_their_fields() {
    let request = single("init_request");
    assert_eq!((request.operation, request.result, request.result_extension), (SingleOperation::InitialiseRequest, NO_RESULT, NO_RESULT));
    assert_eq!((single("init_response").operation, single("init_response").result), (SingleOperation::InitialiseResponse, 100));
    assert_eq!(single("alive_request-short").operation, SingleOperation::AliveRequest { time: None });
    let SingleOperation::AliveRequest { time: Some(time) } = single("alive_request-long").operation else { panic!() };
    // 8 January 2026, 03:47:57.257 UTC (Coordinated Universal Time): the count is from 1980 and has the 18 leap seconds in it (section 12.4.1)
    assert_eq!(time.coordinated_seconds(), 1_767_844_077.257);
    assert_eq!(SessionTime::from_coordinated(1_767_844_077.257), time);
    assert!(time.is_told() && !SessionTime { seconds: 0, microseconds: 0 }.is_told());
    let injected = single("inject_response");
    assert_eq!((injected.operation, injected.message_number, injected.splice_process_identifier_index), (SingleOperation::InjectResponse { message_number: 0xB0 }, 2, 4000));
    assert_eq!(single("inject_complete_response-scte104_cli_npm").operation, SingleOperation::InjectCompleteResponse { message_number: 3, cue_message_count: 0 });
}

#[test]
fn every_operation_goes_there_and_back() {
    let additions = [
        Addition::Descriptor(InsertDescriptor { count: 2, images: vec![0x00, 8, b'C', b'U', b'E', b'I', 0, 0, 0, 1, 0xF0, 4, b'W', b'B', b'S', b'P'] }),
        Addition::Descriptor(InsertDescriptor { count: 0, images: Vec::new() }),
        Addition::Tones(Tones { lead_time_tenths: 255, keys: b"*0#".to_vec() }),
        Addition::Availables(Vec::new()),
        Addition::Availables(vec![u32::MAX; 255]),
        Addition::Proprietary(ProprietaryCommand { identifier: u32::MAX, command: 0, data: Vec::new() }),
        Addition::Tier(0xFFF),
        Addition::Time(TimeOfDay { seconds: TimeOfDay::MOST_SECONDS, nanoseconds: 999_999_999, coordinated_universal_time_offset: u16::MAX }),
    ];
    let mut operations: Vec<Operation> = additions.into_iter().map(Operation::Addition).collect();
    operations.extend([None, Some(SubSegments { number: 0, expected: 0 }), Some(SubSegments { number: 3, expected: 4 })].map(|sub_segments| Operation::Segmentation(segmentation(sub_segments))));
    for operation in &operations {
        let message = Message::of(1, operation.clone());
        assert_eq!(decode(&encode(&message)).unwrap().0, message);
    }
    let all = Message { operations, ..Message::of(1, Operation::SpliceNull) };
    assert_eq!(decode(&encode(&all)).unwrap().0, all);
}

#[test]
fn single_messages_go_there_and_back() {
    for operation in [
        SingleOperation::GeneralResponse,
        SingleOperation::AliveResponse { time: None },
        SingleOperation::AliveResponse { time: Some(SessionTime { seconds: 1, microseconds: 2 }) },
        SingleOperation::InjectCompleteResponse { message_number: 255, cue_message_count: 254 },
        SingleOperation::Unknown { operation_identifier: 0x0009, data: vec![1, 2, 3] },
        SingleOperation::Unknown { operation_identifier: 0x0003, data: vec![1, 2, 3] },
    ] {
        let message = SingleMessage { result: 100, splice_process_identifier_index: 0x1234, ..SingleMessage::request(8, operation) };
        assert_eq!(SingleMessage::decode(&message.encode()), Ok(message));
    }
    assert_eq!(result_name(100), "SUCCESS");
    assert_eq!(result_name(125), "UNKNOWN OPERATION");
    assert_eq!((result_name(99), result_name(128), result_name(129)), ("", "ANSWER OF A PROXY", ""));
}

#[test]
fn each_operation_is_what_table_8_4_says() {
    for normal in [0x0100, 0x0101, 0x0102, 0x0103, 0x0104, 0x0105, 0x010C] {
        assert_eq!(usage(normal), Usage::Normal, "{normal:#06X}");
    }
    for supplemental in [0x0106, 0x0107, 0x0108, 0x0109, 0x010A, 0x010B, 0x010D, 0x010E, 0x010F, 0x0110, 0x0111, 0x0113] {
        assert_eq!(usage(supplemental), Usage::Supplemental, "{supplemental:#06X}");
    }
    for control in [0x0112, 0x0300, 0x0301] {
        assert_eq!(usage(control), Usage::Control, "{control:#06X}");
    }
    for other in [0x0000, 0x00FF, 0x0114, 0x02FF, 0x0302, 0xC000, 0xFFFF] {
        assert_eq!(usage(other), Usage::NotInTheTable, "{other:#06X}");
    }
}

#[test]
fn the_keys_of_the_standard_are_more_than_those_of_the_descriptor() {
    let tones = |keys: &[u8]| Tones { lead_time_tenths: 0, keys: keys.to_vec() };
    assert!(tones(b"0123456789*#ABCD").are_keys_of_the_standard() && !tones(b"12E").are_keys_of_the_standard() && !tones(b"a").are_keys_of_the_standard());
    assert!(tones(b"12*#").are_valid() && !tones(b"12A").are_valid() && !tones(b"").are_valid() && !tones(b"12345678").are_valid());
}

#[test]
fn a_wrong_length_keeps_an_operation_as_bytes() {
    for (operation_identifier, data) in [
        (0x0109, vec![1, 3, b'1', b'2']),
        (0x0109, vec![1, 1, b'1', b'2']),
        (0x010A, vec![2, 0, 0, 0, 1]),
        (0x010C, vec![0, 0, 0, 1]),
        (0x010F, vec![1]),
        (0x0110, vec![0; 11]),
        (0x0110, vec![0; 13]),
        (0x0108, vec![]),
        (0x0111, vec![1, 2]),
    ] {
        let message = Message::of(1, Operation::Unknown { operation_identifier, data });
        assert_eq!(decode(&encode(&message)).unwrap().0, message);
    }
}

#[test]
fn the_sub_segment_flag_decides_if_the_fields_mean_something() {
    let with = |extra: &[u8]| {
        let Operation::Unknown { data, .. } = as_bytes(&Operation::Segmentation(segmentation(None))) else { panic!() };
        decode(&encode(&Message::of(1, Operation::Unknown { operation_identifier: 0x010B, data: [&data[..], extra].concat() }))).unwrap().0.operations.remove(0)
    };
    assert_eq!(with(&[0]), Operation::Segmentation(segmentation(None)));
    assert_eq!(with(&[0, 5, 6]), Operation::Segmentation(segmentation(None)));
    assert_eq!(with(&[1, 5, 6]), Operation::Segmentation(segmentation(Some(SubSegments { number: 5, expected: 6 }))));
    assert!(matches!(with(&[1, 5]), Operation::Unknown { .. }));
}

/// Gives the operation as its identifier and data.
fn as_bytes(operation: &Operation) -> Operation {
    let bytes = encode(&Message::of(1, operation.clone()));
    Operation::Unknown { operation_identifier: u16::from_be_bytes([bytes[12], bytes[13]]), data: bytes[16..].to_vec() }
}

#[test]
fn inserted_descriptors_are_counted() {
    let insert = |count, images: &[u8]| InsertDescriptor { count, images: images.to_vec() };
    assert_eq!(insert(2, &[1, 0, 2, 1, 9]).descriptors(), Some(vec![&[1u8, 0][..], &[2, 1, 9]]));
    assert_eq!(insert(0, &[]).descriptors(), Some(Vec::new()));
    for wrong in [insert(1, &[1, 0, 2, 1, 9]), insert(3, &[1, 0, 2, 1, 9]), insert(1, &[1, 2, 9]), insert(1, &[1]), insert(2, &[1, 0, 2])] {
        assert_eq!(wrong.descriptors(), None, "{wrong:?}");
    }
}

fn whole(bytes: &[u8]) -> Whole {
    Whole { bytes: bytes.to_vec(), clean: true, another_was_cut_off: false }
}

#[test]
fn a_split_message_is_put_together() {
    let bytes = encode(&long_message(700));
    let parts = split(&bytes).unwrap();
    assert_eq!(parts.iter().map(|part| (part[0], part.len())).collect::<Vec<_>>(), [(0x0C, 255), (0x0E, 255), (0x0A, 1 + bytes.len() - 508)]);
    let mut reassembly = Reassembly::default();
    // the same message three times, as a sender repeats it
    for turn in 0..3 {
        let now = f64::from(turn) * 0.02;
        assert_eq!(reassembly.take(&parts[0], true, now), Ok(None));
        assert_eq!(reassembly.take(&parts[1], true, now), Ok(None));
        assert_eq!(reassembly.take(&parts[2], true, now), Ok(Some(whole(&bytes))));
    }
    let short = encode(&long_message(1));
    assert_eq!(split(&short), Some(vec![[&[0x08][..], &short].concat()]));
    assert_eq!(split(&encode(&long_message(254 - 21))).unwrap().len(), 1, "254 bytes fit");
    assert_eq!(split(&encode(&long_message(255 - 21))).unwrap().len(), 2);
    assert_eq!(split(&bytes[1..]), None);
}

#[test]
fn a_split_message_with_a_part_missing_is_refused() {
    let bytes = encode(&long_message(700));
    let parts = split(&bytes).unwrap();
    let mut reassembly = Reassembly::default();
    reassembly.take(&parts[0], true, 0.0).unwrap();
    assert_eq!(reassembly.take(&parts[2], true, 0.0), Err(PartError::Incomplete { said: bytes.len(), received: bytes.len() - 254 }));
    for later in &parts[1..] {
        assert_eq!(reassembly.take(later, true, 0.0), Err(PartError::WithoutStart));
    }
    // the last part is lost, and the next copy is whole
    reassembly.take(&parts[0], true, 0.0).unwrap();
    reassembly.take(&parts[1], true, 0.0).unwrap();
    reassembly.take(&parts[0], true, 0.02).unwrap();
    reassembly.take(&parts[1], false, 0.02).unwrap();
    assert_eq!(reassembly.take(&parts[2], true, 0.02), Ok(Some(Whole { bytes: bytes.clone(), clean: false, another_was_cut_off: true })));
}

#[test]
fn a_split_message_that_never_ends_is_dropped() {
    let parts = split(&encode(&long_message(700))).unwrap();
    let mut reassembly = Reassembly::default();
    reassembly.take(&parts[0], true, 10.0).unwrap();
    assert_eq!(reassembly.expire(10.0 + LONGEST_REASSEMBLY_SECONDS), None);
    assert_eq!(reassembly.expire(10.1 + LONGEST_REASSEMBLY_SECONDS), Some(PartError::Unfinished { received: 254 }));
    assert_eq!(reassembly.expire(20.0), None, "said once");
    reassembly.take(&parts[0], true, 30.0).unwrap();
    assert_eq!(reassembly.take(&parts[1], true, 40.0), Err(PartError::Unfinished { received: 254 }), "a part of a later message");
}

#[test]
fn a_split_message_has_a_largest_size() {
    let most = long_message(MAXIMUM_MESSAGE_BYTES - 21);
    let parts = split(&encode(&most)).unwrap();
    let mut reassembly = Reassembly::default();
    let results: Vec<_> = parts.iter().map(|part| reassembly.take(part, true, 0.0)).collect();
    assert_eq!(results.last().unwrap().as_ref().unwrap().as_ref().unwrap().bytes.len(), MAXIMUM_MESSAGE_BYTES);
    assert_eq!(split(&encode(&long_message(MAXIMUM_MESSAGE_BYTES - 20))), None);
    // it says at once that it will be too long
    let first = [&[0x0C][..], &encode(&long_message(MAXIMUM_MESSAGE_BYTES - 20))[..254]].concat();
    assert_eq!(reassembly.take(&first, true, 0.0), Err(PartError::TooLong(MAXIMUM_MESSAGE_BYTES + 1)));
    // it says a small size, and does not stop
    reassembly.take(&parts[0][..5], true, 0.0).unwrap();
    let endless = [&[0x0E][..], &[0; 254]].concat();
    let stopped = (0..100).position(|_| reassembly.take(&endless, true, 0.0).is_err()).unwrap();
    assert!(stopped <= MAXIMUM_MESSAGE_BYTES / 254 + 1);
}

#[test]
fn a_connection_is_cut_into_messages_wherever_the_bytes_break() {
    let captures = captures();
    let stream: Vec<u8> = captures.values().flatten().copied().collect();
    for step in [1, 2, 3, 7, 50, stream.len()] {
        let mut frames = Frames::new(MAXIMUM_MESSAGE_BYTES);
        let mut messages = Vec::new();
        for bytes in stream.chunks(step) {
            frames.push(bytes);
            while let Some(message) = frames.take_message().unwrap() {
                messages.push(message);
            }
        }
        assert!(messages.iter().eq(captures.values()), "steps of {step}");
    }
}

#[test]
fn a_size_that_cannot_be_right_is_refused() {
    for (bytes, size) in [([0xFF, 0xFF, 0, 11], 11), ([0, 1, 0, 12], 12), ([0, 1, 0, 0], 0), ([0xFF, 0xFF, 0x10, 0x01], 4097), ([0xFF, 0xFF, 0xFF, 0xFF], 65_535)] {
        let mut frames = Frames::new(MAXIMUM_MESSAGE_BYTES);
        frames.push(&bytes[..3]);
        assert_eq!(frames.take_message(), Ok(None));
        frames.push(&bytes[3..]);
        assert_eq!(frames.take_message().unwrap_err().size, size);
    }
}

#[test]
fn timestamps_are_checked_and_placed() {
    let timestamp = |name| order(name).timestamp;
    assert_eq!(timestamp("timestamp-VITC"), Timestamp::Vitc { hours: 12, minutes: 34, seconds: 56, frames: 12 });
    assert_eq!(timestamp("timestamp-GPI"), Timestamp::Gpi { number: 5, edge: 2 });
    let sent = timestamp("timestamp-UTC");
    let Timestamp::Utc { seconds, microseconds } = sent else { panic!() };
    // the capture counts from 1970, which the standard does not have; one step of the microseconds is 256
    let near = f64::from(seconds) + 5.0;
    let (placed, count) = sent.placed(near).unwrap();
    assert_eq!(count, Count::From1970);
    assert!((placed - f64::from(seconds) - f64::from(microseconds) * 256.0 / 1e6).abs() < 1e-6);
    assert_eq!(sent.coordinated_seconds(near), Some(placed));
    // the standard: from 6 January 1980, with the 18 leap seconds counted in (section 12.5.1)
    let standard = Timestamp::Utc { seconds: seconds - 315_964_800 + 18, microseconds };
    assert_eq!(standard.placed(near), Some((placed, Count::Standard)));
    let made = Timestamp::of_coordinated(placed);
    assert_eq!(made, standard);
    assert_eq!(Timestamp::of_coordinated(1_800_000_000.999_999), Timestamp::Utc { seconds: 1_800_000_000 - 315_964_800 + 18, microseconds: 3906 });
    assert!(Timestamp::Utc { seconds: 1, microseconds: 3907 }.fault().is_some(), "over a second");
    let time = Timestamp::Vitc { hours: 0, minutes: 0, seconds: 10, frames: 0 };
    assert_eq!(time.seconds_after_timecode(86_395.0), Some(15.0), "over midnight");
    assert_eq!(time.seconds_after_timecode(20.0), Some(-10.0));
    assert_eq!((time.fault(), sent.fault()), (None, None));
    // the capture has an edge that section 12.5.1 does not have
    assert!(timestamp("timestamp-GPI").fault().unwrap().contains("GPI_edge is 2"));
    assert_eq!((Timestamp::Gpi { number: 5, edge: 0 }.fault(), Timestamp::Gpi { number: 255, edge: 1 }.fault()), (None, None));
    for (hours, minutes, seconds, frames) in [(24, 0, 0, 0), (0, 60, 0, 0), (0, 0, 60, 0), (0, 0, 0, 60)] {
        assert!(Timestamp::Vitc { hours, minutes, seconds, frames }.fault().is_some());
    }
}

/// Reads bytes with everything that takes bytes from a network.
fn read_with_everything(bytes: &[u8]) {
    let _ = decode(bytes);
    let _ = SingleMessage::decode(bytes);
    let mut frames = Frames::new(MAXIMUM_MESSAGE_BYTES);
    frames.push(bytes);
    while let Ok(Some(_)) = frames.take_message() {}
    let mut reassembly = Reassembly::default();
    for descriptor in [0x08, 0x0C, 0x0E, 0x0A] {
        let _ = reassembly.take(&[&[descriptor], bytes].concat(), true, 0.0);
    }
}

#[test]
fn damaged_bytes_give_an_error_and_never_a_panic() {
    for (name, bytes) in captures() {
        let is_order = bytes.starts_with(&MULTIPLE_OPERATION.to_be_bytes());
        for length in 0..bytes.len() {
            read_with_everything(&bytes[..length]);
            if is_order {
                assert!(matches!(decode(&bytes[..length]), Err(DecodeError::TooShort(_) | DecodeError::Truncated)), "{name} cut at {length}");
            } else {
                assert!(SingleMessage::decode(&bytes[..length]).is_err(), "{name} cut at {length}");
            }
        }
        for place in 0..bytes.len() {
            for value in 0..=255 {
                let mut changed = bytes.clone();
                changed[place] = value;
                read_with_everything(&changed);
            }
        }
    }
    // bytes with no order to them, the same in each run
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for length in 0..3000usize {
        let noise: Vec<u8> = (0..length % 300)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        read_with_everything(&noise);
        read_with_everything(&[&[0xFF, 0xFF][..], &noise].concat());
    }
}

#[test]
fn a_splice_beside_the_new_operations_is_still_the_splice() {
    let splice = SpliceInsert { splice_type: 1, event_identifier: 1, unique_program_identifier: 0, lead_time_milliseconds: 0, break_duration_tenths: 605, available_number: 0, availables_expected: 0, auto_return: false };
    assert_eq!(order("misc-descriptors").operations[0], Operation::SpliceInsert(splice.clone()));
    assert_eq!(order("tier").operations[0], Operation::SpliceInsert(splice));
}
