//! Implementation of `genshorts_agent::ToolHost`.
//!
//! Server threads send each call to the UI thread via `JobSender` and block on a one-shot reply
//! channel. Fast/mutating tools run on the UI thread against `History`; heavy tools (`view_frame`,
//! `view_asset`, `view_reference`, `transcribe`) capture an `Arc<Project>` snapshot and run off
//! the UI thread with `catch_unwind`.

use crate::captioning::transcript_reply;
use crate::jobs::{JobEvent, JobSender, ToolRequest, panic_message};
use crate::maps;
use crate::sounds;
use crate::state::AppState;
use genshorts_agent::{ToolContent, ToolHost, ToolReply};
use genshorts_core::{Asset, AssetKind, ClipContent, ColorAdjust, EditCommand, Motion, StylePack, Transcript, Transform};
use genshorts_media::loudness::{self, Levels};
use genshorts_media::{MediaInfo, synth};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

pub struct GenshortsToolHost {
    sender: JobSender,
}

impl GenshortsToolHost {
    pub fn new(sender: JobSender) -> Self {
        Self { sender }
    }
}

impl ToolHost for GenshortsToolHost {
    fn call(&self, name: &str, arguments: Value) -> ToolReply {
        let (reply_tx, reply_rx): (Sender<ToolReply>, Receiver<ToolReply>) = channel();
        self.sender.send(JobEvent::ToolCall(ToolRequest {
            name: name.to_string(),
            arguments,
            reply_tx,
        }));
        match reply_rx.recv() {
            Ok(reply) => reply,
            Err(_) => ToolReply::error("Genshorts closed before handling this tool call."),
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
            let asset = args.get("asset").and_then(Value::as_str);
            let _ = reply_tx.send(transcript_reply(state.history.project(), asset, &args));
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
                let chosen = state.chosen_style().map(|s| s.name.as_str());
                let own = state.my_styles.list.iter().map(|s| {
                    json!({
                        "name": s.name,
                        "persons_own": true,
                        "chosen_for_new_videos": chosen == Some(s.name.as_str()),
                        "summary": s.summary(),
                        "lessons": s.lessons,
                    })
                });
                let summary: Vec<Value> = own.chain(packs
                    .iter()
                    .map(|p| {
                        json!({
                            "name": p.name,
                            "caption_font": p.caption.font,
                            "title_font": p.title.font,
                            "accent": p.accent.hex(),
                            "transition": p.transition,
                            "black_and_white": p.grade.saturation < -0.7,
                        })
                    }))
                    .collect();
                ToolReply::text(Value::from(summary).to_string())
            }))
            .unwrap_or_else(|e| ToolReply::error(format!("list_styles failed: {}", panic_message(e))));
            let _ = reply_tx.send(reply);
        }
        "apply_style" => {
            let reply = tool_apply_style(state, &args);
            let _ = reply_tx.send(reply);
        }
        "save_style" => tool_save_style(state, &args, reply_tx),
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
                        genshorts_media::families()
                    } else {
                        snapshot
                    };
                    // Every name fits in one reply; every weight of all of them wouldn't.
                    let found: Vec<Value> = if query.is_empty() {
                        list.into_iter().map(|f| f.family.into()).collect()
                    } else {
                        let matching = list.into_iter().filter(|f| f.family.to_lowercase().contains(&query));
                        matching.map(|f| json!({ "family": f.family, "weights": f.weights })).collect()
                    };
                    ToolReply::text(Value::from(found).to_string())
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
                        match genshorts_media::render_png(&project, f, 720) {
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
        "watch_video" => crate::check_tools::tool_watch_video(state, &args, reply_tx),
        "check_video" => crate::check_tools::tool_check_video(state, reply_tx),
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
                        match genshorts_media::load_image(&asset.path, 720) {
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
                    let err = genshorts_media::thumbnails(&asset.path, &req_times, 480, &mut |i, img| {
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
            let asset = args.get("asset").and_then(Value::as_str).unwrap_or("").to_string();
            let language = args.get("language").and_then(Value::as_str).map(str::to_string).or_else(|| state.settings.spoken.clone());
            state.listen_to(&asset, language, true, Some(reply_tx));
        }
        "make_sound" => tool_make_sound(state, &args, reply_tx),
        "make_voice" => crate::voices::tool_make_voice(state, &args, reply_tx),
        "search_sounds" => tool_search_sounds(&args, reply_tx),
        "download_sound" => tool_download_sound(state, &args, reply_tx),
        "make_graphic" => tool_make_graphic(state, &args, reply_tx),
        "make_3d" => tool_make_3d(state, &args, reply_tx),
        "make_map" => tool_make_map(state, &args, reply_tx),
        "level_sound" => tool_level_sound(state, &args, reply_tx),
        "listen" => tool_listen(state, &args, reply_tx),
        "use_skill" => crate::skills::tool_use_skill(state, &args, reply_tx),
        "extra_tools" => crate::servers::tool_extra_tools(state, &args, reply_tx),
        "use_tool" => crate::servers::tool_use_tool(state, &args, reply_tx),
        "add_result" => crate::servers::tool_add_result(state, &args, reply_tx),
        "ask_user" => {
            let reply = tool_ask_user(state, &args);
            let _ = reply_tx.send(reply);
        }
        "undo" => {
            let reply = match state.undo_by_agent() {
                Ok(label) => ToolReply::text(format!("Undid: {label}")),
                Err(why) => ToolReply::error(why),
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
                    let mut clip = json!({
                        "id": c.id,
                        "start": c.start,
                        "duration": c.duration,
                        "start_s": hundredths((c.start as f64) / fps),
                        "end_s": hundredths((c.end() as f64) / fps),
                        "content": match &c.content {
                            // Every title carries its whole style; what differs from the project's is what matters.
                            ClipContent::Text { text, style } => json!({
                                "type": "text", "text": text, "style": changed(style, &p.style.title),
                            }),
                            media => json!(media),
                        },
                    });
                    if c.volume != 1.0 {
                        clip["volume"] = json!(c.volume);
                    }
                    for (key, frames) in [("fade_in", c.fade_in), ("fade_out", c.fade_out), ("glide", c.glide)] {
                        if frames != 0 {
                            clip[key] = json!(frames);
                        }
                    }
                    if c.motion != Motion::None {
                        clip["motion"] = json!(c.motion);
                    }
                    if let Some(tr) = &c.transition {
                        clip["transition"] = json!(tr);
                    }
                    if c.behind {
                        clip["behind"] = json!(true);
                    }
                    if c.duck != 0.0 {
                        clip["duck"] = json!(c.duck);
                    }
                    if !c.effects.is_empty() {
                        clip["effects"] = json!(c.effects);
                    }
                    for (key, value) in [("transform", changed(&c.transform, &Transform::default())), ("color", changed(&c.color, &ColorAdjust::default()))] {
                        if value.as_object().is_some_and(|o| !o.is_empty()) {
                            clip[key] = value;
                        }
                    }
                    clip
                })
                .collect();
            let mut track = json!({ "id": t.id, "name": t.name, "kind": t.kind, "clips": clips });
            for (key, on) in [("muted", t.muted), ("hidden", t.hidden), ("locked", t.locked)] {
                if on {
                    track[key] = json!(true);
                }
            }
            track
        })
        .collect();
    let assets: Vec<Value> = p
        .assets
        .iter()
        .map(|a| {
            let mut asset = json!({ "id": a.id, "name": a.name, "kind": a.kind });
            if a.kind != AssetKind::Image {
                asset["duration"] = json!(hundredths(a.duration));
                asset["has_transcript"] = json!(a.transcript.is_some());
            }
            if a.kind != AssetKind::Audio {
                asset["size"] = json!([a.width, a.height]);
            }
            if a.kind == AssetKind::Video {
                asset["fps"] = json!(hundredths(a.fps));
                asset["has_audio"] = json!(a.has_audio);
            }
            if let Some(credit) = &a.credit {
                asset["credit"] = json!(credit);
            }
            asset
        })
        .collect();
    let mut summary = json!({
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
        "comments": state.open_comments().iter().map(|(at, c)| {
            let mut comment = json!({ "id": c.id, "frame": at, "s": p.seconds(*at), "text": c.text });
            if let Some(area) = &c.area {
                comment["area"] = crate::comments::plain(area);
                comment["clips"] = json!(crate::comments::clips_under(p, *at, area));
            }
            comment
        }).collect::<Vec<_>>(),
        "undo_label": state.history.undo_label(),
    });
    let cuts = genshorts_core::removed_cuts(p);
    if !cuts.is_empty() {
        summary["cuts"] = Value::Array(
            cuts.into_iter()
                .map(|c| {
                    let mut entry = json!({
                        "track": c.track,
                        "left": c.left_clip,
                        "right": c.right_clip,
                        "at": c.at,
                        "s": hundredths(p.seconds(c.at)),
                        "removed_s": hundredths(c.seconds),
                    });
                    if !c.words.is_empty() {
                        entry["words"] = json!(c.words_preview(80));
                    }
                    entry
                })
                .collect(),
        );
    }
    // Agents cut off long replies, so nothing here is padding.
    ToolReply::text(serde_json::to_string(&summary).unwrap_or_default())
}

fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The fields of `value` that aren't as in `usual`.
fn changed<T: serde::Serialize>(value: &T, usual: &T) -> Value {
    let (Ok(Value::Object(mut value)), Ok(usual)) = (serde_json::to_value(value), serde_json::to_value(usual)) else {
        return Value::Null;
    };
    value.retain(|key, v| usual.get(key) != Some(v));
    Value::Object(value)
}

fn tool_make_sound(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_lowercase();
    let (kind, name) = (text("kind"), text("name"));
    let seconds = args.get("seconds").and_then(Value::as_f64).map(|s| s as f32);
    let variation = args.get("variation").and_then(Value::as_u64).unwrap_or(0) as u32;
    let Some(sender) = state.jobs_sender() else {
        let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
        return;
    };
    let music_len = seconds.unwrap_or(state.history.project().seconds(state.history.project().duration()) as f32);
    let folder = folder(state, "Sounds");
    thread::spawn(move || {
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_, String> {
            let (sound, file) = if kind == "music" {
                let sound = synth::music(&name, music_len, variation + 1).map_err(|e| e.to_string())?;
                (sound, format!("{name} music {music_len:.1}s {}", variation + 1))
            } else {
                (synth::effect(&name, seconds).map_err(|e| e.to_string())?, seconds.map_or(name.clone(), |s| format!("{name} {s:.2}s")))
            };
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let path = folder.join(format!("{file}.wav"));
            sound.write_wav(&path).map_err(|e| e.to_string())?;
            Ok((path, sound.seconds(), sound.bpm, sound.beats))
        }))
        .unwrap_or_else(|e| Err(format!("make_sound failed: {}", panic_message(e))));
        match made {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, seconds, bpm, beats)) => {
                let mut about = json!({ "seconds": hundredths(seconds) });
                if let Some(bpm) = bpm {
                    about["bpm"] = json!(bpm.round());
                    about["beats"] = json!(beats.iter().map(|b| hundredths(*b)).collect::<Vec<_>>());
                }
                sender.send(JobEvent::SoundMade { path, seconds, credit: None, transcript: None, about, reply_tx });
            }
        }
    });
}

