// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! SCTE (Society of Cable Telecommunications Engineers) 104 messages in ST 291 ancillary packets: the automation
//! system's order to a splicer ("cue out", "cue in", a time signal with a segmentation descriptor).
//!
//! Why: the SCTE bucket of the XTM (Ward-Beck XTM console) (user, 2026-12-22: "a new bucket that handles SCTE triggers, a receiver to test things
//! and validate and also a few generators"). The generators write these messages and the receiver reads and judges them.
//!
//! The packet: DID (Data Identifier) 0x41, SDID (Secondary Data Identifier) 0x07 (ST 2010, "SCTE 104 over ST 291"). The user data words are the
//! ST 2010 payload descriptor (one byte, 0x08: version 1, the whole message is in this packet; bit 0 marks a duplicate) and then one SCTE 104
//! multiple_operation_message:
//!
//! ```text
//! reserved 0xFFFF (16)  message_size (16, the whole message)  protocol_version (8, 0)  automation_system_index (8)
//! message_number (8)  splice_process_identifier_index (16)  scte35_protocol_version (8)  timestamp  operation_count (8)  operations
//! timestamp: time_type (8): 0 none | 1 UTC (Coordinated Universal Time): seconds (32), microseconds in steps of 256 (16)
//!            | 2 VITC: hours, minutes, seconds, frames (4 x 8) | 3 GPI (General Purpose Interface): number (8), edge (8)
//! operation: operation_identifier (16), data_length (16), data
//! ```
//!
//! The operations that this file knows: splice_request_data 0x0101 (a splice_insert), splice_null 0x0102,
//! time_signal_request_data 0x0104 and insert_segmentation_descriptor_request_data 0x010B, and those of additions.rs. Any other is kept as
//! bytes.
//!
//! Where the layouts come from: ANSI/SCTE 104 2023. The message: table 8-2 and section 8.2.3.3. timestamp(): table 12-2 (see time.rs).
//! splice_request_data: table 9-5, with the types of table 9-6; its last field, not_an_entry_flag, is optional (section 9.3.1.1): it is read
//! and not kept, and never sent. time_signal_request_data: table 9-23. splice_null_request_data has no data (table 9-24).
//! insert_segmentation_descriptor_request_data: table 9-29; its last three fields (insert_sub_segment_info, sub_segment_num,
//! sub_segments_expected) may be left out, and the data length tells if they are there (the note at the end of section 9.8.7.1). The
//! identifiers and what each operation is ("Normal", "Supplemental", "Control"): table 8-4, in [`operation::usage`].
//!
//! What belongs to what (sections 8.2.3.1 and 8.3.1): the operations are done in their order. A message begins with a Normal or a Control
//! operation. A Supplemental operation changes the Normal operation before it, and the next Normal operation ends that one.
//!
//! How the pre-roll counts (sections 8.2.3.4 and 9.8.1.1): from the moment that the message is processed. That is the moment of its timestamp,
//! or with time_type 0 the arrival of its last byte. The splice is the pre-roll after that. The shortest pre-roll of a splice_request that is
//! not 0 is 4000 milliseconds (section 12.3).
//!
//! - additions.rs: the operations that add something to the splice or the time signal before them.
//! - single.rs: the single_operation_message (init_request, alive_request, the answers).
//! - frames.rs: the messages of a TCP (Transmission Control Protocol) connection.
//! - parts.rs: a message split over several ancillary packets.
//! - time.rs: what a timestamp means.

pub mod additions;
pub mod frames;
pub mod parts;
pub mod single;
pub mod time;

pub use additions::{Addition, InsertDescriptor, ProprietaryCommand, TimeOfDay, Tones, LARGEST_TIER};

/// The data identifier of an SCTE 104 ANC (Ancillary data) packet. Why: the receiver picks these packets out of the stream.
pub const DID: u8 = 0x41;
/// The secondary data identifier of an SCTE 104 ANC packet.
pub const SDID: u8 = 0x07;
/// The ST 2010 payload descriptor of a whole message in one packet: version 1, not continued, not following, not a duplicate.
pub const PAYLOAD_DESCRIPTOR: u8 = 0x08;
/// The largest message that is put together from parts, or taken from a connection. Our choice: a comment in libklvanc gives 2000 bytes as the
/// limit of ST 2010, and the size field could tell 65535.
pub const MAXIMUM_MESSAGE_BYTES: usize = 4096;
/// The bit of the payload descriptor that marks a duplicate message.
const DUPLICATE_BIT: u8 = 0x01;
/// The reserved word that begins a multiple_operation_message. Why: a single_operation_message begins with an operation identifier.
pub const MULTIPLE_OPERATION: u16 = 0xFFFF;
/// The fixed bytes before the operations: reserved, size, protocol, system, number, process identifier index, SCTE 35 version, time type, operation count.
const FIXED_BYTES: usize = 2 + 2 + 1 + 1 + 1 + 2 + 1 + 1 + 1;

