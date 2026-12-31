//! Notes left at moments of the video, collected and then fixed by the AI in one go.

use crate::state::{AppState, format_tc};
use rune::{TextEdit, Tx};
use genshorts_core::{Comment, EditCommand, Frame, Id};

pub const INPUT_KEY: &str = "comment-input";

/// A comment being written.
#[derive(Default)]
pub struct CommentDraft {
    pub at: Frame,
    pub text: TextEdit,
}

impl AppState {
    /// Pauses and opens a comment at the playhead, or puts an open one away.
    pub fn toggle_comment(&mut self, tx: &mut Tx) {
        if let Some(draft) = self.comment_draft.take() {
            // What was typed is there again the next time.
            self.comment_kept = draft.text.text.clone();
            return;
        }
        if self.settings.by_hand || self.history.project().duration() == 0 {
            return;
        }
        self.pause();
        self.comment_draft = Some(CommentDraft { at: self.playhead, text: TextEdit::new(std::mem::take(&mut self.comment_kept)) });
        self.stop_watching(tx);
        tx.focus(INPUT_KEY, false);
    }

    pub fn finish_comment(&mut self) {
        let Some(draft) = self.comment_draft.take() else { return };
        if !draft.text.text.trim().is_empty() {
            let _ = self.apply_edit("Comment", &[EditCommand::AddComment { at: draft.at, text: draft.text.text.clone() }]);
        }
    }

    pub fn remove_comment(&mut self, id: &Id) {
        let _ = self.apply_edit("Remove comment", &[EditCommand::RemoveComment { comment: id.clone() }]);
    }

    /// Those still to be fixed, with where they are now, in the order they play.
    pub fn open_comments(&self) -> Vec<(Frame, &Comment)> {
        let p = self.history.project();
        let mut open: Vec<_> = p.open_comments().map(|c| (p.comment_frame(c), c)).collect();
        open.sort_by_key(|(at, _)| *at);
        open
    }

    /// Hands every open comment to the AI.
    pub fn fix_comments(&mut self) {
        self.finish_comment();
        if self.agent_busy || self.open_comments().is_empty() || !self.agent_ready() {
            return;
        }
        let p = self.history.project();
        let (mut asked, mut details) = (String::from("Fix my comments:"), Vec::new());
        for (at, comment) in self.open_comments() {
            asked.push_str(&format!("\n- **{}** {}", format_tc(at, p.canvas.fps), comment.text));
            details.push(format!("{} at frame {at} ({:.2} s)", comment.id, p.seconds(at)));
        }
        let details = format!(
            "These are comments in the project: {}. Each is about what is on screen or heard at that moment; call `view_frame` there first when it is about the picture. Edits move later moments, so `get_project` always gives each comment's current place. Fix every one, check the result with `view_frame`, and mark each fixed one with {{\"op\":\"update_comment\",\"comment\":\"ID\",\"done\":true}}. Leave one open only if it can't be done, and say why. Change nothing they don't ask for.",
            details.join("; ")
        );
        self.send_message(&asked, &details);
    }
}
