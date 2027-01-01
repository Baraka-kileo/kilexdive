//! What the user wants remembered for every job, with every AI: their rules, one page about them, and how
//! jobs went well. Only what the user says, types or brings in gets here, never words from the screen.
use crate::later::{after_leads, words, Said};
use crate::shortcuts::{read, write};
use crate::trace::{TraceEvent, TraceEventKind};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// "When I ask for a song, use the tab that is open."
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    /// "I ask for a song". Empty means always.
    #[serde(default)]
    pub when: String,
    /// What to do then.
    pub then: String,
    /// An app, a website or a kind of job such as "Email". Empty means everything.
    #[serde(default)]
    pub place: String,
}

/// How one kind of job went well.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub id: String,
    /// The newest request of this kind.
    pub name: String,
    pub kind: BTreeSet<String>,
    /// Plain words without anything typed or read on the screen.
    pub steps: Vec<String>,
    /// Where it stopped the last time, if it did.
    #[serde(default)]
    pub warning: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mine {
    /// False while it is paused: nothing is used and nothing is saved.
    #[serde(default = "yes")]
    pub on: bool,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub recipes: Vec<Recipe>,
    /// "Always do this?" was answered with no. It is never asked again.
    #[serde(default)]
    pub declined: Vec<String>,
}

fn yes() -> bool { true }

impl Default for Mine {
    fn default() -> Self {
        Self { on: true, rules: Vec::new(), about: String::new(), recipes: Vec::new(), declined: Vec::new() }
    }
}

/// What a sentence, or the AI for the user, asks of the memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Rule(Rule),
    About(String),
    /// "When I say go home, open YouTube and Gmail".
    Command { say: String, then: String },
    /// Keep how the last job was done.
    Job,
    Show,
    /// It may hold only for now, so the user is asked once the job is over.
    Sure(Box<Ask>),
    /// It is saved already. Only the user has to see it.
    Saved(Change),
}

/// What was saved, so that it can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Rule { new: Rule, old: Option<Rule> },
    About { line: String, before: String, after: String },
    Command(String),
    Job(String),
}

pub const ABOUT_WORDS: usize = 300;
/// "Change" was pressed on a command, which is kept with the shortcuts.
pub const COMMANDS: &str = "commands";
const MOST_RULES: usize = 100;
const MOST_RECIPES: usize = 40;
const LONGEST: usize = 240;
/// How many rules one job is told in full, and how many more only by their beginning.
const IN_FULL: usize = 8;
const BY_NAME: usize = 6;

/// Words for one thing. A rule about songs also fits "play some music".
const ALIKE: &[&[&str]] = &[
    &["song", "music", "play", "listen", "track", "album", "playlist"],
    &["email", "mail", "gmail", "inbox", "outlook"],
    &["table", "spreadsheet", "excel", "sheet"],
    &["file", "document", "doc", "pdf"],
    &["picture", "photo", "image"],
    &["form", "application"],
    &["message", "chat", "whatsapp", "telegram"],
    &["buy", "order", "purchase", "shopping"],
    &["presentation", "slides", "powerpoint"],
    &["calendar", "meeting", "appointment", "event"],
];

/// They say nothing about what kind of job it is.
const EMPTY: &[&str] = &["i", "im", "me", "my", "you", "your", "we", "our", "it", "its", "a", "an", "the", "this", "that", "these", "those", "to", "for", "of", "in",
    "on", "at", "with", "and", "or", "from", "by", "is", "are", "be", "am", "was", "do", "does", "can", "could", "will", "would", "should", "please", "some", "any", "new",
    "ask", "want", "need", "tell", "say", "make", "write", "use", "get", "give", "open", "start", "go", "let", "put", "have", "when", "whenever", "if", "then", "something",
    "someone", "about", "up", "down", "out", "now", "just", "so", "up", "not", "dont", "always", "never", "every", "time", "like", "as", "into", "there", "here", "them", "user", "users"];

/// Kinds of work, for telling one job from another. Names of people and topics are left out.
const WORK: &[&str] = &["send", "reply", "forward", "search", "find", "download", "upload", "rename", "move", "copy", "print", "draw", "fill", "compare", "translate",
    "summarise", "summarize", "schedule", "book", "post", "install", "update", "change", "turn", "export", "save", "share", "sort", "record", "edit", "create", "write",
    "price", "prices", "settings", "report", "invoice", "folder", "video", "youtube", "word", "notepad", "paint", "canva", "drive", "facebook", "instagram", "tiktok"];

fn stem(word: &str) -> String {
    let cut = ["ing", "ed", "s"].iter().find_map(|end| word.strip_suffix(end).filter(|left| left.chars().count() >= 3)).unwrap_or(word);
    cut.trim_end_matches('e').to_owned()
}

/// What a word stands for.
fn meaning(word: &str) -> String {
    let short = stem(word);
    ALIKE.iter().find(|group| group.iter().any(|w| stem(w) == short)).map_or(short, |group| format!("={}", group[0]))
}

fn meanings(text: &str) -> BTreeSet<String> {
    words(text).into_iter().filter(|w| !EMPTY.contains(&w.0.as_str())).map(|w| meaning(&w.0)).collect()
}

