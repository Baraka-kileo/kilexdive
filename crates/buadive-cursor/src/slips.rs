//! The user's notes on the screen. They live in a drop beside the notch, which opens into all of them. One
//! that was clicked sits at the bottom right until it is closed. Reminders come out of the same drop.
//! A note takes clicks only while the user's own mouse is on it, so it never stands in the way of ours.
use crate::caption::{has_picture, note_words, NoteInk, SHADOW};
use crate::panel::{animations_on, escape_down, left_down, monitor_at, pump_messages, take_click, toast_top, work_area_at, Panel};
use crate::placement::Bounds;
use crate::typography::{draw_text_at, fit, inter, measure_text};
use buadive_core::kept::{self, Ask, Note};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

type Rgb = (u8, u8, u8);
type Area = (f32, f32, f32, f32);

/// The papers, by `Note::color`.
pub const PAPERS: [Rgb; kept::COLORS as usize] = [(255, 217, 120), (255, 179, 213), (168, 235, 197), (205, 191, 255), (177, 206, 253)];
pub const PAPER_INK: Rgb = (24, 24, 27);

pub fn paper_color(color: u8) -> Rgb {
    PAPERS[usize::from(color) % PAPERS.len()]
}

/* All sizes are in units. */
const SLIP: f32 = 280.;
const PAD: (f32, f32) = (17., 14.);
const FOOT: f32 = 22.;
const SMALL: f32 = 13.;
const ROUND: f32 = 18.;
const BOX: f32 = 17.;
const CROSS: f32 = 26.;
const LINES: usize = 12;
/// The open drop.
const COLUMN: f32 = 300.;
const AROUND: f32 = 16.;
const BETWEEN: f32 = 12.;
const HEAD: f32 = 56.;
const TALLEST: f32 = 580.;
/// The drop floats this far from the notch.
const APART: f32 = 6.;
const EDGE: f32 = 14.;
/// Notes in view at the same time, without those the user put somewhere.
const MOST: usize = 3;
const LABEL_TIME: Duration = Duration::from_millis(3200);
const LEAVE: f32 = 0.26;
/// How long the drop hangs on to the notch while it comes out.
const NECK: f32 = 0.5;
const SNOOZE: i64 = 60;

enum Message {
    /// The notch moved.
    Moved,
    /// A note was kept. The drop says these words for a moment.
    Kept(String, String),
    /// Notes were changed somewhere else.
    Changed,
    /// Puts a note in view, coming from a place on the screen.
    Pin(String, Option<Bounds>),
    Open,
}

/// Where the notch is, and its scale. `None` while it is hidden.
static NOTCH: Mutex<Option<(Bounds, f32)>> = Mutex::new(None);
static AREAS: Mutex<Vec<Bounds>> = Mutex::new(Vec::new());
static SENDER: OnceLock<mpsc::Sender<Message>> = OnceLock::new();
static ALL: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// The scale that was used last, for a screen without a notch.
static SCALE: AtomicU32 = AtomicU32::new(0);

/// Shows the notes that were kept before. `all` opens the page with every note.
pub fn start(all: impl Fn() + Send + Sync + 'static) {
    let _ = ALL.set(Box::new(all));
    // macOS panels cannot be clicked yet. There, notes are kept and can be asked for.
    if cfg!(target_os = "macos") || SENDER.get().is_some() { return; }
    let (tx, rx) = mpsc::channel();
    match std::thread::Builder::new().name("buadive-slips".into()).spawn(move || run(rx)) {
        Ok(_) => { let _ = SENDER.set(tx); }
        Err(e) => tracing::warn!("Notes could not be shown: {e}"),
    }
}

fn send(message: Message) {
    if let Some(tx) = SENDER.get() { let _ = tx.send(message); }
}

/// Called with every picture of the notch, and with `None` when it is hidden.
pub fn notch_at(place: Option<(Bounds, f32)>) {
    let mut old = NOTCH.lock();
    if *old != place {
        *old = place;
        drop(old);
        send(Message::Moved);
    }
}

/// Whether the bar is in the lower half of its screen.
fn is_low(bar: Bounds) -> bool {
    monitor_at((bar.0 + bar.2) / 2, (bar.1 + bar.3) / 2).is_some_and(|m| bar.1 + bar.3 > m.1 + m.3)
}

/// The part of a screen that belongs to the bar: at the top, or around it when it is at the bottom.
pub(crate) fn bar_room(screen: Bounds, half: i32, high: i32) -> Bounds {
    let (left, top, right, bottom) = screen;
    let centre = (left + right) / 2;
    match *NOTCH.lock() {
        Some((bar, _)) if bar.0 < right && bar.2 > left && is_low(bar) => (centre - half, bar.1.min(bottom - high), centre + half, bottom),
        _ => (centre - half, top, centre + half, top + high),
    }
}

/// Just beside the bar, on the side of the work.
pub(crate) fn beside_bar(screen: Bounds, away: i32) -> (i32, i32) {
    let centre = (screen.0 + screen.2) / 2;
    match *NOTCH.lock() {
        Some((bar, _)) if bar.0 < screen.2 && bar.2 > screen.0 && is_low(bar) => (centre, bar.1 - away / 2),
        _ => (centre, screen.1 + away),
    }
}

/// Whether a click would land on a note now, because the user's mouse is on it.
static TAKES: AtomicBool = AtomicBool::new(false);
/// Until when notes take no clicks at all, because one of ours is on its way.
static ASIDE: Mutex<Option<Instant>> = Mutex::new(None);

/// Called before we click ourselves. Notes let that click through to what is under them.
pub(crate) fn let_clicks_through() {
    if !TAKES.load(Ordering::Acquire) { return; }
    *ASIDE.lock() = Some(Instant::now() + Duration::from_millis(400));
    send(Message::Moved);
    let start = Instant::now();
    while TAKES.load(Ordering::Acquire) && start.elapsed() < Duration::from_millis(150) { std::thread::sleep(Duration::from_millis(2)); }
}

/// Where notes are now, so that answers keep clear of them.
pub(crate) fn areas() -> Vec<Bounds> {
    AREAS.lock().clone()
}

/// Notes were changed on their page.
pub fn refresh() {
    send(Message::Changed);
}

pub fn put_in_view(id: &str) {
    send(Message::Pin(id.to_owned(), None));
}

/// Keeps a note, and lets the drop say so. Returns what went wrong, or nothing.
pub fn keep(text: &str, from: &str, remind: Option<chrono::DateTime<chrono::Utc>>, label: &str) -> Result<String, String> {
    let note = kept::add(text, from, remind).map_err(|e| format!("I could not keep that: {e}"))?;
    send(Message::Kept(note.id.clone(), label.to_owned()));
    Ok(note.id)
}

/// Keeps the answer on the screen. With `place` it stays in view, and comes from there.
pub(crate) fn keep_answer(text: &str, place: Option<Bounds>) -> Result<(), String> {
    let id = keep(text, &crate::panel::front_title(), None, "Kept")?;
    if let Some(place) = place { send(Message::Pin(id, Some(place))); }
    Ok(())
}

/// Keeps the answer that is shown in the bar.
pub fn keep_from_bar(text: &str, pin: bool) -> Result<(), String> {
    let id = keep(text, &crate::panel::front_title(), None, "Kept")?;
    if pin { put_in_view(&id); }
    Ok(())
}

