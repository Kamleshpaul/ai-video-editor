//! Right collapsible inspector with tabs:
//! - Style: preset cards in real fonts, font picker + search + Add font file…, caption controls, grade sliders
//! - Clip: contextual media/text parameters
//! - Captions: flowing transcript words (click seeks, Shift+click selects a range, Delete cuts, double-click edits)

use crate::captioning::{WORD_KEY, has_words};
use crate::glyphs;
use crate::state::{AppState, InspectorTab};
use crate::theme::{GenshortsTokens, icons, mono_style, section_label_style};
use crate::views::preview::rgba_to_color;
use rune::{Color, El, Icon, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ScrollBar, Slider, Switch, TextInput,
};
use genshorts_core::{
    Clip, ClipContent, ColorAdjust, EditCommand, Effect, EffectKind, Fit, Frame, Highlight, Layout, Motion, Project, Rgba,
    TrackKind, Transform, TransitionKind, Word,
};
use std::ops::Range;

pub fn view(
    s: &AppState,
    k: &Kit,
    t: GenshortsTokens,
    width: f32,
    _overlays: &mut Vec<El>,
) -> El {
    let tabs = row()
        .key("inspector-tabs")
        .w_full()
        .h(28.0)
        .padding(2.0)
        .gap(2.0)
        .radius(7.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .children([(&icons::FONT, "Style"), (&icons::SLIDERS, "Clip"), (&icons::CAPTIONS, "Captions")].into_iter().enumerate().map(|(i, (mark, lbl))| {
            let active = s.inspector_tab.index() == i;
            row()
                .key(format!("inspector-tab-{lbl}"))
                .role("tab")
                .label(lbl)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .gap(5.0)
                .radius(5.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    st.inspector_tab = InspectorTab::from_index(i);
                })
                .child(icon(mark, 12.0).color(if active { t.accent_text } else { t.text_muted }))
                .child(
                    text(lbl)
                        .font(TextStyle::new(12.0, if active { 600.0 } else { 400.0 }))
                        .color(if active { t.text_primary } else { t.text_secondary }),
                )
        }));

    let header = col()
        .key("inspector-header")
        .w_full()
        .px(10.0)
        .py(8.0)
        .child(tabs);

    let body = match s.inspector_tab {
        InspectorTab::Style => style_tab(s, k, t),
        InspectorTab::Clip => clip_tab(s, k, t),
        InspectorTab::Captions => captions_tab(s, k, t),
    };

    col()
        .key("inspector-pane")
        .w(width)
        .h_full()
        .min_h(0.0)
        .fill(t.surface_panel)
        .child(header)
        .child(super::h_rule("inspector-header-rule", t))
        .child(
            col()
                .key("inspector-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(body)
                .scroll_bar(k),
        )
}

fn style_tab(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();
    // Font picker with search + Add font file…
    let query = s.font_search.text.trim().to_lowercase();
    let matching_fonts: Vec<_> = s
        .fonts
        .iter()
        .filter(|f| query.is_empty() || f.family.to_lowercase().contains(&query))
        .take(5)
        .collect();

    let mut font_list = col().w_full().gap(2.0);
    for f in matching_fonts {
        let fam = f.family.clone();
        let active = p.style.caption.font.eq_ignore_ascii_case(&fam);
        font_list = font_list.child(
            row()
                .w_full()
                .h(26.0)
                .px(8.0)
                .radius(5.0)
                .center_y()
                .justify_between()
                .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    let _ = st.apply_edit(
                        "Change caption font",
                        &[EditCommand::PatchStyle {
                            patch: serde_json::json!({ "caption": { "font": fam } }),
                        }],
                    );
                })
                .child(
                    text(f.family.clone())
                        .font(TextStyle {
                        family: rune::Family::intern(&f.family),
                        ..TextStyle::new(12.0, 500.0)
                    })
                        .color(t.text_primary)
                        .truncate(),
                )
                .child(if active {
                    icon(&icons::CHECK, 11.0).color(t.accent_text)
                } else {
                    el()
                }),
        );
    }

    // Caption colour swatches
    let palette_hex = ["#FFFFFF", "#F5C451", "#4F8CFF", "#FF5C5C", "#5ED6A0", "#E8B878"];
    let mut swatches = row().gap(6.0).center_y();
    for hex in palette_hex {
        let c = Rgba::parse(hex).unwrap_or(Rgba::WHITE);
        let active = p.style.caption.highlight_color.hex().eq_ignore_ascii_case(hex);
        let hex_owned = hex.to_string();
        swatches = swatches.child(
            el().role("button")
                .label(format!("Highlight color {hex}"))
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(rgba_to_color(c))
                .border(
                    if active { 2.0 } else { 1.0 },
                    if active { t.text_primary } else { t.border_strong },
                )
                .on_press(move |st: &mut AppState| {
                    let _ = st.apply_edit(
                        "Change highlight color",
                        &[EditCommand::PatchStyle {
                            patch: serde_json::json!({
                                "caption": { "highlight_color": hex_owned },
                                "accent": hex_owned,
                            }),
                        }],
                    );
                }),
        );
    }

    // Highlight mode picker
    let hi_idx = match p.style.caption.highlight {
        Highlight::None => 0,
        Highlight::Color => 1,
        Highlight::Box => 2,
        Highlight::Pop => 3,
        Highlight::Karaoke => 4,
    };
    let hi_seg = pill_row(
        "style-highlight-mode",
        &[(&glyphs::NONE, "Off"), (&glyphs::PALETTE, "Color"), (&glyphs::BOXED, "Box"), (&glyphs::POP, "Pop")],
        hi_idx.min(3),
        k,
        t,
        |st, i| {
            let mode = match i {
                0 => "none",
                2 => "box",
                3 => "pop",
                _ => "color",
            };
            let _ = st.apply_edit(
                "Change caption highlight",
                &[EditCommand::PatchStyle {
                    patch: serde_json::json!({ "caption": { "highlight": mode } }),
                }],
            );
        },
    );

    let grade = p.style.grade;

    col()
        .key("inspector-style")
        .w_full()
        .padding(12.0)
        .gap(16.0)
        .child(super::my_style::button(k, t))
        .child(
            section(&icons::FONT, "Font", t)
                .child(
                    TextInput::new(&s.font_search)
                        .placeholder("Search fonts…")
                        .on_edit(|st: &mut AppState| &mut st.font_search)
                        .build(k)
                        .key("font-search-input")
                        .w_full(),
                )
                .child(font_list)
                .child(
                    Button::new("Add font file…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .leading(icon(&icons::PLUS, 12.0).color(t.text_secondary))
                        .on_press(|_: &mut AppState, tx: &mut Tx| {
                            crate::keys::open_font_dialog(tx);
                        })
                        .build(k)
                        .key("add-font-btn"),
                ),
        )
        .child(
            section(&icons::CAPTIONS, "Captions", t)
                .child(slider_row(&glyphs::TEXT_SIZE, "Size", p.style.caption.size, 36.0, 128.0, format!("{:.0} pt", p.style.caption.size), "cap-size", k, t, |st, v| {
                    let _ = st.apply_edit("Caption size", &[EditCommand::PatchStyle { patch: serde_json::json!({ "caption": { "size": v } }) }]);
                }))
                .child(slider_row(&glyphs::HEIGHT, "Position", p.style.caption.y, 0.15, 0.90, format!("{:.0}%", p.style.caption.y * 100.0), "cap-pos", k, t, |st, v| {
                    let _ = st.apply_edit("Caption position", &[EditCommand::PatchStyle { patch: serde_json::json!({ "caption": { "y": v } }) }]);
                }))
                .child(col().gap(5.0).child(caption(&icons::STAR, "Highlight", k, t)).child(hi_seg))
                .child(col().gap(5.0).child(caption(&glyphs::PALETTE, "Accent color", k, t)).child(swatches)),
        )
        .child(
            section(&glyphs::SPLIT, "Color grade", t)
                .child(grade_slider(&glyphs::SUN, "Exposure", grade.exposure, -1.0, 1.0, "grade-exp", k, t, |mut g, v| { g.exposure = v; g }))
                .child(grade_slider(&glyphs::CONTRAST, "Contrast", grade.contrast, -1.0, 1.0, "grade-con", k, t, |mut g, v| { g.contrast = v; g }))
                .child(grade_slider(&glyphs::DROP, "Saturation", grade.saturation, -1.0, 1.0, "grade-sat", k, t, |mut g, v| { g.saturation = v; g }))
                .child(grade_slider(&glyphs::WARMTH, "Warmth", grade.temperature, -1.0, 1.0, "grade-temp", k, t, |mut g, v| { g.temperature = v; g }))
                .child(grade_slider(&glyphs::VIGNETTE, "Vignette", grade.vignette, 0.0, 1.0, "grade-vig", k, t, |mut g, v| { g.vignette = v; g }))
                .child(grade_slider(&glyphs::GRAIN, "Grain", grade.grain, 0.0, 1.0, "grade-grain", k, t, |mut g, v| { g.grain = v; g })),
        )
}

