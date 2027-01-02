//! One solid bubble with a question or an offer such as "Undo", beside the user's mouse or beside the thing it is about.
//! It is shown whole at once, stays where it appeared and never takes the keys. Only its buttons can be
//! clicked. While it is hidden there is no window and nothing runs. It steps aside once if it is in the way.
use crate::caption::{draw_body, is_read_aloud, layout, time_left, widest, Aside, Ink, Line, LINE, SHADOW, WHITE};
use crate::panel::{animations_on, density_at, escape_down, left_down, monitor_at, pump_messages, take_click, unit_at, Panel};
use crate::placement::{touches, Bounds, ScreenMap, CELL};
use crate::typography::{draw_text_at, fit, inter, measure_text};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

/// Where the bubble belongs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Near {
    /// Questions come to the user's mouse.
    Mouse,
    /// Answers sit beside the thing they are about: left, top, right, bottom on the screen.
    Thing(i32, i32, i32, i32),
    /// A yes or no always comes from the bar, so the user knows where to look.
    Bar,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bubble {
    pub text: String,
    pub near: Near,
    /// Labels of the buttons. The first one is the likely answer.
    pub buttons: Vec<String>,
    /// `None` stays until it is hidden or answered.
    pub stay: Option<Duration>,
}

/// The bubble is a little smaller than the card at the side. All sizes below are in the card's units.
const SMALLER: f32 = 0.9375;
const WIDTH: f32 = 300.;
const MAX_LINES: usize = 12;
/// The most lines of an answer that belongs in a bubble and not on the card.
const SHORT: usize = 4;
const PAD: (f32, f32) = (16., 12.5);
const ROUND: f32 = 17.;
const BUTTON_H: f32 = 35.;
const LABEL: f32 = 15.;
const LABEL_PAD: f32 = 14.;
const BETWEEN: f32 = 7.;
const ABOVE_BUTTONS: f32 = 10.;
const ENTER: f32 = 0.12;
const LEAVE: f32 = 0.12;
/// How often it looks whether its thing is still there.
const CHECK: Duration = Duration::from_millis(350);
/// A press right after it appeared was meant for what was there before.
const SETTLE: Duration = Duration::from_millis(250);

type Area = (f32, f32, f32, f32);

enum Message {
    /// The last part: it asks for permission, so our own clicks may not press it.
    Show(u64, Bubble, bool),
    Hide(u64),
    /// Hides everything but a request for permission.
    Clear,
}

#[derive(Default)]
struct State {
    /// Bubbles on the screen or on their way there.
    open: Vec<u64>,
    answer: Option<(u64, String)>,
    area: Option<Bounds>,
}

static STATE: Mutex<State> = Mutex::new(State { open: Vec::new(), answer: None, area: None });
static CHANGED: OnceLock<fn()> = OnceLock::new();

/// Shows a bubble in place of the one before. Returns its number.
pub fn show_bubble(bubble: Bubble) -> u64 {
    show(bubble, false)
}

/// Asks for permission. Clicks and keys sent by this app cannot answer it, and no other bubble takes its place.
pub fn show_guarded_bubble(bubble: Bubble) -> u64 {
    show(bubble, true)
}

fn show(bubble: Bubble, guarded: bool) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    STATE.lock().open.push(id);
    if !send(Message::Show(id, bubble, guarded)) {
        STATE.lock().open.retain(|o| *o != id);
    }
    id
}

/// Hides this bubble if it is still the one on the screen.
pub fn hide_bubble(id: u64) {
    if bubble_open(id) {
        send(Message::Hide(id));
    }
}

/// Hides every bubble, at "Stop" and when a new answer takes its place. A request for permission has
/// its own end.
pub fn clear_bubbles() {
    if !STATE.lock().open.is_empty() {
        send(Message::Clear);
    }
}

/// The label of the button the user pressed, once.
pub fn bubble_answer(id: u64) -> Option<String> {
    STATE.lock().answer.take_if(|(of, _)| *of == id).map(|(_, label)| label)
}

/// False once it was answered, hidden, replaced, or its time was over.
pub fn bubble_open(id: u64) -> bool {
    STATE.lock().open.contains(&id)
}

/// Called from now on whenever a bubble was answered or went away, so that nobody has to keep looking.
pub fn on_bubble_change(call: fn()) {
    let _ = CHANGED.set(call);
}

/// Where the bubble is now, so that others keep clear of it.
pub fn bubble_area() -> Option<Bounds> {
    STATE.lock().area
}

/// Whether an answer is short enough for a bubble: a few lines without a title.
pub fn fits_bubble(text: &str) -> bool {
    let whole_bold = |l: &str| l.starts_with("**") && l.ends_with("**") && l.matches("**").count() == 2;
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let titled = text.lines().any(|l| l.trim_start().starts_with(['#', '|', '~'])) || whole_bold(first) && text.trim().lines().count() > 1;
    !titled && layout(text, WIDTH, usize::MAX).len() <= SHORT
}

/// Shows an answer beside the thing it is about, or in an empty part of the window in use.
pub fn show_answer(text: &str, near: Near) {
    clear_bubbles();
    crate::caption::show_beside(text, near);
}

/// The best place for words of this size about a thing, and whether they cover something there.
pub(crate) fn place_near(near: Near, size: (i32, i32)) -> ((i32, i32), bool) {
    Scene::now(near).place(size)
}

/// Tells the app that something on the screen was answered or closed.
pub(crate) fn changed() {
    if let Some(call) = CHANGED.get() {
        call();
    }
}

fn send(message: Message) -> bool {
    static BUBBLE: OnceLock<Option<mpsc::Sender<Message>>> = OnceLock::new();
    let tx = BUBBLE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("buadive-bubble".into()).spawn(move || run(rx)) {
            Ok(_) => Some(tx),
            Err(e) => {
                tracing::warn!("The bubble could not start: {e}");
                None
            }
        }
    });
    tx.as_ref().is_some_and(|tx| tx.send(message).is_ok())
}

