//! Bottom resizable dock: media strip (assets + import) and custom painted NLE timeline reusing
//! `rune_kit::timeline` math (ruler ticks, frame/x mapping, snapping, timecode).

use crate::glyphs;
use crate::filmstrip::{TILE, tiles};
use crate::hand::{LANES, Look, Strip, is_cut};
use crate::jobs;
use crate::state::{
    AppState, BoxSelect, ContextMenuKind, ContextMenuState, CutPopover, DropPlacement,
    TimelineDrag, TimelineDragPayload, TimelineFileDropPreview, format_secs,
};
use crate::theme::{GenshortsTokens, icons, mono_style};
use crate::views::inspector::{EFFECTS, TRANSITIONS};
use rune::{
    Color, Cx, Drag, DragAutoScroll, DragPayload, El, PayloadDragOutcome, PayloadHover, Phase,
    ScrollFade, ScrollSpec, Shadow, Shape, SurfaceFit, TextStyle, Tx, col, el, icon,
    memo, row, text,
};
use rune_kit::timeline::{compute_ruler_ticks, find_best_snap, frame_to_x, x_to_frame};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Slider};
use genshorts_core::{Asset, AssetKind, Clip, ClipContent, EditCommand, Frame, Project, Track, TrackKind, Transition};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

const HEADER_W: f32 = 138.0;
const RULER_H: f32 = 22.0;
const TRACK_H_VIDEO: f32 = 36.0;
const TRACK_H_AUDIO: f32 = 30.0;
const TRACK_H_TEXT: f32 = 24.0;
const TRACK_H_CAPTIONS: f32 = 22.0;
const MEDIA_STRIP_H: f32 = 40.0;

pub fn view(
    s: &AppState,
    cx: &mut Cx<AppState>,
    k: &Kit,
    t: GenshortsTokens,
    height: f32,
) -> El {
    let lanes_w = cx
        .layout_size(LANES)
        .map_or(900.0, |[w, _]| w.max(200.0));
    let body_h = cx.layout_size("tl-body").map_or(0.0, |[_, h]| h);

    // Ensure `timeline-dock` fits cleanly even on compact heights (1000x640).
    let compact_h = height < 246.0;
    let strip = if compact_h { el() } else { media_strip(s, k, t) };
    let toolbar = timeline_toolbar(s, k, t, compact_h);
    let body = timeline_body(s, k, t, lanes_w, body_h);

    let mut dock = col()
        .key("timeline-dock")
        .w_full()
        .h(height)
        .min_h(160.0)
        .fill(t.surface_panel);
    if !compact_h {
        dock = dock.child(strip).child(super::h_rule("strip-rule", t));
    }
    dock.child(toolbar)
        .child(super::h_rule("tl-toolbar-rule", t))
        .child(body)
}

fn hash_color(h: &mut DefaultHasher, c: Color) {
    c.r.to_bits().hash(h);
    c.g.to_bits().hash(h);
    c.b.to_bits().hash(h);
    c.a.to_bits().hash(h);
}

fn hash_clip_content(h: &mut DefaultHasher, content: &ClipContent) {
    match content {
        ClipContent::Media { asset, source_in, speed, .. } => {
            0u8.hash(h);
            asset.hash(h);
            source_in.to_bits().hash(h);
            speed.to_bits().hash(h);
        }
        ClipContent::Text { text, .. } => {
            1u8.hash(h);
            text.hash(h);
        }
    }
}

fn media_strip(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();
    let mut hasher = DefaultHasher::new();
    std::mem::discriminant(&s.strip).hash(&mut hasher);
    match s.strip {
        Strip::Media => {
            // A replaced file gets a new picture, and a dragged one is as long as the frame rate says.
            s.filmstrip.version().hash(&mut hasher);
            p.canvas.fps.hash(&mut hasher);
            for asset in &p.assets {
                asset.id.hash(&mut hasher);
                asset.name.hash(&mut hasher);
                std::mem::discriminant(&asset.kind).hash(&mut hasher);
                asset.duration.to_bits().hash(&mut hasher);
                s.asset_posters.contains_key(&asset.id).hash(&mut hasher);
                s.missing.contains(&asset.id).hash(&mut hasher);
            }
            if let TimelineDrag::AddAsset { asset_id, .. } = &s.timeline_drag {
                asset_id.hash(&mut hasher);
            }
        }
        Strip::Transitions | Strip::Effects => {
            if let TimelineDrag::AddLook { look, .. } = &s.timeline_drag {
                match look {
                    Look::Transition(kind) => (0u8, std::mem::discriminant(kind)).hash(&mut hasher),
                    Look::Effect(kind) => (1u8, std::mem::discriminant(kind)).hash(&mut hasher),
                }
            }
        }
    }
    let version = hasher.finish();
    memo("media-strip", (version, t.dark), || media_strip_inner(s, k, t))
}

fn media_strip_inner(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();

    let add_btn = row()
        .key("media-import-btn")
        .role("button")
        .label("Import media")
        .h(30.0)
        .px(10.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .hover(k.c.hover)
        .on_press(|st: &mut AppState, tx: &mut Tx| {
            st.open_import(tx);
        })
        .child(icon(&icons::PLUS, 12.0).color(t.text_primary))
        .child(text("Import").font(k.ty.ui_compact).color(t.text_primary));

    let mut items = row().gap(6.0).center_y().grow(1.0).min_w(0.0).scroll_x();
    if s.strip == Strip::Media && !s.missing.is_empty() {
        let count = s.missing.len();
        let label = if count == 1 { "1 moved".to_string() } else { format!("{count} moved") };
        items = items.child(
            row()
                .key("media-missing-btn")
                .role("button")
                .label("Find moved files")
                .h(28.0)
                .px(9.0)
                .gap(5.0)
                .radius(6.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.warning)
                .hover(k.c.hover)
                .on_press(|st: &mut AppState| st.open_missing_dialog())
                .child(icon(&glyphs::ALERT, 12.0).color(t.warning))
                .child(text(label).font(TextStyle::new(11.0, 550.0)).color(t.warning)),
        );
    }
    match s.strip {
        Strip::Media => {}
        Strip::Transitions => {
            let all = TRANSITIONS.iter().filter_map(|&(name, kind)| Some((name, Look::Transition(kind?))));
            items = items.children(all.map(|(name, look)| look_chip(s, name, look, k, t)));
        }
        Strip::Effects => {
            items = items.children(EFFECTS.iter().map(|&(name, kind)| look_chip(s, name, Look::Effect(kind), k, t)));
        }
    }
    for asset in p.assets.iter().filter(|_| s.strip == Strip::Media) {
        let aid = asset.id.clone();
        let aid_drag = asset.id.clone();
        let aid_preview = asset.id.clone();
        let asset_name_drag = asset.name.clone();
        let kind = asset.kind;
        let dur_frames = asset_duration_frames(p, asset);
        let poster = s.asset_posters.get(&asset.id);
        let is_missing = s.missing.contains(&asset.id);
        let dur_text = if is_missing {
            "Moved".to_string()
        } else if kind == AssetKind::Image {
            "IMG".to_string()
        } else {
            format_secs(asset.duration)
        };
        let dur_text_drag = dur_text.clone();
        let asset_name_prev = asset.name.clone();
        let is_dragged_src = matches!(
            &s.timeline_drag,
            TimelineDrag::AddAsset { asset_id, .. } if asset_id == &asset.id
        );
        let thumb_el = if let Some(px) = poster {
            el().size(42.0, 26.0)
                .radius(4.0)
                .clip_rounded(4.0)
                .pixels_fit(px, SurfaceFit::Fill)
        } else {
            el().size(42.0, 26.0)
                .radius(4.0)
                .fill(k.c.layer_03)
                .center()
                .child(
                    icon(
                        match kind {
                            AssetKind::Audio => &icons::MUSIC,
                            AssetKind::Image => &icons::IMAGE,
                            AssetKind::Video => &icons::FILM,
                        },
                        12.0,
                    )
                    .color(t.text_muted),
                )
        };

        items = items.child(
            row()
                .key(format!("asset-chip-{}", asset.id))
                .role("button")
                .label(format!("Add {} to timeline", asset.name))
                .h(32.0)
                .pl(3.0)
                .pr(8.0)
                .gap(7.0)
                .radius(6.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, if is_missing { t.warning } else if is_dragged_src { t.accent } else { t.border_hairline })
                .opacity(if is_dragged_src { 0.55 } else { 1.0 })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    if st.missing.contains(&aid) {
                        st.open_missing_dialog();
                    } else {
                        let _ = st.apply_edit(
                            "Add clip",
                            &[EditCommand::AddClip { asset: aid.clone(), track: None, at: None, source_in: 0.0, source_out: None, fit: None }],
                        );
                    }
                })
                .drag_threshold(5.0)
                .on_drag_payload(move |_st: &AppState| {
                    Some(DragPayload::new(TimelineDragPayload::Asset {
                        asset_id: aid_drag.clone(),
                        kind,
                        duration: dur_frames,
                        name: asset_name_drag.clone(),
                    }))
                })
                .drag_preview(move |st: &AppState| {
                    drag_preview_asset_el(st, &aid_preview, kind, &asset_name_prev, &dur_text_drag, t)
                })
                .on_payload_drag_start(|st: &mut AppState, payload: &DragPayload, tx: &mut Tx| {
                    if let Some(TimelineDragPayload::Asset {
                        asset_id,
                        kind,
                        duration,
                        name,
                    }) = payload.downcast_ref::<TimelineDragPayload>()
                    {
                        st.timeline_drag = TimelineDrag::AddAsset {
                            asset_id: asset_id.clone(),
                            kind: *kind,
                            duration: *duration,
                            name: name.clone(),
                            placement: None,
                            preview_pos: None,
                        };
                        st.snap_line_frame = None;
                        tx.instant();
                    }
                })
                .on_payload_drag_end(|st: &mut AppState, outcome: PayloadDragOutcome, tx: &mut Tx| {
                    if !matches!(outcome, PayloadDragOutcome::Dropped) {
                        st.cancel_timeline_drag();
                        tx.instant();
                    }
                })
                .child(thumb_el)
                .child(
                    col()
                        .gap(1.0)
                        .child(
                            text(asset.name.clone())
                                .font(TextStyle::new(11.0, 500.0).lh(12.0))
                                .color(t.text_primary),
                        )
                        .child(
                            text(dur_text)
                                .font(mono_style(9.5))
                                .color(t.text_muted),
                        ),
                ),
        );
    }

    row()
        .key("media-strip")
        .w_full()
        .h(MEDIA_STRIP_H)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(t.surface_chrome)
        .child(add_btn)
        .child(row().gap(2.0).center_y().children([
            strip_tab(s, &icons::FILM, "Media", Strip::Media, k, t),
            strip_tab(s, &icons::TRANSITION, "Transitions", Strip::Transitions, k, t),
            strip_tab(s, &icons::WAND, "Effects", Strip::Effects, k, t),
        ]))
        .child(el().w(1.0).h(22.0).fill(t.border_hairline))
        .child(items)
}

fn strip_tab(s: &AppState, mark: &'static rune::Icon, name: &'static str, strip: Strip, k: &Kit, t: GenshortsTokens) -> El {
    let on = s.strip == strip;
    row()
        .key(format!("strip-tab-{name}"))
        .role("button")
        .label(name)
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(if on { k.c.layer_03 } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.strip = strip)
        .child(icon(mark, 12.0).color(if on { t.accent_text } else { t.text_muted }))
        .child(text(name).font(k.ty.small).color(if on { t.text_primary } else { t.text_muted }))
}

