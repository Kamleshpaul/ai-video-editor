//! Right collapsible inspector with tabs:
//! - Style: preset cards in real fonts, font picker + search + Add font file…, caption controls, grade sliders
//! - Clip: contextual media/text parameters
//! - Captions: flowing transcript words (click seeks, Shift+click selects range, Delete cuts, double-click edits)

use crate::state::{AppState, InspectorTab};
use crate::theme::{AiVideoTokens, icons, mono_style, section_label_style};
use crate::views::preview::rgba_to_color;
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ScrollBar, Slider, Switch, TextInput,
};
use ai_video_core::{
    ClipContent, ColorAdjust, EditCommand, Fit, Highlight, Motion, Rgba, StylePack,
    Transition, TransitionKind,
};

pub fn view(
    s: &AppState,
    k: &Kit,
    t: AiVideoTokens,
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
        .children(["Style", "Clip", "Captions"].into_iter().enumerate().map(|(i, lbl)| {
            let active = s.inspector_tab.index() == i;
            row()
                .key(format!("inspector-tab-{lbl}"))
                .role("tab")
                .label(lbl)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .radius(5.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    st.inspector_tab = InspectorTab::from_index(i);
                })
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

fn style_tab(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let p = s.history.project();
    let presets: Vec<StylePack> = if s.style_presets.is_empty() {
        crate::scenes::fallback_style_presets()
    } else {
        s.style_presets.clone()
    };

    // Preset visual cards in 2 columns, showing each look in its own real font/colour.
    let mut grid = col().w_full().gap(6.0);
    for pair in presets.chunks(2) {
        let mut r = row().w_full().gap(6.0);
        for pack in pair {
            let active = p.style.name.eq_ignore_ascii_case(&pack.name);
            let pack_clone = pack.clone();
            let fg = rgba_to_color(pack.caption.color);
            let hi = rgba_to_color(pack.caption.highlight_color);
            let card_bg = if pack.caption.color.r < 0.25 && pack.caption.background.is_some() {
                Color::srgb(0xf4f4f6)
            } else {
                Color::srgb(0x16171b)
            };
            let sample = if pack.caption.uppercase { "REEL" } else { "Reel" };
            let card = col()
                .key(format!("style-preset-{}", pack.name))
                .role("button")
                .label(format!("{} style", pack.name))
                .grow(1.0)
                .min_w(0.0)
                .padding(8.0)
                .gap(4.0)
                .radius(8.0)
                .fill(k.c.layer_02)
                .border(1.0, if active { t.accent } else { t.border_hairline })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    let _ = st.apply_edit(
                        &format!("Apply {} style", pack_clone.name),
                        &[EditCommand::SetStyle {
                            style: Box::new(pack_clone.clone()),
                        }],
                    );
                })
                .child(
                    row()
                        .w_full()
                        .h(34.0)
                        .px(8.0)
                        .radius(5.0)
                        .fill(card_bg)
                        .center()
                        .gap(4.0)
                        .child(
                            text(sample)
                                .font(TextStyle {
                                    family: rune::Family::intern(&pack.caption.font),
                                    ..TextStyle::new(13.0, pack.caption.weight as f32)
                                })
                                .color(fg),
                        )
                        .child(
                            text("look")
                                .font(TextStyle {
                                    family: rune::Family::intern(&pack.caption.font),
                                    ..TextStyle::new(13.0, pack.caption.weight as f32)
                                })
                                .color(hi),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(pack.name.clone())
                                .font(TextStyle::new(11.5, if active { 600.0 } else { 500.0 }))
                                .color(t.text_primary),
                        )
                        .child(if active {
                            icon(&icons::CHECK, 11.0).color(t.accent_text)
                        } else {
                            el()
                        }),
                );
            r = r.child(card);
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0));
        }
        grid = grid.child(r);
    }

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
        &["Off", "Color", "Box", "Pop"],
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
        .child(section("Presets", t).child(grid))
        .child(
            section("Font", t)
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
            section("Captions", t)
                .child(slider_row("Size", p.style.caption.size, 36.0, 128.0, format!("{:.0} pt", p.style.caption.size), "cap-size", k, t, |st, v| {
                    let _ = st.apply_edit("Caption size", &[EditCommand::PatchStyle { patch: serde_json::json!({ "caption": { "size": v } }) }]);
                }))
                .child(slider_row("Position", p.style.caption.y, 0.15, 0.90, format!("{:.0}%", p.style.caption.y * 100.0), "cap-pos", k, t, |st, v| {
                    let _ = st.apply_edit("Caption position", &[EditCommand::PatchStyle { patch: serde_json::json!({ "caption": { "y": v } }) }]);
                }))
                .child(col().gap(5.0).child(text("Highlight").font(k.ty.small).color(t.text_secondary)).child(hi_seg))
                .child(col().gap(5.0).child(text("Accent color").font(k.ty.small).color(t.text_secondary)).child(swatches)),
        )
        .child(
            section("Color grade", t)
                .child(grade_slider("Exposure", grade.exposure, -1.0, 1.0, "grade-exp", k, t, |mut g, v| { g.exposure = v; g }))
                .child(grade_slider("Contrast", grade.contrast, -1.0, 1.0, "grade-con", k, t, |mut g, v| { g.contrast = v; g }))
                .child(grade_slider("Saturation", grade.saturation, -1.0, 1.0, "grade-sat", k, t, |mut g, v| { g.saturation = v; g }))
                .child(grade_slider("Warmth", grade.temperature, -1.0, 1.0, "grade-temp", k, t, |mut g, v| { g.temperature = v; g }))
                .child(grade_slider("Vignette", grade.vignette, 0.0, 1.0, "grade-vig", k, t, |mut g, v| { g.vignette = v; g }))
                .child(grade_slider("Grain", grade.grain, 0.0, 1.0, "grade-grain", k, t, |mut g, v| { g.grain = v; g })),
        )
}

