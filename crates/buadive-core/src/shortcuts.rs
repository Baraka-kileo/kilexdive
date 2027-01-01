//! A job that worked, saved to be done again by saying its name. The same steps run without the AI.
//! Items are kept by name, never by place, and only words from the user's own request are typed again.
use crate::trace::{TraceEvent, TraceEventKind};
use chrono::{DateTime, Datelike, Local, Timelike};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Something on the screen, found again by what it is called.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub role: String,
    /// Which one it was of those with this name, and how many there were.
    #[serde(default)]
    pub nth: usize,
    #[serde(default)]
    pub of: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub tool: String,
    pub args: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<Item>,
    /// The program it was done in. Keys and words never go to another one.
    #[serde(default)]
    pub app: String,
    /// The AI does this step and all that follow, because they are new every time.
    #[serde(default)]
    pub ai: bool,
}

/// At this time, on the days whose bit is set. Monday is bit 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub hour: u8,
    pub minute: u8,
    pub days: u8,
}

pub const EVERY_DAY: u8 = 0b111_1111;
pub const WORKDAYS: u8 = 0b001_1111;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub name: String,
    /// Other ways to say it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// The request in the user's own words, for the AI if it has to take over.
    pub goal: String,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub plan: Option<Plan>,
    /// The day it last started by itself.
    #[serde(default)]
    pub last_day: String,
    /// How long it took last time.
    #[serde(default)]
    pub took_ms: u64,
}

impl Shortcut {
    /// Every way to say it.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.also.iter().map(String::as_str))
    }

    pub fn needs_ai(&self) -> bool {
        self.steps.is_empty() || self.steps.iter().any(|s| s.ai)
    }

    /// Whether it should start by itself now. A computer that was off at the time does not catch up.
    pub fn is_due(&self, now: DateTime<Local>) -> bool {
        const LATE: u32 = 10;
        let Some(plan) = self.plan else { return false };
        let at = u32::from(plan.hour) * 60 + u32::from(plan.minute);
        let minute = now.hour() * 60 + now.minute();
        plan.days & (1 << now.weekday().num_days_from_monday()) != 0
            && (at..at + LATE).contains(&minute)
            && self.last_day != day(now)
    }
}

fn day(at: DateTime<Local>) -> String {
    at.format("%Y-%m-%d").to_string()
}

/// Lowercase words without punctuation, in any language.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’'))
        .map(|w| w.to_lowercase().replace(['\'', '’'], ""))
        .filter(|w| !w.is_empty())
        .collect()
}

const LEADS: &[&str] = &["hey", "ok", "okay", "please", "now", "so", "and", "then"];
const STARTS: &[&str] = &["run", "start", "do", "play", "launch"];
const ENDS: &[&str] = &["please", "now", "again", "shortcut"];

/// The words of a request without "okay, please run my".
fn bare(all: &[String]) -> &[String] {
    let mut at = 0;
    while at < all.len() && LEADS.contains(&all[at].as_str()) { at += 1; }
    if at < all.len() && STARTS.contains(&all[at].as_str()) {
        at += 1;
        while at < all.len() && ["my", "the", "shortcut"].contains(&all[at].as_str()) { at += 1; }
    }
    &all[at..]
}

fn called(list: &[Shortcut], said: &str) -> Option<usize> {
    let all = words(said);
    let mut end = all.len();
    loop {
        let part = &all[..end];
        for given in [part, bare(part)] {
            if let Some(found) = (!given.is_empty()).then(|| list.iter().position(|s| s.names().any(|n| words(n) == given))).flatten() {
                return Some(found);
            }
        }
        if end == 0 || !ENDS.contains(&all[end - 1].as_str()) { return None; }
        end -= 1;
    }
}

fn could_be(list: &[Shortcut], said: &str) -> bool {
    let all = words(said);
    let begins = |given: &[String]| !given.is_empty() && list.iter().flat_map(|s| s.names()).any(|name| {
        let name = words(name);
        // The last word may still grow: "mor" is on its way to "morning".
        let (last, whole) = given.split_last().unwrap();
        given.len() <= name.len() && name[..whole.len()] == *whole && name[whole.len()].starts_with(last.as_str())
    });
    begins(&all) || begins(bare(&all))
}

