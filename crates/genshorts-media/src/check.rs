//! Media checks that need real pixels and sound: long black pictures that aren't fades,
//! overall loudness far from -14 LUFS, and sound so loud that the export's limiter squashes it.
use crate::loudness::{Limiter, Meter, ducked};
use crate::{CancelToken, MediaError, Result, ThumbImage, engine, render_frame};
use genshorts_core::{
    AssetKind, ClipContent, Finding, FindingKind, FindingSeverity, Frame, Project, TrackKind,
    TransitionKind, curve_at, format_time, speech_curve,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Settings for [`check_media`].
#[derive(Clone)]
pub struct MediaCheckOptions {
    /// Stop sampling politely after this many seconds of wall time.
    pub max_seconds: f64,
    /// Stop early with [`MediaError::Cancelled`] when set.
    pub cancel: CancelToken,
}

impl Default for MediaCheckOptions {
    fn default() -> Self {
        Self {
            max_seconds: 15.0,
            cancel: CancelToken::default(),
        }
    }
}

/// How far over full scale, in dB, the mix may go before holding it back is heard. Exports never
/// clip: a limiter keeps them under -1.5 dB, and levelled speech often goes a little over.
const SQUASHED_DB: f64 = 6.0;

/// Checks that returned early (time limit or unreadable files) are still valid findings.
#[derive(Clone, Debug, Default)]
pub struct MediaCheckReport {
    pub findings: Vec<Finding>,
    /// As exported, after the limiter.
    pub lufs: Option<f64>,
    /// As exported, after the limiter.
    pub true_peak_db: Option<f64>,
    pub timed_out: bool,
    pub frames_checked: usize,
}

/// *Blocking.* Inspects rendered frames and mixed audio for problems that pure timeline checks
/// cannot see. Always checks `opts.cancel` and respects `opts.max_seconds`.
pub fn check_media(project: &Arc<Project>, opts: &MediaCheckOptions) -> Result<MediaCheckReport> {
    let mut report = MediaCheckReport::default();
    let total_frames = project.duration();
    if total_frames <= 0 {
        return Ok(report);
    }
    let budget = Duration::from_secs_f64(opts.max_seconds.max(0.5));
    let deadline = Instant::now() + budget;

    check_black_frames(project, total_frames, deadline, &opts.cancel, &mut report)?;
    if Instant::now() >= deadline {
        report.timed_out = true;
        return Ok(report);
    }
    check_audio_levels(project, total_frames, deadline, &opts.cancel, &mut report)?;

    report.findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.time.total_cmp(&b.time))
    });
    Ok(report)
}

/// True when a frame is essentially pure black (mean luma < 6 and 99th-percentile luma < 16).
pub fn is_black_frame(img: &ThumbImage) -> bool {
    let pixels = (img.width as usize).saturating_mul(img.height as usize);
    if pixels == 0 || img.rgba.len() < pixels * 4 {
        return false;
    }
    let mut hist = [0u32; 256];
    let mut sum = 0u64;
    for px in img.rgba.as_chunks::<4>().0.iter().take(pixels) {
        // Premultiplied sRGB -> BT.709-ish integer luma 0..=255.
        let y = (u32::from(px[0]) * 54 + u32::from(px[1]) * 183 + u32::from(px[2]) * 19) >> 8;
        let y = y.min(255) as usize;
        hist[y] += 1;
        sum += y as u64;
    }
    let mean = sum as f64 / pixels as f64;
    if mean >= 6.0 {
        return false;
    }
    let p99_target = (pixels as f64 * 0.99).ceil() as u64;
    let mut seen = 0u64;
    let mut p99 = 255usize;
    for (val, &count) in hist.iter().enumerate() {
        seen += u64::from(count);
        if seen >= p99_target {
            p99 = val;
            break;
        }
    }
    p99 < 16
}

