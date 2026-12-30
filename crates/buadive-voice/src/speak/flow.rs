//! Cuts an answer into pieces to say while it is still being written.
use super::plain_words;

const MOST_SENTENCES: usize = 2;
const MOST_CHARS: usize = 220;
/// The first piece is short so that it is heard soon. The next ones are made while it plays, and longer
/// ones sound better.
const FIRST: usize = 18;
const NEXT: usize = 45;
/// The second one has only the short first one to be made in.
const SECOND: usize = 26;
/// A sentence this long may be cut before a joining word too.
const LONG: usize = 60;
const LONG_SECOND: usize = 40;
/// "Done." does not count as a sentence, and is said together with the next one.
const SHORT: usize = 12;
/// A sentence whose end is not known yet may only be started before this.
const SAFE: usize = 120;

#[derive(Default, Clone)]
pub struct Flow {
    said: Vec<String>,
    /// Words, letters and sentences up to the end of each piece.
    cuts: Vec<(usize, usize, usize)>,
    chars: usize,
    sentences: usize,
    done: bool,
    /// Says all of it, however long.
    long: bool,
    /// The text arrives slower than it is spoken, so a sentence is only given when all of it is there.
    pub(super) patient: bool,
}

pub(super) fn sentence_ends(word: &str) -> bool {
    let bare = word.trim_end_matches(['"', '\'', ')', '”', '’']);
    if bare.ends_with(['!', '?']) {
        return true;
    }
    let Some(before) = bare.strip_suffix('.') else { return false };
    // "Dr. Smith", "e.g. this" and "J. Smith" go on.
    !matches!(before.to_lowercase().as_str(), "mr" | "mrs" | "ms" | "dr" | "st" | "vs" | "e.g" | "i.e" | "approx")
        && !(before.chars().count() == 1 && before.chars().all(char::is_uppercase) && before != "I")
}

fn pauses(word: &str) -> bool {
    sentence_ends(word) || word.ends_with([',', ':', ';'])
}

fn joins(word: &str) -> bool {
    matches!(word, "and" | "but" | "because" | "so" | "which" | "while" | "when" | "if" | "or" | "then")
}

fn length(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count() + 1).sum()
}

fn same(a: &str, b: &str) -> bool {
    a == b || plain_words(a) == plain_words(b)
}

impl Flow {
    /// All pieces of a text that somebody chose to have explained.
    pub(super) fn whole_part(text: &str) -> Vec<String> {
        Self { long: true, ..Self::default() }.more(text, true).unwrap_or_default()
    }

    /// The pieces that can be said now and were not given before. `text` is the answer so far, and
    /// `whole` means that it is all there. `None`: it no longer begins with what was already said.
    pub fn more(&mut self, text: &str, whole: bool) -> Option<Vec<String>> {
        let words = words_of(text, whole);
        if words.len() < self.said.len() || self.said.iter().zip(&words).any(|(a, b)| !same(a, b)) {
            return None;
        }
        let mut out = Vec::new();
        while !self.done {
            let rest = &words[self.said.len()..];
            let Some(take) = self.next(rest, whole) else { break };
            let mut piece = rest[..take].join(" ");
            let ends = sentence_ends(&rest[take - 1]);
            if !pauses(&rest[take - 1]) {
                piece.push(if take == rest.len() && whole { '.' } else { ',' });
            }
            self.chars += length(&rest[..take]);
            self.sentences += usize::from(ends && self.chars > SHORT);
            self.said.extend_from_slice(&rest[..take]);
            self.cuts.push((self.said.len(), self.chars, self.sentences));
            self.done |= self.sentences >= MOST_SENTENCES && !self.long;
            out.push(piece);
        }
        // A question at the end of a long answer is what the user has to know.
        if whole && let Some(question) = last_question(&words[self.said.len()..]) {
            self.said = words;
            self.cuts.push((self.said.len(), self.chars, self.sentences));
            out.push(question);
        }
        Some(out)
    }

