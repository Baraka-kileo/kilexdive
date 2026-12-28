//! Short notes written beside things on the screen, one after another, each with an arrow to its item.
//! The caller only says which item and which words. This finds the space, draws, and tidies up.
use crate::panel::{animations_on, escape_down, monitor_at, pump_messages, unit_at, Panel};
use crate::placement::{block, link, Bounds, ScreenMap, CELL, NOTCH};
use crate::screenshot::capture_without;
use crate::typography::{draw_text, fit, inter, measure_text};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

const TITLE: &str = "BUA Dive Note";
/// More than this on the screen at once is harder to read than a short answer.
pub const MAX_NOTES: usize = 5;
/// The most words that fit in one note.
pub const MAX_NOTE_WORDS: usize = 16;
const PINK: (u8, u8, u8) = (229, 53, 143);
const SIZE: f32 = 15.;
const LINE: f32 = 20.;
const WIDTH: f32 = 220.;
const MAX_LINES: usize = 5;
const PAD: (f32, f32) = (12., 9.);
/// Space around an item, inside its outline.
const RING: f32 = 5.;
/// An item this close to its note needs no arrow.
const NEAR: f32 = 24.;
/// Milliseconds to write one note.
const WRITING: f32 = 330.;
const STAYS: Duration = Duration::from_secs(90);
const CHECK: Duration = Duration::from_millis(250);

/// `target` is the left, top, right and bottom of the item on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub target: (i32, i32, i32, i32),
    pub text: String,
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
    notes.truncate(MAX_NOTES);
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
    let mut waiting: VecDeque<Note> = VecDeque::new();
    let mut screen: Option<Screen> = None;
    let mut checked = Instant::now();
    loop {
        pump_messages();
        let writing = shown.iter().any(|s| !s.written);
        let wait = if writing { 12 } else if !waiting.is_empty() { 1 } else if shown.is_empty() { 150 } else { 50 };
        let mut changed = false;
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Command::Show(notes, append)) => {
                if !append {
                    shown.clear();
                    waiting.clear();
                }
                waiting.extend(notes);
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
        if !writing && let Some(note) = waiting.pop_front() {
            while shown.len() >= MAX_NOTES {
                shown.remove(0);
            }
            let (x, y) = middle(note.target);
            if !screen.as_ref().is_some_and(|s| inside(s.bounds, x, y)) {
                screen = Screen::look(x, y);
            }
            let others: Vec<Bounds> = shown.iter().flat_map(|s| [s.layout.body, s.layout.target]).collect();
            if let Some(screen) = &screen
                && let Some(layout) = Layout::new(&note, screen, &others)
                && let Some(new) = Shown::new(layout)
            {
                shown.push(new);
                changed = true;
            }
        }
        for note in shown.iter_mut().filter(|s| !s.written) {
            note.write();
        }
        let before = shown.len();
        if checked.elapsed() >= CHECK {
            checked = Instant::now();
            shown.retain_mut(|s| !s.lost_its_item());
        }
        shown.retain(|s| s.since.elapsed() < STAYS);
        if changed || shown.len() != before {
            *AREAS.lock() = shown.iter().map(|s| s.layout.body).collect();
        }
    }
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
        let mut busy: Vec<Bounds> = crate::caption::area().into_iter().collect();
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
    unit: f32,
}

impl Layout {
    fn new(note: &Note, screen: &Screen, others: &[Bounds]) -> Option<Self> {
        let lines = wrap(&note.text);
        let unit = screen.unit;
        let widest = lines.iter().map(|l| measure_text(l, SIZE, inter(true))).fold(0., f32::max);
        if widest == 0. {
            return None;
        }
        let w = ((widest + PAD.0 * 2. + 2.) * unit).ceil() as i32;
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
        Some(Self { lines, body, target, link: (from, to), close: far <= NEAR * unit, unit })
    }

