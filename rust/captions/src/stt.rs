// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The loop of the recognizer: it loads the model while the captioner is on, writes each phrase down (wbs_speech), and
//! hands the rows to the sender.
//!
//! Used by: lib.rs `start`.

use crate::{send, st, types::State, Job, GEN};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;
use wbs_rackio::lock;
use wbs_speech::cut::RATE;
use wbs_speech::model::Model;
use wbs_speech::whisper::{pool, Ear, CATCH_SECONDS, THREADS};

/// The loop: loads the model when the captioner is on, takes each phrase, and hands the rows to the sender.
pub(crate) fn run(rx: Receiver<Job>) {
    let pool = pool(THREADS);
    let mut ear: Option<(String, Ear)> = None;
    let mut retry: Option<std::time::Instant> = None;
    let mut held: Option<Job> = None;
    while !wbs_common::is_shutting_down() {
        let (enable, size, lang) = { let g = lock(st()); (g.enable, g.size.clone(), g.lang.clone()) };
        let gen = GEN.load(Ordering::Acquire);
        let set = |s: State| { if GEN.load(Ordering::Acquire) == gen { lock(st()).state = s; } };
        if !enable {
            lock(st()).state = State::Off;
            ear = None;
            held = None;
            retry = None;
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let model = Model::of(&size, &lang);
        let key = format!("{}|{lang}", model.name());
        if ear.as_ref().is_none_or(|(k, _)| *k != key) {
            ear = None;
            if retry.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            let same = || GEN.load(Ordering::Acquire) == gen;
            let got = (|| {
                if !model.here() {
                    lock(st()).progress = 0.0;
                    set(State::Download);
                    model.fetch(&same, &|p| lock(st()).progress = p)?;
                }
                set(State::Loading);
                Ear::load(&model.dir(), &lang)
            })();
            match got {
                Ok(e) => {
                    wbs_log::info("captions", &format!("whisper-{} is loaded", model.name()));
                    lock(st()).anc_error.clear();
                    ear = Some((key, e));
                    retry = None;
                }
                Err(_) if !same() => {}
                Err(e) => {
                    wbs_log::warn("captions", &e);
                    let mut g = lock(st());
                    (g.state, g.error) = (State::Error, e);
                    drop(g);
                    retry = Some(std::time::Instant::now());
                }
            }
            continue;
        }
        set(State::Listening);
        let next = match held.take() {
            Some(j) => Ok(j),
            None => rx.recv_timeout(Duration::from_millis(250)),
        };
        let p = match next {
            Ok(Job { gen: g, mut p }) if g == gen => {
                // What waits already goes with it. Why: a look at 20 s costs little more than a look at 3 s.
                while p.pcm.len() < RATE * CATCH_SECONDS {
                    match rx.try_recv() {
                        Ok(n) if n.gen == gen => p.join(n.p),
                        Ok(n) => {
                            held = Some(n);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                p
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => continue,
            Err(_) => return,
        };
        set(State::Writing);
        let Some((_, e)) = ear.as_mut() else { continue };
        let text = match &pool {
            Some(x) => x.install(|| e.hear(&p.pcm)),
            None => e.hear(&p.pcm),
        };
        if GEN.load(Ordering::Acquire) != gen {
            continue; // Another input or model since.
        }
        let now = wbs_common::now_f64();
        let mut g = lock(st());
        match text {
            Ok(t) if !t.is_empty() => {
                g.lag_s = now - p.end;
                g.purge(now);
                let rows = g.say(p.at, p.end, &t);
                drop(g);
                send::say(&rows);
            }
            Ok(_) => {}
            Err(e) => g.error = e,
        }
    }
}
