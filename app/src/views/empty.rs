//! Empty-project state: one calm, inviting drop zone plus Open button.

use crate::state::AppState;
use crate::theme::{T3VideoTokens, icons};
use rune::{El, TextStyle, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

pub fn view(s: &AppState, k: &Kit, t: T3VideoTokens) -> El {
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
                    text("Video, images, or audio. Tell the agent what you want, then export.")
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
                    Button::new("Import clips…")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Large)
                        .leading(icon(&icons::PLUS, 14.0).color(rune::Color::WHITE))
                        .on_press(|_: &mut AppState, tx: &mut rune::Tx| {
                            crate::keys::open_import_dialog(tx);
                        })
                        .build(k)
                        .key("empty-import-btn"),
                )
                .child(
                    Button::new("Open project…")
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

    let mut content = col()
        .key("empty-state-center")
        .gap(24.0)
        .items_center()
        .child(zone);

    if !s.recent_projects.is_empty() {
        let mut list = col().w(460.0).gap(4.0);
        list = list.child(
            text("Recent projects")
                .font(crate::theme::section_label_style())
                .color(t.text_muted)
                .px(4.0),
        );
        for p in s.recent_projects.iter().take(4) {
            let path = p.clone();
            let name = p
                .file_stem()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Project".into());
            list = list.child(
                row()
                    .w_full()
                    .h(34.0)
                    .px(12.0)
                    .radius(8.0)
                    .center_y()
                    .justify_between()
                    .fill(t.surface_panel)
                    .border(1.0, t.border_hairline)
                    .hover(k.c.hover)
                    .on_press(move |st: &mut AppState| {
                        st.open_project_file(path.clone());
                    })
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(icon(&icons::FILM, 13.0).color(t.text_muted))
                            .child(text(name).font(k.ty.ui_compact).color(t.text_primary)),
                    )
                    .child(
                        text(p.display().to_string())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(t.text_muted)
                            .truncate(),
                    ),
            );
        }
        content = content.child(list);
    }

    col()
        .key("empty-state")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .fill(t.surface_canvas)
        .child(content)
}
