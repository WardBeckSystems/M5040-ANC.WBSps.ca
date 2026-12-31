// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The audio thread: reads the INPUT, sends it on as `wbs-captions-audio`, and hands each phrase to the recognizer.
//!
//! Why a separate file: the audio must run on while the recognizer thinks. Used by: lib.rs `start`.

use crate::{state, Job, types::State, AUDIO_FLOW, GENERATION};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_mxl::{engine, MxlFlow};
use wbs_rackio::{lock, Reader, MAXIMUM_BLOCK, MAXIMUM_CHANNELS, RING_SECONDS};
use wbs_speech::cut::{Cutter, To16Kilohertz};

/// The audio sent on, with its width and rate. Why: a new width or rate needs a new flow.
struct Out(Arc<MxlFlow>, usize, u32);

/// Makes the output flow at this width and rate. Takes the old one away.
fn open(old: Option<Out>, channels: usize, rate: u32) -> Option<Out> {
    if let Some(previous) = old {
        if previous.1 == channels && previous.2 == rate {
            return Some(previous);
        }
        close(Some(previous));
    }
    let mxl_engine = engine();
    let flow = Arc::new(MxlFlow::new(&mxl_engine.shared_memory_base_folder(), &mxl_engine.domain_id(), AUDIO_FLOW, "M5040C AUDIO", rate, channels, rate as usize * RING_SECONDS, 256, "rack"));
    wbs_mxl::register_flow(flow.clone());
    Some(Out(flow, channels, rate))
}
/// Takes the output flow away. Why: an idle captioner transmits nothing.
fn close(output: Option<Out>) {
    if let Some(flow) = output {
        wbs_mxl::unregister_flow(&flow.0.flow_id);
        flow.0.close();
    }
}

/// The loop: opens the INPUT (again each second while it is missing), reads each new block, sends it on and cuts it.
pub(crate) fn run(phrase_sender: SyncSender<Job>) {
    let mut generation = u64::MAX;
    let mut reader: Option<Reader> = None;
    let mut out: Option<Out> = None;
    let mut cursor = 0usize;
    let mut tries: Option<Instant> = None;
    let mut cutter = Cutter::default();
    let mut to_16_kilohertz = To16Kilohertz::new(48_000);
    let mut pass = Instant::now();
    while !wbs_common::is_shutting_down() {
        let now = GENERATION.load(Ordering::Acquire);
        if now != generation {
            (generation, reader, tries) = (now, None, None);
            cutter = Cutter::default();
        }
        let (enable, source) = { let captioner = lock(state()); (captioner.enable, captioner.source.clone()) };
        if !enable {
            close(out.take());
            reader = None;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let Some(open_reader) = &reader else {
            if !source.is_empty() && tries.is_none_or(|tried| tried.elapsed() >= Duration::from_secs(1)) {
                tries = Some(Instant::now());
                match Reader::open(&source).filter(|candidate| (1..=MAXIMUM_CHANNELS).contains(&candidate.channels())) {
                    Some(opened) => {
                        cursor = opened.head().unwrap_or(0);
                        to_16_kilohertz = To16Kilohertz::new(opened.rate());
                        cutter = Cutter::default();
                        pass = Instant::now();
                        out = open(out.take(), opened.channels(), opened.rate());
                        let mut captioner = lock(state());
                        (captioner.source_label, captioner.channels, captioner.rate) = (opened.label(), opened.channels(), opened.rate());
                        captioner.error.clear();
                        drop(captioner);
                        reader = Some(opened);
                    }
                    None => { let mut captioner = lock(state()); captioner.error = format!("INPUT: {source} not found"); captioner.peak = 0.0; }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let (Some(head), ring_length) = (open_reader.head(), open_reader.ring_length().max(1)) else { reader = None; continue };
        let mut available = (head + ring_length - cursor) % ring_length;
        if available == 0 {
            pass = Instant::now();
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        // A late caption is better than a missing word: it catches up from as far back as the ring safely holds.
        if available > ring_length / 5 * 4 {
            cursor = (head + ring_length - MAXIMUM_BLOCK) % ring_length;
            available = MAXIMUM_BLOCK;
        }
        let frames = available.min(MAXIMUM_BLOCK);
        let block = open_reader.read(cursor, frames); // It waits here while the Tap sleeps (wbs_common::demand).
        if pass.elapsed() > Duration::from_millis(1500) {
            // It slept (nobody looks and SEND is off): what was said before and what comes now are not one phrase.
            (cutter, to_16_kilohertz, pass) = (Cutter::default(), To16Kilohertz::new(open_reader.rate()), Instant::now());
            cursor = open_reader.head().unwrap_or(0);
            continue;
        }
        pass = Instant::now();
        cursor = (cursor + frames) % ring_length;
        let behind = ((head + ring_length - cursor) % ring_length) as f64 / open_reader.rate().max(1) as f64;
        let at = wbs_common::now_seconds() - behind;
        if let Some(output) = &out {
            let planar: Vec<Vec<f64>> = block.iter().map(|channel| channel.iter().map(|sample| *sample as f64).collect()).collect();
            wbs_mxl::write_planar(&output.0, &planar);
        }
        let scale = 1.0 / block.len().max(1) as f32;
        let mono: Vec<f32> = (0..block.first().map_or(0, Vec::len)).map(|frame_index| block.iter().map(|channel| channel[frame_index]).sum::<f32>() * scale).collect();
        let peak = mono.iter().fold(0.0f32, |loudest, sample| loudest.max(sample.abs()));
        let ready = { let mut captioner = lock(state()); captioner.peak = peak.max(captioner.peak * 0.97); matches!(captioner.state, State::Listening | State::Loading | State::Writing) };
        let phrases = cutter.push(&to_16_kilohertz.push(&mono), at);
        if !ready {
            continue; // No model files yet: nothing to hand over.
        }
        for phrase in phrases {
            if let Err(TrySendError::Full(_)) = phrase_sender.try_send(Job { generation, phrase }) {
                lock(state()).dropped += 1; // The recognizer is too slow for this model: the newest audio counts.
            }
        }
    }
}
