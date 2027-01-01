//! "Hey, remember this": things to come back to, kept in the user's own words. No AI is needed, and a
//! running job never notices.
use parking_lot::Mutex;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Later {
    Add(String),
    Show,
    /// Start the first one.
    Next,
    Clear,
    /// About the notes the user keeps, which have a place of their own.
    Kept(crate::kept::Ask),
    /// About what is remembered for every job.
    Mine(crate::mine::Ask),
    /// The first half of a rule. The user is asked for the rest.
    Half,
    /// "Undo", "yes" or "no" for the memory. It was taken in already.
    Heard,
}

const LEADS: &[&str] = &["hey", "ok", "okay", "oh", "so", "and", "also", "please", "wait", "uh", "um", "yes", "by the way"];
/// What follows is something to do later. "Remember that ..." and "remember my ..." are facts, which
/// the AI keeps in its own memory.
const OPENERS: &[&str] = &[
    "remember this", "remember to", "remember we need to", "remember we have to", "remember we should",
    "dont forget to", "do not forget to", "dont let me forget to", "add to my list", "add this to my list", "for later", "save this for later",
];
const SHOW: &[&str] = &[
    "what did i ask you to remember", "what did i tell you to remember", "what do you have for later",
    "what is on my list", "whats on my list", "show my list", "show me my list", "show my notes for later",
];
const NEXT: &[&str] = &["do the next one", "do the next thing on my list", "start the next one", "do what i asked you to remember", "do my list"];
const CLEAR: &[&str] = &["clear my list", "empty my list", "forget my list"];

/// Lowercase words without punctuation, and where each starts and ends in the text.
pub(crate) type Said = (String, usize, usize);

pub(crate) fn words(raw: &str) -> Vec<Said> {
    let mut out: Vec<Said> = Vec::new();
    let mut start = None;
    for (i, c) in raw.char_indices().chain([(raw.len(), ' ')]) {
        if c.is_alphanumeric() || (matches!(c, '\'' | '’') && start.is_some()) {
            start.get_or_insert(i);
        } else if let Some(from) = start.take() {
            out.push((raw[from..i].to_lowercase().replace(['\'', '’'], ""), from, i));
        }
    }
    out
}

/// The words after any "okay, please".
pub(crate) fn after_leads(all: &[Said]) -> usize {
    let mut at = 0;
    while let Some(lead) = LEADS.iter().find(|l| starts(&all[at..], l)) {
        at += lead.split(' ').count();
    }
    at
}

fn starts(words: &[Said], phrase: &str) -> bool {
    let count = phrase.split(' ').count();
    words.len() >= count && phrase.split(' ').zip(words).all(|(p, w)| p == w.0)
}

/// What a finished sentence asks for, or `None` if it is not about the list.
pub fn parse(raw: &str) -> Option<Later> {
    if crate::mine::hear(raw) { return Some(Later::Heard); }
    if let Some(ask) = crate::mine::other_half(raw) { return Some(Later::Mine(ask)); }
    if crate::mine::is_half(raw) {
        crate::mine::hold_half(raw);
        return Some(Later::Half);
    }
    if let Some(ask) = crate::kept::parse(raw) { return Some(Later::Kept(ask)); }
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    let whole = said.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
    let whole = whole.trim_end_matches(" please");
    if SHOW.contains(&whole) { return Some(Later::Show); }
    if NEXT.contains(&whole) { return Some(Later::Next); }
    if CLEAR.contains(&whole) { return Some(Later::Clear); }
    let opener = OPENERS.iter().filter(|o| starts(said, o)).max_by_key(|o| o.len());
    if let Some(ask) = crate::mine::parse(raw).filter(|ask| opener.is_none() || *ask == crate::mine::Ask::Job) { return Some(Later::Mine(ask)); }
    let opener = opener?;
    let rest = said.get(opener.split(' ').count()..)?;
    // "Remember this" alone does not say what.
    let from = rest.first()?.1;
    Some(Later::Add(raw[from..].trim().trim_end_matches('.').to_owned()))
}

/// Whether unfinished speech could still become one of these. Until that is settled it starts nothing.
pub fn may_become(raw: &str) -> bool {
    if crate::mine::half_is_waiting() || crate::kept::may_become(raw) || crate::mine::may_become(raw) { return true; }
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    if said.is_empty() {
        return false;
    }
    if OPENERS.iter().any(|o| starts(said, o)) {
        return true;
    }
    let whole = said.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
    // One common word such as "do" or "what" is not enough to hold back a request.
    (said.len() > 1 || ["remember", "dont"].contains(&whole.as_str()))
        && [OPENERS, SHOW, NEXT, CLEAR].into_iter().flatten().any(|p| p.starts_with(&whole))
}

