//! Puts every reply in one place: a question, a short answer or a result with "Undo" in a bubble, a long
//! answer on the card at the side, and "Opened YouTube" only in the notch.
use super::*;
use buadive_cursor::{bubble_answer, bubble_open, fits_bubble, hide_bubble, show_bubble, Bubble, Near};

/// How long "Undo" is offered. By voice it works longer.
const UNDO_TIME: Duration = Duration::from_secs(7);
/// A question with more letters gets its explanation on the card.
const LONG_QUESTION: usize = 320;
/// A question that nobody answers leaves after this time. Its answer can still be spoken.
const WAITING: Duration = Duration::from_secs(180);
/// The most time that a text is read aloud, in case the end is missed.
const ALOUD: Duration = Duration::from_secs(120);

/// What was shown last.
#[derive(Default)]
pub(super) struct Answers {
    /// When the reply that was handled last was published.
    reply: Option<Instant>,
    /// How much of an unfinished answer was looked at, and how much of it is on the card.
    seen: usize,
    drafted: usize,
    /// The bubble with this reply, and whether it has buttons that wait for the user.
    bubble: Option<(u64, bool)>,
    /// When it appeared, and whether the voice is reading it now.
    since: Option<Instant>,
    aloud: bool,
    /// Changes with every "Stop".
    epoch: u64,
}

impl Answers {
    /// The end of the voice still has to be noticed.
    pub(super) fn is_aloud(&self) -> bool {
        self.aloud
    }

    /// The bubble stays while it is read aloud, and goes with the voice.
    fn follow_voice(&mut self) {
        let speaking = buadive_voice::is_speaking();
        if speaking == self.aloud {
            return;
        }
        self.aloud = speaking;
        let Some((id, false)) = self.bubble else { return };
        let shown = self.since.map_or(Duration::ZERO, |at| at.elapsed());
        buadive_cursor::time_bubble(id, if speaking { ALOUD } else { after_voice(shown) });
    }
}

/// What is left for the eyes when the voice ends. A single word is said faster than it is found.
fn after_voice(shown: Duration) -> Duration {
    Duration::from_millis(2500).saturating_sub(shown).max(Duration::from_millis(500))
}

/// Whether this reply is shown on the screen, so that the notch does not say it again.
pub(super) fn belongs_on_screen(live: &LiveStatus) -> bool {
    let text = live.output_text.trim();
    !(buadive_agent::is_receipt(text) || live.output_quiet && compact::one_line(text))
}

/// Shows what is new since the last call.
pub(super) fn update(st: &mut NotchWindowState) {
    let live = st.shared.harness.status();
    take_answer(st);
    let epoch = st.shared.hub.cancel_epoch();
    if epoch != st.answers.epoch {
        st.answers.epoch = epoch;
        st.answers.bubble = None;
        if st.answers.reply.is_some() {
            st.dismissed_output_at = st.answers.reply;
        }
        buadive_cursor::clear_bubbles();
        buadive_cursor::clear_caption();
    }
    st.answers.follow_voice();
    let on = st.shared.config.read().shows_answers_on_screen();
    let now = &mut st.answers;
    let draft = live.draft_text.trim();
    if on && !draft.is_empty() {
        if draft.len() == now.seen {
            return;
        }
        now.seen = draft.len();
        // A short answer is there in a moment, and then appears whole.
        if !buadive_agent::is_receipt(draft) && (now.drafted > 0 || !fits_bubble(draft)) {
            now.drafted = draft.len();
            buadive_cursor::stream_caption(draft);
        }
        return;
    }
    let reply = live.output_updated_at.filter(|_| is_compact_output_visible(&live.output_text, live.output_updated_at, None));
    let new = reply.filter(|_| reply != now.reply);
    if reply == now.reply && now.seen == 0 {
        return;
    }
    let had_card = now.drafted > 0;
    (now.reply, now.seen, now.drafted) = (reply, 0, 0);
    if reply.is_some() && new.is_none() {
        // A draft that ends without a new reply was withdrawn.
        if had_card { buadive_cursor::clear_caption(); }
        return;
    }
    now.bubble = None;
    now.since = new.map(|_| Instant::now());
    // The voice may have begun with the draft. The next look then keeps this bubble as long as it speaks.
    now.aloud = false;
    if new.is_none() {
        // A new request started.
        buadive_cursor::clear_bubbles();
        buadive_cursor::clear_caption();
        return;
    }
    let text = live.output_text.trim();
    let near = live.about.filter(|_| !text.ends_with('?')).map_or(Near::Mouse, |(l, t, r, b)| Near::Thing(l, t, r, b));
    let with_buttons = |text: String, near, buttons, stay| Some((show_bubble(Bubble { text, near, buttons, stay }), true));
    now.bubble = if !live.question.is_empty() {
        let (before, question) = split_question(text);
        match before.filter(|_| on) {
            Some(before) => buadive_cursor::show_caption(before, buadive_cursor::reading_time(before)),
            None => buadive_cursor::clear_caption(),
        }
        with_buttons(if on { question } else { text }.to_owned(), Near::Mouse, live.question.clone(), Some(WAITING))
    } else if live.undo {
        let short = on && fits_bubble(text);
        if on && !short {
            buadive_cursor::show_caption(text, buadive_cursor::reading_time(text));
        } else {
            buadive_cursor::clear_caption();
        }
        with_buttons(if short { text } else { "Done." }.to_owned(), near, vec!["Undo".into()], Some(UNDO_TIME))
    } else if on && belongs_on_screen(&live) {
        buadive_cursor::show_answer(text, near).map(|id| (id, false))
    } else {
        buadive_cursor::clear_bubbles();
        buadive_cursor::clear_caption();
        None
    };
}

