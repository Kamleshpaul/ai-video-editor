//! How pictures and words move, as plain numbers. Every renderer draws from these, so a project
//! looks the same wherever it is opened.

use genshorts_core::{Effect, EffectKind, Frame, Motion, TextAnimation};

/// What to do to a layer before drawing it: about its centre, in pixels, +x right and +y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub scale: f64,
    pub dx: f64,
    pub dy: f64,
    /// Degrees clockwise.
    pub turn: f64,
    pub alpha: f64,
}

impl Pose {
    const STILL: Self = Self { scale: 1.0, dx: 0.0, dy: 0.0, turn: 0.0, alpha: 1.0 };
}

pub(crate) fn motion(motion: Motion, age: Frame, duration: Frame, fps: f64, w: f64, h: f64) -> Pose {
    let denom = (duration - 1).max(1) as f64;
    let age = age.max(0) as f64;
    let smooth = smoothstep(age / denom);
    // Entrances take a third of a second, or half of a very short clip.
    let entry = ease_out_cubic(age / (fps * 0.35).min(denom * 0.5).max(1.0));
    let still = Pose::STILL;
    match motion {
        Motion::None => still,
        Motion::ZoomIn => Pose { scale: 1.0 + 0.12 * smooth, ..still },
        Motion::ZoomOut => Pose { scale: 1.12 - 0.12 * smooth, ..still },
        Motion::PanLeft => Pose { scale: 1.08, dx: (0.035 - 0.070 * smooth) * w, ..still },
        Motion::PanRight => Pose { scale: 1.08, dx: (-0.035 + 0.070 * smooth) * w, ..still },
        Motion::PunchIn => Pose { scale: 1.0 + 0.14 * ease_out_cubic(age / 6.0_f64.min(denom)), ..still },
        Motion::PopIn => {
            let t = (age / (fps * 0.4).min(denom * 0.5).max(1.0)).clamp(0.0, 1.0);
            let spring = if t < 1.0 { 1.0 - (-6.0 * t).exp() * (t * 9.0).cos() } else { 1.0 };
            Pose { scale: spring.max(0.02), alpha: (t * 5.0).min(1.0), ..still }
        }
        Motion::SlideInLeft => Pose { dx: -w * (1.0 - entry), ..still },
        Motion::SlideInRight => Pose { dx: w * (1.0 - entry), ..still },
        Motion::SlideInUp => Pose { dy: h * (1.0 - entry), ..still },
        Motion::Float => Pose { dy: (age / fps * std::f64::consts::TAU / 3.0).sin() * 0.012 * h, ..still },
    }
}

/// What a clip's effects do on a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Feel {
    pub pose: Pose,
    /// Gaussian sigma, pixels.
    pub blur: f64,
    pub glow: f64,
    /// Pixels red goes left and blue goes right.
    pub split: f64,
    /// Strength and centre (fractions of the canvas) of the warm light.
    pub leak: Option<(f64, f64, f64)>,
    /// Stops.
    pub exposure: f64,
    pub mirror: bool,
    /// Pixels along the side of a block.
    pub block: f64,
}

pub(crate) fn feel(effects: &[Effect], age: Frame, fps: f64, w: f64, h: f64) -> Feel {
    let mut f = Feel { pose: Pose::STILL, blur: 0.0, glow: 0.0, split: 0.0, leak: None, exposure: 0.0, mirror: false, block: 0.0 };
    let side = w.min(h);
    let t = age.max(0) as f64 / fps;
    for e in effects {
        let amount = f64::from(e.amount.clamp(0.0, 1.0));
        if amount <= 0.0 {
            continue;
        }
        match e.kind {
            EffectKind::Shake => {
                let sway = |a: f64, b: f64, c: f64| ((t * a).sin() + (t * b + c).sin() * 0.7) / 1.7;
                f.pose.dx += sway(31.0, 47.0, 1.3) * 0.022 * amount * side;
                f.pose.dy += sway(37.0, 53.0, 4.1) * 0.022 * amount * side;
                f.pose.turn += sway(23.0, 41.0, 2.2) * 1.1 * amount;
                // Larger, so its edges never come into view.
                f.pose.scale *= 1.0 + 0.09 * amount;
            }
            EffectKind::Pulse => f.pose.scale *= 1.0 + 0.14 * amount * (-7.0 * (t / 0.5).fract()).exp(),
            EffectKind::Glow => f.glow = f.glow.max(amount),
            EffectKind::Blur => f.blur += 0.03 * amount * side,
            EffectKind::FocusIn => f.blur += 0.045 * amount * side * (1.0 - ease_out_cubic(t / 0.5)),
            EffectKind::RgbSplit => f.split += (0.007 + 0.005 * (t * 17.0).sin()) * amount * side,
            EffectKind::LightLeak => f.leak = Some((amount, 0.5 + 0.55 * (t * 0.9).sin(), 0.2 + 0.2 * (t * 0.6).cos())),
            EffectKind::Flicker => f.exposure += 0.55 * amount * ((t * 41.0).sin() * (t * 67.0 + 1.0).sin()),
            EffectKind::Mirror => f.mirror = true,
            EffectKind::Pixelate => f.block = f.block.max((0.006 + 0.05 * amount) * side),
        }
    }
    f
}

