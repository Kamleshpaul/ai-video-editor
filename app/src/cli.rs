//! CLI subcommands sharing the exact same binary as the GUI window.

use anyhow::{Context, Result, bail};
use genshorts_core::{AssetKind, EditCommand, Fit, History, Project};
use genshorts_media::{CancelToken, ExportCodec, ExportSettings};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub enum LaunchMode {
    Gui { open_paths: Vec<PathBuf> },
    Done,
}

/// Checks `std::env::args()` for a CLI subcommand. Returns `LaunchMode::Gui` when launching the
/// Rune window (leaving Rune's own headless flags untouched).
pub fn maybe_run_cli() -> Result<LaunchMode> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        return Ok(LaunchMode::Gui { open_paths: Vec::new() });
    }

    match args[1].as_str() {
        "mcp" => {
            let socket = require_flag(&args[2..], "--socket")
                .context("usage: genshorts mcp --socket PATH [--library]")?;
            let desk = if args[2..].iter().any(|a| a == "--library") {
                genshorts_agent::Desk::Library
            } else {
                genshorts_agent::Desk::Editor
            };
            genshorts_agent::mcp::run_stdio(Path::new(&socket), desk)
                .context("MCP stdio proxy failed")?;
            Ok(LaunchMode::Done)
        }
        "probe" => {
            let file = args.get(2).context("usage: genshorts probe FILE")?;
            let info = genshorts_media::probe(Path::new(file))
                .map_err(|e| anyhow::anyhow!("probe failed: {e}"))?;
            let json = serde_json::json!({
                "path": file,
                "kind": info.kind,
                "duration": info.duration,
                "width": info.width,
                "height": info.height,
                "fps": info.fps,
                "has_audio": info.has_audio,
            });
            println!("{}", serde_json::to_string_pretty(&json)?);
            Ok(LaunchMode::Done)
        }
        "transcribe" => {
            let file = args.get(2).context("usage: genshorts transcribe FILE [--locale LOC]")?;
            let locale = optional_flag(&args[3..], "--locale");
            genshorts_media::transcription_available()
                .map_err(|msg| anyhow::anyhow!("{msg}"))?;
            let cancel = CancelToken::default();
            let transcript = genshorts_media::transcribe(
                Path::new(file),
                locale.as_deref(),
                &|_| {},
                &cancel,
            )
            .map_err(|e| anyhow::anyhow!("transcription failed: {e}"))?;
            println!("{}", serde_json::to_string_pretty(&transcript)?);
            Ok(LaunchMode::Done)
        }
        "frame" => {
            let project_path = PathBuf::from(
                args.get(2)
                    .context("usage: genshorts frame PROJECT --at SECS -o OUT.png [--size 1080] [--overwrite]")?,
            );
            let at_secs: f64 = require_flag(&args[3..], "--at")
                .context("missing --at SECS")?
                .parse()
                .context("invalid --at seconds")?;
            let out_path = PathBuf::from(
                require_flag(&args[3..], "-o")
                    .or_else(|_| require_flag(&args[3..], "--out"))
                    .context("missing -o OUT.png")?,
            );
            may_write(&out_path, args[3..].iter().any(|a| a == "--overwrite"))?;
            let max_side: u32 = optional_flag(&args[3..], "--size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1080);

            let project = load_project_resolved(&project_path)?;
            let frame = project.frames(at_secs);
            let png = genshorts_media::render_png(&Arc::new(project), frame, max_side)
                .map_err(|e| anyhow::anyhow!("render_png failed: {e}"))?;
            fs::write(&out_path, png)
                .with_context(|| format!("write {}", out_path.display()))?;
            println!("Wrote {}", out_path.display());
            Ok(LaunchMode::Done)
        }
        "export" => {
            let project_path = PathBuf::from(args.get(2).context(
                "usage: genshorts export PROJECT -o OUT.mp4 [--size 1080] [--fps 30] [--hevc] [--overwrite]",
            )?);
            let out_path = PathBuf::from(
                require_flag(&args[3..], "-o")
                    .or_else(|_| require_flag(&args[3..], "--out"))
                    .context("missing -o OUT.mp4")?,
            );
            may_write(&out_path, args[3..].iter().any(|a| a == "--overwrite"))?;
            let short_side: u32 = optional_flag(&args[3..], "--size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1080);
            let project = load_project_resolved(&project_path)?;
            let fps: u32 = optional_flag(&args[3..], "--fps")
                .and_then(|s| s.parse().ok())
                .unwrap_or(project.canvas.fps);
            let codec = if args[3..].iter().any(|a| a == "--hevc") {
                ExportCodec::Hevc
            } else {
                ExportCodec::H264
            };
            let settings = ExportSettings {
                short_side,
                fps,
                codec,
                bitrate: None,
            };
            let cancel = CancelToken::default();
            let last_pct = std::cell::Cell::new(-1i32);
            genshorts_media::export(&Arc::new(project), &out_path, &settings, &|p| {
                let pct = (p * 100.0).round() as i32;
                if pct != last_pct.get() && pct % 10 == 0 {
                    last_pct.set(pct);
                    eprintln!("Exporting… {pct}%");
                }
            }, &cancel)
            .map_err(|e| anyhow::anyhow!("export failed: {e}"))?;
            println!("Exported {}", out_path.display());
            Ok(LaunchMode::Done)
        }
        "edit" => {
            let project_path = PathBuf::from(
                args.get(2).context("usage: genshorts edit PROJECT EDITS.json")?,
            );
            let edits_path = PathBuf::from(
                args.get(3).context("usage: genshorts edit PROJECT EDITS.json")?,
            );
            let project = load_project_resolved(&project_path)?;
            let raw = fs::read_to_string(&edits_path)
                .with_context(|| format!("read {}", edits_path.display()))?;
            let items: Vec<serde_json::Value> = serde_json::from_str(&raw)
                .with_context(|| format!("parse {} as JSON array", edits_path.display()))?;

            let mut commands: Vec<EditCommand> = Vec::with_capacity(items.len());
            let base_dir = edits_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from);
            for (i, item) in items.iter().enumerate() {
                if item.get("op").and_then(|v| v.as_str()) == Some("import") {
                    let raw_path = item
                        .get("path")
                        .and_then(|v| v.as_str())
                        .with_context(|| format!("edit {i}: import requires a string 'path'"))?;
                    let path = resolve_against(Path::new(raw_path), base_dir.as_deref());
                    let info = genshorts_media::probe(&path)
                        .map_err(|e| anyhow::anyhow!("edit {i}: probe {}: {e}", path.display()))?;
                    commands.push(EditCommand::AddAsset {
                        asset: info.into_asset(&path),
                    });
                } else {
                    let cmd: EditCommand = serde_json::from_value(item.clone())
                        .with_context(|| format!("edit {i}: invalid EditCommand"))?;
                    commands.push(cmd);
                }
            }

            let mut history = History::new(project);
            let outcomes = history
                .apply("CLI edit", &commands)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            save_project_with_resolved(history.project(), &project_path)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{}", serde_json::to_string_pretty(&outcomes)?);
            Ok(LaunchMode::Done)
        }
        "new" => {
            let project_path = PathBuf::from(
                args.get(2).context("usage: genshorts new PROJECT.genshorts [FILES...] [--overwrite]")?,
            );
            may_write(&project_path, args[3..].iter().any(|a| a == "--overwrite"))?;
            let mut project = Project::default();
            if let Some(stem) = project_path.file_stem().and_then(|s| s.to_str()) {
                project.name = stem.to_string();
            }
            let mut history = History::new(project);
            let files: Vec<PathBuf> = args[3..].iter().filter(|a| *a != "--overwrite").map(PathBuf::from).collect();
            for file in files {
                let abs = crate::os::full_path(&file).unwrap_or(file.clone());
                // One bad file shouldn't cost the others, just like dropping files on the window.
                let info = match genshorts_media::probe(&abs) {
                    Ok(info) => info,
                    Err(e) => {
                        eprintln!("Skipped {}: {e}", file.display());
                        continue;
                    }
                };
                let kind = info.kind;
                let landscape = info.width > info.height && info.height > 0;
                let out = history
                    .apply(
                        "Import media",
                        &[EditCommand::AddAsset {
                            asset: info.into_asset(&abs),
                        }],
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                if let Some(asset_id) = out.first().and_then(|o| o.created.first()).cloned()
                    && matches!(kind, AssetKind::Video | AssetKind::Image) {
                        let fit = if landscape { Some(Fit::BlurFit) } else { Some(Fit::Fill) };
                        history
                            .apply(
                                "Place clip",
                                &[EditCommand::AddClip {
                                    asset: asset_id,
                                    track: Some("v1".into()),
                                    at: None,
                                    source_in: 0.0,
                                    source_out: None,
                                    fit,
                                }],
                            )
                            .map_err(|e| anyhow::anyhow!("{e}"))?;
                    }
            }
            if let Some(parent) = project_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            history
                .project()
                .save(&project_path)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("Created {}", project_path.display());
            Ok(LaunchMode::Done)
        }
        "prompt" => {
            let usage = "usage: genshorts prompt PROJECT \"what to do\" [--agent claude] [--model sonnet] [--effort medium]";
            let path = PathBuf::from(args.get(2).context(usage)?);
            let text = args.get(3).context(usage)?;
            run_prompt(
                &path,
                text,
                optional_flag(&args[4..], "--agent").as_deref(),
                optional_flag(&args[4..], "--model"),
                optional_flag(&args[4..], "--effort"),
            )?;
            Ok(LaunchMode::Done)
        }
        #[cfg(target_os = "macos")]
        "bundle" => {
            let out = optional_flag(&args[2..], "--out").map(PathBuf::from);
            let app = crate::bundle::build_app_bundle(out.as_deref())?;
            println!("Built {}", app.display());
            Ok(LaunchMode::Done)
        }
        "--help" | "-h" | "help" => {
            println!(
                "Genshorts — prompt-driven short-form video editor\n\n\
                 Commands:\n  \
                   genshorts [PROJECT.genshorts | FILES...]   Open editor window\n  \
                   genshorts new PROJECT [FILES...]        Create project and import files [--overwrite]\n  \
                   genshorts edit PROJECT EDITS.json       Apply EditCommand array and save\n  \
                   genshorts probe FILE                    Inspect media file\n  \
                   genshorts transcribe FILE               Run speech-to-text\n  \
                   genshorts frame PROJECT --at S -o OUT   Render a single PNG frame [--size 1080] [--overwrite]\n  \
                   genshorts export PROJECT -o OUT.mp4     Export MP4 [--size 1080] [--fps 30] [--hevc] [--overwrite]\n  \
                   genshorts prompt PROJECT TEXT           Edit with an agent [--agent claude] [--model sonnet] [--effort medium]
  genshorts mcp --socket PATH [--library] MCP stdio proxy\n  \
                   genshorts bundle [--out DIR]            Build dist/Genshorts.app"
            );
            Ok(LaunchMode::Done)
        }
        other if other.starts_with('-') => {
            // Leave Rune's headless flags (--snap, --size, --scale, --settle, --tree, --script,
            // --scene, --list-scenes) alone so Rune parses them.
            Ok(LaunchMode::Gui { open_paths: Vec::new() })
        }
        _ => {
            // Positional file arguments passed to `genshorts file1 file2` -> open in GUI.
            let open_paths = args[1..]
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(PathBuf::from)
                .collect();
            Ok(LaunchMode::Gui { open_paths })
        }
    }
}

/// One agent turn on a project without a window: the same state, tools and session the app uses.
fn run_prompt(path: &Path, text: &str, agent: Option<&str>, model: Option<String>, effort: Option<String>) -> Result<()> {
    use crate::state::{AppState, ChatRole};
    use std::time::{Duration, Instant};

    // What the AI makes is kept next to the project, and its place is saved in it: a path that only
    // makes sense from this folder would be looked for in the wrong one later.
    let path = &std::path::absolute(path)?;
    let mut state = AppState::new(Vec::new());
    state.history = History::new(load_project_resolved(path)?);
    state.project_path = Some(path.to_path_buf());
    state.open_empty_window = true;
    state.unattended = true;
    state.setup_runtime(Arc::new(|| {}));

    let started = Instant::now();
    let turn = |state: &mut AppState| {
        state.poll(started.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(20));
    };
    while state.detecting_agents {
        if started.elapsed() > Duration::from_secs(30) {
            bail!("couldn't find any coding agents");
        }
        // The others don't matter once the wanted one has answered.
        if agent.is_some_and(|name| state.detected_agents.iter().any(|a| a.checked && format!("{:?}", a.kind).eq_ignore_ascii_case(name) && a.path.is_some())) {
            break;
        }
        turn(&mut state);
    }
    if let Some(name) = agent {
        let found = state
            .detected_agents
            .iter()
            .find(|a| a.path.is_some() && format!("{:?}", a.kind).eq_ignore_ascii_case(name))
            .with_context(|| format!("{name} isn't installed"))?;
        let (kind, first) = (found.kind, found.models.first().map(|m| m.id.clone()));
        if state.settings.agent != Some(kind) {
            state.choose_model(kind, first);
        }
    }
    let agent = state.current_agent().context("no AI is ready to use; open the app to connect one")?;
    if let Some(wanted) = model {
        // "sonnet", "Sonnet 5.6" or the full id; the newest is listed first.
        let words = wanted.to_lowercase();
        let found = agent
            .models
            .iter()
            .find(|m| m.id == wanted || m.label.to_lowercase() == words)
            .or_else(|| agent.models.iter().find(|m| m.id.contains(&words)))
            .with_context(|| format!("{} has no model called {wanted}", agent.label))?;
        let (kind, id) = (agent.kind, found.id.clone());
        state.choose_model(kind, Some(id));
    }
    if let Some(effort) = effort {
        let model = state.current_model().context("this agent has no effort setting")?;
        if model.effort(&effort).is_none() {
            bail!("{} takes one of: {}", model.label, model.efforts.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(", "));
        }
        state.choose_effort(&effort);
    }
    if let (Some(agent), Some(label)) = (state.current_agent(), state.current_model_label()) {
        println!("{} · {label}", agent.label);
    }

    state.send_prompt(text);
    while state.agent_busy {
        turn(&mut state);
    }
    for message in &state.messages {
        match &message.role {
            ChatRole::User => {}
            ChatRole::Assistant => println!("{}", message.text),
            ChatRole::Tool { label, ok, .. } => {
                println!("  {} {label}", if *ok == Some(false) { "x" } else { "-" });
            }
        }
    }
    for toast in &state.toasts {
        println!("  ! {}", toast.message);
    }
    // An older save still on its way would replace this one.
    state.end_session();
    crate::jobs::finish(Duration::from_secs(30));
    state.history.project().save(path).map_err(|e| anyhow::anyhow!("{e}"))
}

/// Loads a `.genshorts` file and resolves relative asset, font, and reference paths against the
/// project file's parent directory.
pub fn load_project_resolved(path: &Path) -> Result<Project> {
    let mut project = Project::load(path).map_err(|e| anyhow::anyhow!("{e}"))?;
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());
    if let Some(dir) = base.as_deref() {
        resolve_project_paths(&mut project, dir);
    }
    Ok(project)
}

