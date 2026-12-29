//! Short notes written beside things on the screen, one after another, each with an arrow to its item.
//! The caller only says which item and which words. This finds the space, draws, follows the items when
//! the page scrolls, and tidies up.
use crate::panel::{animations_on, escape_down, left_pressed, monitor_at, pump_messages, unit_at, Panel};
use crate::placement::{block, link, Bounds, ScreenMap, CELL, NOTCH};
use crate::screenshot::capture_without;
use crate::typography::{draw_text, draw_text_at, fit, inter, measure_text};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

const TITLE: &str = "BUA Dive Note";
/// More than this on the screen at once is harder to read than a short answer.
pub const MAX_NOTES: usize = 5;
/// The most words that fit in one note.
pub const MAX_NOTE_WORDS: usize = 16;
const DARK: (u8, u8, u8) = (16, 24, 26);
/// Space for the number in front of the words.
const INDENT: f32 = 16.;
const SIZE: f32 = 15.;
const LINE: f32 = 20.;
const WIDTH: f32 = 220.;
const MAX_LINES: usize = 5;
const PAD: (f32, f32) = (12., 9.);
/// Space around an item, inside its outline.
const RING: f32 = 5.;
/// An item this close to its note needs no arrow.
const NEAR: f32 = 24.;
/// Milliseconds to write one letter, and the shortest time for one note.
const LETTER: f32 = 6.7;
const SHORTEST: f32 = 330.;
/// Letters that are still fading in behind the pointer, like wet ink.
const WET: f32 = 6.;
/// How far up and down a scrolled item is looked for.
const REACH: f32 = 520.;
const STAYS: Duration = Duration::from_secs(90);
const CHECK: Duration = Duration::from_millis(200);
/// While a page is scrolling.
const CHASE: Duration = Duration::from_millis(30);
/// The most words written on top of their items at once, such as a translated menu.
pub const MAX_OVER: usize = 14;

/// `target` is the left, top, right and bottom of the item on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub target: (i32, i32, i32, i32),
    pub text: String,
    /// Written on top of the item instead of beside it, for a translation or a correction.
    pub over: bool,
}

enum Command {
    Show(Vec<Note>, bool),
    Clear,
}

static SENDER: OnceLock<mpsc::Sender<Command>> = OnceLock::new();
/// Where notes are now, so that a written answer keeps clear of them.
static AREAS: Mutex<Vec<Bounds>> = Mutex::new(Vec::new());

pub(crate) fn areas() -> Vec<Bounds> {
    AREAS.lock().clone()
}

/// Writes notes beside their items. Returns how many will be shown. Esc removes them, and a note goes
/// by itself when its item scrolls away or changes.
pub fn show_notes(mut notes: Vec<Note>, append: bool) -> Result<usize> {
    notes.retain(|n| !n.text.trim().is_empty() && n.target.2 > n.target.0 && n.target.3 > n.target.1);
    let (mut beside, mut over) = (0, 0);
    notes.retain(|n| {
        let (count, most) = if n.over { (&mut over, MAX_OVER) } else { (&mut beside, MAX_NOTES) };
        *count += 1;
        *count <= most
    });
    if notes.is_empty() {
        return Err(anyhow!("A note needs a visible item and a few words"));
    }
    let count = notes.len();
    if SENDER.get().is_none() {
        let (tx, rx) = mpsc::channel();
        if SENDER.set(tx).is_ok() {
            std::thread::Builder::new().name("buadive-notes".into()).spawn(move || run(rx))?;
        }
    }
    SENDER
        .get()
        .and_then(|tx| tx.send(Command::Show(notes, append)).ok())
        .ok_or_else(|| anyhow!("Notes could not start"))?;
    Ok(count)
}

pub fn clear_notes() {
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Command::Clear);
    }
}