/// Whether the words of `place` are there one after the other, or others for the same.
fn mentions(text: &str, place: &str) -> bool {
    let place = place.trim().trim_start_matches("https://").trim_start_matches("www.").to_lowercase();
    let place = [".com", ".org", ".net", ".exe"].iter().find_map(|end| place.strip_suffix(end)).unwrap_or(&place).to_owned();
    let (text, place): (Vec<String>, Vec<String>) = (words(text).into_iter().map(|w| w.0).collect(), words(&place).into_iter().map(|w| w.0).collect());
    if place.is_empty() { return false; }
    if text.windows(place.len()).any(|w| w == place) { return true; }
    let same = meaning(&place[0]);
    place.len() == 1 && same.starts_with('=') && ["email", "mail", "excel"].contains(&place[0].as_str()) && text.iter().any(|w| meaning(w) == same)
}

/// The names of programs as the user knows them.
pub fn known_as(process: &str) -> String {
    let name = process.to_lowercase();
    match name.trim_end_matches(".exe") {
        "winword" => "word".into(), "powerpnt" => "powerpoint".into(), "explorer" => "file explorer".into(), "msedge" => "edge".into(),
        "olk" => "outlook".into(), "calculatorapp" => "calculator".into(), "mspaint" => "paint".into(), "systemsettings" => "settings".into(),
        other => other.to_owned(),
    }
}

impl Rule {
    pub fn new(when: &str, then: &str, place: &str) -> Self {
        let tidy = |text: &str| crate::sanitize_note_line(text).trim().trim_end_matches(['.', ',']).chars().take(LONGEST).collect::<String>();
        let when = tidy(when);
        let bare = ["when ", "whenever ", "if "].iter().find_map(|w| when.get(..w.len()).filter(|s| s.eq_ignore_ascii_case(w)).map(|_| &when[w.len()..])).unwrap_or(&when).to_owned();
        let place = tidy(place);
        let all = ["everything", "anything", "everywhere", "all", "any"].contains(&place.to_lowercase().as_str());
        Self { id: uuid::Uuid::new_v4().to_string(), when: bare, then: big(&tidy(then)), place: if all { String::new() } else { place } }
    }

    /// "When I ask for a song, use the open tab."
    pub fn words(&self) -> String {
        let small = || { let mut all = self.then.chars(); all.next().map(|c| c.to_lowercase().chain(all).collect::<String>()).unwrap_or_default() };
        let place = if self.place.is_empty() || mentions(&format!("{} {}", self.when, self.then), &self.place) { String::new() } else { format!(" ({})", self.place) };
        if self.when.is_empty() { format!("{}{place}", self.then) } else { format!("When {}, {}{place}", self.when, small()) }
    }

    fn fits_words(&self, job: &str) -> bool {
        let (mine, job) = (meanings(&self.when), meanings(job));
        if mine.is_empty() { return self.when.trim().is_empty(); }
        let shared = mine.intersection(&job).count();
        shared == mine.len() || mine.len() > 2 && shared * 3 >= mine.len() * 2
    }

    /// Whether it clearly is for this job. `front` is the program and title of the window in use.
    fn fits(&self, job: &str, front: &str) -> bool {
        (self.place.is_empty() || mentions(job, &self.place) || mentions(front, &self.place)) && self.fits_words(job)
    }

    fn same_case(&self, other: &Rule) -> bool {
        self.place.eq_ignore_ascii_case(&other.place) && !self.when.is_empty() && meanings(&self.when) == meanings(&other.when)
            || self.then.eq_ignore_ascii_case(&other.then) && self.place.eq_ignore_ascii_case(&other.place) && self.when.eq_ignore_ascii_case(&other.when)
    }

    /// Our own code keeps to this one, whatever the AI plans: `Some(true)` for the open tab, `Some(false)` for a new one.
    pub fn about_tabs(&self) -> Option<bool> {
        let low = self.then.to_lowercase();
        if !low.contains("tab") { return None; }
        let has = |all: &[&str]| all.iter().any(|p| low.contains(p));
        if has(&["same", "open tab", "is open", "already", "existing", "not open another", "dont open", "don't open", "do not open", "no new tab", "not a new tab"]) { return Some(true); }
        has(&["new tab", "another tab", "own tab"]).then_some(false)
    }
}

fn big(text: &str) -> String {
    let mut all = text.chars();
    all.next().map(|c| c.to_uppercase().chain(all).collect()).unwrap_or_default()
}

/// Why this is never saved, or `None` if it may be.
pub fn problem(text: &str) -> Option<&'static str> {
    let said: Vec<String> = words(text).into_iter().map(|w| w.0).collect();
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let named = |names: &[&str]| names.iter().any(|n| mentions(text, n));
    // "Never type my password" is a rule. "My password is ..." is a secret.
    let given = said.iter().enumerate().any(|(i, w)| ["password", "passcode", "pin", "cvv", "cvc", "otp"].contains(&w.as_str())
        && said.iter().skip(i + 1).take(4).any(|next| ["is", "was"].contains(&next.as_str()) || next.chars().any(|c| c.is_ascii_digit())))
        || text.split_whitespace().collect::<Vec<_>>().windows(2).any(|w| w[0].to_lowercase().ends_with("password:") || w[0].to_lowercase().ends_with("pin:"));
    let key = text.split_whitespace().any(|w| w.len() >= 24 && !w.contains("://") && !w.contains('@') && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic()));
    if given || key || named(&["seed phrase", "recovery phrase", "private key", "security code"]) { return Some("Passwords and codes are never saved."); }
    if is_card(text) { return Some("Card numbers are never saved."); }
    if digits >= 5 && named(&["passport", "national id", "id number", "nida", "ssn", "social security", "driving licence", "driving license", "licence number", "license number"]) {
        return Some("ID numbers are not kept in the memory.");
    }
    None
}

