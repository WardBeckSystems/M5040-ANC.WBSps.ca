// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The SCTE (Society of Cable Telecommunications Engineers) bucket: the generators of SCTE 104 triggers and the receiver
//! that judges them, over SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 ancillary data.
//!
//! Why: the user asked for it (user, 2026-12-22: "with the ANC (Ancillary data) transmitters, I would like a new bucket that handles SCTE
//! triggers, a receiver to test things and validate and also a few generators").
//!
//! - The generators (M5041S SPLICE, M5041T SIGNAL, M5041B BREAKS) send SCTE 104 messages (DID (Data Identifier) 0x41 / SDID (Secondary Data Identifier) 0x07, line 13) as an
//!   RTP (Real-time Transport Protocol) stream to 239.40.<host octet 4>.3:5040. Each message goes out three times, 20 milliseconds apart (UDP (User Datagram Protocol)
//!   can lose one); the repeats carry the same message number, so a receiver counts them as one. With nothing to send the
//!   stream still runs: an RTP packet with no ANC packet each 40 milliseconds. A splice_null heartbeat each second is a key (HEARTBEAT).
//!   - M5041S: splice_insert orders: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL.
//!   - M5041T: a time_signal with a segmentation descriptor: the type is any code of SCTE 35 table 22.
//!   - M5041B: the break sequencer: a cue out for BREAK seconds, the cue in after them, again each EVERY seconds.
//! - The receiver (M5041R) joins a group and port, reads the SCTE 104 packets and judges each: the ANC level (parity,
//!   checksum), the message (size, protocol, operations) and the meaning (a cue in with no cue out, a break that is
//!   over its duration, a pre-roll that is too short, an event number that is used twice). Each judgement is OK,
//!   WARN or FAIL, with its reasons. The judge (`Judge`) holds no socket: its tests run on messages.
//!
//! API (Application Programming Interface):
//! - GET  /api/scte: `{generator: {...}, receiver: {...}, listener: {...}, connection: {...}}`
//! - POST /api/scte: `{generator: {enable, heartbeat, splice: {action, duration_seconds, pre_roll_milliseconds, auto_return, event_identifier, additions},
//!   segment: {type_identifier, duration_seconds, pre_roll_milliseconds, upid, cancel, event_identifier, sub_segment_number, sub_segments_expected, additions},
//!   proprietary: {identifier, command, data}, sequencer: {enable, break_seconds, every_seconds, pre_roll_milliseconds}}}` (`additions` and
//!   `proprietary`: scte_additions.rs) | `{receiver: {enable, group, port, clear}}`
//!   | `{listener: {enable, interface, port, clear}}` (scte_listener.rs) | `{connection: {address, port, automation_system_index,
//!   splice_process_identifier_index, connect}}` (scte_connection.rs)

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, AncPacket};
use crate::{lock, receiver, scte_additions, scte_connection, scte_listener, DEFAULT_PORT, FPS, PAYLOAD_TYPE};
use wbs_anc_wire::scte104::parts::Reassembly;
use wbs_anc_wire::scte104::operation::{usage, Usage};
use wbs_anc_wire::scte104::single::{result, NO_RESULT};
use wbs_anc_wire::scte104::time::{Count, LEAP_SECONDS_SINCE_1980};
use wbs_anc_wire::scte104::{self, Addition, DecodeError, Message, Operation, Segmentation, SpliceInsert, SpliceType, SubSegments, Timestamp, LARGEST_TIER};

/// The Discovery owner name of the generator's announcement. Why: Discovery replaces the announcements of one owner as a set.
const OWNER: &str = "scte";
/// How many times each message goes out, and the pause between them.
const REPEATS: u8 = 3;
const REPEAT_PAUSE: Duration = Duration::from_millis(20);
/// The ANC line of the SCTE 104 packets (the chat room is on 12).
const LINE: u16 = 13;
/// How many log lines each side keeps.
pub(crate) const KEEP: usize = 60;
/// How long a repeat of a message counts as the same message, in seconds.
const REPEAT_WINDOW: f64 = 2.0;
/// The most events, and the most open segments, that the judge remembers. Our choice. Why: a receiver runs for months, and the sender chooses the
/// numbers. The oldest is forgotten first.
const MOST_REMEMBERED: usize = 1024;
/// How long the judge remembers an event or an open segment, in seconds: one day. Our choice: a programme can be that long.
const LONGEST_REMEMBERED: f64 = 86_400.0;
/// How far a timestamp may be from the time here before the judge no longer counts from it, in seconds.
const FARTHEST_TIMESTAMP: f64 = 86_400.0;
/// How much later than its moment an order with a timestamp may come, in seconds. Why: two clocks never agree completely.
const LATE_TOLERANCE: f64 = 0.5;
/// How far the clock of a sender may be from the clock here before the judge tells it, in seconds.
pub(crate) const FARTHEST_CLOCK: f64 = 30.0;
/// How long the timecode of the stream stays good without a new one, in seconds.
const TIMECODE_AGE: f64 = 2.0;
/// The source of the messages that come as ancillary data. The connections of scte_listener.rs have the numbers from 1.
pub(crate) const ANCILLARY_SOURCE: u64 = 0;
/// How far past its duration a break may run before the judge says it is over, in seconds.
const OVERDUE_SECONDS: f64 = 5.0;
/// The shortest pre-roll of a splice_request that is not 0, in milliseconds (ANSI/SCTE 104 2023, section 12.3).
const SHORTEST_LEAD_TIME: u16 = 4000;
/// The longest UPID (Unique Program Identifier) that is sent. Why: the whole message must fit in the 255 user data words of one packet.
const LONGEST_UPID: usize = 200;

/// Gives 239.40.<host octet 4>.3: the group of the SCTE stream (the generator is .1 and the chat room .2).
pub fn scte_group() -> Ipv4Addr {
    Ipv4Addr::new(239, 40, wbs_net::host_ip_version_4().octets()[3], 3)
}

/// The verdict of one judgement. Why: the face colours each log line by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Ok,
    Warn,
    Fail,
}

impl Verdict {
    fn word(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Warn => "warn",
            Verdict::Fail => "fail",
        }
    }
}

/// One thing that the judge found: how bad it is, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub verdict: Verdict,
    pub reason: String,
    /// What an injector would answer for it (SCTE 104 result; SUCCESS when it would accept the order all the same).
    pub result: u16,
    /// What the answer tells more: the operation that is not known (table 14-1, result 125), or 0xFFFF.
    pub result_extension: u16,
}

fn fail(reason: impl Into<String>) -> Finding {
    refuse(result::SUCCESS, reason)
}

/// A fault that an injector refuses with this result.
fn refuse(result: u16, reason: impl Into<String>) -> Finding {
    Finding { verdict: Verdict::Fail, reason: reason.into(), result, result_extension: NO_RESULT }
}

pub(crate) fn warn(reason: impl Into<String>) -> Finding {
    Finding { verdict: Verdict::Warn, reason: reason.into(), result: result::SUCCESS, result_extension: NO_RESULT }
}

/// What the judge remembers of earlier messages: a limited number of entries of a limited age.
struct Memory<Key, Value> {
    entries: BTreeMap<Key, (Value, f64)>,
}

impl<Key, Value> Default for Memory<Key, Value> {
    fn default() -> Self {
        Memory { entries: BTreeMap::new() }
    }
}

impl<Key: Ord + Clone, Value> Memory<Key, Value> {
    fn get(&self, key: &Key) -> Option<&Value> {
        self.entries.get(key).map(|(value, _)| value)
    }

    fn remove(&mut self, key: &Key) -> bool {
        self.entries.remove(key).is_some()
    }

    /// Adds an entry. When the memory is full, the oldest goes. Gives true then.
    fn insert(&mut self, key: Key, value: Value, now: f64) -> bool {
        let full = self.entries.len() >= MOST_REMEMBERED && !self.entries.contains_key(&key);
        if full {
            let oldest = self.entries.iter().min_by(|(_, (_, one)), (_, (_, other))| one.total_cmp(other)).map(|(key, _)| key.clone());
            oldest.and_then(|key| self.entries.remove(&key));
        }
        self.entries.insert(key, (value, now));
        full
    }

