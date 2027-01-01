//! Writing and drawing on the screen by a moving dot, on top of a thing and following it as it moves.
//! One thread draws. A second one watches the things that move, so that drawing never waits for it.
use crate::anchor::{Edges, Gray, Seen, Tracker};
use crate::annotate::rounded_rect;
use crate::panel::{animations_on, density_at, escape_down, monitor_at, pump_messages, unit_at, Panel};
use crate::screenshot::capture_without;
use crate::typography::{draw_text_at, inter, measure_text};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

const TITLE: &str = "BUA Dive Sketch";
/// Sketches on the screen at once. The oldest goes first.
const MAX_SKETCHES: usize = 12;
const INK: (u8, u8, u8) = (12, 12, 14);
const WHITE: (u8, u8, u8) = (255, 255, 255);
/// Space between the words and the edge of their box.
const PAD: (f32, f32) = (14., 11.);
const RADIUS: f32 = 14.;
const DOT: f32 = 6.;
/// Space between the last letter and the dot.
const DOT_GAP: f32 = 3.;
/// Extra space at the end of the longest row, so that the dot stays in the box there too.
const ROW_END: f32 = 4.;
/// Height of a line, as a part of the letter size.
const LINE: f32 = 1.33;
/// The widest line, as a part of the letter size and in letters.
const WIDEST: f32 = 15.;
const MOST_LETTERS: f32 = 30.;
/// Letters per second.
const PACE: f32 = 58.;
/// Seconds in which only the dot is there.
const LEAD: f32 = 0.15;
/// Seconds the dot stays after writing, and after drawing.
const LINGER: f32 = 1.;
const LIFT: f32 = 0.25;
/// Seconds to show and to hide the dot.
const DOT_IN: f32 = 0.1;
const DOT_OUT: f32 = 0.12;
/// How fast lines are drawn, in units per second, and the limits for all lines of a sketch.
const STROKE_PACE: f32 = 1600.;
const STROKE_TIME: (f32, f32) = (0.25, 0.9);
/// Space between a target and the words about it, and around the edge of the screen.
const GAP: f32 = 12.;
const EDGE: f32 = 6.;
/// A target that grows or shrinks more than this is drawn again.
const RESIZED: f32 = 0.03;
const MOST_POINTS: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// Points are 0..1 inside the target box, and may go outside it. Smoothed here.
    Stroke { points: Vec<(f32, f32)>, color: (u8, u8, u8), width: f32, filled: bool },
    /// Words written letter by letter behind the dot. `plain` has no box.
    Write { text: String, place: Place, color: Option<(u8, u8, u8)>, size: f32, plain: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Above,
    Below,
    Left,
    Right,
    Inside,
}

#[derive(Debug, Clone)]
pub struct Sketch {
    pub name: String,
    /// Left, top, right and bottom of the target on the screen.
    pub at: Edges,
    pub follow: bool,
    pub marks: Vec<Mark>,
    /// Counted from when it is finished. `None` stays until Esc or `erase_sketch`.
    pub stay: Option<Duration>,
    /// The picture in which `at` was found. It is some seconds old by now.
    pub found_in: Option<Arc<Gray>>,
}

enum Command {
    Show(Vec<Sketch>),
    Erase(Option<String>),
    /// News about the target of the sketch with this id.
    Target(u64, News),
}

#[derive(Debug, Clone, Copy)]
enum News {
    At(Spot),
    Hidden,
    /// There is nothing to hold on to, so it stays where it was asked for.
    Fixed,
    /// It has been gone for too long.
    Gone,
}

static SENDER: OnceLock<mpsc::Sender<Command>> = OnceLock::new();
static SHOWN: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

/// Draws sketches at the same time. One with a name that is already shown replaces only that one, and
/// then only what is new is written. Returns how many will be shown.
pub fn show_sketches(sketches: Vec<Sketch>) -> Result<usize> {
    let mut sketches: Vec<Sketch> = sketches.into_iter().filter_map(tidy_sketch).collect();
    if sketches.is_empty() {
        return Err(anyhow!("A sketch needs a visible target and something to draw or write"));
    }
    sketches.truncate(MAX_SKETCHES);
    crate::annotate::drawing();
    let count = sketches.len();
    if SENDER.get().is_none() {
        let (tx, rx) = mpsc::channel();
        if SENDER.set(tx).is_ok() {
            std::thread::Builder::new().name("buadive-sketch".into()).spawn(move || run(rx))?;
        }
    }
    SENDER
        .get()
        .and_then(|tx| tx.send(Command::Show(sketches)).ok())
        .ok_or_else(|| anyhow!("Sketches could not start"))?;
    Ok(count)
}

/// Removes one sketch, or all of them.
pub fn erase_sketch(name: Option<&str>) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Command::Erase(name.map(str::to_string)));
    }
}

/// The names of all sketches, and whether each is visible now. One that lost its target is not.
pub fn sketches_shown() -> Vec<(String, bool)> {
    SHOWN.lock().clone()
}

/// Whether a sketch with this name exists, also while its target is out of sight.
pub fn is_shown(name: &str) -> bool {
    SHOWN.lock().iter().any(|(n, _)| n == name)
}

/// Leaves out what cannot be drawn. `None` if nothing is left.
fn tidy_sketch(mut sketch: Sketch) -> Option<Sketch> {
    let (l, t, r, b) = sketch.at;
    if r <= l || b <= t {
        return None;
    }
    sketch.marks.retain_mut(|mark| match mark {
        Mark::Stroke { points, width, .. } => {
            points.retain(|p| p.0.is_finite() && p.1.is_finite());
            points.truncate(MOST_POINTS);
            points.dedup();
            *width = if width.is_finite() { width.clamp(1., 60.) } else { 4. };
            !points.is_empty()
        }
        Mark::Write { text, size, .. } => {
            *text = tidy(text);
            *size = if size.is_finite() && *size > 0. { size.clamp(9., 96.) } else { 17. };
            !text.is_empty()
        }
    });
    (!sketch.marks.is_empty()).then_some(sketch)
}

