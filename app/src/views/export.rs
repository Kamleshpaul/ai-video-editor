//! The export window: what comes out and where it goes, progress, then what to do with the file.

use crate::glyphs;
use crate::state::{AppState, ExportPhase, ExportPreset, format_secs};
use crate::theme::{GenshortsTokens, icons, mono_style};
use rune::{Color, El, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Progress, TextInput,
};
use genshorts_media::ExportCodec;

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.export.open {
        return;
    }

    let title = match s.export.phase {
        ExportPhase::Configure => "Export video",
        ExportPhase::Running => "Exporting…",
        ExportPhase::Done => "Export complete",
    };

    let body = match s.export.phase {
        ExportPhase::Configure => {
            let mut form = col()
                .w_full()
                .gap(18.0)
                .child(summary(s, k, t))
                .child(platforms(s, k, t));
            if s.export.preset == ExportPreset::Custom {
                form = form.child(field_row("Quality", quality_cards(s, k, t), k, t)).child(fine_settings(s, k, t));
            }
            form = form.child(field_row("Save to", save_to(s, k, t), k, t));
            if !s.export.checks.is_empty() {
                form = form.child(checks_box(&s.export.checks, k, t));
            }
            if let Some(err) = &s.export.error {
                form = form.child(text(err.clone()).font(k.ty.small).color(t.danger).wrap());
            }
            form
        }
        ExportPhase::Running => {
            let pct = (s.export.progress * 100.0).round() as u32;
            col()
                .w_full()
                .py(12.0)
                .gap(12.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(s.export.full_output_path().file_name().unwrap_or_default().to_string_lossy().into_owned())
                            .font(k.ty.ui_medium)
                            .color(t.text_primary),
                        )
                        .child(
                            text(format!("{pct}%"))
                                .font(mono_style(12.0))
                                .color(t.text_secondary),
                        ),
                )
                .child(Progress::new(Some(s.export.progress)).build(k).key("export-progress-bar"))
                .child(
                    text("Keep Genshorts open until it finishes.")
                        .font(k.ty.small)
                        .color(t.text_muted)
                        .wrap(),
                )
        }
        ExportPhase::Done => {
            let credits = credits(s);
            let out_display = s.export.output_path.as_deref().map(crate::os::short_path).unwrap_or_default();
            col()
                .w_full()
                .py(10.0)
                .gap(12.0)
                .items_center()
                .child(
                    el().size(40.0, 40.0)
                        .radius(20.0)
                        .fill(t.accent_soft)
                        .center()
                        .child(icon(&icons::CHECK, 20.0).color(t.accent_text)),
                )
                .child(
                    text("Your video is ready")
                        .font(TextStyle::new(15.0, 500.0))
                        .color(t.text_primary),
                )
                .child(
                    text(out_display)
                        .font(mono_style(11.0))
                        .color(t.text_muted)
                        .truncate(),
                )
                .children((!credits.is_empty()).then(|| credits_box(credits, k, t)))
        }
    };

    let footer = match s.export.phase {
        ExportPhase::Configure => {
            let cover_name = s.history.project().name.clone();
            row()
                .w_full()
                .gap(8.0)
                .justify_between()
                .center_y()
                .child(
                    Button::new("Save a cover")
                        .leading(icon(&glyphs::PHOTO_CAMERA, 13.0).color(t.text_secondary))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Regular)
                        .on_press(move |_: &mut AppState, tx: &mut Tx| {
                            crate::cover::open_save_dialog(&cover_name, tx);
                        })
                        .build(k)
                        .key("export-cover-btn"),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            Button::new("Cancel")
                                .leading(icon(&icons::CLOSE, 13.0).color(t.text_secondary))
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Regular)
                                .on_press(|st: &mut AppState| st.export.open = false)
                                .build(k)
                                .key("export-cancel-btn"),
                        )
                        .child(
                            Button::new("Export")
                                .variant(ButtonVariant::Contrast)
                                .control_size(ControlSize::Regular)
                                .leading(icon(&icons::EXPORT, 13.0).color(Color::WHITE))
                                .on_press(|st: &mut AppState| st.start_export())
                                .build(k)
                                .key("export-confirm-btn"),
                        ),
                )
        }
        ExportPhase::Running => row()
            .w_full()
            .justify_end()
            .child(
                Button::new("Cancel export")
                    .leading(icon(&icons::STOP, 13.0).color(t.text_secondary))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.cancel_export())
                    .build(k)
                    .key("export-abort-btn"),
            ),
        ExportPhase::Done => row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Copy file")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .leading(icon(&icons::COPY, 13.0).color(t.text_secondary))
                    .on_press(|st: &mut AppState| {
                        if let (Some(sender), Some(path)) =
                            (st.jobs_sender(), st.export.output_path.clone())
                        {
                            crate::jobs::spawn_copy_file_to_clipboard(sender, path);
                        }
                    })
                    .build(k)
                    .key("export-copy-btn"),
            )
            .child(
                Button::new(crate::os::SHOW_FILE)
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .leading(icon(&icons::FOLDER, 13.0).color(Color::WHITE))
                    .on_press(|st: &mut AppState, tx: &mut Tx| {
                        if let Some(path) = &st.export.output_path {
                            let _ = tx.reveal_path(path);
                        }
                    })
                    .build(k)
                    .key("export-reveal-btn"),
            ),
    };

    Dialog::new("export-dialog", title)
        .open(true)
        .width(460.0)
        .fit()
        .child(col().w_full().px(16.0).pt(2.0).pb(18.0).child(body))
        .footer(footer)
        .on_close(|st: &mut AppState| {
            if st.export.phase != ExportPhase::Running {
                st.export.open = false;
            }
        })
        .build(k, overlays);
}

