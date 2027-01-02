use genshorts_agent::{AgentEvent, AgentKind, Desk, Session, SessionConfig};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "genshorts-agent-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/usr/bin/env python3\n{body}")).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

fn base_config(kind: AgentKind, program: PathBuf, cwd: &Path) -> SessionConfig {
    SessionConfig {
        kind,
        program,
        version: None,
        model: Some("test-model".into()),
        effort: Some("high".into()),
        cwd: cwd.to_path_buf(),
        mcp_exe: PathBuf::from("/usr/bin/true"),
        socket: cwd.join("dummy.sock"),
        desk: Desk::Editor,
        resume: None,
        token: None,
    }
}

fn wait_until(events: &Arc<Mutex<Vec<AgentEvent>>>, pred: impl Fn(&[AgentEvent]) -> bool, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred(&events.lock().unwrap()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for event; got: {:?}", *events.lock().unwrap());
}

fn done_count(events: &[AgentEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Finished | AgentEvent::Failed(_)))
        .count()
}

/// A session and all it reported.
struct Talk {
    session: Session,
    events: Arc<Mutex<Vec<AgentEvent>>>,
}

impl Talk {
    fn new(config: SessionConfig) -> Self {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        Self { session: Session::new(config, Arc::new(move |ev| sink.lock().unwrap().push(ev))), events }
    }

    /// Runs one turn and gives what it brought.
    fn turn(&self, message: &str) -> Vec<AgentEvent> {
        self.events.lock().unwrap().clear();
        self.session.send(message).unwrap();
        self.finished()
    }

    fn finished(&self) -> Vec<AgentEvent> {
        wait_until(&self.events, |ev| done_count(ev) == 1, Duration::from_secs(8));
        self.events.lock().unwrap().clone()
    }

    /// Starts a turn, stops it once `begun` shows in the log, and says how long that took.
    fn stopped(&self, message: &str, log: &Path, begun: &str) -> (Vec<AgentEvent>, Duration) {
        self.events.lock().unwrap().clear();
        let before = lines(log).iter().filter(|l| l.contains(begun)).count();
        self.session.send(message).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while lines(log).iter().filter(|l| l.contains(begun)).count() == before {
            assert!(Instant::now() < deadline, "it never began: {:?}", lines(log));
            std::thread::sleep(Duration::from_millis(10));
        }
        let asked = Instant::now();
        self.session.stop();
        let events = self.finished();
        (events, asked.elapsed())
    }
}

fn said(events: &[AgentEvent]) -> String {
    let text = |e: &AgentEvent| if let AgentEvent::Text(t) = e { Some(t.clone()) } else { None };
    events.iter().filter_map(text).collect()
}

fn why(events: &[AgentEvent]) -> &str {
    match events.last() {
        Some(AgentEvent::Failed(why)) => why,
        other => panic!("expected a failure, got {other:?}"),
    }
}

fn lines(log: &Path) -> Vec<String> {
    fs::read_to_string(log).unwrap_or_default().lines().map(str::to_string).collect()
}

fn count(log: &Path, what: &str) -> usize {
    lines(log).iter().filter(|l| l.starts_with(what)).count()
}

/// What every fake agent begins with: it keeps a log of what it was told.
const FAKE: &str = r#"
import json, os, sys, threading, time
LOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "log")
LOCK = threading.Lock()
def log(text):
    with open(LOG, "a") as f:
        f.write(text + "\n")
def send(message):
    with LOCK:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()
args = sys.argv[1:]
log("START " + " ".join(args[:3]))
"#;

fn fake(dir: &Path, body: &str) -> (PathBuf, PathBuf) {
    (write_script(dir, "fake-agent", &format!("{FAKE}{body}")), dir.join("log"))
}