fn run(rx: mpsc::Receiver<Command>) {
    let mut shown: Vec<Shown> = Vec::new();
    let mut follower: Option<mpsc::Sender<Track>> = None;
    let mut next_id = 0;
    loop {
        // With nothing on the screen this waits without waking up.
        let first = if shown.is_empty() {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        } else {
            let wait = if shown.iter().any(Shown::busy) { 8 } else { 40 };
            match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        pump_messages();
        let mut next = first;
        while let Some(command) = next {
            match command {
                Command::Show(sketches) => {
                    for sketch in sketches {
                        next_id += 1;
                        show(&mut shown, sketch, next_id, &mut follower);
                    }
                }
                Command::Erase(name) => shown.retain(|s| {
                    let keep = name.as_ref().is_some_and(|n| *n != s.sketch.name);
                    if !keep {
                        s.forget(&follower);
                    }
                    keep
                }),
                Command::Target(id, News::Gone) => shown.retain(|s| s.id != id),
                Command::Target(id, news) => {
                    if let Some(s) = shown.iter_mut().find(|s| s.id == id) {
                        s.hear(news);
                    }
                }
            }
            next = rx.try_recv().ok();
        }
        if !shown.is_empty() && !crate::input::is_synthetic_escape_active() && escape_down() {
            shown.iter().for_each(|s| s.forget(&follower));
            shown.clear();
        }
        shown.retain(|s| {
            let over = s.over();
            if over {
                s.forget(&follower);
            }
            !over
        });
        for i in 0..shown.len() {
            if shown[i].seen && shown[i].needs_layout() {
                let taken = taken(&shown, i);
                shown[i].lay_out(&taken);
            }
            shown[i].refresh();
        }
        publish(&shown);
    }
}

fn publish(shown: &[Shown]) {
    let mut list = SHOWN.lock();
    let same = list.len() == shown.len() && list.iter().zip(shown).all(|(a, b)| a.0 == b.sketch.name && a.1 == b.visible);
    if !same {
        *list = shown.iter().map(|s| (s.sketch.name.clone(), s.visible)).collect();
    }
}

/// Everything the words of one sketch should keep clear of.
fn taken(shown: &[Shown], own: usize) -> Vec<Edges> {
    let mut taken: Vec<Edges> = shown.iter().enumerate().filter(|(i, s)| *i != own && s.seen).flat_map(|(_, s)| s.boxes()).collect();
    taken.extend(crate::caption::area());
    taken.extend(crate::bubble::bubble_area());
    taken.extend(crate::notes::areas());
    taken.extend(crate::slips::areas());
    taken
}

fn show(shown: &mut Vec<Shown>, sketch: Sketch, id: u64, follower: &mut Option<mpsc::Sender<Track>>) {
    if let Some(old) = shown.iter_mut().find(|s| s.sketch.name == sketch.name) {
        let only_marks = sketch.follow && old.sketch.follow && sketch.found_in.is_none() && sketch.at == old.sketch.at;
        if !only_marks {
            old.forget(follower);
            old.id = id;
        }
        old.replace(sketch, only_marks);
        if !only_marks {
            old.track(follower);
        }
        return;
    }
    while shown.len() >= MAX_SKETCHES {
        shown.remove(0).forget(follower);
    }
    match Panel::new("BUADiveSketchClass", TITLE) {
        Ok(panel) => {
            let mut new = Shown::new(panel, sketch, id);
            new.track(follower);
            shown.push(new);
        }
        Err(e) => tracing::warn!("A sketch could not open its window: {e:#}"),
    }
}

/// Middle and size of a target on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Spot {
    fn of((l, t, r, b): Edges) -> Self {
        Self { x: (l + r) as f32 / 2., y: (t + b) as f32 / 2., w: (r - l) as f32, h: (b - t) as f32 }
    }

    fn edges(&self) -> Edges {
        let (w, h) = (self.w / 2., self.h / 2.);
        ((self.x - w).round() as i32, (self.y - h).round() as i32, (self.x + w).round() as i32, (self.y + h).round() as i32)
    }

    fn middle(&self) -> (i32, i32) {
        (self.x.round() as i32, self.y.round() as i32)
    }

    fn resized(&self, from: &Spot) -> bool {
        let changed = |a: f32, b: f32| (a - b).abs() > b.max(1.) * RESIZED;
        changed(self.w, from.w) || changed(self.h, from.h)
    }
}

fn inside((l, t, r, b): Edges, x: i32, y: i32) -> bool {
    x >= l && x < r && y >= t && y < b
}

fn within(own: Edges, of: Edges) -> bool {
    own.0 >= of.0 && own.1 >= of.1 && own.2 <= of.2 && own.3 <= of.3
}

fn overlap(a: Edges, b: Edges) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

fn moved((l, t, r, b): Edges, (x, y): (i32, i32)) -> Edges {
    (l + x, t + y, r + x, b + y)
}

/// The part of one area inside another. It may be empty.
fn shared(a: Edges, b: Edges) -> Edges {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

/// Holds still what hardly moves and keeps up with what moves fast (One Euro filter).
#[derive(Debug, Clone, Copy)]
struct OneEuro {
    value: f32,
    speed: f32,
}

impl OneEuro {
    fn new(value: f32) -> Self {
        Self { value, speed: 0. }
    }

    fn next(&mut self, value: f32, seconds: f32) -> f32 {
        const STILL: f32 = 1.2;
        const QUICK: f32 = 0.03;
        let share = |cut: f32| {
            let r = std::f32::consts::TAU * cut * seconds;
            r / (r + 1.)
        };
        let speed = (value - self.value) / seconds;
        self.speed += share(3.) * (speed - self.speed);
        self.value += share(STILL + QUICK * self.speed.abs()) * (value - self.value);
        self.value
    }
}

struct Steady {
    parts: [OneEuro; 4],
    at: Instant,
}

impl Steady {
    fn new(s: Spot) -> Self {
        Self { parts: [s.x, s.y, s.w, s.h].map(OneEuro::new), at: Instant::now() }
    }

    fn next(&mut self, s: Spot) -> Spot {
        let seconds = self.at.elapsed().as_secs_f32().clamp(0.004, 0.25);
        self.at = Instant::now();
        let [x, y, w, h] = &mut self.parts;
        Spot { x: x.next(s.x, seconds), y: y.next(s.y, seconds), w: w.next(s.w, seconds), h: h.next(s.h, seconds) }
    }
}

/// One line of words, and the number of letters before it. A space or line break counts as a letter.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    text: String,
    start: usize,
}

/// Single spaces, and no empty lines.
fn tidy(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// Splits tidy text into rows for which `fits` is true. Only a word that is too long is broken.
fn wrap(text: &str, fits: impl Fn(&str) -> bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let mut row = String::new();
        for word in line.split(' ') {
            let longer = if row.is_empty() { word.to_string() } else { format!("{row} {word}") };
            if fits(&longer) {
                row = longer;
                continue;
            }
            if !row.is_empty() {
                let count = row.chars().count();
                rows.push(Row { text: std::mem::take(&mut row), start });
                start += count + 1;
            }
            for letter in word.chars() {
                row.push(letter);
                let count = row.chars().count();
                if count > 1 && !fits(&row) {
                    row.pop();
                    rows.push(Row { text: std::mem::replace(&mut row, letter.to_string()), start });
                    start += count - 1;
                }
            }
        }
        let count = row.chars().count();
        rows.push(Row { text: row, start });
        start += count + 1;
    }
    rows
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count()
}

/// Letters on show `time` seconds after writing started, when `from` were there already.
fn letters_at(time: f32, from: usize, all: usize) -> usize {
    (from + ((time - LEAD) * PACE).max(0.) as usize).min(all)
}

fn far(a: (f32, f32), b: (f32, f32)) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn length(path: &[(f32, f32)]) -> f32 {
    path.windows(2).map(|p| far(p[0], p[1])).sum()
}

