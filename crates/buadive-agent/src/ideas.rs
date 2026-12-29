//! Sentences about what is under the user's own mouse: "put this in my email", "do the rest like this one",
//! "tell me when this is finished". Clear ones are done here at once, the others get a short hint for the AI.
use crate::agenda::{is_continue, is_discard, spoken_words};
use crate::executor::{ExecutedAction, ToolExecutor};
use crate::local::LocalLaunch;
use crate::pointing::{self, puts};
use crate::rest::{self, What};
use crate::watch;
use anyhow::{anyhow, bail, ensure, Result};
use buadive_core::{AppConfig, SteerEvent, SteeringHub};
use buadive_cursor::carry::{Carried, Load};
use buadive_cursor::new_names::{hide_new_names, new_name_done, show_new_names, NewName};
use buadive_cursor::{
    bubble_answer, clipboard_count, clipboard_give_back, clipboard_keep, cursor_pos, focus_window_by_hwnd, hide_bubble,
    send_hotkey, show_bubble, Bubble, Near,
};
use buadive_providers::ChatImage;
use buadive_uia::types::SeenAt;
use buadive_uia::{is_browser_process, is_self_window, Rect, UiaEngine, UiNode};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PASTE: &str = if cfg!(target_os = "macos") { "cmd+v" } else { "ctrl+v" };
const UNDO: &str = if cfg!(target_os = "macos") { "cmd+z" } else { "ctrl+z" };
/// More than this is said in one line before it is done.
const MANY: usize = 10;
/// The user has the mouse once it went this far.
const TAKEN: i32 = 60;
const YOU_HAVE_IT: &str = "You have the mouse. Say \"go on\".";

pub(crate) fn is_one(tool: &str) -> bool {
    matches!(tool, "tell_when" | "stop_watching" | "carry" | "let_go" | "do_rest")
}

// ---- What was said ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sure {
    Yes,
    /// Something like it. The AI decides.
    Maybe,
    No,
}

/// The words without polite ones in front.
fn request(text: &str) -> Vec<String> {
    let mut words = spoken_words(text);
    let lead = |w: &str| matches!(w, "okay" | "ok" | "please" | "can" | "could" | "you" | "just" | "now" | "and" | "so" | "hey" | "uh" | "um"
        | "alright" | "then" | "yes" | "yeah" | "well" | "would" | "tolong" | "tafadhali" | "bisa" | "coba" | "bro" | "also");
    let skip = words.iter().take_while(|w| lead(w)).count();
    words.drain(..skip);
    while words.last().is_some_and(|w| matches!(w.as_str(), "please" | "ya" | "dong" | "okay" | "thanks" | "tafadhali")) {
        words.pop();
    }
    words
}

/// Recognition writes "let me now" and "when its finish".
fn asks_to_be_told(text: &str) -> Sure {
    let words = request(text);
    let joined = words.join(" ");
    const TELL: &[&str] = &[
        "tell me", "let me know", "let me now", "let us know", "notify me", "ping me", "alert me", "inform me", "warn me", "give me a sign", "say when",
        "call me when", "i want to know when", "kasih tahu", "kasih tau", "beri tahu", "beritahu", "kabari", "niambie", "nijulishe", "nifahamishe",
    ];
    let Some(at) = TELL.iter().filter_map(|t| joined.find(t)).min() else { return Sure::No };
    let is = |w: &str, any: &[&str]| any.contains(&w);
    let when = words.iter().position(|w| is(w, &["when", "once", "if", "after", "until", "soon", "wen", "kalau", "saat", "jika", "begitu", "wakati", "ikiwa"]));
    let together = words.iter().any(|w| ["ikiisha", "ikimaliza", "ikikamilika", "itakapo", "inapo", "imeisha", "zikiisha"].iter().any(|s| w.starts_with(s)));
    let (Some(when), false) = (when.or(together.then_some(0)), words.is_empty()) else { return Sure::No };
    let after = &words[when..];
    let done = after.iter().any(|w| is(w, &[
        "finished", "finish", "finishes", "done", "complete", "completes", "completed", "ready", "over", "ends", "ended", "through", "loaded", "stops",
        "downloaded", "uploaded", "exported", "installed", "rendered", "copied", "converted", "selesai", "beres", "kelar", "tuntas", "jadi", "tayari",
    ])) || together;
    if !done {
        return Sure::No;
    }
    // "Tell me when you are finished", "when she is ready", "tell me if it is over 20 dollars"
    let person = after.iter().any(|w| is(w, &["you", "you're", "he", "she", "they", "we", "i", "i'm", "she's", "he's", "they're", "someone", "kamu", "dia", "mereka"]));
    let number = after.windows(2).any(|w| w[0] == "over" && w[1].chars().any(|c| c.is_ascii_digit()));
    if person || number {
        return Sure::No;
    }
    let more = after.iter().any(|w| is(w, &["and", "then", "but", "or", "every", "each", "both", "all"]));
    if at > 0 || more || words.len() > 14 { Sure::Maybe } else { Sure::Yes }
}

