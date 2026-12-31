//! One finished frame of a project. The steps and their order are those of the Mac's compositor
//! (`render/compositor.rs`): change both together. How each step is carried out is up to a
//! `Brush`: the graphics card's (`gpu.rs`) or the processor's (`cpu.rs`).
use super::cpu::Cpu;
use super::gpu::{AGAIN, Gpu};
use super::grade::Grade;
use super::picture::{Place, Px, Raw, colour, times};
use super::words::{Placed, Words};
use crate::common::{behind_people, find_active_transition};
use crate::look::{self, Feel};
use crate::{Result, ThumbImage};
use genshorts_core::{AssetKind, CaptionCue, Clip, ClipContent, Fit, Frame, Project, Rgba, TrackKind, TransitionKind};
use std::sync::Arc;
use std::time::Instant;

/// Where the pictures come from: decoded frames of clips, and stills.
pub(super) trait Pictures {
    /// The picture of `clip` at `frame`, about as large as it is drawn. None when its file is gone.
    fn picture(&mut self, project: &Project, clip: &Clip, frame: Frame) -> Option<Raw>;
}

/// The steps a frame is made of. A layer is as large as the canvas, in linear light and
/// premultiplied. Points are in pixels from the top left.
pub(super) trait Brush {
    type L;
    fn filled(&mut self, p: Px) -> Self::L;
    /// A small layer showing a picture around its middle, `per` of its pixels to each one.
    fn close_up(&mut self, raw: &Raw, size: (usize, usize), per: f32) -> Self::L;
    fn shot(&mut self, shot: &Shot, behind: Option<&Self::L>) -> Self::L;
    /// `top` at `k` of its opacity over `under`.
    fn over(&mut self, under: Self::L, top: &Self::L, k: f32) -> Self::L;
    fn words(&mut self, under: Self::L, words: &Placed) -> Self::L;
    /// Each point shows what was at `back` of it. Outside is clear, or else repeats the edge.
    fn moved(&mut self, l: &Self::L, back: [f32; 6], clear: bool) -> Self::L;
    /// Gaussian blur; the edges repeat outwards.
    fn blurred(&mut self, l: &Self::L, sigma: f64) -> Self::L;
    /// Smeared sideways.
    fn smeared(&mut self, l: Self::L, radius: usize) -> Self::L;
    fn times(&mut self, l: Self::L, k: Px) -> Self::L;
    /// Red moved one way and blue the other.
    fn apart(&mut self, l: &Self::L, by: f32) -> Self::L;
    /// The left half again on the right.
    fn mirrored(&mut self, l: Self::L) -> Self::L;
    fn blocks(&mut self, l: Self::L, side: f32) -> Self::L;
    /// Lit by `k` of another layer.
    fn lit(&mut self, l: Self::L, by: &Self::L, k: f32) -> Self::L;
    /// Lit by a round light.
    fn leak(&mut self, l: Self::L, x: f32, y: f32, reach: f32, light: Px) -> Self::L;
    /// `inside` shown in a circle in the middle.
    fn circle(&mut self, l: Self::L, inside: &Self::L, radius: f32) -> Self::L;
    fn finish(&mut self, l: Self::L) -> Result<ThumbImage>;
}

/// A clip's picture, and how to place it.
pub(super) struct Shot<'a> {
    pub raw: &'a Raw,
    pub back: [f32; 6],
    /// Where the picture is before it is moved, and how many of its pixels go to one there.
    pub shown: Rect,
    pub per: f32,
    /// Where it is cut off, with rounded corners.
    pub edge: Rect,
    pub radius: f32,
    pub scale: f32,
    pub opacity: f32,
    pub grade: &'a Grade,
}

/// Draws frames on the graphics card when there is a good one, and otherwise on the processor.
pub(super) struct Painter {
    words: Words,
    gpu: Option<Gpu>,
    cpu: Cpu,
    /// Since when it has been without the card it would like to use.
    waits: Option<Instant>,
}

impl Painter {
    pub fn new() -> Self {
        Self { gpu: Gpu::new(), waits: Some(Instant::now()), ..Self::on_cpu() }
    }

    pub fn on_cpu() -> Self {
        Self { words: Words::default(), gpu: None, cpu: Cpu::default(), waits: None }
    }

    #[cfg(test)]
    pub fn has_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    pub fn frame(&mut self, project: &Project, frame: Frame, size: (u32, u32), cues: &[CaptionCue], pictures: &mut dyn Pictures) -> ThumbImage {
        let size = (size.0.max(2) as usize, size.1.max(2) as usize);
        if self.gpu.is_none() && self.waits.is_some_and(|since| since.elapsed() > AGAIN) {
            (self.gpu, self.waits) = (Gpu::new(), Some(Instant::now()));
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.start(size);
            let l = draw(gpu, project, frame, size, cues, pictures, &mut self.words);
            match gpu.finish(l) {
                Ok(picture) => return picture,
                // The driver was reset, or the card can't do it: carry on without it for a while.
                Err(_) => (self.gpu, self.waits) = (None, Some(Instant::now())),
            }
        }
        self.cpu.start(size);
        let l = draw(&mut self.cpu, project, frame, size, cues, pictures, &mut self.words);
        l.to_bytes()
    }
}

