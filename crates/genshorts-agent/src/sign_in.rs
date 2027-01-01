//! Signing in to an agent with its own command, and noticing when that has worked.
use crate::detect::{AgentKind, run_command};
use crate::proc::{ManagedProcess, command};
use std::path::Path;
use std::time::{Duration, Instant};

/// Long enough to find a password; after that nobody is there.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// Why signing in didn't work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSignedIn {
    Stopped,
    Failed(String),
}

impl AgentKind {
    /// Whether its sign-in only needs a browser, so that it can run out of sight. The others ask
    /// questions in a terminal.
    pub fn signs_in_with_browser(self) -> bool {
        matches!(self, Self::Claude | Self::Codex | Self::Cursor)
    }
}

/// *Blocking*, for as long as the person takes. Runs the agent's own sign-in, which opens the
/// browser, and is told there when it is done. The app never sees what the agent keeps.
pub fn sign_in(kind: AgentKind, program: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotSignedIn> {
    let failed = |why: &str| Err(NotSignedIn::Failed(why.to_string()));
    let mut cmd = command(program);
    cmd.args(kind.sign_in_args()).current_dir(std::env::temp_dir());
    let Ok(mut process) = ManagedProcess::spawn(&mut cmd) else {
        return failed("it couldn't start");
    };
    // Read and dropped: it may hold links that are as good as a password. Its input stays open, or
    // it would think that nobody is there.
    if let Some(mut said) = process.child_mut().stdout.take() {
        std::thread::spawn(move || std::io::copy(&mut said, &mut std::io::sink()));
    }
    let began = Instant::now();
    let status = loop {
        if stop() {
            process.terminate_and_wait(Duration::from_millis(500));
            return Err(NotSignedIn::Stopped);
        }
        if began.elapsed() > PATIENCE {
            process.terminate_and_wait(Duration::from_millis(500));
            return failed("it took too long");
        }
        match process.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return failed("it stopped"),
        }
    };
    // What it says and how it ends is not proof; what it says of its account is.
    match signed_in(kind, program) {
        Some(true) => Ok(()),
        None if status.success() => Ok(()),
        _ => failed("it ended before you were logged in"),
    }
}

/// *Blocking*, a second or so. Asks the agent about its own account. None: it has no quick way to say.
pub fn signed_in(kind: AgentKind, program: &Path) -> Option<bool> {
    let ask = |args: &[&str], patience| {
        let mut cmd = command(program);
        cmd.args(args).current_dir(std::env::temp_dir());
        run_command(cmd, None, Duration::from_secs(patience), |_| false)
    };
    match kind {
        AgentKind::Claude => claude_says(&ask(&["auth", "status"], 8)?.0),
        AgentKind::Codex => Some(ask(&["login", "status"], 8)?.1),
        AgentKind::Cursor => cursor_says(&ask(&["status"], 8)?.0),
        AgentKind::Antigravity => {
            let (out, ok) = ask(&["models"], 12)?;
            (ok && !crate::detect::parse_model_lines(&out).is_empty()).then_some(true)
        }
        AgentKind::Muse => crate::detect::muse_models(program, None).1,
        AgentKind::OpenCode | AgentKind::Gemini | AgentKind::Copilot => None,
    }
}

fn claude_says(out: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(out).ok()?["loggedIn"].as_bool()
}

pub(crate) fn cursor_says(out: &str) -> Option<bool> {
    let out = out.to_lowercase();
    if out.contains("not logged in") || out.contains("not authenticated") {
        return Some(false);
    }
    out.contains("logged in").then_some(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A Claude that is signed in once its `auth login` has run to its end.
    fn fake(name: &str, login: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("genshorts-sign-in-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("claude");
        let script = format!(
            "#!/bin/sh\ncd '{}'\nif [ \"$2\" = status ]; then\n  if [ -f in ]; then echo '{{\"loggedIn\":true}}'; else echo '{{\"loggedIn\":false}}'; exit 1; fi\n  exit\nfi\n{login}\n",
            dir.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        (dir, program)
    }

    #[test]
    fn it_is_noticed_when_signing_in_has_worked() {
        let (dir, program) = fake("works", "echo https://claude.ai/secret-link; sleep 0.3; touch in");
        assert_eq!(signed_in(AgentKind::Claude, &program), Some(false));
        assert_eq!(sign_in(AgentKind::Claude, &program, &|| false), Ok(()));
        assert_eq!(signed_in(AgentKind::Claude, &program), Some(true));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_the_page_or_changing_ones_mind_is_told_apart() {
        let (dir, program) = fake("fails", "exit 0");
        let Err(NotSignedIn::Failed(why)) = sign_in(AgentKind::Claude, &program, &|| false) else { panic!("it isn't signed in") };
        assert!(why.contains("before you were logged in"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();

        // Its input stays open: one that reads it waits.
        let (dir, program) = fake("stopped", "read code; touch in");
        let began = Instant::now();
        let stopped = sign_in(AgentKind::Claude, &program, &|| began.elapsed() > Duration::from_millis(300));
        assert_eq!(stopped, Err(NotSignedIn::Stopped));
        assert!(began.elapsed() < Duration::from_secs(2) && !dir.join("in").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cursors_words_are_understood() {
        assert_eq!(cursor_says("\u{1b}[2K Not logged in\n"), Some(false));
        assert_eq!(cursor_says(" ✓ Logged in as me@example.com"), Some(true));
        assert_eq!(cursor_says("unknown command"), None);
    }
}