/// The operation identifiers. Why: the generators write them and the receiver names them.
pub mod operation {
    pub const SPLICE_REQUEST: u16 = 0x0101;
    pub const SPLICE_NULL: u16 = 0x0102;
    pub const TIME_SIGNAL: u16 = 0x0104;
    pub const INSERT_DESCRIPTOR: u16 = 0x0108;
    /// insert_DTMF_descriptor_request_data (dual-tone multi-frequency).
    pub const INSERT_TONES_DESCRIPTOR: u16 = 0x0109;
    pub const INSERT_AVAILABLE_DESCRIPTOR: u16 = 0x010A;
    pub const INSERT_SEGMENTATION_DESCRIPTOR: u16 = 0x010B;
    pub const PROPRIETARY_COMMAND: u16 = 0x010C;
    pub const INSERT_TIER: u16 = 0x010F;
    pub const INSERT_TIME_DESCRIPTOR: u16 = 0x0110;

    /// What an operation is in table 8-4 of ANSI/SCTE 104 2023.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Usage {
        /// An order of its own: it makes an SCTE 35 message.
        Normal,
        /// It changes the Normal operation before it.
        Supplemental,
        /// It changes the control words of the injector, or its audio channels.
        Control,
        /// Not in the table: reserved, or defined by a user.
        NotInTheTable,
    }

    /// Gives what an operation is. Why: the judge checks that a message begins with an order, and what each addition belongs to.
    pub fn usage(operation_identifier: u16) -> Usage {
        match operation_identifier {
            // inject_section_data, splice, splice_null, start_schedule_download, time_signal, transmit_schedule, proprietary_command
            0x0100..=0x0105 | PROPRIETARY_COMMAND => Usage::Normal,
            // component_mode, encrypted, the descriptors, schedule_component_mode, schedule_definition, tier, time, audio, alternate_break_duration
            0x0106..=0x010B | 0x010D..=0x0111 | 0x0113 => Usage::Supplemental,
            // insert_audio_provisioning, delete_ControlWord, update_ControlWord
            0x0112 | 0x0300 | 0x0301 => Usage::Control,
            _ => Usage::NotInTheTable,
        }
    }

    /// Tells if this crate has a type for the operation. Why: an unknown operation with such an identifier has the wrong length.
    pub fn is_known(operation_identifier: u16) -> bool {
        matches!(
            operation_identifier,
            SPLICE_REQUEST
                | SPLICE_NULL
                | TIME_SIGNAL
                | INSERT_DESCRIPTOR
                | INSERT_TONES_DESCRIPTOR
                | INSERT_AVAILABLE_DESCRIPTOR
                | INSERT_SEGMENTATION_DESCRIPTOR
                | PROPRIETARY_COMMAND
                | INSERT_TIER
                | INSERT_TIME_DESCRIPTOR
        )
    }
}

/// What a splice_insert does (SCTE 104, splice_insert_type).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpliceType {
    StartNormal = 1,
    StartImmediate = 2,
    EndNormal = 3,
    EndImmediate = 4,
    Cancel = 5,
}

impl SpliceType {
    /// Gives the type of its number, or None.
    pub fn of(number: u8) -> Option<SpliceType> {
        Some(match number {
            1 => SpliceType::StartNormal,
            2 => SpliceType::StartImmediate,
            3 => SpliceType::EndNormal,
            4 => SpliceType::EndImmediate,
            5 => SpliceType::Cancel,
            _ => return None,
        })
    }

    /// Gives the name that the face and the log show: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL.
    pub fn label(self) -> &'static str {
        match self {
            SpliceType::StartNormal => "CUE OUT",
            SpliceType::StartImmediate => "CUE OUT NOW",
            SpliceType::EndNormal => "CUE IN",
            SpliceType::EndImmediate => "CUE IN NOW",
            SpliceType::Cancel => "CANCEL",
        }
    }

    /// Tells if this type starts a break.
    pub fn starts(self) -> bool {
        matches!(self, SpliceType::StartNormal | SpliceType::StartImmediate)
    }

    /// Tells if this type ends a break.
    pub fn ends(self) -> bool {
        matches!(self, SpliceType::EndNormal | SpliceType::EndImmediate)
    }
}

