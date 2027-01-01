//! Process group lifecycle, stderr tailing, and friendly error formatting (zero unsafe).
use crate::detect::AgentKind;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_STDERR_BYTES: usize = 4096;
/// How long a program whose output has ended may take to leave by itself.
const LEAVING: Duration = Duration::from_secs(3);

/// Wraps a child spawned in its own process group so stopping kills any nested helper servers
/// (for instance `opencode acp` spawns `serve --stdio`, and agents spawn `genshorts mcp`).
pub(crate) struct ManagedProcess {
    child: Child,
    pgid: u32,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl ManagedProcess {
    pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let pgid = child.id();
        let stderr_tail = Arc::new(Mutex::new(Vec::new()));
        let stderr_thread = child.stderr.take().and_then(|stderr| spawn_stderr_drainer(stderr, Arc::clone(&stderr_tail)));
        Ok(Self { child, pgid, stderr_tail, stderr_thread })
    }

    pub(crate) fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    pub(crate) fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// For a program that has said its last: it is stopped if it doesn't leave by itself.
    pub(crate) fn wait(&mut self) -> Option<ExitStatus> {
        self.leaves_within(LEAVING).or_else(|| self.terminate_and_wait(Duration::from_millis(500)))
    }

    fn leaves_within(&mut self, patience: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + patience;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.hear_out_stderr();
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Its last words should be in, but something it started may keep the pipe open for good.
    fn hear_out_stderr(&mut self) {
        let Some(thread) = self.stderr_thread.take() else { return };
        let ends_within = |patience| {
            let deadline = Instant::now() + Duration::from_millis(patience);
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            thread.is_finished()
        };
        if !ends_within(200) {
            signal_group(self.pgid, "KILL");
            ends_within(100);
        }
    }

    pub(crate) fn stderr_tail(&self) -> String {
        let raw = self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
        redact_secrets(&String::from_utf8_lossy(&raw))
    }

    /// The same once something has failed. Why comes through another pipe than the failure, and may
    /// be a moment behind it.
    pub(crate) fn last_words(&self) -> String {
        let deadline = Instant::now() + Duration::from_millis(150);
        loop {
            let said = self.stderr_tail();
            if !said.is_empty() || Instant::now() >= deadline {
                return said;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn clear_stderr_tail(&self) {
        self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Sends SIGTERM to the entire process group, waits up to `grace`, then SIGKILLs and reaps.
    pub(crate) fn terminate_and_wait(&mut self, grace: Duration) -> Option<ExitStatus> {
        if let Some(status) = self.leaves_within(Duration::ZERO) {
            return Some(status);
        }
        signal_group(self.pgid, "TERM");
        if let Some(status) = self.leaves_within(grace) {
            return Some(status);
        }
        signal_group(self.pgid, "KILL");
        let _ = self.child.kill();
        let status = self.child.wait().ok();
        self.hear_out_stderr();
        status
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        let _ = self.terminate_and_wait(Duration::from_millis(250));
    }
}

#[cfg(unix)]
pub(crate) fn signal_group(pgid: u32, signal: &str) {
    // Wait: using /bin/kill avoids any unsafe libc call while still signalling the process group.
    let mut kill = Command::new("/bin/kill");
    kill.args([format!("-{signal}"), "--".to_string(), format!("-{pgid}")]);
    let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Windows has no gentle way to ask a program without a window to stop.
#[cfg(windows)]
pub(crate) fn signal_group(pid: u32, _signal: &str) {
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut kill = command(&system.join("System32").join("taskkill.exe"));
    kill.args(["/T", "/F", "/PID", &pid.to_string()]);
    let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Ready to run `program` with the user's own PATH, and no console window popping up on Windows.
pub(crate) fn command(program: &Path) -> Command {
    let mut cmd = match behind_shim(program) {
        Some((real, Some(script))) => {
            let mut cmd = Command::new(real);
            cmd.arg(script);
            cmd
        }
        Some((real, None)) => Command::new(real),
        None => Command::new(program),
    };
    if let Some(path) = crate::path::for_program(program) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    cmd
}

/// npm on Windows installs programs as `.cmd` files, which can't be given text with line breaks.
/// This finds what one runs: a program, or Node and a script. Muse's starts a PowerShell script, which
/// starts the version named in a file beside it.
fn behind_shim(program: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if !program.extension()?.eq_ignore_ascii_case("cmd") {
        return None;
    }
    let dir = program.parent()?;
    let text = std::fs::read_to_string(program).ok()?;
    if text.contains(".muse-launcher.ps1") {
        let version = std::fs::read_to_string(dir.join(".muse-version")).ok()?;
        let version = version.trim();
        let plain = !version.is_empty() && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
        return plain.then(|| dir.join(format!("muse-bin-{version}.exe"))).filter(|p| p.is_file()).map(|p| (p, None));
    }
    // `"%dp0%\node_modules\...\cli.js"`; the last one is what it runs, others may look for Node.
    let target = text.split('"').filter_map(|part| part.strip_prefix("%dp0%\\").or_else(|| part.strip_prefix("%~dp0\\"))).rfind(|t| !t.ends_with("node.exe"))?;
    let target = target.split('\\').fold(dir.to_path_buf(), |path, part| path.join(part));
    if !target.is_file() {
        return None;
    }
    if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return Some((target, None));
    }
    let own = dir.join("node.exe");
    Some((if own.is_file() { own } else { PathBuf::from("node") }, Some(target)))
}

/// Reads until the end whatever is written, text or not: a pipe nobody empties would stop the agent.
fn spawn_stderr_drainer(mut stderr: ChildStderr, tail: Arc<Mutex<Vec<u8>>>) -> Option<JoinHandle<()>> {
    let drain = move || {
        let mut chunk = [0; 4096];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let mut tail = tail.lock().unwrap_or_else(|e| e.into_inner());
                    tail.extend_from_slice(&chunk[..n]);
                    let extra = tail.len().saturating_sub(MAX_STDERR_BYTES);
                    tail.drain(..extra);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    };
    std::thread::Builder::new().name("genshorts-agent-stderr".into()).spawn(drain).ok()
}

/// Formats an agent failure message with friendly sign-in hints and a redacted stderr tail.
pub(crate) fn format_failure(kind: AgentKind, detail: &str, stderr_tail: &str) -> String {
    let combined = format!("{detail}\n{stderr_tail}").to_lowercase();
    if looks_like_auth_error(&combined) {
        return kind.sign_in_hint().to_string();
    }
    let clean_detail = redact_secrets(detail).trim().to_string();
    let clean_stderr = last_meaningful_lines(&redact_secrets(stderr_tail), 3);
    match (clean_detail.is_empty(), clean_stderr.is_empty()) {
        (false, true) => format!("{} failed: {clean_detail}", kind.label()),
        (true, false) => format!("{} failed: {clean_stderr}", kind.label()),
        (false, false) => {
            if clean_stderr.contains(&clean_detail) {
                format!("{} failed: {clean_stderr}", kind.label())
            } else {
                format!("{} failed: {clean_detail} ({clean_stderr})", kind.label())
            }
        }
        (true, true) => format!("{} failed unexpectedly.", kind.label()),
    }
}

fn looks_like_auth_error(lower: &str) -> bool {
    // An API key alone means nothing: "your API key has no credit left" is not about signing in.
    const NEEDLES: &[&str] = &[
        "not signed in",
        "not logged in",
        "authentication required",
        "unauthorized",
        "invalid api key",
        "api key not valid",
        "missing api key",
        "no api key",
        "please sign in",
        "please login",
        "please log in",
        "please run /login",
        "run `claude`",
        "auth login",
        "401 ",
        "status 401",
    ];
    NEEDLES.iter().any(|n| lower.contains(n))
}

fn last_meaningful_lines(s: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join(" | ")
}

/// Best-effort scrubbing so bearer tokens or API keys never leak into UI errors or logs.
pub(crate) fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for word in input.split_inclusive(char::is_whitespace) {
        let trimmed = word.trim_end();
        let ws = &word[trimmed.len()..];
        let lower = trimmed.to_ascii_lowercase();
        let secret = lower.starts_with("bearer_")
            || (lower.contains("token=") && trimmed.len() > 16)
            || (lower.contains("api_key=") && trimmed.len() > 16);
        if secret {
            out.push_str("[redacted]");
        } else {
            hide_keys(trimmed, &mut out);
        }
        out.push_str(ws);
    }
    out
}

/// Keys as their makers write them, also inside quotes or JSON.
fn hide_keys(word: &str, out: &mut String) {
    const BEGIN: [&str; 7] = ["sk-", "ghp_", "gho_", "ghu_", "github_pat_", "AIza", "crsr_"];
    let of_key = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '*');
    let mut rest = word;
    while !rest.is_empty() {
        // One whole run of letters that could be a key, or the one character that isn't.
        let end = rest.find(|c| !of_key(c)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        let key = run.len() > 12 && BEGIN.iter().any(|b| run.starts_with(b));
        out.push_str(if key { "[redacted]" } else { run });
        let mut left = after.chars();
        out.extend(left.next());
        rest = left.as_str();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_auth_errors_with_friendly_hints() {
        let msg = format_failure(AgentKind::Antigravity, "Authentication required", "");
        assert_eq!(msg, "Antigravity is not signed in: run `agy login` in Terminal.");
        let msg2 = format_failure(AgentKind::Claude, "exit status 1", "Error: Invalid API key");
        assert_eq!(msg2, "Claude is not signed in: run `claude` in Terminal.");
    }

    #[test]
    fn other_trouble_with_a_key_is_told_as_it_is() {
        let msg = format_failure(AgentKind::OpenCode, "Your API key has no credit left", "");
        assert_eq!(msg, "OpenCode failed: Your API key has no credit left");
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_stays_behind_doesnt_hold_us_up() {
        // Its helper ignores being asked to stop, and keeps the error output open.
        let script = "(trap '' TERM; sleep 20) & printf 'caf\\351 closed\\n' >&2; exit 3";
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        let started = Instant::now();
        let mut process = ManagedProcess::spawn(&mut cmd).unwrap();
        assert_eq!(process.wait().and_then(|s| s.code()), Some(3));
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(process.stderr_tail().contains("closed"), "text that isn't UTF-8 is kept: {}", process.stderr_tail());

        // One that closed its output but doesn't leave is made to.
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "trap '' TERM; exec >&- 2>&-; while :; do sleep 1; done"]);
        let mut process = ManagedProcess::spawn(&mut cmd).unwrap();
        let started = Instant::now();
        assert!(process.terminate_and_wait(Duration::from_millis(200)).is_some());
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn redacts_tokens_in_error_text() {
        let cleaned = redact_secrets("failed with sk-ant-api03-1234567890abcdef please retry");
        assert!(!cleaned.contains("sk-ant-api03"));
        assert!(cleaned.contains("[redacted]"));
        let quoted = redact_secrets(r#"{"key":"github_pat_11FAKE0123456789","path":"/Users/me/sk-film"} (sk-proj-FAKE01234567)."#);
        assert_eq!(quoted, r#"{"key":"[redacted]","path":"/Users/me/sk-film"} ([redacted])."#);
    }
    #[test]
    fn muses_windows_launcher_is_seen_through() {
        let dir = std::env::temp_dir().join(format!("genshorts-muse-shim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("muse.cmd");
        std::fs::write(&shim, "@echo off\r\n\"%SystemRoot%\\powershell.exe\" -NoProfile -File \"%~dp0.muse-launcher.ps1\" %*\r\n").unwrap();
        assert_eq!(behind_shim(&shim), None, "nothing is installed yet");
        std::fs::write(dir.join(".muse-version"), "1.5.5-R11585.1\r\n").unwrap();
        assert_eq!(behind_shim(&shim), None, "what it runs is gone");
        let program = dir.join("muse-bin-1.5.5-R11585.1.exe");
        std::fs::write(&program, "").unwrap();
        assert_eq!(behind_shim(&shim), Some((program, None)));
        std::fs::write(dir.join(".muse-version"), "../../other").unwrap();
        assert_eq!(behind_shim(&shim), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn npm_shims_are_seen_through() {
        let dir = std::env::temp_dir().join(format!("genshorts-shim-{}", std::process::id()));
        let package = dir.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&package).unwrap();
        let shim = dir.join("codex.cmd");
        let text = "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\nendLocal & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\codex.js\" %*\r\n";
        std::fs::write(&shim, text).unwrap();
        assert_eq!(behind_shim(&shim), None, "what it runs is gone");
        std::fs::write(package.join("codex.js"), "").unwrap();
        assert_eq!(behind_shim(&shim), Some((PathBuf::from("node"), Some(package.join("codex.js")))));
        std::fs::write(&shim, text.replace("codex.js", "codex.exe")).unwrap();
        std::fs::write(package.join("codex.exe"), "").unwrap();
        assert_eq!(behind_shim(&shim), Some((package.join("codex.exe"), None)));
        assert_eq!(behind_shim(&package.join("codex.exe")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