/// What a step did on the screen, if it can be done again without the AI. `None` leaves it out.
fn step_of(tool: &str, raw: &Value, goal: &[String]) -> Option<Step> {
    let item: Option<Item> = raw.get("on").and_then(|v| serde_json::from_value(v.clone()).ok());
    let app = raw.get("in_app").and_then(Value::as_str).unwrap_or("").to_owned();
    let keep = |names: &[&str]| {
        let kept = names.iter().filter_map(|n| raw.get(*n).filter(|v| !v.is_null()).map(|v| (n.to_string(), v.clone())));
        Value::Object(kept.collect())
    };
    let step = |args: Value, item: Option<Item>| Some(Step { tool: tool.to_owned(), args, item, app: app.clone(), ai: false });
    let new = || Some(Step { tool: "ai".into(), args: json!({}), item: None, app: String::new(), ai: true });
    match tool {
        // Looking, pointing and noting change nothing.
        "screenshot" | "wait" | "watch_dom" | "done" | "note" | "draw" | "highlight" | "annotate_screen"
        | "clear_annotations" | "show_numbers" | "hide_numbers" | "memory_save" | "memory_search" | "memory_read"
        | "list_apps" | "list_files" | "list_windows" | "app_control" => None,
        "inspect" if raw.get("text").and_then(Value::as_bool) != Some(true) => None,
        "open_url" => step(keep(&["url", "new_tab", "incognito", "place"]), None),
        "open_app" => step(keep(&["app", "args", "place"]), None),
        "open_path" => step(keep(&["path"]), None),
        "switch_tab" => step(keep(&["target", "query", "title", "fallback_url", "fallback_app"]), None),
        "hotkey" => step(keep(&["keys"]), None),
        "scroll" => step(keep(&["direction", "amount"]), None),
        // "turn" is how a switch was left, so that doing it again never turns it back.
        "click" if item.is_some() && raw.get("right").and_then(Value::as_bool) != Some(true) => step(keep(&["double", "turn"]), item),
        "click" | "select" if item.is_some() => step(keep(&["double", "right"]), item),
        "toggle" if item.is_some() => step(keep(&["turn"]), item),
        "expand" if item.is_some() => step(keep(&["expand"]), item),
        "type_text" => {
            let text = raw.get("text").and_then(Value::as_str).unwrap_or("");
            // Only what the user asked for by name. Everything else is private or new every time.
            let own = !text.is_empty() && words(text).iter().all(|w| goal.contains(w));
            if own { step(keep(&["text", "clear", "press_enter"]), item) } else { new() }
        }
        _ => new(),
    }
}

/// The steps that worked, in order. They end where the AI is needed.
pub fn steps_from(events: &[TraceEvent], goal: &str, answer: &str) -> Vec<Step> {
    let goal = words(goal);
    let mut steps: Vec<Step> = Vec::new();
    let mut open: Option<Step> = None;
    for ev in events {
        match ev.kind {
            TraceEventKind::ToolCall | TraceEventKind::StreamAction => {
                open = ev.tool_name.as_deref().zip(ev.tool_args.as_ref()).and_then(|(tool, args)| step_of(tool, args, &goal));
            }
            TraceEventKind::ToolResult => steps.extend(open.take()),
            TraceEventKind::Error => open = None,
            _ => {}
        }
        if steps.last().is_some_and(|s| s.ai) {
            return steps;
        }
    }
    // A long answer was what the user wanted, and it is a new one every time.
    if answer.chars().count() > 160 || answer.trim().contains('\n') {
        steps.push(Step { tool: "ai".into(), args: json!({}), item: None, app: String::new(), ai: true });
    }
    steps
}

