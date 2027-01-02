//! Titlebar with traffic lights inline: project name (inline rename), undo/redo, aspect menu,
//! recent projects menu, inspector toggle, and prominent Export button.

use crate::glyphs;
use crate::projects::{RENAME_KEY, Screen};
use crate::state::{AppState, AspectPreset};
use crate::theme::{GenshortsTokens, Theme, icons};
use rune::{Align, Color, El, Side, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, TextInput};
use genshorts_core::EditCommand;

pub const TITLEBAR_H: f32 = 42.0;

/// The two places outside a project.
fn places(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let place = |key: &'static str, label: &'static str, picture, on: bool| {
        row()
            .key(key)
            .role("tab")
            .label(label)
            .h(26.0)
            .px(9.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .fill(if on { t.accent_soft } else { Color::TRANSPARENT })
            .hover(k.c.hover)
            .child(icon(picture, 13.0).color(if on { t.accent_text } else { t.text_muted }))
            .child(text(label).font(TextStyle::new(12.5, 500.0)).color(if on { t.text_primary } else { t.text_secondary }))
    };
    let library = s.screen == Screen::Library;
    row()
        .key("places")
        .role("tablist")
        .ml(14.0)
        .gap(4.0)
        .center_y()
        .child(place("place-projects", "Projects", &icons::HOME, !library).on_press(|st: &mut AppState| {
            if st.screen != Screen::Home {
                st.go_home();
            }
        }))
        .child(
            place("place-library", "Media library", &glyphs::LIBRARY, library)
                .on_press(|st: &mut AppState| {
                    if st.screen != Screen::Library {
                        st.open_library();
                    }
                })
                .children(if library { None } else { library_dot(s, t) }),
        )
}

/// The library's AI is at work, or has something to show.
fn library_dot(s: &AppState, t: GenshortsTokens) -> Option<El> {
    let (color, says) = match s.library_news() {
        (_, true) => (t.success, "Something new"),
        (true, _) => (t.accent, "Working"),
        _ => return None,
    };
    Some(el().key("library-dot").label(says).size(6.0, 6.0).radius(3.0).fill(color))
}

fn library_button(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let button = IconButton::new(&glyphs::LIBRARY)
        .label("Media library")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.open_library())
        .build(k)
        .key("btn-library");
    row().center_y().child(button).children(library_dot(s, t))
}

