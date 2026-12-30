//! Takes back what the last job did, where the app knows a safe way: files in the Recycle Bin and text it
//! has just typed. Offered only if nothing else was changed in that job.
use buadive_cursor::{focus_window_by_hwnd, foreground_window_rect, send_hotkey, Binned};
use buadive_uia::{UiAction, UiNode, UiSnapshot, UiaEngine};
use parking_lot::Mutex;
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime};

/// After this, "undo" means the app in front again.
const FRESH: Duration = Duration::from_secs(120);
const MOST_TEXT: usize = 20_000;
/// Presses of Ctrl+Z before giving up. Some apps take back a few words at a time.
const PRESSES: usize = 8;
const UNDO: &str = if cfg!(target_os = "macos") { "cmd+z" } else { "ctrl+z" };
const REDO: &str = if cfg!(target_os = "macos") { "cmd+shift+z" } else { "ctrl+y" };

#[derive(Debug, Clone)]
enum Step {
    Files(Vec<Binned>),
    /// Files with a new name.
    Renamed(crate::rest::Done),
    /// A text box and what it read before and after.
    Typed { window: isize, name: String, before: String, after: String },
}

#[derive(Debug, Clone)]
struct Kept {
    step: Step,
    job: u64,
    at: Instant,
}

struct Kit {
    job: u64,
    kept: Vec<Kept>,
    /// What was kept before the step that runs now.
    held: Vec<Kept>,
    /// This job also changed something that cannot be taken back.
    mixed: bool,
    was_mixed: bool,
}

static KIT: Mutex<Kit> = Mutex::new(Kit::new());

impl Kit {
    const fn new() -> Self {
        Self { job: 0, kept: Vec::new(), held: Vec::new(), mixed: false, was_mixed: false }
    }

    /// Until `add` says otherwise, a step that changes something cannot be taken back.
    fn will_change(&mut self) {
        self.held = std::mem::take(&mut self.kept);
        self.was_mixed = self.mixed;
        self.mixed = true;
    }

    fn add(&mut self, step: Step) {
        self.kept = std::mem::take(&mut self.held);
        self.mixed = self.was_mixed;
        self.kept.push(Kept { step, job: self.job, at: Instant::now() });
    }

    fn offer(&self) -> bool {
        !self.mixed && self.kept.last().is_some_and(|k| k.job == self.job)
    }

    /// Whether "undo" now means these steps and not the app in front.
    fn ready(&self, front: isize) -> bool {
        self.kept.last().is_some_and(|k| k.at.elapsed() < FRESH && match &k.step {
            Step::Files(_) | Step::Renamed(_) => true,
            Step::Typed { window, .. } => *window == front,
        })
    }

    /// All steps of the last job that did something, the newest first.
    fn take(&mut self) -> Vec<Step> {
        let Some(job) = self.kept.last().map(|k| k.job) else { return Vec::new() };
        let kept = std::mem::take(&mut self.kept);
        kept.into_iter().rev().take_while(|k| k.job == job).map(|k| k.step).collect()
    }
}

fn front() -> isize {
    foreground_window_rect().map_or(0, |w| w.0)
}

pub(crate) fn new_job() {
    let mut kit = KIT.lock();
    kit.job += 1;
    kit.mixed = false;
}

/// Whether the button "Undo" belongs beside the result of the job that ends now.
pub(crate) fn offer() -> bool {
    KIT.lock().offer()
}

/// Called before each step.
pub(crate) fn will_run(tool: &str, args: &Value, snap: Option<&UiSnapshot>) {
    if changes_something(tool, args, snap) && !is_meant(tool, args) {
        KIT.lock().will_change();
    }
}

fn changes_something(tool: &str, args: &Value, snap: Option<&UiSnapshot>) -> bool {
    match tool {
        "open_app" | "open_url" | "open_path" | "switch_tab" | "focus_window" | "list_apps" | "list_files" | "list_windows" | "read_file"
        | "scroll" | "note" | "draw" | "annotate_screen" | "highlight" | "clear_annotations" | "show_numbers" | "hide_numbers" | "inspect"
        | "screenshot" | "snippet" | "wait" | "watch_dom" | "clipboard_read" | "memory_search" | "memory_read" | "memory_save"
        | "app_control" | "done" | "research" | "tell_when" | "stop_watching" | "carry" | "let_go" => false,
        // Only puts the cursor in a box.
        "click" => {
            let text = |key: &str| args.get(key).and_then(Value::as_str);
            !snap.and_then(|s| s.find_node(text("id"), text("name"))).is_some_and(|n| n.role == "edit")
        }
        _ => true,
    }
}

