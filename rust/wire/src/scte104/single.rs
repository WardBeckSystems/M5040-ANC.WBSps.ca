// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The single_operation_message of SCTE (Society of Cable Telecommunications Engineers) 104: what the automation system and the injector say
//! to each other on a TCP (Transmission Control Protocol) connection around the orders: init_request, alive_request, and the answers.
//!
//! ```text
//! opID (16)  messageSize (16, the whole message)  result (16)  result_extension (16)  protocol_version (8, 0)  AS_index (8)
//! message_number (8)  DPI_PID_index (16)  data
//! data: alive_request, alive_response: time(), or nothing: seconds (32), microseconds (32) | inject_response: the number of the order (8)
//!       | inject_complete_response: the number of the order (8), cue_message_count (8) | init_request, init_response, general_response: nothing
//! ```
//!
//! Where the layout comes from: ANSI/SCTE 104 2023. The message: table 8-1 and section 8.2.2.1 (a request has 0xFFFF as its result, and the
//! result extension is 0xFFFF unless an answer tells more with it). The operation identifiers: table 8-3. init_request and init_response have
//! no data (tables 9-1 and 9-2), alive_request and alive_response have time() (tables 9-3 and 9-4; sections 9.2.1.1 and 9.2.2.1 make it
//! optional), general_response has no data (table 9-12), inject_response: table 9-14, inject_complete_response: table 9-16. time(): table 12-1
//! and section 12.4.1. The results: table 14-1 (the names here are that table's meanings in our words). The captures of m1tk4/wireshark-scte
//! (MIT licence) have each of these messages but general_response, and the tests read them.

use super::time::LEAP_SECONDS_SINCE_1980;
use super::{DecodeError, Reader, MULTIPLE_OPERATION};

/// The bytes of a single_operation_message before its data.
pub(super) const HEADER_BYTES: usize = 13;
/// What a request has in place of a result, and every message has as its result extension when it has none.
pub const NO_RESULT: u16 = 0xFFFF;
/// The seconds between 1970 and 6 January 1980, where time() counts from.
pub const SECONDS_TO_1980: u32 = 315_964_800;

/// The operation identifiers of the single operation messages.
mod identifier {
    pub const GENERAL_RESPONSE: u16 = 0x0000;
    pub const INITIALISE_REQUEST: u16 = 0x0001;
    pub const INITIALISE_RESPONSE: u16 = 0x0002;
    pub const ALIVE_REQUEST: u16 = 0x0003;
    pub const ALIVE_RESPONSE: u16 = 0x0004;
    pub const INJECT_RESPONSE: u16 = 0x0007;
    pub const INJECT_COMPLETE_RESPONSE: u16 = 0x0008;
}

/// The results that this module gives (table 14-1).
pub mod result {
    pub const SUCCESS: u16 = 100;
    /// Another automation system already has this injector: the answer to its init_request (section 9.1).
    pub const INJECTOR_IN_USE: u16 = 110;
    pub const INVALID_MESSAGE_SIZE: u16 = 114;
    pub const INVALID_MESSAGE_SYNTAX: u16 = 115;
    /// Only an init_response has it: the two ends have no version in common.
    pub const INVALID_VERSION: u16 = 116;
    pub const BAD_SPLICE_PARAMETER: u16 = 121;
    /// "Too late": the pre-roll is too small. The injector makes its SCTE 35 message all the same (section 9.3.1.2).
    pub const TOO_LATE: u16 = 122;
    pub const TIME_TYPE_UNSUPPORTED: u16 = 123;
    /// The result extension names the operation (table 14-1).
    pub const UNKNOWN_OPERATION: u16 = 125;
    /// A message with a protocol_version that this end does not have.
    pub const VERSION_MISMATCH: u16 = 127;
}

