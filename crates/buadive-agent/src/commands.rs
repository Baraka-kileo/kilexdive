//! Everyday commands that need no AI: windows, sound, Windows settings, key presses, "again".
//! A command matches as a whole or not at all, so anything with more to it still goes to the AI.

use buadive_providers::is_consequential_step;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::local::LocalLaunch;

type Action = (&'static str, Value);

/// Words that do not change what is meant.
const FILLER: &[&str] = &["the", "this", "that", "it", "my", "a", "an", "please", "now", "for", "me", "of", "just"];
/// How long "again" and "a little more" belong to the last action.
const REPEAT_FOR: Duration = Duration::from_secs(20);
const MOST_CLAUSES: usize = 6;

/// The shortest forms, without filler words. Keys are pressed, `window:` changes the window in front.
#[cfg(windows)]
const COMMANDS: &[(&[&str], &str)] = &[
    (&["show desktop", "minimize all", "minimize everything", "minimize all windows", "minimise all", "minimise everything",
        "minimise all windows", "hide all windows", "hide everything"], "win+d"),
    (&["restore all windows", "bring all windows back", "bring back all windows", "bring everything back"], "win+shift+m"),
    (&["minimise", "minimise window"], "window:minimize"),
    (&["maximise", "maximise window", "make window bigger", "make window big"], "window:maximize"),
    (&["restore window", "unmaximize", "unmaximize window", "make window smaller"], "window:restore"),
    (&["close window"], "window:close"),
    (&["snap left", "snap window left", "snap to left", "snap window to left", "move window left", "move window to left",
        "put window on left", "window left"], "window:left"),
    (&["snap right", "snap window right", "snap to right", "snap window to right", "move window right", "move window to right",
        "put window on right", "window right"], "window:right"),
    (&["move window to other screen", "move window to next screen", "move window to second screen",
        "move window to other monitor", "move window to next monitor"], "win+shift+right"),
    (&["switch window", "switch windows", "switch app", "switch apps", "next window", "next app", "other window",
        "previous window", "last window", "go to last window", "go to other window"], "alt+tab"),
    (&["task view", "open task view", "show all windows", "show open windows", "show all open windows"], "win+tab"),
    (&["full screen", "fullscreen", "go full screen", "enter full screen", "exit full screen", "leave full screen",
        "make full screen"], "f11"),
    (&["new desktop", "open new desktop", "create new desktop"], "win+ctrl+d"),
    (&["next desktop", "go to next desktop", "switch to next desktop"], "win+ctrl+right"),
    (&["previous desktop", "go to previous desktop", "switch to previous desktop"], "win+ctrl+left"),
    (&["close desktop"], "win+ctrl+f4"),
    (&["start menu", "open start menu", "open start", "show start menu"], "win"),
    (&["open windows search", "windows search", "search windows"], "win+s"),
    (&["quick settings", "open quick settings"], "win+a"),
    (&["notification center", "open notification center", "open notification centre"], "win+n"),
    (&["clipboard history", "open clipboard", "open clipboard history", "show clipboard history"], "win+v"),
    (&["open emoji", "open emojis", "emoji panel", "open emoji panel", "show emojis"], "win+."),
    (&["open run", "run dialog", "open run dialog", "open run box"], "win+r"),
    (&["task manager", "open task manager", "show task manager"], "ctrl+shift+escape"),
    (&["lock screen", "lock computer", "lock pc", "lock laptop"], "win+l"),
    (&["take screenshot", "screenshot", "take screen shot", "save screenshot"], "win+printscreen"),
    (&["snip", "snip screen", "take snip", "snipping tool", "open snipping tool", "take part screenshot"], "win+shift+s"),
    (&["project screen", "screen projection"], "win+p"),
    (&["magnifier", "open magnifier", "turn on magnifier"], "win+plus"),
    (&["close magnifier", "turn off magnifier"], "win+escape"),
    (&["mute", "unmute", "mute sound", "unmute sound", "mute volume", "unmute volume", "mute computer", "unmute computer"], "volume_mute"),
    (&["increase volume", "raise volume", "turn sound up", "turn up sound"], "volume_up"),
    (&["decrease volume", "lower volume", "turn sound down", "turn down sound", "softer"], "volume_down"),
    (&["hard refresh", "hard reload"], "ctrl+shift+r"),
    (&["address bar", "go to address bar", "click address bar"], "ctrl+l"),
    (&["new window", "open new window"], "ctrl+n"),
    (&["print", "print page", "print document"], "ctrl+p"),
    (&["bold", "make bold", "make text bold"], "ctrl+b"),
    (&["italic", "italics", "make italic", "make text italic"], "ctrl+i"),
    (&["underline", "underline text", "make underlined"], "ctrl+u"),
    (&["delete last word", "delete word", "remove last word"], "ctrl+backspace"),
    (&["go to start line", "go to beginning line", "start line"], "home"),
    (&["go to end line", "end line"], "end"),
    (&["go to start document", "go to beginning document"], "ctrl+home"),
    (&["go to end document"], "ctrl+end"),
    (&["paste without formatting", "paste as text", "paste as plain text"], "ctrl+shift+v"),
    (&["next field", "go to next field"], "tab"),
    (&["previous field", "go to previous field"], "shift+tab"),
];
#[cfg(not(windows))]
const COMMANDS: &[(&[&str], &str)] = &[];

/// Pages of Windows Settings. With `false` an app or website often has a page of that name too, so
/// Windows or the computer must be named.
#[cfg(windows)]
const SETTINGS: &[(&[&str], &str, bool)] = &[
    (&["bluetooth"], "bluetooth", true),
    (&["wifi", "network", "internet"], "network-wifi", true),
    (&["display", "screen", "brightness"], "display", true),
    (&["sound", "audio", "volume"], "sound", true),
    (&["battery"], "batterysaver", true),
    (&["power", "sleep", "power and sleep"], "powersleep", true),
    (&["mouse"], "mousetouchpad", true),
    (&["touchpad"], "devices-touchpad", true),
    (&["printer", "printers"], "printers", true),
    (&["vpn"], "network-vpn", true),
    (&["hotspot", "mobile hotspot"], "network-mobilehotspot", true),
    (&["taskbar"], "taskbar", true),
    (&["lock screen"], "lockscreen", true),
    (&["night light"], "nightlight", true),
    (&["startup", "startup apps"], "startupapps", true),
    (&["windows update"], "windowsupdate", true),
    (&["clipboard"], "clipboard", true),
    (&["multitasking"], "multitasking", true),
    (&["date and time", "time", "clock"], "dateandtime", true),
    (&["default apps"], "defaultapps", true),
    (&["installed apps"], "appsfeatures", true),
    (&["wallpaper"], "personalization-background", true),
    (&["update"], "windowsupdate", false),
    (&["apps"], "appsfeatures", false),
    (&["storage"], "storagesense", false),
    (&["privacy"], "privacy", false),
    (&["notification", "notifications"], "notifications", false),
    (&["account", "accounts"], "yourinfo", false),
    (&["language", "region"], "regionlanguage", false),
    (&["keyboard"], "typing", false),
    (&["font", "fonts"], "fonts", false),
    (&["theme", "color", "colors", "dark mode"], "colors", false),
    (&["background"], "personalization-background", false),
    (&["accessibility"], "easeofaccess", false),
    (&["camera"], "privacy-webcam", false),
    (&["microphone"], "privacy-microphone", false),
    (&["location"], "privacy-location", false),
];
#[cfg(not(windows))]
const SETTINGS: &[(&[&str], &str, bool)] = &[];
/// These are said without the word "settings".
const BARE_SETTINGS: &[&str] = &["bluetooth", "wifi", "windows update", "night light", "startup apps", "installed apps", "default apps"];

static LAST: Mutex<Option<(Instant, &'static str, Value)>> = Mutex::new(None);

/// `cmd` is a finished command in small letters, without polite words around it.
pub(crate) fn find(cmd: &str) -> Option<Action> {
    if let Some(action) = repeat(cmd) {
        return Some(action);
    }
    let plain = plain(cmd);
    if let Some((_, does)) = COMMANDS.iter().find(|(said, _)| said.contains(&plain.as_str())) {
        return Some(match does.strip_prefix("window:") {
            Some(action) => ("window_control", json!({"action": action, "title": ""})),
            None => ("hotkey", json!({"keys": does})),
        });
    }
    clears_drawings(&plain)
        .or_else(|| settings_page(&plain))
        .or_else(|| tab_number(&plain))
        .or_else(|| click_at_pointer(&plain))
        .or_else(|| chord(cmd).map(|keys| ("hotkey", json!({"keys": keys}))))
}

/// The parts of a request in lower case, without the words that join them.
pub(crate) fn clauses(text: &str) -> Vec<&str> {
    let mut parts = vec![text];
    for between in [". ", ", ", " and then ", " then ", " and "] {
        parts = parts.into_iter().flat_map(|p| p.split(between)).collect();
    }
    parts
        .into_iter()
        .map(|p| p.trim().trim_start_matches("and ").trim_start_matches("then ").trim())
        .filter(|p| !matches!(*p, "" | "and" | "then"))
        .collect()
}

/// Every part of "minimize this and open Notepad" as its own step, or `None` when one part needs the AI.
pub(crate) fn chain(text: &str, one: impl Fn(&str) -> Option<Action>) -> Option<Vec<LocalLaunch>> {
    let text = text.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let parts = clauses(&text);
    if !(2..=MOST_CLAUSES).contains(&parts.len()) {
        return None;
    }
    let last = parts.len() - 1;
    parts
        .into_iter()
        .enumerate()
        .map(|(at, part)| {
            let (tool, args) = one(part)?;
            // "Search for salt and pepper" is one search.
            let searches = at < last && args["url"].as_str().is_some_and(|url| url.contains('?'));
            (!searches && !is_consequential_step(tool, &args))
                .then_some(LocalLaunch { tool, args, has_trailing_clause: false })
        })
        .collect()
}

/// Keeps an action that can be done again. Any other action ends what "again" means.
pub(crate) fn remember(tool: &str, args: &Value) {
    let kept = match tool {
        "scroll" => {
            let way = args["direction"].as_str().unwrap_or("down");
            Some(("scroll", json!({"direction": way, "amount": args["amount"].as_i64().unwrap_or(6)})))
        }
        "hotkey" => args["keys"].as_str().filter(|keys| can_repeat(keys)).map(|keys| ("hotkey", json!({"keys": keys}))),
        _ => None,
    };
    *LAST.lock() = kept.map(|(tool, args)| (Instant::now(), tool, args));
}

fn can_repeat(keys: &str) -> bool {
    matches!(
        keys,
        "volume_up" | "volume_down" | "pageup" | "pagedown" | "up" | "down" | "left" | "right" | "tab" | "shift+tab"
            | "ctrl+tab" | "ctrl+shift+tab" | "alt+left" | "alt+right" | "media_next" | "media_prev" | "ctrl+backspace"
            | "backspace" | "ctrl+z" | "ctrl+y" | "ctrl++" | "ctrl+-" | "cmd+z" | "cmd+shift+z" | "cmd++" | "cmd+-"
            | "win+ctrl+left" | "win+ctrl+right"
    )
}

fn repeat(cmd: &str) -> Option<Action> {
    let less = match cmd {
        "again" | "once more" | "one more time" | "do it again" | "do that again" | "more" | "keep going" | "keep scrolling"
        | "same again" | "another one" => false,
        "a little more" | "little more" | "a bit more" | "bit more" | "a little bit more" | "slightly more" => true,
        "another page" | "one more page" => return another_page(),
        _ => return None,
    };
    let (at, tool, mut args) = LAST.lock().clone()?;
    if at.elapsed() > REPEAT_FOR {
        return None;
    }
    if less && let Some(amount) = args["amount"].as_i64() {
        args["amount"] = json!((amount / 2).max(1));
    }
    Some((tool, args))
}

fn another_page() -> Option<Action> {
    let (at, tool, args) = LAST.lock().clone()?;
    let up = args["direction"] == "up" || args["keys"] == "pageup";
    let moved = tool == "scroll" || matches!(args["keys"].as_str(), Some("pageup" | "pagedown"));
    (moved && at.elapsed() <= REPEAT_FOR).then(|| ("hotkey", json!({"keys": if up { "pageup" } else { "pagedown" }})))
}

pub(crate) fn plain(cmd: &str) -> String {
    let words: Vec<&str> = cmd
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .collect();
    words.join(" ").replace("wi-fi", "wifi").replace("wi fi", "wifi")
}

fn clears_drawings(plain: &str) -> Option<Action> {
    // The answer that has just gone is still known, so this needs no AI.
    if ["show again", "bring back", "show answer again", "bring back answer", "nionyeshe tena", "onyesha tena", "ionyeshe tena",
        "tunjukkan lagi", "tampilkan lagi"].contains(&plain) {
        return Some(("note", json!({"again": true})));
    }
    let what = ["clear ", "remove ", "erase ", "hide ", "clean "].iter().find_map(|verb| plain.strip_prefix(verb))?;
    let what = what.strip_prefix("all ").unwrap_or(what);
    matches!(what, "drawing" | "drawings" | "annotations" | "highlights" | "marks" | "your drawings" | "your notes" | "your writing"
        | "answer" | "your answer" | "card")
        .then(|| ("clear_annotations", json!({"answer": true})))
}

fn settings_page(plain: &str) -> Option<Action> {
    let asked = ["open ", "go to ", "show ", "launch "].iter().find_map(|verb| plain.strip_prefix(verb));
    let rest = asked.unwrap_or(plain);
    let (topic, named) = match rest.strip_suffix(" settings").or_else(|| rest.strip_prefix("settings ")) {
        Some(topic) => (topic, true),
        None => (rest, false),
    };
    if !named && (asked.is_none() || !BARE_SETTINGS.contains(&topic)) {
        return None;
    }
    let of_windows = ["windows ", "computer ", "pc ", "laptop "].iter().find_map(|own| topic.strip_prefix(own));
    let page = |topic: &str, sure: bool| {
        SETTINGS.iter().find(|(names, _, clear)| names.contains(&topic) && (*clear || sure)).map(|(_, page, _)| *page)
    };
    let page = page(topic, false).or_else(|| page(of_windows?, true))?;
    Some(("open_url", json!({"url": format!("ms-settings:{page}")})))
}

/// "Go to tab 3", "third tab".
fn tab_number(plain: &str) -> Option<Action> {
    const NUMBERS: [(&str, &str); 8] = [("one", "first"), ("two", "second"), ("three", "third"), ("four", "fourth"),
        ("five", "fifth"), ("six", "sixth"), ("seven", "seventh"), ("eight", "eighth")];
    let rest = ["go to ", "switch to ", "open ", "show "].iter().find_map(|verb| plain.strip_prefix(verb)).unwrap_or(plain);
    let said = rest.strip_prefix("tab number ").or_else(|| rest.strip_prefix("tab ")).or_else(|| rest.strip_suffix(" tab"))?;
    let number = NUMBERS
        .iter()
        .position(|(count, place)| said == *count || said == *place)
        .map(|at| at + 1)
        .or_else(|| said.parse().ok().filter(|n| (1..=8).contains(n)))?;
    let key = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    Some(("hotkey", json!({"keys": format!("{key}+{number}")})))
}

/// "Click here" may also be the name of a link, so it is left out.
fn click_at_pointer(plain: &str) -> Option<Action> {
    let kind = match plain {
        "double click" | "double click here" | "double-click" | "double-click here" => "double",
        "right click" | "right click here" | "right-click" | "right-click here" => "right",
        "left click" | "left click here" | "left-click" => "",
        _ => return None,
    };
    let (x, y) = buadive_cursor::cursor_pos()?;
    let mut args = json!({"x": x, "y": y});
    if !kind.is_empty() {
        args[kind] = json!(true);
    }
    Some(("click", args))
}

/// The keys of "press control shift T". One that sends or deletes for good goes the normal way.
fn chord(cmd: &str) -> Option<String> {
    let pressed = ["press ", "hit ", "push "].iter().find_map(|verb| cmd.strip_prefix(verb));
    let mut names = pressed.unwrap_or(cmd).replace(['+', ',', '-'], " ");
    let mut says_key = false;
    names = names
        .split_whitespace()
        .filter(|w| {
            let key = matches!(*w, "key" | "keys");
            says_key |= key;
            !key && !matches!(*w, "the" | "and" | "plus")
        })
        .collect::<Vec<_>>()
        .join(" ");
    for (said, key) in [("page up", "pageup"), ("page down", "pagedown"), ("back space", "backspace"), ("print screen", "printscreen"),
        ("arrow up", "uparrow"), ("arrow down", "downarrow"), ("arrow left", "leftarrow"), ("arrow right", "rightarrow"),
        ("up arrow", "uparrow"), ("down arrow", "downarrow"), ("left arrow", "leftarrow"), ("right arrow", "rightarrow")] {
        names = names.replace(said, key);
    }
    let words: Vec<&str> = names.split(' ').collect();
    let (last, before) = words.split_last()?;
    let mut keys = Vec::with_capacity(words.len());
    for word in before {
        let key = modifier(word)?;
        if keys.contains(&key) {
            return None;
        }
        keys.push(key);
    }
    if pressed.is_none() && before.is_empty() {
        return None;
    }
    let alone = before.is_empty();
    let key = match *last {
        "enter" | "return" => "enter",
        "escape" | "esc" => "escape",
        "tab" => "tab",
        "space" | "spacebar" => "space",
        "backspace" => "backspace",
        "pageup" => "pageup",
        "pagedown" => "pagedown",
        "printscreen" if cfg!(windows) => "printscreen",
        "uparrow" => "up",
        "downarrow" => "down",
        "leftarrow" => "left",
        "rightarrow" => "right",
        "windows" | "win" if alone && cfg!(windows) => "win",
        // On its own this may be a button on the page.
        key @ ("home" | "end" | "insert") if !alone || says_key => key,
        key @ ("up" | "down" | "left" | "right" | "delete") if !alone => key,
        key if key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n)) => key,
        key if !alone && key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => key,
        _ => return None,
    };
    keys.push(key);
    let keys = keys.join("+");
    (!is_consequential_step("hotkey", &json!({"keys": keys}))).then_some(keys)
}

