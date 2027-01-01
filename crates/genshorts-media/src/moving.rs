//! Drawings that move: an SVG whose parts come in, change and leave as time goes by. It stays a
//! drawing in the project and is drawn afresh for every frame, at the size it is shown, by the
//! same code on every system.
//!
//! Parts move by three attributes of ours (`data-in`, `data-out`, `data-loop`) and by SVG's own
//! `<animate>`, `<set>` and `<animateTransform>`.
use crate::graphic::{MOST_TEXT, options_with, rendered};
use crate::{MediaError, Result, ThumbImage};
use resvg::usvg::{self, roxmltree};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write;
use std::path::PathBuf;

/// A moment of a drawing: seconds since it came in, and until its clip ends when that is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub at: f64,
    pub left: Option<f64>,
}

#[derive(Debug)]
pub(crate) struct Drawing {
    root: Node,
    side: (f64, f64),
    /// When everything that comes in is in place.
    pub settled: f64,
    pub moves: bool,
    fonts: Vec<PathBuf>,
}

#[derive(Debug, Default)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Kid>,
    changes: Vec<Change>,
    acts: Vec<Act>,
    /// Where it is, before its own transform is applied: x, y, width, height.
    bounds: [f64; 4],
    /// How long its outline is, when it is one that gets drawn.
    length: f64,
}

#[derive(Debug)]
enum Kid {
    Node(Node),
    Text(String),
}

/// One of ours: a way in, out or round and round.
#[derive(Clone, Copy, Debug)]
struct Act {
    kind: Kind,
    how: How,
    begin: f64,
    lasts: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    In,
    Out,
    Loop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Fade,
    Pop,
    Rise,
    Drop,
    Left,
    Right,
    Zoom,
    GrowX,
    GrowY,
    Wipe,
    Draw,
    Count,
    Type,
    Spin,
    Pulse,
    Float,
    Wiggle,
    Blink,
}

const WAYS: [(&str, Kind); 13] = [
    ("fade", Kind::Fade),
    ("pop", Kind::Pop),
    ("rise", Kind::Rise),
    ("drop", Kind::Drop),
    ("left", Kind::Left),
    ("right", Kind::Right),
    ("zoom", Kind::Zoom),
    ("grow-x", Kind::GrowX),
    ("grow-y", Kind::GrowY),
    ("wipe", Kind::Wipe),
    ("draw", Kind::Draw),
    ("count", Kind::Count),
    ("type", Kind::Type),
];
const LOOPS: [(&str, Kind); 5] = [("spin", Kind::Spin), ("pulse", Kind::Pulse), ("float", Kind::Float), ("wiggle", Kind::Wiggle), ("blink", Kind::Blink)];

/// SVG's own animation of one attribute.
#[derive(Clone, Debug)]
struct Change {
    attr: String,
    /// `rotate`, `scale` and so on, for a transform.
    transform: Option<String>,
    added: bool,
    values: Vec<String>,
    times: Vec<f64>,
    splines: Vec<[f64; 4]>,
    jumps: bool,
    begin: f64,
    lasts: f64,
    repeats: f64,
    stays: bool,
}

const SHAPES: [&str; 7] = ["path", "line", "polyline", "polygon", "rect", "circle", "ellipse"];
/// A drawing with more parts than this can't be drawn in time.
const MOST_PARTS: usize = 4000;

fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(MediaError::Message(why.into()))
}

