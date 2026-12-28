//! Recording the screen and looking through the camera. Both need the user's own words, checked here
//! and not only in the prompt: no page, file or model can start them.
use crate::agenda::spoken_words;
use crate::executor::{action_label, parse_region_scope, ExecutedAction, StopOnDrop, ToolExecutor};
use crate::task_record::TaskRecord;
use anyhow::{anyhow, Context, Result};
use buadive_core::{AppConfig, SteeringHub};
use buadive_cursor::{foreground_window_rect, ScreenshotScope, Shape};
use buadive_providers::ChatImage;
use buadive_uia::UiSnapshot;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub(crate) const ASK_RECORD: &str = "Shall I record the screen?";
pub(crate) const ASK_CAMERA: &str = "Shall I use your camera?";

/// Proof that the user asked. Only `check` makes one.
pub(crate) struct Consent(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Yes,
    Unsure,
    No,
}

pub(crate) fn needs_consent(tool: &str) -> bool {
    matches!(tool, "record" | "camera")
}

/// `Err` holds the question to ask, or `None` if the user said nothing like it.
pub(crate) fn check(tool: &str, task: &TaskRecord) -> std::result::Result<Consent, Option<&'static str>> {
    match asked(tool, task) {
        Asked::Yes => Ok(Consent(())),
        Asked::Unsure => Err(Some(if tool == "camera" { ASK_CAMERA } else { ASK_RECORD })),
        Asked::No => Err(None),
    }
}

/// The newest finished sentence about it decides.
fn asked(tool: &str, task: &TaskRecord) -> Asked {
    let said = &task.source_utterances;
    // "Yes" counts only as the answer to our own question.
    if let Some((about, at)) = &task.asked
        && about == tool
        && said.get(*at).is_some_and(|u| u.is_final && is_yes(&u.text))
    {
        return Asked::Yes;
    }
    said.iter()
        .rev()
        .filter(|u| u.is_final)
        .find_map(|u| {
            let words = spoken_words(&u.text);
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            if matches!(words.as_slice(), ["no"] | ["not", "now"] | ["no", "not", "now"]) {
                return Some(Asked::No);
            }
            if tool == "camera" { camera(&words) } else { recording(&words) }
        })
        .unwrap_or(Asked::No)
}

fn is_yes(text: &str) -> bool {
    matches!(
        spoken_words(text).join(" ").as_str(),
        "yes" | "yes please" | "yeah" | "yep" | "sure" | "okay" | "ok" | "go ahead" | "do it" | "yes do it"
    )
}

fn has(words: &[&str], any: &[&str]) -> bool {
    words.iter().any(|w| any.contains(w))
}

/// "Don't record", "turn the camera off". A leading "no" only corrects what came before.
fn refuses(words: &[&str]) -> bool {
    has(words, &["not", "don't", "dont", "never", "without", "stop", "off", "can't"]) || has(words.get(1..).unwrap_or(&[]), &["no"])
}

/// A question about it, not a request.
fn asks_about(words: &[&str]) -> bool {
    has(words, &["how", "where", "why", "which", "when", "buy"])
}

fn recording(words: &[&str]) -> Option<Asked> {
    if !has(words, &["record", "recording", "film", "filming", "screencast", "video", "clip"]) {
        return None;
    }
    if refuses(words) {
        return Some(Asked::No);
    }
    if asks_about(words) {
        return Some(Asked::Unsure);
    }
    let commands = |(i, word): (usize, &&str)| {
        let leads = [
            "please", "you", "now", "and", "then", "just", "to", "okay", "ok", "hey", "so", "let's", "no", "yes",
        ];
        let rest = &words[i + 1..];
        matches!(*word, "record" | "film")
            && (i == 0 || leads.contains(&words[i - 1]))
            && (rest.iter().all(|w| ["it", "this", "that", "now", "please", "here", "me"].contains(w))
                || has(rest, &["screen", "video", "window", "area", "region", "clip", "second", "seconds", "minute", "minutes"]))
    };
    let starts = words
        .iter()
        .position(|w| *w == "recording")
        .is_some_and(|i| has(&words[i.saturating_sub(3)..i], &["start", "begin", "make", "take", "create"]));
    Some(if starts || words.iter().enumerate().any(commands) { Asked::Yes } else { Asked::Unsure })
}

fn camera(words: &[&str]) -> Option<Asked> {
    let phrase = |any: &[&str]| words.windows(any.len()).any(|part| part == any);
    let looks_at_user = phrase(&["look", "at", "me"]) || phrase(&["see", "me"]);
    if !looks_at_user && !has(words, &["camera", "cam", "webcam", "selfie", "photo", "picture"]) {
        return None;
    }
    if refuses(words) {
        return Some(Asked::No);
    }
    if asks_about(words) {
        return Some(Asked::Unsure);
    }
    let uses = words.iter().enumerate().any(|(i, word)| {
        // "Click on the camera icon" is about something else.
        let is_part = words
            .get(i + 1)
            .is_some_and(|w| ["icon", "button", "app", "settings", "roll", "tab", "shop", "permission"].contains(w));
        let before = &words[..i];
        let before = before.strip_suffix(&["the"]).or(before.strip_suffix(&["my"])).unwrap_or(before);
        matches!(*word, "camera" | "cam" | "webcam")
            && !is_part
            && (matches!(before.last(), Some(&"use" | &"through" | &"with" | &"via"))
                || before.ends_with(&["turn", "on"])
                || before.ends_with(&["switch", "on"]))
    });
    let photo_of_user = has(words, &["take"]) && (has(words, &["selfie"]) || phrase(&["of", "me"]));
    Some(if uses || looks_at_user || photo_of_user { Asked::Yes } else { Asked::Unsure })
}

