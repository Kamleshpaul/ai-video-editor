//! Where a person talking sits beside, under or in front of a graphic, and how a clip moves from
//! one such place to the next.
use crate::model::*;
use serde::{Deserialize, Serialize};

/// A place for a clip on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// The whole canvas.
    #[default]
    Full,
    /// One side of the canvas, edge to edge; a graphic goes on the other.
    Top,
    Bottom,
    Left,
    Right,
    /// A small rounded card in a corner, over a graphic that fills the canvas.
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// A big rounded card in the middle, with what is on a track below showing around it.
    Framed,
}

impl Layout {
    pub const ALL: [Self; 10] = [
        Self::Full,
        Self::Top,
        Self::Bottom,
        Self::Left,
        Self::Right,
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Framed,
    ];

    pub fn is_card(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight | Self::BottomLeft | Self::BottomRight)
    }

    /// How big it is unless told otherwise: the share of the canvas a side takes, or how much of
    /// the canvas's width a card does.
    pub fn usual_size(self, canvas: &Canvas) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::Framed => 0.88,
            _ if self.is_card() => if canvas.width > canvas.height { 0.24 } else { 0.36 },
            _ => 0.5,
        }
    }

    /// What `size` may be.
    pub fn sizes(self) -> (f32, f32) {
        match self {
            Self::Full => (1.0, 1.0),
            // Wider, it would be the whole canvas.
            Self::Framed => (0.5, 0.98),
            _ if self.is_card() => (0.12, 0.6),
            _ => (0.2, 0.8),
        }
    }

    /// Puts `now` in this place, looking at `focus`. How see-through it is stays as it was.
    pub fn place(self, canvas: &Canvas, size: f32, focus: (f32, f32), now: Transform) -> Transform {
        let (cw, ch) = (canvas.width.max(1) as f32, canvas.height.max(1) as f32);
        let mut t = Transform { opacity: now.opacity, focus_x: focus.0, focus_y: focus.1, ..Transform::default() };
        let away = (1.0 - size) / 2.0;
        match self {
            Self::Full => {}
            Self::Top => (t.height, t.y) = (size, -away),
            Self::Bottom => (t.height, t.y) = (size, away),
            Self::Left => (t.width, t.x) = (size, -away),
            Self::Right => (t.width, t.x) = (size, away),
            Self::Framed => {
                (t.width, t.height) = (size, if cw > ch { size } else { size * 0.75 });
                t.corner_radius = 0.05;
            }
            Self::TopLeft | Self::TopRight | Self::BottomLeft | Self::BottomRight => {
                // A little taller than wide, as a face is, and never so tall that the upper and the
                // lower corner are one place.
                (t.width, t.height) = (size, (size * cw * 1.2 / ch).min(0.8));
                t.corner_radius = 0.05;
                // Apps draw their own buttons and words over the bottom of an upright video.
                let gap = 0.05 * cw.min(ch);
                let (side, above) = (gap / cw, gap / ch);
                let below = if ch > cw { 0.14 } else { above };
                let left = matches!(self, Self::TopLeft | Self::BottomLeft);
                t.x = if left { side + t.width / 2.0 - 0.5 } else { 0.5 - side - t.width / 2.0 };
                let top = matches!(self, Self::TopLeft | Self::TopRight);
                t.y = if top { above + t.height / 2.0 - 0.5 } else { 0.5 - below - t.height / 2.0 };
            }
        }
        t
    }

    /// The place `t` is in, whatever its size.
    pub fn of(canvas: &Canvas, t: &Transform) -> Option<Self> {
        let near = |a: f32, b: f32| (a - b).abs() < 0.004;
        Self::ALL.into_iter().find(|l| {
            let size = if matches!(l, Self::Top | Self::Bottom) { t.height } else { t.width };
            let p = l.place(canvas, size, (t.focus_x, t.focus_y), *t);
            near(p.x, t.x) && near(p.y, t.y) && near(p.width, t.width) && near(p.height, t.height) && near(t.scale, 1.0) && near(t.rotation, 0.0)
                && (*l == Self::Full || size < 0.999)
        })
    }
}

impl Transform {
    /// The same place on a canvas of another shape. A card keeps its own shape, and what was one
    /// above the other goes side by side when the canvas gets wide.
    pub fn on_canvas(self, from: &Canvas, to: &Canvas) -> Self {
        let Some(layout) = Layout::of(from, &self).filter(|l| *l != Layout::Full) else { return self };
        let size = if matches!(layout, Layout::Top | Layout::Bottom) { self.height } else { self.width };
        let wide = |c: &Canvas| c.width > c.height;
        let tall = |c: &Canvas| c.height > c.width;
        let there = match layout {
            Layout::Top if wide(to) && !wide(from) => Layout::Left,
            Layout::Bottom if wide(to) && !wide(from) => Layout::Right,
            Layout::Left if tall(to) && !tall(from) => Layout::Top,
            Layout::Right if tall(to) && !tall(from) => Layout::Bottom,
            same => same,
        };
        let (least, most) = there.sizes();
        let size = (size * there.usual_size(to) / layout.usual_size(from)).clamp(least, most);
        Self { corner_radius: self.corner_radius, ..there.place(to, size, (self.focus_x, self.focus_y), self) }
    }

    /// Between this and `to`: 0 is this one, 1 the other.
    pub fn toward(self, to: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            scale: mix(self.scale, to.scale),
            rotation: mix(self.rotation, to.rotation),
            opacity: mix(self.opacity, to.opacity),
            corner_radius: mix(self.corner_radius, to.corner_radius),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            focus_x: mix(self.focus_x, to.focus_x),
            focus_y: mix(self.focus_y, to.focus_y),
        }
    }
}

impl Project {
    /// The index of the track the story is on: v1.
    pub fn main_track(&self) -> Option<usize> {
        let first = || self.tracks.iter().position(|t| t.kind == TrackKind::Video);
        self.tracks.iter().position(|t| t.id == "v1").or_else(first)
    }

    /// Where `clip` is at `frame`: its own place, or on the way there from the clip before it.
    pub fn transform_at(&self, clip: &Clip, frame: Frame) -> Transform {
        let age = (frame - clip.start).max(0);
        let frames = clip.glide.min(clip.duration);
        if age >= frames {
            return clip.transform;
        }
        let before = self.tracks.iter().find_map(|t| {
            let at = t.clips.iter().position(|c| c.id == clip.id)?;
            t.clips.get(at.checked_sub(1)?).filter(|b| b.end() == clip.start)
        });
        let Some(before) = before else { return clip.transform };
        let t = age as f32 / frames as f32;
        let eased = if t < 0.5 { 4.0 * t.powi(3) } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 };
        before.transform.toward(clip.transform, eased)
    }
}
