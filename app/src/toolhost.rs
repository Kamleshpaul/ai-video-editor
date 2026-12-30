//! Implementation of `ai_video_agent::ToolHost`.
//!
//! Server threads send each call to the UI thread via `JobSender` and block on a one-shot reply
//! channel. Fast/mutating tools run on the UI thread against `History`; heavy tools (`view_frame`,
//! `view_asset`, `view_reference`, `transcribe`) capture an `Arc<Project>` snapshot and run off
//! the UI thread with `catch_unwind`.

use crate::jobs::{JobEvent, JobSender, ToolRequest, panic_message};
use crate::state::AppState;
use ai_video_agent::{ToolContent, ToolHost, ToolReply};
use ai_video_core::{AssetKind, EditCommand, StylePack, captions};
use ai_video_media::CancelToken;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

pub struct AiVideoToolHost {
    sender: JobSender,
}

impl AiVideoToolHost {
    pub fn new(sender: JobSender) -> Self {
        Self { sender }
    }
}

impl ToolHost for AiVideoToolHost {
    fn call(&self, name: &str, arguments: Value) -> ToolReply {
        let (reply_tx, reply_rx): (Sender<ToolReply>, Receiver<ToolReply>) = channel();
        self.sender.send(JobEvent::ToolCall(ToolRequest {
            name: name.to_string(),
            arguments,
            reply_tx,
        }));
        match reply_rx.recv() {
            Ok(reply) => reply,
            Err(_) => ToolReply::error("AI Video Editor closed before handling this tool call."),
        }
    }
}