const FAKE_CLAUDE: &str = r#"
resumed = args[args.index("--resume") + 1] if "--resume" in args else None
sid = resumed or "claude-sess-1"
assert os.environ["MCP_CONNECTION_NONBLOCKING"] == "0"
server = json.loads(args[args.index("--mcp-config") + 1])["mcpServers"]["genshorts"]
assert server["alwaysLoad"] and server["timeout"] > 600000
log("MCP_ARGS " + json.dumps(server["args"]))
sys_prompt = args[args.index("--system-prompt") + 1] if "--system-prompt" in args else ""
log("SYSTEM " + ("LIBRARY" if "media library inside Genshorts" in sys_prompt else "EDITOR"))
def result(**more):
    send({"type": "result", "subtype": "success", "is_error": False, "result": "done", "session_id": sid, **more})
def text(piece):
    send({"type": "stream_event", "session_id": sid, "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": piece}}})
if resumed == "forgotten":
    send({"type": "result", "subtype": "error_during_execution", "is_error": True, "session_id": "another-id",
          "errors": ["No conversation found with session ID: forgotten"], "startup_failure_reason": "resume_target_not_found"})
    sys.stderr.write("No conversation found with session ID: forgotten\n")
    sys.exit(1)
send({"type": "system", "subtype": "init", "session_id": sid})
for line in sys.stdin:
    message = json.loads(line)
    if message["type"] == "control_request":
        log("STOP " + message["request"]["subtype"])
        send({"type": "control_response", "response": {"subtype": "success", "request_id": message["request_id"]}})
        result(subtype="error_during_execution", is_error=True, terminal_reason="aborted_streaming")
        continue
    asked = message["message"]["content"]
    log("ASKED " + asked)
    if asked == "fail-auth":
        sys.stderr.write("Error: Invalid API key\n"); sys.stderr.flush()
        result(subtype="error_during_execution", is_error=True, result="Unauthorized")
    elif asked == "fail-boom":
        sys.stderr.write("boom detail on stderr\n"); sys.stderr.flush()
        result(subtype="error_during_execution", is_error=True, result="", errors=["model exploded"])
    elif "tidy" in asked and "new one" not in asked:
        result(subtype="success", is_error=True, result="Prompt is too long")
    elif asked == "hang":
        pass
    elif asked == "hang-deaf":
        time.sleep(30)
    else:
        send({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "plan..."}}})
        text("Hi ")
        text("there")
        send({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Hi there"},
            {"type": "tool_use", "id": "tu1", "name": "mcp__genshorts__get_project", "input": {}}]}})
        send({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu1", "is_error": False}]}})
        assert args[args.index("--model") + 1] == "test-model" and args[args.index("--effort") + 1] == "high"
        text(f"resumed={resumed}" if resumed else "fresh")
        result()
"#;

#[test]
fn claude_streams_tools_and_failures() {
    let dir = TempDir::new("claude");
    let (program, log) = fake(dir.path(), FAKE_CLAUDE);
    let talk = Talk::new(base_config(AgentKind::Claude, program.clone(), dir.path()));
    let tool = |id: &str| AgentEvent::ToolStarted { id: id.into(), name: "get_project".into(), arguments: "{}".into() };
    assert_eq!(
        talk.turn("hello"),
        [
            AgentEvent::Started { session_id: "claude-sess-1".into() },
            AgentEvent::Thinking("plan...".into()),
            AgentEvent::Text("Hi ".into()),
            AgentEvent::Text("there".into()),
            tool("tu1"),
            AgentEvent::ToolFinished { id: "tu1".into(), ok: true },
            AgentEvent::Text("\n\nfresh".into()),
            AgentEvent::Finished,
        ],
        "each thing once, in order"
    );
    assert!(why(&talk.turn("fail-auth")).contains("not signed in"));
    let failed = talk.turn("fail-boom");
    assert!(why(&failed).contains("model exploded") && why(&failed).contains("boom detail on stderr"), "{failed:?}");
    assert_eq!(said(&talk.turn("again")), "Hi there\n\nfresh");
    assert_eq!(count(&log, "START"), 1, "one process for the whole conversation");

    // Another session goes on with the conversation.
    let mut config = base_config(AgentKind::Claude, program, dir.path());
    config.resume = Some("claude-sess-1".into());
    assert_eq!(said(&Talk::new(config).turn("follow up")), "Hi there\n\nresumed=claude-sess-1");
}

#[test]
fn claude_stops_and_stays() {
    let dir = TempDir::new("claude-stop");
    let (program, log) = fake(dir.path(), FAKE_CLAUDE);
    let talk = Talk::new(base_config(AgentKind::Claude, program, dir.path()));
    let (events, took) = talk.stopped("hang", &log, "ASKED hang");
    assert_eq!(events.last(), Some(&AgentEvent::Finished), "{events:?}");
    assert!(took < Duration::from_millis(900), "{took:?}");
    assert!(!talk.session.is_busy());
    assert_eq!(said(&talk.turn("go on")), "Hi there\n\nfresh");
    assert_eq!((count(&log, "STOP interrupt"), count(&log, "START")), (1, 1), "the same process answers");

    // One that doesn't listen is ended, and the next message starts another with the conversation.
    let (events, took) = talk.stopped("hang-deaf", &log, "ASKED hang-deaf");
    assert_eq!(events.last(), Some(&AgentEvent::Finished), "{events:?}");
    assert!(took > Duration::from_millis(1500) && took < Duration::from_secs(4), "{took:?}");
    assert_eq!(said(&talk.turn("and now")), "Hi there\n\nresumed=claude-sess-1");
    assert_eq!(count(&log, "START"), 2);
}

#[test]
fn a_conversation_claude_no_longer_has_begins_anew() {
    let dir = TempDir::new("claude-gone");
    let (program, log) = fake(dir.path(), FAKE_CLAUDE);
    let mut config = base_config(AgentKind::Claude, program, dir.path());
    config.resume = Some("forgotten".into());
    let events = Talk::new(config).turn("hello");
    assert!(said(&events).starts_with("The AI no longer has our earlier messages"), "{events:?}");
    assert!(said(&events).ends_with("Hi there\n\nfresh"));
    let started: Vec<&AgentEvent> = events.iter().filter(|e| matches!(e, AgentEvent::Started { .. })).collect();
    assert_eq!(started, [&AgentEvent::Started { session_id: "claude-sess-1".into() }]);
    assert_eq!((count(&log, "START"), count(&log, "ASKED hello")), (2, 1));
}

#[test]
fn a_chat_that_has_grown_too_long_goes_on_in_a_new_one() {
    let dir = TempDir::new("claude-long");
    let (program, log) = fake(dir.path(), FAKE_CLAUDE);
    let talk = Talk::new(base_config(AgentKind::Claude, program, dir.path()));
    assert!(why(&talk.turn("tidy it up")).contains("too long"), "with nothing before it, a new one wouldn't help");
    talk.turn("hello");
    let events = talk.turn("tidy it up");
    assert_eq!(events.last(), Some(&AgentEvent::Finished), "{events:?}");
    assert!(said(&events).starts_with("Our chat had grown too long") && said(&events).ends_with("fresh"), "{events:?}");
    assert_eq!(count(&log, "START"), 2);
    assert!(lines(&log).iter().any(|l| l.contains("look at it before you change anything")), "{:?}", lines(&log));
}

#[test]
fn an_agent_that_lost_the_conversation_is_told_of_it() {
    for (kind, fake_one) in [(AgentKind::Claude, FAKE_CLAUDE), (AgentKind::OpenCode, FAKE_ACP), (AgentKind::Codex, FAKE_CODEX)] {
        let dir = TempDir::new("told-again");
        let (program, log) = fake(dir.path(), fake_one);
        let turn = |resume: &str| {
            let mut config = base_config(kind, program.clone(), dir.path());
            config.resume = Some(resume.into());
            let talk = Talk::new(config);
            talk.session.send_with("only the new words", "the whole chat and the new words").unwrap();
            talk.finished()
        };
        let events = turn("forgotten");
        assert_eq!(events.last(), Some(&AgentEvent::Finished), "{kind:?} {events:?}");
        assert!(!said(&events).contains("no longer has"), "{kind:?}: nothing was lost for the person");
        assert!(lines(&log).iter().any(|l| l.contains("the whole chat")), "{kind:?} {:?}", lines(&log));
        let before = lines(&log).len();
        turn("still-there");
        let since = lines(&log).split_off(before).join("\n");
        assert!(since.contains("only the new words") && !since.contains("the whole chat"), "{kind:?} {since}");
    }
}

const FAKE_ACP: &str = r#"
log("SETTINGS " + os.environ.get("OPENCODE_CONFIG_CONTENT", ""))
asked, stop = {}, threading.Event()
sid, model = "acp-sess-99", None
MODELS = [{"id": "model", "category": "model", "type": "select", "currentValue": "default", "options": []}]
def reply(rid, result):
    send({"jsonrpc": "2.0", "id": rid, "result": result})
def fail(rid, code, message, **data):
    send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message, "data": data}})
