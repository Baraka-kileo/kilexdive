//! Says short results aloud, free and offline: with a voice already on the computer, or with the natural
//! one that the user can download.
//! It never makes anybody wait, starts while the answer is still being written, never reads out more than
//! about two sentences, and goes quiet the moment the user talks, presses Esc or says stop.
use buadive_core::SteeringHub;
use maker::Ask;
use parking_lot::Mutex;
use sound::Sound;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "speak/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "speak/macos.rs"]
mod platform;

mod flow;
mod line;
mod maker;
mod natural;
mod parts;
mod sound;
pub use flow::Flow;
pub use natural::{Engine, NaturalVoice};
pub use parts::{part_ended, say_part, spoken_part};

/// Speakers and rooms are a little late.
const TAIL: Duration = Duration::from_millis(1000);
/// Nothing takes this long. Ends a voice that got stuck.
const LONGEST: Duration = Duration::from_secs(30);
/// The voice waits this long for the words of somebody who seems to talk.
const HELD: Duration = Duration::from_millis(1500);
/// The speakers stay open this long after the last word.
const OPEN: Duration = Duration::from_secs(3);

struct Said {
    text: String,
    /// When the sound ended, or `None` while it is still being spoken.
    ended: Option<Instant>,
}

/// The turn that is being said.
static SPEAKING: AtomicU64 = AtomicU64::new(0);
/// Goes up when earlier speech is no longer wanted.
static TURN: AtomicU64 = AtomicU64::new(0);
/// Somebody seems to talk, so the voice waits.
static HOLD: AtomicBool = AtomicBool::new(false);
/// The turn in which that was a mistake once. It does not wait again then.
static MISHEARD: AtomicU64 = AtomicU64::new(0);
static SAID: Mutex<Option<Said>> = Mutex::new(None);
/// Bits of the speed from Settings.
static RATE: AtomicU32 = AtomicU32::new(1.12f32.to_bits());
static HUB: Mutex<Option<SteeringHub>> = Mutex::new(None);
static NATURAL: Mutex<Option<NaturalSetup>> = Mutex::new(None);
/// The answer that is being written now.
static TELLING: Mutex<Option<Telling>> = Mutex::new(None);

#[derive(Default)]
struct Telling {
    flow: Flow,
    /// 0 until the first piece.
    turn: u64,
    len: usize,
}

/// The downloaded voice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NaturalSetup {
    pub folder: std::path::PathBuf,
    /// "F1" to "F5" or "M1" to "M5". Empty uses the voice that came with the computer.
    pub voice: String,
    /// A file that the speech runtime lies beside.
    pub beside_runtime: std::path::PathBuf,
}

/// Used from the next piece on. `None` when it was not downloaded.
pub fn set_natural_voice(setup: Option<NaturalSetup>) {
    *NATURAL.lock() = setup;
}

/// Loads the voice a little later and makes the samples for Settings, whenever `idle` says that nothing
/// else is going on.
pub fn get_ready_when(idle: impl Fn() -> bool + Send + 'static) {
    maker::set_idle(Box::new(idle));
}

/// `on`: answers are spoken, so the voice should be ready. Costs nothing if it already is.
pub fn get_ready(on: bool) {
    parts::ON.store(on, Ordering::SeqCst);
    maker::ask(Ask::Ready(on));
}

/// Lets a cancel silence the voice, and gets it ready so that the first answer is not late.
pub(crate) fn prepare(on: bool, hub: &SteeringHub) {
    *HUB.lock() = Some(hub.clone());
    if on {
        worker();
    }
}

/// What a turn consists of.
enum Piece {
    Words(String),
    /// One voice of Settings, "" for the one that came with the computer.
    Sample(String),
    /// Nothing that can be said, so only the time to read it.
    Quiet(Duration),
    PartStart(u64),
    PartEnd(u64),
    /// The text changed, so what is not playing yet is not said.
    Forget,
    End,
}

