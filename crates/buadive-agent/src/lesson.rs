//! Teaching: one mark and one short sentence at a time. The user clicks for real, the app watches and goes
//! on. The AI only sends what to show. Clicks, words, waiting and pace are decided here, without the AI.
use crate::executor::{first_text, note_items, note_target, ExecutedAction, ToolExecutor};
use crate::harness::{Activity, LiveStatus};
use crate::spoken::{self, part_ended, say_part, spoken_part};
use anyhow::{anyhow, ensure, Result};
use buadive_core::{AppConfig, SteerEvent, SteeringHub};
use buadive_cursor::{bubble_answer, clear_notes, hide_bubble, show_bubble, show_guide, Bubble, Guiding, Near, Note, Touch};
use buadive_providers::PlannedStep;
use buadive_uia::{Rect, UiNode, UiSnapshot};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

type Edges = (i32, i32, i32, i32);

/// The user did what was marked, and what comes next has to be seen first.
const MORE: &str = "The next steps";

/// The most steps of a lesson or parts of a story. They come one at a time.
const MOST_STEPS: usize = 8;
/// The most things that are marked together.
const MOST_MARKS: usize = buadive_cursor::MAX_NOTES;
const MOST_WORDS: usize = 24;
/// Who does nothing for this long may be stuck, and is offered help once.
const STUCK: Duration = Duration::from_secs(14);
/// After this long without the user, the lesson ends by itself.
const LEFT_ALONE: Duration = Duration::from_secs(300);
/// Numbers to choose from do not wait as long.
const CHOOSING: Duration = Duration::from_secs(60);
/// The longest a part waits for the voice to begin, and to end.
const VOICE_BEGINS: Duration = Duration::from_secs(3);
const VOICE_ENDS: Duration = Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// The user does each step.
    Lesson,
    /// Numbers on the main things. The user picks one to learn.
    Choose,
    /// A picture or page explained part after part.
    Parts,
    /// The winner, and the second best if the user asks.
    Best,
}

/// How a note step teaches, or `None` for ordinary notes.
pub(crate) fn way(tool: &str, args: &Value) -> Option<Way> {
    if tool != "note" {
        return None;
    }
    match args.get("mode").and_then(Value::as_str).map(|m| m.trim().to_lowercase()).as_deref() {
        Some("lesson") => Some(Way::Lesson),
        Some("choose") => Some(Way::Choose),
        Some("parts") => Some(Way::Parts),
        Some("best") => Some(Way::Best),
        _ => (args.get("wait_click").and_then(Value::as_bool) == Some(true)).then_some(Way::Lesson),
    }
}

/// Keeps marks few, whatever the AI sent: a lesson sent in pieces becomes one, and a plan that does things
/// marks one thing at most, the last one.
pub(crate) fn tidy(steps: Vec<PlannedStep>) -> Vec<PlannedStep> {
    let mut out: Vec<PlannedStep> = Vec::with_capacity(steps.len());
    for step in steps {
        let kind = way(&step.tool, &step.args);
        let joins = matches!(kind, Some(Way::Lesson | Way::Parts));
        match out.last_mut() {
            Some(last) if joins && way(&last.tool, &last.args) == kind => {
                let mut items: Vec<Value> = note_items(&last.args).into_iter().cloned().collect();
                items.extend(note_items(&step.args).into_iter().cloned());
                last.args = json!({"mode": if kind == Some(Way::Lesson) { "lesson" } else { "parts" }, "items": items});
            }
            _ => out.push(step),
        }
    }
    let acts = |s: &PlannedStep| matches!(s.tool.as_str(), "click" | "type_text" | "toggle" | "select" | "expand" | "hotkey" | "drag");
    let plain = |s: &PlannedStep| {
        let over = |v: &Value| v.get("over").and_then(Value::as_bool) == Some(true);
        s.tool == "note" && way(&s.tool, &s.args).is_none() && !over(&s.args) && !note_items(&s.args).into_iter().any(over)
    };
    if out.iter().any(acts) {
        let last = out.iter().rposition(plain);
        let mut at = 0;
        out.retain(|s| {
            at += 1;
            !plain(s) || Some(at - 1) == last
        });
    }
    let doing = out.iter().any(acts);
    for step in out.iter_mut().filter(|s| plain(s) || matches!(s.tool.as_str(), "annotate_screen" | "highlight")) {
        let most = if doing { 1 } else { MOST_MARKS };
        if let Some(items) = step.args.get_mut("items").and_then(Value::as_array_mut) {
            items.truncate(most);
        }
    }
    out
}

/// What the user can say during a lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Next,
    Back,
    Again,
    ClickIt,
    Wait,
    Yes,
    Stop,
    Number(usize),
}

/// English, Swahili and Indonesian.
const WORDS: &[(Word, &[&str])] = &[
    (Word::Next, &["next", "next one", "next step", "the next one", "go on", "continue", "skip", "skip it", "skip this", "done",
        "i did it", "i did that", "did it", "got it", "what next", "what's next", "and then", "carry on",
        "endelea", "inayofuata", "ifuatayo", "nimemaliza", "nimefanya",
        "lanjut", "lanjutkan", "berikutnya", "selanjutnya", "sudah", "terus"]),
    (Word::Back, &["back", "go back", "previous", "previous one", "previous step", "one back", "the one before",
        "rudi", "rudi nyuma", "iliyopita", "kembali", "mundur", "sebelumnya"]),
    (Word::Again, &["again", "say it again", "say that again", "repeat", "repeat that", "repeat it", "once more", "one more time",
        "show me again", "tena", "rudia", "sema tena", "mara nyingine", "lagi", "ulangi", "sekali lagi", "ulang"]),
    (Word::ClickIt, &["click it for me", "click it", "click that for me", "click for me", "do it for me", "do that for me", "you do it",
        "you click it", "click that", "click this", "click on it", "do this for me", "do that", "press that", "press it", "press it for me", "can you click it", "can you click it for me", "can you do it for me", "do it",
        "bonyeza", "nibonyezee", "ibonyeze", "nifanyie hiyo", "nifanyie hilo", "bonyeza wewe", "nifanyie", "fanya wewe",
        "klik", "klikkan", "klik untuk saya", "tolong klikkan", "klikkan untuk saya", "kamu saja"]),
    (Word::Wait, &["wait", "wait a moment", "wait a minute", "wait a second", "hold on", "hold it", "pause", "one moment",
        "subiri", "subiri kidogo", "ngoja", "tunggu", "tunggu sebentar", "sebentar"]),
    (Word::Yes, &["yes", "yes please", "yeah", "yep", "sure", "yes click it", "ndiyo", "ndio", "sawa", "ya", "iya", "boleh"]),
    (Word::Stop, &["stop", "stop it", "stop the lesson", "end the lesson", "enough", "that's enough", "acha", "simama", "inatosha",
        "berhenti", "cukup"]),
];
const NUMBERS: [&[&str]; MOST_MARKS] = [
    &["1", "one", "first", "moja", "kwanza", "satu", "pertama"],
    &["2", "two", "second", "mbili", "pili", "dua", "kedua"],
    &["3", "three", "third", "tatu", "tiga", "ketiga"],
    &["4", "four", "fourth", "nne", "empat", "keempat"],
    &["5", "five", "fifth", "tano", "lima", "kelima"],
];
/// Words around a command that change nothing.
const AROUND: &[&str] = &["okay", "ok", "please", "now", "so", "um", "uh", "yeah", "tafadhali", "sasa", "tolong", "dong", "oke", "dulu"];

