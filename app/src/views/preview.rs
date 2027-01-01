//! Center pane: canvas-shaped preview via `NativeSurface` (plus composite image fallback for
//! headless scenes), interactive selection/reposition/scale overlay with centre snap lines,
//! optional safe-area guides, and transport controls underneath.

use crate::state::{AppState, Placement, PreviewDrag, format_tc};
use crate::theme::{GenshortsTokens, icons, mono_medium, mono_style};
use rune::{Color, Drag, El, Phase, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Slider};
use genshorts_core::{AssetKind, Clip, ClipContent, EditCommand, Fit, Project, Rgba, Transform};

/// `room` is how wide the pane is.
pub fn view(s: &AppState, room: f32, k: &Kit, t: GenshortsTokens) -> El {
    let proj = s.history.project();
    let ratio = (proj.canvas.width.max(1) as f32) / (proj.canvas.height.max(1) as f32);

    let mut canvas_inner = picture(s)
        .on_layout(|st: &mut AppState, [_, _, w, h]| st.preview_size = (w, h));
    let pointing = s.comment_draft.is_some();
    if !pointing {
        canvas_inner = canvas_inner.on_double_press(|st: &mut AppState, tx: &mut Tx| st.toggle_watching(tx));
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

    // While a comment is written a press says what it is about, so nothing can be moved.
    canvas_inner = if pointing {
        canvas_inner.children(super::comments::pointer(s))
    } else {
        canvas_inner.children(super::comments::areas(s)).child(handles(s, t))
    };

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

    let transport = transport_bar(s, room, k, t);

    let mut pane = col()
        .key("preview-pane")
        .grow(1.0)
        .min_w(260.0)
        .h_full()
        .min_h(0.0)
        .fill(t.surface_stage)
        .child(stage)
        .child(super::h_rule("transport-rule", t));
    if let Some(draft) = super::comments::draft_bar(s, room, k, t) {
        pane = pane.child(draft).child(super::h_rule("comment-rule", t));
    }
    pane.child(transport)
}

/// The video itself.
fn picture(s: &AppState) -> El {
    let frame = el().key("preview-frame").w_full().h_full().fill(Color::BLACK).clip_rounded(6.0);
    let layer = el().absolute(0.0, 0.0).w_full().h_full();
    match &s.preview_composite {
        // Headless scenes have no player: a drawn picture with its titles over it.
        Some(composite) => frame.child(layer.pixels_fit(composite, SurfaceFit::Fill)).child(scene_overlays(s)),
        None => frame.child(layer.key("preview-native-surface").native_surface(&s.preview_surface, SurfaceFit::Fit)),
    }
}

/// Only the video and a way to move through it, over the whole screen.
pub fn watch(s: &AppState, k: &Kit) -> El {
    let p = s.history.project();
    let (fps, total) = (p.canvas.fps, p.duration());
    let dim = Color::srgba(0xffffffb0);
    let button = |key: &'static str, label: &'static str, i: &'static rune::Icon| {
        row().key(key).role("button").label(label).size(34.0, 34.0).radius(17.0).center().hover(Color::srgba(0xffffff22)).child(icon(i, 14.0).color(Color::WHITE))
    };
    col()
        .key("watch")
        .w_full()
        .h_full()
        .fill(Color::BLACK)
        .child(
            col().w_full().grow(1.0).min_h(0.0).center().child(
                el().aspect_fit(p.canvas.width.max(1) as f32 / p.canvas.height.max(1) as f32)
                    .w_full()
                    .h_full()
                    .child(picture(s).on_double_press(|st: &mut AppState, tx: &mut Tx| st.stop_watching(tx))),
            ),
        )
        .child(
            row()
                .key("watch-bar")
                .w_full()
                .h(52.0)
                .px(20.0)
                .gap(14.0)
                .center_y()
                .child(
                    button("watch-play", if s.playing { "Pause" } else { "Play" }, if s.playing { &icons::PAUSE } else { &icons::PLAY })
                        .on_press(|st: &mut AppState| st.toggle_play()),
                )
                .child(text(format_tc(s.playhead, fps)).font(mono_medium(11.5)).color(Color::WHITE))
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Slider::new("watch-seek", s.playhead as f32)
                            .label("Position")
                            .hide_label()
                            .range(0.0..=(total - 1).max(1) as f32)
                            .fill()
                            .on_change(|st: &mut AppState, v: f32, _: bool| {
                                st.pause();
                                st.seek(v as i64);
                            })
                            .build(k),
                    ),
                )
                .child(text(format_tc(total, fps)).font(mono_style(11.5)).color(dim))
                .child(
                    button("watch-close", "Leave full screen", &icons::CLOSE)
                        .on_press(|st: &mut AppState, tx: &mut Tx| st.stop_watching(tx)),
                ),
        )
}

