//! Draws solid shapes: which one is nearest at every point of every pixel, and how the light
//! falls on it. A studio with a big lamp up on the left, strips of light at the sides, and soft
//! light from everywhere.
use super::math::*;
use super::shape::Mesh;
use crate::ThumbImage;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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
}

/// A picture on a surface, in ever smaller sizes.
pub struct Skin {
    sizes: Vec<(usize, usize, Vec<[f32; 4]>)>,
}

impl Skin {
    pub fn new(img: &ThumbImage) -> Self {
        let table: Vec<f32> = (0..256).map(|v| linear(v as f32 / 255.0)).collect();
        let pixels = img.rgba.as_chunks::<4>().0.iter().map(|p| {
            // The picture is already darkened where it is see-through.
            let a = f32::from(p[3]) / 255.0;
            let back = |v: u8| if p[3] == 255 { table[v as usize] } else { linear((f32::from(v) / 255.0 / a.max(1e-3)).min(1.0)) * a };
            [back(p[0]), back(p[1]), back(p[2]), a]
        });
        let mut sizes = vec![(img.width.max(1) as usize, img.height.max(1) as usize, pixels.collect::<Vec<_>>())];
        while let Some((w, h, big)) = sizes.last().filter(|(w, h, _)| w.min(h) > &1) {
            let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
            let mut small = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let at = |dx: usize, dy: usize| big[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    small.push(std::array::from_fn(|i| four.iter().map(|p| p[i]).sum::<f32>() * 0.25));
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
        let (a, b) = (self.in_size(low, uv), self.in_size(high, uv));
        let k = which.fract();
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    }

    fn in_size(&self, which: usize, uv: [f32; 2]) -> [f32; 4] {
        let (w, h, all) = &self.sizes[which];
        let (x, y) = ((uv[0] * *w as f32 - 0.5).clamp(0.0, *w as f32 - 1.0), (uv[1] * *h as f32 - 0.5).clamp(0.0, *h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (x.fract(), y.fract());
        let p = |x: usize, y: usize| all[y * w + x];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// Something to draw.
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
}

pub fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn written(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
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
    world: V3,
    normal: V3,
    uv: [f32; 2],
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
    let least = |f: fn(&Seen) -> f32| c.iter().map(f).fold(f32::MAX, f32::min);
    let most = |f: fn(&Seen) -> f32| c.iter().map(f).fold(f32::MIN, f32::max);
    let (left, right) = ((least(|s| s.x).floor() as i32 - 1).max(0), (most(|s| s.x).ceil() as i32 + 1).min(w as i32));
    let (top, bottom) = ((least(|s| s.y).floor() as i32 - 1).max(0), (most(|s| s.y).ceil() as i32 + 1).min(h as i32));
    if left >= right || top >= bottom {
        return None;
    }
    let per = skin.map_or(1.0, |s| {
        let (sw, sh) = (s.sizes[0].0 as f32, s.sizes[0].1 as f32);
        let uv = |i: usize| [c[i].uv[0] * sw, c[i].uv[1] * sh];
        let (a, b, d) = (uv(0), uv(1), uv(2));
        let own = (b[0] - a[0]) * (d[1] - a[1]) - (b[1] - a[1]) * (d[0] - a[0]);
        (own / area).abs().sqrt()
    });
    Some(Face { piece, corners: c, edges, inv, from: [c[0].x, c[0].y], per, top, bottom, left, right })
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
}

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
        let mut s = Self { side, across, up, toward, middle, k: side as f32 / (2.0 * reach), nearest: vec![f32::MIN; side * side] };
        for f in faces {
            let [a, b, c] = f.map(|p| s.place(p));
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area.abs() < 1e-9 {
                continue;
            }
            let ends = |i: usize| {
                let (lo, hi) = (a[i].min(b[i]).min(c[i]), a[i].max(b[i]).max(c[i]));
                (lo.floor().max(0.0) as usize, (hi.ceil().max(0.0) as usize).min(side - 1))
            };
            let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (x as f32, y as f32);
                    let u = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) / area;
                    let v = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) / area;
                    let w = 1.0 - u - v;
                    if u >= -0.02 && v >= -0.02 && w >= -0.02 {
                        let d = &mut s.nearest[y * side + x];
                        *d = d.max(a[2] * u + b[2] * v + c[2] * w);
                    }
                }
            }
        }
        s
    }

    fn place(&self, p: V3) -> V3 {
        let p = sub(p, self.middle);
        let half = self.side as f32 * 0.5;
        [dot(p, self.across) * self.k + half, dot(p, self.up) * self.k + half, dot(p, self.toward)]
    }

    /// How much of the lamp is seen from a point: 0 none, 1 all.
    fn lit(&self, p: V3, soft: f32, turn: f32) -> f32 {
        let at = self.place(p);
        let (s, c) = turn.sin_cos();
        let mut seen = 0.0;
        const LOOKS: usize = 14;
        for i in 0..LOOKS {
            // Spread like the seeds of a sunflower.
            let (r, a) = (((i as f32 + 0.5) / LOOKS as f32).sqrt() * soft * self.k, i as f32 * 2.399_963);
            let (dx, dy) = (r * a.cos(), r * a.sin());
            let (x, y) = (at[0] + dx * c - dy * s, at[1] + dx * s + dy * c);
            let there = if x < 0.0 || y < 0.0 { None } else { self.nearest.get(y as usize * self.side + x as usize).filter(|_| (x as usize) < self.side) };
            seen += if there.is_none_or(|d| *d <= at[2] + 0.05 + soft * 1.25) { 1.0 } else { 0.0 };
        }
        seen / LOOKS as f32
    }
}

