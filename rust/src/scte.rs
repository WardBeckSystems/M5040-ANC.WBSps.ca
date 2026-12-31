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
//! - GET  /api/scte: `{generator: {...}, receiver: {...}}`
//! - POST /api/scte: `{generator: {enable, heartbeat, splice: {action, duration_seconds, lead_time_milliseconds, auto_return, event_identifier},
//!   segment: {type_identifier, duration_seconds, lead_time_milliseconds, upid, cancel, event_identifier},
//!   sequencer: {enable, break_seconds, every_seconds, lead_time_milliseconds}}}` | `{receiver: {enable, group, port, clear}}`

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, AncPacket};
use crate::{lock, receiver, DEFAULT_PORT, FPS, PAYLOAD_TYPE};
use wbs_anc_wire::scte104::{self, Message, Operation, Segmentation, SpliceInsert, SpliceType, Timestamp};

/// The Discovery owner name of the generator's announcement. Why: Discovery replaces the announcements of one owner as a set.
const OWNER: &str = "scte";
/// How many times each message goes out, and the pause between them.
const REPEATS: u8 = 3;
const REPEAT_PAUSE: Duration = Duration::from_millis(20);
/// The ANC line of the SCTE 104 packets (the chat room is on 12).
const LINE: u16 = 13;
/// How many log lines each side keeps.
const KEEP: usize = 60;
/// How long a repeat of a message counts as the same message, in seconds.
const REPEAT_WINDOW: f64 = 2.0;
/// How far past its duration a break may run before the judge says it is over, in seconds.
const OVERDUE_SECONDS: f64 = 5.0;
/// The shortest pre-roll of a normal splice that a splicer can act on, in milliseconds (SCTE 104 recommends 4000 to 8000).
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
}

fn fail(reason: impl Into<String>) -> Finding {
    Finding { verdict: Verdict::Fail, reason: reason.into() }
}

fn warn(reason: impl Into<String>) -> Finding {
    Finding { verdict: Verdict::Warn, reason: reason.into() }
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
}

/// The judge of SCTE 104 messages: it remembers breaks, events and message numbers and says what each new message means.
///
/// Why: the receiver and the tests use the same rules; the judge holds no socket and no clock (the caller gives the time).
#[derive(Default)]
pub struct Judge {
    open_break: Option<OpenBreak>,
    /// The segmentations that began and did not end: the end code → (event identifier, when).
    open_segments: BTreeMap<(u8, u32), f64>,
    /// Event identifiers of splice_inserts that were seen, with the type of the first.
    seen_events: BTreeMap<u32, u8>,
    /// The last message of each message number: its bytes and when (for the repeats).
    last_by_number: BTreeMap<u8, (Vec<u8>, f64)>,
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

    fn count(&mut self, verdict: Verdict) {
        match verdict {
            Verdict::Ok => self.ok += 1,
            Verdict::Warn => self.warnings += 1,
            Verdict::Fail => self.faults += 1,
        }
    }

