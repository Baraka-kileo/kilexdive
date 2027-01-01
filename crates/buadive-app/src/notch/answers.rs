//! Puts every reply in one place: a question or a result with "Undo" in a bubble, an answer as plain words
//! on an empty part of the screen, and "Opened YouTube" only in the notch. An answer stays until it was
//! read, the next one is ready, or the user closes it. Talk in the room never takes it away.
use super::*;
use buadive_cursor::{bubble_answer, bubble_open, fits_bubble, hide_bubble, show_bubble, Bubble, Near};

/// How long "Undo" is offered. By voice it works longer.
const UNDO_TIME: Duration = Duration::from_secs(7);
/// A question with more letters gets its explanation on the card.
const LONG_QUESTION: usize = 320;
/// A question that nobody answers leaves after this time. Its answer can still be spoken.
const WAITING: Duration = Duration::from_secs(180);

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
    /// Whether the voice is reading now.
    aloud: bool,
    /// Changes with every "Stop".
    epoch: u64,
    /// The answer on the screen.
    card: Option<Card>,
    /// What is asked for now, and since when.
    asked: Option<(String, Instant)>,
}

/// After a job this long the user may be somewhere else.
const LONG_JOB: Duration = Duration::from_secs(45);

/// The answer on the screen.
struct Card {
    text: String,
    near: Near,
    /// Since when it can be read.
    since: Instant,
    /// Something else was written over it, such as the beginning of an answer that never came.
    covered: bool,
}

/// What happened since the answer came on the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum News {
    /// Somebody spoke, a new request started, or the app acts for one.
    Request,
    /// The beginning of a new answer is written on the screen.
    Draft,
    /// That beginning was withdrawn.
    Withdrawn,
    /// A question, "Undo" or a few words that are shown in another place.
    Elsewhere,
    /// The job was stopped.
    Stopped,
    /// A whole new answer is ready.
    Answer,
    /// The user closed it, or asked to hide it.
    Closed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fate {
    Stays,
    /// It was covered, so it is shown again.
    Returns,
    Goes,
}

/// An answer stays until the next one is ready or the user closes it. Speech in the room, a request and
/// a question never take it away.
fn fate(news: News, covered: bool) -> Fate {
    match news {
        News::Answer | News::Closed => Fate::Goes,
        News::Request | News::Draft => Fate::Stays,
        News::Withdrawn | News::Elsewhere | News::Stopped => if covered { Fate::Returns } else { Fate::Stays },
    }
}

impl Answers {
    /// The end of the voice still has to be noticed.
    pub(super) fn is_aloud(&self) -> bool {
        self.aloud
    }

    /// What is on the screen stays while it is read aloud.
    fn follow_voice(&mut self) {
        let speaking = buadive_voice::is_speaking();
        if speaking != self.aloud {
            self.aloud = speaking;
            buadive_cursor::read_aloud(speaking);
        }
    }

    /// Remembers what is asked for, and since when.
    fn note_request(&mut self, live: &LiveStatus) {
        if live.running && self.asked.as_ref().is_none_or(|a| a.0 != live.goal) {
            self.asked = Some((live.goal.clone(), Instant::now()));
        }
    }

    /// Lets the answer on the screen stay, come back or leave.
    fn hear(&mut self, news: News) {
        let drafted = std::mem::take(&mut self.drafted) > 0;
        let Some(card) = &mut self.card else {
            // Only the beginning of an answer was there.
            if news == News::Draft { self.drafted = usize::from(drafted); } else if drafted { buadive_cursor::clear_caption(); }
            return;
        };
        // One that had gone by itself long ago is not brought back.
        let readable = card.since.elapsed() < buadive_cursor::reading_time(&card.text) * 2;
        card.covered |= readable && (drafted || news == News::Draft);
        match fate(news, card.covered) {
            Fate::Stays => {}
            Fate::Returns => {
                card.covered = false;
                buadive_cursor::show_answer(&card.text, card.near);
            }
            Fate::Goes => {
                self.card = None;
                if news == News::Closed { buadive_cursor::clear_caption(); }
            }
        }
    }

    /// Writes an answer on the screen. It takes the place of the one before.
    fn write(&mut self, text: &str, near: Near) {
        self.hear(News::Answer);
        self.card = Some(Card { text: text.to_owned(), near, since: Instant::now(), covered: false });
    }

    /// The user asked to hide the answer.
    pub(super) fn close(&mut self) {
        self.hear(News::Closed);
        buadive_cursor::bubbles::clear();
    }

    fn leave_old(&mut self, next: Next) {
        if let Some((id, buttons)) = self.bubble
            && goes(next, buttons)
        {
            hide_bubble(id);
            self.bubble = None;
        }
    }
}

/// What came up after the bubble that is on the screen.
#[derive(Clone, Copy)]
enum Next {
    /// The user, or a stray word, started a new request.
    Request,
    /// The new reply only says what can be seen, so it is not written on the screen.
    Receipt,
    /// Another answer is ready for the screen.
    Answer,
}