fn scene_overlays(s: &AppState) -> El {
    let p = s.history.project();
    let f = s.playhead;
    let mut layer = el().absolute(0.0, 0.0).w_full().h_full();
    // A real project's picture already has its words in it.
    if s.scene_rendered {
        return layer;
    }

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
                let title_px = (style.size * 0.145).clamp(11.0, 19.0);
                layer = layer.child(
                    el().key(format!("preview-text-{}", clip.id))
                        .absolute_frac(0.06, style.y - 0.06)
                        .right_frac(0.06)
                        .center()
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
            if is_hi && p.style.caption.highlight == genshorts_core::Highlight::Box {
                chip = chip.fill(hi);
            }
            let c = if is_hi && p.style.caption.highlight == genshorts_core::Highlight::Box {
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

fn safe_area_overlay(t: GenshortsTokens) -> El {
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

const SMALLEST_TITLE: f32 = 16.0;
const LARGEST_TITLE: f32 = 400.0;

/// Where a clip sits, when it can be seen at all. A title's scale is its type size.
pub fn placement(project: &Project, clip: &Clip) -> Option<Placement> {
    match &clip.content {
        ClipContent::Text { style, .. } => Some(Placement { x: style.x, y: style.y, scale: style.size }),
        ClipContent::Media { asset, .. } => {
            let asset = project.asset(asset)?;
            let tr = clip.transform;
            (asset.kind != AssetKind::Audio).then_some(Placement { x: 0.5 + tr.x, y: 0.5 + tr.y, scale: tr.scale })
        }
    }
}

/// The edit that puts a clip there.
pub fn place(clip: &Clip, at: Placement) -> EditCommand {
    let (mut transform, mut style) = (None, None);
    match &clip.content {
        ClipContent::Text { style: now, .. } => {
            style = Some(genshorts_core::TextStyle { x: at.x, y: at.y, size: at.scale, ..now.clone() });
        }
        ClipContent::Media { .. } => {
            transform = Some(Transform { x: at.x - 0.5, y: at.y - 0.5, scale: at.scale, ..clip.transform });
        }
    }
    EditCommand::UpdateClip {
        clip: clip.id.clone(),
        volume: None,
        fade_in: None,
        fade_out: None,
        transform,
        fit: None,
        motion: None,
        color: None,
        text: None,
        style,
        behind: None,
        duck: None,
        glide: None,
    }
}

/// How much of the canvas a clip covers, as fractions of its width and height.
pub fn extent(project: &Project, clip: &Clip, scale: f32) -> (f32, f32) {
    let (cw, ch) = (project.canvas.width.max(1) as f32, project.canvas.height.max(1) as f32);
    match &clip.content {
        ClipContent::Text { text, style } => {
            // Near enough for a frame around it; the renderer measures the real letters.
            let size = scale * cw.min(ch) / 1080.0;
            let letter = size * if style.uppercase { 0.64 } else { 0.54 };
            let room = style.max_width.clamp(0.1, 1.0) * cw;
            let (mut lines, mut widest) = (0.0_f32, 0.0_f32);
            for line in text.lines() {
                let width = line.chars().count() as f32 * letter;
                let rows = (width / room).ceil().max(1.0);
                lines += rows;
                // Wrapped lines are balanced, so none of them fills the room.
                let longest = if rows > 1.0 { width / rows * 1.15 } else { width };
                widest = widest.max(longest.min(room));
            }
            let pad = size * 0.3;
            ((widest + pad * 2.0) / cw, (lines.max(1.0) * size * style.line_height.max(0.8) + pad) / ch)
        }
        ClipContent::Media { asset, fit, .. } => {
            let (mut w, mut h) = (1.0, 1.0);
            if *fit == Fit::Fit
                && let Some(a) = project.asset(asset)
                && a.width > 0
                && a.height > 0
            {
                let wider = (a.width as f32 / a.height as f32) / (cw * clip.transform.width / (ch * clip.transform.height));
                if wider > 1.0 { h = 1.0 / wider } else { w = wider }
            }
            let (across, down) = (clip.transform.width, clip.transform.height);
            (w * scale * across, h * scale * down)
        }
    }
}

fn on_screen(s: &AppState, clip: &Clip) -> bool {
    let shown = s.history.project().tracks.iter().any(|t| !t.hidden && t.clips.iter().any(|c| c.id == clip.id));
    shown && clip.contains(s.playhead)
}

fn boxed(key: String, at: Placement, (w, h): (f32, f32)) -> El {
    el().key(key)
        .absolute_frac(at.x - w * 0.5, at.y - h * 0.5)
        .right_frac(1.0 - at.x - w * 0.5)
        .bottom_frac(1.0 - at.y - h * 0.5)
}

/// The selected clip's frame and handle, and every visible title, ready to be pressed or dragged.
/// Selecting a title keeps its key, so the press that selects it can go on to move it.
fn handles(s: &AppState, t: GenshortsTokens) -> El {
    let p = s.history.project();
    let mut layer = el().key("preview-handles").absolute(0.0, 0.0).w_full().h_full();
    let mut corner = None;
    if let Some(clip) = s.selected_clip().filter(|c| on_screen(s, c))
        && let Some(now) = placement(p, clip)
    {
        let at = s.preview_drag.as_ref().filter(|d| d.clip == clip.id).map_or(now, |d| d.live);
        let size = extent(p, clip, at.scale);
        let id = clip.id.clone();
        layer = layer.child(
            boxed(format!("preview-clip-{id}"), at, size)
                .border(1.5, t.selection_ring)
                .radius(4.0)
                .cursor(rune::Cursor::Move)
                .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| drag_clip(st, &id, *drag, false, tx)),
        );
        // A clip that fills the canvas keeps its handle within reach.
        let (pw, ph) = s.preview_size;
        let (hx, hy) = (7.0 / pw.max(14.0), 7.0 / ph.max(14.0));
        let (x, y) = ((at.x + size.0 * 0.5).clamp(hx, 1.0 - hx), (at.y + size.1 * 0.5).clamp(hy, 1.0 - hy));
        let id = clip.id.clone();
        corner = Some(
            boxed("gizmo-handle-br".into(), Placement { x, y, scale: 1.0 }, (hx * 2.0, hy * 2.0))
                .radius(3.0)
                .fill(Color::WHITE)
                .border(1.5, t.selection_ring)
                .cursor(rune::Cursor::ResizeNwse)
                .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| drag_clip(st, &id, *drag, true, tx)),
        );
    }
    for clip in p.tracks.iter().filter(|t| !t.hidden).flat_map(|t| &t.clips) {
        let title = matches!(clip.content, ClipContent::Text { .. });
        if !title || !clip.contains(s.playhead) || s.selected_clips.first() == Some(&clip.id) {
            continue;
        }
        let Some(at) = placement(p, clip) else { continue };
        let id = clip.id.clone();
        layer = layer.child(
            boxed(format!("preview-clip-{id}"), at, extent(p, clip, at.scale))
                .radius(4.0)
                .cursor(rune::Cursor::Move)
                .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| drag_clip(st, &id, *drag, false, tx)),
        );
    }
    layer.children(corner)
}

fn drag_clip(st: &mut AppState, id: &str, drag: Drag, scaling: bool, tx: &mut Tx) {
    match drag.phase {
        Phase::Down if drag.clicks == 2 => {
            st.preview_drag = None;
            st.toggle_watching(tx);
        }
        Phase::Down => {
            if st.selected_clips.first().map(String::as_str) != Some(id) {
                st.select_clip(id.to_string(), false);
            }
            // The clip is dragged as it is now, with anything just typed.
            st.sync_title();
            let p = st.history.project();
            let start = p.clip(id).and_then(|(_, c)| placement(p, c));
            st.preview_drag = start.map(|start| PreviewDrag {
                clip: id.to_string(),
                scaling,
                start,
                live: start,
                snap_x: false,
                snap_y: false,
            });
            tx.instant();
        }
        Phase::Move => {
            let (pw, ph) = (st.preview_size.0.max(1.0), st.preview_size.1.max(1.0));
            let project = st.history.project().clone();
            let Some((_, clip)) = project.clip(id) else { return };
            let Some(d) = st.preview_drag.as_mut().filter(|d| d.clip == id) else { return };
            if d.scaling {
                // The corner follows the pointer; the centre stays.
                let (w, h) = extent(&project, clip, d.start.scale);
                let (hw, hh) = (w * pw * 0.5, h * ph * 0.5);
                let grown = ((hw + drag.dx) * hw + (hh + drag.dy) * hh) / (hw * hw + hh * hh).max(1.0);
                let (least, most) = match clip.content {
                    ClipContent::Text { .. } => (SMALLEST_TITLE, LARGEST_TITLE),
                    ClipContent::Media { .. } => (0.1, 5.0),
                };
                d.live.scale = (d.start.scale * grown).clamp(least, most);
            } else {
                let (x, y) = (d.start.x + drag.dx / pw, d.start.y + drag.dy / ph);
                d.snap_x = (x - 0.5).abs() * pw < 6.0;
                d.snap_y = (y - 0.5).abs() * ph < 6.0;
                d.live.x = if d.snap_x { 0.5 } else { x.clamp(0.0, 1.0) };
                d.live.y = if d.snap_y { 0.5 } else { y.clamp(0.0, 1.0) };
            }
            let edit = place(clip, d.live);
            st.trying = true;
            let _ = st.apply_edit("Move", &[edit]);
            st.trying = false;
            tx.instant();
        }
        Phase::Up => {
            let Some(d) = st.preview_drag.take().filter(|d| d.clip == id) else { return };
            let edit = st.history.project().clip(id).map(|(_, clip)| place(clip, d.live));
            // A press that didn't go anywhere, or was called off with Escape, is not an edit.
            if d.live == d.start || drag.escaped {
                st.after_project_change();
            } else if let Some(edit) = edit {
                let _ = st.apply_edit(if d.scaling { "Resize clip" } else { "Move clip" }, &[edit]);
            }
        }
    }
}

fn transport_bar(s: &AppState, room: f32, k: &Kit, t: GenshortsTokens) -> El {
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
        .child(text(format_tc(s.playhead, fps)).font(mono_medium(11.5)).color(t.text_primary).live_text(&s.needle.clock))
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

    let cover_name = p.name.clone();
    let cover_btn = IconButton::new(&crate::glyphs::PHOTO_CAMERA)
        .label("Save this frame as a picture")
        .help("Save this frame as a picture")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |_: &mut AppState, tx: &mut Tx| {
            crate::cover::open_save_dialog(&cover_name, tx);
        })
        .build(k)
        .key("transport-cover");

    let full_btn = IconButton::new(&icons::FIT)
        .label("Full screen (F)")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState, tx: &mut Tx| st.toggle_watching(tx))
        .build(k)
        .key("transport-full-screen");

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
        .child(right.children((room >= 480.0).then_some(dims)).child(cover_btn).child(safe_btn).child(full_btn))
}

pub fn rgba_to_color(c: Rgba) -> Color {
    Color::srgba_u8(
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}
