//! The user's mouse, when it may not be touched and they ask for something only the mouse can do: writing with a
//! pen or drawing. Asking for it is the permission. It counts for that work, and for going on with it in the same app.
use parking_lot::Mutex;
use std::time::{Duration, Instant};

const GOES_ON: Duration = Duration::from_secs(10 * 60);
static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().replace('’', "'").split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// How many letters have to change to turn one word into the other.
fn apart(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (corner + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

fn is_about_the_mouse(text: &str) -> bool {
    const MOUSE: [&str; 12] = ["mouse", "souris", "ratón", "maus", "mausul", "fare", "fareyi", "farenizi", "mysz", "panya", "myszy", "rato"];
    words(text).iter().any(|w| MOUSE.contains(&w.as_str())) || ["鼠标", "マウス", "মাউস", "ماوس", "мыш"].iter().any(|m| text.to_lowercase().contains(m))
}

fn refuses(said: &[String]) -> bool {
    const NO: [&str; 16] = ["don't", "dont", "not", "no", "never", "without", "leave", "stop", "free", "nu", "non", "nein", "hapana", "usi", "nie", "why"];
    said.iter().any(|w| NO.contains(&w.as_str()))
}

/// A yes, also with one wrong letter. Only asked after a question.
fn agrees(said: &[String]) -> bool {
    const YES: [&str; 22] = ["yes", "yeah", "yep", "sure", "okay", "ok", "go", "do", "please", "da", "oui", "sí", "si", "ja", "evet", "ndiyo", "sawa", "tak", "sim", "да", "好", "是"];
    said.len() <= 8 && !refuses(said) && said.iter().any(|w| YES.contains(&w.as_str()) || w.chars().count() >= 3 && YES[..5].iter().any(|y| apart(w, y) <= 1))
}

/// Whether these words ask for a pen or a drawing. Someone who buys a pen does not.
fn asks_for_a_pen(text: &str, said: &[String]) -> bool {
    const PENS: [&str; 14] = ["pen", "pencil", "stylus", "brush", "handwriting", "handwrite", "handwritten", "stylo", "crayon", "stift", "kalamu", "pix", "kalem", "bolígrafo"];
    const SHOP: [&str; 9] = ["buy", "price", "prices", "order", "shop", "cheap", "cheapest", "cost", "amazon"];
    if said.iter().any(|w| SHOP.contains(&w.as_str())) { return false; }
    crate::harness::drawing_request(text) || said.iter().any(|w| PENS.contains(&w.as_str())) || text.to_lowercase().contains("by hand")
}

/// They say themselves that the mouse may be used.
fn lends_the_mouse(text: &str, said: &[String]) -> bool {
    const MAY: [&str; 10] = ["use", "using", "can", "may", "allow", "okay", "ok", "yes", "move", "take"];
    is_about_the_mouse(text) && !refuses(said) && !text.contains('?') && said.len() <= 14 && said.iter().any(|w| MAY.contains(&w.as_str()))
}

/// Whether this request needs the mouse and the user wants that. `asked` is what the app said just before.
fn wants(text: &str, asked: &str) -> bool {
    let said = words(text);
    if is_about_the_mouse(text) && refuses(&said) { return false; }
    asks_for_a_pen(text, &said) || lends_the_mouse(text, &said)
        || asked.contains('?') && (is_about_the_mouse(asked) || asks_for_a_pen(asked, &words(asked))) && agrees(&said)
}

/// May this task move the user's mouse, although it is to be left alone?
pub(crate) fn may_use_the_mouse(text: &str, asked: &str, app: &str) -> bool {
    let mut last = LAST.lock();
    if is_about_the_mouse(text) && refuses(&words(text)) {
        *last = None;
        return false;
    }
    if wants(text, asked) {
        *last = Some((app.to_owned(), Instant::now()));
        return true;
    }
    last.as_ref().is_some_and(|(at, when)| !app.is_empty() && at == app && when.elapsed() < GOES_ON)
}

/// "Continue writing" and "contune wirting" go on with something, so no button is meant.
pub(crate) fn goes_on_with_something(text: &str) -> bool {
    let said = words(text);
    said.len() >= 2 && said.first().is_some_and(|w| w.chars().count() >= 6 && apart(w, "continue") <= 2)
}

#[test]
fn asking_for_the_pen_is_the_permission() {
    for text in ["noo wirtisng pen like wi wirt e", "write liek dar the asner using the pen eg liek hwo wi r bara", "draw a house", "write it by hand", "okay now you can use my mouse", "okay now you cnaus emy mouse"] {
        assert!(wants(text, ""), "{text}");
    }
    for text in ["open YouTube", "find me a cheap pen", "what is the price of this pen", "don't use my mouse", "write it with the pen but leave my mouse alone", "is this mouse good?", "find a good mouse", "yes"] {
        assert!(!wants(text, ""), "{text}");
    }
    let asked = "Writing with the pen means drawing with your mouse. May I use the mouse for a short while? Say yes, and don't touch the mouse while I write.";
    for text in ["tes odit", "yes", "ok do it", "Yes"] { assert!(wants(text, asked), "{text}"); }
    for text in ["no", "not now", "open Spotify"] { assert!(!wants(text, asked), "{text}"); }
    assert!(!wants("yes", "Shall I send the mail?"));
}

#[test]
fn going_on_in_the_same_app_needs_no_new_permission() {
    assert!(may_use_the_mouse("write it with the pen", "", "notes"));
    assert!(may_use_the_mouse("contune wirting", "", "notes") && !may_use_the_mouse("open the news", "", "chrome"));
    assert!(!may_use_the_mouse("don't touch my mouse", "", "notes") && !may_use_the_mouse("continue", "", "notes"));
    assert!(goes_on_with_something("contune wirting") && !goes_on_with_something("continue") && !goes_on_with_something("open the next one"));
}