pub fn view(
    s: &AppState,
    k: &Kit,
    t: GenshortsTokens,
    insets: rune::ChromeInsets,
    overlays: &mut Vec<El>,
) -> El {
    // Keep clear of the window's own buttons: on the left on a Mac (76 pt fallback for headless
    // snapshots), on the right on Windows.
    let traffic_pad = if insets.leading > 1.0 { insets.leading + 8.0 } else if cfg!(windows) { 12.0 } else { 78.0 };
    let trailing_pad = insets.trailing + 12.0;

    let theme_btn = theme_button(s, k, t, overlays);
    if s.screen != Screen::Editor {
        return row()
            .key("titlebar")
            .role("banner")
            .w_full()
            .h(TITLEBAR_H)
            .pl(traffic_pad)
            .pr(trailing_pad)
            .center_y()
            .fill(t.surface_chrome)
            .window_drag()
            .gap(6.0)
            .child(icon(&icons::LOGO, 15.0).color(t.text_primary))
            .child(text("Genshorts").font(TextStyle::new(13.0, 500.0).lh(18.0)).color(t.text_secondary))
            .children((s.screen != Screen::Welcome).then(|| places(s, k, t)))
            .child(el().grow(1.0))
            .child(theme_btn);
    }

    let proj = s.history.project();
    let current_aspect = AspectPreset::from_canvas(proj.canvas.width, proj.canvas.height);

    // Inline rename or clickable project name + subtle recent indicator.
    let title_el = if s.renaming_project {
        row()
            .key("title-rename-wrap")
            .w(180.0)
            .center_y()
            .child(
                TextInput::new(&s.rename_edit)
                    .on_edit(|st: &mut AppState| &mut st.rename_edit)
                    .on_submit(|st: &mut AppState, _| st.finish_renaming())
                    .on_blur(|st: &mut AppState, _| st.finish_renaming())
                    .build(k)
                    .key(RENAME_KEY)
                    .w_full(),
            )
    } else {
        row()
            .key("title-name-btn")
            .role("button")
            .label("Rename project")
            .h(26.0)
            .px(8.0)
            .gap(6.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover)
            .on_press(|st: &mut AppState, tx: &mut Tx| st.start_renaming(tx))
            .child(icon(&icons::MARK, 14.0).color(t.text_secondary))
            .child(
                text(proj.name.clone())
                    .font(TextStyle::new(13.0, 500.0).lh(18.0))
                    .color(t.text_primary)
                    .single_line(),
            )
    };

    let recent_trigger = IconButton::new(&icons::CHEVRON_DOWN)
        .label("Recent projects")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| {
            st.recent_menu_open = !st.recent_menu_open;
            st.aspect_menu_open = false;
            st.theme_menu_open = false;
        })
        .build(k)
        .key("recent-projects-trigger");

    if s.recent_menu_open {
        let mut menu = menu("recent-projects-menu", 240.0, k, t)
            .child(menu_row(&icons::HOME, "All projects", "", k, t, |st, _| {
                st.recent_menu_open = false;
                st.go_home();
            }))
            .child(menu_row(&icons::PLUS, "New project", crate::os::shortcut("N"), k, t, |st, _| {
                st.new_project();
                st.recent_menu_open = false;
            }))
            .child(menu_row(&icons::FOLDER, "Open project…", crate::os::shortcut("O"), k, t, |st, tx| {
                st.recent_menu_open = false;
                crate::keys::open_project_dialog(tx);
            }))
            .child(menu_row(&icons::UPLOAD, "Import media…", crate::os::shortcut("I"), k, t, |st, tx| {
                st.recent_menu_open = false;
                st.open_import(tx);
            }))
            .child(el().w_full().h(1.0).my(3.0).fill(t.border_hairline))
            .child(menu_row(&glyphs::CLOCK, "Earlier versions", "", k, t, |st, _| {
                st.recent_menu_open = false;
                st.open_versions_dialog();
            }))
            .child(menu_row(&glyphs::COMPUTER, "Copy for another computer", "", k, t, |st, _| {
                st.recent_menu_open = false;
                st.open_copy_project_dialog();
            }));
        if !s.recent_projects.is_empty() {
            menu = menu.child(el().w_full().h(1.0).my(3.0).fill(t.border_hairline));
            for p in s.recent_projects.iter().filter(|p| s.project_path.as_ref() != Some(*p)).take(6) {
                let path = p.clone();
                // Its own name, which the file's may no longer be.
                let card = s.shelf.cards.iter().find(|c| c.path == *p);
                let name = card.map_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), |c| c.name.clone());
                menu = menu.child(
                    row()
                        .w_full()
                        .h(26.0)
                        .px(8.0)
                        .radius(5.0)
                        .center_y()
                        .hover(k.c.hover)
                        .on_press(move |st: &mut AppState| {
                            st.recent_menu_open = false;
                            st.open_project_file(path.clone());
                        })
                        .gap(8.0)
                        .child(icon(&icons::FILM, 13.0).color(t.text_muted))
                        .child(text(name).font(k.ty.ui_compact).color(t.text_primary).truncate()),
                );
            }
        }
        overlays.push(
            el().key("recent-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.recent_menu_open = false),
        );
        overlays.push(menu.anchored("recent-projects-trigger", Side::Bottom, Align::Start, 6.0));
    }

    let left = row()
        .key("titlebar-left")
        .gap(2.0)
        .center_y()
        .child(
            IconButton::new(&icons::HOME)
                .label("All projects")
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.go_home())
                .build(k)
                .key("btn-home"),
        )
        .child(library_button(s, k, t))
        .child(title_el)
        .child(recent_trigger)
        .children((!super::tabs::shown(s)).then(|| {
            IconButton::new(&icons::PLUS)
                .label("New project in a tab")
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.new_project())
                .build(k)
                .key("btn-new-tab")
        }));

    // Center: Undo / Redo + saved status dot
    let can_undo = s.history.undo_label().is_some();
    let can_redo = s.history.redo_label().is_some();
    let undo_btn = IconButton::new(&icons::UNDO)
        .label(
            s.history
                .undo_label()
                .map(|l| format!("Undo {l}"))
                .unwrap_or_else(|| "Undo".into()),
        )
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(!can_undo || s.youtube.active.is_some())
        .on_press(|st: &mut AppState| {
            st.undo();
        })
        .build(k)
        .key("btn-undo");
    let redo_btn = IconButton::new(&icons::REDO)
        .label(
            s.history
                .redo_label()
                .map(|l| format!("Redo {l}"))
                .unwrap_or_else(|| "Redo".into()),
        )
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(!can_redo || s.youtube.active.is_some())
        .on_press(|st: &mut AppState| {
            st.redo();
        })
        .build(k)
        .key("btn-redo");

    let captioning = s.transcription_status();
    let saved_hint = captioning.as_deref().filter(|_| !s.save_failed).or(s.saving_status());

    let mut center = row()
        .key("titlebar-center")
        .gap(4.0)
        .center_y()
        .child(undo_btn)
        .child(redo_btn);
    if let Some(hint) = saved_hint {
        center = center
            .child(el().w(6.0))
            .child(text(hint).font(TextStyle::new(11.0, 400.0)).color(t.text_muted));
    }

    // Right: aspect picker, inspector toggle, prominent Export button.
    let aspect_btn = row()
        .key("aspect-trigger")
        .role("button")
        .label("Canvas aspect ratio")
        .h(26.0)
        .px(8.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .hover(k.c.hover)
        .on_press(|st: &mut AppState| {
            st.aspect_menu_open = !st.aspect_menu_open;
            st.recent_menu_open = false;
            st.theme_menu_open = false;
        })
        .child(icon(glyphs::shape(current_aspect), 13.0).color(t.text_secondary))
        .child(
            text(current_aspect.label())
                .font(TextStyle::new(12.0, 500.0))
                .color(t.text_primary),
        )
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.text_muted));

    if s.aspect_menu_open {
        let mut menu = menu("aspect-menu", 176.0, k, t);
        for preset in AspectPreset::ALL {
            let active = preset == current_aspect;
            let (w, h) = preset.size();
            menu = menu.child(
                row()
                    .w_full()
                    .h(28.0)
                    .px(8.0)
                    .radius(5.0)
                    .center_y()
                    .justify_between()
                    .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
                    .hover(k.c.hover)
                    .on_press(move |st: &mut AppState| {
                        st.aspect_menu_open = false;
                        let _ = st.apply_edit(
                            &format!("Set aspect {}", preset.short_label()),
                            &[EditCommand::SetCanvas {
                                width: Some(w),
                                height: Some(h),
                                fps: None,
                                background: None,
                            }],
                        );
                    })
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(icon(glyphs::shape(preset), 13.0).color(t.text_secondary))
                            .child(text(preset.label()).font(k.ty.ui_compact).color(t.text_primary)),
                    )
                    .child(
                        text(format!("{w}×{h}"))
                            .font(crate::theme::mono_style(10.0))
                            .color(t.text_muted),
                    ),
            );
        }
        overlays.push(
            el().key("aspect-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.aspect_menu_open = false),
        );
        overlays.push(menu.anchored("aspect-trigger", Side::Bottom, Align::End, 6.0));
    }

    let inspector_btn = IconButton::new(&icons::PANEL_RIGHT)
        .label(if s.inspector_open { "Hide inspector" } else { "Show inspector" })
        .variant(if s.inspector_open {
            IconButtonVariant::Neutral
        } else {
            IconButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| {
            st.inspector_open = !st.inspector_open;
        })
        .build(k)
        .key("btn-toggle-inspector");

    let export_btn = Button::new("Export")
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Small)
        .leading(icon(&icons::EXPORT, 13.0).color(Color::WHITE))
        .on_press(|st: &mut AppState| st.open_export())
        .build(k)
        .key("btn-export");

    let mut right = row()
        .key("titlebar-right")
        .gap(8.0)
        .center_y();
    if s.settings.by_hand {
        right = right.child(
            Button::new("Connect an AI")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .leading(icon(&icons::SPARKLE, 12.0).color(t.accent_text))
                .on_press(|st: &mut AppState| st.open_welcome())
                .build(k)
                .key("btn-connect-ai"),
        );
    }
    let right = right
        .child(aspect_btn)
        .child(theme_btn)
        .child(inspector_btn)
        .child(export_btn);

    row()
        .key("titlebar")
        .role("banner")
        .w_full()
        .h(TITLEBAR_H)
        .pl(traffic_pad)
        .pr(trailing_pad)
        .center_y()
        .justify_between()
        .fill(t.surface_chrome)
        .window_drag()
        .child(left)
        .child(center)
        .child(right)
}

