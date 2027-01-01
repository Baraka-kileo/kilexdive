//! The one question before something is sent, paid or deleted. Who gets it and the first words are read
//! from the window, not from what the AI says about it.
use buadive_providers::always_needs_a_yes;
use buadive_uia::{UiNode, UiSnapshot, UiaEngine};
use serde_json::Value;
use std::time::Duration;

/// Looking again may take this long. The question is asked without it otherwise.
const LOOK: Duration = Duration::from_millis(450);
const MOST_FILES: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub question: String,
    /// The label of the button that agrees, such as "Send".
    pub yes: String,
    /// The button that will be pressed, on the screen.
    pub near: Option<(i32, i32, i32, i32)>,
    /// Asked even with full control.
    pub always: bool,
}

/// What the window in front shows now. The steps before this one may have written the message.
pub(crate) async fn look(uia: &UiaEngine) -> Option<UiSnapshot> {
    tokio::time::timeout(LOOK, uia.look_foreground(160)).await.ok()?.ok()
}

impl Ask {
    /// The question for a step that was stopped because of `label`: the button on the screen, or what the step
    /// does when it has no button, such as "launch 'cmd'".
    pub(crate) fn about(tool: &str, args: &Value, label: &str, planned_on: Option<&UiSnapshot>, now: Option<&UiSnapshot>, full_control: bool) -> Self {
        let named = matches!(tool, "click" | "click_number" | "select" | "toggle" | "expand");
        let mut args = args.clone();
        if named && args.is_object() && args.get("name").and_then(Value::as_str).is_none_or(|n| n.trim().is_empty()) {
            args["name"] = label.into();
        }
        let says_enough = named || matches!(tool, "type_text" | "hotkey" | "recycle_files" | "repeat");
        let mut ask = Self::new(tool, &args, planned_on, now);
        ask.always |= full_control;
        if label == crate::consent::UNLABELED {
            ask.question = "Press this button? It has no name, so I can't tell what it does.".into();
            ask.yes = "Press".into();
        } else if !says_enough {
            ask.question = format!("{}?", capital(&plain(label)));
            ask.yes = "Yes".into();
        }
        ask
    }

    /// `planned_on` is the screen the step was planned on, and `now` the newest one.
    pub fn new(tool: &str, args: &Value, planned_on: Option<&UiSnapshot>, now: Option<&UiSnapshot>) -> Self {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let always = always_needs_a_yes(tool, args);
        let button = planned_on.and_then(|s| s.find_node(Some(text("id")).filter(|t| !t.is_empty()), Some(text("name")).filter(|t| !t.is_empty())));
        // The same button on the newest screen, if it moved.
        let button = button.map(|b| {
            let off = |n: &UiNode| (n.center().0 - b.center().0).abs() + (n.center().1 - b.center().1).abs();
            let same = |n: &&UiNode| n.role == b.role && n.name == b.name && !n.rect.is_empty();
            now.and_then(|s| s.nodes.iter().filter(same).min_by_key(|n| off(n))).unwrap_or(b)
        });
        let near = button.map(|b| b.rect).filter(|r| !r.is_empty()).map(|r| (r.left, r.top, r.right, r.bottom));
        let seen = now.or(planned_on);
        let nodes = seen.map_or(&[] as &[UiNode], |s| s.nodes.as_slice());
        let place = seen.map(|s| app_name(&s.window.title)).filter(|t| !t.is_empty()).map(|t| format!(" in {t}")).unwrap_or_default();

        if tool == "recycle_files" {
            return Self { question: files_question(args), yes: "Move".into(), near: None, always };
        }
        let keys = text("keys").to_lowercase().replace(' ', "");
        if tool == "hotkey" && keys.contains("delete") {
            return Self { question: format!("Delete this for good{place}?"), yes: "Delete".into(), near: None, always };
        }
        if tool == "repeat" {
            let inner = args.get("do").and_then(Value::as_array).into_iter().flatten()
                .find(|s| buadive_providers::is_consequential_step(s["tool"].as_str().unwrap_or(""), &s["args"]));
            let name = inner.and_then(|s| s["args"]["name"].as_str()).map(plain).unwrap_or_default();
            let what = if name.is_empty() { "Do this".into() } else { format!("Press **{name}**") };
            return Self { question: format!("{what} for each one in the list{place}?"), yes: "Yes".into(), near: None, always };
        }
        // The label on the screen counts, not the one in the plan.
        let label = plain(button.map_or(text("name"), |b| b.name.trim()));
        let sends = matches!(tool, "type_text" | "hotkey") || first_word(&label) == "send";
        let posts = matches!(first_word(&label).as_str(), "post" | "publish" | "comment");
        let (what, yes) = if sends && tool != "click" {
            ("Send this".to_string(), "Send".to_string())
        } else if sends || posts {
            let word = capital(&first_word(&label));
            (format!("{word} this"), word)
        } else {
            let short = label.split_whitespace().count() <= 2 && (1..=16).contains(&label.chars().count());
            (format!("Press **{label}**"), if short { label.clone() } else { "Yes".into() })
        };
        let to = sends.then(|| recipient(nodes)).flatten();
        let words = if tool == "type_text" { Some(text("text").to_owned()) } else if sends || posts { written(nodes) } else { None };
        let mut question = match to {
            Some(who) => format!("{what} to **{who}**?"),
            None => format!("{what}{place}?"),
        };
        if let Some(words) = words.map(|w| first_words(&w)).filter(|w| !w.is_empty()) {
            question += &format!("\n“{words}”");
        }
        Self { question, yes, near, always }
    }
}

