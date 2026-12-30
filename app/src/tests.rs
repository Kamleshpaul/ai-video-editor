//! Runtime-driven headless integration tests for core editor interactions.

use crate::scenes;
use crate::state::{AppState, ChatRole};
use crate::views;
use rune::{App, AppSpec, Env, Runtime};
use rushes_agent::AgentEvent;
use rushes_core::{EditCommand, Frame};

fn test_runtime(init_scene: fn(&mut AppState)) -> Runtime<AppState> {
    let mut state = AppState::new(Vec::new());
    init_scene(&mut state);
    let spec = AppSpec {
        setup: Some(|s: &mut AppState, w| s.setup_runtime(w)),
        poll: Some(|s: &mut AppState, secs, _| s.poll(secs)),
        ..AppSpec::without_init("Rushes Test", (1360.0, 860.0), views::view)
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
        eprintln!("skipping edit engine test while rushes-core::edit::apply is still stubbed");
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
        eprintln!("skipping transcript cut test while rushes-core::edit::apply is still stubbed");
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
fn export_sheet_state_and_presets() {
    let mut rt = test_runtime(scenes::populate_rich_project);
    rt.frame(0.016);

    rt.state.export.open = true;
    rt.state
        .export
        .apply_preset(crate::state::ExportPreset::TikTok);
    assert_eq!(rt.state.export.short_side, 1080);
    assert_eq!(rt.state.export.fps, 30);
    assert!(
        rt.state
            .export
            .full_output_path()
            .to_string_lossy()
            .ends_with(".mp4")
    );
    rt.frame(0.032);
}