fn draw<B: Brush>(b: &mut B, project: &Project, frame: Frame, size: (usize, usize), cues: &[CaptionCue], pictures: &mut dyn Pictures, words: &mut Words) -> B::L {
    let fps = f64::from(project.canvas.fps.max(1));
    let mut all = b.filled(colour(Rgba { a: 1.0, ..project.canvas.background }));
    let behind = behind_people(project, frame);
    let is_behind = |at: usize, clip: &Clip| clip.behind && behind.as_ref().is_some_and(|(main, _)| *main != at);
    for (at, track) in project.tracks.iter().enumerate().filter(|(_, t)| !t.hidden) {
        match track.kind {
            TrackKind::Audio => {}
            TrackKind::Video => {
                let layer = if let Some(tr) = find_active_transition(&track.clips, frame)
                    .filter(|tr| {
                        !tr.outgoing_idx.is_some_and(|o| is_behind(at, &track.clips[o]))
                            && !is_behind(at, &track.clips[tr.incoming_idx])
                    })
                {
                    let from = match tr.outgoing_idx {
                        Some(o) => media(b, project, &track.clips[o], frame, size, pictures),
                        None => Some(b.filled([0.0, 0.0, 0.0, 0.0])),
                    };
                    let to = media(b, project, &track.clips[tr.incoming_idx], frame, size, pictures);
                    match (from, to) {
                        (Some(from), Some(to)) => Some(transition(b, tr.kind, tr.progress, from, to, size)),
                        (from, to) => from.or(to),
                    }
                } else {
                    track.clips.iter().find(|c| c.contains(frame) && !is_behind(at, c)).and_then(|clip| media(b, project, clip, frame, size, pictures))
                };
                if let Some(layer) = layer {
                    all = b.over(all, &layer, 1.0);
                }
                // The Mac puts the people in the main video back on top of these. Nothing here
                // can find people yet, so they only go below everything else.
                for clip in behind.iter().filter(|(main, _)| *main == at).flat_map(|(_, clips)| clips) {
                    if let Some(layer) = media(b, project, clip, frame, size, pictures) {
                        all = b.over(all, &layer, 1.0);
                    } else if let Some(placed) = title(words, clip, frame, size, fps) {
                        all = b.words(all, &placed);
                    }
                }
            }
            TrackKind::Text => {
                for clip in track.clips.iter().filter(|c| c.contains(frame) && !is_behind(at, c)) {
                    if let Some(placed) = title(words, clip, frame, size, fps) {
                        all = b.words(all, &placed);
                    }
                }
            }
        }
    }
    if project.captions.enabled {
        for cue in cues.iter().filter(|c| frame >= c.start && frame < c.end) {
            if let Some(placed) = words.caption(size, cue, &project.style.caption, frame, fps) {
                all = b.words(all, &placed);
            }
        }
    }
    all
}

fn title(words: &mut Words, clip: &Clip, frame: Frame, size: (usize, usize), fps: f64) -> Option<Placed> {
    let ClipContent::Text { text, style } = &clip.content else { return None };
    words.title(size, text, style, clip, frame, fps)
}

/// Shown for a clip whose file is missing.
fn missing(w: usize, h: usize) -> Raw {
    let band = (w.min(h) / 16).max(4);
    let rgba = (0..w * h).flat_map(|i| if ((i % w + i / w) / band).is_multiple_of(2) { [29, 29, 34, 255] } else { [38, 38, 44, 255] }).collect();
    Arc::new(ThumbImage { width: w as u32, height: h as u32, rgba })
}

#[derive(Clone, Copy)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// How much of a pixel at a point lies inside, with rounded corners.
    pub fn covers(&self, x: f32, y: f32, radius: f32, scale: f32) -> f32 {
        let (hw, hh) = (self.w * 0.5, self.h * 0.5);
        let r = radius.min(hw).min(hh);
        let (qx, qy) = ((x - self.x - hw).abs() - hw + r, (y - self.y - hh).abs() - hh + r);
        let away = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
        (0.5 - away * scale).clamp(0.0, 1.0)
    }
}

