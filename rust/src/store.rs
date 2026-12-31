// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The settings of the generator, the receiver and the chat room in anc.json, beside the Tap's log, and of SCTE (Society of Cable
//! Telecommunications Engineers) 104 over TCP (Transmission Control Protocol): where the listener listens and which injector the connection names.
//!
//! Why a separate file: the save and the load are one job, apart from the generator and the receiver. Used by
//! lib.rs (post() saves, start() loads).

use serde_json::{json, Value};
use std::net::Ipv4Addr;

use crate::chat::{load_json, room, save_json};
use crate::generator::{generator_state, generator_post};
use crate::receiver::receiver_state;
use crate::{lock, DEFAULT_PORT};

/// Gives the path of anc.json, beside the Tap's log. Why: the save and the load use the same file.
fn file() -> std::path::PathBuf {
    wbs_log::log_path().with_file_name("anc.json")
}

/// Writes the settings of the generator and the receiver to anc.json. A failure goes to the log.
///
/// Why: the settings must stay after the Tap restarts. Each POST calls it.
pub(crate) fn save() {
    let settings = {
        let generator = lock(generator_state());
        let receiver = lock(receiver_state());
        let chat = save_json(&lock(room()));
        json!({
            "gen": {"enable": generator.enable, "name": generator.name, "caption": generator.caption, "text": generator.text, "art": generator.art, "meters": generator.meters,
                    "tc": generator.tc, "cc": generator.cc, "meta": generator.meta, "group": generator.group, "port": generator.port},
            "rx": {"enable": receiver.enable, "src": receiver.source, "src_name": receiver.source_name, "group": receiver.group, "port": receiver.port},
            "chat": chat,
            "panels": crate::panels::save_json(),
            "scte": {"listener": crate::scte_listener::saved_json(), "connection": crate::scte_connection::saved_json()},
        })
    };
    if let Err(error) = std::fs::write(file(), serde_json::to_string_pretty(&settings).unwrap_or_default()) {
        wbs_log::warn("anc", &format!("could not save {}: {error}", file().display()));
    }
}

/// Reads anc.json, if it is there, into the generator and the receiver. A bad group or port keeps the default.
///
/// Why: start() must give back the settings of the last run before the threads start.
pub(crate) fn load() {
    if let Some(settings) = std::fs::read_to_string(file()).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) {
        if let Some(generator_settings) = settings["gen"].as_object() {
            let _ = generator_post(generator_settings);
        }
        if let Some(receiver_settings) = settings["rx"].as_object() {
            let mut rr = lock(receiver_state());
            rr.enable = receiver_settings.get("enable").and_then(Value::as_bool).unwrap_or(false);
            rr.source = receiver_settings.get("src").and_then(Value::as_str).unwrap_or_default().into();
            rr.source_name = receiver_settings.get("src_name").and_then(Value::as_str).unwrap_or_default().into();
            if let Some(group) = receiver_settings.get("group").and_then(Value::as_str).filter(|candidate| candidate.parse::<Ipv4Addr>().is_ok()) {
                rr.group = group.into();
            }
            rr.port = receiver_settings.get("port").and_then(Value::as_u64).and_then(|port_number| u16::try_from(port_number).ok()).filter(|candidate| *candidate > 0).unwrap_or(DEFAULT_PORT);
        }
        if settings["chat"].is_object() {
            load_json(&mut lock(room()), &settings["chat"]);
        }
        crate::panels::load_json(&settings["panels"]);
        // where the listener listens and which injector the connection names; neither is started by the file
        crate::scte_listener::load_json(&settings["scte"]["listener"]);
        crate::scte_connection::load_json(&settings["scte"]["connection"]);
    }
}
