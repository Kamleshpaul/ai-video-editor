//! Draws solid shapes: which one is nearest at every point of every pixel, and how the light
//! falls on it. A studio with a big lamp up on the left, strips of light at the sides, and soft
//! light from everywhere.
use super::math::*;
use super::shape::Mesh;
use crate::ThumbImage;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    Matte,
    /// Like good plastic.
    #[default]
    Soft,
    Glossy,
    Metal,
    /// Its own light: the colour exactly as given, without shade.
    Flat,
    /// As in a cartoon: one colour in the light and one out of it, with nothing in between.
    Toon,
}

/// A picture on a surface, in ever smaller sizes. Kept the way files are, darkened where it is
/// see-through, and made into light when it is looked at: as light it takes four times the room.
pub struct Skin {
    sizes: Vec<(usize, usize, Vec<[u8; 4]>)>,
}

impl Skin {
    pub fn new(img: &ThumbImage) -> Self {
        let t = tables();
        let pixels = img.rgba.as_chunks::<4>().0.iter().map(|p| {
            if matches!(p[3], 0 | 255) {
                return *p;
            }
            // Mixed as light, not as it is written.
            let a = f32::from(p[3]) / 255.0;
            let back = |v: u8| byte(t.written(linear((f32::from(v) / 255.0 / a).min(1.0)) * a));
            [back(p[0]), back(p[1]), back(p[2]), p[3]]
        });
        let mut sizes = vec![(img.width.max(1) as usize, img.height.max(1) as usize, pixels.collect::<Vec<_>>())];
        while let Some((w, h, big)) = sizes.last().filter(|(w, h, _)| w.min(h) > &1) {
            let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
            let mut small = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let at = |dx: usize, dy: usize| big[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    small.push(std::array::from_fn(|i| {
                        if i == 3 {
                            (four.iter().map(|p| u32::from(p[3])).sum::<u32>() / 4) as u8
                        } else {
                            byte(t.written(four.iter().map(|p| t.light[p[i] as usize]).sum::<f32>() * 0.25))
                        }
                    }));
                }
            }
            sizes.push((nw, nh, small));
        }
        Self { sizes }
    }

    pub fn shape(&self) -> f32 {
        self.sizes[0].0 as f32 / self.sizes[0].1 as f32
    }

    /// `per` is how many of its own pixels lie across one on screen.
    fn at(&self, uv: [f32; 2], per: f32) -> [f32; 4] {
        let which = per.max(1.0).log2();
        let low = (which.floor() as usize).min(self.sizes.len() - 1);
        let high = (low + 1).min(self.sizes.len() - 1);
        let k = which.fract();
        let a = self.in_size(low, uv);
        if k < 0.004 || low == high {
            return a;
        }
        let b = self.in_size(high, uv);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    }

    fn in_size(&self, which: usize, uv: [f32; 2]) -> [f32; 4] {
        let (w, h, all) = &self.sizes[which];
        let (x, y) = ((uv[0] * *w as f32 - 0.5).clamp(0.0, *w as f32 - 1.0), (uv[1] * *h as f32 - 0.5).clamp(0.0, *h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let light = &tables().light;
        let p = |x: usize, y: usize| {
            let p = all[y * w + x];
            [light[p[0] as usize], light[p[1] as usize], light[p[2] as usize], f32::from(p[3]) / 255.0]
        };
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// Something to draw.
#[derive(Clone, Copy)]
pub struct Piece<'a> {
    pub mesh: &'a Mesh,
    pub pose: Pose,
    /// Linear light, not as written in a file.
    pub colour: [f32; 3],
    pub finish: Finish,
    pub skin: Option<&'a Skin>,
}

pub struct View {
    pub width: usize,
    pub height: usize,
    /// From the world to in front of the eye, which looks along -z.
    pub eye: Pose,
    /// Pixels per unit at one unit away.
    pub near: f32,
    /// How high the floor is that shadows fall on.
    pub floor: Option<f32>,
    /// What is behind everything; see-through when there is none.
    pub behind: Option<Behind>,
    /// A dark line round everything that isn't `Flat`, this many pixels wide.
    pub line: f32,
}

/// A sky from top to bottom, and the ground where there is a floor.
#[derive(Clone, Copy, Debug)]
pub struct Behind {
    pub sky: [[f32; 3]; 2],
    pub ground: Option<[f32; 3]>,
}

/// The colour of the lines, as light.
const INK: [f32; 3] = [0.008, 0.006, 0.011];

pub fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn written(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn byte(v: f32) -> u8 {
    (v * 255.0 + 0.5) as u8
}

/// [`linear`] and [`written`] looked up: working them out for every pixel takes too long.
struct Tables {
    light: [f32; 256],
    written: Vec<f32>,
}

impl Tables {
    const STEPS: usize = 4096;

    /// `v` is 0 to 1.
    fn written(&self, v: f32) -> f32 {
        let at = v.clamp(0.0, 1.0) * Self::STEPS as f32;
        let i = (at as usize).min(Self::STEPS - 1);
        self.written[i] + (self.written[i + 1] - self.written[i]) * (at - i as f32)
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables {
        light: std::array::from_fn(|v| linear(v as f32 / 255.0)),
        written: (0..=Tables::STEPS).map(|v| written(v as f32 / Tables::STEPS as f32)).collect(),
    })
}

/// Does `work` on each of `parts`, as many at once as there are cores. `own` is what each of
/// those keeps for itself.
fn together<T: Send, S>(parts: impl ExactSizeIterator<Item = T> + Send, own: impl Fn() -> S + Sync, work: impl Fn(&mut S, usize, T) + Sync) {
    let hands = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8).min(parts.len());
    if hands < 4 {
        // Done before the others would have started.
        let mut own = own();
        parts.enumerate().for_each(|(i, part)| work(&mut own, i, part));
        return;
    }
    let parts = Mutex::new(parts.enumerate());
    std::thread::scope(|s| {
        for _ in 0..hands {
            s.spawn(|| {
                let mut own = own();
                loop {
                    let next = parts.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some((i, part)) = next else { break };
                    work(&mut own, i, part);
                }
            });
        }
    });
}

const LAMP: V3 = [-0.38, 0.62, 0.686];
const TAPS: usize = 8;
/// Where in a pixel it is looked at, so edges come out smooth.
const SPOTS: [[f32; 2]; TAPS] = [
    [0.0625, -0.1875], [-0.0625, 0.1875], [0.3125, 0.0625], [-0.1875, -0.3125],
    [-0.3125, 0.3125], [-0.4375, -0.0625], [0.1875, 0.4375], [0.4375, -0.4375],
];
const NOTHING: u32 = u32::MAX;
const CLOSEST: f32 = 0.5;

/// A corner ready to be looked at.
#[derive(Clone, Copy)]
struct Seen {
    x: f32,
    y: f32,
    /// One over how far away: goes evenly across the screen.
    inv: f32,
    /// Where it is in the world, which way it faces, and where on its picture.
    own: [f32; 8],
}

impl Seen {
    fn world(&self) -> V3 {
        [self.own[0], self.own[1], self.own[2]]
    }

    fn normal(&self) -> V3 {
        [self.own[3], self.own[4], self.own[5]]
    }
}

struct Face {
    piece: u32,
    corners: [Seen; 3],
    /// For each corner, how much of it a point has: `a x + b y + c`, counted from `from` as
    /// small triangles far from the corner of the picture would lose their exactness.
    edges: [[f32; 3]; 3],
    inv: [f32; 3],
    from: [f32; 2],
    /// Pixels of its picture across one on screen.
    per: f32,
    top: i32,
    bottom: i32,
    left: i32,
    right: i32,
}

fn face(piece: u32, c: [Seen; 3], (w, h): (usize, usize), skin: Option<&Skin>) -> Option<Face> {
    let area = (c[1].x - c[0].x) * (c[2].y - c[0].y) - (c[1].y - c[0].y) * (c[2].x - c[0].x);
    if area.abs() < 1e-7 || !area.is_finite() {
        return None;
    }
    let edges: [[f32; 3]; 3] = std::array::from_fn(|i| {
        let (p, q) = (c[(i + 1) % 3], c[(i + 2) % 3]);
        [(p.y - q.y) / area, (q.x - p.x) / area, if i == 0 { 1.0 } else { 0.0 }]
    });
    let across = |k: usize| edges[1][k] * (c[1].inv - c[0].inv) + edges[2][k] * (c[2].inv - c[0].inv);
    let inv = [across(0), across(1), c[0].inv];
    // From one pixel before it to one after, within the picture.
    let ends = |f: fn(&Seen) -> f32, most: usize| {
        let (lo, hi) = c.iter().map(f).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        ((lo.floor() - 1.0).max(0.0) as i32, (hi.ceil() + 1.0).clamp(0.0, most as f32) as i32)
    };
    let ((left, right), (top, bottom)) = (ends(|s| s.x, w), ends(|s| s.y, h));
    if left >= right || top >= bottom {
        return None;
    }
    let per = skin.map_or(1.0, |s| {
        let (sw, sh) = (s.sizes[0].0 as f32, s.sizes[0].1 as f32);
        let uv = |i: usize| [c[i].own[6] * sw, c[i].own[7] * sh];
        let (a, b, d) = (uv(0), uv(1), uv(2));
        let own = (b[0] - a[0]) * (d[1] - a[1]) - (b[1] - a[1]) * (d[0] - a[0]);
        (own / area).abs().sqrt()
    });
    Some(Face { piece, corners: c, edges, inv, from: [c[0].x, c[0].y], per, top, bottom, left, right })
}

impl View {
    /// Where a corner is in the picture, and how far away.
    fn see(&self, world: V3, normal: V3, uv: [f32; 2]) -> (Seen, f32) {
        let from_eye = self.eye.point(world);
        let away = -from_eye[2];
        let inv = 1.0 / away.max(CLOSEST);
        let k = self.near * inv;
        let own = [world[0], world[1], world[2], normal[0], normal[1], normal[2], uv[0], uv[1]];
        (Seen { x: self.width as f32 * 0.5 + from_eye[0] * k, y: self.height as f32 * 0.5 - from_eye[1] * k, inv, own }, away)
    }

    /// The columns and rows some points of the scene lie in, or all when one is beside the eye.
    fn around(&self, points: &[V3]) -> (Range<usize>, Range<usize>) {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in points {
            let (s, away) = self.see(*p, [0.0; 3], [0.0; 2]);
            if away <= CLOSEST {
                return (0..self.width, 0..self.height);
            }
            for (i, v) in [s.x, s.y].into_iter().enumerate() {
                (lo[i], hi[i]) = (lo[i].min(v), hi[i].max(v));
            }
        }
        let ends = |i: usize, most: usize| (lo[i].floor() - 1.0).clamp(0.0, most as f32) as usize..(hi[i].ceil() + 1.0).clamp(0.0, most as f32) as usize;
        (ends(0, self.width), ends(1, self.height))
    }

    /// What is left of a triangle that comes too close to the eye: its corners, in order.
    fn in_front(&self, c: [(Seen, f32); 3]) -> Vec<Seen> {
        let mut kept = Vec::with_capacity(4);
        for i in 0..3 {
            let ((a, from), (b, to)) = (c[i], c[(i + 1) % 3]);
            if from > CLOSEST {
                kept.push(a);
            }
            if (from > CLOSEST) != (to > CLOSEST) {
                let k = (CLOSEST - from) / (to - from);
                let [x, y, z, nx, ny, nz, u, v]: [f32; 8] = std::array::from_fn(|i| a.own[i] + (b.own[i] - a.own[i]) * k);
                kept.push(self.see([x, y, z], [nx, ny, nz], [u, v]).0);
            }
        }
        kept
    }
}

/// How far the lamp's light gets, seen from the lamp; and the same from straight above.
struct Shade {
    side: usize,
    across: V3,
    up: V3,
    toward: V3,
    middle: V3,
    /// Pixels per unit.
    k: f32,
    nearest: Vec<f32>,
    /// Where to look for something in the way, around a point: spread like the seeds of a
    /// sunflower, turned differently for the pixels beside each other.
    looks: [[[f32; 2]; LOOKS]; TURNS],
}

const LOOKS: usize = 14;
const TURNS: usize = 16;
/// How far the edge of a shadow fades.
const SOFT: f32 = 0.16;

impl Shade {
    fn new(faces: &[[V3; 3]], toward: V3, side: usize, room: f32) -> Self {
        let across = unit(cross(if toward[1].abs() > 0.95 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] }, toward));
        let up = cross(toward, across);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in faces.iter().flatten() {
            for i in 0..3 {
                (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i]));
            }
        }
        let middle = times(add(lo, hi), 0.5);
        let reach = faces.iter().flatten().map(|p| dot(sub(*p, middle), sub(*p, middle))).fold(0.01, f32::max).sqrt() + room;
        let k = side as f32 / (2.0 * reach);
        let looks = std::array::from_fn(|turn| {
            let (s, c) = (turn as f32 * 0.39).sin_cos();
            std::array::from_fn(|i| {
                let (r, a) = (((i as f32 + 0.5) / LOOKS as f32).sqrt() * SOFT * k, i as f32 * 2.399_963);
                let (dx, dy) = (r * a.cos(), r * a.sin());
                [dx * c - dy * s, dx * s + dy * c]
            })
        });
        let mut s = Self { side, across, up, toward, middle, k, nearest: Vec::new(), looks };
        const ROWS: usize = 64;
        let mut touch: Vec<Vec<[V3; 3]>> = vec![Vec::new(); side.div_ceil(ROWS)];
        for f in faces {
            let f = f.map(|p| s.place(p));
            let (lo, hi) = (f[0][1].min(f[1][1]).min(f[2][1]), f[0][1].max(f[1][1]).max(f[2][1]));
            let last = touch.len() - 1;
            for strip in &mut touch[(lo.max(0.0) as usize / ROWS).min(last)..=(hi.ceil().max(0.0) as usize / ROWS).min(last)] {
                strip.push(f);
            }
        }
        let mut nearest = vec![f32::MIN; side * side];
        together(nearest.chunks_mut(side * ROWS), || (), |_, i, strip| touch[i].iter().for_each(|f| farthest(f, strip, side, i * ROWS)));
        s.nearest = nearest;
        s
    }

    fn place(&self, p: V3) -> V3 {
        let p = sub(p, self.middle);
        let half = self.side as f32 * 0.5;
        [dot(p, self.across) * self.k + half, dot(p, self.up) * self.k + half, dot(p, self.toward)]
    }

    /// How much of the lamp is seen from a point: 0 none, 1 all.
    fn lit(&self, p: V3, turn: usize) -> f32 {
        let at = self.place(p);
        let free = at[2] + 0.05 + SOFT * 1.25;
        let side = self.side as u32;
        let mut seen = 0;
        for [dx, dy] in &self.looks[turn % TURNS] {
            let (x, y) = ((at[0] + dx) as i32, (at[1] + dy) as i32);
            // Outside there is nothing in the way.
            let out = (x as u32 >= side) | (y as u32 >= side);
            seen += u32::from(out || self.nearest[(y as u32 * side + x as u32) as usize] <= free);
        }
        seen as f32 / LOOKS as f32
    }

    /// The same for a cartoon, whose shadows have clean edges: 0, 1, or on the edge.
    fn hard(&self, p: V3) -> f32 {
        let at = self.place(p);
        let free = at[2] + 0.05 + SOFT * 1.25;
        let side = self.side as u32;
        let free = |[dx, dy]: [f32; 2]| {
            let (x, y) = ((at[0] + dx).floor() as i32 as u32, (at[1] + dy).floor() as i32 as u32);
            x >= side || y >= side || self.nearest[(y * side + x) as usize] <= free
        };
        let looks = &self.looks[0];
        // Far from an edge the outermost ones agree.
        let first = free(looks[LOOKS - 1]);
        if looks[LOOKS - 5..LOOKS - 1].iter().all(|l| free(*l) == first) {
            return f32::from(u8::from(first));
        }
        step(looks.iter().filter(|l| free(**l)).count() as f32 / LOOKS as f32, 0.25, 0.75)
    }
}

