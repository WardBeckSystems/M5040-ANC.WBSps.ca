// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Writes one line of text as an ST 2110-40 payload, and reads it back.
use wbs_anc_wire::{decode, encode, st2110_40::*, TimedRecord};

fn main() {
    let line = TimedRecord { sender: 1, sequence: 1, time_milliseconds: 0, name: "STUDIO".into(), text: "STAND BY".into() };
    let packet = AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw: encode(&line) };
    // These bytes go after the RTP (Real-time Transport Protocol) header (st2110_40::rtp_header).
    let bytes = payload(0, 0, &[packet]);
    let back = parse_payload(&bytes).expect("a whole payload");
    assert!(back.packets[0].checksum_ok);
    assert_eq!(decode(&back.packets[0].packet.udw), Some(line));
    println!("{} bytes, DID {:02X} SDID {:02X}", bytes.len(), TEXT_DID, CHAT_SDID);
}