pub(crate) fn word(said: &str) -> Option<Word> {
    let text = said.to_lowercase().replace('’', "'");
    let mut words: Vec<&str> = text.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).collect();
    words.dedup();
    while words.len() > 1 && AROUND.contains(&words[0]) { words.remove(0); }
    while words.len() > 1 && AROUND.contains(&words[words.len() - 1]) { words.pop(); }
    // "Can you do that for me".
    if words.len() > 3 && matches!(words.as_slice(), ["can" | "could" | "will", "you", ..]) { words.drain(..2); }
    let text = words.join(" ");
    if let Some((word, _)) = WORDS.iter().find(|(_, forms)| forms.contains(&text.as_str())) {
        return Some(*word);
    }
    let mut bare: Vec<&str> = words.into_iter()
        .filter(|w| !["number", "the", "click", "press", "show", "me", "take", "nambari", "namba", "ya", "nomor", "yang"].contains(w))
        .collect();
    // "The second one".
    if bare.len() == 2 && bare[1] == "one" { bare.pop(); }
    if let [only] = bare.as_slice() && let Some(i) = NUMBERS.iter().position(|forms| forms.contains(only)) {
        return Some(Word::Number(i + 1));
    }
    match buadive_core::to_english(said).as_deref() {
        Some("stop" | "stop everything" | "cancel") => Some(Word::Stop),
        Some("wait") => Some(Word::Wait),
        _ => None,
    }
}

/// The lesson that listens now.
static LISTENER: Mutex<Option<UnboundedSender<Word>>> = Mutex::new(None);

/// A lesson is running. Half a sentence waits for its end then, because "next" may become "next to it is
/// a box, what is that".
pub(crate) fn listens() -> bool {
    LISTENER.lock().as_ref().is_some_and(|l| !l.is_closed())
}

/// Takes a sentence that is meant for the running lesson, so that it never costs a request.
pub(crate) fn heard(ev: &SteerEvent) -> bool {
    let guard = LISTENER.lock();
    let Some(lesson) = guard.as_ref() else { return false };
    match word(&ev.text) {
        Some(word) => lesson.send(word).is_ok(),
        None => crate::agenda::is_only_noise(ev) || matches!(ev.text.trim().trim_end_matches(['.', '!']).to_lowercase().as_str(), "okay" | "ok"),
    }
}

/// The step the user is at, for whoever has to tell talk with others from a word about the lesson.
static DOING: Mutex<String> = Mutex::new(String::new());

pub(crate) fn doing() -> Option<String> {
    listens().then(|| DOING.lock().clone())
}

/// Everything that can happen during a lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Touched(Touch),
    Said(Word),
    /// The words were read, or read aloud.
    Told,
    /// Nothing happened for a while.
    Stuck,
}

/// What to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Do {
    Nothing,
    /// Go to this step. It may be on a page that is only opening now.
    Show(usize),
    /// Go to this step only if it can be seen.
    Try(usize),
    Repeat,
    /// "Not that one", once.
    Hint,
    /// "Want me to click it?", once.
    Offer,
    Press,
    Hold,
    Find,
    Chosen(usize),
    End,
    Stop,
}

/// Where the user is. Knows nothing about screens, so that it can be tested with made up clicks.
#[derive(Debug)]
pub(crate) struct Course {
    way: Way,
    count: usize,
    pub at: usize,
    misses: usize,
    held: bool,
}

impl Course {
    pub fn new(way: Way, count: usize) -> Self {
        Self { way, count, at: 0, misses: 0, held: false }
    }

    /// The user is at this step now.
    pub fn arrive(&mut self, at: usize) {
        *self = Self { at, ..Self::new(self.way, self.count) };
    }

    fn onward(&self, sure: bool) -> Do {
        match self.at + 1 {
            next if next >= self.count => Do::End,
            next if sure => Do::Show(next),
            next => Do::Try(next),
        }
    }

    pub fn on(&mut self, event: Event) -> Do {
        use Event::*;
        // Clicks lead to new pages. Everything else stays on the screen that is there.
        let lesson = self.way == Way::Lesson;
        match (self.way, event) {
            (_, Said(Word::Stop)) => Do::Stop,
            (_, Touched(Touch::Gone(_))) => Do::Find,
            (_, Said(Word::Again)) => { self.held = false; Do::Repeat }
            (Way::Choose, Touched(Touch::On(i))) => Do::Chosen(i),
            (Way::Choose, Said(Word::Number(n))) if n <= self.count => Do::Chosen(n - 1),
            (Way::Choose, _) => Do::Nothing,
            (_, Said(Word::Next)) => self.onward(!lesson),
            (_, Said(Word::Back)) if self.at == 0 => Do::Repeat,
            (_, Said(Word::Back)) => if lesson { Do::Try(self.at - 1) } else { Do::Show(self.at - 1) },
            (Way::Lesson, Touched(Touch::On(_))) => self.onward(true),
            (Way::Lesson, Touched(Touch::Off)) => {
                self.misses += 1;
                match self.misses { 1 => Do::Hint, 2 => Do::Offer, _ => Do::Nothing }
            }
            // It was not offered yet, so "yes" means it from now on.
            (Way::Lesson, Stuck) if self.misses < 2 => { self.misses = 2; Do::Offer }
            (Way::Lesson, Said(Word::ClickIt)) => Do::Press,
            (Way::Lesson, Said(Word::Yes)) if self.misses >= 2 => Do::Press,
            (Way::Parts, Touched(Touch::On(_))) if self.held => self.onward(true),
            (Way::Parts, Touched(Touch::On(_)) | Said(Word::Wait)) => { self.held = true; Do::Hold }
            (Way::Parts, Told) if !self.held => self.onward(true),
            (Way::Best, Told) => Do::End,
            _ => Do::Nothing,
        }
    }
}

/// How long a part stays before the next one, without a voice.
fn pace(words: usize) -> Duration {
    Duration::from_millis(1300 + 340 * words as u64)
}

/// One thing to mark.
#[derive(Debug, Clone, PartialEq)]
struct Stop {
    /// How it is found again. Empty for a place in a picture.
    name: String,
    say: String,
    /// What the step is good for. It is spoken after the mark is there, or written if there is no voice.
    why: String,
    /// Where it was when the plan was made.
    place: Option<Edges>,
    /// Typing is part of this step.
    writes: bool,
    /// How many keys or buttons this one step takes, such as 2 for "80" in a calculator. 0 for a click.
    enters: usize,
}

fn edges(r: &Rect) -> Edges {
    (r.left, r.top, r.right, r.bottom)
}