fn run(rx: mpsc::Receiver<Command>) {
    let mut shown: Vec<Shown> = Vec::new();
    // Notes to write, with their number if there are several.
    let mut waiting: VecDeque<(Note, Option<usize>)> = VecDeque::new();
    let mut screen: Option<Screen> = None;
    let mut checked = Instant::now();
    let mut moved: Option<Instant> = None;
    let mut writing = false;
    loop {
        pump_messages();
        let chasing = moved.is_some_and(|at| at.elapsed() < Duration::from_millis(500));
        let wait = if writing { 12 } else if !waiting.is_empty() { 1 } else if shown.is_empty() { 150 } else if chasing { 15 } else { 50 };
        let mut changed = false;
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Command::Show(notes, append)) => {
                if !append {
                    shown.clear();
                    waiting.clear();
                }
                let several = !append && notes.iter().filter(|n| !n.over).count() > 1;
                waiting.extend(notes.into_iter().enumerate().map(|(i, n)| {
                    let number = (several && !n.over).then_some(i + 1);
                    (n, number)
                }));
                screen = None;
                changed = true;
            }
            Ok(Command::Clear) => {
                shown.clear();
                waiting.clear();
                changed = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if (!shown.is_empty() || !waiting.is_empty()) && !crate::input::is_synthetic_escape_active() && escape_down() {
            shown.clear();
            waiting.clear();
            changed = true;
        }
        if shown.iter().all(|s| s.written) && let Some((note, number)) = waiting.pop_front() {
            while !note.over && shown.iter().filter(|s| !s.layout.over).count() >= MAX_NOTES {
                if let Some(oldest) = shown.iter().position(|s| !s.layout.over) {
                    shown.remove(oldest);
                }
            }
            let (x, y) = middle(note.target);
            if !screen.as_ref().is_some_and(|s| inside(s.bounds, x, y)) {
                screen = Screen::look(x, y);
            }
            let others: Vec<Bounds> = shown.iter().flat_map(|s| [s.area(), s.item()]).collect();
            if let Some(screen) = &screen
                && let Some(layout) = Layout::new(&note, number, screen, &others)
                && let Some(new) = Shown::new(layout, screen.bounds)
            {
                shown.push(new);
                changed = true;
            }
        }
        for note in shown.iter_mut().filter(|s| !s.written) {
            note.write();
        }
        // A note has done its work once the user clicked what it points at.
        if !shown.is_empty() && left_pressed()
            && let Some((x, y)) = crate::input::cursor_pos()
            && let Some(hit) = shown.iter().position(|s| s.written && !s.layout.over && inside(s.item(), x, y))
        {
            shown.remove(hit);
            CLICKS.fetch_add(1, Ordering::Relaxed);
            changed = true;
        }
        let now_writing = shown.iter().any(|s| !s.written);
        if writing && !now_writing && waiting.is_empty() {
            crate::overlay::pen_done();
        }
        writing = now_writing;
        let before = shown.len();
        if checked.elapsed() >= if chasing { CHASE } else { CHECK } {
            checked = Instant::now();
            shown.retain_mut(|s| match s.follow() {
                Item::Same => true,
                Item::Moved => {
                    moved = Some(Instant::now());
                    changed = true;
                    true
                }
                Item::Gone => false,
            });
        }
        shown.retain(|s| s.since.elapsed() < STAYS);
        if changed || shown.len() != before {
            *AREAS.lock() = shown.iter().map(Shown::area).collect();
        }
    }
}

/// Clicks by the user on items that have a note.
static CLICKS: AtomicU64 = AtomicU64::new(0);

/// Waits until the user clicks an item that has a note, for "let me do it, guide me". False if time
/// ran out or the job was stopped.
pub fn wait_for_note_click(most: Duration, stopped: impl Fn() -> bool) -> bool {
    let (before, start) = (CLICKS.load(Ordering::Relaxed), Instant::now());
    while start.elapsed() < most {
        if CLICKS.load(Ordering::Relaxed) != before {
            return true;
        }
        if stopped() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}

fn middle((l, t, r, b): Bounds) -> (i32, i32) {
    ((l + r) / 2, (t + b) / 2)
}

fn inside((l, t, r, b): Bounds, x: i32, y: i32) -> bool {
    x >= l && x < r && y >= t && y < b
}

/// One monitor, and what is on it.
struct Screen {
    bounds: Bounds,
    /// Pixels per unit of size, so that notes follow the user's screen scaling.
    unit: f32,
    map: ScreenMap,
}

impl Screen {
    fn look(x: i32, y: i32) -> Option<Self> {
        let bounds = monitor_at(x, y)?;
        let (left, top, right, bottom) = bounds;
        let unit = unit_at(x, y);
        let (cols, rows) = ((right - left) / CELL, (bottom - top) / CELL);
        if cols <= 0 || rows <= 0 {
            return None;
        }
        // Without a picture every place looks free, so a note still appears near its item.
        let mut bgra = capture_without(Some(TITLE), (left, top, right - left, bottom - top), cols, rows)
            .unwrap_or_else(|_| vec![128; (cols * rows * 4) as usize]);
        let mut busy: Vec<Bounds> = crate::caption::area().into_iter().chain(crate::bubble::bubble_area()).collect();
        // The notch, which is left out of captures.
        let (centre, half) = ((left + right) / 2, (260. * unit) as i32);
        busy.push((centre - half, top, centre + half, top + (NOTCH as f32 * unit) as i32));
        if let Some((x, y)) = crate::input::cursor_pos() {
            busy.push((x - 12, y - 12, x + 30, y + 36));
        }
        for area in busy {
            block(&mut bgra, cols as usize, rows as usize, to_cells(area, bounds));
        }
        Some(Self { bounds, unit, map: ScreenMap::new(&bgra, cols as usize, rows as usize)? })
    }
}

fn to_cells((l, t, r, b): Bounds, screen: Bounds) -> Bounds {
    ((l - screen.0) / CELL, (t - screen.1) / CELL, (r - screen.0) / CELL, (b - screen.1) / CELL)
}

fn wrap(text: &str) -> Vec<String> {
    let font = inter(true);
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word = fit(word, SIZE, font, WIDTH);
        if let Some(last) = lines.last_mut() {
            let longer = format!("{last} {word}");
            if measure_text(&longer, SIZE, font) <= WIDTH {
                *last = longer;
                continue;
            }
        }
        lines.push(word);
    }
    lines.truncate(MAX_LINES);
    lines
}