/// Gives the meaning of a result, or "" for a number that is not in the table.
pub fn result_name(number: u16) -> &'static str {
    const NAMES: [&str; 29] = [
        "SUCCESS",
        "ACCESS DENIED",
        "NO CODE WORD AT THAT INDEX",
        "SERVICE NO LONGER PROVISIONED",
        "INSERTION NOT SUPPORTED",
        "DUPLICATE SERVICE NAME",
        "DUPLICATE SERVICE NAME ACCEPTED",
        "ENCRYPTION NOT SUPPORTED",
        "SHARED PACKET IDENTIFIER INDEX NOT ALLOWED",
        "PACKET IDENTIFIER INDEX NOT CONSISTENT",
        "INJECTOR ALREADY IN USE",
        "INJECTOR DOES NOT SERVE THIS AUTOMATION SYSTEM",
        "INJECTOR NOT PROVISIONED",
        "INJECTOR WILL BE REPLACED",
        "INVALID MESSAGE SIZE",
        "INVALID MESSAGE SYNTAX",
        "INVALID VERSION",
        "NO FAULT FOUND",
        "SERVICE NAME MISSING",
        "SHARED PACKET IDENTIFIER INDEX NOT FOUND",
        "SPLICE REQUEST FAILED",
        "SPLICE REQUEST REJECTED: BAD PARAMETER",
        "SPLICE REQUEST TOO LATE: PRE-ROLL TOO SMALL",
        "TIME TYPE NOT SUPPORTED",
        "UNKNOWN FAILURE",
        "UNKNOWN OPERATION",
        "UNKNOWN PACKET IDENTIFIER INDEX",
        "VERSION MISMATCH",
        "ANSWER OF A PROXY",
    ];
    number.checked_sub(result::SUCCESS).and_then(|position| NAMES.get(usize::from(position))).copied().unwrap_or("")
}

/// The time() of an alive message (table 12-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionTime {
    /// Since 6 January 1980, with the leap seconds since then counted in (section 12.4.1).
    pub seconds: u32,
    pub microseconds: u32,
}

impl SessionTime {
    /// Makes the time from seconds of UTC (Coordinated Universal Time) since 1970, as the clock of a computer counts them.
    ///
    /// The leap seconds are added, as section 12.4.1 says. Senders do not agree on them: the author of the dissector saw one that is 18
    /// seconds from the others. So a clock that is that far away is no fault of the clock (the listener and the connection allow 30 seconds).
    pub fn from_coordinated(seconds: f64) -> SessionTime {
        let microseconds = (seconds.max(0.0) * 1e6) as u64;
        SessionTime {
            seconds: ((microseconds / 1_000_000) as u32).wrapping_sub(SECONDS_TO_1980).wrapping_add(LEAP_SECONDS_SINCE_1980),
            microseconds: (microseconds % 1_000_000) as u32,
        }
    }

    /// Gives the time as seconds of UTC since 1970, as the clock of a computer counts them.
    pub fn coordinated_seconds(self) -> f64 {
        f64::from(SECONDS_TO_1980) - f64::from(LEAP_SECONDS_SINCE_1980) + f64::from(self.seconds) + f64::from(self.microseconds) / 1e6
    }

    /// Tells if the sender gave a time. All zero: it does not use the time (sections 9.2.1.1 and 9.2.2.1).
    pub fn is_told(self) -> bool {
        self.seconds != 0 || self.microseconds != 0
    }
}

/// What a single_operation_message says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SingleOperation {
    /// An answer that is only a result (table 9-12). The standard sends it after the two control word requests (table 9-13) and names it for
    /// news that nobody asked for (table 8-3); this module also answers with it where no other answer fits.
    GeneralResponse,
    /// The first message of a session.
    InitialiseRequest,
    InitialiseResponse,
    /// "Are you there?" The time is optional.
    AliveRequest { time: Option<SessionTime> },
    AliveResponse { time: Option<SessionTime> },
    /// The order with this number arrived; the result of the message says if it was accepted.
    InjectResponse { message_number: u8 },
    /// The order with this number is done, with this many SCTE 35 messages.
    InjectCompleteResponse { message_number: u8, cue_message_count: u8 },
    /// Another operation (configuration, provisioning, faults), or one of the above with a wrong length.
    Unknown { operation_identifier: u16, data: Vec<u8> },
}

/// One single_operation_message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SingleMessage {
    /// [`result`], or [`NO_RESULT`] in a request.
    pub result: u16,
    pub result_extension: u16,
    pub protocol_version: u8,
    pub automation_system_index: u8,
    pub message_number: u8,
    pub splice_process_identifier_index: u16,
    pub operation: SingleOperation,
}

impl SingleMessage {
    /// Gives a request of protocol 0 with the indexes 0.
    pub fn request(message_number: u8, operation: SingleOperation) -> SingleMessage {
        SingleMessage { result: NO_RESULT, result_extension: NO_RESULT, protocol_version: 0, automation_system_index: 0, message_number, splice_process_identifier_index: 0, operation }
    }