/// Marks how near to the lamp a triangle comes, in the rows of `strip`, which begins at `from`.
fn farthest([a, b, c]: &[V3; 3], strip: &mut [f32], side: usize, from: usize) {
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-9 || !area.is_finite() {
        return;
    }
    let ends = |i: usize, least: usize, most: usize| {
        let (lo, hi) = (a[i].min(b[i]).min(c[i]), a[i].max(b[i]).max(c[i]));
        ((lo.floor().max(0.0) as usize).max(least), (hi.ceil().max(0.0) as usize + 1).min(most))
    };
    let rows = strip.len() / side;
    let ((x0, x1), (y0, y1)) = (ends(0, 0, side), ends(1, from, from + rows));
    // How much of `a` and `b` a point has changes by this for each step to the right.
    let (du, dv) = ((b[1] - c[1]) / area, (c[1] - a[1]) / area);
    let dd = du * (a[2] - c[2]) + dv * (b[2] - c[2]);
    for y in y0..y1 {
        let py = y as f32;
        let at = |px: f32| (((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) / area, ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) / area);
        let (u0, v0) = at(x0 as f32);
        let d0 = a[2] * u0 + b[2] * v0 + c[2] * (1.0 - u0 - v0);
        for (i, d) in strip[(y - from) * side..][..side][x0.min(x1)..x1].iter_mut().enumerate() {
            let i = i as f32;
            let (u, v) = (u0 + du * i, v0 + dv * i);
            let inside = (u >= -0.02) & (v >= -0.02) & (1.0 - u - v >= -0.02);
            let here = d0 + dd * i;
            *d = if inside & (here > *d) { here } else { *d };
        }
    }
}