/// One splice_request_data: the order to leave the programme for a break, or to return.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpliceInsert {
    /// The splice_insert_type number as sent (a number that is not 1 to 5 is a fault that the receiver tells).
    pub splice_type: u8,
    pub event_identifier: u32,
    pub unique_program_identifier: u16,
    /// pre_roll_time: how long after the message is processed the splice happens, in milliseconds. Only the two normal types use it; not 0, it is
    /// at least 4000 (SCTE 104 sections 9.3.1.1 and 12.3).
    pub lead_time_milliseconds: u16,
    /// The length of the break in tenths of a second (0 = not told).
    pub break_duration_tenths: u16,
    pub available_number: u8,
    pub availables_expected: u8,
    /// The splicer returns to the programme by itself when the duration is over. It counts only with a duration that is not 0 (section 9.3.1.1).
    pub auto_return: bool,
}

/// One insert_segmentation_descriptor_request_data (SCTE 35 segmentation_descriptor): what a time_signal means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segmentation {
    pub event_identifier: u32,
    pub cancel: bool,
    /// The duration in seconds (0 = not told).
    pub duration_seconds: u16,
    pub upid_type: u8,
    pub upid: Vec<u8>,
    /// SCTE 35 table 22, segmentation_type_id (0x30 provider advertisement start, 0x31 end, 0x10 programme start …).
    pub type_identifier: u8,
    pub segment_number: u8,
    pub segments_expected: u8,
    pub duration_extension_frames: u8,
    pub delivery_not_restricted: bool,
    pub web_delivery_allowed: bool,
    pub no_regional_blackout: bool,
    pub archive_allowed: bool,
    pub device_restrictions: u8,
    /// The place of this segment in a collection of smaller ones. None: the sender did not ask for the fields.
    pub sub_segments: Option<SubSegments>,
}

/// The sub-segment fields of a segmentation descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubSegments {
    pub number: u8,
    pub expected: u8,
}

/// One operation of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    SpliceInsert(SpliceInsert),
    /// A heartbeat that the splicer answers with a splice_null.
    SpliceNull,
    /// A time_signal: the pre-roll of its descriptors in milliseconds, counted from the moment that the message is processed (section 9.8.1.1).
    TimeSignal { lead_time_milliseconds: u16 },
    Segmentation(Segmentation),
    /// Something more about the order before it, or a proprietary command, which is an order of its own.
    Addition(Addition),
    /// An operation that this file does not read: its identifier and its data.
    Unknown { operation_identifier: u16, data: Vec<u8> },
}

impl Operation {
    /// Gives the opID. Why: the judge looks up what the operation is in table 8-4 ([`operation::usage`]).
    pub fn operation_identifier(&self) -> u16 {
        operation_data(self).0
    }
}

/// When the message is processed: its pre-rolls count from then (table 12-2; time.rs has the meaning of the numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timestamp {
    /// On arrival.
    None,
    /// `seconds`: since 6 January 1980 with the leap seconds. `microseconds`: the 16 bits as sent, and one step is 256 microseconds.
    Utc { seconds: u32, microseconds: u16 },
    Vitc { hours: u8, minutes: u8, seconds: u8, frames: u8 },
    /// `edge`: 0 from open to closed, 1 from closed to open.
    Gpi { number: u8, edge: u8 },
}

/// One SCTE 104 multiple_operation_message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub protocol_version: u8,
    pub automation_system_index: u8,
    pub message_number: u8,
    pub splice_process_identifier_index: u16,
    pub scte35_protocol_version: u8,
    pub timestamp: Timestamp,
    pub operations: Vec<Operation>,
}

impl Message {
    /// Gives a message of one operation, protocol 0, no timestamp. Why: the generators send one order at a time.
    pub fn of(message_number: u8, operation: Operation) -> Message {
        Message { protocol_version: 0, automation_system_index: 0, message_number, splice_process_identifier_index: 0, scte35_protocol_version: 0, timestamp: Timestamp::None, operations: vec![operation] }
    }
}

