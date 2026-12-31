use genshorts_core::*;
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;

fn sample_video(id: &str, name: &str, duration: f64) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/media/{name}")),
        name: name.into(),
        kind: AssetKind::Video,
        duration,
        width: 1080,
        height: 1920,
        fps: 30.0,
        has_audio: true,
        transcript: None, credit: None,
    }
}

fn sample_image(id: &str, name: &str) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/media/{name}")),
        name: name.into(),
        kind: AssetKind::Image,
        duration: 0.0,
        width: 1080,
        height: 1920,
        fps: 0.0,
        has_audio: false,
        transcript: None, credit: None,
    }
}

fn sample_audio(id: &str, name: &str, duration: f64) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/media/{name}")),
        name: name.into(),
        kind: AssetKind::Audio,
        duration,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
        transcript: None, credit: None,
    }
}

fn w(text: &str, start: f64, end: f64) -> Word {
    Word { text: text.into(), start, end }
}

fn assert_invariants(project: &Project) {
    assert!(project.canvas.width >= 16 && project.canvas.height >= 16);
    assert!(project.canvas.fps >= 1 && project.canvas.fps <= 240);

    // At least one track of each kind.
    assert!(project.tracks.iter().any(|t| t.kind == TrackKind::Video));
    assert!(project.tracks.iter().any(|t| t.kind == TrackKind::Text));
    assert!(project.tracks.iter().any(|t| t.kind == TrackKind::Audio));

    // Unique IDs across assets, tracks, clips, references.
    let mut ids = HashSet::new();
    for a in &project.assets {
        assert!(ids.insert(a.id.as_str()), "duplicate asset id {}", a.id);
        assert!(a.duration.is_finite() && a.duration >= 0.0);
        if let Some(t) = &a.transcript {
            for win in t.words.windows(2) {
                assert!(win[0].start <= win[1].start, "transcript not sorted");
            }
        }
    }
    for r in &project.references {
        assert!(ids.insert(r.id.as_str()), "duplicate reference id {}", r.id);
    }
    let fps = f64::from(project.canvas.fps);
    for t in &project.tracks {
        assert!(ids.insert(t.id.as_str()), "duplicate track id {}", t.id);
        let mut prev_end: Option<Frame> = None;
        for (i, c) in t.clips.iter().enumerate() {
            assert!(ids.insert(c.id.as_str()), "duplicate clip id {}", c.id);
            assert!(c.start >= 0, "clip {} has negative start {}", c.id, c.start);
            assert!(c.duration >= 1, "clip {} has duration {}", c.id, c.duration);
            assert!(c.fade_in >= 0 && c.fade_in <= c.duration, "bad fade_in on {}", c.id);
            assert!(c.fade_out >= 0 && c.fade_out <= c.duration, "bad fade_out on {}", c.id);
            assert!(c.volume.is_finite() && (0.0..=4.0).contains(&c.volume));
            assert!(c.transform.scale.is_finite() && c.transform.scale > 0.0);
            assert!(c.transform.opacity.is_finite() && (0.0..=1.0).contains(&c.transform.opacity));

            if let Some(pe) = prev_end {
                assert!(
                    c.start >= pe,
                    "overlap on track {}: clip {} starts at {} < prev end {}",
                    t.id,
                    c.id,
                    c.start,
                    pe
                );
            }
            // Non-solo transitions require an immediately preceding clip.
            if let Some(tr) = c.transition {
                assert!(tr.frames >= 1);
                let has_prev = i > 0 && t.clips[i - 1].end() == c.start;
                let solo = matches!(
                    tr.kind,
                    TransitionKind::DipToBlack | TransitionKind::Flash | TransitionKind::Zoom
                );
                assert!(
                    has_prev || solo,
                    "dangling {:?} transition on clip {} (track {})",
                    tr.kind,
                    c.id,
                    t.id
                );
            }
            match &c.content {
                ClipContent::Media { asset: aid, source_in, speed, .. } => {
                    let asset = project
                        .asset(aid)
                        .unwrap_or_else(|| panic!("clip {} references missing asset {}", c.id, aid));
                    assert!(source_in.is_finite() && *source_in >= 0.0);
                    assert!(speed.is_finite() && (0.1..=8.0).contains(speed));
                    if asset.kind != AssetKind::Image {
                        let span_end = source_in + (c.duration as f64 / fps) * f64::from(*speed);
                        assert!(
                            span_end <= asset.duration + 1e-4,
                            "clip {} source span ends at {:.6} > asset {} duration {:.6}",
                            c.id,
                            span_end,
                            aid,
                            asset.duration
                        );
                    }
                    let expected_kind = match asset.kind {
                        AssetKind::Audio => TrackKind::Audio,
                        AssetKind::Video | AssetKind::Image => TrackKind::Video,
                    };
                    assert_eq!(t.kind, expected_kind, "clip {} on wrong track kind", c.id);
                }
                ClipContent::Text { text, style } => {
                    assert_eq!(t.kind, TrackKind::Text);
                    assert!(!text.is_empty());
                    assert!(style.size.is_finite() && style.size >= 1.0);
                }
            }
            prev_end = Some(c.end());
        }
    }
}

fn assert_v1_gapless(project: &Project) {
    let v1 = project.track("v1").unwrap();
    let mut cursor = 0;
    for c in &v1.clips {
        assert_eq!(c.start, cursor, "gap on v1 before clip {} (expected {cursor}, got {})", c.id, c.start);
        cursor = c.end();
    }
}

#[test]
fn add_asset_dedup_and_remove_asset() {
    let mut h = History::new(Project::default());
    let mut a = sample_video("", "clip1.mp4", 10.0);
    a.transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![w("world", 1.0, 1.4), w("hello", 0.2, 0.6)],
    });
    let r1 = h.apply("add", &[EditCommand::AddAsset { asset: a.clone() }]).unwrap();
    let id = r1[0].created[0].clone();
    assert!(!id.is_empty());
    // Transcript words sorted on insert.
    assert_eq!(h.project().asset(&id).unwrap().transcript.as_ref().unwrap().words[0].text, "hello");

    // Duplicate path returns existing ID.
    let r2 = h.apply("dup", &[EditCommand::AddAsset { asset: a }]).unwrap();
    assert_eq!(r2[0].created, vec![id.clone()]);
    assert_eq!(h.project().assets.len(), 1);

    // Place clip and remove asset -> clip removed too.
    h.apply(
        "place",
        &[EditCommand::AddClip {
            asset: id.clone(),
            track: None,
            at: None,
            source_in: 0.0,
            source_out: Some(5.0),
            fit: None,
        }],
    )
    .unwrap();
    assert_eq!(h.project().track("v1").unwrap().clips.len(), 1);

    let err = h
        .apply("remove missing", &[EditCommand::RemoveAsset { asset: "nope".into() }])
        .unwrap_err();
    assert!(err.message.contains(&id), "error should name existing asset ids: {}", err.message);

    h.apply("remove", &[EditCommand::RemoveAsset { asset: id }]).unwrap();
    assert!(h.project().assets.is_empty());
    assert!(h.project().track("v1").unwrap().clips.is_empty());
    assert_invariants(h.project());
}