pub(crate) fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn bounce(t: f64) -> f64 {
    let (n, d) = (7.5625, 2.75);
    if t < 1.0 / d {
        n * t * t
    } else if t < 2.0 / d {
        let t = t - 1.5 / d;
        n * t * t + 0.75
    } else if t < 2.5 / d {
        let t = t - 2.25 / d;
        n * t * t + 0.9375
    } else {
        let t = t - 2.625 / d;
        n * t * t + 0.984_375
    }
}

/// How a title or caption comes in and goes out: `(opacity, scale, pixels up)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn text_entry(
    anim: TextAnimation,
    age: Frame,
    duration: Frame,
    fade_in: Frame,
    fade_out: Frame,
    fps: f64,
    out_w: f64,
    out_h: f64,
    is_title: bool,
) -> (f64, f64, f64) {
    let scale_ref = out_w.min(out_h) / 1080.0;
    let mut alpha = 1.0_f64;
    let mut scale = 1.0_f64;
    let mut dy = 0.0_f64;

    let age_f = age.max(0) as f64;
    match anim {
        TextAnimation::None | TextAnimation::Typewriter => {}
        TextAnimation::Fade => {
            let len = (fps * 0.22).round().max(4.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= ease_out_cubic(t);
        }
        TextAnimation::Pop => {
            // Quick spring overshoot completed in ~7 frames (< 8 frames at 30fps).
            let len = (fps * 0.23).round().clamp(5.0, 7.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= (age_f / 2.5).clamp(0.0, 1.0);
            // Damped spring overshoot: starts ~0.72, peaks ~1.07 around t=0.55, settles at 1.0.
            if t < 1.0 {
                let s = 1.0 - (-6.5 * t).exp() * (t * 7.2).cos();
                scale = 0.72 + 0.28 * s;
            }
        }
        TextAnimation::SlideUp => {
            let len = (fps * 0.27).round().clamp(6.0, 10.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            let e = ease_out_cubic(t);
            alpha *= (age_f / (len * 0.65)).clamp(0.0, 1.0);
            dy = -34.0 * scale_ref * (1.0 - e);
        }
        TextAnimation::Bounce => {
            let len = (fps * 0.6).max(8.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= (age_f / 2.0).clamp(0.0, 1.0);
            dy = 260.0 * scale_ref * (1.0 - bounce(t));
        }
        TextAnimation::Zoom => {
            let len = (fps * 0.24).max(5.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= t.sqrt();
            scale = 1.0 + 1.6 * (1.0 - ease_out_cubic(t));
        }
    }

    // Explicit clip fade_in override / multiplication.
    if fade_in > 0 && age < fade_in {
        alpha *= (age_f / fade_in as f64).clamp(0.0, 1.0);
    }

    // Brief end fade for titles (or explicit fade_out on any text).
    let out_len = if fade_out > 0 {
        fade_out as f64
    } else if is_title && duration > 10 {
        (fps * 0.16).round().clamp(4.0, 6.0)
    } else {
        0.0
    };
    if out_len > 0.0 {
        let remaining = (duration - 1 - age).max(0) as f64;
        if remaining < out_len {
            alpha *= (remaining / out_len).clamp(0.0, 1.0);
        }
    }

    (alpha.clamp(0.0, 1.0), scale.max(0.05), dy)
}

fn ease_out_cubic(t: f64) -> f64 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}
