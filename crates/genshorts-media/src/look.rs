//! How pictures and words move, as plain numbers. Every renderer draws from these, so a project
//! looks the same wherever it is opened.

use genshorts_core::{Asset, Effect, EffectKind, Fit, Frame, Motion, TextAnimation, Transform};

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

/// How many pixels wide and high the window is that a clip is seen through.
pub(crate) fn window(t: &Transform, w: f64, h: f64) -> (f64, f64) {
    (w * f64::from(t.width.clamp(0.02, 1.0)), h * f64::from(t.height.clamp(0.02, 1.0)))
}

/// How many pixels long the longer side of a picture is when it is placed like this.
pub(crate) fn shown(asset: &Asset, t: &Transform, fit: Fit, (w, h): (f64, f64)) -> f64 {
    let (w, h) = window(t, w, h);
    let (aw, ah) = (f64::from(asset.width.max(1)), f64::from(asset.height.max(1)));
    let k = if fit == Fit::Fill { (w / aw).max(h / ah) } else { (w / aw).min(h / ah) };
    aw.max(ah) * k * f64::from(t.scale)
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
        Motion::PunchIn => Pose { scale: 1.0 + 0.14 * ease_out_cubic(age / (fps * 0.2).max(1.0).min(denom)), ..still },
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
    let fps = fps.max(1.0);
    match anim {
        TextAnimation::None | TextAnimation::Typewriter => {}
        TextAnimation::Fade => {
            let len = (fps * 0.22).round().max(1.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= ease_out_cubic(t);
        }
        TextAnimation::Pop => {
            // Quick spring overshoot completed in ~0.23s (~7 frames at 30fps).
            let len = (fps * 0.23).round().max(1.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= (age_f / (fps / 12.0)).clamp(0.0, 1.0);
            // Damped spring overshoot: starts ~0.72, peaks ~1.07 around t=0.55, settles at 1.0.
            if t < 1.0 {
                let s = 1.0 - (-6.5 * t).exp() * (t * 7.2).cos();
                scale = 0.72 + 0.28 * s;
            }
        }
        TextAnimation::SlideUp => {
            let len = (fps * 0.27).round().max(1.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            let e = ease_out_cubic(t);
            alpha *= (age_f / (len * 0.65)).clamp(0.0, 1.0);
            dy = -34.0 * scale_ref * (1.0 - e);
        }
        TextAnimation::Bounce => {
            let len = (fps * 0.6).max(1.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= (age_f / (fps / 15.0)).clamp(0.0, 1.0);
            dy = 260.0 * scale_ref * (1.0 - bounce(t));
        }
        TextAnimation::Zoom => {
            let len = (fps * 0.24).max(1.0);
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
    } else if is_title && duration as f64 > fps / 3.0 {
        (fps * 0.16).round().max(1.0)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punch_in_is_time_based_and_matches_30fps() {
        for f30 in 0..=6 {
            let p30 = motion(Motion::PunchIn, f30, 30, 30.0, 1080.0, 1920.0);
            let p60 = motion(Motion::PunchIn, f30 * 2, 60, 60.0, 1080.0, 1920.0);
            assert!((p30.scale - p60.scale).abs() < 1e-3, "f30={f30}: {p30:?} vs {p60:?}");
        }
        // Exactly matches old `age / 6.0` at 30 fps.
        let p30_3 = motion(Motion::PunchIn, 3, 30, 30.0, 1080.0, 1920.0);
        assert!((p30_3.scale - (1.0 + 0.14 * ease_out_cubic(0.5))).abs() < 1e-9);
    }

    #[test]
    fn text_entry_is_time_based_and_matches_30fps() {
        for anim in [TextAnimation::Fade, TextAnimation::Pop, TextAnimation::SlideUp, TextAnimation::Bounce, TextAnimation::Zoom] {
            for f30 in [0, 1, 2, 4, 6, 10] {
                let a30 = text_entry(anim, f30, 30, 0, 0, 30.0, 1080.0, 1920.0, true);
                let a60 = text_entry(anim, f30 * 2, 60, 0, 0, 60.0, 1080.0, 1920.0, true);
                assert!((a30.0 - a60.0).abs() < 0.08, "{anim:?} f30={f30} alpha: {} vs {}", a30.0, a60.0);
                assert!((a30.1 - a60.1).abs() < 0.08, "{anim:?} f30={f30} scale: {} vs {}", a30.1, a60.1);
                assert!((a30.2 - a60.2).abs() < 18.0, "{anim:?} f30={f30} dy: {} vs {}", a30.2, a60.2);
            }
            for rem30 in [0, 2, 4] {
                let a30 = text_entry(anim, 30 - 1 - rem30, 30, 0, 0, 30.0, 1080.0, 1920.0, true);
                let a60 = text_entry(anim, 60 - 1 - rem30 * 2, 60, 0, 0, 60.0, 1080.0, 1920.0, true);
                assert!((a30.0 - a60.0).abs() < 1e-9, "{anim:?} rem30={rem30} alpha: {} vs {}", a30.0, a60.0);
            }
        }
        // Pop is not clamped to 7 frames at 60 fps: at frame 7 (0.117s) it must not yet have settled.
        let pop_mid_60 = text_entry(TextAnimation::Pop, 7, 60, 0, 0, 60.0, 1080.0, 1920.0, false);
        assert!((pop_mid_60.1 - 1.0).abs() > 1e-6, "Pop settled too early at 60fps: {pop_mid_60:?}");
        // Pop takes 14 frames at 60 fps, matching 7 frames at 30 fps.
        assert_eq!(text_entry(TextAnimation::Pop, 14, 60, 0, 0, 60.0, 1080.0, 1920.0, false).1, 1.0);
        // SlideUp is not clamped to 10 frames at 60 fps: at frame 10 (0.167s) it must still be moving.
        let slide_mid_60 = text_entry(TextAnimation::SlideUp, 10, 60, 0, 0, 60.0, 1080.0, 1920.0, false);
        assert!(slide_mid_60.2.abs() > 1.0, "SlideUp finished too early at 60fps: {slide_mid_60:?}");
        // Title end fade is not clamped to 6 frames at 60 fps: at 7 frames remaining it should still be fading.
        let end_60 = text_entry(TextAnimation::None, 52, 60, 0, 0, 60.0, 1080.0, 1920.0, true);
        assert!(end_60.0 < 0.99, "title end fade clamped at 60fps: {end_60:?}");
        // Exact 30 fps check for Pop alpha (`age / 2.5`) and Bounce alpha (`age / 2.0`).
        assert!((text_entry(TextAnimation::Pop, 1, 30, 0, 0, 30.0, 1080.0, 1920.0, false).0 - 0.4).abs() < 1e-9);
        assert!((text_entry(TextAnimation::Bounce, 1, 30, 0, 0, 30.0, 1080.0, 1920.0, false).0 - 0.5).abs() < 1e-9);
    }
}
