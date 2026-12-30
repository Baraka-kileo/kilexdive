//! Answers on the screen: a few plain words on an empty part of it, beside what they are about. Where
//! something is behind them they get a small black label. Clicks go through to the app below. Pointing at
//! them shows an X that takes them away.
use crate::bubble::Near;
use crate::panel::{active_monitor, animations_on, density_at, escape_down, left_down, pump_messages, take_click, unit_at, Panel};
use crate::placement::{block, Bounds, CELL, ScreenMap};
use crate::screenshot::capture_without;
use crate::typography::{draw_text_at, inter, measure_text};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

const TITLE: &str = "BUA Dive Answer";
const SIZE: f32 = 16.;
pub(crate) const LINE: f32 = 24.;
/// Widest line of text. Short answers get a narrower card.
const WIDTH: f32 = 330.;
const MAX_LINES: usize = 18;
/// Space above a new paragraph or title, and above a list item.
const GAPS: (f32, f32) = (9., 5.);
/// How far the words of a list are moved in.
const INDENT: f32 = 20.;
/// Space between the words and the edge of their label.
const PAD: (f32, f32) = (13., 8.);
const ROUND: f32 = 11.;
/// The white dot that writes, and how far it is from the last word.
const PEN: (f32, f32) = (5., 9.);
/// The X in the corner: its size, and how close the pointer must be to see it.
const CROSS: f32 = 10.;
const CLOSE_BY: f32 = 16.;
/// How often it looks at what is behind the words.
const LOOK: Duration = Duration::from_millis(350);
/// Room for the shadow around a bubble, and for the pen around a label.
pub(crate) const SHADOW: f32 = 18.;
/// Distance from the edge of the screen.
const MARGIN: f32 = 28.;
/// Browser tabs and toolbars reach this far down.
const TOP: f32 = 118.;
/// Lines set aside while the length of an answer is still unknown.
const ROOM: usize = 6;
pub(crate) const WHITE: (u8, u8, u8) = (248, 250, 250);
const ENTER: f32 = 0.14;
const LEAVE: f32 = 0.14;
/// How far the card rises while it appears.
const RISE: f32 = 6.;
/// Time between words that are still arriving, and for one word to appear.
const PACE: f32 = 0.022;
const WORD: f32 = 0.12;

/// Where the answer is now, so that notes keep clear of it.
static AREA: parking_lot::Mutex<Option<Bounds>> = parking_lot::Mutex::new(None);

pub(crate) fn area() -> Option<Bounds> {
    *AREA.lock()
}

enum Message {
    /// An answer so far. More may follow.
    Part(String),
    /// A whole answer, and how long it stays once written out.
    Whole(String, Duration, Near),
    Clear,
}

/// Words to read. Writing without spaces between words is counted by its signs.
pub(crate) fn words(text: &str) -> u64 {
    let unspaced = |c: &char| matches!(c, '\u{0e00}'..='\u{0e7f}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}');
    (text.split_whitespace().count() + text.chars().filter(unspaced).count() / 2) as u64
}

/// Long enough for a slow reader, about 150 words a minute, including the time to notice it.
pub fn reading_time(text: &str) -> Duration {
    Duration::from_millis((5000 + 400 * words(text)).clamp(8000, 90_000))
}

static ALOUD: AtomicBool = AtomicBool::new(false);
/// The least that is left for the eyes when the voice ends.
const AFTER_VOICE: Duration = Duration::from_secs(3);

/// Whether the voice is reading now. Answers stay while it does.
pub fn read_aloud(on: bool) {
    ALOUD.store(on, Ordering::Relaxed);
}

pub(crate) fn is_read_aloud() -> bool {
    ALOUD.load(Ordering::Relaxed)
}

/// What is left of an answer's time after `passed`. It does not run out while the pointer rests on it.
/// The voice does not stop the clock, but keeps a little of it.
pub(crate) fn time_left(left: Duration, passed: Duration, resting: bool, aloud: bool) -> Duration {
    if resting {
        return left;
    }
    let left = left.saturating_sub(passed);
    if aloud { left.max(AFTER_VOICE) } else { left }
}

/// How long the pointer rests on an answer that covers something before it makes room.
const REST: Duration = Duration::from_secs(1);

/// Stepping out of the way, once for each answer: when the user presses on it, or when the pointer
/// rests on one that had to cover something. An answer on a blank place can be rested on to read it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Aside {
    on: Option<Instant>,
    done: bool,
}

impl Aside {
    pub(crate) fn wants(&mut self, inside: bool, pressed: bool, covering: bool, now: Instant) -> bool {
        if self.done || !inside {
            self.on = None;
            return false;
        }
        let since = *self.on.get_or_insert(now);
        self.done = pressed || covering && now.duration_since(since) >= REST;
        self.done
    }
}

/// Shows an answer in a card that nothing can click by accident. Finishes an answer started with
/// `stream_caption`. The card stays where it appeared. Esc hides it.
pub fn show_caption(text: &str, duration: Duration) {
    send(Message::Whole(text.to_owned(), duration, Near::Mouse));
}

/// The same for an answer that may be about a thing on the screen.
pub(crate) fn show_beside(text: &str, near: Near) {
    send(Message::Whole(text.to_owned(), reading_time(text), near));
}

static CLOSED: AtomicBool = AtomicBool::new(false);

/// Whether the user took an answer away with the X since the last call.
pub fn answer_closed() -> bool {
    CLOSED.swap(false, Ordering::Relaxed)
}

/// Shows an answer that is still arriving. Pass all of the text so far each time.
pub fn stream_caption(text: &str) {
    send(Message::Part(text.to_owned()));
}

pub fn clear_caption() {
    send(Message::Clear);
}

fn send(message: Message) {
    static CAPTION: OnceLock<mpsc::Sender<Message>> = OnceLock::new();
    let tx = CAPTION.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("buadive-caption".into()).spawn(move || run(rx));
        if let Err(e) = spawned {
            tracing::warn!("Answer text could not start: {e}");
        }
        tx
    });
    let _ = tx.send(message);
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Word {
    text: String,
    bold: bool,
    x: f32,
}

impl Word {
    fn width(&self) -> f32 {
        measure_text(&self.text, SIZE, inter(self.bold))
    }
}

/// What stands in front of a list item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    Dot,
    Number(String),
}

/// One line of the card. Positions are in units, from the first line's corner.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    words: Vec<Word>,
    mark: Option<Mark>,
    pub(crate) top: f32,
}

impl Line {
    fn right(&self) -> f32 {
        self.words.last().map_or(0., |w| w.x + w.width())
    }
}

pub(crate) fn widest(lines: &[Line]) -> f32 {
    lines.iter().map(Line::right).fold(0., f32::max)
}

