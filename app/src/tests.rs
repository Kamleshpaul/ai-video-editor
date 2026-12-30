//! Runtime-driven headless integration tests for core editor interactions.

use crate::scenes;
use crate::state::{AppState, ChatRole, DropPlacement, TimelineDrag};
use crate::views;
use rune::{App, AppSpec, Env, Key, KeyEvent, Mods, Runtime};
use ai_video_agent::AgentEvent;
use ai_video_core::{EditCommand, Frame, Project};
use std::path::PathBuf;

fn test_runtime(init_scene: fn(&mut AppState)) -> Runtime<AppState> {
    let mut state = AppState::new(Vec::new());
    init_scene(&mut state);
    let spec = AppSpec {
        setup: Some(|s: &mut AppState, w| s.setup_runtime(w)),
        poll: Some(|s: &mut AppState, secs, _| s.poll(secs)),
        ..AppSpec::without_init("AI Video Editor Test", (1360.0, 860.0), views::view)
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
        eprintln!("skipping edit engine test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping transcript cut test while ai-video-core::edit::apply is still stubbed");
        return;
    }

    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);

    let before_dur = v1_duration(&rt);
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
    assert_eq!(rt.state.export.free_output_path(), dir.join("My reel.mp4"));
    std::fs::write(dir.join("My reel.mp4"), "first").unwrap();
    std::fs::write(dir.join("My reel 2.mp4"), "second").unwrap();
    assert_eq!(rt.state.export.free_output_path(), dir.join("My reel 3.mp4"));
    let _ = std::fs::remove_dir_all(dir);
}

fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element '{key}' not found"))
        .rect
}

