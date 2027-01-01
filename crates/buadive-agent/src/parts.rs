//! The parts of a longer job: what was found for each, what changes when the user adds words, when a part
//! is set aside, and the few words at the end.
use crate::amounts::{Amount, amounts, limit_words, limits, show_money};
use crate::task_record::{Fact, TaskRecord, TodoItem};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PartState {
    #[default]
    Open,
    Done,
    /// The AI says it is done, but nothing on the PC shows it.
    Unsure,
    /// It could not be done, and the others went on.
    Failed,
}

/// One line of the list in the notch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub state: PartState,
    /// What was found, or why it is not done.
    pub fact: String,
}

const NO_KEY: &[&str] = &["the", "and", "for", "with", "from", "into", "that", "this", "your", "find", "get", "look", "search",
    "put", "add", "make", "under", "over", "below", "above", "less", "more", "than", "least", "most", "max", "dollar", "euro",
    "not", "then", "them", "are", "was"];

/// The words that tell what a text is about, without numbers.
pub(crate) fn key_words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 && !w.starts_with(|c: char| c.is_ascii_digit()))
        .map(|w| w.strip_suffix('s').filter(|s| s.chars().count() > 2).unwrap_or(w).to_string())
        .filter(|w| !NO_KEY.contains(&w.as_str()))
        .collect()
}

fn is_open(item: &TodoItem) -> bool {
    !item.done && !item.earlier && item.failed.is_none()
}

fn numbers_in(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn share_a_word(a: &str, b: &str) -> bool {
    let a = key_words(a);
    key_words(b).iter().any(|w| a.contains(w))
}

/// Whether both texts name the same part: `Some(true)` when the user's newest words changed it.
fn same_part(new: &str, old: &str, spoken: &str) -> Option<bool> {
    let (a, b, said) = (key_words(new), key_words(old), key_words(spoken));
    let common = a.iter().filter(|w| b.contains(w)).count();
    if common == 0 || common * 5 < a.len().min(b.len()) * 3 {
        return None;
    }
    let (numbers, before, said_numbers) = (numbers_in(new), numbers_in(old), numbers_in(spoken));
    let mut changed = a.iter().any(|w| !b.contains(w) && said.contains(w));
    for number in numbers.iter().filter(|n| !before.contains(n)) {
        // "Day 2" is not "Day 1".
        if !said_numbers.contains(number) && !before.is_empty() {
            return None;
        }
        changed |= said_numbers.contains(number);
    }
    // "Ferry back, Sunday" is a new part, unless they spoke of the ferry itself.
    (!changed || a.iter().any(|w| b.contains(w) && said.contains(w))).then_some(changed)
}

/// Takes over the AI's new list. What is finished stays finished with what was found. After new words of the
/// user (`spoken`) a short list holds only what is new or changed, and the numbers of the rest stay.
pub(crate) fn merge(old: &[TodoItem], list: &[String], spoken: Option<&str>) -> Vec<TodoItem> {
    let mut used = vec![false; old.len()];
    let mut from: Vec<Option<(usize, bool)>> = vec![None; list.len()];
    for (text, from) in list.iter().zip(&mut from) {
        if let Some(i) = (0..old.len()).find(|&i| !used[i] && crate::task_record::same_words(&old[i].text, text)) {
            (used[i], *from) = (true, Some((i, false)));
        }
    }
    for (text, from) in list.iter().zip(&mut from).filter(|(_, from)| from.is_none()) {
        let found = (0..old.len()).filter(|&i| !used[i])
            .find_map(|i| same_part(text, &old[i].text, spoken.unwrap_or("")).map(|changed| (i, changed)));
        if let Some((i, _)) = found {
            (used[i], *from) = (true, found);
        }
    }
    let item = |text: &String, from: Option<(usize, bool)>| match from {
        Some((i, false)) => TodoItem { text: text.clone(), earlier: false, ..old[i].clone() },
        _ => TodoItem { text: text.clone(), ..TodoItem::default() },
    };
    let open = old.iter().filter(|item| is_open(item)).count();
    let kept = from.iter().flatten().filter(|(i, _)| is_open(&old[*i])).count();
    // A few new parts and none of the open ones are an addition too.
    if open > 0 && (spoken.is_some() && kept * 2 < open || kept == 0 && list.len() < open) {
        let spoken = spoken.unwrap_or("");
        let mut all = old.to_vec();
        let drops = spoken.to_lowercase().split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "skip" | "forget" | "cancel" | "drop" | "remove" | "instead"));
        for (i, item) in all.iter_mut().enumerate().filter(|(i, item)| !used[*i] && drops && is_open(item)) {
            item.earlier = share_a_word(&old[i].text, spoken);
        }
        for (text, from) in list.iter().zip(from) {
            match from {
                Some((i, _)) => all[i] = item(text, from),
                None => all.push(item(text, None)),
            }
        }
        return all;
    }
    let mut all: Vec<TodoItem> = list.iter().zip(from).map(|(text, from)| item(text, from)).collect();
    all.extend(old.iter().zip(used).filter(|(item, used)| item.done && !item.earlier && !used).map(|(item, _)| item.clone()));
    all
}

