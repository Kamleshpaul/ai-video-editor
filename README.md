# T3 Video Editor

A video editor for macOS that you talk to. Drop in your clips, say what you want, and export a
reel. Written in Rust with [Rune](https://github.com/anomalyco/rune) and Apple's own media
frameworks. No ffmpeg, no web view.

## Run it

```sh
cargo run --release -p t3-video-editor -- bundle --out dist
open "dist/T3 Video Editor.app"
```

Open the app, not the bare binary: macOS only gives speech recognition to an app.

## Make a reel

1. Drop your clips into the window.
2. Allow speech recognition when macOS asks. Captions and "Remove pauses" need it.
3. Pick an agent, then type what you want: "Cut this to 20 seconds, start with the best line, add
   bold yellow captions and fade the music out."
4. Attach an image to show the style you want, or name a font.
5. Press Export.

Everything an agent does is a normal edit, so you can undo it or adjust it by hand.

## Agents

T3 Video Editor uses the agent CLIs already installed and signed in on your Mac: Claude Code, Codex,
OpenCode, Antigravity, Gemini, Cursor and Copilot. Agents get the app's editing tools for the open
project.

## Command line

```sh
t3-video-editor new reel.t3video talk.mp4 broll.mp4 music.m4a
t3-video-editor prompt reel.t3video "make a 20 second reel with captions" --agent claude
t3-video-editor frame reel.t3video --at 3 -o still.png
t3-video-editor export reel.t3video -o reel.mp4 --size 1080
```

Run `t3-video-editor help` for the rest. Rules for working on the code are in [AGENTS.md](AGENTS.md).