/// A transition or effect to drag onto the timeline, or press to use where you are.
fn look_chip(s: &AppState, name: &'static str, look: Look, k: &Kit, t: GenshortsTokens) -> El {
    let dragged = matches!(&s.timeline_drag, TimelineDrag::AddLook { look: l, .. } if *l == look);
    row()
        .key(format!("look-{name}"))
        .role("button")
        .label(format!("Use {name}"))
        .h(30.0)
        .px(9.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, if dragged { t.accent } else { t.border_hairline })
        .opacity(if dragged { 0.55 } else { 1.0 })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.use_look(look))
        .drag_threshold(5.0)
        .on_drag_payload(move |_: &AppState| Some(DragPayload::new(TimelineDragPayload::Look(look))))
        .drag_preview(move |_: &AppState| {
            row()
                .h(28.0)
                .px(9.0)
                .gap(6.0)
                .radius(6.0)
                .center_y()
                .fill(Color::srgba(0x18191df0))
                .border(1.0, t.accent)
                .child(icon(look_icon(look), 13.0).color(Color::WHITE))
                .child(text(name).font(TextStyle::new(11.0, 500.0)).color(Color::WHITE))
        })
        .on_payload_drag_start(move |st: &mut AppState, _: &DragPayload, tx: &mut Tx| {
            st.timeline_drag = TimelineDrag::AddLook { look, placement: None };
            tx.instant();
        })
        .on_payload_drag_end(|st: &mut AppState, outcome: PayloadDragOutcome, tx: &mut Tx| {
            if !matches!(outcome, PayloadDragOutcome::Dropped) {
                st.cancel_timeline_drag();
                tx.instant();
            }
        })
        .child(icon(look_icon(look), 13.0).color(t.text_secondary))
        .child(text(name).font(TextStyle::new(11.0, 500.0)).color(t.text_primary))
}

fn look_icon(look: Look) -> &'static rune::Icon {
    match look {
        Look::Transition(kind) => glyphs::transition(Some(kind)),
        Look::Effect(kind) => glyphs::effect(kind),
    }
}

/// How much to zoom for a turn of the wheel, or None for a sideways scroll.
pub(super) fn wheel_zoom(ev: &rune::WheelEvent) -> Option<f64> {
    if ev.dx.abs() > ev.dy.abs() {
        return None;
    }
    Some(match ev.ticks {
        Some(ticks) => 1.2f64.powf(f64::from(ticks.clamp(-3.0, 3.0))),
        None => (f64::from(ev.dy) * 0.01).clamp(-0.7, 0.7).exp(),
    })
}

fn timeline_toolbar(s: &AppState, k: &Kit, t: GenshortsTokens, compact_h: bool) -> El {
    let split_btn = row()
        .key("tl-split-btn")
        .role("button")
        .label("Split at playhead")
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .radius(5.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(|st: &mut AppState| st.split_at_playhead())
        .child(icon(&icons::SCISSORS, 12.0).color(t.text_secondary))
        .child(text("Split").font(k.ty.small).color(t.text_primary))
        .child(text("B").font(mono_style(9.5)).color(t.text_muted));

    let del_enabled = !s.selected_clips.is_empty();
    let del_btn = IconButton::new(&icons::TRASH)
        .label("Delete selected clip")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(!del_enabled)
        .on_press(|st: &mut AppState| st.delete_selected())
        .build(k)
        .key("tl-delete-btn");

    let snap_btn = IconButton::new(&icons::MAGNET)
        .label("Toggle snapping")
        .variant(if s.snap_enabled {
            IconButtonVariant::Neutral
        } else {
            IconButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.snap_enabled = !st.snap_enabled)
        .build(k)
        .key("tl-snap-btn");

    let add_title = row()
        .key("tl-add-title-btn")
        .role("button")
        .label("Add title at playhead")
        .h(24.0)
        .px(8.0)
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(|st: &mut AppState| st.add_title(st.playhead))
        .child(icon(&icons::TYPE_T, 12.0).color(t.text_secondary))
        .child(text("Title").font(k.ty.small).color(t.text_primary));

    let zoom_out = IconButton::new(&icons::MINUS)
        .label("Zoom out")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState, tx: &mut Tx| st.zoom_at(0.8, None, tx))
        .build(k)
        .key("tl-zoom-out");
    let zoom_in = IconButton::new(&icons::PLUS)
        .label("Zoom in")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState, tx: &mut Tx| st.zoom_at(1.25, None, tx))
        .build(k)
        .key("tl-zoom-in");
    let fit_btn = IconButton::new(&icons::FIT)
        .label("Fit timeline")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState, tx: &mut Tx| st.zoom_fit(tx))
        .build(k)
        .key("tl-zoom-fit");

    let mut left_tools = row().gap(4.0).center_y();
    if compact_h {
        left_tools = left_tools
            .child(
                row()
                    .key("tl-import-compact")
                    .role("button")
                    .label("Import media")
                    .h(24.0)
                    .px(8.0)
                    .gap(4.0)
                    .radius(5.0)
                    .center_y()
                    .hover(k.c.hover)
                    .on_press(|st: &mut AppState, tx: &mut Tx| {
                        st.open_import(tx);
                    })
                    .child(icon(&icons::PLUS, 11.0).color(t.text_primary))
                    .child(text("Import").font(k.ty.small).color(t.text_primary)),
            )
            .child(el().w(1.0).h(14.0).mx(4.0).fill(t.border_hairline));
    }
    left_tools = left_tools
        .child(split_btn)
        .child(add_title)
        .child(del_btn)
        .child(el().w(1.0).h(14.0).mx(4.0).fill(t.border_hairline))
        .child(snap_btn);

    row()
        .key("timeline-toolbar")
        .w_full()
        .h(28.0)
        .px(10.0)
        .center_y()
        .justify_between()
        .fill(t.surface_panel)
        .child(left_tools)
        .child(
            row()
                .key("tl-zoom")
                .h_full()
                .gap(6.0)
                .center_y()
                .on_wheel(|st: &mut AppState, ev: rune::WheelEvent, tx: &mut Tx| {
                    let factor = wheel_zoom(&ev);
                    if let Some(factor) = factor {
                        st.zoom_at(factor, None, tx);
                    }
                    factor.is_some()
                })
                .child(zoom_out)
                .child(
                    el().w(84.0).child(
                        Slider::new("tl-zoom-slider", s.zoom_place())
                            .label("Timeline zoom")
                            .hide_label()
                            .range(0.0..=1.0)
                            .fill()
                            .on_change_tx(|st: &mut AppState, v: f32, _: bool, tx: &mut Tx| st.zoom_to_place(v, tx))
                            .build(k),
                    ),
                )
                .child(zoom_in)
                .child(fit_btn),
        )
}

/// The tracks: names on the left, clips on the right. When there are more than fit, both scroll
/// up and down together under the ruler, which stays put.
fn timeline_body(s: &AppState, k: &Kit, t: GenshortsTokens, lanes_w: f32, body_h: f32) -> El {
    let p = s.shown();
    let fps = f64::from(p.canvas.fps.max(1));
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let window = s.timeline_window();
    let content_w = ((p.duration().max(450) + 120) as f64 * ppf) as f32;
    let track_area_w = content_w.max(lanes_w);

    let tracks_h: f32 = p.tracks.iter().map(|tr| track_height(tr.kind)).sum();
    let content_h = (RULER_H + tracks_h + TRACK_H_CAPTIONS).max(body_h);

    // Track headers (left column, fixed)
    let mut hdr_hash = DefaultHasher::new();
    p.tracks.len().hash(&mut hdr_hash);
    for track in &p.tracks {
        track.id.hash(&mut hdr_hash);
        track.name.hash(&mut hdr_hash);
        std::mem::discriminant(&track.kind).hash(&mut hdr_hash);
        track.muted.hash(&mut hdr_hash);
        track.hidden.hash(&mut hdr_hash);
        track.locked.hash(&mut hdr_hash);
    }
    p.captions.enabled.hash(&mut hdr_hash);
    let headers = memo("tl-headers", (hdr_hash.finish(), t.dark), || {
        let mut headers = col()
            .key("tl-headers")
            .w(HEADER_W)
            .h_full()
            .fill(t.surface_chrome)
            .child(
                // Corner above track headers
                row()
                    .key("tl-corner")
                    .w_full()
                    .h(RULER_H)
                    .sticky_top(0.0)
                    .fill(t.surface_chrome)
                    .px(10.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
                    .child(text("TRACKS").font(TextStyle::new(9.5, 600.0).tracking(0.4)).color(t.text_muted)),
            );

        for track in &p.tracks {
            headers = headers.child(track_header(track, k, t));
        }

        // Derived captions lane header
        headers.child(
            row()
                .key("hdr-captions")
                .w_full()
                .h(TRACK_H_CAPTIONS)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
                .child(icon(&icons::CAPTIONS, 11.0).color(t.text_muted))
                .child(
                    text("Captions")
                        .font(TextStyle::new(11.0, 500.0))
                        .color(if p.captions.enabled { t.text_secondary } else { t.text_muted }),
                ),
        )
    });

    // Ruler with ticks from rune_kit::timeline::compute_ruler_ticks
    let from = window.0.max(0.0);
    let ruler_to = window.1.min(track_area_w);
    let open_comments = s.open_comments();
    let mut ruler_hash = DefaultHasher::new();
    track_area_w.to_bits().hash(&mut ruler_hash);
    from.to_bits().hash(&mut ruler_hash);
    ruler_to.to_bits().hash(&mut ruler_hash);
    ppf.to_bits().hash(&mut ruler_hash);
    scroll.to_bits().hash(&mut ruler_hash);
    p.canvas.fps.hash(&mut ruler_hash);
    for (at, comment) in &open_comments {
        let x = frame_to_x(*at as f64, scroll, ppf);
        if (0.0..track_area_w).contains(&x) {
            at.hash(&mut ruler_hash);
            comment.id.hash(&mut ruler_hash);
        }
    }
    let ruler = memo("tl-ruler", (ruler_hash.finish(), t.dark), || {
        let ticks = compute_ruler_ticks(f64::from(from) / ppf, ppf, ruler_to - from, fps);
        let mut ruler = el()
            .key("tl-ruler")
            .w(track_area_w)
            .h(RULER_H)
            .sticky_top(0.0)
            .fill(t.surface_chrome)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
            // A plain scroll here zooms: there is nothing else for it to do.
            .on_wheel(|st: &mut AppState, ev: rune::WheelEvent, tx: &mut Tx| {
                let Some(factor) = wheel_zoom(&ev) else { return false };
                st.zoom_at(factor, Some(ev.x - st.timeline_x as f32), tx);
                true
            })
            .on_press(move |st: &mut AppState, _tx: &mut Tx| {
                st.pause();
            })
            .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                let f = x_to_frame(drag.x, st.scroll_frame, st.zoom_ppf);
                st.pause();
                st.seek(f);
                if matches!(drag.phase, Phase::Up) {
                    st.timeline_drag = TimelineDrag::None;
                }
                tx.instant();
            });

        for tick in ticks {
            let tx_pos = from + tick.x;
            let tick_h = if tick.major { 9.0 } else { 4.5 };
            ruler = ruler.child(
                el().absolute(tx_pos, RULER_H - tick_h)
                    .w(1.0)
                    .h(tick_h)
                    .fill(if tick.major { t.border_strong } else { t.border_hairline }),
            );
            if tick.major {
                let lbl = crate::state::format_tc(tick.frame, p.canvas.fps);
                ruler = ruler.child(
                    el().absolute(tx_pos + 4.0, 3.0)
                        .child(text(lbl).font(mono_style(9.5)).color(t.text_muted)),
                );
            }
        }

        for (at, comment) in open_comments {
            let x = frame_to_x(at as f64, scroll, ppf);
            if (0.0..track_area_w).contains(&x) {
                ruler = ruler.child(super::comments::pin(&comment.id, x, RULER_H, at, t));
            }
        }

        // The ruler is drawn over the lanes, so it carries its own piece of the playhead.
        ruler.child(
            el().key("tl-playhead-cap")
                .absolute(0.0, 0.0)
                .live_offset(&s.needle.offset)
                .w(1.5)
                .h(RULER_H)
                .fill(t.playhead)
                .child(
                    el().absolute(-4.5, 0.0)
                        .size(10.0, 10.0)
                        .radius(2.0)
                        .fill(t.playhead),
                ),
        )
    });

    // Track lanes
    let mut lanes_col = col()
        .key("tl-lanes-stack")
        .w(track_area_w)
        .h(content_h)
        .on_payload_hover(|st: &mut AppState, hover: &PayloadHover, tx: &mut Tx| {
            handle_lanes_stack_payload_hover(st, hover, tx);
        })
        .on_drag(|st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            handle_box_select(st, *drag, tx);
        })
        .child(ruler);

    for track in &p.tracks {
        lanes_col = lanes_col.child(track_lane(s, track, track_area_w, k, t));
    }
    lanes_col = lanes_col.child(captions_lane(s, track_area_w, t));

    // Drop feedback overlays: insertion line (v1), ghost clip (other tracks), refusal outline,
    // Finder file drop indicator, and floating preview pill in scene mode.
    lanes_col = render_drop_overlays(s, lanes_col, t);

    // Playhead vertical line
    lanes_col = lanes_col.child(
        el().key("tl-playhead-line")
            .absolute(0.0, 0.0)
            .live_offset(&s.needle.offset)
            .w(1.5)
            .h_full()
            .fill(t.playhead),
    );

    // Snap feedback line
    if let Some(sf) = s.snap_line_frame {
        let sx = frame_to_x(sf as f64, scroll, ppf);
        lanes_col = lanes_col.child(
            el().key("tl-snap-line")
                .absolute(sx, RULER_H)
                .w(1.0)
                .h_full()
                .fill(t.snap_line),
        );
    }

    let lanes_viewport = el()
        .key(LANES)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.surface_canvas)
        .scroll_x()
        .scroll_drag_auto_scroll(
            DragAutoScroll::new(48.0, 720.0)
                .min_speed(60.0)
                .on_pointer_drag(true),
        )
        .on_wheel(|st: &mut AppState, ev: rune::WheelEvent, tx: &mut Tx| {
            let Some(factor) = wheel_zoom(&ev).filter(|_| ev.mods.cmd || ev.mods.alt) else { return false };
            st.zoom_at(factor, Some(ev.x), tx);
            true
        })
        .on_magnify(|st: &mut AppState, ev: rune::MagnifyEvent, tx: &mut Tx| {
            st.zoom_at(f64::from(1.0 + ev.delta).max(0.2), Some(ev.x), tx);
            true
        })
        .on_scroll_offset_state(|st: &mut AppState, at: rune::ScrollPos, tx: &mut Tx| {
            if !st.timeline_scrolled(at.offset[0], at.viewport[0]) {
                tx.live_only();
            }
        })
        .on_secondary_press_local(|st: &mut AppState, ev: rune::PointerEvent, _| {
            let frame = x_to_frame(ev.x + st.timeline_x as f32, st.scroll_frame, st.zoom_ppf);
            st.context_menu = Some(ContextMenuState {
                kind: ContextMenuKind::EmptyTimeline { frame },
                pos: [ev.window_x, ev.window_y],
            });
        })
        .child(lanes_col);

    col()
        .key("tl-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_fade(ScrollFade::strength(14.0).end_only())
        .child(
            row()
                .key("tl-rows")
                .w_full()
                .h(content_h)
                .child(headers)
                .child(super::v_rule("tl-hdr-rule", t))
                .child(lanes_viewport),
        )
}

