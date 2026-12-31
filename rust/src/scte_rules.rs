// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The rules of the judge of the SCTE (Society of Cable Telecommunications Engineers) bucket that need no memory of earlier messages (the
//! sub-segment fields, the pre-roll, the place of an operation in its message, the operations beside an order, the tones), and the judge's
//! memory: a limited number of entries of a limited age. A part of scte.rs, which has the judge itself.

use std::collections::BTreeMap;

use super::*;

/// What the judge remembers of earlier messages: a limited number of entries of a limited age.
pub(super) struct Memory<Key, Value> {
    pub(super) entries: BTreeMap<Key, (Value, f64)>,
}

impl<Key, Value> Default for Memory<Key, Value> {
    fn default() -> Self {
        Memory { entries: BTreeMap::new() }
    }
}

impl<Key: Ord + Clone, Value> Memory<Key, Value> {
    pub(super) fn get(&self, key: &Key) -> Option<&Value> {
        self.entries.get(key).map(|(value, _)| value)
    }

    pub(super) fn remove(&mut self, key: &Key) -> bool {
        self.entries.remove(key).is_some()
    }

    /// Adds an entry. When the memory is full, the oldest goes. Gives true then.
    pub(super) fn insert(&mut self, key: Key, value: Value, now: f64) -> bool {
        let full = self.entries.len() >= MOST_REMEMBERED && !self.entries.contains_key(&key);
        if full {
            let oldest = self.entries.iter().min_by(|(_, (_, one)), (_, (_, other))| one.total_cmp(other)).map(|(key, _)| key.clone());
            oldest.and_then(|key| self.entries.remove(&key));
        }
        self.entries.insert(key, (value, now));
        full
    }

    /// Drops the entries that are over a day old.
    pub(super) fn forget_old(&mut self, now: f64) {
        self.entries.retain(|_, (_, at)| now - *at <= LONGEST_REMEMBERED);
    }
}

/// Judges the sub-segment fields of a segmentation descriptor. Which types have them is as in the text of SCTE 35 2023 that crate wbs-scte35 of the Tap follows.
pub(super) fn judge_sub_segments(sub_segments: SubSegments, type_identifier: u8, findings: &mut Vec<Finding>) {
    if sub_segments.expected != 0 && sub_segments.number > sub_segments.expected {
        findings.push(fail(format!("sub-segment {} of {}: the number is past the count", sub_segments.number, sub_segments.expected)));
    }
    if !matches!(type_identifier, 0x30 | 0x32 | 0x34 | 0x36 | 0x38 | 0x3A | 0x3C | 0x3E | 0x44 | 0x46) {
        findings.push(warn(format!("sub-segment fields on segmentation type {type_identifier:#04X}: SCTE 35 gives them no meaning there")));
    }
}

/// Judges the pre-roll of a normal splice against the shortest of SCTE 104 (sections 9.3.1.1, 9.3.1.2 and 12.3).
pub(super) fn check_lead_time(kind: SpliceType, lead_time_milliseconds: u16, findings: &mut Vec<Finding>) {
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
pub(super) fn check_place(operation: &Operation, situation: &Situation, findings: &mut Vec<Finding>) {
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
pub(super) fn judge_addition(addition: &Addition, situation: &Situation, findings: &mut Vec<Finding>) -> String {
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
pub(super) fn judge_tones(tones: &wbs_anc_wire::scte104::Tones, situation: &Situation, findings: &mut Vec<Finding>) {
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