/// Does what was said about notes. Returns words to show, if the notes themselves do not say it.
pub fn carry_out(ask: Ask) -> String {
    let no_words = |done: Result<(), String>| done.err().unwrap_or_default();
    match ask {
        Ask::Add(text) => no_words(keep(&text, "", None, "Kept").map(|_| ())),
        Ask::Remind(text, Some(at)) => {
            no_words(keep(&text, "", Some(at.with_timezone(&chrono::Utc)), &kept::day_and_time(at, chrono::Local::now())).map(|_| ()))
        }
        Ask::Remind(text, None) => match keep(&text, "", None, "Kept") {
            Ok(_) => "I kept that as a note. To be reminded, say a time too, like “Remind me Friday at 9 to call Sam”.".into(),
            Err(e) => e,
        },
        Ask::Keep | Ask::Pin => match crate::caption::last_answer() {
            Some(text) => {
                let pin = (ask == Ask::Pin).then(|| crate::caption::area().unwrap_or_default());
                crate::caption::clear_caption();
                no_words(keep_answer(&text, pin))
            }
            None => "There is no answer to keep yet.".into(),
        },
        Ask::Find(about) => {
            let found = kept::find(&about);
            if found.is_empty() { return format!("I found no note about {about}."); }
            let now = chrono::Local::now();
            found.iter().take(3).map(|n| match n.remind {
                Some(at) => format!("{}\nI will remind you: {}", n.text, kept::day_and_time(at.with_timezone(&chrono::Local), now)),
                None => n.text.clone(),
            }).collect::<Vec<_>>().join("\n\n")
        }
        Ask::Show => {
            if in_drop().is_empty() { return "You have no notes yet. Say “Note”, and then what to keep.".into(); }
            send(Message::Open);
            String::new()
        }
    }
}

/// Every note but those whose reminder is done.
fn in_drop() -> Vec<Note> {
    kept::list().into_iter().filter(|n| !n.over).collect()
}

/// What a click does.
#[derive(Debug, Clone, PartialEq)]
enum Act {
    Note(String),
    Tick(String, usize),
    Back(String),
    All,
    Close,
    Done(String),
    Later(String),
}