    /// Judges the user data words of one SCTE 104 packet. Gives None for a repeat of a message that was just judged.
    ///
    /// `anc_clean`: the packet's parity and checksum were right. `now`: seconds (any steady clock).
    pub fn hear(&mut self, udw: &[u8], anc_clean: bool, now: f64) -> Option<Event> {
        let mut findings: Vec<Finding> = Vec::new();
        if !anc_clean {
            findings.push(fail("ST 291 parity or checksum is wrong: the packet was damaged on the way"));
        }
        let decoded = scte104::read_user_data_words(udw);
        let (message, size) = match decoded {
            Ok(pair) => pair,
            Err(error) => {
                self.messages += 1;
                findings.push(fail(format!("not a readable message: {error}")));
                self.count(Verdict::Fail);
                return Some(Event { at: now, message_number: None, summary: "UNREADABLE MESSAGE".into(), verdict: Verdict::Fail, reasons: findings.into_iter().map(|finding| finding.reason).collect() });
            }
        };
        // A repeat: the same number and the same bytes inside the window.
        if let Some((bytes, at)) = self.last_by_number.get(&message.message_number) {
            if now - at <= REPEAT_WINDOW {
                if bytes == udw {
                    self.repeats += 1;
                    return None;
                }
                findings.push(fail(format!("message number {} is used again with other content inside {REPEAT_WINDOW} s: a receiver would drop it as a repeat", message.message_number)));
            }
        }
        self.last_by_number.insert(message.message_number, (udw.to_vec(), now));
        self.messages += 1;
        let message_bytes = udw.len() - 1; // the first word is the payload descriptor
        if size as usize != message_bytes {
            findings.push(fail(format!("message_size says {size} bytes, the packet has {message_bytes}")));
        }
        if message.protocol_version != 0 {
            findings.push(fail(format!("protocol_version is {}: SCTE 104 defines 0", message.protocol_version)));
        }
        if message.operations.is_empty() {
            findings.push(warn("the message has no operations: it asks for nothing"));
        }
        let mut summaries: Vec<String> = Vec::new();
        let has_segmentation = message.operations.iter().any(|operation| matches!(operation, Operation::Segmentation(_)));
        for operation in &message.operations {
            summaries.push(self.judge_operation(operation, &message, has_segmentation, now, &mut findings));
        }
        let verdict = findings.iter().map(|finding| finding.verdict).max().unwrap_or(Verdict::Ok);
        self.count(verdict);
        Some(Event { at: now, message_number: Some(message.message_number), summary: summaries.join(" + "), verdict, reasons: findings.into_iter().map(|finding| finding.reason).collect() })
    }

    fn judge_operation(&mut self, operation: &Operation, message: &Message, has_segmentation: bool, now: f64, findings: &mut Vec<Finding>) -> String {
        match operation {
            Operation::SpliceNull => "SPLICE NULL (HEARTBEAT)".into(),
            Operation::TimeSignal { lead_time_milliseconds } => {
                if !has_segmentation {
                    findings.push(warn("a time_signal with no segmentation descriptor beside it marks no event (SCTE 35)"));
                }
                if *lead_time_milliseconds < SHORTEST_LEAD_TIME && *lead_time_milliseconds != 0 {
                    findings.push(warn(format!("pre-roll {lead_time_milliseconds} ms is under {SHORTEST_LEAD_TIME} ms: a splicer may be too late")));
                }
                format!("TIME SIGNAL, PRE-ROLL {lead_time_milliseconds} MS")
            }
            Operation::Unknown { operation_identifier, data } => {
                findings.push(warn(format!("operation {operation_identifier:#06X} ({} data bytes) is not one that this receiver knows, or its length is wrong", data.len())));
                format!("OPERATION {operation_identifier:#06X}")
            }
            Operation::SpliceInsert(splice) => self.judge_splice(splice, message, now, findings),
            Operation::Segmentation(segmentation) => self.judge_segmentation(segmentation, now, findings),
        }
    }

