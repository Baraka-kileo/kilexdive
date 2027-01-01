//! The pink pointer. It comes out of the notch when a job starts, stays for the whole job, changes
//! shape with what it does, and goes back when the job ends. What it is doing is said in the notch.
use crate::annotate::Ink;
use crate::panel::{active_monitor, escape_down, pump_messages, unit_at, Panel};
use crate::style::{pointer_look, Effect, Form, PointerLook};
use anyhow::Result;
use buadive_core::SteeringHub;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// Pointer size compared with the drawing.
const SIZE: f32 = 1.2;
const TRAIL: usize = 7;
/// Rest at the end of a job before the pointer goes back to the notch. A new job goes on from there.
const LINGER: Duration = Duration::from_secs(4);
/// The rest begins at full strength, then dims to this.
const FULL: Duration = Duration::from_millis(600);
const DIMMED: f32 = 0.7;
/// How often it is put back on top of menus while it is seen.
const RAISE: Duration = Duration::from_millis(500);
const EFFECT: Duration = Duration::from_millis(340);
const FRAME: Duration = Duration::from_millis(14);

#[derive(Debug, Clone)]
pub struct CursorState {
    pub x: i32,
    pub y: i32,
    pub label: String,
    pub visible: bool,
}

/// What the pointer looks like while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Clicking and pointing.
    Arrow,
    /// Writing and drawing.
    Pen,
    /// Dragging.
    Hand,
    /// Choosing an area of the screen.
    Cross,
    /// Waiting for a page.
    Ring,
}

enum CursorCmd {
    GlideTo { to: (f32, f32), ms: f32, ripple: bool },
    Follow(i32, i32),
    /// Where the next letter of a note goes.
    Pen(i32, i32),
    PenDone,
    /// Draws marks on the screen.
    Trace(Vec<Ink>),
    Shape(Shape),
    Working(bool),
    Outline { rect: (i32, i32, i32, i32), crop: bool },
    /// Carries the last cropped picture to a place.
    Carry(i32, i32),
    /// Shows the chosen look around this place.
    Sample(i32, i32),
    Hide,
    Shutdown,
}

/// Where the pointer is, or `None` while it is away.
static PLACE: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static PEN: Mutex<Option<mpsc::Sender<CursorCmd>>> = Mutex::new(None);

pub fn pointer_position() -> Option<(i32, i32)> {
    *PLACE.lock()
}

/// Notes are drawn by another thread, and the pointer writes them.
pub(crate) fn pen_at(x: i32, y: i32) {
    if let Some(tx) = PEN.lock().as_ref() {
        let _ = tx.send(CursorCmd::Pen(x, y));
    }
}

pub(crate) fn pen_done() {
    if let Some(tx) = PEN.lock().as_ref() {
        let _ = tx.send(CursorCmd::PenDone);
    }
}

/// Shows the chosen look: a short glide and two clicks near the middle of the screen in use, about
/// 1.6 seconds. Nothing is really clicked. Does nothing while a job is running.
pub fn show_pointer_sample() {
    let (left, top, right, bottom) = active_monitor();
    if let Some(tx) = PEN.lock().as_ref() {
        let _ = tx.send(CursorCmd::Sample((left + right) / 2, (top + bottom) / 2));
    }
}

#[derive(Clone)]
pub struct CursorAnimator {
    tx: mpsc::Sender<CursorCmd>,
    hub: SteeringHub,
    arrival: Arc<Mutex<Instant>>,
}

impl CursorAnimator {
    pub fn start(hub: SteeringHub, _human_override: bool) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<CursorCmd>();
        let worker = hub.clone();
        std::thread::Builder::new().name("buadive-cursor-overlay".into()).spawn(move || {
            if let Err(e) = run_overlay_loop(rx, worker) {
                tracing::warn!("Cursor overlay thread ended: {e:#}");
            }
        })?;
        *PEN.lock() = Some(tx.clone());
        Ok(Self { tx, hub, arrival: Arc::new(Mutex::new(Instant::now())) })
    }

    /// Starts moving and returns at once. Use `arrive` to act when the pointer gets there. The label
    /// is not drawn: the notch says what is happening.
    pub fn glide_to(&self, x: i32, y: i32, duration_ms: u64, _label: impl Into<String>, ripple: bool) -> bool {
        if self.hub.is_cancelled() || is_escape_pressed() {
            self.hub.request_cancel();
            return false;
        }
        let from = pointer_position().unwrap_or_else(|| {
            let (x, y) = home();
            (x as i32, y as i32)
        });
        let far = ((x - from.0) as f32).hypot((y - from.1) as f32);
        // A short time asked for by a fast series of moves is kept.
        let ms = if duration_ms < 100 { travel(far).min(duration_ms as f32) } else { travel(far) };
        *self.arrival.lock() = Instant::now() + Duration::from_secs_f32(ms / 1000.);
        self.send(CursorCmd::GlideTo { to: (x as f32, y as f32), ms, ripple });
        true
    }

    /// Waits until the pointer is there, so that a click is seen where it happens. False if the job
    /// was stopped on the way.
    pub fn arrive(&self) -> bool {
        let end = (*self.arrival.lock()).min(Instant::now() + Duration::from_millis(260));
        loop {
            if self.hub.is_cancelled() {
                return false;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(Duration::from_millis(8)));
        }
    }

    /// Track submitted gesture samples. The renderer coalesces them at frame rate.
    pub fn follow(&self, x: i32, y: i32) {
        self.send(CursorCmd::Follow(x, y));
    }

    /// Goes along the marks while they are drawn.
    pub(crate) fn trace(&self, ink: Vec<Ink>) {
        self.send(CursorCmd::Trace(ink));
    }

    pub fn shape(&self, shape: Shape) {
        self.send(CursorCmd::Shape(shape));
    }

    /// Whether a job is running. The pointer stays on the screen for all of it.
    pub fn working(&self, on: bool) {
        self.send(CursorCmd::Working(on));
    }

    /// Lights up the item about to be clicked, or shows the area being cropped.
    pub fn outline(&self, rect: (i32, i32, i32, i32), crop: bool) {
        self.send(CursorCmd::Outline { rect, crop });
    }

    /// Shows the last cropped picture travelling to where it is pasted. Does nothing without one.
    pub fn carry_to(&self, x: i32, y: i32) {
        self.send(CursorCmd::Carry(x, y));
    }

    pub fn hide(&self) {
        self.send(CursorCmd::Hide);
    }

    pub fn shutdown(&self) {
        self.send(CursorCmd::Shutdown);
    }

    fn send(&self, command: CursorCmd) {
        let _ = self.tx.send(command);
    }
}

