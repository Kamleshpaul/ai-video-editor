//! Tabs for YouTube videos, and the screen in one: watch it, mark the parts to keep, import those.

use super::import::poster;
use crate::glyphs;
use crate::state::{AppState, format_secs};
use crate::theme::{GenshortsTokens, icons, mono_medium, mono_style};
use crate::youtube::{Cut, Cutter, Stage};
use rune::{Color, Cursor, Drag, El, Phase, ScrollSpec, Shape, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress};

const SIDE: f32 = 300.0;
const STRIP_H: f32 = 84.0;
const SMALL: TextStyle = TextStyle::new(11.5, 400.0);

/// The row of tabs, once there is more than the project.
pub fn tabs(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if s.youtube.tabs.is_empty() {
        return None;
    }
    let tab = |key: String, mark: &'static rune::Icon, name: String, on: bool| {
        row()
            .key(key)
            .role("tab")
            .label(name.clone())
            .h_full()
            .max_w(240.0)
            .px(12.0)
            .gap(7.0)
            .center_y()
            .fill(if on { t.surface_canvas } else { t.surface_chrome })
            .border_sides([0.0, 1.0, 0.0, 0.0], t.border_hairline)
            .hover(k.c.hover)
            .child(icon(mark, 13.0).color(if on { t.accent_text } else { t.text_muted }))
            .child(text(name).font(k.ty.ui_compact).color(if on { t.text_primary } else { t.text_secondary }).truncate())
    };
    let active = s.youtube.active;
    let mut all = row()
        .key("tabs")
        .w_full()
        .h(32.0)
        .fill(t.surface_chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline)
        .child(tab("tab-project".into(), &icons::MARK, s.history.project().name.clone(), active.is_none()).on_press(|st: &mut AppState| st.show_tab(None)));
    for one in &s.youtube.tabs {
        let id = one.id;
        let mark = if one.sound_only { &icons::MUSIC } else { &glyphs::YOUTUBE };
        all = all.child(
            tab(format!("tab-{id}"), mark, one.video.title.clone(), active == Some(id))
                .pr(6.0)
                .on_press(move |st: &mut AppState| st.show_tab(Some(id)))
                .child(
                    el().key(format!("tab-close-{id}"))
                        .role("button")
                        .label(format!("Close {}", one.video.title))
                        .size(18.0, 18.0)
                        .radius(4.0)
                        .center()
                        .hover(k.c.hover)
                        .on_press(move |st: &mut AppState| st.close_tab(id))
                        .child(icon(&icons::CLOSE, 10.0).color(t.text_muted)),
                ),
        );
    }
    Some(all)
}

pub fn view(s: &AppState, tab: &Cutter, k: &Kit, t: GenshortsTokens) -> El {
    let body = match &tab.stage {
        Stage::Ready(source) => row()
            .key("cutter-ready")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .h_full()
                    .child(stage(s, tab, source.size, t))
                    .child(super::h_rule("cut-rule", t))
                    .child(controls(tab, k, t))
                    .child(super::h_rule("cut-rule-2", t))
                    .child(strip(tab, t)),
            )
            .child(super::v_rule("cut-side-rule", t))
            .child(side(tab, k, t)),
        Stage::Fetching(part) => {
            let words = if *part > 0.0 { format!("Downloading {}%", (part * 100.0) as u32) } else { "Getting ready…".into() };
            let id = tab.id;
            waiting(s, tab, k, t)
                .child(el().key("fetch-progress").w(300.0).child(Progress::new(Some(*part)).label(words).build(k)))
                .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular).on_press(move |st: &mut AppState| st.close_tab(id)).build(k).key("fetch-cancel"))
        }
        Stage::Failed(why) => {
            let (again, close) = (tab.id, tab.id);
            waiting(s, tab, k, t).child(text(why.clone()).font(TextStyle::new(13.0, 400.0)).color(t.danger).wrap().max_w(420.0).key("fetch-problem")).child(
                row()
                    .gap(8.0)
                    .child(Button::new("Close").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular).on_press(move |st: &mut AppState| st.close_tab(close)).build(k).key("fetch-close"))
                    .child(Button::new("Try again").variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).on_press(move |st: &mut AppState| st.fetch_tab(again)).build(k).key("fetch-again")),
            )
        }
    };
    col().key("cutter").w_full().grow(1.0).min_h(0.0).fill(t.surface_canvas).child(body)
}