/// The user said "undo", or the AI presses Ctrl+Z right after files went to the bin.
pub(crate) fn is_meant(tool: &str, args: &Value) -> bool {
    if tool != "hotkey" || !args.get("keys").and_then(Value::as_str).is_some_and(|k| k.replace(' ', "").eq_ignore_ascii_case(UNDO)) {
        return false;
    }
    let kit = KIT.lock();
    let said = args.get("last").and_then(Value::as_bool) == Some(true);
    (said || matches!(kit.kept.last(), Some(Kept { step: Step::Files(_) | Step::Renamed(_), .. }))) && kit.ready(front())
}

/// Files that went to the Recycle Bin after `since`. Looks for them there, so that only what can come back
/// is offered.
pub(crate) fn binned(paths: &[String], since: SystemTime) {
    if let Some(files) = buadive_cursor::find_binned(paths, since) {
        KIT.lock().add(Step::Files(files));
    }
}

/// Files that have their new names now.
pub(crate) fn renamed(done: crate::rest::Done) {
    KIT.lock().add(Step::Renamed(done));
}

/// Text that is known to have arrived in this box.
pub(crate) fn typed(window: isize, field: &UiNode, before: Option<&str>, after: &str) {
    let before = before.unwrap_or("");
    let fits = field.role == "edit" && !field.is_protected && field.actions.contains(&UiAction::Value);
    if fits && before.len() + after.len() <= MOST_TEXT && before != after {
        let window = if window == 0 { front() } else { window };
        KIT.lock().add(Step::Typed { window, name: field.name.clone(), before: before.into(), after: after.into() });
    }
}

/// Takes everything back that the last job did, and says how that went.
pub(crate) async fn run(uia: &UiaEngine) -> String {
    let steps = KIT.lock().take();
    let (mut files, mut wanted, mut texts, mut lost) = (0, 0, 0, 0);
    let mut names = None;
    for step in steps {
        match step {
            Step::Files(list) => {
                wanted += list.len();
                files += tokio::task::spawn_blocking(move || buadive_cursor::put_back(&list)).await.unwrap_or(0);
            }
            Step::Renamed(done) => {
                let stuck = tokio::task::spawn_blocking(move || done.undo()).await.unwrap_or(1);
                names = Some(names.unwrap_or(0) + stuck);
            }
            Step::Typed { window, name, before, after } => {
                if restore_text(uia, window, &name, &before, &after).await { texts += 1 } else { lost += 1 }
            }
        }
    }
    match names {
        Some(0) if (wanted, texts, lost) == (0, 0, 0) => "The old names are back.".into(),
        Some(0) => format!("The old names are back. {}", said(files, wanted, texts, lost)),
        Some(n) => format!("{n} could not get their old names back."),
        None => said(files, wanted, texts, lost),
    }
}

fn said(files: usize, wanted: usize, texts: usize, lost: usize) -> String {
    let of = |n: usize| format!("{n} file{}", if n == 1 { "" } else { "s" });
    if files < wanted {
        return format!("Only {files} of {} could be put back.", of(wanted));
    }
    match (files, texts, lost) {
        (_, _, 1..) => "The text has changed since, so I left it.".into(),
        (1.., _, _) => format!("Put back {}.", of(files)),
        (_, 1.., _) => "The old text is back.".into(),
        _ => "There is nothing to undo.".into(),
    }
}

fn same(value: Option<&str>, text: &str) -> bool {
    value.unwrap_or("").trim() == text.trim()
}

/// What is in the box with the cursor, if it has this name.
async fn reads(uia: &UiaEngine, name: &str) -> Option<String> {
    tokio::time::sleep(Duration::from_millis(40)).await;
    uia.query_focused().await.ok().flatten().filter(|n| n.name == name).map(|n| n.value.unwrap_or_default())
}

