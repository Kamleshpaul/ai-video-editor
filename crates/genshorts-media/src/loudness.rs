//! How loud things sound: a meter (ITU-R BS.1770, in LUFS), levelling a project's voice and music
//! by it, and the limiter that keeps an export from clipping.
use crate::{Result, engine};
use genshorts_core::{AssetKind, Clip, ClipContent, EditCommand, Id, Project, TrackKind, timeline_words};
use std::collections::{HashSet, VecDeque};
use std::path::Path;

/// One second-order filter, for both channels.
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    z: [[f64; 2]; 2],
}

impl Filter {
    fn run(&mut self, x: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|c| {
            let z = &mut self.z[c];
            let y = self.b[0] * x[c] + z[0];
            z[0] = self.b[1] * x[c] - self.a[0] * y + z[1];
            z[1] = self.b[2] * x[c] - self.a[1] * y;
            y
        })
    }

    /// The standard's two filters at any sample rate: a shelf for the head, then a low cut.
    fn pair(rate: f64) -> [Self; 2] {
        let (gain, q) = (10f64.powf(3.999_843_853_973_347 / 20.0), 0.707_175_236_955_419_6);
        let k = (std::f64::consts::PI * 1_681.974_450_955_533 / rate).tan();
        let vb = gain.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        let shelf = Self {
            b: [(gain + vb * k / q + k * k) / a0, 2.0 * (k * k - gain) / a0, (gain - vb * k / q + k * k) / a0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [[0.0; 2]; 2],
        };
        let q = 0.500_327_037_323_877_3;
        let k = (std::f64::consts::PI * 38.135_470_876_024_44 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        let cut = Self { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [[0.0; 2]; 2] };
        [shelf, cut]
    }
}

/// Listens to sound and says how loud it is. Silence and quiet parts don't count.
#[derive(Default)]
pub struct Meter {
    rate: u32,
    filters: Option<[Filter; 2]>,
    /// Power in each tenth of a second.
    tenths: Vec<f64>,
    sum: f64,
    heard: usize,
}

impl Meter {
    pub fn hear(&mut self, rate: u32, sound: &[[f32; 2]]) {
        if self.rate != rate || self.filters.is_none() {
            self.rate = rate;
            self.filters = Some(Filter::pair(f64::from(rate.max(1))));
            (self.sum, self.heard) = (0.0, 0);
        }
        let Some([shelf, cut]) = &mut self.filters else { return };
        let tenth = (rate as usize / 10).max(1);
        for s in sound {
            let [l, r] = cut.run(shelf.run(s.map(f64::from)));
            self.sum += l * l + r * r;
            self.heard += 1;
            if self.heard == tenth {
                self.tenths.push(self.sum / tenth as f64);
                (self.sum, self.heard) = (0.0, 0);
            }
        }
    }

    /// None for silence, or less than 0.4 s of sound.
    pub fn lufs(&self) -> Option<f64> {
        let blocks: Vec<f64> = self.tenths.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
        let level = |p: f64| -0.691 + 10.0 * p.log10();
        let mean = |least: f64| {
            let loud = blocks.iter().filter(|p| level(**p) > least);
            let (sum, n) = loud.fold((0.0, 0usize), |(s, n), p| (s + p, n + 1));
            (n > 0).then(|| level(sum / n as f64))
        };
        mean(mean(-70.0)? - 10.0)
    }
}

/// *Blocking.* How loud a stretch of a file is, in LUFS. None when it is silent.
pub fn loudness(path: &Path, from: f64, to: f64) -> Result<Option<f64>> {
    let mut meter = Meter::default();
    engine::hear(path, from, to, &mut |rate, sound| meter.hear(rate, sound))?;
    Ok(meter.lufs())
}

/// How loud a project should be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// LUFS.
    pub voice: f64,
    /// How far below the voice music is while someone speaks, in decibels.
    pub music_below: f64,
    /// How much louder than that it gets when nobody does, in decibels.
    pub music_lift: f64,
}

impl Default for Levels {
    fn default() -> Self {
        Self { voice: -14.0, music_below: 18.0, music_lift: 8.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Voice,
    Music,
}

/// One file, as it was found.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Measured {
    pub asset: Id,
    pub part: Part,
    /// The file itself, before any volume.
    pub file_lufs: f64,
    /// It should have been louder still, but the most volume allowed is 4.
    pub too_quiet: bool,
}

/// The clips of one file that play the same part, and whether each is on a sound track.
type Group<'a> = (Part, Id, Vec<(&'a Clip, bool)>);

