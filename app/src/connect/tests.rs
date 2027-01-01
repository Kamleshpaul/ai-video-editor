use super::*;
use crate::scenes;
use crate::secrets::tests::Memory;
use crate::tests::{test_runtime, working_state};
use rune::{Key, KeyEvent, Mods};

const TOKEN: &str = "sk-ant-api03-FAKE-0123456789";

fn found(kind: AgentKind, path: &Path, signed_in: Option<bool>) -> AgentInfo {
    AgentInfo {
        kind,
        label: kind.label(),
        path: Some(path.into()),
        checked: true,
        version: None,
        models: vec![],
        signed_in,
        token: false,
        plan: None,
        setup_hint: "",
    }
}

fn secret(text: &str) -> Secret {
    Secret::new(text).unwrap()
}

fn claude(s: &AppState) -> &AgentInfo {
    s.agent(AgentKind::Claude).unwrap()
}

fn wait(s: &mut AppState, what: &str, until: impl Fn(&AppState) -> bool) {
    for i in 0..600 {
        s.poll(f64::from(i) * 0.05);
        if until(s) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("never happened: {what}");
}

#[test]
fn installing_ends_ready_failed_or_as_it_was() {
    let mut s = working_state();
    let kind = AgentKind::Claude;
    let (run, _) = s.connect.begin(kind, Doing::Installing(Step::Starting));
    s.connect_event(Event::Step(kind, run, Step::Downloading(1, 2)));
    assert!(matches!(s.connect.tasks[&kind].doing, Doing::Installing(Step::Downloading(1, 2))));
    s.connect_event(Event::Installed(kind, run, Err(NotInstalled::Failed("no internet connection".into()))));
    assert!(s.connect.tasks.is_empty());
    assert_eq!(s.connect.problems[&kind], "Couldn't install Claude Code: no internet connection.");

    // Trying again clears that, and what the stopped one still says changes nothing.
    let (old, stop) = s.connect.begin(kind, Doing::Installing(Step::Starting));
    assert!(s.connect.problems.is_empty());
    s.stop_connecting(kind);
    assert!(stop.is_cancelled());
    let (run, _) = s.connect.begin(kind, Doing::Installing(Step::Starting));
    s.connect_event(Event::Step(kind, old, Step::Finishing));
    s.connect_event(Event::Installed(kind, old, Err(NotInstalled::Stopped)));
    assert!(matches!(s.connect.tasks[&kind].doing, Doing::Installing(Step::Starting)));

    s.connect_event(Event::Installed(kind, run, Ok(found(kind, Path::new("/bin/a"), Some(false)))));
    assert!(s.connect.tasks.is_empty() && s.connect.problems.is_empty());
    assert!(!claude(&s).ready() && claude(&s).path.is_some());
    // A search that began before it was installed doesn't make it go away.
    s.agents_detected(vec![AgentInfo { path: None, ..found(kind, Path::new("/"), None) }]);
    assert!(claude(&s).path.is_some());

    let (run, _) = s.connect.begin(AgentKind::Gemini, Doing::Installing(Step::Starting));
    s.connect_event(Event::Installed(AgentKind::Gemini, run, Err(NotInstalled::NeedsNode)));
    assert!(s.connect.problems[&AgentKind::Gemini].contains("nodejs.org"));
}

#[test]
fn a_token_never_silently_replaces_a_working_sign_in() {
    let mut s = working_state();
    let kind = AgentKind::Claude;
    let keep = |s: &mut AppState, signed_in| {
        let (run, _) = s.connect.begin(kind, Doing::Saving);
        s.connect_event(Event::Kept(kind, run, secret(TOKEN), Ok(found(kind, Path::new("/nowhere/claude"), signed_in))));
    };
    keep(&mut s, Some(true));
    assert_eq!(s.settings.tokens, [(kind, false)]);
    assert_eq!(s.token_in_use(kind), Ok(None));
    assert_eq!(crate::views::connect::status(&s, claude(&s)), "Using your sign-in");

    s.use_token(kind, true);
    assert_eq!(s.token_in_use(kind), Ok(Some(secret(TOKEN))));
    assert_eq!(crate::views::connect::status(&s, claude(&s)), "Using your token");

    // Logging in says which one they want.
    let (run, _) = s.connect.begin(kind, Doing::LoggingIn { terminal: false });
    s.connect_event(Event::LoggedIn(kind, run, Ok(found(kind, Path::new("/nowhere/claude"), Some(true)))));
    assert_eq!(s.token_in_use(kind), Ok(None));

    // Without a sign-in it is the one that is used, and it goes when asked to.
    keep(&mut s, Some(false));
    assert!(claude(&s).ready() && claude(&s).token);
    s.agent_busy = true;
    s.settings.agent = Some(kind);
    s.remove_token(kind);
    assert!(s.has_token(kind), "not in the middle of an edit");
    s.agent_busy = false;
    s.remove_token(kind);
    assert!(!s.has_token(kind) && !claude(&s).token);
    assert_eq!(s.token_in_use(kind), Ok(None));
}

#[test]
fn a_token_that_cant_be_read_isnt_passed_over_in_silence() {
    let mut s = working_state();
    let kind = AgentKind::Claude;
    s.settings.tokens = vec![(kind, true)];
    s.agent_looked_at(AgentInfo { token: true, ..found(kind, Path::new("/nowhere/claude"), Some(true)) });
    assert!(s.token_in_use(kind).unwrap_err().contains("couldn't be read"));
    s.connect_event(Event::Tokens(vec![(kind, Err("it is locked".into()))]));
    assert!(s.connect.problems[&kind].contains("it is locked") && s.has_token(kind));
    s.connect_event(Event::Tokens(vec![(kind, Ok(None))]));
    assert!(!s.has_token(kind), "it was removed in the system's own app");
}

#[test]
fn a_typed_token_is_masked_and_leaves_no_trace() {
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(name, _)| *name == "connect-missing").unwrap().1);
    rt.state.jobs = Some(crate::jobs::JobBridge::new());
    rt.frame(0.016);
    rt.click("connect-token-Cursor");
    rt.frame(0.016);
    rt.state.connect.field.replace_text("crsr_FAKE_0123456789");
    rt.frame(0.016);
    assert!(!rt.accessibility_json().to_string().contains("crsr_FAKE"));
    assert!(!format!("{:?}", rt.state.connect.field).contains("crsr_FAKE"));

    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    rt.frame(0.016);
    assert_eq!(rt.state.connect.typing, None);
    assert!(rt.state.connect.field.text.is_empty());

    // One for another maker isn't even stored.
    rt.state.type_token(AgentKind::Cursor);
    rt.state.connect.field.replace_text(TOKEN);
    rt.state.save_token();
    let why = &rt.state.connect.problems[&AgentKind::Cursor];
    assert!(why.contains("Claude") && !why.contains(TOKEN), "{why}");
    assert!(rt.state.connect.tasks.is_empty());
    let settings = crate::ai::Settings { tokens: vec![(AgentKind::Claude, true)], ..Default::default() };
    assert!(serde_json::to_string(&settings).unwrap().contains(r#""tokens":[["#));
}

#[test]
fn a_store_that_refuses_keeps_nothing() {
    let mut s = working_state();
    s.connect.store = Arc::new(Memory { locked: true, ..Memory::default() });
    s.agent_looked_at(found(AgentKind::Claude, Path::new("/nowhere/claude"), Some(false)));
    s.type_token(AgentKind::Claude);
    s.connect.field.replace_text(TOKEN);
    s.save_token();
    assert!(s.connect.field.text.is_empty());
    wait(&mut s, "an answer", |s| s.connect.tasks.is_empty());
    assert_eq!(s.connect.problems[&AgentKind::Claude], "The token couldn't be saved: it is locked.");
    assert!(!s.has_token(AgentKind::Claude) && !claude(&s).ready());
}

/// From the button to a ready agent, with a Claude that is signed in once its page was answered.
#[cfg(unix)]
#[test]
fn logging_in_is_noticed_by_itself() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("genshorts-login-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("claude");
    let script = format!(
        "#!/bin/sh\ncd '{}'\ncase \"$1 $2\" in\n'auth status') if [ -f in ]; then echo '{{\"loggedIn\":true}}'; else echo '{{\"loggedIn\":false}}'; exit 1; fi;;\n'auth login') while [ ! -f answered ]; do sleep 0.1; done; touch in;;\nesac\n",
        dir.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut s = working_state();
    s.agent_looked_at(found(AgentKind::Claude, &program, Some(false)));
    s.log_in(AgentKind::Claude, false);
    assert!(matches!(s.connect.tasks[&AgentKind::Claude].doing, Doing::LoggingIn { terminal: false }));
    std::thread::sleep(Duration::from_millis(300));
    s.poll(0.0);
    assert!(!claude(&s).ready());
    std::fs::write(dir.join("answered"), "").unwrap();
    wait(&mut s, "the log-in", |s| claude(s).ready());
    assert!(s.connect.tasks.is_empty() && s.connect.problems.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_terminal_is_watched_until_it_is_over() {
    let never = || false;
    let ended = Marker::new();
    assert_eq!(wait_for_terminal(&ended.0, &|| true, &|| None), Err(NotSignedIn::Stopped));
    std::fs::write(&ended.0, "0\n").unwrap();
    assert_eq!(wait_for_terminal(&ended.0, &never, &|| None), Ok(()));
    assert!(matches!(wait_for_terminal(&ended.0, &never, &|| Some(false)), Err(NotSignedIn::Failed(_))));
    std::fs::write(&ended.0, "1\r\n").unwrap();
    assert!(matches!(wait_for_terminal(&ended.0, &never, &|| None), Err(NotSignedIn::Failed(_))));
    let path = ended.0.clone();
    drop(ended);
    assert!(!path.exists());
    // Still open, but the agent says it has worked.
    assert_eq!(wait_for_terminal(&path, &never, &|| Some(true)), Ok(()));
}

#[test]
fn the_picker_offers_what_isnt_ready() {
    let mut rt = test_runtime(scenes::SCENES.iter().find(|(name, _)| *name == "picker-ready").unwrap().1);
    rt.frame(0.016);
    rt.click("picker-tab-Gemini");
    rt.frame(0.016);
    assert!(rt.accessibility_json().to_string().contains("Install"));
}
