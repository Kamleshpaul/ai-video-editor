//! Which agents are installed.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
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
            Self::OpenCode => "Install OpenCode (opencode.ai) and run `opencode auth login`.",
            Self::Antigravity => "Install Antigravity CLI and run `agy login` in Terminal.",
            Self::Gemini => "Install Gemini CLI (`npm i -g @google/gemini-cli`) and run `gemini` to sign in.",
            Self::Cursor => "Install Cursor CLI (`cursor-agent`) and run `cursor-agent login`.",
            Self::Copilot => "Install GitHub Copilot CLI (`npm i -g @github/copilot`) and run `copilot` to sign in.",
        }
    }

    /// What to run the agent with so it asks the user to sign in.
    pub fn sign_in_args(self) -> &'static [&'static str] {
        match self {
            Self::Claude | Self::OpenCode => &["auth", "login"],
            Self::Codex | Self::Antigravity | Self::Cursor => &["login"],
            // These ask when they start.
            Self::Gemini | Self::Copilot => &[],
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

/// How hard a model thinks before it answers.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentEffort {
    /// The agent's own word: "low", "medium", "high", "xhigh", "max".
    pub id: String,
    /// Agents that sell each effort as its own model: the model to ask for instead.
    pub model: Option<String>,
}

impl AgentEffort {
    pub fn label(&self) -> String {
        match self.id.as_str() {
            "xhigh" => "Extra High".into(),
            other => {
                let mut chars = other.chars();
                chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentModel {
    pub id: String,
    /// With its version: "Opus 5.6".
    pub label: String,
    /// Weakest first. Empty: the model has no such setting.
    pub efforts: Vec<AgentEffort>,
    /// An earlier version, shown after "Show more".
    pub older: bool,
    /// Whose models these are, for an agent that offers several: "OpenCode Go".
    pub group: Option<String>,
}

impl AgentModel {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), ..Self::default() }
    }

    /// Medium, or the closest thing the model has.
    pub fn default_effort(&self) -> Option<&AgentEffort> {
        self.effort("medium").or_else(|| self.efforts.first())
    }

    pub fn effort(&self, id: &str) -> Option<&AgentEffort> {
        self.efforts.iter().find(|e| e.id == id)
    }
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
    /// None: the agent has no way to ask without starting a conversation.
    pub signed_in: Option<bool>,
    /// "Claude Pro", when the agent says.
    pub plan: Option<String>,
    /// One line on how to install or sign in, shown when it's missing.
    pub setup_hint: &'static str,
}

impl AgentInfo {
    /// Installed, and not known to be signed out.
    pub fn ready(&self) -> bool {
        self.path.is_some() && self.signed_in != Some(false)
    }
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
        signed_in: None,
        plan: None,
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

    let mut signed_in = None;
    let mut plan = None;
    let models = match kind {
        AgentKind::Claude => {
            let status_path = path.clone();
            let status = std::thread::spawn(move || {
                // Prints its answer but exits non-zero when signed out.
                run_with_input(&status_path, &["auth", "status"], None, Duration::from_secs(8), |_| false)
            });
            let models = claude_models(&path);
            let status = status.join().ok().flatten();
            let status = status.and_then(|out| serde_json::from_str::<Value>(&out).ok());
            signed_in = status.as_ref().and_then(|s| s["loggedIn"].as_bool());
            plan = status.as_ref().and_then(|s| s["subscriptionType"].as_str()).map(claude_plan);
            models
        }
        AgentKind::OpenCode => run_quick(&path, &["models"], Duration::from_secs(8))
            .map(|out| parse_model_lines(&out))
            .unwrap_or_default(),
        // Asks its server; about 5 s when cold. It only has a list when signed in.
        AgentKind::Antigravity => {
            let models = run_quick(&path, &["models"], Duration::from_secs(12))
                .map(|out| group_efforts(parse_model_lines(&out)))
                .unwrap_or_default();
            signed_in = (!models.is_empty()).then_some(true);
            models
        }
        _ => Vec::new(),
    };

    let version = version_handle.join().ok().flatten();

    AgentInfo {
        kind,
        label: kind.label(),
        path: Some(path),
        version,
        models,
        signed_in,
        plan,
        setup_hint: kind.setup_hint(),
    }
}

fn claude_plan(subscription: &str) -> String {
    let mut chars = subscription.chars();
    let name: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    format!("Claude {name}")
}

/// Claude Code lists its models when a conversation is set up; no message is sent and nothing is
/// charged. Older versions don't answer, so there are always the plain names to fall back on.
fn claude_models(path: &Path) -> Vec<AgentModel> {
    let ask = "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";
    let args = [
        "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
        "--strict-mcp-config", "--setting-sources", "", "--tools", "",
    ];
    let answered = |line: &str| line.contains("control_response");
    let models = run_with_input(path, &args, Some(ask), Duration::from_secs(12), answered)
        .map(|out| parse_claude_models(&out))
        .unwrap_or_default();
    if models.is_empty() {
        return [("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku"), ("fable", "Fable")]
            .map(|(id, label)| AgentModel::new(id, label))
            .to_vec();
    }
    models
}

pub(crate) fn parse_claude_models(output: &str) -> Vec<AgentModel> {
    let reply = output
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["type"] == "control_response");
    let Some(list) = reply.as_ref().and_then(|r| r["response"]["response"]["models"].as_array()) else {
        return Vec::new();
    };
    // "default" is another name for one of the others.
    let default = list.iter().find(|m| m["value"] == "default").and_then(|m| m["resolvedModel"].as_str());
    let mut models: Vec<AgentModel> = Vec::new();
    for m in list.iter().filter(|m| m["value"] != "default") {
        let (Some(value), Some(label)) = (m["value"].as_str(), m["displayName"].as_str()) else { continue };
        // The full id pins the version we show; an alias could move to another under us.
        let id = m["resolvedModel"].as_str().unwrap_or(value);
        if models.iter().any(|have| have.id == id) {
            continue;
        }
        let efforts = m["supportedEffortLevels"].as_array().into_iter().flatten();
        let model = AgentModel {
            id: id.into(),
            label: label.into(),
            efforts: efforts
                .filter_map(Value::as_str)
                .map(|e| AgentEffort { id: e.into(), model: None })
                .collect(),
            older: m["overflow"].as_bool().unwrap_or(false),
            group: None,
        };
        if Some(id) == default { models.insert(0, model) } else { models.push(model) }
    }
    models
}

/// Antigravity lists "Gemini Helium (High)", "Gemini Helium (Low)"… as separate models. That's one
/// model with a choice of effort.
pub(crate) fn group_efforts(list: Vec<AgentModel>) -> Vec<AgentModel> {
    const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let rank = |id: &str| LEVELS.iter().position(|l| *l == id);
    let mut out: Vec<AgentModel> = Vec::new();
    for m in list {
        let Some((base, level)) = m.id.rsplit_once('-').filter(|(_, level)| rank(level).is_some()) else {
            out.push(m);
            continue;
        };
        let effort = AgentEffort { id: level.into(), model: Some(m.id.clone()) };
        if let Some(have) = out.iter_mut().find(|have| have.id == base) {
            have.efforts.push(effort);
            have.efforts.sort_by_key(|e| rank(&e.id));
            continue;
        }
        let label = m.label.rsplit_once(" (").map_or(m.label.as_str(), |(name, _)| name);
        out.push(AgentModel { efforts: vec![effort], ..AgentModel::new(base, label) });
    }
    out
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_os) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_os));
    }
    if let Some(home) = std::env::home_dir() {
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
    if cfg!(windows) {
        let under = |var: &str, rest: &str| std::env::var_os(var).map(|dir| PathBuf::from(dir).join(rest));
        dirs.extend(under("APPDATA", "npm"));
        dirs.extend(under("LOCALAPPDATA", "Microsoft/WinGet/Links"));
        dirs.extend(under("LOCALAPPDATA", "pnpm"));
        dirs.extend(under("LOCALAPPDATA", "Volta/bin"));
        dirs.extend(under("USERPROFILE", "scoop/shims"));
        dirs.extend(under("ProgramFiles", "nodejs"));
        dirs.extend(under("ProgramData", "chocolatey/bin"));
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    }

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
    let endings: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    let tries = dirs.iter().flat_map(|dir| endings.iter().map(move |end| dir.join(format!("{name}{end}"))));
    tries.into_iter().find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runs = true;
    meta.is_file() && runs
}