/// A smooth line through all points (centripetal Catmull-Rom, which makes no loops of its own).
fn smooth(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut p: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for &point in points {
        if p.last().is_none_or(|last| far(*last, point) > 0.05) {
            p.push(point);
        }
    }
    let n = p.len();
    if n < 3 {
        return p;
    }
    let closed = n > 3 && far(p[0], p[n - 1]) < 1.;
    let mirror = |a: (f32, f32), b: (f32, f32)| (2. * a.0 - b.0, 2. * a.1 - b.1);
    let mut out = vec![p[0]];
    for i in 0..n - 1 {
        let (b, c) = (p[i], p[i + 1]);
        let a = if i > 0 { p[i - 1] } else if closed { p[n - 2] } else { mirror(b, c) };
        let d = if i + 2 < n { p[i + 2] } else if closed { p[1] } else { mirror(c, b) };
        let gap = |a, b| far(a, b).sqrt().max(0.01);
        let (t1, t2, t3) = (gap(a, b), gap(a, b) + gap(b, c), gap(a, b) + gap(b, c) + gap(c, d));
        let mix = |a: (f32, f32), b: (f32, f32), from: f32, to: f32, t: f32| {
            let part = (t - from) / (to - from);
            (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
        };
        let steps = (far(b, c) / 3.).ceil().clamp(1., 32.) as usize;
        for step in 1..steps {
            let t = t1 + (t2 - t1) * step as f32 / steps as f32;
            let (ab, bc, cd) = (mix(a, b, 0., t1, t), mix(b, c, t1, t2, t), mix(c, d, t2, t3, t));
            out.push(mix(mix(ab, bc, 0., t2, t), mix(bc, cd, t1, t3, t), t1, t2, t));
        }
        out.push(c);
    }
    out
}

/// The first `part` of a line, from 0 to 1 of its length. The last point is where the pen is.
fn part_of(path: &[(f32, f32)], part: f32) -> Vec<(f32, f32)> {
    if part >= 1. || path.len() < 2 {
        return path.to_vec();
    }
    let mut left = length(path) * part.max(0.);
    let mut out = vec![path[0]];
    for pair in path.windows(2) {
        let step = far(pair[0], pair[1]);
        if step >= left {
            let share = if step > 0. { left / step } else { 0. };
            out.push((pair[0].0 + (pair[1].0 - pair[0].0) * share, pair[0].1 + (pair[1].1 - pair[0].1) * share));
            break;
        }
        left -= step;
        out.push(pair[1]);
    }
    out
}

/// Finds a place for a box beside `target`, on the first side in `order` with room. It stays on the
/// screen, off the target, and off `taken` if it can.
fn choose_box(order: &[Place], target: Edges, (w, h): (i32, i32), screen: Edges, gap: i32, taken: &[Edges]) -> (Place, i32, i32) {
    let (cx, cy) = ((target.0 + target.2) / 2, (target.1 + target.3) / 2);
    let keep = |v: i32, low: i32, high: i32| v.clamp(low, high.max(low));
    let keep_x = |x: i32| keep(x, screen.0, screen.2 - w);
    let keep_y = |y: i32| keep(y, screen.1, screen.3 - h);
    let first = order.first().copied().unwrap_or(Place::Below);
    let free = |x: i32, y: i32| !taken.iter().any(|t| overlap((x, y, x + w, y + h), *t));
    if first == Place::Inside {
        let (x, y) = (keep_x(cx - w / 2), keep_y(cy - h / 2));
        let best = std::iter::once(y)
            .chain(taken.iter().flat_map(|t| [t.3 + gap / 2, t.1 - gap / 2 - h]))
            .filter(|y| *y == keep_y(*y) && free(x, *y))
            .filter(|other| *other == y || (*other >= target.1 && *other + h <= target.3))
            .min_by_key(|other| (other - y).abs());
        return (first, x, best.unwrap_or(y));
    }
    let mut best: Option<((bool, i32), Place, i32, i32)> = None;
    for (rank, &side) in order.iter().enumerate() {
        let across = matches!(side, Place::Above | Place::Below);
        // `out` is away from the target, `along` is beside it.
        let (near, middle) = match side {
            Place::Above => (target.1 - gap - h, keep_x(cx - w / 2)),
            Place::Below => (target.3 + gap, keep_x(cx - w / 2)),
            Place::Left => (target.0 - gap - w, keep_y(cy - h / 2)),
            Place::Right => (target.2 + gap, keep_y(cy - h / 2)),
            Place::Inside => continue,
        };
        let (mut outs, mut alongs) = (vec![near], vec![middle]);
        for t in taken {
            outs.push(match side {
                Place::Above => near.min(t.1 - gap / 2 - h),
                Place::Below => near.max(t.3 + gap / 2),
                Place::Left => near.min(t.0 - gap / 2 - w),
                _ => near.max(t.2 + gap / 2),
            });
            if across {
                alongs.extend([keep_x(t.0 - gap / 2 - w), keep_x(t.2 + gap / 2)]);
            } else {
                alongs.extend([keep_y(t.1 - gap / 2 - h), keep_y(t.3 + gap / 2)]);
            }
        }
        for &out in &outs {
            for &along in &alongs {
                let (x, y) = if across { (along, out) } else { (out, along) };
                if !within((x, y, x + w, y + h), screen) {
                    continue;
                }
                let cost = (!free(x, y), rank as i32 * 150 + (out - near).abs() + (along - middle).abs());
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, side, x, y));
                }
            }
        }
    }
    if let Some((_, side, x, y)) = best {
        return (side, x, y);
    }
    // The target fills the screen, so there is no space beside it.
    let (x, y) = match first {
        Place::Above => (cx - w / 2, screen.1),
        Place::Left => (screen.0, cy - h / 2),
        Place::Right => (screen.2 - w, cy - h / 2),
        _ => (cx - w / 2, screen.3 - h),
    };
    (first, keep_x(x), keep_y(y))
}

/// The wanted side first, then the one across from it.
fn sides(wanted: Place) -> Vec<Place> {
    use Place::{Above, Below, Inside, Left, Right};
    match wanted {
        Above => vec![Above, Below, Right, Left],
        Below => vec![Below, Above, Right, Left],
        Left => vec![Left, Right, Below, Above],
        Right => vec![Right, Left, Below, Above],
        Inside => vec![Inside],
    }
}

/// The monitor a sketch is on.
#[derive(Debug, Clone, Copy)]
struct Room {
    screen: Edges,
    /// Screen positions per unit of size, for lines and for words.
    unit: f32,
    text: f32,
    /// Pixels to draw per screen position. More than 1 only on macOS.
    dots: f32,
}

impl Room {
    fn at(x: i32, y: i32) -> Self {
        let unit = unit_at(x, y);
        Self {
            screen: monitor_at(x, y).unwrap_or((0, 0, 1280, 720)),
            unit,
            text: unit * crate::style::text_scale(),
            dots: (density_at(x, y) / unit).max(1.),
        }
    }
}

/// Words in their box. Positions count from the middle of the target.
#[derive(Debug, Clone)]
struct Words {
    rows: Vec<Row>,
    letters: usize,
    side: Place,
    left: i32,
    top: i32,
    width: f32,
    height: f32,
    size: f32,
    unit: f32,
    color: (u8, u8, u8),
    plain: bool,
    /// Starts at the right, like Arabic.
    from_right: bool,
}

impl Words {
    fn pad(&self) -> (f32, f32) {
        let part = if self.plain { 0.3 } else { 1. };
        (PAD.0 * part * self.unit, PAD.1 * part * self.unit)
    }

    /// Space for the dot behind the last letter.
    fn dot_room(&self) -> f32 {
        (DOT_GAP + DOT * 2.) * self.unit
    }

    fn part<'a>(row: &'a Row, letters: usize) -> &'a str {
        let count = letters.saturating_sub(row.start);
        row.text.char_indices().nth(count).map_or(row.text.as_str(), |(end, _)| &row.text[..end])
    }

    fn wide(&self, text: &str) -> f32 {
        measure_text(text, self.size, inter(true))
    }

    /// The row being written.
    fn active(&self, letters: usize) -> usize {
        self.rows.iter().rposition(|r| r.start < letters).unwrap_or(0)
    }

    /// Size of the box when so many letters are there.
    fn open(&self, letters: usize) -> (f32, f32) {
        if letters >= self.letters {
            return (self.width, self.height);
        }
        let (pad, active) = (self.pad(), self.active(letters));
        let widest = self.rows[..=active].iter().map(|r| self.wide(Self::part(r, letters))).fold(0., f32::max);
        let width = if letters == 0 { DOT * 2. * self.unit } else { widest + self.dot_room() };
        // A new line opens over its first few letters.
        let begun = (letters - self.rows[active].start.min(letters)) as f32;
        let lines = if active == 0 { 1. } else { active as f32 + (begun / 3.).min(1.) };
        ((width + pad.0 * 2.).min(self.width), (lines * self.size * LINE + pad.1 * 2.).min(self.height))
    }

    /// Left edge of the text of a row, from the left of the whole box.
    fn row_left(&self, text: &str) -> f32 {
        if self.from_right { self.width - self.pad().0 - self.wide(text) } else { self.pad().0 }
    }

    fn baseline(&self, row: usize) -> f32 {
        self.pad().1 + self.size * (LINE * row as f32 + 1.)
    }

    /// Middle of the dot, from the middle of the target.
    fn dot(&self, letters: usize) -> (f32, f32) {
        let active = self.active(letters);
        let text = Self::part(&self.rows[active], letters);
        let behind = if letters == 0 { DOT * self.unit } else { self.wide(text) + (DOT_GAP + DOT) * self.unit };
        let x = if self.from_right { self.width - self.pad().0 - behind } else { self.pad().0 + behind };
        (self.left as f32 + x, self.top as f32 + self.baseline(active) - self.size * 0.36)
    }

    fn area(&self) -> Edges {
        (self.left, self.top, self.left + self.width.ceil() as i32, self.top + self.height.ceil() as i32)
    }
}

/// A smooth line. Positions count from the middle of the target.
#[derive(Debug, Clone)]
struct Line {
    path: Vec<(f32, f32)>,
    width: f32,
    color: (u8, u8, u8),
    filled: bool,
}

impl Line {
    fn area(&self) -> Edges {
        let edge = self.width / 2. + 1.;
        let start = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let (l, t, r, b) = self.path.iter().fold(start, |a, p| (a.0.min(p.0), a.1.min(p.1), a.2.max(p.0), a.3.max(p.1)));
        ((l - edge).floor() as i32, (t - edge).floor() as i32, (r + edge).ceil() as i32, (b + edge).ceil() as i32)
    }
}

