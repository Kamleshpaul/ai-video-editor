//! Rich synthetic project and named `AppSpec` scenes for headless visual verification
//! (`--snap`, `--tree`, `--script`, `--scene`, `--list-scenes`) with zero real decoding needed.

use crate::jobs::ProjectCard;
use crate::projects::Screen;
use crate::state::{
    AppState, ChatMessage, ChatRole, ExportPhase, InspectorTab,
};
use rune::Pixels;
use genshorts_agent::{AgentEffort, AgentInfo, AgentKind, AgentModel};
use genshorts_core::{
    Asset, AssetKind, Canvas, CaptionSettings, Clip, ClipContent, ColorAdjust, EditCommand, Fit, Motion,
    Project, Rgba, StylePack, StyleReference, TextAnimation, TextStyle, Track, TrackKind,
    Transcript, Transform, Transition, TransitionKind, Word, Highlight, Align,
};
use genshorts_media::FontInfo;
use std::path::PathBuf;

#[allow(clippy::type_complexity)]
pub const SCENES: &[(&str, fn(&mut AppState))] = &[
    ("empty", scene_empty),
    ("editing", scene_editing),
    ("projects-open", scene_projects_open),
    ("home-open", scene_home_open),
    ("clip-selected", scene_clip_selected),
    ("style", scene_style),
    ("transcript", scene_transcript),
    ("agent-working", scene_agent_working),
    ("new-chat", scene_new_chat),
    ("export-sheet", scene_export_sheet),
    ("export-checks", scene_export_checks),
    ("export-custom", scene_export_custom),
    ("exporting", scene_exporting),
    ("exported", scene_exported),
    ("dragging", scene_dragging),
    ("start", scene_start),
    ("comments", scene_comments),
    ("comment-area", scene_comment_area),
    ("comment-area-saved", scene_comment_area_saved),
    ("questions", scene_questions),
    ("voices", scene_voices),
    ("title-selected", scene_title_selected),
    ("watching", scene_watching),
    ("many-tracks", many_tracks),
    ("transitions", scene_transitions),
    ("clip-menu", scene_clip_menu),
    ("theme-menu", scene_theme_menu),
    ("zoomed-in", scene_zoomed_in),
    ("welcome", scene_welcome),
    ("connect-missing", scene_connect_missing),
    ("connect-busy", scene_connect_busy),
    ("connect-failed", scene_connect_failed),
    ("connect-token", scene_connect_token),
    ("connect-ready", scene_connect_ready),
    ("picker-missing", scene_picker_missing),
    ("picker-busy", scene_picker_busy),
    ("picker-token", scene_picker_token),
    ("picker-ready", scene_picker_ready),
    ("home", scene_home),
    ("delete-project", scene_delete_project),
    ("library", scene_library),
    ("library-chosen", scene_library_chosen),
    ("library-delete", scene_library_delete),
    ("library-chat", scene_library_chat),
    ("library-use", scene_library_use),
    ("library-use-light", scene_library_use_light),
    ("model-picker", scene_model_picker),
    ("my-style", scene_my_style),
    ("my-style-start", scene_my_style_start),
    ("my-style-by-hand", scene_my_style_by_hand),
    ("my-style-delete", scene_my_style_delete),
    ("my-style-import", scene_my_style_import),
    ("import", scene_import),
    ("import-found", scene_import_found),
    ("import-first", scene_import_first),
    ("fetching", scene_fetching),
    ("cutting", scene_cutting),
    ("cutting-sound", scene_cutting_sound),
    ("mine", scene_mine),
    ("mine-start", scene_mine_start),
    ("mine-comments", scene_mine_comments),
    ("mine-clip", scene_mine_clip),
    ("mine-style", scene_mine_style),
    ("mine-start-style", scene_mine_start_style),
    ("mine-export", scene_mine_export),
    ("missing-files", scene_missing_files),
    ("earlier-versions", scene_earlier_versions),
    ("earlier-versions-busy", scene_earlier_versions_busy),
    ("cut-mark", scene_cut_mark),
    ("cut-popover", scene_cut_popover),
    ("cut-popover-dark", scene_cut_popover_dark),
    ("update-notice", scene_update_notice),
    ("update-setting", scene_update_setting),
    ("box-select", scene_box_select),
    ("copy-project", scene_copy_project),
    ("copy-project-progress", scene_copy_project_progress),
    ("skills", scene_skills),
    ("skills-light", scene_skills_light),
    ("servers", scene_servers),
    ("servers-light", scene_servers_light),
    ("server-add", scene_server_add),
    ("server-add-light", scene_server_add_light),
];

/// The import window, ready to search.
fn scene_import(s: &mut AppState) {
    scene_editing(s);
    s.youtube.helper = crate::youtube::Helper::Ready;
    s.youtube.dialog = true;
}

/// The first time, before there is anything to search with.
fn scene_import_first(s: &mut AppState) {
    scene_import(s);
    s.youtube.helper = crate::youtube::Helper::Missing;
}

fn videos() -> Vec<crate::youtube::Found> {
    let one = |id: &str, title: &str, channel: &str, seconds: f64| crate::youtube::Found { id: id.into(), title: title.into(), channel: channel.into(), seconds };
    vec![
        one("aaaaaaaaaa1", "Kyoto in the rain: a walk through the old town", "Slow Walks", 614.0),
        one("aaaaaaaaaa2", "How to film a city at night with a phone", "Pocket Camera", 428.0),
        one("aaaaaaaaaa3", "Tea house morning, no music", "Slow Walks", 95.0),
    ]
}

fn scene_import_found(s: &mut AppState) {
    scene_import(s);
    s.youtube.search = rune::TextEdit::new("kyoto walk");
    s.youtube.found = videos();
    if let Some(px) = s.preview_composite.clone() {
        s.youtube.pictures = s.youtube.found.iter().map(|f| (f.id.clone(), px.clone())).collect();
    }
}

fn cutting(s: &mut AppState, sound_only: bool) {
    scene_import_found(s);
    s.youtube.dialog = false;
    let picture = s.preview_composite.clone();
    let Some(video) = s.youtube.found.first().cloned() else { return };
    let mut tab = crate::youtube::for_scene(1, video, sound_only, &[(42.0, 78.5), (190.0, 226.0), (402.0, 440.0)], picture.as_ref());
    tab.playhead = 205.0;
    tab.picked = tab.cuts.get(1).map(|c| c.id);
    s.youtube.tabs.push(tab);
    s.youtube.active = Some(1);
}

fn scene_cutting(s: &mut AppState) {
    cutting(s, false);
}

fn scene_cutting_sound(s: &mut AppState) {
    cutting(s, true);
}

fn scene_fetching(s: &mut AppState) {
    cutting(s, false);
    if let Some(tab) = s.youtube.tab_mut() {
        tab.stage = crate::youtube::Stage::Fetching(0.43);
    }
}

