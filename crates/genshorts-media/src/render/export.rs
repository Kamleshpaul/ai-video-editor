//! Exporting `.mp4` via `AVAssetReader` -> `AVAssetWriter` (VideoToolbox H.264 High / HEVC + AAC),
//! plus single-frame rendering (`render_frame`, `render_png`).
use crate::render::ci_util::{
    TempFolder, image_from_cg_image, rec709_color_space, render_ci_to_thumb,
    shared_ci_context, srgb_ci_context, srgb_color_space, thumb_to_png,
};
use crate::render::composition::{
    SharedCompositorState, build_composition, cm_time,
};
use crate::common::{default_bitrate, find_missing_media, output_dimensions_from_max_side, output_dimensions_from_short_side};
use crate::loudness::Limiter;
use crate::{CancelToken, ExportCodec, ExportSettings};
use crate::{MediaError, Result, ThumbImage};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetImageGenerator, AVAssetReader, AVAssetReaderAudioMixOutput, AVAssetReaderStatus,
    AVAssetReaderVideoCompositionOutput, AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus,
    AVAudioTimePitchAlgorithmSpectral, AVFileTypeMPEG4, AVMediaTypeAudio, AVMediaTypeVideo,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoCompressionPropertiesKey,
    AVVideoExpectedSourceFrameRateKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalDurationKey,
    AVVideoProfileLevelH264HighAutoLevel, AVVideoProfileLevelKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey, AVVideoWidthKey,
    AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::{CFString, CGPoint, CGRect, CGSize};
