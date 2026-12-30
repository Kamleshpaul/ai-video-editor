//! `PreviewPlayer`: realtime AVPlayer playback with IOSurface-backed BGRA output,
//! coalesced exact seeks, debounced composition rebuilds, and zero-busy-wait pausing.
use crate::common::output_dimensions_from_max_side;
use crate::render::ci_util::{iosurface_bgra_attributes, tag_pixel_buffer_rec709};
use crate::render::composition::{
    AudioMixSignature, BuiltComposition, SharedCompositorState, TimingSignature, build_composition,
    cm_time,
};
use crate::render::{PlayerFrame, SharedPixelBuffer};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::{
    AVAssetImageGenerator, AVAudioTimePitchAlgorithmSpectral, AVPlayer, AVPlayerItem,
    AVPlayerItemStatus, AVPlayerItemVideoOutput,
};
use objc2_core_media::CMTime;
use objc2_foundation::NSString;
use ai_video_core::{Frame, Project};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct SendPlayer(Option<Retained<AVPlayer>>);
// SAFETY: Accessed strictly from our single dedicated serial dispatch queue.
unsafe impl Send for SendPlayer {}

struct SendVideoOutput(Option<Retained<AVPlayerItemVideoOutput>>);
// SAFETY: Accessed strictly from our single dedicated serial dispatch queue.
unsafe impl Send for SendVideoOutput {}

struct SendPlayerItem(Option<Retained<AVPlayerItem>>);
// SAFETY: Accessed strictly from our single dedicated serial dispatch queue.
unsafe impl Send for SendPlayerItem {}

struct QueueHolder(DispatchRetained<DispatchQueue>);
// SAFETY: DispatchQueue is thread-safe by design.
unsafe impl Send for QueueHolder {}
// SAFETY: Same as above.
unsafe impl Sync for QueueHolder {}

struct WakeState {
    playing: bool,
    pending_pull: bool,
    shutdown: bool,
}

struct FallbackClock {
    active: bool,
    start_instant: Instant,
    start_frame: Frame,
    /// Where AVPlayer's clock stood when the picture went ahead.
    stalled_at: f64,
    reader: Option<SendAssetReader>,
    video_out: Option<SendVideoReaderOut>,
}

struct SendAssetReader(Retained<objc2_av_foundation::AVAssetReader>);
// SAFETY: Owned and used strictly by the single polling thread while active.
unsafe impl Send for SendAssetReader {}

struct SendVideoReaderOut(Retained<objc2_av_foundation::AVAssetReaderVideoCompositionOutput>);
// SAFETY: Owned and used strictly by the single polling thread while active.
unsafe impl Send for SendVideoReaderOut {}

struct PlayerInner {
    queue: QueueHolder,
    on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>,
    state: Arc<SharedCompositorState>,

    // Atomic state read from any thread without blocking.
    playing: AtomicBool,
    position: AtomicI64,
    duration_frames: AtomicI64,
    fps: AtomicU32,
    max_side: AtomicU32,
    seek_gen: AtomicU64,
    rebuild_gen: AtomicU64,
    seek_in_flight: AtomicBool,
    pending_seek: AtomicI64,
    /// The rebuild last done; behind `rebuild_gen` while one is due.
    built_gen: AtomicU64,
    /// A still is to be drawn, of the project and the frame as they are when its turn comes.
    still_due: AtomicBool,

    last_error: Mutex<Option<String>>,
    timing_sig: Mutex<Option<TimingSignature>>,
    audio_sig: Mutex<Option<AudioMixSignature>>,

    // Owned and mutated exclusively on `self.queue`.
    player: Mutex<SendPlayer>,
    item: Mutex<SendPlayerItem>,
    output: Mutex<SendVideoOutput>,
    built: Mutex<Option<BuiltComposition>>,

    wake_mu: Mutex<WakeState>,
    wake_cv: Condvar,
    last_delivered_frame: AtomicI64,
    last_delivered_item_time: Mutex<f64>,
    avp_stall_since: Mutex<Option<(f64, Instant)>>,
    fallback: Mutex<FallbackClock>,
    /// Playing again from the end: the clock still reads "finished" until the seek to 0 lands.
    rewinding: AtomicBool,
    clock_failed: AtomicBool,
    /// AVPlayer is kept quiet while the picture runs ahead of it, until the two are together.
    muted: AtomicBool,
}

/// How long AVPlayer's clock may stand still before the picture goes ahead without it. Starting the
/// audio device can take seconds (Bluetooth) or never happen; the sound joins once it's there.
const STALL_LIMIT: Duration = Duration::from_millis(300);
/// How long the picture runs alone before we say the sound isn't coming.
const SOUND_LIMIT: Duration = Duration::from_secs(4);
const NO_SOUND: &str = "Your Mac's audio output isn't responding, so the preview has no sound. Exports are not affected.";

