//! What an answer is made of, for the chat: words, a table, a graph, and cards for what was found on the web.
//! The AI only writes plain lines. How they look is decided by the app, so it works for every AI.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub note: String,
    /// Empty when the AI had no address.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Heading(String),
    Words(String),
    Table(Vec<Vec<String>>),
    /// With a picture of each.
    Cards(Vec<Card>),
    Links(Vec<Card>),
    /// A graph or another drawing, with its fence.
    Art(String),
}

/// The title of the event that holds what could be done next.
pub const NEXT: &str = "Next steps";
const MOST_CARDS: usize = 9;

pub fn site(url: &str) -> String {
    url.split_once("://").map_or("", |(_, rest)| rest).split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("").trim_start_matches("www.").to_lowercase()
}

fn fence(line: &str) -> Option<String> {
    let line = line.trim();
    line.strip_prefix("~~~").or_else(|| line.strip_prefix("```")).map(|kind| kind.trim().to_lowercase())
}

fn is_address(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://")) && site(text).contains('.') && !text.contains(char::is_whitespace)
}

/// "Lamp A | $18, light | https://shop.example/a"
fn card(line: &str) -> Option<Card> {
    let line = line.trim().trim_start_matches(['-', '*', '•']).trim().trim_matches('|').replace("**", "");
    let mut cells: Vec<&str> = line.split('|').map(str::trim).filter(|c| !c.is_empty()).collect();
    let url = cells.iter().position(|c| is_address(c)).map(|at| cells.remove(at).to_owned()).unwrap_or_default();
    let name = if cells.is_empty() { site(&url) } else { cells.remove(0).to_owned() };
    (!name.is_empty()).then(|| Card { name, note: cells.join(", "), url })
}

pub fn parts(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    fn flush(out: &mut Vec<Part>, words: &mut Vec<&str>) {
        let text = words.join("\n").trim().to_owned();
        words.clear();
        if !text.is_empty() { out.push(Part::Words(text)); }
    }
    let lines: Vec<&str> = text.trim().lines().collect();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at].trim();
        if let Some(kind) = fence(line) {
            let end = (at + 1..lines.len()).find(|i| fence(lines[*i]).is_some_and(|k| k.is_empty())).unwrap_or(lines.len());
            let inner = &lines[at + 1..end];
            let cards = || inner.iter().filter_map(|l| card(l)).take(MOST_CARDS).collect::<Vec<_>>();
            flush(&mut out, &mut words);
            match kind.as_str() {
                "cards" | "card" | "pictures" | "images" => out.push(Part::Cards(cards())),
                "links" | "link" => out.push(Part::Links(cards())),
                "" => words.extend(inner),
                kind => out.push(Part::Art(format!("~~~{kind}\n{}\n~~~", inner.join("\n")))),
            }
            at = end + 1;
            continue;
        }
        if line.len() > 2 && line.starts_with('|') && line.ends_with('|') {
            flush(&mut out, &mut words);
            // The line of dashes below the heads says nothing.
            let dashes = line.chars().all(|c| "|-: ".contains(c));
            let cells = || line.trim_matches('|').split('|').map(|c| c.trim().to_owned()).collect::<Vec<_>>();
            match out.last_mut() {
                Some(Part::Table(rows)) if at > 0 && lines[at - 1].trim().starts_with('|') => if !dashes { rows.push(cells()) },
                _ if !dashes => out.push(Part::Table(vec![cells()])),
                _ => {}
            }
        } else if let Some(head) = heading(line) {
            flush(&mut out, &mut words);
            out.push(Part::Heading(head));
        } else {
            words.push(lines[at]);
        }
        at += 1;
    }
    flush(&mut out, &mut words);
    out.retain(|p| !matches!(p, Part::Cards(c) | Part::Links(c) if c.is_empty()));
    out
}

/// A line that is bold as a whole, or begins with "#".
fn heading(line: &str) -> Option<String> {
    let bold = line.strip_prefix("**").and_then(|l| l.strip_suffix("**").or_else(|| l.strip_suffix("**.")).or_else(|| l.strip_suffix("**:"))).filter(|l| !l.contains("**"));
    let head = bold.or_else(|| line.starts_with('#').then(|| line.trim_start_matches('#'))).map(|l| l.replace("**", "").trim().to_owned())?;
    (!head.is_empty() && head.chars().count() <= 120).then_some(head)
}