fn stops_watching(text: &str) -> bool {
    let words = request(text);
    let has = |any: &[&str]| words.iter().any(|w| any.contains(&w.as_str()));
    words.len() <= 7
        && (has(&["stop", "don't", "end", "quit", "cancel", "berhenti", "acha", "jangan"]) && has(&["watching", "watch", "waiting", "mengawasi", "menunggu", "kuangalia"])
            || has(&["stop", "don't", "cancel"]) && words.join(" ").contains("tell me when"))
}

/// "Put this in my email", "copy that over there". A place that only the user can mean by a click.
fn asks_to_carry(text: &str) -> Sure {
    let words = request(text);
    let Some(first) = words.first() else { return Sure::No };
    let joined = words.join(" ");
    if matches!(joined.as_str(), "pick this up" | "pick that up" | "take this" | "grab this" | "ambil ini" | "chukua hii") {
        return Sure::Yes;
    }
    if !puts(first) || pointing::pointing_words(&words).is_empty() {
        return Sure::No;
    }
    let thing = |w: &str| matches!(w, "this" | "that" | "it" | "these" | "those" | "dis" | "dat" | "ini" | "itu" | "hii" | "hiyo" | "hizi" | "hiki");
    if !words.get(1).is_some_and(|w| thing(w)) {
        return Sure::Maybe;
    }
    // The name of the thing itself changes nothing: "this picture", "that one".
    let mut place = &words[2..];
    while place.first().is_some_and(|w| matches!(w.as_str(), "one" | "picture" | "image" | "chart" | "text" | "file" | "photo" | "sentence" | "paragraph" | "word"
        | "number" | "link" | "graph" | "table" | "part" | "gambar" | "teks" | "berkas" | "picha" | "faili")) {
        place = &place[1..];
    }
    let small = |w: &str| matches!(w, "in" | "into" | "to" | "on" | "onto" | "inside" | "at" | "over" | "my" | "the" | "our" | "a" | "this" | "that" | "new" | "open"
        | "other" | "current" | "di" | "ke" | "dalam" | "saya" | "ku" | "yang" | "kwenye" | "katika" | "kwa" | "yangu" | "wangu" | "langu" | "right" | "down");
    let vague = |w: &str| matches!(w, "here" | "there" | "somewhere" | "email" | "e-mail" | "mail" | "message" | "chat" | "document" | "doc" | "docs" | "note" | "notes"
        | "letter" | "report" | "presentation" | "slide" | "slides" | "sheet" | "spreadsheet" | "window" | "box" | "field" | "text" | "page" | "paper" | "draft" | "folder"
        | "sana" | "sini" | "situ" | "emailku" | "pesan" | "dokumen" | "catatan" | "surel" | "hapa" | "pale" | "hapo" | "barua" | "pepe" | "ujumbe" | "waraka");
    let place: Vec<&str> = place.iter().map(String::as_str).filter(|w| !small(w)).collect();
    if place.is_empty() || place.len() > 2 || !place.iter().all(|w| vague(w)) {
        return Sure::Maybe;
    }
    // "Move" would take it away from where it is now, which is more than a copy.
    if matches!(first.as_str(), "move" | "pindahkan") { Sure::Maybe } else { Sure::Yes }
}

/// "Do the rest like this one", "same for the others".
fn asks_for_the_rest(text: &str) -> bool {
    let words = request(text);
    let has = |any: &[&str]| words.iter().any(|w| any.contains(&w.as_str()));
    let others = has(&["rest", "others", "remaining", "sisanya", "lainnya", "selebihnya", "zilizobaki", "yaliyobaki", "nyingine", "zingine", "wengine"])
        || words.join(" ").contains("yang lain") || has(&["other", "all"]) && has(&["ones", "files", "names", "rows", "cells", "of", "them"]);
    others && words.len() <= 22
        && has(&["like", "same", "way", "likewise", "similarly", "too", "accordingly", "pattern", "style", "seperti", "sama", "begini", "gitu", "begitu", "kama", "hivyo", "vivyo", "hivi"])
}

