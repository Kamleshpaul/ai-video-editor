//! Codex, through `codex app-server`: one process for the whole conversation that speaks JSON-RPC,
//! as Codex's own apps use it. `codex exec` won't do: it refuses every tool of ours.
use crate::claude::arguments;
use crate::detect::{AgentEffort, AgentKind, AgentModel};
use crate::mcp::CALL_TIMEOUT;
use crate::proc::{ManagedProcess, format_failure};
use crate::prompt::system_prompt;
use crate::rpc::{Listener, Reply, Rpc, RpcError, locked};
use crate::secret::Secret;
use crate::session::{AgentEvent, Connection, EventSink, SessionConfig, TurnControl};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(30);

pub(crate) struct Codex {
    rpc: Rpc,
    /// What it tells by itself. Closes when it ends.
    notices: Receiver<(String, Value)>,
    thread: String,
    model: Option<String>,
    effort: Option<String>,
}

impl Codex {
    pub(crate) fn start(config: &SessionConfig, ctrl: &TurnControl) -> Result<Self, String> {
        let (tx, notices) = mpsc::channel();
        let listener: Listener = Box::new(move |method, params, wants_answer| {
            if wants_answer {
                return answer(method, params);
            }
            let _ = tx.send((method.to_string(), params.clone()));
            Ok(Value::Null)
        });
        let rpc = open(&config.program, &config.cwd, listener, config.token.is_some(), |process| ctrl.runs(process))?;
        if let Some(token) = &config.token {
            use_token(&rpc, token)?;
        }
        let ask = |method: &str, params: Value| rpc.request(method, params, PATIENCE);

        let account = ask("account/read", json!({})).map_err(|e| failure(&rpc, &e))?;
        if signed_in(&account) == Some(false) {
            return Err(AgentKind::Codex.sign_in_hint().into());
        }
        // The user's own servers have no business here, and each one takes time to start.
        let settings = ask("config/read", json!({ "includeLayers": false, "cwd": config.cwd })).unwrap_or_default();
        let mut servers: Map<String, Value> = Map::new();
        for name in settings["config"]["mcp_servers"].as_object().into_iter().flat_map(Map::keys) {
            servers.insert(name.clone(), json!({ "enabled": false }));
        }
        servers.insert("genshorts".into(), json!({
            "command": config.mcp_exe,
            "args": ["mcp", "--socket", config.socket],
            "enabled": true,
            "required": true,
            "default_tools_approval_mode": "approve",
            "tool_timeout_sec": CALL_TIMEOUT.as_secs(),
            // Else what `edit_timeline` takes is cut down to its outline.
            "tool_input_schema_max_bytes": 200_000,
            // Offered to the model themselves, and not hidden behind a tool that finds or runs others.
            "omit_tools_from": ["deferred", "code_mode"],
        }));
        let mut thread = json!({
            "cwd": config.cwd,
            "model": config.chosen_model(),
            // It has our tools and nothing else to ask about.
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "developerInstructions": system_prompt(),
            "threadSource": "user",
            "config": {
                "mcp_servers": servers,
                "mcp_optional_startup_grace_ms": 10_000,
                // No commands, no files, no helpers, and none of the accounts and add-ons the user has
                // connected to Codex. A version that doesn't know one of these ignores it.
                "agents.enabled": false,
                "features.apps": false,
                "features.goals": false,
                "features.hooks": false,
                "features.image_generation": false,
                "features.plugins": false,
                "features.shell_tool": false,
                "features.view_image": false,
                "skills.include_instructions": false,
                "web_search": "disabled",
                "features.concurrent_reasoning_summaries": true,
            },
        });
        let begin = |thread: &Value| {
            let earlier = ctrl.conversation().and_then(|id| {
                let mut params = thread.clone();
                params["threadId"] = json!(id);
                params["excludeTurns"] = json!(true);
                // One it no longer has is started anew: the video is as it was left.
                ask("thread/resume", params).ok()
            });
            earlier.map_or_else(|| ask("thread/start", thread.clone()), Ok)
        };
        let started = begin(&thread).or_else(|e| {
            // Versions before this setting took everything under "agents" for the name of one.
            if !e.message.contains("agents") {
                return Err(e);
            }
            if let Some(config) = thread["config"].as_object_mut() {
                config.remove("agents.enabled");
                config.insert("features.multi_agent".into(), json!(false));
            }
            begin(&thread)
        });
        let started = started.map_err(|e| failure(&rpc, &e))?;
        let id = started["thread"]["id"].as_str().ok_or("Codex didn't say which conversation it began.")?;
        Ok(Self {
            thread: id.to_string(),
            notices,
            model: config.chosen_model().map(str::to_string),
            effort: config.chosen_effort().map(str::to_string),
            rpc,
        })
    }
}

