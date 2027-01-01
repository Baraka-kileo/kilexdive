//! Notes the user keeps, and the times they want to be reminded. Everything here works without an AI.
use crate::later::{after_leads, words, Said};
use crate::shortcuts::{read, write};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, Timelike, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub at: DateTime<Utc>,
    /// The words, as they were said or as the answer was written.
    pub text: String,
    /// The window it came from. Empty if the user only said it.
    #[serde(default)]
    pub from: String,
    /// Which paper it is on.
    #[serde(default)]
    pub color: u8,
    /// Lines that were ticked off.
    #[serde(default)]
    pub done: Vec<usize>,
    #[serde(default)]
    pub remind: Option<DateTime<Utc>>,
    /// Its reminder was answered with "Done". It is still on the page with all notes.
    #[serde(default)]
    pub over: bool,
}

/// What a sentence about notes asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Add(String),
    /// What to say, and when. Without a time it is only a note.
    Remind(String, Option<DateTime<Local>>),
    /// Keep the answer on the screen.
    Keep,
    /// Keep it, and leave it in view.
    Pin,
    Find(String),
    Show,
}

pub const COLORS: u8 = 5;
const MOST: usize = 500;
const LONGEST: usize = 4000;
/// A day without a time means this hour.
const MORNING: u32 = 9;

const ADD: &[&str] = &["note that", "note down", "note down that", "note this", "note this down", "make a note", "make a note that", "make a note to",
    "take a note", "take a note that", "take note", "take note that"];
const KEEP: &[&str] = &["keep this", "keep that", "keep this answer", "keep the answer", "keep this note"];
/// These may also be meant for the program in front, so they only count while an answer is on the screen.
const KEEP_SHOWN: &[&str] = &["keep it", "save this", "save it", "save that", "save this answer", "save the answer"];
const PIN_SHOWN: &[&str] = &["pin this", "pin it", "pin that", "pin this answer", "pin the answer"];
const SHOW: &[&str] = &["show my notes", "show me my notes", "open my notes", "show all my notes", "show notes", "what are my notes"];
const FIND: &[&str] = &["what did i note about", "what did i write about", "what did i note down about", "what are my notes about", "what do my notes say about",
    "find my note about", "find my notes about", "find the note about", "show my note about", "show my notes about", "show me my note about", "show me my notes about"];
const REMIND: &[&str] = &["remind me", "set a reminder", "set reminder"];

static SHOWN: AtomicBool = AtomicBool::new(false);

/// Tells whether an answer is on the screen now, so that "save this" means the answer.
pub fn answer_is_shown(on: bool) {
    SHOWN.store(on, Ordering::Relaxed);
}

fn starts(said: &[Said], phrase: &str) -> bool {
    let count = phrase.split(' ').count();
    said.len() >= count && phrase.split(' ').zip(said).all(|(p, w)| p == w.0)
}

fn join(said: &[Said]) -> String {
    said.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ")
}

/// What is left of the sentence from one word to another, as the user said it.
fn cut(raw: &str, said: &[Said]) -> String {
    let (Some(first), Some(last)) = (said.first(), said.last()) else { return String::new() };
    raw[first.1..last.2].trim().to_owned()
}

/// What a finished sentence asks for, or `None` if it is not about notes.
pub fn parse(raw: &str) -> Option<Ask> {
    parse_at(raw, Local::now(), SHOWN.load(Ordering::Relaxed))
}

fn parse_at(raw: &str, now: DateTime<Local>, shown: bool) -> Option<Ask> {
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    let whole = join(said);
    let whole = whole.trim_end_matches(" please");
    if KEEP.contains(&whole) || shown && KEEP_SHOWN.contains(&whole) { return Some(Ask::Keep); }
    if shown && PIN_SHOWN.contains(&whole) { return Some(Ask::Pin); }
    if SHOW.contains(&whole) { return Some(Ask::Show); }
    if let Some(start) = FIND.iter().find(|f| starts(said, f)) {
        let about = cut(raw, &said[start.split(' ').count()..]);
        return (!about.is_empty()).then_some(Ask::Find(about));
    }
    if let Some(start) = REMIND.iter().find(|f| starts(said, f)) {
        let (what, when) = split_time(&said[start.split(' ').count()..], now);
        let what = cut(raw, what);
        return (!what.is_empty()).then_some(Ask::Remind(what, when));
    }
    // "Note: call Sam". Without the mark it may be the name of a program.
    let marked = said.first().is_some_and(|w| w.0 == "note" && raw[w.2..].trim_start().starts_with([':', ',', '-']));
    let longest = ADD.iter().filter(|a| starts(said, a)).map(|a| a.split(' ').count()).max();
    let rest = &said[longest.or(marked.then_some(1))?..];
    if rest.first().is_some_and(|w| w.0 == "remind") {
        return parse_at(&raw[rest[0].1..], now, shown);
    }
    let text = raw[rest.first()?.1..].trim().trim_end_matches('.').to_owned();
    (!text.is_empty()).then_some(Ask::Add(text))
}

