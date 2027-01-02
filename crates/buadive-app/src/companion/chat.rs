//! The list at the side, Home, and a task as a talk: what was asked, how it was done, and what came out.
use super::pages::{clock, day, delete, details, mood, notices, shortcuts_has, sheet, title, took, IDEAS};
use super::parts::*;
use super::replies::{answer_of, copied, next_steps};
use super::*;
use buadive_core::activity::{self, Task};
use buadive_core::done::Done;
use buadive_core::shortcuts::{self, Step};
use chrono::Utc;
use rune::{Align, Side};

impl CompanionState {
    pub(super) fn new_task(&mut self) {
        self.tab = ActiveTab::Home;
        (self.p.sure, self.p.picker) = (None, None);
        // A task that runs stays in view: it can be changed there, or stopped.
        if !self.live_status.running {
            self.p.watching = false;
            self.p.earlier.clear();
            buadive_core::chats::new_chat();
        }
        self.goal_edit.focused = true;
    }

    pub(super) fn search_tasks(&mut self) {
        self.tab = ActiveTab::Activity;
        (self.p.task_open, self.p.sure, self.p.picker) = (None, None, None);
        self.p.find.focused = true;
    }

    /// Back to the chat that goes on.
    fn show_live(&mut self) {
        (self.tab, self.p.watching) = (ActiveTab::Home, true);
        (self.p.task_open, self.p.sure, self.p.picker) = (None, None, None);
        self.load_shots(None);
        self.load_cards(None);
    }

    /// What is typed now belongs to the chat on the screen. An old one goes on, and the AI hears what was said there.
    pub(super) fn type_here(&mut self) {
        let old = if self.tab == ActiveTab::Activity && !self.live_status.running { self.p.task_open.as_deref().and_then(|id| self.p.tasks.iter().find(|t| t.id == id)).map(|t| t.chat().to_owned()) } else { None };
        if old.is_none() && self.tab == ActiveTab::Home && !self.p.watching && !self.live_status.running { return; }
        buadive_core::chats::typed_in(old.as_deref(), self.text_session, || buadive_core::chats::said_in(self.p.tasks.iter(), old.as_deref().unwrap_or_default()));
    }

    pub(super) fn open_task(&mut self, id: &str) {
        let chat = self.p.tasks.iter().find(|t| t.id == id).map(|t| t.chat().to_owned());
        if chat.is_some() && chat == buadive_core::chats::open() && self.p.now.as_ref().is_some_and(|t| chat.as_deref() == Some(t.chat())) { return self.show_live(); }
        self.tab = ActiveTab::Activity;
        (self.p.task_open, self.p.sure, self.p.picker, self.details) = (Some(id.to_owned()), None, None, false);
        // What is in view on Home stays, unless many pictures have come together.
        if self.p.shots.len() > 200 { self.p.shots.clear(); }
        self.load_shots(Some(id));
        self.load_cards(Some(id));
    }

    /// The AIs that can be used right now.
    fn ready_ais(&self) -> Vec<ProviderKind> {
        let keys = &self.cfg_snapshot.byok;
        let has = |text: &str| !text.trim().is_empty();
        ProviderKind::all().iter().filter(|kind| {
            if **kind == self.cfg_snapshot.provider { return true; }
            if self.cfg_snapshot.accounts.iter().any(|a| a.kind == **kind && kind.is_byok()) { return true; }
            match kind {
                ProviderKind::OpenAiByok => has(&keys.openai_api_key),
                ProviderKind::AnthropicByok => has(&keys.anthropic_api_key),
                ProviderKind::GeminiByok => has(&keys.gemini_api_key),
                ProviderKind::FreebuffByok => has(&keys.freebuff_api_key),
                _ => self.providers.iter().any(|p| p.kind == **kind && p.installed && p.signed_in != Some(false) && p.needs_update().is_none()),
            }
        }).cloned().collect()
    }
}

pub(super) fn models_of(s: &CompanionState, kind: &ProviderKind) -> Vec<ModelInfo> {
    s.providers.iter().find(|p| p.kind == *kind).map(|p| p.models.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| fallback_models(kind))
}

/// A breathing dot, for what goes on right now. A turning ring would need the graphics card.
pub(super) fn spinner(size: f32) -> El {
    row().size(size, size).center().radius(size / 2.).fill(accent().alpha(0.2))
        .child(el().size(size * 0.56, size * 0.56).radius(size * 0.28).fill(accent()).key("spinner").looping(rune::LoopSpec::scale(1.1, 0., 0.6, 1.15).fps(24.)))
}

/// Words that glow softly while something goes on.
fn alive(words: &str, size: f32) -> El {
    say(words, size, 600., text_primary()).key("alive").looping(rune::LoopSpec::opacity(1.7, 0., 0.5, 1.).fps(24.))
}

/// A round button that is only a sign.
fn round(ic: &'static Icon, name: &str, key: &'static str, fill: Color, ink: Color, act: impl Fn(&mut CompanionState) + 'static) -> El {
    row().key(key).size(38., 38.).center().radius(19.).fill(fill).hover(if fill == Color::TRANSPARENT { bg_hover() } else { fill.mix(text_primary(), 0.14) })
        .press_scale(0.94).role("button").label(i18n::say(name)).help(i18n::say(name)).on_press(act).child(icon(ic, 19.).color(ink))
}

/* ---------- the list at the side ---------- */

pub(super) fn menu(s: &CompanionState) -> El {
    let slim = s.cfg_snapshot.slim_menu;
    let item = |name: &'static str, ic: &'static Icon, note: &'static str, on: bool, act: fn(&mut CompanionState)| {
        let words = i18n::say(name);
        let one = row().key(format!("menu-{name}")).w_full().h(38.).gap(12.).items_center().radius(10.).role("button").label(words).hover_group()
            .fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() }).on_press(act);
        let sign = icon(ic, 18.).color(if on { text_primary() } else { text_muted() });
        if slim { return one.justify_center().help(words).child(sign); }
        one.px(11.).child(sign).child(say(words, 14., if on { 600. } else { 480. }, text_primary()).grow(1.)).children((!note.is_empty()).then(|| say(note, 12., 430., text_dim()).group_opacity(0., 1.)))
    };
    let toggle = row().key("side-toggle").size(36., 36.).center().radius(10.).hover(bg_surface()).role("button").label("Open or close the side list").help(if slim { "Open the side list" } else { "Close the side list" })
        .on_press(|s: &mut CompanionState| { s.cfg_snapshot.slim_menu = !s.cfg_snapshot.slim_menu; s.commit_config(true); }).child(icon(&I_SIDE, 18.).color(text_muted()));
    let brand = if slim { row().w_full().h(44.).center().child(toggle) } else {
        row().w_full().h(44.).pl(9.).gap(9.).items_center().child(row().grow(1.).h_full().gap(9.).items_center().window_drag().child(face(25., mood(s))).child(say(NAME, 16., 640., text_primary()))).child(toggle)
    };
    let saved = matches!(s.tab, ActiveTab::Notes | ActiveTab::Shortcuts | ActiveTab::Learn);
    let top = col().w_full().gap(1.)
        .child(item("New chat", &I_PEN, "Ctrl N", s.tab == ActiveTab::Home && !s.live_status.running && !s.p.watching, |s| s.new_task()))
        .child(item("Search", &I_SEARCH, "Ctrl K", s.tab == ActiveTab::Activity && s.p.task_open.is_none(), |s| s.search_tasks()))
        .child(item("Saved", &I_SAVED, "", saved, |s| { s.tab = ActiveTab::Notes; s.p.sure = None; }));
    let history = if slim { el().grow(1.) } else { history(s) };
    col().w(if slim { 60. } else { 262. }).h_full().px(8.).pt(6.).pb(9.).gap(4.).fill(bg_sidebar()).border_sides([0., 1., 0., 0.], border_subtle())
        .child(brand).child(top).child(history)
        .children(set_up_card(s, slim))
        .child(talk_card(s, slim))
        .child(item("Settings", &I_GEAR, "", s.tab == ActiveTab::Settings, |s| s.open_settings(None)))
}