/// The words of a card, drawn once and kept.
pub(crate) struct Ink {
    lines: Vec<Line>,
    /// Finished words.
    page: Pixmap,
    settled: usize,
    /// Words that started to appear, counted from the first one, at this many seconds after the card.
    starts: Vec<f32>,
    /// Pixels per unit of size.
    scale: f32,
    /// More words may come, so the pen waits at the last one.
    writing: bool,
}

impl Ink {
    pub(crate) fn new(scale: f32) -> Option<Self> {
        let page = Pixmap::new((WIDTH * scale).ceil() as u32 + 2, (MAX_LINES as f32 * (LINE + GAPS.0) * scale).ceil() as u32)?;
        Some(Self { lines: Vec::new(), page, settled: 0, starts: Vec::new(), scale, writing: false })
    }

    fn total(&self) -> usize {
        self.lines.iter().map(|l| l.words.len()).sum()
    }

    /// Returns whether the words already written could stay.
    pub(crate) fn set(&mut self, lines: Vec<Line>) -> bool {
        let same = continues(&self.lines, &lines);
        self.lines = lines;
        if !same {
            // The wording changed. What was already on show appears in its new form at once.
            self.starts.truncate(self.total());
            self.page.fill(Color::TRANSPARENT);
            self.settled = 0;
        }
        same
    }

    /// Starts the next words, faster when many are waiting.
    fn advance(&mut self, now: f32) {
        let total = self.total();
        while self.starts.len() < total {
            let waiting = (total - self.starts.len()) as f32;
            let next = self.starts.last().map_or(now, |last| last + PACE / (1. + waiting / 14.));
            if next > now {
                break;
            }
            // Never catches up on time when no words were waiting.
            self.starts.push(next.max(now - 0.05));
        }
    }

    /// Everything that is still missing appears together, at this time.
    pub(crate) fn start_all(&mut self, now: f32) {
        self.starts.resize(self.total(), now);
    }

    fn busy(&self) -> bool {
        self.settled < self.total()
    }

    /// How far the words that can be seen reach: to the right, the top of the last line, and the end of
    /// that line.
    fn reach(&self) -> (f32, f32, f32) {
        let mut left = self.starts.len();
        let (mut right, mut last) = (0f32, (0., 0.));
        for line in &self.lines {
            let Some(word) = line.words[..left.min(line.words.len())].last() else { break };
            let end = word.x + word.width();
            (right, last) = (right.max(end), (line.top, end));
            left -= left.min(line.words.len());
        }
        (right, last.0, last.1)
    }