/// Milliseconds for a move. Far ones take a little longer, never in proportion.
fn travel(far: f32) -> f32 {
    (80. + 30. * (1. + far / 24.).log2()) / 1.3
}

/// Just beside the notch.
fn home() -> (f32, f32) {
    let screen = active_monitor();
    let (x, y) = crate::slips::beside_bar(screen, (40. * unit_at((screen.0 + screen.2) / 2, screen.1 + 20)) as i32);
    (x as f32, y as f32)
}

struct Motion {
    start: Instant,
    from: (f32, f32),
    to: (f32, f32),
    ms: f32,
    /// Straight, for following a gesture or an edge.
    line: bool,
    ripple: bool,
}

impl Motion {
    /// The position, and whether it has arrived.
    fn sample(&self, now: Instant) -> ((f32, f32), bool) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() * 1000. / self.ms.max(1.)).min(1.);
        // Leaves gently, arrives softly.
        let u = 0.35 * t * t * t * (10. + t * (6. * t - 15.)) + 0.65 * (1. - (1. - t).powi(4));
        let (dx, dy) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        let arc = if self.line { 0. } else { 4. * u * (1. - u) * 0.085f32.min(34. / dx.hypot(dy).max(1.)) };
        if t >= 1. {
            return (self.to, true);
        }
        ((self.from.0 + dx * u - dy * arc, self.from.1 + dy * u + dx * arc), false)
    }
}

/// Everything about the pointer that changes over time.
struct Pointer {
    at: (f32, f32),
    motion: Option<Motion>,
    shape: Shape,
    shaped: Instant,
    /// Sideways speed, which tilts it.
    speed: (f32, f32),
    trail: VecDeque<(f32, f32)>,
    /// 1 normally, smaller while it presses.
    press: f32,
    pressed: Option<Instant>,
    ring: Option<(Instant, (f32, f32))>,
    opacity: f32,
    working: bool,
    /// When to go back to the notch, once nothing is happening.
    leave: Option<Instant>,
    leaving: bool,
    /// Showing the chosen look, and the click still to come.
    sample: bool,
    second: Option<(Instant, (f32, f32))>,
    frame: Instant,
}

impl Pointer {
    fn new() -> Self {
        let now = Instant::now();
        Self { at: (0., 0.), motion: None, shape: Shape::Arrow, shaped: now, speed: (0., 0.), trail: VecDeque::new(),
            press: 1., pressed: None, ring: None, opacity: 0., working: false, leave: None, leaving: false, sample: false, second: None, frame: now }
    }

    fn away(&self) -> bool {
        self.opacity <= 0. && self.motion.is_none()
    }

    fn change(&mut self, shape: Shape) {
        self.change_at(Instant::now(), shape);
    }

    fn change_at(&mut self, now: Instant, shape: Shape) {
        if self.shape != shape {
            (self.shape, self.shaped) = (shape, now);
        }
    }

    /// Moves the pen along the marks that are being drawn. At the end `ink` is empty.
    fn draw_along(&mut self, ink: &mut Vec<Ink>, now: Instant) {
        let place = |(x, y): (i32, i32)| (x as f32, y as f32);
        let Some(i) = ink.iter().position(|s| now < s.end()) else {
            if let Some(last) = ink.last() {
                (self.motion, self.at) = (None, place(last.sample(1.).1));
                self.change_at(now, Shape::Arrow);
                self.leave = (!self.working).then(|| now + LINGER);
                ink.clear();
            }
            return;
        };
        let stroke = &ink[i];
        let begins = stroke.start + stroke.approach;
        if now < begins {
            // Between two marks the pen is lifted.
            let to = place(stroke.sample(0.).1);
            if self.motion.as_ref().is_none_or(|m| m.to != to) && (self.away() || self.at != to) {
                self.go_at(now, to, (begins - now).as_secs_f32() * 1000., i > 0, false);
            }
        } else {
            (self.motion, self.at) = (None, place(stroke.sample(stroke.progress(now)).1));
            self.leave = (!self.working).then(|| now + LINGER);
        }
    }

    fn go(&mut self, to: (f32, f32), ms: f32, line: bool, ripple: bool) {
        self.go_at(Instant::now(), to, ms, line, ripple);
    }

    fn go_at(&mut self, now: Instant, to: (f32, f32), ms: f32, line: bool, ripple: bool) {
        if self.away() {
            self.at = home();
            self.trail.clear();
            self.frame = now;
        }
        (self.leaving, self.sample, self.second) = (false, false, None);
        self.leave = (!self.working).then(|| now + Duration::from_secs_f32(ms / 1000.) + LINGER);
        self.motion = Some(Motion { start: now, from: self.at, to, ms, line, ripple });
    }

    /// A job starts. The pointer comes out beside the notch, or goes on from where it rests.
    fn begin(&mut self) {
        (self.working, self.leave, self.sample, self.second) = (true, None, false, None);
        if self.leaving {
            (self.leaving, self.motion) = (false, None);
        }
        if self.away() {
            let (x, y) = home();
            let unit = unit_at(x as i32, y as i32);
            self.go((x + 244. * unit, y - 8. * unit), 200., false, false);
        }
    }

    /// The job was stopped: back to the notch at once.
    fn stop(&mut self, now: Instant) {
        (self.working, self.sample, self.second) = (false, false, None);
        if self.opacity <= 0. {
            (self.motion, self.leave) = (None, None);
        } else if !self.leaving {
            self.leave = Some(now);
        }
    }

