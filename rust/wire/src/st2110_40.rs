// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 ancillary data: the RTP (Real-time Transport Protocol) payload of RFC (Request for Comments) 8331 (SMPTE ST 291-1 ANC (ancillary data) packets in IP (Internet Protocol)). This file writes
//! and reads it from the RFC only. A Wireshark dissector (NEOAdvancedTechnology/smpte2110-40-dissector) reads what
//! this file writes. None of its code is in this file.
//!
//! Why a separate file: the wire format is one job, with no state, no threads and no network. Used by generator.rs (the
//! writer), receiver.rs (the reader) and lib.rs (Rate, Tc).
//!
//! RTP payload (after the 12-byte RTP header):
//! ```text
//!  Extended Sequence Number (16) | Length (16)            Length: octets from the first ANC packet's C bit on
//!  ANC_Count (8) | F (2) | reserved (22)
//!  per ANC packet:
//!    C (1) | Line_Number (11) | Horizontal_Offset (12) | S (1) | StreamNum (7)
//!    SDID (10) | DID (Data Identifier, 10) | SDID (Secondary Data Identifier, 10) | SSDID (10) | DID (Data Identifier, 10) | SDID (Secondary Data Identifier, 10) | Data_Count (10) | User_Data_Words (10 each) | Checksum_Word (10)
//!    word_align: zero bits to the next 32-bit boundary
//! ```
//! A 10-bit word is the 8-bit value, with its even parity in b8 and b9 = !b8. The checksum is the 9-bit sum of DID,
//! SDID, Data_Count and the UDWs (their b0-b8), with b9 = !b8.

/// One ST 291 ANC packet. Why: the writer takes these packets, and the reader gives them back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AncPacket {
    /// The colour-difference channel (else luma).
    pub colour_difference: bool,
    pub line: u16,
    pub horizontal_offset: u16,
    /// StreamNum, if used (S = 1).
    pub stream: Option<u8>,
    pub did: u8,
    pub sdid: u8,
    /// The 8-bit values of the user data words.
    pub udw: Vec<u8>,
}

/// A received ANC packet, with the result of its parity and checksum checks.
///
/// Why: the receiver counts the parity and checksum errors of each packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub packet: AncPacket,
    pub parity_errors: u32,
    pub checksum_ok: bool,
}

/// Gives the 10-bit word of an 8-bit value: b8 even parity, b9 its complement. Why: ST 291 words are 10-bit.
pub fn word10(value: u8) -> u16 {
    let parity = (value.count_ones() & 1) as u16;
    (value as u16) | (parity << 8) | ((parity ^ 1) << 9)
}

/// Tells if the parity of this 10-bit word is correct. Why: the receiver counts parity errors.
pub fn parity_ok(word: u16) -> bool {
    let parity = ((word as u8).count_ones() & 1) as u16;
    (word >> 8) & 1 == parity && (word >> 9) & 1 == parity ^ 1
}

/// Gives the checksum word of these 10-bit words: the 9-bit sum, b9 = !b8. Why: each ANC packet ends with it.
pub fn checksum(words: &[u16]) -> u16 {
    let sum = words.iter().fold(0u16, |accumulator, word| (accumulator + (word & 0x1FF)) & 0x1FF);
    sum | ((!(sum >> 8) & 1) << 9)
}

