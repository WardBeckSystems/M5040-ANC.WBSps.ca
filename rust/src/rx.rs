// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The M5040R receiver: its state, the join of a stream, the read of each packet and its part of the API.
//!
//! Why a separate file: the receiver is one job, and the generator (gen.rs) is another. Used by lib.rs (the API,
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

/// The count, the line and the last time of one DID / SDID. Why: the face lists each DID / SDID that came.
#[derive(Default)]
pub(crate) struct DidStat {
    count: u64,
    line: u16,
    last: f64,
}

/// The settings of the receiver and what came.
///
/// Why: the API, the receive thread and the saved settings share this state through one mutex.
#[derive(Default)]
pub(crate) struct Rx {
    pub(crate) enable: bool,
    /// The Discovery key of the stream that it takes ("" = the group and port below).
    pub(crate) src: String,
    pub(crate) src_name: String,
    pub(crate) group: String,
    pub(crate) port: u16,
    // What came.
    packets: u64,
    anc: u64,
    seq_gaps: u64,
    parity_errors: u64,
    checksum_errors: u64,
    truncated: u64,
    not_anc: u64,
    from: String,
    pt: u8,
    last_at: f64,
    last_seq: Option<u16>,
    dids: BTreeMap<(u8, u8), DidStat>,
    timecode: String,
    caption: String,
    captions_now: String,
    text: String,
    cdp_bad: u64,
    error: String,
    /// Packets each second (the last second).
    pps: f64,
    /// The frames each second of the stream (the exactframerate of its SDP; TC100 when the SDP does not give it).
    /// Above 30 fps, the ATC carries frame groups.
    fps: u64,
}

impl Rx {
    /// Gives the metadata text while the stream still carries it (heard in the last `max` seconds). Why: a display shows it.
    pub(crate) fn text_now(&self, now: f64, max: f64) -> Option<&str> {
        self.fresh((st2110_40::TEXT_DID, st2110_40::TEXT_SDID), now, max).then_some(self.text.as_str()).filter(|t| !t.trim().is_empty())
    }
    /// Gives the last full caption row while the stream still carries captions. Why: a display shows it.
    pub(crate) fn caption_now(&self, now: f64, max: f64) -> Option<&str> {
        self.fresh((st2110_40::CDP_DID, st2110_40::CDP_SDID), now, max).then_some(self.caption.as_str()).filter(|t| !t.trim().is_empty())
    }
    /// Gives the time of the last packet (0: none). Why: a display tells if its stream is there.
    pub(crate) fn heard_at(&self) -> f64 {
        self.last_at
    }
    /// Tells if a DID / SDID came in the last `max` seconds. Why: text_now and caption_now.
    fn fresh(&self, did: (u8, u8), now: f64, max: f64) -> bool {
        self.dids.get(&did).is_some_and(|d| now - d.last < max)
    }
}

/// Gives the receiver's state (made on the first call).
///
/// Why: the Tap has one M5040R. All threads and the API find it here.
pub(crate) fn rx() -> &'static Mutex<Rx> {
    static R: OnceLock<Mutex<Rx>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Rx { group: default_group().to_string(), port: DEFAULT_PORT, fps: FPS, ..Default::default() }))
}

/// Increases each time that the receiver must join again. Why: the receive thread compares it to its own count.
static RX_GEN: AtomicU64 = AtomicU64::new(0);

/// Gives the ST 2110-40 streams that Discovery heard (an SDP with smpte291).
///
/// Why: the SOURCE list on the face and a POST by Discovery key use these streams.
pub(crate) fn anc_sources() -> Vec<Value> {
    services::discovery()
        .sources()
        .into_iter()
        .filter(|s| s["sdp"].as_str().is_some_and(|d| d.to_ascii_lowercase().contains("smpte291")))
        .collect()
}

