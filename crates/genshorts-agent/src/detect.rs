//! Which agents are installed.
use crate::secret::Secret;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    /// `claude -p` with stream-json in and out.
    Claude,
    /// `codex app-server`, which speaks JSON-RPC.
    Codex,
    /// These speak the Agent Client Protocol over stdio.
    OpenCode,
    Antigravity,
    Gemini,
    Cursor,
    Copilot,
    /// Muse Code, Meta's.
    Muse,
}

impl AgentKind {
    pub const ALL: [Self; 8] =
        [Self::Claude, Self::Codex, Self::OpenCode, Self::Antigravity, Self::Gemini, Self::Cursor, Self::Copilot, Self::Muse];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Antigravity => "Antigravity",
            Self::Gemini => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Copilot => "GitHub Copilot",
            Self::Muse => "Muse Code",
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
            Self::Muse => "muse",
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
            Self::Muse => "Install Muse Code (dev.meta.ai) and run `muse login` in Terminal.",
        }
    }

    /// What to run the agent with so it asks the user to sign in.
    pub fn sign_in_args(self) -> &'static [&'static str] {
        match self {
            Self::Claude | Self::OpenCode => &["auth", "login"],
            Self::Codex | Self::Antigravity | Self::Cursor | Self::Copilot | Self::Muse => &["login"],
            // It asks when it starts.
            Self::Gemini => &[],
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
            Self::Muse => "Muse is not signed in: run `muse login` in Terminal.",
        }
    }
}

/// How hard a model thinks before it answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentModel {
    pub id: String,
    /// With its version: "Opus 5.6".
    pub label: String,
    /// Weakest first. Empty: the model has no such setting.
    pub efforts: Vec<AgentEffort>,
    /// The one the agent would use itself, when it says.
    pub usual_effort: Option<String>,
    /// An earlier version, shown after "Show more".
    pub older: bool,
    /// Whose models these are, for an agent that offers several: "OpenCode Go".
    pub group: Option<String>,
}

impl AgentModel {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), ..Self::default() }
    }

    /// What the agent would use itself, else medium or the closest thing the model has.
    pub fn default_effort(&self) -> Option<&AgentEffort> {
        let usual = self.usual_effort.as_deref().and_then(|e| self.effort(e));
        usual.or_else(|| self.effort("medium")).or_else(|| self.efforts.first())
    }

    pub fn effort(&self, id: &str) -> Option<&AgentEffort> {
        self.efforts.iter().find(|e| e.id == id)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(into = "Saved")]
pub struct AgentInfo {
    pub kind: AgentKind,
    pub label: &'static str,
    /// None: not installed.
    pub path: Option<PathBuf>,
    /// False: it is there, but hasn't said anything about itself yet.
    pub checked: bool,
    pub version: Option<String>,
    /// Empty: only the agent's own default. The first is the default.
    pub models: Vec<AgentModel>,
    /// The agent's own account. None: there is no way to ask without starting a conversation.
    pub signed_in: Option<bool>,
    /// It is used with a token the person gave the app, whether it is signed in or not.
    pub token: bool,
    /// "Claude Pro", when the agent says.
    pub plan: Option<String>,
    /// One line on how to install or sign in, shown when it's missing.
    pub setup_hint: &'static str,
}

impl AgentInfo {
    /// Installed, and with a token or not known to be signed out.
    pub fn ready(&self) -> bool {
        self.checked && self.path.is_some() && (self.token || self.signed_in != Some(false))
    }

    /// Where it belongs among the others: installed ones first.
    pub fn place(&self) -> (bool, Option<usize>) {
        (self.path.is_none(), AgentKind::ALL.iter().position(|k| *k == self.kind))
    }

    fn unchecked(kind: AgentKind, path: Option<PathBuf>) -> Self {
        Self {
            kind,
            label: kind.label(),
            checked: path.is_none(),
            path,
            version: None,
            models: Vec::new(),
            signed_in: None,
            token: false,
            plan: None,
            setup_hint: kind.setup_hint(),
        }
    }
}

/// What is kept of an agent from one launch to the next.
#[derive(Serialize, Deserialize)]
struct Saved {
    kind: AgentKind,
    path: Option<PathBuf>,
    version: Option<String>,
    models: Vec<AgentModel>,
    signed_in: Option<bool>,
    #[serde(default)]
    token: bool,
    plan: Option<String>,
}