fn first_word(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).unwrap_or("").to_lowercase()
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// Text from the screen without signs that would change how the question looks.
fn plain(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() || matches!(c, '*' | '`' | '#' | '|') { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&clean, 60)
}

/// At most `most` letters, ending with a whole word.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let part: String = text.chars().take(most).collect();
    let end = part.rfind(' ').filter(|at| *at > part.len() / 2).unwrap_or(part.len());
    format!("{}…", part[..end].trim_end_matches([',', '.', ' ']))
}

fn first_words(text: &str) -> String {
    let clean = text.chars().map(|c| if matches!(c, '*' | '`') { ' ' } else { c }).collect::<String>();
    cut(&clean.split_whitespace().collect::<Vec<_>>().join(" "), 80)
}

/// "Inbox - Gmail - Google Chrome" is Gmail.
fn app_name(title: &str) -> String {
    const BROWSERS: [&str; 8] = ["chrome", "edge", "firefox", "brave", "opera", "vivaldi", "chromium", "browser"];
    let title = title.replace(" — ", " - ").replace(" – ", " - ").replace(" | ", " - ");
    let parts: Vec<&str> = title.split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();
    let site = parts.iter().rev().find(|p| !BROWSERS.iter().any(|b| p.to_lowercase().contains(b)));
    plain(site.or(parts.last()).copied().unwrap_or(""))
}

fn files_question(args: &Value) -> String {
    let files = crate::executor::file_list(args);
    let names: Vec<String> = files.iter().map(|f| plain(f.rsplit(['\\', '/']).next().unwrap_or(f))).collect();
    if let [only] = names.as_slice() {
        return format!("Move **{only}** to the Recycle Bin?");
    }
    let shown = if names.len() > MOST_FILES { MOST_FILES - 1 } else { names.len() };
    let mut text = format!("Move **{} files** to the Recycle Bin?", names.len());
    for name in &names[..shown] {
        text += &format!("\n- {name}");
    }
    if shown < names.len() {
        text += &format!("\n- and {} more", names.len() - shown);
    }
    text
}

fn is_field(node: &UiNode) -> bool {
    matches!(node.role.as_str(), "edit" | "combo") && !node.is_protected
}