    /// Only the first `pieces` were really heard. The others can be given again.
    pub(super) fn back_to(&mut self, pieces: usize) {
        if pieces < self.cuts.len() {
            self.cuts.truncate(pieces);
            let (words, chars, sentences) = self.cuts.last().copied().unwrap_or_default();
            self.said.truncate(words);
            (self.chars, self.sentences, self.done) = (chars, sentences, false);
        }
    }

    /// Whether this may become the text that was said so far, or goes on from it. `Some(false)`: it is not
    /// that long yet.
    pub(super) fn agrees(&self, text: &str, whole: bool) -> Option<bool> {
        let words = words_of(text, whole);
        self.said.iter().zip(&words).all(|(a, b)| same(a, b)).then_some(words.len() >= self.said.len())
    }

    /// How many of these words make the next piece.
    fn next(&mut self, rest: &[String], whole: bool) -> Option<usize> {
        let first = self.said.is_empty();
        let (least, long) = match self.cuts.len() {
            0 => (FIRST, LONG),
            1 => (SECOND, LONG_SECOND),
            _ => (NEXT, LONG),
        };
        // Where the sentence ends, counting very short ones to the next.
        let mut len = 0;
        let mut end = None;
        let mut full = None;
        for (i, word) in rest.iter().enumerate() {
            len += word.chars().count() + 1;
            if self.chars + len > MOST_CHARS + 1 && !self.long {
                full = Some(i);
                break;
            }
            if sentence_ends(word) {
                end = Some(i + 1);
                if len > if first { FIRST } else { SHORT } {
                    break;
                }
            }
        }
        if full.is_some() && self.sentences > 0 && end.is_none() {
            // It does not fit, and half of it would only confuse.
            self.done = true;
            return None;
        }
        if full.is_some() && let Some(end) = end {
            self.done = true;
            return Some(end);
        }
        let reach = end.or(full).unwrap_or(rest.len());
        let sure = end.is_some() || full.is_some() || whole;
        let mut len = 0;
        for i in 0..reach {
            len += rest[i].chars().count() + 1;
            let left = reach - i - 1;
            let cut = pauses(&rest[i]) && len > least
                || len > long && left > 3 && joins(&rest[i + 1]) && !joins(&rest[i]);
            if cut && (sure || !self.patient && self.chars + len <= SAFE) {
                return Some(i + 1);
            }
        }
        if full.is_some() {
            // What was said so far ends at a pause already.
            self.done = true;
            return (first && reach > 0).then_some(reach);
        }
        let ready = end.is_some_and(|_| length(&rest[..reach]) > if first { FIRST } else { SHORT }) || whole;
        (ready && reach > 0).then_some(reach)
    }
}

fn last_question(rest: &[String]) -> Option<String> {
    rest.last().filter(|w| w.trim_end_matches(['"', ')']).ends_with('?'))?;
    let from = rest[..rest.len() - 1].iter().rposition(|w| sentence_ends(w)).map_or(0, |i| i + 1);
    let question = rest[from..].join(" ");
    (question.chars().count() <= 90).then_some(question)
}

