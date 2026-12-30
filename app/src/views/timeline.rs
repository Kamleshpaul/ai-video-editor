//! Bottom resizable dock: media strip (assets + import) and custom painted NLE timeline reusing
//! `rune_kit::timeline` math (ruler ticks, frame/x mapping, snapping, timecode).

use crate::state::{AppState, ContextMenuKind, ContextMenuState, TimelineDrag, format_secs};
use crate::theme::{RushesTokens, icons, mono_style};
use rune::{Color, Cx, Drag, El, Phase, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::timeline::{compute_ruler_ticks, find_best_snap, frame_to_x, x_to_frame};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Slider};
use rushes_core::{AssetKind, Clip, ClipContent, EditCommand, Frame, Track, TrackKind};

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
    t: RushesTokens,
    height: f32,
) -> El {
    let lanes_w = cx
        .layout_size("timeline-lanes-viewport")
        .map_or(900.0, |[w, _]| w.max(200.0));

    // Ensure `timeline-dock` fits cleanly even on compact heights (1000x640).
    let compact_h = height < 246.0;
    let strip = if compact_h { el() } else { media_strip(s, k, t) };
    let toolbar = timeline_toolbar(s, k, t, compact_h);
    let body = timeline_body(s, k, t, lanes_w);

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

fn media_strip(s: &AppState, k: &Kit, t: RushesTokens) -> El {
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
        .on_press(|_: &mut AppState, tx: &mut Tx| {
            crate::keys::open_import_dialog(tx);
        })
        .child(icon(&icons::PLUS, 12.0).color(t.text_primary))
        .child(text("Import").font(k.ty.ui_compact).color(t.text_primary));

    let mut items = row().gap(6.0).center_y().grow(1.0).min_w(0.0).scroll_x();
    for asset in &p.assets {
        let aid = asset.id.clone();
        let kind = asset.kind;
        let poster = s.asset_posters.get(&asset.id);
        let dur_text = if kind == AssetKind::Image {
            "IMG".to_string()
        } else {
            format_secs(asset.duration)
        };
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
                .border(1.0, t.border_hairline)
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    let track = if kind == AssetKind::Audio { "a1" } else { "v1" };
                    let _ = st.apply_edit(
                        "Add clip",
                        &[EditCommand::AddClip {
                            asset: aid.clone(),
                            track: Some(track.into()),
                            at: None,
                            source_in: 0.0,
                            source_out: None,
                            fit: None,
                        }],
                    );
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
        .child(el().w(1.0).h(22.0).fill(t.border_hairline))
        .child(items)
}

fn timeline_toolbar(s: &AppState, k: &Kit, t: RushesTokens, compact_h: bool) -> El {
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
        .on_press(|st: &mut AppState| {
            let at = st.playhead;
            let _ = st.apply_edit(
                "Add title",
                &[EditCommand::AddText {
                    text: "Title".into(),
                    at,
                    duration: 90,
                    track: Some("t1".into()),
                    style: None,
                }],
            );
        })
        .child(icon(&icons::TYPE_T, 12.0).color(t.text_secondary))
        .child(text("Title").font(k.ty.small).color(t.text_primary));

    let zoom_out = IconButton::new(&icons::MINUS)
        .label("Zoom out")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState| st.zoom_by(0.8))
        .build(k)
        .key("tl-zoom-out");
    let zoom_in = IconButton::new(&icons::PLUS)
        .label("Zoom in")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState| st.zoom_by(1.25))
        .build(k)
        .key("tl-zoom-in");
    let fit_btn = IconButton::new(&icons::FIT)
        .label("Fit timeline")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .on_press(|st: &mut AppState| st.zoom_fit())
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
                    .on_press(|_: &mut AppState, tx: &mut Tx| {
                        crate::keys::open_import_dialog(tx);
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
                .gap(6.0)
                .center_y()
                .child(zoom_out)
                .child(
                    el().w(84.0).child(
                        Slider::new("tl-zoom-slider", s.zoom_ppf as f32)
                            .label("Timeline zoom")
                            .hide_label()
                            .range(0.3..=8.0)
                            .fill()
                            .on_change(|st: &mut AppState, v: f32, _| {
                                st.zoom_ppf = (v as f64).clamp(0.15, 24.0);
                            })
                            .build(k),
                    ),
                )
                .child(zoom_in)
                .child(fit_btn),
        )
}

fn timeline_body(s: &AppState, k: &Kit, t: RushesTokens, lanes_w: f32) -> El {
    let p = s.history.project();
    let fps = f64::from(p.canvas.fps.max(1));
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let content_w = ((p.duration().max(450) + 120) as f64 * ppf) as f32;
    let track_area_w = content_w.max(lanes_w);

    // Track headers (left column, fixed)
    let mut headers = col()
        .key("tl-headers")
        .w(HEADER_W)
        .h_full()
        .fill(t.surface_chrome)
        .child(
            // Corner above track headers
            row()
                .w_full()
                .h(RULER_H)
                .px(10.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
                .child(text("TRACKS").font(TextStyle::new(9.5, 600.0).tracking(0.4)).color(t.text_muted)),
        );

    for track in &p.tracks {
        headers = headers.child(track_header(track, k, t));
    }

    // Derived captions lane header
    headers = headers.child(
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
    );

    // Ruler with ticks from rune_kit::timeline::compute_ruler_ticks
    let ticks = compute_ruler_ticks(scroll, ppf, track_area_w, fps);
    let mut ruler = el()
        .key("tl-ruler")
        .w(track_area_w)
        .h(RULER_H)
        .fill(t.surface_chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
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
        let tx_pos = tick.x;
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

    // Track lanes
    let mut lanes_col = col()
        .key("tl-lanes-stack")
        .w(track_area_w)
        .child(ruler);

    for track in &p.tracks {
        lanes_col = lanes_col.child(track_lane(s, track, track_area_w, k, t));
    }
    lanes_col = lanes_col.child(captions_lane(s, track_area_w, t));

    // Playhead vertical line + diamond cap
    let ph_x = frame_to_x(s.playhead as f64, scroll, ppf).max(0.0);
    lanes_col = lanes_col.child(
        el().key("tl-playhead-line")
            .absolute(ph_x, 0.0)
            .w(1.5)
            .h_full()
            .fill(t.playhead)
            .child(
                el().absolute(-4.5, 0.0)
                    .size(10.0, 10.0)
                    .radius(2.0)
                    .fill(t.playhead),
            ),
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
        .key("timeline-lanes-viewport")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.surface_canvas)
        .scroll_x()
        .on_wheel(|st: &mut AppState, ev: rune::WheelEvent, tx: &mut Tx| {
            if ev.mods.cmd {
                let factor = if ev.dy > 0.0 { 1.12 } else { 0.89 };
                st.zoom_by(factor);
                tx.instant();
                return true;
            }
            false
        })
        .on_secondary_press_local(|st: &mut AppState, ev: rune::PointerEvent, _| {
            let frame = x_to_frame(ev.x, st.scroll_frame, st.zoom_ppf);
            st.context_menu = Some(ContextMenuState {
                kind: ContextMenuKind::EmptyTimeline { frame },
                pos: [ev.window_x, ev.window_y],
            });
        })
        .child(lanes_col);

    row()
        .key("tl-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(headers)
        .child(super::v_rule("tl-hdr-rule", t))
        .child(lanes_viewport)
}

fn track_header(track: &Track, k: &Kit, t: RushesTokens) -> El {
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

fn track_lane(s: &AppState, track: &Track, lane_w: f32, _k: &Kit, t: RushesTokens) -> El {
    let h = track_height(track.kind);
    let mut lane = el()
        .key(format!("lane-{}", track.id))
        .w(lane_w)
        .h(h)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline);

    for clip in &track.clips {
        lane = lane.child(clip_view(s, track, clip, h, t));
    }
    lane
}

fn clip_view(s: &AppState, track: &Track, clip: &Clip, lane_h: f32, t: RushesTokens) -> El {
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;
    let x = frame_to_x(clip.start as f64, scroll, ppf);
    let w = ((clip.duration as f64) * ppf).max(12.0) as f32;
    let selected = s.selected_clips.contains(&clip.id);

    let bg = match (&clip.content, track.kind) {
        (ClipContent::Text { .. }, _) => t.surface_clip_text,
        (_, TrackKind::Audio) => t.surface_clip_audio,
        _ => t.surface_clip_video,
    };

    let p = s.history.project();
    let label = match &clip.content {
        ClipContent::Text { text, .. } => text.clone(),
        ClipContent::Media { asset, .. } => p
            .asset(asset)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Clip".into()),
    };

    let mut box_el = el()
        .key(format!("clip-{}", clip.id))
        .absolute(x, 3.0)
        .w(w)
        .h(lane_h - 6.0)
        .radius(5.0)
        .clip_rounded(5.0)
        .fill(bg)
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { t.selection_ring } else { t.border_strong },
        );

    // Video filmstrip thumbnails
    if track.kind == TrackKind::Video
        && let ClipContent::Media { asset, .. } = &clip.content
            && let Some(thumbs) = s.clip_thumbs.get(asset) {
                let mut strip = row().absolute(0.0, 0.0).w_full().h_full();
                let tile_w = 54.0f32;
                let count = (w / tile_w).ceil() as usize;
                for i in 0..count {
                    let idx = (i * thumbs.len().max(1)) / count.max(1);
                    if let Some(Some(px)) = thumbs.get(idx) {
                        strip = strip.child(
                            el().w(tile_w)
                                .h_full()
                                .pixels_fit(px, SurfaceFit::Fill),
                        );
                    }
                }
                box_el = box_el.child(strip);
                // Subtle bottom scrim for readable filename label
                box_el = box_el.child(
                    el().absolute(0.0, 0.0)
                        .w_full()
                        .h_full()
                        .fill(Color::srgba(0x00000028)),
                );
            }

    // Audio waveform bars
    if track.kind == TrackKind::Audio
        && let ClipContent::Media { asset, .. } = &clip.content
            && let Some(peaks) = s.waveforms.get(asset)
                && !peaks.is_empty() {
                    let bar_step = 4.0f32;
                    let count = ((w - 8.0) / bar_step).floor().max(1.0) as usize;
                    let mut bars = row()
                        .absolute(4.0, 12.0)
                        .w(w - 8.0)
                        .h(lane_h - 19.0)
                        .gap(1.5)
                        .center_y();
                    for i in 0..count {
                        let p_idx = (i * peaks.len()) / count.max(1);
                        let amp = peaks.get(p_idx).copied().unwrap_or(0.2);
                        let bh = (amp * (lane_h - 20.0)).max(2.0);
                        bars = bars.child(el().w(2.5).h(bh).radius(1.0).fill(t.waveform_bar));
                    }
                    box_el = box_el.child(bars);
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
                text(label)
                    .font(TextStyle::new(10.0, 500.0).lh(11.0))
                    .color(text_color)
                    .truncate(),
            ),
    );

    // Transition marker pill at head of clip
    if clip.transition.is_some() {
        box_el = box_el.child(
            el().absolute(0.0, 0.0)
                .w(6.0)
                .h_full()
                .fill(t.accent_soft),
        );
    }

    // Interactions: select, move/reorder, trim handles, right-click menu.
    let cid_sel = clip.id.clone();
    let cid_ctx = clip.id.clone();
    let cid_move = clip.id.clone();
    let cid_head = clip.id.clone();
    let cid_tail = clip.id.clone();
    let orig_start = clip.start;
    let orig_end = clip.end();
    let orig_track = track.id.clone();

    box_el = box_el
        .on_press(move |st: &mut AppState| {
            st.select_clip(cid_sel.clone(), false);
        })
        .on_secondary_press_local(move |st: &mut AppState, ev: rune::PointerEvent, _| {
            st.selected_clips = vec![cid_ctx.clone()];
            st.context_menu = Some(ContextMenuState {
                kind: ContextMenuKind::Clip(cid_ctx.clone()),
                pos: [ev.window_x, ev.window_y],
            });
        })
        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            handle_clip_move(st, &cid_move, &orig_track, orig_start, *drag, tx);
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

fn captions_lane(s: &AppState, lane_w: f32, t: RushesTokens) -> El {
    let p = s.history.project();
    let ppf = s.zoom_ppf;
    let scroll = s.scroll_frame;

    let mut lane = el()
        .key("lane-captions")
        .w(lane_w)
        .h(TRACK_H_CAPTIONS)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline);

    if !p.captions.enabled {
        return lane;
    }

    // Derive cue chunks safely (falls back to transcript grouping if core cue helper is still stubbed).
    let cues = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rushes_core::captions::caption_cues(p)
    }))
    .unwrap_or_default();

    if !cues.is_empty() {
        for cue in cues {
            let x = frame_to_x(cue.start as f64, scroll, ppf);
            let w = ((cue.end - cue.start).max(1) as f64 * ppf).max(18.0) as f32;
            let text_line = cue
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            lane = lane.child(
                el().absolute(x, 3.0)
                    .w(w)
                    .h(TRACK_H_CAPTIONS - 6.0)
                    .px(5.0)
                    .radius(4.0)
                    .fill(t.surface_clip_caption)
                    .border(1.0, t.border_hairline)
                    .center_y()
                    .child(
                        text(text_line)
                            .font(TextStyle::new(9.5, 400.0))
                            .color(t.text_secondary)
                            .truncate(),
                    ),
            );
        }
    } else if let Some(talk) = p.assets.iter().find(|a| a.transcript.is_some())
        && let Some(tr) = &talk.transcript {
            for chunk in tr.words.chunks(4) {
                let Some(first) = chunk.first() else { continue };
                let Some(last) = chunk.last() else { continue };
                let sf = p.frames(first.start);
                let ef = p.frames(last.end);
                let x = frame_to_x(sf as f64, scroll, ppf);
                let w = ((ef - sf).max(12) as f64 * ppf).max(24.0) as f32;
                let line = chunk.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                lane = lane.child(
                    el().absolute(x, 3.0)
                        .w(w)
                        .h(TRACK_H_CAPTIONS - 6.0)
                        .px(5.0)
                        .radius(4.0)
                        .fill(t.surface_clip_caption)
                        .border(1.0, t.border_hairline)
                        .center_y()
                        .child(
                            text(line)
                                .font(TextStyle::new(9.5, 400.0))
                                .color(t.text_secondary)
                                .truncate(),
                        ),
                );
            }
        }

    lane
}

