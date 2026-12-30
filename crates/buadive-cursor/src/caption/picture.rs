//! Graphs, tables, processes, idea maps, sketches and sums inside an answer. The AI only sends what is in them,
//! as a few lines between `~~~bars` and `~~~`. Everything about how they look is decided here. What cannot be
//! drawn well comes back as plain words, so nothing that was said is lost.
use super::*;
use crate::typography::fit;

const SMALL: f32 = 13.;
/// Height of a row of small words.
const ROW: f32 = 18.;
const MOST_TALL: f32 = 470.;
/// Units a second that the pen draws, and the longest a whole picture may take.
const SPEED: f32 = 850.;
const MOST_TIME: f32 = 2.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind { Line, Bars, Share, Flow, Map, Sketch, Sum, Table }

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shade {
    Accent,
    Second,
    Sun,
    /// The colour of the words, this strong.
    Words(f32),
    /// On the accent.
    White,
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    /// Drawn from its first to its last point.
    Path { points: Vec<(f32, f32)>, wide: f32, filled: bool },
    /// Grows from the left.
    Bar { x: f32, y: f32, w: f32, h: f32, round: f32 },
    Text { text: String, x: f32, base: f32, size: f32, bold: bool },
}

#[derive(Debug, Clone, PartialEq)]
struct Op {
    shape: Shape,
    shade: Shade,
    start: f32,
    takes: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picture {
    ops: Vec<Op>,
    pub(super) width: f32,
    pub(super) tall: f32,
}

pub(super) enum Piece {
    Text(String),
    Art(Picture),
}

fn kind(fence: &str) -> Option<Kind> {
    fence.to_lowercase().split(|c: char| !c.is_alphanumeric()).find_map(|word| Some(match word {
        "line" | "lines" | "graph" => Kind::Line,
        "bar" | "bars" | "column" | "columns" => Kind::Bars,
        "share" | "shares" | "pie" => Kind::Share,
        "flow" | "process" | "flowchart" => Kind::Flow,
        "map" | "mindmap" | "tree" => Kind::Map,
        "sketch" => Kind::Sketch,
        "sum" | "math" | "maths" => Kind::Sum,
        "table" => Kind::Table,
        _ => return None,
    }))
}

fn opens(line: &str) -> Option<Kind> {
    let line = line.trim();
    line.strip_prefix("~~~").or_else(|| line.strip_prefix("```")).and_then(kind)
}

fn closes(line: &str) -> bool {
    matches!(line.trim(), "~~~" | "```")
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    line.strip_suffix('|').unwrap_or(line).split('|').map(|c| c.trim().to_owned()).collect()
}

/// A row of a table that is more than a name and its value.
fn wide_row(line: &str) -> bool {
    line.trim().starts_with('|') && cells(line).len() >= 3
}

/// Whether there is something in it to draw.
pub(super) fn any(text: &str) -> bool {
    text.lines().any(|l| opens(l).is_some() || wide_row(l))
}

/// An arriving answer without a picture that is not complete yet.
pub(super) fn settled(text: &str) -> &str {
    let (mut open, mut at) = (None, 0);
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if fenced {
            if closes(line) && line.ends_with('\n') { (fenced, open) = (false, None); }
        } else if opens(line).is_some() || line.trim_start().starts_with("~~~") {
            (fenced, open) = (true, Some(at));
        } else if line.trim_start().starts_with('|') {
            open = open.or(Some(at));
        } else {
            open = None;
        }
        at += line.len();
    }
    open.map_or(text, |at| &text[..at])
}

/// The words outside the pictures, and how many pictures there are.
pub(super) fn outside(text: &str) -> (String, usize) {
    let mut words = String::new();
    let mut count = 0;
    for piece in pieces(text, usize::MAX) {
        match piece {
            Piece::Text(text) => words.push_str(&text),
            Piece::Art(_) => count += 1,
        }
    }
    (words, count)
}

/// The lines of an answer, with each picture as one block that cannot be parted.
pub(super) fn blocks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let (mut fenced, mut tabled) = (false, false);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let table = !fenced && (wide_row(line) || tabled && line.starts_with('|'));
        let joins = fenced || table && tabled;
        fenced = if fenced { !closes(line) } else { opens(line).is_some() };
        tabled = table;
        match out.last_mut().filter(|_| joins) {
            Some(last) => { last.push('\n'); last.push_str(line); }
            None => out.push(line.to_owned()),
        }
    }
    out
}

/// How many usual lines a picture takes the place of.
pub(super) fn lines_of(art: &Picture) -> usize {
    (art.tall / (LINE + GAPS.0)).ceil() as usize + 1
}

/// Splits an answer into words and pictures. A picture of more than `limit` lines stays words.
pub(super) fn pieces(text: &str, limit: usize) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let add = |out: &mut Vec<Piece>, lines: &[&str]| {
        if lines.iter().all(|l| l.trim().is_empty()) { return }
        let text = lines.join("\n") + "\n";
        if let Some(Piece::Text(last)) = out.last_mut() { last.push_str(&text) } else { out.push(Piece::Text(text)) }
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut at = 0;
    while at < lines.len() {
        let (found, inner, next) = if let Some(kind) = opens(lines[at]) {
            let end = (at + 1..lines.len()).find(|i| closes(lines[*i])).unwrap_or(lines.len());
            (Some(kind), &lines[at + 1..end], (end + 1).min(lines.len()))
        } else if wide_row(lines[at]) {
            let end = (at..lines.len()).find(|i| !lines[*i].trim().starts_with('|')).unwrap_or(lines.len());
            (Some(Kind::Table), &lines[at..end], end)
        } else {
            (None, &lines[at..=at], at + 1)
        };
        let rows: Vec<&str> = inner.iter().copied().filter(|l| !l.trim().is_empty()).collect();
        match found.and_then(|kind| draw_up(kind, &rows)).filter(|art| lines_of(art) <= limit) {
            Some(art) => out.push(Piece::Art(art)),
            None => add(&mut out, inner),
        }
        at = next;
    }
    out
}

