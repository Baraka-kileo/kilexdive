//! The words at the end of a job: how they are shown, and what the app says when no model was asked.
use serde_json::Value;

const RECEIPT_WORDS: usize = 14;
/// "Opened YouTube" starts with one of these.
const DID: &[&str] = &[
    "opened", "opening", "clicked", "clicking", "pointed", "pointing", "switched", "switching", "went", "typed", "typing",
    "wrote", "writing", "closed", "closing", "scrolled", "scrolling", "selected", "selecting", "started", "starting",
    "stopped", "paused", "pausing", "resumed", "played", "playing", "pressed", "pressing", "copied", "pasted",
    "highlighted", "highlighting", "marked", "moved", "moving", "dragged", "dragging", "searched", "searching", "focused",
    "launched", "launching", "minimized", "maximized", "restored", "muted", "unmuted", "turned", "showed", "showing",
    "noted", "drew", "drawing", "toggled", "expanded", "collapsed", "refreshed", "reloaded",
];
const OKAY: &[&str] = &["okay", "ok", "done", "alright", "sure", "finished"];
const BEFORE: &[&str] = &["i", "i've", "i'm", "have", "just", "now", "all", "successfully"];
/// "YouTube is open" ends with one of these.
const STATES: &[&str] = &[
    "open", "opened", "playing", "paused", "ready", "running", "loaded", "closed", "muted", "selected", "highlighted",
    "copied", "here", "there", "up",
];
/// What may follow it: "is open now", "is ready for you".
const AFTER_STATE: &[&str] = &["now", "here", "again", "for", "in"];

/// A short confirmation of something the user can see already: "Opened YouTube", "Here it is. YouTube is
/// open." Also true while such a text is still being written. Answers, questions, problems, numbers and
/// lists are not receipts.
pub fn is_receipt(text: &str) -> bool {
    if text.contains([':', '?', '~', '|'])
        || text.chars().any(|c| c.is_ascii_digit())
        || text.split_whitespace().count() > RECEIPT_WORDS
        || crate::harness::mentions_problem(text)
    {
        return false;
    }
    let text = text.to_lowercase().replace('’', "'").replace("! ", ". ").replace('\n', ". ");
    let mut sentences = text.split(". ").filter(|s| s.contains(char::is_alphanumeric)).peekable();
    sentences.peek().is_some()
        && sentences.all(|sentence| {
            says_done(&words(sentence))
                || sentence.split(", ").flat_map(|part| part.split(" and ")).all(|part| {
                    let part = words(part);
                    says_done(&part) || says_here(&part) || says_state(&part)
                })
        })
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect()
}

/// "Opened it", "I've opened it", "All done".
fn says_done(words: &[&str]) -> bool {
    let mut okay = false;
    for word in words {
        if OKAY.contains(word) {
            okay = true;
        } else if !BEFORE.contains(word) {
            return DID.contains(word);
        }
    }
    okay
}

/// "Here it is", "Here's your video".
fn says_here(words: &[&str]) -> bool {
    matches!(words.first(), Some(&"here" | &"here's")) && words.len() <= 5
}

/// "Your video is playing", "It's ready for you".
fn says_state(words: &[&str]) -> bool {
    let Some(verb) = words.iter().position(|w| matches!(*w, "is" | "are" | "it's" | "that's")) else { return false };
    let mut rest = words[verb + 1..].iter().skip_while(|w| matches!(**w, "now" | "already" | "all"));
    verb <= 5
        && rest.next().is_some_and(|w| STATES.contains(w))
        && rest.next().is_none_or(|w| AFTER_STATE.contains(w))
}

