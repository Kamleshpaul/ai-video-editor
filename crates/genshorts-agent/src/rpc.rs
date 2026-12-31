//! JSON-RPC over a program's stdin and stdout, one message a line: how ACP agents and Codex talk.
use crate::proc::ManagedProcess;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub(crate) fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub(crate) fn unknown_method(method: &str) -> Self {
        Self::new(-32601, format!("Unsupported client method: {method}"))
    }

    /// The message alone is often no more than "Internal error"; what went wrong is beside it.
    fn from_wire(error: &Value) -> Self {
        let mut message = error["message"].as_str().unwrap_or("unknown error").to_string();
        let data = &error["data"];
        let detail = data.as_str().or_else(|| ["details", "message", "error"].iter().find_map(|k| data[k].as_str()));
        if let Some(detail) = detail.map(str::trim).filter(|d| !d.is_empty() && !message.contains(d)) {
            let says_nothing = message.eq_ignore_ascii_case("internal error");
            message = if says_nothing { detail.to_string() } else { format!("{message}: {detail}") };
        }
        Self::new(error["code"].as_i64().unwrap_or(0), message)
    }
}

pub(crate) type Reply = Result<Value, RpcError>;
type Pending = Arc<Mutex<HashMap<u64, Sender<Reply>>>>;

/// Hears what the program sends by itself: a notice, or when the last argument is true a request,
/// to which the answer is sent back. Called on the reading thread.
pub(crate) type Listener = Box<dyn Fn(&str, &Value, bool) -> Reply + Send>;

pub(crate) struct Rpc {
    pub(crate) process: Arc<Mutex<ManagedProcess>>,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: AtomicU64,
    pending: Pending,
}

impl Rpc {
    pub(crate) fn spawn(cmd: &mut Command, listener: Listener) -> std::io::Result<Self> {
        let mut managed = ManagedProcess::spawn(cmd)?;
        let no_pipe = || std::io::Error::other("its input or output is not available");
        let stdin = Arc::new(Mutex::new(managed.child_mut().stdin.take().ok_or_else(no_pipe)?));
        let stdout = managed.child_mut().stdout.take().ok_or_else(no_pipe)?;
        let process = Arc::new(Mutex::new(managed));
        let pending: Pending = Arc::default();
        let reader = Reader { stdin: Arc::clone(&stdin), pending: Arc::clone(&pending), listener };
        // Ends by itself with the program's output.
        std::thread::Builder::new().name("genshorts-agent-reader".into()).spawn(move || reader.run(stdout))?;
        Ok(Self { process, stdin, next_id: AtomicU64::new(1), pending })
    }

    /// Sends a request; its answer comes through the receiver, which closes if the program ends first.
    pub(crate) fn start(&self, method: &str, params: Value) -> Result<Receiver<Reply>, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        locked(&self.pending).insert(id, tx);
        let sent = write_line(&self.stdin, &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        if let Err(e) = sent {
            locked(&self.pending).remove(&id);
            return Err(RpcError::new(0, format!("couldn't send {method}: {e}")));
        }
        Ok(rx)
    }

    pub(crate) fn request(&self, method: &str, params: Value, patience: Duration) -> Reply {
        match self.start(method, params)?.recv_timeout(patience) {
            Ok(reply) => reply,
            Err(RecvTimeoutError::Timeout) => Err(RpcError::new(0, format!("{method} got no answer"))),
            Err(RecvTimeoutError::Disconnected) => Err(RpcError::new(0, self.last_words())),
        }
    }

    pub(crate) fn notifier(&self) -> Notifier {
        Notifier(Arc::clone(&self.stdin))
    }

    pub(crate) fn is_alive(&self) -> bool {
        matches!(locked(&self.process).try_wait(), Ok(None))
    }

    pub(crate) fn stderr_tail(&self) -> String {
        locked(&self.process).stderr_tail()
    }

    /// Why it ended, as far as it said.
    pub(crate) fn last_words(&self) -> String {
        let status = locked(&self.process).wait();
        status.map_or_else(|| "closed the connection".into(), |s| format!("ended unexpectedly ({s})"))
    }
}

impl Drop for Rpc {
    fn drop(&mut self) {
        locked(&self.process).terminate_and_wait(Duration::from_millis(250));
    }
}

/// Tells the program something that needs no answer.
#[derive(Clone)]
pub(crate) struct Notifier(Arc<Mutex<ChildStdin>>);

impl Notifier {
    pub(crate) fn notify(&self, method: &str, params: Value) {
        let _ = write_line(&self.0, &json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// A request whose answer nobody waits for. Its id is text, so it can't be taken for another's.
    pub(crate) fn request(&self, id: &str, method: &str, params: Value) {
        let _ = write_line(&self.0, &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }
}

struct Reader {
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    listener: Listener,
}

impl Reader {
    fn run(self, stdout: ChildStdout) {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(n) if n > 0 => {}
                _ => break,
            }
            if let Ok(message) = serde_json::from_slice::<Value>(&line) {
                self.hear(&message);
            }
        }
        // Whoever still waits for an answer learns that none is coming.
        locked(&self.pending).clear();
    }

    fn hear(&self, message: &Value) {
        let id = message.get("id").filter(|id| !id.is_null());
        if let Some(method) = message["method"].as_str() {
            let nothing = json!({});
            let reply = (self.listener)(method, message.get("params").unwrap_or(&nothing), id.is_some());
            let Some(id) = id else { return };
            let answer = match reply {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } }),
            };
            let _ = write_line(&self.stdin, &answer);
            return;
        }
        let waiting = id.and_then(Value::as_u64).and_then(|id| locked(&self.pending).remove(&id));
        if let Some(waiting) = waiting {
            let error = message.get("error").filter(|e| !e.is_null());
            let _ = waiting.send(match error {
                Some(error) => Err(RpcError::from_wire(error)),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            });
        }
    }
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn write_line(stdin: &Mutex<ChildStdin>, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let mut stdin = locked(stdin);
    stdin.write_all(&line)?;
    stdin.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_says_what_went_wrong() {
        let said = |error: Value| RpcError::from_wire(&error).message;
        assert_eq!(said(json!({ "code": -32603, "message": "Internal error", "data": { "details": "quota exceeded" } })), "quota exceeded");
        assert_eq!(said(json!({ "code": 1, "message": "Can't load", "data": { "message": "no such file" } })), "Can't load: no such file");
        assert_eq!(said(json!({ "code": 1, "message": "No such model", "data": "No such model" })), "No such model");
        assert_eq!(said(json!({})), "unknown error");
    }
}