    /// Draws what is visible at `now` onto `to`, with the first line at `x`, `y`, down to `bottom`.
    pub(crate) fn draw(&mut self, to: &mut Pixmap, x: f32, y: f32, bottom: f32, now: f32) {
        let mut arriving = Vec::new();
        let mut marks = Vec::new();
        let mut index = 0;
        for line in &self.lines {
            for (place, word) in line.words.iter().enumerate() {
                let part = self.starts.get(index).map_or(0., |start| ((now - start) / WORD).clamp(0., 1.));
                if place == 0 && part > 0. && let Some(mark) = &line.mark {
                    marks.push((mark, line.top, ease(part)));
                }
                if index >= self.settled && part > 0. {
                    let exact = word.x * self.scale;
                    let base = ((line.top + 17.) * self.scale) as i32;
                    if part >= 1. && index == self.settled {
                        if let Some(font) = inter(word.bold) {
                            draw_text_at(&mut self.page, font, &word.text, SIZE * self.scale, exact, base, WHITE, 1.);
                        }
                        self.settled += 1;
                    } else {
                        arriving.push((word, (exact as i32, base), exact.fract(), ease(part)));
                    }
                }
                index += 1;
            }
        }
        // While the card is still growing, lines below its edge wait.
        let height = (bottom - y).clamp(1., self.page.height() as f32) as u32;
        let whole = PixmapPaint::default();
        if let Some(area) = tiny_skia::IntRect::from_xywh(0, 0, self.page.width(), height)
            && let Some(part) = self.page.as_ref().clone_rect(area)
        {
            to.draw_pixmap(x as i32, y as i32, part.as_ref(), &whole, Transform::identity(), None);
        }
        let row = (LINE * self.scale).ceil();
        for (mark, top, part) in marks {
            if y + (top + LINE) * self.scale > bottom + LINE * 0.4 * self.scale {
                continue;
            }
            match mark {
                Mark::Dot => {
                    let mut paint = Paint { anti_alias: true, ..Paint::default() };
                    paint.set_color(Color::from_rgba8(WHITE.0, WHITE.1, WHITE.2, 255));
                    let at = (x + 5. * self.scale, y + (top + 11.5) * self.scale);
                    if let Some(dot) = tiny_skia::PathBuilder::from_circle(at.0, at.1, 2.6 * self.scale * part) {
                        to.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                Mark::Number(number) => {
                    if let Some(font) = inter(true) {
                        let base = (y + (top + 17.) * self.scale) as i32;
                        draw_text_at(to, font, number, SIZE * self.scale, x, base, WHITE, part);
                    }
                }
            }
        }
        for (word, (wx, wy), rest, part) in arriving {
            let Some(font) = inter(word.bold) else { continue };
            if y + wy as f32 + row * 0.3 > bottom {
                continue;
            }
            let wide = (word.width() * self.scale).ceil() as u32 + 6;
            let Some(mut one) = Pixmap::new(wide, row as u32 + 4) else { continue };
            let base = (row * 0.72) as i32;
            draw_text_at(&mut one, font, &word.text, SIZE * self.scale, 2. + rest, base, WHITE, 1.);
            let lift = (1. - part) * 5. * self.scale;
            let paint = PixmapPaint { opacity: part, quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
            to.draw_pixmap(x as i32 + wx - 2, y as i32 + wy - base, one.as_ref(), &paint, Transform::from_translate(0., lift), None);
        }
        if self.busy() || self.writing {
            let (_, top, end) = self.reach();
            let at = (x + (end + PEN.1) * self.scale, y + (top + LINE * 0.5) * self.scale);
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(Color::from_rgba8(255, 255, 255, 255));
            if let Some(dot) = PathBuilder::from_circle(at.0, at.1, PEN.0 * self.scale) {
                to.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

/// Room for the words, black if something is behind them and clear if not. Sizes are in units.
fn draw_label(width: f32, height: f32, scale: f32, black: bool) -> Option<Pixmap> {
    let full = ((width + SHADOW * 2.) * scale, (height + SHADOW * 2.) * scale);
    let mut pixmap = Pixmap::new(full.0.ceil() as u32, full.1.ceil() as u32)?;
    if black {
        // One line is round at its ends.
        let round = if height < LINE * 2. { height * 0.5 } else { ROUND };
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(Color::from_rgba8(0, 0, 0, 255));
        let path = crate::annotate::rounded_rect(SHADOW * scale, SHADOW * scale, width * scale, height * scale, round * scale)?;
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    Some(pixmap)
}

/// The X that takes an answer away.
fn draw_cross(scale: f32) -> Option<Pixmap> {
    let (middle, far) = ((CROSS + 1.) * scale, 3.4 * scale);
    let mut pixmap = Pixmap::new((middle * 2.).ceil() as u32, (middle * 2.).ceil() as u32)?;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let round = PathBuilder::from_circle(middle, middle, CROSS * scale)?;
    paint.set_color(Color::from_rgba8(38, 38, 40, 255));
    pixmap.fill_path(&round, &paint, FillRule::Winding, Transform::identity(), None);
    paint.set_color(Color::from_rgba8(255, 255, 255, 70));
    pixmap.stroke_path(&round, &paint, &Stroke { width: scale, ..Stroke::default() }, Transform::identity(), None);
    let mut lines = PathBuilder::new();
    for side in [-1., 1.] {
        lines.move_to(middle - far * side, middle - far);
        lines.line_to(middle + far * side, middle + far);
    }
    paint.set_color(Color::from_rgba8(255, 255, 255, 255));
    let stroke = Stroke { width: 1.7 * scale, line_cap: LineCap::Round, ..Stroke::default() };
    pixmap.stroke_path(&lines.finish()?, &paint, &stroke, Transform::identity(), None);
    Some(pixmap)
}

/// Whether plain white words can be read there: nothing is there and it is dark.
fn dark_and_blank(bgra: &[u8], cols: usize, rows: usize) -> bool {
    let bright = |p: &[u8]| (u32::from(p[0]) + 6 * u32::from(p[1]) + 3 * u32::from(p[2])) / 10;
    bgra.chunks_exact(4).all(|p| bright(p) < 120)
        && ScreenMap::new(bgra, cols, rows).and_then(|m| m.at(0, 0, cols, rows)).is_some_and(|a| a.is_blank())
}

fn needs_label((l, t, r, b): Bounds) -> bool {
    let (cols, rows) = ((r - l) / CELL, (b - t) / CELL);
    if cols <= 0 || rows <= 0 {
        return true;
    }
    capture_without(Some(TITLE), (l, t, r - l, b - t), cols, rows)
        .map_or(true, |seen| !dark_and_blank(&seen, cols as usize, rows as usize))
}

/// Shadow, dark body and thin edge of a bubble with buttons.
pub(crate) fn draw_body(width: f32, height: f32, round: f32, scale: f32) -> Option<Pixmap> {
    let full = ((width + SHADOW * 2.) * scale, (height + SHADOW * 2.) * scale);
    let mut pixmap = Pixmap::new(full.0.ceil() as u32, full.1.ceil() as u32)?;
    let (x, y, w, h) = (SHADOW * scale, SHADOW * scale, width * scale, height * scale);
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let mut fill = |x: f32, y: f32, w: f32, h: f32, r: f32, color: Color| {
        if let Some(path) = crate::annotate::rounded_rect(x, y, w, h, r) {
            paint.set_color(color);
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    };
    // Many faint layers, so that no edge shows.
    for step in (1..=14).rev() {
        let spread = step as f32 * scale;
        fill(x - spread, y - spread + 4. * scale, w + spread * 2., h + spread * 2., round * scale + spread, Color::from_rgba8(0, 0, 0, 3));
    }
    fill(x, y, w, h, round * scale, Color::from_rgba8(16, 24, 26, 255));
    if let Some(path) = crate::annotate::rounded_rect(x, y, w, h, round * scale) {
        paint.set_color(Color::from_rgba8(255, 255, 255, 34));
        pixmap.stroke_path(&path, &paint, &Stroke { width: scale, ..Stroke::default() }, Transform::identity(), None);
    }
    Some(pixmap)
}

/// Quick at first, then settling.
fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

fn height_for(lines: &[Line]) -> f32 {
    lines.last().map_or(0., |l| l.top) + LINE + PAD.1 * 2.
}

struct Shown {
    ink: Ink,
    /// How much bigger than usual the user wants it.
    grow: f32,
    /// How long it stays once written out. `None` while more text may arrive.
    stay: Option<Duration>,
    /// Left and top of the card on the screen, and the lowest it may reach.
    x: i32,
    y: i32,
    lowest: i32,
    /// Most lines that fit on this screen.
    limit: usize,
    /// Screen positions per unit of size.
    unit: f32,
    width: f32,
    height: f32,
    since: Instant,
    end: Option<Instant>,
    /// When its time was last counted, and when it last came to its place.
    ticked: Instant,
    came: Instant,
    /// It was told to go.
    going: bool,
    /// No blank place was left for it.
    covering: bool,
    aside: Aside,
    /// Something is behind the words, or was when it was looked at last.
    black: bool,
    looked: Instant,
    /// The label changed and has to be drawn again.
    changed: bool,
    /// How long it could be read, and how long the pointer rested on it.
    read: Duration,
    rested: Duration,
}

impl Shown {
    fn new(text: &str, stay: Option<Duration>, near: Near) -> Option<Self> {
        // The answer before this one makes room for it.
        *AREA.lock() = None;
        let ((left, top, right, bottom), unit, limit) = room();
        let grow = crate::style::text_scale();
        let lines = layout(text, WIDTH, limit);
        if lines.is_empty() {
            return None;
        }
        // A card that is still filling up keeps its full width, so that it does not jump.
        let width = if stay.is_some() { widest(&lines) } else { WIDTH } + PAD.0 * 2.;
        let height = height_for(&lines);
        let expected = if stay.is_some() { height } else { height.max(ROOM as f32 * LINE + PAD.1 * 2.) };
        let size = ((width * unit) as i32, (expected * unit) as i32);
        let ((x, y), covering) = match near {
            Near::Thing(..) => crate::bubble::place_near(near, size),
            Near::Mouse => place((left, top, right, bottom), size, unit, None),
        };
        let now = Instant::now();
        let mut ink = Ink::new(density_at(x, y) * grow)?;
        ink.set(lines);
        ink.writing = stay.is_none();
        Some(Self {
            ink, grow, stay, x, y, lowest: bottom - (MARGIN * unit) as i32, limit, unit, width, height, since: now, end: None,
            ticked: now, came: now, going: false, covering, aside: Aside::default(),
            black: covering || needs_label((x, y, x + size.0, y + size.1)), looked: now, changed: false,
            read: Duration::ZERO, rested: Duration::ZERO,
        })
    }

    /// Where it is on the screen. A long answer near the bottom moves up instead of leaving the screen.
    fn rect(&self) -> Bounds {
        let (w, h) = ((self.width * self.unit) as i32, (self.height * self.unit) as i32);
        let y = self.y.min(self.lowest - h);
        (self.x, y, self.x + w, y + h)
    }

    /// Counts its time, and makes room if the user wants what is under it. `last` is its last part.
    fn tick(&mut self, last: bool) {
        let now = Instant::now();
        let passed = now - self.ticked;
        let before = std::mem::replace(&mut self.ticked, now);
        let down = left_down();
        if self.going {
            return;
        }
        let (l, t, r, b) = self.rect();
        let inside = crate::input::cursor_pos().is_some_and(|(x, y)| x >= l && x < r && y >= t && y < b);
        if let Some(end) = self.end {
            let stay = self.stay.unwrap_or_default();
            let aloud = last && is_read_aloud();
            self.read += passed;
            // A pointer that was only left there does not keep it for ever.
            let resting = inside && self.rested < stay;
            if resting { self.rested += passed; }
            // Whoever works on after having had time to read it is done with it.
            if last && down && !aloud && self.read * 2 >= stay && !crate::input::is_synthetic_pointer_active() {
                self.go();
                return;
            }
            let left = end.saturating_duration_since(before);
            // Once it has begun to fade, it goes.
            if left.as_secs_f32() > LEAVE {
                self.end = Some(now + time_left(left, passed, resting, aloud));
            }
        }
        if self.since.elapsed().as_secs_f32() > ENTER && self.aside.wants(inside, down, self.covering, now) {
            let ((x, y), covering) = place(active_monitor(), (r - l, b - t), self.unit, Some((l, t, r, b)));
            (self.x, self.y, self.covering, self.came) = (x, y, covering, now);
            self.looked = now - LOOK;
        }
        if self.looked.elapsed() >= LOOK {
            self.looked = now;
            let black = needs_label(self.rect());
            self.changed |= black != self.black;
            self.black = black;
        }
    }

    /// It fades instead of vanishing.
    fn go(&mut self) {
        self.going = true;
        let soon = Instant::now() + Duration::from_secs_f32(LEAVE);
        self.end = Some(self.end.map_or(soon, |end| end.min(soon)));
    }

    fn update(&mut self, text: &str, stay: Option<Duration>) {
        self.ink.set(layout(text, self.width - PAD.0 * 2., self.limit));
        self.ink.writing = stay.is_none();
        (self.stay, self.end) = (stay, None);
    }

    /// The area of each item of a list on the screen, or of the whole answer if it has none.
    fn items(&self) -> Vec<Bounds> {
        let top = self.y.min(self.lowest - (self.height * self.unit) as i32);
        items(&self.ink.lines).into_iter().map(|(from, to)| {
            let row = |v: f32| top + ((PAD.1 + v) * self.unit) as i32;
            (self.x, row(from), self.x + (self.width * self.unit) as i32, row(to))
        }).collect()
    }

    /// Whether another frame would look different.
    fn moving(&self) -> bool {
        self.came.elapsed().as_secs_f32() < ENTER || self.ink.busy()
            || self.changed
            || self.end.is_some_and(|end| Instant::now() + Duration::from_secs_f32(LEAVE) > end)
    }

    fn show(&mut self, panel: &Panel) {
        let still = !animations_on();
        let now = if still { 1e6 } else { self.since.elapsed().as_secs_f32() };
        self.ink.advance(now);
        if still {
            self.ink.starts = vec![0.; self.ink.total()];
        }
        let scale = self.ink.scale;
        self.changed = false;
        self.height = height_for(&self.ink.lines);
        // The label is only as big as the words that are written so far.
        let (right, low, end) = self.ink.reach();
        let pen = if self.ink.busy() || self.ink.writing { end + PEN.1 + PEN.0 - PAD.0 * 0.4 } else { 0. };
        let size = (right.max(pen) + PAD.0 * 2., low + LINE + PAD.1 * 2.);
        let Some(mut pixmap) = draw_label(size.0, size.1, scale, self.black) else { return };
        let inner = (SHADOW + PAD.0, SHADOW + PAD.1);
        let bottom = pixmap.height() as f32;
        self.ink.draw(&mut pixmap, inner.0 * scale, inner.1 * scale, bottom, now);
        if !self.ink.busy() && self.end.is_none() {
            self.end = self.stay.map(|stay| Instant::now() + stay);
        }

        // It also comes in like this at a place it stepped aside to.
        let come = ease(if still { 1. } else { now.min(self.came.elapsed().as_secs_f32()) / ENTER });
        let left = self.end.map_or(f32::MAX, |end| end.saturating_duration_since(Instant::now()).as_secs_f32());
        let go = if still { 1. } else { (left / LEAVE).min(1.) };
        let (x, y, r, b) = self.rect();
        *AREA.lock() = Some((x, y, r, b));
        let edge = (SHADOW * self.unit) as i32;
        let shift = ((1. - come) * RISE * self.unit) as i32;
        panel.present_scaled(x - edge, y - edge + shift, &pixmap, scale / self.grow, (come * go).clamp(0.02, 1.));
    }
}

/// Top and bottom of each item of a list, or of everything if there is no list.
pub(crate) fn items(lines: &[Line]) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut inside = false;
    for line in lines {
        // The next lines of an item are moved in like its first one.
        inside = line.mark.is_some() || inside && line.words.first().is_some_and(|w| w.x >= INDENT);
        match out.last_mut() {
            Some(item) if inside && line.mark.is_none() => item.1 = line.top + LINE,
            _ if inside => out.push((line.top, line.top + LINE)),
            _ => {}
        }
    }
    if out.is_empty() && let Some(last) = lines.last() {
        out.push((0., last.top + LINE));
    }
    out
}

/// The screen in use, screen positions per unit of size, and how many lines a card there can hold.
fn room() -> (Bounds, f32, usize) {
    let screen = active_monitor();
    let (left, top, right, bottom) = screen;
    let unit = unit_at((left + right) / 2, (top + bottom) / 2) * crate::style::text_scale();
    (screen, unit, lines_in((bottom - top) as f32 / unit))
}

fn lines_in(height: f32) -> usize {
    (((height - (MARGIN + PAD.1) * 2.) / (LINE + GAPS.0)) as usize).clamp(6, MAX_LINES)
}

/// Splits an answer that is too long for one card, between its paragraphs.
fn pages(text: &str, limit: usize) -> Vec<String> {
    if layout(text, WIDTH, usize::MAX).len() <= limit {
        return vec![text.to_owned()];
    }
    // One line says which part this is.
    let limit = limit - 1;
    let title = |line: &str| line.starts_with('#') || (line.starts_with("**") && line.trim_end().ends_with("**"));
    let mut pages: Vec<Vec<&str>> = vec![Vec::new()];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let page = pages.last_mut().expect("never empty");
        page.push(line);
        if page.len() > 1 && layout(&page.join("\n"), WIDTH, usize::MAX).len() > limit {
            page.pop();
            // A title goes along with what it belongs to.
            let mut next = Vec::new();
            if page.len() > 1 && page.last().is_some_and(|l| title(l)) {
                next.extend(page.pop());
            }
            next.push(line);
            pages.push(next);
        }
    }
    let count = pages.len();
    pages.iter().enumerate().map(|(i, page)| format!("{}\n({} of {count})", page.join("\n"), i + 1)).collect()
}

/// A blank side of the screen, else the blank place closest to the usual one, else the place that covers
/// the least. `not` is where it must not be again. Returns the place and whether it covers something.
fn place(screen: Bounds, (w, h): (i32, i32), unit: f32, not: Option<Bounds>) -> ((i32, i32), bool) {
    let (left, top, right, bottom) = screen;
    let (margin, head) = ((MARGIN * unit) as i32, (TOP * unit) as i32);
    let (cols, rows) = ((right - left) / CELL, (bottom - top) / CELL);
    let fallback = ((right - margin - w, top + head), false);
    if cols <= 0 || rows <= 0 {
        return fallback;
    }
    let Ok(mut bgra) = capture_without(Some(TITLE), (left, top, right - left, bottom - top), cols, rows) else {
        return fallback;
    };
    let mut busy = crate::notes::areas();
    // The notch is left out of the picture, so its place looks empty.
    let (centre, half) = ((left + right) / 2, (208. * unit) as i32);
    busy.push((centre - half, top, centre + half, top + (crate::placement::NOTCH as f32 * unit) as i32));
    busy.extend(crate::bubble::bubble_area());
    busy.extend(not);
    if let Some((x, y)) = crate::input::cursor_pos() {
        busy.push((x - 16, y - 16, x + 40, y + 40));
    }
    let cells = |(l, t, r, b): Bounds| ((l - left) / CELL, (t - top) / CELL, (r - left) / CELL, (b - top) / CELL);
    let busy: Vec<Bounds> = busy.into_iter().map(cells).collect();
    // The right half of the window in use, at the height of its middle. Pages are read from the left.
    let home = crate::input::foreground_window_rect().map(|(_, l, t, r, b)| cells((((l + r) / 2 + w).min(r - 1), t, r, b)));
    for area in &busy {
        block(&mut bgra, cols as usize, rows as usize, *area);
    }
    let size = ((w / CELL) as usize, (h / CELL) as usize);
    let edges = ((margin / CELL) as usize, (head / CELL) as usize);
    ScreenMap::new(&bgra, cols as usize, rows as usize)
        .and_then(|map| spot(&map, size, edges, cols, &busy, home))
        .map_or(fallback, |area| ((left + area.x as i32 * CELL, top + area.y as i32 * CELL), !area.is_blank()))
}

/// The place for an answer on a picture of the screen: an empty part of the window in use or close to it,
/// else a side of the screen. All sizes are in samples.
fn spot(
    map: &ScreenMap, (w, h): (usize, usize), (margin, head): (usize, usize), cols: i32, busy: &[Bounds], home: Option<Bounds>,
) -> Option<crate::placement::Area> {
    if let Some(area) = home.and_then(|home| map.clear(home, w, h, busy)).filter(|a| a.is_blank()) {
        return Some(area);
    }
    let side = map.side(w, h, margin, head);
    if side.is_some_and(|a| a.is_blank()) {
        return side;
    }
    let usual = (cols - margin as i32 - 1, head as i32, cols - margin as i32, head as i32 + 1);
    map.clear(usual, w, h, busy).or(side)
}

/// True if `new` only adds words after `old`, so what is already written can stay.
fn continues(old: &[Line], new: &[Line]) -> bool {
    let Some((last, before)) = old.split_last() else { return true };
    new.len() >= old.len() && new[..before.len()] == *before && {
        let now = &new[before.len()];
        now.top == last.top && now.mark == last.mark && now.words.starts_with(&last.words)
    }
}

fn run(rx: mpsc::Receiver<Message>) {
    let Ok(panel) = Panel::new("BUADiveAnswerClass", TITLE) else { return };
    let mut cross = Cross::default();
    let mut shown: Option<Shown> = None;
    let mut visible = false;
    // Esc was pressed while the answer was arriving, so the rest of it stays hidden.
    let mut dismissed = false;
    // The next parts of a long answer.
    let mut rest: VecDeque<String> = VecDeque::new();
    loop {
        pump_messages();
        let wait = match &shown {
            Some(s) if s.moving() => 14,
            Some(_) => 50,
            None => 150,
        };
        let mut beside = Near::Mouse;
        let (text, stay) = match rx.recv_timeout(Duration::from_millis(wait)) {
            // The last word may be cut in half.
            Ok(Message::Part(text)) => {
                rest.clear();
                let whole_words = text.rfind(char::is_whitespace).map(|end| layout_start(&text[..end]));
                (whole_words, None)
            }
            Ok(Message::Whole(text, stay, near)) => {
                beside = near;
                rest = pages(&text, room().2).into();
                let first = rest.pop_front().unwrap_or_default();
                let stay = if rest.is_empty() { stay } else { reading_time(&first) };
                (Some(first), Some(stay))
            }
            Ok(Message::Clear) => {
                rest.clear();
                dismissed = false;
                if let Some(s) = &mut shown {
                    s.go();
                }
                (None, None)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (None, None),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        if let Some(text) = text {
            if dismissed {
                dismissed = stay.is_none();
            } else {
                match &mut shown {
                    Some(s) if s.stay.is_none() && s.end.is_none() => s.update(&text, stay),
                    _ => shown = Shown::new(&text, stay, beside),
                }
            }
        }
        if let Some(s) = &mut shown {
            s.tick(rest.is_empty());
        }
        let closed = cross.tick(shown.as_ref().filter(|s| !s.going));
        if closed {
            CLOSED.store(true, Ordering::Relaxed);
            crate::bubble::changed();
        }
        let escaped = closed || shown.is_some() && !crate::input::is_synthetic_escape_active() && escape_down();
        if escaped {
            dismissed = shown.as_ref().is_some_and(|s| s.stay.is_none());
            rest.clear();
        }
        if escaped || shown.as_ref().is_some_and(|s| s.end.is_some_and(|end| Instant::now() >= end)) {
            let moved = shown.as_ref().filter(|s| s.aside.done).map(|s| (s.x, s.y, s.covering, s.aside));
            shown = rest.pop_front().and_then(|next| Shown::new(&next, Some(reading_time(&next)), Near::Mouse));
            // The next part stays where the user let this one go.
            if let (Some(s), Some((x, y, covering, aside))) = (&mut shown, moved) {
                (s.x, s.y, s.covering, s.aside) = (x, y, covering, aside);
            }
        }
        let Some(s) = &mut shown else {
            if visible {
                panel.set_visible(false);
                visible = false;
                *AREA.lock() = None;
                crate::sources::forget();
            }
            continue;
        };
        if s.moving() || !visible || s.end.is_none() {
            s.show(&panel);
        }
        if !visible {
            panel.raise();
            panel.set_visible(true);
            visible = true;
        }
        if s.stay.is_some() && crate::sources::any() {
            crate::sources::hover(&s.items());
        }
    }
}

/// The X at the corner of an answer. There is no window for it until the user points at one.
#[derive(Default)]
struct Cross {
    panel: Option<Panel>,
    /// Where it is on the screen.
    at: Option<Bounds>,
}

impl Cross {
    /// Shows it while the pointer is close to the words. True once it was pressed.
    fn tick(&mut self, answer: Option<&Shown>) -> bool {
        let place = answer.and_then(|s| {
            let (l, t, r, b) = s.rect();
            let (x, y) = crate::input::cursor_pos()?;
            let far = (CLOSE_BY * s.unit) as i32;
            if x < l - far || x >= r + far || y < t - far || y >= b + far {
                return None;
            }
            let half = ((CROSS + 1.) * s.unit) as i32;
            Some(((l - half, t - half, l + half, t + half), s))
        });
        let pressed = take_click().is_some_and(|(down, up)| self.at.is_some_and(|(l, t, r, b)| {
            [down, up].iter().all(|(x, y)| *x >= l && *x < r && *y >= t && *y < b)
        }));
        let Some((at, s)) = place.filter(|_| !pressed) else {
            if self.at.take().is_some() && let Some(panel) = &self.panel {
                panel.set_visible(false);
            }
            return pressed;
        };
        if self.panel.is_none() {
            self.panel = Panel::clickable("BUADiveAnswerCloseClass", "BUA Dive Close").ok();
        }
        if self.at != Some(at) && let Some(panel) = &self.panel && let Some(picture) = draw_cross(s.ink.scale) {
            panel.present_scaled(at.0, at.1, &picture, s.ink.scale / s.grow, 1.);
            panel.raise();
            panel.set_visible(true);
            self.at = Some(at);
        }
        false
    }
}

/// The first part of an answer that is still arriving.
fn layout_start(text: &str) -> String {
    let limit = room().2;
    if layout(text, WIDTH, usize::MAX).len() <= limit {
        return text.to_owned();
    }
    let first = pages(text, limit).swap_remove(0);
    first.rsplit_once('\n').map_or(first.clone(), |(words, _)| words.to_owned())
}

/// Splits off the sign that makes a line a list item.
fn marked(line: &str) -> (Option<Mark>, &str) {
    for sign in ["- ", "* ", "• ", "– "] {
        if let Some(rest) = line.strip_prefix(sign) {
            return (Some(Mark::Dot), rest);
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=2).contains(&digits)
        && let Some(rest) = line[digits..].strip_prefix(". ").or_else(|| line[digits..].strip_prefix(") "))
    {
        return (Some(Mark::Number(line[..digits].to_owned())), rest);
    }
    (None, line)
}

/// A line that is only the start of a list item or a title, or a rule or the line under a table's head.
fn only_signs(line: &str) -> bool {
    let number = line.trim_end_matches(['.', ')']);
    line.chars().all(|c| "-*•–#|:= ".contains(c))
        || (number.len() < line.len() && number.len() <= 2 && number.chars().all(|c| c.is_ascii_digit()))
}

/// Lays out an answer. Titles, lists, bold words and simple tables get their own look, all other signs
/// are dropped.
pub(crate) fn layout(text: &str, width: f32, limit: usize) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let space = measure_text(" ", SIZE, inter(false));
    let mut top = 0.;
    let mut listed = false;
    let mut cut = false;
    'text: for paragraph in text.lines() {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() || only_signs(paragraph) {
            continue;
        }
        if lines.len() >= limit {
            cut = true;
            break;
        }
        let title = paragraph.starts_with('#');
        let row = paragraph.starts_with('|');
        let table;
        let paragraph = if row {
            // The first cell names the row, the others follow it.
            let mut cells = paragraph.split('|').map(str::trim).filter(|c| !c.is_empty());
            let first = cells.next().unwrap_or_default().replace("**", "");
            table = format!("- **{first}** {}", cells.collect::<Vec<_>>().join(" · "));
            table.as_str()
        } else {
            paragraph.trim_start_matches('#').trim_start()
        };
        let (mark, words) = marked(paragraph);
        if !lines.is_empty() {
            top += LINE + if mark.is_some() && listed { GAPS.1 } else { GAPS.0 };
        }
        listed = mark.is_some();
        let indent = if listed { INDENT } else { 0. };
        let mut line = Line { words: Vec::new(), mark, top };
        let mut bold = title;
        for raw in words.split_whitespace() {
            // Bold may start or end inside a word, such as before a comma. The whole word is bold then.
            let signs = raw.matches("**").count();
            let strong = bold || signs > 0;
            if signs % 2 == 1 {
                bold = !bold;
            }
            let plain = raw.replace("**", "").replace('`', "");
            if plain.is_empty() {
                continue;
            }
            let text = crate::typography::fit(&plain, SIZE, inter(strong), width - indent);
            let mut word = Word { text, bold: strong, x: indent };
            if !line.words.is_empty() {
                word.x = line.right() + space;
                // The width of a finished card is its longest line, so rounding must not break that line.
                if word.x + word.width() > width + 0.1 {
                    word.x = indent;
                    top += LINE;
                    let next = Line { words: Vec::new(), mark: None, top };
                    lines.push(std::mem::replace(&mut line, next));
                    if lines.len() >= limit {
                        cut = true;
                        break 'text;
                    }
                }
            }
            line.words.push(word);
        }
        if !line.words.is_empty() {
            lines.push(line);
        }
    }
    if cut && let Some(line) = lines.last_mut() {
        let dots = measure_text("…", SIZE, inter(true));
        while line.words.len() > 1 && line.right() + dots > width {
            line.words.pop();
        }
        if let Some(word) = line.words.last_mut() {
            word.text.push('…');
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(text: &str, width: f32) -> Vec<Line> {
        layout(text, width, MAX_LINES)
    }

    #[test]
    fn a_long_answer_never_outgrows_the_screen_and_loses_nothing() {
        let part = |n: usize| format!("**{n}. Part**\nA sentence that is long enough to need a second line on the card.\n- one thing\n- another");
        let answer = (1..=9).map(part).collect::<Vec<_>>().join("\n\n");
        // The limit used to be missed when a paragraph ended right on it.
        assert!(wrap(&answer, WIDTH).len() <= MAX_LINES);
        assert_eq!((lines_in(768.), lines_in(2000.)), (18, MAX_LINES));
        for limit in [8, 13, MAX_LINES] {
            let pages = pages(&answer, limit);
            assert!(pages.len() > 1 && pages.iter().all(|p| layout(p, WIDTH, usize::MAX).len() <= limit), "{limit}: {pages:?}");
            assert!((1..=9).all(|n| pages.iter().any(|p| p.contains(&format!("{n}. Part")))));
            assert!(pages[0].ends_with(&format!("(1 of {})", pages.len())));
            assert!(pages.iter().all(|p| !p.lines().rev().nth(1).unwrap().ends_with("**")), "a title is never last");
        }
        assert_eq!(pages("Short.", 18), ["Short."]);
    }

    const ANSWER: &str = "This page is a music channel with 19 videos.\nThe newest one is a live recording, and most of the comments thank the singers.";

    fn card(ink: &mut Ink, now: f32) -> Pixmap {
        let mut pixmap = draw_label(WIDTH + PAD.0 * 2., height_for(&ink.lines), ink.scale, true).unwrap();
        let (x, y, bottom) = ((SHADOW + PAD.0) * ink.scale, (SHADOW + PAD.1) * ink.scale, pixmap.height() as f32);
        ink.draw(&mut pixmap, x, y, bottom, now);
        pixmap
    }

    fn bright(pixmap: &Pixmap) -> usize {
        pixmap.pixels().iter().filter(|p| p.red() > 200 && p.green() > 200).count()
    }

    #[test]
    fn words_appear_one_after_another_on_a_solid_label() {
        let mut ink = Ink::new(1.5).unwrap();
        ink.set(wrap(ANSWER, WIDTH));
        let mut last = 0;
        for (frame, name) in [(0.08, "start"), (0.14, "middle"), (3., "end")] {
            for step in 0..=10 {
                ink.advance(frame * step as f32 / 10.);
            }
            let pixmap = card(&mut ink, frame);
            assert!(bright(&pixmap) > last, "more words at {frame}");
            last = bright(&pixmap);
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                pixmap.save_png(std::path::Path::new(&dir).join(format!("answer-{name}.png"))).unwrap();
            }
        }
        assert!(!ink.busy());
        let pixmap = card(&mut ink, 4.);
        let middle = pixmap.pixel(pixmap.width() - (SHADOW * 1.5) as u32 - 12, pixmap.height() / 2).unwrap();
        assert!(middle.alpha() > 240, "text sits on a solid label");
    }

    #[test]
    fn a_reworded_answer_replaces_the_old_words() {
        let mut ink = Ink::new(1.).unwrap();
        ink.set(wrap("One two three", WIDTH));
        for step in 0..100 { ink.advance(step as f32 / 10.); }
        card(&mut ink, 20.);
        assert!(ink.set(wrap("One two three four", WIDTH)) && ink.settled == 3);
        assert!(!ink.set(wrap("Another one", WIDTH)) && ink.settled == 0 && ink.starts.len() == 2);
        card(&mut ink, 21.);
        assert!(!ink.busy());
    }

    fn plain(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect()
    }

    const LIST: &str = "# Your day\nTwo things need you today:\n- **Report** for Amina, before 14:00\n- **Call** the bank about the new card, they close early\n1. Open the file\n2. Send it\n| Plan | Price |\n|---|---|\n| Basic | 9 | monthly |";

    #[test]
    fn an_arriving_answer_adds_words_without_moving_written_ones() {
        for answer in [ANSWER, "Three ideas:\n- **Big cats** sleep\n- Dogs run\n1. First\n2. Second"] {
            let ends: Vec<_> = answer.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i).collect();
            for pair in ends.windows(2) {
                let [old, new] = [pair[0], pair[1]].map(|end| wrap(&answer[..end], WIDTH));
                assert!(continues(&old, &new), "{old:?} -> {new:?}");
            }
        }
        assert!(!continues(&wrap("Opened Maps", WIDTH), &wrap("Opened Mapsy", WIDTH)));
        assert!(!continues(&wrap("One\ntwo", WIDTH), &wrap("One", WIDTH)));
    }

    #[test]
    fn titles_lists_and_tables_have_their_own_look() {
        let lines = wrap(LIST, WIDTH);
        assert!(lines.iter().all(|l| l.right() <= WIDTH + 0.1 && !l.words.is_empty()));
        assert!(lines[0].words.iter().all(|w| w.bold) && lines[1].words.iter().all(|w| !w.bold));
        let marks: Vec<_> = lines.iter().filter_map(|l| l.mark.clone()).collect();
        let number = |n: &str| Mark::Number(n.into());
        assert_eq!(marks, [Mark::Dot, Mark::Dot, number("1"), number("2"), Mark::Dot, Mark::Dot]);
        assert_eq!(plain(&lines).last().unwrap(), "Basic 9 · monthly");
        let second = lines.iter().position(|l| l.words[0].text == "Call").unwrap();
        assert!(lines[second + 1].mark.is_none() && lines[second + 1].words[0].x == INDENT, "a long item stays moved in");
        assert!(lines.windows(2).all(|l| l[1].top >= l[0].top + LINE));

        let mut ink = Ink::new(1.5).unwrap();
        ink.set(lines);
        for (seconds, name) in [(0.1, "list-middle"), (9., "list-end")] {
            for step in 0..=100 { ink.advance(seconds * step as f32 / 100.); }
            let pixmap = card(&mut ink, seconds);
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                pixmap.save_png(std::path::Path::new(&dir).join(format!("answer-{name}.png"))).unwrap();
            }
        }
        assert!(!ink.busy());
    }

    #[test]
    fn each_item_of_a_list_has_its_own_area() {
        let lines = wrap("**Buses work**\n- Quieter, in two cities, and riders like that very much indeed today\n- Tickets cost the same\nThat is all.", WIDTH);
        let areas = items(&lines);
        assert_eq!(areas.len(), 2);
        assert!(areas[0].1 - areas[0].0 > LINE && areas[1].1 - areas[1].0 == LINE && areas[0].1 <= areas[1].0);
        assert_eq!(items(&wrap("Only words.", WIDTH)).len(), 1);
        assert!(items(&[]).is_empty());
    }

    #[test]
    fn answers_wrap_within_the_width_and_long_ones_end_with_an_ellipsis() {
        let lines = wrap("The **total** is 42.\n\nIt adds `6` sevens.", WIDTH);
        assert_eq!(plain(&lines), ["The total is 42.", "It adds 6 sevens."]);
        // The card of a short answer is as wide as its longest line, and wraps the same.
        assert_eq!(wrap("The **total** is 42.\nIt adds 6 sevens.", widest(&lines)), lines);
        let long = wrap(&"several words that need wrapping ".repeat(80), WIDTH);
        assert_eq!(long.len(), MAX_LINES);
        assert!(long.last().unwrap().right() <= WIDTH + 0.1 && plain(&long).last().unwrap().ends_with('…'));
        assert!(wrap("  ", WIDTH).is_empty());
        assert!(reading_time("42") >= Duration::from_secs(8));
    }

    #[test]
    fn there_is_time_to_read_a_long_answer() {
        let long = "word ".repeat(100);
        assert!(reading_time(&long) >= Duration::from_secs(40), "150 words a minute");
        assert!(reading_time(&"字".repeat(100)) >= Duration::from_secs(20), "writing without spaces");
        assert!(reading_time(&long.repeat(20)) <= Duration::from_secs(90));
    }

    #[test]
    fn a_resting_pointer_stops_the_clock_and_the_voice_keeps_a_little() {
        let secs = Duration::from_secs;
        assert_eq!(time_left(secs(1), secs(5), true, false), secs(1));
        assert_eq!(time_left(secs(9), secs(5), false, false), secs(4));
        assert_eq!(time_left(secs(1), secs(5), false, false), Duration::ZERO);
        // While read aloud it stays, and the rest of its time goes on counting.
        assert_eq!(time_left(secs(1), secs(5), false, true), AFTER_VOICE);
        assert_eq!(time_left(secs(20), secs(5), false, true), secs(15));
    }

    #[test]
    fn it_steps_aside_once_and_only_when_it_is_in_the_way() {
        let (start, later) = (Instant::now(), Instant::now() + REST);
        let mut reading = Aside::default();
        assert!(!reading.wants(true, false, false, start) && !reading.wants(true, false, false, later), "on a blank place");
        assert!(reading.wants(true, true, false, later), "a press");
        assert!(!reading.wants(true, true, true, later), "only once");
        let mut covering = Aside::default();
        assert!(!covering.wants(true, false, true, start) && !covering.wants(false, false, true, start));
        assert!(!covering.wants(true, false, true, later), "the pointer only passed");
        assert!(covering.wants(true, false, true, later + REST));
    }

    #[test]
    fn a_card_takes_the_only_blank_place_of_a_full_page() {
        let (cols, rows) = (960usize, 540usize);
        let mut bgra = vec![250u8; cols * rows * 4];
        for (i, pixel) in bgra.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % cols, i / cols);
            let gap = (300..560).contains(&x) && (150..420).contains(&y);
            if !gap && x % 3 == 0 && y % 8 < 4 {
                pixel[..3].fill(0);
            }
        }
        let map = ScreenMap::new(&bgra, cols, rows).unwrap();
        let area = spot(&map, (180, 200), (14, 59), cols as i32, &[], None).unwrap();
        assert!(area.is_blank() && area.x >= 300 && area.x + 180 <= 560 && area.y >= 150 && area.y + 200 <= 420, "{area:?}");
    }

    #[test]
    fn an_answer_sits_in_an_empty_part_of_the_window_in_use() {
        let (cols, rows) = (960usize, 540usize);
        let map = ScreenMap::new(&vec![40u8; cols * rows * 4], cols, rows).unwrap();
        // A window at the left. An empty right half is taken, at the height of its middle.
        let area = spot(&map, (160, 40), (14, 59), cols as i32, &[], Some((300, 0, 600, 540))).unwrap();
        assert!((140..=600).contains(&area.x) && (area.y as i32 + 20 - 270).abs() <= 8, "{area:?}");
        // The user's pointer is there, so it goes beside it.
        let mouse = (140, 240, 620, 300);
        let area = spot(&map, (160, 40), (14, 59), cols as i32, &[mouse], Some((300, 0, 600, 540))).unwrap();
        assert!(!crate::placement::touches((area.x as i32, area.y as i32, area.x as i32 + 160, area.y as i32 + 40), mouse, 0));
    }

    #[test]
    fn only_an_empty_dark_place_needs_no_label() {
        let page = |shade: u8| vec![shade; 100 * 40 * 4];
        assert!(dark_and_blank(&page(30), 100, 40) && !dark_and_blank(&page(250), 100, 40));
        let mut text = page(30);
        for (i, pixel) in text.chunks_exact_mut(4).enumerate() {
            if i % 4 == 0 { pixel[..3].fill(100); }
        }
        assert!(!dark_and_blank(&text, 100, 40));
    }

    #[test]
    fn the_label_fits_the_words_written_so_far() {
        let mut ink = Ink::new(1.).unwrap();
        ink.set(wrap("8/10, a charming place\nThe steering holds it back", WIDTH));
        assert_eq!(ink.reach(), (0., 0., 0.));
        ink.starts = vec![0.; 2];
        let (right, top, end) = ink.reach();
        assert!(right > 0. && right == end && top == 0.);
        ink.start_all(0.);
        let all = ink.reach();
        assert!(all.0 == widest(&ink.lines) && all.1 >= LINE && all.2 <= all.0);
    }

    /// Pictures to look at: on a page, on an empty dark place, while it is written, and with the X.
    #[test]
    fn pictures_of_answers() {
        let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") else { return };
        let texts = [("one", "Petrol is TZS 3,608 a litre today"), ("three", "Petrol: TZS 3,608 a litre\nDiesel: TZS 3,420 a litre\nPrices since 2 December"),
            ("steps", "Rain in four steps\n1. The sun warms water\n2. It rises as vapour\n3. It cools into clouds\n4. Heavy drops fall")];
        for (name, text) in texts {
            for (place, dark) in [("page", false), ("page-dark", true), ("writing", false), ("empty", true)] {
                let scale = 2.;
                let mut ink = Ink::new(scale).unwrap();
                ink.set(wrap(text, WIDTH));
                if place == "writing" { ink.starts = vec![-9.; ink.total() * 2 / 3]; } else { ink.start_all(-9.); }
                let mut page = Pixmap::new(900, 420).unwrap();
                page.fill(if dark { Color::from_rgba8(45, 45, 48, 255) } else { Color::from_rgba8(250, 250, 252, 255) });
                if place != "empty" {
                    let grey = if dark { (170, 170, 176) } else { (70, 74, 82) };
                    for row in 0..10 {
                        draw_text_at(&mut page, inter(false).unwrap(), "Text of the page that is behind the answer and goes on", 28., 8., 34 + row * 42, grey, 1.);
                    }
                }
                let draw = |ink: &mut Ink| {
                    let (right, low, end) = ink.reach();
                    let pen = if ink.busy() { end + PEN.1 + PEN.0 - PAD.0 * 0.4 } else { 0. };
                    let mut label = draw_label(right.max(pen) + PAD.0 * 2., low + LINE + PAD.1 * 2., scale, place != "empty").unwrap();
                    let bottom = label.height() as f32;
                    ink.draw(&mut label, (SHADOW + PAD.0) * scale, (SHADOW + PAD.1) * scale, bottom, 0.);
                    label
                };
                // The first drawing settles the words, so that the pen is only there while more come.
                let _ = draw(&mut ink);
                let label = draw(&mut ink);
                page.draw_pixmap(60, 40, label.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                if place == "page" {
                    let at = 60 + ((SHADOW - CROSS - 1.) * scale) as i32;
                    page.draw_pixmap(at, at - 20, draw_cross(scale).unwrap().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
                page.save_png(std::path::Path::new(&dir).join(format!("note-{name}-{place}.png"))).unwrap();
            }
        }
    }
}