    /// The note `time` milliseconds after it started, with the position of its top left corner.
    fn draw(&self, time: f32) -> Option<(i32, i32, Pixmap)> {
        let unit = self.unit;
        let margin = (10. * unit) as i32;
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
            paint.set_color(Color::from_rgba8(24, 20, 26, (250. * boxed) as u8));
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            paint.set_color(Color::from_rgba8(PINK.0, PINK.1, PINK.2, (170. * boxed) as u8));
            pixmap.stroke_path(&path, &paint, &Stroke { width: 1.2 * unit, ..Stroke::default() }, Transform::identity(), None);
        }

        let total: usize = self.lines.iter().map(|l| l.split(' ').count()).sum();
        let mut left_to_write = (step(time, 40., 180.) * total as f32).round() as usize;
        if let Some(font) = inter(true) {
            for (i, line) in self.lines.iter().enumerate() {
                let some: Vec<&str> = line.split(' ').take(left_to_write).collect();
                left_to_write -= some.len();
                let baseline = y + (PAD.1 + i as f32 * LINE + 15.) * unit;
                draw_text(&mut pixmap, font, &some.join(" "), SIZE * unit, (x + PAD.0 * unit) as i32, baseline as i32, (252, 250, 252));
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
                paint.set_color(Color::from_rgba8(PINK.0, PINK.1, PINK.2, (255. * boxed) as u8));
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        } else {
            let reach = step(time, 150., 120.);
            if reach > 0. {
                let (x0, y0) = ((x0 - left) as f32, (y0 - top) as f32);
                let (dx, dy) = ((x1 - left) as f32 - x0, (y1 - top) as f32 - y0);
                let far = dx.hypot(dy).max(1.);
                let (ux, uy) = (dx / far, dy / far);
                let (tx, ty) = (x0 + dx * reach, y0 + dy * reach);
                let head = (11. * unit).min(far * reach * 0.6);
                paint.set_color(Color::from_rgba8(PINK.0, PINK.1, PINK.2, 255));
                let mut line = PathBuilder::new();
                line.move_to(x0, y0);
                line.line_to(tx - ux * head * 0.7, ty - uy * head * 0.7);
                if let Some(path) = line.finish() {
                    let stroke = Stroke { width: 2.4 * unit, line_cap: LineCap::Round, ..Stroke::default() };
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
                let (bx, by, side) = (tx - ux * head, ty - uy * head, head * 0.5);
                let mut tip = PathBuilder::new();
                tip.move_to(tx, ty);
                tip.line_to(bx - uy * side, by + ux * side);
                tip.line_to(bx + uy * side, by - ux * side);
                tip.close();
                if let Some(path) = tip.finish() {
                    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }

        let ringed = step(time, 230., 100.);
        let (tl, tt) = ((self.target.0 - left) as f32, (self.target.1 - top) as f32);
        let (tw, th) = ((self.target.2 - self.target.0) as f32, (self.target.3 - self.target.1) as f32);
        if ringed > 0. && let Some(path) = crate::annotate::rounded_rect(tl, tt, tw, th, 7. * unit) {
            paint.set_color(Color::from_rgba8(PINK.0, PINK.1, PINK.2, (245. * ringed) as u8));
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

struct Shown {
    panel: Panel,
    layout: Layout,
    since: Instant,
    visible: bool,
    written: bool,
    /// What the item looked like when the note was written.
    look: Option<Vec<i32>>,
    /// The last check found something else there.
    doubt: bool,
}

impl Shown {
    fn new(layout: Layout) -> Option<Self> {
        let panel = Panel::new("BUADiveNoteClass", TITLE).ok()?;
        let look = look_at(layout.target);
        Some(Self { panel, layout, since: Instant::now(), visible: false, written: false, look, doubt: false })
    }

    fn write(&mut self) {
        let time = if animations_on() { self.since.elapsed().as_secs_f32() * 1000. } else { WRITING };
        if let Some((x, y, pixmap)) = self.layout.draw(time) {
            self.panel.present(x, y, &pixmap, 1.);
            if !self.visible {
                self.panel.raise();
                self.panel.set_visible(true);
                self.visible = true;
            }
        }
        self.written = time >= WRITING;
    }

    /// Whether the item scrolled away or was replaced, seen twice so that a flicker does not count.
    fn lost_its_item(&mut self) -> bool {
        // Items often light up under the pointer.
        let hovered = crate::input::cursor_pos().is_some_and(|(x, y)| inside(self.layout.target, x, y));
        let Some(before) = self.look.as_ref().filter(|_| !hovered) else { return false };
        let Some(now) = look_at(self.layout.target) else { return false };
        let other = differs(before, &now);
        let lost = other && self.doubt;
        self.doubt = other;
        lost
    }
}

const LOOK: (i32, i32) = (32, 16);

/// A tiny grey picture of an area.
fn look_at((l, t, r, b): Bounds) -> Option<Vec<i32>> {
    let bgra = capture_without(Some(TITLE), (l, t, r - l, b - t), LOOK.0, LOOK.1).ok()?;
    Some(bgra.chunks_exact(4).map(|p| (i32::from(p[0]) + 6 * i32::from(p[1]) + 3 * i32::from(p[2])) / 10).collect())
}

fn differs(before: &[i32], now: &[i32]) -> bool {
    let total: i32 = before.iter().zip(now).map(|(a, b)| (a - b).abs()).sum();
    total > 12 * before.len().max(1) as i32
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
            let layout = Layout::new(&Note { target: items[item], text: text.into() }, &screen, &others).unwrap();
            for other in items.iter().chain(&others) {
                assert!(!overlap(layout.body, *other), "{text} covers {other:?}: {:?}", layout.body);
            }
            let (from, to) = link(layout.body, layout.target);
            assert!((to.0 - from.0).abs().max((to.1 - from.1).abs()) < 200, "{text} is far from its item");
            assert!(from.0 == to.0 || from.1 == to.1, "{text} is off a corner of its item");
            others.push(layout.body);
            let (x, y, note) = layout.draw(WRITING).unwrap();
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
        let layout = Layout::new(&Note { target: items[7], text: "Pick this one".into() }, &screen(&page), &[]).unwrap();
        let ink = |time| layout.draw(time).unwrap().2.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert_eq!(ink(0.), 0);
        assert!(ink(60.) > 0 && ink(WRITING) > ink(200.));
        assert_eq!(ink(WRITING), ink(5000.));
    }

    #[test]
    fn a_huge_item_still_gets_its_note() {
        let (page, _) = page();
        let screen = screen(&page);
        let layout = Layout::new(&Note { target: (0, 0, W, H), text: "This is the page".into() }, &screen, &[]).unwrap();
        assert!(layout.body.0 >= 0 && layout.body.2 <= W && layout.body.3 <= H);
        assert!(Layout::new(&Note { target: (W + 50, 10, W + 90, 40), text: "Gone".into() }, &screen, &[]).is_none());
    }

    #[test]
    fn long_words_and_long_notes_fit() {
        let lines = wrap("Averyveryveryveryveryveryverylongwordthatcannotfit and then some more words to fill up the note");
        assert!(lines.len() <= MAX_LINES && lines.iter().all(|l| measure_text(l, SIZE, inter(true)) <= WIDTH));
        assert!(wrap("  ").is_empty());
        assert!(show_notes(vec![Note { target: (5, 5, 5, 9), text: "Nothing".into() }], false).is_err());
    }

    #[test]
    fn a_small_change_is_not_a_lost_item() {
        let before = vec![200; 512];
        let mut caret = before.clone();
        caret[40..56].fill(0);
        assert!(!differs(&before, &caret));
        let mut moved = before.clone();
        moved[..100].fill(40);
        assert!(differs(&before, &moved));
    }
}
