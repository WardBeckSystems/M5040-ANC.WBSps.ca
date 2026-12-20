// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The Whisper model on the disk: where it is, and its one download from Hugging Face (openai/whisper-…).
//!
//! - Downloaded the first time that a captioner needs it, then kept beside the Tap's log
//!   (models/whisper-<name>). Nothing is sent: it is a plain file download with `curl` (part of Linux, macOS and
//!   Windows 10). Why not a Rust client: the Tap has no TLS (Transport Layer Security) of its own.
//! - The weights are checked against their SHA-256 before they are used.
//!
//! Used by: each recognizer (the load) and its API (Application Programming Interface: the list of the models).

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A model: its name, the size and the SHA-256 of its weights.
pub struct Model {
    pub size: &'static str,
    pub english: bool,
    pub bytes: u64,
    sha: &'static str,
}

/// The models: three sizes, each for English only and for every language.
pub const MODELS: [Model; 6] = [
    Model { size: "tiny", english: true, bytes: 151_060_136, sha: "db59695928ded6043adaef491a53ef4e12da9611184d77c53baa691a60b958ad" },
    Model { size: "tiny", english: false, bytes: 151_061_672, sha: "7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395" },
    Model { size: "base", english: true, bytes: 290_401_888, sha: "d4dd5542fd6a1d35639e21384238f3bfe6c557c849d392b5905d33ee29e71db5" },
    Model { size: "base", english: false, bytes: 290_403_936, sha: "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b" },
    Model { size: "small", english: true, bytes: 966_992_008, sha: "6014ac49b506df900f66f4aca6b0801eed7245594ace97bcaf73e0ae5b863066" },
    Model { size: "small", english: false, bytes: 966_995_080, sha: "1d7734884874f1a1513ed9aa760a4f8e97aaa02fd6d93a3a85d27b2ae9ca596b" },
];

impl Model {
    /// Gives the model for a size and a language. Why: the English models hear English better than the others.
    pub fn of(size: &str, language: &str) -> &'static Model {
        MODELS.iter().find(|model| model.size == size && model.english == (language == "en")).unwrap_or(&MODELS[2])
    }
    /// Gives its name at Hugging Face: "base.en", "base".
    pub fn name(&self) -> String {
        format!("{}{}", self.size, if self.english { ".en" } else { "" })
    }
    /// Gives its folder.
    pub fn dir(&self) -> PathBuf {
        wbs_log::log_path().with_file_name("models").join(format!("whisper-{}", self.name()))
    }
    /// Tells if the whole model is on the disk. Why: the weights get their name only after the check.
    pub fn here(&self) -> bool {
        let folder = self.dir();
        ["config.json", "tokenizer.json"].iter().all(|file_name| folder.join(file_name).is_file()) && std::fs::metadata(folder.join("model.safetensors")).is_ok_and(|metadata| metadata.len() == self.bytes)
    }
    /// Downloads what is missing. `go` is asked while it runs: false stops it. Tells `progress` how much there is, 0 to 1.
    /// One download at a time: each recognizer is its own process, and two would write into one file.
    pub fn fetch(&self, go: &dyn Fn() -> bool, progress: &dyn Fn(f64)) -> Result<(), String> {
        let folder = self.dir();
        std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        let gate = std::fs::File::create(folder.join("download.lock")).map_err(|error| error.to_string())?;
        while gate.try_lock().is_err() {
            if !go() {
                return Err(String::new());
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        if self.here() {
            return Ok(()); // Another recognizer fetched it while this one waited.
        }
        wbs_log::info("speech", &format!("downloading whisper-{} ({} MB) from huggingface.co", self.name(), self.bytes / 1_000_000));
        for file_name in ["config.json", "tokenizer.json", "model.safetensors"] {
            let to = folder.join(file_name);
            let part = folder.join(format!("{file_name}.part"));
            if file_name != "model.safetensors" && to.is_file() {
                continue;
            }
            let url = format!("https://huggingface.co/openai/whisper-{}/resolve/main/{file_name}", self.name());
            let mut curl = Command::new("curl").args(["-fsSL", "--retry", "3", "-C", "-", "-o"]).arg(&part).arg(&url)
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|error| format!("curl: {error}"))?;
            let ok = loop {
                match curl.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) if !go() => {
                        let _ = curl.kill();
                        let _ = curl.wait();
                        return Err(String::new()); // Switched off: the part stays, and the next time goes on from it.
                    }
                    _ => {}
                }
                if file_name == "model.safetensors" {
                    let bytes_so_far = std::fs::metadata(&part).map_or(0, |metadata| metadata.len());
                    progress(bytes_so_far as f64 / self.bytes as f64);
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            };
            // A part that was whole already: curl asks for what comes after the end and fails.
            let whole = file_name == "model.safetensors" && std::fs::metadata(&part).is_ok_and(|metadata| metadata.len() == self.bytes);
            if !ok && !whole {
                return Err(format!("the download of whisper-{} failed: is this machine online?", self.name()));
            }
            if file_name == "model.safetensors" && sha(&part).map_err(|error| error.to_string())? != self.sha {
                let _ = std::fs::remove_file(&part);
                return Err(format!("whisper-{}: the download is damaged (SHA-256), it was removed", self.name()));
            }
            std::fs::rename(&part, &to).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// Gives the SHA-256 of a file in hexadecimal.
fn sha(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}