use objc2_core_media::{CMBlockBuffer, CMSampleBuffer, CMTime};
use objc2_core_video::{
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use genshorts_core::{Frame, Project};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::Duration;

/// *Blocking.* Writes an `.mp4` (AAC 48 kHz stereo 192 kbps, Rec.709, fast-start). Writes to a
/// temporary sibling and renames on success; a failed or cancelled export leaves nothing behind.
pub fn export(
    project: &Arc<Project>,
    out: &Path,
    settings: &ExportSettings,
    progress: &dyn Fn(f32),
    cancel: &CancelToken,
) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    if let Some(msg) = find_missing_media(project) {
        return Err(MediaError::Message(msg));
    }
    let dur_frames = project.duration();
    if dur_frames <= 0 {
        return Err(MediaError::Message("cannot export an empty project (duration is 0)".into()));
    }

    let (out_w, out_h) = output_dimensions_from_short_side(
        project.canvas.width,
        project.canvas.height,
        settings.short_side.max(64),
    );
    let export_fps = settings.fps.max(1);
    let total_sec = dur_frames as f64 / project.canvas.fps.max(1) as f64;
    let expected_frames = (total_sec * export_fps as f64).round().max(1.0) as i64;

    // Make sure parent directory exists.
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| MediaError::Message(format!("create output dir: {e}")))?;
    }

    // Build a project copy adjusted to the requested export fps ONLY for frame timing if different.
    let export_project = if export_fps != project.canvas.fps {
        let mut p = (**project).clone();
        let ratio = export_fps as f64 / project.canvas.fps.max(1) as f64;
        p.canvas.fps = export_fps;
        for track in &mut p.tracks {
            for clip in &mut track.clips {
                clip.start = (clip.start as f64 * ratio).round() as i64;
                clip.duration = ((clip.duration as f64 * ratio).round() as i64).max(1);
                clip.fade_in = (clip.fade_in as f64 * ratio).round() as i64;
                clip.fade_out = (clip.fade_out as f64 * ratio).round() as i64;
                if let Some(ref mut tr) = clip.transition {
                    tr.frames = (tr.frames as f64 * ratio).round() as i64;
                }
            }
        }
        Arc::new(p)
    } else {
        project.clone()
    };

    // In a temporary folder next to the result, so the finished file only needs a new name.
    let file_stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("export");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let folder = out.with_file_name(format!(".{file_stem}.{pid}.{nanos}.tmp"));
    let folder = TempFolder::new(folder).map_err(|e| MediaError::Message(format!("{}: {e}", out.display())))?;
    let tmp_path = folder.0.join("video.mp4");

    let state = SharedCompositorState::new(export_project.clone(), out_w, out_h);
    let built = build_composition(&export_project, &state, out_w, out_h)?;

    let tmp_str = tmp_path
        .to_str()
        .ok_or_else(|| MediaError::Message("output path is not valid UTF-8".into()))?;
    let out_url = NSURL::fileURLWithPath(&NSString::from_str(tmp_str));
    let bitrate = settings
        .bitrate
        .unwrap_or_else(|| default_bitrate(out_w, out_h, export_fps, settings.codec));

    progress(0.0);

    // SAFETY: Configuring AVAssetReader, AVAssetWriter, video/audio inputs, and pump loops.
    unsafe {
        let video_media = AVMediaTypeVideo
            .ok_or_else(|| MediaError::Message("AVMediaTypeVideo unavailable".into()))?;
        let audio_media = AVMediaTypeAudio
            .ok_or_else(|| MediaError::Message("AVMediaTypeAudio unavailable".into()))?;

        // Reader setup.
        let reader = AVAssetReader::assetReaderWithAsset_error(&built.composition)
            .map_err(|e| MediaError::Message(format!("AVAssetReader init: {e}")))?;

        let comp_tracks = built.composition.tracksWithMediaType(video_media);
        let fmt = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let empty_dict = NSDictionary::<NSString, AnyObject>::dictionary();
        let yes = NSNumber::new_bool(true);
        let fmt_key = &*(objc2_core_video::kCVPixelBufferPixelFormatTypeKey as *const CFString as *const NSString);
        let io_key = &*(kCVPixelBufferIOSurfacePropertiesKey as *const CFString as *const NSString);
        let mtl_key = &*(kCVPixelBufferMetalCompatibilityKey as *const CFString as *const NSString);
        let pb_attrs = NSDictionary::<NSString, AnyObject>::from_slices(
            &[fmt_key, io_key, mtl_key],
            &[&fmt, &empty_dict, &yes],
        );

        let comp_tracks_ref: &objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack> =
            &*(Retained::as_ptr(&comp_tracks)
                as *const objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack>);
        let video_out = AVAssetReaderVideoCompositionOutput::assetReaderVideoCompositionOutputWithVideoTracks_videoSettings(
            comp_tracks_ref,
            Some(&pb_attrs),
        );
        video_out.setVideoComposition(Some(&built.video_composition));
        video_out.setAlwaysCopiesSampleData(false);
        if !reader.canAddOutput(&video_out) {
            return Err(MediaError::Message("cannot add video output to AVAssetReader".into()));
        }
        reader.addOutput(&video_out);

        // Optional audio mix output (linear PCM float/int16 48 kHz stereo for clean AAC encoding).
        let audio_out = if built.has_audio {
            let a_tracks = built.composition.tracksWithMediaType(audio_media);
            if a_tracks.count() > 0 {
                let pcm_settings = pcm_audio_settings();
                let a_tracks_ref: &objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack> =
                    &*(Retained::as_ptr(&a_tracks)
                        as *const objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack>);
                let ao = AVAssetReaderAudioMixOutput::assetReaderAudioMixOutputWithAudioTracks_audioSettings(
                    a_tracks_ref,
                    Some(&pcm_settings),
                );
                if let Some(ref mix) = built.audio_mix {
                    ao.setAudioMix(Some(mix));
                }
                if let Some(alg) = AVAudioTimePitchAlgorithmSpectral {
                    ao.setAudioTimePitchAlgorithm(alg);
                }
                ao.setAlwaysCopiesSampleData(false);
                if reader.canAddOutput(&ao) {
                    reader.addOutput(&ao);
                    Some(ao)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Writer setup.
        let mp4_type = AVFileTypeMPEG4
            .ok_or_else(|| MediaError::Message("AVFileTypeMPEG4 unavailable".into()))?;
        let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&out_url, mp4_type)
            .map_err(|e| MediaError::Message(format!("AVAssetWriter init: {e}")))?;
        writer.setShouldOptimizeForNetworkUse(true);

        let video_settings = build_video_output_settings(out_w, out_h, export_fps, bitrate, settings.codec)?;
        let video_in = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
            video_media,
            Some(&video_settings),
        );
        video_in.setExpectsMediaDataInRealTime(false);
        if !writer.canAddInput(&video_in) {
            return Err(MediaError::Message("cannot add video input to AVAssetWriter".into()));
        }
        writer.addInput(&video_in);

        let audio_in = if audio_out.is_some() {
            let aac_settings = aac_audio_settings();
            let ai = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                audio_media,
                Some(&aac_settings),
            );
            ai.setExpectsMediaDataInRealTime(false);
            if writer.canAddInput(&ai) {
                writer.addInput(&ai);
                Some(ai)
            } else {
                None
            }
        } else {
            None
        };

        if !reader.startReading() {
            let msg = reader
                .error()
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "AVAssetReader failed to start".into());
            return Err(MediaError::Message(msg));
        }
        if !writer.startWriting() {
            reader.cancelReading();
            let msg = writer
                .error()
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "AVAssetWriter failed to start".into());
            return Err(MediaError::Message(msg));
        }
        writer.startSessionAtSourceTime(CMTime::new(0, export_fps as i32));

        // Pump video & audio sequentially/interleaved on the calling thread with tight autoreleasepools.
        let mut limiter = Limiter::new(48_000);
        let mut video_done = false;
        let mut audio_done = audio_in.is_none() || audio_out.is_none();
        let mut frames_written: i64 = 0;

        while !video_done || !audio_done {
            if cancel.is_cancelled() {
                reader.cancelReading();
                writer.cancelWriting();
                return Err(MediaError::Cancelled);
            }

            let mut did_work = false;

            if !video_done && video_in.isReadyForMoreMediaData() {
                did_work = true;
                autoreleasepool(|_| {
                    if let Some(sb) = video_out.copyNextSampleBuffer() {
                        let ok = append_sample_buffer(&video_in, &sb);
                        if !ok {
                            video_done = true;
                        } else {
                            frames_written += 1;
                            let p = (frames_written as f32 / expected_frames as f32).clamp(0.0, 0.99);
                            progress(p);
                        }
                    } else {
                        video_in.markAsFinished();
                        video_done = true;
                    }
                });
            }

            if !audio_done
                && let (Some(ai), Some(ao)) = (audio_in.as_ref(), audio_out.as_ref())
                && ai.isReadyForMoreMediaData()
            {
                did_work = true;
                autoreleasepool(|_| {
                    if let Some(sb) = ao.copyNextSampleBuffer() {
                        limit(&sb, &mut limiter);
                        let ok = append_sample_buffer(ai, &sb);
                        if !ok {
                            audio_done = true;
                        }
                    } else {
                        ai.markAsFinished();
                        audio_done = true;
                    }
                });
            }

            if reader.status() == AVAssetReaderStatus::Failed {
                let msg = reader
                    .error()
                    .map(|e| e.localizedDescription().to_string())
                    .unwrap_or_else(|| "reader failed during export".into());
                writer.cancelWriting();
                return Err(MediaError::Message(msg));
            }
            if writer.status() == AVAssetWriterStatus::Failed {
                let msg = writer
                    .error()
                    .map(|e| e.localizedDescription().to_string())
                    .unwrap_or_else(|| "writer failed during export".into());
                reader.cancelReading();
                return Err(MediaError::Message(msg));
            }

            if !did_work {
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        if cancel.is_cancelled() {
            reader.cancelReading();
            writer.cancelWriting();
            return Err(MediaError::Cancelled);
        }

        let end_time = cm_time(total_sec);
        writer.endSessionAtSourceTime(end_time);

        let (tx, rx) = std::sync::mpsc::channel();
        let blk = block2::RcBlock::new(move || {
            let _ = tx.send(());
        });
        writer.finishWritingWithCompletionHandler(&blk);
        let _ = rx.recv_timeout(Duration::from_secs(60));

        if writer.status() != AVAssetWriterStatus::Completed {
            let msg = writer
                .error()
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "writer did not complete".into());
            return Err(MediaError::Message(msg));
        }
    }

    // Atomic rename into final path.
    std::fs::rename(&tmp_path, out)
        .map_err(|e| MediaError::Message(format!("rename {} -> {}: {e}", tmp_path.display(), out.display())))?;
    progress(1.0);
    Ok(())
}