fn clip_tab(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let Some(clip) = s.selected_clip() else {
        return col()
            .key("inspector-clip-empty")
            .w_full()
            .padding(20.0)
            .gap(8.0)
            .items_center()
            .child(icon(&icons::SLIDERS, 20.0).color(t.text_muted))
            .child(text("Select a clip to adjust it").font(k.ty.ui_medium).color(t.text_primary))
            .child(
                text("Click any clip on the timeline or in the preview to edit speed, audio, fit, motion, or transitions.")
                    .font(k.ty.small)
                    .color(t.text_muted)
                    .wrap()
                    .align(rune::Align::Center),
            );
    };

    let cid = clip.id.clone();
    let p = s.history.project();
    let on = p.clip(&clip.id).map(|(track, _)| track);

    match &clip.content {
        ClipContent::Text { text: txt, style } => {
            let cid_sz = cid.clone();
            let cid_op = cid.clone();
            let clip_copy = clip.clone();
            let st_copy = style.clone();
            col()
                .key("inspector-clip-text")
                .w_full()
                .padding(12.0)
                .gap(16.0)
                .child(
                    section(&icons::TYPE_T, "Title text", t).child(
                        TextInput::new(&s.caption_edit_cache)
                            .placeholder(txt.clone())
                            .on_edit(|st: &mut AppState| &mut st.caption_edit_cache)
                            .on_submit(|st: &mut AppState, _| st.sync_title())
                            .build(k)
                            .w_full()
                            .on_focus_within_change(|st: &mut AppState, focused, _| {
                                st.editing_project_field = focused;
                                if !focused {
                                    st.sync_title();
                                }
                            }),
                    ),
                )
                .child(
                    section(&icons::EYE, "Appearance", t)
                        .child(slider_row(&glyphs::TEXT_SIZE, "Size", style.size, 32.0, 180.0, format!("{:.0} pt", style.size), "title-size", k, t, move |st, v| {
                            let mut next = st_copy.clone();
                            next.size = v;
                            let _ = st.apply_edit("Title size", &[EditCommand::UpdateClip {
                                clip: cid_sz.clone(),
                                volume: None,
                                fade_in: None,
                                fade_out: None,
                                transform: None,
                                fit: None,
                                motion: None,
                                color: None,
                                text: None,
                                style: Some(next),
                                behind: None,
                                duck: None,
                                glide: None,
                            }]);
                        }))
                        .child(slider_row(&glyphs::OPACITY, "Opacity", clip.transform.opacity, 0.0, 1.0, format!("{:.0}%", clip.transform.opacity * 100.0), "title-opacity", k, t, move |st, v| {
                            let mut tr = clip_copy.transform;
                            tr.opacity = v;
                            let _ = st.apply_edit("Title opacity", &[EditCommand::UpdateClip {
                                clip: cid_op.clone(),
                                volume: None,
                                fade_in: None,
                                fade_out: None,
                                transform: Some(tr),
                                fit: None,
                                motion: None,
                                color: None,
                                text: None,
                                style: None,
                                behind: None,
                                duck: None,
                                glide: None,
                            }]);
                        }))
                        .child(tilt(clip, k, t))
                        .child(behind_switch(clip, k, t)),
                )
        }
        ClipContent::Media { asset, speed, fit, .. } => {
            let asset_name = p
                .asset(asset)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Clip".into());
            let fit_idx = match fit {
                Fit::Fill => 0,
                Fit::Fit => 1,
                Fit::BlurFit => 2,
            };
            let cid_fit = cid.clone();
            let cid_spd = cid.clone();
            let cid_vol = cid.clone();
            let cid_op = cid.clone();
            let tr_copy = clip.transform;
            let on_audio = on.is_some_and(|tr| tr.kind == TrackKind::Audio);
            let main = p.main_track().and_then(|i| p.tracks.get(i));
            let over_main = !on_audio && main.map(|tr| &tr.id) != on.map(|tr| &tr.id);

            col()
                .key("inspector-clip-media")
                .w_full()
                .padding(12.0)
                .gap(16.0)
                .child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .radius(7.0)
                        .fill(k.c.layer_02)
                        .border(1.0, t.border_hairline)
                        .center_y()
                        .justify_between()
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(icon(&icons::FILM, 13.0).color(t.text_secondary))
                                .child(text(asset_name).font(k.ty.ui_medium).color(t.text_primary).truncate()),
                        )
                        .child(
                            text(format!("{:.1} s", p.seconds(clip.duration)))
                                .font(mono_style(11.0))
                                .color(t.text_muted),
                        ),
                )
                .child(
                    section(&glyphs::CLOCK, "Timing & sound", t)
                        .child(slider_row(&glyphs::SPEED, "Speed", *speed, 0.25, 4.0, format!("{:.2}×", speed), "clip-speed", k, t, move |st, v| {
                            let _ = st.apply_edit("Set speed", &[EditCommand::SetSpeed { clip: cid_spd.clone(), speed: v }]);
                        }))
                        .child(slider_row(&icons::VOLUME, "Volume", clip.volume, 0.0, 2.0, format!("{:.0}%", clip.volume * 100.0), "clip-vol", k, t, move |st, v| {
                            let _ = st.apply_edit("Set volume", &[EditCommand::UpdateClip {
                                clip: cid_vol.clone(), volume: Some(v), fade_in: None, fade_out: None,
                                transform: None, fit: None, motion: None, color: None, text: None, style: None,
                                behind: None,
                                duck: None,
                                glide: None,
                            }]);
                        }))
                        .children(on_audio.then(|| {
                            let id = cid.clone();
                            slider_row(&glyphs::DUCK, "Softer under speech", clip.duck, 0.0, 30.0, format!("{:.0} dB", clip.duck), "clip-duck", k, t, move |st, v| {
                                let _ = st.apply_edit("Softer under speech", &[change(id.clone(), None, None, Some(v.round()))]);
                            })
                        }))
                        .child(
                            Button::new("Balance all sound")
                                .leading(icon(&glyphs::BALANCE, 13.0).color(t.text_secondary))
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .on_press(|st: &mut AppState| {
                                    if let Err(why) = crate::toolhost::level_sound(st, Default::default(), None) {
                                        st.push_toast(why, true);
                                    }
                                })
                                .build(k)
                                .key("btn-balance"),
                        ),
                )
                .child(
                    section(&glyphs::CROP, "Framing", t)
                        .child(pill_row(
                            "clip-fit-seg",
                            &[(&glyphs::FILL, "Fill"), (&glyphs::WHOLE, "Fit"), (&glyphs::DROP, "Blur")],
                            fit_idx,
                            k,
                            t,
                            move |st, i| {
                                let next = match i { 1 => Fit::Fit, 2 => Fit::BlurFit, _ => Fit::Fill };
                                let _ = st.apply_edit("Change fit", &[EditCommand::UpdateClip {
                                    clip: cid_fit.clone(), volume: None, fade_in: None, fade_out: None,
                                    transform: None, fit: Some(next), motion: None, color: None, text: None, style: None,
                                    behind: None,
                                    duck: None,
                                    glide: None,
                                }]);
                            },
                        ))
                        .child(slider_row(&glyphs::OPACITY, "Opacity", clip.transform.opacity, 0.0, 1.0, format!("{:.0}%", clip.transform.opacity * 100.0), "clip-opacity", k, t, move |st, v| {
                            let mut tr = tr_copy;
                            tr.opacity = v;
                            let _ = st.apply_edit("Set opacity", &[EditCommand::UpdateClip {
                                clip: cid_op.clone(), volume: None, fade_in: None, fade_out: None,
                                transform: Some(tr), fit: None, motion: None, color: None, text: None, style: None,
                                behind: None,
                                duck: None,
                                glide: None,
                            }]);
                        }))
                        .child(tilt(clip, k, t))
                        .children(over_main.then(|| behind_switch(clip, k, t))),
                )
                .children((!on_audio).then(|| layout_section(p, clip, on.map(|tr| tr.id.clone()), k, t)))
                .child(
                    section(&glyphs::CAMERA, "Camera move", t).child(chips(
                        "clip-motion",
                        &MOTIONS,
                        glyphs::motion,
                        |m| clip.motion == m,
                        k,
                        t,
                        {
                            let cid = cid.clone();
                            move |st, m| {
                                let _ = st.apply_edit("Set motion", &[EditCommand::UpdateClip {
                                    clip: cid.clone(), volume: None, fade_in: None, fade_out: None,
                                    transform: None, fit: None, motion: Some(m), color: None, text: None, style: None,
                                    behind: None,
                                    duck: None,
                                    glide: None,
                                }]);
                            }
                        },
                    )),
                )
                .child(section(&icons::TRANSITION, "Transition into it", t).child(chips(
                    "clip-transition",
                    &TRANSITIONS,
                    glyphs::transition,
                    |kind| clip.transition.map(|tr| tr.kind) == kind,
                    k,
                    t,
                    {
                        let cid = cid.clone();
                        move |st, kind| {
                            st.set_transition(&cid, kind);
                        }
                    },
                )))
                .child(effects_section(clip, k, t))
        }
    }
}