/// The newest task of each chat with the first words of that chat, the newest chat first.
pub(super) fn chats_of(tasks: &[Task]) -> Vec<(&Task, &str)> {
    let mut all: Vec<(&Task, &str)> = Vec::new();
    for t in tasks {
        match all.iter_mut().find(|(newest, _)| newest.chat() == t.chat()) { Some(one) => one.1 = &t.goal, None => all.push((t, &t.goal)) }
    }
    all
}

/// The tasks of before, by day. The one that runs is first.
fn history(s: &CompanionState) -> El {
    let mut all = col().key("menu-history").w_full().grow(1.).shrink().min_h(0.).gap(1.).pt(8.).pb(8.).scroll(ScrollSpec::default());
    let one = |key: String, on: bool| row().key(key).w_full().h(35.).px(11.).gap(8.).items_center().radius(10.).role("button")
        .fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() });
    let head = |words: String| el().px(11.).pt(12.).pb(4.).child(say(words, 12.5, 460., text_dim()));
    let mut last = String::new();
    if s.live_status.running {
        last = "Today".into();
        let goal = s.live_status.goal.trim();
        let goal = s.p.earlier.first().map_or(goal, |first| first.goal.as_str());
        let goal = if goal.is_empty() { i18n::say("Working") } else { goal };
        all = all.child(head(last.clone())).child(one("old-now".into(), s.tab == ActiveTab::Home).label(goal.to_owned()).on_press(|s: &mut CompanionState| s.show_live())
            .child(spinner(14.)).child(say(goal, 14., 480., text_primary()).truncate().grow(1.).shrink().min_w(0.)));
    }
    let live = s.p.now.as_ref().filter(|_| s.live_status.running).map(|t| t.chat().to_owned());
    // One line for each chat, where its newest message is. Its name is what was asked first.
    for (t, name) in chats_of(&s.p.tasks).into_iter().filter(|(t, _)| live.as_deref() != Some(t.chat())).take(60) {
        let of = day(t.at);
        if of != last { all = all.child(head(of.clone())); last = of; }
        let id = t.id.clone();
        let shown = if s.tab == ActiveTab::Activity { s.p.task_open.as_ref().and_then(|id| s.p.tasks.iter().find(|o| o.id == *id)) } else if s.tab == ActiveTab::Home && s.p.watching { s.p.now.as_ref() } else { None };
        let on = shown.is_some_and(|o| o.chat() == t.chat());
        all = all.child(one(format!("old-{}", t.id), on).label(name.to_owned()).on_press(move |s: &mut CompanionState| s.open_task(&id))
            .child(say(name.to_owned(), 14., 460., text_primary()).truncate().grow(1.).shrink().min_w(0.))
            .children((t.ok != Some(true)).then(|| if t.asks() { say("Asked you", 12., 480., text_dim()) } else { say("Not finished", 12., 480., bad()) })));
    }
    all
}

/// What is still missing before it can work, and nothing once all is there.
fn set_up_card(s: &CompanionState, slim: bool) -> Option<El> {
    let what = if s.installing.is_some() { "Getting your voice ready" } else if !s.ai_ready() { "Connect your AI" } else if !s.speech_installed { "Turn on your voice" } else { return None };
    let percent = s.installing;
    let open = |s: &mut CompanionState| { s.intro_seconds = 3.; s.setup_page = Some(if s.ai_ready() { 2 } else { 1 }); };
    if slim {
        let words = percent.map_or_else(|| what.to_owned(), |p| format!("{what}, {p}%"));
        return Some(row().key("menu-setup").w_full().h(40.).center().radius(10.).hover(bg_surface()).role("button").label(words.clone()).help(words).on_press(open)
            .child(el().size(20., 20.).child(icon(&I_GEAR, 18.).color(text_primary()).absolute(0., 2.)).child(el().size(8., 8.).radius(4.).fill(accent()).absolute(13., 0.))));
    }
    Some(col().key("menu-setup").w_full().px(14.).py(12.).gap(2.).mb(4.).radius(16.).fill(bg_surface()).hover(bg_elevated()).role("button").label("Finish setting up")
        .on_press(open)
        .child(say(what, 13.5, 600., text_primary())).child(quiet(percent.map_or_else(|| "Finish setting up".to_owned(), |p| format!("{p}% is here"))))
        .children(percent.map(|p| el().w_full().h(5.).mt(6.).radius(2.5).fill(bg_elevated()).child(el().w(2.1 * f32::from(p)).h(5.).radius(2.5).fill(accent())))))
}

/// Black like the bar at the top of the screen, in both themes. The bars move with the voice.
fn talk_card(s: &CompanionState, slim: bool) -> El {
    let on = s.voice_ui.listening;
    let mic = row().size(34., 34.).center().radius(17.).fill(accent()).child(icon(&I_MIC, 18.).color(on_accent()));
    let words = if on { "I’m listening" } else { "Talk to me" };
    let card = row().key("menu-talk").w_full().items_center().role("button").label(i18n::say(words)).on_press(|s: &mut CompanionState| s.toggle_voice());
    if slim { return card.h(46.).justify_center().radius(14.).hover(bg_surface()).help(format!("{}: {}", i18n::say(words), s.cfg_snapshot.hotkeys.toggle_notch.replace('+', " + "))).child(mic); }
    let white = Color::srgb(0xFFFFFF);
    card.px(12.).py(11.).gap(12.).mb(2.).radius(20.).fill(Color::srgb(0)).border(1., white.alpha(if is_dark() { 0.1 } else { 0. })).hover(Color::srgb(0x101010))
        .child(mic)
        .child(col().grow(1.).shrink().min_w(0.).child(say(i18n::say(words), 14., 600., white)).child(say(s.cfg_snapshot.hotkeys.toggle_notch.replace('+', " + "), 12.5, 430., Color::srgb(0xB5B5B5)).truncate()))
        .child(sound(s, 18.))
}

/// Five bars for the voice. They are always in the chosen colour.
fn sound(s: &CompanionState, high: f32) -> El {
    let loud = if s.voice_ui.listening { (s.voice_ui.rms_level * 14.).clamp(0.2, 1.) } else { 0.28 };
    row().h(high).gap(2.5).items_center().children([0.6, 1., 0.75, 0.9, 0.55].map(|part: f32| el().size(2.5, (high * part * loud).max(4.)).radius(1.25).fill(accent())))
}

/* ---------- Home ---------- */

