//! The compositor, and the preview player and exporter built on it.
pub(crate) mod ci_util;
pub(crate) mod composition;
pub(crate) mod compositor;
mod export;
mod player;
pub(crate) mod text;

use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;
use t3_video_core::Frame;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use export::{export, render_frame, render_png};
pub use player::PreviewPlayer;

/// A finished, immutable, IOSurface-backed BGRA (sRGB/Rec.709) frame, safe to send between threads.
#[derive(Clone)]
pub struct SharedPixelBuffer(pub CFRetained<CVPixelBuffer>);
// SAFETY: CoreVideo retain/release is thread-safe and nobody writes to the buffer after it's
// wrapped here.
unsafe impl Send for SharedPixelBuffer {}
// SAFETY: as above; shared access is read-only.
unsafe impl Sync for SharedPixelBuffer {}

#[derive(Clone)]
pub struct PlayerFrame {
    pub buffer: SharedPixelBuffer,
    pub frame: Frame,
}

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportCodec {
    H264,
    Hevc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    /// Shorter side in pixels: 720, 1080 or 2160. The aspect comes from the canvas.
    pub short_side: u32,
    pub fps: u32,
    pub codec: ExportCodec,
    /// Video bits per second; None picks a high-quality rate for the size and fps.
    pub bitrate: Option<u32>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self { short_side: 1080, fps: 30, codec: ExportCodec::H264, bitrate: None }
    }
}