impl Drawing {
    pub fn read(svg: &str, fonts: &[PathBuf]) -> Result<Self> {
        if svg.len() > MOST_TEXT {
            return fail(format!("The SVG is {} KB; {} KB is the most.", svg.len() / 1024, MOST_TEXT / 1024));
        }
        let limits = roxmltree::ParsingOptions { nodes_limit: 50_000, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(svg, limits).map_err(|e| MediaError::Message(format!("That SVG can't be read: {e}")))?;
        if doc.root_element().tag_name().name() != "svg" {
            return fail("That isn't an <svg> element.");
        }
        let mut count = 0;
        let mut root = read_node(doc.root_element(), &mut count, 0)?;
        root.attrs.retain(|(k, _)| k != "xmlns");
        root.attrs.push(("xmlns".into(), "http://www.w3.org/2000/svg".into()));
        let mut settled = 0.0f64;
        let mut moves = false;
        root.each(&mut |n| {
            for act in &n.acts {
                moves = true;
                if act.how == How::In {
                    settled = settled.max(act.begin + act.lasts);
                }
            }
            for change in &n.changes {
                moves = true;
                if change.repeats.is_finite() {
                    settled = settled.max(change.begin + change.lasts * change.repeats);
                }
            }
        });
        let mut drawing = Self { root, side: (1.0, 1.0), settled, moves, fonts: fonts.to_vec() };
        drawing.measure()?;
        Ok(drawing)
    }

    pub fn size(&self) -> (f64, f64) {
        self.side
    }

    /// Finds out where each moving part is and how long lines are, by laying it all out once.
    fn measure(&mut self) -> Result<()> {
        let mut n = 0;
        self.root.each_mut(&mut |node| {
            // Its own id may be used elsewhere, so only parts without one are given one.
            if SHAPES.contains(&node.name.as_str()) && node.get("id").is_none() {
                node.attrs.push(("id".into(), format!("gs-shape-{n}")));
                n += 1;
            }
        });
        let mut text = String::new();
        self.root.write(&mut text, &mut Pen { moment: None, unit: 1.0, clips: 0, measured: 0 });
        let options = options_with(&self.fonts);
        let tree = usvg::Tree::from_str(&text, &options.options, &options.resolvers()).map_err(|e| MediaError::Message(format!("That SVG can't be drawn: {e}")))?;
        self.side = (f64::from(tree.size().width()), f64::from(tree.size().height()));
        let mut part = 0;
        self.root.each_mut(&mut |node| {
            if !node.acts.is_empty() {
                if let Some(b) = tree.node_by_id(&format!("gs-part-{part}")).and_then(|found| found.bounding_box()) {
                    node.bounds = [b.x(), b.y(), b.width(), b.height()].map(f64::from);
                }
                part += 1;
            }
            if let Some(usvg::Node::Path(path)) = node.get("id").and_then(|id| tree.node_by_id(id)) {
                node.length = length(path.data());
            }
        });
        Ok(())
    }

    /// The SVG as it is at one moment.
    pub fn at(&self, moment: Moment) -> String {
        let mut text = String::new();
        let unit = self.side.0.min(self.side.1);
        self.root.write(&mut text, &mut Pen { moment: Some(moment), unit, clips: 0, measured: 0 });
        text
    }

    /// *Blocking.* The picture at one moment, its longer side `side` pixels.
    pub fn draw(&self, moment: Moment, side: u32) -> Result<ThumbImage> {
        self.draw_text(&self.at(moment), side)
    }

    /// *Blocking.* What [`Drawing::at`] wrote, as pixels.
    pub fn draw_text(&self, svg: &str, side: u32) -> Result<ThumbImage> {
        let picture = rendered(svg, side, &self.fonts)?;
        Ok(ThumbImage { width: picture.width(), height: picture.height(), rgba: picture.take() })
    }
}

/// What is needed while an SVG is written out.
struct Pen {
    /// None while measuring: then everything is in place.
    moment: Option<Moment>,
    /// The drawing's shorter side: how far parts come from.
    unit: f64,
    clips: usize,
    measured: usize,
}

/// What a part's ways in and out make of it.
struct Pose {
    alpha: f64,
    moved: (f64, f64),
    scale: (f64, f64),
    /// The point it grows and turns about, as fractions of its bounds.
    about: (f64, f64),
    turn: f64,
    /// How much of it is there: from the left, along its lines, of its number, and of its letters.
    wiped: f64,
    drawn: f64,
    counted: Option<f64>,
    typed: f64,
}

impl Node {
    fn get(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn each(&self, f: &mut dyn FnMut(&Node)) {
        f(self);
        for kid in &self.kids {
            if let Kid::Node(n) = kid {
                n.each(f);
            }
        }
    }

    fn each_mut(&mut self, f: &mut dyn FnMut(&mut Node)) {
        f(self);
        for kid in &mut self.kids {
            if let Kid::Node(n) = kid {
                n.each_mut(f);
            }
        }
    }

    fn pose(&self, moment: Moment, unit: f64) -> Pose {
        let mut p = Pose { alpha: 1.0, moved: (0.0, 0.0), scale: (1.0, 1.0), about: (0.5, 0.5), turn: 0.0, wiped: 1.0, drawn: 1.0, counted: None, typed: 1.0 };
        for act in &self.acts {
            if act.how == How::Loop {
                let t = moment.at / act.lasts;
                let wave = (t * TAU).sin();
                match act.kind {
                    Kind::Spin => p.turn += t.fract() * 360.0,
                    Kind::Pulse => {
                        let s = 1.0 + 0.06 * wave;
                        p.scale = (p.scale.0 * s, p.scale.1 * s);
                    }
                    Kind::Float => p.moved.1 += wave * unit * 0.015,
                    Kind::Wiggle => p.turn += wave * 5.0,
                    _ => p.alpha *= 0.55 + 0.45 * (t * TAU).cos(),
                }
                continue;
            }
            // How far in it is, 0 to 1.
            let t = match act.how {
                How::Out => moment.left.map_or(1.0, |left| left / act.lasts),
                _ => (moment.at - act.begin) / act.lasts,
            }
            .clamp(0.0, 1.0);
            if t >= 1.0 {
                continue;
            }
            let eased = 1.0 - (1.0 - t).powi(3);
            let away = 1.0 - eased;
            let soon = (t * 2.5).min(1.0);
            match act.kind {
                Kind::Fade => p.alpha *= t,
                Kind::Pop => {
                    // Past its size and back, but on its way out only smaller.
                    let s = if act.how == How::Out { eased } else { 1.0 - (-6.0 * t).exp() * (t * 9.0).cos() * (1.0 - t) };
                    p.scale = (p.scale.0 * s, p.scale.1 * s);
                    p.alpha *= (t * 5.0).min(1.0);
                }
                Kind::Rise => (p.moved.1, p.alpha) = (p.moved.1 + away * unit * 0.12, p.alpha * soon),
                Kind::Drop => (p.moved.1, p.alpha) = (p.moved.1 - away * unit * 0.12, p.alpha * soon),
                Kind::Left => (p.moved.0, p.alpha) = (p.moved.0 - away * unit * 0.2, p.alpha * soon),
                Kind::Right => (p.moved.0, p.alpha) = (p.moved.0 + away * unit * 0.2, p.alpha * soon),
                Kind::Zoom => {
                    let s = 1.0 + 0.8 * away;
                    p.scale = (p.scale.0 * s, p.scale.1 * s);
                    p.alpha *= soon;
                }
                Kind::GrowX => (p.scale.0, p.about) = (p.scale.0 * eased, (0.0, 0.5)),
                Kind::GrowY => (p.scale.1, p.about) = (p.scale.1 * eased, (0.5, 1.0)),
                Kind::Wipe => p.wiped = p.wiped.min(eased),
                Kind::Draw => p.drawn = p.drawn.min(t * t * (3.0 - 2.0 * t)),
                Kind::Count => p.counted = Some(eased),
                Kind::Type => p.typed = p.typed.min(t),
                Kind::Spin | Kind::Pulse | Kind::Float | Kind::Wiggle | Kind::Blink => {}
            }
        }
        p
    }

    fn write(&self, out: &mut String, pen: &mut Pen) {
        self.write_as(out, pen, 1.0, None, 1.0);
    }

    /// `drawn`, `counted` and `typed` come from a part it is in.
    fn write_as(&self, out: &mut String, pen: &mut Pen, mut drawn: f64, mut counted: Option<f64>, mut typed: f64) {
        let mut wrapped = false;
        if !self.acts.is_empty() {
            let [x, y, w, h] = self.bounds;
            match pen.moment {
                None => {
                    // Not quite solid, or a plain group would be taken out before it's measured.
                    let _ = write!(out, r#"<g id="gs-part-{}" opacity="0.999">"#, pen.measured);
                    pen.measured += 1;
                    wrapped = true;
                }
                Some(moment) => {
                    let p = self.pose(moment, pen.unit);
                    drawn = drawn.min(p.drawn);
                    counted = p.counted.or(counted);
                    typed = typed.min(p.typed);
                    if p.alpha <= 0.001 || p.scale.0.abs() < 0.001 || p.scale.1.abs() < 0.001 || p.wiped <= 0.0 {
                        return;
                    }
                    if p.wiped < 1.0 {
                        let _ = write!(
                            out,
                            r#"<clipPath id="gs-wipe-{0}"><rect x="{1:.3}" y="{2:.3}" width="{3:.3}" height="{4:.3}"/></clipPath><g clip-path="url(#gs-wipe-{0})">"#,
                            pen.clips,
                            x - pen.unit * 0.02,
                            y - pen.unit * 0.05,
                            ((w + pen.unit * 0.04) * p.wiped).max(0.001),
                            h + pen.unit * 0.1,
                        );
                        pen.clips += 1;
                    }
                    let (cx, cy) = (x + w * p.about.0, y + h * p.about.1);
                    let _ = write!(
                        out,
                        r#"<g opacity="{:.4}" transform="translate({:.3} {:.3}) rotate({:.3}) scale({:.5} {:.5}) translate({:.3} {:.3})">"#,
                        p.alpha.clamp(0.0, 1.0),
                        cx + p.moved.0,
                        cy + p.moved.1,
                        p.turn,
                        p.scale.0,
                        p.scale.1,
                        -cx,
                        -cy
                    );
                    self.write_plain(out, pen, drawn, counted, typed);
                    out.push_str(if p.wiped < 1.0 { "</g></g>" } else { "</g>" });
                    return;
                }
            }
        }
        self.write_plain(out, pen, drawn, counted, typed);
        if wrapped {
            out.push_str("</g>");
        }
    }

    fn write_plain(&self, out: &mut String, pen: &mut Pen, drawn: f64, counted: Option<f64>, typed: f64) {
        let changed = pen.moment.map(|m| self.changed(m.at)).unwrap_or_default();
        let _ = write!(out, "<{}", self.name);
        let outlined = drawn < 1.0 && self.length > 0.0;
        for (k, v) in self.attrs.iter().filter(|(k, _)| !changed.iter().any(|(c, _)| c == k)).chain(&changed) {
            if outlined && matches!(k.as_str(), "stroke-dasharray" | "stroke-dashoffset" | "fill-opacity" | "stroke-opacity") {
                continue;
            }
            let _ = write!(out, r#" {k}=""#);
            escape(out, v);
            out.push('"');
        }
        if outlined {
            let number = |key: &str| self.get(key).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(1.0);
            let shown = if drawn <= 0.0 { 0.0 } else { number("stroke-opacity") };
            let filled = number("fill-opacity") * ((drawn - 0.55) / 0.45).clamp(0.0, 1.0);
            let long = (self.length * drawn).max(0.001);
            let _ = write!(
                out,
                r#" stroke-dasharray="{}" stroke-opacity="{shown:.3}" fill-opacity="{filled:.3}""#,
                dashes(self.get("stroke-dasharray").unwrap_or(""), long, self.length * 1.1 + 1.0),
            );
        }
        out.push('>');
        // Letters are counted over the whole text, whatever pieces it is in.
        let mut letters = if typed < 1.0 && self.name == "text" { Some((self.letters() as f64 * typed).floor() as usize) } else { None };
        self.write_kids(out, pen, drawn, counted, typed, &mut letters);
        let _ = write!(out, "</{}>", self.name);
    }

    fn write_kids(&self, out: &mut String, pen: &mut Pen, drawn: f64, counted: Option<f64>, typed: f64, letters: &mut Option<usize>) {
        for kid in &self.kids {
            match kid {
                Kid::Node(n) if letters.is_some() => {
                    let _ = write!(out, "<{}", n.name);
                    for (k, v) in &n.attrs {
                        let _ = write!(out, r#" {k}=""#);
                        escape(out, v);
                        out.push('"');
                    }
                    out.push('>');
                    n.write_kids(out, pen, drawn, counted, typed, letters);
                    let _ = write!(out, "</{}>", n.name);
                }
                Kid::Node(n) => n.write_as(out, pen, drawn, counted, typed),
                Kid::Text(text) => {
                    let mut text = match counted {
                        Some(k) if self.name != "style" => counting(text, k),
                        _ => text.clone(),
                    };
                    if let Some(left) = letters {
                        let kept: String = text.chars().take(*left).collect();
                        *left -= kept.chars().count();
                        text = kept;
                    }
                    escape(out, &text);
                }
            }
        }
    }

    fn letters(&self) -> usize {
        self.kids
            .iter()
            .map(|k| match k {
                Kid::Node(n) => n.letters(),
                Kid::Text(t) => t.chars().count(),
            })
            .sum()
    }

    /// The attributes SVG's own animations have set at `at`.
    fn changed(&self, at: f64) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for change in &self.changes {
            let Some(value) = change.value(at, self.get(&change.attr)) else { continue };
            let before = out.iter().position(|(k, _)| *k == change.attr);
            let value = match &change.transform {
                Some(kind) => {
                    let value = format!("{kind}({value})");
                    let there = before.map(|i| out[i].1.clone()).or_else(|| self.get("transform").map(str::to_string));
                    match there.filter(|_| change.added) {
                        Some(there) => format!("{there} {value}"),
                        None => value,
                    }
                }
                None => value,
            };
            match before {
                Some(i) => out[i].1 = value,
                None => out.push((change.attr.clone(), value)),
            }
        }
        out
    }
}

impl Change {
    fn value(&self, at: f64, base: Option<&str>) -> Option<String> {
        let t = at - self.begin;
        if t < 0.0 {
            return None;
        }
        let over = t >= self.lasts * self.repeats;
        if over && !self.stays {
            return None;
        }
        let turn = if over { 1.0 - (1.0 - self.repeats.fract()).fract() } else { (t / self.lasts).fract() };
        let values: Vec<&str> = self.values.iter().map(|v| if v.is_empty() { base.unwrap_or("0") } else { v }).collect();
        let last = values.len() - 1;
        if self.jumps {
            let i = self.times.iter().rposition(|k| turn >= *k).unwrap_or(0).min(last);
            return Some(values[i].to_string());
        }
        if last == 0 {
            return Some(values[0].to_string());
        }
        let i = self.times.iter().rposition(|k| turn >= *k).unwrap_or(0).min(last - 1);
        let (from, to) = (self.times[i], self.times[i + 1]);
        let mut k = if to > from { ((turn - from) / (to - from)).clamp(0.0, 1.0) } else { 1.0 };
        if let Some(s) = self.splines.get(i) {
            k = bezier(*s, k);
        }
        Some(between(values[i], values[i + 1], k))
    }
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

fn read_node(from: roxmltree::Node, count: &mut usize, deep: usize) -> Result<Node> {
    *count += 1;
    if *count > MOST_PARTS || deep > 100 {
        return fail(format!("The drawing has too many parts; {MOST_PARTS} is the most."));
    }
    let name = from.tag_name().name().to_string();
    let mut node = Node { name, ..Default::default() };
    let mut ours: [Option<&str>; 4] = [None; 4];
    for a in from.attributes() {
        match a.name() {
            "data-in" => ours[0] = Some(a.value()),
            "data-out" => ours[1] = Some(a.value()),
            "data-loop" => ours[2] = Some(a.value()),
            "data-each" => ours[3] = Some(a.value()),
            "style" => {
                for (k, v) in a.value().split(';').filter_map(|d| d.split_once(':')) {
                    let k = k.trim().to_string();
                    node.attrs.retain(|(there, _)| *there != k);
                    node.attrs.push((k, v.replace("!important", "").trim().to_string()));
                }
            }
            // A `style` before it has the last word.
            name if node.get(name).is_none() => {
                let space = a.namespace() == Some("http://www.w3.org/XML/1998/namespace");
                node.attrs.push((if space { format!("xml:{name}") } else { name.to_string() }, a.value().to_string()));
            }
            _ => {}
        }
    }
    let gap = match ours[3] {
        Some(v) => seconds(v).filter(|g| (0.0..=60.0).contains(g)).ok_or_else(|| MediaError::Message(format!("data-each=\"{v}\" should be seconds, such as 0.15.")))?,
        None => 0.0,
    };
    let mut acts = Vec::new();
    for (value, how) in [(ours[0], How::In), (ours[1], How::Out), (ours[2], How::Loop)] {
        if let Some(value) = value {
            acts.push(read_act(value, how)?);
        }
    }
    for kid in from.children() {
        if kid.is_text() {
            node.kids.push(Kid::Text(kid.text().unwrap_or("").to_string()));
        } else if kid.is_element() {
            match kid.tag_name().name() {
                "animate" | "set" | "animateTransform" => node.changes.push(read_change(kid)?),
                "animateMotion" | "animateColor" => return fail("<animateMotion> and <animateColor> aren't supported; use <animateTransform> or <animate>."),
                "script" | "foreignObject" => {}
                _ => node.kids.push(Kid::Node(read_node(kid, count, deep + 1)?)),
            }
        }
    }
    let inside_text = matches!(node.name.as_str(), "tspan" | "textPath" | "stop" | "linearGradient" | "radialGradient" | "clipPath" | "defs" | "filter" | "svg" | "style");
    if !acts.is_empty() && inside_text {
        return fail(format!("data-in, data-out and data-loop don't work on <{}>. Put them on a shape, a <text> or a <g>.", node.name));
    }
    if ours[3].is_some() {
        // Its parts come in one after another.
        let mut i = 0.0;
        for kid in &mut node.kids {
            if let Kid::Node(n) = kid
                && !matches!(n.name.as_str(), "defs" | "title" | "desc" | "style" | "clipPath" | "mask" | "linearGradient" | "radialGradient" | "tspan")
            {
                for act in &acts {
                    n.acts.push(Act { begin: act.begin + i * gap, ..*act });
                }
                i += 1.0;
            }
        }
    } else {
        node.acts = acts;
    }
    Ok(node)
}

fn read_act(text: &str, how: How) -> Result<Act> {
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or("");
    let (list, usual): (&[(&str, Kind)], f64) = match how {
        How::In => (&WAYS, 0.5),
        How::Out => (&WAYS, 0.3),
        How::Loop => (&LOOPS, 2.0),
    };
    let names = || list.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let Some(kind) = list.iter().find(|(n, _)| *n == name).map(|(_, k)| *k) else {
        return fail(format!("\"{text}\" isn't a way to move. Choose from: {}.", names()));
    };
    let mut numbers = Vec::new();
    for word in words {
        numbers.push(seconds(word).filter(|s| (0.0..=600.0).contains(s)).ok_or_else(|| MediaError::Message(format!("In \"{text}\", \"{word}\" should be a number of seconds.")))?);
    }
    let (begin, lasts) = match (how, numbers.as_slice()) {
        (How::In, []) => (0.0, None),
        (How::In, [begin]) => (*begin, None),
        (How::In, [begin, lasts]) => (*begin, Some(*lasts)),
        (How::Out | How::Loop, []) => (0.0, None),
        (How::Out | How::Loop, [lasts]) => (0.0, Some(*lasts)),
        (How::In, _) => return fail(format!("\"{text}\" has too many numbers: it is a way, when it starts and how long it takes.")),
        _ => return fail(format!("\"{text}\" has too many numbers: it is a way and how long it takes.")),
    };
    let usual = if matches!(kind, Kind::Draw | Kind::Count | Kind::Type) && how == How::In { 1.0 } else { usual };
    Ok(Act { kind, how, begin, lasts: lasts.unwrap_or(usual).max(0.01) })
}

fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, k) = match (text.strip_suffix("ms"), text.strip_suffix('s')) {
        (Some(n), _) => (n, 0.001),
        (_, Some(n)) => (n, 1.0),
        _ => (text, 1.0),
    };
    number.trim().parse::<f64>().ok().map(|n| n * k).filter(|n| n.is_finite())
}

fn read_change(from: roxmltree::Node) -> Result<Change> {
    let tag = from.tag_name().name();
    let get = |k: &str| from.attribute(k).map(str::trim);
    let attr = if tag == "animateTransform" { "transform" } else { get("attributeName").unwrap_or("") }.to_string();
    if attr.is_empty() {
        return fail(format!("<{tag}> needs an attributeName."));
    }
    let time = |key: &str| -> Result<Option<f64>> {
        match get(key) {
            None | Some("indefinite") => Ok(None),
            Some(v) => seconds(v).map(Some).ok_or_else(|| MediaError::Message(format!("{key}=\"{v}\" on <{tag}> should be plain seconds, such as 0.5s."))),
        }
    };
    let values: Vec<String> = match (get("values"), get("from"), get("to")) {
        _ if tag == "set" => vec![get("to").unwrap_or("").to_string()],
        (Some(v), _, _) => v.split(';').map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect(),
        // Without `from` it starts from what the attribute is.
        (None, from, Some(to)) => vec![from.unwrap_or("").to_string(), to.to_string()],
        _ => return fail(format!("<{tag}> needs `values`, or `from` and `to`.")),
    };
    if values.is_empty() {
        return fail(format!("<{tag}> has no values."));
    }
    let list = |key: &str| get(key).map(|v| v.split(';').filter(|p| !p.trim().is_empty()).map(str::to_string).collect::<Vec<_>>());
    let jumps = tag == "set" || get("calcMode") == Some("discrete");
    let even = |i: usize| i as f64 / if jumps { values.len() } else { (values.len() - 1).max(1) } as f64;
    let times = match list("keyTimes") {
        None => (0..values.len()).map(even).collect(),
        Some(times) => {
            let times: Vec<f64> = times.iter().filter_map(|t| t.trim().parse::<f64>().ok()).collect();
            if times.len() != values.len() || times.windows(2).any(|w| w[0] > w[1]) {
                return fail(format!("keyTimes on <{tag}> needs one rising number from 0 to 1 for each value."));
            }
            times
        }
    };
    let splines = list("keySplines")
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let n: Vec<f64> = s.split([' ', ',']).filter_map(|n| n.parse().ok()).collect();
            <[f64; 4]>::try_from(n).ok()
        })
        .collect();
    let repeats = match get("repeatCount") {
        Some("indefinite") => f64::INFINITY,
        Some(n) => n.parse::<f64>().ok().filter(|n| *n > 0.0 && n.is_finite()).unwrap_or(1.0),
        None => 1.0,
    };
    Ok(Change {
        transform: (tag == "animateTransform").then(|| get("type").unwrap_or("translate").to_string()),
        added: get("additive") == Some("sum"),
        begin: time("begin")?.unwrap_or(0.0).max(0.0),
        lasts: time("dur")?.unwrap_or(if tag == "set" { 1e6 } else { 1.0 }).max(0.001),
        stays: get("fill") == Some("freeze"),
        repeats,
        attr,
        values,
        times,
        splines,
        jumps,
    })
}

/// `k` of the way from one value to another: numbers one by one, and colours.
fn between(a: &str, b: &str, k: f64) -> String {
    if let (Some(a), Some(b)) = (genshorts_core::Rgba::parse(a).filter(|_| a.starts_with('#')), genshorts_core::Rgba::parse(b).filter(|_| b.starts_with('#'))) {
        let mix = |a: f32, b: f32| ((f64::from(a) + (f64::from(b) - f64::from(a)) * k) * 255.0).round().clamp(0.0, 255.0) as u8;
        return format!("#{:02x}{:02x}{:02x}", mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b));
    }
    let (pa, pb) = (pieces(a), pieces(b));
    let same = pa.len() == pb.len()
        && pa.iter().zip(&pb).all(|(a, b)| match (a, b) {
            (Piece::Number(_), Piece::Number(_)) => true,
            (Piece::Other(a), Piece::Other(b)) => a.trim() == b.trim() || a.trim_matches([',', ' ']) == b.trim_matches([',', ' ']),
            _ => false,
        });
    if !same {
        return if k < 0.5 { a } else { b }.to_string();
    }
    let mut out = String::new();
    for (i, (a, b)) in pa.iter().zip(&pb).enumerate() {
        match (a, b) {
            (Piece::Number(a), Piece::Number(b)) => {
                let _ = write!(out, "{:.4}", a + (b - a) * k);
            }
            // "10-5" is two numbers, which may stop being told apart by the sign.
            (Piece::Other(""), _) if i > 0 && i + 1 < pa.len() => out.push(' '),
            (Piece::Other(a), _) => out.push_str(a),
            _ => {}
        }
    }
    out
}

