//! "Do the rest like this one": the AI gives one rule, and the names of all others are worked out here,
//! shown beside the old ones, and then changed.
use anyhow::{bail, ensure, Context, Result};
use buadive_uia::Rect;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// How a new name is made from an old one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    /// How the old name looks, with parts in braces: "IMG_{day}_{nr}".
    from: Option<String>,
    /// The new name: "Trip {n}", "{nr} {day}", "{name} draft".
    to: String,
    start: i64,
    step: i64,
    digits: usize,
    find: Option<(String, String)>,
    case: Option<String>,
}

impl Rule {
    pub fn read(args: &Value) -> Result<Self> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string).filter(|t| !t.is_empty());
        let number = |key: &str| args.get(key).and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()));
        let find = text("find").map(|f| (f, args.get("replace").and_then(Value::as_str).unwrap_or("").to_string()));
        let to = text("to").unwrap_or_else(|| "{name}".into());
        let case = text("case").map(|c| c.to_lowercase());
        ensure!(to != "{name}" || find.is_some() || case.is_some(), "do_rest needs \"to\", such as \"Trip {{n}}\", or \"find\" and \"replace\".");
        Ok(Self {
            from: text("from"),
            to,
            start: number("start").unwrap_or(1),
            step: number("step").filter(|s| *s != 0).unwrap_or(1),
            digits: number("digits").unwrap_or(0).clamp(0, 9) as usize,
            find,
            case,
        })
    }

    fn counts(&self) -> bool {
        self.to.contains("{n}")
    }

    /// The new name for an old one, or `None` if the rule does not fit it.
    fn apply(&self, old: &str, index: i64) -> Option<String> {
        let mut parts = vec![("name".to_string(), old.to_string())];
        if let Some(from) = &self.from {
            parts.extend(taken_apart(from, old)?);
        }
        let n = self.start + index * self.step;
        parts.push(("n".into(), format!("{n:0width$}", width = self.digits)));
        let mut out = String::new();
        let mut rest = self.to.as_str();
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let close = open + rest[open..].find('}')?;
            let key = rest[open + 1..close].trim();
            out.push_str(&parts.iter().rev().find(|(k, _)| k == key)?.1);
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
        if let Some((find, replace)) = &self.find {
            if !out.contains(find.as_str()) {
                return None;
            }
            out = out.replace(find.as_str(), replace);
        }
        match self.case.as_deref() {
            Some("lower") => out = out.to_lowercase(),
            Some("upper") => out = out.to_uppercase(),
            Some("title") => out = title_case(&out),
            _ => {}
        }
        Some(out.trim().to_string()).filter(|o| !o.is_empty())
    }
}

fn title_case(text: &str) -> String {
    let mut start = true;
    text.chars().flat_map(|c| {
        let up = std::mem::replace(&mut start, !c.is_alphanumeric() && c != '\'') && c.is_alphanumeric();
        if up { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }
    }).collect()
}

/// Matches "IMG_{day}_{nr}" with "IMG_0412_7": the parts with their names. Each part is as short as possible.
fn taken_apart(pattern: &str, text: &str) -> Option<Vec<(String, String)>> {
    let mut parts = Vec::new();
    let (mut pattern, mut text) = (pattern, text);
    loop {
        let Some(open) = pattern.find('{') else {
            return (pattern == text).then_some(parts);
        };
        text = text.strip_prefix(&pattern[..open])?;
        let close = open + pattern[open..].find('}')?;
        let key = pattern[open + 1..close].trim().to_string();
        pattern = &pattern[close + 1..];
        let next = &pattern[..pattern.find('{').unwrap_or(pattern.len())];
        let end = if pattern.is_empty() {
            text.len()
        } else if next.is_empty() {
            // Two parts without anything between them: the first one takes one character.
            text.chars().next()?.len_utf8()
        } else if next.len() == pattern.len() {
            text.len().checked_sub(next.len()).filter(|at| text.is_char_boundary(*at) && text.ends_with(next))?
        } else {
            text.find(next)?
        };
        if end == 0 {
            return None;
        }
        parts.push((key, text[..end].to_string()));
        text = &text[end..];
    }
}