/// Writes fields of any bit width into bytes, most significant bit first. Why: the RFC 8331 fields are not byte-aligned.
struct BitWriter {
    out: Vec<u8>,
    accumulator: u64,
    bit_count: u32,
}
impl BitWriter {
    /// Gives an empty writer. Why: each payload body starts empty.
    fn new() -> Self {
        BitWriter { out: Vec::new(), accumulator: 0, bit_count: 0 }
    }
    /// Writes the low `bits` bits of `v`. Why: each RFC 8331 field has its own width.
    fn put(&mut self, value: u64, bits: u32) {
        self.accumulator = (self.accumulator << bits) | (value & ((1u64 << bits) - 1));
        self.bit_count += bits;
        while self.bit_count >= 8 {
            self.bit_count -= 8;
            self.out.push((self.accumulator >> self.bit_count) as u8);
        }
    }
    /// Gives the number of bits written. Why: align32 needs it.
    fn bits(&self) -> usize {
        self.out.len() * 8 + self.bit_count as usize
    }
    /// Writes zero bits to the next 32-bit boundary. Why: each ANC packet ends on a 32-bit boundary (word_align).
    fn align32(&mut self) {
        let pad = (32 - self.bits() % 32) % 32;
        if pad > 0 {
            self.put(0, pad as u32);
        }
    }
}

/// Reads fields of any bit width from bytes, most significant bit first. Why: the RFC 8331 fields are not byte-aligned.
struct BitReader<'a> {
    bytes: &'a [u8],
    position: usize,
}
impl BitReader<'_> {
    /// Reads `bits` bits. Gives None at the end of the data. Why: each RFC 8331 field has its own width.
    fn get(&mut self, bits: usize) -> Option<u32> {
        if self.position + bits > self.bytes.len() * 8 {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..bits {
            let bit = (self.bytes[self.position / 8] >> (7 - self.position % 8)) & 1;
            value = (value << 1) | bit as u32;
            self.position += 1;
        }
        Some(value)
    }
    /// Skips to the next 32-bit boundary. Why: each ANC packet ends on a 32-bit boundary (word_align).
    fn align32(&mut self) {
        self.position = self.position.div_ceil(32) * 32;
    }
}

/// Gives the RFC 8331 payload (no RTP header) of these ANC packets. Why: the generator sends one payload each frame.
pub fn payload(extended_sequence_number: u16, field: u8, packets: &[AncPacket]) -> Vec<u8> {
    let mut body = BitWriter::new();
    for packet in packets {
        body.put(packet.colour_difference as u64, 1);
        body.put(packet.line as u64, 11);
        body.put(packet.horizontal_offset as u64, 12);
        body.put(packet.stream.is_some() as u64, 1);
        body.put(packet.stream.unwrap_or(0) as u64, 7);
        let data_count = packet.udw.len().min(255) as u8;
        let mut words = vec![word10(packet.did), word10(packet.sdid), word10(data_count)];
        words.extend(packet.udw.iter().take(255).map(|&value| word10(value)));
        let checksum_word = checksum(&words);
        for word in words.iter().chain(std::iter::once(&checksum_word)) {
            body.put(*word as u64, 10);
        }
        body.align32();
    }
    let body = body.out;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&extended_sequence_number.to_be_bytes());
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.push(packets.len().min(255) as u8);
    out.extend_from_slice(&[(field & 3) << 6, 0, 0]);
    out.extend_from_slice(&body);
    out
}

/// A payload that was read: its header and the ANC packets, each with its parity and checksum results.
///
/// Why: the receiver counts truncated payloads and reads each packet.
#[derive(Clone, Debug, Default)]
pub struct Payload {
    pub extended_sequence_number: u16,
    pub length: u16,
    pub anc_count: u8,
    pub field: u8,
    pub packets: Vec<Decoded>,
    /// The payload ended before all ANC_Count packets were read.
    pub truncated: bool,
}

