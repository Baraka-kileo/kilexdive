//! New names in the accent colour beside the old ones, before and while they are changed. Rows are too
//! many and too low for notes, so these are small and all on one surface.
use crate::annotate::rounded_rect;
use crate::panel::{pump_messages, unit_at, Panel};
use crate::typography::{draw_text_at, fit, inter, measure_text};
use parking_lot::Mutex;
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{FillRule, Paint, Pixmap, Transform};

#[derive(Debug, Clone, PartialEq)]
pub struct NewName {
    /// Left, top, right and bottom of the old one on the screen.
    pub at: (i32, i32, i32, i32),
    pub old: String,
    pub new: String,
}

enum Command {
    Show(Vec<NewName>),
    Done(usize),
    Hide,
}

/// Between one name and the next.
const APART: f32 = 0.07;
const COMES: f32 = 0.16;
const TEXT: f32 = 12.5;

fn tell(command: Command) {
    static SENDER: OnceLock<Mutex<Option<mpsc::Sender<Command>>>> = OnceLock::new();
    let mut sender = SENDER.get_or_init(|| Mutex::new(None)).lock();
    if sender.is_none() {
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new().name("buadive-new-names".into()).spawn(move || run(&rx)).is_ok() {
            *sender = Some(tx);
        }
    }
    if let Some(tx) = sender.as_ref() {
        let _ = tx.send(command);
    }
}

/// Shows them one after another. Returns how long that takes.
pub fn show_new_names(names: Vec<NewName>) -> Duration {
    let time = Duration::from_secs_f32(names.len() as f32 * APART + COMES);
    tell(Command::Show(names));
    time
}

/// The real name has changed now, so this one goes.
pub fn new_name_done(index: usize) {
    tell(Command::Done(index));
}

pub fn hide_new_names() {
    tell(Command::Hide);
}

struct Tag {
    text: String,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    /// Seconds after the start.
    from: f32,
    until: Option<f32>,
}

/// Right of the old name in a list, and over it under a large icon.
fn tag(name: &NewName, index: usize, unit: f32) -> Tag {
    let font = inter(true);
    let (l, t, r, b) = (name.at.0 as f32, name.at.1 as f32, name.at.2 as f32, name.at.3 as f32);
    let text = fit(&name.new, TEXT, font, 280.);
    let width = (measure_text(&text, TEXT, font) + 14.) * unit;
    let height = (b - t - 2. * unit).min(22. * unit).max(16. * unit);
    let row = r - l > (b - t) * 2.5;
    let (left, top) = if row {
        let old = measure_text(&name.old, TEXT, font) * unit;
        ((l + 42. * unit + old).min(r - width).max(l), (t + b - height) / 2.)
    } else {
        ((l + r - width) / 2., b - height - 2. * unit)
    };
    Tag { text, left, top, width, height, from: index as f32 * APART, until: None }
}

fn bounds(tags: &[Tag]) -> Option<(i32, i32, u32, u32)> {
    let least = |f: fn(&Tag) -> f32| tags.iter().map(f).fold(f32::MAX, f32::min);
    let most = |f: fn(&Tag) -> f32| tags.iter().map(f).fold(f32::MIN, f32::max);
    let (l, t) = (least(|t| t.left).floor() - 2., least(|t| t.top).floor() - 2.);
    let (r, b) = (most(|t| t.left + t.width).ceil() + 2., most(|t| t.top + t.height).ceil() + 2.);
    (!tags.is_empty()).then(|| (l as i32, t as i32, (r - l).min(6000.) as u32, (b - t).min(4000.) as u32))
}