pub fn resolve_project_paths(project: &mut Project, base_dir: &Path) {
    let resolve_safe = |p: &Path| crate::files::safe_resolve_relative(base_dir, p);
    for asset in &mut project.assets {
        if asset.path.is_relative() {
            asset.path = resolve_safe(&asset.path).unwrap_or_default();
        }
    }
    project.style.font_files.retain_mut(|font| {
        if font.is_relative() {
            match resolve_safe(font) {
                Some(p) => {
                    *font = p;
                    true
                }
                None => false,
            }
        } else {
            true
        }
    });
    for r in &mut project.references {
        if let Some(p) = &mut r.path
            && p.is_relative()
        {
            match resolve_safe(p) {
                Some(resolved) => *p = resolved,
                None => r.path = None,
            }
        }
    }
}

fn save_project_with_resolved(project: &Project, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    project.save(path)
}

fn resolve_against(path: &Path, base_dir: Option<&Path>) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base_dir {
        let joined = base.join(path);
        crate::os::full_path(&joined).unwrap_or(joined)
    } else {
        crate::os::full_path(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// A file that is already there is only replaced when asked to.
fn may_write(out: &Path, overwrite: bool) -> Result<()> {
    if !overwrite && fs::symlink_metadata(out).is_ok() {
        bail!("{} already exists. Choose another name, or add --overwrite to replace it.", out.display());
    }
    Ok(())
}

fn require_flag(args: &[String], name: &str) -> Result<String> {
    optional_flag(args, name).ok_or_else(|| anyhow::anyhow!("missing flag {name}"))
}

fn optional_flag(args: &[String], name: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            return args.get(i + 1).cloned();
        }
        if let Some(rest) = args[i].strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
            return Some(rest.to_string());
        }
        i += 1;
    }
    None
}

#[allow(dead_code)]
fn _check_error(msg: &str) -> Result<()> {
    bail!("{msg}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_only_when_asked_to() {
        let dir = std::env::temp_dir().join(format!("genshorts-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let out = dir.join("reel.mp4");
        assert!(may_write(&out, false).is_ok());
        fs::write(&out, "mine").unwrap();
        let why = may_write(&out, false).unwrap_err().to_string();
        assert!(why.contains("reel.mp4") && why.contains("--overwrite"), "{why}");
        assert!(may_write(&out, true).is_ok());
        assert_eq!(fs::read_to_string(&out).unwrap(), "mine");
        fs::remove_dir_all(&dir).unwrap();
    }
}
