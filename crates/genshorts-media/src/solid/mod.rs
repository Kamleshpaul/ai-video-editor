//! 3D scenes: a list of solid things, written as JSON, drawn afresh for each frame. Letters and
//! any SVG pushed out into depth, boxes, balls, phones and cards with pictures on them, each with
//! the way it comes in, moves and leaves.
//!
//! The shorter side of the picture is 10 units at the middle of the scene. x goes right, y up, z
//! towards the viewer.
mod light;
mod math;
mod shape;

use crate::graphic::{MOST_TEXT, options_with};
use crate::moving::{Drawing, Moment, counting};
use crate::{MediaError, Result, ThumbImage};
use light::{Finish, Piece, Skin, View, linear};
use math::*;
use resvg::usvg;
use serde::Deserialize;
use shape::{Loop, Mesh};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The extension of a scene's file.
pub const KIND: &str = "scene3d";
/// More than this is a mistake, and too slow to play.
const MOST_FACES: usize = 400_000;
const MOST_THINGS: usize = 300;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    /// Pixels; the shape of the picture.
    #[serde(default = "square")]
    size: [f32; 2],
    #[serde(default)]
    camera: Camera,
    /// Soft shadows on the ground below everything.
    #[serde(default)]
    floor: bool,
    things: Vec<Thing>,
}

