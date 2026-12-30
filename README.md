<p align="center">
  <img src="assets/icon.png" width="128" alt="T3 Video Editor icon">
</p>

<h1 align="center">T3 Video Editor</h1>

<p align="center">
  A video editor for Mac that you talk to.<br>
  Drop in your clips, say what you want, and export a reel.
</p>

<p align="center">
  <a href="https://github.com/Kamleshpaul/t3video/actions/workflows/ci.yml"><img src="https://github.com/Kamleshpaul/t3video/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="MIT licence"></a>
</p>

![Choosing footage, a style and a length](assets/screenshots/start.png)

- **Edit by asking.** Use the AI you already have: Claude Code, Codex, OpenCode, Gemini and others.
- **Copy a look you like.** Drop in reference videos, or pick one of eight ready-made styles.
- **Comment like a client.** Pause, write what's wrong, and let the AI fix every comment at once.
- **Stay in control.** There's a full timeline, and everything the AI does can be undone.
- **Export for Reels, Shorts and TikTok.**

![Comments on the timeline, ready for the AI to fix](assets/screenshots/comments.png)

## Install

You need a Mac with Apple silicon and macOS 14 or later.

1. Download the zip from [Releases](https://github.com/Kamleshpaul/t3video/releases) and open it.
2. Move T3 Video Editor to your Applications folder and open it.
3. The app isn't notarized by Apple yet, so macOS blocks it the first time. Go to System Settings,
   Privacy & Security, and press "Open Anyway".

## Build it yourself

You need Xcode's command line tools and [Rust](https://rustup.rs) 1.99 or later.

```sh
git clone https://github.com/Kamleshpaul/t3video.git
cd t3video
cargo run --release -p t3-video-editor -- bundle --out dist
open "dist/T3 Video Editor.app"
```

Open the app, not the bare binary: macOS only gives speech recognition to an app.

## Make a reel

1. Choose an AI app to edit with, or "Edit by hand". You can change this later.
2. Make a new project and drop in your videos, or a whole folder. Folders inside it named `b-roll`
   and `reference` are used for that.
3. Drop videos you like under "Edit it like these". The AI measures how fast they cut and looks at
   their captions and colours. Or pick one of the ready-made styles.
4. Choose a length and shape, and press "Edit my video". Allow speech recognition when macOS asks:
   captions and "Remove pauses" need it.
5. Watch it. Pause anywhere and press C to leave a comment. Add as many as you like, then press
   "Fix all".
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

Run `t3-video-editor help` for the rest. In the installed app it is at
`/Applications/T3 Video Editor.app/Contents/MacOS/t3-video-editor`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). It's written in Rust with
[Rune](https://github.com/anomalyco/rune) and Apple's own media frameworks, with no ffmpeg and no
web view.

## Licence

[MIT](LICENSE). Some AI app logos come from [T3 Code](https://github.com/pingdotgg/t3code); see
[third-party notices](THIRD_PARTY_NOTICES.md). This is not an official T3 product.