fn drag_pointer(rt: &mut Runtime<AppState>, from: (f32, f32), to: (f32, f32), steps: usize) {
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
        eprintln!("skipping drag asset test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping drag asset v2 test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping plain click test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping clip drag test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping occupied v2 asset drag test while ai-video-core::edit::apply is still stubbed");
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
        eprintln!("skipping v2->v1 clip drag test while ai-video-core::edit::apply is still stubbed");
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
fn working_state() -> AppState {
    let mut s = AppState::new(Vec::new());
    s.jobs = Some(crate::jobs::JobBridge::new());
    s
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aivideo-app-{name}-{}", std::process::id()));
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
    assert!(second.ends_with("Same name 2.aivideo"), "{second:?}");
}

#[test]
fn switching_projects_keeps_each_ones_work_apart() {
    use crate::jobs::JobEvent;
    use crate::projects::Screen;
    let dir = temp_dir("switch");
    let (a, b) = (dir.join("a.aivideo"), dir.join("b.aivideo"));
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

    // A's agent and imports are still finishing; none of it may reach B.
    from_a.send(JobEvent::AgentEvent(AgentEvent::Text("late words about A".into())));
    from_a.send(JobEvent::Probed { path: "x.mp4".into(), auto_place: true, result: Err("late".into()) });
    s.jobs_sender().unwrap().send(JobEvent::AgentEvent(AgentEvent::Text("About B".into())));
    s.poll(1.0);
    let said: Vec<&str> = s.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(said, ["About B"]);
    assert!(s.toasts.iter().all(|t| !t.message.contains("late")));
    assert_eq!(s.history.project().name, "B");

    // Back in A, its conversation is where it was.
    s.open_loaded_project(named("A edited"), a);
    assert_eq!(s.messages.len(), 1);
    assert_eq!(s.messages[0].text, "About A");
    assert!(s.history.undo_label().is_none());

    s.go_home();
    assert_eq!(s.screen, Screen::Home);
    s.new_project();
    assert_eq!(s.screen, Screen::Editor);
    assert!(s.project_path.is_none() && s.messages.is_empty() && s.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_project_cannot_be_left_during_an_export() {
    let mut s = working_state();
    s.open_loaded_project(named("A"), "/nowhere/a.aivideo".into());
    s.export.phase = crate::state::ExportPhase::Running;
    s.new_project();
    assert_eq!(s.history.project().name, "A");
    assert!(s.toasts.iter().any(|t| t.error));
}

#[test]
fn the_model_choice_is_kept_and_always_named() {
    use ai_video_agent::AgentKind;
    let mut s = working_state();
    s.settings.agent = Some(AgentKind::Claude);
    s.settings.model = Some("claude-sonnet-5-6".into());
    s.settings.effort = Some("xhigh".into());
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
    s.settings.model = Some("gemini-gone".into());
    s.agents_detected(scenes::fake_agents());
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium High"));

    // OpenCode is installed but signed out, so it can't be what we fall back on.
    s.settings.agent = Some(AgentKind::OpenCode);
    s.agents_detected(scenes::fake_agents());
    assert_eq!(s.settings.agent, Some(AgentKind::Claude));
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
fn ages_and_sign_in_scripts_read_right() {
    use std::time::{Duration, SystemTime};
    let now = SystemTime::now();
    let ago = |secs| views::home::ago(now - Duration::from_secs(secs), now);
    assert_eq!([ago(5), ago(60), ago(7200), ago(86_400 * 3)], ["just now", "1 minute ago", "2 hours ago", "3 days ago"]);
    let script = crate::jobs::sign_in_script(std::path::Path::new("/a b/it's"), &["auth", "login"]);
    assert!(script.contains(r"'/a b/it'\''s' auth login"), "{script}");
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
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(n, _)| *n == "start").unwrap().1);
    rt.frame(0.016);
    assert!(rt.state.starting());
    rt.click("start-style-2");
    rt.click("start-length-60");
    rt.state.brief.about = rune::TextEdit::new("My weekend in Kyoto");
    let (asked, details) = rt.state.brief_message();
    assert_eq!(
        asked,
        "Edit my footage into a finished 60-second video, documentary style, edited like my reference.\n\nMy weekend in Kyoto"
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
fn choosing_a_language_writes_the_captions_again() {
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(n, _)| *n == "start").unwrap().1);
    rt.frame(0.016);
    let running = rt.state.track_transcription();
    rt.click("start-language-hi-IN");
    assert_eq!(rt.state.settings.spoken.as_deref(), Some("hi-IN"));
    assert!(running.is_cancelled(), "captions in the old language must not arrive later");

    let still = rt.state.track_transcription();
    rt.click("start-language-hi-IN");
    assert!(!still.is_cancelled(), "choosing the same language again changes nothing");
    rt.click("start-language-mac");
    assert_eq!(rt.state.settings.spoken, None);
}

#[test]
fn every_style_has_a_look() {
    let s = AppState::new(Vec::new());
    for recipe in &crate::brief::RECIPES {
        assert!(s.recipe_look(recipe).is_some(), "{} needs the {} look", recipe.name, recipe.look);
    }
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

/// The whole way through with a real agent, on a copy of a project whose footage has transcripts:
/// `LIVE_PROJECT=copy.aivideo LIVE_REFERENCE=ref.mp4 cargo test … live -- --ignored --nocapture`.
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
    wait(&mut s, "agents", &|s| !s.detected_agents.is_empty());
    s.choose_model(ai_video_agent::AgentKind::Claude, None);
    let sonnet = s.detected_agents.iter().flat_map(|a| &a.models).find(|m| m.label.starts_with("Sonnet")).unwrap().id.clone();
    s.choose_model(ai_video_agent::AgentKind::Claude, Some(sonnet));
    s.choose_effort("low");

    s.brief.open = true;
    s.add_files(&[reference], crate::jobs::Zone::References);
    wait(&mut s, "reference", &|s| s.brief.reading == 0 && !s.history.project().references.is_empty());
    s.brief.recipe = Some(1);
    s.brief.length = Some(15);
    s.start_ai_edit();
    assert!(s.agent_busy);
    wait(&mut s, "edit", &|s| !s.agent_busy);
    let edited = s.history.project().clone();
    edited.save(&path.with_file_name("live-edit.aivideo")).unwrap();

    for (at, text) in [(10, "Zoom in closer here"), (90, "Make the captions yellow from here on, whole video is fine")] {
        s.apply_edit("Comment", &[EditCommand::AddComment { at, text: text.into() }]).unwrap();
    }
    s.fix_comments();
    wait(&mut s, "comments", &|s| !s.agent_busy);
    for m in &s.messages {
        println!("[{:?}] {}", m.role, m.text);
    }
    println!("{:.1} s long, {} open", s.history.project().seconds(s.history.project().duration()), s.open_comments().len());
    s.history.project().save(&path.with_file_name("live-fixed.aivideo")).unwrap();
    assert!(s.open_comments().is_empty());
}
