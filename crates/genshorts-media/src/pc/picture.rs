//! Pictures in memory: decoded ones as bytes, and layers being composited as linear light, which
//! is what Core Image blends in too, so fades and glows come out the same on every system.
use crate::ThumbImage;
use rayon::prelude::*;
use std::sync::{Arc, LazyLock};

pub(super) type Px = [f32; 4];

/// A decoded frame or still: sRGB bytes, premultiplied, upright.
pub(super) type Raw = Arc<ThumbImage>;

static TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| to_linear(i as f32 / 255.0)));
const STEPS: usize = 1 << 14;
static TO_BYTE: LazyLock<Vec<u8>> =
    LazyLock::new(|| (0..=STEPS).map(|i| (to_srgb(i as f32 / STEPS as f32) * 255.0).round() as u8).collect());

pub(super) fn to_linear(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

pub(super) fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn byte_of(v: f32) -> u8 {
    TO_BYTE[(v.clamp(0.0, 1.0) * STEPS as f32 + 0.5) as usize]
}

/// A colour in linear light, premultiplied.
pub(super) fn colour(c: genshorts_core::Rgba) -> Px {
    let a = c.a.clamp(0.0, 1.0);
    [to_linear(c.r.clamp(0.0, 1.0)) * a, to_linear(c.g.clamp(0.0, 1.0)) * a, to_linear(c.b.clamp(0.0, 1.0)) * a, a]
}

pub(super) fn mix(a: Px, b: Px, t: f32) -> Px {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

pub(super) fn over(top: Px, under: Px) -> Px {
    let k = 1.0 - top[3];
    std::array::from_fn(|i| top[i] + under[i] * k)
}

pub(super) fn times(p: Px, k: f32) -> Px {
    p.map(|v| v * k)
}

/// One pixel of a decoded picture in linear light.
fn raw_px(raw: &ThumbImage, x: usize, y: usize) -> Px {
    let at = (y * raw.width as usize + x) * 4;
    let p = &raw.rgba[at..at + 4];
    if p[3] == 255 {
        return [TO_LINEAR[p[0] as usize], TO_LINEAR[p[1] as usize], TO_LINEAR[p[2] as usize], 1.0];
    }
    if p[3] == 0 {
        return [0.0; 4];
    }
    let a = f32::from(p[3]) / 255.0;
    let part = |v: u8| to_linear((f32::from(v) / 255.0 / a).min(1.0)) * a;
    [part(p[0]), part(p[1]), part(p[2]), a]
}

/// The colour at a point of a decoded picture, blending the four pixels around it. Points outside
/// give the nearest edge.
pub(super) fn sample_raw(raw: &ThumbImage, x: f32, y: f32) -> Px {
    let (w, h) = (raw.width as usize, raw.height as usize);
    let (x0, x1, fx) = around(x, w);
    let (y0, y1, fy) = around(y, h);
    let top = mix(raw_px(raw, x0, y0), raw_px(raw, x1, y0), fx);
    mix(top, mix(raw_px(raw, x0, y1), raw_px(raw, x1, y1), fx), fy)
}

fn around(v: f32, n: usize) -> (usize, usize, f32) {
    let v = (v - 0.5).clamp(0.0, (n - 1) as f32);
    let low = v as usize;
    (low, (low + 1).min(n - 1), v - low as f32)
}

/// A picture half the size, for drawing it small without shimmer.
pub(super) fn halved(raw: &ThumbImage) -> ThumbImage {
    let (w, h) = (raw.width as usize, raw.height as usize);
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut rgba = vec![0u8; nw * nh * 4];
    rgba.par_chunks_mut(nw * 4).enumerate().for_each(|(y, line)| {
        for (x, out) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x1, y1) = ((x * 2 + 1).min(w - 1), (y * 2 + 1).min(h - 1));
            let four = [(x * 2, y * 2), (x1, y * 2), (x * 2, y1), (x1, y1)].map(|(x, y)| (y * w + x) * 4);
            for (c, v) in out.iter_mut().enumerate() {
                *v = (four.iter().map(|at| u16::from(raw.rgba[at + c])).sum::<u16>() / 4) as u8;
            }
        }
    });
    ThumbImage { width: nw as u32, height: nh as u32, rgba }
}

