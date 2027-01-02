//! The tools agents get. The app implements them in its `ToolHost`; this file is the contract.
//!
//! | tool | arguments | reply |
//! |---|---|---|
//! | `get_project` | – | compact summary: canvas, assets, tracks/clips (frames AND seconds), style, references, selection, playhead |
//! | `get_transcript` | `asset?`, `from?`, `to?` | words with indices and source seconds, or with no asset the words on the timeline in frames; at most 800 at a time |
//! | `edit_timeline` | `label`, `edits: EditCommand[]` | per-edit outcomes; all or nothing; one undo step |
//! | `set_style` | `patch` | merge-patches the StylePack (fonts, captions, titles, grade, accent) |
//! | `list_styles` | – | the person's own styles with their summary and lessons, then built-in packs |
//! | `apply_style` | `name` | applies one of them |
//! | `save_style` | `name?`, `lessons[]` | remembers this project's look and pace, and what the person asked for, as their own style |
//! | `list_fonts` | `query?` | every family's name, or those that match with their weights |
//! | `view_frame` | `at_seconds[]` (max 6) | composited frames as images: how the agent checks its work |
//! | `watch_video` | `from?`, `to?` | up to 32 composited frames as 4×2 time-stamped contact sheets plus spoken lines and silences |
//! | `check_video` | – | timeline, picture, and sound findings (`must_fix` / `worth_a_look`) as compact JSON |
//! | `view_asset` | `asset`, `at_seconds[]` (max 6) | source frames as images |
//! | `view_reference` | `reference` | the user's style reference as images plus their note |
//! | `transcribe` | `asset`, `language?` | runs speech recognition, then replies like `get_transcript` |
//! | `make_sound` | `kind`, `name`, `seconds?` | a new audio asset: music in a mood, or a sound effect |
//! | `make_voice` | `text`, `voice`, `captions?`, `name?` | speech as a new audio asset with its transcript, or a question to the person about downloading voices |
//! | `search_sounds` | `query`, `kind`, `max_seconds?` | free music and effects on the internet, with ids |
//! | `download_sound` | `id` | downloads a search result as a new audio asset |
//! | `make_graphic` | `name`, `svg`, `size?` | draws an SVG as a new picture asset, and shows it |
//! | `make_3d` | `name`, `scene` | a new 3D asset, still or moving, and shows it |
//! | `make_map` | `name`, `map` | a new moving map, and shows it |
//! | `level_sound` | `voice_lufs?`, `music_below?`, `music_lift?` | sets the volumes: voice to a loudness, music under it |
//! | `listen` | `asset` | how loud it is over time, and its beats |
//! | `use_skill` | `name`, `file?` | opens a skill's instructions or one of its text files |
//! | `extra_tools` | `server?` | lists tools from MCP servers the person added |
//! | `use_tool` | `server`, `tool`, `arguments?` | calls one of those tools and saves returned media |
//! | `add_result` | `result`, `name?` | imports a file or https link from `use_tool` into the project |
//! | `undo` | – | takes back the agent's last step, never one the person made after it |
//!
//! Library desk ([`LIBRARY_TOOLS`]): `list_media`, `view_media`, `arrange_media`, `delete_media`,
//! `ask_user`, `undo`.
use crate::session::Desk;
use serde_json::{Value, json};

const EDIT_TIMELINE_DESCRIPTION: &str = r##"Apply a batch of EditCommands to the timeline atomically (all-or-nothing, one undo step). Always include a concise human `label` summarizing the batch. Every command is tagged with `"op"`. Colours are "#RRGGBB" or "#RRGGBBAA". Positions on the timeline are integer `frames` at canvas.fps; source positions are `seconds`.

