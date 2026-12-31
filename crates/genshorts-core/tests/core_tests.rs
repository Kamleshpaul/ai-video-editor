use genshorts_core::*;
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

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
                    // A video's own sound can be on an audio track by itself.
                    let fits = match t.kind {
                        TrackKind::Video => asset.kind != AssetKind::Audio,
                        TrackKind::Audio => asset.kind != AssetKind::Image,
                        TrackKind::Text => false,
                    };
                    assert!(fits, "clip {} on wrong track kind", c.id);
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

    // Empty text hides a word from captions. It keeps its place, so the others keep their numbers.
    let hide = |index| EditCommand::EditWord { asset: aid.clone(), index, text: "  ".into() };
    let say = |index, text: &str| EditCommand::EditWord { asset: aid.clone(), index, text: text.into() };
    h.apply("place", &[place(&aid, None)]).unwrap();
    h.apply("fix two at once", &[hide(0), say(1, "Hello")]).unwrap();
    let shown = |h: &History| timeline_words(h.project()).iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    assert_eq!(shown(&h), ["Hello"]);
    h.apply("back", &[say(0, "Um,")]).unwrap();
    assert_eq!(shown(&h), ["Um,", "Hello"]);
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
                glide: None,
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
    let t2 = h.apply("add_t", &[EditCommand::AddTrack { kind: TrackKind::Text, name: Some("Notes".into()), below: false }]).unwrap()[0].created[0].clone();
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
    assert!(h.apply("nan_vol", &[EditCommand::UpdateClip { clip: c.clone(), volume: Some(f32::NAN), fade_in: None, fade_out: None, transform: None, fit: None, motion: None, color: None, text: None, style: None, behind: None, duck: None, glide: None }]).is_err());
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

/// Any edit at all, sensible or not. With `rippling`, none that leaves a gap in the story.
fn random_edit(rng: &mut Rng, p: &Project, step: usize, rippling: bool) -> EditCommand {
    fn pick(rng: &mut Rng, from: Vec<&Id>, missing: &str) -> Id {
        if from.is_empty() || rng.usize(12) == 0 { missing.into() } else { from[rng.usize(from.len())].clone() }
    }
    let clip = |rng: &mut Rng| pick(rng, p.tracks.iter().flat_map(|t| &t.clips).map(|c| &c.id).collect(), "missing_clip");
    let asset = |rng: &mut Rng| pick(rng, p.assets.iter().map(|a| &a.id).collect(), "missing_asset");
    let a_track = |rng: &mut Rng| pick(rng, p.tracks.iter().map(|t| &t.id).collect(), "missing_track");
    let track = |rng: &mut Rng| if rng.usize(3) == 0 { None } else { Some(a_track(rng)) };
    let max_t = p.duration().max(60) + 30;
    let kinds = [
        TransitionKind::Crossfade, TransitionKind::DipToBlack, TransitionKind::Flash, TransitionKind::SlideLeft,
        TransitionKind::Zoom, TransitionKind::Whip, TransitionKind::Spin, TransitionKind::Glitch, TransitionKind::Circle,
    ];
    let transition = |rng: &mut Rng| rng.bool().then(|| Transition { kind: kinds[rng.usize(kinds.len())], frames: rng.i64(0, 40) });
    match rng.usize(27) {
        0 | 1 => EditCommand::AddClip {
            asset: asset(rng),
            track: track(rng),
            at: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
            source_in: f64::from(rng.f32(-0.5, 4.0)),
            source_out: if rng.bool() { Some(f64::from(rng.f32(0.0, 9.0))) } else { None },
            fit: None,
        },
        2 => EditCommand::AddText {
            text: if rng.usize(10) == 0 { "".into() } else { format!("Title {step}") },
            at: rng.i64(-5, max_t),
            duration: rng.i64(-2, 90),
            track: track(rng),
            style: None,
        },
        3 => EditCommand::Split { at: rng.i64(-2, max_t), clip: if rng.bool() { Some(clip(rng)) } else { None } },
        4 => {
            let clips = (0..=rng.usize(3)).map(|_| clip(rng)).collect();
            EditCommand::DeleteClips { clips, ripple: rippling || rng.bool() }
        }
        5 => {
            let start = rng.i64(-5, max_t);
            EditCommand::CutRange { start, end: start + rng.i64(-5, 60) }
        }
        6 => {
            let first = rng.usize(6);
            EditCommand::CutWords { asset: "vid1".into(), ranges: vec![(first, first + rng.usize(3))] }
        }
        7 => EditCommand::RemoveSilences {
            min_seconds: f64::from(rng.f32(0.05, 1.5)),
            keep_seconds: f64::from(rng.f32(0.0, 0.3)),
        },
        8 => EditCommand::Trim {
            clip: clip(rng),
            start: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
            end: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None },
            ripple: rippling || rng.bool(),
        },
        9 | 10 => EditCommand::MoveClip { clip: clip(rng), start: rng.i64(-5, max_t), track: track(rng) },
        11 => EditCommand::SetSpeed { clip: clip(rng), speed: if rng.usize(15) == 0 { f32::NAN } else { rng.f32(0.05, 8.5) } },
        12 | 13 => EditCommand::UpdateClip {
            clip: clip(rng),
            volume: if rng.bool() { Some(rng.f32(-0.5, 4.5)) } else { None },
            fade_in: if rng.bool() { Some(rng.i64(-2, 40)) } else { None },
            fade_out: if rng.bool() { Some(rng.i64(-2, 40)) } else { None },
            transform: None,
            fit: None,
            motion: Some(Motion::PunchIn),
            color: None,
            text: None,
            style: None,
            behind: rng.bool().then(|| rng.usize(4) != 0),
            duck: if rng.usize(4) == 0 { Some(rng.f32(-1.0, 61.0)) } else { None },
            glide: None,
        },
        14 => EditCommand::SetTransition { clip: clip(rng), transition: transition(rng) },
        15 => EditCommand::SetAllTransitions { transition: transition(rng) },
        16 => EditCommand::AddTrack { kind: [TrackKind::Video, TrackKind::Text, TrackKind::Audio][rng.usize(3)], name: None, below: rng.usize(3) == 0 },
        17 => EditCommand::RemoveTrack { track: a_track(rng) },
        18 => EditCommand::UpdateTrack {
            track: a_track(rng),
            muted: Some(rng.bool()),
            hidden: None,
            locked: Some(rng.usize(6) == 0),
            name: None,
        },
        19 => EditCommand::SetCanvas { width: None, height: None, fps: Some([24, 25, 30, 60, 0][rng.usize(5)]), background: None },
        20 => EditCommand::DuplicateClip { clip: clip(rng), at: if rng.bool() { Some(rng.i64(-5, max_t)) } else { None } },
        21 => EditCommand::DetachAudio { clip: clip(rng) },
        22 => EditCommand::SetEffects {
            clip: clip(rng),
            effects: (0..rng.usize(6)).map(|_| Effect { kind: EffectKind::Glow, amount: rng.f32(-0.1, 1.1) }).collect(),
        },
        24 | 25 => EditCommand::SetLayout {
            layout: Layout::ALL[rng.usize(Layout::ALL.len())],
            from: rng.bool().then(|| rng.i64(-5, max_t)),
            to: rng.bool().then(|| rng.i64(-5, max_t)),
            track: track(rng),
            size: rng.bool().then(|| rng.f32(0.0, 1.1)),
            focus_x: rng.bool().then(|| rng.f32(-0.1, 1.1)),
            focus_y: None,
            glide: rng.bool().then(|| rng.i64(-2, 40)),
        },
        23 if rng.usize(6) == 0 => EditCommand::RemoveAsset { asset: asset(rng) },
        23 => EditCommand::EditWord { asset: "vid1".into(), index: rng.usize(6), text: ["", "word", " "][rng.usize(3)].into() },
        _ if rng.bool() => EditCommand::AddComment { at: rng.i64(-5, max_t), text: "here".into(), area: None },
        _ => EditCommand::AddAsset { asset: random_asset(rng) },
    }
}