fn waiting(s: &AppState, tab: &Cutter, k: &Kit, t: GenshortsTokens) -> El {
    col()
        .key("cutter-waiting")
        .w_full()
        .grow(1.0)
        .center()
        .gap(14.0)
        .child(poster(s, &tab.video.id, 256.0, 144.0, k, t))
        .child(text(tab.video.title.clone()).font(TextStyle::new(15.0, 600.0)).color(t.text_primary).truncate().max_w(480.0))
}

fn stage(s: &AppState, tab: &Cutter, size: (u32, u32), t: GenshortsTokens) -> El {
    let frame = el().w_full().h_full().fill(Color::BLACK).clip_rounded(6.0);
    let layer = el().absolute(0.0, 0.0).w_full().h_full();
    let picture = match (&s.preview_composite, tab.sound_only) {
        (_, true) => match s.youtube.pictures.get(&tab.video.id) {
            Some(px) => frame.child(layer.pixels_fit(px, SurfaceFit::Fit)),
            None => frame.center().child(icon(&icons::MUSIC, 40.0).color(Color::srgba(0xffffff60))),
        },
        // Pictures of the app have no player.
        (Some(px), _) if s.scene_mode => frame.child(layer.pixels_fit(px, SurfaceFit::Fit)),
        _ => frame.child(layer.key("cut-surface").native_surface(&s.youtube.surface, SurfaceFit::Fit)),
    };
    col()
        .key("cut-stage")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .center()
        .fill(t.surface_stage)
        .child(el().aspect_fit(size.0.max(1) as f32 / size.1.max(1) as f32).w_full().h_full().radius(6.0).child(picture))
}

/// Minutes, seconds and tenths: "1:02.5".
pub fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    let (hours, minutes) = (tenths / 36_000, tenths / 600 % 60);
    let rest = format!("{:02}.{}", tenths / 10 % 60, tenths % 10);
    if hours > 0 { format!("{hours}:{minutes:02}:{rest}") } else { format!("{minutes}:{rest}") }
}

fn controls(tab: &Cutter, k: &Kit, t: GenshortsTokens) -> El {
    let small = |mark: &'static rune::Icon, label: &'static str| {
        IconButton::new(mark).label(label).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small)
    };
    let mark = |key: &'static str, picture: &'static rune::Icon, label: &'static str, letter: &'static str, start: bool| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .radius(7.0)
            .center_y()
            .fill(k.c.layer_02)
            .border(1.0, t.border_hairline)
            .hover(k.c.hover)
            .on_press(move |st: &mut AppState| st.mark_cut(start))
            .child(icon(picture, 13.0).color(t.text_secondary))
            .child(text(label).font(k.ty.ui_compact).color(t.text_primary))
            .child(text(letter).font(mono_style(10.5)).color(t.text_muted))
    };
    let play = el()
        .key("cut-play")
        .role("button")
        .label(if tab.playing { "Pause" } else { "Play" })
        .size(30.0, 30.0)
        .radius(15.0)
        .fill(t.text_primary)
        .center()
        .on_press(|st: &mut AppState| st.play_cutter())
        .child(icon(if tab.playing { &icons::PAUSE } else { &icons::PLAY }, 13.0).color(t.surface_chrome));
    row()
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(6.0)
        .center_y()
        .fill(t.surface_chrome)
        .child(small(&icons::STEP_BACK, "Previous frame").on_press(|st: &mut AppState| st.step_cutter(-1)).build(k).key("cut-prev"))
        .child(play)
        .child(small(&icons::STEP_FWD, "Next frame").on_press(|st: &mut AppState| st.step_cutter(1)).build(k).key("cut-next"))
        .child(text(clock(tab.playhead)).font(mono_medium(11.5)).color(t.text_primary).pl(6.0))
        .child(text("/").font(mono_style(10.5)).color(t.text_muted))
        .child(text(clock(tab.seconds())).font(mono_style(11.5)).color(t.text_muted))
        .child(el().grow(1.0))
        .child(mark("cut-start-here", &glyphs::CUT_START, "Start here", "I", true))
        .child(mark("cut-end-here", &glyphs::CUT_END, "End here", "O", false))
        .child(el().grow(1.0))
        .child(small(&icons::MINUS, "See more").on_press(|st: &mut AppState| zoom(st, 0.5)).build(k).key("cut-zoom-out"))
        .child(small(&icons::PLUS, "See closer").on_press(|st: &mut AppState| zoom(st, 2.0)).build(k).key("cut-zoom-in"))
}

