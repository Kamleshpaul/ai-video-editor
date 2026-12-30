//! Which agents are installed.
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    /// `claude -p` with stream-json in and out.
    Claude,
    /// `codex exec --json`.
    Codex,
    /// These speak the Agent Client Protocol over stdio.
    OpenCode,
    Antigravity,
    Gemini,
    Cursor,
    Copilot,
}

impl AgentKind {
    pub const ALL: [Self; 7] =
        [Self::Claude, Self::Codex, Self::OpenCode, Self::Antigravity, Self::Gemini, Self::Cursor, Self::Copilot];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Antigravity => "Antigravity",
            Self::Gemini => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Copilot => "GitHub Copilot",
        }
    }

    pub(crate) fn binary_name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Antigravity => "agy",
            Self::Gemini => "gemini",
            Self::Cursor => "cursor-agent",
            Self::Copilot => "copilot",
        }
    }

    pub(crate) fn setup_hint(self) -> &'static str {
        match self {
            Self::Claude => "Install Claude Code and run `claude` in Terminal to sign in.",
            Self::Codex => "Install Codex CLI (`npm i -g @openai/codex`) and run `codex login`.",
            Self::OpenCode => "Install OpenCode (`brew install opencode` or opencode.ai) and run `opencode auth login`.",
            Self::Antigravity => "Install Antigravity CLI and run `agy login` in Terminal.",
            Self::Gemini => "Install Gemini CLI (`npm i -g @google/gemini-cli`) and run `gemini` to sign in.",
            Self::Cursor => "Install Cursor CLI (`cursor-agent`) and run `cursor-agent login`.",
            Self::Copilot => "Install GitHub Copilot CLI (`npm i -g @github/copilot`) and run `copilot` to sign in.",
        }
    }

    pub(crate) fn sign_in_hint(self) -> &'static str {
        match self {
            Self::Claude => "Claude is not signed in: run `claude` in Terminal.",
            Self::Codex => "Codex is not signed in: run `codex login` in Terminal.",
            Self::OpenCode => "OpenCode is not signed in: run `opencode auth login` in Terminal.",
            Self::Antigravity => "Antigravity is not signed in: run `agy login` in Terminal.",
            Self::Gemini => "Gemini CLI is not signed in: run `gemini` in Terminal.",
            Self::Cursor => "Cursor is not signed in: run `cursor-agent login` in Terminal.",
            Self::Copilot => "Copilot is not signed in: run `copilot` in Terminal.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentModel {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    pub kind: AgentKind,
    pub label: &'static str,
    /// None: not installed.
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    /// Empty: only the agent's own default. The first is the default.
    pub models: Vec<AgentModel>,
    /// One line on how to install or sign in, shown when it's missing.
    pub setup_hint: &'static str,
}

/// *Blocking*, usually about 5 s: some agents fetch their model list. Apps opened from Finder get a bare PATH, so this also
/// looks in ~/.local/bin, ~/.opencode/bin, ~/.bun/bin, ~/.cargo/bin, /opt/homebrew/bin,
/// /usr/local/bin and npm/volta/fnm/nvm's usual places. Installed ones first.
pub fn detect() -> Vec<AgentInfo> {
    let dirs = search_dirs();
    let handles: Vec<_> = AgentKind::ALL
        .into_iter()
        .map(|kind| {
            let path = find_binary(kind.binary_name(), &dirs);
            std::thread::spawn(move || probe_agent(kind, path))
        })
        .collect();

    let mut infos: Vec<AgentInfo> = handles
        .into_iter()
        .zip(AgentKind::ALL)
        .map(|(h, kind)| h.join().unwrap_or_else(|_| empty_info(kind)))
        .collect();

    infos.sort_by_key(|info| info.path.is_none());
    infos
}

fn empty_info(kind: AgentKind) -> AgentInfo {
    AgentInfo {
        kind,
        label: kind.label(),
        path: None,
        version: None,
        models: Vec::new(),
        setup_hint: kind.setup_hint(),
    }
}