fn words_field(s: &CompanionState, k: &Kit, hint: &str, high: f32) -> El {
    let said = if s.voice_ui.listening && !s.voice_ui.partial_transcript.is_empty() { s.voice_ui.partial_transcript.as_str() } else if s.voice_ui.listening { "I’m listening…" } else { i18n::say(hint) };
    TextInput::new(&s.goal_edit).width(None).height(high).plain().placeholder(said)
        .on_edit(|s: &mut CompanionState| &mut s.goal_edit)
        .on_change(|s: &mut CompanionState, _| s.handle_goal_changed())
        .on_submit(|s: &mut CompanionState, _| s.submit_goal())
        .label("Tell it what to do").build(k)
}

fn talk_button(s: &CompanionState) -> El {
    let on = s.voice_ui.listening;
    round(&I_MIC, if on { "Stop listening" } else { "Talk" }, "ask-talk", if on { accent().alpha(0.2) } else { Color::TRANSPARENT }, if on { accent() } else { text_muted() }, |s| s.toggle_voice())
}

/// A choice in the box that opens a small list.
fn choice(key: &'static str, words: String, name: &'static str) -> El {
    row().key(key).h(36.).px(12.).gap(6.).items_center().radius(18.).hover(bg_hover()).role("button").label(format!("{name}: {words}"))
        .on_press(move |s: &mut CompanionState| { s.p.picker = if s.p.picker == Some(key) { None } else { Some(key) }; s.p.model_find = TextEdit::new(""); })
        .child(say(words, 13.5, 480., text_muted()).truncate()).child(icon(&I_DOWN, 13.).color(text_dim()))
}

/// The large box: words, and below them what it uses.
fn big_box(s: &CompanionState, k: &Kit) -> El {
    let add = row().key("ask-add").size(38., 38.).center().radius(19.).hover(bg_hover()).role("button").label("Add a file or picture").help("Add a file or picture")
        .on_press(|_: &mut CompanionState, tx: &mut Tx| {
            let what = rune::FileDialogOptions { title: "Choose a file or picture".into(), ..Default::default() };
            tx.open_file(what, |s: &mut CompanionState, chosen, _| if let Ok(Some(path)) = chosen {
                let words = s.goal_edit.text.trim_end().to_owned();
                s.goal_edit = TextEdit::new(&format!("{words}{}\"{}\" ", if words.is_empty() { "" } else { " " }, path.display()));
                s.goal_edit.focused = true;
            });
        }).child(icon(&I_PLUS, 19.).color(text_muted()));
    let speed = s.speed_card().map_or("My own mix", |n| SPEEDS[n].0);
    col().w_full().max_w(720.).radius(26.).fill(bg_field()).border(1., border_subtle()).shadow(6., 24., Color::srgb(0).alpha(0.12))
        .child(el().w_full().px(12.).pt(8.).child(words_field(s, k, "Say it or type it", 46.)))
        .child(row().w_full().px(9.).pb(9.).pt(2.).gap(2.).items_center()
            .child(add).child(choice("ask-speed", i18n::say(speed).to_owned(), "Speed")).child(el().grow(1.))
            .child(choice("ask-model", sidebar_model_name(s, &s.cfg_snapshot.model), "AI").shrink().min_w(0.)).child(talk_button(s))
            .child(round(&I_UP, "Do it", "ask-go", accent(), on_accent(), |s| s.submit_goal()).ml(4.)))
}

fn sign_of(what: Scene) -> &'static Icon {
    match what {
        Scene::Options => &I_GEAR, Scene::Files => &I_FOLDER, Scene::Shop | Scene::Web => &I_GLOBE, Scene::Music => &I_MUSIC, Scene::Notes | Scene::Doc | Scene::Mail => &I_NOTE,
        Scene::Plan => &I_CLOCK, Scene::Paint => &I_LOOK, Scene::Calc | Scene::Sheet | Scene::Slides => &I_TABLE, Scene::Teach => &I_BOOK, Scene::Chat => &I_BRAIN, Scene::App => &I_WINDOW,
    }
}

fn short_line(key: String, ic: &'static Icon, words: &str) -> El {
    row().key(key).w_full().h(42.).px(11.).gap(12.).items_center().radius(12.).hover(bg_surface()).role("button").label(words.to_owned())
        .child(icon(ic, 18.).color(text_muted())).child(say(words, 14., 460., text_primary()).truncate().grow(1.).shrink().min_w(0.))
}

pub(super) fn home(s: &CompanionState, k: &Kit) -> El {
    if s.live_status.running || s.p.watching {
        let empty = Task { id: String::new(), at: Utc::now(), goal: s.live_status.goal.clone(), ok: None, ms: 0, answer: String::new(), steps: Vec::new(), rules: Vec::new(), next: Vec::new(), how: Vec::new(), chat: String::new(), done: Vec::new() };
        return talk(s, k, s.p.now.as_ref().unwrap_or(&empty), true);
    }
    let at = s.p.ideas.min(IDEAS.len() - 1);
    let idea = |i: usize| {
        let (name, words, what) = IDEAS[at].1[i];
        short_line(format!("idea-{at}-{i}"), sign_of(what), name).on_press(move |s: &mut CompanionState| {
            s.goal_edit = TextEdit::new(words);
            s.goal_edit.focused = true;
            s.toast = Some("Change the words if you like, then press Enter".into());
        })
    };
    let head = |words: &str, right: El| row().w_full().h(32.).pl(11.).items_center().child(say(i18n::say(words), 13., 450., text_dim()).grow(1.)).child(right);
    let side = || col().grow(1.).flex_basis(0.).min_w(0.);
    let others = row().key("ideas-more").h(28.).px(10.).items_center().radius(9.).hover(bg_surface()).role("button").label("Other ideas")
        .on_press(|s: &mut CompanionState| s.p.ideas = (s.p.ideas + 1) % IDEAS.len()).child(say("Others", 13., 460., text_dim()));
    let old: Vec<El> = s.p.tasks.iter().take(4).map(|t| {
        let id = t.id.clone();
        short_line(format!("again-{}", t.id), sign_of(looks_like(&t.steps, &t.answer)), &t.goal).on_press(move |s: &mut CompanionState| s.open_task(&id))
    }).collect();
    let below = row().w_full().max_w(720.).pt(28.).gap(24.).items_start().children(if old.is_empty() {
        [side().child(head("Try this", el())).children([idea(0), idea(1)]), side().child(head("", others)).children([idea(2), idea(3)])]
    } else {
        [side().child(head("Your last tasks", el())).children(old), side().child(head("Try this", others)).children((0..4).map(idea))]
    });
    let inside = col().w_full().px(28.).pt(20.).pb(40.).items_center()
        .child(pet::living(s, "living-face", 112.)).child(el().h(4.))
        .child(say(if s.voice_ui.listening { i18n::say("I’m listening").to_string() } else { greet::greeting(s) }, 30., 620., text_primary())).child(el().h(24.))
        .child(big_box(s, k)).child(col().w_full().max_w(720.).gap(10.).pt(14.).children(notices(s))).child(below);
    el().w_full().grow(1.).shrink().min_h(0.)
        .child(row().pin(Some(0.), Some(0.), Some(0.), Some(0.)).center().child(glow(980., 420.)))
        .child(col().key("page-home").w_full().h_full().scroll(ScrollSpec::default()).child(el().grow(1.)).child(inside).child(el().grow(1.)))
}

/* ---------- the small lists that open from the box ---------- */

