//! Settings: one column, and every choice shows what it looks like.
use super::pages::{careful, level, wide};
use super::parts::*;
use super::*;

pub(super) const LOOK: usize = 0;
pub(super) const VOICE: usize = 1;
pub(super) const AI: usize = 2;
pub(super) const CONTROL: usize = 3;
pub(super) const PRIVACY: usize = 4;
pub(super) const START: usize = 5;

static SECTIONS: [(&str, &Icon, Tone); 6] =
    [("Appearance", &I_LOOK, Tone::Pink), ("Voice", &I_MIC, Tone::Orange), ("AI", &I_BRAIN, Tone::Violet), ("Control", &I_SAFE, Tone::Green), ("Privacy", &I_LOCK, Tone::Blue), ("Start and keys", &I_KEY, Tone::Grey)];

/// For the search: each setting, other words for it, and its section.
const FIND: [(&str, &str, usize); 41] = [
    ("Theme", "dark light windows look", LOOK), ("Colour", "color pink accent", LOOK), ("Show the pointer", "mouse cursor", LOOK), ("Pointer shape", "mouse cursor arrow dot pen", LOOK),
    ("Pointer size", "mouse cursor big small", LOOK), ("When it clicks", "effect ripple ring spark", LOOK), ("Where answers appear", "screen bar notch", LOOK), ("Answer text", "letters font size big", LOOK),
    ("Hide the bar", "notch island top black", LOOK), ("Large windows", "maximize full screen", LOOK),
    ("Speak answers", "talk mute aloud sound", VOICE), ("Voice", "woman man natural", VOICE), ("Voice speed", "fast slow", VOICE), ("Microphone", "headset input hear", VOICE),
    ("Language you speak", "speech model english russian indonesian", VOICE), ("I only speak English", "language accent", VOICE), ("Spell names from my screen", "correct words", VOICE),
    ("Listen when the app opens", "always on microphone", VOICE), ("Free memory when quiet", "ram unload idle", VOICE),
    ("Which AI", "claude chatgpt codex google gemini cursor provider sign in", AI), ("Model", "sonnet haiku gpt", AI), ("Thinking", "effort reasoning", AI), ("Quick helper", "small ai brain jev", AI),
    ("Accounts", "sign out second login", AI), ("Your own key", "api openai anthropic", AI),
    ("How careful", "ask full control confirm permission", CONTROL), ("Wait for my hands", "mouse pause", CONTROL), ("Leave my mouse alone", "pointer independent", CONTROL),
    ("Start before it finishes thinking", "faster stream", CONTROL), ("Start while I type", "typing live", CONTROL), ("Notice changes on the screen", "watch follow", CONTROL), ("Number the buttons", "marks small models", CONTROL),
    ("Apps it never looks at", "private bank password hide", PRIVACY), ("Forget everything", "memory history clear delete", PRIVACY),
    ("Keys to call it", "shortcut hotkey keyboard", START), ("Start with Windows", "startup boot login", START), ("Keep running when closed", "tray close", START),
    ("Carry on when the internet is back", "network connection offline", START), ("Check the internet", "network speed", START), ("Update", "version new", START), ("Set-up", "welcome start again", START),
];

/// Turns one saved setting on or off.
macro_rules! flip {
    ($($field:tt)+) => { |s: &mut CompanionState| { s.cfg_snapshot.$($field)+ = !s.cfg_snapshot.$($field)+; s.commit_config(true); } };
}

/// Copies what "Use the best settings for me" may change: never the AI, accounts, keys, microphone, language or private apps.
fn copy_choices(from: &AppConfig, to: &mut AppConfig) {
    macro_rules! same { ($($field:ident),+) => { $(to.$field = from.$field.clone();)+ } }
    same!(theme, accent, animate_cursor, pointer_size, pointer_shape, click_effect, answers_on_screen, large_answers, hide_notch, maximize_windows,
        confirm_dialog_enabled, wait_for_my_hands, pointer_independent_mode, streaming_execution, dom_event_steering, set_of_mark_enabled,
        network_health_monitoring, close_to_tray);
    to.voice.speak_answers = from.voice.speak_answers;
    to.voice.speaking_rate = from.voice.speaking_rate;
    to.voice.contextual_correction = from.voice.contextual_correction;
    to.voice.idle_unload_secs = from.voice.idle_unload_secs;
}

