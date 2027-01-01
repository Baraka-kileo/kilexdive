//! Steps planned for a page that was not open yet. The app waits for the control itself, so the AI is
//! asked again only when something else than expected comes up.

use crate::executor::ToolExecutor;
use anyhow::{anyhow, Result};
use buadive_providers::{is_consequential_step, PlannedStep};
use buadive_uia::{Rect, UiLayer, UiNode, UiSnapshot};
use std::time::{Duration, Instant};

const MOST_WAIT: Duration = Duration::from_secs(6);
/// A page that stands still this long will not bring the control any more.
const STANDS_STILL: Duration = Duration::from_millis(2200);
/// Before this, only the exact name counts: "Add to liked songs" may show up before "Liked Songs".
const EXACT_ONLY: Duration = Duration::from_millis(1200);
/// Two of the same name may be the old page leaving while the new one comes in.
const TWO_MAY_PASS: Duration = Duration::from_millis(500);

#[derive(Debug, PartialEq)]
enum Seen {
    One(String),
    Several,
    Nowhere,
}

fn arg<'a>(step: &'a PlannedStep, key: &str) -> Option<&'a str> {
    step.args.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn has_target(step: &PlannedStep) -> bool {
    matches!(step.tool.as_str(), "click" | "toggle" | "select" | "expand" | "type_text")
}

fn inside(a: &Rect, b: &Rect) -> bool {
    a.left >= b.left && a.top >= b.top && a.right <= b.right && a.bottom <= b.bottom
}

/// How often a name is on the screen. A link and the words inside it are one thing.
fn seen(nodes: &[UiNode], name: &str, loosely: bool) -> Seen {
    let name = name.trim().to_lowercase();
    let page = buadive_uia::page_area(nodes);
    let mut hits: Vec<&UiNode> = Vec::new();
    for node in nodes.iter().filter(|n| n.is_enabled) {
        let own = node.name.trim().to_lowercase();
        let fits = if own == name { loosely || node.is_interactive() } else {
            loosely && node.is_interactive() && name.chars().count() >= 3 && own.contains(&name)
                && (own.starts_with(&name) || page.is_none_or(|p| p.contains_point(node.center().0, node.center().1)))
        };
        if fits && !hits.iter().any(|h| inside(&h.rect, &node.rect) || inside(&node.rect, &h.rect)) {
            hits.push(node);
        }
    }
    match hits.as_slice() {
        [] => Seen::Nowhere,
        [one] => Seen::One(one.id.clone()),
        _ => Seen::Several,
    }
}

/// Gives a step the name of the control its number stood for, and drops the number once it stands for
/// something else. Run before asking for consent, which goes by the name.
pub(crate) fn settle_target(step: &mut PlannedStep, plan: Option<&UiSnapshot>, now: Option<&UiSnapshot>) {
    if !has_target(step) {
        return;
    }
    let Some(id) = arg(step, "id").map(String::from) else { return };
    let by_id = |snap: Option<&UiSnapshot>| {
        snap.and_then(|s| s.nodes.iter().find(|n| n.id.eq_ignore_ascii_case(&id))).map(|n| n.name.trim().to_string())
    };
    let planned = by_id(plan).filter(|n| !n.is_empty());
    let name = arg(step, "name").map(String::from).or_else(|| planned.clone());
    let (Some(name), Some(args)) = (name, step.args.as_object_mut()) else { return };
    args.insert("name".into(), name.into());
    // What the number stood for is gone or is now something else.
    if planned.is_some() && by_id(now).filter(|n| !n.is_empty()) != planned {
        args.remove("id");
    }
}

/// The name to wait for, when the step's control was not there while planning or is not there now.
pub(crate) fn waits_for(step: &PlannedStep, plan: Option<&UiSnapshot>, now: Option<&UiSnapshot>) -> Option<String> {
    if !has_target(step) || arg(step, "id").is_some() || step.args.get("x").is_some() {
        return None;
    }
    let name = arg(step, "name")?;
    let known = |snap: Option<&UiSnapshot>| snap.is_some_and(|s| s.find_node(None, Some(name)).is_some());
    (!known(plan) || !known(now)).then(|| name.to_string())
}

