//! Shows what was saved in the memory, with "Undo" and "Change", and asks "Always do this?" after a job.
use buadive_core::mine::{self, Ask, Change};
use buadive_cursor::{bubble_answer, bubble_area, bubble_open, show_answer, show_bubble, Bubble, Near};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SEEN: Duration = Duration::from_secs(12);
const QUESTION: Duration = Duration::from_secs(30);

/// Shows one bubble and waits for its button, or for the same word spoken.
async fn press(text: String, buttons: [&str; 2], stay: Duration, kind: u8) -> Option<String> {
    let id = show_bubble(Bubble { text, near: Near::Mouse, buttons: buttons.map(str::to_owned).to_vec(), stay: Some(stay) });
    mine::waits_for(kind);
    let heard = loop {
        if let Some(said) = mine::take_answer() {
            buadive_cursor::hide_bubble(id);
            break Some(said.to_owned());
        }
        if !bubble_open(id) { break bubble_answer(id); }
        tokio::time::sleep(Duration::from_millis(120)).await;
    };
    mine::waits_for(0);
    heard
}

async fn saved(change: Change, open_window: &AtomicBool) {
    match press(format!("Saved: {}", change.words()), ["Undo", "Change"], SEEN, 1).await.as_deref() {
        Some("Undo") => {
            let words = mine::undo(&change).err().unwrap_or_else(|| "It is not saved any more.".into());
            show_answer(&words, Near::Mouse);
        }
        Some("Change") => {
            mine::edit(match &change { Change::Rule { new, .. } => &new.id, Change::Command(_) => mine::COMMANDS, _ => "" });
            open_window.store(true, Ordering::SeqCst);
        }
        _ => {}
    }
}

fn save(ask: Ask) -> Result<Change, String> {
    match ask {
        Ask::Rule(rule) => mine::add_rule(rule),
        Ask::About(line) => mine::add_about(&line),
        Ask::Command { say, then } => buadive_core::shortcuts::command(&say, &then).map(Change::Command),
        Ask::Job => buadive_core::activity::list().first().ok_or_else(|| "There is no job to keep yet.".to_owned()).and_then(mine::learn_last),
        Ask::Saved(change) => Ok(change),
        Ask::Sure(ask) => save(*ask),
        Ask::Show => Err(String::new()),
    }
}

pub async fn take(ask: Ask, open_window: Arc<AtomicBool>) {
    match ask {
        Ask::Show => {
            mine::edit("");
            open_window.store(true, Ordering::SeqCst);
        }
        Ask::Sure(ask) => {
            // The answer of the job, or its own question, is read first.
            let began = Instant::now();
            tokio::time::sleep(Duration::from_millis(1500)).await;
            while bubble_area().is_some() && began.elapsed() < QUESTION { tokio::time::sleep(Duration::from_millis(300)).await; }
            if bubble_area().is_some() { return; }
            match press(format!("Always do this? {}", ask.words()), ["Always", "Only now"], QUESTION, 2).await.as_deref() {
                Some("Always") => if let Err(why) = save(*ask) { show_answer(&why, Near::Mouse) },
                Some("Only now") => mine::declined(&ask),
                _ => {}
            }
        }
        ask => match save(ask) {
            Ok(change) => saved(change, &open_window).await,
            Err(why) => show_answer(&why, Near::Mouse),
        },
    }
}