/// Whom to name in the post: the makers of downloaded sounds that are on the timeline.
fn credits(s: &AppState) -> String {
    let p = s.history.project();
    let used = |id: &str| p.tracks.iter().flat_map(|t| &t.clips).any(|c| c.asset_id().is_some_and(|a| *a == *id));
    let lines: Vec<&str> = p.assets.iter().filter(|a| used(&a.id)).filter_map(|a| a.credit.as_deref()).collect();
    lines.join("\n")
}

fn credits_box(credits: String, k: &Kit, t: GenshortsTokens) -> El {
    col()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text("Add this to your post's description").font(k.ty.ui_medium).color(t.text_primary))
                .child(
                    Button::new("Copy")
                        .leading(icon(&icons::COPY, 12.0).color(t.text_secondary))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press({
                            let credits = credits.clone();
                            move |st: &mut AppState, tx: &mut Tx| {
                                tx.copy(credits.clone());
                                st.push_toast("Copied the credits", false);
                            }
                        })
                        .build(k)
                        .key("export-copy-credits"),
                ),
        )
        .child(text(credits).font(k.ty.small).color(t.text_secondary).wrap())
}

/// Name and length beside a picture of the video in its own shape.
fn summary(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();
    let shape = p.canvas.width.max(1) as f32 / p.canvas.height.max(1) as f32;
    let (w, h) = if shape < 1.0 { (72.0 * shape, 72.0) } else { (96.0, 96.0 / shape) };
    let poster = p
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .filter_map(|clip| s.asset_posters.get(clip.asset_id()?))
        .next();
    let mut picture = el().size(w, h).radius(6.0).clip_rounded(6.0).fill(t.surface_stage).center();
    picture = match poster {
        Some(px) => picture.child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fill)),
        None => picture.child(icon(&icons::FILM, 16.0).color(t.text_muted)),
    };
    let side = p.canvas.width.min(p.canvas.height).max(1);
    let scaled = |v: u32| (f64::from(v) * f64::from(s.export.short_side) / f64::from(side)).round() as u32;
    let about = format!(
        "{} · {} × {}",
        format_secs(p.seconds(p.duration())),
        scaled(p.canvas.width),
        scaled(p.canvas.height)
    );
    row().w_full().gap(14.0).center_y().child(picture).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(7.0)
            .child(
                TextInput::new(&s.export.filename)
                    .label("File name")
                    .on_edit(|st: &mut AppState| &mut st.export.filename)
                    .build(k)
                    .w_full()
                    .key("export-filename"),
            )
            .child(text(about).font(TextStyle::new(12.0, 400.0)).color(t.text_muted).px(2.0)),
    )
}

fn quality_cards(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut cards = row().w_full().gap(8.0);
    for (side, name, note) in [(720, "720p", "Small file"), (1080, "1080p", "Best for reels"), (2160, "4K", "Large file")] {
        let active = s.export.short_side == side;
        cards = cards.child(
            col()
                .key(format!("export-quality-{side}"))
                .role("button")
                .label(format!("{name}, {note}"))
                .grow(1.0)
                .w(0.0)
                .px(12.0)
                .py(9.0)
                .gap(2.0)
                .radius(8.0)
                .fill(if active { t.accent_soft } else { k.c.layer_02 })
                .border(1.0, if active { t.accent } else { t.border_hairline })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| st.export.short_side = side)
                .child(text(name).font(TextStyle::new(13.0, 600.0)).color(t.text_primary))
                .child(text(note).font(TextStyle::new(11.5, 400.0)).color(t.text_secondary)),
        );
    }
    cards
}

fn save_to(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    row()
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(5.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .child(icon(&icons::FOLDER, 13.0).color(t.text_muted))
        .child(
            text(crate::os::short_path(&s.export.folder))
                .font(TextStyle::new(12.5, 450.0))
                .color(t.text_primary)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            Button::new("Change…")
                .leading(icon(&glyphs::PENCIL, 12.0).color(t.text_secondary))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|_: &mut AppState, tx: &mut Tx| crate::keys::open_export_folder_dialog(tx))
                .build(k)
                .key("export-choose-folder"),
        )
}

