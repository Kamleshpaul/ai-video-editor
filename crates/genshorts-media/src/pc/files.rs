//! Reading files: probing, thumbnails, stills and waveforms.
use super::picture::{Raw, halved};
use super::platform::{self, VideoReader};
use super::sound::Reader;
use crate::{MediaError, MediaInfo, Result, ThumbImage};
use genshorts_core::AssetKind;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::Path;

fn fail(path: &Path, why: impl std::fmt::Display) -> MediaError {
    MediaError::Message(format!("{}: {why}", path.display()))
}

fn is_file(path: &Path) -> Result<()> {
    if path.is_file() { Ok(()) } else { Err(MediaError::Message(format!("File not found: {}", path.display()))) }
}

const STILLS: [&str; 10] = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "heif"];

fn is_still(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| STILLS.contains(&e.to_lowercase().as_str()))
}

/// *Blocking.*
pub fn probe(path: &Path) -> Result<MediaInfo> {
    is_file(path)?;
    if crate::drawn::is_drawn(path) {
        return crate::drawn::probe(path);
    }
    if is_still(path) {
        let (width, height) = match still_size(path) {
            Some(size) => size,
            None => platform::still(path).map(|i| (i.width, i.height)).map_err(|_| fail(path, "This picture can't be read."))?,
        };
        return Ok(MediaInfo { kind: AssetKind::Image, duration: 0.0, width, height, fps: 0.0, has_audio: false });
    }
    let video = platform::probe_video(path);
    if let Ok(Some(info)) = &video {
        return Ok(info.clone());
    }
    let sound = Reader::open(path).ok_or_else(|| match video {
        Err(e) => e,
        _ => fail(path, "This file has no picture or sound that can be read."),
    })?;
    let mut duration = sound.seconds();
    if duration <= 0.0 {
        let rate = sound.rate();
        sound.each_piece(|at, piece| {
            duration = at + piece.len() as f64 / rate;
            true
        });
    }
    Ok(MediaInfo { kind: AssetKind::Audio, duration, width: 0, height: 0, fps: 0.0, has_audio: true })
}

fn still_size(path: &Path) -> Option<(u32, u32)> {
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    use image::metadata::Orientation as O;
    let sideways = matches!(decoder.orientation().ok()?, O::Rotate90 | O::Rotate270 | O::Rotate90FlipH | O::Rotate270FlipH);
    Some(if sideways { (h, w) } else { (w, h) })
}

fn open_still(path: &Path) -> Result<DynamicImage> {
    let read = || -> Option<DynamicImage> {
        let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
        let turn = decoder.orientation().ok()?;
        let mut img = DynamicImage::from_decoder(decoder).ok()?;
        img.apply_orientation(turn);
        Some(img)
    };
    if let Some(img) = read() {
        return Ok(img);
    }
    let raw = platform::still(path).map_err(|_| fail(path, "This picture can't be read."))?;
    image::RgbaImage::from_raw(raw.width, raw.height, raw.rgba).map(DynamicImage::from).ok_or_else(|| fail(path, "This picture can't be read."))
}

/// *Blocking.* A still, upright, its longest side at most `max_side`.
pub fn load_image(path: &Path, max_side: u32) -> Result<ThumbImage> {
    is_file(path)?;
    if crate::drawn::is_drawn(path) {
        return crate::drawn::still(path, max_side);
    }
    let img = open_still(path)?;
    let longest = img.width().max(img.height());
    let img = if longest > max_side.max(1) { img.resize(max_side.max(1), max_side.max(1), FilterType::Triangle) } else { img };
    Ok(finished(img))
}

/// *Blocking.* A photo for the compositor, upright, its longer side at most `side` pixels, and how
/// many bytes that takes.
pub(super) fn open_photo(path: &Path, side: u32) -> Option<(Raw, usize)> {
    let mut img = load_image(path, u32::MAX).ok()?;
    let longest = |i: &ThumbImage| i.width.max(i.height);
    while longest(&img) / 2 >= side.max(1) {
        img = halved(&img);
    }
    if longest(&img) > side {
        let k = f64::from(side) / f64::from(longest(&img));
        let [w, h] = [img.width, img.height].map(|v| (f64::from(v) * k).round().max(1.0) as u32);
        let px = image::RgbaImage::from_raw(img.width, img.height, img.rgba)?;
        img = ThumbImage { width: w, height: h, rgba: image::imageops::resize(&px, w, h, FilterType::Triangle).into_raw() };
    }
    let bytes = img.rgba.len();
    Some((img.into(), bytes))
}

