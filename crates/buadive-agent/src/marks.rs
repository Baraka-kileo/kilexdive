//! Nothing a job wrote or drew on the screen outlives it when it is stopped, fails or crashes. After an
//! answer, each mark leaves by itself once it was read or its words were spoken.

/// Lives as long as the job. Dropping it clears the screen, also when the job panics or is thrown away.
#[derive(Default)]
pub(crate) struct Marks {
    may_stay: bool,
}

impl Marks {
    /// The job ended by itself. What was pointed out for an answer or a question may be read to the end,
    /// and a drawing the user asked for outlives a failure.
    pub fn answered(&mut self, text: &str, worked: bool) {
        self.may_stay = true;
        if !stays(text, worked) {
            buadive_cursor::clear_marks();
        }
    }
}

fn stays(text: &str, worked: bool) -> bool {
    worked || text.contains('?')
}

impl Drop for Marks {
    fn drop(&mut self) {
        if !self.may_stay || std::thread::panicking() {
            let _ = buadive_cursor::clear_screen_annotations();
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