pub(super) fn page(s: &CompanionState, k: &Kit) -> El {
    let wanted = s.p.settings_find.text.trim().to_lowercase();
    let find = TextInput::new(&s.p.settings_find).width(None).height(40.).placeholder("Search").on_edit(|s: &mut CompanionState| &mut s.p.settings_find)
        .build(k).label("Search settings");
    let nav = col().w(208.).gap(3.).child(el().pl(6.).pb(14.).child(h1("Settings"))).child(find).child(el().h(7.))
        .children(SECTIONS.iter().enumerate().map(|(i, &(name, ic, tone))| {
            let on = s.settings_page == i && wanted.is_empty();
            row().key(format!("section-{i}")).w_full().h(42.).px(12.).gap(11.).items_center().radius(11.).role("button").label(name)
                .fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() })
                .on_press(move |s: &mut CompanionState| { s.settings_page = i; s.p.settings_find = TextEdit::new(""); s.p.sure = None; })
                .child(badge(ic, tone, 25.))
                .child(say(name, 14., if on { 600. } else { 480. }, if on { text_primary() } else { text_muted() }))
        }));
    let (heading, inside) = if wanted.is_empty() {
        let at = s.settings_page.min(START);
        (SECTIONS[at].0, match at { LOOK => look(s, k), VOICE => voice(s, k), AI => ai(s, k), CONTROL => control(s, k), PRIVACY => privacy(s, k), _ => start(s, k) })
    } else {
        let found: Vec<_> = FIND.iter().filter(|(name, more, _)| wanted.split_whitespace().all(|w| name.to_lowercase().contains(w) || more.contains(w))).collect();
        ("Search", if found.is_empty() { quiet("Nothing found. Try another word.") } else {
            group(found.into_iter().map(|&(name, _, at)| row().key(format!("found-{name}")).w_full().py(13.).gap(12.).items_center().role("button").label(name)
                .on_press(move |s: &mut CompanionState| { s.settings_page = at; s.p.settings_find = TextEdit::new(""); })
                .child(say(name, 14.5, 560., text_primary()).grow(1.)).child(quiet(SECTIONS[at].0)).child(icon(&I_GO, 16.).color(text_muted()))))
        })
    };
    let best = if s.p.before.is_some() {
        button(Kind::Plain, None, "Undo", "best-undo", |s| if let Some(old) = s.p.before.take() {
            copy_choices(&old, &mut s.cfg_snapshot);
            s.commit_config(true);
            s.toast = Some("Your own choices are back".into());
        })
    } else {
        button(Kind::Plain, None, "Use the best settings for me", "best", |s| {
            s.p.before = Some(s.cfg_snapshot.clone());
            copy_choices(&AppConfig::default(), &mut s.cfg_snapshot);
            s.commit_config(true);
            s.toast = Some("Done. Your AI, microphone and keys stayed as they were.".into());
        })
    };
    row().w_full().grow(1.).shrink().min_h(0.).justify_center()
        .child(row().h_full().grow(1.).shrink().min_w(0.).max_w(980.).pl(28.).gap(8.).child(nav.pt(30.))
            .child(col().key(format!("settings-{heading}")).grow(1.).shrink().min_w(0.).h_full().px(22.).pt(30.).pb(44.).gap(14.).scroll(ScrollSpec::default())
                .child(row().w_full().items_center().gap(12.).child(say(heading, 20., 620., text_primary()).grow(1.)).child(best))
                .child(inside)))
}

fn sections(all: impl IntoIterator<Item = El>) -> El { col().w_full().gap(14.).children(all) }

/// A small screen with the bar at the top and a paper below it.
fn small_screen(inside: impl IntoIterator<Item = El>) -> El {
    let line = |y: f32, w: f32| el().size(w, 3.).radius(1.5).fill(text_dim().alpha(0.55)).absolute(12., y);
    el().size(118., 70.).radius(7.).fill(bg_elevated()).clip_rounded(7.).child(el().size(62., 50.).radius(4.).fill(bg_surface()).absolute(6., 26.))
        .children([line(34., 44.), line(42., 50.), line(50., 36.)]).children(inside)
}
fn small_bar(words: &str) -> El {
    let wide = if words.is_empty() { 30. } else { 78. };
    row().size(wide, 14.).px(4.).gap(4.).items_center().radius(7.).fill(Color::srgb(0)).child(face(9., Mood::Calm))
        .children((!words.is_empty()).then(|| text(words.to_owned()).font(inter_style(7.5, 560.).lh(10.)).color(Color::srgb(0xFFFFFF)))).absolute((118. - wide) / 2., 5.)
}

