//! How one person likes their videos: the look of one they were happy with, how it was cut, and
//! what they asked for along the way. Kept to start the next video from.
use crate::edit::{EditError, check_style_pack};
use crate::layout::Layout;
use crate::model::*;
use crate::style::StylePack;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_LESSONS: usize = 20;
/// In characters.
pub const MAX_LESSON: usize = 300;
pub const MAX_STYLE_NAME: usize = 60;
const MAX_FONTS: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MyStyle {
    #[serde(default)]
    pub name: String,
    pub pack: StylePack,
    #[serde(default)]
    pub pace: Pace,
    /// "Keep the music quieter". The newest last.
    #[serde(default)]
    pub lessons: Vec<String>,
}

/// How a video was cut. What was used is counted by the name it has in a project file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    pub width: u32,
    pub height: u32,
    pub captions: bool,
    pub shots: u32,
    /// Seconds.
    pub average_shot: f64,
    pub cuts_per_minute: f64,
    pub transitions: BTreeMap<String, u32>,
    pub effects: BTreeMap<String, u32>,
    pub motions: BTreeMap<String, u32>,
    /// The share of the time, 0..=1, the main picture is in each place.
    pub layouts: BTreeMap<String, f64>,
}

impl Pace {
    pub fn of(p: &Project) -> Self {
        let mut pace = Self { width: p.canvas.width, height: p.canvas.height, captions: p.captions.enabled, ..Self::default() };
        for track in p.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden) {
            for (i, clip) in track.clips.iter().enumerate() {
                let before = i.checked_sub(1).and_then(|i| track.clips.get(i));
                if let Some(transition) = clip.transition.filter(|_| clip.transition_reach(before).is_some()) {
                    *pace.transitions.entry(name_of(&transition.kind)).or_default() += 1;
                }
                for effect in &clip.effects {
                    *pace.effects.entry(name_of(&effect.kind)).or_default() += 1;
                }
                if clip.motion != Motion::None {
                    *pace.motions.entry(name_of(&clip.motion)).or_default() += 1;
                }
            }
        }
        let clips = p.main_track().map_or(&[][..], |i| &p.tracks[i].clips);
        let frames: Frame = clips.iter().map(|c| c.duration).sum();
        if frames <= 0 || p.canvas.fps == 0 {
            return pace;
        }
        let cuts = clips.windows(2).filter(|pair| !goes_on(p, &pair[0], &pair[1])).count() as u32;
        let seconds = p.seconds(frames);
        pace.shots = cuts + 1;
        pace.average_shot = seconds / f64::from(pace.shots);
        pace.cuts_per_minute = f64::from(cuts) * 60.0 / seconds;
        for clip in clips {
            if let Some(layout) = Layout::of(&p.canvas, &clip.transform) {
                *pace.layouts.entry(name_of(&layout)).or_default() += clip.duration as f64 / frames as f64;
            }
        }
        pace
    }

    /// Drops what a damaged file may have in it.
    fn cleaned(mut self) -> Self {
        let sane = |v: f64| if v.is_finite() { v.clamp(0.0, 1e6) } else { 0.0 };
        (self.average_shot, self.cuts_per_minute) = (sane(self.average_shot), sane(self.cuts_per_minute));
        self.transitions.retain(|name, _| is_known::<TransitionKind>(name));
        self.effects.retain(|name, _| is_known::<EffectKind>(name));
        self.motions.retain(|name, _| is_known::<Motion>(name));
        self.layouts.retain(|name, share| is_known::<Layout>(name) && (0.0..=1.001).contains(share));
        self
    }

    fn shape(&self) -> String {
        let (w, h) = (self.width, self.height);
        let word = match w.cmp(&h) {
            std::cmp::Ordering::Less => "upright",
            std::cmp::Ordering::Equal => "square",
            std::cmp::Ordering::Greater => "wide",
        };
        let known = [(9, 16), (4, 5), (16, 9)].into_iter().find(|(a, b)| u64::from(w) * b == u64::from(h) * a);
        known.map_or(word.to_string(), |(a, b)| format!("{word} {a}:{b}"))
    }
}

impl MyStyle {
    pub fn of(name: &str, project: &Project, lessons: &[String]) -> Result<Self, EditError> {
        Self { name: name.into(), pack: project.style.clone(), pace: Pace::of(project), lessons: lessons.to_vec() }.checked()
    }

    /// Within the limits, or why it can't be used. Everything from a file goes through here.
    pub fn checked(mut self) -> Result<Self, EditError> {
        check_style_pack(&self.pack)?;
        self.name = style_name(&self.name);
        self.pack.name = self.name.clone();
        self.pack.font_files.retain(|f| !f.as_os_str().is_empty());
        self.pack.font_files.truncate(MAX_FONTS);
        self.pace = self.pace.cleaned();
        let lessons = std::mem::take(&mut self.lessons);
        self.learn(&lessons);
        Ok(self)
    }

