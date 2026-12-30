//! Speech to text with word timings (SFSpeechRecognizer, on-device when the locale supports it).
use crate::{CancelToken, Result};
use rushes_core::Transcript;
use std::path::Path;

/// Whether transcription can run in this process. macOS kills a process that asks for speech
/// access without an `NSSpeechRecognitionUsageDescription` in its bundle, so this checks the main
/// bundle's Info.plist first and returns a sentence the UI can show when it can't.
pub fn transcription_available() -> std::result::Result<(), String> {
    todo!("analysis agent")
}

/// *Blocking.* `locale` like "en-US"; None uses the system's. `progress` gets 0..=1.
/// Long files are split into chunks (recognition requests are limited to about a minute), cut at
/// quiet moments so no word is split, with times stitched back to file seconds.
pub fn transcribe(path: &Path, locale: Option<&str>, progress: &dyn Fn(f32), cancel: &CancelToken) -> Result<Transcript> {
    let _ = (path, locale, progress, cancel);
    todo!("analysis agent")
}