/// Whether unfinished speech could still become one of these.
pub fn may_become(raw: &str) -> bool {
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    if said.is_empty() { return false; }
    if [ADD, REMIND, FIND].into_iter().flatten().any(|o| starts(said, o)) || said[0].0 == "note" { return true; }
    let whole = join(said);
    let shown = SHOWN.load(Ordering::Relaxed);
    (said.len() > 1 || whole == "remind")
        && ([ADD, REMIND, FIND, KEEP, SHOW].into_iter().flatten().any(|p| p.starts_with(&whole))
            || shown && [KEEP_SHOWN, PIN_SHOWN].into_iter().flatten().any(|p| p.starts_with(&whole)))
}

/// One part of a time: a day, an hour, or a while from now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Piece {
    Wait(Duration),
    Day(i64),
    Weekday(u32),
    /// The morning, afternoon, evening or night, as its usual hour.
    Part(u32),
    /// The hour, the minute, and whether the half of the day is known.
    Clock(u32, u32, bool),
}

fn number(word: &str) -> Option<i64> {
    const NAMES: [&str; 13] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    match word {
        "a" | "an" => Some(1),
        "fifteen" => Some(15),
        "twenty" => Some(20),
        "thirty" => Some(30),
        "forty" => Some(40),
        _ => NAMES.iter().position(|n| *n == word).map(|n| n as i64).or_else(|| word.parse().ok().filter(|n| (0..1000).contains(n))),
    }
}

/// An hour, with its minutes and "am" or "pm", and how many words that took.
fn clock(said: &[Said]) -> Option<(usize, Piece)> {
    let first = said.first()?.0.as_str();
    match first {
        "noon" | "midday" => return Some((1, Piece::Clock(12, 0, true))),
        "midnight" => return Some((1, Piece::Clock(0, 0, true))),
        _ => {}
    }
    let half_of = |w: &str| match w { "am" => Some(false), "pm" => Some(true), _ => None };
    let (digits, mut half) = match first.strip_suffix("am").map(|d| (d, false)).or_else(|| first.strip_suffix("pm").map(|d| (d, true))) {
        Some((digits, late)) => (digits, Some(late)),
        None => (first, None),
    };
    let hour = number(digits)?;
    let (mut used, mut minute) = (1, 0);
    if half.is_none() && let Some(next) = said.get(1) {
        let (digits, late) = match next.0.strip_suffix("am").map(|d| (d, false)).or_else(|| next.0.strip_suffix("pm").map(|d| (d, true))) {
            Some((digits, late)) => (digits, Some(late)),
            None => (next.0.as_str(), None),
        };
        if let Some(m) = Some(digits).filter(|d| d.len() == 2).and_then(|d| d.parse::<i64>().ok()).or_else(|| number(digits).filter(|m| *m >= 10)).filter(|m| *m < 60) {
            (minute, half, used) = (m, late, 2);
        }
    }
    if half.is_none() && let Some(late) = said.get(used).and_then(|w| half_of(&w.0)) {
        (half, used) = (Some(late), used + 1);
    } else if half.is_none() && let (Some(a), Some(b)) = (said.get(used), said.get(used + 1)) && b.0 == "m" && matches!(a.0.as_str(), "a" | "p") {
        (half, used) = (Some(a.0 == "p"), used + 2);
    }
    if said.get(used).is_some_and(|w| w.0 == "oclock") { used += 1; }
    let hour = match half {
        Some(late) if (1..=12).contains(&hour) => hour % 12 + if late { 12 } else { 0 },
        None if (0..24).contains(&hour) => hour,
        _ => return None,
    };
    Some((used, Piece::Clock(hour as u32, minute as u32, half.is_some() || hour > 12 || hour == 0)))
}