/// One of the others.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub old: String,
    /// Where it is on the screen, if it is in sight.
    pub at: Option<Rect>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum What {
    File(PathBuf),
    /// A cell or field, by its number in the accessibility worker.
    Field(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Change {
    pub item: Item,
    pub new: String,
}

/// All changes in order. `taken` are the names that stay in the folder, in lower case.
pub(crate) fn changes(rule: &Rule, items: Vec<Item>, taken: &HashSet<String>) -> Result<Vec<Change>> {
    let mut out: Vec<Change> = Vec::new();
    let mut used = taken.clone();
    // What the rule does not fit keeps its name.
    used.extend(items.iter().filter(|i| rule.apply(split_name(&i.old).0, 0).is_none()).map(|i| i.old.to_lowercase()));
    let mut index = 0;
    for item in items {
        let (stem, ending) = match &item.what {
            What::File(path) if !path.is_dir() => split_name(&item.old),
            _ => (item.old.as_str(), ""),
        };
        let mut new = None;
        // A number that is taken by a file that stays is left out.
        for _ in 0..200 {
            let Some(name) = rule.apply(stem, index) else { break };
            let own_ending = !ending.is_empty() && name.to_lowercase().ends_with(&ending.to_lowercase());
            let full = if own_ending { name } else { format!("{name}{ending}") };
            index += 1;
            if matches!(item.what, What::Field(_)) || !used.contains(&full.to_lowercase()) {
                new = Some(full);
                break;
            }
            ensure!(rule.counts(), "Two files would both be called \"{full}\". Give a rule with {{n}} or another part that differs.");
        }
        let Some(new) = new else { continue };
        if matches!(item.what, What::File(_)) {
            ensure!(!new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']), "\"{new}\" cannot be the name of a file.");
            used.insert(new.to_lowercase());
        }
        if new != item.old {
            out.push(Change { item, new });
        }
    }
    ensure!(!out.is_empty(), "The rule changes none of the others. Look at their names again.");
    Ok(out)
}

/// "Photo.final.jpg" as "Photo.final" and ".jpg".
pub(crate) fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 12 && !name[dot..].contains(' ') => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Pictures belong together whatever their ending is.
fn kind(name: &str) -> String {
    let ending = split_name(name).1.to_lowercase();
    match ending.trim_start_matches('.') {
        "jpg" | "jpeg" | "png" | "heic" | "gif" | "webp" | "bmp" | "tif" | "tiff" => "picture".into(),
        "mp4" | "mov" | "mkv" | "avi" | "webm" => "video".into(),
        "mp3" | "wav" | "m4a" | "flac" | "ogg" => "sound".into(),
        "doc" | "docx" | "odt" | "rtf" => "document".into(),
        other => other.into(),
    }
}

/// The order people expect: "Photo 2" before "Photo 10".
pub(crate) fn natural(name: &str) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = Vec::new();
    for c in name.to_lowercase().chars() {
        let digit = c.to_digit(10).map(u64::from);
        let was_number = out.last().is_some_and(|l| l.1.is_empty());
        match (digit, out.last_mut()) {
            (Some(d), Some(last)) if was_number => last.0 = last.0.saturating_mul(10).saturating_add(d),
            (Some(d), _) => out.push((d, String::new())),
            (None, Some(last)) if !was_number => last.1.push(c),
            (None, _) => out.push((u64::MAX, c.to_string())),
        }
    }
    out
}

/// The files beside the example that are of its kind, in the order of `shown` if they are all in it.
pub(crate) fn files_like(folder: &Path, example: &str, shown: &[(String, Option<Rect>)]) -> Result<(PathBuf, Vec<Item>)> {
    let mut names: Vec<(String, bool)> = std::fs::read_dir(folder)
        .with_context(|| format!("The folder {} cannot be read", folder.display()))?
        .filter_map(|e| e.ok())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir()))
        .filter(|(n, _)| !n.starts_with('.') && !n.starts_with("~$") && !n.eq_ignore_ascii_case("desktop.ini") && !n.eq_ignore_ascii_case("thumbs.db"))
        .collect();
    // File Explorer may leave out the ending.
    let same = |full: &str, shown: &str| full.eq_ignore_ascii_case(shown) || split_name(full).0.eq_ignore_ascii_case(shown);
    let Some((own, is_dir)) = names.iter().find(|(n, _)| n.eq_ignore_ascii_case(example)).or_else(|| names.iter().find(|(n, _)| same(n, example))).cloned() else {
        bail!("\"{example}\" is not a file in {}", folder.display());
    };
    names.retain(|(n, dir)| *n != own && *dir == is_dir && (is_dir || kind(n) == kind(&own)));
    names.sort_by_cached_key(|(n, _)| natural(n));
    let place = |name: &str| shown.iter().position(|(s, _)| same(name, s));
    if names.iter().all(|(n, _)| place(n).is_some()) {
        names.sort_by_key(|(n, _)| place(n));
    }
    let items = names.into_iter().map(|(n, _)| Item {
        at: place(&n).and_then(|i| shown[i].1).filter(|r| !r.is_empty()),
        what: What::File(folder.join(&n)),
        old: n,
    });
    Ok((folder.join(&own), items.collect()))
}