impl<'de> Deserialize<'de> for AgentInfo {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let Saved { kind, path, version, models, signed_in, token, plan } = Saved::deserialize(from)?;
        Ok(Self { checked: true, version, models, signed_in, token, plan, ..Self::unchecked(kind, path) })
    }
}

impl From<AgentInfo> for Saved {
    fn from(a: AgentInfo) -> Self {
        let AgentInfo { kind, path, version, models, signed_in, token, plan, .. } = a;
        Self { kind, path, version, models, signed_in, token, plan }
    }
}

/// *Blocking*, usually about 5 s: some agents fetch their model list. Looks wherever the user's own
/// shell would. Installed ones first.
pub fn detect() -> Vec<AgentInfo> {
    detect_with(&[], |_| {})
}

/// As [`detect`], telling of each agent as soon as it is found and again when it has answered.
/// `known` is what an earlier search came to: one that can't list its models now keeps those.
pub fn detect_with(known: &[AgentInfo], found: impl FnMut(&AgentInfo)) -> Vec<AgentInfo> {
    detect_using(known, &[], found)
}

/// As [`detect_with`]; those in `tokens` are used with a token instead of their own account.
pub fn detect_using(known: &[AgentInfo], tokens: &[(AgentKind, Secret)], mut found: impl FnMut(&AgentInfo)) -> Vec<AgentInfo> {
    let dirs = crate::path::look_again();
    let mut agents = Vec::new();
    for kind in AgentKind::ALL {
        let path = find_binary(kind.binary_name(), &dirs);
        let before = known.iter().find(|a| a.kind == kind && a.path == path);
        let mut agent = before.cloned().unwrap_or_else(|| AgentInfo::unchecked(kind, path));
        agent.token = token_for(kind, tokens).is_some();
        agents.push(agent);
    }
    agents.iter().for_each(&mut found);

    let (tx, answers) = std::sync::mpsc::channel();
    for (at, agent) in agents.iter().enumerate() {
        let (tx, kind, known) = (tx.clone(), agent.kind, agent.models.clone());
        let Some(path) = agent.path.clone() else { continue };
        let token = token_for(kind, tokens).cloned();
        std::thread::spawn(move || {
            let _ = tx.send((at, probe_agent(kind, path, known, token.as_ref())));
        });
    }
    drop(tx);
    for (at, answer) in answers {
        found(&answer);
        agents[at] = answer;
    }
    for agent in &mut agents {
        agent.checked = true;
    }
    agents.sort_by_key(AgentInfo::place);
    agents
}

fn token_for(kind: AgentKind, tokens: &[(AgentKind, Secret)]) -> Option<&Secret> {
    tokens.iter().find(|(k, _)| *k == kind).map(|(_, token)| token)
}

/// *Blocking*. Asks one agent alone: it was just installed, or its account has changed.
pub fn look_at(kind: AgentKind, path: PathBuf, token: Option<&Secret>) -> AgentInfo {
    probe_agent(kind, path, Vec::new(), token)
}

fn probe_agent(kind: AgentKind, path: PathBuf, known: Vec<AgentModel>, token: Option<&Secret>) -> AgentInfo {
    let version_path = path.clone();
    let version_handle = std::thread::spawn(move || {
        run_quick(&version_path, &["--version"], Duration::from_millis(2500))
            .as_deref()
            .and_then(parse_version)
    });

    let mut signed_in = None;
    let mut plan = None;
    let mut models = match kind {
        AgentKind::Claude => {
            let status_path = path.clone();
            let status = std::thread::spawn(move || {
                // Prints its answer but exits non-zero when signed out.
                run_with_input(&status_path, &["auth", "status"], None, Duration::from_secs(8), |_| false)
            });
            let models = claude_models(&path, token);
            let status = status.join().ok().flatten();
            let status = status.and_then(|out| serde_json::from_str::<Value>(&out).ok());
            signed_in = status.as_ref().and_then(|s| s["loggedIn"].as_bool());
            plan = status.as_ref().and_then(|s| s["subscriptionType"].as_str()).map(claude_plan);
            models
        }
        AgentKind::OpenCode => {
            let mut command = crate::proc::command(&path);
            command.arg("models");
            crate::secret::give(kind, token, &mut command);
            run_command(command, None, Duration::from_secs(8), |_| false)
                .filter(|(_, ok)| *ok)
                .map(|(out, _)| parse_model_lines(&out))
                .unwrap_or_default()
        }
        // Asks its server; about 5 s when cold. It only has a list when signed in.
        AgentKind::Antigravity => {
            let models = run_quick(&path, &["models"], Duration::from_secs(12))
                .map(|out| group_efforts(parse_model_lines(&out)))
                .unwrap_or_default();
            signed_in = (!models.is_empty()).then_some(true);
            models
        }
        AgentKind::Codex => {
            let found = crate::codex::probe(&path);
            (signed_in, plan) = (found.signed_in, found.plan);
            found.models
        }
        AgentKind::Cursor => {
            signed_in = crate::sign_in::signed_in(kind, &path);
            Vec::new()
        }
        AgentKind::Muse => {
            let (models, says) = muse_models(&path, token);
            signed_in = says;
            models
        }
        AgentKind::Gemini | AgentKind::Copilot => Vec::new(),
    };
    if models.is_empty() {
        models = known;
    }
    if models.is_empty() && kind == AgentKind::Claude {
        // Older versions don't say, but have always taken these.
        let names = [("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku"), ("fable", "Fable")];
        models = names.map(|(id, label)| AgentModel::new(id, label)).to_vec();
    }

    let version = version_handle.join().ok().flatten();
    AgentInfo { checked: true, version, models, signed_in, token: token.is_some(), plan, ..AgentInfo::unchecked(kind, Some(path)) }
}

