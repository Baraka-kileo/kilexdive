//! Gemini BYOK provider card, including the free-key request saver.

use super::super::*;
use super::ByokUi;

fn key_edit(s: &CompanionState) -> &TextEdit {
    &s.gemini_key_edit
}

fn key_edit_mut(s: &mut CompanionState) -> &mut TextEdit {
    &mut s.gemini_key_edit
}

fn url_edit(s: &CompanionState) -> &TextEdit {
    &s.gemini_url_edit
}

fn url_edit_mut(s: &mut CompanionState) -> &mut TextEdit {
    &mut s.gemini_url_edit
}

fn extras(s: &CompanionState, k: &Kit) -> El {
    let lang = s.lang();
    let filled = |edit: &TextEdit| !edit.text.trim().is_empty();
    // Show the keys in use and one empty field for the next.
    let shown = s.gemini_fallback_edits.iter().rposition(filled).map_or(1, |i| i + 2).min(GEMINI_FALLBACKS);
    let mut fallbacks = col().w_full().gap(6.)
        .child(field_label(tr(lang, "Fallback keys (optional). When a key reaches its limit or is refused, the next one takes over.")));
    for i in 0..shown {
        fallbacks = fallbacks.child(
            TextInput::new(&s.gemini_fallback_edits[i])
                .secure()
                .width(None)
                .placeholder(format!("{} {}", tr(lang, "Fallback key"), i + 1))
                .on_edit(move |s: &mut CompanionState| &mut s.gemini_fallback_edits[i])
                .on_change(|s: &mut CompanionState, _| s.reset_byok_test())
                .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
                .label(format!("{} {}", tr(lang, "Fallback key"), i + 1))
                .build(k)
                .key(format!("gemini-fallback-{i}")),
        );
    }
    fallbacks = fallbacks.child(
        Button::new(tr(lang, "Paste keys from clipboard"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut CompanionState| s.paste_gemini_keys())
            .build(k)
            .key("btn-paste-gemini-keys"),
    );
    let free_key = toggle_row(
        tr(lang, "Free Gemini key"),
        tr(lang, "Sends fewer requests by waiting for the end of your sentence, and asks another free model when one is at its limit. With Flash-Lite selected, Helium draws and plans complex tasks."),
        s.cfg_snapshot.api().gemini_free_key,
        "sw-gemini-free-key",
        |s: &mut CompanionState| {
            let api = s.cfg_snapshot.api_mut();
            api.gemini_free_key = !api.gemini_free_key;
            s.commit_config(true);
        },
        k,
    );
    col().w_full().gap(12.).child(fallbacks).child(free_key)
}

pub(super) const UI: ByokUi = ByokUi {
    key_label: "Gemini access key",
    key_placeholder: "AIza...",
    key_edit,
    key_edit_mut,
    endpoint_label: "Custom endpoint (optional)",
    url_placeholder: "https://generativelanguage.googleapis.com",
    url_edit: Some(url_edit),
    url_edit_mut: Some(url_edit_mut),
    url_note: None,
    presets: &[],
    extras,
};
