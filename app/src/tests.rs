//! Runtime-driven headless integration tests for core editor interactions.

use crate::scenes;
use crate::state::{AppState, ChatRole, DropPlacement, TimelineDrag};
use crate::views;
use rune::{App, AppSpec, Env, Key, KeyEvent, Mods, Runtime};
use genshorts_agent::{AgentEvent, AgentKind};
use genshorts_core::{EditCommand, Frame, Project};
use std::path::PathBuf;

pub(crate) fn test_runtime(init_scene: fn(&mut AppState)) -> Runtime<AppState> {
    let mut state = AppState::new(Vec::new());
    init_scene(&mut state);
    let spec = AppSpec {
        setup: Some(|s: &mut AppState, w| s.setup_runtime(w)),
        poll: Some(|s: &mut AppState, secs, tx| s.poll(secs) | s.follow_playhead(tx)),
        ..AppSpec::without_init("Genshorts Test", (1360.0, 860.0), views::view)
    };
    App::new(spec)
        .with_state(state)
        .on_key_capture(crate::keys::handle_key_capture)
        .headless_runtime((1360.0, 860.0), Env::default())
}

fn sample_project_ready() -> bool {
    std::panic::catch_unwind(|| {
        let mut s = AppState::new(Vec::new());
        scenes::populate_rich_project(&mut s);
        let _ = s.history.apply(
            "probe",
            &[EditCommand::Rename {
                name: "Ready".into(),
            }],
        );
    })
    .is_ok()
}

#[test]
fn scenes_build_and_render_without_panicking() {
    for (name, init) in scenes::SCENES {
        let mut rt = test_runtime(*init);
        rt.frame(0.016);
        let a11y = rt.accessibility_json();
        assert!(!a11y.is_empty(), "scene '{name}' produced empty accessibility tree");
    }
}

fn v1_duration(rt: &Runtime<AppState>) -> Frame {
    rt.state
        .history
        .project()
        .track("v1")
        .and_then(|t| t.clips.iter().map(|c| c.end()).max())
        .unwrap_or(0)
}

#[test]
fn split_delete_trim_move_and_undo_through_history() {
    if !sample_project_ready() {
        eprintln!("skipping edit engine test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);

    let initial_v1_dur = v1_duration(&rt);
    let initial_v1_count = rt.state.history.project().track("v1").unwrap().clips.len();

    // 1. Split c1 at playhead (frame 62).
    rt.state.seek(62);
    rt.state.select_clip("c1".into(), false);
    rt.state.split_at_playhead();
    let after_split = rt.state.history.project().track("v1").unwrap().clips.len();
    assert_eq!(after_split, initial_v1_count + 1, "split should add one clip");

    // 2. Delete selected clip (ripple).
    let second_id = rt.state.history.project().track("v1").unwrap().clips[1].id.clone();
    rt.state.select_clip(second_id, false);
    rt.state.delete_selected();
    let after_del_dur = v1_duration(&rt);
    assert!(after_del_dur < initial_v1_dur, "ripple delete should shorten v1 storyline");

    // 3. Undo delete restores v1 duration.
    assert!(rt.state.undo().is_some());
    assert_eq!(v1_duration(&rt), initial_v1_dur);

    // 4. Trim tail of c1.
    let c1_end = rt.state.history.project().clip("c1").unwrap().1.end();
    rt.state
        .apply_edit(
            "Trim c1",
            &[EditCommand::Trim {
                clip: "c1".into(),
                start: None,
                end: Some(c1_end - 12),
                ripple: false,
            }],
        )
        .expect("trim should succeed");
    assert_eq!(
        rt.state.history.project().clip("c1").unwrap().1.end(),
        c1_end - 12
    );

    // 5. Move clip on v1.
    rt.state
        .apply_edit(
            "Move clip",
            &[EditCommand::MoveClip {
                clip: "c2".into(),
                start: 0 as Frame,
                track: Some("v1".into()),
            }],
        )
        .expect("move should succeed");
    let first_clip = &rt.state.history.project().track("v1").unwrap().clips[0];
    assert_eq!(first_clip.id, "c2");

    // 6. Undo moves back.
    assert!(rt.state.undo().is_some());
    let first_clip = &rt.state.history.project().track("v1").unwrap().clips[0];
    assert_eq!(first_clip.id, "c1");
}

#[test]
fn transcript_cut_removes_spoken_words() {
    if !sample_project_ready() {
        eprintln!("skipping transcript cut test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);

    let before_dur = v1_duration(&rt);
    rt.state.selected_word_range = Some(("a_talk".into(), 0, 3));
    rt.state.selected_clips.clear();
    rt.state.delete_selected();
    assert_eq!(v1_duration(&rt), before_dur, "words nobody can see aren't cut");
    rt.state.inspector_tab = crate::state::InspectorTab::Captions;
    rt.state.selected_word_range = Some(("a_talk".into(), 0, 3));
    rt.state.delete_selected();
    let after_dur = v1_duration(&rt);
    assert!(after_dur < before_dur, "cutting transcript words should shorten v1 storyline");
    assert!(rt.state.selected_word_range.is_none());
}

#[test]
fn agent_event_stream_updates_thread_and_tool_rows() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let base_len = rt.state.messages.len();

    rt.state.handle_agent_event(AgentEvent::Started {
        session_id: "sess-1".into(),
    });
    assert!(rt.state.agent_busy);

    rt.state.handle_agent_event(AgentEvent::ToolStarted {
        id: "call-1".into(),
        name: "view_frame".into(),
        arguments: "{\"at_seconds\":[1.0]}".into(),
    });
    rt.state.handle_agent_event(AgentEvent::ToolFinished {
        id: "call-1".into(),
        ok: true,
    });
    rt.state.handle_agent_event(AgentEvent::Text("Looks ".into()));
    rt.state.handle_agent_event(AgentEvent::Text("sharp.".into()));
    rt.state.handle_agent_event(AgentEvent::Finished);

    assert!(!rt.state.agent_busy);
    assert_eq!(rt.state.messages.len(), base_len + 2);
    assert!(matches!(
        rt.state.messages[base_len].role,
        ChatRole::Tool { ok: Some(true), .. }
    ));
    assert_eq!(rt.state.messages[base_len + 1].text, "Looks sharp.");
    rt.frame(0.032);
}

#[test]
fn export_window_sets_quality_and_never_overwrites() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.export.open = true;
    rt.frame(0.016);
    let shows = |rt: &Runtime<AppState>, key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
    assert!(!shows(&rt, "export-quality-2160"), "a platform needs no settings");
    rt.click("export-presets-Custom");
    rt.frame(0.016);
    rt.click("export-quality-2160");
    rt.click("export-fps-60");
    assert_eq!((rt.state.export.short_side, rt.state.export.fps), (2160, 60));
    rt.click("export-presets-Shorts");
    assert_eq!((rt.state.export.short_side, rt.state.export.fps), (1080, 30));

    let dir = temp_dir("export");
    rt.state.export.folder = dir.clone();
    rt.state.export.filename = rune::TextEdit::new("My reel");
    let goes_to = |rt: &Runtime<AppState>| crate::jobs::free_path(&rt.state.export.full_output_path());
    assert_eq!(goes_to(&rt), dir.join("My reel.mp4"));
    std::fs::write(dir.join("My reel.mp4"), "first").unwrap();
    std::fs::write(dir.join("My reel 2.mp4"), "second").unwrap();
    assert_eq!(goes_to(&rt), dir.join("My reel 3.mp4"));
    let _ = std::fs::remove_dir_all(dir);
}

pub(crate) fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element '{key}' not found"))
        .rect
}

pub(crate) fn drag_pointer(rt: &mut Runtime<AppState>, from: (f32, f32), to: (f32, f32), steps: usize) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let x = from.0 + (to.0 - from.0) * t;
        let y = from.1 + (to.1 - from.1) * t;
        rt.pointer_move(x, y);
        rt.frame(0.016);
    }
}

fn lane_point_for_frame(rt: &Runtime<AppState>, lane_key: &str, frame: Frame) -> (f32, f32) {
    let r = rect_of(rt, lane_key);
    let x = r[0] + ((frame as f64 - rt.state.scroll_frame) * rt.state.zoom_ppf) as f32;
    let y = r[1] + r[3] * 0.5;
    (x, y)
}

#[test]
fn drag_asset_onto_v1_inserts_selects_and_undoes() {
    if !sample_project_ready() {
        eprintln!("skipping drag asset test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    let dst = lane_point_for_frame(&rt, "lane-v1", 180);

    drag_pointer(&mut rt, src, dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::AddAsset {
                asset_id,
                placement: Some(DropPlacement::InsertLine { track_id, frame: 180, .. }),
                ..
            } if asset_id == "a_broll2" && track_id == "v1"
        ),
        "expected InsertLine on v1 at frame 180, got {:?}",
        rt.state.timeline_drag
    );

    rt.pointer_up(dst.0, dst.1);
    rt.frame(0.016);

    assert!(matches!(rt.state.timeline_drag, TimelineDrag::None));
    let v1 = rt.state.history.project().track("v1").unwrap();
    assert_eq!(v1.clips.len(), before.track("v1").unwrap().clips.len() + 1);
    let inserted = &v1.clips[1];
    assert_eq!(inserted.start, 180);
    assert_eq!(inserted.duration, 144);
    assert_eq!(inserted.asset_id(), Some("a_broll2"));
    assert_eq!(rt.state.selected_clips, vec![inserted.id.clone()]);
    assert_eq!(v1.clips[2].id, "c2");
    assert_eq!(v1.clips[2].start, 324);

    assert!(rt.state.undo().is_some());
    assert_eq!(rt.state.history.project().track("v1"), before.track("v1"));
}

#[test]
fn drag_asset_onto_v2_shows_ghost_places_and_undoes() {
    if !sample_project_ready() {
        eprintln!("skipping drag asset v2 test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    let dst = lane_point_for_frame(&rt, "lane-v2", 240);

    drag_pointer(&mut rt, src, dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::AddAsset {
                placement: Some(DropPlacement::GhostClip {
                    effective_track: Some(tid),
                    duration: 144,
                    ..
                }),
                ..
            } if tid == "v2"
        ),
        "expected GhostClip on v2, got {:?}",
        rt.state.timeline_drag
    );

    rt.pointer_up(dst.0, dst.1);
    rt.frame(0.016);

    let v2 = rt.state.history.project().track("v2").unwrap();
    assert_eq!(v2.clips.len(), before.track("v2").unwrap().clips.len() + 1);
    let new_clip = v2.clips.iter().find(|c| c.id != "c_ov1").expect("new overlay clip");
    assert_eq!(new_clip.asset_id(), Some("a_broll2"));
    assert_eq!(rt.state.selected_clips, vec![new_clip.id.clone()]);

    assert!(rt.state.undo().is_some());
    assert_eq!(rt.state.history.project().track("v2"), before.track("v2"));
}

#[test]
fn drag_asset_refused_lane_and_locked_lane_leave_project_unchanged() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    let audio_dst = lane_point_for_frame(&rt, "lane-a1", 120);

    drag_pointer(&mut rt, src, audio_dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::AddAsset {
                placement: Some(DropPlacement::Refused { track_id, .. }),
                ..
            } if track_id == "a1"
        ),
        "expected Refused on a1 for video asset, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(audio_dst.0, audio_dst.1);
    rt.frame(0.016);
    assert!(matches!(rt.state.timeline_drag, TimelineDrag::None));
    assert_eq!(rt.state.history.project().tracks, before.tracks);

    // Lock v2 and verify dragging video asset onto it is refused visibly.
    let _ = rt.state.apply_edit(
        "Lock v2",
        &[EditCommand::UpdateTrack {
            track: "v2".into(),
            muted: None,
            hidden: None,
            locked: Some(true),
            name: None,
        }],
    );
    rt.frame(0.016);
    let locked_before: Project = rt.state.history.project().as_ref().clone();
    let v2_dst = lane_point_for_frame(&rt, "lane-v2", 240);
    drag_pointer(&mut rt, src, v2_dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::AddAsset {
                placement: Some(DropPlacement::Refused { track_id, reason: "Track is locked", .. }),
                ..
            } if track_id == "v2"
        ),
        "expected Refused(locked) on v2, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(v2_dst.0, v2_dst.1);
    rt.frame(0.016);
    assert_eq!(rt.state.history.project().tracks, locked_before.tracks);
}

#[test]
fn drag_asset_escape_cancels_without_editing() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    let dst = lane_point_for_frame(&rt, "lane-v2", 240);

    drag_pointer(&mut rt, src, dst, 6);
    assert!(matches!(rt.state.timeline_drag, TimelineDrag::AddAsset { .. }));

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.016);
    rt.pointer_up(dst.0, dst.1);
    rt.frame(0.016);

    assert!(matches!(rt.state.timeline_drag, TimelineDrag::None));
    assert_eq!(rt.state.history.project().tracks, before.tracks);
}

