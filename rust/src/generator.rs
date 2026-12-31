// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040G generator: its state, its SDP (Session Description Protocol) and SAP (Session Announcement Protocol) announcement, its frame loop and its part of the API (Application Programming Interface).
//!
//! Why a separate file: the generator is one job, and the receiver (receiver.rs) is another. Used by lib.rs (the API,
//! the devices list and the start), store.rs (the settings) and receiver.rs (the tests read a generator frame back).

use serde_json::{json, Map, Value};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, AncPacket, Rate};
use wbs_anc_wire::{caption_burst, out_socket};
use crate::{art, default_group, lock, DEFAULT_PORT, FPS, OWNER, PAYLOAD_TYPE, TC_NAME};

/// The settings and the live state of the generator.
///
/// Why: the API, the frame loop, the song loop and the saved settings share this state through one mutex.
pub(crate) struct Generator {
    pub(crate) enable: bool,
    pub(crate) name: String,
    pub(crate) caption: String,
    /// The metadata that the user typed. Empty = the song.
    pub(crate) text: String,
    /// Moving ASCII (American Standard Code for Information Interchange) art in place of the caption and the metadata.
    pub(crate) art: bool,
    /// The L and R of the main meters in place of the caption and the metadata (user, 2026-12-12: "that should be a
    /// button called meters"). It and ART are one or the other.
    pub(crate) meters: bool,
    /// The caption row and the metadata that go out now (the art's frame, or as typed).
    pub(crate) cap_now: String,
    pub(crate) meta_now: String,
    pub(crate) tc: bool,
    pub(crate) cc: bool,
    pub(crate) meta: bool,
    pub(crate) group: String,
    pub(crate) port: u16,
    // The live state.
    pub(crate) song: String,
    pub(crate) frames: u64,
    pub(crate) last_tc: String,
    pub(crate) error: String,
    pub(crate) started: Option<Instant>,
}

/// Gives the generator's state (made on the first call).
///
/// Why: the Tap has one M5040G. All threads and the API find it here.
pub(crate) fn generator_state() -> &'static Mutex<Generator> {
    static GENERATOR: OnceLock<Mutex<Generator>> = OnceLock::new();
    GENERATOR.get_or_init(|| {
        Mutex::new(Generator {
            enable: false,
            name: format!("{} ANC", wbs_sdp_host()),
            caption: "WARD-BECK SYSTEMS ANC TEST".into(),
            text: String::new(),
            art: false,
            meters: false,
            cap_now: String::new(),
            meta_now: String::new(),
            tc: true,
            cc: true,
            meta: true,
            group: default_group().to_string(),
            port: DEFAULT_PORT,
            song: String::new(),
            frames: 0,
            last_tc: String::new(),
            error: String::new(),
            started: None,
        })
    })
}

/// Gives the host name in capitals, or "WBS" when there is none. Why: the default SAP name starts with it.
fn wbs_sdp_host() -> String {
    let host = wbs_sdp::host_name();
    if host.is_empty() { "WBS".into() } else { host.to_uppercase() }
}

