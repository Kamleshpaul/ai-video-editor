//! Timeline behaviour tests: offscreen clip retention during drag/trim, transition mark rules
//! for standalone and cut transitions, and single-shape waveform node count.

use crate::scenes;
use crate::state::{AppState, TimelineDrag};
use crate::tests::{centre, click, drag_pointer, long_project, rect_of, test_runtime, transition_into};
use genshorts_core::{EditCommand, TrackKind, Transition, TransitionKind};
use rune::Runtime;

fn has_key(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn settle(rt: &mut Runtime<AppState>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

#[test]
fn select_all_does_not_build_offscreen_clips() {
    let mut rt = test_runtime(long_project);
    settle(&mut rt);

    rt.update(|s, _| s.select_all());
    settle(&mut rt);

    assert!(rt.state.selected_clips.len() > 100);
    // Clip 0 is visible at scroll=0; clip 119 is far offscreen to the right.
    assert!(has_key(&rt, "clip-long0"));
    assert!(!has_key(&rt, "clip-long119"), "offscreen selected clips must not be built");
    let built_long = rt
        .elements()
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("clip-long")))
        .count();
    assert!(built_long < 30, "expected only visible clips to be built, got {built_long}");
}

#[test]
fn moving_clip_stays_built_offscreen_while_other_selected_clips_do_not() {
    let mut rt = test_runtime(long_project);
    settle(&mut rt);

    rt.update(|s, _| {
        s.select_all();
        s.timeline_drag = TimelineDrag::MoveClip {
            clip_id: "long119".into(),
            origin_start: 119 * 60,
            origin_track: "v1".into(),
            kind: TrackKind::Video,
            duration: 60,
            label: "long119".into(),
            grab_offset_px: 0.0,
            placement: None,
            preview_pos: None,
        };
    });
    settle(&mut rt);

    assert!(has_key(&rt, "clip-long119"), "clip being moved must stay built offscreen");
    assert!(!has_key(&rt, "clip-long118"), "neighbor offscreen selected clip must not stay built");

    rt.update(|s, _| s.cancel_timeline_drag());
    settle(&mut rt);

    assert!(!has_key(&rt, "clip-long119"), "once drag ends, offscreen clip is dropped");
}

#[test]
fn trimming_clip_stays_built_offscreen_until_release() {
    let mut rt = test_runtime(long_project);
    settle(&mut rt);

    rt.update(|s, _| s.select_all());
    settle(&mut rt);

    // Start dragging the left trim handle of long0 (visible at scroll=0, unobstructed by cut marks).
    let handle = centre(rect_of(&rt, "trim-l-long0"));
    drag_pointer(&mut rt, handle, (handle.0 + 18.0, handle.1), 3);
    assert_eq!(rt.state.active_clip(), Some("long0"));

    // Scroll far right so long0 leaves the viewport while the drag is still active.
    rt.update(|s, tx| {
        s.timeline_scrolled(2000.0, 900.0);
        tx.scroll_to_x_f64(crate::hand::LANES, 2000.0);
    });
    settle(&mut rt);

    assert!(has_key(&rt, "clip-long0"), "clip being trimmed must stay built offscreen");
    assert!(!has_key(&rt, "clip-long1"), "other offscreen selected clips must not stay built");

    // Releasing clears active_clip and lets the offscreen clip drop.
    rt.pointer_up(handle.0 + 18.0, handle.1);
    settle(&mut rt);

    assert_eq!(rt.state.active_clip(), None);
    assert!(!has_key(&rt, "clip-long0"));
}

#[test]
fn standalone_transition_spans_from_start_with_only_right_handle_and_1x_drag() {
    for kind in [TransitionKind::Flash, TransitionKind::Zoom, TransitionKind::DipToBlack] {
        let mut rt = test_runtime(scenes::populate_rich_project);
        rt.update(|s, _| {
            s.zoom_ppf = 6.0;
            let _ = s.history.apply(
                "standalone transition",
                &[EditCommand::SetTransition {
                    clip: "c1".into(),
                    transition: Some(Transition { kind, frames: 12 }),
                }],
            );
            s.selected_clips.clear();
        });
        settle(&mut rt);

        let c1 = rect_of(&rt, "clip-c1");
        let span = rect_of(&rt, "cut-span-c1");
        assert!(
            (span[0] - c1[0]).abs() < 1.0,
            "{kind:?}: span should start at clip start ({}), got {}",
            c1[0],
            span[0]
        );
        assert!(
            (span[2] - 12.0 * 6.0).abs() < 1.0,
            "{kind:?}: span width should be 12*6=72, got {}",
            span[2]
        );
        assert!(!has_key(&rt, "cut-l-c1"), "{kind:?}: standalone transition must have no left handle");
        assert!(has_key(&rt, "cut-r-c1"), "{kind:?}: standalone transition must have a right handle");

        // Drag right by 30 px at zoom_ppf=6.0 -> +5 frames (NOT +10).
        let edge = centre(rect_of(&rt, "cut-r-c1"));
        drag_pointer(&mut rt, edge, (edge.0 + 30.0, edge.1), 5);
        assert_eq!(transition_into(&rt, "c1").unwrap().frames, 12, "no commit before pointer up");
        rt.pointer_up(edge.0 + 30.0, edge.1);
        settle(&mut rt);
        assert_eq!(
            transition_into(&rt, "c1").unwrap().frames,
            17,
            "{kind:?}: dragging 30px at 6 ppf must add 5 frames, not double"
        );
    }
}

