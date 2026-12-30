//! Looks for a sign that a part really happened, before it counts as done. Small models say "done" too
//! early. Everything here is code: no AI is asked, and the screen is never read only for this.
use crate::amounts::{Amount, amounts};
use crate::parts::key_words;
use crate::task_record::TaskRecord;
use buadive_uia::UiSnapshot;
use serde_json::Value;
use std::collections::HashSet;

/// These check their own result, and fail when it did not work.
const CHECK_THEMSELVES: &[&str] = &["open_path", "recycle_files", "memory_save", "clipboard_write", "clipboard_copy_files", "note",
    "draw", "annotate_screen", "highlight", "clear_annotations", "show_numbers", "hide_numbers", "app_control", "window_control",
    "focus_window", "switch_tab", "close_tabs"];
/// These only look.
const LOOKS: &[&str] = &["inspect", "wait", "watch_dom", "screenshot", "snippet", "camera", "record", "list_windows", "list_files",
    "list_apps", "read_file", "memory_read", "memory_search", "clipboard_read", "research"];
const MOST_NUMBERS: usize = 20_000;

/// One step that ran, and the screen before and after it.
#[derive(Debug)]
pub(crate) struct Step {
    pub tool: String,
    pub args: Value,
    pub output: String,
    pub proven: bool,
    /// Meant to send, post or pay.
    pub sends: bool,
    pub picture: bool,
    pub before: Option<UiSnapshot>,
    pub after: Option<UiSnapshot>,
}

/// What the steps of this job showed.
#[derive(Debug, Default)]
pub(crate) struct Proof {
    /// Every number that was on the screen or in a result.
    numbers: HashSet<u64>,
    /// A picture may hold what no list of controls does.
    pictures: bool,
    /// The page or file that was read last.
    place: String,
    /// All steps, and how many parts were accepted so far.
    pub steps: usize,
    accepted: usize,
    /// Nothing was done since the last answer with a finished part.
    used: bool,
    accepted_now: bool,
    /// The screen before the last step, when nobody looked after it.
    blind: Option<UiSnapshot>,
    /// Since the last finished part: something was changed, and that could be seen.
    acted: bool,
    seen: bool,
    wrong: Option<String>,
    /// The text typed last, and whether it should have left its box since.
    typed: String,
    sent: bool,
    /// The next step belongs to another part.
    next_part: bool,
    /// Parts the AI calls finished in the answer that is being carried out.
    claimed: Vec<usize>,
    /// Each reason sends a part back only once.
    sent_back: HashSet<(String, String)>,
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn changed(old: &UiSnapshot, now: &UiSnapshot) -> bool {
    // The focus always moves with a click.
    now.diff_from(old).is_some_and(|diff| diff.lines().any(|line| !line.starts_with("~ focused")))
}

fn is_in_a_box(snap: &UiSnapshot, text: &str) -> bool {
    text.chars().count() > 2
        && snap.nodes.iter().any(|n| n.role == "edit" && !n.is_protected && n.value.as_deref().is_some_and(|v| plain(v).contains(text)))
}

/// A site or a window, in a few words.
fn place_of(snap: &UiSnapshot) -> String {
    let page = snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref()).and_then(|v| v.split_once("://"));
    match page {
        Some((_, rest)) => rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("").trim_start_matches("www.").into(),
        None => snap.window.title.chars().take(30).collect(),
    }
}

/// "C:\Users\me\trip.pdf" in a fact.
fn path_in(fact: &str) -> Option<&str> {
    let at = fact.find(":\\").filter(|at| *at > 0 && fact.as_bytes()[at - 1].is_ascii_alphabetic())? - 1;
    Some(fact[at..].trim_end_matches(['.', ',', '"', ')', ' ']))
}

impl Proof {
    /// `goes_on` when parts were found in an earlier run, on pages that this one cannot know.
    pub fn new(goes_on: bool) -> Self {
        Self { pictures: goes_on, ..Self::default() }
    }

