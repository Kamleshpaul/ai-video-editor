//! Reading files: probing, thumbnails, waveforms.
use crate::render::ci_util::pixel_buffer_to_thumb;
use crate::{CancelToken, MediaError, MediaInfo, Result, ThumbImage};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_av_foundation::{
    AVAssetImageGenerator, AVAssetReader, AVAssetReaderOutput, AVAssetReaderStatus,
    AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeAudio, AVMediaTypeVideo, AVURLAsset,
};
use objc2_avf_audio::{
    AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey, AVLinearPCMIsFloatKey,
    AVLinearPCMIsNonInterleaved, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGRectApplyAffineTransform, kCGColorSpaceSRGB,
};
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_core_video::{
    kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_image_io::{
    CGImageSource, CGImageSourceStatus, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
    kCGImagePropertyPixelWidth, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
};
use genshorts_core::AssetKind;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::ptr::{self, NonNull};

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6c70_636d; // 'lpcm'
const K_CM_BLOCK_BUFFER_NO_ERR: i32 = 0;

/// *Blocking.* mp4/mov/m4v, mp3/m4a/wav/aiff, jpg/png/heic/webp/gif.
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.exists() {
        return Err(MediaError::Message(format!("File not found: {}", path.display())));
    }
    if !path.is_file() {
        return Err(MediaError::Message(format!("Not a regular file: {}", path.display())));
    }

    if crate::drawn::is_drawn(path) {
        return crate::drawn::probe(path);
    }

    if let Some(msg) = sniff_unsupported_format(path) {
        return Err(MediaError::Message(msg));
    }

    // Try ImageIO first for still images (jpg/png/heic/webp/gif/tiff/bmp).
    if let Some(info) = try_probe_image(path) {
        return Ok(info);
    }

    // Video / audio via AVFoundation.
    autoreleasepool(|_| probe_av(path))
}

fn sniff_unsupported_format(path: &Path) -> Option<String> {
    let mut header = [0u8; 64];
    let n = File::open(path).ok().and_then(|mut f| f.read(&mut header).ok()).unwrap_or(0);
    let bytes = &header[..n];
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    // EBML header: WebM or Matroska (MKV).
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        let lower: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
        if lower.windows(4).any(|w| w == b"webm") || ext == "webm" {
            return Some("This is a WebM file; macOS can't edit it. Convert to MP4 first.".into());
        }
        return Some("This is an MKV file; macOS can't edit it. Convert to MP4 first.".into());
    }
    if ext == "webm" {
        return Some("This is a WebM file; macOS can't edit it. Convert to MP4 first.".into());
    }
    if ext == "mkv" {
        return Some("This is an MKV file; macOS can't edit it. Convert to MP4 first.".into());
    }
    if (bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"AVI ") || ext == "avi" {
        return Some("This is an AVI file; macOS can't edit it. Convert to MP4 first.".into());
    }
    if bytes.starts_with(b"OggS") || ext == "ogg" || ext == "ogv" {
        return Some("This is an Ogg file; macOS can't edit it. Convert to MP4 or M4A first.".into());
    }
    if bytes.starts_with(b"FLV\x01") || ext == "flv" {
        return Some("This is an FLV file; macOS can't edit it. Convert to MP4 first.".into());
    }
    None
}

fn open_image_source(path: &Path) -> Option<CFRetained<CGImageSource>> {
    let url = CFURL::from_file_path(path)?;
    // SAFETY: `url` is a valid file CFURL and `options` is None.
    let src = unsafe { CGImageSource::with_url(&url, None) }?;
    // SAFETY: `src` is a valid CGImageSource.
    let status = unsafe { src.status() };
    if status != CGImageSourceStatus::StatusComplete
        && status != CGImageSourceStatus::StatusIncomplete
    {
        return None;
    }
    // SAFETY: `src` is a valid CGImageSource.
    if unsafe { src.count() } == 0 {
        return None;
    }
    Some(src)
}