def update(kind, **more):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": sid, "update": {"sessionUpdate": kind, **more}}})
def permission(rid, call):
    asked[rid] = threading.Event()
    send({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {"sessionId": sid, "toolCall": call,
          "options": [{"optionId": "allow", "kind": "allow_once"}, {"optionId": "deny", "kind": "reject_once"}]}})
    asked[rid].wait(timeout=5)
def prompt(rid, text):
    has_lib = "media library inside Genshorts" in text
    log("PROMPT " + text.splitlines()[-1] + (" WITH LIBRARY" if has_lib else (" WITH INSTRUCTIONS" if len(text) > 500 else "")))
    if text.endswith("fail"):
        return fail(rid, -32000, "Something it wants first")
    if text.endswith("broken"):
        return fail(rid, -32603, "Internal error", details="the provider is down")
    if text.endswith("hang"):
        stop.wait(timeout=30)
        stop.clear()
        return reply(rid, {"stopReason": "cancelled"})
    update("agent_thought_chunk", content={"type": "text", "text": "thinking"})
    permission(100, {"title": "genshorts_get_project", "kind": "other"})
    permission(101, {"title": "bash", "kind": "execute"})
    update("tool_call", toolCallId="tc1", title="genshorts_get_project", rawInput={})
    update("tool_call_update", toolCallId="tc1", status="completed")
    update("agent_message_chunk", content={"type": "text", "text": f"model={model}"})
    reply(rid, {"stopReason": "end_turn"})
