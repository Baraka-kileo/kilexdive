//! What on the screen an answer is about, so that it can stand beside it.
use buadive_uia::UiSnapshot;
use parking_lot::Mutex;
use std::time::Instant;

type Bounds = (i32, i32, i32, i32);

/// What the last notes, marks and drawings point at.
static MARKED: Mutex<Option<(Instant, Vec<Bounds>)>> = Mutex::new(None);

pub(crate) fn mark(things: impl IntoIterator<Item = Bounds>) {
    *MARKED.lock() = Some((Instant::now(), things.into_iter().collect()));
}

/// The one thing that this job marked, or that the answer names. `None` if there are several.
pub(crate) fn find(answer: &str, snap: Option<&UiSnapshot>, since: Instant) -> Option<Bounds> {
    let marked = MARKED.lock().clone().filter(|(at, _)| *at >= since).map(|(_, things)| things);
    if let Some(things) = marked.filter(|t| !t.is_empty()) {
        return <[Bounds; 1]>::try_from(things).ok().map(|[only]| only);
    }
    let snap = snap.filter(|s| buadive_cursor::foreground_window_rect().is_some_and(|w| w.0 == s.window.hwnd))?;
    named(answer, snap)
}

/// The control whose exact name stands in bold or in quotation marks.
fn named(answer: &str, snap: &UiSnapshot) -> Option<Bounds> {
    let mut found: Option<Bounds> = None;
    for name in marked_words(answer) {
        let mut same = snap.nodes.iter().filter(|n| n.is_interactive() && !n.rect.is_empty() && n.name.trim().eq_ignore_ascii_case(name));
        let Some(node) = same.next() else { continue };
        let r = node.rect;
        let area = (r.left, r.top, r.right, r.bottom);
        let window = snap.window.rect;
        let shown = window.is_empty() || window.contains_point(r.center().0, r.center().1) && r.area() * 4 < window.area();
        if same.next().is_some() || !shown || found.is_some_and(|f| f != area) {
            return None;
        }
        found = Some(area);
    }
    found
}

fn marked_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    for (open, close) in [("**", "**"), ("“", "”"), ("\"", "\"")] {
        let mut rest = text;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len()..];
            let Some(end) = after.find(close) else { break };
            let word = after[..end].trim();
            if (2..=60).contains(&word.len()) {
                words.push(word);
            }
            rest = &after[end + close.len()..];
        }
    }
    words
}

#[test]
fn an_answer_that_names_one_button_stands_beside_it() {
    use buadive_uia::{Rect, UiNode};
    let button = |name: &str, left: i32| UiNode {
        role: "btn".into(), name: name.into(), rect: Rect { left, top: 10, right: left + 50, bottom: 40 }, ..Default::default()
    };
    let snap = UiSnapshot { nodes: vec![button("Export", 10), button("Share", 100), button("More", 200), button("More", 300)], ..Default::default() };
    assert_eq!(named("**Export** saves the page as a file.", &snap), Some((10, 10, 60, 40)));
    assert_eq!(named("Press “export”, then wait. \"Export\" is slow.", &snap), Some((10, 10, 60, 40)));
    for text in ["Export saves it.", "**Export** or **Share**", "Press **More**", "The price is **42**", "**Export", ""] {
        assert_eq!(named(text, &snap), None, "{text}");
    }
}
