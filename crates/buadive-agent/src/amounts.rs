//! Prices, times and other numbers in ordinary text, and limits such as "under 80 dollars".

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Amount {
    pub value: f64,
    /// "$", "clock" (in minutes), "date" (month * 100 + day), "%", the word behind it, or nothing.
    pub unit: String,
    /// Its place in the text, in characters, with the currency.
    start: usize,
    end: usize,
}

const MONEY: &[(&str, &[&str])] = &[
    ("$", &["$", "dollar", "dollars", "usd", "bucks", "dola"]),
    ("€", &["€", "euro", "euros", "eur"]),
    ("£", &["£", "pound", "pounds", "gbp"]),
    ("₹", &["₹", "inr", "rupee", "rupees", "rs"]),
    ("¥", &["¥", "jpy", "yen"]),
    ("₽", &["₽", "rub", "rubles", "рублей", "руб"]),
    ("TSh", &["tzs", "tsh", "tshs", "shilling", "shillings", "shilingi"]),
    ("KSh", &["kes", "ksh"]),
    ("Rp", &["rp", "idr", "rupiah"]),
];
const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const NO_UNIT: &[&str] = &["and", "or", "to", "for", "in", "on", "at", "the", "a", "is", "by", "with", "per", "from", "max", "each"];

/// The words in front of a number that make it a limit, and whether it is the most (or the least).
const LEADS: &[(&str, bool)] = &[
    ("under", true), ("below", true), ("less than", true), ("at most", true), ("max", true), ("maximum", true), ("up to", true),
    ("no more than", true), ("not more than", true), ("not over", true), ("not above", true), ("cheaper than", true),
    ("within", true), ("before", true), ("by", true), ("until", true), ("earlier than", true),
    ("over", false), ("above", false), ("more than", false), ("at least", false), ("minimum", false), ("after", false),
    ("later than", false), ("no less than", false), ("not under", false),
    // Swahili, Spanish, Portuguese, French, German, Indonesian, Russian, Arabic.
    ("chini ya", true), ("kabla ya", true), ("zaidi ya", false), ("baada ya", false),
    ("menos de", true), ("más de", false), ("abaixo de", true), ("mais de", false), ("moins de", true), ("plus de", false),
    ("unter", true), ("höchstens", true), ("über", false), ("mindestens", false),
    ("di bawah", true), ("kurang dari", true), ("lebih dari", false), ("до", true), ("меньше", true), ("больше", false),
    ("أقل من", true), ("أكثر من", false),
];
/// These are about time, so "by 2 people" is no limit.
const ABOUT_TIME: &[&str] = &["before", "by", "until", "after", "kabla ya", "baada ya", "до"];
const TRAILS: &[(&str, bool)] = &[
    ("or less", true), ("or under", true), ("or cheaper", true), ("max", true), ("at most", true),
    ("or more", false), ("at least", false), ("minimum", false),
];

fn money(word: &str) -> Option<&'static str> {
    MONEY.iter().find(|(_, words)| words.contains(&word)).map(|(unit, _)| *unit)
}

fn month(word: &str) -> Option<usize> {
    (word.chars().count() >= 3).then(|| MONTHS.iter().position(|m| word.starts_with(*m))).flatten()
        .filter(|_| ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
            "november", "december", "sept"].iter().any(|full| full.starts_with(word)))
}

/// "1,234.50", "1.234,50", "50,000" and "72.5".
fn number(text: &str) -> Option<f64> {
    let Some(at) = text.rfind(['.', ',']) else { return text.parse().ok() };
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    let mixed = text.contains('.') && text.contains(',');
    let groups = !mixed && (text.len() - at == 4 && !text.starts_with('0') || text.matches(['.', ',']).count() > 1);
    if groups { digits(text).parse().ok() } else { format!("{}.{}", digits(&text[..at]), &text[at + 1..]).parse().ok() }
}