/// A real project instead of the drawn one, for pictures of the app: `GENSHORTS_SCENE` is its file,
/// `GENSHORTS_SCENE_AT` the second to show and `GENSHORTS_SCENE_CHAT` a text file where "> " starts
/// what the user said, "- " an edit, and anything else the AI's answer.
fn scene_mine(s: &mut AppState) {
    populate_rich_project(s);
    let Some(path) = std::env::var_os("GENSHORTS_SCENE").map(PathBuf::from) else { return };
    let project = match crate::cli::load_project_resolved(&path) {
        Ok(project) => std::sync::Arc::new(project),
        Err(e) => return eprintln!("{}: {e}", path.display()),
    };
    let at = std::env::var("GENSHORTS_SCENE_AT").ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0);
    s.playhead = (at * f64::from(project.canvas.fps)) as i64;
    let picture = |image: &genshorts_media::ThumbImage| crate::jobs::thumb_to_pixels(image);
    s.preview_composite = genshorts_media::render_frame(&project, s.playhead, 1280).ok().as_ref().and_then(picture);
    for asset in &project.assets {
        if asset.kind == AssetKind::Image {
            if let Some(px) = genshorts_media::load_image(&asset.path, 320).ok().as_ref().and_then(picture) {
                s.asset_posters.insert(asset.id.clone(), px);
            }
        } else if asset.kind == AssetKind::Video {
            let times: Vec<f64> = (0..8).map(|i| (f64::from(i) + 0.5) / 8.0 * asset.duration).collect();
            let mut strip = vec![None; times.len()];
            let _ = genshorts_media::thumbnails(&asset.path, &times, 144, &mut |i, image| {
                strip[i] = picture(&image);
                true
            });
            if let Some(first) = strip.iter().flatten().next() {
                s.asset_posters.insert(asset.id.clone(), first.clone());
            }
            s.clip_thumbs.insert(asset.id.clone(), strip);
        }
        if asset.has_audio && let Ok(wave) = genshorts_media::waveform(&asset.path, 100) {
            s.waveforms.insert(asset.id.clone(), wave);
        }
    }
    s.scene_rendered = true;
    s.selected_clips.clear();
    s.history = genshorts_core::History::new((*project).clone());
    // The model that edited the website's reels.
    s.settings.model = Some("claude-sonnet-5-6".into());
    if let Some(chat) = std::env::var_os("GENSHORTS_SCENE_CHAT").and_then(|p| std::fs::read_to_string(p).ok()) {
        s.messages.clear();
        for (i, part) in chat.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).enumerate() {
            let (role, text) = match (part.strip_prefix("> "), part.strip_prefix("- ")) {
                (Some(said), _) => (ChatRole::User, said),
                (_, Some(edit)) => (ChatRole::Tool { id: format!("t{i}"), label: edit.into(), ok: Some(true), undoable: true }, ""),
                _ => (ChatRole::Assistant, part),
            };
            s.messages.push(ChatMessage { id: i as u64 + 1, sent_to: None, role, text: text.into() });
        }
    }
}

/// Before the first edit, with what the user said still in the box.
fn scene_mine_start(s: &mut AppState) {
    scene_mine(s);
    let said = s.messages.iter().find(|m| matches!(m.role, ChatRole::User)).map(|m| m.text.clone());
    s.brief.about = rune::TextEdit::new(said.unwrap_or_default());
    s.messages.clear();
    s.brief.open = true;
    s.brief.length = Some(15);
}

/// Notes about moments, one of them about the title, and one being written about a part of the picture.
fn scene_mine_comments(s: &mut AppState) {
    scene_mine(s);
    let fps = f64::from(s.history.project().canvas.fps);
    let title = crate::comments::thing_at(s.history.project(), s.playhead, (0.5, 0.12));
    for (at, text, area) in [
        (s.playhead, "Title in yellow", title),
        ((4.0 * fps) as i64, "This shot is too long", None),
        ((7.5 * fps) as i64, "Make this label bigger", None),
    ] {
        let _ = s.history.apply("Comment", &[EditCommand::AddComment { at, text: text.into(), area }]);
    }
    s.comment_draft = Some(crate::comments::CommentDraft {
        at: s.playhead,
        text: rune::TextEdit::new("Too dark, make him brighter"),
        area: Some(genshorts_core::Area { x: 0.24, y: 0.26, w: 0.6, h: 0.6 }),
        pointing: None,
    });
}

/// The panel of the lowest video clip at the playhead, where its layout is chosen.
fn scene_mine_clip(s: &mut AppState) {
    scene_mine(s);
    let project = s.history.project();
    let here = |c: &&Clip| c.start <= s.playhead && s.playhead < c.start + c.duration;
    let video = |c: &&Clip| matches!(&c.content, ClipContent::Media { asset, .. } if project.asset(asset).is_some_and(|a| a.kind == AssetKind::Video));
    let clip = project.tracks.iter().flat_map(|t| t.clips.iter()).filter(here).find(video).map(|c| c.id.clone());
    s.selected_clips = clip.into_iter().collect();
    s.inspector_tab = InspectorTab::Clip;
    s.inspector_open = true;
}

fn scene_mine_style(s: &mut AppState) {
    scene_mine(s);
    s.my_styles.naming = Some(crate::captioning::all_selected("Travel reels"));
}

/// The start screen with that style saved and switched on.
fn scene_mine_start_style(s: &mut AppState) {
    scene_mine_start(s);
    let name = "Travel reels";
    s.my_styles.list = genshorts_core::MyStyle::of(name, s.history.project(), &[]).into_iter().collect();
    s.my_styles.loaded = true;
    s.settings.my_style = Some(name.into());
}

fn scene_mine_export(s: &mut AppState) {
    scene_mine(s);
    s.open_export();
}

fn scene_empty(s: &mut AppState) {
    s.scene_mode = true;
    s.open_empty_window = true;
    s.history = genshorts_core::History::new(Project::default());
    s.messages.clear();
    s.selected_clips.clear();
    s.detected_agents = fake_agents();
    use_claude(s);
}

fn scene_start(s: &mut AppState) {
    populate_rich_project(s);
    s.messages.clear();
    s.brief.open = true;
    s.brief.length = Some(30);
    s.brief.broll = s.history.project().assets.iter().filter(|a| a.id.contains("broll")).map(|a| a.path.clone()).collect();
    if let Some(id) = s.history.project().references.first().map(|r| r.id.clone()) {
        s.asset_posters.insert(id, synth_thumb(160, 90, [70, 30, 60], [240, 160, 90], 6));
    }
}

fn scene_comments(s: &mut AppState) {
    populate_rich_project(s);
    for (at, text) in [(45, "Start closer on my face"), (190, "This shot is too long"), (330, "Bigger title, and make it yellow")] {
        let _ = s.history.apply("Comment", &[genshorts_core::EditCommand::AddComment { at, text: text.into(), area: None }]);
    }
    s.comment_draft = Some(crate::comments::CommentDraft { at: s.playhead, text: rune::TextEdit::new("Music is too loud here"), ..Default::default() });
}

/// A comment being written about the title, beside one already saved about a part of the picture.
fn scene_comment_area(s: &mut AppState) {
    scene_comment_area_saved(s);
    s.comment_draft = Some(crate::comments::CommentDraft {
        at: s.playhead,
        text: rune::TextEdit::new("Bigger, and in yellow"),
        area: crate::comments::thing_at(s.history.project(), s.playhead, (0.5, 0.22)),
        pointing: None,
    });
}

fn scene_comment_area_saved(s: &mut AppState) {
    populate_rich_project(s);
    let face = genshorts_core::Area { x: 0.32, y: 0.33, w: 0.36, h: 0.22 };
    for (at, text, area) in [(30, "Start with the music", None), (s.playhead, "Move closer to my face", Some(face)), (190, "This shot is too long", None)] {
        let _ = s.history.apply("Comment", &[EditCommand::AddComment { at, text: text.into(), area }]);
    }
}

fn scene_questions(s: &mut AppState) {
    populate_rich_project(s);
    let asked = s.ask(&serde_json::json!([
        {"question": "Who is this reel for?", "options": [
            {"label": "First-time visitors", "description": "Explain the basics and keep the map shot"},
            {"label": "Food lovers", "description": "Open on the market and the coffee"}]},
        {"question": "Which shots must stay?", "several": true, "options": [
            {"label": "Temple gate"}, {"label": "Coffee pour"}, {"label": "Night street"}]}
    ]));
    debug_assert!(asked.is_ok());
    s.pick_option(0, 1);
    s.pick_option(1, 0);
}

fn scene_voices(s: &mut AppState) {
    populate_rich_project(s);
    s.voices.wanted = true;
}

fn scene_watching(s: &mut AppState) {
    populate_rich_project(s);
    s.watching = true;
}

fn scene_title_selected(s: &mut AppState) {
    populate_rich_project(s);
    s.select_clip("c_t1".into(), false);
}

fn scene_welcome(s: &mut AppState) {
    scene_empty(s);
    s.screen = Screen::Welcome;
}

/// A computer where nothing is installed but Cursor, signed out.
fn nothing_ready(s: &mut AppState) {
    for agent in &mut s.detected_agents {
        *agent = AgentInfo { path: None, version: None, models: vec![], signed_in: None, plan: None, ..agent.clone() };
    }
    let signed_out = AgentInfo {
        kind: AgentKind::Cursor,
        label: AgentKind::Cursor.label(),
        path: Some(PathBuf::from("/Users/demo/.local/bin/cursor-agent")),
        signed_in: Some(false),
        ..s.detected_agents[0].clone()
    };
    s.detected_agents.push(signed_out);
    s.detected_agents.sort_by_key(AgentInfo::place);
}

