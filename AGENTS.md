# Genshorts

A prompt-driven short-form video editor for macOS and Windows. Pure Rust: Rune for UI, `objc2` for
Apple's media frameworks, `windows` and `wgpu` on Windows. No ffmpeg, no C/C++/Swift, no web view, no async runtime (threads and channels).

- `crates/genshorts-core`: project model, edit commands, undo, captions, style packs. Pure, no unsafe.
  `layout.rs` is where a person sits in the frame; `my_style.rs` is a saved style; `check.rs` runs pure timeline checks.
- `crates/genshorts-media`: probing, thumbnails, waveforms, speech, compositor, preview, export.
  `src/render` is the Mac's engine and `src/pc` the Windows one: a change to how a frame looks goes in both.
  In `src/pc`, `gpu.rs`/`gpu.wgsl` draw on the graphics card and `cpu.rs` without one; only `win.rs` needs Windows.
  `drawn.rs` and `moving.rs` are SVG graphics, still and moving; `solid` is 3D (`person.rs` is cartoon people and props);
  `map.rs` is moving maps, its countries and cities in `data/`; `voice.rs` is speech (Pokka) and mouths that follow it; `photos.rs` reads photos.
  `cut.rs` cuts sound and mends the length of YouTube's files;
  `check.rs` checks black frames, loudness and sound that would be squashed; `watch.rs` builds 4×2 time-stamped contact sheets and speech/silence summaries.
- `crates/genshorts-agent`: finds agent CLIs, runs conversations, MCP tool bridge; `helper.rs` runs any other program.
  `install.rs` installs them from their makers, `sign_in.rs` logs in, `secret.rs` is a token and how each agent is given it.
- `app`: the Rune window and the `genshorts` CLI (`mcp`, `export`, `frame`, `probe`, `transcribe`, `prompt`).
  `projects.rs` opens and closes projects; `desks.rs` keeps several open at once: a new `AppState` field that belongs to one
  project goes in its `desk!` list (`views/tabs.rs`, `desks_tests.rs`);
  `library.rs` is the media library and its AI's tools (`views/library.rs`); folders there are labels, files never move;
  `skills.rs` is written know-how the AI can open (built-in ones in `skills/`) and `servers.rs` runs MCP servers (`views/extras.rs`);
  `ai.rs` holds the chosen model and effort: each project has its own (`AppState::ai`), `settings` only what a new one starts with;
  `brief.rs` is the start screen; `sounds.rs` finds free sounds online; `maps.rs` gets satellite pictures;
  `voices.rs` fetches the voices (its files and sums are in `voices.txt`) and speaks for the AI;
  `youtube.rs` finds, fetches and cuts YouTube videos (`views/import.rs`, `views/cutter.rs`); the AI can't use it; `comments.rs` is notes for the AI to fix;
  `connect.rs` installs an AI, logs in and keeps which account it uses (`views/connect.rs`); `secrets.rs` is the system's store for tokens:
  a token is never in settings, logs, errors or arguments;
  `handover.rs` tells an AI of a chat it wasn't part of; `questions.rs` is what the AI asks; `my_style.rs` is "Remember my style"; `theme.rs` is light and dark;
  `files.rs` finds moved files, keeps earlier versions, and copies a project for another computer (`views/files.rs`, `files_tests.rs`);
  `cover.rs` saves the playhead frame as a full-size PNG cover; `check_tools.rs` handles `check_video` and `watch_video` (`cover_check_tests.rs`);
  `updates.rs` checks GitHub once a day in release builds for new versions;
  `features_tests.rs` covers bringing back cuts, update notices, box selection and deferred AI edits;
  `hand.rs` is editing by hand on the timeline (zoom, transitions, copies); `filmstrip.rs` its pictures;
  `glyphs.rs` is the small picture beside every choice: a new move, transition or effect needs one;
  `os.rs` holds everything that differs between macOS and Windows;
  `scenes.rs` fills the window for a picture: `--scene editing --snap out.png`, debug builds only (a release
  build ignores it and opens a window).

Rules
- Every change to a project is an `EditCommand` through `History`. UI and agents share it.
- Nothing slow on the UI thread: no file I/O, no decoding, no process spawning.
- The public signatures in each crate's stubs are a contract other crates compile against. Add to
  them freely; don't rename or remove without need.
- Rune is pinned; its source is in `~/.cargo/git/checkouts/rune-*`. Read it instead of guessing APIs.
- unsafe only in genshorts-media and `app/src/surface.rs`, each block with a `// SAFETY:` reason.
- No `unwrap`/`expect` on anything a file, an agent or the user controls.
- Tests never write to the person's own folders: `os.rs` gives them temporary ones.
- Tests assert behaviour. Finish with `cargo test -p <crate>` and `cargo clippy -p <crate>` clean, and
  `cargo check -p genshorts --target x86_64-pc-windows-msvc`. The media tests compare the two engines.
- This is an 8 GB Mac and the target dir is shared: build one package at a time (`-p`), never
  `cargo clean`, no `--release` except for a final measurement, and wait for the cargo lock.
- ffmpeg/ffprobe may be used by hand to make or check test files, never by the product.