/// An answer stays until it was read or the next one is there. Buttons of an older request go at once.
fn goes(next: Next, buttons: bool) -> bool {
    match next {
        Next::Answer => true,
        Next::Request | Next::Receipt => buttons,
    }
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
    if buadive_cursor::answer_closed() {
        // Whoever closes an answer does not want to hear the rest of it either.
        buadive_voice::stop_speaking();
        st.shared.voice.speech_guard().cancel_on_barge_in();
        st.dismissed_output_at = live.output_updated_at;
        st.answers.card = None;
    }
    let epoch = st.shared.hub.cancel_epoch();
    if epoch != st.answers.epoch {
        st.answers.epoch = epoch;
        st.answers.bubble = None;
        if st.answers.reply.is_some() {
            st.dismissed_output_at = st.answers.reply;
        }
        buadive_cursor::clear_bubbles();
        // "Stop" ends the job and the voice. An answer that was there before can still be read.
        st.answers.hear(News::Stopped);
    }
    st.answers.follow_voice();
    st.answers.note_request(&live);
    let (on, chat) = {
        let cfg = st.shared.config.read();
        // Messages like in a chat are the other way to show answers, never both.
        (cfg.shows_answers_on_screen() && !cfg.reply_bubbles, cfg.reply_bubbles)
    };
    let now = &mut st.answers;
    // Another place was chosen, so nothing stays at the old one.
    if !on && (now.card.take().is_some() | (std::mem::take(&mut now.drafted) > 0)) { buadive_cursor::clear_caption(); }
    let draft = live.draft_text.trim();
    if on && !draft.is_empty() {
        if draft.len() == now.seen {
            return;
        }
        now.seen = draft.len();
        // A short answer is there in a moment, and then appears whole.
        if !buadive_agent::is_receipt(draft) && (now.drafted > 0 || !fits_bubble(draft)) {
            now.leave_old(Next::Answer);
            now.hear(News::Draft);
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
    (now.reply, now.seen) = (reply, 0);
    if reply.is_some() && new.is_none() {
        // A draft that ends without a new reply was withdrawn.
        now.hear(News::Withdrawn);
        return;
    }
    if new.is_none() {
        // A new request started. The answer before it can still be read.
        now.hear(if now.drafted > 0 { News::Withdrawn } else { News::Request });
        now.leave_old(Next::Request);
        return;
    }
    let text = live.output_text.trim();
    let near = live.about.filter(|_| !text.ends_with('?')).map_or(Near::Mouse, |(l, t, r, b)| Near::Thing(l, t, r, b));
    let with_buttons = |text: String, near, buttons, stay| Some((show_bubble(Bubble { text, near, buttons, stay }), true));
    let bubble = if !live.question.is_empty() {
        let (before, question) = split_question(text);
        match before.filter(|_| on) {
            Some(before) => {
                now.write(before, Near::Mouse);
                buadive_cursor::show_caption(before, buadive_cursor::reading_time(before));
            }
            None => now.hear(News::Elsewhere),
        }
        with_buttons(if on { question } else { text }.to_owned(), Near::Mouse, live.question.clone(), Some(WAITING))
    } else if live.undo {
        let short = on && fits_bubble(text);
        if on && !short {
            now.write(text, near);
            buadive_cursor::show_caption(text, buadive_cursor::reading_time(text));
        } else {
            now.hear(News::Elsewhere);
        }
        with_buttons(if short { text } else { "Done." }.to_owned(), near, vec!["Undo".into()], Some(UNDO_TIME))
    } else if on && belongs_on_screen(&live) {
        buadive_cursor::answer_waits(now.asked.as_ref().is_some_and(|a| a.0 == live.goal && a.1.elapsed() >= LONG_JOB));
        now.leave_old(Next::Answer);
        now.write(text, near);
        buadive_cursor::show_answer(text, near);
        None
    } else {
        if chat && !live.output_quiet { buadive_cursor::bubbles::show(text); }
        now.hear(News::Elsewhere);
        now.leave_old(Next::Receipt);
        return;
    };
    now.bubble = bubble;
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
    fn talk_in_the_room_never_takes_an_answer_away() {
        // Heard words, a new job, its steps, its question and its end by "Stop" all leave it alone.
        for news in [News::Request, News::Elsewhere, News::Stopped, News::Withdrawn] {
            assert_eq!(fate(news, false), Fate::Stays, "{news:?}");
        }
        // Only what really takes its place, or the user, does.
        assert_eq!(fate(News::Answer, false), Fate::Goes);
        assert_eq!(fate(News::Closed, false), Fate::Goes);
    }

    #[test]
    fn an_answer_comes_back_when_the_new_one_never_came() {
        assert_eq!(fate(News::Draft, false), Fate::Stays, "a new one only begins");
        for news in [News::Withdrawn, News::Elsewhere, News::Stopped] {
            assert_eq!(fate(news, true), Fate::Returns, "{news:?}");
        }
        assert_eq!(fate(News::Request, true), Fate::Stays, "the beginning is still being written");
    }

    #[test]
    fn a_new_request_takes_old_buttons_but_not_the_answer() {
        assert!(!goes(Next::Request, false) && !goes(Next::Receipt, false));
        assert!(goes(Next::Request, true) && goes(Next::Receipt, true));
        assert!(goes(Next::Answer, false) && goes(Next::Answer, true));
    }

    #[test]
    fn a_reply_is_shown_in_one_place() {
        let live = |text: &str, quiet| LiveStatus { output_text: text.into(), output_quiet: quiet, ..Default::default() };
        assert!(belongs_on_screen(&live("The shop closes at 18:00.", false)));
        assert!(!belongs_on_screen(&live("Opened YouTube.", false)) && !belongs_on_screen(&live("Put back 3 files.", true)));
        assert!(belongs_on_screen(&live(&"The folder has 3 files. ".repeat(6), true)), "too long for the notch");
    }
}