/// Only if the box still reads as it did after typing, so that nothing of the user's is lost.
async fn restore_text(uia: &UiaEngine, window: isize, name: &str, before: &str, after: &str) -> bool {
    if front() != window && focus_window_by_hwnd(window).is_err() {
        return false;
    }
    let Ok(snap) = uia.snapshot_window(window, 160).await else { return false };
    let Some(field) = snap.nodes.iter().find(|n| n.role == "edit" && n.name == name && same(n.value.as_deref(), after)) else { return false };
    let _ = uia.focus(&field.id).await;
    let _ = uia.set_value(&field.id, before).await;
    let mut now = reads(uia, name).await;
    if !same(now.as_deref(), after) {
        return now.is_some() && same(now.as_deref(), before);
    }
    // The box takes no new text from outside, so the app has to take it back itself.
    let mut pressed = 0;
    while pressed < PRESSES && now.is_some() && !same(now.as_deref(), before) && send_hotkey(UNDO).is_ok() {
        pressed += 1;
        now = reads(uia, name).await;
    }
    if now.is_some() && same(now.as_deref(), before) {
        return true;
    }
    for _ in 0..pressed {
        let _ = send_hotkey(REDO);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(window: isize) -> Step {
        Step::Typed { window, name: "Name".into(), before: String::new(), after: "Ana".into() }
    }

    #[test]
    fn it_is_offered_only_when_everything_can_be_taken_back() {
        let mut kit = Kit::new();
        assert!(!kit.offer() && !kit.ready(5));
        kit.job = 1;
        kit.will_change();
        kit.add(text(5));
        kit.will_change();
        kit.add(text(5));
        assert!(kit.offer() && kit.ready(5));
        assert!(!kit.ready(6), "in another window undo belongs to that app");
        // The next job only answers a question.
        (kit.job, kit.mixed) = (2, false);
        assert!(!kit.offer() && kit.ready(5), "still possible by voice");
        assert_eq!(kit.take().len(), 2);
        assert!(!kit.ready(5));
        // A click may have done anything.
        kit.will_change();
        kit.will_change();
        kit.add(text(5));
        assert!(!kit.offer() && kit.ready(5));
        kit.will_change();
        assert!(!kit.ready(5), "the last action was another one");
    }

    #[test]
    fn new_names_of_files_can_be_taken_back() {
        let folder = std::env::temp_dir().join(format!("buadive-undo-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (old, new) = (folder.join("old.txt"), folder.join("new.txt"));
        std::fs::write(&new, "text").unwrap();
        let mut kit = Kit::new();
        kit.job = 1;
        kit.will_change();
        kit.add(Step::Renamed(crate::rest::Done(vec![(old.clone(), new.clone())])));
        assert!(kit.offer() && kit.ready(0), "in any window");
        for step in kit.take() {
            let Step::Renamed(done) = step else { panic!("another step") };
            assert_eq!(done.undo(), 0);
        }
        assert!(old.exists() && !new.exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn looking_changes_nothing_and_a_click_does() {
        for tool in ["scroll", "open_app", "note", "screenshot"] {
            assert!(!changes_something(tool, &json!({}), None), "{tool}");
        }
        for tool in ["click", "hotkey", "type_text", "recycle_files", "drag"] {
            assert!(changes_something(tool, &json!({"name": "Save"}), None), "{tool}");
        }
        let snap = UiSnapshot { nodes: vec![UiNode { id: "e1".into(), role: "edit".into(), name: "Name".into(), ..Default::default() }], ..Default::default() };
        assert!(!changes_something("click", &json!({"id": "e1"}), Some(&snap)));
        assert!(!is_meant("hotkey", &json!({"keys": "ctrl+c", "last": true})));
    }

    #[test]
    fn it_says_honestly_what_came_back() {
        assert_eq!(said(3, 3, 0, 0), "Put back 3 files.");
        assert_eq!(said(1, 1, 0, 0), "Put back 1 file.");
        assert_eq!(said(1, 3, 0, 0), "Only 1 of 3 files could be put back.");
        assert_eq!(said(0, 0, 2, 0), "The old text is back.");
        assert!(said(0, 0, 1, 1).contains("left it"));
    }
}