/// *Blocking.* The edits that bring the voice to its level and the music under it. Sound effects,
/// and the sound of shots laid over the main video, are left alone.
pub fn level(project: &Project, want: Levels) -> Result<(Vec<EditCommand>, Vec<Measured>)> {
    let spoken: HashSet<Id> = timeline_words(project).into_iter().map(|w| w.clip).collect();
    let main = project.tracks.iter().position(|t| t.kind == TrackKind::Video);
    let anyone = project.tracks.iter().flat_map(|t| &t.clips).any(|c| spoken.contains(&c.id) && c.duck == 0.0);
    // Longer than any sound effect: 8 seconds, or half of a very short video.
    let long = ((8.0 * f64::from(project.canvas.fps)) as i64).min((project.duration() + 1) / 2).max(1);
    let mut parts: Vec<Group> = Vec::new();
    for (at, track) in project.tracks.iter().enumerate().filter(|(_, t)| !t.muted && t.kind != TrackKind::Text) {
        for clip in &track.clips {
            let ClipContent::Media { asset, .. } = &clip.content else { continue };
            let Some(asset) = project.asset(asset).filter(|a| a.has_audio && a.kind != AssetKind::Image) else { continue };
            let on_audio = track.kind == TrackKind::Audio;
            let part = if clip.duck == 0.0 && spoken.contains(&clip.id) || !anyone && Some(at) == main {
                Part::Voice
            } else if on_audio && (clip.duration >= long || asset.duration >= 15.0) {
                Part::Music
            } else {
                continue;
            };
            match parts.iter_mut().find(|(p, a, _)| *p == part && *a == asset.id) {
                Some((_, _, clips)) => clips.push((clip, on_audio)),
                None => parts.push((part, asset.id.clone(), vec![(clip, on_audio)])),
            }
        }
    }
    let voiced = parts.iter().any(|(p, ..)| *p == Part::Voice);
    let (mut edits, mut found) = (Vec::new(), Vec::new());
    for (part, id, clips) in parts {
        let Some(asset) = project.asset(&id) else { continue };
        // All its pieces together, so they stay alike.
        let mut meter = Meter::default();
        for (clip, _) in &clips {
            if let ClipContent::Media { source_in, speed, .. } = &clip.content {
                let to = source_in + project.seconds(clip.duration) * f64::from(*speed);
                engine::hear(&asset.path, *source_in, to, &mut |rate, sound| meter.hear(rate, sound))?;
            }
        }
        let Some(file_lufs) = meter.lufs() else { continue };
        let (target, duck) = match part {
            Part::Music if anyone => (want.voice - want.music_below + want.music_lift, want.music_lift),
            // Someone may be speaking, but not in words we have: stay low all the time.
            Part::Music if voiced => (want.voice - want.music_below, 0.0),
            _ => (want.voice, 0.0),
        };
        let mut too_quiet = false;
        for (clip, on_audio) in clips {
            let track = if on_audio { f64::from(project.style.music_volume) } else { 1.0 };
            let volume = 10f64.powf((target - file_lufs) / 20.0) / track.max(0.01);
            too_quiet |= volume > 4.0;
            let (volume, duck) = (volume.min(4.0) as f32, duck as f32);
            if (volume - clip.volume).abs() > 0.005 || clip.duck != duck {
                edits.push(EditCommand::UpdateClip {
                    clip: clip.id.clone(),
                    volume: Some(volume),
                    duck: Some(duck),
                    fade_in: None,
                    fade_out: None,
                    transform: None,
                    fit: None,
                    motion: None,
                    color: None,
                    text: None,
                    style: None,
                    behind: None,
                });
            }
        }
        found.push(Measured { asset: id, part, file_lufs, too_quiet });
    }
    Ok((edits, found))
}

/// The volume of a clip that is turned down for speech, where `speaking` is 0..=1.
pub(crate) fn ducked(duck: f32, speaking: f64) -> f32 {
    1.0 - speaking as f32 * (1.0 - 10f32.powf(-duck.clamp(0.0, 60.0) / 20.0))
}

/// Keeps sound under a ceiling without distorting it: it sees peaks coming and turns down just
/// before them. What comes out is [`Limiter::DELAY`] seconds late.
pub(crate) struct Limiter {
    wait: usize,
    back: f32,
    late: VecDeque<[f32; 2]>,
    /// The lowest gains of the last `wait` samples, lowest first, with when they came.
    lows: VecDeque<(u64, f32)>,
    now: u64,
    gain: f32,
    steps: VecDeque<f32>,
    sum: f64,
}

