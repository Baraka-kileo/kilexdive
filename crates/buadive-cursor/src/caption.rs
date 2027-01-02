//! Answers on the screen: a card of glass on an empty part of it, beside what it is about. The fact that was
//! asked for is large. A dot writes the words, then goes to the corner and becomes a clock that shows how
//! long the answer stays. Clicks go through to the app below. Pointing at the card turns the clock into an X
//! that takes it away. "Keep" and "Pin" have their own row at its lower edge.
use crate::bubble::Near;
use crate::panel::{active_monitor, animations_on, density_at, escape_down, left_down, pump_messages, take_click, unit_at, Panel};
use crate::placement::{block, Bounds, CELL, ScreenMap};
use compose::{compose, form_is_known};
use glass::Glass;
use crate::screenshot::capture_without;
use crate::typography::{draw_text_at, inter, measure_text};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

mod compose;
mod glass;
mod picture;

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
const PAD: (f32, f32) = (22., 17.);
/// Quiet words have this much of the colour of the others.
const SOFT: f32 = 0.66;
/// The dot that writes, and how far it is from the last word.
const PEN: (f32, f32) = (5., 9.);
/// The X in the corner: its size, and how close the pointer must be to see it.
const CROSS: f32 = 10.;
/// The clock: how far its middle is from the corner, its size, how long the dot takes to get there, and how
/// many steps it has.
const CLOCK: (f32, f32) = (16., 6.);
const LANDS: f32 = 0.45;
const STEPS: f32 = 72.;
/// Time for a large number to roll into place, and how long the words behind it wait.
const ROLL: f32 = 0.8;
const AFTER_BIG: f32 = 0.3;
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
const ENTER: f32 = 0.2;
const LEAVE: f32 = 0.32;
/// How far the card rises while it appears.
const RISE: f32 = 9.;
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

/// Time to notice it and to read it once, about 200 words a minute, and more for a picture. Pointing at the
/// card stops the clock, and "show that again" brings it back, so it need not wait for the slowest reader.
pub fn reading_time(text: &str) -> Duration {
    let (said, pictures) = picture::outside(text);
    let drawn = words(text).saturating_sub(words(&said)).min(40);
    Duration::from_millis((2500 + 300 * words(&said) + 7000 * pictures as u64 + 100 * drawn).clamp(4500, 60_000))
}

/// The answer that was shown last, to bring it back. It is only kept while the app runs.
static LAST: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);

/// Shows the last answer once more. False if there was none.
pub fn show_again() -> bool {
    let Some(text) = LAST.lock().clone() else { return false };
    show_caption(&text, reading_time(&text));
    true
}

/// The answer that was shown last.
pub(crate) fn last_answer() -> Option<String> {
    LAST.lock().clone()
}

pub(crate) fn has_picture(text: &str) -> bool {
    picture::any(text)
}

/// The first graph or drawing in these lines, whole, for the chat: its size in points and its straight RGBA
/// pixels, `scale` for each point. `None` if it cannot be drawn well, and then the words have to do.
pub fn drawing_of(text: &str, words: (u8, u8, u8), scale: f32) -> Option<((f32, f32), (u32, u32), Vec<u8>)> {
    let art = picture::pieces(text, usize::MAX).into_iter().find_map(|p| match p { picture::Piece::Art(art) => Some(art), _ => None })?;
    let (wide, tall) = (art.width + 8., art.tall + 8.);
    let mut map = tiny_skia::Pixmap::new((wide * scale).ceil() as u32, (tall * scale).ceil() as u32)?;
    art.draw(&mut map, (4. * scale, 4. * scale), scale, art.time() + 1., words);
    let rgba = map.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    Some(((wide, tall), (map.width(), map.height()), rgba))
}

/// The words without the pictures.
pub(crate) fn note_words(text: &str) -> String {
    if has_picture(text) { picture::outside(text).0 } else { text.to_owned() }
}

/// The words of a note, in dark ink. They look like an answer, but the lines of a list leave room for a box.
pub(crate) struct NoteInk {
    ink: Ink,
    pub(crate) height: f32,
    /// Top and bottom of each line that can be ticked off.
    pub(crate) items: Vec<(f32, f32)>,
}

impl NoteInk {
    pub(crate) const WIDEST: f32 = WIDTH;

    pub(crate) fn new(text: &str, width: f32, limit: usize, scale: f32, done: &[usize]) -> Option<Self> {
        // A box is wider than the dot that usually stands there.
        const ASIDE: f32 = 6.;
        let mut lines = compose(text, width.min(WIDTH) - ASIDE, limit, false);
        let height = lines.last().map(|l| l.top + l.tall)?;
        let mut items: Vec<(f32, f32)> = Vec::new();
        let mut inside = false;
        for line in &mut lines {
            if line.row && let Some(value) = line.words.last_mut() { value.x += ASIDE; }
            let begins = matches!(line.mark, Some(Mark::Dot | Mark::Number(_)));
            inside = begins || inside && line.mark.is_none() && line.words.first().is_some_and(|w| w.x >= INDENT);
            if begins { items.push((line.top, line.top + line.tall)); }
            if !inside { continue }
            line.mark = None;
            line.words.iter_mut().for_each(|w| w.x += ASIDE);
            if let Some(item) = items.last_mut() { item.1 = line.top + line.tall; }
            if done.contains(&(items.len() - 1)) { line.words.iter_mut().for_each(|w| w.soft = true); }
        }
        let mut ink = Ink::new(scale)?;
        ink.on(true);
        ink.set(lines);
        ink.start_all(0.);
        Some(Self { ink, height, items })
    }

    /// Everything at once, with the first line at `x`, `y` in pixels.
    pub(crate) fn draw(&mut self, to: &mut Pixmap, x: f32, y: f32) {
        self.ink.draw(to, x, y, f32::MAX, 1e6);
    }
}

static WAITS: AtomicBool = AtomicBool::new(false);
/// The longest an answer waits for somebody who is not there.
const AWAY: Duration = Duration::from_secs(600);

/// The next answer ends a long job, so nobody may be looking. Its clock starts with the first move of the
/// mouse or key.
pub fn answer_waits(on: bool) {
    WAITS.store(on, Ordering::Relaxed);
}

static SPEAKING: AtomicBool = AtomicBool::new(false);

/// Whether the user, or somebody near, is talking. Talking is not work on something else: an answer stays for
/// its whole time, also while the key for talking is held.
pub fn user_speaks(on: bool) {
    SPEAKING.store(on, Ordering::Relaxed);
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
    if let Message::Whole(text, ..) = &message { *LAST.lock() = Some(text.clone()); }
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
    size: f32,
    /// It only explains the others.
    soft: bool,
}