/// Everything about a note that does not change while it is written.
struct Layout {
    lines: Vec<String>,
    body: Bounds,
    /// The item with a little space around it.
    target: Bounds,
    /// From the note to its item.
    link: ((i32, i32), (i32, i32)),
    /// A close note gets a small point, like a speech bubble, instead of an arrow.
    close: bool,
    /// Covers its item instead of sitting beside it.
    over: bool,
    number: Option<usize>,
    /// Size of the letters, before screen scaling.
    size: f32,
    unit: f32,
}

impl Layout {
    fn new(note: &Note, number: Option<usize>, screen: &Screen, others: &[Bounds]) -> Option<Self> {
        if note.over {
            return Self::on_top(note, screen);
        }
        let lines = wrap(&note.text);
        let unit = screen.unit;
        let widest = lines.iter().map(|l| measure_text(l, SIZE, inter(true))).fold(0., f32::max);
        if widest == 0. {
            return None;
        }
        let indent = if number.is_some() { INDENT } else { 0. };
        let w = ((widest + indent + PAD.0 * 2. + 2.) * unit).ceil() as i32;
        let h = ((lines.len() as f32 * LINE + PAD.1 * 2.) * unit).ceil() as i32;
        let ring = (RING * unit) as i32;
        let (l, t, r, b) = note.target;
        // Only the part of the item that is on this screen.
        let (sl, st, sr, sb) = screen.bounds;
        let target = ((l - ring).max(sl), (t - ring).max(st), (r + ring).min(sr), (b + ring).min(sb));
        if target.2 <= target.0 || target.3 <= target.1 {
            return None;
        }
        let taken: Vec<Bounds> = others.iter().map(|o| to_cells(*o, screen.bounds)).collect();
        let aim = to_cells(target, screen.bounds);
        let (cols, rows) = ((w / CELL + 1) as usize, (h / CELL + 1) as usize);
        // An item as big as the screen leaves no space beside it, so its note goes inside.
        let (cx, cy) = middle(aim);
        let spot = screen.map.near(aim, cols, rows, &taken)
            .or_else(|| screen.map.near((cx, cy, cx + 1, cy + 1), cols, rows, &taken))?;
        let (x, y) = (sl + spot.x as i32 * CELL, st + spot.y as i32 * CELL);
        let body = (x, y, x + w, y + h);
        let (from, to) = link(body, target);
        let far = ((to.0 - from.0) as f32).hypot((to.1 - from.1) as f32);
        Some(Self { lines, body, target, link: (from, to), close: far <= NEAR * unit, over: false, number, size: SIZE, unit })
    }

    /// Words that take the place of the item's own.
    fn on_top(note: &Note, screen: &Screen) -> Option<Self> {
        let unit = screen.unit;
        let text = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (sl, st, sr, sb) = screen.bounds;
        let edge = (3. * unit) as i32;
        let (l, t, r, b) = note.target;
        let mut body = ((l - edge).max(sl), (t - edge / 2).max(st), (r + edge).min(sr), (b + edge / 2).min(sb));
        if text.is_empty() || body.2 <= body.0 || body.3 <= body.1 {
            return None;
        }
        let height = (body.3 - body.1) as f32 / unit;
        let size = (height * 0.62).clamp(11., 20.);
        let room = (sr - body.0) as f32 / unit - 16.;
        let text = fit(&text, size, inter(true), room);
        let needed = ((measure_text(&text, size, inter(true)) + 16.) * unit).ceil() as i32;
        body.2 = body.2.max(body.0 + needed).min(sr);
        let point = middle(body);
        Some(Self { lines: vec![text], body, target: body, link: (point, point), close: true, over: true, number: None, size, unit })
    }