fn look(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    // A number from a newer version shows as the usual choice.
    let known = |saved: u8, usual: usize| if saved < 4 { usize::from(saved) } else { usual };
    let (shape, size, effect) = (known(c.pointer_shape, 0), known(c.pointer_size, 1), known(c.click_effect, 0));
    let half = |dark: bool, w: f32| col().size(w, 62.).fill(Color::srgb(if dark { 0x151116 } else { 0xFFFFFF })).px(9.).py(11.).gap(7.)
        .child(el().size(w * 0.6, 5.).radius(2.5).fill(Color::srgb(if dark { 0x453D47 } else { 0xDCD5DE }))).child(el().size(w * 0.4, 5.).radius(2.5).fill(Color::srgb(if dark { 0x453D47 } else { 0xDCD5DE })))
        .child(el().size(w * 0.5, 9.).radius(4.5).fill(accent()));
    let framed = |inside: El| inside.radius(8.).clip_rounded(8.).border(1., border_strong());
    let themes = [("Dark", framed(half(true, 104.))), ("Light", framed(half(false, 104.))), ("Same as Windows", framed(row().child(half(true, 52.)).child(half(false, 52.))))];
    let colours = row().flex_wrap().gap(16.).children(buadive_cursor::style::ACCENTS.iter().enumerate().map(|(i, a)| {
        let on = buadive_cursor::style::accent_index(&c.accent) == i;
        let (r, g, b) = if is_dark() { a.light } else { a.main };
        let color = Color::srgb_u8(r, g, b);
        col().key(format!("colour-{i}")).items_center().gap(6.).role("button").label(a.name)
            .on_press(move |s: &mut CompanionState| { s.cfg_snapshot.accent = buadive_cursor::style::ACCENTS[i].name.into(); s.commit_config(true); })
            .child(row().size(46., 46.).center().radius(23.).border(2.5, if on { color } else { Color::TRANSPARENT }).hover_border(color.alpha(0.5)).child(el().size(34., 34.).radius(17.).fill(color)))
            .child(say(a.name, 12.5, if on { 600. } else { 460. }, if on { text_primary() } else { text_muted() }))
    }));
    let mut pointing = vec![switch("Show the pointer", "You see where it is working.", c.animate_cursor, "sw-cursor", flip!(animate_cursor), k)];
    if c.animate_cursor {
        pointing.push(setting("Pointer", "", tiles("shape", shape, 84., buadive_cursor::style::POINTER_SHAPES.into_iter().enumerate().map(|(i, name)| (name, pointer(i, 46.))), |s, i| {
            s.cfg_snapshot.pointer_shape = i as u8;
            s.commit_config(true);
            buadive_cursor::show_pointer_sample();
        })));
        pointing.push(setting("Size", "", tiles("size", size, 92., buadive_cursor::style::POINTER_SIZES.into_iter().zip([24., 34., 50., 72.]).map(|(name, z)| (name, pointer(shape, z))), |s, i| {
            s.cfg_snapshot.pointer_size = i as u8;
            s.commit_config(true);
            buadive_cursor::show_pointer_sample();
        })));
        pointing.push(setting("When it clicks", "Choose one and it plays beside your mouse.", tiles("click", effect, 84., buadive_cursor::style::CLICK_EFFECTS.into_iter().enumerate().map(|(i, name)| (name, click_look(shape, i))), |s, i| {
            s.cfg_snapshot.click_effect = i as u8;
            s.commit_config(true);
            buadive_cursor::show_pointer_sample();
        })));
    }
    let bubble = row().px(6.).py(4.).radius(5.).fill(accent()).child(text("Your answer").font(inter_style(7.5, 600.).lh(10.)).color(on_accent())).absolute(58., 48.);
    sections([
        group([setting("Theme", "", tiles("theme", match c.theme.as_str() { "light" => 1, "windows" => 2, _ => 0 }, 84., themes, |s, i| {
            s.cfg_snapshot.theme = ["dark", "light", "windows"][i].into();
            s.commit_config(true);
            s.show_theme();
        })), setting("Colour", "The face, the pointer, arrows and marks.", colours)]),
        group(pointing),
        group([
            setting("Where answers appear", "", tiles("answers", usize::from(!c.answers_on_screen), 92., [("Beside my work", small_screen([small_bar(""), bubble])), ("Only in the bar", small_screen([small_bar("Your answer")]))], |s, i| {
                s.cfg_snapshot.answers_on_screen = i == 0;
                s.commit_config(true);
            })),
            setting("Answer text", "", tiles("letters", usize::from(c.large_answers), 72., [("Normal", say("Your summary is ready", 13., 560., text_primary())), ("Large", say("Your summary is ready", 17., 560., text_primary()))], |s, i| {
                s.cfg_snapshot.large_answers = i == 1;
                s.commit_config(true);
            })),
            beside("See an example", "A pretend answer appears on your screen.", button(Kind::Plain, Some(&I_PLAY), "Show it", "look-example", |_| {
                buadive_cursor::show_caption(LOOK_SAMPLE, buadive_cursor::reading_time(LOOK_SAMPLE));
            })),
        ]),
        group([
            switch("Hide the bar", "Takes the black bar at the top away. Your keys and Esc still work.", c.hide_notch, "sw-hide-notch", flip!(hide_notch), k),
            switch("Large windows", "Windows it works in fill the screen.", c.maximize_windows, "sw-maximize-windows", flip!(maximize_windows), k),
        ]),
    ])
}