    /// Drops the entries that are over a day old.
    fn forget_old(&mut self, now: f64) {
        self.entries.retain(|_, (_, at)| now - *at <= LONGEST_REMEMBERED);
    }
}

/// What the judge knows of the message that an operation is in.
struct Situation {
    now: f64,
    /// The moment that the pre-roll counts from: the timestamp, or the arrival.
    reference: f64,
    /// The reference is a timestamp that the judge could place.
    timed: bool,
    /// How many seconds later the reference is when the sender leaves the leap seconds out of a UTC timestamp. 0: no such doubt.
    leap_second_doubt: f64,
    timestamp: Timestamp,
    has_segmentation: bool,
    /// The order ("Normal" operation of table 8-4) before this operation: what a Supplemental operation here changes.
    order: Option<Order>,
    /// This is the first operation of the message.
    first: bool,
}

/// The kinds of order that the judge tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Splice { lead_time_milliseconds: u16 },
    SpliceNull,
    TimeSignal,
    /// A proprietary command, or a Normal operation that this receiver does not read.
    Other,
}

impl Order {
    /// Gives the order that an operation is, or None for one that is no order.
    fn of(operation: &Operation) -> Option<Order> {
        Some(match operation {
            Operation::SpliceInsert(splice) => Order::Splice { lead_time_milliseconds: splice.lead_time_milliseconds },
            Operation::SpliceNull => Order::SpliceNull,
            Operation::TimeSignal { .. } => Order::TimeSignal,
            other if usage(other.operation_identifier()) == Usage::Normal => Order::Other,
            _ => return None,
        })
    }
}

/// The moment of a timestamp, as the judge could place it.
struct Placed {
    moment: f64,
    leap_second_doubt: f64,
}

/// A break that the judge has seen begin and not end.
#[derive(Clone, Debug, PartialEq)]
struct OpenBreak {
    event_identifier: u32,
    started_at: f64,
    /// The break's length in seconds, when the cue out told it.
    expected_seconds: Option<f64>,
    auto_return: bool,
    told_overdue: bool,
}

/// One line of the receiver's log.
#[derive(Clone, Debug)]
pub struct Event {
    pub at: f64,
    pub message_number: Option<u8>,
    pub summary: String,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
    /// What an injector would answer (SCTE 104 result).
    pub result: u16,
    pub result_extension: u16,
}

impl Event {
    /// Makes the log line of these findings: the worst verdict counts.
    pub(crate) fn of(at: f64, message_number: Option<u8>, summary: String, findings: Vec<Finding>) -> Event {
        let verdict = findings.iter().map(|finding| finding.verdict).max().unwrap_or(Verdict::Ok);
        // the first fault decides the answer
        let (result, result_extension) = findings.iter().map(|finding| (finding.result, finding.result_extension)).find(|(result, _)| *result != result::SUCCESS).unwrap_or((result::SUCCESS, NO_RESULT));
        Event { at, message_number, summary, verdict, reasons: findings.into_iter().map(|finding| finding.reason).collect(), result, result_extension }
    }

    pub(crate) fn json(&self) -> Value {
        json!({"at": self.at, "message_number": self.message_number, "summary": self.summary, "verdict": self.verdict.word(), "reasons": self.reasons,
               "result": self.result, "result_name": scte104::single::result_name(self.result)})
    }
}

/// The judge of SCTE 104 messages: it remembers breaks, events and message numbers and says what each new message means.
///
/// Why: the receiver and the tests use the same rules; the judge holds no socket and no clock. The caller gives the
/// time, in seconds of UTC (Coordinated Universal Time) since 1970: a UTC timestamp in a message is compared with it.
#[derive(Default)]
pub struct Judge {
    open_break: Option<OpenBreak>,
    /// The segmentations that began and did not end: the end code → (event identifier, when).
    open_segments: Memory<(u8, u32), ()>,
    /// Event identifiers of splice_inserts that were seen, with the type of the first.
    seen_events: Memory<u32, u8>,
    /// The last message of each source and message number: its bytes and when (for the repeats). Only those inside the REPEAT_WINDOW are kept.
    last_by_number: BTreeMap<(u64, u8), (Vec<u8>, f64)>,
    /// The parts of a message that is split over several packets.
    reassembly: Reassembly,
    /// The last timecode of the stream (seconds of the day) and when it came.
    timecode: Option<(f64, f64)>,
    /// How many open segments and events were dropped because the memory was full.
    pub forgotten: u64,
    pub messages: u64,
    pub repeats: u64,
    pub ok: u64,
    pub warnings: u64,
    pub faults: u64,
}

impl Judge {
    /// Tells how long the open break has run and what it should take: (seconds left or None, event identifier).
    pub fn break_state(&self, now: f64) -> Option<(u32, f64, Option<f64>)> {
        self.open_break.as_ref().map(|open| (open.event_identifier, now - open.started_at, open.expected_seconds))
    }

    /// Forgets everything. Why: the CLEAR key.
    pub fn clear(&mut self) {
        *self = Judge::default();
    }

    /// Takes the timecode that came beside the messages. Why: a VITC (Vertical Interval Timecode) timestamp is a time of this timecode.
    pub fn hear_timecode(&mut self, timecode: &st2110_40::Timecode, now: f64) {
        let second_of_day = f64::from(timecode.hours) * 3600.0 + f64::from(timecode.minutes) * 60.0 + f64::from(timecode.seconds);
        self.timecode = Some((second_of_day, now));
    }

    fn count(&mut self, verdict: Verdict) {
        match verdict {
            Verdict::Ok => self.ok += 1,
            Verdict::Warn => self.warnings += 1,
            Verdict::Fail => self.faults += 1,
        }
    }

    /// Judges the user data words of one SCTE 104 packet. Gives None for a repeat of a message that was just judged, and for a part of a
    /// split message that is not yet whole.
    ///
    /// `anc_clean`: the packet's parity and checksum were right.
    pub fn hear(&mut self, udw: &[u8], anc_clean: bool, now: f64) -> Option<Event> {
        let damaged = || fail("ST 291 parity or checksum is wrong: the packet was damaged on the way");
        match self.reassembly.take(udw, anc_clean, now) {
            Ok(None) => None,
            Ok(Some(whole)) => {
                let mut findings = Vec::new();
                if !whole.clean {
                    findings.push(damaged());
                }
                if whole.another_was_cut_off {
                    findings.push(warn("a split message before this one never got its last part"));
                }
                self.hear_message(&whole.bytes, ANCILLARY_SOURCE, findings, now)
            }
            Err(error) => {
                let findings = if anc_clean { Vec::new() } else { vec![damaged()] };
                Some(self.unreadable(refuse(result::INVALID_MESSAGE_SYNTAX, format!("not a readable message: {error}")), findings, now))
            }
        }
    }

    /// Judges one whole multiple_operation_message. Gives None for a repeat of a message of this source that was just judged.
    ///
    /// `findings`: what the caller already found.
    pub(crate) fn hear_message(&mut self, bytes: &[u8], source: u64, mut findings: Vec<Finding>, now: f64) -> Option<Event> {
        let (message, size) = match scte104::decode(bytes) {
            Ok(pair) => pair,
            Err(error) => {
                let result = if matches!(error, DecodeError::TimeType(_)) { result::TIME_TYPE_UNSUPPORTED } else { result::INVALID_MESSAGE_SYNTAX };
                return Some(self.unreadable(refuse(result, format!("not a readable message: {error}")), findings, now));
            }
        };
        // A repeat: the same number and the same bytes inside the window.
        self.last_by_number.retain(|_, (_, at)| now - *at <= REPEAT_WINDOW);
        let number = (source, message.message_number);
        if let Some((earlier, _)) = self.last_by_number.get(&number) {
            if earlier == bytes {
                self.repeats += 1;
                return None;
            }
            findings.push(fail(format!("message number {} is used again with other content inside {REPEAT_WINDOW} s: a receiver would drop it as a repeat", message.message_number)));
        }
        self.last_by_number.insert(number, (bytes.to_vec(), now));
        self.messages += 1;
        if usize::from(size) != bytes.len() {
            findings.push(refuse(result::INVALID_MESSAGE_SIZE, format!("message_size says {size} bytes, the packet has {}", bytes.len())));
        }
        if message.protocol_version != 0 {
            findings.push(refuse(result::VERSION_MISMATCH, format!("protocol_version is {}: SCTE 104 defines 0 (section 8.2.3.3)", message.protocol_version)));
        }
        if message.scte35_protocol_version != 0 {
            findings.push(refuse(result::INVALID_MESSAGE_SYNTAX, format!("SCTE35_protocol_version is {}: SCTE 35 defines 0 (section 8.2.3.3)", message.scte35_protocol_version)));
        }
        if message.operations.is_empty() {
            findings.push(warn("the message has no operations: it asks for nothing"));
        }
        let summaries = self.judge_operations(&message, now, &mut findings);
        let event = Event::of(now, Some(message.message_number), summaries.join(" + "), findings);
        self.count(event.verdict);
        Some(event)
    }