/// Why a message could not be read: the text goes to the receiver's log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Fewer bytes than the fixed header.
    TooShort(usize),
    /// A single_operation_message (it begins with an operation identifier, not 0xFFFF): the first word is told.
    SingleOperation(u16),
    /// The timestamp type is not 0 to 3.
    TimeType(u8),
    /// The bytes end inside an operation or the timestamp.
    Truncated,
    /// The user data words begin with the message itself: the ST 2010 payload descriptor is missing.
    NoPayloadDescriptor,
    /// A payload descriptor that this file does not read (a message split over packets, which parts.rs puts together, or another version).
    PayloadDescriptor(u8),
    /// A multiple_operation_message where a single_operation_message was expected.
    MultipleOperation,
    /// The message_size is not the number of bytes.
    MessageSize { said: u16, received: usize },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::TooShort(bytes) => write!(formatter, "only {bytes} bytes: a message has at least {FIXED_BYTES}"),
            DecodeError::SingleOperation(word) => write!(formatter, "a single_operation_message (it begins with {word:#06X}, not 0xFFFF): it belongs on a connection, not here"),
            DecodeError::TimeType(number) => write!(formatter, "time_type {number}: only 0 none, 1 UTC, 2 VITC and 3 GPI exist"),
            DecodeError::Truncated => write!(formatter, "the bytes end inside an operation or the timestamp"),
            DecodeError::NoPayloadDescriptor => write!(formatter, "the ST 2010 payload descriptor (0x08) is missing before the message"),
            DecodeError::PayloadDescriptor(byte) => write!(formatter, "payload descriptor {byte:#04X}: only a whole version 1 message in one packet (0x08 or 0x09) is read"),
            DecodeError::MultipleOperation => write!(formatter, "a multiple_operation_message (it begins with 0xFFFF), not a single one"),
            DecodeError::MessageSize { said, received } => write!(formatter, "message_size says {said} bytes, and {received} came"),
        }
    }
}

/// Writes one operation's data. Why: encode() wraps it with its identifier and length.
fn operation_data(operation: &Operation) -> (u16, Vec<u8>) {
    match operation {
        Operation::SpliceInsert(splice) => {
            let mut data = vec![splice.splice_type];
            data.extend_from_slice(&splice.event_identifier.to_be_bytes());
            data.extend_from_slice(&splice.unique_program_identifier.to_be_bytes());
            data.extend_from_slice(&splice.lead_time_milliseconds.to_be_bytes());
            data.extend_from_slice(&splice.break_duration_tenths.to_be_bytes());
            data.extend_from_slice(&[splice.available_number, splice.availables_expected, splice.auto_return as u8]);
            (operation::SPLICE_REQUEST, data)
        }
        Operation::SpliceNull => (operation::SPLICE_NULL, Vec::new()),
        Operation::TimeSignal { lead_time_milliseconds } => (operation::TIME_SIGNAL, lead_time_milliseconds.to_be_bytes().to_vec()),
        Operation::Segmentation(segmentation) => {
            let mut data = segmentation.event_identifier.to_be_bytes().to_vec();
            data.push(segmentation.cancel as u8);
            data.extend_from_slice(&segmentation.duration_seconds.to_be_bytes());
            data.push(segmentation.upid_type);
            data.push(segmentation.upid.len().min(255) as u8);
            data.extend_from_slice(&segmentation.upid[..segmentation.upid.len().min(255)]);
            data.extend_from_slice(&[
                segmentation.type_identifier,
                segmentation.segment_number,
                segmentation.segments_expected,
                segmentation.duration_extension_frames,
                segmentation.delivery_not_restricted as u8,
                segmentation.web_delivery_allowed as u8,
                segmentation.no_regional_blackout as u8,
                segmentation.archive_allowed as u8,
                segmentation.device_restrictions,
            ]);
            if let Some(sub_segments) = segmentation.sub_segments {
                data.extend_from_slice(&[1, sub_segments.number, sub_segments.expected]);
            }
            (operation::INSERT_SEGMENTATION_DESCRIPTOR, data)
        }
        Operation::Addition(addition) => (addition.operation_identifier(), addition.data()),
        Operation::Unknown { operation_identifier, data } => (*operation_identifier, data.clone()),
    }
}

/// Gives the user data words of the ANC packet that carries a message: the ST 2010 payload descriptor, then the message.
///
/// Why: the generators put them in a packet. A splicer does not read a message without the descriptor.
pub fn user_data_words(message: &Message) -> Vec<u8> {
    let mut words = vec![PAYLOAD_DESCRIPTOR];
    words.extend(encode(message));
    words
}

