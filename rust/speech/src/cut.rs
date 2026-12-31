// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Cuts the audio into phrases: 16 kilohertz mono in, one piece of audio for each phrase out, with the time it was said.
//!
//! - A phrase starts when the level rises above the room's noise and ends after END_SECONDS of quiet.
//! - A phrase longer than LONGEST_PHRASE_SECONDS is cut at its quietest place in the last two seconds (between words).
//! - What is shorter than SHORTEST_SPEECH_SECONDS (a click) is dropped.
//!
//! Why a separate file: the cutting is arithmetic with no clock and no thread, so the tests step it. Used by: each captioner.

/// The rate that Whisper hears.
pub const RATE: usize = 16_000;
/// The length of one look at the level: 30 milliseconds.
const FRAME: usize = RATE * 30 / 1000;
/// Seconds of quiet that end a phrase, of audio kept before and after it, the longest phrase, the shortest speech.
const END_SECONDS: f64 = 0.4;
const PAD_SECONDS: f64 = 0.3;
const LONGEST_PHRASE_SECONDS: f64 = 5.0;
const SHORTEST_SPEECH_SECONDS: f64 = 0.25;
/// The level (decibels full scale) that is never speech, and how far speech stands above the noise (decibels).
const GATE_DECIBELS: f64 = -50.0;
const ABOVE_NOISE_DECIBELS: f64 = 9.0;

/// Gives a time as a count of frames.
const fn frames(seconds: f64) -> usize {
    (seconds * RATE as f64 / FRAME as f64) as usize
}

/// One phrase: its audio (16 kilohertz mono) and the time of its first and last sample (unix seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct Phrase {
    pub at: f64,
    pub end: f64,
    pub pcm: Vec<f32>,
}

impl Phrase {
    /// Adds the phrase that came after this one, with the quiet between them (at most half a second).
    pub fn join(&mut self, next: Phrase) {
        let gap = (next.at - self.end).clamp(0.0, 0.5);
        self.pcm.resize(self.pcm.len() + (gap * RATE as f64) as usize, 0.0);
        self.pcm.extend_from_slice(&next.pcm);
        self.end = next.end;
    }
}

/// The cutter. Why: the audio comes in small blocks; the phrase is kept between them.
pub struct Cutter {
    part: Vec<f32>,
    pcm: Vec<f32>,
    levels: Vec<f64>,
    noise: f64,
    speaking: bool,
    quiet: usize,
    speech: usize,
}

impl Default for Cutter {
    fn default() -> Cutter {
        Cutter { part: Vec::new(), pcm: Vec::new(), levels: Vec::new(), noise: -60.0, speaking: false, quiet: 0, speech: 0 }
    }
}

impl Cutter {
    /// Takes audio that ends at the time `now`, and gives the phrases that it ended.
    pub fn push(&mut self, audio: &[f32], now: f64) -> Vec<Phrase> {
        self.part.extend_from_slice(audio);
        let mut out = Vec::new();
        while self.part.len() >= FRAME {
            let frame_samples: Vec<f32> = self.part.drain(..FRAME).collect();
            let end = now - self.part.len() as f64 / RATE as f64;
            if let Some(phrase) = self.frame(&frame_samples, end) {
                out.push(phrase);
            }
        }
        out
    }

    /// Takes one frame that ends at `now`. Gives the phrase that it ended.
    fn frame(&mut self, frame_samples: &[f32], now: f64) -> Option<Phrase> {
        let level_decibels = 10.0 * (frame_samples.iter().map(|sample| (*sample as f64) * (*sample as f64)).sum::<f64>() / frame_samples.len() as f64).max(1e-12).log10();
        // The noise falls at once and climbs 0.6 decibels a second, so that speech does not raise it.
        self.noise = level_decibels.min(self.noise + 0.018).clamp(-80.0, -35.0);
        let loud = level_decibels > (self.noise + ABOVE_NOISE_DECIBELS).max(GATE_DECIBELS);
        self.pcm.extend_from_slice(frame_samples);
        self.levels.push(level_decibels);
        if !self.speaking {
            if !loud {
                // Only the last PAD_SECONDS before a phrase.
                let drop = self.levels.len().saturating_sub(frames(PAD_SECONDS));
                self.pcm.drain(..drop * FRAME);
                self.levels.drain(..drop);
                return None;
            }
            self.speaking = true;
            (self.quiet, self.speech) = (0, 0);
        }
        if loud {
            self.quiet = 0;
            self.speech += 1;
        } else {
            self.quiet += 1;
        }
        if self.quiet >= frames(END_SECONDS) {
            let frame_count = self.levels.len() - (self.quiet - frames(PAD_SECONDS));
            let phrase = self.take(frame_count, now);
            self.speaking = false;
            return phrase;
        }
        if self.levels.len() >= frames(LONGEST_PHRASE_SECONDS) {
            // The quietest 150 milliseconds in the last two seconds.
            let from = self.levels.len() - frames(2.0);
            let best = (from..self.levels.len() - 5).min_by(|first_start, second_start| {
                let level_sum = |start_index: usize| self.levels[start_index..start_index + 5].iter().sum::<f64>();
                level_sum(*first_start).total_cmp(&level_sum(*second_start))
            });
            return self.take(best.unwrap_or(from) + 2, now);
        }
        None
    }