/// Gives the generator's SDP (ST 2110-40 / RFC 8331: smpte291/90000, its DID_SDID pairs, 100 frames a second).
///
/// Why: Discovery announces this SDP over SAP, so that receivers on the network can find and join the stream.
pub fn generator_sdp() -> String {
    let generator = lock(generator_state());
    let host = wbs_net::host_ip_version_4();
    let mut ids = Vec::new();
    if generator.tc {
        ids.push("DID_SDID={0x60,0x60}");
    }
    if generator.cc {
        ids.push("DID_SDID={0x61,0x01}");
    }
    if generator.meta {
        ids.push("DID_SDID={0x50,0x01}");
    }
    let mut fmtp = ids.join(";");
    if !fmtp.is_empty() {
        fmtp.push(';');
    }
    fmtp.push_str(&format!("exactframerate={FPS}"));
    let session_id = wbs_sdp::fnv(&format!("{}{}", generator.group, generator.port));
    let reference_clock = wbs_net::reference_clock(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {session_id} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040G ANC generator: {TC_NAME} timecode (the TCG's), CEA-608 captions, the song as metadata (SMPTE ST 2110-40)\r\n\
         c=IN IP4 {grp}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {port} RTP/AVP {PAYLOAD_TYPE}\r\nc=IN IP4 {grp}/32\r\n\
         a=source-filter: incl IN IP4 {grp} {host}\r\na=rtpmap:{PAYLOAD_TYPE} smpte291/90000\r\na=fmtp:{PAYLOAD_TYPE} {fmtp}\r\n\
         a=ts-refclk:{reference_clock}\r\na=mediaclk:direct=0\r\n",
        name = generator.name,
        grp = generator.group,
        port = generator.port,
    )
}

/// Gives the generator's announcement to Discovery. There is none while the generator is off, or while the install
/// profile allows no transmitter.
///
/// Why: a POST, the start, the SAP thread and a change of the install profile must make the announcement current.
pub fn announce() {
    let on = lock(generator_state()).enable && wbs_common::profile::refuse_transmit().is_none();
    let outputs = if on {
        let name = lock(generator_state()).name.clone();
        vec![json!({"id": "anc-adg40", "name": name, "from": "", "src": "M5040G", "sdp": generator_sdp(),
                    "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned(OWNER, outputs);
}

/// Gives the timecode of TC100 frame `n` of the UTC (Coordinated Universal Time) day, as the TCG (Timecode Generator) labels it.
///
/// Why: the ATC (Ancillary Time Code) must carry the same timecode as the TCG (user, 2026-12-11: "this should always be the UTC 100 from
/// the tcg").
pub fn tc100(frames_today: u64) -> wbs_generators::ltc::Tc {
    wbs_generators::ltc::label(&wbs_generators::ltc::RATES[6], frames_today)
}

/// Gives the timecode as the TCG writes it, for example "13:45:07:87". Why: the face shows the same text as the TCG.
fn tc100_text(timecode: &wbs_generators::ltc::Tc) -> String {
    timecode.to_string()
}

/// The CEA-608 pairs that wait to go out, one pair in each CDP (Caption Distribution Packet; field 1).
///
/// Why: a caption row is longer than one CDP carries. The frame loop sends it one pair at a time.
struct Captions {
    queue: std::collections::VecDeque<[u8; 2]>,
    last: Option<Instant>,
}

/// Gets the song each 3 seconds, outside the frame loop.
///
/// Why: MPRIS (Media Player Remote Interfacing Specification) asks the session bus, which is too slow for the 10 milliseconds frames.
pub(crate) fn song_loop() {
    loop {
        let (on, meta) = {
            let generator = lock(generator_state());
            (generator.enable, generator.meta)
        };
        if on && meta {
            let song = services::aes67().song();
            lock(generator_state()).song = song;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Sends one RTP (Real-time Transport Protocol) packet for each TC100 frame on the TAI (International Atomic Time) clock, while the generator is on.
///
/// Why: ST 2110-40 sends one packet for each frame. This thread is the generator's sender.
pub(crate) fn generator_loop() {
    let mut socket: Option<UdpSocket> = None;
    let (mut rtp_sequence, mut extended_sequence_number) = (0u16, 0u16);
    let ssrc = wbs_sdp::fnv(&format!("adg40-{}", wbs_net::host_ip_version_4()));
    let mut cdp_sequence = 0u16;
    let mut caps = Captions { queue: Default::default(), last: None };
    let mut last_frame: Option<u64> = None;
    let cdp_rate = Rate { numerator: 25, denominator: 1 };
    loop {
        // Off, or the install profile allows no transmitter. The enable stays, so the generator sends again when allowed.
        if !lock(generator_state()).enable || wbs_common::profile::refuse_transmit().is_some() {
            socket = None;
            last_frame = None;
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // The next TC100 frame on the TAI clock.
        let tai = wbs_common::current_tai_nanoseconds() as u128;
        let frame = (tai * FPS as u128 / 1_000_000_000) as u64;
        if last_frame == Some(frame) {
            let next_nanoseconds = (frame as u128 + 1) * 1_000_000_000 / FPS as u128;
            std::thread::sleep(Duration::from_nanos(next_nanoseconds.saturating_sub(tai) as u64));
            continue;
        }
        last_frame = Some(frame);
        if socket.is_none() {
            socket = match out_socket() {
                Ok(socket) => Some(socket),
                Err(error) => {
                    lock(generator_state()).error = format!("socket: {error}");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            };
        }
        let (group, port, tc_on, cc_on, meta_on, art_on, meters_on, song, caption) = {
            let generator = lock(generator_state());
            let meta = if generator.text.is_empty() { generator.song.clone() } else { generator.text.clone() };
            (generator.group.clone(), generator.port, generator.tc, generator.cc, generator.meta, generator.art, generator.meters, meta, generator.caption.clone())
        };
        let destination: Ipv4Addr = if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { group.parse().unwrap_or(default_group()) };
        // TC100 UTC: the frame of the UTC day, as the TCG's generator counts it (the same TAI clock, less TAI - UTC).
        let utc_nanoseconds = tai.saturating_sub(wbs_common::TAI_OFFSET_SECONDS as u128 * 1_000_000_000);
        let frames_today = ((utc_nanoseconds % (86_400u128 * 1_000_000_000)) * FPS as u128 / 1_000_000_000) as u64;
        let tc = tc100(frames_today);
        let mut packets = Vec::new();
        if tc_on {
            let word = wbs_generators::ltc::word(&wbs_generators::ltc::RATES[6], tc);
            packets.push(AncPacket { colour_difference: false, line: 9, horizontal_offset: 0, stream: None, did: st2110_40::ATC_DID, sdid: st2110_40::ATC_SDID, udw: st2110_40::atc_from_word(&word) });
        }
        // Captions on each fourth frame: a 25 fps CDP (CEA-708 has no 100 fps).
        if cc_on && frame.is_multiple_of(4) {
            // ART: the next row as soon as the last row is out. Else the caption again each 5 seconds.
            if caps.queue.is_empty() && (art_on || meters_on || caps.last.is_none_or(|last| last.elapsed() >= Duration::from_secs(5))) {
                let row = if meters_on { art::frame(art::METERS, frame / 4, main_lr()) } else if art_on { art::frame(art::DANCE, frame / 4, None) } else { caption.clone() };
                caps.queue.extend(caption_burst(&row));
                caps.last = Some(Instant::now());
                lock(generator_state()).cap_now = row;
            }
            let pair = caps.queue.pop_front().unwrap_or([0, 0]);
            packets.push(AncPacket { colour_difference: false, line: 10, horizontal_offset: 0, stream: None, did: st2110_40::CDP_DID, sdid: st2110_40::CDP_SDID, udw: st2110_40::cdp(cdp_rate, cdp_sequence, pair) });
            cdp_sequence = cdp_sequence.wrapping_add(1);
        }
        let song = if meters_on { art::frame(art::METERS, frame / 12, main_lr()) } else if art_on { art::frame(art::DANCE, frame / 12 + 7, None) } else { song };
        if meta_on && !song.is_empty() {
            let mut bytes = song.clone().into_bytes();
            while bytes.len() > 255 {
                bytes.pop();
            }
            // Do not cut a UTF-8 character in half.
            while !bytes.is_empty() && std::str::from_utf8(&bytes).is_err() {
                bytes.pop();
            }
            packets.push(AncPacket { colour_difference: false, line: 11, horizontal_offset: 0, stream: None, did: st2110_40::TEXT_DID, sdid: st2110_40::TEXT_SDID, udw: bytes });
        }
        let timestamp = ((frame as u128 * 90_000 / FPS as u128) & 0xFFFF_FFFF) as u32;
        let mut packet = st2110_40::rtp_header(true, PAYLOAD_TYPE, rtp_sequence, timestamp, ssrc).to_vec();
        packet.extend_from_slice(&st2110_40::payload(extended_sequence_number, 0, &packets));
        rtp_sequence = rtp_sequence.wrapping_add(1);
        if rtp_sequence == 0 {
            extended_sequence_number = extended_sequence_number.wrapping_add(1);
        }
        let result = socket.as_ref().map(|open_socket| open_socket.send_to(&packet, SocketAddrV4::new(destination, port)));
        let mut generator = lock(generator_state());
        generator.meta_now = if meta_on { song } else { String::new() };
        generator.frames += 1;
        generator.last_tc = tc100_text(&tc);
        match result {
            Some(Err(error)) => generator.error = format!("send to {destination}:{port}: {error}"),
            _ => generator.error.clear(),
        }
    }
}

/// Gives the generator's part of GET /api/anc. Why: the face shows these fields on the M5040G.
pub(crate) fn generator_json() -> Value {
    let generator = lock(generator_state());
    json!({
        "enable": generator.enable, "name": generator.name, "caption": generator.caption, "song": generator.song, "text": generator.text, "art": generator.art, "meters": generator.meters,
        "art_names": if generator.art { art::NAMES[art::DANCE].to_string() } else { String::new() },
        "cap_now": if generator.enable { generator.cap_now.clone() } else { String::new() }, "meta_now": if generator.enable { generator.meta_now.clone() } else { String::new() },
        "rate": TC_NAME,
        "tc": generator.tc, "cc": generator.cc, "meta": generator.meta, "group": generator.group, "port": generator.port,
        "frames": generator.frames, "timecode": generator.last_tc, "error": generator.error,
        "dest": if wbs_common::dry_run() { format!("127.0.0.1:{}", generator.port) } else { format!("{}:{}", generator.group, generator.port) },
        "up_s": generator.started.map(|started| started.elapsed().as_secs()).unwrap_or(0),
        // The install profile: the reason why the generator must not send now (the face shows the yellow dot alarm), or null.
        "refused": wbs_common::profile::refuse_transmit(),
    })
}

/// Applies the `gen` object of POST /api/anc. It refuses a group that is not IPv4 and a port of 0.
///
/// Why: the API and the saved settings (store.rs) set the generator through the same checks.
pub(crate) fn generator_post(body: &Map<String, Value>) -> Result<(), String> {
    let mut generator = lock(generator_state());
    let text_field = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
    let flag = |key: &str| body.get(key).and_then(Value::as_bool);
    if let Some(value) = text_field("name") {
        generator.name = value.trim().chars().take(64).collect();
    }
    if let Some(value) = text_field("caption") {
        generator.caption = value.chars().take(32).collect();
    }
    if let Some(value) = text_field("text") {
        generator.text = value.chars().take(255).collect();
    }
    if let Some(value) = flag("art") {
        generator.art = value;
        if value { generator.meters = false; }
    }
    if let Some(value) = flag("meters") {
        generator.meters = value;
        if value { generator.art = false; }
    }
    if let Some(value) = text_field("group") {
        let ip: Ipv4Addr = value.trim().parse().map_err(|_| format!("group {value}: not an IPv4 address"))?;
        generator.group = ip.to_string();
    }
    if let Some(port) = body.get("port").and_then(Value::as_u64) {
        generator.port = u16::try_from(port).ok().filter(|candidate| *candidate > 0).ok_or("port 1 … 65535")?;
    }
    if let Some(value) = flag("tc") {
        generator.tc = value;
    }
    if let Some(value) = flag("cc") {
        generator.cc = value;
    }
    if let Some(value) = flag("meta") {
        generator.meta = value;
    }
    if let Some(value) = flag("enable") {
        if value && !generator.enable {
            generator.started = Some(Instant::now());
            generator.frames = 0;
        }
        if !value {
            generator.started = None;
        }
        generator.enable = value;
    }
    Ok(())
}

/// Gives the generator as a device of the plugin: its group:port, its SAP name and what it carries.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let generator = lock(generator_state());
    let destination = if wbs_common::dry_run() { format!("127.0.0.1:{}", generator.port) } else { format!("{}:{}", generator.group, generator.port) };
    wbs_plugin::Device {
        id: "adg-40".into(),
        label: "M5040G".into(),
        kind: "anc-generator".into(),
        on: generator.enable,
        reads: vec![TC_NAME.into()],
        endpoints: vec!["/api/anc#gen".into()],
        extra: json!({
            "group": generator.group, "port": generator.port, "dest": destination, "sap": generator.name, "enabled": generator.enable,
            "tc": generator.tc, "cc": generator.cc, "meta": generator.meta, "error": generator.error,
        }),
        ..Default::default()
    }
}

/// Gives the L and R of the main meters (the patchbay's meter tap) in decibels full scale, or None without a patchbay.
///
/// Why: ART's METERS piece mirrors them (user, 2026-12-12: "it they mirroed the audio level meters").
fn main_lr() -> Option<(f64, f64)> {
    let levels = services::patchbay().meter_levels();
    levels["left_db"].as_f64().zip(levels["right_db"].as_f64())
}
