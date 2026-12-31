// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040R receiver: its state, the join of a stream, the read of each packet and its part of the API (Application Programming Interface).
//!
//! Why a separate file: the receiver is one job, and the generator (generator.rs) is another. Used by lib.rs (the API,
//! the devices list and the start) and store.rs (the settings).

use serde_json::{json, Map, Value};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_plugin::services;

use crate::st2110_40::{self, Timecode};
use crate::{default_group, lock, DEFAULT_PORT, FPS};

/// The count, the line and the last time of one DID (Data Identifier) / SDID (Secondary Data Identifier). Why: the face lists each DID / SDID that came.
#[derive(Default)]
pub(crate) struct DataIdentifierStatistics {
    count: u64,
    line: u16,
    last: f64,
}

/// The settings of the receiver and what came.
///
/// Why: the API, the receive thread and the saved settings share this state through one mutex.
#[derive(Default)]
pub(crate) struct Receiver {
    pub(crate) enable: bool,
    /// The Discovery key of the stream that it takes ("" = the group and port below).
    pub(crate) source: String,
    pub(crate) source_name: String,
    pub(crate) group: String,
    pub(crate) port: u16,
    // What came.
    packets: u64,
    anc: u64,
    sequence_gaps: u64,
    parity_errors: u64,
    checksum_errors: u64,
    truncated: u64,
    not_anc: u64,
    from: String,
    payload_type: u8,
    last_at: f64,
    last_sequence: Option<u16>,
    data_identifiers: BTreeMap<(u8, u8), DataIdentifierStatistics>,
    timecode: String,
    caption: String,
    captions_now: String,
    text: String,
    cdp_bad: u64,
    error: String,
    /// Packets each second (the last second).
    packets_per_second: f64,
    /// The frames each second of the stream (the exactframerate of its SDP (Session Description Protocol); TC100 when the SDP does not give it).
    /// Above 30 fps, the ATC (Ancillary Time Code) carries frame groups.
    frames_per_second: u64,
}

impl Receiver {
    /// Gives the metadata text while the stream still carries it (heard in the last `max` seconds). Why: a display shows it.
    pub(crate) fn text_now(&self, now: f64, maximum_age: f64) -> Option<&str> {
        self.fresh((st2110_40::TEXT_DID, st2110_40::TEXT_SDID), now, maximum_age).then_some(self.text.as_str()).filter(|text| !text.trim().is_empty())
    }
    /// Gives the last full caption row while the stream still carries captions. Why: a display shows it.
    pub(crate) fn caption_now(&self, now: f64, maximum_age: f64) -> Option<&str> {
        self.fresh((st2110_40::CDP_DID, st2110_40::CDP_SDID), now, maximum_age).then_some(self.caption.as_str()).filter(|text| !text.trim().is_empty())
    }
    /// Gives the time of the last packet (0: none). Why: a display tells if its stream is there.
    pub(crate) fn heard_at(&self) -> f64 {
        self.last_at
    }
    /// Tells if a DID / SDID came in the last `max` seconds. Why: text_now and caption_now.
    fn fresh(&self, did: (u8, u8), now: f64, maximum_age: f64) -> bool {
        self.data_identifiers.get(&did).is_some_and(|statistics| now - statistics.last < maximum_age)
    }
}

/// Gives the receiver's state (made on the first call).
///
/// Why: the Tap has one M5040R. All threads and the API find it here.
pub(crate) fn receiver_state() -> &'static Mutex<Receiver> {
    static RECEIVER: OnceLock<Mutex<Receiver>> = OnceLock::new();
    RECEIVER.get_or_init(|| Mutex::new(Receiver { group: default_group().to_string(), port: DEFAULT_PORT, frames_per_second: FPS, ..Default::default() }))
}

/// Increases each time that the receiver must join again. Why: the receive thread compares it to its own count.
static RECEIVER_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Gives the ST 2110-40 streams that Discovery heard (an SDP with smpte291).
///
/// Why: the SOURCE list on the face and a POST by Discovery key use these streams.
pub(crate) fn anc_sources() -> Vec<Value> {
    services::discovery()
        .sources()
        .into_iter()
        .filter(|source| source["sdp"].as_str().is_some_and(|description| description.to_ascii_lowercase().contains("smpte291")))
        .collect()
}