fn change(clip: String, transform: Option<Transform>, behind: Option<bool>, duck: Option<f32>) -> EditCommand {
    EditCommand::UpdateClip {
        clip, volume: None, fade_in: None, fade_out: None, transform, fit: None, motion: None, color: None, text: None, style: None, behind, duck, glide: None,
    }
}

const LAYOUTS: [(&str, Layout); 10] = [
    ("Full", Layout::Full),
    ("Top", Layout::Top),
    ("Bottom", Layout::Bottom),
    ("Left", Layout::Left),
    ("Right", Layout::Right),
    ("Top left", Layout::TopLeft),
    ("Top right", Layout::TopRight),
    ("Low left", Layout::BottomLeft),
    ("Low right", Layout::BottomRight),
    ("Card", Layout::Framed),
];

/// Where the clip sits on the canvas, and which part of it is seen there.
fn layout_section(p: &Project, clip: &Clip, track: Option<String>, k: &Kit, t: GenshortsTokens) -> El {
    let (from, to, now) = (clip.start, clip.end(), clip.transform);
    let canvas = p.canvas;
    let here = Layout::of(&canvas, &now);
    let mut part = section(&glyphs::FRAMED, "Layout", t).child(chips("clip-layout", &LAYOUTS, glyphs::layout, |l| here == Some(l), k, t, move |st, layout| {
        let edit = EditCommand::SetLayout { layout, from: Some(from), to: Some(to), track: track.clone(), size: None, focus_x: None, focus_y: None, glide: None };
        let _ = st.apply_edit("Change layout", &[edit]);
    }));
    if let Some(l) = here.filter(|l| *l != Layout::Full) {
        let size = if matches!(l, Layout::Top | Layout::Bottom) { now.height } else { now.width };
        let ((least, most), id) = (l.sizes(), clip.id.clone());
        part = part.child(slider_row(&glyphs::SIZE, "Size", size, least, most, format!("{:.0}%", size * 100.0), "clip-size", k, t, move |st, v| {
            // The clip after it keeps the way it gets to its own place.
            let next = Transform { corner_radius: now.corner_radius, ..l.place(&canvas, v, (now.focus_x, now.focus_y), now) };
            let _ = st.apply_edit("Change size", &[change(id.clone(), Some(next), None, None)]);
        }));
    }
    for (mark, label, key, value, across) in [
        (&glyphs::LOOK_ACROSS, "Look left or right", "clip-focus-x", now.focus_x, true),
        (&glyphs::LOOK_UP, "Look up or down", "clip-focus-y", now.focus_y, false),
    ] {
        let id = clip.id.clone();
        part = part.child(slider_row(mark, label, value, 0.0, 1.0, format!("{:.0}%", value * 100.0), key, k, t, move |st, v| {
            let next = if across { Transform { focus_x: v, ..now } } else { Transform { focus_y: v, ..now } };
            let _ = st.apply_edit("Move the view", &[change(id.clone(), Some(next), None, None)]);
        }));
    }
    let touches = p.tracks.iter().any(|tr| tr.clips.iter().any(|c| c.end() == from) && tr.clips.iter().any(|c| c.id == clip.id));
    part.children(touches.then(|| {
        let (id, next) = (clip.id.clone(), if clip.glide > 0 { 0 } else { p.frames(0.35) });
        row().w_full().gap(6.0).center_y().child(icon(&glyphs::GLIDE, 13.0).color(t.text_muted)).child(
            Switch::new(clip.glide > 0)
                .label("Glide here from the last clip")
                .on_toggle(move |st: &mut AppState| {
                    let mut edit = change(id.clone(), None, None, None);
                    if let EditCommand::UpdateClip { glide, .. } = &mut edit {
                        *glide = Some(next);
                    }
                    let _ = st.apply_edit("Glide", &[edit]);
                })
                .build(k)
                .key("clip-glide"),
        )
    }))
}

