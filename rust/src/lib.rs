// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! ANC (ancillary data): SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 ancillary data, sent and received. The XTM (Ward-Beck XTM console) shows it as the MOIP (Media over Internet Protocol) → ANC rack.
//!
//! Why: the user asked for it (user, 2026-12-11: "an AnC data receiver module … and an anc data generator that
//! generates a meta data payload over SMPTE ST 2110-40 payloads").
//!
//! This file holds the shared constants, the API (Application Programming Interface), the devices list and the start. Other files:
//! - generator.rs: the M5040G generator.
//! - receiver.rs: the M5040R receiver.
//! - chat.rs: the M5040T ANC chat room (ANC.WBSps.ca#1).
//! - panels.rs: the receivers of the turrets and the panels of the intercom (M7886, M7880) and their replies.
//! - store.rs: the settings in anc.json.
//! - st2110_40.rs: the RFC 8331 writer and reader, ATC (Ancillary Time Code) and CDP (Caption Distribution Packet).
//! - art.rs: the moving ASCII (American Standard Code for Information Interchange) art of the ART key.
//! - scte.rs: the SCTE (Society of Cable Telecommunications Engineers) bucket: the generators of SCTE 104 triggers (M5041S, M5041T, M5041B) and the
//!   receiver M5041R that judges them (/api/scte).
//! - scte_rules.rs: the rules of the judge that need no memory of earlier messages, and the judge's memory (a part of scte.rs).
//! - scte_additions.rs: what the generators send beside a splice or a time signal (descriptors, tones, avail identifiers, a tier, a time), and the
//!   proprietary command.
//! - scte_listener.rs, scte_connection.rs: SCTE 104 over TCP (Transmission Control Protocol), as the injector and as the automation system; scte_link.rs
//!   is what both need of a connection.
//! - plugin.rs: the plugin that connects the crate to the Tap host.
//!
//! M5040G, the generator, sends one RTP (Real-time Transport Protocol) packet for each TC100 frame, 100 packets a second. The packets use RFC 8331,
//! payload type 100 and a 90 kilohertz clock (900 ticks for each frame, the marker on each packet). The TAI (International Atomic Time) clock sets the
//! time. Each packet carries:
//! - ATC timecode (ST 12-2, DID (Data Identifier) 0x60 / 0x60, line 9). This is always TC100 UTC (Coordinated Universal Time), the TCG's (Timecode Generator) own timecode (user,
//!   2026-12-11: "this should always be the UTC 100 from the tcg"). It is the same LTC (Linear Timecode) word that the TCG writes
//!   (wbs_generators::ltc). The frame quad 0-24 is in the frame field. The frame in the quad is in bits 27 and 43.
//! - A CEA-708 CDP (DID 0x61 / 0x01, line 10) on each fourth frame (a 25 fps CDP). The CDP carries CEA-608 field 1
//!   captions: the CAPTION text, roll-up 2, each 5 seconds.
//! - The metadata (DID 0x50 / 0x01, line 11): UTF-8, at most 255 bytes. This is the text that the user typed (user,
//!   2026-12-12: "in the caption and meta data I would like to be able to type into a box"). With no typed text, it is
//!   the song that plays (user, 2026-12-11: "the meta data should be the song name"): "Artist - Title" from MPRIS (Media Player Remote Interfacing Specification)
//!   (services::aes67().song()). With neither, the packet has no metadata.
//! - METERS: the L and R of the main meters in place of the caption and the metadata (art.rs METERS, the patchbay's
//!   meter tap). ART (art.rs DANCE): a string of dancing ASCII that moves around, in the same place. A new caption row goes as fast
//!   as 608 carries one (about one each second). The metadata changes eight times each second.
//!
//! The generator sends to 239.40.<host octet 4>.1:5040 (127.0.0.1 in WBS_DRY_RUN). Discovery announces it over SAP (Session Announcement Protocol)
//! (owner "anc").
//!
//! M5040R, the receiver, joins an ST 2110-40 stream (an SDP (Session Description Protocol) that Discovery heard, or a group and port). It shows what
//! comes: the packets each second, each DID / SDID (Secondary Data Identifier) with its count and line, the timecode, the captions and the
//! metadata. It also counts the errors: RTP sequence gaps, parity and checksum errors, and truncated payloads.
//!
//! M5040T, the chat room, is me and five talkers (other people). Each typed line goes out at once as an ANC packet
//! (DID 0x50 / SDID 0x02) to 239.40.<host octet 4>.2:5040, ten times in about 1 seconds. Its UDW (User Data Words) is a metadata record:
//! SENDER, SEQUENCE, TIME, NAME and TEXT fields (chat.rs encode / decode). Each seat is set by an ANC address or a pointer
//! to an MXL (Media eXchange Layer) flow, shows that person's lines and drops the repeats. Every line goes into the Tap's log and
//! anc-chat.jsonl beside it (chat.rs).
//!
//! API:
//! - GET  /api/anc: `{gen: {…}, rx: {…}, chat: {…}, sources: [{key, name}]}` (`gen`: the generator, `rx`: the receiver)
//! - POST /api/anc: `{gen: {enable, name, caption, text, art, meters, tc, cc, meta, group, port}}` | `{rx: {enable, src, group, port, clear}}`
//!   | `{chat: {enable, name, line, clear, mxl, seats: [{addr, src, sender, name, group, port} | null, …]}}`
//!   | `{panels: {stn1…8|pnl1…8: {addr?, src?, sender?, line?, name?}}}` (`addr`: the address, `src`: the source; `line`: a reply to the group, under `name`)
//! - GET  /api/anc/panels: {panels: {stn1: {text, from, kind, …}, …}, sources}; ?panel=stn4: that one with its history;
//!   ?panel=all: {connected, of, subscriptions, lines}, the M5040R's log of every turret and panel