impl ToolExecutor {
    /// Runs `record` or `camera`. Dropping this ends a recording and keeps what there is.
    pub(crate) async fn execute_asked(
        &self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig, hub: SteeringHub,
        _asked: Consent,
    ) -> Result<ExecutedAction> {
        let started = Instant::now();
        let (output, attached_image) = if tool == "camera" {
            let photo = tokio::task::spawn_blocking(|| -> Result<ChatImage> {
                let picture = buadive_cursor::camera::take_photo()?;
                Ok(ChatImage { mime_type: "image/png".into(), base64_data: base64(&picture.encode_png()?) })
            })
            .await??;
            ("The photo from the user's camera is attached. It is not saved.".to_owned(), Some(photo))
        } else {
            (self.record(args, last_snap, cfg, hub.clone()).await?, None)
        };
        Ok(ExecutedAction {
            tool: tool.to_owned(),
            summary: action_label(tool).to_owned(),
            output,
            duration_ms: started.elapsed().as_millis() as u64,
            new_snapshot: None,
            attached_image,
            aborted_by_user: hub.is_cancelled(),
            proven: false,
            still_opening: false,
        })
    }

    async fn record(&self, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig, hub: SteeringHub) -> Result<String> {
        let front = self.uia.foreground_window_info().await.ok();
        if let Some(window) = front.iter().chain(last_snap.map(|s| &s.window))
            .find(|w| cfg.is_app_excluded(&w.process_name, &w.title))
        {
            return Err(anyhow!("Blocked: '{}' is in privacy excluded_apps; recording refused", window.process_name));
        }
        let rect = match parse_region_scope(args, last_snap) {
            Some(ScreenshotScope::Region { left, top, width, height }) => (left, top, left + width, top + height),
            _ => foreground_window_rect()
                .map(|(_, l, t, r, b)| (l, t, r, b))
                .ok_or_else(|| anyhow!("There is no window to record. Give a region."))?,
        };
        let seconds = args.get("seconds").and_then(Value::as_f64).unwrap_or(10.) as f32;
        let folder = buadive_core::paths::home_dir()
            .context("The user's folder was not found")?
            .join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" })
            .join("BUADive");
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(chrono::Local::now().format("%Y-%m-%d %H.%M.%S.mp4").to_string());
        if let Some(c) = self.cursor.as_ref().filter(|_| cfg.animate_cursor) {
            c.shape(Shape::Cross);
            c.outline(rect, true);
        }
        let guard = StopOnDrop::default();
        let stop = Arc::clone(&guard.0);
        let saved = tokio::task::spawn_blocking(move || {
            buadive_cursor::recorder::record_region(rect, seconds, &path, || {
                stop.load(Ordering::Relaxed) || hub.is_cancelled()
            })
        })
        .await??;
        Ok(format!("The recording is saved: {}", saved.display()))
    }
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let byte = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
        let bits = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for i in 0..4usize {
            if i <= part.len() {
                text.push(char::from(LETTERS[(bits >> (18 - 6 * i)) as usize & 63]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_core::SteerEvent;

    fn job(said: &[&str]) -> TaskRecord {
        let event = |text: &str| SteerEvent::voice_final(text, text.split_whitespace().count());
        let mut task = TaskRecord::from_utterance(&event(said[0]));
        for text in &said[1..] {
            task.remember_words(&event(text));
        }
        task
    }

    fn expect(tool: &str, answer: Asked, sentences: &[&str]) {
        for text in sentences {
            assert_eq!(asked(tool, &job(&[text])), answer, "{tool}: {text}");
        }
    }

    #[test]
    fn recording_needs_the_users_own_words() {
        expect("record", Asked::Yes, &[
            "Record", "Record my screen", "Can you record this?", "Open YouTube and record the screen for ten seconds",
            "Start recording", "Make a screen recording", "Please film this window",
        ]);
        expect("record", Asked::Unsure, &[
            "Play the video", "How do I record my screen?", "What is the world record?", "Open my screen recording",
            "Record the price in the sheet",
        ]);
        expect("record", Asked::No, &["Open YouTube", "Don't record the screen", "Stop recording", "Use my camera"]);
    }

    #[test]
    fn the_camera_needs_the_users_own_words() {
        expect("camera", Asked::Yes, &[
            "Use camera", "Use my camera", "Look through the camera", "Turn on the camera", "Can you see me?",
            "Take a selfie", "Take a picture of me",
        ]);
        expect("camera", Asked::Unsure, &[
            "Click on the camera icon", "Open the camera", "Find a laptop with a good camera", "Open the picture",
        ]);
        expect("camera", Asked::No, &["Open YouTube", "Turn off the camera", "Don't use the camera", "Record my screen"]);
    }

    #[test]
    fn yes_counts_only_after_our_question() {
        let mut task = job(&["Get me a video of it", "Yes"]);
        assert_eq!(asked("record", &task), Asked::Unsure);
        task.asked = Some(("record".into(), 1));
        assert_eq!(asked("record", &task), Asked::Yes);
        assert_eq!(asked("camera", &task), Asked::No);
        let mut later = job(&["Get me a video of it", "Not now"]);
        later.asked = Some(("record".into(), 1));
        assert_eq!(asked("record", &later), Asked::No);
        assert_eq!(asked("record", &job(&["Record my screen", "and don't record the taskbar"])), Asked::No);
        // Speech that is not finished never starts anything.
        assert_eq!(asked("record", &TaskRecord::from_utterance(&SteerEvent::voice_partial("Record", "Record", 1))), Asked::No);
        for ask in [ASK_RECORD, ASK_CAMERA] {
            assert_eq!(crate::reply::question_labels(ask).len(), 2);
        }
    }

    #[test]
    fn base64_is_standard() {
        for (raw, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(raw.as_bytes()), text);
        }
    }
}
