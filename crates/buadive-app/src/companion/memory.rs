//! "Personalization" in Settings: their rules, the page about them, and how jobs go well. What another AI
//! knows about them can be brought here.
use super::pages::delete;
use super::parts::*;
use super::*;
use buadive_core::mine::{self, Ask, Mine, Rule, ABOUT_WORDS};
use rune_kit::{TextArea, TextInput};

const EVERYTHING: &str = "Everything";
/// Kinds of work and websites. The programs of this computer come after them.
const PLACES: [&str; 16] = ["Email", "YouTube", "Gmail", "WhatsApp", "Facebook", "Instagram", "TikTok", "Spotify", "Canva", "ChatGPT", "Google Docs", "Google Drive",
    "Google Calendar", "Amazon", "Wikipedia", "LinkedIn"];

#[derive(Default)]
pub(super) struct Page {
    pub mine: Mine,
    /// The rule that is being changed. Empty for a new one.
    pub open: Option<String>,
    pub when: TextEdit,
    pub then: TextEdit,
    pub place: TextEdit,
    pub places: bool,
    pub about: TextEdit,
    /// Bringing a memory: 0 is closed, then its two steps.
    pub bring: u8,
    pub answer: TextEdit,
    pub found: Vec<(Ask, bool)>,
    pub apps: Vec<String>,
}

impl CompanionState {
    /// Reads the memory again after it changed. What is being typed stays.
    pub(super) fn refresh_memory(&mut self) {
        let typing = self.mem.about.text.trim() != self.mem.mine.about.trim();
        self.mem.mine = mine::now();
        if !typing { self.mem.about = TextEdit::new(&self.mem.mine.about); }
    }

    pub(super) fn open_memory(&mut self, rule: &str) {
        self.setup_page = None;
        if rule == mine::COMMANDS { self.tab = ActiveTab::Shortcuts; return; }
        self.open_settings(Some(settings::MINE));
        self.refresh_memory();
        let found = self.mem.mine.rules.iter().find(|r| r.id == rule).cloned();
        if let Some(rule) = found { self.edit_rule(Some(&rule)); }
    }

    pub(super) fn edit_rule(&mut self, rule: Option<&Rule>) {
        let empty = Rule::default();
        let r = rule.unwrap_or(&empty);
        self.mem.open = Some(r.id.clone());
        (self.mem.when, self.mem.then) = (TextEdit::new(&r.when), TextEdit::new(&r.then));
        self.mem.place = TextEdit::new(if r.place.is_empty() { EVERYTHING } else { &r.place });
        (self.mem.places, self.p.sure) = (false, None);
        if self.mem.apps.is_empty() && let Some(deps) = &self.deps {
            self.mem.apps = deps.harness.executor.apps.search(None, 2000).into_iter().map(|a| a.name).collect();
        }
    }

    fn save_rule(&mut self) {
        let Some(id) = self.mem.open.clone() else { return };
        match mine::put_rule(Some(id.as_str()).filter(|id| !id.is_empty()), &self.mem.when.text, &self.mem.then.text, &self.mem.place.text) {
            Ok(()) => { self.mem.open = None; self.toast = Some("Saved".into()); }
            Err(why) => self.toast = Some(why),
        }
        self.refresh_memory();
    }

    fn save_about(&mut self) {
        self.toast = Some(match mine::set_about(&self.mem.about.text) { Ok(()) => "Saved".into(), Err(why) => why });
        self.mem.mine = mine::now();
    }

    fn save_brought(&mut self) {
        let mut count = 0;
        for (ask, on) in std::mem::take(&mut self.mem.found) {
            if !on { continue; }
            let done = match ask { Ask::Rule(r) => mine::put_rule(None, &r.when, &r.then, &r.place), Ask::About(line) => mine::bring_about(&line), _ => Ok(()) };
            match done { Ok(()) => count += 1, Err(why) => { self.toast = Some(why); } }
        }
        (self.mem.bring, self.mem.answer) = (0, TextEdit::new(""));
        if count > 0 { self.toast = Some(format!("{count} saved")); }
        self.mem.about = TextEdit::new(&self.mem.mine.about);
        self.refresh_memory();
    }
}

fn changed(done: Result<(), String>, s: &mut CompanionState) {
    if let Err(why) = done { s.toast = Some(why); }
    s.refresh_memory();
}

