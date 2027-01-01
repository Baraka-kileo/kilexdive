//! The list at the side, Home, and a task as a talk: what was asked, how it was done, and what came out.
use super::pages::{answer_of, clock, day, delete, details, mood, notices, shortcuts_has, sheet, title, took, IDEAS};
use super::parts::*;
use super::*;
use buadive_core::activity::{self, Task};
use buadive_core::shortcuts::{self, Step};
use chrono::Utc;
use rune::{Align, Side};

impl CompanionState {
    pub(super) fn new_task(&mut self) {
        self.tab = ActiveTab::Home;
        (self.p.sure, self.p.picker, self.p.unfolded) = (None, None, false);
        self.p.folds.clear();
        // A task that runs stays in view: it can be changed there, or stopped.
        if !self.live_status.running { self.p.watching = false; }
        self.goal_edit.focused = true;
    }

    pub(super) fn search_tasks(&mut self) {
        self.tab = ActiveTab::Activity;
        (self.p.task_open, self.p.sure, self.p.picker) = (None, None, None);
        self.p.find.focused = true;
    }

    pub(super) fn open_task(&mut self, id: &str) {
        self.tab = ActiveTab::Activity;
        (self.p.task_open, self.p.sure, self.p.picker, self.p.unfolded, self.details) = (Some(id.to_owned()), None, None, false, false);
        self.p.folds.clear();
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
fn spinner(size: f32) -> El {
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
    let saved = matches!(s.tab, ActiveTab::Notes | ActiveTab::Shortcuts | ActiveTab::Learn | ActiveTab::Memory);
    let top = col().w_full().gap(1.)
        .child(item("New task", &I_PEN, "Ctrl N", s.tab == ActiveTab::Home && !s.live_status.running && !s.p.watching, |s| s.new_task()))
        .child(item("Search", &I_SEARCH, "Ctrl K", s.tab == ActiveTab::Activity && s.p.task_open.is_none(), |s| s.search_tasks()))
        .child(item("Saved", &I_SAVED, "", saved, |s| { s.tab = ActiveTab::Notes; s.p.sure = None; }));
    let history = if slim { el().grow(1.) } else { history(s) };
    col().w(if slim { 60. } else { 262. }).h_full().px(8.).pt(6.).pb(9.).gap(4.).fill(bg_sidebar()).border_sides([0., 1., 0., 0.], border_subtle())
        .child(brand).child(top).child(history)
        .children(set_up_card(s, slim))
        .child(talk_card(s, slim))
        .child(item("Settings", &I_GEAR, "", s.tab == ActiveTab::Settings, |s| s.open_settings(None)))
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
        let goal = if goal.is_empty() { i18n::say("Working") } else { goal };
        all = all.child(head(last.clone())).child(one("old-now".into(), s.tab == ActiveTab::Home).label(goal.to_owned()).on_press(|s: &mut CompanionState| s.new_task())
            .child(spinner(14.)).child(say(goal, 14., 480., text_primary()).truncate().grow(1.).shrink().min_w(0.)));
    }
    for t in s.p.tasks.iter().take(60) {
        let of = day(t.at);
        if of != last { all = all.child(head(of.clone())); last = of; }
        let id = t.id.clone();
        let on = s.tab == ActiveTab::Activity && s.p.task_open.as_ref() == Some(&t.id);
        all = all.child(one(format!("old-{}", t.id), on).label(t.goal.clone()).on_press(move |s: &mut CompanionState| s.open_task(&id))
            .child(say(t.goal.clone(), 14., 460., text_primary()).truncate().grow(1.).shrink().min_w(0.))
            .children((t.ok != Some(true)).then(|| say("Not finished", 12., 480., bad()))));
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
        let empty = Task { id: String::new(), at: Utc::now(), goal: s.live_status.goal.clone(), ok: None, ms: 0, answer: String::new(), steps: Vec::new(), rules: Vec::new(), how: Vec::new() };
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
        .child(living_face(74., mood(s), s.p.blink)).child(el().h(14.))
        .child(say(i18n::say(if s.voice_ui.listening { "I’m listening" } else { "What can I do for you?" }), 30., 620., text_primary())).child(el().h(24.))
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
pub(super) fn parts_of(steps: &[Step]) -> Vec<&[Step]> {
    let opens = |s: &Step| matches!(s.tool.as_str(), "open_url" | "open_app" | "open_path" | "switch_tab");
    let (mut all, mut from) = (Vec::new(), 0);
    for at in 1..=steps.len() {
        if at == steps.len() || opens(&steps[at]) { all.push(&steps[from..at]); from = at; }
    }
    all
}

fn tool_sign(step: &Step) -> &'static Icon {
    if step.ai { return &I_BRAIN; }
    match step.tool.as_str() {
        "open_url" => &I_GLOBE, "open_app" | "switch_tab" => &I_WINDOW, "open_path" => &I_FOLDER, "type_text" | "set_value" => &I_TYPE, "hotkey" => &I_KEY, "scroll" => &I_DOWN, "toggle" => &I_GEAR, _ => &I_TAP,
    }
}

/// The steps as a path. Each part opens and shows the tools that were used.
fn timeline_of(s: &CompanionState, t: &Task, now: Option<&str>) -> El {
    let parts = parts_of(&t.steps);
    let count = parts.len() + usize::from(now.is_some());
    let path = |n: usize, sign: El, body: El| {
        let line = |on: bool| el().w(1.5).fill(if on { border_strong() } else { Color::TRANSPARENT });
        row().w_full().gap(13.).items_stretch().child(col().w(22.).items_center().child(line(n > 0).h(9.)).child(row().size(22., 22.).center().child(sign)).child(line(n + 1 < count).grow(1.).min_h(4.)))
            .child(col().grow(1.).shrink().min_w(0.).child(body))
    };
    let mut all = col().w_full();
    for (n, part) in parts.iter().enumerate() {
        let more = &part[1..];
        // While it works, the newest part shows by itself what is done.
        let open = !more.is_empty() && s.p.folds.get(&n).copied().unwrap_or(now.is_some() && n + 1 == parts.len());
        let mut head = row().key(format!("step-{n}")).w_full().min_h(40.).px(8.).gap(10.).items_center().radius(10.)
            .child(say(shortcuts::label(&part[0]), 15., 500., text_primary()).shrink().min_w(0.).wrap()).child(el().grow(1.));
        if !more.is_empty() {
            head = head.child(say(format!("{} more", more.len()), 13., 430., text_dim())).child(icon(if open { &I_UP_SMALL } else { &I_DOWN }, 14.).color(text_dim()))
                .hover(bg_surface()).role("button").label(shortcuts::label(&part[0])).on_press(move |s: &mut CompanionState| { s.p.folds.insert(n, !open); });
        }
        let tools = open.then(|| col().w_full().pl(8.).pb(8.).children(more.iter().map(|step| row().w_full().min_h(31.).gap(10.).items_center()
            .child(icon(tool_sign(step), 15.).color(text_dim())).child(say(shortcuts::label(step), 14., 430., text_muted()).shrink().min_w(0.).wrap()))));
        all = all.child(path(n, icon(if part[0].ai { &I_BRAIN } else { &I_OK }, 17.).color(good()), col().w_full().child(head).children(tools)));
    }
    if let Some(now) = now {
        all = all.child(path(parts.len(), spinner(17.), row().w_full().min_h(40.).px(8.).items_center().child(alive(now, 15.).shrink().min_w(0.).wrap())));
    }
    all
}

/// The newest picture of the window in front. `Some(None)` when that window is private, so the last picture goes too.
/// `None` when there is nothing new: this app is in front, or the picture failed.
pub(super) fn picture_of_work(cfg: &AppConfig) -> Option<Option<rune::Pixels>> {
    use buadive_cursor::{capture_raw_bgra_frame, ScreenResolution, ScreenshotScope};
    let front = buadive_uia::foreground_window()?;
    if buadive_uia::is_self_window(&front) { return None; }
    if cfg.is_app_excluded(&front.process_name, &front.title) { return Some(None); }
    let mut shot = capture_raw_bgra_frame(ScreenResolution::P480, ScreenshotScope::Window).ok()?;
    // Another window or page may have come to the front in between, and that one could be private.
    let now = buadive_uia::foreground_window()?;
    if cfg.is_app_excluded(&now.process_name, &now.title) { return Some(None); }
    if now.hwnd != front.hwnd || now.process_name != front.process_name || now.title != front.title || now.rect != front.rect { return None; }
    for p in shot.bgra.chunks_exact_mut(4) { p.swap(0, 2); p[3] = 255; }
    Some(Some(rune::Pixels::from_rgba(shot.width, shot.height, shot.bgra)))
}

/// With "Timeline" the steps are there until they are folded. The other looks keep them folded.
fn shows_steps(s: &CompanionState) -> bool { s.p.unfolded != (s.cfg_snapshot.chat_style == 0) }

fn fold(s: &CompanionState, words: El, key: &'static str) -> El {
    row().key(key).min_h(38.).px(8.).gap(8.).items_center().radius(10.).hover(bg_surface()).role("button").label("Show or hide the steps")
        .on_press(|s: &mut CompanionState| s.p.unfolded = !s.p.unfolded).child(words).child(icon(if shows_steps(s) { &I_UP_SMALL } else { &I_DOWN }, 14.).color(text_dim()))
}

fn work(s: &CompanionState, t: &Task, now: &str) -> El {
    let steps = || shows_steps(s).then(|| timeline_of(s, t, Some(now)));
    let count = match t.steps.len() { 0 => String::new(), 1 => "1 step".into(), n => format!("{n} steps") };
    match s.cfg_snapshot.chat_style {
        1 => {
            let picture = match &s.p.picture {
                Some(p) => el().w_full().h(290.).fill(bg_code()).pixels_fit(p, rune::SurfaceFit::Fit),
                None => col().w_full().h(290.).center().gap(8.).fill(bg_code()).child(icon(&I_EYE, 26.).color(text_dim())).child(quiet("The picture comes when it works in another window.")),
            };
            col().w_full().gap(6.).items_start()
                .child(col().w_full().radius(18.).clip_rounded(18.).fill(bg_surface()).child(picture)
                    .child(row().w_full().px(16.).py(13.).gap(12.).items_center().child(spinner(16.)).child(alive(now, 14.5).truncate().grow(1.).shrink().min_w(0.)).child(quiet(count))))
                .child(fold(s, say(if shows_steps(s) { "Hide the steps" } else { "Show the steps" }, 14., 460., text_muted()), "work-fold")).children(steps())
        }
        2 => col().w_full().items_start().child(fold(s, row().gap(11.).items_center().shrink().min_w(0.).child(spinner(16.)).child(alive(now, 15.).truncate().shrink().min_w(0.)).child(quiet(count)), "work-fold")).children(steps()),
        // While it works, the timeline is always there.
        _ => timeline_of(s, t, Some(now)),
    }
}

/// One task: the newest one while `live`, or one of before.
fn talk(s: &CompanionState, k: &Kit, t: &Task, live: bool) -> El {
    let running = live && s.live_status.running;
    let goal = if running && !s.live_status.goal.trim().is_empty() { &s.live_status.goal } else { &t.goal };
    let now = if s.live_status.tool_text.trim().is_empty() { &s.live_status.status_text } else { &s.live_status.tool_text };
    let now = if now.trim().is_empty() { "Thinking" } else { now.trim() };
    let mut inside = col().w_full()
        .child(row().w_full().justify_end().pl(90.).pb(26.).child(el().shrink().min_w(0.).px(17.).py(10.).radius(20.).fill(bg_surface()).child(say(goal.clone(), 15., 450., text_primary()).wrap())));
    if live { inside = inside.child(col().w_full().gap(10.).pb(14.).children(notices(s))); }
    if running {
        inside = inside.child(work(s, t, now));
    } else {
        let head = match t.ok {
            None if live => Some(row().gap(11.).px(8.).min_h(38.).items_center().child(spinner(16.)).child(alive("One moment", 15.))),
            _ if t.steps.is_empty() => (t.ok != Some(true)).then(|| el().px(8.).py(8.).child(say("It stopped here", 14.5, 560., bad()))),
            ok => Some(fold(s, say(format!("{} {}", if ok == Some(true) { "Worked for" } else { "Stopped after" }, took(t.ms)), 14.5, 460., if ok == Some(true) { text_muted() } else { bad() }), "work-fold")),
        };
        inside = inside.child(row().w_full().children(head));
        for rule in &t.rules { inside = inside.child(el().w_full().px(8.).pt(4.).child(quiet(format!("{}: {rule}", i18n::say("Used your rule"))).wrap())); }
        if shows_steps(s) && !t.steps.is_empty() { inside = inside.child(el().w_full().pt(4.).child(timeline_of(s, t, None))); }
        if !t.answer.trim().is_empty() { inside = inside.child(el().w_full().px(8.).pt(12.).child(answer_of(&t.answer))); }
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
        .child(sheet(if live { "page-job" } else { "page-task" }, 796., inside))
        .child(col().w_full().items_center().px(28.).pt(6.).pb(if running { 12. } else { 20. }).gap(7.).child(dock)
            .children(running.then(|| say(i18n::say("You can keep using your computer. Press Esc to stop."), 12.5, 430., text_dim()))))
}

/// What can be done with the answer.
fn actions(s: &CompanionState, t: &Task, live: bool) -> El {
    let (words, note, save, again) = (plain(&t.answer), (plain(&t.answer), t.goal.clone()), t.id.clone(), t.goal.clone());
    let answered = !t.answer.trim().is_empty();
    row().w_full().flex_wrap().gap(2.).pt(10.)
        .children(answered.then(|| button(Kind::Bare, Some(&I_COPY), "Copy", "job-copy", move |s| s.copy_text(&words, "the answer"))))
        .children(answered.then(|| button(Kind::Bare, Some(&I_NOTE), "Keep", "job-keep", move |s| {
            s.toast = Some(match buadive_core::kept::add(&note.0, &note.1, None) { Ok(_) => "Kept in Saved".into(), Err(e) => format!("It was not kept: {e}") });
            s.p.notes = buadive_core::kept::list();
        })))
        .children((t.ok == Some(true) && !t.steps.is_empty() && !shortcuts_has(s, &t.goal)).then(|| button(Kind::Bare, Some(&I_BOLT), "Make a shortcut", "job-save", move |s| s.begin_shortcut(Some(save.clone())))))
        .child(button(Kind::Bare, Some(&I_AGAIN), if t.ok == Some(true) { "Do it again" } else { "Try again" }, "task-again", move |s| { s.tab = ActiveTab::Home; s.send(&again); }))
        .children((!live).then(|| delete(s, t.id.clone(), |s, id| { activity::remove(id); s.p.tasks = activity::list(); s.p.task_open = None; })))
}

/// A task of before, or the page where all of them can be searched.
pub(super) fn past(s: &CompanionState, k: &Kit) -> El {
    if let Some(t) = s.p.task_open.as_ref().and_then(|id| s.p.tasks.iter().chain(&s.p.now).find(|t| t.id == *id)) { return talk(s, k, t, false); }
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
            .children((t.ok != Some(true)).then(|| say("Not finished", 13., 500., bad()))).child(quiet(clock(t.at))));
    }
    if last.is_empty() { list = list.child(el().px(11.).py(20.).child(quiet("Nothing found. Try another word."))); }
    sheet("page-search", 760., col().gap(12.).child(title("Search", "", all)).child(find)
        .child(chips(["All", "Worked", "Not finished"], Some(s.p.show), "show", |s, i| s.p.show = i)).child(list))
}

#[test]
fn what_was_done_in_one_place_is_one_part() {
    let step = |tool: &str| Step { tool: tool.into(), args: serde_json::json!({}), item: None, app: String::new(), ai: false };
    let all = ["click", "open_url", "click", "type_text", "open_app", "switch_tab", "click"].map(step);
    assert_eq!(parts_of(&all).iter().map(|p| p.len()).collect::<Vec<_>>(), [1, 3, 1, 2]);
    assert!(parts_of(&[]).is_empty());
}