fn scene_connect_missing(s: &mut AppState) {
    scene_welcome(s);
    nothing_ready(s);
}

fn scene_connect_busy(s: &mut AppState) {
    scene_connect_missing(s);
    connecting(s);
}

fn connecting(s: &mut AppState) {
    use crate::connect::Doing;
    use genshorts_agent::install::Step;
    s.connect.show(AgentKind::Claude, Doing::Installing(Step::Downloading(121_000_000, 340_000_000)));
    s.connect.show(AgentKind::Codex, Doing::Installing(Step::Checking));
    s.connect.show(AgentKind::Cursor, Doing::LoggingIn { terminal: false });
}

fn scene_connect_failed(s: &mut AppState) {
    scene_connect_missing(s);
    let problems = [
        (AgentKind::Claude, "Couldn't install Claude Code: no internet connection."),
        (AgentKind::Gemini, "Gemini CLI needs Node.js, which isn't on this computer. Get it from nodejs.org, then try again."),
        (AgentKind::Cursor, "Couldn't log in to Cursor: it ended before you were logged in."),
    ];
    s.connect.problems.extend(problems.map(|(kind, why)| (kind, why.into())));
}

fn scene_connect_token(s: &mut AppState) {
    scene_connect_missing(s);
    s.type_token(AgentKind::Cursor);
    s.connect.field.replace_text("not-a-real-token-123");
}

fn scene_connect_ready(s: &mut AppState) {
    scene_welcome(s);
    tokens(s);
}

/// Claude has both and uses its sign-in, Codex lives on a token, OpenCode can't say.
fn tokens(s: &mut AppState) {
    s.settings.tokens = vec![(AgentKind::Claude, false), (AgentKind::Codex, true)];
    for agent in &mut s.detected_agents {
        match agent.kind {
            AgentKind::Codex => {
                agent.path = Some(PathBuf::from("/Users/demo/.local/bin/codex"));
                agent.signed_in = Some(false);
                agent.token = true;
                agent.models = vec![AgentModel::new("gpt-6", "GPT-6"), AgentModel::new("gpt-6-mini", "GPT-6 mini")];
            }
            AgentKind::OpenCode => agent.signed_in = None,
            _ => {}
        }
    }
    s.detected_agents.sort_by_key(AgentInfo::place);
}

fn picker_on(s: &mut AppState, kind: AgentKind) {
    s.open_picker();
    s.show_picker_tab(crate::ai::PickerTab::Agent(kind));
}

fn scene_picker_missing(s: &mut AppState) {
    populate_rich_project(s);
    picker_on(s, AgentKind::Codex);
}

fn scene_picker_busy(s: &mut AppState) {
    scene_picker_missing(s);
    connecting(s);
    picker_on(s, AgentKind::Codex);
    s.connect.show(AgentKind::Codex, crate::connect::Doing::Installing(genshorts_agent::install::Step::Downloading(64_000_000, 180_000_000)));
}

fn scene_picker_token(s: &mut AppState) {
    populate_rich_project(s);
    picker_on(s, AgentKind::OpenCode);
    s.type_token(AgentKind::OpenCode);
}

fn scene_picker_ready(s: &mut AppState) {
    populate_rich_project(s);
    tokens(s);
    picker_on(s, AgentKind::Claude);
}

pub fn scene_home(s: &mut AppState) {
    scene_empty(s);
    s.screen = Screen::Home;
    s.shelf.loaded = true;
    let now = std::time::SystemTime::now();
    for (i, (name, seconds, mins)) in
        [("Kyoto in 48 hours", 14.5, 4), ("Coffee launch", 28.0, 190), ("Untitled reel", 0.0, 3000)].iter().enumerate()
    {
        let path = PathBuf::from(format!("/Users/demo/Movies/Genshorts/{name}.genshorts"));
        let modified = now - std::time::Duration::from_secs(mins * 60);
        if *seconds > 0.0 {
            let picture = synth_preview_reel(180 + i as u32, 320);
            s.shelf.posters.insert(path.clone(), (modified, picture));
        }
        let clips = if *seconds > 0.0 { 5 } else { 0 };
        s.shelf.cards.push(ProjectCard { path, name: (*name).into(), modified, seconds: *seconds, clips });
    }
}

/// Three projects open: one being edited by its AI, one finished behind it.
fn scene_projects_open(s: &mut AppState) {
    populate_rich_project(s);
    s.agent_busy = true;
    let first = s.epoch;
    for name in ["Coffee launch", "Sunday market: a long walk through the old town"] {
        let project = genshorts_core::Project { name: name.into(), ..Default::default() };
        s.open_loaded_project(project, PathBuf::from(format!("/Users/demo/Movies/Genshorts/{name}.genshorts")));
        s.unseen = name == "Coffee launch";
    }
    s.show_desk(first);
}

fn scene_home_open(s: &mut AppState) {
    scene_projects_open(s);
    let front = s.settings.clone();
    scene_home(s);
    s.settings = front;
}

fn scene_delete_project(s: &mut AppState) {
    scene_home(s);
    s.shelf.deleting = s.shelf.cards.first().cloned();
}

fn scene_model_picker(s: &mut AppState) {
    populate_rich_project(s);
    if let Some(opencode) = s.detected_agents.iter_mut().find(|a| a.kind == AgentKind::OpenCode) {
        opencode.signed_in = None;
        let model = |group: &str, i: usize| AgentModel {
            group: Some(group.into()),
            ..AgentModel::new(format!("{group}/{i}"), format!("Model {i}"))
        };
        opencode.models = (1..=34).map(|i| model("OpenCode Go", i)).chain((1..=9).map(|i| model("OpenCode Zen", i))).collect();
    }
    s.settings.favorites.push((AgentKind::Claude, "claude-sonnet-5-6".into()));
    s.open_picker();
}

pub fn scene_editing(s: &mut AppState) {
    populate_rich_project(s);
    s.inspector_tab = InspectorTab::Style;
    s.inspector_open = true;
    s.selected_clips.clear();
}

pub fn scene_clip_selected(s: &mut AppState) {
    populate_rich_project(s);
    s.selected_clips = vec!["c1".into()];
    s.inspector_tab = InspectorTab::Clip;
    s.inspector_open = true;
    s.safe_areas = true;
}

fn scene_style(s: &mut AppState) {
    populate_rich_project(s);
    s.inspector_tab = InspectorTab::Style;
    s.inspector_open = true;
}

fn scene_my_style(s: &mut AppState) {
    scene_style(s);
    s.my_styles.naming = Some(crate::captioning::all_selected("My style"));
}

/// Two saved ones, the first switched on.
pub fn scene_my_style_start(s: &mut AppState) {
    scene_start(s);
    let of = |name: &str| genshorts_core::MyStyle::of(name, s.history.project(), &["Keep the music quieter".into(), "No emojis".into()]);
    let saved: Vec<_> = ["My style", "Travel reels"].into_iter().filter_map(|name| of(name).ok()).collect();
    s.my_styles.list = saved;
    s.my_styles.loaded = true;
    s.settings.my_style = Some("My style".into());
}

fn scene_my_style_by_hand(s: &mut AppState) {
    scene_my_style_start(s);
    let (styles, chosen) = (std::mem::take(&mut s.my_styles), s.settings.my_style.take());
    scene_empty(s);
    s.brief.open = false;
    (s.my_styles, s.settings.my_style, s.settings.by_hand) = (styles, chosen, true);
}

fn scene_my_style_delete(s: &mut AppState) {
    scene_my_style_start(s);
    s.my_styles.deleting = Some("My style".into());
}