/// Puts a made sound in the library, or finds it there from before.
pub fn sound_made(state: &mut AppState, path: &Path, seconds: f64, credit: Option<String>, transcript: Option<Transcript>, mut about: Value, reply_tx: &Sender<ToolReply>) {
    let info = MediaInfo { kind: AssetKind::Audio, duration: seconds, width: 0, height: 0, fps: 0.0, has_audio: true };
    let mut asset = info.into_asset(path);
    asset.credit = credit;
    asset.transcript = transcript.clone();
    let asset = in_library(state, path, asset).and_then(|id| {
        // Said before in the same words, and now to be read in others.
        if let Some(transcript) = transcript.filter(|t| state.history.project().asset(&id).is_some_and(|a| a.transcript.as_ref() != Some(t))) {
            state.apply_edit_from_agent("Change captions", &[EditCommand::SetTranscript { asset: id.clone(), transcript }])?;
        }
        Ok(id)
    });
    let _ = reply_tx.send(match asset {
        Ok(id) => {
            about["asset"] = json!(id);
            ToolReply::text(about.to_string())
        }
        Err(why) => ToolReply::error(why),
    });
}

/// Beside the project, so what is made goes along when the folder is moved.
pub(crate) fn folder(state: &AppState, name: &str) -> std::path::PathBuf {
    state.project_path.as_deref().and_then(Path::parent).map_or_else(crate::jobs::support_dir, Path::to_path_buf).join(name)
}

