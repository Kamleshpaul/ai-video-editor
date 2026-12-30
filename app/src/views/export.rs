//! Export sheet modal dialog: platform presets (Instagram Reels, TikTok, YouTube Shorts, Custom),
//! name & folder, quality (720p/1080p/4K), fps, H.264/HEVC, progress with cancel, and completion
//! actions ("Show in Finder", "Copy file").

use crate::state::{AppState, ExportPhase, ExportPreset};
use crate::theme::{T3VideoTokens, icons, mono_style};
use rune::{Color, El, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Progress, TextInput,
};
use t3_video_media::ExportCodec;

pub fn view(s: &AppState, k: &Kit, t: T3VideoTokens, overlays: &mut Vec<El>) {
    if !s.export.open {
        return;
    }

    let proj = s.history.project();
    let title = match s.export.phase {
        ExportPhase::Configure => "Export video",
        ExportPhase::Running => "Exporting…",
        ExportPhase::Done => "Export complete",
    };

    let body = match s.export.phase {
        ExportPhase::Configure => {
            let presets = export_pills(
                "export-presets",
                &["Reels", "TikTok", "Shorts", "Custom"],
                s.export.preset.index(),
                k,
                t,
                |st, i| st.export.apply_preset(ExportPreset::from_index(i)),
            );

            let q_idx = match s.export.short_side {
                720 => 0,
                2160 => 2,
                _ => 1,
            };
            let quality = export_pills(
                "export-quality",
                &["720p", "1080p", "4K"],
                q_idx,
                k,
                t,
                |st, i| {
                    st.export.short_side = match i {
                        0 => 720,
                        2 => 2160,
                        _ => 1080,
                    };
                    st.export.preset = ExportPreset::Custom;
                },
            );

            let fps_idx = match s.export.fps {
                24 => 0,
                60 => 2,
                _ => 1,
            };
            let fps = export_pills(
                "export-fps",
                &["24 fps", "30 fps", "60 fps"],
                fps_idx,
                k,
                t,
                |st, i| {
                    st.export.fps = match i {
                        0 => 24,
                        2 => 60,
                        _ => 30,
                    };
                    st.export.preset = ExportPreset::Custom;
                },
            );

            let codec_idx = match s.export.codec {
                ExportCodec::H264 => 0,
                ExportCodec::Hevc => 1,
            };
            let codec = export_pills(
                "export-codec",
                &["H.264", "HEVC"],
                codec_idx,
                k,
                t,
                |st, i| {
                    st.export.codec = if i == 1 {
                        ExportCodec::Hevc
                    } else {
                        ExportCodec::H264
                    };
                    st.export.preset = ExportPreset::Custom;
                },
            );

            let folder_display = s.export.folder.display().to_string();

            let mut form = col()
                .w_full()
                .px(2.0)
                .pb(4.0)
                .gap(12.0)
                .child(field_row("Preset", presets, k, t))
                .child(
                    field_row(
                        "File name",
                        TextInput::new(&s.export.filename)
                            .on_edit(|st: &mut AppState| &mut st.export.filename)
                            .build(k)
                            .w_full()
                            .key("export-filename"),
                        k,
                        t,
                    ),
                )
                .child(
                    field_row(
                        "Folder",
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                row()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .h(30.0)
                                    .px(10.0)
                                    .radius(6.0)
                                    .center_y()
                                    .fill(k.c.layer_02)
                                    .border(1.0, t.border_hairline)
                                    .child(
                                        text(folder_display)
                                            .font(mono_style(11.0))
                                            .color(t.text_secondary)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                Button::new("Choose…")
                                    .variant(ButtonVariant::Neutral)
                                    .control_size(ControlSize::Regular)
                                    .on_press(|_: &mut AppState, tx: &mut Tx| {
                                        crate::keys::open_export_folder_dialog(tx);
                                    })
                                    .build(k)
                                    .key("export-choose-folder"),
                            ),
                        k,
                        t,
                    ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .child(col().grow(1.0).child(field_row("Quality", quality, k, t)))
                        .child(col().grow(1.0).child(field_row("Frame rate", fps, k, t))),
                )
                .child(field_row("Codec", codec, k, t))
                .child(
                    row()
                        .w_full()
                        .pt(4.0)
                        .pb(2.0)
                        .px(2.0)
                        .justify_between()
                        .child(
                            text(format!(
                                "{}×{} · {:.1} s",
                                proj.canvas.width,
                                proj.canvas.height,
                                proj.seconds(proj.duration())
                            ))
                            .font(mono_style(10.5))
                            .color(t.text_muted),
                        )
                        .child(
                            text("AAC 48 kHz · Rec.709")
                                .font(mono_style(10.5))
                                .color(t.text_muted),
                        ),
                );

            if let Some(err) = &s.export.error {
                form = form.child(
                    text(err.clone())
                        .font(k.ty.small)
                        .color(t.danger)
                        .wrap(),
                );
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
                            text(format!(
                                "Rendering {}",
                                s.export.filename.text.trim()
                            ))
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
                    text("Writing MP4 with fast-start headers. Keep T3 Video Editor open until it finishes.")
                        .font(k.ty.small)
                        .color(t.text_muted)
                        .wrap(),
                )
        }
        ExportPhase::Done => {
            let out_display = s
                .export
                .output_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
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
        }
    };

    let footer = match s.export.phase {
        ExportPhase::Configure => row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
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
        ExportPhase::Running => row()
            .w_full()
            .justify_end()
            .child(
                Button::new("Cancel export")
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
                Button::new("Show in Finder")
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
        .width(480.0)
        .fit()
        .child(body)
        .footer(footer)
        .on_close(|st: &mut AppState| {
            if st.export.phase != ExportPhase::Running {
                st.export.open = false;
            }
        })
        .build(k, overlays);
}

fn export_pills(
    key: &'static str,
    labels: &[&'static str],
    active_idx: usize,
    k: &Kit,
    t: T3VideoTokens,
    on_pick: impl Fn(&mut AppState, usize) + Clone + 'static,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(28.0)
        .padding(2.0)
        .gap(2.0)
        .radius(7.0)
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
                .radius(5.0)
                .center()
                .fill(if active { k.c.layer_04 } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| cb(st, i))
                .child(
                    text(*lbl)
                        .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                        .color(if active { t.text_primary } else { t.text_secondary }),
                )
        }))
}

fn field_row(label: &'static str, control: El, k: &Kit, t: T3VideoTokens) -> El {
    col()
        .w_full()
        .gap(5.0)
        .child(text(label).font(k.ty.small).color(t.text_secondary))
        .child(control)
}