    /// Gives the bytes of the message.
    pub fn encode(&self) -> Vec<u8> {
        let (operation_identifier, data) = self.operation.identifier_and_data();
        let mut bytes = operation_identifier.to_be_bytes().to_vec();
        bytes.extend_from_slice(&((HEADER_BYTES + data.len()) as u16).to_be_bytes());
        bytes.extend_from_slice(&self.result.to_be_bytes());
        bytes.extend_from_slice(&self.result_extension.to_be_bytes());
        bytes.extend_from_slice(&[self.protocol_version, self.automation_system_index, self.message_number]);
        bytes.extend_from_slice(&self.splice_process_identifier_index.to_be_bytes());
        bytes.extend_from_slice(&data);
        bytes
    }

    /// Reads the bytes of one message. The bytes must be the whole message and nothing more: [`super::frames`] cuts a stream into messages.
    pub fn decode(bytes: &[u8]) -> Result<SingleMessage, DecodeError> {
        let mut reader = Reader { bytes, position: 0 };
        let operation_identifier = reader.word()?;
        if operation_identifier == MULTIPLE_OPERATION {
            return Err(DecodeError::MultipleOperation);
        }
        let message_size = reader.word()?;
        if usize::from(message_size) != bytes.len() {
            return Err(DecodeError::MessageSize { said: message_size, received: bytes.len() });
        }
        Ok(SingleMessage {
            result: reader.word()?,
            result_extension: reader.word()?,
            protocol_version: reader.byte()?,
            automation_system_index: reader.byte()?,
            message_number: reader.byte()?,
            splice_process_identifier_index: reader.word()?,
            operation: SingleOperation::read(operation_identifier, reader.rest()),
        })
    }
}

impl SingleOperation {
    fn identifier_and_data(&self) -> (u16, Vec<u8>) {
        let time_bytes = |time: &Option<SessionTime>| time.map_or(Vec::new(), |time| [time.seconds.to_be_bytes(), time.microseconds.to_be_bytes()].concat());
        match self {
            SingleOperation::GeneralResponse => (identifier::GENERAL_RESPONSE, Vec::new()),
            SingleOperation::InitialiseRequest => (identifier::INITIALISE_REQUEST, Vec::new()),
            SingleOperation::InitialiseResponse => (identifier::INITIALISE_RESPONSE, Vec::new()),
            SingleOperation::AliveRequest { time } => (identifier::ALIVE_REQUEST, time_bytes(time)),
            SingleOperation::AliveResponse { time } => (identifier::ALIVE_RESPONSE, time_bytes(time)),
            SingleOperation::InjectResponse { message_number } => (identifier::INJECT_RESPONSE, vec![*message_number]),
            SingleOperation::InjectCompleteResponse { message_number, cue_message_count } => (identifier::INJECT_COMPLETE_RESPONSE, vec![*message_number, *cue_message_count]),
            SingleOperation::Unknown { operation_identifier, data } => (*operation_identifier, data.clone()),
        }
    }

    fn read(operation_identifier: u16, data: &[u8]) -> SingleOperation {
        let time = match *data {
            [first, second, third, fourth, fifth, sixth, seventh, eighth] => {
                Some(SessionTime { seconds: u32::from_be_bytes([first, second, third, fourth]), microseconds: u32::from_be_bytes([fifth, sixth, seventh, eighth]) })
            }
            _ => None,
        };
        match (operation_identifier, data) {
            (identifier::GENERAL_RESPONSE, []) => SingleOperation::GeneralResponse,
            (identifier::INITIALISE_REQUEST, []) => SingleOperation::InitialiseRequest,
            (identifier::INITIALISE_RESPONSE, []) => SingleOperation::InitialiseResponse,
            (identifier::ALIVE_REQUEST, _) if data.is_empty() || time.is_some() => SingleOperation::AliveRequest { time },
            (identifier::ALIVE_RESPONSE, _) if data.is_empty() || time.is_some() => SingleOperation::AliveResponse { time },
            (identifier::INJECT_RESPONSE, [message_number]) => SingleOperation::InjectResponse { message_number: *message_number },
            (identifier::INJECT_COMPLETE_RESPONSE, [message_number, cue_message_count]) => {
                SingleOperation::InjectCompleteResponse { message_number: *message_number, cue_message_count: *cue_message_count }
            }
            _ => SingleOperation::Unknown { operation_identifier, data: data.to_vec() },
        }
    }
}