/// A menu or box that holds the next planned control was expected, so the plan goes on.
pub(crate) fn opened_the_next(next: Option<&PlannedStep>, after: &UiSnapshot) -> bool {
    let Some(name) = next.filter(|s| has_target(s)).and_then(|s| arg(s, "name")) else { return false };
    let Seen::One(id) = seen(&after.nodes, name, false) else { return false };
    after.nodes.iter().any(|n| {
        n.id == id && matches!(n.layer, Some(UiLayer::Dialog | UiLayer::Sheet | UiLayer::Menu))
    })
}

/// Whether the step after this one can be found by waiting for its name.
pub(crate) fn names_its_target(step: &PlannedStep) -> bool {
    has_target(step) && arg(step, "name").is_some() && arg(step, "id").is_none() && step.args.get("x").is_none()
}

/// A step that may run while the AI still writes the later ones, after `settle_target`. Clicks only on what
/// leads somewhere: a button can send or delete, and its name does not tell that in every language. Typing
/// only into one certain box, without Enter, once the user has `finished` speaking.
pub(crate) fn may_start_early(step: &PlannedStep, snap: Option<&UiSnapshot>, screen_moved: bool, finished: bool) -> bool {
    let has = |keys: &[&str]| keys.iter().any(|k| step.args.get(k).is_some());
    let on = |key: &str| step.args.get(key).is_some_and(|v| v.as_bool() != Some(false));
    let roles: &[&str] = match step.tool.as_str() {
        "click" if !has(&["x", "right", "double", "button", "one_of"]) => &["link", "tab", "item"],
        "type_text" if finished && !has(&["x"]) && !on("press_enter") && !on("clear") => &["edit"],
        "scroll" => return snap.is_some() && !has(&["x", "y", "id", "name"]),
        _ => return false,
    };
    let Some(snap) = snap else { return false };
    let id = match (arg(step, "id"), arg(step, "name")) {
        (Some(id), None) if !screen_moved => id.to_string(),
        (Some(id), Some(name)) if snap.nodes.iter().any(|n| n.id == id && n.name.trim() == name) => id.to_string(),
        (None, Some(name)) => match seen(&snap.nodes, name, false) {
            Seen::One(id) => id,
            _ => return false,
        },
        _ => return false,
    };
    snap.nodes.iter().find(|n| n.id == id).is_some_and(|n| {
        roles.contains(&n.role.as_str())
            && n.is_enabled
            && !n.is_protected
            && !is_consequential_step("click", &serde_json::json!({"name": n.name}))
    })
}

/// Two readings of a page that has stopped growing. The list has a limit, so its length says nothing.
pub(crate) fn at_rest(before: &UiSnapshot, now: &UiSnapshot) -> bool {
    let known = |n: &&UiNode| !before.nodes.iter().any(|b| b.name == n.name && b.role == n.role);
    now.nodes.len() >= 5 && now.window.title == before.window.title && now.nodes.iter().filter(known).count() <= 2
}