/// Gives the (group, port) of the first m= line of an SDP.
///
/// Why: a stream picked by its Discovery key gives only its SDP. The receiver must join its group and port.
pub fn sdp_destination(sdp: &str) -> Option<(Ipv4Addr, u16)> {
    let mut port = None;
    let mut group = None;
    for line in sdp.lines().map(str::trim) {
        if let Some(media) = line.strip_prefix("m=") {
            if port.is_none() {
                port = media.split_whitespace().nth(1).and_then(|port_text| port_text.parse().ok());
            }
        } else if let Some(connection) = line.strip_prefix("c=IN IP4 ") {
            if group.is_none() || port.is_some() {
                group = connection.split('/').next().and_then(|group_text| group_text.trim().parse().ok());
            }
        }
    }
    Some((group?, port?))
}

/// Gives the exactframerate of an SDP, rounded to whole frames (30000/1001 → 30).
///
/// Why: above 30 fps, the ATC carries frame groups. The receiver needs the rate to show the true frame.
pub fn sdp_fps(sdp: &str) -> Option<u64> {
    let rate_text = sdp.split("exactframerate=").nth(1)?.split([';', '\r', '\n', ' ']).next()?;
    let (numerator_text, denominator_text) = rate_text.split_once('/').unwrap_or((rate_text, "1"));
    let (numerator, denominator): (f64, f64) = (numerator_text.trim().parse().ok()?, denominator_text.trim().parse().ok()?);
    (denominator > 0.0).then(|| (numerator / denominator).round() as u64)
}

