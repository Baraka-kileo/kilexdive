//! What a task did, step by step, for the timeline. It comes from the record of the app itself, so no AI is
//! asked for it. Small pictures of the steps are kept beside it, never more than `MOST_BYTES`.
use crate::trace::{TraceEvent, TraceEventKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Done {
    /// Also the name of its picture.
    pub id: String,
    pub tool: String,
    pub say: String,
    /// The program it was done in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(default)]
    pub ms: u64,
    #[serde(default = "yes")]
    pub ok: bool,
}

fn yes() -> bool { true }

const MOST_STEPS: usize = 80;

fn short(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 60 { text.chars().take(59).chain(['…']).collect() } else { text }
}

fn host(url: &str) -> String {
    url.split_once("://").map_or(url, |(_, rest)| rest).split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_owned()
}

/// What a tool did, in plain words. Typed text is left out, because it can be private. `None` is no work.
fn words_for(tool: &str, args: &Value) -> Option<String> {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let first = |keys: &[&str]| keys.iter().map(|k| arg(k)).find(|t| !t.is_empty()).unwrap_or("").to_owned();
    let name = args.get("on").and_then(|on| on["name"].as_str()).map(short).filter(|n| !n.is_empty()).unwrap_or_else(|| short(arg("name")));
    let on = |verb: &str, alone: &str| if name.is_empty() { alone.to_owned() } else { format!("{verb} “{name}”") };
    Some(match tool {
        "done" | "wait" | "watch_dom" | "hide_numbers" | "let_go" => return None,
        "open_url" => match arg("url") {
            url if url.starts_with("ms-settings") => "Opened Settings".into(),
            url if url.starts_with("mailto") => "Opened a new email".into(),
            url if host(url).is_empty() => "Opened a page".into(),
            url => format!("Opened {}", short(&host(url))),
        },
        "open_app" => format!("Opened {}", short(arg("app"))),
        "open_path" => format!("Opened {}", short(arg("path").rsplit(['\\', '/']).next().unwrap_or("a file"))),
        "switch_tab" => { let tab = first(&["target", "query", "title"]); if tab.is_empty() { "Went to another tab".into() } else { format!("Went to the tab “{}”", short(&tab)) } }
        "close_tabs" => "Closed tabs".into(),
        "click" | "click_number" => on(if args["double"] == true { "Double-clicked" } else if args["right"] == true { "Right-clicked" } else { "Clicked" }, "Clicked"),
        "toggle" => match args.get("turn").and_then(Value::as_bool) { Some(true) => on("Turned on", "Turned it on"), Some(false) => on("Turned off", "Turned it off"), None => on("Switched", "Switched it") },
        "select" => on("Chose", "Chose it"),
        "expand" => on(if args["expand"] == false { "Closed" } else { "Opened" }, "Opened the list"),
        "type_text" | "set_value" => format!("{}{}", on("Typed in", "Typed the text"), if args["press_enter"] == true { " and pressed Enter" } else { "" }),
        "hotkey" => format!("Pressed {}", arg("keys").split('+').map(|key| {
            let mut letters = key.trim().chars();
            letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
        }).collect::<Vec<_>>().join(" + ")),
        "scroll" => format!("Scrolled {}", if arg("direction").is_empty() { "down" } else { arg("direction") }),
        "drag" | "drag_drop" | "relative_move" => on("Dragged", "Dragged it"),
        "draw_strokes" => "Drew with the mouse".into(),
        "screenshot" | "inspect" | "snippet" => "Looked at the screen".into(),
        "read_page" => "Read the whole page".into(),
        "research" => {
            let asked = args["queries"].as_array().and_then(|all| all.first()).and_then(Value::as_str).unwrap_or("");
            if !asked.is_empty() { format!("Searched the web for “{}”", short(asked)) } else if !arg("url").is_empty() { format!("Read {}", short(&host(arg("url")))) } else { "Searched the web".into() }
        }
        "read_file" | "list_files" => "Looked in your files".into(),
        "list_apps" | "list_windows" => "Looked at which apps are there".into(),
        "clipboard_write" => "Pasted the text".into(),
        "note" | "highlight" | "annotate_screen" | "show_numbers" => "Marked it on the screen".into(),
        "draw" => "Drew on the screen".into(),
        "clear_annotations" => "Cleared the drawings".into(),
        "memory_save" => "Kept something in the memory".into(),
        "memory_search" | "memory_read" => "Looked in the memory".into(),
        "window_control" => "Moved the window".into(),
        "recycle_files" => "Moved files to the bin".into(),
        // A tool that is new is still shown, by its name.
        other => format!("Used {}", other.replace('_', " ")),
    })
}

/// Everything that was done for one request, in order.
pub fn done_in(events: &[TraceEvent]) -> Vec<Done> {
    let mut all: Vec<Done> = Vec::new();
    let mut open: Option<(String, String, String)> = None;
    // A step also took the time to think about it, or a job of 28 seconds would have steps of "under 1 s".
    let mut since = events.first().map(|ev| ev.timestamp);
    for ev in events {
        match ev.kind {
            TraceEventKind::ToolCall | TraceEventKind::StreamAction => open = ev.tool_name.as_deref().zip(ev.tool_args.as_ref()).and_then(|(tool, args)| {
                let app = crate::mine::known_as(args.get("in_app").and_then(Value::as_str).unwrap_or(""));
                words_for(tool, args).map(|say| (tool.to_owned(), say, app))
            }),
            TraceEventKind::ToolResult | TraceEventKind::Error => if let Some((tool, say, app)) = open.take() {
                let (ok, ms) = (ev.kind == TraceEventKind::ToolResult, since.map_or(0, |from| (ev.timestamp - from).num_milliseconds().max(0) as u64).max(ev.duration_ms.unwrap_or(0)));
                since = Some(ev.timestamp);
                match all.last_mut() {
                    // Scrolling five times is one line, with the newest picture.
                    Some(last) if last.say == say && last.ok == ok => { last.ms += ms; last.id = ev.id.clone(); }
                    _ => all.push(Done { id: ev.id.clone(), tool, say, app, ms, ok }),
                }
            },
            _ => {}
        }
    }
    all.truncate(MOST_STEPS);
    all
}

/// The websites an answer comes from: those it links to, and those that were opened. Each once.
pub fn sources(answer: &str, done: &[Done]) -> Vec<String> {
    let linked = answer.split("http").skip(1).filter_map(|rest| rest.strip_prefix("s://").or_else(|| rest.strip_prefix("://")))
        .map(|rest| host(rest.split([')', ' ', '\n', '"', '>', ']', ',']).next().unwrap_or("")).trim_end_matches('.').to_owned());
    let opened = done.iter().filter(|d| d.ok && d.tool == "open_url").filter_map(|d| d.say.strip_prefix("Opened ").map(str::to_owned));
    let mut all: Vec<String> = Vec::new();
    for site in linked.chain(opened) { if site.contains('.') && !site.contains(' ') && !all.contains(&site) { all.push(site); } }
    all.truncate(8);
    all
}

// The pictures.

pub const MOST_BYTES: u64 = 50 * 1024 * 1024;
const OLDEST: Duration = Duration::from_secs(30 * 24 * 3600);

type Taker = Box<dyn Fn(&str, bool) + Send + Sync>;
static TAKER: OnceLock<Taker> = OnceLock::new();
static OPEN: Mutex<Option<String>> = Mutex::new(None);

/// `take` makes a picture for the step with this id, and hears if the pointer was used. It must return at once.
pub fn on_step(take: impl Fn(&str, bool) + Send + Sync + 'static) {
    let _ = TAKER.set(Box::new(take));
}

/// Steps that leave something to see. Looking and remembering look the same before and after.
fn can_be_seen(tool: &str) -> bool {
    matches!(tool, "open_url" | "open_app" | "open_path" | "switch_tab" | "click" | "click_number" | "toggle" | "select" | "expand" | "type_text" | "set_value"
        | "hotkey" | "scroll" | "drag" | "drag_drop" | "draw_strokes" | "clipboard_write" | "window_control")
}

fn points(tool: &str) -> bool { matches!(tool, "click" | "click_number" | "toggle" | "select" | "expand" | "drag" | "drag_drop") }

pub(crate) fn heard(ev: &TraceEvent) {
    let Some(take) = TAKER.get() else { return };
    let Ok(mut open) = OPEN.lock() else { return };
    match ev.kind {
        TraceEventKind::ToolCall | TraceEventKind::StreamAction => *open = ev.tool_name.clone(),
        TraceEventKind::ToolResult => if let Some(tool) = open.take().filter(|tool| can_be_seen(tool)) { take(&ev.id, points(&tool)) },
        TraceEventKind::Error => *open = None,
        _ => {}
    }
}

fn folder() -> PathBuf { crate::paths::config_root().join("BUADive-Computer").join("steps") }

/// Only names the app gives itself, so that nothing else can be read or deleted.
fn file(folder: &Path, id: &str) -> Option<PathBuf> {
    uuid::Uuid::parse_str(id).ok().map(|id| folder.join(format!("{id}.jpg")))
}

pub fn read_picture(id: &str) -> Option<Vec<u8>> { std::fs::read(file(&folder(), id)?).ok() }

pub fn keep_picture(id: &str, jpeg: &[u8]) -> std::io::Result<()> {
    let folder = folder();
    let Some(file) = file(&folder, id) else { return Ok(()) };
    std::fs::create_dir_all(&folder)?;
    std::fs::write(file, jpeg)
}

fn pictures_in(folder: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(all) = std::fs::read_dir(folder) else { return Vec::new() };
    all.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "jpg") && f.path().file_stem().and_then(|s| s.to_str()).is_some_and(|s| uuid::Uuid::parse_str(s).is_ok()))
        .filter_map(|f| { let about = f.metadata().ok()?; Some((f.path(), about.len(), about.modified().ok()?)) }).collect()
}