/// Who gets it, as the window shows it: the "To" field of a mail, or the name in "Message Ana".
fn recipient(nodes: &[UiNode]) -> Option<String> {
    const TO: [&str; 14] = ["to", "to recipients", "recipients", "recipient", "send to", "to:", "an", "à", "para", "kwa", "kepada", "destinatarios",
        "empfänger", "destinataires"];
    if let Some(field) = nodes.iter().find(|n| is_field(n) && TO.contains(&n.name.trim().trim_end_matches(':').to_lowercase().as_str())) {
        if let Some(value) = field.value.as_deref().map(plain).filter(|v| !v.is_empty()) {
            return Some(value.trim_end_matches([';', ',', ' ']).to_owned());
        }
        // Chosen people stand beside the empty box, on the same line.
        let level = |n: &UiNode| n.center().1 > field.rect.top - 6 && n.center().1 < field.rect.bottom + 6;
        let mut people: Vec<String> = Vec::new();
        for node in nodes.iter().filter(|n| !std::ptr::eq(*n, field) && !n.rect.is_empty() && level(n) && n.name.contains('@')) {
            let name = plain(&node.name);
            if !people.iter().any(|p| p.contains(&name) || name.contains(p.as_str())) {
                people.push(name);
            }
        }
        return match people.len() {
            0 => None,
            1 | 2 => Some(people.join(" and ")),
            n => Some(format!("{} and {} more", people[0], n - 1)),
        };
    }
    let boxes = || nodes.iter().filter(|n| is_field(n));
    boxes().filter(|n| n.has_focus).chain(boxes()).find_map(|n| name_in_box(&n.name))
}

/// "Message Ana Silva", "Type a message to Ana", "Reply to Ana…"
fn name_in_box(label: &str) -> Option<String> {
    let label = plain(label);
    let low = label.to_lowercase();
    if low.len() != label.len() {
        return None;
    }
    let at = ["message to ", "type to ", "reply to ", "write to ", "chat with ", "text to "].iter()
        .find_map(|lead| low.find(lead).map(|at| at + lead.len()))
        .or_else(|| low.starts_with("message ").then_some(8))?;
    let name = label[at..].trim_matches(|c: char| c.is_whitespace() || matches!(c, '…' | '.' | ':' | '"'));
    let general = ["body", "text", "box", "input", "field", "here", "this", "a", "the", "your", "everyone"];
    (!name.is_empty() && !general.contains(&first_word(name).as_str())).then(|| name.to_owned())
}