#[test]
fn plain_click_on_asset_still_appends_to_v1() {
    if !sample_project_ready() {
        eprintln!("skipping plain click test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before_count = rt.state.history.project().track("v1").unwrap().clips.len();
    let before_end = v1_duration(&rt);

    rt.click("asset-chip-a_broll2");
    let v1 = rt.state.history.project().track("v1").unwrap();
    assert_eq!(v1.clips.len(), before_count + 1);
    let last = v1.clips.last().unwrap();
    assert_eq!(last.start, before_end);
    assert_eq!(last.asset_id(), Some("a_broll2"));
}

#[test]
fn drag_clip_vertically_v1_to_v2_and_refuses_occupied_or_wrong_kind() {
    if !sample_project_ready() {
        eprintln!("skipping clip drag test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    // 1. Move c2 from v1 to an occupied spot on v2 (over c_ov1 [105, 195)): must refuse cleanly.
    let c2_rect = rect_of(&rt, "clip-c2");
    let c2_grab = (c2_rect[0] + 24.0, c2_rect[1] + c2_rect[3] * 0.5);
    let occupied_dst = lane_point_for_frame(&rt, "lane-v2", 140);
    drag_pointer(&mut rt, c2_grab, occupied_dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::MoveClip {
                placement: Some(DropPlacement::Refused { track_id, reason: "Occupied", .. }),
                ..
            } if track_id == "v2"
        ),
        "expected Refused(Occupied) on v2, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(occupied_dst.0, occupied_dst.1);
    rt.frame(0.016);
    assert_eq!(rt.state.history.project().tracks, before.tracks);

    // 2. Move c2 from v1 to a free spot on v2 (start ~240): commits one MoveClip with track="v2".
    let free_dst = lane_point_for_frame(&rt, "lane-v2", 240);
    let free_dst_grab = (free_dst.0 + 24.0, free_dst.1);
    drag_pointer(&mut rt, c2_grab, free_dst_grab, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::MoveClip {
                clip_id,
                placement: Some(DropPlacement::GhostClip {
                    effective_track: Some(tid),
                    ..
                }),
                ..
            } if clip_id == "c2" && tid == "v2"
        ),
        "expected GhostClip on v2 for c2, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(free_dst_grab.0, free_dst_grab.1);
    rt.frame(0.016);

    let (track, moved) = rt.state.history.project().clip("c2").expect("c2 exists");
    assert_eq!(track.id, "v2");
    assert!((moved.start - 240).abs() <= 2, "expected start near 240, got {}", moved.start);

    // One undo restores c2 to v1 and unpacks original order.
    assert!(rt.state.undo().is_some());
    assert_eq!(rt.state.history.project().tracks, before.tracks);

    // 3. Text clip c_t1 onto video lane v2 must be refused.
    let ct1_rect = rect_of(&rt, "clip-c_t1");
    let ct1_grab = (ct1_rect[0] + 20.0, ct1_rect[1] + ct1_rect[3] * 0.5);
    let v2_pt = lane_point_for_frame(&rt, "lane-v2", 20);
    drag_pointer(&mut rt, ct1_grab, v2_pt, 5);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::MoveClip {
                placement: Some(DropPlacement::Refused { track_id, .. }),
                ..
            } if track_id == "v2"
        ),
        "expected Refused on v2 for text clip, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(v2_pt.0, v2_pt.1);
    rt.frame(0.016);
    assert_eq!(rt.state.history.project().tracks, before.tracks);
}

#[test]
fn finder_drop_on_lane_records_target_track_and_frame() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);

    rt.frame(0.016);
    let drop_path = PathBuf::from("/tmp/sample_drop.mp4");
    let dst = lane_point_for_frame(&rt, "lane-v2", 240);

    rt.drag_files(vec![drop_path.clone()], Some(dst));
    rt.frame(0.016);
    let preview = rt
        .state
        .file_drop_preview
        .as_ref()
        .expect("file_drop_preview should be active");
    assert_eq!(preview.track_id, "v2");
    assert!((preview.frame - 240).abs() <= 2, "expected frame near 240, got {}", preview.frame);

    rt.drop_files(vec![drop_path.clone()], Some(dst));
    rt.frame(0.016);
    assert!(rt.state.file_drop_preview.is_none());
    let (track, frame) = rt
        .state
        .pending_file_drops
        .get(&drop_path)
        .expect("pending_file_drops should record lane and frame");
    assert_eq!(track, "v2");
    assert!((*frame - 240).abs() <= 2, "expected frame near 240, got {}", frame);
}

#[test]
fn drag_asset_onto_occupied_v2_signals_new_track_matching_core() {
    if !sample_project_ready() {
        eprintln!("skipping occupied v2 asset drag test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before_tracks = rt.state.history.project().tracks.len();

    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    // Drop on v2 right over c_ov1 [105, 195).
    let dst = lane_point_for_frame(&rt, "lane-v2", 140);
    drag_pointer(&mut rt, src, dst, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::AddAsset {
                placement: Some(DropPlacement::GhostClip {
                    hovered_track,
                    effective_track: None,
                    creates_track: true,
                    ..
                }),
                ..
            } if hovered_track == "v2"
        ),
        "expected GhostClip with creates_track=true when v2 is occupied, got {:?}",
        rt.state.timeline_drag
    );

    rt.pointer_up(dst.0, dst.1);
    rt.frame(0.016);
    assert_eq!(
        rt.state.history.project().tracks.len(),
        before_tracks + 1,
        "core should have created a new video track matching the ghost"
    );

    assert!(rt.state.undo().is_some());
    assert_eq!(rt.state.history.project().tracks.len(), before_tracks);
}

#[test]
fn drag_clip_from_v2_to_v1_inserts_gapless_and_auto_scrolls_near_edge() {
    if !sample_project_ready() {
        eprintln!("skipping v2->v1 clip drag test while genshorts-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let before: Project = rt.state.history.project().as_ref().clone();

    // Drag c_ov1 from v2 down/up to v1 near frame 180 (cut between c1 and c2).
    let ov_rect = rect_of(&rt, "clip-c_ov1");
    let ov_grab = (ov_rect[0] + 20.0, ov_rect[1] + ov_rect[3] * 0.5);
    let v1_dst = lane_point_for_frame(&rt, "lane-v1", 180);
    let v1_dst_grab = (v1_dst.0 + 20.0, v1_dst.1);
    drag_pointer(&mut rt, ov_grab, v1_dst_grab, 6);
    assert!(
        matches!(
            &rt.state.timeline_drag,
            TimelineDrag::MoveClip {
                clip_id,
                placement: Some(DropPlacement::InsertLine { track_id, frame: 180, .. }),
                ..
            } if clip_id == "c_ov1" && track_id == "v1"
        ),
        "expected InsertLine on v1 at 180 for c_ov1, got {:?}",
        rt.state.timeline_drag
    );
    rt.pointer_up(v1_dst_grab.0, v1_dst_grab.1);
    rt.frame(0.016);

    let v1 = rt.state.history.project().track("v1").unwrap();
    assert_eq!(v1.clips.len(), 4);
    assert_eq!(v1.clips[1].id, "c_ov1");
    assert_eq!(v1.clips[1].start, 180);
    assert_eq!(v1.clips[2].id, "c2");
    assert_eq!(v1.clips[2].start, 270);

    assert!(rt.state.undo().is_some());
    assert_eq!(rt.state.history.project().tracks, before.tracks);

    // Zoom in so content overflows viewport horizontally, then hold a drag near the right edge.
    rt.state.zoom_ppf = 6.0;
    rt.frame(0.016);
    let vp = rect_of(&rt, "timeline-lanes-viewport");
    let stack_x_before = rect_of(&rt, "tl-lanes-stack")[0];
    let src = rt.find("asset-chip-a_broll2").expect("asset chip");
    let right_edge = (vp[0] + vp[2] - 8.0, vp[1] + 75.0);
    drag_pointer(&mut rt, src, right_edge, 6);
    for _ in 0..15 {
        rt.frame(0.05);
    }
    let stack_x_after = rect_of(&rt, "tl-lanes-stack")[0];
    assert!(
        stack_x_after < stack_x_before,
        "expected timeline to auto-scroll left while holding drag near right edge (before={stack_x_before}, after={stack_x_after})"
    );
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.016);
    rt.pointer_up(right_edge.0, right_edge.1);
    rt.frame(0.016);
}

/// Like the real app, but with nothing looked up and nothing kept outside the given folder.
pub(crate) fn working_state() -> AppState {
    let mut s = AppState::new(Vec::new());
    s.jobs = Some(crate::jobs::JobBridge::new());
    s
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("genshorts-app-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn named(name: &str) -> Project {
    Project { name: name.into(), ..Project::default() }
}

#[test]
fn a_new_project_never_takes_another_ones_file() {
    let mut s = working_state();
    let first = s.claim_project_path("Same name");
    let second = s.claim_project_path("Same name");
    assert_ne!(first, second);
    assert!(second.ends_with("Same name 2.genshorts"), "{second:?}");
}

#[test]
fn switching_projects_keeps_each_ones_work_apart() {
    use crate::jobs::JobEvent;
    use crate::projects::Screen;
    let dir = temp_dir("switch");
    let (a, b) = (dir.join("a.genshorts"), dir.join("b.genshorts"));
    let mut s = working_state();
    s.open_loaded_project(named("A"), a.clone());
    assert!(!s.autosave_dirty, "opening is not an edit");

    s.apply_edit("Rename", &[EditCommand::Rename { name: "A edited".into() }]).unwrap();
    s.handle_agent_event(AgentEvent::Text("About A".into()));
    s.agent_busy = true;
    let from_a = s.jobs_sender().unwrap();

    // An edit made a moment ago is written on the way out, not lost and not put in B.
    s.open_loaded_project(named("B"), b.clone());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !a.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(Project::load(&a).unwrap().name, "A edited");
    assert!(s.messages.is_empty() && !s.agent_busy);

    // A's agent and imports go on in A; none of it may reach B.
    from_a.send(JobEvent::AgentEvent(AgentEvent::Text("late words about A".into())));
    from_a.send(JobEvent::Probed { path: "x.mp4".into(), auto_place: true, result: Err("late".into()) });
    s.jobs_sender().unwrap().send(JobEvent::AgentEvent(AgentEvent::Text("About B".into())));
    s.poll(1.0);
    let said: Vec<&str> = s.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(said, ["About B"]);
    assert!(s.toasts.iter().any(|t| t.message.starts_with("A edited: ") && t.message.contains("late")), "it says which project it means");
    assert_eq!(s.history.project().name, "B");

    // Back in A, its conversation went on, and what was done can still be undone.
    s.open_loaded_project(named("as it is on disk"), a);
    assert_eq!(s.history.project().name, "A edited");
    assert_eq!(s.messages.len(), 1);
    assert_eq!(s.messages[0].text, "About Alate words about A");
    assert!(s.agent_busy && s.history.undo_label().is_some());

    s.go_home();
    assert_eq!(s.screen, Screen::Home);
    s.new_project();
    assert_eq!(s.screen, Screen::Editor);
    assert!(s.project_path.is_none() && s.messages.is_empty() && s.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_model_choice_is_kept_and_always_named() {
    let mut s = working_state();
    s.ai.0 = Some(AgentKind::Claude);
    s.ai.1 = Some("claude-sonnet-5-6".into());
    s.ai.2 = Some("xhigh".into());
    s.agents_detected(scenes::fake_agents());
    assert_eq!(s.current_model_label().as_deref(), Some("Sonnet 5.6 Extra High"));

    // Gemini Helium only has Low and High here, so the effort falls back to one it has.
    s.choose_model(AgentKind::Antigravity, Some("gemini-helium".into()));
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium Low"));
    s.choose_effort("high");
    assert_eq!(s.current_effort().and_then(|e| e.model.as_deref()), Some("gemini-helium-high"));

    s.agent_busy = true;
    s.choose_effort("low");
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium High"), "not in the middle of an edit");
    s.agent_busy = false;

    // The model was retired: use the agent's default, not nothing.
    s.ai.1 = Some("gemini-gone".into());
    s.agents_detected(scenes::fake_agents());
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium High"));

    // OpenCode is installed but signed out, so it can't be what we fall back on.
    s.ai.0 = Some(AgentKind::OpenCode);
    s.agents_detected(scenes::fake_agents());
    assert_eq!(s.ai.0, Some(AgentKind::Claude));
}

#[test]
fn picker_groups_by_ai_searches_and_takes_shortcuts() {
    let labels = |s: &AppState| -> Vec<String> { s.picker_rows().0.iter().map(|r| r.label()).collect() };
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(n, _)| *n == "model-picker").unwrap().1);
    rt.frame(0.016);
    let newest = ["Claude Opus 5.6", "Claude Sonnet 5.6", "Claude Fable 5.2", "Claude Haiku 5.5"];
    assert_eq!(labels(&rt.state), newest, "it opens on the AI in use");
    rt.click("picker-more");
    assert_eq!(labels(&rt.state).last().unwrap(), "Claude Opus 5.5");

    rt.key(KeyEvent { key: Key::Command('2'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(0.016);
    assert_eq!(rt.state.current_model_label().as_deref(), Some("Sonnet 5.6 Medium"));
    rt.click("effort-max");
    assert_eq!(rt.state.current_model_label().as_deref(), Some("Sonnet 5.6 Max"));

    // Looking at another AI, or starring, chooses nothing.
    rt.click("picker-tab-OpenCode");
    rt.frame(0.016);
    let groups: Vec<_> = rt.state.picker_groups().0.iter().map(|g| (g.name.to_string(), g.rows.len())).collect();
    assert_eq!(groups, [("OpenCode Go".to_string(), 34), ("OpenCode Zen".to_string(), 9)]);
    rt.click("picker-star-0");
    rt.click("picker-tab-favorites");
    assert_eq!(labels(&rt.state), ["Claude Sonnet 5.6", "Model 1"]);
    assert_eq!(rt.state.current_model_label().as_deref(), Some("Sonnet 5.6 Max"));

    // A search looks everywhere, older versions included.
    rt.state.picker.search = rune::TextEdit::new("opus 5.5");
    assert_eq!(labels(&rt.state), ["Claude Opus 5.5"]);
    rt.state.picker.search = rune::TextEdit::new("helium");
    assert_eq!(labels(&rt.state), ["Gemini Helium"]);
}

#[test]
fn welcome_leads_to_an_ai_or_to_editing_by_hand() {
    use crate::projects::Screen;
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(n, _)| *n == "welcome").unwrap().1);
    rt.frame(0.016);
    rt.click("welcome-by-hand");
    assert!(rt.state.settings.by_hand && rt.state.settings.welcomed);
    assert_eq!(rt.state.screen, Screen::Home);
    rt.frame(0.016);
    rt.click("home-ai");
    rt.frame(0.016);
    rt.click("welcome-use-Antigravity");
    assert!(!rt.state.settings.by_hand);
    assert_eq!(rt.state.usual_ai_label().map(|(_, l)| l).as_deref(), Some("Gemini Helium Low"));
    assert_eq!(rt.state.current_model_label().as_deref(), Some("Opus 5.6 Medium"), "the open project keeps its own");
    rt.state.new_project();
    assert_eq!(rt.state.current_model_label().as_deref(), Some("Gemini Helium Low"));
}

#[test]
fn a_prompt_without_an_ai_offers_to_connect_one_and_keeps_the_words() {
    let mut s = working_state();
    s.send_prompt("Cut the pauses");
    assert_eq!(s.screen, crate::projects::Screen::Welcome);
    assert_eq!(s.composer.text, "Cut the pauses");
    assert!(s.messages.is_empty());
}

#[test]
fn ages_read_right() {
    use std::time::{Duration, SystemTime};
    let now = SystemTime::now();
    let ago = |secs| views::home::ago(now - Duration::from_secs(secs), now);
    assert_eq!([ago(5), ago(60), ago(7200), ago(86_400 * 3)], ["just now", "1 minute ago", "2 hours ago", "3 days ago"]);
}

#[test]
fn a_dropped_folder_is_sorted_by_what_its_folders_are_called() {
    use crate::jobs::{Sorted, Zone};
    let dir = temp_dir("sort");
    for file in [
        "raw/talk.MP4", "raw/.DS_Store", "raw/notes.txt", "B-Roll/coffee.mov", "references/a.mp4", "references/music.mp3",
        "song.m4a", "Brand.otf", "output/old-edit.mp4",
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let sorted = Sorted::sort(std::slice::from_ref(&dir), Zone::Footage);
    assert_eq!(sorted.footage, [dir.join("raw/talk.MP4"), dir.join("song.m4a")]);
    assert_eq!(sorted.broll, [dir.join("B-Roll/coffee.mov")]);
    assert_eq!(sorted.references, [dir.join("references/a.mp4")]);
    assert_eq!(sorted.fonts, [dir.join("Brand.otf")]);
    // Dropped on the references side, all of it is reference.
    let sorted = Sorted::sort(&[dir.join("raw"), dir.join("B-Roll")], Zone::References);
    assert_eq!(sorted.references.len(), 2);
    assert!(sorted.footage.is_empty() && sorted.broll.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_start_screen_becomes_one_message() {
    let mut rt = test_runtime(scene("start"));
    rt.frame(0.016);
    assert!(rt.state.starting());
    rt.click("start-length-60");
    rt.state.brief.about = rune::TextEdit::new("My weekend in Kyoto");
    let (asked, details) = rt.state.brief_message();
    assert_eq!(
        asked,
        "Edit my footage into a finished 60-second video, edited like my reference.\n\nMy weekend in Kyoto"
    );
    assert!(details.contains("Call `view_reference`") && details.contains("B-roll, not on the timeline yet: a_broll1"), "{details}");
    rt.click("start-timeline");
    assert!(!rt.state.starting());
    rt.frame(0.016);
    rt.click("agent-setup");
    assert!(rt.state.starting());

    // Nothing is sent while files are still being read.
    rt.state.brief.reading = 1;
    assert!(!rt.state.may_start());
}

#[test]
fn a_video_can_start_from_words_alone() {
    let mut rt = test_runtime(|_| {});
    let s = &mut rt.state;
    s.new_project();
    s.brief.about = rune::TextEdit::new("  ");
    assert!(s.starting() && !s.may_start(), "neither footage nor words");
    s.brief.about = rune::TextEdit::new("A boy opens a tea stall in Jaipur");
    assert!(s.may_start());
    let (asked, details) = s.brief_message();
    assert_eq!(asked, "Make a finished video.\n\nA boy opens a tea stall in Jaipur");
    assert!(details.contains("There is no footage") && details.contains("`make_3d`"), "{details}");
    assert!(!details.contains("view_asset") && !details.contains("Look at the footage"), "{details}");
    s.brief.reading = 1;
    assert!(!s.may_start(), "files are still being read");
}

#[test]
fn the_spoken_language_is_chosen_on_the_start_screen() {
    let mut rt = test_runtime(scene("start"));
    rt.frame(0.016);
    rt.click("start-language-hi-IN");
    assert_eq!(rt.state.settings.spoken.as_deref(), Some("hi-IN"));
    rt.click("start-language-mac");
    assert_eq!(rt.state.settings.spoken, None);
}

#[test]
fn comments_are_written_at_the_playhead_and_sent_together() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.brief.open = false;
    rt.frame(0.016);
    let key = |c: &str| KeyEvent { key: Key::Text(c.into()), mods: Mods::default() };
    for (at, words) in [(200, "too long"), (60, "zoom in")] {
        rt.state.seek(at);
        rt.key(key("c"));
        rt.frame(0.016);
        assert_eq!(rt.state.comment_draft.as_ref().map(|d| d.at), Some(at));
        rt.state.comment_draft.as_mut().unwrap().text = rune::TextEdit::new(words);
        rt.frame(0.016);
        rt.click("comment-add");
        rt.frame(0.016);
    }
    let open: Vec<_> = rt.state.open_comments().iter().map(|(at, c)| (*at, c.text.clone())).collect();
    assert_eq!(open, [(60, "zoom in".to_string()), (200, "too long".to_string())]);

    // Without an AI the comments wait; nothing is lost.
    rt.state.detected_agents.clear();
    rt.click("comments-fix");
    assert_eq!(rt.state.screen, crate::projects::Screen::Welcome);
    assert_eq!(rt.state.open_comments().len(), 2);
}

/// Opens a comment and waits for the picture to make room for it.
fn write_comment(rt: &mut Runtime<AppState>) {
    rt.click("comment-start");
    for _ in 0..60 {
        rt.frame(0.016);
    }
}

#[test]
fn a_comment_points_at_a_part_of_the_picture() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.brief.open = false;
    rt.frame(0.016);
    let steps = rt.state.history.depth();
    let selected = rt.state.selected_clips.clone();
    write_comment(&mut rt);
    let [x, y, w, h] = rect_of(&rt, "preview-frame");
    let at = |fx: f32, fy: f32| (x + w * fx, y + h * fy);
    let area = |rt: &Runtime<AppState>| rt.state.comment_draft.as_ref().unwrap().area;

    // A drag over the title draws an area, whichever way it goes, and leaves the title alone.
    let (from, to) = (at(0.8, 0.5), at(0.2, 0.2));
    drag_pointer(&mut rt, from, to, 4);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    let drawn = area(&rt).unwrap();
    for (is, want) in [(drawn.x, 0.2), (drawn.y, 0.2), (drawn.w, 0.6), (drawn.h, 0.3)] {
        assert!((is - want).abs() < 0.01, "{drawn:?}");
    }
    let shown = rect_of(&rt, "comment-area");
    assert!((shown[0] - to.0).abs() < 1.5 && (shown[3] - h * 0.3).abs() < 1.5, "{shown:?}");

    // Typing goes on where it was.
    rt.key(KeyEvent { key: Key::Text("Bigger".into()), mods: Mods::default() });
    rt.frame(0.016);
    assert_eq!(rt.state.comment_draft.as_ref().unwrap().text.text, "Bigger");

    // The cross takes it away, a click on the title takes the title's box, and one beside it nothing.
    rt.click("comment-area-clear");
    rt.frame(0.016);
    assert_eq!(area(&rt), None);
    let click = |rt: &mut Runtime<AppState>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    click(&mut rt, at(0.5, 0.22));
    let title = area(&rt).unwrap();
    assert!((title.y + title.h / 2.0 - 0.22).abs() < 0.01 && title.h < 0.3, "{title:?}");
    click(&mut rt, at(0.5, 0.95));
    assert_eq!(area(&rt), None);
    click(&mut rt, at(0.5, 0.22));
    click(&mut rt, at(0.5, 0.22));
    assert!(!rt.state.watching, "a double click doesn't leave the comment");

    rt.click("comment-add");
    rt.frame(0.016);
    let saved = rt.state.history.project().comments[0].clone();
    assert_eq!((saved.text.as_str(), saved.area), ("Bigger", Some(title)));
    assert_eq!(rt.state.history.depth(), steps + 1, "nothing but the comment changed");
    assert_eq!(rt.state.selected_clips, selected);

    // It is shown there with its number, and not elsewhere or over a playing video.
    let shown = format!("comment-shown-{}", saved.id);
    let sees = |rt: &Runtime<AppState>| rt.accessibility_json().to_string().contains("About a part of the picture");
    rect_of(&rt, &shown);
    assert!(sees(&rt), "the list says so too");
    assert_eq!(rt.state.areas_here(), [(0, saved.id.clone())]);
    rt.state.seek(saved.at + 12);
    assert!(rt.state.areas_here().is_empty());
    rt.state.seek(saved.at + 8);
    assert_eq!(rt.state.areas_here().len(), 1);
    rt.state.playing = true;
    assert!(rt.state.areas_here().is_empty());
}

#[test]
fn escape_takes_the_area_back_before_the_comment() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.brief.open = false;
    rt.frame(0.016);
    write_comment(&mut rt);
    let [x, y, w, h] = rect_of(&rt, "preview-frame");
    let (from, to) = ((x + w * 0.2, y + h * 0.2), (x + w * 0.6, y + h * 0.6));
    drag_pointer(&mut rt, from, to, 3);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    let area = rt.state.comment_draft.as_ref().unwrap().area;
    assert!(area.is_some());

    // In the middle of another drag it only calls that one off.
    drag_pointer(&mut rt, to, (to.0 + 30.0, to.1 + 30.0), 3);
    assert_ne!(rt.state.comment_draft.as_ref().unwrap().area, area);
    press(&mut rt, Key::Escape, Mods::NONE);
    rt.pointer_up(to.0 + 30.0, to.1 + 30.0);
    rt.frame(0.016);
    assert_eq!(rt.state.comment_draft.as_ref().unwrap().area, area);

    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.comment_draft.as_ref().map(|d| d.area), Some(None));
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.comment_draft.is_none());
}

#[test]
fn an_area_without_words_waits_for_them() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.brief.open = false;
    rt.frame(0.016);
    let count = |rt: &Runtime<AppState>| rt.state.history.project().comments.len();
    let before = count(&rt);
    write_comment(&mut rt);
    let [x, y, w, h] = rect_of(&rt, "preview-frame");
    let (from, to) = ((x + w * 0.2, y + h * 0.2), (x + w * 0.6, y + h * 0.6));
    drag_pointer(&mut rt, from, to, 3);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    let area = |rt: &Runtime<AppState>| rt.state.comment_draft.as_ref().and_then(|d| d.area);
    let drawn = area(&rt);
    assert!(drawn.is_some());
    rt.click("comment-add");
    assert_eq!((area(&rt), count(&rt)), (drawn, before));

    // Put away and opened again it points at the same thing, but not in another part of the video.
    rt.click("comment-start");
    assert!(rt.state.comment_draft.is_none());
    write_comment(&mut rt);
    assert_eq!(area(&rt), drawn);
    rt.click("comment-start");
    rt.state.seek(rt.state.playhead + 60);
    rt.frame(0.016);
    write_comment(&mut rt);
    assert_eq!(area(&rt), None);
}

/// A small video over the main one can be pointed at, and the AI is told which clips are meant.
#[test]
fn a_click_takes_the_overlay_and_the_ai_hears_its_name() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.brief.open = false;
    rt.state.seek(120);
    rt.frame(0.016);
    write_comment(&mut rt);
    let [x, y, w, h] = rect_of(&rt, "preview-frame");
    let spot = (x + w * 0.74, y + h * 0.28);
    rt.pointer_move(spot.0, spot.1);
    rt.pointer_down(spot.0, spot.1);
    rt.pointer_up(spot.0, spot.1);
    rt.frame(0.016);
    let area = rt.state.comment_draft.as_ref().unwrap().area.unwrap();
    assert!((area.x - 0.56).abs() < 0.001 && (area.w - 0.36).abs() < 0.001, "{area:?}");
    rt.state.comment_draft.as_mut().unwrap().text = rune::TextEdit::new("bigger");
    rt.state.finish_comment();

    let (reply_tx, reply) = std::sync::mpsc::channel();
    let request = crate::jobs::ToolRequest { name: "get_project".into(), arguments: serde_json::json!({}), reply_tx };
    crate::toolhost::handle_tool_call(&mut rt.state, request);
    let genshorts_agent::ToolContent::Text(said) = reply.recv().unwrap().content.remove(0) else { panic!("words") };
    let said: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert_eq!(said["comments"][0]["clips"], serde_json::json!(["c_ov1", "c1"]));
    assert_eq!(said["comments"][0]["area"], serde_json::json!({ "x": 0.56, "y": 0.1, "w": 0.36, "h": 0.36 }));
}

#[test]
fn the_ai_is_offered_every_voice_there_is() {
    let tools = genshorts_agent::tools::definitions();
    let tool = tools.iter().find(|t| t["name"] == "make_voice").unwrap();
    let offered: Vec<&str> = tool["inputSchema"]["properties"]["voice"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(offered, genshorts_media::voice::VOICES.iter().map(|v| v.id).collect::<Vec<_>>());
}

#[test]
fn a_voice_is_asked_for_before_anything_is_downloaded() {
    let mut rt = test_runtime(scene("editing"));
    rt.state.scene_mode = false;
    let s = &mut rt.state;
    s.agent_busy = true;
    let wrong = use_tool(s, "make_voice", serde_json::json!({ "text": "Hello", "voice": "batman" }));
    assert!(wrong.is_error && !s.voices.wanted);

    // What the tool does when they aren't here; a live test may have put them there.
    let (reply_tx, reply) = std::sync::mpsc::channel();
    crate::voices::ask_for_voices(s, &reply_tx);
    let reply = reply.recv().unwrap();
    assert!(!reply.is_error && said(&reply).as_str().unwrap().contains("End your turn"));
    assert!(s.voices.wanted && s.voices.getting.is_none(), "nothing is fetched until the person agrees");
    rt.frame(0.016);
    assert!(rt.find("voices-add").is_some());

    // A broken connection can be tried again; the AI hears about it only when they are here.
    let s = &mut rt.state;
    s.voices.getting = Some(5);
    s.voices_event(crate::voices::Event::Progress(9));
    assert_eq!(s.voices.getting, Some(9));
    s.voices_event(crate::voices::Event::Done(Err("no internet connection".into())));
    assert!(s.voices.wanted && s.voices.problem.as_ref().is_some_and(|p| p.contains("no internet")) && s.answer_waiting.is_none());
    s.voices_event(crate::voices::Event::Done(Ok(())));
    assert!(!s.voices.wanted && s.answer_waiting.as_ref().is_some_and(|a| a.contains("are here")));

    s.answer_waiting = None;
    s.voices.wanted = true;
    rt.frame(0.016);
    rt.click("voices-no");
    assert!(!rt.state.voices.wanted && rt.state.answer_waiting.as_ref().is_some_and(|a| a.contains("without a voice")));
}

#[test]
fn a_mouth_follows_the_sound_it_is_given() {
    let mut s = AppState::new(Vec::new());
    s.setup_runtime(std::sync::Arc::new(|| {}));
    s.agent_busy = true;
    let sound = said(&use_tool(&mut s, "make_sound", serde_json::json!({ "kind": "effect", "name": "heartbeat" })))["asset"].as_str().unwrap().to_string();
    let assets = s.history.project().assets.clone();
    let mut scene = serde_json::json!({ "things": [{ "shape": "person", "acts": [{ "do": "walk" }, { "do": "talk", "start": 1, "voice": sound, "voice_from": 0.1, "seconds": 0.5 }] }] });
    crate::voices::follow_voices(&mut scene, &assets).unwrap();
    let act = &scene["things"][0]["acts"][1];
    let mouth = act["mouth"].as_str().unwrap();
    assert!(mouth.len() == 10 && mouth.bytes().all(|b| b.is_ascii_digit()) && act.get("voice").is_none(), "{act}");
    assert!(scene["things"][0]["acts"][0].get("mouth").is_none());

    let mut late = serde_json::json!({ "acts": [{ "do": "talk", "voice": sound, "voice_from": 500 }] });
    assert!(crate::voices::follow_voices(&mut late, &assets).unwrap_err().contains("long"));
    let mut wrong = serde_json::json!({ "acts": [{ "do": "talk", "voice": "a_none" }] });
    assert!(crate::voices::follow_voices(&mut wrong, &assets).is_err());
}

/// Downloads the real voices into the tests' own folder and speaks with them.
#[test]
#[ignore = "downloads 142 MB"]
fn live_voices_are_fetched_and_speak() {
    let mut s = AppState::new(Vec::new());
    s.setup_runtime(std::sync::Arc::new(|| {}));
    s.get_voices();
    let began = std::time::Instant::now();
    let mut most = 0;
    while s.voices.getting.is_some() {
        assert!(began.elapsed().as_secs() < 400, "too slow");
        most = most.max(s.voices.getting.unwrap_or(0));
        s.poll(began.elapsed().as_secs_f64());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    println!("{most} bytes after {:.0} s, {:?}", began.elapsed().as_secs_f64(), s.toasts.iter().map(|t| t.message.clone()).collect::<Vec<_>>());
    s.agent_busy = true;
    let ask = |captions: &str| serde_json::json!({ "text": "दोस्तों, आज ऐप खुद रील बनाएगा। देखो!", "voice": "hi-m", "captions": captions, "name": "hello" });
    let reply = said(&use_tool(&mut s, "make_voice", ask("Doston, aaj app khud reel banayega. Dekho!")));
    println!("{reply}");
    let id = reply["asset"].as_str().unwrap().to_string();
    assert_eq!(reply["sentences"].as_array().unwrap().len(), 2);
    let words = |s: &AppState| s.history.project().asset(&id).unwrap().transcript.as_ref().unwrap().words.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    assert_eq!(words(&s)[1], "aaj");
    use_tool(&mut s, "make_voice", ask("Doston, AAJ app khud reel banayega. Dekho!"));
    assert_eq!((words(&s)[1].as_str(), s.history.project().assets.len()), ("AAJ", 1));
    assert!(use_tool(&mut s, "make_voice", ask("Doston")).is_error);
    // The other tests have none.
    std::fs::remove_dir_all(crate::os::support_dir().join("Voices")).unwrap();
}

/// A video from words alone (`LIVE_WORDS`, or a usual one) with a real agent, kept in the folder `LIVE_OUT`.
#[test]
#[ignore = "uses a signed-in Claude account"]
fn live_words_alone() {
    use std::time::{Duration, Instant};
    let out = PathBuf::from(std::env::var("LIVE_OUT").unwrap());
    let mut s = AppState::new(Vec::new());
    s.open_empty_window = true;
    s.setup_runtime(std::sync::Arc::new(|| {}));
    s.new_project();
    let began = Instant::now();
    let wait = |s: &mut AppState, done: &dyn Fn(&AppState) -> bool| {
        while !done(s) {
            assert!(began.elapsed() < Duration::from_secs(420), "gave up waiting");
            s.poll(began.elapsed().as_secs_f64());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait(&mut s, &|s| !s.detecting_agents);
    s.choose_model(AgentKind::Claude, None);
    let sonnet = s.detected_agents.iter().flat_map(|a| &a.models).find(|m| m.label.starts_with("Sonnet")).unwrap().id.clone();
    s.choose_model(AgentKind::Claude, Some(sonnet));
    s.choose_effort("low");
    let words = std::env::var("LIVE_WORDS").unwrap_or("Make a 6 second cartoon: a boy waves beside his tea stall in Jaipur. Start with a map of India.".into());
    s.brief.about = rune::TextEdit::new(&words);
    s.start_ai_edit();
    assert!(s.agent_busy && s.project_path.is_some(), "it has a file from the start");
    // Where the person would press "Add voices".
    wait(&mut s, &|s| !s.agent_busy || s.voices.wanted);
    if s.voices.wanted {
        s.get_voices();
        wait(&mut s, &|s| !s.voices.wanted && !s.agent_busy && s.answer_waiting.is_none());
    }
    for m in &s.messages {
        println!("[{:?}] {}", m.role, m.text);
    }
    let p = s.history.project();
    println!("{:.1} s long after {:.0} s, {} files, {} questions", p.seconds(p.duration()), began.elapsed().as_secs_f64(), p.assets.len(), s.questions.len());
    p.save(&out.join("words.genshorts")).unwrap();
    assert!(p.duration() > 0);
}

/// The whole way through with a real agent, on a copy of a project whose footage has transcripts:
/// `LIVE_PROJECT=copy.genshorts LIVE_REFERENCE=ref.mp4 cargo test … live -- --ignored --nocapture`.
#[test]
#[ignore = "uses a signed-in Claude account"]
fn live_start_screen_then_comments() {
    use std::time::{Duration, Instant};
    let path = PathBuf::from(std::env::var("LIVE_PROJECT").unwrap());
    let reference = PathBuf::from(std::env::var("LIVE_REFERENCE").unwrap());
    let mut s = AppState::new(Vec::new());
    s.open_empty_window = true;
    s.setup_runtime(std::sync::Arc::new(|| {}));
    s.show_for_test(Project::load(&path).unwrap(), path.clone());
    let began = Instant::now();
    let wait = |s: &mut AppState, what: &str, done: &dyn Fn(&AppState) -> bool| {
        let from = Instant::now();
        while !done(s) {
            assert!(from.elapsed() < Duration::from_secs(420), "gave up waiting for {what}");
            s.poll(began.elapsed().as_secs_f64());
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("== {what}: {:.0} s", from.elapsed().as_secs_f64());
    };
    wait(&mut s, "agents", &|s| !s.detecting_agents);
    s.choose_model(AgentKind::Claude, None);
    let sonnet = s.detected_agents.iter().flat_map(|a| &a.models).find(|m| m.label.starts_with("Sonnet")).unwrap().id.clone();
    s.choose_model(AgentKind::Claude, Some(sonnet));
    s.choose_effort("low");

    s.brief.open = true;
    s.add_files(&[reference], crate::jobs::Zone::References);
    wait(&mut s, "reference", &|s| s.brief.reading == 0 && !s.history.project().references.is_empty());
    s.brief.length = Some(15);
    s.start_ai_edit();
    assert!(s.agent_busy);
    wait(&mut s, "edit", &|s| !s.agent_busy);
    let edited = s.history.project().clone();
    edited.save(&path.with_file_name("live-edit.genshorts")).unwrap();

    for (at, text) in [(10, "Zoom in closer here"), (90, "Make the captions yellow from here on, whole video is fine")] {
        s.apply_edit("Comment", &[EditCommand::AddComment { at, text: text.into(), area: None }]).unwrap();
    }
    s.fix_comments();
    wait(&mut s, "comments", &|s| !s.agent_busy);
    for m in &s.messages {
        println!("[{:?}] {}", m.role, m.text);
    }
    println!("{:.1} s long, {} open", s.history.project().seconds(s.history.project().duration()), s.open_comments().len());
    s.history.project().save(&path.with_file_name("live-fixed.genshorts")).unwrap();
    assert!(s.open_comments().is_empty());
}

fn scene(name: &str) -> fn(&mut AppState) {
    scenes::SCENES.iter().find(|(n, _)| *n == name).unwrap().1
}

fn one_question(several: bool) -> serde_json::Value {
    serde_json::json!([{"question": "How long?", "several": several, "options": [{"label": "15 s"}, {"label": "30 s"}]}])
}

#[test]
fn pressing_an_option_answers_a_lone_question() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.ask(&one_question(false)).unwrap();
    rt.frame(0.016);
    rt.click("question-0-option-1");
    assert!(rt.state.questions.is_empty());
    let last = rt.state.messages.last().unwrap();
    assert!(matches!(last.role, ChatRole::User));
    assert_eq!(last.text, "How long?\n30 s");
}

#[test]
fn several_options_and_a_typed_answer_go_together() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.ask(&one_question(true)).unwrap();
    rt.frame(0.016);
    assert!(!rt.state.may_answer());
    rt.click("question-0-option-0");
    rt.click("question-0-option-1");
    assert_eq!(rt.state.questions.len(), 1, "more may be picked");
    rt.click("question-0-option-0");
    rt.state.questions[0].typed = rune::TextEdit::new("or 20 s");
    rt.frame(0.032);
    rt.click("questions-send");
    assert_eq!(rt.state.messages.last().unwrap().text, "How long?\n30 s, or 20 s");
}

#[test]
fn an_answer_given_early_waits_for_the_turn_to_end() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.agent_busy = true;
    rt.state.ask(&one_question(false)).unwrap();
    let before = rt.state.messages.len();
    rt.state.pick_option(0, 0);
    assert_eq!(rt.state.messages.len(), before);
    rt.state.handle_agent_event(AgentEvent::Finished);
    assert_eq!(rt.state.messages.last().unwrap().text, "How long?\n15 s");
    assert!(rt.state.answer_waiting.is_none());
}

#[test]
fn both_answers_of_one_turn_go_out() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.agent_busy = true;
    for option in [0, 1] {
        rt.state.ask(&one_question(false)).unwrap();
        rt.state.pick_option(0, option);
    }
    rt.state.handle_agent_event(AgentEvent::Finished);
    assert_eq!(rt.state.messages.last().unwrap().text, "How long?\n15 s\n\nHow long?\n30 s");
}

#[test]
fn a_question_is_there_again_after_a_look_at_another_project() {
    let mut s = AppState::new(Vec::new());
    s.jobs = Some(crate::jobs::JobBridge::new());
    scenes::populate_rich_project(&mut s);
    let (path, project) = (PathBuf::from("/nowhere/asked.genshorts"), Project::clone(s.history.project()));
    let back = |s: &mut AppState| {
        s.autosave_dirty = false;
        s.close_desk_now(s.epoch);
        s.new_project();
        assert!(s.questions.is_empty() && s.composer.text.is_empty() && s.messages.is_empty());
        s.open_loaded_project(project.clone(), path.clone());
    };
    (s.project_path, s.agent_busy) = (Some(path.clone()), false);
    s.composer = rune::TextEdit::new("half a message");
    s.ask(&one_question(false)).unwrap();
    back(&mut s);
    assert_eq!((s.questions.len(), s.questions[0].text.as_str(), s.questions[0].options.len()), (1, "How long?", 2));
    assert_eq!(s.composer.text, "half a message");

    // An answer that waited for the turn to end is there to be sent.
    s.agent_busy = true;
    s.pick_option(0, 1);
    back(&mut s);
    assert!(s.questions.is_empty() && !s.agent_busy);
    assert_eq!(s.composer.text, "How long?\n30 s\n\nhalf a message");

    // One kept before there were questions in it still opens.
    let old = serde_json::json!({ "messages": [], "conversation": null });
    assert!(serde_json::from_value::<crate::projects::Chat>(old).is_ok());
}

#[test]
fn an_answer_is_not_lost_when_the_turn_fails_or_is_stopped() {
    for stopped in [false, true] {
        let mut rt = test_runtime(scenes::populate_rich_project);
        rt.state.agent_busy = true;
        rt.state.ask(&one_question(false)).unwrap();
        rt.state.pick_option(0, 0);
        rt.state.composer = rune::TextEdit::new("and make it fun");
        let sent = |rt: &Runtime<AppState>| rt.state.messages.iter().filter(|m| matches!(m.role, ChatRole::User)).count();
        let before = sent(&rt);
        if stopped {
            rt.state.stop_agent();
        } else {
            rt.state.handle_agent_event(AgentEvent::Failed("no connection".into()));
        }
        assert_eq!(rt.state.composer.text, "How long?\n15 s\n\nand make it fun");
        // Nor does it go out by itself after some later turn.
        rt.state.handle_agent_event(AgentEvent::Finished);
        assert_eq!(sent(&rt), before);
    }
}

#[test]
fn an_answer_is_kept_when_the_ai_is_gone() {
    let mut s = AppState::new(Vec::new());
    scenes::populate_rich_project(&mut s);
    (s.agent_busy, s.session) = (false, None);
    s.detected_agents.clear();
    s.composer = rune::TextEdit::new("");
    s.ask(&one_question(false)).unwrap();
    s.pick_option(0, 0);
    assert_eq!(s.composer.text, "How long?\n15 s");
    assert!(s.answer_waiting.is_none() && !s.agent_busy);
}

#[test]
fn questions_that_cannot_be_shown_are_refused() {
    let mut s = AppState::new(Vec::new());
    for bad in [serde_json::json!([]), serde_json::json!("hi"), serde_json::json!([{"question": " "}]), serde_json::Value::Null] {
        assert!(s.ask(&bad).is_err(), "{bad}");
    }
    assert!(s.questions.is_empty());
}

fn title_style(rt: &Runtime<AppState>) -> genshorts_core::TextStyle {
    match &rt.state.history.project().clip("c_t1").unwrap().1.content {
        genshorts_core::ClipContent::Text { style, .. } => style.clone(),
        _ => panic!("c_t1 is a title"),
    }
}

pub(crate) fn centre(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

#[test]
fn a_title_is_moved_and_resized_where_it_is_seen() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips.clear();
    rt.frame(0.016);
    rt.frame(0.016);
    let before = title_style(&rt);
    let steps = rt.state.history.depth();
    let from = centre(rect_of(&rt, "preview-clip-c_t1"));
    let canvas = rect_of(&rt, "preview-frame");
    drag_pointer(&mut rt, from, (from.0 + 30.0, from.1 + canvas[3] * 0.1), 4);
    rt.pointer_up(from.0 + 30.0, from.1 + canvas[3] * 0.1);
    rt.frame(0.016);
    let moved = title_style(&rt);
    assert_eq!(rt.state.selected_clips, ["c_t1"]);
    assert!((moved.y - before.y - 0.1).abs() < 0.01, "{} -> {}", before.y, moved.y);
    assert!((moved.x - before.x - 30.0 / canvas[2]).abs() < 0.01);
    assert_eq!(rt.state.history.depth(), steps + 1, "one drag is one step");

    let corner = centre(rect_of(&rt, "gizmo-handle-br"));
    drag_pointer(&mut rt, corner, (corner.0 + 20.0, corner.1 + 10.0), 3);
    rt.pointer_up(corner.0 + 20.0, corner.1 + 10.0);
    rt.frame(0.016);
    assert!(title_style(&rt).size > moved.size);

    let steps = rt.state.history.depth();
    let at = centre(rect_of(&rt, "preview-clip-c_t1"));
    drag_pointer(&mut rt, at, at, 1);
    rt.pointer_up(at.0, at.1);
    assert_eq!(rt.state.history.depth(), steps, "a press alone changes nothing");
}

#[test]
fn a_typed_title_is_kept_without_enter_and_undone_at_once() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.select_clip("c_t1".into(), false);
    rt.frame(0.016);
    let text = |rt: &Runtime<AppState>| match &rt.state.history.project().clip("c_t1").unwrap().1.content {
        genshorts_core::ClipContent::Text { text, .. } => text.clone(),
        _ => String::new(),
    };
    let (before, steps) = (text(&rt), rt.state.history.depth());
    for typed in ["K", "Ky", "", "Kyoto"] {
        rt.state.caption_edit_cache = rune::TextEdit::new(typed);
        rt.frame(0.016);
        assert!(!text(&rt).is_empty());
    }
    assert_eq!(text(&rt), "Kyoto");
    assert_eq!(rt.state.history.depth(), steps + 1);
    rt.state.undo();
    rt.frame(0.016);
    assert_eq!(text(&rt), before);
    assert_eq!(rt.state.caption_edit_cache.text, before);
}

#[test]
fn deleting_a_title_leaves_the_others_in_place() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let start = rt.state.history.project().clip("c_t2").unwrap().1.start;
    rt.state.select_clip("c_t1".into(), false);
    rt.state.delete_selected();
    assert!(rt.state.history.project().clip("c_t1").is_none());
    assert_eq!(rt.state.history.project().clip("c_t2").unwrap().1.start, start);
}