fn probe_agent(kind: AgentKind, path: Option<PathBuf>) -> AgentInfo {
    let Some(path) = path else {
        return empty_info(kind);
    };

    let version_path = path.clone();
    let version_handle = std::thread::spawn(move || {
        run_quick(&version_path, &["--version"], Duration::from_millis(2500))
            .as_deref()
            .and_then(parse_version)
    });

    let models = match kind {
        AgentKind::Claude => claude_models(),
        AgentKind::OpenCode => run_quick(&path, &["models"], Duration::from_secs(8))
            .map(|out| parse_model_lines(&out))
            .unwrap_or_default(),
        // Asks its server; about 5 s when cold.
        AgentKind::Antigravity => run_quick(&path, &["models"], Duration::from_secs(12))
            .map(|out| parse_model_lines(&out))
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let version = version_handle.join().ok().flatten();

    AgentInfo {
        kind,
        label: kind.label(),
        path: Some(path),
        version,
        models,
        setup_hint: kind.setup_hint(),
    }
}

fn claude_models() -> Vec<AgentModel> {
    vec![
        AgentModel { id: "sonnet".into(), label: "Claude Sonnet".into() },
        AgentModel { id: "opus".into(), label: "Claude Opus".into() },
        AgentModel { id: "haiku".into(), label: "Claude Haiku".into() },
        AgentModel { id: "fable".into(), label: "Claude Fable".into() },
    ]
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_os) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_os));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".opencode/bin"));
        dirs.push(home.join(".bun/bin"));
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".volta/bin"));
        dirs.push(home.join(".npm-global/bin"));
        dirs.push(home.join(".npm/bin"));
        dirs.push(home.join(".local/share/fnm/aliases/default/bin"));
        dirs.push(home.join(".fnm/aliases/default/bin"));
        collect_versioned_bins(&home.join(".nvm/versions/node"), "bin", &mut dirs);
        collect_versioned_bins(&home.join(".local/share/fnm/node-versions"), "installation/bin", &mut dirs);
        collect_versioned_bins(&home.join(".fnm/node-versions"), "installation/bin", &mut dirs);
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.push(PathBuf::from("/bin"));

    // Deduplicate while preserving order.
    let mut seen = Vec::with_capacity(dirs.len());
    for d in dirs {
        if !d.as_os_str().is_empty() && !seen.contains(&d) {
            seen.push(d);
        }
    }
    seen
}

fn collect_versioned_bins(root: &Path, suffix: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    // Newer versions sort last; reverse so latest comes first.
    versions.sort();
    versions.reverse();
    for v in versions {
        let bin = v.join(suffix);
        if bin.is_dir() {
            out.push(bin);
        }
    }
}

fn find_binary(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

fn run_quick(program: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.by_ref().take(256 * 1024).read_to_string(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = reader.join().unwrap_or_default();
                return if status.success() { Some(output) } else { None };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

pub(crate) fn parse_version(raw: &str) -> Option<String> {
    let first = raw.lines().find(|l| !l.trim().is_empty())?.trim();
    if first.is_empty() {
        return None;
    }
    Some(first.chars().take(80).collect())
}

pub(crate) fn parse_model_lines(raw: &str) -> Vec<AgentModel> {
    let mut models = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Fetching")
            || trimmed.starts_with("Error:")
            || trimmed.starts_with("Usage:")
            || trimmed.starts_with("Available")
            || trimmed.starts_with("---")
        {
            continue;
        }
        // Handle either bare model id ("opencode-go/claude-haiku-5-5") or "id  label" columns.
        let (id, label) = if let Some((id, rest)) = trimmed.split_once('\t') {
            (id.trim(), rest.trim())
        } else if let Some(first) = trimmed.split_whitespace().next() {
            let rest = trimmed[first.len()..].trim();
            (first, rest)
        } else {
            continue;
        };
        if id.is_empty() || id.contains(':') {
            continue;
        }
        let readable = if label.is_empty() { humanize_model_id(id) } else { label.to_string() };
        if !models.iter().any(|m: &AgentModel| m.id == id) {
            models.push(AgentModel { id: id.to_string(), label: readable });
        }
    }
    models
}

fn humanize_model_id(id: &str) -> String {
    id.replace('/', " / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_and_model_lists() {
        assert_eq!(parse_version("\n  2.1.358 (Claude Code)\nmore").as_deref(), Some("2.1.358 (Claude Code)"));
        assert_eq!(parse_version("  \n "), None);

        let sample = "\
Fetching available models...
opencode-go/claude-haiku-5-5
opencode-go/deepseek-v4.1-flash
Error: ignore this
gemini-2.5-pro\tGemini 2.5 Pro
opencode-go/claude-haiku-5-5
";
        let models = parse_model_lines(sample);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "opencode-go/claude-haiku-5-5");
        assert_eq!(models[0].label, "opencode-go / claude-haiku-5-5");
        assert_eq!(models[2].id, "gemini-2.5-pro");
        assert_eq!(models[2].label, "Gemini 2.5 Pro");
    }

    #[test]
    fn claude_models_put_default_first() {
        let models = claude_models();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["sonnet", "opus", "haiku", "fable"]);
    }
}