    /// Makes the log line of a message that cannot be read, and counts it.
    pub(crate) fn unreadable(&mut self, finding: Finding, mut findings: Vec<Finding>, now: f64) -> Event {
        self.messages += 1;
        self.count(Verdict::Fail);
        findings.push(finding);
        Event::of(now, None, "UNREADABLE MESSAGE".into(), findings)
    }

    fn judge_operations(&mut self, message: &Message, now: f64, findings: &mut Vec<Finding>) -> Vec<String> {
        let placed = self.place_timestamp(message.timestamp, now, findings);
        let mut situation = Situation {
            now,
            reference: placed.as_ref().map_or(now, |placed| placed.moment),
            timed: placed.is_some(),
            leap_second_doubt: placed.map_or(0.0, |placed| placed.leap_second_doubt),
            timestamp: message.timestamp,
            has_segmentation: message.operations.iter().any(|operation| matches!(operation, Operation::Segmentation(_))),
            order: None,
            first: true,
        };
        let mut summaries = Vec::new();
        for operation in &message.operations {
            check_place(operation, &situation, findings);
            summaries.push(self.judge_operation(operation, &situation, findings));
            situation.order = Order::of(operation).or(situation.order);
            situation.first = false;
        }
        summaries
    }

    /// Gives the moment that a timestamp names, or None when there is none or it cannot be placed.
    fn place_timestamp(&self, timestamp: Timestamp, now: f64, findings: &mut Vec<Finding>) -> Option<Placed> {
        if let Some(fault) = timestamp.fault() {
            findings.push(refuse(result::INVALID_MESSAGE_SYNTAX, fault));
            return None;
        }
        let mut leap_second_doubt = 0.0;
        let moment = match timestamp {
            Timestamp::None => return None,
            Timestamp::Utc { .. } => {
                let (moment, count) = timestamp.placed(now)?;
                match count {
                    Count::Standard => leap_second_doubt = f64::from(LEAP_SECONDS_SINCE_1980),
                    Count::From1970 => findings.push(warn(
                        "UTC_seconds counts from 1970: SCTE 104 section 12.5.1 counts from 6 January 1980 with the leap seconds, so an injector would wait ten years. The judge reads it as the sender means it",
                    )),
                }
                moment
            }
            Timestamp::Vitc { .. } => {
                let Some((second_of_day, _)) = self.timecode.filter(|(_, at)| now - at <= TIMECODE_AGE) else {
                    findings.push(warn("a VITC timestamp, and no timecode comes beside it to compare it with: the judge counts from the arrival"));
                    return None;
                };
                now + timestamp.seconds_after_timecode(second_of_day)?
            }
            Timestamp::Gpi { number, .. } => {
                findings.push(warn(format!("the order waits for contact {number} of the splicer, which this receiver cannot see: the judge counts from the arrival")));
                return None;
            }
        };
        if (moment - now).abs() > FARTHEST_TIMESTAMP {
            findings.push(warn(format!("the timestamp is {:.1} days from the time here: the judge counts from the arrival", (moment - now) / 86_400.0)));
            return None;
        }
        Some(Placed { moment, leap_second_doubt })
    }

    /// Tells an order with a timestamp whose moment is already over. `refused`: an injector refuses it (a splice); a time_signal is sent as soon
    /// as possible (section 9.8.1.1), so it is only told.
    fn check_not_late(situation: &Situation, lead_time_milliseconds: u16, refused: bool, findings: &mut Vec<Finding>) {
        let late = situation.now - situation.reference - f64::from(lead_time_milliseconds) / 1000.0;
        if !situation.timed || late <= LATE_TOLERANCE {
            return;
        }
        let words = format!("the order came {late:.1} s after the moment of its timestamp and pre-roll");
        if situation.leap_second_doubt > 0.0 && late <= situation.leap_second_doubt + LATE_TOLERANCE {
            // a sender that counts no leap seconds is this much early in our reading, and the judge cannot tell which it is
            findings.push(warn(format!("{words}: it is late, or the sender leaves the {LEAP_SECONDS_SINCE_1980} leap seconds out of UTC_seconds (SCTE 104 section 12.5.1 counts them in)")));
        } else if refused {
            findings.push(refuse(result::TOO_LATE, words));
        } else {
            findings.push(warn(format!("{words}: an injector sends it as soon as it can")));
        }
    }

    fn judge_operation(&mut self, operation: &Operation, situation: &Situation, findings: &mut Vec<Finding>) -> String {
        match operation {
            Operation::SpliceNull => "SPLICE NULL (HEARTBEAT)".into(),
            Operation::TimeSignal { lead_time_milliseconds } => {
                if !situation.has_segmentation {
                    findings.push(warn("a time_signal with no segmentation descriptor beside it marks no event (SCTE 35)"));
                }
                if *lead_time_milliseconds < SHORTEST_LEAD_TIME && *lead_time_milliseconds != 0 {
                    findings.push(warn(format!("pre-roll {lead_time_milliseconds} ms is under {SHORTEST_LEAD_TIME} ms: a splicer may be too late (SCTE 104 names a shortest pre-roll only for a splice_request)")));
                }
                Self::check_not_late(situation, *lead_time_milliseconds, false, findings);
                format!("TIME SIGNAL, PRE-ROLL {lead_time_milliseconds} MS")
            }
            Operation::Unknown { operation_identifier, data } => {
                let known = scte104::operation::is_known(*operation_identifier);
                let finding = warn(format!("operation {operation_identifier:#06X} ({} data bytes) is not one that this receiver knows, or its length is wrong", data.len()));
                // the answer names the operation that is not known (table 14-1)
                findings.push(if known { Finding { result: result::INVALID_MESSAGE_SYNTAX, ..finding } } else { Finding { result: result::UNKNOWN_OPERATION, result_extension: *operation_identifier, ..finding } });
                format!("OPERATION {operation_identifier:#06X}")
            }
            Operation::SpliceInsert(splice) => self.judge_splice(splice, situation, findings),
            Operation::Segmentation(segmentation) => self.judge_segmentation(segmentation, situation.now, findings),
            Operation::Addition(addition) => judge_addition(addition, situation, findings),
        }
    }