    fn read(&mut self, text: &str) {
        if self.numbers.len() < MOST_NUMBERS {
            self.numbers.extend(amounts(text).iter().map(|a| a.value.to_bits()));
        }
    }

    pub fn read_screen(&mut self, snap: &UiSnapshot) {
        for text in snap.nodes.iter().filter(|n| !n.is_protected).flat_map(|n| [Some(n.name.as_str()), n.value.as_deref()]).flatten() {
            self.read(text);
        }
        self.read(&snap.window.title);
    }

    /// Notes what one step did.
    pub fn observe(&mut self, step: Step) {
        let Step { tool, args, output, proven, sends, picture, before, after } = step;
        let (tool, output, after) = (tool.as_str(), output.as_str(), after.as_ref());
        if std::mem::take(&mut self.next_part) {
            (self.acted, self.seen, self.sent, self.wrong) = (false, false, false, None);
            self.typed.clear();
            self.blind = None;
        }
        self.steps += 1;
        (self.used, self.accepted_now) = (false, false);
        self.pictures |= picture;
        self.read(output);
        if let Some(now) = after {
            self.read_screen(now);
            self.place = place_of(now);
        }
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
        if tool == "read_file" {
            self.place = text("path").rsplit(['\\', '/']).next().unwrap_or("").to_string();
        }
        let saved = text("save_path");
        if !saved.is_empty() && saved != "auto" {
            self.acted = true;
            self.seen |= std::path::Path::new(saved).exists();
        }
        if LOOKS.contains(&tool) {
            return;
        }
        self.acted = true;
        self.wrong = None;
        if tool == "type_text" {
            let typed = text("text");
            self.read(typed);
            self.typed = plain(typed);
            self.sent = false;
            if output.contains(crate::executor::SAME_AS_BEFORE) || output.contains(crate::executor::NO_TEXT_BOX) {
                self.wrong = Some("the text is not in the box".into());
            }
            self.seen |= after.is_some_and(|now| is_in_a_box(now, &self.typed));
        }
        self.sent |= sends;
        self.seen |= proven || CHECK_THEMSELVES.contains(&tool) || output.contains("CV: screen changed")
            || before.as_ref().zip(after).is_some_and(|(old, now)| changed(old, now));
        self.blind = if after.is_none() { self.blind.take().or(before) } else { None };
    }

    /// The first price in this text that no page showed. Without prices, one known number is enough.
    fn unknown_number(&self, fact: &str) -> Option<String> {
        if self.pictures || self.numbers.is_empty() {
            return None;
        }
        let has = |value: f64| self.numbers.contains(&value.to_bits());
        let known = |a: &Amount| has(a.value)
            || a.unit == "clock" && (has(a.value + 720.) || has(a.value - 720.))
            // Two tickets, or a week in a hotel.
            || a.is_money() && (2..=31).any(|n| has(a.value / f64::from(n)));
        let all = amounts(fact);
        let prices: Vec<&Amount> = all.iter().filter(|a| a.is_money()).collect();
        let missing = if prices.is_empty() {
            all.first().filter(|_| !all.iter().any(known))
        } else {
            prices.into_iter().find(|a| !known(a))
        };
        missing.map(|a| a.label(fact))
    }

    /// What speaks against this part being done, and whether that is worth sending it back.
    fn against(&self, task: &TaskRecord, i: usize, snap: Option<&UiSnapshot>) -> Option<(String, bool)> {
        let item = &task.todo[i];
        if let Some(words) = task.broken_limit(i) {
            return Some((format!("outside \"{words}\""), true));
        }
        let fact = item.fact.as_ref().map(|f| f.text.as_str());
        if let Some(fact) = fact {
            if path_in(fact).is_some_and(|path| !std::path::Path::new(path).exists()) {
                return Some(("there is no such file".into(), true));
            }
            if let Some(number) = self.unknown_number(fact) {
                return Some((format!("no page showed {number}"), true));
            }
        }
        if self.sent && snap.is_some_and(|s| is_in_a_box(s, &self.typed)) {
            return Some(("the text is still in its box, so it was not sent".into(), true));
        }
        if let Some(wrong) = &self.wrong {
            return Some((wrong.clone(), true));
        }
        if (self.used || self.steps == 0) && self.steps.max(task.completed_effects.len()) <= self.accepted
            && fact.is_none_or(|f| self.numbers.is_empty() && !amounts(f).is_empty()) && !is_named_on(snap, &item.text) {
            return Some(("nothing was done for it".into(), true));
        }
        (self.acted && !self.seen && fact.is_none()).then(|| ("I could not see that it worked".into(), false))
    }