/// Everything in the bubble, in units from its corner.
struct Look {
    lines: Vec<Line>,
    size: (f32, f32),
    buttons: Vec<(Area, String)>,
}

impl Look {
    fn new(text: &str, labels: &[String]) -> Option<Self> {
        let lines = layout(text, WIDTH, MAX_LINES);
        let labels: Vec<_> = labels.iter().filter(|l| !l.trim().is_empty())
            .map(|l| fit(l.trim(), LABEL, inter(true), WIDTH - LABEL_PAD * 2.)).collect();
        if lines.is_empty() && labels.is_empty() {
            return None;
        }
        let words = lines.last().map_or(0., |l| l.top + LINE);
        let (mut wide, mut x) = (widest(&lines), PAD.0);
        let mut y = PAD.1 + words + if lines.is_empty() { 0. } else { ABOVE_BUTTONS };
        let mut buttons = Vec::new();
        for label in labels {
            let w = measure_text(&label, LABEL, inter(true)) + LABEL_PAD * 2.;
            if x > PAD.0 && x + w > PAD.0 + WIDTH {
                (x, y) = (PAD.0, y + BUTTON_H + BETWEEN);
            }
            buttons.push(((x, y, x + w, y + BUTTON_H), label));
            wide = wide.max(x + w - PAD.0);
            x += w + BETWEEN;
        }
        // The space below buttons is the same as beside them.
        let height = if buttons.is_empty() { words + PAD.1 * 2. } else { y + BUTTON_H + PAD.0 - 2. };
        Some(Self { lines, size: (wide + PAD.0 * 2., height), buttons })
    }

    /// All but the buttons. The dot sits on the corner given as (right, bottom), if there is one.
    fn draw(&self, scale: f32, corner: Option<(bool, bool)>) -> Option<Pixmap> {
        let mut picture = draw_body(self.size.0, self.size.1, ROUND, scale)?;
        if !self.lines.is_empty() {
            let mut ink = Ink::new(scale)?;
            ink.set(self.lines.clone());
            ink.start_all(-9.);
            let bottom = picture.height() as f32;
            ink.draw(&mut picture, (SHADOW + PAD.0) * scale, (SHADOW + PAD.1) * scale, bottom, 0.);
        }
        let at = |far: bool, size: f32| SHADOW + if far { size - 2.8 } else { 2.8 };
        if let Some(corner) = corner {
            let dot = PathBuilder::from_circle(at(corner.0, self.size.0) * scale, at(corner.1, self.size.1) * scale, 5.9 * scale)?;
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(crate::style::color(255));
            picture.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
        }
        Some(picture)
    }

    /// Left, top, right and bottom of the part with buttons.
    fn button_part(&self) -> Option<Area> {
        self.buttons.iter().map(|b| b.0).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }

    /// Only the buttons. Everything between them stays clear, so that clicks there reach the app below.
    fn draw_buttons(&self, scale: f32, over: Option<usize>) -> Option<Pixmap> {
        let part = self.button_part()?;
        let mut picture = Pixmap::new(((part.2 - part.0) * scale).ceil() as u32 + 1, ((part.3 - part.1) * scale).ceil() as u32 + 1)?;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        for (i, (a, label)) in self.buttons.iter().enumerate() {
            let hover = over == Some(i);
            // "Undo" alone is an offer, not the likely answer.
            let likely = i == 0 && self.buttons.len() > 1;
            let accent = crate::style::accent();
            let back = match (likely, hover) {
                (true, false) => accent.main,
                (true, true) => accent.light,
                (false, false) => (48, 57, 60),
                (false, true) => (72, 83, 86),
            };
            paint.set_color(Color::from_rgba8(back.0, back.1, back.2, 255));
            let (x, y) = ((a.0 - part.0) * scale, (a.1 - part.1) * scale);
            let path = crate::annotate::rounded_rect(x, y, (a.2 - a.0) * scale, (a.3 - a.1) * scale, 10.5 * scale)?;
            picture.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            let base = (y + (BUTTON_H * 0.5 + 5.3) * scale).round() as i32;
            draw_text_at(&mut picture, inter(true)?, label, LABEL * scale, x + LABEL_PAD * scale, base, WHITE, 1.);
        }
        Some(picture)
    }

    fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        self.buttons.iter().position(|(a, _)| x >= a.0 && x < a.2 && y >= a.1 && y < a.3)
    }
}

/// What the bubble belongs to, and what it must not cover.
struct Scene {
    aim: Bounds,
    /// Beside a thing, not at the mouse.
    thing: bool,
    /// The bar, when it belongs to that.
    bar: Option<Bounds>,
    screen: Bounds,
    /// Screen positions per unit of size.
    unit: f32,
    taken: Vec<Bounds>,
}

/// The pointer of the user's mouse, with a little space.
fn mouse_box((x, y): (i32, i32), unit: f32) -> Bounds {
    let far = |v: f32| (v * unit) as i32;
    (x - far(3.), y - far(3.), x + far(15.), y + far(22.))
}

impl Scene {
    fn now(near: Near) -> Self {
        let mouse = crate::input::cursor_pos();
        let thing = match near {
            Near::Thing(l, t, r, b) if r > l && b > t => Some((l, t, r, b)),
            _ => None,
        };
        let main = crate::panel::active_monitor();
        let point = thing.map(|(l, t, r, b)| (l + (r - l) / 2, t + (b - t) / 2)).or(mouse)
            .unwrap_or(((main.0 + main.2) / 2, (main.1 + main.3) / 2));
        let screen = monitor_at(point.0, point.1).unwrap_or(main);
        let unit = unit_at(point.0, point.1);
        let mut taken = crate::notes::areas();
        taken.extend(crate::slips::areas());
        taken.extend(crate::caption::area());
        // The notch, which is left out of captures.
        let bar = crate::slips::bar_room(screen, (208. * unit) as i32, (48. * unit) as i32);
        taken.push(bar);
        // Only the part of the thing that is on this screen. Beside something huge there is no room.
        let shown = thing.map(|(l, t, r, b)| (l.max(screen.0), t.max(screen.1), r.min(screen.2), b.min(screen.3)))
            .filter(|(l, t, r, b)| r > l && b > t && (r - l) as i64 * (b - t) as i64 * 2 < (screen.2 - screen.0) as i64 * (screen.3 - screen.1) as i64);
        let mouse = mouse_box(mouse.unwrap_or(point), unit);
        if shown.is_some() {
            taken.push(mouse);
        }
        Self { aim: shown.unwrap_or(mouse), thing: shown.is_some(), bar: (near == Near::Bar).then_some(bar), screen, unit, taken }
    }