fn tilt(clip: &Clip, k: &Kit, t: GenshortsTokens) -> El {
    let (id, now) = (clip.id.clone(), clip.transform);
    slider_row(&glyphs::TILT, "Tilt", now.rotation, -45.0, 45.0, format!("{:.0}°", now.rotation), "clip-tilt", k, t, move |st, v| {
        let next = Transform { rotation: v.round(), ..now };
        let _ = st.apply_edit("Tilt", &[change(id.clone(), Some(next), None, None)]);
    })
}

/// The people in the main video in front of this clip.
fn behind_switch(clip: &Clip, k: &Kit, t: GenshortsTokens) -> El {
    let (id, next) = (clip.id.clone(), !clip.behind);
    row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(icon(&glyphs::BEHIND, 13.0).color(t.text_muted))
        .child(
            Switch::new(clip.behind)
                .label("Behind the person")
                .on_toggle(move |st: &mut AppState| {
                    let _ = st.apply_edit("Behind the person", &[change(id.clone(), None, Some(next), None)]);
                })
                .build(k)
                .key("clip-behind"),
        )
}

pub const MOTIONS: [(&str, Motion); 11] = [
    ("None", Motion::None),
    ("Zoom in", Motion::ZoomIn),
    ("Zoom out", Motion::ZoomOut),
    ("Pan left", Motion::PanLeft),
    ("Pan right", Motion::PanRight),
    ("Punch in", Motion::PunchIn),
    ("Float", Motion::Float),
    ("Pop in", Motion::PopIn),
    ("From left", Motion::SlideInLeft),
    ("From right", Motion::SlideInRight),
    ("From below", Motion::SlideInUp),
];