fn tool_make_graphic(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let (name, svg) = (file_name(&text("name")), text("svg"));
    let size = args.get("size").and_then(Value::as_u64).map_or(1080, |s| s.min(u64::from(u32::MAX)) as u32);
    let Some(sender) = state.jobs_sender() else {
        let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
        return;
    };
    let fonts = state.history.project().style.font_files.clone();
    let folder = folder(state, "Graphics");
    thread::spawn(move || {
        let made = std::panic::catch_unwind(|| -> Result<Made, String> {
            let checked = genshorts_media::drawn::check_drawing(&svg, &fonts).map_err(|e| e.to_string())?;
            if checked.moves {
                return keep_moving(&folder, &name, "svg", svg.as_bytes(), &checked);
            }
            let graphic = genshorts_media::graphic::draw_svg(&svg, size, &fonts).map_err(|e| e.to_string())?;
            let path = keep_made(&folder, &name, "png", &graphic.png)?;
            let shown = genshorts_media::load_image(&path, 512).map_err(|e| e.to_string()).and_then(|i| encode_thumb_png(&i))?;
            Ok((path, (graphic.width, graphic.height), vec![shown], json!({})))
        })
        .unwrap_or_else(|e| Err(format!("make_graphic failed: {}", panic_message(e))));
        match made {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, size, shown, about)) => {
                sender.send(JobEvent::GraphicMade { path, size, shown, about, reply_tx });
            }
        }
    });
}

fn tool_make_3d(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let name = file_name(args.get("name").and_then(Value::as_str).unwrap_or(""));
    let scene = written_scene(args, "make_3d", "scene");
    let (mut scene, sender) = match (scene, state.jobs_sender()) {
        (Ok(scene), Some(sender)) => (scene, sender),
        (Err(why), _) => {
            let _ = reply_tx.send(ToolReply::error(why));
            return;
        }
        (_, None) => {
            let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
            return;
        }
    };
    let all: Vec<Asset> = state.history.project().assets.clone();
    let assets: Vec<Asset> = all.iter().filter(|a| a.kind != AssetKind::Audio).cloned().collect();
    let fonts = state.history.project().style.font_files.clone();
    let folder = folder(state, "Graphics");
    thread::spawn(move || {
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Made, String> {
            crate::voices::follow_voices(&mut scene, &all)?;
            put_pictures(&mut scene, &assets, &folder, &name)?;
            let text = serde_json::to_string_pretty(&scene).map_err(|e| e.to_string())?;
            let checked = genshorts_media::drawn::check_scene(&text, &folder, &fonts).map_err(|e| e.to_string())?;
            keep_moving(&folder, &name, "scene3d", text.as_bytes(), &checked)
        }))
        .unwrap_or_else(|e| Err(format!("make_3d failed: {}", panic_message(e))));
        match made {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, size, shown, about)) => {
                sender.send(JobEvent::GraphicMade { path, size, shown, about, reply_tx });
            }
        }
    });
}

/// What an agent wrote as JSON; some send it as text.
fn written_scene(args: &Value, tool: &str, key: &str) -> Result<Value, String> {
    match args.get(key) {
        Some(Value::String(text)) => serde_json::from_str(text).map_err(|e| format!("The {key} isn't JSON: {e}")),
        Some(scene @ Value::Object(_)) => Ok(scene.clone()),
        _ => Err(format!("{tool} needs a \"{key}\".")),
    }
}