/// What was handed to the player or waits for it, in order.
enum Next {
    Sound(String, Coming),
    Quiet(Duration),
    /// A part begins or ends here.
    Mark(u64, bool),
}

fn new_turn() -> u64 {
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    HOLD.store(false, Ordering::SeqCst);
    SPEAKING.store(turn, Ordering::SeqCst);
    turn
}

fn send(turn: u64, pieces: impl IntoIterator<Item = Piece>) {
    for piece in pieces {
        let _ = worker().send((turn, piece));
    }
}

/// Says a short text and returns at once. A newer text replaces an older one. The caller checks
/// `voice.speak_answers` first.
pub fn speak(text: &str) {
    let pieces = Flow::default().more(text, true).unwrap_or_default();
    if !pieces.is_empty() {
        let turn = parts::turn().unwrap_or_else(new_turn);
        send(turn, pieces.into_iter().map(Piece::Words).chain([Piece::End]));
    }
}

/// Lets the user hear a voice of Settings at the speed of Settings.
pub fn play_sample(voice: &str) {
    send(new_turn(), [Piece::Sample(voice.to_owned()), Piece::End]);
}

/// The answer so far, while it is being written. Says each piece as soon as it is there.
pub fn speak_draft(text: &str) {
    let mut telling = TELLING.lock();
    let now = telling.get_or_insert_with(Telling::default);
    if now.len == text.len() {
        return;
    }
    now.len = text.len();
    now.go_on(text, false);
}

/// The finished answer. Goes on where the draft was, or says it from the beginning.
pub fn speak_reply(text: &str) {
    let telling = TELLING.lock().take();
    match telling {
        Some(mut now) if now.turn != 0 => {
            now.go_on(text, true);
            send(now.turn, [Piece::End]);
        }
        _ => speak(text),
    }
}

/// The answer was withdrawn. The piece that is playing is finished, nothing else is said.
pub fn end_draft() {
    if let Some(now) = TELLING.lock().take()
        && now.turn != 0
    {
        send(now.turn, [Piece::Forget, Piece::End]);
    }
}

impl Telling {
    fn go_on(&mut self, text: &str, whole: bool) {
        if self.turn != 0 && TURN.load(Ordering::SeqCst) != self.turn {
            // The user stopped it.
            return;
        }
        let pieces = self.flow.more(text, whole).unwrap_or_else(|| {
            if self.turn != 0 {
                send(self.turn, [Piece::Forget]);
            }
            self.flow = Flow::default();
            self.flow.more(text, whole).unwrap_or_default()
        });
        if pieces.is_empty() {
            return;
        }
        if self.turn == 0 {
            self.turn = parts::turn().unwrap_or_else(new_turn);
        }
        send(self.turn, pieces.into_iter().map(Piece::Words));
    }
}

/// Used from the next piece on.
pub fn set_speaking_rate(rate: f32) {
    RATE.store(rate.clamp(0.5, 2.).to_bits(), Ordering::Relaxed);
}

fn speaking_rate() -> f32 {
    f32::from_bits(RATE.load(Ordering::Relaxed))
}

pub fn stop_speaking() {
    TURN.fetch_add(1, Ordering::SeqCst);
    HOLD.store(false, Ordering::SeqCst);
}

pub fn is_speaking() -> bool {
    let turn = TURN.load(Ordering::SeqCst);
    turn != 0 && SPEAKING.load(Ordering::SeqCst) == turn
}

/// Somebody seems to talk: silent at once, until their words show what they want.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn hold() {
    if is_speaking() && MISHEARD.load(Ordering::SeqCst) != TURN.load(Ordering::SeqCst) {
        HOLD.store(true, Ordering::SeqCst);
    }
}