EditCommand examples:
- add_asset: {"op":"add_asset","asset":{"id":"","path":"/path/to/clip.mp4","name":"clip.mp4","kind":"video","duration":10.5,"width":1080,"height":1920,"fps":30.0,"has_audio":true}}
- remove_asset: {"op":"remove_asset","asset":"a1"}
- relink_asset: {"op":"relink_asset","asset":"a1","path":"/where/it/is/now/clip.mp4"}
- set_transcript: {"op":"set_transcript","asset":"a1","transcript":{"locale":"en-US","words":[{"text":"Hello","start":0.1,"end":0.4}]}}
- edit_word: {"op":"edit_word","asset":"a1","index":0,"text":"Hi"}
- add_clip: {"op":"add_clip","asset":"a1","track":"v1","at":0,"source_in":0.5,"source_out":4.5,"fit":"fill"}
- add_text: {"op":"add_text","text":"Watch this","at":0,"duration":60,"track":"t1"}
- split: {"op":"split","at":90,"clip":"c1"}
- delete_clips: {"op":"delete_clips","clips":["c2"],"ripple":true}
- cut_range: {"op":"cut_range","start":30,"end":60}
- cut_words: {"op":"cut_words","asset":"a1","ranges":[[2,4],[9,9]]}
- remove_silences: {"op":"remove_silences","min_seconds":0.5,"keep_seconds":0.1}
- restore_cut: {"op":"restore_cut","left_clip":"c1","right_clip":"c2"}
- trim: {"op":"trim","clip":"c1","start":15,"end":120,"ripple":true}
- move_clip: {"op":"move_clip","clip":"c2","start":0,"track":"v1"}
- duplicate_clip: {"op":"duplicate_clip","clip":"c1","at":240}
- detach_audio: {"op":"detach_audio","clip":"c1"}
- set_speed: {"op":"set_speed","clip":"c1","speed":1.25}
- update_clip: {"op":"update_clip","clip":"c1","volume":0.8,"fade_in":6,"fade_out":12,"motion":"punch_in","transform":{"x":0.0,"y":0.0,"scale":1.15,"rotation":0.0,"opacity":1.0,"corner_radius":0.0},"fit":"blur_fit","color":{"contrast":0.1,"saturation":0.15}}
- update_clip: {"op":"update_clip","clip":"c9","behind":true}
- update_clip: {"op":"update_clip","clip":"c5","duck":8}
- set_layout: {"op":"set_layout","layout":"bottom","from":90,"to":240}
- set_layout: {"op":"set_layout","layout":"top_left","from":240,"to":360,"size":0.36,"focus_x":0.5,"focus_y":0.3}
- set_effects: {"op":"set_effects","clip":"c1","effects":[{"kind":"glow","amount":0.4},{"kind":"shake","amount":0.3}]}
- set_transition: {"op":"set_transition","clip":"c2","transition":{"kind":"crossfade","frames":8}}
- set_all_transitions: {"op":"set_all_transitions","transition":null}
- add_track: {"op":"add_track","kind":"video","name":"B-roll"}
- add_track: {"op":"add_track","kind":"video","name":"Backdrop","below":true}
- remove_track: {"op":"remove_track","track":"v3"}
- update_track: {"op":"update_track","track":"a1","muted":true,"hidden":false,"locked":false,"name":"Music"}
- set_canvas: {"op":"set_canvas","width":1080,"height":1920,"fps":30,"background":"#000000"}
- set_style: {"op":"set_style","style":{"name":"Bold"}}
- patch_style: {"op":"patch_style","patch":{"caption":{"font":"Futura","y":0.72}}}
- add_font: {"op":"add_font","path":"/path/to/Font.ttf"}
- set_captions: {"op":"set_captions","enabled":true}
- add_reference: {"op":"add_reference","path":"/path/to/ref.png","note":"Clean yellow captions"}
- remove_reference: {"op":"remove_reference","reference":"r1"}
- add_comment: {"op":"add_comment","at":90,"text":"Too slow here"}
- add_comment: {"op":"add_comment","at":90,"text":"Make this bigger","area":{"x":0.1,"y":0.15,"w":0.8,"h":0.12}}
- update_comment: {"op":"update_comment","comment":"n1","done":true}
- update_comment: {"op":"update_comment","comment":"n1","area":{"x":0.55,"y":0.6,"w":0.4,"h":0.3}}
- remove_comment: {"op":"remove_comment","comment":"n1"}
- rename: {"op":"rename","name":"Morning Coffee Reel"}

How the timeline behaves:
* A canvas of another shape keeps clips that are in a layout in their places; going from upright to wide, top and bottom become left and right.
* v1 is the story. Its clips follow each other without gaps, so inserting, deleting, moving, speeding up or trimming (with `ripple`) one there moves everything after it.
* Text and overlays stay with the moment of the story they begin over: they move along with it, and go when it is cut out. Don't move them back yourself; look with `get_project` where they are now.
* Audio tracks stay where they are, whatever happens to the story. After changing it, put sound effects that belong to a cut in their place again.
* Deleting from any other track than v1 leaves the rest of that track where it is.
* An audio track's clip plays at its `volume` times the style's `music_volume` (0.25 unless you change it).
* edit_word with "text":"" hides a word from the captions. It keeps its index, and other text brings it back.

What there is to choose from:
* set_layout puts what a video track (v1 unless you give `track`) shows between two frames in a place on the canvas, splits the clips there, and glides over and back by itself: full, top, bottom, left, right (that side of the canvas, edge to edge, `size` 0.2 to 0.8 of it), top_left, top_right, bottom_left, bottom_right (a small rounded card, `size` 0.12 to 0.6 of the canvas width), framed (a big rounded card). Leave `from`/`to` out for the whole track. `focus_x`/`focus_y` (0 to 1) say which part of the picture stays in view: put them on the face. For the graphic itself use set_layout on its track too, with the opposite side
* what a graphic fills behind a card or a framed shot lies under v1: make a track with "below":true once, and put it there. On any other video track it would cover the person
* window: `transform.width`/`height` (fractions of the canvas) is the window a clip is seen through and `fit` fills, `x`/`y` move its middle, `focus_x`/`focus_y` choose the part in view. {"focus_x":0.2} alone reframes landscape footage in an upright video. A transform you send replaces the whole old one
* glide (update_clip): over how many frames a clip moves to its transform from that of the clip right before it on the track. Split a clip, change the second piece's transform and give it a glide of 8 to 14: a smooth camera move, zoom or change of place
* effects (up to 4 on a video or picture clip, amount 0 to 1): shake, pulse (beats like a heart), glow, blur, focus_in (sharpens at the start), rgb_split, light_leak (warm light drifting), flicker, mirror, pixelate
* detach_audio silences a video clip and puts its sound on an audio track, to cut or move by itself
* motion: none, zoom_in, zoom_out, pan_left, pan_right, punch_in, float; and for overlays coming in: pop_in, slide_in_left, slide_in_right, slide_in_up
* transition kinds: crossfade, dip_to_black, flash, slide_left, slide_right, slide_up, slide_down, zoom, whip, spin, blur, glitch, circle
* title and caption animation (in a style): none, fade, pop, slide_up, typewriter, bounce, zoom
* behind (text, or a clip above the main video): the person in the main video is cut out and stays in front of it. For one huge word or a graphic around their head. Works on a Mac; on Windows it is drawn under the other layers but over the person, so there keep it clear of faces
* duck (sound clips): how many dB softer it plays while someone speaks
* a comment's area: the part of the picture it is about, as fractions of the canvas from its top left corner. In get_project, `clips` there are the ones under it, the topmost first
* tilt: `transform.rotation` in degrees, clockwise, turns text as well as pictures. -4 to -8 makes a title with a background look like a card stuck on
* layers: add_track kind video for more overlays. A small overlay with `transform` (scale, x, y, rotation, corner_radius) is a sticker, card or picture-in-picture; two or three clips scaled and offset make a split screen or collage. Emoji in add_text work as stickers."##;