fn tool_make_map(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let name = file_name(args.get("name").and_then(Value::as_str).unwrap_or(""));
    let (mut map, sender) = match (written_scene(args, "make_map", "map"), state.jobs_sender()) {
        (Ok(map), Some(sender)) => (map, sender),
        (Err(why), _) => {
            let _ = reply_tx.send(ToolReply::error(why));
            return;
        }
        (_, None) => {
            let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
            return;
        }
    };
    let fonts = state.history.project().style.font_files.clone();
    let folder = folder(state, "Graphics");
    thread::spawn(move || {
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Made, String> {
            maps::set_borders(&mut map, crate::os::in_india());
            let pictured = maps::put_pictures(&mut map, &maps::fetch, &|bytes| maps::keep_beside(&folder, &name, bytes))?;
            let text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
            let checked = genshorts_media::drawn::check_map(&text, &folder, &fonts).map_err(|e| e.to_string())?;
            let mut made = keep_moving(&folder, &name, "geomap", text.as_bytes(), &checked)?;
            if pictured {
                made.3["credit"] = json!(maps::CREDIT);
            }
            Ok(made)
        }))
        .unwrap_or_else(|e| Err(format!("make_map failed: {}", panic_message(e))));
        match made {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, size, shown, about)) => {
                sender.send(JobEvent::GraphicMade { path, size, shown, about, reply_tx });
            }
        }
    });
}

/// Every "picture" in a scene names an asset, and "picture_at" a second of it. They are kept as
/// files beside the scene, so it stays whole when the project is moved.
fn put_pictures(scene: &mut Value, assets: &[Asset], folder: &Path, name: &str) -> Result<(), String> {
    match scene {
        Value::Array(all) => all.iter_mut().try_for_each(|v| put_pictures(v, assets, folder, name)),
        Value::Object(thing) => {
            let at = thing.remove("picture_at").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0);
            if let Some(id) = thing.get("picture").and_then(Value::as_str) {
                let asset = assets.iter().find(|a| a.id == id).ok_or_else(|| format!("No picture or video asset {id:?} for \"picture\"."))?;
                let mut found = None;
                if asset.kind == AssetKind::Image {
                    found = Some(genshorts_media::load_image(&asset.path, 1400).map_err(|e| e.to_string())?);
                } else {
                    genshorts_media::thumbnails(&asset.path, &[at], 1400, &mut |_, img| {
                        found = Some(img);
                        false
                    })
                    .map_err(|e| e.to_string())?;
                }
                let img = found.ok_or_else(|| format!("{} has no picture at {at} s.", asset.name))?;
                let path = keep_made(folder, &format!("{name} picture"), "png", &encode_thumb_png(&img)?)?;
                let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                thing.insert("picture".into(), json!(file));
            }
            thing.iter_mut().filter(|(key, _)| matches!(key.as_str(), "things" | "holds")).try_for_each(|(_, v)| put_pictures(v, assets, folder, name))
        }
        _ => Ok(()),
    }
}

/// A file somewhere, its size, PNGs of it, and what else to say of it.
type Made = (std::path::PathBuf, (u32, u32), Vec<Vec<u8>>, Value);

