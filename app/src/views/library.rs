//! Media library screen: calm grid of every file projects use and everything Genshorts made.

use super::{Ask, ask_first};
use crate::library::{CARD_GAP, CARD_IMG_H, CARD_ROW_H, CARD_W, Naming, Show};
use crate::state::{AppState, format_secs};
use crate::theme::{GenshortsTokens, icons};
use genshorts_core::AssetKind;
use rune::{
    Align, Color, El, Mods, ScrollPos, ScrollSpec, Side, SurfaceFit, TextEdit, TextStyle, Tx, col,
    el, icon, row, text,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, TextInput,
};
use std::path::PathBuf;

const RAIL_W: f32 = 192.0;
const CHAT_LEAST: f32 = 280.0;
const CHAT_MOST: f32 = 420.0;
const NAME_KEY: &str = "library-name-input";
const SEARCH_KEY: &str = "library-search-input";

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) -> El {
    let rail = left_rail(s, k, t);
    let main = main_area(s, k, t, overlays);
    let width = s.agent_width.clamp(CHAT_LEAST, CHAT_MOST);
    let chat = (!s.settings.by_hand).then(|| super::agent::view(s, k, t, width, overlays));
    let edge = chat.is_some().then(|| {
        super::v_resize_handle("resize-library-chat", t, move |st: &mut AppState, dx: f32| {
            st.agent_width = (width - dx).clamp(CHAT_LEAST, CHAT_MOST);
        })
    });
    row()
        .key("library-screen")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.surface_canvas)
        .on_drop_files(|st: &mut AppState, paths, _| {
            st.drop_hover = false;
            st.library_add(paths);
        })
        .child(rail)
        .child(super::v_rule("library-rail-rule", t))
        .child(main)
        .children(edge)
        .children(chat)
}

fn left_rail(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let lib = &s.library;
    let filters = [
        (Show::All, &icons::HOME),
        (Show::Videos, &icons::FILM),
        (Show::Pictures, &icons::IMAGE),
        (Show::Sounds, &icons::MUSIC),
        (Show::Unused, &icons::FOLDER),
    ];

    let mut rail = col()
        .key("library-rail")
        .w(RAIL_W)
        .h_full()
        .px(10.0)
        .py(16.0)
        .gap(2.0)
        .fill(t.surface_chrome)
        .scroll(ScrollSpec { stick_bottom: false });

    for (show, glyph) in filters {
        let active = lib.folder.is_none() && lib.shown == show;
        let count = lib.count_for(show);
        rail = rail.child(rail_row(
            format!("library-filter-{}", show.label().to_lowercase().replace(' ', "-")),
            show.label(),
            count,
            glyph,
            active,
            k,
            t,
            move |st: &mut AppState| {
                st.library.folder = None;
                st.library.shown = show;
                st.library.scroll_y = 0.0;
                st.library_request_visible_pictures();
            },
        ));
    }

    rail = rail.child(el().h(10.0)).child(super::h_rule("library-rail-sep", t)).child(el().h(10.0));
    rail = rail.child(
        row()
            .w_full()
            .px(8.0)
            .pb(4.0)
            .center_y()
            .justify_between()
            .child(
                text("FOLDERS")
                    .font(crate::theme::section_label_style())
                    .color(t.text_muted),
            ),
    );

    for (i, folder) in lib.marks.folders.iter().enumerate() {
        let active = lib.folder.as_deref() == Some(folder.as_str());
        let count = lib.folder_count(folder);
        let pick = folder.clone();
        let ren = folder.clone();
        let rem = folder.clone();
        let mut r = row()
            .key(format!("library-folder-{i}"))
            .w_full()
            .h(30.0)
            .pl(8.0)
            .pr(if active { 4.0 } else { 8.0 })
            .gap(4.0)
            .radius(6.0)
            .center_y()
            .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
            .hover(k.c.hover)
            .child(
                row()
                    .role("button")
                    .label(folder.clone())
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .gap(7.0)
                    .center_y()
                    .on_press(move |st: &mut AppState| {
                        st.library.shown = Show::All;
                        st.library.folder = Some(pick.clone());
                        st.library.scroll_y = 0.0;
                        st.library_request_visible_pictures();
                    })
                    .child(
                        icon(&icons::FOLDER, 13.0)
                            .color(if active { t.accent_text } else { t.text_muted }),
                    )
                    .child(
                        text(folder.clone())
                            .font(TextStyle::new(12.5, if active { 550.0 } else { 400.0 }))
                            .color(if active { t.text_primary } else { t.text_secondary })
                            .truncate(),
                    ),
            )
            .child(
                text(format!("{count}"))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(t.text_muted),
            );
        if active {
            r = r
                .child(
                    IconButton::new(&icons::TYPE_T)
                        .label(format!("Rename folder {folder}"))
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState, tx: &mut Tx| {
                            st.library.naming =
                                Some((Naming::RenameFolder(ren.clone()), TextEdit::new(&ren)));
                            tx.focus(NAME_KEY, false);
                        })
                        .build(k)
                        .key(format!("library-folder-rename-{i}")),
                )
                .child(
                    IconButton::new(&icons::CLOSE)
                        .label(format!("Remove folder {folder}"))
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.library_remove_folder(&rem))
                        .build(k)
                        .key(format!("library-folder-remove-{i}")),
                );
        }
        rail = rail.child(r);
    }

    rail.child(el().h(4.0)).child(
        row()
            .key("library-new-folder")
            .role("button")
            .label("New folder")
            .w_full()
            .h(30.0)
            .px(8.0)
            .gap(7.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover)
            .on_press(|st: &mut AppState, tx: &mut Tx| {
                st.library.naming = Some((Naming::NewFolder, TextEdit::new("")));
                tx.focus(NAME_KEY, false);
            })
            .child(icon(&icons::PLUS, 13.0).color(t.text_muted))
            .child(text("New folder").font(TextStyle::new(12.5, 450.0)).color(t.text_secondary)),
    )
}