/// A picture being composited: linear light, premultiplied.
#[derive(Clone)]
pub(super) struct Layer {
    pub w: usize,
    pub h: usize,
    pub px: Vec<Px>,
}

impl Layer {
    pub fn filled(w: usize, h: usize, p: Px) -> Self {
        Self { w, h, px: vec![p; w * h] }
    }

    /// Computes every pixel from its centre.
    pub fn from_fn(w: usize, h: usize, f: impl Fn(f32, f32) -> Px + Sync) -> Self {
        let mut px = vec![[0.0; 4]; w * h];
        px.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
            for (x, p) in line.iter_mut().enumerate() {
                *p = f(x as f32 + 0.5, y as f32 + 0.5);
            }
        });
        Self { w, h, px }
    }

    pub fn from_raw(raw: &ThumbImage) -> Self {
        let (w, h) = (raw.width as usize, raw.height as usize);
        Self::from_fn(w, h, |x, y| raw_px(raw, x as usize, y as usize))
    }

    pub fn each(&mut self, f: impl Fn(f32, f32, Px) -> Px + Sync) {
        let w = self.w;
        self.px.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
            for (x, p) in line.iter_mut().enumerate() {
                *p = f(x as f32 + 0.5, y as f32 + 0.5, *p);
            }
        });
    }

    /// Combines with another layer of the same size, pixel by pixel.
    pub fn with(mut self, other: &Layer, f: impl Fn(Px, Px) -> Px + Sync) -> Self {
        let w = self.w;
        self.px.par_chunks_mut(w).zip(other.px.par_chunks(w)).for_each(|(a, b)| {
            for (a, b) in a.iter_mut().zip(b) {
                *a = f(*a, *b);
            }
        });
        self
    }

    pub fn at(&self, x: usize, y: usize) -> Px {
        self.px[y * self.w + x]
    }

    /// Blends the four pixels around a point; outside gives the nearest edge.
    pub fn sample(&self, x: f32, y: f32) -> Px {
        let (x0, x1, fx) = around(x, self.w);
        let (y0, y1, fy) = around(y, self.h);
        let top = mix(self.at(x0, y0), self.at(x1, y0), fx);
        mix(top, mix(self.at(x0, y1), self.at(x1, y1), fx), fy)
    }

    /// As `sample`, but clear outside, with soft edges.
    pub fn sample_clear(&self, x: f32, y: f32) -> Px {
        let inside = |v: f32, n: usize| (v + 0.5).min(n as f32 - v + 0.5).clamp(0.0, 1.0);
        let k = inside(x, self.w) * inside(y, self.h);
        if k <= 0.0 { [0.0; 4] } else { times(self.sample(x, y), k) }
    }

    /// Gaussian blur; the edges repeat outwards.
    pub fn blurred(&self, sigma: f64) -> Layer {
        if sigma < 0.3 {
            return self.clone();
        }
        let shrink = ((sigma / 2.0) as usize).clamp(1, 16).min(self.w / 4).min(self.h / 4).max(1);
        if shrink == 1 {
            return self.gaussian(sigma);
        }
        let (w, h) = (self.w.div_ceil(shrink), self.h.div_ceil(shrink));
        let small = Layer::from_fn(w, h, |x, y| {
            let (x0, y0) = (x as usize * shrink, y as usize * shrink);
            let mut sum = [0.0; 4];
            for y in y0..y0 + shrink {
                for x in x0..x0 + shrink {
                    let p = self.at(x.min(self.w - 1), y.min(self.h - 1));
                    sum = std::array::from_fn(|i| sum[i] + p[i]);
                }
            }
            times(sum, 1.0 / (shrink * shrink) as f32)
        });
        let small = small.gaussian(sigma / shrink as f64);
        let k = 1.0 / shrink as f32;
        Layer::from_fn(self.w, self.h, |x, y| small.sample(x * k, y * k))
    }

    fn gaussian(&self, sigma: f64) -> Layer {
        // Three box blurs come within a few percent of a Gaussian.
        let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
        let low = ((ideal as usize).saturating_sub(1) / 2) * 2 + 1;
        let lows = ((12.0 * sigma * sigma - 3.0 * (low * low) as f64 - 12.0 * low as f64 - 9.0) / (-4.0 * low as f64 - 4.0)).round();
        let sizes: [usize; 3] = std::array::from_fn(|i| if (i as f64) < lows { low } else { low + 2 });
        let across = |layer: &Layer| {
            let mut out = layer.clone();
            for size in sizes {
                out.box_rows(size / 2);
            }
            out.turned()
        };
        across(&across(self))
    }

    /// Averages each pixel with `r` pixels on either side of it in its row.
    pub fn box_rows(&mut self, r: usize) {
        if r == 0 {
            return;
        }
        let w = self.w;
        let k = 1.0 / (2 * r + 1) as f32;
        self.px.par_chunks_mut(w).for_each_init(Vec::new, |line, row| {
            line.clear();
            line.extend_from_slice(row);
            let at = |i: isize| line[i.clamp(0, w as isize - 1) as usize];
            let mut sum = [0.0f64; 4];
            for i in -(r as isize)..=r as isize {
                let p = at(i);
                sum = std::array::from_fn(|c| sum[c] + f64::from(p[c]));
            }
            for (x, out) in row.iter_mut().enumerate() {
                *out = sum.map(|v| v as f32 * k);
                let (add, drop) = (at((x + r + 1) as isize), at(x as isize - r as isize));
                sum = std::array::from_fn(|c| sum[c] + f64::from(add[c]) - f64::from(drop[c]));
            }
        });
    }

    fn turned(&self) -> Layer {
        let mut px = vec![[0.0; 4]; self.px.len()];
        px.par_chunks_mut(self.h).enumerate().for_each(|(x, line)| {
            for (y, p) in line.iter_mut().enumerate() {
                *p = self.at(x, y);
            }
        });
        Layer { w: self.h, h: self.w, px }
    }

    /// sRGB bytes with no transparency left.
    pub fn to_bytes(&self) -> ThumbImage {
        let mut rgba = vec![255u8; self.w * self.h * 4];
        rgba.par_chunks_mut(self.w * 4).zip(self.px.par_chunks(self.w)).for_each(|(out, line)| {
            for (o, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                (o[0], o[1], o[2]) = (byte_of(p[0]), byte_of(p[1]), byte_of(p[2]));
            }
        });
        ThumbImage { width: self.w as u32, height: self.h as u32, rgba }
    }
}

