//! A conversation with one agent.
use crate::detect::AgentKind;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub kind: AgentKind,
    /// The agent's executable.
    pub program: PathBuf,
    /// None: the agent's default.
    pub model: Option<String>,
    /// An empty scratch folder the agent runs in, so it never picks up a project's own config.
    pub cwd: PathBuf,
    /// This app's executable, run as `<exe> mcp --socket <socket>`.
    pub mcp_exe: PathBuf,
    pub socket: PathBuf,
    /// Continue an earlier conversation.
    pub resume: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// The agent's own conversation id, to resume later.
    Started { session_id: String },
    /// A piece of the reply, in order.
    Text(String),
    Thinking(String),
    ToolStarted { id: String, name: String, arguments: String },
    ToolFinished { id: String, ok: bool },
    /// The turn is over; the session can take another message.
    Finished,
    /// The turn failed, in words the user can act on ("Claude is not signed in: run `claude`
    /// in Terminal"). The session can take another message.
    Failed(String),
}

pub struct Session {
    _todo: (),
}

impl Session {
    /// Cheap; nothing runs until the first message. `on_event` is called from a background thread.
    pub fn new(config: SessionConfig, on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>) -> Self {
        let _ = (config, on_event);
        todo!("agent-bridge agent")
    }
    /// Starts a turn and returns at once. An error if one is running.
    pub fn send(&self, message: &str) -> Result<(), String> {
        let _ = message;
        todo!("agent-bridge agent")
    }
    pub fn is_busy(&self) -> bool {
        todo!("agent-bridge agent")
    }
    /// Stops the turn (kills the whole process group if it doesn't stop within 2 s); `Finished` follows.
    pub fn stop(&self) {
        todo!("agent-bridge agent")
    }
}