pub const TRANSITIONS: [(&str, Option<TransitionKind>); 14] = [
    ("Cut", None),
    ("Fade", Some(TransitionKind::Crossfade)),
    ("Black", Some(TransitionKind::DipToBlack)),
    ("Flash", Some(TransitionKind::Flash)),
    ("Left", Some(TransitionKind::SlideLeft)),
    ("Right", Some(TransitionKind::SlideRight)),
    ("Up", Some(TransitionKind::SlideUp)),
    ("Down", Some(TransitionKind::SlideDown)),
    ("Zoom", Some(TransitionKind::Zoom)),
    ("Whip", Some(TransitionKind::Whip)),
    ("Spin", Some(TransitionKind::Spin)),
    ("Blur", Some(TransitionKind::Blur)),
    ("Glitch", Some(TransitionKind::Glitch)),
    ("Circle", Some(TransitionKind::Circle)),
];

pub const EFFECTS: [(&str, EffectKind); 10] = [
    ("Shake", EffectKind::Shake),
    ("Pulse", EffectKind::Pulse),
    ("Glow", EffectKind::Glow),
    ("Blur", EffectKind::Blur),
    ("Focus in", EffectKind::FocusIn),
    ("Colour split", EffectKind::RgbSplit),
    ("Light leak", EffectKind::LightLeak),
    ("Flicker", EffectKind::Flicker),
    ("Mirror", EffectKind::Mirror),
    ("Pixels", EffectKind::Pixelate),
];

