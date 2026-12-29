//! "Tell me when this is finished": follows one thing on the screen without any AI, while the user and
//! other jobs go on.
use crate::agenda::spoken_words;
use buadive_core::heard::set_watching;
use buadive_cursor::{bubble_answer, capture_cv_region, focus_window_by_hwnd, hide_bubble, show_bubble, Bubble, LumaFrame, Near};
use buadive_uia::{Rect, UiaEngine, WatchSample};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Never looks more often than this, and less often once it takes long.
const EVERY: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(8 * 3600);
/// How long a file or a picture has to stay the same.
const FILE_STILL: u64 = 4_000;
const PICTURE_STILL: u64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Verdict {
    Wait,
    Finished,
    /// It ended, but not well. Holds the words that say so.
    Failed(String),
    /// Its window was closed, so nobody knows.
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Busy,
    Done,
    Failed,
    Other,
}

/// What a short text on the screen says about a job.
fn state_of(text: &str) -> State {
    let words = spoken_words(text);
    let has = |any: &[&str]| words.iter().any(|w| any.contains(&w.as_str()));
    if words.is_empty() || words.len() > 14 {
        return State::Other;
    }
    if has(&["failed", "error", "cancelled", "canceled", "interrupted", "unsuccessful", "gagal", "dibatalkan", "imeshindwa", "fehlgeschlagen", "échoué"]) {
        // "0 errors" is good news.
        return if text.to_lowercase().contains("0 error") { State::Other } else { State::Failed };
    }
    if let Some(p) = percent_in(text) {
        return if p >= 100. { State::Done } else { State::Busy };
    }
    let not_yet = has(&["not", "n't", "belum", "bado", "when", "until", "0"]);
    if !not_yet && has(&[
        "complete", "completed", "finished", "done", "downloaded", "uploaded", "exported", "installed", "saved", "ready",
        "succeeded", "successful", "successfully", "rendered", "converted", "copied", "synced", "published",
        "selesai", "siap", "berhasil", "terunduh", "imekamilika", "tayari", "imemaliza", "fertig", "abgeschlossen", "terminé", "completado", "listo",
    ]) {
        return State::Done;
    }
    const BUSY: &[&str] = &[
        "exporting", "downloading", "uploading", "installing", "rendering", "processing", "converting", "copying", "moving", "saving",
        "loading", "preparing", "extracting", "compressing", "encoding", "updating", "syncing", "generating", "building", "running",
        "printing", "scanning", "remaining", "left", "mengunduh", "mengunggah", "mengekspor", "memproses", "memasang", "inapakua", "inapakia",
        "inachakata", "inaendelea", "wird", "téléchargement", "descargando",
    ];
    if has(BUSY) { State::Busy } else { State::Other }
}

/// "45%", "45 %" or "45 percent" in a text.
fn percent_in(text: &str) -> Option<f64> {
    let end = text.find('%').or_else(|| text.to_lowercase().find("percent").filter(|i| text.is_char_boundary(*i)))?;
    let before = text[..end].trim_end();
    let digits = before.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map_or(before, |i| {
        let from = i + before[i..].chars().next().map_or(1, char::len_utf8);
        &before[from..]
    });
    digits.replace(',', ".").parse().ok().filter(|p| (0. ..=100.).contains(p))
}

/// One look at the watched thing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    pub at_ms: u64,
    pub sample: WatchSample,
    /// Its size, if a file is watched. `None` if it is gone.
    pub file: Option<u64>,
    /// Whether the picture changed since the look before. `None` if it could not be seen.
    pub changed: Option<bool>,
}

/// How it finds out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    /// A progress bar, a percentage or words in the window.
    Words,
    File,
    /// Only the picture, as a last resort.
    Picture,
}

/// Decides from one look after the other. Knows nothing of Windows, so tests can tell it a story.
pub(crate) struct Judge {
    by: By,
    before: HashSet<String>,
    title: String,
    /// The window or the texts said that something is going on.
    busy: bool,
    had_bar: bool,
    dialog: bool,
    last_percent: f64,
    /// Looks in a row without a sign of work.
    quiet: u8,
    size: Option<u64>,
    still_since: u64,
    moved: bool,
}

impl Judge {
    pub fn new(by: By, first: &Seen) -> Self {
        let s = &first.sample;
        Self {
            by,
            before: s.texts.iter().cloned().collect(),
            title: s.title.clone(),
            busy: is_busy(s),
            had_bar: s.has_bar,
            dialog: s.dialog,
            last_percent: percent(s).unwrap_or(0.),
            quiet: 0,
            size: first.file,
            still_since: first.at_ms,
            moved: false,
        }
    }

