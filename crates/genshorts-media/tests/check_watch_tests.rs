use genshorts_core::{
    Asset, AssetKind, Canvas, Clip, ClipContent, FindingKind, Fit, Motion, Project, Rgba,
    Transcript, Transform, Word,
};
use genshorts_media::check::{MediaCheckOptions, PeakTracker, check_media, is_black_frame};
use genshorts_media::watch::{speech_and_silences, stamp_timecode, watch_times, watch_video};
use genshorts_media::{CancelToken, ThumbImage};
use std::path::PathBuf;
use std::sync::Arc;

fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples")
}

fn sample_project(width: u32, height: u32) -> Arc<Project> {
    let talk = samples_dir().join("talk.mp4");
    let broll = samples_dir().join("broll.mp4");
    let music = samples_dir().join("music.m4a");
    let talk_info = genshorts_media::probe(&talk).unwrap();
    let broll_info = genshorts_media::probe(&broll).unwrap();
    let music_info = genshorts_media::probe(&music).unwrap();

    let mut p = Project {
        canvas: Canvas { width, height, fps: 30, background: Rgba::BLACK },
        assets: vec![
            Asset {
                id: "talk".into(),
                path: talk,
                name: "talk".into(),
                kind: AssetKind::Video,
                duration: talk_info.duration,
                width: talk_info.width,
                height: talk_info.height,
                fps: talk_info.fps,
                has_audio: talk_info.has_audio,
                transcript: Some(Transcript {
                    locale: "en-US".into(),
                    words: vec![
                        Word { text: "Hello".into(), start: 0.2, end: 0.5 },
                        Word { text: "world".into(), start: 0.55, end: 0.9 },
                        // 1.1 s silence
                        Word { text: "Here".into(), start: 2.0, end: 2.3 },
                        Word { text: "we".into(), start: 2.35, end: 2.5 },
                        Word { text: "go".into(), start: 2.55, end: 2.8 },
                    ],
                }),
                credit: None,
            },
            Asset {
                id: "broll".into(),
                path: broll,
                name: "broll".into(),
                kind: AssetKind::Video,
                duration: broll_info.duration,
                width: broll_info.width,
                height: broll_info.height,
                fps: broll_info.fps,
                has_audio: broll_info.has_audio,
                transcript: None,
                credit: None,
            },
            Asset {
                id: "music".into(),
                path: music,
                name: "music".into(),
                kind: AssetKind::Audio,
                duration: music_info.duration,
                width: 0,
                height: 0,
                fps: 0.0,
                has_audio: true,
                transcript: None,
                credit: None,
            },
        ],
        ..Project::default()
    };

    let clip = |id: &str, asset: &str, start: i64, duration: i64, vol: f32| Clip {
        id: id.into(),
        start,
        duration,
        content: ClipContent::Media { asset: asset.into(), source_in: 0.0, speed: 1.0, fit: Fit::Fill },
        transform: Transform::default(),
        volume: vol,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::None,
        color: Default::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    };

    let d1 = 90.min((talk_info.duration * 30.0) as i64).max(30);
    let d2 = 60.min((broll_info.duration * 30.0) as i64).max(30);
    p.tracks[0].clips = vec![clip("c1", "talk", 0, d1, 1.0), clip("c2", "broll", d1, d2, 0.0)];
    p.tracks[3].clips = vec![clip("m1", "music", 0, d1 + d2, 0.25)];
    Arc::new(p)
}

#[test]
fn black_frame_detection_distinguishes_pure_black_from_dark_scene() {
    let black = ThumbImage { width: 32, height: 32, rgba: [0, 0, 0, 255].repeat(32 * 32) };
    assert!(is_black_frame(&black));

    // Mostly black but with a bright caption strip (> 1% pixels bright).
    let mut moody = black.clone();
    for y in 20..22 {
        for x in 8..24 {
            let i = (y * 32 + x) * 4;
            moody.rgba[i..i + 4].copy_from_slice(&[240, 240, 240, 255]);
        }
    }
    assert!(!is_black_frame(&moody));
}