pub(super) const SPEEDS: [(&str, &str); 3] = [("Careful", "Thinks more. For long jobs"), ("Balanced", "Good for almost everything"), ("Fast", "Starts sooner, thinks less")];

pub(super) fn picker_shows(s: &CompanionState) -> bool {
    s.p.picker.is_some() && s.setup_page.is_none() && s.tab == ActiveTab::Home && !s.live_status.running && !s.p.watching
}

/// The open list, drawn over everything. A press beside it closes it.
pub(super) fn pickers(s: &CompanionState, k: &Kit) -> Vec<El> {
    let Some(at) = s.p.picker.filter(|_| picker_shows(s)) else { return Vec::new() };
    let card = col().key("picker").radius(16.).fill(bg_menu()).border(1., border_subtle()).shadow(12., 40., Color::srgb(0).alpha(if is_dark() { 0.5 } else { 0.18 })).clip_rounded(16.)
        // A press on the card itself must not close it.
        .on_press(|_: &mut CompanionState| {});
    let card = if at == "ask-speed" { speed_list(s, card) } else { model_list(s, k, card) };
    vec![
        el().key("picker-away").pin(Some(0.), Some(0.), Some(0.), Some(0.)).on_press(|s: &mut CompanionState| s.p.picker = None),
        card.anchored_fit(at, Side::Bottom, if at == "ask-speed" { Align::Start } else { Align::End }, 8.),
    ]
}

fn ticked(key: String, name: &str, note: &str, on: bool) -> El {
    row().key(key).w_full().px(11.).py(8.).gap(12.).items_center().radius(10.).hover(bg_hover()).role("button").label(name.to_owned())
        .child(col().grow(1.).shrink().min_w(0.).child(say(name, 14., if on { 600. } else { 470. }, text_primary()).truncate()).children((!note.is_empty()).then(|| quiet(note).truncate())))
        .children(on.then(|| icon(&I_OK, 17.).color(accent())))
}

fn speed_list(s: &CompanionState, card: El) -> El {
    let now = s.speed_card();
    card.w(268.).px(6.).py(6.).children(SPEEDS.iter().enumerate().map(|(i, (name, note))| {
        ticked(format!("pick-speed-{i}"), i18n::say(name), i18n::say(note), now == Some(i)).on_press(move |s: &mut CompanionState| { s.choose_speed(i); s.p.picker = None; })
    }))
}

fn model_list(s: &CompanionState, k: &Kit, card: El) -> El {
    let wanted = s.p.model_find.text.trim().to_lowercase();
    let find = TextInput::new(&s.p.model_find).label("Find a model").width(None).height(44.).plain().placeholder("Find a model").on_edit(|s: &mut CompanionState| &mut s.p.model_find).build(k);
    let mut list = col().key("pick-models").w_full().px(6.).py(6.).shrink().min_h(0.).max_h(290.).scroll(ScrollSpec::default());
    let mut ais = s.ready_ais();
    ais.sort_by_key(|kind| *kind != s.cfg_snapshot.provider);
    let mut found = false;
    for kind in ais {
        let name = settings::known_as(&kind);
        let models: Vec<ModelInfo> = models_of(s, &kind).into_iter().filter(|m| wanted.is_empty() || m.name.to_lowercase().contains(&wanted) || name.to_lowercase().contains(&wanted)).collect();
        if models.is_empty() { continue; }
        found = true;
        list = list.child(el().px(11.).pt(9.).pb(3.).child(say(name, 12.5, 480., text_dim())));
        for m in models.into_iter().take(40) {
            let on = kind == s.cfg_snapshot.provider && m.id == s.cfg_snapshot.model;
            let (kind, id) = (kind.clone(), m.id.clone());
            list = list.child(ticked(format!("pick-{}-{}", kind.id(), m.id), &m.name, best_for(&m.id, &m.name), on).on_press(move |s: &mut CompanionState| { s.choose_model(&kind, &id); s.p.picker = None; }));
        }
    }
    if !found { list = list.child(el().px(11.).py(12.).child(quiet("No model has that name."))); }
    let efforts = settings::efforts_of(s);
    let more = short_line("pick-add".into(), &I_PLUS, i18n::say("Add another AI")).on_press(|s: &mut CompanionState| s.open_settings(Some(settings::AI)));
    card.w(348.).shrink().min_h(0.).child(el().w_full().px(6.).child(find)).child(el().w_full().h(1.).fill(border_subtle())).child(list).child(el().w_full().h(1.).fill(border_subtle()))
        .children((efforts.len() > 1).then(|| col().w_full().px(12.).pt(10.).pb(4.).gap(7.).child(say(i18n::say("Thinking"), 12.5, 480., text_dim())).child(settings::thinking(s, efforts))))
        .child(el().w_full().px(6.).py(5.).child(more))
}

/// What a model is good for, in a few words. Goes by the usual names of sizes, so that it also works for new
/// models of any AI. Nothing for a name that does not tell.
fn best_for(id: &str, name: &str) -> &'static str {
    let all = format!("{id} {name}").to_lowercase();
    let parts: Vec<&str> = all.split(|c: char| !c.is_alphanumeric()).collect();
    let has = |names: &[&str]| parts.iter().any(|p| names.contains(p));
    if has(&["haiku", "mini", "nano", "lite", "flash", "small", "tiny", "instant", "hydrogen", "helium", "spark"]) { "Best for quick, small jobs" }
    else if has(&["opus", "pro", "max", "ultra", "large", "astra", "carbon", "reasoner", "fable"]) { "Best for hard and long jobs" }
    else if has(&["sonnet", "medium", "terra", "neon", "plus"]) { "Best for most jobs" }
    else { "" }
}

#[test]
fn a_model_says_what_it_is_best_for() {
    for (id, want) in [("claude-opus-5-6", "hard"), ("claude-sonnet-5-6", "most"), ("claude-haiku-5-5", "quick"), ("gpt-6.3-astra", "hard"), ("gpt-5.4-mini", "quick"),
        ("gemini-helium", "quick"), ("gemini-neon", "most"), ("deepseek-v4.1-flash-free", "quick"), ("o3-pro", "hard")] {
        assert!(best_for(id, id).contains(want), "{id}");
    }
    assert!(best_for("default", "Default").is_empty() && best_for("prometheus", "Prometheus").is_empty(), "no guess");
}

/* ---------- a task as a talk ---------- */

/// What was opened, and all that was done there until something else was opened.
fn parts_of(steps: &[Done]) -> Vec<&[Done]> {
    let opens = |s: &Done| matches!(s.tool.as_str(), "open_url" | "open_app" | "open_path" | "switch_tab" | "research");
    let (mut all, mut from) = (Vec::new(), 0);
    for at in 1..=steps.len() {
        // The same place again is no new line.
        if at == steps.len() || opens(&steps[at]) && steps[at].say != steps[from].say { all.push(&steps[from..at]); from = at; }
    }
    all
}

/// A step that was kept before the whole path was.
pub(super) fn done_of(step: &Step) -> Done {
    Done { id: String::new(), tool: step.tool.clone(), say: shortcuts::label(step), app: String::new(), ms: 0, ok: true }
}

