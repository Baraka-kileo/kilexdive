//! Does a saved shortcut again without the AI. Every item is looked for before it is used. What is not
//! there, or is new every time, goes to the AI together with what was done already.
use crate::executor::Look;
use crate::harness::{next_words, AgentHarness, Consent};
use buadive_core::shortcuts::{label, Item, Shortcut, Step};
use buadive_core::{AppConfig, SteerEvent, TraceEvent, TraceEventKind};
use buadive_providers::PlannedStep;
use buadive_uia::{UiNode, UiSnapshot};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long an item may take to appear. A slow page is still quicker than asking the AI.
const APPEARS: Duration = Duration::from_secs(8);
/// The right window is open and nothing on it moves any more, so nothing more will come.
const STANDS_STILL: Duration = Duration::from_millis(2500);
/// After this long the window is asked for the name, because the usual list leaves some items out.
const ASK_FOR_IT: Duration = Duration::from_millis(700);

enum Did {
    Refused,
    /// The switch was already as it should be.
    Already,
    Step(Box<crate::executor::ExecutedAction>),
}

pub(crate) enum End {
    Done,
    Refused,
    Stopped,
    /// The user said something. The AI takes it in and goes on.
    Heard(SteerEvent),
    HandOver(String),
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_numeric()))
        .map(str::to_lowercase).collect()
}

/// "Inbox (5)" is still the Inbox tomorrow with "Inbox (12)".
fn same_name(a: &str, b: &str) -> bool {
    a.trim() == b.trim() || { let a = words(a); !a.is_empty() && a == words(b) }
}

fn usable<'a>(nodes: &'a [UiNode], name: &'a str, role: &'a str) -> impl Iterator<Item = &'a UiNode> {
    nodes.iter().filter(move |n| n.role == role && n.is_enabled && !n.is_protected && !n.rect.is_empty() && same_name(&n.name, name))
}

/// The one item that is meant. With several of the same name there must be as many as before.
fn pick<'a>(nodes: &'a [UiNode], item: &'a Item) -> Option<&'a UiNode> {
    let found: Vec<_> = usable(nodes, &item.name, &item.role).collect();
    match found.len() {
        1 => Some(found[0]),
        n if n > 1 && n == item.of => found.get(item.nth).copied(),
        _ => None,
    }
}

/// The one item whose name changed only a little, such as "Liked Songs, pinned" that is no longer pinned.
fn nearly<'a>(nodes: &'a [UiNode], item: &Item) -> Option<&'a UiNode> {
    let was = words(&item.name);
    if was.len() < 3 { return None; }
    let mut alike = nodes.iter().filter(|n| n.role == item.role && n.is_enabled && !n.is_protected && !n.rect.is_empty() && {
        let is = words(&n.name);
        let shared = was.iter().filter(|w| is.contains(w)).count();
        shared >= 3 && shared * 10 >= was.len().max(is.len()) * 7
    });
    alike.next().filter(|_| alike.next().is_none())
}

/// Adds what the step was done on and in which program, so that it can be saved and found again.
pub(crate) fn with_item(args: Value, snap: Option<&UiSnapshot>) -> Value {
    let (Some(snap), Some(map)) = (snap, args.as_object()) else { return args };
    let text = |key: &str| map.get(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty());
    let node = (text("id").is_some() || text("name").is_some())
        .then(|| snap.find_node(text("id"), text("name"))).flatten()
        // A box to write in often has no name. It is known by its order among the others like it.
        .filter(|n| !n.is_protected && (!n.name.trim().is_empty() || text("text").is_some()));
    let mut out = map.clone();
    out.insert("in_app".into(), json!(snap.window.process_name));
    if let Some(node) = node {
        let same: Vec<_> = usable(&snap.nodes, &node.name, &node.role).collect();
        let nth = same.iter().position(|n| n.id == node.id).unwrap_or(0);
        out.insert("on".into(), json!({"name": node.name, "role": node.role, "nth": nth, "of": same.len()}));
        if let Some(on) = is_on(node) { out.insert("turn".into(), json!(!on)); }
    }
    Value::Object(out)
}

/// Whether a switch or checkbox is on. `None` for everything else.
fn is_on(node: &UiNode) -> Option<bool> {
    node.state.as_deref()?.split(',').find_map(|s| match s { "checked" => Some(true), "unchecked" => Some(false), _ => None })
}

