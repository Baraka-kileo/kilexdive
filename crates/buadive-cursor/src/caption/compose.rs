//! Gives an answer its form: the fact that was asked for is large, facts of one kind stand in rows, and the
//! rest is quieter. This only looks at the words, so it works for every AI and costs no tokens. When it is
//! not sure, the words stay as they are. No word that says something is left out.
use super::*;

pub(super) const BIG: f32 = 38.;
/// How high the line with the large fact is, and where its letters stand.
pub(super) const TALL: f32 = 48.;
const SMALL: f32 = 14.5;
const LONGEST_VALUE: usize = 14;
const LONGEST_UNIT: usize = 24;
/// Least space between a name and its value.
const APART: f32 = 28.;

#[derive(Debug, PartialEq, Default)]
struct Fact {
    label: String,
    value: String,
    unit: String,
    /// What else the line says.
    rest: Vec<String>,
}

fn has_digit(word: &str) -> bool {
    word.chars().any(|c| c.is_ascii_digit())
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn clean(line: &str) -> String {
    line.replace("**", "").replace('`', "").trim().to_owned()
}

/// The value at the start of a text such as "TZS 3,608 per litre, since 2 December".
fn amount(text: &str) -> Option<(String, String, Vec<String>)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let currency = |w: &str| w.chars().count() <= 4 && w.chars().next().is_some_and(|c| c.is_uppercase() || !c.is_alphanumeric());
    let number = if has_digit(words.first()?) { 0 } else if currency(words[0]) && words.get(1).is_some_and(|w| has_digit(w)) { 1 } else { return None };
    if text.chars().count() <= LONGEST_VALUE && words.len() <= 3 && ![", ", "(", "; "].iter().any(|sign| text.contains(sign)) || words.len() == number + 1 {
        return (text.chars().count() <= LONGEST_VALUE).then(|| (text.to_owned(), String::new(), Vec::new()));
    }
    let mut end = number + 1;
    while words.get(end).is_some_and(|w| ["million", "billion", "trillion", "%", "°C", "°F", "am", "pm", "AM", "PM", "km", "kg", "m", "cm"].contains(&w.trim_end_matches([',', ';']))) {
        end += 1;
    }
    let value = words[..end].join(" ");
    let after = words[end..].join(" ");
    let (value, unit, extra) = match value.strip_suffix([',', ';']) {
        Some(value) => (value.to_owned(), String::new(), after),
        None => {
            let cut = [", ", "; ", "("].iter().filter_map(|sign| after.find(sign)).min().unwrap_or(after.len());
            let extra = after[cut..].trim_start_matches([',', ';', ' ']);
            // Brackets that hold all of it are not needed on a line of its own.
            let extra = extra.strip_prefix('(').and_then(|e| e.strip_suffix(')')).filter(|e| !e.contains(['(', ')'])).unwrap_or(extra);
            (value, after[..cut].trim().to_owned(), extra.to_owned())
        }
    };
    // "3 of 5 passed" and "2 to 4 hours" must stay together.
    let whole = !has_digit(&unit) && unit.chars().count() <= LONGEST_UNIT && value.chars().count() <= LONGEST_VALUE;
    whole.then(|| (value, unit, if extra.is_empty() { Vec::new() } else { vec![capital(&extra)] }))
}

/// The fact in the first line, if there is just one and it is clear.
fn fact(line: &str) -> Option<Fact> {
    if line.starts_with(['#', '|']) || marked(line).0.is_some() || line.chars().any(|c| ('\u{0590}'..'\u{0900}').contains(&c) || c >= '\u{fb1d}') {
        return None;
    }
    let line = clean(line);
    let (first, more) = line.split_once(". ").unwrap_or((&line, ""));
    let first = first.trim_end_matches('.');
    let parts = first.split_once(": ").map(|(a, b)| (a, b, true)).or_else(|| {
        [" is ", " are ", " ni "].iter().filter_map(|w| first.find(w).map(|at| (at, w.len()))).min()
            .map(|(at, len)| (&first[..at], &first[at + len..], false))
    });
    let (label, mut tail, colon) = parts.unwrap_or(("", first, false));
    if label.chars().count() > 40 || label.contains(", ") {
        return None;
    }
    let mut label = if ["it", "that", "this", "they", "there", "answer", "the answer", "hiyo", "hii"].contains(&label.to_lowercase().as_str()) { String::new() } else { label.to_owned() };
    for about in ["about ", "around ", "nearly ", "almost ", "over ", "under ", "up to ", "at least ", "kama ", "karibu "] {
        let starts = tail.get(..about.len()).is_some_and(|start| start.eq_ignore_ascii_case(about));
        if starts {
            tail = &tail[about.len()..];
            label = if label.is_empty() { capital(about.trim()) } else { format!("{label}, {}", about.trim()) };
            break;
        }
    }
    let mut found = match amount(tail) {
        Some((value, unit, rest)) => Fact { label, value, unit, rest },
        // "Capital of Australia: Canberra"
        None if colon && label.contains(' ') && tail.chars().count() <= 16 && tail.split(' ').count() <= 2 && tail.starts_with(char::is_uppercase) =>
            Fact { label, value: tail.to_owned(), ..Fact::default() },
        None => return None,
    };
    if !more.is_empty() {
        found.rest.push(more.to_owned());
    }
    Some(found)
}

