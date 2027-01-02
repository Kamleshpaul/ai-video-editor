//! "Skills and tools" dialog: manage Markdown skills and external MCP servers.

use super::{Ask, ask_first};
use crate::glyphs;
use crate::secrets::PLACE;
use crate::servers::{ExtrasTab, SecretField, Server, ServerForm, ServerStatus};
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons, mono_style};
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit,
    SegmentedControl, Spinner, Switch, TextArea, TextInput,
};

const HONEST_WARNING: &str = "A server is someone else's program. It runs on your computer and the AI can use all its tools without asking, so add only ones you trust.";

pub fn button(k: &Kit, _t: GenshortsTokens) -> El {
    IconButton::new(&glyphs::PLUG)
        .label("Skills and tools")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut AppState| st.open_extras())
        .build(k)
        .key("composer-extras")
}

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.extras.open {
        return;
    }

    let tabs = SegmentedControl::new(&["Skills", "Tools"], Some(match s.extras.tab {
        ExtrasTab::Skills => 0,
        ExtrasTab::Tools => 1,
    }))
    .key("extras-tabs")
    .fit()
    .as_tabs()
    .on_pick(|st: &mut AppState, i, _| {
        st.extras.tab = if i == 1 { ExtrasTab::Tools } else { ExtrasTab::Skills };
        st.extras.form = None;
    })
    .build(k);

    let body = match s.extras.tab {
        ExtrasTab::Skills => skills_tab(s, k, t),
        ExtrasTab::Tools => {
            if let Some(form) = &s.extras.form {
                server_form_view(form, k, t)
            } else {
                servers_tab(s, k, t)
            }
        }
    };

    let footer = match (&s.extras.tab, &s.extras.form) {
        (ExtrasTab::Skills, _) => row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        Button::new("Add a skill…")
                            .leading(icon(&icons::PLUS, 12.0).color(t.text_secondary))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Regular)
                            .on_press(|_: &mut AppState, tx: &mut Tx| open_skill_folder_dialog(tx))
                            .build(k)
                            .key("skills-add-folder"),
                    )
                    .child(
                        Button::new("Add a file…")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .on_press(|_: &mut AppState, tx: &mut Tx| open_skill_file_dialog(tx))
                            .build(k)
                            .key("skills-add-file"),
                    ),
            )
            .child(
                Button::new("Done")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.close_extras())
                    .build(k)
                    .key("extras-done"),
            ),
        (ExtrasTab::Tools, Some(form)) => row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                Button::new(if form.testing { "Testing…" } else { "Test" })
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .disabled(form.testing)
                    .on_press(|st: &mut AppState| st.test_server_form())
                    .build(k)
                    .key("server-form-test"),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .on_press(|st: &mut AppState| st.extras.form = None)
                            .build(k)
                            .key("server-form-cancel"),
                    )
                    .child(
                        Button::new("Save")
                            .leading(icon(&icons::CHECK, 12.0).color(Color::WHITE))
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Regular)
                            .on_press(|st: &mut AppState| st.save_server_form())
                            .build(k)
                            .key("server-form-save"),
                    ),
            ),
        (ExtrasTab::Tools, None) => row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                Button::new("Add a server")
                    .leading(icon(&icons::PLUS, 12.0).color(t.text_secondary))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.start_add_server())
                    .build(k)
                    .key("servers-add"),
            )
            .child(
                Button::new("Done")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.close_extras())
                    .build(k)
                    .key("extras-done"),
            ),
    };

    let content = col()
        .w_full()
        .px(16.0)
        .pt(2.0)
        .pb(14.0)
        .gap(12.0)
        .child(row().w_full().center_y().child(tabs))
        .child(body);

    Dialog::new("extras-dialog", "Skills and tools")
        .open(true)
        .width(560.0)
        .fit()
        .child(content)
        .footer(footer)
        .on_close(|st: &mut AppState| st.close_extras())
        .build(k, overlays);

    // Confirmation overlays on top of the dialog.
    if let Some(slug) = s.skills.deleting.clone() {
        let name = s
            .skills
            .by_slug(&slug)
            .map(|sk| sk.name.clone())
            .unwrap_or_else(|| slug.clone());
        let ask = Ask {
            title: "Delete this skill?",
            why: format!("“{name}” will be moved to the {}. You can restore it from there.", crate::os::TRASH),
            yes: "Delete",
            picture: &icons::TRASH,
        };
        ask_first(
            ask,
            move |st| st.delete_skill(&slug),
            |st| st.skills.deleting = None,
            k,
            t,
            overlays,
        );
    }

    if let Some(staged) = s.skills.pending_replace.last() {
        let ask = Ask {
            title: "Replace this skill?",
            why: format!("A skill named “{}” is already added. Replace it with the new copy?", staged.name),
            yes: "Replace",
            picture: &icons::UPLOAD,
        };
        ask_first(
            ask,
            |st| st.confirm_replace_skill(true),
            |st| st.confirm_replace_skill(false),
            k,
            t,
            overlays,
        );
    }

    if let Some(name) = s.extras.deleting.clone() {
        let ask = Ask {
            title: "Remove this server?",
            why: format!("“{name}” and its saved secrets will be removed from Genshorts."),
            yes: "Remove",
            picture: &icons::TRASH,
        };
        ask_first(
            ask,
            move |st| st.delete_server(&name),
            |st| st.extras.deleting = None,
            k,
            t,
            overlays,
        );
    }
}

