// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The ANC (ancillary data) transmitter: each caption row as ancillary data, and its reception.
//!
//! - A timed record (DID (Data Identifier) 50 / SDID (Secondary Data Identifier) 02, the M5040T's format): SENDER, SEQUENCE, TIME (UTC (Coordinated Universal Time) milliseconds: when the row was said), NAME
//!   "CAPTIONS", TEXT. It goes five times (wbs_anc_wire::queue), so that a lost packet does not lose the row.
//! - The CEA-608 pairs of the row in a CDP (Caption Distribution Packet; DID 61 / SDID 01), one pair each 40 milliseconds (25 a second).
//! - Both go to an MXL (Media eXchange Layer) data flow on this machine (it needs libmxl), and while SEND is on to 239.40.<octet 4>.3:5040.
//! - The MXL flow is read back: a row is `heard` when its record came in. The loudness chart shows receptions.
//!
//! Why a separate file: the sender keeps its own pace. Used by: speech_to_text.rs (`say`), lib.rs (`run`), api.rs (`announce`).

use crate::{state, Row};
use serde_json::json;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wbs_anc_wire::queue::Queue;
use wbs_anc_wire::st2110_40 as anc;
use wbs_anc_wire::{decode, grain_of, grain_packets, out_socket, TimedRecord, DEFAULT_PORT, FPS, PAYLOAD_TYPE};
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
    Ipv4Addr::new(239, 40, wbs_net::host_ip_version_4().octets()[3], 3)
}
/// Gives where it sends: the group, or this machine in WBS_DRY_RUN.
fn destination() -> Ipv4Addr {
    if wbs_common::dry_run() { Ipv4Addr::LOCALHOST } else { group() }
}
/// Gives the address as text.
pub(crate) fn destination_text() -> String {
    format!("{}:{DEFAULT_PORT}", destination())
}
/// Gives the captioner's sender id, the same after a restart.
pub(crate) fn sender() -> u32 {
    wbs_sdp::fnv(&format!("acc40-{}", wbs_net::host_ip_version_4())).max(1)
}

/// Gives the record of a row.
fn record(row: &Row) -> TimedRecord {
    TimedRecord { sender: sender(), sequence: row.sequence, time_milliseconds: (row.at * 1000.0).round().max(0.0) as u64, name: NAME.into(), text: row.text.clone() }
}

/// Queues rows to go out.
pub(crate) fn say(rows: &[Row]) {
    let mut queue = lock(&QUEUE);
    rows.iter().for_each(|row| queue.push(record(row)));
}

/// Marks the rows whose records are in a grain as heard at `now`. Why: the chart shows what was received, not what was sent.
fn hear(captioner: &mut crate::CaptionerState, grain: &[u8], me: u32, now: f64) {
    for record in grain_packets(grain).iter().filter_map(|packet| decode(&packet.udw)).filter(|record| record.sender == me) {
        if let Some(row) = captioner.rows.iter_mut().rev().find(|candidate| candidate.sequence == record.sequence && candidate.heard == 0.0) {
            row.heard = now;
        }
    }
}

/// The loop: sends what waits, and reads the MXL flow back.
pub(crate) fn run() {
    let key = format!("acc40:{}", wbs_net::host_ip_version_4());
    let ssrc = sender();
    let me = sender();
    let (mut rtp_sequence, mut tick_count) = (0u16, 0u64);
    let mut socket = None;
    let mut last = 0u64;
    let mut told = Instant::now() - Duration::from_secs(60);
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(TICK);
        tick_count += 1;
        if told.elapsed() >= Duration::from_secs(30) {
            told = Instant::now();
            announce(); // Discovery waits some time before it announces anything.
        }
        let (enable, send) = { let captioner = lock(state()); (captioner.enable, captioner.send) };
        if !enable {
            lock(&QUEUE).clear();
            socket = None;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let packets = lock(&QUEUE).tick();
        if !packets.is_empty() {
            let grain = grain_of(&packets);
            if services::mxl_sdk().sdk_loaded() {
                let result = services::mxl_sdk().data_write(&key, "M5040C CAPTIONS", &grain);
                let mut captioner = lock(state());
                match result {
                    Ok(id) => {
                        if captioner.anc_flow != id {
                            (captioner.anc_flow, last) = (id, 0);
                        }
                        captioner.anc_error.clear();
                    }
                    Err(error) => captioner.anc_error = error,
                }
            }
            if send && wbs_common::profile::refuse_transmit().is_none() {
                if socket.is_none() {
                    socket = out_socket().map_err(|error| lock(state()).anc_error = format!("socket: {error}")).ok();
                }
                if let Some(open_socket) = &socket {
                    let timestamp = ((wbs_common::current_tai_nanoseconds() as u128 * 90_000 / 1_000_000_000) & 0xFFFF_FFFF) as u32;
                    let mut packet = anc::rtp_header(true, PAYLOAD_TYPE, rtp_sequence, timestamp, ssrc).to_vec();
                    packet.extend_from_slice(&anc::payload(0, 0, &packets));
                    rtp_sequence = rtp_sequence.wrapping_add(1);
                    match open_socket.send_to(&packet, SocketAddrV4::new(destination(), DEFAULT_PORT)) {
                        Ok(_) => lock(state()).sent += 1,
                        Err(error) => lock(state()).anc_error = format!("send to {}: {error}", destination_text()),
                    }
                }
            }
        }
        // The reception: the flow's new grains, five times a second while a row waits for it.
        if tick_count.is_multiple_of(5) {
            let (flow, waits) = { let captioner = lock(state()); (captioner.anc_flow.clone(), captioner.rows.iter().rev().take(40).any(|row| row.heard == 0.0)) };
            if !flow.is_empty() && (waits || last == 0) {
                if let Ok((at, grains)) = services::mxl_sdk().data_read(&flow, last) {
                    last = at;
                    let now = wbs_common::now_seconds();
                    let mut captioner = lock(state());
                    grains.iter().for_each(|grain| hear(&mut captioner, grain, me, now));
                }
            }
        }
    }
}