/// A small button with one voice. One press plays it and uses it.
fn voice_chip(s: &CompanionState, id: &'static str, name: String) -> El {
    let on = s.cfg_snapshot.voice.natural_voice == id;
    let ink = if on { on_accent() } else { text_primary() };
    row().key(format!("voice-{id}")).h(38.).px(13.).gap(6.).center().radius(10.).role("button").label(name.clone())
        .fill(if on { accent() } else { bg_elevated() }).hover(if on { accent() } else { bg_hover() })
        .on_press(move |s: &mut CompanionState| s.pick_voice(id))
        .child(icon(if on { &I_OK } else { &I_PLAY }, 15.).color(ink)).child(say(name, 13., 540., ink))
}

/// The microphones of this computer, of which one is used.
pub(super) fn microphones(s: &CompanionState) -> El {
    let all = std::iter::once(None).chain(s.input_devices.iter().cloned().map(Some));
    col().w_full().gap(5.).children(all.enumerate().map(|(i, device)| {
        let on = self_mic_matches(&s.cfg_snapshot.voice.input_device, device.as_deref());
        let name = device.clone().unwrap_or_else(|| "Choose for me".into());
        row().key(format!("mic-{i}")).w_full().px(13.).py(9.).gap(10.).items_center().radius(10.).role("button").label(name.clone())
            .fill(if on { accent().alpha(0.13) } else { bg_elevated().alpha(0.6) }).border(1., if on { accent() } else { Color::TRANSPARENT }).hover(if on { accent().alpha(0.17) } else { bg_hover() })
            .on_press(move |s: &mut CompanionState| s.select_microphone(device.clone()))
            .child(icon(if on { &I_OK } else { &I_MIC }, 16.).color(if on { accent() } else { text_muted() })).child(say(name, 13.5, 500., text_primary()).truncate().shrink().min_w(0.))
    }))
}

pub(super) fn languages(s: &CompanionState) -> El {
    let names = SpeechModel::ALL.map(|m| match m {
        SpeechModel::Cohere2Nano => "14 languages",
        SpeechModel::Moonshine => "English",
        SpeechModel::GigaAm => "Russian, English",
        SpeechModel::Qwen3Asr => "Indonesian, English",
    });
    chips(names, SpeechModel::ALL.iter().position(|m| *m == s.speech_model), "language", |s, i| s.choose_speech_model(SpeechModel::ALL[i]))
}

fn voice(s: &CompanionState, k: &Kit) -> El {
    let v = &s.cfg_snapshot.voice;
    let mut speaking = vec![switch("Speak answers", "Turn it off to only read them.", v.speak_answers, "sw-speak-answers", |s: &mut CompanionState| {
        s.cfg_snapshot.voice.speak_answers = !s.cfg_snapshot.voice.speak_answers;
        if !s.cfg_snapshot.voice.speak_answers { buadive_voice::stop_speaking(); }
        s.commit_config(true);
    }, k)];
    if v.speak_answers {
        let mut voices = row().w_full().flex_wrap().gap(8.).child(voice_chip(s, "", "Windows".into()));
        if s.natural_ready && s.natural_installing.is_none() {
            for (ids, name) in [(["F1", "F2", "F3", "F4", "F5"], "Woman"), (["M1", "M2", "M3", "M4", "M5"], "Man")] {
                for (i, id) in ids.into_iter().enumerate() { voices = voices.child(voice_chip(s, id, format!("{name} {}", i + 1))); }
            }
        }
        speaking.push(setting("Voice", "Press one to hear it and use it.", voices));
        if let Some(percent) = s.natural_installing {
            speaking.push(beside("Natural voices", "On the way. You can go on working.", quiet(format!("{percent}%"))));
        } else if !s.natural_ready {
            speaking.push(beside("Natural voices", "They sound like a person. Free, and they work without the internet. They speak English.",
                button(Kind::Plain, None, &format!("Download, {} MB", crate::install::natural_voice_mb()), "natural-voice", |s| s.install_natural_voice())));
        }
        speaking.push(beside("Speed", "Let go to hear it.", row().items_center().gap(12.).child(say(format!("{:.2}×", v.speaking_rate), 13.5, 560., text_primary()))
            .child(Slider::new("slider-voice-speed", v.speaking_rate).range(0.8..=1.6).step(0.05).label("Voice speed").hide_label().value_text(format!("{:.2} times", v.speaking_rate))
                .on_change(|s: &mut CompanionState, speed: f32, done: bool| {
                    s.cfg_snapshot.voice.speaking_rate = speed;
                    if done {
                        s.commit_config(true);
                        buadive_voice::play_sample(&s.cfg_snapshot.voice.natural_voice);
                    }
                }).build(k))));
    }
    const IDLE: [u64; 5] = [60, 300, 900, 1800, 0];
    let idle = IDLE.iter().position(|&secs| secs == v.idle_unload_secs).unwrap_or(1);
    let hearing = if s.voice_ui.listening { "It hears you now. Speak, and the bars move." } else { "Off. Press Talk and speak, and the bars move." };
    let mic = [
        setting("Microphone", hearing, col().w_full().gap(12.)
            .child(row().gap(14.).items_center().child(level(s, 32.)).child(button(Kind::Plain, Some(&I_MIC), if s.voice_ui.listening { "Turn off" } else { "Talk" }, "voice-talk", |s| s.toggle_voice()))
                .child(button(Kind::Bare, None, "Look for new ones", "voice-refresh", |s| s.refresh_microphones())))
            .child(microphones(s))),
        setting("Language you speak", "Your voice is understood on this computer.", col().w_full().gap(12.).items_start().child(languages(s)).child(voice_setup(s))),
        switch("I only speak English", "Stops short sounds from being heard as another language.", v.english_only, "sw-english-only", flip!(voice.english_only), k),
        switch("Spell names from my screen", "So names of apps and people are written correctly.", v.contextual_correction, "sw-ctx-corr", flip!(voice.contextual_correction), k),
        switch("Listen when the app opens", "The microphone starts at once.", v.always_listening, "sw-always-listen", |s: &mut CompanionState| {
            s.cfg_snapshot.voice.always_listening = !s.cfg_snapshot.voice.always_listening;
            if let Some(deps) = &s.deps {
                if s.cfg_snapshot.voice.always_listening { deps.voice.start_listening(); } else { deps.voice.stop_listening(); }
            }
            s.commit_config(true);
        }, k),
        setting("Free memory when quiet", "It loads again by itself when you talk.", chips(["1 min", "5 min", "15 min", "30 min", "Never"], Some(idle), "idle", |s, i| {
            s.cfg_snapshot.voice.idle_unload_secs = IDLE[i];
            s.commit_config(true);
            if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
        })),
    ];
    #[cfg(target_os = "macos")]
    let mic = mic.into_iter().chain([beside("Voice Isolation", "Leaves out other people and noise. Start listening first.", button(Kind::Plain, None, "Open", "mic-modes", |_| buadive_voice::show_microphone_modes()))]);
    sections([group(speaking), group(mic)])
}

