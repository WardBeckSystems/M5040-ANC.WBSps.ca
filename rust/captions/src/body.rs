// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The typed POST /api/captions body and its parse (XTM.WBSps.ca#22).
//!
//! Why: the face sends this body; its JSON (JavaScript Object Notation) Schema (`rust/schema/captions-post.schema.json`) gives the face its type. The
//! whole body is read before anything changes, so a bad key changes nothing.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value};
use wbs_speech::{LANGUAGES, SIZES};

/// The POST /api/captions body.
#[derive(Serialize, JsonSchema, Debug, PartialEq, Clone, Default)]
pub struct CaptionsPost {
    /// The captioner on or off. On for the first time: the model is downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable: Option<bool>,
    /// The captions to the network (ST 2110-40) too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send: Option<bool>,
    /// The MXL (Media eXchange Layer) flow of the input ("" for none).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "src")]
    pub source: Option<String>,
    /// The model: tiny, base or small.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// The language that is spoken.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lang")]
    pub language: Option<String>,
    /// Take the rows away.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
}

/// Reads a POST body, whole, before anything changes.
pub fn parse(fields: &Map<String, Value>) -> Result<CaptionsPost, String> {
    let flag = |key: &str| fields.get(key).map(|value| value.as_bool().ok_or(format!("{key} must be true or false"))).transpose();
    let text = |key: &str| fields.get(key).map(|value| value.as_str().map(str::to_string).ok_or(format!("{key} must be a text"))).transpose();
    let one = |key: &str, of: &[&str]| match text(key)? {
        Some(chosen) if !of.contains(&chosen.as_str()) => Err(format!("{key} must be one of {}", of.join(", "))),
        chosen => Ok(chosen),
    };
    Ok(CaptionsPost { enable: flag("enable")?, send: flag("send")?, source: text("src")?, size: one("size", &SIZES)?, language: one("lang", &LANGUAGES)?, clear: flag("clear")? })
}