#[test]
fn transcript_and_edit_word() {
    let mut h = History::new(Project::default());
    let aid = h
        .apply("asset", &[EditCommand::AddAsset { asset: sample_video("v", "v.mp4", 6.0) }])
        .unwrap()[0]
        .created[0]
        .clone();

    let err = h
        .apply("edit missing transcript", &[EditCommand::EditWord { asset: aid.clone(), index: 0, text: "hi".into() }])
        .unwrap_err();
    assert!(err.message.contains("transcript"));

    h.apply(
        "transcript",
        &[EditCommand::SetTranscript {
            asset: aid.clone(),
            transcript: Transcript {
                locale: "en-US".into(),
                words: vec![w("um", 0.5, 0.8), w("helo", 1.0, 1.4)],
            },
        }],
    )
    .unwrap();
    h.apply("fix", &[EditCommand::EditWord { asset: aid.clone(), index: 1, text: "hello".into() }]).unwrap();
    assert_eq!(h.project().asset(&aid).unwrap().transcript.as_ref().unwrap().words[1].text, "hello");

    // Empty text removes word.
    h.apply("del", &[EditCommand::EditWord { asset: aid.clone(), index: 0, text: "  ".into() }]).unwrap();
    let words = &h.project().asset(&aid).unwrap().transcript.as_ref().unwrap().words;
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].text, "hello");
    assert_invariants(h.project());
}

#[test]
fn add_clip_v1_insert_splits_and_pushes_and_overlay_creates_track() {
    let mut h = History::new(Project::default());
    h.apply(
        "assets",
        &[
            EditCommand::AddAsset { asset: sample_video("a1_vid", "a.mp4", 4.0) },
            EditCommand::AddAsset { asset: sample_video("b_vid", "b.mp4", 2.0) },
            EditCommand::AddAsset { asset: sample_image("img1", "pic.png") },
        ],
    )
    .unwrap();
    let c1 = h
        .apply(
            "c1",
            &[EditCommand::AddClip {
                asset: "a1_vid".into(),
                track: None,
                at: None,
                source_in: 0.0,
                source_out: None,
                fit: None,
            }],
        )
        .unwrap()[0]
        .created[0]
        .clone();
    assert_eq!(h.project().duration(), 120);

    // Insert b at frame 60 (middle of c1): splits c1 into [0,60) and [120,180), b at [60,120).
    let cb = h
        .apply(
            "insert",
            &[EditCommand::AddClip {
                asset: "b_vid".into(),
                track: Some("v1".into()),
                at: Some(60),
                source_in: 0.0,
                source_out: None,
                fit: Some(Fit::BlurFit),
            }],
        )
        .unwrap()[0]
        .created[0]
        .clone();
    let v1 = h.project().track("v1").unwrap();
    assert_eq!(v1.clips.len(), 3);
    assert_eq!((v1.clips[0].id.as_str(), v1.clips[0].start, v1.clips[0].end()), (c1.as_str(), 0, 60));
    assert_eq!((v1.clips[1].id.as_str(), v1.clips[1].start, v1.clips[1].end()), (cb.as_str(), 60, 120));
    assert_eq!((v1.clips[2].start, v1.clips[2].end()), (120, 180));
    if let ClipContent::Media { source_in, .. } = &v1.clips[2].content {
        assert!((*source_in - 2.0).abs() < 1e-6);
    }
    assert_v1_gapless(h.project());

    // Two overlapping image overlays on v2 -> second goes onto a newly created video track.
    h.apply(
        "ov1",
        &[EditCommand::AddClip {
            asset: "img1".into(),
            track: Some("v2".into()),
            at: Some(0),
            source_in: 0.0,
            source_out: None,
            fit: None,
        }],
    )
    .unwrap();
    assert_eq!(h.project().track("v2").unwrap().clips[0].duration, 90);
    let tracks_before = h.project().tracks.len();
    h.apply(
        "ov2",
        &[EditCommand::AddClip {
            asset: "img1".into(),
            track: Some("v2".into()),
            at: Some(15),
            source_in: 0.0,
            source_out: Some(2.0),
            fit: None,
        }],
    )
    .unwrap();
    assert_eq!(h.project().tracks.len(), tracks_before + 1);
    assert_invariants(h.project());
}

#[test]
fn split_preserves_look_fades_transition_and_speed_continuity() {
    let mut h = History::new(Project::default());
    h.apply("a", &[EditCommand::AddAsset { asset: sample_video("vid", "v.mp4", 20.0) }]).unwrap();
    let c1 = h
        .apply(
            "c1",
            &[EditCommand::AddClip {
                asset: "vid".into(),
                track: None,
                at: None,
                source_in: 0.0,
                source_out: Some(2.0),
                fit: None,
            }],
        )
        .unwrap()[0]
        .created[0]
        .clone();
    let c2 = h
        .apply(
            "c2",
            &[EditCommand::AddClip {
                asset: "vid".into(),
                track: None,
                at: None,
                source_in: 2.0,
                source_out: Some(10.0),
                fit: None,
            }],
        )
        .unwrap()[0]
        .created[0]
        .clone();

    let tr = Transition { kind: TransitionKind::Crossfade, frames: 12 };
    let color = ColorAdjust { contrast: 0.3, saturation: -0.2, ..ColorAdjust::default() };
    h.apply(
        "style",
        &[
            EditCommand::SetSpeed { clip: c2.clone(), speed: 2.0 },
            EditCommand::UpdateClip {
                clip: c2.clone(),
                volume: Some(0.6),
                fade_in: Some(10),
                fade_out: Some(15),
                transform: Some(Transform { scale: 1.2, ..Transform::default() }),
                fit: Some(Fit::Fit),
                motion: Some(Motion::ZoomIn),
                color: Some(color),
                text: None,
                style: None,
                behind: None,
                duck: None,
            },
            EditCommand::SetTransition { clip: c2.clone(), transition: Some(tr) },
        ],
    )
    .unwrap();
    // c2 is [60, 180) (120 frames at 2x speed = 8.0s source from 2.0 to 10.0).
    let right_id = h.apply("split", &[EditCommand::Split { at: 105, clip: Some(c2.clone()) }]).unwrap()[0]
        .created[0]
        .clone();
    let (_, left) = h.project().clip(&c2).unwrap();
    let (_, right) = h.project().clip(&right_id).unwrap();

    assert_eq!((left.start, left.duration, left.fade_in, left.fade_out, left.transition), (60, 45, 10, 0, Some(tr)));
    assert_eq!((right.start, right.duration, right.fade_in, right.fade_out, right.transition), (105, 75, 0, 15, None));
    assert_eq!(left.volume, 0.6);
    assert_eq!(right.volume, 0.6);
    assert_eq!(left.motion, Motion::ZoomIn);
    assert_eq!(right.motion, Motion::ZoomIn);
    assert_eq!(left.color, color);
    assert_eq!(right.color, color);
    assert_eq!(left.transform.scale, 1.2);
    assert_eq!(right.transform.scale, 1.2);

    // Source continuity: left covers 45 frames at 2x = 3.0s -> right starts at 2.0 + 3.0 = 5.0s!
    match &right.content {
        ClipContent::Media { source_in, speed, fit, .. } => {
            assert!((*source_in - 5.0).abs() < 1e-6);
            assert_eq!(*speed, 2.0);
            assert_eq!(*fit, Fit::Fit);
        }
        _ => panic!("expected media"),
    }
    let _ = c1;
    assert_invariants(h.project());
}