pub mod art;
mod chat;
mod direct;
mod generator;
mod panels;
pub mod plugin;
mod receiver;
mod scte;
mod scte_additions;
mod scte_connection;
mod scte_link;
mod scte_listener;
mod store;

pub use chat::chat_group;
/// The wire format (crate wbs-anc-wire). Why: the M5040C (crate wbs-captions) writes the same packets.
pub use wbs_anc_wire::{st2110_40, DEFAULT_PORT, FPS};
use wbs_anc_wire::PAYLOAD_TYPE;
pub use generator::{generator_sdp, tc100};
pub use plugin::plug;
pub use scte::{post as scte_post, scte_group, status as scte_status, would_start as scte_would_start};
pub use receiver::{sdp_destination, sdp_fps};

use serde_json::{json, Map, Value};
use std::net::Ipv4Addr;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use st2110_40::{Rate, Timecode};

/// The Discovery owner name of the generator's announcement. Why: Discovery replaces the announcements of one owner as a set.
const OWNER: &str = "anc";
/// The name of the timecode on the face and in the SDP. Why: the face, the SDP and the devices list show the same name.
pub const TC_NAME: &str = "TC100 UTC";

/// Locks a mutex, and continues after a thread panicked with the lock.
///
/// Why: a panic in one thread must not stop the API or the other threads.
fn lock<Guarded>(mutex: &Mutex<Guarded>) -> MutexGuard<'_, Guarded> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Gives 239.40.<host octet 4>.1: the "40" of ST 2110-40, and a group that is special to this machine.
///
/// Why: the generator and the receiver need a default group that does not collide with other Taps.
pub fn default_group() -> Ipv4Addr {
    Ipv4Addr::new(239, 40, wbs_net::host_ip_version_4().octets()[3], 1)
}

/// Gives the timecode of a frame count since UTC midnight, at rate `r`. Drop-frame counting applies at 29.97 / 59.94.
///
/// Why: a timecode at a rate other than TC100 needs the drop-frame count. The tests check it against SMPTE 12.
pub fn tc_of(frames_today: u64, rate: Rate) -> Timecode {
    let fps = rate.nominal() as u64;
    let mut frames = frames_today;
    let drop_frame = rate.drop_frame();
    if drop_frame {
        let drop = if fps == 60 { 4 } else { 2 };
        let per10 = fps * 600 - drop * 9;
        let per1 = fps * 60 - drop;
        let ten_minute_blocks = frames / per10;
        let frames_into_block = frames % per10;
        frames += drop * 9 * ten_minute_blocks + if frames_into_block > drop { drop * ((frames_into_block - drop) / per1) } else { 0 };
    }
    Timecode {
        frames: (frames % fps) as u8,
        seconds: ((frames / fps) % 60) as u8,
        minutes: ((frames / (fps * 60)) % 60) as u8,
        hours: ((frames / (fps * 3600)) % 24) as u8,
        drop_frame,
    }
}

/// Gives the reply of GET /api/anc: the generator, the receiver and the ST 2110-40 sources that Discovery heard.
///
/// Why: the face polls this reply, and each POST answers with it.
pub fn status() -> Value {
    json!({
        "gen": generator::generator_json(),
        "rx": receiver::receiver_json(),
        "chat": chat::chat_json(),
        "sources": receiver::anc_sources().iter().map(|source| json!({"key": source["key"], "name": source["name"], "protocol": source["protocol"]})).collect::<Vec<_>>(),
    })
}

/// Gives the generator and the receiver as devices of the plugin (GET /api/plugins): their group:port, and what the
/// receiver takes. It reads them under their locks and does no I/O.
///
/// Why: the Tap's plugin list, Discovery and the NMOS (Networked Media Open Specifications) modules show each device of each plugin.
pub fn devices() -> Vec<wbs_plugin::Device> {
    let mut devices = vec![generator::device(), receiver::device(), chat::device()];
    devices.extend(panels::devices());
    devices.extend(scte::devices());
    devices
}

/// Makes the announcements of the generator and the chat room current (none while off or refused).
///
/// Why: a POST, the start, the SAP thread and a change of the install profile call it.
pub fn announce() {
    generator::announce();
    chat::announce();
    scte::announce();
}

