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
  <a href="https://genshorts.kamleshpaul.com/guide.html">Guide: ten reels with prompts to copy</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="MIT licence"></a>
</p>

![Choosing footage and a length, and saying what you want](assets/screenshots/start.png)

- **Edit by asking.** Use the AI you already have: Claude Code, Codex, OpenCode, Antigravity,
  Gemini, Cursor, Copilot or Muse.
- **No footage needed.** Describe a story and the AI makes the pictures: cartoons, maps and graphics.
  Add your own clips whenever you like.
- **Copy a look you like.** Drop in reference videos and the AI matches their pace and look.
- **More than cuts.** It layers clips and titles and adds transitions, camera moves and effects.
- **Words behind the person.** A big title can sit behind someone's head, cut out frame by frame. Mac
  only for now: on Windows the title stays in front.
- **Graphics that move.** The AI draws cards, arrows and checklists to match your video, charts that
  grow, lines that draw themselves, lists that arrive one by one and numbers that count up, timed to
  your words. It's all made inside the app: no After Effects and nothing extra to install.
- **Layouts for talking videos.** Full face, half and half with a graphic, a small card in a corner, or
  framed. The picture glides from one to the next.
- **3D graphics.** Solid text, logos from any SVG, boxes, balls and rings, and phones and cards with
  your picture on them. They spin, drop, fly in and count up, with light and shadow.