    pub fn see(&mut self, now: &Seen) -> Verdict {
        match self.by {
            By::File => self.see_file(now),
            By::Words => self.see_words(&now.sample),
            By::Picture => self.see_picture(now),
        }
    }

    fn see_file(&mut self, now: &Seen) -> Verdict {
        if now.file.is_none() && self.size.is_some() {
            // The browser gives the file its real name at the end.
            self.quiet += 1;
            return if self.quiet >= 2 { Verdict::Finished } else { Verdict::Wait };
        }
        self.quiet = 0;
        if now.file != self.size {
            (self.size, self.still_since) = (now.file, now.at_ms);
        }
        let still = now.file.is_some_and(|size| size > 0) && now.at_ms - self.still_since >= FILE_STILL;
        if still { Verdict::Finished } else { Verdict::Wait }
    }

    fn see_words(&mut self, s: &WatchSample) -> Verdict {
        if !s.window_open {
            // A copy window closes when it is done.
            return if self.dialog && (self.busy || self.had_bar) || self.last_percent >= 95. { Verdict::Finished } else { Verdict::Closed };
        }
        // What was already there says nothing about the end.
        let new = s.texts.iter().filter(|t| !self.before.contains(*t)).chain((s.title != self.title).then_some(&s.title));
        let states: Vec<(State, &String)> = new.map(|t| (state_of(t), t)).collect();
        if let Some((_, text)) = states.iter().find(|(state, _)| *state == State::Failed) {
            return Verdict::Failed((*text).clone());
        }
        let now = percent(s);
        if now.is_some_and(|p| p >= 99.5) {
            return Verdict::Finished;
        }
        // "File 2 of 5 saved" stands beside work that goes on.
        let busy = is_busy(s);
        if !busy && states.iter().any(|(state, _)| *state == State::Done) {
            return Verdict::Finished;
        }
        if let Some(p) = now {
            self.last_percent = p;
        }
        self.had_bar |= s.has_bar;
        if busy {
            (self.busy, self.quiet) = (true, 0);
            return Verdict::Wait;
        }
        // A minimised window may show nothing at all. Then only its title counts.
        let blind = s.minimized && s.texts.is_empty() && state_of(&self.title) != State::Busy;
        if self.busy && !blind {
            self.quiet += 1;
            if self.quiet >= 3 {
                return Verdict::Finished;
            }
        }
        Verdict::Wait
    }

    fn see_picture(&mut self, now: &Seen) -> Verdict {
        if !now.sample.window_open {
            return Verdict::Closed;
        }
        match now.changed {
            Some(true) => (self.moved, self.still_since) = (true, now.at_ms),
            // Hidden for a while: start again, as nobody saw what happened.
            None => self.still_since = now.at_ms,
            Some(false) => {}
        }
        if self.moved && now.at_ms - self.still_since >= PICTURE_STILL { Verdict::Finished } else { Verdict::Wait }
    }
}

fn percent(s: &WatchSample) -> Option<f64> {
    let told = || s.texts.iter().chain([&s.title]).filter_map(|t| percent_in(t)).reduce(f64::min);
    s.percent.or_else(told)
}

fn is_busy(s: &WatchSample) -> bool {
    s.has_bar || s.texts.iter().chain([&s.title]).any(|t| state_of(t) == State::Busy)
}

struct Watch {
    id: u64,
    window: isize,
    place: Rect,
    name: String,
}

static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());
const MOST: usize = 5;

/// Changes the list and tells the notch.
fn change<T>(how: impl FnOnce(&mut Vec<Watch>) -> T) -> T {
    let mut all = WATCHES.lock();
    let out = how(&mut all);
    set_watching(all.iter().map(|w| lower(&w.name)).collect());
    out
}

fn drop_watch(id: u64) -> bool {
    change(|all| {
        let before = all.len();
        all.retain(|w| w.id != id);
        all.len() < before
    })
}

pub(crate) fn is_watching() -> bool {
    !WATCHES.lock().is_empty()
}

/// Ends all of them. Returns how many there were. Each one notices by itself at its next look.
pub fn stop_watching() -> usize {
    change(|all| std::mem::take(all).len())
}

fn unfinished_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "crdownload" | "part" | "partial" | "tmp" | "download"))
}

fn size_of(path: &Path) -> Option<u64> {
    path.metadata().ok().map(|m| m.len())
}

