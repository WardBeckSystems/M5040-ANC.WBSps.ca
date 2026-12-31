// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The operations of SCTE (Society of Cable Telecommunications Engineers) 104 that add something to the splice or the time signal before
//! them in the same message: descriptors, telephone tones, availability identifiers, an authorisation tier, a time of day. A proprietary
//! command is here too, and it is an order of its own.
//!
//! ```text
//! insert_descriptor_request_data 0x0108:       descriptor_count (8), that many whole SCTE 35 descriptors: tag (8), length (8), bytes
//! insert_DTMF_descriptor_request_data 0x0109:  pre_roll_time in tenths of a second (8), dtmf_length (8), that many characters
//! insert_avail_descriptor_request_data 0x010A: num_provider_avails (8), that many provider_avail_id (32)
//! proprietary_command_request_data 0x010C:     proprietary_id (32), proprietary_command (8), data to the end
//! insert_tier_data 0x010F:                     4 bits not used, tier (12)
//! insert_time_descriptor 0x0110:               TAI_seconds (48), TAI_ns (32), UTC_offset (16)
//! ```
//!
//! Where the layouts come from: ANSI/SCTE 104 2023. 0x0108: table 9-27 (each descriptor_image is a whole SCTE 35 descriptor with its length
//! as its second byte, section 9.8.5.1). 0x0109: table 9-28. 0x010A: table 9-26. 0x010C: table 9-30. 0x010F: table 9-31. 0x0110: table 9-32.
//! The captures of m1tk4/wireshark-scte (MIT licence) have all but 0x0108, and the tests read them.
//!
//! What each belongs to (table 8-4, sections 8.2.3.1 and 8.3.1): 0x0108, 0x0109, 0x010A, 0x010F and 0x0110 are "Supplemental": each
//! changes the "Normal" request before it in the message, and a message may not begin with one. 0x010C is "Normal" (section 9.8.8): it is an
//! order of its own. It is in this file because it is as rare as the others.

use super::{operation, DecodeError, Reader};

/// One insert_descriptor_request_data: SCTE 35 descriptors that the sender made itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertDescriptor {
    /// The descriptor_count as sent. [`InsertDescriptor::descriptors`] checks it.
    pub count: u8,
    /// The descriptors, one after the other: tag, length, bytes.
    pub images: Vec<u8>,
}

impl InsertDescriptor {
    /// Gives each descriptor, from its tag to its last byte, or None when the bytes do not hold exactly `count` whole ones.
    pub fn descriptors(&self) -> Option<Vec<&[u8]>> {
        let mut rest = &self.images[..];
        let mut descriptors = Vec::new();
        while let [_, length, ..] = rest {
            let (descriptor, after) = rest.split_at_checked(2 + usize::from(*length))?;
            descriptors.push(descriptor);
            rest = after;
        }
        (rest.is_empty() && descriptors.len() == usize::from(self.count)).then_some(descriptors)
    }
}

/// One insert_DTMF_descriptor_request_data (dual-tone multi-frequency): telephone tones for an analogue output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tones {
    /// How long before the splice the last tone ends, in tenths of a second.
    pub lead_time_tenths: u8,
    /// The keys as characters.
    pub keys: Vec<u8>,
}

impl Tones {
    /// The most keys that the SCTE 35 descriptor can hold: its count has three bits.
    pub const MOST_KEYS: usize = 7;

    /// Tells if an SCTE 35 descriptor can carry the keys, as crate wbs-scte35 of the Tap reads SCTE 35: at least one, at most seven, each
    /// `0` to `9`, `*` or `#`.
    pub fn are_valid(&self) -> bool {
        (1..=Self::MOST_KEYS).contains(&self.keys.len()) && self.keys.iter().all(|key| matches!(key, b'0'..=b'9' | b'*' | b'#'))
    }

    /// Tells if each key is one that SCTE 104 names (section 9.8.6.1): `0` to `9`, `*`, `#`, and also `A` to `D`.
    pub fn are_keys_of_the_standard(&self) -> bool {
        self.keys.iter().all(|key| matches!(key, b'0'..=b'9' | b'*' | b'#' | b'A'..=b'D'))
    }
}

/// One proprietary_command_request_data: an order that only the maker of the equipment can explain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProprietaryCommand {
    /// Who defined the command.
    pub identifier: u32,
    pub command: u8,
    pub data: Vec<u8>,
}

/// One insert_time_descriptor: the sender's time of day in TAI (International Atomic Time), from 1970, as PTP (Precision Time Protocol) counts
/// it. SCTE 104 gives the fields no meaning of its own: section 9.8.10.1 names the time_descriptor of SCTE 35, which was not read here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeOfDay {
    /// 48 bits.
    pub seconds: u64,
    pub nanoseconds: u32,
    /// How many seconds TAI is ahead of UTC (Coordinated Universal Time): 37 since 2017.
    pub coordinated_universal_time_offset: u16,
}