/// A long line as its first sentence and short paragraphs after it. A short line stays as it is.
pub fn split_up(line: &str) -> Vec<String> {
    let line = line.trim();
    if line.chars().count() < 130 { return vec![line.to_owned()]; }
    let mut sentences: Vec<&str> = Vec::new();
    let (mut from, mut last) = (0, ' ');
    let all: Vec<(usize, char)> = line.char_indices().collect();
    for (n, &(at, c)) in all.iter().enumerate() {
        let ends = matches!(last, '.' | '!' | '?') && c == ' ' && all.get(n + 1).is_some_and(|(_, next)| next.is_uppercase() || next.is_numeric() || "\"“'([".contains(*next));
        // "Mr. Juma", "J. Nyerere" and "1. Open it" go on.
        let word = line[from..at].rsplit(' ').next().unwrap_or("").trim_end_matches('.');
        if ends && !(last == '.' && (word.chars().count() < 2 || word.chars().all(|c| c.is_ascii_digit()) && word.len() < 3 || ["Mr", "Mrs", "Ms", "Dr", "St", "vs", "No", "e.g", "i.e"].contains(&word))) {
            sentences.push(line[from..at].trim());
            from = at;
        }
        last = c;
    }
    sentences.push(line[from..].trim());
    let mut out = vec![sentences.remove(0).to_owned()];
    let mut fresh = true;
    for s in sentences {
        let part = out.last_mut().expect("the first is there");
        if fresh || part.chars().count() + s.chars().count() > 190 { out.push(s.to_owned()); fresh = false; } else { part.push(' '); part.push_str(s); }
    }
    out
}

/// "[the report](https://site.example/x)" as "the report (site.example)".
pub fn without_addresses(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(mid) = rest.find("](http") {
        let (Some(open), Some(end)) = (rest[..mid].rfind('['), rest[mid..].find(')')) else { break };
        let (name, from) = (&rest[open + 1..mid], site(&rest[mid + 2..mid + end]));
        out.push_str(&rest[..open]);
        out.push_str(name);
        if !from.is_empty() && !name.to_lowercase().contains(&from) { out.push_str(&format!(" ({from})")); }
        rest = &rest[mid + end + 1..];
    }
    out + rest
}

/// The same answer in words only, for the bar, the card on the screen and the clipboard.
pub fn in_words(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut inside: Option<bool> = None;
    for line in text.lines() {
        match (fence(line), inside) {
            (Some(kind), None) => {
                let cards = ["cards", "card", "pictures", "images", "links", "link"].contains(&kind.as_str());
                inside = Some(cards);
                if !cards { out.push(line.to_owned()); }
            }
            (Some(_), Some(cards)) => { if !cards { out.push(line.to_owned()); } inside = None; }
            (None, Some(true)) => if let Some(c) = card(line) {
                let note = if c.note.is_empty() { site(&c.url) } else { c.note };
                out.push(if note.is_empty() { format!("- {}", c.name) } else { format!("- {}: {note}", c.name) });
            },
            _ => out.push(line.to_owned()),
        }
    }
    out.join("\n")
}

/// Takes "Next: Save it as a table | Show cheaper ones" off the end of an answer.
pub fn split_next(text: &str) -> (String, Vec<String>) {
    let whole = || (text.to_owned(), Vec::new());
    let trimmed = text.trim_end();
    let (before, last) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    let line = last.replace("**", "");
    let line = line.trim().trim_start_matches(['-', '*', '•']).trim();
    let Some(rest) = line.get(..5).filter(|l| l.eq_ignore_ascii_case("next:")).map(|_| &line[5..]) else { return whole() };
    if before.trim().is_empty() { return whole(); }
    let next: Vec<String> = rest.split('|').map(|n| n.trim().trim_end_matches('.').to_owned()).filter(|n| !n.is_empty()).collect();
    if next.is_empty() || next.iter().any(|n| n.chars().count() > 60) { return whole(); }
    (before.trim_end().to_owned(), next.into_iter().take(2).collect())
}