fn skills_tab(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut wrap = col()
        .w_full()
        .gap(10.0)
        .on_drop_files(|st: &mut AppState, paths, _| {
            st.import_skills(paths.to_vec());
        });

    wrap = wrap.child(
        text("Short guides the AI can open when they fit your video. Drop a skill folder or .md file here to add one.")
            .font(TextStyle::new(12.5, 400.0).lh(18.0))
            .color(t.text_secondary)
            .wrap(),
    );

    if let Some(note) = &s.skills.notice {
        wrap = wrap.child(notice_banner(note, t.warning, k, t));
    }
    if let Some(err) = &s.skills.error {
        wrap = wrap.child(notice_banner(err, t.danger, k, t));
    }

    let mut list = col().w_full().gap(6.0);
    if s.skills.list.is_empty() {
        list = list.child(
            text("No skills added yet.")
                .font(k.ty.small)
                .color(t.text_muted),
        );
    } else {
        for skill in &s.skills.list {
            let slug_toggle = skill.slug.clone();
            let slug_del = skill.slug.clone();
            let mut right = row().gap(6.0).center_y();
            if skill.built_in {
                right = right.child(
                    el().px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(k.c.layer_03)
                        .child(text("Built-in").font(TextStyle::new(10.5, 500.0)).color(t.text_muted)),
                );
            } else {
                right = right.child(
                    IconButton::new(&icons::TRASH)
                        .label(format!("Delete {}", skill.name))
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.ask_delete_skill(&slug_del))
                        .build(k)
                        .key(format!("skill-delete-{}", skill.slug)),
                );
            }
            right = right.child(
                Switch::new(skill.on)
                    .key(format!("skill-switch-{}", skill.slug))
                    .label(format!("Use {}", skill.name))
                    .hide_label()
                    .on_toggle(move |st: &mut AppState| st.toggle_skill(&slug_toggle))
                    .build(k),
            );

            let mut meta = col().grow(1.0).min_w(0.0).gap(2.0).child(
                text(skill.name.clone())
                    .font(TextStyle::new(13.0, 500.0).lh(17.0))
                    .color(if skill.on { t.text_primary } else { t.text_muted })
                    .truncate(),
            );
            if !skill.description.is_empty() {
                meta = meta.child(
                    text(skill.description.clone())
                        .font(TextStyle::new(11.5, 400.0).lh(16.0))
                        .color(t.text_secondary)
                        .wrap(),
                );
            }
            if !skill.files.is_empty() {
                let n = skill.files.len();
                let word = if n == 1 { "file" } else { "files" };
                meta = meta.child(
                    text(format!("{n} extra text {word}"))
                        .font(k.ty.small)
                        .color(t.text_muted),
                );
            }

            list = list.child(
                row()
                    .key(format!("skill-row-{}", skill.slug))
                    .w_full()
                    .px(12.0)
                    .py(10.0)
                    .gap(10.0)
                    .radius(8.0)
                    .center_y()
                    .fill(k.c.layer_02)
                    .border(1.0, t.border_hairline)
                    .child(meta)
                    .child(right),
            );
        }
    }

    wrap.child(
        col()
            .key("skills-list")
            .w_full()
            .max_h(420.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list),
    )
}