/// The number in "TZS 300,000", "12.5k" or "-3 %".
fn number(text: &str) -> Option<f32> {
    let token = text.split_whitespace().find(|w| w.chars().any(|c| c.is_ascii_digit()))?;
    let start = token.find(|c: char| c.is_ascii_digit())?;
    let end = token[start..].find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.')).map_or(token.len(), |n| start + n);
    let mut digits = token[start..end].trim_end_matches(['.', ',']).to_owned();
    // "300,000" is thousands, "3,5" is not.
    let thousands = |sign: char| {
        let parts: Vec<&str> = digits.split(sign).collect();
        parts.len() > 1 && parts[0].len() <= 3 && parts[0] != "0" && parts[1..].iter().all(|p| p.len() == 3)
    };
    if digits.contains(',') && digits.contains('.') || thousands(',') {
        digits = digits.replace(',', "");
    } else if digits.matches('.').count() > 1 {
        digits = digits.replace('.', "");
    } else {
        digits = digits.replace(',', ".");
    }
    let after = format!("{} {}", &token[end..], text.split(token).nth(1).unwrap_or("")).to_lowercase();
    let more = match after.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphabetic()) {
        "k" | "thousand" | "elfu" => 1e3,
        "m" | "mn" | "million" | "milioni" => 1e6,
        "b" | "bn" | "billion" | "bilioni" => 1e9,
        _ => 1.,
    };
    let sign = if token[..start].contains(['-', '−']) { -1. } else { 1. };
    digits.parse::<f32>().ok().map(|n| n * more * sign).filter(|n| n.is_finite())
}

fn plain(text: &str) -> String {
    let text = marked(text.trim()).1;
    text.replace("**", "").replace('`', "").trim().to_owned()
}

/// "Rent: 300k" as a name and what belongs to it.
fn named(line: &str) -> Option<(String, Vec<String>)> {
    let line = plain(line);
    let line = line.trim_matches('|').trim();
    let (name, rest) = line.split_once(": ").or_else(|| line.rsplit_once(':')).or_else(|| line.split_once('|'))
        .or_else(|| line.rsplit_once(' ').filter(|(_, v)| v.chars().any(|c| c.is_ascii_digit())))?;
    let values: Vec<String> = rest.split('|').map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).collect();
    (!name.trim().is_empty() && !values.is_empty()).then(|| (name.trim().to_owned(), values))
}

fn wide(text: &str, size: f32, bold: bool) -> f32 {
    measure_text(text, size, inter(bold))
}

fn wrap(text: &str, size: f32, bold: bool, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word = fit(word, size, inter(bold), width);
        if let Some(last) = lines.last_mut() {
            let longer = format!("{last} {word}");
            if wide(&longer, size, bold) <= width {
                *last = longer;
                continue;
            }
        }
        lines.push(word);
    }
    lines
}

/// Puts shapes one after another in time.
#[derive(Default)]
struct Pen {
    ops: Vec<Op>,
    now: f32,
}

impl Pen {
    fn put(&mut self, shape: Shape, shade: Shade, takes: f32, next: f32) {
        self.ops.push(Op { shape, shade, start: self.now, takes });
        self.now += next;
    }

    fn text(&mut self, text: &str, x: f32, base: f32, bold: bool, shade: Shade) {
        self.sized(text, x, base, SMALL, bold, shade);
    }

    fn sized(&mut self, text: &str, x: f32, base: f32, size: f32, bold: bool, shade: Shade) {
        self.put(Shape::Text { text: text.to_owned(), x, base, size, bold }, shade, 0.14, 0.05);
    }

    fn path(&mut self, points: Vec<(f32, f32)>, wide: f32, shade: Shade) {
        let takes = (length(&points) / SPEED).clamp(0.06, 1.1);
        self.put(Shape::Path { points, wide, filled: false }, shade, takes, takes);
    }

    /// There from the start, like the lines behind a graph.
    fn behind(&mut self, points: Vec<(f32, f32)>) {
        self.put(Shape::Path { points, wide: 1., filled: false }, Shade::Words(0.16), 0.01, 0.);
    }

    fn arrow(&mut self, points: Vec<(f32, f32)>, wide: f32, shade: Shade) {
        let [.., before, tip] = points.as_slice() else { return };
        let (before, tip) = (*before, *tip);
        self.path(points, wide, shade);
        let way = (tip.1 - before.1).atan2(tip.0 - before.0);
        let wing = |turn: f32| (tip.0 - 6. * (way + turn).cos(), tip.1 - 6. * (way + turn).sin());
        self.path(vec![wing(0.6), tip, wing(-0.6)], wide, shade);
    }

    fn boxed(&mut self, (x, y, w, h): (f32, f32, f32, f32), lines: &[String], strong: bool) {
        self.put(Shape::Bar { x, y, w, h, round: 9. }, if strong { Shade::Accent } else { Shade::Words(0.11) }, 0.16, 0.06);
        let top = y + (h - lines.len() as f32 * ROW) * 0.5;
        for (i, line) in lines.iter().enumerate() {
            let left = x + (w - wide(line, SMALL, strong)) * 0.5;
            self.text(line, left, top + i as f32 * ROW + 13.5, strong, if strong { Shade::White } else { Shade::Words(1.) });
        }
    }

    fn done(mut self, width: f32, tall: f32) -> Option<Picture> {
        let end = self.ops.iter().map(|o| o.start + o.takes).fold(0., f32::max);
        if end > MOST_TIME {
            for op in &mut self.ops {
                op.start *= MOST_TIME / end;
                op.takes *= MOST_TIME / end;
            }
        }
        (!self.ops.is_empty() && tall <= MOST_TALL && width <= WIDTH + 0.5).then_some(Picture { ops: self.ops, width, tall })
    }
}