fn handle_clip_move(
    st: &mut AppState,
    clip_id: &str,
    origin_track: &str,
    origin_start: Frame,
    drag: Drag,
    tx: &mut Tx,
) {
    match drag.phase {
        Phase::Down => {
            st.timeline_drag = TimelineDrag::MoveClip {
                clip_id: clip_id.to_string(),
                origin_start,
                origin_track: origin_track.to_string(),
                accum_px: 0.0,
            };
        }
        Phase::Move => {
            let delta_f = (drag.dx as f64 / st.zoom_ppf).round() as Frame;
            let raw_start = (origin_start + delta_f).max(0);
            let snapped = if st.snap_enabled {
                snap_frame(st, raw_start, origin_start, clip_id)
            } else {
                st.snap_line_frame = None;
                raw_start
            };
            st.timeline_drag = TimelineDrag::MoveClip {
                clip_id: clip_id.to_string(),
                origin_start: snapped,
                origin_track: origin_track.to_string(),
                accum_px: drag.dx,
            };
            tx.instant();
        }
        Phase::Up => {
            let target = if let TimelineDrag::MoveClip { origin_start: s, .. } = st.timeline_drag {
                s
            } else {
                origin_start
            };
            st.timeline_drag = TimelineDrag::None;
            st.snap_line_frame = None;
            if target != origin_start {
                let _ = st.apply_edit(
                    "Move clip",
                    &[EditCommand::MoveClip {
                        clip: clip_id.to_string(),
                        start: target,
                        track: Some(origin_track.to_string()),
                    }],
                );
            }
        }
    }
}