/// What a step does, in plain words.
pub fn label(step: &Step) -> String {
    let arg = |key: &str| step.args.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let name = step.item.as_ref().map_or("", |i| i.name.trim());
    let short = |text: &str| {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > 48 { text.chars().take(47).chain(['…']).collect() } else { text }
    };
    match step.tool.as_str() {
        "open_url" => {
            let host = arg("url").split_once("://").map_or(arg("url"), |(_, rest)| rest);
            let host = host.split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.");
            if arg("url").starts_with("ms-settings") { "Open Settings".into() }
            else if arg("url").starts_with("mailto") { "Open a new email".into() }
            else { format!("Open {}", short(host)) }
        }
        "open_app" => format!("Open {}", short(arg("app"))),
        "open_path" => format!("Open {}", short(arg("path").rsplit(['\\', '/']).next().unwrap_or(""))),
        "switch_tab" => format!("Go to {}", short([arg("target"), arg("query"), arg("title")].into_iter().find(|t| !t.is_empty()).unwrap_or("the tab"))),
        "hotkey" => format!("Press {}", short(arg("keys"))),
        "scroll" => format!("Scroll {}", arg("direction")),
        "click" | "toggle" => match step.args.get("turn").and_then(Value::as_bool) {
            Some(true) => format!("Turn on “{}”", short(name)),
            Some(false) => format!("Turn off “{}”", short(name)),
            None => format!("Click “{}”", short(name)),
        },
        "expand" => format!("{} “{}”", if step.args.get("expand") == Some(&Value::Bool(false)) { "Close" } else { "Open" }, short(name)),
        "select" => format!("Choose “{}”", short(name)),
        "type_text" => format!("Type “{}”", short(arg("text"))),
        _ => "The AI does the rest".into(),
    }
}

static LIST: Mutex<Option<Vec<Shortcut>>> = Mutex::new(None);
pub const MOST: usize = 100;

fn file() -> PathBuf {
    crate::paths::config_root().join("BUADive-Computer").join("shortcuts.json")
}

pub(crate) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub(crate) fn write<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Written beside the old file first, so a crash never leaves half of it.
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&new, path)
}

fn with<R>(f: impl FnOnce(&mut Vec<Shortcut>) -> R) -> R {
    f(LIST.lock().get_or_insert_with(|| if cfg!(test) { Vec::new() } else { read(&file()).unwrap_or_default() }))
}

pub fn list() -> Vec<Shortcut> {
    with(|l| l.clone())
}

/// The shortcut whose name was said, alone or as "run ...".
pub fn named(said: &str) -> Option<Shortcut> {
    with(|l| called(l, said).map(|at| l[at].clone()))
}

/// Whether unfinished speech may still become the name of one. Until that is settled it starts nothing.
pub fn may_become(said: &str) -> bool {
    with(|l| could_be(l, said))
}

fn change(f: impl FnOnce(&mut Vec<Shortcut>)) -> std::io::Result<()> {
    with(|l| {
        let mut next = l.clone();
        f(&mut next);
        if !cfg!(test) { write(&file(), &next)?; }
        *l = next;
        Ok(())
    })
}

/// Why this name cannot be used, or `None` if it can.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let said = words(name);
    if said.is_empty() || name.trim().chars().count() < 3 { return Some("Give it a name of at least three letters."); }
    if said.len() > 8 { return Some("Use a shorter name, up to eight words."); }
    if with(|l| l.iter().any(|s| s.names().any(|n| words(n) == said))) { return Some("You already have one with this name."); }
    None
}

pub fn add(new: Shortcut) -> std::io::Result<()> {
    if with(|l| l.len() >= MOST) {
        return Err(std::io::Error::other("there are too many shortcuts. Delete one first"));
    }
    change(|l| l.push(new))
}

pub fn remove(name: &str) -> std::io::Result<()> {
    change(|l| l.retain(|s| s.name != name))
}

/// "When I say go home, open YouTube and Gmail". For the same thing it is one more way to say it.
/// The words said before for something else now mean this.
pub fn command(say: &str, then: &str) -> Result<String, String> {
    let said = words(say);
    let name = say.trim().trim_matches(['"', '\u{201c}', '\u{201d}', '.', ',']).to_owned();
    if said.is_empty() || name.chars().count() < 3 || said.len() > 8 { return Err("Use between one and eight words for it.".into()); }
    let goal = then.trim().trim_end_matches('.').to_owned();
    if let Some(why) = crate::mine::problem(&goal) { return Err(why.into()); }
    change(|l| {
        for s in l.iter_mut() { s.also.retain(|n| words(n) != said); }
        l.retain(|s| words(&s.name) != said);
        match l.iter_mut().find(|s| words(&s.goal) == words(&goal)) {
            Some(same) => same.also.push(name.clone()),
            None => l.push(Shortcut { name: name.clone(), also: Vec::new(), steps: saved_text(&goal).into_iter().collect(), goal, plan: None, last_day: String::new(), took_ms: 0 }),
        }
    }).map_err(|e| format!("It was not saved: {e}"))?;
    Ok(name)
}