    /// Milliseconds to write it.
    fn length(&self) -> f32 {
        let letters: usize = self.lines.iter().map(|l| l.chars().count()).sum();
        if self.over { 210. } else { (40. + (letters as f32 + WET) * LETTER).max(SHORTEST) }
    }

    /// Where the pointer writes at this time.
    fn pen(&self, time: f32) -> (i32, i32) {
        let unit = self.unit;
        if self.over {
            let part = step(time, 0., 200.);
            let end = self.body.0 as f32 + (self.body.2 - self.body.0) as f32 * part;
            return (end as i32, (self.body.1 + self.body.3) / 2);
        }
        let mut left = self.written(time);
        for (i, line) in self.lines.iter().enumerate() {
            let count = line.chars().count();
            if left <= count || i + 1 == self.lines.len() {
                let part: String = line.chars().take(left).collect();
                let indent = if self.number.is_some() { INDENT } else { 0. };
                let x = self.body.0 as f32 + (PAD.0 + indent + measure_text(&part, SIZE, inter(true)) + 6.) * unit;
                let y = self.body.1 as f32 + (PAD.1 + i as f32 * LINE + 10.) * unit;
                return (x as i32, y as i32);
            }
            left -= count;
        }
        (self.body.0, self.body.1)
    }

    /// Letters on show at this time.
    fn written(&self, time: f32) -> usize {
        ((time - 40.) / LETTER).max(0.) as usize
    }

    fn draw_on_top(&self, time: f32) -> Option<(i32, i32, Pixmap)> {
        let (w, h) = ((self.body.2 - self.body.0) as f32, (self.body.3 - self.body.1) as f32);
        let mut pixmap = Pixmap::new(w.max(1.) as u32, h.max(1.) as u32)?;
        // It uncovers from the left, as if written.
        let wide = (w * step(time, 0., 200.)).max(1.);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(Color::from_rgba8(DARK.0, DARK.1, DARK.2, 250));
        let path = crate::annotate::rounded_rect(0., 0., w, h, (6. * self.unit).min(h / 3.))?;
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        let baseline = (h / 2. + self.size * 0.36 * self.unit) as i32;
        draw_text(&mut pixmap, inter(true)?, &self.lines[0], self.size * self.unit, (8. * self.unit) as i32, baseline, (252, 250, 252));
        if wide < w {
            let hidden = tiny_skia::Rect::from_ltrb(wide, 0., w, h)?;
            let clear = Paint { blend_mode: tiny_skia::BlendMode::Clear, ..Paint::default() };
            pixmap.fill_rect(hidden, &clear, Transform::identity(), None);
        }
        Some((self.body.0, self.body.1, pixmap))
    }