    /// Places beside it, the best side first. All of them are on the screen.
    fn sides(&self, (w, h): (i32, i32)) -> Vec<(i32, i32)> {
        let (l, t, r, b) = self.aim;
        let far = |v: f32| (v * self.unit) as i32;
        let gap = far(if self.thing { 11. } else { 4. });
        let (right, left, above, below) = (r + gap, l - gap - w, t - gap - h, b + gap);
        let places = if self.thing {
            vec![(l, below), (right, t), (left, t), (r - w, below), (l, above), (r - w, above), (right, b - h), (left, b - h)]
        } else {
            let level = b - far(4.);
            vec![(right, level), (left, level), (right, above), (left, above), (right, t - h / 2), (left, t - h / 2)]
        };
        let edge = far(8.);
        let (sl, st, sr, sb) = self.screen;
        let within = |v: i32, low: i32, high: i32| v.min(high).max(low);
        places.into_iter().map(|(x, y)| (within(x, sl + edge, sr - edge - w), within(y, st + edge, sb - edge - h))).collect()
    }

    /// The first side that is free. Another one must cover much less to be taken instead. Also says
    /// whether it is good: nothing of ours and nothing on the screen under it.
    fn spot(&self, size: (i32, i32), map: Option<&(ScreenMap, (i32, i32))>) -> ((i32, i32), bool) {
        let sides = self.sides(size);
        let own = |(x, y): (i32, i32)| (x, y, x + size.0, y + size.1);
        let mut free: Vec<_> = sides.iter().copied()
            .filter(|p| !touches(own(*p), self.aim, 0) && !self.taken.iter().any(|t| touches(own(*p), *t, 0))).collect();
        if free.is_empty() {
            // Only the thing itself, or the mouse, is never covered.
            free = sides.iter().copied().filter(|p| !touches(own(*p), self.aim, 0)).collect();
        }
        let first = free.first().copied().unwrap_or(sides[0]);
        let apart = |p| !touches(own(p), self.aim, 0) && !self.taken.iter().any(|t| touches(own(p), *t, 0));
        let Some((map, (left, top))) = map else { return (first, apart(first)) };
        let mut best: Option<((i32, i32), crate::placement::Area)> = None;
        for place in free {
            let cell = |v: i32| (v.max(0) / CELL) as usize;
            let Some(area) = map.at(cell(place.0 - left), cell(place.1 - top), cell(size.0), cell(size.1)) else { continue };
            if best.is_none_or(|(_, b)| area.beats(&b)) {
                best = Some((place, area));
            }
        }
        best.map_or((first, false), |(place, area)| (place, area.is_blank() && apart(place)))
    }

    /// Beside its aim if a side is blank, else anywhere on the screen. Returns the place and whether it
    /// covers something.
    fn place(&self, size: (i32, i32)) -> ((i32, i32), bool) {
        if let Some(bar) = self.bar { return (self.at_bar(bar, size), false); }
        let (side, good) = self.spot(size, self.look(size).as_ref());
        if good {
            return (side, false);
        }
        self.screen_map().and_then(|map| self.anywhere(size, &map, self.aim, &[])).unwrap_or((side, true))
    }

    /// In the middle, right below the bar, or above it when the bar is at the bottom.
    fn at_bar(&self, bar: Bounds, (w, h): (i32, i32)) -> (i32, i32) {
        let gap = (8. * self.unit) as i32;
        let low = bar.1 > (self.screen.1 + self.screen.3) / 2;
        ((bar.0 + bar.2 - w) / 2, if low { bar.1 - gap - h } else { bar.3 + gap })
    }

    /// The whole screen as it is now.
    fn screen_map(&self) -> Option<ScreenMap> {
        let (left, top, right, bottom) = self.screen;
        let (cols, rows) = ((right - left) / CELL, (bottom - top) / CELL);
        if cols <= 0 || rows <= 0 {
            return None;
        }
        let bgra = crate::screenshot::capture_without(None, (left, top, cols * CELL, rows * CELL), cols, rows).ok()?;
        ScreenMap::new(&bgra, cols as usize, rows as usize)
    }

    /// The best place close to `from` on a picture of the whole screen, never on the aim, on something of
    /// ours or on `also`.
    fn anywhere(&self, (w, h): (i32, i32), map: &ScreenMap, from: Bounds, also: &[Bounds]) -> Option<((i32, i32), bool)> {
        let (left, top) = (self.screen.0, self.screen.1);
        let cells = |b: &Bounds| ((b.0 - left) / CELL, (b.1 - top) / CELL, (b.2 - left) / CELL, (b.3 - top) / CELL);
        let off: Vec<Bounds> = self.taken.iter().chain(also).chain([&self.aim]).map(cells).collect();
        let area = map.clear(cells(&from), ((w + CELL - 1) / CELL) as usize, ((h + CELL - 1) / CELL) as usize, &off)?;
        Some(((left + area.x as i32 * CELL, top + area.y as i32 * CELL), !area.is_blank()))
    }

    /// The corner for the dot. None far from the aim, where it would claim to belong to something else.
    fn dot(&self, at: (i32, i32), size: (i32, i32)) -> Option<(bool, bool)> {
        if self.bar.is_some() { return None; }
        let own = (at.0, at.1, at.0 + size.0, at.1 + size.1);
        let (a, b) = crate::placement::link(own, self.aim);
        let far = ((b.0 - a.0) as f32).hypot((b.1 - a.1) as f32);
        (far <= 48. * self.unit).then(|| self.corner(at, size))
    }