for line in sys.stdin:
    m = json.loads(line)
    rid, method, params = m.get("id"), m.get("method"), m.get("params", {})
    if method is None:
        log(f"ANSWER {rid} {m['result']['outcome'].get('optionId')}")
        asked.pop(rid).set()
    elif method == "initialize":
        log("ABLE " + json.dumps(params["clientCapabilities"]))
        reply(rid, {"protocolVersion": 1, "agentCapabilities": {"loadSession": True, "sessionCapabilities": {"resume": {}}}})
    elif method == "session/new":
        log("MCP_ARGS " + json.dumps(params["mcpServers"][0]["args"]))
        if os.path.exists(os.path.join(os.path.dirname(LOG), "slow")):
            log("SLOW")
            time.sleep(30)
        reply(rid, {"sessionId": sid, "configOptions": MODELS})
    elif method in ("session/resume", "session/load"):
        log(f"{method} {params['sessionId']}")
        if params["sessionId"] == "forgotten":
            fail(rid, -32602, "no such session")
        else:
            reply(rid, {"configOptions": MODELS})
    elif method == "session/set_config_option":
        if params["value"] == "gone-model":
            fail(rid, -32602, "unknown model")
            continue
        model = params["value"]
        reply(rid, {})
    elif method == "session/prompt":
        threading.Thread(target=prompt, args=(rid, params["prompt"][0]["text"]), daemon=True).start()
    elif method == "session/cancel":
        log("CANCEL")
        stop.set()
"#;