enum Piece<'a> {
    Number(f64),
    Other(&'a str),
}

/// Splits text into its numbers and what is between them, starting with the latter.
fn pieces(text: &str) -> Vec<Piece<'_>> {
    let bytes = text.as_bytes();
    let (mut out, mut from, mut i) = (Vec::new(), 0, 0);
    while i < bytes.len() {
        let start = i;
        if matches!(bytes[i], b'-' | b'+') {
            i += 1;
        }
        let (mut digits, mut dot) = (false, false);
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.' && !dot) {
            digits |= bytes[i].is_ascii_digit();
            dot |= bytes[i] == b'.';
            i += 1;
        }
        match text[start..i].parse::<f64>() {
            Ok(n) if digits => {
                out.push(Piece::Other(&text[from..start]));
                out.push(Piece::Number(n));
                from = i;
            }
            _ => i = start + text[start..].chars().next().map_or(1, char::len_utf8),
        }
    }
    out.push(Piece::Other(&text[from..]));
    out
}

/// The first number in `text` on its way up from nothing, written the way it is at the end.
pub(crate) fn counting(text: &str, k: f64) -> String {
    let number = |c: char| c.is_ascii_digit();
    let Some(start) = text.find(number) else { return text.to_string() };
    let rest = &text[start..];
    let mut end = rest.find(|c: char| !(number(c) || c == ',' || c == '.')).unwrap_or(rest.len());
    while rest[..end].ends_with([',', '.']) {
        end -= 1;
    }
    let shown = &rest[..end];
    let Ok(goal) = shown.replace(',', "").parse::<f64>() else { return text.to_string() };
    let decimals = shown.rsplit_once('.').map_or(0, |(_, d)| d.len());
    let plain = format!("{:.*}", decimals, goal * k);
    let (whole, part) = plain.split_once('.').map_or((plain.as_str(), None), |(w, p)| (w, Some(p)));
    let mut now = String::new();
    if shown.contains(',') {
        // 12,00,000 as well as 1,200,000: the last three, then groups as long as its others.
        let whole_shown = shown.split('.').next().unwrap_or(shown);
        let groups: Vec<&str> = whole_shown.split(',').collect();
        let other = if groups.len() > 2 { groups[groups.len() - 2].len().max(1) } else { 3 };
        let mut left = whole.len();
        for c in whole.chars() {
            now.push(c);
            left -= 1;
            if left >= 3 && (left - 3).is_multiple_of(other) && left > 0 {
                now.push(',');
            }
        }
    } else {
        now.push_str(whole);
    }
    if let Some(part) = part {
        now.push('.');
        now.push_str(part);
    }
    format!("{}{now}{}", &text[..start], &rest[end..])
}