/// A sentence that needs no AI. Only for whole sentences.
pub(crate) fn local(input: &SteerEvent) -> Option<LocalLaunch> {
    if !input.is_final {
        return None;
    }
    let text = input.text.as_str();
    let act = |tool: &'static str, args: Value| Some(LocalLaunch { tool, args, has_trailing_clause: false });
    if buadive_cursor::carry::is_carrying() && (is_discard(text) || matches!(request(text).join(" ").as_str(), "let go" | "let it go" | "drop it" | "put it back" | "leave it")) {
        return act("let_go", json!({}));
    }
    if rest::has_left() && is_continue(text) {
        return act("do_rest", json!({"go_on": true}));
    }
    if watch::is_watching() && stops_watching(text) {
        return act("stop_watching", json!({}));
    }
    let place = || pointing::place_of(text, input.utterance).map(|(x, y)| json!({"x": x, "y": y}));
    if asks_to_be_told(text) == Sure::Yes {
        let mut args = place()?;
        args["what"] = watch::thing_named(text).into();
        // Without "this" the picture under the mouse may have nothing to do with it.
        args["pointed"] = (!pointing::pointing_words(&spoken_words(text)).is_empty() || watch::thing_named(text) == "It").into();
        return act("tell_when", args);
    }
    if asks_to_carry(text) == Sure::Yes {
        return act("carry", place()?);
    }
    None
}

// ---- What the AI is told ----

/// What was told already for this request.
#[derive(Default)]
pub(crate) struct Told {
    /// The first words of that request.
    start: Vec<String>,
    pointing: usize,
    hints: bool,
}

/// The facts and hints for a request, once. Nothing at all for most of them.
pub(crate) async fn facts(uia: &UiaEngine, cfg: &AppConfig, input: &SteerEvent, told: &mut Told) -> (String, Option<ChatImage>) {
    let (mut out, mut image) = (String::new(), None);
    let words = spoken_words(&input.text);
    let start = &words[..words.len().min(2)];
    if !told.start.is_empty() && told.start != start {
        pointing::unmark();
        *told = Told::default();
    }
    told.start = start.to_vec();
    let count = pointing::pointing_words(&words).len();
    if count > told.pointing {
        told.pointing = count;
        if let Some(facts) = pointing::facts(uia, cfg, &input.text, input.utterance).await {
            out += &facts.block;
            image = facts.image;
        }
    }
    if input.is_final && !std::mem::replace(&mut told.hints, true) {
        if asks_for_the_rest(&input.text) && let Some(block) = rest_block(uia, cfg, input).await {
            out += &block;
        }
        if asks_to_be_told(&input.text) != Sure::No {
            out += "[WATCH] To tell the user later when something on the screen is finished: {\"tool\":\"tell_when\",\"args\":{\"x\":0,\"y\":0,\"what\":\"Your export\"}} with the place of its progress. It goes on by itself, so do not wait for it.\n";
        }
        if asks_to_carry(&input.text) == Sure::Maybe {
            out += "[CARRY] If the user named the place, put it there yourself with these facts, and never send it. If only they know the place: {\"tool\":\"carry\",\"args\":{\"x\":0,\"y\":0}} with the place of the thing. It then hangs at their mouse until they click.\n";
        }
    }
    (out, image)
}

/// The others that `do_rest` will change, from the moment the AI was told about them.
struct Others {
    items: Vec<rest::Item>,
    taken: HashSet<String>,
}

static OTHERS: Mutex<Option<Others>> = Mutex::new(None);

fn quoted(names: impl Iterator<Item = String>, most: usize) -> String {
    let names: Vec<String> = names.collect();
    let shown: Vec<String> = names.iter().take(most).map(|n| format!("\"{}\"", n.chars().take(90).collect::<String>())).collect();
    let more = if names.len() > most { format!(" and {} more", names.len() - most) } else { String::new() };
    format!("{}{more}", shown.join(", "))
}

async fn rest_block(uia: &UiaEngine, cfg: &AppConfig, input: &SteerEvent) -> Option<String> {
    let at = pointing::place_of(&input.text, input.utterance)?;
    let seen = uia.look_at(at).await.ok()?;
    if is_self_window(&seen.window) || cfg.is_app_excluded(&seen.window.process_name, &seen.window.title) {
        return None;
    }
    let near = uia.things_like(at).await;
    let folder = seen.folder.as_ref().map(PathBuf::from).or_else(|| {
        matches!(seen.window.class_name.as_str(), "Progman" | "WorkerW").then(|| buadive_cursor::AppCatalog::resolve_known_path("desktop"))
    });
    let (example, others, what) = if let Some(folder) = folder {
        // Between two files the one that is marked is meant, which is the one that was just renamed.
        let shown = near.map(|(_, all)| all).unwrap_or_default();
        let marked = shown.iter().find(|n| n.state.is_some()).map(|n| n.name.clone());
        let example = if seen.role == "item" && !seen.name.is_empty() { seen.name.clone() } else { marked? };
        let shown: Vec<(String, Option<Rect>)> = shown.into_iter().map(|n| (n.name, Some(n.rect))).collect();
        let (own, items) = rest::files_like(&folder, &example, &shown).ok()?;
        let changing: HashSet<String> = items.iter().map(|i| i.old.to_lowercase()).collect();
        let taken = std::fs::read_dir(&folder).ok()?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_lowercase())
            .filter(|n| !changing.contains(n)).collect();
        let example = own.file_name()?.to_string_lossy().into_owned();
        (example, Others { items, taken }, format!("a name in the folder {}", folder.display()))
    } else {
        let (own, all) = near.ok()?;
        let text = |n: &UiNode| n.value.clone().unwrap_or_else(|| n.name.clone());
        let example = text(&all[own]);
        let items = all.iter().enumerate().filter(|(i, n)| *i != own && !n.is_protected).map(|(_, n)| rest::Item {
            old: text(n),
            at: Some(n.rect).filter(|r| !r.is_empty()),
            what: What::Field(n.id.clone()),
        });
        (example, Others { items: items.collect(), taken: HashSet::new() }, "an entry in this window".into())
    };
    if others.items.is_empty() {
        return None;
    }
    let block = format!(
        "[REST] The example is \"{example}\", {what}. The {} others, in order: {}.\n\
         If they should get a new name or value like it, work out the rule and answer with only this one step: {{\"tool\":\"do_rest\",\"args\":{{\"to\":\"Trip {{n}}\",\"start\":2}}}}. \
         \"to\" can hold {{n}} (counts up from \"start\" by \"step\", with \"digits\"), {{name}} (the old name without its ending) and parts that you name in \"from\", like \"from\":\"IMG_{{day}}_{{nr}}\". \
         Or use \"find\" with \"replace\", or \"case\":\"title\". Endings stay. The app shows the new names, changes them and offers Undo, so list none and do not check. \
         For anything else, use your other tools.\n",
        others.items.len(),
        quoted(others.items.iter().map(|i| i.old.clone()), 24),
    );
    *OTHERS.lock() = Some(others);
    Some(block)
}