fn servers_tab(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut wrap = col().w_full().gap(10.0);

    wrap = wrap.child(
        row()
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(8.0)
            .radius(8.0)
            .fill(k.c.layer_02)
            .border(1.0, t.border_hairline)
            .child(icon(&glyphs::ALERT, 13.0).color(t.warning))
            .child(
                text(HONEST_WARNING)
                    .font(TextStyle::new(11.5, 400.0).lh(16.0))
                    .color(t.text_secondary)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            ),
    );

    if let Some(err) = &s.extras.error {
        wrap = wrap.child(notice_banner(err, t.danger, k, t));
    }

    if s.extras.servers.is_empty() {
        return wrap.child(
            col()
                .w_full()
                .py(28.0)
                .gap(6.0)
                .items_center()
                .child(icon(&glyphs::PLUG, 20.0).color(t.text_muted))
                .child(
                    text("No extra servers added")
                        .font(TextStyle::new(13.0, 500.0))
                        .color(t.text_primary),
                )
                .child(
                    text("Connect a local program or a web address to give the AI more tools.")
                        .font(k.ty.small)
                        .color(t.text_secondary),
                ),
        );
    }

    let mut list = col().w_full().gap(6.0);
    for srv in &s.extras.servers {
        list = list.child(server_row(s, srv, k, t));
    }

    wrap.child(
        col()
            .key("servers-list")
            .w_full()
            .max_h(390.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list),
    )
}

fn server_row(s: &AppState, srv: &Server, k: &Kit, t: GenshortsTokens) -> El {
    let status = s.extras.status_of(srv);
    let status_color = match &status {
        ServerStatus::Ready(_) => t.success,
        ServerStatus::Error(_) => t.danger,
        _ => t.text_muted,
    };
    let name_toggle = srv.name.clone();
    let name_edit = srv.name.clone();
    let name_del = srv.name.clone();
    let name_test = srv.name.clone();

    let status_el = if matches!(status, ServerStatus::Testing) {
        row()
            .gap(6.0)
            .center_y()
            .child(Spinner::new().size(11.0).build(k))
            .child(text(status.line()).font(k.ty.small).color(t.text_muted))
    } else {
        text(status.line())
            .font(k.ty.small)
            .color(status_color)
            .wrap()
    };

    let actions = row()
        .gap(2.0)
        .center_y()
        .child(
            Button::new("Test")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(!srv.on || matches!(status, ServerStatus::Testing))
                .on_press(move |st: &mut AppState| st.test_server(&name_test))
                .build(k)
                .key(format!("server-test-{}", srv.name)),
        )
        .child(
            IconButton::new(&glyphs::PENCIL)
                .label(format!("Edit {}", srv.name))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| st.start_edit_server(&name_edit))
                .build(k)
                .key(format!("server-edit-{}", srv.name)),
        )
        .child(
            IconButton::new(&icons::TRASH)
                .label(format!("Remove {}", srv.name))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| st.ask_delete_server(&name_del))
                .build(k)
                .key(format!("server-del-{}", srv.name)),
        )
        .child(
            el().pl(4.0).child(
                Switch::new(srv.on)
                    .key(format!("server-switch-{}", srv.name))
                    .label(format!("Use {}", srv.name))
                    .hide_label()
                    .on_toggle(move |st: &mut AppState| st.toggle_server(&name_toggle))
                    .build(k),
            ),
        );

    col()
        .key(format!("server-row-{}", srv.name))
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(srv.name.clone())
                                .font(TextStyle::new(13.0, 500.0))
                                .color(if srv.on { t.text_primary } else { t.text_muted })
                                .truncate(),
                        )
                        .child(
                            text(srv.summary_target())
                                .font(mono_style(11.0))
                                .color(t.text_muted)
                                .truncate(),
                        ),
                )
                .child(actions),
        )
        .child(status_el)
}