unsafe fn append_sample_buffer(input: &AVAssetWriterInput, sb: &CMSampleBuffer) -> bool {
    unsafe { input.appendSampleBuffer(sb) }
}

/// Runs the float stereo samples in `sb` through the limiter, where they are.
fn limit(sb: &CMSampleBuffer, limiter: &mut Limiter) {
    // SAFETY: `sb` is a valid CMSampleBuffer.
    let Some(block) = (unsafe { sb.data_buffer() }) else { return };
    // SAFETY: `block` is a valid CMBlockBuffer.
    let len = unsafe { block.data_length() };
    let mut bytes = vec![0u8; len / 8 * 8];
    let Some(at) = NonNull::new(bytes.as_mut_ptr()).filter(|_| !bytes.is_empty()) else { return };
    // SAFETY: `bytes` has room for what is asked for, which the block has.
    if unsafe { block.copy_data_bytes(0, bytes.len(), at.cast()) } != 0 {
        return;
    }
    for s in bytes.as_chunks_mut::<8>().0 {
        let [a, b, c, d, e, f, g, h] = *s;
        let [l, r] = limiter.next([f32::from_le_bytes([a, b, c, d]), f32::from_le_bytes([e, f, g, h])]).map(f32::to_le_bytes);
        s[..4].copy_from_slice(&l);
        s[4..].copy_from_slice(&r);
    }
    // SAFETY: Writes back the same number of bytes, to a buffer the reader made for us alone.
    unsafe { CMBlockBuffer::replace_data_bytes(at.cast(), &block, 0, bytes.len()) };
}

