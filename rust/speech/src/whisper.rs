// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The recognizer: OpenAI's Whisper on candle (Hugging Face), all in Rust, on the CPU (Central Processing Unit).
//!
//! - It thinks in a pool of its own (`pool`), at a low priority. Why: the audio of the Tap goes first.
//! - What Whisper makes out of noise is dropped: a text that it is not sure of, or one that repeats itself.
//!
//! Used by: the M5040C (rust/captions) and each C303 (Captioner.WBSps.ca), each with a model of its own.

use crate::cut::RATE;
use crate::decoder::Decoder;
use candle_core::{Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{self as whisper, audio, model::{AudioEncoder, Whisper}, Config};
use tokenizers::Tokenizer;

/// The mel filters of Whisper (80 bands, 201 bins), as candle gives them.
const MEL: &[u8] = include_bytes!("../assets/mel80.bytes");
/// The least audio that Whisper looks at, seconds. Why: with less it repeats short phrases.
const LEAST_SECONDS: f64 = 10.0;
/// The threads that the M5040C's recognizer may have.
pub const THREADS: usize = 4;

/// The phrases that wait go in one look, up to this many seconds. Why: a look at 20 seconds costs little more than one at 3 seconds.
pub const CATCH_SECONDS: usize = 18;

/// A loaded model.
pub struct Ear {
    sound: AudioEncoder,
    words: Decoder,
    configuration: Config,
    tokenizer: Tokenizer,
    mel: Vec<f32>,
    start: Vec<u32>,
    end: u32,
    none: Option<u32>,
}

/// Puts an error of any kind into words.
fn text_of(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Ear {
    /// Loads the model in `folder` for `language` ("en", "fr").
    pub fn load(folder: &std::path::Path, language: &str) -> Result<Ear, String> {
        let configuration: Config = serde_json::from_str(&std::fs::read_to_string(folder.join("config.json")).map_err(text_of)?).map_err(text_of)?;
        let tokenizer = Tokenizer::from_file(folder.join("tokenizer.json")).map_err(text_of)?;
        // SAFETY: the file is the Tap's own copy; nothing writes it after its download was checked (model.rs).
        let weights = unsafe { VarBuilder::from_mmaped_safetensors(&[folder.join("model.safetensors")], whisper::DTYPE, &Device::Cpu).map_err(text_of)? };
        let words = Decoder::load(weights.pp("model.decoder"), &configuration).map_err(text_of)?;
        let sound = Whisper::load(&weights, configuration.clone()).map_err(text_of)?.encoder; // Its own decoder is let go.
        let id = |token: &str| tokenizer.token_to_id(token).ok_or_else(|| format!("the tokenizer has no {token}"));
        let mut start = vec![id("<|startoftranscript|>")?];
        // The English models take no language.
        if !folder.to_string_lossy().ends_with(".en") {
            start.push(id(&format!("<|{language}|>"))?);
            start.push(id("<|transcribe|>")?);
        }
        start.push(id("<|notimestamps|>")?);
        let end = id("<|endoftext|>")?;
        let none = ["<|nospeech|>", "<|nocaptions|>"].iter().find_map(|token| tokenizer.token_to_id(token));
        let mel = MEL.chunks_exact(4).map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).collect();
        Ok(Ear { sound, words, configuration, tokenizer, mel, start, end, none })
    }

    /// Writes down what is said in `pcm` (16 kilohertz mono). Gives "" when it is not speech.
    pub fn hear(&mut self, pcm: &[f32]) -> Result<String, String> {
        let seconds = pcm.len() as f64 / RATE as f64;
        let mel = audio::pcm_to_mel(&self.configuration, pcm, &self.mel);
        let frame_count = mel.len() / self.configuration.num_mel_bins;
        let mel = Tensor::from_vec(mel, (1, self.configuration.num_mel_bins, frame_count), &Device::Cpu).map_err(text_of)?;
        // Look at the phrase and a bit of silence, not at the whole 30 seconds: four times faster. An even count of frames.
        let want = (((seconds + 1.0).max(LEAST_SECONDS) * 100.0) as usize).min(frame_count) & !1;
        let encoded = self.sound.forward(&mel.narrow(2, 0, want).map_err(text_of)?, true).map_err(text_of)?;
        self.words.begin(&encoded).map_err(text_of)?;
        let mut tokens = self.start.clone();
        let (mut sure, mut none) = (0.0f64, 0.0f32);
        // Speech has at most some eight tokens a second: more is Whisper talking to itself.
        for step_index in 0..(seconds * 8.0) as usize + 24 {
            let new = if step_index == 0 { &tokens[..] } else { &tokens[tokens.len() - 1..] };
            let scores = self.words.step(new).map_err(text_of)?;
            let at = |position: usize| -> Result<Vec<f32>, String> {
                scores.get(position).and_then(|logits| candle_nn::ops::softmax(&logits, 0)).and_then(|probabilities| probabilities.to_vec1()).map_err(text_of)
            };
            if step_index == 0 {
                none = self.none.map_or(Ok(0.0), |no_speech_token| at(0).map(|probabilities| probabilities[no_speech_token as usize]))?;
            }
            let probabilities = at(new.len() - 1)?;
            let (best, confidence) = probabilities.iter().enumerate().max_by(|first, second| first.1.total_cmp(second.1)).map_or((self.end, 1.0), |(token, probability)| (token as u32, *probability));
            sure += (confidence.max(1e-9) as f64).ln();
            if best == self.end {
                break;
            }
            tokens.push(best);
        }
        let said = &tokens[self.start.len()..];
        let sure = sure / (said.len() + 1) as f64;
        if sure < -1.0 || (none > 0.6 && sure < -0.4) {
            return Ok(String::new());
        }
        Ok(clean(&self.tokenizer.decode(said, true).map_err(text_of)?))
    }
}

/// Takes out what repeats (three times the same words in a row are said once), and gives "" when no letter is left.
///
/// Why: Whisper can loop on music and noise.
pub fn clean(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    let mut word_index = 0;
    while word_index < words.len() {
        let mut skip = 0;
        for run_length in 1..=((words.len() - word_index) / 3).min(12) {
            let times = (1..).take_while(|repeat| words.get(word_index + repeat * run_length..word_index + (repeat + 1) * run_length) == Some(&words[word_index..word_index + run_length])).count() + 1;
            if times >= 3 {
                out.extend(&words[word_index..word_index + run_length]);
                skip = times * run_length;
                break;
            }
        }
        if skip == 0 {
            out.push(words[word_index]);
            skip = 1;
        }
        word_index += skip;
    }
    if out.iter().any(|word| word.chars().any(char::is_alphanumeric)) { out.join(" ") } else { String::new() }
}

/// Makes the pool that one Whisper thinks in: at most `most` threads and half the cores, at a low priority.
///
/// Why: the audio of the Tap goes first; a caption can be a bit late. Each recognizer has a pool of its own, so that no
/// one waits for another.
pub fn pool(most: usize) -> Option<rayon::ThreadPool> {
    let thread_count = std::thread::available_parallelism().map_or(2, |cores| cores.get() / 2).clamp(1, most.max(1));
    rayon::ThreadPoolBuilder::new().num_threads(thread_count).thread_name(|thread_index| format!("whisper-{thread_index}"))
        .start_handler(|_| {
            #[cfg(target_os = "linux")]
            // SAFETY: only this thread's own priority (who 0 = the calling thread on Linux).
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 5);
            }
        })
        .build().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_repeats_is_said_once() {
        assert_eq!(clean(" And so my fellow. And so my fellow. And so my fellow."), "And so my fellow.");
        assert_eq!(clean("no no that is fine"), "no no that is fine");
        assert_eq!(clean(" ... . "), "");
    }

    /// The time of each size of phrase: as hears_speech, with the test name `how_fast`.
    #[test]
    #[ignore]
    fn how_fast() {
        let mut ear = Ear::load(std::path::Path::new(&std::env::var("WBS_WHISPER").unwrap()), "en").unwrap();
        let wav = std::fs::read(std::env::var("WBS_SPEECH").unwrap()).unwrap();
        let pcm: Vec<f32> = wav[44..].chunks_exact(2).map(|sample_bytes| i16::from_le_bytes([sample_bytes[0], sample_bytes[1]]) as f32 / 32768.0).collect();
        let thread_pool = pool(std::env::var("WBS_THREADS").ok().and_then(|threads_text| threads_text.parse().ok()).unwrap_or(THREADS)).unwrap();
        for (from, to) in [(0.0, 2.2), (3.2, 4.6), (5.2, 7.8), (8.0, 11.0), (0.0, 11.0)] {
            let started = std::time::Instant::now();
            let heard = thread_pool.install(|| ear.hear(&pcm[(from * 16000.0) as usize..((to * 16000.0) as usize).min(pcm.len())])).unwrap();
            eprintln!("{:.1} s said, {:?}: {heard}", to - from, started.elapsed());
        }
    }

    /// The decoder with a memory gives the same scores as candle's, which has none: needs WBS_WHISPER.
    #[test]
    #[ignore]
    fn the_memory_changes_nothing() {
        use candle_core::IndexOp;
        let folder = std::path::PathBuf::from(std::env::var("WBS_WHISPER").unwrap());
        let configuration: Config = serde_json::from_str(&std::fs::read_to_string(folder.join("config.json")).unwrap()).unwrap();
        let weights = unsafe { VarBuilder::from_mmaped_safetensors(&[folder.join("model.safetensors")], whisper::DTYPE, &Device::Cpu).unwrap() };
        let (mut old, mut new) = (Whisper::load(&weights, configuration.clone()).unwrap(), Decoder::load(weights.pp("model.decoder"), &configuration).unwrap());
        let sound = Tensor::randn(0f32, 1.0, (1, 300, configuration.d_model), &Device::Cpu).unwrap();
        let tokens = [50257u32, 50362, 843, 523, 616, 5891];
        new.begin(&sound).unwrap();
        new.step(&tokens[..2]).unwrap();
        for word_index in 2..tokens.len() {
            let new_scores = new.step(&tokens[word_index..word_index + 1]).unwrap().i(0).unwrap();
            let word_ids = Tensor::new(&tokens[..word_index + 1], &Device::Cpu).unwrap().unsqueeze(0).unwrap();
            let output = old.decoder.forward(&word_ids, &sound, true).unwrap();
            let old_scores = old.decoder.final_linear(&output.i((..1, word_index..word_index + 1)).unwrap()).unwrap().i((0, 0)).unwrap();
            let far = (new_scores - old_scores).unwrap().abs().unwrap().max(0).unwrap().to_scalar::<f32>().unwrap();
            assert!(far < 0.02, "word {word_index}: {far}");
        }
    }

    /// The real model on real speech: `WBS_WHISPER=<model folder> WBS_SPEECH=<16 kilohertz mono 16-bit wav> cargo test … -- --ignored`.
    #[test]
    #[ignore]
    fn hears_speech() {
        let mut ear = Ear::load(std::path::Path::new(&std::env::var("WBS_WHISPER").unwrap()), "en").unwrap();
        let wav = std::fs::read(std::env::var("WBS_SPEECH").unwrap()).unwrap();
        let pcm: Vec<f32> = wav[44..].chunks_exact(2).map(|sample_bytes| i16::from_le_bytes([sample_bytes[0], sample_bytes[1]]) as f32 / 32768.0).collect();
        let started = std::time::Instant::now();
        let text = pool(THREADS).unwrap().install(|| ear.hear(&pcm)).unwrap();
        eprintln!("{:?}: {text}", started.elapsed());
        assert!(text.to_lowercase().contains("ask what you can do for your country"), "{text}");
        assert_eq!(ear.hear(&vec![0.0; RATE * 3]).unwrap(), "", "silence says nothing");
    }
}