fn scene_my_style_import(s: &mut AppState) {
    scene_my_style_start(s);
    let mut style = s.my_styles.list[0].clone();
    style.pack.font_files.clear();
    style.lessons = vec![
        "Keep the music quieter while someone is speaking.".into(),
        "No emojis in captions or titles.".into(),
        "Start with the strongest hook in the first two seconds.".into(),
        "Use a gentle zoom punch when a key number appears.".into(),
        "Keep titles near the top so they clear the person's face.".into(),
        "Prefer plain cuts over flashy transitions.".into(),
    ];
    s.my_styles.importing = Some(crate::my_style::PendingImport {
        style,
        fonts: vec![crate::my_style::FontToAdd {
            display_name: "Andale Mono.ttf".into(),
            families: vec!["Andale Mono".into()],
            ext: "ttf".into(),
            hash: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            bytes: Vec::new(),
        }],
        missing_fonts: vec!["Custom Headline".into()],
    });
}

fn scene_transcript(s: &mut AppState) {
    populate_rich_project(s);
    s.inspector_tab = InspectorTab::Captions;
    s.inspector_open = true;
    s.selected_word_range = Some(("a_talk".into(), 6, 9));
}

fn scene_new_chat(s: &mut AppState) {
    scene_editing(s);
    s.ending_chat = true;
}

fn scene_agent_working(s: &mut AppState) {
    populate_rich_project(s);
    s.agent_busy = true;
    s.messages.push(ChatMessage {
        id: 20,
        sent_to: Some("Opus 5.6 Medium".into()),
        role: ChatRole::User,
        text: "Tighten the intro to 12 seconds and add a zoom punch when I mention the camera.".into(),
    });
    s.messages.push(ChatMessage {
        id: 21,
        sent_to: None,
        role: ChatRole::Tool {
            id: "t-live".into(),
            label: "Inspecting talking-head pacing".into(),
            ok: None,
            undoable: false,
        },
        text: String::new(),
    });
    s.messages.push(ChatMessage {
        id: 22,
        sent_to: None,
        role: ChatRole::Assistant,
        text: "Trimming the opening pause and adding a subtle punch-in on **\"shot on a pocket camera\"** so the hook lands right away.".into(),
    });
}

fn scene_export_custom(s: &mut AppState) {
    scene_export_sheet(s);
    s.export.apply_preset(crate::state::ExportPreset::Custom);
}

fn scene_export_sheet(s: &mut AppState) {
    populate_rich_project(s);
    s.open_export();
}

/// Export window showing 3 findings and "and 2 more" (5 findings total).
fn scene_export_checks(s: &mut AppState) {
    populate_rich_project(s);
    let mut p = (**s.history.project()).clone();
    // 1. Hole on v1 between c2 (180..390) and c3 (420..555).
    if let Some(c3) = p.tracks[0].clips.get_mut(2) {
        c3.start = 420;
    }
    // 2. c2 runs past the end of shrine_walk (6.2 s, starts at 1.0 s).
    if let Some(c2) = p.tracks[0].clips.get_mut(1) {
        c2.duration = 210;
    }
    // 3. Music runs long past end of picture.
    if let Some(m1) = p.tracks[3].clips.get_mut(0) {
        m1.duration = 640;
    }
    // 4. Low caption y under phone buttons.
    p.style.caption.y = 0.90;
    // 5. Title near top edge.
    if let Some(t1) = p.tracks[2].clips.get_mut(0)
        && let ClipContent::Text { style, .. } = &mut t1.content
    {
        style.y = 0.06;
    }
    s.history = genshorts_core::History::new(p);
    s.open_export();
}

fn scene_exporting(s: &mut AppState) {
    populate_rich_project(s);
    s.export.open = true;
    s.export.phase = ExportPhase::Running;
    s.export.progress = 0.64;
}

/// With a downloaded song whose licence asks for its maker to be named.
fn scene_exported(s: &mut AppState) {
    populate_rich_project(s);
    s.export.open = true;
    s.export.phase = ExportPhase::Done;
    s.export.output_path = Some(PathBuf::from("/Users/me/Movies/Morning coffee.mp4"));
}

fn scene_dragging(s: &mut AppState) {
    populate_rich_project(s);
    // Simulate dragging `coffee_pour` (4.8s = 144 frames) from the media strip onto `v2` (Overlay),
    // snapped right to the end edge of `c_ov1` (frame 195) with the snap line and preview chip visible.
    let snap_frame = 195;
    let duration = 144;
    let ghost_x = (snap_frame as f64 * s.zoom_ppf) as f32;
    s.snap_line_frame = Some(snap_frame);
    s.timeline_drag = crate::state::TimelineDrag::AddAsset {
        asset_id: "a_broll2".into(),
        kind: AssetKind::Video,
        duration,
        name: "coffee_pour".into(),
        placement: Some(crate::state::DropPlacement::GhostClip {
            hovered_track: "v2".into(),
            effective_track: Some("v2".into()),
            frame: snap_frame,
            duration,
            label: "coffee_pour".into(),
            creates_track: false,
        }),
        preview_pos: Some([ghost_x + 56.0, 25.0]),
    };
}

fn scene_transitions(s: &mut AppState) {
    populate_rich_project(s);
    s.strip = crate::hand::Strip::Transitions;
    let _ = s.history.apply("split", &[EditCommand::Split { at: 90, clip: Some("c1".into()) }]);
    s.context_menu = Some(crate::state::ContextMenuState {
        kind: crate::state::ContextMenuKind::Cut("c2".into()),
        pos: [500.0, 712.0],
    });
}

fn scene_theme_menu(s: &mut AppState) {
    scene_editing(s);
    s.theme_menu_open = true;
}

fn scene_clip_menu(s: &mut AppState) {
    populate_rich_project(s);
    s.strip = crate::hand::Strip::Effects;
    s.context_menu = Some(crate::state::ContextMenuState {
        kind: crate::state::ContextMenuKind::Clip("c1".into()),
        pos: [420.0, 520.0],
    });
}

fn scene_zoomed_in(s: &mut AppState) {
    populate_rich_project(s);
    s.zoom_ppf = 9.0;
}

/// More audio tracks than fit under the video, each with something on it.
pub fn many_tracks(s: &mut AppState) {
    populate_rich_project(s);
    for i in 0..5 {
        let name = format!("Audio {}", i + 3);
        let track = s
            .history
            .apply("Add track", &[EditCommand::AddTrack { kind: TrackKind::Audio, name: Some(name), below: false }])
            .ok()
            .and_then(|done| done.first()?.created.first().cloned());
        let _ = s.history.apply("Add sound", &[EditCommand::AddClip {
            asset: "a_music".into(),
            track,
            at: Some(30 * i),
            source_in: 0.0,
            source_out: Some(4.0),
            fit: None,
        }]);
    }
}