fn fill(to: &mut Pixmap, (l, t, r, b): Area, round: f32, scale: f32, color: Color) {
    let paint = { let mut p = Paint { anti_alias: true, ..Paint::default() }; p.set_color(color); p };
    if let Some(path) = crate::annotate::rounded_rect(l * scale, t * scale, (r - l) * scale, (b - t) * scale, round * scale) {
        to.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn solid((r, g, b): Rgb) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

#[allow(clippy::too_many_arguments)]
fn write(to: &mut Pixmap, words: &str, size: f32, bold: bool, x: f32, base: f32, scale: f32, color: Rgb, opacity: f32) {
    if let Some(font) = inter(bold) { draw_text_at(to, font, words, size * scale, x * scale, (base * scale).round() as i32, color, opacity); }
}

fn lines(to: &mut Pixmap, points: &[[(f32, f32); 2]], wide: f32, scale: f32, color: Color) {
    let mut path = PathBuilder::new();
    for [a, b] in points {
        path.move_to(a.0 * scale, a.1 * scale);
        path.line_to(b.0 * scale, b.1 * scale);
    }
    let paint = { let mut p = Paint { anti_alias: true, ..Paint::default() }; p.set_color(color); p };
    if let Some(path) = path.finish() {
        to.stroke_path(&path, &paint, &Stroke { width: wide * scale, line_cap: LineCap::Round, ..Stroke::default() }, Transform::identity(), None);
    }
}

/// One note, ready to be drawn.
struct Paper {
    note: Note,
    ink: NoteInk,
    width: f32,
    height: f32,
}

/// The first line of several is the title, unless the words have their own form.
fn titled(text: &str) -> String {
    let Some((first, rest)) = text.trim().split_once('\n') else { return text.to_owned() };
    let plain = !first.trim_start().starts_with(['#', '*', '-', '|', '~', '•']) && !first.contains("**") && !first.contains(": ")
        && !first.trim_start().starts_with(|c: char| c.is_ascii_digit()) && first.chars().count() < 70;
    if plain { format!("**{}**\n{rest}", first.trim().trim_end_matches(':')) } else { text.to_owned() }
}

impl Paper {
    /// `whole` also shows a picture, which needs a wider paper.
    fn new(note: &Note, width: f32, whole: bool, scale: f32) -> Option<Self> {
        let art = has_picture(&note.text);
        let (text, width) = if art && whole { (note.text.clone(), width.max(NoteInk::WIDEST + PAD.0 * 2.)) } else if art { (note_words(&note.text), width) } else { (note.text.clone(), width) };
        let text = if text.trim().is_empty() { "A picture".to_owned() } else { titled(&text) };
        let ink = NoteInk::new(&text, width - PAD.0 * 2., LINES, scale, &note.done)?;
        let height = PAD.1 + ink.height + 7. + FOOT + 8.;
        Some(Self { note: note.clone(), ink, width, height })
    }

    fn draw(&mut self, to: &mut Pixmap, x: f32, y: f32, scale: f32, closes: bool, acts: &mut Vec<(Area, Act)>) {
        let paper = paper_color(self.note.color);
        fill(to, (x, y, x + self.width, y + self.height), ROUND, scale, solid(paper));
        self.ink.draw(to, (x + PAD.0) * scale, (y + PAD.1) * scale);
        for (i, (top, bottom)) in self.ink.items.iter().enumerate() {
            let (l, t) = (x + PAD.0, y + PAD.1 + top + 4.);
            let area = (l, t, l + BOX, t + BOX);
            let ink = solid(PAPER_INK);
            fill(to, area, 5.5, scale, ink);
            if self.note.done.contains(&i) {
                lines(to, &[[(l + 4.4, t + 9.), (l + 7.4, t + 12.)], [(l + 7.4, t + 12.), (l + 12.8, t + 5.6)]], 2., scale, solid(paper));
            } else {
                fill(to, (l + 1.8, t + 1.8, l + BOX - 1.8, t + BOX - 1.8), 4., scale, solid(paper));
            }
            acts.push(((x + 6., y + PAD.1 + top, x + self.width - 6., y + PAD.1 + bottom), Act::Tick(self.note.id.clone(), i)));
        }
        let now = chrono::Local::now();
        let foot = match self.note.remind {
            Some(at) => format!("Reminds you: {}", kept::day_and_time(at.with_timezone(&chrono::Local), now)),
            None if !self.note.from.is_empty() => self.note.from.clone(),
            None => kept::day_and_time(self.note.at.with_timezone(&chrono::Local), now),
        };
        let room = self.width - PAD.0 * 2. - if closes { CROSS } else { 0. };
        let base = y + self.height - 15.;
        write(to, &fit(&foot, SMALL, inter(false), room), SMALL, false, x + PAD.0, base, scale, PAPER_INK, 0.74);
        if closes {
            let (cx, cy) = (x + self.width - 21., base - 4.5);
            lines(to, &[[(cx - 4.2, cy - 4.2), (cx + 4.2, cy + 4.2)], [(cx + 4.2, cy - 4.2), (cx - 4.2, cy + 4.2)]], 1.7, scale, solid(PAPER_INK));
            acts.push(((cx - CROSS * 0.5, cy - CROSS * 0.5, cx + CROSS * 0.5, cy + CROSS * 0.5), Act::Back(self.note.id.clone())));
        } else {
            acts.push(((x, y, x + self.width, y + self.height), Act::Note(self.note.id.clone())));
        }
    }
}

/// What is inside the opened drop.
struct Sheet {
    picture: Pixmap,
    size: (f32, f32),
    /// The first one that fits a click counts.
    acts: Vec<(Area, Act)>,
}

fn canvas(size: (f32, f32), scale: f32) -> Option<Pixmap> {
    Pixmap::new((size.0 * scale).ceil() as u32, (size.1 * scale).ceil() as u32)
}

fn button(to: &mut Pixmap, words: &str, right: f32, top: f32, tall: f32, scale: f32, back: Rgb, ink: Rgb) -> Area {
    let wide = measure_text(words, 15., inter(true)) + 28.;
    let area = (right - wide, top, right, top + tall);
    fill(to, area, 12., scale, solid(back));
    write(to, words, 15., true, area.0 + 14., top + tall * 0.5 + 5.3, scale, ink, 1.);
    area
}

const QUIET: Rgb = (42, 41, 48);
const LIGHT: Rgb = (248, 250, 250);

/// The newest notes that fit, on two columns.
fn sheet_of(notes: &[Note], tallest: f32, scale: f32) -> Option<Sheet> {
    let wide = AROUND * 2. + COLUMN * 2. + BETWEEN;
    let single = notes.len() == 1;
    let mut ends = [HEAD; 2];
    let mut placed = Vec::new();
    for note in notes {
        let Some(paper) = Paper::new(note, if single { COLUMN * 2. + BETWEEN } else { COLUMN }, false, scale) else { continue };
        let column = usize::from(ends[1] < ends[0]);
        let (x, y) = (AROUND + column as f32 * (COLUMN + BETWEEN), ends[column]);
        if y + paper.height + AROUND > tallest && !placed.is_empty() { break; }
        ends[column] = y + paper.height + BETWEEN;
        placed.push((paper, x, y));
    }
    let tall = if placed.is_empty() { HEAD + 40. } else { ends[0].max(ends[1]) - BETWEEN + AROUND };
    let size = (wide, tall);
    let mut picture = canvas(size, scale)?;
    let mut acts = Vec::new();
    write(&mut picture, "Notes", 20., true, AROUND + 6., 35., scale, LIGHT, 1.);
    write(&mut picture, "Click one to put it on your screen", 14., false, AROUND + 76., 34.5, scale, LIGHT, 0.66);
    let close = button(&mut picture, "Close", wide - AROUND, 11., 34., scale, QUIET, LIGHT);
    let all = button(&mut picture, "See all", close.0 - 8., 11., 34., scale, QUIET, LIGHT);
    acts.extend([(close, Act::Close), (all, Act::All)]);
    if placed.is_empty() {
        write(&mut picture, "All your notes are on the screen already.", 15., false, AROUND + 6., HEAD + 16., scale, LIGHT, 0.7);
    }
    for (mut paper, x, y) in placed {
        paper.draw(&mut picture, x, y, scale, false, &mut acts);
    }
    Some(Sheet { picture, size, acts })
}

fn reminder_of(note: &Note, scale: f32) -> Option<Sheet> {
    let words = fit(&note_words(&note.text).lines().next().unwrap_or("").replace("**", ""), 17., inter(true), 330.);
    let under = format!("You asked me to remind you. {}", note.remind.map(|at| kept::day_and_time(at.with_timezone(&chrono::Local), chrono::Local::now())).unwrap_or_default());
    let text = measure_text(&words, 17., inter(true)).max(measure_text(&under, 14., inter(false)));
    let buttons = measure_text("Done", 15., inter(true)) + measure_text("In an hour", 15., inter(true)) + 56. + 8.;
    let size = (20. + text + 22. + buttons + 14., 74.);
    let mut picture = canvas(size, scale)?;
    write(&mut picture, &words, 17., true, 20., 33., scale, LIGHT, 1.);
    write(&mut picture, &under, 14., false, 20., 54., scale, LIGHT, 0.7);
    let later = button(&mut picture, "In an hour", size.0 - 14., 16., 42., scale, QUIET, LIGHT);
    let done = button(&mut picture, "Done", later.0 - 8., 16., 42., scale, paper_color(note.color), PAPER_INK);
    Some(Sheet { picture, size, acts: vec![(done, Act::Done(note.id.clone())), (later, Act::Later(note.id.clone()))] })
}

/// The black shape beside or below the notch.
#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Gone,
    Drop,
    /// The drop says something for a moment, and a click on it shows that note.
    Label(String, String),
    Open,
    Remind(String),
}

/// Towards a goal, a little too far, and back.
fn spring(at: &mut f32, speed: &mut f32, goal: f32, dt: f32) {
    const STEPS: i32 = 8;
    let dt = dt / STEPS as f32;
    for _ in 0..STEPS {
        *speed += ((goal - *at) * 420. - *speed * 33.) * dt;
        *at += *speed * dt;
    }
}

struct Top {
    panel: Panel,
    mode: Mode,
    /// Since when it has this mode, and when the last note came in.
    since: Instant,
    popped: Option<Instant>,
    /// Left, top, width and height on the screen, in pixels.
    at: [f32; 4],
    speed: [f32; 4],
    sheet: Option<Sheet>,
    shown: bool,
    through: bool,
    still: bool,
    count: usize,
    color: u8,
}

/// The notch, or its place at the top of the screen while it is hidden.
fn home() -> (Bounds, f32, bool) {
    if let Some((at, scale)) = *NOTCH.lock() {
        SCALE.store(scale.to_bits(), Ordering::Relaxed);
        return (at, scale, true);
    }
    let (l, t, r, _) = crate::panel::active_monitor();
    let scale = match f32::from_bits(SCALE.load(Ordering::Relaxed)) { s if s >= 1. => s, _ => crate::panel::unit_at((l + r) / 2, t).clamp(1., 2.5) };
    let (middle, top) = ((l + r) / 2, t + (6. * scale) as i32);
    ((middle, top, middle, top + (26. * scale) as i32), scale, false)
}

impl Top {
    fn set(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.since = Instant::now();
            self.still = false;
        }
    }

    fn goal(&self, notch: Bounds, scale: f32) -> [f32; 4] {
        let (l, t, r, b) = (notch.0 as f32, notch.1 as f32, notch.2 as f32, notch.3 as f32);
        let row = (b - t).min(42. * scale);
        let side = row.min(34. * scale);
        let low = is_low(notch);
        // A bar at the bottom grows upwards, so its lowest line stays where it is.
        let y = if low { b - row } else { t } + (row - side) * 0.5;
        match &self.mode {
            Mode::Gone => [r - side, y, side, side],
            Mode::Drop => [r + APART * scale, y, side, side],
            Mode::Label(_, words) => [r + APART * scale, y, side + (measure_text(words, 15., inter(true)) + 12.) * scale, side],
            Mode::Open | Mode::Remind(_) => {
                let (w, h) = self.sheet.as_ref().map_or((200., 60.), |s| s.size);
                let screen = monitor_at((notch.0 + notch.2) / 2, notch.1).unwrap_or(notch);
                let edge = 8. * scale;
                let x = ((l + r - w * scale) * 0.5).min(screen.2 as f32 - edge - w * scale).max(screen.0 as f32 + edge);
                let y = if low { (t - (APART + h) * scale).max(screen.1 as f32 + edge) } else { b + APART * scale };
                [x, y, w * scale, h * scale]
            }
        }
    }

    /// Moves it and draws it if anything changed. Returns whether it still moves.
    fn step(&mut self, notch: Bounds, scale: f32, dt: f32) -> bool {
        let goal = self.goal(notch, scale);
        let calm = !animations_on();
        let mut resting = true;
        for (i, goal) in goal.into_iter().enumerate() {
            spring(&mut self.at[i], &mut self.speed[i], goal, dt);
            if calm || (self.at[i] - goal).abs() < 0.4 && self.speed[i].abs() < 8. { (self.at[i], self.speed[i]) = (goal, 0.); } else { resting = false; }
        }
        let age = self.since.elapsed().as_secs_f32();
        let popping = self.popped.is_some_and(|at| at.elapsed().as_secs_f32() < 0.5);
        let moving = !(resting && age > 0.6 && !popping);
        if !moving && self.still { return false; }
        self.still = !moving;
        if self.mode == Mode::Gone && !moving {
            if self.shown { self.panel.set_visible(false); self.shown = false; }
            return false;
        }
        let opacity = if self.mode == Mode::Gone { (1. - age / 0.2).max(0.) } else { 1. };
        if let Some((picture, left)) = draw_top(self, notch, scale, if calm { 9. } else { age }) {
            self.panel.present_scaled((self.at[0] - left).round() as i32, self.at[1].round() as i32, &picture, 1., opacity);
            if !self.shown {
                self.panel.raise();
                self.panel.set_visible(true);
                self.shown = true;
            }
        }
        moving
    }

    fn bounds(&self) -> Bounds {
        let [x, y, w, h] = self.at;
        (x as i32, y as i32, (x + w) as i32, (y + h) as i32)
    }

    fn act_at(&self, (x, y): (i32, i32), scale: f32) -> Option<(&Act, Area)> {
        let (x, y) = ((x as f32 - self.at[0]) / scale, (y as f32 - self.at[1]) / scale);
        self.sheet.as_ref()?.acts.iter().find(|(a, _)| x >= a.0 && x < a.2 && y >= a.1 && y < a.3).map(|(area, act)| (act, *area))
    }
}