fn length(points: &[(f32, f32)]) -> f32 {
    points.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum()
}

fn draw_up(kind: Kind, rows: &[&str]) -> Option<Picture> {
    match kind {
        Kind::Line => line(rows),
        Kind::Bars => bars(rows),
        Kind::Share => share(rows),
        Kind::Flow => flow(rows),
        Kind::Map => map(rows),
        Kind::Sketch => sketch(rows),
        Kind::Sum => sum(rows),
        Kind::Table => table(rows),
    }
}

fn line(rows: &[&str]) -> Option<Picture> {
    let mut all: Vec<(String, Vec<String>)> = rows.iter().map(|r| named(r)).collect::<Option<_>>()?;
    let head = all.first().filter(|(_, v)| v.iter().all(|v| number(v).is_none())).is_some().then(|| all.remove(0).1);
    let series = all.first()?.1.len();
    let values: Vec<Vec<f32>> = all.iter().map(|(_, v)| v.iter().map(|v| number(v)).collect::<Option<_>>()).collect::<Option<_>>()?;
    if all.len() < 2 || series > 2 || values.iter().any(|v| v.len() != series) { return None }
    let (low, high) = values.iter().flatten().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    // Most graphs start at nothing, so that they do not look steeper than they are.
    let low = if low >= 0. && low < high * 0.6 { 0. } else { low - (high - low).max(high.abs() * 0.01) * 0.15 };
    let span = (high - low).max(f32::MIN_POSITIVE);
    let head = head.filter(|h| h.len() == series);
    let (width, top, tall) = (WIDTH, if head.is_some() { 46. } else { 24. }, 104.);
    let shades = [Shade::Accent, Shade::Second];
    let mut pen = Pen::default();
    if let Some(names) = &head {
        let mut x = 0.;
        for (name, shade) in names.iter().zip(shades) {
            let name = fit(name, SMALL, inter(false), width / 2. - 30.);
            pen.path(vec![(x + 1., 9.), (x + 13., 9.)], 3., shade);
            pen.text(&name, x + 19., 13.5, false, Shade::Words(SOFT));
            x += wide(&name, SMALL, false) + 36.;
        }
    }
    for part in [0., 0.5, 1.] {
        pen.behind(vec![(0., top + tall * part), (width, top + tall * part)]);
    }
    // Years or days that are not equally far apart are not drawn as if they were.
    let when: Option<Vec<f32>> = all.iter().map(|a| number(&a.0)).collect();
    let when = when.filter(|w| w.windows(2).all(|p| p[1] > p[0]));
    let along = |i: usize| when.as_ref().map_or(i as f32 / (all.len() - 1) as f32, |w| (w[i] - w[0]) / (w[w.len() - 1] - w[0]));
    let at = |i: usize, v: f32| (4. + (width - 8.) * along(i), top + tall * (1. - (v - low) / span));
    let first = |i: usize| all[0].1[i].as_str();
    let last = |i: usize| all[all.len() - 1].1[i].as_str();
    let ends: Vec<(f32, f32)> = (0..series).map(|s| (at(0, values[0][s]).1, at(all.len() - 1, values[all.len() - 1][s]).1)).collect();
    for s in 0..series {
        let points: Vec<_> = values.iter().enumerate().map(|(i, v)| at(i, v[s])).collect();
        let tip = points[points.len() - 1];
        pen.path(points, 2.2, shades[s]);
        pen.put(Shape::Path { points: circle(tip, 4.), wide: 0., filled: true }, shades[s], 0.08, 0.04);
        // Two lines that end close together have their numbers on different sides.
        let below = series == 2 && ends[s].1 > ends[1 - s].1;
        let place = |y: f32| if below && y + 20. < top + tall { y + 19. } else { (y - 9.).max(top - 12.) };
        let value = last(s);
        pen.text(value, width - wide(value, SMALL, true), place(ends[s].1), true, Shade::Words(1.));
        let value = first(s);
        if series == 1 || (ends[0].0 - ends[1].0).abs() > 30. {
            pen.text(value, 0., place(ends[s].0), true, Shade::Words(1.));
        }
    }
    let under = top + tall + 18.;
    let (from, to) = (&all[0].0, &all[all.len() - 1].0);
    let half = width / 2. - 8.;
    pen.text(&fit(from, SMALL, inter(false), half), 0., under, false, Shade::Words(SOFT));
    let to = fit(to, SMALL, inter(false), half);
    pen.text(&to, width - wide(&to, SMALL, false), under, false, Shade::Words(SOFT));
    pen.done(width, top + tall + 24.)
}

fn circle((x, y): (f32, f32), r: f32) -> Vec<(f32, f32)> {
    (0..=36).map(|i| (i as f32 / 36. * std::f32::consts::TAU).sin_cos()).map(|(s, c)| (x + r * c, y + r * s)).collect()
}

/// Four bows on a flat ground, `r` to each side of the middle.
fn cloud((x, y): (f32, f32), r: f32) -> Vec<(f32, f32)> {
    let ground = y + r * 0.42;
    let mut out = vec![(x - r * 0.62, ground)];
    for (cx, cy, radius, from, to) in [(-0.62, 0.08, 0.34, 90., 262.), (-0.2, -0.16, 0.42, 200., 318.), (0.3, -0.08, 0.36, 238., 350.), (0.66, 0.14, 0.28, 272., 450.)] {
        out.extend((0..=14).map(|i| {
            let turn = (from + (to - from) * i as f32 / 14f32).to_radians();
            (x + (cx + radius * turn.cos()) * r, y + (cy + radius * turn.sin()) * r)
        }));
    }
    out.push((x - r * 0.62, ground));
    out
}