fn in_app(snap: &UiSnapshot, step: &Step) -> bool {
    step.app.is_empty() || snap.window.process_name.eq_ignore_ascii_case(&step.app)
}

/// Whether the user is asked before this step. Enter counts when the request itself was to send something.
fn asks(step: &Step, args: &Value, goal: &str, full_control: bool) -> bool {
    let planned = PlannedStep { tool: step.tool.clone(), args: args.clone() };
    if full_control {
        return buadive_providers::needs_a_yes(&step.tool, args, true);
    }
    let enter = match step.tool.as_str() {
        "type_text" => args["press_enter"] == true,
        "hotkey" => args["keys"].as_str().is_some_and(|k| k.to_lowercase().split('+').any(|k| matches!(k.trim(), "enter" | "return"))),
        _ => false,
    };
    let sends = || goal.split_whitespace().any(|word| crate::harness::cannot_be_undone(
        &PlannedStep { tool: "click".into(), args: json!({"name": word}) }));
    crate::harness::cannot_be_undone(&planned) || buadive_providers::needs_a_yes(&step.tool, args, false) || (enter && sends())
}

/// For the list in the window: which steps stop and ask.
pub fn asks_first(step: &Step, goal: &str) -> bool {
    let mut args = step.args.clone();
    if let (Some(item), Some(map)) = (&step.item, args.as_object_mut()) {
        map.insert("name".into(), json!(item.name));
    }
    !step.ai && asks(step, &args, goal, false)
}

