//! Empty-project state: one calm, inviting drop zone plus Open button.

use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{El, TextStyle, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let zone = col()
        .key("empty-drop-zone")
        .w(460.0)
        .py(48.0)
        .px(32.0)
        .gap(16.0)
        .items_center()
        .radius(14.0)
        .fill(t.surface_panel)
        .border(1.0, if s.drop_hover { t.accent } else { t.border_strong })
        .border_dash(6.0, 5.0)
        .child(
            el().size(48.0, 48.0)
                .radius(12.0)
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .center()
                .child(icon(&icons::UPLOAD, 22.0).color(t.text_secondary)),
        )
        .child(
            col()
                .gap(6.0)
                .items_center()
                .child(
                    text("Drop your clips here")
                        .font(TextStyle::new(17.0, 500.0).lh(22.0))
                        .color(t.text_primary),
                )
                .child(
                    text(if s.settings.by_hand {
                        "Video, images, or audio. Cut them on the timeline, then export."
                    } else {
                        "Video, images, or audio. Tell the AI what you want, then export."
                    })
                        .font(k.ty.ui)
                        .color(t.text_secondary)
                        .wrap()
                        .align(rune::Align::Center),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .pt(4.0)
                .child(
                    Button::new("Import…")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Large)
                        .leading(icon(&icons::PLUS, 14.0).color(rune::Color::WHITE))
                        .on_press(|st: &mut AppState, tx: &mut rune::Tx| {
                            st.open_import(tx);
                        })
                        .build(k)
                        .key("empty-import-btn"),
                )
                .child(
                    Button::new("Open project…")
                        .leading(icon(&icons::FOLDER, 14.0).color(t.text_secondary))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(|_: &mut AppState, tx: &mut rune::Tx| {
                            crate::keys::open_project_dialog(tx);
                        })
                        .build(k)
                        .key("empty-open-btn"),
                ),
        )
        .child(
            text("9:16 canvas by default · Wide clips get a blurred background")
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text_muted),
        );

    let import_style = super::my_style::import_button(k, t);
    let own = match super::my_style::chips(s, k, t) {
        Some(chips) => {
            let label = row()
                .gap(6.0)
                .center_y()
                .child(icon(&crate::glyphs::MY_STYLE, 13.0).color(t.text_muted))
                .child(text("Use my style").font(k.ty.small).color(t.text_secondary));
            col()
                .key("empty-my-style")
                .max_w(460.0)
                .gap(8.0)
                .items_center()
                .child(label)
                .child(chips)
                .child(import_style)
        }
        None => col()
            .key("empty-my-style")
            .max_w(460.0)
            .items_center()
            .child(import_style),
    };
    let content = col().key("empty-state-center").gap(20.0).items_center().child(zone).child(own);

    col()
        .key("empty-state")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .fill(t.surface_canvas)
        .child(content)
}