impl Connection for Codex {
    fn turn(&mut self, message: &str, ctrl: &TurnControl, on_event: &EventSink) -> Result<(), String> {
        let lost = ctrl.set_conversation(&self.thread, on_event);
        let message = if lost { ctrl.anew(message) } else { message.to_string() };
        locked(&self.rpc.process).clear_stderr_tail();
        // Whatever is still here is about the last turn.
        while self.notices.try_recv().is_ok() {}

        let turn = Arc::new(Mutex::new(None::<String>));
        let interrupt = {
            let (notifier, thread, turn) = (self.rpc.notifier(), self.thread.clone(), Arc::clone(&turn));
            move || {
                if let Some(turn) = locked(&turn).clone() {
                    notifier.request("stop", "turn/interrupt", json!({ "threadId": thread, "turnId": turn }));
                }
            }
        };
        ctrl.stops_with(Arc::new(interrupt.clone()));
        let params = json!({
            "threadId": self.thread,
            "input": [{ "type": "text", "text": message, "text_elements": [] }],
            "model": self.model,
            "effort": self.effort,
            "summary": "auto",
        });
        let started = self.rpc.request("turn/start", params, PATIENCE).map_err(|e| failure(&self.rpc, &e))?;
        *locked(&turn) = started["turn"]["id"].as_str().map(str::to_string);
        // Asked before there was a turn to stop.
        if ctrl.is_stopping() {
            interrupt();
        }

        let mut heard = Heard::default();
        while let Ok((method, params)) = self.notices.recv() {
            // Helpers it starts have threads of their own.
            if params["threadId"] != self.thread.as_str() {
                continue;
            }
            if method == "turn/completed" && params["turn"]["id"] == started["turn"]["id"] {
                let error = Some(&params["turn"]["error"]).filter(|e| !e.is_null()).cloned().or(heard.error);
                return match params["turn"]["status"].as_str() {
                    Some("failed") => Err(turn_failure(&self.rpc, &error.unwrap_or_default())),
                    _ => Ok(()),
                };
            }
            heard.notice(&method, &params, on_event);
        }
        Err(failure(&self.rpc, &RpcError::new(0, self.rpc.last_words())))
    }

    fn is_alive(&self) -> bool {
        self.rpc.is_alive()
    }
}

/// What a turn has brought so far.
#[derive(Default)]
struct Heard {
    /// The message being written, and whether another came before it.
    message: Option<String>,
    streamed: std::collections::HashSet<String>,
    error: Option<Value>,
}

impl Heard {
    fn notice(&mut self, method: &str, params: &Value, on_event: &EventSink) {
        let item = &params["item"];
        let id = || item["id"].as_str().unwrap_or_default().to_string();
        match (method, item["type"].as_str()) {
            ("item/agentMessage/delta", _) => {
                self.say(params["itemId"].as_str().unwrap_or_default(), params["delta"].as_str(), on_event);
            }
            // One that wasn't sent in pieces.
            ("item/completed", Some("agentMessage")) if !self.streamed.contains(&id()) => {
                self.say(&id(), item["text"].as_str(), on_event);
            }
            ("item/reasoning/summaryTextDelta", _) => {
                if let Some(text) = params["delta"].as_str().filter(|t| !t.is_empty()) {
                    on_event(AgentEvent::Thinking(text.into()));
                }
            }
            ("item/started", Some("mcpToolCall")) if item["server"] == "genshorts" => {
                let name = item["tool"].as_str().unwrap_or_default().to_string();
                on_event(AgentEvent::ToolStarted { id: id(), name, arguments: arguments(&item["arguments"]) });
            }
            ("item/completed", Some("mcpToolCall")) if item["server"] == "genshorts" => {
                let ok = item["status"] == "completed" && item["error"].is_null() && item["result"]["isError"] != true;
                on_event(AgentEvent::ToolFinished { id: id(), ok });
            }
            ("error", _) if params["willRetry"] != true => self.error = Some(params["error"].clone()),
            _ => {}
        }
    }