#[derive(Debug, Clone)]
enum What {
    Line(Line),
    Words(Words),
}

/// One mark, and when it is made. Progress counts letters for words, and goes from 0 to 1 for a line.
#[derive(Debug, Clone)]
struct Piece {
    what: What,
    from: f32,
    start: f32,
    time: f32,
}

impl Piece {
    fn whole(&self) -> f32 {
        match &self.what {
            What::Line(_) => 1.,
            What::Words(w) => w.letters as f32,
        }
    }

    fn progress(&self, time: f32) -> f32 {
        if time >= self.start + self.time {
            return self.whole();
        }
        let since = time - self.start;
        if since <= 0. {
            return self.from;
        }
        match &self.what {
            What::Words(w) => letters_at(since, self.from as usize, w.letters) as f32,
            What::Line(_) => {
                // A hand starts and stops softly.
                let t = since / self.time;
                let eased = 0.5 * t + 0.5 * t * t * (3. - 2. * t);
                self.from + (1. - self.from) * eased
            }
        }
    }

    fn pen(&self, progress: f32) -> (f32, f32) {
        match &self.what {
            What::Words(w) => w.dot(progress as usize),
            What::Line(l) => part_of(&l.path, progress).last().copied().unwrap_or_default(),
        }
    }
}

/// What a sketch looks like at one moment. It is only drawn again when this changes.
#[derive(Debug, Clone, PartialEq)]
struct Stage {
    progress: Vec<f32>,
    /// The mark being made.
    active: Option<usize>,
    /// Middle and size of the dot.
    dot: Option<(f32, f32, f32)>,
}

/// Where the words of a mark were, to keep them there.
type Kept = Option<(Place, i32, i32)>;

/// A sketch laid out for one size of its target.
struct Scene {
    pieces: Vec<Piece>,
    /// What is drawn, from the middle of the target.
    area: Edges,
    /// Part of it was off the screen, so it is not in the picture.
    cut: bool,
    spot: Spot,
    room: Room,
}

impl Scene {
    /// `grow` is how much bigger the target became. `from` is the progress each mark starts with.
    fn new(marks: &[Mark], spot: Spot, room: Room, grow: f32, from: &[f32], kept: &[Kept], taken: &[Edges]) -> Self {
        let middle = spot.middle();
        let mut whats: Vec<Option<What>> = Vec::with_capacity(marks.len());
        let mut lines: Option<Edges> = None;
        for mark in marks {
            let Mark::Stroke { points, color, width, filled } = mark else {
                whats.push(None);
                continue;
            };
            let points: Vec<_> = points.iter().map(|p| ((p.0 - 0.5) * spot.w, (p.1 - 0.5) * spot.h)).collect();
            let line = Line { path: smooth(&points), width: width * room.unit * grow, color: *color, filled: *filled };
            let a = line.area();
            lines = Some(lines.map_or(a, |b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))));
            whats.push(Some(What::Line(line)));
        }
        let mut busy = taken.to_vec();
        for (i, mark) in marks.iter().enumerate() {
            if let Mark::Write { text, place, color, size, plain } = mark {
                let mut avoid = busy.clone();
                if *place != Place::Inside {
                    avoid.extend(lines.map(|l| moved(l, middle)));
                }
                let kept = kept.get(i).copied().flatten();
                let mut words = lay_words(text, *size * room.text, *plain, color.unwrap_or(WHITE), &room);
                place_words(&mut words, *place, spot, &room, kept, &avoid);
                busy.push(moved(words.area(), middle));
                whats[i] = Some(What::Words(words));
            }
        }
        let mut pieces: Vec<Piece> = whats
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, what)| {
                let mut piece = Piece { what, from: 0., start: 0., time: 0. };
                piece.from = from.get(i).copied().unwrap_or(0.).clamp(0., piece.whole());
                piece
            })
            .collect();
        set_times(&mut pieces, room.unit);

        let edge = ((DOT + 2.) * room.unit).ceil() as i32;
        let whole = pieces
            .iter()
            .map(|p| match &p.what {
                What::Line(l) => l.area(),
                What::Words(w) => w.area(),
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
            .map_or((0, 0, 0, 0), |(l, t, r, b)| (l - edge, t - edge, r + edge, b + edge));
        let area = shared(whole, moved(room.screen, (-middle.0, -middle.1)));
        Self { pieces, area, cut: area != whole, spot, room }
    }

    /// When the last mark is finished.
    fn end(&self) -> f32 {
        self.pieces.iter().map(|p| p.start + p.time).fold(0., f32::max)
    }

    /// When the dot is gone too.
    fn rest(&self) -> f32 {
        let last = self.pieces.iter().rfind(|p| p.time > 0.);
        self.end() + last.map_or(0., |p| if matches!(p.what, What::Words(_)) { LINGER } else { LIFT })
    }

    fn stage(&self, time: f32) -> Stage {
        let progress: Vec<f32> = self.pieces.iter().map(|p| p.progress(time)).collect();
        let active = self.pieces.iter().position(|p| p.time > 0. && time < p.start + p.time);
        let rest = self.rest();
        let pen = active.or_else(|| self.pieces.iter().rposition(|p| p.time > 0.)).filter(|_| time < rest);
        let dot = pen.map(|i| {
            let (x, y) = self.pieces[i].pen(progress[i]);
            (x, y, (time / DOT_IN).min((rest - time) / DOT_OUT).clamp(0.2, 1.))
        });
        Stage { progress, active, dot }
    }

    /// Draws one moment. `base` keeps the finished marks at the start, so that they are drawn once.
    fn draw(&self, stage: &Stage, base: &mut Option<(usize, Pixmap)>) -> Option<Pixmap> {
        let k = self.room.dots;
        let (w, h) = (self.area.2 - self.area.0, self.area.3 - self.area.1);
        if w <= 0 || h <= 0 {
            return None;
        }
        if base.is_none() {
            *base = Some((0, Pixmap::new((w as f32 * k).ceil() as u32, (h as f32 * k).ceil() as u32)?));
        }
        let (done, picture) = base.as_mut()?;
        let from = (self.area.0 as f32, self.area.1 as f32);
        while let Some(piece) = self.pieces.get(*done)
            && stage.progress[*done] >= piece.whole()
            && stage.active != Some(*done)
        {
            draw_piece(picture, piece, piece.whole(), false, from, k);
            *done += 1;
        }
        let mut picture = picture.clone();
        for (i, piece) in self.pieces.iter().enumerate().skip(*done) {
            draw_piece(&mut picture, piece, stage.progress[i], stage.active == Some(i), from, k);
        }
        if let Some((x, y, size)) = stage.dot {
            let middle = ((x - from.0) * k, (y - from.1) * k);
            fill_circle(&mut picture, middle, DOT * self.room.unit * size * k, crate::style::accent().main);
        }
        Some(picture)
    }
}

/// Marks are made one after another. All lines together take up to STROKE_TIME.
fn set_times(pieces: &mut [Piece], unit: f32) {
    let ink = |p: &Piece| match &p.what {
        What::Line(l) if p.from < 1. => (length(&l.path) / unit + 8.) * (1. - p.from),
        _ => 0.,
    };
    let all: f32 = pieces.iter().map(ink).sum();
    let drawing = (all / STROKE_PACE).clamp(STROKE_TIME.0, STROKE_TIME.1);
    let mut start = 0.;
    for piece in pieces {
        piece.start = start;
        piece.time = match &piece.what {
            What::Line(_) if all > 0. => drawing * ink(piece) / all,
            What::Words(w) if (piece.from as usize) < w.letters => LEAD + (w.letters as f32 - piece.from) / PACE,
            _ => 0.,
        };
        start += piece.time;
    }
}