#[test]
fn acp_streams_and_lets_only_our_tools_through() {
    let dir = TempDir::new("acp");
    let (program, log) = fake(dir.path(), FAKE_ACP);
    let talk = Talk::new(base_config(AgentKind::OpenCode, program.clone(), dir.path()));
    assert_eq!(
        talk.turn("hello"),
        [
            AgentEvent::Started { session_id: "acp-sess-99".into() },
            AgentEvent::Thinking("thinking".into()),
            AgentEvent::ToolStarted { id: "tc1".into(), name: "get_project".into(), arguments: "{}".into() },
            AgentEvent::ToolFinished { id: "tc1".into(), ok: true },
            AgentEvent::Text("model=test-model".into()),
            AgentEvent::Finished,
        ]
    );
    let heard = lines(&log);
    assert!(heard.contains(&"ABLE {}".into()), "it is offered no files and no terminal: {heard:?}");
    assert!(heard.contains(&"ANSWER 100 allow".into()) && heard.contains(&"ANSWER 101 deny".into()), "{heard:?}");
    assert!(heard.iter().any(|l| l.starts_with("SETTINGS") && l.contains("deny")), "{heard:?}");

    // It stops when asked and answers the next message; what it is here for is said only once.
    let (events, took) = talk.stopped("hang", &log, "PROMPT hang");
    assert_eq!(events.last(), Some(&AgentEvent::Finished));
    assert!(took < Duration::from_millis(900), "{took:?}");
    assert_eq!(said(&talk.turn("go on")), "model=test-model");
    assert_eq!((count(&log, "CANCEL"), count(&log, "START")), (1, 1));
    let told: Vec<String> = lines(&log).into_iter().filter(|l| l.starts_with("PROMPT")).collect();
    assert_eq!(told, ["PROMPT hello WITH INSTRUCTIONS", "PROMPT hang", "PROMPT go on"]);

    assert!(why(&talk.turn("fail")).contains("opencode auth login"));
    assert!(why(&talk.turn("broken")).contains("the provider is down"));
}

#[test]
fn acp_goes_on_with_a_conversation_or_begins_another() {
    let dir = TempDir::new("acp-resume");
    let (program, log) = fake(dir.path(), FAKE_ACP);
    let mut config = base_config(AgentKind::OpenCode, program, dir.path());
    config.resume = Some("acp-sess-7".into());
    assert_eq!(said(&Talk::new(config.clone()).turn("next")), "model=test-model");
    assert_eq!((count(&log, "session/resume acp-sess-7"), count(&log, "session/load")), (1, 0));
    assert_eq!(count(&log, "PROMPT next WITH"), 0, "it knows what it is here for");

    config.resume = Some("forgotten".into());
    let events = Talk::new(config.clone()).turn("next");
    assert_eq!(events[0], AgentEvent::Started { session_id: "acp-sess-99".into() });
    assert_eq!(count(&log, "PROMPT next WITH"), 1);

    // Another model than the one chosen would be a surprise.
    config.model = Some("gone-model".into());
    let events = Talk::new(config).turn("next");
    assert_eq!(why(&events), "OpenCode can't use the model gone-model: unknown model");
}

#[test]
fn stopping_works_while_an_agent_is_still_starting() {
    let dir = TempDir::new("acp-slow");
    let (program, log) = fake(dir.path(), FAKE_ACP);
    fs::write(dir.path().join("slow"), "").unwrap();
    let talk = Talk::new(base_config(AgentKind::Copilot, program, dir.path()));
    let (events, took) = talk.stopped("hello", &log, "SLOW");
    assert_eq!(events, [AgentEvent::Finished]);
    assert!(took < Duration::from_secs(1), "{took:?}");
    fs::remove_file(dir.path().join("slow")).unwrap();
    assert_eq!(said(&talk.turn("hello")), "model=test-model");
}

const FAKE_CODEX: &str = r#"
assert args[0] == "app-server"
def reply(rid, result):
    send({"id": rid, "result": result})
def notice(method, **params):
    send({"method": method, "params": {"threadId": thread, **params}})
def item(kind, **item):
    notice("item/" + kind, item=item)
def done(turn, status, error=None):
    notice("turn/completed", turn={"id": turn, "status": status, "error": error})