fn media<B: Brush>(b: &mut B, project: &Project, clip: &Clip, frame: Frame, (w, h): (usize, usize), pictures: &mut dyn Pictures) -> Option<B::L> {
    let ClipContent::Media { asset, fit, .. } = &clip.content else { return None };
    if project.asset(asset)?.kind == AssetKind::Audio {
        return None;
    }
    let (wf, hf) = (w as f64, h as f64);
    let fps = f64::from(project.canvas.fps.max(1));
    let age = frame - clip.start;
    let pose = look::motion(clip.motion, age, clip.duration, fps, wf, hf);
    let feel = look::feel(&clip.effects, age, fps, wf, hf);
    let t = project.transform_at(clip, frame);
    let scale = f64::from(t.scale).max(0.01) * pose.scale * feel.pose.scale;
    let turn = f64::from(t.rotation) + pose.turn + feel.pose.turn;
    let (dx, dy) = (f64::from(t.x) * wf + pose.dx + feel.pose.dx, f64::from(t.y) * hf + pose.dy + feel.pose.dy);

    let mut opacity = f64::from(t.opacity.clamp(0.0, 1.0)) * pose.alpha;
    let part = |n: Frame, of: Frame| (n.max(0) as f64 / of as f64).clamp(0.0, 1.0);
    if clip.fade_in > 0 {
        opacity *= part(age, clip.fade_in);
    }
    if clip.fade_out > 0 {
        opacity *= part(clip.end() - 1 - frame, clip.fade_out);
    }

    let found = pictures.picture(project, clip, frame);
    let mut color = clip.color.plus(project.style.grade);
    if found.is_none() {
        color = Default::default();
    }
    let raw = found.unwrap_or_else(|| missing(w, h));
    let (sw, sh) = (f64::from(raw.width), f64::from(raw.height));
    let (ww, wh) = look::window(&t, wf, hf);
    let window = Rect { x: ((wf - ww) * 0.5) as f32, y: ((hf - wh) * 0.5) as f32, w: ww as f32, h: wh as f32 };
    let (fill, whole) = ((ww / sw).max(wh / sh), (ww / sw).min(wh / sh));
    let filling = *fit == Fit::Fill || (*fit == Fit::BlurFit && (sw * whole - ww).abs() < 2.0 && (sh * whole - wh).abs() < 2.0);
    let s = if filling { fill } else { whole };
    let shown = Rect {
        x: window.x + ((ww - sw * s) * f64::from(t.focus_x)) as f32,
        y: window.y + ((wh - sh * s) * f64::from(t.focus_y)) as f32,
        w: (sw * s) as f32,
        h: (sh * s) as f32,
    };
    let behind = (*fit == Fit::BlurFit && !filling).then(|| {
        // The picture filling the canvas, blurred and a little darker, a quarter of its size.
        let small = b.close_up(&raw, (w.div_ceil(4), h.div_ceil(4)), (4.0 / ((wf / sw).max(hf / sh) * 1.06)) as f32);
        let soft = b.blurred(&small, (w.min(h) as f64 / 1080.0 * 44.0).clamp(8.0, 80.0) / 4.0);
        let dim = 2f32.powf(-0.35);
        b.times(soft, [dim, dim, dim, 1.0])
    });
    let shot = Shot {
        raw: &raw,
        back: Place::about(wf * 0.5, hf * 0.5, scale, turn, dx, dy).back(),
        shown,
        per: (1.0 / s) as f32,
        edge: if *fit == Fit::Fit { shown } else { window },
        radius: if t.corner_radius > 0.001 { t.corner_radius * w.min(h) as f32 } else { 0.0 },
        scale: scale as f32,
        // Effects look at a pixel's neighbours, so with any of them opacity comes last.
        opacity: if feel.is_plain() { opacity as f32 } else { 1.0 },
        grade: &Grade::new(color, frame, wf, hf),
    };
    let mut layer = b.shot(&shot, behind.as_ref());
    if !feel.is_plain() {
        layer = felt(b, layer, &feel, (w, h));
        if opacity < 0.999 {
            layer = b.times(layer, [opacity as f32; 4]);
        }
    }
    Some(layer)
}

impl Feel {
    fn is_plain(&self) -> bool {
        self.blur == 0.0 && self.glow == 0.0 && self.split == 0.0 && self.leak.is_none() && self.exposure == 0.0 && !self.mirror && self.block == 0.0
    }
}