fn track_header(track: &Track, k: &Kit, t: GenshortsTokens) -> El {
    let h = track_height(track.kind);
    let tid_mute = track.id.clone();
    let tid_lock = track.id.clone();
    let tid_hide = track.id.clone();

    let kind_icon = match track.kind {
        TrackKind::Video => &icons::FILM,
        TrackKind::Audio => &icons::MUSIC,
        TrackKind::Text => &icons::TYPE_T,
    };

    let mut toggles = row().gap(2.0).center_y();
    if track.kind != TrackKind::Text {
        toggles = toggles.child(
            el().role("button")
                .label(if track.muted { "Unmute track" } else { "Mute track" })
                .size(18.0, 18.0)
                .radius(4.0)
                .center()
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    let next = !st.history.project().track(&tid_mute).is_some_and(|x| x.muted);
                    let _ = st.apply_edit("Toggle mute", &[EditCommand::UpdateTrack {
                        track: tid_mute.clone(), muted: Some(next), hidden: None, locked: None, name: None,
                    }]);
                })
                .child(
                    icon(if track.muted { &icons::VOLUME_OFF } else { &icons::VOLUME }, 11.0)
                        .color(if track.muted { t.warning } else { t.text_muted }),
                ),
        );
    }
    if track.kind != TrackKind::Audio {
        toggles = toggles.child(
            el().role("button")
                .label(if track.hidden { "Show track" } else { "Hide track" })
                .size(18.0, 18.0)
                .radius(4.0)
                .center()
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    let next = !st.history.project().track(&tid_hide).is_some_and(|x| x.hidden);
                    let _ = st.apply_edit("Toggle visibility", &[EditCommand::UpdateTrack {
                        track: tid_hide.clone(), muted: None, hidden: Some(next), locked: None, name: None,
                    }]);
                })
                .child(
                    icon(if track.hidden { &icons::EYE_OFF } else { &icons::EYE }, 11.0)
                        .color(if track.hidden { t.warning } else { t.text_muted }),
                ),
        );
    }
    toggles = toggles.child(
        el().role("button")
            .label(if track.locked { "Unlock track" } else { "Lock track" })
            .size(18.0, 18.0)
            .radius(4.0)
            .center()
            .hover(k.c.hover)
            .on_press(move |st: &mut AppState| {
                let next = !st.history.project().track(&tid_lock).is_some_and(|x| x.locked);
                let _ = st.apply_edit("Toggle lock", &[EditCommand::UpdateTrack {
                    track: tid_lock.clone(), muted: None, hidden: None, locked: Some(next), name: None,
                }]);
            })
            .child(icon(&icons::LOCK, 10.5).color(if track.locked { t.accent_text } else { t.text_muted })),
    );

    row()
        .key(format!("hdr-{}", track.id))
        .w_full()
        .h(h)
        .px(8.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
        .child(
            row()
                .gap(5.0)
                .center_y()
                .shrink()
                .child(icon(kind_icon, 11.0).color(t.text_muted))
                .child(text(track.name.clone()).font(TextStyle::new(11.0, 500.0)).color(t.text_secondary).truncate()),
        )
        .child(toggles)
}

fn track_lane(s: &AppState, track: &Track, lane_w: f32, _k: &Kit, t: GenshortsTokens) -> El {
    let h = track_height(track.kind);
    let (lane_fill, lane_border) = lane_drop_highlight(s, &track.id, t);
    let (from, to) = s.timeline_window();
    let in_view = |clip: &Clip| {
        let x = frame_to_x(clip.start as f64, s.scroll_frame, s.zoom_ppf);
        x <= to && x + (clip.duration as f64 * s.zoom_ppf).max(12.0) as f32 >= from
    };
    let active_clip = s.active_clip();
    // Only the clip actually being trimmed or moved stays built when offscreen.
    let kept = |clip: &Clip| {
        active_clip == Some(clip.id.as_str())
            || matches!(&s.timeline_drag, TimelineDrag::MoveClip { clip_id, .. } if clip_id == &clip.id)
    };
    let selected_set: Option<HashSet<&str>> = (s.selected_clips.len() > 8)
        .then(|| s.selected_clips.iter().map(String::as_str).collect());
    let is_selected = |id: &str| match &selected_set {
        Some(set) => set.contains(id),
        None => s.selected_clips.iter().any(|sel| sel == id),
    };
    let p = s.shown();
    let open_cut = match &s.context_menu {
        Some(ContextMenuState { kind: ContextMenuKind::Cut(at), .. }) => Some(at.as_str()),
        _ => None,
    };

    let mut hasher = DefaultHasher::new();
    track.id.hash(&mut hasher);
    track.name.hash(&mut hasher);
    std::mem::discriminant(&track.kind).hash(&mut hasher);
    track.muted.hash(&mut hasher);
    track.hidden.hash(&mut hasher);
    track.locked.hash(&mut hasher);
    lane_w.to_bits().hash(&mut hasher);
    h.to_bits().hash(&mut hasher);
    s.zoom_ppf.to_bits().hash(&mut hasher);
    s.scroll_frame.to_bits().hash(&mut hasher);
    from.to_bits().hash(&mut hasher);
    to.to_bits().hash(&mut hasher);
    p.canvas.fps.hash(&mut hasher);
    hash_color(&mut hasher, lane_fill);
    if let Some(bc) = lane_border {
        true.hash(&mut hasher);
        hash_color(&mut hasher, bc);
    } else {
        false.hash(&mut hasher);
    }
    s.filmstrip.version().hash(&mut hasher);
    let mut visible_count = 0usize;
    for (i, clip) in track.clips.iter().enumerate() {
        if !(in_view(clip) || kept(clip)) {
            continue;
        }
        visible_count += 1;
        clip.id.hash(&mut hasher);
        clip.start.hash(&mut hasher);
        clip.duration.hash(&mut hasher);
        hash_clip_content(&mut hasher, &clip.content);
        if let Some(tr) = clip.transition {
            true.hash(&mut hasher);
            std::mem::discriminant(&tr.kind).hash(&mut hasher);
            tr.frames.hash(&mut hasher);
        } else {
            false.hash(&mut hasher);
        }
        is_selected(&clip.id).hash(&mut hasher);
        (active_clip == Some(clip.id.as_str())).hash(&mut hasher);
        matches!(&s.timeline_drag, TimelineDrag::MoveClip { clip_id, .. } if clip_id == &clip.id).hash(&mut hasher);
        (open_cut == Some(clip.id.as_str())).hash(&mut hasher);
        if track.kind == TrackKind::Video {
            if let Some(before) = is_cut(&track.clips, i).then(|| &track.clips[i - 1]) {
                true.hash(&mut hasher);
                before.start.hash(&mut hasher);
                before.duration.hash(&mut hasher);
                hash_clip_content(&mut hasher, &before.content);
                genshorts_core::skipped_frames(p, track, i - 1).hash(&mut hasher);
                s.cut_popover.as_ref().is_some_and(|pop| pop.right_clip == clip.id).hash(&mut hasher);
            } else {
                false.hash(&mut hasher);
            }
        }
        if let ClipContent::Media { asset, .. } = &clip.content {
            if let Some(a) = p.asset(asset) {
                a.name.hash(&mut hasher);
                a.duration.to_bits().hash(&mut hasher);
            }
            if track.kind == TrackKind::Video {
                if let Some(few) = s.clip_thumbs.get(asset) {
                    few.len().hash(&mut hasher);
                    (few.as_ptr() as usize).hash(&mut hasher);
                    few.iter().filter(|x| x.is_some()).count().hash(&mut hasher);
                } else {
                    0usize.hash(&mut hasher);
                }
            } else if track.kind == TrackKind::Audio {
                if let Some(peaks) = s.waveforms.get(asset) {
                    peaks.len().hash(&mut hasher);
                    (peaks.as_ptr() as usize).hash(&mut hasher);
                    peaks.first().map(|v| v.to_bits()).hash(&mut hasher);
                    peaks.last().map(|v| v.to_bits()).hash(&mut hasher);
                } else {
                    0usize.hash(&mut hasher);
                }
            }
        }
        if s.trial.is_some()
            && let Some((_, whole)) = s.history.project().clip(&clip.id)
        {
            whole.start.hash(&mut hasher);
            whole.duration.hash(&mut hasher);
        }
    }
    visible_count.hash(&mut hasher);
    let version = hasher.finish();

    memo(format!("lane-{}", track.id), (version, t.dark), || {
        track_lane_inner(s, track, lane_w, h, lane_fill, lane_border, in_view, kept, is_selected, t)
    })
}

