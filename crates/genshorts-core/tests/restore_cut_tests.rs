//! Tests for discovering and bringing back cuts (`removed_cuts`, `EditCommand::RestoreCut`).
use genshorts_core::{
    Asset, AssetKind, ColorAdjust, EditCommand, Fit, History, Motion, Project, Transcript,
    Transform, Transition, TransitionKind, Word, caption_cues, removed_cuts,
};
use std::path::PathBuf;

fn video_asset(id: &str, duration: f64, words: Vec<(&str, f64, f64)>) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/tmp/{id}.mp4")),
        name: format!("{id}.mp4"),
        kind: AssetKind::Video,
        duration,
        width: 1080,
        height: 1920,
        fps: 30.0,
        has_audio: true,
        transcript: (!words.is_empty()).then(|| Transcript {
            locale: "en-US".into(),
            words: words
                .into_iter()
                .map(|(text, start, end)| Word { text: text.into(), start, end })
                .collect(),
        }),
        credit: None,
    }
}

fn audio_asset(id: &str, duration: f64) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/tmp/{id}.wav")),
        name: format!("{id}.wav"),
        kind: AssetKind::Audio,
        duration,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
        transcript: None,
        credit: None,
    }
}

fn image_asset(id: &str) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/tmp/{id}.png")),
        name: format!("{id}.png"),
        kind: AssetKind::Image,
        duration: 0.0,
        width: 1080,
        height: 1080,
        fps: 0.0,
        has_audio: false,
        transcript: None,
        credit: None,
    }
}

fn setup_one_track() -> History {
    let mut h = History::new(Project::default());
    let words = vec![
        ("Hello", 0.2, 0.7),
        ("um", 1.2, 1.6),
        ("everyone", 2.2, 2.9),
        ("today", 3.1, 3.8),
        ("we", 4.0, 4.3),
        ("build", 4.5, 5.2),
    ];
    h.apply(
        "Setup",
        &[
            EditCommand::AddAsset { asset: video_asset("m1", 10.0, words) },
            EditCommand::AddClip {
                asset: "m1".into(),
                track: Some("v1".into()),
                at: Some(0),
                source_in: 0.0,
                source_out: Some(10.0),
                fit: Some(Fit::Fill),
            },
        ],
    )
    .unwrap();
    h
}

fn assert_no_gaps_or_overlaps(track: &genshorts_core::Track, gapless_v1: bool) {
    for i in 1..track.clips.len() {
        let prev = &track.clips[i - 1];
        let curr = &track.clips[i];
        assert!(curr.start >= prev.end(), "overlap on {}: {} vs {}", track.id, prev.end(), curr.start);
        if gapless_v1 {
            assert_eq!(curr.start, prev.end(), "gap on v1: {} vs {}", prev.end(), curr.start);
        }
    }
}

#[test]
fn cut_then_bring_back_one_track_restores_exact_timeline_and_words() {
    let mut h = setup_one_track();
    let before = h.project().as_ref().clone();

    h.apply("Cut", &[EditCommand::CutRange { start: 30, end: 90 }]).unwrap();
    let cuts = removed_cuts(h.project());
    assert_eq!(cuts.len(), 1);
    let cut = &cuts[0];
    assert_eq!(cut.track, "v1");
    assert_eq!(cut.at, 30);
    assert_eq!(cut.frames, 60);
    assert!((cut.seconds - 2.0).abs() < 1e-6);
    assert_eq!(cut.words, vec!["um", "everyone"]);
    assert_eq!(cut.words_preview(80), "um everyone");

    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cut.left_clip.clone(), right_clip: cut.right_clip.clone() }],
    )
    .unwrap();
    assert!(removed_cuts(h.project()).is_empty());
    assert_eq!(h.project().track("v1").unwrap().clips.len(), 1);
    assert_eq!(h.project().duration(), before.duration());
    assert_eq!(h.project().track("v1").unwrap().clips[0].duration, before.track("v1").unwrap().clips[0].duration);
    assert_eq!(h.project().track("v1").unwrap().clips[0].id, before.track("v1").unwrap().clips[0].id);
    assert_eq!(caption_cues(h.project()).len(), caption_cues(&before).len());
}

#[test]
fn undo_and_redo_restore_cut() {
    let mut h = setup_one_track();
    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 120 }]).unwrap();
    let after_cut = h.project().as_ref().clone();
    let cut = removed_cuts(&after_cut)[0].clone();

    h.apply(
        "Bring back cut",
        &[EditCommand::RestoreCut { left_clip: cut.left_clip, right_clip: cut.right_clip }],
    )
    .unwrap();
    let after_restore = h.project().as_ref().clone();
    assert!(removed_cuts(&after_restore).is_empty());
    assert_eq!(after_restore.duration(), 300);

    h.undo().unwrap();
    assert_eq!(h.project().as_ref(), &after_cut);

    h.redo().unwrap();
    assert_eq!(h.project().as_ref(), &after_restore);
}

