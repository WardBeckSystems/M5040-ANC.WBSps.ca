// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The ANC transmitter: each caption row as ancillary data, and its reception.
//!
//! - A timed record (DID 50 / SDID 02, the M5040T's format): SENDER, SEQ, TIME (UTC ms: when the row was said), NAME
//!   "CAPTIONS", TEXT. It goes five times (wbs_anc_wire::queue), so that a lost packet does not lose the row.
//! - The CEA-608 pairs of the row in a CDP (DID 61 / SDID 01), one pair each 40 ms (25 a second).
//! - Both go to an MXL data flow on this machine (it needs libmxl), and while SEND is on to 239.40.<octet 4>.3:5040.
//! - The MXL flow is read back: a row is `heard` when its record came in. The loudness chart shows receptions.
//!
//! Why a separate file: the sender keeps its own pace. Used by: stt.rs (`say`), lib.rs (`run`), api.rs (`announce`).

use crate::{st, Row};
use serde_json::json;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wbs_anc_wire::queue::Queue;
use wbs_anc_wire::st2110_40 as anc;
use wbs_anc_wire::{decode, grain_of, grain_packets, out_socket, TimedRecord, DEFAULT_PORT, FPS, PT};
use wbs_plugin::services;
use wbs_rackio::lock;

/// The pace: one CDP of 25 a second.
const TICK: Duration = Duration::from_millis(40);
/// The name in the record. Why: a chat seat that listens to the captions shows it.
pub(crate) const NAME: &str = "CAPTIONS";

/// What waits to go out.
static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());

/// Gives 239.40.<host octet 4>.3: beside the M5040G's .1 and the M5040T's .2.
pub(crate) fn group() -> Ipv4Addr {
    Ipv4Addr::new(239, 40, wbs_net::host_v4().octets()[3], 3)
}
/// Gives where it sends: the group, or this machine in WBS_DRY_RUN.
fn dest() -> Ipv4Addr {
    if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { group() }
}
/// Gives the address as text.
pub(crate) fn dest_text() -> String {
    format!("{}:{DEFAULT_PORT}", dest())
}
/// Gives the captioner's sender id, the same after a restart.
pub(crate) fn sender() -> u32 {
    wbs_sdp::fnv(&format!("acc40-{}", wbs_net::host_v4())).max(1)
}

/// Gives the record of a row.
fn record(r: &Row) -> TimedRecord {
    TimedRecord { sender: sender(), sequence: r.seq, time_milliseconds: (r.at * 1000.0).round().max(0.0) as u64, name: NAME.into(), text: r.text.clone() }
}

/// Queues rows to go out.
pub(crate) fn say(rows: &[Row]) {
    let mut q = lock(&QUEUE);
    rows.iter().for_each(|r| q.push(record(r)));
}

/// Marks the rows whose records are in a grain as heard at `now`. Why: the chart shows what was received, not what was sent.
fn hear(g: &mut crate::Caps, grain: &[u8], me: u32, now: f64) {
    for m in grain_packets(grain).iter().filter_map(|p| decode(&p.udw)).filter(|m| m.sender == me) {
        if let Some(r) = g.rows.iter_mut().rev().find(|r| r.seq == m.sequence && r.heard == 0.0) {
            r.heard = now;
        }
    }
}

