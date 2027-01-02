---
name: Cartoon comedy reel
description: Build a snappy 15–30 second 3D cartoon comedy skit with recurring characters, voice-synced mouths, varied camera angles, punchy sound effects, and clean captions.
---

# Cartoon comedy reel

Plan the joke as 4–7 short beats before calling any tool. Every beat lasts 2–4 seconds and ends on a visual or verbal reaction.

## 1. Script & voices first
- Write 3–6 crisp spoken lines (one twist, one punchline). Keep each line under 10 words so it lands cleanly on a phone.
- Call `make_voice` for **every line before building scenes**, using one fixed voice per character (for example `en-us-m` and `en-us-f`, or `hi-m` and `hi` with Devanagari `text` and Latin `captions` for Hinglish).
- Note each returned asset id, length, and sentence timing. Time every shot and mouth movement to those exact numbers.

## 2. Character sheet
- Decide each character's exact `person` JSON once and reuse it unchanged in every scene: `build`, `skin`, `hair`, `hair_color`, `top`, `bottom`, `shoes`, `glasses`, `hat`.
- Pick two or three high-contrast outfit colours so characters stand out clearly against the sky and ground.

## 3. Build short cartoon scenes with `make_3d`
- Use `"style": "cartoon"`, the canvas size (`[1080, 1920]` for 9:16), a bright `"sky"` gradient and a flat `"ground"`. Place every character's feet and every prop at the same `y` (such as `-4.2`).
- Alternate camera distance every cut: wide establishing shot, close-up on the speaker (`"zoom": 1.9–2.2`), reaction close-up on the listener (`surprised`, `angry`, `scared`, or `sad`), then a wide punchline beat.
- Give the talking character `{"do": "talk", "start": s, "voice": "a_id", "voice_from": offset, "seconds": len}` so the mouth follows the real audio. Keep silent characters listening (`look_left`/`look_right`, `shrug`, `nod`, `think`).
- Add gentle camera drift (`"loop": "sway 6"` or a small `"moves"` pan) so no shot feels frozen.

## 4. Assembly & comedy timing
- Put each scene clip back-to-back on `v1` with `fit: "fill"`. Use clean cuts between shots inside one location, and a quick `whip` or `zoom` only for a time jump or punchline reveal.
- Place voice lines on an audio track matching each `voice` start offset. Leave a crisp 0.1–0.25 s beat before the punchline.
- Add light punctuation sounds with `make_sound` (`kind: "effect"`): `pop` for an expression change, `whoosh` on a fast reaction cut, `boom` or `drum_roll` right on the punchline, and quiet `playful` music underneath.
- Turn captions on, keep them inside the vertical safe area (`y` ~ 0.72–0.76, `max_width` <= 0.84), and pick a bold readable font from `list_fonts`.

## 5. Sound & visual check
- Call `level_sound` once voice, effects, and music are placed.
- Call `watch_video` to verify pacing and character continuity, then `view_frame` on the setup, twist, and final reaction.
- Run `check_video` and fix any `must_fix` issues before finishing.
