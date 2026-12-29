//! Where the lines of an answer come from. Pointing at a line marks its place, if that can be seen now.
use crate::notes::{clear_notes, show_guide, Guiding, Note, Spot, Touch};
use crate::placement::Bounds;
use parking_lot::Mutex;
use tokio::sync::mpsc::UnboundedReceiver;

struct Sources {
    /// One for each line, in order.
    places: Vec<Option<Spot>>,
    /// The line under the mouse.
    pointed: Option<usize>,
    /// The mark stays as long as this does.
    mark: Option<UnboundedReceiver<Touch>>,
}

static SOURCES: Mutex<Option<Sources>> = Mutex::new(None);

/// The places the next answer comes from, one for each item of its list. Empty when it has none.
pub fn set_sources(places: Vec<Option<Bounds>>) {
    *SOURCES.lock() = None;
    if places.iter().any(Option::is_some) {
        // Looking at the places takes a moment, and the answer must not wait for it.
        std::thread::spawn(move || {
            let places = places.into_iter().map(|p| p.and_then(Spot::at)).collect();
            *SOURCES.lock() = Some(Sources { places, pointed: None, mark: None });
        });
    }
}

pub(crate) fn any() -> bool {
    SOURCES.lock().is_some()
}

/// Called by whoever shows the answer, with the area of each item of its list on the screen, a few times
/// a second.
pub(crate) fn hover(lines: &[Bounds]) {
    let mut guard = SOURCES.lock();
    let Some(sources) = guard.as_mut() else { return };
    let line = crate::input::cursor_pos().and_then(|at| line_at(lines, at)).filter(|i| *i < sources.places.len());
    if std::mem::replace(&mut sources.pointed, line) == line {
        return;
    }
    match line.and_then(|i| sources.places[i].as_ref()).and_then(Spot::now) {
        Some(target) => sources.mark = show_guide(vec![Note { target, text: String::new(), over: false }], Guiding::default()).ok(),
        None => {
            sources.mark = None;
            clear_notes();
        }
    }
}

/// The answer is gone, and its marks go with it.
pub(crate) fn forget() {
    if SOURCES.lock().take().is_some_and(|s| s.pointed.is_some()) {
        clear_notes();
    }
}

fn line_at(lines: &[Bounds], (x, y): (i32, i32)) -> Option<usize> {
    lines.iter().position(|(l, t, r, b)| x >= *l && x < *r && y >= *t && y < *b)
}

#[test]
fn the_line_under_the_mouse_is_found() {
    let lines = [(10, 10, 200, 34), (10, 39, 200, 90)];
    assert_eq!(line_at(&lines, (50, 20)), Some(0));
    assert_eq!(line_at(&lines, (50, 80)), Some(1));
    assert_eq!((line_at(&lines, (50, 36)), line_at(&lines, (300, 20)), line_at(&[], (0, 0))), (None, None, None));
}

#[test]
fn an_answer_without_sources_costs_nothing() {
    set_sources(vec![None, None]);
    assert!(!any());
}