/// Writes something made into `folder`. An older one by that name keeps its file: it may be on
/// the timeline, or come back with undo.
pub(crate) fn keep_made(folder: &Path, name: &str, kind: &str, bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut path = folder.join(format!("{name}.{kind}"));
    for n in 2..1000 {
        match std::fs::read(&path) {
            Ok(there) if there == bytes => return Ok(path),
            Ok(_) => path = folder.join(format!("{name} {n}.{kind}")),
            Err(_) => break,
        }
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Keeps a drawing that moves as what it was drawn from, and shows a few moments of it.
fn keep_moving(folder: &Path, name: &str, kind: &str, bytes: &[u8], checked: &genshorts_media::drawn::Checked) -> Result<Made, String> {
    let shown = checked.shown.iter().map(|(_, p)| encode_thumb_png(p)).collect::<Result<Vec<_>, _>>()?;
    let about = json!({
        "animated": checked.moves,
        "all_in_place_after_seconds": hundredths(checked.settled),
        "pictures_are_at_seconds": checked.shown.iter().map(|(at, _)| hundredths(*at)).collect::<Vec<_>>(),
    });
    Ok((keep_made(folder, name, kind, bytes)?, (checked.width, checked.height), shown, about))
}

/// Letters, digits, spaces and dashes of `name`, to name a file by.
pub(crate) fn file_name(name: &str) -> String {
    let kept: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { ' ' }).take(60).collect();
    let words: Vec<&str> = kept.split_whitespace().collect();
    if words.is_empty() { "graphic".into() } else { words.join(" ") }
}

/// Puts a drawing in the library, or finds it there from before.
pub fn graphic_made(state: &mut AppState, path: &Path, (width, height): (u32, u32), shown: Vec<Vec<u8>>, mut about: Value, reply_tx: &Sender<ToolReply>) {
    let info = MediaInfo { kind: AssetKind::Image, duration: 0.0, width, height, fps: 0.0, has_audio: false };
    let mut asset = info.into_asset(path);
    asset.credit = about["credit"].as_str().map(str::to_string);
    let _ = reply_tx.send(match in_library(state, path, asset) {
        Ok(id) => {
            (about["asset"], about["size"]) = (json!(id), json!([width, height]));
            let pictures = shown.into_iter().map(|data| ToolContent::Image { mime: "image/png", data });
            ToolReply { content: std::iter::once(ToolContent::Text(about.to_string())).chain(pictures).collect(), is_error: false }
        }
        Err(why) => ToolReply::error(why),
    });
}

/// Puts a file from an external server result into the library, or finds it there from before.
pub fn server_media_added(state: &mut AppState, path: &Path, info: MediaInfo, reply_tx: &Sender<ToolReply>) {
    let asset = info.into_asset(path);
    let _ = reply_tx.send(match in_library(state, path, asset) {
        Ok(id) => ToolReply::text(json!({ "asset": id }).to_string()),
        Err(why) => ToolReply::error(why),
    });
}

/// The id of the asset for `path`, which is added when it isn't there yet.
fn in_library(state: &mut AppState, path: &Path, asset: Asset) -> Result<String, String> {
    if let Some(there) = state.history.project().assets.iter().find(|a| a.path == path) {
        return Ok(there.id.clone());
    }
    let (image, sound, seconds) = (asset.kind == AssetKind::Image, asset.has_audio, asset.duration);
    let label = format!("Add {}", asset.name);
    let out = state.apply_edit_from_agent(&label, &[EditCommand::AddAsset { asset }])?;
    let id = out.first().and_then(|o| o.created.first()).cloned().ok_or("It couldn't be added to the library.")?;
    if let Some(sender) = state.jobs_sender() {
        crate::jobs::spawn_asset_analysis(sender, id.clone(), path.to_path_buf(), image, sound, seconds, 4);
    }
    Ok(id)
}

fn tool_level_sound(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let usual = Levels::default();
    let number = |key: &str, usual: f64, least: f64, most: f64| args.get(key).and_then(Value::as_f64).unwrap_or(usual).clamp(least, most);
    let want = Levels {
        voice: number("voice_lufs", usual.voice, -30.0, -8.0),
        music_below: number("music_below", usual.music_below, 0.0, 40.0),
        music_lift: number("music_lift", usual.music_lift, 0.0, 30.0),
    };
    if let Err(why) = level_sound(state, want, Some(reply_tx.clone())) {
        let _ = reply_tx.send(ToolReply::error(why));
    }
}

/// Measures the project's sound in the background; `sound_levelled` comes next.
pub fn level_sound(state: &AppState, want: Levels, reply_tx: Option<Sender<ToolReply>>) -> Result<(), String> {
    let sender = state.jobs_sender().ok_or("Background jobs unavailable.")?;
    let project = Arc::clone(state.history.project());
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loudness::level(&project, want).map_err(|e| e.to_string())))
            .unwrap_or_else(|e| Err(format!("Measuring the sound failed: {}", panic_message(e))));
        let speech = !genshorts_core::speech_curve(&project).is_empty();
        sender.send(JobEvent::SoundLevelled { result, speech, reply_tx });
    });
    Ok(())
}