    /// Looks only at the part of the screen where the bubble could go, which is quick.
    fn look(&self, (w, h): (i32, i32)) -> Option<(ScreenMap, (i32, i32))> {
        let sides = self.sides((w, h));
        let (sl, st, sr, sb) = self.screen;
        let left = sides.iter().map(|p| p.0 - 16).min()?.max(sl);
        let top = sides.iter().map(|p| p.1 - 16).min()?.max(st);
        let right = sides.iter().map(|p| p.0 + w + 16).max()?.min(sr);
        let bottom = sides.iter().map(|p| p.1 + h + 16).max()?.min(sb);
        let (cols, rows) = ((right - left) / CELL, (bottom - top) / CELL);
        if cols <= 0 || rows <= 0 {
            return None;
        }
        let bgra = crate::screenshot::capture_without(None, (left, top, cols * CELL, rows * CELL), cols, rows).ok()?;
        Some((ScreenMap::new(&bgra, cols as usize, rows as usize)?, (left, top)))
    }

    /// Which corner of the bubble is closest, as (right, bottom).
    fn corner(&self, (x, y): (i32, i32), (w, h): (i32, i32)) -> (bool, bool) {
        let (l, t, r, b) = self.aim;
        let far = |right: bool, bottom: bool| {
            let (cx, cy) = (if right { x + w } else { x }, if bottom { y + h } else { y });
            let (dx, dy) = ((cx - cx.clamp(l, r)) as i64, (cy - cy.clamp(t, b)) as i64);
            let (mx, my) = ((cx - (l + r) / 2) as i64, (cy - (t + b) / 2) as i64);
            (dx * dx + dy * dy, mx * mx + my * my)
        };
        [(false, false), (true, false), (false, true), (true, true)].into_iter()
            .min_by_key(|(right, bottom)| far(*right, *bottom)).unwrap_or_default()
    }
}

/// The bubble on the screen.
struct Open {
    id: u64,
    look: Look,
    /// The whole labels. On the buttons they may be cut short.
    labels: Vec<String>,
    body: Panel,
    keys: Option<Panel>,
    picture: Pixmap,
    /// Left, top, right and bottom on the screen.
    at: Bounds,
    /// Screen positions, and pixels to draw, per unit of size.
    unit: f32,
    scale: f32,
    /// Pixels to draw per screen position.
    density: f32,
    left: Option<Duration>,
    since: Instant,
    ticked: Instant,
    over: Option<usize>,
    guarded: bool,
    /// Since when it fades, and how visible it was then.
    leaving: Option<(Instant, f32)>,
    /// What it is about: where, how that looked, when it was last seen, and whether it was missing then.
    thing: Option<(Bounds, crate::notes::Look, Instant, bool)>,
    drawn: bool,
    /// Its lines mark the places they come from.
    sourced: bool,
    near: Near,
    /// No blank place was left for it.
    covering: bool,
    aside: Aside,
}

impl Open {
    fn new(id: u64, bubble: &Bubble, guarded: bool) -> Option<Self> {
        let start = Instant::now();
        let look = Look::new(&bubble.text, &bubble.buttons)?;
        let scene = Scene::now(bubble.near);
        let grow = crate::style::text_scale() * SMALLER;
        let unit = scene.unit * grow;
        let size = ((look.size.0 * unit).ceil() as i32, (look.size.1 * unit).ceil() as i32);
        let ((x, y), covering) = scene.place(size);
        let density = density_at(x + size.0 / 2, y + size.1 / 2);
        let scale = if density == scene.unit { unit } else { density * grow };
        let picture = look.draw(scale, scene.dot((x, y), size))?;
        let body = Panel::new("BUADiveBubbleClass", "BUA Dive Bubble").ok()?;
        // Made after the body, so it lies on top of it.
        let keys = if look.buttons.is_empty() { None } else { Some(Panel::clickable("BUADiveBubbleKeysClass", "BUA Dive Buttons").ok()?) };
        if guarded && let Some(keys) = &keys {
            crate::set_confirm_dialog_hwnd(keys.id());
        }
        let _ = take_click();
        let now = Instant::now();
        let labels = bubble.buttons.iter().filter(|l| !l.trim().is_empty()).cloned().collect();
        let thing = Some(scene.aim).filter(|_| scene.thing && !guarded)
            .and_then(|at| Some((at, crate::notes::Look::at(at)?, now, false)));
        let mut open = Self {
            id, look, labels, thing, body, keys, picture, at: (x, y, x + size.0, y + size.1), unit, scale, density,
            left: bubble.stay, since: now, ticked: now, over: None, guarded, leaving: None, drawn: false, sourced: false,
            near: bubble.near, covering, aside: Aside::default(),
        };
        open.present();
        open.body.set_visible(true);
        if let Some(keys) = &open.keys {
            keys.raise();
            keys.set_visible(true);
        }
        tracing::debug!("Bubble on the screen after {} ms", start.elapsed().as_millis());
        Some(open)
    }

    fn opacity(&self) -> f32 {
        if let Some((at, from)) = self.leaving {
            return from * (1. - at.elapsed().as_secs_f32() / LEAVE).clamp(0., 1.);
        }
        // The first frame can be read already.
        if animations_on() { (0.45 + 0.55 * self.since.elapsed().as_secs_f32() / ENTER).min(1.) } else { 1. }
    }

    fn present(&mut self) {
        let opacity = self.opacity();
        let edge = (SHADOW * self.unit).round() as i32;
        self.body.present_scaled(self.at.0 - edge, self.at.1 - edge, &self.picture, self.density, opacity);
        if let Some(keys) = &self.keys
            && let Some(part) = self.look.button_part()
            && let Some(picture) = self.look.draw_buttons(self.scale, self.over)
        {
            let at = |v: f32| (v * self.unit).round() as i32;
            keys.present_scaled(self.at.0 + at(part.0), self.at.1 + at(part.1), &picture, self.density, opacity);
        }
        self.drawn = opacity >= 1.;
    }