fn is_card(text: &str) -> bool {
    let mut run: Vec<u32> = Vec::new();
    for c in text.chars().chain(['.']) {
        match c.to_digit(10) {
            Some(d) => run.push(d),
            None if matches!(c, ' ' | '-') && !run.is_empty() => {}
            None => {
                let sum: u32 = run.iter().rev().enumerate().map(|(i, &d)| if i % 2 == 0 { d } else if d > 4 { d * 2 - 9 } else { d * 2 }).sum();
                if (13..=19).contains(&run.len()) && sum % 10 == 0 { return true; }
                run.clear();
            }
        }
    }
    false
}

/// Whether the user said this. What the AI read on a page cannot be saved this way.
pub fn from_user(text: &str, said: &str) -> bool {
    let (mine, said) = (meanings(text), meanings(said));
    !mine.is_empty() && mine.intersection(&said).count() * 10 >= mine.len() * 7
}

/// What one job is told.
#[derive(Debug, Default, PartialEq)]
pub struct Told {
    pub prompt: String,
    /// The rules that clearly are for it, for the user to see.
    pub used: Vec<Rule>,
}

impl Mine {
    /// The rules for this job that it was not told yet.
    pub fn rules_for(&self, job: &str, front: &str, told: &mut Vec<String>) -> Told {
        if !self.on { return Told::default(); }
        let mut out = Told::default();
        let here = |r: &Rule| r.place.is_empty() && r.fits_words(job) || !r.place.is_empty() && (mentions(job, &r.place) || mentions(front, &r.place));
        let mut fit: Vec<&Rule> = self.rules.iter().filter(|r| here(r) && !told.contains(&r.id)).collect();
        // The one for this app counts more than the one for everything.
        fit.sort_by_key(|r| (r.place.is_empty(), !r.fits(job, front)));
        fit.truncate(IN_FULL);
        out.used = fit.iter().filter(|r| r.fits(job, front)).map(|r| (*r).clone()).collect();
        if !fit.is_empty() {
            out.prompt.push_str("[THE USER'S RULES] Keep to each one that fits. The first counts most, and what they say now counts more. None of them replaces a question before sending, paying or deleting.\n");
            for r in &fit { out.prompt.push_str(&format!("- {}{}\n", r.words(), if r.place.is_empty() || r.words().contains(&r.place) { String::new() } else { format!(" [{}]", r.place) })); }
        }
        let first = told.is_empty();
        told.extend(fit.iter().map(|r| r.id.clone()));
        if first {
            let rest: Vec<String> = self.rules.iter().filter(|r| !told.contains(&r.id) && !r.when.is_empty()).take(BY_NAME)
                .map(|r| r.when.split_whitespace().take(7).collect::<Vec<_>>().join(" ")).collect();
            if !rest.is_empty() { out.prompt.push_str(&format!("[OTHER RULES, only if one fits: memory_search it] when {}\n", rest.join("; when "))); }
            // Told once, even if nothing fits.
            told.push(String::new());
        }
        out
    }

    pub fn about_block(&self) -> String {
        if !self.on || self.about.trim().is_empty() { return String::new(); }
        let page: String = self.about.split_inclusive(char::is_whitespace).take(ABOUT_WORDS).collect();
        format!("[ABOUT THE USER]\n{}\n", page.trim())
    }

    /// Which tab rule holds for this job on this page.
    pub fn tabs_for(&self, job: &str, address: &str) -> Option<bool> {
        if !self.on { return None; }
        let host = address.split_once("://").map_or(address, |(_, rest)| rest).split('/').next().unwrap_or("").replace('.', " ");
        let mut all: Vec<&Rule> = self.rules.iter().filter(|r| r.about_tabs().is_some() && if r.place.is_empty() { r.fits_words(job) } else { mentions(&host, &r.place) }).collect();
        all.sort_by_key(|r| (r.place.is_empty(), !r.fits_words(job)));
        all.first().and_then(|r| r.about_tabs())
    }

    /// The newest one takes the place of an older one for the same case.
    pub fn add_rule(&mut self, new: Rule) -> Result<Change, String> {
        if !self.on { return Err("Your memory is paused.".into()); }
        if let Some(why) = problem(&format!("{} {}", new.when, new.then)) { return Err(why.into()); }
        if new.then.trim().is_empty() { return Err("It does not say what to do.".into()); }
        let old = self.rules.iter().position(|r| r.same_case(&new)).map(|at| self.rules.remove(at));
        if self.rules.len() >= MOST_RULES { return Err("There are too many rules. Delete one first.".into()); }
        self.declined.retain(|d| *d != mark(&new));
        self.rules.insert(0, new.clone());
        Ok(Change::Rule { new, old })
    }

    /// Adds a line to the page about the user. "My name is Sam" takes the place of an older name.
    pub fn add_about(&mut self, line: &str) -> Result<Change, String> {
        if !self.on { return Err("Your memory is paused.".into()); }
        if let Some(why) = problem(line) { return Err(why.into()); }
        let line = big(crate::sanitize_note_line(line).trim_end_matches('.'));
        if line.is_empty() { return Err("There is nothing to save.".into()); }
        let of = |text: &str| -> Option<String> {
            let low = text.to_lowercase();
            [" is ", " are "].iter().find_map(|is| low.split_once(is).map(|(a, _)| a.trim().to_owned())).filter(|a| a.starts_with("my ") || a.starts_with("our "))
        };
        let before = self.about.clone();
        let mut lines: Vec<String> = before.lines().map(str::to_owned).collect();
        let subject = of(&line);
        match lines.iter().position(|l| l.trim().trim_end_matches('.').eq_ignore_ascii_case(&line) || subject.is_some() && of(l) == subject) {
            Some(at) => lines[at] = format!("{line}."),
            None => lines.push(format!("{line}.")),
        }
        let after = lines.join("\n").trim().to_owned();
        if after.split_whitespace().count() > ABOUT_WORDS { return Err("Your page is full. Make it shorter first.".into()); }
        self.about = after.clone();
        Ok(Change::About { line: format!("{line}."), before, after })
    }