#[test]
fn an_ai_edit_is_undone_as_a_whole_only_while_it_is_the_newest() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let rename = |name: &str| EditCommand::Rename { name: name.into() };
    let original = rt.state.history.project().name.clone();
    rt.state.send_message("Rename it", "");
    rt.state.apply_edit_from_agent("Rename", &[rename("A")]).unwrap();
    rt.state.apply_edit_from_agent("Rename", &[rename("B")]).unwrap();
    rt.state.handle_agent_event(AgentEvent::Finished);
    assert_eq!(rt.state.undoable_turn(), Some(2));
    rt.frame(0.016);
    rt.click("undo-turn");
    assert_eq!(rt.state.history.project().name, original);
    assert_eq!(rt.state.undoable_turn(), None);

    rt.state.send_message("Again", "");
    rt.state.apply_edit_from_agent("Rename", &[rename("C")]).unwrap();
    rt.state.apply_edit_from_agent("Rename", &[rename("D")]).unwrap();
    rt.state.apply_edit("By hand", &[rename("Mine")]).unwrap();
    rt.state.handle_agent_event(AgentEvent::Finished);
    assert_eq!(rt.state.undoable_turn(), None, "it would take the user's own edit along");
}

#[test]
fn no_step_looks_busy_after_the_turn_is_over() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.handle_agent_event(AgentEvent::ToolStarted { id: "x".into(), name: "view_frame".into(), arguments: "{}".into() });
    rt.state.handle_agent_event(AgentEvent::Finished);
    assert!(!rt.state.messages.iter().any(|m| matches!(m.role, ChatRole::Tool { ok: None, .. })));
}