thread, turns, initialized = None, 0, False
for line in sys.stdin:
    m = json.loads(line)
    rid, method, params = m.get("id"), m.get("method"), m.get("params", {})
    if method is None:
        log("ANSWER " + json.dumps(m.get("result")))
        continue
    if method == "initialize":
        assert params["capabilities"]["experimentalApi"] and params["clientInfo"]["name"] == "genshorts"
        reply(rid, {"userAgent": "fake"})
    elif method == "initialized":
        initialized = True
    elif method == "account/read":
        assert initialized
        out = os.path.exists(os.path.join(os.path.dirname(LOG), "signed-out"))
        reply(rid, {"account": None if out else {"type": "chatgpt", "planType": "plus"}, "requiresOpenaiAuth": True})
    elif method == "config/read":
        reply(rid, {"config": {"mcp_servers": {"github.tools": {"command": "x"}}}})
    elif method in ("thread/start", "thread/resume"):
        servers = params["config"]["mcp_servers"]
        ours = servers["genshorts"]
        assert ours["default_tools_approval_mode"] == "approve" and ours["args"][:2] == ["mcp", "--socket"]
        log("MCP_ARGS " + json.dumps(ours["args"]))
        log("SYSTEM " + ("LIBRARY" if "media library inside Genshorts" in params["developerInstructions"] else "EDITOR"))
        assert servers["github.tools"] == {"enabled": False}
        assert params["approvalPolicy"] == "never" and params["sandbox"] == "read-only"
        assert len(params["developerInstructions"]) > 500
        log(f"{method} {params.get('threadId')} model={params['model']}")
        if params.get("threadId") == "forgotten":
            send({"id": rid, "error": {"code": -32600, "message": "no rollout found for thread id forgotten"}})
            continue
        thread = params.get("threadId") or "codex-thread-7"
        reply(rid, {"thread": {"id": thread}, "model": params["model"]})
    elif method == "turn/interrupt":
        log("INTERRUPT " + params["turnId"])
        reply(rid, {})
        done(params["turnId"], "interrupted")
    elif method == "turn/start":
        turns += 1
        turn, text = f"turn-{turns}", params["input"][0]["text"]
        assert params["effort"] == "high"
        reply(rid, {"turn": {"id": turn, "status": "inProgress"}})
        log("ASKED " + text)
        if text == "hang":
            continue
        if text == "crash":
            sys.stderr.write("thread 'main' panicked\n"); sys.stderr.flush()
            os._exit(101)
        if text == "fail":
            done(turn, "failed", {"message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded"})
            continue
        if text == "signed out":
            done(turn, "failed", {"message": "401", "codexErrorInfo": "unauthorized"})
            continue
        send({"method": "item/agentMessage/delta", "params": {"threadId": "a-helper", "itemId": "x", "delta": "not for you"}})
        notice("item/reasoning/summaryTextDelta", itemId="r1", delta="planning")
        notice("item/agentMessage/delta", itemId="a1", delta="Let me ")
        notice("item/agentMessage/delta", itemId="a1", delta="look.")
        item("completed", type="agentMessage", id="a1", text="Let me look.")
        send({"id": 900 + turns, "method": "mcpServer/elicitation/request", "params": {"threadId": thread, "serverName": "genshorts", "mode": "form", "message": "ok?"}})
        item("started", type="mcpToolCall", id="m1", server="genshorts", tool="get_project", arguments={}, status="inProgress")
        item("completed", type="mcpToolCall", id="m1", server="genshorts", tool="get_project", arguments={}, status="completed", error=None)
        item("completed", type="agentMessage", id="a2", text="It is empty.")
        item("completed", type="agentMessage", id="a3", text="Shall I begin?")
        done("another-turn", "completed")
        done(turn, "completed")
"#;