/// Whether `frame` sits inside a deliberate fade or dip-to-black / flash transition.
fn inside_fade(project: &Project, frame: Frame) -> bool {
    for track in &project.tracks {
        if track.hidden || !matches!(track.kind, TrackKind::Video | TrackKind::Text) {
            continue;
        }
        for (i, clip) in track.clips.iter().enumerate() {
            if !clip.contains(frame) {
                continue;
            }
            if clip.fade_in > 0 && frame < clip.start + clip.fade_in {
                return true;
            }
            if clip.fade_out > 0 && frame >= clip.end() - clip.fade_out {
                return true;
            }
            let prev = i.checked_sub(1).and_then(|idx| track.clips.get(idx));
            if let Some(tr) = clip.transition
                && matches!(tr.kind, TransitionKind::DipToBlack | TransitionKind::Flash)
                && let Some((before, after)) = clip.transition_reach(prev)
                && frame >= clip.start - before
                && frame < clip.start + after
            {
                return true;
            }
            if let Some(next) = track.clips.get(i + 1)
                && let Some(tr) = next.transition
                && matches!(tr.kind, TransitionKind::DipToBlack | TransitionKind::Flash)
                && let Some((before, after)) = next.transition_reach(Some(clip))
                && frame >= next.start - before
                && frame < next.start + after
            {
                return true;
            }
        }
    }
    false
}

fn check_black_frames(
    project: &Arc<Project>,
    total_frames: Frame,
    deadline: Instant,
    cancel: &CancelToken,
    report: &mut MediaCheckReport,
) -> Result<()> {
    let total_s = project.seconds(total_frames);
    // Too short to contain a "long" black stretch.
    if total_s < 1.2 {
        return Ok(());
    }
    let start_s = 0.25_f64.min(total_s * 0.1);
    let end_s = (total_s - 0.25).max(start_s);
    if end_s <= start_s {
        return Ok(());
    }

    let span = end_s - start_s;
    let count = ((span / 0.5).ceil() as usize + 1).clamp(3, 32);
    let step = span / (count - 1) as f64;

    let mut run_start: Option<f64> = None;
    let mut run_end = 0.0_f64;

    let mut flush_run = |start: f64, end: f64| {
        let length = end - start + step * 0.5;
        if end > start && length >= 0.8 {
            report.findings.push(Finding {
                kind: FindingKind::BlackFrame,
                severity: FindingSeverity::MustFix,
                time: start,
                clip: None,
                message: format!("Black picture for {length:.1} s at {}.", format_time(start)),
            });
        }
    };

    for i in 0..count {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        if Instant::now() >= deadline {
            report.timed_out = true;
            break;
        }
        let t = start_s + step * i as f64;
        let frame = project.frames(t).clamp(0, (total_frames - 1).max(0));
        if inside_fade(project, frame) {
            if let Some(s) = run_start.take() {
                flush_run(s, run_end);
            }
            continue;
        }
        let Ok(img) = render_frame(project, frame, 96) else {
            // Unreadable frame/asset shouldn't pretend to be black.
            if let Some(s) = run_start.take() {
                flush_run(s, run_end);
            }
            continue;
        };
        report.frames_checked += 1;
        if is_black_frame(&img) {
            if run_start.is_none() {
                run_start = Some(t);
            }
            run_end = t;
        } else if let Some(s) = run_start.take() {
            flush_run(s, run_end);
        }
    }
    if let Some(s) = run_start.take() {
        flush_run(s, run_end);
    }
    Ok(())
}

struct ActiveAudio<'a> {
    path: &'a Path,
    start: Frame,
    end: Frame,
    source_in: f64,
    speed: f64,
    gain: f32,
    duck: f32,
    fade_in: Frame,
    fade_out: Frame,
}

