//! Settings: one column, and every choice shows what it looks like.
use super::chat::{models_of, SPEEDS};
use super::pages::{careful, level, wide};
use super::parts::*;
use super::*;
use crate::install::storage::Downloaded;

#[cfg(target_os = "macos")]
pub(super) mod permissions;
pub(super) mod tests;

// What is used most comes first.
pub(super) const AI: usize = 0;
pub(super) const VOICE: usize = 1;
pub(super) const CONTROL: usize = 2;
/// Their rules and what it knows about them.
pub(super) const MINE: usize = 3;
pub(super) const LOOK: usize = 4;
pub(super) const BAR: usize = 5;
pub(super) const PRIVACY: usize = 6;
pub(super) const STORAGE: usize = 7;
pub(super) const ABOUT: usize = 8;

static SECTIONS: [(&str, &Icon); 9] = [
    ("AI and speed", &I_BRAIN), ("Voice", &I_MIC), ("Control", &I_TAP), ("Personalization", &I_SAVED), ("Look", &I_LOOK), ("Bar", &I_WINDOW), ("Privacy", &I_LOCK), ("Storage", &I_FOLDER), ("About", &I_GEAR),
];

/// For the search: each setting, other words for it, and its section.
const FIND: &[(&str, &str, usize)] = &[
    ("My rules", "memory remember personal personalize always when", MINE), ("About me", "memory personal personalize name profile know", MINE), ("Use my memory", "pause off remember", MINE), ("Bring my memory", "import chatgpt claude gemini", MINE),
    ("Which AI", "claude chatgpt codex google gemini cursor provider sign in", AI), ("Model", "sonnet haiku gpt exact name", AI), ("Thinking", "effort reasoning", AI), ("Quick helper", "small ai brain jev", AI),
    ("Accounts", "sign out second login switch", AI), ("Your own key", "api openai anthropic endpoint", AI), ("Look for new models", "refresh models discover", AI),
    ("Speed", "ultra-fast ultra fast quick faster careful balanced real-time realtime", AI), ("Act while it answers", "faster stream actions start before finishes thinking", AI),
    ("Open pages early", "early navigation speculative links tabs", AI), ("Start while I type", "live typing", AI), ("Skip pointer movement", "real-time realtime mode glide jump", AI),
    ("Go first at OpenAI", "codex fast priority credits chatgpt queue", AI), ("Ignore my personal AI rules", "personal rules extensions skills tools isolation leave out", AI), ("Dive-Vision", "small local model eyes reflex onejev install", AI),
    ("Free Gemini key", "google free limits gemini", AI),
    ("Speak answers", "talk mute aloud sound read", VOICE), ("Voice", "woman man natural piper", VOICE), ("Voice speed", "fast slow", VOICE), ("Microphone", "headset input hear", VOICE),
    ("Language you speak", "speech model english russian indonesian chinese bengali turkish urdu vietnamese romanian accent", VOICE), ("Natural voices", "person human download woman man", VOICE), ("Spell names from my screen", "correct words context", VOICE),
    ("Listen when the app opens", "always on microphone startup", VOICE), ("Wake it with \u{201c}Hey Dive\u{201d}", "wake phrase word", VOICE), ("Free memory when quiet", "ram unload idle", VOICE),
    ("Keys to call it", "shortcut hotkey keyboard", VOICE), ("Hold to talk", "push key shortcut", VOICE), ("Raw microphone", "unfiltered noise driver", VOICE),
    ("Only my voice", "filter other voices record speaker noise people", VOICE),
    ("How careful", "ask full control confirm permission", CONTROL), ("Wait for my hands", "mouse override pause", CONTROL), ("Leave my mouse alone", "keep my mouse free pointer independent", CONTROL),
    ("Watch for screen changes", "notice follow look again", CONTROL), ("Number buttons in pictures", "marks small models controls screenshots", CONTROL),
    ("Look where my mouse points", "pointer questions this", CONTROL), ("Large windows", "maximize full screen", CONTROL), ("Check the internet", "network speed connection offline", CONTROL),
    ("When to show the bar", "hide notch island speech only show", BAR), ("Where the bar is", "notch top bottom floating placement", BAR), ("How much the bar shows", "notch compact detailed steps", BAR),
    ("Theme", "dark light windows look", LOOK), ("Colour", "color pink accent", LOOK), ("Show the pointer", "mouse cursor", LOOK), ("Pointer shape", "mouse cursor arrow dot pen", LOOK),
    ("Pointer size", "mouse cursor big small", LOOK), ("When it clicks", "effect ripple ring spark", LOOK), ("Where answers appear", "screen bar notch reply bubbles messages", LOOK), ("Answer text", "letters font size big", LOOK),
    ("Pictures in the chat", "timeline steps small large screenshots size", LOOK), ("See an example", "sample try answer show", LOOK), ("Greetings", "good morning hello home welcome", LOOK), ("What to call you", "my name greeting", LOOK), ("How Settings looks", "layout tabs side menu one page", LOOK),
    ("Language of this app", "interface chinese bengali turkish english words", LOOK),
    ("Apps it never looks at", "private bank password hide", PRIVACY), ("Forget everything", "memory history clear delete", PRIVACY), ("Start fresh", "new session conversation restart", PRIVACY), ("Permissions", "screen recording accessibility access mac windows", PRIVACY),
    ("Downloads", "storage disk space delete models", STORAGE), ("Pictures of each step", "timeline chat screenshots history steps save storage", STORAGE), ("Kept pictures of the screen", "screenshots snippets cuttings png delete", STORAGE),
    ("Update", "version new automatic", ABOUT), ("Start with the computer", "startup boot login windows", ABOUT), ("Keep running when closed", "tray close", ABOUT),
    ("Set-up", "welcome start again", ABOUT), ("Checks", "tests sandbox", ABOUT), ("Every run", "timeline history details", ABOUT),
];

/// Turns one saved setting on or off.
macro_rules! flip {
    ($($field:tt)+) => { |s: &mut CompanionState| { s.cfg_snapshot.$($field)+ = !s.cfg_snapshot.$($field)+; s.commit_config(true); } };
}

/// Copies what "Use the best settings for me" may change: never the AI, accounts, keys, microphone, language, private apps, or what is only taste.
fn copy_choices(from: &AppConfig, to: &mut AppConfig) {
    macro_rules! same { ($($field:ident),+) => { $(to.$field = from.$field.clone();)+ } }
    same!(live_word_steer, pointer_context, maximize_windows,
        reasoning_effort, ultra_fast_mode, realtime_mode, speculative_thought_nav, confirm_dialog_enabled, wait_for_my_hands, pointer_independent_mode,
        streaming_execution, dom_event_steering, set_of_mark_enabled, close_to_tray);
    to.voice.speak_answers = from.voice.speak_answers;
    to.voice.speaking_rate = from.voice.speaking_rate;
    to.voice.contextual_correction = from.voice.contextual_correction;
    to.voice.idle_unload_secs = from.voice.idle_unload_secs;
}

fn open_section(s: &mut CompanionState, at: usize) {
    s.settings_page = at;
    s.p.settings_find = TextEdit::new("");
    s.p.sure = None;
    s.confirm_delete = None;
    s.refresh_downloads();
    #[cfg(target_os = "macos")]
    if at == PRIVACY && s.deps.is_some() {
        s.permissions = permissions::Permissions::check();
    }
}

/// Whether this group is on the screen now.
pub(super) fn shows(s: &CompanionState, at: usize) -> bool {
    if s.cfg_snapshot.settings_layout >= 2 { s.p.only.is_none_or(|only| only == at) } else { s.settings_page == at }
}

/// Gives a changed set of choices to the voice and the window at once.
fn use_choices(s: &mut CompanionState) {
    s.fit_effort();
    s.commit_config(true);
    s.show_theme();
    if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
}

fn section(s: &CompanionState, k: &Kit, at: usize) -> El {
    match at { MINE => super::memory::section(s, k), AI => ai(s, k), VOICE => voice(s, k), CONTROL => control(s, k), BAR => bar(s, k), LOOK => look(s, k), PRIVACY => privacy(s, k), STORAGE => storage(s, k), _ => about(s, k) }
}

