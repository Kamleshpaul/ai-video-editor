//! Center pane: canvas-shaped preview via `NativeSurface` (plus composite image fallback for
//! headless scenes), interactive selection/reposition/scale overlay with centre snap lines,
//! optional safe-area guides, and transport controls underneath.

use crate::state::{AppState, PreviewDrag, format_tc};
use crate::theme::{AiVideoTokens, icons, mono_medium, mono_style};
use rune::{Color, Drag, El, Phase, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};
use ai_video_core::{ClipContent, EditCommand, Rgba};

pub fn view(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let proj = s.history.project();
    let ratio = (proj.canvas.width.max(1) as f32) / (proj.canvas.height.max(1) as f32);

    // Build the canvas surface content.
    let mut canvas_inner = el()
        .key("preview-frame")
        .w_full()
        .h_full()
        .fill(Color::BLACK)
        .clip_rounded(6.0);

    if let Some(composite) = &s.preview_composite {
        // Headless AppSpec scenes draw a rich pre-composited frame + live styled text overlays
        // so visual snapshots show exact typography, caption highlight, and selection gizmos.
        canvas_inner = canvas_inner
            .child(
                el().absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .pixels_fit(composite, SurfaceFit::Fill),
            )
            .child(scene_overlays(s));
    } else {
        canvas_inner = canvas_inner.child(
            el().key("preview-native-surface")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .native_surface(&s.preview_surface, SurfaceFit::Fit),
        );
    }

    // Optional social safe-area guides (9:16 top/bottom/right platform chrome zones).
    if s.safe_areas {
        canvas_inner = canvas_inner.child(safe_area_overlay(t));
    }

    // Centre snap guide lines during preview drag.
    if let Some(drag) = &s.preview_drag {
        if drag.snap_x {
            canvas_inner = canvas_inner.child(
                el().key("snap-guide-x")
                    .absolute_frac(0.5, 0.0)
                    .w(1.0)
                    .h_full()
                    .fill(t.snap_line),
            );
        }
        if drag.snap_y {
            canvas_inner = canvas_inner.child(
                el().key("snap-guide-y")
                    .absolute_frac(0.0, 0.5)
                    .w_full()
                    .h(1.0)
                    .fill(t.snap_line),
            );
        }
    }

    // Selection gizmo for currently selected clip in preview.
    if let Some(sel_clip) = s.selected_clip() {
        canvas_inner = canvas_inner.child(selection_gizmo(s, sel_clip.id.clone(), t));
    }

    // Click empty preview area to select top clip under playhead or deselect.
    let stage = col()
        .key("preview-stage")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .center()
        .fill(t.surface_stage)
        .child(
            el().key("preview-canvas-fit")
                .aspect_fit(ratio)
                .w_full()
                .h_full()
                .radius(6.0)
                .border(1.0, t.border_strong)
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 12.0,
                    blur: 32.0,
                    spread: 0.0,
                    color: Color::srgba(0x00000048),
                    inset: false,
                })
                .child(canvas_inner),
        );

    let transport = transport_bar(s, k, t);

    let mut pane = col()
        .key("preview-pane")
        .grow(1.0)
        .min_w(260.0)
        .h_full()
        .min_h(0.0)
        .fill(t.surface_stage)
        .child(stage)
        .child(super::h_rule("transport-rule", t));
    if let Some(draft) = super::comments::draft_bar(s, k, t) {
        pane = pane.child(draft).child(super::h_rule("comment-rule", t));
    }
    pane.child(transport)
}

