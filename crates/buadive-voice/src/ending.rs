//! Whether the words so far sound finished. One fixed silence is too long after "go home" and too
//! short after "drag football to".

/// Silence after a finished command, in frames of 32 ms.
pub(crate) const QUICK_FRAMES: usize = 13;
/// Silence after which the last words are written out, so that they can be judged.
pub(crate) const CATCH_UP_FRAMES: usize = 6;
/// Extra silence for a sentence that stops in the middle.
pub(crate) const PATIENT_FRAMES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ending {
    Finished,
    Unfinished,
    /// Nothing is known, so the usual silence applies.
    Unclear,
}

const LEADS_ON: [&str; 40] = [
    "a", "an", "the", "to", "and", "or", "my", "your", "of", "in", "on", "for", "with", "from", "at", "is", "are",
    "then", "uh", "um", "so", "but", "because", "that", "which", "into", "by", "as", "if", "when", "about", "like",
    "can", "could", "whose", "called", "named", "his", "her", "their",
];
const FILLERS: [&str; 16] = [
    "uh", "um", "hey", "okay", "ok", "so", "and", "then", "now", "please", "just", "can", "could", "would", "you", "yeah",
];
/// Commands that are complete with a name after them.
const SHORT: [&str; 14] = [
    "open", "close", "click", "press", "tap", "go", "show", "play", "pause", "scroll", "switch", "minimize", "maximize", "highlight",
];
const ALONE: [&str; 9] = ["yes", "no", "pause", "continue", "stop", "back", "undo", "enter", "next"];

pub(crate) fn ending(text: &str) -> Ending {
    let low = text.to_lowercase();
    if low.trim_end().ends_with([',', '-', '…']) || low.trim_end().ends_with("...") {
        return Ending::Unfinished;
    }
    let words: Vec<&str> = low
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let Some(last) = words.last() else { return Ending::Unclear };
    if LEADS_ON.contains(last) {
        return Ending::Unfinished;
    }
    if words.len() == 1 {
        return if ALONE.contains(last) { Ending::Finished } else { Ending::Unclear };
    }
    // Only the last sentence counts.
    let start = low.trim_end().trim_end_matches(['.', '!', '?']).rfind(['.', '!', '?']).map_or(0, |at| at + 1);
    let mut rest: Vec<&str> = low[start..]
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    while rest.first().is_some_and(|w| FILLERS.contains(w)) {
        rest.remove(0);
    }
    let Some(verb) = rest.first() else { return Ending::Unclear };
    match *verb {
        "drag" | "move" if !rest.contains(&"to") => Ending::Unfinished,
        "drag" | "move" => Ending::Finished,
        // A long command often goes on, so it gets the usual silence.
        v if SHORT.contains(&v) && (2..=7).contains(&rest.len()) => Ending::Finished,
        _ => Ending::Unclear,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_command_is_finished_and_a_cut_one_is_not() {
        for text in ["Go home.", "Uh, go home.", "Can you open Spotify?", "Thanks. Show me the create button.",
            "Drag playing football to Sunday.", "Pause.", "Yes.", "Open Spotify please"] {
            assert_eq!(ending(text), Ending::Finished, "{text}");
        }
        for text in ["Drag playing football", "Drag playing football to", "Open the", "Go to my", "Open Spotify and",
            "Write a message to Sam that", "Open Spotify,"] {
            assert_eq!(ending(text), Ending::Unfinished, "{text}");
        }
        for text in ["", "Open", "I think it works", "Write that the meeting moved",
            "Open YouTube find the newest video about phones"] {
            assert_eq!(ending(text), Ending::Unclear, "{text}");
        }
    }
}