/// Dispatches a tool call on the UI thread. Heavy tools spawn a background thread holding an
/// `Arc<Project>` snapshot and reply directly on `req.reply_tx`.
pub fn handle_tool_call(state: &mut AppState, req: ToolRequest) {
    let reply_tx = req.reply_tx;
    let name = req.name.as_str();
    let args = req.arguments;

    match name {
        "get_project" => {
            let reply = tool_get_project(state);
            let _ = reply_tx.send(reply);
        }
        "get_transcript" => {
            let reply = tool_get_transcript(state, &args);
            let _ = reply_tx.send(reply);
        }
        "edit_timeline" => {
            let reply = tool_edit_timeline(state, &args);
            let _ = reply_tx.send(reply);
        }
        "set_style" => {
            let reply = tool_set_style(state, &args);
            let _ = reply_tx.send(reply);
        }
        "list_styles" => {
            let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let packs = StylePack::presets();
                let summary: Vec<Value> = packs
                    .iter()
                    .map(|p| {
                        json!({
                            "name": p.name,
                            "caption_font": p.caption.font,
                            "title_font": p.title.font,
                            "accent": p.accent.hex(),
                            "transition": p.transition,
                        })
                    })
                    .collect();
                ToolReply::text(serde_json::to_string_pretty(&summary).unwrap_or_default())
            }))
            .unwrap_or_else(|e| ToolReply::error(format!("list_styles failed: {}", panic_message(e))));
            let _ = reply_tx.send(reply);
        }
        "apply_style" => {
            let reply = tool_apply_style(state, &args);
            let _ = reply_tx.send(reply);
        }
        "list_fonts" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let snapshot = state.fonts.clone();
            thread::spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let list = if snapshot.is_empty() {
                        ai_video_media::families()
                    } else {
                        snapshot
                    };
                    let filtered: Vec<Value> = list
                        .into_iter()
                        .filter(|f| query.is_empty() || f.family.to_lowercase().contains(&query))
                        .take(120)
                        .map(|f| json!({ "family": f.family, "weights": f.weights }))
                        .collect();
                    ToolReply::text(serde_json::to_string_pretty(&filtered).unwrap_or_default())
                }))
                .unwrap_or_else(|e| ToolReply::error(format!("list_fonts failed: {}", panic_message(e))));
                let _ = reply_tx.send(res);
            });
        }
        "view_frame" => {
            let project = Arc::clone(state.history.project());
            let times = parse_times(&args, 6);
            thread::spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if times.is_empty() {
                        return ToolReply::error("Provide at_seconds: [1.0, ...]");
                    }
                    let mut content = Vec::new();
                    for t in times {
                        let f = project.frames(t);
                        match ai_video_media::render_png(&project, f, 720) {
                            Ok(bytes) => {
                                content.push(ToolContent::Text(format!("Frame at {t:.2}s (f{f})")));
                                content.push(ToolContent::Image {
                                    mime: "image/png",
                                    data: bytes,
                                });
                            }
                            Err(e) => {
                                return ToolReply::error(format!("view_frame at {t:.2}s failed: {e}"));
                            }
                        }
                    }
                    ToolReply {
                        content,
                        is_error: false,
                    }
                }))
                .unwrap_or_else(|e| ToolReply::error(format!("view_frame failed: {}", panic_message(e))));
                let _ = reply_tx.send(reply);
            });
        }
        "view_asset" => {
            let project = Arc::clone(state.history.project());
            let asset_id = args.get("asset").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let times = parse_times(&args, 6);
            thread::spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let Some(asset) = project.asset(&asset_id) else {
                        return ToolReply::error(format!("Unknown asset '{asset_id}'"));
                    };
                    if asset.kind == AssetKind::Audio {
                        return ToolReply::error("Audio assets have no video frames.");
                    }
                    if asset.kind == AssetKind::Image {
                        match ai_video_media::load_image(&asset.path, 720) {
                            Ok(img) => match encode_thumb_png(&img) {
                                Ok(bytes) => {
                                    return ToolReply {
                                        content: vec![
                                            ToolContent::Text(format!("Image asset '{}'", asset.name)),
                                            ToolContent::Image { mime: "image/png", data: bytes },
                                        ],
                                        is_error: false,
                                    };
                                }
                                Err(e) => return ToolReply::error(e),
                            },
                            Err(e) => return ToolReply::error(e.to_string()),
                        }
                    }
                    let req_times = if times.is_empty() {
                        vec![0.0, (asset.duration * 0.5).max(0.0)]
                    } else {
                        times
                    };
                    let mut content = Vec::new();
                    let err = ai_video_media::thumbnails(&asset.path, &req_times, 480, &mut |i, img| {
                        let t = req_times.get(i).copied().unwrap_or(0.0);
                        if let Ok(bytes) = encode_thumb_png(&img) {
                            content.push(ToolContent::Text(format!("{} at {t:.2}s", asset.name)));
                            content.push(ToolContent::Image {
                                mime: "image/png",
                                data: bytes,
                            });
                        }
                        true
                    });
                    if let Err(e) = err {
                        return ToolReply::error(format!("view_asset failed: {e}"));
                    }
                    ToolReply {
                        content,
                        is_error: false,
                    }
                }))
                .unwrap_or_else(|e| ToolReply::error(format!("view_asset failed: {}", panic_message(e))));
                let _ = reply_tx.send(reply);
            });
        }
        "view_reference" => {
            let project = Arc::clone(state.history.project());
            let ref_id = args.get("reference").and_then(|v| v.as_str()).unwrap_or("").to_string();
            thread::spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let Some(reference) = project.references.iter().find(|r| r.id == ref_id) else {
                        return ToolReply::error(format!("Unknown reference '{ref_id}'"));
                    };
                    let mut content = vec![ToolContent::Text(format!(
                        "Reference {}: {}",
                        reference.id, reference.note
                    ))];
                    if let Some(path) = &reference.path {
                        load_reference_images(path, &mut content);
                    }
                    ToolReply {
                        content,
                        is_error: false,
                    }
                }))
                .unwrap_or_else(|e| ToolReply::error(format!("view_reference failed: {}", panic_message(e))));
                let _ = reply_tx.send(reply);
            });
        }
        "transcribe" => {
            let project = Arc::clone(state.history.project());
            let asset_id = args.get("asset").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let language = args.get("language").and_then(|v| v.as_str()).map(str::to_string).or_else(|| state.settings.spoken.clone());
            let Some(sender) = state.jobs_sender() else {
                let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
                return;
            };
            thread::spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let Some(asset) = project.asset(&asset_id) else {
                        return ToolReply::error(format!("Unknown asset '{asset_id}'"));
                    };
                    if let Err(reason) = ai_video_media::transcription_available() {
                        return ToolReply::error(reason);
                    }
                    let cancel = CancelToken::default();
                    match ai_video_media::transcribe(&asset.path, language.as_deref(), &|_| {}, &cancel) {
                        Ok(tr) => {
                            let words: Vec<Value> = tr
                                .words
                                .iter()
                                .enumerate()
                                .map(|(i, w)| json!({"i": i, "text": w.text, "start": w.start, "end": w.end}))
                                .collect();
                            sender.send(JobEvent::Transcribed {
                                asset_id: asset_id.clone(),
                                result: Ok(tr),
                            });
                            ToolReply::text(serde_json::to_string_pretty(&words).unwrap_or_default())
                        }
                        Err(e) => ToolReply::error(format!("transcribe failed: {e}")),
                    }
                }))
                .unwrap_or_else(|e| ToolReply::error(format!("transcribe failed: {}", panic_message(e))));
                let _ = reply_tx.send(reply);
            });
        }
        "ask_user" => {
            let reply = if state.unattended {
                ToolReply::text("Nobody is there to answer. Use your best judgement and carry on.")
            } else {
                match state.ask(args.get("questions").unwrap_or(&Value::Null)) {
                    Ok(()) => ToolReply::text("The questions are on screen. End your turn now; the answer arrives as the next message."),
                    Err(e) => ToolReply::error(e),
                }
            };
            let _ = reply_tx.send(reply);
        }
        "undo" => {
            let reply = match state.undo() {
                Some(label) => ToolReply::text(format!("Undid: {label}")),
                None => ToolReply::error("Nothing to undo."),
            };
            let _ = reply_tx.send(reply);
        }
        other => {
            let _ = reply_tx.send(ToolReply::error(format!("Unknown tool '{other}'")));
        }
    }
}