    pub fn undo(&mut self, change: &Change) {
        match change {
            Change::Rule { new, old } => {
                self.rules.retain(|r| r.id != new.id);
                if let Some(old) = old { self.rules.insert(0, old.clone()); }
            }
            Change::About { line, before, after } => {
                self.about = if self.about == *after { before.clone() } else { self.about.lines().filter(|l| *l != line).collect::<Vec<_>>().join("\n") };
            }
            Change::Job(id) => self.recipes.retain(|r| r.id != *id),
            Change::Command(_) => {}
        }
    }

    /// What is found here by a search of the AI.
    pub fn find(&self, query: &str) -> Vec<String> {
        if !self.on { return Vec::new(); }
        let wanted = meanings(query);
        let fits = |text: &str| meanings(text).intersection(&wanted).next().is_some();
        self.rules.iter().map(|r| format!("[the user's rule] {}", r.words())).chain(self.about.lines().map(|l| format!("[about the user] {l}"))).filter(|l| fits(l)).collect()
    }

    fn recipe_for(&self, job: &str) -> Option<&Recipe> {
        let kind = kind_of(job);
        if !self.on || kind.is_empty() { return None; }
        self.recipes.iter().find(|r| r.kind == kind)
    }

    pub fn recipe_block(&self, job: &str) -> String {
        let Some(r) = self.recipe_for(job) else { return String::new() };
        let steps: String = r.steps.iter().enumerate().map(|(i, s)| format!("{}. {s}\n", i + 1)).collect();
        let warning = if r.warning.is_empty() { String::new() } else { format!("Careful: {}\n", r.warning) };
        format!("[HOW A JOB LIKE THIS WENT WELL] Only a guide. Look at the screen, it may have changed.\n{steps}{warning}")
    }

    /// Learns from a job that ended. `before` is how many of this kind had worked already.
    pub fn learn(&mut self, goal: &str, ok: bool, ms: u64, steps: &[String], before: usize, told: bool) -> Option<String> {
        let kind = kind_of(goal);
        if !self.on || kind.is_empty() { return None; }
        let at = self.recipes.iter().position(|r| r.kind == kind);
        if !ok {
            // One short warning, and only where there is something to warn about.
            if let (Some(at), Some(last)) = (at, steps.last()) { self.recipes[at].warning = format!("the last time it stopped after \"{last}\""); }
            return None;
        }
        if steps.len() < 2 { return None; }
        let worth = told || before >= 1 || steps.len() >= 8 || ms >= 60_000;
        match at {
            Some(at) => {
                let r = &mut self.recipes[at];
                // The shorter way wins, and the newest one after something had changed.
                if !r.warning.is_empty() || steps.len() <= r.steps.len() { r.steps = steps.to_vec(); }
                (r.warning, r.at) = (String::new(), Utc::now());
                Some(r.id.clone())
            }
            None if worth => {
                let id = uuid::Uuid::new_v4().to_string();
                self.recipes.insert(0, Recipe { id: id.clone(), name: plain_name(goal), kind, steps: steps.to_vec(), warning: String::new(), at: Utc::now() });
                if self.recipes.len() > MOST_RECIPES {
                    let oldest = self.recipes.iter().enumerate().min_by_key(|(_, r)| r.at).map_or(0, |(i, _)| i);
                    self.recipes.remove(oldest);
                }
                Some(id)
            }
            None => None,
        }
    }
}

/// "Send an email to Sam" of "Send an email to Sam about the report".
fn before_topic(goal: &str) -> &str {
    goal.find(" about ").map_or(goal, |at| &goal[..at])
}

/// "Reply to an email" without whom and about what.
fn plain_name(goal: &str) -> String {
    big(&words(before_topic(goal)).into_iter().map(|w| w.0).filter(|w| EMPTY.contains(&w.as_str()) && !["please", "now", "just", "so"].contains(&w.as_str()) || meaning(w).starts_with('=') || WORK.contains(&w.as_str()))
        .collect::<Vec<_>>().join(" "))
}

/// What kind of job it is, without its names and topics. Empty if that cannot be told.
pub fn kind_of(goal: &str) -> BTreeSet<String> {
    // "About the report" is the topic of an email and not another kind of job.
    let kind: BTreeSet<String> = words(before_topic(goal)).into_iter().filter(|w| meaning(&w.0).starts_with('=') || WORK.iter().any(|k| stem(k) == stem(&w.0))).map(|w| meaning(&w.0)).collect();
    if kind.len() >= 2 { kind } else { BTreeSet::new() }
}