/// It was a cough or the app's own voice, so it goes on. After words it was stopped, and stays silent.
pub(crate) fn release() {
    if HOLD.swap(false, Ordering::SeqCst) {
        MISHEARD.store(TURN.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// What the microphone may be hearing from the speakers now.
pub(crate) fn in_the_air() -> Option<String> {
    let said = SAID.lock();
    let said = said.as_ref()?;
    said.ended.is_none_or(|end| end.elapsed() <= TAIL).then(|| said.text.clone())
}

fn now_saying(text: &str) {
    let before = in_the_air().map_or(String::new(), |before| before + " ");
    *SAID.lock() = Some(Said { text: before + text, ended: None });
}

fn silent_now() {
    if let Some(said) = SAID.lock().as_mut() {
        said.ended.get_or_insert_with(Instant::now);
    }
}

type Orders = mpsc::Receiver<(u64, Piece)>;

fn worker() -> &'static mpsc::Sender<(u64, Piece)> {
    static WORKER: OnceLock<mpsc::Sender<(u64, Piece)>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        if let Err(e) = std::thread::Builder::new().name("buadive-speak".into()).spawn(move || run(&rx)) {
            tracing::warn!("Spoken answers could not start: {e}");
        }
        tx
    })
}

/// What plays the sounds. A test has its own.
trait Plays {
    fn begin(&mut self, turn: u64);
    /// Another sound can be handed over, and follows the one that plays now.
    fn has_room(&mut self) -> bool;
    fn play(&mut self, sound: Sound) -> anyhow::Result<()>;
    /// For a voice that makes its own sound.
    fn say(&mut self, text: &str) -> anyhow::Result<()>;
    fn busy(&mut self) -> bool;
    /// Seconds of what it was given that were not heard yet.
    fn left(&mut self) -> f32;
    fn stop(&mut self);
}

/// The sound arrives once. The end without any means that it did not work.
type Coming = mpsc::Receiver<Sound>;

