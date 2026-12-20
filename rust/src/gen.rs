// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040G generator: its state, its SDP and SAP announcement, its frame loop and its part of the API.
//!
//! Why a separate file: the generator is one job, and the receiver (rx.rs) is another. Used by lib.rs (the API,
//! the devices list and the start), store.rs (the settings) and rx.rs (the tests read a generator frame back).

use serde_json::{json, Map, Value};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, AncPacket, Rate};
use wbs_anc_wire::{caption_burst, out_socket};
use crate::{art, default_group, lock, DEFAULT_PORT, FPS, OWNER, PT, TC_NAME};

/// The settings and the live state of the generator.
///
/// Why: the API, the frame loop, the song loop and the saved settings share this state through one mutex.
pub(crate) struct Gen {
    pub(crate) enable: bool,
    pub(crate) name: String,
    pub(crate) caption: String,
    /// The metadata that the user typed. Empty = the song.
    pub(crate) text: String,
    /// Moving ASCII art in place of the caption and the metadata.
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
pub(crate) fn gen() -> &'static Mutex<Gen> {
    static G: OnceLock<Mutex<Gen>> = OnceLock::new();
    G.get_or_init(|| {
        Mutex::new(Gen {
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
    let h = wbs_sdp::host_name();
    if h.is_empty() { "WBS".into() } else { h.to_uppercase() }
}

/// Gives the generator's SDP (ST 2110-40 / RFC 8331: smpte291/90000, its DID_SDID pairs, 100 frames a second).
///
/// Why: Discovery announces this SDP over SAP, so that receivers on the network can find and join the stream.
pub fn gen_sdp() -> String {
    let g = lock(gen());
    let host = wbs_net::host_v4();
    let mut ids = Vec::new();
    if g.tc {
        ids.push("DID_SDID={0x60,0x60}");
    }
    if g.cc {
        ids.push("DID_SDID={0x61,0x01}");
    }
    if g.meta {
        ids.push("DID_SDID={0x50,0x01}");
    }
    let mut fmtp = ids.join(";");
    if !fmtp.is_empty() {
        fmtp.push(';');
    }
    fmtp.push_str(&format!("exactframerate={FPS}"));
    let sess = wbs_sdp::fnv(&format!("{}{}", g.group, g.port));
    let refclk = wbs_net::refclk(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {sess} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040G ANC generator: {TC_NAME} timecode (the TCG's), CEA-608 captions, the song as metadata (SMPTE ST 2110-40)\r\n\
         c=IN IP4 {grp}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {port} RTP/AVP {PT}\r\nc=IN IP4 {grp}/32\r\n\
         a=source-filter: incl IN IP4 {grp} {host}\r\na=rtpmap:{PT} smpte291/90000\r\na=fmtp:{PT} {fmtp}\r\n\
         a=ts-refclk:{refclk}\r\na=mediaclk:direct=0\r\n",
        name = g.name,
        grp = g.group,
        port = g.port,
    )
}

/// Gives the generator's announcement to Discovery. There is none while the generator is off, or while the install
/// profile allows no transmitter.
///
/// Why: a POST, the start, the SAP thread and a change of the install profile must make the announcement current.
pub fn announce() {
    let on = lock(gen()).enable && wbs_common::profile::refuse_transmit().is_none();
    let outs = if on {
        let name = lock(gen()).name.clone();
        vec![json!({"id": "anc-adg40", "name": name, "from": "", "src": "M5040G", "sdp": gen_sdp(),
                    "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned(OWNER, outs);
}

/// Gives the timecode of TC100 frame `n` of the UTC day, as the TCG labels it.
///
/// Why: the ATC must carry the same timecode as the TCG (user, 2026-12-11: "this should always be the UTC 100 from
/// the tcg").
pub fn tc100(n: u64) -> wbs_generators::ltc::Tc {
    wbs_generators::ltc::label(&wbs_generators::ltc::RATES[6], n)
}

/// Gives the timecode as the TCG writes it, for example "13:45:07:87". Why: the face shows the same text as the TCG.
fn tc100_text(t: &wbs_generators::ltc::Tc) -> String {
    t.to_string()
}

/// The CEA-608 pairs that wait to go out, one pair in each CDP (field 1).
///
/// Why: a caption row is longer than one CDP carries. The frame loop sends it one pair at a time.
struct Captions {
    queue: std::collections::VecDeque<[u8; 2]>,
    last: Option<Instant>,
}

/// Gets the song each 3 s, outside the frame loop.
///
/// Why: MPRIS asks the session bus, which is too slow for the 10 ms frames.
pub(crate) fn song_loop() {
    loop {
        let (on, meta) = {
            let g = lock(gen());
            (g.enable, g.meta)
        };
        if on && meta {
            let s = services::aes67().song();
            lock(gen()).song = s;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Sends one RTP packet for each TC100 frame on the TAI clock, while the generator is on.
///
/// Why: ST 2110-40 sends one packet for each frame. This thread is the generator's sender.
pub(crate) fn gen_loop() {
    let mut sock: Option<UdpSocket> = None;
    let (mut seq, mut esn) = (0u16, 0u16);
    let ssrc = wbs_sdp::fnv(&format!("adg40-{}", wbs_net::host_v4()));
    let mut cdp_seq = 0u16;
    let mut caps = Captions { queue: Default::default(), last: None };
    let mut last_frame: Option<u64> = None;
    let cdp_rate = Rate { numerator: 25, denominator: 1 };
    loop {
        // Off, or the install profile allows no transmitter. The enable stays, so the generator sends again when allowed.
        if !lock(gen()).enable || wbs_common::profile::refuse_transmit().is_some() {
            sock = None;
            last_frame = None;
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // The next TC100 frame on the TAI clock.
        let tai = wbs_common::current_tai_ns() as u128;
        let frame = (tai * FPS as u128 / 1_000_000_000) as u64;
        if last_frame == Some(frame) {
            let next_ns = (frame as u128 + 1) * 1_000_000_000 / FPS as u128;
            std::thread::sleep(Duration::from_nanos(next_ns.saturating_sub(tai) as u64));
            continue;
        }
        last_frame = Some(frame);
        if sock.is_none() {
            sock = match out_socket() {
                Ok(s) => Some(s),
                Err(e) => {
                    lock(gen()).error = format!("socket: {e}");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            };
        }
        let (group, port, tc_on, cc_on, meta_on, art_on, meters_on, song, caption) = {
            let g = lock(gen());
            let meta = if g.text.is_empty() { g.song.clone() } else { g.text.clone() };
            (g.group.clone(), g.port, g.tc, g.cc, g.meta, g.art, g.meters, meta, g.caption.clone())
        };
        let dest: Ipv4Addr = if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { group.parse().unwrap_or(default_group()) };
        // TC100 UTC: the frame of the UTC day, as the TCG's generator counts it (the same TAI clock, less TAI - UTC).
        let utc_ns = tai.saturating_sub(wbs_common::TAI_OFFSET_SEC as u128 * 1_000_000_000);
        let n = ((utc_ns % (86_400u128 * 1_000_000_000)) * FPS as u128 / 1_000_000_000) as u64;
        let tc = tc100(n);
        let mut pkts = Vec::new();
        if tc_on {
            let word = wbs_generators::ltc::word(&wbs_generators::ltc::RATES[6], tc);
            pkts.push(AncPacket { c: false, line: 9, hoffset: 0, stream: None, did: st2110_40::ATC_DID, sdid: st2110_40::ATC_SDID, udw: st2110_40::atc_from_word(&word) });
        }
        // Captions on each fourth frame: a 25 fps CDP (CEA-708 has no 100 fps).
        if cc_on && frame.is_multiple_of(4) {
            // ART: the next row as soon as the last row is out. Else the caption again each 5 s.
            if caps.queue.is_empty() && (art_on || meters_on || caps.last.is_none_or(|t| t.elapsed() >= Duration::from_secs(5))) {
                let row = if meters_on { art::frame(art::METERS, frame / 4, main_lr()) } else if art_on { art::frame(art::DANCE, frame / 4, None) } else { caption.clone() };
                caps.queue.extend(caption_burst(&row));
                caps.last = Some(Instant::now());
                lock(gen()).cap_now = row;
            }
            let pair = caps.queue.pop_front().unwrap_or([0, 0]);
            pkts.push(AncPacket { c: false, line: 10, hoffset: 0, stream: None, did: st2110_40::CDP_DID, sdid: st2110_40::CDP_SDID, udw: st2110_40::cdp(cdp_rate, cdp_seq, pair) });
            cdp_seq = cdp_seq.wrapping_add(1);
        }
        let song = if meters_on { art::frame(art::METERS, frame / 12, main_lr()) } else if art_on { art::frame(art::DANCE, frame / 12 + 7, None) } else { song };
        if meta_on && !song.is_empty() {
            let mut b = song.clone().into_bytes();
            while b.len() > 255 {
                b.pop();
            }
            // Do not cut a UTF-8 character in half.
            while !b.is_empty() && std::str::from_utf8(&b).is_err() {
                b.pop();
            }
            pkts.push(AncPacket { c: false, line: 11, hoffset: 0, stream: None, did: st2110_40::TEXT_DID, sdid: st2110_40::TEXT_SDID, udw: b });
        }
        let ts = ((frame as u128 * 90_000 / FPS as u128) & 0xFFFF_FFFF) as u32;
        let mut p = st2110_40::rtp_header(true, PT, seq, ts, ssrc).to_vec();
        p.extend_from_slice(&st2110_40::payload(esn, 0, &pkts));
        seq = seq.wrapping_add(1);
        if seq == 0 {
            esn = esn.wrapping_add(1);
        }
        let res = sock.as_ref().map(|s| s.send_to(&p, SocketAddrV4::new(dest, port)));
        let mut g = lock(gen());
        g.meta_now = if meta_on { song } else { String::new() };
        g.frames += 1;
        g.last_tc = tc100_text(&tc);
        match res {
            Some(Err(e)) => g.error = format!("send to {dest}:{port}: {e}"),
            _ => g.error.clear(),
        }
    }
}

/// Gives the generator's part of GET /api/anc. Why: the face shows these fields on the M5040G.
pub(crate) fn gen_json() -> Value {
    let g = lock(gen());
    json!({
        "enable": g.enable, "name": g.name, "caption": g.caption, "song": g.song, "text": g.text, "art": g.art, "meters": g.meters,
        "art_names": if g.art { art::NAMES[art::DANCE].to_string() } else { String::new() },
        "cap_now": if g.enable { g.cap_now.clone() } else { String::new() }, "meta_now": if g.enable { g.meta_now.clone() } else { String::new() },
        "rate": TC_NAME,
        "tc": g.tc, "cc": g.cc, "meta": g.meta, "group": g.group, "port": g.port,
        "frames": g.frames, "timecode": g.last_tc, "error": g.error,
        "dest": if wbs_common::dry_run() { format!("127.0.0.1:{}", g.port) } else { format!("{}:{}", g.group, g.port) },
        "up_s": g.started.map(|t| t.elapsed().as_secs()).unwrap_or(0),
        // The install profile: the reason why the generator must not send now (the face shows the yellow dot alarm), or null.
        "refused": wbs_common::profile::refuse_transmit(),
    })
}

/// Applies the `gen` object of POST /api/anc. It refuses a group that is not IPv4 and a port of 0.
///
/// Why: the API and the saved settings (store.rs) set the generator through the same checks.
pub(crate) fn gen_post(o: &Map<String, Value>) -> Result<(), String> {
    let mut g = lock(gen());
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let b = |k: &str| o.get(k).and_then(Value::as_bool);
    if let Some(v) = s("name") {
        g.name = v.trim().chars().take(64).collect();
    }
    if let Some(v) = s("caption") {
        g.caption = v.chars().take(32).collect();
    }
    if let Some(v) = s("text") {
        g.text = v.chars().take(255).collect();
    }
    if let Some(v) = b("art") {
        g.art = v;
        if v { g.meters = false; }
    }
    if let Some(v) = b("meters") {
        g.meters = v;
        if v { g.art = false; }
    }
    if let Some(v) = s("group") {
        let ip: Ipv4Addr = v.trim().parse().map_err(|_| format!("group {v}: not an IPv4 address"))?;
        g.group = ip.to_string();
    }
    if let Some(p) = o.get("port").and_then(Value::as_u64) {
        g.port = u16::try_from(p).ok().filter(|p| *p > 0).ok_or("port 1 … 65535")?;
    }
    if let Some(v) = b("tc") {
        g.tc = v;
    }
    if let Some(v) = b("cc") {
        g.cc = v;
    }
    if let Some(v) = b("meta") {
        g.meta = v;
    }
    if let Some(v) = b("enable") {
        if v && !g.enable {
            g.started = Some(Instant::now());
            g.frames = 0;
        }
        if !v {
            g.started = None;
        }
        g.enable = v;
    }
    Ok(())
}

/// Gives the generator as a device of the plugin: its group:port, its SAP name and what it carries.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let g = lock(gen());
    let dest = if wbs_common::dry_run() { format!("127.0.0.1:{}", g.port) } else { format!("{}:{}", g.group, g.port) };
    wbs_plugin::Device {
        id: "adg-40".into(),
        label: "M5040G".into(),
        kind: "anc-generator".into(),
        on: g.enable,
        reads: vec![TC_NAME.into()],
        endpoints: vec!["/api/anc#gen".into()],
        extra: json!({
            "group": g.group, "port": g.port, "dest": dest, "sap": g.name, "enabled": g.enable,
            "tc": g.tc, "cc": g.cc, "meta": g.meta, "error": g.error,
        }),
        ..Default::default()
    }
}

/// Gives the L and R of the main meters (the patchbay's meter tap) in dBFS, or None without a patchbay.
///
/// Why: ART's METERS piece mirrors them (user, 2026-12-12: "it they mirroed the audio level meters").
fn main_lr() -> Option<(f64, f64)> {
    let v = services::patchbay().meter_levels();
    v["left_db"].as_f64().zip(v["right_db"].as_f64())
}
