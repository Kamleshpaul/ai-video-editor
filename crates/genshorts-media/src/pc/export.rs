//! Writing a finished video, and single frames.
use super::draw::Painter;
use super::picture::to_nv12;
use super::platform::VideoWriter;
use super::reels::Reels;
use super::sound::{Mixer, Stereo};
use crate::loudness::Limiter;
use super::words::ensure_fonts;
use crate::common::{default_bitrate, find_missing_media, output_dimensions_from_max_side, output_dimensions_from_short_side, project_at_fps};
use crate::{CancelToken, ExportCodec, ExportSettings, MediaError, Result, ThumbImage};
use genshorts_core::{CaptionCue, Frame, Project};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::sync_channel;

pub(super) const RATE: u32 = 48_000;

/// What the encoder must make.
#[derive(Clone, Copy, Debug)]
pub(super) struct Format {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub hevc: bool,
    pub bitrate: u32,
    pub sound: bool,
}

/// Takes finished frames (NV12, BT.709) and the sound that goes with each.
pub(super) trait Sink {
    fn picture(&mut self, nv12: &[u8]) -> Result<()>;
    fn sound(&mut self, samples: &[Stereo]) -> Result<()>;
}

pub(super) fn cues(project: &Project) -> Vec<CaptionCue> {
    if project.captions.enabled && project.assets.iter().any(|a| a.transcript.is_some()) { genshorts_core::caption_cues(project) } else { Vec::new() }
}

/// *Blocking.* Writes an `.mp4` (AAC 48 kHz stereo 192 kbps, Rec.709). Writes to a temporary
/// sibling and renames on success; a failed or cancelled export leaves nothing behind.
pub fn export(project: &Arc<Project>, out: &Path, settings: &ExportSettings, progress: &dyn Fn(f32), cancel: &CancelToken) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    if project.duration() <= 0 {
        return Err(MediaError::Message("There's nothing on the timeline to export.".into()));
    }
    if let Some(missing) = find_missing_media(project) {
        return Err(MediaError::Message(missing));
    }
    let export_project = project_at_fps(project, settings.fps.clamp(1, 120));
    let (width, height) = output_dimensions_from_short_side(export_project.canvas.width, export_project.canvas.height, settings.short_side);
    let fps = export_project.canvas.fps.max(1);
    let format = Format {
        width,
        height,
        fps,
        hevc: settings.codec == ExportCodec::Hevc,
        bitrate: settings.bitrate.unwrap_or_else(|| default_bitrate(width, height, fps, settings.codec)),
        sound: !Mixer::new(&export_project, RATE).is_silent(),
    };
    // Media Foundation goes by the extension, so it stays .mp4.
    let name = out.file_stem().unwrap_or_default().to_string_lossy();
    let part = out.with_file_name(format!(".{name}.{}.part.mp4", std::process::id()));
    if let Some(folder) = out.parent() {
        std::fs::create_dir_all(folder).map_err(|e| MediaError::Message(format!("{}: {e}", folder.display())))?;
    }
    let done = write(&export_project, format, &|| VideoWriter::create(&part, format), &|w| w.finish(), progress, cancel)
        .and_then(|()| std::fs::rename(&part, out).map_err(|e| MediaError::Message(format!("{}: {e}", out.display()))));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// Draws every frame here while another thread encodes the ones before it.
pub(super) fn write<S: Sink>(
    project: &Arc<Project>,
    format: Format,
    open: &(dyn Fn() -> Result<S> + Sync),
    finish: &(dyn Fn(S) -> Result<()> + Sync),
    progress: &dyn Fn(f32),
    cancel: &CancelToken,
) -> Result<()> {
    let project = project_at_fps(project, format.fps);
    ensure_fonts(&project.style.font_files);
    let size = (format.width, format.height);
    let fps = f64::from(project.canvas.fps.max(1));
    let total = project.duration().max(1);
    let cues = cues(&project);
    let mut reels = Reels::new(size);
    reels.running = true;
    let mut painter = Painter::new();
    std::thread::scope(|s| {
        let (send, frames) = sync_channel::<ThumbImage>(3);
        let encoder = s.spawn({
            let project = project.clone();
            move || -> Result<()> {
                let mut sink = open()?;
                let mut mixer = Mixer::new(&project, RATE);
                let mut limiter = Limiter::new(RATE);
                let mut heard = 0i64;
                let mut sound: Vec<Stereo> = Vec::new();
                let mut n = 0i64;
                while let Ok(frame) = frames.recv() {
                    sink.picture(&to_nv12(&frame))?;
                    n += 1;
                    if format.sound {
                        let until = (n as f64 / fps * f64::from(RATE)).round() as i64;
                        sound.resize((until - heard) as usize, [0.0; 2]);
                        mixer.fill(heard, &mut sound);
                        sound.iter_mut().for_each(|s| *s = limiter.next(*s));
                        sink.sound(&sound)?;
                        heard = until;
                    }
                }
                // Fewer than all means it was cancelled or failed: the file is thrown away.
                if n == total { finish(sink) } else { Ok(()) }
            }
        });
        let mut stopped = Ok(());
        for n in 0..total {
            if cancel.is_cancelled() {
                stopped = Err(MediaError::Cancelled);
                break;
            }
            let frame = n;
            reels.look_ahead(&project, frame);
            let picture = painter.frame(&project, frame, size, &cues, &mut reels);
            if send.send(picture).is_err() {
                break;
            }
            progress((n + 1) as f32 / total as f32 * 0.99);
        }
        drop(send);
        let encoded = encoder.join().unwrap_or_else(|_| Err(MediaError::Message("The encoder stopped unexpectedly.".into())));
        stopped.and(encoded)
    })?;
    progress(1.0);
    Ok(())
}

/// *Blocking.* One composited frame, longest side at most `max_side`.
pub fn render_frame(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<ThumbImage> {
    render_with(&mut Painter::new(), project, frame, max_side)
}

pub(super) fn render_with(painter: &mut Painter, project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<ThumbImage> {
    ensure_fonts(&project.style.font_files);
    let size = output_dimensions_from_max_side(project.canvas.width, project.canvas.height, max_side);
    let frame = frame.clamp(0, (project.duration() - 1).max(0));
    Ok(painter.frame(project, frame, size, &cues(project), &mut Reels::new(size)))
}

/// *Blocking.* [`render_frame`] as PNG bytes.
pub fn render_png(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<Vec<u8>> {
    let img = render_frame(project, frame, max_side)?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut png, &img.rgba, img.width, img.height, image::ColorType::Rgba8, image::ImageFormat::Png)
        .map_err(|e| MediaError::Message(e.to_string()))?;
    Ok(png.into_inner())
}
