//! Draws the same projects with this engine and with the Mac's, and compares.
use genshorts_core::Layout;
use super::draw::{Brush, Painter};
use super::export::{Format, Sink};
use super::sound::{Mixer, Stereo, stretch};
use crate::{CancelToken, Result, ThumbImage};
use genshorts_core::{
    Asset, AssetKind, CaptionCue, CaptionWord, Clip, ClipContent, ColorAdjust, EditCommand, Effect, EffectKind, Fit, Highlight, History,
    Motion, Project, Rgba, TextAnimation, TextStyle, TrackKind, Transition, TransitionKind,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("genshorts-pc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A picture with soft colours, hard edges and fine detail.
fn photo(name: &str, w: u32, h: u32, warm: bool) -> PathBuf {
    // Tests share the files, and run at the same time.
    static MAKING: Mutex<()> = Mutex::new(());
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    let path = folder().join(name);
    if path.exists() {
        return path;
    }
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let ball = (u - 0.35).hypot((v - 0.4) * h as f32 / w as f32) < 0.18;
        let bars = v > 0.75 && (x / (w / 24).max(1)).is_multiple_of(2);
        let (r, g, b) = if ball { (0.9, 0.75, 0.2) } else if bars { (0.95, 0.95, 0.95) } else { (0.15 + 0.6 * u, 0.25 + 0.3 * v, 0.6 - 0.4 * u) };
        let q = |v: f32| (v * 255.0) as u8;
        image::Rgb(if warm { [q(r), q(g), q(b)] } else { [q(b), q(r), q(g)] })
    });
    img.save(&path).unwrap();
    path
}

fn asset(id: &str, path: PathBuf, w: u32, h: u32) -> Asset {
    Asset { id: id.into(), path, name: id.into(), kind: AssetKind::Image, duration: 0.0, width: w, height: h, fps: 0.0, has_audio: false, transcript: None, credit: None }
}

/// Two pictures after each other, half a second each, on a small canvas.
fn project() -> Project {
    let mut p = Project::default();
    (p.canvas.width, p.canvas.height, p.canvas.fps) = (360, 640, 30);
    p.style = Default::default();
    p.style.grade = ColorAdjust::default();
    p.captions.enabled = false;
    p.assets = vec![asset("a", photo("a.png", 800, 1000, true), 800, 1000), asset("b", photo("b.png", 900, 600, false), 900, 600)];
    let mut h = History::new(p);
    let add = |asset: &str, at| EditCommand::AddClip { asset: asset.into(), track: Some("v1".into()), at: Some(at), source_in: 0.0, source_out: Some(0.5), fit: Some(Fit::Fill) };
    h.apply("add", &[add("a", 0), add("b", 15)]).unwrap();
    (**h.project()).clone()
}

fn clips(p: &mut Project) -> &mut Vec<Clip> {
    &mut p.tracks.iter_mut().find(|t| t.kind == TrackKind::Video).unwrap().clips
}

/// Mean difference per channel, 0..=255.
fn apart(a: &ThumbImage, b: &ThumbImage) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let sum: u64 = a.rgba.iter().zip(&b.rgba).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    sum as f64 / (a.rgba.len() as f64 * 0.75)
}

/// The Mac's frames hold Rec.709 codes, which it shows with its gamma of 1.961; this engine's hold
/// sRGB. The same light, written the other way.
fn as_srgb(mut img: ThumbImage) -> ThumbImage {
    let table: Vec<u8> = (0..256).map(|v| (super::picture::to_srgb((v as f32 / 255.0).powf(1.961)) * 255.0).round() as u8).collect();
    for p in img.rgba.as_chunks_mut::<4>().0.iter_mut() {
        p[..3].iter_mut().for_each(|v| *v = table[usize::from(*v)]);
    }
    img
}

/// Compares many frames at once. With GENSHORTS_SHEET set, writes them next to each other there.
fn compare(name: &str, cases: Vec<(String, Project, i64)>, most: f64) {
    let mut rows = Vec::new();
    let mut bad = Vec::new();
    for (case, project, frame) in cases {
        let project = Arc::new(project);
        let mac = as_srgb(crate::render_frame(&project, frame, 640).unwrap());
        let pc = super::export::render_with(&mut Painter::on_cpu(), &project, frame, 640).unwrap();
        let off = apart(&mac, &pc);
        // The graphics card must draw what the processor does.
        let mut card = Painter::new();
        let near = if card.has_gpu() { apart(&super::export::render_with(&mut card, &project, frame, 640).unwrap(), &pc) } else { 0.0 };
        // Where there is no card, as on a build server, only the processor is checked.
        assert!(card.has_gpu() || std::env::var_os("GENSHORTS_CPU").is_some(), "{case}: the graphics card isn't used");
        println!("{name:12} {case:24} {off:6.2} {near:6.2}");
        if near > 1.0 {
            bad.push(format!("{case} on the graphics card: {near:.2}"));
        }
        if off > most {
            bad.push(format!("{case}: {off:.2}"));
        }
        rows.push((mac, pc));
    }
    if let Some(out) = std::env::var_os("GENSHORTS_SHEET") {
        let (w, h) = (rows[0].0.width, rows[0].0.height);
        let mut sheet = image::RgbaImage::new(w * rows.len() as u32, h * 2);
        for (i, (mac, pc)) in rows.into_iter().enumerate() {
            for (n, img) in [mac, pc].into_iter().enumerate() {
                let img = image::RgbaImage::from_raw(w, h, img.rgba).unwrap();
                image::imageops::replace(&mut sheet, &img, i64::from(w) * i as i64, i64::from(h) * n as i64);
            }
        }
        sheet.save(Path::new(&out).join(format!("{name}.png"))).unwrap();
    }
    assert!(bad.is_empty(), "too different from the Mac: {bad:?}");
}