#[test]
fn cut_range_shifts_overlays_drops_contained_text_and_keeps_music() {
    let mut h = History::new(Project::default());
    h.apply(
        "setup",
        &[
            EditCommand::AddAsset { asset: sample_video("vid", "v.mp4", 10.0) },
            EditCommand::AddAsset { asset: sample_audio("mus", "m.mp3", 10.0) },
            EditCommand::AddClip { asset: "vid".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None },
            EditCommand::AddClip { asset: "mus".into(), track: Some("a1".into()), at: Some(0), source_in: 0.0, source_out: None, fit: None },
            EditCommand::AddClip { asset: "vid".into(), track: Some("v2".into()), at: Some(150), source_in: 0.0, source_out: Some(2.0), fit: None },
            EditCommand::AddText { text: "Gone".into(), at: 70, duration: 20, track: None, style: None },
            EditCommand::AddText { text: "After".into(), at: 180, duration: 30, track: None, style: None },
        ],
    )
    .unwrap();

    // Cut [60, 120) (2 seconds).
    h.apply("cut", &[EditCommand::CutRange { start: 60, end: 120 }]).unwrap();
    assert_v1_gapless(h.project());
    assert_eq!(h.project().track("v1").unwrap().clips.iter().map(|c| c.duration).sum::<Frame>(), 240);
    // Overlay at 150 moved to 90.
    assert_eq!(h.project().track("v2").unwrap().clips[0].start, 90);
    // Text fully inside cut disappeared; "After" moved from 180 to 120.
    let t1 = h.project().track("t1").unwrap();
    assert_eq!(t1.clips.len(), 1);
    assert_eq!(t1.clips[0].start, 120);
    // Music untouched!
    assert_eq!(h.project().track("a1").unwrap().clips[0].duration, 300);
    assert_invariants(h.project());
}

#[test]
fn cut_words_cuts_trailing_pause_without_clipping_kept_words() {
    let mut h = History::new(Project::default());
    let mut vid = sample_video("vid", "talk.mp4", 6.0);
    vid.transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![
            w("Hello", 0.2, 0.6),
            w("um", 1.0, 1.4),
            // 0.6s trailing pause after "um" before "world"
            w("world", 2.0, 2.5),
            w("today", 2.8, 3.2),
        ],
    });
    h.apply(
        "setup",
        &[
            EditCommand::AddAsset { asset: vid },
            EditCommand::AddClip { asset: "vid".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None },
        ],
    )
    .unwrap();

    h.apply("cut um", &[EditCommand::CutWords { asset: "vid".into(), ranges: vec![(1, 1)] }]).unwrap();
    assert_v1_gapless(h.project());
    assert_invariants(h.project());

    // Remaining words must be Hello, world, today (um gone), and world follows quickly after Hello!
    let tw = timeline_words(h.project());
    let texts: Vec<&str> = tw.iter().map(|x| x.text.as_str()).collect();
    assert_eq!(texts, vec!["Hello", "world", "today"]);
    let gap_frames = tw[1].start - tw[0].end;
    assert!(
        h.project().seconds(gap_frames) < 0.55,
        "trailing pause after 'um' should have been cut, gap was {}s",
        h.project().seconds(gap_frames)
    );
    // Original clip duration was 180 (6s). We cut roughly [0.97s, 1.97s) ≈ 30 frames.
    let total: Frame = h.project().track("v1").unwrap().clips.iter().map(|c| c.duration).sum();
    assert!(total < 155 && total > 140, "unexpected remaining duration {total}");
}

#[test]
fn remove_silences_trims_lead_internal_trail_and_noops_without_transcript() {
    let mut h = History::new(Project::default());
    h.apply(
        "no_tr",
        &[
            EditCommand::AddAsset { asset: sample_video("raw", "raw.mp4", 4.0) },
            EditCommand::AddClip { asset: "raw".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None },
        ],
    )
    .unwrap();
    let noop = h
        .apply("sil", &[EditCommand::RemoveSilences { min_seconds: 0.5, keep_seconds: 0.1 }])
        .unwrap();
    assert!(noop[0].summary.to_lowercase().contains("no transcript"), "summary: {}", noop[0].summary);
    assert_eq!(h.project().duration(), 120);

    // Add transcript with 1.0s leading, 1.2s internal, 1.0s trailing dead air.
    h.apply(
        "tr",
        &[EditCommand::SetTranscript {
            asset: "raw".into(),
            transcript: Transcript {
                locale: "en-US".into(),
                words: vec![w("One", 1.0, 1.4), w("two", 2.6, 3.0)],
            },
        }],
    )
    .unwrap();
    let res = h
        .apply("sil2", &[EditCommand::RemoveSilences { min_seconds: 0.5, keep_seconds: 0.1 }])
        .unwrap();
    assert!(res[0].summary.contains("3 pauses"), "summary: {}", res[0].summary);
    assert_v1_gapless(h.project());
    assert_invariants(h.project());
    // Kept: 0.1 + 0.4 + 0.1 + 0.1 + 0.4 + 0.1 = 1.2s ≈ 36 frames.
    let total = h.project().duration();
    assert!((34..=40).contains(&total), "expected ~36 frames, got {total}");
    let tw = timeline_words(h.project());
    assert_eq!(tw.len(), 2);
}

