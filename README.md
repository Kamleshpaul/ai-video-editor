<p align="center">
  <img src="assets/icon.png" width="128" alt="Genshorts icon">
</p>

<h1 align="center">Genshorts</h1>

<p align="center">
  A video editor for Mac and Windows that you talk to.<br>
  Drop in your clips, say what you want, and export a reel.
</p>

<p align="center">
  <a href="https://genshorts.kamleshpaul.com/">Website</a> ·
  <a href="https://genshorts.kamleshpaul.com/guide.html">Guide: six reel styles with prompts to copy</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="MIT licence"></a>
</p>

![Choosing footage and a length, and saying what you want](assets/screenshots/start.png)

- **Edit by asking.** Use the AI you already have: Claude Code, Codex, OpenCode, Gemini and others.
- **Copy a look you like.** Drop in reference videos and the AI matches their pace and look.
- **More than cuts.** It layers clips and titles and adds transitions, camera moves and effects.
- **Words behind the person.** A big title can sit behind someone's head, cut out frame by frame. Mac
  only for now: on Windows the title stays in front.
- **Its own graphics.** The AI draws cards, stars, arrows and checklists to match your video.
- **Sound included.** The AI makes music and sound effects, or finds free ones on the internet.
- **Levels done for you.** Voices come out at -14 LUFS and music gets softer while someone speaks.
- **It asks when it matters.** The AI can put questions on screen. Press an option or type your answer.
- **Comment like a client.** Pause, write what's wrong, and let the AI fix every comment at once.
- **Stay in control.** There's a full timeline to edit by hand, and everything the AI does can be undone.
- **Export for Reels, Shorts and TikTok.**

![Comments on the timeline, ready for the AI to fix](assets/screenshots/comments.png)

## Install

Get the zip for your computer from [Releases](https://github.com/Kamleshpaul/genshorts/releases).

**Mac** (Apple silicon, macOS 14 or later)

1. Open the zip, move Genshorts to your Applications folder and open it.
2. The app isn't notarized by Apple yet, so macOS blocks it the first time. Go to System Settings,
   Privacy & Security, and press "Open Anyway".

**Windows** (64-bit Windows 10 or 11). This version is new and less tested than the Mac one.

1. Right-click the zip, choose "Extract All", and open Genshorts in the new folder.
2. The app isn't signed yet, so Windows may warn you. Press "More info", then "Run anyway".
3. iPhone videos are often HEVC. If one won't open, install "HEVC Video Extensions" from the
   Microsoft Store.

Preview and export use your graphics card when it can do the work. If the picture looks wrong, set the
environment variable `GENSHORTS_CPU` to `1` to do without it. Captions from speech and "Remove pauses" are
Mac only for now.

## Editing by hand

Drag transitions and effects from the strip above the timeline onto your clips, or press the mark
where two clips meet to change what happens there.

| To | Do this |
| --- | --- |
| Zoom the timeline | Pinch, or hold ⌘ or ⌥ and scroll. Over the ruler, just scroll |
| See everything | ⌘0 |
| Play or pause | Space |
| Split at the playhead | B |
| Cut away what's before or after the playhead | Q or W |
| Copy, paste, duplicate | ⌘C, ⌘V, ⌘D |
| Select several clips | Shift-click |
| Go to the next or last cut | ↓ or ↑ |

On Windows use Ctrl for ⌘ and Alt for ⌥. Right-click a clip for more, such as separating its audio.

## Build it yourself

You need [Rust](https://rustup.rs) 1.99 or later, and Xcode's command line tools on a Mac or Visual
Studio's C++ build tools on Windows.

```sh
git clone https://github.com/Kamleshpaul/genshorts.git
cd genshorts
cargo run --release -p genshorts -- bundle --out dist
open "dist/Genshorts.app"
```

Open the app, not the bare binary: macOS only gives speech recognition to an app. On Windows, run
`cargo run --release -p genshorts`.

## Make a reel

1. Choose an AI app to edit with, or "Edit by hand". You can change this later.
2. Make a new project and drop in your videos, or a whole folder. Folders inside it named `b-roll`
   and `reference` are used for that.
3. Drop videos you like under "Edit it like these". The AI measures how fast they cut and looks at
   their captions and colours. Or just describe what you want, in any language.
4. Choose a length and shape, and press "Edit my video". On a Mac, allow speech recognition when
   it asks: captions and "Remove pauses" need it.
5. If the AI asks something, press an option, type your own answer, or press "You decide".
6. Double-click the preview to watch it full screen. Pause anywhere and press C to leave a comment. Add as many as you like, then press
   "Fix all".
7. Drag a title in the preview to move it, or its corner to resize it.
8. Press Export.

Everything an agent does is a normal edit, so you can undo it or adjust it by hand. Each project keeps
its conversation for the next time you open it.

## Sounds from the internet

Ask for a sound, such as "add a crowd cheering", and the AI searches Openverse, Wikimedia Commons and
the Internet Archive. No account is needed, and only the search words are sent. It uses sounds that
are public domain, CC0 or CC BY. For CC BY the maker must be named: the export window gives you the
line to paste into your post. Famous and film songs aren't there, so drop in your own file for those.

## Agents

Genshorts uses the agent CLIs already installed and signed in on your computer: Claude Code, Codex,
OpenCode, Antigravity, Gemini, Cursor and Copilot. Agents get the app's editing tools for the open
project.

The button under the message box shows the model, version and effort your next message will use.
Press it to change them.

## Command line

```sh
genshorts new reel.genshorts talk.mp4 broll.mp4 music.m4a
genshorts prompt reel.genshorts "make a 20 second reel with captions" --agent claude --model sonnet --effort low
genshorts frame reel.genshorts --at 3 -o still.png
genshorts export reel.genshorts -o reel.mp4 --size 1080
```

Run `genshorts help` for the rest. In the installed app it is at
`/Applications/Genshorts.app/Contents/MacOS/genshorts`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). It's written in Rust with
[Rune](https://github.com/anomalyco/rune) and each system's own media frameworks, with no ffmpeg and
no web view.

## Licence

[MIT](LICENSE). Some AI app logos come from [T3 Code](https://github.com/pingdotgg/t3code); see
[third-party notices](THIRD_PARTY_NOTICES.md).
