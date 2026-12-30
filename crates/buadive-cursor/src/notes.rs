//! Short notes written beside things on the screen, one after another, each with an arrow to its item.
//! The caller only says which item and which words. This finds the space, draws, follows the items when
//! the page scrolls, and tidies up.
use crate::panel::{animations_on, escape_down, left_pressed, monitor_at, pump_messages, unit_at, window_at, window_place, Panel};
use crate::placement::{block, link, Bounds, ScreenMap, CELL, NOTCH};
use crate::screenshot::capture_without;
use crate::typography::{draw_text, draw_text_at, fit, inter, measure_text};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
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
/// The round number on the corner of a mark.
const BADGE: f32 = 26.;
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
/// However long the voice goes on, notes leave after this.
const MOST_STAY: Duration = Duration::from_secs(45);
/// Marks go softly, in this time.
const FADES: f32 = 150.;
/// How long the tick on a step that was done stays before it fades.
const PRAISE: Duration = Duration::from_millis(420);
const GREEN: (u8, u8, u8) = (34, 160, 92);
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

/// What the user did with the marks of `show_guide`, which count from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// Clicked the marked thing itself. The app got the click as always.
    On(usize),
    /// Clicked something else in the same window.
    Off,
    /// The thing is no longer there, or has no place on the screen.
    Gone(usize),
}

/// How the marks of `show_guide` look and behave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Guiding {
    /// Everything else on that screen goes a little darker, and a click on the mark leaves it there.
    pub dim: bool,
    /// A number on the corner of each mark. A click on one takes all away.
    pub numbers: bool,
    /// The thing changes its looks by itself, like a video, so that does not mean it is gone.
    pub lively: bool,
}

/// Marks that somebody waits for.
struct Guide {
    tell: UnboundedSender<Touch>,
    look: Guiding,
}

enum Command {
    Show(Vec<Note>, bool),
    Guide(Vec<Note>, Guide),
    Clear,
}

static VOICE: OnceLock<fn() -> bool> = OnceLock::new();

/// Tells whether the app speaks now. Notes stay until the sentence about them is over.
pub fn marks_follow_voice(speaking: fn() -> bool) {
    let _ = VOICE.set(speaking);
}

/// Whether notes with so many words have done their work: they had the time to be read, and the voice is
/// over. `silent` is `None` if there was no voice.
fn is_read(shown: Duration, silent: Option<Duration>, words: usize, over: bool) -> bool {
    let words = words as u64;
    let least = if over { (4000 + 700 * words).clamp(8000, 30_000) } else { (1500 + 350 * words).clamp(3500, 16_000) };
    shown >= MOST_STAY || shown >= Duration::from_millis(least) && silent.is_none_or(|s| s >= Duration::from_millis(400))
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
    send(Command::Show(notes, append))?;
    Ok(count)
}

/// Marks for teaching, in place of all others. A note without words is only a mark. The
/// marks stay until the next ones. Tells what the user does with them.
pub fn show_guide(mut notes: Vec<Note>, look: Guiding) -> Result<UnboundedReceiver<Touch>> {
    notes.truncate(MAX_NOTES);
    if notes.is_empty() {
        return Err(anyhow!("There is nothing to mark"));
    }
    let (tell, touches) = unbounded_channel();
    send(Command::Guide(notes, Guide { tell, look }))?;
    Ok(touches)
}

fn send(command: Command) -> Result<()> {
    if SENDER.get().is_none() {
        let (tx, rx) = mpsc::channel();
        if SENDER.set(tx).is_ok() {
            std::thread::Builder::new().name("buadive-notes".into()).spawn(move || run(rx))?;
        }
    }
    SENDER
        .get()
        .and_then(|tx| tx.send(command).ok())
        .ok_or_else(|| anyhow!("Notes could not start"))
}

pub fn clear_notes() {
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Command::Clear);
    }
}