/// How dark the floor is under things: darker the nearer they are to it.
struct Ground {
    from: Shade,
    dark: Vec<f32>,
    /// The corners on the floor of the part that isn't light.
    ends: [V3; 4],
}

impl Ground {
    fn new(faces: &[[V3; 3]], floor: f32) -> Self {
        const SIDE: usize = 192;
        // Seen from below, which is where the floor is.
        let from = Shade::new(faces, [0.0, -1.0, 0.0], SIDE, 2.5);
        let mut dark: Vec<f32> = from
            .nearest
            .iter()
            .map(|d| if *d == f32::MIN { 0.0 } else { (1.0 - (from.middle[1] - d - floor).max(0.0) / 3.5).clamp(0.0, 1.0) })
            .collect();
        let r = ((0.32 * from.k) as usize).max(1);
        for _ in 0..3 {
            dark = across(&dark, SIDE, r);
            dark = across(&dark, SIDE, r);
        }
        let (mut lo, mut hi) = ([SIDE; 2], [0; 2]);
        for (i, _) in dark.iter().enumerate().filter(|(_, d)| **d > 1e-3) {
            for (k, v) in [i % SIDE, i / SIDE].into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
            }
        }
        let half = SIDE as f32 * 0.5;
        // A cell more on every side, as what lies between them is mixed.
        let at = |x: f32, y: f32| {
            let on = add(times(from.across, (x - half) / from.k), times(from.up, (y - half) / from.k));
            let p = add(from.middle, on);
            [p[0], floor, p[2]]
        };
        let [x0, y0, x1, y1] = [lo[0] as f32 - 1.0, lo[1] as f32 - 1.0, hi[0] as f32 + 2.0, hi[1] as f32 + 2.0];
        Self { ends: [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)], from, dark }
    }

    fn at(&self, p: V3) -> f32 {
        let (q, side) = (self.from.place(p), self.from.side);
        let (x, y) = (q[0] - 0.5, q[1] - 0.5);
        if x < 0.0 || y < 0.0 || x as usize + 1 >= side || y as usize + 1 >= side {
            return 0.0;
        }
        let (x0, y0) = (x as usize, y as usize);
        let v = |x: usize, y: usize| self.dark[y * side + x];
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        (v(x0, y0) * (1.0 - fx) + v(x0 + 1, y0) * fx) * (1.0 - fy) + (v(x0, y0 + 1) * (1.0 - fx) + v(x0 + 1, y0 + 1) * fx) * fy
    }
}

