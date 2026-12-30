//! "This one or this one?": where the user's mouse rested at each such word, and what is there.
//! Nothing is recorded: only the mouse's places during the last sentences are kept, in memory.
use crate::agenda::spoken_words;
use buadive_core::heard::Heard;
use buadive_core::AppConfig;
use buadive_cursor::{cursor_pos, AnnotationItem, ScreenResolution, ScreenshotScope};
use buadive_providers::ChatImage;
use buadive_uia::types::SeenAt;
use buadive_uia::{is_self_window, Rect, UiaEngine};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type Point = (i32, i32);

/// The mouse during one utterance. Times are milliseconds since the program first listened.
#[derive(Default, Clone)]
struct Track {
    utterance: u64,
    /// When the mouse came to a place. It stayed there until the next one.
    mouse: Vec<(i64, Point)>,
    /// Each word with the time it was first heard at.
    words: Vec<(i64, String)>,
    voice: i64,
    end: i64,
}

/// The words arrive about this long after they were said.
const LATE: i64 = 450;
/// How long one word takes when several arrive at once.
const WORD: i64 = 280;
/// The mouse rests when it stays this close for this long.
const NEAR: i32 = 18;
const REST: i64 = 120;
const MOST_THINGS: usize = 6;

static TRACKS: Mutex<VecDeque<Track>> = Mutex::new(VecDeque::new());
/// The marks that are on the screen now.
static MARKS: Mutex<Vec<AnnotationItem>> = Mutex::new(Vec::new());
static POINTED: Mutex<Option<(Instant, Rect)>> = Mutex::new(None);

/// Starts to notice where the mouse is while the user speaks.
pub fn listen_for_this() {
    buadive_core::heard::on_heard(hear);
}

/// The thing the user last pointed at with "this", for a while, so that an answer can stand beside it.
pub fn pointed_thing() -> Option<(i32, i32, i32, i32)> {
    let (at, r) = (*POINTED.lock())?;
    (at.elapsed() < Duration::from_secs(90)).then_some((r.left, r.top, r.right, r.bottom))
}

fn now_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

fn hear(what: Heard<'_>) {
    let now = now_ms();
    let mut tracks = TRACKS.lock();
    match what {
        Heard::Begin(utterance) => {
            if tracks.len() >= 4 {
                tracks.pop_front();
            }
            tracks.push_back(Track { utterance, voice: now, ..Default::default() });
        }
        Heard::Tick(voiced) => {
            if let Some(track) = tracks.back_mut() {
                track.tick(now, voiced, cursor_pos());
            }
        }
        Heard::Words(text) => {
            if let Some(track) = tracks.back_mut() {
                track.hear_words(now, text);
            }
        }
    }
}

impl Track {
    fn tick(&mut self, now: i64, voiced: bool, at: Option<Point>) {
        self.end = now;
        if voiced {
            self.voice = now;
        }
        if let Some(at) = at && self.mouse.len() < 4000 && self.mouse.last().is_none_or(|(_, was)| *was != at) {
            self.mouse.push((now, at));
        }
    }