    fn button_at(&self, (x, y): (i32, i32)) -> Option<usize> {
        self.look.button_at((x - self.at.0) as f32 / self.unit, (y - self.at.1) as f32 / self.unit)
    }

    /// The area of each item of its list on the screen, for the places they come from.
    fn items(&self) -> Vec<Bounds> {
        crate::caption::items(&self.look.lines).into_iter().map(|(from, to)| {
            let row = |v: f32| self.at.1 + ((PAD.1 + v) * self.unit) as i32;
            (self.at.0, row(from), self.at.2, row(to))
        }).collect()
    }

    /// How long to wait before looking again.
    fn wait(&self) -> Duration {
        Duration::from_millis(if self.leaving.is_some() || !self.drawn { 12 } else if self.over.is_some() { 16 } else { 40 })
    }

    fn leave(&mut self) {
        if self.leaving.is_none() {
            self.leaving = Some((Instant::now(), self.opacity()));
            if std::mem::take(&mut self.sourced) { crate::sources::forget(); }
            STATE.lock().area = None;
        }
    }

    /// Permission was given or refused, so nothing may stand in the way of the next click.
    fn has_left(&self) -> bool {
        self.leaving.is_some_and(|(at, _)| self.guarded || !animations_on() || at.elapsed().as_secs_f32() >= LEAVE)
    }

    /// Whether its thing scrolled, moved or closed, twice in a row so that a flicker does not count.
    fn alone(&mut self, mouse: Option<(i32, i32)>) -> bool {
        let Some((at, look, seen, missing)) = &mut self.thing else { return false };
        // Things often light up under the mouse.
        let under = mouse.is_some_and(|(x, y)| x >= at.0 && x < at.2 && y >= at.1 && y < at.3);
        if seen.elapsed() < CHECK || under {
            return false;
        }
        *seen = Instant::now();
        let gone = crate::notes::Look::at(*at).is_some_and(|now| !look.same(&now));
        std::mem::replace(missing, gone) && gone
    }

    /// Moves to the next best place, where it comes in as it did the first time.
    fn step_aside(&mut self) {
        let scene = Scene::now(self.near);
        let size = (self.at.2 - self.at.0, self.at.3 - self.at.1);
        let Some(map) = scene.screen_map() else { return };
        let Some(((x, y), covering)) = scene.anywhere(size, &map, self.at, &[self.at]) else { return };
        let dot = if self.thing.is_some() || self.near == Near::Mouse { scene.dot((x, y), size) } else { None };
        let Some(picture) = self.look.draw(self.scale, dot) else { return };
        (self.picture, self.at, self.covering) = (picture, (x, y, x + size.0, y + size.1), covering);
        (self.since, self.drawn) = (Instant::now(), false);
        STATE.lock().area = Some(self.at);
    }

    /// Returns the button that was pressed, or `Some(None)` when it is time to go.
    fn tick(&mut self) -> Option<Option<usize>> {
        let passed = self.ticked.elapsed();
        self.ticked = Instant::now();
        let mouse = crate::input::cursor_pos();
        let inside = mouse.is_some_and(|(x, y)| x >= self.at.0 && x < self.at.2 && y >= self.at.1 && y < self.at.3);
        let over = mouse.and_then(|at| self.button_at(at));
        let pressed = take_click()
            .filter(|_| self.since.elapsed() >= SETTLE)
            .and_then(|(down, up)| self.button_at(up).filter(|b| self.button_at(down) == Some(*b)));
        if pressed.is_some() {
            return Some(pressed);
        }
        if !crate::input::is_synthetic_escape_active() && escape_down() {
            return Some(None);
        }
        if self.alone(mouse) {
            if self.keys.is_some() {
                return Some(None);
            }
            // The answer can still be read, but it no longer points at anything.
            self.thing = None;
            if let Some(picture) = self.look.draw(self.scale, None) {
                (self.picture, self.drawn) = (picture, false);
            }
        }
        // Nobody has to hurry while the mouse is on it.
        if let Some(left) = &mut self.left {
            *left = time_left(*left, passed, inside, self.keys.is_none() && is_read_aloud());
            if left.is_zero() {
                return Some(None);
            }
        }
        // Buttons are on the way to be pressed, so only a press on the words moves a bubble that has them.
        let on_buttons = self.look.button_part().is_some_and(|part| mouse.is_some_and(|(x, y)| {
            let (x, y) = ((x - self.at.0) as f32 / self.unit, (y - self.at.1) as f32 / self.unit);
            x >= part.0 && x < part.2 && y >= part.1 && y < part.3
        }));
        let down = left_down();
        if !self.guarded && self.since.elapsed() >= SETTLE
            && self.aside.wants(inside && !on_buttons, down, self.covering && self.keys.is_none(), Instant::now())
        {
            self.step_aside();
        }
        if !self.guarded && self.keys.is_none() && crate::sources::any() {
            self.sourced = true;
            crate::sources::hover(&self.items());
        }
        if over != self.over || !self.drawn {
            self.over = over;
            self.present();
        }
        None
    }
}

/// Forgets a bubble that is no longer needed, and tells whoever waits for it.
fn closed(id: u64, answer: Option<String>) {
    {
        let mut state = STATE.lock();
        state.open.retain(|o| *o != id);
        if let Some(label) = answer {
            state.answer = Some((id, label));
        }
    }
    changed();
}

