//! Cartoon people made of simple solids: how they look, what they do and feel at each moment,
//! and a few things to put around them.
use super::light::Finish;
use super::math::*;
use super::shape::{self, Mesh, Vertex};
use super::{Put, Thing, colour, fail};
use crate::Result;
use serde::Deserialize;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// How somebody looks. Colours are written "#RRGGBB".
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    build: Build,
    skin: Option<String>,
    hair: Hair,
    hair_color: Option<String>,
    hat: Hat,
    hat_color: Option<String>,
    top: Option<String>,
    sleeves: Sleeves,
    bottom: Option<String>,
    skirt: bool,
    shoes: Option<String>,
    glasses: bool,
    beard: bool,
    eyes: Eyes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Build {
    /// A large head on a small body.
    #[default]
    Toy,
    Tall,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Hair {
    #[default]
    Short,
    Long,
    Bun,
    Spiky,
    Curly,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Hat {
    #[default]
    None,
    Cap,
    #[serde(rename = "top_hat")]
    Topper,
    Helmet,
    Beanie,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Sleeves {
    Short,
    #[default]
    Long,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Eyes {
    #[default]
    Big,
    Dots,
}

/// Something somebody does, or how they feel, from `start` on.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doing {
    #[serde(rename = "do")]
    what: String,
    #[serde(default)]
    start: f32,
    seconds: Option<f32>,
    /// How far the mouth opens while they talk, as `voice::mouth` writes it.
    mouth: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Walk,
    Run,
    Jump,
    Wave,
    PointLeft,
    PointRight,
    PointUp,
    Cheer,
    Clap,
    Think,
    Shrug,
    Nod,
    Shake,
    Sit,
    Dance,
    Cry,
    Hold,
    Eat,
    Fly,
    LookLeft,
    LookRight,
    LookUp,
    LookDown,
    Talk,
}

const ACTS: [(&str, Act); 24] = [
    ("walk", Act::Walk),
    ("run", Act::Run),
    ("jump", Act::Jump),
    ("wave", Act::Wave),
    ("point_left", Act::PointLeft),
    ("point_right", Act::PointRight),
    ("point_up", Act::PointUp),
    ("cheer", Act::Cheer),
    ("clap", Act::Clap),
    ("think", Act::Think),
    ("shrug", Act::Shrug),
    ("nod", Act::Nod),
    ("shake", Act::Shake),
    ("sit", Act::Sit),
    ("dance", Act::Dance),
    ("cry", Act::Cry),
    ("hold", Act::Hold),
    ("eat", Act::Eat),
    ("fly", Act::Fly),
    ("look_left", Act::LookLeft),
    ("look_right", Act::LookRight),
    ("look_up", Act::LookUp),
    ("look_down", Act::LookDown),
    ("talk", Act::Talk),
];

/// How a face is: brows down to the nose, brows up, eyes open, mouth up at its ends, mouth open.
type Mood = [f32; 5];
const CALM: Mood = [0.0, 0.0, 1.0, 0.35, 0.0];
const MOODS: [(&str, Mood); 7] = [
    ("calm", CALM),
    ("happy", [0.0, 0.25, 1.0, 1.0, 0.45]),
    ("sad", [-0.9, 0.1, 0.72, -0.9, 0.0]),
    ("angry", [1.0, -0.35, 0.7, -0.7, 0.12]),
    ("surprised", [0.0, 1.0, 1.25, 0.0, 0.8]),
    ("scared", [-0.8, 0.7, 1.2, -0.6, 0.35]),
    ("tired", [-0.3, -0.1, 0.4, -0.15, 0.0]),
];

/// The joints, in degrees, and how high the body is. An arm is raised sideways, swung forward,
/// bent forward and bent further up; a leg swung forward and bent back.
const HOP: usize = 0;
const LEAN: usize = 1;
const TWIST: usize = 2;
const ROLL: usize = 3;
const NOD: usize = 4;
const LOOK: usize = 5;
const COCK: usize = 6;
const RIGHT_ARM: usize = 7;
const LEFT_ARM: usize = 11;
const RIGHT_LEG: usize = 15;
const LEFT_LEG: usize = 17;
type Joints = [f32; 19];

/// Where things are on a body one unit tall.
struct Frame {
    head: f32,
    head_at: f32,
    hip: f32,
    shoulder: f32,
    wide: f32,
    arm: f32,
    arm_thick: f32,
    leg_thick: f32,
    body: f32,
}

impl Build {
    fn frame(self) -> Frame {
        match self {
            Self::Toy => Frame { head: 0.2, head_at: 0.79, hip: 0.32, shoulder: 0.545, wide: 0.118, arm: 0.118, arm_thick: 0.036, leg_thick: 0.05, body: 0.128 },
            Self::Tall => Frame { head: 0.105, head_at: 0.885, hip: 0.47, shoulder: 0.745, wide: 0.118, arm: 0.165, arm_thick: 0.03, leg_thick: 0.042, body: 0.112 },
        }
    }
}

/// A solid that never changes its form, its colour, and where it is on what carries it.
type Worn = (Arc<Mesh>, [f32; 3], Pose);

pub struct Person {
    frame: Frame,
    tall: f32,
    finish: Finish,
    /// So that two people don't blink together.
    own: f32,
    hair: [f32; 3],
    eyes: Eyes,
    beard: bool,
    body: Vec<Worn>,
    head: Vec<Worn>,
    /// Upper and lower, for arms and legs, and what is at their ends.
    arm: [Worn; 2],
    hand: Worn,
    leg: [Worn; 2],
    shoe: Worn,
    acts: Vec<(Act, f32, f32)>,
    moods: Vec<(Mood, f32)>,
    /// Mouths that follow a voice: when it begins, and how far they open, 0..=1.
    said: Vec<(f32, Vec<f32>)>,
}

/// How far a mouth is open at `t`, if it follows a voice then.
fn follow(said: &[(f32, Vec<f32>)], t: f32) -> Option<f32> {
    said.iter().rev().find_map(|(from, open)| {
        let at = (t - from) * crate::voice::MOUTHS as f32 - 0.5;
        if at < -0.5 || at > open.len() as f32 {
            return None;
        }
        let one = |i: f32| open.get(i.max(0.0) as usize).copied().unwrap_or(0.0);
        let k = at - at.floor();
        Some(one(at.floor()) * (1.0 - k) + one(at.floor() + 1.0) * k)
    })
}

fn round_ball() -> Mesh {
    let line: Vec<[f32; 2]> = (0..=16).map(|i| (i as f32 / 16.0 * PI).sin_cos()).map(|(s, c)| [s, -c]).collect();
    shape::turned_in(&line, 32)
}

/// A bowl over the top of a ball, down to `angle` degrees from straight up.
fn bowl(r: f32, angle: f32) -> Mesh {
    let angle = angle.to_radians();
    let at = |r: f32, a: f32| [r * a.sin(), r * a.cos()];
    let line: Vec<[f32; 2]> = std::iter::once(at(r * 0.86, angle)).chain((0..=14).rev().map(|i| at(r, angle * i as f32 / 14.0))).collect();
    shape::turned_in(&line, 36)
}

/// From `from` down, rounded at both ends.
fn limb(long: f32, from: f32, to: f32) -> Mesh {
    let mut line = Vec::new();
    for i in 0..=6 {
        let (s, c) = (i as f32 / 6.0 * PI / 2.0).sin_cos();
        line.push([to * s, -long - to * c]);
    }
    for i in 0..=6 {
        let (s, c) = (i as f32 / 6.0 * PI / 2.0).sin_cos();
        line.push([from * c, from * s]);
    }
    shape::turned_in(&line, 20)
}

fn worn(mesh: Mesh, colour: [f32; 3], at: V3, turn: V3, scale: V3) -> Worn {
    (Arc::new(mesh), colour, Pose::at(at).of(&Pose::turned(turn)).of(&Pose::scaled(scale)))
}

impl Person {
    pub fn new(look: &Look, doing: &[Doing], tall: f32, finish: Finish, id: usize) -> Result<Self> {
        let c = |given: &Option<String>, usual: &str| colour(given.as_deref().unwrap_or(usual));
        let (skin, hair, top, bottom) = (c(&look.skin, "#E8B48C")?, c(&look.hair_color, "#3A2418")?, c(&look.top, "#E5484D")?, c(&look.bottom, "#2F4A7A")?);
        let (shoes, hat) = (c(&look.shoes, "#F2F2F2")?, c(&look.hat_color, "#F5B700")?);
        let f = look.build.frame();
        let one = [1.0; 3];
        let still = [0.0; 3];

        // The body, about the hip.
        let chest = f.shoulder - f.hip + 0.035;
        let mut body = vec![
            worn(shape::drum(f.body, f.body * 0.82, chest, f.body * 0.45), top, [0.0, chest * 0.5 - 0.01, 0.0], still, [1.0, 1.0, 0.78]),
            worn(round_ball(), bottom, [0.0, 0.0, 0.0], still, [f.body * 0.97, f.body * 0.55, f.body * 0.76]),
            worn(limb(0.08, f.head * 0.3, f.head * 0.3), skin, [0.0, f.head_at - f.hip - f.head * 0.7, 0.0], still, one),
        ];
        if look.skirt {
            body.push(worn(shape::drum(f.body * 1.45, f.body * 0.9, f.hip * 0.55, 0.012), bottom, [0.0, -f.hip * 0.2, 0.0], still, [1.0, 1.0, 0.85]));
        }

        // The head, about its middle, one unit being half as wide as it is.
        let mut head = vec![worn(round_ball(), skin, still, still, [1.0, 1.04, 0.98])];
        for side in [-1.0, 1.0] {
            head.push(worn(round_ball(), skin, [side * 0.98, -0.05, 0.0], still, [0.16, 0.22, 0.14]));
        }
        head.push(worn(round_ball(), skin, [0.0, -0.13, 1.0], still, [0.1, 0.1, 0.12]));
        let bare = look.hat == Hat::None;
        if look.hair != Hair::None {
            head.push(worn(bowl(1.1, 96.0), hair, [0.0, 0.03, -0.03], [-31.0, 0.0, 0.0], one));
        }
        match look.hair {
            Hair::Long => head.push(worn(round_ball(), hair, [0.0, -0.5, -0.42], still, [1.12, 1.25, 0.66])),
            Hair::Bun if bare => head.push(worn(round_ball(), hair, [0.0, 1.22, -0.28], still, [0.42, 0.38, 0.42])),
            Hair::Spiky if bare => {
                for (x, z, lean) in [(-0.62, 0.1, 42.0), (-0.3, 0.3, 18.0), (0.05, 0.36, -4.0), (0.4, 0.28, -24.0), (0.68, 0.05, -46.0), (-0.3, -0.45, 20.0), (0.3, -0.45, -20.0)] {
                    head.push(worn(shape::drum(0.3, 0.02, 0.75, 0.02), hair, [x, 1.17 - x * x * 0.55, z - 0.1], [-12.0, 0.0, lean], one));
                }
            }
            Hair::Curly => {
                // Spread over the top and back like the seeds of a sunflower.
                for i in 0..if bare { 26 } else { 12 } {
                    let (up, a) = (1.0 - i as f32 * 0.052, i as f32 * 2.4);
                    let up = if bare { up } else { up - 0.75 };
                    let r = (1.0 - up * up).max(0.0).sqrt();
                    let p = [r * a.sin(), up, r * a.cos()];
                    // Not over the face.
                    if p[2] < 0.1 || up > 0.87 {
                        head.push(worn(round_ball(), hair, times(p, 1.06), still, [0.34; 3]));
                    }
                }
            }
            _ => {}
        }
        match look.hat {
            Hat::None => {}
            Hat::Cap => {
                head.push(worn(bowl(1.2, 84.0), hat, [0.0, 0.16, 0.0], [-10.0, 0.0, 0.0], one));
                head.push(worn(round_ball(), hat, [0.0, 0.36, 1.12], [8.0, 0.0, 0.0], [0.72, 0.07, 0.6]));
            }
            Hat::Helmet => {
                head.push(worn(bowl(1.27, 88.0), hat, [0.0, 0.2, 0.0], [-6.0, 0.0, 0.0], one));
                head.push(worn(shape::drum(1.42, 1.38, 0.1, 0.05), hat, [0.0, 0.24, 0.06], [-6.0, 0.0, 0.0], one));
            }
            Hat::Beanie => {
                head.push(worn(bowl(1.19, 82.0), hat, [0.0, 0.14, 0.0], [-14.0, 0.0, 0.0], one));
                head.push(worn(round_ball(), [0.9; 3], [0.0, 1.45, -0.3], still, [0.26; 3]));
            }
            Hat::Topper => {
                head.push(worn(shape::drum(1.35, 1.35, 0.1, 0.04), hat, [0.0, 0.72, -0.1], [-8.0, 0.0, 0.0], one));
                head.push(worn(shape::drum(0.82, 0.92, 1.15, 0.06), hat, [0.0, 1.32, -0.18], [-8.0, 0.0, 0.0], one));
                head.push(worn(shape::drum(0.86, 0.87, 0.2, 0.02), [0.75, 0.05, 0.06], [0.0, 0.9, -0.12], [-8.0, 0.0, 0.0], one));
            }
        }
        if look.beard {
            head.push(worn(bowl(1.07, 61.0), hair, [0.0, -0.05, 0.0], [170.0, 0.0, 0.0], one));
        }
        if look.glasses {
            for side in [-1.0, 1.0] {
                head.push(worn(shape::ring(0.31, 0.022), [0.02; 3], [side * 0.36, 0.09, 1.0], [0.0, side * 16.0, 0.0], one));
            }
            head.push(worn(round_ball(), [0.02; 3], [0.0, 0.1, 1.06], still, [0.09, 0.03, 0.03]));
        }

        let fore = if look.sleeves == Sleeves::Long { top } else { skin };
        let arm = |thick: f32, c| worn(limb(f.arm, thick, thick * 0.92), c, still, still, one);
        let long = f.hip * 0.5 - 0.012;
        let leg = |thick: f32, c| worn(limb(long, thick, thick * 0.9), c, still, still, one);
        let shin = if look.skirt { skin } else { bottom };

        let (mut acts, mut moods, mut said) = (Vec::new(), Vec::new(), Vec::new());
        for d in doing {
            if !(0.0..=3600.0).contains(&d.start) || d.seconds.is_some_and(|s| !(0.0..=3600.0).contains(&s)) {
                return fail("An act starts at 0 seconds or later, and lasts 0 or more.");
            }
            if d.mouth.is_some() && d.what != "talk" {
                return fail("Only \"talk\" follows a voice.");
            }
            if let Some((_, act)) = ACTS.iter().find(|a| a.0 == d.what) {
                let mouth = d.mouth.as_ref().map(|m| m.bytes().map(|b| f32::from(b.saturating_sub(b'0').min(9)) / 9.0).collect::<Vec<_>>());
                // One without an end goes on, or for as long as the voice.
                let long = mouth.as_ref().map_or(1e6, |m| m.len() as f32 / crate::voice::MOUTHS as f32);
                acts.push((*act, d.start, d.start + d.seconds.unwrap_or(long)));
                said.extend(mouth.map(|m| (d.start, m)));
            } else if let Some((_, mood)) = MOODS.iter().find(|m| m.0 == d.what) {
                moods.push((*mood, d.start));
                if let Some(s) = d.seconds {
                    moods.push((CALM, d.start + s));
                }
            } else {
                let all = ACTS.iter().map(|a| a.0).chain(MOODS.iter().map(|m| m.0)).collect::<Vec<_>>();
                return fail(format!("A person can't {:?}; they can: {}.", d.what, all.join(", ")));
            }
        }
        moods.sort_by(|a, b| a.1.total_cmp(&b.1));
        // A mood that begins just as another ends takes over from it.
        moods.dedup_by(|later, earlier| {
            let same = (later.1 - earlier.1).abs() < 0.01;
            if same && later.0 != CALM {
                earlier.0 = later.0;
            }
            same
        });
        Ok(Self {
            arm: [arm(f.arm_thick * 1.08, top), arm(f.arm_thick, fore)],
            hand: worn(round_ball(), skin, [0.0, -0.022, 0.0], still, [f.arm_thick * 1.3; 3]),
            leg: [leg(f.leg_thick * 1.06, shin), leg(f.leg_thick, shin)],
            shoe: worn(round_ball(), shoes, [0.0, -0.012, 0.028], still, [f.leg_thick * 1.18, f.leg_thick * 0.86, f.leg_thick * 1.75]),
            frame: f,
            tall,
            finish,
            own: id as f32 * 1.37,
            hair,
            eyes: look.eyes,
            beard: look.beard,
            body,
            head,
            acts,
            moods,
            said,
        })
    }

    /// When the last thing they do has begun and been seen.
    pub fn settled(&self) -> f32 {
        let acts = self.acts.iter().map(|(_, from, to)| to.min(from + 1.0));
        acts.chain(self.moods.iter().map(|m| m.1 + 0.3)).fold(0.0, f32::max)
    }

    /// Adds everything of them at `t`, standing at `place`. Says where the hand on the right is.
    pub fn put(&self, t: f32, place: Pose, out: &mut Vec<Put>) -> Pose {
        let f = &self.frame;
        let j = self.joints(t);
        let long = f.hip * 0.5 - 0.012;
        let mut add = |w: &Worn, on: &Pose| out.push((w.0.clone(), on.of(&w.2), w.1, self.finish, None));

        // Legs first, as if the hip were at nought: the body stands on the lower foot.
        let legs = [(1.0, RIGHT_LEG), (-1.0, LEFT_LEG)].map(|(side, i)| {
            let hip = Pose::at([side * f.body * 0.47, 0.0, 0.0]).of(&Pose::turned([-j[i], 0.0, 0.0]));
            let knee = hip.of(&Pose::at([0.0, -long, 0.0])).of(&Pose::turned([j[i + 1], 0.0, 0.0]));
            let ankle = knee.of(&Pose::at([0.0, -long, 0.0]));
            // Feet stay nearly level, toes a little out.
            let foot = Pose::at(ankle.at).of(&Pose::turned([(j[i + 1] - j[i]).clamp(-50.0, 60.0) * 0.6, side * 12.0, 0.0]));
            (hip, knee, foot)
        });
        let sole = f.leg_thick * 0.86 + 0.012;
        let low = legs.iter().map(|l| l.2.at[1]).fold(f32::MAX, f32::min) - sole;
        let hip = place.of(&Pose::scaled([self.tall; 3])).of(&Pose::at([0.0, j[HOP] - low, 0.0]));
        for (thigh, shin, foot) in &legs {
            add(&self.leg[0], &hip.of(thigh));
            add(&self.leg[1], &hip.of(shin));
            add(&self.shoe, &hip.of(foot));
        }
        let trunk = hip.of(&Pose::turned([j[LEAN], j[TWIST], j[ROLL]]));
        let breath = 1.0 + 0.012 * (t * 1.9 + self.own).sin();
        for (i, w) in self.body.iter().enumerate() {
            add(w, &if i == 0 { trunk.of(&Pose::scaled([breath, 1.0, breath])) } else { trunk });
        }
        let mut hand = trunk;
        for (side, i) in [(-1.0, LEFT_ARM), (1.0, RIGHT_ARM)] {
            let shoulder = trunk.of(&Pose::at([side * f.wide, f.shoulder - f.hip, 0.0])).of(&Pose::turned([-j[i + 1], 0.0, side * j[i]]));
            let elbow = shoulder.of(&Pose::at([0.0, -f.arm, 0.0])).of(&Pose::turned([-j[i + 2], 0.0, side * j[i + 3]]));
            hand = elbow.of(&Pose::at([0.0, -f.arm - 0.02, 0.0]));
            add(&self.arm[0], &shoulder);
            add(&self.arm[1], &elbow);
            add(&self.hand, &hand);
        }
        let neck = trunk.of(&Pose::at([0.0, f.head_at - f.hip - f.head * 0.8, 0.0])).of(&Pose::turned([j[NOD], j[LOOK], j[COCK]]));
        let head = neck.of(&Pose::at([0.0, f.head * 0.8, 0.0])).of(&Pose::scaled([f.head; 3]));
        for w in &self.head {
            add(w, &head);
        }
        self.face(t, &j, &head, out);
        // Held things are in the scene's units, upright when the arm hangs down.
        hand.of(&Pose::scaled([1.0 / self.tall; 3]))
    }

    fn face(&self, t: f32, j: &Joints, head: &Pose, out: &mut Vec<Put>) {
        let mut mood = CALM;
        for (to, from) in &self.moods {
            let k = ease((t - from) / 0.25);
            mood = std::array::from_fn(|i| mood[i] + (to[i] - mood[i]) * k);
        }
        let [frown, raised, mut wide, smile, mut open] = mood;
        for (act, from, to) in &self.acts {
            let k = weight(t, *from, *to, 0.1);
            if *act == Act::Eat && k > 0.0 {
                open = open.max(k * (0.3 + 0.3 * ((t - from) * TAU * 1.8).sin()));
            }
            if *act == Act::Talk && k > 0.0 {
                let s = t - from + self.own;
                let said = (0.5 + 0.5 * (s * TAU * 3.9).sin()) * (0.6 + 0.4 * (s * TAU * 1.3 + 1.0).sin());
                // A happy mouth still shuts between words.
                let (kept, said) = follow(&self.said, t).map_or((0.35, said), |said| (0.1, said));
                open = open * (1.0 - k) + k * (open * kept + said * 0.75);
            }
        }
        // A blink every few seconds.
        let since = (t + self.own).rem_euclid(3.3);
        wide *= 1.0 - (1.0 - ((since - 0.08) / 0.07).abs()).clamp(0.0, 1.0);

        let ink = [0.006, 0.005, 0.008];
        let mut add = |mesh: Mesh, colour: [f32; 3]| out.push((Arc::new(mesh), *head, colour, Finish::Flat, None));
        // Eyes look where the head turns to.
        let look = [(j[LOOK] / 60.0).clamp(-1.0, 1.0) * 0.06, (-j[NOD] / 40.0).clamp(-1.0, 1.0) * 0.05];
        for side in [-1.0, 1.0] {
            let at = [side * 0.35, 0.09];
            let (w, h) = (0.19, 0.25 * wide.max(0.06));
            if self.eyes == Eyes::Big {
                add(oval(at, [w + 0.03, h + 0.03], 0.012), ink);
                if wide > 0.12 {
                    add(oval(at, [w, h], 0.02), [0.95; 3]);
                    let p = [at[0] + look[0] - side * 0.025, at[1] + look[1]];
                    add(oval(p, [0.105, 0.14_f32.min(h * 0.9)], 0.028), ink);
                    add(oval([p[0] + 0.035, p[1] + 0.055_f32.min(h * 0.4)], [0.036, 0.04_f32.min(h * 0.35)], 0.036), [1.0; 3]);
                }
            } else {
                add(oval([at[0] + look[0], at[1] + look[1]], [0.1, 0.15 * wide.max(0.1)], 0.02), ink);
            }
            let high = 0.43 + raised * 0.13 - (frown.max(0.0)) * 0.05;
            let brow = |x: f32, low: f32| high + 0.03 * (1.0 - x * x) + frown * 0.13 * x * side - 0.075 * low;
            add(strip([at[0], 0.0], 0.2, |x| brow(x, 0.0), |x| brow(x, 1.0), 0.115), self.hair.map(|v| v * 0.6));
        }
        // The mouth, over a beard when there is one.
        let lift = if self.beard { 0.135 } else { 0.014 };
        if self.beard {
            add(strip([0.0, 0.0], 0.42, |x| -0.24 - 0.1 * x * x, |x| -0.36 - 0.05 * x * x, 0.1), self.hair);
        }
        let open = open.clamp(0.0, 1.0);
        let half = 0.3 - 0.09 * open * (1.0 - smile.max(0.0));
        let upper = |x: f32| -0.44 + smile * 0.15 * (x * x - 0.35) + 0.04 * open;
        let lower = |x: f32| upper(x) - 0.05 * (1.0 - x.powi(4)) - open * 0.36 * (1.0 - x * x).max(0.0).sqrt();
        add(strip([0.0; 2], half, upper, lower, lift), ink);
        if open > 0.15 {
            let inside = |k: f32| move |x: f32| upper(x) + (lower(x) - upper(x)) * k;
            add(strip([0.0; 2], half * 0.8, inside(0.1), inside(0.34), lift + 0.008), [0.95; 3]);
            add(strip([0.0; 2], half * 0.55, inside(0.66), inside(0.9), lift + 0.008), [0.72, 0.09, 0.09]);
        }
        for (act, from, to) in &self.acts {
            let k = weight(t, *from, *to, 0.3);
            if *act == Act::Cry && k > 0.0 {
                for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
                    let fall = ((t - from) * 0.9 + i as f32 * 0.5).fract();
                    let size = (fall * 6.0).min(1.0) * k;
                    add(oval([side * (0.4 + 0.1 * fall), -0.12 - fall * 0.5], [0.055 * size, 0.085 * size], 0.05), [0.12, 0.48, 0.95]);
                }
            }
        }
    }

    /// How every joint is at `t`.
    fn joints(&self, t: f32) -> Joints {
        let s = t + self.own;
        let mut j = [0.0; 19];
        // Standing, and never quite still.
        for (side, i) in [RIGHT_ARM, LEFT_ARM].into_iter().enumerate() {
            j[i] = 13.0 + 1.5 * (s * 1.9 + side as f32).sin();
            j[i + 2] = 12.0;
        }
        j[ROLL] = 0.8 * (s * 0.8).sin();
        j[LOOK] = 2.5 * (s * 0.55).sin();
        j[NOD] = 1.2 * (s * 1.1).sin();
        for (act, from, to) in &self.acts {
            let k = weight(t, *from, *to, 0.22);
            if k > 0.0 {
                act.pose(t - from, &mut |i, v| j[i] += (v - j[i]) * k);
                if *act == Act::Eat && self.frame.arm > 0.15 {
                    // Long arms have to fold to reach the mouth.
                    j[RIGHT_ARM] -= 14.0 * k;
                    j[RIGHT_ARM + 1] -= 72.0 * k;
                    j[RIGHT_ARM + 2] += 100.0 * k;
                }
            }
        }
        j
    }
}

impl Act {
    /// Tells which joints it moves, and to where, `t` seconds after it began.
    fn pose(self, t: f32, set: &mut dyn FnMut(usize, f32)) {
        let wave = |per_second: f32| (t * TAU * per_second).sin();
        let mut arm = |which: usize, pose: [f32; 4]| pose.into_iter().enumerate().for_each(|(i, v)| set(which + i, v));
        match self {
            Self::Walk | Self::Run => {
                let run = self == Self::Run;
                let (speed, leg, swing, bend) = if run { (1.6, 48.0, 45.0, 85.0) } else { (0.95, 30.0, 28.0, 18.0) };
                let round = t * TAU * speed;
                arm(RIGHT_ARM, [8.0, -swing * round.sin(), bend, 0.0]);
                arm(LEFT_ARM, [8.0, swing * round.sin(), bend, 0.0]);
                for (i, a) in [(RIGHT_LEG, round), (LEFT_LEG, round + PI)] {
                    set(i, leg * a.sin() + if run { 12.0 } else { 0.0 });
                    // The knee bends as the leg comes forward.
                    set(i + 1, (if run { 85.0 } else { 48.0 }) * a.cos().max(0.0) + 5.0);
                }
                set(HOP, if run { 0.03 * (round * 2.0).cos().abs() } else { 0.0 });
                set(LEAN, if run { 12.0 } else { 2.0 });
                set(TWIST, -6.0 * round.sin());
                set(ROLL, 2.0 * round.cos());
                set(NOD, if run { -8.0 } else { 0.0 });
            }
            Self::Jump => {
                // Down, up, and down again, over and over.
                let k = (t / 0.9).fract();
                let (crouch, up) = if k < 0.25 { ((k / 0.25 * PI).sin(), 0.0) } else { (0.0, ((k - 0.25) / 0.75 * PI).sin()) };
                set(HOP, 0.3 * up);
                for i in [RIGHT_LEG, LEFT_LEG] {
                    set(i, 50.0 * crouch + 18.0 * up);
                    set(i + 1, 90.0 * crouch + 35.0 * up);
                }
                set(LEAN, 18.0 * crouch);
                for i in [RIGHT_ARM, LEFT_ARM] {
                    set(i, 20.0 + 90.0 * up);
                    set(i + 1, -30.0 * crouch);
                }
            }
            Self::Wave => {
                arm(RIGHT_ARM, [96.0, 14.0, 0.0, 48.0 + 26.0 * wave(2.1)]);
                set(COCK, -5.0);
            }
            Self::PointRight => {
                arm(RIGHT_ARM, [84.0 + 2.0 * wave(0.8), 10.0, 0.0, 4.0]);
                set(LOOK, 26.0);
            }
            Self::PointLeft => {
                arm(LEFT_ARM, [84.0 + 2.0 * wave(0.8), 10.0, 0.0, 4.0]);
                set(LOOK, -26.0);
            }
            Self::PointUp => {
                arm(RIGHT_ARM, [104.0 + 3.0 * wave(1.2), 16.0, 0.0, 72.0]);
                set(NOD, -10.0);
            }
            Self::Cheer => {
                arm(RIGHT_ARM, [108.0 + 10.0 * wave(2.2), 12.0, 0.0, 44.0]);
                arm(LEFT_ARM, [108.0 - 10.0 * wave(2.2), 12.0, 0.0, 44.0]);
                set(HOP, 0.035 * wave(2.2).abs());
                set(NOD, -8.0);
            }
            Self::Clap => {
                let apart = 14.0 + 14.0 * wave(2.4);
                arm(RIGHT_ARM, [apart, 48.0, 48.0, -34.0]);
                arm(LEFT_ARM, [apart, 48.0, 48.0, -34.0]);
            }
            Self::Think => {
                arm(RIGHT_ARM, [8.0, 46.0, 98.0, -26.0]);
                arm(LEFT_ARM, [6.0, 28.0, 72.0, -52.0]);
                set(COCK, 9.0 + 2.0 * wave(0.4));
                set(NOD, -7.0);
                set(LOOK, 12.0);
            }
            Self::Shrug => {
                let k = 0.8 + 0.2 * wave(0.7);
                arm(RIGHT_ARM, [34.0 * k, 12.0, 30.0, 74.0 * k]);
                arm(LEFT_ARM, [34.0 * k, 12.0, 30.0, 74.0 * k]);
                set(COCK, 11.0 * k);
            }
            Self::Nod => set(NOD, 9.0 + 12.0 * wave(1.5)),
            Self::Shake => set(LOOK, 24.0 * wave(1.4)),
            Self::Sit => {
                arm(RIGHT_ARM, [8.0, 32.0, 38.0, 0.0]);
                arm(LEFT_ARM, [8.0, 32.0, 38.0, 0.0]);
                for i in [RIGHT_LEG, LEFT_LEG] {
                    set(i, 84.0);
                    set(i + 1, 84.0);
                }
            }
            Self::Dance => {
                let (a, b) = (wave(1.0), wave(2.0));
                arm(RIGHT_ARM, [75.0 + 45.0 * a, 15.0, 0.0, 62.0]);
                arm(LEFT_ARM, [75.0 - 45.0 * a, 15.0, 0.0, 62.0]);
                set(ROLL, 9.0 * a);
                set(TWIST, 14.0 * a);
                set(COCK, -9.0 * a);
                set(RIGHT_LEG + 1, 26.0 * a.max(0.0));
                set(LEFT_LEG + 1, 26.0 * (-a).max(0.0));
                set(RIGHT_LEG, 13.0 * a.max(0.0));
                set(LEFT_LEG, 13.0 * (-a).max(0.0));
                set(HOP, 0.02 * b.abs());
            }
            Self::Cry => {
                set(NOD, 15.0 + 2.5 * wave(3.0));
                set(LEAN, 8.0);
            }
            Self::Hold => arm(RIGHT_ARM, [14.0, 42.0 + 1.5 * wave(0.4), 48.0, 0.0]),
            Self::Eat => {
                arm(RIGHT_ARM, [-16.0, 112.0 + 7.0 * wave(0.9), 26.0, 0.0]);
                set(NOD, 5.0 + 4.0 * wave(0.9));
            }
            Self::Fly => {
                // Flat in the air behind one fist.
                arm(LEFT_ARM, [140.0, 10.0, 0.0, 30.0]);
                arm(RIGHT_ARM, [14.0, -18.0, 6.0, 0.0]);
                for (i, late) in [(RIGHT_LEG, 0.0), (LEFT_LEG, 0.5)] {
                    set(i, -72.0 + 6.0 * (t * 5.0 + late * TAU).sin());
                    set(i + 1, 8.0);
                }
                set(LEAN, 72.0);
                set(NOD, -48.0);
                set(HOP, 0.12 + 0.02 * wave(0.6));
            }
            Self::LookLeft => set(LOOK, -36.0),
            Self::LookRight => set(LOOK, 36.0),
            Self::LookUp => set(NOD, -22.0),
            Self::LookDown => set(NOD, 24.0),
            Self::Talk => {
                set(NOD, 3.0 * wave(1.3) + 1.5 * wave(2.9));
                set(COCK, 2.5 * wave(0.45));
                set(RIGHT_ARM + 1, 20.0 + 10.0 * wave(0.7));
                set(RIGHT_ARM + 2, 58.0 + 18.0 * wave(1.1));
                set(LEFT_ARM + 1, 14.0 + 8.0 * wave(0.6));
                set(LEFT_ARM + 2, 44.0 + 14.0 * wave(0.9));
            }
        }
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of something that lasts `from` to `to` there is at `t`, coming and going in `soft`.
fn weight(t: f32, from: f32, to: f32, soft: f32) -> f32 {
    ease((t - from) / soft).min(ease((to - t) / soft))
}

/// Something flat on the front of a head, `half` to each side of `at`, between two lines that are
/// given for -1 to 1 and told how high they are. `lift` is how far off the skin it is.
fn strip(at: [f32; 2], half: f32, upper: impl Fn(f32) -> f32, lower: impl Fn(f32) -> f32, lift: f32) -> Mesh {
    const ACROSS: usize = 14;
    const DOWN: usize = 4;
    let mut mesh = Mesh::default();
    for i in 0..=ACROSS {
        let k = i as f32 / ACROSS as f32 * 2.0 - 1.0;
        let x = at[0] + half * k;
        let (a, b) = (upper(k), lower(k));
        for d in 0..=DOWN {
            let y = at[1] + a + (b - a) * d as f32 / DOWN as f32;
            // The head is a little taller than wide, and less deep.
            let z = (1.0 - x * x - (y / 1.04).powi(2)).max(0.0).sqrt() * 0.98;
            mesh.corners.push(Vertex { at: [x, y, z + lift], normal: [0.0, 0.0, 1.0], uv: [0.0; 2] });
        }
    }
    let row = DOWN as u32 + 1;
    for i in 0..ACROSS as u32 {
        for d in 0..DOWN as u32 {
            let p = i * row + d;
            mesh.faces.extend([[p, p + 1, p + row], [p + 1, p + row + 1, p + row]]);
        }
    }
    mesh
}

fn oval(at: [f32; 2], size: [f32; 2], lift: f32) -> Mesh {
    let high = |x: f32| size[1] * (1.0 - x * x).max(0.0).sqrt();
    strip(at, size[0], high, |x| -high(x), lift)
}

/// Things to put around people, about one unit tall, standing on the ground. `#` is the colour
/// that can be chosen.
const PROPS: [(&str, &str, &str); 8] = [
    ("tree", "#4FA34A", r##"[{"shape":"cylinder","size":[0.14,0.5],"color":"#7A4E2C","at":[0,0.25,0]},{"shape":"ball","size":0.62,"color":"#","at":[0,0.68,0]},{"shape":"ball","size":0.42,"color":"#","at":[-0.24,0.54,0.06]},{"shape":"ball","size":0.44,"color":"#","at":[0.25,0.56,0.02]}]"##),
    ("pine", "#2F7D4F", r##"[{"shape":"cylinder","size":[0.11,0.3],"color":"#6B4226","at":[0,0.12,0]},{"shape":"cone","size":[0.6,0.42],"color":"#","at":[0,0.37,0]},{"shape":"cone","size":[0.48,0.38],"color":"#","at":[0,0.6,0]},{"shape":"cone","size":[0.34,0.34],"color":"#","at":[0,0.83,0]}]"##),
    ("bush", "#5DB354", r##"[{"shape":"ball","size":0.9,"color":"#","at":[0,0.4,0]},{"shape":"ball","size":0.66,"color":"#","at":[-0.5,0.28,0.05]},{"shape":"ball","size":0.7,"color":"#","at":[0.5,0.3,0]}]"##),
    ("cloud", "#FFFFFF", r##"[{"shape":"ball","size":0.9,"color":"#","at":[0,0.5,0]},{"shape":"ball","size":0.66,"color":"#","at":[-0.6,0.36,0]},{"shape":"ball","size":0.72,"color":"#","at":[0.58,0.38,0]},{"shape":"ball","size":0.46,"color":"#","at":[1.0,0.26,0]},{"shape":"ball","size":0.42,"color":"#","at":[-1.0,0.24,0]}]"##),
    ("house", "#F3E3C3", r##"[{"shape":"box","size":[1.05,0.6,0.9],"color":"#","at":[0,0.3,0]},{"shape":"svg","svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 130 42'><path d='M0 42 L65 0 L130 42Z' fill='#C8452F'/></svg>","size":1.3,"depth":1.06,"at":[0,0.8,0]},{"shape":"box","size":[0.2,0.36,0.04],"color":"#7A4A2A","at":[0,0.18,0.45]},{"shape":"box","size":[0.2,0.2,0.04],"color":"#9AD8F5","at":[-0.33,0.34,0.45]},{"shape":"box","size":[0.2,0.2,0.04],"color":"#9AD8F5","at":[0.33,0.34,0.45]},{"shape":"box","size":[0.14,0.34,0.14],"color":"#A63A28","at":[0.34,0.9,-0.1]}]"##),
    ("building", "#8FA3BF", r##"[{"shape":"box","size":[0.5,1,0.45],"color":"#","at":[0,0.5,0],"round":0.01},{"shape":"svg","svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 86'><path fill='#FFE9A3' d='M0 0h10v10H0zM15 0h10v10H15zM30 0h10v10H30zM0 19h10v10H0zM15 19h10v10H15zM30 19h10v10H30zM0 38h10v10H0zM15 38h10v10H15zM30 38h10v10H30zM0 57h10v10H0zM15 57h10v10H15zM30 57h10v10H30zM0 76h10v10H0zM30 76h10v10H30z'/></svg>","size":0.82,"depth":0.02,"finish":"flat","at":[0,0.52,0.23]},{"shape":"box","size":[0.54,0.04,0.49],"color":"#","at":[0,1.0,0]}]"##),
    ("car", "#E5484D", r##"[{"shape":"box","size":[2.3,0.44,1.05],"color":"#","at":[0,0.46,0],"round":0.16},{"shape":"box","size":[1.25,0.44,0.92],"color":"#","at":[-0.1,0.8,0],"round":0.17},{"shape":"box","size":[0.48,0.26,0.94],"color":"#A9DDF3","at":[-0.38,0.81,0],"round":0.05},{"shape":"box","size":[0.48,0.26,0.94],"color":"#A9DDF3","at":[0.18,0.81,0],"round":0.05},{"shape":"cylinder","size":[0.46,1.12],"color":"#26262B","at":[-0.7,0.23,0],"turn":[90,0,0]},{"shape":"cylinder","size":[0.46,1.12],"color":"#26262B","at":[0.7,0.23,0],"turn":[90,0,0]},{"shape":"ball","size":0.17,"color":"#FFF3B0","at":[1.13,0.5,0.34]},{"shape":"ball","size":0.17,"color":"#FFF3B0","at":[1.13,0.5,-0.34]}]"##),
    ("table", "#A9713F", r##"[{"shape":"box","size":[1.9,0.1,0.95],"color":"#","at":[0,0.95,0]},{"shape":"box","size":[0.1,0.9,0.1],"color":"#","at":[-0.82,0.45,0.36]},{"shape":"box","size":[0.1,0.9,0.1],"color":"#","at":[0.82,0.45,0.36]},{"shape":"box","size":[0.1,0.9,0.1],"color":"#","at":[-0.82,0.45,-0.36]},{"shape":"box","size":[0.1,0.9,0.1],"color":"#","at":[0.82,0.45,-0.36]}]"##),
];

/// The parts of a ready-made thing, `tall` units high, as a group of its own.
pub fn prop(name: &str, tall: f32, given: Option<&str>) -> Result<Vec<Thing>> {
    let Some((_, usual, parts)) = PROPS.iter().find(|p| p.0 == name) else {
        return fail(format!("There is no prop {name:?}; there are: {}.", PROPS.map(|p| p.0).join(", ")));
    };
    let own = given.unwrap_or(usual);
    colour(own)?;
    let text = format!(r#"[{{"shape":"group","scale":{tall},"things":{}}}]"#, parts.replace("\"#\"", &format!("\"{own}\"")));
    serde_json::from_str(&text).or_else(|e| fail(format!("{name}: {e}")))
}