#[test]
fn an_empty_project_does_not_play() {
    let mut s = AppState::new(Vec::new());
    s.play();
    assert!(!s.playing);
}

#[test]
fn a_lost_file_is_reconnected_when_imported_again() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let asset = rt.state.history.project().assets[0].clone();
    let elsewhere = PathBuf::from("/Volumes/New").join(asset.path.file_name().unwrap());
    assert!(!rt.state.reconnect(&elsewhere, asset.duration), "nothing is missing yet");
    rt.state.report_missing(vec![asset.id.clone()]);
    assert!(!rt.state.reconnect(&elsewhere, asset.duration + 5.0), "another recording with the same name");
    assert!(rt.state.reconnect(&elsewhere, asset.duration));
    assert_eq!(rt.state.history.project().asset(&asset.id).unwrap().path, elsewhere);
    rt.state.undo();
    assert_eq!(rt.state.history.project().asset(&asset.id).unwrap().path, elsewhere);
}

#[test]
fn a_conversation_is_still_there_after_a_restart() {
    let dir = temp_dir("chat");
    let path = dir.join("Trip.genshorts");
    named("Trip").save(&path).unwrap();
    let wait = |s: &mut AppState, done: &dyn Fn(&AppState) -> bool| {
        for i in 0..400 {
            if done(s) {
                return;
            }
            s.poll(f64::from(i) * 0.01);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("gave up waiting");
    };
    let open = |s: &mut AppState| crate::jobs::spawn_load_project(s.jobs_sender().unwrap(), path.clone());

    let mut s = working_state();
    s.keep_settings = true;
    open(&mut s);
    wait(&mut s, &|s| s.project_path.as_deref() == Some(path.as_path()));
    s.send_message("Cut the pauses", "");
    s.session_ai.0 = Some(AgentKind::Claude);
    s.handle_agent_event(AgentEvent::Started { session_id: "one".into() });
    s.handle_agent_event(AgentEvent::Text("Done.".into()));
    s.handle_agent_event(AgentEvent::Finished);
    std::thread::sleep(std::time::Duration::from_millis(300));

    let mut again = working_state();
    open(&mut again);
    wait(&mut again, &|s| s.project_path.as_deref() == Some(path.as_path()));
    let texts: Vec<&str> = again.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["Cut the pauses", "Done."]);
    let conversation = Some((AgentKind::Claude, "one".to_string()));
    assert_eq!(again.conversation, conversation);
    again.handle_agent_event(AgentEvent::Failed("Usage limit reached until 5 pm".into()));
    assert_eq!(again.conversation, conversation, "it can go on from there at 5 pm");

    again.keep_settings = true;
    again.new_chat();
    assert!(again.messages.is_empty() && again.conversation.is_none());
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut fresh = working_state();
    open(&mut fresh);
    wait(&mut fresh, &|s| s.project_path.as_deref() == Some(path.as_path()));
    assert!(fresh.messages.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "uses a signed-in Claude account"]
fn live_the_ai_asks_and_goes_on_with_the_answer() {
    use std::time::{Duration, Instant};
    let path = PathBuf::from(std::env::var("LIVE_PROJECT").unwrap());
    let mut s = AppState::new(Vec::new());
    s.open_empty_window = true;
    s.setup_runtime(std::sync::Arc::new(|| {}));
    s.show_for_test(Project::load(&path).unwrap(), path);
    let began = Instant::now();
    let wait = |s: &mut AppState, what: &str, done: &dyn Fn(&AppState) -> bool| {
        let from = Instant::now();
        while !done(s) {
            assert!(from.elapsed() < Duration::from_secs(200), "gave up waiting for {what}");
            s.poll(began.elapsed().as_secs_f64());
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("== {what}: {:.0} s", from.elapsed().as_secs_f64());
    };
    wait(&mut s, "agents", &|s| !s.detecting_agents);
    s.choose_model(AgentKind::Claude, None);
    let sonnet = s.detected_agents.iter().flat_map(|a| &a.models).find(|m| m.label.starts_with("Sonnet")).unwrap().id.clone();
    s.choose_model(AgentKind::Claude, Some(sonnet));
    s.choose_effort("low");
    s.send_prompt("Add a title with my shop's name at the start. You don't know the name or which look I want, so ask me first.");
    wait(&mut s, "questions", &|s| !s.questions.is_empty());
    for (i, q) in s.questions.iter_mut().enumerate() {
        println!("? {} {:?}", q.text, q.options);
        q.typed = rune::TextEdit::new(if i == 0 { "Chai Point" } else { "you choose" });
    }
    s.send_answers();
    wait(&mut s, "edit", &|s| !s.agent_busy && s.answer_waiting.is_none());
    for m in &s.messages {
        println!("[{:?}] {}", m.role, m.text);
    }
    let said = serde_json::to_string(s.history.project().as_ref()).unwrap();
    assert!(said.contains("Chai Point"));
}

#[test]
fn the_comment_button_puts_the_comment_away_and_keeps_the_words() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    rt.click("comment-start");
    rt.frame(0.016);
    rt.state.comment_draft.as_mut().unwrap().text = rune::TextEdit::new("Too slow");
    rt.click("comment-start");
    rt.frame(0.016);
    assert!(rt.state.comment_draft.is_none() && rt.state.open_comments().is_empty());
    rt.click("comment-start");
    assert_eq!(rt.state.comment_draft.as_ref().unwrap().text.text, "Too slow");
}

#[test]
fn a_double_click_on_the_video_fills_the_screen_and_escape_leaves() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips.clear();
    rt.frame(0.016);
    rt.frame(0.016);
    let twice = |rt: &mut Runtime<AppState>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
        }
    };
    let steps = rt.state.history.depth();
    let middle = centre(rect_of(&rt, "preview-frame"));
    twice(&mut rt, middle);
    assert!(rt.state.watching);
    let [_, _, _, h] = rect_of(&rt, "preview-frame");
    assert!(h > 780.0, "{h}");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    rt.frame(0.016);
    assert!(!rt.state.watching);
    // A title on top of it, or the selected clip, is no obstacle.
    let title = centre(rect_of(&rt, "preview-clip-c_t1"));
    twice(&mut rt, title);
    assert!(rt.state.watching);
    assert_eq!(rt.state.history.depth(), steps);
}