/// Reads the user data words of an ANC packet: the ST 2010 payload descriptor, then the message.
///
/// Why: for a reader of one packet. The receiver takes the packets with [`parts::Reassembly`], which also reads split messages.
pub fn read_user_data_words(words: &[u8]) -> Result<(Message, u16), DecodeError> {
    match words {
        [] => Err(DecodeError::TooShort(0)),
        [0xFF, 0xFF, ..] => Err(DecodeError::NoPayloadDescriptor),
        [descriptor, message @ ..] if descriptor & !DUPLICATE_BIT == PAYLOAD_DESCRIPTOR => decode(message),
        [descriptor, ..] => Err(DecodeError::PayloadDescriptor(*descriptor)),
    }
}

/// Gives the bytes of a message (without the ST 2010 payload descriptor). Why: user_data_words() wraps them.
pub fn encode(message: &Message) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&MULTIPLE_OPERATION.to_be_bytes());
    bytes.extend_from_slice(&[0, 0]); // message_size, written at the end
    bytes.extend_from_slice(&[message.protocol_version, message.automation_system_index, message.message_number]);
    bytes.extend_from_slice(&message.splice_process_identifier_index.to_be_bytes());
    bytes.push(message.scte35_protocol_version);
    match message.timestamp {
        Timestamp::None => bytes.push(0),
        Timestamp::Utc { seconds, microseconds } => {
            bytes.push(1);
            bytes.extend_from_slice(&seconds.to_be_bytes());
            bytes.extend_from_slice(&microseconds.to_be_bytes());
        }
        Timestamp::Vitc { hours, minutes, seconds, frames } => bytes.extend_from_slice(&[2, hours, minutes, seconds, frames]),
        Timestamp::Gpi { number, edge } => bytes.extend_from_slice(&[3, number, edge]),
    }
    bytes.push(message.operations.len().min(255) as u8);
    for operation in message.operations.iter().take(255) {
        let (operation_identifier, data) = operation_data(operation);
        bytes.extend_from_slice(&operation_identifier.to_be_bytes());
        bytes.extend_from_slice(&(data.len() as u16).to_be_bytes());
        bytes.extend_from_slice(&data);
    }
    let size = bytes.len() as u16;
    bytes[2..4].copy_from_slice(&size.to_be_bytes());
    bytes
}

/// A cursor over bytes that tells when they run out. Why: decode() reads many fields in a row.
struct Reader<'bytes> {
    bytes: &'bytes [u8],
    position: usize,
}

impl<'bytes> Reader<'bytes> {
    fn take(&mut self, count: usize) -> Result<&'bytes [u8], DecodeError> {
        let end = self.position.checked_add(count).filter(|end| *end <= self.bytes.len()).ok_or(DecodeError::Truncated)?;
        let slice = &self.bytes[self.position..end];
        self.position = end;
        Ok(slice)
    }
    fn rest(&mut self) -> &'bytes [u8] {
        let slice = &self.bytes[self.position..];
        self.position = self.bytes.len();
        slice
    }
    fn byte(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16, DecodeError> {
        let pair = self.take(2)?;
        Ok(u16::from_be_bytes([pair[0], pair[1]]))
    }
    fn double_word(&mut self) -> Result<u32, DecodeError> {
        let quad = self.take(4)?;
        Ok(u32::from_be_bytes([quad[0], quad[1], quad[2], quad[3]]))
    }
}

/// Reads one operation from its identifier and data. A data length that does not fit is kept as an Unknown operation,
/// so that the receiver can tell it instead of losing the message.
fn read_operation(operation_identifier: u16, data: &[u8]) -> Operation {
    let unknown = || Operation::Unknown { operation_identifier, data: data.to_vec() };
    let mut reader = Reader { bytes: data, position: 0 };
    let result = (|| -> Result<Option<Operation>, DecodeError> {
        Ok(match operation_identifier {
            operation::SPLICE_REQUEST if data.len() == 14 || data.len() == 15 => Some(Operation::SpliceInsert(SpliceInsert {
                splice_type: reader.byte()?,
                event_identifier: reader.double_word()?,
                unique_program_identifier: reader.word()?,
                lead_time_milliseconds: reader.word()?,
                break_duration_tenths: reader.word()?,
                available_number: reader.byte()?,
                availables_expected: reader.byte()?,
                auto_return: reader.byte()? != 0,
            })),
            operation::SPLICE_NULL if data.is_empty() => Some(Operation::SpliceNull),
            operation::TIME_SIGNAL if data.len() == 2 => Some(Operation::TimeSignal { lead_time_milliseconds: reader.word()? }),
            operation::INSERT_SEGMENTATION_DESCRIPTOR if data.len() >= 12 => {
                let event_identifier = reader.double_word()?;
                let cancel = reader.byte()? != 0;
                let duration_seconds = reader.word()?;
                let upid_type = reader.byte()?;
                let upid_length = reader.byte()? as usize;
                let upid = reader.take(upid_length)?.to_vec();
                Some(Operation::Segmentation(Segmentation {
                    event_identifier,
                    cancel,
                    duration_seconds,
                    upid_type,
                    upid,
                    type_identifier: reader.byte()?,
                    segment_number: reader.byte()?,
                    segments_expected: reader.byte()?,
                    duration_extension_frames: reader.byte()?,
                    delivery_not_restricted: reader.byte()? != 0,
                    web_delivery_allowed: reader.byte()? != 0,
                    no_regional_blackout: reader.byte()? != 0,
                    archive_allowed: reader.byte()? != 0,
                    device_restrictions: reader.byte()?,
                    sub_segments: match reader.byte() {
                        // the fields are not there, or the sender says that they mean nothing
                        Err(_) | Ok(0) => None,
                        Ok(_) => Some(SubSegments { number: reader.byte()?, expected: reader.byte()? }),
                    },
                }))
            }
            _ => Addition::read(operation_identifier, data)?.map(Operation::Addition),
        })
    })();
    match result {
        Ok(Some(operation)) => operation,
        _ => unknown(),
    }
}