fn try_probe_image(path: &Path) -> Option<MediaInfo> {
    let src = open_image_source(path)?;
    // Only treat formats ImageIO explicitly identifies as images.
    // SAFETY: `src` is a valid CGImageSource.
    let _uti = unsafe { src.r#type() }?;
    let (w, h) = upright_image_dimensions(&src)?;
    if w == 0 || h == 0 {
        return None;
    }
    Some(MediaInfo {
        kind: AssetKind::Image,
        duration: 0.0,
        width: w,
        height: h,
        fps: 0.0,
        has_audio: false,
    })
}

fn upright_image_dimensions(src: &CGImageSource) -> Option<(u32, u32)> {
    // SAFETY: `src` has at least one image and `options` is None.
    let props = unsafe { src.properties_at_index(0, None) }?;
    // SAFETY: ImageIO property dictionaries use `CFString` keys and `CFType` values.
    let typed: &CFDictionary<CFString, CFType> = unsafe { props.cast_unchecked() };
    // SAFETY: `kCGImagePropertyPixelWidth` / `Height` / `Orientation` are valid static keys.
    let raw_w = typed
        .get(unsafe { kCGImagePropertyPixelWidth })?
        .downcast_ref::<CFNumber>()?
        .as_f64()?;
    let raw_h = typed
        .get(unsafe { kCGImagePropertyPixelHeight })?
        .downcast_ref::<CFNumber>()?
        .as_f64()?;
    let orientation = typed
        .get(unsafe { kCGImagePropertyOrientation })
        .and_then(|v| v.downcast_ref::<CFNumber>()?.as_i32())
        .unwrap_or(1);

    let w = raw_w.max(0.0).round() as u32;
    let h = raw_h.max(0.0).round() as u32;
    // EXIF orientations 5..=8 include a 90° or 270° rotation.
    if (5..=8).contains(&orientation) {
        Some((h, w))
    } else {
        Some((w, h))
    }
}

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTRegisterSupplementalVideoDecoderIfAvailable(codec_type: u32);
}

/// Turns on the VP9 and AV1 decoders macOS has but hides until an app asks. Downloads from
/// Instagram and YouTube are often VP9.
pub(crate) fn enable_web_codecs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for codec in [*b"vp09", *b"av01"] {
            // SAFETY: takes a codec's four-character code by value and has no preconditions; it does
            // nothing when this Mac has no such decoder. Available since macOS 11.
            unsafe { VTRegisterSupplementalVideoDecoderIfAvailable(u32::from_be_bytes(codec)) };
        }
    });
}

pub(crate) fn open_av_asset(path: &Path) -> Result<objc2::rc::Retained<AVURLAsset>> {
    enable_web_codecs();
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| MediaError::Message(format!("Failed to resolve {}: {e}", path.display())))?
            .join(path)
    };
    let ns_path = NSString::from_str(&abs.to_string_lossy());
    let url = NSURL::fileURLWithPath(&ns_path);
    // SAFETY: `url` is a valid file NSURL and `options` is None.
    let asset = unsafe { AVURLAsset::initWithURL_options(AVURLAsset::alloc(), &url, None) };
    Ok(asset)
}

fn cm_time_seconds(t: CMTime) -> Option<f64> {
    // SAFETY: `t` is a valid CMTime value.
    let s = unsafe { t.seconds() };
    if s.is_finite() && s >= 0.0 {
        Some(s)
    } else {
        None
    }
}