/// The part of a time that begins here, and how many words it has.
fn piece(said: &[Said]) -> Option<(usize, Piece)> {
    const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let word = |i: usize| said.get(i).map_or("", |w| w.0.as_str());
    let weekday = |i: usize| DAYS.iter().position(|d| *d == word(i)).map(|d| Piece::Weekday(d as u32));
    let part = |w: &str| match w { "morning" => Some(MORNING), "afternoon" => Some(15), "evening" => Some(19), "night" => Some(20), _ => None };
    match word(0) {
        "in" if word(1) == "the" => return part(word(2)).map(|h| (3, Piece::Part(h))),
        "in" if word(1) == "half" && word(2) == "an" && word(3) == "hour" => return Some((4, Piece::Wait(Duration::minutes(30)))),
        "in" => {
            let count = number(word(1))?;
            let wait = match word(2).trim_end_matches('s') {
                "minute" | "min" => Duration::minutes(count),
                "hour" => Duration::hours(count),
                "day" => return Some((3, Piece::Day(count))),
                "week" => return Some((3, Piece::Day(count * 7))),
                _ => return None,
            };
            return Some((3, Piece::Wait(wait)));
        }
        "today" => return Some((1, Piece::Day(0))),
        "tonight" => return Some((1, Piece::Part(20))),
        "tomorrow" => return Some((1, Piece::Day(1))),
        "at" => return clock(&said[1..]).map(|(n, p)| (n + 1, p)),
        "on" | "next" | "this" => return weekday(1).map(|d| (2, d)).or_else(|| (word(0) == "this").then(|| part(word(1))).flatten().map(|h| (2, Piece::Part(h)))),
        "morning" | "afternoon" | "evening" | "night" => return part(word(0)).map(|h| (1, Piece::Part(h))),
        _ => {}
    }
    weekday(0).map(|d| (1, d))
}

/// All parts of a time that follow each other from here.
fn pieces(said: &[Said]) -> (usize, Vec<Piece>) {
    let (mut used, mut found) = (0, Vec::new());
    while let Some((n, p)) = piece(&said[used..]) {
        used += n;
        found.push(p);
    }
    (used, found)
}

/// What to remind of, and when. The time may come first or last.
fn split_time(said: &[Said], now: DateTime<Local>) -> (&[Said], Option<DateTime<Local>>) {
    let trim = |mut what: &[Said]| -> usize {
        let before = what.len();
        while what.first().is_some_and(|w| matches!(w.0.as_str(), "to" | "that" | "about" | "for" | "of")) { what = &what[1..]; }
        before - what.len()
    };
    let (used, found) = pieces(said);
    if used > 0 && used < said.len() {
        let rest = &said[used..];
        return (&rest[trim(rest)..], moment(&found, now));
    }
    for at in 1..said.len() {
        let (used, found) = pieces(&said[at..]);
        if used > 0 && at + used == said.len() {
            let what = &said[..at];
            return (&what[trim(what)..], moment(&found, now));
        }
    }
    (&said[trim(said)..], None)
}

fn on(day: NaiveDate, hour: u32, minute: u32) -> Option<DateTime<Local>> {
    day.and_time(NaiveTime::from_hms_opt(hour, minute, 0)?).and_local_timezone(Local).earliest()
}