static LOCK: Mutex<()> = Mutex::new(());
const MOST: usize = 50;

fn file() -> PathBuf {
    crate::paths::config_root().join("BUADive-Computer").join("later.json")
}

fn read(path: &Path) -> Vec<String> {
    std::fs::read(path).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
}

fn write(path: &Path, list: &[String]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Written beside the old list first, so a crash never leaves half a list.
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_vec_pretty(list)?)?;
    std::fs::rename(&new, path)
}

fn add_to(path: &Path, item: &str) -> std::io::Result<()> {
    let mut list = read(path);
    if !list.iter().any(|old| old.eq_ignore_ascii_case(item)) {
        list.push(item.to_owned());
    }
    if list.len() > MOST {
        return Err(std::io::Error::other("the list is full"));
    }
    write(path, &list)
}

fn take_first(path: &Path) -> Option<String> {
    let mut list = read(path);
    if list.is_empty() {
        return None;
    }
    let first = list.remove(0);
    write(path, &list).ok()?;
    Some(first)
}

pub fn list() -> Vec<String> {
    let _guard = LOCK.lock();
    read(&file())
}

/// Carries out a request and returns what to show, and a job to start if there is one.
pub fn carry_out(what: Later) -> (String, Option<String>) {
    let _guard = LOCK.lock();
    let path = file();
    match what {
        Later::Half => ("Go on. What should I do then?".into(), None),
        // These are carried out where they are shown.
        Later::Kept(_) | Later::Mine(_) | Later::Heard => (String::new(), None),
        Later::Add(item) => match add_to(&path, &item) {
            Ok(()) => (format!("Noted for later: {item}"), None),
            Err(e) => (format!("I could not note that: {e}"), None),
        },
        Later::Show => (describe(&read(&path)), None),
        Later::Next => match take_first(&path) {
            Some(item) => (String::new(), Some(item)),
            None => ("There is nothing on your list.".into(), None),
        },
        Later::Clear => match write(&path, &[]) {
            Ok(()) => ("Your list is empty now.".into(), None),
            Err(e) => (format!("I could not empty the list: {e}"), None),
        },
    }
}

pub fn describe(list: &[String]) -> String {
    if list.is_empty() {
        return "There is nothing on your list.".into();
    }
    let mut out = String::from("For later:");
    for (i, item) in list.iter().enumerate().take(6) {
        out += &format!("\n{}. {item}", i + 1);
    }
    if list.len() > 6 {
        out += &format!("\nand {} more", list.len() - 6);
    }
    out + "\nSay \"do the next one\" to start."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_to_do_later_are_kept_word_for_word() {
        for (said, kept) in [
            ("Hey, remember this: the Save button is too small.", "the Save button is too small"),
            ("Okay, don't forget to call the Library", "call the Library"),
            ("Remember to fix the header, then the footer", "fix the header, then the footer"),
        ] {
            assert_eq!(parse(said), Some(Later::Add(kept.into())), "{said}");
            assert!(may_become(said));
        }
        assert_eq!(parse("note this down, blue is nicer"), Some(Later::Kept(crate::kept::Ask::Add("blue is nicer".into()))));
        assert_eq!(parse("What's on my list?"), Some(Later::Show));
        assert_eq!(parse("Okay, do the next one please"), Some(Later::Next));
        assert_eq!(parse("Clear my list."), Some(Later::Clear));
    }

    #[test]
    fn facts_and_ordinary_requests_go_to_the_ai() {
        for said in ["", "Remember this", "Remember my address", "Do you remember this?",
            "Open the list", "What is this", "Don't close the window", "Take a screenshot", "Do the dishes video"] {
            assert_eq!(parse(said), None, "{said}");
        }
        for said in ["", "open", "what", "do", "what is this", "take a screenshot", "don't close"] {
            assert!(!may_become(said), "{said}");
        }
        for said in ["remember", "remember that", "hey remember", "don't forget", "remember to", "what's on my"] {
            assert!(may_become(said), "{said}");
        }
    }

    #[test]
    fn the_list_survives_and_gives_the_oldest_first() {
        let dir = std::env::temp_dir().join(format!("buadive-later-{}", uuid::Uuid::new_v4()));
        let path = dir.join("later.json");
        assert!(take_first(&path).is_none());
        for item in ["first", "second", "First"] {
            add_to(&path, item).unwrap();
        }
        assert_eq!(read(&path), ["first", "second"]);
        assert!(describe(&read(&path)).contains("2. second"));
        assert_eq!(take_first(&path).as_deref(), Some("first"));
        assert_eq!(read(&path), ["second"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
