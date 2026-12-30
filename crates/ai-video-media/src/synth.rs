//! Music beds and sound effects made from scratch, so a video never has to stay silent for want
//! of a file, and nothing in it belongs to someone else.
//!
//! Everything is arithmetic on samples: the same request always gives the same sound.

use crate::{MediaError, Result};
use std::f32::consts::TAU;
use std::path::Path;

pub const RATE: u32 = 48_000;
const SR: f32 = RATE as f32;

pub const MOODS: [&str; 7] = ["upbeat", "calm", "romantic", "dramatic", "playful", "lofi", "festive"];
pub const EFFECTS: [&str; 13] = [
    "whoosh", "swish", "riser", "boom", "hit", "pop", "click", "ding", "chime", "sparkle", "heartbeat", "drum_roll", "shutter",
];

/// Interleaved stereo, and for music the seconds of every beat.
pub struct Sound {
    pub samples: Vec<f32>,
    pub bpm: Option<f32>,
    pub beats: Vec<f64>,
}

impl Sound {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / 2.0 / f64::from(RATE)
    }

    /// 16-bit WAV.
    pub fn write_wav(&self, path: &Path) -> Result<()> {
        let data = self.samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + data as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&RATE.to_le_bytes());
        out.extend_from_slice(&(RATE * 4).to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        let tmp = path.with_extension("wav.tmp");
        std::fs::write(&tmp, out)
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| MediaError::Message(format!("{}: {e}", path.display())))
    }
}

struct Noise(u32);

impl Noise {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }

    fn next(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// State-variable filter; returns (low, band, high).
#[derive(Default)]
struct Filter {
    low: f32,
    band: f32,
}

impl Filter {
    fn run(&mut self, x: f32, hz: f32, damping: f32) -> (f32, f32, f32) {
        let f = 2.0 * (std::f32::consts::PI * (hz / SR).min(0.16)).sin();
        self.low += f * self.band;
        let high = x - self.low - damping * self.band;
        self.band += f * high;
        (self.low, self.band, high)
    }
}

struct Mix {
    dry: Vec<f32>,
    /// What the room hears, mono.
    send: Vec<f32>,
}

impl Mix {
    fn new(seconds: f32) -> Self {
        let n = (seconds * SR).round() as usize;
        Self { dry: vec![0.0; n * 2], send: vec![0.0; n] }
    }

    fn add(&mut self, at: f32, sound: &[f32], gain: f32, pan: f32, room: f32) {
        let start = (at.max(0.0) * SR) as usize;
        let (l, r) = ((1.0 - pan).min(1.0) * gain, (1.0 + pan).min(1.0) * gain);
        for (i, s) in sound.iter().enumerate() {
            let Some(send) = self.send.get_mut(start + i) else { break };
            *send += s * gain * room;
            self.dry[(start + i) * 2] += s * l;
            self.dry[(start + i) * 2 + 1] += s * r;
        }
    }

    /// Adds the room, evens out the level and closes with a fade.
    fn finish(mut self, fade: f32, peak: f32) -> Vec<f32> {
        for (side, stretch) in [(0usize, 1.0f32), (1, 1.07)] {
            let mut wet = vec![0.0f32; self.send.len()];
            for ms in [29.7, 37.1, 41.1, 43.7] {
                let mut line = vec![0.0f32; (ms * stretch * SR / 1000.0) as usize];
                let (mut at, mut dull) = (0, 0.0);
                for (out, x) in wet.iter_mut().zip(&self.send) {
                    let y = line[at];
                    dull += (y - dull) * 0.45;
                    line[at] = x + dull * 0.8;
                    *out += y * 0.25;
                    at = (at + 1) % line.len();
                }
            }
            for ms in [5.0, 1.7] {
                let mut line = vec![0.0f32; (ms * SR / 1000.0) as usize];
                let mut at = 0;
                for out in &mut wet {
                    let y = line[at];
                    let x = *out + y * 0.6;
                    line[at] = x;
                    *out = y - x * 0.6;
                    at = (at + 1) % line.len();
                }
            }
            for (i, w) in wet.iter().enumerate() {
                self.dry[i * 2 + side] += w;
            }
        }
        let loudest = self.dry.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
        let frames = self.send.len();
        let fade = ((fade * SR) as usize).clamp(1, frames.max(1));
        for (i, pair) in self.dry.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let end = ((frames - i) as f32 / fade as f32).min(1.0);
            for s in pair {
                // Driving it a little brings up the quiet parts.
                *s = (*s / loudest * 1.6).tanh() / 1.6f32.tanh() * peak * end;
            }
        }
        self.dry
    }
}

