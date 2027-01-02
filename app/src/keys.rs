//! Keyboard shortcuts. Text fields keep their own keys (`tx.text_focused()`).

use crate::jobs::{Zone, endings};
use crate::projects::Screen;
use crate::state::{AppState, ExportPhase};
use genshorts_core::Frame;
use rune::{Key, KeyEvent, Tx};

pub fn handle_key_capture(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let shift = ev.mods.shift;
    let text_focused = tx.text_focused();
    s.typing_heard |= s.in_project_field();

    if s.my_styles.importing.is_some() {
        let closes = ev.key == Key::Escape;
        if closes {
            s.cancel_import_style();
        }
        return closes;
    }

    if s.closing_desk.is_some() {
        let closes = ev.key == Key::Escape;
        if closes {
            s.closing_desk = None;
        }
        return closes;
    }

    if s.screen == Screen::Library
        && let Some(taken) = library_key(s, ev, text_focused)
    {
        return taken;
    }

    if s.screen != Screen::Editor {
        if ev.key == Key::Escape {
            if s.connect.typing.is_some() {
                s.stop_typing_token();
                return true;
            }
            return std::mem::take(&mut s.theme_menu_open);
        }
        let Key::Command(c) = ev.key else { return false };
        match c.to_ascii_lowercase() {
            'n' if s.screen != Screen::Welcome => s.new_project(),
            'o' => open_project_dialog(tx),
            n @ '1'..='9' if s.screen != Screen::Welcome => s.show_desk_number(n as usize - '0' as usize),
            _ => return false,
        }
        return true;
    }
    // These lie over everything: nothing under them may change unseen.
    if s.export.open {
        let closes = ev.key == Key::Escape && s.export.phase != ExportPhase::Running;
        s.export.open = !closes;
        return closes;
    }
    if s.ending_chat {
        s.ending_chat = ev.key != Key::Escape;
        return !s.ending_chat;
    }
    if s.extras.open {
        let closes = ev.key == Key::Escape;
        if closes {
            if s.skills.deleting.is_some() {
                s.skills.deleting = None;
            } else if !s.skills.pending_replace.is_empty() {
                s.skills.pending_replace.clear();
            } else if s.extras.deleting.is_some() {
                s.extras.deleting = None;
            } else if s.extras.form.is_some() {
                s.extras.form = None;
            } else {
                s.close_extras();
            }
        }
        return closes;
    }
    if s.my_styles.naming.is_some() || s.my_styles.deleting.is_some() {
        let closes = ev.key == Key::Escape;
        if closes {
            (s.my_styles.naming, s.my_styles.deleting) = (None, None);
        }
        return closes;
    }
    if s.youtube.dialog {
        let closes = ev.key == Key::Escape;
        s.youtube.dialog = !closes;
        return closes;
    }
    if s.youtube.active.is_some() && !(ev.key == Key::Escape || text_focused) {
        return cutter_key(s, ev, tx);
    }
    if s.watching && !works_in_full_screen(&ev.key) {
        return false;
    }
    if s.agent_picker_open
        && let Key::Command(c) = ev.key
        && let Some(n) = c.to_digit(10).filter(|n| *n > 0)
    {
        s.choose_picker_row(n as usize - 1);
        return true;
    }

    if let Key::Command(c @ '1'..='9') = ev.key {
        s.show_desk_number(c as usize - '0' as usize);
        return true;
    }

    if s.starting() && !ev.mods.cmd && ev.key != Key::Escape {
        return false;
    }

    // Global command shortcuts work even while editing, except undo/redo inside text fields.
    if ev.mods.cmd {
        if let Key::Command(c) = ev.key {
            match c.to_ascii_lowercase() {
                'z' if !text_focused => {
                    if shift {
                        s.redo();
                    } else {
                        s.undo();
                    }
                    return true;
                }
                'b' if !text_focused => {
                    s.split_at_playhead();
                    return true;
                }
                'c' if !text_focused => return s.copy_selected(),
                'v' if !text_focused && !s.copied.is_empty() => {
                    s.paste();
                    return true;
                }
                'd' if !text_focused => {
                    s.duplicate_selected();
                    return true;
                }
                'a' if !text_focused => {
                    s.select_all();
                    return true;
                }
                '0' => {
                    s.zoom_fit(tx);
                    return true;
                }
                'e' => {
                    s.open_export();
                    return true;
                }
                's' => {
                    s.save_now();
                    return true;
                }
                'n' => {
                    s.new_project();
                    return true;
                }
                'i' => {
                    s.open_import(tx);
                    return true;
                }
                'o' => {
                    open_project_dialog(tx);
                    return true;
                }
                '=' | '+' => {
                    s.zoom_at(1.25, None, tx);
                    return true;
                }
                '-' | '_' => {
                    s.zoom_at(0.8, None, tx);
                    return true;
                }
                _ => {}
            }
        }
        return false;
    }

    // Escape closes menus/dialogs/rename or deselects.
    if ev.key == Key::Escape {
        if s.renaming_project {
            s.renaming_project = false;
            return true;
        }
        if s.watching {
            s.stop_watching(tx);
            return true;
        }
        if let Some(draft) = &mut s.comment_draft {
            // A drag is called off by itself; then what it drew goes, then the comment.
            if draft.pointing.is_some() {
                return false;
            }
            if draft.area.take().is_none() {
                s.toggle_comment(tx);
            }
            return true;
        }
        if s.word_edit_target.is_some() {
            s.word_edit_target = None;
            return true;
        }
        if s.cut_popover.is_some() {
            s.cut_popover = None;
            return true;
        }
        if s.box_select.is_some() || s.is_dragging() {
            s.release_holds();
            // Rune calls the drag itself off, so letting go changes nothing.
            return false;
        }
        if s.context_menu.is_some()
            || s.aspect_menu_open
            || s.theme_menu_open
            || s.recent_menu_open
            || s.agent_picker_open
            || s.font_picker_open
        {
            s.context_menu = None;
            s.aspect_menu_open = false;
            s.theme_menu_open = false;
            s.recent_menu_open = false;
            if s.connect.typing.is_some() {
                s.stop_typing_token();
            } else {
                s.agent_picker_open = false;
            }
            s.font_picker_open = false;
            return true;
        }
        if !text_focused {
            s.deselect_all();
            return true;
        }
        return false;
    }

    // Everything below yields to focused text fields.
    if text_focused {
        return false;
    }

    match &ev.key {
        Key::Left => {
            let step = if shift { -10 } else { -1 };
            s.step_frames(step);
            true
        }
        Key::Right => {
            let step = if shift { 10 } else { 1 };
            s.step_frames(step);
            true
        }
        Key::Up | Key::Down => {
            s.jump_to_cut(ev.key == Key::Down);
            true
        }
        Key::Home => {
            s.pause();
            s.seek(0);
            true
        }
        Key::End => {
            s.pause();
            s.seek(Frame::MAX);
            true
        }
        Key::Backspace | Key::Delete => {
            s.delete_selected();
            true
        }
        Key::Text(txt) => match txt.as_str() {
            " " => {
                s.toggle_play();
                true
            }
            "j" | "J" => {
                s.step_frames(-10);
                true
            }
            "k" | "K" => {
                s.pause();
                true
            }
            "l" | "L" => {
                s.step_frames(10);
                true
            }
            "c" | "C" => {
                s.toggle_comment(tx);
                true
            }
            "f" | "F" => {
                s.toggle_watching(tx);
                true
            }
            "b" | "B" => {
                s.split_at_playhead();
                true
            }
            "q" | "Q" => {
                s.keep_side(true);
                true
            }
            "w" | "W" => {
                s.keep_side(false);
                true
            }
            "+" | "=" => {
                s.zoom_at(1.25, None, tx);
                true
            }
            "-" | "_" => {
                s.zoom_at(0.8, None, tx);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

/// In the media library. None leaves the key to what works everywhere outside a project.
fn library_key(s: &mut AppState, ev: &KeyEvent, text_focused: bool) -> Option<bool> {
    let lib = &mut s.library;
    // A question lies over everything.
    if s.ending_chat || lib.deleting.is_some() || lib.naming.is_some() {
        let closes = ev.key == Key::Escape;
        if closes {
            if s.ending_chat {
                s.ending_chat = false;
            } else if s.library.naming.is_some() {
                s.library.naming = None;
            } else {
                s.library_delete_cancelled();
            }
        }
        return Some(closes);
    }
    if s.agent_picker_open {
        return match ev.key {
            Key::Escape if s.connect.typing.is_some() => None,
            Key::Escape => {
                s.close_picker();
                Some(true)
            }
            Key::Command(c @ '1'..='9') => {
                s.choose_picker_row(c as usize - '1' as usize);
                Some(true)
            }
            _ => None,
        };
    }
    match ev.key {
        Key::Escape if lib.move_menu_open || lib.use_menu_open => (lib.move_menu_open, lib.use_menu_open) = (false, false),
        Key::Escape if !text_focused && !lib.chosen.is_empty() => lib.chosen.clear(),
        Key::Backspace | Key::Delete if !text_focused && !lib.chosen.is_empty() => {
            let ids = lib.chosen.iter().cloned().collect();
            s.library_ask_delete(ids, None);
        }
        Key::Command('z' | 'Z') if !text_focused && !ev.mods.shift => return Some(s.library_undo()),
        Key::Command('a' | 'A') if !text_focused => {
            let shown = lib.filtered_indices();
            lib.chosen = shown.into_iter().map(|i| lib.items[i].id.clone()).collect();
        }
        _ => return None,
    }
    Some(true)
}

/// In the tab of a YouTube video. The project is out of sight there, so nothing may change in it.
fn cutter_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let frames = if ev.mods.shift { 10 } else { 1 };
    match &ev.key {
        Key::Command(c) => match c.to_ascii_lowercase() {
            'i' => s.open_import(tx),
            'n' => s.new_project(),
            'o' => open_project_dialog(tx),
            's' => s.save_now(),
            '=' | '+' => crate::views::cutter::zoom(s, 2.0),
            '-' | '_' => crate::views::cutter::zoom(s, 0.5),
            _ => return false,
        },
        Key::Left => s.step_cutter(-frames),
        Key::Right => s.step_cutter(frames),
        Key::Home => s.seek_cutter(0.0),
        Key::Backspace | Key::Delete => s.remove_cut(None),
        Key::Text(typed) => match typed.to_lowercase().as_str() {
            " " => s.play_cutter(),
            "i" => s.mark_cut(true),
            "o" => s.mark_cut(false),
            "j" => s.step_cutter(-10),
            "l" => s.step_cutter(10),
            "k" => s.pause_cutter(),
            "+" | "=" => crate::views::cutter::zoom(s, 2.0),
            "-" | "_" => crate::views::cutter::zoom(s, 0.5),
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The video is all there is to see then, so only what plays it works, and leaving to comment.
fn works_in_full_screen(key: &Key) -> bool {
    match key {
        Key::Escape | Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => true,
        Key::Text(typed) => matches!(typed.to_lowercase().as_str(), " " | "j" | "k" | "l" | "f" | "c"),
        _ => false,
    }
}

pub fn open_import_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new().filter("Media", &endings(true));
    opts.title = "Import media".into();
    tx.open_files(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res {
            s.import_paths(&paths);
        }
    });
}

pub fn open_zone_dialog(zone: Zone, folder: bool, tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new();
    let what = if zone == Zone::References { "Choose references" } else { "Choose footage" };
    opts.title = what.into();
    if folder {
        tx.open_folder(opts, move |s: &mut AppState, res, _| {
            if let Ok(Some(path)) = res {
                s.add_files(&[path], zone);
            }
        });
        return;
    }
    tx.open_files(opts.filter("Media", &endings(zone != Zone::References)), move |s: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res {
            s.add_files(&paths, zone);
        }
    });
}

pub fn open_project_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("Genshorts Project", &crate::jobs::PROJECT_EXTENSIONS);
    opts.title = "Open project".into();
    tx.open_file(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            s.open_project_file(path);
        }
    });
}

pub fn open_attach_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("References & Fonts", &[endings(false), vec!["ttf", "otf", "ttc"]].concat());
    opts.title = "Attach style reference or font".into();
    tx.open_files(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res {
            s.attach_paths(&paths);
        }
    });
}

pub fn open_font_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("Fonts", &["ttf", "otf", "ttc"]);
    opts.title = "Add font file".into();
    tx.open_file(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            s.attach_paths(&[path]);
        }
    });
}

pub fn open_export_folder_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new();
    opts.title = "Choose export folder".into();
    tx.open_folder(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(folder)) = res {
            s.export.folder = folder;
        }
    });
}

pub fn open_import_style_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("Genshorts Style", &[crate::my_style::STYLE_EXT]);
    opts.title = "Import a style".into();
    tx.open_file(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            s.begin_import_style(path);
        }
    });
}

pub fn open_export_style_dialog(name: String, tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new()
        .filter("Genshorts Style", &[crate::my_style::STYLE_EXT]);
    opts.title = "Export style".into();
    opts.file_name = Some(crate::my_style::suggested_export_name(&name));
    tx.save_file(opts, move |s: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            s.export_my_style(&name, path);
        }
    });
}