/// Follows the picture of a place, without knowing what it shows.
#[derive(Default)]
struct Eye(Option<LumaFrame>);

impl Eye {
    fn changed(&mut self, r: Rect) -> Option<bool> {
        let now = capture_cv_region(None, Some((r.left, r.top, r.width(), r.height()))).ok()?;
        let before = self.0.replace(now);
        let delta = before.as_ref()?.diff(self.0.as_ref()?);
        Some(delta.changed_tiles > 0 || delta.global_mad > 0.6)
    }
}

/// Begins to watch what is at a point, or a file. Returns what to tell the user now, honestly.
pub(crate) async fn start(uia: &UiaEngine, at: (i32, i32), file: Option<PathBuf>, pointed: bool, name: String) -> anyhow::Result<String> {
    anyhow::ensure!(WATCHES.lock().len() < MOST, "I already watch {MOST} things. Say \"stop watching\" to end that.");
    let (id, first) = uia.watch_start(at).await?;
    let growing = file.filter(|f| f.is_file());
    let mut place = first.rect;
    let window_like = place.is_empty() || !first.there;
    if window_like {
        place = Rect { left: at.0 - 170, top: at.1 - 110, right: at.0 + 170, bottom: at.1 + 110 };
    }
    let seen = Seen { file: growing.as_deref().and_then(size_of), sample: first.clone(), ..Default::default() };
    let by = if growing.is_some() { By::File } else if is_busy(&first) { By::Words } else { By::Picture };
    if by == By::Words && percent(&first).is_some_and(|p| p >= 99.5) {
        uia.watch_end(id);
        return Ok(format!("{name} is already finished."));
    }
    // A name without "this" may be anything, and the AI can look for it.
    if by == By::Picture && !pointed {
        uia.watch_end(id);
        anyhow::bail!("There is no progress under the mouse. Find the place of {} and give it as x and y.", lower(&name));
    }
    if by == By::Picture && !first.uncovered {
        uia.watch_end(id);
        anyhow::bail!("I cannot see how far this is. Bring its window to the front and point at the progress.");
    }
    if WATCHES.lock().iter().any(|w| w.window == first.window && w.place == place) {
        uia.watch_end(id);
        return Ok("I am already watching this.".into());
    }
    change(|all| all.push(Watch { id, window: first.window, place, name: name.clone() }));
    tokio::spawn(follow(uia.clone(), id, by, growing, seen, place, name));
    Ok(match by {
        By::Picture => "I will. I see no progress there, so I tell you when it stops moving.".into(),
        _ => "I will tell you.".into(),
    })
}

async fn follow(uia: UiaEngine, id: u64, by: By, file: Option<PathBuf>, first: Seen, place: Rect, name: String) {
    let start = Instant::now();
    let mut judge = Judge::new(by, &first);
    let mut eye = Eye::default();
    let window = first.sample.window;
    let mut lost = 0;
    let verdict = loop {
        let long = start.elapsed().as_secs();
        tokio::time::sleep(EVERY * if long < 120 { 1 } else if long < 900 { 2 } else { 4 }).await;
        if !WATCHES.lock().iter().any(|w| w.id == id) {
            uia.watch_end(id);
            return;
        }
        if start.elapsed() > LONGEST {
            break Verdict::Closed;
        }
        let mut seen = Seen { at_ms: start.elapsed().as_millis() as u64, ..Default::default() };
        if by != By::File {
            match uia.watch_look(id).await {
                Ok(sample) => (seen.sample, lost) = (sample, 0),
                // The accessibility worker may be busy with a job.
                Err(_) if lost < 40 => {
                    lost += 1;
                    continue;
                }
                Err(_) => break Verdict::Closed,
            }
        }
        seen.file = file.as_deref().and_then(size_of);
        if by == By::Picture && seen.sample.uncovered {
            let r = if seen.sample.rect.is_empty() { place } else { seen.sample.rect };
            seen.changed = eye.changed(r);
        }
        // A file that keeps its half-finished name is not finished, only slow.
        let half = file.as_deref().is_some_and(|f| unfinished_file(f) && f.exists());
        match judge.see(&seen) {
            Verdict::Wait => {}
            Verdict::Finished if half => {}
            verdict => break verdict,
        }
    };
    uia.watch_end(id);
    if drop_watch(id) {
        tell(ending(&verdict, by, &name), if verdict == Verdict::Closed { None } else { Some(window) }).await;
    }
}

