// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The Whisper model on the disk: where it is, and its one download from Hugging Face (openai/whisper-…).
//!
//! - Downloaded the first time that a captioner needs it, then kept beside the Tap's log
//!   (models/whisper-<name>). Nothing is sent: it is a plain file download with `curl` (part of Linux, macOS and
//!   Windows 10). Why not a Rust client: the Tap has no TLS (Transport Layer Security) of its own.
//! - Each model is taken from one fixed revision (the commit at Hugging Face), never from the moving `main`.
//! - Every file of it (configuration, tokenizer, weights) is checked against its SHA-256 before it is used.
//!
//! Used by: each recognizer (the load) and its API (Application Programming Interface: the list of the models).

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// A model: its name, the size of its weights, its revision at Hugging Face and the SHA-256 of its files.
pub struct Model {
    pub size: &'static str,
    pub english: bool,
    pub bytes: u64,
    revision: &'static str,
    weights_sha: &'static str,
    configuration_sha: &'static str,
}

/// The tokenizer is one file for all English models, and one for all models of every language.
const TOKENIZER_SHA_ENGLISH: &str = "5eb60cec1e77aeeb6869a2bb5a8e01a84c3fe5d072d75369343021fe6f5310d0";
const TOKENIZER_SHA_EVERY_LANGUAGE: &str = "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566";
const WEIGHTS: &str = "model.safetensors";