/// One of four files; adding one that is there already changes nothing.
fn random_asset(rng: &mut Rng) -> Asset {
    match rng.usize(4) {
        0 => {
            let mut a = sample_video("vid1", "a.mp4", 8.0);
            let words = vec![w("One", 0.5, 0.9), w("two", 1.8, 2.2), w("three", 3.5, 3.9), w("four", 5.2, 5.7), w("five", 6.5, 7.0)];
            a.transcript = Some(Transcript { locale: "en-US".into(), words });
            a
        }
        1 => sample_video("vid2", "b.mp4", 5.0),
        2 => sample_image("img1", "i.png"),
        _ => sample_audio("aud1", "m.mp3", 10.0),
    }
}

/// The footage the story shows at a frame: whose, how far in, and how fast.
fn moment(p: &Project, frame: Frame) -> Option<(Id, f64, f64)> {
    let clip = p.track("v1")?.clips.iter().find(|c| c.contains(frame))?;
    match &clip.content {
        ClipContent::Media { asset, speed, .. } => Some((asset.clone(), p.source_time(clip, frame)?, f64::from(*speed))),
        ClipContent::Text { .. } => None,
    }
}

/// How many times the story shows that moment of that file.
fn times_shown(p: &Project, asset: &str, second: f64) -> usize {
    let clips = p.track("v1").unwrap().clips.iter().filter(|c| c.asset_id() == Some(asset));
    // The frame a clip ends on isn't shown, however the seconds were rounded.
    clips.filter(|c| (p.source_time(c, c.start).unwrap()..p.source_time(c, c.end()).unwrap() - 1e-6).contains(&second)).count()
}