/// Reads an RFC 8331 payload (after the RTP header). Gives None when it is shorter than its 8-byte header.
///
/// Why: the receiver reads each datagram with it.
pub fn parse_payload(bytes: &[u8]) -> Option<Payload> {
    if bytes.len() < 8 {
        return None;
    }
    let mut payload = Payload {
        extended_sequence_number: u16::from_be_bytes([bytes[0], bytes[1]]),
        length: u16::from_be_bytes([bytes[2], bytes[3]]),
        anc_count: bytes[4],
        field: bytes[5] >> 6,
        ..Default::default()
    };
    let mut reader = BitReader { bytes: &bytes[8..], position: 0 };
    for _ in 0..payload.anc_count {
        let mut one = || -> Option<Decoded> {
            let colour_difference = reader.get(1)? == 1;
            let line = reader.get(11)? as u16;
            let hoffset = reader.get(12)? as u16;
            let has_stream = reader.get(1)? == 1;
            let stream_number = reader.get(7)? as u8;
            let did = reader.get(10)? as u16;
            let sdid = reader.get(10)? as u16;
            let data_count = reader.get(10)? as u16;
            let mut words = vec![did, sdid, data_count];
            for _ in 0..(data_count & 0xFF) {
                words.push(reader.get(10)? as u16);
            }
            let checksum_word = reader.get(10)? as u16;
            reader.align32();
            let parity_errors = words.iter().filter(|word| !parity_ok(**word)).count() as u32;
            Some(Decoded {
                checksum_ok: checksum(&words) & 0x1FF == checksum_word & 0x1FF,
                parity_errors,
                packet: AncPacket {
                    colour_difference,
                    line,
                    horizontal_offset: hoffset,
                    stream: has_stream.then_some(stream_number),
                    did: did as u8,
                    sdid: sdid as u8,
                    udw: words[3..].iter().map(|word| *word as u8).collect(),
                },
            })
        };
        match one() {
            Some(decoded) => payload.packets.push(decoded),
            None => {
                payload.truncated = true;
                break;
            }
        }
    }
    Some(payload)
}

// ─── RTP ───

/// The length of an RTP header with no CSRC and no extension. Why: the header writer and reader use it.
pub const RTP_HEADER: usize = 12;

/// Gives a 12-byte RTP header (version 2). Why: the generator puts it before each payload.
pub fn rtp_header(marker: bool, payload_type: u8, sequence: u16, timestamp: u32, ssrc: u32) -> [u8; 12] {
    let mut header = [0u8; 12];
    header[0] = 0x80;
    header[1] = ((marker as u8) << 7) | (payload_type & 0x7F);
    header[2..4].copy_from_slice(&sequence.to_be_bytes());
    header[4..8].copy_from_slice(&timestamp.to_be_bytes());
    header[8..12].copy_from_slice(&ssrc.to_be_bytes());
    header
}

/// The header fields of an RTP packet and its payload (after the CSRCs and the extension, with no padding).
///
/// Why: parse_rtp gives the receiver these fields.
pub type Rtp<'a> = (bool, u8, u16, u32, u32, &'a [u8]);

/// Reads an RTP packet: (marker, payload type, sequence, timestamp, ssrc, payload). Gives None when it is not RTP v2.
///
/// Why: the receiver needs the payload type and the sequence to find gaps.
pub fn parse_rtp(packet: &[u8]) -> Option<Rtp<'_>> {
    if packet.len() < RTP_HEADER || packet[0] >> 6 != 2 {
        return None;
    }
    let csrc_count = (packet[0] & 0x0F) as usize;
    let mut offset = RTP_HEADER + 4 * csrc_count;
    if packet[0] & 0x10 != 0 {
        let extension = packet.get(offset + 2..offset + 4)?;
        offset += 4 + 4 * u16::from_be_bytes([extension[0], extension[1]]) as usize;
    }
    let mut end = packet.len();
    if packet[0] & 0x20 != 0 {
        end = end.checked_sub(*packet.last()? as usize)?;
    }
    Some((
        packet[1] >> 7 == 1,
        packet[1] & 0x7F,
        u16::from_be_bytes([packet[2], packet[3]]),
        u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]),
        u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]),
        packet.get(offset..end)?,
    ))
}

// ─── What the packets carry ───