fn modifier(word: &str) -> Option<&'static str> {
    Some(match word {
        "control" | "ctrl" => "ctrl",
        "shift" => "shift",
        "alt" | "option" => "alt",
        "windows" | "win" if cfg!(windows) => "win",
        "command" | "cmd" if cfg!(target_os = "macos") => "cmd",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(cmd: &str) -> Option<String> {
        find(cmd).filter(|(tool, _)| *tool == "hotkey").map(|(_, args)| args["keys"].as_str().unwrap().to_string())
    }

    #[test]
    fn no_command_is_listed_twice() {
        let mut said: Vec<&str> = COMMANDS.iter().flat_map(|(said, _)| said.iter().copied()).collect();
        let all = said.len();
        said.sort_unstable();
        said.dedup();
        assert_eq!(said.len(), all);
        for said in said {
            assert_eq!(plain(said), said, "holds a filler word, so it can never match");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_are_managed_without_ai() {
        for (said, does) in [("minimize everything", "win+d"), ("show me the desktop", "win+d"), ("lock my computer", "win+l"),
            ("take a screenshot", "win+printscreen"), ("open the task manager", "ctrl+shift+escape"), ("mute the sound", "volume_mute"),
            ("make it bold", "ctrl+b"), ("switch window", "alt+tab"), ("go to the end of the line", "end")] {
            assert_eq!(keys(said).as_deref(), Some(does), "{said}");
        }
        for (said, does) in [("snap this window to the left", "left"), ("move this window to the right", "right"),
            ("close this window", "close"), ("restore the window", "restore")] {
            assert_eq!(find(said).unwrap(), ("window_control", json!({"action": does, "title": ""})), "{said}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn settings_open_their_page() {
        for (said, page) in [("open bluetooth settings", "bluetooth"), ("open the wi-fi settings", "network-wifi"),
            ("open bluetooth", "bluetooth"), ("open windows privacy settings", "privacy"), ("display settings", "display")] {
            assert_eq!(find(said).unwrap().1["url"], format!("ms-settings:{page}"), "{said}");
        }
        // The page in front may have its own.
        for said in ["open privacy settings", "open notification settings", "open settings", "bluetooth", "open youtube settings"] {
            assert_eq!(find(said), None, "{said}");
        }
    }

    #[test]
    fn keys_are_pressed_as_said() {
        for (said, does) in [("press control shift t", "ctrl+shift+t"), ("ctrl c", "ctrl+c"), ("press alt and f4", "alt+f4"),
            ("press the tab key", "tab"), ("press the down arrow", "down"), ("hit page down", "pagedown"),
            ("press control plus a", "ctrl+a"), ("press f5", "f5"), ("press the home key", "home")] {
            assert_eq!(keys(said).as_deref(), Some(does), "{said}");
        }
        for said in ["press home", "press the play button", "press 5", "press a", "press delete", "press control enter",
            "press shift delete", "press control", "control panel", "press control control c", "shift the meeting", "press up", "enter"] {
            assert_eq!(keys(said), None, "{said}");
        }
    }

    #[test]
    fn numbered_tabs() {
        assert!(keys("go to tab 3").unwrap().ends_with("+3") && keys("switch to the second tab").unwrap().ends_with("+2"));
        for said in ["go to tab 12", "the settings tab", "next tab", "tab"] {
            assert_eq!(keys(said), None, "{said}");
        }
    }

    #[test]
    fn again_means_the_last_action_that_can_repeat() {
        remember("click", &json!({}));
        assert!(repeat("again").is_none() && repeat("another page").is_none());
        remember("scroll", &json!({"direction": "down", "amount": 7, "id": "e4"}));
        assert_eq!(repeat("again").unwrap(), ("scroll", json!({"direction": "down", "amount": 7})));
        assert_eq!(repeat("a little more").unwrap(), ("scroll", json!({"direction": "down", "amount": 3})));
        assert_eq!(repeat("another page").unwrap(), ("hotkey", json!({"keys": "pagedown"})));
        remember("hotkey", &json!({"keys": "volume_up"}));
        assert_eq!(repeat("more").unwrap().1["keys"], "volume_up");
        assert!(repeat("another page").is_none());
        remember("hotkey", &json!({"keys": "ctrl+v"}));
        assert!(repeat("again").is_none() && repeat("tell me more").is_none());
    }

    #[test]
    fn a_chain_needs_every_part() {
        let one = |part: &str| match part {
            "minimize this" => Some(("window_control", json!({"action": "minimize"}))),
            "search for salt" => Some(("open_url", json!({"url": "https://www.google.com/search?q=salt"}))),
            "open notepad" => Some(("open_app", json!({"app": "notepad"}))),
            "press send" => Some(("click", json!({"name": "Send"}))),
            _ => None,
        };
        let steps = chain("Minimize this, and then open Notepad.", one).unwrap();
        assert_eq!(steps.iter().map(|s| s.tool).collect::<Vec<_>>(), ["window_control", "open_app"]);
        for said in ["Open Notepad", "Open Notepad and write a poem", "Open Notepad and press send",
            "Search for salt and open Notepad"] {
            assert!(chain(said, one).is_none(), "{said}");
        }
    }

    #[test]
    fn other_requests_stay_with_the_ai() {
        for said in ["minimize the risk in this text", "print the report twice", "close the window on the left", "lock the door scene",
            "clear the table", "open the project in blender", "make it bold and red", "mute john"] {
            assert_eq!(find(said), None, "{said}");
        }
        assert_eq!(find("clear all the drawings").unwrap().0, "clear_annotations");
        assert_eq!(find("hide the answer").unwrap().0, "clear_annotations");
        for said in ["show that again", "bring it back", "show me the answer again"] {
            assert_eq!(find(said).unwrap(), ("note", json!({"again": true})), "{said}");
        }
    }
}