#[test]
fn peak_tracker_measures_db_accurately() {
    let mut quiet = PeakTracker::default();
    for i in 0..4800 {
        let s = (0.5 * (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin()) as f32;
        quiet.push([s, s]);
    }
    let db = quiet.db().unwrap();
    assert!((db + 6.02).abs() < 0.2, "expected ~-6 dB, got {db}");

    let mut hot = PeakTracker::default();
    for i in 0..4800 {
        let s = (0.98 * (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin()) as f32;
        hot.push([s, s]);
    }
    assert!(hot.db().unwrap() > -1.0);
}

#[test]
fn check_media_cancels_cleanly() {
    let p = sample_project(1080, 1920);
    let cancel = CancelToken::default();
    cancel.cancel();
    let res = check_media(&p, &MediaCheckOptions { max_seconds: 5.0, cancel });
    assert!(matches!(res, Err(genshorts_media::MediaError::Cancelled)));
}

#[test]
fn check_media_flags_no_black_on_normal_reel() {
    let p = sample_project(1080, 1920);
    let report = check_media(&p, &MediaCheckOptions::default()).unwrap();
    assert!(report.frames_checked > 0);
    assert!(
        report.findings.iter().all(|f| f.kind != FindingKind::BlackFrame),
        "unexpected black frames: {:?}",
        report.findings
    );
}

#[test]
fn watch_times_handles_empty_short_cuts_and_cap() {
    assert!(watch_times(&Project::default(), 0.0, 10.0, 32).is_empty());

    let p = sample_project(1080, 1920);
    let short = watch_times(&p, 0.0, 0.02, 32);
    assert_eq!(short.len(), 1);

    let full = watch_times(&p, 0.0, p.seconds(p.duration()), 32);
    assert!(full.len() <= 32 && full.len() >= 2);
    // Should include a moment right after the cut at d1 (3.0 s).
    let cut_s = p.seconds(p.tracks[0].clips[1].start);
    assert!(
        full.iter().any(|&t| t >= cut_s && t <= cut_s + 0.2),
        "expected sample just after cut {cut_s}s in {full:?}"
    );
}

#[test]
fn speech_and_silences_groups_words_and_finds_pauses() {
    let p = sample_project(1080, 1920);
    let (lines, silences, has) = speech_and_silences(&p, 0.0, 4.0);
    assert!(has);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, "Hello world");
    assert_eq!(lines[1].text, "Here we go");
    assert!(silences.iter().any(|&(a, b)| (a - 0.9).abs() < 0.15 && (b - 2.0).abs() < 0.15), "{silences:?}");

    let mut no_tr = (*p).clone();
    no_tr.assets[0].transcript = None;
    let (_, sil, has) = speech_and_silences(&no_tr, 0.0, 4.0);
    assert!(!has);
    assert!(sil.is_empty());
}

#[test]
fn stamp_timecode_draws_visible_pixels() {
    let mut img = ThumbImage { width: 200, height: 356, rgba: [40, 120, 200, 255].repeat(200 * 356) };
    stamp_timecode(&mut img, 12.3);
    // Inside the badge region there should be both darkened background and crisp white text pixels.
    let mut saw_white = false;
    let mut saw_dark = false;
    for y in 6..24 {
        for x in 6..60 {
            let i = (y * 200 + x) * 4;
            if img.rgba[i] == 255 && img.rgba[i + 1] == 255 && img.rgba[i + 2] == 255 {
                saw_white = true;
            }
            if img.rgba[i] < 20 && img.rgba[i + 1] < 40 {
                saw_dark = true;
            }
        }
    }
    assert!(saw_white && saw_dark);
}

#[test]
fn watch_video_renders_upright_and_wide_sheets() {
    let upright = sample_project(1080, 1920);
    let report = watch_video(&upright, None, None, &CancelToken::default()).unwrap();
    assert!(!report.sheets.is_empty());
    let s = &report.sheets[0].image;
    assert!(s.width > s.height * 3 / 4, "expected 4-column grid, got {}x{}", s.width, s.height);

    let wide = sample_project(1920, 1080);
    let report = watch_video(&wide, Some(0.0), Some(3.0), &CancelToken::default()).unwrap();
    assert!(!report.sheets.is_empty());
    let s = &report.sheets[0].image;
    assert!(s.width > s.height * 2, "expected wide 4x2 grid, got {}x{}", s.width, s.height);
}

#[test]
fn only_sound_the_export_would_squash_is_flagged() {
    let check = |volume: f32| {
        let mut p = (*sample_project(360, 640)).clone();
        p.tracks[0].clips[0].volume = volume;
        check_media(&Arc::new(p), &MediaCheckOptions::default()).unwrap()
    };
    let squashed = |r: &genshorts_media::check::MediaCheckReport| {
        r.findings.iter().any(|f| f.kind == FindingKind::TruePeak)
    };
    let (fine, loud) = (check(1.0), check(40.0));
    assert!(!squashed(&fine), "{:?}", fine.findings);
    assert!(squashed(&loud), "{:?}", loud.findings);
    // What is reported is what gets exported: the limiter holds even the loud one.
    assert!(loud.true_peak_db.unwrap() < -0.5, "{:?}", loud.true_peak_db);
}
