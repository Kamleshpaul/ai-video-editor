//! Pure frame compositor: `(project, frame, out_size, source_provider) -> CIImage`.
//! Shared by `PreviewPlayer`, `export`, and `render_frame`/`render_png`.
use crate::render::ci_util::{
    PHOTOS, StillImageCache, apply_filter, apply_rounded_rect_mask, ci_color, ci_filter_image, ci_vector2,
    ci_vector4, ns_f64, offline_placeholder, solid_color_image, transparent_image, tx_rotation,
    tx_scale, tx_translation,
};
use crate::common::{behind_people, find_active_transition};
use crate::look;
use crate::render::text::{TextRasterCache, ensure_fonts_registered};
use objc2::Message;
use objc2::rc::Retained;
use objc2_core_foundation::{CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_image::CIImage;
use objc2_foundation::NSNumber;
use genshorts_core::{
    AssetKind, CaptionCue, Clip, ClipContent, ColorAdjust, Fit, Frame, Project, Rgba,
    TrackKind, TransitionKind,
};

/// Draws one complete composited frame for `project` at `frame` into `out_size = (w, h)`.
/// `video_source` returns the upright decoded frame for a given `(clip_id, asset_id)` if available.
pub(crate) fn draw_frame(
    project: &Project,
    frame: Frame,
    out_w: u32,
    out_h: u32,
    video_source: &dyn Fn(&str, &str) -> Option<Retained<CIImage>>,
    text_cache: &mut TextRasterCache,
    image_cache: &mut StillImageCache,
) -> Retained<CIImage> {
    let has_transcripts = project.captions.enabled
        && project.assets.iter().any(|a| a.transcript.is_some());
    let cues = if has_transcripts {
        genshorts_core::caption_cues(project)
    } else {
        Vec::new()
    };
    draw_frame_with_cues(project, frame, out_w, out_h, &cues, video_source, text_cache, image_cache)
}

/// Same as [`draw_frame`], with caller-provided caption cues (useful in tests and caching).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_frame_with_cues(
    project: &Project,
    frame: Frame,
    out_w: u32,
    out_h: u32,
    cues: &[CaptionCue],
    video_source: &dyn Fn(&str, &str) -> Option<Retained<CIImage>>,
    text_cache: &mut TextRasterCache,
    image_cache: &mut StillImageCache,
) -> Retained<CIImage> {
    ensure_fonts_registered(&project.style.font_files);

    let wf = out_w.max(2) as f64;
    let hf = out_h.max(2) as f64;
    let canvas_rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));
    let fps = project.canvas.fps.max(1) as f64;

    let mut acc = solid_color_image(project.canvas.background, wf, hf);
    let behind = behind_people(project, frame);
    let is_behind = |at: usize, clip: &Clip| clip.behind && behind.as_ref().is_some_and(|(main, _)| *main != at);

    for (at, track) in project.tracks.iter().enumerate() {
        if track.hidden {
            continue;
        }
        match track.kind {
            TrackKind::Audio => {}
            TrackKind::Video => {
                if let Some(tr) = find_active_transition(&track.clips, frame)
                    .filter(|tr| {
                        !tr.outgoing_idx.is_some_and(|o| is_behind(at, &track.clips[o]))
                            && !is_behind(at, &track.clips[tr.incoming_idx])
                    })
                {
                    let to_clip = &track.clips[tr.incoming_idx];
                    let from_img = match tr.outgoing_idx {
                        Some(o) => render_media_clip(
                            project,
                            &track.clips[o],
                            frame,
                            wf,
                            hf,
                            video_source,
                            image_cache,
                        ),
                        None => Some(transparent_image(wf, hf)),
                    };
                    let to_img = render_media_clip(
                        project,
                        to_clip,
                        frame,
                        wf,
                        hf,
                        video_source,
                        image_cache,
                    );
                    let blended = match (from_img, to_img) {
                        (Some(a), Some(b)) => apply_transition(tr.kind, tr.progress, &a, &b, wf, hf),
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => transparent_image(wf, hf),
                    };
                    acc = composite_over(&blended, &acc, canvas_rect);
                } else if let Some(clip) = track.clips.iter().find(|c| c.contains(frame))
                    && !is_behind(at, clip)
                    && let Some(layer) = render_media_clip(
                        project,
                        clip,
                        frame,
                        wf,
                        hf,
                        video_source,
                        image_cache,
                    )
                {
                    acc = composite_over(&layer, &acc, canvas_rect);
                }
                if let Some((_, clips)) = behind.as_ref().filter(|(main, _)| *main == at) {
                    let mut under = acc.clone();
                    for clip in clips {
                        let layer = render_text(clip, frame, wf, hf, fps, text_cache)
                            .or_else(|| render_media_clip(project, clip, frame, wf, hf, video_source, image_cache));
                        if let Some(layer) = layer {
                            under = composite_over(&layer, &under, canvas_rect);
                        }
                    }
                    acc = people_over(&acc, under, canvas_rect);
                }
            }
            TrackKind::Text => {
                for clip in &track.clips {
                    if !clip.contains(frame) {
                        continue;
                    }
                    if !is_behind(at, clip)
                        && let Some(words) = render_text(clip, frame, wf, hf, fps, text_cache)
                    {
                        acc = composite_over(&words, &acc, canvas_rect);
                    }
                }
            }
        }
    }

    if project.captions.enabled && !cues.is_empty() {
        for cue in cues {
            if frame >= cue.start && frame < cue.end
                && let Some(cap_img) = text_cache.render_caption_cue(
                    cue,
                    &project.style.caption,
                    wf,
                    hf,
                    frame,
                    fps,
                )
            {
                acc = composite_over(&cap_img, &acc, canvas_rect);
            }
        }
    }

    unsafe { acc.imageByCroppingToRect(canvas_rect) }
}