#[allow(clippy::too_many_arguments)]
fn track_lane_inner(
    s: &AppState,
    track: &Track,
    lane_w: f32,
    h: f32,
    lane_fill: Color,
    lane_border: Option<Color>,
    in_view: impl Fn(&Clip) -> bool,
    kept: impl Fn(&Clip) -> bool,
    is_selected: impl Fn(&str) -> bool,
    t: GenshortsTokens,
) -> El {
    let tid_accept = track.id.clone();
    let tid_hover = track.id.clone();
    let tid_drop = track.id.clone();
    let tid_faccept = track.id.clone();
    let tid_fhover = track.id.clone();
    let tid_fmove = track.id.clone();
    let tid_fdrop = track.id.clone();

    let mut lane = el()
        .key(format!("lane-{}", track.id))
        .w(lane_w)
        .h(h)
        .fill(lane_fill)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
        .accepts_payload(move |st: &AppState, payload: &DragPayload| {
            let Some(dp) = payload.downcast_ref::<TimelineDragPayload>() else {
                return false;
            };
            let Some(tr) = st.history.project().track(&tid_accept) else {
                return false;
            };
            if tr.locked {
                return false;
            }
            match dp {
                TimelineDragPayload::Look(_) => tr.kind == TrackKind::Video,
                TimelineDragPayload::Asset { kind, .. } => tr.kind == want_track_kind(*kind),
                TimelineDragPayload::Clip {
                    origin_track, kind, ..
                } => {
                    tr.kind == *kind
                        && st
                            .history
                            .project()
                            .track(origin_track)
                            .is_some_and(|src| !src.locked)
                }
            }
        })
        .on_payload_hover(move |st: &mut AppState, hover: &PayloadHover, tx: &mut Tx| {
            handle_lane_payload_hover(st, &tid_hover, hover, tx);
        })
        .on_payload_drop(
            move |st: &mut AppState, payload: &DragPayload, point: rune::PointerEvent, tx: &mut Tx| {
                commit_timeline_drop(st, &tid_drop, payload, point, tx);
            },
        )
        .accepts_drag(move |st: &AppState, paths: &[std::path::PathBuf]| {
            if paths.is_empty() {
                return false;
            }
            let Some(tr) = st.history.project().track(&tid_faccept) else {
                return false;
            };
            if tr.locked {
                return false;
            }
            paths.iter().all(|p| path_track_kind(p) == Some(tr.kind))
        })
        .on_drop_hover(move |st: &mut AppState, over: bool, tx: &mut Tx| {
            if over {
                let frame = tx
                    .drop_point()
                    .map_or(st.playhead, |pt| x_to_frame(pt.x, st.scroll_frame, st.zoom_ppf).max(0));
                st.file_drop_preview = Some(TimelineFileDropPreview {
                    track_id: tid_fhover.clone(),
                    frame,
                    accepted: true,
                });
            } else if st
                .file_drop_preview
                .as_ref()
                .is_some_and(|p| p.track_id == tid_fhover)
            {
                st.file_drop_preview = None;
            }
            tx.instant();
        })
        .on_drop_move(move |st: &mut AppState, pt: rune::PointerEvent, tx: &mut Tx| {
            let raw = x_to_frame(pt.x, st.scroll_frame, st.zoom_ppf).max(0);
            let frame = if st.snap_enabled {
                snap_frame(st, raw, raw, "")
            } else {
                st.snap_line_frame = None;
                raw
            };
            st.file_drop_preview = Some(TimelineFileDropPreview {
                track_id: tid_fmove.clone(),
                frame,
                accepted: true,
            });
            tx.instant();
        })
        .on_drop_files(move |st: &mut AppState, paths: &[std::path::PathBuf], tx: &mut Tx| {
            st.drop_hover = false;
            let raw = tx
                .drop_point()
                .map_or(st.playhead, |pt| x_to_frame(pt.x, st.scroll_frame, st.zoom_ppf).max(0));
            let frame = if st.snap_enabled {
                snap_frame(st, raw, raw, "")
            } else {
                st.snap_line_frame = None;
                raw
            };
            let target_frame = if tid_fdrop == "v1" {
                let end = st
                    .history
                    .project()
                    .track("v1")
                    .and_then(|tr| tr.clips.last())
                    .map_or(0, Clip::end);
                frame.min(end)
            } else {
                frame
            };
            st.snap_line_frame = None;
            st.import_paths_at(paths, &tid_fdrop, target_frame);
            tx.instant();
        });

    if let Some(bc) = lane_border {
        lane = lane.child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .border(1.0, bc)
                .a11y_hidden(),
        );
    }

    for clip in track.clips.iter().filter(|c| in_view(c) || kept(c)) {
        lane = lane.child(clip_view(s, track, clip, h, is_selected(&clip.id), t));
    }
    if track.kind == TrackKind::Video {
        for i in (0..track.clips.len()).filter(|&i| in_view(&track.clips[i]) || kept(&track.clips[i])) {
            lane = lane.children(cut_marks(s, track, i, h, t));
        }
    }
    lane
}

/// What shows where two clips meet: the transition there, as long as it lasts, or a place to add
/// one. Transitions can also start a clip that has nothing before it.
fn cut_marks(s: &AppState, track: &Track, i: usize, lane_h: f32, t: GenshortsTokens) -> Vec<El> {
    let clip = &track.clips[i];
    let before = is_cut(&track.clips, i).then(|| &track.clips[i - 1]);
    if track.locked && clip.transition.is_none() || before.is_none() && clip.transition.is_none() {
        return Vec::new();
    }
    let ppf = s.zoom_ppf;
    let x = frame_to_x(clip.start as f64, s.scroll_frame, ppf);
    let mut marks = Vec::new();
    if let Some((left, right)) = clip.transition_reach(before) {
        let span_x = x - (left as f64 * ppf) as f32;
        let w = ((left + right) as f64 * ppf) as f32;
        if w >= 6.0 {
            marks.push(
                el().key(format!("cut-span-{}", clip.id))
                    .absolute(span_x, 3.0)
                    .w(w)
                    .h(lane_h - 6.0)
                    .radius(4.0)
                    .fill(Color::srgba(0x4f8cff66))
                    .border(1.0, Color::srgba(0xffffffb0))
                    .a11y_hidden(),
            );
        }
        let standalone = left == 0;
        let min_w = if standalone { 22.0 } else { 44.0 };
        if w >= min_w && !track.locked {
            let handles: &[(f32, &str, f32)] = if standalone {
                &[(1.0, "r", span_x + w)]
            } else {
                &[(-1.0, "l", span_x), (1.0, "r", span_x + w)]
            };
            for &(side, end, hx) in handles {
                let id = clip.id.clone();
                marks.push(
                    el().key(format!("cut-{end}-{}", clip.id))
                        .role("slider")
                        .label("Transition length")
                        .absolute(hx - 4.0, 3.0)
                        .w(8.0)
                        .h(lane_h - 6.0)
                        .cursor(rune::Cursor::ResizeEw)
                        .center()
                        .child(el().w(2.0).h(12.0).radius(1.0).fill(Color::WHITE))
                        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                            stretch_transition(st, &id, side, *drag, tx);
                        }),
                );
            }
        }
    }
    // Room for it beside the trim handles.
    let narrow = clip.longest_transition(before) as f64 * ppf < 40.0;
    if clip.transition.is_some() || !narrow {
        let size = if clip.transition.is_some() { 18.0 } else { 14.0 };
        let id = clip.id.clone();
        let (mark, name) = match clip.transition {
            Some(now) => (glyphs::transition(Some(now.kind)), "Change transition"),
            None => (&icons::PLUS, "Add transition"),
        };
        let open = matches!(&s.context_menu, Some(ContextMenuState { kind: ContextMenuKind::Cut(at), .. }) if *at == clip.id);
        marks.push(
            el().key(format!("cut-{}", clip.id))
                .role("button")
                .label(name)
                .absolute(x - size / 2.0, (lane_h - size) / 2.0)
                .size(size, size)
                .radius(if clip.transition.is_some() { 5.0 } else { 7.0 })
                .center()
                .fill(if open || clip.transition.is_some() { t.accent } else { Color::srgba(0x18191dd8) })
                .border(1.0, Color::srgba(0xffffffd0))
                .cursor(rune::Cursor::Pointer)
                .on_press(move |st: &mut AppState, tx: &mut Tx| {
                    st.cut_popover = None;
                    let pos = tx.press_point().map_or([200.0, 200.0], |p| [p.window_x, p.window_y]);
                    st.context_menu = Some(ContextMenuState { kind: ContextMenuKind::Cut(id.clone()), pos });
                })
                .child(icon(mark, if clip.transition.is_some() { 12.0 } else { 8.0 }).color(Color::WHITE)),
        );
    }
    // Small scissors mark when something was skipped here and there's room beside the transition
    // button and trim handles so it never crowds or blocks dragging.
    if !track.locked
        && let Some(left) = before
        && clip.longest_transition(before) as f64 * ppf >= 72.0
        && genshorts_core::skipped_frames(s.shown(), track, i - 1).is_some()
    {
        let open = s.cut_popover.as_ref().is_some_and(|pop| pop.right_clip == clip.id);
        let (left_id, right_id) = (left.id.clone(), clip.id.clone());
        marks.push(
            el().key(format!("cut-bringback-{}", clip.id))
                .role("button")
                .label("Cut here")
                .absolute(x + 11.0, 15.0)
                .size(16.0, 15.0)
                .radius(4.0)
                .center()
                .fill(if open { t.accent } else { Color::srgba(0x18191de0) })
                .border(1.0, if open { Color::WHITE } else { Color::srgba(0xffffff98) })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |st: &mut AppState, tx: &mut Tx| {
                    st.context_menu = None;
                    let pos = tx.press_point().map_or([240.0, 560.0], |p| [p.window_x, p.window_y]);
                    st.cut_popover = Some(CutPopover {
                        left_clip: left_id.clone(),
                        right_clip: right_id.clone(),
                        pos,
                    });
                })
                .child(icon(&icons::SCISSORS, 9.5).color(Color::WHITE)),
        );
    }
    marks
}

/// Dragging an end of a transition: centred on a cut between two clips, or from the clip's start
/// when nothing comes before it.
fn stretch_transition(st: &mut AppState, clip: &str, side: f32, drag: Drag, tx: &mut Tx) {
    let p = st.history.project();
    let Some((track, now)) = p.clip(clip) else {
        if drag.phase == Phase::Up {
            st.set_active_clip(None);
        }
        return;
    };
    let Some(transition) = now.transition else {
        if drag.phase == Phase::Up {
            st.set_active_clip(None);
        }
        return;
    };
    let i = track.clips.iter().position(|c| c.id == clip).unwrap_or(0);
    let before = is_cut(&track.clips, i).then(|| &track.clips[i - 1]);
    let most = now.longest_transition(before);
    let scale = if before.is_some() { 2.0 } else { 1.0 };
    let by = (f64::from(drag.dx * side) * scale / st.zoom_ppf).round() as Frame;
    let frames = (transition.frames.min(most) + by).clamp(2, most.clamp(2, 600));
    let start = now.start;
    let command = EditCommand::SetTransition { clip: clip.into(), transition: Some(Transition { kind: transition.kind, frames }) };
    finish_or_try(st, clip, "Transition length", command, frames != transition.frames, drag, move |_| Some(start));
    tx.instant();
}