/// Lower case, one character for each, so that places stay the same.
fn lower(text: &str) -> Vec<char> {
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

fn word_after(c: &[char], mut i: usize) -> (String, usize) {
    i += usize::from(c.get(i) == Some(&' '));
    let from = i;
    while c.get(i).is_some_and(|c| c.is_alphabetic()) { i += 1; }
    if i == from && c.get(i).is_some_and(|c| "$€£₹¥₽%".contains(*c)) { i += 1; }
    (c[from.min(c.len())..i.min(c.len())].iter().collect(), i)
}

fn word_before(c: &[char], start: usize) -> (String, usize) {
    let end = start - usize::from(start > 0 && c[start - 1] == ' ');
    if end > 0 && "$€£₹¥₽".contains(c[end - 1]) {
        return (c[end - 1].to_string(), end - 1);
    }
    let mut from = end;
    while from > 0 && c[from - 1].is_alphabetic() { from -= 1; }
    (c[from..end].iter().collect(), from)
}

pub(crate) fn amounts(text: &str) -> Vec<Amount> {
    let c = lower(text);
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !c[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let digit = |at: usize| c.get(at).is_some_and(char::is_ascii_digit);
        let mut start = i;
        while digit(i) || matches!(c.get(i), Some('.' | ',')) && digit(i + 1) { i += 1; }
        let Some(mut value) = number(&c[start..i].iter().collect::<String>()) else { continue };
        let (before, before_at) = word_before(&c, start);
        // Part of a name such as "e12".
        if start > 0 && c[start - 1].is_alphabetic() && money(&before).is_none() {
            continue;
        }
        let mut clock = false;
        if c.get(i) == Some(&':') && digit(i + 1) && digit(i + 2) && !digit(i + 3) && value < 25. {
            value = value * 60. + number(&c[i + 1..i + 3].iter().collect::<String>()).unwrap_or(0.);
            (clock, i) = (true, i + 3);
        }
        let (after, after_end) = word_after(&c, i);
        let mut end = i;
        let unit = if matches!(after.as_str(), "am" | "pm") {
            let hours = if clock { value } else { value * 60. };
            value = hours % 720. + if after == "pm" { 720. } else { 0. };
            end = after_end;
            "clock".to_string()
        } else if clock {
            "clock".into()
        } else if let Some(unit) = money(&before) {
            start = before_at;
            unit.into()
        } else if let Some(unit) = money(&after) {
            end = after_end;
            unit.into()
        } else if let Some(m) = month(&after).or_else(|| month(&before)).filter(|_| value <= 31.) {
            if month(&after).is_some() { end = after_end } else { start = before_at }
            value += (m + 1) as f64 * 100.;
            "date".into()
        } else if after.is_empty() || NO_UNIT.contains(&after.as_str()) {
            String::new()
        } else {
            end = after_end;
            match after.as_str() {
                "min" | "mins" | "minutes" => "minute".into(),
                "h" | "hr" | "hrs" | "hour" | "hours" => { value *= 60.; "minute".into() }
                word => word.strip_suffix('s').filter(|w| w.len() > 2).unwrap_or(word).to_string(),
            }
        };
        i = i.max(end);
        out.push(Amount { value, unit, start, end });
    }
    out
}

impl Amount {
    pub fn is_money(&self) -> bool {
        MONEY.iter().any(|(unit, _)| *unit == self.unit)
    }

    /// As it stands in `text`, the text it was read from.
    pub fn label(&self, text: &str) -> String {
        text.chars().skip(self.start).take(self.end - self.start).collect()
    }

    /// Also when one of them says 4:00 and the other 16:00.
    pub fn same_as(&self, other: &Amount) -> bool {
        let off = (self.value - other.value).abs();
        off < 0.005 || self.unit == "clock" && other.unit == "clock" && off == 720.
    }
}

pub(crate) fn show_money(value: f64, unit: &str) -> String {
    let number = if value.fract().abs() < 0.005 { format!("{value:.0}") } else { format!("{value:.2}") };
    if unit.chars().count() == 1 { format!("{unit}{number}") } else { format!("{number} {unit}") }
}

#[derive(Debug, Clone)]
pub(crate) struct Limit {
    /// Word for word.
    pub words: String,
    pub amount: Amount,
    pub most: bool,
    /// The part of the sentence it stands in, which tells what it is about.
    pub clause: String,
}

pub(crate) fn limits(text: &str) -> Vec<Limit> {
    let c = lower(text);
    amounts(text).into_iter().filter_map(|amount| {
        let before: String = c[..amount.start].iter().collect::<String>().trim_end().into();
        let lead = LEADS.iter().filter(|(lead, _)| {
            before.strip_suffix(*lead).is_some_and(|rest| !rest.ends_with(char::is_alphanumeric))
                && (!ABOUT_TIME.contains(lead) || matches!(amount.unit.as_str(), "clock" | "date") || *lead == "до" && amount.is_money())
        }).max_by_key(|(lead, _)| lead.len());
        let after: String = c[amount.end..].iter().collect::<String>().trim_start().into();
        let (start, end, most) = match lead {
            Some((lead, most)) => (before.chars().count() - lead.chars().count(), amount.end, *most),
            None => {
                let (trail, most) = TRAILS.iter().find(|(trail, _)| after.starts_with(*trail))?;
                (amount.start, c.len() - after.chars().count() + trail.chars().count(), *most)
            }
        };
        let words = text.chars().skip(start).take(end - start).collect();
        Some(Limit { words, amount, most, clause: clause(&c, start, end) })
    }).collect()
}

/// From the last comma, full stop or "and" to the next one.
fn clause(c: &[char], start: usize, end: usize) -> String {
    let stops = |i: usize| {
        let inside = i > 0 && c[i - 1].is_ascii_digit() && c.get(i + 1).is_some_and(char::is_ascii_digit);
        matches!(c[i], ',' | '.' | ';' | '!' | '?' | '\n') && !inside
            || [" and ", " then ", " na ", " y ", " et ", " und ", " dan "].iter()
                .any(|w| w.chars().enumerate().all(|(n, w)| c.get(i + n) == Some(&w)))
    };
    let from = (0..start).rev().find(|i| stops(*i)).unwrap_or(0);
    let to = (end..c.len()).find(|i| stops(*i)).unwrap_or(c.len());
    c[from..to].iter().collect()
}

impl Limit {
    /// Only when every number of that kind is on the wrong side. Without one, nobody can tell.
    pub fn is_broken_by(&self, fact: &str) -> bool {
        let found: Vec<Amount> = amounts(fact).into_iter()
            .filter(|a| a.unit == self.amount.unit || self.amount.unit.is_empty() && a.is_money() || self.amount.is_money() && a.unit.is_empty())
            .collect();
        !found.is_empty() && found.iter().all(|a| if self.most { a.value > self.amount.value } else { a.value < self.amount.value })
    }
}

/// Every limit in the user's words, also those that only words can tell: "only Africa".
pub(crate) fn limit_words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = limits(text).into_iter().map(|l| l.words).collect();
    for part in text.split([',', '.', ';', '!', '?', '\n']) {
        let words: Vec<&str> = part.split_whitespace().collect();
        if let Some(at) = words.iter().position(|w| matches!(w.to_lowercase().as_str(), "only" | "without" | "except")) {
            let kept: Vec<&str> = words[at..].iter().take(6).copied().take_while(|w| *w != "and" && *w != "then").collect();
            if kept.len() > 1 { out.push(kept.join(" ")); }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(f64, String)> {
        amounts(text).into_iter().map(|a| (a.value, a.unit)).collect()
    }

    #[test]
    fn prices_times_and_dates_are_read() {
        for (text, value, unit) in [("$72", 72., "$"), ("72 dollars", 72., "$"), ("US$1,234.50", 1234.5, "$"), ("1.234,50 €", 1234.5, "€"),
            ("TZS 50,000", 50000., "TSh"), ("07:00", 420., "clock"), ("4 pm", 960., "clock"), ("12:30 am", 30., "clock"),
            ("5 January", 105., "date"), ("Jan 5", 105., "date"), ("2 hours", 120., "minute"), ("4.5 stars", 4.5, "star"), ("72", 72., "")] {
            assert_eq!(read(text), [(value, unit.to_string())], "{text}");
        }
        assert_eq!(read("Blue Line, 07:00, $35 (e12)"), [(420., "clock".into()), (35., "$".into())]);
        assert_eq!(amounts("about US 72 euros now")[0].label("about US 72 euros now"), "72 euros");
        assert!(read("no numbers").is_empty() && read("").is_empty());
    }

    #[test]
    fn limits_are_kept_word_for_word_and_checked() {
        let one = |text: &str| { let all = limits(text); assert_eq!(all.len(), 1, "{text}: {all:?}"); all[0].clone() };
        let hotel = one("Find a ferry at 07:00 and a hotel under $80, put it in my calendar");
        assert_eq!((hotel.words.as_str(), hotel.clause.as_str()), ("under $80", " and a hotel under $80"));
        assert!(hotel.is_broken_by("Palm, $95") && !hotel.is_broken_by("Reef, $72") && !hotel.is_broken_by("Reef, was $95, now $72"));
        assert!(!hotel.is_broken_by("Reef, 4 stars") && !hotel.is_broken_by("Reef, 90 €"), "another kind of number says nothing");
        assert_eq!(one("something Under 80 dollars please").words, "Under 80 dollars");
        assert!(one("no more than 80 euros").is_broken_by("81 euros"));
        assert!(one("at least 4 stars").is_broken_by("3 stars"));
        assert!(one("a ferry before 10:00").is_broken_by("12:30") && one("chini ya $80").is_broken_by("$81"));
        assert_eq!(one("$80 or less").words, "$80 or less");
        for none in ["a train for 2 people by 3 friends", "thunder 80", "hotel 80", "open 3 tabs"] {
            assert!(limits(none).is_empty(), "{none}");
        }
        assert_eq!(limit_words("Show me countries, only Africa, under 5 hours"), ["under 5 hours", "only Africa"]);
    }
}