const MAKE_3D_DESCRIPTION: &str = r##"Makes a 3D graphic, still or animated, with a transparent background, real light and shadows, and adds it to the library. For one strong moment: a number reveal, a title or logo in solid letters, an app on a phone, a picture on a turning card, coins, bars, a product name. Returns the asset id and shows it at several moments. Place it like any picture: `add_clip` with `fit` "fit" (or "fill" when its size is the canvas's), on a video track above the main one.

scene: {"size":[1080,1080] pixels, use the canvas size to fill it, "floor":true for soft shadows on the ground, "camera":{"turn":[up_down,round],"zoom":1,"look":[x,y,z],"loop":"sway 6","moves":[{"start":1,"seconds":1.5,"turn":[10,-30],"zoom":1.4}]},"things":[...]}
Units: the shorter side of the picture is 10 units, 0,0,0 is its middle, x right, y up, z towards the viewer. Keep things inside about -4.5 to 4.5.

A thing: {"shape":..., "size":..., "color":"#FFD60A", "side_color"?, "finish":"soft|matte|glossy|metal|flat|toon", "at":[x,y,z], "turn":[nod,turn,roll] degrees, "scale":1, "in":"way start seconds", "out":"way seconds", "loop":"way seconds", "each":0.08, "moves":[{"start":2,"seconds":0.8,"at":[..],"turn":[..],"scale":1.2}]}
Shapes and their size: text ("text", "font", "weight", size = height of a capital, default 2; "depth", "round" = bevel; lines break at \n; too wide is made to fit), svg ("svg": any filled SVG pushed out into a solid: logos, icons, arrows, stars; size = longer side), box [w,h,d], ball across, cylinder [across,h] (a coin is a flat one with "turn":[90,0,0]), cone [across,h], ring [across,thick], card [w,h] and phone height (default 7): these two, and the front of a box, can show "picture": an asset id ("picture_at": seconds for a video) or "svg": a drawing as in make_graphic, animated too, viewBox about 400 x 860 on a phone; group with "things" inside, moving as one.
in and out: pop, spin, flip, drop (bounces), rise, left, right, fly (from far away), grow (bars, from the foot), count (a text's number counts up; in only). loop: spin, sway, float, tumble, pulse. `each` on a text or group: its letters or things come one after another.
Text is best facing the viewer or turned less than 35 degrees. Metal in gold is #FFC24B, silver #D8DCE4. A slow sway or float keeps a held shot alive.

Cartoon scenes: "style":"cartoon" at the top gives everything flat shading and dark outlines ("line": how thick, 1 is usual). "sky":"#8FD3FF" or ["#top","#bottom"] and "ground":"#7DBB5F" fill the whole picture, for a scene of its own: then use the canvas's size and place it on the main video track. Indoors, build the room: a big thin box behind for the wall, "ground" for the floor, boxes for a counter and shelves.
* person: {"shape":"person","size":6 tall,"at":[x,ground,z] where the feet stand,"turn":[0,60,0] to face right,"person":{"build":"toy|tall","skin":"#E8B48C","hair":"short|long|bun|spiky|curly|none","hair_color":..,"hat":"none|cap|top_hat|helmet|beanie","hat_color":..,"top":..,"sleeves":"long|short","bottom":..,"skirt":false,"shoes":..,"glasses":false,"beard":false,"eyes":"big|dots"},"acts":[{"do":"walk","start":0,"seconds":1.5},{"do":"talk","start":2,"seconds":3},{"do":"surprised","start":2.5}],"holds":{a thing, about 1 large, in the hand on the picture's right}}
  acts: walk, run, jump, wave, point_left, point_right, point_up, cheer, clap, think, shrug, nod, shake (head), sit, dance, cry, hold, eat (what it holds), fly (flat in the air, best with "turn":[0,60,0] and "at" high up), look_left, look_right, look_up, look_down, talk (the mouth moves. To move it with a voice, name the sound: {"do":"talk","start":0.5,"voice":"a_3","voice_from":2.1,"seconds":3}, where start is when that voice is heard after this clip begins, voice_from the second of the sound heard then, and seconds how long they speak. Only the one who is speaking talks). Feelings stay until the next: calm, happy, sad, angry, surprised, scared, tired. Several can go on at once. Walking stays in place: move the person along with "moves" at the same time.
* prop: {"shape":"prop","prop":"tree|pine|bush|cloud|house|building|car|table","size":how tall,"color"?,"at":[x,ground,z]}
Put all feet and props at the same height, such as y -4.2, people near z 0, houses at z -8 and further back, clouds high at z -20. Tell a story in several short scenes, 2 to 4 seconds each, as separate clips that keep the same people (same "person"), and change the camera: a wide one, then close ("camera":{"zoom":2,"look":[0,0,0]} looks at the face of somebody 6 tall at y -4.2). Let the camera drift a little in every scene.

Example: {"size":[1080,1080],"floor":true,"camera":{"turn":[8,-14]},"things":[{"shape":"text","text":"10,000","size":2.4,"color":"#FFC24B","finish":"metal","in":"count 0 1.2","loop":"sway 5"},{"shape":"text","text":"happy users","size":0.8,"color":"#FFFFFF","at":[0,-2.4,0],"in":"pop 0.9 0.4","each":0.04}]}"##;

const MAKE_MAP_DESCRIPTION: &str = r##"Makes a moving map, full picture: real satellite pictures or a drawn map, with the camera flying between places while countries light up, routes are drawn and pins drop. For travel, news, history and geography. Returns the asset id and shows it at several moments. Place it with `add_clip` and `fit` "fill" on the main video track, as long as it needs.

map: {"size":[1080,1920] the canvas's size, "style":"satellite|dark|light|paper", "country_lines"?: true or false, "font"?, "views":[...], "marks":[...]}
A place is a name ("India", "Mumbai", "London, Canada", "world"), [latitude, longitude] for anything else (an island, a village, a river), or a list of these to fit them all in.
views: where the camera looks. The first is the start; each later one flies there: {"place":"Mumbai","km":800 kilometres across the picture (left out: made to fit),"start":1.5,"seconds":2}. Satellite pictures are sharp down to about 400 km across and soft below 250; no streets. Leave 0.5 to 1 second still after a flight.
marks: {"mark":..., "place" or "places":[...], "text"?, "color"?, "start":seconds, "seconds"?: how long it takes to come, "until"?: when it goes, "size"?: 1 is usual}
* country: its land glows; "places" for several at once. * dim: darkens everything but its country. * route: a dashed line drawn from place to place ("solid":true, "curve":0.22, "ride":"plane|ship|car" travels at its tip; give it 1.5 to 3 "seconds"). * pin: drops. * dot. * label: words at a place. * ring: pulses like radar. * cross: a red X.
Any mark's "text" is written by it. Few words at a time; time each to the sentence it belongs to.

Example: {"size":[1080,1920],"views":[{"place":"world"},{"place":"India","start":0.6,"seconds":2},{"place":["Mumbai","Goa"],"start":4,"seconds":1.6}],"marks":[{"mark":"country","place":"India","start":2.2,"until":4.2},{"mark":"label","place":"India","text":"INDIA","start":2.4,"until":4},{"mark":"pin","place":"Mumbai","text":"Mumbai","start":5.4},{"mark":"route","places":["Mumbai",[15.49,73.83]],"ride":"plane","start":5.8,"seconds":1.8},{"mark":"pin","place":[15.49,73.83],"text":"Goa","start":7.5}]}"##;

/// Every editor tool's name.
pub const TOOLS: [&str; 29] = [
    "get_project",
    "get_transcript",
    "edit_timeline",
    "set_style",
    "list_styles",
    "apply_style",
    "save_style",
    "list_fonts",
    "view_frame",
    "watch_video",
    "check_video",
    "view_asset",
    "view_reference",
    "transcribe",
    "make_sound",
    "make_voice",
    "search_sounds",
    "download_sound",
    "make_graphic",
    "make_3d",
    "make_map",
    "level_sound",
    "listen",
    "use_skill",
    "extra_tools",
    "use_tool",
    "add_result",
    "ask_user",
    "undo",
];

/// Every media library tool's name.
pub const LIBRARY_TOOLS: [&str; 6] = [
    "list_media",
    "view_media",
    "arrange_media",
    "delete_media",
    "ask_user",
    "undo",
];

fn find_tool(bare: &str) -> Option<&'static str> {
    TOOLS.into_iter().chain(LIBRARY_TOOLS).find(|t| *t == bare)
}

/// Which of our tools an agent means by its own name for the call: Claude says
/// `mcp__genshorts__undo`, OpenCode `genshorts_undo`, Antigravity `Run mcp_genshorts_undo`. None for
/// anything else, such as an agent reading its own files.
pub fn canonical_name(name: &str) -> Option<&'static str> {
    let bare = name.trim();
    let bare = bare.strip_prefix("MCP Tool ").unwrap_or(bare);
    named_as_ours(name).or_else(|| find_tool(bare))
}

/// The same for a name that says whose tool it is: `undo` alone could be anyone's.
pub(crate) fn named_as_ours(name: &str) -> Option<&'static str> {
    let name = name.trim();
    let name = name.strip_prefix("Run ").unwrap_or(name);
    let name = name.strip_suffix('?').unwrap_or(name);
    let ours = ["mcp__genshorts__", "mcp_genshorts_", "genshorts__", "genshorts_", "genshorts/", "genshorts:", "genshorts."];
    let bare = ours.iter().find_map(|prefix| name.strip_prefix(prefix))?;
    find_tool(bare)
}

/// MCP `tools/list` entries for the given [`Desk`].
pub fn definitions_for(desk: Desk) -> Vec<Value> {
    match desk {
        Desk::Editor => definitions(),
        Desk::Library => library_definitions(),
    }
}

/// MCP `tools/list` entries: `[{name, description, inputSchema}]`. `edit_timeline`'s description
/// documents every `EditCommand` with a one-line example of each.
pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_project",
            "description": "Returns a compact summary of the open project (anything left out has its default value): canvas (width, height, fps, background), assets, tracks and clips (in both frames and seconds), cuts where footage was skipped (with `left`/`right` clip ids for `restore_cut`), current style, caption settings, style references, the user's open comments, selection, and playhead.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_transcript",
            "description": "Returns the spoken words. With `asset`, that file's own: each is [index, text, start, end], in seconds of the file, and the index is what cut_words and edit_word take. Without it, those heard on the timeline now, clip by clip, in frames. `each_word` in the reply says what the numbers are. A long talk comes in parts of 800 words: when the reply has `more_from`, call again with that as `from`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset": {
                        "type": "string",
                        "description": "Optional asset id to inspect its source transcript."
                    },
                    "from": { "type": "number", "minimum": 0, "description": "Only words from this second on: of the file with `asset`, else of the timeline." },
                    "to": { "type": "number", "minimum": 0, "description": "Only words before this second." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "edit_timeline",
            "description": EDIT_TIMELINE_DESCRIPTION,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "label": {
                        "type": "string",
                        "description": "Short human-readable description for the undo history, e.g. \"Cut pauses and add hook title\"."
                    },
                    "edits": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Ordered list of EditCommand objects, each tagged with \"op\".",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": {
                                    "type": "string",
                                    "enum": [
                                        "add_asset",
                                        "remove_asset",
                                        "relink_asset",
                                        "set_transcript",
                                        "edit_word",
                                        "add_clip",
                                        "add_text",
                                        "split",
                                        "delete_clips",
                                        "cut_range",
                                        "cut_words",
                                        "remove_silences",
                                        "restore_cut",
                                        "trim",
                                        "move_clip",
                                        "duplicate_clip",
                                        "detach_audio",
                                        "set_speed",
                                        "update_clip",
                                        "set_layout",
                                        "set_effects",
                                        "set_transition",
                                        "set_all_transitions",
                                        "add_track",
                                        "remove_track",
                                        "update_track",
                                        "set_canvas",
                                        "set_style",
                                        "patch_style",
                                        "add_font",
                                        "set_captions",
                                        "add_reference",
                                        "remove_reference",
                                        "add_comment",
                                        "update_comment",
                                        "remove_comment",
                                        "rename"
                                    ]
                                }
                            },
                            "required": ["op"],
                            "additionalProperties": true
                        }
                    }
                },
                "required": ["label", "edits"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "set_style",
            "description": "JSON merge-patch the project's StylePack (name, caption, title, grade, transition, accent, music_volume). Only provided fields change. Check fonts with list_fonts first and verify visually with view_frame.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "patch": {
                        "type": "object",
                        "description": "Partial StylePack JSON object to merge onto the current style (e.g. {\"caption\":{\"font\":\"Futura\",\"size\":72,\"y\":0.72,\"highlight\":\"box\",\"highlight_color\":\"#FFD60A\"},\"grade\":{\"contrast\":0.08}})."
                    }
                },
                "required": ["patch"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_styles",
            "description": "Lists the styles apply_style takes: first the person's own (`persons_own`), each with how those videos were cut and lessons on what they like, then the built-in presets.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "apply_style",
            "description": "Applies a style by its name from list_styles: one of the person's own, or a built-in preset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "A name from list_styles."
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "save_style",
            "description": "Remembers how the person likes their videos, for the next ones: this project's look and pace are saved for you, and you add the lessons. Call it only when they say to remember how they like things, or ask for it. Saving under a name that exists updates that style and keeps its earlier lessons.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "maxLength": 60, "description": "What to call it. Leave out to update the one saved last." },
                    "lessons": {
                        "type": "array",
                        "maxItems": 20,
                        "items": { "type": "string", "maxLength": 300 },
                        "description": "What they asked for or corrected, each as one short general rule for any video, such as \"Keep music quieter\" or \"No emojis\". Never what this one video is about, and never personal details such as names, places or contacts. Empty if there is nothing."
                    }
                },
                "required": ["lessons"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_fonts",
            "description": "Lists the names of the installed font families, or with `query` those that match and their weights. Use these exact names in set_style / patch_style / add_text.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Part of a name, such as \"garamond\". Capitals don't matter."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "view_frame",
            "description": "Renders composited timeline frames as images so you can visually verify cuts, framing, captions, titles, safe areas, and colour grade. Always call this before finishing visual edits.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "at_seconds": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0 },
                        "minItems": 1,
                        "maxItems": 6,
                        "description": "Timeline timestamps in seconds to render (max 6)."
                    }
                },
                "required": ["at_seconds"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "watch_video",
            "description": "Shows the whole reel (or a span from `from` to `to` seconds) as up to 32 composited frames in 4×2 contact sheets stamped with their time, including right after cuts, plus the words spoken and silences. Use this to judge pace and flow; use `view_frame` for a close look at one moment.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from": { "type": "number", "minimum": 0, "description": "Start time in seconds (defaults to 0)." },
                    "to": { "type": "number", "minimum": 0, "description": "End time in seconds (defaults to the end of the video)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "check_video",
            "description": "Checks the open video for common problems: empty holes on screen, very short clips between cuts, clips running past the end of their file, captions or titles under phone app buttons, jump cuts, silence, sound running past the last picture, long black frames, loudness far from -14 LUFS, and sound so loud it gets squashed. Returns compact JSON with `must_fix`, `worth_a_look`, and `findings`.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "view_asset",
            "description": "Extracts source frames from a library asset as images (useful for inspecting raw footage or choosing b-roll moments).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset": {
                        "type": "string",
                        "description": "Asset id."
                    },
                    "at_seconds": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0 },
                        "minItems": 1,
                        "maxItems": 6,
                        "description": "Source timestamps in seconds to inspect (max 6)."
                    }
                },
                "required": ["asset", "at_seconds"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "view_reference",
            "description": "Returns the user's style reference as image(s) together with their note, so you can match typography, caption placement, colours, and pacing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reference": {
                        "type": "string",
                        "description": "Style reference id from get_project."
                    }
                },
                "required": ["reference"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "transcribe",
            "description": "Runs on-device speech recognition on a video or audio asset, saves the word-timed transcript on the asset, and replies like get_transcript. May take up to a couple of minutes for long clips.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset": {
                        "type": "string",
                        "description": "Asset id to transcribe."
                    },
                    "language": {
                        "type": "string",
                        "description": "What is spoken, such as hi-IN for Hindi, en-IN for Indian English or Hinglish (written in Latin letters), en-US or es-ES. Leave out to use the language the person chose. If a transcript reads like nonsense, the language is probably wrong: run it again with the right one."
                    }
                },
                "required": ["asset"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "make_sound",
            "description": "Makes original, royalty-free sound and adds it to the library: background music in a mood, or a short sound effect. Returns the asset id, its length, and for music the tempo and beat times, so cuts and titles can land on beats. It isn't on the timeline until you `add_clip` it to an audio track. Prefer music and effects the person added themselves.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["music", "effect"] },
                    "name": {
                        "type": "string",
                        "description": "Music: upbeat, calm, romantic, dramatic, playful, lofi, festive (dhol-like drums, for weddings and festivals). Effect: whoosh, swish, riser, boom, hit, pop, click, ding, chime, sparkle, heartbeat, drum_roll, shutter."
                    },
                    "seconds": { "type": "number", "description": "Music: the length of the video, so it ends together with it. Effect: leave out for its natural length." },
                    "variation": { "type": "integer", "minimum": 0, "description": "Another number gives another tune in the same mood." }
                },
                "required": ["kind", "name"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "make_voice",
            "description": "Speaks words you write, as a voiceover or as what somebody in a cartoon says, and adds the speech to the library. Returns the asset id, its length, and when each sentence is said. Its words are in the transcript already: captions follow them, so don't `transcribe` it. It isn't on the timeline until you `add_clip` it to an audio track. Make the voice first and time the pictures to it. Speech is about 14 letters a second. Plain reading only: it can't whisper, shout, cry or sing, so put feeling in the words and marks. If the reply says that voices aren't here yet, end your turn. When the reply has a `credit`, tell the person to put that line in their post's description. Only for voices of its own: it can't sound like a real person.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "What is said, at most 4000 letters, in the voice's language and in that language's own letters. For Hindi and Hinglish that is Devanagari for every word, English ones too (वीडियो, रील, ऐप), or they are mispronounced. Write it the way people talk, in short sentences with full stops." },
                    "voice": { "type": "string", "enum": ["hi", "hi-m", "en-us-f", "en-us-f2", "en-us-m", "en-us-m2", "en-gb-f", "en-gb-m", "en-gb-m2", "en-gb-m3", "en-au-m", "en-intl-f", "en-intl-m", "es", "es-m", "fr", "de", "it", "pt", "ru", "ru-f", "ar", "zh", "ko", "ko-f", "cs", "uk", "fa"], "description": "hi (Hindi, woman), hi-m (Hindi, man), en-us-f (American English, woman), en-us-f2 (American English, another woman), en-us-m (American English, man), en-us-m2 (American English, another man), en-gb-f (British English, woman), en-gb-m (British English, man), en-gb-m2 (British English, second man), en-gb-m3 (British English, third man), en-au-m (Australian English, man), en-intl-f (international English, woman), en-intl-m (international English, man), es (Spanish, woman), es-m (Spanish, man), fr (French, woman), de (German, man), it (Italian, woman), pt (Portuguese, man), ru (Russian, man), ru-f (Russian, woman), ar (Arabic, woman), zh (Mandarin, woman), ko (Korean, man), ko-f (Korean, woman), cs (Czech, woman), uk (Ukrainian, woman), fa (Persian, woman). Keep the same voice for the same person." },
                    "captions": { "type": "string", "description": "Only when captions should be in other letters than `text`, such as Hinglish in Latin letters: the same words in the same order, as many as in `text` (\"Doston, aaj 500 log aaye!\")." },
                    "name": { "type": "string", "description": "A short name for it, such as \"voiceover\" or \"Raju line 1\"." }
                },
                "required": ["text", "voice"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "search_sounds",
            "description": "Searches free archives on the internet for real recordings: music, and sound effects such as a crowd, rain, a car horn or a camera. Only gives sounds that anyone may use in a video. Use it when the person asks for a particular song style, instrument or sound that `make_sound` doesn't have. It can't find famous or film songs: say so and ask for the file instead. Searches are limited each day, so choose the words well and don't repeat one.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "One to four plain English words, such as \"wedding shehnai\", \"crowd cheering\" or \"happy ukulele\"." },
                    "kind": { "type": "string", "enum": ["music", "effect"] },
                    "max_seconds": { "type": "number", "description": "Leave out longer ones. Normally 30 for effects and 900 for music." }
                },
                "required": ["query", "kind"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "download_sound",
            "description": "Downloads one result of `search_sounds` into the library and returns its asset id. Then `listen` to it to find where the useful part starts, and `add_clip` it to an audio track. Between two that fit equally well, take the one with `credit_needed` false. When the reply has a `credit`, tell the person to put that line in their post's description.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string", "description": "A result's id, such as s3." } },
                "required": ["id"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "make_graphic",
            "description": "Draws a picture you design as SVG, still or animated, and adds it to the library with a transparent background: a card, badge, star, arrow, icon, toggle, checklist, underline, speech bubble, progress bar, chart, counter, diagram or a whole explainer scene. Returns the asset id and shows how it came out, for an animated one at several moments. It isn't on the timeline until you `add_clip` it (`fit` \"fit\", on a video track above the main one) and `update_clip` its transform (`scale` 1 is as wide or tall as the canvas) and a motion such as `pop_in`.\n\nMake things move by putting these on any element or <g> (seconds count from when the clip starts):\n* data-in=\"way start seconds\": how it comes in. fade, pop, rise, drop, left, right, zoom, grow-x (bars from their left), grow-y (columns from their foot), wipe (uncovered from the left), draw (the outline draws itself: for lines, arrows, underlines, paths with a stroke), count (numbers in a <text> count up to what is written), type (a <text> letter by letter). Example: <rect data-in=\"grow-y 0.4 0.6\" .../>\n* data-each=\"0.15\" on a <g> with data-in: its children come one after another, that far apart. For lists, bars, rows of icons\n* data-out=\"way seconds\": how it leaves as the clip ends\n* data-loop=\"way seconds\": goes on all the time: spin, pulse, float, wiggle, blink\n* SVG's own <animate>, <set> and <animateTransform> (values, keyTimes, keySplines, begin and dur in plain seconds, repeatCount, fill=\"freeze\") for anything else, such as a toggle's knob sliding or a colour changing\nTime each `start` to the word it goes with. To fill an upright canvas use viewBox 0 0 1080 1920, or the shape of the part it fills (1080 960 for half). Trimming or splitting the clip keeps the timing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A short name, such as \"yellow star\"." },
                    "svg": { "type": "string", "description": "A whole <svg> element with a viewBox cropped close to the drawing. Leave the background empty. Shapes, paths, gradients, filters (drop shadows) and <text> in fonts from list_fonts work; <image>, scripts, CSS animation and emoji don't. Keep lines and letters thick enough for a phone." },
                    "size": { "type": "integer", "minimum": 16, "maximum": 3840, "description": "Longer side in pixels, 1080 if left out. Make it about as large as it will be shown." }
                },
                "required": ["name", "svg"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "make_3d",
            "description": MAKE_3D_DESCRIPTION,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A short name, such as \"10k reveal\"." },
                    "scene": { "type": "object", "description": "The scene, as described above.", "additionalProperties": true }
                },
                "required": ["name", "scene"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "make_map",
            "description": MAKE_MAP_DESCRIPTION,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A short name, such as \"route to Goa\"." },
                    "map": { "type": "object", "description": "The map, as described above.", "additionalProperties": true }
                },
                "required": ["name", "map"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "level_sound",
            "description": "Measures the voice and the music on the timeline and sets their volumes: the voice to a loudness phones and social apps play well, the music under it, and softer still only while someone speaks. Leaves sound effects alone. Replaces volumes set before. Run it once the cut, the transcript and the music are in place; without a transcript the music just stays low. Exports never clip, whatever the volumes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "voice_lufs": { "type": "number", "minimum": -30, "maximum": -8, "description": "-14 if left out." },
                    "music_below": { "type": "number", "minimum": 0, "maximum": 40, "description": "How many dB below the voice the music is while someone speaks. 18 if left out; 12 for a music-led piece." },
                    "music_lift": { "type": "number", "minimum": 0, "maximum": 30, "description": "How many dB louder than that it gets when nobody speaks. 8 if left out." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "listen",
            "description": "Measures an audio or video asset you can't hear: where sound starts and stops, its loudness in LUFS and how loud it is over time, and the tempo and beat times when it has a steady beat. Use it on the person's own music before cutting to it, and to see how long a sound effect really is.",
            "inputSchema": {
                "type": "object",
                "properties": { "asset": { "type": "string", "description": "Asset id." } },
                "required": ["asset"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "use_skill",
            "description": "Opens one of the person's skills (written know-how for a kind of video). Without `file`, returns its instructions and the names of its other files; with `file`, returns one of those text files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The skill's name." },
                    "file": { "type": "string", "description": "Optional name of one of the skill's other text files." }
                },
                "required": ["name"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "extra_tools",
            "description": "Lists the tools of the MCP servers the person has added (names and descriptions; with `server`, the full input schemas of that server's tools). Use when the person names one of their servers, or when the built-in tools can't do what is asked.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "server": { "type": "string", "description": "Optional server name to inspect its full tool input schemas." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "use_tool",
            "description": "Calls one tool from an MCP server the person has added. Files, pictures and sounds it returns are saved and their ids for `add_result` come back in the reply.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "server": { "type": "string", "description": "The server's name from `extra_tools`." },
                    "tool": { "type": "string", "description": "The tool's name on that server." },
                    "arguments": { "type": "object", "description": "Arguments matching the tool's input schema.", "additionalProperties": true }
                },
                "required": ["server", "tool"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "add_result",
            "description": "Puts a file or https link that a `use_tool` reply named into this project's assets and returns the asset id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "result": { "type": "string", "description": "The result id, file or https link from a `use_tool` reply." },
                    "name": { "type": "string", "description": "Optional display name for the new asset." }
                },
                "required": ["result"],
                "additionalProperties": false
            }
        }),
        ask_user_definition(),
        undo_definition(),
    ]
}

