//! What was done, by request, kept on this computer so that it can be found, repeated and saved.
use crate::done::{delete_of, done_in, Done};
use crate::shortcuts::{read, steps_from, write, Step};
use crate::trace::{RunTrace, TraceEventKind};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub at: DateTime<Utc>,
    pub goal: String,
    /// `None` while it runs.
    pub ok: Option<bool>,
    pub ms: u64,
    pub answer: String,
    pub steps: Vec<Step>,
    /// The user's rules it kept to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// Everything that was done, for the timeline. `steps` ends where a shortcut needs the AI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<Done>,
    /// What could be done next. At most two.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next: Vec<String>,
    /// The first task of its chat. Empty for one of its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// The steps in plain words, to learn from. They are not kept here.
    #[serde(skip)]
    pub how: Vec<String>,
}

/// The title of the event that says which rule was used.
pub const USED_RULE: &str = "Used your rule";

impl Task {
    /// The chat it belongs to.
    pub fn chat(&self) -> &str { if self.chat.is_empty() { &self.id } else { &self.chat } }

    /// It ended with a question to the user, so it did not fail.
    pub fn asks(&self) -> bool { self.ok == Some(false) && self.answer.trim_end().ends_with('?') }

    /// It was stopped, and the answer says no more than that.
    pub fn only_stopped(&self) -> bool { self.ok == Some(false) && self.answer.trim().trim_end_matches('.').eq_ignore_ascii_case("cancelled by user") }

    /// The user only told a rule. It is in the memory, and there is no work to look back at.
    pub fn only_told_a_rule(&self) -> bool { !self.done.is_empty() && self.done.iter().all(|d| d.tool == "memory_save") }
}

const MOST: usize = 200;
const LONGEST: usize = 6000;

/// One session holds many requests. Each one is a task here.
pub fn tasks_of(run: &RunTrace) -> Vec<Task> {
    let starts: Vec<usize> = run.events.iter().enumerate()
        .filter(|(_, e)| e.kind == TraceEventKind::RunStarted).map(|(i, _)| i).collect();
    starts.iter().enumerate().map(|(n, &from)| {
        let last = n + 1 == starts.len();
        let part = &run.events[from..starts.get(n + 1).copied().unwrap_or(run.events.len())];
        let mut goal = part[0].content.trim_start_matches("Goal: ").trim().to_owned();
        let (mut ok, mut answer) = (None, String::new());
        for ev in part {
            match ev.kind {
                // Speech that went on: "open youtube" became "open youtube and play music".
                TraceEventKind::WordSteer => {
                    let full = ev.content.split(" | New:").next().unwrap_or("").trim_start_matches("Full: ").trim_matches('"');
                    let start: String = goal.chars().take(8).collect();
                    if full.len() > goal.len() && full.to_lowercase().starts_with(&start.to_lowercase()) {
                        goal = full.to_owned();
                    }
                }
                TraceEventKind::RunCompleted => {
                    // A lesson that ends with a small question has still been given.
                    let gave = ev.content.trim().lines().count() > 2;
                    (ok, answer) = (Some(ev.title != "Needs Input" || gave), ev.content.clone());
                }
                TraceEventKind::RunCancelled => (ok, answer) = (Some(false), ev.content.clone()),
                _ => {}
            }
        }
        if ok.is_none() {
            // An earlier request that never ended was stopped or replaced.
            ok = if last { run.success } else { Some(false) };
            if last { answer = run.summary.clone().unwrap_or_default(); }
        }
        let ms = (part.last().map_or(part[0].timestamp, |e| e.timestamp) - part[0].timestamp).num_milliseconds().max(0) as u64;
        let steps = steps_from(part, &goal, &answer);
        let rules = part.iter().filter(|e| e.title == USED_RULE).map(|e| e.content.clone()).collect();
        Task { id: format!("{}-{n}", run.run_id), at: part[0].timestamp, goal, ok, ms, answer: answer.chars().take(LONGEST).collect(), steps, rules, chat: String::new(), next: part.iter().filter(|e| e.title == crate::answer::NEXT).flat_map(|e| e.content.lines().map(str::to_owned)).collect(), how: crate::mine::steps_of(part), done: done_in(part) }
    }).collect()
}

static LIST: Mutex<Option<Vec<Task>>> = Mutex::new(None);
/// Deleted ones, which the newest run may still hold. They do not come back.
static GONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn file() -> PathBuf {
    crate::paths::config_root().join("BUADive-Computer").join("activity.json")
}

fn with<R>(f: impl FnOnce(&mut Vec<Task>) -> R) -> R {
    f(LIST.lock().get_or_insert_with(|| if cfg!(test) { Vec::new() } else { read(&file()).unwrap_or_default() }))
}

/// The newest first.
pub fn list() -> Vec<Task> {
    with(|l| l.iter().rev().cloned().collect())
}

/// Adds the finished tasks of a run. Returns whether anything is new.
pub fn keep(run: &RunTrace) -> bool {
    let done: Vec<Task> = tasks_of(run).into_iter().filter(|t| t.ok.is_some() && !t.goal.is_empty() && !t.only_told_a_rule()).collect();
    with(|l| {
        let before = l.len();
        let done: Vec<Task> = done.into_iter().filter(|task| !l.iter().any(|old| old.id == task.id) && !GONE.lock().contains(&task.id))
            .map(|mut task| { task.chat = crate::chats::of(&task); task }).collect();
        crate::mine::learn(&done, l);
        l.extend(done);
        let new = l.len() != before;
        if l.len() > MOST { for old in l.drain(..l.len() - MOST) { delete_of(&old.done); } }
        if new { save(l); }
        new
    })
}

pub fn remove(id: &str) {
    GONE.lock().push(id.to_owned());
    with(|l| { for old in l.iter().filter(|t| t.id == id) { delete_of(&old.done); } l.retain(|t| t.id != id); save(l); });
}

/// Deletes a whole chat.
pub fn remove_chat(chat: &str) {
    let ids: Vec<String> = with(|l| l.iter().filter(|t| t.chat() == chat).map(|t| t.id.clone()).collect());
    for id in ids { remove(&id); }
}

pub fn clear() {
    with(|l| { for old in l.iter() { delete_of(&old.done); } l.clear(); save(l); });
}

fn save(list: &[Task]) {
    if cfg!(test) { return; }
    if let Err(e) = write(&file(), &list) {
        tracing::warn!("Could not keep the activity list: {e}");
    }
}

#[test]
fn one_session_with_two_requests_gives_two_tasks() {
    use crate::trace::TraceEvent;
    let mut run = RunTrace::new("open notes", "p", "m", "low");
    let mut push = |kind, title: &str, text: &str| run.events.push(TraceEvent::new(1, kind, title, text));
    push(TraceEventKind::RunStarted, "Started", "Goal: open notes");
    push(TraceEventKind::RunCompleted, "Done", "Notes is open.");
    push(TraceEventKind::RunStarted, "Started", "Goal: play some");
    push(TraceEventKind::WordSteer, "", "Full: \"play some music\" | New: \"music\"");
    push(TraceEventKind::RunCompleted, "Needs Input", "Which song?");
    let tasks = tasks_of(&run);
    assert_eq!(tasks.iter().map(|t| (t.goal.as_str(), t.ok)).collect::<Vec<_>>(),
        [("open notes", Some(true)), ("play some music", Some(false))]);
    assert_eq!(tasks[0].answer, "Notes is open.");
    assert!(tasks[1].asks() && !tasks[0].asks());
}