/// Averages over `r` to each side along the rows, and turns the picture: twice does both ways.
fn across(from: &[f32], side: usize, r: usize) -> Vec<f32> {
    let mut to = vec![0.0; from.len()];
    for y in 0..side {
        let row = &from[y * side..(y + 1) * side];
        let mut sum: f32 = row[..=r.min(side - 1)].iter().sum();
        for x in 0..side {
            to[x * side + y] = sum / (2 * r + 1) as f32;
            sum += row.get(x + r + 1).copied().unwrap_or(0.0) - if x >= r { row[x - r] } else { 0.0 };
        }
    }
    to
}

/// What a mirror facing this way would show of the studio; `blur` 0 is a perfect one.
fn studio(d: V3, blur: f32) -> f32 {
    let soft = 0.04 + blur * 0.9;
    let edge = |v: f32, at: f32| ((v - at) / soft + 0.5).clamp(0.0, 1.0);
    let smooth = |v: f32| v * v * (3.0 - 2.0 * v);
    // The room: dark below, lighter above.
    let room = 0.16 + 0.34 * smooth(((d[1] + 0.7) / 1.7).clamp(0.0, 1.0));
    let lamp = smooth(edge(dot(d, LAMP), 0.90)) * (2.6 - 1.5 * blur);
    // A tall strip on each side, and one along the ceiling behind the viewer.
    let tall = smooth(edge(0.85 - d[1].abs(), 0.0));
    let sides = if tall > 0.0 {
        let turn = d[0].atan2(d[2]);
        let strip = |at: f32, wide: f32| smooth(edge(wide - (turn - at).abs(), 0.0));
        (strip(1.25, 0.26) * 1.3 + strip(-1.75, 0.2)) * tall
    } else {
        0.0
    };
    let above = smooth(edge(0.12 - (d[1] - 0.52).abs(), 0.0)) * smooth(edge(d[2], 0.1)) * 0.5;
    // A wide soft light round the viewer, so flat metal facing them isn't dark.
    let front = 0.62 * smooth(((d[2] - 0.55) / 0.45).clamp(0.0, 1.0)) * (0.7 + 0.9 * d[1] - 0.6 * d[0]).max(0.1);
    room + front + (lamp + sides + above) * (1.0 - 0.45 * blur)
}

