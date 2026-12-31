//! A conversation with one agent.
use crate::acp;
use crate::claude;
use crate::codex;
use crate::detect::AgentKind;
use crate::proc::ManagedProcess;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub kind: AgentKind,
    /// The agent's executable.
    pub program: PathBuf,
    /// None: the agent's default.
    pub model: Option<String>,
    /// An [`AgentEffort`](crate::AgentEffort) id. None: the agent's default.
    pub effort: Option<String>,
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
    /// `name` is one of [`crate::tools::TOOLS`]; an agent's internal tools aren't reported.
    ToolStarted { id: String, name: String, arguments: String },
    ToolFinished { id: String, ok: bool },
    /// The turn is over; the session can take another message.
    Finished,
    /// The turn failed, in words the user can act on ("Claude is not signed in: run `claude`
    /// in Terminal"). The session can take another message.
    Failed(String),
}

pub(crate) type EventSink = Arc<dyn Fn(AgentEvent) + Send + Sync>;

/// Shared control state between `Session` and the active turn thread.
pub(crate) struct TurnControl {
    pub busy: AtomicBool,
    pub stopping: AtomicBool,
    pub session_id: Mutex<Option<String>>,
    /// Live process handle for killing the whole process group on stop/drop.
    pub active_proc: Mutex<Option<Arc<Mutex<ManagedProcess>>>>,
    /// Optional cooperative cancel hook (e.g. ACP `session/cancel`).
    pub cancel_hook: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Optional persistent handle (for keeping Claude/ACP alive between turns).
    pub claude_conn: Mutex<Option<claude::ClaudeConn>>,
    pub acp_conn: Mutex<Option<acp::AcpConn>>,
}

impl TurnControl {
    fn new(resume: Option<String>) -> Self {
        Self {
            busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            session_id: Mutex::new(resume),
            active_proc: Mutex::new(None),
            cancel_hook: Mutex::new(None),
            claude_conn: Mutex::new(None),
            acp_conn: Mutex::new(None),
        }
    }

    pub(crate) fn set_session_id(&self, id: String, on_event: &EventSink) {
        let mut guard = self.session_id.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_deref() != Some(id.as_str()) {
            *guard = Some(id.clone());
            drop(guard);
            on_event(AgentEvent::Started { session_id: id });
        }
    }

    pub(crate) fn get_session_id(&self) -> Option<String> {
        self.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_active_proc(&self, proc: Option<Arc<Mutex<ManagedProcess>>>) {
        *self.active_proc.lock().unwrap_or_else(|e| e.into_inner()) = proc;
    }

    pub(crate) fn set_cancel_hook(&self, hook: Option<Box<dyn Fn() + Send + Sync>>) {
        *self.cancel_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook;
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    pub(crate) fn kill_active_proc(&self, grace: Duration) {
        if let Some(proc) = self.active_proc.lock().unwrap_or_else(|e| e.into_inner()).clone()
            && let Ok(mut guard) = proc.lock()
        {
            guard.terminate_and_wait(grace);
        }
    }

    fn clear_persistent_conns(&self) {
        let _ = self.claude_conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        let _ = self.acp_conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.set_cancel_hook(None);
        self.set_active_proc(None);
    }
}

pub struct Session {
    config: SessionConfig,
    on_event: EventSink,
    ctrl: Arc<TurnControl>,
}

/// Reports tool calls under our own names, and leaves out an agent's internal ones.
fn only_our_tools(on_event: EventSink) -> EventSink {
    let shown = std::sync::Mutex::new(std::collections::HashSet::new());
    Arc::new(move |event| {
        let mut shown = shown.lock().unwrap_or_else(|e| e.into_inner());
        let event = match event {
            AgentEvent::ToolStarted { id, name, arguments } => {
                let Some(name) = crate::tools::canonical_name(&name) else { return };
                shown.insert(id.clone());
                AgentEvent::ToolStarted { id, name: name.into(), arguments }
            }
            AgentEvent::ToolFinished { ref id, .. } if !shown.remove(id) => return,
            other => other,
        };
        drop(shown);
        on_event(event);
    })
}

impl Session {
    /// Cheap; nothing runs until the first message. `on_event` is called from a background thread.
    pub fn new(config: SessionConfig, on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>) -> Self {
        let ctrl = Arc::new(TurnControl::new(config.resume.clone()));
        Self { config, on_event: only_our_tools(on_event), ctrl }
    }

    /// Starts a turn and returns at once. An error if one is running.
    pub fn send(&self, message: &str) -> Result<(), String> {
        if self
            .ctrl
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("A turn is already running.".into());
        }
        self.ctrl.stopping.store(false, Ordering::SeqCst);

        let config = self.config.clone();
        let on_event = Arc::clone(&self.on_event);
        let ctrl = Arc::clone(&self.ctrl);
        let message = message.to_string();

        let spawned = std::thread::Builder::new()
            .name(format!("genshorts-turn-{:?}", config.kind).to_lowercase())
            .spawn(move || {
                let result = match config.kind {
                    AgentKind::Claude => claude::run_turn(&config, &message, &ctrl, &on_event),
                    AgentKind::Codex => codex::run_turn(&config, &message, &ctrl, &on_event),
                    AgentKind::OpenCode
                    | AgentKind::Antigravity
                    | AgentKind::Gemini
                    | AgentKind::Cursor
                    | AgentKind::Copilot => acp::run_turn(&config, &message, &ctrl, &on_event),
                };

                let stopped = ctrl.is_stopping();
                ctrl.set_cancel_hook(None);
                ctrl.busy.store(false, Ordering::SeqCst);

                if stopped {
                    on_event(AgentEvent::Finished);
                } else {
                    match result {
                        Ok(()) => on_event(AgentEvent::Finished),
                        Err(msg) => on_event(AgentEvent::Failed(msg)),
                    }
                }
            });

        if let Err(e) = spawned {
            self.ctrl.busy.store(false, Ordering::SeqCst);
            return Err(format!("Failed to start turn thread: {e}"));
        }
        Ok(())
    }

    pub fn is_busy(&self) -> bool {
        self.ctrl.busy.load(Ordering::SeqCst)
    }

    /// Stops the turn (kills the whole process group if it doesn't stop within 2 s); `Finished` follows.
    pub fn stop(&self) {
        if !self.ctrl.busy.load(Ordering::SeqCst) {
            return;
        }
        self.ctrl.stopping.store(true, Ordering::SeqCst);

        let hook = self.ctrl.cancel_hook.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(cancel) = hook {
            cancel();
        }

        let ctrl = Arc::clone(&self.ctrl);
        let _ = std::thread::Builder::new()
            .name("genshorts-stop-watchdog".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < deadline {
                    if !ctrl.busy.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if ctrl.busy.load(Ordering::SeqCst) && ctrl.is_stopping() {
                    ctrl.kill_active_proc(Duration::from_millis(500));
                    ctrl.clear_persistent_conns();
                }
            });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.ctrl.stopping.store(true, Ordering::SeqCst);
        self.ctrl.kill_active_proc(Duration::from_millis(250));
        self.ctrl.clear_persistent_conns();
    }
}