/// Towards the playhead, when it can be seen.
pub fn zoom(st: &mut AppState, factor: f64) {
    if let Some(tab) = st.youtube.tab_mut() {
        let at = f64::from(tab.place(tab.playhead));
        tab.zoom(factor, if (0.0..=1.0).contains(&at) { at } else { 0.5 });
    }
}

/// The whole video from left to right, with the parts to keep standing out.
fn strip(tab: &Cutter, t: GenshortsTokens) -> El {
    let (from, long) = tab.view;
    let mut ruler = el().w_full().h(20.0);
    const STEPS: [f64; 14] = [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0];
    let step = STEPS.into_iter().find(|s| long / s <= 9.0).unwrap_or(7200.0);
    let mut at = (from / step).ceil() * step;
    while at < from + long * 0.97 {
        let words = if step < 1.0 { clock(at) } else { format_secs(at) };
        ruler = ruler.child(
            row().absolute_frac(tab.place(at), 0.0).h(20.0).gap(4.0).child(el().w(1.0).h(7.0).fill(t.border_strong)).child(text(words).font(mono_style(9.5)).color(t.text_muted).pt(2.0)),
        );
        at += step;
    }

    let mut lane = el()
        .key("cut-strip")
        .w_full()
        .h(STRIP_H)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(t.surface_stage)
        .on_layout(|st: &mut AppState, [_, _, w, _]| {
            if let Some(tab) = st.youtube.tab_mut() {
                tab.strip_w = w;
            }
        })
        .on_drag(|st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            let Some((from, long)) = st.youtube.tab().map(|t| t.view) else { return };
            st.pause_cutter();
            st.seek_cutter(from + long * f64::from((drag.x / drag.w.max(1.0)).clamp(0.0, 1.0)));
            tx.instant();
        })
        .on_wheel(|st: &mut AppState, ev: rune::WheelEvent, _: &mut Tx| {
            let Some(tab) = st.youtube.tab_mut() else { return false };
            let w = tab.strip_w.max(1.0);
            if let Some(factor) = super::timeline::wheel_zoom(&ev).filter(|_| ev.mods.cmd || ev.mods.alt) {
                tab.zoom(factor, f64::from(ev.x / w));
            } else {
                // There is nowhere to go up or down, so that moves along too.
                let by = if ev.dx.abs() > ev.dy.abs() { ev.dx } else { ev.dy };
                tab.slide(-f64::from(by / w) * tab.view.1);
            }
            true
        })
        .on_magnify(|st: &mut AppState, ev: rune::MagnifyEvent, _: &mut Tx| {
            if let Some(tab) = st.youtube.tab_mut() {
                let place = f64::from(ev.x / tab.strip_w.max(1.0));
                tab.zoom(f64::from(1.0 + ev.delta).max(0.2), place);
            }
            true
        });
    let w = tab.strip_w.max(200.0);
    let wave_h = if tab.sound_only { STRIP_H } else { 26.0 };
    if !tab.sound_only {
        let tiles = (w / 92.0).ceil().max(1.0) as usize;
        let mut pictures = row().absolute(0.0, 0.0).w_full().h(STRIP_H - wave_h);
        for i in 0..tiles {
            let at = from + (i as f64 + 0.5) / tiles as f64 * long;
            let nearest = ((at / tab.seconds().max(0.001)) * tab.pictures.len() as f64) as usize;
            let tile = el().grow(1.0).w(0.0).h_full();
            pictures = pictures.child(match tab.pictures.get(nearest).and_then(Option::as_ref) {
                Some(px) => tile.pixels_fit(px, SurfaceFit::Fill),
                None => tile,
            });
        }
        lane = lane.child(pictures);
    }
    lane = lane.child(el().absolute(0.0, STRIP_H - wave_h).w_full().h(wave_h).shape(wave(tab, w, wave_h, t)));
    // What isn't kept is dimmed.
    for (a, b) in gaps(&tab.cuts, from, from + long) {
        lane = lane.child(between(tab, a, b).fill(if t.dark { Color::srgba(0x000000a0) } else { Color::srgba(0xffffffa8) }));
    }
    for cut in &tab.cuts {
        if cut.to > from && cut.from < from + long {
            lane = lane.child(part(tab, cut, t));
        }
    }
    // Over the lane, so the edges of the parts can be held outside them.
    let handles = tab.cuts.iter().flat_map(|cut| [handle(tab, cut, true, t), handle(tab, cut, false, t)]).flatten();
    let at = tab.place(tab.playhead);
    let needle = (-0.001..=1.001).contains(&at).then(|| {
        el().key("cut-needle").absolute_frac(at.clamp(0.0, 1.0), 0.0).w(2.0).h(STRIP_H + 8.0).ml(-1.0).mt(-4.0).radius(1.0).fill(t.playhead).a11y_hidden()
    });
    col()
        .w_full()
        .px(14.0)
        .pt(8.0)
        .pb(14.0)
        .gap(2.0)
        .fill(t.surface_chrome)
        .child(ruler)
        .child(el().w_full().h(STRIP_H).child(lane).children(needle).children(handles))
}