/// The shape as it is now, and how far its picture begins left of it.
fn draw_top(top: &Top, notch: Bounds, scale: f32, age: f32) -> Option<(Pixmap, f32)> {
    let [x, _, w, h] = top.at;
    let small = matches!(top.mode, Mode::Drop | Mode::Label(..) | Mode::Gone);
    // While it comes out, a thin neck still holds it to the notch.
    let hold = if matches!(top.mode, Mode::Drop | Mode::Label(..)) && top.count == 1 { (1. - age / NECK).clamp(0., 1.) } else { 0. };
    let left = if hold > 0. { (x - notch.2 as f32 + 3. * scale).clamp(0., 60. * scale) } else { 0. };
    let mut to = Pixmap::new((w + left).ceil().max(2.) as u32, h.ceil().max(2.) as u32)?;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(Color::BLACK);
    let round = if small { h * 0.5 } else { (28. * scale).min(h * 0.5) };
    let body = crate::annotate::rounded_rect(left + 0.5, 0.5, w - 1., h - 1., round)?;
    to.fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);
    if hold > 0. {
        let (half, thin) = (h * 0.42 * hold, h * 0.42 * hold * hold * 0.45);
        let (middle, end) = (h * 0.5, left + h * 0.3);
        let mut neck = PathBuilder::new();
        neck.move_to(0., middle - half);
        neck.quad_to(left * 0.5, middle - thin, end, middle - half);
        neck.line_to(end, middle + half);
        neck.quad_to(left * 0.5, middle + thin, 0., middle + half);
        neck.close();
        to.fill_path(&neck.finish()?, &paint, FillRule::Winding, Transform::identity(), None);
    }
    paint.set_color(Color::from_rgba8(255, 255, 255, 38));
    to.stroke_path(&body, &paint, &Stroke { width: scale, ..Stroke::default() }, Transform::identity(), None);
    if small {
        let pop = top.popped.map_or(0., |at| (at.elapsed().as_secs_f32() / 0.45).min(1.));
        let grow = 1. + 0.3 * (pop * std::f32::consts::PI).sin().max(0.);
        let side = h * 0.56 * grow;
        let (cx, cy) = (left + h * 0.5, h * 0.5);
        let paper = crate::annotate::rounded_rect(cx - side * 0.5, cy - side * 0.5, side, side, side * 0.28)?;
        paint.set_color(solid(paper_color(top.color)));
        to.fill_path(&paper, &paint, FillRule::Winding, Transform::from_rotate_at(-5., cx, cy), None);
        let count = if top.count > 99 { "99".to_owned() } else { top.count.to_string() };
        let size = h * if count.len() > 1 { 0.34 } else { 0.4 };
        let wide = measure_text(&count, size, inter(true));
        draw_text_at(&mut to, inter(true)?, &count, size, cx - wide * 0.5, (cy + size * 0.36).round() as i32, PAPER_INK, 1.);
        if let Mode::Label(_, words) = &top.mode {
            let seen = ((w - h) / (measure_text(words, 15., inter(true)) * scale)).clamp(0., 1.);
            draw_text_at(&mut to, inter(true)?, words, 15. * scale, left + h, (cy + 5.3 * scale).round() as i32, LIGHT, seen * seen);
        }
    } else if let Some(sheet) = &top.sheet {
        let opacity = ((age - 0.1) / 0.16).clamp(0., 1.);
        let paint = PixmapPaint { opacity, ..PixmapPaint::default() };
        to.draw_pixmap(((w - sheet.picture.width() as f32) * 0.5) as i32, 0, sheet.picture.as_ref(), &paint, Transform::identity(), None);
    }
    Some((to, left))
}

/// A note in view.
struct Slip {
    id: String,
    panel: Panel,
    picture: Pixmap,
    acts: Vec<(Area, Act)>,
    size: (f32, f32),
    at: [f32; 2],
    speed: [f32; 2],
    /// The user put it where it is.
    free: bool,
    born: Instant,
    leaving: Option<(Instant, [f32; 2])>,
    through: bool,
    still: bool,
}

/// The note with its shadow. The picture begins `SHADOW` units outside the paper.
fn slip_picture(note: &Note, scale: f32) -> Option<(Pixmap, (f32, f32), Vec<(Area, Act)>)> {
    let mut paper = Paper::new(note, SLIP, true, scale)?;
    let (w, h) = (paper.width, paper.height);
    let mut picture = canvas((w + SHADOW * 2., h + SHADOW * 2.), scale)?;
    for step in (1..=14).rev() {
        let far = step as f32;
        fill(&mut picture, (SHADOW - far, SHADOW - far + 4., SHADOW + w + far, SHADOW + h + far), ROUND + far, scale, Color::from_rgba8(0, 0, 0, 4));
    }
    let mut acts = Vec::new();
    paper.draw(&mut picture, SHADOW, SHADOW, scale, true, &mut acts);
    for (area, _) in &mut acts { *area = (area.0 - SHADOW, area.1 - SHADOW, area.2 - SHADOW, area.3 - SHADOW); }
    Some((picture, (w, h), acts))
}

