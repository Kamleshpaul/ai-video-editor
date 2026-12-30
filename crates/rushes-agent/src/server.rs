//! The app's end of the tool bridge: a Unix socket that MCP proxies connect to.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub enum ToolContent {
    Text(String),
    /// PNG or JPEG bytes.
    Image { mime: &'static str, data: Vec<u8> },
}

pub struct ToolReply {
    pub content: Vec<ToolContent>,
    pub is_error: bool,
}

impl ToolReply {
    pub fn text(s: impl Into<String>) -> Self {
        Self { content: vec![ToolContent::Text(s.into())], is_error: false }
    }
    pub fn error(s: impl Into<String>) -> Self {
        Self { content: vec![ToolContent::Text(s.into())], is_error: true }
    }
}

/// Runs a tool. Called on a server thread; may block (the app hands edits to its UI thread and
/// waits). Names and argument schemas are in [`crate::tools`].
pub trait ToolHost: Send + Sync + 'static {
    fn call(&self, name: &str, arguments: Value) -> ToolReply;
}

/// Listens until dropped. The socket is in a fresh 0700 directory and removed on drop.
pub struct ToolServer {
    path: PathBuf,
}

impl ToolServer {
    pub fn start(host: Arc<dyn ToolHost>) -> std::io::Result<Self> {
        let _ = host;
        todo!("agent-bridge agent")
    }
    pub fn socket(&self) -> &Path {
        &self.path
    }
}