/// Press to add or remove; each one on gets a strength.
fn effects_section(clip: &Clip, k: &Kit, t: GenshortsTokens) -> El {
    let (id, now) = (clip.id.clone(), clip.effects.clone());
    let mut part = section(&icons::WAND, "Effects", t).child(chips("clip-effect", &EFFECTS, glyphs::effect, |kind| clip.effects.iter().any(|e| e.kind == kind), k, t, move |st, kind| {
        let mut next = now.clone();
        if next.iter().any(|e| e.kind == kind) {
            next.retain(|e| e.kind != kind);
        } else {
            next.push(Effect { kind, amount: 0.5 });
        }
        let _ = st.apply_edit("Set effects", &[EditCommand::SetEffects { clip: id.clone(), effects: next }]);
    }));
    for (label, kind) in EFFECTS {
        // Mirroring is all or nothing.
        let Some(at) = clip.effects.iter().position(|e| e.kind == kind).filter(|_| kind != EffectKind::Mirror) else { continue };
        let (id, now) = (clip.id.clone(), clip.effects.clone());
        let amount = now[at].amount;
        part = part.child(slider_row(glyphs::effect(kind), label, amount, 0.0, 1.0, format!("{:.0}%", amount * 100.0), label, k, t, move |st, v| {
            let mut next = now.clone();
            next[at].amount = v;
            let _ = st.apply_edit("Effect strength", &[EditCommand::SetEffects { clip: id.clone(), effects: next }]);
        }));
    }
    part
}

pub fn chips<T: Copy + 'static>(
    key: &'static str,
    choices: &[(&'static str, T)],
    mark: impl Fn(T) -> &'static Icon,
    active: impl Fn(T) -> bool,
    k: &Kit,
    t: GenshortsTokens,
    on_pick: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    row().w_full().gap(5.0).flex_wrap().children(choices.iter().map(|&(label, value)| {
        let (on, pick) = (active(value), on_pick.clone());
        row()
            .key(format!("{key}-{label}"))
            .role("button")
            .label(label)
            .h(24.0)
            .px(7.0)
            .gap(5.0)
            .radius(6.0)
            .center_y()
            .fill(if on { t.accent_soft } else { k.c.layer_02 })
            .border(1.0, if on { t.accent } else { t.border_hairline })
            .hover(k.c.hover)
            .on_press(move |st: &mut AppState| pick(st, value))
            .child(icon(mark(value), 12.0).color(if on { t.accent_text } else { t.text_muted }))
            .child(text(label).font(TextStyle::new(11.0, 500.0)).color(if on { t.text_primary } else { t.text_secondary }))
    }))
}

fn captions_tab(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();

    let toggle = Switch::new(p.captions.enabled)
        .label("Show captions")
        .on_toggle(|st: &mut AppState| {
            let next = !st.history.project().captions.enabled;
            let _ = st.apply_edit("Toggle captions", &[EditCommand::SetCaptions { enabled: next }]);
        })
        .build(k)
        .key("captions-toggle");

    let actions = row()
        .w_full()
        .gap(6.0)
        .child(
            Button::new("Transcribe")
                .leading(icon(&glyphs::MIC, 13.0).color(t.text_secondary))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.write_captions())
                .build(k)
                .key("btn-transcribe"),
        )
        .child(
            Button::new("Remove pauses")
                .leading(icon(&glyphs::PAUSES, 13.0).color(t.text_secondary))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| {
                    let _ = st.apply_edit(
                        "Remove pauses",
                        &[EditCommand::RemoveSilences {
                            min_seconds: 0.5,
                            keep_seconds: 0.1,
                        }],
                    );
                })
                .build(k)
                .key("btn-remove-pauses"),
        );

    let mut content = col()
        .key("inspector-captions")
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .child(toggle)
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(caption(&glyphs::GLOBE, "Spoken language", k, t))
                .child(language_list(s, k, t)),
        )
        .child(actions);

    let transcribed_assets: Vec<_> = p
        .assets
        .iter()
        .filter(|a| has_words(a))
        .collect();

    if let Some(status) = s.transcription_status() {
        content = content.child(text(status).font(k.ty.small).color(t.text_secondary).wrap());
    } else if transcribed_assets.is_empty() {
        content = content.child(
            col()
                .w_full()
                .py(20.0)
                .gap(6.0)
                .items_center()
                .child(icon(&icons::CAPTIONS, 20.0).color(t.text_muted))
                .child(text("No transcript yet").font(k.ty.ui_medium).color(t.text_primary))
                .child(
                    text(s.transcription_unavailable.as_deref().unwrap_or("Click Transcribe to get word-timed captions you can click to seek or delete to cut.").to_string())
                        .font(k.ty.small)
                        .color(t.text_muted)
                        .wrap()
                        .align(rune::Align::Center),
                ),
        );
        return content;
    }

    if !transcribed_assets.is_empty() {
        content = content.child(words_bar(s, k, t));
    }
    for asset in transcribed_assets {
        let Some(tr) = &asset.transcript else { continue };
        let parts = paragraphs(&tr.words);
        let (id, id_key, kit) = (asset.id.clone(), asset.id.clone(), k.clone());
        let word_flow = col().key(format!("words-{}", asset.id)).w_full().gap(3.0).virtual_rows(
            parts.len(),
            150.0,
            move |_: &AppState, i| format!("part-{id_key}-{i}").into(),
            move |s: &AppState, i| paragraph(s, &id, parts.get(i).cloned().unwrap_or_default(), &kit, t),
        );

        content = content.child(section(&icons::FILM, &asset.name, t).key(format!("transcript-{}", asset.id)).child(word_flow));
    }

    content
}