fn lay_words(text: &str, size: f32, plain: bool, color: (u8, u8, u8), room: &Room) -> Words {
    let font = inter(true);
    let tall = (room.screen.3 - room.screen.1) as f32;
    let wide = (room.screen.2 - room.screen.0) as f32 * 0.8;
    let mut rows = Vec::new();
    // Long text gets wider lines, so that it stays on the screen.
    for more in [1., 1.5, 2.2, 3.5, 6.] {
        let limit = (size * WIDEST * more).min(wide);
        let most = (MOST_LETTERS * more) as usize;
        rows = wrap(text, |row| row.chars().count() <= most && measure_text(row, size, font) <= limit);
        if rows.len() as f32 * size * LINE <= tall * 0.45 {
            break;
        }
    }
    // The first letter with a direction decides.
    let from_right = text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c, '\u{0590}'..='\u{08FF}'));
    let mut words = Words {
        rows, letters: text.chars().count(), side: Place::Inside, left: 0, top: 0, width: 0., height: 0.,
        size, unit: room.unit, color, plain, from_right,
    };
    let widest = words.rows.iter().map(|r| words.wide(&r.text)).fold(0., f32::max) + ROW_END * room.unit;
    let last = words.rows.last().map_or(0., |r| words.wide(&r.text)) + words.dot_room();
    let pad = words.pad();
    words.width = (widest.max(last) + pad.0 * 2.).ceil();
    words.height = (words.rows.len() as f32 * size * LINE + pad.1 * 2.).ceil();
    words
}

fn place_words(words: &mut Words, wanted: Place, spot: Spot, room: &Room, kept: Kept, taken: &[Edges]) {
    let edge = (EDGE * room.unit) as i32;
    let (l, t, r, b) = room.screen;
    let screen = (l + edge, t + edge, r - edge, b - edge);
    // Only the part of the target that is on this screen.
    let part = shared(spot.edges(), room.screen);
    let target = if part.2 > part.0 && part.3 > part.1 { part } else { spot.edges() };
    let size = (words.width as i32, words.height as i32);
    let mut order = sides(wanted);
    if let Some((side, ..)) = kept && let Some(i) = order.iter().position(|s| *s == side) {
        order[..=i].rotate_right(1);
    }
    let (side, mut x, mut y) = choose_box(&order, target, size, screen, (GAP * room.unit) as i32, taken);
    let (mx, my) = spot.middle();
    // A small change of the text must not make the box shake.
    if let Some((before, left, top)) = kept && before == side {
        let (mut kx, mut ky) = (x, y);
        if matches!(side, Place::Above | Place::Below | Place::Inside) { kx = mx + left } else { ky = my + top }
        let own = (kx, ky, kx + size.0, ky + size.1);
        let close = ((kx - x).abs().max((ky - y).abs()) as f32) < 24. * room.unit;
        if close && within(own, screen) && !taken.iter().any(|t| overlap(own, *t)) {
            (x, y) = (kx, ky);
        }
    }
    (words.side, words.left, words.top) = (side, x - mx, y - my);
}

fn paint((r, g, b): (u8, u8, u8)) -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(Color::from_rgba8(r, g, b, 255));
    paint
}

