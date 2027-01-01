//! Dialogs for finding moved files, going back to earlier versions, and copying a project for
//! another computer.

use crate::files::{copy_file_count, open_copy_dest_dialog, open_find_dialog};
use crate::glyphs;
use crate::state::{AppState, format_secs};
use crate::theme::{GenshortsTokens, icons, mono_style};
use genshorts_core::AssetKind;
use rune::{El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Progress, Spinner};

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    missing_dialog(s, k, t, overlays);
    versions_dialog(s, k, t, overlays);
    copy_dialog(s, k, t, overlays);
}

fn missing_dialog(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.files.missing_open {
        return;
    }
    let project = s.history.project();
    let missing: Vec<_> = project.assets.iter().filter(|a| s.missing.contains(&a.id)).collect();

    let mut body = col().w_full().px(16.0).pt(2.0).pb(16.0).gap(12.0);
    body = body.child(
        text(if missing.len() == 1 {
            "One file couldn't be found where it was. Show Genshorts where it is now."
        } else {
            "These files couldn't be found where they were. Find one and Genshorts will look for the rest nearby."
        })
        .font(TextStyle::new(12.5, 400.0).lh(18.0))
        .color(t.text_secondary)
        .wrap(),
    );

    if let Some(note) = &s.files.missing_note {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(7.0)
                .radius(7.0)
                .center_y()
                .fill(t.accent_soft)
                .child(icon(&icons::CHECK, 13.0).color(t.accent_text))
                .child(text(note.clone()).font(k.ty.small).color(t.text_primary).wrap()),
        );
    }

    if let Some(err) = &s.files.missing_error {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(7.0)
                .radius(7.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.danger)
                .child(icon(&glyphs::ALERT, 13.0).color(t.danger))
                .child(text(err.clone()).font(k.ty.small).color(t.danger).grow(1.0).min_w(0.0).wrap()),
        );
    }

    let mut list = col().w_full().gap(6.0);
    for asset in &missing {
        let id = asset.id.clone();
        let kind = asset.kind;
        let display = asset
            .path
            .file_name()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| asset.name.clone());
        let folder = asset
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(crate::os::short_path)
            .unwrap_or_default();
        let busy = s.files.missing_finding.as_deref() == Some(asset.id.as_str());
        let any_busy = s.files.missing_finding.is_some();
        let mark = match kind {
            AssetKind::Video => &icons::FILM,
            AssetKind::Image => &icons::IMAGE,
            AssetKind::Audio => &icons::MUSIC,
        };
        let pick_name = display.clone();
        list = list.child(
            row()
                .key(format!("missing-row-{}", asset.id))
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(10.0)
                .radius(8.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .child(icon(mark, 15.0).color(t.text_secondary))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(display).font(TextStyle::new(12.5, 500.0)).color(t.text_primary).truncate())
                        .children((!folder.is_empty()).then(|| {
                            text(folder).font(k.ty.small).color(t.text_muted).truncate()
                        })),
                )
                .child(if busy {
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(Spinner::new().size(13.0).build(k))
                        .child(text("Looking…").font(k.ty.small).color(t.text_muted))
                } else {
                    Button::new("Find")
                        .leading(icon(&icons::SEARCH, 12.0).color(t.text_secondary))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(any_busy)
                        .on_press(move |_: &mut AppState, tx: &mut Tx| {
                            open_find_dialog(id.clone(), kind, pick_name.clone(), tx);
                        })
                        .build(k)
                        .key(format!("missing-find-{}", asset.id))
                }),
        );
    }

    if !missing.is_empty() {
        body = body.child(
            col()
                .key("missing-list")
                .w_full()
                .max_h(300.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        );
    }

    let footer = row()
        .w_full()
        .justify_end()
        .child(
            Button::new("Not now")
                .leading(icon(&icons::CLOSE, 12.0).color(t.text_secondary))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.close_missing_dialog())
                .build(k)
                .key("missing-not-now"),
        );

    Dialog::new("missing-dialog", "Some files have moved")
        .open(true)
        .width(480.0)
        .fit()
        .child(body)
        .footer(footer)
        .on_close(|st: &mut AppState| st.close_missing_dialog())
        .build(k, overlays);
}