/// All places that have these letters. Everything comes first.
fn places(apps: &[String], typed: &str) -> Vec<String> {
    let typed = typed.trim().to_lowercase();
    // Opened with a place in it, the list still shows all of them.
    let mut all: Vec<String> = std::iter::once(EVERYTHING).chain(PLACES).map(str::to_owned).collect();
    for app in apps { if !all.iter().any(|a| a.eq_ignore_ascii_case(app)) { all.push(app.clone()); } }
    if typed.is_empty() || all.iter().any(|a| a.to_lowercase() == typed) { return all; }
    all.retain(|a| a.to_lowercase().contains(&typed));
    all
}

fn field(name: &str, input: El) -> El {
    col().w_full().gap(6.).child(say(i18n::say(name), 13., 560., text_muted())).child(input)
}

fn editor(s: &CompanionState, k: &Kit) -> El {
    let id = s.mem.open.clone().unwrap_or_default();
    let when = TextInput::new(&s.mem.when).width(None).height(42.).placeholder("I ask for a song").on_edit(|s: &mut CompanionState| &mut s.mem.when).label("When").build(k);
    let then = TextArea::new(&s.mem.then).width(None).auto_grow(2, 5).placeholder("Use the tab that is open").on_edit(|s: &mut CompanionState| &mut s.mem.then).label("Do this").build(k);
    let place = TextInput::new(&s.mem.place).width(None).height(42.).placeholder("An app or a website").on_edit(|s: &mut CompanionState| &mut s.mem.place).label("Where").build(k);
    let found = places(&s.mem.apps, &s.mem.place.text);
    let exact = found.iter().any(|p| p.eq_ignore_ascii_case(s.mem.place.text.trim()));
    let open = s.mem.places || !exact && !s.mem.place.text.trim().is_empty() && !found.is_empty();
    let list = open.then(|| col().key("places").w_full().max_h(210.).px(6.).py(6.).radius(14.).fill(bg_elevated()).scroll(ScrollSpec::default())
        .children(found.into_iter().take(400).map(|p| {
            let chosen = p.clone();
            row().key(format!("place-{p}")).w_full().px(11.).py(7.).radius(9.).hover(bg_hover()).role("button").label(p.clone())
                .on_press(move |s: &mut CompanionState| { s.mem.place = TextEdit::new(&chosen); s.mem.places = false; })
                .child(say(p, 14., 470., text_primary()).truncate())
        })));
    let gone = id.clone();
    col().key("rule-open").w_full().py(16.).gap(14.)
        .child(field("When", when)).child(field("Do this", then))
        .child(field("Where", col().w_full().gap(6.).child(row().w_full().gap(6.).items_center().child(el().grow(1.).shrink().min_w(0.).child(place))
            .child(row().key("places-open").size(42., 42.).center().radius(12.).fill(bg_elevated()).hover(bg_hover()).role("button").label("All apps and websites")
                .on_press(|s: &mut CompanionState| s.mem.places = !s.mem.places).child(icon(if open { &I_UP_SMALL } else { &I_DOWN }, 15.).color(text_muted()))))
            .children(list)))
        .child(row().w_full().gap(6.).items_center()
            .children((!id.is_empty()).then(|| delete(s, gone, |s, id| { s.mem.open = None; changed(mine::remove_rule(id), s); })))
            .child(el().grow(1.))
            .child(button(Kind::Bare, None, "Cancel", "rule-cancel", |s| s.mem.open = None))
            .child(button(Kind::Main, None, "Save", "rule-save", |s| s.save_rule())))
}

fn rule_line(r: &Rule) -> El {
    let rule = r.clone();
    let (first, second) = if r.when.is_empty() { (r.then.clone(), None) } else { (format!("When {}", r.when), Some(r.then.clone())) };
    row().key(format!("rule-{}", r.id)).w_full().py(13.).gap(14.).items_center().role("button").label(r.words())
        .on_press(move |s: &mut CompanionState| s.edit_rule(Some(&rule)))
        .child(col().grow(1.).shrink().min_w(0.).gap(2.).child(say(first, 14.5, 580., text_primary()).wrap()).children(second.map(|t| quiet(t).wrap())))
        .child(tag(if r.place.is_empty() { i18n::say(EVERYTHING) } else { &r.place }))
}