fn platforms(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let chosen = ExportPreset::ALL.iter().position(|p| *p == s.export.preset).unwrap_or(0);
    let tabs = export_pills("export-presets", &[(Some(&icons::BRAND_REEL), "Reels"), (Some(&icons::PLAY), "Shorts"), (Some(&icons::MUSIC), "TikTok"), (Some(&icons::SLIDERS), "Custom")], chosen, k, t, |st, i| {
        st.export.apply_preset(ExportPreset::ALL[i]);
    });
    let canvas = s.history.project().canvas;
    let mut part = col().w_full().gap(8.0).child(tabs);
    if s.export.preset != ExportPreset::Custom && canvas.width >= canvas.height {
        part = part.child(
            text("This is made for upright video. Yours isn't: change its shape at the top of the window.")
                .font(TextStyle::new(11.5, 400.0).lh(16.0))
                .color(t.warning)
                .wrap(),
        );
    }
    part
}

fn fine_settings(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    const RATES: [u32; 3] = [24, 30, 60];
    let rate = RATES.iter().position(|r| *r == s.export.fps).unwrap_or(1);
    let rates = export_pills("export-fps", &[(None, "24"), (None, "30"), (None, "60")], rate, k, t, |st, i| st.export.fps = RATES[i]);
    let hevc = s.export.codec == ExportCodec::Hevc;
    let codec = export_pills("export-codec", &[(None, "H.264"), (None, "HEVC")], usize::from(hevc), k, t, |st, i| {
        st.export.codec = if i == 1 { ExportCodec::Hevc } else { ExportCodec::H264 };
    });
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(col().grow(1.0).w(0.0).child(field_row("Frames per second", rates, k, t)))
                .child(col().grow(1.0).w(0.0).child(field_row("Format", codec, k, t))),
        )
        .child(
            text("H.264 plays everywhere. HEVC makes smaller files for newer devices.")
                .font(TextStyle::new(11.5, 400.0))
                .color(t.text_muted),
        )
}

fn export_pills(
    key: &'static str,
    labels: &[(Option<&'static rune::Icon>, &'static str)],
    active_idx: usize,
    k: &Kit,
    t: GenshortsTokens,
    on_pick: impl Fn(&mut AppState, usize) + Clone + 'static,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(32.0)
        .padding(2.0)
        .gap(2.0)
        .radius(7.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .children(labels.iter().enumerate().map(|(i, &(mark, lbl))| {
            let active = active_idx == i;
            let cb = on_pick.clone();
            row()
                .key(format!("{key}-{lbl}"))
                .role("button")
                .label(lbl)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .gap(5.0)
                .radius(5.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| cb(st, i))
                .children(mark.map(|m| icon(m, 13.0).color(if active { t.accent_text } else { t.text_muted })))
                .child(
                    text(lbl)
                        .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                        .color(if active { t.text_primary } else { t.text_secondary }),
                )
        }))
}

fn field_row(label: &'static str, control: El, k: &Kit, t: GenshortsTokens) -> El {
    col()
        .w_full()
        .gap(7.0)
        .child(text(label).font(k.ty.small).color(t.text_secondary))
        .child(control)
}

/// Up to 3 quick findings in the export dialog; pressing one closes the dialog and jumps there.
fn checks_box(checks: &[genshorts_core::Finding], k: &Kit, t: GenshortsTokens) -> El {
    use genshorts_core::FindingSeverity;
    let mut box_col = col()
        .key("export-checks")
        .w_full()
        .padding(6.0)
        .gap(2.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline);

    for (i, finding) in checks.iter().take(3).enumerate() {
        let color = if finding.severity == FindingSeverity::MustFix {
            t.danger
        } else {
            t.warning
        };
        let jump_s = finding.time;
        box_col = box_col.child(
            row()
                .key(format!("export-check-{i}"))
                .role("button")
                .label(format!("{} at {}", finding.message, format_secs(jump_s)))
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .justify_between()
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    st.export.open = false;
                    st.pause();
                    let frame = st.history.project().frames(jump_s);
                    st.seek(frame);
                })
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(icon(&glyphs::ALERT, 13.0).color(color))
                        .child(
                            text(finding.message.clone())
                                .font(TextStyle::new(12.0, 400.0).lh(16.0))
                                .color(t.text_primary)
                                .truncate(),
                        ),
                )
                .child(
                    text(format_secs(jump_s))
                        .font(mono_style(11.0))
                        .color(t.text_muted),
                ),
        );
    }

    if checks.len() > 3 {
        let extra = checks.len() - 3;
        box_col = box_col.child(
            text(format!("and {extra} more"))
                .font(k.ty.small)
                .color(t.text_muted)
                .px(8.0)
                .py(2.0),
        );
    }
    box_col
}