    fn judge_splice(&mut self, splice: &SpliceInsert, situation: &Situation, findings: &mut Vec<Finding>) -> String {
        let (now, reference) = (situation.now, situation.reference);
        let Some(kind) = SpliceType::of(splice.splice_type) else {
            findings.push(refuse(result::BAD_SPLICE_PARAMETER, format!("splice_insert_type {} does not exist (1 to 5)", splice.splice_type)));
            return format!("SPLICE TYPE {}", splice.splice_type);
        };
        let duration_seconds = splice.break_duration_tenths as f64 / 10.0;
        let mut text = format!("{} #{}", kind.label(), splice.event_identifier);
        if matches!(kind, SpliceType::StartNormal | SpliceType::EndNormal) {
            Self::check_not_late(situation, splice.lead_time_milliseconds, true, findings);
            check_lead_time(kind, splice.lead_time_milliseconds, findings);
        }
        if kind.starts() {
            // a break with auto_return that has run its length is over: the splicer is back in the programme
            self.end_auto_return(now, 0.0);
            text.push_str(&format!(", {duration_seconds:.1} S{}", if splice.auto_return { ", AUTO RETURN" } else { "" }));
            if kind == SpliceType::StartImmediate && splice.lead_time_milliseconds != 0 {
                findings.push(warn("a CUE OUT NOW takes effect at once: its pre-roll is not used (SCTE 104 section 9.3.1.1)"));
            }
            if splice.break_duration_tenths == 0 && splice.auto_return {
                findings.push(warn("auto_return is on but the break duration is 0: an injector sets auto_return only with a duration (SCTE 104 section 9.3.1.1), so the break ends only when a CUE IN arrives"));
            }
            if splice.break_duration_tenths == 0 && !splice.auto_return {
                findings.push(warn("no duration and no auto_return: the break ends only when a CUE IN arrives"));
            }
            if let Some(earlier) = self.seen_events.get(&splice.event_identifier) {
                findings.push(warn(format!("event {} was used before (as type {earlier}): an event number should be new for each break", splice.event_identifier)));
            }
            if let Some(open) = &self.open_break {
                findings.push(warn(format!("a cue out while break {} is still open", open.event_identifier)));
            }
            self.forgotten += u64::from(self.seen_events.insert(splice.event_identifier, splice.splice_type, now));
            self.open_break = Some(OpenBreak {
                event_identifier: splice.event_identifier,
                started_at: if kind == SpliceType::StartNormal { reference + splice.lead_time_milliseconds as f64 / 1000.0 } else { now },
                expected_seconds: (splice.break_duration_tenths > 0).then_some(duration_seconds),
                auto_return: splice.auto_return && splice.break_duration_tenths > 0,
                told_overdue: false,
            });
        } else if kind.ends() {
            match self.open_break.take() {
                None => findings.push(warn("a cue in with no cue out before it")),
                Some(open) => {
                    if open.event_identifier != splice.event_identifier {
                        findings.push(warn(format!("the cue in names event {} but the open break is event {}", splice.event_identifier, open.event_identifier)));
                    }
                    if let Some(expected) = open.expected_seconds {
                        // a normal cue in arrives its pre-roll before the splice happens
                        let ended_at = if kind == SpliceType::EndNormal { reference + splice.lead_time_milliseconds as f64 / 1000.0 } else { now };
                        let ran = ended_at - open.started_at;
                        if (ran - expected).abs() > 2.0 && !open.auto_return {
                            findings.push(warn(format!("the break ran {ran:.1} s, its cue out said {expected:.1} s")));
                        }
                    }
                }
            }
        } else {
            match &self.open_break {
                Some(open) if open.event_identifier == splice.event_identifier => self.open_break = None,
                _ if self.seen_events.get(&splice.event_identifier).is_some() => {}
                _ => findings.push(warn(format!("a cancel of event {}, which was never seen", splice.event_identifier))),
            }
        }
        if situation.timestamp != Timestamp::None && kind == SpliceType::StartImmediate {
            findings.push(warn("a timestamp on an immediate splice means nothing: the splice happens on arrival"));
        }
        text
    }

    fn judge_segmentation(&mut self, segmentation: &Segmentation, now: f64, findings: &mut Vec<Finding>) -> String {
        let name = scte104::segmentation_name(segmentation.type_identifier);
        let mut text = if name.is_empty() { format!("SEGMENTATION {:#04X}", segmentation.type_identifier) } else { name.to_string() };
        text.push_str(&format!(" #{}", segmentation.event_identifier));
        if segmentation.duration_seconds > 0 {
            text.push_str(&format!(", {} S", segmentation.duration_seconds));
        }
        if segmentation.cancel {
            text = format!("CANCEL {text}");
            self.open_segments.entries.retain(|(_, event), _| *event != segmentation.event_identifier);
            return text;
        }
        if name.is_empty() {
            findings.push(warn(format!("segmentation_type_id {:#04X} is not in SCTE 35 table 22", segmentation.type_identifier)));
        }
        if segmentation.upid.is_empty() != (segmentation.upid_type == 0) {
            findings.push(fail("upid_type and upid length disagree: type 0 means no UPID (Unique Program Identifier), and any other type needs one"));
        }
        if segmentation.segments_expected != 0 && segmentation.segment_number > segmentation.segments_expected {
            findings.push(fail(format!("segment {} of {}: the number is past the count", segmentation.segment_number, segmentation.segments_expected)));
        }
        if let Some(sub_segments) = segmentation.sub_segments {
            judge_sub_segments(sub_segments, segmentation.type_identifier, findings);
        }
        if let Some(end) = scte104::segmentation_end_of(segmentation.type_identifier) {
            self.forgotten += u64::from(self.open_segments.insert((end, segmentation.event_identifier), (), now));
        } else if segmentation.type_identifier != 0
            && scte104::segmentation_starts(segmentation.type_identifier.wrapping_sub(1))
            && !self.open_segments.remove(&(segmentation.type_identifier, segmentation.event_identifier))
        {
            findings.push(warn(format!("an end (event {}) with no start before it", segmentation.event_identifier)));
        }
        text
    }

    /// Closes a break with auto_return that has run its length and this many seconds more. Why: no cue in is needed for it.
    fn end_auto_return(&mut self, now: f64, grace_seconds: f64) {
        let over = self.open_break.as_ref().is_some_and(|open| open.auto_return && open.expected_seconds.is_some_and(|expected| now - open.started_at >= expected + grace_seconds));
        if over {
            self.open_break = None;
        }
    }

    /// Looks at the clock: a break over its duration with no cue in is a fault, said one time.
    ///
    /// Why: the receiver calls it each second; silence is also a finding.
    pub fn tick(&mut self, now: f64) -> Option<Event> {
        self.seen_events.forget_old(now);
        self.open_segments.forget_old(now);
        self.last_by_number.retain(|_, (_, at)| now - *at <= REPEAT_WINDOW);
        if let Some(unfinished) = self.reassembly.expire(now) {
            return Some(self.unreadable(fail(unfinished.to_string()), Vec::new(), now));
        }
        // a cue in that arrives a little after the end still finds its break
        self.end_auto_return(now, OVERDUE_SECONDS);
        let open = self.open_break.as_mut()?;
        let expected = open.expected_seconds?;
        if !open.told_overdue && !open.auto_return && now - open.started_at > expected + OVERDUE_SECONDS {
            open.told_overdue = true;
            let reason = format!("break {} is {:.0} s past its {expected:.1} s and no cue in came", open.event_identifier, now - open.started_at - expected);
            self.faults += 1;
            return Some(Event::of(now, None, format!("BREAK {} OVERDUE", open.event_identifier), vec![fail(reason)]));
        }
        None
    }
}

/// Judges the sub-segment fields of a segmentation descriptor. Which types have them is as in the text of SCTE 35 2023 that crate wbs-scte35 of the Tap follows.
fn judge_sub_segments(sub_segments: SubSegments, type_identifier: u8, findings: &mut Vec<Finding>) {
    if sub_segments.expected != 0 && sub_segments.number > sub_segments.expected {
        findings.push(fail(format!("sub-segment {} of {}: the number is past the count", sub_segments.number, sub_segments.expected)));
    }
    if !matches!(type_identifier, 0x30 | 0x32 | 0x34 | 0x36 | 0x38 | 0x3A | 0x3C | 0x3E | 0x44 | 0x46) {
        findings.push(warn(format!("sub-segment fields on segmentation type {type_identifier:#04X}: SCTE 35 gives them no meaning there")));
    }
}

/// Judges the pre-roll of a normal splice against the shortest of SCTE 104 (sections 9.3.1.1, 9.3.1.2 and 12.3).
fn check_lead_time(kind: SpliceType, lead_time_milliseconds: u16, findings: &mut Vec<Finding>) {
    if lead_time_milliseconds >= SHORTEST_LEAD_TIME {
        return;
    }
    if lead_time_milliseconds != 0 {
        // the injector makes its SCTE 35 message all the same, and answers "pre-roll too small"
        let finding = warn(format!("pre-roll {lead_time_milliseconds} ms is under {SHORTEST_LEAD_TIME} ms, the shortest of SCTE 104 (section 12.3): a splicer may be too late"));
        findings.push(Finding { result: result::TOO_LATE, ..finding });
    } else if kind == SpliceType::StartNormal {
        findings.push(warn("pre-roll 0 on a normal CUE OUT: an injector makes it an immediate splice (SCTE 104 section 9.3.1.1)"));
    } else {
        findings.push(warn("pre-roll 0 on a normal CUE IN: SCTE 104 section 12.3 asks for a pre-roll"));
    }
}

