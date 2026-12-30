//! What the AI is asked to make: the footage, videos to edit it like, a ready-made style, and a
//! few words. Filled in on the start screen, then sent as one message.

use crate::jobs::{self, Sorted, Zone};
use crate::projects::Screen;
use crate::state::AppState;
use rune::TextEdit;
use std::path::PathBuf;
use ai_video_core::{AssetKind, EditCommand, StylePack};

/// A way of editing, not only a look: `look` names the built-in style pack it is drawn with, and
/// `direction` tells the agent how to cut.
pub struct Recipe {
    pub name: &'static str,
    pub look: &'static str,
    pub blurb: &'static str,
    pub direction: &'static str,
}

pub const RECIPES: [Recipe; 8] = [
    Recipe {
        name: "Talking head",
        look: "Clean",
        blurb: "Pauses cut, clear captions, gentle zooms",
        direction: "One person talking to camera. Cut every pause, filler word and repeated take. Keep the speaker on screen; use b-roll only to cover a jump cut or show what is being named. Alternate between normal framing and a slight scale-up on important lines. Captions on throughout.",
    },
    Recipe {
        name: "Fast and punchy",
        look: "Punchy",
        blurb: "Something new every second or two",
        direction: "High energy. Something changes every 1 to 2 seconds: a cut, a punch-in, b-roll or a title. Open on the single strongest line. Big short captions, two or three titles that hit key words, music clearly present under the voice.",
    },
    Recipe {
        name: "Documentary",
        look: "Editorial",
        blurb: "B-roll leads, voice carries the story",
        direction: "Let the voice carry the story while b-roll shows it: aim for b-roll over half of the running time, each shot 3 to 5 seconds with a slow zoom or pan. Keep natural breaths. A quiet title at the start, crossfades only between chapters, soft music.",
    },
    Recipe {
        name: "Vlog",
        look: "Warm",
        blurb: "Relaxed, warm and in order",
        direction: "Keep the day in order and the mood relaxed. Mix talking with moments that have their own natural sound. Shots 2 to 4 seconds, light music that rises when nobody speaks, small place or time titles.",
    },
    Recipe {
        name: "Tutorial",
        look: "Minimal",
        blurb: "Numbered steps with time to follow",
        direction: "Teach clearly. Start with the result, then a short numbered title for each step. Hold screens and close-ups long enough to read. Cut hesitation but not the explanation. No flashy transitions; music very low or none.",
    },
    Recipe {
        name: "Podcast clip",
        look: "Bold",
        blurb: "One strong moment, every word on screen",
        direction: "Find the one most surprising or useful moment and build the whole clip around it, starting mid-thought if that is stronger. Frame the speaker large. Bold captions for every word, one hook title for the first 2 seconds, no b-roll unless it is essential.",
    },
    Recipe {
        name: "Playful",
        look: "Playful",
        blurb: "Bouncy text, bright and quick",
        direction: "Light and funny. Quick cuts on reactions, punch-ins on punchlines, a short pause before a joke lands. Bright bouncy titles that comment on what happens. Upbeat music.",
    },
    Recipe {
        name: "Dramatic",
        look: "Noir",
        blurb: "Slow build, dark and cinematic",
        direction: "Build tension. Start with a quiet, striking shot and one line. Slow zooms, longer holds, then faster cuts toward the end. Few words on screen. Low music that grows; let silence work before the key line.",
    },
];

pub const LENGTHS: [Option<u32>; 5] = [None, Some(15), Some(30), Some(60), Some(90)];

#[derive(Default)]
pub struct Brief {
    /// The start screen stays up while things are added to it.
    pub open: bool,
    /// Index into [`RECIPES`].
    pub recipe: Option<usize>,
    /// Seconds; None lets the AI judge.
    pub length: Option<u32>,
    pub about: TextEdit,
    /// Footage to cut away to, not the main story.
    pub broll: Vec<PathBuf>,
    /// Files and folders still being looked at.
    pub reading: usize,
    pub hover: Option<Zone>,
}

impl AppState {
    /// Whether the start screen shows instead of the timeline.
    pub fn starting(&self) -> bool {
        !self.settings.by_hand && (self.brief.open || (self.is_empty() && self.messages.is_empty()))
    }

    /// Files or folders dropped on part of the start screen, or anywhere else.
    pub fn add_files(&mut self, paths: &[PathBuf], zone: Zone) {
        if paths.is_empty() {
            return;
        }
        if self.screen != Screen::Editor {
            self.new_project();
        }
        let Some(sender) = self.jobs_sender() else { return };
        if self.starting() {
            self.brief.open = true;
        }
        self.brief.reading += 1;
        jobs::spawn_sort_files(sender, paths.to_vec(), zone);
    }

    pub fn files_sorted(&mut self, sorted: Sorted) {
        self.brief.reading = self.brief.reading.saturating_sub(1);
        let Some(sender) = self.jobs_sender() else { return };
        if sorted.is_empty() {
            self.push_toast("No videos, pictures, audio or fonts in there", true);
        }
        if sorted.left_out > 0 {
            self.push_toast(format!("That's a lot of files. Left out {}", sorted.left_out), true);
        }
        let place = self.brief.open || self.is_empty();
        for path in sorted.fonts {
            jobs::spawn_register_font(sender.clone(), path);
        }
        self.add_references(&sorted.references);
        self.probe(sorted.footage, place);
        self.brief.broll.extend(sorted.broll.iter().cloned());
        self.probe(sorted.broll, false);
    }

