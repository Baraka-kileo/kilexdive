//! Says short results aloud, free and offline: with a voice already on the computer, or with the natural
//! one that the user can download.
//! It never waits, never reads out more than about two sentences, and goes quiet the moment the user
//! talks, presses Esc or says stop.
use buadive_core::SteeringHub;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "speak/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "speak/macos.rs"]
mod platform;

mod natural;
pub use natural::NaturalVoice;

const MOST_SENTENCES: usize = 2;
const MOST_CHARS: usize = 220;
/// Speakers and rooms are a little late.
const TAIL: Duration = Duration::from_millis(400);
/// No answer this short takes longer. Ends a voice that got stuck.
const LONGEST: Duration = Duration::from_secs(30);

struct Said {
    text: String,
    /// When the sound ended, or `None` while it is still being spoken.
    ended: Option<Instant>,
}

static SPEAKING: AtomicBool = AtomicBool::new(false);
/// Goes up when earlier speech is no longer wanted.
static TURN: AtomicU64 = AtomicU64::new(0);
static SAID: Mutex<Option<Said>> = Mutex::new(None);
/// Bits of the speed from Settings.
static RATE: AtomicU32 = AtomicU32::new(1.12f32.to_bits());
static HUB: Mutex<Option<SteeringHub>> = Mutex::new(None);
static NATURAL: Mutex<Option<NaturalSetup>> = Mutex::new(None);

/// The downloaded voice to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NaturalSetup {
    pub folder: std::path::PathBuf,
    /// "F1" to "F5" or "M1" to "M5".
    pub voice: String,
    /// A file that the speech runtime lies beside.
    pub beside_runtime: std::path::PathBuf,
}

/// Used from the next answer on. `None` is the voice that came with the computer.
pub fn set_natural_voice(setup: Option<NaturalSetup>) {
    *NATURAL.lock() = setup;
}

/// Makes sentences on a thread of its own, so that a stop is never late.
struct Maker(mpsc::Sender<(Vec<String>, NaturalSetup, mpsc::Sender<Vec<u8>>)>);

impl Maker {
    /// The model takes a few hundred megabytes, so it is let go after this long without a word.
    const KEPT: Duration = Duration::from_secs(600);

    fn new() -> Self {
        let (tx, rx) = mpsc::channel::<(Vec<String>, NaturalSetup, mpsc::Sender<Vec<u8>>)>();
        let started = std::thread::Builder::new().name("buadive-natural-voice".into()).spawn(move || {
            let mut ready: Option<(NaturalSetup, NaturalVoice)> = None;
            loop {
                let (sentences, setup, out) = match rx.recv_timeout(Self::KEPT) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        ready = None;
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                if ready.as_ref().is_none_or(|(now, _)| *now != setup) {
                    ready = None;
                    match NaturalVoice::load(&setup.folder, &setup.voice, &setup.beside_runtime) {
                        Ok(voice) => ready = Some((setup, voice)),
                        Err(e) => tracing::warn!("The natural voice could not start: {e:#}"),
                    }
                }
                let Some((_, voice)) = &mut ready else { continue };
                for sentence in sentences {
                    match voice.say(&sentence, speaking_rate()) {
                        // Nobody waits for it any more.
                        Ok(sound) => if out.send(sound).is_err() { break },
                        Err(e) => {
                            tracing::warn!("The natural voice could not say an answer: {e:#}");
                            break;
                        }
                    }
                }
            }
        });
        if let Err(e) = started {
            tracing::warn!("The natural voice could not start: {e}");
        }
        Self(tx)
    }

    /// The sounds arrive one by one. The end without any means that it did not work.
    fn make(&self, text: &str, setup: NaturalSetup) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        let _ = self.0.send((natural::sentences(text), setup, tx));
        rx
    }
}

/// Lets a cancel silence the voice, and gets it ready so that the first answer is not late.
pub(crate) fn prepare(on: bool, hub: &SteeringHub) {
    *HUB.lock() = Some(hub.clone());
    if on {
        worker();
    }
}

/// Says a short text and returns at once. A newer text replaces an older one. The caller checks
/// `voice.speak_answers` first.
pub fn speak(text: &str) {
    let words = to_say(text);
    if words.is_empty() {
        return;
    }
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = worker().send((turn, words));
}

/// Used from the next answer on.
pub fn set_speaking_rate(rate: f32) {
    RATE.store(rate.clamp(0.5, 2.).to_bits(), Ordering::Relaxed);
}

fn speaking_rate() -> f32 {
    f32::from_bits(RATE.load(Ordering::Relaxed))
}

pub fn stop_speaking() {
    TURN.fetch_add(1, Ordering::SeqCst);
    SPEAKING.store(false, Ordering::SeqCst);
}

pub fn is_speaking() -> bool {
    SPEAKING.load(Ordering::SeqCst)
}

