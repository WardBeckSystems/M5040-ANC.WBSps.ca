// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Whom a chat line is for, and if it was spoken: two more fields of the timed record (50 / 02).
//!
//! | Tag | Field | Value |
//! | --- | --- | --- |
//! | 6 | TO | the ids of the intercom that the line is for, short: `stn1-3,5 pnl2`. Not there: the whole room |
//! | 7 | SPOKEN | one byte, 1: Whisper wrote it down. Not there: typed |
//!
//! The ids are of the talker's own Tap. A reader that does not know the tags skips them.
//!
//! Why: the user asked for it (user, 2026-12-16: "when their microphone is open and they talk to that person their intercom
//! chat and whisper voice to text goes with it"). TO is an address, not a secret: the packet is on the network.

use crate::{cut, encode, tag, TimedRecord, FORMAT, MAXIMUM_NAME_BYTES, MAXIMUM_USER_DATA_WORDS};
use std::collections::BTreeMap;

/// What a line has beside who, when and what.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// The ids that it is for (stn2, pnl1, line4 …); empty: the whole room.
    pub to: Vec<String>,
    pub spoken: bool,
}

/// Puts ids in the short form: the numbers of each kind together, runs as `1-3`. Why: "ALL" is 57 destinations and a
/// record has 255 bytes.
pub fn pack(ids: &[String]) -> String {
    let mut kinds: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for id in ids {
        let name = id.trim_end_matches(|character: char| character.is_ascii_digit());
        if let (false, Ok(number)) = (name.is_empty(), id[name.len()..].parse()) {
            kinds.entry(name).or_default().push(number);
        }
    }
    let run = |numbers: &mut Vec<u32>| {
        numbers.sort_unstable();
        numbers.dedup();
        let mut out: Vec<(u32, u32)> = Vec::new();
        for number in numbers.iter() {
            match out.last_mut() {
                Some(last_run) if last_run.1 + 1 == *number => last_run.1 = *number,
                _ => out.push((*number, *number)),
            }
        }
        out.iter().map(|(first, last)| if first == last { first.to_string() } else { format!("{first}-{last}") }).collect::<Vec<_>>().join(",")
    };
    kinds.iter_mut().map(|(kind, numbers)| format!("{kind}{}", run(numbers))).collect::<Vec<_>>().join(" ")
}

/// Reads the short form. What is not an id is skipped; a run has at most 256 numbers (a packet can hold anything).
pub fn unpack(short_form: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in short_form.split(' ') {
        let Some(at) = part.find(|character: char| character.is_ascii_digit()).filter(|position| *position > 0) else { continue };
        let (kind, runs) = part.split_at(at);
        for run in runs.split(',') {
            let (first_text, last_text) = run.split_once('-').unwrap_or((run, run));
            if let (Ok(first), Ok(last)) = (first_text.parse::<u32>(), last_text.parse::<u32>()) {
                out.extend((first..=last.min(first.saturating_add(255))).map(|number| format!("{kind}{number}")));
            }
        }
    }
    out
}

/// The bytes that `mark` takes of a record.
fn size(mark: &Mark) -> usize {
    (if mark.to.is_empty() { 0 } else { 2 + pack(&mark.to).len() }) + if mark.spoken { 3 } else { 0 }
}

/// The bytes of text that fit in one record of `name` with `mark`. Why: a longer text is said in more lines.
pub fn room(name: &str, mark: &Mark) -> usize {
    MAXIMUM_USER_DATA_WORDS.saturating_sub(crate::FIXED + cut(name, MAXIMUM_NAME_BYTES).len() + size(mark))
}

/// Gives the UDW (User Data Words) of a line with its mark. The text is cut to what is left.
pub fn encode_marked(timed_record: &TimedRecord, mark: &Mark) -> Vec<u8> {
    let mut record_bytes = encode(&TimedRecord { text: cut(&timed_record.text, room(&timed_record.name, mark)).to_string(), ..timed_record.clone() });
    if !mark.to.is_empty() {
        crate::field(&mut record_bytes, tag::TO, pack(&mark.to).as_bytes());
    }
    if mark.spoken {
        crate::field(&mut record_bytes, tag::SPOKEN, &[1]);
    }
    record_bytes
}

/// Reads the mark of a record. Why: the receivers ask whom it is for before they show it.
///
/// A TO that names nobody readable gives the id "?": it was for somebody, so it is not for the whole room.
pub fn mark(udw: &[u8]) -> Mark {
    let mut found = Mark::default();
    let Some((&FORMAT, mut rest)) = udw.split_first() else { return found };
    while let [field_tag, field_length, after @ ..] = rest {
        let Some(value) = after.get(..*field_length as usize) else { break };
        rest = &after[*field_length as usize..];
        match *field_tag {
            tag::TO => {
                found.to = unpack(&String::from_utf8_lossy(value));
                if found.to.is_empty() {
                    found.to.push("?".into());
                }
            }
            tag::SPOKEN => found.spoken = value == [1],
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    fn ids(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn ids_go_short_and_come_back() {
        let scrambled = ids("stn5 stn1 stn2 stn3 pnl2 stn2");
        assert_eq!(pack(&scrambled), "pnl2 stn1-3,5");
        assert_eq!(unpack("pnl2 stn1-3,5"), ids("pnl2 stn1 stn2 stn3 stn5"));
        assert_eq!(unpack(" 7 x stn stn1-x stn4"), ids("stn4"), "what is not an id is skipped");
        assert_eq!(unpack("stn0-4000000000").len(), 256);
        assert!(unpack("stn9-2").is_empty());
    }

    #[test]
    fn a_marked_line_fits_and_old_readers_still_read_it() {
        let all: Vec<String> = [("tb", 4), ("line", 8), ("pnl", 8), ("stn", 8), ("ifb", 8), ("aux", 4), ("zone", 16)].iter().flat_map(|(kind, count)| (1..=*count).map(move |number| format!("{kind}{number}"))).collect();
        let timed_record = TimedRecord { sender: 7, sequence: 9, time_milliseconds: 1, name: "N".repeat(40), text: "é".repeat(300) };
        let marked = Mark { to: all.clone(), spoken: true };
        let record_bytes = encode_marked(&timed_record, &marked);
        assert!(record_bytes.len() <= MAXIMUM_USER_DATA_WORDS, "{}", record_bytes.len());
        let back = mark(&record_bytes);
        assert!(back.spoken && back.to.len() == all.len() && all.iter().all(|identifier| back.to.contains(identifier)));
        let decoded = decode(&record_bytes).unwrap();
        assert!(decoded.text.len() > 80 && decoded.sequence == 9, "{}", decoded.text.len());
        assert_eq!(encode_marked(&timed_record, &Mark::default()), encode(&timed_record), "a line for the room is as before");
        assert_eq!(mark(&encode(&timed_record)), Mark::default());
    }

    #[test]
    fn a_broken_address_is_not_the_whole_room() {
        let mut record_bytes = encode(&TimedRecord { sender: 7, sequence: 9, time_milliseconds: 1, name: "A".into(), text: "B".into() });
        crate::field(&mut record_bytes, tag::TO, b"garbage");
        assert_eq!(mark(&record_bytes).to, ["?"]);
        record_bytes.push(tag::SPOKEN);
        assert!(!mark(&record_bytes).spoken, "a cut field");
    }
}