/// A pressed button counts as if the user had said its words. A question that was closed is not asked again.
fn take_answer(st: &mut NotchWindowState) {
    let Some((id, true)) = st.answers.bubble else { return };
    if bubble_open(id) {
        // "Stop" in the notch also takes the question away.
        if st.answers.reply.is_some() && st.dismissed_output_at == st.answers.reply {
            hide_bubble(id);
        }
        return;
    }
    st.answers.bubble = None;
    st.dismissed_output_at = st.answers.reply;
    if let Some(label) = bubble_answer(id) {
        let words = label.split_whitespace().count();
        st.shared.hub.send(
            buadive_core::SteerEvent::text_final(label, words).in_session(buadive_voice::next_session()),
        );
    }
}

/// The long explanation before a question, if there is one, and the question itself.
fn split_question(text: &str) -> (Option<&str>, &str) {
    if text.chars().count() <= LONG_QUESTION {
        return (None, text);
    }
    let body = text.trim_end_matches(['?', ' ']);
    let start = [". ", "! ", "? ", "\n"].iter().filter_map(|end| body.rfind(end).map(|at| at + end.len())).max().unwrap_or(0);
    let (before, question) = (text[..start].trim(), text[start..].trim());
    if before.is_empty() { (None, text) } else { (Some(before), question) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_explanation_is_split_from_its_question() {
        let short = "I found three trains. Which one do you want?";
        assert_eq!(split_question(short), (None, short));
        let long = format!("{}Which one do you want?", "This train arrives before noon. ".repeat(12));
        let (before, question) = split_question(&long);
        assert_eq!(question, "Which one do you want?");
        assert!(before.unwrap().ends_with("before noon."));
        let one = "and ".repeat(100) + "?";
        assert_eq!(split_question(&one), (None, one.as_str()));
    }

    #[test]
    fn it_goes_with_the_voice_but_can_be_read() {
        assert_eq!(after_voice(Duration::from_secs(9)), Duration::from_millis(500));
        assert_eq!(after_voice(Duration::from_secs(1)), Duration::from_millis(1500));
    }

    #[test]
    fn a_reply_is_shown_in_one_place() {
        let live = |text: &str, quiet| LiveStatus { output_text: text.into(), output_quiet: quiet, ..Default::default() };
        assert!(belongs_on_screen(&live("The shop closes at 18:00.", false)));
        assert!(!belongs_on_screen(&live("Opened YouTube.", false)) && !belongs_on_screen(&live("Put back 3 files.", true)));
        assert!(belongs_on_screen(&live(&"The folder has 3 files. ".repeat(6), true)), "too long for the notch");
    }
}