fn build_video_output_settings(
    w: u32,
    h: u32,
    fps: u32,
    bitrate: u32,
    codec: ExportCodec,
) -> Result<Retained<NSDictionary<NSString, AnyObject>>> {
    // SAFETY: Using AVVideo* static string constants and NSNumber values.
    unsafe {
        let codec_type = match codec {
            ExportCodec::H264 => AVVideoCodecTypeH264,
            ExportCodec::Hevc => AVVideoCodecTypeHEVC,
        }
        .ok_or_else(|| MediaError::Message("requested video codec unavailable".into()))?;

        let w_num = NSNumber::new_u32(w);
        let h_num = NSNumber::new_u32(h);
        let br_num = NSNumber::new_u32(bitrate);
        let fps_num = NSNumber::new_u32(fps);
        let gop_sec = NSNumber::new_f64(2.0);

        let comp_props = match codec {
            ExportCodec::H264 => {
                let prof = AVVideoProfileLevelH264HighAutoLevel
                    .ok_or_else(|| MediaError::Message("H264 profile unavailable".into()))?;
                let prof_k = AVVideoProfileLevelKey
                    .ok_or_else(|| MediaError::Message("AVVideoProfileLevelKey unavailable".into()))?;
                let br_k = AVVideoAverageBitRateKey
                    .ok_or_else(|| MediaError::Message("AVVideoAverageBitRateKey unavailable".into()))?;
                let fps_k = AVVideoExpectedSourceFrameRateKey
                    .ok_or_else(|| MediaError::Message("AVVideoExpectedSourceFrameRateKey unavailable".into()))?;
                let gop_k = AVVideoMaxKeyFrameIntervalDurationKey
                    .ok_or_else(|| MediaError::Message("AVVideoMaxKeyFrameIntervalDurationKey unavailable".into()))?;
                NSDictionary::<NSString, AnyObject>::from_slices(
                    &[br_k, fps_k, gop_k, prof_k],
                    &[&br_num, &fps_num, &gop_sec, prof],
                )
            }
            ExportCodec::Hevc => {
                let br_k = AVVideoAverageBitRateKey
                    .ok_or_else(|| MediaError::Message("AVVideoAverageBitRateKey unavailable".into()))?;
                let fps_k = AVVideoExpectedSourceFrameRateKey
                    .ok_or_else(|| MediaError::Message("AVVideoExpectedSourceFrameRateKey unavailable".into()))?;
                let gop_k = AVVideoMaxKeyFrameIntervalDurationKey
                    .ok_or_else(|| MediaError::Message("AVVideoMaxKeyFrameIntervalDurationKey unavailable".into()))?;
                NSDictionary::<NSString, AnyObject>::from_slices(
                    &[br_k, fps_k, gop_k],
                    &[&br_num, &fps_num, &gop_sec],
                )
            }
        };

        let primaries = AVVideoColorPrimaries_ITU_R_709_2
            .ok_or_else(|| MediaError::Message("Rec.709 primaries constant unavailable".into()))?;
        let transfer = AVVideoTransferFunction_ITU_R_709_2
            .ok_or_else(|| MediaError::Message("Rec.709 transfer constant unavailable".into()))?;
        let matrix = AVVideoYCbCrMatrix_ITU_R_709_2
            .ok_or_else(|| MediaError::Message("Rec.709 matrix constant unavailable".into()))?;
        let cp_k = AVVideoColorPrimariesKey
            .ok_or_else(|| MediaError::Message("AVVideoColorPrimariesKey unavailable".into()))?;
        let tf_k = AVVideoTransferFunctionKey
            .ok_or_else(|| MediaError::Message("AVVideoTransferFunctionKey unavailable".into()))?;
        let mx_k = AVVideoYCbCrMatrixKey
            .ok_or_else(|| MediaError::Message("AVVideoYCbCrMatrixKey unavailable".into()))?;
        let color_props = NSDictionary::<NSString, AnyObject>::from_slices(
            &[cp_k, tf_k, mx_k],
            &[primaries, transfer, matrix],
        );

        let color_props_key = objc2_av_foundation::AVVideoColorPropertiesKey
            .ok_or_else(|| MediaError::Message("AVVideoColorPropertiesKey unavailable".into()))?;
        let comp_k = AVVideoCompressionPropertiesKey
            .ok_or_else(|| MediaError::Message("AVVideoCompressionPropertiesKey unavailable".into()))?;
        let codec_k = AVVideoCodecKey
            .ok_or_else(|| MediaError::Message("AVVideoCodecKey unavailable".into()))?;
        let w_k = AVVideoWidthKey
            .ok_or_else(|| MediaError::Message("AVVideoWidthKey unavailable".into()))?;
        let h_k = AVVideoHeightKey
            .ok_or_else(|| MediaError::Message("AVVideoHeightKey unavailable".into()))?;
        Ok(NSDictionary::<NSString, AnyObject>::from_slices(
            &[codec_k, w_k, h_k, comp_k, color_props_key],
            &[codec_type, &w_num, &h_num, &comp_props, &color_props],
        ))
    }
}