/// Shows an edit while it's dragged, and makes it when let go.
fn finish_or_try(
    st: &mut AppState,
    clip_id: &str,
    label: &str,
    command: EditCommand,
    changes: bool,
    drag: Drag,
    look_at: impl Fn(&Project) -> Option<Frame>,
) {
    match drag.phase {
        Phase::Down => st.set_active_clip(Some(clip_id)),
        Phase::Move if changes => {
            st.set_active_clip(Some(clip_id));
            st.try_out(command, look_at);
        }
        Phase::Move => {
            st.set_active_clip(Some(clip_id));
            st.end_trial();
        }
        Phase::Up => {
            st.set_active_clip(None);
            st.snap_line_frame = None;
            st.end_trial();
            if changes && !drag.escaped {
                let _ = st.apply_edit(label, &[command]);
            }
        }
    }
}

fn clip_view(s: &AppState, track: &Track, clip: &Clip, lane_h: f32, selected: bool, t: GenshortsTokens) -> El {
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let x = frame_to_x(clip.start as f64, scroll, ppf);
    let w = ((clip.duration as f64) * ppf).max(12.0) as f32;

    let bg = match (&clip.content, track.kind) {
        (ClipContent::Text { .. }, _) => t.surface_clip_text,
        (_, TrackKind::Audio) => t.surface_clip_audio,
        _ => t.surface_clip_video,
    };

    let p = s.shown();
    let label = match &clip.content {
        ClipContent::Text { text, .. } => text.clone(),
        ClipContent::Media { asset, .. } => p
            .asset(asset)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Clip".into()),
    };
    let is_being_dragged = matches!(
        &s.timeline_drag,
        TimelineDrag::MoveClip { clip_id, .. } if clip_id == &clip.id
    );

    let mut box_el = el()
        .key(format!("clip-{}", clip.id))
        .absolute(x, 3.0)
        .w(w)
        .h(lane_h - 6.0)
        .radius(5.0)
        .clip_rounded(5.0)
        .opacity(if is_being_dragged { 0.38 } else { 1.0 })
        .fill(bg)
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { t.selection_ring } else { t.border_strong },
        );

    // Pictures along it, each from the moment it stands on.
    let (from, to) = s.timeline_window();
    let per_point = |speed: f32| f64::from(speed) / ppf / f64::from(p.canvas.fps.max(1));
    if track.kind == TrackKind::Video
        && let ClipContent::Media { asset, source_in, speed, .. } = &clip.content
    {
        let step = per_point(*speed);
        for i in tiles(x, w, from, to) {
            let left = i as f32 * TILE;
            let seconds = source_in + f64::from((left + TILE / 2.0).min(w)) * step;
            if let Some(picture) = s.picture_at(asset, seconds, f64::from(TILE) * step) {
                box_el = box_el.child(el().absolute(left, 0.0).w(TILE).h_full().pixels_fit(picture, SurfaceFit::Fill));
            }
        }
        // Subtle scrim for a readable filename.
        box_el = box_el.child(el().absolute(0.0, 0.0).w_full().h_full().fill(Color::srgba(0x00000028)));
    }

    // Sound, as loud as it is at each place.
    if track.kind == TrackKind::Audio
        && let ClipContent::Media { asset, source_in, speed, .. } = &clip.content
        && let Some(peaks) = s.waveforms.get(asset).filter(|peaks| !peaks.is_empty())
        && let Some(file) = p.asset(asset)
    {
        const BAR: f32 = 4.0;
        let a_second = peaks.len() as f64 / file.duration.max(0.001);
        let step = per_point(*speed);
        let count = ((w - 8.0) / BAR).floor().max(1.0) as usize;
        let first = (((from - x) / BAR).floor().max(0.0) as usize).min(count);
        let last = (((to - x) / BAR).ceil().max(0.0) as usize).min(count);
        let mut shape = Shape::with_capacity(last.saturating_sub(first));
        for i in first..last {
            let place = |left: f32| ((source_in + f64::from(left) * step) * a_second).max(0.0) as usize;
            let (a, b) = (place(i as f32 * BAR), place((i + 1) as f32 * BAR));
            let a = a.min(peaks.len() - 1);
            let loud = peaks[a..b.clamp(a + 1, peaks.len())].iter().copied().fold(0.0f32, f32::max);
            let (room, tall) = (lane_h - 19.0, (loud * (lane_h - 20.0)).max(2.0));
            shape = shape.rounded_rect([4.0 + i as f32 * BAR, 12.0 + (room - tall) / 2.0, 2.5, tall], 1.0, t.waveform_bar);
        }
        box_el = box_el.shape(shape);
    }

    // Clip title badge
    let text_color = if track.kind == TrackKind::Video {
        Color::WHITE
    } else {
        t.text_primary
    };
    box_el = box_el.child(
        row()
            .absolute(6.0, 2.0)
            .max_w_full()
            .pr(10.0)
            .child(
                text(label.clone())
                    .font(TextStyle::new(10.0, 500.0).lh(11.0))
                    .color(text_color)
                    .truncate(),
            ),
    );

    // Interactions: select, move/reorder across tracks, trim handles, right-click menu.
    let cid_sel = clip.id.clone();
    let cid_ctx = clip.id.clone();
    let cid_move = clip.id.clone();
    let cid_head = clip.id.clone();
    let cid_tail = clip.id.clone();
    // As it was before any trim now being dragged.
    let whole = s.history.project().clip(&clip.id).map_or(clip, |(_, c)| c);
    let orig_start = whole.start;
    let orig_end = whole.end();
    let orig_dur = whole.duration;
    let orig_track = track.id.clone();
    let track_kind = track.kind;
    let track_locked = track.locked;
    let fps = p.canvas.fps.max(1);
    let dur_label = format_secs(orig_dur as f64 / f64::from(fps));
    let label_drag = label.clone();
    let label_prev = label;

    let (cid_shift, cid_cmd) = (clip.id.clone(), clip.id.clone());
    box_el = box_el
        .on_press(move |st: &mut AppState| {
            st.select_clip(cid_sel.clone(), false);
        })
        .on_press_with(rune::Mods::SHIFT, move |st: &mut AppState| st.select_clip(cid_shift.clone(), true))
        .on_press_with(rune::Mods::CMD, move |st: &mut AppState| st.select_clip(cid_cmd.clone(), true))
        .on_secondary_press_local(move |st: &mut AppState, ev: rune::PointerEvent, _| {
            if !st.selected_clips.contains(&cid_ctx) {
                st.selected_clips = vec![cid_ctx.clone()];
            }
            st.context_menu = Some(ContextMenuState {
                kind: ContextMenuKind::Clip(cid_ctx.clone()),
                pos: [ev.window_x, ev.window_y],
            });
        })
        .drag_threshold(5.0)
        .on_drag_payload(move |st: &AppState| {
            if track_locked
                || st
                    .history
                    .project()
                    .track(&orig_track)
                    .is_some_and(|tr| tr.locked)
            {
                return None;
            }
            Some(DragPayload::new(TimelineDragPayload::Clip {
                clip_id: cid_move.clone(),
                origin_track: orig_track.clone(),
                origin_start: orig_start,
                kind: track_kind,
                duration: orig_dur,
                label: label_drag.clone(),
            }))
        })
        .drag_preview(move |_st: &AppState| {
            drag_preview_clip_el(track_kind, &label_prev, &dur_label, t)
        })
        .on_payload_drag_start(|st: &mut AppState, payload: &DragPayload, tx: &mut Tx| {
            if let Some(TimelineDragPayload::Clip {
                clip_id,
                origin_track,
                origin_start,
                kind,
                duration,
                label,
            }) = payload.downcast_ref::<TimelineDragPayload>()
            {
                let grab_offset_px = tx
                    .active_app_drag()
                    .map_or(0.0, |d| d.grab_offset()[0].max(0.0));
                st.timeline_drag = TimelineDrag::MoveClip {
                    clip_id: clip_id.clone(),
                    origin_start: *origin_start,
                    origin_track: origin_track.clone(),
                    kind: *kind,
                    duration: *duration,
                    label: label.clone(),
                    grab_offset_px,
                    placement: None,
                    preview_pos: None,
                };
                st.snap_line_frame = None;
                tx.instant();
            }
        })
        .on_payload_drag_end(|st: &mut AppState, outcome: PayloadDragOutcome, tx: &mut Tx| {
            if !matches!(outcome, PayloadDragOutcome::Dropped) {
                st.cancel_timeline_drag();
                tx.instant();
            }
        });

    // Left trim handle
    box_el = box_el.child(
        el().key(format!("trim-l-{}", clip.id))
            .absolute(0.0, 0.0)
            .w(7.0)
            .h_full()
            .cursor(rune::Cursor::ResizeEw)
            .fill(if selected { t.selection_ring } else { Color::TRANSPARENT })
            .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                handle_trim_head(st, &cid_head, orig_start, orig_end, *drag, tx);
            }),
    );

    // Right trim handle
    box_el = box_el.child(
        el().key(format!("trim-r-{}", clip.id))
            .absolute(w - 7.0, 0.0)
            .w(7.0)
            .h_full()
            .cursor(rune::Cursor::ResizeEw)
            .fill(if selected { t.selection_ring } else { Color::TRANSPARENT })
            .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
                handle_trim_tail(st, &cid_tail, orig_end, *drag, tx);
            }),
    );

    box_el
}

fn captions_lane(s: &AppState, lane_w: f32, t: GenshortsTokens) -> El {
    let p = s.shown();
    let (from, to) = s.timeline_window();
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let mut hasher = DefaultHasher::new();
    p.captions.enabled.hash(&mut hasher);
    lane_w.to_bits().hash(&mut hasher);
    from.to_bits().hash(&mut hasher);
    to.to_bits().hash(&mut hasher);
    scroll.to_bits().hash(&mut hasher);
    ppf.to_bits().hash(&mut hasher);
    let cues = p.captions.enabled.then(|| s.shown_cues());
    if let Some(cues) = &cues {
        for cue in cues.iter() {
            let x = frame_to_x(cue.start as f64, scroll, ppf);
            let w = ((cue.end - cue.start).max(1) as f64 * ppf).max(18.0) as f32;
            if x + w < from {
                continue;
            }
            if x > to {
                break;
            }
            cue.start.hash(&mut hasher);
            cue.end.hash(&mut hasher);
            for w in &cue.words {
                w.text.hash(&mut hasher);
            }
        }
    }
    memo("lane-captions", (hasher.finish(), t.dark), || {
        let mut lane = el()
            .key("lane-captions")
            .w(lane_w)
            .h(TRACK_H_CAPTIONS)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline);
        let Some(cues) = cues else {
            return lane;
        };

        // An hour of talk has thousands: only those in view are drawn.
        for cue in cues.iter() {
            let x = frame_to_x(cue.start as f64, scroll, ppf);
            let w = ((cue.end - cue.start).max(1) as f64 * ppf).max(18.0) as f32;
            if x + w < from {
                continue;
            }
            if x > to {
                break;
            }
            let line = cue.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            lane = lane.child(
                el().key(format!("cue-{}", cue.start))
                    .absolute(x, 3.0)
                    .w(w)
                    .h(TRACK_H_CAPTIONS - 6.0)
                    .px(5.0)
                    .radius(4.0)
                    .fill(t.surface_clip_caption)
                    .border(1.0, t.border_hairline)
                    .center_y()
                    .child(text(line).font(TextStyle::new(9.5, 400.0)).color(t.text_secondary).truncate()),
            );
        }
        lane
    })
}

fn active_drop_placement(s: &AppState) -> Option<&DropPlacement> {
    match &s.timeline_drag {
        TimelineDrag::AddAsset { placement, .. } | TimelineDrag::MoveClip { placement, .. } | TimelineDrag::AddLook { placement, .. } => {
            placement.as_ref()
        }
        _ => None,
    }
}