/// What the microphone may be hearing from the speakers now.
pub(crate) fn in_the_air() -> Option<String> {
    let said = SAID.lock();
    let said = said.as_ref()?;
    said.ended.is_none_or(|end| end.elapsed() <= TAIL).then(|| said.text.clone())
}

fn worker() -> &'static mpsc::Sender<(u64, String)> {
    static WORKER: OnceLock<mpsc::Sender<(u64, String)>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        if let Err(e) = std::thread::Builder::new().name("buadive-speak".into()).spawn(move || run(rx)) {
            tracing::warn!("Spoken answers could not start: {e}");
        }
        tx
    })
}

fn run(rx: mpsc::Receiver<(u64, String)>) {
    let mut voice = match platform::Voice::new() {
        Ok(voice) => voice,
        Err(e) => {
            tracing::warn!("No voice for spoken answers: {e:#}");
            return;
        }
    };
    let mut maker: Option<Maker> = None;
    while let Ok((turn, text)) = rx.recv() {
        let wanted = || TURN.load(Ordering::SeqCst) == turn;
        if !wanted() {
            continue;
        }
        let hub = HUB.lock().clone();
        let epoch = hub.as_ref().map(SteeringHub::cancel_epoch);
        *SAID.lock() = Some(Said { text: text.clone(), ended: None });
        SPEAKING.store(true, Ordering::SeqCst);
        let since = Instant::now();
        let go_on = || since.elapsed() < LONGEST && wanted() && !platform::escape_down()
            && hub.as_ref().map(SteeringHub::cancel_epoch) == epoch;
        let setup = NATURAL.lock().clone().filter(|_| platform::PLAYS_SOUND);
        let natural = setup.is_some_and(|setup| {
            say_naturally(&mut voice, &maker.get_or_insert_with(Maker::new).make(&text, setup), &go_on)
        });
        // Without the natural voice the usual one still answers.
        if !natural && go_on() {
            match voice.start(&text) {
                Ok(()) => wait_for(&mut voice, &go_on),
                Err(e) => tracing::warn!("Could not say an answer: {e:#}"),
            }
        }
        voice.stop();
        if let Some(said) = SAID.lock().as_mut() {
            said.ended = Some(Instant::now());
        }
        SPEAKING.store(false, Ordering::SeqCst);
    }
}