pub fn sound_levelled(
    state: &mut AppState,
    result: Result<(Vec<EditCommand>, Vec<loudness::Measured>), String>,
    speech: bool,
    reply_tx: Option<Sender<ToolReply>>,
) {
    let done = result.and_then(|(edits, found)| {
        if found.is_empty() {
            return Err("There is no voice or music on the timeline to balance.".into());
        }
        if !edits.is_empty() {
            let label = "Balance sound";
            if reply_tx.is_some() { state.apply_edit_from_agent(label, &edits).map(drop)? } else { state.apply_edit(label, &edits).map(drop)? }
        }
        Ok((edits.len(), found))
    });
    let Some(reply_tx) = reply_tx else {
        match done {
            Ok((0, _)) => state.push_toast("The sound is already balanced", false),
            Ok((_, found)) if found.iter().any(|f| f.too_quiet) => state.push_toast("Balanced, but one recording is too quiet to bring all the way up", false),
            Ok(_) => state.push_toast("Voice and music balanced", false),
            Err(why) => state.push_toast(why, true),
        }
        return;
    };
    let _ = reply_tx.send(match done {
        Ok((changed, found)) => {
            let mut about = json!({ "clips_changed": changed, "measured": found });
            if !speech {
                about["note"] = json!("No transcript, so the music doesn't get softer for speech. If someone speaks, transcribe and run this again.");
            }
            ToolReply::text(about.to_string())
        }
        Err(why) => ToolReply::error(why),
    });
}

fn tool_search_sounds(args: &Value, reply_tx: Sender<ToolReply>) {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_string();
    let want = if args.get("kind").and_then(Value::as_str) == Some("music") { sounds::Want::Music } else { sounds::Want::Effect };
    let longest = args.get("max_seconds").and_then(Value::as_f64);
    thread::spawn(move || {
        let _ = reply_tx.send(match sounds::search(&query, want, longest) {
            Ok(found) => ToolReply::text(found.to_string()),
            Err(why) => ToolReply::error(why),
        });
    });
}

fn tool_download_sound(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(sender) = state.jobs_sender() else {
        let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
        return;
    };
    let folder = folder(state, "Sounds");
    thread::spawn(move || {
        let got = std::panic::catch_unwind(|| {
            let (path, sound) = sounds::download(&id, &folder)?;
            match genshorts_media::probe(&path) {
                Ok(info) if info.has_audio => Ok((path, sound, info.duration)),
                _ => {
                    let _ = std::fs::remove_file(&path);
                    Err(format!("\"{}\" isn't a sound that can be played. Try another result.", sound.title))
                }
            }
        })
        .unwrap_or_else(|e| Err(format!("download_sound failed: {}", panic_message(e))));
        match got {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, sound, seconds)) => {
                let credit = sound.credit();
                let mut about = json!({ "seconds": hundredths(seconds), "title": sound.title, "license": sound.license });
                if let Some(credit) = &credit {
                    about["credit"] = json!(credit);
                }
                sender.send(JobEvent::SoundMade { path, seconds, credit, transcript: None, about, reply_tx });
            }
        }
    });
}

fn tool_listen(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let id = args.get("asset").and_then(Value::as_str).unwrap_or("");
    let Some(asset) = state.history.project().asset(id).cloned() else {
        let _ = reply_tx.send(ToolReply::error(format!("Unknown asset '{id}'")));
        return;
    };
    thread::spawn(move || {
        const RATE: u32 = 100;
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match genshorts_media::waveform(&asset.path, RATE) {
            Err(e) => ToolReply::error(e.to_string()),
            Ok(peaks) if peaks.iter().all(|p| *p < 0.002) => ToolReply::text(format!("{} has no sound in it.", asset.name)),
            Ok(peaks) => {
                let heard = synth::listen(&peaks, RATE);
                let mut about = json!({
                    "name": asset.name,
                    "seconds": hundredths(asset.duration),
                    "sound_from_to": [hundredths(heard.sounding.0), hundredths(heard.sounding.1)],
                    "peak_level_in_equal_parts": heard.levels.iter().map(|l| hundredths(f64::from(*l))).collect::<Vec<_>>(),
                });
                if let Ok(Some(lufs)) = loudness::loudness(&asset.path, 0.0, asset.duration) {
                    about["lufs"] = json!((lufs * 10.0).round() / 10.0);
                }
                if let Some(bpm) = heard.bpm {
                    about["bpm"] = json!(bpm.round());
                    about["beats"] = json!(heard.beats.iter().take(400).map(|b| hundredths(*b)).collect::<Vec<_>>());
                }
                ToolReply::text(about.to_string())
            }
        }))
        .unwrap_or_else(|e| ToolReply::error(format!("listen failed: {}", panic_message(e))));
        let _ = reply_tx.send(reply);
    });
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
        Ok(outcomes) => ToolReply::text(serde_json::to_string(&outcomes).unwrap_or_default()),
        Err(msg) => ToolReply::error(msg),
    }
}