fn square() -> [f32; 2] {
    [1080.0, 1080.0]
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Camera {
    /// Looking up or down at the scene, and round it, in degrees.
    turn: [f32; 2],
    zoom: Option<f32>,
    /// What is in the middle of the picture.
    look: V3,
    #[serde(rename = "loop")]
    again: Option<String>,
    moves: Vec<Move>,
}

/// From wherever it is to somewhere else.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Move {
    start: f32,
    seconds: Option<f32>,
    at: Option<V3>,
    turn: Option<Vec<f32>>,
    scale: Option<Numbers>,
    zoom: Option<f32>,
    look: Option<V3>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Numbers {
    One(f32),
    Many(Vec<f32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    Text,
    Svg,
    Box,
    Ball,
    Cylinder,
    Cone,
    Ring,
    Card,
    Phone,
    Group,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Thing {
    shape: Shape,
    text: Option<String>,
    font: Option<String>,
    weight: Option<u32>,
    svg: Option<String>,
    /// A file beside the scene.
    picture: Option<String>,
    size: Option<Numbers>,
    depth: Option<f32>,
    round: Option<f32>,
    color: Option<String>,
    side_color: Option<String>,
    #[serde(default)]
    finish: Option<Finish>,
    #[serde(default)]
    at: V3,
    #[serde(default)]
    turn: V3,
    #[serde(default)]
    scale: Option<Numbers>,
    #[serde(rename = "in")]
    enter: Option<String>,
    out: Option<String>,
    #[serde(rename = "loop")]
    again: Option<String>,
    #[serde(default)]
    each: f32,
    #[serde(default)]
    moves: Vec<Move>,
    #[serde(default)]
    things: Vec<Thing>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Pop,
    Spin,
    Flip,
    Drop,
    Rise,
    Left,
    Right,
    Fly,
    Grow,
    Count,
}

const WAYS: [(&str, Way); 10] = [
    ("pop", Way::Pop),
    ("spin", Way::Spin),
    ("flip", Way::Flip),
    ("drop", Way::Drop),
    ("rise", Way::Rise),
    ("left", Way::Left),
    ("right", Way::Right),
    ("fly", Way::Fly),
    ("grow", Way::Grow),
    ("count", Way::Count),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Again {
    Spin,
    Sway,
    Float,
    Tumble,
    Pulse,
}

const AGAIN: [(&str, Again); 5] = [("spin", Again::Spin), ("sway", Again::Sway), ("float", Again::Float), ("tumble", Again::Tumble), ("pulse", Again::Pulse)];

#[derive(Clone, Copy, Debug)]
struct Timed<T> {
    way: T,
    start: f32,
    lasts: f32,
}

/// What a surface shows besides its colour.
enum Print {
    Still(Skin),
    Moving(Box<Drawing>),
}

/// One part of a thing: the whole of it, or a letter.
struct Part {
    mesh: Arc<Mesh>,
    colour: [f32; 3],
    finish: Finish,
    print: Option<Arc<Print>>,
    /// Which letter; parts with the same one move as one.
    letter: usize,
}

struct Built {
    parts: Vec<Part>,
    /// The middle of each letter, which it turns about.
    middles: Vec<V3>,
    /// The foot, which it grows from.
    foot: f32,
    enter: Option<Timed<Way>>,
    leave: Option<Timed<Way>>,
    again: Option<Timed<Again>>,
    each: f32,
    pose: Rest,
    moves: Vec<Move>,
    things: Vec<Built>,
    /// Text that counts, and how to write it.
    counts: Option<(String, Lettering)>,
}

#[derive(Clone)]
struct Lettering {
    font: String,
    weight: u32,
    size: f32,
    depth: f32,
    bevel: f32,
    front: [f32; 3],
    side: [f32; 3],
    finish: Finish,
    fonts: Vec<PathBuf>,
}

/// Where a thing is when nothing moves it.
#[derive(Clone, Copy)]
struct Rest {
    at: V3,
    turn: V3,
    scale: V3,
}

/// By which thing, and what it says.
type Counted = HashMap<(usize, String), Arc<Vec<Part>>>;
/// A part where it is at some moment, with its colour, finish and picture.
type Put = (Arc<Mesh>, Pose, [f32; 3], Finish, Option<Arc<Print>>);

pub(crate) struct Scene {
    size: (f32, f32),
    camera: Camera,
    camera_again: Option<Timed<Again>>,
    floor: Option<f32>,
    things: Vec<Built>,
    pub settled: f64,
    pub moves: bool,
    /// Numbers on their way up, already pushed out.
    counted: Mutex<Counted>,
}

fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(MediaError::Message(why.into()))
}

fn checked(what: &str, values: &[f32], most: f32) -> Result<()> {
    if values.iter().any(|v| !v.is_finite() || v.abs() > most) {
        return fail(format!("{what} has a number that is too large: {values:?}. {most} is the most."));
    }
    Ok(())
}

fn colour(text: &str) -> Result<[f32; 3]> {
    let Some(c) = genshorts_core::Rgba::parse(text) else { return fail(format!("{text:?} is not a colour; write it like \"#FFD60A\".")) };
    Ok([c.r, c.g, c.b].map(linear))
}

fn timed<T: Copy>(what: &str, text: &Option<String>, all: &[(&str, T)], leaving: bool, usual: f32) -> Result<Option<Timed<T>>> {
    let Some(text) = text else { return Ok(None) };
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or("");
    let Some((_, way)) = all.iter().find(|w| w.0 == name) else {
        let known: Vec<&str> = all.iter().map(|w| w.0).collect();
        return fail(format!("{what} {name:?} isn't known; there are: {}.", known.join(", ")));
    };
    let mut numbers = Vec::new();
    for w in words {
        match w.trim_end_matches('s').parse::<f32>() {
            Ok(v) if v.is_finite() && (0.0..=3600.0).contains(&v) => numbers.push(v),
            _ => return fail(format!("{what} {text:?}: {w:?} is not a number of seconds.")),
        }
    }
    let (start, lasts) = match (numbers.as_slice(), leaving) {
        ([], _) => (0.0, usual),
        ([a], true) => (0.0, *a),
        ([a], false) => (*a, usual),
        ([a, b], false) => (*a, *b),
        _ => return fail(format!("{what} {text:?} has too many numbers.")),
    };
    Ok(Some(Timed { way: *way, start, lasts: lasts.max(0.01) }))
}

impl Scene {
    /// *Blocking.* `folder` is where the pictures it names are.
    pub fn read(text: &str, folder: &Path, fonts: &[PathBuf]) -> Result<Self> {
        if text.len() > MOST_TEXT {
            return fail(format!("The scene is {} KB; {} KB is the most.", text.len() / 1024, MOST_TEXT / 1024));
        }
        let w: Written = match serde_json::from_str(text) {
            Ok(w) => w,
            Err(e) => return fail(format!("That scene can't be read: {e}")),
        };
        if w.size.iter().any(|s| !(16.0..=3840.0).contains(s)) {
            return fail("The scene's size must be between 16 and 3840 pixels.");
        }
        let mut count = 0;
        let wide = 10.0 * w.size[0] / w.size[0].min(w.size[1]);
        let things = w.things.iter().map(|t| build(t, &Place { folder, fonts, wide }, &mut count, 0)).collect::<Result<Vec<_>>>()?;
        if things.is_empty() {
            return fail("The scene has no things in it.");
        }
        checked("camera", &[w.camera.turn[0], w.camera.turn[1], w.camera.look[0], w.camera.look[1], w.camera.look[2]], 3600.0)?;
        if let Some(z) = w.camera.zoom {
            zoom(z)?;
        }
        check_moves(&w.camera.moves, true)?;
        let camera_again = timed("camera loop", &w.camera.again, &AGAIN, true, 6.0)?;
        let ends = |m: &[Move]| m.iter().map(|m| m.start + m.seconds.unwrap_or(0.6)).fold(0.0, f32::max);
        let settled = things.iter().map(Built::settled).fold(ends(&w.camera.moves), f32::max);
        let moves = settled > 0.0 || camera_again.is_some() || things.iter().any(Built::moves);
        let mut scene = Self {
            size: (w.size[0], w.size[1]),
            camera: w.camera,
            camera_again,
            floor: None,
            things,
            settled: f64::from(settled),
            moves,
            counted: Mutex::default(),
        };
        let parts = scene.parts(Moment { at: scene.settled, left: None });
        let faces: usize = parts.iter().map(|p| p.0.faces.len()).sum();
        if faces > MOST_FACES {
            return fail("The scene is too detailed to play. Use fewer or simpler shapes.");
        }
        if w.floor {
            let low = parts.iter().flat_map(|(m, pose, ..)| m.corners.iter().map(|c| pose.point(c.at)[1])).fold(f32::MAX, f32::min);
            scene.floor = Some(low - 0.02).filter(|l| l.is_finite());
        }
        Ok(scene)
    }

    pub fn size(&self) -> (f64, f64) {
        (f64::from(self.size.0), f64::from(self.size.1))
    }

    /// The same number again only when nothing looks different.
    pub fn looks(&self, moment: Moment) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        let moving = |b: &Built| b.any_print(&|p| matches!(p, Print::Moving(_)));
        if self.things.iter().any(moving) {
            moment.at.to_bits().hash(&mut hash);
        }
        let (eye, zoom) = self.eye(moment.at as f32);
        let mut pose = |p: &Pose| [p.x, p.y, p.z, p.at].iter().flatten().for_each(|v| v.to_bits().hash(&mut hash));
        pose(&eye);
        for (_, p, ..) in self.parts(moment) {
            pose(&p);
        }
        zoom.to_bits().hash(&mut hash);
        for b in &self.things {
            b.each_count(moment, &mut |text, _| text.hash(&mut hash));
        }
        hash.finish()
    }

    /// Where the eye is, and how large things look.
    fn eye(&self, t: f32) -> (Pose, f32) {
        let c = &self.camera;
        let (mut turn, mut zoom, mut look) = (c.turn, c.zoom.unwrap_or(1.0), c.look);
        for m in &c.moves {
            let k = part(t, m);
            if let Some(to) = m.turn.as_deref() {
                for (i, v) in turn.iter_mut().enumerate() {
                    *v += (to.get(i).copied().unwrap_or(*v) - *v) * k;
                }
            }
            if let Some(to) = m.zoom {
                zoom += (to - zoom) * k;
            }
            if let Some(to) = m.look {
                look = std::array::from_fn(|i| look[i] + (to[i] - look[i]) * k);
            }
        }
        if let Some(a) = self.camera_again {
            let round = t / a.lasts;
            let wave = (round * std::f32::consts::TAU).sin();
            match a.way {
                Again::Spin => turn[1] += round.fract() * 360.0,
                Again::Sway => turn[1] += 14.0 * wave,
                Again::Float => look[1] += 0.2 * wave,
                Again::Tumble => turn = [turn[0] + 8.0 * (round * std::f32::consts::TAU).cos(), turn[1] + 14.0 * wave],
                Again::Pulse => zoom *= 1.0 + 0.04 * wave,
            }
        }
        // Going round to the right is turning the world to the left.
        let far = 5.0 / 15f32.to_radians().tan() / zoom;
        let world = Pose::turned([turn[0], 0.0, 0.0]).of(&Pose::turned([0.0, -turn[1], 0.0])).of(&Pose::at(times(look, -1.0)));
        (Pose::at([0.0, 0.0, -far]).of(&world), zoom)
    }

    fn parts(&self, moment: Moment) -> Vec<Put> {
        let mut out = Vec::new();
        for (i, b) in self.things.iter().enumerate() {
            self.put(b, i, moment, Pose::STILL, &mut out);
        }
        out
    }

    fn put(&self, b: &Built, key: usize, moment: Moment, within: Pose, out: &mut Vec<Put>) {
        let t = moment.at as f32;
        let whole = within.of(&b.rest(t));
        let counted = b.counting(moment).map(|text| self.counted(key, text, b));
        let parts = counted.as_ref().map_or(&b.parts[..], |p| &p[..]);
        // Letters move one by one about their own middles, everything else as one.
        let poses: Vec<Option<Pose>> = (0..b.middles.len().max(1))
            .map(|i| {
                let middle = if b.middles.len() > 1 && b.each > 0.0 { b.middles[i] } else { [0.0; 3] };
                let come = b.coming(t, moment.left.map(|l| l as f32), i as f32 * b.each)?;
                Some(whole.of(&Pose::at(middle)).of(&come).of(&Pose::at(times(middle, -1.0))))
            })
            .collect();
        for p in parts {
            let pose = poses.get(p.letter).or(poses.first()).copied().flatten();
            if let Some(pose) = pose.filter(|p| !p.is_nothing()) {
                out.push((p.mesh.clone(), pose, p.colour, p.finish, p.print.clone()));
            }
        }
        for (i, inner) in b.things.iter().enumerate() {
            // A group's things come in one after another too.
            if let Some(come) = b.coming(t, moment.left.map(|l| l as f32), i as f32 * b.each) {
                let pose = if b.each > 0.0 {
                    let middle = b.things[i].pose.at;
                    whole.of(&Pose::at(middle)).of(&come).of(&Pose::at(times(middle, -1.0)))
                } else {
                    whole.of(&come)
                };
                if !pose.is_nothing() {
                    self.put(inner, key * 997 + i + 1, moment, pose, out);
                }
            }
        }
    }

    fn counted(&self, key: usize, text: String, b: &Built) -> Arc<Vec<Part>> {
        let at = (key, text);
        if let Some(there) = self.counted.lock().unwrap_or_else(|e| e.into_inner()).get(&at) {
            return there.clone();
        }
        let made = b.counts.as_ref().and_then(|(_, how)| lettered(&at.1, how).ok()).map(|(mut parts, _)| {
            parts.iter_mut().for_each(|p| p.letter = 0);
            parts
        });
        let made = Arc::new(made.unwrap_or_default());
        let mut all = self.counted.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() > 60 {
            all.clear();
        }
        all.insert(at, made.clone());
        made
    }

    /// *Blocking.* Its longer side `side` pixels, already darkened where it is see-through.
    pub fn draw(&self, moment: Moment, side: u32) -> Result<ThumbImage> {
        let k = side.clamp(16, 3840) as f32 / self.size.0.max(self.size.1);
        let (w, h) = ((self.size.0 * k).round().max(1.0) as usize, (self.size.1 * k).round().max(1.0) as usize);
        let (eye, _) = self.eye(moment.at as f32);
        let near = w.min(h) as f32 * 0.5 / 15f32.to_radians().tan();
        let parts = self.parts(moment);
        let mut live: Vec<Option<Skin>> = Vec::new();
        for p in &parts {
            live.push(match p.4.as_deref() {
                Some(Print::Moving(d)) => Some(Skin::new(&d.draw(moment, side.clamp(256, 1024))?)),
                _ => None,
            });
        }
        let pieces: Vec<Piece> = parts
            .iter()
            .zip(&live)
            .map(|((mesh, pose, colour, finish, print), live)| Piece {
                mesh,
                pose: *pose,
                colour: *colour,
                finish: *finish,
                skin: live.as_ref().or(match print.as_deref() {
                    Some(Print::Still(s)) => Some(s),
                    _ => None,
                }),
            })
            .collect();
        Ok(light::draw(&View { width: w, height: h, eye, near, floor: self.floor }, &pieces))
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t.powi(3) } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 }
}

fn landing(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Goes a little too far, and comes back.
fn springy(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.4 * u.powi(3) + 1.4 * u.powi(2)
}

fn bouncing(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) * 2.75;
    let b = |t: f32, up: f32| t * t + up;
    if t < 1.0 { b(t, 0.0) } else if t < 2.0 { b(t - 1.5, 0.75) } else if t < 2.5 { b(t - 2.25, 0.9375) } else { b(t - 2.625, 0.984_375) }
}

fn part(t: f32, m: &Move) -> f32 {
    smooth((t - m.start) / m.seconds.unwrap_or(0.6).max(0.01))
}

fn zoom(z: f32) -> Result<()> {
    if (0.1..=10.0).contains(&z) { Ok(()) } else { fail("zoom must be between 0.1 and 10.") }
}

fn check_moves(moves: &[Move], camera: bool) -> Result<()> {
    for m in moves {
        checked("a move", &[m.start, m.seconds.unwrap_or(0.0)], 3600.0)?;
        checked("a move", m.turn.as_deref().unwrap_or(&[]), 36_000.0)?;
        checked("a move", m.at.as_ref().or(m.look.as_ref()).map_or(&[][..], |v| &v[..]), 1000.0)?;
        if m.start < 0.0 || m.seconds.is_some_and(|s| s < 0.0) {
            return fail("A move can't start or last less than 0 seconds.");
        }
        if camera && (m.at.is_some() || m.scale.is_some()) {
            return fail("The camera moves with turn, zoom and look, not at or scale.");
        }
        if !camera && (m.zoom.is_some() || m.look.is_some()) {
            return fail("zoom and look are for the camera's moves; a thing has at, turn and scale.");
        }
        if let Some(z) = m.zoom {
            zoom(z)?;
        }
        if let Some(s) = &m.scale {
            three("scale", s)?;
        }
    }
    Ok(())
}

fn three(what: &str, n: &Numbers) -> Result<V3> {
    let v = match n {
        Numbers::One(v) => [*v; 3],
        Numbers::Many(v) => match v.as_slice() {
            [a, b, c] => [*a, *b, *c],
            _ => return fail(format!("{what} takes one number, or three.")),
        },
    };
    checked(what, &v, 100.0)?;
    Ok(v)
}

/// The numbers of a size, the later ones as usual when left out.
fn sizes<const N: usize>(what: Shape, size: &Option<Numbers>, usual: [f32; N]) -> Result<[f32; N]> {
    let given: Vec<f32> = match size {
        None => return Ok(usual),
        // One number makes everything that much larger.
        Some(Numbers::One(v)) => usual.iter().map(|u| u * v / usual[0]).collect(),
        Some(Numbers::Many(v)) if v.len() == N => v.clone(),
        Some(Numbers::Many(v)) => return fail(format!("{what:?} takes a size of 1 or {N} numbers, not {}.", v.len())),
    };
    if given.iter().any(|v| !(0.001..=200.0).contains(v)) {
        return fail(format!("{what:?}: every size must be between 0.001 and 200 units; the picture is 10 across."));
    }
    let mut out = usual;
    out.copy_from_slice(&given);
    Ok(out)
}

/// What is the same for everything in a scene.
struct Place<'a> {
    folder: &'a Path,
    fonts: &'a [PathBuf],
    /// How many units go across the picture.
    wide: f32,
}