fn render_text(
    clip: &Clip,
    frame: Frame,
    wf: f64,
    hf: f64,
    fps: f64,
    text_cache: &mut TextRasterCache,
) -> Option<Retained<CIImage>> {
    let ClipContent::Text { text, style } = &clip.content else { return None };
    let words = text_cache.render_text_clip(
        text,
        style,
        wf,
        hf,
        frame - clip.start,
        clip.duration,
        clip.fade_in,
        clip.fade_out,
        fps,
        f64::from(clip.transform.rotation),
    )?;
    let opacity = clip.transform.opacity.clamp(0.0, 1.0) as f64;
    Some(if opacity < 0.999 { multiply_alpha(&words, opacity) } else { words })
}

/// The people in `picture`, cut out and laid over `under`. Just `under` when that can't be done.
fn people_over(picture: &CIImage, under: Retained<CIImage>, rect: CGRect) -> Retained<CIImage> {
    // Finding people takes as long at any size; it is quicker to hand over a small picture.
    let small = (1024.0 / rect.size.width.max(rect.size.height)).min(1.0);
    // SAFETY: Valid CIImage and a finite scale.
    let seen = unsafe { picture.imageByApplyingTransform(tx_scale(small, small)) };
    let balanced = NSNumber::new_i32(1);
    let Some(mask) = apply_filter(&seen, "CIPersonSegmentation", &[("inputQualityLevel", &balanced)]) else {
        return under;
    };
    let mask = normalize_origin(&mask);
    // SAFETY: Valid CIImage.
    let size = unsafe { mask.extent() }.size;
    if !(size.width >= 1.0 && size.height >= 1.0 && size.width.is_finite() && size.height.is_finite()) {
        return under;
    }
    // SAFETY: Valid CIImage and finite scales.
    let mask = unsafe {
        mask.imageByClampingToExtent()
            .imageByApplyingTransform(tx_scale(rect.size.width / size.width, rect.size.height / size.height))
            .imageByCroppingToRect(rect)
    };
    // Where it is nearly sure, be sure: otherwise bright words shine through dark hair.
    let firm = ci_vector4(1.0 / 0.6, 0.0, 0.0, 0.0);
    let less = ci_vector4(-0.1 / 0.6, 0.0, 0.0, 0.0);
    let mask = apply_filter(&mask, "CIColorMatrix", &[("inputRVector", &firm), ("inputBiasVector", &less)])
        .and_then(|m| apply_filter(&m, "CIColorClamp", &[]))
        .unwrap_or(mask);
    apply_filter(picture, "CIBlendWithRedMask", &[("inputBackgroundImage", &under), ("inputMaskImage", &mask)]).unwrap_or(under)
}

fn composite_over(fg: &CIImage, bg: &CIImage, rect: CGRect) -> Retained<CIImage> {
    // SAFETY: Valid CIImages.
    unsafe {
        let over = fg.imageByCompositingOverImage(bg);
        over.imageByCroppingToRect(rect)
    }
}