/// Returns the picture and whether something still moves.
fn draw(tags: &[Tag], (ox, oy, w, h): (i32, i32, u32, u32), now: f32, unit: f32) -> Option<(Pixmap, bool)> {
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    let mut moving = false;
    for tag in tags {
        let come = ((now - tag.from) / COMES).clamp(0., 1.);
        let go = tag.until.map_or(1., |end| 1. - ((now - end) / COMES).clamp(0., 1.));
        moving |= come < 1. || tag.until.is_some() && go > 0.;
        let show = (1. - (1. - come).powi(3)) * go;
        if show <= 0. {
            continue;
        }
        let (x, y) = (tag.left - ox as f32 - (1. - come) * 6. * unit, tag.top - oy as f32);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(crate::style::color((255. * show) as u8));
        let path = rounded_rect(x.max(0.), y, tag.width, tag.height, 6. * unit)?;
        out.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        if let Some(font) = inter(true) {
            let baseline = (y + tag.height / 2. + TEXT * unit * 0.36).round() as i32;
            draw_text_at(&mut out, font, &tag.text, TEXT * unit, x.max(0.) + 7. * unit, baseline, (255, 255, 255), show);
        }
    }
    Some((out, moving))
}

fn run(rx: &mpsc::Receiver<Command>) {
    let Ok(panel) = Panel::new("BUADiveNewNamesClass", "BUADive Screen Annotations") else { return };
    let mut tags: Vec<Tag> = Vec::new();
    let (mut start, mut unit, mut moving, mut visible) = (Instant::now(), 1., false, false);
    loop {
        pump_messages();
        // Asleep while there is nothing to show.
        let wait = if moving { 12 } else { 250 };
        let mut command = match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(command) => Some(command),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        while let Some(now) = command.take() {
            match now {
                Command::Show(names) => {
                    start = Instant::now();
                    unit = names.first().map_or(1., |n| unit_at(n.at.0, n.at.1));
                    tags = names.iter().enumerate().map(|(i, n)| tag(n, i, unit)).collect();
                }
                Command::Done(i) => {
                    if let Some(tag) = tags.get_mut(i) {
                        tag.until.get_or_insert(start.elapsed().as_secs_f32());
                    }
                }
                Command::Hide => tags.clear(),
            }
            moving = true;
            command = rx.try_recv().ok();
        }
        if !moving {
            continue;
        }
        let drawn = bounds(&tags).and_then(|area| Some((area, draw(&tags, area, start.elapsed().as_secs_f32(), unit)?)));
        match drawn {
            Some((area, (picture, still_moving))) => {
                moving = still_moving;
                panel.present(area.0, area.1, &picture, 1.);
                if !visible {
                    panel.set_visible(true);
                    panel.raise();
                    visible = true;
                }
            }
            None => {
                moving = false;
                if visible {
                    panel.set_visible(false);
                    visible = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_stand_beside_the_old_ones() {
        let old = ["IMG_0412.jpg", "IMG_0413.jpg", "IMG_0414.jpg", "IMG_0415.jpg"];
        let rows: Vec<Tag> = old.iter().enumerate().map(|(i, old)| {
            let top = 40 + i as i32 * 60;
            tag(&NewName { at: (20, top, 1000, top + 56), old: old.to_string(), new: format!("Trip {}.jpg", i + 2) }, i, 2.)
        }).collect();
        assert!(rows.iter().all(|t| t.left > 20. + 84. + 100. && t.left + t.width <= 1000.));
        assert!(rows.windows(2).all(|w| w[0].top + w[0].height < w[1].top), "they never touch");
        let icon = tag(&NewName { at: (0, 0, 220, 260), old: "a".into(), new: "Trip 2.jpg".into() }, 0, 2.);
        assert!(icon.top + icon.height <= 260. && icon.top > 180., "over the name under the icon");
        let area = bounds(&rows).unwrap();
        let (_, moving) = draw(&rows, area, 0.1, 2.).unwrap();
        assert!(moving);
        let (picture, moving) = draw(&rows, area, 2., 2.).unwrap();
        assert!(!moving);
        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            // On a list like the one in File Explorer.
            let mut page = Pixmap::new(1040, 300).unwrap();
            page.fill(tiny_skia::Color::WHITE);
            for (i, old) in old.iter().enumerate() {
                draw_text_at(&mut page, inter(false).unwrap(), old, 25., 104., 40 + i as i32 * 60 + 37, (30, 30, 30), 1.);
            }
            page.draw_pixmap(area.0, area.1, picture.as_ref(), &Default::default(), Transform::identity(), None);
            page.save_png(std::path::Path::new(&dir).join("new-names.png")).unwrap();
        }
    }
}