#[allow(clippy::too_many_arguments)]
fn rail_row(
    key: String,
    label: &'static str,
    count: usize,
    glyph: &'static rune::Icon,
    active: bool,
    k: &Kit,
    t: GenshortsTokens,
    on_press: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(7.0)
        .radius(6.0)
        .center_y()
        .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .on_press(on_press)
        .child(icon(glyph, 13.0).color(if active { t.accent_text } else { t.text_muted }))
        .child(
            text(label)
                .font(TextStyle::new(12.5, if active { 550.0 } else { 400.0 }))
                .color(if active { t.text_primary } else { t.text_secondary })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(format!("{count}"))
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text_muted),
        )
}

fn main_area(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) -> El {
    let lib = &s.library;
    let filtered = lib.filtered_indices();

    let heading_text = match &lib.folder {
        Some(f) => f.clone(),
        None => "Media library".to_string(),
    };
    let subtitle = if let Some(f) = &lib.folder {
        let n = filtered.len();
        format!(
            "Folder “{f}” · {n} {}",
            if n == 1 { "file" } else { "files" }
        )
    } else {
        let n = lib.items.len();
        format!(
            "{n} {} · Folders are labels; files stay where they are.",
            if n == 1 { "file" } else { "files" }
        )
    };

    let search = TextInput::new(&lib.search)
        .placeholder("Search media…")
        .on_edit(|st: &mut AppState| &mut st.library.search)
        .build(k)
        .w(210.0)
        .key(SEARCH_KEY);

    let mut header_actions = row().gap(8.0).center_y().child(search);
    if !lib.before.is_empty() {
        header_actions = header_actions.child(
            Button::new("Undo")
                .leading(icon(&icons::UNDO, 13.0).color(t.text_secondary))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| {
                    st.library_undo();
                })
                .build(k)
                .key("library-undo"),
        );
    }
    header_actions = header_actions.child(
        Button::new("Add files…")
            .leading(icon(&icons::PLUS, 13.0).color(Color::WHITE))
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Regular)
            .on_press(|_: &mut AppState, tx: &mut Tx| open_library_add_dialog(tx))
            .build(k)
            .key("library-add"),
    );

    let header = row()
        .key("library-header")
        .w_full()
        .px(24.0)
        .pt(20.0)
        .pb(14.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(2.0)
                .min_w(0.0)
                .child(
                    text(heading_text)
                        .font(TextStyle::new(22.0, 600.0).lh(28.0))
                        .color(t.text_primary)
                        .truncate(),
                )
                .child(
                    text(subtitle)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
        .child(header_actions);

    let action_bar = (!lib.chosen.is_empty()).then(|| selection_bar(s, k, t, overlays));

    let body = if filtered.is_empty() {
        let note = if !lib.loaded && lib.scanning {
            "Looking for your files…"
        } else if lib.items.is_empty() {
            "No media files yet. Press Add files… or drop videos, pictures and sounds here."
        } else {
            "Nothing matches this filter."
        };
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .px(24.0)
            .child(
                text(note)
                    .font(k.ty.ui)
                    .color(t.text_muted)
                    .wrap(),
            )
    } else {
        let (start, end, cols, _total_h) = lib.visible_window(filtered.len());
        let first_row = start / cols;
        let total_rows = filtered.len().div_ceil(cols);
        let last_row = end.div_ceil(cols).min(total_rows);
        let top_pad = first_row as f32 * CARD_ROW_H;
        let bottom_pad = total_rows.saturating_sub(last_row) as f32 * CARD_ROW_H;

        let mut grid = row().key("library-grid").w_full().gap(CARD_GAP).flex_wrap();
        for &item_idx in &filtered[start..end] {
            let item = &lib.items[item_idx];
            grid = grid.child(media_card(s, item, k, t));
        }

        let mut inner = col().w_full().px(24.0).pt(6.0).pb(28.0);
        if top_pad > 0.0 {
            inner = inner.child(el().w_full().h(top_pad));
        }
        inner = inner.child(grid);
        if bottom_pad > 0.0 {
            inner = inner.child(el().w_full().h(bottom_pad));
        }

        col()
            .key("library-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .on_scroll_offset_state(|st: &mut AppState, pos: ScrollPos, _tx: &mut Tx| {
                let grid_w = (pos.viewport[0] - 48.0).max(CARD_W);
                let changed = (st.library.scroll_y - pos.offset[1]).abs() > 24.0
                    || (st.library.viewport_h - pos.viewport[1]).abs() > 24.0
                    || (st.library.grid_w - grid_w).abs() > 24.0;
                st.library.scroll_y = pos.offset[1];
                st.library.viewport_h = pos.viewport[1];
                st.library.grid_w = grid_w;
                if changed {
                    st.library_request_visible_pictures();
                }
            })
            .child(inner)
    };

    col()
        .key("library-main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(header)
        .children(action_bar)
        .child(body)
}

fn selection_bar(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) -> El {
    let lib = &s.library;
    let chosen_ids: Vec<String> = lib.chosen.iter().cloned().collect();
    let count = chosen_ids.len();
    let chosen_items: Vec<_> = chosen_ids
        .iter()
        .filter_map(|id| lib.item_by_id(id))
        .collect();
    let paths: Vec<PathBuf> = chosen_items.iter().map(|i| i.path.clone()).collect();
    let single = (chosen_items.len() == 1).then(|| chosen_items[0]);

    let label = if count == 1 {
        "1 selected".to_string()
    } else {
        format!("{count} selected")
    };

    if lib.use_menu_open {
        overlays.push(
            el().key("library-use-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.library.use_menu_open = false),
        );
        overlays.push(use_menu(s, &paths, k, t).anchored("library-use", Side::Bottom, Align::Start, 6.0));
    }

    let move_ids = chosen_ids.clone();
    let move_btn = Button::new("Move to folder")
        .trailing(icon(&icons::CHEVRON_DOWN, 11.0).color(t.text_muted))
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| {
            st.library.move_menu_open = !st.library.move_menu_open;
            st.library.use_menu_open = false;
        })
        .build(k)
        .key("library-move-trigger");

    if lib.move_menu_open {
        let mut menu = menu_card("library-move-menu", k, t);
        let new_ids = move_ids.clone();
        let clear_ids = move_ids.clone();
        menu = menu.child(menu_row("Not in a folder", &icons::FOLDER, k, t, move |st| {
            st.library_sort(&clear_ids, None);
        }));
        for folder in &lib.marks.folders {
            let ids = move_ids.clone();
            let target = folder.clone();
            menu = menu.child(menu_row_owned(folder.clone(), &icons::FOLDER, k, t, move |st| {
                st.library_sort(&ids, Some(&target));
            }));
        }
        menu = menu.child(super::h_rule("library-move-sep", t)).child(menu_row(
            "New folder…",
            &icons::PLUS,
            k,
            t,
            move |st| {
                st.library.move_menu_open = false;
                st.library.naming = Some((Naming::NewFolderFor(new_ids.clone()), TextEdit::new("")));
            },
        ));
        overlays.push(
            el().key("library-move-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.library.move_menu_open = false),
        );
        overlays.push(menu.anchored("library-move-trigger", Side::Bottom, Align::Start, 6.0));
    }

    let mut bar = row()
        .key("library-selection-bar")
        .mx(24.0)
        .mb(10.0)
        .px(12.0)
        .py(6.0)
        .min_h(40.0)
        .gap(8.0)
        .flex_wrap()
        .radius(8.0)
        .center_y()
        .fill(t.surface_panel)
        .border(1.0, t.border_strong)
        .child(
            text(label)
                .font(TextStyle::new(12.5, 550.0))
                .color(t.text_primary),
        )
        .child(
            IconButton::new(&icons::CLOSE)
                .label("Clear selection")
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| {
                    st.library.chosen.clear();
                    st.library.move_menu_open = false;
                })
                .build(k)
                .key("library-clear-selection"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Use in project")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| {
                    st.use_in_project(&paths);
                })
                .build(k)
                .key("library-use"),
        )
        .child(move_btn);

    if let Some(item) = single {
        let ren_id = item.id.clone();
        let ren_name = item.name.clone();
        let show_path = item.path.clone();
        bar = bar
            .child(
                Button::new("Rename")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState, tx: &mut Tx| {
                        st.library.naming =
                            Some((Naming::RenameItem(ren_id.clone()), TextEdit::new(&ren_name)));
                        tx.focus(NAME_KEY, false);
                    })
                    .build(k)
                    .key("library-rename"),
            )
            .child(
                Button::new(crate::os::SHOW_FILE)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |_: &mut AppState, tx: &mut Tx| {
                        let _ = tx.reveal_path(&show_path);
                    })
                    .build(k)
                    .key("library-reveal"),
            );
    }

    let del_ids = chosen_ids;
    bar.child(
        Button::new("Delete")
            .leading(icon(&icons::TRASH, 12.0).color(t.danger))
            .variant(ButtonVariant::Danger)
            .control_size(ControlSize::Small)
            .on_press(move |st: &mut AppState| {
                st.library_ask_delete(del_ids.clone(), None);
            })
            .build(k)
            .key("library-delete"),
    )
}

