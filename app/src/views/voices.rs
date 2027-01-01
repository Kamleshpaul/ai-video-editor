//! Asks whether voices may be downloaded, above the message box.

use crate::glyphs;
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, TextStyle, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner};

const SMALL: TextStyle = TextStyle::new(11.5, 400.0).lh(16.0);

pub fn card(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if !s.voices.wanted {
        return None;
    }
    let all = crate::voices::size();
    let mb = |bytes: u64| bytes / 1_000_000;
    let card = col()
        .key("voices")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, t.accent)
        .child(
            row()
                .gap(7.0)
                .center_y()
                .child(icon(&glyphs::MIC, 14.0).color(t.accent_text))
                .child(text("Add voices?").font(TextStyle::new(12.5, 600.0)).color(t.text_primary)),
        )
        .child(
            text(format!(
                "The AI wants to speak in your video. Its voices are a free download of {} MB from their makers (Pokka, on Hugging Face), only once. They work offline, and your words stay on this computer.",
                mb(all)
            ))
            .font(SMALL)
            .color(t.text_secondary)
            .wrap(),
        )
        .children(s.voices.problem.as_ref().map(|why| text(why.clone()).font(SMALL).color(t.danger).wrap()));
    Some(card.child(match s.voices.getting {
        Some(bytes) => row()
            .gap(8.0)
            .center_y()
            .child(Spinner::new().size(13.0).build(k))
            .child(text(format!("Downloading… {} of {} MB", mb(bytes), mb(all))).font(SMALL).color(t.text_secondary)),
        None => row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                Button::new("No voice")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.no_voices())
                    .build(k)
                    .key("voices-no"),
            )
            .child(
                Button::new(if s.voices.problem.is_some() { "Try again" } else { "Add voices" })
                    .leading(icon(&icons::UPLOAD, 12.0).color(Color::WHITE).rotate(std::f32::consts::PI))
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.get_voices())
                    .build(k)
                    .key("voices-add"),
            ),
    }))
}
