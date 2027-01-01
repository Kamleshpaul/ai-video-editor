use crate::cover;
use crate::scenes;
use crate::state::{AppState, ChatRole};
use crate::tests::{poll_until, test_runtime, working_state};
use genshorts_agent::AgentEvent;
use genshorts_core::{
    Asset, AssetKind, Canvas, Clip, ClipContent, FindingKind, Fit, Motion, Project, Rgba,
    Transform, check_project,
};
use std::path::PathBuf;
use std::sync::mpsc::channel;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "genshorts-cover-check-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn cover_name_and_dimensions() {
    assert_eq!(cover::suggested_name("Morning Coffee"), "Morning Coffee cover.png");
    assert_eq!(cover::suggested_name("  / : *  "), "reel cover.png");

    let upright = Project {
        canvas: Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK },
        ..Project::default()
    };
    assert_eq!(cover::output_max_side(&upright, 1080), 1920);
    assert_eq!(cover::output_max_side(&upright, 720), 1280);
    assert_eq!(cover::output_max_side(&upright, 2160), 3840);

    let wide = Project {
        canvas: Canvas { width: 1920, height: 1080, fps: 30, background: Rgba::BLACK },
        ..Project::default()
    };
    assert_eq!(cover::output_max_side(&wide, 1080), 1920);
}

#[test]
fn save_cover_writes_png_in_background_and_toasts_with_show() {
    let dir = temp_dir("save");
    let out = dir.join("my cover.png");
    let still = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples/still.png");
    let info = genshorts_media::probe(&still).unwrap();

    let mut project = Project {
        canvas: Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK },
        assets: vec![Asset {
            id: "img1".into(),
            path: still,
            name: "still".into(),
            kind: AssetKind::Image,
            duration: 0.0,
            width: info.width,
            height: info.height,
            fps: 0.0,
            has_audio: false,
            transcript: None,
            credit: None,
        }],
        ..Project::default()
    };
    project.tracks[0].clips.push(Clip {
        id: "c1".into(),
        start: 0,
        duration: 90,
        content: ClipContent::Media { asset: "img1".into(), source_in: 0.0, speed: 1.0, fit: Fit::Fill },
        transform: Transform::default(),
        volume: 0.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::None,
        color: Default::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    });

    let mut s = working_state();
    s.history = genshorts_core::History::new(project);
    s.export.short_side = 720;
    s.save_cover(out.clone());
    poll_until(&mut s, &|st| !st.toasts.is_empty());

    assert!(out.exists(), "cover PNG should be written");
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"), "expected PNG header");
    let probed = genshorts_media::probe(&out).unwrap();
    assert_eq!((probed.width, probed.height), (720, 1280));
    assert_eq!(s.toasts[0].show_path.as_deref(), Some(out.as_path()));
    assert!(!s.toasts[0].error, "{}", s.toasts[0].message);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rich_sample_scene_has_no_check_findings() {
    let mut s = AppState::new(Vec::new());
    scenes::populate_rich_project(&mut s);
    let findings = check_project(s.history.project());
    assert!(findings.is_empty(), "expected clean sample project, got {findings:?}");
}

#[test]
fn export_window_shows_findings_and_jumps_on_press_and_hides_when_clean() {
    // Clean export window: no checks box, has Save a cover button.
    let mut clean = test_runtime(|s| {
        scenes::populate_rich_project(s);
        s.open_export();
    });
    clean.frame(0.016);
    let a11y = clean.accessibility_json().to_string();
    assert!(a11y.contains("Save a cover"));
    assert!(!a11y.contains("export-checks"));
    assert!(clean.state.export.checks.is_empty());

    // Findings export window: shows at most 3 rows and "and 2 more", never blocks Export.
    let mut flagged = test_runtime(|s| {
        if let Some((_, init)) = scenes::SCENES.iter().find(|(n, _)| *n == "export-checks") {
            init(s);
        }
    });
    flagged.frame(0.016);
    assert!(flagged.state.export.checks.len() >= 4, "{:?}", flagged.state.export.checks);
    let a11y = flagged.accessibility_json().to_string();
    assert!(a11y.contains("and "));
    assert!(a11y.contains("more"));
    assert!(a11y.contains("Export"));

    // Pressing the first finding closes export dialog and jumps playhead.
    let expected_frame = flagged
        .state
        .history
        .project()
        .frames(flagged.state.export.checks[0].time);
    flagged.click("export-check-0");
    flagged.frame(0.016);
    assert!(!flagged.state.export.open);
    assert_eq!(flagged.state.playhead, expected_frame);
}

#[test]
fn preview_transport_has_cover_camera_button() {
    let mut rt = test_runtime(scenes::scene_editing);
    rt.frame(0.016);
    let a11y = rt.accessibility_json().to_string();
    assert!(a11y.contains("Save this frame as a picture"));
}

#[test]
fn chat_shows_plain_labels_for_check_and_watch() {
    let mut s = working_state();
    s.handle_agent_event(AgentEvent::ToolStarted {
        id: "t1".into(),
        name: "check_video".into(),
        arguments: "{}".into(),
    });
    s.handle_agent_event(AgentEvent::ToolStarted {
        id: "t2".into(),
        name: "watch_video".into(),
        arguments: "{}".into(),
    });
    let labels: Vec<&str> = s
        .messages
        .iter()
        .filter_map(|m| match &m.role {
            ChatRole::Tool { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["Checking the video", "Watching the video"]);
}

#[test]
fn tool_check_video_and_watch_video_reply_with_json_and_sheets() {
    let still = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples/still.png");
    let info = genshorts_media::probe(&still).unwrap();
    let mut p = Project {
        canvas: Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK },
        assets: vec![Asset {
            id: "img1".into(),
            path: still,
            name: "still".into(),
            kind: AssetKind::Image,
            duration: 0.0,
            width: info.width,
            height: info.height,
            fps: 0.0,
            has_audio: false,
            transcript: None,
            credit: None,
        }],
        ..Project::default()
    };
    p.tracks[0].clips.push(Clip {
        id: "c1".into(),
        start: 0,
        duration: 60,
        content: ClipContent::Media { asset: "img1".into(), source_in: 0.0, speed: 1.0, fit: Fit::Fill },
        transform: Transform::default(),
        volume: 0.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::None,
        color: Default::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    });

    let mut s = working_state();
    s.history = genshorts_core::History::new(p);

    let (tx, rx) = channel();
    crate::toolhost::handle_tool_call(
        &mut s,
        crate::jobs::ToolRequest {
            name: "check_video".into(),
            arguments: serde_json::json!({}),
            reply_tx: tx,
        },
    );
    let reply = rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap();
    assert!(!reply.is_error);
    let text = match &reply.content[0] {
        genshorts_agent::ToolContent::Text(t) => t,
        _ => panic!("expected json text"),
    };
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    let findings: Vec<genshorts_core::Finding> = serde_json::from_value(parsed["findings"].clone()).unwrap();
    assert!(findings.iter().any(|f| f.kind == FindingKind::NoSound));

    let (tx2, rx2) = channel();
    crate::toolhost::handle_tool_call(
        &mut s,
        crate::jobs::ToolRequest {
            name: "watch_video".into(),
            arguments: serde_json::json!({}),
            reply_tx: tx2,
        },
    );
    let watch_reply = rx2.recv_timeout(std::time::Duration::from_secs(15)).unwrap();
    assert!(!watch_reply.is_error);
    assert!(watch_reply.content.iter().any(|c| matches!(c, genshorts_agent::ToolContent::Image { .. })));
}
