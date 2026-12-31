//! Sound: decoding files, changing speed without changing pitch, and mixing a project.
use super::platform;
use crate::common::{find_active_transition, transition_halves};
use crate::loudness::ducked;
use crate::{MediaError, Result};
use genshorts_core::{AssetKind, ClipContent, Project, TrackKind, curve_at, speech_curve};
use std::fs::File;
use std::path::{Path, PathBuf};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::units::{Time, TimeBase};

pub(super) type Stereo = [f32; 2];

/// A file's sound, a piece at a time.
pub(super) trait Pieces {
    fn rate(&self) -> u32;
    fn seconds(&self) -> f64;
    /// Goes to `seconds` or somewhat before.
    fn seek(&mut self, seconds: f64) -> Result<()>;
    /// The next piece and the second it starts at. None at the end.
    fn next(&mut self) -> Option<(f64, Vec<Stereo>)>;
}

struct Decoded {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    base: TimeBase,
    rate: u32,
    seconds: f64,
}

impl Decoded {
    fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let mut hint = Hint::new();
        if let Some(e) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(e);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default()).ok()?;
        let track = format.default_track(TrackType::Audio)?;
        let params = track.codec_params.as_ref()?.audio()?;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).ok()?;
        let rate = params.sample_rate?;
        let base = track.time_base.or_else(|| TimeBase::try_from_recip(rate))?;
        let seconds = track
            .duration
            .and_then(|d| base.calc_duration(d))
            .map(|t| t.as_secs_f64())
            .or_else(|| track.num_frames.map(|n| n as f64 / f64::from(rate)))
            .unwrap_or(0.0);
        let id = track.id;
        Some(Self { format, decoder, track: id, base, rate, seconds })
    }
}

impl Pieces for Decoded {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn seconds(&self) -> f64 {
        self.seconds
    }

    fn seek(&mut self, seconds: f64) -> Result<()> {
        // A little early: AAC and MP3 need a packet or two to settle.
        let time = Time::try_from_secs_f64((seconds - 0.1).max(0.0)).ok_or_else(|| MediaError::Message("bad time".into()))?;
        self.format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track) })
            .map_err(|e| MediaError::Message(format!("The sound can't be searched: {e}")))?;
        self.decoder.reset();
        Ok(())
    }

    fn next(&mut self) -> Option<(f64, Vec<Stereo>)> {
        loop {
            let packet = self.format.next_packet().ok()??;
            if packet.track_id != self.track {
                continue;
            }
            let at = self.base.calc_time_saturating(packet.pts).as_secs_f64();
            match self.decoder.decode(&packet) {
                Ok(sound) => {
                    self.rate = sound.spec().rate();
                    let n = sound.num_planes().max(1);
                    let mut all: Vec<f32> = Vec::new();
                    sound.copy_to_vec_interleaved(&mut all);
                    return Some((at, all.chunks_exact(n).map(to_stereo).collect()));
                }
                Err(Error::DecodeError(_)) => {}
                Err(_) => return None,
            }
        }
    }
}

/// Two channels from any number: the rest go to both, quieter.
pub(super) fn to_stereo(frame: &[f32]) -> Stereo {
    match frame {
        [] => [0.0; 2],
        [one] => [*one; 2],
        [l, r] => [*l, *r],
        [l, r, rest @ ..] => {
            let both = rest.iter().sum::<f32>() * 0.5;
            [l + both, r + both]
        }
    }
}

fn open_pieces(path: &Path) -> Option<Box<dyn Pieces + Send>> {
    match Decoded::open(path) {
        Some(d) => Some(Box::new(d)),
        None => platform::sound(path),
    }
}

/// Reads any stretch of a file's sound, quickest when read in order.
pub(super) struct Reader {
    from: Box<dyn Pieces + Send>,
    /// Decoded samples, the first of which is number `start` of the file.
    kept: Vec<Stereo>,
    start: i64,
    ended: bool,
}

impl Reader {
    pub fn open(path: &Path) -> Option<Self> {
        Some(Self { from: open_pieces(path)?, kept: Vec::new(), start: 0, ended: false })
    }

    pub fn rate(&self) -> f64 {
        f64::from(self.from.rate())
    }

    pub fn seconds(&self) -> f64 {
        self.from.seconds()
    }

    /// Makes samples `from..to` ready for `at`.
    fn reach(&mut self, from: i64, to: i64) {
        let end = self.start + self.kept.len() as i64;
        if from < self.start || from > end + self.rate() as i64 * 2 {
            self.kept.clear();
            self.ended = self.from.seek(from as f64 / self.rate()).is_err() && from > 0;
            self.start = from;
            // The first piece says where it really is.
            if let Some((at, piece)) = self.from.next().filter(|_| !self.ended) {
                self.start = (at * self.rate()).round() as i64;
                self.kept = piece;
            } else {
                self.ended = true;
            }
        }
        while !self.ended && self.start + (self.kept.len() as i64) < to {
            let stale = (from - self.start).clamp(0, self.kept.len() as i64);
            if stale > 48_000 {
                self.kept.drain(..stale as usize);
                self.start += stale;
            }
            match self.from.next() {
                Some((_, piece)) => self.kept.extend(piece),
                None => self.ended = true,
            }
        }
    }

