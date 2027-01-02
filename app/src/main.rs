//! Genshorts — prompt-driven short-form video editor for macOS and Windows.
#![cfg_attr(windows, windows_subsystem = "windows")] // No console behind the window.

mod ai;
mod brief;
mod captioning;
mod check_tools;
#[cfg(target_os = "macos")]
mod bundle;
mod cli;
mod comments;
mod connect;
mod cover;
mod desks;
mod files;
mod jobs;
mod keys;
mod library;
mod maps;
mod my_style;
mod os;
mod projects;
mod questions;
mod scenes;
mod secrets;
mod servers;
mod skills;
mod filmstrip;
mod glyphs;
mod hand;
mod handover;
mod sounds;
mod state;
mod surface;
mod theme;
mod toolhost;
mod updates;
mod views;
mod voices;
mod youtube;

#[cfg(test)]
mod cover_check_tests;
#[cfg(test)]
mod desks_tests;
#[cfg(test)]
mod features_tests;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod timeline_tests;

use cli::LaunchMode;
use rune::{App, AppSpec, QuitReason, QuitResponse, Titlebar, Tx, Waker};
use state::AppState;

fn main() {
    rune::prewarm_gpu();

    match cli::maybe_run_cli() {
        Ok(LaunchMode::Done) => {}
        Ok(LaunchMode::Gui { open_paths }) => {
            let initial = AppState::new(open_paths);
            // The window has its colours from its first moment.
            let theme = jobs::load_settings().theme;
            let spec = AppSpec::without_init("Genshorts", (1360.0, 860.0), views::view);
            let spec = AppSpec {
                min_size: Some((1000.0, 640.0)),
                scenes: scenes::SCENES,
                setup: Some(setup),
                poll: Some(poll),
                ..spec
            };
            App::new(spec)
                .with_state(initial)
                .color_scheme(theme.scheme())
                .titlebar(Titlebar::new(views::titlebar::TITLEBAR_H).traffic_lights(14.0, 14.0))
                .on_key_capture(keys::handle_key_capture)
                .on_open_files(|s: &mut AppState, paths, _| {
                    s.import_paths(paths);
                })
                .on_quit_request_with_reason(|s, why, _| {
                    let close = why == QuitReason::SessionEnd || s.may_close();
                    if close { QuitResponse::Quit } else { QuitResponse::Defer }
                })
                .on_quit(|s, _| s.close())
                .standard_menus()
                .run();
        }
        Err(err) => {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
    }
}

fn setup(s: &mut AppState, waker: Waker) {
    s.setup_runtime(waker);
}

fn poll(s: &mut AppState, secs: f64, tx: &mut Tx) -> bool {
    let changed = s.poll(secs) | s.follow_playhead(tx);
    // The player stops itself after its last frame, with no further frame to wake us.
    if s.playing || s.youtube.is_playing() {
        tx.wake_after(std::time::Duration::from_millis(100));
    }
    // An idle window draws nothing, so timed work has to ask for its own wake-up.
    let next = s
        .toasts
        .iter()
        .map(|t| t.expires_at)
        .chain(s.autosave_due)
        .chain(s.desks_due())
        .chain(s.update_check_due)
        .chain(s.next_waiting_edit_wake())
        .reduce(f64::min);
    if let Some(due) = next {
        tx.wake_after(std::time::Duration::from_secs_f64((due - secs).clamp(0.01, 60.0)));
    }
    // Whether it's waiting for permission or writing captions isn't an event, so look each second.
    let captioning = !s.listening.is_empty();
    if captioning {
        tx.wake_after(std::time::Duration::from_secs(1));
    }
    changed || captioning
}