    /// Takes the first `frame_count` frames as a phrase (None when there was no speech in them). The rest begins the next one.
    fn take(&mut self, frame_count: usize, now: f64) -> Option<Phrase> {
        let left = (self.levels.len() - frame_count) as f64 * FRAME as f64 / RATE as f64;
        let pcm: Vec<f32> = self.pcm.drain(..frame_count * FRAME).collect();
        self.levels.drain(..frame_count);
        let spoke = self.speech >= frames(SHORTEST_SPEECH_SECONDS);
        self.speech = 0;
        self.quiet = 0;
        let end = now - left;
        spoke.then(|| Phrase { at: end - pcm.len() as f64 / RATE as f64, end, pcm })
    }
}

/// Changes a mono stream to 16 kilohertz with a windowed sinc (a low pass at 7.2 kilohertz). Why: Whisper hears 16 kilohertz, and the
/// flows are 44.1, 48 or 96 kilohertz.
pub struct To16Kilohertz {
    step: f64,
    half: usize,
    cut: f64,
    history: Vec<f32>,
    position: f64,
}

impl To16Kilohertz {
    /// Makes the converter from `rate` hertz.
    pub fn new(rate: u32) -> To16Kilohertz {
        let step = rate.max(1) as f64 / RATE as f64;
        let half = (16.0 * step.max(1.0)).ceil() as usize;
        To16Kilohertz { step, half, cut: 0.9 / step.max(1.0), history: vec![0.0; half], position: half as f64 }
    }
    /// Takes a block and gives what it makes at 16 kilohertz.
    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        self.history.extend_from_slice(input);
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        while (self.position as usize) + self.half < self.history.len() {
            let centre = self.position as usize;
            let fraction = self.position - centre as f64;
            let mut sum = 0.0f64;
            for tap_index in centre + 1 - self.half..=centre + self.half {
                let distance = tap_index as f64 - centre as f64 - fraction;
                let angle = std::f64::consts::PI * distance * self.cut;
                let sinc = if angle.abs() < 1e-9 { 1.0 } else { angle.sin() / angle };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * distance / self.half as f64).clamp(-std::f64::consts::PI, std::f64::consts::PI).cos();
                sum += self.history[tap_index] as f64 * sinc * window;
            }
            out.push((sum * self.cut) as f32);
            self.position += self.step;
        }
        let drop = (self.position as usize + 1).saturating_sub(self.half).min(self.history.len());
        self.history.drain(..drop);
        self.position -= drop as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives `seconds` seconds of a tone at `amplitude`.
    fn tone(seconds: f64, amplitude: f32) -> Vec<f32> {
        (0..(seconds * RATE as f64) as usize).map(|sample_index| amplitude * (sample_index as f32 * 0.2).sin()).collect()
    }
    /// Plays audio into a cutter in blocks of 10 milliseconds from the time 100.
    fn play(audio: &[f32]) -> Vec<Phrase> {
        let mut cutter = Cutter::default();
        let mut out = Vec::new();
        for (block_index, block) in audio.chunks(160).enumerate() {
            out.extend(cutter.push(block, 100.0 + (block_index * 160 + block.len()) as f64 / RATE as f64));
        }
        out
    }

    #[test]
    fn a_phrase_has_the_time_it_was_said() {
        let audio = [tone(2.0, 0.0), tone(1.5, 0.2), tone(2.0, 0.0)].concat();
        let phrases = play(&audio);
        assert_eq!(phrases.len(), 1);
        assert!((phrases[0].at - 101.7).abs() < 0.1, "{}", phrases[0].at);
        assert!((phrases[0].end - 103.8).abs() < 0.1, "{}", phrases[0].end);
        assert!((phrases[0].pcm.len() as f64 / RATE as f64 - (phrases[0].end - phrases[0].at)).abs() < 1e-6);
    }

    #[test]
    fn silence_and_a_click_give_nothing() {
        assert!(play(&[tone(1.0, 0.0), tone(0.05, 0.5), tone(3.0, 0.0)].concat()).is_empty());
    }

    #[test]
    fn long_speech_is_cut_at_a_quiet_place_and_nothing_is_lost() {
        let audio = [tone(1.0, 0.0), tone(4.0, 0.2), tone(0.3, 0.0005), tone(4.0, 0.2), tone(1.5, 0.0)].concat();
        let phrases = play(&audio);
        assert_eq!(phrases.len(), 2);
        assert!((phrases[0].end - 105.15).abs() < 0.2, "cut in the gap: {}", phrases[0].end);
        assert!((phrases[1].at - phrases[0].end).abs() < 1e-6, "the next begins where the first ended");
    }

    #[test]
    fn a_tone_keeps_its_level_and_count_at_16_khz() {
        for rate in [44_100u32, 48_000, 96_000, 16_000] {
            let input: Vec<f32> = (0..rate).map(|sample_index| (sample_index as f64 * 1000.0 * std::f64::consts::TAU / rate as f64).sin() as f32 * 0.5).collect();
            let mut converter = To16Kilohertz::new(rate);
            let output: Vec<f32> = input.chunks(480).flat_map(|block| converter.push(block)).collect();
            assert!((output.len() as i64 - 16_000).abs() < 40, "{rate}: {}", output.len());
            let rms = (output[2000..14000].iter().map(|sample| sample * sample).sum::<f32>() / 12000.0).sqrt();
            assert!((rms - 0.3535).abs() < 0.01, "{rate}: {rms}");
        }
    }
}