/// Takes one way to say it away, and the whole shortcut if it was the only one.
pub fn unsay(say: &str) -> std::io::Result<()> {
    let said = words(say);
    change(|l| {
        for s in l.iter_mut() { s.also.retain(|n| words(n) != said); }
        l.retain(|s| words(&s.name) != said);
    })
}

/// "Type Baraka Kileo" writes exactly that. "Write a poem" is work for the AI.
fn saved_text(goal: &str) -> Option<Step> {
    let (first, rest) = goal.split_once(char::is_whitespace)?;
    let quoted = rest.trim().starts_with(['"', '\u{201c}']);
    let next = words(rest).into_iter().next()?;
    let exact = match first.to_lowercase().as_str() {
        "type" => true,
        "write" => quoted || !["a", "an", "the", "some", "me", "to", "my", "this", "about", "down", "it", "in"].contains(&next.as_str()),
        _ => false,
    };
    exact.then(|| Step { tool: "type_text".into(), args: json!({"text": rest.trim().trim_matches(['"', '\u{201c}', '\u{201d}'])}), item: None, app: String::new(), ai: false })
}

/// The AI found the way after something had changed. From now on that way is repeated.
pub fn repair(name: &str, steps: Vec<Step>) -> bool {
    let fits = |old: &Shortcut| !old.needs_ai() && !steps.is_empty() && steps.len() <= old.steps.len() * 2 + 2 && !steps.iter().any(|s| s.ai);
    if !with(|l| l.iter().any(|s| s.name == name && fits(s))) { return false; }
    change(|l| for s in l.iter_mut().filter(|s| s.name == name) { s.steps = steps.clone(); }).is_ok()
}

pub fn took(name: &str, ms: u64) {
    let _ = change(|l| for s in l.iter_mut().filter(|s| s.name == name) { s.took_ms = ms; });
}