fn shine(finish: Finish) -> (f32, f32) {
    match finish {
        Finish::Matte => (0.9, 0.02),
        Finish::Soft => (0.45, 0.045),
        Finish::Glossy => (0.06, 0.06),
        Finish::Metal => (0.16, 1.0),
        Finish::Flat | Finish::Toon => (1.0, 0.0),
    }
}

/// The light a point sends to the eye.
fn light(p: &Piece, at: V3, n: V3, to_eye: V3, uv: [f32; 2], per: f32, lit: f32) -> [f32; 3] {
    let mut own = p.colour;
    let mut finish = p.finish;
    if let Some(skin) = p.skin {
        let s = skin.at(uv, per);
        own = std::array::from_fn(|i| s[i] + own[i] * (1.0 - s[3]));
        // Screens and prints keep their colours.
        if finish == Finish::Metal {
            finish = Finish::Glossy;
        }
    }
    if finish == Finish::Flat {
        return own;
    }
    if finish == Finish::Toon {
        let k = step(dot(n, LAMP), 0.08, 0.14) * lit;
        return std::array::from_fn(|i| own[i] * (DIM[i] + (1.0 - DIM[i]) * k));
    }
    let (blur, facing) = shine(finish);
    let seen = dot(n, to_eye).max(0.0);
    let mut back = sub(times(n, 2.0 * dot(n, to_eye)), to_eye);
    if finish == Finish::Metal {
        // A flat face would mirror one spot and look painted: bend it a little, as real metal is.
        back = unit(add(back, [at[0] * 0.05, at[1] * 0.11 + at[0] * 0.03, 0.0]));
    }
    let glance = (1.0 - seen).powi(5);
    let mirror = studio(back, blur) * (0.35 + 0.65 * lit);
    if finish == Finish::Metal {
        return std::array::from_fn(|i| held((own[i] + (1.0 - own[i]) * glance * 0.7) * mirror * 1.15 + own[i] * 0.04));
    }
    let around = 0.40 + 0.14 * n[1] + 0.05 * n[2] + 0.04 * (at[1] * 0.1).clamp(-1.0, 1.0);
    let lamp = 0.86 * dot(n, LAMP).max(0.0) * lit;
    // A weaker lamp low on the right fills what the big one leaves dark.
    let fill = 0.12 * dot(n, [0.75, -0.1, 0.65]).max(0.0);
    let all = around + lamp + fill;
    let gloss = facing + (1.0 - facing) * glance * (1.0 - blur) * 0.6;
    std::array::from_fn(|i| held(own[i] * all * (1.0 - gloss) + mirror * gloss))
}