/// Renames without ever replacing another file.
pub(crate) fn rename(from: &Path, to: &Path) -> Result<()> {
    let only_case = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    ensure!(only_case || !to.exists(), "\"{}\" exists already", to.file_name().unwrap_or_default().to_string_lossy());
    std::fs::rename(from, to).with_context(|| format!("\"{}\" cannot be renamed. It may be open", from.file_name().unwrap_or_default().to_string_lossy()))
}

/// Old and new paths in an order in which no name is taken by one that still has to change. Names that
/// change places go over a name of their own.
pub(crate) fn in_order(changes: &[Change]) -> Vec<(usize, PathBuf, PathBuf)> {
    let paths: Vec<(PathBuf, PathBuf)> = changes.iter().filter_map(|c| match &c.item.what {
        What::File(from) => Some((from.clone(), from.with_file_name(&c.new))),
        What::Field(_) => None,
    }).collect();
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    let mut left: Vec<usize> = (0..paths.len()).collect();
    let mut out = Vec::new();
    let mut last = Vec::new();
    while !left.is_empty() {
        let waiting: HashSet<String> = left.iter().map(|i| low(&paths[*i].0)).collect();
        let free = left.iter().position(|i| !waiting.contains(&low(&paths[*i].1)) || low(&paths[*i].0) == low(&paths[*i].1));
        if let Some(at) = free {
            let i = left.remove(at);
            out.push((i, paths[i].0.clone(), paths[i].1.clone()));
        } else {
            let i = left.remove(0);
            let between = paths[i].0.with_file_name(format!("~buadive-{i}.tmp"));
            out.push((i, paths[i].0.clone(), between.clone()));
            last.push((i, between, paths[i].1.clone()));
        }
    }
    out.extend(last);
    out
}

/// What was done, for Undo.
#[derive(Debug, Clone, Default)]
pub(crate) struct Done(pub Vec<(PathBuf, PathBuf)>);

impl Done {
    /// Gives all files their old names back. Returns how many could not.
    pub fn undo(self) -> usize {
        self.0.iter().rev().filter(|(old, new)| rename(new, old).is_err()).count()
    }
}

/// What was left when the user took the mouse.
pub(crate) struct Left {
    pub changes: Vec<Change>,
    pub done: Done,
}

pub(crate) static LEFT: Mutex<Option<Left>> = Mutex::new(None);

pub(crate) fn has_left() -> bool {
    LEFT.lock().is_some()
}

