// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The API (Application Programming Interface) of the M5040C: GET and POST /api/captions, and the device (GET /api/plugins).
//!
//! Why a separate file: the API reads and changes the state, but touches no audio. Used by: lib.rs, plugin.rs.

use crate::body::{parse, CaptionsPost};
use crate::{save, send, state, types, CaptionerState, AUDIO_FLOW, GENERATION};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use wbs_plugin::services;
use wbs_rackio::lock;
use wbs_speech::{model::Model, LANGUAGES, SIZES};

/// Gives unix seconds as UTC (Coordinated Universal Time) hours:minutes:seconds. Why: the face and the chart show when a row was said.
fn time_of_day(at: f64) -> String {
    let seconds_of_day = at.max(0.0) as u64 % 86_400;
    format!("{:02}:{:02}:{:02}", seconds_of_day / 3600, seconds_of_day / 60 % 60, seconds_of_day % 60)
}

/// Gives the state for GET /api/captions.
pub fn status() -> Value {
    let mxl = services::mxl_sdk().sdk_loaded();
    let mut captioner = lock(state());
    captioner.purge(wbs_common::now_seconds());
    serde_json::to_value(reply(&captioner, mxl)).unwrap_or(Value::Null)
}

/// Gives the typed reply of state `g`.
pub(crate) fn reply(captioner: &CaptionerState, mxl: bool) -> types::Captions {
    let to_milliseconds = |value: f64| (value * 1000.0).round() / 1000.0;
    types::Captions {
        id: "ACC-40".into(),
        now_milliseconds: (wbs_common::now_seconds() * 1000.0).round(),
        enable: captioner.enable,
        send: captioner.send,
        source: captioner.source.clone(),
        source_label: captioner.source_label.clone(),
        channels: captioner.channels,
        rate: captioner.rate,
        dbfs: if captioner.enable && captioner.peak > 1e-6 { (200.0 * (captioner.peak as f64).log10()).round() / 10.0 } else { -120.0 },
        state: captioner.state,
        progress: to_milliseconds(captioner.progress.clamp(0.0, 1.0)),
        size: captioner.size.clone(),
        models: SIZES.iter().map(|size| { let model = Model::of(size, &captioner.language); types::CaptionModel { size: (*size).into(), megabytes: (model.bytes / 1_000_000) as u32, here: model.here() } }).collect(),
        language: captioner.language.clone(),
        languages: LANGUAGES.iter().map(|language| (*language).into()).collect(),
        lag_seconds: (captioner.lag_seconds * 10.0).round() / 10.0,
        dropped: captioner.dropped,
        audio_flow: AUDIO_FLOW.into(),
        anc_flow: captioner.anc_flow.clone(),
        destination: send::destination_text(),
        sent: captioner.sent,
        refused: wbs_common::profile::refuse_transmit().map(|reason| reason.to_string()).unwrap_or_default(),
        mxl,
        rows: captioner.rows.iter().map(|row| types::CaptionRow { sequence: row.sequence, at: to_milliseconds(row.at), end: to_milliseconds(row.end), heard: to_milliseconds(row.heard), time_of_day: time_of_day(row.at), text: row.text.clone() }).collect(),
        error: if captioner.error.is_empty() { captioner.anc_error.clone() } else { captioner.error.clone() },
    }
}

/// Gives the M5040C as a device: one input, the audio sent on and the captions.
pub fn devices() -> Vec<wbs_plugin::Device> {
    let captioner = lock(state());
    vec![wbs_plugin::Device {
        id: "acc40".into(),
        label: "M5040C".into(),
        kind: "captions".into(),
        on: captioner.enable,
        writes: std::iter::once(AUDIO_FLOW.to_string()).chain((!captioner.anc_flow.is_empty()).then(|| captioner.anc_flow.clone())).collect(),
        reads: (!captioner.source.is_empty()).then(|| captioner.source.clone()).into_iter().collect(),
        endpoints: vec!["/api/captions".into()],
        extra: json!({"model": Model::of(&captioner.size, &captioner.language).name(), "send": captioner.send, "dest": send::destination_text()}),
    }]
}

/// Does one POST /api/captions, saves the settings and answers with the state.
pub fn post(fields: &Map<String, Value>) -> Result<Value, String> {
    let body = parse(fields)?;
    if body.send == Some(true) {
        if let Some(why) = wbs_common::profile::refuse_transmit() {
            return Err(why.to_string());
        }
    }
    apply(&mut lock(state()), body);
    save();
    send::announce();
    Ok(status())
}

/// Applies a typed body to state `g`. A change of ENABLE, the input, the model or the language starts the threads again.
pub(crate) fn apply(captioner: &mut CaptionerState, body: CaptionsPost) {
    let mut again = false;
    let mut put = |at: &mut String, to: Option<String>| if let Some(value) = to.filter(|candidate| candidate != at) { *at = value; again = true; };
    let previous_source = captioner.source.clone();
    put(&mut captioner.source, body.source);
    put(&mut captioner.size, body.size);
    put(&mut captioner.language, body.language);
    if captioner.source != previous_source {
        (captioner.source_label, captioner.channels, captioner.rate, captioner.peak) = (String::new(), 0, 0, 0.0);
    }
    if let Some(on) = body.enable.filter(|on| *on != captioner.enable) {
        captioner.enable = on;
        again = true;
    }
    if let Some(on) = body.send {
        captioner.send = on;
    }
    if body.clear == Some(true) {
        captioner.rows.clear();
        captioner.dropped = 0;
    }
    if again {
        (captioner.error, captioner.anc_error) = (String::new(), String::new());
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
}