/// What is left of a colour in a cartoon's shadow: a little cooler.
const DIM: [f32; 3] = [0.50, 0.47, 0.60];

fn step(v: f32, from: f32, to: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Bright light rolls off instead of being cut.
fn held(v: f32) -> f32 {
    if v <= 0.8 { v } else { 0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp()) }
}

pub fn draw(view: &View, pieces: &[Piece]) -> ThumbImage {
    let (w, h) = (view.width, view.height);
    let eye_at = {
        // Where the eye is in the world: its pose the other way round.
        let e = &view.eye;
        let back = times(e.at, -1.0);
        [dot(e.x, back), dot(e.y, back), dot(e.z, back)]
    };
    let mut faces: Vec<Face> = Vec::new();
    let mut solid: Vec<[V3; 3]> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let normals = p.pose.for_normals();
        let seen: Vec<(Seen, f32)> = p.mesh.corners.iter().map(|c| view.see(p.pose.point(c.at), unit(normals.way(c.normal)), c.uv)).collect();
        for f in &p.mesh.faces {
            let c = f.map(|i| seen[i as usize]);
            solid.push(c.map(|c| c.0.world()));
            // The far side of a solid can't be seen.
            if c.iter().all(|(s, _)| dot(s.normal(), unit(sub(eye_at, s.world()))) < -0.08) {
                continue;
            }
            if c.iter().all(|c| c.1 > CLOSEST) {
                faces.extend(face(i as u32, c.map(|c| c.0), (w, h), p.skin));
            } else {
                let kept = view.in_front(c);
                faces.extend((2..kept.len()).filter_map(|n| face(i as u32, [kept[0], kept[n - 1], kept[n]], (w, h), p.skin)));
            }
        }
    }
    // The lines are the insides of slightly larger copies, which only show beyond the edges.
    let mut pieces = pieces.to_vec();
    for i in (0..pieces.len()).filter(|_| view.line > 0.0) {
        let p = pieces[i];
        if p.finish == Finish::Flat {
            continue;
        }
        let normals = p.pose.for_normals();
        let seen: Vec<(Seen, f32)> = p
            .mesh
            .corners
            .iter()
            .map(|c| {
                let (at, n) = (p.pose.point(c.at), unit(normals.way(c.normal)));
                let away = -view.eye.point(at)[2];
                view.see(add(at, times(n, view.line * away.max(CLOSEST) / view.near)), n, c.uv)
            })
            .collect();
        for f in &p.mesh.faces {
            let c = f.map(|i| seen[i as usize]);
            if c.iter().all(|c| c.1 > CLOSEST) && c.iter().map(|(s, _)| dot(s.normal(), unit(sub(eye_at, s.world())))).sum::<f32>() < 0.0 {
                faces.extend(face(pieces.len() as u32, c.map(|c| c.0), (w, h), None));
            }
        }
        pieces.push(Piece { colour: INK, finish: Finish::Flat, skin: None, ..p });
    }
    let pieces = &pieces[..];
    let mut rgba = vec![0_u8; w * h * 4];
    if solid.is_empty() {
        if view.behind.is_none() {
            return ThumbImage { width: w as u32, height: h as u32, rgba };
        }
        solid.push([[0.0; 3]; 3]);
    }
    let lamp = Shade::new(&solid, LAMP, 1024, 0.2);
    let ground = view.floor.map(|y| (y, Ground::new(&solid, y)));
    const ROWS: usize = 24;
    // Which triangles touch which rows, so each strip looks only at its own.
    let mut touch: Vec<Vec<u32>> = vec![Vec::new(); h.div_ceil(ROWS)];
    for (i, f) in faces.iter().enumerate() {
        for strip in &mut touch[f.top as usize / ROWS..=(f.bottom as usize - 1) / ROWS] {
            strip.push(i as u32);
        }
    }
    let shaded = ground.as_ref().map_or((0..0, 0..0), |(_, g)| view.around(&g.ends));
    let scene = Scene { view, pieces, faces: &faces, lamp: &lamp, ground: ground.as_ref(), shaded, eye_at };
    together(rgba.chunks_mut(w * ROWS * 4), || vec![Spot::EMPTY; w * ROWS], |spots, i, strip| scene.strip(i * ROWS, &touch[i], strip, spots));
    ThumbImage { width: w as u32, height: h as u32, rgba }
}

/// What is nearest at each of the points of a pixel, and one over how far away.
#[derive(Clone, Copy)]
#[repr(align(64))]
struct Spot {
    near: [f32; TAPS],
    who: [u32; TAPS],
}

impl Spot {
    const EMPTY: Self = Self { near: [0.0; TAPS], who: [NOTHING; TAPS] };
}

