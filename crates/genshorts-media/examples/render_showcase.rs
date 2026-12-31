//! Visual inspection & performance benchmark tool for Genshorts's renderer.
//! Writes PNGs to `target/render_showcase/` so we can inspect every transition, fit mode,
//! color grade, text style, emoji, animation, and all 5 caption highlight modes.
use genshorts_core::{
    Align, Asset, AssetKind, Canvas, Clip, ClipContent, ColorAdjust, Fit, Highlight, Motion,
    Project, Rgba, TextAnimation, TextStyle, Transform, Transition, TransitionKind,
};
use genshorts_media::render::{ExportCodec, ExportSettings, PreviewPlayer, export, render_png};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples")
        .join(name)
}

fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/render_showcase");
    std::fs::create_dir_all(&d).expect("mkdir showcase");
    d
}

fn save_png(dir: &std::path::Path, name: &str, bytes: &[u8]) {
    let p = dir.join(name);
    std::fs::write(&p, bytes).expect("write png");
    println!("wrote {}", p.display());
}

fn main() {
    let dir = out_dir();
    let talk = sample("talk.mp4");
    let broll = sample("broll.mp4");
    let outro = sample("outro.mov");
    let rotated = sample("rotated.mp4");
    let music = sample("music.m4a");
    let still = sample("still.png");

    // 1. Fit modes + rotated orientation.
    for (label, path, fit, w, h) in [
        ("fit_fill", &talk, Fit::Fill, 1920, 1080),
        ("fit_fit", &talk, Fit::Fit, 1920, 1080),
        ("fit_blurfit", &talk, Fit::BlurFit, 1920, 1080),
        ("rotated_upright", &rotated, Fit::Fit, 1080, 1920),
    ] {
        let mut p = Project::default();
        p.assets.push(Asset {
            id: "a1".into(),
            path: path.clone(),
            name: label.into(),
            kind: AssetKind::Video,
            duration: 4.0,
            width: w,
            height: h,
            fps: 30.0,
            has_audio: false,
            transcript: None, credit: None,
        });
        p.tracks[0].clips.push(Clip {
            id: "c1".into(),
            start: 0,
            duration: 90,
            content: ClipContent::Media { asset: "a1".into(), source_in: 1.0, speed: 1.0, fit },
            transform: Transform::default(),
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transition: None,
            motion: Motion::None,
            color: ColorAdjust::default(),
            effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        let png = render_png(&Arc::new(p), 30, 640).expect(label);
        save_png(&dir, &format!("{label}.png"), &png);
    }

    // 2. Every transition at midpoint (using talk -> broll).
    for (label, kind) in [
        ("tr_crossfade", TransitionKind::Crossfade),
        ("tr_diptoblack", TransitionKind::DipToBlack),
        ("tr_flash", TransitionKind::Flash),
        ("tr_slideleft", TransitionKind::SlideLeft),
        ("tr_slideup", TransitionKind::SlideUp),
        ("tr_zoom", TransitionKind::Zoom),
        ("tr_whip", TransitionKind::Whip),
    ] {
        let mut p = Project::default();
        p.assets.push(Asset {
            id: "a1".into(), path: talk.clone(), name: "talk".into(), kind: AssetKind::Video,
            duration: 15.0, width: 1920, height: 1080, fps: 30.0, has_audio: true, transcript: None, credit: None,
        });
        p.assets.push(Asset {
            id: "a2".into(), path: broll.clone(), name: "broll".into(), kind: AssetKind::Video,
            duration: 4.0, width: 1920, height: 1080, fps: 30.0, has_audio: false, transcript: None, credit: None,
        });
        p.tracks[0].clips.push(Clip {
            id: "c1".into(), start: 0, duration: 60,
            content: ClipContent::Media { asset: "a1".into(), source_in: 2.0, speed: 1.0, fit: Fit::BlurFit },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        p.tracks[0].clips.push(Clip {
            id: "c2".into(), start: 60, duration: 60,
            content: ClipContent::Media { asset: "a2".into(), source_in: 1.0, speed: 1.0, fit: Fit::Fill },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: Some(Transition { kind, frames: 20 }), motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        let png = render_png(&Arc::new(p), 59, 640).expect(label);
        save_png(&dir, &format!("{label}.png"), &png);
    }

    // 3. Text styles showcase + Color Grade + Still PiP with corner radius.
    {
        let mut p = Project::default();
        p.assets.push(Asset {
            id: "a1".into(), path: talk.clone(), name: "talk".into(), kind: AssetKind::Video,
            duration: 15.0, width: 1920, height: 1080, fps: 30.0, has_audio: true, transcript: None, credit: None,
        });
        p.assets.push(Asset {
            id: "img".into(), path: still.clone(), name: "still".into(), kind: AssetKind::Image,
            duration: 0.0, width: 1200, height: 1500, fps: 0.0, has_audio: false, transcript: None, credit: None,
        });
        p.style.grade = ColorAdjust {
            exposure: 0.12, contrast: 0.25, saturation: 0.18, temperature: 0.35, tint: 0.05,
            highlights: -0.2, shadows: 0.25, vignette: 0.45, grain: 0.35,
        };
        p.tracks[0].clips.push(Clip {
            id: "c1".into(), start: 0, duration: 90,
            content: ClipContent::Media { asset: "a1".into(), source_in: 2.0, speed: 1.0, fit: Fit::BlurFit },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: None, motion: Motion::ZoomIn, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        // PiP card with rounded corners.
        p.tracks[1].clips.push(Clip {
            id: "pip".into(), start: 0, duration: 90,
            content: ClipContent::Media { asset: "img".into(), source_in: 0.0, speed: 1.0, fit: Fit::Fit },
            transform: Transform { x: 0.30, y: -0.28, scale: 0.32, rotation: 4.0, opacity: 1.0, corner_radius: 0.08, ..Default::default() },
            volume: 1.0, fade_in: 0, fade_out: 0, transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        // Bold outer-stroke title with emoji.
        p.tracks[2].clips.push(Clip {
            id: "t1".into(), start: 0, duration: 90,
            content: ClipContent::Text {
                text: "Ship Fast in Rust".into(),
                style: TextStyle {
                    font: "Helvetica Neue".into(), weight: 900, size: 108.0,
                    color: Rgba::WHITE, uppercase: true, stroke_color: Rgba::BLACK, stroke_width: 8.0,
                    shadow_color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.55 }, shadow_blur: 18.0, shadow_y: 6.0,
                    y: 0.18, animation: TextAnimation::None, ..TextStyle::default()
                },
            },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        // Rounded pill per-line box with italic & tracking.
        p.tracks[2].clips.push(Clip {
            id: "t2".into(), start: 0, duration: 90,
            content: ClipContent::Text {
                text: "Zero ffmpeg.\nPure Apple frameworks 🔥".into(),
                style: TextStyle {
                    font: "Avenir Next".into(), weight: 700, italic: true, size: 64.0,
                    color: Rgba::WHITE, letter_spacing: 1.5, line_height: 1.25, align: Align::Center,
                    background: Some(Rgba { r: 0.08, g: 0.08, b: 0.12, a: 0.88 }),
                    background_padding: 26.0, background_radius: 22.0,
                    y: 0.72, animation: TextAnimation::None, ..TextStyle::default()
                },
            },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        let png = render_png(&Arc::new(p), 30, 960).expect("text_grade_pip");
        save_png(&dir, "text_grade_pip.png", &png);
    }

    // 4. All 5 Caption Highlight modes rendered via real `caption_cues`.
    for (label, mode) in [
        ("cap_none", Highlight::None),
        ("cap_color", Highlight::Color),
        ("cap_box", Highlight::Box),
        ("cap_pop", Highlight::Pop),
        ("cap_karaoke", Highlight::Karaoke),
    ] {
        let mut p = Project::default();
        p.assets.push(Asset {
            id: "a1".into(), path: talk.clone(), name: "talk".into(), kind: AssetKind::Video,
            duration: 15.0, width: 1920, height: 1080, fps: 30.0, has_audio: true,
            credit: None,
            transcript: Some(genshorts_core::Transcript {
                locale: "en-US".into(),
                words: vec![
                    genshorts_core::Word { text: "Make".into(), start: 0.0, end: 0.4 },
                    genshorts_core::Word { text: "your".into(), start: 0.4, end: 0.8 },
                    genshorts_core::Word { text: "reels".into(), start: 0.8, end: 1.3 },
                    genshorts_core::Word { text: "shine".into(), start: 1.3, end: 1.8 },
                ],
            }),
        });
        p.tracks[0].clips.push(Clip {
            id: "c1".into(), start: 0, duration: 90,
            content: ClipContent::Media { asset: "a1".into(), source_in: 0.0, speed: 1.0, fit: Fit::BlurFit },
            transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
            transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        });
        p.captions.enabled = true;
        p.style.caption = TextStyle {
            font: "Helvetica Neue".into(),
            weight: 900,
            size: 88.0,
            color: Rgba::WHITE,
            stroke_color: Rgba::BLACK,
            stroke_width: 6.0,
            highlight: mode,
            highlight_color: Rgba { r: 1.0, g: 0.84, b: 0.15, a: 1.0 },
            animation: TextAnimation::None,
            max_words: 4,
            y: 0.72,
            ..TextStyle::default()
        };
        // Frame 15 = word 1 ("your") active.
        let png = render_png(&Arc::new(p), 15, 720).expect(label);
        save_png(&dir, &format!("{label}.png"), &png);
    }

    // 5. Performance benchmark: 15 s 1080x1920 @ 30fps H.264 export + preview FPS.
    let mut p = Project {
        canvas: Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK },
        ..Project::default()
    };
    p.assets.push(Asset {
        id: "talk".into(), path: talk, name: "talk".into(), kind: AssetKind::Video,
        duration: 15.0, width: 1920, height: 1080, fps: 30.0, has_audio: true, transcript: None, credit: None,
    });
    p.assets.push(Asset {
        id: "outro".into(), path: outro, name: "outro".into(), kind: AssetKind::Video,
        duration: 3.7, width: 1080, height: 1920, fps: 30.0, has_audio: true, transcript: None, credit: None,
    });
    p.assets.push(Asset {
        id: "music".into(), path: music, name: "music".into(), kind: AssetKind::Audio,
        duration: 30.0, width: 0, height: 0, fps: 0.0, has_audio: true, transcript: None, credit: None,
    });
    p.tracks[0].clips.push(Clip {
        id: "c1".into(), start: 0, duration: 360,
        content: ClipContent::Media { asset: "talk".into(), source_in: 0.0, speed: 1.0, fit: Fit::BlurFit },
        transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
        transition: None, motion: Motion::ZoomIn, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
    });
    p.tracks[0].clips.push(Clip {
        id: "c2".into(), start: 360, duration: 90,
        content: ClipContent::Media { asset: "outro".into(), source_in: 0.0, speed: 1.0, fit: Fit::Fill },
        transform: Transform::default(), volume: 1.0, fade_in: 0, fade_out: 0,
        transition: Some(Transition { kind: TransitionKind::Crossfade, frames: 15 }),
        motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
    });
    p.tracks[3].clips.push(Clip {
        id: "m1".into(), start: 0, duration: 450,
        content: ClipContent::Media { asset: "music".into(), source_in: 0.0, speed: 1.0, fit: Fit::Fill },
        transform: Transform::default(), volume: 1.0, fade_in: 15, fade_out: 30,
        transition: None, motion: Motion::None, color: ColorAdjust::default(), effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
    });
    let proj = Arc::new(p);

    let out_mp4 = dir.join("bench_15s_1080p.mp4");
    let t0 = Instant::now();
    export(
        &proj,
        &out_mp4,
        &ExportSettings { short_side: 1080, fps: 30, codec: ExportCodec::H264, bitrate: None },
        &|_| {},
        &genshorts_media::render::CancelToken::default(),
    )
    .expect("bench export");
    let dt = t0.elapsed();
    let size_mb = std::fs::metadata(&out_mp4).map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0);
    println!(
        "BENCH export 15s 1080x1920@30 H.264: {:.2}s ({:.2}x realtime), {:.2} MB",
        dt.as_secs_f64(),
        15.0 / dt.as_secs_f64(),
        size_mb
    );

    // Preview FPS over 3 seconds.
    let counter = Arc::new(AtomicUsize::new(0));
    let last_f = Arc::new(std::sync::atomic::AtomicI64::new(-1));
    let c2 = counter.clone();
    let lf = last_f.clone();
    let player = PreviewPlayer::new(Arc::new(move |pf| {
        c2.fetch_add(1, Ordering::Relaxed);
        lf.store(pf.frame, Ordering::Relaxed);
    }));
    player.set_preview_size(960);
    player.set_project(proj);
    std::thread::sleep(Duration::from_millis(500));
    println!("after load: pos={}, err={:?}", player.position(), player.error());
    counter.store(0, Ordering::Relaxed);
    let p0 = Instant::now();
    player.play();
    std::thread::sleep(Duration::from_secs(3));
    println!("during play end: pos={}, last_f={}, playing={}, err={:?}", player.position(), last_f.load(Ordering::Relaxed), player.is_playing(), player.error());
    player.pause();
    let p_dt = p0.elapsed().as_secs_f64();
    let n = counter.load(Ordering::Relaxed);
    println!("BENCH preview 960p: {n} frames in {p_dt:.2}s ({:.1} fps)", n as f64 / p_dt);
}