    fn judge_splice(&mut self, splice: &SpliceInsert, message: &Message, now: f64, findings: &mut Vec<Finding>) -> String {
        let Some(kind) = SpliceType::of(splice.splice_type) else {
            findings.push(fail(format!("splice_insert_type {} does not exist (1 to 5)", splice.splice_type)));
            return format!("SPLICE TYPE {}", splice.splice_type);
        };
        let duration_seconds = splice.break_duration_tenths as f64 / 10.0;
        let mut text = format!("{} #{}", kind.label(), splice.event_identifier);
        if kind.starts() {
            // a break with auto_return that has run its length is over: the splicer is back in the programme
            self.end_auto_return(now, 0.0);
            text.push_str(&format!(", {duration_seconds:.1} S{}", if splice.auto_return { ", AUTO RETURN" } else { "" }));
            if kind == SpliceType::StartNormal && splice.lead_time_milliseconds < SHORTEST_LEAD_TIME {
                findings.push(warn(format!("pre-roll {} ms is under {SHORTEST_LEAD_TIME} ms: a splicer needs 4 to 8 seconds to act on a normal splice", splice.lead_time_milliseconds)));
            }
            if kind == SpliceType::StartImmediate && splice.lead_time_milliseconds != 0 {
                findings.push(warn("a CUE OUT NOW takes effect at once: its pre-roll should be 0"));
            }
            if splice.break_duration_tenths == 0 && splice.auto_return {
                findings.push(fail("auto_return is on but the break duration is 0: the splicer would return at once"));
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
            self.seen_events.insert(splice.event_identifier, splice.splice_type);
            self.open_break = Some(OpenBreak {
                event_identifier: splice.event_identifier,
                started_at: now + if kind == SpliceType::StartNormal { splice.lead_time_milliseconds as f64 / 1000.0 } else { 0.0 },
                expected_seconds: (splice.break_duration_tenths > 0).then_some(duration_seconds),
                auto_return: splice.auto_return,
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
                        let ran = now + if kind == SpliceType::EndNormal { splice.lead_time_milliseconds as f64 / 1000.0 } else { 0.0 } - open.started_at;
                        if (ran - expected).abs() > 2.0 && !open.auto_return {
                            findings.push(warn(format!("the break ran {ran:.1} s, its cue out said {expected:.1} s")));
                        }
                    }
                }
            }
        } else {
            match &self.open_break {
                Some(open) if open.event_identifier == splice.event_identifier => self.open_break = None,
                _ if self.seen_events.contains_key(&splice.event_identifier) => {}
                _ => findings.push(warn(format!("a cancel of event {}, which was never seen", splice.event_identifier))),
            }
        }
        if message.timestamp != Timestamp::None && kind == SpliceType::StartImmediate {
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
            self.open_segments.retain(|(_, event), _| *event != segmentation.event_identifier);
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
        if let Some(end) = scte104::segmentation_end_of(segmentation.type_identifier) {
            self.open_segments.insert((end, segmentation.event_identifier), now);
        } else if segmentation.type_identifier != 0
            && scte104::segmentation_starts(segmentation.type_identifier.wrapping_sub(1))
            && self.open_segments.remove(&(segmentation.type_identifier, segmentation.event_identifier)).is_none()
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
        // a cue in that arrives a little after the end still finds its break
        self.end_auto_return(now, OVERDUE_SECONDS);
        let open = self.open_break.as_mut()?;
        let expected = open.expected_seconds?;
        if !open.told_overdue && !open.auto_return && now - open.started_at > expected + OVERDUE_SECONDS {
            open.told_overdue = true;
            let reason = format!("break {} is {:.0} s past its {expected:.1} s and no cue in came", open.event_identifier, now - open.started_at - expected);
            self.faults += 1;
            return Some(Event { at: now, message_number: None, summary: format!("BREAK {} OVERDUE", open.event_identifier), verdict: Verdict::Fail, reasons: vec![reason] });
        }
        None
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
            sent: 0,
            error: String::new(),
            log: VecDeque::new(),
            sequencer: Sequencer { enable: false, break_seconds: 30, every_seconds: 120, lead_time_milliseconds: 4000, next_cue_out: None, cue_in_at: None },
            last_heartbeat: None,
        })
    })
}

impl Generator {
    fn note(&mut self, text: String) {
        self.log.push_front(format!("{} {text}", crate::tc_of(((wbs_common::now_seconds() % 86_400.0) * FPS as f64) as u64, st2110_40::Rate { numerator: 100, denominator: 1 })));
        self.log.truncate(KEEP);
    }

    /// Queues one message: it goes out REPEATS times. Why: every order of the generators goes through here.
    fn send(&mut self, operations: Vec<Operation>, summary: String) {
        self.message_number = self.message_number.wrapping_add(1);
        let message = Message { operations, automation_system_index: self.automation_system_index, ..Message::of(self.message_number, Operation::SpliceNull) };
        let udw = scte104::user_data_words(&message);
        self.pending.push_back(Pending { udw, sends_left: REPEATS, due: Instant::now() });
        self.note(summary);
    }

    fn new_event(&mut self) -> u32 {
        self.next_event_identifier = self.next_event_identifier.wrapping_add(1);
        self.last_event_identifier = self.next_event_identifier;
        self.next_event_identifier
    }