fn run(rx: mpsc::Receiver<Message>) {
    let mut open: Option<Open> = None;
    // Comes when the one before has faded, or when permission was given. There are never two at once.
    let mut next: Option<(u64, Bubble, bool)> = None;
    loop {
        let message = match &open {
            // Nothing is shown and there is no window, so this thread sleeps.
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            },
            Some(o) => match rx.recv_timeout(o.wait()) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
        };
        pump_messages();
        // Which of them goes: the one on the screen, and the one that waits.
        let asks = |o: &Open| o.guarded && o.leaving.is_none();
        let (mut now, mut waiting) = (false, false);
        let mut new = None;
        match message {
            Some(Message::Show(id, bubble, guarded)) => {
                now = guarded || !open.as_ref().is_some_and(asks);
                waiting = guarded || !next.as_ref().is_some_and(|n| n.2);
                new = Some((id, bubble, guarded));
            }
            Some(Message::Hide(id)) => {
                now = open.as_ref().is_some_and(|o| o.id == id);
                waiting = next.as_ref().is_some_and(|n| n.0 == id);
            }
            Some(Message::Clear) => {
                now = !open.as_ref().is_some_and(asks);
                waiting = !next.as_ref().is_some_and(|n| n.2);
            }
            None => {}
        }
        if waiting && let Some((id, ..)) = next.take() {
            closed(id, None);
        }
        if let Some(new) = new {
            if next.is_none() { next = Some(new) } else { closed(new.0, None) }
        }
        if let Some(o) = &mut open {
            if o.leaving.is_none() {
                let pressed = if now { Some(None) } else { o.tick() };
                if let Some(pressed) = pressed {
                    o.leave();
                    closed(o.id, pressed.map(|b| o.labels[b].clone()));
                }
            }
            if !o.has_left() {
                if o.leaving.is_some() {
                    o.present();
                }
                continue;
            }
            drop_open(&mut open);
        }
        if let Some((id, bubble, guarded)) = next.take() {
            put(&mut open, id, &bubble, guarded);
        }
    }
}

fn drop_open(open: &mut Option<Open>) {
    let Some(old) = open.take() else { return };
    if old.guarded {
        crate::set_confirm_dialog_hwnd(0);
    }
    STATE.lock().area = None;
    if old.leaving.is_none() {
        closed(old.id, None);
    }
}