fn render_media_clip(
    project: &Project,
    clip: &Clip,
    frame: Frame,
    wf: f64,
    hf: f64,
    video_source: &dyn Fn(&str, &str) -> Option<Retained<CIImage>>,
    image_cache: &mut StillImageCache,
) -> Option<Retained<CIImage>> {
    let ClipContent::Media { asset: asset_id, fit, .. } = &clip.content else {
        return None;
    };
    let asset = project.asset(asset_id)?;
    if asset.kind == AssetKind::Audio {
        return None;
    }

    let raw_opt = match asset.kind {
        AssetKind::Video => video_source(&clip.id, asset_id),
        AssetKind::Image if crate::drawn::is_drawn(&asset.path) => {
            crate::drawn::picture(project, clip, frame, (wf, hf)).map(|p| image_cache.drawn(&p))
        }
        AssetKind::Image => PHOTOS.get(&asset.path, crate::photos::side(project, asset, clip, *fit, (wf, hf))).map(|p| p.0),
        AssetKind::Audio => None,
    };

    let raw = raw_opt.unwrap_or_else(|| {
        let label = if !asset.name.is_empty() {
            asset.name.as_str()
        } else {
            asset.path.file_name().and_then(|s| s.to_str()).unwrap_or("missing")
        };
        offline_placeholder(wf, hf, label)
    });

    // Normalize origin to (0, 0).
    let raw = normalize_origin(&raw);
    let ext = unsafe { raw.extent() };
    if ext.size.width < 1.0 || ext.size.height < 1.0 {
        return None;
    }

    // 1. Fit to canvas (also compute content rect for rounded corners).
    let t = project.transform_at(clip, frame);
    let (fitted, content_rect) = apply_fit(&raw, *fit, wf, hf, &t);

    // 2. Color adjustment (clip color + project style grade).
    let grade = clip.color.plus(project.style.grade);
    let graded = if !grade.is_neutral() {
        apply_color_adjust(&fitted, grade, frame, wf, hf)
    } else {
        fitted
    };

    // 3. Corner radius (fraction of shorter side) applied on the visible media bounds.
    let masked = if t.corner_radius > 0.001 {
        let radius = t.corner_radius as f64 * wf.min(hf);
        apply_rounded_rect_mask(&graded, content_rect, radius)
    } else {
        graded
    };

    // 4. Motion (eased camera move across the clip) + Transform.
    let fps = project.canvas.fps.max(1) as f64;
    let pose = look::motion(clip.motion, frame - clip.start, clip.duration, fps, wf, hf);
    let feel = look::feel(&clip.effects, frame - clip.start, fps, wf, hf);
    let total_scale = (t.scale as f64).max(0.01) * pose.scale * feel.pose.scale;
    // Clockwise degrees in top-down UI -> negative angle in Core Image y-up.
    let rot_rad = -(t.rotation as f64 + pose.turn + feel.pose.turn).to_radians();
    let dx = t.x as f64 * wf + pose.dx + feel.pose.dx;
    let dy = -(t.y as f64 * hf + pose.dy + feel.pose.dy);

    let moved = if (total_scale - 1.0).abs() > 0.0005
        || rot_rad.abs() > 0.0005
        || dx.abs() > 0.05
        || dy.abs() > 0.05
    {
        let cx = wf * 0.5;
        let cy = hf * 0.5;
        let to_origin = tx_translation(-cx, -cy);
        let sc = tx_scale(total_scale, total_scale);
        let rt = tx_rotation(rot_rad);
        let back = tx_translation(cx + dx, cy + dy);
        let mat = concat(concat(concat(to_origin, sc), rt), back);
        unsafe { masked.imageByApplyingTransform(mat) }
    } else {
        masked
    };

    let moved = apply_feel(moved, &feel, wf, hf);

    // 5. Opacity + clip fade_in / fade_out.
    let mut opacity = t.opacity.clamp(0.0, 1.0) as f64 * pose.alpha;
    let age = (frame - clip.start).max(0);
    if clip.fade_in > 0 && age < clip.fade_in {
        opacity *= (age as f64 / clip.fade_in as f64).clamp(0.0, 1.0);
    }
    if clip.fade_out > 0 {
        let rem = (clip.end() - 1 - frame).max(0);
        if rem < clip.fade_out {
            opacity *= (rem as f64 / clip.fade_out as f64).clamp(0.0, 1.0);
        }
    }

    let out = if opacity < 0.999 {
        multiply_alpha(&moved, opacity)
    } else {
        moved
    };

    let canvas_rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));
    Some(unsafe { out.imageByCroppingToRect(canvas_rect) })
}