/// A frame rate: numerator / denominator, nominal whole frames, drop-frame timecode.
///
/// Why: the timecode and the CDP (Caption Distribution Packet) depend on the rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub numerator: u64,
    pub denominator: u64,
}
impl Rate {
    /// Gives the rate rounded up to whole frames (29.97 → 30). Why: timecode counts whole frames.
    pub fn nominal(&self) -> u32 {
        self.numerator.div_ceil(self.denominator) as u32
    }
    /// Tells if the rate uses drop-frame timecode (29.97, 59.94). Why: SMPTE 12 drops frame numbers at these rates.
    pub fn drop_frame(&self) -> bool {
        self.denominator == 1001 && (self.nominal() == 30 || self.nominal() == 60)
    }
    /// Gives the CEA-708 cdp_frame_rate code (29.97 for an unknown rate). Why: the CDP header carries it.
    pub fn cdp_code(&self) -> u8 {
        match (self.numerator, self.denominator) {
            (24000, 1001) => 1,
            (24, 1) => 2,
            (25, 1) => 3,
            (30000, 1001) => 4,
            (30, 1) => 5,
            (50, 1) => 6,
            (60000, 1001) => 7,
            (60, 1) => 8,
            _ => 4,
        }
    }
    /// Gives the rate as text ("25", "29.97"). Why: screens show the rate.
    pub fn label(&self) -> String {
        if self.denominator == 1 { format!("{}", self.numerator) } else { format!("{:.2}", self.numerator as f64 / self.denominator as f64) }
    }
}

/// Timecode: hours, minutes, seconds, frames, drop-frame. Why: the ATC (Ancillary Time Code) writer and reader use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    pub drop_frame: bool,
}
impl std::fmt::Display for Timecode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:02}:{:02}:{:02}{}{:02}", self.hours, self.minutes, self.seconds, if self.drop_frame { ';' } else { ':' }, self.frames)
    }
}

/// The DID of SMPTE ST 12-2 ATC (DID 0x60, SDID 0x60).
///
/// ATC has 16 UDWs. Each UDW (User Data Word) carries a nibble of the 64-bit timecode word in b4-b7 (frames units, binary group 1,
/// frames tens + flags, BG2, … hours tens + flags, BG8). It carries a distributed binary bit in b3 (UDW1-8: DBB1, the
/// payload type, 0x01 = ATC_LTC).
///
/// Why: the generator writes the ATC, and the receiver finds it by DID and SDID.
pub const ATC_DID: u8 = 0x60;
/// The SDID of ST 12-2 ATC. Why: see ATC_DID.
pub const ATC_SDID: u8 = 0x60;

/// Gives the 16 ATC UDWs of a timecode (DBB1 = ATC_LTC, no binary groups).
///
/// Why: the tests write a timecode at any rate with it.
pub fn atc_udw(timecode: Timecode) -> Vec<u8> {
    let nibbles = [
        timecode.frames % 10,
        0,
        (timecode.frames / 10) | if timecode.drop_frame { 0x4 } else { 0 },
        0,
        timecode.seconds % 10,
        0,
        timecode.seconds / 10,
        0,
        timecode.minutes % 10,
        0,
        timecode.minutes / 10,
        0,
        timecode.hours % 10,
        0,
        timecode.hours / 10,
        0,
    ];
    let distributed_binary_bits: u8 = 0x01;
    nibbles.iter()
        .enumerate()
        .map(|(nibble_index, nibble)| (nibble << 4) | if nibble_index < 8 { ((distributed_binary_bits >> nibble_index) & 1) << 3 } else { 0 })
        .collect()
}

/// Gives the ATC of an LTC (Linear Timecode) word as the TCG (Timecode Generator) writes it (bits 0-63, one nibble in each UDW, DBB1 ATC_LTC). The frame
/// groups of the high rates (bits 27, 43) stay as they are in the LTC.
///
/// Why: the ATC must be the same word that the TCG writes (user, 2026-12-11: "this should always be the UTC (Coordinated Universal Time) 100 from
/// the tcg").
pub fn atc_from_word(bits: &[bool; 80]) -> Vec<u8> {
    let distributed_binary_bits: u8 = 0x01;
    (0..16)
        .map(|nibble_index| {
            let nibble = (0..4).fold(0u8, |accumulator, bit_index| accumulator | (u8::from(bits[nibble_index * 4 + bit_index]) << bit_index));
            (nibble << 4) | if nibble_index < 8 { ((distributed_binary_bits >> nibble_index) & 1) << 3 } else { 0 }
        })
        .collect()
}