#[test]
fn trim_move_speed_transitions_tracks_canvas() {
    let mut h = History::new(Project::default());
    h.apply(
        "setup",
        &[
            EditCommand::AddAsset { asset: sample_video("v1a", "1.mp4", 5.0) },
            EditCommand::AddAsset { asset: sample_video("v2a", "2.mp4", 5.0) },
            EditCommand::AddAsset { asset: sample_video("v3a", "3.mp4", 5.0) },
        ],
    )
    .unwrap();
    let c1 = h.apply("c1", &[EditCommand::AddClip { asset: "v1a".into(), track: None, at: None, source_in: 1.0, source_out: Some(3.0), fit: None }]).unwrap()[0].created[0].clone();
    let c2 = h.apply("c2", &[EditCommand::AddClip { asset: "v2a".into(), track: None, at: None, source_in: 0.0, source_out: Some(2.0), fit: None }]).unwrap()[0].created[0].clone();
    let c3 = h.apply("c3", &[EditCommand::AddClip { asset: "v3a".into(), track: None, at: None, source_in: 0.0, source_out: Some(2.0), fit: None }]).unwrap()[0].created[0].clone();

    // Trim c1 tail shorter with ripple.
    h.apply("trim", &[EditCommand::Trim { clip: c1.clone(), start: None, end: Some(45), ripple: true }]).unwrap();
    assert_v1_gapless(h.project());
    assert_eq!(h.project().clip(&c2).unwrap().1.start, 45);

    // Move c3 to start of v1 -> reorders gapless.
    h.apply("move", &[EditCommand::MoveClip { clip: c3.clone(), start: 0, track: None }]).unwrap();
    let v1 = h.project().track("v1").unwrap();
    assert_eq!(v1.clips.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec![c3.as_str(), c1.as_str(), c2.as_str()]);
    assert_v1_gapless(h.project());

    // SetAllTransitions applies to cuts (indices 1 and 2, not 0).
    let tr = Transition { kind: TransitionKind::SlideLeft, frames: 8 };
    h.apply("all_tr", &[EditCommand::SetAllTransitions { transition: Some(tr) }]).unwrap();
    let v1 = h.project().track("v1").unwrap();
    assert_eq!(v1.clips[0].transition, None);
    assert_eq!(v1.clips[1].transition, Some(tr));
    assert_eq!(v1.clips[2].transition, Some(tr));

    // Deleting c3 with ripple drops c1's dangling SlideLeft transition!
    h.apply("del_c3", &[EditCommand::DeleteClips { clips: vec![c3], ripple: true }]).unwrap();
    assert_eq!(h.project().clip(&c1).unwrap().1.transition, None);
    assert_eq!(h.project().clip(&c2).unwrap().1.transition, Some(tr));
    assert_v1_gapless(h.project());

    // SetTransition rejects Crossfade on first clip.
    let err = h.apply("bad_tr", &[EditCommand::SetTransition { clip: c1.clone(), transition: Some(Transition { kind: TransitionKind::Crossfade, frames: 6 }) }]).unwrap_err();
    assert!(err.message.contains("dip_to_black"));

    // DipToBlack allowed on first clip.
    h.apply("solo_tr", &[EditCommand::SetTransition { clip: c1.clone(), transition: Some(Transition { kind: TransitionKind::DipToBlack, frames: 10 }) }]).unwrap();

    // Locking v1 refuses edits.
    h.apply("lock", &[EditCommand::UpdateTrack { track: "v1".into(), muted: None, hidden: None, locked: Some(true), name: None }]).unwrap();
    let err = h.apply("blocked", &[EditCommand::SetSpeed { clip: c1, speed: 2.0 }]).unwrap_err();
    assert!(err.message.contains("locked") && err.message.contains("v1"));
    h.apply("unlock", &[EditCommand::UpdateTrack { track: "v1".into(), muted: None, hidden: None, locked: Some(false), name: None }]).unwrap();

    // AddTrack / RemoveTrack rules.
    let t2 = h.apply("add_t", &[EditCommand::AddTrack { kind: TrackKind::Text, name: Some("Notes".into()) }]).unwrap()[0].created[0].clone();
    assert!(h.apply("rm_v1", &[EditCommand::RemoveTrack { track: "v1".into() }]).is_err());
    assert!(h.apply("rm_last_a", &[EditCommand::RemoveTrack { track: "a1".into() }]).is_err());
    h.apply("rm_t2", &[EditCommand::RemoveTrack { track: t2 }]).unwrap();

    // SetCanvas fps rescales positions.
    let dur_before = h.project().duration();
    h.apply("fps60", &[EditCommand::SetCanvas { width: None, height: None, fps: Some(60), background: None }]).unwrap();
    assert_eq!(h.project().duration(), dur_before * 2);
    assert_invariants(h.project());
}

#[test]
fn captions_speed_split_repeat_and_srt() {
    let mut h = History::new(Project::default());
    let mut a1 = sample_video("a1v", "first.mp4", 10.0);
    a1.transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![
            w("Hello", 0.0, 0.5),
            w("world!", 0.6, 1.0),
            w("Next", 2.0, 2.5),
            w("line.", 2.6, 3.0),
        ],
    });
    let mut a2 = sample_video("a2v", "second.mp4", 5.0);
    a2.transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![w("Other", 0.0, 0.5)],
    });
    h.apply(
        "setup",
        &[
            EditCommand::AddAsset { asset: a1 },
            EditCommand::AddAsset { asset: a2 },
            EditCommand::AddClip { asset: "a1v".into(), track: None, at: None, source_in: 0.0, source_out: Some(4.0), fit: None },
            // Repeat same asset later at 2x speed.
            EditCommand::AddClip { asset: "a1v".into(), track: None, at: None, source_in: 0.0, source_out: Some(1.0), fit: None },
            EditCommand::AddClip { asset: "a2v".into(), track: None, at: None, source_in: 0.0, source_out: Some(1.0), fit: None },
        ],
    )
    .unwrap();
    let v1 = h.project().track("v1").unwrap();
    let repeat_id = v1.clips[1].id.clone();
    h.apply(
        "speed_and_split",
        &[
            EditCommand::SetSpeed { clip: repeat_id, speed: 2.0 },
            // Split right at a word midpoint boundary (frame 15 = 0.5s).
            EditCommand::Split { at: 15, clip: None },
        ],
    )
    .unwrap();

    let words = timeline_words(h.project());
    // 4 words in clip 1 (across split, no duplicate!) + 2 words in repeated clip + 1 word in a2v = 7.
    assert_eq!(words.len(), 7, "words: {words:?}");
    let texts: Vec<&str> = words.iter().map(|x| x.text.as_str()).collect();
    assert_eq!(texts, vec!["Hello", "world!", "Next", "line.", "Hello", "world!", "Other"]);

    let cues = caption_cues(h.project());
    // Breaks on sentence punctuation ("world!"), pause > 0.6s, sentence ("line."), different asset.
    assert!(cues.len() >= 4, "cues: {cues:?}");
    for pair in cues.windows(2) {
        assert!(pair[0].end <= pair[1].start, "cues overlapped: {pair:?}");
    }

    let srt = to_srt(h.project());
    assert!(srt.contains("00:00:00,000 -->"));
    assert!(srt.contains("Hello world!"));
    assert!(srt.contains("Other"));

    // Turning captions off empties cues and SRT.
    h.apply("off", &[EditCommand::SetCaptions { enabled: false }]).unwrap();
    assert!(caption_cues(h.project()).is_empty());
    assert!(to_srt(h.project()).is_empty());
}