impl Slip {
    fn new(note: &Note, from: [f32; 2], scale: f32) -> Option<Self> {
        let (picture, size, acts) = slip_picture(note, scale)?;
        let panel = Panel::clickable("BUADiveNoteClass", "BUA Dive Note").ok()?;
        panel.set_through(true);
        Some(Self { id: note.id.clone(), panel, picture, acts, size, at: from, speed: [0.; 2], free: false, born: Instant::now(), leaving: None, through: true, still: false })
    }

    fn redraw(&mut self, note: &Note, scale: f32) {
        if let Some((picture, size, acts)) = slip_picture(note, scale) {
            (self.picture, self.size, self.acts, self.still) = (picture, size, acts, false);
        }
    }

    fn bounds(&self, scale: f32) -> Bounds {
        let (x, y) = (self.at[0], self.at[1]);
        (x as i32, y as i32, (x + self.size.0 * scale) as i32, (y + self.size.1 * scale) as i32)
    }

    fn act_at(&self, (x, y): (i32, i32), scale: f32) -> Option<&Act> {
        let (x, y) = ((x as f32 - self.at[0]) / scale, (y as f32 - self.at[1]) / scale);
        self.acts.iter().rev().find(|(a, _)| x >= a.0 && x < a.2 && y >= a.1 && y < a.3).map(|(_, act)| act)
    }

    /// Returns whether it still moves. `goal` is its place in the stack.
    fn step(&mut self, goal: Option<[f32; 2]>, scale: f32, home: [f32; 2], dt: f32) -> bool {
        let calm = !animations_on();
        let edge = SHADOW * scale;
        if let Some((since, from)) = self.leaving {
            let t = (since.elapsed().as_secs_f32() / LEAVE).min(1.);
            let (k, t) = (1. - 0.92 * t * t, t * t);
            let (w, h) = (self.picture.width() as f32 * k, self.picture.height() as f32 * k);
            if let Some(mut small) = Pixmap::new(w.ceil().max(1.) as u32, h.ceil().max(1.) as u32) {
                let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
                small.draw_pixmap(0, 0, self.picture.as_ref(), &paint, Transform::from_scale(k, k), None);
                let middle = [from[0] + self.size.0 * scale * 0.5, from[1] + self.size.1 * scale * 0.5];
                let at = [middle[0] + (home[0] - middle[0]) * t, middle[1] + (home[1] - middle[1]) * t];
                self.panel.present_scaled((at[0] - w * 0.5) as i32, (at[1] - h * 0.5) as i32, &small, 1., (1. - t * t).max(0.02));
            }
            return true;
        }
        let mut resting = true;
        if let Some(goal) = goal {
            for i in 0..2 {
                spring(&mut self.at[i], &mut self.speed[i], goal[i], dt);
                if calm || (self.at[i] - goal[i]).abs() < 0.4 && self.speed[i].abs() < 8. { (self.at[i], self.speed[i]) = (goal[i], 0.); } else { resting = false; }
            }
        }
        let age = self.born.elapsed().as_secs_f32();
        let moving = !resting || age < 0.2;
        if moving || !self.still {
            let opacity = if calm { 1. } else { (0.3 + age / 0.15).min(1.) };
            self.panel.present_scaled((self.at[0] - edge).round() as i32, (self.at[1] - edge).round() as i32, &self.picture, 1., opacity);
            if age < 0.05 || !self.still { self.panel.set_visible(true); }
        }
        self.still = !moving;
        moving
    }

    fn has_left(&self) -> bool {
        self.leaving.is_some_and(|(at, _)| !animations_on() || at.elapsed().as_secs_f32() >= LEAVE)
    }
}

/// A note that the user is holding.
struct Drag {
    id: String,
    /// Where the button went down, and where the note was then.
    down: (i32, i32),
    at: [f32; 2],
    moved: bool,
}

fn inside((x, y): (i32, i32), (l, t, r, b): Bounds) -> bool {
    x >= l && x < r && y >= t && y < b
}

/// Whether the button goes down now. `was_down` always follows the button, so that the next press is seen too.
fn begins(was_down: &mut bool, down: bool) -> bool {
    !std::mem::replace(was_down, down) && down
}

struct Desk {
    top: Top,
    slips: Vec<Slip>,
    drag: Option<Drag>,
    toast: Option<i32>,
    notes: Vec<Note>,
}

/// Places from the bottom up, for notes of these sizes in pixels.
fn stack(sizes: &[(f32, f32)], work: Bounds, toast: Option<i32>, scale: f32) -> Vec<[f32; 2]> {
    let mut low = toast.map_or(work.3 as f32, |top| top.min(work.3) as f32) - EDGE * scale;
    sizes.iter().map(|(w, h)| {
        let at = [work.2 as f32 - EDGE * scale - w, (low - h).max(work.1 as f32 + EDGE * scale)];
        low = at[1] - 10. * scale;
        at
    }).collect()
}

impl Desk {
    fn note(&self, id: &str) -> Option<Note> {
        self.notes.iter().find(|n| n.id == id).cloned()
    }

    /// Reads the notes again, and draws what changed.
    fn reload(&mut self, scale: f32) {
        self.notes = kept::list();
        let all = std::mem::take(&mut self.slips);
        for mut slip in all {
            match self.notes.iter().find(|n| n.id == slip.id) {
                Some(note) => slip.redraw(note, scale),
                // It was deleted on its page.
                None if slip.leaving.is_none() => slip.leaving = Some((Instant::now(), slip.at)),
                None => {}
            }
            self.slips.push(slip);
        }
        self.fill_sheet(scale);
    }

    fn fill_sheet(&mut self, scale: f32) {
        let listed: Vec<Note> = self.notes.iter().filter(|n| !n.over).cloned().collect();
        (self.top.count, self.top.color) = (listed.len(), listed.first().map_or(0, |n| n.color));
        self.top.sheet = match &self.top.mode {
            Mode::Open => {
                let away: Vec<Note> = listed.into_iter().filter(|n| !self.slips.iter().any(|s| s.id == n.id && s.leaving.is_none())).collect();
                let (notch, ..) = home();
                let screen = monitor_at((notch.0 + notch.2) / 2, notch.1).unwrap_or((0, 0, 1600, 900));
                let room = if is_low(notch) { notch.1 - screen.1 } else { screen.3 - notch.3 };
                sheet_of(&away, ((room as f32 / scale) - 70.).clamp(200., TALLEST), scale)
            }
            Mode::Remind(id) => self.notes.iter().find(|n| &n.id == id).and_then(|n| reminder_of(n, scale)),
            _ => None,
        };
        self.top.still = false;
    }

    /// What the drop does when nothing else is asked of it.
    fn rest(&mut self, seen: bool, scale: f32) {
        let any = self.notes.iter().any(|n| !n.over);
        self.top.set(if seen && any { Mode::Drop } else { Mode::Gone });
        self.fill_sheet(scale);
    }

    fn open(&mut self, scale: f32) {
        self.top.set(Mode::Open);
        self.fill_sheet(scale);
    }

