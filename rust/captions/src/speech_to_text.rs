// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The loop of the recognizer: it loads the model at the first phrase, writes each phrase down (wbs_speech), hands the
//! rows to the sender, and lets the model go after `MODEL_REST` with no phrase.
//!
//! Used by: lib.rs `start`.

use crate::{send, state, types::State, Job, GENERATION};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use wbs_rackio::lock;
use wbs_speech::cut::RATE;
use wbs_speech::model::Model;
use wbs_speech::whisper::{pool, Ear, CATCH_SECONDS, THREADS};

/// How long the model stays in memory after the last phrase. Why: it takes about a gigabyte, and a captioner on a
/// silent source must not hold it (Ward-Beck-Audio-Tap#38); a short pause in speech must not load it again.
const MODEL_REST: Duration = Duration::from_secs(300);

/// Tells if the model goes: no phrase for `MODEL_REST`. Why: the one rule of the rest.
fn rested(last_phrase: Instant, now: Instant) -> bool {
    now.duration_since(last_phrase) >= MODEL_REST
}

/// The loop: fetches the model when the captioner is on, loads it at the first phrase, takes each phrase, and hands the
/// rows to the sender.
pub(crate) fn run(phrase_receiver: Receiver<Job>) {
    let pool = pool(THREADS);
    let mut ear: Option<(String, Ear)> = None;
    let mut retry: Option<std::time::Instant> = None;
    let mut held: Option<Job> = None;
    let mut last_phrase = Instant::now();
    while !wbs_common::is_shutting_down() {
        let (enable, size, language) = { let captioner = lock(state()); (captioner.enable, captioner.size.clone(), captioner.language.clone()) };
        let generation = GENERATION.load(Ordering::Acquire);
        let set = |new_state: State| { if GENERATION.load(Ordering::Acquire) == generation { lock(state()).state = new_state; } };
        if !enable {
            lock(state()).state = State::Off;
            ear = None;
            held = None;
            retry = None;
            while phrase_receiver.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let model = Model::of(&size, &language);
        let key = format!("{}|{language}", model.name());
        if ear.as_ref().is_some_and(|(loaded_key, _)| *loaded_key != key) {
            ear = None;
        }
        if ear.is_some() && held.is_none() && rested(last_phrase, Instant::now()) {
            wbs_log::information("captions", &format!("whisper-{} is let go: no speech", model.name()));
            ear = None;
        }
        if retry.is_some_and(|failed_at| failed_at.elapsed() < Duration::from_secs(20)) {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let same = || GENERATION.load(Ordering::Acquire) == generation;
        let failed = |error: String| {
            wbs_log::warn("captions", &error);
            let mut captioner = lock(state());
            (captioner.state, captioner.error) = (State::Error, error);
            Some(Instant::now())
        };
        // The files are fetched as soon as the captioner is on: the first words do not wait for a download.
        if !model.here() {
            ear = None;
            lock(state()).progress = 0.0;
            set(State::Download);
            match model.fetch(&same, &|fraction| lock(state()).progress = fraction) {
                Ok(()) => retry = None,
                Err(_) if !same() => {}
                Err(error) => retry = failed(error),
            }
            continue;
        }
        set(State::Listening);
        let next = match held.take() {
            Some(job) => Ok(job),
            None => phrase_receiver.recv_timeout(Duration::from_millis(250)),
        };
        let next = match next {
            // The first phrase loads the model. It is kept, and what is said meanwhile waits behind it.
            Ok(job) if ear.is_none() && job.generation == generation => {
                held = Some(job);
                set(State::Loading);
                match Ear::load(&model.directory(), &language) {
                    Ok(loaded_ear) => {
                        wbs_log::information("captions", &format!("whisper-{} is loaded", model.name()));
                        lock(state()).anc_error.clear();
                        ear = Some((key, loaded_ear));
                        (retry, last_phrase) = (None, Instant::now());
                    }
                    Err(_) if !same() => {}
                    Err(error) => {
                        held = None;
                        retry = failed(error);
                    }
                }
                continue;
            }
            other => other,
        };
        let phrase = match next {
            Ok(Job { generation: job_generation, phrase: mut joined }) if job_generation == generation => {
                // What waits already goes with it. Why: a look at 20 seconds costs little more than a look at 3 seconds.
                while joined.pcm.len() < RATE * CATCH_SECONDS {
                    match phrase_receiver.try_recv() {
                        Ok(next_job) if next_job.generation == generation => joined.join(next_job.phrase),
                        Ok(later_job) => {
                            held = Some(later_job);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                joined
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => continue,
            Err(_) => return,
        };
        last_phrase = Instant::now();
        set(State::Writing);
        let Some((_, loaded_ear)) = ear.as_mut() else { continue };
        let text = match &pool {
            Some(thread_pool) => thread_pool.install(|| loaded_ear.hear(&phrase.pcm)),
            None => loaded_ear.hear(&phrase.pcm),
        };
        if GENERATION.load(Ordering::Acquire) != generation {
            continue; // Another input or model since.
        }
        let now = wbs_common::now_seconds();
        let mut captioner = lock(state());
        match text {
            Ok(text_heard) if !text_heard.is_empty() => {
                captioner.lag_seconds = now - phrase.end;
                captioner.purge(now);
                let rows = captioner.say(phrase.at, phrase.end, &text_heard);
                drop(captioner);
                send::say(&rows);
            }
            Ok(_) => {}
            Err(error) => captioner.error = error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The model stays through a pause and goes after the rest time. Why: Ward-Beck-Audio-Tap#38.
    #[test]
    fn the_model_rests_after_silence() {
        let start = Instant::now();
        assert!(!rested(start, start + MODEL_REST - Duration::from_secs(1)));
        assert!(rested(start, start + MODEL_REST));
    }
}
