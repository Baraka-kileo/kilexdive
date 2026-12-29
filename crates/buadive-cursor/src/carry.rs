//! Something the user picked up hangs at their own mouse until they click where it should go.
use crate::panel::{escape_down, pump_messages, unit_at, Panel};
use crate::typography::{draw_text_at, inter, measure_text};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, Paint, Pixmap, PixmapPaint, Stroke, Transform};

type Area = (i32, i32, i32, i32);

#[derive(Debug, Clone, PartialEq)]
pub enum Load {
    Text(String),
    Files(Vec<PathBuf>),
    /// Left, top, right and bottom of a part of the screen, taken when it is picked up.
    Picture(Area),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Carried {
    /// The user clicked here with a full press. It goes there with `true` on the channel, or stays at the
    /// mouse with `false`.
    Clicked(i32, i32),
    LetGo,
}

/// The number of what is carried now. Another number, or 0, makes the one before let go.
static CARRYING: AtomicU64 = AtomicU64::new(0);
static TAKEN: Mutex<Option<Taken>> = Mutex::new(None);
/// Nobody carries something for longer.
const LONGEST: Duration = Duration::from_secs(180);

struct Taken {
    load: Load,
    /// Width, height and pixels at full size, for a picture.
    picture: Option<(usize, usize, Vec<u8>)>,
}

pub fn is_carrying() -> bool {
    CARRYING.load(Ordering::SeqCst) != 0
}

/// True if there was something to let go.
pub fn let_go() -> bool {
    CARRYING.swap(0, Ordering::SeqCst) != 0
}

/// Picks something up and tells through `told` what the user does with it. `keep` answers each click.
pub fn carry(load: Load, told: mpsc::Sender<Carried>, keep: mpsc::Receiver<bool>) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let picture = match &load {
        Load::Picture(area) => Some(grab(*area)?),
        _ => None,
    };
    let look = Look::of(&load, picture.as_ref());
    let own = NEXT.fetch_add(1, Ordering::SeqCst);
    {
        let mut taken = TAKEN.lock();
        *taken = Some(Taken { load, picture });
        CARRYING.store(own, Ordering::SeqCst);
    }
    std::thread::Builder::new().name("buadive-carry".into()).spawn(move || {
        let hands = Hands(own);
        if let Err(e) = follow(own, &look, &told, &keep) {
            tracing::warn!("Carrying ended: {e:#}");
        }
        drop(hands);
        let _ = told.send(Carried::LetGo);
    })?;
    Ok(())
}

/// Empties the hands when carrying ends, also after an error.
struct Hands(u64);

impl Drop for Hands {
    fn drop(&mut self) {
        let mut taken = TAKEN.lock();
        // Unless something newer was picked up.
        if [0, self.0].contains(&CARRYING.load(Ordering::SeqCst)) {
            *taken = None;
            CARRYING.store(0, Ordering::SeqCst);
        }
    }
}

/// Puts what was picked up on the clipboard.
pub fn carried_to_clipboard() -> Result<()> {
    let taken = TAKEN.lock().take().ok_or_else(|| anyhow!("Nothing was picked up"))?;
    match taken.load {
        Load::Text(text) => crate::clipboard_write_text(&text),
        Load::Files(files) => {
            let files: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
            crate::clipboard_write_files(&files).map(|_| ())
        }
        Load::Picture(_) => {
            let (w, h, rgba) = taken.picture.ok_or_else(|| anyhow!("The picture is gone"))?;
            crate::clipboard_write_image_rgba(w, h, rgba)
        }
    }
}

fn grab((l, t, r, b): Area) -> Result<(usize, usize, Vec<u8>)> {
    let (w, h) = ((r - l).clamp(8, 4000), (b - t).clamp(8, 4000));
    let mut rgba = crate::screenshot::capture_without(Some("BUADive Cursor"), (l, t, w, h), w, h)?;
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    Ok((w as usize, h as usize, rgba))
}

/// Turns the button's state into whole clicks. A press that began before does not count.
#[derive(Default)]
struct Clicks {
    ready: bool,
    down: bool,
}

impl Clicks {
    /// True once the button came up again after a press.
    fn see(&mut self, down: bool) -> bool {
        if !self.ready {
            self.ready = !down;
            return false;
        }
        let ended = self.down && !down;
        self.down = down;
        ended
    }
}

