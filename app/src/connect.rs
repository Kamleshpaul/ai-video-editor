//! Getting an AI ready to use: installing it when it isn't here, logging in to it, or giving it a
//! token. Each of them starts with a press of a button and goes on out of sight.

use crate::jobs::{self, JobEvent, JobSender};
use crate::secrets::{PLACE, Store};
use crate::state::AppState;
use genshorts_agent::install::{NotInstalled, Step, install};
use genshorts_agent::{AgentInfo, AgentKind, NotSignedIn, Secret, look_at, sign_in, signed_in};
use genshorts_media::CancelToken;
use rune::TextEdit;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A terminal may stay open for as long as it likes; nobody is there after this.
const PATIENCE: Duration = Duration::from_secs(15 * 60);

/// What is going on with one agent.
pub enum Doing {
    Installing(Step),
    LoggingIn { terminal: bool },
    /// Keeping a token and trying it.
    Saving,
}

pub struct Task {
    /// Tells its news from that of one that was stopped before it.
    run: u64,
    pub doing: Doing,
    stop: CancelToken,
}

pub struct Connect {
    pub tasks: HashMap<AgentKind, Task>,
    /// What went wrong last, to be read beside the agent.
    pub problems: HashMap<AgentKind, String>,
    /// The agent a token is being typed for.
    pub typing: Option<AgentKind>,
    /// Masked, and shows nothing of itself when printed.
    pub field: TextEdit,
    /// Asked about after the search that is going on began, so what that finds is older.
    pub newer: HashSet<AgentKind>,
    pub store: Arc<dyn Store>,
    /// Read from the store once, out of sight.
    tokens: HashMap<AgentKind, Secret>,
    runs: u64,
}

impl Default for Connect {
    fn default() -> Self {
        Self {
            tasks: HashMap::new(),
            problems: HashMap::new(),
            typing: None,
            field: TextEdit::new("").secure(),
            newer: HashSet::new(),
            store: crate::secrets::store(),
            tokens: HashMap::new(),
            runs: 0,
        }
    }
}

pub enum Event {
    Step(AgentKind, u64, Step),
    Installed(AgentKind, u64, Result<AgentInfo, NotInstalled>),
    LoggedIn(AgentKind, u64, Result<AgentInfo, NotSignedIn>),
    Kept(AgentKind, u64, Secret, Result<AgentInfo, String>),
    /// What the store has of those that should be there.
    Tokens(Vec<(AgentKind, Result<Option<Secret>, String>)>),
    Looked(AgentInfo),
    /// It couldn't be removed.
    StillThere(AgentKind, String),
}

/// Works on one agent and says so, also if it breaks.
fn spawn(sender: JobSender, label: &'static str, work: impl FnOnce(&JobSender) -> Event + Send + 'static, broke: impl FnOnce(String) -> Event + Send + 'static) {
    jobs::spawn_guarded(sender, label, move |s| {
        let event = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&s))).unwrap_or_else(|e| broke(jobs::panic_message(e)));
        s.send(JobEvent::Connect(event));
    });
}

impl Connect {
    fn begin(&mut self, kind: AgentKind, doing: Doing) -> (u64, CancelToken) {
        self.cancel(kind);
        self.problems.remove(&kind);
        self.runs += 1;
        let stop = CancelToken::default();
        self.tasks.insert(kind, Task { run: self.runs, doing, stop: stop.clone() });
        (self.runs, stop)
    }

    /// For a picture of it.
    pub fn show(&mut self, kind: AgentKind, doing: Doing) {
        self.begin(kind, doing);
    }

    fn cancel(&mut self, kind: AgentKind) {
        if let Some(task) = self.tasks.remove(&kind) {
            task.stop.cancel();
        }
    }

    /// Whether this news is of what is still going on, which is then over.
    fn ends(&mut self, kind: AgentKind, run: u64) -> bool {
        let ends = self.tasks.get(&kind).is_some_and(|t| t.run == run);
        if ends {
            self.tasks.remove(&kind);
        }
        ends
    }
}

impl AppState {
    fn agent(&self, kind: AgentKind) -> Option<&AgentInfo> {
        self.detected_agents.iter().find(|a| a.kind == kind)
    }

    /// A token is kept for it, used or not.
    pub fn has_token(&self, kind: AgentKind) -> bool {
        self.settings.tokens.iter().any(|(k, _)| *k == kind)
    }

    /// The token the next conversation starts with, or None for the agent's own account.
    pub fn token_in_use(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
        if !self.agent(kind).is_some_and(|a| a.token) {
            return Ok(None);
        }
        let token = self.connect.tokens.get(&kind).cloned();
        token.map(Some).ok_or_else(|| format!("Your token couldn't be read from {PLACE}. Add it again under “Connect an AI”."))
    }