fn is_id(at: &str) -> bool {
    at.strip_prefix('e').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// How much one step wants entered with buttons or keys. The AI says so with "type". If it forgot, a longer
/// number in its words tells, unless that is only the name of the thing.
fn keys_to_enter(item: &Value, say: &str, name: &str) -> usize {
    if let Some(text) = first_text(item, &["type"]) { return text.chars().filter(|c| !c.is_whitespace()).count(); }
    if let Some(number) = item.get("type").filter(|v| v.is_number()) { return number.to_string().len(); }
    let digits = |text: &str| text.split(|c: char| !c.is_alphanumeric() && c != '.')
        .map(|w| w.trim_matches('.')).filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .map(str::len).sum::<usize>();
    let count = digits(say);
    if count > 1 && digits(name) != count { count } else { 0 }
}

/// Reads what the AI sent. `on_screen` turns a box in the last picture into one on the screen.
fn stops(args: &Value, way: Way, snap: Option<&UiSnapshot>, on_screen: impl Fn(&Value) -> Result<Edges>) -> Result<Vec<Stop>> {
    let mut items = note_items(args);
    items.truncate(match way { Way::Choose => MOST_MARKS, Way::Best => 2, _ => MOST_STEPS });
    let mut out = Vec::new();
    for item in items {
        let say = first_text(item, &["say", "label", "text"]).unwrap_or_default();
        let shorten = |text: &str| {
            let mut short: Vec<&str> = text.split_whitespace().take(MOST_WORDS).collect();
            if text.split_whitespace().count() > MOST_WORDS { short.push("…"); }
            short.join(" ")
        };
        let say = shorten(say);
        let why = if way == Way::Lesson { shorten(first_text(item, &["why"]).unwrap_or_default()) } else { String::new() };
        let at = first_text(item, &["at", "id", "name"]).unwrap_or_default();
        let node = note_target(item, snap);
        let px = item.get("px").filter(|v| v.is_array());
        let enters = if way == Way::Lesson { keys_to_enter(item, &say, node.map_or(at, |n| n.name.as_str())) } else { 0 };
        let stop = match (node, px) {
            (Some(node), _) => Stop { name: node.name.trim().into(), say, why, place: Some(edges(&node.rect)), writes: node.role == "edit", enters },
            (None, Some(px)) => Stop { name: String::new(), say, why, place: Some(on_screen(px)?), writes: false, enters },
            // Only a lesson leads to things that are not there yet.
            (None, None) if way == Way::Lesson && !at.is_empty() && !is_id(at) =>
                Stop { name: at.into(), say, why, place: None, writes: false, enters },
            (None, None) if way == Way::Choose || way == Way::Best && !out.is_empty() => continue,
            _ => return Err(anyhow!("'{at}' is not on the screen. Use an id from the current list, an exact name, or px.")),
        };
        out.push(stop);
    }
    ensure!(!out.is_empty(), "Nothing to mark: use ids from the current list, or px.");
    Ok(out)
}

/// Everything a lesson has on the screen. It goes with the lesson, however that ends.
#[derive(Default)]
struct Stage {
    bubble: Option<u64>,
    spoke: bool,
}

impl Stage {
    fn say(&mut self, text: &str, near: Near, buttons: &[&str], stay: Option<Duration>) {
        self.quiet();
        let buttons = buttons.iter().map(|b| b.to_string()).collect();
        self.bubble = Some(show_bubble(Bubble { text: text.into(), near, buttons, stay }));
    }

    fn quiet(&mut self) {
        if let Some(id) = self.bubble.take() { hide_bubble(id); }
    }

    /// A button in the bubble was pressed.
    async fn pressed(&self) -> String {
        let Some(id) = self.bubble else { return std::future::pending().await };
        loop {
            if let Some(label) = bubble_answer(id) { return label; }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.quiet();
        clear_notes();
        if self.spoke { spoken::stop(); }
        *LISTENER.lock() = None;
    }
}

/// The parts that are spoken or wait for it: the step and its number for the voice.
#[derive(Default)]
struct Voice {
    parts: Vec<(usize, u64)>,
}

impl Voice {
    fn part(&self, step: usize) -> Option<u64> {
        self.parts.iter().find(|p| p.0 == step).map(|p| p.1)
    }

    fn add(&mut self, step: usize, text: &str) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        say_part(id, text);
        self.parts.push((step, id));
        id
    }

    fn hush(&mut self) {
        self.parts.clear();
        spoken::stop();
    }

    /// Says this step now. If the voice has come here by itself, it simply goes on. `again` is for a mark
    /// that only moved, so what was said is not repeated.
    fn say(&mut self, step: usize, text: &str, again: bool) -> u64 {
        if let Some(id) = self.part(step) && (spoken_part() == Some(id) || again && part_ended(id)) {
            return id;
        }
        self.hush();
        self.add(step, text)
    }
}

/// Ends once the words had their time, or the voice has gone on to the `next` part.
async fn told(words: usize, voice: Option<u64>, next: Option<u64>) {
    let since = Instant::now();
    let Some(id) = voice else { return tokio::time::sleep(pace(words)).await };
    while since.elapsed() < VOICE_ENDS && !goes_on(spoken_part(), next, part_ended, id) {
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    // The user spoke, which silences the voice. What they say comes before the next part.
    if next.is_some_and(|n| spoken_part() != Some(n)) || since.elapsed() < Duration::from_millis(100) * words as u32 {
        tokio::time::sleep(Duration::from_millis(2500)).await;
    }
}

/// The voice is at the next part. The last part is over when it was said.
fn goes_on(spoken: Option<u64>, next: Option<u64>, ended: impl Fn(u64) -> bool, id: u64) -> bool {
    match next {
        Some(next) => spoken == Some(next) || ended(next),
        None => ended(id),
    }
}

/// Waits until the voice says this part, so that its mark comes with the words.
async fn begins(id: u64) {
    let since = Instant::now();
    while since.elapsed() < VOICE_BEGINS && spoken_part() != Some(id) && !part_ended(id) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Which way to scroll to a thing of this window that cannot be seen.
fn out_of_sight(place: Edges, window: &Rect) -> Option<&'static str> {
    let y = (place.1 + place.3) / 2;
    if window.is_empty() { None } else if y > window.bottom { Some("down") } else if y < window.top { Some("up") } else { None }
}

impl Stop {
    fn aloud(&self) -> String {
        together(&self.say, &self.why)
    }

    /// What stands beside the mark. With a voice only what to do, so that little is covered.
    fn written(&self, aloud: bool) -> String {
        let both = together(&self.say, &self.why);
        let fits = both.split_whitespace().count() <= buadive_cursor::MAX_NOTE_WORDS;
        if aloud || !fits { self.say.clone() } else { both }
    }
}

fn together(say: &str, why: &str) -> String {
    if why.is_empty() { return say.into() }
    let end = if say.is_empty() || say.ends_with(['.', '!', '?', '…']) { "" } else { "." };
    format!("{say}{end} {why}").trim().into()
}

impl ToolExecutor {
    /// Runs a whole lesson, or the choice, story or winner. Dropping this future takes everything away.
    pub(crate) async fn teach(
        &self, args: &Value, snap: Option<&UiSnapshot>, cfg: &AppConfig, hub: SteeringHub, live: &RwLock<LiveStatus>,
    ) -> Result<ExecutedAction> {
        let started = Instant::now();
        let way = way("note", args).unwrap_or(Way::Lesson);
        if snap.is_some_and(|s| cfg.is_app_excluded(&s.window.process_name, &s.window.title)) {
            return Err(anyhow!("Blocked: this app is in privacy excluded_apps"));
        }
        let stops = stops(args, way, snap, |px| self.numbers.box_on_screen(px))?;
        let mut stage = Stage::default();
        let mut words = {
            let (tx, rx) = unbounded_channel();
            *LISTENER.lock() = Some(tx);
            rx
        };
        let result = match way {
            Way::Choose => self.offer_choice(args, &stops, &mut stage, &mut words, cfg, &hub, live).await,
            _ => self.walk(way, &stops, snap, &mut stage, &mut words, cfg, &hub, live).await,
        }?;
        Ok(ExecutedAction {
            // Not proven means that the lesson is not over, and the AI sends the steps that are left.
            proven: result.0 != MORE,
            ..ExecutedAction::plain("note", result.0, result.1, started.elapsed().as_millis() as u64)
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn offer_choice(
        &self, args: &Value, stops: &[Stop], stage: &mut Stage, words: &mut UnboundedReceiver<Word>,
        cfg: &AppConfig, hub: &SteeringHub, live: &RwLock<LiveStatus>,
    ) -> Result<(&'static str, String)> {
        let places: Vec<Edges> = stops.iter().filter_map(|s| s.place).collect();
        let marks = || places.iter().map(|target| Note { target: *target, text: String::new(), over: false }).collect();
        let look = Guiding { numbers: true, ..Guiding::default() };
        let mut touches = show_guide(marks(), look)?;
        let around = places.iter().copied().reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        let sentence = args.get("items").and_then(|_| first_text(args, &["say", "text"])).unwrap_or("Which one do you want to learn?");
        if let Some((l, t, r, b)) = around {
            stage.say(sentence, Near::Thing(l, t, r, b), &[], None);
        }
        notch_line(live, "Click a number, or say it");
        let mut voice = Voice::default();
        if cfg.voice.speak_answers { stage.spoke = true; voice.say(0, sentence, false); }
        let mut course = Course::new(Way::Choose, stops.len());
        let end = tokio::time::Instant::now() + CHOOSING;
        loop {
            let event = tokio::select! {
                Some(word) = words.recv() => Event::Said(word),
                Some(touch) = touches.recv() => Event::Touched(touch),
                _ = tokio::time::sleep_until(end) => Event::Said(Word::Stop),
            };
            match course.on(event) {
                Do::Chosen(i) if i < stops.len() => {
                    let pressed = matches!(event, Event::Touched(_));
                    let name = if stops[i].name.is_empty() { &stops[i].say } else { &stops[i].name };
                    return Ok(("The user chose one", format!(
                        "The user chose \"{name}\" and wants to learn it.{} Send that lesson now, with \"mode\":\"lesson\", from the current screen.",
                        if pressed { " They have clicked it already, so begin with what comes after it." } else { "" })));
                }
                Do::Repeat => {
                    touches = show_guide(marks(), look)?;
                    if cfg.voice.speak_answers { voice.hush(); voice.say(0, sentence, false); }
                }
                Do::Stop => return give_up(hub).await,
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn walk(
        &self, way: Way, stops: &[Stop], snap: Option<&UiSnapshot>, stage: &mut Stage, words: &mut UnboundedReceiver<Word>,
        cfg: &AppConfig, hub: &SteeringHub, live: &RwLock<LiveStatus>,
    ) -> Result<(&'static str, String)> {
        let aloud = cfg.voice.speak_answers;
        let mut course = Course::new(way, stops.len());
        let mut shown = snap.cloned();
        // Where the things of this screen are. It is read again after every click.
        let mut place = stops[0].place;
        // Do not read the words aloud a second time.
        let mut hush = false;
        // How often a thing was gone, and whether it only looks different now and then, like a video.
        let (mut lost, mut lively) = (0, false);
        let mut voice = Voice::default();
        // Dropped only when the next marks are there, so that nothing flickers.
        let mut touches;
        loop {
            let (i, stop) = (course.at, &stops[course.at]);
            let app = |s: &Option<UiSnapshot>| s.as_ref().map_or(String::new(), |s| s.window.process_name.clone());
            // A place in a picture stays right for as long as the same window is there.
            let spot = match (place.take(), stop.place) {
                (Some(target), _) => Some(target),
                (None, Some(target)) if way == Way::Lesson && stop.name.is_empty() => {
                    self.settle_page(&mut shown).await;
                    let same = |now: &UiSnapshot, then: &UiSnapshot| now.window.hwnd == then.window.hwnd && now.window.rect == then.window.rect;
                    shown.as_ref().zip(snap).is_none_or(|(now, then)| same(now, then)).then_some(target)
                }
                _ => None,
            };
            let target = match spot {
                Some(target) => target,
                None => tokio::select! {
                    found = self.look_for(stop, &mut shown) => match found {
                        Ok(target) => target,
                        // Only a guess was wrong. The user did everything right, and is told so.
                        Err(_) if i > 0 => {
                            notch_line(live, "Good. Getting the next step");
                            return Ok((MORE, format!(
                                "The user did {i} of {} steps, all right. The next one, \"{}\", is not on this screen under that name. Send what is left of the lesson now, only with things from the current list or px.",
                                stops.len(), stop.say)));
                        }
                        Err(e) => return Err(anyhow!("{e:#}. Nothing was marked yet. Send the lesson again, only with things from the current list or px.")),
                    },
                    Some(Word::Stop) = words.recv() => return give_up(hub).await,
                },
            };
            // The same place twice: it was clicked in the step before, and now something is typed there.
            let types = stop.enters == 0 && way == Way::Lesson && i > 0 && stop.name.is_empty() && stops[i - 1].place == stop.place;
            if way == Way::Lesson {
                *DOING.lock() = format!("Teaching step by step in {}. The user is at step {} of {}: {}", app(&shown), i + 1, stops.len(), stop.say);
                let left = stops[i..].iter().map(|s| (s.name.clone(), s.say.clone())).collect();
                crate::about::shown(left, Some(i + 1), shown.as_ref());
            }
            let text = if way == Way::Best { String::new() } else { stop.written(aloud) };
            // An explained part comes with its words, and the next one waits right behind it.
            let mut spoken = None;
            if way != Way::Lesson && aloud && !stop.say.is_empty() {
                stage.spoke = true;
                let id = voice.say(i, &stop.say, std::mem::take(&mut hush));
                begins(id).await;
                let next = stops.get(i + 1).filter(|n| way == Way::Parts && !n.say.is_empty())
                    .map(|n| voice.part(i + 1).unwrap_or_else(|| voice.add(i + 1, &n.say)));
                spoken = Some((id, next));
            }
            stage.quiet();
            let writes = stop.writes || shown.as_ref().and_then(|s| named(s, &stop.name)).is_some_and(|n| n.role == "edit");
            let look = Guiding { dim: way != Way::Lesson, numbers: false, lively, loose: stop.name.is_empty(), stays: stop.enters > 0 };
            touches = show_guide(vec![Note { target, text, over: false }], look)?;
            let count = stop.say.split_whitespace().count();
            match way {
                Way::Lesson => notch_line(live, turn_line(i, stops)),
                Way::Parts if stops.len() > 1 => notch_line(live, format!("Part {} of {}", i + 1, stops.len())),
                _ => notch_line(live, "Here it is"),
            }
            if way == Way::Best {
                let more: &[&str] = if i + 1 < stops.len() { &["Second best"] } else { &[] };
                let (l, t, r, b) = target;
                stage.say(&stop.say, Near::Thing(l, t, r, b), more, None);
            }
            if way == Way::Lesson && aloud && !std::mem::take(&mut hush) {
                voice.hush();
                if !stop.say.is_empty() {
                    stage.spoke = true;
                    spoken = Some((voice.add(i, &stop.aloud()), None));
                }
            }
            let extra = if way == Way::Best { 8 } else { 0 };
            let telling = async {
                told(count + extra, spoken.map(|s| s.0), spoken.and_then(|s| s.1)).await;
                // Time to ask for the second best.
                if way == Way::Best && aloud { tokio::time::sleep(Duration::from_secs(3)).await; }
            };
            tokio::pin!(telling);
            // A lesson only points at what sends, pays or deletes. Nobody has to click that to go on.
            let only_seen = way == Way::Lesson && !stop.name.is_empty() && is_theirs(&stop.name, cfg);
            let mut has_told = way == Way::Lesson && !only_seen;
            let end = tokio::time::Instant::now() + LEFT_ALONE;
            // Listening is not being stuck, and neither is typing.
            let help = tokio::time::Instant::now() + STUCK + pace(if aloud { stop.aloud().split_whitespace().count() } else { 0 });
            let mut may_be_stuck = way == Way::Lesson && !only_seen && !writes && !types && stop.enters == 0;
            // Clicks beside the mark, and what was entered so far.
            let (mut beside, mut entered) = (0, 0);
            if stop.enters > 0 { buadive_cursor::typed_keys(); }
            let typing = typed_and_rested(LEFT_ALONE);
            tokio::pin!(typing);
            // This step until something leads away from it.
            loop {
                let event = tokio::select! {
                    Some(word) = words.recv() => Event::Said(word),
                    touch = touches.recv() => touch.map_or(Event::Said(Word::Stop), Event::Touched),
                    label = stage.pressed() => { stage.quiet(); if label == "No" { continue; } Event::Said(if way == Way::Best { Word::Next } else { Word::Yes }) }
                    _ = &mut telling, if !has_told => {
                        has_told = true;
                        if only_seen { Event::Said(Word::Next) } else { Event::Told }
                    }
                    _ = tokio::time::sleep(Duration::from_millis(150)), if stop.enters > 0 => {
                        entered += buadive_cursor::typed_keys();
                        if !all_entered(entered, stop.enters, buadive_cursor::untouched_for()) { continue; }
                        Event::Touched(Touch::On(0))
                    }
                    _ = &mut typing, if types => Event::Touched(Touch::On(0)),
                    _ = tokio::time::sleep_until(help), if may_be_stuck => { may_be_stuck = false; Event::Stuck }
                    _ = tokio::time::sleep_until(end) => Event::Said(Word::Stop),
                };
                if let (true, Event::Touched(Touch::On(_) | Touch::Off)) = (stop.enters > 0 && !all_entered(entered, stop.enters, Duration::MAX), event) {
                    // One button of several. The rest of them is on its way.
                    entered += 1;
                    continue;
                }
                let mut act = course.on(event);
                if way == Way::Lesson && event == Event::Touched(Touch::Off) {
                    beside += 1;
                    // A place in a picture is only about right, and a line may be drawn from anywhere.
                    if stop.name.is_empty() { act = Do::Nothing; }
                    // They go another way. Only a fresh look can tell where they are now.
                    if beside >= 4 {
                        notch_line(live, "Let me see where you are");
                        return Ok((MORE, format!(
                            "The user is at step {} of {}, \"{}\", but clicked other things {beside} times. Look at the screen: they may have done it another way, or be lost. Send the lesson from where they are now, easier, only with things from the current list or px.",
                            i + 1, stops.len(), stop.say)));
                    }
                }
                // Something was done there: drawn, filled or moved. That is the step, however it was done.
                if act == Do::Find && way == Way::Lesson && stop.name.is_empty() && (beside > 0 || buadive_cursor::button_down())
                    && self.same_window(shown.as_ref()).await
                {
                    act = course.on(Event::Touched(Touch::On(0)));
                }
                // A line is drawn until the button is let go.
                if way == Way::Lesson && matches!(event, Event::Touched(_)) { hand_is_off().await; }
                if event == Event::Touched(Touch::On(0)) && way == Way::Lesson {
                    // Nobody knows what was clicked in a picture. If they type there, that is part of it.
                    if stop.name.is_empty() && !types && stops.get(i + 1).is_none_or(|n| n.place != stop.place) {
                        tokio::select! {
                            _ = typed_and_rested(Duration::from_millis(900)) => {}
                            Some(word) = words.recv() => if word == Word::Stop { act = Do::Stop; }
                        }
                    }
                    // Writing something is part of the step.
                    if writes && act != Do::End {
                        stage.quiet();
                        if self.until_written(words).await { act = Do::Stop; }
                    }
                }
                if act == Do::Press {
                    stage.quiet();
                    act = match self.press_for_them(stop, target, shown.as_ref(), cfg, hub).await {
                        Ok(()) => course.on(Event::Touched(Touch::On(0))),
                        Err(why) => { stage.say(why, Near::Mouse, &[], Some(Duration::from_secs(4))); Do::Nothing }
                    };
                    // Our own click is no click by the user.
                    if act != Do::Nothing { while touches.try_recv().is_ok() {} }
                }
                match act {
                    Do::Nothing | Do::Press => {}
                    Do::Hint => stage.say("Not that one. It is the marked one.", Near::Mouse, &[], Some(Duration::from_millis(1800))),
                    Do::Offer => stage.say("Want me to click it?", Near::Bar, &["Yes", "No"], Some(Duration::from_secs(12))),
                    Do::Hold => {
                        voice.hush();
                        notch_line(live, "Holding. Click it to go on");
                    }
                    Do::Repeat => { voice.hush(); lively = false; course.arrive(i); place = Some(target); break; }
                    Do::Show(to) => {
                        course.arrive(to);
                        lively = false;
                        // A click may open a page, and everything has a new place then.
                        if way == Way::Lesson { shown = None; } else { place = stops[to].place; }
                        break;
                    }
                    Do::Try(to) => match self.seen_now(&stops[to], &mut shown).await {
                        Some(found) => { course.arrive(to); lively = false; place = Some(found); break; }
                        None => stage.say(if to > i { "That comes after this one." } else { "That was on the page before." },
                            Near::Mouse, &[], Some(Duration::from_secs(3))),
                    },
                    Do::Find => {
                        if stop.name.is_empty() {
                            // It only looks different now, like a picture that moves.
                            if lost < 8 && self.same_window(shown.as_ref()).await {
                                lost += 1;
                                (lively, place, hush) = (true, Some(target), true);
                                break;
                            }
                            return Err(anyhow!("The picture changed or moved away. Look at the screen again and go on with part {} of {}.", i + 1, stops.len()));
                        }
                        match self.find_again(stop, stops.get(i + 1), stage, words, &mut shown, live).await? {
                            Again::Here(found) => {
                                lost += 1;
                                ensure!(lost < 30, "\"{}\" cannot be marked here. Tell the user where it is instead.", stop.name);
                                lively |= found == target;
                                (place, hush) = (Some(found), true);
                            }
                            // The user did this step some other way, such as with a key.
                            Again::Past(found) => { course.arrive(i + 1); lively = false; place = Some(found); }
                            Again::Stop => return give_up(hub).await,
                        }
                        break;
                    }
                    Do::End if way == Way::Lesson => {
                        if !only_seen {
                            crate::about::forget_shown();
                            // What the last click opened. Without it the AI would have to look first.
                            shown = None;
                            self.settle_page(&mut shown).await;
                        }
                        return Ok(("The lesson is finished", format!("The user has done all {} steps. What is on the screen now has finished opening.", stops.len())));
                    }
                    Do::End => return Ok(match way {
                        Way::Parts => ("Explained it", format!("All {} parts were shown and explained.", stops.len())),
                        _ => ("Showed the best one", "The user saw it with your reason. Do not say it again.".into()),
                    }),
                    Do::Stop | Do::Chosen(_) => return give_up(hub).await,
                }
            }
        }
    }

    /// Waits for a thing on a page that may be opening.
    async fn look_for(&self, stop: &Stop, shown: &mut Option<UiSnapshot>) -> Result<Edges> {
        ensure!(!stop.name.is_empty(), "it has no name to look for.");
        self.wait_for_control(&stop.name, shown, None).await?;
        shown.as_ref().and_then(|s| s.find_node(None, Some(&stop.name))).filter(|n| !n.rect.is_empty())
            .map(|n| edges(&n.rect)).ok_or_else(|| anyhow!("\"{}\" has no place on the screen.", stop.name))
    }

    /// Where a thing is on the screen as it is now, without waiting for it.
    async fn seen_now(&self, stop: &Stop, shown: &mut Option<UiSnapshot>) -> Option<Edges> {
        if stop.name.is_empty() {
            return stop.place;
        }
        *shown = self.uia.snapshot_foreground(crate::executor::VIEW_NODES).await.ok();
        let snap = shown.as_ref()?;
        let found = edges(&named(snap, &stop.name)?.rect);
        out_of_sight(found, &snap.window.rect).is_none().then_some(found)
    }

    /// The window of this step is still in front, where it was.
    async fn same_window(&self, then: Option<&UiSnapshot>) -> bool {
        let Ok(now) = self.uia.snapshot_foreground(20).await else { return false };
        then.is_none_or(|then| now.window.hwnd == then.window.hwnd && now.window.rect == then.window.rect)
    }

    /// The marked thing went away: scrolled, covered, moved, or its page is gone.
    async fn find_again(
        &self, stop: &Stop, next: Option<&Stop>, stage: &mut Stage, words: &mut UnboundedReceiver<Word>, shown: &mut Option<UiSnapshot>,
        live: &RwLock<LiveStatus>,
    ) -> Result<Again> {
        let started = Instant::now();
        let (mut told, mut away) = (false, false);
        let mut missing: Option<Instant> = None;
        loop {
            tokio::select! {
                Some(Word::Stop) = words.recv() => return Ok(Again::Stop),
                _ = tokio::time::sleep(Duration::from_millis(if told { 700 } else { 250 })) => {}
            }
            if started.elapsed() > LEFT_ALONE { return Ok(Again::Stop); }
            let Ok(now) = self.uia.snapshot_foreground(crate::executor::VIEW_NODES).await else { continue };
            // The user is somewhere else for a moment, or talks to us.
            if buadive_uia::is_self_window(&now.window) || shown.as_ref().is_some_and(|s| s.window.process_name != now.window.process_name) {
                // Without a word it would look as if nothing goes on.
                if let Some(s) = shown.as_ref().filter(|_| !away) {
                    away = true;
                    let title = s.window.title.rsplit(" - ").next().unwrap_or_default().trim();
                    notch_line(live, if title.is_empty() { "Go back to the app to go on".to_string() } else { format!("Go back to {title} to go on") });
                }
                continue;
            }
            let here = named(&now, &stop.name).map(|n| edges(&n.rect));
            let after = next.and_then(|n| named(&now, &n.name)).map(|n| edges(&n.rect));
            let window = now.window.rect;
            *shown = Some(now);
            match (here, after) {
                (Some(place), _) => match out_of_sight(place, &window) {
                    None => return Ok(Again::Here(place)),
                    Some(way) if !told => {
                        told = true;
                        stage.say(&format!("Scroll {way} a little to see it."), Near::Mouse, &[], Some(Duration::from_secs(4)));
                    }
                    _ => {}
                },
                (None, Some(place)) if out_of_sight(place, &window).is_none() => return Ok(Again::Past(place)),
                _ => {
                    let since = *missing.get_or_insert_with(Instant::now);
                    ensure!(since.elapsed() < Duration::from_secs(5),
                        "\"{}\" went away before the user clicked it. If the lesson is not finished, send the rest of it for the current screen.", stop.name);
                }
            }
        }
    }

    /// Waits until the user has typed something and rests, or goes on by voice. True if they said stop.
    async fn until_written(&self, words: &mut UnboundedReceiver<Word>) -> bool {
        let (mut last, mut same, mut elsewhere) = (String::new(), 0, 0);
        let end = tokio::time::Instant::now() + LEFT_ALONE;
        loop {
            tokio::select! {
                Some(word) = words.recv() => match word {
                    Word::Stop => return true,
                    Word::Next => return false,
                    _ => continue,
                },
                _ = tokio::time::sleep_until(end) => return true,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            let Ok(focused) = self.uia.query_focused().await else { continue };
            let Some(field) = focused.filter(|n| n.role == "edit") else {
                elsewhere += 1;
                if elsewhere >= 2 { return false; }
                continue;
            };
            elsewhere = 0;
            // What is typed in a secret field is not looked at. The user says "next", or goes elsewhere.
            if field.is_protected { continue; }
            let text = field.value.unwrap_or_default();
            same = if !text.trim().is_empty() && text == last { same + 1 } else { 0 };
            last = text;
            if same >= 3 { return false; }
        }
    }

    /// Clicks the marked thing because the user asked for it. What sends, pays or deletes stays theirs.
    async fn press_for_them(
        &self, stop: &Stop, (l, t, r, b): Edges, shown: Option<&UiSnapshot>, cfg: &AppConfig, hub: &SteeringHub,
    ) -> Result<(), &'static str> {
        if is_theirs(&stop.name, cfg) {
            return Err("That one is yours to click.");
        }
        let node = shown.and_then(|s| s.nodes.iter().find(|n| edges(&n.rect) == (l, t, r, b)));
        let args = match node {
            Some(node) if is_theirs(&node.name, cfg) => return Err("That one is yours to click."),
            Some(node) => json!({"id": node.id, "name": node.name}),
            None => json!({"name": stop.name}),
        };
        self.execute_observed("click", &args, shown, cfg, true, Some(hub.clone())).await
            .map(|_| ()).map_err(|_| "I could not click it. Please click it yourself.")
    }
}

/// Whether everything of a step was entered. Who rests for long has done it in a shorter way.
fn all_entered(count: usize, wanted: usize, rests: Duration) -> bool {
    count >= wanted && rests >= Duration::from_millis(450) || count > 0 && rests >= Duration::from_secs(6) && rests != Duration::MAX
}

/// Waits until the left button is let go.
async fn hand_is_off() {
    let since = Instant::now();
    while buadive_cursor::button_down() && since.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// Ends when the user has typed something and rests, or did not begin for this long.
async fn typed_and_rested(begins: Duration) {
    let since = Instant::now();
    buadive_cursor::typed_keys();
    let mut typed = false;
    while typed || since.elapsed() < begins {
        tokio::time::sleep(Duration::from_millis(150)).await;
        typed |= buadive_cursor::typed_keys() > 0;
        if typed && buadive_cursor::untouched_for() >= Duration::from_millis(1600) { return; }
    }
}

/// Only the user clicks this: it sends, pays or deletes, needs a yes, or nobody knows what it is.
fn is_theirs(name: &str, cfg: &AppConfig) -> bool {
    let args = json!({"name": name});
    name.is_empty() || buadive_providers::needs_a_yes("click", &args, !cfg.confirm_dialog_enabled)
        || crate::harness::cannot_be_undone(&PlannedStep { tool: "click".into(), args })
}

enum Again {
    Here(Edges),
    Past(Edges),
    Stop,
}

fn named<'a>(snap: &'a UiSnapshot, name: &str) -> Option<&'a UiNode> {
    if name.is_empty() { return None; }
    snap.find_node(None, Some(name)).filter(|n| !n.rect.is_empty())
}

/// What to do now, in the notch too, so that nobody has to guess what is waited for.
fn turn_line(i: usize, stops: &[Stop]) -> String {
    let say = &stops[i].say;
    match (say.is_empty(), stops.len()) {
        (true, 1) => "Your turn".into(),
        (true, all) => format!("Your turn, {} of {all}", i + 1),
        (_, 1) => say.clone(),
        (_, all) => format!("{} of {all}: {say}", i + 1),
    }
}

fn notch_line(live: &RwLock<LiveStatus>, line: impl Into<String>) {
    let mut live = live.write();
    live.activity = Activity::Watching;
    live.thinking_text = line.into();
}

/// The user stops the lesson, as with the word "stop" at any other time.
async fn give_up<T>(hub: &SteeringHub) -> T {
    hub.request_cancel();
    std::future::pending().await
}

/// Takes the places a summary comes from off the ends of its lines: `- Tickets cost the same [e12]` or
/// `["exact words"]`. Returns the text and one entry for each item of its list.
pub(crate) fn split_sources(text: &str) -> (String, Vec<Option<String>>) {
    let (mut lines, mut sources) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let (words, source) = source_of(line);
        let start = words.trim_start();
        // The same signs as on the answer card.
        let after = start.trim_start_matches(|c: char| c.is_ascii_digit());
        let listed = ["- ", "* ", "• ", "– "].iter().any(|sign| start.starts_with(sign))
            || (1..=2).contains(&(start.len() - after.len())) && (after.starts_with(". ") || after.starts_with(") "));
        if listed { sources.push(source.map(Into::into)); }
        lines.push(words);
    }
    if sources.iter().all(Option::is_none) { sources.clear(); }
    (lines.join("\n"), sources)
}

fn source_of(line: &str) -> (&str, Option<&str>) {
    let end = line.trim_end().trim_end_matches('.');
    let Some(open) = end.rfind('[').filter(|_| end.ends_with(']')) else { return (line, None) };
    let inner = &end[open + 1..end.len() - 1];
    let quoted = inner.strip_prefix('"').and_then(|s| s.strip_suffix('"')).filter(|s| !s.trim().is_empty());
    match quoted.or_else(|| is_id(inner).then_some(inner)) {
        Some(source) => (line[..open].trim_end(), Some(source)),
        None => (line, None),
    }
}

/// An answer that is still arriving, without the start of a source at its end.
pub(crate) fn draft(text: &str) -> String {
    let (whole, _) = split_sources(&buadive_core::answer::arriving(text));
    match whole.rfind('[') {
        Some(open) if !whole[open..].contains(']') && whole[open + 1..].chars().next().is_none_or(|c| c == 'e' || c == '"') =>
            whole[..open].trim_end().to_owned(),
        _ => whole,
    }
}

/// Where each source is on the screen, for those that can be seen.
pub(crate) fn source_places(sources: &[Option<String>], snap: Option<&UiSnapshot>) -> Vec<Option<Edges>> {
    sources.iter().map(|source| {
        let (source, snap) = (source.as_deref()?, snap?);
        let words = source.trim().to_lowercase();
        let by_words = || snap.nodes.iter().filter(|n| n.name.to_lowercase().contains(&words)).min_by_key(|n| n.rect.area());
        let node = snap.find_node(is_id(source).then_some(source), None).or_else(by_words)?;
        let (x, y) = node.rect.center();
        (!node.rect.is_empty() && !node.is_protected && snap.window.rect.contains_point(x, y)).then(|| edges(&node.rect))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, args: Value) -> PlannedStep {
        PlannedStep { tool: tool.into(), args }
    }

    const ON: Event = Event::Touched(Touch::On(0));
    const OFF: Event = Event::Touched(Touch::Off);

    #[test]
    fn a_lesson_goes_on_with_each_right_click() {
        let mut lesson = Course::new(Way::Lesson, 3);
        assert_eq!(lesson.on(ON), Do::Show(1));
        lesson.arrive(1);
        assert_eq!(lesson.on(OFF), Do::Hint);
        assert_eq!(lesson.on(Event::Said(Word::Yes)), Do::Nothing, "nothing was offered yet");
        assert_eq!(lesson.on(OFF), Do::Offer);
        assert_eq!(lesson.on(OFF), Do::Nothing, "it does not nag");
        assert_eq!(lesson.on(Event::Said(Word::Yes)), Do::Press);
        assert_eq!(lesson.on(Event::Told), Do::Nothing, "time alone never moves a lesson");
        assert_eq!(lesson.on(ON), Do::Show(2));
        lesson.arrive(2);
        assert_eq!(lesson.on(OFF), Do::Hint, "a new step starts afresh");
        assert_eq!(lesson.on(ON), Do::End);
    }

    #[test]
    fn who_is_stuck_is_offered_help_once() {
        let mut lesson = Course::new(Way::Lesson, 2);
        assert_eq!(lesson.on(Event::Stuck), Do::Offer);
        assert_eq!(lesson.on(Event::Stuck), Do::Nothing);
        assert_eq!(lesson.on(Event::Said(Word::Yes)), Do::Press);
        assert_eq!(Course::new(Way::Parts, 2).on(Event::Stuck), Do::Nothing);
        let items = json!({"items": [{"at": "Insert", "say": "Click Insert", "why": "Charts and pictures live here."}]});
        let step = stops(&items, Way::Lesson, None, |_| Err(anyhow!("no"))).unwrap().remove(0);
        assert_eq!(step.aloud(), "Click Insert. Charts and pictures live here.");
        assert_eq!((step.written(true).as_str(), step.written(false)), ("Click Insert", step.aloud()));
    }

    #[test]
    fn a_lesson_follows_the_voice() {
        let mut lesson = Course::new(Way::Lesson, 3);
        assert_eq!(lesson.on(Event::Said(Word::Back)), Do::Repeat);
        assert_eq!(lesson.on(Event::Said(Word::Next)), Do::Try(1));
        lesson.arrive(1);
        assert_eq!(lesson.on(Event::Said(Word::Back)), Do::Try(0));
        assert_eq!(lesson.on(Event::Said(Word::Again)), Do::Repeat);
        assert_eq!(lesson.on(Event::Said(Word::ClickIt)), Do::Press);
        assert_eq!(lesson.on(Event::Touched(Touch::Gone(0))), Do::Find);
        assert_eq!(lesson.on(Event::Said(Word::Stop)), Do::Stop);
    }

    #[test]
    fn a_story_goes_on_by_itself_until_it_is_held() {
        let mut story = Course::new(Way::Parts, 3);
        assert_eq!(story.on(Event::Told), Do::Show(1));
        story.arrive(1);
        assert_eq!(story.on(OFF), Do::Nothing, "the user may work meanwhile");
        assert_eq!(story.on(ON), Do::Hold);
        assert_eq!(story.on(Event::Told), Do::Nothing);
        assert_eq!(story.on(ON), Do::Show(2));
        story.arrive(2);
        assert_eq!(story.on(Event::Said(Word::Wait)), Do::Hold);
        assert_eq!(story.on(Event::Said(Word::Back)), Do::Show(1));
        assert_eq!(story.on(Event::Said(Word::Next)), Do::End);
    }

    #[test]
    fn a_number_is_clicked_or_said() {
        let mut choice = Course::new(Way::Choose, 3);
        assert_eq!(choice.on(OFF), Do::Nothing);
        assert_eq!(choice.on(Event::Said(Word::Number(4))), Do::Nothing);
        assert_eq!(choice.on(Event::Said(Word::Number(3))), Do::Chosen(2));
        assert_eq!(choice.on(Event::Touched(Touch::On(1))), Do::Chosen(1));
        let mut best = Course::new(Way::Best, 2);
        assert_eq!(best.on(Event::Said(Word::Next)), Do::Show(1));
        assert_eq!(best.on(Event::Told), Do::End);
    }

    #[test]
    fn words_for_a_lesson_are_known_in_three_languages() {
        for (said, means) in [
            ("Next.", Word::Next), ("Okay, next please", Word::Next), ("Endelea", Word::Next), ("Lanjut dong", Word::Next),
            ("Go back", Word::Back), ("Rudi nyuma", Word::Back), ("Kembali", Word::Back),
            ("Again!", Word::Again), ("Tena tafadhali", Word::Again), ("Sekali lagi", Word::Again),
            ("Click it for me", Word::ClickIt), ("Nibonyezee", Word::ClickIt), ("Tolong klikkan", Word::ClickIt),
            ("Wait", Word::Wait), ("Subiri", Word::Wait), ("Tunggu sebentar", Word::Wait),
            ("Stop, stop", Word::Stop), ("Acha", Word::Stop), ("Berhenti dulu ya", Word::Stop), ("Yes, click it", Word::Yes),
            ("Number two", Word::Number(2)), ("The first one", Word::Number(1)), ("3", Word::Number(3)), ("Click number one", Word::Number(1)), ("Nambari ya tatu", Word::Number(3)),
            ("One", Word::Number(1)), ("Click number five", Word::Number(5)), ("Nomor empat", Word::Number(4)),
        ] {
            assert_eq!(word(said), Some(means), "{said}");
        }
        for other in ["Next to it is a box, what is that?", "What does this do?", "Go back to YouTube", "Click the blue one", "Two photos please send", ""] {
            assert_eq!(word(other), None, "{other}");
        }
    }

    #[test]
    fn a_lesson_in_pieces_becomes_one() {
        let piece = |at: &str| step("note", json!({"at": at, "say": "Click", "wait_click": true}));
        let done = step("done", json!({"summary": "You did it."}));
        let plan = tidy(vec![piece("Pictures"), piece("Describe"), piece("Create"), done.clone()]);
        assert_eq!(plan.len(), 2);
        assert_eq!(way("note", &plan[0].args), Some(Way::Lesson));
        assert_eq!(plan[0].args["items"].as_array().unwrap().len(), 3);
        let whole = step("note", json!({"mode": "choose", "items": [{"at": "e1"}, {"at": "e2"}]}));
        assert_eq!(tidy(vec![whole.clone(), done]).first().unwrap().args, whole.args);
    }

    #[test]
    fn a_plan_that_does_things_marks_one_thing_at_most() {
        let note = |n: usize| step("note", json!({"items": vec![json!({"at": "e1", "say": "x"}); n]}));
        let click = step("click", json!({"name": "Open"}));
        let plan = tidy(vec![note(3), click.clone(), note(4), click]);
        assert_eq!(plan.iter().map(|s| s.tool.as_str()).collect::<Vec<_>>(), ["click", "note", "click"]);
        assert_eq!(plan[1].args["items"].as_array().unwrap().len(), 1);
        assert_eq!(tidy(vec![note(9)])[0].args["items"].as_array().unwrap().len(), MOST_MARKS);
        let menu = step("note", json!({"over": true, "items": vec![json!({"at": "e1", "say": "x"}); 12]}));
        assert_eq!(tidy(vec![menu.clone()])[0].args, menu.args, "a translation keeps all its lines");
    }

    fn screen(names: &[(&str, &str)]) -> UiSnapshot {
        let nodes = names.iter().enumerate().map(|(i, (role, name))| UiNode {
            id: format!("e{}", i + 1), role: role.to_string(), name: name.to_string(), is_enabled: true,
            rect: Rect { left: 10, top: 100 * i as i32 + 10, right: 110, bottom: 100 * i as i32 + 40 }, ..Default::default()
        }).collect();
        let mut snap = UiSnapshot { nodes, ..Default::default() };
        snap.window.rect = Rect { left: 0, top: 0, right: 800, bottom: 300 };
        snap
    }

    #[test]
    fn later_steps_may_be_on_a_page_that_is_not_open_yet() {
        let snap = screen(&[("btn", "Pictures"), ("edit", "Search")]);
        let px = |v: &Value| if v[0] == 1 { Ok((1, 2, 3, 4)) } else { Err(anyhow!("no")) };
        let items = json!({"items": [{"at": "e1", "say": "Click this one"}, {"at": "Search", "say": "Type here"}, {"at": "Create", "say": "This makes it"}]});
        let all = stops(&items, Way::Lesson, Some(&snap), px).unwrap();
        assert_eq!((all[0].name.as_str(), all[0].place), ("Pictures", Some((10, 10, 110, 40))));
        assert!(all[1].writes && all[2].place.is_none() && all[2].name == "Create");
        assert!(stops(&items, Way::Parts, Some(&snap), px).is_err(), "a story is about what is there");
        assert_eq!(stops(&items, Way::Choose, Some(&snap), px).unwrap().len(), 2);
        assert!(stops(&json!({"at": "e99", "say": "x"}), Way::Lesson, Some(&snap), px).is_err(), "a number means nothing later");
        let part = stops(&json!({"items": [{"px": [1, 2, 3, 4], "say": "word ".repeat(40)}]}), Way::Parts, None, px).unwrap();
        assert!(part[0].place == Some((1, 2, 3, 4)) && part[0].say.ends_with('…'));
        assert_eq!(out_of_sight((0, 500, 9, 520), &snap.window.rect), Some("down"));
        assert_eq!(out_of_sight((0, 50, 9, 60), &snap.window.rect), None);
    }

    #[test]
    fn a_number_is_entered_whole_before_the_lesson_goes_on() {
        let keys = |item: Value, name: &str| keys_to_enter(&item, item["say"].as_str().unwrap(), name);
        assert_eq!(keys(json!({"say": "Enter the amount", "type": "80"}), "Eight"), 2);
        assert_eq!(keys(json!({"say": "Click 8, then 0"}), "Eight"), 2);
        assert_eq!(keys(json!({"say": "Type 25"}), "Two"), 2);
        assert_eq!(keys(json!({"say": "Bonyeza 1.5"}), "One"), 3);
        for (say, name) in [("Click 8", "Eight"), ("Click 2026", "2026"), ("Click B12", "B12"), ("Click Insert", "Insert")] {
            assert_eq!(keys(json!({"say": say}), name), 0, "{say}");
        }
        let ms = Duration::from_millis;
        assert!(!all_entered(1, 2, ms(1000)) && !all_entered(2, 2, ms(100)) && all_entered(2, 2, ms(500)));
        assert!(all_entered(1, 2, ms(6000)) && !all_entered(0, 2, ms(60_000)) && !all_entered(1, 2, Duration::MAX));
    }

    #[test]
    fn the_notch_says_what_to_do_now() {
        let snap = screen(&[("btn", "Pictures"), ("btn", "Insert")]);
        let items = json!({"items": [{"at": "e1", "say": "Click Pictures"}, {"at": "e2", "say": ""}]});
        let all = stops(&items, Way::Lesson, Some(&snap), |_| Err(anyhow!("no"))).unwrap();
        assert_eq!(turn_line(0, &all), "1 of 2: Click Pictures");
        assert_eq!(turn_line(1, &all), "Your turn, 2 of 2");
        assert_eq!(turn_line(0, &all[..1]), "Click Pictures");
    }

    #[test]
    fn sources_leave_the_words_and_point_at_the_page() {
        let answer = "**Buses work, but charging is slow.**\n- Quieter, in two cities [e1]\n- Tickets cost the same [\"fares stayed\"]\n- Only 4 places to charge";
        let (text, sources) = split_sources(answer);
        assert_eq!(text, "**Buses work, but charging is slow.**\n- Quieter, in two cities\n- Tickets cost the same\n- Only 4 places to charge");
        assert_eq!(sources, vec![Some(String::from("e1")), Some(String::from("fares stayed")), None]);
        let page = screen(&[("text", "Both added buses"), ("text", "Fares stayed the same"), ("text", "x"), ("text", "Below the edge")]);
        let places = source_places(&sources, Some(&page));
        assert_eq!(places, vec![Some((10, 10, 110, 40)), Some((10, 110, 110, 140)), None]);
        assert_eq!(source_places(&[Some("e4".into())], Some(&page)), vec![None], "it cannot be seen");
        for plain in ["The list is [1, 2]", "See (e.g.) this", "- One\n- Two", "a[0]", ""] {
            assert_eq!(split_sources(plain), (plain.to_string(), vec![]), "{plain}");
        }
        assert_eq!(draft("- Quieter, in two cities [e"), "- Quieter, in two cities");
        assert_eq!(draft("- Quieter [\"fares sta"), "- Quieter");
        assert_eq!(draft("- Quieter [e1]\n- Tick"), "- Quieter\n- Tick");
        assert_eq!(draft("a [note] b"), "a [note] b");
    }

    #[test]
    fn do_it_for_me_is_understood_in_many_ways() {
        for said in ["okay, do that for me", "Can you do this for me?", "yeah click it for me please", "could you click that for me", "click on it", "nifanyie hiyo tafadhali"] {
            assert_eq!(word(said), Some(Word::ClickIt), "{said}");
        }
        for said in ["do that for me in Excel", "can you", "my brother can do that for me", "just now"] {
            assert_ne!(word(said), Some(Word::ClickIt), "{said}");
        }
    }

    #[test]
    fn what_sends_or_deletes_is_left_to_the_user() {
        let cfg = AppConfig::default();
        for theirs in ["Send", "Delete account", "Pay now", "Tuma", ""] { assert!(is_theirs(theirs, &cfg), "{theirs}"); }
        for ours in ["Pictures", "Describe your picture", "Next"] { assert!(!is_theirs(ours, &cfg), "{ours}"); }
    }

    #[test]
    fn the_mark_goes_when_the_voice_goes_on() {
        assert!(pace(6) > Duration::from_secs(3) && pace(6) < Duration::from_secs(4));
        let nothing = |_| false;
        assert!(!goes_on(Some(1), Some(2), nothing, 1), "still at this part");
        assert!(!goes_on(None, Some(2), |id| id == 1, 1), "the mark stays in the short silence between two parts");
        assert!(goes_on(Some(2), Some(2), nothing, 1));
        assert!(goes_on(None, None, |id| id == 1, 1) && !goes_on(Some(1), None, nothing, 1));
    }
}