    /// Takes the parts that this answer calls finished, before its own steps run. What the steps before it
    /// already show is settled now, so that a later mistake cannot undo it. Returns the others.
    pub fn claim(&mut self, task: &mut TaskRecord, facts: &[(usize, String)], finished: Vec<usize>, snap: Option<&UiSnapshot>) -> Vec<usize> {
        for said in &task.source_utterances {
            self.read(&said.text);
        }
        for fact in task.todo.iter().filter(|i| i.done).filter_map(|i| i.fact.as_ref()) {
            self.read(&fact.text);
        }
        if let Some(snap) = snap.filter(|_| !finished.is_empty() || !facts.is_empty()) {
            self.read_screen(snap);
            if self.place.is_empty() {
                self.place = place_of(snap);
            }
        }
        task.keep_facts(facts, &self.place);
        // Something else was found for a part that was finished before.
        let mut finished = finished;
        for (number, _) in facts {
            if !finished.contains(number) && task.todo.get(number.wrapping_sub(1)).is_some_and(|i| i.done) {
                finished.push(*number);
            }
        }
        let (now, later): (Vec<usize>, Vec<usize>) = finished.into_iter().partition(|number| {
            let i = number - 1;
            (task.todo[i].fact.is_some() || self.acted && self.seen && !self.next_part) && self.against(task, i, snap).is_none()
        });
        for number in now {
            self.accept(task, number - 1, None);
        }
        self.claimed.extend(&later);
        later
    }

    /// Whether nobody looked at the screen since the last step.
    pub fn is_blind(&self) -> bool {
        self.blind.is_some()
    }

    /// Another job takes over. What was read stays known.
    pub fn next_job(&mut self) {
        self.claimed.clear();
        self.next_part = true;
    }

    fn accept(&mut self, task: &mut TaskRecord, i: usize, doubt: Option<String>) {
        task.todo[i].doubt = doubt;
        self.accepted += 1;
        self.accepted_now = true;
        self.next_part = true;
    }

    /// Looks at the parts that were called finished, once their steps ran. Returns what the AI has to know
    /// about those that are open again.
    pub fn settle(&mut self, task: &mut TaskRecord, snap: Option<&UiSnapshot>) -> Option<String> {
        let mut back = Vec::new();
        let claimed = std::mem::take(&mut self.claimed);
        if let Some(snap) = snap.filter(|_| !claimed.is_empty()) {
            self.read_screen(snap);
            self.seen |= self.blind.take().is_some_and(|old| changed(&old, snap));
        }
        // A new wish of the user may also rule out what was found before.
        let outside: Vec<usize> = (0..task.todo.len())
            .filter(|i| task.todo[*i].done && !claimed.contains(&(i + 1)) && task.todo[*i].doubt.is_none() && task.broken_limit(*i).is_some())
            .map(|i| i + 1).collect();
        for number in claimed.into_iter().chain(outside) {
            let i = number - 1;
            if !task.todo.get(i).is_some_and(|item| item.done) {
                continue;
            }
            match self.against(task, i, snap) {
                None => self.accept(task, i, None),
                Some((why, true)) if self.sent_back.insert((task.todo[i].text.clone(), why.clone())) => {
                    task.reopen(&[number]);
                    back.push(format!("{number}. {}: {why}", task.todo[i].text));
                }
                Some((why, _)) => self.accept(task, i, Some(why)),
            }
        }
        self.used |= std::mem::take(&mut self.accepted_now);
        if back.is_empty() {
            return None;
        }
        let used = task.todo.iter().any(|item| item.done);
        Some(format!("Not finished yet: {}. Put that right, or say that it cannot be done.{}", back.join("; "),
            if used { " Keep the finished parts, and correct one only if it used the old result." } else { "" }))
    }
}