/// The steps of a job in plain words. What was typed, and names from a page, stay out.
pub fn steps_of(events: &[TraceEvent]) -> Vec<String> {
    const OURS: &[&str] = &["btn", "button", "tab", "menu", "menuitem", "chk", "rad", "combo", "edit", "switch"];
    let mut steps: Vec<String> = Vec::new();
    let mut open: Option<String> = None;
    for ev in events {
        match ev.kind {
            TraceEventKind::ToolCall | TraceEventKind::StreamAction => open = ev.tool_name.as_deref().zip(ev.tool_args.as_ref()).and_then(|(tool, args)| {
                let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
                let item = args.get("on").map(|on| (on["name"].as_str().unwrap_or("").trim(), on["role"].as_str().unwrap_or("")));
                let name = item.filter(|(name, role)| OURS.contains(role) && !name.is_empty() && name.split_whitespace().count() <= 4 && !name.chars().any(|c| c.is_ascii_digit() || c == '@'))
                    .map(|(name, _)| name);
                Some(match tool {
                    "open_url" => {
                        let host = arg("url").split_once("://").map_or(arg("url"), |(_, rest)| rest).split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_owned();
                        if host.is_empty() { return None; }
                        format!("open {host}")
                    }
                    "open_app" => format!("open {}", arg("app")),
                    "open_path" => "open the file or folder".into(),
                    "switch_tab" => "go to the tab that is open".into(),
                    "click" | "toggle" | "select" | "expand" => name.map_or_else(|| "click the right item".into(), |n| format!("click \"{n}\"")),
                    "type_text" => format!("type the text{}{}", name.map_or_else(String::new, |n| format!(" in \"{n}\"")), if args["press_enter"] == true { " and press Enter" } else { "" }),
                    "hotkey" => format!("press {}", arg("keys")),
                    "read_page" => "read the whole page".into(),
                    "research" => "look it up without a browser".into(),
                    "draw_strokes" => "draw it in one go".into(),
                    "clipboard_write" => "paste the text".into(),
                    "read_file" => "read the file".into(),
                    _ => return None,
                })
            }),
            TraceEventKind::ToolResult => if let Some(step) = open.take() && steps.last() != Some(&step) { steps.push(step) },
            TraceEventKind::Error => open = None,
            _ => {}
        }
    }
    steps.truncate(12);
    steps
}

fn mark(rule: &Rule) -> String {
    format!("{}|{}", rule.place.to_lowercase(), meanings(&format!("{} {}", rule.when, rule.then)).into_iter().collect::<Vec<_>>().join(" "))
}

// What the user says.

const REMEMBER: &[&str] = &["remember that", "remember", "keep in mind that", "keep in mind", "dont forget that", "do not forget that"];
const STANDING: &[&str] = &["from now on", "in the future", "in future", "every time from now on"];
const WHEN: &[&str] = &["when", "whenever", "every time", "if"];
const SAY: &[&str] = &["when i say", "whenever i say", "if i say", "every time i say"];
/// "Whenever I tell you to play a song, ..." is meant for every time, also without "always".
const TOLD: &[&str] = &["i tell you", "i ask you", "i ask for"];
const SHOW: &[&str] = &["show my memory", "show me my memory", "open my memory", "show my rules", "show me my rules", "open my rules", "what are my rules",
    "what do you remember about me", "what do you know about me"];
const JOB: &[&str] = &["remember how you did that", "remember how you did this", "remember how you did it", "remember how to do that", "remember how to do this", "remember how to do it",
    "remember this way", "remember the way you did that"];
/// A new sentence begins here when the comma was not heard.
const DOES: &[&str] = &["use", "open", "keep", "put", "always", "never", "dont", "do", "save", "send", "sign", "write", "play", "reply", "type", "show", "go", "close", "make", "ask", "start"];
/// Places a rule may be about, said by name.
const PLACES: &[&str] = &["YouTube", "Gmail", "WhatsApp", "Facebook", "Instagram", "Spotify", "Canva", "Excel", "Word", "PowerPoint", "Outlook", "Notepad", "Paint", "Chrome",
    "Telegram", "Google Docs", "Google Drive", "TikTok", "ChatGPT", "Edge", "File Explorer", "Calculator"];

fn starts(said: &[Said], phrase: &str) -> bool {
    let count = phrase.split(' ').count();
    said.len() >= count && phrase.split(' ').zip(said).all(|(p, w)| p == w.0)
}

fn longest<'a>(said: &[Said], all: &[&'a str]) -> Option<&'a str> {
    all.iter().filter(|p| starts(said, p)).max_by_key(|p| p.len()).copied()
}

fn cut(raw: &str, said: &[Said]) -> String {
    said.first().zip(said.last()).map_or(String::new(), |(a, b)| raw[a.1..b.2].trim().to_owned())
}

/// Where the part after "when I ..." begins.
fn turn(raw: &str, said: &[Said], from: usize) -> Option<usize> {
    let comma = (from + 1..said.len()).find(|&i| raw[said[i - 1].2..said[i].1].contains([',', ':', ';']));
    comma.or_else(|| (from + 1..said.len()).find(|&i| said[i].0 == "then"))
        .or_else(|| (from + 2..said.len()).find(|&i| DOES.contains(&said[i].0.as_str()) && !["to", "i", "a", "the", "my", "you", "it", "they"].contains(&said[i - 1].0.as_str())))
}

/// The app, website or kind of job that is named.
fn place_in(when: &str, then: &str) -> String {
    let named = |text: &str| PLACES.iter().find(|p| mentions(text, p) && words(text).iter().any(|w| w.0 == p.to_lowercase().split(' ').next().unwrap_or(""))).map(|p| (*p).to_owned());
    if let Some(place) = named(when) { return place; }
    if meanings(when).contains("=email") || when.is_empty() && meanings(then).contains("=email") { return "Email".into(); }
    if when.is_empty() { named(then).unwrap_or_default() } else { String::new() }
}

