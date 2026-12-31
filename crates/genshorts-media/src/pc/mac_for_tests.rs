//! Stands in for `win` when the tests run on a Mac: the Mac's own decoders, and no encoder.
use super::export::{Format, Sink};
use super::picture::Raw;
use super::sound::{Pieces, Stereo};
use crate::{MediaError, MediaInfo, Result, ThumbImage};
use genshorts_core::AssetKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct VideoReader {
    path: PathBuf,
    height: u32,
    last: Option<(f64, Raw)>,
}

impl VideoReader {
    pub fn open(path: &Path, shrink: usize) -> Result<Self> {
        let info = crate::analysis::probe(path)?;
        Ok(Self { path: path.to_path_buf(), height: info.height / shrink as u32, last: None })
    }

    pub fn frame(&mut self, at: f64) -> Result<Raw> {
        if let Some((t, raw)) = &self.last
            && (t - at).abs() < 1e-6
        {
            return Ok(raw.clone());
        }
        let mut got = None;
        crate::analysis::thumbnails(&self.path, &[at], self.height, &mut |_, image| {
            got = Some(image);
            false
        })?;
        let raw = Arc::new(got.ok_or_else(|| MediaError::Message("no picture".into()))?);
        self.last = Some((at, raw.clone()));
        Ok(raw)
    }
}

pub(super) fn probe_video(path: &Path) -> Result<Option<MediaInfo>> {
    crate::analysis::probe(path).map(|i| Some(i).filter(|i| i.kind == AssetKind::Video))
}

pub(super) fn still(_path: &Path) -> Result<ThumbImage> {
    Err(MediaError::Message("not on a Mac".into()))
}

pub(super) fn sound(_path: &Path) -> Option<Box<dyn Pieces + Send>> {
    None
}

pub(super) struct VideoWriter;

impl VideoWriter {
    pub fn create(_path: &Path, _format: Format) -> Result<Self> {
        Err(MediaError::Message("not on a Mac".into()))
    }

    pub fn finish(self) -> Result<()> {
        Ok(())
    }
}

impl Sink for VideoWriter {
    fn picture(&mut self, _nv12: &[u8]) -> Result<()> {
        Ok(())
    }

    fn sound(&mut self, _samples: &[Stereo]) -> Result<()> {
        Ok(())
    }
}
