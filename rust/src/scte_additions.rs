// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! What the generators of the SCTE (Society of Cable Telecommunications Engineers) bucket can send beside a splice or a time signal, and the
//! proprietary command: the request of the API (Application Programming Interface) made into operations of SCTE 104, with the checks.
//!
//! In POST /api/scte, inside `generator.splice` and `generator.segment`:
//!
//! ```text
//! "additions": {
//!   "tier": 0 to 4095                                             insert_tier_data 0x010F
//!   "avail_identifiers": [1 to 255 numbers of 32 bits]            insert_avail_descriptor_request_data 0x010A
//!   "tones": {"keys": "1 to 7 of 0-9 * # A-D", "pre_roll_tenths"} insert_DTMF_descriptor_request_data 0x0109 (dual-tone multi-frequency)
//!   "descriptors": ["hexadecimal digits of one whole descriptor"] insert_descriptor_request_data 0x0108
//!   "time": true | {"tai_seconds", "tai_nanoseconds", "utc_offset"} insert_time_descriptor 0x0110
//! }
//! ```
//!
//! and as an order of its own: `generator.proprietary: {"identifier": 32 bits, "command": 0 to 255, "data": "hexadecimal digits"}`
//! (proprietary_command_request_data 0x010C).
//!
//! What is refused, and why (ANSI/SCTE 104 2023): a tier over 12 bits (section 9.8.9.1); no avail identifier (section 9.8.4.1: it would ask for
//! nothing); keys that are not in section 9.8.6.1, none, or over the seven that the SCTE 35 descriptor holds; a descriptor that is not whole
//! (section 9.8.5.1: its second byte is its length); a time with a billion nanoseconds or more, or over 48 bits; an unknown key; and a message
//! that does not fit in one ancillary packet. An addition is never sent alone: it is inside the request of its order, so it always follows it
//! (section 8.2.3.1). The operations go in a fixed order: tier, avail, tones, descriptors, time. The standard asks for no order among them.
//!
//! Not built: an addition to a proprietary command or to the heartbeat, and a split message.

use serde_json::{Map, Value};
use wbs_anc_wire::scte104::parts::MOST_BYTES_IN_A_PACKET;
use wbs_anc_wire::scte104::{self, Addition, InsertDescriptor, Message, Operation, ProprietaryCommand, SubSegments, TimeOfDay, Tones, LARGEST_TIER};

const NANOSECONDS_OF_A_SECOND: u64 = 1_000_000_000;

/// Reads hexadecimal digits, with or without spaces between the bytes.
fn bytes_of(text: &str, what: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = text.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect();
    if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return Err(format!("{what}: hexadecimal digits, two for each byte"));
    }
    // each pair is two hexadecimal digits, so the two readings cannot fail
    Ok(digits.chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0)).collect())
}

/// Reads a whole number in a range.
fn number(value: &Value, most: u64, what: &str) -> Result<u64, String> {
    value.as_u64().filter(|number| *number <= most).ok_or(format!("{what}: a whole number 0 to {most}"))
}

fn tier_of(value: &Value) -> Result<Addition, String> {
    Ok(Addition::Tier(number(value, u64::from(LARGEST_TIER), "additions.tier")? as u16))
}

fn avail_of(value: &Value) -> Result<Addition, String> {
    let what = "additions.avail_identifiers: a list of 1 to 255 numbers, each 0 to 4294967295";
    let list = value.as_array().filter(|list| (1..=255).contains(&list.len())).ok_or(what)?;
    let identifiers = list.iter().map(|identifier| number(identifier, u64::from(u32::MAX), what).map(|number| number as u32)).collect::<Result<_, _>>()?;
    Ok(Addition::Availables(identifiers))
}

/// `lead_time_milliseconds`: the pre-roll of the order. The tones are meant to have the same (section 9.8.6), so it is what they get when the
/// request names none.
fn tones_of(value: &Value, lead_time_milliseconds: u16) -> Result<Addition, String> {
    let body = value.as_object().ok_or("additions.tones: {keys, pre_roll_tenths}")?;
    let keys = body.get("keys").and_then(Value::as_str).unwrap_or_default().as_bytes().to_vec();
    let lead_time_tenths = match body.get("pre_roll_tenths") {
        Some(given) => number(given, 255, "additions.tones.pre_roll_tenths")? as u8,
        None => (lead_time_milliseconds / 100).min(255) as u8,
    };
    let tones = Tones { lead_time_tenths, keys };
    if !(1..=Tones::MOST_KEYS).contains(&tones.keys.len()) || !tones.are_keys_of_the_standard() {
        return Err("additions.tones.keys: 1 to 7 keys, each 0 to 9, *, # or A to D".into());
    }
    Ok(Addition::Tones(tones))
}