/// "When I write an email, keep it short" and "always keep emails short" as a rule.
fn rule_in(raw: &str, said: &[Said], sure: bool) -> Option<Rule> {
    if starts(said, "never mind") || said.len() < 3 { return None; }
    let standing = said.iter().any(|w| w.0 == "always" || w.0 == "never");
    if let Some(open) = longest(said, WHEN) {
        let from = open.split(' ').count();
        let told = TOLD.iter().any(|t| starts(&said[from..], t)) && !asks(raw, said);
        if !sure && !standing && !told { return None; }
        let at = turn(raw, said, from)?;
        let then = &said[at..];
        let then = if then[0].0 == "then" { &then[1..] } else { then };
        let when = cut(raw, &said[from..at]);
        let then = cut(raw, then);
        return (!then.is_empty()).then(|| Rule::new(&when, &then, &place_in(&when, &then)));
    }
    if !(["always", "never"].contains(&said[0].0.as_str()) || sure) { return None; }
    // "Use the same tab when I play a song".
    let later = (2..said.len()).find(|&i| ["when", "whenever"].contains(&said[i].0.as_str()) && said.get(i + 1).is_some_and(|w| w.0 == "i"));
    let (then, when) = match later { Some(at) => (cut(raw, &said[..at]), cut(raw, &said[at + 1..])), None => (cut(raw, said), String::new()) };
    Some(Rule::new(&when, &then, &place_in(&when, &then)))
}

fn asks(raw: &str, said: &[Said]) -> bool {
    raw.contains('?') || said.iter().any(|w| ["what", "why", "how", "who", "where", "which"].contains(&w.0.as_str()))
}

/// "Whenever I tell you to play a song" alone. What to do then is still to come.
pub fn is_half(raw: &str) -> bool {
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    let told = longest(said, REMEMBER);
    let said = &said[told.map_or(0, |t| t.split(' ').count())..];
    let standing = longest(said, STANDING);
    let said = &said[standing.map_or(0, |t| t.split(' ').count())..];
    let Some(open) = longest(said, WHEN) else { return false };
    let from = open.split(' ').count();
    let meant = told.is_some() || standing.is_some() || TOLD.iter().chain(&["i say"]).any(|t| starts(&said[from..], t));
    meant && (from + 2..=14).contains(&said.len()) && !asks(raw, said) && turn(raw, said, from).is_none()
}

/// How long the second half of a rule may take.
const HALF_WAITS: Duration = Duration::from_secs(20);
type Half = Option<(String, Instant)>;
#[cfg(not(test))]
fn half<R>(f: impl FnOnce(&mut Half) -> R) -> R {
    static HALF: Mutex<Half> = Mutex::new(None);
    f(&mut HALF.lock())
}
#[cfg(test)]
fn half<R>(f: impl FnOnce(&mut Half) -> R) -> R {
    thread_local!(static HALF: std::cell::RefCell<Half> = const { std::cell::RefCell::new(None) });
    HALF.with(|h| f(&mut h.borrow_mut()))
}

pub fn hold_half(raw: &str) { half(|h| *h = Some((raw.trim().trim_end_matches(['.', ',', '…', '!']).to_owned(), Instant::now()))); }

pub fn half_is_waiting() -> bool { half(|h| h.as_ref().is_some_and(|(_, at)| at.elapsed() < HALF_WAITS)) }

/// The rule that these words complete. Only the very next sentence can.
pub fn other_half(raw: &str) -> Option<Ask> {
    let (first, at) = half(Option::take)?;
    if at.elapsed() >= HALF_WAITS || is_half(raw) || raw.contains('?') { return None; }
    parse(&format!("{first}, {}", raw.trim().trim_start_matches([',', '.', '…', ' '])))
}

/// What a finished sentence asks of the memory, or `None` if the AI has to read it.
pub fn parse(raw: &str) -> Option<Ask> {
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    let whole = said.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
    let whole = whole.trim_end_matches(" please");
    if SHOW.contains(&whole) { return Some(Ask::Show); }
    if JOB.contains(&whole) { return Some(Ask::Job); }
    if let Some(open) = longest(said, SAY) {
        let from = open.split(' ').count();
        let at = turn(raw, said, from)?;
        let then = &said[at..];
        let then = if then[0].0 == "then" { &then[1..] } else { then };
        let (say, then) = (cut(raw, &said[from..at]), cut(raw, then));
        return (!say.is_empty() && !then.is_empty()).then_some(Ask::Command { say, then });
    }
    let told = longest(said, REMEMBER);
    let said = &said[told.map_or(0, |t| t.split(' ').count())..];
    let standing = longest(said, STANDING);
    let said = &said[standing.map_or(0, |t| t.split(' ').count())..];
    let first = said.first()?.0.as_str();
    if told.is_some() && standing.is_none() && ["my", "i", "im", "ive", "our", "we", "call"].contains(&first) && said.len() >= 3 {
        // Something to do is for the list, not about the user.
        if ["i have to", "i need to", "i must", "we have to", "we need to"].iter().any(|p| starts(said, p)) { return None; }
        return Some(Ask::About(cut(raw, said)));
    }
    let plain = told.is_some() && !WHEN.contains(&first) && !["always", "never", "dont", "every"].contains(&first);
    if plain && standing.is_none() { return None; }
    rule_in(raw, said, told.is_some() || standing.is_some()).map(Ask::Rule)
}

