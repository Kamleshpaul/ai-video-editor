//! `rushes mcp --socket <path>`: a Model Context Protocol stdio server that forwards tool calls.
use std::path::Path;

/// *Blocking* until stdin closes.
pub fn run_stdio(socket: &Path) -> std::io::Result<()> {
    let _ = socket;
    todo!("agent-bridge agent")
}