fn run(rx: mpsc::Receiver<Command>) {
    let mut shown: Vec<Shown> = Vec::new();
    // Notes to write, with their number if there are several, and their place among the marks.
    let mut waiting: VecDeque<(Note, Option<usize>, usize)> = VecDeque::new();
    let mut guide: Option<Guide> = None;
    let mut shade: Option<Shade> = None;
    // The button was down at the last look, so it is not a new click.
    let mut held = false;
    let mut screen: Option<Screen> = None;
    let mut checked = Instant::now();
    let mut moved: Option<Instant> = None;
    let mut writing = false;
    let mut leaving: Vec<(Shown, Instant)> = Vec::new();
    // Since when all can be read, and when the app last spoke about it.
    let (mut ready, mut spoke): (Option<Instant>, Option<Instant>) = (None, None);
    loop {
        pump_messages();
        let chasing = moved.is_some_and(|at| at.elapsed() < Duration::from_millis(500));
        let wait = if writing || !leaving.is_empty() || shade.as_ref().is_some_and(|s| s.moving) { 12 } else if !waiting.is_empty() { 1 } else if shown.is_empty() { 150 } else if chasing || guide.is_some() { 15 } else { 50 };
        let mut changed = false;
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Command::Show(notes, append)) => {
                held = left_pressed();
                guide = None;
                if !append {
                    leave(&mut leaving, shown.drain(..));
                    waiting.clear();
                }
                (ready, spoke) = (None, None);
                let several = !append && notes.iter().filter(|n| !n.over).count() > 1;
                waiting.extend(notes.into_iter().enumerate().map(|(i, n)| {
                    let number = (several && !n.over).then_some(i + 1);
                    (n, number, i)
                }));
                screen = None;
                changed = true;
            }
            Ok(Command::Guide(notes, new)) => {
                // Forgets a click from before the marks were there.
                held = left_pressed();
                leave(&mut leaving, shown.drain(..));
                (ready, spoke) = (None, None);
                waiting = notes.into_iter().enumerate().map(|(i, n)| (n, new.look.numbers.then_some(i + 1), i)).collect();
                guide = Some(new);
                screen = None;
                changed = true;
            }
            Ok(Command::Clear) => {
                guide = None;
                leave(&mut leaving, shown.drain(..));
                waiting.clear();
                changed = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let escaped = (!shown.is_empty() || !waiting.is_empty()) && !crate::input::is_synthetic_escape_active() && escape_down();
        // Whoever wanted the marks is gone: stopped, failed or crashed.
        if escaped || guide.as_ref().is_some_and(|g| g.tell.is_closed()) {
            leave(&mut leaving, shown.drain(..));
            waiting.clear();
            guide = None;
            changed = true;
        }
        if shown.iter().all(|s| s.written) && let Some((note, number, place)) = waiting.pop_front() {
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
            let new = screen.as_ref().and_then(|screen| {
                Shown::new(Layout::new(&note, number, screen, &others)?, screen.bounds, place)
            });
            match (new, &guide) {
                (Some(mut new), _) => {
                    if guide.as_ref().is_some_and(|g| g.look.lively) { new.look = None; }
                    shown.push(new);
                    changed = true;
                }
                (None, Some(guide)) => {
                    let _ = guide.tell.send(Touch::Gone(place));
                }
                _ => {}
            }
        }
        for note in shown.iter_mut().filter(|s| !s.written) {
            note.write();
        }
        // Everything but the marked thing goes darker, and stays so from one part to the next.
        let dims = guide.as_ref().is_some_and(|g| g.look.dim);
        let lit = shown.last().filter(|_| dims).map(|lit| (lit.screen, lit.item(), lit.layout.unit));
        if let Some((screen, hole, unit)) = lit && shade.as_ref().is_none_or(|s| s.screen != screen) {
            shade = Shade::new(screen, hole, unit);
            shown.iter().for_each(|s| s.panel.raise());
        }
        if let Some(s) = &mut shade {
            let hole = lit.map(|l| l.1).or((dims && !waiting.is_empty()).then_some(s.hole));
            if !s.frame(hole) { shade = None; }
        }
        leaving.retain(|(s, since)| s.fade(*since));
        let pressed = !shown.is_empty() && left_pressed();
        let click = (pressed && !held).then(crate::input::cursor_pos).flatten();
        held = pressed;
        if let Some(at) = click {
            let under = window_at(at.0, at.1).map(|w| w.1);
            let marks: Vec<Marked> = shown.iter().filter(|s| !s.layout.over).map(Shown::marked).collect();
            match judge(at, under, &marks) {
                // A note has done its work once the user clicked what it points at.
                Some(Touch::On(place)) => {
                    match &guide {
                        Some(g) if g.look.dim => {}
                        Some(g) if g.look.numbers => leave(&mut leaving, shown.drain(..)),
                        // The user sees at once that it was right.
                        Some(_) => for mut done in shown.extract_if(.., |s| s.place == place && !s.layout.over) {
                            done.tick();
                            leaving.push((done, Instant::now() + PRAISE));
                        },
                        None => leave(&mut leaving, shown.extract_if(.., |s| s.place == place && !s.layout.over)),
                    }
                    if let Some(g) = &guide { let _ = g.tell.send(Touch::On(place)); }
                    changed = true;
                }
                Some(other) => if let Some(g) = &guide { let _ = g.tell.send(other); },
                None => {}
            }
        }
        let now_writing = shown.iter().any(|s| !s.written);
        if writing && !now_writing && waiting.is_empty() {
            crate::overlay::pen_done();
        }
        writing = now_writing;
        let before = shown.len();
        if checked.elapsed() >= if chasing { CHASE } else { CHECK } {
            checked = Instant::now();
            let gone = shown.extract_if(.., |s| match s.follow() {
                Item::Same => false,
                Item::Moved => {
                    moved = Some(Instant::now());
                    changed = true;
                    false
                }
                Item::Gone => {
                    if let Some(g) = &guide { let _ = g.tell.send(Touch::Gone(s.place)); }
                    true
                }
            });
            leave(&mut leaving, gone);
        }
        if shown.is_empty() || writing || !waiting.is_empty() {
            ready = None;
        } else {
            let since = *ready.get_or_insert_with(Instant::now);
            if VOICE.get().is_some_and(|speaking| speaking()) { spoke = Some(Instant::now()); }
            let words: usize = shown.iter().flat_map(|s| &s.layout.lines).map(|l| l.split_whitespace().count()).sum();
            let over = shown.iter().any(|s| s.layout.over);
            if words > 0 && is_read(since.elapsed(), spoke.map(|s| s.elapsed()), words, over) {
                match &guide {
                    None => leave(&mut leaving, shown.drain(..)),
                    // The mark waits for the click. Its words have been read.
                    Some(g) if !g.look.dim => {
                        let marks: Vec<Shown> = shown.iter().filter_map(Shown::without_words).collect();
                        if marks.len() == shown.len() { leave(&mut leaving, std::mem::replace(&mut shown, marks)); }
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
        if changed || shown.len() != before {
            *AREAS.lock() = shown.iter().map(Shown::area).collect();
        }
    }
}

fn leave(leaving: &mut Vec<(Shown, Instant)>, gone: impl IntoIterator<Item = Shown>) {
    leaving.extend(gone.into_iter().map(|s| (s, Instant::now())));
}

/// A mark as a click sees it: its place in the list, its area, its window with the main window of that,
/// and whether the window is still there.
type Marked = (usize, Bounds, Option<isize>, bool);

/// What a click at `at` means. `under` is the main window there. Clicks in other windows mean nothing.
fn judge(at: (i32, i32), under: Option<isize>, marks: &[Marked]) -> Option<Touch> {
    let same = |own: Option<isize>| own.is_some() && own == under;
    // The click itself may have closed the window already.
    let hit = marks.iter().find(|(_, area, own, there)| {
        inside(*area, at.0, at.1) && (same(*own) || own.is_none() || under.is_none() || !there)
    });
    match hit {
        Some(mark) => Some(Touch::On(mark.0)),
        None => marks.iter().any(|m| same(m.2)).then_some(Touch::Off),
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
        if note.text.trim().is_empty() {
            return Self::mark(note.target, number, screen);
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

    /// Only an outline, with a number on its corner if there is one.
    fn mark((l, t, r, b): Bounds, number: Option<usize>, screen: &Screen) -> Option<Self> {
        let unit = screen.unit;
        let ring = (RING * unit) as i32;
        let (sl, st, sr, sb) = screen.bounds;
        let target = ((l - ring).max(sl), (t - ring).max(st), (r + ring).min(sr), (b + ring).min(sb));
        if target.2 <= target.0 || target.3 <= target.1 {
            return None;
        }
        let size = (BADGE * unit) as i32;
        let (x, y) = ((target.0 - size / 2).max(sl), (target.1 - size / 2).max(st));
        let body = if number.is_some() { (x, y, x + size, y + size) } else { target };
        let point = middle(target);
        Some(Self { lines: Vec::new(), body, target, link: (point, point), close: true, over: false, number, size: SIZE, unit })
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
        if self.over { 210. } else if letters == 0 { 180. } else { (40. + (letters as f32 + WET) * LETTER).max(SHORTEST) }
    }

    /// Where the pointer writes at this time.
    fn pen(&self, time: f32) -> (i32, i32) {
        let unit = self.unit;
        if self.over {
            let part = step(time, 0., 200.);
            let end = self.body.0 as f32 + (self.body.2 - self.body.0) as f32 * part;
            return (end as i32, (self.body.1 + self.body.3) / 2);
        }
        if self.lines.is_empty() {
            return (self.target.2, self.target.3);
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

    fn draw_mark(&self, time: f32) -> Option<(i32, i32, Pixmap)> {
        let unit = self.unit;
        let margin = (6. * unit).ceil() as i32;
        let (left, top) = (self.body.0.min(self.target.0) - margin, self.body.1.min(self.target.1) - margin);
        let (right, bottom) = (self.body.2.max(self.target.2) + margin, self.body.3.max(self.target.3) + margin);
        let mut pixmap = Pixmap::new((right - left).max(1) as u32, (bottom - top).max(1) as u32)?;
        let part = step(time, 0., 170.);
        // It closes in on the thing, so that the eye goes there.
        let away = (1. - part) * 5. * unit;
        let (x, y) = ((self.target.0 - left) as f32 - away, (self.target.1 - top) as f32 - away);
        let (w, h) = ((self.target.2 - self.target.0) as f32 + away * 2., (self.target.3 - self.target.1) as f32 + away * 2.);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        let path = crate::annotate::rounded_rect(x, y, w, h, 8. * unit)?;
        for (color, width) in [(Color::from_rgba8(255, 255, 255, (120. * part) as u8), 6.), (crate::style::color((255. * part) as u8), 3.)] {
            paint.set_color(color);
            pixmap.stroke_path(&path, &paint, &Stroke { width: width * unit, ..Stroke::default() }, Transform::identity(), None);
        }
        if let Some(number) = self.number && part > 0.5 {
            let size = (self.body.2 - self.body.0) as f32;
            let at = ((self.body.0 - left) as f32 + size / 2., (self.body.1 - top) as f32 + size / 2.);
            for (color, r) in [(Color::from_rgba8(255, 255, 255, 255), size / 2.), (crate::style::color(255), size / 2. - 1.5 * unit)] {
                paint.set_color(color);
                pixmap.fill_path(&PathBuilder::from_circle(at.0, at.1, r)?, &paint, FillRule::Winding, Transform::identity(), None);
            }
            let text = number.to_string();
            let wide = measure_text(&text, SIZE, inter(true)) * unit;
            draw_text(&mut pixmap, inter(true)?, &text, SIZE * unit, (at.0 - wide / 2.).round() as i32, (at.1 + 5.4 * unit) as i32, (255, 255, 255));
        }
        Some((left, top, pixmap))
    }

    /// The mark once its step was done: green, with a tick on its corner.
    fn draw_tick(&self) -> Option<(i32, i32, Pixmap)> {
        let unit = self.unit;
        let r = BADGE * unit / 2.;
        let margin = (r + 4. * unit).ceil() as i32;
        let (l, t, right, b) = self.target;
        let mut pixmap = Pixmap::new((right - l + margin * 2).max(1) as u32, (b - t + margin * 2).max(1) as u32)?;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        let (x, y, w, h) = (margin as f32, margin as f32, (right - l) as f32, (b - t) as f32);
        paint.set_color(Color::from_rgba8(GREEN.0, GREEN.1, GREEN.2, 255));
        pixmap.stroke_path(&crate::annotate::rounded_rect(x, y, w, h, 8. * unit)?, &paint, &Stroke { width: 3. * unit, ..Stroke::default() }, Transform::identity(), None);
        let (cx, cy) = (x + w, y);
        for (color, r) in [((255, 255, 255), r), (GREEN, r - 1.5 * unit)] {
            paint.set_color(Color::from_rgba8(color.0, color.1, color.2, 255));
            pixmap.fill_path(&PathBuilder::from_circle(cx, cy, r)?, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let mut sign = PathBuilder::new();
        sign.move_to(cx - r * 0.38, cy + r * 0.02);
        sign.line_to(cx - r * 0.1, cy + r * 0.3);
        sign.line_to(cx + r * 0.4, cy - r * 0.28);
        paint.set_color(Color::from_rgba8(255, 255, 255, 255));
        let stroke = Stroke { width: 2.2 * unit, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pixmap.stroke_path(&sign.finish()?, &paint, &stroke, Transform::identity(), None);
        Some((l - margin, t - margin, pixmap))
    }

    /// The note `time` milliseconds after it started, with the position of its top left corner.
    fn draw(&self, time: f32) -> Option<(i32, i32, Pixmap)> {
        if self.over {
            return self.draw_on_top(time);
        }
        if self.lines.is_empty() {
            return self.draw_mark(time);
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
    shift: (i32, i32),
    picture: Option<(i32, i32, Pixmap)>,
    since: Instant,
    visible: bool,
    written: bool,
    /// What the item looked like when the note was written.
    look: Option<Look>,
    /// The last check found something else there.
    doubt: bool,
    /// Its number in the list it came with, from 0.
    place: usize,
    /// The window it is in with the main window of that, and where the window was at the last look.
    window: Option<(isize, isize)>,
    frame: Option<Bounds>,
}

impl Shown {
    fn new(layout: Layout, screen: Bounds, place: usize) -> Option<Self> {
        let panel = Panel::new("BUADiveNoteClass", TITLE).ok()?;
        let look = Look::at(layout.target);
        let (x, y) = middle(layout.target);
        let window = window_at(x, y);
        let frame = window.and_then(|w| window_place(w.0));
        Some(Self { place, window, frame, panel, layout, screen, shift: (0, 0), picture: None, since: Instant::now(), visible: false, written: false, look, doubt: false })
    }

    /// Only its mark, at the same place, ready drawn.
    fn without_words(&self) -> Option<Self> {
        let point = middle(self.layout.target);
        let layout = Layout { lines: Vec::new(), body: self.layout.target, target: self.layout.target, link: (point, point), close: true, ..self.layout };
        let panel = Panel::new("BUADiveNoteClass", TITLE).ok()?;
        let look = self.look.as_ref().map(|l| Look { grey: l.grey.clone() });
        let picture = layout.draw(layout.length());
        let mut mark = Self { panel, layout, look, picture, visible: false, written: true, ..*self };
        mark.present();
        Some(mark)
    }

    fn tick(&mut self) {
        self.picture = self.layout.draw_tick();
        self.present();
    }

    /// One step of going away. False when it is gone.
    fn fade(&self, since: Instant) -> bool {
        let left = 1. - since.elapsed().as_secs_f32() * 1000. / FADES;
        let Some((x, y, pixmap)) = self.picture.as_ref().filter(|_| left > 0. && animations_on()) else { return false };
        self.panel.present(x + self.shift.0, y + self.shift.1, pixmap, left);
        true
    }

    fn moved((l, t, r, b): Bounds, (x, y): (i32, i32)) -> Bounds {
        (l + x, t + y, r + x, b + y)
    }

    fn area(&self) -> Bounds {
        Self::moved(self.layout.body, self.shift)
    }

    fn item(&self) -> Bounds {
        Self::moved(self.layout.target, self.shift)
    }

    fn marked(&self) -> Marked {
        let there = self.window.is_none_or(|w| window_place(w.0).is_some());
        (self.place, self.item(), self.window.map(|w| w.1), there)
    }

    fn write(&mut self) {
        let length = self.layout.length();
        let time = if animations_on() { self.since.elapsed().as_secs_f32() * 1000. } else { length };
        let (x, y) = self.layout.pen(time);
        crate::overlay::pen_at(x + self.shift.0, y + self.shift.1);
        self.picture = self.layout.draw(time);
        self.present();
        self.written = time >= length;
    }

    fn present(&mut self) {
        let Some((x, y, pixmap)) = &self.picture else { return };
        self.panel.present(x + self.shift.0, y + self.shift.1, pixmap, 1.);
        if !self.visible {
            self.panel.raise();
            self.panel.set_visible(true);
            self.visible = true;
        }
    }

    /// Moves the note along when its window moves or its page scrolls. It goes when the item is nowhere to be seen, twice
    /// in a row so that a flicker does not count.
    fn follow(&mut self) -> Item {
        if let (Some((window, _)), Some(before)) = (self.window, self.frame) {
            let Some(now) = window_place(window) else { return Item::Gone };
            if now != before {
                let Some((x, y)) = carried(before, now) else { return Item::Gone };
                self.frame = Some(now);
                self.shift = (self.shift.0 + x, self.shift.1 + y);
                let ((l, t, r, b), (sl, st, sr, sb)) = (self.item(), self.screen);
                if l < sl || t < st || r > sr || b > sb {
                    return Item::Gone;
                }
                self.present();
                return Item::Moved;
            }
        }
        let Some(look) = &self.look else { return Item::Same };
        let item = self.item();
        let Some(now) = Look::at(item) else { return Item::Same };
        if look.difference(&now, 0) <= SAME {
            self.doubt = false;
            return Item::Same;
        }
        if let Some(by) = look.find(item, self.screen, self.layout.unit) {
            self.shift.1 += by;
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

/// How far a window went. `None` if its size changed too, because then everything in it may be elsewhere.
fn carried(before: Bounds, now: Bounds) -> Option<(i32, i32)> {
    let size = |b: Bounds| (b.2 - b.0, b.3 - b.1);
    (size(before) == size(now)).then_some((now.0 - before.0, now.1 - before.1))
}

/// Darkens a screen around one thing. The light slides from one thing to the next.
struct Shade {
    panel: Panel,
    screen: Bounds,
    unit: f32,
    picture: Pixmap,
    /// Where the light comes from, where it goes, and where it is.
    from: Bounds,
    hole: Bounds,
    lit: Bounds,
    turned: Instant,
    /// How much of the darkness is there, from 0 to 1.
    level: f32,
    last: Instant,
    moving: bool,
}

/// How dark, out of 255, and how long it takes and how long the light slides, in milliseconds.
const DARKER: u8 = 100;
const DARKENS: f32 = 180.;
const SLIDES: f32 = 240.;

impl Shade {
    fn new(screen: Bounds, hole: Bounds, unit: f32) -> Option<Self> {
        let panel = Panel::new("BUADiveShadeClass", TITLE).ok()?;
        let picture = darkened(screen, hole, unit)?;
        panel.present(screen.0, screen.1, &picture, 0.);
        panel.set_visible(true);
        let now = Instant::now();
        Some(Self { panel, screen, unit, picture, from: hole, hole, lit: hole, turned: now, level: 0., last: now, moving: true })
    }

    /// One step towards the light on `hole`, or towards no darkness at all. False when that is reached.
    fn frame(&mut self, hole: Option<Bounds>) -> bool {
        let passed = self.last.elapsed().as_secs_f32() * 1000.;
        self.last = Instant::now();
        if let Some(hole) = hole.filter(|h| *h != self.hole) {
            (self.from, self.hole, self.turned) = (self.lit, hole, self.last);
        }
        let way = if animations_on() { step(self.turned.elapsed().as_secs_f32() * 1000., 0., SLIDES) } else { 1. };
        let change = if animations_on() { passed / DARKENS } else { 1. };
        let level = (self.level + if hole.is_some() { change } else { -change }).clamp(0., 1.);
        let lit = between(self.from, self.hole, way);
        if lit != self.lit {
            relight(&mut self.picture, self.screen, Some(self.lit), lit, self.unit);
        }
        if lit != self.lit || level != self.level {
            self.panel.present(self.screen.0, self.screen.1, &self.picture, level);
        }
        (self.lit, self.level) = (lit, level);
        self.moving = way < 1. || level != if hole.is_some() { 1. } else { 0. };
        hole.is_some() || level > 0.
    }
}

fn between(a: Bounds, b: Bounds, part: f32) -> Bounds {
    let mix = |a: i32, b: i32| a + ((b - a) as f32 * part).round() as i32;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), mix(a.3, b.3))
}

fn darkened(screen: Bounds, hole: Bounds, unit: f32) -> Option<Pixmap> {
    let mut dark = Pixmap::new((screen.2 - screen.0).max(1) as u32, (screen.3 - screen.1).max(1) as u32)?;
    dark.fill(Color::from_rgba8(6, 12, 14, DARKER));
    relight(&mut dark, screen, None, hole, unit);
    Some(dark)
}

/// Darkens the `old` place again and lights another one, without drawing the whole screen.
fn relight(dark: &mut Pixmap, screen: Bounds, old: Option<Bounds>, hole: Bounds, unit: f32) {
    let on_it = |b: Bounds| ((b.0 - screen.0) as f32, (b.1 - screen.1) as f32, (b.2 - screen.0) as f32, (b.3 - screen.1) as f32);
    let mut paint = Paint { blend_mode: tiny_skia::BlendMode::Source, ..Paint::default() };
    paint.set_color_rgba8(6, 12, 14, DARKER);
    if let Some(rect) = old.map(on_it).and_then(|(l, t, r, b)| tiny_skia::Rect::from_ltrb(l - 1., t - 1., r + 1., b + 1.)) {
        dark.fill_rect(rect, &paint, Transform::identity(), None);
    }
    let (l, t, r, b) = on_it(hole);
    if let Some(path) = crate::annotate::rounded_rect(l, t, r - l, b - t, 8. * unit) {
        let clear = Paint { blend_mode: tiny_skia::BlendMode::Clear, anti_alias: true, ..Paint::default() };
        dark.fill_path(&path, &clear, FillRule::Winding, Transform::identity(), None);
    }
}

/// A place on the screen and what it looked like, to find it again after scrolling.
pub(crate) struct Spot {
    area: Bounds,
    look: Look,
}

impl Spot {
    pub fn at(area: Bounds) -> Option<Self> {
        Some(Self { area, look: Look::at(area)? })
    }

    /// Where it is now, if it can be seen.
    pub fn now(&self) -> Option<Bounds> {
        if self.look.difference(&Look::at(self.area)?, 0) <= SAME {
            return Some(self.area);
        }
        let (x, y) = middle(self.area);
        let screen = monitor_at(x, y)?;
        let by = self.look.find(self.area, screen, unit_at(x, y))?;
        let area = Shown::moved(self.area, (0, by));
        (area.1 >= screen.1 && area.3 <= screen.3).then_some(area)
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

    fn save(page: &Pixmap, name: &str) {
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            page.save_png(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }

    #[test]
    fn a_step_that_was_done_gets_a_tick() {
        let (mut page, items) = page();
        let screen = screen(&page);
        let layout = Layout::new(&Note { target: items[0], text: "Click Insert".into(), over: false }, None, &screen, &[]).unwrap();
        let (x, y, tick) = layout.draw_tick().unwrap();
        assert!(tick.pixels().iter().filter(|p| p.green() > 120 && p.red() < 80 && p.alpha() == 255).count() > 100);
        assert!(x < items[0].0 && y < items[0].1);
        put(&mut page, (x, y, tick));
        save(&page, "lesson-tick.png");
    }

    fn put(page: &mut Pixmap, (x, y, part): (i32, i32, Pixmap)) {
        page.draw_pixmap(x, y, part.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
    }

    #[test]
    fn a_click_is_judged_by_its_place_and_window() {
        let marks = [(0, (100, 100, 200, 130), Some(7), true), (1, (100, 200, 200, 230), Some(7), true)];
        assert_eq!(judge((150, 110), Some(7), &marks), Some(Touch::On(0)));
        assert_eq!(judge((150, 210), Some(7), &marks), Some(Touch::On(1)));
        assert_eq!(judge((400, 400), Some(7), &marks), Some(Touch::Off));
        assert_eq!(judge((400, 400), Some(8), &marks), None, "another window is not a mistake");
        assert_eq!(judge((150, 110), Some(8), &marks), None, "another window covers it");
        assert_eq!(judge((400, 400), None, &marks), None);
        let closed = [(0, (100, 100, 200, 130), Some(7), false)];
        assert_eq!(judge((150, 110), Some(8), &closed), Some(Touch::On(0)), "the click closed the window");
        let unknown = [(0, (100, 100, 200, 130), None, true)];
        assert_eq!(judge((150, 110), Some(8), &unknown), Some(Touch::On(0)));
        assert_eq!(judge((1, 1), Some(8), &unknown), None);
    }

    #[test]
    fn a_mark_goes_along_with_its_window() {
        assert_eq!(carried((10, 20, 510, 420), (60, 10, 560, 410)), Some((50, -10)));
        assert_eq!(carried((10, 20, 510, 420), (0, 0, 1280, 720)), None, "everything in it may have moved");
        assert_eq!(Shown::moved((1, 2, 3, 4), (10, -2)), (11, 0, 13, 2));
    }

    #[test]
    fn a_lesson_marks_one_thing_with_or_without_words() {
        let (page, items) = page();
        let screen = screen(&page);
        for (text, name) in [("Click this one. It starts a new letter.", "lesson.png"), ("", "lesson-known.png")] {
            let mut page = page.clone();
            let layout = Layout::new(&Note { target: items[2], text: text.into(), over: false }, None, &screen, &[]).unwrap();
            assert!(inside(layout.target, items[2].0, items[2].1) && layout.lines.is_empty() == text.is_empty());
            let mark = layout.draw(layout.length()).unwrap();
            let middle = middle(items[2]);
            let inner = mark.2.pixel((middle.0 - mark.0) as u32, (middle.1 - mark.1) as u32).unwrap();
            assert_eq!(inner.alpha(), 0, "the thing itself stays free");
            put(&mut page, mark);
            save(&page, name);
        }
    }

    #[test]
    fn numbers_sit_on_the_corners() {
        let (mut page, items) = page();
        let screen = screen(&page);
        for (i, item) in [0, 2, 7].into_iter().enumerate() {
            let layout = Layout::new(&Note { target: items[item], text: String::new(), over: false }, Some(i + 1), &screen, &[]).unwrap();
            assert!(layout.body.0 < items[item].0 && layout.body.1 < items[item].1);
            assert!(layout.body.2 <= items[item].0 + 12, "the number covers the words");
            put(&mut page, layout.draw(layout.length()).unwrap());
        }
        save(&page, "choose.png");
        let corner = Layout::new(&Note { target: (0, 0, 60, 20), text: String::new(), over: false }, Some(1), &screen, &[]).unwrap();
        assert!(corner.body.0 >= 0 && corner.body.1 >= 0);
        assert!(Layout::new(&Note { target: (W + 9, 0, W + 60, 20), text: String::new(), over: false }, None, &screen, &[]).is_none());
    }

    #[test]
    fn one_part_is_lit_and_the_rest_is_darker() {
        let (page, items) = page();
        let screen = screen(&page);
        for (text, name) in [("This part keeps your letters", "part.png"), ("", "best.png")] {
            let mut page = page.clone();
            let layout = Layout::new(&Note { target: items[7], text: text.into(), over: false }, None, &screen, &[]).unwrap();
            let dark = darkened(screen.bounds, layout.target, 1.).unwrap();
            let (x, y) = middle(items[7]);
            assert_eq!(dark.pixel(x as u32, y as u32).unwrap().alpha(), 0);
            assert_eq!(dark.pixel(5, 5).unwrap().alpha(), DARKER);
            put(&mut page, (0, 0, dark));
            put(&mut page, layout.draw(layout.length()).unwrap());
            save(&page, name);
        }
    }

    #[test]
    fn the_light_slides_without_a_trace() {
        let (a, b) = ((100, 100, 300, 200), (500, 300, 640, 420));
        let mut dark = darkened((0, 0, W, H), a, 1.).unwrap();
        let mut lit = a;
        for i in 1..=10 {
            let next = between(a, b, i as f32 / 10.);
            relight(&mut dark, (0, 0, W, H), Some(lit), next, 1.);
            lit = next;
        }
        assert_eq!(lit, b);
        assert!(dark.data() == darkened((0, 0, W, H), b, 1.).unwrap().data());
    }

    #[test]
    fn notes_leave_once_they_were_read_or_spoken() {
        let s = Duration::from_secs;
        assert!(!is_read(s(3), None, 4, false) && is_read(s(4), None, 4, false));
        assert!(!is_read(s(9), None, 40, false) && is_read(s(16), None, 400, false), "never for long");
        assert!(!is_read(s(20), Some(s(0)), 4, false), "the voice still speaks about it");
        assert!(is_read(s(20), Some(s(1)), 4, false));
        assert!(is_read(MOST_STAY, Some(s(0)), 4, false), "a voice without an end keeps nothing");
        assert!(!is_read(s(7), None, 2, true) && is_read(s(30), None, 200, true));
    }

    /// The real thing on a real screen: nothing stays behind.
    #[test]
    #[cfg(windows)]
    fn marks_always_leave() {
        let until = |there: bool, limit: u64| {
            let start = Instant::now();
            while areas().is_empty() == there {
                assert!(start.elapsed() < Duration::from_secs(limit), "marks on the screen: {}", !there);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        let note = |text: &str| vec![Note { target: (200, 200, 320, 240), text: text.into(), over: false }];
        // The lesson ends in any way, also by a crash.
        let lesson = show_guide(note("Click this one"), Guiding { dim: true, ..Guiding::default() }).unwrap();
        until(true, 20);
        drop(lesson);
        until(false, 2);
        // A new request or "stop".
        show_notes(note("Here it is"), false).unwrap();
        until(true, 20);
        clear_notes();
        until(false, 2);
        // Nobody does anything.
        show_notes(note("Here it is"), false).unwrap();
        until(true, 20);
        until(false, 10);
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