impl PlayerInner {
    fn set_error(&self, err: Option<String>) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = err;
        }
    }

    fn wake_poller(&self) {
        if let Ok(mut w) = self.wake_mu.lock() {
            w.pending_pull = true;
            self.wake_cv.notify_all();
        }
    }

    fn set_playing_wake(&self, playing: bool) {
        self.playing.store(playing, Ordering::SeqCst);
        if let Ok(mut w) = self.wake_mu.lock() {
            w.playing = playing;
            w.pending_pull = true;
            self.wake_cv.notify_all();
        }
    }

    fn current_out_size(&self, project: &Project) -> (u32, u32) {
        output_dimensions_from_max_side(
            project.canvas.width,
            project.canvas.height,
            self.max_side.load(Ordering::Relaxed),
        )
    }

    fn rebuild_on_queue(self: &Arc<Self>, project: Arc<Project>, build_gen: u64) {
        // Skip superseded rebuilds.
        if self.rebuild_gen.load(Ordering::SeqCst) != build_gen {
            return;
        }
        self.built_gen.store(build_gen, Ordering::SeqCst);
        self.state.let_go();
        autoreleasepool(|_| {
            self.stop_fallback();
            let (out_w, out_h) = self.current_out_size(&project);
            let dur = project.duration();
            let fps = project.canvas.fps.max(1);
            self.duration_frames.store(dur, Ordering::SeqCst);
            self.fps.store(fps, Ordering::SeqCst);
            self.state.clear_edge_cache();
            self.state.set_project(project.clone());

            let built = match build_composition(&project, &self.state, out_w, out_h) {
                Ok(b) => b,
                Err(e) => {
                    self.set_error(Some(e.to_string()));
                    return;
                }
            };

            let target_frame = self.position.load(Ordering::SeqCst).clamp(0, dur.saturating_sub(1).max(0));
            let was_playing = self.playing.load(Ordering::SeqCst);

            let attrs = iosurface_bgra_attributes();
            // SAFETY: Creating AVPlayerItem, AVPlayerItemVideoOutput, and AVPlayer on serial queue.
            // AVFoundation allows non-main-thread use of AVPlayer when serialized on one queue.
            let (new_item, new_output) = unsafe {
                let mtm = objc2::MainThreadMarker::new_unchecked();
                let item = AVPlayerItem::playerItemWithAsset(&built.composition, mtm);
                item.setVideoComposition(Some(&built.video_composition));
                if let Some(ref mix) = built.audio_mix {
                    item.setAudioMix(Some(mix));
                }
                if let Some(alg) = AVAudioTimePitchAlgorithmSpectral {
                    item.setAudioTimePitchAlgorithm(alg);
                }
                let out = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
                    AVPlayerItemVideoOutput::alloc(),
                    Some(&attrs),
                );
                out.setSuppressesPlayerRendering(true);
                item.addOutput(&out);
                (item, out)
            };

            let mut player_guard = self.player.lock().unwrap_or_else(|e| e.into_inner());
            let mut item_guard = self.item.lock().unwrap_or_else(|e| e.into_inner());
            let mut out_guard = self.output.lock().unwrap_or_else(|e| e.into_inner());
            let mut built_guard = self.built.lock().unwrap_or_else(|e| e.into_inner());

            // Detach old output cleanly before releasing old item.
            if let (Some(old_item), Some(old_out)) = (item_guard.0.as_ref(), out_guard.0.as_ref()) {
                unsafe { old_item.removeOutput(old_out) };
            }

            let player = if let Some(ref p) = player_guard.0 {
                unsafe { p.replaceCurrentItemWithPlayerItem(Some(&new_item)) };
                p.clone()
            } else {
                let p = unsafe {
                    let mtm = objc2::MainThreadMarker::new_unchecked();
                    AVPlayer::playerWithPlayerItem(Some(&new_item), mtm)
                };
                unsafe {
                    p.setActionAtItemEnd(objc2_av_foundation::AVPlayerActionAtItemEnd::Pause);
                    p.setAutomaticallyWaitsToMinimizeStalling(false);
                }
                player_guard.0 = Some(p.clone());
                p
            };

            item_guard.0 = Some(new_item.clone());
            out_guard.0 = Some(new_output);
            *built_guard = Some(built);

            drop(built_guard);
            drop(out_guard);
            drop(item_guard);
            drop(player_guard);

            self.set_error(None);
            self.last_delivered_frame.store(-1, Ordering::SeqCst);

            // Restore exact playhead position & play state.
            let target_time = cm_time(target_frame as f64 / fps as f64);
            let inner_cb = self.clone();
            let blk = block2::RcBlock::new(move |finished: objc2::runtime::Bool| {
                if finished.as_bool() {
                    if was_playing && inner_cb.playing.load(Ordering::SeqCst) {
                        inner_cb.queue.0.exec_async({
                            let ic = inner_cb.clone();
                            move || {
                                if ic.playing.load(Ordering::SeqCst)
                                    && let Ok(pg) = ic.player.lock()
                                    && let Some(ref p) = pg.0
                                {
                                    unsafe { p.play() };
                                }
                            }
                        });
                    }
                    inner_cb.wake_poller();
                }
            });
            unsafe {
                let zero = CMTime::new(0, 600);
                player.seekToTime_toleranceBefore_toleranceAfter_completionHandler(
                    target_time,
                    zero,
                    zero,
                    &blk,
                );
            }

            // Deliver initial frame immediately when paused so UI updates right away.
            if !was_playing {
                self.render_exact_frame_fallback(target_frame);
            }
            self.wake_poller();
        });
    }

    /// Draws the frame being looked at, once however often it is asked for meanwhile: a slider
    /// moves faster than pictures can be drawn, and only where it is now is worth showing.
    fn ask_for_still(self: &Arc<Self>) {
        if self.still_due.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(self);
        self.queue.0.exec_async(move || {
            inner.still_due.store(false, Ordering::SeqCst);
            // A rebuild draws it when it's done, and a seek when it lands.
            let rebuilding = inner.built_gen.load(Ordering::SeqCst) != inner.rebuild_gen.load(Ordering::SeqCst);
            if !rebuilding && !inner.playing.load(Ordering::SeqCst) {
                inner.render_exact_frame_fallback(inner.position.load(Ordering::SeqCst));
            }
        });
    }

    fn execute_coalesced_seek(self: &Arc<Self>) {
        if self.seek_in_flight.swap(true, Ordering::SeqCst) {
            return;
        }
        let target = self.pending_seek.load(Ordering::SeqCst);
        let seek_g = self.seek_gen.load(Ordering::SeqCst);
        let dur = self.duration_frames.load(Ordering::SeqCst);
        let fps = self.fps.load(Ordering::SeqCst).max(1);
        let clamped = target.clamp(0, dur.saturating_sub(1).max(0));
        self.position.store(clamped, Ordering::SeqCst);

        let player_opt = self.player.lock().ok().and_then(|g| g.0.clone());
        let Some(player) = player_opt else {
            self.seek_in_flight.store(false, Ordering::SeqCst);
            return;
        };

        let target_time = cm_time(clamped as f64 / fps as f64);
        let inner = self.clone();
        let blk = block2::RcBlock::new(move |_finished: objc2::runtime::Bool| {
            inner.seek_in_flight.store(false, Ordering::SeqCst);
            // If another seek arrived while this one was in flight, immediately run the latest one!
            if inner.seek_gen.load(Ordering::SeqCst) != seek_g {
                let ic = inner.clone();
                inner.queue.0.exec_async(move || {
                    ic.execute_coalesced_seek();
                });
                return;
            }
            if !inner.playing.load(Ordering::SeqCst) {
                let ic = inner.clone();
                inner.queue.0.exec_async(move || {
                    ic.pull_frame_or_fallback(clamped);
                });
            } else {
                inner.wake_poller();
            }
        });

        // SAFETY: Called strictly on our dedicated serial queue with valid player and CMTime.
        unsafe {
            let zero = CMTime::new(0, 600);
            player.seekToTime_toleranceBefore_toleranceAfter_completionHandler(
                target_time,
                zero,
                zero,
                &blk,
            );
        }
    }

    fn stop_fallback(&self) {
        if let Ok(mut fb) = self.fallback.lock() {
            if let Some(r) = fb.reader.take() {
                unsafe { r.0.cancelReading() };
            }
            fb.video_out = None;
            fb.active = false;
        }
        if let Ok(mut s) = self.avp_stall_since.lock() {
            *s = None;
        }
    }

    fn start_fallback_reader(&self, start_frame: Frame, stalled_at: f64) {
        self.stop_fallback();
        let fps = self.fps.load(Ordering::SeqCst).max(1);
        let dur = self.duration_frames.load(Ordering::SeqCst);
        if dur <= 0 {
            return;
        }
        let clamped = start_frame.clamp(0, dur.saturating_sub(1));
        let (comp, vc) = {
            let bg = self.built.lock().ok();
            let Some(Some(b)) = bg.as_deref() else {
                return;
            };
            (b.composition.clone(), b.video_composition.clone())
        };
        let created = autoreleasepool(|_| unsafe {
            let video_media = objc2_av_foundation::AVMediaTypeVideo?;
            let reader = objc2_av_foundation::AVAssetReader::assetReaderWithAsset_error(&comp).ok()?;
            let start_t = cm_time(clamped as f64 / fps as f64);
            let rem_t = cm_time(((dur - clamped).max(1)) as f64 / fps as f64);
            reader.setTimeRange(objc2_core_media::CMTimeRange::new(start_t, rem_t));
            let tracks = comp.tracksWithMediaType(video_media);
            let tracks_ref: &objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack> =
                &*(Retained::as_ptr(&tracks)
                    as *const objc2_foundation::NSArray<objc2_av_foundation::AVAssetTrack>);
            let attrs = iosurface_bgra_attributes();
            let vout = objc2_av_foundation::AVAssetReaderVideoCompositionOutput::assetReaderVideoCompositionOutputWithVideoTracks_videoSettings(
                tracks_ref,
                Some(&attrs),
            );
            vout.setVideoComposition(Some(&vc));
            vout.setAlwaysCopiesSampleData(false);
            if !reader.canAddOutput(&vout) {
                return None;
            }
            reader.addOutput(&vout);
            if !reader.startReading() {
                return None;
            }
            Some((SendAssetReader(reader), SendVideoReaderOut(vout)))
        });
        if let Some((reader, vout)) = created
            && let Ok(mut fb) = self.fallback.lock()
        {
            fb.active = true;
            fb.start_instant = Instant::now();
            fb.start_frame = clamped;
            fb.stalled_at = stalled_at;
            // What was shown before (the last frame, when replaying) must not hold these back.
            self.last_delivered_frame.store(clamped - 1, Ordering::SeqCst);
            fb.reader = Some(reader);
            fb.video_out = Some(vout);
        }
    }

    fn set_muted(&self, muted: bool) {
        if self.muted.swap(muted, Ordering::SeqCst) != muted
            && let Ok(guard) = self.player.lock()
            && let Some(player) = &guard.0
        {
            // SAFETY: a live player, used on our serial queue or from its own completion handler.
            unsafe { player.setMuted(muted) };
        }
    }

    /// While the picture runs alone: brings AVPlayer to it once its clock moves, or says that the
    /// sound isn't coming. True when AVPlayer is taking over.
    fn join_sound(self: &Arc<Self>) -> bool {
        let (stalled_at, alone_for) = match self.fallback.lock() {
            Ok(fb) if fb.active => (fb.stalled_at, fb.start_instant.elapsed()),
            _ => return false,
        };
        let player = self.player.lock().ok().and_then(|g| g.0.clone());
        let Some(player) = player else { return false };
        // SAFETY: a live player, used on our serial queue.
        let now = unsafe { player.currentTime().seconds() };
        if !now.is_finite() || now <= stalled_at + 0.02 {
            if alone_for > SOUND_LIMIT && !self.clock_failed.swap(true, Ordering::SeqCst) {
                self.set_error(Some(NO_SOUND.into()));
            }
            return false;
        }
        self.stop_fallback();
        self.rewinding.store(true, Ordering::SeqCst);
        let fps = self.fps.load(Ordering::SeqCst).max(1) as f64;
        let target = cm_time(self.position.load(Ordering::SeqCst) as f64 / fps);
        let inner = self.clone();
        let landed = block2::RcBlock::new(move |_| {
            inner.set_muted(false);
            inner.rewinding.store(false, Ordering::SeqCst);
            inner.clock_failed.store(false, Ordering::SeqCst);
            inner.set_error(None);
            inner.wake_poller();
        });
        // SAFETY: a live player and a valid time, on our serial queue.
        unsafe {
            let zero = CMTime::new(0, 600);
            player.seekToTime_toleranceBefore_toleranceAfter_completionHandler(target, zero, zero, &landed);
        }
        true
    }

    fn pull_fallback_frame(&self) {
        autoreleasepool(|_| {
            let dur = self.duration_frames.load(Ordering::SeqCst);
            let fps = self.fps.load(Ordering::SeqCst).max(1) as f64;
            let max_f = dur.saturating_sub(1).max(0);
            let delivered = {
                let fb = match self.fallback.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                if !fb.active {
                    return;
                }
                let elapsed_frames = (fb.start_instant.elapsed().as_secs_f64() * fps).floor() as i64;
                let target_f = (fb.start_frame + elapsed_frames).clamp(0, max_f);
                let last_f = self.last_delivered_frame.load(Ordering::SeqCst);
                let finished = fb.start_frame + elapsed_frames > max_f && last_f >= max_f;
                if !finished && target_f <= last_f && last_f >= fb.start_frame {
                    return;
                }
                let Some(vout) = fb.video_out.as_ref() else {
                    return;
                };
                // Pull forward until sample PTS catches up to `target_f`.
                let mut latest: Option<(SharedPixelBuffer, Frame)> = None;
                let mut hit_eof = finished;
                while !hit_eof {
                    let Some(sb) = (unsafe { vout.0.copyNextSampleBuffer() }) else {
                        hit_eof = true;
                        continue;
                    };
                    let pts = unsafe { objc2_core_media::CMSampleBuffer::presentation_time_stamp(&sb) };
                    let pts_sec = unsafe { pts.seconds() };
                    let f = if pts_sec.is_finite() && pts_sec >= 0.0 {
                        (pts_sec * fps).round() as Frame
                    } else {
                        target_f
                    }
                    .clamp(0, max_f);
                    if let Some(img_buf) = unsafe { objc2_core_media::CMSampleBuffer::image_buffer(&sb) } {
                        let pb_ref: &objc2_core_video::CVPixelBuffer = &img_buf;
                        tag_pixel_buffer_rec709(pb_ref);
                        let cf = unsafe { objc2_core_foundation::CFRetained::retain(std::ptr::NonNull::from(pb_ref)) };
                        latest = Some((SharedPixelBuffer(cf), f));
                    }
                    if f >= target_f {
                        break;
                    }
                }
                (latest, hit_eof, max_f)
            };

            let (latest, hit_eof, max_f) = delivered;
            if let Some((buf, f)) = latest {
                self.position.store(f, Ordering::SeqCst);
                self.last_delivered_frame.store(f, Ordering::SeqCst);
                (self.on_frame)(PlayerFrame { buffer: buf, frame: f });
            }
            if hit_eof {
                self.stop_fallback();
                if let Ok(guard) = self.player.lock()
                    && let Some(player) = &guard.0
                {
                    // SAFETY: a live player, used on our serial queue.
                    unsafe { player.pause() };
                }
                self.position.store(max_f, Ordering::SeqCst);
                self.set_playing_wake(false);
            }
        });
    }

    fn pull_playing_frame(self: &Arc<Self>) {
        if self.rewinding.load(Ordering::SeqCst) {
            return;
        }
        // If AVPlayer stalled without a host audio/UI clock (e.g. headless tests/CI), stream
        // frames from our wall-clocked AVAssetReader using the exact same BuiltComposition.
        let fallback_active = self.fallback.lock().map(|g| g.active).unwrap_or(false);
        if fallback_active {
            if !self.join_sound() {
                self.pull_fallback_frame();
            }
            return;
        }

        autoreleasepool(|_| {
            let (player, item, output) = {
                let p = self.player.lock().ok().and_then(|g| g.0.clone());
                let i = self.item.lock().ok().and_then(|g| g.0.clone());
                let o = self.output.lock().ok().and_then(|g| g.0.clone());
                match (p, i, o) {
                    (Some(p), Some(i), Some(o)) => (p, i, o),
                    _ => return,
                }
            };

            // Surface any item failure cleanly.
            let status = unsafe { item.status() };
            if status == AVPlayerItemStatus::Failed {
                let msg = unsafe { item.error() }
                    .map(|e| e.localizedDescription().to_string())
                    .unwrap_or_else(|| "playback item failed".into());
                self.set_error(Some(msg));
                unsafe { player.pause() };
                self.set_playing_wake(false);
                return;
            }

            let dur = self.duration_frames.load(Ordering::SeqCst);
            let fps = self.fps.load(Ordering::SeqCst).max(1) as f64;
            let cur_time = unsafe { item.currentTime() };
            let cur_sec = unsafe { cur_time.seconds() };

            // Detect AVPlayer clock stall (no main run loop or no CoreAudio HAL route).
            if cur_sec.is_finite() {
                let mut should_fallback = false;
                if let Ok(mut stall) = self.avp_stall_since.lock() {
                    match *stall {
                        Some((prev_sec, since)) if (cur_sec - prev_sec).abs() < 0.002 => {
                            // Known not to be answering: no use waiting for it at every press.
                            if since.elapsed() > STALL_LIMIT || self.clock_failed.load(Ordering::SeqCst) {
                                should_fallback = true;
                            }
                        }
                        _ => {
                            // A small step forward is the clock running; a big or backward one is a seek.
                            let ran = stall.is_some_and(|(prev, _)| cur_sec > prev && cur_sec - prev < 0.5);
                            if ran {
                                self.set_muted(false);
                                if self.clock_failed.swap(false, Ordering::SeqCst) {
                                    self.set_error(None);
                                }
                            }
                            *stall = Some((cur_sec, Instant::now()));
                        }
                    }
                }
                if should_fallback && self.playing.load(Ordering::SeqCst) {
                    let pos = self.position.load(Ordering::SeqCst);
                    self.set_muted(true);
                    self.start_fallback_reader(pos, cur_sec);
                    self.pull_fallback_frame();
                    return;
                }
            }

            if cur_sec.is_finite() && cur_sec >= 0.0 {
                let max_f = dur.saturating_sub(1).max(0);
                let frame = (cur_sec * fps).round() as Frame;
                self.position.store(frame.clamp(0, max_f), Ordering::SeqCst);

                // Auto-stop cleanly at end of project.
                if dur > 0 && (cur_sec >= (dur as f64 / fps) - (0.25 / fps) || unsafe { player.rate() } == 0.0 && frame >= max_f) {
                    // Deliver final frame if needed.
                    if let Some(pb) = unsafe { output.copyPixelBufferForItemTime_itemTimeForDisplay(cur_time, std::ptr::null_mut()) } {
                        tag_pixel_buffer_rec709(&pb);
                        let cf = unsafe { objc2_core_foundation::CFRetained::retain(std::ptr::NonNull::from(&*pb)) };
                        self.last_delivered_frame.store(max_f, Ordering::SeqCst);
                        (self.on_frame)(PlayerFrame { buffer: SharedPixelBuffer(cf), frame: max_f });
                    }
                    unsafe { player.pause() };
                    self.position.store(max_f, Ordering::SeqCst);
                    self.set_playing_wake(false);
                    return;
                }

                // Check for a newly ready pixel buffer from AVPlayerItemVideoOutput.
                let has_new = unsafe { output.hasNewPixelBufferForItemTime(cur_time) };
                let last_f = self.last_delivered_frame.load(Ordering::SeqCst);
                if has_new || frame != last_f {
                    let mut display_time = unsafe { CMTime::new(0, 600) };
                    if let Some(pb) = unsafe {
                        output.copyPixelBufferForItemTime_itemTimeForDisplay(cur_time, &mut display_time)
                    } {
                        tag_pixel_buffer_rec709(&pb);
                        let d_sec = unsafe { display_time.seconds() };
                        let delivered_f = if d_sec.is_finite() && d_sec >= 0.0 {
                            (d_sec * fps).round() as Frame
                        } else {
                            frame
                        }
                        .clamp(0, max_f);

                        let prev_t = self.last_delivered_item_time.lock().map(|g| *g).unwrap_or(-1.0);
                        if has_new && (d_sec - prev_t).abs() > 0.0005 || delivered_f != last_f {
                            if let Ok(mut g) = self.last_delivered_item_time.lock() {
                                *g = d_sec;
                            }
                            self.last_delivered_frame.store(delivered_f, Ordering::SeqCst);
                            let cf = unsafe { objc2_core_foundation::CFRetained::retain(std::ptr::NonNull::from(&*pb)) };
                            (self.on_frame)(PlayerFrame {
                                buffer: SharedPixelBuffer(cf),
                                frame: delivered_f,
                            });
                        }
                    }
                }
            }
        });
    }

    fn pull_frame_or_fallback(&self, target_frame: Frame) {
        autoreleasepool(|_| {
            let output_opt = self.output.lock().ok().and_then(|g| g.0.clone());
            let fps = self.fps.load(Ordering::SeqCst).max(1) as f64;
            let dur = self.duration_frames.load(Ordering::SeqCst);
            let max_f = dur.saturating_sub(1).max(0);
            let f = target_frame.clamp(0, max_f);

            if let Some(output) = output_opt {
                let cm = cm_time(f as f64 / fps);
                if unsafe { output.hasNewPixelBufferForItemTime(cm) }
                    && let Some(pb) = unsafe { output.copyPixelBufferForItemTime_itemTimeForDisplay(cm, std::ptr::null_mut()) }
                {
                    tag_pixel_buffer_rec709(&pb);
                    let cf = unsafe { objc2_core_foundation::CFRetained::retain(std::ptr::NonNull::from(&*pb)) };
                    self.last_delivered_frame.store(f, Ordering::SeqCst);
                    (self.on_frame)(PlayerFrame { buffer: SharedPixelBuffer(cf), frame: f });
                    return;
                }
            }
            self.render_exact_frame_fallback(f);
        });
    }

    /// Renders an exact frame through the shared compositor using `AVAssetImageGenerator`
    /// (used for paused seeks and instant look-only updates when `AVPlayerItemVideoOutput`
    /// hasn't flushed a new buffer yet).
    #[allow(deprecated)]
    fn render_exact_frame_fallback(&self, target_frame: Frame) {
        let project = self.state.current_project();
        let (out_w, out_h) = self.current_out_size(&project);
        let dur = project.duration();
        let fps = project.canvas.fps.max(1);
        let f = target_frame.clamp(0, dur.saturating_sub(1).max(0));

        if let Some(pb) = autoreleasepool(|_| self.state.draw_held(f, out_w, out_h)) {
            self.last_delivered_frame.store(f, Ordering::SeqCst);
            (self.on_frame)(PlayerFrame { buffer: SharedPixelBuffer(pb), frame: f });
            return;
        }
        self.state.hold(f);

        // Reuse the player's already-built composition when available (zero rebuild overhead).
        let (asset, vc) = {
            let bg = self.built.lock().ok();
            if let Some(Some(b)) = bg.as_deref() {
                (b.composition.clone(), b.video_composition.clone())
            } else {
                drop(bg);
                let Ok(b) = build_composition(&project, &self.state, out_w, out_h) else {
                    return;
                };
                (b.composition, b.video_composition)
            }
        };

        let pb = autoreleasepool(|_| unsafe {
            let img_gen = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
            img_gen.setVideoComposition(Some(&vc));
            img_gen.setAppliesPreferredTrackTransform(true);
            img_gen.setRequestedTimeToleranceBefore(CMTime::new(0, 600));
            img_gen.setRequestedTimeToleranceAfter(CMTime::new(0, 600));
            let t = CMTime::new(f, fps as i32);
            let cg = img_gen.copyCGImageAtTime_actualTime_error(t, std::ptr::null_mut()).ok()?;
            let ci = crate::render::ci_util::image_from_cg_image(&cg);
            let pb = crate::render::ci_util::create_bgra_pixel_buffer(out_w as usize, out_h as usize).ok()?;
            let bounds = objc2_core_foundation::CGRect::new(
                objc2_core_foundation::CGPoint::new(0.0, 0.0),
                objc2_core_foundation::CGSize::new(out_w as f64, out_h as f64),
            );
            crate::render::ci_util::render_ci_to_pixel_buffer(
                crate::render::ci_util::shared_ci_context(),
                &ci,
                &pb,
                bounds,
                crate::render::ci_util::rec709_color_space(),
            );
            Some(pb)
        });

        if let Some(pb) = pb {
            self.last_delivered_frame.store(f, Ordering::SeqCst);
            (self.on_frame)(PlayerFrame { buffer: SharedPixelBuffer(pb), frame: f });
        }
    }
}