/// How dark the floor is under things: darker the nearer they are to it.
struct Ground {
    from: Shade,
    dark: Vec<f32>,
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
        Self { from, dark }
    }

    fn at(&self, p: V3) -> f32 {
        let (q, side) = (self.from.place(p), self.from.side);
        let (x, y) = (q[0] - 0.5, q[1] - 0.5);
        if x < 0.0 || y < 0.0 || x as usize + 1 >= side || y as usize + 1 >= side {
            return 0.0;
        }
        let (x0, y0) = (x as usize, y as usize);
        let v = |x: usize, y: usize| self.dark[y * side + x];
        let (fx, fy) = (x.fract(), y.fract());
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
    let turn = d[0].atan2(d[2]);
    let strip = |at: f32, wide: f32| smooth(edge(wide - (turn - at).abs(), 0.0)) * smooth(edge(0.85 - d[1].abs(), 0.0));
    let sides = strip(1.25, 0.26) * 1.3 + strip(-1.75, 0.2) * 1.0;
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
        Finish::Flat => (1.0, 0.0),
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
        let seen: Vec<(Seen, bool)> = p
            .mesh
            .corners
            .iter()
            .map(|c| {
                let world = p.pose.point(c.at);
                let from_eye = view.eye.point(world);
                let away = -from_eye[2];
                let inv = 1.0 / away.max(CLOSEST);
                let normal = unit(normals.way(c.normal));
                let k = view.near * inv;
                (Seen { x: w as f32 * 0.5 + from_eye[0] * k, y: h as f32 * 0.5 - from_eye[1] * k, inv, world, normal, uv: c.uv }, away > CLOSEST)
            })
            .collect();
        for f in &p.mesh.faces {
            let c = f.map(|i| seen[i as usize]);
            solid.push(c.map(|c| c.0.world));
            // The far side of a solid can't be seen.
            let hidden = c.iter().all(|(s, _)| dot(s.normal, unit(sub(eye_at, s.world))) < -0.08);
            if c.iter().all(|c| c.1) && !hidden {
                faces.extend(face(i as u32, c.map(|c| c.0), (w, h), p.skin));
            }
        }
    }
    let mut rgba = vec![0_u8; w * h * 4];
    if solid.is_empty() {
        return ThumbImage { width: w as u32, height: h as u32, rgba };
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
    let scene = Scene { view, pieces, faces: &faces, lamp: &lamp, ground: ground.as_ref(), eye_at };
    let next = AtomicUsize::new(0);
    let strips: Vec<Mutex<&mut [u8]>> = rgba.chunks_mut(w * ROWS * 4).map(Mutex::new).collect();
    let hands = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..hands {
            s.spawn(|| {
                let mut near = vec![0.0_f32; w * ROWS * TAPS];
                let mut who = vec![NOTHING; w * ROWS * TAPS];
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(strip) = strips.get(i) else { break };
                    let mut out = strip.lock().unwrap_or_else(|e| e.into_inner());
                    scene.strip(i * ROWS, &touch[i], &mut out, &mut near, &mut who);
                }
            });
        }
    });
    drop(strips);
    ThumbImage { width: w as u32, height: h as u32, rgba }
}

struct Scene<'a> {
    view: &'a View,
    pieces: &'a [Piece<'a>],
    faces: &'a [Face],
    lamp: &'a Shade,
    ground: Option<&'a (f32, Ground)>,
    eye_at: V3,
}