/// The names people know.
pub(super) fn known_as(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Codex => "ChatGPT",
        ProviderKind::Antigravity => "Google",
        ProviderKind::OpenAiByok => "OpenAI key",
        ProviderKind::AnthropicByok => "Anthropic key",
        ProviderKind::GeminiByok => "Gemini key",
        other => other.short_name(),
    }
}

/// All AIs as choices, the best known first, and how to sign in to the chosen one.
pub(super) fn which_ai(s: &CompanionState, k: &Kit, short: bool) -> El {
    use ProviderKind::*;
    let first = [Claude, Codex, Antigravity, OpenCode, Cursor];
    let mut kinds: Vec<ProviderKind> = first.iter().cloned().chain(ProviderKind::all().iter().filter(|x| !first.contains(x)).cloned()).collect();
    if short && !s.p.more { kinds.retain(|x| first[..4].contains(x) || *x == s.cfg_snapshot.provider); }
    let tile = |kind: &ProviderKind| {
        let p = s.providers.iter().find(|p| &p.kind == kind);
        let note = if kind.is_byok() { "Pay as you go" } else { match p {
            Some(p) if p.signed_in == Some(true) => "Signed in",
            Some(p) if p.installed && p.signed_in == Some(false) => "Sign in",
            Some(p) if p.installed => "Ready",
            Some(_) => match kind { OpenCode => "Free models", _ => "Not set up yet" },
            None => "Looking…",
        } };
        let to = kind.clone();
        wide(format!("ai-{}", kind.id()), known_as(kind), note, &s.cfg_snapshot.provider == kind, move |s: &mut CompanionState| {
            let id = s.cfg_snapshot.account_id(&to);
            s.choose_account(to.clone(), id);
        })
    };
    let across = if short { 2 } else { 3 };
    let mut all = col().w_full().gap(9.).children(kinds.chunks(across).map(|line| {
        row().w_full().gap(9.).children(line.iter().map(&tile)).children((line.len()..across).map(|_| el().grow(1.).flex_basis(0.).min_w(0.).px(15.)))
    }));
    if short { all = all.child(row().child(button(Kind::Bare, None, if s.p.more { "Show fewer" } else { "I have another one" }, "ai-more", |s| s.p.more = !s.p.more))); }
    all = all.child(accounts::picker(s, k, &s.cfg_snapshot.provider, "model"));
    if s.cfg_snapshot.provider.is_byok() { return all.child(build_byok_config_section(s, k)); }
    let Some(p) = s.providers.iter().find(|p| p.kind == s.cfg_snapshot.provider) else { return all };
    let note = s.connection_note.as_deref().unwrap_or(
        if p.signed_in == Some(true) { p.account_email.as_deref().unwrap_or("Signed in and ready.") }
        else if p.signed_in == Some(false) { "Sign in to connect your account." }
        else if p.installed { "It is on this computer and ready." }
        else if crate::dependencies::package(&p.kind).is_some() { crate::dependencies::INSTALL_NOTE }
        else { "Follow the guide, then look for models again." });
    all.child(row().w_full().pt(3.).gap(12.).items_center().child(quiet(note).wrap().grow(1.).shrink().min_w(0.)).child(accounts::controls(s, p, k, "selected")))
}

