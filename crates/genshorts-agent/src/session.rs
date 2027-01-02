//! A conversation with one agent.
use crate::detect::AgentKind;
use crate::proc::ManagedProcess;
use crate::rpc::locked;
use crate::secret::Secret;
use crate::{acp, claude, codex};
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An agent nobody has talked to for this long is let go: each holds a few hundred megabytes, and
/// the next message starts it again where the conversation was.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// How long an agent that was asked to stop may take before it is made to.
const STOPPING: Duration = Duration::from_secs(2);

/// Said when the agent has begun a new conversation although there was one: the person still sees it.
const FORGOTTEN: &str = "The AI no longer has our earlier messages, so it starts fresh from here. Your video is as you left it.\n\n";
const SHORTENED: &str = "Our chat had grown too long for the AI, so it goes on with the main parts of it. Your video is as you left it.\n\n";
const TOO_LONG: &str = "Our chat had grown too long for the AI, so it starts fresh from here. Your video is as you left it.\n\n";
/// What the agent is told in the second case.
const STARTED_ANEW: &str = "(The conversation before this one had grown too long, so this is a new one. The project is as it was left, and parts of this request may be done already: look at it before you change anything.)";

/// Which conversation the agent is running, and therefore which tools and instructions it gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Desk {
    #[default]
    Editor,
    Library,
}

#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub kind: AgentKind,
    /// The agent's executable.
    pub program: PathBuf,
    /// As [`AgentInfo::version`](crate::AgentInfo) has it: some are set up differently since a certain one.
    pub version: Option<String>,
    /// None: the agent's default.
    pub model: Option<String>,
    /// An [`AgentEffort`](crate::AgentEffort) id. None: the agent's default.
    pub effort: Option<String>,
    /// An empty scratch folder the agent runs in, so it never picks up a project's own config.
    pub cwd: PathBuf,
    /// This app's executable, run as `<exe> mcp --socket <socket>` (plus `--library` for [`Desk::Library`]).
    pub mcp_exe: PathBuf,
    pub socket: PathBuf,
    /// Which tool set and system prompt this session receives.
    pub desk: Desk,
    /// Continue an earlier conversation.
    pub resume: Option<String>,
    /// Used instead of the account the agent is signed in to.
    pub token: Option<Secret>,
}

impl SessionConfig {
    pub(crate) fn chosen_model(&self) -> Option<&str> {
        self.model.as_deref().filter(|m| !m.is_empty())
    }

    pub(crate) fn chosen_effort(&self) -> Option<&str> {
        self.effort.as_deref().filter(|e| !e.is_empty())
    }

    /// Arguments passed to [`Self::mcp_exe`] to start the matching MCP proxy.
    pub(crate) fn mcp_args(&self) -> Vec<String> {
        let mut args = vec!["mcp".to_string(), "--socket".to_string(), self.socket.to_string_lossy().into_owned()];
        if self.desk == Desk::Library {
            args.push("--library".to_string());
        }
        args
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// The agent's own conversation id, to resume later.
    Started { session_id: String },
    /// A piece of the reply, in order. One that comes after something else begins with a blank line.
    Text(String),
    Thinking(String),
    /// `name` is one of [`crate::tools::TOOLS`] or [`crate::tools::LIBRARY_TOOLS`]; an agent's internal tools aren't reported.
    ToolStarted { id: String, name: String, arguments: String },
    ToolFinished { id: String, ok: bool },
    /// The turn is over; the session can take another message.
    Finished,
    /// The turn failed, in words the user can act on ("Claude is not signed in: run `claude`
    /// in Terminal"). The session can take another message.
    Failed(String),
}

pub(crate) type EventSink = Arc<dyn Fn(AgentEvent) + Send + Sync>;

/// An agent that is running and can be talked to. Dropping it ends its process.
pub(crate) trait Connection: Send {
    /// Runs one turn to its end; how a stopped one ends doesn't matter.
    fn turn(&mut self, message: &str, ctrl: &TurnControl, on_event: &EventSink) -> Result<(), String>;

    /// Whether it can take another message.
    fn is_alive(&self) -> bool;