pub fn populate_rich_project(s: &mut AppState) {
    s.scene_mode = true;
    s.open_empty_window = true;

    let talk_words = vec![
        ("We", 0.15, 0.32),
        ("spent", 0.34, 0.62),
        ("48", 0.65, 0.96),
        ("hours", 0.98, 1.32),
        ("filming", 1.35, 1.78),
        ("in", 1.80, 1.94),
        ("Kyoto", 1.96, 2.38),
        ("with", 2.42, 2.60),
        ("one", 2.62, 2.86),
        ("tiny", 2.88, 3.22),
        ("lens", 3.24, 3.60),
        ("and", 4.45, 4.62), // pause before "and"
        ("honestly", 4.65, 5.15),
        ("the", 5.20, 5.34),
        ("morning", 5.36, 5.82),
        ("light", 5.84, 6.24),
        ("changed", 6.27, 6.72),
        ("everything.", 6.74, 7.36),
        ("Here", 7.80, 8.04),
        ("is", 8.06, 8.20),
        ("the", 8.22, 8.36),
        ("exact", 8.38, 8.78),
        ("setup", 8.80, 9.20),
        ("I", 9.24, 9.36),
        ("packed.", 9.38, 9.95),
        ("Shot", 10.20, 10.48),
        ("on", 10.50, 10.66),
        ("a", 10.68, 10.78),
        ("pocket", 10.80, 11.24),
        ("camera", 11.26, 11.74),
        ("at", 11.78, 11.92),
        ("24", 11.94, 12.24),
        ("frames.", 12.26, 12.82),
    ]
    .into_iter()
    .map(|(text, start, end)| Word {
        text: text.into(),
        start,
        end,
    })
    .collect();

    let assets = vec![
        Asset {
            id: "a_talk".into(),
            path: PathBuf::from("/Users/demo/Movies/kyoto_intro.mp4"),
            name: "kyoto_intro".into(),
            kind: AssetKind::Video,
            duration: 13.5,
            width: 1080,
            height: 1920,
            fps: 30.0,
            has_audio: true,
            credit: None,
            transcript: Some(Transcript {
                locale: "en-US".into(),
                words: talk_words,
            }),
        },
        Asset {
            id: "a_broll1".into(),
            path: PathBuf::from("/Users/demo/Movies/shrine_walk.mp4"),
            name: "shrine_walk".into(),
            kind: AssetKind::Video,
            duration: 6.2,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: false,
            transcript: None, credit: None,
        },
        Asset {
            id: "a_broll2".into(),
            path: PathBuf::from("/Users/demo/Movies/coffee_pour.mov"),
            name: "coffee_pour".into(),
            kind: AssetKind::Video,
            duration: 4.8,
            width: 1080,
            height: 1920,
            fps: 60.0,
            has_audio: true,
            transcript: None, credit: None,
        },
        Asset {
            id: "a_music".into(),
            path: PathBuf::from("/Users/demo/Music/warm_tape.m4a"),
            name: "warm_tape".into(),
            kind: AssetKind::Audio,
            duration: 28.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            transcript: None, credit: Some("\"Slow Morning\" by UNIVERSFIELD (CC BY 4.0) https://freesound.org/people/UNIVERSFIELD/sounds/702866".into()),
        },
    ];

    let title_style = TextStyle {
        font: "Avenir Next".into(),
        weight: 800,
        size: 112.0,
        color: Rgba::WHITE,
        uppercase: true,
        letter_spacing: 2.0,
        line_height: 1.02,
        align: Align::Center,
        shadow_color: Rgba::parse("#00000088").unwrap_or(Rgba::BLACK),
        shadow_blur: 18.0,
        shadow_y: 6.0,
        x: 0.5,
        y: 0.22,
        max_width: 0.86,
        animation: TextAnimation::Pop,
        highlight: Highlight::None,
        ..TextStyle::default()
    };

    let v1 = Track {
        id: "v1".into(),
        name: "Video".into(),
        kind: TrackKind::Video,
        muted: false,
        hidden: false,
        locked: false,
        clips: vec![
            Clip {
                id: "c1".into(),
                start: 0,
                duration: 180,
                content: ClipContent::Media {
                    asset: "a_talk".into(),
                    source_in: 0.0,
                    speed: 1.0,
                    fit: Fit::Fill,
                },
                transform: Transform::default(),
                volume: 1.0,
                fade_in: 0,
                fade_out: 0,
                transition: None,
                motion: Motion::PunchIn,
                color: ColorAdjust {
                    contrast: 0.08,
                    temperature: 0.12,
                    ..ColorAdjust::default()
                },
                effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
            },
            Clip {
                id: "c2".into(),
                start: 180,
                duration: 120,
                content: ClipContent::Media {
                    asset: "a_broll1".into(),
                    source_in: 1.0,
                    speed: 1.0,
                    fit: Fit::BlurFit,
                },
                transform: Transform::default(),
                volume: 0.0,
                fade_in: 0,
                fade_out: 0,
                transition: Some(Transition {
                    kind: TransitionKind::Crossfade,
                    frames: 8,
                }),
                motion: Motion::ZoomIn,
                color: ColorAdjust::default(),
                effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
            },
            Clip {
                id: "c3".into(),
                start: 300,
                duration: 135,
                content: ClipContent::Media {
                    asset: "a_talk".into(),
                    source_in: 7.5,
                    speed: 1.0,
                    fit: Fit::Fill,
                },
                transform: Transform::default(),
                volume: 1.0,
                fade_in: 0,
                fade_out: 6,
                transition: Some(Transition {
                    kind: TransitionKind::Whip,
                    frames: 6,
                }),
                motion: Motion::None,
                color: ColorAdjust::default(),
                effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
            },
        ],
    };

    let v2 = Track {
        id: "v2".into(),
        name: "Overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        hidden: false,
        locked: false,
        clips: vec![Clip {
            id: "c_ov1".into(),
            start: 105,
            duration: 90,
            content: ClipContent::Media {
                asset: "a_broll2".into(),
                source_in: 0.5,
                speed: 1.0,
                fit: Fit::Fill,
            },
            transform: Transform {
                x: 0.24,
                y: -0.22,
                scale: 0.36,
                corner_radius: 0.06,
                ..Transform::default()
            },
            volume: 0.0,
            fade_in: 6,
            fade_out: 6,
            transition: None,
            motion: Motion::None,
            color: ColorAdjust::default(),
            effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        }],
    };

    let t1 = Track {
        id: "t1".into(),
        name: "Text".into(),
        kind: TrackKind::Text,
        muted: false,
        hidden: false,
        locked: false,
        clips: vec![
            Clip {
                id: "c_t1".into(),
                start: 6,
                duration: 96,
                content: ClipContent::Text {
                    text: "48 Hours in Kyoto".into(),
                    style: title_style.clone(),
                },
                transform: Transform::default(),
                volume: 0.0,
                fade_in: 6,
                fade_out: 6,
                transition: None,
                motion: Motion::None,
                color: ColorAdjust::default(),
                effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
            },
            Clip {
                id: "c_t2".into(),
                start: 306,
                duration: 110,
                content: ClipContent::Text {
                    text: "Pocket Camera Setup".into(),
                    style: title_style,
                },
                transform: Transform::default(),
                volume: 0.0,
                fade_in: 6,
                fade_out: 8,
                transition: None,
                motion: Motion::None,
                color: ColorAdjust::default(),
                effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
            },
        ],
    };

    let a1 = Track {
        id: "a1".into(),
        name: "Music".into(),
        kind: TrackKind::Audio,
        muted: false,
        hidden: false,
        locked: false,
        clips: vec![Clip {
            id: "c_m1".into(),
            start: 0,
            duration: 435,
            content: ClipContent::Media {
                asset: "a_music".into(),
                source_in: 0.0,
                speed: 1.0,
                fit: Fit::Fill,
            },
            transform: Transform::default(),
            volume: 0.24,
            fade_in: 12,
            fade_out: 30,
            transition: None,
            motion: Motion::None,
            color: ColorAdjust::default(),
            effects: Vec::new(), behind: false, duck: 0.0, glide: 0,
        }],
    };

    let style_pack = StylePack {
        name: "Editorial".into(),
        caption: TextStyle {
            font: "Avenir Next".into(),
            weight: 700,
            size: 74.0,
            color: Rgba::WHITE,
            highlight: Highlight::Color,
            highlight_color: Rgba::parse("#F5C451").unwrap_or(Rgba::WHITE),
            max_words: 4,
            y: 0.76,
            ..TextStyle::default()
        },
        title: TextStyle {
            font: "Georgia".into(),
            weight: 700,
            size: 118.0,
            y: 0.22,
            ..TextStyle::default()
        },
        grade: ColorAdjust {
            contrast: 0.08,
            saturation: 0.06,
            temperature: 0.14,
            vignette: 0.18,
            ..ColorAdjust::default()
        },
        transition: Some(TransitionKind::Crossfade),
        accent: Rgba::parse("#F5C451").unwrap_or(Rgba::WHITE),
        font_files: Vec::new(),
        music_volume: 0.24,
    };

    let project = Project {
        version: 1,
        name: "Kyoto 48h Reel".into(),
        canvas: Canvas {
            width: 1080,
            height: 1920,
            fps: 30,
            background: Rgba::BLACK,
        },
        assets,
        tracks: vec![v1, v2, t1, a1],
        style: style_pack,
        captions: CaptionSettings { enabled: true },
        comments: Vec::new(),
        references: vec![StyleReference {
            id: "r1".into(),
            path: Some(PathBuf::from("/Users/demo/Pictures/ref_grade.png")),
            note: "Warm filmic shadows, crisp yellow word highlight".into(),
        }],
        next_id: 20,
    };

    let name = project.name.clone();
    s.history = genshorts_core::History::new(project);
    s.project_path = Some(PathBuf::from("/Users/demo/Movies/Genshorts/Kyoto 48h Reel.genshorts"));
    s.rename_edit = rune::TextEdit::new(&name);
    s.export = crate::state::ExportState::new(&name);
    s.playhead = 62;
    s.zoom_ppf = 1.95;
    s.scroll_frame = 0.0;
    s.last_saved_text = Some("Saved just now".into());

    // Populate visual presets if core crate hasn't implemented StylePack::presets() yet.

    s.fonts = vec![
        FontInfo { family: "Avenir Next".into(), weights: vec![400, 500, 600, 700, 800] },
        FontInfo { family: "Helvetica Neue".into(), weights: vec![300, 400, 500, 700] },
        FontInfo { family: "Georgia".into(), weights: vec![400, 700] },
        FontInfo { family: "Futura".into(), weights: vec![500, 700] },
        FontInfo { family: "SF Pro Display".into(), weights: vec![400, 600, 700] },
        FontInfo { family: "Menlo".into(), weights: vec![400, 700] },
    ];

    s.detected_agents = fake_agents();
    use_claude(s);

    s.next_msg_id = 100;
    s.messages = vec![
        ChatMessage {
            id: 1,
            sent_to: None,
            role: ChatRole::User,
            text: "Cut the long pause at the start, add warm editorial captions, and drop the shrine B-roll over the middle.".into(),
        },
        ChatMessage {
            id: 2,
            sent_to: None,
            role: ChatRole::Tool {
                id: "t1".into(),
                label: "Cut 1 pause, 0.9 s shorter".into(),
                ok: Some(true),
                undoable: true,
            },
            text: String::new(),
        },
        ChatMessage {
            id: 3,
            sent_to: None,
            role: ChatRole::Tool {
                id: "t2".into(),
                label: "Placed shrine_walk with BlurFit at 00:06".into(),
                ok: Some(true),
                undoable: true,
            },
            text: String::new(),
        },
        ChatMessage {
            id: 4,
            sent_to: None,
            role: ChatRole::Tool {
                id: "t3".into(),
                label: "Applied Editorial style preset".into(),
                ok: Some(true),
                undoable: true,
            },
            text: String::new(),
        },
        ChatMessage {
            id: 5,
            sent_to: None,
            role: ChatRole::Assistant,
            text: "Done. The reel runs **14.5 seconds** with a warm contrast grade and yellow word-by-word captions.\n\n- Added a subtle punch-in on the opening shot\n- Ducking `warm_tape` to **24%** under your voice\n- Used *BlurFit* for the wide shrine clip so nothing crops awkwardly".into(),
        },
    ];

    // Generate synthetic gradient thumbnails & waveforms so scenes look vivid without real decoding.
    s.asset_posters.insert("a_talk".into(), synth_thumb(160, 90, [52, 62, 78], [188, 128, 88], 1));
    s.asset_posters.insert("a_broll1".into(), synth_thumb(160, 90, [34, 64, 58], [218, 146, 92], 2));
    s.asset_posters.insert("a_broll2".into(), synth_thumb(160, 90, [64, 42, 34], [198, 152, 108], 3));
    s.asset_posters.insert("a_music".into(), synth_thumb(160, 90, [26, 48, 42], [72, 134, 106], 4));

    s.clip_thumbs.insert(
        "a_talk".into(),
        (0..8)
            .map(|i| Some(synth_thumb(96, 54, [48 + i * 3, 56 + i * 2, 74], [176, 122 - i * 4, 86 + i * 5], i as u32 + 10)))
            .collect(),
    );
    s.clip_thumbs.insert(
        "a_broll1".into(),
        (0..6)
            .map(|i| Some(synth_thumb(96, 54, [28, 56 + i * 4, 52 + i * 3], [214 - i * 6, 136 + i * 5, 84], i as u32 + 30)))
            .collect(),
    );
    s.clip_thumbs.insert(
        "a_broll2".into(),
        (0..5)
            .map(|i| Some(synth_thumb(96, 54, [62, 38 + i * 3, 30], [188, 138 + i * 4, 96], i as u32 + 50)))
            .collect(),
    );

    let wave: Vec<f32> = (0..180)
        .map(|i| {
            let t = i as f32 * 0.23;
            let env = if (i > 48 && i < 60) || (i > 110 && i < 118) {
                0.08
            } else {
                0.78
            };
            ((t.sin().abs() * 0.55 + (t * 2.7).cos().abs() * 0.35 + 0.1) * env).clamp(0.05, 0.96)
        })
        .collect();
    s.waveforms.insert("a_talk".into(), wave.clone());
    let music_wave: Vec<f32> = (0..220)
        .map(|i| {
            let t = i as f32 * 0.31;
            let fade_in = (i as f32 / 14.0).min(1.0);
            let fade_out = ((220 - i) as f32 / 24.0).min(1.0);
            ((0.28 + 0.52 * (t.sin().abs() * 0.6 + (t * 1.9).sin().abs() * 0.4)) * fade_in * fade_out)
                .clamp(0.04, 0.85)
        })
        .collect();
    s.waveforms.insert("a_music".into(), music_wave);

    // Rich vertical preview composite image so headless snapshots show a believable edited reel frame.
    s.preview_composite = Some(synth_preview_reel(360, 640));
}