fn ai(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let active = s.providers.iter().find(|p| p.kind == c.provider);
    let models: Vec<ModelInfo> = active.map(|p| p.models.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| fallback_models(&c.provider));
    let efforts: Vec<ReasoningEffort> = if c.provider.is_byok() { Vec::new() } else {
        let named = |all: &Vec<String>| all.iter().filter_map(|e| ReasoningEffort::from_str_loose(e)).collect::<Vec<_>>();
        models.iter().find(|m| m.id == c.model).map(|m| named(&m.supported_efforts)).or_else(|| active.map(|p| named(&p.effort_levels)))
            .unwrap_or_else(|| vec![ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High, ReasoningEffort::XHigh])
    };
    let shown = if s.p.more { 60 } else { 6 };
    let mut names = row().w_full().flex_wrap().gap(8.);
    let chosen_first = models.iter().filter(|m| m.id == c.model).chain(models.iter().filter(|m| m.id != c.model));
    for m in chosen_first.take(shown) {
        let (on, id, can) = (m.id == c.model, m.id.clone(), m.supported_efforts.clone());
        let ink = if on { on_accent() } else { text_primary() };
        names = names.child(row().key(format!("model-{}", m.id)).h(38.).px(14.).center().radius(10.).role("button").label(m.name.clone())
            .fill(if on { accent() } else { bg_elevated() }).hover(if on { accent() } else { bg_hover() })
            .on_press(move |s: &mut CompanionState| {
                s.cfg_snapshot.model = id.clone();
                s.model_edit = TextEdit::new(&id);
                if !can.is_empty() && !can.iter().any(|e| e.eq_ignore_ascii_case(s.cfg_snapshot.reasoning_effort.as_str())) {
                    if let Some(first) = can.first().and_then(|e| ReasoningEffort::from_str_loose(e)) { s.cfg_snapshot.reasoning_effort = first; }
                }
                s.commit_config(true);
                s.prewarm_selected_provider();
            })
            .child(say(m.name.clone(), 13., 540., ink)));
    }
    let mut thinking = vec![setting("Which AI", "Use the one you already pay for, or a free one.", which_ai(s, k, false)), setting("Model", "Small ones are fast, large ones are smart.", names)];
    if efforts.len() > 1 {
        let picks = row().gap(3.).px(3.).py(3.).radius(11.).fill(bg_elevated()).self_start().children(efforts.into_iter().map(|e| {
            let on = e == c.reasoning_effort;
            row().key(format!("effort-{}", e.as_str())).h(34.).px(15.).center().radius(8.).role("button").label(e.label()).fill(if on { bg_chosen() } else { Color::TRANSPARENT }).hover(if on { bg_chosen() } else { bg_hover() })
                .on_press(move |s: &mut CompanionState| { s.cfg_snapshot.reasoning_effort = e; s.commit_config(true); s.prewarm_selected_provider(); })
                .child(say(match e { ReasoningEffort::Low => "Quick", ReasoningEffort::Medium => "Normal", ReasoningEffort::High => "Deep", ReasoningEffort::XHigh => "Deepest" }, 13., if on { 600. } else { 460. }, if on { text_primary() } else { text_muted() }))
        }));
        thinking.push(setting("Thinking", "Quick is best for most tasks, and uses the least of your plan.", picks));
    }
    let mut all = vec![group(thinking), group([quick_helper(s, k)])];
    all.push(row().child(button(Kind::Bare, Some(if s.p.more { &I_DOWN } else { &I_GO }), if s.p.more { "Show less" } else { "More: all models, accounts, exact name" }, "ai-more", |s| s.p.more = !s.p.more)));
    if s.p.more {
        let exact = TextInput::new(&s.model_edit).width(None).height(40.).on_edit(|s: &mut CompanionState| &mut s.model_edit)
            .on_blur(|s: &mut CompanionState, _| { s.commit_config(true); s.prewarm_selected_provider(); }).build(k).label("Exact model name");
        all.push(group([
            setting("Exact model name", "Only if you know it.", exact),
            beside("Look for new models", "Asks each AI on this computer what it has.", button(Kind::Plain, None, if s.discovering_providers { "Looking…" } else { "Look now" }, "ai-look", |s| if !s.discovering_providers { s.trigger_provider_discovery(true) })),
            el().w_full().py(14.).child(accounts::panel(s, k)),
        ]));
        all.push(group(s.providers.iter().filter(|p| !p.kind.is_byok()).map(|p| {
            let state = if p.signed_in == Some(true) { "Signed in" } else if p.installed { "On this computer" } else { "Not set up" };
            beside(known_as(&p.kind), &c.account(&p.kind).map_or(state.to_owned(), |a| format!("{state}, account {}", a.name)), accounts::controls(s, p, k, "roster"))
        })));
    }
    sections(all)
}