fn scene_overlays(s: &AppState) -> El {
    let p = s.history.project();
    let f = s.playhead;
    let mut layer = el().absolute(0.0, 0.0).w_full().h_full();

    // Draw active title clips at current playhead.
    for track in &p.tracks {
        if track.hidden {
            continue;
        }
        for clip in &track.clips {
            if !clip.contains(f) {
                continue;
            }
            if let ClipContent::Text { text: txt, style } = &clip.content {
                let display = if style.uppercase {
                    txt.to_uppercase()
                } else {
                    txt.clone()
                };
                let (cx_frac, cy_frac) = if let Some(d) = &s.preview_drag {
                    if d.clip_id.as_deref() == Some(clip.id.as_str()) {
                        (d.live_x, d.live_y)
                    } else {
                        (style.x, style.y)
                    }
                } else {
                    (style.x, style.y)
                };
                let _ = cx_frac;
                let cid = clip.id.clone();
                let sx = style.x;
                let sy = style.y;
                let scale = clip.transform.scale;
                let title_px = (style.size * 0.145).clamp(11.0, 19.0);
                layer = layer.child(
                    el().key(format!("preview-text-{cid}"))
                        .absolute_frac(0.06, cy_frac - 0.06)
                        .right_frac(0.06)
                        .center()
                        .cursor(rune::Cursor::Move)
                        .on_press(move |st: &mut AppState| {
                            st.select_clip(cid.clone(), false);
                        })
                        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                            handle_text_drag(st, *drag, sx, sy, scale, tx);
                        })
                        .child(
                            text(display)
                                .font(TextStyle {
                                    family: rune::Family::intern(&style.font),
                                    ..TextStyle::new(title_px, style.weight as f32).lh(title_px * 1.15)
                                })
                                .color(rgba_to_color(style.color))
                                .align(rune::Align::Center)
                                .w_full()
                                .wrap(),
                        ),
                );
            }
        }
    }

    // Draw sample active caption cue at current playhead when captions are enabled.
    if p.captions.enabled {
        let hi = rgba_to_color(p.style.caption.highlight_color);
        let fg = rgba_to_color(p.style.caption.color);
        let cap_y = p.style.caption.y.clamp(0.15, 0.90);
        let words = ["48", "hours", "in", "Kyoto"];
        let active_idx = ((f / 18) as usize) % words.len();
        let mut word_row = row().gap(5.0).center_y().justify_center();
        for (i, w) in words.iter().enumerate() {
            let txt = if p.style.caption.uppercase {
                (*w).to_uppercase()
            } else {
                (*w).to_string()
            };
            let is_hi = i == active_idx;
            let mut chip = el().px(if is_hi { 4.0 } else { 0.0 }).py(1.0).radius(4.0);
            if is_hi && p.style.caption.highlight == ai_video_core::Highlight::Box {
                chip = chip.fill(hi);
            }
            let c = if is_hi && p.style.caption.highlight == ai_video_core::Highlight::Box {
                Color::BLACK
            } else if is_hi {
                hi
            } else {
                fg
            };
            chip = chip.child(
                text(txt)
                    .font(TextStyle {
                        family: rune::Family::intern(&p.style.caption.font),
                        ..TextStyle::new((p.style.caption.size * 0.18).clamp(10.0, 18.0), p.style.caption.weight as f32)
                    })
                    .color(c),
            );
            word_row = word_row.child(chip);
        }

        let mut cap_box = el()
            .key("preview-caption-cue")
            .absolute_frac(0.06, cap_y - 0.04)
            .right_frac(0.06)
            .center();
        if let Some(bg) = p.style.caption.background {
            cap_box = cap_box.child(
                el().px(10.0)
                    .py(5.0)
                    .radius(7.0)
                    .fill(rgba_to_color(bg))
                    .child(word_row),
            );
        } else {
            cap_box = cap_box.child(word_row);
        }
        layer = layer.child(cap_box);
    }

    layer
}

fn safe_area_overlay(t: AiVideoTokens) -> El {
    el().key("safe-area-guides")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // Outer 90% title-safe rectangle
        .child(
            el().absolute_frac(0.06, 0.09)
                .w(0.0)
                .h(0.0)
                .right_frac(0.14)
                .bottom_frac(0.22)
                .border(1.0, t.safe_guide)
                .border_dash(4.0, 4.0)
                .radius(4.0),
        )
        // Label tag
        .child(
            el().absolute(10.0, 10.0)
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(Color::srgba(0x00000088))
                .child(text("Safe area").font(TextStyle::new(10.0, 500.0)).color(Color::WHITE)),
        )
}

fn selection_gizmo(s: &AppState, clip_id: String, t: AiVideoTokens) -> El {
    let Some((_, clip)) = s.history.project().clip(&clip_id) else {
        return el();
    };
    let tr = clip.transform;
    let cid_move = clip_id.clone();
    let cid_scale = clip_id;
    let sx = tr.x;
    let sy = tr.y;
    let sc = tr.scale;

    el().key("preview-selection-gizmo")
        .absolute_frac(0.08 + tr.x * 0.5, 0.14 + tr.y * 0.5)
        .right_frac(0.08 - tr.x * 0.5)
        .bottom_frac(0.16 - tr.y * 0.5)
        .border(1.5, t.selection_ring)
        .radius(4.0)
        .cursor(rune::Cursor::Move)
        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            handle_clip_transform_drag(st, &cid_move, *drag, sx, sy, sc, false, tx);
        })
        // Bottom-right scale handle
        .child(
            el().key("gizmo-handle-br")
                .right_frac(-0.025)
                .bottom_frac(-0.015)
                .size(10.0, 10.0)
                .radius(2.0)
                .fill(Color::WHITE)
                .border(1.5, t.selection_ring)
                .cursor(rune::Cursor::ResizeNwse)
                .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                    handle_clip_transform_drag(st, &cid_scale, *drag, sx, sy, sc, true, tx);
                }),
        )
}

fn handle_text_drag(
    st: &mut AppState,
    drag: Drag,
    origin_x: f32,
    origin_y: f32,
    origin_scale: f32,
    tx: &mut Tx,
) {
    let Some(cid) = st.selected_clips.first().cloned() else {
        return;
    };
    handle_clip_transform_drag(st, &cid, drag, origin_x, origin_y, origin_scale, false, tx);
}