fn probe_av(path: &Path) -> Result<MediaInfo> {
    let asset = open_av_asset(path)?;

    // SAFETY: `AVMediaTypeVideo` / `AVMediaTypeAudio` are valid static keys when non-None.
    let video_type = unsafe { AVMediaTypeVideo }
        .ok_or_else(|| MediaError::Message("AVMediaTypeVideo unavailable".into()))?;
    let audio_type = unsafe { AVMediaTypeAudio }
        .ok_or_else(|| MediaError::Message("AVMediaTypeAudio unavailable".into()))?;

    // SAFETY: `asset` is a valid AVURLAsset.
    if !unsafe { asset.isReadable() } {
        return Err(MediaError::Message(format!(
            "macOS can't read or decode {}; convert to MP4 or M4A first.",
            path.display()
        )));
    }

    // SAFETY: `asset` is a valid AVURLAsset and media types are valid NSStrings.
    #[allow(deprecated)]
    let video_tracks = unsafe { asset.tracksWithMediaType(video_type) };
    #[allow(deprecated)]
    let audio_tracks = unsafe { asset.tracksWithMediaType(audio_type) };
    let has_audio = !audio_tracks.is_empty();

    if video_tracks.is_empty() && !has_audio {
        return Err(MediaError::Message(format!(
            "macOS can't decode any video or audio tracks in {}; convert to MP4 or M4A first.",
            path.display()
        )));
    }

    // SAFETY: `asset` is a valid AVURLAsset.
    let mut duration = cm_time_seconds(unsafe { asset.duration() }).unwrap_or(0.0);

    if let Some(track) = video_tracks.firstObject() {
        // SAFETY: `track` is a valid AVAssetTrack.
        if !unsafe { track.isPlayable() } {
            return Err(MediaError::Message(format!(
                "macOS can't decode the video codec in {}; convert to MP4 (H.264/HEVC) first.",
                path.display()
            )));
        }
        let (width, height) = upright_track_size(&track);
        // SAFETY: `track` is a valid AVAssetTrack.
        let nominal_fps = unsafe { track.nominalFrameRate() } as f64;
        let fps = if nominal_fps.is_finite() && nominal_fps > 0.0 {
            nominal_fps
        } else {
            0.0
        };
        if duration == 0.0 {
            // SAFETY: `track` is a valid AVAssetTrack.
            duration = cm_time_seconds(unsafe { track.timeRange() }.duration).unwrap_or(0.0);
        }
        return Ok(MediaInfo {
            kind: AssetKind::Video,
            duration,
            width,
            height,
            fps,
            has_audio,
        });
    }

    if let Some(track) = audio_tracks.firstObject() {
        // SAFETY: `track` is a valid AVAssetTrack.
        if !unsafe { track.isPlayable() } {
            return Err(MediaError::Message(format!(
                "macOS can't decode the audio codec in {}; convert to M4A or WAV first.",
                path.display()
            )));
        }
        if duration == 0.0 {
            // SAFETY: `track` is a valid AVAssetTrack.
            duration = cm_time_seconds(unsafe { track.timeRange() }.duration).unwrap_or(0.0);
        }
    }

    Ok(MediaInfo {
        kind: AssetKind::Audio,
        duration,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
    })
}

fn upright_track_size(track: &AVAssetTrack) -> (u32, u32) {
    // SAFETY: `track` is a valid AVAssetTrack.
    let natural = unsafe { track.naturalSize() };
    let transform = unsafe { track.preferredTransform() };
    let rect = CGRectApplyAffineTransform(
        CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: natural,
        },
        transform,
    );
    let w = rect.size.width.abs().round().max(0.0) as u32;
    let h = rect.size.height.abs().round().max(0.0) as u32;
    (w, h)
}

/// *Blocking.* One image per time (seconds), each at most `max_height` tall. Calls `on_image`
/// as each is ready, in order. Stops early if it returns false.
pub fn thumbnails(
    path: &Path,
    times: &[f64],
    max_height: u32,
    on_image: &mut dyn FnMut(usize, ThumbImage) -> bool,
) -> Result<()> {
    thumbnails_within(path, times, max_height, 0.5, on_image)
}

/// *Blocking.* [`thumbnails`] that may be off by at most `slack` seconds: less is slower.
pub fn thumbnails_within(
    path: &Path,
    times: &[f64],
    max_height: u32,
    slack: f64,
    on_image: &mut dyn FnMut(usize, ThumbImage) -> bool,
) -> Result<()> {
    if times.is_empty() {
        return Ok(());
    }
    if max_height == 0 {
        return Err(MediaError::Message("max_height must be greater than 0".into()));
    }
    if !path.is_file() {
        return Err(MediaError::Message(format!("File not found: {}", path.display())));
    }

    if crate::drawn::is_drawn(path) {
        return crate::drawn::thumbnails(path, times, max_height, on_image);
    }

    // Still image: decode once upright scaled so height <= max_height, reuse for each requested time.
    if let Some(src) = open_image_source(path)
        && let Some((uw, uh)) = upright_image_dimensions(&src)
        && uw > 0
        && uh > 0
    {
        let scale = if uh > max_height {
            max_height as f64 / uh as f64
        } else {
            1.0
        };
        let target_max_side = ((uw.max(uh) as f64) * scale).round().max(1.0) as u32;
        let thumb = load_image_from_source(&src, uw, uh, target_max_side)?;
        for i in 0..times.len() {
            if !on_image(i, thumb.clone()) {
                break;
            }
        }
        return Ok(());
    }

    autoreleasepool(|_| thumbnails_av(path, times, max_height, slack, on_image))
}