/// Who presses simple buttons and tells if talk is meant for the app, with the key it needs and a test.
fn quick_helper(s: &CompanionState, k: &Kit) -> El {
    use buadive_core::QuickBrain;
    let brain = s.cfg_snapshot.quick_brain;
    let about = match brain {
        QuickBrain::Off => "No small AI. Talk near you may get into a task.",
        QuickBrain::Included => "A small Claude, on your Claude sign-in. No other company gets anything.",
        QuickBrain::Google => "Google gets your short requests, button names, and unclear sentences heard near you, never pictures. With a free key, Google may use them to improve its products.",
        QuickBrain::Jev => "Jev (TypeSafe) gets your short requests, button names, and unclear sentences heard near you, never pictures. It costs a little per use.",
    };
    let mut inside = col().w_full().gap(11.).child(chips(["Off", "Claude", "Google", "Jev"], QuickBrain::ALL.iter().position(|b| *b == brain), "quick", |s, i| {
        s.cfg_snapshot.quick_brain = QuickBrain::ALL.get(i).copied().unwrap_or_default();
        s.quick_result = None;
        s.commit_config(true);
    }));
    let key = match brain {
        QuickBrain::Google => Some(TextInput::new(&s.quick_google_edit).secure().width(None).placeholder("Your Google AI Studio key")
            .on_edit(|s: &mut CompanionState| &mut s.quick_google_edit).on_blur(|s: &mut CompanionState, _| s.commit_config(true)).build(k).label("Google key")),
        QuickBrain::Jev => Some(TextInput::new(&s.quick_jev_edit).secure().width(None).placeholder("Your TypeSafe key")
            .on_edit(|s: &mut CompanionState| &mut s.quick_jev_edit).on_blur(|s: &mut CompanionState, _| s.commit_config(true)).build(k).label("Jev key")),
        _ => None,
    };
    inside = inside.children(key);
    let (note, color) = match &s.quick_result {
        Some((ok, words)) => (words.clone(), if *ok { good() } else { bad() }),
        None => (about.to_owned(), text_muted()),
    };
    inside = inside.child(say(note, 13.5, 450., color).wrap());
    if brain != QuickBrain::Off {
        let report = s.deps.as_ref().map(|d| d.harness.providers.quick.report(&s.cfg_snapshot)).unwrap_or_default();
        inside = inside.child(row().w_full().gap(12.).items_center()
            .child(button(Kind::Plain, None, if s.quick_testing { "Testing…" } else { "Test it" }, "quick-test", |s| s.test_quick_brain()))
            .child(quiet(report).wrap().grow(1.).shrink().min_w(0.)));
    }
    setting("Quick helper", "A small, fast AI. It presses simple buttons, and ignores talk that is not meant for it.", inside)
}

fn control(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    sections([
        group([setting("How careful should it be?", "", careful(s))]),
        group([
            switch("Wait for my hands", "When you use the mouse or type, it pauses, then goes on.", c.wait_for_my_hands, "sw-override", flip!(wait_for_my_hands), k),
            switch("Leave my mouse alone", "It never moves your own mouse. Some tasks will not work.", c.pointer_independent_mode, "sw-ptr-indep", flip!(pointer_independent_mode), k),
        ]),
        group([
            switch("Start before it finishes thinking", "Faster.", c.streaming_execution, "sw-stream-exec", flip!(streaming_execution), k),
            switch("Start while I type", "It gets ready after three words.", s.live_word_steer, "sw-3word", |s: &mut CompanionState| s.live_word_steer = !s.live_word_steer, k),
            switch("Notice changes on the screen", "It looks again when something moves.", c.dom_event_steering, "sw-dom", flip!(dom_event_steering), k),
            switch("Number the buttons for the AI", "Helps small models click the right thing.", c.set_of_mark_enabled, "sw-som", flip!(set_of_mark_enabled), k),
        ]),
    ])
}

