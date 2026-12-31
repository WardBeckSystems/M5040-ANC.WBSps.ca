// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! One TCP (Transmission Control Protocol) connection that carries messages of SCTE (Society of Cable Telecommunications Engineers) 104, for both
//! ends: scte_listener.rs and scte_connection.rs. Nothing here waits: each call takes what is there and comes back.
//!
//! Why the limits: the other end is not trusted. It chooses neither how much we read in one turn, nor how large a message we keep, nor how many
//! answers wait for it.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Instant;
use wbs_anc_wire::scte104::frames::Frames;
use wbs_anc_wire::scte104::MAXIMUM_MESSAGE_BYTES;

/// How many times one turn reads, and how much each time. Why: one busy connection must not stop the others.
const READS_EACH_TURN: usize = 4;
const READ_BYTES: usize = 4096;
/// The most bytes that wait for an end that does not read.
const MOST_WAITING_BYTES: usize = 65_536;

/// Why a connection cannot go on.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The other end closed it.
    Closed,
    /// A message_size that cannot be right.
    BadSize(String),
    /// A fault of the network, or an end that does not read.
    Failed(String),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Closed => write!(formatter, "the other end closed the connection"),
            Ended::BadSize(reason) | Ended::Failed(reason) => write!(formatter, "{reason}"),
        }
    }
}

/// A connection, with the bytes that came and are not yet a message, and those that wait to go out.
pub(crate) struct Link {
    stream: TcpStream,
    frames: Frames,
    outgoing: Vec<u8>,
    /// When the last whole message came. Why not the last byte: an end that sends one byte now and then is idle too.
    pub heard: Instant,
}

impl Link {
    pub fn new(stream: TcpStream) -> std::io::Result<Link> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(Link { stream, frames: Frames::new(MAXIMUM_MESSAGE_BYTES), outgoing: Vec::new(), heard: Instant::now() })
    }

    /// Gives the whole messages that came, and why the connection ended if it did.
    pub fn receive(&mut self) -> (Vec<Vec<u8>>, Option<Ended>) {
        let mut messages = Vec::new();
        let mut bytes = [0u8; READ_BYTES];
        for _ in 0..READS_EACH_TURN {
            match self.stream.read(&mut bytes) {
                Ok(0) => return (messages, Some(Ended::Closed)),
                Ok(count) => self.frames.push(&bytes[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return (messages, Some(Ended::Failed(error.to_string()))),
            }
            loop {
                match self.frames.take_message() {
                    Ok(Some(message)) => messages.push(message),
                    Ok(None) => break,
                    Err(error) => return (messages, Some(Ended::BadSize(error.to_string()))),
                }
            }
        }
        if !messages.is_empty() {
            self.heard = Instant::now();
        }
        (messages, None)
    }

    /// Sends a message, as far as the network takes it now; flush() sends the rest.
    pub fn send(&mut self, bytes: &[u8]) -> Result<(), Ended> {
        self.outgoing.extend_from_slice(bytes);
        self.flush()
    }

    pub fn flush(&mut self) -> Result<(), Ended> {
        while !self.outgoing.is_empty() {
            match self.stream.write(&self.outgoing) {
                Ok(0) => return Err(Ended::Closed),
                Ok(count) => drop(self.outgoing.drain(..count)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(Ended::Failed(error.to_string())),
            }
        }
        if self.outgoing.len() > MOST_WAITING_BYTES {
            return Err(Ended::Failed(format!("{} bytes wait and the other end does not read them", self.outgoing.len())));
        }
        Ok(())
    }
}