    fn at(&self, i: i64) -> Stereo {
        usize::try_from(i - self.start).ok().and_then(|i| self.kept.get(i)).copied().unwrap_or([0.0; 2])
    }

    /// Fills `out` from second `from` on, at `rate` samples a second.
    pub fn read(&mut self, from: f64, rate: f64, out: &mut [Stereo]) {
        let step = self.rate() / rate;
        let first = from * self.rate();
        self.reach(first.floor() as i64 - 1, (first + step * out.len() as f64).ceil() as i64 + 3);
        for (n, o) in out.iter_mut().enumerate() {
            let x = first + step * n as f64;
            let i = x.floor();
            let (t, i) = ((x - i) as f32, i as i64);
            *o = if t < 1e-4 { self.at(i) } else { curve([self.at(i - 1), self.at(i), self.at(i + 1), self.at(i + 2)], t) };
        }
    }

    /// Every sample in order, for measuring.
    pub fn each_piece(mut self, mut f: impl FnMut(f64, &[Stereo]) -> bool) {
        while let Some((at, piece)) = self.from.next() {
            if !f(at, &piece) {
                break;
            }
        }
    }
}

/// A smooth curve through four samples, `t` of the way from the second to the third.
fn curve(p: [Stereo; 4], t: f32) -> Stereo {
    std::array::from_fn(|c| {
        let [a, b, d, e] = p.map(|s| s[c]);
        b + 0.5 * t * (d - a + t * (2.0 * a - 5.0 * b + 4.0 * d - e + t * (3.0 * (b - d) + e - a)))
    })
}

/// Plays `sound` `speed` times as fast at the same pitch, by overlapping short pieces where they
/// match best (WSOLA).
pub(super) fn stretch(sound: &[Stereo], speed: f64, rate: f64, len: usize) -> Vec<Stereo> {
    let size = (rate * 0.04) as usize / 2 * 2;
    let hop = size / 2;
    let seek = (rate * 0.01) as isize;
    let get = |i: isize| usize::try_from(i).ok().and_then(|i| sound.get(i)).copied().unwrap_or([0.0; 2]);
    let mut out = vec![[0.0f32; 2]; len + size];
    let mut natural: Option<isize> = None;
    let mut at = 0;
    while at < len {
        let ideal = (at as f64 * speed) as isize;
        // The piece near where it should come from that best continues the one before.
        let from = natural.map_or(ideal, |next| {
            let mut best = (f32::MIN, ideal);
            for d in (-seek..=seek).step_by(4) {
                let (mut like, mut power) = (0.0f32, 1e-6f32);
                for i in (0..hop as isize).step_by(8) {
                    let (a, b) = (get(next + i), get(ideal + d + i));
                    like += (a[0] + a[1]) * (b[0] + b[1]);
                    power += (b[0] + b[1]).powi(2);
                }
                let score = like / power.sqrt();
                if score > best.0 {
                    best = (score, ideal + d);
                }
            }
            best.1
        });
        for i in 0..size {
            let window = if at == 0 && i < hop { 1.0 } else { 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos() };
            let s = get(from + i as isize);
            out[at + i][0] += s[0] * window;
            out[at + i][1] += s[1] * window;
        }
        natural = Some(from + hop as isize);
        at += hop;
    }
    out.truncate(len);
    out
}

/// One clip's sound on the timeline, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Segment {
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
    /// Second of the file heard at `start`.
    pub source: f64,
    pub speed: f64,
    pub gain: f32,
    pub fade_in: f64,
    pub fade_out: f64,
    /// How many decibels quieter while someone speaks.
    pub duck: f32,
}