fn path_of(t: &Task) -> Vec<Done> {
    if !t.done.is_empty() { return t.done.clone(); }
    let old: Vec<Done> = t.steps.iter().filter(|s| !s.ai).map(done_of).collect();
    if !old.is_empty() { return old; }
    if t.ok.is_none() { return old; }
    // Nothing was done on the computer. That is a step too, so no message is without its path.
    let (tool, words) = if t.ok == Some(true) { ("ai", "Answered you. Nothing was changed on the computer") } else if t.asks() { ("ai", "Asked you something") } else { ("stop", "Stopped before the first step") };
    vec![Done { id: String::new(), tool: tool.into(), say: i18n::say(words).to_string(), app: String::new(), ms: 0, ok: true }]
}

fn tool_sign(tool: &str) -> &'static Icon {
    match tool {
        "open_url" | "research" => &I_GLOBE, "open_app" | "switch_tab" | "window_control" | "list_apps" | "list_windows" => &I_WINDOW, "open_path" | "read_file" | "list_files" | "recycle_files" => &I_FOLDER,
        "type_text" | "set_value" | "clipboard_write" => &I_TYPE, "hotkey" => &I_KEY, "scroll" => &I_DOWN, "toggle" => &I_GEAR, "screenshot" | "inspect" | "read_page" | "snippet" => &I_EYE,
        "draw" | "draw_strokes" | "note" | "highlight" | "annotate_screen" => &I_PEN, "ai" | "memory_save" | "memory_search" | "memory_read" => &I_BRAIN, "stop" => &I_STOP, _ => &I_TAP,
    }
}

/// The program and the time of a step, in small letters.
fn about_step(one: &Done, ms: u64) -> String {
    let app = one.app.split_whitespace().map(|w| { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) }).collect::<Vec<_>>().join(" ");
    let time = if ms < 1000 { String::new() } else { pages::took(ms) };
    let all: Vec<String> = [if app.is_empty() { app } else { format!("in {app}") }, time, if one.ok { String::new() } else { "did not work".into() }].into_iter().filter(|p| !p.is_empty()).collect();
    all.join(", ")
}

/// The small picture of a step. A press shows it large.
fn shot(s: &CompanionState, id: &str, wide: f32) -> Option<El> {
    let picture = s.p.shots.get(id)?;
    let of = id.to_owned();
    Some(el().key(id.to_owned()).size(wide, wide * 0.5625).radius(9.).clip_rounded(9.).fill(bg_code()).border(1., border_subtle()).pixels_fit(picture, rune::SurfaceFit::Fill)
        .role("button").label("See this step large").on_press(move |s: &mut CompanionState| s.show_large(&of)))
}

pub(super) fn large_picture(s: &CompanionState) -> Option<El> {
    let id = s.p.large.as_ref()?;
    // The small one is there until the sharp one has come.
    let picture = s.p.large_shot.as_ref().filter(|(of, _)| of == id).map(|(_, p)| p).or_else(|| s.p.shots.get(id))?;
    Some(row().key("large-picture").pin(Some(0.), Some(0.), Some(0.), Some(0.)).center().px(36.).py(44.).fill(Color::srgb(0).alpha(0.78)).role("button").label("Close the picture")
        .on_press(|s: &mut CompanionState| s.p.large = None)
        .child(el().w_full().h_full().pixels_fit(picture, rune::SurfaceFit::Fit)))
}

/// The step that gives a place its name: what was done there, and not that it looked first.
fn main_of(part: &[Done]) -> usize {
    let looks = |d: &Done| matches!(d.tool.as_str(), "screenshot" | "snippet" | "inspect" | "read_page" | "wait" | "watch_dom" | "list_windows" | "list_apps" | "list_files" | "memory_search" | "memory_read");
    if looks(&part[0]) { part.iter().position(|d| !looks(d)).unwrap_or(0) } else { 0 }
}

/// What else was done in this place, and how long all of it took. "Read the page, clicked “Reviews” · 14 s"
fn about_part(part: &[Done], main: usize) -> String {
    let mut others: Vec<String> = Vec::new();
    for (_, one) in part.iter().enumerate().filter(|(n, _)| *n != main) {
        let mut c = one.say.chars();
        let words = if others.is_empty() { one.say.clone() } else { c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect()) };
        if !others.iter().any(|o| o.eq_ignore_ascii_case(&words)) { others.push(words); }
    }
    let more = others.len().saturating_sub(2);
    others.truncate(2);
    let mut words = others.join(", ");
    if more > 0 { words += &format!(" +{more}"); }
    let (ms, failed) = (part.iter().map(|d| d.ms).sum::<u64>(), part.iter().filter(|d| !d.ok).count());
    let failed = match failed { 0 => String::new(), _ if part.len() == 1 => "did not work".into(), n => format!("{n} did not work") };
    [words, if ms < 1000 { String::new() } else { took(ms) }, failed].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The steps as a path inside the chat, one line for each place. A press on a line shows every tool used there.
fn timeline_of(s: &CompanionState, t: &Task, now: Option<&str>) -> El {
    let steps = path_of(t);
    let parts = parts_of(&steps);
    let large = s.cfg_snapshot.large_step_pictures;
    let count = parts.len() + usize::from(now.is_some());
    let dot = |color: Color| el().size(10., 10.).radius(5.).fill(color);
    let path = |n: usize, sign: El, body: El| {
        let line = |on: bool| el().w(1.5).fill(if on { border_strong() } else { Color::TRANSPARENT });
        row().w_full().gap(11.).items_stretch().child(col().w(18.).items_center().child(line(n > 0).h(5.)).child(row().size(18., 18.).center().child(sign)).child(line(n + 1 < count).grow(1.).min_h(4.)))
            .child(col().grow(1.).shrink().min_w(0.).pb(if n + 1 == count { 2. } else { 14. }).child(body))
    };
    let mut all = col().key("path").w_full().px(8.);
    for (n, part) in parts.iter().enumerate() {
        let main = main_of(part);
        let first = &part[main];
        let more: Vec<&Done> = part.iter().enumerate().filter(|(n, _)| *n != main).map(|(_, d)| d).collect();
        let open = !more.is_empty() && s.p.folds.get(&(t.id.clone(), n)).copied().unwrap_or(false);
        let about = about_part(part, main);
        let of = (t.id.clone(), n);
        let mut head = col().key(format!("step-{n}")).w_full().min_w(0.).pt(3.).child(say(first.say.clone(), 14.5, 560., if first.ok { text_primary() } else { bad() }).wrap())
            .children((!about.is_empty()).then(|| say(about, 13., 440., text_dim()).wrap()));
        if !more.is_empty() {
            head = head.role("button").label(first.say.clone()).help(if open { "Show less" } else { "Show every step here" }).on_press(move |s: &mut CompanionState| { s.p.folds.insert(of.clone(), !open); });
        }
        // It shows how this part ended.
        let picture = part.iter().rev().find_map(|d| shot(s, &d.id, if large { 380. } else { 104. }));
        let tools = open.then(|| col().w_full().pt(6.).children(more.iter().map(|one| {
            let about = about_step(one, one.ms);
            row().w_full().min_h(32.).py(3.).gap(10.).items_center().child(icon(tool_sign(&one.tool), 15.).color(if one.ok { text_dim() } else { bad() }))
                .child(say(one.say.clone(), 13.5, 430., text_muted()).shrink().min_w(0.).wrap()).child(el().grow(1.)).children((!about.is_empty()).then(|| quiet(about)))
        })));
        let body = if large { col().w_full().gap(9.).child(head).children(picture) } else { row().w_full().gap(14.).items_start().child(head.grow(1.).shrink()).children(picture) };
        let color = if first.tool == "stop" { text_dim() } else if first.ok { good() } else { bad() };
        all = all.child(path(n, dot(color), col().w_full().child(body).children(tools)));
    }
    if let Some(now) = now {
        // The window as it is now belongs to the step that is being done.
        let live = s.p.picture.as_ref().map(|picture| el().key("live-picture").size(380., 214.).radius(12.).clip_rounded(12.).fill(bg_code()).pixels_fit(picture, rune::SurfaceFit::Fit));
        all = all.child(path(parts.len(), dot(accent()), col().w_full().gap(9.).child(col().w_full().min_w(0.).pt(3.).child(alive(now, 14.5).wrap())).children(live)));
    }
    all
}