/// Judges where an operation is in its message (SCTE 104 sections 8.2.3.1 and 8.3.1; the standard does not say which result answers a wrong place,
/// and "invalid message syntax" is our choice).
fn check_place(operation: &Operation, situation: &Situation, findings: &mut Vec<Finding>) {
    if usage(operation.operation_identifier()) != Usage::Supplemental || situation.order.is_some() {
        return;
    }
    if situation.first {
        findings.push(refuse(result::INVALID_MESSAGE_SYNTAX, format!("the message begins with operation {:#06X}, which only changes an order before it: a message begins with an order (SCTE 104 section 8.2.3.1)", operation.operation_identifier())));
    } else {
        findings.push(warn(format!("operation {:#06X} has no splice, time signal or other order before it: it belongs to nothing", operation.operation_identifier())));
    }
}

/// Judges an operation that adds something to the order before it, or a proprietary command. Gives its words for the log.
fn judge_addition(addition: &Addition, situation: &Situation, findings: &mut Vec<Finding>) -> String {
    let wrong = |reason: String| refuse(result::INVALID_MESSAGE_SYNTAX, reason);
    match addition {
        Addition::Descriptor(insert) => {
            if insert.descriptors().is_none() {
                findings.push(wrong(format!("insert_descriptor says {} descriptors, and its {} bytes do not hold that many whole ones", insert.count, insert.images.len())));
            }
            format!("{} DESCRIPTORS", insert.count)
        }
        Addition::Tones(tones) => {
            judge_tones(tones, situation, findings);
            format!("TONES {}", tones.keys.escape_ascii())
        }
        Addition::Availables(identifiers) => {
            if identifiers.is_empty() {
                findings.push(warn("an avail descriptor request with no provider_avail_id asks for nothing"));
            }
            format!("{} AVAIL DESCRIPTORS", identifiers.len())
        }
        Addition::Proprietary(proprietary) => format!("PROPRIETARY COMMAND {:#04X} OF {:#010X}", proprietary.command, proprietary.identifier),
        Addition::Tier(tier) => {
            if *tier > LARGEST_TIER {
                findings.push(wrong(format!("tier {tier:#06X}: the field has 12 bits")));
            }
            format!("TIER {tier}")
        }
        Addition::Time(time) => {
            if time.nanoseconds >= 1_000_000_000 {
                findings.push(wrong(format!("TAI_ns is {}: a second has 1000000000 nanoseconds", time.nanoseconds)));
            }
            let difference = time.coordinated_seconds() - situation.now;
            if difference.abs() > FARTHEST_CLOCK {
                findings.push(warn(format!("the time descriptor is {difference:.1} s from the time here: the sender's clock or its UTC offset is wrong")));
            }
            if situation.order == Some(Order::Other) {
                findings.push(warn("a time descriptor belongs to a splice, a splice_null or a time signal (SCTE 104 section 9.8.10), and the order before it is another"));
            }
            "TIME DESCRIPTOR".into()
        }
    }
}

/// Judges the telephone tones of insert_DTMF_descriptor_request_data (SCTE 104 section 9.8.6).
fn judge_tones(tones: &wbs_anc_wire::scte104::Tones, situation: &Situation, findings: &mut Vec<Finding>) {
    let count = tones.keys.len();
    if !tones.are_keys_of_the_standard() || !(1..=wbs_anc_wire::scte104::Tones::MOST_KEYS).contains(&count) {
        findings.push(refuse(result::INVALID_MESSAGE_SYNTAX, format!("{count} DTMF (dual-tone multi-frequency) keys: one to seven of 0 to 9, *, # and A to D (SCTE 104 section 9.8.6.1; seven fit in SCTE 35)")));
    } else if !tones.are_valid() {
        findings.push(warn("the keys A to D are in SCTE 104 (section 9.8.6.1); the SCTE 35 codec of the Tap carries only 0 to 9, * and #"));
    }
    if let Some(Order::Splice { lead_time_milliseconds }) = situation.order {
        // the two are meant to be the same; the tones have tenths of a second and the splice milliseconds
        if lead_time_milliseconds != 0 && u32::from(tones.lead_time_tenths) * 100 > u32::from(lead_time_milliseconds) {
            findings.push(warn(format!("the tones end {} ms before the splice, and the pre-roll of the splice is only {lead_time_milliseconds} ms (SCTE 104 section 9.8.6: the two are meant to be the same)", u32::from(tones.lead_time_tenths) * 100)));
        }
    }
}

// ─── The generator ───

/// A message that waits to go out: its bytes and how many sends are left.
struct Pending {
    udw: Vec<u8>,
    sends_left: u8,
    due: Instant,
}

/// The sequencer of M5041B.
#[derive(Clone)]
struct Sequencer {
    enable: bool,
    break_seconds: u32,
    every_seconds: u32,
    lead_time_milliseconds: u16,
    /// When the next cue out is sent (None: not running).
    next_cue_out: Option<Instant>,
    /// When the cue in is sent, and the event of the break that is on.
    cue_in_at: Option<(Instant, u32)>,
}

/// The generator's state.
pub(crate) struct Generator {
    enable: bool,
    heartbeat: bool,
    automation_system_index: u8,
    message_number: u8,
    next_event_identifier: u32,
    last_event_identifier: u32,
    pending: VecDeque<Pending>,
    /// The orders of this turn, for the connection to an injector (scte_connection.rs). The loop takes them.
    orders: Vec<(Vec<Operation>, String)>,
    sent: u64,
    error: String,
    log: VecDeque<String>,
    sequencer: Sequencer,
    last_heartbeat: Option<Instant>,
}

pub(crate) fn generator_state() -> &'static Mutex<Generator> {
    static GENERATOR: OnceLock<Mutex<Generator>> = OnceLock::new();
    GENERATOR.get_or_init(|| {
        Mutex::new(Generator {
            enable: false,
            heartbeat: false,
            automation_system_index: 0,
            message_number: 0,
            next_event_identifier: (wbs_common::now_seconds() as u64 % 1_000_000) as u32 * 10,
            last_event_identifier: 0,
            pending: VecDeque::new(),
            orders: Vec::new(),
            sent: 0,
            error: String::new(),
            log: VecDeque::new(),
            sequencer: Sequencer { enable: false, break_seconds: 30, every_seconds: 120, lead_time_milliseconds: 4000, next_cue_out: None, cue_in_at: None },
            last_heartbeat: None,
        })
    })
}

/// Puts the time of day before a line of a log.
pub(crate) fn clock_line(text: &str) -> String {
    format!("{} {text}", crate::tc_of(((wbs_common::now_seconds() % 86_400.0) * FPS as f64) as u64, st2110_40::Rate { numerator: 100, denominator: 1 }))
}

/// Reads the sub-segment fields of POST segment: both or none.
fn sub_segments_of(body: &Map<String, Value>) -> Result<Option<SubSegments>, String> {
    let (number, expected) = (body.get("sub_segment_number"), body.get("sub_segments_expected"));
    if number.is_none() && expected.is_none() {
        return Ok(None);
    }
    let small = |value: Option<&Value>| value.and_then(Value::as_u64).and_then(|number| u8::try_from(number).ok());
    let (Some(number), Some(expected)) = (small(number), small(expected)) else {
        return Err("segment.sub_segment_number and segment.sub_segments_expected: both, each a number 0 to 255".into());
    };
    Ok(Some(SubSegments { number, expected }))
}

impl Generator {
    fn note(&mut self, text: String) {
        self.log.push_front(clock_line(&text));
        self.log.truncate(KEEP);
    }

    /// Queues one message: it goes out REPEATS times, and one time on the connection to an injector if one is open. Why: every order of the generators goes through here.
    ///
    /// The first operation is the order, and the others are what goes beside it: their words are put after the summary. A message that does not fit
    /// in one packet is refused, and nothing is sent.
    fn send(&mut self, operations: Vec<Operation>, mut summary: String) -> Result<(), String> {
        let message = Message { operations, automation_system_index: self.automation_system_index, ..Message::of(self.message_number.wrapping_add(1), Operation::SpliceNull) };
        scte_additions::check_fits(&message)?;
        for words in message.operations.iter().skip(1).filter_map(scte_additions::label) {
            summary.push_str(&format!(" + {words}"));
        }
        self.orders.push((message.operations.clone(), summary.clone()));
        self.message_number = message.message_number;
        let udw = scte104::user_data_words(&message);
        self.pending.push_back(Pending { udw, sends_left: REPEATS, due: Instant::now() });
        self.note(summary);
        Ok(())
    }