/// A line of a list, a table, a heading or code. The user reads those.
fn only_to_read(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    let number = first.strip_suffix(['.', ')']).is_some_and(|n| n.len() < 3 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let rest = line[first.len()..].trim();
    // Without anything behind it the number may be the answer.
    (number && !rest.is_empty())
        || (!first.is_empty() && first.chars().all(|c| c == '#'))
        || matches!(first, "-" | "*" | "+" | "•" | "–" | "☐" | "☑" | "✓" | "✔" | "✅" | ">" | "[" | "[]" | "[x]")
        || line.starts_with(['{', '}', '|', '•', '☐', '☑', '✓', '✔', '✅'])
        || line.starts_with("[{") || line.starts_with("[\"") || line.starts_with("</")
        || (line.starts_with('"') && line.contains("\":"))
}

fn is_code(word: &str) -> bool {
    word.contains("://") || word.starts_with("www.") || word.contains('\\') || word.contains("()") || word.contains("::")
        || word.contains("=>") || word.contains("==") || word.contains("</") || word.contains(['{', '}'])
}

/// The words worth hearing, without markdown, addresses, lists and code. A word that may still grow is
/// left out until the text is whole, so what this returns only ever grows.
fn words_of(text: &str, whole: bool) -> Vec<String> {
    let settled = if whole { text } else { &text[..text.rfind(char::is_whitespace).unwrap_or(0)] };
    let after = if whole { "" } else { &text[settled.len()..] };
    let mut words: Vec<String> = Vec::new();
    let mut code = false;
    let mut lines = settled.split('\n').peekable();
    while let Some(line) = lines.next() {
        let ended = lines.peek().is_some() || whole || after.starts_with('\n');
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            code = !code;
            continue;
        }
        // One word alone may be the sign of a list whose text has not come yet.
        if code || only_to_read(line) || (!ended && line.split_whitespace().nth(1).is_none() && only_to_read(&format!("{line} x"))) {
            continue;
        }
        let from = words.len();
        for word in line.split_whitespace() {
            // "[the report](https://...)" keeps its words.
            let word = match word.split_once("](") {
                Some((name, rest)) if rest.contains(')') => {
                    format!("{name}{}", rest.rsplit_once(')').map_or("", |(_, sign)| sign))
                }
                _ => word.to_owned(),
            };
            if is_code(&word) {
                continue;
            }
            let word: String = word.chars().filter(|c| !matches!(c, '*' | '`' | '_' | '[' | ']' | '#')).collect();
            if word.chars().any(char::is_alphanumeric) {
                words.push(word);
            } else if words.len() > from && let Some(last) = words.last_mut()
                && !pauses(last)
                && word.chars().any(|c| matches!(c, '-' | '–' | '—'))
            {
                // A dash is a short pause.
                last.push(',');
            }
        }
        // A new line is a pause too.
        if ended && words.len() > from && let Some(last) = words.last_mut()
            && !last.ends_with(['.', '!', '?', ',', ':', ';'])
        {
            last.push('.');
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str) -> String {
        Flow::default().more(text, true).unwrap().join(" ")
    }

    /// The pieces, and how much of the text was there when each could be said.
    fn typed(text: &str) -> Vec<(String, usize)> {
        let mut flow = Flow::default();
        let mut out = Vec::new();
        for (i, c) in text.char_indices() {
            let now = &text[..i + c.len_utf8()];
            out.extend(flow.more(now, false).expect(now).into_iter().map(|p| (p, now.len())));
        }
        out.extend(flow.more(text, true).unwrap().into_iter().map(|p| (p, text.len())));
        out
    }

    #[test]
    fn only_words_worth_hearing_are_said() {
        for (text, said) in [
            ("**YouTube** is `open`", "YouTube is open."),
            ("See [the report](https://a.example/x?y=1) now.", "See the report now."),
            ("See [this](https://a.example/x).", "See this."),
            ("Done. More at https://example.com/a/b", "Done. More at."),
            ("Two things to buy:\n- Milk\n- Eggs\n1. Flour\n☐ Salt", "Two things to buy:"),
            ("# Result\nIt is ready.", "It is ready."),
            ("Rent takes the most.\n~~~bars\nRent: 300\nFood: 210\n~~~", "Rent takes the most."),
            ("Run this:\n```\nlet x = 1;\n```\nThen press Enter.", "Run this: Then press Enter."),
            ("{\"a\": 1,\n\"b\": 2}", ""),
            ("Ready - shall I send it?", "Ready, shall I send it?"),
            ("It costs 3.50 today. It was 4 before. It may drop.", "It costs 3.50 today. It was 4 before."),
            ("42", "42."),
            ("Yes.", "Yes."),
            ("Ask Dr. Smith about it. He knows this well. Really.", "Ask Dr. Smith about it. He knows this well."),
            ("It costs 3.50 today. It was 4 before. It may drop. Shall I buy it?", "It costs 3.50 today. It was 4 before. Shall I buy it?"),
            ("  \n ** ", ""),
        ] {
            assert_eq!(whole(text), said, "{text}");
        }
    }

    #[test]
    fn long_answers_are_cut_at_a_sentence_or_a_word() {
        assert_eq!(whole(&format!("Short one. {}", "word ".repeat(100))), "Short one.");
        let endless = whole(&"word ".repeat(100));
        assert!(endless.len() <= MOST_CHARS + 2 && endless.ends_with("word,"), "{endless}");
        assert!(whole(&"é".repeat(500)).is_empty(), "one endless word is not said");
    }

    #[test]
    fn the_first_words_are_said_while_the_rest_is_written() {
        let text = "The museum is open today, and the last visitors go in at five. Tickets cost twelve euros, or eight for students. More follows here.";
        let pieces = typed(text);
        assert_eq!(pieces[0].0, "The museum is open today,");
        assert!(pieces[0].1 < 30, "{pieces:?}");
        let all = pieces.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(all, "The museum is open today, and the last visitors go in at five. Tickets cost twelve euros, or eight for students.");
    }

    #[test]
    fn typed_or_at_once_no_word_is_doubled_or_lost() {
        for text in [
            "Yes. It opens at nine, and closes at six - every day. Shall I book it?",
            "Here are the steps:\n1. Open it\n2. Press save\nThat is all you need to do today.",
            "Done. More at https://example.com/a/b and in the help",
            "The first train leaves at six and the next one follows at seven because of the works on the line this week. It is late.",
            "He said \"wait\" and left. 2026 was better (by far), I think.",
            "See [the long report](https://a.example/x) now, it has the numbers. Good?",
        ] {
            let typed: Vec<String> = typed(text).into_iter().map(|p| p.0).collect();
            let plain = |s: &str| plain_words(s).join(" ");
            assert_eq!(plain(&typed.join(" ")), plain(&whole(text)), "{typed:?}");
        }
        assert!(typed("- Milk\n- Eggs\n12. Flour").is_empty());
    }

    #[test]
    fn a_slow_writer_is_not_spoken_ahead_of() {
        let mut flow = Flow { patient: true, ..Flow::default() };
        assert!(flow.more("The museum is open today, and the last ", false).unwrap().is_empty());
        let pieces = flow.more("The museum is open today, and the last visitors go in at five. It ", false).unwrap();
        assert_eq!(pieces.concat(), "The museum is open today,and the last visitors go in at five.");
    }

    #[test]
    fn what_was_not_heard_is_given_again() {
        let text = "The museum is open today, and the last visitors go in at five. Tickets cost twelve euros.";
        let mut flow = Flow::default();
        let all = flow.more(text, true).unwrap();
        assert!(all.len() > 2);
        flow.back_to(1);
        assert_eq!(flow.agrees("The museum ", false), Some(false));
        assert_eq!(flow.agrees("The museum is open today, and ", false), Some(true));
        assert_eq!(flow.agrees("The shop ", false), None);
        assert_eq!(flow.more(text, true).unwrap(), all[1..]);
        flow.back_to(0);
        assert_eq!(flow.more(text, true).unwrap(), all);
    }

    #[test]
    fn a_changed_answer_is_noticed() {
        let mut flow = Flow::default();
        assert_eq!(flow.more("The museum is open today, and ", false).unwrap().len(), 1);
        assert!(flow.more("The museum is closed today, sorry", false).is_none());
        assert!(flow.more("", false).is_none());
        // Another sign at the end is not a change.
        assert_eq!(flow.more("The museum is open today. Go now.", true).unwrap(), ["Go now."]);
    }
}