#[test]
fn placing_matches_the_mac() {
    let mut cases = Vec::new();
    for fit in [Fit::Fill, Fit::Fit, Fit::BlurFit] {
        let mut p = project();
        let clip = &mut clips(&mut p)[1];
        if let ClipContent::Media { fit: f, .. } = &mut clip.content {
            *f = fit;
        }
        cases.push((format!("{fit:?}"), p, 20));
    }
    let mut p = project();
    let clip = &mut clips(&mut p)[0];
    let t = &mut clip.transform;
    (t.x, t.y, t.scale, t.rotation, t.opacity, t.corner_radius) = (0.1, -0.12, 0.55, 14.0, 0.8, 0.12);
    cases.push(("card".into(), p, 5));
    for (name, fit, layout) in [("half", Fit::Fill, Layout::Top), ("corner", Fit::Fill, Layout::BottomRight), ("framed blur", Fit::BlurFit, Layout::Framed), ("side whole", Fit::Fit, Layout::Left)] {
        let mut p = project();
        let canvas = p.canvas;
        let clip = &mut clips(&mut p)[0];
        clip.transform = layout.place(&canvas, layout.usual_size(&canvas), (0.2, 0.8), clip.transform);
        if let ClipContent::Media { fit: f, .. } = &mut clip.content {
            *f = fit;
        }
        cases.push((name.into(), p, 5));
    }
    // On its way from one place to the next.
    let mut p = project();
    let canvas = p.canvas;
    let clip = &mut clips(&mut p)[1];
    clip.transform = Layout::TopLeft.place(&canvas, 0.4, (0.5, 0.5), clip.transform);
    clip.glide = 12;
    let start = clip.start;
    cases.push(("gliding".into(), p, start + 5));
    // A drawing half way through its movement.
    let mut p = project();
    let path = std::env::temp_dir().join(format!("genshorts-placing-{}.svg", std::process::id()));
    std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400"><rect width="400" height="400" rx="40" fill="#224488"/><rect data-in="grow-x 0 1" x="40" y="150" width="320" height="100" fill="#ffcc00"/><circle data-in="pop 0 0.6" cx="200" cy="80" r="40" fill="#ffffff" opacity="0.7"/></svg>"##).unwrap();
    p.assets.push(Asset { id: "drawn".into(), kind: AssetKind::Image, path: path.clone(), width: 400, height: 400, ..p.assets[0].clone() });
    if let ClipContent::Media { asset, source_in, .. } = &mut clips(&mut p)[0].content {
        (*asset, *source_in) = ("drawn".into(), 0.0);
    }
    cases.push(("drawing".into(), p, 7));
    for motion in [Motion::ZoomIn, Motion::PanLeft, Motion::PunchIn, Motion::PopIn, Motion::SlideInUp, Motion::Float] {
        let mut p = project();
        clips(&mut p)[0].motion = motion;
        cases.push((format!("{motion:?}"), p, 4));
    }
    compare("placing", cases, 1.5);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn colours_match_the_mac() {
    let n = ColorAdjust::default();
    let all = [
        ("exposure", ColorAdjust { exposure: 0.3, ..n }),
        ("contrast", ColorAdjust { contrast: 0.4, ..n }),
        ("low contrast", ColorAdjust { contrast: -0.4, ..n }),
        ("saturation", ColorAdjust { saturation: 0.5, ..n }),
        ("grey", ColorAdjust { saturation: -1.0, ..n }),
        ("warm", ColorAdjust { temperature: 0.5, ..n }),
        ("cool", ColorAdjust { temperature: -0.5, ..n }),
        ("tint", ColorAdjust { tint: 0.5, ..n }),
        ("tint back", ColorAdjust { tint: -0.5, ..n }),
        ("shadows up", ColorAdjust { shadows: 0.6, ..n }),
        ("shadows down", ColorAdjust { shadows: -0.6, ..n }),
        ("highlights up", ColorAdjust { highlights: 0.6, ..n }),
        ("highlights down", ColorAdjust { highlights: -0.6, ..n }),
        ("vignette", ColorAdjust { vignette: 0.7, ..n }),
        ("grain", ColorAdjust { grain: 0.8, ..n }),
    ];
    let cases = all.map(|(name, color)| {
        let mut p = project();
        clips(&mut p)[0].color = color;
        (name.to_string(), p, 5)
    });
    compare("colours", cases.into(), 4.5);
}

#[test]
fn effects_match_the_mac() {
    use EffectKind::*;
    let cases = [Shake, Pulse, Glow, Blur, FocusIn, RgbSplit, LightLeak, Flicker, Mirror, Pixelate].map(|kind| {
        let mut p = project();
        clips(&mut p)[0].effects = vec![Effect { kind, amount: 0.7 }];
        (format!("{kind:?}"), p, 4)
    });
    compare("effects", cases.into(), 4.0);
}

#[test]
fn transitions_match_the_mac() {
    use TransitionKind::*;
    let kinds = [Crossfade, DipToBlack, Flash, SlideLeft, SlideRight, SlideUp, SlideDown, Spin, Blur, Glitch, Circle, Zoom, Whip];
    let cases = kinds.map(|kind| {
        let mut p = project();
        clips(&mut p)[1].transition = Some(Transition { kind, frames: 12 });
        (format!("{kind:?}"), p, 13)
    });
    compare("transitions", cases.into(), 5.0);
}

#[test]
fn solo_flash_and_solo_transitions_match_the_mac() {
    let mut cases = Vec::new();
    for kind in [TransitionKind::Flash, TransitionKind::DipToBlack, TransitionKind::Zoom] {
        let mut p = project();
        clips(&mut p)[0].transition = Some(Transition { kind, frames: 12 });
        cases.push((format!("solo {kind:?}"), p, 2));
    }
    compare("solo", cases, 5.0);
}

#[test]
fn sound_transition_window_respects_short_clips() {
    let mut p = project();
    p.assets.push(Asset { id: "a_snd".into(), ..tone("a_snd.wav", 440.0, 2.0) });
    p.assets.push(Asset { id: "b_snd".into(), ..tone("b_snd.wav", 660.0, 2.0) });
    p.assets.push(Asset { id: "c_snd".into(), ..tone("c_snd.wav", 880.0, 2.0) });
    let v1 = p.tracks.iter_mut().find(|t| t.kind == TrackKind::Video).unwrap();
    v1.clips.clear();
    let mk = |id: &str, asset: &str, start, dur, tr| Clip {
        id: id.into(),
        start,
        duration: dur,
        content: ClipContent::Media { asset: asset.into(), source_in: 0.5, speed: 1.0, fit: Fit::Fill },
        transform: Default::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: tr,
        motion: Motion::None,
        color: ColorAdjust::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    };
    v1.clips.push(mk("c1", "a_snd", 0, 30, None));
    v1.clips.push(mk("c2", "b_snd", 30, 10, Some(Transition { kind: TransitionKind::Crossfade, frames: 20 })));
    v1.clips.push(mk("c3", "c_snd", 40, 30, Some(Transition { kind: TransitionKind::Crossfade, frames: 20 })));
    let segs = super::sound::segments(&p);
    assert_eq!(segs.len(), 3);
    // Clip c2 is 10 frames (1/3s) at 30 fps. Both cuts reach 5 frames (1/6s) into c2,
    // so c2 starts at 25/30 and ends at 45/30, and fade_in + fade_out = 10/30 + 10/30 = 20/30.
    let c2 = &segs[1];
    assert!((c2.start - 25.0 / 30.0).abs() < 1e-6, "c2 start {}", c2.start);
    assert!((c2.end - 45.0 / 30.0).abs() < 1e-6, "c2 end {}", c2.end);
}

fn title(style: TextStyle, text: &str) -> Project {
    let mut p = project();
    let mut h = History::new(p.clone());
    h.apply("title", &[EditCommand::AddText { text: text.into(), at: 0, duration: 30, track: None, style: None }]).unwrap();
    p = (**h.project()).clone();
    for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Text) {
        for c in &mut t.clips {
            if let ClipContent::Text { style: s, .. } = &mut c.content {
                *s = TextStyle { x: 0.5, y: 0.5, max_width: 0.85, ..style.clone() };
            }
        }
    }
    p
}

