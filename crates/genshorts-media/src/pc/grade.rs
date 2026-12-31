//! Colour changes: exposure, contrast, warmth, tones, vignette and grain.
use super::picture::{Px, to_linear, to_srgb};
use genshorts_core::{ColorAdjust, Frame};

/// Where the tone curve's points are, as sRGB bytes.
const TONES: [f32; 9] = [0.0, 20.0, 50.0, 90.0, 128.0, 170.0, 210.0, 240.0, 255.0];

/// How far shadows and highlights move those points at 0.6 (and lower highlights at 1), measured
/// from Core Image's filters.
const SHADOWS_UP: [f32; 9] = [0.0, 17.0, 26.0, 32.0, 27.0, 16.0, 6.0, 3.0, 0.0];
const SHADOWS_DOWN: [f32; 9] = [0.0, -13.0, -20.0, -7.0, -4.0, -1.0, 1.0, 1.0, 0.0];
const HIGHLIGHTS_UP: [f32; 9] = [0.0, 1.0, 1.0, -2.0, 0.0, 17.0, 20.0, 8.0, 0.0];
const HIGHLIGHTS_DOWN: [f32; 9] = [0.0, 0.0, 0.0, 0.0, -2.0, -7.0, -12.0, -9.0, -8.0];
const HIGHLIGHTS_ALL_DOWN: [f32; 9] = [0.0, 0.0, 0.0, 0.0, -3.0, -12.0, -30.0, -37.0, -40.0];

/// Colour changes, ready to apply to many pixels. `apply` has a twin in `gpu.wgsl`.
#[derive(Clone)]
pub(super) struct Grade {
    pub on: bool,
    pub exposure: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub gain: [f32; 3],
    /// What the curve adds at each of `TONES`, 0..1.
    pub curve: Option<[f32; 9]>,
    pub vignette: f32,
    pub grain: f32,
    pub seed: u32,
    pub cx: f32,
    pub cy: f32,
    /// One over half the short side.
    pub per: f32,
}

fn luma(p: [f32; 3]) -> f32 {
    p[0] * 0.2126 + p[1] * 0.7152 + p[2] * 0.0722
}

/// What light of this temperature looks like, in linear sRGB with green at 1.
fn light(kelvin: f64) -> [f64; 3] {
    // CIE daylight locus, then Planck's below 4000 K.
    let t = kelvin.clamp(1700.0, 25000.0);
    let x = if t >= 4000.0 {
        let (a, b, c, d) = if t <= 7000.0 { (-4.6070e9, 2.9678e6, 99.11, 0.244_063) } else { (-2.0064e9, 1.9018e6, 247.48, 0.237_040) };
        a / t.powi(3) + b / t.powi(2) + c / t + d
    } else {
        -0.266_123_9e9 / t.powi(3) - 0.234_358_9e6 / t.powi(2) + 877.6956 / t + 0.179_910
    };
    let y = if t >= 4000.0 { -3.0 * x * x + 2.870 * x - 0.275 } else { -0.954_947_6 * x.powi(3) - 1.374_185_93 * x * x + 2.091_370_15 * x - 0.167_488_67 };
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let r = 3.2406 * cx - 1.5372 - 0.4986 * cz;
    let g = -0.9689 * cx + 1.8758 + 0.0415 * cz;
    let b = 0.0557 * cx - 0.2040 + 1.0570 * cz;
    [r / g, 1.0, b / g]
}