fn tool_set_style(state: &mut AppState, args: &Value) -> ToolReply {
    let patch = args.get("patch").cloned().unwrap_or_else(|| args.clone());
    match state.apply_edit_from_agent("Update style", &[EditCommand::PatchStyle { patch }]) {
        Ok(out) => ToolReply::text(serde_json::to_string(&out).unwrap_or_default()),
        Err(msg) => ToolReply::error(msg),
    }
}

fn tool_apply_style(state: &mut AppState, args: &Value) -> ToolReply {
    let Some(name) = args.get("name").and_then(|v| v.as_str()) else {
        return ToolReply::error("Missing 'name' string.");
    };
    let own = state.my_styles.named(name).filter(|_| !name.trim().is_empty()).map(|s| s.pack_for(state.history.project()));
    let packs = std::panic::catch_unwind(StylePack::presets);
    let Ok(packs) = packs else {
        return ToolReply::error("Style presets are not available yet.");
    };
    let Some(pack) = own.or_else(|| packs.into_iter().find(|p| p.name.eq_ignore_ascii_case(name))) else {
        return ToolReply::error(format!("Unknown style preset '{name}'"));
    };
    match state.apply_edit_from_agent(
        &format!("Apply {name} style"),
        &[EditCommand::SetStyle {
            style: Box::new(pack),
        }],
    ) {
        Ok(out) => ToolReply::text(serde_json::to_string(&out).unwrap_or_default()),
        Err(msg) => ToolReply::error(msg),
    }
}

/// Keeps this project's look and pace, and what the person asked for, as their own style.
fn tool_save_style(state: &mut AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let lessons = args.get("lessons").cloned().unwrap_or_else(|| json!([]));
    let name = args.get("name").and_then(Value::as_str).map(str::to_string).or_else(|| state.settings.style_name.clone()).unwrap_or_default();
    let style = serde_json::from_value::<Vec<String>>(lessons)
        .map_err(|_| "`lessons` must be a list of short sentences.".to_string())
        .and_then(|lessons| genshorts_core::MyStyle::of(&name, state.history.project(), &lessons).map_err(|e| e.to_string()));
    match style {
        Ok(style) => state.keep_style(style, Some(reply_tx)),
        Err(why) => {
            let _ = reply_tx.send(ToolReply::error(why));
        }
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

pub(crate) fn tool_ask_user(state: &mut AppState, args: &Value) -> ToolReply {
    if state.unattended {
        ToolReply::text("Nobody is there to answer. Use your best judgement and carry on.")
    } else {
        match state.ask(args.get("questions").unwrap_or(&Value::Null)) {
            Ok(()) => ToolReply::text("The questions are on screen. End your turn now; the answer arrives as the next message."),
            Err(e) => ToolReply::error(e),
        }
    }
}

pub(crate) fn encode_thumb_png(img: &genshorts_media::ThumbImage) -> Result<Vec<u8>, String> {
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
        let studied = genshorts_media::pace(path, 90.0).and_then(|pace| {
            let times = pace.shot_middles(8);
            Ok((genshorts_media::contact_sheet(path, &times)?, pace, times))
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
    } else if let Ok(img) = genshorts_media::load_image(path, 720)
        && let Ok(bytes) = encode_thumb_png(&img) {
            content.push(ToolContent::Image {
                mime: "image/png",
                data: bytes,
            });
        }
}