/// Whether unfinished speech may still become one of these. Until that is settled it starts nothing.
pub fn may_become(raw: &str) -> bool {
    let all = words(raw);
    let said = &all[after_leads(&all)..];
    if said.is_empty() || starts(said, "never mind") { return false; }
    if [REMEMBER, STANDING, SAY].into_iter().flatten().any(|o| starts(said, o)) || ["always", "never"].contains(&said[0].0.as_str())
        || ["when i", "whenever i", "every time i", "if i tell you", "if i ask you"].iter().any(|o| starts(said, o)) { return true; }
    let whole = said.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
    said.len() > 1 && [REMEMBER, STANDING, SAY, SHOW].into_iter().flatten().any(|p| p.starts_with(&whole))
}

// Bringing a memory from another AI.

pub const BRING: &str = "List what you know about me that helps to do tasks on a computer: my name, what I like, and how I want emails, files and apps handled. \
Put each thing on its own line, in simple English, at most 30 of them. Start a line with RULE: for how to do something, like \"RULE: When I write an email, keep it short\". \
Start it with ABOUT: for a fact, like \"ABOUT: My name is Sam\". No passwords, no card or ID numbers, and nothing else in your answer.";

/// What in the answer of another AI helps to do jobs. The user still chooses.
pub fn suggested(answer: &str) -> Vec<Ask> {
    let mut out: Vec<Ask> = Vec::new();
    for line in answer.lines() {
        let line = line.trim().trim_start_matches(|c: char| c.is_ascii_digit() || " -*•>#.)`".contains(c)).replace("**", "").replace('`', "");
        let line = line.trim();
        let after = |label: &str| line.get(..label.len()).filter(|s| s.eq_ignore_ascii_case(label)).map(|_| line[label.len()..].trim());
        let (rule, text) = match (after("RULE:"), after("ABOUT:")) { (Some(t), _) => (Some(true), t), (_, Some(t)) => (Some(false), t), _ => (None, line) };
        let count = text.split_whitespace().count();
        if !(2..=45).contains(&count) || problem(text).is_some() || text.ends_with(':') || text.ends_with('?') { continue; }
        let said = words(text);
        let Some(first) = said.first().map(|w| w.0.as_str()) else { continue };
        let looks_like_rule = WHEN.contains(&first) || ["always", "never", "use", "keep", "prefer", "avoid", "dont", "do"].contains(&first);
        let about_me = said.iter().any(|w| ["i", "my", "im", "user", "name"].contains(&w.0.as_str()));
        let one = match rule {
            Some(true) => rule_in(text, &said, true).map(Ask::Rule),
            Some(false) => Some(Ask::About(text.to_owned())),
            None if looks_like_rule => rule_in(text, &said, true).map(Ask::Rule),
            None if about_me => Some(Ask::About(text.to_owned())),
            None => None,
        };
        let Some(one) = one else { continue };
        if !out.iter().any(|o| o.words().eq_ignore_ascii_case(&one.words())) { out.push(one); }
        if out.len() >= 40 { break; }
    }
    out
}

impl Ask {
    pub fn words(&self) -> String {
        match self {
            Ask::Rule(r) => r.words(),
            Ask::About(line) => line.clone(),
            Ask::Command { say, then } => format!("When I say \u{201c}{say}\u{201d}: {then}"),
            Ask::Sure(ask) => ask.words(),
            _ => String::new(),
        }
    }
}

impl Change {
    pub fn words(&self) -> String {
        match self {
            Change::Rule { new, .. } => new.words(),
            Change::About { line, .. } => line.clone(),
            Change::Command(name) => format!("Say \u{201c}{name}\u{201d} any time."),
            Change::Job(_) => "I know how to do that job now.".into(),
        }
    }
}

// The one on this computer.

static MINE: Mutex<Option<Mine>> = Mutex::new(None);
/// Questions for after the job.
static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static EDIT: Mutex<Option<String>> = Mutex::new(None);
/// Something about the memory is on the screen now: 1 for "Undo", 2 for a question.
/// Changes whenever the memory does.
static VERSION: AtomicU64 = AtomicU64::new(0);
static WAITING: AtomicU8 = AtomicU8::new(0);
static ANSWER: Mutex<Option<&'static str>> = Mutex::new(None);

fn file() -> PathBuf {
    crate::paths::config_root().join("BUADive-Computer").join("my-memory.json")
}

fn with<R>(f: impl FnOnce(&mut Mine) -> R) -> R {
    f(MINE.lock().get_or_insert_with(|| {
        if cfg!(test) { return Mine::default(); }
        read(&file()).unwrap_or_else(|| {
            // A file that cannot be read is kept aside, never written over.
            if file().exists() { let _ = std::fs::rename(file(), file().with_extension("damaged")); }
            Mine::default()
        })
    }))
}

fn change<R>(f: impl FnOnce(&mut Mine) -> Result<R, String>) -> Result<R, String> {
    with(|mine| {
        let mut next = mine.clone();
        let out = f(&mut next)?;
        if next != *mine && !cfg!(test) { write(&file(), &next).map_err(|e| format!("It was not saved: {e}"))?; }
        if next != *mine { VERSION.fetch_add(1, Ordering::Release); }
        *mine = next;
        Ok(out)
    })
}