#[test]
fn random_edits_never_break_a_project_and_undo_cleanly() {
    let folder = scratch("random");
    let path = folder.join("reel.genshorts");
    let (mut ok, mut refused) = (0, 0);
    for seed in 1..=24u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let rippling = seed % 2 == 0;
        let mut h = History::new(Project::default());
        for _ in 0..12 {
            let asset = random_asset(&mut rng);
            h.apply("import", &[EditCommand::AddAsset { asset }]).unwrap();
        }
        let mut kept: Vec<(usize, Project)> = Vec::new();
        for step in 0..700 {
            let command = random_edit(&mut rng, h.project(), step, rippling);
            let before = (**h.project()).clone();
            let depth = h.depth();
            println!("{command:?}");
            match h.apply("edit", std::slice::from_ref(&command)) {
                Ok(_) => ok += 1,
                Err(_) => {
                    refused += 1;
                    assert_eq!(**h.project(), before, "refused, but changed something: {command:?}");
                }
            }
            if h.depth() > depth && h.depth().is_multiple_of(40) {
                kept.push((h.depth(), (**h.project()).clone()));
            }
            let p = h.project();
            assert_invariants(p);
            for t in &p.tracks {
                assert!(t.clips.iter().all(|c| !c.behind || t.kind != TrackKind::Audio && t.id != "v1"), "{command:?}");
            }
            assert!(caption_cues(p).windows(2).all(|c| c[0].end <= c[1].start) && caption_cues(p).iter().all(|c| c.start < c.end));
            if rippling {
                assert_v1_gapless(p);
            }
            // The file says the same, and there is nothing in it to put right.
            if step % 10 == 0 {
                let json = serde_json::to_vec(&**p).unwrap();
                std::fs::write(&path, &json).unwrap();
                assert_eq!(Project::load(&path).unwrap(), serde_json::from_slice(&json).unwrap(), "after {command:?}");
            }
        }
        while let Some((depth, then)) = kept.pop() {
            while h.depth() > depth && h.undo().is_some() {}
            if h.depth() == depth {
                assert_eq!(**h.project(), then);
            }
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(ok > 6000 && refused > 1000, "{ok} edits worked and {refused} were refused");
}

#[test]
fn titles_never_lose_their_moment() {
    let mut followed = 0;
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0xD134_2543_DE82_EF95));
        let mut h = History::new(Project::default());
        for _ in 0..12 {
            let asset = random_asset(&mut rng);
            h.apply("import", &[EditCommand::AddAsset { asset }]).unwrap();
        }
        for i in 0..8 {
            let id = h.project().assets[rng.usize(h.project().assets.len())].id.clone();
            h.apply("place", &[place(&id, None), title("on it", i * 70 + rng.i64(0, 40), 30)]).unwrap();
        }
        for step in 0..40 {
            let command = random_edit(&mut rng, h.project(), step, true);
            // These are told where to put a title, or keep it in place while the story is another.
            let text: Vec<Id> = h.project().tracks.iter().filter(|t| t.kind == TrackKind::Text).flat_map(|t| &t.clips).map(|c| c.id.clone()).collect();
            let moves_a_title = match &command {
                EditCommand::MoveClip { clip, .. } | EditCommand::Trim { clip, .. } => text.contains(clip),
                EditCommand::UpdateTrack { .. } => true,
                _ => false,
            };
            let before = Arc::clone(h.project());
            if h.apply("edit", std::slice::from_ref(&command)).is_err() || moves_a_title {
                // Every track follows only while it is unlocked.
                let open = h.project().tracks.iter().map(|t| EditCommand::UpdateTrack { track: t.id.clone(), muted: None, hidden: None, locked: Some(false), name: None });
                h.apply("unlock", &open.collect::<Vec<_>>()).unwrap();
                continue;
            }
            let now = h.project();
            for id in text {
                let (Some((_, old)), Some((_, new))) = (before.clip(&id), now.clip(&id)) else { continue };
                let Some((asset, second, speed)) = moment(&before, old.start) else { continue };
                if let EditCommand::MoveClip { clip, .. } = &command
                    && let (Some((from, was)), Some((to, is))) = (before.clip(clip), now.clip(clip))
                    && from.id == "v1"
                    && to.id != "v1"
                    && was.contains(old.start)
                {
                    // It left the story, and what was over it went along.
                    assert!((new.start - is.start - (old.start - was.start)).abs() <= 3, "seed {seed}: {command:?}");
                    continue;
                }
                // A picture is the same at every moment, and of two alike there is no telling which.
                if before.asset(&asset).is_some_and(|a| a.kind == AssetKind::Image) || times_shown(&before, &asset, second) > 1 {
                    continue;
                }
                let near = 3.0 / before.seconds(1).recip().min(now.seconds(1).recip()) * speed;
                let still = moment(now, new.start).is_some_and(|(a, s, faster)| a == asset && (s - second).abs() <= near.max(near / speed * faster));
                followed += usize::from(still && old.start != new.start);
                assert!(
                    still || times_shown(now, &asset, second) == 0,
                    "seed {seed}: {command:?} took a title from {asset} {second:.2} s (frame {}) to {:?} (frame {})",
                    old.start,
                    moment(now, new.start),
                    new.start
                );
            }
        }
    }
    assert!(followed > 500, "only {followed} titles had to follow");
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
    h.apply("Comment", &[EditCommand::AddComment { at: 300, text: "  too slow ".into(), area: None }]).unwrap();
    let comment = h.project().comments[0].clone();
    assert_eq!((comment.text.as_str(), h.project().comment_frame(&comment)), ("too slow", 300));

    // Three seconds go from before it, then the footage it is about goes too.
    h.apply("Cut", &[EditCommand::CutRange { start: 60, end: 150 }]).unwrap();
    assert_eq!(h.project().comment_frame(&comment), 210);
    h.apply("Cut", &[EditCommand::CutRange { start: 200, end: 220 }]).unwrap();
    assert_eq!(h.project().comment_frame(&comment), 300);

    h.apply("Fix", &[EditCommand::UpdateComment { comment: comment.id.clone(), text: None, done: Some(true), area: None }]).unwrap();
    assert_eq!(h.project().open_comments().count(), 0);
    h.undo();
    assert_eq!(h.project().open_comments().count(), 1, "undoing the fix asks for it again");

    assert!(h.apply("Empty", &[EditCommand::AddComment { at: 0, text: "  ".into(), area: None }]).is_err());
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
    EditCommand::UpdateClip { clip: clip.into(), volume: None, fade_in: None, fade_out: None, transform: None, fit: None, motion: None, color: None, text: None, style: None, behind, duck, glide: None }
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

/// Puts an asset on v1, or wherever it belongs, at `at` or the end.
fn place(asset: &str, at: Option<Frame>) -> EditCommand {
    EditCommand::AddClip { asset: asset.into(), track: None, at, source_in: 0.0, source_out: None, fit: None }
}

fn title(text: &str, at: Frame, duration: Frame) -> EditCommand {
    EditCommand::AddText { text: text.into(), at, duration, track: None, style: None }
}

/// Where each title and overlay is: its text or asset, start and end.
fn laid_over(p: &Project) -> Vec<(String, Frame, Frame)> {
    let clips = p.tracks.iter().filter(|t| t.id != "v1" && t.kind != TrackKind::Audio).flat_map(|t| &t.clips);
    let mut all: Vec<_> = clips
        .map(|c| match &c.content {
            ClipContent::Text { text, .. } => (text.clone(), c.start, c.end()),
            ClipContent::Media { asset, .. } => (asset.clone(), c.start, c.end()),
        })
        .collect();
    all.sort_by_key(|c| c.1);
    all
}

