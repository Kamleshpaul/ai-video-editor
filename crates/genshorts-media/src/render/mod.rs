//! The compositor, and the preview player and exporter built on it.
pub(crate) mod ci_util;
pub(crate) mod composition;
pub(crate) mod compositor;
mod export;
mod player;
pub(crate) mod text;

use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;
use genshorts_core::Frame;

pub use crate::common::{CancelToken, ExportCodec, ExportSettings};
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