fn versions_dialog(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.files.versions_open {
        return;
    }
    let blocked = s.version_block_reason();
    let mut body = col().w_full().px(16.0).pt(2.0).pb(16.0).gap(12.0);
    body = body.child(
        text("Your current version is saved before going back, so you can return to it.")
            .font(TextStyle::new(12.5, 400.0).lh(18.0))
            .color(t.text_secondary)
            .wrap(),
    );

    if let Some(reason) = blocked {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(7.0)
                .radius(7.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .child(icon(&glyphs::ALERT, 13.0).color(t.warning))
                .child(text(reason).font(k.ty.small).color(t.warning).grow(1.0).min_w(0.0).wrap()),
        );
    }

    if let Some(err) = &s.files.versions_error {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(7.0)
                .radius(7.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.danger)
                .child(icon(&glyphs::ALERT, 13.0).color(t.danger))
                .child(text(err.clone()).font(k.ty.small).color(t.danger).grow(1.0).min_w(0.0).wrap()),
        );
    }

    if s.project_path.is_none() {
        body = body.child(
            col()
                .w_full()
                .py(28.0)
                .items_center()
                .gap(6.0)
                .child(icon(&glyphs::CLOCK, 20.0).color(t.text_muted))
                .child(text("Save this project first to keep earlier versions.").font(k.ty.ui_compact).color(t.text_muted)),
        );
    } else if s.files.versions_loading {
        body = body.child(
            row()
                .w_full()
                .py(28.0)
                .center()
                .gap(8.0)
                .child(Spinner::new().size(13.0).build(k))
                .child(text("Looking for earlier versions…").font(k.ty.ui_compact).color(t.text_muted)),
        );
    } else if s.files.versions.is_empty() {
        body = body.child(
            col()
                .w_full()
                .py(28.0)
                .items_center()
                .gap(6.0)
                .child(icon(&glyphs::CLOCK, 20.0).color(t.text_muted))
                .child(text("No earlier versions yet. Copies are saved as you work.").font(k.ty.ui_compact).color(t.text_muted)),
        );
    } else {
        let mut list = col().w_full().gap(6.0);
        let disabled = blocked.is_some() || s.files.versions_restoring;
        for (i, entry) in s.files.versions.iter().enumerate() {
            let entry_clone = entry.clone();
            let clips_label = match entry.clips {
                0 => "Empty".to_string(),
                1 => "1 clip".to_string(),
                n => format!("{n} clips"),
            };
            let detail = if entry.clips == 0 {
                clips_label
            } else {
                format!("{} · {clips_label}", format_secs(entry.seconds))
            };
            list = list.child(
                row()
                    .key(format!("version-row-{i}"))
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(10.0)
                    .radius(8.0)
                    .center_y()
                    .fill(k.c.layer_02)
                    .border(1.0, t.border_hairline)
                    .child(icon(&glyphs::CLOCK, 14.0).color(t.text_secondary))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(entry.when.clone()).font(TextStyle::new(12.5, 500.0)).color(t.text_primary))
                            .child(text(detail).font(mono_style(10.5)).color(t.text_muted)),
                    )
                    .child(
                        Button::new("Go back to this")
                            .leading(icon(&icons::UNDO, 12.0).color(t.text_secondary))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .disabled(disabled)
                            .on_press(move |st: &mut AppState| st.restore_version(entry_clone.clone()))
                            .build(k)
                            .key(format!("version-restore-{i}")),
                    ),
            );
        }
        body = body.child(
            col()
                .key("versions-list")
                .w_full()
                .max_h(320.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        );
    }

    let footer = row()
        .w_full()
        .justify_end()
        .child(
            Button::new("Close")
                .leading(icon(&icons::CLOSE, 12.0).color(t.text_secondary))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.files.versions_open = false)
                .build(k)
                .key("versions-close"),
        );

    Dialog::new("versions-dialog", "Earlier versions")
        .open(true)
        .width(460.0)
        .fit()
        .child(body)
        .footer(footer)
        .on_close(|st: &mut AppState| st.files.versions_open = false)
        .build(k, overlays);
}