/// What no part covers between two moments.
pub fn gaps(cuts: &[Cut], from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut left = Vec::new();
    let mut at = from;
    // They are in order of where they start, except for one that is being dragged.
    let mut sorted: Vec<&Cut> = cuts.iter().collect();
    sorted.sort_by(|a, b| a.from.total_cmp(&b.from));
    for cut in sorted {
        if cut.from > at {
            left.push((at, cut.from.min(to)));
        }
        at = at.max(cut.to);
        if at >= to {
            return left;
        }
    }
    left.push((at, to));
    left
}

fn between(tab: &Cutter, from: f64, to: f64) -> El {
    let (a, b) = (tab.place(from).clamp(0.0, 1.0), tab.place(to).clamp(0.0, 1.0));
    el().absolute_frac(a, 0.0).right_frac(1.0 - b).h(STRIP_H)
}

fn part(tab: &Cutter, cut: &Cut, t: GenshortsTokens) -> El {
    let on = tab.picked == Some(cut.id);
    between(tab, cut.from, cut.to).key(format!("cut-part-{}", cut.id)).radius(4.0).border(if on { 2.0 } else { 1.0 }, if on { t.accent } else { Color::srgba(0xffffffb0) }).a11y_hidden()
}

fn handle(tab: &Cutter, cut: &Cut, start: bool, t: GenshortsTokens) -> Option<El> {
    let at = tab.place(if start { cut.from } else { cut.to });
    if !(-0.0005..=1.0005).contains(&at) {
        return None;
    }
    let id = cut.id;
    let on = tab.picked == Some(id);
    Some(
        el().key(format!("cut-{}-{id}", if start { "from" } else { "to" }))
            .label(if start { "Start of the part" } else { "End of the part" })
            .absolute_frac(at.clamp(0.0, 1.0), 0.0)
            .w(12.0)
            .h(STRIP_H)
            .ml(if start { -2.0 } else { -10.0 })
            .center()
            .cursor(Cursor::ResizeEw)
            .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| pull(st, id, start, *drag, tx))
            .child(el().w(if on { 6.0 } else { 4.0 }).h(28.0).radius(3.0).fill(if on { t.accent } else { Color::WHITE }).border(1.0, Color::srgba(0x00000040))),
    )
}