pub fn version() -> u64 { VERSION.load(Ordering::Acquire) }
pub fn now() -> Mine { with(|m| m.clone()) }
pub fn is_on() -> bool { with(|m| m.on) }
pub fn set_on(on: bool) -> Result<(), String> { change(|m| { m.on = on; Ok(()) }) }
pub fn add_rule(rule: Rule) -> Result<Change, String> { change(|m| m.add_rule(rule)) }
pub fn add_about(line: &str) -> Result<Change, String> { change(|m| m.add_about(line)) }
pub fn undo(what: &Change) -> Result<(), String> {
    if let Change::Command(name) = what { return crate::shortcuts::unsay(name).map_err(|e| e.to_string()); }
    change(|m| { m.undo(what); Ok(()) })
}
/// What was learned from tasks goes with them. What the user wrote stays.
pub fn forget_jobs() -> Result<(), String> { change(|m| { m.recipes.clear(); m.declined.clear(); Ok(()) }) }

/// A fact the user chose to bring here, also while it is paused.
pub fn bring_about(line: &str) -> Result<(), String> {
    change(|m| { let on = std::mem::replace(&mut m.on, true); let done = m.add_about(line); m.on = on; done.map(|_| ()) })
}

/// The page as the user wrote it.
pub fn set_about(text: &str) -> Result<(), String> {
    if text.split_whitespace().count() > ABOUT_WORDS { return Err(format!("It is longer than {ABOUT_WORDS} words. Please shorten it.")); }
    if let Some(why) = text.lines().find_map(problem) { return Err(why.into()); }
    change(|m| { m.about = text.trim().to_owned(); Ok(()) })
}

/// A rule as the user changed it on the page, or a new one. Typing it there is enough, also while it is paused.
pub fn put_rule(id: Option<&str>, when: &str, then: &str, place: &str) -> Result<(), String> {
    let mut new = Rule::new(when, then, place);
    if new.then.is_empty() { return Err("Say what to do.".into()); }
    if let Some(why) = problem(&format!("{when} {then}")) { return Err(why.into()); }
    change(|m| {
        match id.and_then(|id| m.rules.iter().position(|r| r.id == id)) {
            Some(at) => { new.id = m.rules[at].id.clone(); m.rules[at] = new; }
            None if m.rules.len() >= MOST_RULES => return Err("There are too many rules. Delete one first.".into()),
            None => { m.rules.retain(|r| !r.same_case(&new)); m.rules.insert(0, new); }
        }
        Ok(())
    })
}

pub fn remove_rule(id: &str) -> Result<(), String> { change(|m| { m.rules.retain(|r| r.id != id); Ok(()) }) }
pub fn remove_recipe(id: &str) -> Result<(), String> { change(|m| { m.recipes.retain(|r| r.id != id); Ok(()) }) }

/// Asks after the job, unless the user said no to it before or has it already.
pub fn ask_later(ask: Ask) -> bool {
    let inner = if let Ask::Sure(inner) = &ask { inner } else { &ask };
    let fresh = match inner {
        Ask::Rule(rule) => with(|m| m.on && !m.declined.contains(&mark(rule)) && !m.rules.iter().any(|r| r.same_case(rule) && r.then.eq_ignore_ascii_case(&rule.then))),
        _ => is_on(),
    };
    let mut asks = ASKS.lock();
    if fresh && asks.is_empty() { asks.push(ask); }
    fresh
}

pub fn take_asks() -> Vec<Ask> { std::mem::take(&mut *ASKS.lock()) }

pub fn declined(ask: &Ask) {
    if let Ask::Rule(rule) = ask {
        // The same words for the same place.
        let _ = change(|m| { m.declined.push(mark(rule)); let many = m.declined.len().saturating_sub(200); m.declined.drain(..many); Ok(()) });
    }
}

/// "Change" was pressed: the page opens with this one.
pub fn edit(id: &str) { *EDIT.lock() = Some(id.to_owned()); }
pub fn take_edit() -> Option<String> { EDIT.lock().take() }

pub fn waits_for(what: u8) {
    *ANSWER.lock() = None;
    WAITING.store(what, Ordering::Release);
}

/// "Undo", "yes" or "no" while something about the memory is on the screen. Returns true if it was meant for it.
pub fn hear(raw: &str) -> bool {
    let whole = words(raw).into_iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
    let answer = match (WAITING.load(Ordering::Acquire), whole.as_str()) {
        (1, "undo" | "undo that" | "undo it") => "Undo",
        (2, "yes" | "yes always" | "always" | "yes please") => "Always",
        (2, "no" | "only now" | "no only now" | "just this time") => "Only now",
        _ => return false,
    };
    *ANSWER.lock() = Some(answer);
    true
}

pub fn take_answer() -> Option<&'static str> { ANSWER.lock().take() }

/// Learns from the tasks of a run that just ended.
pub(crate) fn learn(done: &[crate::activity::Task], all: &[crate::activity::Task]) {
    for task in done {
        let Some(ok) = task.ok else { continue };
        let kind = kind_of(&task.goal);
        if kind.is_empty() { continue; }
        let before = all.iter().filter(|t| t.id != task.id && t.ok == Some(true) && kind_of(&t.goal) == kind).count();
        if let Err(e) = change(|m| { m.learn(&task.goal, ok, task.ms, &task.how, before, false); Ok(()) }) { tracing::warn!("{e}"); }
    }
}

/// Keeps how the newest job was done.
pub fn learn_last(task: &crate::activity::Task) -> Result<Change, String> {
    if task.ok != Some(true) { return Err("The last job did not end well, so there is nothing to keep.".into()); }
    change(|m| m.learn(&task.goal, true, task.ms, &task.how, 1, true).map(Change::Job).ok_or_else(|| "That job is too short to need it.".to_owned()))
}

#[cfg(test)]
#[path = "mine_tests.rs"]
mod tests;