fn run(orders: &Orders) {
    let mut player = line::Player::default();
    let mut make = |turn, piece: &Piece| maker::order(turn, piece);
    let mut next = None;
    loop {
        let order = match next.take() {
            Some(order) => order,
            None if player.is_open() => match orders.recv_timeout(OPEN) {
                Ok(order) => order,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    player.close();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
            None => match orders.recv() {
                Ok(order) => order,
                Err(_) => return,
            },
        };
        if TURN.load(Ordering::SeqCst) == order.0 {
            next = one_turn(order, orders, &mut player, &mut make);
        }
    }
}

/// Makes and plays the pieces of one turn, the next one while the one before plays. Returns an order of
/// a newer turn.
fn one_turn(
    first: (u64, Piece), orders: &Orders, player: &mut impl Plays, make: &mut impl FnMut(u64, &Piece) -> Coming,
) -> Option<(u64, Piece)> {
    let turn = first.0;
    let hub = HUB.lock().clone();
    let epoch = hub.as_ref().map(SteeringHub::cancel_epoch);
    let mut moved = Instant::now();
    let mut held: Option<Instant> = None;
    let mut coming: VecDeque<Next> = VecDeque::new();
    // Seconds handed over in this turn, and where in them parts begin and end.
    let mut given = 0f32;
    let mut marks: VecDeque<(f32, u64, bool)> = VecDeque::new();
    // Silence in place of a sound, and whether a part is being handed over.
    let mut quiet: Option<Instant> = None;
    let mut in_part = false;
    let mut open = true;
    let mut order = Some(first);
    let mut newer = None;
    player.begin(turn);
    loop {
        while let Some((of, piece)) = order.take().or_else(|| orders.try_recv().ok()) {
            if of != turn {
                newer = Some((of, piece));
                break;
            }
            moved = Instant::now();
            match piece {
                Piece::End => open = false,
                // Parts are not the answer that changed.
                Piece::Forget => {
                    let last = coming.iter().rposition(|n| matches!(n, Next::Mark(..))).map_or(0, |i| i + 1);
                    coming.truncate(last);
                }
                Piece::Quiet(time) => coming.push_back(Next::Quiet(time)),
                Piece::PartStart(id) => coming.push_back(Next::Mark(id, true)),
                Piece::PartEnd(id) => coming.push_back(Next::Mark(id, false)),
                Piece::Words(_) | Piece::Sample(_) => {
                    let sound = make(turn, &piece);
                    let text = if let Piece::Words(text) = piece { text } else { maker::SAMPLE.to_owned() };
                    coming.push_back(Next::Sound(text, sound));
                }
            }
        }
        let stopped = TURN.load(Ordering::SeqCst) != turn || platform::escape_down()
            || hub.as_ref().map(SteeringHub::cancel_epoch) != epoch;
        if stopped || newer.is_some() || moved.elapsed() > LONGEST {
            // The rest of this answer is not wanted either.
            let _ = TURN.compare_exchange(turn, turn + 1, Ordering::SeqCst, Ordering::SeqCst);
            break;
        }
        if HOLD.load(Ordering::SeqCst) {
            if held.get_or_insert_with(Instant::now).elapsed() > HELD {
                release();
            }
        } else {
            held = None;
        }
        quiet = quiet.filter(|end| *end > Instant::now());
        let still = quiet.map_or(0., |end| end.saturating_duration_since(Instant::now()).as_secs_f32());
        let heard = given - still.max(player.left());
        while let Some((_, id, begins)) = marks.pop_front_if(|m| m.0 <= heard + 0.005) {
            parts::heard(turn, id, begins);
        }
        let busy = player.busy() || quiet.is_some();
        let next = match coming.front() {
            Some(Next::Mark(id, begins)) => {
                (in_part, _) = (*begins, marks.push_back((given, *id, *begins)));
                true
            }
            Some(Next::Quiet(time)) if !busy => {
                (given, quiet) = (given + time.as_secs_f32(), Some(Instant::now() + *time));
                true
            }
            Some(Next::Sound(text, sound)) if quiet.is_none() && player.has_room() => {
                let played = match sound.try_recv() {
                    Ok(sound) => {
                        let long = sound.samples.len() as f32 / sound.rate.max(1) as f32;
                        Some(player.play(sound).map(|()| long))
                    }
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) if platform::PLAYS_SOUND => Some(Err(anyhow::anyhow!("no sound was made"))),
                    Err(mpsc::TryRecvError::Disconnected) => Some(player.say(text).map(|()| parts::reading_time(text).as_secs_f32())),
                };
                match &played {
                    Some(Ok(long)) => {
                        given += long;
                        now_saying(text);
                    }
                    Some(Err(e)) => {
                        tracing::warn!("Could not say an answer: {e:#}");
                        if in_part {
                            // The marks of this part still need their time.
                            let time = parts::reading_time(text);
                            (given, quiet) = (given + time.as_secs_f32(), Some(Instant::now() + time));
                        }
                    }
                    None => {}
                }
                played.is_some()
            }
            _ => false,
        };
        if next {
            moved = Instant::now();
            coming.pop_front();
            continue;
        }
        if coming.is_empty() && !busy && !open {
            break;
        }
        if !busy {
            silent_now();
        }
        match orders.recv_timeout(Duration::from_millis(10)) {
            Ok(new) => order = Some(new),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
        }
    }
    player.stop();
    silent_now();
    let _ = SPEAKING.compare_exchange(turn, 0, Ordering::SeqCst, Ordering::SeqCst);
    newer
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
        shared >= 3 && shared * 3 >= longest * 2 || longest >= 5 && letters_apart(a, b) * 3 <= longest
    }
}