impl Scene<'_> {
    fn strip(&self, from: usize, touch: &[u32], out: &mut [u8], near: &mut [f32], who: &mut [u32]) {
        let w = self.view.width;
        let rows = out.len() / (w * 4);
        near.fill(0.0);
        who.fill(NOTHING);
        for &id in touch {
            let f = &self.faces[id as usize];
            for y in f.top.max(from as i32)..f.bottom.min((from + rows) as i32) {
                let py = y as f32 + 0.5 - f.from[1];
                for x in f.left..f.right {
                    let px = x as f32 + 0.5 - f.from[0];
                    let e = f.edges.map(|e| e[0] * px + e[1] * py + e[2]);
                    // Half a pixel away at most, any way.
                    let room = f.edges.map(|e| (e[0].abs() + e[1].abs()) * 0.45);
                    if (0..3).any(|i| e[i] < -room[i]) {
                        continue;
                    }
                    let inv = f.inv[0] * px + f.inv[1] * py + f.inv[2];
                    let at = ((y as usize - from) * w + x as usize) * TAPS;
                    for (t, s) in SPOTS.iter().enumerate() {
                        let inside = (0..3).all(|i| e[i] + f.edges[i][0] * s[0] + f.edges[i][1] * s[1] >= 0.0);
                        let inv = inv + f.inv[0] * s[0] + f.inv[1] * s[1];
                        if inside && inv > near[at + t] {
                            (near[at + t], who[at + t]) = (inv, id);
                        }
                    }
                }
            }
        }
        for y in 0..rows {
            for x in 0..w {
                let taps = &who[(y * w + x) * TAPS..][..TAPS];
                let mut sum = [0.0_f32; 4];
                let bare = taps.iter().filter(|t| **t == NOTHING).count();
                for (i, t) in taps.iter().enumerate() {
                    // Each face once, however many of the points it covers.
                    if *t == NOTHING || taps[..i].contains(t) {
                        continue;
                    }
                    let share = taps[i..].iter().filter(|o| *o == t).count() as f32 / TAPS as f32;
                    let c = self.shade(&self.faces[*t as usize], x, from + y);
                    for k in 0..3 {
                        sum[k] += c[k] * share;
                    }
                    sum[3] += share;
                }
                if bare > 0 && let Some(dark) = self.shadow(x, from + y) {
                    sum[3] += dark * bare as f32 / TAPS as f32;
                }
                if sum[3] <= 0.0 {
                    continue;
                }
                let a = sum[3].min(1.0);
                let px = &mut out[(y * w + x) * 4..][..4];
                for k in 0..3 {
                    // Mixed as light, but stored the way pictures are: written, then times `a`.
                    px[k] = (written((sum[k] / a).min(1.0)) * a * 255.0 + 0.5) as u8;
                }
                px[3] = (a * 255.0 + 0.5) as u8;
            }
        }
    }

    fn shade(&self, f: &Face, x: usize, y: usize) -> [f32; 3] {
        let (px, py) = (x as f32 + 0.5 - f.from[0], y as f32 + 0.5 - f.from[1]);
        // The middle of the pixel may lie just outside.
        let e = f.edges.map(|e| (e[0] * px + e[1] * py + e[2]).max(0.0));
        let parts: [f32; 3] = std::array::from_fn(|i| e[i] * f.corners[i].inv);
        let all = (parts[0] + parts[1] + parts[2]).max(1e-9);
        let mix = |get: &dyn Fn(&Seen) -> f32| (0..3).map(|i| get(&f.corners[i]) * parts[i]).sum::<f32>() / all;
        let at: V3 = std::array::from_fn(|i| mix(&|s| s.world[i]));
        let mut n: V3 = unit(std::array::from_fn(|i| mix(&|s| s.normal[i])));
        let uv = std::array::from_fn(|i| mix(&|s| s.uv[i]));
        let to_eye = unit(sub(self.eye_at, at));
        let seen = dot(n, to_eye);
        if seen < 0.0 {
            n = unit(sub(n, times(to_eye, seen)));
        }
        let piece = &self.pieces[f.piece as usize];
        let turn = ((x * 7 + y * 13) % 16) as f32 * 0.39;
        let lit = if piece.finish == Finish::Flat || dot(n, LAMP) <= 0.0 { 1.0 } else { self.lamp.lit(add(at, times(n, 0.03)), 0.16, turn) };
        light(piece, at, n, to_eye, uv, f.per, lit)
    }

    /// How dark the shadow on the floor is at a pixel.
    fn shadow(&self, x: usize, y: usize) -> Option<f32> {
        let (floor, ground) = self.ground?;
        let v = self.view;
        let way = [(x as f32 + 0.5 - v.width as f32 * 0.5) / v.near, (v.height as f32 * 0.5 - y as f32 - 0.5) / v.near, -1.0];
        let e = &v.eye;
        let way = [dot(e.x, way), dot(e.y, way), dot(e.z, way)];
        let far = (floor - self.eye_at[1]) / way[1];
        if !(far.is_finite() && far > 0.0) {
            return None;
        }
        let p = add(self.eye_at, times(way, far));
        Some((ground.at(p) * 0.62).min(0.6)).filter(|d| *d > 0.002)
    }
}
