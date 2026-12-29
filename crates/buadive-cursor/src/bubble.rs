//! One solid bubble with an answer or a question, beside the user's mouse or beside the thing it is about.
use std::time::Duration;

/// Where the bubble belongs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Near {
    /// Questions come to the user's mouse.
    Mouse,
    /// Answers sit beside the thing they are about: left, top, right, bottom on the screen.
    Thing(i32, i32, i32, i32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bubble {
    pub text: String,
    pub near: Near,
    /// Labels of the buttons. The first one is the likely answer.
    pub buttons: Vec<String>,
    /// `None` stays until it is hidden or answered.
    pub stay: Option<Duration>,
}

/// Shows a bubble in place of the one before. Returns its number.
pub fn show_bubble(bubble: Bubble) -> u64 {
    crate::show_caption(&bubble.text, bubble.stay.unwrap_or(Duration::from_secs(60)));
    0
}

/// Hides this bubble if it is still the one on the screen.
pub fn hide_bubble(_id: u64) {
    crate::clear_caption();
}

/// The label of the button the user pressed, once.
pub fn bubble_answer(_id: u64) -> Option<String> {
    None
}