/// An answer that is still arriving, without cards or next steps that are not complete.
pub fn arriving(text: &str) -> String {
    let open = ["~~~card", "~~~link", "~~~pict", "~~~imag"].iter().filter_map(|f| text.rfind(f)).max().filter(|at| !text[at + 3..].contains("~~~"));
    let text = open.map_or(text, |at| &text[..at]);
    let (before, last) = text.rsplit_once('\n').unwrap_or(("", text));
    let begins = last.trim().to_lowercase();
    let next = !before.is_empty() && !begins.is_empty() && ("next:".starts_with(&begins) || begins.starts_with("next:"));
    in_words(if next { before } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOUND: &str = "**The best cheap one is Lamp A**\nAll three are in stock.\n~~~cards\nLamp A | $18 | light | https://www.shop.example/a?x=1\n- **Lamp B** | https://other.example/b\nLamp C\n~~~\n| | A | B |\n|---|---|---|\n| Price | 18 | 25 |\n~~~bars\nA: 18\nB: 25\n~~~";

    #[test]
    fn an_answer_is_taken_apart() {
        let all = parts(FOUND);
        assert_eq!(all[0], Part::Heading("The best cheap one is Lamp A".into()));
        assert_eq!(all[1], Part::Words("All three are in stock.".into()));
        let Part::Cards(cards) = &all[2] else { panic!("{all:?}") };
        assert_eq!((cards[0].name.as_str(), cards[0].note.as_str(), cards[0].url.as_str()), ("Lamp A", "$18, light", "https://www.shop.example/a?x=1"));
        assert_eq!((cards[1].name.as_str(), site(&cards[1].url).as_str()), ("Lamp B", "other.example"));
        assert!(cards[2].url.is_empty() && cards.len() == 3);
        assert_eq!(all[3], Part::Table(vec![vec!["".into(), "A".into(), "B".into()], vec!["Price".into(), "18".into(), "25".into()]]));
        assert_eq!(all[4], Part::Art("~~~bars\nA: 18\nB: 25\n~~~".into()));
        assert_eq!(parts("Just words.\n- one\n- two"), [Part::Words("Just words.\n- one\n- two".into())]);
        assert_eq!(parts("~~~links\njavascript:alert(1)\n~~~").len(), 1, "it stays words and is no address");
        assert!(matches!(&parts("~~~links\nGame | file:///c:/x\n~~~")[0], Part::Links(c) if c[0].url.is_empty()));
    }

    #[test]
    fn the_bar_and_the_voice_get_words() {
        let words = in_words(FOUND);
        assert!(words.contains("- Lamp A: $18, light") && words.contains("- Lamp B: other.example") && !words.contains("https://") && !words.contains("~~~cards"));
        assert!(words.contains("~~~bars\nA: 18"), "the card on the screen draws this itself");
        assert_eq!(in_words("No cards here."), "No cards here.");
        assert_eq!(without_addresses("See [the report](https://www.site.example/x?y=1) and [b"), "See the report (site.example) and [b");
    }

    #[test]
    fn long_words_become_short_paragraphs() {
        assert_eq!(split_up("It is open. All done."), ["It is open. All done."]);
        let long = "The best place is Kariakoo market. Mr. Juma sells them from 1. May on, and the price is 3.50 there. You can also go to Mlimani City. It is clean but costs more. The bus takes 20 minutes, and a taxi about half of that time.";
        let parts = split_up(long);
        assert_eq!(parts[0], "The best place is Kariakoo market.");
        assert!(parts.len() > 2 && parts[1].starts_with("Mr. Juma sells them from 1. May on"), "{parts:?}");
        assert_eq!(parts.join(" "), long, "not a word is lost");
    }

    #[test]
    fn next_steps_come_off_the_end() {
        let (text, next) = split_next("It is $18.\n**Next:** Save it as a table | Show cheaper ones. | A third");
        assert_eq!((text.as_str(), next), ("It is $18.", vec!["Save it as a table".to_owned(), "Show cheaper ones".to_owned()]));
        for text in ["Next: open it", "Is it the next: one?", "First do this.\nNext, press Save.", "One\nNext: a very long sentence that explains what the user has to do by hand on the next page"] {
            assert_eq!(split_next(text), (text.to_owned(), Vec::new()));
        }
    }

    #[test]
    fn half_an_answer_shows_no_signs() {
        assert_eq!(arriving("Three lamps.\n~~~cards\nLamp A | $1"), "Three lamps.");
        assert_eq!(arriving("It is $18.\nNex"), "It is $18.");
        assert_eq!(arriving("It is $18.\nNext: Save"), "It is $18.");
        assert_eq!(arriving("It is $18."), "It is $18.");
    }
}