/// The next time that fits all parts. It is never in the past.
fn moment(found: &[Piece], now: DateTime<Local>) -> Option<DateTime<Local>> {
    if let Some(wait) = found.iter().find_map(|p| if let Piece::Wait(w) = p { Some(*w) } else { None }) {
        return Some(now + wait);
    }
    let today = now.date_naive();
    let ahead = found.iter().find_map(|p| match p {
        Piece::Day(days) => Some(*days),
        Piece::Weekday(day) => Some((i64::from(*day) - i64::from(today.weekday().num_days_from_monday())).rem_euclid(7)),
        _ => None,
    });
    let weekly = found.iter().any(|p| matches!(p, Piece::Weekday(_)));
    // "Tomorrow morning at 8" has two hours, and the exact one counts.
    let part = found.iter().find_map(|p| if let Piece::Part(h) = p { Some(*h) } else { None });
    let clock = found.iter().find_map(|p| if let Piece::Clock(h, m, sure) = p { Some((*h, *m, *sure)) } else { None }).or(part.map(|h| (h, 0, true)));
    let late = part.is_some_and(|h| h > 12);
    let day = today + Duration::days(ahead.unwrap_or(0));
    let Some((mut hour, minute, sure)) = clock else {
        if ahead == Some(0) && !weekly { return Some(now + Duration::hours(1)); }
        return on(day, MORNING, 0).filter(|at| *at > now).or_else(|| on(day + Duration::days(7), MORNING, 0));
    };
    // "At 5" is rarely five in the morning, and "at 8 in the evening" never is eight in the morning.
    if !sure && hour < 12 && (hour < 7 || late) { hour += 12; }
    if let Some(at) = on(day, hour, minute).filter(|at| *at > now) { return Some(at); }
    if !sure && hour < 12 && let Some(at) = on(day, hour + 12, minute).filter(|at| *at > now) { return Some(at); }
    on(day + Duration::days(if weekly { 7 } else { 1 }), hour, minute)
}

/// "Today, 17:00", "Friday, 9:00" or "12 March, 9:00".
pub fn day_and_time(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let days = (at.date_naive() - now.date_naive()).num_days();
    let day = match days {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        -1 => "Yesterday".to_owned(),
        2..=6 | -6..=-2 => at.format("%A").to_string(),
        _ => at.format("%-d %B").to_string(),
    };
    format!("{day}, {}:{:02}", at.hour(), at.minute())
}

static LIST: Mutex<Option<Vec<Note>>> = Mutex::new(None);
static VERSION: AtomicU64 = AtomicU64::new(0);

/// Another number after every change.
pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

fn file() -> PathBuf {
    crate::paths::config_root().join("BUADive-Computer").join("kept-notes.json")
}

/// Changes the list and saves it. If it cannot be saved, nothing is changed.
fn change<R>(f: impl FnOnce(&mut Vec<Note>) -> R) -> std::io::Result<R> {
    let mut guard = LIST.lock();
    let old = guard.get_or_insert_with(load);
    let mut new = old.clone();
    let out = f(&mut new);
    if new != *old {
        if !cfg!(test) { write(&file(), &new)?; }
        *old = new;
        VERSION.fetch_add(1, Ordering::Relaxed);
    }
    Ok(out)
}

fn load() -> Vec<Note> {
    if cfg!(test) { return Vec::new(); }
    let path = file();
    read(&path).unwrap_or_else(|| {
        // A file that cannot be read is put aside, never written over.
        if path.exists() {
            tracing::warn!("The kept notes could not be read, so that file was put aside");
            let _ = std::fs::rename(&path, path.with_extension(format!("broken-{}", Utc::now().timestamp())));
        }
        Vec::new()
    })
}

/// The newest first.
pub fn list() -> Vec<Note> {
    LIST.lock().get_or_insert_with(load).iter().rev().cloned().collect()
}

/// Keeps a note and returns it. The same words are kept only once, and come to the front again.
pub fn add(text: &str, from: &str, remind: Option<DateTime<Utc>>) -> std::io::Result<Note> {
    let text: String = text.trim().chars().take(LONGEST).collect();
    if text.is_empty() { return Err(std::io::Error::other("there is nothing to keep")); }
    change(|l| {
        let old = l.iter().position(|n| n.text == text).map(|at| l.remove(at));
        if old.is_none() && l.len() >= MOST { return Err(std::io::Error::other("there are too many notes, so delete some first")); }
        let color = old.as_ref().map_or_else(|| l.last().map_or(0, |n| (n.color + 1) % COLORS), |n| n.color);
        let note = Note {
            id: old.as_ref().map_or_else(|| uuid::Uuid::new_v4().to_string(), |n| n.id.clone()), at: Utc::now(), text, from: from.trim().to_owned(), color,
            done: old.as_ref().map(|n| n.done.clone()).unwrap_or_default(), remind: remind.or(old.and_then(|n| n.remind)), over: false,
        };
        l.push(note.clone());
        Ok(note)
    })?
}

