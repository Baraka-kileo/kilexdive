//! Which requests the quick brain is asked about, and what it is told. See `buadive_providers::quick`.
use buadive_core::SteerEvent;
use buadive_providers::{QuickAsk, QuickControl};
use buadive_uia::UiSnapshot;

/// Longer requests have more to them than one press.
const MOST_WORDS: usize = 14;

/// Words that never lead to one press, so asking would only cost tokens.
fn is_something_else(text: &str) -> bool {
    const STARTS: [&str; 24] = ["what", "why", "who", "when", "how", "explain", "tell", "type", "write", "draw", "read",
        "remember", "translate", "summarize", "summarise", "describe", "search", "remind", "teach", "which", "compare",
        "calculate", "say", "count"];
    let text = text.trim().to_lowercase();
    let first = text.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).unwrap_or("");
    STARTS.contains(&first)
}

/// The question for the quick brain, if this request may be a single press on this screen.
pub(crate) fn ask(input: &SteerEvent, snap: &UiSnapshot) -> Option<QuickAsk> {
    let words = input.text.split_whitespace().count();
    let spoken: Vec<String> = input.text.to_lowercase().split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty()).map(String::from).collect();
    // "This" and "here" mean the mouse, which it does not know about.
    if !crate::pointing::pointing_words(&spoken).is_empty() {
        return None;
    }
    if !input.is_final || !(1..=MOST_WORDS).contains(&words) || is_something_else(&input.text)
        || buadive_uia::is_self_process(&snap.window.process_name)
        || crate::agenda::actions_named(&input.text).is_some_and(|n| n > 1)
        || crate::local::location_query(&input.text).is_some()
    {
        return None;
    }
    let controls = controls(snap);
    (controls.len() >= 2).then(|| QuickAsk {
        request: input.text.trim().to_string(),
        window: snap.window.title.chars().take(80).collect(),
        controls,
    })
}

/// What can be pressed on this screen.
pub(crate) fn controls(snap: &UiSnapshot) -> Vec<QuickControl> {
    snap.nodes.iter()
        .filter(|n| n.is_interactive() && n.is_enabled && !n.is_protected && !n.rect.is_empty())
        .filter_map(|n| {
            let name = Some(n.name.trim()).filter(|s| !s.is_empty()).or(n.help.as_deref())?;
            let name: String = name.chars().take(80).collect();
            Some(QuickControl { id: n.id.clone(), what: format!("{} \"{}\"", n.role, name.replace(['\n', '"'], " ")) })
        })
        .collect()
}

/// The press itself. What our own rules call risky still goes through the main AI and its question.
pub(crate) fn press(id: &str, snap: &UiSnapshot) -> Option<crate::local::LocalLaunch> {
    let node = snap.nodes.iter().find(|n| n.id == id)?;
    let args = serde_json::json!({"id": node.id, "name": node.name});
    (!buadive_providers::always_needs_a_yes("click", &args) && !buadive_providers::is_consequential_step("click", &args))
        .then_some(crate::local::LocalLaunch { tool: "click", args, has_trailing_clause: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_uia::{Rect, UiNode};

    fn screen(names: &[(&str, &str, &str)]) -> UiSnapshot {
        UiSnapshot {
            nodes: names.iter().enumerate().map(|(i, (id, role, name))| UiNode {
                id: id.to_string(), role: role.to_string(), name: name.to_string(), is_enabled: true,
                rect: Rect { left: 0, top: i as i32 * 30, right: 90, bottom: i as i32 * 30 + 20 },
                ..Default::default()
            }).collect(),
            ..Default::default()
        }
    }

    fn said(text: &str) -> SteerEvent {
        SteerEvent::voice_final(text, text.split_whitespace().count())
    }

    #[test]
    fn short_requests_are_asked_about_and_longer_work_is_not() {
        let snap = screen(&[("e1", "btn", "Mute"), ("e2", "link", "Settings"), ("e3", "text", "Hello"), ("e4", "btn", "")]);
        let q = ask(&said("stop the alerts please"), &snap).unwrap();
        assert_eq!(q.controls.len(), 2, "only named controls that can be pressed");
        assert_eq!(q.controls[1].what, "link \"Settings\"");
        assert!(ask(&said("zima arifa"), &snap).is_some(), "any language");
        for text in ["what does this button do", "write a letter to my teacher", "click this", "open settings and then click save",
            "I would like you to find me three good laptops and put them all in a table for me"] {
            assert!(ask(&said(text), &snap).is_none(), "{text}");
        }
        let mut half = said("stop the");
        half.is_final = false;
        assert!(ask(&half, &snap).is_none(), "still speaking");
    }

    #[test]
    fn a_protected_field_is_never_named() {
        let mut snap = screen(&[("e1", "btn", "Next"), ("e2", "btn", "Back"), ("e3", "edit", "PIN")]);
        snap.nodes[2].is_protected = true;
        assert!(ask(&said("go on then"), &snap).unwrap().controls.iter().all(|c| c.id != "e3"));
    }

    #[test]
    fn risky_buttons_are_left_to_the_main_ai() {
        let snap = screen(&[("e1", "btn", "Send"), ("e2", "btn", "Mute")]);
        assert!(press("e1", &snap).is_none());
        assert_eq!(press("e2", &snap).unwrap().args["id"], "e2");
        assert!(press("e9", &snap).is_none());
    }
}