fn tilted(style: TextStyle, degrees: f32, behind: bool) -> Project {
    let mut p = title(style, "Tilted card");
    for c in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Text).flat_map(|t| &mut t.clips) {
        c.transform.rotation = degrees;
        c.behind = behind;
    }
    p
}

#[test]
fn a_title_can_tilt() {
    let s = TextStyle { font: "Helvetica Neue".into(), weight: 700, size: 90.0, animation: TextAnimation::None, ..Default::default() };
    let draw = |degrees| crate::render_frame(&std::sync::Arc::new(tilted(s.clone(), degrees, false)), 15, 640).unwrap();
    let flat = draw(0.0);
    assert!(apart(&flat, &draw(20.0)) > 1.0);
    assert!(apart(&flat, &draw(360.0)) < 0.5);
}

#[test]
fn titles_match_the_mac() {
    let s = TextStyle { font: "Helvetica Neue".into(), weight: 700, size: 90.0, animation: TextAnimation::None, ..Default::default() };
    let black = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    let cases = vec![
        ("plain".into(), title(TextStyle { shadow_blur: 0.0, shadow_y: 0.0, stroke_width: 0.0, ..s.clone() }, "Two days in the hills"), 15),
        ("outline".into(), title(TextStyle { font: "Avenir Next".into(), weight: 800, stroke_width: 8.0, stroke_color: black, ..s.clone() }, "BIG NEWS today"), 15),
        ("shadow".into(), title(TextStyle { font: "Georgia".into(), italic: true, shadow_blur: 24.0, shadow_y: 8.0, shadow_color: black, ..s.clone() }, "Softly said"), 15),
        ("box".into(), title(TextStyle { background: Some(Rgba { a: 0.7, ..black }), background_padding: 30.0, background_radius: 20.0, size: 70.0, ..s.clone() }, "One line and then another line"), 15),
        ("emoji".into(), title(TextStyle { font: "Futura".into(), ..s.clone() }, "Chai ☕ time 🎉"), 15),
        ("hindi".into(), title(TextStyle { ..s.clone() }, "नमस्ते दोस्तों"), 15),
        ("spaced".into(), title(TextStyle { letter_spacing: 12.0, uppercase: true, align: genshorts_core::Align::Left, size: 60.0, ..s.clone() }, "left aligned words"), 15),
        ("popping".into(), title(TextStyle { animation: TextAnimation::Pop, ..s.clone() }, "Pop goes it"), 3),
        ("typing".into(), title(TextStyle { animation: TextAnimation::Typewriter, ..s.clone() }, "Typed out words"), 8),
        ("tilted".into(), tilted(TextStyle { background: Some(black), background_padding: 30.0, ..s.clone() }, -8.0, false), 15),
        ("upright side".into(), tilted(s.clone(), 90.0, false), 15),
        // Nobody is in these pictures, so nothing covers the words.
        ("behind nobody".into(), tilted(s, 0.0, true), 15),
    ];
    compare("titles", cases, 3.0);
}