/// Three clips of 3 s, 2 s and 4 s on v1 (frames 0..90, 90..150 and 150..270), a title over the
/// middle of each, and one after the end.
fn story() -> (History, Vec<Id>) {
    let mut h = History::new(Project::default());
    let assets = [("a", 3.0), ("b", 2.0), ("c", 4.0), ("new", 1.0)];
    for (id, seconds) in assets {
        h.apply("import", &[EditCommand::AddAsset { asset: sample_video(id, &format!("{id}.mp4"), seconds) }]).unwrap();
    }
    let ids = ["a", "b", "c"].map(|a| h.apply("place", &[place(a, None)]).unwrap()[0].created[0].clone());
    h.apply("titles", &[title("on a", 30, 30), title("on b", 100, 40), title("on c", 180, 60), title("end", 280, 30)]).unwrap();
    (h, ids.to_vec())
}

fn at(name: &str, start: Frame, end: Frame) -> (String, Frame, Frame) {
    (name.into(), start, end)
}

#[test]
fn titles_stay_on_their_moments_when_the_story_gets_longer() {
    let (mut h, _) = story();
    // Between a and b.
    h.apply("insert", &[place("new", Some(90))]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on a", 30, 60), at("on b", 130, 170), at("on c", 210, 270), at("end", 310, 340)]);
    assert_v1_gapless(h.project());
    // At the end nothing has to make way.
    h.undo();
    h.apply("append", &[place("new", None)]).unwrap();
    assert_eq!(laid_over(h.project())[3], at("end", 280, 310));
    // A copy makes the rest wait too.
    let (mut h, ids) = story();
    h.apply("copy", &[EditCommand::DuplicateClip { clip: ids[0].clone(), at: None }]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on a", 30, 60), at("on b", 190, 230), at("on c", 270, 330), at("end", 370, 400)]);
}

#[test]
fn titles_stay_on_their_moments_when_a_clip_changes_speed() {
    let (mut h, ids) = story();
    h.apply("overlay", &[EditCommand::AddClip {
        asset: "new".into(),
        track: Some("v2".into()),
        at: Some(110),
        source_in: 0.0,
        source_out: Some(0.5),
        fit: None,
    }])
    .unwrap();
    // b is over in half the time: what was over its middle still is.
    h.apply("faster", &[EditCommand::SetSpeed { clip: ids[1].clone(), speed: 2.0 }]).unwrap();
    assert_eq!(
        laid_over(h.project()),
        [at("on a", 30, 60), at("on b", 95, 115), at("new", 100, 108), at("on c", 150, 210), at("end", 250, 280)]
    );
    // And twice as slow as at first. An overlay can't outlast its file, which is a second long.
    h.undo();
    h.apply("slower", &[EditCommand::SetSpeed { clip: ids[1].clone(), speed: 0.5 }]).unwrap();
    assert_eq!(
        laid_over(h.project()),
        [at("on a", 30, 60), at("on b", 110, 190), at("new", 130, 160), at("on c", 240, 300), at("end", 340, 370)]
    );
    assert_invariants(h.project());
}

#[test]
fn titles_go_along_when_clips_change_places() {
    // c first: c 0..120, a 120..210, b 210..270.
    let (mut h, ids) = story();
    let to = |clip: &Id, start, track: Option<&str>| EditCommand::MoveClip { clip: clip.clone(), start, track: track.map(Into::into) };
    h.apply("first", &[to(&ids[2], 0, None)]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on c", 30, 90), at("on a", 150, 180), at("on b", 220, 260), at("end", 280, 310)]);
    assert_v1_gapless(h.project());

    // b becomes an overlay over a, and the story closes up behind it.
    let (mut h, ids) = story();
    h.apply("lift", &[to(&ids[1], 10, Some("v2"))]).unwrap();
    assert_eq!(
        laid_over(h.project()),
        [at("b", 10, 70), at("on b", 20, 30), at("on a", 30, 60), at("on c", 120, 180), at("end", 220, 250)]
    );
    // And back into the story, before a. It may not stay behind the person it is now.
    let change = change(&ids[1], Some(true), None);
    h.apply("back", &[change, to(&ids[1], 0, Some("v1"))]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on b", 80, 90), at("on a", 90, 120), at("on c", 180, 240), at("end", 280, 310)]);
    assert!(!h.project().clip(&ids[1]).unwrap().1.behind);
    assert_invariants(h.project());
}

#[test]
fn trimming_both_ends_keeps_titles_on_their_moments() {
    let (mut h, ids) = story();
    // b was longer before: trimmed to 100..140 it runs from 90 to 130.
    let trim = |start, end| EditCommand::Trim { clip: ids[1].clone(), start: Some(start), end: Some(end), ripple: true };
    h.apply("shorter", &[trim(100, 140)]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on a", 30, 60), at("on b", 90, 130), at("on c", 160, 220), at("end", 260, 290)]);
    // Both ends back out again in one go: everything returns to where it was.
    h.apply("longer", &[trim(80, 140)]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on a", 30, 60), at("on b", 100, 140), at("on c", 180, 240), at("end", 280, 310)]);
    // A head further out and a tail further in, at once.
    h.apply("shorter", &[trim(100, 140)]).unwrap();
    h.apply("mixed", &[trim(80, 120)]).unwrap();
    assert_eq!(laid_over(h.project())[2], at("on c", 160, 220));
    assert_v1_gapless(h.project());
}

#[test]
fn deleting_closes_the_story_and_nothing_else() {
    let (mut h, ids) = story();
    let first_title = h.project().track("t1").unwrap().clips[0].id.clone();
    h.apply("title", &[EditCommand::DeleteClips { clips: vec![first_title], ripple: true }]).unwrap();
    assert_eq!(laid_over(h.project()), [at("on b", 100, 140), at("on c", 180, 240), at("end", 280, 310)]);

    // The file of b goes: like deleting b, with what is over it.
    h.apply("crossfade", &[EditCommand::SetTransition {
        clip: ids[2].clone(),
        transition: Some(Transition { kind: TransitionKind::Crossfade, frames: 10 }),
    }])
    .unwrap();
    h.apply("file", &[EditCommand::RemoveAsset { asset: "b".into() }]).unwrap();
    assert_v1_gapless(h.project());
    assert_eq!(laid_over(h.project()), [at("on c", 120, 180), at("end", 220, 250)]);
    assert!(h.project().clip(&ids[2]).unwrap().1.transition.is_some(), "c comes right after a now");
}

#[test]
fn a_cut_shortens_titles_and_pictures_without_breaking_them() {
    let (mut h, _) = story();
    h.apply("photo", &[
        EditCommand::AddAsset { asset: sample_image("pic", "pic.png") },
        EditCommand::AddClip { asset: "pic".into(), track: Some("v2".into()), at: Some(20), source_in: 0.0, source_out: Some(2.0), fit: None },
        EditCommand::AddClip { asset: "new".into(), track: Some("v2".into()), at: Some(200), source_in: 0.0, source_out: None, fit: None },
    ])
    .unwrap();
    // Inside the photo and the first title, and inside the overlaid video.
    h.apply("cut", &[EditCommand::CutRange { start: 40, end: 50 }, EditCommand::CutRange { start: 200, end: 205 }]).unwrap();
    assert_eq!(
        laid_over(h.project()),
        [
            at("pic", 20, 70),
            at("on a", 30, 50),
            at("on b", 90, 130),
            at("on c", 170, 225),
            at("new", 190, 200),
            at("new", 200, 215),
            at("end", 265, 295)
        ],
        "only the video is in two pieces"
    );
}

#[test]
fn another_frame_rate_keeps_clips_together_and_comments_in_place() {
    let mut h = History::new(Project::default());
    h.apply("import", &[EditCommand::AddAsset { asset: sample_video("a", "a.mp4", 60.0) }]).unwrap();
    // Awkward lengths, so that rounding each on its own would leave gaps.
    for i in 0..20 {
        let from = f64::from(i) * 1.1;
        h.apply("place", &[EditCommand::AddClip {
            asset: "a".into(),
            track: None,
            at: None,
            source_in: from,
            source_out: Some(from + 0.37 + f64::from(i % 5) * 0.09),
            fit: None,
        }])
        .unwrap();
    }
    // Up to the very end of the file, where there is no frame to spare.
    h.apply("last", &[EditCommand::AddClip { asset: "a".into(), track: None, at: Some(40), source_in: 59.51, source_out: None, fit: None }]).unwrap();
    h.apply("fades", &[EditCommand::SetAllTransitions { transition: Some(Transition { kind: TransitionKind::Crossfade, frames: 6 }) }]).unwrap();
    h.apply("note", &[EditCommand::AddComment { at: 150, text: "here".into(), area: None }]).unwrap();
    for fps in [24, 60, 25, 30, 50] {
        let seconds = h.project().seconds(h.project().comments[0].at);
        h.apply("fps", &[EditCommand::SetCanvas { width: None, height: None, fps: Some(fps), background: None }]).unwrap();
        assert_v1_gapless(h.project());
        let clips = &h.project().track("v1").unwrap().clips;
        assert!(clips.iter().skip(1).all(|c| c.transition.is_some()), "{fps} fps lost a crossfade");
        let now = h.project().seconds(h.project().comments[0].at);
        assert!((now - seconds).abs() < 0.05, "{fps}: the comment went from {seconds} to {now}");
        assert_invariants(h.project());
    }
}

/// One clip of someone saying `words`.
fn talk(words: Vec<Word>, seconds: f64) -> (History, Id) {
    let mut h = History::new(Project::default());
    let mut asset = sample_video("talk", "talk.mp4", seconds);
    asset.transcript = Some(Transcript { locale: "en-US".into(), words });
    h.apply("import", &[EditCommand::AddAsset { asset }]).unwrap();
    let id = h.apply("place", &[place("talk", None)]).unwrap()[0].created[0].clone();
    (h, id)
}

#[test]
fn a_word_hidden_from_captions_is_still_speech() {
    let (mut h, _) = talk(vec![w("So", 0.2, 0.5), w("um", 1.2, 1.8), w("yes", 2.4, 2.8)], 3.0);
    let loud = speech_curve(h.project());
    h.apply("hide", &[EditCommand::EditWord { asset: "talk".into(), index: 1, text: String::new() }]).unwrap();
    assert_eq!(timeline_words(h.project()).len(), 2);
    assert_eq!(speech_curve(h.project()), loud, "music stays down while it is said");
    h.apply("pauses", &[EditCommand::RemoveSilences { min_seconds: 0.5, keep_seconds: 0.1 }]).unwrap();
    let kept: f64 = h.project().track("v1").unwrap().clips.iter().map(|c| h.project().seconds(c.duration)).sum();
    assert!(kept > 1.7, "cut a spoken word: only {kept} s left");
}

#[test]
fn what_is_heard_twice_is_captioned_once() {
    let (mut h, id) = talk(vec![w("Hello", 0.2, 0.6), w("world", 0.7, 1.1)], 2.0);
    let shown = |h: &History| timeline_words(h.project()).iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    h.apply("sound apart", &[EditCommand::DetachAudio { clip: id.clone() }]).unwrap();
    assert_eq!(shown(&h), ["Hello", "world"], "from the sound, not from the silent picture");
    h.apply("both heard", &[change(&id, None, None), EditCommand::UpdateClip {
        clip: id.clone(),
        volume: Some(1.0),
        fade_in: None,
        fade_out: None,
        transform: None,
        fit: None,
        motion: None,
        color: None,
        text: None,
        style: None,
        behind: None,
        duck: None,
        glide: None,
    }])
    .unwrap();
    assert_eq!(shown(&h), ["Hello", "world"]);
    // Said again later is another matter.
    h.apply("again", &[EditCommand::DuplicateClip { clip: id, at: None }]).unwrap();
    assert_eq!(shown(&h), ["Hello", "world", "Hello", "world"]);
}

#[test]
fn every_caption_gets_time_on_screen() {
    // Two words in the same thirtieth of a second, the first of them the end of a sentence.
    let (h, _) = talk(vec![w("Go.", 0.500, 0.505), w("Now", 0.506, 0.9), w("then.", 1.0, 1.3)], 2.0);
    let cues = caption_cues(h.project());
    assert!(cues.iter().all(|c| c.end > c.start), "{cues:?}");
    assert_eq!(cues.iter().map(|c| c.words.len()).sum::<usize>(), 3);
}

#[test]
fn a_picture_can_begin_earlier() {
    let mut h = History::new(Project::default());
    h.apply("import", &[EditCommand::AddAsset { asset: sample_image("pic", "pic.png") }]).unwrap();
    let add = EditCommand::AddClip { asset: "pic".into(), track: Some("v2".into()), at: Some(60), source_in: 0.0, source_out: Some(1.0), fit: None };
    let id = h.apply("place", &[add]).unwrap()[0].created[0].clone();
    h.apply("earlier", &[EditCommand::Trim { clip: id, start: Some(20), end: None, ripple: false }]).unwrap();
    assert_eq!(laid_over(h.project()), [at("pic", 20, 90)]);
}

#[test]
fn new_things_find_an_unlocked_track() {
    let mut h = History::new(Project::default());
    h.apply("import", &[EditCommand::AddAsset { asset: sample_audio("song", "song.mp3", 5.0) }]).unwrap();
    let lock = |track: &str| EditCommand::UpdateTrack { track: track.into(), muted: None, hidden: None, locked: Some(true), name: None };
    h.apply("lock", &[lock("t1"), lock("a1")]).unwrap();
    h.apply("add", &[title("Hi", 0, 30), place("song", Some(0))]).unwrap();
    assert!(h.project().track("t1").unwrap().clips.is_empty() && h.project().track("a1").unwrap().clips.is_empty());
    assert_eq!(h.project().tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 2);
    // A length rounded on its way here is no mistake; one that is far off is.
    let until = |out| EditCommand::AddClip { asset: "song".into(), track: None, at: None, source_in: 1.0, source_out: Some(out), fit: None };
    h.apply("rounded", &[until(5.04)]).unwrap();
    assert!(h.apply("too long", &[until(7.0)]).is_err());
}

#[test]
fn a_turn_can_be_undone_however_many_steps_came_before() {
    let mut h = History::new(Project::default());
    for i in 0..250 {
        h.apply("rename", &[EditCommand::Rename { name: format!("Reel {i}") }]).unwrap();
    }
    let before = h.depth();
    for i in 0..3 {
        h.apply("turn", &[EditCommand::Rename { name: format!("Turn {i}") }]).unwrap();
    }
    assert_eq!(h.depth() - before, 3);
    for _ in 0..3 {
        h.undo();
    }
    assert_eq!((h.project().name.as_str(), h.depth()), ("Reel 249", before));
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("genshorts-core-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn saving_twice_at_once_never_breaks_the_file() {
    let folder = scratch("saves");
    let path = folder.join("reel.genshorts");
    std::thread::scope(|s| {
        for n in 0..8usize {
            let path = &path;
            s.spawn(move || {
                // Of different lengths: a mix of two would not be a project.
                let p = Project { name: "x".repeat(1 + n * 4000), ..Project::default() };
                for _ in 0..10 {
                    p.save(path).unwrap();
                }
            });
        }
        for _ in 0..50 {
            if path.exists() {
                Project::load(&path).unwrap();
            }
        }
    });
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "leftovers beside the project");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_comment_can_be_about_a_part_of_the_picture() {
    let mut h = History::new(Project::default());
    let add = |area: Option<Area>| EditCommand::AddComment { at: 0, text: "bigger".into(), area };
    let title = Area { x: 0.1, y: 0.2, w: 0.5, h: 0.1 };
    h.apply("Comment", &[add(Some(title)), add(None)]).unwrap();
    assert_eq!(h.project().comments.iter().map(|c| c.area).collect::<Vec<_>>(), [Some(title), None]);

    // It is in the file, and a comment without one is written as it always was.
    let mut file = serde_json::to_value(h.project().as_ref()).unwrap();
    assert!(file["comments"][1].get("area").is_none());
    assert_eq!(serde_json::from_value::<Project>(file.clone()).unwrap().comments, h.project().comments);

    // Other changes leave it alone.
    let id = h.project().comments[0].id.clone();
    let update = |area| EditCommand::UpdateComment { comment: id.clone(), text: Some("smaller".into()), done: None, area };
    h.apply("Words", &[update(None)]).unwrap();
    assert_eq!(h.project().comments[0].area, Some(title));
    let whole = Area { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
    h.apply("Place", &[update(Some(whole))]).unwrap();
    assert_eq!(h.project().comments[0].area, Some(whole));

    for (bad, about) in [
        (Area { x: f32::NAN, ..title }, "area.x"),
        (Area { y: -0.1, ..title }, "area.y"),
        (Area { w: 0.005, ..title }, "area.w"),
        (Area { h: 0.9, ..title }, "inside the canvas"),
    ] {
        for edit in [add(Some(bad)), update(Some(bad))] {
            let why = h.apply("Bad", &[edit]).unwrap_err().to_string();
            assert!(why.contains(about), "{why}");
        }
    }

    let folder = scratch("comment-area");
    let path = folder.join("reel.genshorts");
    file["comments"][0]["area"]["w"] = json!(7.0);
    std::fs::write(&path, file.to_string()).unwrap();
    let opened = Project::load(&path).unwrap();
    assert_eq!((opened.comments.len(), opened.comments[0].area), (2, None), "the words are kept");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_area_drawn_anywhere_is_one_a_comment_can_have() {
    let mut h = History::new(Project::default());
    for (a, b) in [((0.7, 0.9), (0.2, 0.3)), ((-3.0, 0.5), (4.0, 0.5)), ((1.0, 1.0), (1.0, 1.0)), ((0.9999, 0.0), (1.2, -1.0))] {
        h.apply("Comment", &[EditCommand::AddComment { at: 0, text: "x".into(), area: Some(Area::between(a, b)) }]).unwrap();
    }
    let first = h.project().comments[0].area.unwrap();
    assert!((first.x - 0.2).abs() < 1e-6 && (first.h - 0.6).abs() < 1e-6);
}

#[test]
fn a_damaged_file_opens_as_a_sound_project() {
    let folder = scratch("damaged");
    let path = folder.join("reel.genshorts");
    let open = |json: serde_json::Value| {
        std::fs::write(&path, json.to_string()).unwrap();
        let p = Project::load(&path).unwrap();
        assert_invariants(&p);
        assert_eq!(caption_cues(&p).len(), 0);
        p
    };
    let clip = |id: &str, start: i64, duration: i64, asset: &str| json!({
        "id": id, "start": start, "duration": duration, "volume": 1e39,
        "content": { "type": "media", "asset": asset, "source_in": 0.0, "speed": 0.0 },
        "fade_in": 900, "transition": { "kind": "crossfade", "frames": -4 },
    });
    let mut asset = serde_json::to_value(sample_video("m1", "a.mp4", 10.0)).unwrap();
    asset["transcript"] = json!({ "locale": "en", "words": [] });
    let p = open(json!({
        "canvas": { "width": 1, "height": 90000, "fps": 0, "background": "#000000" },
        "assets": [asset],
        "tracks": [
            { "id": "v1", "name": "Video", "kind": "video", "clips": [clip("c1", 50, 60, "m1"), clip("c1", -20, 60, "m1"), clip("c2", 80, 9000, "m1"), clip("c3", 0, 10, "gone")] },
        ],
    }));
    let v1 = p.track("v1").unwrap();
    assert_eq!(v1.clips.iter().map(|c| (c.start, c.duration)).collect::<Vec<_>>(), [(0, 60), (60, 60), (120, 300)]);
    open(json!({ "tracks": [] }));
    open(json!({}));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn transitions_at_both_ends_of_a_clip_never_meet() {
    let clip = |start: Frame, duration: Frame, kind: TransitionKind| -> Clip {
        serde_json::from_value(serde_json::json!({
            "id": format!("c{start}"), "start": start, "duration": duration,
            "content": { "type": "media", "asset": "a" },
            "transition": { "kind": kind, "frames": 40 },
        }))
        .unwrap()
    };
    let (a, b, c) = (clip(0, 30, TransitionKind::Flash), clip(30, 11, TransitionKind::Whip), clip(41, 30, TransitionKind::Whip));
    let (_, into_b) = b.transition_reach(Some(&a)).unwrap();
    let (out_of_b, _) = c.transition_reach(Some(&b)).unwrap();
    assert!(into_b + out_of_b <= b.duration, "{into_b} + {out_of_b}");
    assert_eq!(a.transition_reach(None), Some((0, 15)));
    assert_eq!(b.transition_reach(None), None, "a whip needs a shot to come from");
}

#[test]
fn a_layout_moves_the_speaker_aside_and_back() {
    let mut h = History::new(Project::default());
    h.apply("add", &[EditCommand::AddAsset { asset: sample_video("talk", "a.mp4", 10.0) }]).unwrap();
    h.apply("add", &[EditCommand::AddClip { asset: "talk".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None }]).unwrap();
    let layout = |layout: Layout, from: Option<Frame>, to: Option<Frame>| EditCommand::SetLayout {
        layout, from, to, track: None, size: None, focus_x: Some(0.3), focus_y: None, glide: Some(10),
    };
    let made = h.apply("aside", &[layout(Layout::BottomLeft, Some(60), Some(150))]).unwrap();
    assert_eq!(made[0].created.len(), 2);
    let p = h.project();
    let clips = &p.track("v1").unwrap().clips;
    assert_eq!(clips.iter().map(|c| (c.start, c.duration)).collect::<Vec<_>>(), [(0, 60), (60, 90), (150, 150)]);
    let places: Vec<_> = clips.iter().map(|c| Layout::of(&p.canvas, &c.transform)).collect();
    assert_eq!(places, [Some(Layout::Full), Some(Layout::BottomLeft), Some(Layout::Full)]);

    // It starts where it was, is on the way half way through, and then stays.
    let card = &clips[1];
    assert_eq!(p.transform_at(card, 60), clips[0].transform);
    let middle = p.transform_at(card, 65);
    assert!((middle.width - (1.0 + card.transform.width) / 2.0).abs() < 1e-4);
    assert_eq!(p.transform_at(card, 70), card.transform);
    assert_eq!(p.transform_at(&clips[2], 150), card.transform);
    assert_eq!(card.transform.focus_x, 0.3);

    // Inside the canvas, corners and all.
    for l in Layout::ALL {
        let t = l.place(&p.canvas, l.usual_size(&p.canvas), (0.5, 0.5), Transform::default());
        assert!(t.x.abs() + t.width / 2.0 <= 0.5001 && t.y.abs() + t.height / 2.0 <= 0.5001, "{l:?} {t:?}");
        assert_eq!(Layout::of(&p.canvas, &t), Some(l));
        // As large and as small as it may be it is still what it is, on any canvas.
        for (width, height) in [(1080, 1920), (1920, 1080), (1080, 1080)] {
            let canvas = Canvas { width, height, ..p.canvas };
            for size in [l.sizes().0, l.sizes().1] {
                assert_eq!(Layout::of(&canvas, &l.place(&canvas, size, (0.5, 0.5), Transform::default())), Some(l), "{size} on {width}x{height}");
            }
        }
    }

    // The shot before is cut away: nothing to come from, so it is just there.
    h.apply("cut", &[EditCommand::DeleteClips { clips: vec![h.project().track("v1").unwrap().clips[0].id.clone()], ripple: true }]).unwrap();
    let p = h.project();
    let first = &p.track("v1").unwrap().clips[0];
    assert_eq!(p.transform_at(first, 0), first.transform);

    for wrong in [layout(Layout::Top, Some(50), Some(50)), layout(Layout::Top, Some(5000), Some(5100))] {
        h.apply("wrong", &[wrong]).unwrap_err();
    }
}

#[test]
fn a_canvas_of_another_shape_keeps_everyone_in_their_place() {
    let mut h = History::new(Project::default());
    h.apply("add", &[EditCommand::AddAsset { asset: sample_video("talk", "a.mp4", 100.0) }]).unwrap();
    h.apply("add", &[EditCommand::AddClip { asset: "talk".into(), track: None, at: None, source_in: 0.0, source_out: None, fit: None }]).unwrap();
    let all = [Layout::Top, Layout::Bottom, Layout::TopLeft, Layout::BottomRight, Layout::Framed, Layout::TopRight, Layout::Full];
    let sizes = [None, Some(0.4), None, Some(0.5), None, Some(0.12), None];
    for (i, (layout, size)) in all.into_iter().zip(sizes).enumerate() {
        let from = i as Frame * 100;
        h.apply("put", &[EditCommand::SetLayout { layout, from: Some(from), to: Some(from + 100), track: None, size, focus_x: Some(0.3), focus_y: None, glide: Some(10) }]).unwrap();
    }
    let clips = |h: &History| h.project().track("v1").unwrap().clips.clone();
    // What is somewhere of its own stays there.
    let last = clips(&h)[7].id.clone();
    let own = Transform { x: 0.1, scale: 1.3, ..Transform::default() };
    h.apply("own", &[serde_json::from_value(serde_json::json!({ "op": "update_clip", "clip": last, "transform": own })).unwrap()]).unwrap();
    let before = clips(&h);
    let shape = |h: &mut History, w: u32, tall: u32| h.apply("shape", &[EditCommand::SetCanvas { width: Some(w), height: Some(tall), fps: None, background: None }]).map(|_| ()).unwrap();
    shape(&mut h, 1920, 1080);
    let canvas = h.project().canvas;
    let wide = clips(&h);
    let places: Vec<_> = wide.iter().take(7).map(|c| Layout::of(&canvas, &c.transform).unwrap()).collect();
    assert_eq!(places, [Layout::Left, Layout::Right, Layout::TopLeft, Layout::BottomRight, Layout::Framed, Layout::TopRight, Layout::Full]);
    for c in wide.iter().filter(|c| Layout::of(&canvas, &c.transform).is_some_and(Layout::is_card)) {
        let (w, tall) = (c.transform.width * 1920.0, c.transform.height * 1080.0);
        assert!((tall / w - 1.2).abs() < 0.01, "{w} x {tall}");
    }
    assert_eq!((wide[0].transform.focus_x, wide[7].transform), (0.3, before[7].transform));
    // And back, by way of a square.
    shape(&mut h, 1080, 1080);
    shape(&mut h, 1080, 1920);
    for (a, b) in before.iter().zip(clips(&h)).filter(|(a, _)| a.transform.width != 0.12) {
        let near = |f: fn(&Transform) -> f32| (f(&a.transform) - f(&b.transform)).abs() < 1e-3;
        assert!(near(|t| t.x) && near(|t| t.y) && near(|t| t.width) && near(|t| t.height), "{:?} {:?}", a.transform, b.transform);
    }
}

#[test]
fn a_backdrop_lies_under_the_main_video() {
    let mut h = History::new(Project::default());
    h.apply("add", &[EditCommand::AddAsset { asset: sample_image("img", "i.png") }]).unwrap();
    let under = h.apply("under", &[EditCommand::AddTrack { kind: TrackKind::Video, name: Some("Backdrop".into()), below: true }]).unwrap()[0].created[0].clone();
    let p = h.project();
    assert_eq!((p.tracks[0].id.as_str(), p.tracks[1].id.as_str(), p.main_track()), (under.as_str(), "v1", Some(1)));
    // An overlay that finds its track full goes to one above the video, not under it.
    let add = |track: &str| EditCommand::AddClip { asset: "img".into(), track: Some(track.into()), at: Some(0), source_in: 0.0, source_out: None, fit: None };
    h.apply("one", &[add("v2")]).unwrap();
    h.apply("two", &[add("v2")]).unwrap();
    assert!(h.project().tracks[0].clips.is_empty());
    h.apply("backdrop", &[add(&under)]).unwrap();
    assert_eq!(h.project().tracks[0].clips.len(), 1);
    // Nor does another backdrop go over the person when the first is in its place.
    let main = |h: &History| h.project().main_track().unwrap();
    let above = |h: &History| h.project().tracks[main(h)..].iter().map(|t| t.clips.len()).sum::<usize>();
    let before = (main(&h), above(&h));
    h.apply("again", &[add(&under)]).unwrap();
    let first = h.project().track(&under).unwrap().clips[0].id.clone();
    h.apply("copy", &[EditCommand::DuplicateClip { clip: first.clone(), at: Some(0) }]).unwrap();
    assert_eq!((main(&h), above(&h)), (before.0 + 2, before.1));
    h.apply("copy after it", &[EditCommand::DuplicateClip { clip: first, at: None }]).unwrap();
    assert_eq!((main(&h), h.project().track(&under).unwrap().clips.len()), (before.0 + 2, 2));
    h.apply("text", &[EditCommand::AddTrack { kind: TrackKind::Text, name: None, below: true }]).unwrap_err();
}
