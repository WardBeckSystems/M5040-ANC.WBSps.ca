// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd).
//! The timestamp() of an SCTE (Society of Cable Telecommunications Engineers) 104 order: the moment that its pre-roll counts from.

use super::{single::SECONDS_TO_1980, Timestamp};

const SECONDS_OF_A_DAY: f64 = 86_400.0;

impl Timestamp {
    /// Tells what is wrong with the numbers themselves, or None. The edge of a GPI (General Purpose Interface) is not checked: a capture has edge 2, and
    /// the meaning of the numbers was not found.
    pub fn fault(&self) -> Option<String> {
        match *self {
            Timestamp::Vitc { hours, minutes, seconds, frames } if hours > 23 || minutes > 59 || seconds > 59 || frames > 59 => {
                Some(format!("the VITC (Vertical Interval Timecode) timestamp {hours:02}:{minutes:02}:{seconds:02}:{frames:02} is not a time of day"))
            }
            _ => None,
        }
    }

    /// Gives the moment of a UTC (Coordinated Universal Time) timestamp as seconds since 1970, or None for another timestamp.
    ///
    /// `now`: the time here, in the same seconds. Why it is needed: senders do not agree on where the seconds count from. A capture of
    /// m1tk4/wireshark-scte counts from 1970; the time() of the alive messages counts from 1980, and from memory the text of the standard has 1980
    /// here too. The two are ten years apart, so the one nearer to the time here is the one that the sender means.
    pub fn coordinated_seconds(&self, now: f64) -> Option<f64> {
        let Timestamp::Utc { seconds, microseconds } = *self else { return None };
        let from_1970 = f64::from(seconds) + f64::from(microseconds) / 1e6;
        let from_1980 = from_1970 + f64::from(SECONDS_TO_1980);
        Some(if (from_1970 - now).abs() <= (from_1980 - now).abs() { from_1970 } else { from_1980 })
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