fn normalize_origin(img: &CIImage) -> Retained<CIImage> {
    let ext = unsafe { img.extent() };
    if ext.origin.x.abs() > 0.01 || ext.origin.y.abs() > 0.01 {
        let tx = tx_translation(-ext.origin.x, -ext.origin.y);
        unsafe { img.imageByApplyingTransform(tx) }
    } else {
        img.retain()
    }
}

/// The media in the window `t` gives it, in the middle of the canvas, and where it can be seen.
fn apply_fit(img: &CIImage, fit: Fit, wf: f64, hf: f64, t: &genshorts_core::Transform) -> (Retained<CIImage>, CGRect) {
    let ext = unsafe { img.extent() };
    let sw = ext.size.width.max(1.0);
    let sh = ext.size.height.max(1.0);
    let canvas_rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));

    let (ww, wh) = look::window(t, wf, hf);
    let window = CGRect::new(CGPoint::new((wf - ww) * 0.5, (hf - wh) * 0.5), CGSize::new(ww, wh));
    let scale_fill = (ww / sw).max(wh / sh);
    let scale_fit = (ww / sw).min(wh / sh);

    let place_centered = |src: &CIImage, s: f64| -> (Retained<CIImage>, CGRect) {
        let dw = sw * s;
        let dh = sh * s;
        // Core Image counts upwards.
        let ox = window.origin.x + (ww - dw) * f64::from(t.focus_x);
        let oy = window.origin.y + (wh - dh) * (1.0 - f64::from(t.focus_y));
        let mat = concat(tx_scale(s, s), tx_translation(ox, oy));
        let placed = unsafe { src.imageByApplyingTransform(mat) };
        (placed, CGRect::new(CGPoint::new(ox, oy), CGSize::new(dw, dh)))
    };

    match fit {
        Fit::Fill => {
            let (placed, _) = place_centered(img, scale_fill);
            (unsafe { placed.imageByCroppingToRect(window) }, window)
        }
        Fit::Fit => {
            let (placed, fg_rect) = place_centered(img, scale_fit);
            (unsafe { placed.imageByCroppingToRect(window) }, fg_rect)
        }
        Fit::BlurFit => {
            let (fg, fg_rect) = place_centered(img, scale_fit);
            // If foreground already fills the window, skip expensive blur.
            if (fg_rect.size.width - ww).abs() < 2.0 && (fg_rect.size.height - wh).abs() < 2.0 {
                return (unsafe { fg.imageByCroppingToRect(window) }, window);
            }
            let s = (wf / sw).max(hf / sh) * 1.06;
            let mat = concat(tx_scale(s, s), tx_translation((wf - sw * s) * 0.5, (hf - sh * s) * 0.5));
            let bg_scaled = unsafe { img.imageByApplyingTransform(mat) };
            let bg_clamped = unsafe { bg_scaled.imageByClampingToExtent() };
            let blur_r = (wf.min(hf) / 1080.0 * 44.0).clamp(8.0, 80.0);
            let r_num = ns_f64(blur_r);
            let blurred = apply_filter(&bg_clamped, "CIGaussianBlur", &[("inputRadius", &r_num)])
                .unwrap_or(bg_clamped);
            let blurred = unsafe { blurred.imageByCroppingToRect(canvas_rect) };
            // Slightly dim blurred background so the crisp foreground pops cleanly.
            let ev = ns_f64(-0.35);
            let dimmed = apply_filter(&blurred, "CIExposureAdjust", &[("inputEV", &ev)])
                .unwrap_or(blurred);
            let dimmed = unsafe { dimmed.imageByCroppingToRect(canvas_rect) };
            let comp = composite_over(&fg, &dimmed, window);
            (comp, window)
        }
    }
}