/// "Open Gmail" while Gmail is in front.
fn is_named_on(snap: Option<&UiSnapshot>, part: &str) -> bool {
    snap.is_some_and(|s| {
        let shown = key_words(&s.window.title);
        key_words(part).iter().any(|w| w != "open" && shown.contains(w))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_core::SteerEvent;
    use buadive_uia::UiNode;
    use serde_json::json;

    fn job(parts: &[&str]) -> TaskRecord {
        let mut task = TaskRecord::from_utterance(&SteerEvent::voice_final("Find a ferry and a hotel under $80 and tell Ana", 10));
        task.apply_checklist(Some(parts.iter().map(|p| p.to_string()).collect()), &[]);
        task
    }

    fn screen(title: &str, nodes: &[(&str, &str, &str)]) -> UiSnapshot {
        let mut s = UiSnapshot::default();
        s.window.title = title.into();
        s.nodes = nodes.iter().map(|(role, name, value)| UiNode {
            role: role.to_string(), name: name.to_string(), value: (!value.is_empty()).then(|| value.to_string()), ..Default::default()
        }).collect();
        s
    }

    #[allow(clippy::too_many_arguments)]
    fn see(proof: &mut Proof, tool: &str, args: &Value, output: &str, proven: bool, sends: bool, picture: bool,
        before: Option<&UiSnapshot>, after: Option<&UiSnapshot>) {
        proof.observe(Step { tool: tool.into(), args: args.clone(), output: output.into(), proven, sends, picture,
            before: before.cloned(), after: after.cloned() });
    }

    fn finish(proof: &mut Proof, task: &mut TaskRecord, part: usize, fact: &str, snap: Option<&UiSnapshot>) -> Option<String> {
        let ticked = task.apply_checklist(None, &[part]);
        let facts = if fact.is_empty() { vec![] } else { vec![(part, fact.to_string())] };
        proof.claim(task, &facts, ticked, snap);
        proof.settle(task, snap)
    }

    #[test]
    fn a_found_price_must_have_been_on_a_page_and_within_the_limit() {
        let (mut proof, mut task) = (Proof::default(), job(&["Find a ferry", "Find a hotel", "Tell Ana"]));
        let ferries = screen("Ferries", &[("doc", "", "https://www.ferries.example/list?x=1"), ("text", "07:00 to Zanzibar $35", "")]);
        see(&mut proof, "open_url", &json!({}), "Opened", true, false, false, None, Some(&ferries));
        assert_eq!(finish(&mut proof, &mut task, 1, "7 am, $35", Some(&ferries)), None);
        assert_eq!(task.todo[0].fact.as_ref().unwrap().from, "ferries.example");
        let hotels = screen("Hotels", &[("text", "Palm $95", ""), ("text", "Reef $72", "")]);
        see(&mut proof, "open_url", &json!({}), "Opened", true, false, false, Some(&ferries), Some(&hotels));
        let note = finish(&mut proof, &mut task, 2, "Palm, $95", Some(&hotels)).unwrap();
        assert!(note.contains("2. Find a hotel: outside \"under $80\"") && !task.todo[1].done && task.todo[0].done, "{note}");
        let note = finish(&mut proof, &mut task, 2, "Reef, $61", Some(&hotels)).unwrap();
        assert!(note.contains("no page showed $61"), "{note}");
        assert_eq!(finish(&mut proof, &mut task, 2, "Reef, $72", Some(&hotels)), None);
        // Said a second time, it is taken, but not as sure.
        assert_eq!(finish(&mut proof, &mut task, 1, "$35", Some(&hotels)), None);
        task.reopen(&[2]);
        assert_eq!(finish(&mut proof, &mut task, 2, "Palm, $95", Some(&hotels)), None);
        assert_eq!(task.todo[1].doubt.as_deref(), Some("outside \"under $80\""));
        // A new wish opens only the part it is about.
        task.reopen(&[2]);
        assert_eq!(finish(&mut proof, &mut task, 2, "Reef, $72", Some(&hotels)), None);
        task.remember_words(&SteerEvent::voice_final("Make the hotel under $60", 5).in_session(1).in_utterance(2));
        let note = proof.settle(&mut task, Some(&hotels)).unwrap();
        assert!(note.contains("2. Find a hotel: outside \"under $60\"") && task.todo[0].done, "{note}");
    }

    #[test]
    fn a_message_that_is_still_in_its_box_was_not_sent() {
        let (mut proof, mut task) = (Proof::default(), job(&["Find a ferry", "Tell Ana"]));
        let writing = screen("Chat", &[("edit", "Message", "I am back on Sunday"), ("btn", "Send", "")]);
        let sent = screen("Chat", &[("edit", "Message", ""), ("btn", "Send", ""), ("text", "I am back on Sunday", "")]);
        see(&mut proof, "type_text", &json!({"text": "I am back  on Sunday"}), "Typed 20 chars", true, false, false, None, Some(&writing));
        see(&mut proof, "click", &json!({"name": "Send"}), "Clicked", false, true, false, Some(&writing), Some(&writing));
        assert!(finish(&mut proof, &mut task, 2, "", Some(&writing)).unwrap().contains("still in its box"));
        see(&mut proof, "click", &json!({"name": "Send"}), "Clicked", false, true, false, Some(&writing), Some(&sent));
        assert_eq!(finish(&mut proof, &mut task, 2, "", Some(&sent)), None);
        assert!(task.todo[1].done && task.todo[1].doubt.is_none());
    }

    #[test]
    fn done_without_doing_anything_is_sent_back_and_blind_steps_are_not_sure() {
        let (mut proof, mut task) = (Proof::default(), job(&["Find a ferry", "Save the file", "Press play"]));
        let note = finish(&mut proof, &mut task, 2, "", None).unwrap();
        assert!(note.contains("nothing was done for it"), "{note}");
        let same = screen("Player", &[("btn", "Play", "")]);
        see(&mut proof, "hotkey", &json!({"keys": "space"}), "Pressed", false, false, false, Some(&same), Some(&same));
        assert_eq!(finish(&mut proof, &mut task, 3, "", Some(&same)), None);
        assert_eq!(task.todo[2].doubt.as_deref(), Some("I could not see that it worked"));
        assert_eq!(task.steps(), (0, 3), "not sure is not done");
        let note = finish(&mut proof, &mut task, 1, "C:\\no such folder\\trip.pdf", Some(&same)).unwrap();
        assert!(note.contains("no such file"), "{note}");
        // Looking at a picture can show what the list does not.
        see(&mut proof, "screenshot", &json!({}), "", false, false, true, None, None);
        assert_eq!(finish(&mut proof, &mut task, 1, "$44", Some(&same)), None);
    }

    #[test]
    fn a_later_mistake_does_not_undo_what_is_settled() {
        let (mut proof, mut task) = (Proof::default(), job(&["Find a ferry", "Tell Ana"]));
        see(&mut proof, "read_file", &json!({"path": "C:\\x\\ferry.txt"}), "07:00 $35", false, false, false, None, None);
        let ticked = task.apply_checklist(None, &[1, 2]);
        let open = proof.claim(&mut task, &[(1, "07:00, $35".into())], ticked, None);
        assert_eq!(open, [2]);
        task.reopen(&open);
        assert!(task.todo[0].done && !task.todo[1].done);
        assert!(task.facts_block().contains("07:00, $35 (ferry.txt)"));
    }
}