fn felt<B: Brush>(b: &mut B, mut l: B::L, feel: &Feel, (w, h): (usize, usize)) -> B::L {
    let (wf, hf) = (w as f32, h as f32);
    if feel.mirror {
        l = b.mirrored(l);
    }
    if feel.block > 1.0 {
        l = b.blocks(l, feel.block as f32);
    }
    if feel.blur >= 0.3 {
        l = b.blurred(&l, feel.blur);
    }
    if feel.split > 0.3 {
        l = b.apart(&l, feel.split as f32);
    }
    if feel.exposure.abs() > 0.005 {
        let k = 2f32.powf(feel.exposure as f32);
        l = b.times(l, [k, k, k, 1.0]);
    }
    if feel.glow > 0.0 {
        let soft = b.blurred(&l, f64::from(wf.min(hf)) * 0.022);
        l = b.lit(l, &soft, 0.65 * feel.glow as f32);
    }
    if let Some((strength, x, y)) = feel.leak {
        let warm = colour(Rgba { r: 1.0, g: 0.48, b: 0.16, a: 1.0 });
        l = b.leak(l, x as f32 * wf, y as f32 * hf, wf.max(hf) * 0.6, times(warm, 0.75 * strength as f32));
    }
    l
}

fn transition<B: Brush>(b: &mut B, kind: TransitionKind, t: f64, from: B::L, to: B::L, (w, h): (usize, usize)) -> B::L {
    let (wf, hf) = (w as f64, h as f64);
    let side = wf.min(hf);
    let t = t.clamp(0.0, 1.0);
    let smooth = look::smoothstep(t);
    let far = 1.0 - (t * 2.0 - 1.0).abs();
    let slide = |b: &mut B, dx: f64, dy: f64| {
        let along = |s: f64| [1.0, 0.0, 0.0, 1.0, (-dx * s) as f32, (-dy * s) as f32];
        let mut l = b.filled([0.0, 0.0, 0.0, 1.0]);
        for (one, s) in [(&from, smooth), (&to, smooth - 1.0)] {
            let moved = b.moved(one, along(s), true);
            l = b.over(l, &moved, 1.0);
        }
        l
    };
    let grown = |s: f64, turn: f64| Place::about(wf * 0.5, hf * 0.5, s, turn, 0.0, 0.0).back();
    match kind {
        TransitionKind::Crossfade => b.over(from, &to, smooth as f32),
        TransitionKind::DipToBlack => {
            let (l, k) = if t < 0.5 { (from, (1.0 - t * 2.0).powi(2)) } else { (to, 1.0 - (2.0 - t * 2.0).powi(2)) };
            let black = b.filled([0.0, 0.0, 0.0, 1.0]);
            b.over(black, &l, k as f32)
        }
        TransitionKind::Flash => {
            let (l, u) = if t < 0.5 { (from, t * 2.0) } else { (to, 2.0 - t * 2.0) };
            let white = b.filled([1.0; 4]);
            b.over(l, &white, (u * u) as f32)
        }
        TransitionKind::SlideLeft => slide(b, -wf, 0.0),
        TransitionKind::SlideRight => slide(b, wf, 0.0),
        TransitionKind::SlideUp => slide(b, 0.0, -hf),
        TransitionKind::SlideDown => slide(b, 0.0, hf),
        TransitionKind::Spin => {
            // Each half turns away from, or into, upright, and grows so no corner shows.
            let (one, turn) = if t < 0.5 { (&from, far) } else { (&to, -far) };
            let l = b.moved(one, grown(1.0 + 1.2 * far, (turn * 0.9).to_degrees()), false);
            let sigma = far * side * 0.012;
            if sigma < 0.3 { l } else { b.blurred(&l, sigma) }
        }
        TransitionKind::Blur => {
            let sigma = far * side * 0.05;
            if sigma < 0.3 {
                return b.over(from, &to, smooth as f32);
            }
            let (from, to) = (b.blurred(&from, sigma), b.blurred(&to, sigma));
            b.over(from, &to, smooth as f32)
        }
        TransitionKind::Glitch => {
            // It jumps back and forth before it settles.
            let one = if (0.35..0.45).contains(&t) || (0.5..0.6).contains(&t) || t > 0.68 { &to } else { &from };
            let jump = (t * 91.0).sin() * 0.05 * far * wf;
            let moved = b.moved(one, [1.0, 0.0, 0.0, 1.0, -jump as f32, 0.0], false);
            if far * wf * 0.03 > 0.3 { b.apart(&moved, (far * wf * 0.03) as f32) } else { moved }
        }
        TransitionKind::Circle => b.circle(from, &to, (smooth * wf.hypot(hf) * 0.5 + 1.0) as f32),
        TransitionKind::Zoom => {
            let a = b.moved(&from, grown(1.0 + 0.55 * smooth * smooth, 0.0), false);
            let c = b.moved(&to, grown(1.45 - 0.45 * (1.0 - (1.0 - smooth) * (1.0 - smooth)), 0.0), false);
            b.over(a, &c, smooth as f32)
        }
        TransitionKind::Whip => {
            // A fast pan, smeared sideways the most half way.
            let l = slide(b, -wf, 0.0);
            let radius = far * far * wf * 0.075;
            if radius > 1.0 { b.smeared(l, (radius * 0.8) as usize) } else { l }
        }
    }
}