/// The newest picture of the window in front. `Some(None)` when that window is private, so the last picture goes too.
/// `None` when there is nothing new: this app is in front, or the picture failed.
pub(super) fn picture_of_work(cfg: &AppConfig) -> Option<Option<rune::Pixels>> {
    let Some((mut shot, _)) = shot_of_work(cfg, buadive_cursor::ScreenResolution::P480)? else { return Some(None) };
    for p in shot.bgra.chunks_exact_mut(4) { p.swap(0, 2); p[3] = 255; }
    Some(Some(rune::Pixels::from_rgba(shot.width, shot.height, shot.bgra)))
}

type Shot = (buadive_cursor::RawBgraFrame, buadive_uia::Rect);

fn shot_of_work(cfg: &AppConfig, size: buadive_cursor::ScreenResolution) -> Option<Option<Shot>> {
    use buadive_cursor::{capture_raw_bgra_frame, ScreenshotScope};
    let front = buadive_uia::work_window()?;
    if buadive_uia::is_self_window(&front) { return None; }
    if cfg.is_app_excluded(&front.process_name, &front.title) { return Some(None); }
    let shot = capture_raw_bgra_frame(size, ScreenshotScope::Window).ok()?;
    // Another window or page may have come to the front in between, and that one could be private.
    let now = buadive_uia::work_window()?;
    if cfg.is_app_excluded(&now.process_name, &now.title) { return Some(None); }
    if now.hwnd != front.hwnd || now.process_name != front.process_name || now.title != front.title || now.rect != front.rect { return None; }
    Some(Some((shot, front.rect)))
}

/// Pages for signing in, paying and private windows are never kept, whatever the user has listed.
fn too_private(title: &str) -> bool {
    let title = title.to_lowercase();
    ["password", "passcode", "sign in", "sign-in", "signin", "log in", "login", "log-in", "two-factor", "verification code", "checkout", "payment", "bank", "incognito", "inprivate", "private browsing",
        "anmelden", "passwort", "connexion", "mot de passe", "iniciar sesión", "contraseña", "ingia", "nenosiri"].iter().any(|word| title.contains(word))
}

/// A ring where it clicked.
fn ring(shot: &mut buadive_cursor::RawBgraFrame, at: (f32, f32)) {
    let (r, g, b) = buadive_cursor::style::accent().light;
    // As large on a sharp picture as on a small one.
    let size = (shot.width as f32 / 640.).max(1.);
    for y in 0..shot.height { for x in 0..shot.width {
        let far = (x as f32 - at.0).hypot(y as f32 - at.1) / size;
        let ink = if far < 3. || (9. ..12.).contains(&far) { Some([b, g, r]) } else if (12. ..13.5).contains(&far) || (7.5..9.).contains(&far) { Some([30, 20, 30]) } else { None };
        if let Some(ink) = ink { let i = ((y * shot.width + x) * 4) as usize; if let Some(p) = shot.bgra.get_mut(i..i + 3) { p.copy_from_slice(&ink); } }
    } }
}