/// Names with one value each, none below zero.
fn sizes(rows: &[&str]) -> Option<Vec<(String, String, f32)>> {
    let all: Vec<_> = rows.iter().map(|r| {
        let (name, value) = named(r)?;
        let size = number(&value[0]).filter(|n| *n >= 0. && value.len() == 1)?;
        Some((name, value[0].clone(), size))
    }).collect::<Option<_>>()?;
    (all.len() >= 2 && all.iter().any(|a| a.2 > 0.)).then_some(all)
}

fn bars(rows: &[&str]) -> Option<Picture> {
    let all = sizes(rows)?;
    let most = all.iter().map(|a| a.2).fold(0., f32::max);
    let names = all.iter().map(|a| wide(&a.0, SMALL, false)).fold(0., f32::max);
    let values = all.iter().map(|a| wide(&a.1, SMALL, true)).fold(0., f32::max);
    // Long names stand above their bars.
    let above = names > 118.;
    let (left, step) = if above { (0., 42.) } else { (names + 12., 27.) };
    let room = WIDTH - left - values - 10.;
    if room < 60. { return None }
    let mut pen = Pen::default();
    for (i, (name, value, size)) in all.iter().enumerate() {
        let top = i as f32 * step;
        let y = if above { top + 19. } else { top + 4. };
        pen.text(&fit(name, SMALL, inter(false), WIDTH), 0., top + if above { 13. } else { 16. }, false, Shade::Words(if *size == most { 1. } else { SOFT }));
        let w = (room * size / most).max(3.);
        pen.put(Shape::Bar { x: left, y, w, h: 15., round: 4. }, if *size == most { Shade::Accent } else { Shade::Words(0.38) }, 0.32, 0.1);
        pen.text(value, left + w + 8., y + 12., true, Shade::Words(1.));
    }
    pen.done(WIDTH, all.len() as f32 * step + 2.)
}

fn share(rows: &[&str]) -> Option<Picture> {
    let all = sizes(rows)?;
    let total: f32 = all.iter().map(|a| a.2).sum();
    if all.len() > 5 { return bars(rows) }
    let shades = [Shade::Accent, Shade::Second, Shade::Words(0.62), Shade::Words(0.4), Shade::Words(0.22)];
    let mut pen = Pen::default();
    let mut x = 0.;
    let room = WIDTH - 2. * (all.len() - 1) as f32;
    for ((_, _, size), shade) in all.iter().zip(shades) {
        let w = room * size / total;
        if w > 0.5 { pen.put(Shape::Bar { x, y: 2., w, h: 22., round: 4. }, shade, 0.25, 0.14); }
        x += w + 2.;
    }
    for (i, ((name, value, size), shade)) in all.iter().zip(shades).enumerate() {
        let base = 48. + i as f32 * 23.;
        let part = format!("{:.0}%", size / total * 100.);
        let end = if value.contains('%') { value.clone() } else { format!("{value} · {part}") };
        let space = wide(&end, SMALL, true);
        pen.put(Shape::Path { points: circle((5., base - 4.5), 4.5), wide: 0., filled: true }, shade, 0.06, 0.02);
        pen.text(&fit(name, SMALL, inter(false), (WIDTH - space - 34.).max(40.)), 18., base, false, Shade::Words(0.85));
        pen.text(&end, WIDTH - space, base, true, Shade::Words(1.));
    }
    pen.done(WIDTH, 34. + all.len() as f32 * 23.)
}

