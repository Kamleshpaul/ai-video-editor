//! The compositor, and the preview player and exporter built on it.
use crate::{Result, ThumbImage};
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;
use rushes_core::{Frame, Project};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Realtime playback of a project with sound. All methods return at once and may be called from
/// the UI thread; work happens on the player's own threads/queues.
pub struct PreviewPlayer {
    _todo: (),
}

impl PreviewPlayer {
    /// `on_frame` runs on a background thread for each new composited frame (while playing, after
    /// each seek, and after each project change), at most once per display frame.
    pub fn new(on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>) -> Self {
        let _ = on_frame;
        todo!("render agent")
    }
    /// Shows an edited project, keeping the playhead and play state. Cheap when only looks changed
    /// (text, colour, transform); rebuilds the audio/video composition only when timing did.
    pub fn set_project(&self, project: Arc<Project>) {
        let _ = project;
        todo!("render agent")
    }
    /// Longest side of preview frames in pixels (default 960).
    pub fn set_preview_size(&self, max_side: u32) {
        let _ = max_side;
        todo!("render agent")
    }
    pub fn play(&self) {
        todo!("render agent")
    }
    pub fn pause(&self) {
        todo!("render agent")
    }
    pub fn is_playing(&self) -> bool {
        todo!("render agent")
    }
    /// Exact. Rapid calls while scrubbing coalesce to the latest.
    pub fn seek(&self, frame: Frame) {
        let _ = frame;
        todo!("render agent")
    }
    /// Current playhead; clamped to the project. Playback stops by itself at the end.
    pub fn position(&self) -> Frame {
        todo!("render agent")
    }
    /// Last playback error, for the UI to show.
    pub fn error(&self) -> Option<String> {
        todo!("render agent")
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

/// *Blocking.* Writes an .mp4 (AAC 48 kHz stereo 192 kbps, Rec.709, fast-start). Writes to a
/// temporary sibling and renames on success; a failed or cancelled export leaves nothing behind.
pub fn export(project: &Arc<Project>, out: &Path, settings: &ExportSettings, progress: &dyn Fn(f32), cancel: &CancelToken) -> Result<()> {
    let _ = (project, out, settings, progress, cancel);
    todo!("render agent")
}

/// *Blocking.* One composited frame, longest side at most `max_side`.
pub fn render_frame(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<ThumbImage> {
    let _ = (project, frame, max_side);
    todo!("render agent")
}

/// *Blocking.* [`render_frame`] as PNG bytes.
pub fn render_png(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<Vec<u8>> {
    let _ = (project, frame, max_side);
    todo!("render agent")
}