/// Realtime playback of a project with sound. All methods return at once and may be called from
/// the UI thread; work happens on the player's own threads/queues.
pub struct PreviewPlayer {
    inner: Arc<PlayerInner>,
    poller: Option<JoinHandle<()>>,
}

impl PreviewPlayer {
    /// `on_frame` runs on a background thread for each new composited frame (while playing, after
    /// each seek, and after each project change), at most once per display frame.
    pub fn new(on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>) -> Self {
        let queue = DispatchQueue::new("app.aivideoeditor.preview-player", DispatchQueueAttr::SERIAL);
        let initial = Arc::new(Project::default());
        let state = SharedCompositorState::new(initial, 540, 960);

        let inner = Arc::new(PlayerInner {
            queue: QueueHolder(queue),
            on_frame,
            state,
            playing: AtomicBool::new(false),
            position: AtomicI64::new(0),
            duration_frames: AtomicI64::new(0),
            fps: AtomicU32::new(30),
            max_side: AtomicU32::new(960),
            seek_gen: AtomicU64::new(0),
            rebuild_gen: AtomicU64::new(0),
            seek_in_flight: AtomicBool::new(false),
            pending_seek: AtomicI64::new(0),
            built_gen: AtomicU64::new(0),
            still_due: AtomicBool::new(false),
            last_error: Mutex::new(None),
            timing_sig: Mutex::new(None),
            audio_sig: Mutex::new(None),
            player: Mutex::new(SendPlayer(None)),
            item: Mutex::new(SendPlayerItem(None)),
            output: Mutex::new(SendVideoOutput(None)),
            built: Mutex::new(None),
            wake_mu: Mutex::new(WakeState { playing: false, pending_pull: false, shutdown: false }),
            wake_cv: Condvar::new(),
            last_delivered_frame: AtomicI64::new(-1),
            last_delivered_item_time: Mutex::new(-1.0),
            avp_stall_since: Mutex::new(None),
            rewinding: AtomicBool::new(false),
            clock_failed: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            fallback: Mutex::new(FallbackClock {
                active: false,
                start_instant: Instant::now(),
                start_frame: 0,
                stalled_at: 0.0,
                reader: None,
                video_out: None,
            }),
        });

        let poll_inner = inner.clone();
        let poller = std::thread::Builder::new()
            .name("aivideo-preview-poll".into())
            .spawn(move || {
                let mut next_tick = Instant::now();
                loop {
                    let (is_playing, should_exit) = {
                        let mut guard = match poll_inner.wake_mu.lock() {
                            Ok(g) => g,
                            Err(e) => e.into_inner(),
                        };
                        while !guard.playing && !guard.pending_pull && !guard.shutdown {
                            guard = match poll_inner.wake_cv.wait(guard) {
                                Ok(g) => g,
                                Err(e) => e.into_inner(),
                            };
                        }
                        if guard.shutdown {
                            (false, true)
                        } else {
                            guard.pending_pull = false;
                            (guard.playing, false)
                        }
                    };
                    if should_exit {
                        break;
                    }
                    if !is_playing {
                        // Paused wakeup: nothing to spin on.
                        continue;
                    }

                    let fps = poll_inner.fps.load(Ordering::Relaxed).clamp(1, 120) as f64;
                    // Looked for twice a frame, or one that is a moment late waits for the next look.
                    let step = Duration::from_secs_f64((0.5 / fps.max(30.0)).max(1.0 / 120.0));
                    let ic = poll_inner.clone();
                    poll_inner.queue.0.exec_async(move || {
                        if ic.playing.load(Ordering::SeqCst) {
                            ic.pull_playing_frame();
                        }
                    });

                    next_tick += step;
                    let now = Instant::now();
                    if next_tick > now {
                        let sleep_dur = next_tick - now;
                        if let Ok(guard) = poll_inner.wake_mu.lock() {
                            let _ = poll_inner.wake_cv.wait_timeout(guard, sleep_dur);
                        }
                    } else {
                        next_tick = now;
                    }
                }
            })
            .ok();

        Self { inner, poller }
    }