#[test]
fn style_presets_are_distinct_default_first_and_high_contrast() {
    let presets = StylePack::presets();
    assert!(presets.len() >= 8);
    assert_eq!(presets[0], StylePack::default());
    assert_eq!(presets[0].name, "Clean");

    let mut names = HashSet::new();
    let mut fonts = HashSet::new();
    let mut highlights = HashSet::new();
    let mut anims = HashSet::new();
    let mut grades = 0usize;

    for p in &presets {
        assert!(names.insert(p.name.as_str()), "duplicate preset name {}", p.name);
        assert!(p.name.len() <= 16, "preset name too long: {}", p.name);
        fonts.insert(p.caption.font.as_str());
        highlights.insert(format!("{:?}", p.caption.highlight));
        anims.insert(format!("{:?}", p.caption.animation));
        if !p.grade.is_neutral() {
            grades += 1;
        }
        // Check readable luminance on caption text vs backing (box/stroke/shadow).
        let luma = |c: Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        let text_l = luma(p.caption.color);
        if let Some(bg) = p.caption.background {
            let bg_l = luma(bg);
            assert!((text_l - bg_l).abs() > 0.45, "low box contrast in {}", p.name);
        } else {
            let edge_l = if p.caption.stroke_width > 0.0 {
                luma(p.caption.stroke_color)
            } else {
                luma(p.caption.shadow_color)
            };
            assert!((text_l - edge_l).abs() > 0.45, "low contrast in {}", p.name);
        }
        // JSON round trip.
        let json = serde_json::to_string(p).unwrap();
        let back: StylePack = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, p);
    }
    assert!(fonts.len() >= 8);
    assert!(highlights.len() >= 4);
    assert!(anims.len() >= 4);
    assert!(grades >= 7);
}

#[test]
fn patch_style_rfc7396_colours_and_unknown_key_errors() {
    let mut h = History::new(Project::default());
    h.apply(
        "patch",
        &[EditCommand::PatchStyle {
            patch: json!({
                "caption": {
                    "font": "Futura",
                    "color": "#FFF",
                    "highlight_color": "#00E5FF80",
                    "background": "#123456CC"
                },
                "grade": { "contrast": 0.25 },
                "transition": "whip"
            }),
        }],
    )
    .unwrap();
    assert_eq!(h.project().style.caption.font, "Futura");
    assert_eq!(h.project().style.caption.color, Rgba::WHITE);
    assert_eq!(h.project().style.caption.background, Rgba::parse("#123456CC"));
    assert_eq!(h.project().style.grade.contrast, 0.25);
    assert_eq!(h.project().style.transition, Some(TransitionKind::Whip));

    // RFC 7396 null removes optional fields.
    h.apply(
        "clear_opts",
        &[EditCommand::PatchStyle {
            patch: json!({ "transition": null, "caption": { "background": null } }),
        }],
    )
    .unwrap();
    assert_eq!(h.project().style.transition, None);
    assert_eq!(h.project().style.caption.background, None);

    // Reject nulling a required non-Option field.
    assert!(
        h.apply("null_req", &[EditCommand::PatchStyle { patch: json!({ "caption": { "font": null } }) }])
            .is_err()
    );

    // Unknown keys at top level, nested, and with null value must name the bad key.
    for (bad_patch, bad_key) in [
        (json!({ "captin": { "font": "Futura" } }), "captin"),
        (json!({ "caption": { "fnt": "Futura" } }), "fnt"),
        (json!({ "grade": { "exposur": 0.1 } }), "exposur"),
        (json!({ "bogus_null": null }), "bogus_null"),
    ] {
        let err = h.apply("bad", &[EditCommand::PatchStyle { patch: bad_patch }]).unwrap_err();
        assert!(err.message.contains(bad_key), "expected error naming {bad_key}, got: {}", err.message);
    }

    // Reject bad colour / NaN-equivalent strings / out-of-range values.
    assert!(h.apply("bad_hex", &[EditCommand::PatchStyle { patch: json!({ "accent": "#GGGGGG" }) }]).is_err());
    assert!(h.apply("bad_range", &[EditCommand::PatchStyle { patch: json!({ "grade": { "contrast": 9.0 } }) }]).is_err());
}

#[test]
fn agent_json_serde_round_trip() {
    let raw = json!([
        { "op": "rename", "name": "Coffee reel" },
        { "op": "add_clip", "asset": "m1" },
        { "op": "add_text", "text": "Morning brew", "at": 0, "duration": 60 },
        { "op": "cut_words", "asset": "m1", "ranges": [[0, 2], [5, 5]] },
        { "op": "remove_silences" },
        { "op": "delete_clips", "clips": ["c1"] },
        { "op": "patch_style", "patch": { "caption": { "font": "Didot" } } }
    ]);
    let cmds: Vec<EditCommand> = serde_json::from_value(raw).unwrap();
    assert_eq!(cmds.len(), 7);
    match &cmds[4] {
        EditCommand::RemoveSilences { min_seconds, keep_seconds } => {
            assert_eq!(*min_seconds, 0.5);
            assert_eq!(*keep_seconds, 0.1);
        }
        _ => panic!("expected RemoveSilences"),
    }
    let back = serde_json::to_string(&cmds).unwrap();
    let again: Vec<EditCommand> = serde_json::from_str(&back).unwrap();
    assert_eq!(cmds, again);
}

#[test]
fn reject_nan_inf_and_absurd_numbers() {
    let mut h = History::new(Project::default());
    h.apply("a", &[EditCommand::AddAsset { asset: sample_video("vid", "v.mp4", 5.0) }]).unwrap();
    let c = h.apply("c", &[EditCommand::AddClip { asset: "vid".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None }]).unwrap()[0].created[0].clone();

    assert!(h.apply("nan_speed", &[EditCommand::SetSpeed { clip: c.clone(), speed: f32::NAN }]).is_err());
    assert!(h.apply("inf_speed", &[EditCommand::SetSpeed { clip: c.clone(), speed: f32::INFINITY }]).is_err());
    assert!(h.apply("huge_speed", &[EditCommand::SetSpeed { clip: c.clone(), speed: 99.0 }]).is_err());
    assert!(h.apply("nan_vol", &[EditCommand::UpdateClip { clip: c.clone(), volume: Some(f32::NAN), fade_in: None, fade_out: None, transform: None, fit: None, motion: None, color: None, text: None, style: None, behind: None, duck: None }]).is_err());
    assert!(h.apply("bad_canvas", &[EditCommand::SetCanvas { width: Some(1_000_000), height: None, fps: None, background: None }]).is_err());
    assert!(h.apply("bad_fps", &[EditCommand::SetCanvas { width: None, height: None, fps: Some(0), background: None }]).is_err());
    assert!(h.apply("bad_cut", &[EditCommand::CutRange { start: -10, end: 10 }]).is_err());
    assert!(h.apply("huge_sil", &[EditCommand::RemoveSilences { min_seconds: f64::INFINITY, keep_seconds: 0.1 }]).is_err());
    assert!(h.apply("neg_src", &[EditCommand::AddClip { asset: "vid".into(), track: None, at: None, source_in: -1.0, source_out: None, fit: None }]).is_err());
    assert!(h.apply("nan_src", &[EditCommand::AddClip { asset: "vid".into(), track: None, at: None, source_in: f64::NAN, source_out: None, fit: None }]).is_err());
    assert_invariants(h.project());
}