fn pcm_audio_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    // Interleaved 32-bit float, 48 kHz, stereo: louder than full scale is kept for the limiter.
    let fmt_key = NSString::from_str("AVFormatIDKey");
    let rate_key = NSString::from_str("AVSampleRateKey");
    let ch_key = NSString::from_str("AVNumberOfChannelsKey");
    let depth_key = NSString::from_str("AVLinearPCMBitDepthKey");
    let float_key = NSString::from_str("AVLinearPCMIsFloatKey");
    let big_key = NSString::from_str("AVLinearPCMIsBigEndianKey");
    let non_inter_key = NSString::from_str("AVLinearPCMIsNonInterleaved");

    let k_lpcm = NSNumber::new_u32(0x6c70636d); // 'lpcm'
    let rate = NSNumber::new_f64(48_000.0);
    let ch = NSNumber::new_u32(2);
    let depth = NSNumber::new_u32(32);
    let yes = NSNumber::new_bool(true);
    let no = NSNumber::new_bool(false);

    NSDictionary::from_slices(
        &[&*fmt_key, &*rate_key, &*ch_key, &*depth_key, &*float_key, &*big_key, &*non_inter_key],
        &[&*k_lpcm, &*rate, &*ch, &*depth, &*yes, &*no, &*no],
    )
}