fn descriptors_of(value: &Value) -> Result<Addition, String> {
    let what = "additions.descriptors: a list of 1 to 255 descriptors, each as hexadecimal digits";
    let list = value.as_array().filter(|list| (1..=255).contains(&list.len())).ok_or(what)?;
    let mut images = Vec::new();
    for (place, descriptor) in list.iter().enumerate() {
        let bytes = bytes_of(descriptor.as_str().ok_or(what)?, what)?;
        // a whole descriptor: its tag, its length, and that many bytes
        if bytes.len() < 2 || usize::from(bytes[1]) != bytes.len() - 2 {
            return Err(format!("additions.descriptors[{place}]: not a whole descriptor: the second byte is the number of bytes after it"));
        }
        images.extend(bytes);
    }
    Ok(Addition::Descriptor(InsertDescriptor { count: list.len() as u8, images }))
}

/// `true`: the time here, as TAI (International Atomic Time). An object: the three numbers as given.
fn time_of(value: &Value) -> Result<Addition, String> {
    let what = "additions.time: true, or {tai_seconds, tai_nanoseconds, utc_offset}";
    if value.as_bool() == Some(true) {
        let now = wbs_common::current_tai_nanoseconds();
        return Ok(Addition::Time(TimeOfDay {
            seconds: now / NANOSECONDS_OF_A_SECOND,
            nanoseconds: (now % NANOSECONDS_OF_A_SECOND) as u32,
            coordinated_universal_time_offset: wbs_common::TAI_OFFSET_SECONDS as u16,
        }));
    }
    let body = value.as_object().ok_or(what)?;
    let field = |key: &str, most: u64| body.get(key).ok_or(what.to_string()).and_then(|given| number(given, most, &format!("additions.time.{key}")));
    Ok(Addition::Time(TimeOfDay {
        seconds: field("tai_seconds", TimeOfDay::MOST_SECONDS)?,
        nanoseconds: field("tai_nanoseconds", NANOSECONDS_OF_A_SECOND - 1)? as u32,
        coordinated_universal_time_offset: field("utc_offset", u64::from(u16::MAX))? as u16,
    }))
}

/// Reads the `additions` of a splice or a segment. Nothing is sent when one of them is wrong.
pub(crate) fn additions_of(order: &Map<String, Value>, lead_time_milliseconds: u16) -> Result<Vec<Operation>, String> {
    let Some(value) = order.get("additions") else { return Ok(Vec::new()) };
    let body = value.as_object().ok_or("additions: {tier, avail_identifiers, tones, descriptors, time}")?;
    if let Some(unknown) = body.keys().find(|key| !["tier", "avail_identifiers", "tones", "descriptors", "time"].contains(&key.as_str())) {
        return Err(format!("additions.{unknown}: not one of tier, avail_identifiers, tones, descriptors, time"));
    }
    let mut additions = Vec::new();
    let mut read = |key: &str, make: &dyn Fn(&Value) -> Result<Addition, String>| -> Result<(), String> {
        if let Some(given) = body.get(key) {
            additions.push(Operation::Addition(make(given)?));
        }
        Ok(())
    };
    read("tier", &tier_of)?;
    read("avail_identifiers", &avail_of)?;
    read("tones", &|given| tones_of(given, lead_time_milliseconds))?;
    read("descriptors", &descriptors_of)?;
    read("time", &time_of)?;
    Ok(additions)
}

/// Reads `generator.proprietary`: a proprietary command, an order of its own.
pub(crate) fn proprietary_of(body: &Map<String, Value>) -> Result<Operation, String> {
    let identifier = number(body.get("identifier").ok_or("proprietary.identifier: the number that SMPTE gave the maker, 0 to 4294967295")?, u64::from(u32::MAX), "proprietary.identifier")? as u32;
    let command = number(body.get("command").ok_or("proprietary.command: 0 to 255")?, 255, "proprietary.command")? as u8;
    let data = match body.get("data") {
        None => Vec::new(),
        Some(given) => bytes_of(given.as_str().ok_or("proprietary.data: hexadecimal digits")?, "proprietary.data")?,
    };
    Ok(Operation::Addition(Addition::Proprietary(ProprietaryCommand { identifier, command, data })))
}

/// Reads the sub-segment fields of POST segment: both or none.
pub(crate) fn sub_segments_of(body: &Map<String, Value>) -> Result<Option<SubSegments>, String> {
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

/// Gives the words of an addition for the generator's log.
pub(crate) fn label(operation: &Operation) -> Option<String> {
    let Operation::Addition(addition) = operation else { return None };
    Some(match addition {
        Addition::Tier(tier) => format!("TIER {tier}"),
        Addition::Availables(identifiers) => format!("{} AVAIL", identifiers.len()),
        Addition::Tones(tones) => format!("TONES {}", tones.keys.escape_ascii()),
        Addition::Descriptor(insert) => format!("{} DESCRIPTORS", insert.count),
        Addition::Time(_) => "TIME".into(),
        Addition::Proprietary(proprietary) => format!("PROPRIETARY COMMAND {:#04X} OF {:#010X}", proprietary.command, proprietary.identifier),
    })
}

/// Refuses a message that does not fit in one ancillary packet. Why: the generators send no split message.
pub(crate) fn check_fits(message: &Message) -> Result<(), String> {
    let bytes = scte104::encode(message).len();
    if bytes > MOST_BYTES_IN_A_PACKET {
        return Err(format!("the message has {bytes} bytes, and one ancillary packet carries {MOST_BYTES_IN_A_PACKET}: send less beside the order"));
    }
    Ok(())
}
