// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040C, the ANC (ancillary data) closed captioner (MOIP (Media over Internet Protocol) → ANC of the XTM (Ward-Beck XTM console)): audio in, closed captions out.
//!
//! The user asked for it (user, 2026-12-14: "voice to text recognition over time", "build a rust audio to closed
//! captions", "I would like to use an open source voice to text library in rust", "these can be a bit delayed", "they
//! can fade in on the time line as anc receptions with the time stamp", "a loudness anc overlay").
//!
//! ```text
//!   INPUT (an MXL (Media eXchange Layer) flow) ─► hear.rs: 16 kilohertz mono ─► phrases ─► speech_to_text.rs: Whisper ─► rows of 32 characters
//!        └► wbs-captions-audio (the same audio, sent on)                                   │
//!   ANC: send.rs: each row as a timed record (50 / 02, TIME = when it was said) and as CEA-608 (61 / 01)
//!        ├► an MXL data flow (video/smpte291), always while it is on, and read back: that is a reception
//!        └► ST 2110-40 to 239.40.<octet 4>.3:5040 while SEND is on, announced over SAP (Session Announcement Protocol)
//! ```
//!
//! The recognizer is OpenAI's open-source Whisper on candle (Hugging Face), all in Rust. It runs on this machine: no
//! audio leaves it. The model is fetched once, when the captioner is first switched on (wbs-speech model.rs).
//!
//! The intercom is not its job: each turret, panel and line has a C303 of its own (Captioner.WBSps.ca). Both are built
//! on the library wbs-speech (rust/speech).
//!
//! The rows are kept for five minutes (the analyzers' rule), in memory only: no transcript goes to the disk or the log.
//!
//! ```text
//! GET  /api/captions
//! POST /api/captions `{enable?, send?, src?, size?, lang?, clear?}` (`src`: the source, `lang`: the language)
//! ```
//!
//! Why a crate of its own beside wbs-anc: the recognizer is large and runs in its own process (host/racks.toml).

mod api;
#[cfg(test)]
mod api_tests;
/// The POST body and its check.
pub mod body;
mod hear;
mod plugin;
mod send;
mod speech_to_text;
/// The GET reply.
pub mod types;
pub use api::{devices, post, status};
pub use plugin::plug;

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, OnceLock};
use wbs_rackio::lock;
use wbs_speech::{cut, rows::timed};

/// The MXL flow of the audio sent on. Why: the API (Application Programming Interface), the worker and the path must agree.
pub const AUDIO_FLOW: &str = "wbs-captions-audio";
/// The input of a new captioner: the bus that the XTM's meters listen to. Why: the rows then stand under the same
/// sound on the loudness chart.
pub const MAIN: &str = "wbs-flow-master-stereo";
/// The seconds that a row is kept. Why: no analyzer keeps more than five minutes (user, 2026-12-05).
pub const KEEP_SECONDS: f64 = 300.0;

/// One caption row: when it was said, when it came back as ANC (0: not yet), and the text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub sequence: u32,
    pub at: f64,
    pub end: f64,
    pub heard: f64,
    pub text: String,
}

/// The state of the captioner. Why: the API and the three threads share it under one lock.
pub(crate) struct CaptionerState {
    pub enable: bool,
    pub send: bool,
    pub source: String,
    pub size: String,
    pub language: String,
    // live
    pub source_label: String,
    pub channels: usize,
    pub rate: u32,
    pub peak: f32,
    pub state: types::State,
    pub progress: f64,
    pub error: String,
    pub lag_seconds: f64,
    pub dropped: u64,
    pub rows: VecDeque<Row>,
    pub last_sequence: u32,
    pub anc_flow: String,
    pub anc_error: String,
    pub sent: u64,
}

impl Default for CaptionerState {
    fn default() -> CaptionerState {
        CaptionerState {
            enable: false, send: false, source: MAIN.into(), size: "base".into(), language: "en".into(), source_label: String::new(), channels: 0, rate: 0,
            peak: 0.0, state: types::State::Off, progress: 0.0, error: String::new(), lag_seconds: 0.0, dropped: 0, rows: VecDeque::new(),
            last_sequence: 0, anc_flow: String::new(), anc_error: String::new(), sent: 0,
        }
    }
}

impl CaptionerState {
    /// Drops the rows older than five minutes. Why: the rule holds also while nothing is said.
    pub fn purge(&mut self, now: f64) {
        while self.rows.front().is_some_and(|row| now - row.end > KEEP_SECONDS) {
            self.rows.pop_front();
        }
    }
    /// Adds the rows of one phrase said from `at` to `end`, and gives them. Why: the sender takes them.
    pub fn say(&mut self, at: f64, end: f64, text: &str) -> Vec<Row> {
        let mut out = Vec::new();
        for (at, end, text) in timed(at, end, text) {
            self.last_sequence = self.last_sequence.wrapping_add(1);
            let row = Row { sequence: self.last_sequence, at, end, heard: 0.0, text };
            self.rows.push_back(row.clone());
            out.push(row);
        }
        out
    }
}

/// A phrase of the INPUT for the recognizer. `gen` tells if it is still the same input.
pub(crate) struct Job {
    pub generation: u64,
    pub phrase: cut::Phrase,
}

/// Gives the state of the captioner.
pub(crate) fn state() -> &'static Mutex<CaptionerState> {
    static STATE: OnceLock<Mutex<CaptionerState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(CaptionerState::default()))
}
/// Counts up at each change of the input, the model or ENABLE. Why: the threads begin again when it changes.
pub(crate) static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Tells if it transmits to the network now (None: the state is busy). Why: demand keeps the Tap awake for it.
pub(crate) fn sending() -> Option<bool> {
    state().try_lock().ok().map(|captioner| captioner.enable && captioner.send)
}

/// Gives the path of captions.json, beside the Tap's log.
fn file() -> std::path::PathBuf {
    wbs_log::log_path().with_file_name("captions.json")
}

/// Saves the settings (never the text). Why: they stay after a restart of the Tap.
pub(crate) fn save() {
    let settings = { let captioner = lock(state()); json!({"enable": captioner.enable, "send": captioner.send, "src": captioner.source, "size": captioner.size, "lang": captioner.language}) };
    if let Err(error) = std::fs::write(file(), settings.to_string()) {
        wbs_log::warn("captions", &format!("could not save {}: {error}", file().display()));
    }
}

/// Brings back the settings and starts the threads. Why: the plugin calls it once.
pub fn start() {
    if let Some(Value::Object(settings)) = std::fs::read_to_string(file()).ok().and_then(|text| serde_json::from_str(&text).ok()) {
        if let Ok(body) = body::parse(&settings) {
            api::apply(&mut lock(state()), body);
        }
    }
    // The record's number starts from the clock. Why: a receiver drops a number that it has seen.
    lock(state()).last_sequence = wbs_common::now_seconds() as u32;
    let (phrase_sender, phrase_receiver) = std::sync::mpsc::sync_channel(32);
    let spawn = |name: &str, work: Box<dyn FnOnce() + Send>| { let _ = std::thread::Builder::new().name(name.into()).spawn(work); };
    spawn("captions-hear", Box::new(move || hear::run(phrase_sender)));
    spawn("captions-stt", Box::new(move || speech_to_text::run(phrase_receiver)));
    spawn("captions-anc", Box::new(send::run));
}
