//! Everything that touches pixels and samples.
//!
//! On macOS, `objc2` bindings to AVFoundation, Core Image, Core Text and Speech. On Windows
//! (`pc`), a compositor, text and sound mixer in plain Rust, with Media Foundation reading and
//! writing video. No ffmpeg, no C.
//!
//! One compositor draws preview, stills and exports, so what you see is what you export.
//! Every function here may be called from any thread unless it says otherwise, and none may be
//! called from the UI thread when marked *blocking*.

mod common;
pub mod check;
mod cut;
pub mod drawn;
pub mod map;
pub mod graphic;
mod look;
pub mod loudness;
pub mod moving;
pub mod pace;
mod photos;
mod solid;
pub mod synth;
pub mod voice;
pub mod watch;

#[cfg(target_os = "macos")]
pub mod analysis;
#[cfg(target_os = "macos")]
pub mod fonts;
#[cfg(target_os = "macos")]
pub mod render;
#[cfg(target_os = "macos")]
pub mod speech;
// Its tests run on the Mac, where they compare it with the Mac's own compositor.
#[cfg(any(windows, test))]
mod pc;

pub use cut::{count_length_once, cut_sound};
pub use drawn::pictures_beside;
pub use graphic::font_families_in;
pub use common::{CancelToken, ExportCodec, ExportSettings, FontInfo, MediaInfo, ThumbImage};
pub use pace::{Pace, contact_sheet, pace};

#[cfg(target_os = "macos")]
pub use {
    analysis::{load_image, probe, thumbnails, thumbnails_within, waveform},
    fonts::{families, register_font},
    render::{PlayerFrame, PreviewPlayer, SharedPixelBuffer, export, render_frame, render_png},
    speech::{awaiting_speech_permission, transcribe, transcription_available},
};
#[cfg(windows)]
pub use pc::{
    PlayerFrame, PreviewPlayer, SharedPixelBuffer, awaiting_speech_permission, export, families, load_image, probe,
    register_font, render_frame, render_png, thumbnails, thumbnails_within, transcribe, transcription_available, waveform,
};

#[cfg(target_os = "macos")]
use analysis as engine;
#[cfg(windows)]
use pc as engine;

#[derive(Debug, Clone, thiserror::Error)]
pub enum MediaError {
    #[error("{0}")]
    Message(String),
    #[error("cancelled")]
    Cancelled,
}

impl From<String> for MediaError {
    fn from(s: String) -> Self {
        Self::Message(s)
    }
}

pub type Result<T> = std::result::Result<T, MediaError>;
