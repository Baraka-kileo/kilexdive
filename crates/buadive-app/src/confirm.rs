//! The yes or no before something is sent, paid or deleted: a bubble beside the button that will be
//! pressed, or at the mouse. Our own clicks and keys cannot answer it (see `show_guarded_bubble`). The user
//! presses a button or says yes or no. Esc and "Stop" mean no.

use buadive_agent::ask::Ask;
use buadive_core::SteeringHub;
use buadive_voice::VoiceEngine;

const FULL_CONTROL: &str = "Full control";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Approved,
    Denied,
    /// Approves this action AND switches full control on (`confirm_dialog_enabled = false`).
    BypassAll,
    /// The user went on talking about the job instead of answering.
    Talking,
}

const ANSWER_STARTS: &[&str] = &[
    "yes", "yeah", "yep", "yup", "allow", "approve", "approved", "confirm", "confirmed", "okay", "ok", "sure", "continue",
    "go", "do", "send", "post", "submit", "no", "nope", "nah", "deny", "denied", "cancel", "stop", "abort", "reject",
    "don't", "never", "nevermind", "bypass", "always",
];

/// Classifies a live spoken phrase heard while the confirmation card is active.
#[allow(dead_code)]
pub fn classify_voice_approval(transcript: &str) -> Option<ConfirmOutcome> {
    // Before the English words, because "Okay, jangan" is a refusal.
    if let Some(approved) = buadive_core::indonesian::answer(transcript) {
        return Some(if approved { ConfirmOutcome::Approved } else { ConfirmOutcome::Denied });
    }
    let norm: String = transcript
        .to_ascii_lowercase()
        .replace('’', "'")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '\'' || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let clean = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() || buadive_voice::is_talk(&clean) {
        return None;
    }
    // "My number is ... no ..." is not an answer. An answer starts with one.
    let first = clean.split(' ').find(|w| !matches!(*w, "um" | "uh" | "oh" | "well" | "please" | "i" | "said"));
    if !first.is_some_and(|w| ANSWER_STARTS.contains(&w)) {
        return None;
    }

    for phrase in [
        "bypass all",
        "always allow",
        "bypass permissions",
        "bypass action",
        "bypass",
        "stop asking",
        "don't ask again",
        "do not ask again",
    ] {
        if clean == phrase || clean.contains(phrase) {
            return Some(ConfirmOutcome::BypassAll);
        }
    }

    let tokens: Vec<&str> = clean.split_whitespace().collect();
    let has_deny = tokens.iter().any(|t| {
        matches!(
            *t,
            "no" | "nope" | "nah" | "deny" | "denied" | "cancel" | "stop" | "abort" | "reject" | "don't"
        )
    }) || clean.contains("do not")
        || clean.contains("never mind")
        || clean.contains("nevermind");
    if has_deny {
        return Some(ConfirmOutcome::Denied);
    }

    let has_allow = tokens.iter().any(|t| {
        matches!(
            *t,
            "yes" | "yeah" | "yep" | "yup" | "allow" | "approve" | "approved" | "confirm" | "confirmed" | "okay" | "ok" | "sure" | "continue"
        )
    }) || clean.contains("go ahead")
        || clean.contains("do it")
        || clean.contains("send it")
        || clean.contains("post it")
        || clean.contains("submit it");
    if has_allow {
        return Some(ConfirmOutcome::Approved);
    }
    None
}

/// What the words heard so far mean for this question.
#[cfg_attr(not(windows), allow(dead_code))]
fn spoken(heard: &str, ask: &Ask) -> Option<ConfirmOutcome> {
    let said = heard.trim().trim_end_matches(['.', '!']);
    if !said.is_empty() && said.eq_ignore_ascii_case(&ask.yes) {
        return Some(ConfirmOutcome::Approved);
    }
    match classify_voice_approval(heard) {
        // Paying and deleting are always asked, so this is no answer to them.
        Some(ConfirmOutcome::BypassAll) if ask.always => None,
        None if buadive_voice::is_talk(heard) => Some(ConfirmOutcome::Talking),
        answer => answer,
    }
}

/// The buttons, and what a press on each means.
#[cfg_attr(not(windows), allow(dead_code))]
fn choices(ask: &Ask) -> Vec<(String, ConfirmOutcome)> {
    // The first label comes from the screen, so it may not look like one of the others.
    let clash = ["no", "full control"].iter().any(|l| ask.yes.trim().eq_ignore_ascii_case(l));
    let yes = if clash || ask.yes.trim().is_empty() { "Yes".to_string() } else { ask.yes.clone() };
    let mut list = vec![(yes, ConfirmOutcome::Approved), ("No".into(), ConfirmOutcome::Denied)];
    if !ask.always {
        list.push((FULL_CONTROL.into(), ConfirmOutcome::BypassAll));
    }
    list
}

/// Listens for the answer while it is asked, also when the microphone was off.
struct Listening(VoiceEngine, bool);

impl Listening {
    fn start(voice: VoiceEngine) -> (Self, bool) {
        voice.set_confirm_intercept(true);
        let start = !voice.is_listening() && voice.ui_state().ready;
        if start {
            voice.start_listening();
        }
        let hears = start || voice.is_listening();
        (Self(voice, start), hears)
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.set_confirm_intercept(false);
        if self.1 {
            self.0.stop_listening();
        }
    }
}