/// The words at the end.
fn ending(verdict: &Verdict, by: By, name: &str) -> String {
    match verdict {
        Verdict::Failed(why) => format!("{name} stopped. It says \"{}\".", why.chars().take(90).collect::<String>().trim()),
        Verdict::Closed => format!("I can no longer see {}, so I stopped watching.", lower(name)),
        _ if by == By::Picture => format!("{name} stopped moving, so it is probably finished."),
        _ => format!("{name} is finished."),
    }
}

fn lower(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// One bubble at the user's mouse, with a button that brings the window to the front.
async fn tell(text: String, window: Option<isize>) {
    const STAY: Duration = Duration::from_secs(20);
    let buttons = if window.is_some() { vec!["Show it".to_string()] } else { Vec::new() };
    // Never in place of a question or an answer that is still being read. A question may wait for 3 minutes.
    let asked = Instant::now();
    while buadive_cursor::bubble_area().is_some() && asked.elapsed() < Duration::from_secs(185) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let id = show_bubble(Bubble { text, near: Near::Mouse, buttons, stay: Some(STAY) });
    let Some(window) = window else { return };
    let start = Instant::now();
    while start.elapsed() < STAY {
        if bubble_answer(id).is_some() {
            hide_bubble(id);
            let _ = focus_window_by_hwnd(window);
            return;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// "Tell me when this video is finished" names a video: "Your video".
pub(crate) fn thing_named(text: &str) -> String {
    let words = spoken_words(text);
    let start = words.iter().position(|w| matches!(w.as_str(), "when" | "once" | "if" | "after" | "until")).map_or(0, |i| i + 1);
    let mut own: Vec<&str> = Vec::new();
    for w in &words[start..] {
        match w.as_str() {
            "this" | "that" | "the" | "my" | "a" | "it" | "it's" | "its" | "one" | "thing" | "here" | "there" | "soon" | "as" => {}
            "is" | "are" | "has" | "gets" | "finishes" | "finished" | "ends" | "done" | "completes" | "stops" | "ready" | "over" | "will" => break,
            other => own.push(other),
        }
    }
    if own.is_empty() || own.len() > 3 || start == 0 { "It".into() } else { format!("Your {}", own.join(" ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(percent: Option<f64>, texts: &[&str]) -> WatchSample {
        WatchSample {
            window: 1, window_open: true, there: true, uncovered: true, has_bar: percent.is_some(), percent, title: "Editor".into(),
            texts: texts.iter().map(|t| t.to_string()).collect(), ..Default::default()
        }
    }

    /// Goes through the looks, one each half second, and says at which one it ended and how.
    fn story(by: By, looks: Vec<Seen>) -> (usize, Verdict) {
        let mut judge = Judge::new(by, &looks[0]);
        for (i, look) in looks.iter().enumerate().skip(1) {
            let verdict = judge.see(&Seen { at_ms: i as u64 * 500, ..look.clone() });
            if verdict != Verdict::Wait {
                return (i, verdict);
            }
        }
        (looks.len(), Verdict::Wait)
    }

    fn words(samples: Vec<WatchSample>) -> (usize, Verdict) {
        story(By::Words, samples.into_iter().map(|sample| Seen { sample, ..Default::default() }).collect())
    }

    #[test]
    fn a_progress_bar_that_is_full_or_gone_is_finished() {
        let bar = |p| sample(Some(p), &["Exporting"]);
        assert_eq!(words(vec![bar(10.), bar(55.), bar(100.)]), (2, Verdict::Finished));
        assert_eq!(words(vec![bar(10.), bar(55.), bar(56.)]).1, Verdict::Wait);
        let plain = || sample(None, &["Share"]);
        assert_eq!(words(vec![bar(10.), plain(), plain(), plain()]), (3, Verdict::Finished));
        // Drawn again between two looks
        assert_eq!(words(vec![bar(10.), plain(), bar(20.), plain(), bar(30.)]).1, Verdict::Wait);
    }

    #[test]
    fn new_words_say_that_it_is_finished_or_failed() {
        let busy = || sample(None, &["film.mp4", "45% - 2 min left"]);
        assert_eq!(words(vec![busy(), sample(None, &["film.mp4", "Download complete"])]), (1, Verdict::Finished));
        assert_eq!(words(vec![busy(), sample(None, &["film.mp4", "100%"])]), (1, Verdict::Finished));
        assert_eq!(words(vec![busy(), sample(None, &["film.mp4", "Failed - Network error"])]), (1, Verdict::Failed("Failed - Network error".into())));
        // "Complete" was there all the time, on another row.
        let other = |p: &str| sample(None, &["old.zip", "Complete", p]);
        assert_eq!(words(vec![other("3% done"), other("40% done"), other("60% done")]).1, Verdict::Wait);
        assert_eq!(words(vec![other("3%"), other("100%")]).1, Verdict::Finished);
    }

    #[test]
    fn a_dialog_that_closes_is_finished_and_a_closed_app_is_not() {
        let gone = || WatchSample { window: 1, ..Default::default() };
        let copy = WatchSample { dialog: true, ..sample(Some(63.), &["Copying 40 items"]) };
        assert_eq!(words(vec![copy, gone()]), (1, Verdict::Finished));
        assert_eq!(words(vec![sample(Some(20.), &["Exporting"]), gone()]), (1, Verdict::Closed));
    }

    #[test]
    fn a_minimised_window_is_followed_by_its_title() {
        let title = |t: &str| WatchSample { minimized: true, title: t.into(), ..sample(None, &[]) };
        assert_eq!(words(vec![title("12% Rendering"), title("80% Rendering"), title("Rendering finished")]), (2, Verdict::Finished));
        // Nothing can be read while it is minimised, which means nothing.
        let blind = || WatchSample { minimized: true, ..sample(None, &[]) };
        assert_eq!(words(vec![sample(Some(10.), &[]), blind(), blind(), blind(), blind(), sample(Some(30.), &[])]).1, Verdict::Wait);
    }

    #[test]
    fn a_file_is_finished_when_it_stops_growing_or_gets_its_name() {
        let file = |sizes: Vec<Option<u64>>| story(By::File, sizes.into_iter().map(|file| Seen { file, ..Default::default() }).collect());
        let mut growing: Vec<Option<u64>> = (1..10).map(|i| Some(i * 100)).collect();
        assert_eq!(file(growing.clone()).1, Verdict::Wait);
        growing.extend([Some(900); 12]);
        assert_eq!(file(growing), (16, Verdict::Finished));
        assert_eq!(file(vec![Some(5), Some(9), None, None]), (3, Verdict::Finished));
        assert_eq!(file(vec![Some(0); 40]).1, Verdict::Wait, "an empty file has not begun");
    }

    #[test]
    fn a_picture_has_to_move_first_and_then_rest() {
        let look = |changed| Seen { sample: sample(None, &[]), changed, ..Default::default() };
        let run = |changes: Vec<Option<bool>>| story(By::Picture, changes.into_iter().map(look).collect());
        assert_eq!(run(vec![Some(false); 100]).1, Verdict::Wait);
        let mut moves = vec![Some(true); 4];
        moves.extend(vec![Some(false); 30]);
        assert_eq!(run(moves).1, Verdict::Finished);
        let mut covered = vec![Some(true); 4];
        covered.extend(vec![None; 60]);
        assert_eq!(run(covered).1, Verdict::Wait);
    }

    #[test]
    fn texts_are_read_as_people_do() {
        for (text, state) in [
            ("Exporting", State::Busy), ("3.4 of 12 MB, 2 min left", State::Busy), ("Export", State::Other), ("Download complete", State::Done),
            ("Not finished yet", State::Other), ("0 errors", State::Other), ("Export failed", State::Failed), ("Unduhan selesai", State::Done),
            ("Mengunduh 40%", State::Busy), ("Imekamilika", State::Done), ("99,5 %", State::Busy),
        ] {
            assert_eq!(state_of(text), state, "{text}");
        }
        assert_eq!(percent_in("Render 45 percent"), Some(45.));
        assert_eq!(percent_in("ä 7%"), Some(7.));
        assert_eq!(percent_in("%"), None);
    }

    #[test]
    fn the_notch_knows_what_is_watched_until_it_is_stopped() {
        change(|all| all.push(Watch { id: 7, window: 1, place: Rect::default(), name: "Your export".into() }));
        assert_eq!(buadive_core::heard::watching(), ["your export"]);
        assert!(is_watching() && stop_watching() == 1 && !drop_watch(7), "so it tells nothing any more");
        assert!(buadive_core::heard::watching().is_empty());
    }

    #[test]
    fn it_names_the_thing() {
        assert_eq!(thing_named("Tell me when this video is finished"), "Your video");
        assert_eq!(thing_named("let me know once the export is done"), "Your export");
        assert_eq!(thing_named("tell me when this is finished"), "It");
        assert_eq!(ending(&Verdict::Finished, By::Words, "Your video"), "Your video is finished.");
        assert_eq!(ending(&Verdict::Closed, By::Words, "It"), "I can no longer see it, so I stopped watching.");
    }
}
