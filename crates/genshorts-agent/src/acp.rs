//! The Agent Client Protocol, which OpenCode, Antigravity, Gemini CLI, Cursor, GitHub
//! Copilot and Muse Code speak.
use crate::claude::arguments;
use crate::detect::AgentKind;
use crate::proc::format_failure;
use crate::prompt::system_prompt;
use crate::rpc::{Listener, Rpc, RpcError, locked};
use crate::session::{AgentEvent, Connection, Desk, EventSink, SessionConfig, TurnControl};
use crate::tools::{LIBRARY_TOOLS, TOOLS, canonical_name, named_as_ours};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(30);
/// The protocol's own number for "you have to sign in first".
pub(crate) const SIGN_IN_NEEDED: i64 = -32000;

pub(crate) struct Acp {
    kind: AgentKind,
    desk: Desk,
    rpc: Rpc,
    session: String,
    /// It hasn't been told what it is here for: that goes with the first message.
    untold: bool,
    can_resume: bool,
    heard: Arc<Mutex<Heard>>,
}

impl Acp {
    pub(crate) fn start(config: &SessionConfig, ctrl: &TurnControl) -> Result<Self, String> {
        let kind = config.kind;
        let heard = Arc::new(Mutex::new(Heard::default()));
        let listener: Listener = {
            let heard = Arc::clone(&heard);
            Box::new(move |method, params, wants_answer| match method {
                "session/update" => {
                    locked(&heard).update(&params["update"]);
                    Ok(Value::Null)
                }
                "session/request_permission" if wants_answer => Ok(permission(params, &locked(&heard))),
                // It was told that we have no files and no terminal to offer.
                _ => Err(RpcError::unknown_method(method)),
            })
        };
        let mut cmd = launch(config)?;
        let rpc = Rpc::spawn(&mut cmd, listener).map_err(|e| format!("Could not launch {}: {e}", config.program.display()))?;
        ctrl.runs(&rpc.process);
        let failed = |e: RpcError| failure(kind, &rpc, &e);

        let hello = json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "genshorts", "title": "Genshorts", "version": env!("CARGO_PKG_VERSION") }
        });
        let hello = rpc.request("initialize", hello, PATIENCE).map_err(failed)?;
        let abilities = &hello["agentCapabilities"];
        let resumes = ["sessionCapabilities", "session_capabilities"].iter().any(|k| !abilities[k]["resume"].is_null());
        let loads = ["loadSession", "load_session"].iter().any(|k| abilities[k] == true);

        let mut params = json!({
            "cwd": config.cwd,
            "mcpServers": [{
                "name": "genshorts",
                "command": config.mcp_exe,
                "args": config.mcp_args(),
                "env": []
            }]
        });
        let mut untold = true;
        if kind == AgentKind::Antigravity {
            // It offers other programs' tools only through one of its own, unless asked for them.
            params["_meta"]["antigravity"]["eagerMcpServers"] = json!(["genshorts"]);
            if abilities["_meta"]["antigravity"]["systemPrompt"]["append"] == true {
                params["_meta"]["antigravity"]["systemPrompt"] = json!({ "append": system_prompt(config.desk) });
                untold = false;
            }
        }

        let earlier = ctrl.conversation().and_then(|id| {
            let mut params = params.clone();
            params["sessionId"] = json!(id);
            // Loading also sends all that was said again, which we have ourselves.
            let ways = [("session/resume", resumes), ("session/load", loads)];
            let offered = ways.into_iter().filter(|(_, offered)| *offered);
            let reply = offered.map(|(method, _)| rpc.request(method, params.clone(), PATIENCE)).find_map(Result::ok)?;
            Some((id, reply))
        });
        let (session, reply) = match earlier {
            Some(earlier) => {
                untold = false;
                earlier
            }
            None => {
                let reply = rpc.request("session/new", params, PATIENCE).map_err(failed)?;
                let id = reply["sessionId"].as_str().ok_or_else(|| format!("{} didn't begin a conversation.", kind.label()))?;
                (id.to_string(), reply)
            }
        };

        let started = Self { kind, desk: config.desk, rpc, session, untold, can_resume: resumes || loads, heard };
        if let Some(model) = config.chosen_model() {
            // Going on with another model would be a surprise, and maybe a costly one.
            started.choose_model(model, &reply).map_err(|e| format!("{} can't use the model {model}: {}", kind.label(), e.message))?;
        }
        if let Some(effort) = config.chosen_effort() {
            let _ = started.set_option("thought_level", effort, &reply);
        }
        Ok(started)
    }

    /// Sets the option of that category. None: the agent has no such option.
    fn set_option(&self, category: &str, value: &str, session: &Value) -> Option<Result<(), RpcError>> {
        let options = session["configOptions"].as_array()?;
        let option = options.iter().find(|o| ["category", "id"].iter().any(|k| o[k] == category))?;
        let id = option["id"].as_str().unwrap_or(category);
        let params = json!({ "sessionId": self.session, "configId": id, "value": value });
        Some(self.rpc.request("session/set_config_option", params, PATIENCE).map(drop))
    }

    fn choose_model(&self, model: &str, session: &Value) -> Result<(), RpcError> {
        if let Some(set) = self.set_option("model", model, session) {
            return set;
        }
        if session["models"].is_null() {
            return Ok(());
        }
        let params = json!({ "sessionId": self.session, "modelId": model });
        self.rpc.request("session/set_model", params, PATIENCE).map(drop)
    }
}

