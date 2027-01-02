//! Which chat a message belongs to. What is typed in a chat stays in it, old ones too, and only "New chat", or a
//! long silence before something is said aloud, begins another one.
use crate::activity::Task;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use std::collections::HashMap;

/// What a chat said before, for the AI that comes back to it: what was asked and what it answered.
pub type Said = Vec<(String, String)>;

const MOST: usize = 6;

#[derive(Default)]
struct Now {
    /// The open chat. `None` until the first message of a new one.
    chat: Option<String>,
    /// When the program began. What is older belongs to no open chat.
    began: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
    /// The next message is typed in the open chat.
    typed: bool,
    of: HashMap<String, String>,
    /// For the typed message with this number.
    back: Option<(u64, Said)>,
}

static NOW: Mutex<Option<Now>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Now) -> R) -> R { f(NOW.lock().get_or_insert_with(Now::default)) }

impl Now {
    fn of(&mut self, id: &str, at: DateTime<Utc>) -> String {
        if let Some(chat) = self.of.get(id) { return chat.clone(); }
        if self.began.is_some_and(|began| at < began) { return id.to_owned(); }
        if !self.typed && self.last.is_some_and(|last| at - last > Duration::hours(1)) { self.chat = None; }
        let chat = self.chat.get_or_insert_with(|| id.to_owned()).clone();
        (self.typed, self.last) = (false, Some(self.last.map_or(at, |last| last.max(at))));
        self.of.insert(id.to_owned(), chat.clone());
        chat
    }

    /// Typed in this chat. Returns whether the AI was in another one until now.
    fn go_to(&mut self, chat: Option<&str>) -> bool {
        self.typed = true;
        let Some(chat) = chat else { return false };
        let other = self.chat.as_deref() != Some(chat);
        self.chat = Some(chat.to_owned());
        other
    }
}

/// The program begins, so what is in the list now is from before.
pub fn begin() { with(|n| { n.began = Some(Utc::now()); }); }

/// "New chat": the next message begins one.
pub fn new_chat() { with(|n| { (n.chat, n.back, n.typed) = (None, None, false); }); }

/// The chat that is open now.
pub fn open() -> Option<String> { with(|n| n.chat.clone()) }

/// The chat of a task, which joins the open one when it is new.
pub fn of(task: &Task) -> String {
    if task.chat.is_empty() { with(|n| n.of(&task.id, task.at)) } else { task.chat.clone() }
}

/// The user types in this chat, or in the open one. What an old chat said goes along with message `session`.
pub fn typed_in(chat: Option<&str>, session: u64, said: impl FnOnce() -> Said) {
    if with(|n| n.go_to(chat)) {
        let said = said();
        with(|n| n.back = Some((session, said)));
    }
}

/// What was said before in the chat this message came back to.
pub fn take_back(session: Option<u64>) -> Option<Said> {
    with(|n| n.back.take_if(|(of, _)| Some(*of) == session)).map(|(_, said)| said).filter(|said| !said.is_empty())
}

/// The last messages of a chat, for the AI.
pub fn said_in<'a>(tasks: impl Iterator<Item = &'a Task>, chat: &str) -> Said {
    let cut = |text: &str, most: usize| -> String { if text.chars().count() > most { text.chars().take(most).chain(['…']).collect() } else { text.to_owned() } };
    let mut of: Vec<&Task> = tasks.filter(|t| t.chat() == chat).collect();
    of.sort_by_key(|t| t.at);
    let from = of.len().saturating_sub(MOST);
    let last = of.len().saturating_sub(1);
    of.iter().enumerate().skip(from).map(|(i, t)| (cut(t.goal.trim(), 300), cut(t.answer.trim(), if i == last { 1800 } else { 400 }))).collect()
}

#[test]
fn messages_stay_in_their_chat() {
    let at = |minutes: i64| Utc::now() + Duration::minutes(minutes);
    let mut now = Now { began: Some(at(-1)), ..Now::default() };
    assert_eq!(now.of("before", at(-50)), "before", "from before the program began");
    assert_eq!((now.of("a", at(0)), now.of("b", at(5))), ("a".into(), "a".into()), "one after the other");
    assert_eq!(now.of("c", at(200)), "c", "said after a long silence");
    now.go_to(None);
    assert_eq!(now.of("d", at(400)), "c", "typed in the chat that is open");
    assert!(now.go_to(Some("a")), "back to an old one");
    assert_eq!((now.of("e", at(700)), now.of("b", at(5))), ("a".into(), "a".into()));
    assert!(!now.go_to(Some("a")));
    now.chat = None;
    assert_eq!(now.of("f", at(701)), "f", "New chat");
}