/// Gives the SDP (Session Description Protocol) of the caption stream (ST 2110-40).
fn sdp() -> String {
    let (host, group_address) = (wbs_net::host_ip_version_4(), group());
    let session_id = wbs_sdp::fnv(&format!("captions{group_address}{DEFAULT_PORT}"));
    let reference_clock = wbs_net::reference_clock(services::aoip().ptp_leader());
    format!(
        "v=0\r\no=- {session_id} 1 IN IP4 {host}\r\ns={name}\r\ni=Ward-Beck M5040C closed captions: speech to text as timed ST 2110-40 ancillary data and CEA-608\r\n\
         c=IN IP4 {group_address}/32\r\nt=0 0\r\na=clock-domain:PTPv2 0\r\nm=video {DEFAULT_PORT} RTP/AVP {PAYLOAD_TYPE}\r\nc=IN IP4 {group_address}/32\r\n\
         a=source-filter: incl IN IP4 {group_address} {host}\r\na=rtpmap:{PAYLOAD_TYPE} smpte291/90000\r\na=fmtp:{PAYLOAD_TYPE} DID_SDID={{0x61,0x01}};DID_SDID={{0x50,0x02}};exactframerate={FPS}\r\n\
         a=ts-refclk:{reference_clock}\r\na=mediaclk:direct=0\r\n",
        name = title(),
    )
}
/// Gives the name of the announcement: "<HOST> CAPTIONS".
fn title() -> String {
    format!("{} {NAME}", wbs_sdp::host_name().to_uppercase()).trim().to_string()
}

/// Makes the announcement to Discovery current: none while it is off, SEND is off, or the profile allows no transmitter.
pub(crate) fn announce() {
    let on = { let captioner = lock(state()); captioner.enable && captioner.send } && wbs_common::profile::refuse_transmit().is_none();
    let outputs = if on {
        vec![json!({"id": "anc-acc40", "name": title(), "from": "", "src": "M5040C", "sdp": sdp(), "sap": true, "ravenna": false, "nmos": false})]
    } else {
        Vec::new()
    };
    services::discovery().put_owned("captions", outputs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CaptionerState;

    #[test]
    fn a_row_goes_out_with_its_time_and_comes_back_as_a_reception() {
        let mut captioner = CaptionerState::default();
        let rows = captioner.say(1_797_300_000.5, 1_797_300_004.5, "ask not what your country can do for you, ask what you can do");
        assert_eq!(rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), ["ask not what your country can do", "for you, ask what you can do"]);
        let mut queue = Queue::default();
        rows.iter().for_each(|row| queue.push(record(row)));
        let (mut times, mut pairs) = (0, Vec::new());
        for _ in 0..200 {
            let packets = queue.tick();
            if packets.is_empty() {
                continue;
            }
            let grain = grain_of(&packets);
            let records: Vec<TimedRecord> = grain_packets(&grain).iter().filter_map(|packet| decode(&packet.udw)).collect();
            times += records.iter().filter(|record| record.sequence == rows[0].sequence).count();
            if let Some(record) = records.first() {
                assert_eq!((record.time_milliseconds, record.name.as_str()), (1_797_300_000_500, NAME));
            }
            for packet in packets.iter().filter(|candidate| candidate.did == anc::CDP_DID) {
                pairs.extend(anc::cdp_read(&packet.udw).unwrap().2);
            }
            hear(&mut captioner, &grain, sender(), 1_797_300_006.0);
        }
        assert_eq!(times, wbs_anc_wire::queue::REPEATS as usize);
        assert!(captioner.rows.iter().all(|row| row.heard == 1_797_300_006.0));
        let text: String = pairs.iter().flatten().map(|byte| (byte & 0x7F) as char).filter(|character| character.is_ascii_graphic() || *character == ' ').collect();
        assert!(text.contains("ask not what your country can do"), "{text}");
    }
}