/// What can be done with the words, or with those selected. As tall either way: were the words to
/// move at the first click, the second of a double click would land on another one.
fn words_bar(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let bar = row().key("words-bar").w_full().h(38.0).gap(6.0).center_y();
    let Some((asset, from, to)) = s.selected_word_range.clone() else {
        return bar.child(
            text("Click a word to go there, Shift-click to select more. Double-click to fix or hide it.")
                .font(TextStyle::new(10.5, 400.0).lh(15.0))
                .color(t.text_muted)
                .wrap(),
        );
    };
    let range = (from.min(to), from.max(to));
    let many = range.1 - range.0 + 1;
    bar.px(8.0)
        .radius(6.0)
        .fill(t.accent_soft)
        .border(1.0, t.accent)
        .justify_between()
        .child(
            text(if many == 1 { "1 word selected".into() } else { format!("{many} words selected") })
                .font(TextStyle::new(11.5, 500.0))
                .color(t.text_primary),
        )
        .child(
            Button::new("Cut")
                .leading(icon(&icons::SCISSORS, 12.0))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| {
                    let _ = st.apply_edit("Cut words", &[EditCommand::CutWords { asset: asset.clone(), ranges: vec![range] }]);
                    st.selected_word_range = None;
                })
                .build(k)
                .key("words-cut"),
        )
}

/// Words in groups short enough to build only those in view, each ending with a sentence if it can.
fn paragraphs(words: &[Word]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut from = 0;
    for (i, word) in words.iter().enumerate() {
        let long = i + 1 - from;
        if long >= 60 || long >= 25 && word.text.ends_with(['.', '?', '!', '\u{964}']) {
            parts.push(from..i + 1);
            from = i + 1;
        }
    }
    if from < words.len() {
        parts.push(from..words.len());
    }
    parts
}

/// From when to when a word is heard on the timeline, or None if it isn't.
fn heard(p: &Project, clips: &[&Clip], word: &Word) -> Option<(Frame, Frame)> {
    clips.iter().find_map(|c| {
        // The clip a word is cut through has it if its middle is there, as captions see it.
        let middle = p.frame_showing(c, (word.start + word.end) / 2.0)?;
        Some((p.frame_showing(c, word.start).map_or(c.start, |f| f.min(middle)), p.frame_showing(c, word.end).unwrap_or(c.end())))
    })
}

fn paragraph(s: &AppState, asset: &str, part: Range<usize>, k: &Kit, t: GenshortsTokens) -> El {
    let mut flow = row().w_full().gap(3.0).flex_wrap();
    let p = s.history.project();
    let Some(words) = p.asset(asset).and_then(|a| a.transcript.as_ref()).map(|tr| &tr.words) else { return flow };
    let clips: Vec<&Clip> = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.asset_id() == Some(asset)).collect();
    let mut before = part.start.checked_sub(1).and_then(|i| heard(p, &clips, &words[i]));
    for (i, word) in words.iter().enumerate().take(part.end).skip(part.start) {
        let now = heard(p, &clips, word);
        // As long as it still is on the timeline: one that was cut away is gone here too.
        let pause = before.zip(now).map_or(0.0, |((_, end), (start, _))| p.seconds(start - end));
        if pause >= 0.5 && s.word_edit_target.as_ref().is_none_or(|(a, at)| a != asset || *at != i) {
            flow = flow.child(
                el().px(4.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(k.c.layer_03)
                    .child(text(format!("{pause:.1}s")).font(mono_style(9.5)).color(t.warning)),
            );
        }
        flow = flow.child(spoken_word(s, asset, i, word, now.map(|(start, _)| start), k, t));
        before = now;
    }
    flow
}

/// `at` is where it is on the timeline. Words that aren't there are faint.
fn spoken_word(s: &AppState, asset: &str, i: usize, word: &Word, at: Option<Frame>, k: &Kit, t: GenshortsTokens) -> El {
    let id = asset.to_string();
    if s.word_edit_target.as_ref().is_some_and(|(a, at)| a == asset && *at == i) {
        return el().w(84.0).child(
            TextInput::new(&s.word_edit)
                .placeholder("Hidden")
                .on_edit(|st: &mut AppState| &mut st.word_edit)
                .on_submit(|st: &mut AppState, _| st.finish_word())
                .on_blur(|st: &mut AppState, _| st.finish_word())
                .build(k)
                .key(WORD_KEY),
        );
    }
    let selected = s.selected_word_range.as_ref().is_some_and(|(a, lo, hi)| a == asset && (*lo.min(hi)..=*lo.max(hi)).contains(&i));
    let hidden = word.text.trim().is_empty();
    let (id_more, id_edit) = (id.clone(), id.clone());
    el().key(format!("word-{asset}-{i}"))
        .role("button")
        .px(3.0)
        .py(2.0)
        .radius(4.0)
        .fill(if selected { t.accent_soft } else { Color::TRANSPARENT })
        .border(1.0, if selected { t.accent } else { Color::TRANSPARENT })
        .opacity(if at.is_some() { 1.0 } else { 0.45 })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| {
            if let Some(at) = at {
                st.seek(at);
            }
            st.selected_word_range = Some((id.clone(), i, i));
        })
        .on_press_with(rune::Mods::SHIFT, move |st: &mut AppState| {
            let from = st.selected_word_range.as_ref().filter(|(before, ..)| *before == id_more).map_or(i, |(_, from, _)| *from);
            st.selected_word_range = Some((id_more.clone(), from, i));
        })
        .on_double_press(move |st: &mut AppState, tx: &mut Tx| st.edit_word(&id_edit, i, tx))
        .child(
            text(if hidden { "hidden".to_string() } else { word.text.clone() })
                .font(TextStyle::new(if hidden { 10.5 } else { 12.5 }, if selected { 500.0 } else { 400.0 }).lh(17.0))
                .color(if selected { t.text_primary } else if hidden { t.text_muted } else { t.text_secondary }),
        )
}