// Deterministic xorshift64 PRNG for property-style testing.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn usize(&mut self, n: usize) -> usize {
        (self.next() as usize) % n
    }
    fn i64(&mut self, min: i64, max: i64) -> i64 {
        min + (self.next() as i64).rem_euclid((max - min + 1).max(1))
    }
    fn f32(&mut self, min: f32, max: f32) -> f32 {
        min + (self.next() as f32 / u64::MAX as f32) * (max - min)
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

#[test]
fn property_random_edits_preserve_invariants_and_undo_cleanly() {
    let mut rng = Rng(0xDEAD_BEEF_CAFE_BABEu64);
    let mut initial = Project::default();
    let mut v1 = sample_video("vid1", "a.mp4", 8.0);
    v1.transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![
            w("One", 0.5, 0.9),
            w("two", 1.8, 2.2),
            w("three", 3.5, 3.9),
            w("four", 5.2, 5.7),
            w("five", 6.5, 7.0),
        ],
    });
    let v2 = sample_video("vid2", "b.mp4", 5.0);
    let img = sample_image("img1", "i.png");
    let aud = sample_audio("aud1", "m.mp3", 10.0);
    for a in [v1, v2, img, aud] {
        apply(&mut initial, &EditCommand::AddAsset { asset: a }).unwrap();
    }

    let mut h = History::new(initial.clone());
    let mut snapshot_at_2300: Option<Project> = None;
    let mut steps_after_snapshot = 0usize;
    let mut ok_count = 0usize;
    let mut err_count = 0usize;

    for step in 0..2500 {
        let p = h.project();
        let all_clips: Vec<Id> = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id.clone())).collect();
        let all_tracks: Vec<Id> = p.tracks.iter().map(|t| t.id.clone()).collect();
        let all_assets: Vec<Id> = p.assets.iter().map(|a| a.id.clone()).collect();
        let pick_clip = |r: &mut Rng| -> Id {
            if all_clips.is_empty() || r.usize(10) == 0 {
                "missing_clip".into()
            } else {
                all_clips[r.usize(all_clips.len())].clone()
            }
        };
        let pick_track = |r: &mut Rng| -> Option<Id> {
            if all_tracks.is_empty() || r.usize(3) == 0 {
                None
            } else {
                Some(all_tracks[r.usize(all_tracks.len())].clone())
            }
        };
        let pick_asset = |r: &mut Rng| -> Id {
            if all_assets.is_empty() || r.usize(12) == 0 {
                "missing_asset".into()
            } else {
                all_assets[r.usize(all_assets.len())].clone()
            }
        };
        let max_t = p.duration().max(60) + 30;

        let cmd = match rng.usize(17) {
            0 => EditCommand::AddClip {
                asset: pick_asset(&mut rng),
                track: pick_track(&mut rng),
                at: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
                source_in: rng.f32(-0.5, 4.0) as f64,
                source_out: if rng.bool() { Some(rng.f32(0.0, 9.0) as f64) } else { None },
                fit: None,
            },
            1 => EditCommand::AddText {
                text: if rng.usize(10) == 0 { "".into() } else { format!("Title {step}") },
                at: rng.i64(-5, max_t),
                duration: rng.i64(-2, 90),
                track: pick_track(&mut rng),
                style: None,
            },
            2 => EditCommand::Split {
                at: rng.i64(-2, max_t),
                clip: if rng.bool() { Some(pick_clip(&mut rng)) } else { None },
            },
            3 => {
                let n = rng.usize(3) + 1;
                let clips: Vec<Id> = (0..n).map(|_| pick_clip(&mut rng)).collect();
                EditCommand::DeleteClips { clips, ripple: rng.bool() }
            }
            4 => {
                let s = rng.i64(-5, max_t);
                let e = s + rng.i64(-5, 60);
                EditCommand::CutRange { start: s, end: e }
            }
            5 => {
                let f = rng.usize(6);
                let l = f + rng.usize(3);
                EditCommand::CutWords { asset: "vid1".into(), ranges: vec![(f, l)] }
            }
            6 => EditCommand::RemoveSilences {
                min_seconds: rng.f32(0.05, 1.5) as f64,
                keep_seconds: rng.f32(0.0, 0.3) as f64,
            },
            7 => EditCommand::Trim {
                clip: pick_clip(&mut rng),
                start: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
                end: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
                ripple: rng.bool(),
            },
            8 => EditCommand::MoveClip {
                clip: pick_clip(&mut rng),
                start: rng.i64(-5, max_t),
                track: pick_track(&mut rng),
            },
            9 => EditCommand::SetSpeed {
                clip: pick_clip(&mut rng),
                speed: if rng.usize(15) == 0 { f32::NAN } else { rng.f32(0.05, 8.5) },
            },
            10 => EditCommand::UpdateClip {
                clip: pick_clip(&mut rng),
                volume: if rng.bool() { Some(rng.f32(-0.5, 4.5)) } else { None },
                fade_in: if rng.bool() { Some(rng.i64(-2, 40)) } else { None },
                fade_out: if rng.bool() { Some(rng.i64(-2, 40)) } else { None },
                transform: None,
                fit: None,
                motion: Some(Motion::PunchIn),
                color: None,
                text: None,
                style: None,
                behind: None,
                duck: None,
            },
            11 => EditCommand::SetTransition {
                clip: pick_clip(&mut rng),
                transition: if rng.bool() {
                    Some(Transition {
                        kind: match rng.usize(4) {
                            0 => TransitionKind::Crossfade,
                            1 => TransitionKind::DipToBlack,
                            2 => TransitionKind::Flash,
                            _ => TransitionKind::Zoom,
                        },
                        frames: rng.i64(0, 20),
                    })
                } else {
                    None
                },
            },
            12 => EditCommand::SetAllTransitions {
                transition: if rng.bool() {
                    Some(Transition { kind: TransitionKind::Crossfade, frames: 6 })
                } else {
                    None
                },
            },
            13 => EditCommand::AddTrack {
                kind: match rng.usize(3) {
                    0 => TrackKind::Video,
                    1 => TrackKind::Text,
                    _ => TrackKind::Audio,
                },
                name: None,
            },
            14 => {
                let tid = all_tracks[rng.usize(all_tracks.len())].clone();
                EditCommand::RemoveTrack { track: tid }
            }
            15 => {
                let tid = all_tracks[rng.usize(all_tracks.len())].clone();
                EditCommand::UpdateTrack {
                    track: tid,
                    muted: Some(rng.bool()),
                    hidden: None,
                    locked: Some(rng.usize(6) == 0),
                    name: None,
                }
            }
            _ => {
                let fps = match rng.usize(4) {
                    0 => 24,
                    1 => 30,
                    2 => 60,
                    _ => 0,
                };
                EditCommand::SetCanvas { width: None, height: None, fps: Some(fps), background: None }
            }
        };

        let before = (**h.project()).clone();
        let rev_before = h.revision();
        match h.apply(&format!("step {step}"), &[cmd]) {
            Ok(_) => {
                ok_count += 1;
                if step >= 2350 && h.revision() != rev_before {
                    steps_after_snapshot += 1;
                }
            }
            Err(_) => {
                err_count += 1;
                // Failed command must leave project untouched.
                assert_eq!(**h.project(), before);
                assert_eq!(h.revision(), rev_before);
            }
        }
        assert_invariants(h.project());
        if step == 2349 {
            snapshot_at_2300 = Some((**h.project()).clone());
        }
    }
    assert!(ok_count > 500, "too few valid random edits succeeded: {ok_count}");
    assert!(err_count > 50, "expected some invalid edits to be rejected: {err_count}");

    // Undo back to snapshot (well within 200-step undo limit).
    let target = snapshot_at_2300.unwrap();
    assert!(steps_after_snapshot <= 200);
    for _ in 0..steps_after_snapshot {
        assert!(h.undo().is_some());
    }
    assert_eq!(**h.project(), target);

    // Fresh short run verifying undo all the way back to initial empty project.
    let mut h2 = History::new(initial.clone());
    let mut applied = 0usize;
    for i in 0..60 {
        let rev = h2.revision();
        if h2
            .apply(
                &format!("u{i}"),
                &[EditCommand::AddClip {
                    asset: "vid1".into(),
                    track: None,
                    at: None,
                    source_in: 0.0,
                    source_out: Some(1.0),
                    fit: None,
                }],
            )
            .is_ok()
            && h2.revision() != rev
        {
            applied += 1;
        }
    }
    for _ in 0..applied {
        assert!(h2.undo().is_some());
    }
    assert_eq!(**h2.project(), initial);
    assert!(h2.undo().is_none());
}