/// Moves, turns and scales points.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    m: [f64; 6],
}

impl Place {
    /// Scales by `s` and turns `degrees` clockwise about `(cx, cy)`, then moves by `(dx, dy)`.
    pub fn about(cx: f64, cy: f64, s: f64, degrees: f64, dx: f64, dy: f64) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (a, b) = (cos * s, sin * s);
        Self { m: [a, b, -b, a, cx + dx - a * cx + b * cy, cy + dy - b * cx - a * cy] }
    }

    /// The way back: `x = m[0] * x + m[2] * y + m[4]`, `y = m[1] * x + m[3] * y + m[5]`.
    pub fn back(&self) -> [f32; 6] {
        let [a, b, c, d, e, f] = self.m;
        let det = 1.0 / (a * d - b * c);
        let m = [d * det, -b * det, -c * det, a * det];
        [m[0], m[1], m[2], m[3], -m[0] * e - m[2] * f, -m[1] * e - m[3] * f].map(|v| v as f32)
    }
}

pub(super) fn moved(m: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// What was made from pictures, kept while the pictures are in use.
pub(super) struct Kept<T> {
    all: Vec<(Raw, u64, Arc<T>)>,
    turn: u64,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self { all: Vec::new(), turn: 0 }
    }
}

impl<T> Kept<T> {
    /// Call once a frame: forgets what the last few didn't use.
    pub fn next_frame(&mut self) {
        self.turn += 1;
        self.all.retain(|(_, used, _)| self.turn - used < 4);
    }

    pub fn get(&mut self, raw: &Raw, make: impl FnOnce(&ThumbImage) -> T) -> Arc<T> {
        let turn = self.turn;
        if let Some(found) = self.all.iter_mut().find(|k| Arc::ptr_eq(&k.0, raw)) {
            found.1 = turn;
            return found.2.clone();
        }
        let made = Arc::new(make(raw));
        self.all.push((raw.clone(), turn, made.clone()));
        made
    }
}