/// The models: three sizes, each for English only and for every language.
pub const MODELS: [Model; 6] = [
    Model { size: "tiny", english: true, bytes: 151_060_136, revision: "87c7102498dcde7456f24cfd30239ca606ed9063",
        weights_sha: "db59695928ded6043adaef491a53ef4e12da9611184d77c53baa691a60b958ad",
        configuration_sha: "b5366317df280f79e6cc366f259f379674f81a8721d458acf2e00680ccb10b1d" },
    Model { size: "tiny", english: false, bytes: 151_061_672, revision: "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
        weights_sha: "7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395",
        configuration_sha: "ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98" },
    Model { size: "base", english: true, bytes: 290_401_888, revision: "911407f4214e0e1d82085af863093ec0b66f9cd6",
        weights_sha: "d4dd5542fd6a1d35639e21384238f3bfe6c557c849d392b5905d33ee29e71db5",
        configuration_sha: "160c1df40a60d4ef5a6014d536fd845c33aabfd1f318458ac7f87cfe91ebbe76" },
    Model { size: "base", english: false, bytes: 290_403_936, revision: "e37978b90ca9030d5170a5c07aadb050351a65bb",
        weights_sha: "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b",
        configuration_sha: "a153c53883a6799b6f056b4a8d1a515c9926d03994682ba88a7616618d7da0c1" },
    Model { size: "small", english: true, bytes: 966_992_008, revision: "e8727524f962ee844a7319d92be39ac1bd25655a",
        weights_sha: "6014ac49b506df900f66f4aca6b0801eed7245594ace97bcaf73e0ae5b863066",
        configuration_sha: "3441094addfb2a31ef62ea117e95bd6e437bbad8e93d3697fe420a4a6d3603a5" },
    Model { size: "small", english: false, bytes: 966_995_080, revision: "973afd24965f72e36ca33b3055d56a652f456b4d",
        weights_sha: "1d7734884874f1a1513ed9aa760a4f8e97aaa02fd6d93a3a85d27b2ae9ca596b",
        configuration_sha: "e6a2b489da1b5aed65a8eb8d1e7466fa867ad5643a8bc138ba708bd56b2875c4" },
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
    pub fn directory(&self) -> PathBuf {
        wbs_log::log_path().with_file_name("models").join(format!("whisper-{}", self.name()))
    }
    /// Gives each file of the model and the SHA-256 it must have. The weights come last.
    fn files(&self) -> [(&'static str, &'static str); 3] {
        let tokenizer_sha = if self.english { TOKENIZER_SHA_ENGLISH } else { TOKENIZER_SHA_EVERY_LANGUAGE };
        [("config.json", self.configuration_sha), ("tokenizer.json", tokenizer_sha), (WEIGHTS, self.weights_sha)]
    }
    /// Gives the address of one file at the fixed revision.
    fn url(&self, file_name: &str) -> String {
        format!("https://huggingface.co/openai/whisper-{}/resolve/{}/{file_name}", self.name(), self.revision)
    }
    /// Tells if the whole model is on the disk. Why the weights are only measured: they get their name only after the
    /// check. The two small files are checked here: an older download took them unchecked.
    pub fn here(&self) -> bool {
        let folder = self.directory();
        std::fs::metadata(folder.join(WEIGHTS)).is_ok_and(|metadata| metadata.len() == self.bytes)
            && self.files().iter().filter(|(file_name, _)| *file_name != WEIGHTS).all(|(file_name, expected)| unchanged_and_right(&folder.join(file_name), expected))
    }
    /// Downloads what is missing. `go` is asked while it runs: false stops it. Tells `progress` how much there is, 0 to 1.
    /// One download at a time: each recognizer is its own process, and two would write into one file.
    pub fn fetch(&self, go: &dyn Fn() -> bool, progress: &dyn Fn(f64)) -> Result<(), String> {
        let folder = self.directory();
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
        wbs_log::information("speech", &format!("downloading whisper-{} ({} MB) from huggingface.co", self.name(), self.bytes / 1_000_000));
        for (file_name, expected) in self.files() {
            let to = folder.join(file_name);
            let part = folder.join(format!("{file_name}.part"));
            if sha(&to).is_ok_and(|found| found == expected) {
                continue;
            }
            // Only the weights are large enough to go on from a part.
            if file_name != WEIGHTS {
                let _ = std::fs::remove_file(&part);
            }
            let url = self.url(file_name);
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
                if file_name == WEIGHTS {
                    let bytes_so_far = std::fs::metadata(&part).map_or(0, |metadata| metadata.len());
                    progress(bytes_so_far as f64 / self.bytes as f64);
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            };
            // A part that was whole already: curl asks for what comes after the end and fails.
            let whole = file_name == WEIGHTS && std::fs::metadata(&part).is_ok_and(|metadata| metadata.len() == self.bytes);
            if !ok && !whole {
                return Err(format!("the download of whisper-{} failed: is this machine online?", self.name()));
            }
            if sha(&part).map_err(|error| error.to_string())? != expected {
                let _ = std::fs::remove_file(&part);
                return Err(format!("whisper-{}: the download of {file_name} is damaged (SHA-256), it was removed", self.name()));
            }
            std::fs::rename(&part, &to).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// Tells if a file has this SHA-256. It is read again only when its time or size changed. Why: the list of the models
/// is asked for again and again.
fn unchanged_and_right(path: &Path, expected: &str) -> bool {
    static SEEN: Mutex<Vec<(PathBuf, SystemTime, u64, String)>> = Mutex::new(Vec::new());
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    let Ok(modified) = metadata.modified() else { return false };
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, _, found)) = seen.iter().find(|(known, time, length, _)| known == path && *time == modified && *length == metadata.len()) {
        return found == expected;
    }
    let Ok(found) = sha(path) else { return false };
    let right = found == expected;
    seen.retain(|(known, ..)| known != path);
    seen.push((path.to_path_buf(), modified, metadata.len(), found));
    right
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hexadecimal(text: &str, length: usize) -> bool {
        text.len() == length && text.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    }

    #[test]
    fn every_model_is_pinned_and_every_file_has_a_hash() {
        for model in &MODELS {
            assert!(hexadecimal(model.revision, 40), "{}", model.name());
            for (file_name, expected) in model.files() {
                assert!(hexadecimal(expected, 64), "{} {file_name}", model.name());
                assert!(model.url(file_name).contains(&format!("/resolve/{}/", model.revision)));
            }
        }
    }

    #[test]
    fn a_changed_file_is_seen() {
        let path = std::env::temp_dir().join(format!("wbs-speech-hash-{}", std::process::id()));
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        std::fs::write(&path, "").unwrap();
        assert!(unchanged_and_right(&path, empty));
        assert!(unchanged_and_right(&path, empty));
        std::fs::write(&path, "changed").unwrap();
        assert!(!unchanged_and_right(&path, empty));
        std::fs::remove_file(&path).unwrap();
        assert!(!unchanged_and_right(&path, empty));
    }

    /// Why ignored: it downloads 151 MB from huggingface.co. Set WBS_LOG_FILE to a scratch folder for it.
    #[test]
    #[ignore]
    fn the_pinned_model_downloads() {
        let model = Model::of("tiny", "en");
        model.fetch(&|| true, &|_| {}).unwrap();
        assert!(model.here());
        // A file that an older download left, unchecked, is taken again.
        std::fs::write(model.directory().join("config.json"), "{}").unwrap();
        assert!(!model.here());
        model.fetch(&|| true, &|_| {}).unwrap();
        assert!(model.here());
    }
}