fn ask_user_definition() -> Value {
    json!({
        "name": "ask_user",
        "description": "Shows the person questions with options to press and a box to type another answer. Use it instead of writing a question in your reply. It returns at once: end your turn right after it, and the answer arrives as their next message.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": {
                                "type": "string",
                                "description": "One short question in the person's own language."
                            },
                            "options": {
                                "type": "array",
                                "maxItems": 6,
                                "description": "2 to 4 real choices, the one you recommend first. Leave empty when only they know the answer, such as a name.",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": { "type": "string", "description": "A few words." },
                                        "description": { "type": "string", "description": "What choosing it does to the video, in one short line. Optional." }
                                    },
                                    "required": ["label"],
                                    "additionalProperties": false
                                }
                            },
                            "several": {
                                "type": "boolean",
                                "description": "True when more than one option may be picked."
                            }
                        },
                        "required": ["question"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["questions"],
            "additionalProperties": false
        }
    })
}

fn undo_definition() -> Value {
    json!({
        "name": "undo",
        "description": "Takes back your last edit step. If the person has edited since, it refuses rather than undo their work.",
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }
    })
}

fn library_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "list_media",
            "description": "Lists files in the person's media library. Reply has folders with counts, total count, and files with id, name, file, kind, origin (youtube|sound|graphic|footage), folder, mb, days_old, seconds, and used_in; `next` is included when there are more.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "search": { "type": "string", "description": "Optional text to match." },
                    "kind": { "type": "string", "enum": ["video", "picture", "sound"], "description": "Only files of this kind." },
                    "folder": { "type": "string", "description": "Only files in this folder. \"\" lists those in no folder." },
                    "unused": { "type": "boolean", "description": "True to list only files no project uses." },
                    "from": { "type": "integer", "minimum": 0, "description": "Start index for the next page." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "view_media",
            "description": "Shows 1 to 8 media library items as images so you can see what is in them before sorting or renaming.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 8,
                        "items": { "type": "string" },
                        "description": "Media ids to look at."
                    }
                },
                "required": ["ids"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "arrange_media",
            "description": "Sorts, renames, renames folders, or removes empty folder labels in the library. All changes in one call are one undo step. Folders are labels and nothing moves on disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "moves": {
                        "type": "array",
                        "description": "Move items into folder labels (\"\" puts them in no folder).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "ids": { "type": "array", "minItems": 1, "items": { "type": "string" } },
                                "folder": { "type": "string" }
                            },
                            "required": ["ids", "folder"],
                            "additionalProperties": false
                        }
                    },
                    "renames": {
                        "type": "array",
                        "description": "Rename items inside the library.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" }
                            },
                            "required": ["id", "name"],
                            "additionalProperties": false
                        }
                    },
                    "rename_folders": {
                        "type": "array",
                        "description": "Rename existing folder labels.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "from": { "type": "string" },
                                "to": { "type": "string" }
                            },
                            "required": ["from", "to"],
                            "additionalProperties": false
                        }
                    },
                    "remove_folders": {
                        "type": "array",
                        "description": "Folder labels to remove.",
                        "items": { "type": "string" }
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delete_media",
            "description": "Asks the person to move the listed files to the Trash, and returns their answer. This may take minutes. Only claim something is deleted if the reply says so.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": {
                        "type": "array",
                        "minItems": 1,
                        "items": { "type": "string" },
                        "description": "Media ids to ask to move to the Trash."
                    }
                },
                "required": ["ids"],
                "additionalProperties": false
            }
        }),
        ask_user_definition(),
        undo_definition(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use genshorts_core::edit::EditCommand;
    use std::collections::BTreeSet;

    #[test]
    fn canonical_name_covers_each_agents_spelling() {
        for name in ["undo", "mcp__genshorts__undo", "genshorts_undo", "MCP Tool undo", "Run mcp_genshorts_undo"] {
            assert_eq!(canonical_name(name), Some("undo"), "{name}");
        }
        assert_eq!(canonical_name("mcp__genshorts__list_media"), Some("list_media"));
        assert_eq!(canonical_name("genshorts_delete_media"), Some("delete_media"));
        assert_eq!(canonical_name("Run mcp_genshorts_use_tool"), Some("use_tool"));
        assert_eq!(named_as_ours("undo"), None, "it doesn't say whose");
        assert_eq!(named_as_ours("Run mcp_genshorts_undo?"), Some("undo"));
        assert_eq!(named_as_ours("mcp__genshorts__list_media"), Some("list_media"));
        assert_eq!(named_as_ours("genshorts_delete_media"), Some("delete_media"));
        assert_eq!(named_as_ours("Run mcp_genshorts_use_tool"), Some("use_tool"));
        assert_eq!(canonical_name("File ../undo"), None);
        assert_eq!(canonical_name("mcp__other__undo"), None);
    }

    #[test]
    fn all_tool_definitions_have_required_mcp_fields() {
        let defs = definitions();
        assert_eq!(defs, definitions_for(Desk::Editor));
        let names: BTreeSet<&str> = defs.iter().filter_map(|v| v["name"].as_str()).collect();
        let expected: BTreeSet<&str> = TOOLS.into_iter().collect();
        assert_eq!(names, expected);
        assert_eq!(defs.len(), TOOLS.len());
        for skill_tool in ["use_skill", "extra_tools", "use_tool", "add_result"] {
            assert!(names.contains(skill_tool), "{skill_tool} missing from editor tools");
        }

        let lib_defs = definitions_for(Desk::Library);
        let lib_names: BTreeSet<&str> = lib_defs.iter().filter_map(|v| v["name"].as_str()).collect();
        let lib_expected: BTreeSet<&str> = LIBRARY_TOOLS.into_iter().collect();
        assert_eq!(lib_names, lib_expected);
        assert_eq!(lib_defs.len(), LIBRARY_TOOLS.len());
        for forbidden in ["use_skill", "extra_tools", "use_tool", "add_result"] {
            assert!(!lib_names.contains(forbidden), "{forbidden} must not be in library tools");
        }

        for def in defs.iter().chain(&lib_defs) {
            assert!(def["description"].as_str().is_some_and(|s| !s.is_empty()));
            assert_eq!(def["inputSchema"]["type"].as_str(), Some("object"));
        }
    }

    #[test]
    fn every_documented_edit_command_example_deserializes() {
        let defs = definitions();
        let edit_tool = defs.iter().find(|v| v["name"] == "edit_timeline").expect("edit_timeline exists");
        let desc = edit_tool["description"].as_str().expect("description is string");
        let enum_ops: BTreeSet<String> = edit_tool["inputSchema"]["properties"]["edits"]["items"]["properties"]["op"]["enum"]
            .as_array()
            .expect("op enum array")
            .iter()
            .map(|v| v.as_str().expect("op string").to_string())
            .collect();

        let mut seen_ops = BTreeSet::new();
        for line in desc.lines() {
            if let Some(rest) = line.strip_prefix("- ") {
                let (name, json_str) = rest.split_once(": ").unwrap_or_else(|| panic!("bad example line: {line}"));
                let cmd: EditCommand = serde_json::from_str(json_str)
                    .unwrap_or_else(|e| panic!("documented example for `{name}` failed to deserialize: {e}\n{json_str}"));
                let round_trip = serde_json::to_value(&cmd).expect("serialize EditCommand");
                assert_eq!(
                    round_trip["op"].as_str(),
                    Some(name),
                    "example label `{name}` does not match op tag in {json_str}"
                );
                seen_ops.insert(name.to_string());
            }
        }

        assert_eq!(seen_ops, enum_ops, "documented examples and op enum must match");
        assert_eq!(seen_ops.len(), 37, "expected all 37 EditCommand variants documented");
    }
}