fn flow(rows: &[&str]) -> Option<Picture> {
    let steps: Vec<String> = rows.iter().flat_map(|r| r.replace("->", "→").split('→').map(plain).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    if steps.len() < 2 || steps.len() > 10 { return None }
    const GAP: f32 = 26.;
    const BOX: f32 = 32.;
    let mut pen = Pen::default();
    let last = steps.len() - 1;
    let width = |s: &String, i: usize| wide(s, SMALL, i == last) + 26.;
    if steps.iter().enumerate().any(|(i, s)| width(s, i) > 150.) {
        // Longer steps stand below each other.
        let mut y = 0.;
        for (i, step) in steps.iter().enumerate() {
            let lines = wrap(step, SMALL, i == last, WIDTH - 28.);
            let h = lines.len() as f32 * ROW + 14.;
            if i > 0 {
                pen.arrow(vec![(WIDTH / 2., y + 2.), (WIDTH / 2., y + 15.)], 1.8, Shade::Words(SOFT));
                y += 19.;
            }
            pen.boxed((0., y, WIDTH, h), &lines, i == last);
            y += h;
        }
        return pen.done(WIDTH, y);
    }
    // Rows from left to right, all as wide as the card.
    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0.;
    for (i, step) in steps.iter().enumerate() {
        let w = width(step, i);
        if used > 0. && used + GAP + w > WIDTH {
            lines.push(Vec::new());
            used = 0.;
        }
        used += w + if used > 0. { GAP } else { 0. };
        lines.last_mut()?.push(i);
    }
    let mut from: Option<(f32, f32)> = None;
    for (row, items) in lines.iter().enumerate() {
        let y = row as f32 * (BOX + 30.);
        let words: f32 = items.iter().map(|i| width(&steps[*i], *i)).sum();
        let spare = ((WIDTH - words - GAP * (items.len() - 1) as f32) / items.len() as f32).min(40.);
        let mut x = 0.;
        for (n, i) in items.iter().enumerate() {
            let w = width(&steps[*i], *i) + spare;
            if let Some((fx, fy)) = from {
                let points = if n > 0 { vec![(fx + 4., y + BOX / 2.), (x - 4., y + BOX / 2.)] } else {
                    let (middle, into) = (y - 15., x + w / 2.);
                    vec![(fx - 20., fy + BOX / 2. + 3.), (fx - 20., middle), (into, middle), (into, y - 3.)]
                };
                pen.arrow(points, 1.8, Shade::Words(SOFT));
            }
            pen.boxed((x, y, w, BOX), std::slice::from_ref(&steps[*i]), *i == last);
            from = Some((x + w, y + BOX / 2.));
            x += w + GAP;
        }
    }
    pen.done(WIDTH, lines.len() as f32 * (BOX + 30.) - 30.)
}

fn map(rows: &[&str]) -> Option<Picture> {
    let first = plain(rows.first()?);
    let (root, mut parts) = match first.split_once(": ").filter(|_| rows.len() == 1) {
        Some((root, parts)) => (root.to_owned(), parts.split(", ").map(plain).collect::<Vec<_>>()),
        None => (first, rows[1..].iter().map(|r| plain(r)).collect()),
    };
    parts.retain(|p| !p.is_empty());
    if parts.len() < 2 || parts.len() > 12 { return None }
    const SIDE: f32 = 102.;
    let middle = wrap(&root, SMALL, true, 72.);
    let boxes: Vec<Vec<String>> = parts.iter().map(|p| wrap(p, SMALL, false, SIDE - 16.)).collect();
    let mut pen = Pen::default();
    if parts.len() <= 8 && middle.len() <= 3 && boxes.iter().all(|b| b.len() <= 2) {
        // Around the idea, half on each side.
        let half = parts.len().div_ceil(2);
        let step = 48.;
        let tall = half as f32 * step;
        let high = middle.len() as f32 * ROW + 16.;
        let core = (WIDTH / 2. - 44., (tall - high) / 2., 88., high);
        pen.boxed(core, &middle, true);
        for (i, lines) in boxes.iter().enumerate() {
            let (right, row, count) = (i % 2 == 1, i / 2, if i % 2 == 1 { parts.len() / 2 } else { half });
            let y = (tall - count as f32 * step) / 2. + row as f32 * step + step / 2.;
            let (from, to) = if right { (core.0 + core.2 + 1., WIDTH - SIDE - 1.) } else { (core.0 - 1., SIDE + 1.) };
            pen.path(bend((from, tall / 2.), (to, y)), 1.6, Shade::Words(0.5));
            let h = lines.len() as f32 * ROW + 12.;
            pen.boxed((if right { WIDTH - SIDE } else { 0. }, y - h / 2., SIDE, h), lines, false);
        }
        return pen.done(WIDTH, tall);
    }
    let head = wrap(&root, SMALL, true, WIDTH - 28.);
    let high = head.len() as f32 * ROW + 14.;
    let w = head.iter().map(|l| wide(l, SMALL, true)).fold(0., f32::max) + 28.;
    pen.boxed((0., 0., w, high), &head, true);
    let (mut y, mut from) = (high + 10., high + 1.);
    for part in &parts {
        let lines = wrap(part, SMALL, false, WIDTH - 40.);
        pen.path(vec![(14., from), (14., y + 9.), (30., y + 9.)], 1.6, Shade::Words(0.5));
        from = y + 9.;
        for line in lines {
            pen.text(&line, 38., y + 13.5, false, Shade::Words(1.));
            y += ROW;
        }
        y += 7.;
    }
    pen.done(WIDTH, y - 5.)
}

/// A soft line that leaves and arrives level.
fn bend(from: (f32, f32), to: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=20).map(|i| {
        let t = i as f32 / 20.;
        (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t * t * (3. - 2. * t))
    }).collect()
}

/// `circle 20,15 8 yellow`, `line 10,50 40,30`, `curve ...`, `arrow ...`, `text 30,20 It cools`. 100 is the
/// whole width, and one step down is as long as one step to the side.
fn sketch(rows: &[&str]) -> Option<Picture> {
    let scale = WIDTH / 100.;
    let mut pen = Pen::default();
    let mut low = 0f32;
    let mut drawn = 0;
    // Where words are already, so that no two lie on each other.
    let mut taken: Vec<(f32, f32, f32)> = Vec::new();
    for row in rows {
        let row = plain(row).replace(", ", ",");
        let mut words = row.split_whitespace().peekable();
        let what = words.next()?.trim_end_matches(':').to_lowercase();
        let mut points = Vec::new();
        while let Some((x, y)) = words.peek().and_then(|w| w.trim_matches(['(', ')', '[', ']']).split_once(',')).and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
            points.push((x.clamp(0., 100.) * scale, y.clamp(0., 120.) * scale));
            words.next();
        }
        let rest: Vec<&str> = words.collect();
        let shade = rest.iter().find_map(|w| Some(match w.to_lowercase().as_str() {
            "pink" | "red" | "main" => Shade::Accent,
            "blue" => Shade::Second,
            "yellow" | "orange" | "gold" => Shade::Sun,
            "grey" | "gray" => Shade::Words(0.5),
            _ => return None,
        }));
        let color = shade.unwrap_or(Shade::Words(1.));
        let first = *points.first()?;
        let mut reach = points.iter().map(|p| p.1).fold(0., f32::max);
        match what.as_str() {
            "circle" => {
                let r = rest.iter().find_map(|w| w.parse::<f32>().ok())?.clamp(1., 50.) * scale;
                reach += r;
                if rest.contains(&"fill") {
                    pen.put(Shape::Path { points: circle(first, r), wide: 0., filled: true }, color, 0.2, 0.16);
                } else {
                    pen.path(circle(first, r), 2.4, color);
                }
            }
            "cloud" => {
                let r = rest.iter().find_map(|w| w.parse::<f32>().ok()).unwrap_or(12.).clamp(4., 40.) * scale;
                reach += r * 0.5;
                pen.path(cloud(first, r), 2.4, color);
            }
            "box" if points.len() == 2 => {
                let to = points[1];
                pen.path(vec![first, (to.0, first.1), to, (first.0, to.1), first], 2.4, color);
            }
            "line" | "curve" | "arrow" if points.len() >= 2 => {
                let points = if what == "line" || points.len() == 2 { points } else {
                    let fine: Vec<_> = points.iter().map(|p| ((p.0 * 8.) as i32, (p.1 * 8.) as i32)).collect();
                    crate::input::catmull_rom_resample(&fine, 24.).into_iter().map(|p| (p.0 as f32 / 8., p.1 as f32 / 8.)).collect()
                };
                if what == "arrow" { pen.arrow(points, 2.2, color) } else { pen.path(points, 2.4, color) }
            }
            "text" | "label" if !rest.is_empty() => {
                let text = fit(&rest.join(" "), SMALL, inter(true), WIDTH);
                let x = first.0.min(WIDTH - wide(&text, SMALL, true)).max(0.);
                let right = x + wide(&text, SMALL, true);
                let mut base = first.1.max(12.);
                while taken.iter().any(|t| x < t.1 + 4. && right + 4. > t.0 && (base - t.2).abs() < ROW - 2.) { base += 3.; }
                taken.push((x, right, base));
                pen.text(&text, x, base, true, Shade::Words(1.));
                reach = base + 4.;
            }
            _ => return None,
        }
        drawn += usize::from(what != "text" && what != "label");
        low = low.max(reach);
    }
    if drawn == 0 { return None }
    pen.done(WIDTH, low + 6.)
}