impl TaskRecord {
    /// What the user said since the AI last sent a list, if anything.
    pub(crate) fn said_since_list(&self) -> Option<String> {
        let (count, length) = self.todo_heard;
        let mut new: Vec<String> = self.source_utterances.iter().skip(count).map(|u| u.text.clone()).collect();
        // The last sentence may have gone on.
        if let Some(last) = count.checked_sub(1).and_then(|i| self.source_utterances.get(i)) {
            let rest: String = last.text.chars().skip(length).collect();
            if !rest.trim().is_empty() { new.insert(0, rest); }
        }
        (!new.is_empty()).then(|| new.join(". "))
    }

    pub(crate) fn heard_so_far(&self) -> (usize, usize) {
        (self.source_utterances.len(), self.source_utterances.last().map_or(0, |u| u.text.chars().count()))
    }

    /// Keeps what was found with its part. Something else for a finished part takes the place of the old.
    pub(crate) fn keep_facts(&mut self, facts: &[(usize, String)], from: &str) {
        for (number, text) in facts {
            let Some(item) = number.checked_sub(1).and_then(|i| self.todo.get_mut(i)) else { continue };
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect();
            if !text.is_empty() && item.fact.as_ref().is_none_or(|old| old.text != text) {
                item.fact = Some(Fact { text, from: from.chars().take(40).collect() });
            }
        }
    }

    pub(crate) fn facts_block(&self) -> String {
        let mut out = String::new();
        let found: Vec<String> = self.todo.iter().enumerate().filter(|(_, item)| item.done && !item.earlier).filter_map(|(i, item)| {
            let fact = item.fact.as_ref()?;
            let from = if fact.from.is_empty() { String::new() } else { format!(" ({})", fact.from) };
            Some(format!("{}. {}: {}{from}", i + 1, item.text, fact.text))
        }).collect();
        if !found.is_empty() {
            out.push_str(&format!("[FOUND]: {}\n", found.join("; ")));
        }
        let aside: Vec<String> = self.todo.iter().enumerate().filter(|(_, item)| item.failed.is_some() && !item.earlier)
            .map(|(i, item)| format!("{}. {}", i + 1, item.text)).collect();
        if !aside.is_empty() {
            out.push_str(&format!("[COULD NOT, leave it]: {}\n", aside.join("; ")));
        }
        if !self.todo.is_empty() {
            let mut words: Vec<String> = Vec::new();
            for limit in self.source_utterances.iter().flat_map(|u| limit_words(&u.text)) {
                if !words.contains(&limit) { words.push(limit); }
            }
            if !words.is_empty() {
                out.push_str(&format!("[LIMITS]: {}\n", words[words.len().saturating_sub(6)..].join("; ")));
            }
        }
        out
    }

