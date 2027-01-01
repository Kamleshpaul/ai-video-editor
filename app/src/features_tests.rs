//! Tests for bringing back a cut (UI & agent), new version notices, box selection, and pausing
//! AI edits while the person drags, trims, slides, or edits a project field.

use crate::jobs::ToolRequest;
use crate::state::{AppState, TimelineDrag};
use crate::tests::{centre, click, drag_pointer, rect_of, test_runtime, working_state};
use crate::updates::UpdateNotice;
use crate::views::timeline::compute_box_selected_clips;
use genshorts_agent::ToolReply;
use genshorts_core::{
    Asset, AssetKind, EditCommand, Fit, Project, TrackKind, Transcript, Word, removed_cuts,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

fn sample_state() -> AppState {
    let mut s = working_state();
    let asset = Asset {
        id: "m1".into(),
        path: PathBuf::from("/tmp/talk.mp4"),
        name: "talk.mp4".into(),
        kind: AssetKind::Video,
        duration: 10.0,
        width: 1080,
        height: 1920,
        fps: 30.0,
        has_audio: true,
        transcript: Some(Transcript {
            locale: "en-US".into(),
            words: vec![
                Word { text: "Hello".into(), start: 0.2, end: 0.7 },
                Word { text: "um".into(), start: 1.2, end: 1.6 },
                Word { text: "everyone".into(), start: 2.1, end: 2.7 },
                Word { text: "welcome".into(), start: 3.2, end: 3.8 },
            ],
        }),
        credit: None,
    };
    s.apply_edit(
        "Setup",
        &[
            EditCommand::AddAsset { asset },
            EditCommand::AddClip {
                asset: "m1".into(),
                track: Some("v1".into()),
                at: Some(0),
                source_in: 0.0,
                source_out: Some(10.0),
                fit: Some(Fit::Fill),
            },
            EditCommand::AddText {
                text: "Title".into(),
                at: 120,
                duration: 60,
                track: Some("t1".into()),
                style: None,
            },
        ],
    )
    .unwrap();
    s
}

fn tool_req(name: &str, args: serde_json::Value) -> (ToolRequest, Receiver<ToolReply>) {
    let (tx, rx) = channel();
    (
        ToolRequest {
            name: name.to_string(),
            arguments: args,
            reply_tx: tx,
        },
        rx,
    )
}

fn reply_text(reply: &ToolReply) -> &str {
    match reply.content.first() {
        Some(genshorts_agent::ToolContent::Text(t)) => t.as_str(),
        _ => "",
    }
}

#[test]
fn get_project_lists_cuts_compactly_and_restore_cut_works_through_agent() {
    let mut s = sample_state();
    s.agent_busy = true;
    s.apply_edit("Cut", &[EditCommand::CutRange { start: 30, end: 90 }]).unwrap();

    let (req, rx) = tool_req("get_project", json!({}));
    s.receive_tool_call(req);
    let reply = rx.recv().unwrap();
    assert!(!reply.is_error);
    let text = match &reply.content[0] {
        genshorts_agent::ToolContent::Text(t) => t,
        _ => panic!("expected text reply"),
    };
    let val: serde_json::Value = serde_json::from_str(text).unwrap();
    let cuts = val["cuts"].as_array().expect("expected cuts array in get_project");
    assert_eq!(cuts.len(), 1);
    let left = cuts[0]["left"].as_str().unwrap().to_string();
    let right = cuts[0]["right"].as_str().unwrap().to_string();
    assert_eq!(cuts[0]["words"], json!("um everyone"));

    let (req, rx) = tool_req(
        "edit_timeline",
        json!({
            "label": "Bring back cut",
            "edits": [{ "op": "restore_cut", "left_clip": left, "right_clip": right }]
        }),
    );
    s.receive_tool_call(req);
    let reply = rx.recv().unwrap();
    assert!(!reply.is_error, "restore_cut failed: {}", reply_text(&reply));
    assert!(removed_cuts(s.history.project()).is_empty());
    assert_eq!(s.history.project().duration(), 300);

    // No cuts field when there are no cuts.
    let (req, rx) = tool_req("get_project", json!({}));
    s.receive_tool_call(req);
    let reply = rx.recv().unwrap();
    let text = match &reply.content[0] {
        genshorts_agent::ToolContent::Text(t) => t,
        _ => panic!("expected text reply"),
    };
    let val: serde_json::Value = serde_json::from_str(text).unwrap();
    assert!(val.get("cuts").is_none());
}

#[test]
fn update_notice_respects_export_busy_dismiss_and_setting() {
    let mut s = working_state();
    s.update_notice = Some(UpdateNotice {
        version: "0.5.0".into(),
        url: "https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0".into(),
    });
    assert!(s.should_show_update_notice());

    s.agent_busy = true;
    assert!(!s.should_show_update_notice());
    s.agent_busy = false;
    assert!(s.should_show_update_notice());

    s.export.open = true;
    assert!(!s.should_show_update_notice());
    s.export.open = false;
    assert!(s.should_show_update_notice());

    s.dismiss_update_notice();
    assert!(!s.should_show_update_notice());
    assert_eq!(s.settings.dismissed_update.as_deref(), Some("0.5.0"));

    // Turning off the setting hides any notice and disables checks.
    s.update_notice = Some(UpdateNotice {
        version: "0.6.0".into(),
        url: "https://github.com/Kamleshpaul/genshorts/releases/tag/v0.6.0".into(),
    });
    s.set_check_updates(false);
    assert!(!s.settings.check_updates);
    assert!(s.update_notice.is_none());
    assert!(!s.should_show_update_notice());
}

#[test]
fn box_selection_respects_zoom_and_handles_hundreds_of_clips() {
    let mut p = Project::default();
    let asset = Asset {
        id: "m1".into(),
        path: PathBuf::from("/tmp/a.mp4"),
        name: "a.mp4".into(),
        kind: AssetKind::Video,
        duration: 1000.0,
        width: 1080,
        height: 1920,
        fps: 30.0,
        has_audio: false,
        transcript: None,
        credit: None,
    };
    p.assets.push(asset);
    let mut h = genshorts_core::History::new(p);
    let mut edits = Vec::new();
    for i in 0..300 {
        edits.push(EditCommand::AddClip {
            asset: "m1".into(),
            track: Some("v1".into()),
            at: Some(i * 30),
            source_in: 0.0,
            source_out: Some(1.0),
            fit: None,
        });
    }
    h.apply("Many clips", &edits).unwrap();

    // At 1.0 px/frame, each 30-frame clip is 30 px wide.
    // Drag box across y=24..56 (v1 lane) and x=65..145 -> clips at 60..90, 90..120, 120..150.
    let hit = compute_box_selected_clips(h.project(), 0.0, 1.0, [65.0, 24.0], [145.0, 56.0]);
    assert_eq!(hit.len(), 3);
    let v1 = h.project().track("v1").unwrap();
    assert_eq!(hit, vec![v1.clips[2].id.clone(), v1.clips[3].id.clone(), v1.clips[4].id.clone()]);

    // Zoomed in 2x (2.0 px/frame), the same pixel box touches only clips at 30..60 and 60..90.
    let hit_zoom = compute_box_selected_clips(h.project(), 0.0, 2.0, [65.0, 24.0], [145.0, 56.0]);
    assert_eq!(hit_zoom, vec![v1.clips[1].id.clone(), v1.clips[2].id.clone()]);
}

#[test]
fn ai_edits_wait_while_dragging_and_apply_in_order_after_settle() {
    let mut s = sample_state();
    s.agent_busy = true;
    let v1_clip = s.history.project().track("v1").unwrap().clips[0].id.clone();
    s.timeline_drag = TimelineDrag::MoveClip {
        clip_id: v1_clip,
        origin_start: 0,
        origin_track: "v1".into(),
        kind: TrackKind::Video,
        duration: 300,
        label: "talk".into(),
        grab_offset_px: 0.0,
        placement: None,
        preview_pos: None,
    };

    // Reading tools answer right away even while dragging.
    let (read_req, read_rx) = tool_req("get_project", json!({}));
    s.receive_tool_call(read_req);
    assert!(read_rx.try_recv().is_ok());

    // Two mutating edits wait in order.
    s.now_secs = 10.0;
    let (r1, rx1) = tool_req("edit_timeline", json!({ "label": "Rename 1", "edits": [{ "op": "rename", "name": "First" }] }));
    let (r2, rx2) = tool_req("edit_timeline", json!({ "label": "Rename 2", "edits": [{ "op": "rename", "name": "Second" }] }));
    s.receive_tool_call(r1);
    s.receive_tool_call(r2);
    assert!(rx1.try_recv().is_err());
    assert!(rx2.try_recv().is_err());

    // Let go: not flushed yet at +0.10 s, flushed in order at +0.26 s.
    s.timeline_drag = TimelineDrag::None;
    s.tick_waiting_edits(10.1);
    assert!(rx1.try_recv().is_err());
    s.tick_waiting_edits(10.4);
    assert!(!rx1.recv().unwrap().is_error);
    assert!(!rx2.recv().unwrap().is_error);
    assert_eq!(s.history.project().name, "Second");
}

#[test]
fn ai_edit_timeout_applies_unrelated_and_rejects_conflicting() {
    let mut s = sample_state();
    s.agent_busy = true;
    let v1_clip = s.history.project().track("v1").unwrap().clips[0].id.clone();
    s.holding_slider = Some(v1_clip.clone());

    s.now_secs = 0.0;
    let (ok_req, ok_rx) = tool_req("edit_timeline", json!({ "label": "Rename", "edits": [{ "op": "rename", "name": "Allowed" }] }));
    let (bad_req, bad_rx) = tool_req(
        "edit_timeline",
        json!({ "label": "Volume", "edits": [{ "op": "update_clip", "clip": v1_clip, "volume": 0.5 }] }),
    );
    s.receive_tool_call(ok_req);
    s.receive_tool_call(bad_req);

    s.tick_waiting_edits(19.0);
    assert!(ok_rx.try_recv().is_err());
    assert!(bad_rx.try_recv().is_err());

    // At 20 s: unrelated edit applies, conflicting edit returns a clear error.
    s.tick_waiting_edits(20.1);
    assert!(!ok_rx.recv().unwrap().is_error);
    assert_eq!(s.history.project().name, "Allowed");
    let err = bad_rx.recv().unwrap();
    assert!(err.is_error);
    assert!(reply_text(&err).contains("try again"));
}

#[test]
fn stopping_ai_or_releasing_hold_or_deleting_clip_unblocks_queue() {
    // 1. Stopping the AI drops waiting edits with an error reply.
    let mut s = sample_state();
    s.agent_busy = true;
    s.holding_slider = Some(String::new());
    let (req, rx) = tool_req("edit_timeline", json!({ "label": "Rename", "edits": [{ "op": "rename", "name": "X" }] }));
    s.receive_tool_call(req);
    assert!(rx.try_recv().is_err());
    s.stop_agent();
    assert!(rx.recv().unwrap().is_error);
    assert!(s.waiting_edits.is_empty());

    // 2. Deleting the held clip clears the hold via sanitize_holds.
    let mut s = sample_state();
    s.agent_busy = true;
    let t1_clip = s.history.project().track("t1").unwrap().clips[0].id.clone();
    s.holding_slider = Some(t1_clip.clone());
    s.apply_edit("Delete", &[EditCommand::DeleteClips { clips: vec![t1_clip], ripple: false }]).unwrap();
    assert!(!s.is_editing_held());

    // 3. Losing the window lets go of a slider, but not of a name being typed.
    s.holding_slider = Some(String::new());
    s.renaming_project = true;
    s.release_holds();
    assert!(!s.is_editing_held());
    assert!(s.renaming_project);
}

#[test]
fn only_typing_holds_the_ai_back_not_a_cursor_left_in_a_field() {
    let mut s = sample_state();
    s.agent_busy = true;
    let rename = |name: &str| tool_req("edit_timeline", json!({ "label": "Rename", "edits": [{ "op": "rename", "name": name }] }));
    s.editing_project_field = true;
    s.now_secs = 100.0;
    let (req, rx) = rename("Right away");
    s.receive_tool_call(req);
    assert!(!rx.try_recv().unwrap().is_error);

    // A key, as `handle_key_capture` notes it.
    s.typing_heard = true;
    let (req, rx) = rename("After typing");
    s.receive_tool_call(req);
    s.poll(100.1);
    assert!(rx.try_recv().is_err());
    assert!(s.next_waiting_edit_wake().unwrap() < 103.0, "it must wake up when typing pauses");
    s.poll(102.2);
    s.poll(102.5);
    assert!(!rx.try_recv().unwrap().is_error);
    assert_eq!(s.history.project().name, "After typing");
}

fn cut_runtime() -> rune::Runtime<AppState> {
    let mut rt = test_runtime(crate::scenes::populate_rich_project);
    rt.update(|s, _| {
        s.apply_edit("Cut", &[EditCommand::CutRange { start: 30, end: 72 }]).unwrap();
        s.zoom_ppf = 2.6;
    });
    rt.frame(0.016);
    rt.frame(0.016);
    rt
}

#[test]
fn a_cut_is_brought_back_with_two_presses() {
    let mut rt = cut_runtime();
    // The music is longer than the picture, and stays where it is.
    let end = |rt: &rune::Runtime<AppState>| rt.state.history.project().track("v1").unwrap().clips.last().unwrap().end();
    let length = end(&rt);
    let cut = removed_cuts(rt.state.history.project()).remove(0);
    let mark = centre(rect_of(&rt, &format!("cut-bringback-{}", cut.right_clip)));
    click(&mut rt, mark);
    assert!(rt.state.cut_popover.is_some());
    assert!(rt.state.context_menu.is_none());
    let button = centre(rect_of(&rt, "cut-popover-restore"));
    click(&mut rt, button);
    assert!(rt.state.cut_popover.is_none());
    assert_eq!(end(&rt), length + 42);
    rt.update(|s, _| {
        s.undo();
    });
    assert_eq!(end(&rt), length);
}

#[test]
fn a_box_drawn_with_the_pointer_selects_and_a_press_does_not() {
    let mut rt = test_runtime(crate::scenes::populate_rich_project);
    rt.update(|s, _| s.selected_clips.clear());
    rt.frame(0.016);
    rt.frame(0.016);
    let project = rt.state.history.project().clone();
    let overlay = project.track("v2").unwrap().clips[0].id.clone();
    let clip = rect_of(&rt, &format!("clip-{overlay}"));
    // Empty overlay lane, just left of the clip.
    let empty = (clip[0] - 30.0, clip[1] + clip[3] / 2.0);
    click(&mut rt, empty);
    assert!(rt.state.selected_clips.is_empty());

    rt.update(|s, _| s.selected_word_range = Some(("a1".into(), 0, 1)));
    drag_pointer(&mut rt, empty, (clip[0] + 20.0, empty.1 + 4.0), 5);
    assert_eq!(rt.state.selected_clips, std::slice::from_ref(&overlay));
    assert!(rt.state.selected_word_range.is_none(), "Delete must be for the clips");
    rt.pointer_up(clip[0] + 20.0, empty.1 + 4.0);
    rt.frame(0.016);
    assert!(rt.state.box_select.is_none());
    assert_eq!(rt.state.selected_clips, [overlay]);
    assert_eq!(rt.state.history.project().tracks, project.tracks);
}

#[test]
fn escape_calls_a_trim_off_and_frees_the_ai() {
    let mut rt = test_runtime(crate::scenes::populate_rich_project);
    rt.frame(0.016);
    let before = rt.state.history.project().clone();
    let id = before.track("v2").unwrap().clips[0].id.clone();
    rt.update(|s, _| s.select_clip(id.clone(), false));
    rt.frame(0.016);
    rt.frame(0.016);
    let handle = centre(rect_of(&rt, &format!("trim-l-{id}")));
    drag_pointer(&mut rt, handle, (handle.0 + 24.0, handle.1), 4);
    assert!(rt.state.is_dragging());
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(0.016);
    assert!(!rt.state.is_dragging());
    rt.pointer_up(handle.0 + 24.0, handle.1);
    rt.frame(0.016);
    assert!(!rt.state.is_dragging());
    assert_eq!(rt.state.history.project().tracks, before.tracks);
}