/// CSS's cubic-bezier: how far along at time `x`.
fn bezier([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
    let curve = |a: f64, b: f64, t: f64| 3.0 * (1.0 - t).powi(2) * t * a + 3.0 * (1.0 - t) * t * t * b + t.powi(3);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if curve(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    curve(y1, y2, (lo + hi) / 2.0)
}

fn length(path: &resvg::tiny_skia::Path) -> f64 {
    use resvg::tiny_skia::{PathSegment as S, Point};
    let far = |a: Point, b: Point| f64::from((a.x - b.x).hypot(a.y - b.y));
    let (mut total, mut now, mut first) = (0.0, Point::default(), Point::default());
    let mut along = |now: &mut Point, to: Point, at: &dyn Fn(f32) -> Point| {
        let mut last = *now;
        for i in 1..=16 {
            let p = at(i as f32 / 16.0);
            total += far(last, p);
            last = p;
        }
        *now = to;
    };
    for s in path.segments() {
        let from = now;
        let mix = |k: &[(f32, Point)]| Point::from_xy(k.iter().map(|(k, p)| k * p.x).sum(), k.iter().map(|(k, p)| k * p.y).sum());
        match s {
            S::MoveTo(p) => (now, first) = (p, p),
            S::LineTo(p) => along(&mut now, p, &|t| mix(&[(1.0 - t, from), (t, p)])),
            S::QuadTo(a, p) => along(&mut now, p, &|t| mix(&[((1.0 - t) * (1.0 - t), from), (2.0 * (1.0 - t) * t, a), (t * t, p)])),
            S::CubicTo(a, b, p) => along(&mut now, p, &|t| {
                let u = 1.0 - t;
                mix(&[(u * u * u, from), (3.0 * u * u * t, a), (3.0 * u * t * t, b), (t * t * t, p)])
            }),
            S::Close => {
                let p = first;
                along(&mut now, p, &|t| mix(&[(1.0 - t, from), (t, p)]));
            }
        }
    }
    total
}

/// The names to choose from, for whoever writes drawings.
pub fn ways() -> HashMap<&'static str, Vec<&'static str>> {
    HashMap::from([("in", WAYS.iter().map(|w| w.0).collect()), ("loop", LOOPS.iter().map(|w| w.0).collect())])
}

/// The line's own dashes as far as it is drawn, and then nothing for `rest`.
fn dashes(own: &str, long: f64, rest: f64) -> String {
    let own: Vec<f64> = own.split([',', ' ']).filter(|v| !v.is_empty()).map_while(|v| v.trim_end_matches("px").parse().ok()).collect();
    let round: f64 = own.iter().sum();
    // Without any, or with too many to tell apart, it is one line.
    if own.iter().any(|v| !v.is_finite() || *v < 0.0) || round <= 0.0 || long / round > 1000.0 {
        return format!("{long:.3} {rest:.3}");
    }
    let (mut out, mut left) = (String::new(), long);
    for (i, v) in own.iter().cycle().enumerate() {
        if i % 2 == 0 && *v >= left {
            let _ = write!(out, "{left:.3} {rest:.3}");
            break;
        }
        left -= v;
        if left <= 0.0 {
            let _ = write!(out, "{rest:.3}");
            break;
        }
        let _ = write!(out, "{v:.3} ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(inside: &str) -> Drawing {
        Drawing::read(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">{inside}</svg>"#), &[]).unwrap()
    }

    fn at(d: &Drawing, at: f64) -> ThumbImage {
        d.draw(Moment { at, left: None }, 200).unwrap()
    }

    fn solid(img: &ThumbImage) -> usize {
        img.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count()
    }

    fn there(img: &ThumbImage, x: u32, y: u32) -> bool {
        img.rgba[((y * img.width + x) * 4 + 3) as usize] > 128
    }

    #[test]
    fn a_bar_grows_from_its_foot_and_a_line_from_its_start() {
        let bar = read(r##"<rect x="50" y="20" width="40" height="60" fill="#f00" data-in="grow-y 0.5 1"/>"##);
        assert_eq!(bar.settled, 1.5);
        assert_eq!(solid(&at(&bar, 0.4)), 0);
        let part = at(&bar, 0.7);
        assert!(there(&part, 70, 78) && !there(&part, 70, 22));
        assert_eq!(solid(&at(&bar, 1.5)), 40 * 60);

        let line = read(r##"<path d="M10 50 H190" stroke="#fff" stroke-width="10" fill="none" data-in="draw 0 1"/>"##);
        let half = at(&line, 0.5);
        assert!(there(&half, 20, 50) && there(&half, 90, 50) && !there(&half, 115, 50));
        assert!(there(&at(&line, 1.0), 185, 50));
    }

    #[test]
    fn parts_come_one_after_another_and_leave_at_the_end() {
        let list = read(r##"<g data-in="fade 0 0.2" data-each="0.5" data-out="fade 0.2"><rect width="50" height="50"/><rect x="100" width="50" height="50"/></g>"##);
        let early = at(&list, 0.3);
        assert!(there(&early, 20, 20) && !there(&early, 120, 20));
        assert!(there(&at(&list, 0.8), 120, 20));
        assert_eq!(solid(&list.draw(Moment { at: 5.0, left: Some(0.0) }, 200).unwrap()), 0);
    }

    #[test]
    fn numbers_count_up_the_way_they_are_written() {
        assert_eq!(counting("$1,200,000 made", 1.0), "$1,200,000 made");
        assert_eq!(counting("₹12,00,000", 1.0), "₹12,00,000");
        assert_eq!(counting("₹12,00,000", 0.5), "₹6,00,000");
        assert_eq!(counting("4.5x", 0.5), "2.2x");
        assert_eq!(counting("98%.", 0.0), "0%.");
        assert_eq!(counting("none", 0.5), "none");
    }

    #[test]
    fn svgs_own_animations_work() {
        let d = read(r##"<rect width="20" height="100" fill="#ff0000"><animate attributeName="x" from="0" to="100" begin="1s" dur="2s" fill="freeze"/><animate attributeName="fill" values="#ff0000;#0000ff" dur="4s"/></rect>"##);
        assert!(there(&at(&d, 0.5), 10, 50));
        assert!(there(&at(&d, 2.0), 60, 50) && !there(&at(&d, 2.0), 10, 50));
        assert!(there(&at(&d, 9.0), 110, 50));
        assert_eq!(between("M0 0 L10 10", "M10 0 L20 30", 0.5), "M5.0000 0.0000 L15.0000 20.0000");
        assert_eq!(between("#000000", "#ffffff", 0.5), "#808080");
        let turning = read(r##"<rect x="90" y="0" width="20" height="100"><animateTransform attributeName="transform" type="rotate" from="0 100 50" to="90 100 50" dur="1s" fill="freeze"/></rect>"##);
        assert!(there(&at(&turning, 1.0), 60, 50) && !there(&at(&turning, 1.0), 100, 5));
    }

    #[test]
    fn mistakes_are_explained_and_odd_text_is_harmless() {
        let bad = |inside: &str| Drawing::read(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{inside}</svg>"#), &[]).unwrap_err().to_string();
        assert!(bad(r#"<rect data-in="explode"/>"#).contains("pop"));
        assert!(bad(r#"<rect data-in="pop now"/>"#).contains("seconds"));
        assert!(bad(r#"<text><tspan data-in="pop">a</tspan></text>"#).contains("tspan"));
        assert!(bad(r#"<rect><animate attributeName="x" to="3" begin="a.end"/></rect>"#).contains("0.5s"));
        let typed = read(r##"<text x="5" y="50" font-size="30" data-in="type 0 1">नमस्ते &amp; <tspan fill="red">&lt;b&gt;</tspan></text>"##);
        for i in 0..=10 {
            at(&typed, f64::from(i) / 10.0);
        }
        assert!(solid(&at(&typed, 1.0)) > solid(&at(&typed, 0.3)));
    }

    #[test]
    fn a_dashed_line_is_dashed_while_it_is_drawn() {
        assert_eq!(dashes("10 5", 32.0, 99.0), "10.000 5.000 10.000 5.000 2.000 99.000");
        assert_eq!(dashes("10,5", 12.0, 99.0), "10.000 99.000");
        assert_eq!(dashes("", 12.0, 99.0), "12.000 99.000");
        assert_eq!(dashes("0 0", 12.0, 99.0), "12.000 99.000");
        // An odd number of them goes round twice before it begins again.
        assert_eq!(dashes("4", 10.0, 9.0), "4.000 4.000 2.000 9.000");
        let d = read(r#"<path data-in="draw 0 1" d="M0 50H200" stroke="red" stroke-width="10" stroke-dasharray="20 20"/>"#);
        let img = at(&d, 0.5);
        let row: Vec<bool> = (0..img.width).map(|x| img.rgba[((img.height / 2 * img.width + x) * 4 + 3) as usize] > 128).collect();
        assert!(row.windows(2).filter(|w| w[0] != w[1]).count() >= 4);
    }
}
