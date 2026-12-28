//! Test mode. The app keeps its own drawings out of every screenshot, so nobody can show what went
//! wrong with them. When BUADIVE_TEST_DIR names a folder, pictures of the screen with those drawings
//! are saved there, on this computer only. It is off otherwise.
use crate::panel::active_monitor;
use crate::screenshot::capture_without;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// Older pictures are deleted.
const KEEP: usize = 250;
const EVERY: Duration = Duration::from_millis(350);

struct Layer {
    x: i32,
    y: i32,
    pixmap: Pixmap,
    opacity: f32,
    shown: bool,
}

static LAYERS: Mutex<BTreeMap<isize, Layer>> = Mutex::new(BTreeMap::new());
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let dir = std::env::var_os("BUADIVE_TEST_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)?;
            std::fs::create_dir_all(&dir).ok()?;
            let to = dir.clone();
            std::thread::Builder::new().name("buadive-test-pictures".into()).spawn(move || run(to)).ok()?;
            Some(dir)
        })
        .as_ref()
}

/// Remembers what a window of this app shows now.
pub fn record_layer(id: isize, x: i32, y: i32, pixmap: &Pixmap) {
    keep(id, x, y, pixmap, 1., true);
}

pub(crate) fn keep(id: isize, x: i32, y: i32, pixmap: &Pixmap, opacity: f32, shown: bool) {
    if folder().is_none() {
        return;
    }
    let mut layers = LAYERS.lock();
    let shown = shown || layers.get(&id).is_some_and(|l| l.shown);
    layers.insert(id, Layer { x, y, pixmap: pixmap.clone(), opacity, shown });
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn show(id: isize, shown: bool) {
    if folder().is_none() {
        return;
    }
    if let Some(layer) = LAYERS.lock().get_mut(&id) {
        layer.shown = shown;
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn record_layer_gone(id: isize) {
    if folder().is_some() && LAYERS.lock().remove(&id).is_some() {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
}

fn run(dir: PathBuf) {
    let mut seen = 0;
    let mut saved = std::collections::VecDeque::new();
    loop {
        std::thread::sleep(EVERY);
        let now = CHANGES.load(Ordering::Relaxed);
        if now == seen {
            continue;
        }
        seen = now;
        let Some(picture) = picture() else { continue };
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis());
        let path = dir.join(format!("{ms}.png"));
        if picture.save_png(&path).is_ok() {
            saved.push_back(path);
        }
        // Only pictures made by this run.
        while saved.len() > KEEP {
            if let Some(old) = saved.pop_front() {
                let _ = std::fs::remove_file(old);
            }
        }
    }
}

fn picture() -> Option<Pixmap> {
    let (left, top, right, bottom) = active_monitor();
    let (w, h) = (right - left, bottom - top);
    let scale = (1600. / w.max(1) as f32).min(1.);
    let (out_w, out_h) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
    let mut bgra = capture_without(None, (left, top, w, h), out_w, out_h).ok()?;
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    let size = tiny_skia::IntSize::from_wh(out_w as u32, out_h as u32)?;
    let mut picture = Pixmap::from_vec(bgra, size)?;
    for layer in LAYERS.lock().values().filter(|l| l.shown) {
        let place = Transform::from_translate((layer.x - left) as f32, (layer.y - top) as f32).post_scale(scale, scale);
        let paint = PixmapPaint { opacity: layer.opacity.clamp(0., 1.), quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
        picture.draw_pixmap(0, 0, layer.pixmap.as_ref(), &paint, place, None);
    }
    Some(picture)
}