#[test]
fn captions_mark_the_spoken_word() {
    let word = |text: &str, start, end| CaptionWord { text: text.into(), start, end, asset: String::new(), index: 0, clip: String::new() };
    let cue = CaptionCue { start: 0, end: 60, words: vec![word("make", 0, 15), word("it", 15, 30), word("count", 30, 60)] };
    let draw = |highlight, frame| {
        let style = TextStyle { highlight, font: "Helvetica Neue".into(), highlight_color: Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, color: Rgba::WHITE, animation: TextAnimation::None, x: 0.5, y: 0.5, size: 90.0, ..Default::default() };
        let placed = super::words::Words::default().caption((720, 720), &cue, &style, frame, 30.0).unwrap();
        let mut cpu = super::cpu::Cpu::default();
        cpu.start((720, 720));
        let all = cpu.filled([0.0, 0.0, 0.0, 1.0]);
        cpu.words(all, &placed).to_bytes()
    };
    // Where the red is, left to right.
    let red = |img: &ThumbImage| {
        let at: Vec<usize> = img.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[0] > 200 && p[1] < 60).map(|(i, _)| i % 720).collect();
        at.iter().sum::<usize>() as f64 / at.len().max(1) as f64
    };
    for highlight in [Highlight::Color, Highlight::Box, Highlight::Pop] {
        let (first, last) = (red(&draw(highlight, 5)), red(&draw(highlight, 40)));
        assert!(first > 0.0 && last > first + 100.0, "{highlight:?}: {first} {last}");
    }
}

#[derive(Default)]
struct Collected {
    pictures: usize,
    sound: Vec<Stereo>,
}

struct Collect(Arc<Mutex<Collected>>);

impl Sink for Collect {
    fn picture(&mut self, nv12: &[u8]) -> Result<()> {
        assert_eq!(nv12.len(), 180 * 320 * 3 / 2);
        self.0.lock().unwrap().pictures += 1;
        Ok(())
    }

    fn sound(&mut self, samples: &[Stereo]) -> Result<()> {
        self.0.lock().unwrap().sound.extend_from_slice(samples);
        Ok(())
    }
}