    fn put(&mut self, id: &str, from: [f32; 2], free: bool, scale: f32) {
        if self.slips.iter().any(|s| s.id == id && s.leaving.is_none()) { return; }
        let Some(note) = self.note(id) else { return };
        if !free && self.slips.iter().filter(|s| !s.free && s.leaving.is_none()).count() >= MOST
            && let Some(oldest) = self.slips.iter_mut().find(|s| !s.free && s.leaving.is_none())
        {
            oldest.leaving = Some((Instant::now(), oldest.at));
        }
        if let Some(mut slip) = Slip::new(&note, from, scale) {
            slip.free = free;
            self.slips.push(slip);
        }
    }

    fn act(&mut self, act: Act, from: Option<[f32; 2]>, scale: f32, seen: bool) {
        let note = |e: std::io::Result<()>| if let Err(e) = e { tracing::warn!("A note could not be changed: {e}"); };
        match act {
            Act::Note(id) => {
                self.put(&id, from.unwrap_or([self.top.at[0], self.top.at[1]]), false, scale);
                self.rest(seen, scale);
            }
            Act::Tick(id, line) => { note(kept::tick(&id, line)); self.reload(scale); }
            Act::Back(id) => {
                if let Some(slip) = self.slips.iter_mut().find(|s| s.id == id && s.leaving.is_none()) { slip.leaving = Some((Instant::now(), slip.at)); }
                self.top.popped = Some(Instant::now());
                self.fill_sheet(scale);
            }
            Act::All => { self.rest(seen, scale); if let Some(all) = ALL.get() { all(); } }
            Act::Close => self.rest(seen, scale),
            Act::Done(id) => { note(kept::finish(&id)); self.reload(scale); self.rest(seen, scale); }
            Act::Later(id) => {
                note(kept::set_reminder(&id, Some(chrono::Utc::now() + chrono::Duration::minutes(SNOOZE))));
                self.reload(scale);
                self.rest(seen, scale);
            }
        }
    }

    /// The user's mouse: what is under it can be clicked, and a note that is held follows it.
    fn mouse(&mut self, scale: f32, was_down: &mut bool, seen: bool) -> bool {
        let Some(mouse) = crate::input::cursor_pos() else { return false };
        let ours = crate::input::is_synthetic_pointer_active() || ASIDE.lock().is_some_and(|until| Instant::now() < until);
        self.point(mouse, !ours && left_down(), ours, scale, was_down, seen)
    }

    /// The same for a mouse at this place, with its button down or not.
    fn point(&mut self, mouse: (i32, i32), down: bool, ours: bool, scale: f32, was_down: &mut bool, seen: bool) -> bool {
        let pressed = begins(was_down, down);
        let over = |b: Bounds| !ours && inside(mouse, b);
        let through = !(self.top.shown && self.top.mode != Mode::Gone && over(self.top.bounds()));
        if through != self.top.through { self.top.through = through; self.top.panel.set_through(through); }
        for slip in &mut self.slips {
            let through = slip.leaving.is_some() || !(over(slip.bounds(scale)) || self.drag.as_ref().is_some_and(|d| d.id == slip.id));
            if through != slip.through { slip.through = through; slip.panel.set_through(through); }
        }
        if pressed {
            self.drag = None;
            // A click anywhere else closes the open notes.
            if self.top.mode == Mode::Open && !inside(mouse, self.top.bounds()) { self.rest(seen, scale); }
            if let Some(slip) = self.slips.iter().rev().find(|s| s.leaving.is_none() && inside(mouse, s.bounds(scale))) {
                if slip.act_at(mouse, scale).is_none() || matches!(slip.act_at(mouse, scale), Some(Act::Tick(..))) {
                    self.drag = Some(Drag { id: slip.id.clone(), down: mouse, at: slip.at, moved: false });
                }
            } else if self.top.mode == Mode::Open && let Some((Act::Note(id), area)) = self.top.act_at(mouse, scale) {
                self.drag = Some(Drag { id: id.clone(), down: mouse, at: [self.top.at[0] + area.0 * scale, self.top.at[1] + area.1 * scale], moved: false });
            }
        }
        if down && let Some(mut drag) = self.drag.take() {
            let (dx, dy) = ((mouse.0 - drag.down.0) as f32, (mouse.1 - drag.down.1) as f32);
            if !drag.moved && dx.hypot(dy) >= 7. * scale {
                drag.moved = true;
                if !self.slips.iter().any(|s| s.id == drag.id && s.leaving.is_none()) {
                    self.put(&drag.id, drag.at, true, scale);
                    self.rest(seen, scale);
                }
            }
            if drag.moved && let Some(slip) = self.slips.iter_mut().find(|s| s.id == drag.id && s.leaving.is_none()) {
                (slip.free, slip.still, slip.speed) = (true, false, [0.; 2]);
                slip.at = [drag.at[0] + dx, drag.at[1] + dy];
            }
            self.drag = Some(drag);
        } else if !down && let Some(drag) = self.drag.take() && drag.moved {
            // Let go on the drop, it goes back in.
            let (l, t, r, b) = self.top.bounds();
            let near = (24. * scale) as i32;
            if inside(mouse, (l - near, t - near, r + near, b + near)) { self.act(Act::Back(drag.id), None, scale, seen); }
            let _ = take_click();
            return true;
        }
        if let Some((from, to)) = take_click() {
            let slip = self.slips.iter().rev().filter(|s| s.leaving.is_none())
                .find_map(|s| s.act_at(to, scale).filter(|a| s.act_at(from, scale) == Some(*a)).cloned());
            if let Some(act) = slip {
                self.act(act, None, scale, seen);
            } else if inside(from, self.top.bounds()) && inside(to, self.top.bounds()) {
                match self.top.mode.clone() {
                    Mode::Drop => self.open(scale),
                    Mode::Label(id, _) => {
                        self.put(&id, [self.top.at[0], self.top.at[1]], false, scale);
                        self.rest(seen, scale);
                    }
                    Mode::Open | Mode::Remind(_) if self.top.since.elapsed() > Duration::from_millis(220) => {
                        let found = self.top.act_at(to, scale).filter(|(a, _)| self.top.act_at(from, scale).is_some_and(|(b, _)| b == *a))
                            .map(|(act, area)| (act.clone(), [self.top.at[0] + area.0 * scale, self.top.at[1] + area.1 * scale]));
                        if let Some((act, at)) = found { self.act(act, Some(at), scale, seen); }
                    }
                    _ => {}
                }
            }
        }
        // Whether the mouse is close enough that it may soon click.
        let far = (160. * scale) as i32;
        let close = |(l, t, r, b): Bounds| inside(mouse, (l - far, t - far, r + far, b + far));
        self.drag.is_some() || self.top.mode == Mode::Open || self.top.shown && close(self.top.bounds()) || self.slips.iter().any(|s| close(s.bounds(scale)))
    }
}