    fn new_event(&mut self) -> u32 {
        self.next_event_identifier = self.next_event_identifier.wrapping_add(1);
        self.last_event_identifier = self.next_event_identifier;
        self.next_event_identifier
    }

    fn splice(&mut self, action: &str, duration_seconds: f64, lead_time_milliseconds: u16, auto_return: bool, event: Option<u32>) -> Result<(), String> {
        self.splice_with(action, (duration_seconds, lead_time_milliseconds, auto_return), event, Vec::new())
    }

    /// Sends a splice with the operations that go beside it. `timing`: the length of the break in seconds, the pre-roll in milliseconds, auto_return.
    fn splice_with(&mut self, action: &str, timing: (f64, u16, bool), event: Option<u32>, additions: Vec<Operation>) -> Result<(), String> {
        let (duration_seconds, lead_time_milliseconds, auto_return) = timing;
        let (kind, starts) = match action {
            "cue_out" => (SpliceType::StartNormal, true),
            "cue_out_now" => (SpliceType::StartImmediate, true),
            "cue_in" => (SpliceType::EndNormal, false),
            "cue_in_now" => (SpliceType::EndImmediate, false),
            "cancel" => (SpliceType::Cancel, false),
            other => return Err(format!("splice.action: cue_out, cue_out_now, cue_in, cue_in_now or cancel, not \"{other}\"")),
        };
        let event_identifier = match (starts, event) {
            (_, Some(given)) => given,
            (true, None) => self.new_event(),
            (false, None) => self.last_event_identifier,
        };
        let splice = SpliceInsert {
            splice_type: kind as u8,
            event_identifier,
            unique_program_identifier: 1,
            lead_time_milliseconds: if kind == SpliceType::StartNormal || kind == SpliceType::EndNormal { lead_time_milliseconds } else { 0 },
            break_duration_tenths: if starts { (duration_seconds * 10.0).round().clamp(0.0, 65535.0) as u16 } else { 0 },
            available_number: 0,
            availables_expected: 0,
            auto_return: starts && auto_return,
        };
        let summary = format!("SENT {} #{event_identifier}{}", kind.label(), if starts { format!(", {duration_seconds:.1} S") } else { String::new() });
        self.send([vec![Operation::SpliceInsert(splice)], additions].concat(), summary)
    }

    /// Sends a proprietary command: an order of its own (SCTE 104 section 9.8.8).
    fn proprietary(&mut self, body: &Map<String, Value>) -> Result<(), String> {
        let command = scte_additions::proprietary_of(body)?;
        let summary = format!("SENT {}", scte_additions::label(&command).unwrap_or_default());
        self.send(vec![command], summary)
    }

    fn segment(&mut self, body: &Map<String, Value>) -> Result<(), String> {
        let type_identifier = body.get("type_identifier").and_then(Value::as_u64).and_then(|number| u8::try_from(number).ok()).ok_or("segment.type_identifier: a number 0 to 255 (SCTE 35 table 22, e.g. 48 = 0x30 provider advertisement start)")?;
        let duration_seconds = body.get("duration_seconds").and_then(Value::as_u64).unwrap_or(0).min(65535) as u16;
        let lead_time_milliseconds = body.get("pre_roll_milliseconds").and_then(Value::as_u64).unwrap_or(4000).min(65535) as u16;
        let upid = body.get("upid").and_then(Value::as_str).unwrap_or("").as_bytes().to_vec();
        if upid.len() > LONGEST_UPID {
            return Err(format!("segment.upid: {} bytes, at most {LONGEST_UPID}", upid.len()));
        }
        let cancel = body.get("cancel").and_then(Value::as_bool).unwrap_or(false);
        // read before an event number is taken: a wrong addition sends nothing
        let additions = scte_additions::additions_of(body, lead_time_milliseconds)?;
        let sub_segments = sub_segments_of(body)?;
        let event_identifier = match body.get("event_identifier").and_then(Value::as_u64) {
            Some(given) => given as u32,
            // an end code uses the event of the start that it ends
            None if scte104::segmentation_starts(type_identifier.wrapping_sub(1)) && type_identifier != 0 => self.last_event_identifier,
            None => self.new_event(),
        };
        let segmentation = Segmentation {
            event_identifier,
            cancel,
            duration_seconds,
            upid_type: if upid.is_empty() { 0 } else { 0x0F },
            upid,
            type_identifier,
            segment_number: 1,
            segments_expected: 1,
            duration_extension_frames: 0,
            delivery_not_restricted: true,
            web_delivery_allowed: true,
            no_regional_blackout: true,
            archive_allowed: true,
            device_restrictions: 3,
            sub_segments,
        };
        let name = scte104::segmentation_name(type_identifier);
        let summary = format!("SENT {}{} #{event_identifier}", if cancel { "CANCEL " } else { "" }, if name.is_empty() { format!("SEGMENTATION {type_identifier:#04X}") } else { name.to_string() });
        self.send([vec![Operation::TimeSignal { lead_time_milliseconds }, Operation::Segmentation(segmentation)], additions].concat(), summary)
    }

    /// Runs the sequencer and the heartbeat. Why: the loop calls it each tick.
    fn tick(&mut self, now: Instant) {
        if self.heartbeat && self.last_heartbeat.is_none_or(|sent| now.duration_since(sent) >= Duration::from_secs(1)) {
            self.last_heartbeat = Some(now);
            self.message_number = self.message_number.wrapping_add(1);
            let udw = scte104::user_data_words(&Message { automation_system_index: self.automation_system_index, ..Message::of(self.message_number, Operation::SpliceNull) });
            self.pending.push_back(Pending { udw, sends_left: 1, due: now });
        }
        if !self.sequencer.enable {
            return;
        }
        if let Some((cue_in_at, event)) = self.sequencer.cue_in_at {
            if now >= cue_in_at {
                self.sequencer.cue_in_at = None;
                let _ = self.splice("cue_in_now", 0.0, 0, false, Some(event));
            }
        }
        if self.sequencer.next_cue_out.is_some_and(|at| now >= at) {
            let (break_seconds, every, lead_time) = (self.sequencer.break_seconds, self.sequencer.every_seconds.max(self.sequencer.break_seconds + 5), self.sequencer.lead_time_milliseconds);
            self.sequencer.next_cue_out = Some(now + Duration::from_secs(every as u64));
            if self.splice("cue_out", break_seconds as f64, lead_time, false, None).is_ok() {
                // the cue in goes when the break is over: the pre-roll first, then its length
                self.sequencer.cue_in_at = Some((now + Duration::from_millis(lead_time as u64) + Duration::from_secs(break_seconds as u64), self.last_event_identifier));
            }
        }
    }
}

/// Gives the generator's part of GET /api/scte. Why: the faces draw M5041S, M5041T and M5041B from it.
pub(crate) fn generator_json() -> Value {
    let generator = lock(generator_state());
    let now = Instant::now();
    let (state, seconds_left) = match generator.sequencer.cue_in_at {
        Some((at, _)) => ("IN BREAK", at.saturating_duration_since(now).as_secs_f64()),
        None if generator.sequencer.enable => ("WAITING", generator.sequencer.next_cue_out.map(|at| at.saturating_duration_since(now).as_secs_f64()).unwrap_or(0.0)),
        None => ("OFF", 0.0),
    };
    json!({
        "enable": generator.enable,
        "heartbeat": generator.heartbeat,
        "group": scte_group().to_string(),
        "port": DEFAULT_PORT,
        "sent": generator.sent,
        "error": generator.error,
        "last_event_identifier": generator.last_event_identifier,
        "sequencer": {
            "enable": generator.sequencer.enable,
            "break_seconds": generator.sequencer.break_seconds,
            "every_seconds": generator.sequencer.every_seconds,
            "pre_roll_milliseconds": generator.sequencer.lead_time_milliseconds,
            "state": state,
            "seconds_left": seconds_left,
        },
        "log": generator.log.iter().cloned().collect::<Vec<_>>(),
    })
}

