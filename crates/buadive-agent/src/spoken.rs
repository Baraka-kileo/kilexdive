//! Speaking part after part, and knowing which part is spoken now.
//! Stand-in until buadive_voice has `say_part`, `spoken_part` and `part_ended` itself: this gives the same
//! answers from `speak` and `is_speaking`, with a small gap between two parts.
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A voice that has not begun by then will not come.
const BEGINS: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Parts {
    waiting: VecDeque<(u64, String)>,
    /// The part of now, when it was asked for, and whether the voice was heard.
    now: Option<(u64, Instant, bool)>,
}

impl Parts {
    /// Goes on to the next part once the voice is done. Returns what to say.
    fn step(&mut self, speaking: bool, at: Instant) -> Option<String> {
        if let Some((_, asked, began)) = &mut self.now {
            *began |= speaking;
            if speaking || !*began && at.duration_since(*asked) < BEGINS {
                return None;
            }
            self.now = None;
        }
        let (id, text) = self.waiting.pop_front()?;
        self.now = Some((id, at, false));
        Some(text)
    }

    fn knows(&self, id: u64) -> bool {
        self.now.is_some_and(|n| n.0 == id) || self.waiting.iter().any(|w| w.0 == id)
    }
}

static PARTS: Mutex<Parts> = Mutex::new(Parts { waiting: VecDeque::new(), now: None });

fn step(parts: &mut Parts) {
    if let Some(text) = parts.step(buadive_voice::is_speaking(), Instant::now()) {
        buadive_voice::speak(&text);
    }
}

/// Says this after the parts that wait already.
pub(crate) fn say_part(id: u64, text: &str) {
    let mut parts = PARTS.lock();
    parts.waiting.push_back((id, text.to_owned()));
    step(&mut parts);
}

pub(crate) fn spoken_part() -> Option<u64> {
    let mut parts = PARTS.lock();
    step(&mut parts);
    parts.now.map(|n| n.0)
}

pub(crate) fn part_ended(id: u64) -> bool {
    let mut parts = PARTS.lock();
    step(&mut parts);
    !parts.knows(id)
}

/// Silence, also for the parts that wait.
pub(crate) fn stop() {
    *PARTS.lock() = Parts::default();
    buadive_voice::stop_speaking();
}

#[test]
fn parts_are_spoken_one_after_another() {
    let (start, ms) = (Instant::now(), Duration::from_millis);
    let mut parts = Parts::default();
    parts.waiting.extend([(1, "one".into()), (2, "two".into()), (3, "three".into())]);
    assert_eq!(parts.step(false, start).as_deref(), Some("one"));
    assert_eq!(parts.step(false, start + ms(300)), None, "the voice is about to begin");
    assert_eq!(parts.step(true, start + ms(400)), None);
    assert_eq!(parts.step(false, start + ms(2000)).as_deref(), Some("two"));
    assert!(!parts.knows(1) && parts.knows(2) && parts.knows(3));
    // No sound at all: it still goes on.
    assert_eq!(parts.step(false, start + ms(2100)), None);
    assert_eq!(parts.step(false, start + ms(3600)).as_deref(), Some("three"));
    assert_eq!(parts.step(false, start + ms(5200)), None);
    assert!(!parts.knows(3));
}