fn tool_get_project(state: &AppState) -> ToolReply {
    let p = state.history.project();
    let fps = f64::from(p.canvas.fps.max(1));
    let tracks: Vec<Value> = p
        .tracks
        .iter()
        .map(|t| {
            let clips: Vec<Value> = t
                .clips
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "start": c.start,
                        "duration": c.duration,
                        "start_s": (c.start as f64) / fps,
                        "end_s": (c.end() as f64) / fps,
                        "content": c.content,
                        "volume": c.volume,
                        "motion": c.motion,
                        "transition": c.transition,
                        "transform": c.transform,
                        "color": c.color,
                    })
                })
                .collect();
            json!({
                "id": t.id,
                "name": t.name,
                "kind": t.kind,
                "muted": t.muted,
                "hidden": t.hidden,
                "locked": t.locked,
                "clips": clips,
            })
        })
        .collect();
    let assets: Vec<Value> = p
        .assets
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "name": a.name,
                "kind": a.kind,
                "duration": a.duration,
                "width": a.width,
                "height": a.height,
                "fps": a.fps,
                "has_audio": a.has_audio,
                "has_transcript": a.transcript.is_some(),
            })
        })
        .collect();
    let summary = json!({
        "name": p.name,
        "canvas": p.canvas,
        "duration_frames": p.duration(),
        "duration_s": p.seconds(p.duration()),
        "playhead_frame": state.playhead,
        "playhead_s": p.seconds(state.playhead),
        "selected_clips": state.selected_clips,
        "assets": assets,
        "tracks": tracks,
        "style": p.style,
        "captions": p.captions,
        "references": p.references,
        "comments": state.open_comments().iter().map(|(at, c)| json!({
            "id": c.id, "frame": at, "s": p.seconds(*at), "text": c.text,
        })).collect::<Vec<_>>(),
        "undo_label": state.history.undo_label(),
    });
    ToolReply::text(serde_json::to_string_pretty(&summary).unwrap_or_default())
}

fn tool_get_transcript(state: &AppState, args: &Value) -> ToolReply {
    let p = state.history.project();
    if let Some(asset_id) = args.get("asset").and_then(|v| v.as_str()) {
        let Some(asset) = p.asset(asset_id) else {
            return ToolReply::error(format!("Unknown asset '{asset_id}'"));
        };
        let Some(tr) = &asset.transcript else {
            return ToolReply::error(format!("Asset '{asset_id}' has no transcript yet. Call transcribe first."));
        };
        let words: Vec<Value> = tr
            .words
            .iter()
            .enumerate()
            .map(|(i, w)| json!({ "i": i, "text": w.text, "start": w.start, "end": w.end }))
            .collect();
        return ToolReply::text(serde_json::to_string_pretty(&words).unwrap_or_default());
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| captions::timeline_words(p)));
    match res {
        Ok(words) => ToolReply::text(serde_json::to_string_pretty(&words).unwrap_or_default()),
        Err(e) => ToolReply::error(format!("timeline_words failed: {}", panic_message(e))),
    }
}

