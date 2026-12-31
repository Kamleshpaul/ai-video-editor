#![allow(clippy::field_reassign_with_default)]
//! Comprehensive integration tests for `genshorts_media::render`.
use genshorts_core::{
    Align, Asset, AssetKind, Canvas, Clip, ClipContent, ColorAdjust, Effect, EffectKind, Fit, Highlight, Motion,
    Project, Rgba, TextAnimation, TextStyle, Transform, Transition, TransitionKind,
};
use genshorts_media::render::{
    CancelToken, ExportCodec, ExportSettings, PreviewPlayer, export, render_frame, render_png,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn sample_path(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples")
        .join(name);
    if p.exists() { Some(p) } else { None }
}

fn video_asset(id: &str, name: &str, path: PathBuf, w: u32, h: u32, dur: f64, has_audio: bool) -> Asset {
    Asset {
        id: id.into(),
        path,
        name: name.into(),
        kind: AssetKind::Video,
        duration: dur,
        width: w,
        height: h,
        fps: 30.0,
        has_audio,
        transcript: None, credit: None,
    }
}

fn image_asset(id: &str, name: &str, path: PathBuf, w: u32, h: u32) -> Asset {
    Asset {
        id: id.into(),
        path,
        name: name.into(),
        kind: AssetKind::Image,
        duration: 0.0,
        width: w,
        height: h,
        fps: 0.0,
        has_audio: false,
        transcript: None, credit: None,
    }
}

fn audio_asset(id: &str, name: &str, path: PathBuf, dur: f64) -> Asset {
    Asset {
        id: id.into(),
        path,
        name: name.into(),
        kind: AssetKind::Audio,
        duration: dur,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
        transcript: None, credit: None,
    }
}

fn add_clip(p: &mut Project, track_id: &str, clip: Clip) {
    let t = p.tracks.iter_mut().find(|t| t.id == track_id).expect("track");
    t.clips.push(clip);
    t.clips.sort_by_key(|c| c.start);
}

fn media_clip(id: &str, asset: &str, start: i64, dur: i64, source_in: f64, speed: f32, fit: Fit) -> Clip {
    Clip {
        id: id.into(),
        start,
        duration: dur,
        content: ClipContent::Media { asset: asset.into(), source_in, speed, fit },
        transform: Transform::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::None,
        color: ColorAdjust::default(),
        effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
    }
}

fn avg_rgb(img: &genshorts_media::ThumbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> (f64, f64, f64) {
    let mut r = 0.0;
    let mut g = 0.0;
    let mut b = 0.0;
    let mut n = 0.0;
    for y in y0..y1.min(img.height) {
        for x in x0..x1.min(img.width) {
            let i = ((y * img.width + x) * 4) as usize;
            r += img.rgba[i] as f64;
            g += img.rgba[i + 1] as f64;
            b += img.rgba[i + 2] as f64;
            n += 1.0;
        }
    }
    if n == 0.0 { (0.0, 0.0, 0.0) } else { (r / n, g / n, b / n) }
}

fn mean_abs_diff(a: &genshorts_media::ThumbImage, b: &genshorts_media::ThumbImage) -> f64 {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    let sum: f64 = a
        .rgba
        .iter()
        .zip(&b.rgba)
        .enumerate()
        .filter(|(i, _)| i % 4 != 3)
        .map(|(_, (x, y))| (*x as f64 - *y as f64).abs())
        .sum();
    sum / ((a.width * a.height * 3) as f64)
}

#[test]
fn fit_modes_fill_vs_fit_vs_blurfit_pixels() {
    let Some(talk) = sample_path("talk.mp4") else {
        eprintln!("skipping: samples/talk.mp4 missing");
        return;
    };
    let make = |fit: Fit| {
        let mut p = Project::default();
        p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba { r: 0.0, g: 1.0, b: 0.0, a: 1.0 } };
        p.assets.push(video_asset("a1", "talk", talk.clone(), 1920, 1080, 15.0, true));
        add_clip(&mut p, "v1", media_clip("c1", "a1", 0, 90, 1.0, 1.0, fit));
        Arc::new(p)
    };

    let img_fit = render_frame(&make(Fit::Fit), 15, 540).expect("render Fit");
    let img_fill = render_frame(&make(Fit::Fill), 15, 540).expect("render Fill");
    let img_blur = render_frame(&make(Fit::BlurFit), 15, 540).expect("render BlurFit");

    assert_eq!(img_fit.height, 540);
    assert_eq!(img_fit.width % 2, 0);

    // Top band should be pure green background for Fit, non-green video for Fill, blurred video (not pure green) for BlurFit.
    let (fr, fg, fb) = avg_rgb(&img_fit, 20, 10, img_fit.width - 20, 60);
    assert!(fg > 200.0 && fr < 40.0 && fb < 40.0, "Fit top bar should show green background, got ({fr},{fg},{fb})");

    let (flr, flg, flb) = avg_rgb(&img_fill, 20, 10, img_fill.width - 20, 60);
    assert!(!(flg > 200.0 && flr < 40.0 && flb < 40.0), "Fill should cover top bar, got ({flr},{flg},{flb})");

    let (br, bg, bb) = avg_rgb(&img_blur, 20, 10, img_blur.width - 20, 60);
    assert!(!(bg > 200.0 && br < 40.0 && bb < 40.0), "BlurFit should cover top bar with blurred video, got ({br},{bg},{bb})");

    // Fill vs BlurFit must differ substantially in the top area.
    let diff = mean_abs_diff(&img_fill, &img_blur);
    assert!(diff > 5.0, "Fill and BlurFit should look clearly different, diff={diff}");
}

#[test]
fn crossfade_midpoint_blends_both_clips() {
    let (Some(talk), Some(broll)) = (sample_path("talk.mp4"), sample_path("broll.mp4")) else {
        eprintln!("skipping: samples missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    p.assets.push(video_asset("a1", "talk", talk, 1920, 1080, 15.0, true));
    p.assets.push(video_asset("a2", "broll", broll, 1920, 1080, 4.0, false));
    add_clip(&mut p, "v1", media_clip("c1", "a1", 0, 60, 2.0, 1.0, Fit::Fill));
    let mut c2 = media_clip("c2", "a2", 60, 60, 1.0, 1.0, Fit::Fill);
    c2.transition = Some(Transition { kind: TransitionKind::Crossfade, frames: 20 });
    add_clip(&mut p, "v1", c2);
    let proj = Arc::new(p);

    let before = render_frame(&proj, 40, 360).expect("before");
    let mid = render_frame(&proj, 60, 360).expect("mid");
    let after = render_frame(&proj, 80, 360).expect("after");

    let d_before_after = mean_abs_diff(&before, &after);
    let d_before_mid = mean_abs_diff(&before, &mid);
    let d_after_mid = mean_abs_diff(&after, &mid);

    assert!(d_before_after > 15.0, "clips should look distinct, diff={d_before_after}");
    assert!(d_before_mid > 5.0 && d_after_mid > 5.0, "midpoint should blend both clips: bm={d_before_mid}, am={d_after_mid}");
}

#[test]
fn text_clip_changes_expected_pixels_and_png_decodes() {
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    let base_proj = Arc::new(p.clone());

    let style = TextStyle {
        font: "Helvetica Neue".into(),
        weight: 800,
        size: 120.0,
        color: Rgba::WHITE,
        x: 0.5,
        y: 0.25,
        align: Align::Center,
        animation: TextAnimation::None,
        background: Some(Rgba { r: 1.0, g: 0.2, b: 0.2, a: 1.0 }),
        ..TextStyle::default()
    };
    add_clip(
        &mut p,
        "t1",
        Clip {
            id: "txt1".into(),
            start: 0,
            duration: 60,
            content: ClipContent::Text { text: "HELLO WORLD".into(), style },
            transform: Transform::default(),
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transition: None,
            motion: Motion::None,
            color: ColorAdjust::default(),
            effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        },
    );
    let txt_proj = Arc::new(p);

    let bg = render_frame(&base_proj, 10, 480).expect("bg");
    let fg = render_frame(&txt_proj, 10, 480).expect("fg");

    // Top quarter region (around y = 0.25 * H) should have bright red/white pixels.
    let top_y0 = (fg.height as f32 * 0.18) as u32;
    let top_y1 = (fg.height as f32 * 0.32) as u32;
    let (r, _g, _b) = avg_rgb(&fg, fg.width / 4, top_y0, fg.width * 3 / 4, top_y1);
    assert!(r > 60.0, "text box should be visibly drawn in upper quarter, got r={r}");

    // Bottom region should remain pure black.
    let (br, bgc, bb) = avg_rgb(&fg, 20, fg.height - 60, fg.width - 20, fg.height - 10);
    assert!(br < 5.0 && bgc < 5.0 && bb < 5.0, "bottom should stay black, got ({br},{bgc},{bb})");

    // PNG header check.
    let png = render_png(&txt_proj, 10, 480).expect("render_png");
    assert!(png.len() > 200);
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    let _ = bg;
}

#[test]
fn image_only_and_text_only_and_gaps_render_full_duration() {
    let Some(still) = sample_path("still.png") else {
        eprintln!("skipping: samples/still.png missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba { r: 0.0, g: 0.0, b: 0.5, a: 1.0 } };
    p.assets.push(image_asset("img1", "still", still, 1200, 1500));
    // Place image at frame 30..60, leaving gap at 0..30 and 60..90.
    add_clip(&mut p, "v1", media_clip("c1", "img1", 30, 30, 0.0, 1.0, Fit::Fit));
    add_clip(
        &mut p,
        "t1",
        Clip {
            id: "txt".into(),
            start: 60,
            duration: 30,
            content: ClipContent::Text {
                text: "TAIL".into(),
                style: TextStyle { animation: TextAnimation::None, ..TextStyle::default() },
            },
            transform: Transform::default(),
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transition: None,
            motion: Motion::None,
            color: ColorAdjust::default(),
            effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        },
    );
    let proj = Arc::new(p);

    let out = std::env::temp_dir().join("genshorts_test_gaps.mp4");
    let _ = std::fs::remove_file(&out);
    let settings = ExportSettings { short_side: 360, fps: 30, codec: ExportCodec::H264, bitrate: None };
    export(&proj, &out, &settings, &|_| {}, &CancelToken::default()).expect("export gaps");

    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration:stream=nb_frames,width,height", "-of", "compact"])
        .arg(&out)
        .output()
        .expect("ffprobe");
    let stdout = String::from_utf8_lossy(&probe.stdout);
    assert!(stdout.contains("duration=3.0"), "expected ~3.0s duration, got: {stdout}");
    let _ = std::fs::remove_file(&out);
}

#[test]
fn offline_source_draws_placeholder_and_export_errors_clearly() {
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    let missing = PathBuf::from("/nonexistent/path/genshorts_missing_clip.mp4");
    p.assets.push(video_asset("m1", "missing_clip", missing, 1920, 1080, 5.0, false));
    add_clip(&mut p, "v1", media_clip("c1", "m1", 0, 60, 0.0, 1.0, Fit::Fill));
    let proj = Arc::new(p);

    // Frame render must succeed and draw non-black placeholder.
    let img = render_frame(&proj, 10, 360).expect("placeholder frame");
    let (r, g, b) = avg_rgb(&img, 10, 10, img.width - 10, img.height - 10);
    assert!(r > 20.0 && g > 20.0 && b > 20.0, "offline placeholder should not be pure black, got ({r},{g},{b})");

    // Export must fail clearly naming the missing file.
    let out = std::env::temp_dir().join("genshorts_test_offline.mp4");
    let err = export(&proj, &out, &ExportSettings::default(), &|_| {}, &CancelToken::default())
        .expect_err("export should fail on missing file");
    let msg = err.to_string();
    assert!(msg.contains("genshorts_missing_clip.mp4"), "error should name missing file, got: {msg}");
    assert!(!out.exists(), "failed export must not leave output file");
}

#[test]
fn export_duration_size_audio_and_2x_speed_and_cancel() {
    let (Some(talk), Some(music)) = (sample_path("talk.mp4"), sample_path("music.m4a")) else {
        eprintln!("skipping: samples missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    p.assets.push(video_asset("v", "talk", talk, 1920, 1080, 15.0, true));
    p.assets.push(audio_asset("m", "music", music, 30.0));
    // 2x speed: 4 seconds of source plays in 2 seconds (60 frames).
    add_clip(&mut p, "v1", media_clip("c1", "v", 0, 60, 0.0, 2.0, Fit::BlurFit));
    add_clip(&mut p, "a1", media_clip("c2", "m", 0, 60, 0.0, 1.0, Fit::Fill));
    let proj = Arc::new(p);

    let out = std::env::temp_dir().join("genshorts_test_speed2x.mp4");
    let _ = std::fs::remove_file(&out);
    let last_prog = Mutex::new(0.0f32);
    let settings = ExportSettings { short_side: 720, fps: 30, codec: ExportCodec::H264, bitrate: None };
    export(
        &proj,
        &out,
        &settings,
        &|pr| {
            if let Ok(mut g) = last_prog.lock() {
                *g = pr;
            }
        },
        &CancelToken::default(),
    )
    .expect("export 2x speed");
    assert!((*last_prog.lock().unwrap() - 1.0).abs() < 0.01);

    let probe = Command::new("ffprobe")
        .args([
            "-v", "error",
            "-show_entries", "format=duration:stream=codec_type,codec_name,width,height,nb_frames",
            "-of", "compact",
        ])
        .arg(&out)
        .output()
        .expect("ffprobe");
    let stdout = String::from_utf8_lossy(&probe.stdout);
    assert!(stdout.contains("codec_type=video"), "missing video stream: {stdout}");
    assert!(stdout.contains("codec_type=audio"), "missing audio stream: {stdout}");
    assert!(stdout.contains("width=720"), "expected width=720: {stdout}");
    assert!(stdout.contains("height=1280"), "expected height=1280: {stdout}");
    assert!(stdout.contains("duration=2.0"), "expected ~2.0s duration: {stdout}");
    let _ = std::fs::remove_file(&out);

    // Cancelled export must leave no file behind.
    let cancel = CancelToken::default();
    cancel.cancel();
    let out_c = std::env::temp_dir().join("genshorts_test_cancel.mp4");
    let _ = std::fs::remove_file(&out_c);
    let res = export(&proj, &out_c, &settings, &|_| {}, &cancel);
    assert!(matches!(res, Err(genshorts_media::MediaError::Cancelled)));
    assert!(!out_c.exists());

    for made in [&out, &out_c] {
        let start = format!(".{}.", made.file_stem().unwrap().to_string_lossy());
        let left: Vec<_> = std::fs::read_dir(made.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(&start)).collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }
}

#[test]
fn preview_player_delivers_advancing_frames_and_exact_seek() {
    let Some(talk) = sample_path("talk.mp4") else {
        eprintln!("skipping: samples/talk.mp4 missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    p.assets.push(video_asset("v", "talk", talk, 1920, 1080, 15.0, true));
    add_clip(&mut p, "v1", media_clip("c1", "v", 0, 120, 0.0, 1.0, Fit::BlurFit));
    let proj = Arc::new(p);

    let frames = Arc::new(Mutex::new(Vec::<i64>::new()));
    let count = Arc::new(AtomicUsize::new(0));
    let f_cb = frames.clone();
    let c_cb = count.clone();

    let player = PreviewPlayer::new(Arc::new(move |pf| {
        c_cb.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut g) = f_cb.lock() {
            g.push(pf.frame);
        }
    }));
    player.set_preview_size(480);
    player.set_project(proj);

    // Wait for initial paused frame.
    let t0 = Instant::now();
    while count.load(Ordering::Relaxed) == 0 && t0.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(count.load(Ordering::Relaxed) >= 1, "expected initial frame from PreviewPlayer");

    // Exact seek while paused.
    let before_seek = count.load(Ordering::Relaxed);
    player.seek(75);
    let t1 = Instant::now();
    while count.load(Ordering::Relaxed) == before_seek && t1.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(player.position(), 75);
    assert!(frames.lock().unwrap().contains(&75), "expected seek frame 75, got {:?}", *frames.lock().unwrap());

    // Play and confirm advancing frames.
    frames.lock().unwrap().clear();
    player.seek(0);
    std::thread::sleep(Duration::from_millis(80));
    player.play();
    assert!(player.is_playing());
    // The picture starts at once, whether or not the Mac's sound does.
    let t2 = Instant::now();
    while player.position() < 3 && t2.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(t2.elapsed() < Duration::from_millis(1500), "playing took {:?} to start", t2.elapsed());
    while player.position() < 30 && t2.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(Duration::from_millis(20));
    }
    player.pause();
    assert!(!player.is_playing());
    let paused_at = player.position();

    let seen = frames.lock().unwrap().clone();
    assert!(seen.len() >= 3, "expected multiple frames during playback, got {}", seen.len());
    let max_f = *seen.iter().max().unwrap_or(&0);
    assert!(max_f > 5, "expected playhead to advance, max frame={max_f}, seen={seen:?}");
    if let Some(e) = player.error() {
        assert!(e.contains("no sound"), "unexpected player error: {e}");
    }

    // Resuming carries on from where it paused.
    std::thread::sleep(Duration::from_millis(300));
    frames.lock().unwrap().clear();
    player.play();
    std::thread::sleep(Duration::from_millis(1100));
    player.pause();
    let resumed = frames.lock().unwrap().clone();
    assert!(resumed.iter().all(|f| *f >= paused_at - 1) && resumed.iter().any(|f| *f > paused_at), "paused at {paused_at}, resumed {resumed:?}");

    // Playing from the last frame starts over instead of stopping where it is.
    player.seek(119);
    std::thread::sleep(Duration::from_millis(300));
    frames.lock().unwrap().clear();
    player.play();
    std::thread::sleep(Duration::from_millis(1100));
    let pos = player.position();
    assert!(player.is_playing() && pos > 5 && pos < 60, "replay should run from the start, at {pos}");

    // And stops by itself on the last frame.
    let t3 = Instant::now();
    while player.is_playing() && t3.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!player.is_playing(), "should stop at the end, at {}", player.position());
    assert_eq!(player.position(), 119);
}

#[test]
fn preview_keeps_up_with_a_slider() {
    let Some(talk) = sample_path("talk.mp4") else {
        eprintln!("skipping: samples/talk.mp4 missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
    p.assets.push(video_asset("v", "talk", talk, 1920, 1080, 15.0, true));
    add_clip(&mut p, "v1", media_clip("c1", "v", 0, 120, 0.0, 1.0, Fit::Fill));
    let shown = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&shown);
    let player = PreviewPlayer::new(Arc::new(move |f| sink.lock().unwrap().push((Instant::now(), f.frame))));
    player.set_preview_size(480);
    player.set_project(Arc::new(p.clone()));
    player.seek(60);
    std::thread::sleep(Duration::from_millis(1200));

    shown.lock().unwrap().clear();
    for i in 0..200 {
        p.style.grade.exposure = i as f32 / 400.0;
        player.set_project(Arc::new(p.clone()));
        std::thread::sleep(Duration::from_millis(3));
    }
    let let_go = Instant::now();
    std::thread::sleep(Duration::from_millis(1500));
    let shown = shown.lock().unwrap().clone();
    let last = shown.last().expect("pictures while the slider moves").0;
    assert!(last.saturating_duration_since(let_go) < Duration::from_millis(700), "still catching up {:?} later", last - let_go);
    assert!(shown.iter().all(|(_, f)| *f == 60), "a change of looks moved the playhead");
}

#[test]
fn rotated_video_renders_upright() {
    let Some(rot) = sample_path("rotated.mp4") else {
        eprintln!("skipping: samples/rotated.mp4 missing");
        return;
    };
    let mut p = Project::default();
    p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba { r: 0.0, g: 0.0, b: 1.0, a: 1.0 } };
    p.assets.push(video_asset("r", "rotated", rot, 1080, 1920, 4.0, false));
    add_clip(&mut p, "v1", media_clip("c1", "r", 0, 60, 0.5, 1.0, Fit::Fit));
    let proj = Arc::new(p);

    let img = render_frame(&proj, 15, 480).expect("rotated frame");
    // Because rotated.mp4 is 1920x1080 with 90° display rotation (portrait 1080x1920 upright),
    // Fit inside a 1080x1920 canvas must cover the top edge (NOT show blue letterbox bars!).
    let (r, g, b) = avg_rgb(&img, 10, 10, img.width - 10, 40);
    assert!(!(b > 200.0 && r < 40.0 && g < 40.0), "rotated.mp4 should be upright portrait covering top bar, got ({r},{g},{b})");
}

#[test]
fn caption_highlight_modes_render_and_shift_nothing() {
    let modes = [
        Highlight::None,
        Highlight::Color,
        Highlight::Box,
        Highlight::Pop,
        Highlight::Karaoke,
    ];
    let make_proj = |mode: Highlight| {
        let mut p = Project::default();
        p.canvas = Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK };
        p.captions.enabled = true;
        p.assets.push(Asset {
            id: "a1".into(),
            path: PathBuf::from("/nonexistent/audio.m4a"),
            name: "voice".into(),
            kind: AssetKind::Audio,
            duration: 5.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            credit: None,
            transcript: Some(genshorts_core::Transcript {
                locale: "en-US".into(),
                words: vec![
                    genshorts_core::Word { text: "ONE".into(), start: 0.0, end: 0.5 },
                    genshorts_core::Word { text: "TWO".into(), start: 0.5, end: 1.0 },
                    genshorts_core::Word { text: "THREE".into(), start: 1.0, end: 1.5 },
                ],
            }),
        });
        add_clip(&mut p, "a1", media_clip("c1", "a1", 0, 60, 0.0, 1.0, Fit::Fill));
        p.style.caption = TextStyle {
            font: "Helvetica Neue".into(),
            weight: 800,
            size: 90.0,
            color: Rgba::WHITE,
            highlight: mode,
            highlight_color: Rgba { r: 1.0, g: 0.85, b: 0.1, a: 1.0 },
            animation: TextAnimation::None,
            max_words: 4,
            y: 0.5,
            ..TextStyle::default()
        };
        Arc::new(p)
    };

    let base_none = render_frame(&make_proj(Highlight::None), 5, 480).expect("none");
    for mode in modes {
        let proj = make_proj(mode);
        let f_w0 = render_frame(&proj, 5, 480).expect("w0");
        let f_w2 = render_frame(&proj, 35, 480).expect("w2");
        assert_eq!(f_w0.height, 480);
        let (r, g, b) = avg_rgb(&f_w0, 20, f_w0.height * 4 / 10, f_w0.width - 20, f_w0.height * 6 / 10);
        assert!(r + g + b > 10.0, "caption should be visible for {mode:?}");
        if mode != Highlight::None {
            let diff_from_none = mean_abs_diff(&base_none, &f_w0);
            assert!(diff_from_none > 0.2, "highlight {mode:?} should visibly differ from None, diff={diff_from_none}");
            let diff_between_words = mean_abs_diff(&f_w0, &f_w2);
            assert!(diff_between_words > 0.2, "highlight {mode:?} should move between words, diff={diff_between_words}");
        }
    }

    // Zero layout shift check for Highlight::Color: left/right bounds of non-zero alpha/luma
    // across word 0 vs word 2 must match identically!
    let proj_color = make_proj(Highlight::Color);
    let c0 = render_frame(&proj_color, 5, 480).expect("color w0");
    let c2 = render_frame(&proj_color, 35, 480).expect("color w2");
    let bbox = |img: &genshorts_media::ThumbImage| -> (u32, u32, u32, u32) {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (img.width, img.height, 0, 0);
        for y in 0..img.height {
            for x in 0..img.width {
                let i = ((y * img.width + x) * 4) as usize;
                let peak = img.rgba[i].max(img.rgba[i + 1]).max(img.rgba[i + 2]);
                if peak > 25 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        (min_x, min_y, max_x, max_y)
    };
    assert_eq!(bbox(&c0), bbox(&c2), "caption layout shifted as Highlight::Color moved!");
}

/// Reels saved from Instagram are VP9, and an exported video must keep its source's brightness.
/// `greys-vp9.mp4` is eight grey bars from black to white, made with ffmpeg.
#[test]
fn a_vp9_download_opens_and_exports_with_its_greys_unchanged() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/greys-vp9.mp4");
    let info = genshorts_media::probe(&source).expect("VP9 opens");
    assert_eq!((info.width, info.height), (320, 180));

    let greys = |path: PathBuf| {
        let mut p = Project::default();
        p.canvas = Canvas { width: 1280, height: 720, fps: 30, background: Rgba::BLACK };
        p.assets.push(video_asset("v", "greys", path, 320, 180, 1.0, false));
        add_clip(&mut p, "v1", media_clip("c1", "v", 0, 30, 0.0, 1.0, Fit::Fill));
        let p = Arc::new(p);
        let img = render_frame(&p, 10, 640).expect("frame");
        let bars: Vec<f64> = (0..8).map(|i| avg_rgb(&img, i * 80 + 30, 100, i * 80 + 50, 200).1).collect();
        (p, bars)
    };
    let (project, before) = greys(source);
    assert!(before[0] < 4.0 && before[7] > 235.0, "{before:?}");

    let out = std::env::temp_dir().join("genshorts_test_greys.mp4");
    let settings = ExportSettings { short_side: 720, fps: 30, codec: ExportCodec::H264, bitrate: None };
    export(&project, &out, &settings, &|_| {}, &CancelToken::default()).expect("export");
    let (_, after) = greys(out.clone());
    let _ = std::fs::remove_file(&out);
    for (a, b) in before.iter().zip(&after) {
        assert!((a - b).abs() < 3.0, "brightness changed: {before:?} became {after:?}");
    }
}

fn shot(p: &Project, frame: i64, side: u32) -> genshorts_media::ThumbImage {
    render_frame(&Arc::new(p.clone()), frame, side).unwrap()
}

/// A picture with an edge in it, small in the middle of a green canvas on the overlay track.
fn effect_project(effects: Vec<Effect>, motion: Motion, small: bool) -> Project {
    let path = std::env::temp_dir().join(format!("genshorts-effects-{}.png", std::process::id()));
    if !path.exists() {
        let mut p = Project::default();
        p.canvas = Canvas { width: 320, height: 320, fps: 30, background: Rgba { r: 0.75, g: 0.3, b: 0.2, a: 1.0 } };
        p.tracks[2].clips.push(Clip {
            content: ClipContent::Text { text: "ABC".into(), style: TextStyle { size: 400.0, ..TextStyle::default() } },
            ..media_clip("t", "", 0, 90, 0.0, 1.0, Fit::Fill)
        });
        let half = path.with_extension(format!("{:?}.png", std::thread::current().id()));
        std::fs::write(&half, render_png(&Arc::new(p), 45, 320).unwrap()).unwrap();
        std::fs::rename(half, &path).unwrap();
    }
    let mut p = Project::default();
    p.canvas = Canvas { width: 360, height: 640, fps: 30, background: Rgba { r: 0.0, g: 1.0, b: 0.0, a: 1.0 } };
    p.assets.push(image_asset("i", "i", path, 320, 320));
    let scale = if small { 0.4 } else { 1.0 };
    add_clip(&mut p, "v2", Clip {
        effects,
        motion,
        transform: Transform { scale, ..Transform::default() },
        ..media_clip("c", "i", 0, 90, 0.0, 1.0, Fit::Fill)
    });
    p
}

#[test]
fn every_effect_shows_and_stays_on_its_clip() {
    use EffectKind::*;
    for small in [false, true] {
        let plain = effect_project(Vec::new(), Motion::None, small);
        for kind in [Shake, Pulse, Glow, Blur, FocusIn, RgbSplit, LightLeak, Flicker, Mirror, Pixelate] {
            let p = effect_project(vec![Effect { kind, amount: 0.8 }], Motion::None, small);
            // Effects that come and go show on at least one of these.
            let most = [1, 7, 32]
                .map(|f| mean_abs_diff(&shot(&p, f, 360), &shot(&plain, f, 360)))
                .into_iter()
                .fold(0.0, f64::max);
            assert!(most > 0.15, "{kind:?} (small: {small}) changes only {most}");
            if small {
                let corner = avg_rgb(&shot(&p, 7, 640), 0, 0, 40, 40);
                assert!(corner.0 < 3.0 && corner.1 > 250.0 && corner.2 < 3.0, "{kind:?} spills over the canvas: {corner:?}");
            }
        }
    }
}

#[test]
fn entrances_start_out_of_sight_and_end_in_place() {
    let still = shot(&effect_project(Vec::new(), Motion::None, true), 60, 360);
    for motion in [Motion::PopIn, Motion::SlideInLeft, Motion::SlideInRight, Motion::SlideInUp] {
        let p = effect_project(Vec::new(), motion, true);
        let first = shot(&p, 0, 640);
        let middle = avg_rgb(&first, 170, 310, 190, 330);
        assert!(middle.1 > 240.0 && middle.0 < 15.0, "{motion:?} is there from the start: {middle:?}");
        assert!(mean_abs_diff(&shot(&p, 60, 360), &still) < 0.5, "{motion:?} doesn't settle");
    }
}

#[test]
fn every_transition_begins_with_one_shot_and_ends_with_the_next() {
    use TransitionKind::*;
    for kind in [Crossfade, DipToBlack, Flash, SlideLeft, SlideRight, SlideUp, SlideDown, Zoom, Whip, Spin, Blur, Glitch, Circle] {
        let mut p = effect_project(Vec::new(), Motion::None, false);
        p.tracks[1].clips[0].duration = 30;
        let red = p.tracks[1].clips[0].clone();
        add_clip(&mut p, "v2", Clip {
            id: "d".into(),
            start: 30,
            color: ColorAdjust { saturation: -1.0, ..ColorAdjust::default() },
            transition: Some(Transition { kind, frames: 20 }),
            ..red
        });
        // Reddish before, grey after.
        let tint = |f| {
            let (r, _, b) = avg_rgb(&shot(&p, f, 360), 0, 0, 360, 640);
            r - b
        };
        assert!(tint(5) > 40.0 && tint(55).abs() < 6.0, "{kind:?}: {} {}", tint(5), tint(55));
        let (early, late) = (tint(21), tint(38));
        assert!(early > late + 15.0, "{kind:?} goes from {early} to {late}");
    }
}

#[test]
fn solo_flash_on_first_clip_starts_bright_white_and_settles() {
    let mut p = effect_project(Vec::new(), Motion::None, false);
    p.tracks[1].clips[0].transition = Some(Transition { kind: TransitionKind::Flash, frames: 16 });
    let first = shot(&p, 0, 360);
    let settled = shot(&p, 30, 360);
    let luma = |img: &genshorts_media::ThumbImage| {
        let (r, g, b) = avg_rgb(img, 0, 0, img.width, img.height);
        (r + g + b) / 3.0
    };
    assert!(luma(&first) > luma(&settled) + 100.0, "solo flash frame 0 should be much brighter: {} vs {}", luma(&first), luma(&settled));
}
