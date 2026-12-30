//! Which agents are installed.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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

/// *Blocking*, a couple of seconds at most. Apps opened from Finder get a bare PATH, so this also
/// looks in ~/.local/bin, ~/.opencode/bin, ~/.bun/bin, ~/.cargo/bin, /opt/homebrew/bin,
/// /usr/local/bin and npm/volta/fnm/nvm's usual places. Installed ones first.
pub fn detect() -> Vec<AgentInfo> {
    todo!("agent-bridge agent")
}