/// Applies the `rx` object of POST /api/anc. A new source, group, port or enable clears the counts and joins again.
///
/// Why: the face and the parameters change the receiver through it.
pub(crate) fn receiver_post(body: &Map<String, Value>) -> Result<(), String> {
    let mut receiver = lock(receiver_state());
    let mut rejoin = false;
    if let Some(source) = body.get("src").and_then(Value::as_str) {
        if source.is_empty() {
            receiver.source.clear();
            receiver.source_name.clear();
        } else {
            let found = anc_sources().into_iter().find(|candidate| candidate["key"].as_str() == Some(source) || candidate["name"].as_str() == Some(source));
            let source_entry = found.ok_or_else(|| format!("no ST 2110-40 stream {source} heard"))?;
            let (group, port) = sdp_destination(source_entry["sdp"].as_str().unwrap_or_default()).ok_or("its SDP has no group and port")?;
            receiver.source = source_entry["key"].as_str().unwrap_or(source).to_string();
            receiver.source_name = source_entry["name"].as_str().unwrap_or(source).to_string();
            receiver.group = group.to_string();
            receiver.port = port;
            receiver.frames_per_second = sdp_fps(source_entry["sdp"].as_str().unwrap_or_default()).unwrap_or(FPS);
        }
        rejoin = true;
    }
    if let Some(value) = body.get("group").and_then(Value::as_str) {
        let ip: Ipv4Addr = value.trim().parse().map_err(|_| format!("group {value}: not an IPv4 address"))?;
        receiver.group = ip.to_string();
        receiver.source.clear();
        receiver.source_name.clear();
        receiver.frames_per_second = FPS;
        rejoin = true;
    }
    if let Some(port) = body.get("port").and_then(Value::as_u64) {
        receiver.port = u16::try_from(port).ok().filter(|candidate| *candidate > 0).ok_or("port 1 … 65535")?;
        rejoin = true;
    }
    if let Some(value) = body.get("enable").and_then(Value::as_bool) {
        receiver.enable = value;
        rejoin = true;
    }
    if body.get("clear").and_then(Value::as_bool) == Some(true) {
        clear_counts(&mut receiver);
    }
    if rejoin {
        clear_counts(&mut receiver);
        RECEIVER_GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Sets all counts and readings to zero, and keeps the settings.
///
/// Why: the ERRORS click and each new join start the counts again.
fn clear_counts(receiver: &mut Receiver) {
    let keep = (receiver.enable, receiver.source.clone(), receiver.source_name.clone(), receiver.group.clone(), receiver.port, receiver.frames_per_second);
    *receiver = Receiver { enable: keep.0, source: keep.1, source_name: keep.2, group: keep.3, port: keep.4, frames_per_second: keep.5, ..Default::default() };
}

/// Opens a UDP (User Datagram Protocol) socket on the port and joins the group on each interface. The read timeout is 250 milliseconds.
///
/// Why: the receiver must hear the group on any interface, and the receive thread must see a change of settings soon.
pub(crate) fn in_socket(group: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    wbs_sys::reuse_port(&socket);
    // Linux and macOS bind to the group itself: the socket then gets only what goes to that group, not each group
    // that this machine joined on the port. Windows binds only the port.
    let bind = if cfg!(windows) { Ipv4Addr::UNSPECIFIED } else { group };
    socket.bind(&SockAddr::from(SocketAddrV4::new(bind, port)))?;
    if group.is_multicast() {
        let mut joined = 0;
        for (interface_index, _) in wbs_sys::interfaces() {
            if wbs_net::join_multicast_version_4(&socket, &group, socket2::InterfaceIndexOrAddress::Index(interface_index)).is_ok() {
                joined += 1;
            }
        }
        if joined == 0 {
            // Local only (Tap #9): wbs_net refuses the join.
            wbs_net::join_multicast_version_4(&socket, &group, socket2::InterfaceIndexOrAddress::Address(Ipv4Addr::UNSPECIFIED))?;
        }
    }
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    Ok(socket.into())
}

/// Receives the datagrams of the stream while the receiver is on, and measures the packets each second.
///
/// Why: this thread is the receiver. It joins again when RX_GEN changes.
pub(crate) fn receiver_loop() {
    let mut joined: Option<(u64, UdpSocket, Ipv4Addr)> = None;
    let mut buffer = vec![0u8; 9000];
    let mut window = (Instant::now(), 0u64);
    loop {
        let (enable, group, port) = {
            let receiver = lock(receiver_state());
            (receiver.enable, receiver.group.parse::<Ipv4Addr>().ok(), receiver.port)
        };
        let generation_now = RECEIVER_GENERATION.load(Ordering::Relaxed);
        if !enable || group.is_none() {
            joined = None;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let group = group.unwrap_or(Ipv4Addr::UNSPECIFIED);
        if joined.as_ref().is_none_or(|(joined_generation, _, _)| *joined_generation != generation_now) {
            match in_socket(group, port) {
                Ok(socket) => {
                    lock(receiver_state()).error.clear();
                    joined = Some((generation_now, socket, group));
                }
                Err(error) => {
                    lock(receiver_state()).error = format!("join {group}:{port}: {error}");
                    joined = None;
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let Some((_, sock, _)) = joined.as_ref() else { continue };
        let got = sock.recv_from(&mut buffer);
        let now = wbs_common::now_seconds();
        if window.0.elapsed() >= Duration::from_secs(1) {
            let mut receiver = lock(receiver_state());
            receiver.packets_per_second = (receiver.packets - window.1) as f64 / window.0.elapsed().as_secs_f64();
            window = (Instant::now(), receiver.packets);
        }
        let Ok((n, from)) = got else { continue };
        take(&buffer[..n], &from.to_string(), now);
    }
}

/// Reads one datagram: the RTP (Real-time Transport Protocol) header, the sequence, each ANC (ancillary data) packet, its errors and what it carries.
///
/// Why: the receive thread and the tests give each datagram to this one reader.
fn take(bytes: &[u8], from: &str, now: f64) {
    read(&mut lock(receiver_state()), bytes, from, now);
}

/// Reads one datagram into a receiver `r` (see take). Why: each turret and panel display (panels.rs) is a receiver of
/// its own, and reads a datagram as the M5040R does.
pub(crate) fn read(receiver: &mut Receiver, bytes: &[u8], from: &str, now: f64) {
    receiver.packets += 1;
    receiver.last_at = now;
    receiver.from = from.split(':').next().unwrap_or(from).to_string();
    let Some((_marker, payload_type, sequence, _timestamp, _ssrc, body)) = st2110_40::parse_rtp(bytes) else {
        receiver.not_anc += 1;
        return;
    };
    receiver.payload_type = payload_type;
    if let Some(previous) = receiver.last_sequence {
        if sequence != previous.wrapping_add(1) {
            receiver.sequence_gaps += 1;
        }
    }
    receiver.last_sequence = Some(sequence);
    read_payload(receiver, body, now);
}

/// Reads one RFC 8331 payload into a receiver: each ANC packet, its errors and what it carries. Why: a display that
/// reads an MXL (Media eXchange Layer) flow has the payload only, with no RTP header.
pub(crate) fn read_payload(receiver: &mut Receiver, body: &[u8], now: f64) {
    receiver.last_at = now;
    let Some(payload) = st2110_40::parse_payload(body) else {
        receiver.not_anc += 1;
        return;
    };
    if payload.truncated {
        receiver.truncated += 1;
    }
    for decoded in payload.packets {
        receiver.anc += 1;
        receiver.parity_errors += decoded.parity_errors as u64;
        if !decoded.checksum_ok {
            receiver.checksum_errors += 1;
        }
        let key = (decoded.packet.did, decoded.packet.sdid);
        let statistics = receiver.data_identifiers.entry(key).or_default();
        statistics.count += 1;
        statistics.line = decoded.packet.line;
        statistics.last = now;
        match key {
            (st2110_40::ATC_DID, st2110_40::ATC_SDID) => {
                if let Some(tc) = st2110_40::atc_read(&decoded.packet.udw) {
                    receiver.timecode = atc_text(tc, st2110_40::atc_sub(&decoded.packet.udw), receiver.frames_per_second);
                }
            }
            (st2110_40::CDP_DID, st2110_40::CDP_SDID) => match st2110_40::cdp_read(&decoded.packet.udw) {
                Some((_, ok, pairs)) => {
                    if !ok {
                        receiver.cdp_bad += 1;
                    }
                    for [first, second] in pairs {
                        caption_byte_pair(receiver, first, second);
                    }
                }
                None => receiver.cdp_bad += 1,
            },
            (st2110_40::TEXT_DID, st2110_40::TEXT_SDID) => {
                receiver.text = String::from_utf8_lossy(&decoded.packet.udw).into_owned();
            }
            _ => {}
        }
    }
}

/// Gives the ATC as the stream counts it. Above 30 fps, the frame field holds the frame group (pairs at 50 / 60,
/// quads at 100, as in the TCG's (Timecode Generator) LTC (Linear Timecode)). Bits 27 / 43 give the frame in the group.
///
/// Why: a TC100 ATC shows the true frame 0-99, the same as the TCG.
fn atc_text(tc: Timecode, sub: u8, fps: u64) -> String {
    let group_size = wbs_generators::ltc::group(fps) as u8;
    if group_size <= 1 {
        return tc.to_string();
    }
    let frame = tc.frames as u32 * group_size as u32 + (sub % group_size) as u32;
    format!("{:02}:{:02}:{:02}{}{:02}", tc.hours, tc.minutes, tc.seconds, if tc.drop_frame { ';' } else { ':' }, frame)
}

/// Reads one CEA-608 field 1 byte pair. A control code (first byte 0x10-0x1F) ends a row on a carriage return.
/// Characters add to the row.
///
/// Why: the face shows the last full caption row, as a 608 decoder shows it.
fn caption_byte_pair(receiver: &mut Receiver, first: u8, second: u8) {
    if first == 0 && second == 0 {
        return;
    }
    if (0x10..=0x1F).contains(&first) {
        if (first == 0x14 || first == 0x1C) && (second == 0x2D || second == 0x2F || second == 0x2C) {
            // CR / EOC / EDM: the row that is in progress becomes the caption now.
            if !receiver.captions_now.is_empty() {
                receiver.caption = std::mem::take(&mut receiver.captions_now);
            }
        }
        return;
    }
    for byte in [first, second] {
        if (0x20..0x7F).contains(&byte) {
            receiver.captions_now.push(byte as char);
        }
    }
    if receiver.captions_now.len() >= 32 {
        receiver.caption = std::mem::take(&mut receiver.captions_now);
    }
}

/// Gives the receiver's part of GET /api/anc. Why: the face shows these fields on the M5040R.
pub(crate) fn receiver_json() -> Value {
    let receiver = lock(receiver_state());
    let now = wbs_common::now_seconds();
    json!({
        "enable": receiver.enable, "src": receiver.source, "src_name": receiver.source_name, "group": receiver.group, "port": receiver.port,
        "packets": receiver.packets, "anc": receiver.anc, "pps": (receiver.packets_per_second * 10.0).round() / 10.0,
        "seq_gaps": receiver.sequence_gaps, "parity_errors": receiver.parity_errors, "checksum_errors": receiver.checksum_errors,
        "truncated": receiver.truncated, "not_anc": receiver.not_anc, "cdp_bad": receiver.cdp_bad,
        "from": receiver.from, "pt": receiver.payload_type, "fps": receiver.frames_per_second,
        "age_s": if receiver.last_at > 0.0 { ((now - receiver.last_at) * 10.0).round() / 10.0 } else { -1.0 },
        "timecode": receiver.timecode, "caption": if receiver.captions_now.is_empty() { receiver.caption.clone() } else { receiver.captions_now.clone() },
        "text": receiver.text, "error": receiver.error,
        "dids": receiver.data_identifiers.iter().map(|((data_identifier, secondary_identifier), statistics)| json!({
            "did": format!("0x{data_identifier:02X}"), "sdid": format!("0x{secondary_identifier:02X}"), "name": st2110_40::name_of(*data_identifier, *secondary_identifier),
            "count": statistics.count, "line": statistics.line, "age_s": ((now - statistics.last) * 10.0).round() / 10.0,
        })).collect::<Vec<_>>(),
    })
}

/// Gives the receiver as a device of the plugin: its group:port and the stream that it takes.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let receiver = lock(receiver_state());
    let gp = format!("{}:{}", receiver.group, receiver.port);
    wbs_plugin::Device {
        id: "adr-40".into(),
        label: "M5040R".into(),
        kind: "anc-receiver".into(),
        on: receiver.enable,
        reads: if !receiver.enable { Vec::new() } else if receiver.source.is_empty() { vec![gp.clone()] } else { vec![receiver.source.clone()] },
        endpoints: vec!["/api/anc#rx".into()],
        extra: json!({
            "group": receiver.group, "port": receiver.port, "group_port": gp, "src": receiver.source, "sap": receiver.source_name,
            "enabled": receiver.enable, "pps": (receiver.packets_per_second * 10.0).round() / 10.0, "error": receiver.error,
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::tc100;
    use wbs_anc_wire::caption_burst;
    use crate::st2110_40::AncPacket;
    use crate::PAYLOAD_TYPE;

    #[test]
    fn sdp_fps_reads_the_rate() {
        assert_eq!(sdp_fps("a=fmtp:100 DID_SDID={0x60,0x60};exactframerate=100\r\n"), Some(100));
        assert_eq!(sdp_fps("a=fmtp:100 exactframerate=30000/1001\r\n"), Some(30));
        assert_eq!(atc_text(Timecode { hours: 1, minutes: 2, seconds: 3, frames: 21, drop_frame: false }, 3, 100), "01:02:03:87");
    }

    #[test]
    fn sdp_destination_reads_the_media_group() {
        let sdp = "v=0\r\nc=IN IP4 239.1.1.1/32\r\nm=video 5040 RTP/AVP 100\r\nc=IN IP4 239.40.9.1/32\r\n";
        assert_eq!(sdp_destination(sdp), Some(("239.40.9.1".parse().unwrap(), 5040)));
    }

    #[test]
    fn captions_build_a_row() {
        let mut receiver = Receiver::default();
        for pair in caption_burst("HELLO") {
            caption_byte_pair(&mut receiver, pair[0], pair[1]);
        }
        caption_byte_pair(&mut receiver, 0x14, 0x2D);
        assert_eq!(receiver.caption, "HELLO");
    }

    #[test]
    fn generator_frame_received() {
        // The receiver reads back what the generator writes for a frame.
        let tc = tc100(100 * 3600 + 87);
        let word = wbs_generators::ltc::word(&wbs_generators::ltc::RATES[6], tc);
        let packets = vec![
            AncPacket { colour_difference: false, line: 9, horizontal_offset: 0, stream: None, did: 0x60, sdid: 0x60, udw: st2110_40::atc_from_word(&word) },
            AncPacket { colour_difference: false, line: 11, horizontal_offset: 0, stream: None, did: 0x50, sdid: 0x01, udw: b"META".to_vec() },
        ];
        let mut packet = st2110_40::rtp_header(true, PAYLOAD_TYPE, 1, 0, 1).to_vec();
        packet.extend_from_slice(&st2110_40::payload(0, 0, &packets));
        take(&packet, "10.0.0.1:5040", 1.0);
        let receiver = lock(receiver_state());
        assert_eq!((receiver.timecode.as_str(), receiver.text.as_str(), receiver.checksum_errors), ("01:00:00:87", "META", 0));
    }
}