    /// Adds what isn't known yet. When there are too many, the oldest go.
    pub fn learn(&mut self, lessons: &[String]) {
        for lesson in lessons {
            let lesson = one_line(lesson, MAX_LESSON);
            if !lesson.is_empty() && !self.lessons.iter().any(|known| gist(known) == gist(&lesson)) {
                self.lessons.push(lesson);
            }
        }
        self.lessons.drain(..self.lessons.len().saturating_sub(MAX_LESSONS));
    }

    /// The same style as `older`, saved again: its lessons stay.
    pub fn replacing(mut self, older: &Self) -> Self {
        let newer = std::mem::replace(&mut self.lessons, older.lessons.clone());
        self.learn(&newer);
        self
    }

    /// Its look for `project`, which keeps the fonts added to it.
    pub fn pack_for(&self, project: &Project) -> StylePack {
        let mut pack = self.pack.clone();
        for font in &project.style.font_files {
            if !pack.font_files.contains(font) {
                pack.font_files.push(font.clone());
            }
        }
        pack
    }

    /// The look and the pace in plain words. The lessons are apart from it.
    pub fn summary(&self) -> String {
        let (pack, pace) = (&self.pack, &self.pace);
        let mut said = Vec::new();
        if pace.width > 0 && pace.height > 0 {
            said.push(format!("The video was {}, with captions {}.", pace.shape(), if pace.captions { "on" } else { "off" }));
        }
        said.push(format!(
            "Captions are in {}, titles in {}, the accent colour is {}, and music plays at {:.0}%.",
            one_line(&pack.caption.font, MAX_STYLE_NAME),
            one_line(&pack.title.font, MAX_STYLE_NAME),
            pack.accent.hex(),
            pack.music_volume * 100.0
        ));
        if pack.grade.saturation < -0.7 {
            said.push("It is black and white on purpose.".into());
        }
        if pace.shots > 1 {
            said.push(format!("A shot lasts {:.1} s on average, with {:.0} cuts a minute.", pace.average_shot, pace.cuts_per_minute));
        }
        if !pace.transitions.is_empty() {
            said.push(format!("Transitions: {}.", counts(&pace.transitions)));
        } else if pace.shots > 1 {
            said.push("Only plain cuts, no transitions.".into());
        }
        if !pace.effects.is_empty() {
            said.push(format!("Effects: {}.", counts(&pace.effects)));
        }
        if !pace.motions.is_empty() {
            said.push(format!("Camera moves: {}.", counts(&pace.motions)));
        }
        let mut places: Vec<_> = pace.layouts.iter().filter(|(_, share)| **share >= 0.01).collect();
        places.sort_by(|a, b| b.1.total_cmp(a.1));
        if places.iter().any(|(name, _)| *name != "full") {
            let places: Vec<String> = places.iter().map(|(name, share)| format!("{} {:.0}%", name.replace('_', " "), *share * 100.0)).collect();
            said.push(format!("Where the main picture is, by time: {}.", places.join(", ")));
        }
        said.join(" ")
    }
}

/// A name to save a style by.
pub fn style_name(typed: &str) -> String {
    let name = one_line(typed, MAX_STYLE_NAME);
    if name.is_empty() { "My style".into() } else { name }
}

fn one_line(text: &str, most: usize) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
    let line: String = words.collect::<Vec<_>>().join(" ").chars().take(most).collect();
    line.trim_end().to_string()
}

/// What tells two lessons apart: not capitals, nor a full stop.
fn gist(lesson: &str) -> String {
    lesson.trim_end_matches(['.', '!', '।']).to_lowercase()
}

/// Whether `b` only carries on with the footage of `a`. A shot is split to change its place or
/// give a piece of it an effect, and that isn't a cut.
fn goes_on(p: &Project, a: &Clip, b: &Clip) -> bool {
    let (ClipContent::Media { asset: x, speed, .. }, ClipContent::Media { asset: y, source_in, speed: then, .. }) = (&a.content, &b.content) else {
        return false;
    };
    let frame = 1.5 / f64::from(p.canvas.fps.max(1)) * f64::from(speed.max(1.0));
    x == y && speed == then && b.transition.is_none() && a.end() == b.start && p.source_time(a, a.end()).is_some_and(|end| (end - source_in).abs() < frame)
}

fn name_of(kind: &impl Serialize) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn is_known<T: DeserializeOwned>(name: &str) -> bool {
    serde_json::from_value::<T>(name.into()).is_ok()
}