#[test]
fn comments_stay_with_their_footage() {
    let mut h = History::new(Project::default());
    let asset = Asset {
        id: String::new(),
        path: "talk.mp4".into(),
        name: "talk".into(),
        kind: AssetKind::Video,
        duration: 20.0,
        width: 1080,
        height: 1920,
        fps: 30.0,
        has_audio: true,
        transcript: None, credit: None,
    };
    let id = h.apply("Import", &[EditCommand::AddAsset { asset }]).unwrap()[0].created[0].clone();
    h.apply("Place", &[EditCommand::AddClip {
        asset: id, track: None, at: None, source_in: 0.0, source_out: None, fit: None,
    }]).unwrap();
    h.apply("Comment", &[EditCommand::AddComment { at: 300, text: "  too slow ".into() }]).unwrap();
    let comment = h.project().comments[0].clone();
    assert_eq!((comment.text.as_str(), h.project().comment_frame(&comment)), ("too slow", 300));

    // Three seconds go from before it, then the footage it is about goes too.
    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 150 }]).unwrap();
    assert_eq!(h.project().comment_frame(&comment), 210);
    h.apply("Cut", &[EditCommand::CutRange { start: 200, end: 220 }]).unwrap();
    assert_eq!(h.project().comment_frame(&comment), 300);

    h.apply("Fix", &[EditCommand::UpdateComment { comment: comment.id.clone(), text: None, done: Some(true) }]).unwrap();
    assert_eq!(h.project().open_comments().count(), 0);
    h.undo();
    assert_eq!(h.project().open_comments().count(), 1, "undoing the fix asks for it again");

    assert!(h.apply("Empty", &[EditCommand::AddComment { at: 0, text: "  ".into() }]).is_err());
    assert!(h.apply("Gone", &[EditCommand::RemoveComment { comment: "n999".into() }]).is_err());
    h.apply("Remove", &[EditCommand::RemoveComment { comment: comment.id }]).unwrap();
    assert!(h.project().comments.is_empty());
}

#[test]
fn what_is_learned_survives_undo_and_is_no_step() {
    let mut h = History::new(Project::default());
    let asset = Asset { id: "m1".into(), path: "/a/talk.mp4".into(), name: "talk".into(), kind: AssetKind::Video, duration: 4.0, width: 1080, height: 1920, fps: 30.0, has_audio: true, transcript: None, credit: None };
    h.apply("Import", &[EditCommand::AddAsset { asset }]).unwrap();
    h.apply("Rename", &[EditCommand::Rename { name: "Mine".into() }]).unwrap();
    let transcript = Transcript { locale: "en".into(), words: vec![Word { text: "hello".into(), start: 0.0, end: 0.5 }] };
    h.learn(&EditCommand::SetTranscript { asset: "m1".into(), transcript }).unwrap();

    assert_eq!(h.undo().as_deref(), Some("Rename"), "the captions are not what gets undone");
    assert!(h.project().asset("m1").unwrap().transcript.is_some());
    h.redo();
    assert!(h.project().asset("m1").unwrap().transcript.is_some() && h.project().name == "Mine");
    h.undo();
    h.undo();
    assert!(h.project().assets.is_empty());
}

#[test]
fn joined_edits_are_one_step_and_a_preview_is_none() {
    let mut h = History::new(Project::default());
    let name = |n: &str| [EditCommand::Rename { name: n.into() }];
    let before = h.project().name.clone();
    h.apply("Rename", &name("a")).unwrap();
    h.apply_joined(&name("ab")).unwrap();
    assert_eq!(h.preview(&name("abc")).unwrap().name, "abc");
    assert_eq!((h.project().name.as_str(), h.depth()), ("ab", 1));
    h.undo();
    assert_eq!(h.project().name, before);
}