fn thumbnails_av(
    path: &Path,
    times: &[f64],
    max_height: u32,
    slack: f64,
    on_image: &mut dyn FnMut(usize, ThumbImage) -> bool,
) -> Result<()> {
    let asset = open_av_asset(path)?;
    // SAFETY: `AVMediaTypeVideo` is a valid static key when non-None.
    let video_type = unsafe { AVMediaTypeVideo }
        .ok_or_else(|| MediaError::Message("AVMediaTypeVideo unavailable".into()))?;
    // SAFETY: `asset` is a valid AVURLAsset.
    #[allow(deprecated)]
    let video_tracks = unsafe { asset.tracksWithMediaType(video_type) };
    let track = video_tracks
        .firstObject()
        .ok_or_else(|| MediaError::Message(format!("No video track in {}", path.display())))?;

    let (uw, uh) = upright_track_size(&track);
    if uw == 0 || uh == 0 {
        return Err(MediaError::Message(format!(
            "Invalid video dimensions in {}",
            path.display()
        )));
    }
    let duration = cm_time_seconds(unsafe { asset.duration() }).unwrap_or(0.0);

    // SAFETY: `asset` is a valid AVURLAsset (subclass of AVAsset).
    let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset) };
    // SAFETY: `generator` is a valid AVAssetImageGenerator.
    unsafe {
        generator.setAppliesPreferredTrackTransform(true);
        let max_h = max_height.min(uh) as f64;
        let max_w = ((uw as f64) * (max_h / uh as f64)).round().max(1.0);
        generator.setMaximumSize(CGSize {
            width: max_w,
            height: max_h,
        });
        let tol = CMTime::with_seconds(slack.clamp(0.0, 10.0), 600);
        generator.setRequestedTimeToleranceBefore(tol);
        generator.setRequestedTimeToleranceAfter(tol);
    }

    let mut made = 0usize;
    let mut first_err: Option<MediaError> = None;
    for (i, &t) in times.iter().enumerate() {
        if !t.is_finite() {
            first_err.get_or_insert_with(|| {
                MediaError::Message(format!(
                    "Invalid thumbnail time {t} for {}",
                    path.display()
                ))
            });
            continue;
        }
        let clamped = if duration > 0.0 {
            t.clamp(0.0, (duration - 0.001).max(0.0))
        } else {
            t.max(0.0)
        };
        let result = autoreleasepool(|_| -> Result<bool> {
            // SAFETY: `clamped` is finite and non-negative.
            let cm = unsafe { CMTime::with_seconds(clamped, 600) };
            // SAFETY: `generator` is valid; passing null for `actual_time` is permitted.
            #[allow(deprecated)]
            let cg_img = unsafe { generator.copyCGImageAtTime_actualTime_error(cm, ptr::null_mut()) }
                .map_err(|err| {
                    MediaError::Message(format!(
                        "Failed to extract thumbnail at {clamped:.3}s from {}: {}",
                        path.display(),
                        err.localizedDescription()
                    ))
                })?;
            let thumb = cgimage_to_rgba8(&cg_img)?;
            Ok(on_image(i, thumb))
        });
        match result {
            Ok(keep_going) => {
                made += 1;
                if !keep_going {
                    return Ok(());
                }
            }
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }

    if made == 0
        && let Some(err) = first_err
    {
        return Err(err);
    }

    Ok(())
}

/// *Blocking.* A still image file, downscaled so its longer side is at most `max_side`.
pub fn load_image(path: &Path, max_side: u32) -> Result<ThumbImage> {
    if !path.is_file() {
        return Err(MediaError::Message(format!("File not found: {}", path.display())));
    }
    if crate::drawn::is_drawn(path) {
        return crate::drawn::still(path, max_side);
    }
    let src = open_image_source(path)
        .ok_or_else(|| MediaError::Message(format!("Not a readable image: {}", path.display())))?;
    let (uw, uh) = upright_image_dimensions(&src)
        .ok_or_else(|| MediaError::Message(format!("Could not read dimensions of {}", path.display())))?;
    if uw == 0 || uh == 0 {
        return Err(MediaError::Message(format!("Image has zero size: {}", path.display())));
    }
    let longer = uw.max(uh);
    let target = if max_side == 0 {
        longer
    } else {
        max_side.min(longer)
    };
    load_image_from_source(&src, uw, uh, target)
}

/// *Blocking.* A still image file upright, in its own colours, its longer side at most `max_side`.
pub(crate) fn upright_image(path: &Path, max_side: u32) -> Option<CFRetained<CGImage>> {
    let src = open_image_source(path)?;
    let (w, h) = upright_image_dimensions(&src)?;
    decoded(&src, max_side.min(w.max(h))).ok()
}