fn aac_audio_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    // MPEG-4 AAC, 48 kHz, stereo, 192 kbps.
    let fmt_key = NSString::from_str("AVFormatIDKey");
    let rate_key = NSString::from_str("AVSampleRateKey");
    let ch_key = NSString::from_str("AVNumberOfChannelsKey");
    let br_key = NSString::from_str("AVEncoderBitRateKey");

    let k_aac = NSNumber::new_u32(0x61616320); // 'aac '
    let rate = NSNumber::new_f64(48_000.0);
    let ch = NSNumber::new_u32(2);
    let br = NSNumber::new_u32(192_000);

    NSDictionary::from_slices(
        &[&*fmt_key, &*rate_key, &*ch_key, &*br_key],
        &[&*k_aac, &*rate, &*ch, &*br],
    )
}

/// *Blocking.* One composited frame, longest side at most `max_side`.
#[allow(deprecated)]
pub fn render_frame(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<ThumbImage> {
    let (out_w, out_h) = output_dimensions_from_max_side(
        project.canvas.width,
        project.canvas.height,
        max_side.max(2),
    );
    let dur = project.duration();
    if dur <= 0 {
        // Render background + any frame-0 visuals via direct compositor.
        return autoreleasepool(|_| {
            let mut tc = crate::render::text::TextRasterCache::default();
            let mut ic = crate::render::ci_util::StillImageCache::default();
            let ci = crate::render::compositor::draw_frame(
                project,
                0,
                out_w,
                out_h,
                &|_, _| None,
                &mut tc,
                &mut ic,
            );
            render_ci_to_thumb(
                srgb_ci_context(),
                &ci,
                out_w as usize,
                out_h as usize,
                srgb_color_space(),
            )
        });
    }

    let clamped = frame.clamp(0, dur - 1);
    let fps = project.canvas.fps.max(1);
    let state = SharedCompositorState::new(project.clone(), out_w, out_h);
    let built = build_composition(project, &state, out_w, out_h)?;

    autoreleasepool(|_| unsafe {
        let img_gen = AVAssetImageGenerator::assetImageGeneratorWithAsset(&built.composition);
        img_gen.setVideoComposition(Some(&built.video_composition));
        img_gen.setAppliesPreferredTrackTransform(true);
        img_gen.setRequestedTimeToleranceBefore(CMTime::new(0, 600));
        img_gen.setRequestedTimeToleranceAfter(CMTime::new(0, 600));
        let t = CMTime::new(clamped, fps as i32);
        let cg = img_gen
            .copyCGImageAtTime_actualTime_error(t, std::ptr::null_mut())
            .map_err(|e| MediaError::Message(format!("render_frame({clamped}): {e}")))?;
        let ci = image_from_cg_image(&cg);
        render_ci_to_thumb(
            shared_ci_context(),
            &ci,
            out_w as usize,
            out_h as usize,
            rec709_color_space(),
        )
    })
}

/// *Blocking.* [`render_frame`] as PNG bytes.
pub fn render_png(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<Vec<u8>> {
    let img = render_frame(project, frame, max_side)?;
    thumb_to_png(&img)
}

#[allow(dead_code)]
fn _unused_rect() -> CGRect {
    CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0))
}