fn claude_plan(subscription: &str) -> String {
    let mut chars = subscription.chars();
    let name: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    format!("Claude {name}")
}

/// Claude Code lists its models when a conversation is set up; no message is sent and nothing is
/// charged. Older versions don't answer.
fn claude_models(path: &Path, token: Option<&Secret>) -> Vec<AgentModel> {
    let ask = "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";
    let args = [
        "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
        "--strict-mcp-config", "--setting-sources", "", "--tools", "",
    ];
    let answered = |line: &str| line.contains("control_response");
    let mut command = crate::proc::command(path);
    command.args(args).current_dir(std::env::temp_dir());
    crate::secret::give(AgentKind::Claude, token, &mut command);
    let output = run_command(command, Some(ask), Duration::from_secs(12), answered);
    output.map(|(out, _)| parse_claude_models(&out)).unwrap_or_default()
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
            ..AgentModel::default()
        };
        if Some(id) == default { models.insert(0, model) } else { models.push(model) }
    }
    models
}

/// Muse lists its models when a conversation is set up, and won't set one up when signed out. No
/// message is sent, and the conversation is not kept.
pub(crate) fn muse_models(path: &Path, token: Option<&Secret>) -> (Vec<AgentModel>, Option<bool>) {
    let cwd = std::env::temp_dir();
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1, "clientCapabilities": {} } });
    let begin = json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": cwd, "mcpServers": [] } });
    let mut command = crate::proc::command(path);
    command.args(["acp", "--no-session-log"]).current_dir(&cwd);
    crate::secret::give(AgentKind::Muse, token, &mut command);
    let answered = |line: &str| serde_json::from_str::<Value>(line).is_ok_and(|v| v["id"] == 2);
    let output = run_command(command, Some(&format!("{hello}\n{begin}\n")), Duration::from_secs(12), answered);
    output.map(|(out, _)| parse_muse_models(&out)).unwrap_or_default()
}

fn parse_muse_models(output: &str) -> (Vec<AgentModel>, Option<bool>) {
    let mut lines = output.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let Some(reply) = lines.find(|v| v["id"] == 2) else { return Default::default() };
    if reply["error"]["code"] == crate::acp::SIGN_IN_NEEDED {
        return (Vec::new(), Some(false));
    }
    let options = reply["result"]["configOptions"].as_array().into_iter().flatten();
    let Some(list) = options.into_iter().find(|o| o["category"] == "model") else { return Default::default() };
    let mut models = Vec::new();
    for id in list["options"].as_array().into_iter().flatten().filter_map(|o| o["value"].as_str()) {
        // It doesn't say which efforts a model has, but all of its own have these.
        let efforts = ["low", "medium", "high", "xhigh", "max"].map(|id| AgentEffort { id: id.into(), model: None });
        let model = AgentModel { efforts: efforts.into(), ..AgentModel::new(id, readable_name(id)) };
        if list["currentValue"] == id { models.insert(0, model) } else { models.push(model) }
    }
    let signed_in = (!models.is_empty()).then_some(true);
    (models, signed_in)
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

pub(crate) fn find_binary(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    let tries = dirs.iter().flat_map(|dir| endings.iter().map(move |end| dir.join(format!("{name}{end}"))));
    tries.into_iter().find(|p| is_executable(p))
}

pub(crate) fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runs = true;
    meta.is_file() && runs
}