// ---- Doing it ----

fn point(args: &Value) -> Option<(i32, i32)> {
    let number = |key: &str| args.get(key).and_then(Value::as_f64).map(|v| v as i32);
    Some((number("x")?, number("y")?)).or_else(cursor_pos)
}

impl ToolExecutor {
    pub(crate) async fn run_idea(&self, tool: &str, args: &Value, cfg: &AppConfig, hub: Option<SteeringHub>) -> Result<ExecutedAction> {
        let started = Instant::now();
        let at = point(args);
        let output = match tool {
            "stop_watching" => match watch::stop_watching() {
                0 => "Nothing was watched.".into(),
                _ => "I stopped watching.".to_string(),
            },
            "let_go" => {
                buadive_cursor::carry::let_go();
                "Let go.".into()
            }
            "tell_when" => {
                let at = at.ok_or_else(|| anyhow!("The mouse was not found"))?;
                let seen = self.allowed(at, cfg).await?;
                let file = file_at(&seen);
                let name = args.get("what").and_then(Value::as_str).unwrap_or("It").trim();
                let pointed = args.get("pointed").and_then(Value::as_bool).unwrap_or(true);
                watch::start(&self.uia, at, file, pointed, if name.is_empty() { "It" } else { name }.to_string()).await?
            }
            "carry" => {
                let at = at.ok_or_else(|| anyhow!("The mouse was not found"))?;
                let seen = self.allowed(at, cfg).await?;
                pick_up(&self.uia, load_of(&seen, at)?, cfg.clone(), hub)?;
                "Click where it should go.".into()
            }
            "do_rest" => do_rest(&self.uia, args, hub).await?,
            other => bail!("unknown tool '{other}'"),
        };
        Ok(ExecutedAction {
            tool: tool.to_owned(),
            summary: crate::executor::action_label(tool).to_owned(),
            output,
            duration_ms: started.elapsed().as_millis() as u64,
            new_snapshot: None,
            attached_image: None,
            aborted_by_user: false,
            proven: true,
            still_opening: false,
        })
    }

    async fn allowed(&self, at: (i32, i32), cfg: &AppConfig) -> Result<SeenAt> {
        let seen = self.uia.look_at(at).await.unwrap_or_default();
        ensure!(!is_self_window(&seen.window), "The mouse is on this app's own window. Point at the thing first.");
        ensure!(!cfg.is_app_excluded(&seen.window.process_name, &seen.window.title), "Blocked: this app is private and is not read.");
        Ok(seen)
    }
}

/// The file under the mouse in File Explorer.
fn file_at(seen: &SeenAt) -> Option<PathBuf> {
    let folder = PathBuf::from(seen.folder.as_ref()?);
    if seen.role != "item" || seen.name.is_empty() {
        return None;
    }
    rest::files_like(&folder, &seen.name, &[]).ok().map(|(own, _)| own)
}