#[test]
fn codex_streams_through_its_app_server() {
    let dir = TempDir::new("codex");
    let (program, log) = fake(dir.path(), FAKE_CODEX);
    let talk = Talk::new(base_config(AgentKind::Codex, program.clone(), dir.path()));
    let events = talk.turn("hello");
    assert_eq!(
        events,
        [
            AgentEvent::Started { session_id: "codex-thread-7".into() },
            AgentEvent::Thinking("planning".into()),
            AgentEvent::Text("Let me ".into()),
            AgentEvent::Text("look.".into()),
            AgentEvent::ToolStarted { id: "m1".into(), name: "get_project".into(), arguments: "{}".into() },
            AgentEvent::ToolFinished { id: "m1".into(), ok: true },
            AgentEvent::Text("\n\nIt is empty.".into()),
            AgentEvent::Text("\n\nShall I begin?".into()),
            AgentEvent::Finished,
        ]
    );
    assert!(lines(&log).iter().any(|l| l.starts_with("ANSWER") && l.contains("accept")), "{:?}", lines(&log));

    let (events, took) = talk.stopped("hang", &log, "ASKED hang");
    assert_eq!(events.last(), Some(&AgentEvent::Finished));
    assert!(took < Duration::from_millis(900), "{took:?}");
    assert_eq!(why(&talk.turn("fail")), "Codex failed: You've hit your usage limit.");
    assert!(why(&talk.turn("signed out")).contains("codex login"));
    assert_eq!((count(&log, "INTERRUPT turn-2"), count(&log, "START")), (1, 1), "one process for all of it");

    // One that breaks down is started again with the same conversation.
    let failed = talk.turn("crash");
    assert!(why(&failed).contains("101") && why(&failed).contains("panicked"), "{failed:?}");
    assert!(said(&talk.turn("hello")).ends_with("Shall I begin?"));
    assert_eq!(count(&log, "thread/resume codex-thread-7"), 1);
}

#[test]
fn codex_says_when_nobody_is_signed_in_and_forgets_lost_conversations() {
    let dir = TempDir::new("codex-out");
    let (program, log) = fake(dir.path(), FAKE_CODEX);
    let mut config = base_config(AgentKind::Codex, program, dir.path());
    config.resume = Some("forgotten".into());
    let events = Talk::new(config.clone()).turn("hello");
    assert_eq!(events[0], AgentEvent::Started { session_id: "codex-thread-7".into() });
    assert_eq!((count(&log, "thread/resume forgotten"), count(&log, "thread/start")), (1, 1));

    fs::write(dir.path().join("signed-out"), "").unwrap();
    let events = Talk::new(config).turn("hello");
    assert_eq!(why(&events), "Codex is not signed in: run `codex login` in Terminal.");
}