fn run_quick(program: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut command = crate::proc::command(program);
    command.args(args);
    let (output, ok) = run_command(command, None, timeout, |_| false)?;
    ok.then_some(output)
}

/// Whatever the program printed, however it exited. Stops it once a line satisfies `enough`.
fn run_with_input(
    program: &Path,
    args: &[&str],
    input: Option<&str>,
    timeout: Duration,
    enough: impl Fn(&str) -> bool + Send + 'static,
) -> Option<String> {
    let mut command = crate::proc::command(program);
    // Somewhere with no project settings to pick up.
    command.args(args).current_dir(std::env::temp_dir());
    run_command(command, input, timeout, enough).map(|(output, _)| output)
}

fn run_command(
    mut command: Command,
    input: Option<&str>,
    timeout: Duration,
    enough: impl Fn(&str) -> bool + Send + 'static,
) -> Option<(String, bool)> {
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Held open: closing it would tell the program to finish before it has answered.
    let mut stdin = child.stdin.take();
    if let (Some(pipe), Some(text)) = (stdin.as_mut(), input) {
        let _ = pipe.write_all(text.as_bytes()).and_then(|()| pipe.flush());
    }

    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let mut lines = BufReader::new(stdout.take(4 * 1024 * 1024));
        loop {
            let from = buf.len();
            match lines.read_line(&mut buf) {
                Ok(n) if n > 0 => {
                    if enough(&buf[from..]) {
                        break;
                    }
                }
                _ => break,
            }
        }
        let _ = tx.send(());
        buf
    });

    let in_time = rx.recv_timeout(timeout).is_ok();
    drop(stdin);
    // It has closed its output or given its answer; let it leave by itself, but not for long.
    let deadline = Instant::now() + if in_time { Duration::from_millis(500) } else { Duration::ZERO };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let output = reader.join().ok()?;
    in_time.then(|| (output, status.is_some_and(|s| s.success())))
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
        if models.iter().any(|m: &AgentModel| m.id == id) {
            continue;
        }
        let (provider, name) = id.split_once('/').map_or((None, id), |(p, name)| (Some(p), name));
        let label = if label.is_empty() { readable_name(name) } else { label.to_string() };
        models.push(AgentModel { group: provider.map(provider_name), ..AgentModel::new(id, label) });
    }
    models
}

