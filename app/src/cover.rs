//! Saving the frame at the playhead as a full-size PNG cover picture.
use crate::jobs::{self, JobEvent};
use crate::state::AppState;
use genshorts_core::Project;
use rune::Tx;
use std::path::PathBuf;
use std::sync::Arc;

/// Suggested file name for a cover image: `"<project> cover.png"`.
pub fn suggested_name(project_name: &str) -> String {
    let clean = jobs::file_name(project_name);
    let stem = if !clean.chars().any(char::is_alphanumeric)
        || (clean == "graphic" && !project_name.to_lowercase().contains("graphic"))
    {
        "reel".to_string()
    } else {
        clean
    };
    format!("{stem} cover.png")
}

/// Computes the `max_side` argument for `genshorts_media::render_png` so the saved PNG matches the
/// requested `short_side` (for example 1080×1920 for 9:16 at 1080p, or 1920×1080 for 16:9).
pub fn output_max_side(project: &Project, short_side: u32) -> u32 {
    let cw = f64::from(project.canvas.width.max(2));
    let ch = f64::from(project.canvas.height.max(2));
    let short = cw.min(ch);
    let long = cw.max(ch);
    let want_short = f64::from(short_side.max(2));
    ((want_short * long / short).round() as u32).max(2)
}

/// Opens the native save dialog suggesting `"<project> cover.png"`.
pub fn open_save_dialog(project_name: &str, tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new().filter("PNG image", &["png"]);
    opts.title = "Save cover image".into();
    opts.file_name = Some(suggested_name(project_name));
    tx.save_file(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            st.save_cover(path);
        }
    });
}

impl AppState {
    /// Renders the frame at the playhead off the UI thread and writes it atomically to `path`.
    pub fn save_cover(&mut self, mut path: PathBuf) {
        let Some(sender) = self.jobs_sender() else {
            self.push_toast("Couldn't save cover: background jobs unavailable.", true);
            return;
        };
        if path.extension().is_none() {
            path.set_extension("png");
        }
        let project = Arc::clone(self.history.project());
        let frame = self.playhead;
        let max_side = output_max_side(&project, self.export.short_side);

        jobs::spawn_guarded(sender, "Saving cover", move |s| {
            let result = genshorts_media::render_png(&project, frame, max_side)
                .map_err(|e| e.to_string())
                .and_then(|bytes| jobs::write_whole(&path, &bytes).map_err(|e| e.to_string()));
            s.send(JobEvent::CoverSaved { path, result });
        });
    }
}