fn follow(own: u64, look: &Look, told: &mpsc::Sender<Carried>, keep: &mpsc::Receiver<bool>) -> Result<()> {
    let panel = Panel::new("BUADiveCarryClass", "BUADive Cursor")?;
    let start = Instant::now();
    let mut clicks = Clicks::default();
    let (mut unit, mut picture, mut at, mut shown) = (0., None, None, false);
    // It fades where it is. The panel itself goes with this function, whatever happens.
    let leave = |picture: &Option<Pixmap>, at: Option<(i32, i32)>, unit: f32| {
        if let (Some(picture), Some((x, y))) = (picture, at) {
            for step in (0..6).rev() {
                panel.present(x + (16. * unit) as i32, y + (14. * unit) as i32, picture, step as f32 / 6.);
                std::thread::sleep(Duration::from_millis(14));
            }
        }
        panel.set_visible(false);
    };
    while CARRYING.load(Ordering::SeqCst) == own && start.elapsed() < LONGEST {
        pump_messages();
        // Without anybody who listens it can never be dropped.
        let alone = matches!(keep.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        if alone || escape_down() && !crate::is_synthetic_escape_active() {
            break;
        }
        if let Some((x, y)) = crate::cursor_pos() {
            if unit_at(x, y) != unit {
                unit = unit_at(x, y);
                picture = look.draw(unit);
                at = None;
            }
            let grown = (start.elapsed().as_secs_f32() / 0.16).min(1.);
            if (at != Some((x, y)) || grown < 1. || !shown) && let Some(picture) = &picture {
                at = Some((x, y));
                panel.present(x + (16. * unit) as i32, y + (14. * unit) as i32, picture, 1. - (1. - grown).powi(3));
                if !shown {
                    panel.set_visible(true);
                    panel.raise();
                    shown = true;
                }
            }
            let ours = crate::input::is_synthetic_pointer_active();
            if clicks.see(button_down() && !ours) && !over_own_window(x, y) {
                // The app needs a moment to put its caret there.
                std::thread::sleep(Duration::from_millis(70));
                while keep.try_recv().is_ok() {}
                told.send(Carried::Clicked(x, y))?;
                if keep.recv_timeout(Duration::from_secs(3)).unwrap_or(false) {
                    leave(&picture, at, unit);
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    leave(&picture, at, unit);
    Ok(())
}

#[cfg(windows)]
fn button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}

#[cfg(not(windows))]
fn button_down() -> bool {
    crate::panel::left_pressed()
}

/// A click on the notch, such as Stop, is not a place for it.
#[cfg(windows)]
fn over_own_window(x: i32, y: i32) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WindowFromPoint};
    let mut owner = 0u32;
    unsafe { GetWindowThreadProcessId(WindowFromPoint(POINT { x, y }), Some(&mut owner)) };
    owner == std::process::id()
}

#[cfg(not(windows))]
fn over_own_window(_: i32, _: i32) -> bool {
    false
}

/// What hangs at the mouse: a small white card with the words or the picture.
struct Look {
    lines: Vec<String>,
    picture: Option<Pixmap>,
}

const WIDEST: f32 = 190.;
const TEXT: f32 = 13.;

impl Look {
    fn of(load: &Load, picture: Option<&(usize, usize, Vec<u8>)>) -> Self {
        let words = match load {
            Load::Text(text) => text.clone(),
            Load::Files(files) if files.len() > 1 => format!("{} files", files.len()),
            Load::Files(files) => files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            Load::Picture(_) => String::new(),
        };
        let picture = picture.and_then(|(w, h, rgba)| {
            Pixmap::from_vec(rgba.clone(), tiny_skia::IntSize::from_wh(*w as u32, *h as u32)?)
        });
        Self { lines: wrapped(&words, 2), picture }
    }

    fn draw(&self, unit: f32) -> Option<Pixmap> {
        let font = inter(true);
        let (inner_w, inner_h) = match &self.picture {
            Some(p) => {
                let small = (170. / p.width() as f32).min(110. / p.height() as f32).min(1.);
                (p.width() as f32 * small, p.height() as f32 * small)
            }
            None => (self.lines.iter().map(|l| measure_text(l, TEXT, font)).fold(20., f32::max), self.lines.len().max(1) as f32 * 17.),
        };
        let (pad_x, pad_y) = if self.picture.is_some() { (5., 5.) } else { (12., 8.) };
        let (w, h) = (inner_w + pad_x * 2., inner_h + pad_y * 2.);
        // Room for the shadow.
        const AIR: f32 = 10.;
        let scale = Transform::from_scale(unit, unit);
        let mut out = Pixmap::new(((w + AIR * 2.) * unit).ceil() as u32, ((h + AIR * 2.) * unit).ceil() as u32)?;
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        for (spread, down, alpha) in [(6., 4., 10), (3.5, 3., 16), (1.5, 1.5, 24)] {
            let path = crate::annotate::rounded_rect(AIR - spread, AIR - spread + down, w + spread * 2., h + spread * 2., 10. + spread)?;
            paint.set_color(Color::from_rgba8(0, 0, 0, alpha));
            out.fill_path(&path, &paint, FillRule::Winding, scale, None);
        }
        let card = crate::annotate::rounded_rect(AIR, AIR, w, h, 10.)?;
        paint.set_color(Color::WHITE);
        out.fill_path(&card, &paint, FillRule::Winding, scale, None);
        if let Some(p) = &self.picture {
            let small = inner_w / p.width() as f32 * unit;
            let look = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            out.draw_pixmap(0, 0, p.as_ref(), &look, Transform::from_row(small, 0., 0., small, (AIR + pad_x) * unit, (AIR + pad_y) * unit), None);
        } else if let Some(font) = font {
            for (i, line) in self.lines.iter().enumerate() {
                let baseline = (AIR + pad_y + 13. + i as f32 * 17.) * unit;
                draw_text_at(&mut out, font, line, TEXT * unit, (AIR + pad_x) * unit, baseline.round() as i32, (16, 24, 26), 1.);
            }
        }
        paint.set_color(crate::style::color(255));
        out.stroke_path(&card, &paint, &Stroke { width: 2., ..Stroke::default() }, scale, None);
        Some(out)
    }
}

/// The first lines of a text, with "…" if there is more.
fn wrapped(text: &str, most: usize) -> Vec<String> {
    let font = inter(true);
    let room = WIDEST - 24.;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if line.is_empty() || measure_text(&longer, TEXT, font) <= room {
            line = longer;
        } else if lines.len() + 1 == most {
            line += " …";
            break;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_string()));
        }
    }
    lines.push(line);
    lines.into_iter().map(|l| crate::typography::fit(&l, TEXT, font, room)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_new_click_drops_it() {
        let mut clicks = Clicks::default();
        assert!(!clicks.see(true), "still down from before");
        assert!(!clicks.see(false));
        assert!(!clicks.see(true));
        assert!(!clicks.see(true));
        assert!(clicks.see(false));
        assert!(!clicks.see(false));
    }

    #[test]
    fn nothing_stays_at_the_mouse() {
        let pick = || {
            let ((tell, told), (answer, keep)) = (mpsc::channel(), mpsc::channel());
            carry(Load::Text("a".into()), tell, keep).unwrap();
            (told, answer)
        };
        let ends = |told: &mpsc::Receiver<Carried>| told.recv_timeout(Duration::from_secs(5)) == Ok(Carried::LetGo);
        let (first, _keep) = pick();
        let (second, _keep_too) = pick();
        assert!(ends(&first), "a new one takes the place of the old one");
        assert!(is_carrying() && let_go() && ends(&second));
        assert!(!is_carrying() && TAKEN.lock().is_none() && !let_go());
        let (third, answer) = pick();
        drop(answer);
        assert!(ends(&third) && !is_carrying(), "whoever listened is gone");
    }

    #[test]
    fn the_card_at_the_mouse_stays_small() {
        let long = "Apples from the farm shop, five dollars for a bag with four big ones, picked this morning";
        let lines = wrapped(long, 2);
        assert!(lines.len() == 2 && lines[1].ends_with('…'));
        assert_eq!(wrapped("Report", 2), ["Report"]);
        let mut chart = vec![255u8; 400 * 240 * 4];
        for (i, p) in chart.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 400, i / 400);
            if x % 80 > 20 && y > 220 - (x / 80 + 1) * 38 && y < 224 {
                p.copy_from_slice(&[60, 120, 210, 255]);
            }
        }
        let shapes = [
            ("text", Look::of(&Load::Text(long.into()), None)),
            ("file", Look::of(&Load::Files(vec![PathBuf::from("Budget 2026.xlsx")]), None)),
            ("picture", Look::of(&Load::Picture((0, 0, 400, 240)), Some(&(400, 240, chart)))),
        ];
        for (name, look) in shapes {
            let picture = look.draw(2.).unwrap();
            assert!(picture.width() <= 2 * 212 && picture.height() <= 2 * 142, "{name}");
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                picture.save_png(std::path::Path::new(&dir).join(format!("carry-{name}.png"))).unwrap();
            }
        }
    }
}