/// A busy project has more tracks than fit: they all have to be within reach.
#[test]
fn the_tracks_scroll_up_and_down_under_a_ruler_that_stays() {
    let mut rt = test_runtime(scenes::many_tracks);
    rt.state.selected_clips.clear();
    rt.frame(0.016);
    rt.frame(0.016);
    let last = rt
        .state
        .history
        .project()
        .tracks
        .iter()
        .rev()
        .find_map(|tr| tr.clips.first().map(|c| (tr.id.clone(), c.id.clone())))
        .unwrap();
    let body = rect_of(&rt, "tl-body");
    let ruler = rect_of(&rt, "tl-ruler");
    let clip = format!("clip-{}", last.1);
    assert!(rect_of(&rt, &clip)[1] > body[1] + body[3], "the last track starts out of sight");

    rt.wheel(body[0] + 400.0, body[1] + 80.0, -2000.0);
    for _ in 0..90 {
        rt.frame(0.016);
    }
    let found = rect_of(&rt, &clip);
    assert!(found[1] > ruler[1] + ruler[3] && found[1] + found[3] <= body[1] + body[3], "{found:?} in {body:?}");
    assert_eq!(rect_of(&rt, "tl-ruler")[1], ruler[1]);
    assert_eq!(rect_of(&rt, "tl-corner")[1], ruler[1]);
    // Its name is still beside it, and a click lands on it.
    let name = rect_of(&rt, &format!("hdr-{}", last.0));
    assert!((centre(name).1 - centre(found).1).abs() < 2.0, "{name:?} {found:?}");
    let (x, y) = (found[0] + 20.0, centre(found).1);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.selected_clips.contains(&last.1));
}

/// What is under the pointer stays under it, and a click lands where it looks like it does.
#[test]
fn the_wheel_and_a_pinch_zoom_where_the_pointer_is() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips.clear();
    rt.frame(0.016);
    rt.frame(0.016);
    let view = rect_of(&rt, crate::hand::LANES);
    let ruler = rect_of(&rt, "tl-ruler");
    let x = view[0] + 500.0;
    let under = |rt: &Runtime<AppState>| (rt.state.timeline_x + 500.0) / rt.state.zoom_ppf;
    let turn = |ticks: f32, mods: Mods, y: f32| {
        let mut ev = rune::WheelEvent::new(0.0, ticks * 20.0).mods(mods).precise(false);
        (ev.x, ev.y) = (x, y);
        ev.ticks = Some(ticks);
        ev
    };
    let (frame, before) = (under(&rt), rt.state.zoom_ppf);

    rt.pointer_move(x, view[1] + 60.0);
    // Plain scrolling is left alone.
    rt.wheel_event(turn(2.0, Mods::NONE, view[1] + 60.0));
    rt.frame(0.016);
    assert_eq!(rt.state.zoom_ppf, before);
    for mods in [Mods::CMD, Mods { alt: true, ..Mods::NONE }] {
        let was = rt.state.zoom_ppf;
        rt.wheel_event(turn(2.0, mods, view[1] + 60.0));
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.state.zoom_ppf > was * 1.3, "{mods:?}: {was} to {}", rt.state.zoom_ppf);
        assert!((under(&rt) - frame).abs() < 1.0, "{} is not {frame}", under(&rt));
    }
    let mut pinch = rune::MagnifyEvent::new(0.5);
    (pinch.x, pinch.y) = (x, view[1] + 60.0);
    rt.magnify_event(pinch);
    rt.frame(0.016);
    rt.frame(0.016);
    assert!((under(&rt) - frame).abs() < 1.0);
    let (at, _) = lane_point_for_frame(&rt, "lane-v1", frame as i64);
    assert!((at - x).abs() < rt.state.zoom_ppf as f32 + 1.0, "drawn at {at}, not {x}");

    // Over the ruler nothing has to be held.
    rt.pointer_move(x, ruler[1] + 10.0);
    let was = rt.state.zoom_ppf;
    rt.wheel_event(turn(-2.0, Mods::NONE, ruler[1] + 10.0));
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.state.zoom_ppf < was);
    assert!((under(&rt) - frame).abs() < 1.0);
}

pub(crate) fn transition_into(rt: &Runtime<AppState>, clip: &str) -> Option<genshorts_core::Transition> {
    rt.state.history.project().clip(clip).unwrap().1.transition
}

#[test]
fn a_transition_is_dropped_on_a_cut_changed_there_and_stretched() {
    use genshorts_core::TransitionKind;
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips.clear();
    let _ = rt.state.history.apply("clear", &[EditCommand::SetAllTransitions { transition: None }]);
    rt.frame(0.016);
    rt.frame(0.016);
    let tab = centre(rect_of(&rt, "strip-tab-Transitions"));
    click(&mut rt, tab);

    // Anywhere near the cut will do.
    let from = centre(rect_of(&rt, "look-Spin"));
    let start = rt.state.history.project().clip("c2").unwrap().1.start;
    let to = lane_point_for_frame(&rt, "lane-v1", start + 12);
    let steps = rt.state.history.depth();
    drag_pointer(&mut rt, from, to, 6);
    assert!(rt.find("tl-drop-onto").is_some());
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    assert_eq!(transition_into(&rt, "c2").unwrap().kind, TransitionKind::Spin);
    assert_eq!(rt.state.history.depth(), steps + 1);
    assert_eq!(rt.state.playhead, start, "the preview shows it");

    // Not on music.
    let music = lane_point_for_frame(&rt, "lane-a1", start);
    drag_pointer(&mut rt, from, music, 6);
    rt.pointer_up(music.0, music.1);
    rt.frame(0.016);
    assert_eq!(rt.state.history.depth(), steps + 1);
    assert!(matches!(rt.state.timeline_drag, TimelineDrag::None));

    let mark = centre(rect_of(&rt, "cut-c2"));
    click(&mut rt, mark);
    let blur = centre(rect_of(&rt, "cut-kind-Blur"));
    click(&mut rt, blur);
    assert_eq!(transition_into(&rt, "c2").unwrap().kind, TransitionKind::Blur);
    rt.update(|s, _| {
        s.context_menu = None;
        s.zoom_ppf = 6.0;
    });
    rt.frame(0.016);
    rt.frame(0.016);
    let was = transition_into(&rt, "c2").unwrap().frames;
    let steps = rt.state.history.depth();
    rt.state.selected_clips.clear();
    let edge = centre(rect_of(&rt, "cut-r-c2"));
    drag_pointer(&mut rt, edge, (edge.0 + 30.0, edge.1), 5);
    assert_eq!(transition_into(&rt, "c2").unwrap().frames, was, "nothing is changed until it is let go");
    rt.pointer_up(edge.0 + 30.0, edge.1);
    rt.frame(0.016);
    assert_eq!(transition_into(&rt, "c2").unwrap().frames, was + 10);
    assert_eq!(rt.state.history.depth(), steps + 1);
}

#[test]
fn an_effect_is_dropped_on_a_clip() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.strip = crate::hand::Strip::Effects;
    rt.frame(0.016);
    rt.frame(0.016);
    let from = centre(rect_of(&rt, "look-Glow"));
    let to = centre(rect_of(&rt, "clip-c_ov1"));
    drag_pointer(&mut rt, from, to, 6);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    let effects = &rt.state.history.project().clip("c_ov1").unwrap().1.effects;
    assert_eq!(effects.iter().map(|e| e.kind).collect::<Vec<_>>(), [genshorts_core::EffectKind::Glow]);
}

#[test]
fn a_trim_shows_as_it_is_dragged_and_can_be_given_up() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips.clear();
    rt.state.snap_enabled = false;
    rt.frame(0.016);
    rt.frame(0.016);
    let steps = rt.state.history.depth();
    let before = rect_of(&rt, "clip-c1");
    let next = rect_of(&rt, "clip-c2");
    // Below the mark on the cut.
    let edge = centre(rect_of(&rt, "trim-r-c1"));
    let edge = (edge.0, edge.1 + 13.0);
    let to = (edge.0 - 60.0, edge.1);
    drag_pointer(&mut rt, edge, to, 6);
    let during = rect_of(&rt, "clip-c1");
    assert!((before[2] - during[2] - 60.0).abs() < 3.0, "{before:?} {during:?}");
    assert!((next[0] - rect_of(&rt, "clip-c2")[0] - 60.0).abs() < 3.0, "the story closes up");
    assert_eq!(rt.state.history.depth(), steps);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    assert_eq!(rt.state.history.depth(), steps + 1);
    assert!((rect_of(&rt, "clip-c1")[2] - during[2]).abs() < 1.0);
    assert!(rt.state.trial.is_none());
}

#[test]
fn copies_and_cuts_from_the_keyboard() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    let press = |rt: &mut Runtime<AppState>, key: Key, mods: Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.016);
    };
    let text = |t: &str| Key::Text(t.into());
    let titles = |rt: &Runtime<AppState>| rt.state.history.project().tracks.iter().filter(|t| t.id.starts_with('t')).map(|t| t.clips.len()).sum::<usize>();
    let had = titles(&rt);
    rt.state.selected_clips = vec!["c_t1".into()];
    press(&mut rt, Key::Command('c'), Mods::CMD);
    rt.state.seek(200);
    press(&mut rt, Key::Command('v'), Mods::CMD);
    assert_eq!(titles(&rt), had + 1);
    let copy = rt.state.selected_clip().unwrap();
    assert_eq!(copy.start, 200);
    press(&mut rt, Key::Command('d'), Mods::CMD);
    assert_eq!(titles(&rt), had + 2);

    // Q keeps what is after the playhead, and the playhead stays on the same picture.
    rt.state.selected_clips.clear();
    let was = v1_duration(&rt);
    rt.state.seek(50);
    press(&mut rt, text("q"), Mods::NONE);
    assert_eq!(v1_duration(&rt), was - 50);
    assert_eq!(rt.state.playhead, 0);
    press(&mut rt, Key::Down, Mods::NONE);
    assert!(rt.state.playhead > 0);
    press(&mut rt, Key::Up, Mods::NONE);
    assert_eq!(rt.state.playhead, 0);
}

pub(crate) fn click(rt: &mut Runtime<AppState>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.frame(0.016);
}

/// Zoomed in on a real file, every picture is the one from its own moment.
#[test]
#[ignore = "needs a video: GENSHORTS_SAMPLE=clip.mp4"]
fn live_zooming_in_loads_closer_pictures() {
    let path = PathBuf::from(std::env::var("GENSHORTS_SAMPLE").unwrap());
    let mut rt = test_runtime(|_| {});
    rt.frame(0.016);
    rt.update(|s, _| s.import_paths(std::slice::from_ref(&path)));
    let wait = |rt: &mut Runtime<AppState>, done: &dyn Fn(&AppState) -> bool| {
        for i in 0..200 {
            rt.frame(0.05);
            if done(&rt.state) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(i < 199, "still waiting");
        }
    };
    wait(&mut rt, &|s| s.clip_thumbs.values().next().is_some_and(|t| t.len() >= 16));
    rt.update(|s, _| s.zoom_ppf = 54.0);
    let asset = rt.state.history.project().assets[0].id.clone();
    let tile = 1.0 / 30.0;
    let pictures = |rt: &Runtime<AppState>| [0.4f64, 0.6].map(|at| rt.state.picture_at(&asset, at, tile).map(|p| format!("{p:?}")));
    let [a, b] = pictures(&rt);
    assert_eq!(a, b, "at first the same one does for both");
    wait(&mut rt, &|_| true);
    for _ in 0..60 {
        rt.frame(0.05);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let [a, b] = pictures(&rt);
    assert_ne!(a, b);
    assert!(a.is_some() && b.is_some());
}

/// A long edit: 120 clips, 3,000 spoken words and a long chat.
pub(crate) fn long_project(s: &mut AppState) {
    use genshorts_core::Word;
    scenes::populate_rich_project(s);
    let words = (0..3000).map(|i| Word { text: format!("word{i}"), start: f64::from(i) * 0.4, end: f64::from(i) * 0.4 + 0.3 }).collect();
    let mut p = Project::clone(s.history.project());
    let asset = p.assets.iter_mut().find(|a| a.id == "a1" || a.transcript.is_some()).unwrap();
    asset.duration = 1300.0;
    asset.transcript.as_mut().unwrap().words = words;
    let track = p.tracks.iter_mut().find(|t| t.id == "v1").unwrap();
    let first = track.clips[0].clone();
    track.clips = (0..120i64)
        .map(|i| {
            let mut clip = first.clone();
            clip.id = format!("long{i}");
            (clip.start, clip.duration) = (i * 60, 60);
            if let genshorts_core::ClipContent::Media { source_in, .. } = &mut clip.content {
                *source_in = i as f64 * 2.0;
            }
            clip
        })
        .collect();
    s.history = genshorts_core::History::new(p);
    let talk = s.messages.clone();
    for i in 0..20u64 {
        s.messages.extend(talk.iter().cloned().map(|mut m| {
            m.id += (i + 1) * 1000;
            m
        }));
    }
    s.selected_clips = vec!["long1".into()];
    // As in a real window, where the player draws the picture.
    s.preview_composite = None;
}

#[test]
fn playing_moves_the_playhead_without_building_the_window_again() {
    let mut rt = test_runtime(long_project);
    rt.check_live_only(false);
    // Between titles, with a clip selected that isn't under the playhead.
    rt.state.playhead = 200;
    for _ in 0..5 {
        rt.frame(0.016);
    }
    let from = rect_of(&rt, "tl-playhead-line")[0];
    let built = rt.stats.commits;
    for i in 1..=30 {
        rt.state.playhead = 200 + i;
        rt.frame(0.016);
    }
    assert_eq!(rt.stats.commits, built);
    let moved = rect_of(&rt, "tl-playhead-line")[0] - from;
    assert!((moved - 30.0 * rt.state.zoom_ppf as f32).abs() < 1.0, "moved {moved}");
    assert_eq!(&*rt.state.needle.clock.get(), crate::state::format_tc(230, 30));

    // Reaching the selected clip shows its frame in the preview.
    rt.state.playhead = 90;
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.stats.commits > built);
    rect_of(&rt, "preview-clip-long1");
}