/// The first one whose time has come. It is marked, so that it starts once a day.
pub fn take_due(now: DateTime<Local>) -> Option<Shortcut> {
    let due = with(|l| l.iter().find(|s| s.is_due(now)).cloned())?;
    change(|l| for s in l.iter_mut().filter(|s| s.name == due.name) { s.last_day = day(now); }).ok()?;
    Some(due)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn one(name: &str) -> Shortcut {
        Shortcut { name: name.into(), also: vec![], goal: "g".into(), steps: vec![], plan: None, last_day: String::new(), took_ms: 0 }
    }

    fn did(tool: &str, args: Value) -> [TraceEvent; 2] {
        [TraceEvent::new(1, TraceEventKind::ToolCall, "", "").with_tool(tool, args), TraceEvent::new(1, TraceEventKind::ToolResult, "", "")]
    }

    #[test]
    fn a_command_has_several_ways_to_say_it() {
        command("zeb home", "open YouTube and Gmail zeb").unwrap();
        command("zeb start", "Open YouTube and Gmail zeb.").unwrap();
        for said in ["zeb home", "Zeb start, please", "okay zeb home"] { assert_eq!(named(said).unwrap().goal, "open YouTube and Gmail zeb", "{said}"); }
        for near in ["zeb home page", "go zeb", "zeb"] { assert!(named(near).is_none(), "{near}"); }
        assert!(may_become("zeb sta"));
        command("zeb start", "type Baraka Kileo").unwrap();
        let text = named("zeb start").unwrap();
        assert!(!text.needs_ai() && text.steps[0].args["text"] == "Baraka Kileo");
        assert!(saved_text("write a poem about rain").is_none() && saved_text("write Baraka").is_some());
        assert!(command("zeb secret", "type my password is hunter2").is_err());
        unsay("zeb start").unwrap();
        assert!(named("zeb start").is_none() && named("zeb home").is_some());
    }

    #[test]
    fn a_shortcut_learns_the_new_way() {
        let steps = |tool: &str| steps_from(&did(tool, json!({"app": "Paint"})), "", "");
        add(Shortcut { steps: steps("open_app"), ..one("Repair me") }).unwrap();
        let new: Vec<Step> = [steps("open_app"), steps("open_app")].concat();
        assert!(repair("Repair me", new.clone()));
        assert_eq!(named("repair me").unwrap().steps, new);
        assert!(!repair("Repair me", vec![]), "nothing was done, so the old way stays");
        assert!(!repair("Repair me", vec![new[0].clone(); 18]), "far more than before is something else");
        assert!(!repair("Nobody", new));
    }

    #[test]
    fn a_name_starts_it_in_any_language_and_more_words_do_not() {
        let list = [one("Morning mail"), one("Habari za asubuhi"), one("Do my report")];
        for (said, at) in [("Morning mail.", 0), ("okay, run my morning mail please", 0), ("Habari za asubuhi!", 1), ("do my report", 2)] {
            assert_eq!(called(&list, said), Some(at), "{said}");
        }
        for said in ["morning mail from Juma", "don't run morning mail", "delete morning mail", "mail", ""] {
            assert_eq!(called(&list, said), None, "{said}");
        }
        assert!(could_be(&list, "mor") && could_be(&list, "run my morn") && could_be(&list, "habari za"));
        assert!(!could_be(&list, "morning mail from") && !could_be(&list, "open youtube") && !could_be(&list, ""));
    }

    #[test]
    fn steps_keep_names_and_never_places_or_private_words() {
        let on = json!({"name": "Inbox", "role": "link", "nth": 0, "of": 1});
        let events: Vec<_> = [
            did("open_url", json!({"url": "https://www.mail.com/x", "x": 4})),
            did("screenshot", json!({})),
            did("click", json!({"id": "e5", "px": [4, 5], "on": on, "in_app": "chrome.exe"})),
            did("type_text", json!({"text": "Juma", "press_enter": true, "in_app": "chrome.exe"})),
            did("type_text", json!({"text": "my secret letter"})),
            did("click", json!({"on": on})),
        ].concat();
        let steps = steps_from(&events, "find mail from Juma", "Done.");
        assert_eq!(steps.iter().map(label).collect::<Vec<_>>(),
            ["Open mail.com", "Click “Inbox”", "Type “Juma”", "The AI does the rest"]);
        let saved = serde_json::to_string(&steps).unwrap();
        assert!(!saved.contains("secret") && !saved.contains("px") && !saved.contains("e5"), "{saved}");
        assert_eq!(steps[1].app, "chrome.exe");
    }

    #[test]
    fn a_step_that_failed_is_left_out_and_an_answer_is_new_every_time() {
        let failed = [TraceEvent::new(1, TraceEventKind::ToolCall, "", "").with_tool("hotkey", json!({"keys": "f9"})), TraceEvent::new(1, TraceEventKind::Error, "", "")];
        let events = [failed.to_vec(), did("open_app", json!({"app": "notepad"})).to_vec()].concat();
        assert_eq!(steps_from(&events, "open notepad", "Here it is.").len(), 1);
        assert!(steps_from(&events, "open notepad", &"long ".repeat(60)).last().unwrap().ai);
        // Only a place was known, so it cannot be found again.
        assert!(steps_from(&did("click", json!({"px": [1, 2]})), "x", "").last().unwrap().ai);
        let on = json!({"name": "Dark mode", "role": "chk"});
        let switch = &steps_from(&did("toggle", json!({"id": "e1", "on": on, "turn": true})), "x", "")[0];
        assert_eq!((label(switch).as_str(), switch.ai), ("Turn on “Dark mode”", false));
        assert_eq!(steps_from(&did("click", json!({"id": "e1", "on": on, "turn": true, "right": true})), "x", "")[0].args, json!({"right": true}));
    }

    #[test]
    fn it_starts_once_at_its_time_and_never_late() {
        let at = |h, m| Local.with_ymd_and_hms(2026, 12, 30, h, m, 0).unwrap(); // a Wednesday
        let mut s = one("x");
        assert!(!s.is_due(at(8, 0)));
        s.plan = Some(Plan { hour: 8, minute: 0, days: WORKDAYS });
        assert!(s.is_due(at(8, 0)) && s.is_due(at(8, 9)) && !s.is_due(at(8, 10)) && !s.is_due(at(7, 59)));
        s.last_day = "2026-12-30".into();
        assert!(!s.is_due(at(8, 1)));
        s.last_day.clear();
        s.plan = Some(Plan { hour: 8, minute: 0, days: 0b110_0000 });
        assert!(!s.is_due(at(8, 1)));
    }
}