/// Tells if this POST /api/anc body starts a sender: the generator on (`gen.enable: true`), the chat room on
/// (`chat.enable: true`) or a chat line (which turns the room on). The receiver is never a start.
///
/// Why: the plugin refuses a start while the install profile allows no transmitter.
pub fn would_start(body: &Map<String, Value>) -> bool {
    let on = |key: &str| body.get(key).and_then(|section| section.get("enable")).and_then(Value::as_bool) == Some(true);
    let line = body.get("chat").and_then(|chat_section| chat_section.get("line")).and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
    let reply = body.get("panels").and_then(Value::as_object).is_some_and(|panels| panels.values().any(|panel| panel["line"].as_str().is_some_and(|text| !text.trim().is_empty())));
    let say = body.get("say").and_then(|say_section| say_section.get("text")).and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
    on("gen") || on("chat") || line || reply || say
}

/// Applies POST /api/anc to the generator and the receiver, saves the settings and gives the new status.
///
/// Why: the face, the parameters (IS-07, IS-12, the API card, LOGIC) and the scripts change the rack through it.
pub fn post(body: &Map<String, Value>) -> Result<Value, String> {
    if let Some(generator_settings) = body.get("gen").and_then(Value::as_object) {
        generator::generator_post(generator_settings)?;
        announce();
    }
    if let Some(receiver_settings) = body.get("rx").and_then(Value::as_object) {
        receiver::receiver_post(receiver_settings)?;
    }
    if let Some(chat_settings) = body.get("chat").and_then(Value::as_object) {
        chat::chat_post(chat_settings)?;
        chat::announce();
    }
    if let Some(say_settings) = body.get("say").and_then(Value::as_object) {
        direct::say(say_settings)?;
        chat::announce();
    }
    if let Some(panel_settings) = body.get("panels").and_then(Value::as_object) {
        panels::post(panel_settings)?;
        chat::announce();
    }
    store::save();
    Ok(status())
}

/// Loads the saved settings, then starts the generator, receiver, chat room, song and SAP threads.
///
/// Why: the plugin calls it once when the Tap starts.
pub fn start() {
    store::load();
    // the ANC data that rides with the mix, for the SPROCKETS sidecar (user, 2026-12-22: "full SDP and ANC data on what is in there")
    wbs_rackio::manifest::register_anc("anc", status);
    let _ = std::thread::Builder::new().name("anc-gen".into()).spawn(generator::generator_loop);
    let _ = std::thread::Builder::new().name("anc-rx".into()).spawn(receiver::receiver_loop);
    let _ = std::thread::Builder::new().name("anc-chat".into()).spawn(chat::chat_loop);
    let _ = std::thread::Builder::new().name("anc-panels".into()).spawn(panels::panels_loop);
    let _ = std::thread::Builder::new().name("scte".into()).spawn(scte::scte_loop);
    let _ = std::thread::Builder::new().name("scte-listen".into()).spawn(scte_listener::listener_loop);
    let _ = std::thread::Builder::new().name("scte-connect".into()).spawn(scte_connection::connection_loop);
    let _ = std::thread::Builder::new().name("anc-song".into()).spawn(generator::song_loop);
    // Announce again each 30 seconds: Discovery waits some time before it announces anything.
    let _ = std::thread::Builder::new().name("anc-sap".into()).spawn(|| loop {
        announce();
        std::thread::sleep(Duration::from_secs(30));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sender_on_is_a_start() {
        let object_of = |text: &str| serde_json::from_str::<Map<String, Value>>(text).unwrap();
        assert!(would_start(&object_of(r#"{"gen": {"enable": true}}"#)));
        assert!(!would_start(&object_of(r#"{"gen": {"enable": false}}"#)));
        assert!(!would_start(&object_of(r#"{"gen": {"caption": "X"}}"#)));
        assert!(!would_start(&object_of(r#"{"rx": {"enable": true}}"#)));
        assert!(would_start(&object_of(r#"{"chat": {"enable": true}}"#)));
        assert!(would_start(&object_of(r#"{"chat": {"line": "STAND BY"}}"#)));
        assert!(!would_start(&object_of(r#"{"chat": {"line": "  "}}"#)));
        assert!(would_start(&object_of(r#"{"panels": {"stn4": {"line": "OK"}}}"#)));
        assert!(would_start(&object_of(r#"{"say": {"id": "stn4", "to": ["stn1"], "text": "OK"}}"#)));
        assert!(!would_start(&object_of(r#"{"panels": {"stn4": {"addr": "@own"}}}"#)));
        assert!(!would_start(&object_of(r#"{"chat": {"name": "ME", "seats": [{"src": "@own"}]}}"#)));
    }

    #[test]
    fn drop_frame_timecode() {
        let rate = Rate { numerator: 30000, denominator: 1001 };
        assert_eq!(tc_of(0, rate).to_string(), "00:00:00;00");
        assert_eq!(tc_of(1800, rate).to_string(), "00:01:00;02", "minute 1 skips ;00 and ;01");
        assert_eq!(tc_of(17982, rate).to_string(), "00:10:00;00", "minute 10 keeps them");
        let rate_25 = Rate { numerator: 25, denominator: 1 };
        assert_eq!(tc_of(25 * 3661 + 7, rate_25).to_string(), "01:01:01:07");
    }
}