impl TimeOfDay {
    /// The largest TAI_seconds: the field has 48 bits.
    pub const MOST_SECONDS: u64 = (1 << 48) - 1;

    /// Gives the time as seconds of UTC since 1970.
    pub fn coordinated_seconds(&self) -> f64 {
        self.seconds as f64 - f64::from(self.coordinated_universal_time_offset) + f64::from(self.nanoseconds) / 1e9
    }
}

/// An operation of this file. Why: the reader and the writer of the message hand these over here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Addition {
    Descriptor(InsertDescriptor),
    Tones(Tones),
    /// insert_avail_descriptor_request_data: who may use the break, one provider_avail_id each.
    Availables(Vec<u32>),
    Proprietary(ProprietaryCommand),
    /// insert_tier_data: the authorisation tier of the section, 12 bits (as sent: a larger number is a fault that the receiver tells).
    Tier(u16),
    Time(TimeOfDay),
}

/// The largest authorisation tier. SCTE 35 reads it as "all".
pub const LARGEST_TIER: u16 = 0xFFF;

impl Addition {
    /// Gives the opID.
    pub fn operation_identifier(&self) -> u16 {
        match self {
            Addition::Descriptor(_) => operation::INSERT_DESCRIPTOR,
            Addition::Tones(_) => operation::INSERT_TONES_DESCRIPTOR,
            Addition::Availables(_) => operation::INSERT_AVAILABLE_DESCRIPTOR,
            Addition::Proprietary(_) => operation::PROPRIETARY_COMMAND,
            Addition::Tier(_) => operation::INSERT_TIER,
            Addition::Time(_) => operation::INSERT_TIME_DESCRIPTOR,
        }
    }

    /// Gives the data of the operation. A list too long for its count is cut at the most that the count can tell.
    pub(super) fn data(&self) -> Vec<u8> {
        match self {
            Addition::Descriptor(descriptor) => [&[descriptor.count], &descriptor.images[..]].concat(),
            Addition::Tones(tones) => {
                let keys = &tones.keys[..tones.keys.len().min(255)];
                [&[tones.lead_time_tenths, keys.len() as u8], keys].concat()
            }
            Addition::Availables(identifiers) => {
                let mut data = vec![identifiers.len().min(255) as u8];
                data.extend(identifiers.iter().take(255).flat_map(|identifier| identifier.to_be_bytes()));
                data
            }
            Addition::Proprietary(proprietary) => [&proprietary.identifier.to_be_bytes()[..], &[proprietary.command], &proprietary.data].concat(),
            Addition::Tier(tier) => tier.to_be_bytes().to_vec(),
            Addition::Time(time) => {
                let mut data = time.seconds.to_be_bytes()[2..].to_vec();
                data.extend_from_slice(&time.nanoseconds.to_be_bytes());
                data.extend_from_slice(&time.coordinated_universal_time_offset.to_be_bytes());
                data
            }
        }
    }

    /// Reads the data of an operation of this file. None: another operation, or bytes left over.
    pub(super) fn read(operation_identifier: u16, data: &[u8]) -> Result<Option<Addition>, DecodeError> {
        let mut reader = Reader { bytes: data, position: 0 };
        let addition = match operation_identifier {
            operation::INSERT_DESCRIPTOR => Addition::Descriptor(InsertDescriptor { count: reader.byte()?, images: reader.rest().to_vec() }),
            operation::INSERT_TONES_DESCRIPTOR => {
                let lead_time_tenths = reader.byte()?;
                let count = usize::from(reader.byte()?);
                Addition::Tones(Tones { lead_time_tenths, keys: reader.take(count)?.to_vec() })
            }
            operation::INSERT_AVAILABLE_DESCRIPTOR => {
                let count = reader.byte()?;
                Addition::Availables((0..count).map(|_| reader.double_word()).collect::<Result<_, _>>()?)
            }
            operation::PROPRIETARY_COMMAND => {
                Addition::Proprietary(ProprietaryCommand { identifier: reader.double_word()?, command: reader.byte()?, data: reader.rest().to_vec() })
            }
            operation::INSERT_TIER => Addition::Tier(reader.word()?),
            operation::INSERT_TIME_DESCRIPTOR => Addition::Time(TimeOfDay {
                seconds: u64::from(reader.word()?) << 32 | u64::from(reader.double_word()?),
                nanoseconds: reader.double_word()?,
                coordinated_universal_time_offset: reader.word()?,
            }),
            _ => return Ok(None),
        };
        Ok((reader.position == data.len()).then_some(addition))
    }
}