fn lane_drop_highlight(s: &AppState, track_id: &str, t: GenshortsTokens) -> (Color, Option<Color>) {
    if let Some(fp) = &s.file_drop_preview
        && fp.track_id == track_id
    {
        return if fp.accepted {
            (Color::srgba(0x4f8cff1e), Some(t.accent))
        } else {
            (Color::srgba(0xe5484d22), Some(Color::srgba(0xe5484daa)))
        };
    }
    let Some(p) = active_drop_placement(s) else {
        return (Color::TRANSPARENT, None);
    };
    match p {
        DropPlacement::InsertLine { track_id: tid, .. } if tid == track_id => {
            (Color::srgba(0x4f8cff1e), Some(t.accent))
        }
        DropPlacement::GhostClip {
            hovered_track,
            effective_track,
            ..
        } => {
            if effective_track.as_deref() == Some(track_id) {
                (Color::srgba(0x4f8cff1e), Some(t.accent))
            } else if hovered_track == track_id && effective_track.as_deref() != Some(track_id) {
                (Color::srgba(0xf5c45114), Some(Color::srgba(0xf5c45177)))
            } else {
                (Color::TRANSPARENT, None)
            }
        }
        DropPlacement::Refused { track_id: tid, .. } if tid == track_id => {
            (Color::srgba(0xe5484d22), Some(Color::srgba(0xe5484daa)))
        }
        _ => (Color::TRANSPARENT, None),
    }
}

fn track_y_span(project: &Project, track_id: &str) -> Option<(f32, f32)> {
    let mut y = RULER_H;
    for tr in &project.tracks {
        let h = track_height(tr.kind);
        if tr.id == track_id {
            return Some((y, h));
        }
        y += h;
    }
    None
}

fn track_at_lanes_y(project: &Project, y: f32) -> Option<String> {
    if y < RULER_H {
        return None;
    }
    let mut cursor = RULER_H;
    for tr in &project.tracks {
        let h = track_height(tr.kind);
        if y < cursor + h {
            return Some(tr.id.clone());
        }
        cursor += h;
    }
    None
}

fn want_track_kind(kind: AssetKind) -> TrackKind {
    match kind {
        AssetKind::Audio => TrackKind::Audio,
        AssetKind::Video | AssetKind::Image => TrackKind::Video,
    }
}

fn path_track_kind(path: &Path) -> Option<TrackKind> {
    let ext = jobs::ending(path);
    if jobs::is_sound(&ext) { Some(TrackKind::Audio) } else { jobs::is_picture(&ext).then_some(TrackKind::Video) }
}

fn asset_duration_frames(project: &Project, asset: &Asset) -> Frame {
    let fps = f64::from(project.canvas.fps.max(1));
    if asset.kind == AssetKind::Image {
        (3.0 * fps).round().max(1.0) as Frame
    } else {
        let max_f = ((asset.duration * fps) + 1e-9).floor() as Frame;
        let desired = (asset.duration * fps).round() as Frame;
        desired.clamp(1, max_f.max(1))
    }
}

fn has_collision(track: &Track, start: Frame, duration: Frame, ignore_clip: Option<&str>) -> bool {
    let end = start + duration;
    track
        .clips
        .iter()
        .any(|c| ignore_clip.is_none_or(|id| c.id != id) && start < c.end() && end > c.start)
}

fn compute_asset_placement(
    st: &mut AppState,
    kind: AssetKind,
    duration: Frame,
    name: &str,
    hovered_track_id: &str,
    raw_frame: Frame,
) -> DropPlacement {
    let want_kind = want_track_kind(kind);
    let Some(track_info) = st
        .history
        .project()
        .track(hovered_track_id)
        .map(|tr| (tr.kind, tr.locked, tr.clips.last().map_or(0, Clip::end)))
    else {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: hovered_track_id.to_string(),
            frame: None,
            duration: None,
            reason: "No track",
        };
    };
    let (track_kind, track_locked, track_end) = track_info;
    if track_kind != want_kind {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: hovered_track_id.to_string(),
            frame: None,
            duration: None,
            reason: if want_kind == TrackKind::Audio {
                "Audio track only"
            } else {
                "Video track only"
            },
        };
    }
    if track_locked {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: hovered_track_id.to_string(),
            frame: Some(raw_frame.max(0)),
            duration: Some(duration),
            reason: "Track is locked",
        };
    }
    let clamped_raw = raw_frame.max(0);
    let snapped = if st.snap_enabled {
        snap_frame(st, clamped_raw, clamped_raw, "")
    } else {
        st.snap_line_frame = None;
        clamped_raw
    };
    if hovered_track_id == "v1" {
        let insert_at = snapped.clamp(0, track_end);
        if insert_at != snapped {
            st.snap_line_frame = if st.snap_line_frame == Some(snapped) {
                Some(insert_at)
            } else {
                None
            };
        }
        return DropPlacement::InsertLine {
            track_id: "v1".to_string(),
            frame: insert_at,
            duration,
        };
    }
    let p = st.history.project();
    let collides = p
        .track(hovered_track_id)
        .is_some_and(|tr| has_collision(tr, snapped, duration, None));
    if !collides {
        return DropPlacement::GhostClip {
            hovered_track: hovered_track_id.to_string(),
            effective_track: Some(hovered_track_id.to_string()),
            frame: snapped,
            duration,
            label: name.to_string(),
            creates_track: false,
        };
    }
    // Mirror `apply_add_clip`: pick the first unlocked non-v1 track of matching kind with no collision.
    let free_id = p
        .tracks
        .iter()
        .find(|tr| {
            tr.kind == want_kind
                && !tr.locked
                && !(want_kind == TrackKind::Video && tr.id == "v1")
                && !has_collision(tr, snapped, duration, None)
        })
        .map(|tr| tr.id.clone());
    DropPlacement::GhostClip {
        hovered_track: hovered_track_id.to_string(),
        creates_track: free_id.is_none(),
        effective_track: free_id,
        frame: snapped,
        duration,
        label: name.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_clip_move_placement(
    st: &mut AppState,
    clip_id: &str,
    origin_track: &str,
    origin_start: Frame,
    kind: TrackKind,
    duration: Frame,
    label: &str,
    dst_track_id: &str,
    raw_start: Frame,
) -> DropPlacement {
    let src_locked = st
        .history
        .project()
        .track(origin_track)
        .is_some_and(|tr| tr.locked);
    if src_locked {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: dst_track_id.to_string(),
            frame: None,
            duration: None,
            reason: "Track is locked",
        };
    }
    let Some((dst_kind, dst_locked)) = st
        .history
        .project()
        .track(dst_track_id)
        .map(|tr| (tr.kind, tr.locked))
    else {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: dst_track_id.to_string(),
            frame: None,
            duration: None,
            reason: "No track",
        };
    };
    if dst_kind != kind {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: dst_track_id.to_string(),
            frame: None,
            duration: None,
            reason: match kind {
                TrackKind::Video => "Video track only",
                TrackKind::Audio => "Audio track only",
                TrackKind::Text => "Text track only",
            },
        };
    }
    if dst_locked {
        st.snap_line_frame = None;
        return DropPlacement::Refused {
            track_id: dst_track_id.to_string(),
            frame: Some(raw_start.max(0)),
            duration: Some(duration),
            reason: "Track is locked",
        };
    }
    let clamped_raw = raw_start.max(0);
    let snapped = if st.snap_enabled {
        snap_frame(st, clamped_raw, origin_start, clip_id)
    } else {
        st.snap_line_frame = None;
        clamped_raw
    };
    if dst_track_id == "v1" {
        let insert_frame = {
            let Some(v1) = st.history.project().track("v1") else {
                return DropPlacement::Refused {
                    track_id: dst_track_id.to_string(),
                    frame: None,
                    duration: None,
                    reason: "No track",
                };
            };
            let mut cursor = 0 as Frame;
            let mut packed = Vec::with_capacity(v1.clips.len());
            for c in &v1.clips {
                if c.id == clip_id {
                    continue;
                }
                packed.push((cursor, c.duration));
                cursor += c.duration;
            }
            let idx = packed
                .iter()
                .position(|(s, d)| s + d / 2 >= snapped)
                .unwrap_or(packed.len());
            if idx < packed.len() {
                packed[idx].0
            } else {
                cursor
            }
        };
        return DropPlacement::InsertLine {
            track_id: "v1".to_string(),
            frame: insert_frame,
            duration,
        };
    }
    let ignore = (origin_track == dst_track_id).then_some(clip_id);
    let collides = st
        .history
        .project()
        .track(dst_track_id)
        .is_some_and(|tr| has_collision(tr, snapped, duration, ignore));
    if collides {
        return DropPlacement::Refused {
            track_id: dst_track_id.to_string(),
            frame: Some(snapped),
            duration: Some(duration),
            reason: "Occupied",
        };
    }
    DropPlacement::GhostClip {
        hovered_track: dst_track_id.to_string(),
        effective_track: Some(dst_track_id.to_string()),
        frame: snapped,
        duration,
        label: label.to_string(),
        creates_track: false,
    }
}

fn handle_lanes_stack_payload_hover(st: &mut AppState, hover: &PayloadHover, tx: &mut Tx) {
    if hover.left() {
        // Don't clear placement if another lane already claimed hover.
        if let Some(p) = active_drop_placement(st) {
            let clear = matches!(p, DropPlacement::Refused { .. });
            if clear {
                set_drag_placement(st, None);
                st.snap_line_frame = None;
                tx.instant();
            }
        }
        return;
    }
    let Some(pt) = hover.point() else {
        return;
    };
    let Some(tid) = track_at_lanes_y(st.history.project(), pt.y) else {
        set_drag_placement(st, None);
        st.snap_line_frame = None;
        tx.instant();
        return;
    };
    update_placement_for_payload(st, &tid, hover.payload(), pt.x, tx);
}

fn handle_lane_payload_hover(
    st: &mut AppState,
    track_id: &str,
    hover: &PayloadHover,
    tx: &mut Tx,
) {
    if hover.left() {
        let matches_lane = active_drop_placement(st).is_some_and(|p| match p {
            DropPlacement::InsertLine { track_id: tid, .. } => tid == track_id,
            DropPlacement::GhostClip { hovered_track, .. } => hovered_track == track_id,
            DropPlacement::Refused { track_id: tid, .. } => tid == track_id,
            DropPlacement::Onto { clip, .. } => st.history.project().clip(clip).is_some_and(|(tr, _)| tr.id == track_id),
        });
        if matches_lane {
            set_drag_placement(st, None);
            st.snap_line_frame = None;
            tx.instant();
        }
        return;
    }
    let Some(pt) = hover.point() else {
        return;
    };
    update_placement_for_payload(st, track_id, hover.payload(), pt.x, tx);
}

fn update_placement_for_payload(
    st: &mut AppState,
    track_id: &str,
    payload: &DragPayload,
    local_x: f32,
    tx: &mut Tx,
) {
    let Some(dp) = payload.downcast_ref::<TimelineDragPayload>() else {
        return;
    };
    let prev_snap = st.snap_line_frame;
    let placement = match dp {
        TimelineDragPayload::Look(look) => {
            let frame = x_to_frame(local_x, st.scroll_frame, st.zoom_ppf);
            match st.look_target(*look, track_id, frame) {
                Ok(clip) => DropPlacement::Onto { clip, look: *look },
                Err(reason) => DropPlacement::Refused { track_id: track_id.into(), frame: None, duration: None, reason },
            }
        }
        TimelineDragPayload::Asset {
            kind,
            duration,
            name,
            ..
        } => {
            let raw = x_to_frame(local_x, st.scroll_frame, st.zoom_ppf);
            compute_asset_placement(st, *kind, *duration, name, track_id, raw)
        }
        TimelineDragPayload::Clip {
            clip_id,
            origin_track,
            origin_start,
            kind,
            duration,
            label,
        } => {
            let grab_px = match &st.timeline_drag {
                TimelineDrag::MoveClip { grab_offset_px, .. } => *grab_offset_px,
                _ => 0.0,
            };
            let raw = x_to_frame(local_x - grab_px, st.scroll_frame, st.zoom_ppf);
            compute_clip_move_placement(
                st,
                clip_id,
                origin_track,
                *origin_start,
                *kind,
                *duration,
                label,
                track_id,
                raw,
            )
        }
    };
    let changed = active_drop_placement(st) != Some(&placement) || st.snap_line_frame != prev_snap;
    if changed {
        set_drag_placement(st, Some(placement));
        tx.instant();
    } else {
        tx.live_only();
    }
}