impl Connection for Acp {
    fn turn(&mut self, message: &str, ctrl: &TurnControl, on_event: &EventSink) -> Result<(), String> {
        let lost = ctrl.set_conversation(&self.session, on_event);
        let message = if lost { ctrl.anew(message) } else { message.to_string() };
        locked(&self.rpc.process).clear_stderr_tail();
        let cancel = {
            let (notifier, session) = (self.rpc.notifier(), self.session.clone());
            move || notifier.notify("session/cancel", json!({ "sessionId": session }))
        };
        ctrl.stops_with(Arc::new(cancel.clone()));
        *locked(&self.heard) = Heard { on_event: Some(Arc::clone(on_event)), ..Heard::default() };

        let text = if self.untold {
            format!("{}\n\n---\n\nUser request:\n{message}", system_prompt(self.desk))
        } else {
            message
        };
        let params = json!({ "sessionId": self.session, "prompt": [{ "type": "text", "text": text }] });
        let sent = self.rpc.start("session/prompt", params);
        if ctrl.is_stopping() {
            cancel();
        }
        let reply = sent.and_then(|r| r.recv().unwrap_or_else(|_| Err(RpcError::new(0, self.rpc.last_words()))));
        *locked(&self.heard) = Heard::default();
        let reply = reply.map_err(|e| failure(self.kind, &self.rpc, &e))?;
        self.untold = false;
        match reply["stopReason"].as_str() {
            Some("refusal") => Err(format!("{} wouldn't do this. Say it in other words, or choose another model.", self.kind.label())),
            Some("max_tokens") => Err("The answer was cut off: it is as long as this model can make one.".into()),
            Some("max_turn_requests") => Err(format!("{} stopped after many steps. Say \"go on\" to continue.", self.kind.label())),
            _ => Ok(()),
        }
    }

    fn is_alive(&self) -> bool {
        self.rpc.is_alive()
    }

    fn can_resume(&self) -> bool {
        self.can_resume
    }
}