fn apply_color_adjust(
    img: &CIImage,
    g: ColorAdjust,
    frame: Frame,
    wf: f64,
    hf: f64,
) -> Retained<CIImage> {
    let canvas_rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));
    let mut cur = img.retain();

    if g.exposure.abs() > 0.001 {
        let ev = ns_f64(g.exposure as f64 * 2.0);
        if let Some(o) = apply_filter(&cur, "CIExposureAdjust", &[("inputEV", &ev)]) {
            cur = o;
        }
    }

    if g.contrast.abs() > 0.001 || g.saturation.abs() > 0.001 {
        let sat = ns_f64((1.0 + g.saturation as f64).max(0.0));
        let con = ns_f64((1.0 + g.contrast as f64 * 0.6).max(0.05));
        let bri = ns_f64(0.0);
        if let Some(o) = apply_filter(
            &cur,
            "CIColorControls",
            &[
                ("inputSaturation", &sat),
                ("inputContrast", &con),
                ("inputBrightness", &bri),
            ],
        ) {
            cur = o;
        }
    }

    if g.temperature.abs() > 0.001 || g.tint.abs() > 0.001 {
        let neutral = ci_vector2(6500.0, 0.0);
        // CITemperatureAndTint adjusts toward inputNeutral from inputTargetNeutral; lowering
        // inputTargetNeutral warms the image, raising cools it. Invert so positive = warmer.
        let target = ci_vector2(
            (6500.0 - g.temperature as f64 * 2200.0).clamp(2000.0, 12000.0),
            (g.tint as f64 * 60.0).clamp(-150.0, 150.0),
        );
        if let Some(o) = apply_filter(
            &cur,
            "CITemperatureAndTint",
            &[("inputNeutral", &neutral), ("inputTargetNeutral", &target)],
        ) {
            cur = o;
        }
    }

    if g.shadows.abs() > 0.001 || g.highlights.abs() > 0.001 {
        let sh = ns_f64((g.shadows as f64 * 0.75).clamp(-1.0, 1.0));
        let hi = ns_f64((1.0 + g.highlights.min(0.0) as f64 * 0.85).clamp(0.0, 1.0));
        if let Some(o) = apply_filter(
            &cur,
            "CIHighlightShadowAdjust",
            &[("inputShadowAmount", &sh), ("inputHighlightAmount", &hi)],
        ) {
            cur = o;
        }
        // Positive highlights gently lifts upper tonal curve.
        if g.highlights > 0.001 {
            let boost = (g.highlights as f64 * 0.14).clamp(0.0, 0.18);
            let p0 = ci_vector2(0.0, 0.0);
            let p1 = ci_vector2(0.25, 0.25);
            let p2 = ci_vector2(0.5, 0.5);
            let p3 = ci_vector2(0.75, (0.75 + boost).min(0.96));
            let p4 = ci_vector2(1.0, 1.0);
            if let Some(o) = apply_filter(
                &cur,
                "CIToneCurve",
                &[
                    ("inputPoint0", &p0),
                    ("inputPoint1", &p1),
                    ("inputPoint2", &p2),
                    ("inputPoint3", &p3),
                    ("inputPoint4", &p4),
                ],
            ) {
                cur = o;
            }
        }
    }

    if g.vignette > 0.001 {
        let intensity = ns_f64((g.vignette as f64 * 1.5).clamp(0.0, 2.0));
        let radius = ns_f64(1.35);
        if let Some(o) = apply_filter(
            &cur,
            "CIVignette",
            &[("inputIntensity", &intensity), ("inputRadius", &radius)],
        ) {
            cur = o;
        }
    }

    if g.grain > 0.001
        && let Some(noise) = ci_filter_image("CIRandomGenerator", &[])
    {
        // Shift noise texture deterministically per frame so grain animates naturally.
        let ox = ((frame * 73) % 512) as f64;
        let oy = ((frame * 139) % 512) as f64;
        let shifted = unsafe {
            noise
                .imageByApplyingTransform(tx_translation(ox, oy))
                .imageByCroppingToRect(canvas_rect)
        };
        let sat = ns_f64(0.0);
        let mono = apply_filter(&shifted, "CIColorControls", &[("inputSaturation", &sat)])
            .unwrap_or(shifted);
        let alpha = (g.grain as f64 * 0.14).clamp(0.0, 0.25);
        let grain_layer = multiply_alpha(&mono, alpha);
        if let Some(o) = apply_filter(
            &grain_layer,
            "CISoftLightBlendMode",
            &[("inputBackgroundImage", &cur)],
        ) {
            cur = o;
        }
    }

    unsafe { cur.imageByCroppingToRect(canvas_rect) }
}

fn blurred(img: &CIImage, radius: f64, rect: CGRect) -> Retained<CIImage> {
    if radius < 0.3 {
        return img.retain();
    }
    // SAFETY: Plain Core Image graph building on a live image.
    let wide = unsafe { img.imageByClampingToExtent() };
    apply_filter(&wide, "CIGaussianBlur", &[("inputRadius", &ns_f64(radius))])
        // SAFETY: As above.
        .map(|o| unsafe { o.imageByCroppingToRect(rect) })
        .unwrap_or_else(|| img.retain())
}