fn language_list(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut lines = col().key("captions-language").w_full().gap(4.0);
    // Two to a line: the names don't fit across the panel together.
    for pair in crate::ai::LANGUAGES.chunks(2) {
        let mut line = row().w_full().gap(4.0);
        for &(language, label) in pair {
            let active = s.settings.spoken.as_deref() == language;
            line = line.child(
                row()
                    .key(format!("captions-language-{}", language.unwrap_or("mac")))
                    .role("button")
                    .label(label)
                    .w(0.0)
                    .grow(1.0)
                    .h(26.0)
                    .radius(6.0)
                    .center()
                    .fill(if active { t.accent_soft } else { k.c.layer_02 })
                    .border(1.0, if active { t.accent } else { t.border_hairline })
                    .hover(k.c.hover)
                    .on_press(move |st: &mut AppState| st.choose_language(language))
                    .child(
                        text(label)
                            .font(TextStyle::new(11.0, 500.0))
                            .color(if active { t.text_primary } else { t.text_secondary }),
                    ),
            );
        }
        lines = lines.child(line);
    }
    lines
}

fn pill_row(
    key: &'static str,
    labels: &[(&'static Icon, &'static str)],
    active_idx: usize,
    k: &Kit,
    t: GenshortsTokens,
    on_pick: impl Fn(&mut AppState, usize) + Clone + 'static,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(26.0)
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .children(labels.iter().enumerate().map(|(i, &(mark, lbl))| {
            let active = active_idx == i;
            let cb = on_pick.clone();
            row()
                .role("button")
                .label(lbl)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .gap(4.0)
                .radius(4.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| cb(st, i))
                .child(icon(mark, 12.0).color(if active { t.accent_text } else { t.text_muted }))
                .child(
                    text(lbl)
                        .font(TextStyle::new(11.0, if active { 600.0 } else { 400.0 }))
                        .color(if active { t.text_primary } else { t.text_secondary }),
                )
        }))
}

/// The name of a control, above it.
fn caption(mark: &'static Icon, label: &'static str, k: &Kit, t: GenshortsTokens) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(icon(mark, 12.0).color(t.text_muted))
        .child(text(label).font(k.ty.small).color(t.text_secondary))
}

fn section(mark: &'static Icon, title: &str, t: GenshortsTokens) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(mark, 12.0).color(t.text_muted))
                .child(text(title.to_uppercase()).font(section_label_style()).color(t.text_muted)),
        )
}

#[allow(clippy::too_many_arguments)]
pub fn slider_row(
    mark: &'static Icon,
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    readout: String,
    key: &'static str,
    k: &Kit,
    t: GenshortsTokens,
    on_set: impl Fn(&mut AppState, f32) + 'static,
) -> El {
    col()
        .w_full()
        .gap(3.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(mark, 12.0).color(t.text_muted))
                        .child(text(label).font(k.ty.small).color(t.text_secondary)),
                )
                .child(text(readout).font(mono_style(10.5)).color(t.text_muted)),
        )
        .child(
            Slider::new(key, value)
                .label(label)
                .hide_label()
                .range(min..=max)
                .fill()
                .on_change(move |st: &mut AppState, v: f32, done: bool| {
                    // Until it is let go, the value is only tried out in the preview, and AI edits wait.
                    st.holding_slider = if done {
                        None
                    } else if st.inspector_tab == InspectorTab::Clip {
                        Some(st.selected_clips.first().cloned().unwrap_or_default())
                    } else {
                        Some(String::new())
                    };
                    st.trying = !done;
                    on_set(st, v);
                    st.trying = false;
                })
                .build(k),
        )
}

#[allow(clippy::too_many_arguments)]
fn grade_slider(
    mark: &'static Icon,
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    key: &'static str,
    k: &Kit,
    t: GenshortsTokens,
    update: impl Fn(ColorAdjust, f32) -> ColorAdjust + 'static,
) -> El {
    let readout = format!("{value:+.2}");
    slider_row(mark, label, value, min, max, readout, key, k, t, move |st, v| {
        let next = update(st.history.project().style.grade, v);
        if let Ok(val) = serde_json::to_value(next) {
            let _ = st.apply_edit(
                "Adjust grade",
                &[EditCommand::PatchStyle {
                    patch: serde_json::json!({ "grade": val }),
                }],
            );
        }
    })
}