/// Light, dark or as the computer is, and update notices, behind a picture of how it is now.
fn theme_button(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) -> El {
    if s.theme_menu_open {
        let mut menu = menu("theme-menu", 236.0, k, t);
        for (theme, label) in Theme::ALL {
            let row = menu_row(glyphs::theme(theme), label, "", k, t, move |st, tx| st.choose_theme(theme, tx));
            menu = menu.child(row.key(format!("theme-{theme:?}")).fill(if theme == s.settings.theme { t.accent_soft } else { Color::TRANSPARENT }));
        }
        let check_on = s.settings.check_updates;
        menu = menu.child(super::h_rule("theme-sep-updates", t)).child(
            row()
                .key("setting-check-updates")
                .role("checkbox")
                .w_full()
                .h(28.0)
                .px(8.0)
                .radius(5.0)
                .center_y()
                .justify_between()
                .hover(k.c.hover)
                .cursor(rune::Cursor::Pointer)
                .on_press(|st: &mut AppState| {
                    st.set_check_updates(!st.settings.check_updates);
                })
                .child(
                    text("Tell me about new versions")
                        .font(k.ty.ui_compact)
                        .color(t.text_primary),
                )
                .child(
                    el().size(15.0, 15.0)
                        .radius(4.0)
                        .center()
                        .fill(if check_on { t.accent } else { Color::TRANSPARENT })
                        .border(1.0, if check_on { t.accent } else { t.border_strong })
                        .children(check_on.then(|| icon(&icons::CHECK, 10.0).color(Color::WHITE))),
                ),
        );
        let behind = el().key("theme-backdrop").absolute(0.0, 0.0).w_full().h_full();
        overlays.push(behind.on_press(|st: &mut AppState| st.theme_menu_open = false));
        overlays.push(menu.anchored("theme-trigger", Side::Bottom, Align::End, 6.0));
    }
    IconButton::new(if t.dark { &glyphs::MOON } else { &glyphs::SUN })
        .label("Light or dark")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| {
            st.theme_menu_open = !st.theme_menu_open;
            st.recent_menu_open = false;
            st.aspect_menu_open = false;
        })
        .build(k)
        .key("theme-trigger")
}

fn menu(key: &'static str, w: f32, k: &Kit, t: GenshortsTokens) -> El {
    col().key(key).w(w).py(4.0).px(4.0).gap(2.0).radius(8.0).fill(k.c.layer_02).border(1.0, t.border_strong).box_shadow(rune::Shadow {
        x: 0.0,
        y: 8.0,
        blur: 24.0,
        spread: 0.0,
        color: Color::srgba(0x0000004d),
        inset: false,
    })
}

fn menu_row(
    mark: &'static rune::Icon,
    label: &'static str,
    shortcut: impl Into<String>,
    k: &Kit,
    t: GenshortsTokens,
    action: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    row()
        .w_full()
        .h(26.0)
        .px(8.0)
        .radius(5.0)
        .center_y()
        .justify_between()
        .hover(k.c.hover)
        .on_press(action)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(icon(mark, 13.0).color(t.text_secondary))
                .child(text(label).font(k.ty.ui_compact).color(t.text_primary)),
        )
        .child(text(shortcut.into()).font(crate::theme::mono_style(10.5)).color(t.text_muted))
}
