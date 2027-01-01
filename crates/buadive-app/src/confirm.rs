//! The yes or no before something is sent, paid or deleted: a bubble beside the button that will be
//! pressed, or at the mouse. Our own clicks and keys cannot answer it (see `show_guarded_bubble`). The user
//! presses a button or says yes or no. Esc and "Stop" mean no.

use buadive_agent::ask::Ask;
use buadive_core::SteeringHub;
use buadive_voice::VoiceEngine;
use std::time::{Duration, Instant};

const FULL_CONTROL: &str = "Stop asking";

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
    "nein", "nicht", "abbrechen",
];

fn is_refusal(word: &str) -> bool {
    matches!(
        word,
        "no" | "nope" | "nah" | "deny" | "denied" | "cancel" | "stop" | "abort" | "reject" | "don't"
            // German, because "Okay, nein" would otherwise count as "okay"
            | "nein" | "nicht" | "abbrechen"
    )
}

/// Classifies a live spoken phrase heard while the confirmation card is active.
#[allow(dead_code)]
pub fn classify_voice_approval(transcript: &str) -> Option<ConfirmOutcome> {
    // Before the English words, because "Okay, jangan" is a refusal. Each language knows its own.
    let answer = buadive_core::indonesian::answer(transcript)
        .or_else(|| buadive_core::romanian::answer(transcript))
        .or_else(|| buadive_core::french::answer(transcript))
        .or_else(|| buadive_core::chinese::answer(transcript))
        .or_else(|| buadive_core::bengali::answer(transcript))
        .or_else(|| buadive_core::turkish::answer(transcript));
    match answer {
        Some(false) => return Some(ConfirmOutcome::Denied),
        // A long sentence that only begins like a yes is no yes.
        Some(true) if !buadive_voice::is_talk(transcript) => return Some(ConfirmOutcome::Approved),
        _ => {}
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

    // Words left once the bypass phrases are taken out. "Don't ask again" is a bypass phrase,
    // but the "don't" in "No, don't bypass" is a refusal.
    let mut rest = clean.clone();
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
        rest = rest.replace(phrase, " ");
    }
    if rest != clean {
        let refused = rest.split_whitespace().any(|t| is_refusal(t) || matches!(t, "not" | "never" | "dont"));
        return Some(if refused { ConfirmOutcome::Denied } else { ConfirmOutcome::BypassAll });
    }

    let tokens: Vec<&str> = clean.split_whitespace().collect();
    let has_deny = tokens.iter().any(|t| is_refusal(t)) || clean.contains("do not")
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
#[cfg_attr(target_os = "macos", allow(dead_code))]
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

/// The transcript grows while the person is still speaking, so "Da" may be the start of "Dar nu trimite".
/// A refusal counts at once. An approval counts once the words have stayed the same for a moment.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Default)]
struct SpokenAnswer {
    words: String,
    since: Option<Instant>,
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl SpokenAnswer {
    /// Longer than the gap between two live updates on a laptop CPU.
    const SETTLED: Duration = Duration::from_millis(900);

    fn update(&mut self, heard: &str, ask: &Ask, now: Instant) -> Option<ConfirmOutcome> {
        // The final transcript often differs only in punctuation, which must not restart the wait.
        let words: String = heard.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
        if words != self.words {
            self.words = words;
            self.since = Some(now);
        }
        let outcome = spoken(heard, ask)?;
        let settled = self.since.is_some_and(|t| now.duration_since(t) >= Self::SETTLED);
        (!matches!(outcome, ConfirmOutcome::Approved | ConfirmOutcome::BypassAll) || settled).then_some(outcome)
    }
}

/// The buttons, and what a press on each means.
fn choices(ask: &Ask) -> Vec<(String, ConfirmOutcome)> {
    // The first label comes from the screen, so it may not look like one of the others.
    let clash = ["no", "stop asking"].iter().any(|l| ask.yes.trim().eq_ignore_ascii_case(l));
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

/// Return means "No", so a key pressed as the dialog appears cannot approve anything.
#[cfg(target_os = "macos")]
fn confirm_script(ask: &Ask, labels: &[String]) -> String {
    let text = |t: &str| t.replace("**", "").replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let buttons = labels.iter().rev().map(|l| format!("\"{}\"", text(l))).collect::<Vec<_>>().join(", ");
    format!(
        "button returned of (display dialog \"{}\" with title \"Doable\" buttons {{{buttons}}} default button \"No\" cancel button \"No\")",
        text(&ask.question)
    )
}

#[cfg(target_os = "macos")]
pub fn request_human_confirmation_live(ask: &Ask, voice: Option<VoiceEngine>, _hub: Option<SteeringHub>) -> ConfirmOutcome {
    let _listening = voice.map(Listening::start);
    let choices = choices(ask);
    let labels: Vec<String> = choices.iter().map(|c| c.0.clone()).collect();
    match std::process::Command::new("/usr/bin/osascript").args(["-e", &confirm_script(ask, &labels)]).output() {
        Ok(o) if o.status.success() => {
            let pressed = String::from_utf8_lossy(&o.stdout);
            choices.iter().find(|c| c.0.replace("**", "") == pressed.trim()).map_or(ConfirmOutcome::Denied, |c| c.1)
        }
        _ => ConfirmOutcome::Denied,
    }
}

/// Lets our own clicks and keys through again once the dialog is gone.
#[cfg(target_os = "linux")]
struct Guarded;

#[cfg(target_os = "linux")]
impl Drop for Guarded {
    fn drop(&mut self) {
        buadive_cursor::set_confirm_dialog_hwnd(0);
    }
}

#[cfg(target_os = "linux")]
pub fn request_human_confirmation_live(ask: &Ask, voice: Option<VoiceEngine>, hub: Option<SteeringHub>) -> ConfirmOutcome {
    use std::{io::Write, process::Stdio};
    let listening = voice.map(Listening::start);
    let choices = choices(ask);
    // Every button has its own number. "No" is the default, and everything else counts as "No" too.
    let buttons: String = choices.iter().enumerate().rev()
        .map(|(i, c)| format!("dialog.add_button({:?}, {})\n", c.0, 20 + i))
        .collect();
    let script = format!(
        r#"
import gi, sys
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
dialog = Gtk.MessageDialog(message_type=Gtk.MessageType.QUESTION, text="Doable")
dialog.set_title("Doable")
dialog.format_secondary_text(sys.stdin.read())
{buttons}dialog.set_default_response(21)
dialog.set_keep_above(True)
answer = dialog.run()
sys.exit(answer if answer in (20, 21, 22) else 21)
"#
    );
    let _guard = Guarded;
    buadive_cursor::set_confirm_dialog_hwnd(-1);
    let request = || -> anyhow::Result<ConfirmOutcome> {
        let mut child = buadive_core::linux::python(&script).stdin(Stdio::piped()).spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(ask.question.replace("**", "").as_bytes())?;
        }
        let mut answer = SpokenAnswer::default();
        loop {
            let said = if hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                Some(ConfirmOutcome::Denied)
            } else {
                listening.as_ref().and_then(|(l, _)| answer.update(&l.0.confirm_transcript(), ask, Instant::now()))
            };
            if let Some(said) = said {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(said);
            }
            if let Some(status) = child.try_wait()? {
                let pressed = status.code().and_then(|code| usize::try_from(code - 20).ok());
                return Ok(pressed.and_then(|i| choices.get(i)).map_or(ConfirmOutcome::Denied, |c| c.1));
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    request().unwrap_or(ConfirmOutcome::Denied)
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
    let mut said = SpokenAnswer::default();
    loop {
        if !bubble_open(id) {
            // Closed with Esc, or it could not be shown.
            let pressed = bubble_answer(id);
            return choices.iter().find(|c| Some(&c.0) == pressed.as_ref()).map_or(ConfirmOutcome::Denied, |c| c.1);
        }
        let answer = if hub.as_ref().is_some_and(|h| h.is_cancelled()) {
            Some(ConfirmOutcome::Denied)
        } else {
            listening.as_ref().and_then(|(l, _)| said.update(&l.0.confirm_transcript(), ask, Instant::now()))
        };
        if let Some(answer) = answer {
            hide_bubble(id);
            return answer;
        }
        std::thread::sleep(Duration::from_millis(25));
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
        assert_eq!(labels(&ask("Send", false)), ["Send", "No", "Stop asking"]);
        assert_eq!(labels(&ask("Pay now", true)), ["Pay now", "No"]);
        assert_eq!(labels(&ask("stop asking", false))[0], "Yes");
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

    #[test]
    fn french_refusals_win_and_only_a_clear_yes_approves() {
        for no in ["Non", "Non merci", "OK, non", "Oui mais n'envoie pas", "N'envoie pas", "Annule", "Arrête", "Attends", "Surtout pas"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        for yes in ["Oui", "Oui, s'il te plaît", "Oui, envoie-le", "D'accord", "Vas-y", "C'est bon", "Pas de problème"] {
            assert_eq!(classify_voice_approval(yes), Some(ConfirmOutcome::Approved), "{yes}");
        }
        for unclear in ["Oui mais ça fait quoi ?", "Envoie un message", "C'est quoi ça"] {
            assert_eq!(classify_voice_approval(unclear), None, "{unclear}");
        }
    }

    #[test]
    fn chinese_refusals_win_and_only_a_clear_yes_approves() {
        for no in ["不要", "取消", "拒绝", "好的，别发", "不行", "算了", "停下", "不"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        for yes in ["允许", "好的", "可以", "同意", "好的，允许", "确认", "没问题"] {
            assert_eq!(classify_voice_approval(yes), Some(ConfirmOutcome::Approved), "{yes}");
        }
        for unclear in ["可以吗？", "好不好", "这是什么", "帮我发一条消息"] {
            assert_eq!(classify_voice_approval(unclear), None, "{unclear}");
        }
    }

    #[test]
    fn a_refusal_wins_over_a_bypass_phrase() {
        for no in [
            "No, don't bypass", "Don't bypass all", "Do not bypass permissions", "Never bypass", "Bypass? No!",
            "Don't always allow", "No, don’t always allow it", "Don't stop asking",
        ] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        // These contain "stop" or "don't" themselves, which is not a refusal.
        for bypass in [
            "Stop asking", "Don't ask again", "Do not ask again", "Yes, don't ask again",
            "Always allow, don't ask again", "Bypass all and stop asking",
        ] {
            assert_eq!(classify_voice_approval(bypass), Some(ConfirmOutcome::BypassAll), "{bypass}");
        }
    }

    #[test]
    fn german_refusals_win_over_an_english_yes() {
        for no in ["Nein", "Okay, nein", "Nein, ok", "Nicht senden, okay", "Abbrechen", "Nein, bypass all"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
    }

    #[test]
    fn romanian_refusals_win_and_only_a_clear_yes_approves() {
        for no in [
            "Nu", "Nu, mersi", "Okay, nu", "Da, nu trimite", "Anulează", "Oprește", "Nu mă mai întreba",
            // How Parakeet Ultra writes a lone "Nu", "Stai" or "Oprește".
            "No.", "Non.", "Ну.", "Стай.", "Стоп.", "Obrešte.",
        ] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        for yes in ["Da", "Да.", "Da, te rog", "Da, trimite-l", "Sigur", "De acord"] {
            assert_eq!(classify_voice_approval(yes), Some(ConfirmOutcome::Approved), "{yes}");
        }
        for unclear in ["Da ce face asta?", "Trimite un mesaj", "Ce este asta"] {
            assert_eq!(classify_voice_approval(unclear), None, "{unclear}");
        }
    }

    #[test]
    fn a_spoken_yes_waits_for_the_rest_of_the_sentence() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        let mut answer = SpokenAnswer::default();
        assert_eq!(answer.update("", &ask("Send", false), at(0)), None);
        assert_eq!(answer.update("Да", &ask("Send", false), at(500)), None);
        assert_eq!(answer.update("Dar nu", &ask("Send", false), at(950)), Some(ConfirmOutcome::Denied), "a refusal counts at once");

        let mut answer = SpokenAnswer::default();
        assert_eq!(answer.update("Da", &ask("Send", false), at(500)), None);
        assert_eq!(answer.update("Da ce face", &ask("Send", false), at(950)), None);
        assert_eq!(answer.update("Da ce face", &ask("Send", false), at(5_000)), None, "a question is not an approval");

        let mut answer = SpokenAnswer::default();
        assert_eq!(answer.update("Da", &ask("Send", false), at(500)), None);
        assert_eq!(answer.update("Da.", &ask("Send", false), at(1_300)), None);
        assert_eq!(answer.update("Da.", &ask("Send", false), at(1_400)), Some(ConfirmOutcome::Approved), "punctuation does not restart the wait");

        let mut answer = SpokenAnswer::default();
        assert_eq!(answer.update("always allow", &ask("Send", false), at(0)), None);
        assert_eq!(answer.update("always allow", &ask("Send", false), at(900)), Some(ConfirmOutcome::BypassAll));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn return_denies_in_the_mac_dialog() {
        let ask = Ask { question: "Press \"Delete\"?".into(), ..ask("Delete", true) };
        let script = confirm_script(&ask, &["Delete".into(), "No".into()]);
        assert!(script.contains(r#"default button "No""#), "{script}");
        assert!(script.contains(r#"Press \"Delete\""#), "{script}");
    }
}