fn set_drag_placement(st: &mut AppState, next: Option<DropPlacement>) {
    match &mut st.timeline_drag {
        TimelineDrag::AddAsset { placement, .. } | TimelineDrag::MoveClip { placement, .. } | TimelineDrag::AddLook { placement, .. } => {
            *placement = next;
        }
        _ => {}
    }
}

fn commit_timeline_drop(
    st: &mut AppState,
    track_id: &str,
    payload: &DragPayload,
    point: rune::PointerEvent,
    tx: &mut Tx,
) {
    let Some(dp) = payload.downcast_ref::<TimelineDragPayload>() else {
        st.cancel_timeline_drag();
        return;
    };
    match dp {
        TimelineDragPayload::Look(look) => {
            let frame = x_to_frame(point.x, st.scroll_frame, st.zoom_ppf);
            let target = st.look_target(*look, track_id, frame);
            st.cancel_timeline_drag();
            match target {
                Ok(clip) => st.give_look(*look, &clip),
                Err(why) => st.push_toast(why, false),
            }
            tx.instant();
        }
        TimelineDragPayload::Asset {
            asset_id,
            kind,
            duration,
            name,
        } => {
            let raw = x_to_frame(point.x, st.scroll_frame, st.zoom_ppf);
            let placement = compute_asset_placement(st, *kind, *duration, name, track_id, raw);
            st.cancel_timeline_drag();
            let at = match placement {
                DropPlacement::InsertLine { frame, .. }
                | DropPlacement::GhostClip { frame, .. } => frame,
                DropPlacement::Refused { .. } | DropPlacement::Onto { .. } => {
                    tx.instant();
                    return;
                }
            };
            if let Ok(outcomes) = st.apply_edit(
                "Add clip",
                &[EditCommand::AddClip {
                    asset: asset_id.clone(),
                    track: Some(track_id.to_string()),
                    at: Some(at),
                    source_in: 0.0,
                    source_out: None,
                    fit: None,
                }],
            ) && let Some(new_id) = outcomes.first().and_then(|o| o.created.first()).cloned()
            {
                st.select_clip(new_id, false);
            }
            tx.instant();
        }
        TimelineDragPayload::Clip {
            clip_id,
            origin_track,
            origin_start,
            kind,
            duration,
            label,
        } => {
            let grab_px = match &st.timeline_drag {
                TimelineDrag::MoveClip { grab_offset_px, .. } => *grab_offset_px,
                _ => 0.0,
            };
            let raw = x_to_frame(point.x - grab_px, st.scroll_frame, st.zoom_ppf);
            let placement = compute_clip_move_placement(
                st,
                clip_id,
                origin_track,
                *origin_start,
                *kind,
                *duration,
                label,
                track_id,
                raw,
            );
            let snapped_start = if st.snap_enabled {
                snap_frame(st, raw.max(0), *origin_start, clip_id)
            } else {
                raw.max(0)
            };
            st.cancel_timeline_drag();
            if matches!(placement, DropPlacement::Refused { .. }) {
                tx.instant();
                return;
            }
            // Skip no-op drops so undo history stays clean.
            let same_spot = if track_id == "v1" && origin_track == "v1" {
                v1_packed_order_unchanged(st.history.project(), clip_id, snapped_start)
            } else {
                origin_track == track_id && snapped_start == *origin_start
            };
            if !same_spot {
                let _ = st.apply_edit(
                    "Move clip",
                    &[EditCommand::MoveClip {
                        clip: clip_id.clone(),
                        start: snapped_start,
                        track: Some(track_id.to_string()),
                    }],
                );
            }
            tx.instant();
        }
    }
}

fn v1_packed_order_unchanged(project: &Project, clip_id: &str, start: Frame) -> bool {
    let Some(v1) = project.track("v1") else {
        return false;
    };
    let Some(orig_idx) = v1.clips.iter().position(|c| c.id == clip_id) else {
        return false;
    };
    let mut cursor = 0 as Frame;
    let mut packed = Vec::with_capacity(v1.clips.len());
    for c in &v1.clips {
        if c.id == clip_id {
            continue;
        }
        packed.push((cursor, c.duration));
        cursor += c.duration;
    }
    let insert_idx = packed
        .iter()
        .position(|(s, d)| s + d / 2 >= start)
        .unwrap_or(packed.len());
    insert_idx == orig_idx
}

fn render_drop_overlays(s: &AppState, mut lanes_col: El, t: GenshortsTokens) -> El {
    let p = s.history.project();
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let fps = p.canvas.fps.max(1);

    // Finder file drop indicator on lane
    if let Some(fp) = &s.file_drop_preview
        && let Some((lane_y, lane_h)) = track_y_span(p, &fp.track_id)
    {
        let fx = frame_to_x(fp.frame as f64, scroll, ppf).max(0.0);
        let bar_color = if fp.accepted {
            t.accent
        } else {
            Color::srgba(0xe5484dff)
        };
        lanes_col = lanes_col.child(
            el().key("tl-file-drop-line")
                .absolute(fx - 1.25, lane_y)
                .w(2.5)
                .h(lane_h)
                .fill(bar_color)
                .a11y_hidden()
                .child(
                    el().absolute(-2.5, -2.0)
                        .size(7.5, 7.5)
                        .radius(2.0)
                        .fill(bar_color),
                ),
        );
    }

    if let Some(placement) = active_drop_placement(s) {
        match placement {
            DropPlacement::Onto { clip, look } => {
                if let Some((track, clip)) = p.clip(clip)
                    && let Some((lane_y, lane_h)) = track_y_span(p, &track.id)
                {
                    let x = frame_to_x(clip.start as f64, scroll, ppf);
                    let (x, w) = match look {
                        // A little over the cut on each side.
                        Look::Transition(_) => (x - 16.0, 32.0),
                        Look::Effect(_) => (x, (clip.duration as f64 * ppf).max(12.0) as f32),
                    };
                    lanes_col = lanes_col.child(
                        el().key("tl-drop-onto")
                            .absolute(x, lane_y + 2.0)
                            .w(w)
                            .h(lane_h - 4.0)
                            .radius(5.0)
                            .center()
                            .fill(Color::srgba(0x4f8cff88))
                            .border(2.0, t.accent)
                            .a11y_hidden()
                            .child(icon(look_icon(*look), 13.0).color(Color::WHITE)),
                    );
                }
            }
            DropPlacement::InsertLine {
                track_id,
                frame,
                duration,
            } => {
                if let Some((lane_y, lane_h)) = track_y_span(p, track_id) {
                    let ix = frame_to_x(*frame as f64, scroll, ppf).max(0.0);
                    let dur_lbl = format!("+{}", format_secs(*duration as f64 / f64::from(fps)));
                    lanes_col = lanes_col.child(
                        el().key("tl-drop-insert-line")
                            .absolute(ix - 1.5, lane_y)
                            .w(3.0)
                            .h(lane_h)
                            .radius(1.5)
                            .fill(t.accent)
                            .a11y_hidden()
                            .child(
                                el().absolute(-2.5, -3.0)
                                    .size(8.0, 8.0)
                                    .radius(2.0)
                                    .fill(t.accent),
                            )
                            .child(
                                el().absolute(-2.5, lane_h - 5.0)
                                    .size(8.0, 8.0)
                                    .radius(2.0)
                                    .fill(t.accent),
                            )
                            .child(
                                row()
                                    .absolute(7.0, 3.0)
                                    .h(16.0)
                                    .px(5.0)
                                    .radius(4.0)
                                    .center_y()
                                    .fill(t.accent)
                                    .child(
                                        text(dur_lbl)
                                            .font(mono_style(9.0))
                                            .color(Color::WHITE),
                                    ),
                            ),
                    );
                }
            }
            DropPlacement::GhostClip {
                hovered_track,
                effective_track,
                frame,
                duration,
                label,
                creates_track,
            } => {
                let target_tid = effective_track.as_deref().unwrap_or(hovered_track.as_str());
                if let Some((lane_y, lane_h)) = track_y_span(p, target_tid) {
                    let gx = frame_to_x(*frame as f64, scroll, ppf).max(0.0);
                    let gw = ((*duration as f64) * ppf).max(20.0) as f32;
                    let kind = p
                        .track(target_tid)
                        .map_or(TrackKind::Video, |tr| tr.kind);
                    let base_fill = match kind {
                        TrackKind::Audio => Color::srgba(0x2d6b5666),
                        TrackKind::Text => Color::srgba(0x7c5ca666),
                        TrackKind::Video => Color::srgba(0x4f8cff44),
                    };
                    let dur_lbl = format_secs(*duration as f64 / f64::from(fps));
                    let mut ghost = row()
                        .key("tl-drop-ghost")
                        .absolute(gx, lane_y + 3.0)
                        .w(gw)
                        .h(lane_h - 6.0)
                        .px(6.0)
                        .gap(6.0)
                        .radius(5.0)
                        .center_y()
                        .justify_between()
                        .fill(base_fill)
                        .border(1.5, t.accent)
                        .border_dash(4.0, 3.0)
                        .a11y_hidden()
                        .child(
                            text(label.clone())
                                .font(TextStyle::new(10.0, 600.0).lh(11.0))
                                .color(Color::WHITE)
                                .truncate(),
                        );
                    if *creates_track {
                        ghost = ghost.child(
                            row()
                                .h(16.0)
                                .px(5.0)
                                .radius(4.0)
                                .center_y()
                                .fill(Color::srgba(0x00000088))
                                .child(
                                    text("+ New track")
                                        .font(TextStyle::new(9.0, 600.0))
                                        .color(t.accent_text),
                                ),
                        );
                    } else {
                        ghost = ghost.child(
                            text(dur_lbl)
                                .font(mono_style(9.0))
                                .color(Color::srgba(0xffffffcc)),
                        );
                    }
                    lanes_col = lanes_col.child(ghost);
                }
            }
            DropPlacement::Refused {
                track_id,
                frame,
                duration,
                reason,
            } => {
                if let Some((lane_y, lane_h)) = track_y_span(p, track_id) {
                    let red = Color::srgba(0xe5484dff);
                    if let (Some(f), Some(d)) = (frame, duration) {
                        let gx = frame_to_x(*f as f64, scroll, ppf).max(0.0);
                        let gw = ((*d as f64) * ppf).max(48.0) as f32;
                        lanes_col = lanes_col.child(
                            row()
                                .key("tl-drop-refused")
                                .absolute(gx, lane_y + 3.0)
                                .w(gw)
                                .h(lane_h - 6.0)
                                .px(6.0)
                                .radius(5.0)
                                .center_y()
                                .fill(Color::srgba(0xe5484d2a))
                                .border(1.5, red)
                                .border_dash(4.0, 3.0)
                                .a11y_hidden()
                                .child(
                                    text(*reason)
                                        .font(TextStyle::new(9.5, 600.0))
                                        .color(Color::srgba(0xffb4b7ff))
                                        .truncate(),
                                ),
                        );
                    } else {
                        lanes_col = lanes_col.child(
                            row()
                                .key("tl-drop-refused")
                                .absolute(10.0, lane_y + (lane_h - 18.0) * 0.5)
                                .h(18.0)
                                .px(7.0)
                                .gap(4.0)
                                .radius(4.0)
                                .center_y()
                                .fill(Color::srgba(0x3a1416ee))
                                .border(1.0, red)
                                .a11y_hidden()
                                .child(icon(&icons::CLOSE, 9.5).color(Color::srgba(0xffb4b7ff)))
                                .child(
                                    text(*reason)
                                        .font(TextStyle::new(9.5, 600.0))
                                        .color(Color::srgba(0xffd0d2ff)),
                                ),
                        );
                    }
                }
            }
        }
    }

    // In headless scene mode, also render the floating preview pill at `preview_pos`.
    if s.scene_mode {
        match &s.timeline_drag {
            TimelineDrag::AddAsset {
                asset_id,
                kind,
                duration,
                name,
                preview_pos: Some([px, py]),
                ..
            } => {
                let dur_lbl = if *kind == AssetKind::Image {
                    "IMG".to_string()
                } else {
                    format_secs(*duration as f64 / f64::from(fps))
                };
                lanes_col = lanes_col.child(
                    el().key("tl-scene-drag-preview")
                        .absolute(*px, *py)
                        .a11y_hidden()
                        .child(drag_preview_asset_el(s, asset_id, *kind, name, &dur_lbl, t)),
                );
            }
            TimelineDrag::MoveClip {
                kind,
                duration,
                label,
                preview_pos: Some([px, py]),
                ..
            } => {
                let dur_lbl = format_secs(*duration as f64 / f64::from(fps));
                lanes_col = lanes_col.child(
                    el().key("tl-scene-drag-preview")
                        .absolute(*px, *py)
                        .a11y_hidden()
                        .child(drag_preview_clip_el(*kind, label, &dur_lbl, t)),
                );
            }
            _ => {}
        }
    }

    // Rubber-band selection box when dragging across an empty part of the timeline.
    if let Some(b) = &s.box_select
        && b.active
    {
        let x0 = b.start[0].min(b.current[0]).max(0.0);
        let y0 = b.start[1].min(b.current[1]).max(RULER_H);
        let x1 = b.start[0].max(b.current[0]);
        let y1 = b.start[1].max(b.current[1]);
        let w = (x1 - x0).max(2.0);
        let h = (y1 - y0).max(2.0);
        lanes_col = lanes_col.child(
            el().key("tl-box-select")
                .absolute(x0, y0)
                .w(w)
                .h(h)
                .radius(3.0)
                .fill(t.accent_soft)
                .border(1.0, t.accent)
                .a11y_hidden(),
        );
    }

    lanes_col
}