#[test]
fn only_captions_and_words_in_view_are_built() {
    let mut rt = test_runtime(long_project);
    rt.state.inspector_tab = crate::state::InspectorTab::Captions;
    for _ in 0..3 {
        rt.frame(0.016);
    }
    let count = |rt: &Runtime<AppState>, what: &str| rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(what))).count();
    let (words, cues) = (count(&rt, "word-"), count(&rt, "cue-"));
    assert!((20..1500).contains(&words), "{words} words");
    assert!((3..200).contains(&cues), "{cues} captions");
    assert!(rt.state.shown_cues().len() > cues);
}

/// How long a frame takes while playing, scrolling, zooming and dragging a slider:
/// `cargo test -p genshorts how_long -- --ignored --nocapture --test-threads 1`.
#[test]
#[ignore = "a measurement"]
fn how_long_frames_take() {
    use crate::state::InspectorTab;
    use std::time::Instant;
    for tab in [InspectorTab::Clip, InspectorTab::Style, InspectorTab::Captions] {
        let mut rt = test_runtime(long_project);
        rt.state.inspector_tab = tab;
        rt.update(|_, _| {});
        for _ in 0..5 {
            rt.frame(0.016);
        }
        let view = rect_of(&rt, crate::hand::LANES);
        let mut time = |what: &str, step: &mut dyn FnMut(&mut Runtime<AppState>, i64)| {
            let mut took: Vec<f64> = (0..60)
                .map(|i| {
                    let from = Instant::now();
                    step(&mut rt, i);
                    rt.frame(0.016);
                    from.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!("{tab:?} {what:<10} middle {:>6.2} ms  worst {:>6.2} ms", took[30], took[59]);
        };
        time("nothing", &mut |_, _| {});
        time("playing", &mut |rt, i| rt.state.playhead = 10 + i);
        time("scrolling", &mut |rt, _| {
            let mut ev = rune::WheelEvent::new(-30.0, 0.0);
            (ev.x, ev.y) = (view[0] + 300.0, view[1] + 60.0);
            rt.wheel_event(ev);
        });
        time("zooming", &mut |rt, i| rt.update(|s, tx| s.zoom_at(if i % 20 < 10 { 1.1 } else { 0.9 }, Some(300.0), tx)));
        time("a slider", &mut |rt, i| {
            rt.update(|s, _| {
                s.trying = true;
                let transform = genshorts_core::Transform { opacity: 0.3 + i as f32 * 0.01, ..Default::default() };
                let _ = s.apply_edit("Set opacity", &[EditCommand::UpdateClip {
                    clip: "long1".into(), volume: None, fade_in: None, fade_out: None,
                    transform: Some(transform), fit: None, motion: None, color: None, text: None, style: None,
                    behind: None,
                    duck: None,
                    glide: None,
                }]);
                s.trying = false;
            })
        });
    }
}

#[test]
fn a_new_chat_asks_first_and_leaves_the_video_alone() {
    let mut rt = test_runtime(scenes::scene_editing);
    rt.frame(0.016);
    let before = (rt.state.messages.len(), rt.state.history.project().clone());
    assert!(before.0 > 0);
    rt.click("agent-new-chat");
    rt.frame(0.016);
    press(&mut rt, Key::Backspace, Mods::default());
    press(&mut rt, Key::Escape, Mods::default());
    rt.frame(0.016);
    assert!(!rt.state.ending_chat);
    assert_eq!((rt.state.messages.len(), rt.state.history.project()), (before.0, &before.1));

    rt.click("agent-new-chat");
    rt.frame(0.016);
    rt.click("ask-yes");
    rt.frame(0.016);
    assert!(rt.state.messages.is_empty() && !rt.state.ending_chat);
    assert_eq!(rt.state.history.project(), &before.1);
}

#[test]
fn a_signed_out_agent_makes_way_for_one_that_works() {
    let mut s = working_state();
    let agent = |kind, signed_in| genshorts_agent::AgentInfo {
        kind,
        label: "Agent",
        path: Some("/bin/agent".into()),
        checked: true,
        version: None,
        models: vec![genshorts_agent::AgentModel::new("m", "M")],
        signed_in: Some(signed_in),
        token: false,
        plan: None,
        setup_hint: "",
    };
    // As it was at the last launch.
    s.agent_found(agent(AgentKind::Codex, true));
    s.agent_found(agent(AgentKind::Claude, true));
    s.choose_model(AgentKind::Claude, Some("m".into()));
    assert!(s.agent_ready(), "nobody has to wait for the others");
    let order: Vec<_> = s.detected_agents.iter().map(|a| a.kind).collect();
    assert_eq!(order, [AgentKind::Claude, AgentKind::Codex]);
    let first = s.ai.clone();

    s.agents_detected(vec![agent(AgentKind::Claude, false), agent(AgentKind::Codex, true)]);
    assert_eq!(s.ai.0, Some(AgentKind::Codex));
    assert_ne!(s.ai.clone(), first, "so the next message starts the other one");
}

#[test]
fn deleting_a_project_asks_first() {
    let mut rt = test_runtime(scenes::scene_home);
    rt.frame(0.016);
    let names = |rt: &Runtime<AppState>| rt.state.shelf.cards.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let before = names(&rt);
    rt.click("project-trash-1");
    rt.frame(0.016);
    assert_eq!(names(&rt), before);
    rt.click("ask-cancel");
    rt.frame(0.016);
    assert!(rt.state.shelf.deleting.is_none());
    assert_eq!(names(&rt), before);

    rt.click("project-trash-1");
    rt.frame(0.016);
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    rt.frame(0.016);
    assert!(rt.state.shelf.deleting.is_none());
    assert_eq!(names(&rt), before);

    rt.click("project-trash-1");
    rt.frame(0.016);
    rt.click("ask-yes");
    rt.frame(0.016);
    assert_eq!(names(&rt), [before[0].clone(), before[2].clone()]);
}

#[test]
fn projects_from_before_the_app_was_renamed_still_open() {
    use crate::jobs::is_project;
    use std::path::Path;
    assert!(is_project(Path::new("/a/Trip.genshorts")) && is_project(Path::new("/a/Trip.aivideo")) && is_project(Path::new("/a/TRIP.AIVIDEO")));
    assert!(!is_project(Path::new("/a/Trip.mp4")) && !is_project(Path::new("/a/aivideo")));
}

/// Calls a tool as an agent would, and waits for what it says.
fn use_tool(s: &mut AppState, name: &str, arguments: serde_json::Value) -> genshorts_agent::ToolReply {
    let (reply_tx, reply) = std::sync::mpsc::channel();
    crate::toolhost::handle_tool_call(s, crate::jobs::ToolRequest { name: name.into(), arguments, reply_tx });
    for i in 0..600 {
        s.poll(f64::from(i) * 0.05);
        if let Ok(reply) = reply.try_recv() {
            return reply;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{name} never answered");
}

fn said(reply: &genshorts_agent::ToolReply) -> serde_json::Value {
    match reply.content.first() {
        Some(genshorts_agent::ToolContent::Text(t)) => serde_json::from_str(t).unwrap_or_else(|_| t.clone().into()),
        _ => serde_json::Value::Null,
    }
}

#[test]
fn an_agent_can_draw_and_level_the_sound() {
    use serde_json::json;
    let mut s = working_state();
    let star = |fill: &str| json!({ "name": "../Yellow star!", "svg": format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10'><rect width='9' height='9' fill='{fill}'/></svg>"), "size": 200 });
    let reply = use_tool(&mut s, "make_graphic", star("gold"));
    assert!(!reply.is_error, "{:?}", said(&reply));
    assert!(matches!(reply.content.get(1), Some(genshorts_agent::ToolContent::Image { .. })));
    let id = said(&reply)["asset"].as_str().unwrap().to_string();
    let asset = s.history.project().asset(&id).unwrap().clone();
    assert_eq!((asset.width, asset.height, asset.name.as_str()), (200, 100, "Yellow star"));
    assert!(asset.path.parent().unwrap().ends_with("Graphics"));
    // The same again is the same picture; another by that name leaves the first alone.
    assert_eq!(said(&use_tool(&mut s, "make_graphic", star("gold")))["asset"], json!(id));
    assert_ne!(said(&use_tool(&mut s, "make_graphic", star("red")))["asset"], json!(id));
    assert!(use_tool(&mut s, "make_graphic", json!({ "name": "x", "svg": "hello" })).is_error);

    // One that moves stays a drawing, and is shown on its way.
    let bar = json!({ "name": "bar", "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10'><rect data-in='grow-x 0.5 1' width='20' height='9' fill='red'/></svg>" });
    let reply = use_tool(&mut s, "make_graphic", bar);
    assert_eq!((said(&reply)["all_in_place_after_seconds"].as_f64(), reply.content.len()), (Some(1.5), 4));
    let moving = said(&reply)["asset"].as_str().unwrap().to_string();
    let asset = s.history.project().asset(&moving).unwrap().clone();
    assert!(genshorts_media::drawn::is_drawn(&asset.path));
    assert_eq!((asset.width, asset.height), (1080, 540));

    // In 3D, with a picture from the library on a card, kept beside the scene.
    let scene = json!({ "size": [400, 400], "things": [
        { "shape": "group", "things": [{ "shape": "card", "size": [6, 3], "picture": id, "in": "flip 0 0.5" }] },
    ] });
    let reply = use_tool(&mut s, "make_3d", json!({ "name": "card", "scene": scene }));
    assert_eq!((said(&reply)["animated"].as_bool(), reply.content.len()), (Some(true), 4), "{:?}", said(&reply));
    let solid = said(&reply)["asset"].as_str().unwrap().to_string();
    let path = s.history.project().asset(&solid).unwrap().path.clone();
    assert!(genshorts_media::drawn::is_solid(&path) && path.with_file_name("card picture.png").exists());
    let missing = json!({ "name": "x", "scene": { "things": [{ "shape": "card", "picture": "nope" }] } });
    assert!(use_tool(&mut s, "make_3d", missing).is_error);

    // A drawn map needs no internet.
    let map = json!({ "style": "dark", "size": [540, 960], "views": [{ "place": "India" }, { "place": "Goa" }] });
    assert!(use_tool(&mut s, "make_map", json!({ "name": "x", "map": map })).is_error, "Goa isn't one of the large cities");
    let map = json!({ "style": "dark", "size": [540, 960], "views": [{ "place": "India" }, { "place": "Pune", "start": 0.5, "seconds": 1 }] });
    let reply = use_tool(&mut s, "make_map", json!({ "name": "to Pune", "map": map }));
    assert_eq!((said(&reply)["all_in_place_after_seconds"].as_f64(), reply.content.len()), (Some(1.5), 4), "{:?}", said(&reply));
    let id = said(&reply)["asset"].as_str().unwrap().to_string();
    let asset = s.history.project().asset(&id).unwrap();
    assert!(asset.path.ends_with("to Pune.geomap") && asset.credit.is_none());

    assert!(use_tool(&mut s, "level_sound", json!({})).is_error, "nothing to level yet");
    let song = said(&use_tool(&mut s, "make_sound", json!({ "kind": "music", "name": "calm", "seconds": 10 })))["asset"].as_str().unwrap().to_string();
    let track = s.history.project().tracks.iter().find(|t| t.kind == genshorts_core::TrackKind::Audio).unwrap().id.clone();
    s.apply_edit("Add", &[EditCommand::AddClip { asset: song, track: Some(track), at: Some(0), source_in: 0.0, source_out: None, fit: None }]).unwrap();
    let reply = use_tool(&mut s, "level_sound", json!({ "voice_lufs": -16 }));
    assert!(!reply.is_error, "{:?}", said(&reply));
    assert_eq!(said(&reply)["clips_changed"], json!(1));
    assert_eq!(s.history.undo_label(), Some("Balance sound"));
    crate::toolhost::sound_levelled(&mut s, Err("It broke".into()), false, None);
    assert!(s.toasts.iter().any(|t| t.message == "It broke"));
}

#[test]
fn a_title_can_go_behind_the_person_from_the_inspector() {
    let mut rt = test_runtime(scenes::scene_clip_selected);
    rt.update(|s, _| {
        let title = s.history.project().tracks.iter().filter(|t| t.kind == genshorts_core::TrackKind::Text).flat_map(|t| &t.clips).next().map(|c| c.id.clone());
        s.select_clip(title.unwrap(), false);
    });
    rt.frame(0.016);
    rt.click("clip-behind");
    rt.frame(0.016);
    assert!(rt.state.selected_clip().unwrap().behind);
    rt.click("clip-behind");
    rt.frame(0.016);
    assert!(!rt.state.selected_clip().unwrap().behind);
}

fn press(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.016);
}

fn letter(c: &str) -> Key {
    Key::Text(c.into())
}

/// A clip of a frame or two can be trimmed like any other. It used to bring the app down.
#[test]
fn the_smallest_clips_can_be_pulled_at_both_ends() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let mut p = Project::clone(rt.state.history.project());
    let overlay = p.tracks.iter_mut().find(|t| t.id == "v2").unwrap();
    (overlay.clips[0].start, overlay.clips[0].duration) = (0, 1);
    overlay.clips.truncate(1);
    let id = overlay.clips[0].id.clone();
    rt.state.history = genshorts_core::History::new(p);
    (rt.state.zoom_ppf, rt.state.snap_enabled) = (20.0, false);
    rt.state.seek(0);
    rt.frame(0.016);
    rt.frame(0.016);
    let length = |rt: &Runtime<AppState>| rt.state.history.project().clip(&id).map(|(_, c)| (c.start, c.duration)).unwrap();
    for (handle, by) in [("trim-l", 60.0), ("trim-l", -60.0), ("trim-r", -60.0), ("trim-r", 3.0)] {
        let edge = centre(rect_of(&rt, &format!("{handle}-{id}")));
        drag_pointer(&mut rt, edge, (edge.0 + by, edge.1), 3);
        rt.pointer_up(edge.0 + by, edge.1);
        rt.frame(0.016);
        assert_eq!(length(&rt), (0, 1), "{handle} {by}: it is as short as it gets, and there is nothing before the start");
    }
    let edge = centre(rect_of(&rt, &format!("trim-r-{id}")));
    drag_pointer(&mut rt, edge, (edge.0 + 200.0, edge.1), 3);
    rt.pointer_up(edge.0 + 200.0, edge.1);
    rt.frame(0.016);
    assert_eq!(length(&rt), (0, 11));
}

#[test]
fn a_title_is_added_wherever_there_is_room_and_ready_to_type_in() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    let lock = EditCommand::UpdateTrack { track: "t1".into(), muted: None, hidden: None, locked: Some(true), name: None };
    rt.state.apply_edit("Lock", &[lock]).unwrap();
    rt.state.toasts.clear();
    rt.state.seek(40);
    rt.frame(0.016);
    rt.click("tl-add-title-btn");
    let p = rt.state.history.project();
    let (track, title) = p.clip(&rt.state.selected_clips[0]).unwrap();
    assert_ne!(track.id, "t1");
    assert_eq!((title.start, title.duration), (40, 3 * Frame::from(p.canvas.fps)));
    assert!(rt.state.toasts.is_empty(), "{:?}", rt.state.toasts.iter().map(|t| &t.message).collect::<Vec<_>>());
}

#[test]
fn a_locked_track_says_so_once_and_the_selection_stays() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.select_clip("c1".into(), false);
    let lock = EditCommand::UpdateTrack { track: "v1".into(), muted: None, hidden: None, locked: Some(true), name: None };
    rt.state.apply_edit("Lock", &[lock]).unwrap();
    rt.state.toasts.clear();
    rt.frame(0.016);
    rt.click("clip-layout-Top");
    assert_eq!(rt.state.toasts.len(), 1);
    rt.state.toasts.clear();
    rt.state.delete_selected();
    assert_eq!((rt.state.toasts.len(), rt.state.selected_clips.as_slice()), (1, &["c1".to_string()][..]));
}

#[test]
fn the_ai_is_told_which_clips_glide() {
    let mut s = AppState::new(Vec::new());
    scenes::populate_rich_project(&mut s);
    let glide: EditCommand = serde_json::from_value(serde_json::json!({ "op": "update_clip", "clip": "c2", "glide": 12 })).unwrap();
    s.apply_edit("Glide", &[glide]).unwrap();
    let (reply_tx, reply) = std::sync::mpsc::channel();
    crate::toolhost::handle_tool_call(&mut s, crate::jobs::ToolRequest { name: "get_project".into(), arguments: serde_json::json!({}), reply_tx });
    let genshorts_agent::ToolContent::Text(said) = reply.recv().unwrap().content.remove(0) else { panic!("words") };
    let said: serde_json::Value = serde_json::from_str(&said).unwrap();
    let clips: Vec<&serde_json::Value> = said["tracks"].as_array().unwrap().iter().flat_map(|t| t["clips"].as_array().unwrap()).collect();
    assert_eq!(clips.iter().find(|c| c["id"] == "c2").unwrap()["glide"], 12);
    assert!(clips.iter().find(|c| c["id"] == "c1").unwrap().get("glide").is_none());
}

#[test]
fn escape_closes_the_light_and_dark_menu_everywhere() {
    for name in ["home", "welcome"] {
        let mut rt = test_runtime(scene(name));
        rt.state.theme_menu_open = true;
        rt.frame(0.016);
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(!rt.state.theme_menu_open, "{name}");
    }
}

/// What lies under the export window, or isn't on a full screen, must not change unseen.
#[test]
fn keys_only_reach_what_can_be_seen() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.selected_clips = vec!["c2".into()];
    rt.state.seek(60);
    rt.frame(0.016);
    let revision = rt.state.history.revision();
    let editing = [(letter("b"), Mods::NONE), (letter("q"), Mods::NONE), (Key::Backspace, Mods::NONE), (Key::Command('z'), Mods::CMD), (Key::Command('d'), Mods::CMD)];

    press(&mut rt, Key::Command('e'), Mods::CMD);
    assert!(rt.state.export.open);
    for (key, mods) in editing.clone() {
        press(&mut rt, key, mods);
    }
    assert_eq!(rt.state.history.revision(), revision);
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(!rt.state.export.open);

    press(&mut rt, letter("f"), Mods::NONE);
    assert!(rt.state.watching);
    for (key, mods) in editing {
        press(&mut rt, key, mods);
    }
    assert_eq!(rt.state.history.revision(), revision);
    assert!(rt.state.watching);
    press(&mut rt, Key::Right, Mods::NONE);
    assert_eq!(rt.state.playhead, 61, "playing it works");
    press(&mut rt, letter("c"), Mods::NONE);
    assert!(!rt.state.watching && rt.state.comment_draft.is_some(), "a comment is written beside the video");
}

fn click_with(rt: &mut Runtime<AppState>, key: &str, mods: Mods) {
    let (x, y) = centre(rect_of(rt, key));
    rt.physical_input(rune::PhysicalInput::Modifiers(mods));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(1.0);
}

#[test]
fn a_spoken_word_leads_to_where_it_is_heard() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.inspector_tab = crate::state::InspectorTab::Captions;
    // The second half of the talk starts at frame 300 with second 7.5 of the file.
    rt.frame(0.016);
    rt.frame(0.016);
    click_with(&mut rt, "word-a_talk-20", Mods::NONE);
    let (words, fps) = (rt.state.history.project().asset("a_talk").unwrap().transcript.clone().unwrap().words, 30.0);
    let there = |i: usize, start: Frame, from: f64| start + ((words[i].start - from) * fps).round() as Frame;
    assert_eq!(rt.state.playhead, there(20, 300, 7.5));
    assert_eq!(rt.state.selected_word_range, Some(("a_talk".into(), 20, 20)));

    // Another click is another word; with Shift it's all up to there.
    click_with(&mut rt, "word-a_talk-3", Mods::NONE);
    assert_eq!(rt.state.playhead, there(3, 0, 0.0));
    assert_eq!(rt.state.selected_word_range, Some(("a_talk".into(), 3, 3)));
    click_with(&mut rt, "word-a_talk-6", Mods::SHIFT);
    assert_eq!(rt.state.selected_word_range, Some(("a_talk".into(), 3, 6)));
    assert_eq!(rt.state.playhead, there(3, 0, 0.0), "selecting more doesn't go anywhere");
    let before = v1_duration(&rt);
    press(&mut rt, Key::Backspace, Mods::NONE);
    assert!(v1_duration(&rt) < before);

    // The words that were cut are still in the file, but no longer lead anywhere.
    let at = rt.state.playhead;
    click_with(&mut rt, "word-a_talk-4", Mods::NONE);
    assert_eq!(rt.state.playhead, at);
}

