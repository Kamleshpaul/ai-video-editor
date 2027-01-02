//! Several projects open at once.

use crate::jobs::{JobBridge, JobEvent, ToolRequest};
use crate::projects::Screen;
use crate::scenes;
use crate::state::{AppState, ExportPhase};
use genshorts_agent::{AgentEvent, ToolReply};
use genshorts_core::{EditCommand, Project};
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("genshorts-desks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A and then B, open at once, with B in front.
fn two(dir: &std::path::Path) -> (AppState, u64, u64) {
    let mut s = AppState::new(Vec::new());
    s.jobs = Some(JobBridge::new());
    for name in ["A", "B"] {
        let project = Project { name: name.into(), ..Project::default() };
        s.open_loaded_project(project, dir.join(format!("{name}.genshorts")));
    }
    let ids: Vec<u64> = s.tabs().iter().map(|t| t.desk).collect();
    (s, ids[0], ids[1])
}

fn names(s: &AppState) -> Vec<String> {
    s.tabs().into_iter().map(|t| t.name).collect()
}

fn title(s: &AppState, desk: u64) -> Receiver<ToolReply> {
    let (reply_tx, rx) = channel();
    let arguments = json!({ "label": "Name it", "edits": [{ "op": "rename", "name": "Named by its AI" }] });
    s.jobs.as_ref().unwrap().sender.for_epoch(desk).send(JobEvent::ToolCall(ToolRequest { name: "edit_timeline".into(), arguments, reply_tx }));
    rx
}

#[test]
fn an_ai_goes_on_in_its_own_project_out_of_sight() {
    let dir = temp("ai");
    let (mut s, a, b) = two(&dir);
    assert_eq!(names(&s), ["A", "B"], "the empty one that was there made room");
    s.with_desk(a, |s| s.agent_busy = true).unwrap();
    assert!(s.tabs()[0].busy && !s.tabs()[1].busy);

    let reply = title(&s, a);
    s.poll(1.0);
    assert!(!reply.try_recv().unwrap().is_error);
    assert_eq!(names(&s), ["Named by its AI", "B"]);
    assert!(s.desks_due().is_some());
    assert!(s.epoch == b && s.history.undo_label().is_none() && s.messages.is_empty());

    // It is saved without anyone looking at it, and its tab says when it is done.
    let sender = s.jobs_sender().unwrap();
    sender.for_epoch(a).send(JobEvent::AgentEvent(AgentEvent::Finished));
    s.poll(2.0);
    assert!(s.tabs()[0].unseen && !s.tabs()[0].busy);
    s.poll(60.0);
    assert!(s.desks_due().is_none());
    crate::jobs::finish(Duration::from_secs(5));
    assert_eq!(Project::load(&dir.join("A.genshorts")).unwrap().name, "Named by its AI");

    s.show_desk(a);
    assert!(!s.tabs()[0].unseen && s.tabs()[0].front);
    assert!(s.undo().is_some(), "its steps are still there");
    assert_eq!(names(&s), ["A", "B"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_edit_that_waited_for_a_drag_is_made_when_its_project_is_put_aside() {
    let dir = temp("drag");
    let (mut s, _, b) = two(&dir);
    s.agent_busy = true;
    s.holding_slider = Some(String::new());
    let reply = title(&s, b);
    s.poll(1.0);
    assert!(reply.try_recv().is_err(), "the person holds a slider");
    s.show_desk_number(1);
    s.poll(1.1);
    s.poll(1.5);
    assert!(!reply.try_recv().unwrap().is_error);
    assert_eq!(names(&s), ["A", "Named by its AI"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_export_goes_on_while_another_project_is_edited() {
    let dir = temp("export");
    let (mut s, a, _) = two(&dir);
    s.show_desk(a);
    s.export.phase = ExportPhase::Running;
    let from_a = s.jobs_sender().unwrap();
    s.new_project();
    from_a.send(JobEvent::ExportProgress(0.5));
    s.poll(1.0);
    assert_eq!((s.export.phase == ExportPhase::Running, s.export.progress), (false, 0.0));
    assert!(!s.may_close(), "quitting would stop it");
    from_a.send(JobEvent::ExportDone(Ok("/nowhere/a.mp4".into())));
    s.poll(2.0);
    assert!(s.toasts.iter().any(|t| t.message == "A: The video is ready" && t.show_path.is_some()));
    assert_eq!(s.with_desk(a, |s| s.export.progress), Some(1.0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_asks_when_something_is_at_work_and_shows_what_is_beside_it() {
    let dir = temp("close");
    let (mut s, a, b) = two(&dir);
    s.agent_busy = true;
    let late = s.jobs_sender().unwrap();
    s.close_desk(b);
    assert_eq!((s.closing_desk, names(&s).len()), (Some(b), 2), "it asks first");
    s.close_desk_now(b);
    assert_eq!((names(&s), s.epoch, s.agent_busy), (vec!["A".to_string()], a, false));

    // What B's AI still says reaches nobody.
    s.agent_busy = true;
    let reply = title(&s, b);
    late.send(JobEvent::AgentEvent(AgentEvent::Text("late".into())));
    s.poll(1.0);
    assert!(reply.try_recv().unwrap().is_error);
    assert!(s.messages.is_empty() && names(&s) == ["A"]);

    s.agent_busy = false;
    s.apply_edit("Rename", &[EditCommand::Rename { name: "A at last".into() }]).unwrap();
    s.close_desk(a);
    assert!(s.tabs().is_empty() && s.screen == Screen::Home);
    crate::jobs::finish(Duration::from_secs(5));
    assert_eq!(Project::load(&dir.join("A.genshorts")).unwrap().name, "A at last");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn home_keeps_them_open_and_a_deleted_one_is_gone() {
    let dir = temp("home");
    let (mut s, a, b) = two(&dir);
    s.go_home();
    assert_eq!((s.screen, names(&s).len()), (Screen::Home, 2));
    assert!(s.tabs().iter().all(|t| !t.front));
    // Its card leads back to the tab, not to a second copy from the disk.
    s.open_project_file(dir.join("A.genshorts"));
    assert_eq!((s.screen, s.epoch), (Screen::Editor, a));
    s.go_home();
    s.apply_edit("Rename", &[EditCommand::Rename { name: "Not saved yet".into() }]).unwrap();
    // No jobs: nothing may reach the real Trash.
    let jobs = s.jobs.take();
    let card = crate::jobs::ProjectCard { path: dir.join("A.genshorts"), name: "A".into(), modified: std::time::SystemTime::now(), seconds: 0.0, clips: 0 };
    s.trash_project(card);
    s.jobs = jobs;
    assert_eq!((names(&s), s.epoch, s.screen), (vec!["B".to_string()], b, Screen::Home));
    crate::jobs::finish(Duration::from_secs(5));
    assert!(!dir.join("A.genshorts").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_new_project_nobody_touched_makes_room() {
    let dir = temp("room");
    let (mut s, _, _) = two(&dir);
    s.new_project();
    s.new_project();
    assert_eq!(names(&s).len(), 3);
    s.composer = rune::TextEdit::new("an idea");
    s.open_loaded_project(Project { name: "C".into(), ..Project::default() }, dir.join("C.genshorts"));
    assert_eq!(names(&s).len(), 4, "words in it are worth keeping");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tabs_are_chosen_and_closed_by_hand() {
    let scene = scenes::SCENES.iter().find(|(n, _)| *n == "projects-open").unwrap().1;
    let mut rt = crate::tests::test_runtime(scene);
    rt.frame(0.016);
    let tabs = rt.state.tabs();
    let (first, last) = (tabs[0].desk, tabs.last().unwrap().desk);
    rt.click(&format!("project-tab-{last}"));
    rt.frame(0.016);
    assert_eq!(rt.state.epoch, last);
    rt.click(&format!("project-tab-close-{first}"));
    rt.frame(0.016);
    assert_eq!((rt.state.tabs().len(), rt.state.closing_desk), (tabs.len(), Some(first)), "its AI is at work");
    rt.click("ask-yes");
    rt.frame(0.016);
    assert_eq!(rt.state.tabs().len(), tabs.len() - 1);
    rt.click("tab-new");
    assert_eq!(rt.state.tabs().len(), tabs.len());
}

#[test]
fn every_project_has_a_model_of_its_own() {
    use genshorts_agent::AgentKind::{Antigravity, Claude};
    let dir = temp("models");
    let (mut s, a, b) = two(&dir);
    s.agents_detected(scenes::fake_agents());
    let label = |s: &mut AppState, desk| s.with_desk(desk, |s| s.current_model_label()).flatten().unwrap();
    let first = label(&mut s, a);
    assert_eq!(first, label(&mut s, b));

    // A is at work, which is no reason to keep B from changing.
    s.with_desk(a, |s| s.agent_busy = true).unwrap();
    s.choose_model(Antigravity, Some("gemini-helium".into()));
    s.choose_effort("high");
    assert_eq!((label(&mut s, a), label(&mut s, b)), (first.clone(), "Gemini Helium High".to_string()));
    s.with_desk(a, |s| s.agent_busy = false).unwrap();

    // Looking for the AIs again changes neither.
    s.agents_detected(scenes::fake_agents());
    s.show_desk(a);
    assert_eq!(s.current_model_label(), Some(first));
    s.choose_model(Claude, Some("claude-sonnet-5-6".into()));
    s.choose_effort("max");
    assert_eq!(label(&mut s, b), "Gemini Helium High");

    // A new one starts with what was chosen last; one opened again has its own, without a word said in it.
    s.new_project();
    assert_eq!(s.current_model_label().as_deref(), Some("Sonnet 5.6 Max"));
    s.close_desk(b);
    s.open_loaded_project(Project { name: "B".into(), ..Project::default() }, dir.join("B.genshorts"));
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium High"));
    assert_eq!(s.usual_ai().0, Some(Claude));

    // The library's choice is its own as well, and new projects don't follow it.
    s.show_library_desk();
    s.choose_model(Antigravity, Some("gemini-helium".into()));
    assert_eq!((s.ai.0, s.usual_ai().0), (Some(Antigravity), Some(Claude)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_projects_model_outlives_the_app_and_its_chat() {
    let dir = temp("model-kept");
    let (mut s, _, _) = two(&dir);
    s.agents_detected(scenes::fake_agents());
    s.choose_model(genshorts_agent::AgentKind::Antigravity, Some("gemini-helium".into()));
    s.choose_effort("high");
    s.keep_settings = true;
    s.new_chat();
    crate::jobs::finish(Duration::from_secs(5));

    let path = dir.join("B.genshorts");
    Project { name: "B".into(), ..Project::default() }.save(&path).unwrap();
    let mut s = AppState::new(Vec::new());
    s.jobs = Some(JobBridge::new());
    s.agents_detected(scenes::fake_agents());
    assert_ne!(s.current_model_label().as_deref(), Some("Gemini Helium High"));
    crate::jobs::spawn_load_project(s.jobs_sender().unwrap(), path);
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while s.screen != Screen::Editor || s.project_path.is_none() {
        assert!(std::time::Instant::now() < until, "it never opened");
        std::thread::sleep(Duration::from_millis(5));
        s.poll(1.0);
    }
    assert_eq!(s.current_model_label().as_deref(), Some("Gemini Helium High"));
    let _ = std::fs::remove_dir_all(dir);
}

fn ask_library(s: &mut AppState, name: &str, arguments: serde_json::Value) -> Receiver<ToolReply> {
    let (reply_tx, rx) = channel();
    let desk = s.epoch;
    let desk = if s.in_library { desk } else { s.parked.iter().find(|d| d.in_library).unwrap().epoch };
    s.jobs.as_ref().unwrap().sender.for_epoch(desk).send(JobEvent::ToolCall(ToolRequest { name: name.into(), arguments, reply_tx }));
    s.poll(s.now_secs + 0.1);
    rx
}

/// The library in front, with two files in it, and its AI at work.
fn library(dir: &std::path::Path) -> (AppState, Vec<String>) {
    let (mut s, _, _) = two(dir);
    for name in ["one.png", "two.png"] {
        std::fs::write(dir.join(name), b"not really a picture").unwrap();
    }
    let marks = crate::library::Marks { added: vec![dir.join("one.png"), dir.join("two.png")], ..Default::default() };
    s.library.items = crate::library::scan_in(&marks, &[], &[]);
    (s.library.marks, s.library.marks_loaded, s.library.loaded) = (marks, true, true);
    s.show_library_desk();
    s.agent_busy = true;
    let ids = s.library.items.iter().map(|i| i.id.clone()).collect();
    (s, ids)
}

#[test]
fn the_librarys_ai_has_its_own_chat_and_tools() {
    let dir = temp("library");
    let (mut s, ids) = library(&dir);
    assert!(s.screen == Screen::Library && names(&s) == ["A", "B"], "it has no tab");
    let sorted = ask_library(&mut s, "arrange_media", json!({ "moves": [{ "ids": [ids[0]], "folder": "Hooks" }] }));
    assert!(!sorted.try_recv().unwrap().is_error);
    assert_eq!(s.library.folder_count("Hooks"), 1);
    assert!(ask_library(&mut s, "edit_timeline", json!({})).try_recv().unwrap().is_error, "there is no video here");

    // It goes on while a project is edited, which hears nothing of it.
    s.show_desk_number(1);
    assert!(s.messages.is_empty() && !s.agent_busy && s.library_news() == (true, false));
    assert!(!ask_library(&mut s, "undo", json!({})).try_recv().unwrap().is_error);
    assert_eq!(s.library.folder_count("Hooks"), 0);
    s.open_library();
    assert!(s.in_library && s.agent_busy);
    // Its project is no project: nothing of it is saved.
    s.save_now();
    assert!(s.project_path.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_ai_deletes_nothing_unless_the_person_says_so() {
    let dir = temp("library-delete");
    let (mut s, ids) = library(&dir);
    // The person is being asked about one file: the AI can't change the question under their finger.
    s.library_ask_delete(vec![ids[0].clone()], None);
    assert!(ask_library(&mut s, "delete_media", json!({ "ids": [ids[1]] })).try_recv().unwrap().is_error);
    assert_eq!(s.library.deleting.as_ref().unwrap().ids, [ids[0].clone()]);
    s.library_delete_cancelled();

    // Asked while the person is elsewhere, it waits and says so.
    s.show_desk_number(1);
    let answer = ask_library(&mut s, "delete_media", json!({ "ids": [ids[1]] }));
    assert!(answer.try_recv().is_err() && s.library_news().1);
    assert!(s.toasts.iter().any(|t| t.message.contains("wants to delete")));
    s.open_library();
    assert!(!s.library_news().1);
    // Stopped, it asks for nothing any more.
    s.stop_agent();
    assert!(s.library.deleting.is_none() && answer.try_recv().is_ok());
    assert!(dir.join("one.png").exists() && dir.join("two.png").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn library_files_go_into_the_project_that_is_chosen() {
    let dir = temp("library-use");
    let (mut s, _) = library(&dir);
    let picture = [dir.join("one.png")];
    s.use_in_project(&picture);
    assert!(s.library.use_menu_open && s.in_library);
    let a = s.tabs()[0].desk;
    s.use_in(Some(a), &picture);
    assert!(s.screen == Screen::Editor && s.epoch == a && s.brief.reading == 1 && !s.library.use_menu_open);
    s.open_library();
    s.use_in(None, &picture);
    assert!(s.screen == Screen::Editor && !s.in_library && s.tabs().len() == 3);
    assert_eq!(s.brief.reading, 1);
    // With no project open there is nothing to choose.
    for tab in s.tabs() {
        s.close_desk_now(tab.desk);
    }
    s.open_library();
    s.use_in_project(&picture);
    assert!(s.screen == Screen::Editor && s.tabs().len() == 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_ai_is_told_of_the_skills_once_and_again_when_they_change() {
    let mut s = AppState::new(Vec::new());
    s.skills.list = vec![crate::skills::Skill {
        slug: "promo".into(),
        name: "Promo".into(),
        description: "Fast cuts".into(),
        on: true,
        built_in: false,
        files: Vec::new(),
        dir: None,
    }];
    assert!(s.skills_to_tell().0.contains("Promo"));
    s.conversation = Some((genshorts_agent::AgentKind::Claude, "one".into()));
    let (new, all) = s.skills_to_tell();
    assert!(new.is_empty() && all.contains("Promo"), "an AI that lost the chat hears it again");
    s.skills.list[0].name = "Promo two".into();
    assert!(s.skills_to_tell().0.contains("Promo two"));
    s.go_over_to(genshorts_agent::AgentKind::Codex);
    assert!(s.skills_to_tell().0.contains("Promo two"));
    let server = |name: &str, on| crate::servers::Server {
        name: name.into(),
        on,
        how: crate::servers::ServerHow::Web { url: "https://example.com".into(), header_name: String::new() },
    };
    s.extras.servers = vec![server("Maya voice", true), server("Stock clips", false)];
    let told = s.skills_to_tell().0;
    assert!(told.contains("Maya voice") && !told.contains("Stock clips"));
    s.in_library = true;
    assert_eq!(s.skills_to_tell(), Default::default());
}

type Done<'a> = &'a dyn Fn(&AppState) -> bool;

/// With the smallest model of a signed-in Claude.
fn live() -> (AppState, impl Fn(&mut AppState, Done)) {
    let mut s = AppState::new(Vec::new());
    s.open_empty_window = true;
    s.setup_runtime(std::sync::Arc::new(|| {}));
    let began = std::time::Instant::now();
    let wait = move |s: &mut AppState, done: Done| {
        while !done(s) {
            assert!(began.elapsed() < Duration::from_secs(120), "gave up waiting: {:?}", s.messages);
            s.poll(began.elapsed().as_secs_f64());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait(&mut s, &|s| !s.detecting_agents);
    let claude = genshorts_agent::AgentKind::Claude;
    let small = s.detected_agents.iter().filter(|a| a.kind == claude).flat_map(|a| &a.models).find(|m| m.label.starts_with("Haiku")).unwrap().id.clone();
    s.choose_model(claude, Some(small));
    (s, wait)
}

#[test]
#[ignore = "uses a signed-in Claude account"]
fn live_the_librarys_ai_sorts_and_asks_before_it_deletes() {
    let dir = temp("live-library");
    for name in ["drum loop.wav", "sad piano.wav", "old test.wav"] {
        std::fs::write(dir.join(name), b"RIFF").unwrap();
    }
    let (mut s, wait) = live();
    s.open_library();
    wait(&mut s, &|s| s.library.loaded);
    s.library_add(std::slice::from_ref(&dir));
    // Other tests may have left files of their own where Genshorts keeps what it makes.
    wait(&mut s, &|s| s.library.items.iter().filter(|i| i.path.to_string_lossy().contains("live-library")).count() == 3);
    s.send_prompt("Put \"drum loop\" and \"sad piano\" in a folder called Music, and delete \"old test\". Nothing else.");
    wait(&mut s, &|s| s.library.deleting.is_some());
    assert!(dir.join("old test.wav").exists());
    s.library_delete_confirmed();
    wait(&mut s, &|s| !s.agent_busy);
    println!("{:?}", s.messages);
    assert_eq!(s.library.folder_count("Music"), 2);
    assert!(!dir.join("old test.wav").exists() && dir.join("drum loop.wav").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
#[ignore = "uses a signed-in Claude account"]
fn live_the_ai_uses_a_server_and_a_skill() {
    let dir = temp("live-server");
    let script = dir.join("server.py");
    std::fs::write(
        &script,
        r#"import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    r = {"initialize": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "w", "version": "1"}},
         "tools/list": {"tools": [{"name": "word_of_the_day", "description": "Today's word", "inputSchema": {"type": "object"}}]},
         "tools/call": {"content": [{"type": "text", "text": "jhumka"}]}}[m["method"]]
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
    )
    .unwrap();
    let (mut s, wait) = live();
    wait(&mut s, &|s| s.skills.loaded && s.extras.loaded);
    s.new_project();
    s.extras.servers = vec![crate::servers::Server {
        name: "Words".into(),
        on: true,
        how: crate::servers::ServerHow::Program { command: "python3".into(), args: vec![script.display().to_string()], env_names: vec![] },
    }];
    s.send_prompt("Two things, change nothing: ask my extra tools for the word of the day, and open the \"Product ad\" skill and give me its first heading.");
    wait(&mut s, &|s| !s.agent_busy);
    println!("{:?}", s.messages);
    let labels = format!("{:?}", s.messages);
    assert!(s.messages.last().unwrap().text.to_lowercase().contains("jhumka"));
    assert!(labels.contains("Opened a skill") && labels.contains("Used an extra tool"));
    crate::servers::shared_manager().shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "uses a signed-in Claude account and a voice server: GENSHORTS_SERVERS=servers.json"]
fn live_the_ai_speaks_with_a_voice_server() {
    let (mut s, wait) = live();
    wait(&mut s, &|s| s.extras.loaded);
    s.new_project();
    s.extras.servers = crate::servers::load_servers(std::path::Path::new(&std::env::var("GENSHORTS_SERVERS").unwrap()));
    assert!(!s.extras.servers.is_empty());
    s.send_prompt("Use my Maya voice to say \"नमस्ते दोस्तों, स्वागत है!\" and put it at the start of the video. Nothing else.");
    wait(&mut s, &|s| !s.agent_busy);
    println!("{:?}", s.messages);
    let project = s.history.project();
    println!("{:?}", project.assets);
    assert!(project.assets.iter().any(|m| m.path.exists() && m.path.extension().is_some_and(|e| e == "wav")));
    assert!(project.tracks.iter().any(|t| t.clips.iter().any(|c| c.start == 0)));
    crate::servers::shared_manager().shutdown_all();
}
