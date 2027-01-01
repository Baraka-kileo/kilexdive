mod ink;
pub use ink::Ink;
use anyhow::{anyhow, Result};
use crate::panel::{monitor_at, pump_messages, Panel};
use fontdue::Font;
use crate::typography::{draw_text_at, inter, measure_text};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AnnotationItem {
    #[serde(alias = "rect", alias = "highlight")]
    Box {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        fill_alpha: Option<u8>,
    },
    #[serde(alias = "oval", alias = "ellipse")]
    Circle {
        cx: i32,
        cy: i32,
        rx: i32,
        #[serde(default)]
        ry: Option<i32>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    Arrow {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    #[serde(alias = "polyline", alias = "stroke", alias = "freehand")]
    Line {
        points: Vec<(i32, i32)>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        width: Option<f32>,
    },
    #[serde(alias = "text", alias = "callout")]
    Label {
        x: i32,
        y: i32,
        text: String,
        #[serde(default)]
        color: Option<String>,
    },
}

const PINK: (u8, u8, u8) = (229, 53, 143);
const DARK: (u8, u8, u8) = (16, 24, 26);
const TEXT: f32 = 15.;
const PILL_H: i32 = 34;
/// How long the pen takes to draw something new.
const DRAW: Duration = Duration::from_millis(420);

enum AnnotateCmd {
    Show {
        items: Vec<AnnotationItem>,
        duration_ms: u64,
        append: bool,
        /// The way of the pointer that draws them.
        ink: Vec<Ink>,
    },
    Remove(Vec<AnnotationItem>),
    Clear,
}

static OVERLAY: OnceLock<mpsc::Sender<AnnotateCmd>> = OnceLock::new();

fn overlay_tx() -> Result<&'static mpsc::Sender<AnnotateCmd>> {
    if let Some(tx) = OVERLAY.get() {
        return Ok(tx);
    }
    let (tx, rx) = mpsc::channel::<AnnotateCmd>();
    std::thread::Builder::new()
        .name("buadive-screen-annotate".into())
        .spawn(move || {
            if let Err(e) = run_annotate_loop(rx) {
                tracing::warn!("Screen annotation overlay loop ended: {e:#}");
            }
        })?;
    let _ = OVERLAY.set(tx);
    OVERLAY
        .get()
        .ok_or_else(|| anyhow!("failed to initialize screen annotation overlay"))
}

/// Draws one or more click-through highlights, boxes, circles, arrows, freehand lines, and
/// callout labels directly over the user's Windows desktop without stealing focus or blocking input.
///
/// `duration_ms == 0` persists until `clear_screen_annotations()` is called; default is 9000 ms.
pub fn show_screen_annotations(
    items: Vec<AnnotationItem>,
    duration_ms: u64,
    append: bool,
) -> Result<usize> {
    show_with_pointer(items, duration_ms, append, None, 0)
}

/// The same, drawn by the pointer: it goes along each mark as the line appears. Numbers on controls and large
/// groups appear at once.
pub fn show_with_pointer(
    items: Vec<AnnotationItem>, duration_ms: u64, append: bool,
    cursor: Option<&crate::CursorAnimator>, glide_ms: u64,
) -> Result<usize> {
    if items.is_empty() {
        return Err(anyhow!("annotate_screen requires at least one annotation item"));
    }
    drawing();
    let count = items.len();
    let tx = overlay_tx()?;
    let ink = cursor.map_or_else(Vec::new, |cursor| {
        let strokes = Ink::sequence(&items, Instant::now(), glide_ms);
        if !strokes.is_empty() {
            cursor.trace(strokes.clone());
        }
        strokes
    });
    tx.send(AnnotateCmd::Show { items, duration_ms, append, ink })
        .map_err(|_| anyhow!("screen annotation overlay channel closed"))?;
    Ok(count)
}

/// Takes only these marks away. What others drew stays.
pub fn remove_screen_annotations(items: Vec<AnnotationItem>) {
    if let Some(tx) = OVERLAY.get() {
        let _ = tx.send(AnnotateCmd::Remove(items));
    }
}

/// The marks on the screen belong to a job before this one.
static OLD: AtomicBool = AtomicBool::new(false);
/// How often something was marked or drawn.
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// Another request began. It may be a word that was heard wrong, so what is on the screen stays until the
/// app really does something for it.
pub fn marks_are_old() {
    OLD.store(true, Ordering::SeqCst);
}

/// The app does something for the new request, so the marks of the one before go.
pub fn leave_old_marks() {
    if OLD.load(Ordering::SeqCst) { clear_marks(); }
}

/// Something new comes on the screen.
pub(crate) fn drawing() {
    leave_old_marks();
    DRAWN.fetch_add(1, Ordering::SeqCst);
}

pub fn times_drawn() -> u64 {
    DRAWN.load(Ordering::SeqCst)
}

/// Takes away what was only there to be read once: notes and highlights, but no drawing that the user
/// asked for.
pub fn clear_marks() {
    OLD.store(false, Ordering::SeqCst);
    crate::notes::clear_notes();
    if let Some(tx) = OVERLAY.get() {
        let _ = tx.send(AnnotateCmd::Clear);
    }
}

/// Immediately hides and clears all active on-screen annotations and notes.
pub fn clear_screen_annotations() -> Result<()> {
    crate::notes::clear_notes();
    crate::sketch::erase_sketch(None);
    if let Some(tx) = OVERLAY.get() {
        let _ = tx.send(AnnotateCmd::Clear);
    }
    Ok(())
}

/// The marks while the last ones are drawn stroke by stroke. Finished ones stay whole.
pub fn annotation_frame(items: &[AnnotationItem], strokes: &[Ink], now: Instant) -> Option<(i32, i32, Pixmap)> {
    let font = inter(true);
    let Some(i) = strokes.iter().position(|s| now < s.end()) else {
        return render_annotations(items, font, 1., items.len());
    };
    let index = items.len().checked_sub(strokes.len())? + i;
    let mut visible = items[..index].to_vec();
    if strokes[i].progress(now) > 0. {
        visible.push(strokes[i].partial(&items[index], now));
    }
    render_annotations(&visible, font, 1., visible.len())
}

/// Marks that cover more than this are not uploaded again for every frame of a stroke.
const LARGE: i64 = 1_200_000;

fn run_annotate_loop(rx: mpsc::Receiver<AnnotateCmd>) -> Result<()> {
    let font = inter(true);
    let panel = Panel::new("BUADiveScreenAnnotateClass", "BUADive Screen Annotations")?;
    let mut active_items: Vec<AnnotationItem> = Vec::new();
    let mut expires_at: Option<Instant> = None;
    let mut visible = false;
    // When the newest items appeared, and how many older ones are already drawn.
    let mut drawing: Option<(Instant, usize)> = None;
    // The strokes of the pointer that draws the newest items.
    let mut strokes: Vec<Ink> = Vec::new();

    loop {
        pump_messages();
        let wait = if drawing.is_some() || !strokes.is_empty() {
            Duration::from_millis(8)
        } else if visible {
            Duration::from_millis(45)
        } else {
            Duration::from_millis(120)
        };

        let mut dirty = false;
        match rx.recv_timeout(wait) {
            Ok(AnnotateCmd::Show {
                items,
                duration_ms,
                append,
                ink,
            }) => {
                if !append {
                    active_items.clear();
                }
                let before = active_items.len();
                active_items.extend(items);
                let small = compute_bounds(&active_items).is_some_and(|(_, _, w, h)| i64::from(w) * i64::from(h) <= LARGE);
                strokes = if small { ink } else { Vec::new() };
                drawing = strokes.is_empty().then(|| (Instant::now(), before));
                let drawn_at = strokes.last().map_or_else(Instant::now, Ink::end);
                expires_at = if duration_ms == 0 {
                    None
                } else {
                    Some(drawn_at + Duration::from_millis(duration_ms.clamp(500, 120_000)))
                };
                dirty = true;
            }
            Ok(AnnotateCmd::Remove(items)) => {
                let shown = render_annotations(&active_items, font, 1., 0);
                let before = active_items.len();
                active_items.retain(|own| !items.contains(own));
                if active_items.len() < before {
                    drawing = None;
                    strokes.clear();
                    dirty = true;
                }
                if active_items.is_empty() && visible {
                    if let Some((ox, oy, pixmap)) = shown {
                        for step in (0..7).rev() {
                            panel.present(ox, oy, &pixmap, step as f32 / 7.);
                            std::thread::sleep(Duration::from_millis(14));
                        }
                    }
                    expires_at = None;
                    panel.set_visible(false);
                    visible = false;
                }
            }
            Ok(AnnotateCmd::Clear) => {
                active_items.clear();
                drawing = None;
                strokes.clear();
                expires_at = None;
                if visible {
                    panel.set_visible(false);
                    visible = false;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if visible {
            // What stays until Esc goes at Esc.
            let escaped = expires_at.is_none() && !crate::input::is_synthetic_escape_active() && crate::panel::escape_down();
            // The user went on working.
            let pressed = crate::panel::left_pressed();
            let clicked = pressed && drawing.is_none() && strokes.is_empty();
            if escaped || clicked || expires_at.is_some_and(|exp| Instant::now() >= exp) {
                active_items.clear();
                drawing = None;
                strokes.clear();
                expires_at = None;
                panel.set_visible(false);
                visible = false;
                dirty = false;
            }
        }

        if !strokes.is_empty() {
            let now = Instant::now();
            let frame = annotation_frame(&active_items, &strokes, now);
            if let Some((ox, oy, pixmap)) = &frame {
                panel.present(*ox, *oy, pixmap, 1.0);
                if !visible { panel.raise(); }
            }
            if visible != frame.is_some() {
                visible = !visible;
                panel.set_visible(visible);
            }
            if strokes.last().is_some_and(|s| now >= s.end()) { strokes.clear(); }
            continue;
        }

        let (drawn, before) = drawing.map_or((1., 0), |(since, before)| {
            ((since.elapsed().as_secs_f32() / DRAW.as_secs_f32()).min(1.), before)
        });
        if (dirty || drawing.is_some()) && !active_items.is_empty() {
            if drawn >= 1. {
                drawing = None;
            }
            if let Some((ox, oy, pixmap)) = render_annotations(&active_items, font, drawn, before) {
                panel.present(ox, oy, &pixmap, 1.0);
                if dirty {
                    panel.raise();
                }
                if !visible {
                    panel.set_visible(true);
                    visible = true;
                }
            }
        }
    }
    Ok(())
}

// Lay out callouts once in screen coordinates, before allocating the transparent surface.
struct Callout {
    x: i32, y: i32, width: i32, text: String, color: (u8, u8, u8), badge: bool,
}

impl Callout {
    fn height(&self) -> i32 {
        if self.badge { BADGE_H } else { PILL_H }
    }
}

/// Size and height of the numbers on controls.
const BADGE: f32 = 12.;
const BADGE_H: i32 = 20;

fn callout(item: &AnnotationItem, font: Option<&Font>) -> Option<Callout> {
    let (x, top, bottom, label, color, standalone) = match item {
        AnnotationItem::Box { x, y, height, label, color, .. } =>
            (*x, *y, y + height, label.as_ref()?, color, false),
        AnnotationItem::Circle { cx, cy, rx, ry, label, color } => {
            let r = ry.unwrap_or(*rx).abs();
            (cx - rx.abs(), cy - r, cy + r, label.as_ref()?, color, false)
        }
        AnnotationItem::Arrow { from_x, from_y, label, color, .. } =>
            (*from_x, *from_y, *from_y, label.as_ref()?, color, false),
        AnnotationItem::Label { x, y, text, color } => (*x, *y, *y, text, color, true),
        AnnotationItem::Line { .. } => return None,
    };
    let text = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() { return None; }
    // A control's number is a small badge on its corner, so that it covers nothing.
    if is_number(&text) {
        let number = &text[1..];
        let width = (measure_text(number, BADGE, font).ceil() as i32 + 10).max(BADGE_H);
        return Some(Callout { x: x - 6, y: top - 8, width, text: number.into(), color: parse_color(color.as_deref()), badge: true });
    }
    let text = crate::typography::fit(&text, TEXT, font, 340.);
    let width = measure_text(&text, TEXT, font).ceil() as i32 + 26;
    let mut pos = Callout { x, y: if standalone { top } else { top - PILL_H - 8 }, width, text,
        color: parse_color(color.as_deref()), badge: false };
    // Words at an arrow stand behind its start, so that the arrow never runs through them.
    if let AnnotationItem::Arrow { from_x, from_y, to_x, to_y, .. } = item {
        let (dx, dy) = (to_x - from_x, to_y - from_y);
        (pos.x, pos.y) = if dx.abs() >= dy.abs() {
            (if dx >= 0 { from_x - width - 8 } else { from_x + 8 }, from_y - PILL_H / 2)
        } else {
            (from_x - width / 2, if dy >= 0 { from_y - PILL_H - 8 } else { from_y + 8 })
        };
    }
    let screen = monitor_at(x, top);
    // Beside a small control the row above it stays free.
    if let AnnotationItem::Circle { cx, cy, rx, .. } = item && rx.abs() <= SMALL {
        let fits = |x: i32| screen.is_none_or(|(l, _, r, _)| x >= l + 6 && x + width <= r - 6);
        if let Some(side) = [cx - rx.abs() - width - 10, cx + rx.abs() + 10].into_iter().find(|x| fits(*x)) {
            (pos.x, pos.y) = (side, cy - PILL_H / 2);
        }
    }
    if let Some((left, screen_top, right, screen_bottom)) = screen {
        pos.x = pos.x.clamp(left + 6, (right - width - 6).max(left + 6));
        if !standalone && pos.y < screen_top + 6 { pos.y = bottom + 8; }
        pos.y = pos.y.clamp(screen_top + 6, (screen_bottom - PILL_H - 6).max(screen_top + 6));
    }
    Some(pos)
}

/// Circles up to this size are around a control.
const SMALL: i32 = 40;

/// The words of each item, moved up or down where they would lie on others. Words with a place of their own
/// and numbers stay exactly there.
fn callouts(items: &[AnnotationItem], font: Option<&Font>) -> Vec<(usize, Callout)> {
    let mut placed: Vec<(usize, Callout)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Some(mut label) = callout(item, font) else { continue };
        if !label.badge && !matches!(item, AnnotationItem::Label { .. }) {
            let screen = monitor_at(label.x, label.y);
            let row = PILL_H + 4;
            let free = [0, -row, row, -2 * row, 2 * row].into_iter().map(|off| label.y + off).find(|y| {
                screen.is_none_or(|(_, top, _, bottom)| *y >= top + 4 && y + PILL_H + 4 <= bottom)
                    && !placed.iter().any(|(_, p)| *y < p.y + p.height() + 4 && p.y < y + PILL_H + 4
                        && label.x < p.x + p.width + 4 && p.x < label.x + label.width + 4)
            });
            label.y = free.unwrap_or(label.y);
        }
        placed.push((i, label));
    }
    placed
}

pub fn compute_bounds(items: &[AnnotationItem]) -> Option<(i32, i32, i32, i32)> {
    let labels = callouts(items, inter(true)).iter()
        .map(|(_, l)| (l.x, l.y, l.width, l.height())).collect::<Vec<_>>();
    bounds(items, &labels)
}

fn bounds(items: &[AnnotationItem], labels: &[(i32, i32, i32, i32)]) -> Option<(i32, i32, i32, i32)> {
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut include = |x: i32, y: i32| {
        l = l.min(x);
        t = t.min(y);
        r = r.max(x);
        b = b.max(y);
    };
    for item in items {
        match item {
            AnnotationItem::Box { x, y, width, height, .. } => {
                include(*x, *y);
                include(x + (*width).max(6), y + (*height).max(6));
            }
            AnnotationItem::Circle { cx, cy, rx, ry, .. } => {
                let ry = ry.unwrap_or(*rx).abs().max(6);
                include(cx - rx.abs(), cy - ry);
                include(cx + rx.abs(), cy + ry);
            }
            AnnotationItem::Arrow { from_x, from_y, to_x, to_y, .. } => {
                include(*from_x, *from_y);
                include(*to_x, *to_y);
            }
            AnnotationItem::Line { points, .. } => {
                for &(x, y) in points { include(x, y); }
            }
            AnnotationItem::Label { .. } => {}
        }
    }
    for &(x, y, width, height) in labels {
        include(x, y);
        include(x + width, y + height);
    }
    if l == i32::MAX { return None; }
    Some((l - 20, t - 20, (r - l + 40).clamp(16, 3840), (b - t + 40).clamp(16, 2160)))
}

/// Draws a line up to `drawn`, from 0 to 1 of its length, like a pen that is still moving.
fn trace(pixmap: &mut Pixmap, path: &tiny_skia::Path, length: f32, rgb: (u8, u8, u8), width: f32, drawn: f32) {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(Color::from_rgba8(rgb.0, rgb.1, rgb.2, 255));
    let dash = if drawn < 1. { StrokeDash::new(vec![(length * drawn).max(0.1), length * 2.], 0.) } else { None };
    let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, dash, ..Stroke::default() };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Items from `before` on are drawn up to `drawn`. The ones before are finished.
fn render_annotations(
    items: &[AnnotationItem], font: Option<&Font>, drawn: f32, before: usize,
) -> Option<(i32, i32, Pixmap)> {
    let labels = callouts(items, font);
    let boxes = labels.iter().map(|(_, l)| (l.x, l.y, l.width, l.height())).collect::<Vec<_>>();
    let (ox, oy, w, h) = bounds(items, &boxes)?;
    let mut pixmap = Pixmap::new(w as u32, h as u32)?;
    let eased = 1. - (1. - drawn).powi(3);
    let at = |x: i32, y: i32| ((x - ox) as f32, (y - oy) as f32);

    for (i, item) in items.iter().enumerate() {
        let pen = if i < before { 1. } else { eased };
        match item {
            // Only a badge.
            AnnotationItem::Box { label: Some(label), .. } if is_number(label) => {}
            AnnotationItem::Box { x, y, width, height, color, fill_alpha, .. } => {
                let rgb = parse_color(color.as_deref());
                let (x, y) = at(*x, *y);
                let (w, h) = ((*width).max(6) as f32, (*height).max(6) as f32);
                if let Some(path) = rounded_rect(x, y, w, h, 9.) {
                    let mut fill = Paint { anti_alias: true, ..Paint::default() };
                    fill.set_color(Color::from_rgba8(rgb.0, rgb.1, rgb.2, (f32::from(fill_alpha.unwrap_or(16)) * pen) as u8));
                    pixmap.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
                    trace(&mut pixmap, &path, (w + h) * 2., rgb, 3., pen);
                }
            }
            AnnotationItem::Circle { cx, cy, rx, ry, color, .. } => {
                let (cx, cy) = at(*cx, *cy);
                let (rx, ry) = (rx.abs().max(6) as f32, ry.unwrap_or(*rx).abs().max(6) as f32);
                if let Some(path) = ellipse_path(cx, cy, rx, ry) {
                    trace(&mut pixmap, &path, std::f32::consts::PI * (rx + ry) * 1.12, parse_color(color.as_deref()), 3., pen);
                }
            }
            AnnotationItem::Arrow { from_x, from_y, to_x, to_y, color, .. } => {
                let rgb = parse_color(color.as_deref());
                let ((x0, y0), (x1, y1)) = (at(*from_x, *from_y), at(*to_x, *to_y));
                let (dx, dy) = (x1 - x0, y1 - y0);
                let length = dx.hypot(dy).max(1.);
                let (mx, my) = bend((x0, y0), (x1, y1));
                let mut path = PathBuilder::new();
                path.move_to(x0, y0);
                path.quad_to(mx, my, x1, y1);
                if let Some(path) = path.finish() {
                    trace(&mut pixmap, &path, length * 1.08, rgb, 3., (pen * 1.25).min(1.));
                }
                let head = ((pen - 0.75) * 4.).clamp(0., 1.) * 13f32.min(length * 0.45);
                if head > 1. {
                    let angle = (y1 - my).atan2(x1 - mx);
                    let mut path = PathBuilder::new();
                    path.move_to(x1 - head * (angle - 0.55).cos(), y1 - head * (angle - 0.55).sin());
                    path.line_to(x1, y1);
                    path.line_to(x1 - head * (angle + 0.55).cos(), y1 - head * (angle + 0.55).sin());
                    if let Some(path) = path.finish() {
                        trace(&mut pixmap, &path, 1., rgb, 3., 1.);
                    }
                }
            }
            AnnotationItem::Line { points, color, width } => {
                if points.len() < 2 {
                    continue;
                }
                let mut path = PathBuilder::new();
                let mut length = 0.;
                let mut last = at(points[0].0, points[0].1);
                path.move_to(last.0, last.1);
                for &(x, y) in &points[1..] {
                    let next = at(x, y);
                    path.line_to(next.0, next.1);
                    length += (next.0 - last.0).hypot(next.1 - last.1);
                    last = next;
                }
                if let Some(path) = path.finish() {
                    trace(&mut pixmap, &path, length.max(1.), parse_color(color.as_deref()), width.unwrap_or(4.).clamp(1.5, 24.), pen);
                }
            }
            AnnotationItem::Label { .. } => {}
        }
    }
    for (i, label) in &labels {
        // The words come once the line has nearly arrived.
        let show = if *i < before { 1. } else { ((drawn - 0.45) / 0.55).clamp(0., 1.) };
        if show <= 0. {
            continue;
        }
        let (x, y) = at(label.x, label.y);
        let (w, h) = (label.width as f32, label.height() as f32);
        let fade = |alpha: f32| (alpha * show) as u8;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        let radius = if label.badge { h * 0.5 } else { 9. };
        for (spread, down, alpha) in [(4., 2., 12.), (2., 1., 21.), (1., 1., 32.)] {
            let path = rounded_rect(x - spread, y + down - spread, w + spread * 2., h + spread * 2., radius + spread)?;
            paint.set_color(Color::from_rgba8(0, 0, 0, fade(alpha)));
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let path = rounded_rect(x, y, w, h, radius)?;
        let (r, g, b) = if label.badge { label.color } else { DARK };
        paint.set_color(Color::from_rgba8(r, g, b, fade(255.)));
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        if let Some(font) = font {
            let size = if label.badge { BADGE } else { TEXT };
            let left = x + (w - measure_text(&label.text, size, Some(font))) * 0.5;
            draw_text_at(&mut pixmap, font, &label.text, size, left, (y + h * 0.5 + size * 0.36).round() as i32, (255, 255, 255), show);
        }
    }
    Some((ox, oy, pixmap))
}

/// What pulls an arrow to the side: it bends a little, like one drawn by hand.
fn bend(from: (f32, f32), to: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy).max(1.);
    let far = (length * 0.12).min(18.) / length;
    ((from.0 + to.0) * 0.5 - dy * far, (from.1 + to.1) * 0.5 + dx * far)
}

fn is_number(label: &str) -> bool {
    label.trim().strip_prefix('#').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

pub fn preview(path: &str) -> Result<()> {
    let item = AnnotationItem::Box {
        x: 150, y: 180, width: 268, height: 36, label: Some("Quarterly report.pdf".into()),
        color: None, fill_alpha: None,
    };
    let (_, _, pm) = render_annotations(&[item], inter(true), 1., 0).ok_or_else(|| anyhow!("No annotation"))?;
    pm.save_png(path)?;
    Ok(())
}

pub fn parse_color(name: Option<&str>) -> (u8, u8, u8) {
    let Some(raw) = name.map(str::trim).filter(|s| !s.is_empty()) else {
        return crate::style::accent().main;
    };
    if let Some(hex) = raw.strip_prefix('#') {
        if hex.len() == 6 && hex.is_ascii() {
            if let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            ) {
                return (r, g, b);
            }
        }
    }
    match raw.to_ascii_lowercase().as_str() {
        "green" | "lime" | "emerald" => (34, 197, 94),
        "yellow" | "amber" | "gold" => (250, 204, 21),
        "orange" => (251, 146, 60),
        "red" | "crimson" => (239, 68, 68),
        "blue" | "cyan" | "sky" => (56, 189, 248),
        "purple" | "violet" => (168, 85, 247),
        "white" => (248, 250, 252),
        "black" => (17, 17, 17),
        "brown" => (120, 72, 40),
        "gray" | "grey" => (148, 163, 184),
        _ => PINK,
    }
}

pub(crate) fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<tiny_skia::Path> {
    let segs = 40;
    let mut pb = PathBuilder::new();
    for i in 0..=segs {
        let theta = 2.0 * std::f32::consts::PI * (i as f32) / (segs as f32);
        let px = cx + rx * theta.cos();
        let py = cy + ry * theta.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_tight_overlay_bounds_and_renders_all_primitives() {
        let items = vec![
            AnnotationItem::Box {
                x: 400,
                y: 300,
                width: 240,
                height: 36,
                color: Some("green".into()),
                label: Some("setup.exe is right here".into()),
                fill_alpha: None,
            },
            AnnotationItem::Arrow {
                from_x: 320,
                from_y: 250,
                to_x: 400,
                to_y: 315,
                color: Some("#FF6B6B".into()),
                label: None,
            },
            AnnotationItem::Circle {
                cx: 520,
                cy: 318,
                rx: 40,
                ry: Some(22),
                color: Some("yellow".into()),
                label: None,
            },
        ];
        let (ox, oy, w, h) = compute_bounds(&items).unwrap();
        assert!(ox < 320 && oy < 250 && w > 240 && h > 80);
        let ink = |drawn, before| {
            let (_, _, picture) = render_annotations(&items, inter(true), drawn, before).unwrap();
            picture.pixels().iter().filter(|p| p.alpha() > 200).count()
        };
        // The pen moves, and what was there before stays whole.
        assert!(ink(0.1, 0) < ink(0.6, 0) && ink(0.6, 0) < ink(1., 0));
        assert_eq!(ink(0., 3), ink(1., 0));
        assert_eq!(parse_color(Some("#FF6B6B")), (255, 107, 107));
        assert_eq!(parse_color(Some("green")), (34, 197, 94));
        assert_eq!((parse_color(None), parse_color(Some("pink"))), (PINK, PINK));
    }

    #[test]
    fn words_stand_beside_small_circles_and_never_on_each_other() {
        let circle = |cy: i32| AnnotationItem::Circle { cx: 450, cy, rx: 30, ry: None, label: Some("Save".into()), color: None };
        let one = callout(&circle(360), None).unwrap();
        assert!(one.y + PILL_H / 2 == 360 && one.x + one.width < 420);
        let both = callouts(&[circle(360), circle(370)], None);
        assert!((both[0].1.y - both[1].1.y).abs() >= PILL_H);
    }

    #[test]
    fn numbers_are_never_traced_and_the_pen_ends_where_the_arrow_ends() {
        let now = Instant::now();
        let badge = AnnotationItem::Box { x: 10, y: 10, width: 60, height: 20, color: None, label: Some("#3".into()), fill_alpha: None };
        assert!(Ink::sequence(&[badge], now, 100).is_empty());
        let arrow = AnnotationItem::Arrow { from_x: 20, from_y: 30, to_x: 220, to_y: 90, color: None, label: None };
        let ink = Ink::new(&arrow, now, 100).unwrap();
        assert_eq!((ink.sample(0.).1, ink.sample(1.).1), ((20, 30), (220, 90)));
    }

    #[test]
    fn everything_drawn_on_the_screen_has_our_look() {
        let label = |text: &str| Some(text.to_string());
        let mut items = vec![
            AnnotationItem::Box { x: 60, y: 90, width: 220, height: 40, color: None, label: label("The report is here"), fill_alpha: None },
            AnnotationItem::Circle { cx: 420, cy: 110, rx: 70, ry: Some(34), color: None, label: label("Cheapest one") },
            AnnotationItem::Arrow { from_x: 180, from_y: 260, to_x: 290, to_y: 210, color: None, label: label("Start here") },
            AnnotationItem::Line { points: vec![(320, 270), (380, 220), (440, 250), (520, 190)], color: None, width: None },
        ];
        items.extend((1..=3).map(|n| AnnotationItem::Box {
            x: 60 + n * 90, y: 320, width: 70, height: 30, color: None, label: label(&format!("#{n}")), fill_alpha: None,
        }));
        let (_, _, picture) = render_annotations(&items, inter(true), 1., 0).unwrap();
        let blue = picture.pixels().iter().filter(|p| p.alpha() == 255 && p.blue() > 150 && p.red() < 100).count();
        assert_eq!(blue, 0);
        let start = callout(&items[2], inter(true)).unwrap();
        assert!(start.x + start.width <= 180, "the words are behind the arrow");
        let badge = callout(&items[4], inter(true)).unwrap();
        assert!(badge.badge && badge.text == "1" && badge.width < 30);
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            picture.save_png(std::path::Path::new(&dir).join("marks.png")).unwrap();
        }
    }
}
