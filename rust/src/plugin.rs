// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The plugin that connects ANC (ancillary data) to the Tap host: the route /api/anc, the devices and the parameters.
//!
//! Why a separate file: the host contract (wbs_plugin::Plugin) is one job, apart from the generator and the
//! receiver. Used by lib.rs (plug() is re-exported) and by the Tap host, which calls plug().

use wbs_plugin::reply::{loads_object, refused};
use wbs_plugin::{json_reply, Plugin, RouteResult};

/// The ANC plugin. Why: the host calls its methods for each request and at the start.
struct AncPlugin;

impl Plugin for AncPlugin {
    wbs_plugin::endpoints!();
    fn name(&self) -> &'static str {
        "anc"
    }
    fn devices(&self) -> Vec<wbs_plugin::Device> {
        crate::devices()
    }
    fn start(&self) {
        // When the install profile changes transmit, withdraw or make again the generator's and the chat room's announcements. The sender
        // loop follows the profile without help.
        wbs_common::profile::on_change(|old, new| {
            if old.transmit != new.transmit {
                crate::announce();
            }
        });
        crate::start();
    }
    fn get(&self, path: &str, query: &str) -> Option<RouteResult> {
        if path == "/api/anc/panels" {
            let one = query.split('&').find_map(|pair| pair.strip_prefix("panel=")).unwrap_or_default();
            return Some(crate::panels::json(one).map(|reply| json_reply(&reply)));
        }
        if path == "/api/scte" {
            return Some(Ok(json_reply(&crate::scte_status())));
        }
        (path == "/api/anc").then(|| Ok(json_reply(&crate::status())))
    }
    fn post(&self, path: &str, body: &str) -> Option<RouteResult> {
        if path == "/api/scte" {
            return Some((|| {
                let fields = loads_object(body)?;
                if let Some(why) = wbs_common::profile::refuse_transmit().filter(|_| crate::scte_would_start(&fields)) {
                    return Ok(refused(&why));
                }
                let reply = crate::scte_post(&fields)?;
                // the listener's place and the connection's injector stay after a restart (store.rs)
                if fields.contains_key("listener") || fields.contains_key("connection") {
                    crate::store::save();
                }
                Ok(json_reply(&reply))
            })());
        }
        (path == "/api/anc").then(|| {
            let fields = loads_object(body)?;
            if let Some(why) = wbs_common::profile::refuse_transmit().filter(|_| crate::would_start(&fields)) {
                return Ok(refused(&why));
            }
            crate::post(&fields).map(|reply| json_reply(&reply))
        })
    }
}

/// Registers the ANC plugin and declares its parameters.
///
/// Why: the Tap host calls it once at the start. Without it, /api/anc and the parameters do not exist.
pub fn plug() {
    wbs_plugin::register(&AncPlugin);
    wbs_plugin::params::declare(params());
}

/// Gives the ANC parameters for the registry: anc/….
///
/// Why: IS-07, IS-12, the API (Application Programming Interface) card and LOGIC read and write the rack through these parameters.
pub fn params() -> Vec<wbs_plugin::params::Parameter> {
    use wbs_plugin::params::Parameter;
    const MODULE: &str = "anc";
    const ENDPOINT: &str = "/api/anc";
    let mut parameters = vec![
        Parameter::boolean(MODULE, "anc/gen/enable", "M5040G · SEND").read(ENDPOINT, "/gen/enable").write(ENDPOINT, r#"{"gen": {"enable": $v}}"#).on_air(),
        Parameter::boolean(MODULE, "anc/gen/meta", "M5040G · META").read(ENDPOINT, "/gen/meta").write(ENDPOINT, r#"{"gen": {"meta": $v}}"#),
        Parameter::text(MODULE, "anc/gen/caption", "M5040G · CAPTION").read(ENDPOINT, "/gen/caption").write(ENDPOINT, r#"{"gen": {"caption": $v}}"#).on_air(),
        Parameter::text(MODULE, "anc/gen/text", "M5040G · METADATA (typed; empty = the song)").read(ENDPOINT, "/gen/text").write(ENDPOINT, r#"{"gen": {"text": $v}}"#).on_air(),
        Parameter::boolean(MODULE, "anc/gen/art", "M5040G · ART (moving ASCII art)").read(ENDPOINT, "/gen/art").write(ENDPOINT, r#"{"gen": {"art": $v}}"#),
        Parameter::boolean(MODULE, "anc/gen/meters", "M5040G · METERS (the main meters' L and R)").read(ENDPOINT, "/gen/meters").write(ENDPOINT, r#"{"gen": {"meters": $v}}"#),
        Parameter::boolean(MODULE, "anc/rx/enable", "M5040R · RECEIVE").read(ENDPOINT, "/rx/enable").write(ENDPOINT, r#"{"rx": {"enable": $v}}"#),
        Parameter::text(MODULE, "anc/rx/src", "M5040R · SOURCE").read(ENDPOINT, "/rx/src").write(ENDPOINT, r#"{"rx": {"src": $v}}"#),
        Parameter::boolean(MODULE, "anc/chat/enable", "M5040T · CHAT ON").read(ENDPOINT, "/chat/enable").write(ENDPOINT, r#"{"chat": {"enable": $v}}"#).on_air(),
        Parameter::text(MODULE, "anc/chat/name", "M5040T · MY NAME").read(ENDPOINT, "/chat/name").write(ENDPOINT, r#"{"chat": {"name": $v}}"#),
        Parameter::text(MODULE, "anc/chat/line", "M5040T · SAY (a chat line)").read(ENDPOINT, "/chat/line").write(ENDPOINT, r#"{"chat": {"line": $v}}"#).on_air(),
        Parameter::boolean(MODULE, "anc/chat/mxl", "M5040T · MXL (each talker's lines as an MXL data flow)").read(ENDPOINT, "/chat/mxl").write(ENDPOINT, r#"{"chat": {"mxl": $v}}"#),
    ];
    for (id, name) in crate::panels::names() {
        parameters.push(Parameter::text(MODULE, format!("anc/panel/{id}/source"), format!("{name} · ANC RECEIVER")).read("/api/anc/panels", format!("/panels/{id}/addr")).write(ENDPOINT, format!(r#"{{"panels": {{"{id}": {{"addr": $v}}}}}}"#)));
    }
    parameters
}

#[cfg(test)]
mod tests {
    use wbs_plugin::Plugin;

    #[test]
    fn devices_are_the_generator_the_receiver_and_the_chat_room() {
        let devices = super::AncPlugin.devices();
        let ids: Vec<(&str, &str)> = devices.iter().map(|device| (device.id.as_str(), device.kind.as_str())).collect();
        assert_eq!(ids[..3], [("adg-40", "anc-generator"), ("adr-40", "anc-receiver"), ("adc-40", "anc-chat")]);
        assert_eq!(devices[0].extra["port"], crate::DEFAULT_PORT);
        assert_eq!(devices[1].extra["group"], crate::default_group().to_string());
        assert_eq!(devices[2].extra["group"], crate::chat_group().to_string());
        // Then a receiver for each turret and each panel.
        assert_eq!((ids.len(), ids[3], ids[18], ids[19]), (21, ("anc-stn1", "anc-receiver"), ("anc-pnl8", "anc-receiver"), ("scte-gen", "scte-generator")));
    }
}