/// Red moved one way and blue the other.
fn colours_apart(img: &CIImage, by: f64, rect: CGRect) -> Retained<CIImage> {
    let off = ci_vector4(0.0, 0.0, 0.0, 0.0);
    let only = |r: f64, g: f64, b: f64, dx: f64| {
        let (r, g, b) = (ci_vector4(r, 0.0, 0.0, 0.0), ci_vector4(0.0, g, 0.0, 0.0), ci_vector4(0.0, 0.0, b, 0.0));
        let part = apply_filter(img, "CIColorMatrix", &[("inputRVector", &r), ("inputGVector", &g), ("inputBVector", &b), ("inputBiasVector", &off)])
            .unwrap_or_else(|| img.retain());
        // SAFETY: Plain Core Image graph building on a live image.
        unsafe { part.imageByApplyingTransform(tx_translation(dx, 0.0)) }
    };
    let (red, green, blue) = (only(1.0, 0.0, 0.0, -by), only(0.0, 1.0, 0.0, 0.0), only(0.0, 0.0, 1.0, by));
    let add = |a: &CIImage, b: &CIImage| {
        apply_filter(a, "CIMaximumCompositing", &[("inputBackgroundImage", b)]).unwrap_or_else(|| b.retain())
    };
    let all = add(&red, &add(&green, &blue));
    // SAFETY: As above.
    unsafe { all.imageByCroppingToRect(rect) }
}

fn apply_feel(img: Retained<CIImage>, feel: &look::Feel, wf: f64, hf: f64) -> Retained<CIImage> {
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));
    // SAFETY: Reads a live image's extent.
    let ext = unsafe { img.extent() };
    let covers = ext.origin.x <= 0.5 && ext.origin.y <= 0.5 && ext.origin.x + ext.size.width >= wf - 0.5 && ext.origin.y + ext.size.height >= hf - 0.5;
    // Blurs repeat the outermost pixels, which around a small overlay must be clear ones.
    let mut cur = if covers { img } else { composite_over(&img, &transparent_image(wf, hf), rect) };
    if feel.mirror {
        let half = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf * 0.5, hf));
        // SAFETY: Plain Core Image graph building on live images.
        cur = unsafe {
            let left = cur.imageByCroppingToRect(half);
            let right = left.imageByApplyingTransform(concat(tx_scale(-1.0, 1.0), tx_translation(wf, 0.0)));
            composite_over(&left, &right, rect)
        };
    }
    if feel.block > 1.0 {
        let centre = ci_vector2(0.0, 0.0);
        // SAFETY: As above.
        let wide = unsafe { cur.imageByClampingToExtent() };
        if let Some(o) = apply_filter(&wide, "CIPixellate", &[("inputScale", &ns_f64(feel.block)), ("inputCenter", &centre)]) {
            // SAFETY: As above.
            cur = unsafe { o.imageByCroppingToRect(rect) };
        }
    }
    cur = blurred(&cur, feel.blur, rect);
    if feel.split > 0.3 {
        cur = colours_apart(&cur, feel.split, rect);
    }
    if feel.exposure.abs() > 0.005
        && let Some(o) = apply_filter(&cur, "CIExposureAdjust", &[("inputEV", &ns_f64(feel.exposure))])
    {
        cur = o;
    }
    if feel.glow > 0.0 {
        let soft = blurred(&cur, wf.min(hf) * 0.022, rect);
        let soft = multiply_alpha(&soft, 0.65 * feel.glow);
        if let Some(o) = apply_filter(&soft, "CIScreenBlendMode", &[("inputBackgroundImage", &cur)]) {
            cur = o;
        }
    }
    if let Some((strength, x, y)) = feel.leak {
        let warm = |a: f64| ci_color(Rgba { r: 1.0, g: 0.48, b: 0.16, a: a as f32 });
        let light = ci_filter_image(
            "CIRadialGradient",
            &[
                ("inputCenter", &ci_vector2(x * wf, (1.0 - y) * hf)),
                ("inputRadius0", &ns_f64(0.0)),
                ("inputRadius1", &ns_f64(wf.max(hf) * 0.6)),
                ("inputColor0", &warm(0.75 * strength)),
                ("inputColor1", &warm(0.0)),
            ],
        );
        if let Some(light) = light {
            // Only where there is a picture: an overlay's surroundings stay clear.
            let lit = apply_filter(&light, "CIScreenBlendMode", &[("inputBackgroundImage", &cur)])
                .and_then(|l| apply_filter(&l, "CISourceAtopCompositing", &[("inputBackgroundImage", &cur)]));
            if let Some(o) = lit {
                cur = o;
            }
        }
    }
    // SAFETY: As above.
    unsafe { cur.imageByCroppingToRect(rect) }
}