    fn show_sample(&mut self, middle: (f32, f32), unit: f32, now: Instant) {
        let near = |x: f32, y: f32| (middle.0 + x * unit, middle.1 + y * unit);
        let start = if self.away() { near(-120., 50.) } else { self.at };
        self.change(Shape::Arrow);
        self.go(middle, 380., false, true);
        self.at = start;
        if let Some(motion) = &mut self.motion {
            motion.from = start;
        }
        self.sample = true;
        self.second = Some((now + Duration::from_millis(680), near(80., 30.)));
        self.leave = Some(now + Duration::from_millis(1230));
    }

    /// How strongly it is drawn: a little less while it rests after a job.
    fn strength(&self, now: Instant) -> f32 {
        let resting = !self.working && !self.sample && self.motion.is_none()
            && self.leave.is_some_and(|at| at.saturating_duration_since(now) < LINGER - FULL);
        if resting { DIMMED } else { 1. }
    }

    /// Whether it is time to move on by itself.
    fn due(&self, now: Instant) -> bool {
        self.leave.is_some_and(|at| now >= at) || self.second.is_some_and(|(at, _)| now >= at)
    }

    fn step(&mut self, now: Instant) {
        let dt = (now.saturating_duration_since(self.frame).as_secs_f32() * 1000.).clamp(1., 60.);
        self.frame = now;
        if self.away() && self.leave.is_none() {
            return;
        }
        if let Some((_, to)) = self.second.take_if(|(at, _)| now >= *at) {
            let leave = self.leave;
            self.go(to, 180., false, true);
            (self.sample, self.leave) = (true, leave);
        }
        if self.leave.is_some_and(|at| now >= at) {
            self.leave = None;
            if self.opacity > 0. {
                let to = home();
                let far = (to.0 - self.at.0).hypot(to.1 - self.at.1);
                self.change(Shape::Arrow);
                self.motion = Some(Motion { start: now, from: self.at, to, ms: travel(far) * 1.3, line: false, ripple: false });
                self.leaving = true;
            }
        }
        let before = self.at;
        if let Some(motion) = &self.motion {
            let (at, done) = motion.sample(now);
            self.at = at;
            if done {
                if motion.ripple {
                    (self.pressed, self.ring) = (Some(now), Some((now, at)));
                }
                self.motion = None;
            }
        }
        let gone = self.leaving && self.motion.is_none();
        let strength = self.strength(now);
        self.opacity = if gone {
            (self.opacity - dt / 160.).max(0.)
        } else if self.leaving {
            self.opacity
        } else if self.opacity > strength {
            (self.opacity - dt / 1200.).max(strength)
        } else {
            (self.opacity + dt / 90.).min(strength)
        };
        if gone && self.opacity <= 0. {
            self.leaving = false;
        }
        self.speed.0 += ((self.at.0 - before.0) / dt - self.speed.0) * 0.4;
        self.speed.1 += ((self.at.1 - before.1) / dt - self.speed.1) * 0.4;
        if self.speed.0.hypot(self.speed.1) < 0.004 {
            self.speed = (0., 0.);
        }
        self.trail.push_back(self.at);
        while self.trail.len() > TRAIL {
            self.trail.pop_front();
        }
        if self.pressed.is_some_and(|at| now.saturating_duration_since(at) > Duration::from_millis(110)) {
            self.pressed = None;
        }
        let target = if self.pressed.is_some() { 0.8 } else if self.shape == Shape::Hand { 0.9 } else { 1. };
        self.press += (target - self.press) * 0.45;
        if (target - self.press).abs() < 0.004 {
            self.press = target;
        }
        if self.ring.is_some_and(|(at, _)| now.saturating_duration_since(at) > EFFECT) {
            self.ring = None;
        }
    }

    /// Whether the next frame would look the same.
    fn still(&self, now: Instant) -> bool {
        self.motion.is_none() && self.speed == (0., 0.) && self.ring.is_none() && self.pressed.is_none()
            && self.shape != Shape::Ring && self.shaped.elapsed() > Duration::from_millis(240)
            && self.trail.iter().all(|p| *p == self.at) && (self.opacity == 0. || self.opacity == self.strength(now)) && !self.leaving
            && (self.press == 1. || (self.shape == Shape::Hand && self.press == 0.9))
    }
}

/// The same pointer on a clock of the caller, for films and pictures of the app.
pub struct PointerMotion {
    p: Pointer,
    ink: Vec<Ink>,
}

impl Default for PointerMotion {
    fn default() -> Self {
        let mut p = Pointer::new();
        p.working = true;
        Self { p, ink: Vec::new() }
    }
}

impl PointerMotion {
    pub fn target(&mut self, now: Instant, x: i32, y: i32, ms: u64, ripple: bool) {
        self.ink.clear();
        self.p.change_at(now, Shape::Arrow);
        self.go(now, (x as f32, y as f32), (ms as f32).clamp(75., 360.), ripple);
    }

    fn go(&mut self, now: Instant, to: (f32, f32), ms: f32, ripple: bool) {
        let first = self.p.away();
        self.p.go_at(now, to, ms, false, ripple);
        // There is no notch to come out of.
        if first {
            self.p.at = to;
            if let Some(motion) = &mut self.p.motion { motion.from = to; }
        }
    }

    pub fn trace(&mut self, strokes: Vec<Ink>) {
        let Some(first) = strokes.first() else { return };
        let (now, (x, y), ms) = (first.start, first.sample(0.).1, first.approach.as_secs_f32() * 1000.);
        self.p.change_at(now, Shape::Pen);
        self.go(now, (x as f32, y as f32), ms, false);
        self.ink = strokes;
    }

    pub fn hide(&mut self) {
        self.ink.clear();
        (self.p.motion, self.p.opacity, self.p.ring) = (None, 0., None);
    }

    /// Left and top on the screen, the picture, and how clear it is.
    pub fn frame(&mut self, now: Instant) -> Option<(i32, i32, Pixmap, f32)> {
        self.p.draw_along(&mut self.ink, now);
        if self.p.away() {
            return None;
        }
        self.p.step(now);
        let (x, y, pixmap) = paint_pointer(&self.p, &pointer_look(), now, 1.)?;
        Some((x, y, pixmap, self.p.opacity.clamp(0., 1.)))
    }
}