#[test]
fn cut_then_bring_back_with_broll_title_and_music() {
    let mut h = setup_one_track();
    h.apply(
        "Add layers",
        &[
            EditCommand::AddAsset { asset: video_asset("b1", 10.0, vec![]) },
            EditCommand::AddAsset { asset: image_asset("img1") },
            EditCommand::AddAsset { asset: audio_asset("aud1", 10.0) },
            // B-roll spanning the cut
            EditCommand::AddClip {
                asset: "b1".into(),
                track: Some("v2".into()),
                at: Some(30),
                source_in: 0.0,
                source_out: Some(5.0),
                fit: Some(Fit::Fit),
            },
            // Title spanning the cut
            EditCommand::AddText {
                text: "Hook".into(),
                at: 15,
                duration: 150,
                track: Some("t1".into()),
                style: None,
            },
            // Title strictly after the cut
            EditCommand::AddText {
                text: "Later".into(),
                at: 180,
                duration: 60,
                track: Some("t1".into()),
                style: None,
            },
            // Music stays put during cuts and restores
            EditCommand::AddClip {
                asset: "aud1".into(),
                track: Some("a1".into()),
                at: Some(0),
                source_in: 0.0,
                source_out: Some(10.0),
                fit: None,
            },
        ],
    )
    .unwrap();
    let before = h.project().as_ref().clone();

    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 120 }]).unwrap();
    let cut = removed_cuts(h.project()).into_iter().find(|c| c.track == "v1").unwrap();

    // Music was not shifted or cut.
    assert_eq!(h.project().track("a1").unwrap().clips, before.track("a1").unwrap().clips);

    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cut.left_clip, right_clip: cut.right_clip }],
    )
    .unwrap();

    let after = h.project();
    assert!(removed_cuts(after).is_empty());
    assert_eq!(after.track("v1").unwrap().clips, before.track("v1").unwrap().clips);
    assert_eq!(after.track("v2").unwrap().clips, before.track("v2").unwrap().clips);
    assert_eq!(after.track("t1").unwrap().clips, before.track("t1").unwrap().clips);
    assert_eq!(after.track("a1").unwrap().clips, before.track("a1").unwrap().clips);
    for t in &after.tracks {
        assert_no_gaps_or_overlaps(t, t.id == "v1");
    }
}

#[test]
fn cut_then_bring_back_with_non_unit_speed() {
    let mut h = setup_one_track();
    let v1_clip = h.project().track("v1").unwrap().clips[0].id.clone();
    h.apply("Speed up", &[EditCommand::SetSpeed { clip: v1_clip.clone(), speed: 2.0 }]).unwrap();
    let before = h.project().as_ref().clone();
    assert_eq!(before.duration(), 150);

    // Cut 30 timeline frames (= 2.0 s of source at 2x speed)
    h.apply("Cut", &[EditCommand::CutRange { start: 30, end: 60 }]).unwrap();
    let cuts = removed_cuts(h.project());
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[0].frames, 30);
    assert!((cuts[0].seconds - 1.0).abs() < 1e-6);
    assert!((cuts[0].source_from - 2.0).abs() < 1e-6);
    assert!((cuts[0].source_to - 4.0).abs() < 1e-6);

    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cuts[0].left_clip.clone(), right_clip: cuts[0].right_clip.clone() }],
    )
    .unwrap();
    assert_eq!(h.project().track("v1").unwrap().clips, before.track("v1").unwrap().clips);
    assert!(removed_cuts(h.project()).is_empty());
}

#[test]
fn several_cuts_at_one_join_restore_together() {
    let mut h = setup_one_track();
    let before = h.project().as_ref().clone();

    h.apply("Cut 1", &[EditCommand::CutRange { start: 60, end: 90 }]).unwrap();
    h.apply("Cut 2", &[EditCommand::CutRange { start: 60, end: 105 }]).unwrap();
    let cuts = removed_cuts(h.project());
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[0].frames, 75);
    assert!((cuts[0].seconds - 2.5).abs() < 1e-6);

    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cuts[0].left_clip.clone(), right_clip: cuts[0].right_clip.clone() }],
    )
    .unwrap();
    assert_eq!(h.project().track("v1").unwrap().clips, before.track("v1").unwrap().clips);
    assert!(removed_cuts(h.project()).is_empty());
}

#[test]
fn transition_and_different_looks_stay_valid_when_restoring() {
    let mut h = setup_one_track();
    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 90 }]).unwrap();
    let cut = removed_cuts(h.project())[0].clone();
    let tr = Transition { kind: TransitionKind::Crossfade, frames: 10 };
    h.apply(
        "Style right",
        &[
            EditCommand::SetTransition { clip: cut.right_clip.clone(), transition: Some(tr) },
            EditCommand::UpdateClip {
                clip: cut.left_clip.clone(),
                volume: None,
                fade_in: None,
                fade_out: None,
                transform: Some(Transform { scale: 1.2, ..Transform::default() }),
                fit: None,
                motion: Some(Motion::PunchIn),
                color: Some(ColorAdjust { contrast: 0.2, ..ColorAdjust::default() }),
                text: None,
                style: None,
                behind: None,
                duck: None,
                glide: None,
            },
        ],
    )
    .unwrap();

    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cut.left_clip.clone(), right_clip: cut.right_clip.clone() }],
    )
    .unwrap();
    let clips = &h.project().track("v1").unwrap().clips;
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].end(), clips[1].start);
    assert_eq!(clips[0].duration, 90);
    assert!((clips[0].transform.scale - 1.2).abs() < 1e-6);
    assert_eq!(clips[0].motion, Motion::PunchIn);
    assert_eq!(clips[1].transition, Some(tr));
    assert!(removed_cuts(h.project()).is_empty());
}