fn tool_edit_timeline(state: &mut AppState, args: &Value) -> ToolReply {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or("Edit timeline");
    let Some(edits_val) = args.get("edits") else {
        return ToolReply::error("Missing 'edits' array.");
    };
    let cmds: Vec<EditCommand> = match serde_json::from_value(edits_val.clone()) {
        Ok(c) => c,
        Err(e) => return ToolReply::error(format!("Invalid edits JSON: {e}")),
    };
    match state.apply_edit_from_agent(label, &cmds) {
        Ok(outcomes) => {
            ToolReply::text(serde_json::to_string_pretty(&outcomes).unwrap_or_default())
        }
        Err(msg) => ToolReply::error(msg),
    }
}

fn tool_set_style(state: &mut AppState, args: &Value) -> ToolReply {
    let patch = args.get("patch").cloned().unwrap_or_else(|| args.clone());
    match state.apply_edit_from_agent("Update style", &[EditCommand::PatchStyle { patch }]) {
        Ok(out) => ToolReply::text(serde_json::to_string_pretty(&out).unwrap_or_default()),
        Err(msg) => ToolReply::error(msg),
    }
}

fn tool_apply_style(state: &mut AppState, args: &Value) -> ToolReply {
    let Some(name) = args.get("name").and_then(|v| v.as_str()) else {
        return ToolReply::error("Missing 'name' string.");
    };
    let packs = std::panic::catch_unwind(StylePack::presets);
    let Ok(packs) = packs else {
        return ToolReply::error("Style presets are not available yet.");
    };
    let Some(pack) = packs
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
    else {
        return ToolReply::error(format!("Unknown style preset '{name}'"));
    };
    match state.apply_edit_from_agent(
        &format!("Apply {name} style"),
        &[EditCommand::SetStyle {
            style: Box::new(pack),
        }],
    ) {
        Ok(out) => ToolReply::text(serde_json::to_string_pretty(&out).unwrap_or_default()),
        Err(msg) => ToolReply::error(msg),
    }
}

fn parse_times(args: &Value, max_count: usize) -> Vec<f64> {
    args.get("at_seconds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_f64())
                .filter(|t| t.is_finite() && *t >= 0.0)
                .take(max_count)
                .collect()
        })
        .unwrap_or_default()
}

fn encode_thumb_png(img: &ai_video_media::ThumbImage) -> Result<Vec<u8>, String> {
    rune::image::encode_png_rgba8(img.width, img.height, &img.rgba).map_err(|e| e.to_string())
}

fn load_reference_images(path: &Path, content: &mut Vec<ToolContent>) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let is_video = matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "webm");
    if is_video {
        let studied = ai_video_media::pace(path, 90.0).and_then(|pace| {
            let times = pace.shot_middles(8);
            Ok((ai_video_media::contact_sheet(path, &times)?, pace, times))
        });
        match studied {
            Ok((sheet, pace, times)) => {
                let list = |times: &[f64]| times.iter().map(|t| format!("{t:.1}")).collect::<Vec<_>>().join(", ");
                let opening = pace.cuts.iter().filter(|c| **c < 3.0).count();
                content.push(ToolContent::Text(format!(
                    "First {:.1} s: {} hard cuts, so a shot lasts {:.1} s on average; {opening} of them in the first 3 s. Cuts at (s): {}. The picture shows moments at {} s, left to right, top to bottom.",
                    pace.seconds,
                    pace.cuts.len(),
                    pace.average_shot(),
                    if pace.cuts.is_empty() { "none".into() } else { list(&pace.cuts[..pace.cuts.len().min(60)]) },
                    list(&times),
                )));
                if let Ok(data) = encode_thumb_png(&sheet) {
                    content.push(ToolContent::Image { mime: "image/png", data });
                }
            }
            Err(e) => content.push(ToolContent::Text(format!("Couldn't read this video: {e}"))),
        }
    } else if let Ok(img) = ai_video_media::load_image(path, 720)
        && let Ok(bytes) = encode_thumb_png(&img) {
            content.push(ToolContent::Image {
                mime: "image/png",
                data: bytes,
            });
        }
}