pub(crate) fn generator_post(body: &Map<String, Value>) -> Result<(), String> {
    let mut generator = lock(generator_state());
    if let Some(enable) = body.get("enable").and_then(Value::as_bool) {
        generator.enable = enable;
        if !enable {
            generator.pending.clear();
            generator.orders.clear();
            generator.sequencer.enable = false;
            generator.sequencer.next_cue_out = None;
            generator.sequencer.cue_in_at = None;
        }
    }
    if let Some(heartbeat) = body.get("heartbeat").and_then(Value::as_bool) {
        generator.heartbeat = heartbeat;
        if heartbeat {
            generator.enable = true;
        }
    }
    if let Some(splice) = body.get("splice").and_then(Value::as_object) {
        let action = splice.get("action").and_then(Value::as_str).ok_or("splice.action: cue_out, cue_out_now, cue_in, cue_in_now or cancel")?;
        let duration = splice.get("duration_seconds").and_then(Value::as_f64).unwrap_or(30.0);
        let lead_time = splice.get("pre_roll_milliseconds").and_then(Value::as_u64).unwrap_or(4000).min(65535) as u16;
        let auto_return = splice.get("auto_return").and_then(Value::as_bool).unwrap_or(true);
        let event = splice.get("event_identifier").and_then(Value::as_u64).map(|number| number as u32);
        let additions = scte_additions::additions_of(splice, lead_time)?;
        generator.enable = true;
        generator.splice_with(action, (duration, lead_time, auto_return), event, additions)?;
    }
    if let Some(proprietary) = body.get("proprietary").and_then(Value::as_object) {
        generator.enable = true;
        generator.proprietary(proprietary)?;
    }
    if let Some(segment) = body.get("segment").and_then(Value::as_object) {
        generator.enable = true;
        generator.segment(segment)?;
    }
    if let Some(sequencer) = body.get("sequencer").and_then(Value::as_object) {
        if let Some(seconds) = sequencer.get("break_seconds").and_then(Value::as_u64) {
            generator.sequencer.break_seconds = seconds.clamp(1, 3600) as u32;
        }
        if let Some(seconds) = sequencer.get("every_seconds").and_then(Value::as_u64) {
            generator.sequencer.every_seconds = seconds.clamp(6, 86_400) as u32;
        }
        if let Some(milliseconds) = sequencer.get("pre_roll_milliseconds").and_then(Value::as_u64) {
            generator.sequencer.lead_time_milliseconds = milliseconds.min(65535) as u16;
        }
        if let Some(enable) = sequencer.get("enable").and_then(Value::as_bool) {
            generator.sequencer.enable = enable;
            generator.sequencer.cue_in_at = None;
            generator.sequencer.next_cue_out = enable.then(Instant::now);
            if enable {
                generator.enable = true;
            }
        }
    }
    Ok(())
}

// ─── The receiver ───

pub(crate) struct Receiver {
    enable: bool,
    group: String,
    port: u16,
    packets: u64,
    anc_packets: u64,
    other_anc: BTreeMap<(u8, u8), u64>,
    sequence_gaps: u64,
    last_sequence: Option<u16>,
    judge: Judge,
    events: VecDeque<Event>,
    error: String,
    generation: u64,
}

pub(crate) fn receiver_state() -> &'static Mutex<Receiver> {
    static RECEIVER: OnceLock<Mutex<Receiver>> = OnceLock::new();
    RECEIVER.get_or_init(|| {
        Mutex::new(Receiver {
            enable: false,
            group: scte_group().to_string(),
            port: DEFAULT_PORT,
            packets: 0,
            anc_packets: 0,
            other_anc: BTreeMap::new(),
            sequence_gaps: 0,
            last_sequence: None,
            judge: Judge::default(),
            events: VecDeque::new(),
            error: String::new(),
            generation: 0,
        })
    })
}

/// Gives the receiver's part of GET /api/scte. Why: the M5041R face draws from it.
pub(crate) fn receiver_json() -> Value {
    let receiver = lock(receiver_state());
    let now = wbs_common::now_seconds();
    let break_state = receiver.judge.break_state(now).map(|(event, ran, expected)| json!({"event_identifier": event, "seconds_run": ran.max(0.0), "seconds_expected": expected}));
    json!({
        "enable": receiver.enable,
        "group": receiver.group,
        "port": receiver.port,
        "packets": receiver.packets,
        "anc_packets": receiver.anc_packets,
        "other_anc": receiver.other_anc.iter().map(|((did, sdid), count)| json!({"did": format!("{did:02X}"), "sdid": format!("{sdid:02X}"), "name": st2110_40::name_of(*did, *sdid), "count": count})).collect::<Vec<_>>(),
        "sequence_gaps": receiver.sequence_gaps,
        "messages": receiver.judge.messages,
        "repeats": receiver.judge.repeats,
        "ok": receiver.judge.ok,
        "warnings": receiver.judge.warnings,
        "faults": receiver.judge.faults,
        "forgotten": receiver.judge.forgotten,
        "break": break_state,
        "error": receiver.error,
        "events": receiver.events.iter().map(Event::json).collect::<Vec<_>>(),
    })
}

pub(crate) fn receiver_post(body: &Map<String, Value>) -> Result<(), String> {
    let mut receiver = lock(receiver_state());
    if let Some(group) = body.get("group").and_then(Value::as_str) {
        let parsed: Ipv4Addr = group.trim().parse().map_err(|_| "rx.group: an IPv4 address".to_string())?;
        receiver.group = parsed.to_string();
        receiver.generation += 1;
    }
    if let Some(port) = body.get("port").and_then(Value::as_u64) {
        receiver.port = u16::try_from(port).ok().filter(|candidate| *candidate > 0).ok_or("rx.port: 1 to 65535")?;
        receiver.generation += 1;
    }
    if let Some(enable) = body.get("enable").and_then(Value::as_bool) {
        receiver.enable = enable;
        receiver.generation += 1;
    }
    if body.get("clear").and_then(Value::as_bool) == Some(true) {
        receiver.judge.clear();
        receiver.events.clear();
        receiver.packets = 0;
        receiver.anc_packets = 0;
        receiver.other_anc.clear();
        receiver.sequence_gaps = 0;
        receiver.last_sequence = None;
    }
    Ok(())
}

impl Receiver {
    fn keep(&mut self, event: Event) {
        self.events.push_front(event);
        self.events.truncate(KEEP);
    }

    /// Takes one datagram. Why: the loop calls it for each.
    fn take(&mut self, datagram: &[u8], now: f64) {
        let Some((_, payload_type, sequence, _, _, body)) = st2110_40::parse_rtp(datagram) else { return };
        if payload_type != PAYLOAD_TYPE {
            return;
        }
        self.packets += 1;
        if let Some(last) = self.last_sequence {
            if sequence != last.wrapping_add(1) {
                self.sequence_gaps += 1;
            }
        }
        self.last_sequence = Some(sequence);
        let Some(payload) = st2110_40::parse_payload(body) else { return };
        for decoded in payload.packets {
            self.anc_packets += 1;
            let packet = &decoded.packet;
            if packet.did == scte104::DID && packet.sdid == scte104::SDID {
                let clean = decoded.checksum_ok && decoded.parity_errors == 0;
                if let Some(event) = self.judge.hear(&packet.udw, clean, now) {
                    self.keep(event);
                }
            } else {
                if let Some(timecode) = st2110_40::atc_read(&packet.udw).filter(|_| (packet.did, packet.sdid) == (st2110_40::ATC_DID, st2110_40::ATC_SDID)) {
                    self.judge.hear_timecode(&timecode, now);
                }
                *self.other_anc.entry((packet.did, packet.sdid)).or_insert(0) += 1;
            }
        }
    }
}

// ─── The loop, the SDP (Session Description Protocol) and the device ───