#[test]
fn tiny_skips_are_ignored_and_wrong_ids_error() {
    let mut h = setup_one_track();
    // Cut 2 frames (0.067 s < 0.1 s): should not be listed.
    h.apply("Tiny cut", &[EditCommand::CutRange { start: 30, end: 32 }]).unwrap();
    assert!(removed_cuts(h.project()).is_empty());

    // Wrong ids return clear errors.
    let err = h
        .apply(
            "Bad",
            &[EditCommand::RestoreCut { left_clip: "nope".into(), right_clip: "also_nope".into() }],
        )
        .unwrap_err();
    assert!(err.message.contains("unknown clip"), "unexpected error: {}", err.message);

    // Same clip twice is not neighbouring clips.
    let c1 = h.project().track("v1").unwrap().clips[0].id.clone();
    let err = h
        .apply("Same", &[EditCommand::RestoreCut { left_clip: c1.clone(), right_clip: c1 }])
        .unwrap_err();
    assert!(err.message.contains("neighbouring"), "unexpected error: {}", err.message);
}

#[test]
fn locked_follower_track_blocks_restore_like_cut_does() {
    let mut h = setup_one_track();
    h.apply(
        "Add title",
        &[EditCommand::AddText {
            text: "After".into(),
            at: 120,
            duration: 60,
            track: Some("t1".into()),
            style: None,
        }],
    )
    .unwrap();
    h.apply("Cut", &[EditCommand::CutRange { start: 30, end: 60 }]).unwrap();
    let cut = removed_cuts(h.project())[0].clone();
    h.apply(
        "Lock text",
        &[EditCommand::UpdateTrack { track: "t1".into(), muted: None, hidden: None, locked: Some(true), name: None }],
    )
    .unwrap();
    let err = h
        .apply(
            "Bring back",
            &[EditCommand::RestoreCut { left_clip: cut.left_clip, right_clip: cut.right_clip }],
        )
        .unwrap_err();
    assert!(err.message.contains("locked"), "unexpected error: {}", err.message);
}

#[test]
fn spanning_video_without_source_headroom_stays_whole() {
    let mut h = setup_one_track();
    h.apply(
        "Add short broll",
        &[
            EditCommand::AddAsset { asset: video_asset("short", 2.0, vec![]) },
            EditCommand::AddClip {
                asset: "short".into(),
                track: Some("v2".into()),
                at: Some(40),
                source_in: 0.0,
                source_out: Some(2.0),
                fit: Some(Fit::Fit),
            },
        ],
    )
    .unwrap();
    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 120 }]).unwrap();
    // Place another short clip spanning the cut join (frame 60) with no headroom left.
    let v2_id = h.project().track("v2").unwrap().clips[0].id.clone();
    h.apply("Delete old", &[EditCommand::DeleteClips { clips: vec![v2_id], ripple: false }]).unwrap();
    h.apply(
        "Add spanning clip at end of file",
        &[EditCommand::AddClip {
            asset: "short".into(),
            track: Some("v2".into()),
            at: Some(30),
            source_in: 0.0,
            source_out: Some(2.0),
            fit: Some(Fit::Fit),
        }],
    )
    .unwrap();
    let cut = removed_cuts(h.project()).into_iter().find(|c| c.track == "v1").unwrap();
    h.apply(
        "Bring back",
        &[EditCommand::RestoreCut { left_clip: cut.left_clip, right_clip: cut.right_clip }],
    )
    .unwrap();
    let broll = &h.project().track("v2").unwrap().clips;
    assert_eq!(broll.len(), 1);
    assert_eq!(broll[0].start, 30);
    assert_eq!(broll[0].duration, 60);
}

#[test]
fn words_preview_shortens_long_text_cleanly() {
    let cut = genshorts_core::RemovedCut {
        track: "v1".into(),
        left_clip: "c1".into(),
        right_clip: "c2".into(),
        at: 30,
        source_from: 1.0,
        source_to: 4.0,
        seconds: 3.0,
        frames: 90,
        words: "one two three four five six seven eight nine ten".split(' ').map(String::from).collect(),
    };
    let short = cut.words_preview(18);
    assert!(short.ends_with('…'), "expected ellipsis: {short}");
    assert!(short.chars().count() <= 18, "too long: {short}");
}