#[test]
fn a_copy_keeps_the_look_and_makes_room() {
    let mut h = History::new(Project::default());
    h.apply("setup", &[EditCommand::AddAsset { asset: sample_video("a", "a.mp4", 5.0) }]).unwrap();
    let add = |h: &mut History| {
        h.apply("add", &[EditCommand::AddClip { asset: "a".into(), track: None, at: None, source_in: 1.0, source_out: Some(3.0), fit: None }]).unwrap()[0].created[0].clone()
    };
    let (first, second) = (add(&mut h), add(&mut h));
    let look = vec![Effect { kind: EffectKind::Glow, amount: 0.7 }];
    h.apply("look", &[EditCommand::SetEffects { clip: first.clone(), effects: look.clone() }]).unwrap();
    let copy = h.apply("copy", &[EditCommand::DuplicateClip { clip: first.clone(), at: None }]).unwrap()[0].created[0].clone();
    let p = h.project();
    assert_v1_gapless(p);
    assert_eq!(p.clip(&copy).unwrap().1.start, 60);
    assert_eq!(p.clip(&copy).unwrap().1.effects, look);
    assert_eq!(p.clip(&second).unwrap().1.start, 120);

    // A title pasted over itself goes to a track of its own.
    let title = h.apply("title", &[EditCommand::AddText { text: "Hi".into(), at: 10, duration: 30, track: None, style: None }]).unwrap()[0].created[0].clone();
    let copy = h.apply("copy", &[EditCommand::DuplicateClip { clip: title.clone(), at: Some(20) }]).unwrap()[0].created[0].clone();
    assert_eq!(h.project().clip(&copy).unwrap().1.start, 20);
    assert_ne!(h.project().clip(&copy).unwrap().0.id, h.project().clip(&title).unwrap().0.id);
}

#[test]
fn what_was_cut_off_a_head_can_be_pulled_back_out() {
    let mut h = History::new(Project::default());
    h.apply("setup", &[EditCommand::AddAsset { asset: sample_video("a", "a.mp4", 5.0) }]).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        ids.push(h.apply("add", &[EditCommand::AddClip { asset: "a".into(), track: None, at: None, source_in: 1.0, source_out: Some(3.0), fit: None }]).unwrap()[0].created[0].clone());
    }
    // Both the very first clip and one with a neighbour before it; a second is all there is.
    for (id, start) in [(&ids[0], 0), (&ids[1], 90)] {
        h.apply("out", &[EditCommand::Trim { clip: id.clone(), start: Some(start - 200), end: None, ripple: true }]).unwrap();
        let clip = h.project().clip(id).unwrap().1.clone();
        assert_eq!((clip.start, clip.duration), (start, 90));
        assert_v1_gapless(h.project());
    }
}

#[test]
fn a_clips_sound_moves_to_an_audio_track() {
    let mut h = History::new(Project::default());
    h.apply("setup", &[EditCommand::AddAsset { asset: sample_video("a", "a.mp4", 5.0) }]).unwrap();
    let id = h.apply("add", &[EditCommand::AddClip { asset: "a".into(), track: None, at: None, source_in: 1.0, source_out: Some(3.0), fit: None }]).unwrap()[0].created[0].clone();
    let sound = h.apply("detach", &[EditCommand::DetachAudio { clip: id.clone() }]).unwrap()[0].created[0].clone();
    let p = h.project();
    let (track, heard) = p.clip(&sound).unwrap();
    assert_eq!(track.kind, TrackKind::Audio);
    assert_eq!((heard.start, heard.duration), (0, 60));
    assert!(matches!(heard.content, ClipContent::Media { source_in, .. } if source_in == 1.0));
    assert!((heard.volume * p.style.music_volume - 1.0).abs() < 1e-3 || heard.volume == 4.0, "as loud as before");
    assert_eq!(p.clip(&id).unwrap().1.volume, 0.0);
    assert!(h.apply("again", &[EditCommand::DetachAudio { clip: id }]).is_err());
}

fn change(clip: &str, behind: Option<bool>, duck: Option<f32>) -> EditCommand {
    EditCommand::UpdateClip { clip: clip.into(), volume: None, fade_in: None, fade_out: None, transform: None, fit: None, motion: None, color: None, text: None, style: None, behind, duck }
}

#[test]
fn words_go_behind_people_and_music_ducks_only_where_it_makes_sense() {
    let word = |text: &str, start, end| Word { text: text.into(), start, end };
    let asset = |id: &str, kind, duration| Asset {
        id: id.into(), path: id.into(), name: id.into(), kind, duration, width: 100, height: 100, fps: 30.0, has_audio: true, transcript: None, credit: None,
    };
    let assets = vec![
        Asset { transcript: Some(Transcript { locale: "en".into(), words: vec![word("one", 1.0, 1.4), word("two", 1.6, 2.0), word("three", 4.0, 4.5)] }), ..asset("talk", AssetKind::Video, 6.0) },
        asset("song", AssetKind::Audio, 6.0),
    ];
    let mut h = History::new(Project { assets, ..Project::default() });
    let add = |asset: &str, track: &str| EditCommand::AddClip { asset: asset.into(), track: Some(track.into()), at: Some(0), source_in: 0.0, source_out: None, fit: None };
    let talk = h.apply("talk", &[add("talk", "v1")]).unwrap()[0].created[0].clone();
    let song = h.apply("song", &[add("song", "a1")]).unwrap()[0].created[0].clone();
    let title = h.apply("title", &[EditCommand::AddText { text: "BIG".into(), at: 0, duration: 30, track: None, style: None }]).unwrap()[0].created[0].clone();

    assert!(h.apply("main", &[change(&talk, Some(true), None)]).is_err());
    assert!(h.apply("sound", &[change(&song, Some(true), None)]).is_err());
    assert!(h.apply("text", &[change(&title, None, Some(10.0))]).is_err());
    assert!(h.apply("much", &[change(&song, None, Some(99.0))]).is_err());
    h.apply("both", &[change(&title, Some(true), None), change(&song, None, Some(12.0))]).unwrap();
    let copy = h.apply("copy", &[EditCommand::DuplicateClip { clip: title, at: Some(60) }]).unwrap()[0].created[0].clone();
    assert!(h.project().clip(&copy).unwrap().1.behind);

    // Two words a breath apart are one stretch of speech; the third is another.
    let curve = speech_curve(h.project());
    assert_eq!(curve.len(), 8);
    let at = |s| curve_at(&curve, s);
    assert_eq!((at(0.0), at(1.2), at(1.5), at(3.0), at(4.2), at(5.9)), (0.0, 1.0, 1.0, 0.0, 1.0, 0.0));
    assert!(at(0.93) > 0.0 && at(0.93) < 1.0);

    // Saved and opened again, and left out of files that don't use it.
    let text = serde_json::to_string(&**h.project()).unwrap();
    assert_eq!(serde_json::from_str::<Project>(&text).unwrap(), **h.project());
    assert_eq!(text.matches("\"duck\"").count(), 1);
}