fn run(rx: mpsc::Receiver<Message>) {
    let Ok(panel) = Panel::clickable("BUADiveDropClass", "BUA Dive Notes") else { return };
    panel.set_through(true);
    let (notch, mut scale, _) = home();
    let start = [notch.2 as f32, notch.1 as f32, 26. * scale, 26. * scale];
    let top = Top {
        panel, mode: Mode::Gone, since: Instant::now(), popped: None, at: start, speed: [0.; 4], sheet: None, shown: false, through: true, still: false, count: 0, color: 0,
    };
    let mut desk = Desk { top, slips: Vec::new(), drag: None, toast: None, notes: kept::list() };
    desk.rest(home().2, scale);
    let (mut ticked, mut checked, mut looked, mut was_down) = (Instant::now(), Instant::now() - Duration::from_secs(9), Instant::now(), false);
    let mut wait = Duration::from_millis(12);
    loop {
        let mut next = match rx.recv_timeout(wait) {
            Ok(message) => Some(message),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        pump_messages();
        let (notch, now_scale, seen) = home();
        if (now_scale - scale).abs() > 0.01 {
            scale = now_scale;
            desk.reload(scale);
        }
        while let Some(message) = next {
            match message {
                Message::Moved => {
                    desk.top.still = false;
                    if matches!(desk.top.mode, Mode::Gone | Mode::Drop) { desk.rest(seen, scale); }
                }
                Message::Changed => {
                    desk.reload(scale);
                    let over = matches!(&desk.top.mode, Mode::Remind(id) if desk.note(id).is_none_or(|n| n.remind.is_none()));
                    if over || matches!(desk.top.mode, Mode::Gone | Mode::Drop) { desk.rest(seen, scale); }
                }
                Message::Kept(id, words) => {
                    desk.reload(scale);
                    desk.top.popped = Some(Instant::now());
                    if !matches!(desk.top.mode, Mode::Remind(_)) {
                        desk.top.set(Mode::Label(id, words));
                        desk.top.since = Instant::now();
                        desk.fill_sheet(scale);
                    }
                }
                Message::Pin(id, from) => {
                    desk.notes = kept::list();
                    let from = from.filter(|f| f.2 > f.0).map_or([desk.top.at[0], desk.top.at[1]], |f| [f.0 as f32, f.1 as f32]);
                    desk.put(&id, from, false, scale);
                }
                Message::Open => if !matches!(desk.top.mode, Mode::Remind(_)) { desk.open(scale) },
            }
            next = rx.try_recv().ok();
        }
        let close = desk.mouse(scale, &mut was_down, seen);
        TAKES.store(!desk.top.through || desk.slips.iter().any(|s| !s.through), Ordering::Release);
        if matches!(desk.top.mode, Mode::Label(..)) && desk.top.since.elapsed() > LABEL_TIME { desk.rest(seen, scale); }
        if desk.top.mode == Mode::Open && !crate::input::is_synthetic_escape_active() && escape_down() { desk.rest(seen, scale); }
        if checked.elapsed() > Duration::from_secs(2) {
            checked = Instant::now();
            if !matches!(desk.top.mode, Mode::Remind(_) | Mode::Open) && let Some(due) = kept::due(chrono::Utc::now()) {
                desk.notes = kept::list();
                desk.top.set(Mode::Remind(due.id));
                desk.fill_sheet(scale);
            }
            if desk.top.shown { desk.top.panel.raise(); }
            for slip in &desk.slips { slip.panel.raise(); }
        }
        let middle = ((notch.0 + notch.2) / 2, notch.1 + 1);
        let work = work_area_at(middle.0, middle.1).unwrap_or((0, 0, 1280, 720));
        if looked.elapsed() > Duration::from_millis(250) {
            looked = Instant::now();
            desk.toast = if desk.slips.iter().any(|s| !s.free) { toast_top(work) } else { None };
        }
        let dt = ticked.elapsed().as_secs_f32().min(0.05);
        ticked = Instant::now();
        let mut moving = desk.top.step(notch, scale, dt);
        let sizes: Vec<_> = desk.slips.iter().filter(|s| !s.free && s.leaving.is_none()).map(|s| (s.size.0 * scale, s.size.1 * scale)).collect();
        let mut places = stack(&sizes, work, desk.toast, scale).into_iter();
        let drop = [desk.top.at[0] + 13. * scale, desk.top.at[1] + 13. * scale];
        for slip in &mut desk.slips {
            let goal = if slip.free || slip.leaving.is_some() { None } else { places.next() };
            moving |= slip.step(goal, scale, drop, dt);
        }
        desk.slips.retain(|s| !s.has_left());
        {
            let mut areas = AREAS.lock();
            areas.clear();
            areas.extend(desk.slips.iter().filter(|s| s.leaving.is_none()).map(|s| s.bounds(scale)));
            if desk.top.shown && desk.top.mode != Mode::Gone { areas.push(desk.top.bounds()); }
        }
        let any = desk.top.shown || !desk.slips.is_empty();
        wait = Duration::from_millis(if moving { 12 } else if close { 16 } else if any { 80 } else { 1000 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str, color: u8, from: &str) -> Note {
        Note { id: text.chars().take(12).collect(), at: chrono::Utc::now(), text: text.into(), from: from.into(), color, done: vec![], remind: None, over: false }
    }

    fn samples() -> Vec<Note> {
        let steps = Note { done: vec![0], ..note("Get the permit\n- Fill in the form\n- Take it to the town office\n- Pay the fee", 2, "How to get a permit") };
        let sam = Note { remind: Some(chrono::Utc::now() + chrono::Duration::hours(30)), ..note("Call Sam about the fridge", 1, "") };
        vec![sam, steps, note("The fruit market closes at **21:00**.", 4, "Fruit market"), note("Mango: $4.20\nOrange: $3.50\nPineapple: $3.80", 0, "What people pay for fresh juice"),
            note("Shop names to think about: Sunny Sip, Fresh Pour and Juice Corner", 3, "")]
    }

    fn on_page(picture: &Pixmap, name: &str) {
        let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") else { return };
        let mut page = Pixmap::new(picture.width() + 60, picture.height() + 60).unwrap();
        page.fill(Color::from_rgba8(236, 238, 243, 255));
        page.draw_pixmap(30, 30, picture.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        page.save_png(std::path::Path::new(&dir).join(format!("slips-{name}.png"))).unwrap();
    }

    fn top(mode: Mode, sheet: Option<Sheet>, count: usize, scale: f32) -> Option<Top> {
        let panel = Panel::clickable("BUADiveDropClass", "test").ok()?;
        let mut top = Top { panel, mode, since: Instant::now(), popped: None, at: [0.; 4], speed: [0.; 4], sheet, shown: false, through: true, still: false, count, color: 1 };
        top.at = top.goal((100, 6, 164, 38), scale);
        Some(top)
    }

    #[test]
    fn every_note_in_the_open_drop_can_be_clicked() {
        let scale = 1.5;
        let notes = samples();
        let sheet = sheet_of(&notes, TALLEST, scale).unwrap();
        assert!(sheet.size.1 <= TALLEST);
        for n in &notes {
            assert!(sheet.acts.iter().any(|(a, act)| *act == Act::Note(n.id.clone()) && a.2 <= sheet.size.0 && a.3 <= sheet.size.1), "{}", n.text);
        }
        assert_eq!(sheet.acts.iter().filter(|(_, a)| matches!(a, Act::Tick(..))).count(), 3, "one box for each step");
        // A box comes before its note, so that it gets the click.
        let first = sheet.acts.iter().position(|(_, a)| matches!(a, Act::Tick(..))).unwrap();
        let whole = sheet.acts.iter().position(|(_, a)| *a == Act::Note(notes[1].id.clone())).unwrap();
        assert!(first < whole);
        // With very little room it shows at least one.
        assert!(sheet_of(&notes, 100., 1.).unwrap().acts.iter().any(|(_, a)| matches!(a, Act::Note(_))));
        assert!(sheet_of(&[], 500., 1.).is_some());
        if let Some(top) = top(Mode::Open, Some(sheet), notes.len(), scale) {
            on_page(&draw_top(&top, (100, 6, 164, 38), scale, 9.).unwrap().0, "open");
        }
        let due = Note { remind: Some(chrono::Utc::now()), ..notes[0].clone() };
        let sheet = reminder_of(&due, scale).unwrap();
        assert_eq!(sheet.acts.len(), 2);
        assert!(sheet.acts[0].0.0 > 100. && sheet.acts[0].0.2 < sheet.acts[1].0.0);
        if let Some(top) = top(Mode::Remind(due.id), Some(sheet), 5, scale) {
            on_page(&draw_top(&top, (100, 6, 164, 38), scale, 9.).unwrap().0, "reminder");
        }
    }

    #[test]
    fn every_press_is_seen_once() {
        let mut was_down = false;
        let seen: Vec<bool> = [false, true, true, false, true, false, false, true].into_iter().map(|down| begins(&mut was_down, down)).collect();
        assert_eq!(seen, [false, true, false, false, true, false, false, true]);
    }

    fn open_desk() -> Option<Desk> {
        let notes = samples();
        let sheet = sheet_of(&notes, TALLEST, 1.)?;
        let mut top = top(Mode::Open, Some(sheet), notes.len(), 1.)?;
        top.shown = true;
        Some(Desk { top, slips: Vec::new(), drag: None, toast: None, notes })
    }

    #[test]
    fn a_click_outside_closes_the_open_notes_and_one_inside_does_not() {
        let Some(mut desk) = open_desk() else { return };
        let (l, t, r, b) = desk.top.bounds();
        let mut was_down = false;
        for down in [true, false] { desk.point(((l + r) / 2, t + 4), down, false, 1., &mut was_down, true); }
        assert_eq!(desk.top.mode, Mode::Open, "a click inside");
        // Our own clicks are not the user's.
        desk.point((r + 300, b + 300), false, true, 1., &mut was_down, true);
        assert_eq!(desk.top.mode, Mode::Open);
        desk.point((r + 300, b + 300), true, false, 1., &mut was_down, true);
        assert_eq!(desk.top.mode, Mode::Drop, "the second press, outside");
    }

    #[test]
    fn a_note_can_be_dragged_out_of_the_open_notes() {
        let Some(mut desk) = open_desk() else { return };
        let (area, id) = desk.top.sheet.as_ref().unwrap().acts.iter().rev()
            .find_map(|(a, act)| match act { Act::Note(id) => Some((*a, id.clone())), _ => None }).unwrap();
        let from = ((desk.top.at[0] + area.0) as i32 + 3, (desk.top.at[1] + area.1) as i32 + 3);
        let mut was_down = false;
        for step in 0..=10 { desk.point((from.0 + step * 300, from.1 + step * 300), true, false, 1., &mut was_down, true); }
        let Some(slip) = desk.slips.iter().find(|s| s.id == id) else { panic!("it is out") };
        assert!(slip.free && (slip.at[0] - (desk.drag.as_ref().unwrap().at[0] + 3000.)).abs() < 1.);
        assert!(desk.point((from.0 + 3000, from.1 + 3000), false, false, 1., &mut was_down, true));
        assert!(desk.drag.is_none() && desk.slips.iter().all(|s| s.leaving.is_none()), "it stays where it was let go");
    }

    #[test]
    fn the_drop_comes_out_of_the_notch() {
        for (name, mode, age) in [("drop", Mode::Drop, 9.), ("drop-neck", Mode::Drop, 0.12), ("label", Mode::Label("a".into(), "Kept".into()), 9.), ("label-time", Mode::Label("a".into(), "Friday, 9:00".into()), 9.)] {
            let Some(top) = top(mode, None, 1, 2.) else { return };
            let (picture, left) = draw_top(&top, (100, 6, 164, 58), 2., age).unwrap();
            assert_eq!(left > 0., age < NECK, "{name}");
            on_page(&picture, name);
        }
    }

    #[test]
    fn notes_in_view_stack_up_and_make_room_for_windows() {
        let work = (0, 0, 1920, 1040);
        let sizes = [(280., 190.), (280., 130.), (280., 180.)];
        let places = stack(&sizes, work, None, 1.);
        assert_eq!(places[0], [1626., 836.]);
        assert!(places.windows(2).zip(&sizes[1..]).all(|(p, s)| p[1][1] + s.1 < p[0][1]));
        let moved = stack(&sizes, work, Some(900), 1.);
        assert!(moved[0][1] + 190. < 900. && moved[2][1] >= 0.);
        for n in samples() {
            let (picture, size, acts) = slip_picture(&n, 1.5).unwrap();
            assert!(acts.iter().any(|(a, act)| matches!(act, Act::Back(_)) && a.2 <= size.0 && a.3 <= size.1));
            on_page(&picture, &format!("note-{}", n.color));
        }
    }

    #[test]
    fn the_spring_arrives() {
        let (mut at, mut speed) = (0., 0.);
        for _ in 0..60 { spring(&mut at, &mut speed, 300., 0.016); }
        assert!((at - 300f32).abs() < 1., "{at}");
        // A slow frame does not throw it away.
        for _ in 0..40 { spring(&mut at, &mut speed, 0., 0.05); }
        assert!(at.abs() < 1., "{at}");
    }

    #[test]
    fn what_hangs_on_the_bar_stays_on_the_screen() {
        let screen = crate::panel::active_monitor();
        let centre = (screen.0 + screen.2) / 2;
        for (bar, low) in [((centre - 60, screen.1 + 6, centre + 60, screen.1 + 32), false), ((centre - 60, screen.3 - 80, centre + 60, screen.3 - 54), true)] {
            if monitor_at(centre, bar.1).is_none() { return; }
            assert_eq!(is_low(bar), low);
        }
    }

    /// Real windows on the build computer. It writes to the notes file, so it only runs there.
    #[cfg(windows)]
    #[test]
    fn a_kept_note_is_shown_in_view_and_put_back() {
        if std::env::var("GITHUB_ACTIONS").is_err() { return; }
        let until = |what: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !what() && start.elapsed() < Duration::from_secs(6) { std::thread::sleep(Duration::from_millis(10)); }
            what()
        };
        start(|| {});
        notch_at(Some(((500, 6, 564, 32), 1.)));
        let id = keep("Call Sam about the fridge", "", None, "Kept").unwrap();
        assert!(until(&|| areas().len() == 1), "the drop is there: {:?}", areas());
        put_in_view(&id);
        assert!(until(&|| areas().len() == 2), "and the note: {:?}", areas());
        let work = work_area_at(500, 6).unwrap();
        assert!(until(&|| areas()[0].2 > work.2 - 20 && areas()[0].3 > work.3 - 20), "at the bottom right: {:?} in {work:?}", areas());
        kept::set_reminder(&id, Some(chrono::Utc::now())).unwrap();
        assert!(until(&|| areas().last().is_some_and(|a| a.2 - a.0 > 300)), "the reminder opens: {:?}", areas());
        kept::remove(&id).unwrap();
        refresh();
        assert!(until(&|| areas().len() <= 1), "a deleted note leaves: {:?}", areas());
    }
}