/// Gives the generator's SDP (ST 2110-40, DID_SDID={0x41,0x07}). Why: Discovery announces it, so that a splicer or this receiver finds the stream.
fn scte_sdp() -> String {
    let host = wbs_net::host_ip_version_4();
    let group = scte_group();
    let session_id = wbs_sdp::fnv(&format!("scte{group}{DEFAULT_PORT}"));
    let reference_clock = wbs_net::reference_clock(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {session_id} 1 IN IP4 {host}\r\ns=SCTE TRIGGERS\r\ni=Ward-Beck M5041 SCTE 104 triggers as ST 2110-40 ancillary data (DID 41 / SDID 07)\r\n\
         c=IN IP4 {group}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {DEFAULT_PORT} RTP/AVP {PAYLOAD_TYPE}\r\nc=IN IP4 {group}/32\r\n\
         a=source-filter: incl IN IP4 {group} {host}\r\na=rtpmap:{PAYLOAD_TYPE} smpte291/90000\r\na=fmtp:{PAYLOAD_TYPE} DID_SDID={{0x41,0x07}};exactframerate=25\r\n\
         a=ts-refclk:{reference_clock}\r\na=mediaclk:direct=0\r\n",
    )
}

/// Makes the announcement current (none while the generator is off or the install profile allows no transmitter).
pub(crate) fn announce() {
    let on = lock(generator_state()).enable;
    let outputs = if on && wbs_common::profile::refuse_transmit().is_none() {
        vec![json!({"id": "scte-m5041", "name": "SCTE TRIGGERS", "from": "", "src": "M5041", "sdp": scte_sdp(), "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned(OWNER, outputs);
}

/// Sends what is due and reads what comes: one thread for the generator and the receiver.
pub(crate) fn scte_loop() {
    let mut out: Option<UdpSocket> = None;
    let mut input: Option<UdpSocket> = None;
    let mut joined = u64::MAX;
    let mut buffer = vec![0u8; 9000];
    let (mut rtp_sequence, ssrc) = (0u16, wbs_sdp::fnv(&format!("m5041-{}", wbs_net::host_ip_version_4())));
    let mut last_stream = Instant::now();
    let mut last_second = Instant::now();
    loop {
        let now = Instant::now();
        // the receiver
        let (listen, generation, group, port) = {
            let receiver = lock(receiver_state());
            (receiver.enable, receiver.generation, receiver.group.clone(), receiver.port)
        };
        if !listen {
            input = None;
            joined = u64::MAX;
        } else if joined != generation {
            joined = generation;
            input = None;
            match group.parse::<Ipv4Addr>().map_err(|error| error.to_string()).and_then(|address| receiver::in_socket(address, port).map_err(|error| error.to_string())) {
                Ok(socket) => {
                    let _ = socket.set_nonblocking(true);
                    input = Some(socket);
                    lock(receiver_state()).error.clear();
                }
                Err(error) => lock(receiver_state()).error = format!("join {group}:{port}: {error}"),
            }
        }
        if let Some(socket) = input.as_ref() {
            while let Ok((count, _)) = socket.recv_from(&mut buffer) {
                lock(receiver_state()).take(&buffer[..count], wbs_common::now_seconds());
            }
        }
        if last_second.elapsed() >= Duration::from_secs(1) {
            last_second = Instant::now();
            let mut receiver = lock(receiver_state());
            if let Some(event) = receiver.judge.tick(wbs_common::now_seconds()) {
                receiver.keep(event);
            }
        }
        // the generator
        let (on, due, orders): (bool, Vec<Vec<u8>>, Vec<_>) = {
            let mut generator = lock(generator_state());
            if generator.enable {
                generator.tick(now);
            }
            let mut due = Vec::new();
            if generator.enable {
                for pending in generator.pending.iter_mut() {
                    if pending.sends_left > 0 && now >= pending.due {
                        pending.sends_left -= 1;
                        pending.due = now + REPEAT_PAUSE;
                        due.push(pending.udw.clone());
                    }
                }
                generator.pending.retain(|pending| pending.sends_left > 0);
            }
            (generator.enable, due, std::mem::take(&mut generator.orders))
        };
        for (operations, summary) in &orders {
            scte_connection::offer(operations, summary);
        }
        if !on || wbs_common::profile::refuse_transmit().is_some() {
            out = None;
        } else if !due.is_empty() || last_stream.elapsed() >= Duration::from_millis(40) {
            last_stream = Instant::now();
            if out.is_none() {
                out = wbs_anc_wire::out_socket().map_err(|error| lock(generator_state()).error = format!("socket: {error}")).ok();
            }
            if let Some(socket) = out.as_ref() {
                let packets: Vec<AncPacket> = due.into_iter().map(|udw| AncPacket { colour_difference: false, line: LINE, horizontal_offset: 0, stream: None, did: scte104::DID, sdid: scte104::SDID, udw }).collect();
                let timestamp = ((wbs_common::current_tai_nanoseconds() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
                let mut datagram = st2110_40::rtp_header(true, PAYLOAD_TYPE, rtp_sequence, timestamp, ssrc).to_vec();
                datagram.extend_from_slice(&st2110_40::payload(0, 0, &packets));
                rtp_sequence = rtp_sequence.wrapping_add(1);
                let result = socket.send_to(&datagram, SocketAddrV4::new(scte_group(), DEFAULT_PORT));
                let mut generator = lock(generator_state());
                match result {
                    Ok(_) => {
                        generator.sent += packets.len() as u64;
                        generator.error.clear();
                    }
                    Err(error) => generator.error = format!("send to {}:{DEFAULT_PORT}: {error}", scte_group()),
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The generator and the receiver as devices of the plugin. Why: GET /api/plugins, Discovery and the SDP paths show them.
pub(crate) fn devices() -> Vec<wbs_plugin::Device> {
    let generator = lock(generator_state());
    let receiver = lock(receiver_state());
    vec![
        wbs_plugin::Device {
            id: "scte-gen".into(),
            label: "M5041".into(),
            kind: "scte-generator".into(),
            on: generator.enable,
            reads: Vec::new(),
            writes: Vec::new(),
            endpoints: vec!["/api/scte#gen".into()],
            extra: json!({"group": scte_group().to_string(), "port": DEFAULT_PORT, "group_port": format!("{}:{DEFAULT_PORT}", scte_group())}),
        },
        wbs_plugin::Device {
            id: "scte-rx".into(),
            label: "M5041R".into(),
            kind: "scte-receiver".into(),
            on: receiver.enable,
            reads: if receiver.enable { vec![format!("{}:{}", receiver.group, receiver.port)] } else { Vec::new() },
            writes: Vec::new(),
            endpoints: vec!["/api/scte#rx".into()],
            extra: json!({"group": receiver.group, "port": receiver.port}),
        },
    ]
}

/// Gives the reply of GET /api/scte. Why: the faces poll it, and each POST answers with it.
pub fn status() -> Value {
    json!({"generator": generator_json(), "receiver": receiver_json(), "listener": scte_listener::listener_json(), "connection": scte_connection::connection_json()})
}

/// Tells if this POST /api/scte body sends something (an order, the sequencer, the heartbeat, the generator on, or a connection to an injector).
/// Why: the plugin refuses it while the install profile allows no transmitter.
pub fn would_start(body: &Map<String, Value>) -> bool {
    if body.get("connection").and_then(|connection| connection.get("connect")).and_then(Value::as_bool) == Some(true) {
        return true;
    }
    let Some(generator) = body.get("generator").and_then(Value::as_object) else { return false };
    generator.get("enable").and_then(Value::as_bool) == Some(true)
        || generator.get("heartbeat").and_then(Value::as_bool) == Some(true)
        || generator.contains_key("splice")
        || generator.contains_key("segment")
        || generator.contains_key("proprietary")
        || generator.get("sequencer").and_then(|sequencer| sequencer.get("enable")).and_then(Value::as_bool) == Some(true)
}

/// Applies POST /api/scte and gives the new status.
pub fn post(body: &Map<String, Value>) -> Result<Value, String> {
    if let Some(connection) = body.get("connection").and_then(Value::as_object) {
        scte_connection::connection_post(connection)?;
    }
    if let Some(generator) = body.get("generator").and_then(Value::as_object) {
        generator_post(generator)?;
        announce();
    }
    if let Some(receiver) = body.get("receiver").and_then(Value::as_object) {
        receiver_post(receiver)?;
    }
    if let Some(listener) = body.get("listener").and_then(Value::as_object) {
        scte_listener::listener_post(listener)?;
    }
    Ok(status())
}

#[cfg(test)]
#[path = "scte_tests.rs"]
mod tests;