fn sum(rows: &[&str]) -> Option<Picture> {
    let (last, steps) = rows.split_last()?;
    let last = plain(last);
    let (label, result) = match last.rsplit_once('=').or_else(|| last.rsplit_once(": ")) {
        Some((label, result)) => (label.trim().to_owned(), result.trim().to_owned()),
        None => (String::new(), last.clone()),
    };
    let size = [32., 26., 21.].into_iter().find(|s| wide(&result, *s, true) <= WIDTH)?;
    if steps.is_empty() || result.is_empty() { return None }
    let mut pen = Pen::default();
    let (mut y, mut widest) = (0., wide(&result, size, true));
    let mut say = |pen: &mut Pen, y: &mut f32, text: &str, shade: Shade| for line in wrap(text, 15., false, WIDTH) {
        pen.sized(&line, 0., *y + 16., 15., false, shade);
        widest = widest.max(wide(&line, 15., false));
        *y += 23.;
    };
    for step in steps { say(&mut pen, &mut y, &plain(step), Shade::Words(1.)); }
    let rule = y + 5.;
    y += 10.;
    if !label.is_empty() { say(&mut pen, &mut y, &label, Shade::Words(SOFT)); }
    pen.path(vec![(0., rule), (widest, rule)], 1.4, Shade::Words(0.35));
    pen.sized(&result, 0., y + size, size, true, Shade::Words(1.));
    pen.done(widest, y + size * 1.3)
}

fn table(rows: &[&str]) -> Option<Picture> {
    let rows: Vec<Vec<String>> = rows.iter().filter(|r| !only_signs(r.trim())).map(|r| cells(r)).collect();
    let count = rows.iter().map(Vec::len).max()?;
    if rows.len() < 2 || !(2..=5).contains(&count) { return None }
    let bold = |r: usize, c: &str| r > 0 && c.contains("**");
    let numeric: Vec<bool> = (0..count).map(|c| c > 0 && rows[1..].iter().filter_map(|r| r.get(c)).all(|v| v.is_empty() || v == "-" || number(v).is_some() && v.split_whitespace().count() <= 2)).collect();
    [SMALL, 12., 11.].into_iter().find_map(|size| {
        let gap = 14.;
        let room = WIDTH - gap * (count - 1) as f32;
        let measure = |c: usize, words: bool| rows.iter().enumerate().filter_map(|(r, row)| row.get(c).map(|v| (bold(r, v), plain(v))))
            .map(|(b, v)| if words { v.split_whitespace().map(|w| wide(w, size, b)).fold(0., f32::max) } else { wide(&v, size, b) }).fold(0f32, f32::max) + 0.5;
        let least: Vec<f32> = (0..count).map(|c| measure(c, true)).collect();
        let full: Vec<f32> = (0..count).map(|c| measure(c, false)).collect();
        let (small, large) = (least.iter().sum::<f32>(), full.iter().sum::<f32>());
        if small > room { return None }
        // Everything on one line if it fits, else the longest columns give way.
        let part = if large <= room { 1. } else { (room - small) / (large - small).max(1.) };
        let spare = if large <= room { (room - large) / count as f32 } else { 0. };
        let columns: Vec<f32> = least.iter().zip(&full).map(|(l, f)| l + (f - l) * part + spare).collect();
        let mut pen = Pen::default();
        let mut y = 0.;
        for (r, row) in rows.iter().enumerate() {
            let texts: Vec<(bool, Vec<String>)> = row.iter().zip(&columns).map(|(v, w)| (bold(r, v), wrap(&plain(v), size, bold(r, v), w + 0.5))).collect();
            let high = texts.iter().map(|t| t.1.len()).max().unwrap_or(1).max(1) as f32 * ROW;
            if r > 0 { pen.behind(vec![(0., y), (WIDTH, y)]); }
            let mut x = 0.;
            for (c, (strong, lines)) in texts.iter().enumerate() {
                for (i, line) in lines.iter().enumerate() {
                    let left = if numeric[c] { x + columns[c] - wide(line, size, *strong) } else { x };
                    let shade = Shade::Words(if r == 0 { SOFT } else if *strong { 1. } else { 0.86 });
                    pen.sized(line, left, y + 6. + i as f32 * ROW + 13., size, *strong, shade);
                }
                x += columns[c] + gap;
            }
            y += high + 11.;
        }
        pen.done(WIDTH, y)
    })
}

impl Picture {
    /// Seconds until it is drawn.
    pub(super) fn time(&self) -> f32 {
        self.ops.iter().map(|o| o.start + o.takes).fold(0., f32::max)
    }