/// How many there are, and their size.
pub fn pictures() -> (usize, u64) {
    let all = pictures_in(&folder());
    (all.len(), all.iter().map(|f| f.1).sum())
}

/// Takes away old ones, and then the oldest until the rest fits.
fn tidy_in(folder: &Path, now: SystemTime, most: u64) {
    let mut all = pictures_in(folder);
    all.sort_by_key(|f| std::cmp::Reverse(f.2));
    let mut size = 0;
    for (file, bytes, at) in all {
        size += bytes;
        if size > most || now.duration_since(at).is_ok_and(|age| age > OLDEST) { let _ = std::fs::remove_file(file); }
    }
}

pub fn tidy() { tidy_in(&folder(), SystemTime::now(), MOST_BYTES); }

pub fn delete_pictures() -> std::io::Result<()> {
    for (file, ..) in pictures_in(&folder()) { std::fs::remove_file(file)?; }
    Ok(())
}

/// The pictures of a task that is deleted go with it.
pub(crate) fn delete_of(done: &[Done]) {
    for one in done { if let Some(file) = file(&folder(), &one.id) { let _ = std::fs::remove_file(file); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: TraceEventKind, tool: Option<(&str, Value)>) -> TraceEvent {
        let mut ev = TraceEvent::new(1, kind, "", "");
        if let Some((tool, args)) = tool { (ev.tool_name, ev.tool_args) = (Some(tool.into()), Some(args)); }
        ev.duration_ms = Some(500);
        ev
    }

    #[test]
    fn a_whole_job_is_shown_and_not_only_what_can_be_repeated() {
        use TraceEventKind::*;
        let mut events = Vec::new();
        for (tool, args) in [("research", json!({"queries": ["national parks"]})), ("open_url", json!({"url": "https://www.parks.example.org/list?x=1"})),
            ("scroll", json!({"direction": "down"})), ("scroll", json!({"direction": "down"})), ("open_app", json!({"app": "Notepad"})),
            ("type_text", json!({"text": "my secret words", "on": {"name": "Text editor", "role": "edit"}, "in_app": "notepad.exe"})), ("hotkey", json!({"keys": "ctrl+s"})),
            ("brand_new_tool", json!({})), ("done", json!({}))] {
            events.push(event(ToolCall, Some((tool, args))));
            events.push(event(ToolResult, None));
        }
        events.push(event(ToolCall, Some(("click", json!({"on": {"name": "Send", "role": "button"}})))));
        events.push(event(Error, None));
        let done = done_in(&events);
        let said: Vec<&str> = done.iter().map(|d| d.say.as_str()).collect();
        assert_eq!(said, ["Searched the web for “national parks”", "Opened parks.example.org", "Scrolled down", "Opened Notepad", "Typed in “Text editor”", "Pressed Ctrl + S", "Used brand new tool", "Clicked “Send”"]);
        assert_eq!((done[2].ms, done[4].app.as_str(), done[7].ok), (1000, "notepad", false));
        assert_eq!(done[2].id, events[7].id, "the newest picture of the same thing");
        assert!(!serde_json::to_string(&done).unwrap().contains("secret"), "what was typed is never kept");
        assert_eq!(sources("See [this](https://www.b.example/x) and https://b.example.", &done), ["b.example", "b.example.", "parks.example.org"].into_iter().filter(|s| !s.ends_with('.')).collect::<Vec<_>>());
    }

    #[test]
    fn pictures_never_grow_past_the_limit_and_nothing_else_is_touched() {
        let folder = std::env::temp_dir().join(format!("buadive-steps-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        for _ in 0..5 { std::fs::write(file(&folder, &uuid::Uuid::new_v4().to_string()).unwrap(), [0u8; 100]).unwrap(); }
        for other in ["holiday.jpg", "notes.txt"] { std::fs::write(folder.join(other), [0u8; 900]).unwrap(); }
        tidy_in(&folder, SystemTime::now(), 300);
        assert_eq!(pictures_in(&folder).len(), 3);
        tidy_in(&folder, SystemTime::now() + OLDEST + Duration::from_secs(60), 300);
        assert!(pictures_in(&folder).is_empty() && folder.join("holiday.jpg").exists() && folder.join("notes.txt").exists());
        assert!(file(&folder, "../config").is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