pub(super) fn section(s: &CompanionState, k: &Kit) -> El {
    let m = &s.mem.mine;
    let bring = button(Kind::Plain, None, "Bring my memory", "bring", |s| { s.mem.bring = 1; s.mem.answer = TextEdit::new(""); });
    let pause = switch("Use my memory", "Turn it off and nothing is used or saved. What is here stays.", m.on, "memory-on", |s| { let on = !s.mem.mine.on; changed(mine::set_on(on), s); }, k);
    let mut rules: Vec<El> = Vec::new();
    if s.mem.open.as_deref() == Some("") { rules.push(editor(s, k)); }
    for r in &m.rules { rules.push(if s.mem.open.as_deref() == Some(r.id.as_str()) { editor(s, k) } else { rule_line(r) }); }
    if rules.is_empty() { rules.push(el().w_full().py(16.).child(quiet("No rules yet. Say \u{201c}Remember that when I ask for a song, use the same tab\u{201d}, or press New rule.").wrap())); }
    let count = s.mem.about.text.split_whitespace().count();
    let about = TextArea::new(&s.mem.about).width(None).auto_grow(4, 14).return_inserts_newline(true).placeholder("My name, what I like, how I want things done")
        .on_edit(|s: &mut CompanionState| &mut s.mem.about).label("About me").build(k);
    let typed = s.mem.about.text.trim() != m.about.trim();
    let words = if count > ABOUT_WORDS { format!("{count} of {ABOUT_WORDS} words. Too long, please shorten it.") } else { format!("{count} of {ABOUT_WORDS} words") };
    let mut inside = col().w_full().gap(26.)
        .child(col().w_full().gap(14.).child(row().w_full().gap(16.).items_center().child(quiet("What it knows about you and how you want things done. It stays on this computer.").wrap().grow(1.).shrink().min_w(0.)).child(bring)).child(group([pause])))
        .child(col().w_full().gap(12.)
            .child(row().w_full().items_center().child(h2("My rules").grow(1.)).child(button(Kind::Plain, Some(&I_PLUS), "New rule", "rule-new", |s| s.edit_rule(None))))
            .child(group(rules)))
        .child(col().w_full().gap(12.).child(h2("About me")).child(about)
            .child(row().w_full().gap(12.).items_center().child(say(words, 13., 450., if count > ABOUT_WORDS { bad() } else { text_muted() }).grow(1.))
                .children(typed.then(|| button(Kind::Main, None, "Save", "about-save", |s| s.save_about()))))
            .child(quiet("Every AI gets this page with every task, so keep it short. Passwords and card numbers are never saved.").wrap()));
    if !m.recipes.is_empty() {
        inside = inside.child(col().w_full().gap(12.).child(h2("Jobs it knows how to do")).child(group(m.recipes.iter().map(|r| {
            let note = format!("{} steps{}", r.steps.len(), if r.warning.is_empty() { String::new() } else { format!(". Careful: {}", r.warning) });
            row().w_full().py(9.).gap(14.).items_center().child(col().grow(1.).shrink().min_w(0.).gap(2.).child(say(r.name.clone(), 14.5, 560., text_primary()).truncate()).child(quiet(note).wrap()))
                .child(delete(s, r.id.clone(), |s, id| changed(mine::remove_recipe(id), s)))
        }))));
    }
    inside
}

/// Bringing a memory from ChatGPT, Claude or Gemini, over everything else.
pub(super) fn dialog(s: &CompanionState, k: &Kit) -> Option<El> {
    if s.mem.bring == 0 || s.tab != ActiveTab::Settings || !settings::shows(s, settings::MINE) { return None; }
    let end = |next: &str, key: &'static str, act: fn(&mut CompanionState)| row().w_full().gap(6.).justify_end()
        .child(button(Kind::Bare, None, "Cancel", "bring-cancel", |s| s.mem.bring = 0)).child(button(Kind::Main, None, next, key, act));
    let card = col().key("bring-card").w(560.).max_w(560.).px(26.).py(24.).gap(14.).radius(22.).fill(bg_menu()).border(1., border_subtle()).shadow(16., 50., Color::srgb(0).alpha(0.4))
        .on_press(|_: &mut CompanionState| {});
    let card = if s.mem.bring == 1 {
        let answer = TextArea::new(&s.mem.answer).width(None).auto_grow(4, 9).return_inserts_newline(true).placeholder("Paste it here").on_edit(|s: &mut CompanionState| &mut s.mem.answer).label("Paste the answer").build(k);
        card.child(h2("Bring my memory"))
            .child(say(i18n::say("1. Copy this text and paste it into ChatGPT, Claude or Gemini."), 14., 470., text_primary()).wrap())
            .child(col().w_full().px(15.).py(12.).radius(13.).fill(bg_elevated()).child(quiet(mine::BRING).w_full().min_w(0.).wrap()))
            .child(row().child(button(Kind::Plain, Some(&I_COPY), "Copy the text", "bring-copy", |s| s.copy_text(mine::BRING, "the text"))))
            .child(say(i18n::say("2. Paste its answer here."), 14., 470., text_primary()).wrap()).child(answer)
            .child(end("Next", "bring-next", |s| {
                s.mem.found = mine::suggested(&s.mem.answer.text).into_iter().map(|one| (one, true)).collect();
                if s.mem.found.is_empty() { s.toast = Some("Nothing in it helps with tasks. Paste the whole answer.".into()); } else { s.mem.bring = 2; }
            }))
    } else {
        card.child(h2("Keep these?")).child(quiet("Only what helps with tasks. Untick what you do not want.").wrap())
            .child(col().key("bring-list").w_full().max_h(330.).gap(2.).scroll(ScrollSpec::default()).children(s.mem.found.iter().enumerate().map(|(i, (one, on))| {
                row().key(format!("bring-{i}")).w_full().px(10.).py(9.).gap(12.).items_center().radius(11.).hover(bg_hover()).role("checkbox").label(one.words())
                    .on_press(move |s: &mut CompanionState| if let Some(one) = s.mem.found.get_mut(i) { one.1 = !one.1; })
                    .child(row().size(20., 20.).center().radius(6.).fill(if *on { accent() } else { Color::TRANSPARENT }).border(1.5, if *on { accent() } else { border_strong() })
                        .children(on.then(|| icon(&I_OK, 13.).color(on_accent()))))
                    .child(say(one.words(), 14., 470., text_primary()).wrap().grow(1.).shrink().min_w(0.))
            })))
            .child(end("Save", "bring-save", |s| s.save_brought()))
    };
    Some(col().key("bring-shade").pin(Some(0.), Some(0.), Some(0.), Some(0.)).center().px(20.).py(20.).fill(Color::srgb(0).alpha(0.45)).on_press(|s: &mut CompanionState| s.mem.bring = 0).child(card))
}