/// Large letters stand closer together.
const CLOSER: f32 = 0.017;

impl Word {
    fn is_big(&self) -> bool {
        self.size > SIZE * 1.5
    }

    fn width(&self) -> f32 {
        let wide = measure_text(&self.text, self.size, inter(self.bold));
        if self.is_big() { wide - self.text.chars().count() as f32 * self.size * CLOSER } else { wide }
    }

    fn shade(&self) -> f32 {
        if self.soft { SOFT } else { 1. }
    }

    /// Seconds until it is in its place.
    fn takes(&self) -> f32 {
        if self.is_big() { ROLL } else { WORD }
    }
}

/// Draws large letters. `at` is the time since they began, and digits roll until they are right.
fn draw_big(to: &mut Pixmap, word: &Word, scale: f32, x: f32, base: f32, color: (u8, u8, u8), at: f32) {
    let Some(font) = inter(word.bold) else { return };
    let (size, high) = (word.size * scale, compose::TALL * scale);
    let opacity = (at * 7.).clamp(0., 1.);
    let mut left = x;
    for (i, c) in word.text.chars().enumerate() {
        let own = measure_text(c.encode_utf8(&mut [0; 4]), size, Some(font));
        let turns = (4 + i % 3) as f32;
        let to_go = (1. - ease((at - i as f32 * 0.035) / (ROLL * 0.7))) * turns;
        match c.to_digit(10) {
            Some(digit) if to_go > 0.004 => {
                let step = to_go.floor();
                for (ahead, off) in [(step, to_go - step), (step + 1., to_go - step - 1.)] {
                    let shown = ((digit as i32 - ahead as i32).rem_euclid(10)).to_string();
                    let wide = measure_text(&shown, size, Some(font));
                    let near = (1. - off.abs()).clamp(0., 1.);
                    draw_text_at(to, font, &shown, size, left + (own - wide) * 0.5, (base + off * high * 0.8) as i32, color, opacity * near);
                }
            }
            _ => draw_text_at(to, font, c.encode_utf8(&mut [0; 4]), size, left, base as i32, color, opacity),
        }
        left += own - size * CLOSER;
    }
}

/// What stands in front of a list item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    Dot,
    Number(String),
    /// Something went up or down.
    Arrow(bool),
    /// A name and its value. Nothing is drawn for it.
    Row,
}

/// One line of the card. Positions are in units, from the first line's corner.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    words: Vec<Word>,
    mark: Option<Mark>,
    pub(crate) top: f32,
    tall: f32,
    /// The last word stands at the right edge.
    row: bool,
    /// A picture instead of words. Its one empty word stands at its right edge.
    art: Option<std::sync::Arc<picture::Picture>>,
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
    /// Where the pen is, in units.
    pen: Option<(f32, f32)>,
    /// Colour of the words, and of the signs before them.
    color: (u8, u8, u8),
    accent: (u8, u8, u8),
}

impl Ink {
    pub(crate) fn new(scale: f32) -> Option<Self> {
        let page = Pixmap::new((WIDTH * scale).ceil() as u32 + 2, ((MAX_LINES as f32 * (LINE + GAPS.0) + compose::TALL) * scale).ceil() as u32)?;
        Some(Self { lines: Vec::new(), page, settled: 0, starts: Vec::new(), scale, writing: false, pen: None, color: WHITE, accent: WHITE })
    }