/// Reads the bytes of a message. Gives the message, and the message_size it said (the receiver checks it against the bytes).
///
/// Why: the judge reads each message with it, and read_user_data_words() each packet.
pub fn decode(bytes: &[u8]) -> Result<(Message, u16), DecodeError> {
    if bytes.len() < FIXED_BYTES {
        return Err(DecodeError::TooShort(bytes.len()));
    }
    let mut reader = Reader { bytes, position: 0 };
    let first = reader.word()?;
    if first != MULTIPLE_OPERATION {
        return Err(DecodeError::SingleOperation(first));
    }
    let message_size = reader.word()?;
    let protocol_version = reader.byte()?;
    let automation_system_index = reader.byte()?;
    let message_number = reader.byte()?;
    let splice_process_identifier_index = reader.word()?;
    let scte35_protocol_version = reader.byte()?;
    let timestamp = match reader.byte()? {
        0 => Timestamp::None,
        1 => Timestamp::Utc { seconds: reader.double_word()?, microseconds: reader.word()? },
        2 => Timestamp::Vitc { hours: reader.byte()?, minutes: reader.byte()?, seconds: reader.byte()?, frames: reader.byte()? },
        3 => Timestamp::Gpi { number: reader.byte()?, edge: reader.byte()? },
        other => return Err(DecodeError::TimeType(other)),
    };
    let operation_count = reader.byte()?;
    let mut operations = Vec::with_capacity(operation_count as usize);
    for _ in 0..operation_count {
        let operation_identifier = reader.word()?;
        let data_length = reader.word()? as usize;
        let data = reader.take(data_length)?;
        operations.push(read_operation(operation_identifier, data));
    }
    Ok((Message { protocol_version, automation_system_index, message_number, splice_process_identifier_index, scte35_protocol_version, timestamp, operations }, message_size))
}

