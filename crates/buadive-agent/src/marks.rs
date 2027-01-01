//! Nothing a job wrote or drew on the screen outlives it when it is stopped, fails or crashes. After an
//! answer, each mark leaves by itself once it was read or its words were spoken.

/// Lives as long as the job. Dropping it clears what this job drew, also when the job panics or is thrown away.
pub(crate) struct Marks {
    may_stay: bool,
    /// How often something had been drawn before this job, and the drawings that were there.
    before: (u64, Vec<String>),
}

impl Default for Marks {
    fn default() -> Self {
        let there = buadive_cursor::sketch::sketches_shown().into_iter().map(|s| s.0).collect();
        Self { may_stay: false, before: (buadive_cursor::times_drawn(), there) }
    }
}

impl Marks {
    /// The job ended by itself. What was pointed out for an answer or a question may be read to the end,
    /// and a drawing the user asked for outlives a failure.
    pub fn answered(&mut self, text: &str, worked: bool) {
        self.may_stay = true;
        // A whole new answer takes the place of the marks for the one before.
        if worked { buadive_cursor::leave_old_marks(); }
        if !stays(text, worked) && self.drew() {
            buadive_cursor::clear_marks();
        }
    }
}

impl Marks {
    fn drew(&self) -> bool { buadive_cursor::times_drawn() != self.before.0 }
}

fn stays(text: &str, worked: bool) -> bool {
    worked || text.contains('?')
}

impl Drop for Marks {
    fn drop(&mut self) {
        // A word that was heard wrong and stopped again must not take away an older drawing.
        if (!self.may_stay || std::thread::panicking()) && self.drew() {
            buadive_cursor::clear_marks();
            for (name, _) in buadive_cursor::sketch::sketches_shown() {
                if !self.before.1.contains(&name) { buadive_cursor::sketch::erase_sketch(Some(&name)); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_answer_or_a_question_is_left_to_read() {
        assert!(!Marks::default().may_stay, "a stop or a crash leaves nothing");
        assert!(stays("Here it is.", true) && stays("This one or that one?", false));
        assert!(!stays("I could not open it.", false));
    }
}
