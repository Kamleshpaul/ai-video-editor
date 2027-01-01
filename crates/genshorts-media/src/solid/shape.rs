//! Solid shapes as triangles: outlines pushed out into depth, and things turned on a lathe.
use super::math::*;
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path as Outline;
use lyon_tessellation::{BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers};
use resvg::usvg;
use resvg::usvg::tiny_skia_path::PathSegment;

#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub at: V3,
    pub normal: V3,
    pub uv: [f32; 2],
}

/// Triangles, three corners each.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub corners: Vec<Vertex>,
    pub faces: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn bounds(&self) -> (V3, V3) {
        self.corners.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| {
            (std::array::from_fn(|i| lo[i].min(v.at[i])), std::array::from_fn(|i| hi[i].max(v.at[i])))
        })
    }

    pub fn join(&mut self, other: &Self) {
        let from = self.corners.len() as u32;
        self.corners.extend_from_slice(&other.corners);
        self.faces.extend(other.faces.iter().map(|f| f.map(|i| i + from)));
    }

    pub fn moved(mut self, by: V3) -> Self {
        for v in &mut self.corners {
            v.at = add(v.at, by);
        }
        self
    }

    fn quad(&mut self, corners: [Vertex; 4]) {
        let n = self.corners.len() as u32;
        self.corners.extend(corners);
        self.faces.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]);
    }
}

pub type Loop = Vec<[f32; 2]>;

/// Pushes flat outlines `depth` into the page, about z 0, with edges rounded off by `bevel`.
/// Returns the front face by itself, and everything else.
pub fn push_out(loops: &[Loop], depth: f32, bevel: f32) -> (Mesh, Mesh) {
    let bevel = bevel.min(depth * 0.5).max(0.0);
    let loops: Vec<Loop> = loops.iter().map(tidy).filter(|l| l.len() > 2).collect();
    let mut sides = Mesh::default();
    let mut small: Vec<Loop> = Vec::new();
    for l in &loops {
        let n = l.len();
        let turn = if inside_is_left(l, &loops) { 1.0 } else { -1.0 };
        // The way out of the shape across each edge.
        let out: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let (a, b) = (l[i], l[(i + 1) % n]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let long = dx.hypot(dy).max(1e-9);
                [dy / long * turn, -dx / long * turn]
            })
            .collect();
        // How far a corner goes in when its edges go in by one.
        let miter: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let (a, b) = (out[(i + n - 1) % n], out[i]);
                let k = (1.0 / (1.0 + a[0] * b[0] + a[1] * b[1]).max(0.35)).min(2.0);
                [-(a[0] + b[0]) * k, -(a[1] + b[1]) * k]
            })
            .collect();
        let shade = |edge: usize, corner: usize| {
            let (a, b) = (out[(corner + n - 1) % n], out[corner]);
            if a[0] * b[0] + a[1] * b[1] > 0.77 {
                let long = (a[0] + b[0]).hypot(a[1] + b[1]).max(1e-6);
                [(a[0] + b[0]) / long, (a[1] + b[1]) / long]
            } else {
                out[edge]
            }
        };
        // Once round from the back face to the front one: how far in, how far forward, facing.
        const STEPS: usize = 4;
        let half = depth * 0.5;
        let mut rounds: Vec<(f32, f32, f32)> = Vec::new();
        if bevel > 0.0 {
            for i in (0..=STEPS).rev() {
                let a = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
                rounds.push((bevel * (1.0 - a.cos()), -half + bevel - bevel * a.sin(), -a));
            }
            for i in 0..=STEPS {
                let a = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
                rounds.push((bevel * (1.0 - a.cos()), half - bevel + bevel * a.sin(), a));
            }
        } else {
            rounds.extend([(0.0, -half, 0.0), (0.0, half, 0.0)]);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let (ni, nj) = (shade(i, i), shade(i, j));
            let corner = |p: usize, n: [f32; 2], (inward, z, a): (f32, f32, f32)| Vertex {
                at: [l[p][0] + miter[p][0] * inward, l[p][1] + miter[p][1] * inward, z],
                normal: [n[0] * a.cos(), n[1] * a.cos(), a.sin()],
                uv: [0.0; 2],
            };
            for two in rounds.windows(2) {
                sides.quad([corner(i, ni, two[0]), corner(j, nj, two[0]), corner(j, nj, two[1]), corner(i, ni, two[1])]);
            }
        }
        small.push((0..n).map(|i| [l[i][0] + miter[i][0] * bevel, l[i][1] + miter[i][1] * bevel]).collect());
    }
    let front = filled(&small, depth * 0.5);
    let mut back = front.clone();
    for v in &mut back.corners {
        (v.at[2], v.normal) = (-depth * 0.5, [0.0, 0.0, -1.0]);
    }
    sides.join(&back);
    (front, sides)
}