/// Gives the name of a segmentation_type_id (SCTE 35 table 22), or "" when it is not one.
///
/// Why: the face and the log name the code, and the receiver tells a code that is not in the table.
pub fn segmentation_name(type_identifier: u8) -> &'static str {
    match type_identifier {
        0x00 => "NOT INDICATED",
        0x01 => "CONTENT IDENTIFICATION",
        0x02 => "CALL AD SERVER",
        0x10 => "PROGRAM START",
        0x11 => "PROGRAM END",
        0x12 => "PROGRAM EARLY TERMINATION",
        0x13 => "PROGRAM BREAKAWAY",
        0x14 => "PROGRAM RESUMPTION",
        0x15 => "PROGRAM RUNOVER PLANNED",
        0x16 => "PROGRAM RUNOVER UNPLANNED",
        0x17 => "PROGRAM OVERLAP START",
        0x18 => "PROGRAM BLACKOUT OVERRIDE",
        0x19 => "PROGRAM START IN PROGRESS",
        0x20 => "CHAPTER START",
        0x21 => "CHAPTER END",
        0x22 => "BREAK START",
        0x23 => "BREAK END",
        0x24 => "OPENING CREDIT START",
        0x25 => "OPENING CREDIT END",
        0x26 => "CLOSING CREDIT START",
        0x27 => "CLOSING CREDIT END",
        0x30 => "PROVIDER ADVERTISEMENT START",
        0x31 => "PROVIDER ADVERTISEMENT END",
        0x32 => "DISTRIBUTOR ADVERTISEMENT START",
        0x33 => "DISTRIBUTOR ADVERTISEMENT END",
        0x34 => "PROVIDER PLACEMENT OPPORTUNITY START",
        0x35 => "PROVIDER PLACEMENT OPPORTUNITY END",
        0x36 => "DISTRIBUTOR PLACEMENT OPPORTUNITY START",
        0x37 => "DISTRIBUTOR PLACEMENT OPPORTUNITY END",
        0x38 => "PROVIDER OVERLAY PLACEMENT START",
        0x39 => "PROVIDER OVERLAY PLACEMENT END",
        0x3A => "DISTRIBUTOR OVERLAY PLACEMENT START",
        0x3B => "DISTRIBUTOR OVERLAY PLACEMENT END",
        0x3C => "PROVIDER PROMO START",
        0x3D => "PROVIDER PROMO END",
        0x3E => "DISTRIBUTOR PROMO START",
        0x3F => "DISTRIBUTOR PROMO END",
        0x40 => "UNSCHEDULED EVENT START",
        0x41 => "UNSCHEDULED EVENT END",
        0x42 => "ALTERNATE CONTENT OPPORTUNITY START",
        0x43 => "ALTERNATE CONTENT OPPORTUNITY END",
        0x44 => "PROVIDER AD BLOCK START",
        0x45 => "PROVIDER AD BLOCK END",
        0x46 => "DISTRIBUTOR AD BLOCK START",
        0x47 => "DISTRIBUTOR AD BLOCK END",
        0x50 => "NETWORK START",
        0x51 => "NETWORK END",
        _ => "",
    }
}

/// Tells if a segmentation_type_id starts something (its end is the next code), ends it, or neither.
///
/// Why: the receiver pairs each start with its end. 0x10, 0x20, 0x22, 0x24, 0x26, 0x30, 0x32, 0x34, 0x36, 0x38, 0x3A, 0x3C, 0x3E, 0x40,
/// 0x42, 0x44, 0x46 and 0x50 start; the code after each (one more) ends it.
pub fn segmentation_starts(type_identifier: u8) -> bool {
    matches!(type_identifier, 0x10 | 0x20 | 0x22 | 0x24 | 0x26 | 0x30 | 0x32 | 0x34 | 0x36 | 0x38 | 0x3A | 0x3C | 0x3E | 0x40 | 0x42 | 0x44 | 0x46 | 0x50)
}