    /// Draws what is there after `at` seconds, with its corner at `x`, `y` in pixels. Returns where the pen is, in units.
    pub(super) fn draw(&self, to: &mut Pixmap, (x, y): (f32, f32), scale: f32, at: f32, words: (u8, u8, u8)) -> Option<(f32, f32)> {
        let mut pen = None;
        let whole = Transform::identity();
        for op in &self.ops {
            let part = ((at - op.start) / op.takes).clamp(0., 1.);
            if part <= 0. { continue }
            let (color, strong) = match op.shade {
                Shade::Accent => (crate::style::accent().main, 1.),
                Shade::Second => (if words.0 > 128 { (47, 134, 230) } else { (36, 116, 208) }, 1.),
                Shade::Sun => (if words.0 > 128 { (240, 180, 60) } else { (205, 135, 10) }, 1.),
                Shade::Words(strong) => (words, strong),
                Shade::White => ((255, 255, 255), 1.),
            };
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(Color::from_rgba8(color.0, color.1, color.2, (strong * 255.) as u8));
            let place = |p: (f32, f32)| (x + p.0 * scale, y + p.1 * scale);
            let tip = match &op.shape {
                Shape::Path { points, wide, filled } => {
                    let shown = if *filled { points.clone() } else { until(points, length(points) * part) };
                    let mut path = PathBuilder::new();
                    for (i, p) in shown.iter().map(|p| place(*p)).enumerate() {
                        if i == 0 { path.move_to(p.0, p.1) } else { path.line_to(p.0, p.1) }
                    }
                    if *filled { path.close(); }
                    if let Some(path) = path.finish() {
                        if *filled {
                            to.fill_path(&path, &paint, FillRule::Winding, whole, None);
                        } else {
                            let stroke = Stroke { width: wide * scale, line_cap: LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Stroke::default() };
                            to.stroke_path(&path, &paint, &stroke, whole, None);
                        }
                    }
                    shown.last().copied()
                }
                Shape::Bar { x: left, y: top, w, h, round } => {
                    let (l, t) = place((*left, *top));
                    let w = (w * ease(part)).max(1.);
                    if let Some(path) = crate::annotate::rounded_rect(l, t, w * scale, h * scale, round.min(w / 2.) * scale) {
                        to.fill_path(&path, &paint, FillRule::Winding, whole, None);
                    }
                    Some((left + w, top + h / 2.))
                }
                Shape::Text { text, x: left, base, size, bold } => {
                    if let Some(font) = inter(*bold) {
                        let (l, b) = place((*left, *base));
                        draw_text_at(to, font, text, size * scale, l, b as i32, color, strong * part);
                    }
                    Some((left + wide(text, *size, *bold) * part, base - 4.))
                }
            };
            if part < 1. { pen = tip.or(pen); }
        }
        pen
    }
}