pub(super) fn page(s: &CompanionState, k: &Kit) -> El {
    let layout = s.cfg_snapshot.settings_layout.min(2);
    let wanted = s.p.settings_find.text.trim().to_lowercase();
    let find = TextInput::new(&s.p.settings_find).width(None).height(40.).placeholder("Search settings").on_edit(|s: &mut CompanionState| &mut s.p.settings_find)
        .label("Search settings").build(k);
    let at = s.settings_page.min(ABOUT);
    let links: Vec<El> = SECTIONS.iter().enumerate().map(|(i, &(name, ic))| {
        let on = at == i && wanted.is_empty();
        let ink = if on { text_primary() } else { text_muted() };
        let words = i18n::say(name);
        let one = row().key(format!("section-{i}")).items_center().role("button").label(words)
            .fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() })
            .on_press(move |s: &mut CompanionState, tx: &mut Tx| {
                s.p.only = None;
                open_section(s, i);
                if s.cfg_snapshot.settings_layout == 2 { tx.scroll_into_view(format!("all-{i}")); } else { tx.scroll_to_instant("settings-scroll", 0., 0.); }
            });
        let name = say(words, 14., if on { 600. } else { 480. }, ink);
        if layout == 1 { one.h(36.).px(14.).radius(18.).child(name) } else { one.w_full().h(38.).px(11.).gap(11.).radius(10.).child(icon(ic, 18.).color(ink)).child(name) }
    }).collect();
    let heading = |words: &str| say(i18n::say(words), 20., 620., text_primary());
    let inside = if !wanted.is_empty() {
        let found: Vec<_> = FIND.iter().filter(|(name, more, _)| wanted.split_whitespace().all(|w| name.to_lowercase().contains(w) || more.contains(w))).collect();
        col().w_full().gap(14.).child(heading("Search")).child(if found.is_empty() { quiet("Nothing found. Try another word.") } else {
            group(found.into_iter().map(|&(name, _, at)| row().key(format!("found-{name}")).w_full().py(13.).gap(12.).items_center().role("button").label(name)
                .on_press(move |s: &mut CompanionState, tx: &mut Tx| { open_section(s, at); s.p.only = Some(at); tx.scroll_to_instant("settings-scroll", 0., 0.); })
                .child(say(name, 14.5, 560., text_primary()).grow(1.)).child(quiet(SECTIONS[at].0)).child(icon(&I_GO, 16.).color(text_muted()))))
        })
    } else if layout == 2 && s.p.only.is_none() {
        col().w_full().gap(44.).children(SECTIONS.iter().enumerate().map(|(i, (name, _))| col().key(format!("all-{i}")).w_full().gap(13.).child(heading(name)).child(section(s, k, i))))
    } else {
        col().w_full().gap(13.).children((layout != 1).then(|| heading(SECTIONS[at].0))).child(section(s, k, at))
    };
    let best = if s.p.before.is_some() {
        button(Kind::Plain, None, "Undo", "best-undo", |s| if let Some(old) = s.p.before.take() {
            copy_choices(&old, &mut s.cfg_snapshot);
            use_choices(s);
            s.toast = Some("Your own choices are back".into());
        })
    } else {
        button(Kind::Bare, None, "Use the best settings for me", "best", |s| {
            s.p.before = Some(s.cfg_snapshot.clone());
            copy_choices(&AppConfig::default(), &mut s.cfg_snapshot);
            use_choices(s);
            s.toast = Some("Done. Speed, thinking and control are at their best. Your AI, look, microphone and keys stayed.".into());
        })
    };
    let top = row().w_full().gap(12.).items_center().pb(14.).child(h1("Settings").grow(1.)).child(best);
    let scrolls = |inside: El| col().key("settings-scroll").w_full().h_full().grow(1.).shrink().min_w(0.).min_h(0.).scroll(ScrollSpec::default()).child(inside);
    let whole = |inside: El| col().w_full().grow(1.).shrink().min_h(0.).items_center().child(col().w_full().h_full().max_w(1010.).px(30.).pt(18.).child(inside.grow(1.).shrink().min_h(0.)));
    if layout == 1 {
        return whole(col().w_full().child(top).child(find).child(row().w_full().flex_wrap().gap(2.).pt(10.).pb(12.).children(links)).child(scrolls(inside.pb(60.)).key(format!("settings-tab-{at}"))));
    }
    whole(col().w_full().child(top).child(row().w_full().grow(1.).shrink().min_h(0.).gap(30.).items_stretch()
        .child(col().w(206.).gap(2.).child(find).child(el().h(8.)).children(links))
        .child(scrolls(inside.pb(60.)))))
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

/// A little drawing of boxes: left, top, width, height, and if it has the chosen colour.
fn drawn(boxes: &[(f32, f32, f32, f32, bool)]) -> El {
    el().size(104., 62.).radius(8.).clip_rounded(8.).fill(bg_surface()).border(1., border_strong())
        .children(boxes.iter().map(|&(x, y, w, h, on)| el().size(w, h).radius(3.).fill(if on { accent() } else { text_dim().alpha(0.5) }).absolute(x, y)))
}

/// One screen that plays what is chosen below: the bar, the pointer, a click and the answer.
fn stage(s: &CompanionState) -> El {
    use rune::{Beat, Easing, LoopSpec, Sequence};
    const MOVE: &[Beat] = &[Beat::new(0.).translate(190., -74.), Beat::new(1.8).translate(0., 0.).easing(Easing::EASE_IN_OUT), Beat::new(3.3).translate(0., 0.), Beat::new(5.2).translate(190., -74.).easing(Easing::EASE_IN_OUT)];
    const CLICK: &[Beat] = &[Beat::new(0.).opacity(0.).scale(0.3), Beat::new(2.).opacity(0.).scale(0.3), Beat::new(2.15).opacity(0.9).scale(0.6), Beat::new(2.8).opacity(0.).scale(1.15), Beat::new(5.2).opacity(0.).scale(0.3)];
    const PRESS: &[Beat] = &[Beat::new(0.).scale(1.), Beat::new(1.95).scale(1.), Beat::new(2.1).scale(0.93), Beat::new(2.3).scale(1.), Beat::new(5.2).scale(1.)];
    const COMES: &[Beat] = &[Beat::new(0.).opacity(0.), Beat::new(2.5).opacity(0.), Beat::new(2.8).opacity(1.), Beat::new(4.9).opacity(1.), Beat::new(5.2).opacity(0.)];
    const GOES: &[Beat] = &[Beat::new(0.).opacity(1.), Beat::new(2.4).opacity(1.), Beat::new(2.7).opacity(0.), Beat::new(5.).opacity(0.), Beat::new(5.2).opacity(1.)];
    let play = |one: El, key: &'static str, beats: &'static [Beat]| one.key(key).looping(LoopSpec::sequence(Sequence::new(beats).repeating().fps(40.)));
    let c = &s.cfg_snapshot;
    let (shape, size, effect) = pointer_numbers(c);
    let wide = 620.;
    let (in_bar, messages) = (!c.reply_bubbles && !c.answers_on_screen, c.reply_bubbles);
    let white = Color::srgb(0xFFFFFF);
    let big = if c.large_answers { 16. } else { 13. };
    let answer = "Table booked for 7 o’clock";
    let bar = row().h(if c.large_answers && in_bar { 34. } else { 29. }).px(13.).gap(8.).items_center().radius(15.).fill(Color::srgb(0)).child(face(16., Mood::Calm))
        .child(el().size(if in_bar && c.large_answers { 212. } else { 176. }, 22.)
            .child(play(say("Booking your table", 12.5, 560., white), "stage-goes", GOES).absolute(0., 2.))
            .child(play(say(if in_bar { answer } else { "Done" }, if in_bar { big - 0.5 } else { 12.5 }, 560., white), "stage-done", COMES).absolute(0., if in_bar && c.large_answers { -1. } else { 2. })));
    let bar = row().w_full().justify_center().child(bar);
    let bar = if c.hide_notch { el() } else if c.bottom_notch { bar.pin(Some(0.), None, Some(0.), Some(10.)) } else { bar.pin(Some(0.), Some(if c.floating_notch { 10. } else { 0. }), Some(0.), None) };
    let line = |y: f32, w: f32| el().size(w, 7.).radius(3.5).fill(shade(0x3A3E47, 0xE1E4EA)).absolute(16., y);
    let window = el().size(330., 134.).radius(12.).clip_rounded(12.).fill(shade(0x23252B, 0xFFFFFF)).shadow(10., 30., Color::srgb(0).alpha(0.3))
        .child(row().w(330.).h(26.).px(11.).gap(5.).items_center().fill(shade(0x2E3138, 0xECEEF2)).children([0, 1, 2].map(|_| el().size(8., 8.).radius(4.).fill(shade(0x555B67, 0xC3C8D1)))).absolute(0., 0.))
        .children([line(42., 172.), line(60., 240.), line(78., 124.)])
        .child(play(row().size(74., 30.).center().radius(8.).fill(Color::srgb(0x2F6FED)).child(say("Book", 12.5, 600., white)), "stage-press", PRESS).absolute(240., 90.));
    // The middle of the button, where the pointer goes.
    let (x, y) = (36. + 277., 46. + 105.);
    let size = [24., 34., 50., 72.][size] * 0.8;
    let tip = if matches!(shape, 1 | 2) { size * 0.5 } else { size * 0.09 };
    let pointing = c.animate_cursor.then(|| el().size(wide, 214.)
        .child(play(click_ring(effect, 58.), "stage-click", CLICK).absolute(x - 29., y - 29.))
        .child(play(pointer(shape, size), "stage-pointer", MOVE).absolute(x - tip, y - tip)).absolute(0., 0.));
    let bubble = |words: &str| el().px(13.).py(7.).radius(14.).fill(accent()).child(say(words, big, 580., on_accent()).wrap());
    let reply = if in_bar { None } else if messages { Some(col().w(212.).gap(6.).items_start().child(bubble("Table booked")).child(bubble("7 o’clock, 2 people"))) } else { Some(row().w(212.).child(bubble(answer))) };
    row().key("stage").w_full().h(214.).justify_center().radius(18.).clip_rounded(18.).linear_gradient(2.5, [(0., Color::srgb(0x31405F)), (1., Color::srgb(0x57456B))])
        .child(el().size(wide, 214.).child(window.absolute(36., 46.)).children(reply.map(|r| play(r, "stage-answer", COMES).absolute(392., 70.))).children(pointing))
        .child(bar)
}