    pub fn install_agent(&mut self, kind: AgentKind) {
        if self.connect.tasks.contains_key(&kind) {
            return;
        }
        let Some(sender) = self.jobs_sender() else { return };
        let (run, stop) = self.connect.begin(kind, Doing::Installing(Step::Starting));
        let work = move |s: &JobSender| {
            let tell = |step| s.send(JobEvent::Connect(Event::Step(kind, run, step)));
            let done = install(kind, &|| stop.is_cancelled(), &tell).map(|path| look_at(kind, path, None));
            Event::Installed(kind, run, done)
        };
        spawn(sender, "Installing", work, move |why| Event::Installed(kind, run, Err(NotInstalled::Failed(why))));
    }

    /// Stops installing it or waiting for its log-in.
    pub fn stop_connecting(&mut self, kind: AgentKind) {
        self.connect.cancel(kind);
    }

    /// The agent's own log-in: in the browser if that is enough, else in a terminal.
    pub fn log_in(&mut self, kind: AgentKind, terminal: bool) {
        let Some(program) = self.agent(kind).and_then(|a| a.path.clone()) else { return };
        let Some(sender) = self.jobs_sender() else { return };
        if self.connect.typing == Some(kind) {
            self.stop_typing_token();
        }
        let terminal = terminal || !kind.signs_in_with_browser();
        let (run, stop) = self.connect.begin(kind, Doing::LoggingIn { terminal });
        let work = move |_: &JobSender| {
            let stop = || stop.is_cancelled();
            let done = if terminal { in_terminal(kind, &program, &stop) } else { sign_in(kind, &program, &stop) };
            Event::LoggedIn(kind, run, done.map(|()| look_at(kind, program, None)))
        };
        spawn(sender, "Logging in", work, move |why| Event::LoggedIn(kind, run, Err(NotSignedIn::Failed(why))));
    }

    pub fn type_token(&mut self, kind: AgentKind) {
        self.stop_typing_token();
        self.connect.problems.remove(&kind);
        self.connect.typing = Some(kind);
    }

    pub fn stop_typing_token(&mut self) {
        self.connect.typing = None;
        // Leaves nothing behind in memory or for undo.
        self.connect.field.replace_text(String::new());
    }

    pub fn save_token(&mut self) {
        let Some(kind) = self.connect.typing else { return };
        let Some(program) = self.agent(kind).and_then(|a| a.path.clone()) else { return };
        let token = match kind.token(&self.connect.field.text) {
            Ok(token) => token,
            Err(why) => {
                self.connect.problems.insert(kind, why);
                return;
            }
        };
        if self.settings.agent == Some(kind) && !self.may_change_ai() {
            return;
        }
        let Some(sender) = self.jobs_sender() else { return };
        self.stop_typing_token();
        let (run, _) = self.connect.begin(kind, Doing::Saving);
        let store = self.connect.store.clone();
        let broken = token.clone();
        let work = move |_: &JobSender| {
            let kept = store.keep(kind, &token).map(|()| look_at(kind, program, Some(&token)));
            Event::Kept(kind, run, token, kept)
        };
        spawn(sender, "Saving the token", work, move |why| Event::Kept(kind, run, broken, Err(why)));
    }

    /// Between the token and the agent's own account, for an agent that has both.
    pub fn use_token(&mut self, kind: AgentKind, used: bool) {
        if self.settings.agent == Some(kind) && !self.may_change_ai() {
            return;
        }
        self.set_token(kind, Some(used));
        self.look_at_again(kind);
    }

    pub fn remove_token(&mut self, kind: AgentKind) {
        if self.settings.agent == Some(kind) && !self.may_change_ai() {
            return;
        }
        let Some(sender) = self.jobs_sender() else { return };
        self.connect.tokens.remove(&kind);
        self.set_token(kind, None);
        let store = self.connect.store.clone();
        jobs::spawn_guarded(sender, "Removing the token", move |s| {
            if let Err(why) = store.forget(kind) {
                s.send(JobEvent::Connect(Event::StillThere(kind, why)));
            }
        });
        self.look_at_again(kind);
    }

    /// None: there is none any more. The next message starts the agent anew.
    fn set_token(&mut self, kind: AgentKind, used: Option<bool>) {
        self.settings.tokens.retain(|(k, _)| *k != kind);
        self.settings.tokens.extend(used.map(|used| (kind, used)));
        if let Some(agent) = self.detected_agents.iter_mut().find(|a| a.kind == kind) {
            agent.token = used == Some(true);
        }
        self.each_desk(|s| {
            if s.session_ai.0 != Some(kind) {
                return;
            }
            let working = s.agent_busy;
            s.end_session();
            if working {
                s.agent_failed("The account it used was changed. Send the message again to go on.".into());
            }
        });
        self.save_settings();
    }

    /// Its models can be others with another account.
    fn look_at_again(&mut self, kind: AgentKind) {
        let Some(program) = self.agent(kind).and_then(|a| a.path.clone()) else { return };
        let (Some(sender), Ok(token)) = (self.jobs_sender(), self.token_in_use(kind)) else { return };
        self.connect.newer.insert(kind);
        jobs::spawn_guarded(sender, "Asking the AI", move |s| {
            s.send(JobEvent::Connect(Event::Looked(look_at(kind, program, token.as_ref()))));
        });
    }