    fn hear_words(&mut self, now: i64, text: &str) {
        let words = spoken_words(text);
        // At the end of a sentence there was silence first.
        let said = (now - LATE).min(self.voice);
        let old = self.words.len().min(words.len());
        self.words.truncate(old);
        for (own, word) in self.words.iter_mut().zip(&words) {
            own.1.clone_from(word);
        }
        let start = self.mouse.first().map_or(said, |m| m.0);
        let before = self.words.last().map_or(start, |w| w.0);
        let new = (words.len() - old) as i64;
        let step = WORD.min((said - before).max(0) / new.max(1));
        for (i, word) in words.into_iter().enumerate().skip(old) {
            let after = new - 1 - (i - old) as i64;
            self.words.push((said - after * step, word));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rest {
    from: i64,
    to: i64,
    at: Point,
}

/// The places where the mouse stood still.
fn rests(mouse: &[(i64, Point)], end: i64) -> Vec<Rest> {
    let mut out: Vec<Rest> = Vec::new();
    let mut i = 0;
    while i < mouse.len() {
        let (from, first) = mouse[i];
        let mut j = i + 1;
        while j < mouse.len() && (mouse[j].1.0 - first.0).abs() <= NEAR && (mouse[j].1.1 - first.1).abs() <= NEAR {
            j += 1;
        }
        let to = mouse.get(j).map_or(end, |m| m.0);
        if to - from >= REST {
            out.push(Rest { from, to, at: mouse[j - 1].1 });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Gives each pointing word its place, in order. With enough resting places no two words share one.
fn places(times: &[i64], rests: &[Rest], mouse: &[(i64, Point)]) -> Vec<Point> {
    if rests.is_empty() {
        let at = |t: &i64| mouse.iter().rev().find(|m| m.0 <= *t).or(mouse.first()).map(|m| m.1);
        return times.iter().filter_map(at).collect();
    }
    let own = rests.len() >= times.len();
    let away = |t: i64, r: &Rest| (r.from - t).max(t - r.to).max(0);
    // best[j] is the least total distance with the current word at rest j.
    let mut best: Vec<i64> = rests.iter().map(|r| away(times[0], r)).collect();
    let mut came: Vec<Vec<usize>> = Vec::new();
    for t in &times[1..] {
        let (mut next, mut from) = (vec![i64::MAX / 4; rests.len()], vec![0; rests.len()]);
        for j in 0..rests.len() {
            let last = if own { j } else { j + 1 };
            if let Some(k) = (0..last).min_by_key(|k| best[*k]) {
                next[j] = best[k].saturating_add(away(*t, &rests[j])).min(i64::MAX / 4);
                from[j] = k;
            }
        }
        best = next;
        came.push(from);
    }
    // Of equal ones the later place, since people get there first and speak then.
    let mut at = (0..rests.len()).rev().min_by_key(|j| best[*j]).unwrap_or(0);
    let mut out = vec![rests[at].at];
    for from in came.iter().rev() {
        at = from[at];
        out.push(rests[at].at);
    }
    out.reverse();
    out
}

/// Words that take something to another place, also in Indonesian and Swahili.
pub(crate) fn puts(word: &str) -> bool {
    matches!(word, "put" | "place" | "drop" | "paste" | "insert" | "add" | "stick" | "bring" | "move" | "copy"
        | "taruh" | "tempel" | "masukkan" | "pindahkan" | "salin" | "weka" | "bandika" | "nakili")
}

/// Which words point at something: "this", "that one", "here", and the same in Swahili and Indonesian.
pub(crate) fn pointing_words(words: &[String]) -> Vec<usize> {
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    let mut out = Vec::new();
    for i in 0..words.len() {
        let (next, before) = (word(i + 1), if i > 0 { word(i - 1) } else { "" });
        let time = matches!(next, "week" | "month" | "year" | "morning" | "afternoon" | "evening" | "night" | "time" | "weekend" | "way" | "summer" | "winter" | "is" if next != "is" || matches!(word(i + 2), "what" | "why" | "how" | "because"));
        let points = match word(i) {
            "this" | "these" | "dis" => !time,
            // "Tell her that" and "that is all" point at nothing.
            "that" | "those" | "dat" => {
                matches!(next, "" | "one" | "ones" | "mean" | "means" | "word" | "picture" | "there" | "here" | "in" | "into" | "to" | "on" | "and" | "or" | "with")
                    && !matches!(before, "said" | "say" | "her" | "him" | "them" | "so" | "after" | "like" | "me" | "all" | "know" | "think")
            }
            "here" => !matches!(next, "is" | "are" | "we" | "you") && !matches!(before, "from" | "in" if next == ""),
            "there" => !matches!(next, "is" | "are" | "was" | "were" | "will" | "any" | "a" | "an") && !matches!(before, "is" | "are" | "hi" | "hey" | "hello"),
            // Indonesian
            "ini" | "itu" => !matches!(before, "hari" | "minggu" | "bulan" | "tahun" | "malam" | "saat"),
            "sini" | "situ" => true,
            "sana" => matches!(before, "ke" | "di"),
            // Swahili
            "hii" | "hiyo" | "hizi" | "hizo" | "hiki" | "hicho" | "huyu" | "hapa" | "hapo" => !matches!(before, "wiki" | "siku" | "sasa"),
            _ => false,
        };
        // "This one here" is one thing, but "put this one here" is two.
        let same = matches!(word(i), "here" | "there") && word(i.saturating_sub(1)) == "one"
            && out.last().is_some_and(|last: &usize| i - last == 2) && !words[..i].iter().any(|w| puts(w));
        if points && !same {
            out.push(i);
        }
    }
    out
}

/// The tracks that belong to a request, joined.
fn track_for(tracks: &VecDeque<Track>, words: &[String], utterance: Option<u64>) -> Track {
    let mut all = Track::default();
    let now = now_ms();
    for track in tracks {
        let known = track.words.iter().filter(|(_, w)| words.contains(w)).count();
        let fits = !track.words.is_empty() && known * 10 >= track.words.len() * 6 && now - track.end < 60_000;
        if Some(track.utterance) == utterance || fits {
            all.mouse.extend(&track.mouse);
            all.words.extend(track.words.iter().cloned());
            all.end = track.end;
        }
    }
    all
}

/// Where the user pointed with each pointing word of a request, equal places once.
fn pointed_at(track: &Track, words: &[String]) -> Vec<Point> {
    let wanted = pointing_words(words);
    let heard: Vec<String> = track.words.iter().map(|w| w.1.clone()).collect();
    let mut times: Vec<i64> = pointing_words(&heard).iter().map(|i| track.words[*i].0).collect();
    if times.len() != wanted.len() {
        // The sentence was corrected since. The share of the words before is close enough.
        let (first, last) = (track.mouse.first().map_or(0, |m| m.0), track.words.last().map_or(track.end, |w| w.0));
        times = wanted.iter().map(|i| first + (last - first) * (*i as i64 + 1) / words.len().max(1) as i64).collect();
    }
    if times.is_empty() || track.mouse.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Point> = Vec::new();
    for p in places(&times, &rests(&track.mouse, track.end), &track.mouse) {
        if !out.iter().any(|o| (o.0 - p.0).abs() <= 10 && (o.1 - p.1).abs() <= 10) {
            out.push(p);
        }
    }
    out.truncate(MOST_THINGS);
    out
}

/// The places meant in a request. Typed words, or words without a track, mean the mouse as it is now.
/// Empty without a pointing word.
pub(crate) fn places_in(text: &str, utterance: Option<u64>) -> Vec<Point> {
    let words = spoken_words(text);
    if pointing_words(&words).is_empty() {
        return Vec::new();
    }
    let track = if utterance.is_some() { track_for(&TRACKS.lock(), &words, utterance) } else { Track::default() };
    let points = pointed_at(&track, &words);
    if points.is_empty() { cursor_pos().into_iter().collect() } else { points }
}

/// Where the user pointed with the first pointing word, or where the mouse is.
pub(crate) fn place_of(text: &str, utterance: Option<u64>) -> Option<Point> {
    places_in(text, utterance).first().copied().or_else(cursor_pos)
}

/// What the AI gets to know about "this".
pub(crate) struct Facts {
    pub block: String,
    pub image: Option<ChatImage>,
}

/// Looks at what the user pointed at, marks it, and describes it in a few words.
pub(crate) async fn facts(uia: &UiaEngine, cfg: &AppConfig, text: &str, utterance: Option<u64>) -> Option<Facts> {
    let points = places_in(text, utterance);
    let mut seen: Vec<(Point, SeenAt)> = Vec::new();
    let start = Instant::now();
    for at in points {
        if start.elapsed() > Duration::from_millis(700) {
            break;
        }
        let Ok(Ok(thing)) = tokio::time::timeout(Duration::from_millis(350), uia.look_at(at)).await else { continue };
        let own = is_self_window(&thing.window) || thing.window.hwnd == 0;
        if own || cfg.is_app_excluded(&thing.window.process_name, &thing.window.title) {
            continue;
        }
        let same = |old: &SeenAt| !area(&thing).is_empty() && area(old) == area(&thing);
        if !seen.iter().any(|(_, old)| same(old)) {
            seen.push((at, thing));
        }
    }
    if seen.is_empty() {
        return None;
    }
    *POINTED.lock() = seen.iter().map(|(_, s)| area(s)).find(|r| !r.is_empty()).map(|r| (Instant::now(), r));
    mark(&seen);
    let several = seen.len() > 1;
    let mut lines: Vec<String> = seen.iter().enumerate().map(|(i, (at, s))| {
        let number = if several { format!("{}. ", i + 1) } else { String::new() };
        format!("{number}{}", describe(s, *at))
    }).collect();
    let mut image = None;
    if let Some((at, s)) = seen.iter().find(|(_, s)| !is_told(s)) {
        image = picture(area_or_near(s, *at));
        if image.is_some() {
            lines.push("There is no text for it, so its picture is attached.".into());
        }
    }
    let lead = if several { "The user pointed at these with the mouse, in the order of their words, and sees the numbers on them" } else { "The user pointed at this with the mouse" };
    let end = if image.is_none() { " Answer from this without a screenshot if it is enough." } else { "" };
    Some(Facts { block: format!("[THIS] {lead}:\n{}\n\"This\", \"that\" and \"here\" mean it.{end}\n", lines.join("\n")), image })
}

/// The part of the screen that is meant: a single word for "what does this mean?", else the thing.
fn area(s: &SeenAt) -> Rect {
    let in_text = matches!(s.role.as_str(), "" | "text" | "doc" | "group" | "custom" | "pane" | "edit" | "win");
    if in_text && !s.word.is_empty() { s.word_rect } else { s.rect }
}

/// A thing without a useful size is what is near the mouse.
fn area_or_near(s: &SeenAt, (x, y): Point) -> Rect {
    let own = area(s);
    if own.is_empty() || own.area() * 2 > s.window.rect.area().max(1) {
        return Rect { left: x - 160, top: y - 110, right: x + 160, bottom: y + 110 };
    }
    own
}

/// Whether a box around it shows anything. "Go to the settings and do this" is said with the mouse anywhere,
/// and a box around empty space or half a window looks like a mistake.
fn is_a_thing(s: &SeenAt) -> bool {
    let own = area(s);
    !own.is_empty() && own.area() * 5 <= s.window.rect.area().max(1) && is_told(s)
}

fn is_told(s: &SeenAt) -> bool {
    s.is_protected || [&s.name, &s.value, &s.word, &s.selected].iter().any(|t| t.chars().any(char::is_alphanumeric))
        || !s.around.is_empty()
}

fn short(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most { text } else { text.chars().take(most).chain(['…']).collect() }
}

fn describe(s: &SeenAt, at: Point) -> String {
    let window = format!(" in \"{}\"", short(&s.window.title, 50));
    if s.is_protected {
        return format!("A password field{window}. Its content stays secret.");
    }
    let mut parts = Vec::new();
    if !s.selected.is_empty() {
        parts.push(format!("marked text \"{}\"", short(&s.selected, 900)));
    }
    if !s.word.is_empty() {
        parts.push(format!("the word \"{}\"", short(&s.word, 60)));
        if s.line.len() > s.word.len() && s.selected.is_empty() {
            parts.push(format!("in the text \"{}\"", short(&s.line, 500)));
        }
    }
    if !s.name.is_empty() && !s.line.contains(&s.name) {
        parts.push(format!("{} \"{}\"", role(&s.role), short(&s.name, 160)));
    }
    if !s.value.is_empty() && s.value != s.name {
        parts.push(format!("value \"{}\"", short(&s.value, 200)));
    }
    if let Some(percent) = s.percent {
        parts.push(format!("progress {percent:.0}%"));
    }
    let around: Vec<String> = s.around.iter().filter(|t| **t != s.name && **t != s.line).take(10).map(|t| short(t, 80)).collect();
    if !around.is_empty() {
        parts.push(format!("next to it: {}", around.join(" | ")));
    }
    if parts.is_empty() {
        parts.push(role(&s.role).to_string());
    }
    if let Some(folder) = &s.folder {
        parts.push(format!("in the folder {folder}"));
    }
    let r = area_or_near(s, at);
    format!("{}{window}, on the screen at x={}..{} y={}..{}", parts.join(", "), r.left, r.right, r.top, r.bottom)
}

fn role(role: &str) -> &str {
    match role {
        "btn" => "button",
        "img" => "picture",
        "chk" => "checkbox",
        "rad" => "choice",
        "edit" => "field",
        "text" => "text",
        "item" | "link" | "tab" | "menu" | "slider" => role,
        _ => "a part of the window",
    }
}

/// Takes the numbers away, with the answer, the next request, Stop or an error.
pub(crate) fn unmark() {
    let marks = std::mem::take(&mut *MARKS.lock());
    if !marks.is_empty() {
        buadive_cursor::remove_screen_annotations(marks);
    }
}

/// Lives as long as a job, so that no way out of it can leave a mark behind.
pub(crate) struct NoMarksLeft;

impl Drop for NoMarksLeft {
    fn drop(&mut self) {
        unmark();
    }
}

fn mark(seen: &[(Point, SeenAt)]) {
    unmark();
    let several = seen.len() > 1;
    let items: Vec<AnnotationItem> = seen.iter().enumerate().filter(|(_, (_, s))| is_a_thing(s)).map(|(i, (_, s))| {
        let r = area(s);
        let air = if several { 0 } else { 4 };
        AnnotationItem::Box {
            x: r.left - air,
            y: r.top - air,
            width: r.width() + air * 2,
            height: r.height() + air * 2,
            color: None,
            label: several.then(|| format!("#{}", i + 1)),
            fill_alpha: Some(0),
        }
    }).collect();
    if items.is_empty() {
        return;
    }
    MARKS.lock().clone_from(&items);
    // They go with the answer. The time is only for an answer that never comes.
    let _ = buadive_cursor::show_screen_annotations(items, if several { 15_000 } else { 2_600 }, false);
}

fn picture(r: Rect) -> Option<ChatImage> {
    let region = ScreenshotScope::Region { left: r.left - 6, top: r.top - 6, width: r.width() + 12, height: r.height() + 12 };
    let shot = buadive_cursor::capture_screenshot(ScreenResolution::P360, region, &[]).ok()?;
    Some(ChatImage { mime_type: shot.mime_type, base64_data: shot.base64_data })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        spoken_words(text)
    }

    fn count(text: &str) -> usize {
        pointing_words(&words(text)).len()
    }

    #[test]
    fn it_knows_which_words_point() {
        for (text, n) in [
            ("Which is cheaper, this one or this one?", 2),
            ("What does this mean?", 1),
            ("What does that mean?", 1),
            ("Put this there", 2),
            ("Put this in my email", 1),
            ("Click here", 1),
            ("Compare this with that and with this one here", 3),
            ("Mana yang lebih murah, yang ini atau yang itu?", 2),
            ("Taruh ini di sana", 2),
            ("Hii inamaanisha nini", 1),
            ("Weka hii hapa", 2),
            // No pointing
            ("Open YouTube and play jazz", 0),
            ("What is the weather this week", 0),
            ("Tell her that I am late", 0),
            ("Is there a train at nine", 0),
            ("Here is what I want", 0),
            ("This is what I am talking about", 0),
            ("I think that we should leave", 0),
        ] {
            assert_eq!(count(text), n, "{text}");
        }
    }

    /// Moves to each place, stays, and says the words as the recogniser would give them.
    fn spoken(moves: &[(i64, Point)], heard: &[(i64, &str)], end: i64) -> Track {
        let mut track = Track::default();
        let mut t = 0;
        while t <= end {
            let at = moves.iter().rev().find(|m| m.0 <= t).map(|m| m.1);
            track.tick(t, t < end - 600, at);
            for (_, text) in heard.iter().filter(|h| h.0 > t - 32 && h.0 <= t) {
                track.hear_words(t, text);
            }
            t += 32;
        }
        track
    }

    const SENTENCE: &str = "which is cheaper this one or this one";

    #[test]
    fn each_this_gets_its_own_place() {
        let (a, b) = ((100, 200), (900, 240));
        // On the way from one to the other the mouse passes other places quickly.
        let moves = [(0, (500, 700)), (700, (300, 450)), (760, a), (1900, (400, 210)), (1960, (650, 230)), (2020, b)];
        let heard = [(900, "which is"), (1500, "which is cheaper this"), (2100, "which is cheaper this one or"), (2700, SENTENCE)];
        let track = spoken(&moves, &heard, 3600);
        assert_eq!(pointed_at(&track, &words(SENTENCE)), [a, b]);
        // All words only at the end of the sentence.
        let track = spoken(&moves, &[(3500, SENTENCE)], 3600);
        assert_eq!(pointed_at(&track, &words(SENTENCE)), [a, b]);
        // The last words were corrected afterwards.
        assert_eq!(pointed_at(&track, &words("Which one is cheaper, this one, or this one here?")), [a, b]);
    }

    #[test]
    fn a_hand_that_shakes_still_rests() {
        let mut moves: Vec<(i64, Point)> = (0..40).map(|i| (i * 32, (100 + (i % 3) as i32 * 4, 200 - (i % 2) as i32 * 5))).collect();
        moves.extend((0..40).map(|i| (1400 + i * 32, (800 - (i % 3) as i32 * 4, 210))));
        let track = spoken(&moves, &[(1200, "is this"), (2300, "is this the same as this")], 2700);
        let at = pointed_at(&track, &words("is this the same as this"));
        assert!(at.len() == 2 && (at[0].0 - 100).abs() < 20 && (at[1].0 - 800).abs() < 20, "{at:?}");
    }

    #[test]
    fn a_still_mouse_means_one_thing() {
        let track = spoken(&[(0, (40, 40))], &[(1500, SENTENCE)], 2200);
        assert_eq!(pointed_at(&track, &words(SENTENCE)), [(40, 40)]);
        assert!(pointed_at(&Track::default(), &words(SENTENCE)).is_empty());
    }

    #[test]
    fn a_track_belongs_only_to_its_own_words() {
        now_ms();
        let mut old = spoken(&[(0, (1, 1))], &[(900, "open the second page")], 1200);
        let mut own = spoken(&[(0, (5, 5))], &[(900, "what does this mean")], 1200);
        (old.utterance, own.utterance) = (1, 2);
        let tracks = VecDeque::from([old, own]);
        let track = track_for(&tracks, &words("what does this mean"), Some(2));
        assert_eq!(track.mouse, [(0, (5, 5))]);
        assert_eq!(track_for(&tracks, &words("what does this mean"), None).mouse.len(), 1);
    }

    #[test]
    fn marks_go_whatever_ends_the_job() {
        let item = AnnotationItem::Label { x: 1, y: 1, text: "#1".into(), color: None };
        for crash in [false, true] {
            MARKS.lock().push(item.clone());
            let job = std::panic::catch_unwind(|| {
                let _marks = NoMarksLeft;
                assert!(!crash, "a job that fails");
            });
            assert!(job.is_err() == crash && MARKS.lock().is_empty());
        }
    }

    #[test]
    fn the_facts_are_short_and_keep_secrets() {
        let window = buadive_uia::WindowInfo { title: "Market".into(), rect: Rect { left: 0, top: 0, right: 1000, bottom: 800 }, ..Default::default() };
        let rect = Rect { left: 10, top: 10, right: 210, bottom: 60 };
        let apple = SeenAt {
            window: window.clone(), role: "text".into(), name: "Apples".into(), rect,
            around: vec!["Apples".into(), "5 kg".into(), "$100".into()], ..Default::default()
        };
        let text = describe(&apple, (50, 30));
        assert!(text.contains("5 kg | $100") && text.contains("Market") && is_told(&apple), "{text}");
        let secret = SeenAt { window: window.clone(), is_protected: true, value: "abc".into(), ..Default::default() };
        assert!(!describe(&secret, (0, 0)).contains("abc"));
        let chart = SeenAt { window, role: "img".into(), rect, ..Default::default() };
        assert!(!is_told(&chart));
        assert_eq!(area_or_near(&chart, (50, 30)), rect);
        let word = SeenAt { word: "amortise".into(), word_rect: Rect { left: 1, top: 1, right: 50, bottom: 20 }, line: "We amortise it".into(), ..chart };
        assert_eq!(area(&word), rect, "a named thing stays whole");
    }
}