/// The start of a line, this long.
fn until(points: &[(f32, f32)], mut left: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<_> = points.first().copied().into_iter().collect();
    for pair in points.windows(2) {
        let far = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
        if far > left {
            let part = left / far.max(0.001);
            out.push((pair[0].0 + (pair[1].0 - pair[0].0) * part, pair[0].1 + (pair[1].1 - pair[0].1) * part));
            break;
        }
        left -= far;
        out.push(pair[1]);
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) const SAMPLES: [(&str, &str); 14] = [
        ("line", "**Sales grew all year**\n~~~line\nJan: 12\nMar: 19\nMay: 17\nJul: 30\nSep: 36\nDec: 48\n~~~"),
        ("two-lines", "**Interest earns interest too**\n~~~line\nYear: With interest | Without\nToday: 100k | 100k\n3 years: 133k | 130k\n6 years: 177k | 160k\n10 years: 259k | 200k\n~~~"),
        ("bars", "**Rent takes the most**\n~~~bars\nRent: TZS 300,000\nFood: TZS 210,000\nTransport: TZS 120,000\nData: TZS 45,000\n~~~\nPer month."),
        ("long-bars", "~~~bars\nJulius Nyerere International Airport: 3.2 million\nKilimanjaro: 1.1 million\n~~~"),
        ("share", "**Photos fill half of it**\n~~~share\nPhotos: 128 GB\nApps: 77 GB\nFree: 51 GB\n~~~"),
        ("table", "**Phone B is the best value**\n| | A | B | C |\n|---|---|---|---|\n| Battery | 1 day | 2 days | 1 day |\n| Camera | Good | Good | Great |\n| **Price** | **420k** | **390k** | **780k** |"),
        ("long-table", "| Way | Good | Bad |\n|---|---|---|\n| Bus | Cheap and leaves every hour | Slow, about nine hours |\n| Train | Fast, comfortable seats | Must be booked days before |"),
        ("flow", "**From click to door**\n~~~flow\nOrder\nPay\nPack\nDeliver\nYour door\n~~~"),
        ("long-flow", "~~~flow\nYou write a message and press send\nYour phone locks it so that nobody else can read it\nTheir phone opens it\n~~~"),
        ("map", "**Birthday party**\n~~~map\nBirthday party\nGuests\nFood and drinks\nPlace\nMusic\nPhotos\n~~~"),
        ("tree", "~~~map\nStarting a small shop\nFind a place where many people pass by every single day\nRegister the business with the local office before you open\nBuy the first goods\n~~~"),
        ("sketch", "**How rain is formed**\n~~~sketch\ncircle 12,12 6 yellow fill\ntext 22,14 1 Sun heats\ncurve 0,56 12,53 25,56 38,53 50,56 blue\narrow 22,48 27,34 38,26 grey\ntext 2,40 2 Rises\ncloud 67,17 17\nline 58,30 56,37 blue\nline 66,30 64,37 blue\nline 74,30 72,37 blue\ntext 54,46 3 Rain falls\n~~~"),
        ("sum", "**15% of 80,000**\n~~~sum\n10% is 8,000\n5% is half of that, 4,000\n8,000 + 4,000 = 12,000\n~~~"),
        ("fallback", "Prices\n~~~bars\nRent: not known\nFood: a lot\n~~~"),
    ];

    fn art(text: &str) -> Option<Picture> {
        pieces(text, 99).into_iter().find_map(|p| match p { Piece::Art(art) => Some(art), Piece::Text(_) => None })
    }

    fn texts(art: &Picture) -> Vec<(String, f32, f32, f32, f32)> {
        art.ops.iter().filter_map(|o| match &o.shape {
            Shape::Text { text, x, base, size, bold } => Some((text.clone(), *x, base - size * 0.72, x + wide(text, *size, *bold), *base)),
            _ => None,
        }).collect()
    }

    #[test]
    fn every_kind_is_drawn_inside_its_card_and_no_words_touch() {
        for (name, text) in SAMPLES {
            let Some(art) = art(text) else {
                assert_eq!(name, "fallback", "{name} could not be drawn");
                continue;
            };
            assert!(art.width <= WIDTH + 0.5 && art.tall <= MOST_TALL && art.time() <= MOST_TIME + 0.01, "{name}");
            let words = texts(&art);
            for (i, a) in words.iter().enumerate() {
                assert!(a.1 >= -0.5 && a.3 <= WIDTH + 1. && a.2 >= -2. && a.4 <= art.tall + 1., "{name}: {a:?} in {}", art.tall);
                for b in &words[i + 1..] {
                    assert!(a.3 <= b.1 || b.3 <= a.1 || a.4 <= b.2 || b.4 <= a.2, "{name}: {a:?} touches {b:?}");
                }
            }
        }
    }

    #[test]
    fn what_cannot_be_drawn_stays_words() {
        let (words, count) = outside(SAMPLES[13].1);
        assert!(count == 0 && words.contains("Rent: not known") && words.contains("Food: a lot") && !words.contains('~'));
        for text in ["~~~line\nJan: 3\n~~~", "~~~bars\nA: -3\nB: 4\n~~~", "~~~flow\nOnly one\n~~~", "~~~sketch\nA nice house\n~~~"] {
            assert_eq!(outside(text).1, 0, "{text}");
        }
        assert!(matches!(&pieces(SAMPLES[0].1, 3)[..], [Piece::Text(t)] if t.contains("Dec: 48")), "too tall for this screen");
        assert!(!any("```rust\nlet x = 1;\n```") && any("~~~ bars\nA: 1"));
    }

    #[test]
    fn a_long_answer_with_a_picture_loses_nothing() {
        let more = "A sentence that explains it and needs two lines on the card, or even a little more.\n".repeat(9);
        let text = format!("{}\n{more}The end.", SAMPLES[11].1);
        assert_eq!(blocks(SAMPLES[5].1).len(), 2);
        let pages = super::super::pages(&text, MAX_LINES);
        assert!(pages.len() > 1 && outside(&pages[0]).1 == 1 && pages.last().unwrap().contains("The end."));
        for page in &pages {
            assert!(!compose(page, WIDTH, MAX_LINES, true).iter().flat_map(|l| &l.words).any(|w| w.text.ends_with('…')), "{page}");
        }
        let both = art("~~~sketch\nline 0,10 90,10\ntext 20,30 Water rises\ntext 24,31 It cools down\n~~~").unwrap();
        let words = texts(&both);
        assert!(words[0].4 <= words[1].2, "{words:?}");
    }

    #[test]
    fn years_stand_as_far_apart_as_they_are() {
        let art = art("~~~line\n2000: 1\n2005: 2\n2020: 3\n~~~").unwrap();
        let line = art.ops.iter().find_map(|o| match &o.shape { Shape::Path { points, .. } if points.len() == 3 => Some(points.clone()), _ => None }).unwrap();
        assert!((line[1].0 - line[0].0) * 2.5 < line[2].0 - line[1].0, "{line:?}");
    }

    #[test]
    fn numbers_are_read_as_people_write_them() {
        for (text, value) in [("TZS 300,000", 300_000.), ("12.5k", 12_500.), ("3,5", 3.5), ("1.200.000", 1_200_000.), ("50%", 50.),
            ("-3 °C", -3.), ("$1,234.50", 1234.5), ("3.2 million", 3_200_000.), ("128 GB", 128.)] {
            assert_eq!(number(text), Some(value), "{text}");
        }
        assert_eq!(number("not known"), None);
        assert_eq!(named("Jan 12"), Some(("Jan".into(), vec!["12".into()])));
        assert_eq!(named("| Rent | 300k |"), Some(("Rent".into(), vec!["300k".into()])));
    }

    #[test]
    fn a_picture_waits_until_all_of_it_is_there() {
        let text = SAMPLES[2].1;
        let begins = text.find("~~~").unwrap();
        let ends = text.rfind("~~~").unwrap() + 4;
        for (end, _) in text.char_indices() {
            let shown = settled(&text[..end]);
            if end > begins + 3 && end < ends { assert_eq!(shown, &text[..begins], "{end}"); }
        }
        assert_eq!(settled(text), text);
        assert_eq!(settled("One\n| a | b | c |\n| 1 |"), "One\n");
        assert_eq!(settled("One\n| a | b | c |\nTwo"), "One\n| a | b | c |\nTwo");
    }

    #[test]
    fn the_pen_draws_it_step_by_step() {
        let art = art(SAMPLES[0].1).unwrap();
        let draw = |at: f32| {
            let mut to = Pixmap::new(360, 200).unwrap();
            let pen = art.draw(&mut to, (4., 4.), 1., at, WHITE);
            (to.pixels().iter().filter(|p| p.alpha() > 0).count(), pen)
        };
        let (half, all) = (draw(art.time() * 0.5), draw(art.time() + 0.1));
        assert!(half.0 < all.0 && half.1.is_some() && all.1.is_none());
    }
}