/// What is written in the box for the message.
fn written(nodes: &[UiNode]) -> Option<String> {
    const MESSAGE: [&str; 13] = ["message", "reply", "comment", "body", "post", "caption", "write", "type", "ujumbe", "mensaje", "nachricht", "pesan", "what's"];
    const OTHER: [&str; 7] = ["search", "subject", "address", "title", "to", "cc", "bcc"];
    let filled = || nodes.iter().filter(|n| {
        let name = n.name.to_lowercase();
        n.role == "edit" && !n.is_protected && n.value.as_deref().is_some_and(|v| !v.trim().is_empty())
            && !OTHER.iter().any(|w| name.split(|c: char| !c.is_alphanumeric()).next() == Some(*w))
    });
    let named = |n: &&UiNode| MESSAGE.iter().any(|w| n.name.to_lowercase().contains(w));
    filled().find(|n| n.has_focus && named(n))
        .or_else(|| filled().filter(named).max_by_key(|n| n.rect.area()))
        .or_else(|| filled().find(|n| n.has_focus))
        .and_then(|n| n.value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_uia::Rect;
    use serde_json::json;

    fn node(role: &str, name: &str, value: &str, (left, top): (i32, i32)) -> UiNode {
        UiNode {
            id: format!("e{left}-{top}"), role: role.into(), name: name.into(),
            value: (!value.is_empty()).then(|| value.into()), rect: Rect { left, top, right: left + 80, bottom: top + 30 },
            ..Default::default()
        }
    }

    fn screen(title: &str, nodes: Vec<UiNode>) -> UiSnapshot {
        let mut snap = UiSnapshot { nodes, ..Default::default() };
        snap.window.title = title.into();
        snap
    }

    #[test]
    fn a_mail_names_who_gets_it_and_how_it_begins() {
        let mail = |to: &str| screen("Inbox - Gmail - Google Chrome", vec![
            node("edit", "Search mail", "invoice", (100, 10)), node("combo", "To recipients", to, (100, 100)),
            node("edit", "Subject", "Tomorrow", (100, 140)), node("edit", "Message Body", "Hello Ana,\nI will be **ten** minutes late", (100, 200)),
            node("btn", "Send", "", (100, 400)),
        ]);
        let click = json!({"name": "Send"});
        let ask = Ask::new("click", &click, Some(&mail("")), Some(&mail("ana@example.com")));
        assert_eq!(ask.question, "Send this to **ana@example.com**?\n“Hello Ana, I will be ten minutes late”");
        assert_eq!((ask.yes.as_str(), ask.near, ask.always), ("Send", Some((100, 400, 180, 430)), false));
        // People that were chosen already stand beside the box.
        let mut chosen = mail("");
        chosen.nodes.push(node("item", "Ana Silva (ana@example.com)", "", (200, 102)));
        chosen.nodes.push(node("btn", "ana@example.com", "", (260, 102)));
        chosen.nodes.push(node("text", "me@example.com", "", (200, 300)));
        assert!(Ask::new("click", &click, Some(&chosen), None).question.starts_with("Send this to **Ana Silva (ana@example.com)**?"));
        // Nothing is made up when the window does not tell.
        assert!(Ask::new("click", &click, Some(&mail("")), None).question.starts_with("Send this in Gmail?"));
    }

    #[test]
    fn a_chat_names_the_person_and_other_boxes_do_not() {
        for (label, name) in [("Message Ana Silva", "Ana Silva"), ("Type a message to Ana…", "Ana"), ("Message #general", "#general")] {
            let label = label.replace('#', "");
            assert_eq!(name_in_box(&label).as_deref(), Some(name.trim_start_matches('#')), "{label}");
        }
        for label in ["Type a message", "Message body", "Message", "Search", "Add a comment...", "Write a message here"] {
            assert_eq!(name_in_box(label), None, "{label}");
        }
        let chat = screen("Chats", vec![node("edit", "Type a message to Ana", "", (10, 10))]);
        let ask = Ask::new("type_text", &json!({"text": "On my way", "name": "message", "press_enter": true}), Some(&chat), None);
        assert_eq!(ask.question, "Send this to **Ana**?\n“On my way”");
    }

    #[test]
    fn files_payments_and_posts_are_told_apart() {
        let files = |n: usize| json!({"paths": (0..n).map(|i| format!("C:\\Files\\{i}.pdf")).collect::<Vec<_>>()});
        assert_eq!(Ask::new("recycle_files", &files(1), None, None).question, "Move **0.pdf** to the Recycle Bin?");
        let many = Ask::new("recycle_files", &files(9), None, None).question;
        assert!(many.starts_with("Move **9 files**") && many.ends_with("- 2.pdf\n- and 6 more"), "{many}");
        let shop = screen("Basket - Shop - Mozilla Firefox", vec![node("btn", "Pay now", "", (10, 10))]);
        let pay = Ask::new("click", &json!({"name": "Pay now"}), Some(&shop), None);
        assert_eq!((pay.question.as_str(), pay.yes.as_str(), pay.always), ("Press **Pay now** in Shop?", "Pay now", true));
        let video = screen("A video - YouTube", vec![node("edit", "Add a comment...", "So good", (10, 10)), node("btn", "Comment", "", (10, 60))]);
        assert_eq!(Ask::new("click", &json!({"name": "Comment"}), Some(&video), None).question, "Comment this in YouTube?\n“So good”");
        assert_eq!(Ask::new("hotkey", &json!({"keys": "shift+delete"}), None, None).question, "Delete this for good?");
        assert!(first_words(&"many words ".repeat(20)).chars().count() <= 81);
    }

    #[test]
    fn the_question_names_the_button_that_will_really_be_pressed() {
        let shop = screen("Basket - Shop - Mozilla Firefox", vec![node("btn", "Pay now", "", (10, 10))]);
        let pay = Ask::about("click", &json!({"x": 10, "y": 10}), "Pay now", Some(&shop), None, true);
        assert!(pay.question.contains("**Pay now**") && pay.always, "{}", pay.question);
        let odd = Ask::about("click", &json!({"x": 1, "y": 1}), crate::consent::UNLABELED, Some(&shop), None, false);
        assert_eq!(odd.yes, "Press");
        let read = Ask::about("clipboard_read", &json!({}), "read the clipboard", None, None, false);
        assert_eq!((read.question.as_str(), read.yes.as_str()), ("Read the clipboard?", "Yes"));
    }
}