/// Gives the frame in its group at the high rates: bit 27 (1) and bit 43 (2) of the word.
///
/// Why: at 100 fps the frame field holds the quad. The receiver needs these bits to show the true frame.
pub fn atc_sub(udw: &[u8]) -> u8 {
    if udw.len() < 16 {
        return 0;
    }
    ((udw[6] >> 7) & 1) | (((udw[10] >> 7) & 1) << 1)
}

/// Reads the timecode from 16 ATC UDWs. Gives None when there are fewer than 16.
///
/// Why: the receiver shows the timecode that comes.
pub fn atc_read(udw: &[u8]) -> Option<Timecode> {
    if udw.len() < 16 {
        return None;
    }
    let nibble = |word_index: usize| udw[word_index] >> 4;
    Some(Timecode {
        frames: (nibble(2) & 0x3) * 10 + nibble(0),
        drop_frame: nibble(2) & 0x4 != 0,
        seconds: (nibble(6) & 0x7) * 10 + nibble(4),
        minutes: (nibble(10) & 0x7) * 10 + nibble(8),
        hours: (nibble(14) & 0x3) * 10 + nibble(12),
    })
}

/// The DID of the CEA-708 caption distribution packet (DID 0x61, SDID 0x01), which carries the CEA-608 field 1 bytes.
///
/// Why: the generator writes the CDP, and the receiver finds it by DID and SDID.
pub const CDP_DID: u8 = 0x61;
/// The SDID of the CEA-708 CDP. Why: see CDP_DID.
pub const CDP_SDID: u8 = 0x01;

/// Gives the cc_count for each frame at a cdp_frame_rate (the CEA-708 table). Why: the CDP must carry this count.
fn cc_count(rate: Rate) -> usize {
    match rate.cdp_code() {
        1 | 2 => 25,
        3 => 24,
        4 | 5 => 20,
        6 => 12,
        _ => 10,
    }
}

/// Gives a CEA-608 byte with odd parity in b7. Why: CEA-608 bytes carry odd parity.
pub fn odd(byte: u8) -> u8 {
    let seven_bits = byte & 0x7F;
    if seven_bits.count_ones().is_multiple_of(2) { seven_bits | 0x80 } else { seven_bits }
}

/// Gives a CEA-708 CDP with one CEA-608 field 1 pair, a null field 2 pair and DTVCC padding, with its checksum.
///
/// Why: the generator sends the captions in a CDP, one pair each CDP.
pub fn cdp(rate: Rate, sequence: u16, field_one_pair: [u8; 2]) -> Vec<u8> {
    let pair_count = cc_count(rate);
    let mut packet_bytes = vec![0x96, 0x69, 0, (rate.cdp_code() << 4) | 0x0F, 0x43];
    packet_bytes.extend_from_slice(&sequence.to_be_bytes());
    packet_bytes.push(0x72);
    packet_bytes.push(0xE0 | pair_count as u8);
    packet_bytes.extend_from_slice(&[0xFC, odd(field_one_pair[0]), odd(field_one_pair[1])]); // Field 1, valid.
    packet_bytes.extend_from_slice(&[0xFD, 0x80, 0x80]); // Field 2, null.
    for _ in 2..pair_count {
        packet_bytes.extend_from_slice(&[0xFA, 0x00, 0x00]); // DTVCC padding, not valid.
    }
    packet_bytes.push(0x74);
    packet_bytes.extend_from_slice(&sequence.to_be_bytes());
    packet_bytes.push(0);
    packet_bytes[2] = packet_bytes.len() as u8;
    let sum = packet_bytes.iter().fold(0u8, |accumulator, byte| accumulator.wrapping_add(*byte));
    let last = packet_bytes.len() - 1;
    packet_bytes[last] = 0u8.wrapping_sub(sum);
    packet_bytes
}

