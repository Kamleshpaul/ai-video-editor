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

1. Choose an AI app to edit with, or "Edit by hand". You can change this later.
2. Make a new project and drop in your clips. Each project keeps its own file and conversation.
3. Allow speech recognition when macOS asks. Captions and "Remove pauses" need it.
4. Type what you want: "Cut this to 20 seconds, start with the best line, add
   bold yellow captions and fade the music out."
5. Attach an image to show the style you want, or name a font.
6. Press Export.

Everything an agent does is a normal edit, so you can undo it or adjust it by hand.

## Agents

T3 Video Editor uses the agent CLIs already installed and signed in on your Mac: Claude Code, Codex,
OpenCode, Antigravity, Gemini, Cursor and Copilot. Agents get the app's editing tools for the open
project.

The button under the message box shows the model, version and effort your next message will use.
Press it to change them.

## Command line

```sh
t3-video-editor new reel.t3video talk.mp4 broll.mp4 music.m4a
t3-video-editor prompt reel.t3video "make a 20 second reel with captions" --agent claude --model sonnet --effort low
t3-video-editor frame reel.t3video --at 3 -o still.png
t3-video-editor export reel.t3video -o reel.mp4 --size 1080
```

Run `t3-video-editor help` for the rest. Rules for working on the code are in [AGENTS.md](AGENTS.md).

Some AI app logos come from [T3 Code](https://github.com/pingdotgg/t3code) (MIT). This is not an
official T3 product.