impl AgentHarness {
    /// The arguments of this step for the screen as it is now, or `None` if its item or program is not there.
    async fn ready(&self, step: &Step, snap: &mut Option<UiSnapshot>) -> Option<Value> {
        let mut args = step.args.clone();
        // These find their own place.
        if matches!(step.tool.as_str(), "open_url" | "open_app" | "open_path" | "switch_tab") {
            return Some(args);
        }
        let started = Instant::now();
        let mut moved = started;
        loop {
            if let Some(now) = snap.as_mut().filter(|s| in_app(s, step)) {
                let Some(item) = &step.item else { return Some(args) };
                if pick(&now.nodes, item).is_none() && started.elapsed() >= ASK_FOR_IT && now.window.hwnd != 0 {
                    let query = self.executor.uia.query_controls(now.window.hwnd, vec![item.role.clone()], Some(item.name.clone()), 16);
                    let more = tokio::time::timeout(Duration::from_millis(900), query).await.ok().and_then(Result::ok).unwrap_or_default();
                    if let Some(node) = pick(&more, item) {
                        now.nodes.push(node.clone());
                    }
                }
                // What sends or deletes must have exactly its name.
                let loose = started.elapsed() >= ASK_FOR_IT && !asks_first(step, "");
                if let Some(node) = pick(&now.nodes, item).or_else(|| loose.then(|| nearly(&now.nodes, item)).flatten()) {
                    let map = args.as_object_mut()?;
                    map.insert("id".into(), json!(node.id));
                    map.insert("name".into(), json!(node.name));
                    return Some(args);
                }
            }
            let here = snap.as_ref().is_some_and(|s| in_app(s, step));
            if started.elapsed() >= APPEARS || (here && moved.elapsed() >= STANDS_STILL) {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
            let fresh = self.executor.uia.snapshot_foreground(crate::executor::VIEW_NODES).await.ok();
            if !snap.as_ref().zip(fresh.as_ref()).is_some_and(|(before, now)| crate::ahead::at_rest(before, now)) {
                moved = Instant::now();
            }
            *snap = fresh;
        }
    }

    /// How many steps were done, and how it ended.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn replay(
        &self, saved: &Shortcut, run_id: &str, at: usize, cfg: &AppConfig, snap: &mut Option<UiSnapshot>,
        hands: &mut buadive_cursor::Hands, steer_rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>,
        not_for_us: &(dyn Fn(&SteerEvent) -> bool + Sync),
    ) -> (usize, End) {
        let mut done: Vec<String> = Vec::new();
        for (i, step) in saved.steps.iter().enumerate() {
            let left = || saved.steps[i..].iter().filter(|s| !s.ai).map(label).collect::<Vec<_>>().join("; ");
            let hand_over = |done: &[String], why: &str| {
                let left = left();
                format!(
                    "[SAVED JOB] {}{why} Look at the screen and do everything that is left of the request now.{}",
                    if done.is_empty() { String::new() } else { format!("These steps are done, never repeat them: {}. ", done.join("; ")) },
                    if left.is_empty() { String::new() } else { format!(" Last time these came next: {left}.") },
                )
            };
            if step.ai {
                let note = hand_over(&done, "The rest is new every time.");
                return (done.len(), End::HandOver(note));
            }
            while cfg.wait_for_my_hands && hands.are_busy() {
                if self.hub.is_cancelled() { return (done.len(), End::Stopped); }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            let work = async {
                let Some(args) = self.ready(step, snap).await else { return Err(format!("\"{}\" was not possible, because the screen looks different.", label(step))) };
                let now = snap.as_ref().and_then(|s| s.find_node(args["id"].as_str(), None)).and_then(is_on);
                if now.is_some() && now == args["turn"].as_bool() {
                    // Kept in the list all the same, so that this run can be saved too.
                    let mut kept = args.clone();
                    kept["on"] = json!(step.item);
                    kept["in_app"] = json!(step.app);
                    self.traces.push_event(run_id, TraceEvent::new(at, TraceEventKind::ToolCall, format!("Shortcut · {}", label(step)), "").with_tool(&step.tool, kept));
                    self.traces.push_event(run_id, TraceEvent::new(at, TraceEventKind::ToolResult, "It was already so", ""));
                    return Ok(Did::Already);
                }
                if asks(step, &args, &saved.goal, !cfg.confirm_dialog_enabled)
                    && let Some(handler) = &self.confirm_handler
                {
                    let handler = Arc::clone(handler);
                    let now = crate::ask::look(&self.executor.uia).await;
                    let ask = crate::ask::Ask::new(&step.tool, &args, snap.as_ref(), now.as_ref());
                    match tokio::task::spawn_blocking(move || handler(&ask)).await.unwrap_or(Consent::No) {
                        Consent::Yes => {}
                        Consent::No => return Ok(Did::Refused),
                        Consent::Talking => return Err("The user was still talking, so the next step was not done yet.".into()),
                    }
                }
                self.live_status.write().begin_tool(&step.tool, &args);
                self.traces.push_event(run_id, TraceEvent::new(at, TraceEventKind::ToolCall, format!("Shortcut · {}", label(step)), "")
                    .with_tool(&step.tool, with_item(args.clone(), snap.as_ref())));
                let last = i + 1 == saved.steps.len();
                let look = if last { Look::Settled } else { Look::Arrived };
                self.executor.execute_observed(&step.tool, &args, snap.as_ref(), cfg, look, Some(self.hub.clone())).await
                    .map(|a| Did::Step(Box::new(a))).map_err(|e| format!("\"{}\" did not work: {e:#}.", label(step)))
            };
            // Somebody else in the room, or a television, does not stop it.
            let words = async {
                loop {
                    let ev = next_words(steer_rx).await?;
                    if !not_for_us(&ev) { return Some(ev); }
                }
            };
            let result = tokio::select! {
                biased;
                _ = self.hub.cancelled() => None,
                Some(ev) = words => {
                    let _ = buadive_cursor::emergency_release_all_inputs();
                    return (done.len(), End::Heard(ev));
                }
                result = work => Some(result),
            };
            match result {
                None => {
                    let _ = buadive_cursor::emergency_release_all_inputs();
                    return (done.len(), End::Stopped);
                }
                Some(Ok(Did::Refused)) => return (done.len(), End::Refused),
                Some(Ok(Did::Already)) => done.push(label(step)),
                Some(Ok(Did::Step(action))) => {
                    hands.rest();
                    self.traces.push_event(run_id, TraceEvent::new(at, TraceEventKind::ToolResult, &action.summary, &action.output)
                        .with_duration(action.duration_ms));
                    if action.aborted_by_user { return (done.len(), End::Stopped); }
                    done.push(label(step));
                    *snap = action.new_snapshot;
                }
                Some(Err(why)) => {
                    self.traces.push_event(run_id, TraceEvent::new(at, TraceEventKind::Error, "The AI takes over", &why));
                    let note = hand_over(&done, &why);
                    return (done.len(), End::HandOver(note));
                }
            }
        }
        // Nothing was saved, so the whole request goes to the AI.
        if saved.steps.is_empty() { return (0, End::HandOver(String::new())); }
        (done.len(), End::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_uia::Rect;

    fn node(id: &str, name: &str) -> UiNode {
        UiNode { id: id.into(), role: "btn".into(), name: name.into(), is_enabled: true,
            rect: Rect { left: 0, top: 0, right: 9, bottom: 9 }, ..Default::default() }
    }

    fn step(tool: &str, args: Value, name: Option<&str>) -> Step {
        let item = name.map(|name| Item { name: name.into(), role: "btn".into(), nth: 0, of: 1 });
        Step { tool: tool.into(), args, item, app: String::new(), ai: false }
    }

    #[test]
    fn an_item_is_found_by_name_and_never_guessed() {
        let item = |name: &str, nth, of| Item { name: name.into(), role: "btn".into(), nth, of };
        let nodes = [node("e1", "Inbox (12)"), node("e2", "More"), node("e3", "More"), node("e4", "3")];
        assert_eq!(pick(&nodes, &item("Inbox (5)", 0, 1)).unwrap().id, "e1");
        assert_eq!(pick(&nodes, &item("More", 1, 2)).unwrap().id, "e3");
        assert!(pick(&nodes, &item("More", 1, 3)).is_none(), "one of them is gone, so it is not clear which");
        assert!(pick(&nodes, &item("Outbox", 0, 1)).is_none());
        assert!(pick(&nodes, &item("7", 0, 1)).is_none(), "a number alone must be the same");
        let mut secret = node("e5", "Password");
        secret.is_protected = true;
        assert!(pick(&[secret], &item("Password", 0, 1)).is_none());
    }

    #[test]
    fn a_name_that_changed_a_little_is_still_found() {
        let item = |name: &str| Item { name: name.into(), role: "btn".into(), nth: 0, of: 1 };
        let nodes = [node("e1", "Liked Songs Baraka"), node("e2", "Save all"), node("e3", "Save as a new file"), node("e4", "Save as a new copy")];
        assert_eq!(nearly(&nodes, &item("Liked Songs Pinned Baraka")).unwrap().id, "e1");
        assert!(nearly(&nodes, &item("Save")).is_none(), "short names must be exact");
        assert!(nearly(&nodes, &item("Save as a new page")).is_none(), "two are alike, so neither is taken");
        assert!(nearly(&nodes, &item("Delete these songs now")).is_none());
    }

    #[test]
    fn what_was_clicked_is_remembered_by_name() {
        let mut snap = UiSnapshot::default();
        snap.window.process_name = "chrome.exe".into();
        snap.nodes = vec![node("e1", "Open"), node("e2", "Open")];
        let args = with_item(json!({"id": "e2"}), Some(&snap));
        assert_eq!(args["on"], json!({"name": "Open", "role": "btn", "nth": 1, "of": 2}));
        assert_eq!(args["in_app"], "chrome.exe");
        assert!(with_item(json!({"text": "hi"}), Some(&snap)).get("on").is_none());
        assert_eq!(with_item(Value::Null, Some(&snap)), Value::Null);
    }

    #[test]
    fn a_switch_and_a_box_without_a_name_can_be_done_again() {
        let mut snap = UiSnapshot::default();
        let mut switch = node("e1", "Dark mode");
        switch.state = Some("unchecked".into());
        let mut first = node("e2", "");
        first.role = "edit".into();
        let mut second = first.clone();
        second.id = "e3".into();
        snap.nodes = vec![switch, first, second];
        assert_eq!(with_item(json!({"id": "e1"}), Some(&snap))["turn"], true);
        let typed = with_item(json!({"id": "e3", "text": "hi"}), Some(&snap));
        assert_eq!(typed["on"], json!({"name": "", "role": "edit", "nth": 1, "of": 2}));
        let item: Item = serde_json::from_value(typed["on"].clone()).unwrap();
        assert_eq!(pick(&snap.nodes, &item).unwrap().id, "e3");
        assert!(with_item(json!({"id": "e3"}), Some(&snap)).get("on").is_none(), "only for writing");
    }

    #[test]
    fn sending_is_asked_every_time() {
        assert!(asks_first(&step("click", json!({}), Some("Send")), "write to Juma"));
        assert!(asks_first(&step("click", json!({}), Some("Tuma")), "andika kwa Juma"));
        assert!(asks_first(&step("hotkey", json!({"keys": "enter"}), None), "send hi to Juma"));
        assert!(asks_first(&step("type_text", json!({"text": "hi", "press_enter": true}), None), "tuma hi kwa Juma"));
        assert!(!asks_first(&step("type_text", json!({"text": "cats", "press_enter": true}), None), "search cats"));
        assert!(!asks_first(&step("click", json!({}), Some("Inbox")), "open my mail"));
    }
}