/// "Petrol: TZS 3,608", and whether it was an item of a list.
fn pair(line: &str) -> Option<(String, String, bool)> {
    let (mark, words) = marked(line);
    if matches!(mark, Some(Mark::Number(_))) || line.starts_with('#') {
        return None;
    }
    let (name, value) = if line.starts_with('|') {
        let cells: Vec<_> = line.split('|').map(clean).filter(|c| !c.is_empty()).collect();
        let [name, value] = cells.as_slice() else { return None };
        (name.clone(), value.clone())
    } else {
        let line = clean(words);
        let (name, value) = line.split_once(": ")?;
        (name.trim().to_owned(), value.trim().trim_end_matches('.').to_owned())
    };
    let short = !name.is_empty() && !value.is_empty() && name.chars().count() <= 24 && value.chars().count() <= 22;
    short.then_some((name, value, mark.is_some() || line.starts_with('|')))
}

fn arrow(line: &str) -> Option<Mark> {
    let first = line.split_whitespace().next()?.to_lowercase();
    match first.as_str() {
        "down" | "lower" | "cheaper" | "imeshuka" | "chini" => Some(Mark::Arrow(false)),
        "up" | "higher" | "imepanda" | "juu" => Some(Mark::Arrow(true)),
        _ => None,
    }
}

fn word(text: &str, x: f32, size: f32, bold: bool, soft: bool) -> Word {
    Word { text: text.to_owned(), bold, x, size, soft }
}

/// Lays an answer out, with its pictures. `whole`: all of it is there, so it may be as narrow as its longest
/// line.
pub(super) fn compose(text: &str, width: f32, limit: usize, whole: bool) -> Vec<Line> {
    if !picture::any(text) {
        return compose_words(text, width, limit, whole, true);
    }
    let mut lines: Vec<Line> = Vec::new();
    let (mut below, mut used) = (0., 0);
    let pieces = picture::pieces(text, limit);
    // With a picture, that is the main thing and not a number in its title.
    let only_words = !pieces.iter().any(|p| matches!(p, picture::Piece::Art(_)));
    for piece in pieces {
        if used >= limit { break }
        let top = below + if lines.is_empty() { 0. } else { GAPS.0 + 3. };
        let new = match piece {
            picture::Piece::Text(text) => compose_words(&text, width, limit - used, whole, only_words),
            picture::Piece::Art(art) => {
                let edge = Word { text: String::new(), bold: false, x: art.width, size: SIZE, soft: false };
                vec![Line { words: vec![edge], mark: None, top: 0., tall: art.tall, row: false, art: Some(std::sync::Arc::new(art)) }]
            }
        };
        used += new.iter().map(|l| l.art.as_ref().map_or(1, |art| picture::lines_of(art))).sum::<usize>();
        lines.extend(new.into_iter().map(|mut line| { line.top += top; line }));
        below = lines.last().map_or(0., |l| l.top + l.tall);
    }
    lines
}