    /// Shows an edited project, keeping the playhead and play state. Cheap when only looks changed
    /// (text, colour, transform); rebuilds the audio/video composition only when timing did.
    pub fn set_project(&self, project: Arc<Project>) {
        let new_timing = TimingSignature::from_project(&project);
        let new_audio = AudioMixSignature::from_project(&project);

        let same_timing = {
            let g = self.inner.timing_sig.lock().ok();
            g.as_deref() == Some(&Some(new_timing.clone()))
        };

        let audio_changed = {
            let g = self.inner.audio_sig.lock().ok();
            g.as_deref() != Some(&Some(new_audio.clone()))
        };

        if let Ok(mut g) = self.inner.timing_sig.lock() {
            *g = Some(new_timing);
        }
        if let Ok(mut g) = self.inner.audio_sig.lock() {
            *g = Some(new_audio);
        }

        // Always update shared project immediately so look-only edits apply on the very next frame.
        self.inner.state.set_project(project.clone());
        let dur = project.duration();
        let fps = project.canvas.fps.max(1);
        self.inner.duration_frames.store(dur, Ordering::SeqCst);
        self.inner.fps.store(fps, Ordering::SeqCst);
        let cur_pos = self.inner.position.load(Ordering::SeqCst).clamp(0, dur.saturating_sub(1).max(0));
        self.inner.position.store(cur_pos, Ordering::SeqCst);

        if same_timing {
            // Fast path: NO composition rebuild.
            let ic = self.inner.clone();
            let proj_clone = project.clone();
            self.inner.queue.0.exec_async(move || {
                if audio_changed {
                    let mix = ic
                        .built
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|b| b.rebuild_audio_mix(&proj_clone)));
                    if let Ok(ig) = ic.item.lock()
                        && let Some(ref item) = ig.0
                    {
                        unsafe { item.setAudioMix(mix.as_deref().map(|m| m.as_ref())) };
                    }
                }
                if !ic.playing.load(Ordering::SeqCst) {
                    ic.ask_for_still();
                } else {
                    ic.wake_poller();
                }
            });
            return;
        }

        // Timing changed: debounce slightly (~45 ms) so rapid timeline drags only rebuild once.
        let build_gen = self.inner.rebuild_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let is_first = self.inner.player.lock().map(|g| g.0.is_none()).unwrap_or(true);
        let ic = self.inner.clone();
        if is_first {
            // First load happens immediately with zero debounce delay.
            let ic2 = ic.clone();
            ic.queue.0.exec_async(move || {
                ic2.rebuild_on_queue(project, build_gen);
            });
        } else {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(45));
                if ic.rebuild_gen.load(Ordering::SeqCst) != build_gen {
                    return;
                }
                let ic2 = ic.clone();
                ic.queue.0.exec_async(move || {
                    ic2.rebuild_on_queue(project, build_gen);
                });
            });
        }
    }

    /// Longest side of preview frames in pixels (default 960).
    pub fn set_preview_size(&self, max_side: u32) {
        let clamped = max_side.clamp(64, 3840);
        let prev = self.inner.max_side.swap(clamped, Ordering::SeqCst);
        if prev != clamped {
            let proj = self.inner.state.current_project();
            let build_gen = self.inner.rebuild_gen.fetch_add(1, Ordering::SeqCst) + 1;
            let ic = self.inner.clone();
            self.inner.queue.0.exec_async(move || {
                if ic.player.lock().map(|g| g.0.is_some()).unwrap_or(false) {
                    ic.rebuild_on_queue(proj, build_gen);
                }
            });
        }
    }

    pub fn play(&self) {
        let dur = self.inner.duration_frames.load(Ordering::SeqCst);
        let pos = self.inner.position.load(Ordering::SeqCst);
        let restart_from_zero = dur > 0 && pos >= dur.saturating_sub(1);
        self.inner.stop_fallback();
        self.inner.rewinding.store(restart_from_zero, Ordering::SeqCst);
        self.inner.state.let_go();
        self.inner.set_playing_wake(true);

        let ic = self.inner.clone();
        self.inner.queue.0.exec_async(move || {
            let player_opt = ic.player.lock().ok().and_then(|g| g.0.clone());
            if let Some(player) = player_opt {
                if restart_from_zero {
                    ic.position.store(0, Ordering::SeqCst);
                    let zero = unsafe { CMTime::new(0, 600) };
                    let ic2 = ic.clone();
                    let blk = block2::RcBlock::new(move |_| {
                        ic2.rewinding.store(false, Ordering::SeqCst);
                        if ic2.playing.load(Ordering::SeqCst)
                            && let Ok(pg) = ic2.player.lock()
                            && let Some(ref p) = pg.0
                        {
                            unsafe { p.play() };
                        }
                        ic2.wake_poller();
                    });
                    unsafe {
                        player.seekToTime_toleranceBefore_toleranceAfter_completionHandler(
                            zero, zero, zero, &blk,
                        );
                    }
                } else {
                    unsafe { player.play() };
                }
            } else {
                ic.rewinding.store(false, Ordering::SeqCst);
            }
            ic.wake_poller();
        });
    }

    pub fn pause(&self) {
        self.inner.set_playing_wake(false);
        let on_fallback = self.inner.fallback.lock().map(|g| g.active).unwrap_or(false);
        self.inner.stop_fallback();
        if on_fallback {
            // AVPlayer stayed behind; bring it here so playing again resumes from this frame.
            self.seek(self.position());
        }
        let ic = self.inner.clone();
        self.inner.queue.0.exec_async(move || {
            if let Ok(pg) = ic.player.lock()
                && let Some(ref p) = pg.0
            {
                unsafe { p.pause() };
            }
        });
    }

    pub fn is_playing(&self) -> bool {
        self.inner.playing.load(Ordering::SeqCst)
    }

    /// Exact. Rapid calls while scrubbing coalesce to the latest.
    pub fn seek(&self, frame: Frame) {
        let dur = self.inner.duration_frames.load(Ordering::SeqCst);
        let clamped = frame.clamp(0, dur.saturating_sub(1).max(0));
        self.inner.pending_seek.store(clamped, Ordering::SeqCst);
        self.inner.position.store(clamped, Ordering::SeqCst);
        self.inner.seek_gen.fetch_add(1, Ordering::SeqCst);
        self.inner.stop_fallback();

        let ic = self.inner.clone();
        self.inner.queue.0.exec_async(move || {
            ic.execute_coalesced_seek();
        });
    }

    /// Current playhead; clamped to the project. Playback stops by itself at the end.
    pub fn position(&self) -> Frame {
        let dur = self.inner.duration_frames.load(Ordering::SeqCst);
        self.inner.position.load(Ordering::SeqCst).clamp(0, dur.saturating_sub(1).max(0))
    }

    /// Last playback error, for the UI to show.
    pub fn error(&self) -> Option<String> {
        self.inner.last_error.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for PreviewPlayer {
    fn drop(&mut self) {
        self.inner.stop_fallback();
        self.inner.playing.store(false, Ordering::SeqCst);
        if let Ok(mut w) = self.inner.wake_mu.lock() {
            w.playing = false;
            w.shutdown = true;
            self.inner.wake_cv.notify_all();
        }
        if let Some(handle) = self.poller.take() {
            let _ = handle.join();
        }
        let ic = self.inner.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ic_bg = ic.clone();
        ic.queue.0.exec_async(move || {
            autoreleasepool(|_| {
                if let Ok(mut pg) = ic_bg.player.lock()
                    && let Some(p) = pg.0.take()
                {
                    unsafe { p.pause() };
                    unsafe { p.replaceCurrentItemWithPlayerItem(None) };
                }
                if let (Ok(mut ig), Ok(mut og)) = (ic_bg.item.lock(), ic_bg.output.lock()) {
                    if let (Some(i), Some(o)) = (ig.0.as_ref(), og.0.as_ref()) {
                        unsafe { i.removeOutput(o) };
                    }
                    ig.0 = None;
                    og.0 = None;
                }
                if let Ok(mut bg) = ic_bg.built.lock() {
                    *bg = None;
                }
            });
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

// Keep `NSString` imported for future diagnostics; silence unused warning cleanly.
#[allow(dead_code)]
fn _unused(_: &NSString) {}