/// Gives the (group, port) of the first m= line of an SDP.
///
/// Why: a stream picked by its Discovery key gives only its SDP. The receiver must join its group and port.
pub fn sdp_dest(sdp: &str) -> Option<(Ipv4Addr, u16)> {
    let mut port = None;
    let mut group = None;
    for l in sdp.lines().map(str::trim) {
        if let Some(m) = l.strip_prefix("m=") {
            if port.is_none() {
                port = m.split_whitespace().nth(1).and_then(|p| p.parse().ok());
            }
        } else if let Some(c) = l.strip_prefix("c=IN IP4 ") {
            if group.is_none() || port.is_some() {
                group = c.split('/').next().and_then(|g| g.trim().parse().ok());
            }
        }
    }
    Some((group?, port?))
}

/// Gives the exactframerate of an SDP, rounded to whole frames (30000/1001 → 30).
///
/// Why: above 30 fps, the ATC carries frame groups. The receiver needs the rate to show the true frame.
pub fn sdp_fps(sdp: &str) -> Option<u64> {
    let v = sdp.split("exactframerate=").nth(1)?.split([';', '\r', '\n', ' ']).next()?;
    let (n, d) = v.split_once('/').unwrap_or((v, "1"));
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (d > 0.0).then(|| (n / d).round() as u64)
}

