// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Lines that go to somebody: what a person of the intercom types or says goes to the people that they talk to.
//!
//! - POST /api/anc {say: {id, to, text}}: what Whisper wrote down of a talker (their C303, Captioner.WBSps.ca), spoken.
//! - A typed reply of a panel (panels.rs) with no `to`: whom the panel talks to now (GET /api/coms/talk); nobody: the
//!   whole room.
//!
//! A panel shows a line that is for the room, for it, or of itself. The log of the whole intercom (the M5040R) shows
//! them all.
//!
//! What was said is kept in memory only, as the M5040C's captions are: chat.rs writes no spoken line to the log or to
//! the transcript.
//!
//! Why: the user asked for it (user, 2026-12-16: "when their microphone is open and they talk to that person their intercom
//! chat and whisper voice to text goes with it").

use serde_json::{Map, Value};
use wbs_anc_wire::destination::{mark, room, Mark};
use wbs_anc_wire::decode;

use crate::st2110_40::AncPacket;
use crate::{chat, panels};

/// Gives the SENDER of a person of the intercom (stn3, pnl1, line2), fixed for this Tap, never 0. Why: their typed and
/// their spoken lines are of one person.
pub(crate) fn sender_of(id: &str) -> u32 {
    wbs_sdp::fnv(&format!("adc40-{}-{id}", wbs_net::host_ip_version_4())).max(1)
}

/// Asks another plugin of the Tap for `path`. Null when nobody answers.
fn ask(path: &str) -> Value {
    wbs_plugin::route_get(path, "").and_then(|reply| wbs_plugin::params::reply_value(&reply)).unwrap_or(Value::Null)
}

/// Gives the ids of a JSON (JavaScript Object Notation) list, in small letters.
pub(crate) fn ids(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect()
}

/// Gives whom `id` talks to now; empty: nobody. Why: a typed reply goes where the voice goes.
pub(crate) fn talks_to(id: &str) -> Vec<String> {
    ids(&ask("/api/coms/talk")[id]["to"])
}

/// Gives the name of a person: the one that the user gave them on the INTERCOM, else TURRET n, PANEL n, LINE n.
fn name_of(id: &str, names: &Value) -> String {
    let given = names[id.to_ascii_uppercase()].as_str().map(str::trim).filter(|name| !name.is_empty());
    given.map(String::from).unwrap_or_else(|| {
        let kind = id.trim_end_matches(|character: char| character.is_ascii_digit());
        let word = match kind { "stn" => "TURRET", "pnl" => "PANEL", k => k };
        format!("{} {}", word.to_ascii_uppercase(), &id[kind.len()..]).trim().to_string()
    })
}

/// Cuts a text between words into pieces of at most `max` bytes (a longer word is cut). Why: a record has 255 bytes.
pub(crate) fn pieces(text: &str, maximum_bytes: usize) -> Vec<String> {
    let limit = maximum_bytes.max(8);
    let mut out: Vec<String> = Vec::new();
    for mut word in text.split_whitespace() {
        while !word.is_empty() {
            let fits = out.last().is_some_and(|last| last.len() + 1 + word.len() <= limit);
            if let (true, Some(last)) = (fits, out.last_mut()) {
                last.push(' ');
                last.push_str(word);
                break;
            }
            let head = wbs_anc_wire::cut(word, limit);
            out.push(head.to_string());
            word = &word[head.len()..];
        }
    }
    out
}

/// Applies `say` of POST /api/anc: {id, to: [ids], text, name?}. Why: each C303 gives the phrases of its talker.
pub(crate) fn say(body: &Map<String, Value>) -> Result<(), String> {
    let field_text = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or_default().trim();
    let id = field_text("id").to_ascii_lowercase();
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("say: id must be a person of the intercom (stn3, pnl1, line2)".into());
    }
    let to = ids(body.get("to").unwrap_or(&Value::Null));
    if to.is_empty() {
        return Err("say: to must name who it is for".into());
    }
    let name = if field_text("name").is_empty() { name_of(&id, &ask("/api/statebase")["values"]["xtm.coms.names"]) } else { field_text("name").to_string() };
    let mark = Mark { to, spoken: true };
    for text in pieces(field_text("text"), room(&name, &mark)) {
        let (line, _) = chat::reply(sender_of(&id), &name, &text, &mark);
        panels::own(&id, line);
    }
    Ok(())
}

/// Gives the packets that panel `id` may show: for the room, for it, or of itself. `ours` tells if a SENDER is a person
/// of this Tap. Why: the ids of a line are of its own Tap; stn2 of another studio is not our stn2.
pub(crate) fn for_panel(id: &str, packets: &[AncPacket], ours: &dyn Fn(u32) -> bool) -> Vec<AncPacket> {
    packets.iter().filter(|packet| {
        let packet_mark = mark(&packet.udw);
        packet_mark.to.is_empty() || decode(&packet.udw).is_some_and(|record| record.sender == sender_of(id) || (ours(record.sender) && packet_mark.to.iter().any(|target| target == id)))
    }).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::st2110_40::{CHAT_SDID, TEXT_DID};
    use serde_json::json;
    use wbs_anc_wire::destination::encode_marked;
    use wbs_anc_wire::TimedRecord;

    #[test]
    fn a_line_goes_to_whom_it_is_for() {
        let packet_for = |from: u32, to: &[&str]| {
            let udw = encode_marked(&TimedRecord { sender: from, sequence: 1, time_milliseconds: 1, name: "A".into(), text: "GO".into() }, &Mark { to: to.iter().map(|text| text.to_string()).collect(), spoken: true });
            vec![AncPacket { colour_difference: false, line: 12, horizontal_offset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw }]
        };
        let me = sender_of("stn3");
        let ours = |sender: u32| sender == me;
        let seen = |id: &str, packets: &[AncPacket]| for_panel(id, packets, &ours).len() == 1;
        let packet = packet_for(me, &["stn2", "pnl1"]);
        assert!(seen("stn2", &packet) && seen("pnl1", &packet), "the people talked to");
        assert!(seen("stn3", &packet), "the talker");
        assert!(!seen("stn1", &packet) && !seen("pnl2", &packet), "nobody else");
        assert!(seen("stn1", &packet_for(me, &[])), "a line for the room");
        assert!(!seen("stn2", &packet_for(0xB0B, &["stn2"])), "stn2 of another Tap is not ours");
    }

    #[test]
    fn names_and_pieces() {
        let names = json!({"STN1": "ANNA", "PNL2": " "});
        assert_eq!((name_of("stn1", &names), name_of("pnl2", &names), name_of("line4", &names)), ("ANNA".into(), "PANEL 2".into(), "LINE 4".into()));
        assert_eq!(pieces("stand by for the open now", 10), ["stand by", "for the", "open now"]);
        assert_eq!(pieces(&"é".repeat(9), 9), ["éééé", "éééé", "é"]);
        assert!(pieces("  ", 10).is_empty());
    }

    #[test]
    fn say_needs_a_person_and_someone_to_say_it_to() {
        let say_value = |value: Value| say(value.as_object().unwrap());
        assert!(say_value(json!({"id": "", "to": ["stn2"], "text": "x"})).is_err());
        assert!(say_value(json!({"id": "stn1", "to": [], "text": "x"})).is_err());
    }
}