pub fn remove(id: &str) -> std::io::Result<()> {
    change(|l| l.retain(|n| n.id != id))
}

/// Ticks a line off, or takes the tick away.
pub fn tick(id: &str, line: usize) -> std::io::Result<()> {
    change(|l| {
        let Some(note) = l.iter_mut().find(|n| n.id == id) else { return };
        match note.done.iter().position(|d| *d == line) {
            Some(at) => { note.done.remove(at); }
            None => note.done.push(line),
        }
    })
}

/// Sets when to be reminded, or never.
pub fn set_reminder(id: &str, at: Option<DateTime<Utc>>) -> std::io::Result<()> {
    change(|l| if let Some(note) = l.iter_mut().find(|n| n.id == id) { (note.remind, note.over) = (at, false) })
}

/// The reminder was heard, and the note has done its work.
pub fn finish(id: &str) -> std::io::Result<()> {
    change(|l| if let Some(note) = l.iter_mut().find(|n| n.id == id) { (note.remind, note.over) = (None, true) })
}

/// The note whose time has come, the one that waited longest first. It stays due until it is answered,
/// so a computer that was off at that time still reminds.
pub fn due(now: DateTime<Utc>) -> Option<Note> {
    list().into_iter().filter(|n| n.remind.is_some_and(|at| at <= now)).min_by_key(|n| n.remind)
}

/// The notes that have most of these words, the newest first among equals.
pub fn find(about: &str) -> Vec<Note> {
    find_in(list(), about)
}