/// Applies the `rx` object of POST /api/anc. A new source, group, port or enable clears the counts and joins again.
///
/// Why: the face and the parameters change the receiver through it.
pub(crate) fn rx_post(o: &Map<String, Value>) -> Result<(), String> {
    let mut r = lock(rx());
    let mut rejoin = false;
    if let Some(src) = o.get("src").and_then(Value::as_str) {
        if src.is_empty() {
            r.src.clear();
            r.src_name.clear();
        } else {
            let s = anc_sources().into_iter().find(|s| s["key"].as_str() == Some(src) || s["name"].as_str() == Some(src));
            let s = s.ok_or_else(|| format!("no ST 2110-40 stream {src} heard"))?;
            let (g, p) = sdp_dest(s["sdp"].as_str().unwrap_or_default()).ok_or("its SDP has no group and port")?;
            r.src = s["key"].as_str().unwrap_or(src).to_string();
            r.src_name = s["name"].as_str().unwrap_or(src).to_string();
            r.group = g.to_string();
            r.port = p;
            r.fps = sdp_fps(s["sdp"].as_str().unwrap_or_default()).unwrap_or(FPS);
        }
        rejoin = true;
    }
    if let Some(v) = o.get("group").and_then(Value::as_str) {
        let ip: Ipv4Addr = v.trim().parse().map_err(|_| format!("group {v}: not an IPv4 address"))?;
        r.group = ip.to_string();
        r.src.clear();
        r.src_name.clear();
        r.fps = FPS;
        rejoin = true;
    }
    if let Some(p) = o.get("port").and_then(Value::as_u64) {
        r.port = u16::try_from(p).ok().filter(|p| *p > 0).ok_or("port 1 … 65535")?;
        rejoin = true;
    }
    if let Some(v) = o.get("enable").and_then(Value::as_bool) {
        r.enable = v;
        rejoin = true;
    }
    if o.get("clear").and_then(Value::as_bool) == Some(true) {
        clear_counts(&mut r);
    }
    if rejoin {
        clear_counts(&mut r);
        RX_GEN.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Sets all counts and readings to zero, and keeps the settings.
///
/// Why: the ERRORS click and each new join start the counts again.
fn clear_counts(r: &mut Rx) {
    let keep = (r.enable, r.src.clone(), r.src_name.clone(), r.group.clone(), r.port, r.fps);
    *r = Rx { enable: keep.0, src: keep.1, src_name: keep.2, group: keep.3, port: keep.4, fps: keep.5, ..Default::default() };
}

/// Opens a UDP socket on the port and joins the group on each interface. The read timeout is 250 ms.
///
/// Why: the receiver must hear the group on any interface, and the receive thread must see a change of settings soon.
pub(crate) fn in_socket(group: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    wbs_sys::reuse_port(&s);
    // Linux and macOS bind to the group itself: the socket then gets only what goes to that group, not each group
    // that this machine joined on the port. Windows binds only the port.
    let bind = if cfg!(windows) { Ipv4Addr::UNSPECIFIED } else { group };
    s.bind(&SockAddr::from(SocketAddrV4::new(bind, port)))?;
    if group.is_multicast() {
        let mut joined = 0;
        for (idx, _) in wbs_sys::interfaces() {
            if wbs_net::join_v4(&s, &group, socket2::InterfaceIndexOrAddress::Index(idx)).is_ok() {
                joined += 1;
            }
        }
        if joined == 0 {
            // Local only (Tap #9): wbs_net refuses the join.
            wbs_net::join_v4(&s, &group, socket2::InterfaceIndexOrAddress::Address(Ipv4Addr::UNSPECIFIED))?;
        }
    }
    s.set_read_timeout(Some(Duration::from_millis(250)))?;
    Ok(s.into())
}

/// Receives the datagrams of the stream while the receiver is on, and measures the packets each second.
///
/// Why: this thread is the receiver. It joins again when RX_GEN changes.
pub(crate) fn rx_loop() {
    let mut joined: Option<(u64, UdpSocket, Ipv4Addr)> = None;
    let mut buf = vec![0u8; 9000];
    let mut window = (Instant::now(), 0u64);
    loop {
        let (enable, group, port) = {
            let r = lock(rx());
            (r.enable, r.group.parse::<Ipv4Addr>().ok(), r.port)
        };
        let gen_now = RX_GEN.load(Ordering::Relaxed);
        if !enable || group.is_none() {
            joined = None;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let group = group.unwrap_or(Ipv4Addr::UNSPECIFIED);
        if joined.as_ref().is_none_or(|(g, _, _)| *g != gen_now) {
            match in_socket(group, port) {
                Ok(s) => {
                    lock(rx()).error.clear();
                    joined = Some((gen_now, s, group));
                }
                Err(e) => {
                    lock(rx()).error = format!("join {group}:{port}: {e}");
                    joined = None;
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let Some((_, sock, _)) = joined.as_ref() else { continue };
        let got = sock.recv_from(&mut buf);
        let now = wbs_common::now_f64();
        if window.0.elapsed() >= Duration::from_secs(1) {
            let mut r = lock(rx());
            r.pps = (r.packets - window.1) as f64 / window.0.elapsed().as_secs_f64();
            window = (Instant::now(), r.packets);
        }
        let Ok((n, from)) = got else { continue };
        take(&buf[..n], &from.to_string(), now);
    }
}

/// Reads one datagram: the RTP header, the sequence, each ANC packet, its errors and what it carries.
///
/// Why: the receive thread and the tests give each datagram to this one reader.
fn take(b: &[u8], from: &str, now: f64) {
    read(&mut lock(rx()), b, from, now);
}

/// Reads one datagram into a receiver `r` (see take). Why: each turret and panel display (panels.rs) is a receiver of
/// its own, and reads a datagram as the M5040R does.
pub(crate) fn read(r: &mut Rx, b: &[u8], from: &str, now: f64) {
    r.packets += 1;
    r.last_at = now;
    r.from = from.split(':').next().unwrap_or(from).to_string();
    let Some((_marker, pt, seq, _ts, _ssrc, body)) = st2110_40::parse_rtp(b) else {
        r.not_anc += 1;
        return;
    };
    r.pt = pt;
    if let Some(prev) = r.last_seq {
        if seq != prev.wrapping_add(1) {
            r.seq_gaps += 1;
        }
    }
    r.last_seq = Some(seq);
    read_payload(r, body, now);
}

/// Reads one RFC 8331 payload into a receiver: each ANC packet, its errors and what it carries. Why: a display that
/// reads an MXL flow has the payload only, with no RTP header.
pub(crate) fn read_payload(r: &mut Rx, body: &[u8], now: f64) {
    r.last_at = now;
    let Some(p) = st2110_40::parse_payload(body) else {
        r.not_anc += 1;
        return;
    };
    if p.truncated {
        r.truncated += 1;
    }
    for d in p.packets {
        r.anc += 1;
        r.parity_errors += d.parity_errors as u64;
        if !d.checksum_ok {
            r.checksum_errors += 1;
        }
        let k = (d.packet.did, d.packet.sdid);
        let e = r.dids.entry(k).or_default();
        e.count += 1;
        e.line = d.packet.line;
        e.last = now;
        match k {
            (st2110_40::ATC_DID, st2110_40::ATC_SDID) => {
                if let Some(tc) = st2110_40::atc_read(&d.packet.udw) {
                    r.timecode = atc_text(tc, st2110_40::atc_sub(&d.packet.udw), r.fps);
                }
            }
            (st2110_40::CDP_DID, st2110_40::CDP_SDID) => match st2110_40::cdp_read(&d.packet.udw) {
                Some((_, ok, pairs)) => {
                    if !ok {
                        r.cdp_bad += 1;
                    }
                    for [a, b] in pairs {
                        caption_byte_pair(r, a, b);
                    }
                }
                None => r.cdp_bad += 1,
            },
            (st2110_40::TEXT_DID, st2110_40::TEXT_SDID) => {
                r.text = String::from_utf8_lossy(&d.packet.udw).into_owned();
            }
            _ => {}
        }
    }
}

/// Gives the ATC as the stream counts it. Above 30 fps, the frame field holds the frame group (pairs at 50 / 60,
/// quads at 100, as in the TCG's LTC). Bits 27 / 43 give the frame in the group.
///
/// Why: a TC100 ATC shows the true frame 0-99, the same as the TCG.
fn atc_text(tc: Timecode, sub: u8, fps: u64) -> String {
    let g = wbs_generators::ltc::group(fps) as u8;
    if g <= 1 {
        return tc.to_string();
    }
    let f = tc.frames as u32 * g as u32 + (sub % g) as u32;
    format!("{:02}:{:02}:{:02}{}{:02}", tc.hours, tc.minutes, tc.seconds, if tc.drop_frame { ';' } else { ':' }, f)
}

/// Reads one CEA-608 field 1 byte pair. A control code (first byte 0x10-0x1F) ends a row on a carriage return.
/// Characters add to the row.
///
/// Why: the face shows the last full caption row, as a 608 decoder shows it.
fn caption_byte_pair(r: &mut Rx, a: u8, b: u8) {
    if a == 0 && b == 0 {
        return;
    }
    if (0x10..=0x1F).contains(&a) {
        if (a == 0x14 || a == 0x1C) && (b == 0x2D || b == 0x2F || b == 0x2C) {
            // CR / EOC / EDM: the row that is in progress becomes the caption now.
            if !r.captions_now.is_empty() {
                r.caption = std::mem::take(&mut r.captions_now);
            }
        }
        return;
    }
    for c in [a, b] {
        if (0x20..0x7F).contains(&c) {
            r.captions_now.push(c as char);
        }
    }
    if r.captions_now.len() >= 32 {
        r.caption = std::mem::take(&mut r.captions_now);
    }
}

/// Gives the receiver's part of GET /api/anc. Why: the face shows these fields on the M5040R.
pub(crate) fn rx_json() -> Value {
    let r = lock(rx());
    let now = wbs_common::now_f64();
    json!({
        "enable": r.enable, "src": r.src, "src_name": r.src_name, "group": r.group, "port": r.port,
        "packets": r.packets, "anc": r.anc, "pps": (r.pps * 10.0).round() / 10.0,
        "seq_gaps": r.seq_gaps, "parity_errors": r.parity_errors, "checksum_errors": r.checksum_errors,
        "truncated": r.truncated, "not_anc": r.not_anc, "cdp_bad": r.cdp_bad,
        "from": r.from, "pt": r.pt, "fps": r.fps,
        "age_s": if r.last_at > 0.0 { ((now - r.last_at) * 10.0).round() / 10.0 } else { -1.0 },
        "timecode": r.timecode, "caption": if r.captions_now.is_empty() { r.caption.clone() } else { r.captions_now.clone() },
        "text": r.text, "error": r.error,
        "dids": r.dids.iter().map(|((d, s), e)| json!({
            "did": format!("0x{d:02X}"), "sdid": format!("0x{s:02X}"), "name": st2110_40::name_of(*d, *s),
            "count": e.count, "line": e.line, "age_s": ((now - e.last) * 10.0).round() / 10.0,
        })).collect::<Vec<_>>(),
    })
}

/// Gives the receiver as a device of the plugin: its group:port and the stream that it takes.
///
/// Why: lib.rs devices() lists it for GET /api/plugins.
pub(crate) fn device() -> wbs_plugin::Device {
    let r = lock(rx());
    let gp = format!("{}:{}", r.group, r.port);
    wbs_plugin::Device {
        id: "adr-40".into(),
        label: "M5040R".into(),
        kind: "anc-receiver".into(),
        on: r.enable,
        reads: if !r.enable { Vec::new() } else if r.src.is_empty() { vec![gp.clone()] } else { vec![r.src.clone()] },
        endpoints: vec!["/api/anc#rx".into()],
        extra: json!({
            "group": r.group, "port": r.port, "group_port": gp, "src": r.src, "sap": r.src_name,
            "enabled": r.enable, "pps": (r.pps * 10.0).round() / 10.0, "error": r.error,
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gen::tc100;
    use wbs_anc_wire::caption_burst;
    use crate::st2110_40::AncPacket;
    use crate::PT;

    #[test]
    fn sdp_fps_reads_the_rate() {
        assert_eq!(sdp_fps("a=fmtp:100 DID_SDID={0x60,0x60};exactframerate=100\r\n"), Some(100));
        assert_eq!(sdp_fps("a=fmtp:100 exactframerate=30000/1001\r\n"), Some(30));
        assert_eq!(atc_text(Timecode { hours: 1, minutes: 2, seconds: 3, frames: 21, drop_frame: false }, 3, 100), "01:02:03:87");
    }

    #[test]
    fn sdp_dest_reads_the_media_group() {
        let sdp = "v=0\r\nc=IN IP4 239.1.1.1/32\r\nm=video 5040 RTP/AVP 100\r\nc=IN IP4 239.40.9.1/32\r\n";
        assert_eq!(sdp_dest(sdp), Some(("239.40.9.1".parse().unwrap(), 5040)));
    }

    #[test]
    fn captions_build_a_row() {
        let mut r = Rx::default();
        for p in caption_burst("HELLO") {
            caption_byte_pair(&mut r, p[0], p[1]);
        }
        caption_byte_pair(&mut r, 0x14, 0x2D);
        assert_eq!(r.caption, "HELLO");
    }

    #[test]
    fn generator_frame_received() {
        // The receiver reads back what the generator writes for a frame.
        let tc = tc100(100 * 3600 + 87);
        let word = wbs_generators::ltc::word(&wbs_generators::ltc::RATES[6], tc);
        let pkts = vec![
            AncPacket { c: false, line: 9, hoffset: 0, stream: None, did: 0x60, sdid: 0x60, udw: st2110_40::atc_from_word(&word) },
            AncPacket { c: false, line: 11, hoffset: 0, stream: None, did: 0x50, sdid: 0x01, udw: b"META".to_vec() },
        ];
        let mut p = st2110_40::rtp_header(true, PT, 1, 0, 1).to_vec();
        p.extend_from_slice(&st2110_40::payload(0, 0, &pkts));
        take(&p, "10.0.0.1:5040", 1.0);
        let r = lock(rx());
        assert_eq!((r.timecode.as_str(), r.text.as_str(), r.checksum_errors), ("01:00:00:87", "META", 0));
    }
}
