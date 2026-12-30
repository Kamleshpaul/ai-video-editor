# Contributing

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

## Set up

You need a Mac with macOS 14 or later, Xcode's command line tools (`xcode-select --install`) and
[Rust](https://rustup.rs) 1.99 or later. On Windows, install Rust and Visual Studio's C++ build tools,
then use `cargo run -p ai-video-editor`.

```sh
git clone https://github.com/Kamleshpaul/ai-video-editor.git
cd ai-video-editor
cargo run --release -p ai-video-editor -- bundle --out dist
open "dist/AI Video Editor.app"
```

The first build takes a while.

## Where things are

| Folder | What it does |
| --- | --- |
| `crates/ai-video-core` | Projects, edits, undo, captions and styles |
| `crates/ai-video-media` | Reading, previewing and exporting video, and speech recognition |
| `crates/ai-video-agent` | Finding AI apps and talking to them |
| `app` | The window and the command line |

[AGENTS.md](AGENTS.md) has the rules for the code. The main ones:

- Every change to a project is an `EditCommand`, so undo and the AI both work with it.
- Nothing slow runs on the UI thread.
- No ffmpeg in the app.

## Before you open a pull request

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Add a test for what you changed. For a change people can see, add a screenshot. For something big,
open an issue first so we can agree on it.

By contributing you agree that your work is released under the [MIT licence](LICENSE).

## Making a release

For maintainers. On GitHub, open Releases, choose "Draft a new release", create a tag such as
`v0.2.0` and publish. The Release workflow builds the app with that version and attaches it.