fn copy_dialog(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.files.copy_open {
        return;
    }
    let project = s.history.project();
    let count = copy_file_count(project);
    let summary = match count {
        0 => "Copies the project into one folder you can open on Mac or Windows.".to_string(),
        1 => "Copies the project and its 1 file into one folder for Mac or Windows.".to_string(),
        n => format!("Copies the project and its {n} files into one folder for Mac or Windows."),
    };

    let body = if s.files.copy_running {
        let pct = (s.files.copy_progress * 100.0).round() as u32;
        col()
            .w_full()
            .px(16.0)
            .pt(6.0)
            .pb(18.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text(s.files.copy_status.clone()).font(k.ty.ui_medium).color(t.text_primary))
                    .child(text(format!("{pct}%")).font(mono_style(12.0)).color(t.text_secondary)),
            )
            .child(Progress::new(Some(s.files.copy_progress)).build(k).key("copy-progress-bar"))
            .child(text("Chats are not included.").font(k.ty.small).color(t.text_muted))
    } else {
        let dest_text = s
            .files
            .copy_dest
            .as_deref()
            .map(crate::os::short_path)
            .unwrap_or_else(|| "Choose a folder".into());
        let mut form = col()
            .w_full()
            .px(16.0)
            .pt(2.0)
            .pb(18.0)
            .gap(14.0)
            .child(
                row()
                    .gap(10.0)
                    .center_y()
                    .child(icon(&glyphs::COMPUTER, 16.0).color(t.text_secondary))
                    .child(text(summary).font(TextStyle::new(12.5, 400.0).lh(18.0)).color(t.text_secondary).grow(1.0).min_w(0.0).wrap()),
            )
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(text("Save copy in").font(k.ty.small).color(t.text_secondary))
                    .child(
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
                                text(dest_text)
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
                                    .on_press(|_: &mut AppState, tx: &mut Tx| open_copy_dest_dialog(tx))
                                    .build(k)
                                    .key("copy-choose-folder"),
                            ),
                    ),
            )
            .child(
                text("Chats are not included.")
                    .font(k.ty.small)
                    .color(t.text_muted),
            );
        if let Some(err) = &s.files.copy_error {
            form = form.child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .gap(7.0)
                    .radius(7.0)
                    .center_y()
                    .fill(k.c.layer_02)
                    .border(1.0, t.danger)
                    .child(icon(&glyphs::ALERT, 13.0).color(t.danger))
                    .child(text(err.clone()).font(k.ty.small).color(t.danger).grow(1.0).min_w(0.0).wrap()),
            );
        }
        form
    };

    let footer = if s.files.copy_running {
        row().w_full().justify_end().child(
            Button::new("Cancel")
                .leading(icon(&icons::STOP, 12.0).color(t.text_secondary))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.cancel_copy_project())
                .build(k)
                .key("copy-cancel-btn"),
        )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .leading(icon(&icons::CLOSE, 12.0).color(t.text_secondary))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.files.copy_open = false)
                    .build(k)
                    .key("copy-dismiss-btn"),
            )
            .child(
                Button::new("Copy")
                    .leading(icon(&icons::COPY, 13.0).color(rune::Color::WHITE))
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .disabled(s.files.copy_dest.is_none())
                    .on_press(|st: &mut AppState| st.start_copy_project())
                    .build(k)
                    .key("copy-confirm-btn"),
            )
    };

    Dialog::new("copy-dialog", "Copy for another computer")
        .open(true)
        .width(460.0)
        .fit()
        .child(body)
        .footer(footer)
        .on_close(|st: &mut AppState| {
            if !st.files.copy_running {
                st.files.copy_open = false;
            }
        })
        .build(k, overlays);
}

#[allow(dead_code)]
fn _unused_el() -> El {
    el()
}
