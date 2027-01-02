//! Talks to an agent that is installed and signed in: a tool call, a stopped turn, the message after
//! it, and the same conversation in a new session. Costs four short messages.
//!
//!   cargo run -p genshorts-agent --example live -- claude [model] [effort]
//!
//! Called as `<exe> mcp --socket <path>`, which is how the agent starts it, it is the tool bridge.
use genshorts_agent::{AgentEvent, AgentInfo, AgentKind, Desk, Session, SessionConfig, ToolHost, ToolReply, ToolServer, detect, mcp};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct MockHost {
    calls: Mutex<Vec<String>>,
}

impl ToolHost for MockHost {
    fn call(&self, name: &str, arguments: Value) -> ToolReply {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{name}({arguments})"));
        match name {
            "get_project" => ToolReply::text(
                json!({
                    "name": "Morning Espresso",
                    "canvas": { "width": 1080, "height": 1920, "fps": 30 },
                    "assets": [
                        { "id": "a1", "name": "espresso.mp4", "kind": "video", "duration": 14.2 }
                    ],
                    "tracks": [
                        {
                            "id": "v1",
                            "kind": "video",
                            "clips": [
                                { "id": "c1", "asset": "a1", "start": 0, "duration": 426, "start_s": 0.0, "end_s": 14.2 }
                            ]
                        }
                    ],
                    "style": { "name": "Clean", "caption": { "font": "Helvetica Neue", "y": 0.72 } },
                    "references": []
                })
                .to_string(),
            ),
            "list_styles" => ToolReply::text(json!(["Clean", "Bold", "Minimal"]).to_string()),
            _ => ToolReply::text(format!("ok from mock host for {name}")),
        }
    }
}

/// One session and what it says.
struct Talk {
    session: Session,
    events: Receiver<AgentEvent>,
}

impl Talk {
    fn start(info: &AgentInfo, args: &[String], cwd: &Path, socket: &Path, resume: Option<String>) -> Self {
        let model = args.get(2).cloned().or_else(|| match info.kind {
            AgentKind::Claude => Some("haiku".to_string()),
            _ => info.models.first().map(|m| m.id.clone()),
        });
        let (tx, events) = channel();
        let tx = Mutex::new(tx);
        let config = SessionConfig {
            kind: info.kind,
            program: info.path.clone().expect("not installed"),
            version: info.version.clone(),
            model,
            effort: args.get(3).cloned(),
            cwd: cwd.to_path_buf(),
            mcp_exe: std::env::current_exe().expect("current_exe"),
            socket: socket.to_path_buf(),
            desk: Desk::Editor,
            resume,
            token: None,
        };
        let session = Session::new(config, Arc::new(move |event| drop(tx.lock().unwrap().send(event))));
        Self { session, events }
    }

    /// The reply and the conversation's id. With `stop`, the turn is stopped once it has begun to answer.
    fn say(&self, message: &str, stop: bool) -> (String, Option<String>) {
        let began = Instant::now();
        let (mut said, mut id, mut stopped) = (String::new(), None, None::<Instant>);
        self.session.send(message).expect("send");
        loop {
            match self.events.recv_timeout(Duration::from_secs(90)).expect("no answer in 90 s") {
                AgentEvent::Started { session_id } => id = Some(session_id),
                AgentEvent::Text(text) => {
                    said.push_str(&text);
                    if stop && stopped.is_none() {
                        stopped = Some(Instant::now());
                        self.session.stop();
                    }
                }
                AgentEvent::Finished => break,
                AgentEvent::Failed(why) => panic!("failed: {why}"),
                AgentEvent::Thinking(_) | AgentEvent::ToolStarted { .. } | AgentEvent::ToolFinished { .. } => {}
            }
        }
        let short: String = said.chars().take(120).collect();
        println!("[{:.1} s] {message}\n        {}", began.elapsed().as_secs_f64(), short.replace('\n', " "));
        if let Some(at) = stopped {
            println!("        stopped {:.2} s after it was asked to", at.elapsed().as_secs_f64());
        }
        (said, id)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("mcp") {
        let socket = args.iter().skip_while(|a| *a != "--socket").nth(1).expect("missing --socket");
        let desk = if args.iter().any(|a| a == "--library") { Desk::Library } else { Desk::Editor };
        return mcp::run_stdio(Path::new(socket), desk).expect("mcp");
    }

    let began = Instant::now();
    let agents = detect();
    println!("Found in {:.1} s:", began.elapsed().as_secs_f64());
    for a in &agents {
        println!("  {:14} {:10} {} models", format!("{:?}", a.kind), a.version.as_deref().unwrap_or("-"), a.models.len());
    }
    let wanted = args.get(1).map_or("claude", String::as_str);
    let info = agents.iter().find(|a| format!("{:?}", a.kind).eq_ignore_ascii_case(wanted)).expect("no such agent");

    let host = Arc::new(MockHost { calls: Mutex::new(Vec::new()) });
    let server = ToolServer::start(host.clone()).expect("start ToolServer");
    let cwd = std::env::temp_dir().join(format!("genshorts-live-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create the folder");

    let talk = Talk::start(info, &args, &cwd, server.socket(), None);
    let (_, id) = talk.say("Call get_project and reply in one short sentence with the project's name and its length in seconds.", false);
    let calls = std::mem::take(&mut *host.calls.lock().unwrap());
    assert!(calls.iter().any(|c| c.starts_with("get_project(")), "it called {calls:?}");
    talk.say("Write the numbers from 1 to 300 in words, one on each line. No tools.", true);
    let (name, _) = talk.say("What is the project called? Only its name, no tools.", false);
    assert!(name.contains("Espresso"), "the agent forgot what came before the stop");
    drop(talk);
    let again = Talk::start(info, &args, &cwd, server.socket(), id);
    let (length, _) = again.say("And how long is it, in seconds? Only the number, no tools.", false);
    assert!(length.contains("14"), "the agent forgot the earlier session");
    drop(again);
    let _ = std::fs::remove_dir_all(&cwd);
    println!("All of it works.");
}