fn load_image_from_source(
    src: &CGImageSource,
    uw: u32,
    uh: u32,
    max_pixel_size: u32,
) -> Result<ThumbImage> {
    cgimage_to_rgba8(&*decoded(src, max_pixel_size.min(uw.max(uh)))?)
}

fn decoded(src: &CGImageSource, max_side: u32) -> Result<CFRetained<CGImage>> {
    let max_num = CFNumber::new_i32(max_side.clamp(1, i32::MAX as u32) as i32);
    // SAFETY: CFBoolean static constants are always valid.
    let cf_true: &CFBoolean = unsafe { objc2_core_foundation::kCFBooleanTrue }
        .ok_or_else(|| MediaError::Message("kCFBooleanTrue unavailable".into()))?;
    // SAFETY: ImageIO option keys are valid static CFStrings.
    let keys: [&CFString; 3] = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let values: [&CFType; 3] = [cf_true.as_ref(), cf_true.as_ref(), max_num.as_ref()];
    let opts = CFDictionary::from_slices(&keys, &values);

    // SAFETY: `src` is a valid CGImageSource and `opts` holds valid ImageIO thumbnail options.
    unsafe { src.thumbnail_at_index(0, Some(opts.as_opaque())) }
        .ok_or_else(|| MediaError::Message("Failed to decode image thumbnail".into()))
}