fn use_claude(s: &mut AppState) {
    s.settings.agent = Some(AgentKind::Claude);
    s.settings.model = Some("claude-opus-5-6".into());
    s.settings.effort = Some("medium".into());
}

pub fn fake_agents() -> Vec<AgentInfo> {
    let efforts = |ids: &[&str], base: Option<&str>| -> Vec<AgentEffort> {
        ids.iter()
            .map(|id| AgentEffort { id: (*id).into(), model: base.map(|b| format!("{b}-{id}")) })
            .collect()
    };
    let claude = |id: &str, label: &str, older| AgentModel {
        efforts: efforts(&["low", "medium", "high", "xhigh", "max"], None),
        older,
        ..AgentModel::new(id, label)
    };
    let missing = |kind, label, setup_hint| AgentInfo {
        kind, label, path: None, checked: true, version: None, models: vec![], signed_in: None, token: false, plan: None, setup_hint,
    };
    vec![
        AgentInfo {
            path: Some(PathBuf::from("/opt/homebrew/bin/claude")),
            version: Some("2.1.358 (Claude Code)".into()),
            models: vec![
                claude("claude-opus-5-6", "Opus 5.6", false),
                claude("claude-sonnet-5-6", "Sonnet 5.6", false),
                claude("claude-fable-5-2", "Fable 5.2", false),
                claude("claude-haiku-5-5", "Haiku 5.5", false),
                claude("claude-opus-5-5", "Opus 5.5", true),
            ],
            signed_in: Some(true),
            plan: Some("Claude Pro".into()),
            ..missing(AgentKind::Claude, "Claude Code", "Install Claude Code and run `claude` in Terminal to sign in.")
        },
        AgentInfo {
            path: Some(PathBuf::from("/opt/homebrew/bin/agy")),
            version: Some("1.6.6".into()),
            models: vec![AgentModel {
                efforts: efforts(&["low", "high"], Some("gemini-helium")),
                ..AgentModel::new("gemini-helium", "Gemini Helium")
            }],
            signed_in: Some(true),
            ..missing(AgentKind::Antigravity, "Antigravity", "Install Antigravity CLI and run `agy login` in Terminal.")
        },
        AgentInfo {
            path: Some(PathBuf::from("/opt/homebrew/bin/opencode")),
            version: Some("2.6.7".into()),
            signed_in: Some(false),
            ..missing(AgentKind::OpenCode, "OpenCode", "Install OpenCode and run `opencode auth login`.")
        },
        missing(AgentKind::Codex, "Codex", "Install Codex CLI (`npm i -g @openai/codex`) and run `codex login`."),
        missing(AgentKind::Gemini, "Gemini CLI", "Install Gemini CLI (`npm i -g @google/gemini-cli`) and run `gemini` to sign in."),
    ]
}