/// What the page looks like for a picture.
pub(super) fn example(s: &mut CompanionState) {
    let rule = |id: &str, when: &str, then: &str, place: &str| Rule { id: id.into(), when: when.into(), then: then.into(), place: place.into() };
    s.mem.mine.rules = vec![rule("r1", "I ask for a song", "Use the YouTube tab that is open. Do not open another.", "YouTube"),
        rule("r2", "I write an email", "Keep it short and sign with my name.", "Email"), rule("r3", "I ask for a table", "Make it in Excel, not in the chat.", "")];
    s.mem.mine.about = "My name is Sam.\nI like cooking videos.\nWrite to me in simple English.".into();
    s.mem.about = TextEdit::new(&s.mem.mine.about);
    s.mem.apps = ["Calculator", "Excel", "File Explorer", "Notepad", "Paint", "Word"].map(str::to_owned).to_vec();
    (s.tab, s.settings_page) = (ActiveTab::Settings, settings::MINE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_has_every_app_of_the_computer() {
        let apps: Vec<String> = (0..60).map(|i| format!("Program {i}")).chain(["YouTube".into()]).collect();
        let all = places(&apps, "");
        assert_eq!((all[0].as_str(), all.len()), (EVERYTHING, 1 + PLACES.len() + 60), "each once");
        assert_eq!(places(&apps, "everything").len(), all.len(), "opened again, it shows all of them");
        assert_eq!(places(&apps, "ram 59"), all[all.len() - 1..]);
        assert_eq!(places(&apps, "gram 5").len(), 11);
    }

    #[test]
    fn the_page_changes_a_rule_and_reads_a_brought_memory() {
        let mut state = CompanionState::preview_demo();
        example(&mut state);
        let mut rt = super::super::tests::shown(state);
        rt.click("rule-r1");
        rt.frame(0.1);
        assert_eq!(rt.state.mem.when.text, "I ask for a song");
        rt.click("places-open");
        rt.frame(0.1);
        rt.click("place-Email");
        rt.frame(0.1);
        assert_eq!(rt.state.mem.place.text, "Email");
        rt.click("rule-cancel");
        rt.frame(0.1);
        assert!(rt.state.mem.open.is_none() && rt.state.mem.mine.rules[0].place == "YouTube", "nothing is kept without Save");
        rt.click("bring");
        rt.frame(0.1);
        rt.update(|s, _| s.mem.answer = TextEdit::new("RULE: When I write an email, keep it short\nABOUT: My name is Sam\nABOUT: My password is hunter2"));
        rt.frame(0.1);
        rt.click("bring-next");
        rt.frame(0.1);
        assert_eq!((rt.state.mem.bring, rt.state.mem.found.len()), (2, 2), "the password is left out");
        rt.click("bring-1");
        rt.frame(0.1);
        assert!(!rt.state.mem.found[1].1);
        rt.update(|s, tx| assert!(super::super::handle_key_capture(s, &rune::Key::Escape.into(), tx)));
        assert_eq!(rt.state.mem.bring, 0);
    }
}
