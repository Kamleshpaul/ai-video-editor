//! Everything that touches pixels and samples on macOS, in Rust through `objc2` bindings to
//! AVFoundation, Core Image, Core Text and Speech. No ffmpeg, no C.
//!
//! One compositor draws preview, stills and exports, so what you see is what you export.
//! Every function here may be called from any thread unless it says otherwise, and none may be
//! called from the UI thread when marked *blocking*.

pub mod analysis;
pub mod fonts;
mod look;
pub mod pace;
pub mod render;
pub mod speech;
pub mod synth;

pub use analysis::{MediaInfo, ThumbImage, load_image, probe, thumbnails, waveform};
pub use fonts::{FontInfo, families, register_font};
pub use pace::{Pace, contact_sheet, pace};
pub use render::{
    CancelToken, ExportCodec, ExportSettings, PlayerFrame, PreviewPlayer, SharedPixelBuffer, export, render_frame,
    render_png,
};
pub use speech::{awaiting_speech_permission, transcribe, transcription_available};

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
