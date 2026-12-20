// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Speech to text on this machine (crate wbs-speech): what each captioner of the Tap is built from.
//!
//! - cut.rs: audio to 16 kilohertz mono, cut into phrases with their times.
//! - model.rs: the Whisper models on the disk and their one download.
//! - whisper.rs, decoder.rs: OpenAI's Whisper on candle. Each `Ear` is a model of its own: it shares nothing.
//! - rows.rs: the rows of a caption (CEA-608).
//!
//! Why a library: the M5040C (wbs-captions) and the C303 (Captioner.WBSps.ca) are two plugins, and a plugin never
//! depends on another plugin (Tap host/tests/modular.rs).

pub mod cut;
mod decoder;
pub mod model;
pub mod rows;
pub mod whisper;

/// The model sizes, and the languages that the faces offer (Whisper's own codes).
pub const SIZES: [&str; 3] = ["tiny", "base", "small"];
pub const LANGUAGES: [&str; 12] = ["en", "fr", "es", "de", "it", "pt", "nl", "sv", "pl", "uk", "ja", "zh"];