fn build(t: &Thing, place: &Place, count: &mut usize, deep: usize) -> Result<Built> {
    let Place { folder, fonts, wide } = *place;
    *count += 1;
    if *count > MOST_THINGS || deep > 8 {
        return fail(format!("That is too much for one scene: at most {MOST_THINGS} things, groups 8 deep."));
    }
    checked("at", &t.at, 1000.0)?;
    checked("turn", &t.turn, 36_000.0)?;
    checked("each", &[t.each], 60.0)?;
    check_moves(&t.moves, false)?;
    let enter = timed("in", &t.enter, &WAYS, false, 0.8)?;
    let leave = timed("out", &t.out, &WAYS, true, 0.4)?;
    let again = timed("loop", &t.again, &AGAIN, true, 4.0)?;
    let pose = Rest { at: t.at, turn: t.turn, scale: t.scale.as_ref().map_or(Ok([1.0; 3]), |s| three("scale", s))? };
    let finish = t.finish.unwrap_or_default();
    let given = t.color.as_deref().map(colour).transpose()?;
    let front = given.unwrap_or([0.9, 0.9, 0.92]);
    let darker = |c: [f32; 3], k: f32| c.map(|v| v * k);
    let side = t.side_color.as_deref().map(colour).transpose()?.unwrap_or(if finish == Finish::Flat { darker(front, 0.45) } else { front });
    if t.shape != Shape::Group && !t.things.is_empty() {
        return fail("Only a group has things in it.");
    }
    if t.depth.is_some_and(|d| !(0.001..=50.0).contains(&d)) || t.round.is_some_and(|r| !(0.0..=50.0).contains(&r)) {
        return fail("depth must be between 0.001 and 50, and round between 0 and 50.");
    }
    let print = print(t, folder, fonts)?;
    let one = |mesh: Mesh, colour, finish, print| Part { mesh: Arc::new(mesh), colour, finish, print, letter: 0 };
    let (mut parts, mut middles, mut counts) = (Vec::new(), Vec::new(), None);
    match t.shape {
        Shape::Group => {}
        Shape::Text => {
            let Some(text) = t.text.as_deref().map(str::trim).filter(|x| !x.is_empty()) else { return fail("A text needs its \"text\".") };
            let [size] = sizes(t.shape, &t.size, [2.0])?;
            let mut how = Lettering {
                font: t.font.clone().unwrap_or_default(),
                weight: t.weight.unwrap_or(800).clamp(100, 900),
                size,
                depth: t.depth.unwrap_or(size * 0.22),
                bevel: t.round.unwrap_or(size * 0.022),
                front,
                side,
                finish,
                fonts: fonts.to_vec(),
            };
            (parts, middles) = lettered(text, &how)?;
            let ends = parts.iter().map(|p| p.mesh.bounds()).fold((f32::MAX, f32::MIN), |(lo, hi), (a, b)| (lo.min(a[0]), hi.max(b[0])));
            let scale = pose.scale[0].abs().max(0.01);
            // Words wider than the picture are made to fit it.
            let k = wide * 0.92 / ((ends.1 - ends.0) * scale).max(1e-3);
            if k < 1.0 {
                (how.size, how.depth, how.bevel) = (how.size * k, how.depth * k, how.bevel * k);
                (parts, middles) = lettered(text, &how)?;
            }
            if enter.is_some_and(|e| e.way == Way::Count) {
                if counting(text, 0.5) == text {
                    return fail(format!("\"in\": \"count\" needs a number in the text, and {text:?} has none."));
                }
                counts = Some((text.to_string(), how));
            }
        }
        Shape::Svg => {
            let Some(svg) = t.svg.as_deref() else { return fail("A shape made of an SVG needs its \"svg\".") };
            let reading = options_with(fonts);
            let tree = match usvg::Tree::from_str(svg, &reading.options, &reading.resolvers()) {
                Ok(tree) => tree,
                Err(e) => return fail(format!("That SVG can't be read: {e}")),
            };
            let all = shape::outlines(&tree);
            let [size] = sizes(t.shape, &t.size, [4.0])?;
            let depth = t.depth.unwrap_or(size * 0.14);
            let (lo, hi) = span(all.iter().flat_map(|a| &a.0));
            let k = size / (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
            for (i, (loops, own)) in all.iter().enumerate() {
                let loops = placed(loops, [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], k);
                // What is drawn later stands out a little more, as it does on paper.
                let deep = depth + i as f32 * size * 0.012;
                let (face, sides) = shape::push_out(&loops, deep, t.round.unwrap_or(size * 0.012));
                let own = given.unwrap_or(own.map(linear));
                let side = t.side_color.as_deref().map(colour).transpose()?.unwrap_or(if finish == Finish::Flat { darker(own, 0.45) } else { own });
                let forward = (deep - depth) * 0.5;
                parts.push(one(face.moved([0.0, 0.0, forward]), own, finish, None));
                parts.push(one(sides.moved([0.0, 0.0, forward]), side, finish, None));
            }
            if parts.iter().all(|p| p.mesh.faces.is_empty()) {
                return fail("Nothing in that SVG has a fill, and only filled shapes can be made solid. Turn lines into thin filled shapes.");
            }
        }
        Shape::Box => {
            let [w, h, d] = sizes(t.shape, &t.size, [2.0, 2.0, 2.0])?;
            let r = t.round.unwrap_or(w.min(h).min(d) * 0.06).min(w.min(h).min(d) * 0.499);
            let (face, sides) = shape::push_out(&[shape::rounded(w, h, r)], d, r);
            parts.push(one(face, front, finish, print));
            parts.push(one(sides, side, finish, None));
        }
        Shape::Card => {
            let [w, h] = sizes(t.shape, &t.size, [6.0, 4.0])?;
            let d = t.depth.unwrap_or(0.14);
            let (face, sides) = shape::push_out(&[shape::rounded(w, h, t.round.unwrap_or(w.min(h) * 0.07))], d, d * 0.3);
            parts.push(one(covering(face, &print, w / h), front, if print.is_some() { screen(finish) } else { finish }, print));
            parts.push(one(sides, side, finish, None));
        }
        Shape::Phone => {
            let [h] = sizes(t.shape, &t.size, [7.0])?;
            let (w, d) = (h * 0.485, h * 0.05);
            let r = h * 0.075;
            let body = given.unwrap_or([0.05, 0.05, 0.06]);
            let (face, sides) = shape::push_out(&[shape::rounded(w, h, r)], d, d * 0.35);
            parts.push(one(face, [0.004; 3], Finish::Glossy, None));
            parts.push(one(sides, body, t.finish.unwrap_or(Finish::Metal), None));
            let edge = h * 0.018;
            let (sw, sh) = (w - edge * 2.0, h - edge * 2.0);
            let (glass, _) = shape::push_out(&[shape::rounded(sw, sh, r - edge)], 0.01, 0.0);
            let ink = if print.is_some() { [0.0; 3] } else { [0.03, 0.035, 0.05] };
            parts.push(one(covering(glass, &print, sw / sh).moved([0.0, 0.0, d / 2.0 + h * 0.0015]), ink, Finish::Flat, print));
            let (hole, _) = shape::push_out(&[shape::rounded(w * 0.28, h * 0.03, h * 0.015)], 0.01, 0.0);
            parts.push(one(hole.moved([0.0, h * 0.5 - edge - h * 0.032, d / 2.0 + h * 0.003]), [0.0; 3], Finish::Flat, None));
        }
        Shape::Ball => {
            let [across] = sizes(t.shape, &t.size, [2.0])?;
            parts.push(one(shape::ball(across * 0.5), front, finish, None));
        }
        Shape::Cylinder => {
            let [across, h] = sizes(t.shape, &t.size, [2.0, 2.0])?;
            parts.push(one(shape::drum(across / 2.0, across / 2.0, h, t.round.unwrap_or(across.min(h) * 0.05)), front, finish, None));
        }
        Shape::Cone => {
            let [across, h] = sizes(t.shape, &t.size, [2.0, 2.4])?;
            parts.push(one(shape::drum(across / 2.0, across * 0.02, h, t.round.unwrap_or(across * 0.03)), front, finish, None));
        }
        Shape::Ring => {
            let [across, thick] = sizes(t.shape, &t.size, [3.0, 0.7])?;
            parts.push(one(shape::ring(((across - thick) / 2.0).max(0.001), thick / 2.0), front, finish, None));
        }
    }
    let foot = parts.iter().map(|p| p.mesh.bounds().0[1]).fold(f32::MAX, f32::min);
    let things = t.things.iter().map(|t| build(t, place, count, deep + 1)).collect::<Result<Vec<_>>>()?;
    Ok(Built { parts, middles, foot: if foot == f32::MAX { 0.0 } else { foot }, enter, leave, again, each: t.each.max(0.0), pose, moves: t.moves.clone(), things, counts })
}

/// A picture is shown in its own colours unless the card is meant to shine.
fn screen(finish: Finish) -> Finish {
    if finish == Finish::Soft { Finish::Flat } else { finish }
}

fn print(t: &Thing, folder: &Path, fonts: &[PathBuf]) -> Result<Option<Arc<Print>>> {
    if !matches!(t.shape, Shape::Card | Shape::Phone | Shape::Box) {
        if t.picture.is_some() {
            return fail("Only a card, phone or box can have a picture on it.");
        }
        return Ok(None);
    }
    if let Some(svg) = &t.svg {
        let d = Drawing::read(svg, fonts)?;
        return Ok(Some(Arc::new(if d.moves {
            Print::Moving(Box::new(d))
        } else {
            Print::Still(Skin::new(&d.draw(Moment { at: 0.0, left: None }, 1400)?))
        })));
    }
    let Some(name) = t.picture.as_deref() else { return Ok(None) };
    // Only what lies beside the scene: it can't reach for other files.
    let Some(name) = Path::new(name).file_name().filter(|n| *n == name) else { return fail(format!("{name:?} is not the name of a picture beside the scene.")) };
    let img = crate::load_image(&folder.join(name), 1400)?;
    Ok(Some(Arc::new(Print::Still(Skin::new(&img)))))
}

/// Makes the picture fill a face of shape `wide`, cutting off what is too much.
fn covering(mut face: Mesh, print: &Option<Arc<Print>>, wide: f32) -> Mesh {
    let own = match print.as_deref() {
        None => return face,
        Some(Print::Still(s)) => s.shape(),
        Some(Print::Moving(d)) => (d.size().0 / d.size().1) as f32,
    };
    let (kx, ky) = if own > wide { (wide / own, 1.0) } else { (1.0, own / wide) };
    for v in &mut face.corners {
        v.uv = [0.5 + (v.uv[0] - 0.5) * kx, 0.5 + (v.uv[1] - 0.5) * ky];
    }
    face
}

fn span<'a>(loops: impl Iterator<Item = &'a Loop>) -> ([f32; 2], [f32; 2]) {
    loops.flatten().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
}