- **A voice, if you want one.** The AI writes a voiceover and speaks it in Hindi, English and 12 more
  languages. Captions match every word, and cartoon mouths move with it. The voices are made by
  [Pokka](https://github.com/bgub/pokka) on your computer: a free 142 MB download the first time, then offline.
- **Sound included.** The AI makes music and sound effects, or finds free ones on the internet.
- **Levels done for you.** Voices come out at -14 LUFS and music gets softer while someone speaks.
- **It asks when it matters.** The AI can put questions on screen. Press an option or type your answer.
- **Comment like a client.** Press C, drag over a part of the picture or click a title, and write
  what's wrong. The AI fixes every comment at once.
- **Remember my style.** One button saves your fonts, colours, pace and corrections, and the AI uses
  them in your next video.
- **Bring back a cut.** Zoom in and press the scissors where two clips meet to see what was cut, and
  put it back with one press.
- **Stay in control.** There's a full timeline to edit by hand, and everything the AI does can be undone.
- **Several videos at once.** Each open project has a tab. The AI, an export or an import goes on in one
  while you work in another, and a dot tells you when it is done.
- **A media library.** Every clip, picture, sound and YouTube download in one place. Its own AI chat
  sorts files into folders, names them and finds what nothing uses. Nothing is deleted before you say yes.
- **Skills and tools.** Teach the AI your kind of video with a text file, or connect MCP servers.
- **Light or dark.** The window follows your computer, or you choose.
- **Save a cover.** Press the camera button under the preview, or "Save a cover" in the export
  window, to save the current frame as a full-size PNG with captions and titles included.
- **Check the video.** The export window flags timeline issues like empty holes, short slivers,
  text under phone buttons, or sound running past the picture. Press one to jump right there. The AI also
  looks for black frames and sound that is too quiet or too loud before it finishes.
- **The AI watches the whole reel.** It can view up to 32 time-stamped frames at once in contact
  sheets alongside the spoken words and silences to judge pacing.
- **Quick export for Reels, Shorts and TikTok.** A 10-second reel takes 2 seconds on a MacBook Air M1.

![A part of the picture marked with a comment, ready for the AI to fix](assets/screenshots/comments.png)

## Install

Get the zip for your computer from [Releases](https://github.com/Kamleshpaul/genshorts/releases).

**Mac** (Apple silicon, macOS 14 or later)

1. Open the zip, move Genshorts to your Applications folder and open it.
2. The app isn't notarized by Apple yet, so macOS blocks it the first time. Go to System Settings,
   Privacy & Security, and press "Open Anyway".

**Windows** (64-bit Windows 10 or 11, on a PC from 2013 or later). This version is new and less
tested than the Mac one.

1. Right-click the zip, choose "Extract All", and open Genshorts in the new folder.
2. The app isn't signed yet, so Windows may warn you. Press "More info", then "Run anyway".
3. iPhone videos are often HEVC. If one won't open, install "HEVC Video Extensions" from the
   Microsoft Store.

Preview and export use your graphics card when it can do the work. If the picture looks wrong, set the
environment variable `GENSHORTS_CPU` to `1` to do without it. Captions from speech and "Remove pauses" are
Mac only for now, and so is timing graphics to your words: on Windows, write the seconds in your prompt.

To update, download the new zip and replace the old app. Your projects, settings and saved styles stay. On
a Mac, press "Open Anyway" once more.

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
| Select several clips | Shift-click, or drag a box on empty timeline (Shift to add) |
| Bring back a cut | Zoom in, press the scissors mark on the join, press "Bring back" |
| Go to the next or last cut | ↓ or ↑ |
| Move one frame, or ten | ← or →, with Shift for ten |
| Watch full screen | F |
| Leave a comment | C |
| Undo, redo | ⌘Z, ⇧⌘Z |
| Import, export | ⌘I, ⌘E |

On Windows use Ctrl for ⌘ and Alt for ⌥. Right-click a clip for more, such as separating its audio.

To change where a person sits in the picture, select the clip and choose a layout in the clip panel: full,
one half, a corner or a framed card. There you can also set its size, choose which part of the picture is
seen, and turn on "Glide here from the last clip".

The sun or moon at the top right switches the window between light and dark, or lets it follow your
computer, and holds the toggle for new version notices (on by default, checked once a day without
sending anything personal). While you drag, trim, move a slider or edit a field, edits from the AI
wait and apply in order right after you let go.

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
6. Double-click the preview to watch it full screen. Pause anywhere and press C to leave a comment.
   Drag over the part you mean, or click a title, to point at it. Add as many as you like, then press "Fix all".
7. Drag a title in the preview to move it, or its corner to resize it.
8. If you like how it looks, press "Remember my style" to use it again in the next video.
9. Press Export.

Everything an agent does is a normal edit, so you can undo it or adjust it by hand. Each project keeps
its conversation for the next time you open it.

To move a saved style to another computer (Mac or Windows), press the export button beside it to save a
`.genshortsstyle` file with its fonts included and none of your computer's file paths. Press **Import a
style** (or drop the file onto the window) on the other computer, review any lessons it carries for the
AI, and press **Add**.

If you move or rename your video files, Genshorts asks where one of them went and looks nearby for the
rest automatically. You can also go back to an earlier version from the menu beside the project's name
(your current version is saved first so you can return to it), or choose **Copy for another computer**
to gather the project and every file it uses into one folder that opens on Mac or Windows (chats are not
included).

## Moving graphics and 3D

Ask for them in your prompt and say what they show, how they come in and when:

```text
When I talk about my savings, go half and half: me at the bottom, a bar chart at the top.
The bars grow one by one as I say the months: April $600, May $750, June $900.
```

```text
Put "10,000" in thick gold 3D letters in the middle. It counts up from 0 in 2 seconds.
```

To show your app on a 3D phone, drop in a screenshot. To use your logo in 3D, drop in its SVG file. The
[guide](https://genshorts.kamleshpaul.com/guide.html#explainer) has full prompts for an explainer, a
3D number and an app promo.

## Cartoons and maps

Ask for a story and the AI builds it in 3D: people with faces who walk, talk, wave, eat and fly, in places
made of houses, trees and cars, with flat colours and dark outlines. For example: "Make a 12 second cartoon
about a boy who finds a magic mango".

Ask for a place or a journey and it makes a moving map: real satellite pictures or a dark, light or paper
one, countries that light up, routes with a plane, ship or car, pins and labels. For example: "Zoom from the
world to India, then fly from Mumbai to Delhi". Satellite pictures come from NASA, free and without an
account; only the area shown is sent, and the credit is in the export window. Where countries disagree
about a border, a computer set to India's time gets India's own map; you can ask for the other one.

## Parts of a YouTube video

Press Import. Drop files at the top, or search YouTube (or paste a link) below and choose Video or
Sound only. The video opens in a tab of its own: mark each part with "Start here" and "End here", or
drag its edges, then import. Each part becomes its own file in the project, and its maker is credited.

| In a YouTube tab | Key |
|---|---|
| Play or pause | Space |
| A part starts here, ends here | I, O |
| Remove the chosen part | Delete |

This uses [yt-dlp](https://github.com/yt-dlp/yt-dlp), a free program that Genshorts downloads from its
makers on GitHub (about 40 MB) the first time, after you press the button. YouTube's terms generally don't
allow downloading, so use only videos you made or have permission to use.

## Skills and tools

Press the plug below the chat.

- **Skills** are short guides the AI opens when they fit your video. Two come with the app: cartoon comedy
  and product ads. To add your own, drop in a `.md` file or a folder with a `SKILL.md`. Only its text is read;
  scripts are left out.
- **Tools** are MCP servers, such as one for stock footage. Give a command or a web address, or paste the
  config from the server's page. Keys go in your Mac's Keychain or Windows' Credential Manager. A server is
  someone else's program and the AI can use all of its tools, so add only ones you trust. Servers that need you
  to sign in through a browser don't work yet.

## Sounds from the internet

Ask for a sound, such as "add a crowd cheering", and the AI searches Openverse, Wikimedia Commons and
the Internet Archive. No account is needed, and only the search words are sent. It uses sounds that
are public domain, CC0 or CC BY. For CC BY the maker must be named: the export window gives you the
line to paste into your post. Famous and film songs aren't there, so drop in your own file for those.

## Agents

Genshorts uses the agent CLIs on your computer: Claude Code, Codex, OpenCode, Antigravity, Gemini,
Cursor, Copilot and Muse Code. Agents get the app's editing tools for the open project.

Don't have one? Press **Install** beside it, on the first screen or in the model picker. It comes
straight from its maker, and nothing is downloaded before you press. Then press **Log in**, or
**Add a token** to use an API key (not for Antigravity). Tokens are kept in your Mac's Keychain or
Windows' Credential Manager. If you are also signed in, the app shows which of the two it uses, and
you can switch. Gemini CLI needs Node.js.

The button under the message box shows the model, version and effort your next message will use.
Press it to change them.

## Command line

```sh
genshorts new reel.genshorts talk.mp4 broll.mp4 music.m4a
genshorts prompt reel.genshorts "make a 20 second reel with captions" --agent claude --model sonnet --effort low
genshorts frame reel.genshorts --at 3 -o still.png
genshorts export reel.genshorts -o reel.mp4 --size 1080
```

`new`, `frame` and `export` never replace a file that is already there unless you add `--overwrite`.
Run `genshorts help` for the rest. In the installed app it is at
`/Applications/Genshorts.app/Contents/MacOS/genshorts`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). It's written in Rust with
[Rune](https://github.com/anomalyco/rune) and each system's own media frameworks, with no ffmpeg and
no web view.

## Licence

[MIT](LICENSE). See also the [third-party notices](THIRD_PARTY_NOTICES.md).