fn hz(note: i32) -> f32 {
    440.0 * 2f32.powf((note - 69) as f32 / 12.0)
}

fn tone(seconds: f32, f: impl FnMut(f32) -> f32) -> Vec<f32> {
    (0..(seconds * SR) as usize).map(|i| i as f32 / SR).map(f).collect()
}

/// A plucked string.
fn pluck(note: i32, seconds: f32, bright: f32, noise: &mut Noise) -> Vec<f32> {
    let mut line: Vec<f32> = (0..(SR / hz(note)).max(2.0) as usize).map(|_| noise.next()).collect();
    for _ in 0..((1.0 - bright) * 6.0) as usize {
        for i in 0..line.len() {
            line[i] = (line[i] + line[(i + 1) % line.len()]) * 0.5;
        }
    }
    let mut at = 0;
    let n = (seconds * SR) as usize;
    (0..n)
        .map(|i| {
            let next = (at + 1) % line.len();
            let y = line[at];
            line[at] = (y + line[next]) * 0.498;
            at = next;
            y * ((n - i) as f32 / (0.05 * SR)).min(1.0)
        })
        .collect()
}

/// Soft keys.
fn keys(note: i32, seconds: f32) -> Vec<f32> {
    let f = hz(note);
    tone(seconds, |t| {
        let body = (TAU * f * t).sin() + 0.35 * (TAU * 2.0 * f * t).sin() * (-3.0 * t).exp() + 0.12 * (TAU * 4.0 * f * t).sin() * (-9.0 * t).exp();
        body * (-2.2 * t).exp() * (t / 0.006).min(1.0) * ((seconds - t) / 0.05).clamp(0.0, 1.0)
    })
}

fn pad(note: i32, seconds: f32, bright: f32) -> Vec<f32> {
    let f = hz(note);
    let mut filter = Filter::default();
    tone(seconds, |t| {
        let saw = |d: f32| ((f * d * t).fract() * 2.0 - 1.0) * 0.33;
        let raw = saw(0.996) + saw(1.0) + saw(1.0047);
        let (low, _, _) = filter.run(raw, 300.0 + 1100.0 * bright + 180.0 * (t * 0.9).sin(), 1.2);
        low * (t / 0.5).min(1.0) * ((seconds - t) / 0.5).clamp(0.0, 1.0)
    })
}

fn bass(note: i32, seconds: f32) -> Vec<f32> {
    let f = hz(note);
    tone(seconds, |t| {
        let x = (TAU * f * t).sin() + 0.4 * (TAU * 2.0 * f * t).sin() * (-5.0 * t).exp();
        x.tanh() * (t / 0.008).min(1.0) * ((seconds - t) / 0.04).clamp(0.0, 1.0)
    })
}

/// A drum skin: a tone that falls from `high` to `low`, and the stick.
fn drum(high: f32, low: f32, seconds: f32, stick: f32, noise: &mut Noise) -> Vec<f32> {
    let mut phase = 0.0;
    tone(seconds, |t| {
        phase += (low + (high - low) * (-t * 32.0).exp()) / SR;
        (TAU * phase).sin() * (-t * 4.5 / seconds).exp() + noise.next() * stick * (-t * 120.0).exp()
    })
}

fn hiss(seconds: f32, centre: f32, decay: f32, noise: &mut Noise) -> Vec<f32> {
    let mut filter = Filter::default();
    tone(seconds, |t| filter.run(noise.next(), centre, 0.7).1 * (-t * decay).exp())
}

fn hat(noise: &mut Noise) -> Vec<f32> {
    let mut last = 0.0;
    tone(0.06, |t| {
        let x = noise.next();
        let y = x - last;
        last = x;
        y * 0.5 * (-t * 70.0).exp()
    })
}

fn bell(f: f32, seconds: f32) -> Vec<f32> {
    tone(seconds, |t| {
        [(1.0, 1.0, 3.0), (2.76, 0.5, 5.0), (5.4, 0.25, 8.0), (8.9, 0.12, 12.0)]
            .iter()
            .map(|(r, a, d)| (TAU * f * r * t).sin() * a * (-t * d / seconds * 1.6).exp())
            .sum::<f32>()
            * (t / 0.002).min(1.0)
            * ((seconds - t) / 0.05).clamp(0.0, 1.0)
    })
}