/// Gives the code that ends what `type_identifier` starts, or None when it starts nothing.
pub fn segmentation_end_of(type_identifier: u8) -> Option<u8> {
    segmentation_starts(type_identifier).then_some(type_identifier + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue_out() -> SpliceInsert {
        SpliceInsert { splice_type: 1, event_identifier: 0x0000_1234, unique_program_identifier: 7, lead_time_milliseconds: 4000, break_duration_tenths: 300, available_number: 1, availables_expected: 2, auto_return: true }
    }

    #[test]
    fn a_splice_insert_is_the_documented_bytes() {
        let bytes = encode(&Message::of(9, Operation::SpliceInsert(cue_out())));
        // reserved, size 0x001E (30), protocol 0, system 0, number 9, process identifier index 0, SCTE 35 version 0, no time, one operation
        assert_eq!(&bytes[..12], &[0xFF, 0xFF, 0x00, 0x1E, 0, 0, 9, 0, 0, 0, 0, 1]);
        // splice_request_data: 0x0101, 14 data bytes: type 1, event 0x1234, program 7, pre-roll 4000, duration 300, avail 1 of 2, auto-return
        assert_eq!(&bytes[12..18], &[0x01, 0x01, 0x00, 0x0E, 1, 0x00]);
        assert_eq!(&bytes[18..], &[0x00, 0x12, 0x34, 0x00, 0x07, 0x0F, 0xA0, 0x01, 0x2C, 1, 2, 1]);
        assert_eq!(bytes.len(), 0x1E);
    }

    #[test]
    fn every_operation_round_trips() {
        let segmentation = Segmentation {
            event_identifier: 99, cancel: false, duration_seconds: 30, upid_type: 0x0F, upid: b"urn:wbs:ad:1".to_vec(), type_identifier: 0x30, segment_number: 1, segments_expected: 1,
            duration_extension_frames: 0, delivery_not_restricted: true, web_delivery_allowed: true, no_regional_blackout: true, archive_allowed: true, device_restrictions: 3, sub_segments: None,
        };
        let message = Message {
            protocol_version: 0, automation_system_index: 2, message_number: 200, splice_process_identifier_index: 0x0102, scte35_protocol_version: 0,
            timestamp: Timestamp::Utc { seconds: 1_797_000_000, microseconds: 25_000 },
            operations: vec![Operation::SpliceInsert(cue_out()), Operation::SpliceNull, Operation::TimeSignal { lead_time_milliseconds: 5000 }, Operation::Segmentation(segmentation), Operation::Unknown { operation_identifier: 0x0800, data: vec![1, 2, 3] }],
        };
        let bytes = encode(&message);
        let (read, size) = decode(&bytes).expect("decodes");
        assert_eq!(read, message);
        assert_eq!(size as usize, bytes.len());
        for timestamp in [Timestamp::None, Timestamp::Vitc { hours: 1, minutes: 2, seconds: 3, frames: 4 }, Timestamp::Gpi { number: 2, edge: 1 }] {
            let mut other = message.clone();
            other.timestamp = timestamp;
            assert_eq!(decode(&encode(&other)).unwrap().0, other);
        }
    }

    #[test]
    fn bad_messages_say_why() {
        assert_eq!(decode(&[1, 2, 3]), Err(DecodeError::TooShort(3)));
        let mut single = encode(&Message::of(1, Operation::SpliceNull));
        single[0] = 0x01;
        single[1] = 0x01;
        assert_eq!(decode(&single), Err(DecodeError::SingleOperation(0x0101)));
        let mut bad_time = encode(&Message::of(1, Operation::SpliceNull));
        bad_time[10] = 9;
        assert_eq!(decode(&bad_time), Err(DecodeError::TimeType(9)));
        let whole = encode(&Message::of(1, Operation::SpliceInsert(cue_out())));
        assert_eq!(decode(&whole[..whole.len() - 4]), Err(DecodeError::Truncated));
    }

    #[test]
    fn a_wrong_length_keeps_the_operation_as_bytes() {
        let mut message = Message::of(1, Operation::SpliceInsert(cue_out()));
        let mut bytes = encode(&message);
        // cut one data byte out of the splice_insert: length 13
        bytes.pop();
        bytes[15] = 13;
        let size = bytes.len() as u16;
        bytes[2..4].copy_from_slice(&size.to_be_bytes());
        message = decode(&bytes).unwrap().0;
        assert!(matches!(message.operations[0], Operation::Unknown { operation_identifier: operation::SPLICE_REQUEST, .. }), "{:?}", message.operations);
    }

    #[test]
    fn segmentation_codes_pair() {
        assert_eq!(segmentation_name(0x30), "PROVIDER ADVERTISEMENT START");
        assert_eq!(segmentation_name(0x99), "");
        assert_eq!(segmentation_end_of(0x30), Some(0x31));
        assert_eq!(segmentation_end_of(0x10), Some(0x11));
        assert_eq!(segmentation_end_of(0x31), None);
        assert_eq!(SpliceType::of(1).map(SpliceType::label), Some("CUE OUT"));
        assert_eq!(SpliceType::of(6), None);
        for start in [0x42, 0x44, 0x46] {
            assert_eq!(segmentation_end_of(start), Some(start + 1));
            assert!(!segmentation_name(start).is_empty() && !segmentation_name(start + 1).is_empty());
        }
    }

    #[test]
    fn the_user_data_words_begin_with_the_payload_descriptor() {
        let message = Message::of(3, Operation::SpliceInsert(cue_out()));
        let mut words = user_data_words(&message);
        assert_eq!(&words[..3], &[0x08, 0xFF, 0xFF]);
        assert_eq!(read_user_data_words(&words).unwrap(), (message.clone(), words.len() as u16 - 1));
        words[0] = 0x09;
        assert!(read_user_data_words(&words).is_ok(), "a duplicate is still the message");
        words[0] = 0x0C;
        assert_eq!(read_user_data_words(&words), Err(DecodeError::PayloadDescriptor(0x0C)));
        assert_eq!(read_user_data_words(&encode(&message)), Err(DecodeError::NoPayloadDescriptor));
    }

    #[test]
    fn a_splice_request_with_the_entry_flag_is_read() {
        let mut bytes = encode(&Message::of(1, Operation::SpliceInsert(cue_out())));
        bytes.push(0);
        bytes[15] = 15;
        let size = bytes.len() as u16;
        bytes[2..4].copy_from_slice(&size.to_be_bytes());
        assert_eq!(decode(&bytes).unwrap().0.operations[0], Operation::SpliceInsert(cue_out()));
    }
}