/// NV12 video bytes to an upright picture, `shrink` (1, 2 or 4) times smaller.
#[derive(Clone, Copy, Debug)]
pub(super) struct Nv12 {
    pub w: usize,
    pub h: usize,
    pub bt601: bool,
    pub full_range: bool,
    /// Quarter turns clockwise that stand the picture upright.
    pub turns: u8,
}

/// Brightness and the two colours of a video as red, green and blue, in 65536ths: whole numbers are
/// what processors turn many of at once.
struct Sums {
    shrink: usize,
    light: i32,
    red: i32,
    green: [i32; 2],
    blue: i32,
    less: [i32; 3],
}

impl Nv12 {
    fn sums(self, shrink: usize) -> Sums {
        let (kr, kb) = if self.bt601 { (0.299, 0.114) } else { (0.2126, 0.0722) };
        let kg = 1.0 - kr - kb;
        let (black, light, colour) = if self.full_range { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
        let (rv, bu) = (2.0 * (1.0 - kr) * colour, 2.0 * (1.0 - kb) * colour);
        let whole = |v: f64| (v * 65536.0).round() as i32;
        let (red, green, blue) = (whole(rv), [whole(-kb / kg * bu), whole(-kr / kg * rv)], whole(bu));
        // No colour is written as 128. The half makes cutting off the rest round.
        let less = [red, green[0] + green[1], blue].map(|c| whole(0.5 - black * light) - 128 * c);
        Sums { shrink, light: whole(light / (shrink * shrink) as f64), red, green, blue, less }
    }

    /// The pixels from `(x, y)` on along a row of the video, all counted in the smaller picture.
    fn line(self, s: &Sums, luma: &[u8], chroma: &[u8], (x, y): (usize, usize), out: &mut [[u8; 4]]) {
        let n = s.shrink;
        let len = out.len() * n;
        let row = |r: usize| &luma[(y * n + r) * self.w + x * n..][..len];
        let pairs = chroma[y * n / 2 * self.w + x * n / 2 * 2..].as_chunks::<2>().0;
        let px = |light: i32, pair: &[u8; 2]| {
            let (l, u, v) = (light * s.light, i32::from(pair[0]), i32::from(pair[1]));
            let byte = |v: i32| (v >> 16).clamp(0, 255) as u8;
            [byte(l + s.red * v + s.less[0]), byte(l + s.green[0] * u + s.green[1] * v + s.less[1]), byte(l + s.blue * u + s.less[2]), 255]
        };
        match n {
            1 => {
                for ((two, l), pair) in out.chunks_mut(2).zip(row(0).chunks(2)).zip(pairs) {
                    two.iter_mut().zip(l).for_each(|(o, l)| *o = px(i32::from(*l), pair));
                }
            }
            2 => {
                for (((o, a), b), pair) in out.iter_mut().zip(row(0).as_chunks::<2>().0).zip(row(1).as_chunks::<2>().0).zip(pairs) {
                    *o = px(i32::from(a[0]) + i32::from(a[1]) + i32::from(b[0]) + i32::from(b[1]), pair);
                }
            }
            _ => {
                let rows: [&[[u8; 4]]; 4] = std::array::from_fn(|r| row(r).as_chunks::<4>().0);
                for (i, (o, pair)) in out.iter_mut().zip(pairs.iter().step_by(2)).enumerate() {
                    *o = px(rows.iter().map(|r| r[i].iter().map(|v| i32::from(*v)).sum::<i32>()).sum(), pair);
                }
            }
        }
    }

    /// `luma` is `w * h` bytes, `chroma` half as many, both without padding.
    pub fn to_picture(self, luma: &[u8], chroma: &[u8], shrink: usize) -> ThumbImage {
        let (sw, sh) = ((self.w / shrink).max(1), (self.h / shrink).max(1));
        let sums = self.sums(shrink);
        let (w, h) = if self.turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
        let mut rgba = vec![0u8; w * h * 4];
        match self.turns % 4 {
            0 => rgba.par_chunks_mut(w * 4).enumerate().for_each(|(y, line)| self.line(&sums, luma, chroma, (0, y), line.as_chunks_mut::<4>().0)),
            2 => rgba.par_chunks_mut(w * 4).enumerate().for_each(|(y, line)| {
                let line = line.as_chunks_mut::<4>().0;
                self.line(&sums, luma, chroma, (0, sh - 1 - y), line);
                line.reverse();
            }),
            turns => {
                // A few rows at a time: they lie side by side in every row of the video.
                const ROWS: usize = 16;
                rgba.par_chunks_mut(w * 4 * ROWS).enumerate().for_each(|(part, lines)| {
                    let lines = lines.as_chunks_mut::<4>().0;
                    let (first, count) = (part * ROWS, lines.len() / w);
                    let mut few = [[0; 4]; ROWS];
                    for y in 0..sh {
                        let (x, to) = if turns == 1 { (first, sh - 1 - y) } else { (sw - first - count, y) };
                        self.line(&sums, luma, chroma, (x, y), &mut few[..count]);
                        for (i, p) in few[..count].iter().enumerate() {
                            lines[if turns == 1 { i } else { count - 1 - i } * w + to] = *p;
                        }
                    }
                });
            }
        }
        ThumbImage { width: w as u32, height: h as u32, rgba }
    }
}

/// A picture as BT.709 video-range NV12, for encoders. Both sides must be even.
pub(super) fn to_nv12(pic: &ThumbImage) -> Vec<u8> {
    let (w, h) = (pic.width as usize, pic.height as usize);
    let mut out = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = out.split_at_mut(w * h);
    // Whole numbers again: 65536ths, and for the colours of four pixels 262144ths.
    luma.par_chunks_mut(w).zip(pic.rgba.par_chunks(w * 4)).for_each(|(line, row)| {
        for (l, p) in line.iter_mut().zip(row.as_chunks::<4>().0) {
            let [r, g, b, _] = p.map(i32::from);
            *l = ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + (1 << 15)) >> 16) as u8;
        }
    });
    chroma.par_chunks_mut(w).zip(pic.rgba.par_chunks(w * 8)).for_each(|(line, rows)| {
        let (a, b) = rows.split_at(w * 4);
        for ((uv, a), b) in line.as_chunks_mut::<2>().0.iter_mut().zip(a.as_chunks::<8>().0).zip(b.as_chunks::<8>().0) {
            let [r, g, bl] = [0, 1, 2].map(|c| i32::from(a[c]) + i32::from(a[c + 4]) + i32::from(b[c]) + i32::from(b[c + 4]));
            let byte = |v: i32| ((v + (128 << 18) + (1 << 17)) >> 18).clamp(0, 255) as u8;
            *uv = [byte(28784 * bl - 6596 * r - 22189 * g), byte(28784 * r - 26145 * g - 2639 * bl)];
        }
    });
    out
}

/// The same picture `w` pixels wide, for video whose own pixels aren't square.
pub(super) fn widened(p: &ThumbImage, w: usize) -> ThumbImage {
    let (from, w) = ((p.width as usize).max(1), w.max(1));
    // For each pixel of a row: the two it lies between, and how near it is to the second.
    let between: Vec<_> = (0..w)
        .map(|x| {
            let at = ((x as f32 + 0.5) * from as f32 / w as f32 - 0.5).clamp(0.0, (from - 1) as f32);
            (at as usize, (at as usize + 1).min(from - 1), (at.fract() * 256.0) as u32)
        })
        .collect();
    let mut rgba = vec![0u8; w * p.height as usize * 4];
    rgba.par_chunks_mut(w * 4).zip(p.rgba.par_chunks(from * 4)).for_each(|(line, row)| {
        let row = row.as_chunks::<4>().0;
        for (to, &(a, b, near)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&between) {
            let (Some(a), Some(b)) = (row.get(a), row.get(b)) else { continue };
            *to = std::array::from_fn(|c| ((u32::from(a[c]) * (256 - near) + u32::from(b[c]) * near + 128) >> 8) as u8);
        }
    });
    ThumbImage { width: w as u32, height: p.height, rgba }
}