struct Mood {
    bpm: f32,
    root: i32,
    /// Semitones above the root for each bar's chord.
    chords: [&'static [i32]; 4],
    scale: &'static [i32],
    pads: f32,
    bright: f32,
    drums: Drums,
    lead: Lead,
    /// Steps of a 16-step bar the lead may play on.
    rhythm: &'static [usize],
}

#[derive(Clone, Copy, PartialEq)]
enum Drums {
    None,
    Shaker,
    Dance,
    Lofi,
    Taiko,
    Claps,
    Dhol,
}

#[derive(Clone, Copy, PartialEq)]
enum Lead {
    Pluck,
    Keys,
}

const MAJOR: &[i32] = &[0, 2, 4, 7, 9];
const MINOR: &[i32] = &[0, 3, 5, 7, 10];

fn mood(name: &str) -> Option<Mood> {
    let m = |bpm, root, chords, scale, pads, bright, drums, lead, rhythm| Mood { bpm, root, chords, scale, pads, bright, drums, lead, rhythm };
    Some(match name {
        "upbeat" => m(118.0, 60, [&[0, 4, 7], &[-5, -1, 2], &[-3, 0, 4], &[-7, -3, 0]], MAJOR, 0.5, 0.8, Drums::Dance, Lead::Pluck, &[0, 3, 6, 8, 11, 14]),
        "calm" => m(74.0, 57, [&[0, 4, 7, 11], &[-3, 0, 4, 7], &[-7, -3, 0, 4], &[-5, -1, 2, 7]], MAJOR, 0.8, 0.3, Drums::None, Lead::Keys, &[0, 6, 10]),
        "romantic" => m(84.0, 62, [&[0, 4, 7], &[-3, 0, 4], &[-7, -3, 0, 4], &[-5, -1, 2]], MAJOR, 0.75, 0.4, Drums::Shaker, Lead::Pluck, &[0, 4, 6, 8, 12]),
        "dramatic" => m(92.0, 57, [&[0, 3, 7], &[-4, 0, 3], &[-9, -5, -2], &[-2, 2, 5]], MINOR, 1.0, 0.5, Drums::Taiko, Lead::Keys, &[0, 2, 4, 6, 8, 10, 12, 14]),
        "playful" => m(126.0, 65, [&[0, 4, 7], &[-7, -3, 0], &[0, 4, 7], &[-5, -1, 2]], MAJOR, 0.15, 0.7, Drums::Claps, Lead::Pluck, &[0, 2, 4, 7, 8, 10, 12]),
        "lofi" => m(80.0, 58, [&[2, 5, 9, 12], &[-5, -1, 2, 5], &[0, 4, 7, 11], &[-3, 0, 4, 7]], MAJOR, 0.55, 0.25, Drums::Lofi, Lead::Keys, &[0, 5, 8, 14]),
        "festive" => m(132.0, 62, [&[0, 4, 7], &[0, 4, 7], &[-7, -3, 0], &[-2, 2, 5]], &[0, 2, 4, 5, 7, 9, 10], 0.35, 0.9, Drums::Dhol, Lead::Pluck, &[0, 2, 3, 6, 8, 10, 11, 14]),
        _ => return None,
    })
}

/// A piece that lasts exactly `seconds` and comes to a close there.
pub fn music(name: &str, seconds: f32, seed: u32) -> Result<Sound> {
    let m = mood(name).ok_or_else(|| MediaError::Message(format!("Unknown mood '{name}'. Choose one of: {}", MOODS.join(", "))))?;
    if !(3.0..=600.0).contains(&seconds) {
        return Err(MediaError::Message("Music must be between 3 and 600 seconds.".into()));
    }
    // A slightly different tempo makes whole bars fill the time, with a beat left for the ending.
    let bars = (((seconds - 1.0) * m.bpm / 240.0).round() as usize).max(1);
    let fitted = bars as f32 * 240.0 / (seconds - 1.0).max(1.0);
    let bpm = if (fitted / m.bpm - 1.0).abs() < 0.1 { fitted } else { m.bpm };
    let beat = 60.0 / bpm;
    let step = beat / 4.0;
    let bars = ((seconds / (beat * 4.0)).floor() as usize).max(1);

    let mut noise = Noise(seed.wrapping_mul(2_654_435_761).max(1));
    let mut mix = Mix::new(seconds);
    let kick = drum(150.0, 46.0, 0.32, 0.3, &mut noise);
    let tom = drum(130.0, 58.0, 0.9, 0.25, &mut noise);
    let (dhol_low, dhol_high) = (drum(170.0, 72.0, 0.35, 0.3, &mut noise), drum(420.0, 330.0, 0.12, 0.9, &mut noise));
    let clap = hiss(0.18, 1500.0, 24.0, &mut noise);
    let snare = hiss(0.22, 2400.0, 20.0, &mut noise);
    let tick = hat(&mut noise);

    // Two bars of melody, answered by a variation, keep it a tune and not a ramble.
    let phrase: Vec<Option<usize>> = (0..32)
        .map(|i| (m.rhythm.contains(&(i % 16)) && noise.unit() < 0.85).then(|| noise.below(m.scale.len() + 2)))
        .collect();
    let answer: Vec<Option<usize>> =
        phrase.iter().enumerate().map(|(i, n)| if i >= 20 { n.map(|_| noise.below(m.scale.len() + 2)) } else { *n }).collect();

    for bar in 0..bars {
        let at = bar as f32 * beat * 4.0;
        let chord = m.chords[bar % 4];
        let last = bar + 1 == bars;
        let intro = bars > 6 && bar < 2;
        // Every fourth section breathes before the last push.
        let light = intro || (bars > 12 && bar % 16 >= 14);
        for (i, n) in chord.iter().enumerate() {
            let pan = (i as f32 / chord.len() as f32 - 0.4) * 0.6;
            mix.add(at, &pad(m.root + n, beat * 4.0 + 0.45, m.bright), 0.16 * m.pads, pan, 0.5);
        }
        let low = m.root + chord[0] - 24;
        if !intro {
            match m.drums {
                Drums::None => mix.add(at, &bass(low, beat * 3.5), 0.25, 0.0, 0.0),
                Drums::Dance | Drums::Dhol => {
                    for s in [0, 3, 6, 10, 12] {
                        mix.add(at + s as f32 * step, &bass(low + if s == 10 { 12 } else { 0 }, step * 2.2), 0.34, 0.0, 0.0);
                    }
                }
                _ => {
                    for s in [0, 10] {
                        mix.add(at + s as f32 * step, &bass(low, step * 5.0), 0.34, 0.0, 0.0);
                    }
                }
            }
        }
        for s in 0..16 {
            let swing = if m.drums == Drums::Lofi && s % 2 == 1 { step * 0.3 } else { 0.0 };
            let t = at + s as f32 * step + swing;
            let mut hit = |sound: &[f32], gain: f32, pan: f32, room: f32| mix.add(t, sound, gain, pan, room);
            match m.drums {
                Drums::None => {}
                Drums::Shaker if s % 2 == 0 && !intro => hit(&tick, if s % 4 == 2 { 0.2 } else { 0.1 }, 0.25, 0.2),
                Drums::Dance if !light => {
                    if s % 4 == 0 {
                        hit(&kick, 0.75, 0.0, 0.0);
                    }
                    if s % 8 == 4 {
                        hit(&clap, 0.7, 0.0, 0.35);
                    }
                    if s % 4 == 2 {
                        hit(&tick, 0.35, 0.2, 0.0);
                    }
                }
                Drums::Lofi if !light => {
                    if s == 0 || s == 7 || s == 10 {
                        hit(&kick, 0.6, 0.0, 0.0);
                    }
                    if s % 8 == 4 {
                        hit(&snare, 0.5, 0.0, 0.25);
                    }
                    if s % 2 == 0 {
                        hit(&tick, 0.16, -0.2, 0.0);
                    }
                }
                Drums::Taiko => {
                    // It builds: more hits as the piece goes on.
                    let dense = bar * 3 / bars.max(1);
                    if s == 0 || (dense >= 1 && s == 8) || (dense >= 2 && (s == 6 || s == 14)) {
                        hit(&tom, 0.8, 0.0, 0.6);
                    }
                }
                Drums::Claps if !intro => {
                    if s % 8 == 0 {
                        hit(&kick, 0.55, 0.0, 0.0);
                    }
                    if s % 8 == 4 {
                        hit(&clap, 0.6, 0.0, 0.3);
                    }
                }
                Drums::Dhol if !intro => {
                    if [0, 3, 6, 8, 12].contains(&s) {
                        hit(&dhol_low, 0.75, -0.1, 0.15);
                    }
                    if [2, 4, 5, 7, 10, 11, 13, 14].contains(&s) {
                        hit(&dhol_high, if s % 4 == 2 { 0.4 } else { 0.24 }, 0.15, 0.2);
                    }
                }
                _ => {}
            }
            let line = if bar % 4 < 2 { &phrase } else { &answer };
            if let Some(n) = line[(bar % 2) * 16 + s].filter(|_| !(last && s > 8)) {
                let len = m.scale.len();
                // On the first beat it lands on the chord, so it always sounds meant.
                let note = if s == 0 { chord[n % chord.len()] } else { m.scale[n % len] + 12 * (n / len) as i32 };
                let note = m.root + 12 + note;
                let (sound, gain) = match m.lead {
                    Lead::Pluck => (pluck(note, 1.1, m.bright, &mut noise), 0.34),
                    Lead::Keys => (keys(note, 1.6), 0.24),
                };
                mix.add(t, &sound, gain, if s % 4 == 0 { -0.2 } else { 0.25 }, 0.45);
            }
        }
    }
    // The last chord rings out over what's left.
    let end = bars as f32 * beat * 4.0;
    let left = seconds - end;
    if left > 0.15 {
        for n in m.chords[0] {
            mix.add(end, &keys(m.root + n, left.max(0.3)), 0.3, 0.0, 0.5);
        }
        mix.add(end, &bass(m.root - 24, left), 0.3, 0.0, 0.0);
    }
    let beats = (0..).map(|i| f64::from(i as f32 * beat)).take_while(|t| *t < f64::from(seconds)).collect();
    Ok(Sound { samples: mix.finish((seconds * 0.1).min(1.2), 0.8), bpm: Some(bpm), beats })
}

pub fn effect(name: &str, seconds: Option<f32>) -> Result<Sound> {
    let usual = match name {
        "whoosh" => 0.7,
        "swish" => 0.3,
        "riser" => 2.0,
        "boom" => 2.2,
        "hit" => 0.6,
        "pop" => 0.12,
        "click" => 0.06,
        "ding" => 1.4,
        "chime" => 2.0,
        "sparkle" => 1.6,
        "heartbeat" => 1.8,
        "drum_roll" => 2.0,
        "shutter" => 0.25,
        _ => return Err(MediaError::Message(format!("Unknown effect '{name}'. Choose one of: {}", EFFECTS.join(", ")))),
    };
    let long = seconds.unwrap_or(usual).clamp(0.05, 20.0);
    let mut noise = Noise(0x9E37_79B9);
    let mut mix = Mix::new(long);
    match name {
        "whoosh" | "swish" => {
            let mut filter = Filter::default();
            let sound = tone(long, |t| {
                let u = t / long;
                let hump = (std::f32::consts::PI * u.powf(0.8)).sin().max(0.0).powi(2);
                filter.run(noise.next(), 250.0 + 3800.0 * hump, 0.6).1 * hump
            });
            // It passes from left to right.
            let n = sound.len();
            for (i, part) in sound.chunks(2400).enumerate() {
                mix.add(i as f32 * 0.05, part, 1.0, (i * 2400) as f32 / n as f32 * 1.4 - 0.7, 0.2);
            }
        }
        "riser" => {
            let mut filter = Filter::default();
            let mut phase = 0.0;
            let sound = tone(long, |t| {
                let u = t / long;
                phase += 110.0 * 8f32.powf(u) / SR;
                (filter.run(noise.next(), 300.0 + 5500.0 * u * u, 0.5).1 * 0.7 + (phase.fract() * 2.0 - 1.0) * 0.16) * u * u
            });
            mix.add(0.0, &sound, 1.0, 0.0, 0.3);
        }
        "boom" => {
            mix.add(0.0, &drum(110.0, 34.0, long, 0.5, &mut noise), 1.0, 0.0, 0.7);
            mix.add(0.0, &hiss(long.min(0.5), 500.0, 9.0, &mut noise), 0.5, 0.0, 0.8);
        }
        "hit" => {
            mix.add(0.0, &drum(190.0, 62.0, long, 0.8, &mut noise), 1.0, 0.0, 0.35);
            mix.add(0.0, &hiss(long.min(0.2), 1800.0, 22.0, &mut noise), 0.6, 0.0, 0.4);
        }
        "pop" => {
            let mut phase = 0.0;
            let sound = tone(long, |t| {
                phase += (380.0 + 5200.0 * t) / SR;
                (TAU * phase).sin() * (-t * 38.0).exp()
            });
            mix.add(0.0, &sound, 1.0, 0.0, 0.05);
        }
        "click" => mix.add(0.0, &hiss(long, 3200.0, 160.0, &mut noise), 1.0, 0.0, 0.0),
        "ding" => mix.add(0.0, &bell(1318.5, long), 1.0, 0.0, 0.3),
        "chime" => {
            for (i, f) in [784.0, 987.8, 1174.7, 1568.0].iter().enumerate() {
                let at = i as f32 * 0.11;
                mix.add(at, &bell(*f, (long - at).max(0.1)), 0.6, i as f32 * 0.3 - 0.45, 0.4);
            }
        }
        "sparkle" => {
            for i in 0..12 {
                let at = i as f32 / 12.0 * long * 0.6;
                let f = hz(84 + MAJOR[noise.below(5)] + 12 * noise.below(2) as i32);
                mix.add(at, &bell(f, (long - at).min(0.7)), 0.35, noise.next() * 0.8, 0.5);
            }
        }
        "heartbeat" => {
            let mut at = 0.0;
            while at < long {
                mix.add(at, &drum(80.0, 42.0, 0.25, 0.1, &mut noise), 1.0, 0.0, 0.1);
                mix.add(at + 0.24, &drum(70.0, 38.0, 0.25, 0.1, &mut noise), 0.7, 0.0, 0.1);
                at += 0.9;
            }
        }
        "drum_roll" => {
            let snare = hiss(0.16, 1700.0, 26.0, &mut noise);
            let mut at = 0.0;
            while at < long - 0.3 {
                mix.add(at, &snare, 0.25 + 0.6 * at / long, noise.next() * 0.1, 0.2);
                at += 0.045;
            }
            mix.add((long - 0.3).max(0.0), &drum(170.0, 55.0, 0.3, 0.8, &mut noise), 1.4, 0.0, 0.4);
        }
        _ => {
            for (at, centre) in [(0.0, 4200.0), (0.09, 2600.0)] {
                mix.add(at, &hiss(0.05, centre, 90.0, &mut noise), 1.0, 0.0, 0.05);
            }
        }
    }
    Ok(Sound { samples: mix.finish(0.03, 0.85), bpm: None, beats: Vec::new() })
}

/// What can be told about a sound without hearing it.
pub struct Heard {
    /// None when there's no steady beat.
    pub bpm: Option<f32>,
    pub beats: Vec<f64>,
    /// Loudest level in each of up to 40 equal parts.
    pub levels: Vec<f32>,
    /// When something can first be heard, and last.
    pub sounding: (f64, f64),
}

/// Finds tempo and beats from peak levels taken `per_second` times a second (100 works well).
pub fn listen(peaks: &[f32], per_second: u32) -> Heard {
    let rate = per_second as f32;
    let seconds = |i: usize| i as f64 / f64::from(per_second);
    let loudest = peaks.iter().fold(0.0f32, |m, p| m.max(*p)).max(1e-6);
    let audible = |p: &f32| *p > loudest * 0.05;
    let sounding = (peaks.iter().position(audible).map_or(0.0, seconds), peaks.iter().rposition(audible).map_or(0.0, |i| seconds(i + 1)));
    let part = peaks.len().div_ceil(40).max(1);
    let levels = peaks.chunks(part).map(|c| c.iter().fold(0.0f32, |m, p| m.max(*p))).collect();
    let mut heard = Heard { bpm: None, beats: Vec::new(), levels, sounding };

    // A beat is where it suddenly gets louder than it just was.
    let onsets: Vec<f32> = (0..peaks.len())
        .map(|i| {
            let before = &peaks[i.saturating_sub(5)..i];
            let usual = before.iter().sum::<f32>() / before.len().max(1) as f32;
            if i == 0 { 0.0 } else { (peaks[i] - usual).max(0.0) }
        })
        .collect();
    let energy: f32 = onsets.iter().map(|o| o * o).sum();
    if peaks.len() < per_second as usize * 4 || energy < 1e-4 {
        return heard;
    }
    let match_at = |lag: usize| onsets.iter().zip(&onsets[lag..]).map(|(a, b)| a * b).sum::<f32>() / energy;
    let mut best = (0, 0.0f32);
    for lag in (rate * 60.0 / 180.0) as usize..=(rate * 60.0 / 65.0) as usize {
        if lag * 4 >= onsets.len() {
            break;
        }
        // Twice as slow and half as slow fit too; most music sits near 110.
        let bpm = 60.0 * rate / lag as f32;
        let likely = (-((bpm / 110.0).log2() / 0.9).powi(2)).exp();
        let score = (match_at(lag) + 0.5 * match_at(lag * 2)) * likely;
        if score > best.1 {
            best = (lag, score);
        }
    }
    if best.1 < 0.25 {
        return heard;
    }
    // Following it for many beats gives the length of one more exactly than a single step can.
    let mut lag = best.0 as f32;
    for times in [4usize, 16] {
        let near = (lag * times as f32) as usize;
        let around = near.saturating_sub(times.min(8))..=near + times.min(8);
        let found = around.filter(|l| *l < onsets.len() * 3 / 4).max_by(|a, b| match_at(*a).total_cmp(&match_at(*b)));
        if let Some(found) = found {
            lag = found as f32 / times as f32;
        }
    }
    let score = |offset: usize| {
        (0..).map(|n| (offset as f32 + n as f32 * lag) as usize).take_while(|i| *i < onsets.len()).map(|i| onsets[i]).sum::<f32>()
    };
    let start = (0..lag.ceil() as usize).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(0);
    heard.bpm = Some(60.0 * rate / lag);
    heard.beats = (0..)
        .map(|n| f64::from((start as f32 + n as f32 * lag) / rate))
        .take_while(|t| *t < sounding.1)
        .collect();
    heard
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peaks(s: &Sound) -> Vec<f32> {
        s.samples.chunks(RATE as usize / 100 * 2).map(|c| c.iter().fold(0.0f32, |m, x| m.max(x.abs()))).collect()
    }

    #[test]
    fn every_mood_lasts_as_long_as_asked_and_ends_quietly() {
        for name in MOODS {
            for seconds in [5.0, 21.5] {
                let s = music(name, seconds, 7).unwrap();
                assert!((s.seconds() - f64::from(seconds)).abs() < 0.01, "{name}");
                assert!(s.samples.iter().all(|x| x.is_finite() && x.abs() <= 0.81), "{name}");
                let level = |r: std::ops::Range<usize>| s.samples[r].iter().map(|x| x * x).sum::<f32>() / 9600.0;
                let n = s.samples.len();
                assert!(level(n / 2..n / 2 + 9600) > 1e-4, "{name} is silent in the middle");
                assert!(s.samples[n - 2].abs() < 0.02, "{name} stops with a click");
            }
        }
        assert_eq!(music("calm", 8.0, 3).unwrap().samples, music("calm", 8.0, 3).unwrap().samples);
        assert_ne!(music("calm", 8.0, 3).unwrap().samples, music("calm", 8.0, 4).unwrap().samples);
        assert!(music("polka", 8.0, 1).is_err() && music("calm", 1.0, 1).is_err());
    }

    #[test]
    fn every_effect_can_be_heard() {
        for name in EFFECTS {
            let s = effect(name, None).unwrap();
            let peak = s.samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!((0.3..=0.86).contains(&peak), "{name}: {peak}");
        }
        assert!(effect("moo", None).is_err());
    }

    #[test]
    fn the_beat_of_a_track_is_found() {
        for name in ["upbeat", "playful"] {
            let s = music(name, 30.0, 5).unwrap();
            let heard = listen(&peaks(&s), 100);
            let (found, real) = (heard.bpm.unwrap(), s.bpm.unwrap());
            let ratio = [0.5, 1.0, 2.0].iter().any(|r| (found / real - r).abs() < 0.02 * r);
            assert!(ratio, "{name}: {found} for {real}");
        }
        assert!(listen(&vec![0.5; 1000], 100).bpm.is_none());
        assert!(listen(&[], 100).beats.is_empty());
    }
}