fn put(open: &mut Option<Open>, id: u64, bubble: &Bubble, guarded: bool) {
    drop_open(open);
    *open = Open::new(id, bubble, guarded);
    match open {
        Some(o) => STATE.lock().area = Some(o.at),
        None => {
            // Never leave a question open that nobody can see.
            if guarded {
                crate::set_confirm_dialog_hwnd(0);
            }
            closed(id, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| t.to_string()).collect()
    }

    const LIST: &str = "Two things need you today:\n- **Report** for Amina, before 14:00\n- **Call** the bank about the card";

    fn samples() -> Vec<(&'static str, &'static str, Vec<String>)> {
        vec![
            ("line", "The shop closes at **18:00** today.", vec![]),
            ("list", LIST, vec![]),
            ("undo", "3 photos are in Trip.", labels(&["Undo"])),
            ("two", "Send this to **Ana Silva**?\n“I am running ten minutes late, please start without me…”", labels(&["Send", "No"])),
            ("three", "Send this to **Ana Silva**?\n“I am running ten minutes late, please start without me…”", labels(&["Yes", "No"])),
            ("choice", "I found three trains that arrive before noon. Which one do you want?", labels(&["The 08:10", "The 09:25", "The 10:40 with one change"])),
        ]
    }

    /// The bubble as it looks on a page with a mouse on it.
    fn picture(look: &Look, light: bool, corner: (bool, bool), scale: f32) -> Pixmap {
        let body = look.draw(scale, Some(corner)).unwrap();
        let mut page = Pixmap::new(body.width() + 60, body.height() + 60).unwrap();
        page.fill(if light { Color::from_rgba8(250, 250, 252, 255) } else { Color::from_rgba8(24, 25, 29, 255) });
        let ink = if light { (70, 74, 82) } else { (150, 154, 162) };
        for row in 0..page.height() / (22. * scale) as u32 {
            let base = ((row as f32 + 0.8) * 22. * scale) as i32;
            draw_text_at(&mut page, inter(false).unwrap(), "Text of the page that is behind the bubble and goes on", 13. * scale, 8., base, ink, 1.);
        }
        let paint = tiny_skia::PixmapPaint::default();
        page.draw_pixmap(30, 30, body.as_ref(), &paint, Transform::identity(), None);
        if let Some(keys) = look.draw_buttons(scale, None) {
            let part = look.button_part().unwrap();
            let at = |v: f32| 30 + ((SHADOW + v) * scale).round() as i32;
            page.draw_pixmap(at(part.0), at(part.1), keys.as_ref(), &paint, Transform::identity(), None);
        }
        page
    }

    #[test]
    fn it_is_solid_and_whole_and_its_buttons_fit() {
        for (name, text, buttons) in samples() {
            let look = Look::new(text, &buttons).unwrap();
            assert!(look.size.0 <= WIDTH + PAD.0 * 2. + 0.5, "{name}");
            assert_eq!(look.buttons.len(), buttons.len(), "{name}");
            for (i, (a, _)) in look.buttons.iter().enumerate() {
                assert!(a.0 >= PAD.0 && a.2 <= look.size.0 - PAD.0 + 0.5 && a.3 < look.size.1, "{name}");
                assert_eq!(look.button_at((a.0 + a.2) / 2., (a.1 + a.3) / 2.), Some(i));
                assert!(look.lines.last().is_none_or(|l| PAD.1 + l.top + LINE < a.1));
            }
            assert_eq!(look.button_at(2., 2.), None);
            let start = Instant::now();
            let body = look.draw(1.5, Some((false, false))).unwrap();
            println!("{name}: {:?}", start.elapsed());
            let edge = (SHADOW * 1.5) as u32;
            assert!((edge + 30..body.width() - edge - 30).all(|x| body.pixel(x, body.height() / 2).unwrap().alpha() >= 250), "{name}");
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                for (light, shade) in [(true, "light"), (false, "dark")] {
                    let corner = (name == "two", name == "choice");
                    picture(&look, light, corner, 2.).save_png(std::path::Path::new(&dir).join(format!("bubble-{name}-{shade}.png"))).unwrap();
                }
            }
        }
        assert!(Look::new("  ", &[]).is_none());
    }

    #[test]
    fn clicks_between_the_buttons_reach_the_app_below() {
        let look = Look::new("Send it?", &labels(&["Yes", "Not yet"])).unwrap();
        let keys = look.draw_buttons(2., Some(1)).unwrap();
        let gap = ((look.buttons[0].0.2 - look.buttons[0].0.0 + BETWEEN / 2.) * 2.) as u32;
        assert_eq!(keys.pixel(gap, keys.height() / 2).unwrap().alpha(), 0);
        assert_eq!(keys.pixel(gap - 12, keys.height() / 2).unwrap().alpha(), 255);
    }

    #[test]
    fn only_short_answers_use_the_bubble() {
        assert!(fits_bubble("The shop closes at 18:00.") && fits_bubble(LIST));
        assert!(!fits_bubble("# Today\nTwo things") && !fits_bubble("**Today**\nTwo things"));
        assert!(fits_bubble("**Yes.**") && fits_bubble("**Ana** or **Sam**"));
        assert!(!fits_bubble(&"some more words that go on ".repeat(12)));
    }

    const SIZE: (i32, i32) = (300, 120);

    fn scene(aim: Bounds, thing: bool, screen: Bounds, unit: f32) -> Scene {
        Scene { aim, thing, bar: None, screen, unit, taken: Vec::new() }
    }

    fn inside(own: Bounds, screen: Bounds) -> bool {
        own.0 >= screen.0 && own.1 >= screen.1 && own.2 <= screen.2 && own.3 <= screen.3
    }

    #[test]
    fn it_stays_on_the_right_screen_and_never_covers_the_mouse() {
        // The main screen, one at its left with other scaling, and one above.
        for (screen, unit) in [((0, 0, 1920, 1080), 1.), ((-2560, -300, 0, 1140), 1.5), ((200, -1080, 2120, 0), 1.25)] {
            let (l, t, r, b) = screen;
            for mouse in [(l + 2, t + 2), (r - 2, t + 60), (l + 3, b - 3), (r - 3, b - 3), ((l + r) / 2, (t + b) / 2)] {
                let scene = scene(mouse_box(mouse, unit), false, screen, unit);
                let (x, y) = scene.spot(SIZE, None).0;
                let own = (x, y, x + SIZE.0, y + SIZE.1);
                assert!(inside(own, screen), "{own:?} on {screen:?}");
                assert!(!touches(own, scene.aim, 0), "{own:?} covers the mouse at {mouse:?}");
            }
        }
    }

    #[test]
    fn a_yes_or_no_is_always_at_the_bar() {
        let screen = (0, 0, 1920, 1080);
        for (bar, top) in [((752, 0, 1168, 48), 56), ((752, 1032, 1168, 1080), 1032 - 8 - SIZE.1)] {
            for mouse in [(5, 5), (960, 60), (1900, 1000)] {
                let scene = Scene { bar: Some(bar), ..scene(mouse_box(mouse, 1.), false, screen, 1.) };
                let ((x, y), _) = scene.place(SIZE);
                assert_eq!((x + SIZE.0 / 2, y), (960, top));
                assert!(scene.dot((x, y), SIZE).is_none());
            }
        }
    }

    #[test]
    fn it_sits_on_the_free_side_of_a_thing() {
        let screen = (0, 0, 1920, 1080);
        let button = (800, 500, 900, 540);
        let mut near = scene(button, true, screen, 1.);
        let (x, y) = near.spot(SIZE, None).0;
        assert_eq!((x, y), (800, 551), "just below");
        assert_eq!(near.corner((x, y), SIZE), (false, false));
        // A note below it, and the mouse at its right.
        near.taken = vec![(780, 560, 1000, 600), (910, 500, 925, 520)];
        let (x, y) = near.spot(SIZE, None).0;
        let own = (x, y, x + SIZE.0, y + SIZE.1);
        assert!(near.taken.iter().all(|t| !touches(own, *t, 0)) && !touches(own, button, 0), "{own:?}");
        // Text everywhere but at the right.
        near.taken.clear();
        let (cols, rows) = (960, 540);
        let mut bgra = vec![250u8; cols * rows * 4];
        for (i, pixel) in bgra.chunks_exact_mut(4).enumerate() {
            let (cx, cy) = (i % cols, i / cols);
            if cx < 450 && cx % 3 == 0 && cy % 8 < 4 {
                pixel[..3].fill(0);
            }
        }
        let map = (ScreenMap::new(&bgra, cols, rows).unwrap(), (0, 0));
        assert_eq!(near.spot(SIZE, Some(&map)), ((911, 500), true));
        // The bottom right corner of the screen: it goes to the left, and the dot is at its lower right.
        let corner = scene((1800, 1040, 1900, 1075), true, screen, 1.);
        let (x, y) = corner.spot(SIZE, None).0;
        assert!(x + SIZE.0 <= 1800 && y + SIZE.1 <= 1072);
        assert_eq!(corner.corner((x, y), SIZE), (true, true));
    }

    /// A picture of a screen full of text, but for one blank rectangle given in samples.
    fn full_page(cols: usize, rows: usize, (l, t, r, b): Bounds) -> ScreenMap {
        let mut bgra = vec![250u8; cols * rows * 4];
        for (i, pixel) in bgra.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % cols) as i32, (i / cols) as i32);
            let gap = x >= l && x < r && y >= t && y < b;
            if !gap && x % 3 == 0 && y % 8 < 4 {
                pixel[..3].fill(0);
            }
        }
        ScreenMap::new(&bgra, cols, rows).unwrap()
    }

    #[test]
    fn a_full_page_leaves_it_the_only_blank_area() {
        let button = (100, 100, 200, 140);
        let near = scene(button, true, (0, 0, 1920, 1080), 1.);
        let map = full_page(960, 540, (600, 300, 800, 420));
        let ((x, y), covering) = near.anywhere(SIZE, &map, near.aim, &[]).unwrap();
        assert!(!covering && x >= 1200 && x + SIZE.0 <= 1600 && y >= 600 && y + SIZE.1 <= 840, "{x} {y}");
        assert_eq!(near.dot((x, y), SIZE), None, "far away, so no dot");
        assert_eq!(near.dot((100, 151), SIZE), Some((false, false)));
        // With no blank place at all it still finds one that is not on the thing.
        let ((x, y), covering) = near.anywhere(SIZE, &full_page(960, 540, (0, 0, 0, 0)), near.aim, &[]).unwrap();
        assert!(covering && !touches((x, y, x + SIZE.0, y + SIZE.1), button, 0), "{x} {y}");
        // Stepping aside goes somewhere else.
        let open = full_page(960, 540, (0, 0, 960, 540));
        let first = near.anywhere(SIZE, &open, near.aim, &[]).unwrap().0;
        let own = (first.0, first.1, first.0 + SIZE.0, first.1 + SIZE.1);
        let next = near.anywhere(SIZE, &open, own, &[own]).unwrap().0;
        assert!(!touches((next.0, next.1, next.0 + SIZE.0, next.1 + SIZE.1), own, 0), "{first:?} {next:?}");
    }

    #[test]
    fn it_searches_only_the_screen_of_its_thing() {
        // A second screen at the left of the main one.
        let screen = (-2560, -200, 0, 1240);
        let near = scene((-300, 100, -200, 140), true, screen, 1.);
        let map = full_page(1280, 720, (100, 400, 400, 600));
        let ((x, y), covering) = near.anywhere(SIZE, &map, near.aim, &[]).unwrap();
        assert!(!covering && inside((x, y, x + SIZE.0, y + SIZE.1), screen), "{x} {y}");
        assert!(x >= -2360 && x + SIZE.0 <= -1760 && y >= 600 && y + SIZE.1 <= 1000, "{x} {y}");
    }

    #[test]
    fn searching_the_whole_screen_is_quick() {
        let near = scene((900, 500, 1000, 540), true, (0, 0, 2560, 1440), 1.);
        let (cols, rows) = (1280, 720);
        let mut bgra = vec![250u8; cols * rows * 4];
        for (i, pixel) in bgra.chunks_exact_mut(4).enumerate() {
            if (i % cols) % 3 == 0 && (i / cols) % 8 < 4 {
                pixel[..3].fill(0);
            }
        }
        let start = Instant::now();
        let map = ScreenMap::new(&bgra, cols, rows).unwrap();
        assert!(near.anywhere(SIZE, &map, near.aim, &[]).is_some());
        let took = start.elapsed();
        println!("a full page was searched in {took:?}");
        // The test build without optimisation is many times slower than the app.
        let most = if cfg!(debug_assertions) { 1000 } else { 30 };
        assert!(took < Duration::from_millis(most), "{took:?}");
    }

    /// Real windows, as far as the test computer has a desktop. Nothing is typed or clicked in other apps.
    #[cfg(windows)]
    #[test]
    fn a_question_can_be_answered_hidden_and_replaced() {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};
        let until = |what: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !what() && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(5));
            }
            what()
        };
        let ask = || Bubble { text: "Send this?".into(), near: Near::Mouse, buttons: labels(&["Send", "No"]), stay: None };
        let before = unsafe { GetForegroundWindow() };
        let start = Instant::now();
        let id = show_guarded_bubble(ask());
        assert!(until(&|| bubble_area().is_some()));
        println!("on the screen after {:?}", start.elapsed());
        assert_eq!(unsafe { GetForegroundWindow() }, before, "the focus stays");
        let hwnd = crate::confirm_dialog_hwnd();
        assert!(hwnd != 0 && crate::ensure_not_confirm_dialog(hwnd).is_err());
        // A click message without the user's mouse on the button does nothing.
        std::thread::sleep(SETTLE);
        let keys = HWND(hwnd as *mut _);
        for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            unsafe { SendMessageW(keys, message, WPARAM(1), LPARAM(0x000a_000a)) };
        }
        std::thread::sleep(Duration::from_millis(120));
        assert!(bubble_open(id) && bubble_answer(id).is_none());
        // Another bubble waits until this one is gone.
        let other = show_bubble(Bubble { buttons: Vec::new(), stay: Some(Duration::from_millis(150)), ..ask() });
        std::thread::sleep(Duration::from_millis(80));
        assert!(bubble_open(id) && bubble_open(other));
        hide_bubble(id);
        assert!(until(&|| !bubble_open(id)) && until(&|| crate::confirm_dialog_hwnd() == 0));
        assert!(until(&|| !bubble_open(other)) && until(&|| bubble_area().is_none()), "it goes by itself");
        let (one, two) = (show_bubble(ask()), show_bubble(ask()));
        assert!(until(&|| !bubble_open(one)) && bubble_open(two));
        hide_bubble(two);
        assert!(until(&|| !bubble_open(two)));
        // It stays while it is read aloud, and goes a little after that ended.
        crate::read_aloud(true);
        let read = show_bubble(Bubble { buttons: Vec::new(), stay: Some(Duration::from_millis(100)), ..ask() });
        std::thread::sleep(Duration::from_millis(400));
        assert!(bubble_open(read));
        crate::read_aloud(false);
        assert!(until(&|| !bubble_open(read)) && until(&|| bubble_area().is_none()));
        let look = Instant::now();
        let seen = Scene::now(Near::Mouse).screen_map().is_some();
        println!("the whole screen was looked at ({seen}) in {:?}", look.elapsed());
        // "Stop" leaves nothing behind but the request for permission, which ends by itself.
        let (asked, two) = (show_guarded_bubble(ask()), show_bubble(ask()));
        clear_bubbles();
        assert!(until(&|| !bubble_open(two)) && bubble_open(asked));
        hide_bubble(asked);
        assert!(until(&|| crate::confirm_dialog_hwnd() == 0 && !bubble_open(asked)));
        let two = show_bubble(ask());
        clear_bubbles();
        assert!(until(&|| bubble_area().is_none() && !bubble_open(two)));
    }
}
