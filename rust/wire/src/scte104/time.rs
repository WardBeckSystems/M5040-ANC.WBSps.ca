// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The timestamp() of an SCTE (Society of Cable Telecommunications Engineers) 104 order: the moment that its pre-roll counts from
//! (ANSI/SCTE 104 2023, section 12.5 and table 12-2).
//!
//! - time_type 1, UTC (Coordinated Universal Time): UTC_seconds counts from 6 January 1980, 0 h, with the leap seconds since then counted in
//!   (section 12.5.1). That is the count of the GPS (Global Positioning System) clock: [`LEAP_SECONDS_SINCE_1980`] ahead of a count without them.
//!   UTC_microseconds is not a number of microseconds: it is the upper 16 bits of a 24-bit one, so one step is 256 microseconds (sections 12.5.1
//!   and 12.5.2).
//! - time_type 2, VITC (Vertical Interval Timecode): hours 0 to 23, minutes and seconds 0 to 59, frames from 0 to under the frame rate.
//! - time_type 3, GPI (General Purpose Interface): a contact number, and its edge: 0 from open to closed, 1 from closed to open.
//!
//! A count from 1970: the standard does not have it. A capture of m1tk4/wireshark-scte (MIT licence) has it (`timestamp-UTC`), so a sender
//! exists that does it. [`Timestamp::placed`] reads such a count as what the sender means and names it, and the judge tells it as a fault
//! of the sender. The two counts are ten years apart, so the one nearer to the time here is the one that is meant.

use super::{single::SECONDS_TO_1980, Timestamp};

const SECONDS_OF_A_DAY: f64 = 86_400.0;
/// The leap seconds between 6 January 1980 and now: 18 since 1 January 2017. Change this number when one more is announced.
///
/// Why: the seconds of time() and of timestamp() have them counted in (sections 12.4.1 and 12.5.1), and the clock of a computer does not.
pub const LEAP_SECONDS_SINCE_1980: u32 = 18;
/// The microseconds of one step of UTC_microseconds (section 12.5.1: the least significant byte is left out).
pub const MICROSECONDS_OF_A_STEP: u32 = 256;

/// Where a sender counts the seconds of a UTC timestamp from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// From 6 January 1980 with the leap seconds, as section 12.5.1 says.
    Standard,
    /// From 1 January 1970 without leap seconds. The standard does not have it.
    From1970,
}

impl Timestamp {
    /// Makes the UTC timestamp of a moment, as section 12.5.1 says. `seconds`: of UTC since 1970, as the clock of a computer counts.
    pub fn of_coordinated(seconds: f64) -> Timestamp {
        let microseconds = (seconds.max(0.0) * 1e6) as u64;
        Timestamp::Utc {
            seconds: ((microseconds / 1_000_000) as u32).wrapping_sub(SECONDS_TO_1980).wrapping_add(LEAP_SECONDS_SINCE_1980),
            microseconds: ((microseconds % 1_000_000) as u32 / MICROSECONDS_OF_A_STEP) as u16,
        }
    }

    /// Tells what is wrong with the numbers themselves, or None.
    pub fn fault(&self) -> Option<String> {
        match *self {
            Timestamp::Vitc { hours, minutes, seconds, frames } if hours > 23 || minutes > 59 || seconds > 59 || frames > 59 => {
                Some(format!("the VITC (Vertical Interval Timecode) timestamp {hours:02}:{minutes:02}:{seconds:02}:{frames:02} is not a time of day"))
            }
            Timestamp::Utc { microseconds, .. } if u32::from(microseconds) * MICROSECONDS_OF_A_STEP >= 1_000_000 => {
                Some(format!("UTC_microseconds is {microseconds}: one step is 256 microseconds, so a second ends at 3906 (SCTE 104 section 12.5.1)"))
            }
            Timestamp::Gpi { edge, .. } if edge > 1 => Some(format!("GPI_edge is {edge}: only 0 (open to closed) and 1 (closed to open) exist (SCTE 104 section 12.5.1)")),
            _ => None,
        }
    }

    /// Gives the moment of a UTC timestamp as seconds of UTC since 1970, and where the sender counts from. None: another timestamp.
    ///
    /// `now`: the time here, in the same seconds. Why it is needed: see the top of this file.
    pub fn placed(&self, now: f64) -> Option<(f64, Count)> {
        let Timestamp::Utc { seconds, microseconds } = *self else { return None };
        let from_1970 = f64::from(seconds) + f64::from(u32::from(microseconds) * MICROSECONDS_OF_A_STEP) / 1e6;
        let standard = from_1970 + f64::from(SECONDS_TO_1980) - f64::from(LEAP_SECONDS_SINCE_1980);
        Some(if (from_1970 - now).abs() < (standard - now).abs() { (from_1970, Count::From1970) } else { (standard, Count::Standard) })
    }

    /// Gives the moment of a UTC timestamp as seconds of UTC since 1970, or None for another timestamp. See [`Timestamp::placed`].
    pub fn coordinated_seconds(&self, now: f64) -> Option<f64> {
        self.placed(now).map(|(moment, _)| moment)
    }

    /// Gives how many seconds after `second_of_day` a VITC timestamp is, from minus to plus 12 hours, or None for another timestamp.
    ///
    /// The frames are left out: the message does not tell their rate.
    pub fn seconds_after_timecode(&self, second_of_day: f64) -> Option<f64> {
        let Timestamp::Vitc { hours, minutes, seconds, .. } = *self else { return None };
        let named = f64::from(hours) * 3600.0 + f64::from(minutes) * 60.0 + f64::from(seconds);
        Some((named - second_of_day + SECONDS_OF_A_DAY / 2.0).rem_euclid(SECONDS_OF_A_DAY) - SECONDS_OF_A_DAY / 2.0)
    }
}