fn placed(loops: &[Loop], middle: [f32; 2], k: f32) -> Vec<Loop> {
    loops.iter().map(|l| l.iter().map(|p| [(p[0] - middle[0]) * k, (p[1] - middle[1]) * k]).collect()).collect()
}

/// Solid letters about the middle, and where each one's own middle is. Lines break at `\n`.
fn lettered(text: &str, how: &Lettering) -> Result<(Vec<Part>, Vec<V3>)> {
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let lines: Vec<String> = text.lines().enumerate().map(|(i, l)| format!(r#"<text x="0" y="{}" text-anchor="middle">{}</text>"#, i * 105, safe(l))).collect();
    let family = if how.font.is_empty() { String::new() } else { format!(r#" font-family="{}""#, safe(&how.font)) };
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-5000 -5000 10000 10000"><g font-size="100" font-weight="{}"{family}>{}</g></svg>"#, how.weight, lines.concat());
    let reading = options_with(&how.fonts);
    let tree = match usvg::Tree::from_str(&svg, &reading.options, &reading.resolvers()) {
        Ok(tree) => tree,
        Err(e) => return fail(format!("That text can't be made solid: {e}")),
    };
    // One set of outlines for each line.
    let lines: Vec<Vec<Loop>> = shape::outlines(&tree).into_iter().map(|(l, _)| l).collect();
    if lines.is_empty() {
        return fail(format!("{text:?} has nothing that can be made solid. Emoji can't."));
    }
    let (lo, hi) = span(lines.iter().flatten());
    // Capital letters are about 0.72 of the type size, and `size` is how tall those are.
    let k = how.size / 72.0;
    let middle = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let (mut parts, mut middles) = (Vec::new(), Vec::new());
    for line in lines {
        for letter in shape::letters(placed(&line, middle, k)) {
            let (lo, hi) = span(letter.iter());
            let (face, sides) = shape::push_out(&letter, how.depth, how.bevel);
            let n = middles.len();
            middles.push([(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, 0.0]);
            parts.push(Part { mesh: Arc::new(face), colour: how.front, finish: how.finish, print: None, letter: n });
            parts.push(Part { mesh: Arc::new(sides), colour: how.side, finish: how.finish, print: None, letter: n });
        }
    }
    Ok((parts, middles))
}

impl Built {
    fn any_print(&self, is: &dyn Fn(&Print) -> bool) -> bool {
        self.parts.iter().any(|p| p.print.as_deref().is_some_and(is)) || self.things.iter().any(|t| t.any_print(is))
    }

    fn moves(&self) -> bool {
        self.enter.is_some() || self.leave.is_some() || self.again.is_some() || !self.moves.is_empty() || self.any_print(&|p| matches!(p, Print::Moving(_))) || self.things.iter().any(Self::moves)
    }

    /// Seconds until everything is where it stays.
    fn settled(&self) -> f32 {
        let last = self.middles.len().max(self.things.len()).max(1) - 1;
        let come = self.enter.map_or(0.0, |e| e.start + e.lasts + last as f32 * self.each);
        let go = self.moves.iter().map(|m| m.start + m.seconds.unwrap_or(0.6)).fold(come, f32::max);
        let printed = self.parts.iter().filter_map(|p| match p.print.as_deref() {
            Some(Print::Moving(d)) => Some(d.settled as f32),
            _ => None,
        });
        printed.chain(self.things.iter().map(Self::settled)).fold(go, f32::max)
    }

    /// Where it is, but for how it comes in and leaves.
    fn rest(&self, t: f32) -> Pose {
        let Rest { mut at, mut turn, mut scale } = self.pose;
        for m in &self.moves {
            let k = part(t, m);
            let toward = |from: V3, to: V3| -> V3 { std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k) };
            if let Some(to) = m.at {
                at = toward(at, to);
            }
            if let Some(to) = m.turn.as_deref() {
                turn = toward(turn, std::array::from_fn(|i| to.get(i).copied().unwrap_or(turn[i])));
            }
            if let Some(Ok(to)) = m.scale.as_ref().map(|s| three("scale", s)) {
                scale = toward(scale, to);
            }
        }
        if let Some(a) = self.again {
            let round = t / a.lasts;
            let wave = (round * std::f32::consts::TAU).sin();
            match a.way {
                Again::Spin => turn[1] += round.fract() * 360.0,
                Again::Sway => turn[1] += 22.0 * wave,
                Again::Float => {
                    at[1] += 0.22 * wave;
                    turn[2] += 1.5 * (round * std::f32::consts::TAU).cos();
                }
                Again::Tumble => {
                    turn[0] += round.fract() * 360.0;
                    turn[1] += round.fract() * 360.0;
                }
                Again::Pulse => scale = times(scale, 1.0 + 0.06 * wave),
            }
        }
        Pose::at(at).of(&Pose::turned(turn)).of(&Pose::scaled(scale))
    }

    /// What coming in and leaving do to it. None while it isn't there.
    fn coming(&self, t: f32, left: Option<f32>, later: f32) -> Option<Pose> {
        let mut pose = Pose::STILL;
        if let Some(e) = self.enter {
            let k = (t - e.start - later) / e.lasts;
            // Letters that count are there from the start, showing nothing yet.
            if k <= 0.0 && !(e.way == Way::Count && k == 0.0) {
                return None;
            }
            if k < 1.0 {
                pose = self.on_the_way(e.way, k, false);
            }
        }
        if let (Some(l), Some(left)) = (self.leave, left) {
            let k = left / l.lasts;
            if k <= 0.0 {
                return None;
            }
            if k < 1.0 {
                pose = self.on_the_way(l.way, k, true).of(&pose);
            }
        }
        Some(pose)
    }

    /// `k` is how far it has come: 0 is gone, 1 is there.
    fn on_the_way(&self, way: Way, k: f32, leaving: bool) -> Pose {
        let soft = if leaving { smooth(k) } else { landing(k) };
        let u = 1.0 - soft;
        let grown = |k: f32| Pose::scaled([k.max(0.0); 3]);
        match way {
            Way::Pop => grown(if leaving { soft } else { springy(k) }),
            Way::Spin => Pose::turned([0.0, -360.0 * u, 0.0]).of(&grown(landing(k * 1.6))),
            Way::Flip => Pose::turned([-100.0 * u, 0.0, 0.0]).of(&grown(0.5 + 0.5 * soft)),
            Way::Drop => Pose::at([0.0, 14.0 * (1.0 - if leaving { soft } else { bouncing(k) }), 0.0]),
            Way::Rise => Pose::at([0.0, -14.0 * u, 0.0]),
            Way::Left => Pose::at([-14.0 * u, 0.0, 0.0]).of(&Pose::turned([0.0, 80.0 * u, 0.0])),
            Way::Right => Pose::at([14.0 * u, 0.0, 0.0]).of(&Pose::turned([0.0, -80.0 * u, 0.0])),
            Way::Fly => Pose::at([0.0, 0.0, -90.0 * u]).of(&Pose::turned([30.0 * u, -70.0 * u, 0.0])).of(&grown(landing(k * 3.0))),
            Way::Grow => Pose::at([0.0, self.foot * u, 0.0]).of(&Pose::scaled([1.0, soft.max(0.0), 1.0])),
            Way::Count => grown(landing(k * 5.0)),
        }
    }

    /// What a counting text says at a moment, while it isn't there yet.
    fn counting(&self, moment: Moment) -> Option<String> {
        let ((text, _), e) = (self.counts.as_ref()?, self.enter?);
        let k = (moment.at as f32 - e.start) / e.lasts;
        (k < 1.0).then(|| counting(text, f64::from(landing(k))))
    }

    fn each_count(&self, moment: Moment, tell: &mut dyn FnMut(String, &Self)) {
        if let Some(text) = self.counting(moment) {
            tell(text, self);
        }
        for t in &self.things {
            t.each_count(moment, tell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(things: &str) -> Result<Scene> {
        Scene::read(&format!(r##"{{"size":[200,200],"things":[{things}]}}"##), &std::env::temp_dir(), &[])
    }

    fn at(s: &Scene, at: f64, left: Option<f64>) -> ThumbImage {
        s.draw(Moment { at, left }, 200).unwrap()
    }

    fn pixel(img: &ThumbImage, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
    }

    fn solid(img: &ThumbImage) -> usize {
        img.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count()
    }

    #[test]
    fn a_box_is_where_and_as_large_as_asked_in_its_own_colour() {
        let s = scene(r##"{"shape":"box","size":[4,4,0.2],"color":"#FF0000","finish":"flat","round":0,"at":[2,2,-0.1]}"##).unwrap();
        assert!(!s.moves);
        let img = at(&s, 0.0, None);
        assert_eq!(pixel(&img, 140, 60), [255, 0, 0, 255]);
        assert_eq!(pixel(&img, 60, 140)[3], 0);
        // 4 of 10 units across 200 pixels.
        assert!((solid(&img) as f32 / 6400.0 - 1.0).abs() < 0.04, "{}", solid(&img));
    }

    #[test]
    fn letters_have_holes_and_depth() {
        let s = scene(r##"{"shape":"text","text":"O","size":7,"color":"#FFFFFF"}"##).unwrap();
        let img = at(&s, 0.0, None);
        assert!(pixel(&img, 100, 100)[3] == 0 && solid(&img) > 4000);
        // Seen from the side it is as wide as it is deep.
        let s = scene(r##"{"shape":"text","text":"O","size":7,"depth":2,"turn":[0,90,0]}"##).unwrap();
        let img = at(&s, 0.0, None);
        let across = (0..200).filter(|x| pixel(&img, *x, 100)[3] > 128).count();
        assert!((36..=48).contains(&across), "{across}");
    }

    #[test]
    fn what_is_nearer_hides_what_is_behind_and_the_lamp_side_is_brighter() {
        let s = scene(r##"{"shape":"ball","size":6,"color":"#808080","finish":"matte"},{"shape":"box","size":[2,2,2],"color":"#00FF00","finish":"flat","at":[0,0,4]}"##).unwrap();
        let img = at(&s, 0.0, None);
        assert_eq!(pixel(&img, 100, 100), [0, 255, 0, 255]);
        assert!(pixel(&img, 65, 65)[0] > pixel(&img, 135, 135)[0] + 30);
    }

    #[test]
    fn things_come_in_move_count_and_leave() {
        let s = scene(r##"{"shape":"text","text":"90%","size":3,"in":"count 0.5 1","out":"pop 0.5"}"##).unwrap();
        assert!((s.settled - 1.5).abs() < 1e-6);
        assert_eq!(solid(&at(&s, 0.2, None)), 0);
        let looks = |t| s.looks(Moment { at: t, left: None });
        assert_ne!(looks(0.8), looks(1.0));
        assert_eq!(looks(2.0), looks(3.0));
        assert_ne!(at(&s, 0.9, None).rgba, at(&s, 2.0, None).rgba);
        assert_eq!(solid(&at(&s, 9.0, Some(0.0))), 0);

        let s = scene(r##"{"shape":"box","size":[1,4,1],"in":"grow 0 1"}"##).unwrap();
        let img = at(&s, 0.12, None);
        assert!(pixel(&img, 100, 136)[3] > 128 && pixel(&img, 100, 64)[3] == 0, "it grows from its foot");

        let s = scene(r##"{"shape":"text","text":"AB","size":3,"in":"pop 0 0.2","each":1}"##).unwrap();
        let half = |img: &ThumbImage, from: u32| (from..from + 90).any(|x| (60..140).any(|y| pixel(img, x, y)[3] > 128));
        let img = at(&s, 0.6, None);
        assert!(half(&img, 0) && !half(&img, 110), "one letter after the other");
    }

    #[test]
    fn a_card_shows_its_drawing_the_right_way_up() {
        let s = scene(r##"{"shape":"card","size":[8,8],"svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10' fill='#0000ff'/><rect width='5' height='5' fill='#ff0000'/></svg>"}"##).unwrap();
        let img = at(&s, 0.0, None);
        assert_eq!((pixel(&img, 60, 60), pixel(&img, 140, 60), pixel(&img, 60, 140)), ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 255, 255]));
    }

    #[test]
    fn mistakes_are_explained() {
        for (things, says) in [
            ("", "no things"),
            (r##"{"shape":"cube"}"##, "cube"),
            (r##"{"shape":"text"}"##, "text"),
            (r##"{"shape":"text","text":"Hi","in":"count"}"##, "number"),
            (r##"{"shape":"ball","in":"wobble"}"##, "wobble"),
            (r##"{"shape":"ball","color":"redish"}"##, "redish"),
            (r##"{"shape":"ball","size":[1,2]}"##, "size"),
            (r##"{"shape":"ball","at":[1e9,0,0]}"##, "too large"),
            (r##"{"shape":"card","picture":"../secret.png"}"##, "beside"),
            (r##"{"shape":"svg","svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><path d='M0 0L9 9' stroke='red'/></svg>"}"##, "fill"),
        ] {
            let why = scene(things).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(why.contains(says), "{things}: {why}");
        }
    }
}