fn provider_name(id: &str) -> String {
    match id {
        "opencode" => "OpenCode Zen".into(),
        "opencode-go" => "OpenCode Go".into(),
        "openrouter" => "OpenRouter".into(),
        "github-copilot" => "GitHub Copilot".into(),
        _ => readable_name(id),
    }
}

/// "claude-haiku-5-5" as people write it: "Claude Haiku 5.5".
fn readable_name(id: &str) -> String {
    let is_number = |w: &str| w.len() <= 2 && w.bytes().all(|b| b.is_ascii_digit());
    let mut out = String::new();
    let mut after_number = false;
    for word in id.split(['-', '/', '_']).filter(|w| !w.is_empty()) {
        let number = is_number(word);
        if !out.is_empty() {
            out.push(if number && after_number { '.' } else { ' ' });
        }
        after_number = number;
        match word {
            "gpt" | "glm" | "vl" | "ai" | "xai" => out.push_str(&word.to_uppercase()),
            "deepseek" => out.push_str("DeepSeek"),
            "minimax" => out.push_str("MiniMax"),
            "mimo" => out.push_str("MiMo"),
            "longcat" => out.push_str("LongCat"),
            "openai" => out.push_str("OpenAI"),
            // A version keeps its small v: "V4.1" isn't how it's written.
            _ if word.starts_with('v') && word[1..].starts_with(|c: char| c.is_ascii_digit()) => out.push_str(word),
            _ => {
                let mut letters = word.chars();
                out.extend(letters.next().map(|c| c.to_ascii_uppercase()));
                out.push_str(letters.as_str());
            }
        }
    }
    out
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
        assert_eq!(models[0].label, "Claude Haiku 5.5");
        assert_eq!(models[0].group.as_deref(), Some("OpenCode Go"));
        assert_eq!(models[1].label, "DeepSeek v4.1 Flash");
        assert_eq!(models[2].group, None);
        assert_eq!(readable_name("gpt-6-luna"), "GPT 6 Luna");
        assert_eq!(readable_name("nemotron-3.5-super-vl-free"), "Nemotron 3.5 Super VL Free");
        assert_eq!(models[2].id, "gemini-2.5-pro");
        assert_eq!(models[2].label, "Gemini 2.5 Pro");
    }

    #[test]
    fn claude_models_carry_version_and_efforts() {
        let reply = concat!(
            r#"{"type":"system","subtype":"init"}"#, "\n",
            r#"{"type":"control_response","response":{"response":{"models":["#,
            r#"{"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)"},"#,
            r#"{"value":"sonnet","resolvedModel":"claude-sonnet-5-6","displayName":"Sonnet 5.6","supportedEffortLevels":["low","medium","xhigh"]},"#,
            r#"{"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus 5.6","supportedEffortLevels":["low","medium"]},"#,
            r#"{"value":"claude-haiku-4-5","resolvedModel":"claude-haiku-4-5","displayName":"Haiku 4.5","overflow":true}]}}}"#,
        );
        let models = parse_claude_models(reply);
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["Opus 5.6", "Sonnet 5.6", "Haiku 4.5"], "the default comes first");
        assert_eq!(models[1].id, "claude-sonnet-5-6");
        assert_eq!(models[1].default_effort().map(AgentEffort::label).as_deref(), Some("Medium"));
        assert_eq!(models[1].effort("xhigh").map(AgentEffort::label).as_deref(), Some("Extra High"));
        assert!(models[2].older && models[2].default_effort().is_none());
        assert!(parse_claude_models("not json\n{}").is_empty());
    }

    #[test]
    fn one_model_per_effort_becomes_one_model() {
        let models = group_efforts(parse_model_lines(
            "gemini-helium-high\tGemini Helium (High)\ngemini-helium-low\tGemini Helium (Low)\ngemini-2.5-pro\tGemini 2.5 Pro\n",
        ));
        assert_eq!(models.len(), 2);
        assert_eq!((models[0].id.as_str(), models[0].label.as_str()), ("gemini-helium", "Gemini Helium"));
        let efforts: Vec<&str> = models[0].efforts.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(efforts, ["low", "high"]);
        assert_eq!(models[0].efforts[1].model.as_deref(), Some("gemini-helium-high"));
        assert!(models[1].efforts.is_empty());
    }

    #[test]
    fn a_program_that_never_answers_is_given_up_on() {
        let started = Instant::now();
        let quiet = run_with_input(Path::new("/bin/sleep"), &["30"], None, Duration::from_millis(200), |_| false);
        assert_eq!(quiet, None);
        let echoed = run_with_input(Path::new("/bin/cat"), &[], Some("hello\n"), Duration::from_secs(5), |l| l == "hello\n");
        assert_eq!(echoed.as_deref(), Some("hello\n"));
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
