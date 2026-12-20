// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The API of the M5040C: GET and POST /api/captions, and the device (GET /api/plugins).
//!
//! Why a separate file: the API reads and changes the state, but touches no audio. Used by: lib.rs, plugin.rs.

use crate::body::{parse, CaptionsPost};
use crate::{save, send, st, types, Caps, AUDIO_FLOW, GEN};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use wbs_plugin::services;
use wbs_rackio::lock;
use wbs_speech::{model::Model, LANGUAGES, SIZES};

/// Gives unix seconds as UTC hh:mm:ss. Why: the face and the chart show when a row was said.
fn tc(at: f64) -> String {
    let s = at.max(0.0) as u64 % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Gives the state for GET /api/captions.
pub fn status() -> Value {
    let mxl = services::mxl_sdk().sdk_loaded();
    let mut g = lock(st());
    g.purge(wbs_common::now_f64());
    serde_json::to_value(reply(&g, mxl)).unwrap_or(Value::Null)
}

/// Gives the typed reply of state `g`.
pub(crate) fn reply(g: &Caps, mxl: bool) -> types::Captions {
    let ms = |x: f64| (x * 1000.0).round() / 1000.0;
    types::Captions {
        id: "ACC-40".into(),
        now_ms: (wbs_common::now_f64() * 1000.0).round(),
        enable: g.enable,
        send: g.send,
        src: g.src.clone(),
        src_label: g.src_label.clone(),
        channels: g.channels,
        rate: g.rate,
        dbfs: if g.enable && g.peak > 1e-6 { (200.0 * (g.peak as f64).log10()).round() / 10.0 } else { -120.0 },
        state: g.state,
        progress: ms(g.progress.clamp(0.0, 1.0)),
        size: g.size.clone(),
        models: SIZES.iter().map(|s| { let m = Model::of(s, &g.lang); types::CaptionModel { size: (*s).into(), mb: (m.bytes / 1_000_000) as u32, here: m.here() } }).collect(),
        lang: g.lang.clone(),
        langs: LANGUAGES.iter().map(|s| (*s).into()).collect(),
        lag_s: (g.lag_s * 10.0).round() / 10.0,
        dropped: g.dropped,
        audio_flow: AUDIO_FLOW.into(),
        anc_flow: g.anc_flow.clone(),
        dest: send::dest_text(),
        sent: g.sent,
        refused: wbs_common::profile::refuse_transmit().map(|s| s.to_string()).unwrap_or_default(),
        mxl,
        rows: g.rows.iter().map(|r| types::CaptionRow { seq: r.seq, at: ms(r.at), end: ms(r.end), heard: ms(r.heard), tc: tc(r.at), text: r.text.clone() }).collect(),
        error: if g.error.is_empty() { g.anc_error.clone() } else { g.error.clone() },
    }
}

/// Gives the M5040C as a device: one input, the audio sent on and the captions.
pub fn devices() -> Vec<wbs_plugin::Device> {
    let g = lock(st());
    vec![wbs_plugin::Device {
        id: "acc40".into(),
        label: "M5040C".into(),
        kind: "captions".into(),
        on: g.enable,
        writes: std::iter::once(AUDIO_FLOW.to_string()).chain((!g.anc_flow.is_empty()).then(|| g.anc_flow.clone())).collect(),
        reads: (!g.src.is_empty()).then(|| g.src.clone()).into_iter().collect(),
        endpoints: vec!["/api/captions".into()],
        extra: json!({"model": Model::of(&g.size, &g.lang).name(), "send": g.send, "dest": send::dest_text()}),
    }]
}

/// Does one POST /api/captions, saves the settings and answers with the state.
pub fn post(d: &Map<String, Value>) -> Result<Value, String> {
    let b = parse(d)?;
    if b.send == Some(true) {
        if let Some(why) = wbs_common::profile::refuse_transmit() {
            return Err(why.to_string());
        }
    }
    apply(&mut lock(st()), b);
    save();
    send::announce();
    Ok(status())
}

/// Applies a typed body to state `g`. A change of ENABLE, the input, the model or the language starts the threads again.
pub(crate) fn apply(g: &mut Caps, b: CaptionsPost) {
    let mut again = false;
    let mut put = |at: &mut String, to: Option<String>| if let Some(v) = to.filter(|v| v != at) { *at = v; again = true; };
    let src = g.src.clone();
    put(&mut g.src, b.src);
    put(&mut g.size, b.size);
    put(&mut g.lang, b.lang);
    if g.src != src {
        (g.src_label, g.channels, g.rate, g.peak) = (String::new(), 0, 0, 0.0);
    }
    if let Some(on) = b.enable.filter(|on| *on != g.enable) {
        g.enable = on;
        again = true;
    }
    if let Some(on) = b.send {
        g.send = on;
    }
    if b.clear == Some(true) {
        g.rows.clear();
        g.dropped = 0;
    }
    if again {
        (g.error, g.anc_error) = (String::new(), String::new());
        GEN.fetch_add(1, Ordering::AcqRel);
    }
}