impl Limiter {
    pub const DELAY: f64 = 0.005;
    /// -1.5 dB: encoding to AAC adds a little.
    const MOST: f32 = 0.841;

    pub fn new(rate: u32) -> Self {
        let wait = ((f64::from(rate) * Self::DELAY) as usize).max(1);
        Self {
            wait,
            back: 1.0 - (-1.0 / (rate as f32 * 0.08)).exp(),
            late: vec![[0.0; 2]; wait - 1].into(),
            lows: VecDeque::new(),
            now: 0,
            gain: 1.0,
            steps: vec![1.0; wait].into(),
            sum: wait as f64,
        }
    }

    pub fn next(&mut self, s: [f32; 2]) -> [f32; 2] {
        let s = s.map(|v| if v.is_finite() { v } else { 0.0 });
        let need = (Self::MOST / s[0].abs().max(s[1].abs()).max(1e-9)).min(1.0);
        while self.lows.back().is_some_and(|l| l.1 >= need) {
            self.lows.pop_back();
        }
        self.lows.push_back((self.now, need));
        while self.lows.front().is_some_and(|l| l.0 + self.wait as u64 <= self.now) {
            self.lows.pop_front();
        }
        self.now += 1;
        let low = self.lows.front().map_or(1.0, |l| l.1);
        self.gain = low.min(self.gain + (1.0 - self.gain) * self.back);
        self.steps.push_back(self.gain);
        self.sum += f64::from(self.gain) - f64::from(self.steps.pop_front().unwrap_or(1.0));
        let k = (self.sum / self.wait as f64) as f32;
        self.late.push_back(s);
        self.late.pop_front().unwrap_or(s).map(|v| (v * k).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, amp: f64, seconds: f64) -> Vec<[f32; 2]> {
        (0..(seconds * f64::from(rate)) as usize)
            .map(|i| [(amp * (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin()) as f32; 2])
            .collect()
    }

    fn measure(rate: u32, sound: &[[f32; 2]]) -> Option<f64> {
        let mut m = Meter::default();
        // In uneven pieces, as files come.
        sound.chunks(1777).for_each(|c| m.hear(rate, c));
        m.lufs()
    }

    #[test]
    fn the_meter_agrees_with_the_standard() {
        // EBU Tech 3341, case 1 and 2: a 1 kHz tone in both channels reads its own level.
        for rate in [44_100, 48_000] {
            for level in [-23.0, -33.0] {
                let got = measure(rate, &sine(rate, 1000.0, 10f64.powf(level / 20.0), 20.0)).unwrap();
                assert!((got - level).abs() < 0.1, "{rate} {level}: {got}");
            }
        }
        // Quiet parts around the loud one don't count (case 3).
        let part = |level: f64, s| sine(48_000, 1000.0, 10f64.powf(level / 20.0), s);
        let got = measure(48_000, &[part(-36.0, 10.0), part(-23.0, 60.0), part(-36.0, 10.0)].concat()).unwrap();
        assert!((got + 23.0).abs() < 0.1, "{got}");
        assert_eq!(measure(48_000, &vec![[0.0; 2]; 96_000]), None);
    }

    #[test]
    fn the_limiter_holds_peaks_and_leaves_the_rest_alone() {
        let quiet = sine(48_000, 440.0, 0.5, 0.5);
        let loud = sine(48_000, 440.0, 2.0, 0.5);
        let all = [quiet.clone(), loud, quiet.clone()].concat();
        let mut l = Limiter::new(48_000);
        let out: Vec<_> = all.iter().map(|s| l.next(*s)).collect();
        let peak = |s: &[[f32; 2]]| s.iter().fold(0f32, |m, v| m.max(v[0].abs()));
        assert!(peak(&out) <= 0.8415, "{}", peak(&out));
        assert!(peak(&out[30_000..46_000]) > 0.8);
        // Before the loud part it is the same sound, a little late.
        let late = (48_000.0 * Limiter::DELAY) as usize - 1;
        assert!((0..20_000).all(|i| (out[i + late][0] - quiet[i][0]).abs() < 1e-4));
        // And back to itself half a second after it.
        assert!((peak(&out[66_000..]) - 0.5).abs() < 0.01);
    }
}
