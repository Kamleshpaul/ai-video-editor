//! Rushes — prompt-driven short-form video editor for macOS.

mod bundle;
mod cli;
mod jobs;
mod keys;
mod scenes;
mod state;
mod surface;
mod theme;
mod toolhost;
mod views;

#[cfg(test)]
mod tests;

use cli::LaunchMode;
use rune::{App, AppSpec, Titlebar, Tx, Waker};
use state::AppState;

fn main() {
    rune::prewarm_gpu();

    match cli::maybe_run_cli() {
        Ok(LaunchMode::Done) => {}
        Ok(LaunchMode::Gui { open_paths }) => {
            let initial = AppState::new(open_paths);
            let spec = AppSpec::without_init("Rushes", (1360.0, 860.0), views::view);
            let spec = AppSpec {
                min_size: Some((1000.0, 640.0)),
                scenes: scenes::SCENES,
                setup: Some(setup),
                poll: Some(poll),
                ..spec
            };
            App::new(spec)
                .with_state(initial)
                .titlebar(Titlebar::new(views::titlebar::TITLEBAR_H).traffic_lights(14.0, 14.0))
                .on_key_capture(keys::handle_key_capture)
                .on_open_files(|s: &mut AppState, paths, _| {
                    s.import_paths(paths);
                })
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

fn poll(s: &mut AppState, secs: f64, _tx: &mut Tx) -> bool {
    s.poll(secs)
}