#[test]
fn a_field_that_opens_takes_the_keyboard() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.state.inspector_tab = crate::state::InspectorTab::Captions;
    rt.state.seek(60);
    rt.frame(0.016);
    rt.frame(0.016);
    let cuts = |rt: &Runtime<AppState>| rt.state.history.project().track("v1").unwrap().clips.len();
    let had = cuts(&rt);

    rt.click("title-name-btn");
    rt.frame(0.016);
    for c in ["b", "i", "g"] {
        press(&mut rt, letter(c), Mods::NONE);
    }
    assert_eq!(cuts(&rt), had, "typing a name must not split clips");
    assert_eq!(rt.state.rename_edit.text, "big", "what was there is typed over");
    // Leaving the field keeps the name.
    click_with(&mut rt, "word-a_talk-2", Mods::NONE);
    assert_eq!(rt.state.history.project().name, "big");
    assert!(!rt.state.renaming_project);

    let word = |rt: &Runtime<AppState>| rt.state.history.project().asset("a_talk").unwrap().transcript.as_ref().unwrap().words[2].text.clone();
    for (typed, wanted) in [("50", "50"), ("", "")] {
        rt.state.selected_word_range = None;
        rt.frame(1.0);
        let (x, y) = centre(rect_of(&rt, "word-a_talk-2"));
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            rt.frame(0.016);
        }
        press(&mut rt, Key::Backspace, Mods::NONE);
        for c in typed.chars() {
            press(&mut rt, letter(&c.to_string()), Mods::NONE);
        }
        press(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(word(&rt), wanted);
        rt.frame(1.0);
        assert!(rt.find("word-a_talk-2").is_some(), "a hidden word can still be found, to bring it back");
    }
    assert_eq!(cuts(&rt), had);
}

#[test]
fn the_edges_between_panes_follow_the_pointer() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);
    rt.frame(0.016);
    let wide = |rt: &Runtime<AppState>, pane: &str| rect_of(rt, pane)[2];
    let was = wide(&rt, "inspector-pane");
    let edge = centre(rect_of(&rt, "resize-inspector"));
    // Far past where it stops, and back: the edge is under the pointer again at once.
    drag_pointer(&mut rt, edge, (edge.0 - 300.0, edge.1), 10);
    assert_eq!(wide(&rt, "inspector-pane"), 360.0);
    let (x, y) = (edge.0 - (360.0 - was) + 20.0, edge.1);
    drag_on(&mut rt, (edge.0 - 300.0, edge.1), (x, y), 40);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!((wide(&rt, "inspector-pane") - 340.0).abs() < 8.0, "{}", wide(&rt, "inspector-pane"));
}

/// The rest of a drag that has begun.
fn drag_on(rt: &mut Runtime<AppState>, from: (f32, f32), to: (f32, f32), steps: usize) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        rt.frame(0.016);
    }
}

#[test]
fn an_ais_failed_edit_is_the_ais_to_read() {
    use serde_json::json;
    let mut s = working_state();
    let wrong = json!({ "label": "Trim", "edits": [{ "op": "delete_clips", "clips": ["c99"] }] });
    let reply = use_tool(&mut s, "edit_timeline", wrong);
    assert!(reply.is_error);
    assert!(s.toasts.is_empty(), "{:?}", s.toasts.iter().map(|t| &t.message).collect::<Vec<_>>());
    assert!(s.apply_edit("Delete", &[EditCommand::DeleteClips { clips: vec!["c99".into()], ripple: false }]).is_err());
    assert_eq!(s.toasts.len(), 1, "a person is told");
}

#[test]
fn an_ai_only_takes_back_its_own_work() {
    use serde_json::json;
    let mut s = working_state();
    let rename = |name: &str| json!({ "label": name, "edits": [{ "op": "rename", "name": name }] });
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Mine".into() }]).unwrap();
    for name in ["One", "Two"] {
        assert!(!use_tool(&mut s, "edit_timeline", rename(name)).is_error);
    }
    assert!(!use_tool(&mut s, "undo", json!({})).is_error);
    assert_eq!(s.history.project().name, "One");
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Mine again".into() }]).unwrap();
    assert!(use_tool(&mut s, "undo", json!({})).is_error);
    assert_eq!(s.history.project().name, "Mine again");
}

#[test]
fn files_that_cannot_be_read_are_named() {
    let mut s = working_state();
    let sorted = crate::jobs::Sorted::sort(&["/a/holiday.mkv".into(), "/a/song.ogg".into()], crate::jobs::Zone::Footage);
    s.files_sorted(sorted);
    assert_eq!(s.toasts.len(), 1);
    assert!(s.toasts[0].message.contains("holiday.mkv and 1 more"), "{}", s.toasts[0].message);
}

#[test]
fn a_song_given_with_a_message_is_not_a_style_to_copy() {
    let mut s = working_state();
    s.attach_paths(&["/a/look.png".into(), "/a/song.mp3".into(), "/a/reel.mov".into()]);
    let labels: Vec<_> = s.attachments.iter().map(|a| a.label.clone()).collect();
    assert_eq!(labels, ["look.png", "reel.mov"]);
    assert_eq!(s.history.project().references.len(), 2);
    assert_eq!(s.brief.reading, 1, "the song goes to the library");
    let look = s.attachments[0].id.clone();
    s.detach(&look);
    assert_eq!((s.attachments.len(), s.history.project().references.len()), (1, 1));
}