/// Shape, size and click effect. A number from a newer version shows as the usual choice.
fn pointer_numbers(c: &AppConfig) -> (usize, usize, usize) {
    let known = |saved: u8, usual: usize| if saved < 4 { usize::from(saved) } else { usual };
    (known(c.pointer_shape, 0), known(c.pointer_size, 1), known(c.click_effect, 0))
}

fn look(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let (shape, size, effect) = pointer_numbers(c);
    let half = |dark: bool, w: f32| col().size(w, 62.).fill(Color::srgb(if dark { 0x212121 } else { 0xFFFFFF })).px(9.).py(11.).gap(7.)
        .child(el().size(w * 0.6, 5.).radius(2.5).fill(Color::srgb(if dark { 0x555555 } else { 0xD4D4D4 }))).child(el().size(w * 0.4, 5.).radius(2.5).fill(Color::srgb(if dark { 0x555555 } else { 0xD4D4D4 })))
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
        pointing.push(setting("When it clicks", "", tiles("click", effect, 84., buadive_cursor::style::CLICK_EFFECTS.into_iter().enumerate().map(|(i, name)| (name, click_look(shape, i))), |s, i| {
            s.cfg_snapshot.click_effect = i as u8;
            s.commit_config(true);
            buadive_cursor::show_pointer_sample();
        })));
    }
    let bubble = row().px(6.).py(4.).radius(5.).fill(accent()).child(text("Your answer").font(inter_style(7.5, 600.).lh(10.)).color(on_accent())).absolute(58., 48.);
    let messages = col().gap(3.).children([34., 42., 28.].map(|w| el().size(w, 9.).radius(4.5).fill(accent()))).absolute(70., 30.);
    let pages = [("Side menu", drawn(&[(8., 9., 24., 6., true), (8., 20., 24., 6., false), (8., 31., 24., 6., false), (40., 9., 56., 19., false), (40., 33., 56., 19., false)])),
        ("Tabs", drawn(&[(8., 8., 20., 6., true), (32., 8., 20., 6., false), (56., 8., 20., 6., false), (8., 21., 88., 14., false), (8., 40., 88., 14., false)])),
        ("One page", drawn(&[(8., 7., 88., 10., false), (8., 21., 88., 10., false), (8., 35., 88., 10., false), (8., 49., 88., 10., false)]))];
    sections([
        // It stays in view, so every choice below is seen at once.
        el().w_full().pb(4.).fill(bg_void()).child(stage(s)).sticky_top(0.),
        group([setting("Theme", "", tiles("theme", match c.theme.as_str() { "light" => 1, "windows" => 2, _ => 0 }, 84., themes, |s, i| {
            s.cfg_snapshot.theme = ["dark", "light", "windows"][i].into();
            s.commit_config(true);
            s.show_theme();
        })), setting("Colour", "The face, the pointer, arrows and marks.", colours)]),
        group(pointing),
        group([
            setting("Where answers appear", "", tiles("answers", if c.reply_bubbles { 2 } else { usize::from(!c.answers_on_screen) }, 92., [("Beside my work", small_screen([small_bar(""), bubble])), ("Only in the bar", small_screen([small_bar("Your answer")])), ("As messages", small_screen([small_bar(""), messages]))], |s, i| {
                s.cfg_snapshot.answers_on_screen = i == 0;
                s.cfg_snapshot.reply_bubbles = i == 2;
                s.commit_config(true);
            })),
            setting("Pictures in the chat", "What each step looked like. Press one to see it in full.", tiles("chat-pictures", usize::from(c.large_step_pictures), 104., [
                ("Small", drawn(&[(8., 12., 6., 6., true), (20., 12., 40., 5., false), (76., 9., 20., 12., true), (8., 36., 6., 6., true), (20., 36., 34., 5., false), (76., 33., 20., 12., true)])),
                ("Large", drawn(&[(8., 9., 6., 6., true), (20., 9., 40., 5., false), (20., 20., 62., 34., true)]))], |s, i| s.size_pictures(i == 1))),
            setting("Answer text", "", tiles("letters", usize::from(c.large_answers), 72., [("Normal", say("Your summary is ready", 13., 560., text_primary())), ("Large", say("Summary ready", 17., 560., text_primary()))], |s, i| {
                s.cfg_snapshot.large_answers = i == 1;
                s.commit_config(true);
            })),
            beside("See an example", "A pretend answer appears on your screen.", button(Kind::Plain, Some(&I_PLAY), "Show it", "look-example", |_| {
                if !crate::notch::tell_elsewhere(LOOK_SAMPLE) { buadive_cursor::show_caption(LOOK_SAMPLE, buadive_cursor::reading_time(LOOK_SAMPLE)); }
            })),
        ]),
        group([
            setting("How Settings looks", "", tiles("layout", usize::from(c.settings_layout.min(2)), 84., pages, |s, i| {
                s.cfg_snapshot.settings_layout = i as u8;
                s.commit_config(true);
            })),
        ]),
        group([switch("Greetings", "Home greets you by the time and the day. It is free: no AI is asked.", c.greetings, "sw-greetings", flip!(greetings), k),
            beside("What to call you", if c.call_me.is_empty() { "Without a name here it takes the one in About me." } else { &c.call_me }, el().w(210.).child(
                TextInput::new(&s.p.call_me).width(None).height(40.).placeholder("Your name, then Enter").on_edit(|s: &mut CompanionState| &mut s.p.call_me).on_submit(|s: &mut CompanionState, _| {
                    s.cfg_snapshot.call_me = s.p.call_me.text.trim().chars().take(30).collect();
                    s.p.call_me = TextEdit::new("");
                    s.commit_config(true);
                }).label("What to call you").build(k)))]),
        group([setting("Language of this app", "The newest pages are still in English.", chips(UiLanguage::ALL.map(|l| l.native_name()), UiLanguage::ALL.iter().position(|l| *l == s.lang()), "ui-language", |s, i| s.set_ui_language(UiLanguage::ALL[i])))]),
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

/// The languages it can hear, in words instead of model names.
fn language_of(model: SpeechModel) -> &'static str {
    match model {
        SpeechModel::Cohere2Nano => "14 languages",
        SpeechModel::Cohere2Q6 => "14 languages, fewer mistakes",
        SpeechModel::Cohere2Q8 => "14 languages, fewest mistakes",
        SpeechModel::Moonshine => "English, older",
        SpeechModel::TinyAsrEnglish => "English, small, more mistakes",
        SpeechModel::WhisperBengali => "Bengali",
        SpeechModel::IndicFlexBengali => "Bengali, second choice",
        SpeechModel::TinyAsrBengali => "Bengali, small",
        SpeechModel::WhisperTurkish => "Turkish",
        SpeechModel::TinyAsrTurkish => "Turkish, small",
        other => other.language_summary(),
    }
}

pub(super) fn languages(s: &CompanionState) -> El {
    let all = SpeechModel::PRIMARY.into_iter().chain(SpeechModel::LEGACY);
    let first = [SpeechModel::Cohere2Nano, SpeechModel::GigaAm, SpeechModel::Qwen3Asr, SpeechModel::ParakeetUltra];
    let mut names = row().w_full().flex_wrap().gap(8.);
    for model in all.filter(|m| s.p.more_voices || first.contains(m) || *m == s.speech_model) {
        let on = model == s.speech_model;
        let ink = if on { on_accent() } else { text_primary() };
        names = names.child(row().key(format!("speech-{}", model.file_name())).h(38.).px(14.).center().radius(10.).role("button").label(i18n::speech_display_name(s.lang(), model))
            .fill(if on { accent() } else { bg_elevated() }).hover(if on { accent() } else { bg_hover() })
            .help(i18n::speech_help(s.lang(), model))
            .on_press(move |s: &mut CompanionState| s.choose_speech_model(model))
            .child(say(language_of(model), 13., 540., ink)));
    }
    names = names.child(button(Kind::Bare, None, if s.p.more_voices { "Show fewer" } else { "More languages" }, "speech-more", |s| s.p.more_voices = !s.p.more_voices));
    let better = SpeechModel::cohere_for_memory(buadive_core::hardware::installed_memory_gib().unwrap_or(0));
    col().w_full().gap(8.).child(names).children((s.speech_model == SpeechModel::Cohere2Nano && better != SpeechModel::Cohere2Nano)
        .then(|| quiet(format!("Your computer is strong enough for \u{201c}{}\u{201d}.", language_of(better))).wrap()))
        .children(matches!(s.speech_model, SpeechModel::TinyAsrEnglish | SpeechModel::TinyAsrBengali | SpeechModel::TinyAsrTurkish)
            .then(|| quiet("This is the smallest one. It hears names and long sentences wrong more often. A bigger one understands you better.").wrap()))
}

/// Something that is being downloaded.
fn coming(title: &str, percent: u8) -> El { beside(title, "On the way. You can go on working.", quiet(format!("{percent}%"))) }

/// Turns a voice setting around and gives it to the voice engine at once.
macro_rules! flip_voice {
    ($field:ident) => { |s: &mut CompanionState| {
        s.cfg_snapshot.voice.$field = !s.cfg_snapshot.voice.$field;
        s.commit_config(true);
        if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
    } };
}

/// The keys that turn the microphone on.
fn call_keys(s: &CompanionState, k: &Kit) -> Vec<El> {
    let note = s.hotkey_error.clone().unwrap_or_else(|| if s.recording_hotkey { "Press your new keys now. Esc to cancel.".into() }
        else if s.deps.is_some() && !crate::notch::registered() { "Another app uses these keys. Choose others.".into() } else { "Works in any app.".into() });
    let hold = s.cfg_snapshot.hotkeys.hold_to_talk;
    #[cfg(not(target_os = "macos"))]
    let change = button(if s.recording_hotkey { Kind::Main } else { Kind::Plain }, None, if s.recording_hotkey { "Cancel" } else { "Change" }, "keys-change", |s| s.start_recording_hotkey());
    // With Option down a key can already arrive as another letter, so the recorder reads the real keys.
    #[cfg(target_os = "macos")]
    let change = rune_kit::ShortcutRecorder::new("btn-record-hotkey", &s.mic_recorder, |s: &mut CompanionState| &mut s.mic_recorder)
        .label("Record new keys").width(190.)
        .on_change(|s, next, _| {
            let key = next.ok_or_else(|| rune::ShortcutError::InvalidAccelerator("Choose your keys".into()))?;
            s.apply_recorded_hotkey(key.to_string().replace("super+", "Cmd+"));
            if let Some(message) = &s.hotkey_error { return Err(rune::ShortcutError::Backend(message.clone())); }
            Ok(())
        }).build(k);
    let mut all = vec![beside("Keys to call it", &note, row().gap(12.).items_center().children((!s.recording_hotkey).then(|| keys(&s.cfg_snapshot.hotkeys.toggle_notch))).child(change))];
    if cfg!(target_os = "macos") {
        let typed = TextInput::new(&s.hotkey_edit).width(None).height(40.).on_edit(|s: &mut CompanionState| &mut s.hotkey_edit)
            .on_submit(|s: &mut CompanionState, _| s.apply_typed_hotkey()).label("Write your keys").build(k);
        all.push(setting("Or write them", "Like Cmd+Shift+K.", row().w_full().gap(9.).items_center().child(el().grow(1.).shrink().min_w(0.).child(typed)).child(button(Kind::Plain, None, "Use these", "keys-typed", |s| s.apply_typed_hotkey()))));
    }
    if cfg!(any(windows, target_os = "macos")) {
        all.push(switch("Hold to talk", "It hears you only while you hold the keys. Let go and it starts.", hold, "sw-hold-to-talk", flip!(hotkeys.hold_to_talk), k));
    }
    all
}

/// Learns the user's voice, so that other people are left out.
fn only_me(s: &CompanionState, k: &Kit) -> Vec<El> {
    use buadive_voice::SpeakerProfile;
    let note = if s.voice_ui.enrollment_started.is_some() { "Speak alone for a few seconds, then pause.".to_owned() }
        else { s.voice_ui.enrollment_result.clone().unwrap_or_else(|| "Say a few words in a quiet room. It stays on this computer.".into()) };
    vec![
        beside("Teach it my voice", &note, row().gap(8.)
            .child(button(Kind::Plain, Some(&I_MIC), "Record", "voice-record", |s| {
                if s.voice_ui.listening || !s.voice_ui.ready || s.live_status.running { s.toast = Some("Turn off the microphone and let the task finish first".into()); return; }
                if let Some(deps) = &s.deps { deps.voice.enroll_speaker(); }
            }))
            .child(button(Kind::Bare, None, "Forget it", "voice-forget", |s| {
                if s.voice_ui.enrollment_started.is_some() { return; }
                if let Err(e) = SpeakerProfile::delete(&SpeakerProfile::default_path()) { s.toast = Some(e.to_string()); return; }
                s.cfg_snapshot.voice.speaker_filter_enabled = false;
                s.commit_config(true);
                if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
                s.toast = Some("Your voice is forgotten".into());
            }))),
        switch("Only my voice", "It leaves out other people. It is a little slower, and \u{201c}stop\u{201d} always works.", s.cfg_snapshot.voice.speaker_filter_enabled, "sw-speaker-filter", |s: &mut CompanionState| {
            let on = !s.cfg_snapshot.voice.speaker_filter_enabled;
            if on && SpeakerProfile::load(&SpeakerProfile::default_path()).is_none() { s.toast = Some("Teach it your voice first".into()); return; }
            s.cfg_snapshot.voice.speaker_filter_enabled = on;
            s.commit_config(true);
            if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
        }, k),
    ]
}

fn voice(s: &CompanionState, k: &Kit) -> El {
    let v = &s.cfg_snapshot.voice;
    let mut speaking = vec![switch("Speak answers", "Turn it off to only read them.", v.speak_answers, "sw-speak-answers", |s: &mut CompanionState| {
        s.cfg_snapshot.voice.speak_answers = !s.cfg_snapshot.voice.speak_answers;
        if !s.cfg_snapshot.voice.speak_answers {
            buadive_voice::stop_speaking();
            if let Some(deps) = &s.deps { deps.voice.speech_guard().cancel_on_barge_in(); }
        }
        s.commit_config(true);
        #[cfg(target_os = "macos")]
        if let Some(deps) = &s.deps { crate::tts::warm_action_voice(&deps.runtime, &deps.voice, s.cfg_snapshot.voice.always_listening); }
    }, k)];
    if v.speak_answers {
        let mut voices = row().w_full().flex_wrap().gap(8.).child(voice_chip(s, "", if cfg!(windows) { "Windows".into() } else { "This computer".into() }));
        if s.natural_ready && s.natural_installing.is_none() {
            for (ids, name) in [(["F1", "F2", "F3", "F4", "F5"], "Woman"), (["M1", "M2", "M3", "M4", "M5"], "Man")] {
                for (i, id) in ids.into_iter().enumerate() { voices = voices.child(voice_chip(s, id, format!("{name} {}", i + 1))); }
            }
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if matches!(s.speech_pack, SpeechPack::Ready) { voices = voices.child(voice_chip(s, crate::notch::PIPER, "Small and quick".into())); }
        speaking.push(setting("Voice", "Press one to hear it and use it.", voices));
        if let Some(percent) = s.natural_installing {
            speaking.push(beside("Natural voices", "On the way. You can go on working.", quiet(format!("{percent}%"))));
        } else if !s.natural_ready {
            speaking.push(beside("Natural voices", "They sound like a person. Free, and they work without the internet. They speak English.",
                button(Kind::Plain, None, &format!("Download, {} MB", crate::install::natural_voice_mb()), "natural-voice", |s| s.install_natural_voice())));
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        match &s.speech_pack {
            SpeechPack::Ready => {}
            SpeechPack::Installing(percent) => speaking.push(coming("Small and quick voice", *percent)),
            SpeechPack::Missing => speaking.push(beside("Small and quick voice", "One English voice. You can talk over it.", button(Kind::Plain, None, "Download, 86 MB", "install-piper", |s| s.install_speech_pack()))),
            SpeechPack::Failed(why) => speaking.push(beside("Small and quick voice", why, button(Kind::Plain, None, "Try again", "install-piper", |s| s.install_speech_pack()))),
        }
        speaking.push(beside("Speed", "Let go to hear it.", row().items_center().gap(12.).child(say(format!("{:.2}×", v.speaking_rate), 13.5, 560., text_primary()))
            .child(Slider::new("slider-voice-speed", v.speaking_rate).range(0.8..=1.6).step(0.05).label("Voice speed").hide_label().value_text(format!("{:.2} times", v.speaking_rate))
                .on_change(|s: &mut CompanionState, speed: f32, done: bool| {
                    s.cfg_snapshot.voice.speaking_rate = speed;
                    if done {
                        s.commit_config(true);
                        if s.cfg_snapshot.voice.natural_voice != crate::notch::PIPER { buadive_voice::play_sample(&s.cfg_snapshot.voice.natural_voice); }
                    }
                }).build(k))));
    }
    const IDLE: [u64; 5] = [60, 300, 900, 1800, 0];
    let idle = IDLE.iter().position(|&secs| secs == v.idle_unload_secs).unwrap_or(1);
    let hearing = if s.voice_ui.listening { "It hears you now. Speak, and the bars move." } else { "Off. Press Talk and speak, and the bars move." };
    let mut mic = vec![
        setting("Microphone", hearing, col().w_full().gap(12.)
            .child(row().gap(14.).items_center().child(level(s, 32.)).child(button(Kind::Plain, Some(&I_MIC), if s.voice_ui.listening { "Turn off" } else { "Talk" }, "voice-talk", |s| s.toggle_voice()))
                .child(button(Kind::Bare, None, "Look for new ones", "voice-refresh", |s| s.refresh_microphones())))
            .child(microphones(s))),
        setting("Language you speak", "Your voice is understood on this computer.", col().w_full().gap(12.).items_start().child(languages(s)).child(voice_setup(s))),
        switch("Spell names from my screen", "So names of apps and people are written correctly.", v.contextual_correction, "sw-ctx-corr", flip_voice!(contextual_correction), k),
        switch("Listen when the app opens", "The microphone starts at once.", v.always_listening, "sw-always-listen", |s: &mut CompanionState| {
            let voice = &mut s.cfg_snapshot.voice;
            voice.always_listening = !voice.always_listening;
            let waked = voice.always_listening && std::mem::take(&mut voice.wake_on_hey_dive);
            if let Some(deps) = &s.deps {
                if waked { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
                if s.cfg_snapshot.voice.always_listening { deps.voice.start_listening(); } else { deps.voice.stop_listening(); }
            }
            s.commit_config(true);
        }, k),
        switch("Wake it with \u{201c}Hey Dive\u{201d}", "The microphone waits for these words on this computer. Nothing else is used.", v.wake_on_hey_dive, "sw-wake", |s: &mut CompanionState| {
            let voice = &mut s.cfg_snapshot.voice;
            voice.wake_on_hey_dive = !voice.wake_on_hey_dive;
            if voice.wake_on_hey_dive { voice.always_listening = false; }
            if let Some(deps) = &s.deps {
                deps.voice.stop_listening();
                deps.voice.reload(s.cfg_snapshot.voice.clone());
            }
            s.commit_config(true);
        }, k),
        setting("Free memory when quiet", if v.wake_on_hey_dive { "Not while it waits for \u{201c}Hey Dive\u{201d}, because it must keep listening." } else { "It loads again by itself when you talk." }, if v.wake_on_hey_dive { el() } else { chips(["1 min", "5 min", "15 min", "30 min", "Never"], Some(idle), "idle", |s, i| {
            s.cfg_snapshot.voice.idle_unload_secs = IDLE[i];
            s.commit_config(true);
            if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
        }) }),
    ];
    if s.speech_model == SpeechModel::ParakeetUltra {
        mic.push(switch("I speak Romanian", "Writes your words with Romanian letters.", v.romanian_speech, "sw-romanian-speech", flip_voice!(romanian_speech), k));
    }
    if matches!(s.speech_model, SpeechModel::Cohere2Nano | SpeechModel::Cohere2Q6 | SpeechModel::Cohere2Q8) {
        // One choice, because the two settings behind it would speak against each other.
        let now = if v.cohere_vietnamese { 2 } else { usize::from(!v.english_only) };
        mic.insert(2, setting("Which language to expect", "\u{201c}Any language\u{201d} finds it out by itself. English stops short sounds from being heard as another language.", chips(["English", "Any language", "Vietnamese"], Some(now), "spoken", |s, i| {
            s.cfg_snapshot.voice.english_only = i == 0;
            s.cfg_snapshot.voice.cohere_vietnamese = i == 2;
            s.commit_config(true);
            if let Some(deps) = &s.deps { deps.voice.reload(s.cfg_snapshot.voice.clone()); }
        })));
    }
    if cfg!(windows) {
        mic.push(switch("Raw microphone", "Skips the noise filter of Windows. Try it when the first sounds of words are missing.", v.raw_microphone, "sw-raw-mic", flip_voice!(raw_microphone), k));
    }
    #[cfg(target_os = "macos")]
    mic.push(beside("Voice Isolation", "Leaves out other people and noise. Start listening first.", button(Kind::Plain, None, "Open", "mic-modes", |_| buadive_voice::show_microphone_modes())));
    #[cfg(target_os = "linux")]
    mic.push(switch("Ask Jev if talk is for me", "When that is unclear, your words go to TypeSafe. It needs a key under AI and may cost a little.", s.cfg_snapshot.jev_voice_filter, "sw-jev-voice-filter", flip!(jev_voice_filter), k));
    let mut all = vec![group(call_keys(s, k)), group(speaking), group(mic), group(only_me(s, k))];
    if let Some(card) = downloads(s, |item| matches!(item, Downloaded::Speech(_) | Downloaded::ReplyVoice)) { all.push(card); }
    sections(all)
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

/// What one AI still needs, and if it can be used.
fn state_of(s: &CompanionState, kind: &ProviderKind) -> (&'static str, bool) {
    if kind.is_byok() {
        let keys = &s.cfg_snapshot.byok;
        let has = match kind {
            ProviderKind::OpenAiByok => &keys.openai_api_key,
            ProviderKind::AnthropicByok => &keys.anthropic_api_key,
            ProviderKind::GeminiByok => &keys.gemini_api_key,
            _ => &keys.freebuff_api_key,
        };
        let own = s.cfg_snapshot.accounts.iter().any(|a| a.kind == *kind) || (*kind == s.cfg_snapshot.provider && s.ai_ready());
        return if own || !has.trim().is_empty() { ("Ready", true) } else { ("Add a key", false) };
    }
    match s.providers.iter().find(|p| &p.kind == kind) {
        Some(p) if p.needs_update().is_some() => ("Update", false),
        Some(p) if p.installed && p.signed_in == Some(false) => ("Sign in", false),
        Some(p) if p.installed => ("Ready", true),
        Some(_) if *kind == ProviderKind::OpenCode => ("Free models", false),
        Some(_) => ("Install", false),
        None => ("Looking…", false),
    }
}

/// The best known AIs as choices, for the set-up, and how to sign in to the chosen one.
pub(super) fn which_ai(s: &CompanionState, k: &Kit) -> El {
    use ProviderKind::*;
    let first = [Claude, Codex, Antigravity, OpenCode, Cursor];
    let mut kinds: Vec<ProviderKind> = first.iter().cloned().chain(ProviderKind::all().iter().filter(|x| !first.contains(x)).cloned()).collect();
    if !s.p.more { kinds.retain(|x| first[..4].contains(x) || *x == s.cfg_snapshot.provider); }
    let tile = |kind: &ProviderKind| {
        let note = state_of(s, kind).0;
        let to = kind.clone();
        wide(format!("ai-{}", kind.id()), known_as(kind), note, &s.cfg_snapshot.provider == kind, move |s: &mut CompanionState| {
            let id = s.cfg_snapshot.account_id(&to);
            s.choose_account(to.clone(), id);
        })
    };
    let all = col().w_full().gap(9.).children(kinds.chunks(2).map(|line| {
        row().w_full().gap(9.).children(line.iter().map(&tile)).children((line.len()..2).map(|_| el().grow(1.).flex_basis(0.).min_w(0.).px(15.)))
    }));
    let all = all.child(row().child(button(Kind::Bare, None, if s.p.more { "Show fewer" } else { "I have another one" }, "ai-more", |s| s.p.more = !s.p.more)));
    sign_in(s, k, all)
}

/// The accounts of the chosen AI, its keys, or how to install and sign in.
fn sign_in(s: &CompanionState, k: &Kit, all: El) -> El {
    let all = all.child(accounts::picker(s, k, &s.cfg_snapshot.provider, "model"));
    if s.cfg_snapshot.provider.is_byok() { return all.child(providers::build_byok_config_section(s, k, false)); }
    let Some(p) = s.providers.iter().find(|p| p.kind == s.cfg_snapshot.provider) else { return all };
    let old = p.needs_update().map(|old| format!("Version {} is too old, it needs {}. Copy the command and run it in a terminal. It is noticed here by itself.", old.installed, old.required));
    let note = s.connection_note.as_deref().or(old.as_deref()).unwrap_or(
        if p.signed_in == Some(true) { p.account_email.as_deref().unwrap_or("Signed in and ready.") }
        else if p.signed_in == Some(false) { "Sign in to connect your account." }
        else if p.installed { "It is on this computer and ready." }
        else if crate::dependencies::package(&p.kind).is_some() { crate::dependencies::INSTALL_NOTE }
        else { "Follow the guide, then look for models again." });
    all.child(row().w_full().pt(3.).gap(12.).items_center().child(quiet(note).wrap().grow(1.).shrink().min_w(0.)).child(accounts::controls(s, p, k, "selected")))
}

/// All AIs at the left, and the models of the chosen one at the right.
fn ai_box(s: &CompanionState, k: &Kit) -> El {
    use ProviderKind::*;
    let c = &s.cfg_snapshot;
    let head = |words: &'static str| el().px(11.).pt(10.).pb(4.).child(say(i18n::say(words), 12.5, 480., text_dim()));
    let one = |kind: &ProviderKind| {
        let (on, to, (state, ready)) = (c.provider == *kind, kind.clone(), state_of(s, kind));
        row().key(format!("ai-{}", kind.id())).w_full().h(40.).px(11.).gap(8.).items_center().radius(11.).role("button").label(known_as(kind)).fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_hover() })
            .on_press(move |s: &mut CompanionState| if s.cfg_snapshot.provider != to {
                let id = s.cfg_snapshot.account_id(&to);
                s.p.more = false;
                s.choose_account(to.clone(), id);
            })
            .child(say(known_as(kind), 14., if on { 600. } else { 470. }, text_primary()).truncate().grow(1.).shrink().min_w(0.)).child(say(state, 12.5, 460., if ready { good() } else { text_dim() }))
    };
    let first = [Claude, Codex, Antigravity, Cursor, OpenCode];
    let (own, keys): (Vec<ProviderKind>, Vec<ProviderKind>) = first.iter().cloned().chain(ProviderKind::all().iter().filter(|x| !first.contains(x)).cloned()).partition(|kind| !kind.is_byok());
    let left = col().w(212.).pr(8.).gap(1.).child(head("Your accounts")).children(own.iter().map(one)).child(head("With your own key")).children(keys.iter().map(one));

    let models = models_of(s, &c.provider);
    let shown = if s.p.more { 60 } else { 7 };
    let many = models.len() > 7;
    let chosen_first = models.iter().filter(|m| m.id == c.model).chain(models.iter().filter(|m| m.id != c.model));
    let list = col().w_full().gap(1.).children(chosen_first.take(shown).map(|m| {
        let (on, id, kind) = (m.id == c.model, m.id.clone(), c.provider.clone());
        row().key(format!("model-{}", m.id)).w_full().min_h(40.).px(10.).gap(12.).items_center().radius(11.).role("button").label(m.name.clone()).fill(if on { bg_surface() } else { Color::TRANSPARENT }).hover(bg_surface())
            .on_press(move |s: &mut CompanionState| s.choose_model(&kind, &id))
            .child(el().size(18., 18.).radius(9.).border(if on { 5.5 } else { 1.5 }, if on { accent() } else { text_dim() }))
            .child(say(m.name.clone(), 14., if on { 580. } else { 460. }, text_primary()).truncate().shrink().min_w(0.))
    }));
    let exact = TextInput::new(&s.model_edit).label("Exact model name").width(None).height(40.).on_edit(|s: &mut CompanionState| &mut s.model_edit)
        .on_change(|s: &mut CompanionState, _| s.reset_byok_test())
        .on_blur(|s: &mut CompanionState, _| { s.commit_config(true); s.prewarm_selected_provider(); }).build(k);
    let right = col().grow(1.).shrink().min_w(0.).px(16.).py(14.).gap(10.).radius(14.).fill(bg_void())
        .child(row().w_full().gap(10.).items_center().child(say(known_as(&c.provider), 16., 620., text_primary()).grow(1.))
            .child(button(Kind::Plain, Some(&I_AGAIN), if s.discovering_providers { "Looking…" } else { "New models" }, "ai-look", |s| if !s.discovering_providers { s.trigger_provider_discovery(true) }).h(34.)))
        .child(sign_in(s, k, col().w_full().gap(9.))).child(list)
        .child(row().child(button(Kind::Bare, None, if s.p.more { "Show fewer" } else if many { "All models and accounts" } else { "Add another account" }, "ai-more", |s| s.p.more = !s.p.more)))
        .child(col().w_full().gap(6.).child(say(i18n::say("Exact model name"), 13., 500., text_muted())).child(exact));
    row().w_full().px(8.).py(8.).items_start().radius(18.).fill(bg_surface()).child(left).child(right)
}

/// How much the model thinks, as small buttons.
pub(super) fn thinking(s: &CompanionState, all: Vec<ReasoningEffort>) -> El {
    row().w_full().gap(2.).px(3.).py(3.).radius(11.).fill(bg_elevated()).children(all.into_iter().map(|e| {
        let on = e == s.cfg_snapshot.reasoning_effort;
        let name = i18n::say(match e { ReasoningEffort::None => "Off", ReasoningEffort::Low => "Low", ReasoningEffort::Medium => "Medium", ReasoningEffort::High => "High", ReasoningEffort::XHigh => "Extra high" });
        row().key(format!("effort-{}", e.as_str())).grow(1.).h(32.).px(6.).center().radius(8.).role("button").label(name).fill(if on { bg_chosen() } else { Color::TRANSPARENT }).hover(if on { bg_chosen() } else { bg_hover() })
            .on_press(move |s: &mut CompanionState| s.select_effort(e)).child(say(name, 13., if on { 600. } else { 460. }, if on { text_primary() } else { text_muted() }))
    }))
}

/// A setting that does nothing right now, and why.
fn waits(title: &str, why: &str) -> El { beside(title, why, el()).opacity(0.6) }

fn ai(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let speed = s.speed_card();
    let cards = row().w_full().gap(10.).children(SPEEDS.iter().enumerate().map(|(i, (name, note))| wide(format!("speed-{i}"), i18n::say(name), i18n::say(note), speed == Some(i), move |s: &mut CompanionState| s.choose_speed(i))));
    let mut more = Vec::new();
    let efforts = efforts_of(s);
    if efforts.len() > 1 { more.push(setting("Thinking", "Low suits most tasks. Off is fastest but makes more mistakes.", thinking(s, efforts))); }
    more.push(switch("Act while it answers", "Does the first steps while the AI is still writing the rest.", c.streaming_execution, "sw-stream-exec", flip!(streaming_execution), k));
    more.push(if c.streaming_execution { switch("Open pages early", "Opens a page as soon as the AI mentions it, before its answer.", c.speculative_thought_nav, "sw-spec-thought-nav", flip!(speculative_thought_nav), k) }
        else { waits("Open pages early", "Needs \u{201c}Act while it answers\u{201d}.") });
    more.push(switch("Skip pointer movement", "The pointer jumps, waits are shorter, and the AI thinks less.", c.realtime_mode, "sw-realtime-mode", flip!(realtime_mode), k));
    more.push(switch("Start while I type", "In this window, it starts after three words, before you press Enter.", c.live_word_steer, "sw-3word", flip!(live_word_steer), k));
    let mut helpers = vec![quick_helper(s, k)];
    helpers.extend(small_models(s, k));
    let mut plan = Vec::new();
    if c.provider == ProviderKind::Codex {
        plan.push(switch("Go first at OpenAI", "Your tasks skip the queue. It uses more of your plan.", c.codex_fast, "sw-codex-fast", flip!(codex_fast), k));
    }
    if c.provider.supports_cli_isolation() {
        plan.push(switch("Ignore my personal AI rules", "Rules, skills and tools you added to this AI are not used here.", c.cli_isolation, "sw-cli-isolation", |s: &mut CompanionState| {
            s.cfg_snapshot.cli_isolation = !s.cfg_snapshot.cli_isolation;
            s.commit_config(true);
            s.reconfigure_session();
        }, k));
    }
    let mut all = vec![ai_box(s, k)];
    if s.p.more || s.adding_account.is_some() { all.push(accounts::panel(s, k)); }
    all.push(group([setting("Speed", if speed.is_none() { "You have your own mix. Choose one to change all of it at once." } else { "One choice for all of it. The small choices are below." }, cards)]));
    all.push(group(more));
    all.push(group(helpers));
    if !plan.is_empty() { all.push(group(plan)); }
    #[cfg(target_os = "linux")]
    all.push(jev::panel(s, k, false));
    sections(all)
}

/// How much the model that is chosen now can think.
pub(super) fn efforts_of(s: &CompanionState) -> Vec<ReasoningEffort> {
    let active = s.providers.iter().find(|p| p.kind == s.cfg_snapshot.provider);
    efforts(s, &models_of(s, &s.cfg_snapshot.provider), active)
}

/// How much the chosen model can think.
fn efforts(s: &CompanionState, models: &[ModelInfo], active: Option<&ProviderStatus>) -> Vec<ReasoningEffort> {
    let c = &s.cfg_snapshot;
    if matches!(c.provider, ProviderKind::AnthropicByok | ProviderKind::FreebuffByok) { return Vec::new(); }
    let named = |all: &[String]| all.iter().filter_map(|e| ReasoningEffort::from_str_loose(e)).collect::<Vec<_>>();
    let mut all = match models.iter().find(|m| m.id == c.model).map(|m| named(&m.supported_efforts)) {
        Some(found) if !found.is_empty() => found,
        Some(_) if !c.provider.is_byok() => Vec::new(),
        _ => active.map(|p| named(&p.effort_levels)).unwrap_or_else(|| vec![ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High, ReasoningEffort::XHigh]),
    };
    if !all.is_empty() && !all.contains(&ReasoningEffort::None) { all.insert(0, ReasoningEffort::None); }
    all
}

/// The small models that run on this computer and help the large one.
fn small_models(s: &CompanionState, k: &Kit) -> Vec<El> {
    const VISION: &str = "Dive-Vision";
    const ABOUT_VISION: &str = "A small AI on this computer. It finds buttons on the screen without asking the large one.";
    let c = &s.cfg_snapshot;
    let (reflex, eyes) = (buadive_providers::discover_local_reflex(), buadive_providers::discover_onejev());
    let old = eyes.needs_update || (s.deps.is_none() && s.preview_vision_update);
    if let Some(percent) = s.ultra_fast_installing { return vec![coming(VISION, percent)]; }
    let get = |words: &str| beside(VISION, s.ultra_fast_error.as_deref().unwrap_or(if old { "A better one is here." } else { ABOUT_VISION }),
        button(Kind::Plain, None, words, "btn-install-ultra-fast", |s| s.install_ultra_fast_packs(true)));
    let mut all = Vec::new();
    if eyes.is_unified_vision && eyes.is_installed() {
        all.push(switch(VISION, ABOUT_VISION, c.local_reflex_enabled, "sw-dive-vision", |s: &mut CompanionState| {
            let next = !s.cfg_snapshot.local_reflex_enabled;
            s.cfg_snapshot.local_reflex_enabled = next;
            s.cfg_snapshot.onejev_enabled = next;
            s.commit_config(true);
        }, k));
        if old { all.push(get(&format!("Update, {} MB", crate::install::vision_download_mb()))); }
        else if eyes.server_exe.is_none() { all.push(get("Get the missing part")); }
        return all;
    }
    if old || (reflex.model_path.is_none() && !eyes.is_installed()) {
        return vec![get(&format!("Download, {} MB", crate::install::vision_download_mb()))];
    }
    // Older parts that were installed one by one.
    all.push(if let Some(percent) = s.reflex_installing { coming("Dive Reflex", percent) }
        else if reflex.model_path.is_none() {
            beside("Dive Reflex", s.reflex_error.as_deref().unwrap_or("A small AI for simple steps."), button(Kind::Plain, None, &format!("Download, {} MB", crate::install::reflex_download_mb()), "btn-install-reflex", |s| s.install_reflex()))
        } else { switch("Dive Reflex", "A small AI for simple steps.", c.local_reflex_enabled, "sw-local-reflex", flip!(local_reflex_enabled), k) });
    all.push(if let Some(percent) = s.onejev_installing { coming("OneJev", percent) }
        else if !eyes.is_installed() {
            beside("OneJev", s.onejev_error.as_deref().unwrap_or("A small AI that looks at the screen."), button(Kind::Plain, None, &format!("Download, {} MB", crate::install::onejev_download_mb()), "btn-install-onejev", |s| s.install_onejev()))
        } else { switch("OneJev", "A small AI that looks at the screen.", c.onejev_enabled, "sw-onejev-enabled", flip!(onejev_enabled), k) });
    all
}

/// Who presses simple buttons and tells if talk is meant for the app, with the key it needs and a test.
fn quick_helper(s: &CompanionState, k: &Kit) -> El {
    use buadive_core::QuickBrain;
    let brain = s.cfg_snapshot.quick_brain;
    let about = match brain {
        QuickBrain::Off => "No small AI. Talk near you may get into a task.",
        QuickBrain::Included => "Works only when Claude is your main AI. Nobody else gets anything.",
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
            .on_edit(|s: &mut CompanionState| &mut s.quick_google_edit).on_blur(|s: &mut CompanionState, _| s.commit_config(true)).label("Google key").build(k)),
        QuickBrain::Jev => Some(TextInput::new(&s.quick_jev_edit).secure().width(None).placeholder("Your TypeSafe key")
            .on_edit(|s: &mut CompanionState| &mut s.quick_jev_edit).on_blur(|s: &mut CompanionState, _| s.commit_config(true)).label("Jev key").build(k)),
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
    setting("Quick helper", "A small, fast AI. It presses simple buttons, and ignores talk that is not meant for it. It can guess wrong.", inside)
}

/// A small screen with the bar that far from its top.
fn bar_at(y: f32) -> El {
    let line = |y: f32, w: f32| el().size(w, 3.).radius(1.5).fill(text_dim().alpha(0.5)).absolute(14., y);
    el().size(118., 70.).radius(7.).fill(bg_elevated()).clip_rounded(7.).children([line(28., 44.), line(36., 60.), line(44., 36.)])
        .child(row().size(46., 13.).px(4.).gap(4.).items_center().radius(6.5).fill(Color::srgb(0)).child(face(9., Mood::Calm)).child(el().size(20., 3.).radius(1.5).fill(Color::srgb(0xFFFFFF).alpha(0.8))).absolute(36., y))
}

/// The bar at the edge of the screen.
fn bar(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let _ = k;
    sections([group([
        setting("When to show the bar", "Your keys and Esc work also when it is hidden.", chips(["Always", "Only when I talk", "Never"], Some(if c.hide_notch { 2 } else { usize::from(c.speech_only_notch) }), "bar-when", |s, i| {
            s.cfg_snapshot.speech_only_notch = i == 1;
            s.cfg_snapshot.hide_notch = i == 2;
            s.commit_config(true);
        })),
        setting("Where the bar is", "At the bottom it leaves the tabs of your browser free.", tiles("bar-where", if c.bottom_notch { 2 } else { usize::from(c.floating_notch) }, 92., [("At the top", bar_at(0.)), ("A little lower", bar_at(8.)), ("At the bottom", bar_at(52.))], |s, i| {
            s.cfg_snapshot.floating_notch = i == 1;
            s.cfg_snapshot.bottom_notch = i == 2;
            s.commit_config(true);
        })),
        setting("How much the bar shows", "A click on it during a task changes this for a moment.", chips(["One line", "Every step"], Some(usize::from(c.notch_mode == NotchMode::Detailed)), "bar-mode", |s, i| {
            s.cfg_snapshot.notch_mode = if i == 0 { NotchMode::Compact } else { NotchMode::Detailed };
            s.commit_config(true);
        })),
    ])])
}

fn control(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let net = s.network_summary.clone().or_else(|| s.live_status.network_badge.clone()).unwrap_or_else(|| "See if it is fast enough.".into());
    sections([
        group([setting("How careful should it be?", "", careful(s))]),
        group([
            switch("Wait for my hands", "When you use the mouse or type, it pauses, then goes on.", c.wait_for_my_hands, "sw-override", flip!(wait_for_my_hands), k),
            switch("Leave my mouse alone", "It never moves your own mouse. Some tasks will not work.", c.pointer_independent_mode, "sw-ptr-indep", flip!(pointer_independent_mode), k),
        ]),
        group([
            switch("Watch for screen changes", "During a task, it looks again when something changes.", c.dom_event_steering, "sw-dom", flip!(dom_event_steering), k),
            col().w_full().child(switch("Number buttons in pictures", "Helps the AI click the right thing. You do not see the numbers.", c.set_of_mark_enabled, "sw-som", flip!(set_of_mark_enabled), k))
                .children(c.set_of_mark_enabled.then(|| row().gap(26.).pl(8.).pb(16.).children(["Save", "Share", "Close"].into_iter().enumerate().map(|(n, name)| el().size(78., 32.)
                    .child(row().size(70., 27.).center().radius(8.).fill(bg_elevated()).child(say(name, 12.5, 480., text_primary())).absolute(8., 5.))
                    .child(row().size(18., 15.).center().radius(5.).fill(accent()).child(say((n + 1).to_string(), 10.5, 700., on_accent())).absolute(0., 0.)))))),
            switch("Look where my mouse points", "Point at something and ask \u{201c}What is this?\u{201d}", c.pointer_context, "sw-pointer-context", flip!(pointer_context), k),
            switch("Large windows", "Windows it works in fill the screen.", c.maximize_windows, "sw-maximize-windows", flip!(maximize_windows), k),
        ]),
        group([
            beside("Check the internet", &net, button(Kind::Plain, None, if s.network_checking { "Checking…" } else { "Check" }, "net-check", |s| s.check_network_now())),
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
        .on_submit(move |s: &mut CompanionState, _| add(s)).label("Name of an app or website").build(k);
    let sure = s.p.sure.as_deref() == Some("everything");
    let forget = button(if sure { Kind::Main } else { Kind::Plain }, None, if sure { "Yes, forget it all" } else { "Forget everything" }, "forget", |s| {
        if s.p.sure.take().as_deref() == Some("everything") {
            s.clear_memory();
            s.p.tasks = buadive_core::activity::list();
        } else { s.p.sure = Some("everything".into()); }
    });
    let mut all = vec![
        group([setting("Apps it never looks at", "It does not read or take pictures of these. Your bank is a good one to add.", col().w_full().gap(13.).child(apps)
            .child(row().w_full().gap(9.).items_center().child(el().grow(1.).shrink().min_w(0.).child(name)).child(button(Kind::Plain, Some(&I_PLUS), "Add", "private-add", add))))]),
        group([
            beside("What it remembers", "Your tasks, notes and recent tabs, kept on this computer. Shortcuts, your rules and About me stay.", forget),
            beside("Start fresh", "Your next task does not know what you talked about before. Saved things stay.", button(Kind::Plain, None, "Start fresh", "new-session", |s| {
                if let Some(deps) = &s.deps {
                    deps.new_session_signal.store(true, Ordering::SeqCst);
                    deps.harness.forget_session();
                }
                s.toast = Some("Your next task starts fresh".into());
            })),
        ]),
    ];
    #[cfg(target_os = "macos")]
    all.push(permissions::permission_settings(s, k, false));
    #[cfg(not(target_os = "macos"))]
    all.push(group([beside("Permissions", if cfg!(windows) { "Windows needs no special permission for this app. Only the microphone has a switch, in the settings of Windows." } else { "Your desktop asks when it is needed." }, el())]));
    sections(all)
}

/// What was downloaded, each with a button that deletes it after a second press.
fn downloads(s: &CompanionState, shown: impl Fn(Downloaded) -> bool) -> Option<El> {
    let lang = s.lang();
    let busy = s.installing.is_some() || s.reflex_installing.is_some() || s.onejev_installing.is_some() || s.ultra_fast_installing.is_some();
    let rows: Vec<El> = s.downloads.iter().copied().filter(|(item, _)| shown(*item)).map(|(item, bytes)| {
        let (key, name) = match item {
            Downloaded::Speech(model) => (model.file_name(), i18n::speech_display_name(lang, model)),
            Downloaded::ReplyVoice => ("reply-voice", "Small and quick voice"),
            Downloaded::DiveVision => ("dive-vision", "Dive-Vision"),
            Downloaded::OneJev => ("onejev", "OneJev"),
            Downloaded::Reflex => ("reflex", "Dive Reflex"),
        };
        let size = if bytes >= 1 << 30 { format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64) } else { format!("{} MB", bytes >> 20) };
        let right = if s.confirm_delete == Some(item) {
            row().gap(8.).child(button(Kind::Bare, None, "Keep", format!("keep-{key}"), |s| s.confirm_delete = None))
                .child(button(Kind::Main, None, "Yes, delete it", format!("confirm-delete-{key}"), move |s| s.delete_download(item)))
        } else {
            button(Kind::Plain, None, "Delete", format!("delete-{key}"), move |s| {
                // Its files must not go while something is still coming in.
                if busy { s.toast = Some("Let the download finish first".into()); } else { s.confirm_delete = Some(item); }
            })
        };
        beside(name, &size, right)
    }).collect();
    (!rows.is_empty()).then(|| group(rows))
}

/// Pictures of a part of the screen, made when the user asked for one.
fn cuttings(s: &CompanionState) -> El {
    const NAME: &str = "Kept pictures of the screen";
    let (count, bytes) = s.p.cuttings;
    if count == 0 { return beside(NAME, "None. They are only made when you ask for a picture of a part of your screen.", el()); }
    let note = format!("{count} {}, {:.1} MB. Made when you asked for a picture of a part of your screen.", if count == 1 { "picture" } else { "pictures" }, bytes as f64 / 1_048_576.);
    let sure = s.p.sure.as_deref() == Some("cuttings");
    beside(NAME, &note, button(if sure { Kind::Main } else { Kind::Plain }, None, if sure { "Yes, delete them" } else { "Delete" }, "cuttings-delete", |s| {
        if s.p.sure.take().as_deref() != Some("cuttings") { s.p.sure = Some("cuttings".into()); return; }
        if let Err(e) = crate::install::storage::delete_cuttings() { s.toast = Some(format!("Not all were deleted: {e:#}")); }
        s.p.cuttings = crate::install::storage::cuttings();
    }))
}

/// The small pictures in the timeline.
fn step_pictures(s: &CompanionState, k: &Kit) -> Vec<El> {
    let (count, bytes) = s.p.step_shots;
    let sure = s.p.sure.as_deref() == Some("step-pictures");
    let mut all = vec![switch("Pictures of each step", "Your tasks show what was on the screen. Kept only on this computer and never sent to an AI. At most 50 MB, for 30 days. Sign-in and payment pages are left out when their title says so.",
        s.cfg_snapshot.step_pictures, "sw-step-pictures", flip!(step_pictures), k)];
    if count > 0 {
        all.push(beside("Kept now", &format!("{count} {}, {:.1} MB", if count == 1 { "picture" } else { "pictures" }, bytes as f64 / 1_048_576.),
            button(if sure { Kind::Main } else { Kind::Plain }, None, if sure { "Yes, delete them" } else { "Delete" }, "step-pictures-delete", |s| {
                if s.p.sure.take().as_deref() != Some("step-pictures") { s.p.sure = Some("step-pictures".into()); return; }
                if let Err(e) = buadive_core::done::delete_pictures() { s.toast = Some(format!("Not all were deleted: {e}")); }
                s.p.shots.clear();
                s.p.step_shots = buadive_core::done::pictures();
            })));
    }
    all
}

fn storage(s: &CompanionState, k: &Kit) -> El {
    sections([quiet("These make it hear, speak and see on this computer. Delete what you do not use. You can download it again.").wrap(),
        downloads(s, |_| true).unwrap_or_else(|| group([beside("Downloads", "Nothing is downloaded yet.", el())])), group(step_pictures(s, k)), group([cuttings(s)])])
}

fn about(s: &CompanionState, k: &Kit) -> El {
    let c = &s.cfg_snapshot;
    let ready = crate::updates::ready();
    // Without a key of our own no update could be trusted, so the choice would do nothing.
    let own_updates = crate::updates::pinned_release_pubkey().is_ok_and(|key| key.is_some());
    let busy = s.live_status.running || s.voice_ui.listening || s.test_running || s.connecting.is_some() || s.installing.is_some() || s.onejev_installing.is_some() || s.reflex_installing.is_some() || s.ultra_fast_installing.is_some();
    let version = if s.checking { "Looking for a new version…".to_owned() } else if ready && busy { "A new version is here. Finish your task and turn off the microphone first.".to_owned() } else if !own_updates { "This copy does not get new versions by itself.".to_owned() } else { i18n::localize_update_status(s.lang(), &s.update_status) };
    sections([
        group([
            beside(&format!("{NAME} {}", env!("CARGO_PKG_VERSION")), &version, if !own_updates { el() } else { button(if ready { Kind::Main } else { Kind::Plain }, None, if ready { "Install and restart" } else { "Check now" }, "update",
                |s| if crate::updates::ready() { s.restart_for_update() } else { s.check_updates(true) }) }),
        ].into_iter().chain(own_updates.then(|| switch("Look for new versions by itself", "Every six hours. A new one is put in when you close the app.", c.automatic_updates, "sw-automatic-updates", |s: &mut CompanionState| {
                s.cfg_snapshot.automatic_updates = !s.cfg_snapshot.automatic_updates;
                s.update_status = if s.cfg_snapshot.automatic_updates { "Automatic updates enabled" } else { "Automatic updates disabled" }.into();
                s.commit_config(true);
            }, k)))),
        group([
            switch(if cfg!(windows) { "Start with Windows" } else { "Start with the computer" }, "It waits quietly in the bar.", c.launch_at_startup, "sw-launch-startup", |s: &mut CompanionState| {
                let next = !s.cfg_snapshot.launch_at_startup;
                match crate::startup::set_launch_at_startup(next) {
                    Ok(()) => { s.cfg_snapshot.launch_at_startup = next; s.commit_config(true); }
                    Err(e) => s.toast = Some(format!("That did not work: {e:#}")),
                }
            }, k),
            switch("Keep running when closed", &format!("The window hides in the {TRAY}, the bar stays."), c.close_to_tray, "sw-close-tray", flip!(close_to_tray), k),
        ]),
        group([
            beside("Set-up", "Go through the first steps again.", button(Kind::Plain, None, "Open", "setup-again", |s| { s.intro_seconds = 3.; s.setup_page = Some(0); })),
            beside("Every run", "Each task with all it saw and did.", button(Kind::Plain, None, "Open", "open-runs", |s| s.tab = ActiveTab::Timeline)),
            beside("Checks", "See if everything works on this computer.", button(Kind::Plain, None, "Open", "open-checks", |s| s.tab = ActiveTab::Tests)),
        ]),
    ])
}

#[test]
fn the_search_finds_every_section_and_what_people_call_things() {
    let finds = |words: &str, name: &str| FIND.iter().any(|(n, more, _)| n.contains(name) && words.split_whitespace().all(|w| n.to_lowercase().contains(w) || more.contains(w)));
    for (words, name) in [("hold", "Hold to talk"), ("wake", "Wake it"), ("bottom", "Where the bar is"), ("storage", "Downloads"), ("ultra", "Speed"), ("live typing", "Start while I type"), ("timeline", "Pictures of each step"), ("good morning", "Greetings"), ("memory", "My rules"), ("personalize", "About me"), ("snippets", "Kept pictures"), ("romanian", "Language you speak"),
        ("speech only", "When to show"), ("timeline", "Every run"), ("permissions", "Permissions"), ("refresh", "Look for new models"), ("noise", "Raw microphone"), ("interface", "Language of this app")] {
        assert!(finds(words, name), "{words}");
    }
    for at in 0..SECTIONS.len() { assert!(FIND.iter().any(|f| f.2 == at), "{}", SECTIONS[at].0); }
}