impl ToolExecutor {
    /// Reads the screen until the page has stopped growing, for a short time at most.
    pub(crate) async fn settle_page(&self, shown: &mut Option<UiSnapshot>) {
        const MOST: Duration = Duration::from_millis(1200);
        let started = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(90)).await;
            let Ok(now) = self.uia.snapshot_foreground(crate::executor::VIEW_NODES).await else { return };
            let rests = shown.as_ref().is_some_and(|before| at_rest(before, &now));
            *shown = Some(now);
            if rests || started.elapsed() >= MOST {
                return;
            }
        }
    }

    /// Watches the screen until the named control is there. `shown` holds what was last read, also on
    /// failure, since every reading gives the controls new numbers.
    pub(crate) async fn wait_for_control(
        &self,
        name: &str,
        shown: &mut Option<UiSnapshot>,
        pinned: Option<isize>,
    ) -> Result<()> {
        let started = Instant::now();
        let mut several_since: Option<Instant> = None;
        let mut moved = Instant::now();
        loop {
            if let Some(snap) = shown.as_mut() {
                let loosely = started.elapsed() >= EXACT_ONLY;
                let mut found = seen(&snap.nodes, name, loosely);
                if found == Seen::Nowhere && snap.window.hwnd != 0 {
                    // A long page is read only in part, so ask the window for this name.
                    let roles = ["btn", "link", "tab", "item", "menu", "edit", "combo", "chk", "rad"].map(String::from);
                    let query = self.uia.query_controls(snap.window.hwnd, roles.to_vec(), Some(name.into()), 12);
                    let more = tokio::time::timeout(Duration::from_millis(900), query).await;
                    let more: Vec<UiNode> = more.ok().and_then(Result::ok).unwrap_or_default()
                        .into_iter().filter(|n| !n.rect.is_empty()).collect();
                    found = seen(&more, name, loosely);
                    if let Seen::One(id) = &found {
                        snap.nodes.extend(more.into_iter().filter(|n| &n.id == id));
                    }
                }
                match found {
                    Seen::One(_) => return Ok(()),
                    Seen::Several => {
                        if several_since.get_or_insert_with(Instant::now).elapsed() >= TWO_MAY_PASS {
                            return Err(anyhow!(
                                "there is more than one \"{name}\" here, so nothing was pressed. Pick one by id. The steps after it were not run"
                            ));
                        }
                    }
                    Seen::Nowhere => several_since = None,
                }
            }
            if started.elapsed() >= MOST_WAIT || moved.elapsed() >= STANDS_STILL {
                return Err(anyhow!(
                    "\"{name}\" did not appear. The steps after it were not run. Plan the rest from the current screen"
                ));
            }
            tokio::time::sleep(Duration::from_millis(90)).await;
            let fresh = match pinned {
                Some(hwnd) => self.uia.snapshot_window(hwnd, 90).await,
                None => self.uia.snapshot_foreground(crate::executor::VIEW_NODES).await,
            };
            if let Ok(fresh) = fresh {
                // A page without content yet is still loading.
                if !shown.as_ref().is_some_and(|before| at_rest(before, &fresh)) {
                    moved = Instant::now();
                }
                *shown = Some(fresh);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn node(id: &str, role: &str, name: &str, left: i32) -> UiNode {
        UiNode {
            id: id.into(),
            role: role.into(),
            name: name.into(),
            is_enabled: true,
            rect: Rect { left, top: 0, right: left + 50, bottom: 20 },
            ..Default::default()
        }
    }

    fn screen(nodes: Vec<UiNode>) -> UiSnapshot {
        UiSnapshot { nodes, ..Default::default() }
    }

    fn step(tool: &str, args: Value) -> PlannedStep {
        PlannedStep { tool: tool.into(), args }
    }

    #[test]
    fn two_of_the_same_name_are_never_guessed() {
        let nodes = [node("e1", "btn", "Like", 0), node("e2", "btn", "Like", 100)];
        assert_eq!(seen(&nodes, "like", false), Seen::Several);
        assert_eq!(seen(&nodes[..1], "Like", false), Seen::One("e1".into()));
        let nested = [node("e1", "link", "Inbox", 0), node("e2", "item", "Inbox", 0)];
        assert_eq!(seen(&nested, "Inbox", false), Seen::One("e1".into()));
    }

    #[test]
    fn a_similar_name_counts_only_later() {
        let nodes = [node("e1", "btn", "Compose new", 0)];
        assert_eq!(seen(&nodes, "Compose", false), Seen::Nowhere);
        assert_eq!(seen(&nodes, "Compose", true), Seen::One("e1".into()));
    }

    #[test]
    fn a_number_from_the_old_page_becomes_a_name() {
        let plan = screen(vec![node("e1", "btn", "Compose", 0)]);
        let now = screen(vec![node("e1", "btn", "Archive", 0)]);
        let mut moved = step("click", json!({"id": "e1"}));
        settle_target(&mut moved, Some(&plan), Some(&now));
        assert_eq!(moved.args, json!({"name": "Compose"}));
        let mut same = step("click", json!({"id": "e1"}));
        settle_target(&mut same, Some(&plan), Some(&plan));
        assert_eq!(same.args, json!({"id": "e1", "name": "Compose"}));
    }

    #[test]
    fn a_send_button_given_by_number_is_still_asked_about() {
        let now = screen(vec![node("e1", "btn", "Send", 0)]);
        let mut send = step("click", json!({"id": "e1"}));
        settle_target(&mut send, Some(&now), Some(&now));
        assert!(is_consequential_step(&send.tool, &send.args));
    }

    #[test]
    fn only_things_not_there_yet_are_waited_for() {
        let now = screen(vec![node("e1", "btn", "Compose", 0)]);
        let wait = |s: &PlannedStep| waits_for(s, Some(&now), Some(&now));
        assert_eq!(wait(&step("click", json!({"name": "Compose"}))), None);
        assert_eq!(wait(&step("type_text", json!({"name": "Subject", "text": "Hi"}))), Some("Subject".into()));
        assert_eq!(wait(&step("type_text", json!({"text": "Hi"}))), None);
        assert_eq!(wait(&step("click", json!({"name": "Canvas", "x": 4, "y": 5}))), None);
    }

    #[test]
    fn an_expected_menu_does_not_stop_the_plan() {
        let mut save = node("e2", "menu", "Save as", 0);
        save.layer = Some(UiLayer::Menu);
        let after = screen(vec![node("e1", "btn", "File", 100), save]);
        assert!(opened_the_next(Some(&step("click", json!({"name": "Save as"}))), &after));
        assert!(!opened_the_next(Some(&step("click", json!({"name": "File"}))), &after));
        assert!(!opened_the_next(None, &after));
    }

    #[test]
    fn only_what_leads_somewhere_starts_early() {
        let now = screen(vec![
            node("e1", "link", "Liked Songs", 0),
            node("e2", "btn", "Tuma", 100),
            node("e3", "link", "Delete", 200),
        ]);
        let early = |args: Value, moved| may_start_early(&step("click", args), Some(&now), moved, false);
        assert!(early(json!({"id": "e1"}), false));
        assert!(early(json!({"name": "Liked Songs"}), true));
        assert!(!early(json!({"id": "e1"}), true));
        assert!(!early(json!({"id": "e2"}), false));
        assert!(!early(json!({"id": "e3"}), false));
        assert!(!early(json!({"name": "Liked Songs", "double": true}), false));
    }

    #[test]
    fn typing_starts_early_only_in_one_certain_box() {
        let mut secret = node("e4", "edit", "PIN", 300);
        secret.is_protected = true;
        let now = screen(vec![node("e1", "edit", "Subject", 0), node("e2", "btn", "Title", 100), node("e3", "edit", "To", 200),
            node("e5", "edit", "To", 400), secret]);
        let early = |args: Value, finished| may_start_early(&step("type_text", args), Some(&now), true, finished);
        assert!(early(json!({"name": "Subject", "text": "Hi"}), true));
        assert!(early(json!({"id": "e3", "name": "To", "text": "Hi"}), true));
        assert!(!early(json!({"name": "Subject", "text": "Hi"}), false));
        for args in [json!({"text": "Hi"}), json!({"name": "To", "text": "Hi"}), json!({"name": "Title", "text": "Hi"}),
            json!({"name": "PIN", "text": "1"}), json!({"name": "Subject", "text": "Hi", "press_enter": true}),
            json!({"name": "Subject", "text": "Hi", "clear": true}), json!({"id": "e9", "name": "Subject", "text": "Hi"})] {
            assert!(!early(args.clone(), true), "{args}");
        }
        let scroll = |args: Value| may_start_early(&step("scroll", args), Some(&now), true, false);
        assert!(scroll(json!({"direction": "down"})) && !scroll(json!({"direction": "down", "x": 5, "y": 5})));
    }

    #[test]
    fn a_page_rests_when_nothing_new_comes() {
        let page = |names: &[&str]| screen(names.iter().map(|n| node("e", "link", n, 0)).collect());
        let half = page(&["a", "b", "c", "d", "e"]);
        assert!(at_rest(&half, &half));
        assert!(!at_rest(&half, &page(&["a", "f", "g", "h", "i"])));
        assert!(!at_rest(&page(&["a"]), &page(&["a"])));
    }
}