/// Openings of a question that can be answered with yes.
const YES_NO: &[&str] = &[
    "shall i", "should i", "do you want", "want me to", "would you like", "can i", "may i", "send", "use",
];
/// What stands before the choices in "Do you want tea or coffee?". Longer ones first.
const BEFORE_CHOICES: &[&str] = &[
    "would you like me to", "do you want me to", "would you like to", "do you want to", "would you like", "do you want",
    "want me to", "did you mean", "do you mean", "should it be", "should i", "shall i", "is it",
];
const ASKS: &[&str] = &[
    "what", "which", "who", "whose", "where", "when", "why", "how", "is", "are", "was", "do", "does", "did", "can",
    "could", "would", "should", "shall", "will", "have", "has", "may",
];

/// `text` after the whole phrase `lead`, whatever its case.
fn after<'a>(text: &'a str, lead: &str) -> Option<&'a str> {
    let head = text.get(..lead.len())?;
    let rest = &text[lead.len()..];
    (head.eq_ignore_ascii_case(lead) && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '\''))
        .then(|| rest.trim_start_matches([' ', ',']))
}

/// Buttons for a reply that ends with a clear question. Empty if the user has to answer in words.
pub(crate) fn question_labels(reply: &str) -> Vec<String> {
    match reply {
        crate::eyes::ASK_RECORD => return vec!["Record".into(), "Not now".into()],
        crate::eyes::ASK_CAMERA => return vec!["Use camera".into(), "Not now".into()],
        _ => {}
    }
    let reply = reply.trim();
    let Some(text) = reply.strip_suffix('?') else {
        // "May I use your mouse? Say yes, and keep your hand off it." is a yes or no too.
        let Some((asked, rest)) = reply.rsplit_once('?') else { return Vec::new() };
        let says_how = ["say ", "just say", "answer ", "reply "].iter().any(|s| rest.trim().to_lowercase().starts_with(s)) && rest.chars().count() <= 120;
        let labels = if says_how { question_labels(&format!("{asked}?")) } else { Vec::new() };
        return labels;
    };
    let start = [". ", "! ", "? ", ": ", "; ", "\n"]
        .iter()
        .filter_map(|end| text.rfind(end).map(|at| at + end.len()))
        .max()
        .unwrap_or(0);
    let mut ask = text[start..].trim();
    while let Some(rest) = ["so", "okay", "and", "then"].iter().find_map(|lead| after(ask, lead)) {
        ask = rest;
    }
    let yes_no = YES_NO.iter().any(|lead| after(ask, lead).is_some());
    let plain = ask.strip_suffix(" or not").map_or(ask, |rest| rest.trim_end_matches(','));
    if !plain.contains(" or ") {
        return if yes_no { vec!["Yes".into(), "No".into()] } else { Vec::new() };
    }
    let list = BEFORE_CHOICES.iter().find_map(|lead| after(plain, lead)).unwrap_or(plain);
    let choices: Vec<&str> = list
        .split(" or ")
        .flat_map(|part| part.split(", "))
        .map(|part| part.trim_matches([' ', ',']))
        .filter(|part| !part.is_empty())
        .collect();
    let short = |choice: &&str| {
        let first = choice.split_whitespace().next().unwrap_or_default().to_lowercase();
        choice.split_whitespace().count() <= 4 && choice.chars().count() <= 28 && !ASKS.contains(&first.as_str())
    };
    if !(2..=3).contains(&choices.len()) || !choices.iter().all(short) {
        return Vec::new();
    }
    choices.into_iter().map(capitalized).collect()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// What the window should be called once this tool has opened something. `None` for other tools.
pub(crate) fn name_to_open(tool: &str, args: &Value) -> Option<String> {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_lowercase();
    let name = match tool {
        "open_app" => arg("app"),
        "switch_tab" => arg("target"),
        "open_url" => {
            let url = arg("url");
            let host = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
            let host = host.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
            let (site, _) = host.rsplit_once('.')?;
            match site.split('.').find(|part| !matches!(*part, "www" | "web" | "m"))? {
                "mail" if host.contains("google") => "gmail".into(),
                part => part.to_owned(),
            }
        }
        _ => return None,
    };
    (!name.is_empty()).then_some(name)
}

/// The name as the window in front shows it, or `None` if another window is in front.
pub(crate) fn name_in_window(name: &str, title: &str, process: &str) -> Option<String> {
    // A search for the name is not the thing itself.
    if name == "google" || !title.to_lowercase().contains("google search") {
        let shown = title.split(|c: char| !c.is_alphanumeric()).find(|word| {
            let word = word.to_lowercase();
            word == name || (name.len() >= 4 && word.starts_with(name))
        });
        if let Some(word) = shown {
            return Some(capitalized(word));
        }
        if name.contains(' ') && title.to_lowercase().contains(name) {
            return Some(capitalized(name));
        }
    }
    let process = process.to_lowercase();
    (name.len() >= 3 && process.contains(name)).then(|| capitalized(name))
}

/// What to say after a command that needed no model. `opened` is the name of what was seen to open.
pub(crate) fn local_ending(tool: &str, args: &Value, opened: Option<&str>, output: String) -> String {
    match tool {
        "open_app" | "open_url" | "switch_tab" => match opened {
            Some(name) => format!("{name} is open."),
            None => format!("{}.", crate::executor::action_caption(tool, args)),
        },
        "note" | "draw" | "annotate_screen" | "highlight" => "Here it is.".into(),
        "show_numbers" if output.starts_with("Displayed") => "The numbers are on the screen.".into(),
        "hotkey" if args["last"] == true && !output.starts_with("Sent hotkey") => output,
        "hotkey" | "scroll" | "click" | "click_number" | "window_control" | "hide_numbers" | "clear_annotations" => {
            "Done.".into()
        }
        _ => output,
    }
}

/// What the request is about, shown while the AI thinks: "Open my messages" gives "Opening your messages".
/// Empty when the request does not begin with a known verb. It never says that something is done.
pub(crate) fn doing(goal: &str) -> String {
    const VERBS: [(&str, &str); 22] = [("open", "Opening"), ("go to", "Going to"), ("show me", "Looking for"),
        ("find", "Finding"), ("search for", "Searching for"), ("search", "Searching"), ("play", "Finding"),
        ("drag", "Moving"), ("move", "Moving"), ("write", "Writing"), ("type", "Writing"),
        ("translate", "Translating"), ("summarise", "Reading"), ("summarize", "Reading"), ("compare", "Comparing"),
        ("read", "Reading"), ("explain", "Reading"), ("what is", "Checking"), ("what's", "Checking"),
        ("tell me", "Checking"), ("look at", "Looking at"), ("check", "Checking")];
    let last = goal.trim().trim_end_matches(['.', '!', '?']);
    let last = last.rsplit(['.', '?', '!']).next().unwrap_or(last).trim();
    let mut rest = last.to_string();
    for filler in ["uh, ", "um, ", "hey, ", "okay, ", "ok, ", "so ", "and ", "can you ", "could you ", "please "] {
        if rest.to_lowercase().starts_with(filler) {
            rest = rest[filler.len()..].to_string();
        }
    }
    let low = rest.to_lowercase();
    // Lowercasing can change the length of some letters, and then the cut below would be wrong.
    if low.len() != rest.len() {
        return String::new();
    }
    let Some((verb, says)) = VERBS.iter().find(|(v, _)| low.strip_prefix(v).is_some_and(|r| r.starts_with(' '))) else {
        return String::new();
    };
    let mut words = vec![says.to_string()];
    for word in rest[verb.len()..].split_whitespace().take(5) {
        let plain = word.trim_end_matches(',');
        if matches!(plain.to_lowercase().as_str(), "and" | "then") {
            break;
        }
        words.push(match plain.to_lowercase().as_str() { "my" => "your".into(), "me" => "you".into(), _ => plain.into() });
        if word.ends_with(',') {
            break;
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_wait_names_the_request() {
        for (goal, says) in [("Open YouTube", "Opening YouTube"), ("Can you open my messages and read them?",
            "Opening your messages"), ("Uh, what is the latest message?", "Checking the latest message"),
            ("Thanks. Drag football to Sunday.", "Moving football to Sunday"), ("Not bad.", ""), ("", "")] {
            assert_eq!(doing(goal), says, "{goal}");
        }
    }

    #[test]
    fn receipts_are_told_from_answers() {
        for text in [
            "Opened YouTube", "Pointed at the LinkedIn search bar", "Opened TAJI's Videos tab", "Okay.", "Clicking Create",
            "All done!", "Done. Opened Notes.", "I've opened the settings", "Opened", "Opened the", "YouTube is open.",
            "Here it is. YouTube is open and your video is playing.", "Your video is playing", "Done, it's ready for you.",
            "Here's your video.", "Here",
        ] {
            assert!(is_receipt(text), "{text}");
        }
        for text in [
            "", "...", "Create menu is open: Upload video, Go live, or Create post.", "Opened it, but the page is blank",
            "Opened Chrome. The meeting starts at noon.", "It is on the left", "Opened which one?", "42", "Yes", "Paris",
            "Done, the price is high", "The capital is Paris", "YouTube is not open", "The shop is open until nine",
            "Opened the page of the shop that you asked me about in the morning today again",
        ] {
            assert!(!is_receipt(text), "{text}");
        }
    }

    #[test]
    fn questions_get_fitting_buttons() {
        for text in ["Shall I open it?", "The mail is ready. Send it to Ana?", "Use the blue one?", "Want me to save it or not?",
            "Writing with the pen needs your mouse. May I use it for a short while? Say yes, and don't touch it while I write."] {
            assert_eq!(question_labels(text), ["Yes", "No"], "{text}");
        }
        for (text, labels) in [
            ("Friday or Saturday?", vec!["Friday", "Saturday"]),
            ("I found two. Do you want the red one, or the blue one?", vec!["The red one", "The blue one"]),
            ("Which size: small, medium, or large?", vec!["Small", "Medium", "Large"]),
        ] {
            assert_eq!(question_labels(text), labels, "{text}");
        }
        for text in [
            "Opened YouTube", "Which file do you mean?", "What tab, Music or Video?", "Is it done?", "Useful?", "",
            "Should I send the long letter to everyone in the team now or wait until the morning?",
        ] {
            assert!(question_labels(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_local_command_says_open_only_when_it_was_seen() {
        let url = json!({"url": "https://www.youtube.com/"});
        assert_eq!(name_to_open("open_url", &url).as_deref(), Some("youtube"));
        for (url, name) in [
            ("https://web.whatsapp.com/", "whatsapp"), ("https://mail.google.com/", "gmail"),
            ("https://calendar.google.com/", "calendar"), ("https://docs.new", "docs"), ("https://x.com/", "x"),
        ] {
            assert_eq!(name_to_open("open_url", &json!({"url": url})).as_deref(), Some(name), "{url}");
        }
        assert_eq!(name_to_open("scroll", &json!({})), None);

        let seen = name_in_window("youtube", "YouTube - Google Chrome", "chrome.exe");
        assert_eq!(seen.as_deref(), Some("YouTube"));
        assert_eq!(name_in_window("calc", "Calculator", "ApplicationFrameHost.exe").as_deref(), Some("Calculator"));
        assert_eq!(name_in_window("spotify", "Some song", "Spotify.exe").as_deref(), Some("Spotify"));
        assert_eq!(name_in_window("youtube", "New Tab - Google Chrome", "chrome.exe"), None);
        assert_eq!(name_in_window("youtube", "youtube - Google Search", "chrome.exe"), None);

        assert_eq!(local_ending("open_url", &url, seen.as_deref(), String::new()), "YouTube is open.");
        assert_eq!(local_ending("open_url", &url, None, String::new()), "Opening youtube.com.");
        assert_eq!(local_ending("app_control", &json!({}), None, "Hid the notch.".into()), "Hid the notch.");
    }
}