/// "whip 3, zoom 1", the most used first.
fn counts(used: &BTreeMap<String, u32>) -> String {
    let mut used: Vec<_> = used.iter().collect();
    used.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    used.iter().map(|(name, n)| format!("{} {n}", name.replace('_', " "))).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::EditCommand;
    use crate::history::History;

    fn lessons(said: &[&str]) -> Vec<String> {
        said.iter().map(|s| s.to_string()).collect()
    }

    /// Two shots of 4 s from different places in one file.
    fn cut_video() -> History {
        let asset: Asset = serde_json::from_value(serde_json::json!({
            "id": "", "path": "/a.mp4", "name": "a", "kind": "video", "duration": 60.0, "width": 1080, "height": 1920, "fps": 30.0, "has_audio": true
        }))
        .unwrap();
        let mut h = History::new(Project::default());
        let id = h.apply("Add", &[EditCommand::AddAsset { asset }]).unwrap()[0].created[0].clone();
        for from in [0.0, 20.0] {
            h.apply("Add", &[EditCommand::AddClip { asset: id.clone(), track: None, at: None, source_in: from, source_out: Some(from + 4.0), fit: None }]).unwrap();
        }
        h
    }

    #[test]
    fn the_pace_counts_cuts_and_not_splits() {
        let mut h = cut_video();
        let pace = Pace::of(h.project());
        assert_eq!((pace.shots, pace.average_shot, pace.cuts_per_minute), (2, 4.0, 7.5));
        assert_eq!(pace.layouts, BTreeMap::from([("full".to_string(), 1.0)]));

        let edits = serde_json::json!([{ "op": "set_layout", "layout": "bottom", "from": 60, "to": 120 }]);
        h.apply("Layout", &serde_json::from_value::<Vec<EditCommand>>(edits).unwrap()).unwrap();
        let second = h.project().track("v1").unwrap().clips.last().unwrap().id.clone();
        let edits = serde_json::json!([
            { "op": "set_transition", "clip": second, "transition": { "kind": "whip", "frames": 8 } },
            { "op": "set_effects", "clip": second, "effects": [{ "kind": "glow" }] },
            { "op": "update_clip", "clip": second, "motion": "punch_in" },
        ]);
        h.apply("More", &serde_json::from_value::<Vec<EditCommand>>(edits).unwrap()).unwrap();
        let pace = Pace::of(h.project());
        assert_eq!(pace.shots, 2, "moving to the bottom half is no cut");
        assert!((pace.layouts["bottom"] - 0.25).abs() < 1e-6, "{:?}", pace.layouts);
        assert_eq!((pace.transitions["whip"], pace.effects["glow"], pace.motions["punch_in"]), (1, 1, 1));

        let said = MyStyle::of("Mine", h.project(), &[]).unwrap().summary();
        for words in ["upright 9:16", "captions on", "4.0 s on average", "whip 1", "glow 1", "punch in 1", "bottom 25%"] {
            assert!(said.contains(words), "{words}: {said}");
        }
    }

    #[test]
    fn an_empty_project_has_a_look_but_no_pace() {
        let style = MyStyle::of(" ", &Project::default(), &[]).unwrap();
        assert_eq!((style.name.as_str(), style.pack.name.as_str(), style.pace.shots), ("My style", "My style", 0));
        assert!(!style.summary().contains("average"));
    }

    #[test]
    fn lessons_stay_short_few_and_different() {
        let mut style = MyStyle::of("Mine", &Project::default(), &lessons(&["No emojis", " no\nemojis. ", "", "Quieter music"])).unwrap();
        assert_eq!(style.lessons, ["No emojis", "Quieter music"]);
        style.learn(&["ह".repeat(1000)]);
        assert_eq!(style.lessons[2].chars().count(), MAX_LESSON);
        style.learn(&(0..MAX_LESSONS).map(|i| format!("Rule {i}")).collect::<Vec<_>>());
        assert_eq!((style.lessons.len(), style.lessons[0].as_str()), (MAX_LESSONS, "Rule 0"), "the oldest go");
    }

    #[test]
    fn saving_again_takes_the_new_look_and_keeps_the_lessons() {
        let older = MyStyle::of("Mine", &Project::default(), &lessons(&["No emojis"])).unwrap();
        let mut p = Project::default();
        p.style.caption.font = "Futura".into();
        let style = MyStyle::of("Mine", &p, &lessons(&["no emojis", "Big titles"])).unwrap().replacing(&older);
        assert_eq!(style.pack.caption.font, "Futura");
        assert_eq!(style.lessons, ["No emojis", "Big titles"]);
    }

    #[test]
    fn a_file_is_held_to_the_same_limits_as_an_edit() {
        let style = MyStyle::of("Mine", &Project::default(), &[]).unwrap();
        let mut json = serde_json::to_value(&style).unwrap();
        json["from_the_future"] = true.into();
        json["pace"]["transitions"] = serde_json::json!({ "teleport": 3, "whip": 1 });
        json["pace"]["average_shot"] = (-5.0).into();
        let read: MyStyle = serde_json::from_value(json.clone()).unwrap();
        let read = read.checked().unwrap();
        assert_eq!((read.pace.transitions.len(), read.pace.average_shot), (1, 0.0));

        json["pack"]["caption"]["size"] = 1e9.into();
        assert!(serde_json::from_value::<MyStyle>(json).unwrap().checked().is_err());
        assert!(serde_json::from_str::<MyStyle>("{}").is_err(), "not every file is a style");
    }

    #[test]
    fn the_project_keeps_its_own_fonts() {
        let mut p = Project::default();
        p.style.font_files = vec!["/mine.ttf".into()];
        let style = MyStyle::of("Mine", &p, &[]).unwrap();
        p.style.font_files = vec!["/other.ttf".into(), "/mine.ttf".into()];
        assert_eq!(style.pack_for(&p).font_files, [std::path::PathBuf::from("/mine.ttf"), "/other.ttf".into()]);
    }
}
