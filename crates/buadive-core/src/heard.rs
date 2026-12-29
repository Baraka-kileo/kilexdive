//! Tells a listener what the microphone hears while it hears it, so that "this" can be tied to the place
//! the mouse was at. Without a listener it costs nothing.
use parking_lot::Mutex;
use std::sync::OnceLock;

pub enum Heard<'a> {
    /// Somebody began to speak. Holds the number of the utterance.
    Begin(u64),
    /// Some milliseconds passed and the utterance goes on. Says whether there was a voice in them.
    Tick(bool),
    /// All words of the utterance so far.
    Words(&'a str),
}

static LISTENER: OnceLock<fn(Heard<'_>)> = OnceLock::new();

pub fn on_heard(listener: fn(Heard<'_>)) {
    let _ = LISTENER.set(listener);
}

pub fn heard(what: Heard<'_>) {
    if let Some(listener) = LISTENER.get() {
        listener(what);
    }
}

static WATCHING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static WATCHING_CHANGED: OnceLock<fn()> = OnceLock::new();

/// The names of what is watched until it is finished. The notch shows a small loader for them.
pub fn watching() -> Vec<String> {
    WATCHING.lock().clone()
}

pub fn set_watching(names: Vec<String>) {
    let before = std::mem::replace(&mut *WATCHING.lock(), names.clone());
    if before != names && let Some(changed) = WATCHING_CHANGED.get() {
        changed();
    }
}

pub fn on_watching_changed(changed: fn()) {
    let _ = WATCHING_CHANGED.set(changed);
}
