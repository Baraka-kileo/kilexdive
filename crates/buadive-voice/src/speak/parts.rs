//! Tells others which part of an explanation is heard now, so that marks on the screen come and go with
//! the voice.
use super::{Flow, HUB, Piece, TURN, new_turn, send};
use buadive_core::SteeringHub;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Answers are spoken. Otherwise a part lasts as long as it takes to read.
pub(super) static ON: AtomicBool = AtomicBool::new(false);
static PARTS: Mutex<Parts> = Mutex::new(Parts { of: None, aloud: false, spoken: None, waiting: Vec::new(), silent: Vec::new() });

struct Parts {
    /// The turn, and the cancels until then. Anything newer ends all parts.
    of: Option<(u64, Option<u64>)>,
    aloud: bool,
    spoken: Option<u64>,
    /// Not finished yet.
    waiting: Vec<u64>,
    /// Without a voice: when each one begins and ends.
    silent: Vec<(u64, Instant, Instant)>,
}

fn cancels() -> Option<u64> {
    HUB.lock().as_ref().map(SteeringHub::cancel_epoch)
}

impl Parts {
    /// Leaves out everything that is over.
    fn fresh(&mut self) -> &mut Self {
        if self.of.is_some_and(|of| of != (TURN.load(Ordering::SeqCst), cancels())) {
            *self = Self { of: None, aloud: false, spoken: None, waiting: Vec::new(), silent: Vec::new() };
        }
        if !self.aloud {
            let now = Instant::now();
            self.silent.retain(|(_, _, end)| *end > now);
            self.spoken = self.silent.iter().find(|(_, start, _)| *start <= now).map(|(id, ..)| *id);
            self.waiting = self.silent.iter().map(|(id, ..)| *id).collect();
        }
        self
    }
}

pub(super) fn reading_time(text: &str) -> Duration {
    Duration::from_millis(900 + 300 * text.split_whitespace().count() as u64)
}

/// Says one part of an explanation after the parts before it, without a gap. Give the next ones early: a
/// part that is handed over only when the last one ended has to be made first. The user's words, Esc and
/// Stop end all of them at once.
pub fn say_part(id: u64, text: &str) {
    let on = ON.load(Ordering::SeqCst);
    let mut parts = PARTS.lock();
    if parts.fresh().waiting.is_empty() || parts.aloud != on {
        let turn = if on { new_turn() } else { TURN.load(Ordering::SeqCst) };
        *parts = Parts { of: Some((turn, cancels())), aloud: on, spoken: None, waiting: Vec::new(), silent: Vec::new() };
    }
    if !on {
        let start = parts.silent.last().map_or_else(Instant::now, |(.., end)| *end);
        parts.silent.push((id, start, start + reading_time(text)));
        return;
    }
    parts.waiting.push(id);
    let Some((turn, _)) = parts.of else { return };
    drop(parts);
    let pieces = Flow::whole_part(text);
    let quiet = pieces.is_empty().then(|| Piece::Quiet(reading_time(text)));
    send(turn, [Piece::PartStart(id)].into_iter().chain(pieces.into_iter().map(Piece::Words)).chain(quiet)
        .chain([Piece::PartEnd(id), Piece::End]));
}

/// The part that is heard now. `None` between parts and when nothing is said.
pub fn spoken_part() -> Option<u64> {
    PARTS.lock().fresh().spoken
}

/// Also true after a stop, and for a part that nobody gave to `say_part`.
pub fn part_ended(id: u64) -> bool {
    !PARTS.lock().fresh().waiting.contains(&id)
}

/// The turn in which parts are still being said. An answer follows them instead of cutting them off.
pub(super) fn turn() -> Option<u64> {
    let mut parts = PARTS.lock();
    let now = parts.fresh();
    now.of.filter(|_| now.aloud && !now.waiting.is_empty()).map(|(turn, _)| turn)
}

pub(super) fn heard(turn: u64, id: u64, begins: bool) {
    let mut parts = PARTS.lock();
    if parts.of.is_none_or(|(of, _)| of != turn) {
        return;
    }
    if begins {
        parts.spoken = Some(id);
    } else {
        if let Some(at) = parts.waiting.iter().position(|w| *w == id) {
            parts.waiting.remove(at);
        }
        if parts.spoken == Some(id) {
            parts.spoken = None;
        }
    }
}

#[cfg(test)]
pub(super) fn pretend(turn: u64, ids: &[u64]) {
    *PARTS.lock() = Parts { of: Some((turn, cancels())), aloud: true, spoken: None, waiting: ids.to_vec(), silent: Vec::new() };
}