    fn splice(&mut self, action: &str, duration_seconds: f64, lead_time_milliseconds: u16, auto_return: bool, event: Option<u32>) -> Result<(), String> {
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
        self.send(vec![Operation::SpliceInsert(splice)], summary);
        Ok(())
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
        };
        let name = scte104::segmentation_name(type_identifier);
        let summary = format!("SENT {}{} #{event_identifier}", if cancel { "CANCEL " } else { "" }, if name.is_empty() { format!("SEGMENTATION {type_identifier:#04X}") } else { name.to_string() });
        self.send(vec![Operation::TimeSignal { lead_time_milliseconds }, Operation::Segmentation(segmentation)], summary);
        Ok(())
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
        generator.enable = true;
        generator.splice(action, duration, lead_time, auto_return, event)?;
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
        "break": break_state,
        "error": receiver.error,
        "events": receiver.events.iter().map(|event| json!({
            "at": event.at, "message_number": event.message_number, "summary": event.summary, "verdict": event.verdict.word(), "reasons": event.reasons,
        })).collect::<Vec<_>>(),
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
        let (on, due): (bool, Vec<Vec<u8>>) = {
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
            (generator.enable, due)
        };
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
    json!({"generator": generator_json(), "receiver": receiver_json()})
}

/// Tells if this POST /api/scte body sends something (an order, the sequencer, the heartbeat, or the generator on).
/// Why: the plugin refuses it while the install profile allows no transmitter.
pub fn would_start(body: &Map<String, Value>) -> bool {
    let Some(generator) = body.get("generator").and_then(Value::as_object) else { return false };
    generator.get("enable").and_then(Value::as_bool) == Some(true)
        || generator.get("heartbeat").and_then(Value::as_bool) == Some(true)
        || generator.contains_key("splice")
        || generator.contains_key("segment")
        || generator.get("sequencer").and_then(|sequencer| sequencer.get("enable")).and_then(Value::as_bool) == Some(true)
}