fn pull(st: &mut AppState, id: u64, start: bool, drag: Drag, tx: &mut Tx) {
    st.pause_cutter();
    let Some(tab) = st.youtube.tab_mut() else { return };
    let Some(cut) = tab.cuts.iter().find(|c| c.id == id) else { return };
    if matches!(drag.phase, Phase::Down) {
        tab.pulling = Some((id, start, if start { cut.from } else { cut.to }));
        tab.picked = Some(id);
    }
    let Some((_, _, was)) = tab.pulling.filter(|p| (p.0, p.1) == (id, start)) else { return };
    let moved = f64::from(drag.dx / tab.strip_w.max(1.0)) * tab.view.1;
    tab.pull(id, start, was + moved);
    let now = tab.cuts.iter().find(|c| c.id == id).map(|c| if start { c.from } else { c.to });
    if matches!(drag.phase, Phase::Up) {
        tab.pulling = None;
        tab.cuts.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    // The picture at the edge is what it is dragged by.
    if let Some(now) = now {
        st.seek_cutter(now);
    }
    tx.instant();
}

fn wave(tab: &Cutter, w: f32, h: f32, t: GenshortsTokens) -> Shape {
    const BAR: f32 = 4.0;
    let bars = (w / BAR) as usize;
    let mut shape = Shape::with_capacity(bars);
    if tab.wave.is_empty() {
        return shape;
    }
    let a_second = tab.wave.len() as f64 / tab.seconds().max(0.001);
    let place = |i: usize| ((tab.view.0 + i as f64 * f64::from(BAR / w) * tab.view.1) * a_second).max(0.0) as usize;
    for i in 0..bars {
        let a = place(i).min(tab.wave.len() - 1);
        let b = place(i + 1).clamp(a + 1, tab.wave.len());
        let loud = tab.wave[a..b].iter().copied().fold(0.0f32, f32::max);
        let tall = (loud * (h - 6.0)).max(2.0);
        shape = shape.rounded_rect([i as f32 * BAR, (h - tall) / 2.0, 2.5, tall], 1.0, t.waveform_bar);
    }
    shape
}

fn side(tab: &Cutter, k: &Kit, t: GenshortsTokens) -> El {
    let head = row()
        .w_full()
        .center_y()
        .child(text("Parts to keep").font(TextStyle::new(13.0, 600.0)).color(t.text_primary))
        .child(el().grow(1.0))
        .child(
            Button::new("Add part")
                .leading(icon(&icons::PLUS, 12.0).color(t.text_secondary))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.add_cut())
                .build(k)
                .key("cut-add"),
        );
    let list = if tab.cuts.is_empty() {
        col().w_full().grow(1.0).center().child(
            text("Go to where a part begins and press “Start here”. You can keep as many parts as you like.").font(SMALL).color(t.text_muted).align(rune::Align::Center).wrap().max_w(220.0),
        )
    } else {
        col()
            .key("cut-list")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(4.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .children(tab.cuts.iter().enumerate().map(|(i, cut)| one(tab, i, cut, k, t)))
    };
    col().w(SIDE).h_full().padding(14.0).gap(12.0).fill(t.surface_panel).child(head).child(list).child(finish(tab, k, t))
}

fn one(tab: &Cutter, i: usize, cut: &Cut, k: &Kit, t: GenshortsTokens) -> El {
    let id = cut.id;
    let on = tab.picked == Some(id);
    let playing = on && tab.playing;
    let small = |key: String, mark: &'static rune::Icon, label: String| {
        el().key(key).role("button").label(label).size(26.0, 26.0).radius(6.0).center().hover(k.c.hover).child(icon(mark, 12.0).color(t.text_secondary))
    };
    row()
        .key(format!("cut-row-{id}"))
        .role("button")
        .label(format!("Part {}", i + 1))
        .w_full()
        .h(50.0)
        .pl(12.0)
        .pr(6.0)
        .gap(2.0)
        .radius(8.0)
        .center_y()
        .fill(if on { t.accent_soft } else { k.c.layer_02 })
        .border(1.0, if on { t.accent } else { t.border_hairline })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.pick_cut(id))
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .gap(2.0)
                .child(text(format!("Part {} · {:.1} s", i + 1, cut.to - cut.from)).font(k.ty.ui_compact).color(t.text_primary))
                .child(text(format!("{} – {}", clock(cut.from), clock(cut.to))).font(mono_style(11.0)).color(t.text_muted)),
        )
        .child(small(format!("cut-play-{id}"), if playing { &icons::PAUSE } else { &icons::PLAY }, format!("Play part {}", i + 1)).on_press(move |st: &mut AppState| st.play_cut(id)))
        .child(small(format!("cut-remove-{id}"), &icons::TRASH, format!("Remove part {}", i + 1)).on_press(move |st: &mut AppState| st.remove_cut(Some(id))))
}

fn finish(tab: &Cutter, k: &Kit, t: GenshortsTokens) -> El {
    if let Some(part) = tab.importing {
        return col()
            .w_full()
            .gap(10.0)
            .child(Progress::new(Some(part)).label("Cutting").build(k))
            .child(
                row().w_full().center_y().justify_between().child(text(format!("Cutting… {}%", (part * 100.0) as u32)).font(SMALL).color(t.text_secondary)).child(
                    Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.stop_importing_cuts()).build(k).key("cut-stop"),
                ),
            );
    }
    let words = match tab.cuts.len() {
        0 if tab.sound_only => "Import all of the sound".to_string(),
        0 => "Import the whole video".to_string(),
        1 => "Import 1 part".to_string(),
        n => format!("Import {n} parts"),
    };
    let long = if tab.cuts.is_empty() { tab.seconds() } else { tab.length_of_cuts() };
    col()
        .w_full()
        .gap(8.0)
        .child(text(format!("{} in all. Each part becomes a file in your project.", format_secs(long))).font(SMALL).color(t.text_muted).wrap())
        .child(
            Button::new(words)
                .leading(icon(&icons::CHECK, 13.0).color(Color::WHITE))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.import_cuts())
                .build(k)
                .w_full()
                .key("cut-import"),
        )
}