fn wait_for(voice: &mut platform::Voice, go_on: &impl Fn() -> bool) {
    while voice.busy() && go_on() {
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Plays the sentences as they are made. False when there was no sound at all.
fn say_naturally(voice: &mut platform::Voice, sounds: &mpsc::Receiver<Vec<u8>>, go_on: &impl Fn() -> bool) -> bool {
    let mut any = false;
    while go_on() {
        match sounds.recv_timeout(Duration::from_millis(15)) {
            Ok(sound) => match voice.play(&sound) {
                Ok(()) => {
                    any = true;
                    wait_for(voice, go_on);
                }
                Err(e) => {
                    tracing::warn!("Could not play an answer: {e:#}");
                    return any;
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return any,
        }
    }
    // Stopped by the user, so nothing else should start.
    true
}

/// The part of an answer worth hearing, without markdown, addresses and lists.
fn to_say(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches(['#', '-', '*', '>', '•']).trim();
        for word in line.split_whitespace() {
            // "[the report](https://...)" keeps its words.
            let word = word.split_once("](").map_or(word, |(name, rest)| {
                if rest.contains(')') { name } else { word }
            });
            let word: String = word.chars().filter(|c| !matches!(c, '*' | '`' | '_' | '[' | ']' | '#')).collect();
            if word.contains("://") || word.starts_with("www.") {
                continue;
            }
            if word.chars().any(char::is_alphanumeric) {
                words.push(word);
            } else if let Some(last) = words.last_mut()
                && !last.ends_with(['.', '!', '?', ',', ':', ';'])
                && word.chars().any(|c| matches!(c, '-' | '–' | '—'))
            {
                // A dash is a short pause.
                last.push(',');
            }
        }
        // A new line is a pause too.
        if let Some(last) = words.last_mut()
            && !last.ends_with(['.', '!', '?', ',', ':', ';'])
        {
            last.push('.');
        }
    }

    let mut out = String::new();
    let mut sentences = 0;
    let mut sentence_end = 0;
    for word in &words {
        if out.chars().count() + word.chars().count() + 1 > MOST_CHARS {
            // Ends at the last full sentence, or at a word if the first one is this long.
            if sentence_end > 0 {
                out.truncate(sentence_end);
            }
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if word.ends_with(['.', '!', '?']) {
            sentences += 1;
            sentence_end = out.len();
            if sentences == MOST_SENTENCES {
                break;
            }
        }
    }
    out
}

/// Who a transcript heard during a spoken answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Heard {
    /// The app hears itself.
    Itself,
    /// Too little to tell. The end of the sentence decides.
    Unclear,
    User,
}

fn plain_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Speech recognition misspells names, so close words count as the same one.
fn alike(a: &str, b: &str) -> bool {
    a == b || {
        let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
        let longest = a.chars().count().max(b.chars().count());
        shared >= 3 && shared * 3 >= longest * 2
    }
}

/// How many words of `heard` appear in `said` in the same order.
fn in_order(said: &[String], heard: &[String]) -> usize {
    let mut row = vec![0usize; said.len() + 1];
    for h in heard {
        let mut corner = 0;
        for (i, s) in said.iter().enumerate() {
            let above = row[i + 1];
            row[i + 1] = if alike(s, h) { corner + 1 } else { above.max(row[i]) };
            corner = above;
        }
    }
    row[said.len()]
}

/// Compares what was heard with what the app was saying at that time.
pub(crate) fn whose(said: &str, heard: &str) -> Heard {
    let (said, heard) = (plain_words(said), plain_words(heard));
    if heard.is_empty() {
        return Heard::Unclear;
    }
    // "YouTube" may be heard as "you tube".
    let joined = heard.concat();
    if joined.chars().count() >= 6 && said.concat().contains(&joined) {
        return Heard::Itself;
    }
    let same = in_order(&said, &heard);
    let other = heard.len() - same;
    if same * 10 >= heard.len() * 7 {
        Heard::Itself
    } else if other >= 2 {
        Heard::User
    } else {
        Heard::Unclear
    }
}

/// The user's own words when the microphone first caught the end of a spoken answer.
pub(crate) fn without_own_voice<'a>(said: &str, heard: &'a str) -> &'a str {
    let said = plain_words(said);
    let mut at = 0;
    let mut same = 0;
    let mut end = 0;
    let mut from = None;
    for word in heard.split_whitespace() {
        let start = word.as_ptr() as usize - heard.as_ptr() as usize;
        let plain = plain_words(word);
        let Some(plain) = plain.first() else { continue };
        // The first word may come from anywhere in the answer, the next ones must follow it.
        let reach = if same == 0 { said.len() } else { (at + 2).min(said.len()) };
        match said[at..reach].iter().position(|s| alike(s, plain)) {
            Some(skipped) => {
                at += skipped + 1;
                same += 1;
                end = start + word.len();
            }
            None => {
                from = Some(start);
                break;
            }
        }
    }
    match from {
        Some(start) if same >= 2 && start >= end => &heard[start..],
        _ => heard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_worth_hearing_are_said() {
        for (text, said) in [
            ("**YouTube** is `open`", "YouTube is open."),
            ("See [the report](https://a.example/x?y=1) now.", "See the report now."),
            ("Done. More at https://example.com/a/b", "Done. More at."),
            ("# Result\n- Milk\n- Eggs\n- Flour", "Result. Milk."),
            ("Ready - shall I send it?", "Ready, shall I send it?"),
            ("It costs 3.50 today. It was 4 before. It may drop.", "It costs 3.50 today. It was 4 before."),
            ("  \n ** ", ""),
        ] {
            assert_eq!(to_say(text), said, "{text}");
        }
    }

    #[test]
    fn long_answers_are_cut_at_a_sentence_or_a_word() {
        let long = format!("Short one. {}", "word ".repeat(100));
        assert_eq!(to_say(&long), "Short one.");
        let endless = to_say(&"word ".repeat(100));
        assert!(endless.len() <= MOST_CHARS && endless.ends_with("word"));
        assert!(to_say(&"é".repeat(500)).is_empty(), "one endless word is not said");
    }

    #[test]
    fn its_own_voice_is_not_taken_for_the_user() {
        let said = "Here it is. Taji's channel is open on YouTube.";
        for heard in ["here", "Here it is", "here it is Taji channel is open", "channel is open on YouTube.", "is open on you tube"] {
            assert_eq!(whose(said, heard), Heard::Itself, "{heard}");
        }
        for heard in ["play the newest video", "no go to the other tab", "open YouTube settings and mute it"] {
            assert_eq!(whose(said, heard), Heard::User, "{heard}");
        }
        assert_eq!(whose(said, "no"), Heard::Unclear);
        assert_eq!(whose(said, "..."), Heard::Unclear);
    }

    #[test]
    fn an_answer_to_a_spoken_question_keeps_the_users_words() {
        let said = "The mail is ready. Shall I send it?";
        assert_eq!(without_own_voice(said, "Shall I send it? Yes, send it now"), "Yes, send it now");
        assert_eq!(without_own_voice(said, "not yet please"), "not yet please");
        assert_eq!(without_own_voice(said, "shall I send it"), "shall I send it");
        assert_eq!(without_own_voice(said, ""), "");
    }
}