/// Without corners that lie on top of each other.
fn tidy(l: &Loop) -> Loop {
    let mut out: Loop = Vec::with_capacity(l.len());
    let apart = |a: &[f32; 2], b: &[f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-4;
    for p in l {
        if out.last().is_none_or(|q| apart(p, q)) {
            out.push(*p);
        }
    }
    while out.len() > 1 && !apart(&out[0], &out[out.len() - 1]) {
        out.pop();
    }
    out
}

/// How often the outlines go round a point.
fn winding(p: [f32; 2], loops: &[Loop]) -> i32 {
    let mut times = 0;
    for l in loops {
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            if (a[1] <= p[1]) != (b[1] <= p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x > p[0] {
                    times += if b[1] > a[1] { 1 } else { -1 };
                }
            }
        }
    }
    times
}

/// Whether the shape lies to the left when following `l`. Asked at a few edges, as other parts
/// of the shape may lie over one of them.
fn inside_is_left(l: &Loop, all: &[Loop]) -> bool {
    let mut votes = 0;
    let n = l.len();
    for i in (0..n).step_by((n / 9).max(1)) {
        let (a, b) = (l[i], l[(i + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx.hypot(dy).max(1e-9);
        let step = (long * 0.05).clamp(2e-4, 0.01) / long;
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let left = winding([mid[0] - dy * step, mid[1] + dx * step], all) != 0;
        let right = winding([mid[0] + dy * step, mid[1] - dx * step], all) != 0;
        votes += i32::from(left) - i32::from(right);
    }
    votes >= 0
}

/// The inside of flat outlines, facing the viewer. `uv` goes over them from the top left.
fn filled(loops: &[Loop], z: f32) -> Mesh {
    let mut path = Outline::builder();
    for l in loops {
        let mut points = l.iter().map(|p| point(p[0], p[1]));
        if let Some(first) = points.next() {
            path.begin(first);
            for p in points {
                path.line_to(p);
            }
            path.end(true);
        }
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in loops.iter().flatten() {
        for i in 0..2 {
            (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i]));
        }
    }
    let mut out: VertexBuffers<Vertex, u32> = VertexBuffers::new();
    let options = FillOptions::tolerance(0.001).with_fill_rule(FillRule::NonZero);
    // What can't be filled is left open, rather than nothing being drawn at all.
    let _ = FillTessellator::new().tessellate_path(
        &path.build(),
        &options,
        &mut BuffersBuilder::new(&mut out, |v: FillVertex| {
            let p = v.position();
            let part = |v: f32, i: usize| (v - lo[i]) / (hi[i] - lo[i]).max(1e-6);
            Vertex { at: [p.x, p.y, z], normal: [0.0, 0.0, 1.0], uv: [part(p.x, 0), 1.0 - part(p.y, 1)] }
        }),
    );
    Mesh { corners: out.vertices, faces: out.indices.as_chunks::<3>().0.to_vec() }
}

/// A rectangle about the middle with round corners.
pub fn rounded(w: f32, h: f32, r: f32) -> Loop {
    let r = r.clamp(0.0, w.min(h) * 0.5);
    if r < 1e-3 {
        return vec![[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]];
    }
    let mut l = Loop::new();
    for (cx, cy, from) in [(1.0, 1.0, 0.0), (-1.0, 1.0, 90.0), (-1.0, -1.0, 180.0), (1.0, -1.0, 270.0_f32)] {
        for i in 0..=10 {
            let a = (from + i as f32 * 9.0).to_radians();
            l.push([cx * (w / 2.0 - r) + r * a.cos(), cy * (h / 2.0 - r) + r * a.sin()]);
        }
    }
    l
}

/// Turns a line of `(distance from the middle, height)` round the upright axis. Corners sharper
/// than about 35 degrees stay sharp.
pub fn turned(line: &[[f32; 2]]) -> Mesh {
    turned_in(line, 72)
}

/// The same in `around` steps.
pub fn turned_in(line: &[[f32; 2]], around: usize) -> Mesh {
    let mut mesh = Mesh::default();
    let facing: Vec<[f32; 2]> = line
        .windows(2)
        .map(|s| {
            let (dr, dy) = (s[1][0] - s[0][0], s[1][1] - s[0][1]);
            let long = dr.hypot(dy).max(1e-9);
            [dy / long, -dr / long]
        })
        .collect();
    let shade = |edge: usize, corner: usize| {
        let own = facing[edge];
        let other = if corner == edge { edge.checked_sub(1) } else { Some(edge + 1) }.and_then(|i| facing.get(i));
        let Some(o) = other.filter(|o| o[0] * own[0] + o[1] * own[1] > 0.82) else { return own };
        let long = (o[0] + own[0]).hypot(o[1] + own[1]).max(1e-6);
        [(o[0] + own[0]) / long, (o[1] + own[1]) / long]
    };
    for e in 0..facing.len() {
        let (na, nb) = (shade(e, e), shade(e, e + 1));
        for i in 0..around {
            let angle = |i: usize| (i as f32 / around as f32 * std::f32::consts::TAU).sin_cos();
            let corner = |p: [f32; 2], n: [f32; 2], (s, c): (f32, f32)| Vertex { at: [p[0] * s, p[1], p[0] * c], normal: [n[0] * s, n[1], n[0] * c], uv: [0.0; 2] };
            let (a, b) = (angle(i), angle(i + 1));
            mesh.quad([corner(line[e], na, a), corner(line[e], na, b), corner(line[e + 1], nb, b), corner(line[e + 1], nb, a)]);
        }
    }
    mesh
}

/// A ball, `r` from the middle to the outside.
pub fn ball(r: f32) -> Mesh {
    let line: Vec<[f32; 2]> = (0..=36).map(|i| (i as f32 / 36.0 * std::f32::consts::PI).sin_cos()).map(|(s, c)| [r * s, -r * c]).collect();
    turned(&line)
}

/// An upright cylinder, `top` wide at the top and `foot` at the foot, with its edges rounded off.
pub fn drum(foot: f32, top: f32, h: f32, round: f32) -> Mesh {
    let r = round.min(h * 0.49).min(foot.max(top) * 0.49).max(0.0);
    let mut line = vec![[0.0, -h / 2.0]];
    let arc = |line: &mut Vec<[f32; 2]>, wide: f32, up: f32| {
        let r = r.min(wide);
        for i in 0..=6 {
            let a = (i as f32 * 15.0).to_radians();
            let (s, c) = if up > 0.0 { (a.cos(), a.sin()) } else { (a.sin(), a.cos()) };
            line.push([wide - r + r * s, up * (h / 2.0 - r + r * c)]);
        }
    };
    arc(&mut line, foot, -1.0);
    arc(&mut line, top, 1.0);
    line.push([0.0, h / 2.0]);
    line.dedup_by(|a, b| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-5);
    turned(&line)
}

/// A ring standing upright, facing the viewer.
pub fn ring(r: f32, thick: f32) -> Mesh {
    let line: Vec<[f32; 2]> = (0..=28).map(|i| (i as f32 / 28.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| [r + thick * c, thick * s]).collect();
    let mut mesh = turned(&line);
    for v in &mut mesh.corners {
        v.at = [v.at[0], -v.at[2], v.at[1]];
        v.normal = [v.normal[0], -v.normal[2], v.normal[1]];
    }
    mesh
}

/// The filled parts of an SVG, letters too, each with its colour, y going up.
pub fn outlines(tree: &usvg::Tree) -> Vec<(Vec<Loop>, [f32; 3])> {
    let mut out = Vec::new();
    collect(tree.root(), &mut out);
    out
}

fn collect(group: &usvg::Group, out: &mut Vec<(Vec<Loop>, [f32; 3])>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => collect(g, out),
            usvg::Node::Text(t) => collect(t.flattened(), out),
            usvg::Node::Path(p) if p.is_visible() => {
                let Some(fill) = p.fill() else { continue };
                let paint = match fill.paint() {
                    usvg::Paint::Color(c) => *c,
                    usvg::Paint::LinearGradient(g) => middle(g.stops()),
                    usvg::Paint::RadialGradient(g) => middle(g.stops()),
                    usvg::Paint::Pattern(_) => usvg::Color::new_rgb(128, 128, 128),
                };
                let Some(path) = p.data().clone().transform(p.abs_transform()) else { continue };
                let loops = flattened(&path);
                if !loops.is_empty() {
                    out.push((loops, [paint.red, paint.green, paint.blue].map(|v| f32::from(v) / 255.0)));
                }
            }
            _ => {}
        }
    }
}

fn middle(stops: &[usvg::Stop]) -> usvg::Color {
    stops.get(stops.len() / 2).map_or(usvg::Color::new_rgb(128, 128, 128), |s| s.color())
}

fn flattened(path: &usvg::tiny_skia_path::Path) -> Vec<Loop> {
    let b = path.bounds();
    // Curves in steps too short to see: this is a 400th of the whole.
    let step = (b.width().max(b.height()) / 400.0).max(1e-4);
    let mut all = Vec::new();
    let mut now = Loop::new();
    let mut last = [0.0_f32; 2];
    for s in path.segments() {
        match s {
            PathSegment::MoveTo(p) => {
                all.push(std::mem::take(&mut now));
                last = [p.x, p.y];
                now.push(last);
            }
            PathSegment::LineTo(p) => {
                last = [p.x, p.y];
                now.push(last);
            }
            PathSegment::QuadTo(a, p) => {
                let (from, a, p) = (last, [a.x, a.y], [p.x, p.y]);
                let n = steps(&[from, a, p], step);
                now.extend((1..=n).map(|i| {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    std::array::from_fn(|k| u * u * from[k] + 2.0 * u * t * a[k] + t * t * p[k])
                }));
                last = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                let (from, a, b, p) = (last, [a.x, a.y], [b.x, b.y], [p.x, p.y]);
                let n = steps(&[from, a, b, p], step);
                now.extend((1..=n).map(|i| {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    std::array::from_fn(|k| u.powi(3) * from[k] + 3.0 * u * u * t * a[k] + 3.0 * u * t * t * b[k] + t.powi(3) * p[k])
                }));
                last = p;
            }
            PathSegment::Close => {}
        }
    }
    all.push(now);
    all.retain(|l| l.len() > 2);
    for p in all.iter_mut().flatten() {
        p[1] = -p[1];
    }
    all
}

fn steps(points: &[[f32; 2]], step: f32) -> usize {
    let long: f32 = points.windows(2).map(|p| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1])).sum();
    ((long / step).sqrt() * 0.9).ceil().clamp(2.0, 24.0) as usize
}

/// Outlines that belong together as letters, from left to right: what lies over each other.
pub fn letters(loops: Vec<Loop>) -> Vec<Vec<Loop>> {
    let span = |l: &[Loop]| l.iter().flatten().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
    let mut all: Vec<Vec<Loop>> = loops.into_iter().map(|l| vec![l]).collect();
    all.sort_by(|a, b| span(a).0.total_cmp(&span(b).0));
    let mut out: Vec<Vec<Loop>> = Vec::new();
    for l in all {
        let (lo, hi) = span(&l);
        match out.last_mut() {
            Some(before) if {
                let (a, b) = span(before);
                b.min(hi) - lo > 0.4 * (hi - lo).min(b - a)
            } => before.extend(l),
            _ => out.push(l),
        }
    }
    out
}