fn cgimage_to_rgba8(image: &CGImage) -> Result<ThumbImage> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0 || height == 0 {
        return Err(MediaError::Message("Decoded image has zero dimensions".into()));
    }
    let bytes_per_row = width
        .checked_mul(4)
        .ok_or_else(|| MediaError::Message("Image row size overflow".into()))?;
    let total = bytes_per_row
        .checked_mul(height)
        .ok_or_else(|| MediaError::Message("Image buffer size overflow".into()))?;
    let mut rgba = vec![0u8; total];

    // SAFETY: `kCGColorSpaceSRGB` is a valid static color space name.
    let color_space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
        .or_else(CGColorSpace::new_device_rgb)
        .ok_or_else(|| MediaError::Message("Failed to create sRGB color space".into()))?;

    // Default byte order with PremultipliedLast writes [R, G, B, A] bytes in memory.
    let bitmap_info = CGImageAlphaInfo::PremultipliedLast.0;

    // SAFETY: `rgba` is a valid mutable allocation of `bytes_per_row * height` bytes, and `ctx`
    // is dropped before `rgba` is returned or moved.
    let ctx = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            bytes_per_row,
            Some(&color_space),
            bitmap_info,
        )
    }
    .ok_or_else(|| MediaError::Message("Failed to create RGBA8 bitmap context".into()))?;

    let rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: width as f64,
            height: height as f64,
        },
    };
    CGContext::draw_image(Some(&ctx), rect, Some(image));
    drop(ctx);

    Ok(ThumbImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// *Blocking.* Peak level 0..=1 of each `1 / per_second` slice of the first audio track, mono mix.
/// Empty when there's no audio.
pub fn waveform(path: &Path, per_second: u32) -> Result<Vec<f32>> {
    waveform_with_cancel(path, per_second, &CancelToken::default())
}

pub(crate) fn waveform_with_cancel(
    path: &Path,
    per_second: u32,
    cancel: &CancelToken,
) -> Result<Vec<f32>> {
    if per_second == 0 {
        return Err(MediaError::Message("per_second must be greater than 0".into()));
    }
    if !path.is_file() {
        return Err(MediaError::Message(format!("File not found: {}", path.display())));
    }
    if open_image_source(path).is_some() {
        return Ok(Vec::new());
    }

    autoreleasepool(|_| waveform_av(path, per_second, cancel))
}

pub(crate) struct PcmAudioReader {
    pub reader: objc2::rc::Retained<AVAssetReader>,
    pub output: objc2::rc::Retained<AVAssetReaderTrackOutput>,
}

pub(crate) fn create_pcm_audio_reader(
    path: &Path,
    sample_rate: u32,
    channels: u32,
    time_range: Option<(f64, f64)>,
) -> Result<Option<PcmAudioReader>> {
    let asset = open_av_asset(path)?;
    // SAFETY: `AVMediaTypeAudio` is a valid static key when non-None.
    let audio_type = unsafe { AVMediaTypeAudio }
        .ok_or_else(|| MediaError::Message("AVMediaTypeAudio unavailable".into()))?;
    // SAFETY: `asset` is a valid AVURLAsset.
    #[allow(deprecated)]
    let audio_tracks = unsafe { asset.tracksWithMediaType(audio_type) };
    let Some(track) = audio_tracks.firstObject() else {
        return Ok(None);
    };

    // SAFETY: `asset` is a valid AVURLAsset.
    let reader = unsafe { AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &asset) }
        .map_err(|err| {
            MediaError::Message(format!(
                "Failed to open audio reader for {}: {}",
                path.display(),
                err.localizedDescription()
            ))
        })?;

    if let Some((start, end)) = time_range {
        let dur = (end - start).max(0.0);
        // SAFETY: `start` and `dur` are finite non-negative seconds.
        let range = unsafe {
            CMTimeRange {
                start: CMTime::with_seconds(start.max(0.0), 600),
                duration: CMTime::with_seconds(dur, 600),
            }
        };
        // SAFETY: `reader` has not started reading yet.
        unsafe { reader.setTimeRange(range) };
    }

    // SAFETY: Audio setting key statics are valid when non-None.
    let (k_fmt, k_sr, k_ch, k_bits, k_be, k_flt, k_ni) = unsafe {
        (
            AVFormatIDKey.ok_or_else(|| MediaError::Message("AVFormatIDKey unavailable".into()))?,
            AVSampleRateKey.ok_or_else(|| MediaError::Message("AVSampleRateKey unavailable".into()))?,
            AVNumberOfChannelsKey.ok_or_else(|| MediaError::Message("AVNumberOfChannelsKey unavailable".into()))?,
            AVLinearPCMBitDepthKey.ok_or_else(|| MediaError::Message("AVLinearPCMBitDepthKey unavailable".into()))?,
            AVLinearPCMIsBigEndianKey.ok_or_else(|| MediaError::Message("AVLinearPCMIsBigEndianKey unavailable".into()))?,
            AVLinearPCMIsFloatKey.ok_or_else(|| MediaError::Message("AVLinearPCMIsFloatKey unavailable".into()))?,
            AVLinearPCMIsNonInterleaved.ok_or_else(|| MediaError::Message("AVLinearPCMIsNonInterleaved unavailable".into()))?,
        )
    };

    let v_fmt = NSNumber::numberWithUnsignedInt(K_AUDIO_FORMAT_LINEAR_PCM);
    let v_sr = NSNumber::numberWithDouble(sample_rate as f64);
    let v_ch = NSNumber::numberWithUnsignedInt(channels);
    let v_bits = NSNumber::numberWithUnsignedInt(16);
    let v_false = NSNumber::numberWithBool(false);

    let keys: [&NSString; 7] = [k_fmt, k_sr, k_ch, k_bits, k_be, k_flt, k_ni];
    let vals: [&AnyObject; 7] = [
        v_fmt.as_ref(),
        v_sr.as_ref(),
        v_ch.as_ref(),
        v_bits.as_ref(),
        v_false.as_ref(),
        v_false.as_ref(),
        v_false.as_ref(),
    ];
    let settings = NSDictionary::from_slices(&keys, &vals);

    // SAFETY: `track` is a valid audio AVAssetTrack and `settings` is a valid Linear PCM dict.
    let output = unsafe {
        AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
            &track,
            Some(&settings),
        )
    };
    // SAFETY: `output` is a valid AVAssetReaderTrackOutput.
    unsafe { output.setAlwaysCopiesSampleData(false) };

    let base_output: &AVAssetReaderOutput = &output;
    // SAFETY: `reader` has not started reading yet.
    if !unsafe { reader.canAddOutput(base_output) } {
        return Err(MediaError::Message(format!(
            "Cannot read audio track from {}",
            path.display()
        )));
    }
    // SAFETY: Just checked `canAddOutput`.
    unsafe { reader.addOutput(base_output) };

    // SAFETY: `reader` is configured with an output and ready to start.
    if !unsafe { reader.startReading() } {
        let msg = unsafe { reader.error() }
            .map(|e| e.localizedDescription().to_string())
            .unwrap_or_else(|| "unknown AVAssetReader error".into());
        return Err(MediaError::Message(format!(
            "Failed to start reading audio from {}: {msg}",
            path.display()
        )));
    }

    Ok(Some(PcmAudioReader { reader, output }))
}