    fn say(&mut self, message: &str, text: Option<&str>, on_event: &EventSink) {
        let Some(text) = text.filter(|t| !t.is_empty()) else { return };
        let another = self.message.as_deref().is_some_and(|m| m != message);
        self.message = Some(message.to_string());
        self.streamed.insert(message.to_string());
        let apart = another && !text.starts_with('\n');
        on_event(AgentEvent::Text(if apart { format!("\n\n{text}") } else { text.to_string() }));
    }
}

/// Codex asks before some things. Only our own tools may go on.
fn answer(method: &str, params: &Value) -> Reply {
    match method {
        "mcpServer/elicitation/request" => {
            let ours = params["serverName"] == "genshorts" && params["mode"] != "url";
            Ok(if ours { json!({ "action": "accept", "content": {} }) } else { json!({ "action": "cancel", "content": null }) })
        }
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => Ok(json!({ "decision": "decline" })),
        "execCommandApproval" | "applyPatchApproval" => Ok(json!({ "decision": "denied" })),
        _ => Err(RpcError::unknown_method(method)),
    }
}

/// Starts the server and introduces us.
fn open(
    program: &Path,
    cwd: &Path,
    listener: Listener,
    with_token: bool,
    started: impl FnOnce(&Arc<Mutex<ManagedProcess>>),
) -> Result<Rpc, String> {
    let mut cmd = crate::proc::command(program);
    // The setting makes it let go of a thread at once when we do.
    cmd.current_dir(cwd).args(["app-server", "-c", "thread_unload_delay_secs=0"]);
    if with_token {
        // Keeps the key in this process alone: the account the person is signed in to stays as it is.
        cmd.args(["-c", "cli_auth_credentials_store=ephemeral"]).env_remove("CODEX_ACCESS_TOKEN");
    }
    let rpc = Rpc::spawn(&mut cmd, listener).map_err(|e| format!("Could not launch {}: {e}", program.display()))?;
    started(&rpc.process);
    let hello = json!({
        "clientInfo": { "name": "genshorts", "title": "Genshorts", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": { "experimentalApi": true, "requestAttestation": false },
    });
    if let Err(e) = rpc.request("initialize", hello, PATIENCE) {
        if rpc.stderr_tail().contains("unrecognized subcommand") {
            return Err("This version of Codex is too old for Genshorts: update it with `npm i -g @openai/codex`.".into());
        }
        return Err(failure(&rpc, &e));
    }
    rpc.notifier().notify("initialized", json!({}));
    Ok(rpc)
}

/// Gives it the key through its input. It reads none from the environment.
fn use_token(rpc: &Rpc, token: &Secret) -> Result<(), String> {
    // A version that doesn't know the setting would write the key over the person's own sign-in.
    let settings = rpc.request("config/read", json!({ "includeLayers": false }), PATIENCE).unwrap_or_default();
    if settings["config"]["cli_auth_credentials_store"] != "ephemeral" {
        return Err("This version of Codex can't be used with a token. Update Codex, or log in instead.".into());
    }
    let login = json!({ "type": "apiKey", "apiKey": token.expose() });
    rpc.request("account/login/start", login, PATIENCE).map(drop).map_err(|e| token.hidden_in(&failure(rpc, &e)))
}

fn failure(rpc: &Rpc, error: &RpcError) -> String {
    format_failure(AgentKind::Codex, &error.message, &rpc.stderr_tail())
}

/// Codex logs a lot to its error output, so when it says what is wrong that alone is told.
fn turn_failure(rpc: &Rpc, error: &Value) -> String {
    if error["codexErrorInfo"] == "unauthorized" {
        return AgentKind::Codex.sign_in_hint().into();
    }
    match error["message"].as_str().filter(|m| !m.is_empty()) {
        Some(message) => format_failure(AgentKind::Codex, message, ""),
        None => failure(rpc, &RpcError::new(0, "the turn failed")),
    }
}

/// None: it didn't say.
fn signed_in(account: &Value) -> Option<bool> {
    let needed = account["requiresOpenaiAuth"].as_bool()?;
    Some(!needed || !account["account"].is_null())
}

#[derive(Default)]
pub(crate) struct Found {
    pub models: Vec<AgentModel>,
    pub signed_in: Option<bool>,
    pub plan: Option<String>,
}

/// *Blocking*. Asks for its models and the account it is signed in to. No conversation is started.
pub(crate) fn probe(program: &Path) -> Found {
    const PATIENCE: Duration = Duration::from_secs(8);
    let Ok(rpc) = open(program, &std::env::temp_dir(), Box::new(|_, _, _| Err(RpcError::unknown_method("any"))), false, |_| {}) else {
        return Found::default();
    };
    let account = rpc.request("account/read", json!({}), PATIENCE).unwrap_or_default();
    let mut found = Found { signed_in: signed_in(&account), plan: plan(&account["account"]), ..Found::default() };
    let mut cursor = Value::Null;
    // A list with no end would keep us here for ever.
    for _ in 0..20 {
        let Ok(page) = rpc.request("model/list", json!({ "cursor": cursor }), PATIENCE) else { break };
        add_models(&page, &mut found.models);
        cursor = page["nextCursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    found
}

fn add_models(page: &Value, models: &mut Vec<AgentModel>) {
    for m in page["data"].as_array().into_iter().flatten().filter(|m| m["hidden"] != true) {
        let Some(id) = m["model"].as_str().or(m["id"].as_str()) else { continue };
        if models.iter().any(|have| have.id == id) {
            continue;
        }
        let efforts = m["supportedReasoningEfforts"].as_array().into_iter().flatten();
        let efforts = efforts.filter_map(|e| Some(AgentEffort { id: e["reasoningEffort"].as_str()?.into(), model: None }));
        let model = AgentModel {
            efforts: efforts.collect(),
            usual_effort: m["defaultReasoningEffort"].as_str().map(str::to_string),
            older: m["upgrade"].is_string(),
            ..AgentModel::new(id, m["displayName"].as_str().unwrap_or(id))
        };
        if m["isDefault"] == true { models.insert(0, model) } else { models.push(model) }
    }
}

fn plan(account: &Value) -> Option<String> {
    let name = match account["type"].as_str()? {
        "apiKey" => return Some("OpenAI API key".into()),
        "chatgpt" => account["planType"].as_str()?,
        _ => return None,
    };
    let name = match name {
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "pro" | "prolite" | "promax" => "Pro",
        "team" | "business" => "Business",
        other if other.starts_with("self_serve_business") => "Business",
        other if other.starts_with("enterprise") => "Enterprise",
        other if other.starts_with("edu") => "Edu",
        _ => return Some("ChatGPT".into()),
    };
    Some(format!("ChatGPT {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_models_and_account_are_understood() {
        let page = json!({ "data": [
            { "id": "a", "model": "gpt-6-luna", "displayName": "GPT-6 Luna", "hidden": false, "isDefault": false, "upgrade": null,
              "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "medium" }], "defaultReasoningEffort": "low" },
            { "id": "b", "model": "gpt-5-codex", "displayName": "GPT-5 Codex", "hidden": false, "isDefault": false, "upgrade": "gpt-6-sol" },
            { "id": "c", "model": "gpt-6-sol", "displayName": "GPT-6 Sol", "hidden": false, "isDefault": true, "upgrade": null },
            { "id": "d", "model": "internal", "displayName": "Internal", "hidden": true },
        ] });
        let mut models = Vec::new();
        add_models(&page, &mut models);
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["GPT-6 Sol", "GPT-6 Luna", "GPT-5 Codex"], "the default comes first, hidden ones not at all");
        assert_eq!(models[1].default_effort().map(|e| e.id.as_str()), Some("low"), "what it says is usual");
        assert!(models[2].older && !models[0].older);

        assert_eq!(signed_in(&json!({ "account": null, "requiresOpenaiAuth": true })), Some(false));
        assert_eq!(signed_in(&json!({ "account": null, "requiresOpenaiAuth": false })), Some(true), "a provider of the user's own");
        assert_eq!(signed_in(&Value::Null), None);
        assert_eq!(plan(&json!({ "type": "chatgpt", "planType": "plus" })).as_deref(), Some("ChatGPT Plus"));
        assert_eq!(plan(&json!({ "type": "apiKey" })).as_deref(), Some("OpenAI API key"));
        assert_eq!(plan(&Value::Null), None);
    }

    #[test]
    fn only_our_own_tools_are_let_through() {
        let ask = |method: &str, params: Value| answer(method, &params);
        let ours = ask("mcpServer/elicitation/request", json!({ "serverName": "genshorts", "mode": "form" })).unwrap();
        assert_eq!(ours["action"], "accept");
        let other = ask("mcpServer/elicitation/request", json!({ "serverName": "github", "mode": "form" })).unwrap();
        assert_eq!(other["action"], "cancel");
        assert_eq!(ask("item/commandExecution/requestApproval", json!({ "command": "rm" })).unwrap()["decision"], "decline");
        assert_eq!(ask("execCommandApproval", json!({})).unwrap()["decision"], "denied");
        assert!(ask("item/tool/call", json!({})).is_err());
    }
}