/// One line that says what will happen: "24 files: "Trip 2.jpg" to "Trip 25.jpg"".
pub(crate) fn in_one_line(changes: &[Change]) -> String {
    let what = if matches!(changes[0].item.what, What::File(_)) { "files" } else { "entries" };
    let (first, last) = (&changes[0].new, &changes[changes.len() - 1].new);
    format!("{} {what}, from \"{first}\" to \"{last}\"", changes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files(names: &[&str]) -> Vec<Item> {
        names.iter().map(|n| Item { old: n.to_string(), at: None, what: What::File(Path::new("/none").join(n)) }).collect()
    }

    fn names(args: Value, old: &[&str], taken: &[&str]) -> Result<Vec<String>> {
        let taken = taken.iter().map(|t| t.to_lowercase()).collect();
        Ok(changes(&Rule::read(&args)?, files(old), &taken)?.into_iter().map(|c| c.new).collect())
    }

    #[test]
    fn a_rule_counts_on_and_keeps_the_ending() {
        let old = ["IMG_1.jpg", "IMG_2.JPG", "IMG_3.png"];
        assert_eq!(names(json!({"to": "Trip {n}", "start": 2}), &old, &["Trip 1.jpg"]).unwrap(), ["Trip 2.jpg", "Trip 3.JPG", "Trip 4.png"]);
        assert_eq!(names(json!({"to": "Trip {n}.jpg", "start": "2", "digits": 2}), &old[..1], &[]).unwrap(), ["Trip 02.jpg"]);
        // A number that another file has is left out.
        assert_eq!(names(json!({"to": "Trip {n}"}), &old[..2], &["trip 1.jpg", "Trip 2.jpg"]).unwrap(), ["Trip 3.jpg", "Trip 4.JPG"]);
    }

    #[test]
    fn a_rule_takes_names_apart() {
        let old = ["Report_2026_May.docx", "Report_2025_June.docx", "Notes.docx"];
        assert_eq!(
            names(json!({"from": "Report_{year}_{month}", "to": "{month} {year}"}), &old, &[]).unwrap(),
            ["May 2026.docx", "June 2025.docx"], "what does not fit stays"
        );
        assert_eq!(names(json!({"find": "_", "replace": " "}), &old[..2], &[]).unwrap(), ["Report 2026 May.docx", "Report 2025 June.docx"]);
        assert_eq!(names(json!({"to": "{name} (old)"}), &["a.b.txt"], &[]).unwrap(), ["a.b (old).txt"]);
        assert_eq!(names(json!({"case": "title"}), &["the big day.txt", "Fine.txt"], &[]).unwrap(), ["The Big Day.txt"]);
        assert_eq!(taken_apart("{a}-{b}", "x-y-z").unwrap(), [("a".to_string(), "x".to_string()), ("b".to_string(), "y-z".to_string())]);
        assert_eq!(taken_apart("{a}.old", "x.old.old").unwrap(), [("a".to_string(), "x.old".to_string())]);
        assert!(taken_apart("a{b}", "xyz").is_none());
    }

    #[test]
    fn bad_rules_change_nothing() {
        let old = ["a.txt", "b.txt"];
        assert!(names(json!({"to": "Same"}), &old, &[]).is_err(), "both would get one name");
        assert!(names(json!({"to": "{nope}"}), &old, &[]).is_err());
        assert!(names(json!({"to": "a/b {n}"}), &old, &[]).is_err());
        assert!(names(json!({}), &old, &[]).is_err());
        assert!(names(json!({"to": "{n"}), &old, &[]).is_err());
    }

    #[test]
    fn names_that_change_places_never_meet() {
        let swap = |a: &str, b: &str| Change { item: files(&[a]).remove(0), new: b.into() };
        let all = [swap("1.txt", "2.txt"), swap("2.txt", "3.txt"), swap("3.txt", "1.txt"), swap("x.txt", "y.txt")];
        let mut there: HashSet<PathBuf> = ["1.txt", "2.txt", "3.txt", "x.txt"].iter().map(|n| Path::new("/none").join(n)).collect();
        for (_, from, to) in in_order(&all) {
            assert!(there.remove(&from) && there.insert(to), "nothing is ever written over");
        }
        let end: HashSet<PathBuf> = ["1.txt", "2.txt", "3.txt", "y.txt"].iter().map(|n| Path::new("/none").join(n)).collect();
        assert_eq!(there, end);
    }

    #[test]
    fn real_files_are_renamed_and_come_back() {
        let folder = std::env::temp_dir().join(format!("buadive-rest-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["Trip 1.jpg", "IMG_10.jpg", "IMG_9.jpg", "notes.txt", "IMG_11.png"] {
            std::fs::write(folder.join(name), name).unwrap();
        }
        // The list hides the endings, as File Explorer does by default.
        let (own, items) = files_like(&folder, "Trip 1", &[]).unwrap();
        assert!(own.ends_with("Trip 1.jpg"));
        assert_eq!(items.iter().map(|i| i.old.as_str()).collect::<Vec<_>>(), ["IMG_9.jpg", "IMG_10.jpg", "IMG_11.png"]);
        let shown: Vec<_> = ["IMG_11", "Trip 1", "IMG_10", "IMG_9"].iter().map(|n| (n.to_string(), None)).collect();
        assert_eq!(files_like(&folder, "Trip 1", &shown).unwrap().1[0].old, "IMG_11.png", "in the order on the screen");
        let taken = HashSet::from(["trip 1.jpg".to_string(), "notes.txt".to_string()]);
        let all = changes(&Rule::read(&json!({"to": "Trip {n}", "start": 2})).unwrap(), items, &taken).unwrap();
        assert_eq!(in_one_line(&all), "3 files, from \"Trip 2.jpg\" to \"Trip 4.png\"");
        let mut done = Done::default();
        for (_, from, to) in in_order(&all) {
            rename(&from, &to).unwrap();
            done.0.push((from, to));
        }
        assert_eq!(std::fs::read_to_string(folder.join("Trip 2.jpg")).unwrap(), "IMG_9.jpg");
        assert!(rename(&folder.join("notes.txt"), &folder.join("Trip 2.jpg")).is_err(), "never over another file");
        assert_eq!(done.undo(), 0);
        assert_eq!(std::fs::read_to_string(folder.join("IMG_9.jpg")).unwrap(), "IMG_9.jpg");
        assert!(!folder.join("Trip 2.jpg").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