fn synth_thumb(w: u32, h: u32, a: [u8; 3], b: [u8; 3], seed: u32) -> Pixels {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let fy = y as f32 / (h.max(1) as f32);
        for x in 0..w {
            let fx = x as f32 / (w.max(1) as f32);
            let wave = ((fx * 3.1 + seed as f32 * 0.7).sin() * 0.5 + 0.5) * 0.25;
            let t = (fy * 0.65 + fx * 0.35 + wave * 0.3).clamp(0.0, 1.0);
            // Soft silhouette horizon band so thumbnails read like video frames, not flat boxes.
            let horizon = ((fy - (0.58 + (fx * 2.4 + seed as f32).sin() * 0.08)) * 12.0)
                .clamp(-1.0, 1.0);
            let shade = if horizon > 0.0 { 0.72 } else { 1.0 };
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = ((a[0] as f32 * (1.0 - t) + b[0] as f32 * t) * shade).clamp(0.0, 255.0) as u8;
            rgba[i + 1] = ((a[1] as f32 * (1.0 - t) + b[1] as f32 * t) * shade).clamp(0.0, 255.0) as u8;
            rgba[i + 2] = ((a[2] as f32 * (1.0 - t) + b[2] as f32 * t) * shade).clamp(0.0, 255.0) as u8;
            rgba[i + 3] = 255;
        }
    }
    Pixels::from_rgba(w, h, rgba)
}

fn synth_preview_reel(w: u32, h: u32) -> Pixels {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            // Warm dusk sky over temple-street shadows (looks like a graded film frame).
            let dx = fx - 0.50;
            let dy = fy - 0.36;
            let glow = (-(dx * dx * 3.8 + dy * dy * 2.8)).exp();
            let mut r = 24.0 + fy * 34.0 + glow * 165.0;
            let mut g = 28.0 + fy * 24.0 + glow * 108.0;
            let mut b = 42.0 + (1.0 - fy) * 34.0 + glow * 72.0;

            // Soft distant roofline mist
            let mist = (-(fy - 0.62).powi(2) * 38.0).exp();
            r += mist * 28.0;
            g += mist * 18.0;
            b += mist * 14.0;

            // Soft person silhouette (talking head composition) blending smoothly to foreground
            let head_d = ((fx - 0.5) / 0.145).powi(2) + ((fy - 0.435) / 0.105).powi(2);
            let body_d = ((fx - 0.5) / 0.34).powi(2) + ((fy - 0.72) / 0.28).powi(2);
            let edge = head_d.min(body_d);
            if edge < 1.0 {
                let rim = ((edge - 0.70) / 0.30).clamp(0.0, 1.0);
                let alpha = (1.0 - (edge - 0.88).max(0.0) / 0.12).clamp(0.0, 1.0);
                let sr = 20.0 + rim * 110.0;
                let sg = 20.0 + rim * 76.0;
                let sb = 26.0 + rim * 54.0;
                r = r * (1.0 - alpha) + sr * alpha;
                g = g * (1.0 - alpha) + sg * alpha;
                b = b * (1.0 - alpha) + sb * alpha;
            }

            // Soft foreground bottom fade for crisp caption legibility
            let lower_fade = ((fy - 0.62) / 0.38).clamp(0.0, 1.0);
            let fade_mul = 1.0 - lower_fade * 0.48;
            r *= fade_mul;
            g *= fade_mul;
            b *= fade_mul;

            // Subtle vignette
            let vx = (fx - 0.5) * 2.0;
            let vy = (fy - 0.5) * 2.0;
            let vig = (1.0 - (vx * vx * 0.24 + vy * vy * 0.28)).clamp(0.45, 1.0);
            r *= vig;
            g *= vig;
            b *= vig;

            let i = ((y * w + x) * 4) as usize;
            rgba[i] = r.clamp(0.0, 255.0) as u8;
            rgba[i + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[i + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[i + 3] = 255;
        }
    }
    Pixels::from_rgba(w, h, rgba)
}

fn scene_missing_files(s: &mut AppState) {
    scene_editing(s);
    let ids: Vec<_> = s.history.project().assets.iter().take(2).map(|a| a.id.clone()).collect();
    s.missing = ids.into_iter().collect();
    s.files.missing_open = true;
    s.files.missing_error = Some("That file is 3 s, but this project uses up to 8.5 s of it.".into());
}

fn scene_earlier_versions(s: &mut AppState) {
    scene_editing(s);
    s.project_path = Some(PathBuf::from("/Users/alex/Movies/Genshorts/Kyoto walk.genshorts"));
    s.files.versions_open = true;
    s.files.versions = vec![
        crate::files::VersionEntry {
            path: PathBuf::from("/tmp/v1.genshorts"),
            millis: 1,
            when: "Today 14:20".into(),
            seconds: 42.0,
            clips: 8,
            bytes: 12_400,
        },
        crate::files::VersionEntry {
            path: PathBuf::from("/tmp/v2.genshorts"),
            millis: 2,
            when: "Today 13:55".into(),
            seconds: 38.0,
            clips: 7,
            bytes: 11_800,
        },
        crate::files::VersionEntry {
            path: PathBuf::from("/tmp/v3.genshorts"),
            millis: 3,
            when: "Yesterday 18:05".into(),
            seconds: 21.0,
            clips: 4,
            bytes: 8_200,
        },
    ];
}

fn scene_earlier_versions_busy(s: &mut AppState) {
    scene_earlier_versions(s);
    s.agent_busy = true;
}

fn scene_copy_project(s: &mut AppState) {
    scene_editing(s);
    s.files.copy_open = true;
    s.files.copy_dest = Some(PathBuf::from("/Users/alex/Desktop"));
}

fn scene_copy_project_progress(s: &mut AppState) {
    scene_copy_project(s);
    s.files.copy_running = true;
    s.files.copy_progress = 0.62;
    s.files.copy_status = "Copying 3 of 5…".into();
}

fn scene_cut_mark(s: &mut AppState) {
    scene_editing(s);
    let _ = s.apply_edit("Cut pause", &[EditCommand::CutRange { start: 30, end: 72 }]);
    s.zoom_ppf = 2.6;
}

fn scene_cut_popover(s: &mut AppState) {
    scene_cut_mark(s);
    s.settings.theme = crate::theme::Theme::Light;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
    if let Some(cut) = genshorts_core::removed_cuts(s.history.project()).into_iter().find(|c| c.track == "v1") {
        s.cut_popover = Some(crate::state::CutPopover {
            left_clip: cut.left_clip,
            right_clip: cut.right_clip,
            pos: [240.0, 706.0],
        });
    }
}

fn scene_cut_popover_dark(s: &mut AppState) {
    scene_cut_popover(s);
    s.settings.theme = crate::theme::Theme::Dark;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
}

fn scene_update_notice(s: &mut AppState) {
    scene_editing(s);
    s.agent_busy = false;
    s.update_notice = Some(crate::updates::UpdateNotice {
        version: "0.5.0".into(),
        url: "https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0".into(),
    });
}

fn scene_update_setting(s: &mut AppState) {
    scene_editing(s);
    s.theme_menu_open = true;
}

fn scene_box_select(s: &mut AppState) {
    scene_editing(s);
    s.zoom_ppf = 1.6;
    let start = [110.0, 34.0];
    let current = [520.0, 128.0];
    s.selected_clips = crate::views::timeline::compute_box_selected_clips(
        s.shown(),
        s.scroll_frame,
        s.zoom_ppf,
        start,
        current,
    );
    s.box_select = Some(crate::state::BoxSelect {
        start,
        current,
        base: Vec::new(),
        additive: false,
        active: true,
    });
}

