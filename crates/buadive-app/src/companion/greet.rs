//! The line above the box on Home. It goes by the clock, the day, the name and the last job. No AI is asked.
use super::*;
use buadive_core::activity::Task;
use chrono::{DateTime, Datelike, Local, Timelike, Weekday};

const USUAL: &str = "What can I do for you?";

/// The name the user gave here, or the one in "About me".
fn name_of(s: &CompanionState) -> String {
    let own = s.cfg_snapshot.call_me.trim();
    if own.is_empty() { name_in(&s.mem.mine.about) } else { own.to_owned() }
}

fn name_in(about: &str) -> String {
    let lower = about.to_lowercase();
    // Some letters change their length as small ones, and then the places do not fit.
    if lower.len() != about.len() { return String::new(); }
    ["my name is ", "call me ", "the user's name is "].iter().find_map(|start| lower.find(start).map(|at| at + start.len())).and_then(|at| about.get(at..))
        .and_then(|rest| rest.split(|c: char| !c.is_alphabetic() && c != '-' && c != '\'').next()).filter(|n| (2..=20).contains(&n.chars().count())).map(str::to_owned).unwrap_or_default()
}

/// All that fits now: what is special first, then what fits the hour.
fn choices(now: DateTime<Local>, last: Option<&Task>, today: usize) -> (Vec<&'static str>, Vec<&'static str>) {
    let (hour, day, month, weekday) = (now.hour(), now.day(), now.month(), now.weekday());
    let mut special = Vec::new();
    match (month, day) {
        (1, 1..=3) => special.extend(["Happy New Year{n}", "A new year{n}. What’s first?"]),
        (2, 29) => special.push("A bonus day{n}"),
        (5, 1) => special.push("Happy Workers’ Day{n}"),
        (12, 24..=26) => special.push("Happy holidays{n}"),
        (12, 31) => special.push("Last day of the year{n}"),
        (_, 1) => special.push("A new month{n}"),
        _ => {}
    }
    match last {
        None => special.push("Nice to meet you{n}"),
        Some(task) => {
            let ago = (now.with_timezone(&chrono::Utc) - task.at).num_minutes();
            if ago >= 3 * 24 * 60 { special.push("Good to see you again{n}"); }
            else if ago < 45 && task.ok == Some(true) && task.ms >= 60_000 { special.push("That one is done{n}. What’s next?"); }
            else if ago < 15 && task.ok == Some(false) { special.push("Shall we try that again{n}?"); }
            else if today >= 8 { special.push("You’re on a roll{n}"); }
        }
    }
    match weekday {
        Weekday::Mon if (5..12).contains(&hour) => special.push("New week{n}. What’s first?"),
        Weekday::Fri if (5..17).contains(&hour) => special.push("Happy Friday{n}"),
        Weekday::Fri if hour < 22 => special.push("Almost the weekend{n}"),
        Weekday::Sat if (7..22).contains(&hour) => special.push("Enjoy your weekend{n}"),
        Weekday::Sun if (17..22).contains(&hour) => special.push("Ready for tomorrow{n}?"),
        _ => {}
    }
    let usual = match hour {
        5..=6 => vec!["You’re up early{n}", "Early bird{n}", "A quiet start{n}"],
        7..=11 => vec!["Good morning{n}", "Ready when you are{n}", "What’s first today{n}?", "Let’s get going{n}"],
        12..=16 => vec!["Good afternoon{n}", "What’s next{n}?", "What can I take off your hands{n}?", "Back to it{n}"],
        17..=21 => vec!["Good evening{n}", "One more thing today{n}?", "Let’s finish something{n}", "I can do the boring part{n}"],
        _ => vec!["Still awake{n}?", "Night owl mode{n}", "Burning the midnight oil{n}?", "It’s late{n}. Let me do it"],
    };
    (special, usual)
}

/// It stays the same for an hour, so that it does not jump while it is read.
fn pick(now: DateTime<Local>, name: &str, last: Option<&Task>, today: usize) -> String {
    let (special, usual) = choices(now, last, today);
    let turn = (now.ordinal() * 24 + now.hour()) as usize;
    let words = if special.is_empty() || turn % 3 == 2 { usual[turn / 3 % usual.len()] } else { special[turn % special.len()] };
    words.replace("{n}", &if name.is_empty() { String::new() } else { format!(", {name}") })
}

pub(super) fn greeting(s: &CompanionState) -> String {
    // They are only written in English yet.
    if !s.cfg_snapshot.greetings || s.lang() != buadive_core::UiLanguage::English { return i18n::say(USUAL).to_string(); }
    let now = Local::now();
    let today = s.p.tasks.iter().filter(|t| t.ok == Some(true) && t.at.with_timezone(&Local).date_naive() == now.date_naive()).count();
    pick(now, &name_of(s), s.p.tasks.first(), today)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(month: u32, day: u32, hour: u32) -> DateTime<Local> { Local.with_ymd_and_hms(2027, month, day, hour, 30, 0).unwrap() }
    fn task(before: DateTime<Local>, minutes: i64, ok: bool, ms: u64) -> Task {
        Task { id: String::new(), at: (before - chrono::Duration::minutes(minutes)).with_timezone(&chrono::Utc), goal: String::new(), ok: Some(ok), ms, answer: String::new(), steps: Vec::new(), rules: Vec::new(), next: Vec::new(), how: Vec::new(), chat: String::new(), done: Vec::new() }
    }

    #[test]
    fn it_fits_the_hour_the_day_and_the_last_job() {
        let quiet = |now| task(now, 300, true, 1000);
        let all = |now: DateTime<Local>, last: &Task| { let (a, b) = choices(now, Some(last), 0); [a, b].concat().join("|") };
        let tuesday = |hour| at(6, 8, hour);
        for (hour, want) in [(5, "up early"), (9, "Good morning"), (14, "Good afternoon"), (19, "Good evening"), (23, "Still awake"), (2, "Still awake")] {
            let (special, usual) = choices(tuesday(hour), Some(&quiet(tuesday(hour))), 0);
            assert!(special.is_empty() && usual.join("|").contains(want), "{hour}");
        }
        for (now, want) in [(at(1, 2, 10), "Happy New Year"), (at(6, 11, 10), "Happy Friday"), (at(6, 7, 9), "New week"), (at(12, 25, 10), "holidays")] { assert!(all(now, &quiet(now)).contains(want), "{want}"); }
        let now = tuesday(10);
        assert!(all(now, &task(now, 5, true, 90_000)).contains("is done") && all(now, &task(now, 5, false, 900)).contains("try that again") && all(now, &task(now, 9000, true, 1)).contains("see you again"));
    }

    #[test]
    fn every_hour_of_a_year_has_a_whole_sentence() {
        for day in 0..365 { for hour in 0..24 {
            let Some(now) = Local.with_ymd_and_hms(2027, 1, 1, hour, 0, 0).single().map(|t| t + chrono::Duration::days(day)) else { continue };
            for name in ["", "Sam"] {
                let words = pick(now, name, None, 9);
                assert!(!words.contains('{') && (name.is_empty() || words.contains(", Sam")) && words.chars().count() <= 48, "{words}");
            }
        } }
    }

    #[test]
    fn the_name_comes_from_what_the_user_wrote() {
        assert_eq!(name_in("I like tea. My name is Sam, and I live here."), "Sam");
        assert_eq!(name_in("I like tea"), "");
    }
}
