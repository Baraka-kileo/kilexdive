//! Nothing a job wrote or drew on the screen outlives it, however it ends: done, stopped, failed or crashed.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static JOB: AtomicU64 = AtomicU64::new(0);

/// Lives as long as the job. Dropping it clears the screen, also when the job panics or is thrown away.
pub(crate) struct Marks {
    job: u64,
    /// How long the notes of an answer may still be read. Without it everything goes at once.
    pub read_for: Option<Duration>,
}

impl Marks {
    pub fn new() -> Self {
        Self { job: JOB.fetch_add(1, Ordering::SeqCst) + 1, read_for: None }
    }

    /// What was pointed out for an answer or a question may be read to the end.
    pub fn answered(&mut self, text: &str, worked: bool) {
        self.read_for = (worked || text.contains('?')).then(|| buadive_cursor::reading_time(text));
    }

    /// Whether no newer job took over the screen.
    fn is_last(job: u64) -> bool {
        JOB.load(Ordering::SeqCst) == job
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        let Some(time) = self.read_for.filter(|_| !std::thread::panicking()) else {
            let _ = buadive_cursor::clear_screen_annotations();
            return;
        };
        let job = self.job;
        // A drawing they asked for keeps its own time. A new job clears the notes by itself.
        std::thread::spawn(move || {
            std::thread::sleep(time);
            if Self::is_last(job) {
                buadive_cursor::clear_notes();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_answer_is_left_to_read() {
        let mut marks = Marks::new();
        assert!(marks.read_for.is_none(), "a crash leaves nothing");
        marks.answered("I could not open it.", false);
        assert!(marks.read_for.is_none());
        marks.answered("Here it is.", true);
        assert!(marks.read_for.is_some_and(|t| t < Duration::from_secs(15)));
        marks.answered("This one or that one?", false);
        assert!(marks.read_for.take().is_some());
    }
}