fn tone(name: &str, hz: f32, seconds: f32) -> Asset {
    let path = folder().join(name);
    let samples: Vec<[f32; 2]> = (0..(48_000.0 * seconds) as usize).map(|i| [(i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 0.5; 2]).collect();
    write_wav(&path, &samples);
    Asset { kind: AssetKind::Audio, duration: f64::from(seconds), has_audio: true, ..asset("tone", path, 0, 0) }
}

fn write_wav(path: &Path, samples: &[Stereo]) {
    let data: Vec<u8> = samples.iter().flatten().flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(192_000u32.to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    std::fs::write(path, wav).unwrap();
}

fn pitch(sound: &[Stereo]) -> f64 {
    let crossings = sound.windows(2).filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0).count();
    crossings as f64 * 48_000.0 / sound.len() as f64
}

fn level(sound: &[Stereo]) -> f32 {
    (sound.iter().map(|s| s[0] * s[0]).sum::<f32>() / sound.len().max(1) as f32).sqrt()
}

fn with_tone() -> Project {
    let mut p = project();
    p.assets.push(tone("tone.wav", 440.0, 3.0));
    p.style.music_volume = 1.0;
    let mut h = History::new(p);
    h.apply("sound", &[EditCommand::AddClip { asset: "tone".into(), track: Some("a1".into()), at: Some(6), source_in: 1.0, source_out: Some(1.8), fit: None }]).unwrap();
    (**h.project()).clone()
}

#[test]
fn an_export_has_every_frame_and_its_sound() {
    let mut p = with_tone();
    for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
        (t.clips[0].volume, t.clips[0].fade_out) = (0.5, 12);
    }
    let p = Arc::new(p);
    let got = Arc::new(Mutex::new(Collected::default()));
    let format = Format { width: 180, height: 320, fps: 30, hevc: false, bitrate: 1_000_000, sound: true };
    let sink = got.clone();
    super::export::write(&p, format, &move || Ok(Collect(sink.clone())), &|_| Ok(()), &|_| {}, &CancelToken::default()).unwrap();
    let got = got.lock().unwrap();
    assert_eq!(got.pictures as i64, p.duration());
    assert_eq!(got.sound.len() as i64, p.duration() * 1600);
    let part = |from: f64, to: f64| &got.sound[(from * 48_000.0) as usize..(to * 48_000.0) as usize];
    assert_eq!(level(part(0.0, 0.19)), 0.0, "silent before the clip");
    // Half the volume of a tone at half of full scale.
    assert!((level(part(0.25, 0.5)) - 0.177).abs() < 0.004, "{}", level(part(0.25, 0.5)));
    assert!((pitch(part(0.25, 0.5)) - 440.0).abs() < 5.0);
    assert!(level(part(0.9, 0.99)) < 0.05, "fades out");
}

