//! Process group lifecycle, stderr tailing, and friendly error formatting (zero unsafe).
use crate::detect::AgentKind;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_STDERR_BYTES: usize = 4096;

/// Wraps a child spawned in its own process group so stopping kills any nested helper servers
/// (for instance `opencode acp` spawns `serve --stdio`, and agents spawn `ai-video-editor mcp`).
pub(crate) struct ManagedProcess {
    child: Child,
    pgid: u32,
    stderr_tail: Arc<Mutex<String>>,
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
        let stderr_tail = Arc::new(Mutex::new(String::new()));
        let stderr_thread = child.stderr.take().map(|stderr| spawn_stderr_drainer(stderr, Arc::clone(&stderr_tail)));
        Ok(Self { child, pgid, stderr_tail, stderr_thread })
    }

    pub(crate) fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    pub(crate) fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub(crate) fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let status = self.child.wait()?;
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        Ok(status)
    }

    pub(crate) fn stderr_tail(&self) -> String {
        let raw = self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner()).clone();
        redact_secrets(&raw)
    }

    pub(crate) fn clear_stderr_tail(&self) {
        self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Sends SIGTERM to the entire process group, waits up to `grace`, then SIGKILLs and reaps.
    pub(crate) fn terminate_and_wait(&mut self, grace: Duration) -> Option<ExitStatus> {
        if let Ok(Some(status)) = self.child.try_wait() {
            if let Some(h) = self.stderr_thread.take() {
                let _ = h.join();
            }
            return Some(status);
        }

        signal_group(self.pgid, "TERM");
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if let Ok(Some(status)) = self.child.try_wait() {
                // Give a brief chance for siblings in the group to exit too.
                if let Some(h) = self.stderr_thread.take() {
                    let _ = h.join();
                }
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        signal_group(self.pgid, "KILL");
        let _ = self.child.kill();
        let status = self.child.wait().ok();
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        status
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        let _ = self.terminate_and_wait(Duration::from_millis(250));
    }
}

#[cfg(unix)]
fn signal_group(pgid: u32, signal: &str) {
    // Wait: using /bin/kill avoids any unsafe libc call while still signalling the process group.
    let mut kill = Command::new("/bin/kill");
    kill.args([format!("-{signal}"), "--".to_string(), format!("-{pgid}")]);
    let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Windows has no gentle way to ask a program without a window to stop.
#[cfg(windows)]
fn signal_group(pid: u32, _signal: &str) {
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut kill = command(&system.join("System32").join("taskkill.exe"));
    kill.args(["/T", "/F", "/PID", &pid.to_string()]);
    let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Ready to run `program`, without a console window popping up on Windows.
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
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    #[cfg(not(windows))]
    let _ = &mut cmd;
    cmd
}

/// npm on Windows installs programs as `.cmd` files, which can't be given text with line breaks.
/// This finds what one runs: a program, or Node and a script.
fn behind_shim(program: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if !program.extension()?.eq_ignore_ascii_case("cmd") {
        return None;
    }
    let dir = program.parent()?;
    let text = std::fs::read_to_string(program).ok()?;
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

fn spawn_stderr_drainer(stderr: ChildStderr, tail: Arc<Mutex<String>>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("ai-video-agent-stderr".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let mut guard = tail.lock().unwrap_or_else(|e| e.into_inner());
                        guard.push_str(&line);
                        if guard.len() > MAX_STDERR_BYTES {
                            let drop_to = guard.len() - MAX_STDERR_BYTES;
                            // Advance to a UTF-8 char boundary.
                            let mut idx = drop_to;
                            while idx < guard.len() && !guard.is_char_boundary(idx) {
                                idx += 1;
                            }
                            guard.drain(..idx);
                        }
                    }
                }
            }
        })
        .expect("spawn stderr drainer")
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
    const NEEDLES: &[&str] = &[
        "not signed in",
        "not logged in",
        "authentication required",
        "unauthorized",
        "invalid api key",
        "api key",
        "please sign in",
        "please login",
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
        let secret = (trimmed.starts_with("sk-") && trimmed.len() > 12)
            || (trimmed.starts_with("ghp_") && trimmed.len() > 12)
            || (trimmed.starts_with("gho_") && trimmed.len() > 12)
            || (trimmed.starts_with("AIza") && trimmed.len() > 16)
            || lower.starts_with("bearer_")
            || (lower.contains("token=") && trimmed.len() > 16)
            || (lower.contains("api_key=") && trimmed.len() > 16);
        if secret {
            out.push_str("[redacted]");
        } else {
            out.push_str(trimmed);
        }
        out.push_str(ws);
    }
    out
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
    fn redacts_tokens_in_error_text() {
        let cleaned = redact_secrets("failed with sk-ant-api03-1234567890abcdef please retry");
        assert!(!cleaned.contains("sk-ant-api03"));
        assert!(cleaned.contains("[redacted]"));
    }
    #[test]
    fn npm_shims_are_seen_through() {
        let dir = std::env::temp_dir().join(format!("aivideo-shim-{}", std::process::id()));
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