/// The sound of `from..to` seconds of a file, a piece at a time, with its sample rate.
pub(crate) fn hear(path: &Path, from: f64, to: f64, f: &mut dyn FnMut(u32, &[[f32; 2]])) -> Result<()> {
    const RATE: u32 = 48_000;
    if !path.is_file() {
        return Err(MediaError::Message(format!("File not found: {}", path.display())));
    }
    if open_image_source(path).is_some() || to <= from {
        return Ok(());
    }
    autoreleasepool(|_| {
        let Some(PcmAudioReader { reader, output }) = create_pcm_audio_reader(path, RATE, 2, Some((from, to)))? else {
            return Ok(());
        };
        let mut bytes: Vec<u8> = Vec::new();
        let mut sound: Vec<[f32; 2]> = Vec::new();
        while autoreleasepool(|_| {
            // SAFETY: `output` belongs to the started `reader`.
            let Some(piece) = (unsafe { output.copyNextSampleBuffer() }) else { return false };
            // SAFETY: `piece` is a valid CMSampleBuffer.
            let Some(block) = (unsafe { piece.data_buffer() }) else { return true };
            // SAFETY: `block` is a valid CMBlockBuffer.
            bytes.resize(unsafe { block.data_length() }, 0);
            let Some(to) = NonNull::new(bytes.as_mut_ptr()) else { return true };
            // SAFETY: `bytes` has room for exactly the bytes asked for.
            if bytes.is_empty() || unsafe { block.copy_data_bytes(0, bytes.len(), to.cast()) } != K_CM_BLOCK_BUFFER_NO_ERR {
                return true;
            }
            let level = |a, b| f32::from(i16::from_le_bytes([a, b])) / 32768.0;
            sound.clear();
            sound.extend(bytes.as_chunks::<4>().0.iter().map(|&[a, b, c, d]| [level(a, b), level(c, d)]));
            f(RATE, &sound);
            true
        }) {}
        // SAFETY: `reader` is valid.
        match unsafe { reader.status() } {
            AVAssetReaderStatus::Failed => Err(MediaError::Message(format!("The sound of {} can't be read.", path.display()))),
            _ => Ok(()),
        }
    })
}

fn waveform_av(path: &Path, per_second: u32, cancel: &CancelToken) -> Result<Vec<f32>> {
    // Low mono rate keeps memory tiny even on hour-long files while preserving slice peaks.
    let sample_rate = if per_second <= 2000 {
        8000u32
    } else {
        per_second.clamp(8000, 48000)
    };

    let Some(PcmAudioReader { reader, output }) =
        create_pcm_audio_reader(path, sample_rate, 1, None)?
    else {
        return Ok(Vec::new());
    };

    let mut peaks: Vec<f32> = Vec::new();
    let mut scratch: Vec<u8> = Vec::new();
    let mut sample_index: u64 = 0;

    loop {
        if cancel.is_cancelled() {
            // SAFETY: `reader` is valid and currently reading.
            unsafe { reader.cancelReading() };
            return Err(MediaError::Cancelled);
        }

        let got_buffer = autoreleasepool(|_| -> Result<bool> {
            // SAFETY: `output` belongs to the started `reader`.
            let Some(sample_buf) = (unsafe { output.copyNextSampleBuffer() }) else {
                return Ok(false);
            };
            // SAFETY: `sample_buf` is a valid CMSampleBuffer containing PCM bytes.
            let Some(block_buf) = (unsafe { sample_buf.data_buffer() }) else {
                return Ok(true);
            };
            // SAFETY: `block_buf` is a valid CMBlockBuffer.
            let len = unsafe { block_buf.data_length() };
            if len < 2 {
                return Ok(true);
            }
            if scratch.len() < len {
                scratch.resize(len, 0);
            }
            // SAFETY: `scratch` has at least `len` initialized writable bytes.
            let status = unsafe {
                block_buf.copy_data_bytes(
                    0,
                    len,
                    NonNull::new(scratch.as_mut_ptr())
                        .ok_or_else(|| MediaError::Message("Null scratch buffer".into()))?
                        .cast(),
                )
            };
            if status != K_CM_BLOCK_BUFFER_NO_ERR {
                return Err(MediaError::Message(format!(
                    "Failed to copy PCM sample bytes from {} (OSStatus {status})",
                    path.display()
                )));
            }

            let usable = len - (len % 2);
            for chunk in scratch[..usable].as_chunks::<2>().0 {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]);
                let amp = (f32::from(s) / 32768.0).abs().min(1.0);
                let idx =
                    ((sample_index as u128 * u128::from(per_second)) / u128::from(sample_rate))
                        as usize;
                if idx >= peaks.len() {
                    peaks.resize(idx + 1, 0.0);
                }
                if amp > peaks[idx] {
                    peaks[idx] = amp;
                }
                sample_index += 1;
            }
            Ok(true)
        })?;

        if !got_buffer {
            break;
        }
    }

    // SAFETY: `reader` is valid.
    if unsafe { reader.status() } == AVAssetReaderStatus::Failed {
        let msg = unsafe { reader.error() }
            .map(|e| e.localizedDescription().to_string())
            .unwrap_or_else(|| "unknown AVAssetReader failure".into());
        return Err(MediaError::Message(format!(
            "Failed decoding audio waveform for {}: {msg}",
            path.display()
        )));
    }

    Ok(peaks)
}