fn menu_card(key: &'static str, k: &Kit, t: GenshortsTokens) -> El {
    col()
        .key(key)
        .w(208.0)
        .max_h(360.0)
        .py(4.0)
        .px(4.0)
        .gap(2.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .box_shadow(rune::Shadow { x: 0.0, y: 8.0, blur: 24.0, spread: 0.0, color: Color::srgba(0x00000055), inset: false })
        .scroll(ScrollSpec { stick_bottom: false })
}

/// Every open project, and a new one.
fn use_menu(s: &AppState, paths: &[PathBuf], k: &Kit, t: GenshortsTokens) -> El {
    let mut menu = menu_card("library-use-menu", k, t);
    for tab in s.tabs() {
        let paths = paths.to_vec();
        menu = menu.child(menu_row_owned(tab.name, &icons::MARK, k, t, move |st| st.use_in(Some(tab.desk), &paths)));
    }
    let paths = paths.to_vec();
    menu.child(super::h_rule("library-use-sep", t))
        .child(menu_row("New project", &icons::PLUS, k, t, move |st| st.use_in(None, &paths)))
}

fn menu_row(
    label: &'static str,
    glyph: &'static rune::Icon,
    k: &Kit,
    t: GenshortsTokens,
    action: impl Fn(&mut AppState) + 'static,
) -> El {
    menu_row_owned(label.to_string(), glyph, k, t, action)
}

fn menu_row_owned(
    label: String,
    glyph: &'static rune::Icon,
    k: &Kit,
    t: GenshortsTokens,
    action: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .role("button")
        .label(label.clone())
        .w_full()
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .radius(5.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(action)
        .child(icon(glyph, 13.0).color(t.text_muted))
        .child(text(label).font(k.ty.ui_compact).color(t.text_primary).truncate())
}

fn media_card(s: &AppState, item: &crate::library::Item, k: &Kit, t: GenshortsTokens) -> El {
    let chosen = s.library.chosen.contains(&item.id);
    let kind_icon = match item.kind {
        AssetKind::Video => &icons::FILM,
        AssetKind::Image => &icons::IMAGE,
        AssetKind::Audio => &icons::MUSIC,
    };

    let thumb = if item.kind == AssetKind::Audio {
        el().w_full()
            .h(CARD_IMG_H)
            .fill(t.surface_clip_audio)
            .center()
            .child(icon(&icons::MUSIC, 26.0).color(t.text_secondary))
    } else if let Some((modified, px)) = s.library.pictures.get(&item.id)
        && *modified == item.modified
    {
        el().w_full()
            .h(CARD_IMG_H)
            .fill(t.surface_stage)
            .child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fit))
    } else {
        el().w_full()
            .h(CARD_IMG_H)
            .fill(t.surface_stage)
            .center()
            .child(icon(kind_icon, 24.0).color(t.text_muted))
    };

    let check_id = item.id.clone();
    let is_sound = item.kind == AssetKind::Audio;
    let (check_fill, check_border) = if chosen {
        (t.accent, t.accent)
    } else if is_sound {
        (if t.dark { Color::srgba(0xffffff18) } else { Color::srgba(0xffffffb8) }, t.border_strong)
    } else {
        (Color::srgba(0x00000066), Color::srgba(0xffffff88))
    };
    let check_badge = el()
        .key(format!("library-check-{}", item.id))
        .role("checkbox")
        .label(format!("Select {}", item.name))
        .pin(Some(8.0), Some(8.0), None, None)
        .size(20.0, 20.0)
        .radius(5.0)
        .center()
        .fill(check_fill)
        .border(1.0, check_border)
        .on_press(move |st: &mut AppState| {
            st.library_select(&check_id, true);
        })
        .children(chosen.then(|| icon(&icons::CHECK, 12.0).color(Color::WHITE)));

    let preview = el()
        .w_full()
        .h(CARD_IMG_H)
        .child(thumb)
        .child(check_badge);

    let meta = meta_line(item);
    let select_id = item.id.clone();
    let add_id = item.id.clone();

    col()
        .key(format!("library-card-{}", item.id))
        .role("button")
        .label(item.name.clone())
        .w(CARD_W)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(t.surface_panel)
        .border(if chosen { 1.5 } else { 1.0 }, if chosen { t.accent } else { t.border_hairline })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| {
            st.library_select(&select_id, false);
        })
        .on_press_with(Mods::CMD, move |st: &mut AppState| {
            st.library_select(&add_id, true);
        })
        .child(preview)
        .child(
            col()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(2.0)
                .child(
                    text(item.name.clone())
                        .font(TextStyle::new(13.0, 550.0))
                        .color(t.text_primary)
                        .truncate(),
                )
                .child(
                    text(meta)
                        .font(TextStyle::new(11.5, 400.0))
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
}

fn meta_line(item: &crate::library::Item) -> String {
    let mut parts = Vec::with_capacity(3);
    if let Some(secs) = item.seconds {
        parts.push(format_secs(secs));
    }
    parts.push(item.origin.label().to_string());
    match item.used_in.len() {
        0 => parts.push("Not used".to_string()),
        1 => parts.push("1 project".to_string()),
        n => parts.push(format!("{n} projects")),
    }
    parts.join(" · ")
}

pub fn dialogs(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    confirm_delete(s, k, t, overlays);
    naming_dialog(s, k, t, overlays);
}

fn confirm_delete(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    let Some(summary) = s.library.delete_summary() else {
        return;
    };
    let mut lines = Vec::new();
    let count_word = if summary.count == 1 { "file" } else { "files" };
    let listed = summary
        .names
        .iter()
        .map(|n| format!("“{n}”"))
        .collect::<Vec<_>>()
        .join(", ");
    if summary.extra > 0 {
        lines.push(format!(
            "Move {} {count_word} ({listed}, and {} more) to the {}?",
            summary.count,
            summary.extra,
            crate::os::TRASH
        ));
    } else {
        lines.push(format!(
            "Move {} {count_word} ({listed}) to the {}?",
            summary.count,
            crate::os::TRASH
        ));
    }
    if summary.used_count > 0 {
        let projects = summary
            .used_projects
            .iter()
            .map(|p| format!("“{p}”"))
            .collect::<Vec<_>>()
            .join(", ");
        let subj = if summary.used_count == 1 { "It" } else { "They" };
        lines.push(format!("Used in {projects}. {subj} will be missing there."));
    }
    if summary.originals_count > 0 {
        let orig = if summary.originals_count == 1 {
            "1 of these is your own original file, not made by Genshorts.".to_string()
        } else {
            format!(
                "{} of these are your own original files, not made by Genshorts.",
                summary.originals_count
            )
        };
        lines.push(orig);
    }

    let ask = Ask {
        title: if summary.count == 1 {
            "Delete this file?"
        } else {
            "Delete these files?"
        },
        why: lines.join("\n\n"),
        yes: "Delete",
        picture: &icons::TRASH,
    };
    ask_first(
        ask,
        |st: &mut AppState| st.library_delete_confirmed(),
        |st: &mut AppState| st.library_delete_cancelled(),
        k,
        t,
        overlays,
    );
}

fn naming_dialog(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    let Some((what, edit)) = &s.library.naming else {
        return;
    };
    let (title, hint, action_label) = match what {
        Naming::NewFolder | Naming::NewFolderFor(_) => (
            "New folder",
            "Folders are labels inside Media library. Files stay where they are on disk.",
            "Create",
        ),
        Naming::RenameFolder(_) => (
            "Rename folder",
            "Changes this folder label. No files are moved on disk.",
            "Rename",
        ),
        Naming::RenameItem(_) => (
            "Rename file label",
            "Only the name shown in Media library changes. The file on disk stays put.",
            "Rename",
        ),
    };
    let field = TextInput::new(edit)
        .label("Name")
        .on_edit(|st: &mut AppState| {
            &mut st
                .library
                .naming
                .get_or_insert_with(|| (Naming::NewFolder, TextEdit::new("")))
                .1
        })
        .on_submit(|st: &mut AppState, _| st.library_finish_naming())
        .build(k)
        .w_full()
        .key(NAME_KEY);

    let leave = |st: &mut AppState| st.library.naming = None;
    let cancel = Button::new("Cancel")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(leave);
    let save = Button::new(action_label)
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .on_press(|st: &mut AppState| st.library_finish_naming());

    Dialog::new("library-naming", title)
        .open(true)
        .width(400.0)
        .fit()
        .child(
            col()
                .w_full()
                .px(16.0)
                .pt(2.0)
                .pb(18.0)
                .gap(12.0)
                .child(
                    text(hint)
                        .font(TextStyle::new(12.5, 400.0))
                        .color(t.text_secondary)
                        .wrap(),
                )
                .child(field),
        )
        .footer(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(cancel.build(k).key("library-name-cancel"))
                .child(save.build(k).key("library-name-save")),
        )
        .on_close(leave)
        .build(k, overlays);
}

fn open_library_add_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("Media", &crate::jobs::endings(true));
    opts.title = "Add files to Media library".into();
    tx.open_files(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res {
            st.library_add(&paths);
        }
    });
}
