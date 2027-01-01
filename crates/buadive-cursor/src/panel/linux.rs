// not Bend: upstream Rust transport for the GTK panel.
use anyhow::Result;
use parking_lot::Mutex;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};
use tiny_skia::Pixmap;

static ESC: AtomicBool = AtomicBool::new(false);
pub fn escape_down() -> bool {
    ESC.load(Ordering::Acquire)
}
pub(crate) fn pump_messages() {}
pub(crate) fn monitor_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    let (l, t, w, h) = crate::screenshot::display_at(x, y)?;
    Some((l, t, l + w, t + h))
}
pub struct Panel(Mutex<Child>);
impl Panel {
    pub fn new(_class: &str, title: &str) -> Result<Self> {
        Self::spawn(title, false, |_| {})
    }
    /// There are no clickable panels here yet: clicks reach the app below.
    pub fn clickable(class: &str, title: &str) -> Result<Self> {
        Self::new(class, title)
    }
    pub fn id(&self) -> isize {
        0
    }
    pub fn set_through(&self, _through: bool) {}
    pub fn spawn(
        title: &str,
        interactive: bool,
        on_event: impl Fn(&str) + Send + 'static,
    ) -> Result<Self> {
        let mut child = buadive_core::linux::python(include_str!("panel.py"))
            .arg(title)
            .arg(if interactive { "notch" } else { "overlay" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                match line.as_str() {
                    "escape" => ESC.store(true, Ordering::Release),
                    "release" => ESC.store(false, Ordering::Release),
                    s => on_event(s),
                }
            }
        });
        Ok(Self(Mutex::new(child)))
    }
    pub fn present(&self, x: i32, y: i32, p: &Pixmap, opacity: f32) {
        self.present_scaled(x, y, p, 1., opacity);
    }
    pub fn present_scaled(&self, x: i32, y: i32, p: &Pixmap, scale: f32, opacity: f32) {
        let scale = (scale.round() as u32).max(1);
        if let Some(pipe) = self.0.lock().stdin.as_mut() {
            let _ = writeln!(pipe, "{x} {y} {} {} {opacity} {scale}", p.width(), p.height())
                .and_then(|_| pipe.write_all(p.data()));
        }
    }
    pub fn set_visible(&self, visible: bool) {
        if !visible {
            if let Some(pipe) = self.0.lock().stdin.as_mut() {
                let _ = writeln!(pipe, "hide");
            }
        }
    }
    pub fn raise(&self) {} // All surfaces use the overlay layer or keep-above.
}
impl Drop for Panel {
    fn drop(&mut self) {
        let c = self.0.get_mut();
        let _ = c.kill();
        let _ = c.wait();
    }
}
/// The panel on this desktop.
pub(crate) fn work_area_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    monitor_at(x, y)
}
pub(crate) fn front_title() -> String {
    buadive_uia::foreground_window().map(|w| w.title).unwrap_or_default()
}
/// Not known here.
pub(crate) fn toast_top(_work: (i32, i32, i32, i32)) -> Option<i32> {
    None
}
/// The toolkit scales panels itself.
pub(crate) fn unit_at(_x: i32, _y: i32) -> f32 {
    1.
}
pub(crate) fn density_at(_x: i32, _y: i32) -> f32 {
    1.
}
/// `(left, top, right, bottom)` of the display with the pointer.
pub fn active_monitor() -> (i32, i32, i32, i32) {
    let (x, y) = crate::input::cursor_pos().unwrap_or((0, 0));
    monitor_at(x, y).unwrap_or((0, 0, 1280, 720))
}
pub(crate) fn animations_on() -> bool {
    true
}
/// The user's own clicks are not followed here yet.
pub(crate) fn left_pressed() -> bool {
    false
}
pub(crate) fn left_down() -> bool {
    false
}
pub(crate) fn take_click() -> Option<((i32, i32), (i32, i32))> {
    None
}
/// Not known here, so marks follow only what they show.
pub(crate) fn window_at(_x: i32, _y: i32) -> Option<(isize, isize)> {
    None
}
pub(crate) fn window_place(_window: isize) -> Option<(i32, i32, i32, i32)> {
    None
}
