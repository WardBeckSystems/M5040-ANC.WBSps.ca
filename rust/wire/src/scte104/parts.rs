// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! A message of SCTE (Society of Cable Telecommunications Engineers) 104 in the ancillary packets of ST 2010: whole in one packet, or split
//! over several, because one packet carries at most 254 bytes of it.
//!
//! The payload descriptor before the bytes tells the place of the packet:
//!
//! ```text
//! 3 bits 0   version (2 bits, 01)   continued_pkt: more follows   following_pkt: something came before   duplicate_msg
//! 0x08 the whole message   0x0C the first part   0x0E a part between   0x0A the last part
//! ```
//!
//! Where this comes from: the text of ST 2010 could not be read (ANSI/SCTE 104 2023 only names it, in its appendix C), and no capture of a
//! split message was found. The bits are as libklvanc has them (read for the fact only). The parts have no number, so a lost part shows only in the message_size, which the first part has.

use super::{DecodeError, DUPLICATE_BIT, MAXIMUM_MESSAGE_BYTES, MULTIPLE_OPERATION, PAYLOAD_DESCRIPTOR};

/// The bits of the payload descriptor that tell the place of a packet in a split message.
const CONTINUED_BIT: u8 = 0x04;
const FOLLOWING_BIT: u8 = 0x02;
/// The most bytes of a message in one packet: 255 user data words, one of them the payload descriptor.
pub const MOST_BYTES_IN_A_PACKET: usize = 254;
/// How long the parts of one message may take, in seconds. Our choice: a sender puts them in one picture, or in a few after each other.
pub const LONGEST_REASSEMBLY_SECONDS: f64 = 1.0;

/// Why a packet did not lead to a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartError {
    /// The packet itself cannot be read.
    Packet(DecodeError),
    /// A later part with no first part before it.
    WithoutStart,
    /// The message is, or says that it will be, over [`MAXIMUM_MESSAGE_BYTES`]: this many bytes.
    TooLong(usize),
    /// The last part came, and the bytes are not as many as message_size said: a part was lost.
    Incomplete { said: usize, received: usize },
    /// The last part did not come in time.
    Unfinished { received: usize },
}

impl std::fmt::Display for PartError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PartError::Packet(error) => write!(formatter, "{error}"),
            PartError::WithoutStart => write!(formatter, "a later part of a split message, and its first part did not come"),
            PartError::TooLong(bytes) => write!(formatter, "a split message of {bytes} bytes: at most {MAXIMUM_MESSAGE_BYTES} are kept"),
            PartError::Incomplete { said, received } => write!(formatter, "the parts of a split message have {received} bytes, its message_size says {said}: a part was lost"),
            PartError::Unfinished { received } => write!(formatter, "a split message stopped after {received} bytes: its last part did not come in {LONGEST_REASSEMBLY_SECONDS} s"),
        }
    }
}

/// The bytes of a whole message (without payload descriptors).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Whole {
    pub bytes: Vec<u8>,
    /// The parity and the checksum of each of its packets were right.
    pub clean: bool,
    /// Another message was begun before this one and never finished.
    pub another_was_cut_off: bool,
}

/// The parts that came of a message that is not yet whole.
#[derive(Clone, Debug)]
struct Started {
    bytes: Vec<u8>,
    clean: bool,
    began_at: f64,
}

/// Puts the parts of split messages together. It keeps one message at most, of a limited size and age.
#[derive(Clone, Debug, Default)]
pub struct Reassembly {
    started: Option<Started>,
    cut_off: bool,
}

impl Reassembly {
    /// Takes the user data words of one packet. None: more parts are needed.
    ///
    /// `clean`: the packet's parity and checksum were right. `now`: seconds of any clock that does not go back.
    pub fn take(&mut self, words: &[u8], clean: bool, now: f64) -> Result<Option<Whole>, PartError> {
        let (descriptor, bytes) = read_descriptor(words).map_err(PartError::Packet)?;
        let (continued, following) = (descriptor & CONTINUED_BIT != 0, descriptor & FOLLOWING_BIT != 0);
        if !following {
            // a new message: what was not finished is lost
            self.cut_off |= self.started.take().is_some();
            self.started = Some(Started { bytes: Vec::new(), clean: true, began_at: now });
        } else if let Some(unfinished) = self.expire(now) {
            return Err(unfinished);
        }
        let mut started = self.started.take().ok_or(PartError::WithoutStart)?;
        started.bytes.extend_from_slice(bytes);
        started.clean &= clean;
        if !continued && !following {
            return Ok(Some(self.whole(started)));
        }
        let said = size_of(&started.bytes);
        let longest = started.bytes.len().max(said.unwrap_or(0));
        if longest > MAXIMUM_MESSAGE_BYTES {
            return Err(PartError::TooLong(longest));
        }
        if continued {
            self.started = Some(started);
            return Ok(None);
        }
        match said {
            Some(said) if said == started.bytes.len() => Ok(Some(self.whole(started))),
            _ => Err(PartError::Incomplete { said: said.unwrap_or(0), received: started.bytes.len() }),
        }
    }

    /// Drops a message whose last part did not come in time, and says so. Why: silence is also a finding.
    pub fn expire(&mut self, now: f64) -> Option<PartError> {
        let started = self.started.take_if(|started| now - started.began_at > LONGEST_REASSEMBLY_SECONDS)?;
        Some(PartError::Unfinished { received: started.bytes.len() })
    }

    fn whole(&mut self, started: Started) -> Whole {
        Whole { bytes: started.bytes, clean: started.clean, another_was_cut_off: std::mem::take(&mut self.cut_off) }
    }
}

/// Gives the payload descriptor and the bytes after it.
fn read_descriptor(words: &[u8]) -> Result<(u8, &[u8]), DecodeError> {
    match words {
        [] => Err(DecodeError::TooShort(0)),
        [0xFF, 0xFF, ..] => Err(DecodeError::NoPayloadDescriptor),
        [descriptor, bytes @ ..] if descriptor & !(DUPLICATE_BIT | CONTINUED_BIT | FOLLOWING_BIT) == PAYLOAD_DESCRIPTOR => Ok((*descriptor, bytes)),
        [descriptor, ..] => Err(DecodeError::PayloadDescriptor(*descriptor)),
    }
}

/// Gives the message_size, when the bytes reach that far.
fn size_of(bytes: &[u8]) -> Option<usize> {
    bytes.get(2..4).map(|size| usize::from(u16::from_be_bytes([size[0], size[1]])))
}

/// Gives the user data words of each packet that a message needs: one, or as many as its size asks for. None: the message is longer than
/// [`MAXIMUM_MESSAGE_BYTES`], or its message_size is not its length.
///
/// Why: the counterpart of [`Reassembly`]. `bytes` is what [`super::encode`] gives.
pub fn split(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    if bytes.len() > MAXIMUM_MESSAGE_BYTES || size_of(bytes) != Some(bytes.len()) || bytes[..2] != MULTIPLE_OPERATION.to_be_bytes() {
        return None;
    }
    let last = bytes.len().div_ceil(MOST_BYTES_IN_A_PACKET) - 1;
    Some(
        bytes
            .chunks(MOST_BYTES_IN_A_PACKET)
            .enumerate()
            .map(|(place, part)| {
                let descriptor = PAYLOAD_DESCRIPTOR | if place < last { CONTINUED_BIT } else { 0 } | if place > 0 { FOLLOWING_BIT } else { 0 };
                [&[descriptor], part].concat()
            })
            .collect(),
    )
}