/// Asks without voice or a job that can be stopped, for example for another app.
pub fn request_human_confirmation(ask: &Ask) -> ConfirmOutcome {
    request_human_confirmation_live(ask, None, None)
}

#[cfg(not(windows))]
pub fn request_human_confirmation_live(ask: &Ask, voice: Option<VoiceEngine>, _hub: Option<SteeringHub>) -> ConfirmOutcome {
    let _listening = voice.map(Listening::start);
    let text = |t: &str| t.replace("**", "").replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let script = format!(
        "button returned of (display dialog \"{}\" with title \"BUA Dive\" buttons {{\"{FULL_CONTROL}\", \"No\", \"Yes\"}} default button \"Yes\" cancel button \"No\")",
        text(&ask.question)
    );
    match std::process::Command::new("/usr/bin/osascript").args(["-e", &script]).output() {
        Ok(o) if o.status.success() => match String::from_utf8_lossy(&o.stdout).trim() {
            FULL_CONTROL => ConfirmOutcome::BypassAll,
            "Yes" => ConfirmOutcome::Approved,
            _ => ConfirmOutcome::Denied,
        },
        _ => ConfirmOutcome::Denied,
    }
}

/// Waits until the user answers.
#[cfg(windows)]
pub fn request_human_confirmation_live(ask: &Ask, voice: Option<VoiceEngine>, hub: Option<SteeringHub>) -> ConfirmOutcome {
    use buadive_cursor::{bubble_answer, bubble_open, hide_bubble, show_guarded_bubble, Bubble, Near};
    let listening = voice.map(Listening::start);
    let hears = listening.as_ref().is_some_and(|l| l.1);
    let choices = choices(ask);
    let id = show_guarded_bubble(Bubble {
        text: if hears { format!("{}\nSay yes or no.", ask.question) } else { ask.question.clone() },
        near: ask.near.map_or(Near::Mouse, |(l, t, r, b)| Near::Thing(l, t, r, b)),
        buttons: choices.iter().map(|c| c.0.clone()).collect(),
        stay: None,
    });
    loop {
        if !bubble_open(id) {
            // Closed with Esc, or it could not be shown.
            let pressed = bubble_answer(id);
            return choices.iter().find(|c| Some(&c.0) == pressed.as_ref()).map_or(ConfirmOutcome::Denied, |c| c.1);
        }
        let answer = if hub.as_ref().is_some_and(|h| h.is_cancelled()) {
            Some(ConfirmOutcome::Denied)
        } else {
            listening.as_ref().and_then(|(l, _)| spoken(&l.0.confirm_transcript(), ask))
        };
        if let Some(answer) = answer {
            hide_bubble(id);
            return answer;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(yes: &str, always: bool) -> Ask {
        Ask { question: "Send this?".into(), yes: yes.into(), near: None, always }
    }

    #[test]
    fn a_confirm_button_from_the_screen_cannot_pose_as_another_one() {
        let labels = |a: &Ask| choices(a).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(labels(&ask("Send", false)), ["Send", "No", "Full control"]);
        assert_eq!(labels(&ask("Pay now", true)), ["Pay now", "No"]);
        assert_eq!(labels(&ask("full control", false))[0], "Yes");
        assert_eq!(labels(&ask("No", false))[0], "Yes");
    }

    #[test]
    fn a_confirm_answer_can_be_the_words_on_the_button() {
        assert_eq!(spoken("Pay now.", &ask("Pay now", true)), Some(ConfirmOutcome::Approved));
        assert_eq!(spoken("Yes", &ask("Pay now", true)), Some(ConfirmOutcome::Approved));
        assert_eq!(spoken("stop asking", &ask("Pay now", true)), None);
        assert_eq!(spoken("stop asking", &ask("Send", false)), Some(ConfirmOutcome::BypassAll));
        assert_eq!(spoken("", &ask("Send", false)), None);
        assert_eq!(spoken("No, wait", &ask("Send", false)), Some(ConfirmOutcome::Denied));
    }

    #[test]
    fn voice_yes_no_and_bypass_phrases_classify_accurately() {
        for yes in ["Yes", "yeah go ahead", "allow it", "approve", "send it", "okay"] {
            assert_eq!(classify_voice_approval(yes), Some(ConfirmOutcome::Approved), "{yes}");
        }
        for no in ["No", "nope", "cancel", "deny", "stop", "don't do it", "never mind"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        for bypass in ["bypass all", "always allow", "stop asking", "bypass permissions"] {
            assert_eq!(classify_voice_approval(bypass), Some(ConfirmOutcome::BypassAll), "{bypass}");
        }
        assert_eq!(classify_voice_approval("um let me see"), None);
        assert_eq!(classify_voice_approval("my number is no"), None);
        assert_eq!(classify_voice_approval("okay so my number is zero seven five nine"), None);
    }

    #[test]
    fn indonesian_refusals_win_over_an_english_yes() {
        for no in ["Okay, jangan", "Tidak ok", "Jangan confirm", "Jangan"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        assert_eq!(classify_voice_approval("Ya, lanjutkan"), Some(ConfirmOutcome::Approved));
        assert_eq!(classify_voice_approval("Itu apa ya?"), None);
    }
}