/// The loop: sends what waits, and reads the MXL flow back.
pub(crate) fn run() {
    let key = format!("acc40:{}", wbs_net::host_v4());
    let ssrc = sender();
    let me = sender();
    let (mut seq, mut n) = (0u16, 0u64);
    let mut sock = None;
    let mut last = 0u64;
    let mut told = Instant::now() - Duration::from_secs(60);
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(TICK);
        n += 1;
        if told.elapsed() >= Duration::from_secs(30) {
            told = Instant::now();
            announce(); // Discovery waits some time before it announces anything.
        }
        let (enable, send) = { let g = lock(st()); (g.enable, g.send) };
        if !enable {
            lock(&QUEUE).clear();
            sock = None;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let pkts = lock(&QUEUE).tick();
        if !pkts.is_empty() {
            let grain = grain_of(&pkts);
            if services::mxl_sdk().sdk_loaded() {
                let res = services::mxl_sdk().data_write(&key, "M5040C CAPTIONS", &grain);
                let mut g = lock(st());
                match res {
                    Ok(id) => {
                        if g.anc_flow != id {
                            (g.anc_flow, last) = (id, 0);
                        }
                        g.anc_error.clear();
                    }
                    Err(e) => g.anc_error = e,
                }
            }
            if send && wbs_common::profile::refuse_transmit().is_none() {
                if sock.is_none() {
                    sock = out_socket().map_err(|e| lock(st()).anc_error = format!("socket: {e}")).ok();
                }
                if let Some(s) = &sock {
                    let ts = ((wbs_common::current_tai_ns() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
                    let mut p = anc::rtp_header(true, PT, seq, ts, ssrc).to_vec();
                    p.extend_from_slice(&anc::payload(0, 0, &pkts));
                    seq = seq.wrapping_add(1);
                    match s.send_to(&p, SocketAddrV4::new(dest(), DEFAULT_PORT)) {
                        Ok(_) => lock(st()).sent += 1,
                        Err(e) => lock(st()).anc_error = format!("send to {}: {e}", dest_text()),
                    }
                }
            }
        }
        // The reception: the flow's new grains, five times a second while a row waits for it.
        if n.is_multiple_of(5) {
            let (flow, waits) = { let g = lock(st()); (g.anc_flow.clone(), g.rows.iter().rev().take(40).any(|r| r.heard == 0.0)) };
            if !flow.is_empty() && (waits || last == 0) {
                if let Ok((at, grains)) = services::mxl_sdk().data_read(&flow, last) {
                    last = at;
                    let now = wbs_common::now_f64();
                    let mut g = lock(st());
                    grains.iter().for_each(|x| hear(&mut g, x, me, now));
                }
            }
        }
    }
}

/// Gives the SDP of the caption stream (ST 2110-40).
fn sdp() -> String {
    let (host, grp) = (wbs_net::host_v4(), group());
    let sess = wbs_sdp::fnv(&format!("captions{grp}{DEFAULT_PORT}"));
    let refclk = wbs_net::refclk(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {sess} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040C closed captions: speech to text as timed ST 2110-40 ancillary data and CEA-608\r\n\
         c=IN IP4 {grp}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {DEFAULT_PORT} RTP/AVP {PT}\r\nc=IN IP4 {grp}/32\r\n\
         a=source-filter: incl IN IP4 {grp} {host}\r\na=rtpmap:{PT} smpte291/90000\r\na=fmtp:{PT} DID_SDID={{0x61,0x01}};DID_SDID={{0x50,0x02}};exactframerate={FPS}\r\n\
         a=ts-refclk:{refclk}\r\na=mediaclk:direct=0\r\n",
        name = title(),
    )
}
/// Gives the name of the announcement: "<HOST> CAPTIONS".
fn title() -> String {
    format!("{} {NAME}", wbs_sdp::host_name().to_uppercase()).trim().to_string()
}

/// Makes the announcement to Discovery current: none while it is off, SEND is off, or the profile allows no transmitter.
pub(crate) fn announce() {
    let on = { let g = lock(st()); g.enable && g.send } && wbs_common::profile::refuse_transmit().is_none();
    let outs = if on {
        vec![json!({"id": "anc-acc40", "name": title(), "from": "", "src": "M5040C", "sdp": sdp(), "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned("captions", outs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Caps;

    #[test]
    fn a_row_goes_out_with_its_time_and_comes_back_as_a_reception() {
        let mut caps = Caps::default();
        let rows = caps.say(1_797_300_000.5, 1_797_300_004.5, "ask not what your country can do for you, ask what you can do");
        assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["ask not what your country can do", "for you, ask what you can do"]);
        let mut q = Queue::default();
        rows.iter().for_each(|r| q.push(record(r)));
        let (mut times, mut pairs) = (0, Vec::new());
        for _ in 0..200 {
            let pkts = q.tick();
            if pkts.is_empty() {
                continue;
            }
            let grain = grain_of(&pkts);
            let msgs: Vec<TimedRecord> = grain_packets(&grain).iter().filter_map(|p| decode(&p.udw)).collect();
            times += msgs.iter().filter(|m| m.sequence == rows[0].seq).count();
            if let Some(m) = msgs.first() {
                assert_eq!((m.time_milliseconds, m.name.as_str()), (1_797_300_000_500, NAME));
            }
            for p in pkts.iter().filter(|p| p.did == anc::CDP_DID) {
                pairs.extend(anc::cdp_read(&p.udw).unwrap().2);
            }
            hear(&mut caps, &grain, sender(), 1_797_300_006.0);
        }
        assert_eq!(times, wbs_anc_wire::queue::REPEATS as usize);
        assert!(caps.rows.iter().all(|r| r.heard == 1_797_300_006.0));
        let text: String = pairs.iter().flatten().map(|b| (b & 0x7F) as char).filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
        assert!(text.contains("ask not what your country can do"), "{text}");
    }
}