fn small_jpeg(mut shot: buadive_cursor::RawBgraFrame, at: Option<(f32, f32)>) -> Option<Vec<u8>> {
    if let Some(at) = at { ring(&mut shot, at); }
    let rgb: Vec<u8> = shot.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70).encode(&rgb, shot.width, shot.height, image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

/// Keeps a small picture after each step, while that is switched on. One thread does it, so no step waits.
pub fn keep_step_pictures(cfg: std::sync::Arc<parking_lot::RwLock<AppConfig>>) {
    let (tell, steps) = std::sync::mpsc::channel::<(String, Option<(i32, i32)>)>();
    let on = cfg.clone();
    buadive_core::done::on_step(move |id, pointed| if on.read().step_pictures { let _ = tell.send((id.to_owned(), pointed.then(buadive_cursor::pointer_position).flatten())); });
    let run = move || {
        buadive_core::done::tidy();
        let mut made = 0;
        while let Ok((id, at)) = steps.recv() {
            // The page needs a moment to show what the step did.
            std::thread::sleep(std::time::Duration::from_millis(160));
            let cfg = cfg.read().clone();
            if !cfg.step_pictures || buadive_uia::work_window().is_none_or(|w| too_private(&w.title)) { continue; }
            let Some(Some((shot, area))) = shot_of_work(&cfg, buadive_cursor::ScreenResolution::P720) else { continue };
            if buadive_uia::work_window().is_none_or(|w| too_private(&w.title)) { continue; }
            let (wide, tall) = ((area.right - area.left).max(1) as f32, (area.bottom - area.top).max(1) as f32);
            let at = at.map(|(x, y)| ((x - area.left) as f32 / wide * shot.width as f32, (y - area.top) as f32 / tall * shot.height as f32));
            let Some(jpeg) = small_jpeg(shot, at) else { continue };
            if let Err(e) = buadive_core::done::keep_picture(&id, &jpeg) { tracing::warn!("A picture of a step was not kept: {e}"); }
            made += 1;
            if made % 25 == 0 { buadive_core::done::tidy(); }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("step-pictures".into()).spawn(run) { tracing::warn!("No pictures of steps: {e}"); }
}

/// `most` is how wide it may be. Small ones in the path would fill the memory otherwise.
fn pixels_of(jpeg: &[u8], most: u32) -> Option<rune::Pixels> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    let picture = if picture.width() > most { picture.thumbnail(most, most) } else { picture }.to_rgba8();
    Some(rune::Pixels::from_rgba(picture.width(), picture.height(), picture.into_raw()))
}

const SMALL_SHOT: u32 = 360;

impl CompanionState {
    /// Small pictures in the chat, or large ones.
    pub(super) fn size_pictures(&mut self, large: bool) {
        if self.cfg_snapshot.large_step_pictures == large { return; }
        self.cfg_snapshot.large_step_pictures = large;
        self.commit_config(true);
        // They are read again in the new size. Examples have none to read.
        if self.app_handle.is_some() && self.deps.is_some() {
            self.p.shots.clear();
            self.p.no_shot.clear();
            self.load_shots(None);
        }
    }

    fn show_large(&mut self, id: &str) {
        self.p.large = Some(id.to_owned());
        let Some(app) = self.app_handle.clone() else { return };
        let id = id.to_owned();
        std::thread::spawn(move || if let Some(picture) = buadive_core::done::read_picture(&id).and_then(|jpeg| pixels_of(&jpeg, u32::MAX)) {
            app.update(move |s, _| s.p.large_shot = Some((id, picture)));
        });
    }

    /// Brings the pictures of a task, or of the one on Home, without holding up the window.
    pub(super) fn load_shots(&mut self, task: Option<&str>) {
        let Some(app) = self.app_handle.clone() else { return };
        let of: Vec<&Task> = match task { Some(id) => { let chat = self.p.tasks.iter().find(|t| t.id == id).map(|t| t.chat().to_owned()); self.p.tasks.iter().filter(|t| Some(t.chat()) == chat.as_deref()).collect() } None => self.p.now.iter().chain(self.p.earlier.iter().rev()).collect() };
        // Old ones may have no picture any more. They are not looked for again and again.
        // Large ones are sharper, and fewer, so they do not fill the memory.
        let (most, wide) = if self.cfg_snapshot.large_step_pictures { (60, 2 * SMALL_SHOT) } else { (120, SMALL_SHOT) };
        let ids: Vec<String> = of.iter().flat_map(|t| &t.done).take(most).map(|d| d.id.clone()).filter(|id| !self.p.shots.contains_key(id)).collect();
        let ids: Vec<String> = if task.is_some() { ids } else { ids.into_iter().filter(|id| !self.p.no_shot.contains(id)).collect() };
        if ids.is_empty() { return; }
        std::thread::spawn(move || {
            let (mut found, mut none) = (Vec::new(), Vec::new());
            for id in ids {
                match buadive_core::done::read_picture(&id).and_then(|jpeg| pixels_of(&jpeg, wide)) { Some(p) => found.push((id, p)), None => none.push(id) }
            }
            if found.is_empty() && none.is_empty() { return; }
            app.update(move |s, _| {
                s.p.shots.extend(found);
                // The picture of a running job may still be on its way to the disk.
                if !s.live_status.running { s.p.no_shot.extend(none); }
            });
        });
    }
}

/// How long it worked, above its path.
fn worked(t: &Task) -> El {
    let good_end = t.ok == Some(true) || t.asks();
    let words = format!("{} {}", i18n::say(if good_end { "Worked for" } else { "Stopped after" }), took(t.ms));
    row().key("worked").w_full().h(34.).px(8.).gap(10.).items_center().child(row().w(18.).justify_center().child(if good_end { icon(&I_OK, 16.).color(good()) } else { icon(&I_STOP, 13.).color(bad()) }))
        .child(say(words, 14., 460., if good_end { text_muted() } else { bad() }))
}

/// While it works: the path so far, with the live picture at the step that is being done.
fn work(s: &CompanionState, t: &Task, now: &str) -> El {
    col().w_full().gap(6.).child(row().px(3.).gap(8.).items_center().child(pet::living(s, "pet-works", 28.)).child(say(i18n::say("Working"), 14., 460., text_muted()))).child(timeline_of(s, t, Some(now)))
}

/// What the user asked. A long one takes the whole width, because only then does it know where to break.
fn asked(goal: &str) -> El {
    let wide: usize = goal.chars().map(|c| if c as u32 > 0x2E80 { 2 } else { 1 }).sum();
    let words = say(goal.to_owned(), 15., 450., text_primary()).wrap();
    let around = col().key("asked").min_w(0.).px(17.).py(10.).radius(20.).fill(bg_surface());
    if wide > 54 || goal.contains('\n') { around.grow(1.).flex_basis(0.).child(words) } else { around.shrink().child(words) }
}

/// One task: the newest one while `live`, or one of before.
fn talk(s: &CompanionState, k: &Kit, t: &Task, live: bool) -> El {
    let running = live && s.live_status.running;
    let goal = if running && !s.live_status.goal.trim().is_empty() { &s.live_status.goal } else { &t.goal };
    let now = if s.live_status.tool_text.trim().is_empty() { &s.live_status.status_text } else { &s.live_status.tool_text };
    let now = if now.trim().is_empty() { "Thinking" } else { now.trim() };
    let mut inside = col().w_full();
    // All that was said before in this chat is above, each with its path and its reply.
    let before: Vec<&Task> = if live { s.p.earlier.iter().collect() } else { s.p.tasks.iter().rev().filter(|o| o.chat() == t.chat() && o.id != t.id && o.at <= t.at).collect() };
    for old in &before { inside = inside.child(col().key(format!("talk-{}", old.id)).w_full().pb(38.).child(said_before(s, old))); }
    inside = inside.child(row().w_full().justify_end().pl(90.).pb(26.).child(asked(goal)));
    if live {
        let told: Vec<El> = notices(s).into_iter().collect();
        if !told.is_empty() { inside = inside.child(col().w_full().gap(10.).pb(14.).children(told)); }
    }
    if running {
        inside = inside.child(work(s, t, now));
    } else {
        let head = match t.ok {
            None if live => Some(row().gap(11.).px(8.).min_h(38.).items_center().child(pet::living(s, "pet-works", 30.)).child(alive("One moment", 15.))),
            _ => Some(worked(t)),
        };
        inside = inside.child(row().w_full().children(head));
        for rule in &t.rules { inside = inside.child(el().w_full().px(8.).pt(4.).child(quiet(format!("{}: {rule}", i18n::say("Used your rule"))).wrap())); }
        if t.ok.is_some() { inside = inside.child(el().w_full().pt(4.).child(timeline_of(s, t, None))); }
        if !t.answer.trim().is_empty() && !t.only_stopped() { inside = inside.child(el().w_full().px(8.).pt(20.).child(answer_of(s, &t.answer))); }
        let sources = buadive_core::done::sources(&t.answer, &t.done);
        if !sources.is_empty() {
            inside = inside.child(row().w_full().flex_wrap().px(8.).pt(12.).gap(7.).items_center().child(quiet("Sources")).children(sources.into_iter().map(|site| row().h(26.).px(10.).items_center().radius(8.).fill(bg_surface()).child(say(site, 12.5, 470., text_muted())))));
        }
        if live { inside = inside.children(next_steps(t)); }
        if t.ok.is_some() { inside = inside.child(actions(s, t, live)); }
        if !live {
            inside = inside.child(quiet(format!("{}, {}", day(t.at), clock(t.at))).px(8.).pt(10.));
            if let Some(run) = s.runs.iter().find(|r| t.id.starts_with(&r.run_id)) { inside = inside.child(el().w_full().pt(8.).child(details(s, k, run))); }
        }
    }
    let end = if running { round(&I_STOP, "Stop", "job-stop", text_primary(), bg_void(), |s| s.stop_active()) } else { round(&I_UP, "Do it", "ask-go", accent(), on_accent(), |s| s.submit_goal()) };
    let dock = row().w_full().max_w(740.).pl(12.).pr(8.).py(7.).gap(3.).items_center().radius(27.).fill(bg_field()).border(1., border_subtle()).shadow(6., 24., Color::srgb(0).alpha(0.12))
        .child(el().grow(1.).shrink().min_w(0.).child(words_field(s, k, if running { "Add something, or change it" } else { "What next?" }, 38.))).child(talk_button(s)).child(end);
    col().w_full().grow(1.).shrink().min_h(0.).items_center()
        .child(chat_sheet(if live { format!("page-job-{}", t.id) } else { "page-task".into() }, !before.is_empty(), 796., inside))
        .child(col().w_full().items_center().px(28.).pt(6.).pb(if running { 12. } else { 20. }).gap(7.).child(dock)
            .children(running.then(|| say(i18n::say("You can keep using your computer. Press Esc to stop."), 12.5, 430., text_dim()))))
}

fn said_before(s: &CompanionState, t: &Task) -> El {
    let mut all = col().w_full().child(row().w_full().justify_end().pl(90.).pb(18.).child(asked(&t.goal))).child(worked(t)).child(el().w_full().pt(4.).child(timeline_of(s, t, None)));
    if !t.answer.trim().is_empty() && !t.only_stopped() {
        let words = copied(t);
        all = all.child(el().w_full().px(8.).pt(20.).child(answer_of(s, &t.answer)))
            .child(row().w_full().pt(6.).child(button(Kind::Bare, Some(&I_COPY), "Copy", "job-copy", move |s| s.copy_text(&words, "the answer"))));
    }
    all
}

/// The page of a chat. With more than one message it opens at the newest and stays there while it grows.
fn chat_sheet(key: String, at_end: bool, wide: f32, inside: El) -> El {
    col().key(key).w_full().grow(1.).shrink().min_h(0.).items_center().scroll(if at_end { rune::ScrollSpec::stick_bottom() } else { rune::ScrollSpec::default() })
        .child(inside.w_full().max_w(wide).px(34.).pt(30.).pb(44.))
}

/// What can be done with the answer.
fn actions(s: &CompanionState, t: &Task, live: bool) -> El {
    let (words, note, save, again) = (copied(t), (copied(t), t.goal.clone()), t.id.clone(), t.goal.clone());
    let answered = !t.answer.trim().is_empty() && !t.only_stopped();
    row().w_full().flex_wrap().gap(2.).pt(10.)
        .children(answered.then(|| button(Kind::Bare, Some(&I_COPY), "Copy", "job-copy", move |s| s.copy_text(&words, "the answer"))))
        .children(answered.then(|| button(Kind::Bare, Some(&I_NOTE), "Keep", "job-keep", move |s| {
            s.toast = Some(match buadive_core::kept::add(&note.0, &note.1, None) { Ok(_) => "Kept in Saved".into(), Err(e) => format!("It was not kept: {e}") });
            s.p.notes = buadive_core::kept::list();
        })))
        .children((t.ok == Some(true) && !t.steps.is_empty() && !shortcuts_has(s, &t.goal)).then(|| button(Kind::Bare, Some(&I_BOLT), "Make a shortcut", "job-save", move |s| s.begin_shortcut(Some(save.clone())))))
        .child(button(Kind::Bare, Some(&I_AGAIN), if t.ok == Some(true) { "Do it again" } else { "Try again" }, "task-again", move |s| { s.tab = ActiveTab::Home; s.send(&again); }))
        .children((!live).then(|| delete(s, t.chat().to_owned(), |s, chat| { activity::remove_chat(chat); s.p.earlier.retain(|t| t.chat() != chat); s.p.tasks = activity::list(); s.p.task_open = None; })))
}

/// A task of before, or the page where all of them can be searched.
pub(super) fn past(s: &CompanionState, k: &Kit) -> El {
    if let Some(t) = s.p.task_open.as_ref().and_then(|id| s.p.tasks.iter().chain(&s.p.now).find(|t| t.id == *id)) {
        // The whole chat is shown, so its newest message is the last one.
        return talk(s, k, s.p.tasks.iter().find(|o| o.chat() == t.chat()).unwrap_or(t), false);
    }
    let all = button(Kind::Bare, None, "Every run", "all-runs", |s| s.tab = ActiveTab::Timeline);
    if s.p.tasks.is_empty() {
        return sheet("page-search", 760., col().child(title("Search", "", all)).child(quiet("Your tasks will be here, so you can look back or do them again.")));
    }
    let wanted = s.p.find.text.trim().to_lowercase();
    let find = TextInput::new(&s.p.find).width(None).height(44.).placeholder("Search your tasks and answers").on_edit(|s: &mut CompanionState| &mut s.p.find).label("Search your tasks").build(k);
    let (mut list, mut last) = (col().w_full().gap(1.), String::new());
    for t in s.p.tasks.iter().filter(|t| match s.p.show { 1 => t.ok == Some(true), 2 => t.ok != Some(true), _ => true })
        .filter(|t| wanted.is_empty() || t.goal.to_lowercase().contains(&wanted) || t.answer.to_lowercase().contains(&wanted)) {
        let of = day(t.at);
        if of != last { list = list.child(el().px(11.).pt(16.).pb(4.).child(say(of.clone(), 13., 480., text_dim()))); last = of; }
        let id = t.id.clone();
        list = list.child(row().key(format!("task-{}", t.id)).w_full().px(11.).py(9.).gap(14.).items_center().radius(12.).hover(bg_surface()).role("button").label(t.goal.clone())
            .on_press(move |s: &mut CompanionState| s.open_task(&id)).child(icon(sign_of(looks_like(&t.steps, &t.answer)), 18.).color(text_muted()))
            .child(col().grow(1.).shrink().min_w(0.).child(say(t.goal.clone(), 14.5, 500., text_primary()).truncate()).children(plain(&t.answer).lines().next().filter(|l| !l.is_empty()).map(|l| quiet(l).truncate())))
            .children((t.ok != Some(true)).then(|| if t.asks() { say("Asked you", 13., 500., text_dim()) } else { say("Not finished", 13., 500., bad()) })).child(quiet(clock(t.at))));
    }
    if last.is_empty() { list = list.child(el().px(11.).py(20.).child(quiet("Nothing found. Try another word."))); }
    sheet("page-search", 760., col().gap(12.).child(title("Search", "", all)).child(find)
        .child(chips(["All", "Worked", "Not finished"], Some(s.p.show), "show", |s, i| s.p.show = i)).child(list))
}

#[test]
fn what_was_done_in_one_place_is_one_part() {
    let one = |tool: &str| Done { id: String::new(), tool: tool.into(), say: tool.into(), app: String::new(), ms: 0, ok: true };
    let all = ["click", "open_url", "click", "type_text", "open_app", "switch_tab", "click"].map(one);
    assert_eq!(parts_of(&all).iter().map(|p| p.len()).collect::<Vec<_>>(), [1, 3, 1, 2]);
    // The same place opened again is still one line.
    assert_eq!(parts_of(&["open_url", "click", "open_url", "click"].map(one)).len(), 1);
    assert!(parts_of(&[]).is_empty());
}

#[test]
fn a_picture_of_a_step_is_small_and_private_pages_are_left_out() {
    let (width, height) = (1280, 720);
    let bgra = (0..width * height).flat_map(|i| { let v = if (i / 7 + i / width / 9) % 5 == 0 { 40 } else { 240 }; [v, v, v, 255] }).collect();
    let shot = buadive_cursor::RawBgraFrame { bgra, width, height, orig_left: 0, orig_top: 0, orig_width: width as i32, orig_height: height as i32 };
    let jpeg = small_jpeg(shot, Some((3., 3.))).unwrap();
    assert!(jpeg.len() < 500_000, "{}", jpeg.len());
    assert!(pixels_of(&jpeg, SMALL_SHOT).is_some() && pixels_of(&jpeg, u32::MAX).is_some());
    for title in ["Sign in - Google Accounts", "Checkout", "New InPrivate tab", "My Bank"] { assert!(too_private(title), "{title}"); }
    for title in ["YouTube", "Untitled - Notepad", "Book1 - Excel"] { assert!(!too_private(title), "{title}"); }
}