/// How many letters have to change to make one word of the other.
fn letters_apart(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// The most words of `heard` in one stretch of `said`. An echo is one stretch, while small words of the user
/// are found all over a long answer.
fn together(said: &[String], heard: &[String]) -> usize {
    let span = (heard.len() + heard.len() / 2 + 1).min(said.len());
    if span == 0 {
        return 0;
    }
    said.windows(span).map(|part| in_order(part, heard)).max().unwrap_or(0)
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
    if same * 10 >= heard.len() * 7 || heard.len() >= 4 && together(&said, &heard) * 2 >= heard.len() {
        Heard::Itself
    } else if other >= 2 {
        Heard::User
    } else {
        Heard::Unclear
    }
}

/// Whether a finished sentence is only the app hearing itself. Taken for a request it would be answered aloud,
/// and that answer would be heard again. `rest` is `heard` without the beginning that the app said.
pub(crate) fn is_own_voice(said: &str, heard: &str, rest: &str) -> bool {
    match whose(said, rest) {
        Heard::Itself => true,
        Heard::User => false,
        Heard::Unclear => {
            let (words, spoken) = (plain_words(rest), plain_words(said));
            // "Yes, send it" uses the words of the question.
            let answers = words.first().is_some_and(|w| {
                matches!(w.as_str(), "yes" | "yeah" | "yep" | "no" | "nope" | "ok" | "okay" | "sure" | "ndiyo" | "ndio" | "hapana" | "sawa")
                    && !spoken.contains(w)
            });
            // One wrong word at the end or in the middle of its own sentence.
            !answers && (whose(said, heard) == Heard::Itself || in_order(&spoken, &words) > 0)
        }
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
    fn its_own_voice_is_known_even_when_it_was_misheard() {
        let said = "I opened the settings window and turned on the night light for you.";
        let own = |heard: &str| is_own_voice(said, heard, without_own_voice(said, heard));
        for heard in ["I opened the settings winter and turned on", "opened a sitting window and turn on the nine light",
            "the night light for blue", "settings window", "and turned on the nightlight for you"]
        {
            assert!(own(heard), "{heard}");
        }
        for heard in ["yes", "yes turned on", "open the calculator please", "now find the cheapest bus to Dodoma",
            "for you to know the file is on my desk", "chrome"]
        {
            assert!(!own(heard), "{heard}");
        }
        assert_eq!((letters_apart("sitting", "settings"), letters_apart("", "ab")), (2, 2));
    }

    /// The statics belong to one test at a time.
    static ALONE: Mutex<()> = Mutex::new(());

    /// Plays 40 ms for every sound, and writes down what it was told.
    #[derive(Default)]
    struct Pretend {
        until: Vec<Instant>,
        played: Vec<usize>,
    }

    impl Plays for Pretend {
        fn begin(&mut self, _turn: u64) {}
        fn has_room(&mut self) -> bool {
            self.until.iter().filter(|t| **t > Instant::now()).count() < 2
        }
        fn play(&mut self, sound: Sound) -> anyhow::Result<()> {
            let from = self.until.last().copied().unwrap_or_else(Instant::now).max(Instant::now());
            self.until.push(from + Duration::from_millis(40));
            self.played.push(sound.samples.len() - 1920);
            Ok(())
        }
        fn say(&mut self, _text: &str) -> anyhow::Result<()> {
            Ok(())
        }
        fn left(&mut self) -> f32 {
            self.until.last().map_or(0., |t| t.saturating_duration_since(Instant::now()).as_secs_f32())
        }
        fn busy(&mut self) -> bool {
            self.until.last().is_some_and(|t| *t > Instant::now())
        }
        fn stop(&mut self) {
            self.until.clear();
        }
    }

    /// A sound as long as its text, made after `wait`.
    fn made(wait: u64) -> impl FnMut(u64, &Piece) -> Coming {
        move |_, piece| {
            let (tx, rx) = mpsc::channel();
            if let Piece::Words(text) = piece {
                let samples = vec![0.; 1920 + text.len()];
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(wait));
                    let _ = tx.send(Sound { rate: 48_000, samples });
                });
            }
            rx
        }
    }

    fn words(text: &str) -> Piece {
        Piece::Words(text.into())
    }

    #[test]
    fn pieces_are_played_in_order_and_a_changed_text_is_left_out() {
        let _alone = ALONE.lock();
        let (tx, rx) = mpsc::channel();
        let turn = new_turn();
        for piece in [words("12"), words("123"), Piece::End] {
            tx.send((turn, piece)).unwrap();
        }
        let mut player = Pretend::default();
        assert!(is_speaking());
        assert!(one_turn((turn, words("1")), &rx, &mut player, &mut made(5)).is_none());
        assert!(player.played == [1, 2, 3] && !is_speaking(), "{:?}", player.played);

        let turn = new_turn();
        for piece in [Piece::Forget, words("1234"), Piece::End] {
            tx.send((turn, piece)).unwrap();
        }
        let mut player = Pretend::default();
        one_turn((turn, words("1")), &rx, &mut player, &mut made(5));
        assert_eq!(player.played, [4]);
    }

    #[test]
    fn a_stop_or_a_newer_answer_ends_it_at_once() {
        let _alone = ALONE.lock();
        let (tx, rx) = mpsc::channel();
        let turn = new_turn();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            stop_speaking();
        });
        let since = Instant::now();
        let mut player = Pretend::default();
        // The text never ends, as when an answer is still being written.
        assert!(one_turn((turn, words("1")), &rx, &mut player, &mut made(5)).is_none());
        assert!(since.elapsed() < Duration::from_millis(160), "{:?}", since.elapsed());

        let turn = new_turn();
        let later = new_turn();
        tx.send((later, words("new"))).unwrap();
        let next = one_turn((turn, words("1")), &rx, &mut player, &mut made(5));
        assert!(next.is_some_and(|(turn, _)| turn == later) && is_speaking(), "the new one is still to come");
        stop_speaking();
    }

    #[test]
    fn parts_begin_and_end_with_the_voice() {
        let _alone = ALONE.lock();
        let (tx, rx) = mpsc::channel();
        let turn = new_turn();
        for piece in [
            words("a"), words("b"), Piece::PartEnd(1), Piece::PartStart(2), words("c"), Piece::PartEnd(2), Piece::End,
        ] {
            tx.send((turn, piece)).unwrap();
        }
        parts::pretend(turn, &[1, 2]);
        assert!(!part_ended(1) && !part_ended(2) && spoken_part().is_none());
        let watch = std::thread::spawn(|| {
            let since = Instant::now();
            let mut seen = Vec::new();
            while !part_ended(2) && since.elapsed() < Duration::from_secs(3) {
                let now = spoken_part();
                if now.is_some() && seen.last().is_none_or(|(id, _)| Some(*id) != now) {
                    seen.extend(now.map(|id| (id, part_ended(1))));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            (seen, since.elapsed())
        });
        one_turn((turn, Piece::PartStart(1)), &rx, &mut Pretend::default(), &mut made(5));
        let (seen, took) = watch.join().unwrap();
        assert_eq!(seen, [(1, false), (2, true)]);
        assert!(took >= Duration::from_millis(110) && spoken_part().is_none() && part_ended(1), "{took:?}");
    }

    #[test]
    fn without_a_voice_parts_last_as_long_as_reading_and_stop_ends_them() {
        let _alone = ALONE.lock();
        parts::ON.store(false, Ordering::SeqCst);
        stop_speaking();
        say_part(7, "This is the coil.");
        say_part(8, "");
        assert!(spoken_part() == Some(7) && !part_ended(8) && part_ended(99));
        assert!(!is_speaking());
        std::thread::sleep(parts::reading_time("This is the coil.") + Duration::from_millis(50));
        assert!(part_ended(7) && spoken_part() == Some(8));
        stop_speaking();
        assert!(part_ended(8) && spoken_part().is_none());
    }

    #[test]
    fn a_cough_holds_the_voice_only_once() {
        let _alone = ALONE.lock();
        new_turn();
        hold();
        assert!(HOLD.load(Ordering::SeqCst));
        release();
        hold();
        assert!(!HOLD.load(Ordering::SeqCst), "it would stutter");
        stop_speaking();
        release();
        assert!(!is_speaking());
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
