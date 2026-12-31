// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Plugs the M5040C into the Tap: /api/captions, the device, the parameters and the signal path of its audio.

use wbs_plugin::reply::loads_object;
use wbs_plugin::{json_reply, Plugin, RouteResult};

/// The M5040C plugin. Why: the Tap host routes /api/captions to it.
struct CaptionsPlugin;

impl Plugin for CaptionsPlugin {
    wbs_plugin::endpoints!();
    fn name(&self) -> &'static str {
        "captions"
    }
    fn devices(&self) -> Vec<wbs_plugin::Device> {
        crate::devices()
    }
    /// Answers GET /api/captions.
    fn get(&self, path: &str, _query: &str) -> Option<RouteResult> {
        (path == "/api/captions").then(|| Ok(json_reply(&crate::status())))
    }
    /// Answers POST /api/captions.
    fn post(&self, path: &str, body: &str) -> Option<RouteResult> {
        (path == "/api/captions").then(|| loads_object(body).and_then(|fields| crate::post(&fields)).map(|reply| json_reply(&reply)))
    }
}

/// Plugs the M5040C into the host, and starts it 3 seconds later, when the MXL (Media eXchange Layer) engine is up.
pub fn plug() {
    wbs_plugin::register(&CaptionsPlugin);
    wbs_plugin::path::provide(hop);
    wbs_plugin::shape::declare(&APP);
    wbs_plugin::params::declare(params());
    // A transmitter that is on works with no page open (SEND); else the captioner sleeps with the Tap.
    wbs_common::demand::provide("captions", crate::sending);
    wbs_plugin::spawn_named("captions-start", || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        crate::start();
    });
}

/// Gives the signal path of the audio sent on. Why: the path view of the XTM (Ward-Beck XTM console) explains where each flow comes from.
fn hop(flow: &str) -> Option<wbs_plugin::path::Hop> {
    use wbs_plugin::path::Hop;
    if flow != crate::AUDIO_FLOW {
        return None;
    }
    let status = crate::status();
    let hop = Hop::new().flow(status["src"].as_str().unwrap_or("")).step("M5040C: the input, as it came in".to_string());
    Some(if status["enable"].as_bool().unwrap_or(false) { hop } else { hop.idle() })
}

/// Gives the parameters for the registry: captions/…. Why: IS-12, the API (Application Programming Interface) card and LOGIC read and set them.
pub fn params() -> Vec<wbs_plugin::params::Parameter> {
    use wbs_plugin::params::Parameter;
    const MODULE: &str = "captions";
    const ENDPOINT: &str = "/api/captions";
    vec![
        Parameter::boolean(MODULE, "captions/enable", "M5040C · CAPTION").read(ENDPOINT, "/enable").write(ENDPOINT, r#"{"enable": $v}"#),
        Parameter::boolean(MODULE, "captions/send", "M5040C · SEND").read(ENDPOINT, "/send").write(ENDPOINT, r#"{"send": $v}"#).on_air(),
        Parameter::text(MODULE, "captions/src", "M5040C · INPUT").read(ENDPOINT, "/src").write(ENDPOINT, r#"{"src": $v}"#),
    ]
}

#[cfg(test)]
mod tests {
    use crate::{api, body::CaptionsPost, state, AUDIO_FLOW};
    use wbs_plugin::path::Input;
    use wbs_rackio::lock;

    /// The SDP (Session Description Protocol) contract (host/tests/sdp_paths.rs): the path of the audio sent on follows the INPUT and ENABLE.
    #[test]
    fn the_path_follows_its_source() {
        let set = |body: CaptionsPost| api::apply(&mut lock(state()), body);
        assert_eq!(super::hop("wbs-other"), None, "not one of its flows");
        set(CaptionsPost { source: Some("wbs-test-a".into()), enable: Some(true), ..Default::default() });
        let first_hop = super::hop(AUDIO_FLOW).unwrap();
        assert_eq!(first_hop.inputs, vec![Input::Flow("wbs-test-a".into())], "{first_hop:?}");
        assert!(!first_hop.idle, "ENABLE on: live");
        set(CaptionsPost { source: Some("wbs-test-b".into()), ..Default::default() });
        let second_hop = super::hop(AUDIO_FLOW).unwrap();
        assert_eq!(second_hop.inputs, vec![Input::Flow("wbs-test-b".into())], "the new INPUT: {second_hop:?}");
        assert_ne!(first_hop, second_hop);
        set(CaptionsPost { enable: Some(false), ..Default::default() });
        assert!(super::hop(AUDIO_FLOW).unwrap().idle, "ENABLE off: idle");
        set(CaptionsPost { source: Some(String::new()), ..Default::default() });
        assert!(super::hop(AUDIO_FLOW).unwrap().inputs.is_empty(), "the INPUT taken: no input");
    }
}

/// The M5040C, as it declares itself (plugin/src/shape.rs): its one flow, the audio that it hears.
///
/// Why: each application that makes MXL flows declares its name, model and domain (the SDP contract).
static APP: wbs_plugin::shape::App = wbs_plugin::shape::App {
    name: "CAPTIONS",
    model: "M5040C",
    domain: wbs_plugin::shape::Domain::Captioning,
    flows: &[crate::AUDIO_FLOW],
};

#[cfg(test)]
mod shape_tests {
    /// Its flows are known by its application.
    #[test]
    fn it_declares_itself() {
        wbs_plugin::shape::declare(&super::APP);
        let application = wbs_plugin::shape::app_of(crate::AUDIO_FLOW).expect("the M5040C's audio");
        assert_eq!((application.name, application.domain), ("CAPTIONS", wbs_plugin::shape::Domain::Captioning));
    }
}