fn handle_trim_head(
    st: &mut AppState,
    clip_id: &str,
    origin_start: Frame,
    origin_end: Frame,
    drag: Drag,
    tx: &mut Tx,
) {
    if drag.phase == Phase::Up {
        let delta_f = (drag.dx as f64 / st.zoom_ppf).round() as Frame;
        let next_start = (origin_start + delta_f).clamp(0, origin_end - 3);
        st.snap_line_frame = None;
        if next_start != origin_start {
            let _ = st.apply_edit(
                "Trim clip start",
                &[EditCommand::Trim {
                    clip: clip_id.to_string(),
                    start: Some(next_start),
                    end: None,
                    ripple: false,
                }],
            );
        }
    } else if drag.phase == Phase::Move {
        tx.instant();
    }
}

fn handle_trim_tail(
    st: &mut AppState,
    clip_id: &str,
    origin_end: Frame,
    drag: Drag,
    tx: &mut Tx,
) {
    if drag.phase == Phase::Up {
        let delta_f = (drag.dx as f64 / st.zoom_ppf).round() as Frame;
        let next_end = (origin_end + delta_f).max(3);
        st.snap_line_frame = None;
        if next_end != origin_end {
            let _ = st.apply_edit(
                "Trim clip end",
                &[EditCommand::Trim {
                    clip: clip_id.to_string(),
                    start: None,
                    end: Some(next_end),
                    ripple: false,
                }],
            );
        }
    } else if drag.phase == Phase::Move {
        tx.instant();
    }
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
