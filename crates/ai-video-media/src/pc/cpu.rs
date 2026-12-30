//! Draws on the processor: for PCs without a usable graphics card, and to check `gpu.rs` against.
use super::draw::{Brush, Shot};
use super::picture::{Kept, Layer, Px, Raw, mix, moved, over, sample_raw, times};
use super::words::Placed;
use crate::{Result, ThumbImage};
use rayon::prelude::*;

#[derive(Default)]
pub(super) struct Cpu {
    size: (usize, usize),
    words: Kept<Layer>,
}

impl Cpu {
    pub fn start(&mut self, size: (usize, usize)) {
        self.size = size;
        self.words.next_frame();
    }
}

fn screen(a: Px, b: Px) -> Px {
    std::array::from_fn(|i| a[i] + b[i] - a[i] * b[i])
}

fn whole(p: Px) -> Px {
    p.map(|v| v.clamp(0.0, 1.0))
}

impl Brush for Cpu {
    type L = Layer;

    fn filled(&mut self, p: Px) -> Layer {
        Layer::filled(self.size.0, self.size.1, p)
    }

    fn close_up(&mut self, raw: &Raw, (w, h): (usize, usize), per: f32) -> Layer {
        let (cx, cy) = (raw.width as f32 * 0.5, raw.height as f32 * 0.5);
        let (mx, my) = (self.size.0 as f32 * 0.125, self.size.1 as f32 * 0.125);
        Layer::from_fn(w, h, |x, y| sample_raw(raw, cx + (x - mx) * per, cy + (y - my) * per))
    }

    fn shot(&mut self, s: &Shot, behind: Option<&Layer>) -> Layer {
        Layer::from_fn(self.size.0, self.size.1, |x, y| {
            let (x, y) = moved(&s.back, x, y);
            let cover = s.edge.covers(x, y, s.radius, s.scale) * s.opacity;
            if cover <= 0.0 {
                return [0.0; 4];
            }
            let mut p = sample_raw(s.raw, (x - s.shown.x) * s.per, (y - s.shown.y) * s.per);
            if let Some(behind) = behind {
                p = over(times(p, s.shown.covers(x, y, 0.0, s.scale)), behind.sample(x * 0.25, y * 0.25));
            }
            times(s.grade.apply(p, x, y), cover)
        })
    }

    fn over(&mut self, under: Layer, top: &Layer, k: f32) -> Layer {
        under.with(top, |u, t| over(times(t, k), u))
    }

    fn words(&mut self, mut under: Layer, words: &Placed) -> Layer {
        let made = self.words.get(&words.picture, Layer::from_raw);
        let (w, h, row) = (made.w as f32 + 1.0, made.h as f32 + 1.0, under.w);
        under.px.par_chunks_mut(row).enumerate().for_each(|(y, line)| {
            let y = y as f32 + 0.5;
            if y < words.top || y > words.bottom {
                return;
            }
            for (x, p) in line.iter_mut().enumerate() {
                let (sx, sy) = moved(&words.back, x as f32 + 0.5, y);
                if sx > -1.0 && sy > -1.0 && sx < w && sy < h {
                    let q = made.sample_clear(sx, sy);
                    if q[3] > 0.0 {
                        *p = over(times(q, words.alpha), *p);
                    }
                }
            }
        });
        under
    }

    fn moved(&mut self, l: &Layer, back: [f32; 6], clear: bool) -> Layer {
        Layer::from_fn(l.w, l.h, |x, y| {
            let (x, y) = moved(&back, x, y);
            if clear { l.sample_clear(x, y) } else { l.sample(x, y) }
        })
    }

    fn blurred(&mut self, l: &Layer, sigma: f64) -> Layer {
        l.blurred(sigma)
    }

    fn smeared(&mut self, mut l: Layer, radius: usize) -> Layer {
        l.box_rows(radius);
        l.box_rows(radius);
        l
    }

    fn times(&mut self, mut l: Layer, k: Px) -> Layer {
        l.each(|_, _, p| std::array::from_fn(|i| p[i] * k[i]));
        l
    }

    fn apart(&mut self, l: &Layer, by: f32) -> Layer {
        Layer::from_fn(l.w, l.h, |x, y| {
            let (r, g, b) = (l.sample_clear(x + by, y), l.at(x as usize, y as usize), l.sample_clear(x - by, y));
            [r[0], g[1], b[2], r[3].max(g[3]).max(b[3])]
        })
    }

    fn mirrored(&mut self, l: Layer) -> Layer {
        let half = l.w.div_ceil(2);
        Layer::from_fn(l.w, l.h, |x, y| {
            let x = x as usize;
            l.at(if x >= half { l.w - 1 - x } else { x }, y as usize)
        })
    }

    fn blocks(&mut self, l: Layer, side: f32) -> Layer {
        // Blocks are counted from the bottom left, as Core Image does.
        let h = l.h as f32;
        Layer::from_fn(l.w, l.h, |x, y| l.sample(((x / side).floor() + 0.5) * side, h - (((h - y) / side).floor() + 0.5) * side))
    }

    fn lit(&mut self, l: Layer, by: &Layer, k: f32) -> Layer {
        l.with(by, |p, s| screen(whole(p), times(s, k)))
    }

    fn leak(&mut self, mut l: Layer, cx: f32, cy: f32, reach: f32, light: Px) -> Layer {
        l.each(|x, y, p| {
            let a = (1.0 - ((x - cx).hypot(y - cy) / reach)).clamp(0.0, 1.0);
            // Only where there is a picture: an overlay's surroundings stay clear.
            let lit = screen(whole(p), times(light, a * p[3]));
            [lit[0], lit[1], lit[2], p[3]]
        });
        l
    }

    fn circle(&mut self, mut l: Layer, inside: &Layer, radius: f32) -> Layer {
        let (cx, cy) = (l.w as f32 * 0.5, l.h as f32 * 0.5);
        l.each(|x, y, p| {
            let k = (1.0 - ((x - cx).hypot(y - cy) - radius) / 2.0).clamp(0.0, 1.0);
            mix(p, inside.at(x as usize, y as usize), k)
        });
        l
    }

    fn finish(&mut self, l: Layer) -> Result<ThumbImage> {
        Ok(l.to_bytes())
    }
}