    fn looked_at(&mut self, mut agent: AgentInfo) {
        // It may have been switched while it was being asked.
        agent.token = self.settings.tokens.contains(&(agent.kind, true));
        self.connect.newer.insert(agent.kind);
        self.agent_looked_at(agent);
    }

    pub fn connect_event(&mut self, event: Event) {
        match event {
            Event::Step(kind, run, step) => {
                if let Some(task) = self.connect.tasks.get_mut(&kind).filter(|t| t.run == run) {
                    task.doing = Doing::Installing(step);
                }
            }
            Event::Installed(kind, run, done) => {
                let ends = self.connect.ends(kind, run);
                match done {
                    // Also when it was stopped too late: it is here now.
                    Ok(agent) => {
                        let label = agent.label;
                        self.looked_at(agent);
                        self.push_toast(format!("{label} is installed"), false);
                    }
                    Err(why) if ends => {
                        let label = kind.label();
                        let said = match why {
                            NotInstalled::Stopped => return,
                            NotInstalled::NeedsNode => format!("{label} needs Node.js, which isn't on this computer. Get it from nodejs.org, then try again."),
                            NotInstalled::Failed(why) => format!("Couldn't install {label}: {why}."),
                        };
                        self.connect.problems.insert(kind, said);
                    }
                    Err(_) => {}
                }
            }
            Event::LoggedIn(kind, run, done) => {
                let ends = self.connect.ends(kind, run);
                match done {
                    Ok(agent) => {
                        let label = agent.label;
                        // They have just said which account they want.
                        if self.settings.tokens.contains(&(kind, true)) {
                            self.set_token(kind, Some(false));
                        }
                        self.looked_at(agent);
                        self.push_toast(format!("{label} is ready"), false);
                    }
                    Err(NotSignedIn::Failed(why)) if ends => {
                        let label = kind.label();
                        self.connect.problems.insert(kind, format!("Couldn't log in to {label}: {why}."));
                    }
                    Err(_) => {}
                }
            }
            Event::Kept(kind, run, token, done) => {
                if !self.connect.ends(kind, run) {
                    return;
                }
                match done {
                    Ok(agent) => {
                        // A working account stays the one that is used until they choose otherwise.
                        let used = agent.signed_in != Some(true);
                        self.connect.tokens.insert(kind, token);
                        self.set_token(kind, Some(used));
                        self.looked_at(agent);
                    }
                    Err(why) => {
                        self.connect.problems.insert(kind, format!("The token couldn't be saved: {why}."));
                    }
                }
            }
            Event::Tokens(read) => {
                for (kind, token) in read {
                    if !self.has_token(kind) || self.connect.tokens.contains_key(&kind) {
                        continue;
                    }
                    match token {
                        Ok(Some(token)) => {
                            self.connect.tokens.insert(kind, token);
                        }
                        // Removed by hand.
                        Ok(None) => self.set_token(kind, None),
                        Err(why) => {
                            self.connect.problems.insert(kind, format!("The token couldn't be read: {why}."));
                        }
                    }
                }
            }
            Event::Looked(agent) => self.looked_at(agent),
            Event::StillThere(kind, why) => {
                self.connect.problems.insert(kind, format!("The token is no longer used, but couldn't be removed from {PLACE}: {why}."));
            }
        }
    }
}

/// *Blocking.* Opens the agent's own sign-in in a terminal, and watches from here for it to work.
fn in_terminal(kind: AgentKind, program: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotSignedIn> {
    let ended = Marker::new();
    if !crate::os::sign_in(program, kind.sign_in_args(), &ended.0) {
        return Err(NotSignedIn::Failed("the terminal couldn't be opened".into()));
    }
    wait_for_terminal(&ended.0, stop, &|| signed_in(kind, program))
}

/// A file the terminal writes to when the sign-in is over.
struct Marker(PathBuf);

impl Marker {
    fn new() -> Self {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos());
        Self(std::env::temp_dir().join(format!("genshorts-sign-in-{}-{at}", std::process::id())))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn wait_for_terminal(ended: &Path, stop: &dyn Fn() -> bool, ask: &dyn Fn() -> Option<bool>) -> Result<(), NotSignedIn> {
    let began = Instant::now();
    let mut wait = Duration::from_secs(3);
    let mut asked = Instant::now();
    while began.elapsed() < PATIENCE {
        if stop() {
            return Err(NotSignedIn::Stopped);
        }
        if let Some(code) = std::fs::read_to_string(ended).ok().filter(|text| text.ends_with('\n')) {
            return match ask() {
                Some(true) => Ok(()),
                None if code.trim() == "0" => Ok(()),
                _ => Err(NotSignedIn::Failed("it ended before you were logged in".into())),
            };
        }
        // Some stay open after it has worked.
        if asked.elapsed() > wait {
            let took = Instant::now();
            if ask() == Some(true) {
                return Ok(());
            }
            // One that is slow to answer isn't asked all the time.
            wait = Duration::from_secs(3).max(took.elapsed() * 4);
            asked = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(NotSignedIn::Failed("it took too long".into()))
}

#[cfg(test)]
mod tests;