    /// Whether a new process could go on with the same conversation.
    fn can_resume(&self) -> bool {
        true
    }
}

/// What the session and the thread that runs its turns share.
pub(crate) struct TurnControl {
    busy: AtomicBool,
    stopping: AtomicBool,
    /// Counts the turns, so that stopping one never touches the next.
    turn: AtomicU64,
    conversation: Mutex<Option<String>>,
    /// What to say instead of the message if the agent turns out to have lost the conversation.
    anew: Mutex<Option<String>>,
    /// The agent's process and all it started, for as long as it runs.
    process: Mutex<Option<Arc<Mutex<ManagedProcess>>>>,
    /// Asks the agent to stop the turn and stay. None: there is no way to ask yet.
    ask_to_stop: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl TurnControl {
    pub(crate) fn conversation(&self) -> Option<String> {
        locked(&self.conversation).clone().filter(|id| !id.is_empty())
    }

    /// `message`, or what was given for an agent that knows nothing of the chat.
    pub(crate) fn anew(&self, message: &str) -> String {
        locked(&self.anew).clone().unwrap_or_else(|| message.to_string())
    }

    /// True when there was another one, which the agent has lost.
    pub(crate) fn set_conversation(&self, id: &str, on_event: &EventSink) -> bool {
        let mut current = locked(&self.conversation);
        if id.is_empty() || current.as_deref() == Some(id) {
            return false;
        }
        let earlier = current.replace(id.to_string());
        drop(current);
        on_event(AgentEvent::Started { session_id: id.to_string() });
        if earlier.is_some() && locked(&self.anew).is_none() {
            on_event(AgentEvent::Text(FORGOTTEN.into()));
        }
        earlier.is_some()
    }

    /// To be told right after the agent is started: from here on it can be stopped.
    pub(crate) fn runs(&self, process: &Arc<Mutex<ManagedProcess>>) {
        *locked(&self.process) = Some(Arc::clone(process));
        if self.is_stopping() {
            self.end_process(Duration::ZERO);
        }
    }

    pub(crate) fn stops_with(&self, ask: Arc<dyn Fn() + Send + Sync>) {
        *locked(&self.ask_to_stop) = Some(ask);
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn end_process(&self, grace: Duration) {
        let process = locked(&self.process).clone();
        if let Some(process) = process {
            locked(&process).terminate_and_wait(grace);
        }
    }
}

/// What to say, and what to say instead to an agent that has lost the conversation.
type Message = (String, Option<String>);

pub struct Session {
    config: SessionConfig,
    on_event: EventSink,
    ctrl: Arc<TurnControl>,
    /// To the thread that runs the turns, once there is one.
    worker: Mutex<Option<Sender<Message>>>,
}

/// Reports tool calls under our own names, leaves out an agent's internal ones, and keeps what is
/// said before and after them apart.
fn tidied(on_event: EventSink) -> EventSink {
    #[derive(Default)]
    struct Heard {
        tools: HashSet<String>,
        text: bool,
        something_since: bool,
    }
    let heard = Mutex::new(Heard::default());
    Arc::new(move |event| {
        let mut heard = locked(&heard);
        let event = match event {
            AgentEvent::ToolStarted { id, name, arguments } => {
                heard.something_since = true;
                let Some(name) = crate::tools::canonical_name(&name) else { return };
                heard.tools.insert(id.clone());
                AgentEvent::ToolStarted { id, name: name.into(), arguments }
            }
            AgentEvent::ToolFinished { ref id, .. } if !heard.tools.remove(id) => return,
            AgentEvent::Text(text) => {
                let apart = std::mem::take(&mut heard.something_since) && heard.text && !text.starts_with('\n');
                heard.text = true;
                AgentEvent::Text(if apart { format!("\n\n{text}") } else { text })
            }
            AgentEvent::Thinking(_) => {
                heard.something_since = true;
                event
            }
            AgentEvent::Finished | AgentEvent::Failed(_) => {
                *heard = Heard::default();
                event
            }
            other => other,
        };
        drop(heard);
        on_event(event);
    })
}

impl Session {
    /// Cheap; nothing runs until the first message. `on_event` is called from a background thread.
    pub fn new(config: SessionConfig, on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>) -> Self {
        let ctrl = Arc::new(TurnControl {
            busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            turn: AtomicU64::new(0),
            conversation: Mutex::new(config.resume.clone()),
            anew: Mutex::new(None),
            process: Mutex::new(None),
            ask_to_stop: Mutex::new(None),
        });
        let on_event = match config.token.clone() {
            Some(token) => without_token(config.kind, token, on_event),
            None => on_event,
        };
        Self { config, on_event: tidied(on_event), ctrl, worker: Mutex::new(None) }
    }

    /// Starts a turn and returns at once. An error if one is running.
    pub fn send(&self, message: &str) -> Result<(), String> {
        self.start_turn((message.to_string(), None))
    }

    /// The same, with what to say instead if the agent no longer has the conversation: the message
    /// and what it has to know of the chat before it.
    pub fn send_with(&self, message: &str, anew: &str) -> Result<(), String> {
        self.start_turn((message.to_string(), Some(anew.to_string())))
    }

    fn start_turn(&self, message: Message) -> Result<(), String> {
        if self.ctrl.busy.swap(true, Ordering::SeqCst) {
            return Err("A turn is already running.".into());
        }
        self.ctrl.stopping.store(false, Ordering::SeqCst);
        self.ctrl.turn.fetch_add(1, Ordering::SeqCst);

        let mut worker = locked(&self.worker);
        let message = match worker.as_ref().map(|w| w.send(message.clone())) {
            Some(Ok(())) => return Ok(()),
            _ => message,
        };
        let (tx, rx) = mpsc::channel();
        let (config, ctrl, on_event) = (self.config.clone(), Arc::clone(&self.ctrl), Arc::clone(&self.on_event));
        let started = std::thread::Builder::new()
            .name(format!("genshorts-agent-{:?}", config.kind).to_lowercase())
            .spawn(move || run_turns(&config, &rx, &ctrl, &on_event));
        if let Err(e) = started {
            self.ctrl.busy.store(false, Ordering::SeqCst);
            return Err(format!("Couldn't start the AI: {e}"));
        }
        let _ = tx.send(message);
        *worker = Some(tx);
        Ok(())
    }

    pub fn is_busy(&self) -> bool {
        self.ctrl.busy.load(Ordering::SeqCst)
    }

    /// Stops the turn; `Finished` follows. An agent that knows how to stop stays ready for the next
    /// message; one that doesn't within 2 s is ended with all it started.
    pub fn stop(&self) {
        if !self.is_busy() {
            return;
        }
        let turn = self.ctrl.turn.load(Ordering::SeqCst);
        self.ctrl.stopping.store(true, Ordering::SeqCst);
        let ask = locked(&self.ctrl.ask_to_stop).clone();
        let patience = if ask.is_some() { STOPPING } else { Duration::ZERO };
        if let Some(ask) = ask {
            // On its own: writing to an agent that has stopped reading would never return.
            let _ = std::thread::Builder::new().name("genshorts-agent-ask".into()).spawn(move || ask());
        }
        let ctrl = Arc::clone(&self.ctrl);
        let watch = move || {
            let deadline = Instant::now() + patience;
            while ctrl.busy.load(Ordering::SeqCst) && ctrl.turn.load(Ordering::SeqCst) == turn {
                if Instant::now() >= deadline {
                    return ctrl.end_process(Duration::from_millis(500));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let _ = std::thread::Builder::new().name("genshorts-agent-stop".into()).spawn(watch);
    }
}

/// Some programs repeat the key they were given when they complain about it.
fn without_token(kind: AgentKind, token: Secret, on_event: EventSink) -> EventSink {
    Arc::new(move |event| {
        on_event(match event {
            AgentEvent::Failed(why) if why == kind.sign_in_hint() => {
                AgentEvent::Failed(format!("{} didn't accept your token. Change it under “Connect an AI”.", kind.label()))
            }
            AgentEvent::Failed(why) => AgentEvent::Failed(token.hidden_in(&why)),
            AgentEvent::Text(text) => AgentEvent::Text(token.hidden_in(&text)),
            other => other,
        });
    })
}

impl Drop for Session {
    fn drop(&mut self) {
        self.ctrl.stopping.store(true, Ordering::SeqCst);
        // Here and not on the other thread, which the app may not live to see end.
        self.ctrl.end_process(Duration::from_millis(250));
    }
}

/// Runs one turn after another until the session is dropped. The agent stays between them.
fn run_turns(config: &SessionConfig, messages: &Receiver<Message>, ctrl: &TurnControl, on_event: &EventSink) {
    let mut agent: Option<Box<dyn Connection>> = None;
    loop {
        let (message, anew) = if agent.as_ref().is_some_and(|a| a.can_resume()) {
            match messages.recv_timeout(IDLE) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => {
                    agent = None;
                    *locked(&ctrl.process) = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            let Ok(message) = messages.recv() else { return };
            message
        };
        let knows = anew.is_some();
        *locked(&ctrl.anew) = anew;

        let turn = |agent: &mut Option<Box<dyn Connection>>, message: &str| {
            let turn = || {
                let mut running = match agent.take().filter(|a| a.is_alive()) {
                    Some(running) => running,
                    None => connect(config, ctrl)?,
                };
                let result = running.turn(message, ctrl, on_event);
                *agent = Some(running).filter(|a| a.is_alive());
                result
            };
            let result = std::panic::catch_unwind(AssertUnwindSafe(turn));
            result.unwrap_or_else(|_| Err(format!("{} stopped unexpectedly. Try again.", config.kind.label())))
        };
        let had_conversation = ctrl.conversation().is_some();
        let mut result = turn(&mut agent, &message);
        // Agents shorten a long conversation themselves. When one still can't go on, a new one can.
        if had_conversation && !ctrl.is_stopping() && result.as_ref().is_err_and(|why| is_too_long(why)) {
            agent = None;
            *locked(&ctrl.conversation) = None;
            on_event(AgentEvent::Text(if knows { SHORTENED } else { TOO_LONG }.into()));
            result = turn(&mut agent, &format!("{}\n\n{STARTED_ANEW}", ctrl.anew(&message)));
        }

        *locked(&ctrl.ask_to_stop) = None;
        if agent.is_none() {
            *locked(&ctrl.process) = None;
        }
        let stopped = ctrl.is_stopping();
        ctrl.busy.store(false, Ordering::SeqCst);
        on_event(match result {
            Err(why) if !stopped => AgentEvent::Failed(why),
            _ => AgentEvent::Finished,
        });
    }
}

/// Whether the agent gave up because the conversation no longer fits its model.
fn is_too_long(why: &str) -> bool {
    let why = why.to_lowercase();
    let signs = [
        "prompt is too long", "input is too long", "conversation is too long", "conversation too long", "context window",
        "context length", "context_length", "context limit", "maximum context", "maximum number of tokens allowed",
    ];
    signs.iter().any(|sign| why.contains(sign))
}

fn connect(config: &SessionConfig, ctrl: &TurnControl) -> Result<Box<dyn Connection>, String> {
    Ok(match config.kind {
        AgentKind::Claude => Box::new(claude::Claude::start(config, ctrl)?),
        AgentKind::Codex => Box::new(codex::Codex::start(config, ctrl)?),
        AgentKind::OpenCode | AgentKind::Antigravity | AgentKind::Gemini | AgentKind::Cursor | AgentKind::Copilot | AgentKind::Muse => {
            Box::new(acp::Acp::start(config, ctrl)?)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_around_a_tool_stays_apart() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = tidied({
            let events = Arc::clone(&events);
            Arc::new(move |event| locked(&events).push(event))
        });
        let text = |t: &str| AgentEvent::Text(t.into());
        let tool = |id: &str, name: &str| AgentEvent::ToolStarted { id: id.into(), name: name.into(), arguments: "{}".into() };
        sink(AgentEvent::Thinking("hm".into()));
        sink(text("Let me "));
        sink(text("look."));
        sink(tool("1", "mcp__genshorts__get_project"));
        sink(tool("2", "ToolSearch"));
        sink(AgentEvent::ToolFinished { id: "2".into(), ok: true });
        sink(AgentEvent::ToolFinished { id: "1".into(), ok: true });
        sink(text("Now I cut."));
        sink(AgentEvent::Finished);
        sink(text("Next turn."));
        let heard = std::mem::take(&mut *locked(&events));
        assert_eq!(
            heard,
            [
                AgentEvent::Thinking("hm".into()),
                text("Let me "),
                text("look."),
                tool("1", "get_project"),
                AgentEvent::ToolFinished { id: "1".into(), ok: true },
                text("\n\nNow I cut."),
                AgentEvent::Finished,
                text("Next turn."),
            ]
        );
    }
}