fn privacy(s: &CompanionState, k: &Kit) -> El {
    let apps = row().w_full().flex_wrap().gap(8.).children(s.cfg_snapshot.excluded_apps.iter().map(|app| {
        let gone = app.clone();
        row().key(format!("private-{app}")).h(36.).px(13.).gap(7.).center().radius(10.).fill(accent().alpha(0.14)).hover(bg_hover()).role("button").label(format!("Remove {app}"))
            .on_press(move |s: &mut CompanionState| { s.cfg_snapshot.excluded_apps.retain(|a| *a != gone); s.commit_config(true); })
            .child(say(app.clone(), 13., 540., text_primary())).child(icon(&I_CROSS, 13.).color(text_muted()))
    }));
    let add = |s: &mut CompanionState| {
        let app = s.p.private.text.trim().to_lowercase();
        // One letter would fit nearly every window.
        if app.chars().count() < 3 { s.toast = Some("Write at least three letters of the app’s name".into()); return; }
        if !s.cfg_snapshot.excluded_apps.contains(&app) { s.cfg_snapshot.excluded_apps.push(app); s.commit_config(true); }
        s.p.private = TextEdit::new("");
    };
    let name = TextInput::new(&s.p.private).width(None).height(40.).placeholder("Name of an app or website").on_edit(|s: &mut CompanionState| &mut s.p.private)
        .on_submit(move |s: &mut CompanionState, _| add(s)).build(k).label("Name of an app or website");
    let sure = s.p.sure.as_deref() == Some("everything");
    let forget = button(if sure { Kind::Main } else { Kind::Plain }, None, if sure { "Yes, forget it all" } else { "Forget everything" }, "forget", |s| {
        if s.p.sure.take().as_deref() == Some("everything") {
            s.clear_memory();
            s.p.tasks = buadive_core::activity::list();
        } else { s.p.sure = Some("everything".into()); }
    });
    sections([
        group([setting("Apps it never looks at", "It does not read or take pictures of these. Your bank is a good one to add.", col().w_full().gap(13.).child(apps)
            .child(row().w_full().gap(9.).items_center().child(el().grow(1.).shrink().min_w(0.).child(name)).child(button(Kind::Plain, Some(&I_PLUS), "Add", "private-add", add))))]),
        group([beside("What it remembers", "Your tasks, notes and recent tabs, kept on this computer. Shortcuts stay.", forget)]),
    ])
}

fn start(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let note = s.hotkey_error.clone().unwrap_or_else(|| if s.recording_hotkey { "Press your new keys now. Esc to cancel.".into() }
        else if s.deps.is_some() && !crate::notch::registered() { "Another app uses these keys. Choose others.".into() } else { "Works in any app.".into() });
    let ready = crate::updates::ready();
    let busy = s.live_status.running || s.voice_ui.listening || s.connecting.is_some() || s.installing.is_some();
    let version = if s.checking { "Looking for a new version…" } else if ready && busy { "A new version is here. Finish your task and turn off the microphone first." } else { &s.update_status };
    let net = s.network_summary.clone().or_else(|| s.live_status.network_badge.clone()).unwrap_or_else(|| "See if it is fast enough.".into());
    sections([
        group([
            beside("Keys to call it", &note, row().gap(12.).items_center().children((!s.recording_hotkey).then(|| keys(&c.hotkeys.toggle_notch)))
                .child(button(if s.recording_hotkey { Kind::Main } else { Kind::Plain }, None, if s.recording_hotkey { "Cancel" } else { "Change" }, "keys-change", |s| s.start_recording_hotkey()))),
            switch("Start with Windows", "It waits quietly in the bar.", c.launch_at_startup, "sw-launch-startup", |s: &mut CompanionState| {
                let next = !s.cfg_snapshot.launch_at_startup;
                match crate::startup::set_launch_at_startup(next) {
                    Ok(()) => { s.cfg_snapshot.launch_at_startup = next; s.commit_config(true); }
                    Err(e) => s.toast = Some(format!("That did not work: {e:#}")),
                }
            }, k),
            switch("Keep running when closed", &format!("The window hides in the {TRAY}, the bar stays."), c.close_to_tray, "sw-close-tray", flip!(close_to_tray), k),
        ]),
        group([
            switch("Carry on when the internet is back", "It tries again by itself, so your task is not lost.", c.network_health_monitoring, "sw-net-health", flip!(network_health_monitoring), k),
            beside("Check the internet", &net, button(Kind::Plain, None, if s.network_checking { "Checking…" } else { "Check" }, "net-check", |s| s.check_network_now())),
        ]),
        group([
            beside(&format!("{NAME} {}", env!("CARGO_PKG_VERSION")), version, button(if ready { Kind::Main } else { Kind::Plain }, None, if ready { "Install and restart" } else { "Check now" }, "update",
                |s| if crate::updates::ready() { s.restart_for_update() } else { s.check_updates() })),
            beside("Set-up", "Go through the first steps again.", button(Kind::Plain, None, "Open", "setup-again", |s| { s.intro_seconds = 3.; s.setup_page = Some(0); })),
        ]),
    ])
}
