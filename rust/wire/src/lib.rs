// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The ANC (ancillary data) wire format (crate wbs-anc-wire): what the ANC rack's two crates put on the wire and read from it.
//!
//! - st2110_40.rs: the RFC (Request for Comments) 8331 writer and reader, ATC (Ancillary Time Code) timecode and the CDP (Caption Distribution Packet).
//! - The timed record (DID (Data Identifier) 50 / SDID (Secondary Data Identifier) 02): SENDER, SEQUENCE, TIME, NAME, TEXT; TO and SPOKEN (destination.rs). The M5040T sends chat lines with it, the
//!   M5040C sends caption rows with it.
//! - The CEA-608 pairs of a caption row, the MXL (Media eXchange Layer) grain and the socket.
//!
//! Why a library: wbs-anc (M5040G, M5040R, M5040T) and wbs-captions (M5040C) are two plugins, and a plugin never
//! depends on another plugin (Tap host/tests/modular.rs).

/// Whom a line is for, and if it was spoken.
pub mod destination;
pub mod scte104;
/// What a captioner has to send, 25 times a second.
pub mod queue;
/// The RFC 8331 writer and reader, ATC timecode and the CDP.
pub mod st2110_40;

use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use st2110_40::{AncPacket, CHAT_SDID, TEXT_DID};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

/// The default UDP (User Datagram Protocol) port: 5040 ("-40").
///
/// Why: it is not AES67's 5004, so that a receiver bound to this port hears no audio streams.
pub const DEFAULT_PORT: u16 = 5040;
/// TC100: 100 frames a second. Why: this is the TCG's (Timecode Generator's) house rate, and the generator sends one packet each frame.
pub const FPS: u64 = 100;
/// The RTP (Real-time Transport Protocol) payload type of the packets. Why: the SDP (Session Description Protocol) and each RTP header must give the same type.
pub const PAYLOAD_TYPE: u8 = 100;
/// The most bytes of a name in a packet. Why: the text must keep most of the 255 bytes.
pub const MAXIMUM_NAME_BYTES: usize = 32;
/// The most bytes of a whole UDW (User Data Words; ST 291 Data_Count is 8 bits).
pub const MAXIMUM_USER_DATA_WORDS: usize = 255;
/// The first byte of a chat UDW: the format of its fields. Why: a later format can be told apart.
pub const FORMAT: u8 = 1;
/// The tags of a chat line's fields (see the table at the top). Why: encode and decode share them.
pub mod tag {
    /// The talker's id, 32 bits.
    pub const SENDER: u8 = 1;
    /// The number of the line, 32 bits.
    pub const SEQUENCE: u8 = 2;
    /// When it was said, UTC (Coordinated Universal Time) milliseconds, 64 bits.
    pub const TIME: u8 = 3;
    /// The talker's name, UTF-8.
    pub const NAME: u8 = 4;
    /// The line, UTF-8.
    pub const TEXT: u8 = 5;
    /// Whom the line is for, and if it was spoken (destination.rs).
    pub const TO: u8 = 6;
    /// The line was spoken, not typed (destination.rs).
    pub const SPOKEN: u8 = 7;
}
/// The bytes of a record before its name and text: the format byte, SENDER, SEQUENCE, TIME, and the tag and length of
/// NAME and TEXT. Why: the text gets what is left of 255 bytes.
pub const FIXED: usize = 1 + (2 + 4) + (2 + 4) + (2 + 8) + 2 + 2;

/// Gives the MXL grain of these ANC packets: their RFC 8331 payload from the Length field on (the SDK (Software Development Kit) does not
/// store the RTP header and the extended sequence number). Why: each frame that the room sends or hears.
pub fn grain_of(packets: &[AncPacket]) -> Vec<u8> {
    st2110_40::payload(0, 0, packets)[2..].to_vec()
}

/// Gives the chat packets (50 / 02, good checksum) of an RFC 8331 payload. Why: the RTP and MXL readers share it.
pub fn chat_packets(payload: &[u8]) -> Vec<AncPacket> {
    st2110_40::parse_payload(payload)
        .map(|parsed_payload| parsed_payload.packets.into_iter().filter(|decoded| decoded.checksum_ok && decoded.packet.did == TEXT_DID && decoded.packet.sdid == CHAT_SDID).map(|decoded| decoded.packet).collect())
        .unwrap_or_default()
}

/// Gives the chat packets of one MXL grain (the payload from its Length field on). Why: an MXL seat reads them.
pub fn grain_packets(grain: &[u8]) -> Vec<AncPacket> {
    let mut payload_bytes = Vec::with_capacity(grain.len() + 2);
    payload_bytes.extend_from_slice(&[0, 0]);
    payload_bytes.extend_from_slice(grain);
    chat_packets(&payload_bytes)
}

/// Cuts a string to at most `max` bytes, on a character. Why: the UDW must stay valid UTF-8 within 255 bytes.
pub fn cut(text: &str, maximum_bytes: usize) -> &str {
    let mut length = maximum_bytes.min(text.len());
    while !text.is_char_boundary(length) {
        length -= 1;
    }
    &text[..length]
}