/// Reads a CDP: its sequence counter, if its checksum is correct, and its valid field 1 608 byte pairs (with no
/// parity). Gives None when it is not a CDP.
///
/// Why: the receiver counts bad CDPs and builds the caption row from the pairs.
pub fn cdp_read(udw: &[u8]) -> Option<(u16, bool, Vec<[u8; 2]>)> {
    if udw.len() < 11 || udw[0] != 0x96 || udw[1] != 0x69 {
        return None;
    }
    let length = (udw[2] as usize).min(udw.len());
    let checksum_good = udw[..length].iter().fold(0u8, |accumulator, byte| accumulator.wrapping_add(*byte)) == 0;
    let sequence = u16::from_be_bytes([udw[5], udw[6]]);
    let mut position = 7;
    let mut pairs = Vec::new();
    while position < length {
        match udw[position] {
            0x71 => position += 6,      // The time code section.
            0x72 => {
                let pair_count = (udw.get(position + 1)? & 0x1F) as usize;
                for pair_index in 0..pair_count {
                    let triplet = udw.get(position + 2 + 3 * pair_index..position + 5 + 3 * pair_index)?;
                    if triplet[0] & 0x04 != 0 && triplet[0] & 0x03 == 0 {
                        pairs.push([triplet[1] & 0x7F, triplet[2] & 0x7F]);
                    }
                }
                position += 2 + 3 * pair_count;
            }
            _ => break,
        }
    }
    Some((sequence, checksum_good, pairs))
}

/// The DID of the user's metadata (DID 0x50, SDID 0x01: the "user application" type 2 range of ST 291). The metadata
/// is UTF-8 text, at most 255 bytes.
///
/// Why: the generator writes the metadata, and the receiver finds it by DID and SDID.
pub const TEXT_DID: u8 = 0x50;
/// The SDID of the user's metadata. Why: see TEXT_DID.
pub const TEXT_SDID: u8 = 0x01;
/// The SDID of an M5040T chat line (DID 0x50, SDID 0x02, the same user range as the metadata). Its UDW: the line's
/// sequence (u16, big end), the length of the talker's name (u8), the name, then the UTF-8 text; at most 255 bytes.
///
/// Why: the chat room (chat.rs) writes and reads its lines by this DID / SDID, apart from the M5040G's metadata.
pub const CHAT_SDID: u8 = 0x02;