    /// Reads media into the library, and onto the timeline if `place`.
    pub fn probe(&mut self, mut paths: Vec<PathBuf>, place: bool) {
        let Some(sender) = self.jobs_sender() else { return };
        if self.brief.open {
            let assets = &self.history.project().assets;
            paths.retain(|p| !assets.iter().any(|a| a.path == *p));
        }
        if !paths.is_empty() {
            self.brief.reading += paths.len();
            jobs::spawn_probe(sender, paths, place);
        }
    }

    pub fn add_references(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if self.history.project().references.iter().any(|r| r.path.as_ref() == Some(path)) {
                continue;
            }
            let add = EditCommand::AddReference { path: Some(path.clone()), note: String::new() };
            let added = self.apply_edit("Add style reference", &[add]);
            if let Ok(Some(id)) = added.map(|out| out.first().and_then(|o| o.created.first()).cloned())
                && let Some(sender) = self.jobs_sender()
            {
                jobs::spawn_poster(sender, id, path.clone());
            }
        }
    }

    pub fn has_footage(&self) -> bool {
        self.history.project().assets.iter().any(|a| a.kind != AssetKind::Audio)
    }

    fn is_broll(&self, path: &PathBuf) -> bool {
        self.brief.broll.contains(path)
    }

    pub fn is_broll_asset(&self, id: &str) -> bool {
        self.history.project().asset(id).is_some_and(|a| self.is_broll(&a.path))
    }

    pub fn may_start(&self) -> bool {
        self.has_footage() && self.brief.reading == 0 && !self.agent_busy
    }

    /// "Edit my video".
    pub fn start_ai_edit(&mut self) {
        if !self.may_start() || !self.agent_ready() {
            return;
        }
        if let Some(recipe) = self.brief.recipe.map(|i| &RECIPES[i])
            && let Some(pack) = self.recipe_look(recipe).cloned()
            && self.apply_edit(&format!("Apply {} style", recipe.name), &[EditCommand::SetStyle { style: Box::new(pack) }]).is_err()
        {
            return;
        }
        let (asked, details) = self.brief_message();
        self.brief.open = false;
        self.send_message(&asked, &details);
    }

    pub fn recipe_look(&self, recipe: &Recipe) -> Option<&StylePack> {
        self.style_presets.iter().find(|p| p.name == recipe.look)
    }

    /// What the thread shows, and what the agent is told besides.
    pub fn brief_message(&self) -> (String, String) {
        let p = self.history.project();
        let recipe = self.brief.recipe.map(|i| &RECIPES[i]);
        let mut asked = match self.brief.length {
            Some(seconds) => format!("Edit my footage into a finished {seconds}-second video"),
            None => "Edit my footage into a finished video".to_string(),
        };
        if let Some(recipe) = recipe {
            asked.push_str(&format!(", {} style", recipe.name.to_lowercase()));
        }
        match p.references.len() {
            0 => {}
            1 => asked.push_str(", edited like my reference"),
            n => asked.push_str(&format!(", edited like my {n} references")),
        }
        asked.push('.');
        let about = self.brief.about.text.trim();
        if !about.is_empty() {
            asked.push_str(&format!("\n\n{about}"));
        }

        let mut details = vec!["Footage given as the main story is on the timeline in the order it was added. Look at what each clip is with `view_asset` and its transcript, then choose, reorder and cut freely.".to_string()];
        if let Some(recipe) = recipe {
            details.push(format!(
                "Editing style \"{}\": {} Its captions, titles and colours ({}) are already applied.",
                recipe.name, recipe.direction, recipe.look
            ));
        }
        if !p.references.is_empty() {
            let ids: Vec<&str> = p.references.iter().map(|r| r.id.as_str()).collect();
            details.push(format!(
                "Style references: {}. Call `view_reference` on each before cutting. Match what they have in common: how long shots last, how captions and titles look and where they sit, colour, how often it cuts away. Copy the way they are edited, never their words or subject.{}",
                ids.join(", "),
                if recipe.is_some() { " Where they disagree with the editing style above, follow the references." } else { "" }
            ));
        }
        let broll: Vec<String> =
            p.assets.iter().filter(|a| self.is_broll(&a.path)).map(|a| format!("{} ({})", a.id, a.name)).collect();
        if !broll.is_empty() {
            details.push(format!("B-roll, not on the timeline yet: {}.", broll.join(", ")));
        }
        details.push(match self.brief.length {
            Some(seconds) => format!("The finished video must be within 2 seconds of {seconds} s, unless there isn't enough good footage."),
            None => "Choose the length the material deserves.".to_string(),
        });
        details.push("Look at the footage first. If something that shapes the whole video is still open after that, such as which of several subjects it should be about, ask with `ask_user` before cutting.".to_string());
        (asked, details.join("\n"))
    }
}