fn load_of(seen: &SeenAt, (x, y): (i32, i32)) -> Result<Load> {
    ensure!(!seen.is_protected, "This is a password field. It stays where it is.");
    if !seen.selected.is_empty() {
        return Ok(Load::Text(seen.selected.clone()));
    }
    if let Some(file) = file_at(seen) {
        return Ok(Load::Files(vec![file]));
    }
    let r = seen.rect;
    let whole = seen.window.rect.area().max(1);
    let sized = !r.is_empty() && r.area() * 3 < whole * 2;
    if seen.role == "img" && sized && r.width() >= 24 && r.height() >= 24 {
        return Ok(Load::Picture((r.left, r.top, r.right, r.bottom)));
    }
    let words = [&seen.line, &seen.value, &seen.name].into_iter().find(|t| t.chars().any(char::is_alphanumeric));
    if let Some(words) = words {
        return Ok(Load::Text(words.clone()));
    }
    if sized && r.width() >= 24 && r.height() >= 24 {
        return Ok(Load::Picture((r.left, r.top, r.right, r.bottom)));
    }
    ensure!(seen.window.hwnd != 0, "There is nothing under the mouse to pick up.");
    // A chart or drawing that tells nothing about itself: the part around the mouse.
    let w = seen.window.rect;
    let area = (x - 220).max(w.left)..(x + 220).min(w.right);
    let rows = (y - 150).max(w.top)..(y + 150).min(w.bottom);
    ensure!(area.len() >= 24 && rows.len() >= 24, "There is nothing under the mouse to pick up.");
    Ok(Load::Picture((area.start, rows.start, area.end, rows.end)))
}

/// Whether what has the keyboard now can take it. `None` if nobody can say.
fn takes(load: &Load, focused: Option<&UiNode>, app: &str) -> Option<bool> {
    let node = focused?;
    if node.is_protected {
        return Some(false);
    }
    let files = matches!(load, Load::Files(_));
    Some(match node.role.as_str() {
        "edit" | "combo" => true,
        // The page of a browser also has the keyboard when nothing can be written there.
        "doc" => !is_browser_process(app),
        "item" | "list" | "pane" | "win" if files => app.eq_ignore_ascii_case("explorer.exe"),
        "custom" | "group" | "pane" => return None,
        _ => false,
    })
}

/// Hangs it at the user's mouse and puts it where they click. Runs beside other jobs.
fn pick_up(uia: &UiaEngine, load: Load, cfg: AppConfig, hub: Option<SteeringHub>) -> Result<()> {
    let (tell, told) = mpsc::channel();
    let (answer, keep) = mpsc::channel();
    buadive_cursor::carry::carry(load.clone(), tell, keep)?;
    let (uia, runtime) = (uia.clone(), tokio::runtime::Handle::current());
    std::thread::Builder::new().name("buadive-drop".into()).spawn(move || {
        let epoch = hub.as_ref().map(|h| h.cancel_epoch());
        let mut refused: Option<(i32, i32)> = None;
        loop {
            match told.recv_timeout(Duration::from_millis(100)) {
                Ok(Carried::Clicked(x, y)) => {
                    let (focused, front) = runtime.block_on(async { (uia.query_focused().await.ok().flatten(), uia.foreground_window_info().await.unwrap_or_default()) });
                    let open = !cfg.is_app_excluded(&front.process_name, &front.title);
                    // A second click at the same place means it, whatever the app tells about itself.
                    let again = refused.is_some_and(|(a, b)| (a - x).abs() < 9 && (b - y).abs() < 9);
                    let secret = focused.as_ref().is_some_and(|n| n.is_protected);
                    let fits = open && !secret && (again || takes(&load, focused.as_ref(), &front.process_name).unwrap_or(true));
                    refused = Some((x, y));
                    let _ = answer.send(fits);
                    if fits {
                        if let Err(e) = drop_it(front.hwnd, &runtime) {
                            tracing::warn!("Could not paste: {e:#}");
                            say("It did not go in.".into(), Near::Mouse);
                        }
                        return;
                    }
                }
                Ok(Carried::LetGo) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if hub.as_ref().map(|h| h.cancel_epoch()) != epoch {
                        buadive_cursor::carry::let_go();
                    }
                }
            }
        }
    })?;
    Ok(())
}

/// Pastes and gives the user their own clipboard back.
fn drop_it(window: isize, runtime: &tokio::runtime::Handle) -> Result<()> {
    let own = clipboard_keep();
    buadive_cursor::carry::carried_to_clipboard()?;
    let count = clipboard_count();
    let pasted = send_hotkey(PASTE);
    // The app reads the clipboard only when it gets to the keys.
    std::thread::sleep(Duration::from_millis(700));
    if clipboard_count() == count && let Some(own) = own {
        let _ = clipboard_give_back(own);
    }
    pasted?;
    runtime.spawn(offer_undo("It is in. Nothing was sent.".into(), move || {
        let _ = focus_window_by_hwnd(window);
        std::thread::sleep(Duration::from_millis(60));
        send_hotkey(UNDO).map(|()| String::new()).unwrap_or_else(|_| "It could not be taken back.".into())
    }));
    Ok(())
}

fn say(text: String, near: Near) -> u64 {
    show_bubble(Bubble { text, near, buttons: Vec::new(), stay: Some(Duration::from_secs(4)) })
}