/// Gives the name of a DID / SDID. Why: the receiver's DID SDID list shows the name of each type.
pub fn name_of(did: u8, sdid: u8) -> &'static str {
    match (did, sdid) {
        (0x60, 0x60) => "ATC TIMECODE",
        (0x61, 0x01) => "CEA-708 CDP",
        (0x61, 0x02) => "CEA-608",
        (0x41, 0x05) => "AFD",
        (0x41, 0x07) => "SCTE-104",
        (0x41, 0x08) => "DVB/SCTE VBI",
        (0x43, 0x02) => "OP-47 SDP",
        (0x43, 0x03) => "OP-47 VANC",
        (0x45, _) => "AUDIO METADATA",
        (0x50, 0x02) => "ANC CHAT",
        (0x50..=0x5F, _) => "USER DATA",
        _ => "OTHER",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_checksum() {
        assert_eq!(word10(0x60), 0x260); // Two ones: even, b8 0, b9 1.
        assert_eq!(word10(0x61), 0x161); // Three ones: b8 1, b9 0.
        assert!(parity_ok(word10(0xA5)) && !parity_ok(0xA5));
        let words = [word10(0x60), word10(0x60), word10(0x10)];
        let expected_sum = (0x260 & 0x1FF) + (0x260 & 0x1FF) + (word10(0x10) & 0x1FF);
        assert_eq!(checksum(&words) & 0x1FF, expected_sum & 0x1FF);
    }

    #[test]
    fn payload_round_trip() {
        let timecode = Timecode { hours: 13, minutes: 7, seconds: 42, frames: 29, drop_frame: true };
        let packets = vec![
            AncPacket { colour_difference: false, line: 9, horizontal_offset: 0, stream: None, did: ATC_DID, sdid: ATC_SDID, udw: atc_udw(timecode) },
            AncPacket { colour_difference: false, line: 10, horizontal_offset: 0, stream: Some(3), did: TEXT_DID, sdid: TEXT_SDID, udw: b"hello".to_vec() },
        ];
        let payload_bytes = payload(0x1234, 0, &packets);
        assert_eq!((payload_bytes.len() - 8) % 4, 0, "each packet ends on a 32-bit boundary");
        assert_eq!(u16::from_be_bytes([payload_bytes[2], payload_bytes[3]]) as usize, payload_bytes.len() - 8);
        let parsed = parse_payload(&payload_bytes).unwrap();
        assert_eq!((parsed.extended_sequence_number, parsed.anc_count, parsed.truncated), (0x1234, 2, false));
        assert!(parsed.packets.iter().all(|decoded| decoded.checksum_ok && decoded.parity_errors == 0));
        assert_eq!(parsed.packets.iter().map(|decoded| decoded.packet.clone()).collect::<Vec<_>>(), packets);
        assert_eq!(atc_read(&parsed.packets[0].packet.udw), Some(timecode));
    }

    #[test]
    fn a_flipped_bit_is_caught() {
        let packets = vec![AncPacket { colour_difference: false, line: 11, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: TEXT_SDID, udw: b"WBS".to_vec() }];
        let mut payload_bytes = payload(0, 0, &packets);
        payload_bytes[14] ^= 0x08; // In a user data word.
        let decoded = &parse_payload(&payload_bytes).unwrap().packets[0];
        assert!(decoded.parity_errors > 0 || !decoded.checksum_ok);
    }

    #[test]
    fn rtp_round_trip() {
        let mut packet = rtp_header(true, 100, 7, 90_000, 0xDEADBEEF).to_vec();
        packet.extend_from_slice(&[1, 2, 3]);
        assert_eq!(parse_rtp(&packet), Some((true, 100, 7, 90_000, 0xDEADBEEF, &[1u8, 2, 3][..])));
    }

    #[test]
    fn cdp_round_trip() {
        let rate = Rate { numerator: 30000, denominator: 1001 };
        let cdp_bytes = cdp(rate, 513, [b'H', b'I']);
        assert_eq!(cdp_bytes[2] as usize, cdp_bytes.len());
        assert_eq!(cdp_bytes.iter().fold(0u8, |accumulator, byte| accumulator.wrapping_add(*byte)), 0);
        assert_eq!(cdp_read(&cdp_bytes), Some((513, true, vec![[b'H', b'I']])));
    }
}

#[cfg(test)]
mod atc_word_tests {
    use super::*;

    #[test]
    fn tc100_word_reads_back() {
        let rate = &wbs_generators::ltc::RATES[6];
        // Frame 87 at 100 fps: quad 21, frame 3 in the quad (sub 3).
        let timecode = wbs_generators::ltc::Tc { hours: 13, minutes: 45, seconds: 7, frames: 87 };
        let user_data_words = atc_from_word(&wbs_generators::ltc::word(rate, timecode));
        let read_back = atc_read(&user_data_words).unwrap();
        assert_eq!((read_back.hours, read_back.minutes, read_back.seconds, read_back.frames, atc_sub(&user_data_words)), (13, 45, 7, 21, 3));
    }
}