/// An agent of each kind that writes down what it was started with, and repeats its key in an error.
const WITH_TOKEN: &str = r#"
import json, os, sys
log = open("LOG", "a")
def note(what, value): log.write(what + " " + json.dumps(value) + "\n"); log.flush()
note("argv", sys.argv)
names = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "OPENCODE_API_KEY", "OPENAI_API_KEY", "CODEX_API_KEY"]
note("env", {n: os.environ[n] for n in names if n in os.environ})
key = os.environ.get("ANTHROPIC_API_KEY") or os.environ.get("OPENCODE_API_KEY") or "none"
store = "STORE"
def say(v): print(json.dumps(v), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    method = m.get("method")
    if method is None:
        say({"type": "result", "subtype": "error", "is_error": True, "result": "Bad key: " + key, "session_id": "s"})
    elif method == "initialize": say({"id": m["id"], "result": {}})
    elif method == "config/read": say({"id": m["id"], "result": {"config": {"cli_auth_credentials_store": store}}})
    elif method == "account/login/start":
        key = m["params"]["apiKey"]; note("login", m["params"]); say({"id": m["id"], "result": {"type": "apiKey"}})
    elif method == "account/read":
        account = None if key == "none" else {"type": "apiKey"}
        say({"id": m["id"], "result": {"account": account, "requiresOpenaiAuth": True}})
    elif method in ("thread/start", "session/new"):
        say({"id": m["id"], "error": {"code": 1, "message": "Bad key: " + key}})
"#;

fn with_token(kind: AgentKind, store: &str, token: Option<&str>) -> (Vec<String>, String) {
    let dir = TempDir::new("token");
    let log = dir.path().join("log");
    let body = WITH_TOKEN.replace("LOG", &log.display().to_string()).replace("STORE", store);
    let mut config = base_config(kind, write_script(dir.path(), "agent", &body), dir.path());
    config.model = None;
    config.effort = None;
    config.token = token.map(|t| kind.token(t).unwrap());
    assert!(!format!("{config:?}").contains("FAKE"), "nor when the whole setup is printed");
    let events = Talk::new(config).turn("hello");
    let failed = events.iter().find_map(|e| match e {
        AgentEvent::Failed(why) => Some(why.clone()),
        _ => None,
    });
    (lines(&log), failed.unwrap_or_default())
}

#[test]
fn a_token_reaches_the_agent_unseen() {
    for (kind, token, name) in [
        (AgentKind::Claude, "sk-ant-api03-FAKE0123456789", "ANTHROPIC_API_KEY"),
        (AgentKind::OpenCode, "zen_FAKE0123456789", "OPENCODE_API_KEY"),
    ] {
        let (log, failed) = with_token(kind, "", Some(token));
        assert!(!log[0].contains("FAKE"), "every program on the computer can read this: {}", log[0]);
        assert!(log[1].contains(name) && log[1].contains(token), "{}", log[1]);
        assert!(!failed.is_empty() && !failed.contains("FAKE"), "{failed}");
    }
}

#[test]
fn codex_gets_a_key_for_this_process_alone() {
    let key = "sk-proj-FAKE0123456789";
    let (log, failed) = with_token(AgentKind::Codex, "ephemeral", Some(key));
    assert!(log[0].contains("cli_auth_credentials_store=ephemeral") && !log[0].contains("FAKE"), "{}", log[0]);
    assert!(!log[1].contains("FAKE"), "{}", log[1]);
    assert!(log[2].starts_with("login") && log[2].contains(key));
    assert!(!failed.is_empty() && !failed.contains("FAKE"), "{failed}");

    // One that would write the key over the person's own sign-in is never told it.
    let (log, failed) = with_token(AgentKind::Codex, "file", Some(key));
    assert!(log.iter().all(|l| !l.contains("FAKE")), "{log:?}");
    assert!(failed.contains("Update Codex"), "{failed}");

    // And without one, the person's own setup is used as it is.
    let (log, failed) = with_token(AgentKind::Codex, "file", None);
    assert!(!log[0].contains("ephemeral") && failed.contains("codex login"), "{failed}");
}

#[test]
fn library_desk_passes_library_flag_and_prompt_for_every_agent_kind() {
    for (kind, fake_one) in [(AgentKind::Claude, FAKE_CLAUDE), (AgentKind::Codex, FAKE_CODEX), (AgentKind::OpenCode, FAKE_ACP)] {
        for desk in [Desk::Editor, Desk::Library] {
            let dir = TempDir::new("desk");
            let (program, log) = fake(dir.path(), fake_one);
            let mut config = base_config(kind, program, dir.path());
            config.desk = desk;
            let events = Talk::new(config).turn("hello");
            assert_eq!(events.last(), Some(&AgentEvent::Finished), "{kind:?} {desk:?} {events:?}");
            let heard = lines(&log);
            let mcp_line = heard.iter().find(|l| l.starts_with("MCP_ARGS ")).unwrap_or_else(|| panic!("{kind:?} {desk:?} {heard:?}"));
            let args: Vec<String> = serde_json::from_str(&mcp_line["MCP_ARGS ".len()..]).unwrap();
            assert_eq!(args.iter().any(|a| a == "--library"), desk == Desk::Library, "{kind:?} {desk:?} {args:?}");
            if kind == AgentKind::OpenCode {
                let want = if desk == Desk::Library { "WITH LIBRARY" } else { "WITH INSTRUCTIONS" };
                assert!(heard.iter().any(|l| l.starts_with("PROMPT ") && l.contains(want)), "{kind:?} {desk:?} {heard:?}");
            } else {
                let want = if desk == Desk::Library { "SYSTEM LIBRARY" } else { "SYSTEM EDITOR" };
                assert!(heard.iter().any(|l| l == want), "{kind:?} {desk:?} {heard:?}");
            }
        }
    }
}