#[allow(clippy::too_many_arguments)]
fn handle_clip_transform_drag(
    st: &mut AppState,
    clip_id: &str,
    drag: Drag,
    origin_x: f32,
    origin_y: f32,
    origin_scale: f32,
    scaling: bool,
    tx: &mut Tx,
) {
    match drag.phase {
        Phase::Down => {
            st.preview_drag = Some(PreviewDrag {
                clip_id: Some(clip_id.to_string()),
                is_caption: false,
                scaling,
                start_x: origin_x,
                start_y: origin_y,
                start_scale: origin_scale,
                live_x: origin_x,
                live_y: origin_y,
                live_scale: origin_scale,
                snap_x: false,
                snap_y: false,
            });
            tx.instant();
        }
        Phase::Move => {
            if let Some(d) = &mut st.preview_drag {
                if scaling {
                    let delta = (drag.dx + drag.dy) * 0.004;
                    d.live_scale = (d.start_scale + delta).clamp(0.2, 4.0);
                } else {
                    let mut nx = d.start_x + drag.dx / 300.0;
                    let mut ny = d.start_y + drag.dy / 520.0;
                    d.snap_x = nx.abs() < 0.03;
                    d.snap_y = ny.abs() < 0.03;
                    if d.snap_x {
                        nx = 0.0;
                    }
                    if d.snap_y {
                        ny = 0.0;
                    }
                    d.live_x = nx.clamp(-0.6, 0.6);
                    d.live_y = ny.clamp(-0.6, 0.6);
                }
                tx.instant();
            }
        }
        Phase::Up => {
            if let Some(d) = st.preview_drag.take()
                && let Some((_, clip)) = st.history.project().clip(clip_id) {
                    let mut tr = clip.transform;
                    tr.x = d.live_x;
                    tr.y = d.live_y;
                    tr.scale = d.live_scale;
                    let _ = st.apply_edit(
                        "Adjust clip position",
                        &[EditCommand::UpdateClip {
                            clip: clip_id.to_string(),
                            volume: None,
                            fade_in: None,
                            fade_out: None,
                            transform: Some(tr),
                            fit: None,
                            motion: None,
                            color: None,
                            text: None,
                            style: None,
                        }],
                    );
                }
        }
    }
}

fn transport_bar(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let p = s.history.project();
    let fps = p.canvas.fps;
    let total = p.duration();

    let jump_start = IconButton::new(&icons::SKIP_START)
        .label("Jump to start")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.seek(0))
        .build(k)
        .key("transport-start");

    let step_back = IconButton::new(&icons::STEP_BACK)
        .label("Previous frame")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.step_frames(-1))
        .build(k)
        .key("transport-prev");

    let play_btn = el()
        .key("transport-play")
        .role("button")
        .label(if s.playing { "Pause" } else { "Play" })
        .size(30.0, 30.0)
        .radius(15.0)
        .fill(t.text_primary)
        .center()
        .on_press(|st: &mut AppState| st.toggle_play())
        .child(
            icon(
                if s.playing { &icons::PAUSE } else { &icons::PLAY },
                13.0,
            )
            .color(t.surface_chrome),
        );

    let step_fwd = IconButton::new(&icons::STEP_FWD)
        .label("Next frame")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.step_frames(1))
        .build(k)
        .key("transport-next");

    let tc = row()
        .key("transport-timecode")
        .gap(4.0)
        .center_y()
        .child(text(format_tc(s.playhead, fps)).font(mono_medium(11.5)).color(t.text_primary))
        .child(text("/").font(mono_style(10.5)).color(t.text_muted))
        .child(text(format_tc(total, fps)).font(mono_style(11.5)).color(t.text_muted));

    let safe_btn = IconButton::new(&icons::SAFE_AREA)
        .label("Toggle safe-area guides")
        .variant(if s.safe_areas {
            IconButtonVariant::Neutral
        } else {
            IconButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.safe_areas = !st.safe_areas)
        .build(k)
        .key("transport-safe-area");

    let dims = text(format!("{}×{}", p.canvas.width, p.canvas.height))
        .font(mono_style(10.5))
        .color(t.text_muted);

    let mut right = row().gap(6.0).center_y();
    if !s.settings.by_hand {
        right = right.child(super::comments::button(s, k, t));
    }

    row()
        .key("transport-bar")
        .w_full()
        .h(42.0)
        .px(12.0)
        .center_y()
        .justify_between()
        .fill(t.surface_chrome)
        .child(tc)
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(jump_start)
                .child(step_back)
                .child(play_btn)
                .child(step_fwd),
        )
        .child(right.child(dims).child(safe_btn))
}

pub fn rgba_to_color(c: Rgba) -> Color {
    Color::srgba_u8(
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}