#[test]
fn faster_sound_keeps_its_pitch() {
    let sound: Vec<Stereo> = (0..96_000).map(|i| [(i as f32 * 300.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5; 2]).collect();
    for speed in [0.5, 1.5, 2.0] {
        let len = (90_000.0 / speed) as usize;
        let out = stretch(&sound, speed, 48_000.0, len);
        assert_eq!(out.len(), len);
        assert!((pitch(&out) - 300.0).abs() < 6.0, "x{speed}: {}", pitch(&out));
        assert!((level(&out[4800..len - 4800]) - 0.354).abs() < 0.04, "x{speed}: {}", level(&out[4800..len - 4800]));
    }
}

#[test]
fn reading_a_video_matches_the_mac() {
    // The Mac writes a real video with sound; both engines then measure it.
    let video = folder().join("made.mp4");
    let settings = crate::ExportSettings { short_side: 360, ..Default::default() };
    crate::export(&Arc::new(with_tone()), &video, &settings, &|_| {}, &CancelToken::default()).unwrap();
    let (mac, pc) = (crate::waveform(&video, 50).unwrap(), super::waveform(&video, 50).unwrap());
    let start = |w: &[f32]| w.iter().position(|v| *v > 0.2).unwrap() as i64;
    assert!((start(&mac) - start(&pc)).abs() <= 2, "{} {}", start(&mac), start(&pc));
    assert!((mac.len() as i64 - pc.len() as i64).abs() <= 4, "{} {}", mac.len(), pc.len());

    let info = super::probe(&video).unwrap();
    let mut p = project();
    let own = Asset { kind: AssetKind::Video, duration: info.duration, fps: info.fps, has_audio: true, ..asset("v", video, info.width, info.height) };
    p.assets.push(own);
    p.tracks.iter_mut().for_each(|t| t.clips.clear());
    let mut h = History::new(p);
    h.apply("add", &[EditCommand::AddClip { asset: "v".into(), track: Some("v1".into()), at: Some(0), source_in: 0.0, source_out: None, fit: Some(Fit::Fill) }]).unwrap();
    let p = (**h.project()).clone();
    compare("video", vec![("first shot".into(), p.clone(), 3), ("second shot".into(), p.clone(), 20)], 2.5);

    let mut mixer = Mixer::new(&p, 44_100);
    let mut out = vec![[0.0; 2]; 44_100 / 4];
    mixer.fill(44_100 * 3 / 10, &mut out);
    assert!((level(&out) - 0.354).abs() < 0.03, "{}", level(&out));
}

#[test]
fn video_colours_survive_both_ways() {
    let mut rgba = Vec::new();
    for i in 0..64 * 48 {
        let (x, y) = (i % 64 / 8, i / 64 / 8);
        rgba.extend([(x * 36) as u8, (y * 50) as u8, 255 - (x * 30) as u8, 255]);
    }
    let pic = ThumbImage { width: 64, height: 48, rgba };
    let bytes = super::picture::to_nv12(&pic);
    let (luma, chroma) = bytes.split_at(64 * 48);
    let nv12 = super::picture::Nv12 { w: 64, h: 48, bt601: false, full_range: false, turns: 0 };
    assert!(apart(&nv12.to_picture(luma, chroma, 1), &pic) < 1.5);
    let turned = super::picture::Nv12 { turns: 1, ..nv12 }.to_picture(luma, chroma, 2);
    assert_eq!((turned.width, turned.height), (24, 32));
    // Turned clockwise, the top left corner of the frame is at the top right.
    let corner = &turned.rgba[22 * 4..23 * 4];
    assert!(corner[0] < 12 && corner[1] < 12 && corner[2] > 240, "{corner:?}");
}

#[test]
fn a_camcorders_picture_is_stretched_to_its_shape() {
    // Four columns, dark to light, and a second row the other way around.
    let grey = |v: u8| [v, v, v, 255];
    let rgba = [0, 80, 160, 240, 240, 160, 80, 0].map(grey).concat();
    let wide = super::picture::widened(&ThumbImage { width: 4, height: 2, rgba }, 8);
    assert_eq!((wide.width, wide.height, wide.rgba.len()), (8, 2, 64));
    let row = |y: usize| wide.rgba[y * 32..][..32].iter().step_by(4).copied().collect::<Vec<_>>();
    assert_eq!(row(0), [0, 20, 60, 100, 140, 180, 220, 240]);
    assert_eq!(row(1), row(0).into_iter().rev().collect::<Vec<_>>());
    assert!(wide.rgba.iter().skip(3).step_by(4).all(|a| *a == 255));
}

#[test]
fn a_video_has_the_same_colours_whichever_way_it_lies_and_however_small() {
    // 76 by 40: made smaller, its rows don't fill whole groups of 16.
    let (w, h) = (76usize, 40usize);
    let some = |i: usize, k: usize| (((i * k + i / w * 31) * 2_654_435_761) >> 9) as u8;
    let luma: Vec<u8> = (0..w * h).map(|i| some(i, 7)).collect();
    let chroma: Vec<u8> = (0..w * h / 2).map(|i| some(i, 3)).collect();
    for (bt601, full_range) in [(false, false), (true, true)] {
        let (kr, kb) = if bt601 { (0.299, 0.114) } else { (0.2126, 0.0722) };
        // One pixel worked out from what the standard says.
        let px = |x: usize, y: usize, n: usize| -> [f64; 3] {
            let l = (0..n * n).map(|i| f64::from(luma[(y * n + i / n) * w + x * n + i % n])).sum::<f64>() / (n * n) as f64;
            let c = y * n / 2 * w + x * n / 2 * 2;
            let (u, v) = (f64::from(chroma[c]) - 128.0, f64::from(chroma[c + 1]) - 128.0);
            let (l, u, v) = if full_range { (l / 255.0, u / 255.0, v / 255.0) } else { ((l - 16.0) / 219.0, u / 224.0, v / 224.0) };
            let (r, b) = (l + 2.0 * (1.0 - kr) * v, l + 2.0 * (1.0 - kb) * u);
            [r, (l - kr * r - kb * b) / (1.0 - kr - kb), b].map(|v| v.clamp(0.0, 1.0) * 255.0)
        };
        for (turns, n) in (0..4u8).flat_map(|t| [1, 2, 4].map(|n| (t, n))) {
            let got = super::picture::Nv12 { w, h, bt601, full_range, turns }.to_picture(&luma, &chroma, n);
            let (sw, sh) = (w / n, h / n);
            assert_eq!((got.width as usize, got.height as usize), if turns % 2 == 1 { (sh, sw) } else { (sw, sh) });
            for (i, p) in got.rgba.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % got.width as usize, i / got.width as usize);
                let (x, y) = [(x, y), (y, sh - 1 - x.min(sh - 1)), (sw - 1 - x.min(sw - 1), sh - 1 - y.min(sh - 1)), (sw - 1 - y.min(sw - 1), x)][usize::from(turns)];
                let wanted = px(x, y, n);
                assert!((0..3).all(|c| (f64::from(p[c]) - wanted[c]).abs() < 1.01) && p[3] == 255, "turned {turns}, 1/{n}, at {x} {y}: {p:?} {wanted:?}");
            }
        }
    }
}

#[test]
fn drawing_several_things_at_once_stays_on_the_graphics_card() {
    if !Painter::new().has_gpu() {
        return;
    }
    // As when the preview plays during an export, and the AI looks at some frames too.
    let project = project();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                let (mut painter, mut reels) = (Painter::new(), super::reels::Reels::new((90, 160)));
                for n in 0..150 {
                    painter.frame(&project, n % 30, (90, 160), &[], &mut reels);
                    assert!(painter.has_gpu(), "given up at frame {n}");
                }
            });
        }
    });
}