    /// The note `time` milliseconds after it started, with the position of its top left corner.
    fn draw(&self, time: f32) -> Option<(i32, i32, Pixmap)> {
        if self.over {
            return self.draw_on_top(time);
        }
        let unit = self.unit;
        // The arrow bends to one side, so a long one needs more space.
        let ((ax, ay), (bx, by)) = self.link;
        let margin = (10. * unit) as i32 + (((bx - ax) as f32).hypot((by - ay) as f32) * 0.09) as i32;
        let left = self.body.0.min(self.target.0) - margin;
        let top = self.body.1.min(self.target.1) - margin;
        let right = self.body.2.max(self.target.2) + margin;
        let bottom = self.body.3.max(self.target.3) + margin;
        let mut pixmap = Pixmap::new((right - left).max(1) as u32, (bottom - top).max(1) as u32)?;
        let (x, y) = ((self.body.0 - left) as f32, (self.body.1 - top) as f32);
        let (w, h) = ((self.body.2 - self.body.0) as f32, (self.body.3 - self.body.1) as f32);
        let mut paint = Paint::default();
        paint.anti_alias = true;

        let boxed = step(time, 0., 90.);
        for (spread, alpha) in [(4., 14.), (2., 26.)] {
            let spread = spread * unit;
            if let Some(path) = crate::annotate::rounded_rect(x - spread, y - spread + unit, w + spread * 2., h + spread * 2., 9. * unit + spread) {
                paint.set_color(Color::from_rgba8(0, 0, 0, (alpha * boxed) as u8));
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        if let Some(path) = crate::annotate::rounded_rect(x, y, w, h, 9. * unit) {
            paint.set_color(Color::from_rgba8(DARK.0, DARK.1, DARK.2, (250. * boxed) as u8));
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }

        let mut progress = (time - 40.) / LETTER;
        if let Some(font) = inter(true) {
            let indent = if let Some(number) = self.number {
                let baseline = y + (PAD.1 + 15.) * unit;
                let faded = |v: u8| (f32::from(v) * boxed) as u8;
                if boxed > 0.3 {
                    draw_text(&mut pixmap, font, &number.to_string(), SIZE * unit, (x + PAD.0 * unit) as i32, baseline as i32, (faded(243), faded(163), faded(204)));
                }
                INDENT
            } else {
                0.
            };
            for (i, line) in self.lines.iter().enumerate() {
                let baseline = (y + (PAD.1 + i as f32 * LINE + 15.) * unit) as i32;
                let start = x + (PAD.0 + indent) * unit;
                write_line(&mut pixmap, font, line, SIZE * unit, (start, baseline), progress);
                progress -= line.chars().count() as f32;
            }
        }

        let ((x0, y0), (x1, y1)) = self.link;
        if self.close {
            let (fx, fy) = ((x0 - left) as f32, (y0 - top) as f32);
            let (dx, dy) = ((x1 - x0) as f32, (y1 - y0) as f32);
            let far = dx.hypot(dy).max(1.);
            let (ux, uy, side) = (dx / far, dy / far, 6. * unit);
            let mut point = PathBuilder::new();
            point.move_to(fx + dx * boxed, fy + dy * boxed);
            point.line_to(fx - ux * unit - uy * side, fy - uy * unit + ux * side);
            point.line_to(fx - ux * unit + uy * side, fy - uy * unit - ux * side);
            point.close();
            if let Some(path) = point.finish() {
                paint.set_color(crate::style::color((255. * boxed) as u8));
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        } else {
            let reach = step(time, 60., 220.);
            if reach > 0. {
                let a = ((x0 - left) as f32, (y0 - top) as f32);
                let b = ((x1 - left) as f32, (y1 - top) as f32);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                // A soft bend, like one drawn by hand.
                let c = ((a.0 + b.0) / 2. - dy * 0.16, (a.1 + b.1) / 2. + dx * 0.16);
                let at = |t: f32| {
                    let (u, v, w) = ((1. - t) * (1. - t), 2. * t * (1. - t), t * t);
                    (a.0 * u + c.0 * v + b.0 * w, a.1 * u + c.1 * v + b.1 * w)
                };
                let mut line = PathBuilder::new();
                line.move_to(a.0, a.1);
                for i in 1..=24 {
                    let (px, py) = at(reach * i as f32 / 24.);
                    line.line_to(px, py);
                }
                if reach > 0.85 {
                    let way = (b.1 - c.1).atan2(b.0 - c.0);
                    let tip = at(reach);
                    let wing = |turn: f32| (tip.0 - 11. * unit * (way + turn).cos(), tip.1 - 11. * unit * (way + turn).sin());
                    let (one, two) = (wing(0.5), wing(-0.5));
                    line.move_to(one.0, one.1);
                    line.line_to(tip.0, tip.1);
                    line.line_to(two.0, two.1);
                }
                if let Some(path) = line.finish() {
                    paint.set_color(crate::style::color(255));
                    let stroke = Stroke { width: 3. * unit, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }

        let ringed = step(time, 0., 110.);
        let (tl, tt) = ((self.target.0 - left) as f32, (self.target.1 - top) as f32);
        let (tw, th) = ((self.target.2 - self.target.0) as f32, (self.target.3 - self.target.1) as f32);
        if ringed > 0. && let Some(path) = crate::annotate::rounded_rect(tl, tt, tw, th, 7. * unit) {
            paint.set_color(crate::style::color((245. * ringed) as u8));
            pixmap.stroke_path(&path, &paint, &Stroke { width: 2.2 * unit, ..Stroke::default() }, Transform::identity(), None);
        }
        Some((left, top, pixmap))
    }
}

/// Goes from 0 to 1 between `start` and `start + length`, quickly at first.
fn step(time: f32, start: f32, length: f32) -> f32 {
    let t = ((time - start) / length).clamp(0., 1.);
    1. - (1. - t) * (1. - t)
}

/// Writes a line up to `progress` letters. The newest ones are still fading in.
fn write_line(pixmap: &mut Pixmap, font: &fontdue::Font, line: &str, px: f32, at: (f32, i32), progress: f32) {
    const WHITE: (u8, u8, u8) = (248, 250, 250);
    let count = line.chars().count();
    // Scripts that join their letters are written as a whole.
    if progress >= count as f32 + WET || !matches!(crate::typography::shape_visual(line), std::borrow::Cow::Borrowed(_)) {
        let opacity = (progress / WET).clamp(0., 1.);
        draw_text_at(pixmap, font, line, px, at.0, at.1, WHITE, opacity);
        return;
    }
    let mut x = at.0;
    for (i, letter) in line.chars().enumerate() {
        let opacity = ((progress - i as f32) / WET).clamp(0., 1.);
        if opacity <= 0. {
            break;
        }
        let letter = letter.to_string();
        draw_text_at(pixmap, font, &letter, px, x, at.1, WHITE, opacity);
        x += measure_text(&letter, px, Some(font));
    }
}

/// What happened to the item of a note.
enum Item {
    Same,
    Moved,
    Gone,
}

struct Shown {
    panel: Panel,
    layout: Layout,
    screen: Bounds,
    /// How far the page moved since the note was written.
    shift: i32,
    picture: Option<(i32, i32, Pixmap)>,
    since: Instant,
    visible: bool,
    written: bool,
    /// What the item looked like when the note was written.
    look: Option<Look>,
    /// The last check found something else there.
    doubt: bool,
}

impl Shown {
    fn new(layout: Layout, screen: Bounds) -> Option<Self> {
        let panel = Panel::new("BUADiveNoteClass", TITLE).ok()?;
        let look = Look::at(layout.target);
        Some(Self { panel, layout, screen, shift: 0, picture: None, since: Instant::now(), visible: false, written: false, look, doubt: false })
    }

    fn moved((l, t, r, b): Bounds, by: i32) -> Bounds {
        (l, t + by, r, b + by)
    }

    fn area(&self) -> Bounds {
        Self::moved(self.layout.body, self.shift)
    }

    fn item(&self) -> Bounds {
        Self::moved(self.layout.target, self.shift)
    }

    fn write(&mut self) {
        let length = self.layout.length();
        let time = if animations_on() { self.since.elapsed().as_secs_f32() * 1000. } else { length };
        let (x, y) = self.layout.pen(time);
        crate::overlay::pen_at(x, y + self.shift);
        self.picture = self.layout.draw(time);
        self.present();
        self.written = time >= length;
    }

    fn present(&mut self) {
        let Some((x, y, pixmap)) = &self.picture else { return };
        self.panel.present(*x, y + self.shift, pixmap, 1.);
        if !self.visible {
            self.panel.raise();
            self.panel.set_visible(true);
            self.visible = true;
        }
    }

    /// Moves the note along when its page scrolls. It goes when the item is nowhere to be seen, twice
    /// in a row so that a flicker does not count.
    fn follow(&mut self) -> Item {
        let Some(look) = &self.look else { return Item::Same };
        let item = self.item();
        let Some(now) = Look::at(item) else { return Item::Same };
        if look.difference(&now, 0) <= SAME {
            self.doubt = false;
            return Item::Same;
        }
        if let Some(by) = look.find(item, self.screen, self.layout.unit) {
            self.shift += by;
            self.doubt = false;
            let (_, t, _, b) = self.item();
            if t < self.screen.1 || b > self.screen.3 {
                return Item::Gone;
            }
            self.present();
            return Item::Moved;
        }
        // Items often light up under the pointer.
        if crate::input::cursor_pos().is_some_and(|(x, y)| inside(item, x, y)) {
            return Item::Same;
        }
        if std::mem::replace(&mut self.doubt, true) { Item::Gone } else { Item::Same }
    }
}

/// Samples across an item. Every row of pixels is kept, so a scrolled item matches exactly.
const ACROSS: usize = 40;
const MOST_ROWS: i32 = 110;
/// Average difference that still counts as the same picture.
const SAME: i32 = 12;

/// A narrow grey picture of an area.
pub(crate) struct Look {
    grey: Vec<i32>,
}

impl Look {
    pub(crate) fn at((l, t, r, b): Bounds) -> Option<Self> {
        let rows = (b - t).clamp(1, MOST_ROWS);
        let bgra = capture_without(Some(TITLE), (l, t, r - l, rows), ACROSS as i32, rows).ok()?;
        Some(Self::from(&bgra))
    }

    fn from(bgra: &[u8]) -> Self {
        Self { grey: bgra.chunks_exact(4).map(|p| (i32::from(p[0]) + 6 * i32::from(p[1]) + 3 * i32::from(p[2])) / 10).collect() }
    }

    /// Whether the same thing is still there.
    pub(crate) fn same(&self, now: &Look) -> bool {
        self.difference(now, 0) <= SAME
    }

    /// Average difference from the part of `other` that starts at `row`.
    fn difference(&self, other: &Look, row: usize) -> i32 {
        let part = other.grey.get(row * ACROSS..).unwrap_or_default();
        if part.len() < self.grey.len() || self.grey.is_empty() {
            return i32::MAX;
        }
        self.grey.iter().zip(part).map(|(a, b)| (a - b).abs()).sum::<i32>() / self.grey.len() as i32
    }

    /// Enough detail to be recognised somewhere else.
    fn distinct(&self) -> bool {
        let count = self.grey.len().max(1) as i32;
        let mean = self.grey.iter().sum::<i32>() / count;
        self.grey.iter().map(|v| (v - mean).abs()).sum::<i32>() / count >= 3
    }

    /// The row of `strip` where this picture is, nearest to `from`.
    fn row_in(&self, strip: &Look, from: usize) -> Option<usize> {
        let rows = strip.grey.len() / ACROSS;
        let own = self.grey.len() / ACROSS;
        if !self.distinct() || rows < own {
            return None;
        }
        (0..=rows - own)
            .map(|row| (self.difference(strip, row), row.abs_diff(from), row))
            .min()
            .filter(|best| best.0 <= 4)
            .map(|best| best.2)
    }

    /// How far up or down the item went.
    fn find(&self, (l, t, r, _): Bounds, screen: Bounds, unit: f32) -> Option<i32> {
        let reach = (REACH * unit) as i32;
        let own = (self.grey.len() / ACROSS) as i32;
        let (top, bottom) = ((t - reach).max(screen.1), (t + own + reach).min(screen.3));
        if bottom - top < own || !self.distinct() {
            return None;
        }
        let bgra = capture_without(Some(TITLE), (l, top, r - l, bottom - top), ACROSS as i32, bottom - top).ok()?;
        let row = self.row_in(&Self::from(&bgra), (t - top).max(0) as usize)?;
        Some(top + row as i32 - t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 1280;
    const H: i32 = 720;

    /// A page with a menu on the left and three cards, and the items to point at.
    fn page() -> (Pixmap, Vec<Bounds>) {
        let mut page = Pixmap::new(W as u32, H as u32).unwrap();
        page.fill(Color::from_rgba8(250, 250, 252, 255));
        let font = inter(true).unwrap();
        let mut items = Vec::new();
        for i in 0..6 {
            let y = 200 + i * 44;
            draw_text(&mut page, font, "Menu entry", 16., 40, y + 16, (40, 40, 50));
            items.push((36, y, 130, y + 24));
        }
        for i in 0..3 {
            let x = 420 + i * 270;
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(225, 228, 238, 255));
            let rect = tiny_skia::Rect::from_xywh(x as f32, 240., 200., 150.).unwrap();
            page.fill_rect(rect, &paint, Transform::identity(), None);
            for row in 0..6 {
                draw_text(&mut page, font, "Some words on a card", 14., x + 12, 264 + row * 22, (60, 60, 70));
            }
            items.push((x, 240, x + 200, 390));
        }
        (page, items)
    }

    fn screen(page: &Pixmap) -> Screen {
        let (cols, rows) = ((W / CELL) as usize, (H / CELL) as usize);
        let mut bgra = vec![0; cols * rows * 4];
        for y in 0..rows {
            for x in 0..cols {
                let p = page.pixels()[y * CELL as usize * W as usize + x * CELL as usize];
                bgra[(y * cols + x) * 4..][..4].copy_from_slice(&[p.blue(), p.green(), p.red(), 255]);
            }
        }
        Screen { bounds: (0, 0, W, H), unit: 1., map: ScreenMap::new(&bgra, cols, rows).unwrap() }
    }

    fn overlap(a: Bounds, b: Bounds) -> bool {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    #[test]
    fn notes_stay_near_their_items_and_cover_nothing() {
        let (mut page, items) = page();
        let screen = screen(&page);
        let words = [(1, "Start here"), (4, "Your saved work is in here"), (6, "The cheapest one, but it is slower"), (8, "Best for you")];
        let mut others: Vec<Bounds> = Vec::new();
        for (item, text) in words {
            let layout = Layout::new(&Note { target: items[item], text: text.into(), over: false }, Some(others.len() + 1), &screen, &others).unwrap();
            for other in items.iter().chain(&others) {
                assert!(!overlap(layout.body, *other), "{text} covers {other:?}: {:?}", layout.body);
            }
            let (from, to) = link(layout.body, layout.target);
            assert!((to.0 - from.0).abs().max((to.1 - from.1).abs()) < 200, "{text} is far from its item");
            assert!(from.0 == to.0 || from.1 == to.1, "{text} is off a corner of its item");
            others.push(layout.body);
            let (x, y, note) = layout.draw(layout.length()).unwrap();
            page.draw_pixmap(x, y, note.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
        }
        // A picture of the result, for people to look at.
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            page.save_png(std::path::Path::new(&dir).join("notes.png")).unwrap();
        }
    }

    #[test]
    fn a_note_is_written_in_steps() {
        let (page, items) = page();
        let layout = Layout::new(&Note { target: items[7], text: "Pick this one".into(), over: false }, None, &screen(&page), &[]).unwrap();
        let ink = |time| layout.draw(time).unwrap().2.pixels().iter().map(|p| u64::from(p.green())).sum::<u64>();
        assert_eq!(ink(0.), 0);
        assert!(ink(60.) > 0 && ink(layout.length()) > ink(100.));
        assert_eq!(ink(layout.length()), ink(5000.));
        let (from, to) = (layout.pen(40.), layout.pen(layout.length()));
        assert!(to.0 > from.0 + 40 && inside(layout.body, from.0, from.1), "the pointer moves along the words");
    }

    #[test]
    fn a_huge_item_still_gets_its_note() {
        let (page, _) = page();
        let screen = screen(&page);
        let layout = Layout::new(&Note { target: (0, 0, W, H), text: "This is the page".into(), over: false }, None, &screen, &[]).unwrap();
        assert!(layout.body.0 >= 0 && layout.body.2 <= W && layout.body.3 <= H);
        assert!(Layout::new(&Note { target: (W + 50, 10, W + 90, 40), text: "Gone".into(), over: false }, None, &screen, &[]).is_none());
    }

    #[test]
    fn long_words_and_long_notes_fit() {
        let lines = wrap("Averyveryveryveryveryveryverylongwordthatcannotfit and then some more words to fill up the note");
        assert!(lines.len() <= MAX_LINES && lines.iter().all(|l| measure_text(l, SIZE, inter(true)) <= WIDTH));
        assert!(wrap("  ").is_empty());
        assert!(show_notes(vec![Note { target: (5, 5, 5, 9), text: "Nothing".into(), over: false }], false).is_err());
    }

    #[test]
    fn a_translation_covers_its_line_and_uncovers_from_the_left() {
        let (mut page, items) = page();
        let screen = screen(&page);
        for (i, text) in ["Tomato soup", "Chicken with rice and lemon", "Grilled fish"].into_iter().enumerate() {
            let layout = Layout::new(&Note { target: items[i], text: text.into(), over: true }, None, &screen, &[]).unwrap();
            assert!(layout.body.0 <= items[i].0 && layout.body.2 >= items[i].2 && layout.body.3 >= items[i].3);
            let (x, y, half) = layout.draw(40.).unwrap();
            let last = half.width() - 3;
            assert!(half.pixel(4, half.height() / 2).unwrap().alpha() > 200 && half.pixel(last, half.height() / 2).unwrap().alpha() == 0);
            let whole = layout.draw(layout.length()).unwrap().2;
            assert!(whole.pixel(last, whole.height() / 2).unwrap().alpha() > 200);
            page.draw_pixmap(x, y, whole.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
        }
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            page.save_png(std::path::Path::new(&dir).join("translated.png")).unwrap();
        }
    }

    #[test]
    fn a_scrolled_item_is_found_again() {
        // Every row is different, like text.
        let row = |n: usize| (0..ACROSS).map(move |x| ((n * 37 + x * 11 + n * x) % 200) as i32);
        let strip = Look { grey: (0..300).flat_map(row).collect() };
        let item = Look { grey: (120..144).flat_map(row).collect() };
        assert_eq!(item.row_in(&strip, 40), Some(120));
        assert_eq!(item.difference(&strip, 120), 0);
        let other = Look { grey: (120..144).flat_map(row).map(|v| 255 - v).collect() };
        assert_eq!(other.row_in(&strip, 40), None, "it is not there");
        let plain = Look { grey: vec![250; ACROSS * 20] };
        assert_eq!(plain.row_in(&strip, 0), None, "nothing to recognise");
    }

    #[test]
    fn a_small_change_is_not_a_lost_item() {
        let before = Look { grey: vec![200; ACROSS * 16] };
        let mut caret = vec![200; ACROSS * 16];
        caret[40..56].fill(0);
        assert!(before.difference(&Look { grey: caret }, 0) <= SAME);
        let mut other = vec![200; ACROSS * 16];
        other[..200].fill(40);
        assert!(before.difference(&Look { grey: other }, 0) > SAME);
    }
}
