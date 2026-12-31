// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! Cuts the bytes of a TCP (Transmission Control Protocol) connection into SCTE (Society of Cable Telecommunications Engineers) 104 messages.
//!
//! Both kinds of message have their whole size in their third and fourth byte. Nothing else marks where a message begins, so after a size that
//! cannot be right the rest of the connection cannot be read.

use super::{single::HEADER_BYTES, FIXED_BYTES, MULTIPLE_OPERATION};

/// The port of SCTE 104 over TCP.
pub const SESSION_PORT: u16 = 5167;

/// A message_size that no message can have, or that is over the limit. The connection must be closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadSize {
    pub size: usize,
    pub most: usize,
}

impl std::fmt::Display for BadSize {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "message_size {}: a message has 12 to {} bytes here", self.size, self.most)
    }
}

/// The bytes that came and are not yet a whole message.
pub struct Frames {
    waiting: Vec<u8>,
    most: usize,
}

impl Frames {
    /// `most`: the largest message that is accepted. Why: the other end chooses the size, and it must not choose our memory.
    pub fn new(most: usize) -> Frames {
        Frames { waiting: Vec::new(), most }
    }

    /// Adds bytes as they came. Take the messages out with [`Frames::take_message`] before you add more.
    pub fn push(&mut self, bytes: &[u8]) {
        self.waiting.extend_from_slice(bytes);
    }

    /// Gives the next whole message. None: more bytes are needed.
    pub fn take_message(&mut self) -> Result<Option<Vec<u8>>, BadSize> {
        let [first, second, third, fourth, ..] = self.waiting[..] else { return Ok(None) };
        let size = usize::from(u16::from_be_bytes([third, fourth]));
        let least = if u16::from_be_bytes([first, second]) == MULTIPLE_OPERATION { FIXED_BYTES } else { HEADER_BYTES };
        if size < least || size > self.most {
            return Err(BadSize { size, most: self.most });
        }
        if self.waiting.len() < size {
            return Ok(None);
        }
        let rest = self.waiting.split_off(size);
        Ok(Some(std::mem::replace(&mut self.waiting, rest)))
    }
}