fn handle_box_select(st: &mut AppState, drag: Drag, tx: &mut Tx) {
    match drag.phase {
        Phase::Down => {
            // What was typed belongs to the title selected until now.
            st.sync_title();
            let additive = drag.press_mods.shift;
            st.box_select = Some(BoxSelect {
                start: [drag.start_x, drag.start_y],
                current: [drag.x, drag.y],
                base: st.selected_clips.clone(),
                additive,
                active: false,
            });
        }
        Phase::Move => {
            let Some(mut b) = st.box_select.take() else { return };
            let moved = (drag.x - b.start[0]).hypot(drag.y - b.start[1]) >= 4.0;
            if moved && !b.active {
                b.active = true;
                // Delete is for the clips now, and typing a title starts a new undo step.
                st.selected_word_range = None;
                st.title_revision = None;
            }
            b.current = [drag.x, drag.y];
            if b.active {
                let touched = compute_box_selected_clips(
                    st.shown(),
                    st.scroll_frame,
                    st.zoom_ppf,
                    b.start,
                    b.current,
                );
                let mut next = if b.additive { b.base.clone() } else { Vec::new() };
                for id in touched {
                    if !next.contains(&id) {
                        next.push(id);
                    }
                }
                if st.selected_clips != next {
                    st.selected_clips = next;
                }
                tx.instant();
            }
            st.box_select = Some(b);
        }
        Phase::Up => {
            if let Some(b) = st.box_select.take()
                && b.active
                && (drag.escaped || drag.cancelled)
            {
                st.selected_clips = b.base;
            }
            tx.instant();
        }
    }
}

/// Returns every clip touched by the rectangle between `start` and `current` in `tl-lanes-stack`
/// coordinates. Uses `partition_point` per track so it stays fast with hundreds of clips.
pub(crate) fn compute_box_selected_clips(
    project: &Project,
    scroll_frame: f64,
    ppf: f64,
    start: [f32; 2],
    current: [f32; 2],
) -> Vec<genshorts_core::Id> {
    let x0 = start[0].min(current[0]);
    let x1 = start[0].max(current[0]);
    let y0 = start[1].min(current[1]);
    let y1 = start[1].max(current[1]);
    let max_frame = x_to_frame(x1, scroll_frame, ppf).saturating_add(1);
    let mut out = Vec::new();
    let mut lane_y = RULER_H;
    for track in &project.tracks {
        let h = track_height(track.kind);
        let lane_bottom = lane_y + h;
        let clip_top = lane_y + 3.0;
        let clip_bottom = lane_bottom - 3.0;
        lane_y = lane_bottom;
        if clip_bottom < y0 || clip_top > y1 {
            continue;
        }
        let end_idx = track.clips.partition_point(|c| c.start <= max_frame);
        for clip in &track.clips[..end_idx] {
            let cx0 = frame_to_x(clip.start as f64, scroll_frame, ppf);
            let cw = ((clip.duration as f64) * ppf).max(12.0) as f32;
            let cx1 = cx0 + cw;
            if cx1 >= x0 && cx0 <= x1 {
                out.push(clip.id.clone());
            }
        }
    }
    out
}

fn drag_preview_asset_el(
    s: &AppState,
    asset_id: &str,
    kind: AssetKind,
    name: &str,
    dur_text: &str,
    t: GenshortsTokens,
) -> El {
    let thumb = if let Some(px) = s.asset_posters.get(asset_id) {
        el().size(34.0, 22.0)
            .radius(3.0)
            .clip_rounded(3.0)
            .pixels_fit(px, SurfaceFit::Fill)
    } else {
        el().size(24.0, 22.0)
            .radius(3.0)
            .fill(Color::srgba(0xffffff14))
            .center()
            .child(
                icon(
                    match kind {
                        AssetKind::Audio => &icons::MUSIC,
                        AssetKind::Image => &icons::IMAGE,
                        AssetKind::Video => &icons::FILM,
                    },
                    11.0,
                )
                .color(t.accent_text),
            )
    };
    row()
        .h(30.0)
        .pl(4.0)
        .pr(9.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(Color::srgba(0x18191df0))
        .border(1.0, t.accent)
        .box_shadow(Shadow {
            x: 0.0,
            y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: Color::srgba(0x00000088),
            inset: false,
        })
        .child(thumb)
        .child(
            text(name.to_string())
                .font(TextStyle::new(11.0, 500.0).lh(12.0))
                .color(Color::WHITE)
                .truncate(),
        )
        .child(
            el().pl(2.0).child(
                text(dur_text.to_string())
                    .font(mono_style(9.5))
                    .color(Color::srgba(0xffffffaa)),
            ),
        )
}

fn drag_preview_clip_el(kind: TrackKind, label: &str, dur_text: &str, t: GenshortsTokens) -> El {
    let kind_icon = match kind {
        TrackKind::Video => &icons::FILM,
        TrackKind::Audio => &icons::MUSIC,
        TrackKind::Text => &icons::TYPE_T,
    };
    row()
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(Color::srgba(0x18191df0))
        .border(1.0, t.accent)
        .box_shadow(Shadow {
            x: 0.0,
            y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: Color::srgba(0x00000088),
            inset: false,
        })
        .child(icon(kind_icon, 11.0).color(t.accent_text))
        .child(
            text(label.to_string())
                .font(TextStyle::new(10.5, 500.0).lh(11.0))
                .color(Color::WHITE)
                .truncate(),
        )
        .child(
            text(dur_text.to_string())
                .font(mono_style(9.5))
                .color(Color::srgba(0xffffffaa)),
        )
}

fn handle_trim_head(st: &mut AppState, clip_id: &str, origin_start: Frame, origin_end: Frame, drag: Drag, tx: &mut Tx) {
    let story = on_story(st, clip_id);
    let mut start = origin_start + (f64::from(drag.dx) / st.zoom_ppf).round() as Frame;
    if st.snap_enabled && drag.phase == Phase::Move {
        start = snap_frame(st, start, origin_start, clip_id);
    } else if let Some(line) = st.snap_line_frame {
        start = line;
    }
    // Only the story can give back what was cut before its first frame: it moves right for it.
    let first = if story { origin_start - 100_000 } else { 0 };
    let start = start.clamp(first, origin_end - shortest(origin_end - origin_start));
    let command = EditCommand::Trim { clip: clip_id.into(), start: Some(start), end: None, ripple: story };
    let id = clip_id.to_string();
    finish_or_try(st, clip_id, "Trim clip start", command, start != origin_start, drag, move |p| p.clip(&id).map(|(_, c)| c.start));
    tx.instant();
}

fn handle_trim_tail(st: &mut AppState, clip_id: &str, origin_end: Frame, drag: Drag, tx: &mut Tx) {
    let story = on_story(st, clip_id);
    let mut end = origin_end + (f64::from(drag.dx) / st.zoom_ppf).round() as Frame;
    if st.snap_enabled && drag.phase == Phase::Move {
        end = snap_frame(st, end, origin_end, clip_id);
    } else if let Some(line) = st.snap_line_frame {
        end = line;
    }
    let Some((_, clip)) = st.history.project().clip(clip_id) else {
        if drag.phase == Phase::Up {
            st.set_active_clip(None);
        }
        return;
    };
    let end = end.max(clip.start + shortest(clip.duration));
    let command = EditCommand::Trim { clip: clip_id.into(), start: None, end: Some(end), ripple: story };
    let id = clip_id.to_string();
    finish_or_try(st, clip_id, "Trim clip end", command, end != origin_end, drag, move |p| p.clip(&id).map(|(_, c)| (c.end() - 1).max(0)));
    tx.instant();
}

/// How short trimming by hand makes a clip of `duration`: below this it could hardly be grabbed
/// again. One that is shorter already can stay as it is.
fn shortest(duration: Frame) -> Frame {
    duration.clamp(1, 3)
}

/// The story stays without gaps, so what follows a trim there moves with it.
fn on_story(st: &AppState, clip_id: &str) -> bool {
    st.history.project().clip(clip_id).is_some_and(|(track, _)| track.id == "v1")
}

fn snap_frame(st: &mut AppState, raw: Frame, origin: Frame, skip_clip: &str) -> Frame {
    let mut candidates = vec![
        rune_kit::timeline::SnapCandidate {
            frame: 0,
            source: rune_kit::timeline::SnapSource::Grid,
        },
        rune_kit::timeline::SnapCandidate {
            frame: st.playhead,
            source: rune_kit::timeline::SnapSource::Playhead,
        },
    ];
    for t in &st.history.project().tracks {
        for c in &t.clips {
            if c.id != skip_clip {
                candidates.push(rune_kit::timeline::SnapCandidate {
                    frame: c.start,
                    source: rune_kit::timeline::SnapSource::ClipStart(rune_kit::timeline::ClipId::new(&c.id)),
                });
                candidates.push(rune_kit::timeline::SnapCandidate {
                    frame: c.end(),
                    source: rune_kit::timeline::SnapSource::ClipEnd(rune_kit::timeline::ClipId::new(&c.id)),
                });
            }
        }
    }
    if let Some((_delta, hit)) = find_best_snap(&[(raw as f64, origin)], &candidates, st.zoom_ppf, 10.0, false) {
        st.snap_line_frame = Some(hit.frame);
        hit.frame
    } else {
        st.snap_line_frame = None;
        raw
    }
}

fn track_height(kind: TrackKind) -> f32 {
    match kind {
        TrackKind::Video => TRACK_H_VIDEO,
        TrackKind::Audio => TRACK_H_AUDIO,
        TrackKind::Text => TRACK_H_TEXT,
    }
}