pub(crate) fn run_quick(program: &Path, args: &[&str], timeout: Duration) -> Option<String> {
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

/// What a program printed and whether it ended well. None: it took too long, and was stopped with
/// everything it had started.
pub(crate) fn run_command(
    mut command: Command,
    input: Option<&str>,
    timeout: Duration,
    enough: impl Fn(&str) -> bool + Send + 'static,
) -> Option<(String, bool)> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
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
    // Not waited for: something the program started may keep its output open for as long as it likes.
    std::thread::spawn(move || {
        let mut output = String::new();
        let mut line = Vec::new();
        let mut lines = BufReader::new(stdout.take(4 * 1024 * 1024));
        while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line);
            output.push_str(&text);
            if enough(&text) {
                break;
            }
            line.clear();
        }
        let _ = tx.send(output);
    });

    let output = rx.recv_timeout(timeout).ok();
    drop(stdin);
    // It has closed its output or given its answer; let it leave by itself, but not for long.
    let deadline = Instant::now() + if output.is_some() { Duration::from_millis(500) } else { Duration::ZERO };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                crate::proc::signal_group(child.id(), "KILL");
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    output.map(|output| (output, status.is_some_and(|s| s.success())))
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
    fn muse_says_its_models_and_whether_it_is_signed_in() {
        // As captured from Muse 1.5.5.
        let hello = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#;
        let out = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"log in to Muse before opening a session"}}"#;
        assert_eq!(parse_muse_models(&format!("{hello}\n{out}\n")), (Vec::new(), Some(false)));
        let list = concat!(
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","configOptions":["#,
            r#"{"id":"mode","category":"mode","currentValue":"onRequest","options":[{"value":"allowAll","name":"Allow all"}]},"#,
            r#"{"id":"model","category":"model","currentValue":"muse-wonder-1.0","options":["#,
            r#"{"value":"muse-ember-1.1","name":"muse-ember-1.1"},{"value":"muse-wonder-1.0","name":"muse-wonder-1.0"}]}]}}"#,
        );
        let (models, signed_in) = parse_muse_models(&format!("{hello}\n{list}\n"));
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!((labels, signed_in), (vec!["Muse Wonder 1.0", "Muse Ember 1.1"], Some(true)), "its own choice comes first");
        assert_eq!(models[0].default_effort().map(|e| e.id.as_str()), Some("medium"));
        assert_eq!(parse_muse_models(hello), (Vec::new(), None), "no answer is not a no");
    }

    #[test]
    fn what_was_found_can_be_kept_until_the_next_launch() {
        let mut agent = AgentInfo::unchecked(AgentKind::Antigravity, Some("/bin/agy".into()));
        assert!(!agent.checked && !agent.ready(), "it hasn't said a word yet");
        agent.checked = true;
        agent.models = group_efforts(parse_model_lines("gemini-helium-low\tGemini Helium (Low)\n"));
        agent.plan = Some("Pro".into());
        let text = serde_json::to_string(&[&agent]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<AgentInfo>>(&text).unwrap(), [agent.clone()]);
        assert!(agent.ready());
        assert!(serde_json::from_str::<Vec<AgentInfo>>(r#"[{"kind":"a_new_one"}]"#).is_err(), "a later version's is not misread");
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_that_cant_be_asked_keeps_its_models() {
        let program = std::env::temp_dir().join(format!("genshorts-offline-{}", std::process::id()));
        std::fs::write(&program, "#!/bin/sh\n[ \"$1\" = --version ] && echo 1.6.7\n").unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let known = vec![AgentModel::new("gemini-helium", "Gemini Helium")];
        let agent = probe_agent(AgentKind::Antigravity, program.clone(), known.clone(), None);
        assert_eq!((agent.models, agent.version.as_deref()), (known, Some("1.6.7")));
        assert_eq!(probe_agent(AgentKind::Claude, program.clone(), Vec::new(), None).models.len(), 4, "its names never change");
        std::fs::remove_file(&program).unwrap();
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

        // Not even one that leaves a helper behind which keeps its output open.
        let sh = |script: &str| run_with_input(Path::new("/bin/sh"), &["-c", script], None, Duration::from_millis(300), |_| false);
        let started = Instant::now();
        assert_eq!(sh("sleep 20 & echo hi"), None);
        assert_eq!(sh("printf 'caf\\351\\n'; echo two").as_deref(), Some("caf\u{fffd}\ntwo\n"));
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }
}