#[test]
fn the_player_plays_in_time_and_stops_at_the_end() {
    let mut p = project();
    // Without sound it keeps its own time, so this works on a machine without speakers.
    p.tracks.retain(|t| t.kind != TrackKind::Audio);
    let seen: Arc<Mutex<Vec<i64>>> = Arc::default();
    let s = seen.clone();
    let player = super::PreviewPlayer::new(Arc::new(move |f| s.lock().unwrap().push(f.frame)));
    let last = p.duration() - 1;
    player.set_preview_size(320);
    player.set_project(Arc::new(p));
    player.seek(10);
    let until = |done: &dyn Fn() -> bool| {
        let start = std::time::Instant::now();
        while !done() && start.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(done());
    };
    until(&|| seen.lock().unwrap().last() == Some(&10));
    let start = std::time::Instant::now();
    player.play();
    until(&|| !player.is_playing());
    let took = start.elapsed().as_secs_f64();
    let wanted = (last - 10) as f64 / 30.0;
    assert!(took >= wanted - 0.05 && took < wanted + 1.5, "{took}");
    until(&|| seen.lock().unwrap().last() == Some(&last));
    let seen = seen.lock().unwrap();
    assert!(seen.windows(2).all(|w| w[0] <= w[1] || w[0] == 0), "{seen:?}");
    assert_eq!(player.position(), last);
}

/// `cargo test -p genshorts-media --lib how_fast -- --ignored --nocapture`
#[test]
#[ignore]
fn how_fast() {
    let mut p = title(TextStyle::default(), "How fast is it");
    clips(&mut p)[0].effects = vec![Effect { kind: EffectKind::Glow, amount: 0.6 }];
    clips(&mut p)[1].transition = Some(Transition { kind: TransitionKind::Blur, frames: 10 });
    (p.canvas.width, p.canvas.height) = (1080, 1920);
    let p = Arc::new(p);
    for (name, mut painter) in [("card", Painter::new()), ("processor", Painter::on_cpu())] {
        let mut reels = super::reels::Reels::new((1080, 1920));
        painter.frame(&p, 0, (1080, 1920), &[], &mut reels);
        let start = std::time::Instant::now();
        for frame in 0..30 {
            painter.frame(&p, frame, (1080, 1920), &[], &mut reels);
        }
        println!("{name}: {:.1} ms a frame", start.elapsed().as_secs_f64() * 1000.0 / 30.0);
    }
}

/// What an export sounds like, from the Mac's engine and from this one.
fn exported(p: &Project, name: &str) -> [Vec<Stereo>; 2] {
    let p = Arc::new(p.clone());
    let out = folder().join(name);
    let settings = crate::ExportSettings { short_side: 180, ..Default::default() };
    crate::export(&p, &out, &settings, &|_| {}, &CancelToken::default()).unwrap();
    let mut mac = Vec::new();
    crate::analysis::hear(&out, 0.0, 60.0, &mut |rate, sound| {
        assert_eq!(rate, 48_000);
        mac.extend_from_slice(sound);
    })
    .unwrap();
    let got = Arc::new(Mutex::new(Collected::default()));
    let format = Format { width: 180, height: 320, fps: 30, hevc: false, bitrate: 1_000_000, sound: true };
    let sink = got.clone();
    super::export::write(&p, format, &move || Ok(Collect(sink.clone())), &|_| Ok(()), &|_| {}, &CancelToken::default()).unwrap();
    let own = std::mem::take(&mut got.lock().unwrap().sound);
    [mac, own]
}

#[test]
fn music_in_a_very_short_video_is_levelled_and_effects_are_not() {
    let mut p = project();
    p.assets.push(Asset { id: "song".into(), ..tone("short-song.wav", 1000.0, 3.0) });
    p.assets.push(Asset { id: "pop".into(), ..tone("short-pop.wav", 600.0, 0.5) });
    let mut h = History::new(p);
    let add = |asset: &str, at| EditCommand::AddClip { asset: asset.into(), track: Some("a1".into()), at: Some(at), source_in: 0.0, source_out: None, fit: None };
    h.apply("sound", &[add("song", 0), add("pop", 90)]).unwrap();
    let (edits, found) = crate::loudness::level(h.project(), crate::loudness::Levels::default()).unwrap();
    assert_eq!(found.iter().map(|m| (m.asset.as_str(), m.part)).collect::<Vec<_>>(), [("song", crate::loudness::Part::Music)]);
    assert_eq!(edits.len(), 1);
}