/// One chat line on the wire, as its metadata fields: who (SENDER, NAME), its number (SEQUENCE), when (TIME) and what
/// (TEXT; empty = presence).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimedRecord {
    pub sender: u32,
    pub sequence: u32,
    /// UTC milliseconds since 1970 (0 = not sent).
    pub time_milliseconds: u64,
    pub name: String,
    pub text: String,
}

/// Adds one field (tag, length, value) to a record. Why: encode() writes each field the same way.
fn field(record_bytes: &mut Vec<u8>, tag: u8, value: &[u8]) {
    record_bytes.push(tag);
    record_bytes.push(value.len() as u8);
    record_bytes.extend_from_slice(value);
}

/// Gives the UDW of a chat line: the format byte, then SENDER, SEQUENCE, TIME, NAME and (when there is text) TEXT. The
/// name is cut to 32 bytes and the text to what is left of 255 bytes, each on a character.
///
/// Why: the room writes each line and each presence with it, and the seats read it back with decode().
pub fn encode(timed_record: &TimedRecord) -> Vec<u8> {
    let name = cut(&timed_record.name, MAXIMUM_NAME_BYTES);
    let text = cut(&timed_record.text, MAXIMUM_USER_DATA_WORDS - FIXED - name.len());
    let mut record_bytes = Vec::with_capacity(FIXED + name.len() + text.len());
    record_bytes.push(FORMAT);
    field(&mut record_bytes, tag::SENDER, &timed_record.sender.to_be_bytes());
    field(&mut record_bytes, tag::SEQUENCE, &timed_record.sequence.to_be_bytes());
    field(&mut record_bytes, tag::TIME, &timed_record.time_milliseconds.to_be_bytes());
    field(&mut record_bytes, tag::NAME, name.as_bytes());
    if !text.is_empty() {
        field(&mut record_bytes, tag::TEXT, text.as_bytes());
    }
    record_bytes
}

/// Reads the UDW of a chat line. Gives None when the format byte is not 1, a field runs past the end, a number
/// field has the wrong length, or SENDER or SEQUENCE is missing. A tag it does not know is skipped.
///
/// Why: each seat reads each 50 / 02 packet with it.
pub fn decode(udw: &[u8]) -> Option<TimedRecord> {
    let (&format, mut rest) = udw.split_first()?;
    if format != FORMAT {
        return None;
    }
    let (mut sender, mut sequence, mut time_milliseconds, mut name, mut text) = (None, None, 0u64, String::new(), String::new());
    while !rest.is_empty() {
        let (&field_tag, after) = rest.split_first()?;
        let (&field_length, after) = after.split_first()?;
        let value = after.get(..field_length as usize)?;
        rest = &after[field_length as usize..];
        match field_tag {
            tag::SENDER => sender = Some(u32::from_be_bytes(value.try_into().ok()?)),
            tag::SEQUENCE => sequence = Some(u32::from_be_bytes(value.try_into().ok()?)),
            tag::TIME => time_milliseconds = u64::from_be_bytes(value.try_into().ok()?),
            tag::NAME => name = String::from_utf8_lossy(value).into_owned(),
            tag::TEXT => text = String::from_utf8_lossy(value).into_owned(),
            _ => {}
        }
    }
    Some(TimedRecord { sender: sender?, sequence: sequence?, time_milliseconds, name, text })
}

/// Gives the CEA-608 pairs of one caption row: roll-up 2 rows and a carriage return, then the text.
///
/// Why: a CEA-608 decoder needs the control codes before the characters. The receiver's test uses it too.
pub fn caption_burst(text: &str) -> Vec<[u8; 2]> {
    // Roll-up 2 rows and a carriage return. Each control code goes twice. Then the text, two characters in each pair.
    let mut pairs = vec![[0x14, 0x25], [0x14, 0x25], [0x14, 0x2D], [0x14, 0x2D]];
    let printable_bytes: Vec<u8> = text.chars().filter(|character| (' '..='~').contains(character)).take(32).map(|character| character as u8).collect();
    for pair_characters in printable_bytes.chunks(2) {
        pairs.push([pair_characters[0], *pair_characters.get(1).unwrap_or(&0)]);
    }
    pairs
}

/// Opens the generator's UDP socket: multicast TTL (Time To Live; WBS_AES67_TTL, default 16), loopback on, the host's interface.
///
/// Why: the receiver on the same Tap must hear the generator (loopback), and the TTL must match the AES67 senders.
pub fn out_socket() -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_multicast_ttl_v4(std::env::var("WBS_AES67_TTL").ok().and_then(|value| value.trim().parse().ok()).unwrap_or(16))?;
    socket.set_multicast_loop_v4(true)?;
    let host = wbs_net::host_ip_version_4();
    if !host.is_loopback() {
        let _ = socket.set_multicast_if_v4(&host);
    }
    socket.bind(&SockAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)))?;
    Ok(socket.into())
}