/// An item lighting up, or an area being chosen.
struct Outline {
    rect: (i32, i32, i32, i32),
    crop: bool,
    start: Instant,
}

const CROP_MS: f32 = 280.;

impl Outline {
    fn lasts(&self) -> f32 {
        if self.crop { CROP_MS + 280. } else { 460. }
    }

    fn draw(&self, unit: f32) -> Option<(i32, i32, Pixmap, f32)> {
        let ms = self.start.elapsed().as_secs_f32() * 1000.;
        let gap = 5. * unit;
        let (l, t, r, b) = self.rect;
        let (w, h) = ((r - l) as f32, (b - t) as f32);
        let mut pixmap = Pixmap::new((w + gap * 2.).ceil() as u32, (h + gap * 2.).ceil() as u32)?;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        let stroke = Stroke { width: 2.5 * unit, ..Stroke::default() };
        let part = if self.crop { (ms / CROP_MS).min(1.) } else { 1. };
        let radius = if self.crop { 3. } else { 8. } * unit;
        let edge = if self.crop { gap } else { 1.5 * unit };
        let size = (((w + (gap - edge) * 2.) * part).max(3.), ((h + (gap - edge) * 2.) * part).max(3.));
        if self.crop && ms > CROP_MS {
            // Like a camera.
            let flash = (1. - (ms - CROP_MS) / 280.).clamp(0., 1.);
            paint.set_color(Color::from_rgba8(255, 255, 255, (190. * flash) as u8));
            pixmap.fill_rect(tiny_skia::Rect::from_xywh(gap, gap, w.max(1.), h.max(1.))?, &paint, Transform::identity(), None);
        }
        paint.set_color(crate::style::color(255));
        let path = crate::annotate::rounded_rect(edge, edge, size.0, size.1, radius)?;
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        let opacity = (ms / 70.).min((self.lasts() - ms) / 130.).clamp(0., 1.);
        Some((l - gap as i32, t - gap as i32, pixmap, opacity))
    }
}

/// The picture that was cropped, small, and the area it came from.
struct Cropped {
    picture: Pixmap,
    rect: (i32, i32, i32, i32),
    since: Instant,
}

impl Cropped {
    fn take(rect: (i32, i32, i32, i32)) -> Option<Self> {
        let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
        let small = (360. / w.max(h) as f32).min(1.);
        let (cols, rows) = (((w as f32 * small) as i32).max(1), ((h as f32 * small) as i32).max(1));
        let mut bgra = crate::screenshot::capture_without(Some("BUADive Cursor"), (rect.0, rect.1, w, h), cols, rows).ok()?;
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        let picture = Pixmap::from_vec(bgra, tiny_skia::IntSize::from_wh(cols as u32, rows as u32)?)?;
        Some(Self { picture, rect, since: Instant::now() })
    }
}

const CARRY_MS: f32 = 420.;

/// A cropped picture on its way.
struct Flight {
    cropped: Cropped,
    to: (f32, f32),
    start: Instant,
}

impl Flight {
    fn draw(&self, unit: f32) -> Option<(i32, i32, Pixmap, f32)> {
        let ms = self.start.elapsed().as_secs_f32() * 1000.;
        let part = 1. - (1. - (ms / CARRY_MS).min(1.)).powi(3);
        let (l, t, r, b) = self.cropped.rect;
        let (own_w, own_h) = (self.cropped.picture.width() as f32, self.cropped.picture.height() as f32);
        // Starts as big as the area, up to the size of the small picture, and shrinks on the way.
        let begin = ((r - l) as f32 / own_w).min(1.6);
        let scale = begin + (0.45 * unit - begin) * part;
        let (w, h) = (own_w * scale, own_h * scale);
        let from = ((l + r) as f32 / 2., (t + b) as f32 / 2.);
        let (x, y) = (from.0 + (self.to.0 - from.0) * part, from.1 + (self.to.1 - from.1) * part);
        let edge = 3. * unit;
        let mut pixmap = Pixmap::new((w + edge * 2.).ceil() as u32, (h + edge * 2.).ceil() as u32)?;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(Color::WHITE);
        let frame = crate::annotate::rounded_rect(0., 0., w + edge * 2., h + edge * 2., 6. * unit)?;
        pixmap.fill_path(&frame, &paint, FillRule::Winding, Transform::identity(), None);
        let look = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        pixmap.draw_pixmap(0, 0, self.cropped.picture.as_ref(), &look, Transform::from_row(scale, 0., 0., scale, edge, edge), None);
        let opacity = ((CARRY_MS + 160. - ms) / 160.).clamp(0., 1.);
        Some(((x - w / 2.) as i32, (y - h / 2.) as i32, pixmap, opacity))
    }
}