#[test]
fn standalone_transition_clamps_to_half_clip_length_in_span_drag_and_card() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let (clip_dur, longest) = {
        let p = rt.state.history.project();
        let (_, c1) = p.clip("c1").unwrap();
        (c1.duration, c1.longest_transition(None))
    };
    assert_eq!(longest, (clip_dur + 1) / 2);

    rt.update(|s, _| {
        s.zoom_ppf = 6.0;
        let _ = s.history.apply(
            "too long standalone",
            &[EditCommand::SetTransition {
                clip: "c1".into(),
                transition: Some(Transition {
                    kind: TransitionKind::Flash,
                    frames: clip_dur * 2,
                }),
            }],
        );
        s.selected_clips.clear();
    });
    settle(&mut rt);

    // Drawn span is clamped to longest_transition(None).
    let span = rect_of(&rt, "cut-span-c1");
    assert!(
        (span[2] - longest as f32 * 6.0).abs() < 1.5,
        "expected width {}, got {}",
        longest as f32 * 6.0,
        span[2]
    );

    // Dragging the right handle further right cannot exceed longest_transition(None).
    let edge = centre(rect_of(&rt, "cut-r-c1"));
    drag_pointer(&mut rt, edge, (edge.0 + 120.0, edge.1), 5);
    rt.pointer_up(edge.0 + 120.0, edge.1);
    settle(&mut rt);
    assert!(
        transition_into(&rt, "c1").unwrap().frames <= longest,
        "drag must clamp to longest_transition(None) = {longest}"
    );

    // Open cut_card on c1 and verify the length slider max does not exceed longest_transition.
    let mark = centre(rect_of(&rt, "cut-c1"));
    click(&mut rt, mark);
    settle(&mut rt);
    assert!(has_key(&rt, "cut-menu-card") || has_key(&rt, "ctx-menu-card"));
    let slider = rect_of(&rt, "cut-length");
    rt.pointer_move(slider[0] + slider[2], slider[1] + slider[3] * 0.5);
    rt.pointer_down(slider[0] + slider[2], slider[1] + slider[3] * 0.5);
    rt.pointer_up(slider[0] + slider[2], slider[1] + slider[3] * 0.5);
    settle(&mut rt);
    assert!(
        transition_into(&rt, "c1").unwrap().frames <= longest,
        "cut_card slider must clamp to longest_transition(None) = {longest}"
    );
}

#[test]
fn non_standalone_transition_with_nothing_before_draws_no_span_or_handles() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.update(|s, _| {
        s.zoom_ppf = 6.0;
        let _ = s.history.apply(
            "invalid standalone crossfade",
            &[EditCommand::SetTransition {
                clip: "c1".into(),
                transition: Some(Transition {
                    kind: TransitionKind::Crossfade,
                    frames: 16,
                }),
            }],
        );
    });
    settle(&mut rt);

    assert!(!has_key(&rt, "cut-span-c1"));
    assert!(!has_key(&rt, "cut-l-c1"));
    assert!(!has_key(&rt, "cut-r-c1"));
}

#[test]
fn audio_clip_waveform_adds_no_per_bar_layout_nodes() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    settle(&mut rt);

    let els = rt.elements();
    let clip_rect = rect_of(&rt, "clip-c_m1");
    // Inside clip-c_m1, only the clip itself, title badge row + text, and 2 trim handles belong.
    let inside = els
        .iter()
        .filter(|e| {
            e.rect[0] >= clip_rect[0] - 0.5
                && e.rect[1] >= clip_rect[1] - 0.5
                && e.rect[0] + e.rect[2] <= clip_rect[0] + clip_rect[2] + 0.5
                && e.rect[1] + e.rect[3] <= clip_rect[1] + clip_rect[3] + 0.5
        })
        .count();
    assert!(inside <= 8, "waveform must not create per-bar layout nodes (found {inside} nodes in clip-c_m1)");
}

#[test]
fn a_new_picture_of_a_file_or_another_project_draws_the_timeline_afresh() {
    use crate::jobs::JobEvent;
    let mut s = crate::tests::working_state();
    let image = || genshorts_media::ThumbImage { width: 2, height: 2, rgba: vec![255; 16] };
    let sender = s.jobs_sender().unwrap();
    let mut last = s.filmstrip.version();
    for event in [
        JobEvent::Poster { asset_id: "a".into(), image: image() },
        JobEvent::Poster { asset_id: "a".into(), image: image() },
        JobEvent::Thumbnail { asset_id: "a".into(), index: 0, image: image() },
        JobEvent::Waveform { asset_id: "a".into(), peaks: vec![0.5] },
    ] {
        sender.send(event);
        s.poll(1.0);
        assert!(s.filmstrip.version() > last);
        last = s.filmstrip.version();
    }
    s.filmstrip.clear();
    assert!(s.filmstrip.version() > last, "never a number used before");
}