/// A result with Undo at the user's mouse. `undo` returns what to say then, or nothing.
async fn offer_undo(text: String, undo: impl FnOnce() -> String + Send + 'static) {
    const STAY: Duration = Duration::from_secs(12);
    let id = show_bubble(Bubble { text, near: Near::Mouse, buttons: vec!["Undo".into()], stay: Some(STAY) });
    let start = Instant::now();
    while start.elapsed() < STAY {
        if bubble_answer(id).is_some() {
            hide_bubble(id);
            if let Ok(said) = tokio::task::spawn_blocking(undo).await && !said.is_empty() {
                say(said, Near::Mouse);
            }
            return;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Notices when the user takes the mouse or stops the job.
struct Hand {
    from: Option<(i32, i32)>,
    hub: Option<SteeringHub>,
    epoch: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ended {
    Taken,
    Stopped,
}

impl Hand {
    fn new(hub: Option<SteeringHub>) -> Self {
        Self { from: cursor_pos(), epoch: hub.as_ref().map(|h| h.cancel_epoch()), hub }
    }

    fn ended(&mut self) -> Option<Ended> {
        if self.hub.as_ref().map(|h| h.cancel_epoch()) != self.epoch {
            return Some(Ended::Stopped);
        }
        let now = cursor_pos();
        // Our own clicks also move it.
        if buadive_cursor::input::is_synthetic_pointer_active() {
            self.from = now;
        }
        far(self.from, now).then_some(Ended::Taken)
    }

    async fn wait(&mut self, time: Duration) -> Option<Ended> {
        let start = Instant::now();
        while start.elapsed() < time {
            if let Some(end) = self.ended() {
                return Some(end);
            }
            tokio::time::sleep(Duration::from_millis(15).min(time)).await;
        }
        self.ended()
    }
}

fn far(from: Option<(i32, i32)>, now: Option<(i32, i32)>) -> bool {
    matches!((from, now), (Some(a), Some(b)) if (a.0 - b.0).abs().max((a.1 - b.1).abs()) > TAKEN)
}

async fn do_rest(uia: &UiaEngine, args: &Value, hub: Option<SteeringHub>) -> Result<String> {
    let (changes, done) = if args.get("go_on").and_then(Value::as_bool) == Some(true) {
        let left = rest::LEFT.lock().take().ok_or_else(|| anyhow!("Nothing is left to do."))?;
        (left.changes, left.done)
    } else {
        let rule = rest::Rule::read(args)?;
        let mut others = OTHERS.lock();
        let all = others.as_ref().ok_or_else(|| anyhow!("There is no list of others here. Use your other tools."))?;
        // After a rule that does not work, the AI may give another one.
        let changes = rest::changes(&rule, all.items.clone(), &all.taken)?;
        *others = None;
        (changes, rest::Done::default())
    };
    *rest::LEFT.lock() = None;
    // A stop drops this future, but what was done has to be remembered, so it runs on its own.
    tokio::spawn(apply(uia.clone(), changes, done, hub)).await?
}

async fn apply(uia: UiaEngine, changes: Vec<rest::Change>, mut done: rest::Done, hub: Option<SteeringHub>) -> Result<String> {
    let _names = NoNamesLeft;
    let mut hand = Hand::new(hub);
    let shown: Vec<usize> = (0..changes.len()).filter(|i| changes[*i].item.at.is_some()).collect();
    let names = shown.iter().filter_map(|i| {
        let (c, r) = (&changes[*i], changes[*i].item.at?);
        Some(NewName { at: (r.left, r.top, r.right, r.bottom), old: c.item.old.clone(), new: c.new.clone() })
    });
    let show = show_new_names(names.collect());
    let many = (changes.len() > MANY).then(|| {
        let text = format!("{}. Move the mouse to stop.", rest::in_one_line(&changes));
        show_bubble(Bubble { text, near: Near::Mouse, buttons: Vec::new(), stay: Some(Duration::from_secs(5)) })
    });
    let look = if many.is_some() { Duration::from_millis(2600) } else { Duration::from_millis(650) };
    let mut ended = hand.wait(show + look).await;
    if let Some(id) = many {
        hide_bubble(id);
    }
    let vanish = |i: usize| if let Some(at) = shown.iter().position(|s| *s == i) { new_name_done(at) };
    let mut finished: HashSet<usize> = HashSet::new();
    let mut failed: Vec<String> = Vec::new();
    let files = matches!(changes[0].item.what, What::File(_));
    if files {
        let steps = rest::in_order(&changes);
        for (nr, (i, from, to)) in steps.iter().enumerate() {
            ended = ended.or_else(|| hand.ended());
            if ended.is_some() {
                for i in put_back_halves(&steps[nr..], &mut done) {
                    finished.remove(&i);
                }
                break;
            }
            match rest::rename(from, to) {
                Ok(()) => {
                    done.0.push((from.clone(), to.clone()));
                    finished.insert(*i);
                    vanish(*i);
                }
                Err(e) => failed.push(e.to_string()),
            }
            ended = hand.wait(Duration::from_millis(45)).await;
        }
    } else {
        for (i, change) in changes.iter().enumerate() {
            ended = ended.or_else(|| hand.ended());
            if ended.is_some() {
                break;
            }
            match fill(&uia, change).await {
                Ok(()) => {
                    finished.insert(i);
                    vanish(i);
                }
                Err(e) => failed.push(e.to_string()),
            }
            ended = hand.wait(Duration::from_millis(60)).await;
        }
    }
    let all = finished.len();
    let left: Vec<rest::Change> = changes.into_iter().enumerate().filter(|(i, _)| !finished.contains(i)).map(|(_, c)| c).collect();
    if ended.is_some() && !left.is_empty() && failed.is_empty() {
        *rest::LEFT.lock() = Some(rest::Left { changes: left, done });
        return Ok(if ended == Some(Ended::Taken) { YOU_HAVE_IT.into() } else { "Stopped.".into() });
    }
    if !failed.is_empty() && all == 0 {
        bail!("Nothing was changed: {}", failed[0]);
    }
    let count = done.0.iter().filter(|(_, to)| !is_between(to)).count().max(all);
    let mut text = match (files, count) {
        (true, 1) => "The other one is renamed.".into(),
        (true, 2) => "Both others are renamed.".into(),
        (true, n) => format!("All {n} are renamed."),
        (false, n) => format!("{n} are filled in."),
    };
    if !failed.is_empty() {
        text = format!("{count} are done. {} could not be changed: {}.", failed.len(), failed[0]);
    }
    if files {
        tokio::spawn(offer_undo(text.clone(), move || match done.undo() {
            0 => "Old names are back.".into(),
            n => format!("{n} could not get their old names back."),
        }));
    }
    Ok(text)
}

/// The new names go with the job, however it ends.
struct NoNamesLeft;

impl Drop for NoNamesLeft {
    fn drop(&mut self) {
        hide_new_names();
    }
}

fn is_between(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("~buadive-"))
}

/// Files that wait under a name of our own never stay like that. Returns which have their old name again.
fn put_back_halves(left: &[(usize, PathBuf, PathBuf)], done: &mut rest::Done) -> Vec<usize> {
    let mut back = Vec::new();
    for (i, between, to) in left.iter().filter(|(_, from, _)| is_between(from)) {
        let Some(at) = done.0.iter().position(|(_, now)| now == between) else { continue };
        let old = done.0[at].0.clone();
        if rest::rename(between, to).is_ok() {
            done.0.push((between.clone(), to.clone()));
        } else if rest::rename(between, &old).is_ok() {
            done.0.remove(at);
            back.push(*i);
        }
    }
    back
}

/// Writes into a cell or field: through accessibility if it can, else like the user would.
async fn fill(uia: &UiaEngine, change: &rest::Change) -> Result<()> {
    let What::Field(id) = &change.item.what else { bail!("This is no field") };
    if uia.set_value(id, &change.new).await.is_ok_and(|r| r.used_pattern) {
        return Ok(());
    }
    let r = change.item.at.ok_or_else(|| anyhow!("\"{}\" is out of sight", change.item.old))?;
    let (x, y) = r.center();
    buadive_cursor::mouse_click(0, x, y, false, false)?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let focused = uia.query_focused().await.ok().flatten();
    let field = focused.as_ref().is_some_and(|n| matches!(n.role.as_str(), "edit" | "combo") && !n.is_protected);
    ensure!(field, "\"{}\" cannot be written here", change.item.old);
    send_hotkey(if cfg!(target_os = "macos") { "cmd+a" } else { "ctrl+a" })?;
    buadive_cursor::type_unicode_text(&change.new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_hears_who_wants_to_be_told() {
        for yes in [
            "Tell me when this is finished", "Okay, let me know once the export is done.", "let me now when its finish", "Can you tell me when this video is ready?",
            "Notify me as soon as this download completes", "please ping me when it's done", "Kasih tahu kalau ini sudah selesai ya", "Niambie hii ikiisha",
            "Beri tahu saya saat unduhan selesai", "tell me if this is finished", "Let me know when that's complete",
        ] {
            assert_eq!(asks_to_be_told(yes), Sure::Yes, "{yes}");
        }
        for maybe in ["Tell me when this is finished and then open it", "Start the export and tell me when it is done"] {
            assert_eq!(asks_to_be_told(maybe), Sure::Maybe, "{maybe}");
        }
        for no in [
            "Tell me when you are finished", "Tell me the time", "Tell me what this means", "Tell me if it is over 20 dollars", "Open the finished file",
            "Tell me about the complete works", "Let me know what she thinks", "When is it done?",
        ] {
            assert_eq!(asks_to_be_told(no), Sure::No, "{no}");
        }
        assert!(stops_watching("Stop watching") && stops_watching("okay stop watching this please") && stops_watching("don't tell me when it's done"));
        assert!(!stops_watching("stop") && !stops_watching("I am watching a film"));
    }

    #[test]
    fn it_hears_what_should_hang_at_the_mouse() {
        for yes in [
            "Put this in my email", "put this there", "Can you paste this into the document?", "Copy that over there", "put this picture in my email please",
            "Drop this here", "Add this to my notes", "Taruh ini di email saya", "Weka hii hapa", "pick this up", "put dis in my e mail",
        ] {
            // "E mail" comes as two words from some recognisers.
            let heard = yes.replace("e mail", "email");
            assert_eq!(asks_to_carry(&heard), Sure::Yes, "{yes}");
        }
        for maybe in ["Put this in the email to Anna", "Add this to my cart", "Put this in my calendar", "Move this there", "Put the price of this in cell B2"] {
            assert_eq!(asks_to_carry(maybe), Sure::Maybe, "{maybe}");
        }
        for no in ["Put on some music", "Add milk to the list", "What is this", "Paste", "Copy the first line"] {
            assert_eq!(asks_to_carry(no), Sure::No, "{no}");
        }
    }

    #[test]
    fn it_hears_do_the_rest() {
        for yes in [
            "Do the rest like this one", "rename the others the same way", "Same for the rest", "do the remaining ones like this", "Do all the other files like this one",
            "Sisanya seperti ini", "Yang lain juga sama", "Fanya zilizobaki kama hii",
        ] {
            assert!(asks_for_the_rest(yes), "{yes}");
        }
        for no in ["Do the rest", "Take a rest", "I like this one", "Open the other window", "What do the others say"] {
            assert!(!asks_for_the_rest(no), "{no}");
        }
    }

    #[test]
    fn only_whole_sentences_are_done_at_once() {
        let mut event = SteerEvent::text_final("Tell me when you are finished", 6);
        assert!(local(&event).is_none());
        event.text = "Put this in my email".into();
        event.is_final = false;
        assert!(local(&event).is_none());
    }

    fn seen(role: &str, name: &str) -> SeenAt {
        let window = buadive_uia::WindowInfo { hwnd: 1, rect: Rect { left: 0, top: 0, right: 1200, bottom: 800 }, ..Default::default() };
        SeenAt { window, role: role.into(), name: name.into(), rect: Rect { left: 100, top: 100, right: 400, bottom: 300 }, ..Default::default() }
    }

    #[test]
    fn what_is_picked_up_fits_what_is_there() {
        let at = (200, 200);
        assert_eq!(load_of(&seen("text", "Apples"), at).unwrap(), Load::Text("Apples".into()));
        assert_eq!(load_of(&seen("img", "A chart"), at).unwrap(), Load::Picture((100, 100, 400, 300)));
        assert_eq!(load_of(&seen("custom", ""), at).unwrap(), Load::Picture((100, 100, 400, 300)));
        let marked = SeenAt { selected: "two words".into(), ..seen("img", "A chart") };
        assert_eq!(load_of(&marked, at).unwrap(), Load::Text("two words".into()));
        let whole = SeenAt { rect: Rect { left: 0, top: 0, right: 1200, bottom: 800 }, ..seen("pane", "") };
        assert_eq!(load_of(&whole, at).unwrap(), Load::Picture((0, 50, 420, 350)));
        assert!(load_of(&SeenAt { is_protected: true, ..seen("edit", "") }, at).is_err());
    }

    #[test]
    fn it_goes_only_where_something_can_be_written() {
        let node = |role: &str| UiNode { role: role.into(), ..Default::default() };
        let text = Load::Text("a".into());
        let file = Load::Files(vec!["a".into()]);
        assert_eq!(takes(&text, Some(&node("edit")), "chrome.exe"), Some(true));
        let browser = if cfg!(target_os = "macos") { "Google Chrome" } else { "chrome.exe" };
        assert_eq!(takes(&text, Some(&node("doc")), browser), Some(false));
        assert_eq!(takes(&text, Some(&node("doc")), "WINWORD.EXE"), Some(true));
        assert_eq!(takes(&text, Some(&node("btn")), "explorer.exe"), Some(false), "the taskbar, on the way to the email");
        assert_eq!(takes(&file, Some(&node("list")), "explorer.exe"), Some(true));
        assert_eq!(takes(&text, None, "game.exe"), None);
        assert_eq!(takes(&text, Some(&UiNode { is_protected: true, ..node("edit") }), "chrome.exe"), Some(false));
    }

    #[test]
    fn a_nudge_is_not_taking_the_mouse() {
        assert!(!far(Some((10, 10)), Some((40, 60))));
        assert!(far(Some((10, 10)), Some((10, 90))));
        assert!(!far(None, Some((10, 90))));
    }
}