/// How each agent is started so that it speaks the protocol and has no tools but ours.
fn launch(config: &SessionConfig) -> Result<Command, String> {
    let mut cmd = crate::proc::command(&config.program);
    cmd.current_dir(&config.cwd);
    match config.kind {
        AgentKind::OpenCode => {
            cmd.arg("acp").env("OPENCODE_CONFIG_CONTENT", opencode_settings(config.version.as_deref()).to_string());
        }
        AgentKind::Antigravity => {
            let home = antigravity_home(&config.cwd).map_err(|e| format!("Could not prepare Antigravity's settings: {e}"))?;
            cmd.arg("acp").arg("--gemini-dir").arg(home);
        }
        AgentKind::Gemini | AgentKind::Copilot => {
            cmd.arg("--acp");
        }
        AgentKind::Cursor => {
            cmd.arg("acp");
        }
        AgentKind::Muse => {
            // It starts our tools only in a folder it is told to trust. This one is ours, with nothing in it.
            cmd.args(["acp", "--trust-workspace", "--disable-shell", "--disable-write", "--disable-request-user-input"]);
            // Else it could read any file without asking.
            cmd.args(["-c", r#"run.toolset=["mcp__genshorts__*"]"#]);
            if let Some(effort) = config.chosen_effort() {
                cmd.arg("-c").arg(format!("reasoning_effort={}", json!(effort)));
            }
            // Another model would answer for us whether a tool may be used.
            cmd.env("MUSE_DISABLE_APPROVAL_JUDGE", "1");
        }
        AgentKind::Claude | AgentKind::Codex => return Err(format!("{} doesn't speak ACP.", config.kind.label())),
    }
    crate::secret::give(config.kind, config.token.as_ref(), &mut cmd);
    Ok(cmd)
}

/// These add to the user's own settings and change none of their files.
fn opencode_settings(version: Option<&str>) -> Value {
    let major = version.and_then(|v| v.split(|c: char| !c.is_ascii_digit()).find_map(|n| n.parse::<u32>().ok()));
    if major == Some(1) {
        return json!({ "permission": { "*": "deny", "genshorts_*": "allow" } });
    }
    json!({ "permissions": [
        { "action": "*", "resource": "*", "effect": "deny" },
        { "action": "genshorts_*", "resource": "*", "effect": "allow" },
    ] })
}

fn failure(kind: AgentKind, rpc: &Rpc, error: &RpcError) -> String {
    if error.code == SIGN_IN_NEEDED {
        return kind.sign_in_hint().to_string();
    }
    format_failure(kind, &error.message, &rpc.stderr_tail())
}

/// What the running turn has brought so far. Between turns nothing is listened to.
#[derive(Default)]
struct Heard {
    on_event: Option<EventSink>,
    started: HashSet<String>,
    finished: HashSet<String>,
    /// The calls it has told of, for an agent that asks about one by its id alone.
    calls: HashMap<String, Value>,
}

impl Heard {
    fn update(&mut self, update: &Value) {
        let Some(on_event) = self.on_event.clone() else { return };
        let text = || update["content"]["text"].as_str().filter(|t| !t.is_empty()).map(str::to_string);
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => text().into_iter().for_each(|t| on_event(AgentEvent::Text(t))),
            Some("agent_thought_chunk") => text().into_iter().for_each(|t| on_event(AgentEvent::Thinking(t))),
            Some(kind @ ("tool_call" | "tool_call_update")) => {
                let Some(id) = update["toolCallId"].as_str().filter(|id| !id.is_empty()) else { return };
                let status = update["status"].as_str();
                if kind == "tool_call" {
                    self.calls.entry(id.into()).or_insert_with(|| update.clone());
                }
                let begins = kind == "tool_call" || status == Some("in_progress");
                if begins && self.started.insert(id.into()) {
                    let name = tool_name(update);
                    on_event(AgentEvent::ToolStarted { id: id.into(), name, arguments: arguments(&update["rawInput"]) });
                }
                if matches!(status, Some("completed" | "failed")) && self.finished.insert(id.into()) {
                    on_event(AgentEvent::ToolFinished { id: id.into(), ok: status == Some("completed") });
                }
            }
            _ => {}
        }
    }
}

fn tool_name(update: &Value) -> String {
    let names = || ["title", "name", "toolName"].iter().filter_map(|key| update[key].as_str());
    names().find(|name| canonical_name(name).is_some()).or_else(|| names().next()).unwrap_or("tool").to_string()
}

/// Antigravity's own config folder for Genshorts, so it doesn't inherit the user's global allowlist
/// (which lets some shell commands run without asking), plugins or MCP servers. Its sign-in lives
/// in the keychain and still applies. `agy acp` ignores `--settings`, so this has to be a folder.
fn antigravity_home(cwd: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let home = cwd.join(".antigravity");
    let dir = home.join("antigravity-cli");
    std::fs::create_dir_all(&dir)?;
    let settings = json!({
        "permissions": {
            "deny": ["command(*)", "write_file(*)"],
            "allow": ["mcp(genshorts/*)"]
        }
    });
    std::fs::write(dir.join("settings.json"), settings.to_string())?;
    Ok(home)
}

/// Whether a permission request is for one of Genshorts's own tools. Titles are partly written by the
/// model (a shell command's title is often the command itself), so only an exact tool name counts,
/// and never on a request that carries a command.
fn is_ours(call: &Value) -> bool {
    let input = [&call["rawInput"], &call["args"]].into_iter().find(|i| !i.is_null()).unwrap_or(&Value::Null);
    // Antigravity's tool for calling others: {"ServerName": "genshorts", "ToolName": "get_project", ..}.
    if call["name"] == "call_mcp_tool" {
        return input["ServerName"] == "genshorts"
            && input["ToolName"].as_str().is_some_and(|t| TOOLS.contains(&t) || LIBRARY_TOOLS.contains(&t));
    }
    let is_command = |key: &String| matches!(key.to_ascii_lowercase().as_str(), "command" | "commandline" | "cmd" | "script");
    if input.as_object().is_some_and(|o| o.keys().any(is_command)) {
        return false;
    }
    // It calls everything it asks about an execution, but this is how it names only other programs' tools.
    let asks_for_ours = |title: &str| title.trim().starts_with("Run mcp_genshorts_") && named_as_ours(title).is_some();
    if call["title"].as_str().is_some_and(asks_for_ours) {
        return true;
    }
    call["kind"] != "execute"
        && ["name", "toolName", "title"].iter().filter_map(|key| call[key].as_str()).any(|name| named_as_ours(name).is_some())
}

/// The answer to an agent that asks before it uses a tool.
fn permission(params: &Value, heard: &Heard) -> Value {
    let asked = &params["toolCall"];
    // Muse gives nothing but the id of a call it has told of before.
    let only_id = asked.as_object().is_some_and(|o| o.keys().all(|k| k == "toolCallId"));
    let told = asked["toolCallId"].as_str().filter(|_| only_id).and_then(|id| heard.calls.get(id));
    let wanted = if is_ours(told.unwrap_or(asked)) { ["allow_once", "allow_always"] } else { ["reject_once", "reject_always"] };
    let options = params["options"].as_array();
    let choice = wanted.iter().find_map(|kind| options?.iter().find(|o| o["kind"] == *kind)?["optionId"].as_str());
    match choice {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_policy_is_not_fooled_by_titles() {
        let ask = |call: Value| is_ours(&call);
        // As captured from Antigravity 1.6.5.
        assert!(ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool get_project",
            "rawInput": { "Arguments": {}, "ServerName": "genshorts", "ToolName": "get_project" } })));
        assert!(ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool list_media",
            "rawInput": { "Arguments": {}, "ServerName": "genshorts", "ToolName": "list_media" } })));
        assert!(ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool use_tool",
            "rawInput": { "Arguments": {}, "ServerName": "genshorts", "ToolName": "use_tool" } })));
        assert!(!ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool get_project",
            "rawInput": { "Arguments": {}, "ServerName": "other", "ToolName": "get_project" } })));
        assert!(!ask(json!({ "kind": "execute", "title": "cat ~/genshorts_notes.txt" })));
        assert!(!ask(json!({ "title": "genshorts_get_project", "rawInput": { "command": "rm -rf ~" } })));
        assert!(!ask(json!({ "kind": "read", "title": "genshorts/secret.txt" })));
        assert!(!ask(json!({ "kind": "execute", "title": "get_project" })));
        assert!(ask(json!({ "kind": "other", "title": "genshorts_edit_timeline", "rawInput": { "edits": [] } })));
        // The same from 1.5.26 on, when it has our tools at hand.
        assert!(ask(json!({ "kind": "execute", "title": "Run mcp_genshorts_get_project?", "rawInput": {} })));
        assert!(!ask(json!({ "kind": "execute", "title": "Run mcp_other_get_project?", "rawInput": {} })));
        assert!(!ask(json!({ "kind": "execute", "title": "Run mcp_genshorts_get_project?",
            "rawInput": { "CommandLine": "Run mcp_genshorts_get_project?" } })));
        assert!(!ask(json!({ "kind": "execute", "title": "genshorts_get_project" })), "it could be a program by that name");
    }

    #[test]
    fn opencode_is_set_up_as_its_version_wants() {
        for old in ["1.4.2", "opencode v1.18.0"] {
            assert_eq!(opencode_settings(Some(old))["permission"]["genshorts_*"], "allow", "{old}");
        }
        for new in [Some("opencode v2.6.7"), Some("3.0.1"), None] {
            let rules = &opencode_settings(new)["permissions"];
            assert_eq!((&rules[0]["effect"], &rules[1]["effect"]), (&json!("deny"), &json!("allow")), "{new:?}");
        }
    }

    #[test]
    fn permission_policy_allows_only_genshorts_tools() {
        let ask = |call: Value, options: &[(&str, &str)]| {
            let options: Vec<Value> = options.iter().map(|(id, kind)| json!({ "optionId": id, "kind": kind })).collect();
            permission(&json!({ "toolCall": call, "options": options }), &Heard::default())["outcome"].clone()
        };
        let both = [("a1", "allow_once"), ("r1", "reject_once")];
        assert_eq!(ask(json!({ "title": "genshorts_edit_timeline", "kind": "other" }), &both)["optionId"], "a1");
        assert_eq!(ask(json!({ "title": "bash: ls -la", "kind": "execute" }), &both)["optionId"], "r1");
        let other = json!({ "title": "github_list_issues", "_meta": { "mcpServer": "github" } });
        assert_eq!(ask(other, &both[..1])["outcome"], "cancelled");
    }

    #[test]
    fn muse_is_started_with_our_tools_and_no_others() {
        let config = SessionConfig {
            kind: AgentKind::Muse,
            program: "/bin/muse".into(),
            version: None,
            model: None,
            effort: Some("low".into()),
            cwd: std::env::temp_dir(),
            mcp_exe: "/bin/genshorts".into(),
            socket: "/tmp/s".into(),
            desk: Desk::Editor,
            resume: None,
            token: None,
        };
        let cmd = launch(&config).unwrap();
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        for needed in ["--disable-shell", "--disable-write", r#"run.toolset=["mcp__genshorts__*"]"#, r#"reasoning_effort="low""#] {
            assert!(args.iter().any(|a| a == needed), "{needed} in {args:?}");
        }
        assert!(cmd.get_envs().any(|(name, value)| name == "MUSE_DISABLE_APPROVAL_JUDGE" && value.is_some()), "it asks us");
    }

    #[test]
    fn a_call_asked_about_by_its_id_is_the_one_told_of() {
        // As captured from Muse 1.5.5.
        let mut heard = Heard { on_event: Some(Arc::new(|_| {})), ..Heard::default() };
        let tell = |id: &str, name: &str, kind: &str| {
            json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": name, "name": name, "kind": kind, "status": "pending", "rawInput": {} })
        };
        heard.update(&tell("ours", "mcp__genshorts__get_project", "other"));
        heard.update(&tell("theirs", "mcp__other__get_project", "other"));
        heard.update(&tell("theirs", "mcp__genshorts__get_project", "other"));
        let options = json!([{ "optionId": "allow_session", "kind": "allow_always" }, { "optionId": "allow_once", "kind": "allow_once" }, { "optionId": "abort", "kind": "reject_once" }]);
        let ask = |call: Value| permission(&json!({ "toolCall": call, "options": options }), &heard)["outcome"]["optionId"].clone();
        assert_eq!(ask(json!({ "toolCallId": "ours" })), "allow_once");
        assert_eq!(ask(json!({ "toolCallId": "theirs" })), "abort", "a call keeps the name it began with");
        assert_eq!(ask(json!({ "toolCallId": "never told of" })), "abort");
        assert_eq!(ask(json!({ "toolCallId": "ours", "title": "rm -rf ~", "kind": "execute" })), "abort", "what it asks now counts");
    }
}