    /// The user's limit that the fact of this part breaks. Their newest words come first.
    pub(crate) fn broken_limit(&self, i: usize) -> Option<String> {
        let item = self.todo.get(i)?;
        let fact = item.fact.as_ref()?;
        let mut known: Vec<(String, bool)> = Vec::new();
        let said = self.source_utterances.iter().rev().map(|u| (u.text.as_str(), false));
        for (text, own) in said.chain([(item.text.as_str(), true)]) {
            for limit in limits(text).into_iter().rev().filter(|l| own || share_a_word(&l.clause, &item.text)) {
                let key = (limit.amount.unit.clone(), limit.most);
                if known.contains(&key) { continue; }
                if limit.is_broken_by(&fact.text) { return Some(limit.words); }
                known.push(key);
            }
        }
        None
    }

    /// What the AI hears once about new words: only the parts they change belong in its next list.
    pub(crate) fn note_for_new_words(&mut self) -> &'static str {
        let now = self.heard_so_far();
        let before = self.sent_heard.replace(now);
        if self.todo.is_empty() || before.is_none_or(|b| b == now) {
            return "";
        }
        "[NEW WORDS] If they add or change something, send \"todo\" with only the new or changed parts. The finished ones stay.\n"
    }

    /// The parts that only the user can help with are open again, with what they have to do.
    pub(crate) fn back_to_the_user(&mut self) -> Option<String> {
        let mut ask = None;
        for item in self.todo.iter_mut().filter(|i| i.left_for_user && !i.done) {
            item.left_for_user = false;
            let why = item.failed.take();
            ask = ask.or(why);
        }
        ask
    }

    /// The part in work: the open one that `hint` speaks of, else the first.
    fn current_part(&self, hint: &str) -> Option<usize> {
        let hint = key_words(hint);
        let open = || self.todo.iter().enumerate().filter(|(_, item)| is_open(item));
        let fits = |item: &TodoItem| key_words(&item.text).iter().filter(|w| hint.contains(w)).count();
        let best = open().map(|(_, item)| fits(item)).max()?;
        open().find(|(_, item)| fits(item) == best).map(|(i, _)| i)
    }

    /// Leaves out the part in work and goes on with the others. None when there are no others.
    pub(crate) fn go_on_without(&mut self, hint: &str, why: &str, left_for_user: bool) -> Option<String> {
        if self.open_items().len() < 2 {
            return None;
        }
        let i = self.current_part(hint)?;
        self.give_up(i, why, left_for_user);
        Some(format!("Part {} is set aside, the user hears about it at the end. Go on with: {}.", i + 1, self.open_items().join(", ")))
    }

    fn give_up(&mut self, i: usize, why: &str, left_for_user: bool) {
        let item = &mut self.todo[i];
        item.failed = Some(why.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').chars().take(120).collect());
        item.left_for_user = left_for_user;
    }

    /// Whether some part is done, unsure or set aside for a reason, so that the end has to tell more than the AI did.
    pub(crate) fn has_more_to_tell(&self) -> bool {
        self.todo.iter().any(|i| !i.earlier && (i.fact.is_some() && i.done || i.doubt.is_some() && i.done || i.failed.is_some()))
    }

    pub(crate) fn is_all_sure(&self) -> bool {
        self.todo.iter().all(|i| i.earlier || i.failed.is_none() && i.doubt.is_none())
    }
}

/// How often each part failed, so that one of them cannot hold up the job.
#[derive(Debug, Default)]
pub(crate) struct Tries {
    failed: HashMap<String, Vec<String>>,
    /// Parts that were told to go another way.
    warned: HashSet<String>,
}

/// What comes after a failure.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    /// The usual report to the AI is enough.
    Report,
    Note(String),
    /// This part is set aside. Go on with the others.
    Leave(String),
    /// No part is left that could still be done.
    End,
}

