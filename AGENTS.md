# AI Video Editor

A prompt-driven short-form video editor for macOS. Pure Rust: Rune for UI, `objc2` for Apple's
media frameworks. No ffmpeg, no C/C++/Swift, no web view, no async runtime (threads and channels).

- `crates/ai-video-core`: project model, edit commands, undo, captions, style packs. Pure, no unsafe.
- `crates/ai-video-media`: probing, thumbnails, waveforms, speech, compositor, preview, export.
- `crates/ai-video-agent`: finds agent CLIs, runs conversations, MCP tool bridge.
- `app`: the Rune window and the `ai-video-editor` CLI (`mcp`, `export`, `frame`, `probe`, `transcribe`, `prompt`).
  `projects.rs` switches between projects; `ai.rs` holds the chosen model and effort;
  `brief.rs` is the start screen; `sounds.rs` finds free sounds online; `comments.rs` is notes for the AI to fix.

Rules
- Every change to a project is an `EditCommand` through `History`. UI and agents share it.
- Nothing slow on the UI thread: no file I/O, no decoding, no process spawning.
- The public signatures in each crate's stubs are a contract other crates compile against. Add to
  them freely; don't rename or remove without need.
- Rune is pinned; its source is in `~/.cargo/git/checkouts/rune-*`. Read it instead of guessing APIs.
- unsafe only in ai-video-media, each block with a `// SAFETY:` reason.
- No `unwrap`/`expect` on anything a file, an agent or the user controls.
- Tests assert behaviour. Finish with `cargo test -p <crate>` and `cargo clippy -p <crate>` clean.
- This is an 8 GB Mac and the target dir is shared: build one package at a time (`-p`), never
  `cargo clean`, no `--release` except for a final measurement, and wait for the cargo lock.
- ffmpeg/ffprobe may be used by hand to make or check test files, never by the product.