fn clip_tab(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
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

    match &clip.content {
        ClipContent::Text { text: txt, style } => {
            let cid_txt = cid.clone();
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
                    section("Title text", t).child(
                        TextInput::new(&s.caption_edit_cache)
                            .placeholder(txt.clone())
                            .on_edit(|st: &mut AppState| &mut st.caption_edit_cache)
                            .on_submit(move |st: &mut AppState, _| {
                                let val = st.caption_edit_cache.text.clone();
                                let _ = st.apply_edit(
                                    "Edit title text",
                                    &[EditCommand::UpdateClip {
                                        clip: cid_txt.clone(),
                                        volume: None,
                                        fade_in: None,
                                        fade_out: None,
                                        transform: None,
                                        fit: None,
                                        motion: None,
                                        color: None,
                                        text: Some(val),
                                        style: None,
                                    }],
                                );
                            })
                            .build(k)
                            .w_full(),
                    ),
                )
                .child(
                    section("Appearance", t)
                        .child(slider_row("Size", style.size, 32.0, 180.0, format!("{:.0} pt", style.size), "title-size", k, t, move |st, v| {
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
                            }]);
                        }))
                        .child(slider_row("Opacity", clip.transform.opacity, 0.0, 1.0, format!("{:.0}%", clip.transform.opacity * 100.0), "title-opacity", k, t, move |st, v| {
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
                            }]);
                        })),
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
            let motion_idx = match clip.motion {
                Motion::None => 0,
                Motion::ZoomIn => 1,
                Motion::ZoomOut => 2,
                Motion::PunchIn => 3,
                Motion::PanLeft | Motion::PanRight => 1,
            };
            let trans_idx = match clip.transition.map(|tr| tr.kind) {
                None => 0,
                Some(TransitionKind::Crossfade) => 1,
                Some(TransitionKind::DipToBlack) => 2,
                Some(TransitionKind::Whip) => 3,
                _ => 1,
            };
            let cid_fit = cid.clone();
            let cid_mot = cid.clone();
            let cid_tr = cid.clone();
            let cid_spd = cid.clone();
            let cid_vol = cid.clone();
            let cid_op = cid.clone();
            let tr_copy = clip.transform;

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
                    section("Timing & sound", t)
                        .child(slider_row("Speed", *speed, 0.25, 4.0, format!("{:.2}×", speed), "clip-speed", k, t, move |st, v| {
                            let _ = st.apply_edit("Set speed", &[EditCommand::SetSpeed { clip: cid_spd.clone(), speed: v }]);
                        }))
                        .child(slider_row("Volume", clip.volume, 0.0, 2.0, format!("{:.0}%", clip.volume * 100.0), "clip-vol", k, t, move |st, v| {
                            let _ = st.apply_edit("Set volume", &[EditCommand::UpdateClip {
                                clip: cid_vol.clone(), volume: Some(v), fade_in: None, fade_out: None,
                                transform: None, fit: None, motion: None, color: None, text: None, style: None,
                            }]);
                        })),
                )
                .child(
                    section("Framing", t)
                        .child(pill_row(
                            "clip-fit-seg",
                            &["Fill", "Fit", "Blur"],
                            fit_idx,
                            k,
                            t,
                            move |st, i| {
                                let next = match i { 1 => Fit::Fit, 2 => Fit::BlurFit, _ => Fit::Fill };
                                let _ = st.apply_edit("Change fit", &[EditCommand::UpdateClip {
                                    clip: cid_fit.clone(), volume: None, fade_in: None, fade_out: None,
                                    transform: None, fit: Some(next), motion: None, color: None, text: None, style: None,
                                }]);
                            },
                        ))
                        .child(slider_row("Opacity", clip.transform.opacity, 0.0, 1.0, format!("{:.0}%", clip.transform.opacity * 100.0), "clip-opacity", k, t, move |st, v| {
                            let mut tr = tr_copy;
                            tr.opacity = v;
                            let _ = st.apply_edit("Set opacity", &[EditCommand::UpdateClip {
                                clip: cid_op.clone(), volume: None, fade_in: None, fade_out: None,
                                transform: Some(tr), fit: None, motion: None, color: None, text: None, style: None,
                            }]);
                        })),
                )
                .child(
                    section("Motion & transition", t)
                        .child(
                            col()
                                .gap(5.0)
                                .child(text("Camera move").font(k.ty.small).color(t.text_secondary))
                                .child(pill_row(
                                    "clip-motion-seg",
                                    &["None", "In", "Out", "Punch"],
                                    motion_idx,
                                    k,
                                    t,
                                    move |st, i| {
                                        let m = match i { 1 => Motion::ZoomIn, 2 => Motion::ZoomOut, 3 => Motion::PunchIn, _ => Motion::None };
                                        let _ = st.apply_edit("Set motion", &[EditCommand::UpdateClip {
                                            clip: cid_mot.clone(), volume: None, fade_in: None, fade_out: None,
                                            transform: None, fit: None, motion: Some(m), color: None, text: None, style: None,
                                        }]);
                                    },
                                )),
                        )
                        .child(
                            col()
                                .gap(5.0)
                                .child(text("Incoming transition").font(k.ty.small).color(t.text_secondary))
                                .child(pill_row(
                                    "clip-trans-seg",
                                    &["Cut", "Fade", "Dip", "Whip"],
                                    trans_idx,
                                    k,
                                    t,
                                    move |st, i| {
                                        let tr = match i {
                                            1 => Some(Transition { kind: TransitionKind::Crossfade, frames: 8 }),
                                            2 => Some(Transition { kind: TransitionKind::DipToBlack, frames: 10 }),
                                            3 => Some(Transition { kind: TransitionKind::Whip, frames: 6 }),
                                            _ => None,
                                        };
                                        let _ = st.apply_edit("Set transition", &[EditCommand::SetTransition {
                                            clip: cid_tr.clone(),
                                            transition: tr,
                                        }]);
                                    },
                                )),
                        ),
                )
        }
    }
}

