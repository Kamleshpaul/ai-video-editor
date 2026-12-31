//! The media engine for Windows. Everything but reading and writing video files is plain Rust that
//! also runs on the Mac, where the tests compare it with the Mac's engine; `win` holds the rest.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

mod cpu;
mod draw;
mod export;
mod files;
mod gpu;
mod grade;
mod picture;
mod player;
mod reels;
mod sound;
#[cfg(test)]
mod tests;
mod words;

#[cfg(windows)]
#[path = "win.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "mac_for_tests.rs"]
mod platform;

pub use export::{export, render_frame, render_png};
pub(crate) use files::hear;
pub use files::{load_image, probe, thumbnails, thumbnails_within, waveform};
pub use player::PreviewPlayer;
pub use words::{families, register_font};

pub(crate) use files::small_frames;

use crate::{CancelToken, Result, ThumbImage};
use genshorts_core::{Frame, Transcript};
use std::path::Path;
use std::sync::Arc;

/// A finished frame, opaque sRGB.
#[derive(Clone)]
pub struct SharedPixelBuffer(pub Arc<ThumbImage>);

#[derive(Clone)]
pub struct PlayerFrame {
    pub buffer: SharedPixelBuffer,
    pub frame: Frame,
}

const NO_SPEECH: &str = "Turning speech into captions works only on a Mac for now. You can still add titles.";

pub fn transcription_available() -> std::result::Result<(), String> {
    Err(NO_SPEECH.into())
}

pub fn awaiting_speech_permission() -> bool {
    false
}

pub fn transcribe(_path: &Path, _locale: Option<&str>, _progress: &dyn Fn(f32), _cancel: &CancelToken) -> Result<Transcript> {
    Err(NO_SPEECH.to_string().into())
}
