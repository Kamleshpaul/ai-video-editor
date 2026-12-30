//! The tools agents get. The app implements them in its `ToolHost`; this file is the contract.
//!
//! | tool | arguments | reply |
//! |---|---|---|
//! | `get_project` | – | compact summary: canvas, assets, tracks/clips (frames AND seconds), style, references, selection, playhead |
//! | `get_transcript` | `asset?` | words with indices and source seconds, or with no asset the words on the timeline |
//! | `edit_timeline` | `label`, `edits: EditCommand[]` | per-edit outcomes; all or nothing; one undo step |
//! | `set_style` | `patch` | merge-patches the StylePack (fonts, captions, titles, grade, accent) |
//! | `list_styles` | – | built-in packs |
//! | `apply_style` | `name` | applies a built-in pack |
//! | `list_fonts` | `query?` | families with weights |
//! | `view_frame` | `at_seconds[]` (max 6) | composited frames as images: how the agent checks its work |
//! | `view_asset` | `asset`, `at_seconds[]` (max 6) | source frames as images |
//! | `view_reference` | `reference` | the user's style reference as images plus their note |
//! | `transcribe` | `asset` | runs speech recognition, then replies like `get_transcript` |
//! | `undo` | – | undoes the last step |
use serde_json::Value;

/// MCP `tools/list` entries: `[{name, description, inputSchema}]`. `edit_timeline`'s description
/// documents every `EditCommand` with a one-line example of each.
pub fn definitions() -> Vec<Value> {
    todo!("agent-bridge agent")
}