fn captions_tab(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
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
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| {
                    let assets: Vec<_> = st
                        .history
                        .project()
                        .assets
                        .iter()
                        .filter(|a| a.has_audio)
                        .cloned()
                        .collect();
                    if assets.is_empty() {
                        st.push_toast("No audio clips to transcribe", false);
                        return;
                    }
                    for a in assets {
                        st.start_transcribing(a.id, a.path);
                    }
                })
                .build(k)
                .key("btn-transcribe"),
        )
        .child(
            Button::new("Remove pauses")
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
                .child(text("Spoken language").font(k.ty.small).color(t.text_secondary))
                .child(language_list(s, k, t)),
        )
        .child(actions);

    if let Some((asset_id, lo, hi)) = &s.selected_word_range {
        let a_id = asset_id.clone();
        let (a, b) = if lo <= hi { (*lo, *hi) } else { (*hi, *lo) };
        content = content.child(
            row()
                .w_full()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(t.accent_soft)
                .border(1.0, t.accent)
                .center_y()
                .justify_between()
                .child(
                    text(format!("{} words selected", b - a + 1))
                        .font(TextStyle::new(11.5, 500.0))
                        .color(t.text_primary),
                )
                .child(
                    row()
                        .role("button")
                        .label("Cut selected words")
                        .px(7.0)
                        .h(22.0)
                        .radius(4.0)
                        .fill(t.accent)
                        .center_y()
                        .on_press(move |st: &mut AppState| {
                            let _ = st.apply_edit(
                                "Cut words",
                                &[EditCommand::CutWords {
                                    asset: a_id.clone(),
                                    ranges: vec![(a, b)],
                                }],
                            );
                            st.selected_word_range = None;
                        })
                        .child(text("Cut").font(TextStyle::new(11.0, 500.0)).color(Color::WHITE)),
                ),
        );
    }

    let transcribed_assets: Vec<_> = p
        .assets
        .iter()
        .filter(|a| a.transcript.is_some())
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
                .child(text("No transcript yet").font(k.ty.ui_medium).color(t.text_primary))
                .child(
                    text("Click Transcribe to get word-timed captions you can click to seek or delete to cut.")
                        .font(k.ty.small)
                        .color(t.text_muted)
                        .wrap()
                        .align(rune::Align::Center),
                ),
        );
        return content;
    }

    for asset in transcribed_assets {
        let Some(tr) = &asset.transcript else { continue };
        let mut word_flow = row().w_full().gap(3.0).flex_wrap();
        for (i, w) in tr.words.iter().enumerate() {
            let aid = asset.id.clone();
            let aid_dbl = asset.id.clone();
            let is_selected = s
                .selected_word_range
                .as_ref()
                .is_some_and(|(a, lo, hi)| {
                    let (x, y) = if lo <= hi { (*lo, *hi) } else { (*hi, *lo) };
                    a == &asset.id && i >= x && i <= y
                });
            let is_editing = s
                .word_edit_target
                .as_ref()
                .is_some_and(|(a, idx)| a == &asset.id && *idx == i);

            if is_editing {
                let aid_sub = asset.id.clone();
                word_flow = word_flow.child(
                    el().w(84.0).child(
                        TextInput::new(&s.word_edit)
                            .on_edit(|st: &mut AppState| &mut st.word_edit)
                            .on_submit(move |st: &mut AppState, _| {
                                let new_text = st.word_edit.text.trim().to_string();
                                let _ = st.apply_edit(
                                    "Fix word",
                                    &[EditCommand::EditWord {
                                        asset: aid_sub.clone(),
                                        index: i,
                                        text: new_text,
                                    }],
                                );
                                st.word_edit_target = None;
                            })
                            .build(k),
                    ),
                );
                continue;
            }

            let word_frame = p.frames(w.start);
            let w_text = w.text.clone();
            let is_pause_before = i > 0 && (w.start - tr.words[i - 1].end) >= 0.5;
            if is_pause_before {
                let gap_s = w.start - tr.words[i - 1].end;
                word_flow = word_flow.child(
                    el().px(4.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(k.c.layer_03)
                        .child(
                            text(format!("{gap_s:.1}s"))
                                .font(mono_style(9.5))
                                .color(t.warning),
                        ),
                );
            }

            word_flow = word_flow.child(
                el().key(format!("word-{}-{i}", asset.id))
                    .role("button")
                    .px(3.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(if is_selected {
                        t.accent_soft
                    } else {
                        Color::TRANSPARENT
                    })
                    .border(
                        1.0,
                        if is_selected { t.accent } else { Color::TRANSPARENT },
                    )
                    .hover(k.c.hover)
                    .on_press(move |st: &mut AppState| {
                        st.seek(word_frame);
                        st.selected_word_range = match &st.selected_word_range {
                            Some((prev_a, lo, _)) if prev_a == &aid && *lo != i => {
                                Some((aid.clone(), *lo, i))
                            }
                            _ => Some((aid.clone(), i, i)),
                        };
                    })
                    .on_double_press(move |st: &mut AppState| {
                        st.word_edit_target = Some((aid_dbl.clone(), i));
                        st.word_edit = rune::TextEdit::new(&w_text);
                    })
                    .child(
                        text(w.text.clone())
                            .font(TextStyle::new(12.5, if is_selected { 500.0 } else { 400.0 }).lh(17.0))
                            .color(if is_selected {
                                t.text_primary
                            } else {
                                t.text_secondary
                            }),
                    ),
            );
        }

        content = content.child(
            section(&asset.name, t)
                .child(word_flow)
                .child(
                    text("Click seeks · Select a range then Delete cuts · Double-click fixes a word")
                        .font(TextStyle::new(10.5, 400.0))
                        .color(t.text_muted)
                        .wrap(),
                ),
        );
    }

    content
}

fn language_list(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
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
    labels: &[&'static str],
    active_idx: usize,
    k: &Kit,
    t: AiVideoTokens,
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
        .children(labels.iter().enumerate().map(|(i, lbl)| {
            let active = active_idx == i;
            let cb = on_pick.clone();
            row()
                .role("button")
                .label(*lbl)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .radius(4.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| cb(st, i))
                .child(
                    text(*lbl)
                        .font(TextStyle::new(11.0, if active { 600.0 } else { 400.0 }))
                        .color(if active { t.text_primary } else { t.text_secondary }),
                )
        }))
}

fn section(title: &str, t: AiVideoTokens) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            text(title.to_uppercase())
                .font(section_label_style())
                .color(t.text_muted),
        )
}

#[allow(clippy::too_many_arguments)]
fn slider_row(
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    readout: String,
    key: &'static str,
    k: &Kit,
    t: AiVideoTokens,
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
                .child(text(label).font(k.ty.small).color(t.text_secondary))
                .child(text(readout).font(mono_style(10.5)).color(t.text_muted)),
        )
        .child(
            Slider::new(key, value)
                .label(label)
                .hide_label()
                .range(min..=max)
                .fill()
                .on_change(move |st: &mut AppState, v: f32, done: bool| {
                    if done {
                        on_set(st, v);
                    }
                })
                .build(k),
        )
}

#[allow(clippy::too_many_arguments)]
fn grade_slider(
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    key: &'static str,
    k: &Kit,
    t: AiVideoTokens,
    update: impl Fn(ColorAdjust, f32) -> ColorAdjust + 'static,
) -> El {
    let readout = format!("{value:+.2}");
    slider_row(label, value, min, max, readout, key, k, t, move |st, v| {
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