/// Applies POST /api/scte and gives the new status.
pub fn post(body: &Map<String, Value>) -> Result<Value, String> {
    if let Some(generator) = body.get("generator").and_then(Value::as_object) {
        generator_post(generator)?;
        announce();
    }
    if let Some(receiver) = body.get("receiver").and_then(Value::as_object) {
        receiver_post(receiver)?;
    }
    Ok(status())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(message: &Message) -> Vec<u8> {
        scte104::user_data_words(message)
    }

    fn cue(splice_type: SpliceType, event: u32, lead_time: u16, tenths: u16, auto_return: bool) -> Message {
        Message::of(
            (event % 250) as u8,
            Operation::SpliceInsert(SpliceInsert { splice_type: splice_type as u8, event_identifier: event, unique_program_identifier: 1, lead_time_milliseconds: lead_time, break_duration_tenths: tenths, available_number: 0, availables_expected: 0, auto_return }),
        )
    }

    #[test]
    fn a_good_break_is_ok_from_cue_out_to_cue_in() {
        let mut judge = Judge::default();
        let out = judge.hear(&bytes(&cue(SpliceType::StartNormal, 1, 4000, 300, false)), true, 100.0).unwrap();
        assert_eq!((out.verdict, out.summary.as_str()), (Verdict::Ok, "CUE OUT #1, 30.0 S"));
        assert!(judge.break_state(110.0).is_some());
        let back = judge.hear(&bytes(&cue(SpliceType::EndNormal, 1, 4000, 0, false)), true, 130.0).unwrap();
        assert_eq!(back.verdict, Verdict::Ok);
        assert!(judge.break_state(135.0).is_none());
        assert_eq!((judge.messages, judge.ok, judge.warnings, judge.faults), (2, 2, 0, 0));
    }

    #[test]
    fn a_repeat_counts_once_and_a_reused_number_with_other_content_fails() {
        let mut judge = Judge::default();
        let message = bytes(&cue(SpliceType::StartNormal, 1, 4000, 300, false));
        assert!(judge.hear(&message, true, 1.0).is_some());
        assert!(judge.hear(&message, true, 1.02).is_none());
        assert!(judge.hear(&message, true, 1.04).is_none());
        assert_eq!((judge.messages, judge.repeats), (1, 2));
        let other = bytes(&Message { message_number: 1, ..cue(SpliceType::StartNormal, 2, 4000, 300, false) });
        let event = judge.hear(&other, true, 1.5).unwrap();
        assert_eq!(event.verdict, Verdict::Fail);
        assert!(event.reasons.iter().any(|reason| reason.contains("message number 1")));
    }

    #[test]
    fn the_judge_tells_what_is_wrong() {
        let mut judge = Judge::default();
        let short = judge.hear(&bytes(&cue(SpliceType::StartNormal, 5, 1000, 300, false)), true, 1.0).unwrap();
        assert!(short.reasons.iter().any(|reason| reason.contains("pre-roll 1000 ms")));
        let again = judge.hear(&bytes(&cue(SpliceType::StartNormal, 5, 4000, 300, false)), true, 10.0).unwrap();
        assert!(again.reasons.iter().any(|reason| reason.contains("was used before")));
        assert!(again.reasons.iter().any(|reason| reason.contains("still open")));
        let mut other = Judge::default();
        let lonely = other.hear(&bytes(&cue(SpliceType::EndNormal, 9, 4000, 0, false)), true, 1.0).unwrap();
        assert_eq!(lonely.verdict, Verdict::Warn);
        let zero = other.hear(&bytes(&cue(SpliceType::StartNormal, 10, 4000, 0, true)), true, 2.0).unwrap();
        assert_eq!(zero.verdict, Verdict::Fail);
        let damaged = other.hear(&bytes(&cue(SpliceType::StartNormal, 11, 4000, 300, false)), false, 3.0).unwrap();
        assert_eq!(damaged.verdict, Verdict::Fail);
        let nonsense = other.hear(&[1, 2, 3], true, 4.0).unwrap();
        assert_eq!(nonsense.summary, "UNREADABLE MESSAGE");
    }

    #[test]
    fn a_break_past_its_duration_is_a_fault_one_time() {
        let mut judge = Judge::default();
        judge.hear(&bytes(&cue(SpliceType::StartNormal, 7, 4000, 100, false)), true, 0.0).unwrap();
        assert!(judge.tick(10.0).is_none(), "4 s pre-roll + 10 s break: not yet over");
        let late = judge.tick(25.0).expect("over its duration");
        assert_eq!(late.verdict, Verdict::Fail);
        assert!(judge.tick(26.0).is_none(), "said once");
    }

    #[test]
    fn an_auto_return_break_ends_by_itself() {
        let mut judge = Judge::default();
        judge.hear(&bytes(&cue(SpliceType::StartNormal, 1, 4000, 100, true)), true, 0.0).unwrap();
        let next = judge.hear(&bytes(&cue(SpliceType::StartNormal, 2, 4000, 100, true)), true, 15.0).unwrap();
        assert_eq!(next.verdict, Verdict::Ok, "{:?}", next.reasons);
        assert!(judge.tick(30.0).is_none());
        assert!(judge.break_state(40.0).is_some(), "4 s pre-roll + 10 s break + 5 s of grace from 15 s: still open at 30 s");
        assert!(judge.tick(34.0).is_none());
        assert!(judge.break_state(34.0).is_none());
    }

    #[test]
    fn a_upid_too_long_for_one_packet_is_refused() {
        let mut generator = generator_state_for_test();
        let body = |length: usize| serde_json::from_str::<Map<String, Value>>(&format!(r#"{{"type_identifier": 48, "upid": "{}"}}"#, "A".repeat(length))).unwrap();
        assert!(generator.segment(&body(LONGEST_UPID + 1)).is_err());
        generator.segment(&body(LONGEST_UPID)).unwrap();
        assert!(generator.pending[0].udw.len() <= 255);
    }

    #[test]
    fn a_time_signal_needs_its_descriptor_and_an_end_needs_its_start() {
        let mut judge = Judge::default();
        let bare = judge.hear(&bytes(&Message::of(1, Operation::TimeSignal { lead_time_milliseconds: 5000 })), true, 1.0).unwrap();
        assert_eq!(bare.verdict, Verdict::Warn);
        let descriptor = |type_identifier: u8, event: u32| Segmentation {
            event_identifier: event, cancel: false, duration_seconds: 30, upid_type: 0, upid: Vec::new(), type_identifier, segment_number: 1, segments_expected: 1, duration_extension_frames: 0,
            delivery_not_restricted: true, web_delivery_allowed: true, no_regional_blackout: true, archive_allowed: true, device_restrictions: 3,
        };
        let message = |number: u8, type_identifier: u8, event: u32| Message { message_number: number, operations: vec![Operation::TimeSignal { lead_time_milliseconds: 5000 }, Operation::Segmentation(descriptor(type_identifier, event))], ..Message::of(number, Operation::SpliceNull) };
        let start = judge.hear(&bytes(&message(2, 0x30, 70)), true, 5.0).unwrap();
        assert_eq!((start.verdict, start.summary.as_str()), (Verdict::Ok, "TIME SIGNAL, PRE-ROLL 5000 MS + PROVIDER ADVERTISEMENT START #70, 30 S"));
        assert_eq!(judge.hear(&bytes(&message(3, 0x31, 70)), true, 40.0).unwrap().verdict, Verdict::Ok);
        assert_eq!(judge.hear(&bytes(&message(4, 0x31, 71)), true, 50.0).unwrap().verdict, Verdict::Warn);
    }

    #[test]
    fn the_generator_makes_orders_that_the_judge_accepts() {
        let mut generator = generator_state_for_test();
        generator.splice("cue_out", 30.0, 4000, false, None).unwrap();
        let out_event = generator.last_event_identifier;
        generator.splice("cue_in", 0.0, 4000, false, None).unwrap();
        generator.segment(&serde_json::from_str::<Map<String, Value>>(r#"{"type_identifier": 48, "duration_seconds": 30}"#).unwrap()).unwrap();
        generator.segment(&serde_json::from_str::<Map<String, Value>>(r#"{"type_identifier": 49}"#).unwrap()).unwrap();
        assert!(generator.splice("explode", 1.0, 0, false, None).is_err());
        let mut judge = Judge::default();
        let mut now = -30.0;
        let sent: Vec<Vec<u8>> = generator.pending.iter().map(|pending| pending.udw.clone()).collect();
        assert_eq!(sent.len(), 4);
        for udw in &sent {
            now += 30.0;
            let event = judge.hear(udw, true, now).expect("a new number each");
            assert_eq!(event.verdict, Verdict::Ok, "{}: {:?}", event.summary, event.reasons);
        }
        assert!(judge.break_state(now).is_none(), "the cue in names event {out_event}");
    }

    /// Gives a generator that is not the process-wide one. Why: a test must not share state with another.
    fn generator_state_for_test() -> Generator {
        Generator {
            enable: true, heartbeat: false, automation_system_index: 0, message_number: 0, next_event_identifier: 100, last_event_identifier: 0, pending: VecDeque::new(), sent: 0,
            error: String::new(), log: VecDeque::new(),
            sequencer: Sequencer { enable: false, break_seconds: 30, every_seconds: 120, lead_time_milliseconds: 4000, next_cue_out: None, cue_in_at: None },
            last_heartbeat: None,
        }
    }

    #[test]
    fn the_sequencer_cues_out_and_back_in() {
        let mut generator = generator_state_for_test();
        generator.sequencer = Sequencer { enable: true, break_seconds: 10, every_seconds: 60, lead_time_milliseconds: 4000, next_cue_out: Some(Instant::now()), cue_in_at: None };
        generator.tick(Instant::now());
        assert_eq!(generator.pending.len(), 1, "the cue out");
        assert!(generator.sequencer.cue_in_at.is_some());
        let at = generator.sequencer.cue_in_at.unwrap().0;
        generator.tick(at + Duration::from_millis(1));
        assert_eq!(generator.pending.len(), 2, "the cue in");
        assert!(generator.sequencer.cue_in_at.is_none());
    }
}
