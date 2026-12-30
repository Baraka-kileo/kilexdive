//! What on the screen an answer is about, so that it can stand beside it.
use buadive_uia::UiSnapshot;
use parking_lot::Mutex;
use serde_json::json;
use std::time::{Duration, Instant};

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

/// "Click it for me" belongs to what was shown for this long.
const STILL_MEANT: Duration = Duration::from_secs(180);

/// What the app pointed at last, by name. It outlives its mark, so that "do that for me" still means it.
#[derive(Debug, Clone)]
struct Shown {
    at: Instant,
    hwnd: isize,
    window: String,
    /// The names of the things, each with what was written beside it.
    things: Vec<(String, String)>,
    /// The number of the lesson step the user is at, if it was a lesson. `things` are the steps left.
    step: Option<usize>,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

pub(crate) fn shown(things: Vec<(String, String)>, step: Option<usize>, snap: Option<&UiSnapshot>) {
    let (hwnd, window) = snap.map_or((0, String::new()), |s| (s.window.hwnd, s.window.title.chars().take(60).collect()));
    *SHOWN.lock() = (!things.is_empty()).then(|| Shown { at: Instant::now(), hwnd, window, things, step });
}

/// It was done, or something else is going on.
pub(crate) fn forget_shown() {
    *SHOWN.lock() = None;
}

fn still_meant() -> Option<Shown> {
    SHOWN.lock().clone().filter(|s| s.at.elapsed() < STILL_MEANT)
}

/// Tells the AI what "it" and "that" are. Empty if nothing was shown lately.
pub(crate) fn facts() -> String {
    still_meant().map_or(String::new(), |s| s.facts())
}

impl Shown {
    fn facts(&self) -> String {
        let things: Vec<String> = self.things.iter().take(8).map(|(name, say)| match (name.is_empty(), say.is_empty()) {
            (true, _) => format!("\"{say}\""),
            (_, true) => format!("\"{name}\""),
            _ => format!("\"{name}\" ({say})"),
        }).collect();
        let place = if self.window.is_empty() { String::new() } else { format!(" in \"{}\"", self.window) };
        match self.step {
            Some(step) => format!("[YOUR LESSON STOPPED AT STEP {step}]{place}. Steps left: {}. \"It\" is the first of them. \"Do it for me\" now means: do the steps that are left yourself.\n", things.join(", ")),
            None => format!("[YOU JUST SHOWED THEM]{place}: {}. \"It\", \"that\" and \"do it for me\" mean this.\n", things.join(", ")),
        }
    }

    /// The one thing to press, if it is still there and pressing it sends or changes nothing for good.
    fn press(&self, snap: &UiSnapshot) -> Option<crate::local::LocalLaunch> {
        let [(name, _)] = self.things.as_slice() else { return None };
        if self.step.is_some() || name.is_empty() || snap.window.hwnd != self.hwnd { return None; }
        let mut same = snap.nodes.iter().filter(|n| !n.rect.is_empty() && n.name.trim() == name);
        let node = same.next().filter(|n| n.is_interactive())?;
        let args = json!({"id": node.id, "name": node.name});
        let risky = same.next().is_some() || buadive_providers::needs_a_yes("click", &args, false)
            || buadive_providers::is_consequential_step("click", &args);
        (!risky).then_some(crate::local::LocalLaunch { tool: "click", args, has_trailing_clause: false })
    }
}

/// "Click it for me" right after something was shown needs no AI.
pub(crate) fn press_shown(said: &str, snap: Option<&UiSnapshot>) -> Option<crate::local::LocalLaunch> {
    if crate::lesson::word(said) != Some(crate::lesson::Word::ClickIt) { return None; }
    still_meant()?.press(snap?)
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

#[test]
fn do_that_for_me_means_what_was_shown() {
    use buadive_uia::{Rect, UiNode};
    let button = |id: &str, name: &str| UiNode {
        id: id.into(), role: "btn".into(), name: name.into(), is_enabled: true, rect: Rect { left: 9, top: 10, right: 50, bottom: 40 }, ..Default::default()
    };
    let mut snap = UiSnapshot { nodes: vec![button("e1", "Export"), button("e2", "Send"), button("e3", "More"), button("e4", "More")], ..Default::default() };
    snap.window.hwnd = 7;
    let at = |names: &[&str], step| Shown {
        at: Instant::now(), hwnd: 7, window: "Report".into(), step,
        things: names.iter().map(|n| (n.to_string(), "Click it".to_string())).collect(),
    };
    assert_eq!(at(&["Export"], None).press(&snap).unwrap().args, json!({"id": "e1", "name": "Export"}));
    for (names, step) in [(&["Send"][..], None), (&["More"], None), (&["Gone"], None), (&["Export", "Send"], None), (&["Export"], Some(2))] {
        assert!(at(names, step).press(&snap).is_none(), "the AI looks at this: {names:?}");
    }
    assert_eq!(at(&["Send"], None).facts(), "[YOU JUST SHOWED THEM] in \"Report\": \"Send\" (Click it). \"It\", \"that\" and \"do it for me\" mean this.\n");
    assert!(at(&["Theme", "Light"], Some(3)).facts().starts_with("[YOUR LESSON STOPPED AT STEP 3] in \"Report\". Steps left: \"Theme\" (Click it), \"Light\""));
    snap.window.hwnd = 8;
    assert!(at(&["Export"], None).press(&snap).is_none(), "another window");
}