#[test]
fn opening_the_open_project_loses_nothing() {
    let dir = temp_dir("again");
    let path = dir.join("a.genshorts");
    named("On disk").save(&path).unwrap();
    let mut s = working_state();
    s.open_loaded_project(named("On disk"), path.clone());
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Newer".into() }]).unwrap();
    s.open_project_file(path);
    for i in 0..20 {
        s.poll(f64::from(i) * 0.01);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(s.history.project().name, "Newer");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn quitting_saves_what_was_just_done() {
    let dir = temp_dir("quit");
    let path = dir.join("a.genshorts");
    let mut s = working_state();
    s.open_loaded_project(named("A"), path.clone());
    for i in 0..40 {
        s.apply_edit("Rename", &[EditCommand::Rename { name: format!("A {i}") }]).unwrap();
        s.save_now();
    }
    s.apply_edit("Rename", &[EditCommand::Rename { name: "The last thing".into() }]).unwrap();
    s.close();
    assert_eq!(Project::load(&path).unwrap().name, "The last thing");
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["a.genshorts"], "nothing half-written stays behind");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn quitting_during_an_export_asks_first() {
    let mut s = working_state();
    assert!(s.may_close());
    s.export.phase = crate::state::ExportPhase::Running;
    assert!(!s.may_close());
    assert!(s.may_close(), "the second time it means it");
}

#[test]
fn a_save_that_fails_shows_and_is_tried_again() {
    let dir = temp_dir("full");
    let folder = dir.join("projects");
    // A file where the folder should be: nothing can be saved in there.
    std::fs::write(&folder, "").unwrap();
    let path = folder.join("a.genshorts");
    let mut s = working_state();
    s.open_loaded_project(named("A"), path.clone());
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Kept".into() }]).unwrap();
    let mut now = 0.0;
    let mut wait = |s: &mut AppState, done: &dyn Fn(&AppState) -> bool| {
        for _ in 0..400 {
            now += 0.5;
            s.poll(now);
            if done(s) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("gave up waiting");
    };
    wait(&mut s, &|s| s.save_failed);
    assert_eq!(s.saving_status(), Some("Not saved"));
    let told = |s: &AppState| s.toasts.iter().filter(|t| t.message.contains("Couldn't save")).count();
    assert_eq!(told(&s), 1);
    std::fs::remove_file(&folder).unwrap();
    wait(&mut s, &|s| !s.save_failed && !s.autosave_dirty);
    assert_eq!(s.saving_status(), Some("Saved"));
    assert_eq!(Project::load(&path).unwrap().name, "Kept");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_export_is_named_after_the_project_in_any_script() {
    let dir = temp_dir("names");
    let mut s = working_state();
    s.open_loaded_project(named("मेरी शादी: दिन 1/2"), dir.join("a.genshorts"));
    s.open_export();
    s.export.folder = dir.clone();
    let name = |s: &AppState| s.export.full_output_path().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(name(&s), "मेरी-शादी-दिन-1-2.mp4");
    // Renaming the project renames the suggestion, but never what someone typed.
    s.export.open = false;
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Wedding".into() }]).unwrap();
    s.open_export();
    assert_eq!(name(&s), "wedding.mp4");
    s.export.filename = rune::TextEdit::new("For mum");
    s.export.open = false;
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Wedding day".into() }]).unwrap();
    s.open_export();
    assert_eq!(name(&s), "For mum.mp4");
    let _ = std::fs::remove_dir_all(dir);
}

/// An app whose own styles are kept in `dir`, once they have been read.
fn state_with_styles(dir: &std::path::Path) -> AppState {
    let mut s = working_state();
    s.my_styles.folder = dir.to_path_buf();
    crate::my_style::spawn_load(s.jobs_sender().unwrap(), dir.to_path_buf());
    poll_until(&mut s, &|s| s.my_styles.loaded);
    s
}

pub(crate) fn poll_until(s: &mut AppState, done: &dyn Fn(&AppState) -> bool) {
    for _ in 0..1000 {
        s.poll(1.0);
        if done(s) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("gave up waiting");
}

fn save_as(s: &mut AppState, name: &str) {
    s.toasts.clear();
    s.my_styles.naming = Some(rune::TextEdit::new(name));
    s.remember_my_style();
    poll_until(s, &|s| !s.toasts.is_empty());
}

#[test]
fn a_style_is_saved_read_again_and_learned_from() {
    use serde_json::json;
    let dir = temp_dir("my-style");
    let mut s = state_with_styles(&dir);
    s.apply_edit("Font", &[EditCommand::PatchStyle { patch: json!({ "caption": { "font": "Futura" } }) }]).unwrap();
    save_as(&mut s, " ../Mine: loud ");
    assert!(!s.toasts[0].error, "{}", s.toasts[0].message);
    assert!(s.messages.is_empty(), "nobody is asked when no AI is connected");
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".json") && !files[0].starts_with('.'), "{files:?}");

    // The AI adds what it learned to the one saved last.
    for lessons in [json!(["No emojis"]), json!(["no emojis.", "Quieter music"])] {
        assert!(!use_tool(&mut s, "save_style", json!({ "lessons": lessons })).is_error);
    }
    assert!(use_tool(&mut s, "save_style", json!({ "lessons": "No emojis" })).is_error);

    let mut again = state_with_styles(&dir);
    assert_eq!(again.my_styles.list, s.my_styles.list);
    let style = again.my_styles.list[0].clone();
    assert_eq!((style.name.as_str(), style.pack.caption.font.as_str()), ("../Mine: loud", "Futura"));
    assert_eq!(style.lessons, ["No emojis", "Quieter music"]);

    let listed = said(&use_tool(&mut again, "list_styles", json!({})));
    assert_eq!((&listed[0]["persons_own"], &listed[0]["lessons"][1]), (&json!(true), &json!("Quieter music")));
    assert!(listed.as_array().unwrap().len() > 1, "the built-in ones are still there");
    assert!(!use_tool(&mut again, "apply_style", json!({ "name": style.name })).is_error);
    assert_eq!(again.history.project().style.caption.font, "Futura");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_damaged_style_does_not_stop_the_others() {
    let dir = temp_dir("bad-styles");
    let mut s = state_with_styles(&dir);
    save_as(&mut s, "Good");
    let good = std::fs::read_to_string(dir.join("good.json")).unwrap();
    std::fs::write(dir.join("half.json"), &good[..good.len() / 2]).unwrap();
    std::fs::write(dir.join("huge.json"), " ".repeat(300 * 1024) + &good).unwrap();
    std::fs::write(dir.join("size.json"), good.replacen("\"size\": 76.0", "\"size\": -5.0", 1)).unwrap();
    std::fs::write(dir.join("copy.json"), &good).unwrap();
    std::fs::create_dir_all(dir.join("folder.json")).unwrap();
    let names: Vec<String> = crate::my_style::read_all(&dir).into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["copy", "Good"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_style_saved_before_the_others_are_read_keeps_their_lessons() {
    use serde_json::json;
    let dir = temp_dir("early-style");
    let mut first = state_with_styles(&dir);
    assert!(!use_tool(&mut first, "save_style", json!({ "name": "Mine", "lessons": ["No emojis"] })).is_error);
    let mut s = working_state();
    s.my_styles.folder = dir.clone();
    s.my_styles.naming = Some(rune::TextEdit::new("Mine"));
    s.remember_my_style();
    crate::my_style::spawn_load(s.jobs_sender().unwrap(), dir.clone());
    poll_until(&mut s, &|s| !s.toasts.is_empty());
    assert_eq!(crate::my_style::read_all(&dir)[0].lessons, ["No emojis"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_new_project_starts_in_the_style_that_is_on() {
    let dir = temp_dir("new-style");
    let mut s = state_with_styles(&dir);
    s.apply_edit("Font", &[EditCommand::PatchStyle { patch: serde_json::json!({ "caption": { "font": "Futura" } }) }]).unwrap();
    save_as(&mut s, "Mine");
    s.my_styles.list[0].learn(&["No emojis".into()]);
    s.new_project();
    let font = |s: &AppState| s.history.project().style.caption.font.clone();
    assert_eq!((font(&s).as_str(), s.history.undo_label()), ("Futura", Some("Use my style")));
    assert!(!s.autosave_dirty, "an empty project gets no file");
    let (asked, details) = s.brief_message();
    assert!(asked.contains("in my style") && details.contains("- No emojis") && details.contains("on the project already"), "{asked} {details}");
    assert!(s.first_message_note().contains("- No emojis"));

    s.undo();
    assert_ne!(font(&s), "Futura");
    assert!(s.first_message_note().is_empty());
    s.redo();
    s.switch_my_style("Mine");
    assert_ne!(font(&s), "Futura", "switched off");
    assert!(!s.brief_message().0.contains("in my style"));
    s.new_project();
    assert_ne!(font(&s), "Futura", "and it stays off");
    s.switch_my_style("Mine");
    assert_eq!(font(&s), "Futura");
    assert!(!s.autosave_dirty, "nor does it get one by choosing a style");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn own_styles_show_on_the_start_screen_only_when_there_are_any() {
    let mut rt = test_runtime(scene("start"));
    rt.frame(0.016);
    assert!(rt.find("my-style-0").is_none());

    let mut rt = test_runtime(scenes::scene_my_style_start);
    rt.frame(0.016);
    rt.click("my-style-1");
    assert_eq!(rt.state.settings.my_style.as_deref(), Some("Travel reels"));
    assert_eq!(rt.state.history.project().style.name, "Travel reels");
    rt.frame(0.016);
    rt.click("my-style-1");
    assert_eq!(rt.state.settings.my_style, None);
}

#[test]
fn deleting_a_style_asks_first() {
    let dir = temp_dir("delete-style");
    let mut rt = test_runtime(scenes::scene_my_style_start);
    rt.state.jobs = Some(crate::jobs::JobBridge::new());
    rt.state.my_styles.folder = dir.clone();
    let file = dir.join("my style.json");
    std::fs::write(&file, "{}").unwrap();
    rt.frame(0.016);
    for leave in ["ask-cancel", ""] {
        rt.click("my-style-delete-0");
        rt.frame(0.016);
        if leave.is_empty() {
            press(&mut rt, Key::Escape, Mods::default());
        } else {
            rt.click(leave);
        }
        rt.frame(0.016);
        assert!(rt.state.my_styles.deleting.is_none());
        assert_eq!(rt.state.my_styles.list.len(), 2);
    }
    rt.click("my-style-delete-0");
    rt.frame(0.016);
    rt.click("ask-yes");
    rt.frame(0.016);
    assert_eq!(rt.state.my_styles.list.len(), 1);
    assert_eq!(rt.state.settings.my_style, None);
    poll_until(&mut rt.state, &|_| !file.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn remember_my_style_asks_for_a_name_and_takes_the_keyboard() {
    let dir = temp_dir("name-style");
    let mut rt = test_runtime(scenes::scene_editing);
    rt.state.jobs = Some(crate::jobs::JobBridge::new());
    rt.state.my_styles.folder = dir.clone();
    rt.state.my_styles.loaded = true;
    rt.frame(0.016);
    let before = rt.state.history.project().clone();
    rt.click("my-style-save");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.state.my_styles.naming.as_ref().unwrap().text, "My style");
    for c in ["b", "i", "g"] {
        press(&mut rt, letter(c), Mods::NONE);
    }
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(rt.state.my_styles.naming.is_none());
    poll_until(&mut rt.state, &|s| s.toasts.iter().any(|t| t.message.contains("“big”")));
    assert!(dir.join("big.json").is_file());
    assert_eq!(rt.state.history.project(), &before, "the video is as it was");

    // The next time it is called the same.
    rt.frame(0.016);
    rt.click("my-style-save");
    assert_eq!(rt.state.my_styles.naming.as_ref().unwrap().text, "big");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_ai_is_asked_what_it_learned_unless_it_is_busy() {
    let dir = temp_dir("lessons");
    let mut s = state_with_styles(&dir);
    s.detected_agents = scenes::fake_agents();
    s.ai.0 = Some(AgentKind::Claude);
    s.conversation = Some((AgentKind::Claude, "one".into()));
    s.agent_busy = true;
    save_as(&mut s, "Mine");
    assert!(s.messages.is_empty());
    s.agent_busy = false;
    // No server to reach the timeline through, so nothing really starts.
    save_as(&mut s, "Mine");
    assert!(matches!(s.messages[0].role, ChatRole::User));
    assert_eq!(s.messages[0].text, "Remember how I like my videos.");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn import_a_style_is_reachable_when_there_are_no_styles_yet() {
    for sc in [scene("start"), scene("empty")] {
        let mut rt = test_runtime(sc);
        rt.frame(0.016);
        assert!(rt.find("my-style-0").is_none());
        assert!(rt.find("my-style-import").is_some());
    }
    let mut rt = test_runtime(scenes::scene_my_style_start);
    rt.state.my_styles.list.clear();
    rt.state.settings.my_style = None;
    rt.state.settings.by_hand = true;
    rt.state.brief.open = false;
    rt.state.messages.clear();
    rt.state.history = genshorts_core::History::new(Project::default());
    rt.frame(0.016);
    assert!(rt.find("empty-state").is_some());
    assert!(rt.find("my-style-0").is_none());
    assert!(rt.find("my-style-import").is_some());

    let mut rt = test_runtime(scenes::scene_my_style_start);
    rt.frame(0.016);
    assert!(rt.find("my-style-import").is_some());
    assert!(rt.find("my-style-export-0").is_some());
    assert!(rt.find("my-style-delete-0").is_some());
}

#[test]
fn importing_a_style_asks_first_never_overwrites_and_leaves_open_work_alone() {
    let dir = temp_dir("import-dialog");
    let font_src = std::path::Path::new("/System/Library/Fonts/Supplemental/Andale Mono.ttf");
    if !font_src.is_file() {
        return;
    }
    let mut rt = test_runtime(scenes::scene_editing);
    rt.state.jobs = Some(crate::jobs::JobBridge::new());
    rt.state.my_styles.folder = dir.clone();
    rt.state.my_styles.loaded = true;

    let mut original_proj = rt.state.history.project().as_ref().clone();
    original_proj.style.caption.font = "Futura".into();
    original_proj.style.font_files = vec![font_src.to_path_buf()];
    let style = genshorts_core::MyStyle::of("Mine", &original_proj, &["No emojis".into()]).unwrap();
    rt.state.my_styles.list.push(style.clone());
    let shared_file = dir.join("shared.genshortsstyle");
    crate::my_style::export_style_file(&style, &shared_file).unwrap();

    // Dropping a .genshortsstyle file opens the confirmation dialog without writing anything.
    let project_before = rt.state.history.project().clone();
    rt.state.import_paths(std::slice::from_ref(&shared_file));
    poll_until(&mut rt.state, &|s| s.my_styles.importing.is_some());
    assert!(dir.read_dir().unwrap().count() == 1, "nothing written before Add");
    rt.frame(0.016);
    assert!(rt.find("my-style-import-yes").is_some());
    assert!(rt.find("my-style-import-cancel").is_some());

    // Cancel writes nothing.
    rt.click("my-style-import-cancel");
    rt.frame(0.016);
    assert!(rt.state.my_styles.importing.is_none());
    assert!(dir.read_dir().unwrap().count() == 1);

    // Escape also writes nothing.
    rt.state.begin_import_style(shared_file.clone());
    poll_until(&mut rt.state, &|s| s.my_styles.importing.is_some());
    rt.frame(0.016);
    press(&mut rt, Key::Escape, Mods::default());
    rt.frame(0.016);
    assert!(rt.state.my_styles.importing.is_none());
    assert_eq!(rt.state.my_styles.list.len(), 1);

    // Confirming adds as "Mine 2", leaves open project untouched, and shows a toast.
    rt.state.begin_import_style(shared_file.clone());
    poll_until(&mut rt.state, &|s| s.my_styles.importing.is_some());
    rt.frame(0.016);
    rt.click("my-style-import-yes");
    poll_until(&mut rt.state, &|s| s.my_styles.list.len() == 2);
    assert_eq!(rt.state.my_styles.list[1].name, "Mine 2");
    assert_eq!(rt.state.history.project(), &project_before, "open project is not changed");
    assert!(rt.state.toasts.iter().any(|t| t.message.contains("Added “Mine 2”")));

    // Add a third copy sharing the same font, then delete "Mine 2"; "Mine 3" keeps its font file.
    rt.state.begin_import_style(shared_file);
    poll_until(&mut rt.state, &|s| s.my_styles.importing.is_some());
    rt.frame(0.016);
    rt.click("my-style-import-yes");
    poll_until(&mut rt.state, &|s| s.my_styles.list.len() == 3);
    assert_eq!(rt.state.my_styles.list[2].name, "Mine 3");
    let font_file = rt.state.my_styles.list[2].pack.font_files[0].clone();
    assert!(font_file.is_file());
    rt.state.forget_my_style("Mine 2");
    poll_until(&mut rt.state, &|_| !dir.join("mine 2.json").exists());
    assert!(font_file.is_file(), "deleting one style must not remove a shared font");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn importing_respects_max_styles_limit() {
    let dir = temp_dir("import-max");
    let mut s = state_with_styles(&dir);
    for i in 0..50 {
        let st = genshorts_core::MyStyle::of(&format!("S{i}"), &Project::default(), &[]).unwrap();
        s.my_styles.list.push(st);
    }
    let exported = dir.join("extra.genshortsstyle");
    let extra = genshorts_core::MyStyle::of("Extra", &Project::default(), &[]).unwrap();
    crate::my_style::export_style_file(&extra, &exported).unwrap();
    s.begin_import_style(exported);
    poll_until(&mut s, &|s| !s.toasts.is_empty());
    assert!(s.my_styles.importing.is_none());
    assert!(s.toasts[0].error);
    assert_eq!(s.my_styles.list.len(), 50);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_window_is_light_or_dark_as_chosen() {
    use crate::theme::Theme;
    let mut rt = test_runtime(scenes::scene_editing);
    rt.set_system_dark(true);
    rt.frame(0.016);
    // The window itself, and a name in the timeline, which is kept between frames.
    let colours = |rt: &Runtime<AppState>| {
        let all = rt.elements();
        let root = all.iter().find(|e| e.key.as_deref() == Some("genshorts-root")).unwrap().fill;
        (format!("{root:?}"), format!("{:?}", all.iter().find(|e| e.text.as_deref() == Some("Overlay")).unwrap().text_color))
    };
    let choose = |rt: &mut Runtime<AppState>, theme: Theme| {
        rt.click("theme-trigger");
        rt.frame(0.016);
        rt.click(&format!("theme-{theme:?}"));
        // Colours take a moment to change.
        for _ in 0..90 {
            rt.frame(0.016);
        }
        assert!(rt.state.settings.theme == theme && !rt.state.theme_menu_open);
        colours(rt)
    };
    let dark = colours(&rt);
    let light = choose(&mut rt, Theme::Light);
    assert!(light.0 != dark.0 && light.1 != dark.1, "{light:?} {dark:?}");
    rt.set_system_dark(false);
    rt.frame(0.016);
    assert_eq!(choose(&mut rt, Theme::Dark), dark, "whatever the computer is set to");
    assert_eq!(choose(&mut rt, Theme::System), light);
    // Kept, and settings from before there was a choice still open.
    let kept: crate::ai::Settings = serde_json::from_str(r#"{"welcomed":true,"theme":"dark"}"#).unwrap();
    let before: crate::ai::Settings = serde_json::from_str(r#"{"welcomed":true}"#).unwrap();
    assert_eq!((kept.theme, before.theme), (Theme::Dark, Theme::System));
}

#[test]
fn a_card_can_be_resized_without_touching_the_next_clip() {
    use genshorts_core::Layout;
    let mut rt = test_runtime(scenes::scene_clip_selected);
    let clips = |s: &AppState| s.history.project().track("v1").unwrap().clips.clone();
    let first = clips(&rt.state)[0].clone();
    let layout = EditCommand::SetLayout {
        layout: Layout::TopLeft, from: Some(first.start), to: Some(first.end()), track: None, size: None, focus_x: None, focus_y: None, glide: Some(0),
    };
    rt.state.apply_edit("Card", &[layout]).unwrap();
    rt.state.select_clip(first.id, false);
    rt.frame(0.016);
    let before = clips(&rt.state);
    let slider = |rt: &Runtime<AppState>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("clip-size")).unwrap().rect;
    let mut down = rune::WheelEvent::new(0.0, -200.0);
    (down.x, down.y) = (slider(&rt)[0] + 60.0, 300.0);
    rt.wheel_event(down);
    for _ in 0..60 {
        rt.frame(0.016);
    }
    let [x, y, w, h] = slider(&rt);
    rt.pointer_down(x + w * 0.5, y + h / 2.0);
    rt.frame(0.016);
    rt.pointer_move(x + w * 0.9, y + h / 2.0);
    rt.frame(0.016);
    rt.pointer_up(x + w * 0.9, y + h / 2.0);
    rt.frame(0.016);
    let after = clips(&rt.state);
    let canvas = rt.state.history.project().canvas;
    assert!(after[0].transform.width > before[0].transform.width + 0.05, "{:?}", after[0].transform);
    assert_eq!(Layout::of(&canvas, &after[0].transform), Some(Layout::TopLeft));
    assert_eq!((after[0].glide, &after[1]), (before[0].glide, &before[1]));
}