fn server_form_view(form: &ServerForm, k: &Kit, t: GenshortsTokens) -> El {
    let mut wrap = col()
        .key("server-form")
        .w_full()
        .max_h(410.0)
        .gap(10.0)
        .scroll(ScrollSpec { stick_bottom: false });

    let title = if form.editing.is_some() { "Edit server" } else { "Add a server" };
    wrap = wrap.child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .child(text(title).font(TextStyle::new(13.5, 600.0)).color(t.text_primary))
            .child(
                Button::new(if form.paste_open { "Hide paste box" } else { "Paste a config" })
                    .leading(icon(&glyphs::PASTE, 12.0).color(t.text_secondary))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| {
                        if let Some(f) = st.extras.form.as_mut() {
                            f.paste_open = !f.paste_open;
                            f.error = None;
                        }
                    })
                    .build(k)
                    .key("server-paste-toggle"),
            ),
    );

    if form.paste_open {
        wrap = wrap.child(
            col()
                .w_full()
                .padding(10.0)
                .gap(8.0)
                .radius(8.0)
                .fill(k.c.layer_02)
                .border(1.0, t.border_strong)
                .child(
                    text("Paste an mcpServers JSON snippet or a single server object. Secret values go straight into masked fields.")
                        .font(k.ty.small)
                        .color(t.text_secondary)
                        .wrap(),
                )
                .child(
                    TextArea::new(&form.paste_text)
                        .label("Server JSON config")
                        .placeholder("{\"mcpServers\": { ... }}")
                        .auto_grow(3, 6)
                        .on_edit(|st: &mut AppState| match st.extras.form.as_mut() {
                            Some(f) => &mut f.paste_text,
                            None => &mut st.composer,
                        })
                        .build(k)
                        .key("server-paste-input")
                        .w_full(),
                )
                .child(
                    row().w_full().justify_end().child(
                        Button::new("Fill form")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(|st: &mut AppState| {
                                if let Some(f) = st.extras.form.as_mut() {
                                    let raw = f.paste_text.text.clone();
                                    if let Err(why) = f.apply_paste(&raw) {
                                        f.error = Some(why);
                                    }
                                }
                            })
                            .build(k)
                            .key("server-paste-apply"),
                    ),
                ),
        );
    }

    if let Some(err) = &form.error {
        wrap = wrap.child(notice_banner(err, t.danger, k, t));
    }
    if let Some(note) = &form.test_note {
        let color = if form.testing { t.text_secondary } else { t.success };
        wrap = wrap.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .children(form.testing.then(|| Spinner::new().size(11.0).build(k)))
                .child(text(note.clone()).font(k.ty.small).color(color).wrap()),
        );
    }

    wrap = wrap.child(labeled_input(
        "Name",
        &form.name,
        "e.g. Stock photos",
        "server-name",
        false,
        k,
        t,
        |st| match st.extras.form.as_mut() {
            Some(f) => &mut f.name,
            None => &mut st.composer,
        },
    ));

    let kind_picker = SegmentedControl::new(&["Program", "Web address"], Some(usize::from(form.is_web)))
        .key("server-kind")
        .fit()
        .on_pick(|st: &mut AppState, i, _| {
            if let Some(f) = st.extras.form.as_mut() {
                f.is_web = i == 1;
                f.error = None;
            }
        })
        .build(k);
    wrap = wrap.child(
        col()
            .w_full()
            .gap(4.0)
            .child(text("How it connects").font(k.ty.small).color(t.text_secondary))
            .child(row().child(kind_picker)),
    );

    if form.is_web {
        wrap = wrap
            .child(labeled_input(
                "Web address",
                &form.url,
                "https://example.com/mcp",
                "server-url",
                false,
                k,
                t,
                |st| match st.extras.form.as_mut() {
                    Some(f) => &mut f.url,
                    None => &mut st.composer,
                },
            ))
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(text("Sign-in header (optional)").font(k.ty.small).color(t.text_secondary))
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .child(
                                TextInput::new(&form.header_name)
                                    .label("Header name")
                                    .placeholder("Authorization")
                                    .width(Some(160.0))
                                    .on_edit(|st: &mut AppState| match st.extras.form.as_mut() {
                                        Some(f) => &mut f.header_name,
                                        None => &mut st.composer,
                                    })
                                    .build(k)
                                    .key("server-header-name"),
                            )
                            .child(
                                TextInput::new(&form.header_value)
                                    .label("Header value")
                                    .secure()
                                    .placeholder(if form.header_saved { "Saved — leave blank to keep" } else { "Secret value" })
                                    .on_edit(|st: &mut AppState| match st.extras.form.as_mut() {
                                        Some(f) => &mut f.header_value,
                                        None => &mut st.composer,
                                    })
                                    .build(k)
                                    .key("server-header-value")
                                    .grow(1.0)
                                    .min_w(0.0),
                            ),
                    ),
            );
    } else {
        wrap = wrap.child(labeled_input(
            "Command",
            &form.command,
            "npx -y some-mcp-server",
            "server-command",
            false,
            k,
            t,
            |st| match st.extras.form.as_mut() {
                Some(f) => &mut f.command,
                None => &mut st.composer,
            },
        ));

        let mut env_col = col().w_full().gap(6.0);
        env_col = env_col.child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text("Secrets (environment variables)").font(k.ty.small).color(t.text_secondary))
                .child(
                    Button::new("Add secret")
                        .leading(icon(&icons::PLUS, 11.0).color(t.text_secondary))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| {
                            if let Some(f) = st.extras.form.as_mut() {
                                f.env_rows.push(SecretField::default());
                            }
                        })
                        .build(k)
                        .key("server-env-add"),
                ),
        );
        for (idx, row_data) in form.env_rows.iter().enumerate() {
            env_col = env_col.child(
                row()
                    .key(format!("server-env-{idx}"))
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        TextInput::new(&row_data.name)
                            .label("Variable name")
                            .placeholder("API_KEY")
                            .width(Some(160.0))
                            .on_edit(move |st: &mut AppState| match st.extras.form.as_mut().and_then(|f| f.env_rows.get_mut(idx)) {
                                Some(r) => &mut r.name,
                                None => &mut st.composer,
                            })
                            .build(k)
                            .key(format!("server-env-name-{idx}")),
                    )
                    .child(
                        TextInput::new(&row_data.value)
                            .label("Secret value")
                            .secure()
                            .placeholder(if row_data.saved { "Saved — leave blank to keep" } else { "Secret value" })
                            .on_edit(move |st: &mut AppState| match st.extras.form.as_mut().and_then(|f| f.env_rows.get_mut(idx)) {
                                Some(r) => &mut r.value,
                                None => &mut st.composer,
                            })
                            .build(k)
                            .key(format!("server-env-val-{idx}"))
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        IconButton::new(&icons::CLOSE)
                            .label("Remove secret")
                            .variant(IconButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(move |st: &mut AppState| {
                                if let Some(f) = st.extras.form.as_mut()
                                    && idx < f.env_rows.len()
                                {
                                    f.env_rows.remove(idx);
                                }
                            })
                            .build(k)
                            .key(format!("server-env-rm-{idx}")),
                    ),
            );
        }
        wrap = wrap.child(env_col);
    }

    wrap.child(
        text(format!("Secret values are kept in {PLACE}, never in settings or shown to the AI."))
            .font(k.ty.small)
            .color(t.text_muted)
            .wrap(),
    )
}