fn run_overlay_loop(rx: mpsc::Receiver<CursorCmd>, hub: SteeringHub) -> Result<()> {
    let panel = Panel::new("BUADiveCursorOverlayClass", "BUADive Cursor")?;
    let lines = Panel::new("BUADiveOutlineClass", "BUADive Cursor")?;
    let mut p = Pointer::new();
    let mut outline: Option<Outline> = None;
    let mut cropped: Option<Cropped> = None;
    let mut flight: Option<Flight> = None;
    let (mut visible, mut outlined) = (false, false);
    let mut next = Instant::now();
    let mut pending: Option<(f32, f32)> = None;
    let mut ink: Vec<Ink> = Vec::new();
    let (mut raised, mut drawn, mut epoch) = (next, pointer_look(), hub.cancel_epoch());
    'worker: loop {
        pump_messages();
        let now = Instant::now();
        let idle = p.away() && p.leave.is_none() || p.still(now) && !p.sample;
        let timeout = if !idle || !ink.is_empty() || pending.is_some() || outline.is_some() || flight.is_some() || outlined || visible == p.away() {
            next.saturating_duration_since(now)
        } else if visible {
            let rest = p.leave.map_or(Duration::MAX, |at| at.saturating_duration_since(now));
            rest.min(Duration::from_millis(100))
        } else {
            // A command wakes it at once. This is only for messages from the system.
            Duration::from_millis(250)
        };
        let received = rx.recv_timeout(timeout);
        if visible && !p.leaving && is_escape_pressed() {
            if p.working || p.motion.is_some() && !p.sample { hub.request_cancel(); } else { p.stop(Instant::now()); }
        }
        // Before the commands, so that a job started right after a stop keeps its pointer.
        if epoch != hub.cancel_epoch() {
            epoch = hub.cancel_epoch();
            p.stop(Instant::now());
            (pending, outline, flight) = (None, None, None);
            ink.clear();
        }
        match received {
            Err(mpsc::RecvTimeoutError::Disconnected) | Ok(CursorCmd::Shutdown) => break,
            Ok(first) => {
                for command in std::iter::once(first).chain(rx.try_iter().take(256)) {
                    // What a stopped job still sends must not bring the pointer back.
                    let kept = matches!(command, CursorCmd::Shutdown | CursorCmd::Hide | CursorCmd::Working(false) | CursorCmd::Sample(..));
                    if !kept && hub.is_cancelled() {
                        continue;
                    }
                    // A new place ends a drawing.
                    let moves = matches!(command, CursorCmd::GlideTo { .. } | CursorCmd::Follow(..) | CursorCmd::Pen(..) | CursorCmd::Carry(..) | CursorCmd::Hide);
                    if moves && !ink.is_empty() {
                        ink.clear();
                        p.change(Shape::Arrow);
                    }
                    match command {
                        CursorCmd::Shutdown => break 'worker,
                        CursorCmd::Trace(strokes) => {
                            pending = None;
                            p.change(Shape::Pen);
                            ink = strokes;
                        }
                        CursorCmd::Sample(x, y) => {
                            let free = p.motion.is_none() || p.sample || p.leaving;
                            if !p.working && free && pending.is_none() && outline.is_none() && flight.is_none() {
                                p.show_sample((x as f32, y as f32), unit_at(x, y), Instant::now());
                            }
                        }
                        CursorCmd::Hide => {
                            (p.leaving, p.leave, p.sample, p.second) = (false, None, false, None);
                            (p.motion, p.opacity, p.ring, pending, outline) = (None, 0., None, None, None);
                        }
                        CursorCmd::GlideTo { to, ms, ripple } => {
                            pending = None;
                            p.go(to, ms, false, ripple);
                        }
                        CursorCmd::Follow(x, y) => pending = Some((x as f32, y as f32)),
                        CursorCmd::Pen(x, y) => {
                            // Only near the end of a job may a note still be writing itself.
                            p.change(Shape::Pen);
                            pending = Some((x as f32, y as f32));
                        }
                        CursorCmd::PenDone => {
                            p.change(Shape::Arrow);
                            if !p.working && !p.leaving && !p.away() {
                                p.leave = Some(Instant::now() + LINGER);
                            }
                        }
                        CursorCmd::Shape(shape) => p.change(shape),
                        CursorCmd::Working(true) => p.begin(),
                        CursorCmd::Working(false) => {
                            p.working = false;
                            p.change(Shape::Arrow);
                            // After a stop it is on its way back already.
                            if !hub.is_cancelled() && !p.leaving && !p.away() {
                                p.leave = Some(Instant::now() + LINGER);
                            }
                        }
                        CursorCmd::Carry(x, y) => {
                            if let Some(cropped) = cropped.take().filter(|c| c.since.elapsed() < Duration::from_secs(120)) {
                                let to = (x as f32, y as f32);
                                p.change(Shape::Hand);
                                p.go(to, CARRY_MS, false, true);
                                (flight, outline) = (Some(Flight { cropped, to, start: Instant::now() }), None);
                            }
                        }
                        CursorCmd::Outline { rect, crop } => {
                            if rect.2 > rect.0 && rect.3 > rect.1 && rect.2 - rect.0 < 8000 && rect.3 - rect.1 < 8000 {
                                outline = Some(Outline { rect, crop, start: Instant::now() });
                                if crop {
                                    cropped = Cropped::take(rect);
                                    if p.away() { p.go((rect.0 as f32, rect.1 as f32), 1., true, false); }
                                    p.at = (rect.0 as f32, rect.1 as f32);
                                    p.trail.clear();
                                    p.go((rect.2 as f32, rect.3 as f32), CROP_MS, true, false);
                                }
                            }
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if now >= next && (visible || !p.away() || !ink.is_empty() || pending.is_some() || outline.is_some() || flight.is_some() || outlined) {
            next = now + FRAME;
            if let Some(to) = pending.take() {
                let near = !p.away() && (to.0 - p.at.0).hypot(to.1 - p.at.1) < 160.;
                let ms = if near { 40. } else { 130. };
                p.go(to, ms, near, false);
            }
            p.draw_along(&mut ink, now);
            let look = pointer_look();
            if !p.away() && (!p.still(now) || p.due(now) || !visible || look != drawn) {
                p.step(now);
                draw_pointer(&panel, &p, &look, now);
                drawn = look;
            }
            if visible == p.away() {
                visible = !visible;
                if visible {
                    raised = now;
                    panel.raise();
                }
                panel.set_visible(visible);
            }
            if visible && now.saturating_duration_since(raised) >= RAISE {
                raised = now;
                panel.raise();
            }
            *PLACE.lock() = visible.then_some((p.at.0 as i32, p.at.1 as i32));

            if outline.as_ref().is_some_and(|o| o.start.elapsed().as_secs_f32() * 1000. >= o.lasts()) {
                outline = None;
            }
            if flight.as_ref().is_some_and(|f| f.start.elapsed().as_secs_f32() * 1000. >= CARRY_MS + 160.) {
                flight = None;
            }
            let picture = match (&flight, &outline) {
                (Some(f), _) => f.draw(unit_at(f.to.0 as i32, f.to.1 as i32)),
                (None, Some(o)) => o.draw(unit_at((o.rect.0 + o.rect.2) / 2, (o.rect.1 + o.rect.3) / 2)),
                (None, None) => None,
            };
            if let Some((x, y, pixmap, opacity)) = &picture {
                lines.present(*x, *y, pixmap, *opacity);
            }
            if outlined != (outline.is_some() || flight.is_some()) {
                outlined = !outlined;
                lines.set_visible(outlined);
                if outlined { panel.raise(); }
            }
        }
    }
    *PLACE.lock() = None;
    Ok(())
}

/// A rounded top like a fingertip, from one side to the other.
fn finger(pb: &mut PathBuilder, x: f32, y: f32, w: f32) {
    pb.cubic_to(x, y - w * 0.667, x + w, y - w * 0.667, x + w, y);
}

/// Filled outline of a shape, or `None` for the ones made of lines. The exact place is at (0, 0).
fn body(shape: Shape, form: Form) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match (shape, form) {
        (Shape::Arrow, Form::Arrow) => {
            pb.move_to(0., 2.);
            pb.quad_to(0., -1., 2.5, 0.8);
            pb.line_to(22., 15.);
            pb.quad_to(24., 17., 20.5, 17.2);
            pb.line_to(13., 18.);
            pb.quad_to(11., 18., 10., 20.);
            pb.line_to(5.5, 26.);
            pb.quad_to(3., 29., 2.8, 25.);
        }
        (Shape::Pen, _) | (Shape::Arrow, Form::Dot) => return PathBuilder::from_circle(0., 0., 8.),
        (Shape::Arrow, Form::Pen) => {
            pb.move_to(0., 0.);
            pb.quad_to(4.4, 6., 5.2, 12.);
            pb.line_to(5.2, 24.);
            pb.quad_to(5.2, 28., 0., 28.);
            pb.quad_to(-5.2, 28., -5.2, 24.);
            pb.line_to(-5.2, 12.);
            pb.quad_to(-4.4, 6., 0., 0.);
            pb.close();
            return pb.finish()?.transform(Transform::from_rotate(PEN_LEAN));
        }
        (Shape::Hand, _) => {
            pb.move_to(-9., 1.);
            pb.line_to(-9., -4.);
            finger(&mut pb, -9., -4., 6.);
            pb.line_to(-3., -6.);
            finger(&mut pb, -3., -6., 6.);
            pb.line_to(3., -5.);
            finger(&mut pb, 3., -5., 6.);
            pb.line_to(9., -3.);
            finger(&mut pb, 9., -3., 5.);
            pb.line_to(14., 3.);
            pb.quad_to(14., 13., 4., 13.);
            pb.line_to(1., 13.);
            pb.quad_to(-4., 13., -9., 5.);
        }
        (Shape::Cross | Shape::Ring, _) | (Shape::Arrow, Form::Ring) => return None,
    }
    pb.close();
    pb.finish()
}

/// The pen is held like in a right hand: its tip at the place, the rest below to the right.
const PEN_LEAN: f32 = -40.;

fn draw_shape(pixmap: &mut Pixmap, shape: Shape, form: Form, place: Transform, seconds: f32) {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let pink = crate::style::color(255);
    let line = |width| Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    // A thin dark line outside a white one, so the pink shows on any background.
    let shade = Color::from_rgba8(12, 12, 14, 80);
    if let Some(path) = body(shape, form) {
        for (color, width) in [(shade, 6.2), (Color::WHITE, 4.6)] {
            paint.set_color(color);
            pixmap.stroke_path(&path, &paint, &line(width), place, None);
        }
        paint.set_color(pink);
        pixmap.fill_path(&path, &paint, FillRule::Winding, place, None);
        if shape == Shape::Arrow && form == Form::Pen {
            // The slit of the nib, and where it meets the holder.
            let mut pb = PathBuilder::new();
            pb.move_to(0., 6.);
            pb.line_to(0., 11.);
            pb.move_to(-4.4, 15.);
            pb.line_to(4.4, 15.);
            if let Some(detail) = pb.finish() {
                paint.set_color(Color::WHITE);
                let lean = place.pre_concat(Transform::from_rotate(PEN_LEAN));
                pixmap.stroke_path(&detail, &paint, &line(1.5), lean, None);
            }
        }
        return;
    }
    let mut pb = PathBuilder::new();
    let widths = if shape == Shape::Cross {
        pb.move_to(0., -14.);
        pb.line_to(0., 14.);
        pb.move_to(-14., 0.);
        pb.line_to(14., 0.);
        [7.4, 6., 2.6]
    } else {
        pb.push_circle(0., 0., 10.);
        [6.4, 5., 3.4]
    };
    let Some(path) = pb.finish() else { return };
    for (color, width) in [(shade, widths[0]), (Color::WHITE, widths[1])] {
        paint.set_color(color);
        pixmap.stroke_path(&path, &paint, &line(width), place, None);
    }
    paint.set_color(pink);
    if shape != Shape::Ring {
        pixmap.stroke_path(&path, &paint, &line(widths[2]), place, None);
        if shape == Shape::Arrow && let Some(dot) = PathBuilder::from_circle(0., 0., 1.8) {
            // The exact place, in the middle of the chosen ring.
            pixmap.fill_path(&dot, &paint, FillRule::Winding, place, None);
        }
        return;
    }
    // A third of the ring, going round.
    let mut arc = PathBuilder::new();
    let turn = seconds / 0.7 * std::f32::consts::TAU;
    for i in 0..=14 {
        let a = turn + i as f32 / 14. * 2.2;
        let (x, y) = (a.cos() * 10., a.sin() * 10.);
        if i == 0 { arc.move_to(x, y) } else { arc.line_to(x, y) }
    }
    if let Some(arc) = arc.finish() {
        pixmap.stroke_path(&arc, &paint, &line(widths[2]), place, None);
    }
}

/// Draws a click. `part` goes from 0 to 1. It never reaches further than 32 units.
fn draw_effect(pixmap: &mut Pixmap, effect: Effect, (x, y): (f32, f32), unit: f32, part: f32) {
    let grown = 1. - (1. - part) * (1. - part);
    let mut pb = PathBuilder::new();
    let width = match effect {
        Effect::None => return,
        Effect::Ripple => {
            pb.push_circle(0., 0., 6. + 24. * grown);
            2.6
        }
        Effect::Ring => {
            pb.push_circle(0., 0., 12. + 6. * grown);
            pb.push_circle(0., 0., 17. + 9. * grown);
            2.
        }
        Effect::Spark => {
            for i in 0..6 {
                let (sin, cos) = ((i as f32 + 0.5) / 6. * std::f32::consts::TAU).sin_cos();
                let (near, far) = (14. + 12. * grown, 22. + 7. * grown);
                pb.move_to(cos * near, sin * near);
                pb.line_to(cos * far, sin * far);
            }
            2.8
        }
    };
    let Some(path) = pb.finish() else { return };
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(crate::style::color((255. * (1. - part)) as u8));
    let stroke = Stroke { width, line_cap: LineCap::Round, ..Stroke::default() };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::from_scale(unit, unit).post_translate(x, y), None);
}

/// Draws the pointer with its trail and click. Returns the screen position of the picture.
fn paint_pointer(p: &Pointer, look: &PointerLook, now: Instant, unit: f32) -> Option<(i32, i32, Pixmap)> {
    let margin = 46. * unit * look.scale.max(1.);
    let points = p.trail.iter().copied().chain([p.at]).chain(p.ring.map(|r| r.1));
    let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in points {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
    }
    let (left, top) = ((l - margin).floor(), (t - margin).floor());
    let mut pixmap = Pixmap::new((r + margin - left).ceil() as u32, (b + margin - top).ceil() as u32)?;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };

    let speed = p.speed.0.hypot(p.speed.1) / unit;
    let glow = 0.4 * (speed / 1.6).clamp(0., 0.75);
    if glow > 0.02 {
        let mut pb = PathBuilder::new();
        for (i, (x, y)) in p.trail.iter().enumerate() {
            if i == 0 { pb.move_to(x - left, y - top) } else { pb.line_to(x - left, y - top) }
        }
        if let Some(path) = pb.finish() {
            paint.set_color(crate::style::color((255. * glow) as u8));
            let stroke = Stroke { width: 9. * unit, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
    if let Some((since, (x, y))) = p.ring {
        let part = (now.saturating_duration_since(since).as_secs_f32() / EFFECT.as_secs_f32()).min(1.);
        draw_effect(&mut pixmap, look.effect, (x - left, y - top), look.scale.max(0.8) * unit, part);
    }
    // A new shape pops in, a little too big at first.
    let age = (now.saturating_duration_since(p.shaped).as_secs_f32() / 0.2).min(1.);
    let pop = 1. + 2.2 * (age - 1.).powi(3) + 1.2 * (age - 1.).powi(2);
    let tilt = if matches!(p.shape, Shape::Arrow | Shape::Hand) { (p.speed.0 / unit * 7.).clamp(-16., 16.) } else { 0. };
    let size = SIZE * look.scale * p.press * pop.max(0.3) * unit;
    let place = Transform::from_scale(size, size)
        .post_concat(Transform::from_rotate(tilt))
        .post_translate(p.at.0 - left, p.at.1 - top);
    draw_shape(&mut pixmap, p.shape, look.form, place, now.saturating_duration_since(p.shaped).as_secs_f32());
    Some((left as i32, top as i32, pixmap))
}

fn draw_pointer(panel: &Panel, p: &Pointer, look: &PointerLook, now: Instant) {
    if let Some((x, y, pixmap)) = paint_pointer(p, look, now, unit_at(p.at.0 as i32, p.at.1 as i32)) {
        panel.present(x, y, &pixmap, p.opacity.clamp(0.01, 1.));
    }
}

fn is_escape_pressed() -> bool {
    !crate::input::is_synthetic_escape_active() && escape_down()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: PointerLook = PointerLook { scale: 1., form: Form::Arrow, effect: Effect::Ripple, color: 0 };

    #[test]
    fn a_move_is_quick_and_ends_exactly_on_the_target() {
        let start = Instant::now();
        let m = Motion { start, from: (10., 20.), to: (-600., 90.), ms: travel(614.), line: false, ripple: true };
        assert!(m.ms > 100. && m.ms < 230.);
        assert_eq!(m.sample(start).0, m.from);
        assert_eq!(m.sample(start + Duration::from_millis(260)), (m.to, true));
        let (half, done) = m.sample(start + Duration::from_secs_f32(m.ms / 2000.));
        assert!(!done && half.0 < -200., "most of the way is done early: {half:?}");
        assert!(travel(2000.) < travel(100.) * 2.5);
    }

    #[test]
    fn it_stays_while_working_and_leaves_afterwards() {
        let mut p = Pointer::new();
        p.working = true;
        p.go((400., 300.), 50., false, true);
        let start = Instant::now();
        for i in 0..200 { p.step(start + FRAME * i); }
        assert_eq!((p.at, p.opacity), ((400., 300.), 1.));
        p.shaped = start - Duration::from_secs(1);
        assert!(p.still(start) && !p.away());
        p.working = false;
        p.leave = Some(start);
        for i in 200..400 { p.step(start + FRAME * i); }
        assert!(p.away());
    }

    #[test]
    fn it_rests_dimmed_after_a_job_and_goes_on_with_the_next() {
        let start = Instant::now();
        let mut p = Pointer::new();
        (p.at, p.opacity, p.leave) = ((400., 300.), 1., Some(start + LINGER));
        p.step(start + Duration::from_millis(100));
        assert_eq!(p.opacity, 1.);
        for i in 0..200 { p.step(start + FRAME * i); }
        assert_eq!((p.at, p.opacity), ((400., 300.), DIMMED));
        p.begin();
        for i in 200..400 { p.step(start + FRAME * i); }
        assert_eq!((p.at, p.opacity), ((400., 300.), 1.));
        p.stop(start + FRAME * 400);
        p.step(start + FRAME * 400);
        assert!(p.leaving && !p.away() && p.opacity == 1., "goes back smoothly");
        for i in 401..500 { p.step(start + FRAME * i); }
        assert!(p.away() && !p.working);
    }

    #[test]
    fn a_new_target_goes_on_from_where_the_pointer_is() {
        let mut pointer = PointerMotion::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        pointer.target(start, 50, 80, 180, true);
        assert!(pointer.frame(at(0)).is_some());
        for ms in (14..300).step_by(14) { pointer.frame(at(ms)); }
        assert_eq!(pointer.p.at, (50., 80.));
        pointer.target(at(300), 320, 200, 180, false);
        for ms in (300..380).step_by(14) { pointer.frame(at(ms)); }
        let before = pointer.p.at;
        assert!(before.0 > 50. && before.0 < 320.);
        pointer.target(at(380), -730, 400, 180, false);
        pointer.frame(at(380));
        assert!((pointer.p.at.0 - before.0).abs() < 1.);
        pointer.hide();
        assert!(pointer.frame(at(400)).is_none());
    }

    #[test]
    fn the_pen_lifts_between_marks_without_drawing_a_line_there() {
        use crate::annotate::{annotation_frame, AnnotationItem};
        let line = |x| AnnotationItem::Line { points: vec![(x, 50), (x + 100, 50)], color: None, width: None };
        let items = [line(0), line(500)];
        let start = Instant::now();
        let strokes = Ink::sequence(&items, start, 150);
        let mut pointer = PointerMotion::default();
        pointer.trace(strokes.clone());
        let between = strokes[1].start + strokes[1].approach / 2;
        let mut now = start;
        while now < between { pointer.frame(now); now += FRAME; }
        pointer.frame(between);
        assert!(pointer.p.at.0 > 100. && pointer.p.at.0 < 500., "{:?}", pointer.p.at);
        let (x, _, picture) = annotation_frame(&items, &strokes, between).unwrap();
        assert!(x + (picture.width() as i32) < 500);
        while now < strokes[1].end() + FRAME { pointer.frame(now); now += FRAME; }
        pointer.frame(now);
        assert_eq!((pointer.p.at, pointer.p.shape), ((600., 50.), Shape::Arrow));
    }

    #[test]
    fn a_sample_clicks_twice_and_leaves() {
        let mut p = Pointer::new();
        let start = Instant::now();
        p.show_sample((600., 400.), 1., start);
        assert_eq!(p.at, (480., 450.));
        let mut clicks = Vec::new();
        for i in 0..130 {
            p.step(start + FRAME * i);
            if let Some((_, at)) = p.ring && clicks.last() != Some(&at) { clicks.push(at); }
        }
        assert_eq!(clicks, [(600., 400.), (680., 430.)]);
        assert!(p.away());
    }

    /// Whether anything is drawn, and whether it reaches the edge.
    fn drawn(pixmap: &Pixmap) -> (bool, bool) {
        let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
        let mut found = (false, false);
        for (i, _) in pixmap.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 0) {
            let (x, y) = (i % w, i / w);
            found = (true, found.1 || x == 0 || y == 0 || x + 1 == w || y + 1 == h);
        }
        found
    }

    #[test]
    fn every_choice_is_drawn_inside_its_picture() {
        for form in [Form::Arrow, Form::Dot, Form::Ring, Form::Pen] {
            for effect in [Effect::Ripple, Effect::Ring, Effect::Spark, Effect::None] {
                for (scale, ms) in [(0.6, 80), (0.6, 320), (1.9, 80), (1.9, 320)] {
                    let mut p = Pointer::new();
                    (p.at, p.opacity, p.ring) = ((300., 200.), 1., Some((p.shaped, (300., 200.))));
                    let look = PointerLook { scale, form, effect, color: 0 };
                    let (x, y, pixmap) = paint_pointer(&p, &look, p.shaped + Duration::from_millis(ms), 1.5).unwrap();
                    assert_eq!(drawn(&pixmap), (true, false), "{look:?}");
                    let tip = pixmap.pixel((300 - x) as u32, (200 - y) as u32).unwrap();
                    assert!(tip.alpha() > 200, "{look:?} is drawn at the exact place");
                }
            }
        }
    }

    #[test]
    fn every_effect_but_none_draws_something() {
        for effect in [Effect::Ripple, Effect::Ring, Effect::Spark, Effect::None] {
            for part in [0., 0.5, 0.9] {
                let mut pixmap = Pixmap::new(70, 70).unwrap();
                draw_effect(&mut pixmap, effect, (35., 35.), 1., part);
                assert_eq!(drawn(&pixmap), (effect != Effect::None, false), "{effect:?} at {part}");
            }
        }
    }

    #[test]
    fn every_shape_is_drawn_in_pink_with_a_white_edge() {
        let shapes = [Shape::Arrow, Shape::Pen, Shape::Hand, Shape::Cross, Shape::Ring];
        let mut sheet = Pixmap::new(5 * 110, 110).unwrap();
        sheet.fill(Color::from_rgba8(18, 96, 109, 255));
        for (i, shape) in shapes.into_iter().enumerate() {
            let mut p = Pointer::new();
            (p.at, p.shape, p.opacity) = ((55., 55.), shape, 1.);
            if i == 0 {
                p.trail = (0..7).map(|n| (13. + n as f32 * 7., 34. + n as f32 * 3.5)).collect();
                p.speed = (1.5, 0.6);
            }
            let now = p.shaped + Duration::from_millis(400);
            let (x, y, pixmap) = paint_pointer(&p, &LOOK, now, 1.).unwrap();
            let seen = |f: fn(&tiny_skia::PremultipliedColorU8) -> bool| pixmap.pixels().iter().filter(|p| f(p)).count();
            assert!(seen(|p| p.alpha() == 255 && p.red() > 215 && p.green() < 70) > 20, "{shape:?} pink");
            assert!(seen(|p| p.alpha() == 255 && p.green() > 240) > 10, "{shape:?} white");
            sheet.draw_pixmap(x + i as i32 * 110, y, pixmap.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
        }
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            sheet.save_png(std::path::Path::new(&dir).join("pointers.png")).unwrap();
        }
    }
}