fn active_audio_clips<'a>(project: &'a Project, total_frames: Frame) -> Vec<ActiveAudio<'a>> {
    let mut out = Vec::new();
    for track in &project.tracks {
        if track.muted || !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
            continue;
        }
        let track_gain = if track.kind == TrackKind::Audio {
            project.style.music_volume
        } else {
            1.0
        };
        for clip in &track.clips {
            if clip.duration <= 0 || clip.volume <= 0.0 || clip.start >= total_frames {
                continue;
            }
            let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                continue;
            };
            let Some(asset) = project.asset(asset_id) else {
                continue;
            };
            if !asset.has_audio || asset.kind == AssetKind::Image || !asset.path.is_file() {
                continue;
            }
            let gain = clip.volume * track_gain;
            if gain <= 0.0 {
                continue;
            }
            out.push(ActiveAudio {
                path: &asset.path,
                start: clip.start,
                end: clip.end().min(total_frames),
                source_in: *source_in,
                speed: f64::from(*speed).max(0.01),
                gain,
                duck: clip.duck,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
            });
        }
    }
    out
}

fn envelope_for(c: &ActiveAudio<'_>, frame_f: f64) -> f32 {
    let into = frame_f - c.start as f64;
    let left = c.end as f64 - frame_f;
    let mut env = 1.0_f32;
    if c.fade_in > 0 && into < c.fade_in as f64 {
        env = env.min((into / c.fade_in as f64).clamp(0.0, 1.0) as f32);
    }
    if c.fade_out > 0 && left < c.fade_out as f64 {
        env = env.min((left / c.fade_out as f64).clamp(0.0, 1.0) as f32);
    }
    env
}

/// 4x Catmull-Rom cubic interpolation peak estimate between 4 consecutive samples.
fn cubic_peak(p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let mut peak = p1.abs().max(p2.abs());
    for t in [0.25_f32, 0.5_f32, 0.75_f32] {
        let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let c = -0.5 * p0 + 0.5 * p2;
        let d = p1;
        let v = ((a * t + b) * t + c) * t + d;
        peak = peak.max(v.abs());
    }
    peak
}

/// Tracks the highest estimated inter-sample peak across stereo frames.
#[derive(Default)]
pub struct PeakTracker {
    hist: [[f32; 4]; 2],
    count: usize,
    pub max_peak: f32,
    pub max_index: usize,
    seen: usize,
}

impl PeakTracker {
    pub fn push(&mut self, sample: [f32; 2]) {
        let s = sample.map(|v| if v.is_finite() { v } else { 0.0 });
        for (h, &v) in self.hist.iter_mut().zip(&s) {
            *h = [h[1], h[2], h[3], v];
        }
        let sample_peak = s[0].abs().max(s[1].abs());
        if sample_peak > self.max_peak {
            self.max_peak = sample_peak;
            self.max_index = self.seen;
        }
        self.count = (self.count + 1).min(4);
        if self.count == 4 {
            for c in 0..2 {
                let h = self.hist[c];
                // Only run cubic oversampling when near a loud edge to stay fast.
                if h[1].abs().max(h[2].abs()) > 0.5 {
                    let p = cubic_peak(h[0], h[1], h[2], h[3]);
                    if p > self.max_peak {
                        self.max_peak = p;
                        self.max_index = self.seen.saturating_sub(1);
                    }
                }
            }
        }
        self.seen += 1;
    }

    pub fn db(&self) -> Option<f64> {
        (self.max_peak > 1e-6).then(|| 20.0 * f64::from(self.max_peak).log10())
    }
}