    /// Colours for a dark or a light card.
    fn on(&mut self, light: bool) {
        let accent = crate::style::accent();
        let new = if light { ((24, 24, 27), accent.deep) } else { (WHITE, accent.light) };
        if (self.color, self.accent) != new {
            (self.color, self.accent) = new;
            self.page.fill(Color::TRANSPARENT);
            self.settled = 0;
        }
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
            let more = self.starts.len().checked_sub(1).map_or(0., |i| self.wait_after(i));
            let next = self.starts.last().map_or(now, |last| last + PACE / (1. + waiting / 14.) + more);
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

    /// How long what comes after this word waits.
    fn wait_after(&self, index: usize) -> f32 {
        let mut left = index;
        for line in &self.lines {
            if left < line.words.len() {
                return line.art.as_ref().map_or(if line.words[left].is_big() { AFTER_BIG } else { 0. }, |art| art.time());
            }
            left -= line.words.len();
        }
        0.
    }

    fn busy(&self) -> bool {
        self.settled < self.total()
    }

    /// The last line that can be seen: its top, its height, and where its words end.
    fn reach(&self) -> (f32, f32, f32) {
        let mut left = self.starts.len();
        let mut last = (0., LINE, 0.);
        for line in &self.lines {
            let Some(word) = line.words[..left.min(line.words.len())].last() else { break };
            last = (line.top, line.tall, word.x + word.width());
            left -= left.min(line.words.len());
        }
        last
    }

    /// Draws what is visible at `now` onto `to`, with the first line at `x`, `y`, down to `bottom`.
    pub(crate) fn draw(&mut self, to: &mut Pixmap, x: f32, y: f32, bottom: f32, now: f32) {
        let mut arriving = Vec::new();
        let mut marks = Vec::new();
        let mut arts = Vec::new();
        let mut index = 0;
        for line in &self.lines {
            if let Some(art) = &line.art {
                if index >= self.settled && let Some(start) = self.starts.get(index) {
                    if now - start >= art.time() && index == self.settled {
                        art.draw(&mut self.page, (0., line.top * self.scale), self.scale, f32::MAX, self.color);
                        self.settled += 1;
                    } else {
                        arts.push((art, line.top, now - start));
                    }
                }
                index += 1;
                continue;
            }
            for (place, word) in line.words.iter().enumerate() {
                let part = self.starts.get(index).map_or(0., |start| ((now - start) / word.takes()).clamp(0., 1.));
                if place == 0 && part > 0. && let Some(mark) = &line.mark {
                    marks.push((mark, line.top, ease(part)));
                }
                if index >= self.settled && part > 0. {
                    let exact = word.x * self.scale;
                    let base = ((line.top + if line.tall > LINE { 37. } else { 17. }) * self.scale) as i32;
                    if part >= 1. && index == self.settled {
                        if word.is_big() {
                            draw_big(&mut self.page, word, self.scale, exact, base as f32, self.color, f32::MAX);
                        } else if let Some(font) = inter(word.bold) {
                            draw_text_at(&mut self.page, font, &word.text, word.size * self.scale, exact, base, self.color, word.shade());
                        }
                        self.settled += 1;
                    } else {
                        arriving.push((word, (exact as i32, base), exact.fract(), if word.is_big() { part } else { ease(part) }));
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
                    paint.set_color(Color::from_rgba8(self.accent.0, self.accent.1, self.accent.2, 255));
                    let at = (x + 5. * self.scale, y + (top + 11.5) * self.scale);
                    if let Some(dot) = tiny_skia::PathBuilder::from_circle(at.0, at.1, 2.6 * self.scale * part) {
                        to.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                Mark::Number(_) | Mark::Arrow(_) => {
                    let sign = match mark { Mark::Number(number) => number.as_str(), Mark::Arrow(true) => "↑", _ => "↓" };
                    if let Some(font) = inter(true) {
                        let base = (y + (top + 17.) * self.scale) as i32;
                        draw_text_at(to, font, sign, SIZE * self.scale, x, base, self.accent, part);
                    }
                }
                Mark::Row => {}
            }
        }
        for (word, (wx, wy), rest, part) in arriving {
            let Some(font) = inter(word.bold) else { continue };
            if y + wy as f32 + row * 0.3 > bottom {
                continue;
            }
            if word.is_big() {
                // Digits roll behind the edges of their own line, not over the words around it.
                let base = 37. * self.scale;
                let Some(mut one) = Pixmap::new((word.width() * self.scale).ceil() as u32 + 8, (compose::TALL * self.scale) as u32) else { continue };
                draw_big(&mut one, word, self.scale, 2. + rest, base.floor(), self.color, part * ROLL);
                to.draw_pixmap(x as i32 + wx - 2, y as i32 + wy - base as i32, one.as_ref(), &whole, Transform::identity(), None);
                continue;
            }
            let wide = (word.width() * self.scale).ceil() as u32 + 6;
            let Some(mut one) = Pixmap::new(wide, row as u32 + 4) else { continue };
            let base = (row * 0.72) as i32;
            draw_text_at(&mut one, font, &word.text, word.size * self.scale, 2. + rest, base, self.color, word.shade());
            let lift = (1. - part) * 5. * self.scale;
            let paint = PixmapPaint { opacity: part, quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
            to.draw_pixmap(x as i32 + wx - 2, y as i32 + wy - base, one.as_ref(), &paint, Transform::from_translate(0., lift), None);
        }
        let mut drawing = None;
        for (art, top, at) in arts {
            // A little room around it, for the ends of its lines.
            let edge = 6. * self.scale;
            let high = ((art.tall * self.scale).min(bottom - y - top * self.scale) + edge * 2.).max(1.);
            let Some(mut one) = Pixmap::new(((art.width * self.scale) + edge * 2.) as u32 + 1, high as u32) else { continue };
            if let Some(pen) = art.draw(&mut one, (edge, edge), self.scale, at, self.color) { drawing = Some((pen.0, pen.1 + top)); }
            to.draw_pixmap((x - edge) as i32, (y + top * self.scale - edge) as i32, one.as_ref(), &whole, Transform::identity(), None);
        }
        if self.busy() || self.writing {
            let (top, tall, end) = self.reach();
            let aim = (end + PEN.1, top + tall * 0.5);
            // It glides from word to word.
            let pen = self.pen.map_or(aim, |(px, py)| (px + (aim.0 - px) * 0.45, py + (aim.1 - py) * 0.45));
            // In a picture it is where the line grows.
            let pen = drawing.unwrap_or(pen);
            self.pen = Some(pen);
            let at = (x + pen.0 * self.scale, y + pen.1 * self.scale);
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(crate::style::color(255));
            if let Some(dot) = PathBuilder::from_circle(at.0, at.1, PEN.0 * self.scale) {
                to.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

/// The dot on its way from `from` to the corner, and the clock that it becomes there. `landed` and `left` go
/// from 0 to 1. Positions are in units on the picture.
fn draw_clock(to: &mut Pixmap, from: (f32, f32), corner: (f32, f32), scale: f32, landed: f32, left: f32, color: (u8, u8, u8)) {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let whole = Transform::identity();
    if landed < 1. {
        let t = landed * landed * (3. - 2. * landed);
        // It flies in a small arc.
        let at = (from.0 + (corner.0 - from.0) * t, from.1 + (corner.1 - from.1) * t - (t * (1. - t)) * 18.);
        paint.set_color(crate::style::color(255));
        if let Some(dot) = PathBuilder::from_circle(at.0 * scale, at.1 * scale, (PEN.0 - t) * scale) {
            to.fill_path(&dot, &paint, FillRule::Winding, whole, None);
        }
        return;
    }
    let (x, y, r) = (corner.0 * scale, corner.1 * scale, CLOCK.1 * scale);
    let stroke = Stroke { width: 2. * scale, line_cap: LineCap::Round, ..Stroke::default() };
    paint.set_color(Color::from_rgba8(color.0, color.1, color.2, 44));
    if let Some(ring) = PathBuilder::from_circle(x, y, r) {
        to.stroke_path(&ring, &paint, &stroke, whole, None);
    }
    let steps = (left.clamp(0., 1.) * STEPS).ceil() as usize;
    let mut arc = PathBuilder::new();
    for step in 0..=steps {
        let turn = -std::f32::consts::TAU * step as f32 / STEPS;
        let at = (x + r * turn.sin(), y - r * turn.cos());
        if step == 0 { arc.move_to(at.0, at.1) } else { arc.line_to(at.0, at.1) }
    }
    if steps > 0 && let Some(arc) = arc.finish() {
        paint.set_color(crate::style::color(255));
        to.stroke_path(&arc, &paint, &stroke, whole, None);
    }
}

/// The X that takes an answer away.
fn draw_cross(scale: f32, light: bool) -> Option<Pixmap> {
    let (middle, far) = ((CROSS + 1.) * scale, 3.4 * scale);
    let mut pixmap = Pixmap::new((middle * 2.).ceil() as u32, (middle * 2.).ceil() as u32)?;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let round = PathBuilder::from_circle(middle, middle, CROSS * scale)?;
    let (back, sign) = if light { (232, 40) } else { (72, 255) };
    paint.set_color(Color::from_rgba8(back, back, back, 255));
    pixmap.fill_path(&round, &paint, FillRule::Winding, Transform::identity(), None);
    let mut lines = PathBuilder::new();
    for side in [-1., 1.] {
        lines.move_to(middle - far * side, middle - far);
        lines.line_to(middle + far * side, middle + far);
    }
    paint.set_color(Color::from_rgba8(sign, sign, sign, 255));
    let stroke = Stroke { width: 1.7 * scale, line_cap: LineCap::Round, ..Stroke::default() };
    pixmap.stroke_path(&lines.finish()?, &paint, &stroke, Transform::identity(), None);
    Some(pixmap)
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

/// Whether answers have "Keep" and "Pin". Only Windows panels can be clicked yet.
const SAVES: bool = cfg!(windows);
/// The row of "Keep" and "Pin" below the words.
const FOOT: f32 = if SAVES { 30. } else { 0. };

/// A whole card: the words, and the row below them.
fn card_height(lines: &[Line]) -> f32 {
    height_for(lines) + FOOT
}

/// At least as wide as that row.
fn card_width(lines: &[Line]) -> f32 {
    let row = if SAVES { SAVER.0 + SAVER.1 + SAVER.3 * 2. } else { 0. };
    width_for(lines).max(row)
}

fn height_for(lines: &[Line]) -> f32 {
    lines.last().map_or(LINE, |l| l.top + l.tall) + PAD.1 * 2.
}

/// As wide as the longest line, with room for the clock beside the first one.
fn width_for(lines: &[Line]) -> f32 {
    let first = lines.first().map_or(0., Line::right);
    (widest(lines) + PAD.0 * 2.).max(first + PAD.0 + CLOCK.0 + CROSS + 7.)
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
    /// What is behind it, as it was looked at last.
    glass: Option<Glass>,
    looked: Instant,
    /// The card without words, for a size that it has now.
    body: Option<((f32, f32), Pixmap)>,
    /// How high the card is now. It opens while more lines arrive.
    open: f32,
    /// When the last word was there and the dot left, and what the clock showed last.
    landing: Option<Instant>,
    drawn: i32,
    /// The label changed and has to be drawn again.
    changed: bool,
    /// How long it could be read, and how long the pointer rested on it.
    read: Duration,
    rested: Duration,
    /// Where it flies to when it goes: the notch.
    home: (i32, i32),
    /// Nobody was there yet since it came.
    waits: bool,
    work: Work,
    /// The pointer is on one of its buttons, so a press is for that.
    on_button: bool,
}

/// Notices that the user went on with something else, without looking at what they press.
#[derive(Default)]
struct Work {
    /// The window in use, the pointer, and the time of the last input, at the last look.
    front: Option<isize>,
    pointer: Option<(i32, i32)>,
    last: Option<Instant>,
    /// Keys or turns of the wheel close together.
    count: usize,
}

/// This many of them are work, fewer may be a slip.
const WORKS: usize = 4;

impl Work {
    /// `idle` is the time since the last input of any kind.
    fn begun(&mut self, now: Instant, idle: Duration, pointer: Option<(i32, i32)>, front: Option<isize>, command: bool) -> bool {
        let at = now.checked_sub(idle);
        let other = self.front.is_some() && front.is_some() && self.front != front && idle < Duration::from_secs(1);
        if let (Some(at), Some(before)) = (at, self.last) {
            let gap = at.saturating_duration_since(before);
            if gap > Duration::from_secs(2) { self.count = 0; }
            // A moved pointer is not work yet. Ctrl, Alt and the Windows key may be a call for us.
            if gap > Duration::from_millis(30) && pointer == self.pointer && !command { self.count += 1; }
        }
        if at.is_some() { self.last = at; }
        self.pointer = pointer;
        if !other { self.front = front.or(self.front); }
        other || self.count >= WORKS
    }
}

impl Shown {
    fn new(text: &str, stay: Option<Duration>, near: Near) -> Option<Self> {
        let ((left, top, right, bottom), unit, limit) = room();
        let grow = crate::style::text_scale();
        let lines = compose(text, WIDTH, limit, stay.is_some());
        if lines.is_empty() {
            return None;
        }
        // The answer before this one makes room for it.
        *AREA.lock() = None;
        // A card that is still filling up keeps its full width, so that it does not jump.
        let width = if stay.is_some() { card_width(&lines) } else { WIDTH + PAD.0 + CLOCK.0 + CROSS + 7. };
        let height = card_height(&lines);
        let expected = if stay.is_some() { height } else { height.max(ROOM as f32 * LINE + PAD.1 * 2. + FOOT) };
        let size = ((width * unit) as i32, (expected * unit) as i32);
        let ((x, y), covering) = match near {
            Near::Thing(..) => crate::bubble::place_near(near, size),
            Near::Mouse | Near::Bar => place((left, top, right, bottom), size, unit, None),
        };
        let now = Instant::now();
        let mut ink = Ink::new(density_at(x, y) * grow)?;
        ink.set(lines);
        ink.writing = stay.is_none();
        Some(Self {
            ink, grow, stay, x, y, lowest: bottom - (MARGIN * unit) as i32, limit, unit, width, height, since: now, end: None,
            ticked: now, came: now, going: false, covering, aside: Aside::default(),
            glass: Glass::behind((x, y, x + size.0, y + size.1)), looked: now, changed: false, body: None,
            open: if stay.is_some() { height } else { LINE + PAD.1 * 2. }, landing: None, drawn: -1,
            read: Duration::ZERO, rested: Duration::ZERO, home: crate::slips::beside_bar((left, top, right, bottom), (24. * unit) as i32),
            waits: stay.is_some() && WAITS.swap(false, Ordering::Relaxed), work: Work::default(), on_button: false,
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
            let idle = crate::hands::idle();
            let shown = self.landing.map_or(Duration::ZERO, |at| at.elapsed());
            // The words of a long job wait until somebody is there to read them.
            self.waits &= shown < AWAY && idle + Duration::from_millis(200) >= shown;
            if self.waits {
                self.end = Some(end + passed);
                return;
            }
            self.read += passed;
            // A pointer that was only left there does not keep it for ever.
            let resting = inside && self.rested < stay;
            if resting { self.rested += passed; }
            // Whoever works on after having had time to read it is done with it.
            let front = crate::input::foreground_window_rect().map(|w| w.0);
            let works = self.work.begun(now, idle, crate::input::cursor_pos(), front, crate::hands::holds_command());
            if last && (down || works && !SPEAKING.load(Ordering::Relaxed)) && !inside && !self.on_button && !aloud && self.read * 3 >= stay && !crate::input::is_synthetic_pointer_active() {
                self.go();
                return;
            }
            let left = end.saturating_duration_since(before);
            // Once it has begun to fade, it goes.
            if left.as_secs_f32() > LEAVE {
                self.end = Some(now + time_left(left, passed, resting, aloud));
            }
        }
        if self.since.elapsed().as_secs_f32() > ENTER && self.aside.wants(inside && !self.on_button, down, self.covering, now) {
            let ((x, y), covering) = place(active_monitor(), (r - l, b - t), self.unit, Some((l, t, r, b)));
            (self.x, self.y, self.covering, self.came) = (x, y, covering, now);
            self.looked = now - LOOK;
        }
        // On Linux every look asks the desktop for a picture.
        if !cfg!(target_os = "linux") && self.looked.elapsed() >= LOOK {
            self.looked = now;
            let glass = Glass::behind(self.rect());
            let differs = match (&self.glass, &glass) { (Some(old), Some(new)) => old.differs(new), (old, new) => old.is_some() != new.is_some() };
            if differs {
                (self.glass, self.body, self.changed) = (glass, None, true);
            }
        }
    }

    /// It fades instead of vanishing.
    fn go(&mut self) {
        self.going = true;
        let soon = Instant::now() + Duration::from_secs_f32(LEAVE);
        self.end = Some(self.end.map_or(soon, |end| end.min(soon)));
    }

    fn update(&mut self, text: &str, stay: Option<Duration>) {
        self.ink.set(compose(text, WIDTH, self.limit, false));
        self.ink.writing = stay.is_none();
        (self.stay, self.end, self.landing) = (stay, None, None);
        if stay.is_some() { self.waits = WAITS.swap(false, Ordering::Relaxed); }
    }

    /// How much of its time is left, from 0 to 1.
    fn left(&self) -> f32 {
        let (Some(end), Some(stay)) = (self.end, self.stay) else { return 1. };
        (end.saturating_duration_since(Instant::now()).as_secs_f32() / stay.as_secs_f32().max(0.1)).min(1.)
    }

    fn landed(&self) -> f32 {
        self.landing.map_or(0., |at| at.elapsed().as_secs_f32() / LANDS)
    }

    /// Whether the pointer is on it or close to it, and so on its X.
    fn is_near(&self) -> bool {
        let (l, t, r, b) = self.rect();
        let far = (CLOSE_BY * self.unit) as i32;
        crate::input::cursor_pos().is_some_and(|(x, y)| x >= l - far && x < r + far && y >= t - far && y < b + far)
    }

    /// Whether it is written out and stands still at its place, so that "Keep" and "Pin" can be on it.
    fn is_settled(&self) -> bool {
        let enter = Duration::from_secs_f32(ENTER);
        !self.going && (self.open - self.height).abs() < 0.6 && self.came.elapsed() >= enter
            && self.end.is_some_and(|end| end.saturating_duration_since(Instant::now()) > Duration::from_secs_f32(LEAVE))
    }

    /// The middle of the clock on the screen.
    fn clock(&self) -> (i32, i32) {
        let (_, t, r, _) = self.rect();
        let far = (CLOCK.0 * self.unit) as i32;
        (r - far, t + far)
    }

    fn is_light(&self) -> bool {
        self.glass.as_ref().is_some_and(|g| g.light)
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
            || self.changed || (self.open - self.height).abs() > 0.5
            || self.end.is_some() && (self.drawn < 0 || self.drawn != (self.left() * STEPS) as i32)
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
        self.height = card_height(&self.ink.lines);
        self.ink.on(self.is_light());
        // While it is written, the card opens line by line.
        let (low, tall, end) = self.ink.reach();
        let aim = if self.ink.busy() && self.stay.is_none() || self.ink.writing { low + tall + PAD.1 * 2. } else { self.height };
        self.open = if still || (aim - self.open).abs() < 0.6 { aim } else { self.open + (aim - self.open) * 0.3 };
        let size = (self.width, self.open);
        if self.body.as_ref().is_none_or(|(old, _)| *old != size) {
            self.body = glass::draw(self.glass.as_ref(), size.0, size.1, scale).map(|picture| (size, picture));
        }
        let Some(mut pixmap) = self.body.as_ref().map(|(_, picture)| picture.clone()) else { return };
        let inner = (SHADOW + PAD.0, SHADOW + PAD.1);
        self.ink.draw(&mut pixmap, inner.0 * scale, inner.1 * scale, (SHADOW + self.open - PAD.1 * 0.4) * scale, now);
        if !self.ink.busy() && self.end.is_none() && self.stay.is_some() {
            self.end = self.stay.map(|stay| Instant::now() + stay);
            self.landing = Some(Instant::now());
        }
        if self.end.is_some() {
            let landed = if still { 1. } else { self.landed() };
            let pen = self.ink.pen.unwrap_or((end + PEN.1, low + tall * 0.5));
            let corner = (SHADOW + self.width - CLOCK.0, SHADOW + CLOCK.0);
            draw_clock(&mut pixmap, (inner.0 + pen.0, inner.1 + pen.1), corner, scale, landed, self.left(), self.ink.color);
            self.drawn = if landed < 1. { -1 } else { (self.left() * STEPS) as i32 };
        }

        // It also comes in like this at a place it stepped aside to.
        let come = ease(if still { 1. } else { now.min(self.came.elapsed().as_secs_f32()) / ENTER });
        let left = self.end.map_or(f32::MAX, |end| end.saturating_duration_since(Instant::now()).as_secs_f32());
        let go = if still { 1. } else { (left / LEAVE).min(1.) };
        let (x, y, r, b) = self.rect();
        *AREA.lock() = Some((x, y, r, b));
        let edge = (SHADOW * self.unit) as i32;
        if go < 1. {
            // It flies into the notch, so that everybody knows where it went.
            let (k, at, opacity) = flight(1. - go, ((x + r) / 2, (y + b) / 2), self.home);
            let (w, h) = (pixmap.width() as f32 * k, pixmap.height() as f32 * k);
            if let Some(mut small) = Pixmap::new(w.ceil().max(1.) as u32, h.ceil().max(1.) as u32) {
                let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
                small.draw_pixmap(0, 0, pixmap.as_ref(), &paint, Transform::from_scale(k, k), None);
                let half = ((self.width + SHADOW * 2.) * self.unit * k * 0.5, (self.open + SHADOW * 2.) * self.unit * k * 0.5);
                panel.present_scaled(at.0 - half.0 as i32, at.1 - half.1 as i32, &small, scale / self.grow, opacity.clamp(0.02, 1.));
            }
            return;
        }
        let shift = ((1. - come) * RISE * self.unit) as i32;
        panel.present_scaled(x - edge, y - edge + shift, &pixmap, scale / self.grow, (come * go).clamp(0.02, 1.));
    }
}

/// How large a leaving card is, where its middle is, and how clear. `part` goes from 0 to 1.
fn flight(part: f32, from: (i32, i32), home: (i32, i32)) -> (f32, (i32, i32), f32) {
    let t = part * part;
    let way = |a: i32, b: i32| a + ((b - a) as f32 * t) as i32;
    (1. - 0.93 * t, (way(from.0, home.0), way(from.1, home.1)), 1. - part.powi(4))
}

/// Top and bottom of each item of a list, or of everything if there is no list.
pub(crate) fn items(lines: &[Line]) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut inside = false;
    for line in lines {
        // The next lines of an item are moved in like its first one.
        let marked = line.mark.as_ref().is_some_and(|m| !matches!(m, Mark::Arrow(_)));
        inside = marked || inside && line.words.first().is_some_and(|w| w.x >= INDENT);
        match out.last_mut() {
            Some(item) if inside && line.mark.is_none() => item.1 = line.top + line.tall,
            _ if inside => out.push((line.top, line.top + line.tall)),
            _ => {}
        }
    }
    if out.is_empty() && let Some(last) = lines.last() {
        out.push((0., last.top + last.tall));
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
    (((height - FOOT - (MARGIN + PAD.1) * 2.) / (LINE + GAPS.0)) as usize).clamp(6, MAX_LINES)
}

/// How many usual lines an answer needs.
fn count(text: &str) -> usize {
    if !picture::any(text) {
        return layout(text, WIDTH, usize::MAX).len();
    }
    picture::pieces(text, MAX_LINES).iter().map(|piece| match piece {
        picture::Piece::Text(text) => layout(text, WIDTH, usize::MAX).len(),
        picture::Piece::Art(art) => picture::lines_of(art),
    }).sum()
}

/// Splits an answer that is too long for one card, between its paragraphs.
fn pages(text: &str, limit: usize) -> Vec<String> {
    if count(text) <= limit {
        return vec![text.to_owned()];
    }
    // One line says which part this is.
    let limit = limit - 1;
    let title = |line: &str| line.starts_with('#') || (line.starts_with("**") && line.trim_end().ends_with("**"));
    let blocks = picture::blocks(text);
    let mut pages: Vec<Vec<&str>> = vec![Vec::new()];
    for line in blocks.iter().map(String::as_str) {
        let page = pages.last_mut().expect("never empty");
        page.push(line);
        if page.len() > 1 && count(&page.join("\n")) > limit {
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
    busy.extend(crate::slips::areas());
    // The notch is left out of the picture, so its place looks empty.
    busy.push(crate::slips::bar_room(screen, (208. * unit) as i32, (crate::placement::NOTCH as f32 * unit) as i32));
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
        now.top == last.top && now.mark == last.mark && now.art == last.art && now.words.starts_with(&last.words)
    }
}

fn run(rx: mpsc::Receiver<Message>) {
    let Ok(panel) = Panel::new("BUADiveAnswerClass", TITLE) else { return };
    let mut cross = Cross::default();
    let mut saver = Saver::default();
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
                let whole_words = text.rfind(char::is_whitespace).map(|end| layout_start(picture::settled(&text[..end])));
                (whole_words.filter(|words| form_is_known(words)), None)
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
                    // Without words yet, the answer before it stays.
                    _ => if let Some(new) = Shown::new(&text, stay, beside) { shown = Some(new); },
                }
            }
        }
        if let Some(s) = &mut shown {
            s.on_button = crate::input::cursor_pos().is_some_and(|(x, y)| [cross.at, saver.at].into_iter().flatten().any(|(l, t, r, b)| x >= l && x < r && y >= t && y < b));
            s.tick(rest.is_empty());
        }
        let click = take_click();
        let closed = cross.tick(shown.as_ref().filter(|s| !s.going), click);
        let saved = saver.tick(shown.as_ref().filter(|s| !s.going), click);
        if let (Some(pin), Some(s), Some(text)) = (saved, &mut shown, last_answer()) {
            match crate::slips::keep_answer(&text, pin.then(|| s.rect())) {
                Ok(()) => { rest.clear(); s.go(); }
                Err(e) => show_caption(&e, reading_time(&e)),
            }
        }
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
                buadive_core::kept::answer_is_shown(false);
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
            buadive_core::kept::answer_is_shown(true);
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
    light: bool,
}

impl Cross {
    /// Shows it while the pointer is close to the words. True once it was pressed.
    fn tick(&mut self, answer: Option<&Shown>, click: Option<((i32, i32), (i32, i32))>) -> bool {
        let place = answer.filter(|s| s.is_near()).map(|s| {
            let half = ((CROSS + 1.) * s.unit) as i32;
            let (x, y) = s.clock();
            ((x - half, y - half, x + half, y + half), s)
        });
        let pressed = click.is_some_and(|(down, up)| self.at.is_some_and(|(l, t, r, b)| {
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
        if (self.at, self.light) != (Some(at), s.is_light()) && let Some(panel) = &self.panel && let Some(picture) = draw_cross(s.ink.scale, s.is_light()) {
            self.light = s.is_light();
            panel.present_scaled(at.0, at.1, &picture, s.ink.scale / s.grow, 1.);
            panel.raise();
            panel.set_visible(true);
            self.at = Some(at);
        }
        false
    }
}

/// "Keep" and "Pin" in their row at the lower edge of an answer. They can always be seen once it is written.
#[derive(Default)]
struct Saver {
    panel: Option<Panel>,
    at: Option<Bounds>,
    light: bool,
}

/// How wide "Keep" and "Pin" are, how high, and how far from the edges of the card.
const SAVER: (f32, f32, f32, f32) = (62., 50., 28., 11.);

/// Where they are on a card with this place.
fn saver_at((_, _, r, b): Bounds, unit: f32) -> Bounds {
    let far = |v: f32| (v * unit) as i32;
    let (right, low) = (r - far(SAVER.3), b - far(SAVER.3));
    (right - far(SAVER.0 + SAVER.1), low - far(SAVER.2), right, low)
}

fn draw_saver(scale: f32, light: bool) -> Option<Pixmap> {
    let (keep, pin, tall, _) = SAVER;
    let mut pixmap = Pixmap::new(((keep + pin) * scale).ceil() as u32, (tall * scale).ceil() as u32)?;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let (back, sign) = if light { (232, 40) } else { (72, 255) };
    paint.set_color(Color::from_rgba8(back, back, back, 255));
    let body = crate::annotate::rounded_rect(0., 0., (keep + pin) * scale, tall * scale, tall * 0.5 * scale)?;
    pixmap.fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);
    paint.set_color(Color::from_rgba8(sign, sign, sign, 60));
    let line = crate::annotate::rounded_rect((keep - 0.5) * scale, 8. * scale, scale, (tall - 16.) * scale, 0.)?;
    pixmap.fill_path(&line, &paint, FillRule::Winding, Transform::identity(), None);
    let font = inter(true)?;
    for (words, middle) in [("Keep", keep * 0.5 + 2.), ("Pin", keep + pin * 0.5 - 2.)] {
        let wide = measure_text(words, 14.5, Some(font));
        draw_text_at(&mut pixmap, font, words, 14.5 * scale, (middle - wide * 0.5) * scale, ((tall * 0.5 + 5.2) * scale).round() as i32, (sign, sign, sign), 1.);
    }
    Some(pixmap)
}

impl Saver {
    /// `Some(true)` once "Pin" was pressed, `Some(false)` for "Keep".
    fn tick(&mut self, answer: Option<&Shown>, click: Option<((i32, i32), (i32, i32))>) -> Option<bool> {
        let place = answer.filter(|s| SAVES && s.is_settled()).map(|s| saver_at(s.rect(), s.unit));
        let pressed = click.zip(self.at).and_then(|((down, up), (l, t, r, b))| {
            let middle = l + ((r - l) as f32 * SAVER.0 / (SAVER.0 + SAVER.1)) as i32;
            let half = |(x, y): (i32, i32)| (x >= l && x < r && y >= t && y < b).then_some(x >= middle);
            half(down).filter(|pin| half(up) == Some(*pin))
        });
        let Some((at, s)) = place.zip(answer).filter(|_| pressed.is_none()) else {
            if self.at.take().is_some() && let Some(panel) = &self.panel { panel.set_visible(false); }
            return pressed;
        };
        if self.panel.is_none() {
            self.panel = Panel::clickable("BUADiveAnswerKeepClass", "BUA Dive Keep").ok();
        }
        if (self.at, self.light) != (Some(at), s.is_light()) && let Some(panel) = &self.panel && let Some(picture) = draw_saver(s.ink.scale, s.is_light()) {
            self.light = s.is_light();
            panel.present_scaled(at.0, at.1, &picture, s.ink.scale / s.grow, 1.);
            panel.raise();
            panel.set_visible(true);
            self.at = Some(at);
        }
        None
    }
}

/// The first part of an answer that is still arriving.
fn layout_start(text: &str) -> String {
    let limit = room().2;
    if count(text) <= limit {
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
    layout_in(text, width, limit, SIZE, false)
}

fn layout_in(text: &str, width: f32, limit: usize, size: f32, soft: bool) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let space = measure_text(" ", size, inter(false));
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
        let mut line = Line { words: Vec::new(), mark, top, tall: LINE, row: false, art: None };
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
            let text = crate::typography::fit(&plain, size, inter(strong), width - indent);
            let mut word = Word { text, bold: strong, x: indent, size, soft: soft && !strong };
            if !line.words.is_empty() {
                word.x = line.right() + space;
                // The width of a finished card is its longest line, so rounding must not break that line.
                if word.x + word.width() > width + 0.1 {
                    word.x = indent;
                    top += LINE;
                    let next = Line { words: Vec::new(), mark: None, top, tall: LINE, row: false, art: None };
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
        let dots = measure_text("…", size, inter(true));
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

    #[test]
    fn keep_and_pin_can_be_read() {
        for light in [false, true] {
            let picture = draw_saver(2., light).unwrap();
            assert_eq!((picture.width(), picture.height()), (224, 56));
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                picture.save_png(std::path::Path::new(&dir).join(format!("slips-saver-{}.png", if light { "light" } else { "dark" }))).unwrap();
            }
        }
    }

    #[test]
    fn keep_and_pin_are_on_the_card_and_never_on_its_words() {
        for (text, unit) in [("42", 1.), ("Short.", 1.5), (ANSWER, 2.), (LIST, 1.25)] {
            let lines = compose(text, WIDTH, MAX_LINES, true);
            let (w, h) = (card_width(&lines), height_for(&lines) + 30.);
            let card = (100, 50, 100 + (w.max(134.) * unit) as i32, 50 + (h * unit) as i32);
            let (l, t, r, b) = saver_at(card, unit);
            assert!(l >= card.0 && r <= card.2 && b <= card.3, "{text}");
            let words = card.1 + ((PAD.1 + lines.last().map_or(0., |l| l.top + l.tall)) * unit) as i32;
            assert!(t >= words, "{text}: {t} {words}");
        }
    }

    #[test]
    fn a_ticked_line_of_a_note_is_quiet_and_only_list_lines_have_boxes() {
        let note = NoteInk::new("**Get the permit**\n- Fill in the form\n- Pay the fee", 250., 12, 1., &[1]).unwrap();
        assert_eq!(note.items.len(), 2);
        let soft = |text: &str| note.ink.lines.iter().flat_map(|l| &l.words).any(|w| w.soft && w.text.contains(text));
        assert!(soft("fee") && !soft("form") && !soft("permit"));
        assert!(note.ink.lines.iter().all(|l| l.right() <= 250.));
        assert!(NoteInk::new("Mango: $4.20\nOrange: $3.50", 250., 12, 1., &[]).unwrap().items.is_empty());
    }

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
        let mut pixmap = glass::draw(None, WIDTH + PAD.0 * 2., height_for(&ink.lines), ink.scale).unwrap();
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
        assert!(reading_time("42") >= Duration::from_secs(4) && reading_time("42") < Duration::from_secs(6));
    }

    #[test]
    fn there_is_time_to_read_a_long_answer() {
        let long = "word ".repeat(100);
        assert!(reading_time(&long) >= Duration::from_secs(30), "200 words a minute");
        assert!(reading_time(&"字".repeat(100)) >= Duration::from_secs(15), "writing without spaces");
        assert!(reading_time(&long.repeat(20)) <= Duration::from_secs(60));
        let graph = reading_time("**Sales grew**\n~~~line\nJan: 1\nFeb: 2\n~~~");
        assert!(graph > Duration::from_secs(9) && graph < Duration::from_secs(14), "{graph:?}");
    }

    #[test]
    fn work_on_something_else_is_noticed_and_a_slip_is_not() {
        let start = Instant::now() + Duration::from_secs(60);
        let look = |work: &mut Work, ms: u64, idle: u64, at: i32, front: isize, command: bool|
            work.begun(start + Duration::from_millis(ms), Duration::from_millis(idle), Some((at, 0)), Some(front), command);
        // Reading: nothing is touched.
        let mut work = Work::default();
        assert!((0..40).all(|i| !look(&mut work, i * 50, 5000 + i * 50, 0, 1, false)));
        // Only the pointer moves.
        assert!((40..80).all(|i| !look(&mut work, i * 50, 0, i as i32, 1, false)));
        // Typing.
        assert!((80..90).any(|i| look(&mut work, i * 50, 0, 79, 1, false)));
        let mut called = Work::default();
        assert!((0..40).all(|i| !look(&mut called, i * 50, 0, 0, 1, true)), "a shortcut may be for us");
        assert!(look(&mut called, 2100, 100, 0, 2, false), "another window");
        let mut own = Work::default();
        assert!(!look(&mut own, 0, 9000, 0, 1, false) && !look(&mut own, 50, 9050, 0, 2, false), "a window that came by itself");
    }

    #[test]
    fn a_card_that_goes_ends_small_in_the_notch() {
        assert_eq!(flight(0., (900, 500), (500, 20)), (1., (900, 500), 1.));
        let (size, at, clear) = flight(1., (900, 500), (500, 20));
        assert!(size < 0.1 && at == (500, 20) && clear < 0.01);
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
    fn the_pen_knows_where_the_words_end() {
        let mut ink = Ink::new(1.).unwrap();
        ink.set(wrap("8/10, a charming place\nThe steering holds it back", WIDTH));
        assert_eq!(ink.reach(), (0., LINE, 0.));
        ink.starts = vec![0.; 2];
        let (top, _, end) = ink.reach();
        assert!(end > 0. && top == 0.);
        ink.start_all(0.);
        assert!(ink.reach().0 >= LINE);
    }

    #[test]
    fn a_large_number_rolls_and_ends_right() {
        let draw = |at: f32| {
            let mut ink = Ink::new(2.).unwrap();
            ink.set(compose("Petrol: TZS 3,608 per litre", WIDTH, MAX_LINES, true));
            ink.start_all(0.);
            let _ = card(&mut ink, at);
            card(&mut ink, at)
        };
        let end = draw(ROLL + 0.01);
        assert!(draw(0.3).data() != end.data(), "it rolls");
        assert!(draw(9.).data() == end.data(), "and stays");
        let mut ink = Ink::new(1.).unwrap();
        ink.set(compose("42", WIDTH, MAX_LINES, true));
        ink.on(true);
        ink.start_all(0.);
        assert!(ink.color.0 < 60 && ink.busy());
    }

    /// Pictures to look at: on a dark and a light page, while it is written, while the dot flies, and with the X.
    #[test]
    fn pictures_of_answers() {
        let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") else { return };
        let mut texts = vec![("fact", "Petrol in Dar es Salaam: TZS 3,608 per litre.\nHighest price allowed since 2 December.\nDown TZS 475 from November."),
            ("rows", "Petrol: TZS 3,608\nDiesel: TZS 3,420\nKerosene: TZS 3,510\nPer litre, since 2 December"),
            ("steps", "**Rain comes from water vapour cooling.**\n1. The sun warms seas and lakes.\n2. Water rises as vapour.\n3. It cools into clouds.\n4. Heavy drops fall as rain."),
            ("plain", "The Create button is in the left sidebar, just below New session.")];
        texts.extend(picture::tests::SAMPLES);
        for (name, text) in texts {
            for (stage, dark) in [("dark", true), ("light", false), ("writing", true), ("flying", true), ("cross", false)] {
                // Every stage of each kind of picture would take many minutes.
                if picture::any(text) && matches!(stage, "flying" | "cross") { continue }
                let scale = 2.;
                let (wide, high) = (900usize, 760usize);
                let mut page = Pixmap::new(wide as u32, high as u32).unwrap();
                page.fill(if dark { Color::from_rgba8(27, 27, 28, 255) } else { Color::from_rgba8(251, 251, 252, 255) });
                let grey = if dark { (150, 150, 156) } else { (80, 84, 92) };
                for row in 0..18 {
                    draw_text_at(&mut page, inter(false).unwrap(), "Text of the page that is behind the answer and goes on for longer", 28., 8., 34 + row * 42, grey, 1.);
                }
                let mut ink = Ink::new(scale).unwrap();
                ink.set(compose(text, WIDTH, MAX_LINES, true));
                let (w, h) = (width_for(&ink.lines), height_for(&ink.lines));
                let at = (100, 50);
                let edge = (SHADOW * scale) as usize;
                let (cw, ch) = (((w * scale) as usize).min(wide - 100 - edge), ((h * scale) as usize).min(high - 50 - edge));
                let behind: Vec<u8> = (0..ch).flat_map(|y| (0..cw).map(move |x| (x, y)))
                    .flat_map(|(x, y)| { let p = page.pixel((at.0 + edge + x) as u32, (at.1 + edge + y) as u32).unwrap(); [p.blue(), p.green(), p.red(), 255] }).collect();
                let glass = Glass::of(&behind, cw, ch);
                ink.on(glass.as_ref().is_some_and(|g| g.light));
                let half = if picture::any(text) { 90 } else { 45 };
                let now = if stage == "writing" { for step in 0..=half { ink.advance(step as f32 / 100.); } half as f32 / 100. } else { ink.start_all(-9.); 0. };
                let body = glass::draw(glass.as_ref(), w, h, scale).unwrap();
                let mut picture = body.clone();
                // The pen needs a few frames to arrive.
                for _ in 0..if stage == "writing" { 6 } else { 2 } {
                    picture = body.clone();
                    let bottom = picture.height() as f32;
                    ink.draw(&mut picture, (SHADOW + PAD.0) * scale, (SHADOW + PAD.1) * scale, bottom, now);
                }
                let (top, tall, end) = ink.reach();
                let corner = (SHADOW + w - CLOCK.0, SHADOW + CLOCK.0);
                if stage != "writing" {
                    let landed = if stage == "flying" { 0.5 } else { 1. };
                    draw_clock(&mut picture, (SHADOW + PAD.0 + end + PEN.1, SHADOW + PAD.1 + top + tall * 0.5), corner, scale, landed, 0.7, ink.color);
                }
                if stage == "cross" {
                    let x = |v: f32| ((v - CROSS - 1.) * scale) as i32;
                    picture.draw_pixmap(x(corner.0), x(corner.1), draw_cross(scale, true).unwrap().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
                page.draw_pixmap(at.0 as i32, at.1 as i32, picture.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                page.save_png(std::path::Path::new(&dir).join(format!("note-{name}-{stage}.png"))).unwrap();
            }
        }
    }
}