fn finished(img: DynamicImage) -> ThumbImage {
    let mut img = img.into_rgba8();
    for p in img.pixels_mut() {
        let a = u16::from(p[3]);
        if a < 255 {
            for c in 0..3 {
                p[c] = ((u16::from(p[c]) * a + 127) / 255) as u8;
            }
        }
    }
    ThumbImage { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

/// *Blocking.* One image per time (seconds), each at most `max_height` tall. Calls `on_image`
/// as each is ready, in order. Stops early if it returns false.
pub fn thumbnails(path: &Path, times: &[f64], max_height: u32, on_image: &mut dyn FnMut(usize, ThumbImage) -> bool) -> Result<()> {
    if times.is_empty() {
        return Ok(());
    }
    if max_height == 0 {
        return Err(MediaError::Message("max_height must be greater than 0".into()));
    }
    is_file(path)?;
    if crate::drawn::is_drawn(path) {
        return crate::drawn::thumbnails(path, times, max_height, on_image);
    }
    let small = |img: ThumbImage| -> Option<ThumbImage> {
        if img.height <= max_height {
            return Some(img);
        }
        let width = (u64::from(img.width) * u64::from(max_height) / u64::from(img.height)).max(1) as u32;
        let img = image::RgbaImage::from_raw(img.width, img.height, img.rgba)?;
        let img = image::imageops::resize(&img, width, max_height, FilterType::Triangle);
        Some(ThumbImage { width, height: max_height, rgba: img.into_raw() })
    };
    let bad = || fail(path, "A picture couldn't be made.");
    if is_still(path) {
        let img = small(finished(open_still(path)?)).ok_or_else(bad)?;
        for i in 0..times.len() {
            if !on_image(i, img.clone()) {
                break;
            }
        }
        return Ok(());
    }
    let info = probe(path)?;
    let shrink = [4, 2].into_iter().find(|k| info.height / k >= max_height).unwrap_or(1);
    let mut reader = VideoReader::open(path, shrink as usize)?;
    for (i, at) in times.iter().enumerate() {
        let frame = reader.frame(at.clamp(0.0, info.duration.max(0.0)))?;
        let img = small(std::sync::Arc::unwrap_or_clone(frame)).ok_or_else(bad)?;
        if !on_image(i, img) {
            break;
        }
    }
    Ok(())
}

/// *Blocking.* [`thumbnails`] that may be off by at most `slack` seconds. These always are exact.
pub fn thumbnails_within(
    path: &Path,
    times: &[f64],
    max_height: u32,
    _slack: f64,
    on_image: &mut dyn FnMut(usize, ThumbImage) -> bool,
) -> Result<()> {
    thumbnails(path, times, max_height, on_image)
}

/// Every frame of the first `seconds` in turn, squeezed into a square of `side` pixels.
pub(crate) fn small_frames(path: &Path, side: u32, seconds: f64, on_frame: &mut dyn FnMut(f64, ThumbImage)) -> Result<()> {
    let info = probe(path)?;
    let step = 1.0 / if info.fps > 1.0 { info.fps } else { 30.0 };
    let mut reader = VideoReader::open(path, 4)?;
    let (n, side) = (side as usize, side);
    for i in 0..(seconds.min(info.duration) / step) as usize {
        let at = i as f64 * step;
        let frame = reader.frame(at + step * 0.5)?;
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut rgba = Vec::with_capacity(n * n * 4);
        for y in 0..n {
            for x in 0..n {
                // The mean of the pixels under this one.
                let (x0, y0) = (x * w / n, y * h / n);
                let (x1, y1) = (((x + 1) * w / n).max(x0 + 1), ((y + 1) * h / n).max(y0 + 1));
                let mut sum = [0u32; 4];
                for y in y0..y1 {
                    for p in frame.rgba[(y * w + x0) * 4..(y * w + x1) * 4].as_chunks::<4>().0.iter() {
                        sum = std::array::from_fn(|c| sum[c] + u32::from(p[c]));
                    }
                }
                rgba.extend(sum.map(|v| (v / ((x1 - x0) * (y1 - y0)) as u32) as u8));
            }
        }
        on_frame(at, ThumbImage { width: side, height: side, rgba });
    }
    Ok(())
}

/// The sound of `from..to` seconds of a file, a piece at a time, with its sample rate.
pub(crate) fn hear(path: &Path, from: f64, to: f64, f: &mut dyn FnMut(u32, &[[f32; 2]])) -> Result<()> {
    is_file(path)?;
    if is_still(path) {
        return Ok(());
    }
    let Some(mut reader) = Reader::open(path) else { return Ok(()) };
    let rate = reader.rate();
    let mut part = vec![[0.0; 2]; rate as usize / 2];
    let mut at = from.max(0.0);
    let to = if reader.seconds() > 0.0 { to.min(reader.seconds()) } else { to };
    while at < to {
        let n = (((to - at) * rate).ceil() as usize).min(part.len());
        reader.read(at, rate, &mut part[..n]);
        f(rate as u32, &part[..n]);
        at += n as f64 / rate;
    }
    Ok(())
}

/// *Blocking.* Peak level 0..=1 of each `1 / per_second` slice of the first audio track, mono mix.
/// Empty when there's no audio.
pub fn waveform(path: &Path, per_second: u32) -> Result<Vec<f32>> {
    if per_second == 0 {
        return Err(MediaError::Message("per_second must be greater than 0".into()));
    }
    is_file(path)?;
    if is_still(path) {
        return Ok(Vec::new());
    }
    let Some(reader) = Reader::open(path) else { return Ok(Vec::new()) };
    let rate = reader.rate();
    let mut peaks: Vec<f32> = Vec::new();
    reader.each_piece(|at, piece| {
        for (i, s) in piece.iter().enumerate() {
            let slot = ((at + i as f64 / rate) * f64::from(per_second)) as usize;
            if slot >= peaks.len() {
                peaks.resize(slot + 1, 0.0);
            }
            peaks[slot] = peaks[slot].max(((s[0] + s[1]) * 0.5).abs().min(1.0));
        }
        true
    });
    Ok(peaks)
}