fn find_in(list: Vec<Note>, about: &str) -> Vec<Note> {
    const USUAL: &[&str] = &["the", "and", "for", "about", "my", "a", "an", "of", "to", "in", "on", "is", "it", "that", "this"];
    let asked: Vec<String> = words(about).into_iter().map(|w| w.0).filter(|w| !USUAL.contains(&w.as_str())).collect();
    let score = |n: &Note| {
        let has = words(&format!("{} {}", n.text, n.from));
        // "fridges" finds "fridge".
        asked.iter().filter(|a| has.iter().any(|w| w.0 == **a || a.chars().count() > 3 && (w.0.starts_with(a.as_str()) || w.0.chars().count() > 3 && a.starts_with(w.0.as_str())))).count()
    };
    let mut found: Vec<(usize, Note)> = list.into_iter().map(|n| (score(&n), n)).filter(|f| f.0 > 0).collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let best = found.first().map_or(0, |f| f.0);
    found.into_iter().take_while(|f| f.0 == best).map(|f| f.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Wednesday, ten past two in the afternoon.
    fn now() -> DateTime<Local> {
        on(NaiveDate::from_ymd_opt(2027, 1, 6).unwrap(), 14, 10).unwrap()
    }

    #[test]
    fn a_reminder_has_its_words_and_its_time() {
        for (said, what, when) in [
            ("Remind me Friday at 9 to call Sam about the fridge", "call Sam about the fridge", "Friday, 9:00"),
            ("Remind me to call Sam on Friday", "call Sam", "Friday, 9:00"),
            ("remind me to call Sam tomorrow at 5.", "call Sam", "Tomorrow, 17:00"),
            ("Please remind me in 20 minutes to check the oven", "check the oven", "Today, 14:30"),
            ("remind me in half an hour to stretch", "stretch", "Today, 14:40"),
            ("remind me to pay the fee at 9:30 pm", "pay the fee", "Today, 21:30"),
            ("remind me at 9 to lock the door", "lock the door", "Today, 21:00"),
            ("remind me at 1 pm to eat", "eat", "Tomorrow, 13:00"),
            ("remind me tomorrow morning to buy 20 cups", "buy 20 cups", "Tomorrow, 9:00"),
            ("remind me tomorrow morning at 8 to run", "run", "Tomorrow, 8:00"),
            ("remind me tonight about the match", "the match", "Today, 20:00"),
            ("remind me at 8 in the evening to call home", "call home", "Today, 20:00"),
            ("remind me Wednesday at 10 am to sign", "sign", "13 January, 10:00"),
            ("Note: remind me Friday to call Sam", "call Sam", "Friday, 9:00"),
        ] {
            let Some(Ask::Remind(text, Some(at))) = parse_at(said, now(), false) else { panic!("{said}: {:?}", parse_at(said, now(), false)) };
            assert_eq!((text.as_str(), day_and_time(at, now()).as_str()), (what, when), "{said}");
            assert!(at > now() && may_become(said), "{said}");
        }
        assert_eq!(parse_at("Remind me to call Sam", now(), false), Some(Ask::Remind("call Sam".into(), None)));
    }

    #[test]
    fn notes_keep_the_exact_words() {
        for (said, kept) in [
            ("Note: call Sam, then Ana.", "call Sam, then Ana"),
            ("Take a note, blue is nicer", "blue is nicer"),
            ("Note down the code is 4471", "the code is 4471"),
            ("okay make a note that the market closes at 21:00", "the market closes at 21:00"),
        ] {
            assert_eq!(parse_at(said, now(), false), Some(Ask::Add(kept.into())), "{said}");
        }
        assert_eq!(parse_at("What did I note about Sam?", now(), false), Some(Ask::Find("Sam".into())));
        assert_eq!(parse_at("show my notes please", now(), false), Some(Ask::Show));
        assert_eq!(parse_at("Keep this.", now(), false), Some(Ask::Keep));
    }

    #[test]
    fn save_and_pin_mean_the_answer_only_while_there_is_one() {
        for said in ["save this", "Pin this", "save it", "keep it"] {
            assert_eq!(parse_at(said, now(), false), None, "{said}");
            assert!(matches!(parse_at(said, now(), true), Some(Ask::Keep | Ask::Pin)), "{said}");
        }
        for said in ["", "note", "Note taking app", "open my notes folder", "pin this tab", "save this file as plan", "keep this window open", "remind me", "take a note", "open Notepad"] {
            assert_eq!(parse_at(said, now(), true), None, "{said}");
        }
        for said in ["open", "keep", "take a screenshot", "what", "show", "pin"] {
            assert!(!may_become(said), "{said}");
        }
    }

    #[test]
    fn notes_are_kept_found_ticked_and_become_due() {
        let sam = add("Call Sam about the fridge", "", Some(Utc::now() - Duration::minutes(1))).unwrap();
        let price = add("Mango: $4.20\nOrange: $3.50", "Juice prices", None).unwrap();
        assert_ne!(sam.color, price.color);
        assert_eq!(find("Sam").iter().map(|n| &n.id).collect::<Vec<_>>(), [&sam.id]);
        assert_eq!(find("the juice").first().map(|n| &n.id), Some(&price.id));
        assert!(find("train").is_empty() && find("the").is_empty());
        assert_eq!(due(Utc::now()).map(|n| n.id), Some(sam.id.clone()));
        set_reminder(&sam.id, Some(Utc::now() + Duration::hours(1))).unwrap();
        assert!(due(Utc::now()).is_none() && due(Utc::now() + Duration::hours(2)).is_some());
        finish(&sam.id).unwrap();
        assert!(due(Utc::now() + Duration::hours(2)).is_none() && list().iter().any(|n| n.over), "done, but still kept");
        tick(&price.id, 1).unwrap();
        assert_eq!(list()[0].done, [1]);
        tick(&price.id, 1).unwrap();
        assert!(list()[0].done.is_empty());
        assert_eq!(add("Call Sam about the fridge", "", None).unwrap().id, sam.id, "the same words stay one note");
        assert_eq!(list().len(), 2);
        remove(&sam.id).unwrap();
        remove(&price.id).unwrap();
        assert!(list().is_empty() && add("  ", "", None).is_err());
    }

    #[test]
    fn finding_one_note_among_many_is_quick() {
        let note = |i: usize| Note { id: i.to_string(), at: Utc::now(), text: format!("number {i} mango price market school train report budget garden travel coffee"), from: String::new(), color: 0, done: vec![], remind: None, over: false };
        let mut all: Vec<Note> = (0..MOST).map(note).collect();
        all[300].text += " call sam about the fridge";
        let start = std::time::Instant::now();
        let found = find_in(all, "sam fridge");
        let took = start.elapsed();
        println!("{MOST} notes were searched in {took:?}");
        assert_eq!(found.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["300"]);
        assert!(took < std::time::Duration::from_millis(if cfg!(debug_assertions) { 400 } else { 40 }), "{took:?}");
    }
}