fn scene_library(s: &mut AppState) {
    use crate::library::{Item, Origin};
    use std::time::{Duration, SystemTime};
    s.scene_mode = true;
    s.screen = Screen::Library;
    s.in_library = true;
    s.library.loaded = true;
    s.library.marks_loaded = true;
    s.library.marks.folders = vec!["Hooks".into(), "B-roll".into(), "Music".into()];
    let now = SystemTime::now();
    struct Sample {
        id: &'static str,
        name: &'static str,
        kind: AssetKind,
        origin: Origin,
        folder: Option<&'static str>,
        seconds: Option<f64>,
        used_in: &'static [&'static str],
        c0: [u8; 3],
        c1: [u8; 3],
    }
    let specs = [
        Sample { id: "a000000001", name: "Morning coffee pour", kind: AssetKind::Video, origin: Origin::Footage, folder: Some("Hooks"), seconds: Some(14.2), used_in: &["Sunday Market", "Morning Routine"], c0: [0x2b, 0x3a, 0x55], c1: [0xc4, 0x86, 0x58] },
        Sample { id: "a000000002", name: "Kyoto rain walk", kind: AssetKind::Video, origin: Origin::YouTube, folder: Some("B-roll"), seconds: Some(61.0), used_in: &["Travel Diary"], c0: [0x1c, 0x3d, 0x47], c1: [0x58, 0x8f, 0x99] },
        Sample { id: "a000000003", name: "Lo-fi rainy beat", kind: AssetKind::Audio, origin: Origin::Sound, folder: Some("Music"), seconds: Some(92.0), used_in: &["Sunday Market"], c0: [0x1f, 0x3c, 0x30], c1: [0x3d, 0x73, 0x5b] },
        Sample { id: "a000000004", name: "Subtle whoosh", kind: AssetKind::Audio, origin: Origin::Sound, folder: Some("Music"), seconds: Some(1.4), used_in: &[], c0: [0x23, 0x3c, 0x34], c1: [0x4f, 0x7e, 0x6a] },
        Sample { id: "a000000005", name: "Subscribe badge", kind: AssetKind::Image, origin: Origin::Graphic, folder: None, seconds: None, used_in: &["Sunday Market"], c0: [0x33, 0x26, 0x4d], c1: [0x82, 0x5c, 0xb8] },
        Sample { id: "a000000006", name: "Jaipur skyline map", kind: AssetKind::Image, origin: Origin::Graphic, folder: Some("B-roll"), seconds: None, used_in: &[], c0: [0x20, 0x32, 0x4d], c1: [0x50, 0x85, 0xc2] },
        Sample { id: "a000000007", name: "Phone night shot", kind: AssetKind::Video, origin: Origin::Footage, folder: None, seconds: Some(28.5), used_in: &[], c0: [0x1c, 0x1e, 0x2b], c1: [0x5c, 0x66, 0x99] },
        Sample { id: "a000000008", name: "Studio desk close-up", kind: AssetKind::Video, origin: Origin::Footage, folder: Some("Hooks"), seconds: Some(8.0), used_in: &["Desk Setup"], c0: [0x3b, 0x2f, 0x2c], c1: [0x99, 0x76, 0x61] },
    ];
    s.library.items.clear();
    s.library.pictures.clear();
    for (i, sample) in specs.iter().enumerate() {
        let Sample { id, name, kind, origin, folder, seconds, used_in, c0, c1 } = *sample;
        let modified = now - Duration::from_secs(i as u64 * 3600 * 6);
        let ext = match kind {
            AssetKind::Video => "mp4",
            AssetKind::Image => "png",
            AssetKind::Audio => "wav",
        };
        s.library.items.push(Item {
            id: id.into(),
            path: PathBuf::from(format!("/Library/Sample/{name}.{ext}")),
            name: name.into(),
            kind,
            origin,
            folder: folder.map(str::to_string),
            size: (i as u64 + 1) * 3 * 1_048_576,
            modified,
            seconds,
            used_in: used_in.iter().map(|p| (*p).to_string()).collect(),
            credit: None,
        });
        if kind != AssetKind::Audio {
            s.library.pictures.insert(id.into(), (modified, synth_thumb(240, 156, c0, c1, i as u32 + 1)));
        }
    }
}

fn scene_library_chosen(s: &mut AppState) {
    scene_library(s);
    s.library.chosen.insert("a000000001".into());
}

fn scene_library_delete(s: &mut AppState) {
    scene_library(s);
    s.library.chosen.insert("a000000001".into());
    s.library.chosen.insert("a000000002".into());
    s.library_ask_delete(vec!["a000000001".into(), "a000000002".into()], None);
}

fn scene_library_chat(s: &mut AppState) {
    scene_library(s);
    s.detected_agents = fake_agents();
    s.settings.agent = Some(AgentKind::Claude);
    let say = |s: &mut AppState, role, text: &str| {
        let id = s.next_msg_id;
        s.next_msg_id += 1;
        s.messages.push(ChatMessage { id, role, text: text.into(), sent_to: None });
    };
    let done = |label: &str| ChatRole::Tool { id: label.into(), label: label.into(), ok: Some(true), undoable: false };
    say(s, ChatRole::User, "Sort everything into folders and tell me what I can delete");
    say(s, done("Looked through the files"), "");
    say(s, done("Arranged the files"), "");
    say(s, ChatRole::Assistant, "Sorted into **Hooks**, **B-roll** and **Music**. Three files aren't used in any project: *Subtle whoosh*, *Jaipur skyline map* and *Phone night shot*. Shall I ask to delete them?");
}

fn scene_library_use(s: &mut AppState) {
    scene_projects_open(s);
    s.show_library_desk();
    scene_library(s);
    s.detected_agents = fake_agents();
    s.settings.agent = Some(AgentKind::Claude);
    s.library.chosen.insert("a000000001".into());
    s.library.use_menu_open = true;
}

fn scene_library_use_light(s: &mut AppState) {
    scene_library_use(s);
    s.settings.theme = crate::theme::Theme::Light;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
}

fn scene_skills(s: &mut AppState) {
    scene_editing(s);
    s.open_extras();
    s.extras.tab = crate::servers::ExtrasTab::Skills;
    s.skills.list.push(crate::skills::Skill {
        slug: "coffee-shop-promo".into(),
        name: "Coffee shop promo".into(),
        description: "Fast vertical promo cuts with warm morning pacing, steam close-ups, and clean menu callouts.".into(),
        on: true,
        built_in: false,
        files: vec!["examples.md".into(), "hooks.txt".into()],
        dir: None,
    });
    s.skills.list.push(crate::skills::Skill {
        slug: "podcast-clips".into(),
        name: "Podcast clips".into(),
        description: "Trim long interviews down to one punchy takeaway with balanced voices and clear captions.".into(),
        on: false,
        built_in: false,
        files: Vec::new(),
        dir: None,
    });
    s.skills.notice = Some("Left out 2 files: Genshorts only reads a skill's text".into());
}

fn scene_servers(s: &mut AppState) {
    scene_editing(s);
    s.open_extras();
    s.extras.tab = crate::servers::ExtrasTab::Tools;
    s.extras.servers = vec![
        crate::servers::Server {
            name: "Stock media".into(),
            on: true,
            how: crate::servers::ServerHow::Program {
                command: "npx".into(),
                args: vec!["-y".into(), "stock-media-mcp".into()],
                env_names: vec!["API_KEY".into()],
            },
        },
        crate::servers::Server {
            name: "Caption helper".into(),
            on: true,
            how: crate::servers::ServerHow::Web {
                url: "https://captions.example.com/mcp".into(),
                header_name: "Authorization".into(),
            },
        },
        crate::servers::Server {
            name: "Old local tool".into(),
            on: false,
            how: crate::servers::ServerHow::Program {
                command: "my-tool".into(),
                args: vec!["--stdio".into()],
                env_names: Vec::new(),
            },
        },
    ];
    s.extras.statuses.insert("Stock media".into(), crate::servers::ServerStatus::Ready(12));
    s.extras.statuses.insert(
        "Caption helper".into(),
        crate::servers::ServerStatus::Error("Couldn't start: This server needs you to sign in in a browser first.".into()),
    );
}

fn scene_server_add(s: &mut AppState) {
    scene_servers(s);
    let mut form = crate::servers::ServerForm::new();
    form.name = rune::TextEdit::new("Stock media");
    form.command = rune::TextEdit::new("npx -y stock-media-mcp");
    form.env_rows.push(crate::servers::SecretField {
        name: rune::TextEdit::new("API_KEY"),
        value: rune::TextEdit::new("fake-secret-value-123"),
        saved: false,
    });
    s.extras.form = Some(form);
}

fn scene_skills_light(s: &mut AppState) {
    scene_skills(s);
    s.settings.theme = crate::theme::Theme::Light;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
}

fn scene_servers_light(s: &mut AppState) {
    scene_servers(s);
    s.settings.theme = crate::theme::Theme::Light;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
}

fn scene_server_add_light(s: &mut AppState) {
    scene_server_add(s);
    s.settings.theme = crate::theme::Theme::Light;
    s.theme = crate::theme::genshorts_theme(s.settings.theme);
}