struct Scene<'a> {
    view: &'a View,
    pieces: &'a [Piece<'a>],
    faces: &'a [Face],
    lamp: &'a Shade,
    ground: Option<&'a (f32, Ground)>,
    /// The columns and rows the floor's shadow is in.
    shaded: (Range<usize>, Range<usize>),
    eye_at: V3,
}

impl Scene<'_> {
    /// Draws the rows of `out`, which begins at row `from`.
    fn strip(&self, from: usize, touch: &[u32], out: &mut [u8], spots: &mut [Spot]) {
        let w = self.view.width;
        let rows = out.len() / (w * 4);
        // How much of each row has anything in it: the rest needn't be looked at.
        let mut used = [(w, 0_usize); 64];
        let used = &mut used[..rows];
        if self.view.behind.is_some() {
            used.fill((0, w));
        }
        let own = |f: &Face| (f.top.max(from as i32) as usize - from, f.bottom.min((from + rows) as i32) as usize - from);
        for &id in touch {
            let f = &self.faces[id as usize];
            let (top, bottom) = own(f);
            for (lo, hi) in &mut used[top..bottom] {
                (*lo, *hi) = ((*lo).min(f.left as usize), (*hi).max(f.right as usize));
            }
        }
        for (y, (lo, hi)) in used.iter().enumerate().filter(|(_, (lo, hi))| lo < hi) {
            spots[y * w + lo..y * w + hi].fill(Spot::EMPTY);
        }
        for &id in touch {
            let f = &self.faces[id as usize];
            let (top, bottom) = own(f);
            self.fill(f, id, from, (top, bottom), spots);
        }
        for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
            let (lo, hi) = used[y];
            let row = row.as_chunks_mut::<4>().0;
            for x in lo..hi {
                self.pixel(&spots[y * w + x], x, from + y, &mut row[x]);
            }
            let (columns, rows) = &self.shaded;
            for x in columns.clone().filter(|x| rows.contains(&(from + y)) && !(lo..hi).contains(x)) {
                if let Some(dark) = self.shadow(x, from + y) {
                    row[x][3] = byte(dark);
                }
            }
        }
    }

    /// Marks where a triangle is the nearest thing, in rows `top` to `bottom` after `from`.
    fn fill(&self, f: &Face, id: u32, from: usize, (top, bottom): (usize, usize), spots: &mut [Spot]) {
        let w = self.view.width;
        let shifted = |e: &[f32; 3]| -> [f32; TAPS] { std::array::from_fn(|t| e[0] * SPOTS[t][0] + e[1] * SPOTS[t][1]) };
        let (edges, inv) = (f.edges.each_ref().map(shifted), shifted(&f.inv));
        for y in top..bottom {
            let py = (from + y) as f32 + 0.5 - f.from[1];
            // The pixels of this row that all three edges leave room for, and one more each side.
            let (mut lo, mut hi) = (f.left as f32, f.right as f32);
            let mut none = false;
            for e in &f.edges {
                // Half a pixel away at most, any way.
                let least = -(e[0].abs() + e[1].abs()) * 0.5 - (e[1] * py + e[2]);
                if e[0].abs() < 1e-12 {
                    none |= least > 0.0;
                } else {
                    let x = least / e[0] + f.from[0] - 0.5;
                    if e[0] > 0.0 { lo = lo.max(x - 1.0) } else { hi = hi.min(x + 2.0) }
                }
            }
            if none || lo >= hi {
                continue;
            }
            for x in lo as usize..(hi as usize).min(f.right as usize) {
                let px = x as f32 + 0.5 - f.from[0];
                let [a, b, c] = f.edges.each_ref().map(|e| e[0] * px + e[1] * py + e[2]);
                let near = f.inv[0] * px + f.inv[1] * py + f.inv[2];
                let spot = &mut spots[y * w + x];
                for t in 0..TAPS {
                    let inside = (a + edges[0][t] >= 0.0) & (b + edges[1][t] >= 0.0) & (c + edges[2][t] >= 0.0);
                    let near = near + inv[t];
                    let wins = inside & (near > spot.near[t]);
                    spot.near[t] = if wins { near } else { spot.near[t] };
                    spot.who[t] = if wins { id } else { spot.who[t] };
                }
            }
        }
    }

    fn pixel(&self, spot: &Spot, x: usize, y: usize, px: &mut [u8; 4]) {
        let taps = &spot.who;
        let mut sum = [0.0_f32; 4];
        // How well the last thing here is lit: the faces of one are too close together to differ.
        let mut lit = None;
        if taps.iter().all(|t| *t == taps[0]) {
            if taps[0] != NOTHING {
                let [r, g, b] = self.shade(&self.faces[taps[0] as usize], x, y, &mut lit);
                sum = [r, g, b, 1.0];
            }
        } else {
            for (i, t) in taps.iter().enumerate() {
                // Each face once, however many of the points it covers.
                if *t == NOTHING || taps[..i].contains(t) {
                    continue;
                }
                let share = taps[i..].iter().filter(|o| *o == t).count() as f32 / TAPS as f32;
                let c = self.shade(&self.faces[*t as usize], x, y, &mut lit);
                for k in 0..3 {
                    sum[k] += c[k] * share;
                }
                sum[3] += share;
            }
        }
        let bare = taps.iter().filter(|t| **t == NOTHING).count();
        if bare > 0 {
            let share = bare as f32 / TAPS as f32;
            if let Some(behind) = &self.view.behind {
                let c = self.behind(behind, x, y);
                for k in 0..3 {
                    sum[k] += c[k] * share;
                }
                sum[3] += share;
            } else if let Some(dark) = self.shadow(x, y) {
                sum[3] += dark * share;
            }
        }
        if sum[3] <= 0.0 {
            return;
        }
        let a = sum[3].min(1.0);
        for k in 0..3 {
            // Mixed as light, but stored the way pictures are: written, then times `a`.
            px[k] = byte(tables().written(sum[k] / a) * a);
        }
        px[3] = byte(a);
    }

    fn shade(&self, f: &Face, x: usize, y: usize, known: &mut Option<(u32, f32)>) -> [f32; 3] {
        let (px, py) = (x as f32 + 0.5 - f.from[0], y as f32 + 0.5 - f.from[1]);
        // The middle of the pixel may lie just outside.
        let e = f.edges.map(|e| (e[0] * px + e[1] * py + e[2]).max(0.0));
        let parts: [f32; 3] = std::array::from_fn(|i| e[i] * f.corners[i].inv);
        let all = 1.0 / (parts[0] + parts[1] + parts[2]).max(1e-9);
        let [a, b, c] = &f.corners;
        let own: [f32; 8] = std::array::from_fn(|i| (a.own[i] * parts[0] + b.own[i] * parts[1] + c.own[i] * parts[2]) * all);
        let at = [own[0], own[1], own[2]];
        let mut n = unit([own[3], own[4], own[5]]);
        let uv = [own[6], own[7]];
        let to_eye = unit(sub(self.eye_at, at));
        let seen = dot(n, to_eye);
        if seen < 0.0 {
            n = unit(sub(n, times(to_eye, seen)));
        }
        let piece = &self.pieces[f.piece as usize];
        let lit = match *known {
            _ if piece.finish == Finish::Flat || dot(n, LAMP) <= 0.0 => 1.0,
            Some((who, lit)) if who == f.piece => lit,
            _ => {
                let from = add(at, times(n, 0.03));
                let lit = if piece.finish == Finish::Toon { self.lamp.hard(from) } else { self.lamp.lit(from, x * 7 + y * 13) };
                *known = Some((f.piece, lit));
                lit
            }
        };
        light(piece, at, n, to_eye, uv, f.per, lit)
    }

    /// The sky or the ground at a pixel.
    fn behind(&self, b: &Behind, x: usize, y: usize) -> [f32; 3] {
        let v = self.view;
        let mut end = v.height as f32;
        if b.ground.is_some() && v.eye.y[1].abs() > 1e-3 {
            // The sky's last colour is where it meets the ground.
            end = (end * 0.5 - v.eye.y[2] / v.eye.y[1] * v.near).clamp(1.0, end);
        }
        let down = ((y as f32 + 0.5) / end).min(1.0);
        let sky: [f32; 3] = std::array::from_fn(|i| b.sky[0][i] + (b.sky[1][i] - b.sky[0][i]) * down);
        let (Some(ground), Some((p, far))) = (b.ground, self.on_floor(x, y)) else { return sky };
        let k = self.lamp.hard(add(p, [0.0, 0.03, 0.0])) * (1.0 - self.shadow(x, y).unwrap_or(0.0) * 0.35);
        // Far away it turns into the sky.
        let haze = step(far, 70.0, 700.0);
        std::array::from_fn(|i| {
            let own = ground[i] * (DIM[i] + (1.0 - DIM[i]) * k);
            own + (b.sky[1][i] - own) * haze
        })
    }

    /// Where on the floor a pixel looks, and how far away that is.
    fn on_floor(&self, x: usize, y: usize) -> Option<(V3, f32)> {
        let (floor, _) = self.ground?;
        let v = self.view;
        let way = [(x as f32 + 0.5 - v.width as f32 * 0.5) / v.near, (v.height as f32 * 0.5 - y as f32 - 0.5) / v.near, -1.0];
        let e = &v.eye;
        let way = [dot(e.x, way), dot(e.y, way), dot(e.z, way)];
        let far = (floor - self.eye_at[1]) / way[1];
        (far.is_finite() && far > 0.0).then(|| (add(self.eye_at, times(way, far)), far))
    }

    /// How dark the shadow on the floor is at a pixel.
    fn shadow(&self, x: usize, y: usize) -> Option<f32> {
        let (_, ground) = self.ground?;
        if !self.shaded.0.contains(&x) || !self.shaded.1.contains(&y) {
            return None;
        }
        let (p, _) = self.on_floor(x, y)?;
        Some((ground.at(p) * 0.62).min(0.6)).filter(|d| *d > 0.002)
    }
}