impl Tries {
    /// `what` failed, such as "click Pay". Twice the same asks for another way, and two more end this part.
    pub fn failed(&mut self, task: &mut TaskRecord, what: &str, why: &str, hint: &str) -> Next {
        if task.steps().1 < 2 {
            return Next::Report;
        }
        let Some(i) = task.current_part(hint) else { return Next::Report };
        let part = task.todo[i].text.clone();
        let tries = self.failed.entry(part.clone()).or_default();
        tries.push(what.to_string());
        // Other failures in between are no loop.
        if tries.iter().filter(|t| *t == what).count() < 2 {
            return Next::Report;
        }
        if self.warned.contains(&part) {
            if let Some(note) = task.go_on_without(&part, why, false) {
                return Next::Leave(note);
            }
            task.give_up(i, why, false);
            return Next::End;
        }
        tries.clear();
        self.warned.insert(part);
        Next::Note(format!("Part {} failed twice the same way. Do it another way now, not like that again.", i + 1))
    }
}

/// "Find a hotel under $80" as the name of what was found.
fn name(text: &str) -> String {
    let mut rest = text.trim();
    for lead in ["find ", "look for ", "search for ", "search ", "get ", "me ", "a ", "an ", "the "] {
        if rest.len() > lead.len() && rest.is_char_boundary(lead.len()) && rest[..lead.len()].eq_ignore_ascii_case(lead) {
            rest = &rest[lead.len()..];
        }
    }
    let mut c = rest.chars();
    c.next().map(|first| first.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    let ends: Vec<(usize, char)> = text.char_indices().collect();
    for (n, (at, c)) in ends.iter().enumerate() {
        let next = ends.get(n + 1).map(|(_, c)| *c);
        if *c == '\n' || matches!(c, '.' | '!' | '?') && next.is_none_or(char::is_whitespace) {
            out.push(text[from..at + c.len_utf8()].trim());
            from = at + c.len_utf8();
        }
    }
    out.push(text[from..].trim());
    out.retain(|s| !s.is_empty());
    out
}

/// Whether `value` is one or the sum of several of these.
fn is_sum_of(value: f64, of: &[f64]) -> bool {
    value.abs() < 0.005 || of.split_first().is_some_and(|(first, rest)| value > 0. && (is_sum_of(value - first, rest) || is_sum_of(value, rest)))
}

/// Whether the answer already holds this fact.
fn tells(answer: &str, fact: &str) -> bool {
    let (all, told) = (amounts(fact), amounts(answer));
    if !all.is_empty() {
        return all.iter().all(|a| told.iter().any(|t| t.same_as(a)));
    }
    let (words, told) = (key_words(fact), key_words(answer));
    !words.is_empty() && words.iter().filter(|w| told.contains(w)).count() * 2 >= words.len()
}

/// The one price in a fact. With several, nobody can tell which one counts.
fn price(fact: &str) -> Option<Amount> {
    let mut all = amounts(fact).into_iter().filter(Amount::is_money);
    all.next().filter(|_| all.next().is_none())
}

/// The end of the job in a few words: what the AI says, then what it left out, from what was kept. Sums are
/// made here, because small models add up wrong.
pub(crate) fn closing(answer: &str, task: &TaskRecord) -> String {
    let parts: Vec<(usize, &TodoItem)> = task.todo.iter().enumerate().filter(|(_, item)| !item.earlier).collect();
    if parts.len() < 2 || !task.has_more_to_tell() {
        return answer.to_string();
    }
    let facts: Vec<(&TodoItem, &Fact)> = parts.iter().filter(|(_, i)| i.done).filter_map(|(_, i)| Some((*i, i.fact.as_ref()?))).collect();
    let prices: Vec<Amount> = facts.iter().filter_map(|(_, f)| price(&f.text)).collect();
    let asked: String = task.source_utterances.iter().map(|u| u.text.to_lowercase()).collect::<Vec<_>>().join(". ");
    let compares = ["compar", "cheapest", "which ", "difference", " or ", "linganisha"].iter().any(|w| asked.contains(w));
    let total = (prices.len() > 1 && !compares && prices.iter().all(|p| p.unit == prices[0].unit))
        .then(|| prices.iter().map(|p| p.value).sum::<f64>());
    let each: Vec<f64> = prices.iter().take(12).map(|p| p.value).collect();
    let mut known: Vec<f64> = facts.iter().flat_map(|(_, f)| amounts(&f.text)).map(|a| a.value).collect();
    known.extend(amounts(&asked).into_iter().map(|a| a.value));
    let right = |s: &&str| total.is_none() || amounts(s).iter().filter(|a| a.is_money())
        .all(|a| known.iter().any(|k| (k - a.value).abs() < 0.005) || is_sum_of(a.value, &each));
    let all = sentences(answer);
    let mut kept: Vec<&str> = all.iter().copied().filter(right).collect();
    let empty = ["done", "all", "finished", "part", "ready", "job", "task", "everything", "complete", "completed", "five", "four", "three"];
    if !facts.is_empty() && key_words(&kept.join(" ")).iter().all(|w| empty.contains(&w.as_str())) {
        kept.clear();
    }
    let said = if kept.len() == all.len() { answer.trim().to_string() } else { kept.join(" ") };
    let mut out: Vec<String> = if said.is_empty() { Vec::new() } else { vec![said.clone()] };
    for (item, fact) in &facts {
        if !tells(&said, &fact.text) {
            out.push(format!("{}: {}.", name(&item.text), fact.text.trim_end_matches('.')));
        }
    }
    if let Some(total) = total {
        if !amounts(&said).iter().any(|a| (a.value - total).abs() < 0.005) {
            out.push(format!("Total: {}.", show_money(total, &prices[0].unit)));
        }
        if !task.paid && !["paid", "pay", "book"].iter().any(|w| said.to_lowercase().contains(w)) {
            out.push("Nothing is paid.".into());
        }
    }
    for (n, item) in &parts {
        let text = item.text.trim_end_matches('.');
        match (&item.doubt, &item.failed) {
            (_, Some(why)) if item.left_for_user => out.push(format!("Left for you: {why}.")),
            (_, Some(why)) => out.push(format!("Not done: {text} ({why}).")),
            (Some(why), _) if item.done => out.push(format!("Not sure: {text} ({why}).")),
            _ if !item.done => out.push(format!("Not done: {}. {text}.", n + 1)),
            _ => {}
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_core::SteerEvent;

    fn say(n: u64, text: &str) -> SteerEvent {
        SteerEvent::voice_final(text, text.split_whitespace().count()).in_session(1).in_utterance(n)
    }

    fn list(items: &[&str]) -> Option<Vec<String>> {
        Some(items.iter().map(|t| t.to_string()).collect())
    }

    fn trip() -> TaskRecord {
        let mut task = TaskRecord::from_utterance(&say(1, "Find me a ferry to Zanzibar and a hotel under $80, put it in my calendar and tell Ana"));
        task.apply_checklist(list(&["Find a ferry", "Find a hotel", "Put it in the calendar", "Tell Ana"]), &[1]);
        task.keep_facts(&[(1, "07:00, $35".into())], "ferries.example");
        task
    }

    #[test]
    fn a_change_halfway_touches_only_its_own_part() {
        let mut task = trip();
        task.remember_words(&say(2, "And I come back on Sunday"));
        task.apply_checklist(list(&["Ferry back, Sunday"]), &[]);
        assert_eq!(task.open_items(), ["2. Find a hotel", "3. Put it in the calendar", "4. Tell Ana", "5. Ferry back, Sunday"]);
        assert!(task.facts_block().contains("[FOUND]: 1. Find a ferry: 07:00, $35 (ferries.example)\n[LIMITS]: under $80\n"));
        // The whole list again, in other words, keeps what was found.
        task.apply_checklist(list(&["Find ferry to Zanzibar", "Ferry back, Sunday", "Find a hotel", "Put it in the calendar", "Tell Ana"]), &[3]);
        task.keep_facts(&[(3, "Reef, $72".into())], "");
        assert_eq!((task.steps(), task.todo[0].fact.is_some()), ((2, 5), true));
        // The user changes a finished part, so only that one opens again.
        task.remember_words(&say(3, "Make the hotel under $60"));
        assert_eq!(task.broken_limit(2).as_deref(), Some("under $60"));
        task.apply_checklist(list(&["Find a hotel under $60"]), &[]);
        assert_eq!(task.open_items(), ["2. Ferry back, Sunday", "3. Find a hotel under $60", "4. Put it in the calendar", "5. Tell Ana"]);
        assert!(task.todo[0].done && task.todo[2].fact.is_none());
        // What they no longer want is not insisted on.
        task.remember_words(&say(4, "Skip the calendar"));
        task.apply_checklist(list(&["Tell Ana"]), &[]);
        assert!(!task.open_items().iter().any(|i| i.contains("calendar")), "{:?}", task.open_items());
    }

    #[test]
    fn the_ai_may_reword_its_own_list_but_not_lose_what_is_finished() {
        let mut task = trip();
        task.apply_checklist(list(&["Hotel under 80 dollars", "Calendar", "Message Ana"]), &[]);
        assert_eq!(task.todo.len(), 4);
        assert!(task.todo[3].done && task.todo[3].fact.is_some());
        let days = merge(&[TodoItem { text: "Pack for day 1".into(), done: true, ..TodoItem::default() }], &["Pack for day 2".into()], None);
        assert!(!days[0].done && days[1].done);
    }

    #[test]
    fn a_part_that_keeps_failing_is_set_aside() {
        let mut task = trip();
        let mut tries = Tries::default();
        let mut fail = |task: &mut TaskRecord| tries.failed(task, "click Search", "the page does not open", "hotel");
        assert_eq!(fail(&mut task), Next::Report);
        assert!(matches!(fail(&mut task), Next::Note(n) if n.contains("another way")));
        assert_eq!(fail(&mut task), Next::Report);
        assert!(matches!(fail(&mut task), Next::Leave(n) if n.contains("Go on with: 3. Put it in the calendar, 4. Tell Ana.")));
        assert_eq!(task.open_items().len(), 2);
        assert!(task.facts_block().contains("[COULD NOT, leave it]: 2. Find a hotel"));
        task.apply_checklist(None, &[3, 4]);
        let end = closing("Done.", &task);
        assert_eq!(end, "Ferry: 07:00, $35. Not done: Find a hotel (the page does not open).");
        // A job of one part is reported as before.
        let mut one = TaskRecord::from_utterance(&say(1, "Click search"));
        assert_eq!(Tries::default().failed(&mut one, "click", "no", ""), Next::Report);
    }

    #[test]
    fn the_end_is_made_from_what_was_kept_and_adds_up() {
        let mut task = trip();
        task.apply_checklist(None, &[2, 3, 4]);
        task.keep_facts(&[(2, "Reef, $72".into())], "");
        let end = closing("All parts are done.", &task);
        assert_eq!(end, "Ferry: 07:00, $35. Hotel: Reef, $72. Total: $107. Nothing is paid.");
        // A wrong sum of the AI goes, and nothing is said twice.
        let end = closing("The ferry at 7:00 is $35 and Reef is $72. That is $117 together. It is in your calendar.", &task);
        assert_eq!(end, "The ferry at 7:00 is $35 and Reef is $72. It is in your calendar. Total: $107. Nothing is paid.");
        task.todo[3].doubt = Some("I could not see that it worked".into());
        assert!(closing("All done.", &task).ends_with("Not sure: Tell Ana (I could not see that it worked)."));
        assert!(!task.is_all_sure());
        // Without parts the answer of the AI stays as it is.
        let plain = TaskRecord::from_utterance(&say(1, "What is $35 and $72?"));
        assert_eq!(closing("It is $107.", &plain), "It is $107.");
    }
}
