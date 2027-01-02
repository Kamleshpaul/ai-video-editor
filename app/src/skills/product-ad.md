---
name: Product ad
description: Turn product photos or clips into a crisp 15–30 second vertical ad with a bold hook, animated benefit callouts, a 3D product/price reveal, upbeat music, and a clear call to action.
---

# Product ad

Keep the pace fast (a visual change every 1.5–3 seconds) and focus every frame on one clear idea: **hook → problem/proof → key benefit → offer/CTA**.

## 1. Inspect & choose the look
- Call `get_project` and `view_asset` on every product photo or clip to pick the cleanest hero shot and best detail moments.
- Choose 1 accent colour from the product/brand and check matching fonts with `list_fonts`. Apply a cohesive palette with `set_style` and keep footage colour natural.
- If the user asked for a voiceover, write 4–5 tight sentences (15–25 seconds total) and call `make_voice` first so every visual cut lands on the spoken words.

## 2. Structure the reel
- **0–2 s (Hook):** Open on the strongest product shot with `motion: "punch_in"` or a quick zoom, plus a bold tilted hook title (`transform.rotation` `-4` to `-6`) or one huge `behind: true` keyword.
- **2–10 s (Show it in action):** Cut tightly between product angles and proof clips. Use `set_layout` (half-split or framed card) to pair a photo/clip with clean animated graphics from `make_graphic` (`data-in="pop"`, `grow-x`, `draw`, or `count`).
- **10–18 s (Key moment in 3D):** Build one standout `make_3d` reveal—a rotating product card using `"picture": "<asset_id>"`, a counting price/rating number, or bold metallic brand letters. Give it clear breathing room with a `riser` into `hit`/`boom`.
- **Last 3–4 s (CTA):** Hold on the hero shot or clean brand card with one concise call to action ("Shop now", "Link in bio", or the exact offer the user gave) and a subtle `pop_in` badge.

## 3. Sound & polish
- Add `upbeat` (or mood-matched) music with `make_sound` matching the video length, and fade the head and tail cleanly.
- Add restrained effects on its own track: `whoosh` on transitions, `pop`/`chime` when benefit badges land, and `sparkle` or `hit` on the hero reveal.
- Cut on music beats returned by `make_sound` (or `listen` for the user's own track).
- Run `level_sound` once cuts and audio are in place so voice (if any) sits clearly above the music.

## 4. Verify before finishing
- Keep captions and CTA text clear of the bottom ~20% and right ~12% app buttons (`y` ~ 0.70–0.75, `max_width` <= 0.84).
- Call `watch_video` to check rhythm and `view_frame` on the hook, 3D reveal, and CTA end frame.
- Run `check_video` and resolve any `must_fix` findings.