fn apply_transition(
    kind: TransitionKind,
    raw_t: f64,
    from: &CIImage,
    to: &CIImage,
    wf: f64,
    hf: f64,
) -> Retained<CIImage> {
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf));
    let t = raw_t.clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);

    match kind {
        TransitionKind::Crossfade => {
            let fg = multiply_alpha(to, smooth);
            composite_over(&fg, from, rect)
        }
        TransitionKind::DipToBlack => {
            let black = solid_color_image(Rgba::BLACK, wf, hf);
            if t < 0.5 {
                let a = 1.0 - (t * 2.0);
                let fg = multiply_alpha(from, a * a);
                composite_over(&fg, &black, rect)
            } else {
                let a = (t - 0.5) * 2.0;
                let eased = 1.0 - (1.0 - a) * (1.0 - a);
                let fg = multiply_alpha(to, eased);
                composite_over(&fg, &black, rect)
            }
        }
        TransitionKind::Flash => {
            let white = solid_color_image(Rgba::WHITE, wf, hf);
            if t < 0.5 {
                let u = t * 2.0;
                let flash_a = u * u;
                let ov = multiply_alpha(&white, flash_a);
                composite_over(&ov, from, rect)
            } else {
                let u = 1.0 - (t - 0.5) * 2.0;
                let flash_a = u * u;
                let ov = multiply_alpha(&white, flash_a);
                composite_over(&ov, to, rect)
            }
        }
        TransitionKind::SlideLeft => {
            let shift = smooth * wf;
            let a = unsafe { from.imageByApplyingTransform(tx_translation(-shift, 0.0)) };
            let b = unsafe { to.imageByApplyingTransform(tx_translation(wf - shift, 0.0)) };
            let black = solid_color_image(Rgba::BLACK, wf, hf);
            composite_over(&b, &composite_over(&a, &black, rect), rect)
        }
        TransitionKind::SlideUp => {
            // In Core Image y-up: moving up means +y. Incoming starts below (-hf) and moves to 0.
            let shift = smooth * hf;
            let a = unsafe { from.imageByApplyingTransform(tx_translation(0.0, shift)) };
            let b = unsafe { to.imageByApplyingTransform(tx_translation(0.0, -hf + shift)) };
            let black = solid_color_image(Rgba::BLACK, wf, hf);
            composite_over(&b, &composite_over(&a, &black, rect), rect)
        }
        TransitionKind::SlideRight | TransitionKind::SlideDown => {
            let (dx, dy) = if kind == TransitionKind::SlideRight { (wf, 0.0) } else { (0.0, -hf) };
            // SAFETY: Plain Core Image graph building on live images.
            let (a, b) = unsafe {
                (
                    from.imageByApplyingTransform(tx_translation(dx * smooth, dy * smooth)),
                    to.imageByApplyingTransform(tx_translation(dx * (smooth - 1.0), dy * (smooth - 1.0))),
                )
            };
            composite_over(&b, &a, rect)
        }
        TransitionKind::Spin => {
            // Each half turns away from, or into, upright, and grows so no corner shows.
            let away = 1.0 - (t * 2.0 - 1.0).abs();
            let turn = if t < 0.5 { -away } else { away } * 0.9;
            let s = 1.0 + 1.2 * away;
            let img = if t < 0.5 { from } else { to };
            let mat = concat(concat(concat(tx_translation(-wf * 0.5, -hf * 0.5), tx_scale(s, s)), tx_rotation(turn)), tx_translation(wf * 0.5, hf * 0.5));
            // SAFETY: As above.
            let turned = unsafe { img.imageByClampingToExtent().imageByApplyingTransform(mat).imageByCroppingToRect(rect) };
            blurred(&turned, away * wf.min(hf) * 0.012, rect)
        }
        TransitionKind::Blur => {
            let far = 1.0 - (t * 2.0 - 1.0).abs();
            let radius = far * wf.min(hf) * 0.05;
            composite_over(&multiply_alpha(&blurred(to, radius, rect), smooth), &blurred(from, radius, rect), rect)
        }
        TransitionKind::Glitch => {
            let far = 1.0 - (t * 2.0 - 1.0).abs();
            // It jumps back and forth before it settles.
            let img = if (0.35..0.45).contains(&t) || (0.5..0.6).contains(&t) || t > 0.68 { to } else { from };
            let jump = ((t * 91.0).sin() * 0.05 * far) * wf;
            // SAFETY: As above.
            let moved = unsafe { img.imageByClampingToExtent().imageByApplyingTransform(tx_translation(jump, 0.0)).imageByCroppingToRect(rect) };
            colours_apart(&moved, far * wf * 0.03, rect)
        }
        TransitionKind::Circle => {
            let radius = smooth * (wf * wf + hf * hf).sqrt() * 0.5 + 1.0;
            let mask = ci_filter_image(
                "CIRadialGradient",
                &[
                    ("inputCenter", &ci_vector2(wf * 0.5, hf * 0.5)),
                    ("inputRadius0", &ns_f64(radius)),
                    ("inputRadius1", &ns_f64(radius + 2.0)),
                    ("inputColor0", &ci_color(Rgba::WHITE)),
                    ("inputColor1", &ci_color(Rgba { a: 0.0, ..Rgba::WHITE })),
                ],
            );
            mask.and_then(|m| apply_filter(to, "CIBlendWithAlphaMask", &[("inputBackgroundImage", from), ("inputMaskImage", &m)]))
                .unwrap_or_else(|| if t < 0.5 { from.retain() } else { to.retain() })
        }
        TransitionKind::Zoom => {
            let cx = wf * 0.5;
            let cy = hf * 0.5;
            let scale_centered = |img: &CIImage, s: f64| -> Retained<CIImage> {
                let mat = concat(
                    concat(tx_translation(-cx, -cy), tx_scale(s, s)),
                    tx_translation(cx, cy),
                );
                unsafe {
                    img.imageByClampingToExtent()
                        .imageByApplyingTransform(mat)
                        .imageByCroppingToRect(rect)
                }
            };
            let s_from = 1.0 + 0.55 * smooth * smooth;
            let s_to = 1.45 - 0.45 * (1.0 - (1.0 - smooth) * (1.0 - smooth));
            let a = scale_centered(from, s_from);
            let b = scale_centered(to, s_to);
            let fg = multiply_alpha(&b, smooth);
            composite_over(&fg, &a, rect)
        }
        TransitionKind::Whip => {
            // Fast horizontal whip-pan with directional motion blur peaking at midpoint.
            let shift = smooth * wf;
            let a = unsafe { from.imageByApplyingTransform(tx_translation(-shift, 0.0)) };
            let b = unsafe { to.imageByApplyingTransform(tx_translation(wf - shift, 0.0)) };
            let black = solid_color_image(Rgba::BLACK, wf, hf);
            let combined = composite_over(&b, &composite_over(&a, &black, rect), rect);
            let blur_strength = (1.0 - (t * 2.0 - 1.0).abs()).powi(2);
            let radius = blur_strength * wf * 0.075;
            if radius > 1.0 {
                let r_num = ns_f64(radius);
                let ang = ns_f64(0.0);
                let clamped = unsafe { combined.imageByClampingToExtent() };
                apply_filter(
                    &clamped,
                    "CIMotionBlur",
                    &[("inputRadius", &r_num), ("inputAngle", &ang)],
                )
                .map(|o| unsafe { o.imageByCroppingToRect(rect) })
                .unwrap_or_else(|| combined.retain())
            } else {
                combined
            }
        }
    }
}

fn multiply_alpha(img: &CIImage, alpha: f64) -> Retained<CIImage> {
    let a = alpha.clamp(0.0, 1.0);
    let vec = ci_vector4(0.0, 0.0, 0.0, a);
    apply_filter(img, "CIColorMatrix", &[("inputAVector", &vec)]).unwrap_or_else(|| img.retain())
}

fn concat(a: CGAffineTransform, b: CGAffineTransform) -> CGAffineTransform {
    CGAffineTransform {
        a: a.a * b.a + a.b * b.c,
        b: a.a * b.b + a.b * b.d,
        c: a.c * b.a + a.d * b.c,
        d: a.c * b.b + a.d * b.d,
        tx: a.tx * b.a + a.ty * b.c + b.tx,
        ty: a.tx * b.b + a.ty * b.d + b.ty,
    }
}