#[allow(clippy::too_many_arguments)]
fn labeled_input(
    label: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    key: &'static str,
    secure: bool,
    k: &Kit,
    t: GenshortsTokens,
    on_edit: impl Fn(&mut AppState) -> &mut TextEdit + 'static,
) -> El {
    let mut input = TextInput::new(edit)
        .label(label)
        .placeholder(placeholder)
        .on_edit(on_edit);
    if secure {
        input = input.secure();
    }
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(k.ty.small).color(t.text_secondary))
        .child(input.build(k).key(key).w_full())
}

fn notice_banner(msg: &str, color: Color, k: &Kit, t: GenshortsTokens) -> El {
    row()
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(7.0)
        .radius(7.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, t.border_hairline)
        .child(icon(&glyphs::ALERT, 12.0).color(color))
        .child(text(msg.to_string()).font(k.ty.small).color(color).grow(1.0).min_w(0.0).wrap())
}

fn open_skill_folder_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new();
    opts.title = "Choose a skill folder".into();
    tx.open_folder(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            st.import_skills(vec![path]);
        }
    });
}

fn open_skill_file_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new().filter("Markdown", &["md"]);
    opts.title = "Choose a skill file".into();
    tx.open_files(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res {
            st.import_skills(paths);
        }
    });
}