/// Every frame of the first `seconds` in turn, squeezed into a square of `side` pixels.
pub(crate) fn small_frames(path: &Path, side: u32, seconds: f64, on_frame: &mut dyn FnMut(f64, ThumbImage)) -> Result<()> {
    autoreleasepool(|_| read_small_frames(path, side, seconds, on_frame))
}

fn read_small_frames(path: &Path, side: u32, seconds: f64, on_frame: &mut dyn FnMut(f64, ThumbImage)) -> Result<()> {
    let fail = |what: &str| MediaError::Message(format!("{what}: {}", path.display()));
    let asset = open_av_asset(path)?;
    // SAFETY: the media type is a valid static when present, and `asset` is a live AVURLAsset.
    #[allow(deprecated)]
    let track = unsafe { AVMediaTypeVideo.and_then(|kind| asset.tracksWithMediaType(kind).firstObject()) }
        .ok_or_else(|| fail("No video in"))?;
    // SAFETY: `asset` is a live AVURLAsset.
    let reader = unsafe { AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &asset) }
        .map_err(|e| fail(&e.localizedDescription().to_string()))?;

    let (format, side) = (NSNumber::new_u32(kCVPixelFormatType_32BGRA), NSNumber::new_u32(side));
    // SAFETY: Core Video's keys are immutable CFStrings, toll-free bridged to NSString.
    let keys = unsafe {
        [kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelBufferHeightKey]
            .map(|key| &*(key as *const CFString as *const NSString))
    };
    let values: [&AnyObject; 3] = [&format, &side, &side];
    let settings = NSDictionary::from_slices(&keys, &values);
    // SAFETY: `track` belongs to `asset`, the settings ask for a format every decoder can give,
    // and the reader is only configured before it starts.
    let output = unsafe {
        reader.setTimeRange(CMTimeRange {
            start: CMTime::with_seconds(0.0, 600),
            duration: CMTime::with_seconds(seconds, 600),
        });
        let output =
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
        output.setAlwaysCopiesSampleData(false);
        let base: &AVAssetReaderOutput = &output;
        if !reader.canAddOutput(base) {
            return Err(fail("Can't read"));
        }
        reader.addOutput(base);
        if !reader.startReading() {
            return Err(fail("Can't read"));
        }
        output
    };

    loop {
        let more = autoreleasepool(|_| -> Result<bool> {
            // SAFETY: `output` belongs to the started reader; the sample is only used in here.
            let Some(sample) = (unsafe { output.copyNextSampleBuffer() }) else { return Ok(false) };
            // SAFETY: `sample` is a live sample buffer; one without an image gives None.
            let (Some(buffer), time) = (unsafe { (sample.image_buffer(), sample.presentation_time_stamp()) }) else {
                return Ok(true);
            };
            // SAFETY: `time` is a plain value.
            let time = unsafe { time.seconds() };
            on_frame(time, pixel_buffer_to_thumb(&buffer)?);
            Ok(true)
        })?;
        if !more {
            break;
        }
    }
    // SAFETY: `reader` is live.
    if unsafe { reader.status() } == AVAssetReaderStatus::Failed {
        return Err(fail("Couldn't read all of"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_skips_bad_time_and_continues() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/talk.mp4");
        if !sample.is_file() {
            return;
        }
        let mut seen = Vec::new();
        thumbnails(&sample, &[f64::NAN, 1.0, f64::INFINITY, 2.0], 90, &mut |idx, img| {
            assert!(img.height > 0 && img.height <= 90);
            seen.push(idx);
            true
        })
        .expect("should skip invalid times and keep decoding later ones");
        assert_eq!(seen, vec![1, 3]);

        // All invalid times still report an error.
        assert!(thumbnails(&sample, &[f64::NAN, f64::INFINITY], 90, &mut |_, _| true).is_err());
    }
}