#[test]
fn levelled_sound_is_as_loud_as_asked_and_ducks_for_speech() {
    let lufs = |sound: &[Stereo], from: f64, to: f64| {
        let mut m = crate::loudness::Meter::default();
        m.hear(48_000, &sound[(from * 48_000.0) as usize..(to * 48_000.0) as usize]);
        m.lufs().unwrap_or(-99.0)
    };
    let mut p = project();
    let words = vec![genshorts_core::Word { text: "hello".into(), start: 2.0, end: 4.0 }];
    p.assets.push(Asset { id: "talk".into(), transcript: Some(genshorts_core::Transcript { locale: "en".into(), words }), ..tone("talk.wav", 300.0, 10.0) });
    p.assets.push(Asset { id: "song".into(), ..tone("song.wav", 1000.0, 10.0) });
    p.style.music_volume = 0.25;
    let mut h = History::new(p);
    let add = |asset: &str, track: &str| EditCommand::AddClip { asset: asset.into(), track: Some(track.into()), at: Some(0), source_in: 0.0, source_out: None, fit: None };
    let made = h.apply("sound", &[EditCommand::AddTrack { kind: TrackKind::Audio, name: None, below: false }, add("talk", "a1")]).unwrap();
    let (track, talk) = (made[0].created[0].clone(), made[1].created[0].clone());
    let song = h.apply("song", &[add("song", &track)]).unwrap()[0].created[0].clone();

    let want = crate::loudness::Levels::default();
    let (edits, found) = crate::loudness::level(h.project(), want).unwrap();
    assert_eq!(found.iter().map(|m| (m.asset.as_str(), m.part)).collect::<Vec<_>>().len(), 2, "{found:?}");
    h.apply("level", &edits).unwrap();
    // Done once, there is nothing left to do.
    assert!(crate::loudness::level(h.project(), want).unwrap().0.is_empty());

    // Too quiet to hear, but not off: a voice that is off doesn't turn the music down.
    let only = |clip: &str| {
        let mut p = (**h.project()).clone();
        p.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| c.id != clip && [&talk, &song].contains(&&c.id)).for_each(|c| c.volume = 1e-5);
        p
    };
    for sound in exported(&only(&talk), "voice.mp4") {
        assert!((lufs(&sound, 1.0, 9.0) + 14.0).abs() < 0.5, "voice {}", lufs(&sound, 1.0, 9.0));
    }
    for sound in exported(&only(&song), "music.mp4") {
        let (under, between) = (lufs(&sound, 2.2, 3.8), lufs(&sound, 5.0, 9.0));
        assert!((under + 32.0).abs() < 0.6 && (between + 24.0).abs() < 0.6, "music {under} {between}");
    }
    let mut loud = (**h.project()).clone();
    loud.style.music_volume = 4.0;
    loud.tracks.iter_mut().flat_map(|t| &mut t.clips).for_each(|c| (c.volume, c.duck) = (4.0, 0.0));
    for sound in exported(&loud, "loud.mp4") {
        let peak = sound.iter().flatten().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.7 && peak < 0.95, "peak {peak}");
    }
}

#[test]
fn a_drawing_lies_over_the_shot_as_on_the_mac() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 120"><rect x="5" y="5" width="190" height="110" rx="20" fill="#C6FF1A"/><circle cx="100" cy="60" r="35" fill="#101010" fill-opacity="0.6"/></svg>"##;
    let g = crate::graphic::draw_svg(svg, 800, &[]).unwrap();
    let path = folder().join("card.png");
    std::fs::write(&path, &g.png).unwrap();
    let mut p = project();
    p.assets.push(asset("card", path, g.width, g.height));
    let mut h = History::new(p);
    let over = h.apply("track", &[EditCommand::AddTrack { kind: TrackKind::Video, name: None, below: false }]).unwrap()[0].created[0].clone();
    h.apply("card", &[EditCommand::AddClip { asset: "card".into(), track: Some(over.clone()), at: Some(0), source_in: 0.0, source_out: Some(1.0), fit: Some(Fit::Fit) }]).unwrap();
    let mut p = (**h.project()).clone();
    let bare = { let mut p = p.clone(); p.tracks.iter_mut().filter(|t| t.id == over).for_each(|t| t.hidden = true); p };
    let card = p.tracks.iter_mut().find(|t| t.id == over).and_then(|t| t.clips.first_mut()).unwrap();
    (card.transform.scale, card.transform.rotation) = (0.6, -6.0);
    // The corners of the picture are clear: the shot shows there.
    let draw = |p: &Project| crate::render_frame(&Arc::new(p.clone()), 8, 640).unwrap();
    let (with, without) = (draw(&p), draw(&bare));
    let at = |img: &ThumbImage, x: usize, y: usize| img.rgba[(y * img.width as usize + x) * 4..][..3].to_vec();
    assert_eq!(at(&with, 180, 150), at(&without, 180, 150));
    assert_ne!(at(&with, 100, 320), at(&without, 100, 320));
    let mut behind = p.clone();
    behind.tracks.iter_mut().filter(|t| t.id == over).flat_map(|t| &mut t.clips).for_each(|c| c.behind = true);
    compare("drawings", vec![("card".into(), p, 8), ("behind".into(), behind, 8)], 3.0);
}
