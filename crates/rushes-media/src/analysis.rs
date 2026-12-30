//! Reading files: probing, thumbnails, waveforms.
use crate::Result;
use rushes_core::{Asset, AssetKind};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct MediaInfo {
    pub kind: AssetKind,
    pub duration: f64,
    /// Upright (preferredTransform / EXIF orientation applied).
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
}

impl MediaInfo {
    /// An asset with an empty id, ready for `EditCommand::AddAsset`.
    pub fn into_asset(self, path: &Path) -> Asset {
        Asset {
            id: String::new(),
            path: path.to_path_buf(),
            name: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            kind: self.kind,
            duration: self.duration,
            width: self.width,
            height: self.height,
            fps: self.fps,
            has_audio: self.has_audio,
            transcript: None,
        }
    }
}

/// Upright RGBA8, premultiplied, sRGB, tightly packed.
#[derive(Clone, Debug, PartialEq)]
pub struct ThumbImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// *Blocking.* mp4/mov/m4v, mp3/m4a/wav/aiff, jpg/png/heic/webp/gif.
pub fn probe(path: &Path) -> Result<MediaInfo> {
    let _ = path;
    todo!("analysis agent")
}

/// *Blocking.* One image per time (seconds), each at most `max_height` tall. Calls `on_image`
/// as each is ready, in order. Stops early if it returns false.
pub fn thumbnails(path: &Path, times: &[f64], max_height: u32, on_image: &mut dyn FnMut(usize, ThumbImage) -> bool) -> Result<()> {
    let _ = (path, times, max_height, on_image);
    todo!("analysis agent")
}

/// *Blocking.* A still image file, downscaled so its longer side is at most `max_side`.
pub fn load_image(path: &Path, max_side: u32) -> Result<ThumbImage> {
    let _ = (path, max_side);
    todo!("analysis agent")
}

/// *Blocking.* Peak level 0..=1 of each `1 / per_second` slice of the first audio track, mono mix.
/// Empty when there's no audio.
pub fn waveform(path: &Path, per_second: u32) -> Result<Vec<f32>> {
    let _ = (path, per_second);
    todo!("analysis agent")
}