fn check_audio_levels(
    project: &Project,
    total_frames: Frame,
    deadline: Instant,
    cancel: &CancelToken,
    report: &mut MediaCheckReport,
) -> Result<()> {
    const MIX_RATE: u32 = 48_000;
    const WINDOW_SECS: f64 = 10.0;
    const MAX_AUDIO_SECS: f64 = 120.0;

    let clips = active_audio_clips(project, total_frames);
    if clips.is_empty() {
        return Ok(());
    }

    let fps = f64::from(project.canvas.fps.max(1));
    let total_s = project.seconds(total_frames).min(MAX_AUDIO_SECS);
    let speech = speech_curve(project);
    let mut meter = Meter::default();
    let mut limiter = Limiter::new(MIX_RATE);
    let mut before = PeakTracker::default();
    let mut peaks = PeakTracker::default();
    let mut mix: Vec<[f32; 2]> = Vec::new();
    let mut window_start = 0.0_f64;

    while window_start < total_s {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        if Instant::now() >= deadline {
            report.timed_out = true;
            break;
        }
        let window_end = (window_start + WINDOW_SECS).min(total_s);
        let len = ((window_end - window_start) * f64::from(MIX_RATE)).round() as usize;
        if len == 0 {
            break;
        }
        mix.clear();
        mix.resize(len, [0.0; 2]);
        let win_f0 = window_start * fps;
        let win_f1 = window_end * fps;

        for c in &clips {
            if (c.end as f64) <= win_f0 || (c.start as f64) >= win_f1 {
                continue;
            }
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            if Instant::now() >= deadline {
                report.timed_out = true;
                return Ok(());
            }
            let overlap_s0 = window_start.max(c.start as f64 / fps);
            let overlap_s1 = window_end.min(c.end as f64 / fps);
            if overlap_s1 <= overlap_s0 {
                continue;
            }
            let src_from = c.source_in + (overlap_s0 - c.start as f64 / fps) * c.speed;
            let src_to = c.source_in + (overlap_s1 - c.start as f64 / fps) * c.speed;
            if src_to <= src_from {
                continue;
            }
            let mut write_pos = ((overlap_s0 - window_start) * f64::from(MIX_RATE)).round() as usize;
            let end_pos = ((overlap_s1 - window_start) * f64::from(MIX_RATE)).round().min(len as f64) as usize;
            let mut frac = 0.0_f64;
            let mut prev = [0.0_f32; 2];
            let _ = engine::hear(c.path, src_from, src_to, &mut |src_rate, samples| {
                let step = f64::from(src_rate.max(1)) * c.speed / f64::from(MIX_RATE);
                let mut cur_duck = 1.0_f32;
                while write_pos < end_pos {
                    let idx = frac.floor() as usize;
                    if idx >= samples.len() {
                        frac -= samples.len() as f64;
                        if let Some(&last) = samples.last() {
                            prev = last;
                        }
                        break;
                    }
                    let t = (frac - idx as f64) as f32;
                    let a = if idx == 0 { prev } else { samples[idx - 1] };
                    let b = samples[idx];
                    let frame_f = (window_start + write_pos as f64 / f64::from(MIX_RATE)) * fps;
                    if c.duck > 0.0 && write_pos.is_multiple_of(128) {
                        let sec = window_start + write_pos as f64 / f64::from(MIX_RATE);
                        cur_duck = ducked(c.duck, curve_at(&speech, sec));
                    }
                    let gain = c.gain * cur_duck * envelope_for(c, frame_f);
                    let dst = &mut mix[write_pos];
                    dst[0] += (a[0] + (b[0] - a[0]) * t) * gain;
                    dst[1] += (a[1] + (b[1] - a[1]) * t) * gain;
                    write_pos += 1;
                    frac += step;
                }
            });
        }

        for s in &mut mix {
            before.push(*s);
            *s = limiter.next(*s);
            peaks.push(*s);
        }
        meter.hear(MIX_RATE, &mix);
        window_start = window_end;
    }

    report.lufs = meter.lufs();
    report.true_peak_db = peaks.db();

    if let Some(lufs) = report.lufs
        && (lufs + 14.0).abs() > 3.5
    {
        let direction = if lufs < -14.0 { "quiet" } else { "loud" };
        report.findings.push(Finding {
            kind: FindingKind::Loudness,
            severity: FindingSeverity::WorthALook,
            time: 0.0,
            clip: None,
            message: format!("Sound is {lufs:.1} LUFS, quite {direction} for phones (aim for -14)."),
        });
    }

    if let Some(db) = before.db()
        && db > SQUASHED_DB
    {
        let at = before.max_index as f64 / f64::from(MIX_RATE);
        report.findings.push(Finding {
            kind: FindingKind::TruePeak,
            severity: FindingSeverity::WorthALook,
            time: at,
            clip: None,
            message: format!(
                "Sound is {db:.0} dB over the limit at {}, so it will be squashed. Turn it down there.",
                format_time(at)
            ),
        });
    }

    Ok(())
}