fn fill_circle(picture: &mut Pixmap, (x, y): (f32, f32), radius: f32, color: (u8, u8, u8)) {
    if let Some(circle) = PathBuilder::from_circle(x, y, radius.max(0.5)) {
        picture.fill_path(&circle, &paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_piece(picture: &mut Pixmap, piece: &Piece, progress: f32, active: bool, from: (f32, f32), k: f32) {
    if progress <= 0. && !active {
        return;
    }
    match &piece.what {
        What::Line(line) => draw_line(picture, line, progress, from, k),
        What::Words(words) => draw_words(picture, words, progress as usize, from, k),
    }
}

fn draw_line(picture: &mut Pixmap, line: &Line, progress: f32, from: (f32, f32), k: f32) {
    if progress <= 0. {
        return;
    }
    let place = |p: (f32, f32)| ((p.0 - from.0) * k, (p.1 - from.1) * k);
    if let [point] = line.path[..] {
        fill_circle(picture, place(point), line.width / 2. * progress * k, line.color);
        return;
    }
    let points = part_of(&line.path, progress);
    let mut path = PathBuilder::new();
    for (i, point) in points.iter().enumerate() {
        let (x, y) = place(*point);
        if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
    }
    let Some(path) = path.finish() else { return };
    let color = paint(line.color);
    if line.filled && progress >= 1. {
        picture.fill_path(&path, &color, FillRule::Winding, Transform::identity(), None);
    }
    let stroke = Stroke { width: line.width * k, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    picture.stroke_path(&path, &color, &stroke, Transform::identity(), None);
}

fn is_light((r, g, b): (u8, u8, u8)) -> bool {
    u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 900
}

fn draw_words(picture: &mut Pixmap, words: &Words, letters: usize, from: (f32, f32), k: f32) {
    let (left, top) = (words.left as f32 - from.0, words.top as f32 - from.1);
    if !words.plain {
        let (w, h) = words.open(letters);
        let x = if words.from_right { left + words.width - w } else { left };
        if let Some(path) = rounded_rect(x * k, top * k, w * k, h * k, RADIUS * words.unit * k) {
            picture.fill_path(&path, &paint(INK), FillRule::Winding, Transform::identity(), None);
        }
    }
    let Some(font) = inter(true) else { return };
    let light = is_light(words.color);
    // The plate is dark, so dark letters on it would look like an empty box.
    let color = if light || words.plain { words.color } else { WHITE };
    let rim = if light { INK } else { WHITE };
    for (i, row) in words.rows.iter().enumerate() {
        let text = Words::part(row, letters);
        if text.is_empty() {
            continue;
        }
        let x = (left + words.row_left(text)) * k;
        let y = ((top + words.baseline(i)) * k).round() as i32;
        if words.plain {
            let r = (words.unit * k).round().max(1.) as i32;
            for (dx, dy) in [(-r, -r), (r, -r), (-r, r), (r, r), (0, r * 2)] {
                draw_text_at(picture, font, text, words.size * k, x + dx as f32, y + dy, rim, 0.7);
            }
        }
        draw_text_at(picture, font, text, words.size * k, x, y, color, 1.);
    }
}

/// How far each new mark is already there in what is on the screen now.
fn carried(old: &[Mark], progress: &[f32], new: &[Mark]) -> Vec<f32> {
    new.iter()
        .enumerate()
        .map(|(i, mark)| match (old.get(i), mark) {
            (Some(Mark::Write { text: before, .. }), Mark::Write { text, .. }) => {
                progress.get(i).copied().unwrap_or(0.).min(common_prefix(before, text) as f32)
            }
            (Some(before), Mark::Stroke { .. }) if before == mark => progress.get(i).copied().unwrap_or(0.),
            _ => 0.,
        })
        .collect()
}

/// Where the words are now, for marks that still want the same side.
fn places(scene: &Scene, old: &[Mark], new: &[Mark]) -> Vec<Kept> {
    scene
        .pieces
        .iter()
        .enumerate()
        .map(|(i, piece)| match (&piece.what, old.get(i), new.get(i)) {
            (What::Words(w), Some(Mark::Write { place: a, .. }), Some(Mark::Write { place: b, .. })) if a == b => Some((w.side, w.left, w.top)),
            _ => None,
        })
        .collect()
}

struct Shown {
    id: u64,
    panel: Panel,
    sketch: Sketch,
    /// Where the target is now.
    spot: Spot,
    /// Its size when the lines were asked for.
    first: Spot,
    steady: Option<Steady>,
    /// The place of the target is known.
    seen: bool,
    /// Writing starts when the sketch is first visible.
    start: Option<Instant>,
    /// Shown finished at once.
    still: bool,
    from: Vec<f32>,
    kept: Vec<Kept>,
    scene: Option<Scene>,
    base: Option<(usize, Pixmap)>,
    drawn: Option<Stage>,
    picture: Option<Pixmap>,
    at: (i32, i32),
    visible: bool,
}

impl Shown {
    fn new(panel: Panel, sketch: Sketch, id: u64) -> Self {
        let spot = Spot::of(sketch.at);
        Self {
            // An old picture says where the target was, not where it is.
            seen: !sketch.follow || sketch.found_in.is_none(),
            id, panel, sketch, spot, first: spot, steady: None, start: None, still: !animations_on(),
            from: Vec::new(), kept: Vec::new(), scene: None, base: None, drawn: None, picture: None,
            at: (0, 0), visible: false,
        }
    }

    /// Takes over new marks. With `only_marks` the target is the same and is still being followed.
    fn replace(&mut self, sketch: Sketch, only_marks: bool) {
        let progress = self.scene.as_ref().map_or_else(|| self.from.clone(), |s| s.stage(self.time()).progress);
        self.from = carried(&self.sketch.marks, &progress, &sketch.marks);
        if let Some(scene) = &self.scene {
            self.kept = places(scene, &self.sketch.marks, &sketch.marks);
        }
        if !only_marks {
            let asked = Spot::of(sketch.at);
            let same_place = self.seen && overlap(self.spot.edges(), sketch.at) && !asked.resized(&self.spot);
            if !(sketch.follow && same_place) {
                self.spot = asked;
                self.steady = None;
                self.seen = !sketch.follow || sketch.found_in.is_none();
            }
            self.first = asked;
        }
        self.sketch = sketch;
        self.scene = None;
        self.start = None;
        self.still = !animations_on();
    }

    fn track(&mut self, follower: &mut Option<mpsc::Sender<Track>>) {
        if !self.sketch.follow {
            return;
        }
        // The picture is not needed here any more.
        let mut start = Track::Start { id: self.id, at: self.sketch.at, found_in: self.sketch.found_in.take(), shown: self.seen };
        if let Some(tx) = follower.as_ref() {
            match tx.send(start) {
                Ok(()) => return,
                Err(unsent) => start = unsent.0,
            }
        }
        let Some(news) = SENDER.get().cloned() else { return };
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(start);
        match std::thread::Builder::new().name("buadive-sketch-follow".into()).spawn(move || follow(rx, news)) {
            Ok(_) => *follower = Some(tx),
            Err(e) => {
                tracing::warn!("Sketches cannot follow their targets: {e:#}");
                self.seen = true;
            }
        }
    }

    fn forget(&self, follower: &Option<mpsc::Sender<Track>>) {
        if self.sketch.follow && let Some(tx) = follower {
            let _ = tx.send(Track::Stop(self.id));
        }
    }

    fn hear(&mut self, news: News) {
        match news {
            News::At(spot) => {
                let steady = self.steady.get_or_insert_with(|| Steady::new(spot));
                self.spot = steady.next(spot);
                self.seen = true;
            }
            News::Hidden | News::Gone => {
                // It may come back anywhere, so it must not glide there.
                self.steady = None;
                self.seen = false;
            }
            News::Fixed => self.seen = true,
        }
    }

    /// Seconds since writing started.
    fn time(&self) -> f32 {
        if self.still { f32::INFINITY } else { self.start.map_or(0., |s| s.elapsed().as_secs_f32()) }
    }

    /// Something on it moves by itself.
    fn busy(&self) -> bool {
        let Some(scene) = self.scene.as_ref().filter(|_| self.seen) else { return false };
        let (time, rest) = (self.time(), scene.rest());
        time < scene.end() || (time < rest && time > rest - DOT_OUT - 0.04) || time < DOT_IN
    }

    /// It has been there for as long as was asked.
    fn over(&self) -> bool {
        let (Some(stay), Some(start), Some(scene)) = (self.sketch.stay, self.start, &self.scene) else { return false };
        let made = if self.still { 0. } else { scene.end() };
        start.elapsed() >= stay.saturating_add(Duration::from_secs_f32(made))
    }

    fn boxes(&self) -> Vec<Edges> {
        let Some(scene) = &self.scene else { return Vec::new() };
        let middle = self.spot.middle();
        scene.pieces.iter().filter_map(|p| if let What::Words(w) = &p.what { Some(moved(w.area(), middle)) } else { None }).collect()
    }

    fn needs_layout(&self) -> bool {
        let Some(scene) = &self.scene else { return true };
        let (x, y) = self.spot.middle();
        if self.spot.resized(&scene.spot) {
            return true;
        }
        if (x, y) == scene.spot.middle() {
            return false;
        }
        scene.cut
            || !within(moved(scene.area, (x, y)), scene.room.screen)
            || !inside(scene.room.screen, x, y)
    }

    fn lay_out(&mut self, taken: &[Edges]) {
        let (x, y) = self.spot.middle();
        let room = match &self.scene {
            Some(scene) if inside(scene.room.screen, x, y) => scene.room,
            _ => Room::at(x, y),
        };
        if let Some(scene) = &self.scene {
            self.kept = places(scene, &self.sketch.marks, &self.sketch.marks);
        }
        let grow = ((self.spot.w * self.spot.h) / (self.first.w * self.first.h).max(1.)).max(0.).sqrt().clamp(0.3, 4.);
        let mut scene = Scene::new(&self.sketch.marks, self.spot, room, grow, &self.from, &self.kept, taken);
        // The dot keeps its pace when the target changes size under it.
        if let Some(old) = &self.scene {
            for (new, old) in scene.pieces.iter_mut().zip(&old.pieces) {
                (new.start, new.time) = (old.start, old.time);
            }
        }
        self.scene = Some(scene);
        self.base = None;
        self.drawn = None;
    }

    /// Draws again only if something changed, and otherwise only moves the picture.
    fn refresh(&mut self) {
        if !self.seen {
            self.hide();
            return;
        }
        if self.start.is_none() {
            self.start = Some(Instant::now());
        }
        let time = self.time();
        let Some(scene) = &self.scene else { return };
        let stage = scene.stage(time);
        let redraw = self.drawn.as_ref() != Some(&stage);
        if redraw {
            self.picture = scene.draw(&stage, &mut self.base);
            self.drawn = Some(stage);
        }
        let (x, y) = self.spot.middle();
        let at = (x + scene.area.0, y + scene.area.1);
        let Some(picture) = &self.picture else {
            self.hide();
            return;
        };
        if redraw || at != self.at || !self.visible {
            self.panel.present_scaled(at.0, at.1, picture, scene.room.dots, 1.);
            self.at = at;
        }
        if !self.visible {
            self.panel.raise();
            self.panel.set_visible(true);
            self.visible = true;
        }
    }

    fn hide(&mut self) {
        if self.visible {
            self.panel.set_visible(false);
            self.visible = false;
        }
    }
}

enum Track {
    /// `shown` is false for a sketch that waits for its target to be found.
    Start { id: u64, at: Edges, found_in: Option<Arc<Gray>>, shown: bool },
    Stop(u64),
}

/// Between two looks at a target that moves, and at one that is still.
const MOVING: Duration = Duration::from_millis(33);
const STILL: Duration = Duration::from_millis(125);
/// How long a target may be unclear before its sketch is hidden, and before it is looked for everywhere.
const UNCLEAR: Duration = Duration::from_millis(150);
const MISSING: Duration = Duration::from_secs(1);
const SEARCH: Duration = Duration::from_millis(400);
const GIVE_UP: Duration = Duration::from_secs(60);

fn follow(rx: mpsc::Receiver<Track>, news: mpsc::Sender<Command>) {
    let mut tails: Vec<Tail> = Vec::new();
    loop {
        let first = if let Some(next) = tails.iter().map(|t| t.next).min() {
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(track) => Some(track),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(track) => Some(track),
                Err(_) => return,
            }
        };
        let mut next = first;
        while let Some(track) = next {
            match track {
                Track::Start { id, at, found_in, shown } => tails.push(Tail::new(id, at, found_in, shown)),
                Track::Stop(id) => tails.retain(|t| t.id != id),
            }
            next = rx.try_recv().ok();
        }
        let now = Instant::now();
        // Sketches on the same thing share one picture.
        let mut pictures = Vec::new();
        tails.retain_mut(|t| t.next > now || t.look(&mut pictures, &news));
    }
}

/// One target being followed.
struct Tail {
    id: u64,
    last: Edges,
    tracker: Option<Tracker>,
    found_in: Option<Arc<Gray>>,
    shown: bool,
    next: Instant,
    moved: Instant,
    /// When it was last surely there.
    sure: Instant,
    lost: Option<Instant>,
}

impl Tail {
    fn new(id: u64, at: Edges, found_in: Option<Arc<Gray>>, shown: bool) -> Self {
        let now = Instant::now();
        Self { id, last: at, tracker: None, found_in, shown, next: now, moved: now, sure: now, lost: None }
    }

    /// Looks at the target once. False when there is nothing left to follow.
    fn look(&mut self, pictures: &mut Vec<Gray>, news: &mpsc::Sender<Command>) -> bool {
        let start = Instant::now();
        let (x, y) = Spot::of(self.last).middle();
        let screen = monitor_at(x, y).unwrap_or(self.last);
        let Some(tracker) = &mut self.tracker else {
            let (l, t, r, b) = self.last;
            self.tracker = match self.found_in.take() {
                Some(old) => Tracker::new(&old, self.last),
                None => {
                    let around = shared((l - (r - l), t - (b - t), r + (r - l), b + (b - t)), screen);
                    picture_of(around, pictures).and_then(|p| Tracker::new(p, (l, t, r, b)))
                }
            };
            self.sure = Instant::now();
            // The next look follows at once.
            return self.tracker.is_some() || {
                self.tell(news, News::Fixed);
                false
            };
        };
        let seen = if self.lost.is_some() {
            picture_of(screen, pictures).map_or(Seen::Lost, |p| tracker.refind(p))
        } else {
            let area = shared(tracker.look_in(screen), screen);
            picture_of(area, pictures).map_or(Seen::Unsure, |p| tracker.step(p))
        };
        let wait = match seen {
            Seen::At { x, y, w, h } => {
                let spot = Spot { x: x + w / 2., y: y + h / 2., w, h };
                let before = Spot::of(self.last);
                if far((spot.x, spot.y), (before.x, before.y)) > 1.5 || (w - before.w).abs() > before.w * 0.02 {
                    self.moved = start;
                    // Kept while still, so that a slow drift counts as movement in the end.
                    self.last = spot.edges();
                }
                (self.sure, self.lost, self.shown) = (start, None, true);
                if !self.tell(news, News::At(spot)) {
                    return false;
                }
                if start.duration_since(self.moved) < Duration::from_millis(500) { MOVING } else { STILL }
            }
            Seen::Unsure if self.lost.is_none() && start.duration_since(self.sure) < MISSING => {
                if start.duration_since(self.sure) >= UNCLEAR {
                    self.conceal(news);
                }
                MOVING
            }
            Seen::Unsure | Seen::Lost => {
                self.conceal(news);
                let first = self.lost.is_none();
                let since = *self.lost.get_or_insert(start);
                if start.duration_since(since) > GIVE_UP {
                    self.tell(news, News::Gone);
                    return false;
                }
                if first { Duration::ZERO } else { SEARCH }
            }
        };
        // A slow computer still gets a pause.
        self.next = (start + wait).max(Instant::now() + Duration::from_millis(4));
        true
    }

    fn conceal(&mut self, news: &mpsc::Sender<Command>) {
        if std::mem::replace(&mut self.shown, false) {
            self.tell(news, News::Hidden);
        }
    }

    fn tell(&self, news: &mpsc::Sender<Command>, what: News) -> bool {
        news.send(Command::Target(self.id, what)).is_ok()
    }
}

/// A fresh picture of part of the screen without our own drawings, or one taken a moment ago that
/// shows it too and is not much bigger.
fn picture_of(area: Edges, pictures: &mut Vec<Gray>) -> Option<&Gray> {
    let (w, h) = (area.2 - area.0, area.3 - area.1);
    if w < 4 || h < 4 {
        return None;
    }
    let size = |a: Edges| i64::from(a.2 - a.0) * i64::from(a.3 - a.1);
    let ready = pictures.iter().position(|p| within(area, p.area) && size(p.area) <= size(area) * 2);
    let at = match ready {
        Some(at) => at,
        None => {
            let bgra = capture_without(Some(TITLE), (area.0, area.1, w, h), w, h).ok()?;
            pictures.push(Gray::from_bgra(&bgra, w as usize, h as usize, area)?);
            pictures.len() - 1
        }
    };
    pictures.get(at)
}

/// Saves a picture of a half-written note and a drawn curve.
pub fn preview(path: &str) -> Result<()> {
    let picture = sample().ok_or_else(|| anyhow!("No sketch"))?;
    picture.save_png(path)?;
    Ok(())
}

fn sample() -> Option<Pixmap> {
    let room = Room { screen: (0, 0, 900, 520), unit: 1., text: 1., dots: 1. };
    let mut page = Pixmap::new(900, 520)?;
    page.fill(Color::from_rgba8(236, 238, 243, 255));
    let mut put = |marks: &[Mark], at: Edges, time: f32| -> Option<()> {
        let scene = Scene::new(marks, Spot::of(at), room, 1., &[], &[], &[]);
        let picture = scene.draw(&scene.stage(time), &mut None)?;
        let (x, y) = scene.spot.middle();
        let paint = tiny_skia::PixmapPaint::default();
        page.draw_pixmap(x + scene.area.0, y + scene.area.1, picture.as_ref(), &paint, Transform::identity(), None);
        Some(())
    };
    let curl = vec![
        (0.5, 0.45), (0.38, 0.3), (0.2, 0.42), (0.05, 0.3), (0.0, 0.1), (0.04, 0.55), (0.25, 0.8), (0.5, 0.6),
        (0.75, 0.8), (0.96, 0.55), (1.0, 0.1), (0.95, 0.3), (0.8, 0.42), (0.62, 0.3), (0.5, 0.45),
    ];
    put(&[Mark::Stroke { points: curl, color: (40, 26, 20), width: 4., filled: true }], (90, 200, 370, 300), f32::INFINITY)?;
    let words = |text: &str, place, plain| Mark::Write { text: text.into(), place, color: None, size: 18., plain };
    put(&[words("This part turns the wheel, and the wheel turns the belt", Place::Right, false)], (480, 200, 560, 260), 0.85)?;
    put(&[words("2 - 1", Place::Below, true)], (480, 340, 560, 380), f32::INFINITY)?;
    Some(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room { screen: (0, 0, 1280, 720), unit: 1., text: 1., dots: 1. };

    fn write(text: &str, place: Place) -> Mark {
        Mark::Write { text: text.into(), place, color: None, size: 17., plain: false }
    }

    fn scene(marks: &[Mark], from: &[f32]) -> Scene {
        Scene::new(marks, Spot::of((500, 300, 700, 400)), ROOM, 1., from, &[], &[])
    }

    #[test]
    fn rows_are_short_and_count_every_letter() {
        let text = tidy("  This part   turns the wheel,\n\n and averyverylongwordthatdoesnotfit turns it ");
        let rows = wrap(&text, |row| row.chars().count() <= 14);
        let letters: Vec<char> = text.chars().collect();
        for row in &rows {
            let own: Vec<char> = row.text.chars().collect();
            assert!(own.len() <= 14 && !own.is_empty());
            assert_eq!(own, letters[row.start..row.start + own.len()], "{row:?}");
        }
        assert_eq!(rows[0].text, "This part");
        let last = rows.last().unwrap();
        assert_eq!(last.start + last.text.chars().count(), letters.len());
        assert_eq!(tidy(" \n "), "");
    }

    #[test]
    fn letters_come_after_the_dot_at_a_steady_pace() {
        assert_eq!((letters_at(0., 0, 70), letters_at(LEAD, 0, 70)), (0, 0));
        let second = letters_at(LEAD + 1., 0, 70);
        assert!((57..=58).contains(&second), "{second}");
        assert_eq!((letters_at(9., 0, 70), letters_at(0., 12, 70)), (70, 12));
    }

    #[test]
    fn the_box_grows_and_the_dot_goes_last() {
        let scene = scene(&[write("This part turns the wheel, and the wheel turns the belt", Place::Right)], &[]);
        let What::Words(words) = &scene.pieces[0].what else { panic!() };
        assert!(words.rows.len() >= 2);
        let mut before = (0., 0.);
        for letters in 0..=words.letters {
            let open = words.open(letters);
            assert!(open.0 >= before.0 && open.1 >= before.1, "{letters}: {open:?} after {before:?}");
            let (x, _) = words.dot(letters);
            assert!(x - words.left as f32 + DOT <= open.0, "the dot is in the box at {letters}");
            before = open;
        }
        assert_eq!(before, (words.width, words.height));
        let end = scene.end();
        assert!(scene.stage(0.05).dot.is_some() && scene.stage(end + 0.8).dot.is_some());
        assert!(scene.stage(end + LINGER + 0.01).dot.is_none() && scene.stage(f32::INFINITY).dot.is_none());
        // Nothing is drawn again while the dot waits.
        assert_eq!(scene.stage(end + 0.3), scene.stage(end + 0.6));
    }

    #[test]
    fn changed_text_is_written_from_the_first_difference() {
        assert_eq!((common_prefix("Score 1 - 0", "Score 1 - 1"), common_prefix("", "a"), common_prefix("é1", "é2")), (10, 0, 1));
        let (old, new) = ([write("Score 1 - 0", Place::Above)], [write("Score 1 - 1", Place::Above)]);
        let from = carried(&old, &[11.], &new);
        assert_eq!(from, [10.]);
        let changed = scene(&new, &from);
        assert_eq!(changed.stage(0.).progress, [10.]);
        assert!(changed.end() < 0.3);
        let same = scene(&old, &carried(&old, &[11.], &old));
        assert!(same.end() == 0. && same.stage(0.).dot.is_none(), "nothing to write");
        assert_eq!(carried(&old, &[4.], &new), [4.], "only what was written");
    }

    #[test]
    fn a_line_is_smooth_and_drawn_bit_by_bit() {
        let points = [(0., 0.), (100., 50.), (200., 0.)];
        let path = smooth(&points);
        assert!(path.len() > 20 && points.iter().all(|p| path.iter().any(|q| far(*p, *q) < 0.01)));
        assert!(path.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
        let half = part_of(&path, 0.5);
        assert!((length(&half) - length(&path) / 2.).abs() < 0.5);
        assert!(far(*half.last().unwrap(), (100., 50.)) < 2.);
        assert_eq!((part_of(&path, 1.).len(), smooth(&[(3., 3.)]).len()), (path.len(), 1));
        assert_eq!(part_of(&path, 0.).last(), Some(&(0., 0.)));
    }

    #[test]
    fn marks_are_made_one_after_another() {
        let line = |y: f32| Mark::Stroke { points: vec![(0., y), (1., y)], color: (200, 0, 0), width: 4., filled: false };
        let scene = scene(&[line(0.2), line(0.8), write("Hat", Place::Above)], &[]);
        let [a, b, c] = &scene.pieces[..] else { panic!() };
        assert!(a.start == 0. && b.start >= a.time && c.start >= b.start + b.time - 0.001);
        let drawing = a.time + b.time;
        assert!((STROKE_TIME.0 - 0.001..=STROKE_TIME.1 + 0.001).contains(&drawing));
        let stage = scene.stage(a.time * 0.5);
        assert!(stage.progress[0] > 0. && stage.progress[0] < 1. && stage.progress[1] == 0.);
        let ink = |time: f32| scene.draw(&scene.stage(time), &mut None).unwrap().pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(ink(a.time * 0.3) < ink(drawing) && ink(drawing) < ink(f32::INFINITY));
        // The kept picture gives the same result as a new one.
        let mut base = None;
        for time in [0.05, a.time * 1.1, drawing + 0.1] {
            scene.draw(&scene.stage(time), &mut base);
        }
        let end = scene.stage(f32::INFINITY);
        assert_eq!(scene.draw(&end, &mut base).unwrap().data(), scene.draw(&end, &mut None).unwrap().data());
    }

    #[test]
    fn a_shape_is_filled_when_its_outline_is_done() {
        let ring = vec![(0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8), (0.2, 0.2)];
        let scene = scene(&[Mark::Stroke { points: ring, color: (10, 200, 10), width: 3., filled: true }], &[]);
        let middle = |time: f32| {
            let picture = scene.draw(&scene.stage(time), &mut None).unwrap();
            picture.pixel((-scene.area.0) as u32, (-scene.area.1) as u32).unwrap().alpha()
        };
        assert_eq!((middle(scene.end() * 0.9), middle(f32::INFINITY)), (0, 255));
    }

    #[test]
    fn a_box_stays_on_the_screen_and_off_its_target() {
        let screen = (0, 0, 1280, 720);
        for target in [(0, 0, 60, 40), (1200, 680, 1280, 720), (600, 300, 700, 400), (0, 200, 1280, 400)] {
            for wanted in [Place::Above, Place::Below, Place::Left, Place::Right] {
                let (side, x, y) = choose_box(&sides(wanted), target, (200, 60), screen, 12, &[]);
                let own = (x, y, x + 200, y + 60);
                assert!(within(own, screen) && !overlap(own, target), "{wanted:?} of {target:?}: {side:?} {own:?}");
            }
        }
        assert_eq!(choose_box(&sides(Place::Above), (600, 10, 700, 50), (200, 60), screen, 12, &[]).0, Place::Below);
        assert_eq!(choose_box(&sides(Place::Inside), (600, 300, 700, 400), (40, 20), screen, 12, &[]), (Place::Inside, 630, 340));
        // The target fills the screen.
        let (_, x, y) = choose_box(&sides(Place::Above), screen, (200, 60), screen, 12, &[]);
        assert!(within((x, y, x + 200, y + 60), screen));
    }

    #[test]
    fn boxes_keep_clear_of_each_other() {
        let screen = (0, 0, 1280, 720);
        let target = (600, 300, 700, 400);
        let mut taken: Vec<Edges> = Vec::new();
        for _ in 0..6 {
            let (_, x, y) = choose_box(&sides(Place::Above), target, (200, 60), screen, 12, &taken);
            let own = (x, y, x + 200, y + 60);
            assert!(!overlap(own, target) && !taken.iter().any(|t| overlap(own, *t)), "{own:?} in {taken:?}");
            taken.push(own);
        }
    }

    #[test]
    fn a_changed_score_does_not_shake_its_box() {
        let target = Spot::of((500, 300, 700, 400));
        let place = |text: &str, kept: Kept| {
            let mut words = lay_words(text, 17., false, WHITE, &ROOM);
            place_words(&mut words, Place::Above, target, &ROOM, kept, &[]);
            words
        };
        let before = place("Home 1 - 0", None);
        let after = place("Home 11 - 0", Some((before.side, before.left, before.top)));
        assert_eq!((after.left, after.top), (before.left, before.top));
    }

    #[test]
    fn the_filter_calms_shaking_and_keeps_up() {
        let mut calm = OneEuro::new(100.);
        let shaken: Vec<f32> = (0..60).map(|i| calm.next(if i % 2 == 0 { 101. } else { 99. }, 0.033)).collect();
        assert!(shaken[20..].iter().all(|v| (v - 100.).abs() < 0.7));
        let mut quick = OneEuro::new(0.);
        let mut last = 0.;
        for i in 1..=30 {
            last = quick.next(i as f32 * 30., 0.033);
        }
        assert!(900. - last < 30., "less than one step behind: {last}");
        for _ in 0..60 {
            last = quick.next(900., 0.033);
        }
        assert!((last - 900.).abs() < 1.);
    }

    #[test]
    fn what_cannot_be_drawn_is_left_out() {
        let sketch = |at, marks| Sketch { name: "a".into(), at, follow: false, marks, stay: None, found_in: None };
        assert!(tidy_sketch(sketch((5, 5, 5, 9), vec![write("Hi", Place::Above)])).is_none());
        let empty = Mark::Stroke { points: vec![(f32::NAN, 0.)], color: WHITE, width: 3., filled: false };
        assert!(tidy_sketch(sketch((0, 0, 9, 9), vec![empty.clone(), write(" ", Place::Above)])).is_none());
        assert_eq!(tidy_sketch(sketch((0, 0, 9, 9), vec![empty, write("Hi", Place::Above)])).unwrap().marks.len(), 1);
        assert!(!is_shown("never drawn"));
    }

    #[test]
    fn a_sample_is_drawn() {
        let picture = sample().unwrap();
        assert!(picture.pixels().iter().filter(|p| p.red() < 20 && p.green() < 20).count() > 2000);
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            picture.save_png(std::path::Path::new(&dir).join("sketch.png")).unwrap();
        }
    }
}