/// `first`: the answer begins here, so the fact that was asked for may be in it.
fn compose_words(text: &str, width: f32, limit: usize, whole: bool, first: bool) -> Vec<Line> {
    let rows: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !only_signs(l)).collect();
    let fits = |(name, value, _): &(String, String, bool)| measure_text(name, SIZE, inter(false)) + APART + measure_text(value, SIZE, inter(true)) <= width;
    let pairs: Vec<_> = rows.iter().map(|l| pair(l).filter(&fits)).collect();
    let together = |i: usize| pairs[i].is_some() && (i > 0 && pairs[i - 1].is_some() || pairs.get(i + 1).is_some_and(Option::is_some));
    let mut lines: Vec<Line> = Vec::new();
    let mut below = 0.;
    let mut quiet = false;
    let mut widest_row = 0f32;
    // Text that keeps its usual form.
    let mut plain = String::new();
    let add_text = |lines: &mut Vec<Line>, below: &mut f32, text: &str, quiet: bool| {
        if text.is_empty() || lines.len() >= limit { return }
        let mark = if quiet { arrow(text) } else { None };
        let aside = if mark.is_some() { INDENT } else { 0. };
        let (size, gap) = (if quiet { SMALL } else { SIZE }, if lines.is_empty() { 0. } else { GAPS.0 });
        let mut new = layout_in(text, width - aside, limit - lines.len(), size, quiet);
        for line in &mut new {
            line.top += *below + gap;
            line.words.iter_mut().for_each(|w| w.x += aside);
        }
        if let Some(first) = new.first_mut() && mark.is_some() { first.mark = mark; }
        if let Some(last) = new.last() { *below = last.top + last.tall; }
        lines.extend(new);
    };
    for (i, row) in rows.iter().enumerate() {
        if together(i) && lines.len() < limit {
            add_text(&mut lines, &mut below, &std::mem::take(&mut plain), quiet);
            let Some((name, value, listed)) = &pairs[i] else { continue };
            let top = below + if lines.is_empty() { 0. } else { GAPS.1 + 1. };
            let name = word(name, 0., SIZE, false, true);
            let value = word(value, 0., SIZE, true, false);
            widest_row = widest_row.max(name.width() + APART + value.width());
            lines.push(Line { words: vec![name, value], mark: listed.then_some(Mark::Row), top, tall: LINE, row: true, art: None });
            (below, quiet) = (top + LINE, true);
            continue;
        }
        let fact = if i == 0 && first { fact(row) } else { None };
        if let Some(fact) = fact && word(&fact.value, 0., BIG, true, false).width() <= width {
            if !fact.label.is_empty() {
                add_text(&mut lines, &mut below, &fact.label, true);
                below -= 2.;
            }
            let mut words = vec![word(&fact.value, 0., BIG, true, false)];
            let mut rest = fact.rest;
            if !fact.unit.is_empty() {
                let unit = word(&fact.unit, words[0].width() + 9., SIZE, false, true);
                if unit.x + unit.width() <= width { words.push(unit) } else { rest.insert(0, capital(&fact.unit)) }
            }
            lines.push(Line { words, mark: None, top: below, tall: TALL, row: false, art: None });
            below += TALL - 4.;
            quiet = true;
            for more in rest {
                add_text(&mut lines, &mut below, &more, true);
            }
            continue;
        }
        if quiet && marked(row).0.is_none() {
            add_text(&mut lines, &mut below, &std::mem::take(&mut plain), quiet);
            add_text(&mut lines, &mut below, row, true);
        } else {
            plain.push_str(row);
            plain.push('\n');
        }
    }
    add_text(&mut lines, &mut below, &plain, quiet);
    // Values stand below each other at the right.
    let others = lines.iter().filter(|l| !l.row).map(Line::right).fold(0., f32::max);
    let right = if whole { others.max(widest_row).min(width) } else { width };
    for line in lines.iter_mut().filter(|l| l.row) {
        if let Some(value) = line.words.last_mut() { value.x = right - value.width(); }
    }
    lines
}

