// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! What a captioner has to send: each row as a timed record (50 / 02), some times, and as CEA-608 pairs in CDPs
//! (61 / 01), one pair each tick of 40 milliseconds.
//!
//! Why a separate file: the M5040C and each C303 send their rows the same way.

use crate::st2110_40::{self as anc, AncPacket, Rate};
use crate::{caption_burst, encode, TimedRecord};
use std::collections::VecDeque;

/// How many times each record goes, and each how many ticks. Why: a lost packet does not lose the row.
pub const REPEATS: u8 = 5;
const EACH: u64 = 3;

/// What waits to go out: the records (with the sends left) and the CEA-608 pairs.
#[derive(Default)]
pub struct Queue {
    records: VecDeque<(TimedRecord, u8)>,
    pairs: VecDeque<[u8; 2]>,
    tick_count: u64,
    cdp_sequence: u16,
}

impl Queue {
    /// Makes an empty queue. Why: a static needs it.
    pub const fn new() -> Queue {
        Queue { records: VecDeque::new(), pairs: VecDeque::new(), tick_count: 0, cdp_sequence: 0 }
    }
    /// Adds a row.
    pub fn push(&mut self, timed_record: TimedRecord) {
        self.pairs.extend(caption_burst(&timed_record.text));
        self.records.push_back((timed_record, REPEATS));
    }
    /// Forgets what waits.
    pub fn clear(&mut self) {
        self.records.clear();
        self.pairs.clear();
    }
    /// Tells if nothing waits.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty() && self.pairs.is_empty()
    }
    /// Gives the ANC (ancillary data) packets of this tick, 25 a second (none: nothing to say).
    pub fn tick(&mut self) -> Vec<AncPacket> {
        self.tick_count += 1;
        let mut out = Vec::new();
        if let Some(pair) = self.pairs.pop_front() {
            out.push(AncPacket { colour_difference: false, line: 10, horizontal_offset: 0, stream: None, did: anc::CDP_DID, sdid: anc::CDP_SDID, udw: anc::cdp(Rate { numerator: 25, denominator: 1 }, self.cdp_sequence, pair) });
            self.cdp_sequence = self.cdp_sequence.wrapping_add(1);
        }
        if self.tick_count.is_multiple_of(EACH) {
            // At most three records in one frame: the packet stays below an Ethernet frame.
            for (timed_record, left) in self.records.iter_mut().take(3) {
                out.push(AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: anc::TEXT_DID, sdid: anc::CHAT_SDID, udw: encode(timed_record) });
                *left -= 1;
            }
            self.records.retain(|(_, left)| *left > 0);
        }
        out
    }
}