impl Grade {
    pub fn new(g: ColorAdjust, frame: Frame, w: f64, h: f64) -> Self {
        let mut gain = [1.0; 3];
        if g.temperature.abs() > 0.001 || g.tint.abs() > 0.001 {
            let target = light((6500.0 - f64::from(g.temperature) * 2200.0).clamp(2000.0, 12000.0));
            let neutral = light(6500.0);
            gain = std::array::from_fn(|i| target[i] / neutral[i]);
            let level = 0.2126 * gain[0] + 0.7152 * gain[1] + 0.0722 * gain[2];
            let tint = f64::from(g.tint);
            let green = [1.0 - 0.253 * tint, 1.0 + 0.117 * tint, 1.0 - 0.22 * tint];
            gain = std::array::from_fn(|i| gain[i] / level * green[i]);
        }
        let curve = (g.shadows.abs() > 0.001 || g.highlights.abs() > 0.001).then(|| {
            let (s, h) = (g.shadows.clamp(-1.0, 1.0), g.highlights.clamp(-1.0, 1.0));
            std::array::from_fn(|i| {
                let dark = if s > 0.0 { SHADOWS_UP[i] } else { -SHADOWS_DOWN[i] } * s / 0.6;
                let bright = if h > 0.0 {
                    HIGHLIGHTS_UP[i] * h / 0.6
                } else if h > -0.6 {
                    HIGHLIGHTS_DOWN[i] * -h / 0.6
                } else {
                    HIGHLIGHTS_DOWN[i] + (HIGHLIGHTS_ALL_DOWN[i] - HIGHLIGHTS_DOWN[i]) * (-h - 0.6) / 0.4
                };
                (dark + bright) / 255.0
            })
        });
        let exposure = 2f64.powf(f64::from(g.exposure) * 2.0);
        Self {
            on: !g.is_neutral(),
            exposure: exposure as f32,
            saturation: (1.0 + g.saturation).max(0.0),
            contrast: (1.0 + g.contrast * 0.6).max(0.05),
            gain: gain.map(|v| v as f32),
            curve,
            vignette: (g.vignette * 1.5).clamp(0.0, 2.0),
            grain: (g.grain * 0.14).clamp(0.0, 0.25),
            seed: (frame as u32).wrapping_mul(0x9E37_79B1),
            cx: w as f32 * 0.5,
            cy: h as f32 * 0.5,
            per: 2.0 / w.min(h) as f32,
        }
    }

    pub fn apply(&self, p: Px, x: f32, y: f32) -> Px {
        if !self.on || p[3] <= 0.0 {
            return p;
        }
        let a = p[3];
        let mut c: [f32; 3] = std::array::from_fn(|i| p[i] / a * self.exposure);
        let l = luma(c);
        c = c.map(|v| ((l + (v - l) * self.saturation) - 0.5) * self.contrast + 0.5);
        c = std::array::from_fn(|i| (c[i] * self.gain[i]).max(0.0));
        if let Some(curve) = &self.curve {
            // By the brightest channel, keeping the colour.
            let l = c[0].max(c[1]).max(c[2]).clamp(1e-5, 1.0);
            let v = to_srgb(l);
            let at = TONES.iter().rposition(|t| v * 255.0 >= *t).unwrap_or(0).min(TONES.len() - 2);
            let t = (v * 255.0 - TONES[at]) / (TONES[at + 1] - TONES[at]);
            let k = to_linear((v + curve[at] + (curve[at + 1] - curve[at]) * t).clamp(0.0, 1.0)) / l;
            c = c.map(|v| v * k);
        }
        if self.vignette > 0.0 {
            let d = ((x - self.cx).powi(2) + (y - self.cy).powi(2)) * self.per * self.per;
            let k = (-self.vignette * d * (0.264 + 0.04 * d)).exp();
            c = c.map(|v| v * k);
        }
        if self.grain > 0.0 {
            let n = noise(x as i32, y as i32, self.seed);
            c = c.map(|v| {
                let v = v.clamp(0.0, 1.0);
                let soft = if n <= 0.5 { v - (1.0 - 2.0 * n) * v * (1.0 - v) } else { v + (2.0 * n - 1.0) * (v.sqrt() - v) };
                v + (soft - v) * self.grain
            });
        }
        [c[0] * a, c[1] * a, c[2] * a, a]
    }
}

/// Even random numbers 0..1, the same for the same pixel and frame.
fn noise(x: i32, y: i32, seed: u32) -> f32 {
    let mut v = (x as u32).wrapping_mul(0x85EB_CA6B) ^ (y as u32).wrapping_mul(0xC2B2_AE35) ^ seed;
    v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
    v = (v ^ (v >> 12)).wrapping_mul(0x297A_2D39);
    ((v ^ (v >> 15)) >> 8) as f32 / (1 << 24) as f32
}
