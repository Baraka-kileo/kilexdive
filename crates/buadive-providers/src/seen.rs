//! Leaves out of a request what the same conversation already holds: an unchanged picture, and the
//! lines of the screen list that are still the same. Belongs to one live process, because a new one
//! has seen nothing.
use crate::types::{ChatImage, TurnRequest};
use std::hash::{DefaultHasher, Hash, Hasher};

const SCREEN: &str = "\nCURRENT SCREEN UIA DOM:\n";
const END: &str = "\nReply with ONE JSON object";
/// After this many lists of changes in a row the whole list is sent again.
const MOST_CHANGES: usize = 3;

#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    screen: Vec<String>,
    changes: usize,
    picture: Option<u64>,
}

/// Before the screen list, the list, and what follows it.
fn parts(prompt: &str) -> Option<(&str, &str, &str)> {
    let (before, rest) = prompt.split_once(SCREEN)?;
    let end = rest.rfind(END)?;
    Some((before, &rest[..end], &rest[end..]))
}

/// "e12" of a line that lists a control.
fn id(line: &str) -> Option<&str> {
    line.split_whitespace().take(2).find(|w| {
        w.strip_prefix('e').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The count line holds the time it took, which always differs.
fn is_count(line: &str) -> bool {
    line.starts_with("UI (") && line.ends_with("ms):")
}

fn changes(old: &[String], new: &[String]) -> Option<String> {
    let window = |lines: &[String]| lines.iter().find(|l| l.starts_with("WIN:")).cloned();
    if window(old).is_none() || window(old) != window(new) {
        return None;
    }
    let had: std::collections::HashSet<&str> = old.iter().map(String::as_str).collect();
    let ids: std::collections::HashSet<&str> = new.iter().filter_map(|l| id(l)).collect();
    let fresh: Vec<&str> = new.iter().map(String::as_str).filter(|l| !had.contains(l) && !is_count(l)).collect();
    let gone: Vec<&str> = old.iter().filter_map(|l| id(l)).filter(|i| !ids.contains(i)).collect();
    if fresh.is_empty() && gone.is_empty() {
        return Some("\nCURRENT SCREEN: exactly the list from my last message, same ids.\n".into());
    }
    let mut out = String::from("\nCURRENT SCREEN: the list from my last message, same ids, with these changes:\n");
    for line in fresh {
        out.push_str(line);
        out.push('\n');
    }
    if !gone.is_empty() {
        out.push_str(&format!("Gone: {}\n", gone.join(", ")));
    }
    Some(out)
}

impl Seen {
    /// The request as this conversation needs it.
    pub fn shorten(&mut self, prompt: &str, images: &[ChatImage]) -> (String, Vec<ChatImage>) {
        let mut text = prompt.to_owned();
        if let Some((before, screen, after)) = parts(prompt) {
            let lines: Vec<String> = screen.lines().map(str::to_owned).collect();
            let short = changes(&self.screen, &lines)
                .filter(|s| s.len() * 2 < screen.len() && (self.changes < MOST_CHANGES || !s.contains("with these changes")));
            match short {
                Some(short) => {
                    self.changes += usize::from(short.contains("with these changes"));
                    text = format!("{before}{short}{after}");
                }
                None => self.changes = 0,
            }
            self.screen = lines;
        }
        let mut images = images.to_vec();
        if let Some(last) = images.last() {
            let mut hash = DefaultHasher::new();
            last.base64_data.hash(&mut hash);
            let now = hash.finish();
            if images.len() == 1 && self.picture == Some(now) {
                images.clear();
                text.insert_str(0, "[PICTURE] Exactly the same as the last one you got, so it is not sent again.\n");
            }
            self.picture = Some(now);
        }
        (text, images)
    }

    /// For a conversation that keeps only the words of earlier requests.
    pub fn without_picture(mut self) -> Self {
        self.picture = None;
        self
    }
}

/// What the conversation of any AI holds. Empty while a turn runs, so that one which fails or is stopped
/// is followed by the whole screen again.
#[derive(Default)]
pub(crate) struct Held(tokio::sync::Mutex<Seen>);

impl Held {
    /// The request without what is already held. Hand the second part to `keep` once it is answered.
    pub async fn shorten(&self, req: &TurnRequest, new_conversation: bool) -> (TurnRequest, Seen) {
        let held = std::mem::take(&mut *self.0.lock().await);
        let mut seen = if new_conversation { Seen::default() } else { held };
        let (prompt, images) = seen.shorten(&req.prompt, &req.images);
        (TurnRequest { prompt, images, ..req.clone() }, seen)
    }

    pub async fn keep(&self, seen: Seen) {
        *self.0.lock().await = seen;
    }
}

/// An old request without its screen list, for a process that takes over.
pub(crate) fn without_screen(prompt: &str) -> String {
    parts(prompt).map_or_else(|| prompt.to_owned(), |(before, ..)| before.to_owned())
}

const RESULT: &str = "LAST RESULT:\n";
const RESULT_KEPT: usize = 300;

/// An answered request for the history. When the answer handed over what it found, the page it came from
/// is cut short, because the app keeps the finding and sends it along.
pub(crate) fn for_history(prompt: &str, answer: &str) -> String {
    let long = prompt.split_once(RESULT).and_then(|(before, rest)| {
        // The next block of the request starts with a bracket.
        let end = rest.find("\n[").unwrap_or(rest.len());
        let kept = rest.char_indices().nth(RESULT_KEPT).map(|(at, _)| at).filter(|at| *at < end)?;
        Some(format!("{before}{RESULT}{}... (the rest is left out here){}", &rest[..kept], &rest[end..]))
    });
    match long {
        Some(short) if !crate::stream_parser::extract_checklist(answer).facts.is_empty() => short,
        _ => prompt.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(ms: u32, title: &str, lines: &[String]) -> String {
        format!("GOAL: x\n{SCREEN}WIN: \"{title}\" (a.exe) [0,0..9,9]\nUI ({} nodes, 3 interactive, {ms}ms):\n{}\n{END} for the next action:",
            lines.len(), lines.join("\n"))
    }

    fn list(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("e{i} btn \"Button number {i}\" @({i},{i}) [inv]")).collect()
    }

    fn picture(data: &str) -> ChatImage {
        ChatImage { mime_type: "image/jpeg".into(), base64_data: data.into() }
    }

    #[test]
    fn an_unchanged_screen_is_not_sent_twice() {
        let mut seen = Seen::default();
        let first = request(12, "Mail", &list(40));
        assert_eq!(seen.shorten(&first, &[]).0, first);
        let (again, _) = seen.shorten(&request(31, "Mail", &list(40)), &[]);
        assert!(again.contains("exactly the list") && again.starts_with("GOAL: x\n") && again.contains(END), "{again}");
        assert!(again.len() * 5 < first.len(), "{} of {}", again.len(), first.len());
    }

    #[test]
    fn only_changed_lines_are_sent_and_a_new_window_is_sent_whole() {
        let mut seen = Seen::default();
        seen.shorten(&request(1, "Mail", &list(40)), &[]);
        let mut next = list(39);
        next[4] = "e5 btn \"Sent\" @(5,5) [inv]".into();
        let (short, _) = seen.shorten(&request(2, "Mail", &next), &[]);
        assert!(short.contains("e5 btn \"Sent\"") && short.contains("Gone: e40") && !short.contains("number 7"), "{short}");
        let other = request(3, "Maps", &next);
        assert_eq!(seen.shorten(&other, &[]).0, other);
        // Changes on top of changes end with a whole list.
        let whole = (0..6).filter(|i| {
            next[0] = format!("e1 btn \"Try {i}\" @(1,1) [inv]");
            seen.shorten(&request(4, "Maps", &next), &[]).0.contains("number 7")
        }).count();
        assert_eq!(whole, 1);
    }

    #[tokio::test]
    async fn a_turn_without_an_answer_is_followed_by_the_whole_screen() {
        let held = Held::default();
        let req = TurnRequest { prompt: request(1, "Mail", &list(40)), images: vec![], model: String::new(),
            effort: buadive_core::ReasoningEffort::Low, new_session: false, codex_fast: false, system_prompt: String::new() };
        let (_, seen) = held.shorten(&req, true).await;
        held.keep(seen).await;
        assert!(held.shorten(&req, false).await.0.prompt.contains("exactly the list"));
        // That one was never answered.
        let (whole, seen) = held.shorten(&req, false).await;
        assert_eq!(whole.prompt, req.prompt);
        held.keep(seen).await;
        assert_eq!(held.shorten(&req, true).await.0.prompt, req.prompt, "a new conversation");
    }

    #[test]
    fn the_same_picture_is_sent_once() {
        let mut seen = Seen::default();
        assert_eq!(seen.shorten("a", &[picture("one")]).1.len(), 1);
        let (text, images) = seen.shorten("b", &[picture("one")]);
        assert!(images.is_empty() && text.starts_with("[PICTURE]") && text.ends_with('b'));
        assert_eq!(seen.shorten("c", &[picture("two")]).1.len(), 1);
        assert_eq!(seen.shorten("d", &[picture("one")]).1.len(), 1);
        assert_eq!(Seen::default().shorten("e", &[picture("one")]).1.len(), 1, "a new conversation has seen nothing");
    }

    #[test]
    fn a_page_is_cut_short_once_its_finding_is_handed_over() {
        let prompt = format!("GOAL: x\nLAST RESULT:\n- read_file: Ferry $35 {}\n[FOUND]: 1. a: b\nReply", "word ".repeat(300));
        let short = for_history(&prompt, r#"{"finished":["1: $35"],"done":"ok"}"#);
        assert!(short.len() < 450 && short.contains("Ferry $35") && short.ends_with("\n[FOUND]: 1. a: b\nReply"), "{short}");
        assert_eq!(for_history(&prompt, r#"{"finished":[1]}"#), prompt, "nothing was handed over");
        assert_eq!(for_history("GOAL: x", r#"{"finished":["1: $35"]}"#), "GOAL: x");
    }

    #[test]
    fn old_requests_lose_only_their_screen() {
        assert_eq!(without_screen(&request(1, "Mail", &list(9))), "GOAL: x\n");
        assert_eq!(without_screen("open mail"), "open mail");
    }
}