pub(super) fn segments(project: &Project) -> Vec<Segment> {
    let fps = f64::from(project.canvas.fps.max(1));
    let mut all = Vec::new();
    for track in project.tracks.iter().filter(|t| !t.muted && t.kind != TrackKind::Text) {
        for (i, clip) in track.clips.iter().enumerate() {
            let ClipContent::Media { asset, source_in, speed, .. } = &clip.content else { continue };
            let Some(asset) = project.asset(asset).filter(|a| a.has_audio && a.kind != AssetKind::Image) else { continue };
            let speed = f64::from(*speed).max(0.01);
            let (mut start, mut end) = (clip.start as f64 / fps, clip.end() as f64 / fps);
            let (mut fade_in, mut fade_out) = (clip.fade_in as f64 / fps, clip.fade_out as f64 / fps);
            let mut source = *source_in;
            if track.kind == TrackKind::Video {
                // A transition plays both shots' sound at once, one fading into the other.
                let window = |cut: usize| {
                    let clips = &track.clips;
                    let at = clips.get(cut)?.start;
                    find_active_transition(&clips[cut.checked_sub(1)?..=cut], at)?;
                    let len = clips[cut].transition?.frames.min(clips[cut].duration * 2).min(clips[cut - 1].duration * 2);
                    let (before, after) = transition_halves(len);
                    Some((before as f64 / fps, after as f64 / fps))
                };
                if let Some((before, after)) = window(i) {
                    let early = before.min(source / speed);
                    (start, source) = (start - early, source - early * speed);
                    fade_in = fade_in.max(early + after);
                }
                if let Some((before, after)) = window(i + 1) {
                    let left = (asset.duration - source) / speed - (end - start);
                    let late = after.min(left.max(0.0));
                    end += late;
                    fade_out = fade_out.max(before + late);
                }
            }
            let music = if track.kind == TrackKind::Audio { project.style.music_volume.clamp(0.0, 4.0) } else { 1.0 };
            let gain = (clip.volume.clamp(0.0, 4.0) * music).clamp(0.0, 4.0);
            let len = end - start;
            if len <= 0.001 || gain <= 0.0 {
                continue;
            }
            // Every cut edge gets a few milliseconds, so it doesn't click.
            let least = (len * 0.25).min(0.005);
            (fade_in, fade_out) = (fade_in.max(least), fade_out.max(least));
            if fade_in + fade_out > len {
                let k = len / (fade_in + fade_out);
                (fade_in, fade_out) = (fade_in * k, fade_out * k);
            }
            all.push(Segment { path: asset.path.clone(), start, end, source, speed, gain, fade_in, fade_out, duck: clip.duck });
        }
    }
    all
}

enum Voice {
    Closed,
    Reading(Reader),
    Ready(Vec<Stereo>),
    Silent,
}

/// A project's sound, all tracks together.
pub(super) struct Mixer {
    rate: f64,
    voices: Vec<(Segment, Voice)>,
    part: Vec<Stereo>,
    /// How much someone is speaking.
    speech: Vec<(f64, f64)>,
}

impl Mixer {
    pub fn new(project: &Project, rate: u32) -> Self {
        let voices = segments(project).into_iter().map(|s| (s, Voice::Closed)).collect();
        Self { rate: f64::from(rate), voices, part: Vec::new(), speech: speech_curve(project) }
    }

    /// Whether anything is ever heard.
    pub fn is_silent(&self) -> bool {
        self.voices.is_empty()
    }

    /// Fills `out` with what is heard from sample `at` on. It may be louder than 1: see `Limiter`.
    pub fn fill(&mut self, at: i64, out: &mut [Stereo]) {
        out.fill([0.0; 2]);
        for (seg, voice) in &mut self.voices {
            let (first, last) = ((seg.start * self.rate).round() as i64, (seg.end * self.rate).round() as i64);
            let (from, to) = (first.max(at), last.min(at + out.len() as i64));
            if from >= to {
                if last < at {
                    // Its file is no longer needed.
                    *voice = Voice::Closed;
                }
                continue;
            }
            let len = (to - from) as usize;
            self.part.clear();
            self.part.resize(len, [0.0; 2]);
            if matches!(voice, Voice::Closed) {
                *voice = match Reader::open(&seg.path) {
                    None => Voice::Silent,
                    Some(reader) if (seg.speed - 1.0).abs() < 0.001 => Voice::Reading(reader),
                    Some(mut reader) => {
                        let whole = (last - first) as usize;
                        let mut sound = vec![[0.0; 2]; (whole as f64 * seg.speed) as usize + self.rate as usize / 10];
                        reader.read(seg.source, self.rate, &mut sound);
                        Voice::Ready(stretch(&sound, seg.speed, self.rate, whole))
                    }
                };
            }
            match voice {
                Voice::Reading(reader) => reader.read(seg.source + (from - first) as f64 / self.rate, self.rate, &mut self.part),
                Voice::Ready(sound) => {
                    let start = (from - first) as usize;
                    let end = (start + len).min(sound.len());
                    self.part[..end.saturating_sub(start)].copy_from_slice(&sound[start.min(end)..end]);
                }
                Voice::Closed | Voice::Silent => continue,
            }
            let speech = &self.speech;
            let speaking = |n: i64| if seg.duck > 0.0 { ducked(seg.duck, curve_at(speech, n as f64 / self.rate)) } else { 1.0 };
            let (rise, fall) = ((seg.fade_in * self.rate) as f32, (seg.fade_out * self.rate) as f32);
            for (n, (o, s)) in out[(from - at) as usize..].iter_mut().zip(&self.part).enumerate() {
                let n = from + n as i64;
                let k = ((n - first) as f32 / rise.max(1.0)).min((last - n) as f32 / fall.max(1.0)).clamp(0.0, 1.0) * seg.gain * speaking(n);
                o[0] += s[0] * k;
                o[1] += s[1] * k;
            }
        }
    }
}
