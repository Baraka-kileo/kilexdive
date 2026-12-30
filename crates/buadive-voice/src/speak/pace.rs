//! Knows how fast this computer makes the natural voice right now, so that a sentence only begins when it
//! can be said without a gap.
use super::speaking_rate;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// Every piece costs as much as this many seconds of sound on top of its own. Measured on a laptop, idle
/// and with all cores busy.
const EXTRA: f32 = 1.2;
/// Work for a second of sound before anything was measured: a laptop with nothing else to do.
const USUAL: f32 = 0.25;
/// How often the sound is refined. Less on a busy computer: the same voice, only a little rougher.
const STEPS: usize = 6;
/// The computer may have more time again after this long.
const FORGET: Duration = Duration::from_secs(60);
/// A comma may last this much longer without being noticed.
pub(super) const UNHEARD: f32 = 0.1;
/// A sentence that is ready waits at most this long for the rest of it.
pub(super) const LATE: Duration = Duration::from_millis(1200);

static WORK: Mutex<Option<(f32, Instant)>> = Mutex::new(None);

/// The natural voice needed `took` seconds for `long` seconds of sound, refined `steps` times.
pub(super) fn learn(took: f32, long: f32, steps: usize) {
    let now = took / (long + EXTRA) / share(steps);
    let mut work = WORK.lock();
    let before = work.filter(|(_, at)| at.elapsed() < FORGET).map_or(now, |(before, _)| before);
    *work = Some(((before + now) / 2., Instant::now()));
}

fn work() -> f32 {
    WORK.lock().filter(|(_, at)| at.elapsed() < FORGET).map_or(USUAL, |(work, _)| work)
}

#[cfg(test)]
pub(super) fn forget() {
    *WORK.lock() = None;
}

/// How often to refine the next piece, so that it comes in time.
pub(super) fn steps() -> usize {
    match work() {
        w if w < 0.35 => STEPS,
        w if w < 0.5 => 4,
        _ => 3,
    }
}

/// The part of the usual work that is left with so many steps. The words cost the same every time.
pub(super) fn share(steps: usize) -> f32 {
    0.15 + 0.85 * steps as f32 / STEPS as f32
}

/// About how many seconds a text sounds.
pub(super) fn length(text: &str) -> f32 {
    0.3 + text.chars().count() as f32 * 0.076 / speaking_rate()
}

/// Seconds to make that much sound, a little more than expected.
pub(super) fn cost(long: f32) -> f32 {
    work() * share(steps()) * (long + EXTRA) * 1.15
}

/// How many seconds a sentence would fall silent if it began now. `left` is what still plays before it. For
/// each piece: how long it sounds, and the time until it is made once those before it are.
pub(super) fn lacking(left: f32, pieces: impl IntoIterator<Item = (f32, f32)>) -> f32 {
    let (mut heard, mut made, mut lacks) = (left, 0f32, 0f32);
    for (long, cost) in pieces {
        made += cost;
        lacks = lacks.max(made - heard);
        heard += long;
    }
    lacks
}

#[test]
fn what_is_missing_is_known_before_the_sentence_begins() {
    // Everything is there already, or comes in time.
    assert_eq!(lacking(0., [(1., 0.), (3., 0.)]), 0.);
    assert_eq!(lacking(0., [(1.2, 0.), (3., 1.), (3., 1.)]), 0.);
    // The second piece comes 1.8 s late, unless something still plays before the sentence.
    assert!((lacking(0., [(1.2, 0.), (3., 3.)]) - 1.8).abs() < 1e-5);
    assert_eq!(lacking(2., [(1.2, 0.), (3., 3.)]), 0.);
    // Each piece in time for the one before it, but more and more late.
    assert!((lacking(0., [(2., 0.), (2., 2.5), (2., 2.5)]) - 1.).abs() < 1e-5);
}