/// Whether enough of an arriving answer is there to know its form.
pub(super) fn form_is_known(text: &str) -> bool {
    text.trim_start().matches('\n').count() >= 2 || text.chars().count() > 160
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(line: &str) -> Option<[String; 3]> {
        fact(line).map(|f| [f.label, f.value, f.unit])
    }

    #[test]
    fn the_fact_that_was_asked_for_is_found() {
        for (line, label, value, unit) in [
            ("Petrol in Dar es Salaam: TZS 3,608 per litre.", "Petrol in Dar es Salaam", "TZS 3,608", "per litre"),
            ("Petrol is **TZS 3,608** a litre today", "Petrol", "TZS 3,608", "a litre today"),
            ("It is 26 °C in Dar es Salaam", "", "26 °C", "in Dar es Salaam"),
            ("There are 19 videos", "", "19 videos", ""),
            ("Independence Day: 9 December", "Independence Day", "9 December", ""),
            ("The trip is about 9 hours by bus", "The trip, about", "9", "hours by bus"),
            ("Capital of Australia: Canberra", "Capital of Australia", "Canberra", ""),
            ("Bei ya petroli ni TZS 3,608 kwa lita", "Bei ya petroli", "TZS 3,608", "kwa lita"),
            ("42", "", "42", ""),
        ] {
            assert_eq!(seen(line), Some([label.into(), value.into(), unit.into()]), "{line}");
        }
    }

    #[test]
    fn what_is_not_one_clear_fact_stays_as_it_is() {
        for line in ["Rain comes from water vapour cooling.", "The file is missing", "It is 3 of 5 tests that passed", "- Petrol: TZS 3,608",
            "I could not find it.", "The meeting is between 2 and 4 in the afternoon", "Error: timeout", "# 42", "The price is not known",
            "The petrol price that EWURA allows in the whole region is TZS 3,608"] {
            assert_eq!(seen(line), None, "{line}");
        }
    }

    fn said(lines: &[Line]) -> String {
        lines.iter().flat_map(|l| &l.words).map(|w| w.text.clone()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn nothing_that_was_said_is_lost() {
        let text = "Petrol in Dar es Salaam: TZS 3,608 per litre, highest allowed (EWURA). Since 2 December.\nDown TZS 475 from November.\n- Source: EWURA";
        let lines = compose(text, WIDTH, MAX_LINES, true);
        let all = said(&lines).to_lowercase();
        for part in ["petrol in dar es salaam", "tzs 3,608", "per litre", "highest allowed (ewura)", "since 2 december", "down tzs 475 from november", "source: ewura"] {
            assert!(all.contains(part), "{part} in {all}");
        }
        assert_eq!(lines.iter().filter(|l| l.tall == TALL).count(), 1);
        assert!(lines.iter().any(|l| l.mark == Some(Mark::Arrow(false))));
        assert!(lines.windows(2).all(|l| l[1].top >= l[0].top + l[0].tall - 5.), "{lines:?}");
        assert!(lines.iter().all(|l| l.right() <= WIDTH + 0.1));
    }

    #[test]
    fn facts_of_one_kind_stand_in_rows() {
        for text in ["Petrol: TZS 3,608\nDiesel: TZS 3,420\nPrices since 2 December", "| Petrol | TZS 3,608 |\n|---|---|\n| Diesel | TZS 3,420 |"] {
            let lines = compose(text, WIDTH, MAX_LINES, true);
            assert!(lines[0].row && lines[1].row && lines.iter().all(|l| l.tall == LINE));
            assert!((lines[0].right() - lines[1].right()).abs() < 0.1 && lines[0].right() < WIDTH, "values end at one edge");
        }
        let list = compose("- Big cats: they sleep\n- Dogs: they run", WIDTH, MAX_LINES, true);
        assert_eq!(items(&list).len(), 2, "each still has its place on the screen");
        assert!(compose("One: 1", WIDTH, MAX_LINES, false).iter().all(|l| !l.row));
    }

    #[test]
    fn steps_and_plain_words_look_as_before() {
        for text in ["Rain in four steps\n1. The sun warms water\n2. It rises", "Only a few plain words.\nAnd some more."] {
            assert_eq!(compose(text, WIDTH, MAX_LINES, true), layout(text, WIDTH, MAX_LINES));
        }
        assert!(compose("a\nb\nc\nd\ne\nf\ng\nh", WIDTH, 6, true).len() <= 6);
        let art = compose("**Sales grew**\n~~~line\nJan: 1\nFeb: 2\n~~~\nMore than last year.", WIDTH, MAX_LINES, true);
        let maths = compose("**15% of 80,000**\n~~~sum\n10% is 8,000\n5% is 4,000\n= 12,000\n~~~", WIDTH, MAX_LINES, true);
        assert!(maths[0].tall == LINE && maths[1].art.is_some(), "the answer is the largest");
        assert!(art.len() == 3 && art[1].art.is_some() && art[2].top > art[1].top + art[1].tall && widest(&art) <= WIDTH + 0.5);
        assert!(!form_is_known("Petrol: TZS 3,608\nDies") && form_is_known("Petrol: 1\nDiesel: 2\n"));
    }
}
