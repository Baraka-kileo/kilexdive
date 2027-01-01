//! The pages of the window: every run, what is saved, and the first set-up.
use super::parts::*;
use super::*;
use buadive_core::activity::{self, Task};
use buadive_core::kept::{self, Note};
use buadive_core::shortcuts::{self, Plan, Shortcut, EVERY_DAY, WORKDAYS};
use chrono::{DateTime, Local, Utc};

/// What the pages remember while the window lives.
pub(super) struct Pages {
    pub tasks: Vec<Task>,
    pub shortcuts: Vec<Shortcut>,
    pub notes: Vec<Note>,
    pub note_find: TextEdit,
    /// The task that runs, or the one that ran last.
    pub now: Option<Task>,
    /// Home shows that task until "Done" is pressed.
    pub watching: bool,
    pub ideas: usize,
    pub find: TextEdit,
    pub task_open: Option<String>,
    pub shortcut_open: Option<String>,
    pub adding: bool,
    pub from: Option<String>,
    pub name: TextEdit,
    pub when: usize,
    pub minutes: u16,
    pub weekday: usize,
    /// "Delete" was pressed once on this.
    pub sure: Option<String>,
    pub settings_find: TextEdit,
    pub private: TextEdit,
    pub more: bool,
    /// The choices before "Use the best settings".
    pub before: Option<AppConfig>,
    /// The eyes on Home are shut for a moment.
    pub blink: bool,
    /// Search: all, only what worked, or only what stopped.
    pub show: usize,
    /// The small list that is open on Home, by the key of its button.
    pub picker: Option<&'static str>,
    pub model_find: TextEdit,
    /// With Settings on one page: only this group, because something led to it.
    pub only: Option<usize>,
    pub more_voices: bool,
    /// The newest picture of the work, only while it runs. It is never saved.
    pub picture: Option<rune::Pixels>,
    /// The steps of the task in view are hidden, and which of its parts were opened or closed by hand.
    pub folded: bool,
    pub folds: std::collections::HashMap<usize, bool>,
    /// Kept pictures of parts of the screen: how many and their size.
    pub cuttings: (usize, u64),
    pub note_new: TextEdit,
    /// The small pictures of the steps in view, and the one that is shown large.
    pub shots: std::collections::HashMap<String, rune::Pixels>,
    pub large: Option<String>,
    /// How many pictures of steps are kept, and their size.
    pub step_shots: (usize, u64),
    pub call_me: TextEdit,
}

impl Pages {
    pub fn new(tasks: Vec<Task>, shortcuts: Vec<Shortcut>) -> Self {
        Self {
            tasks, shortcuts, notes: Vec::new(), note_find: TextEdit::new(""), now: None, watching: false, ideas: 0, find: TextEdit::new(""), task_open: None, shortcut_open: None, adding: false,
            from: None, name: TextEdit::new(""), when: 0, minutes: 9 * 60, weekday: 0, sure: None, settings_find: TextEdit::new(""),
            private: TextEdit::new(""), more: false, before: None, blink: false, show: 0,
            picker: None, model_find: TextEdit::new(""), only: None, more_voices: false, picture: None, folded: false, folds: Default::default(), cuttings: (0, 0), note_new: TextEdit::new(""),
            shots: Default::default(), large: None, step_shots: (0, 0), call_me: TextEdit::new(""),
        }
    }
}

/// Everything here opens what every Windows computer has, so it works for everyone and looks the same every time.
pub(super) const IDEAS: [(&str, [(&str, &str, Scene); 4]); 3] = [
    ("Everyday", [
        ("Turn on dark mode", "Turn on dark mode in Windows", Scene::Options),
        ("Look through downloads", "Open my Downloads folder and tell me what is in it", Scene::Files),
        ("Find the best price", "Find the best price for wireless headphones and compare three shops", Scene::Shop),
        ("Play some music", "Open YouTube and play calm music", Scene::Music),
    ]),
    ("Work", [
        ("Write a to-do list", "Open Notepad and write a to-do list with five things for a working day", Scene::Notes),
        ("Fix my text", "Make the text on my screen clear and correct", Scene::Doc),
        ("Read a page for me", "Tell me what the page on my screen says, in three short lines", Scene::Web),
        ("Plan my week", "Help me plan my week with time for work and rest", Scene::Plan),
    ]),
    ("Study", [
        ("Explain my screen", "Explain what is on my screen in simple words", Scene::Chat),
        ("Draw a picture", "Open Paint and draw a house with a red roof and a sun", Scene::Paint),
        ("Work out a percentage", "Open Calculator and work out 15 percent of 240", Scene::Calc),
        ("Make a revision plan", "Make me a revision plan for the next 7 days", Scene::Plan),
    ]),
];

/// Lessons in programs that are part of Windows: name, program, what is asked, picture.
const LESSONS: [(&str, &str, &str, Scene); 6] = [
    ("Change the colours", "Settings", "Teach me how to change the colours of Windows in Settings", Scene::Options),
    ("Make a new folder", "File Explorer", "Teach me how to make a new folder in File Explorer", Scene::Files),
    ("Draw and colour a shape", "Paint", "Teach me how to draw a shape in Paint and fill it with a colour", Scene::Paint),
    ("Work out a percentage", "Calculator", "Teach me how to work out a percentage in Calculator", Scene::Calc),
    ("Make the letters bigger", "Notepad", "Teach me how to make the letters bigger in Notepad", Scene::Notes),
    ("Save a page for later", "Edge", "Teach me how to save a page as a favourite in Microsoft Edge", Scene::Web),
];
const FIRST_TASK: &str = "Open Calculator and work out 57 times 8";
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

pub(super) fn took(ms: u64) -> String {
    match ms {
        0..=999 => "under 1 s".into(),
        1000..=59_999 => format!("{} s", ms / 1000),
        _ => format!("{} min {} s", ms / 60_000, ms / 1000 % 60),
    }
}

pub(super) fn day(at: DateTime<Utc>) -> String {
    let (at, today) = (at.with_timezone(&Local).date_naive(), Local::now().date_naive());
    match (today - at).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => at.format("%A").to_string(),
        _ => at.format("%-d %B").to_string(),
    }
}
pub(super) fn clock(at: DateTime<Utc>) -> String { at.with_timezone(&Local).format("%H:%M").to_string() }

fn plan_words(plan: Option<Plan>) -> Option<String> {
    let plan = plan?;
    let days = match plan.days {
        EVERY_DAY => "every day".to_owned(),
        WORKDAYS => "on workdays".to_owned(),
        days => (0..7).filter(|d| days & (1 << d) != 0).map(|d| format!("{}s", DAYS[d as usize])).collect::<Vec<_>>().join(", "),
    };
    Some(format!("{days} at {:02}:{:02}", plan.hour, plan.minute))
}

impl CompanionState {
    /// Does this now, as if the user had typed it.
    pub(super) fn send(&mut self, words: &str) {
        self.text_steerer.reset();
        self.goal_edit = TextEdit::new(words);
        self.submit_goal();
    }

    /// The task of the newest run, and the lists once it has ended.
    pub(super) fn refresh_pages(&mut self) {
        let running = self.live_status.running;
        let now = self.runs.last().and_then(|r| activity::tasks_of(r).pop());
        // "Open YouTube" is over before anyone sees it run, so a new task is shown too.
        let new = now.as_ref().is_some_and(|t| self.p.now.as_ref().is_none_or(|old| old.id != t.id) && Utc::now() - t.at < chrono::Duration::minutes(1));
        if running { self.p.picker = None; }
        // The steps of an old task that is being read stay open.
        if new { self.p.picture = None; if self.tab == ActiveTab::Home { self.p.folded = false; self.p.folds.clear(); } }
        self.p.now = now;
        self.p.watching |= running || new;
        if self.tab == ActiveTab::Home { self.load_shots(None); }
        // Previews and tests have no profile to keep anything in.
        if !running && self.deps.is_some() {
            for run in &self.runs { activity::keep(run); }
            self.p.tasks = activity::list();
            self.p.shortcuts = shortcuts::list();
        }
    }

    fn task(&self, id: &str) -> Option<&Task> {
        self.p.tasks.iter().chain(&self.p.now).find(|t| t.id == id)
    }

    pub(super) fn begin_shortcut(&mut self, from: Option<String>) {
        self.tab = ActiveTab::Shortcuts;
        let goal = from.as_deref().and_then(|id| self.task(id)).map(|t| t.goal.trim_end_matches(['.', '!', '?']).to_owned()).unwrap_or_default();
        self.p.name = TextEdit::new(if goal.split_whitespace().count() <= 6 { &goal } else { "" });
        (self.p.adding, self.p.from, self.p.when, self.p.minutes) = (true, from, 0, 9 * 60);
    }

    fn save_shortcut(&mut self) {
        let name = self.p.name.text.trim().to_owned();
        if let Some(problem) = shortcuts::name_problem(&name) {
            self.toast = Some(problem.into());
            return;
        }
        let Some(task) = self.p.from.as_deref().and_then(|id| self.task(id)).cloned() else { return };
        let plan = (self.p.when > 0).then(|| Plan {
            hour: (self.p.minutes / 60) as u8,
            minute: (self.p.minutes % 60) as u8,
            days: match self.p.when { 1 => EVERY_DAY, 2 => WORKDAYS, _ => 1 << self.p.weekday },
        });
        let new = Shortcut { name: name.clone(), also: Vec::new(), goal: task.goal, steps: task.steps, plan, last_day: String::new(), took_ms: task.ms };
        match shortcuts::add(new) {
            Ok(()) => {
                self.p.adding = false;
                self.p.shortcut_open = Some(name.clone());
                self.toast = Some(format!("Saved. Say “{name}” any time."));
            }
            Err(e) => self.toast = Some(format!("It was not saved: {e}")),
        }
        self.p.shortcuts = shortcuts::list();
    }

    /// The AI that is chosen can be used.
    pub(super) fn ai_ready(&self) -> bool {
        let kind = &self.cfg_snapshot.provider;
        match kind {
            ProviderKind::OpenAiByok => !self.openai_key_edit.text.trim().is_empty() || !self.openai_url_edit.text.trim().is_empty(),
            ProviderKind::AnthropicByok => !self.anthropic_key_edit.text.trim().is_empty(),
            ProviderKind::GeminiByok => !self.gemini_key_edit.text.trim().is_empty(),
            ProviderKind::FreebuffByok => !self.freebuff_key_edit.text.trim().is_empty(),
            _ => self.providers.is_empty() || self.providers.iter().any(|p| &p.kind == kind && p.installed && p.signed_in != Some(false)),
        }
    }
}

/// A page that scrolls, with its text in the middle and never too wide.
pub(super) fn sheet(key: &'static str, wide: f32, inside: El) -> El {
    col().key(key).w_full().grow(1.).shrink().min_h(0.).items_center().scroll(ScrollSpec::default())
        .child(inside.w_full().max_w(wide).px(34.).pt(30.).pb(44.))
}

pub(super) fn title(words: &str, note: &str, right: El) -> El {
    row().w_full().gap(16.).items_center().pb(22.)
        .child(col().grow(1.).shrink().min_w(0.).gap(3.).child(h1(words)).children((!note.is_empty()).then(|| quiet(i18n::say(note)).wrap())))
        .child(right)
}

pub(super) fn mood(s: &CompanionState) -> Mood {
    if s.voice_ui.listening { Mood::Listening } else if s.p.watching && !s.live_status.running && s.p.now.as_ref().is_some_and(|t| t.ok == Some(true)) { Mood::Happy } else { Mood::Calm }
}

/// Things the user has to know now, and nothing else.
pub(super) fn notices(s: &CompanionState) -> Vec<El> {
    let line = |words: String| row().w_full().px(15.).py(11.).gap(12.).items_center().radius(12.).fill(accent().alpha(0.12)).border(1., accent().alpha(0.35))
        .child(say(words, 13.5, 500., text_primary()).grow(1.).shrink().min_w(0.).wrap());
    let mut all = Vec::new();
    if let Some(text) = &s.live_status.network_prompt { all.push(line(text.clone())); }
    if s.cli_starting() { all.push(line(format!("{}. The first start takes a few seconds.", i18n::starting_provider_cli(s.lang(), s.cfg_snapshot.provider.short_name())))); }
    for task in &s.live_status.paused_tasks {
        let id = task.id;
        all.push(line(format!("Waiting: {}", task.goal)).child(button(Kind::Plain, None, "Drop it", format!("drop-{id}"), move |s| if let Some(deps) = &s.deps {
            deps.harness.cancel_paused_task(id);
            s.live_status = deps.harness.status();
        })));
    }
    let better = if s.deps.is_some() { buadive_providers::discover_dive_vision().needs_update } else { s.preview_vision_update };
    if better && !s.vision_update_dismissed && s.ultra_fast_installing.is_none() {
        all.push(line("A better Dive-Vision is here. It finds buttons on your screen.".into()).key("vision-update")
            .child(button(Kind::Plain, None, "Update", "vision-install", |s| s.install_ultra_fast_packs(false)))
            .child(button(Kind::Bare, None, "Later", "vision-later", |s| s.vision_update_dismissed = true)));
    }
    if let Some(spot) = &s.active_lens_label {
        all.push(line(spot.clone()).child(button(Kind::Plain, None, "Clear", "clear-spot", |s| s.clear_lens())));
    }
    all
}

/// One task in a list, with its picture. Only what did not work is marked.
fn line(t: &Task, chosen: bool, with_day: bool) -> El {
    let when = if with_day { format!("{}, {}", day(t.at), clock(t.at)) } else { format!("{}, took {}", clock(t.at), took(t.ms)) };
    row().key(format!("task-{}", t.id)).w_full().px(9.).py(8.).gap(14.).items_center().radius(14.).role("button").label(t.goal.clone()).hover_group()
        .fill(if chosen { bg_elevated() } else { Color::TRANSPARENT }).hover(if chosen { bg_elevated() } else { bg_surface() })
        .child(el().radius(9.).clip_rounded(9.).child(scene(looks_like(&t.steps, &t.answer), 68., 9.).group_scale(1.07)))
        .child(col().grow(1.).shrink().min_w(0.).gap(1.).child(say(t.goal.clone(), 14., 560., text_primary()).truncate())
            .child(row().gap(7.).items_center().children((t.ok != Some(true)).then(|| say("Not finished", 13., 560., bad()))).child(quiet(when))))
}

/// What was done, as a path with one sign for each step.
fn steps(t: &Task, running: Option<&str>) -> El {
    let now = running.filter(|w| !w.trim().is_empty());
    let count = t.steps.len() + usize::from(now.is_some());
    let one = |n: usize, sign: El, words: String, color: Color, tags: Vec<&str>| {
        let path = |on: bool| el().w(2.).grow(1.).min_h(7.).fill(if on { border_strong() } else { Color::TRANSPARENT });
        arrives(row().key(format!("step-{n}")).w_full().gap(14.).items_stretch()
            .child(col().w(32.).items_center().child(path(n > 0)).child(sign).child(path(n + 1 < count)))
            .child(row().grow(1.).shrink().min_w(0.).py(13.).gap(10.).items_center().child(say(words, 14.5, 500., color).shrink().min_w(0.).wrap()).children(tags.into_iter().map(tag))), n)
    };
    let mut all = col().w_full();
    for (n, step) in t.steps.iter().enumerate() {
        let mut tags = Vec::new();
        if running.is_none() && step.ai { tags.push("New each time"); }
        else if running.is_none() && buadive_agent::replay::asks_first(step, &t.goal) { tags.push("Asks you first"); }
        all = all.child(one(n, step_badge(step, 32.), shortcuts::label(step), text_primary(), tags));
    }
    if let Some(now) = now {
        let dot = row().size(32., 32.).center().child(el().size(13., 13.).radius(6.5).fill(accent()).key("now-dot").looping(rune::LoopSpec::scale(1.1, 0., 0.7, 1.15).fps(30.)));
        all = all.child(one(t.steps.len(), dot, now.to_owned(), text_muted(), Vec::new()));
    }
    all
}

/// An answer of the AI, easy to read. Rows of a table stand under each other.
pub(super) fn answer_of(words: &str) -> El {
    let mut all = col().w_full().gap(10.);
    let (mut plain_part, mut table): (Vec<&str>, Vec<Vec<&str>>) = (Vec::new(), Vec::new());
    let flush = |all: El, part: &mut Vec<&str>, table: &mut Vec<Vec<&str>>| {
        let words = plain(&std::mem::take(part).join("\n"));
        let rows = std::mem::take(table);
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        let last = rows.len().saturating_sub(1);
        all.children((!words.trim().is_empty()).then(|| say(words, 15.5, 440., text_primary()).wrap()))
            .children((wide > 0).then(|| col().w_full().children(rows.into_iter().enumerate().map(|(n, cells)| {
                row().w_full().gap(14.).py(10.).border_sides([0., 0., if n == last { 0. } else { 1. }, 0.], border_subtle()).children((0..wide).map(|i| {
                    let cell = plain(cells.get(i).copied().unwrap_or(""));
                    el().grow(1.).flex_basis(0.).min_w(0.).child(say(cell, 14.5, if n == 0 { 560. } else { 440. }, if n == 0 { text_muted() } else { text_primary() }).wrap())
                }))
            }))))
    };
    for line in words.trim().lines() {
        let row = line.trim();
        if row.len() > 2 && row.starts_with('|') && row.ends_with('|') {
            if !plain_part.is_empty() { all = flush(all, &mut plain_part, &mut table); }
            // The line of dashes below the heads says nothing.
            if !row.chars().all(|c| "|-: ".contains(c)) { table.push(row.trim_matches('|').split('|').map(str::trim).collect()); }
        } else {
            if !table.is_empty() { all = flush(all, &mut plain_part, &mut table); }
            plain_part.push(line);
        }
    }
    flush(all, &mut plain_part, &mut table)
}

pub(super) fn shortcuts_has(s: &CompanionState, name: &str) -> bool {
    s.p.shortcuts.iter().any(|x| x.name.eq_ignore_ascii_case(name.trim_end_matches(['.', '!', '?'])))
}

/// "Delete" asks once more on the same button.
pub(super) fn delete(s: &CompanionState, id: String, act: impl Fn(&mut CompanionState, &str) + 'static) -> El {
    let sure = s.p.sure.as_deref() == Some(id.as_str());
    button(if sure { Kind::Plain } else { Kind::Bare }, None, if sure { "Yes, delete it" } else { "Delete" }, format!("delete-{id}"), move |s| {
        if s.p.sure.take().as_deref() == Some(id.as_str()) { act(s, &id) } else { s.p.sure = Some(id.clone()) }
    })
}

/// Every run with all its events, and what the AI thought.
pub(super) fn runs_page(s: &CompanionState, k: &Kit) -> El {
    let back = button(Kind::Bare, None, "Back", "runs-back", |s| { s.pending_clear_recent.clear(); s.tab = ActiveTab::Activity; });
    if s.runs.is_empty() {
        return sheet("page-runs", 800., col().child(title("Every run", "Each task with all it saw and did.", back)).child(quiet("Nothing yet. Your tasks will be here.")));
    }
    let chosen = s.selected_run_id.as_ref().filter(|id| s.runs.iter().any(|r| r.run_id == **id)).or(s.runs.last().map(|r| &r.run_id));
    let clear = if s.pending_clear_recent.is_empty() {
        row().children(s.runs.iter().any(|r| r.success.is_some()).then(|| button(Kind::Bare, None, "Clear the list", "clear-recent", |s| {
            s.pending_clear_recent = s.runs.iter().filter_map(RunTrace::completion).collect();
        })))
    } else {
        row().gap(8.).child(button(Kind::Bare, None, "Keep", "cancel-clear-recent", |s| s.pending_clear_recent.clear()))
            .child(button(Kind::Plain, None, "Yes, clear it", "confirm-clear-recent", |s| {
                let entries = std::mem::take(&mut s.pending_clear_recent);
                s.remove_recent(&entries);
            }))
    };
    let live = s.live_status.last_run_id.clone().filter(|id| s.live_status.running && chosen != Some(id) && s.runs.iter().any(|r| r.run_id == *id))
        .map(|id| button(Kind::Plain, None, "Back to running task", "runs-live", move |s| s.selected_run_id = Some(id.clone())));
    let list = s.runs.iter().rev().map(|run| {
        let (id, on) = (run.run_id.clone(), chosen == Some(&run.run_id));
        let note = run.total_ms.map_or_else(|| i18n::run_status(s.lang(), run.success).to_owned(), took);
        let gone = run.completion().map(|entry| IconButton::new(&ICON_WIN_CLOSE).control_size(ControlSize::Small).side(26.)
            .skin(ButtonSkin::for_variant(k, ButtonVariant::GhostMuted)).label(format!("Remove from the list: {}", run.goal)).help("Remove from the list")
            .on_press(move |s: &mut CompanionState| s.remove_recent(std::slice::from_ref(&entry))).build(k).key(format!("remove-run-{}", run.run_id)));
        row().w_full().gap(4.).items_center().child(row().key(format!("run-{}", run.run_id)).grow(1.).shrink().min_w(0.).px(12.).py(9.).gap(10.).items_center().radius(12.)
            .role("button").label(run.goal.clone()).fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() })
            .on_press(move |s: &mut CompanionState| s.selected_run_id = Some(id.clone()))
            .child(el().size(8., 8.).radius(4.).fill(run_color(run.success)))
            .child(col().grow(1.).shrink().min_w(0.).child(say(run.goal.clone(), 13.5, 540., text_primary()).truncate()).child(quiet(note))))
            .children(gone)
    });
    col().w_full().grow(1.).shrink().min_h(0.).px(34.).pt(30.)
        .child(title("Every run", "Each task with all it saw and did.", row().gap(4.).items_center().children(live).child(clear).child(back)))
        .child(row().w_full().grow(1.).shrink().min_h(0.).gap(16.).items_stretch()
            .child(col().key("runs-list").w(290.).h_full().gap(3.).pb(24.).scroll(ScrollSpec::default()).children(list))
            .child(timeline::build_timeline_pane(s, k, false)))
}

/// Notes, shortcuts and lessons are one place with three tabs.
pub(super) fn saved(s: &CompanionState, page: El) -> El {
    const TABS: [(&str, ActiveTab); 4] = [("Notes", ActiveTab::Notes), ("Shortcuts", ActiveTab::Shortcuts), ("Lessons", ActiveTab::Learn), ("Memory", ActiveTab::Memory)];
    col().w_full().grow(1.).shrink().min_h(0.)
        .child(row().w_full().px(22.).pb(4.).gap(4.).children(TABS.into_iter().enumerate().map(|(i, (name, tab))| {
            let on = s.tab == tab;
            row().key(format!("saved-{i}")).h(36.).px(15.).center().radius(18.).role("button").label(i18n::say(name)).fill(if on { bg_elevated() } else { Color::TRANSPARENT }).hover(if on { bg_elevated() } else { bg_surface() })
                .on_press(move |s: &mut CompanionState| { s.tab = tab; s.p.sure = None; })
                .child(say(i18n::say(name), 14., if on { 600. } else { 480. }, if on { text_primary() } else { text_muted() }))
        })))
        .child(page)
}

/// One note on its paper, with what can be done with it below.
fn note_card(s: &CompanionState, n: &Note) -> El {
    let rgb = |(r, g, b): (u8, u8, u8)| Color::srgb_u8(r, g, b);
    let ink = rgb(buadive_cursor::slips::PAPER_INK);
    let when = kept::day_and_time(n.at.with_timezone(&Local), Local::now());
    let foot = match n.remind {
        Some(at) => format!("Reminds you: {}", kept::day_and_time(at.with_timezone(&Local), Local::now())),
        None if n.over => format!("Reminder done. {when}"),
        None if n.from.is_empty() => when,
        None => format!("{}. {when}", n.from),
    };
    let (show, copy) = (n.id.clone(), n.text.clone());
    col().key(format!("kept-{}", n.id)).w_full().radius(17.).fill(bg_surface()).border(1., border_subtle())
        .child(col().w_full().px(18.).pt(15.).pb(13.).gap(8.).radius(17.).fill(rgb(buadive_cursor::slips::paper_color(n.color)))
            .child(say(plain(&n.text), 15., 520., ink).wrap())
            .child(say(foot, 13., 450., ink.alpha(0.74)).wrap()))
        .child(row().flex_wrap().px(8.).py(7.).gap(4.)
            .child(button(Kind::Bare, None, "Put on screen", format!("pin-{}", n.id), move |_| buadive_cursor::slips::put_in_view(&show)))
            .child(button(Kind::Bare, None, "Copy", format!("copy-{}", n.id), move |s| s.copy_text(&copy, "the note")))
            .child(delete(s, n.id.clone(), |s, id| {
                if let Err(e) = kept::remove(id) { tracing::warn!("A note could not be deleted: {e}"); }
                s.p.notes = kept::list();
                buadive_cursor::slips::refresh();
            })))
}

pub(super) fn notes_page(s: &CompanionState, k: &Kit) -> El {
    const ABOUT: &str = "Everything you kept. It stays on this computer.";
    let keep = |s: &mut CompanionState| {
        let words = s.p.note_new.text.trim().to_owned();
        if words.is_empty() { return; }
        match kept::add(&words, "", None) {
            Ok(_) => s.p.note_new = TextEdit::new(""),
            Err(e) => s.toast = Some(format!("It was not kept: {e}")),
        }
        s.p.notes = kept::list();
    };
    let new = row().w_full().gap(9.).items_center().child(el().grow(1.).shrink().min_w(0.).child(TextInput::new(&s.p.note_new).width(None).height(42.).placeholder("Write a note")
        .on_edit(|s: &mut CompanionState| &mut s.p.note_new).on_submit(move |s: &mut CompanionState, _| keep(s)).label("Write a note").build(k))).child(button(Kind::Main, None, "Keep", "note-keep", keep));
    if s.p.notes.is_empty() {
        return sheet("page-notes", 800., col().child(title("Notes", ABOUT, el())).child(new)
            .child(col().w_full().py(60.).items_center().gap(14.).child(scene(Scene::Notes, 250., 20.))
                .child(quiet("Say \u{201c}Note: call Sam\u{201d}, or press Keep on an answer."))
                .child(quiet("To be reminded, say \u{201c}Remind me Friday at 9 to call Sam\u{201d}."))));
    }
    let wanted = s.p.note_find.text.trim().to_lowercase();
    let close = if wanted.is_empty() { Vec::new() } else { kept::find(&wanted) };
    let found: Vec<&Note> = s.p.notes.iter().filter(|n| wanted.is_empty() || n.text.to_lowercase().contains(&wanted) || n.from.to_lowercase().contains(&wanted) || close.iter().any(|c| c.id == n.id)).collect();
    // Each note goes to the column that is shorter.
    let mut sides = [(0, Vec::new()), (0, Vec::new())];
    for n in &found {
        let side = usize::from(sides[1].0 < sides[0].0);
        sides[side].0 += 4 + n.text.lines().map(|l| 1 + l.chars().count() / 38).sum::<usize>();
        sides[side].1.push(note_card(s, n));
    }
    let find = TextInput::new(&s.p.note_find).width(None).height(40.).placeholder("Search").on_edit(|s: &mut CompanionState| &mut s.p.note_find).label("Search notes").build(k);
    let mut page = col().w_full().gap(16.).child(title("Notes", ABOUT, el())).child(new).children((s.p.notes.len() > 4).then_some(find));
    if found.is_empty() { page = page.child(quiet("Nothing found. Try another word.")); }
    sheet("page-notes", 900., page.child(row().w_full().gap(14.).items_start()
        .children(sides.into_iter().map(|(_, cards)| col().grow(1.).flex_basis(0.).min_w(0.).gap(14.).children(cards)))))
}

/// Every event of a run, for people who want to look inside.
pub(super) fn details(s: &CompanionState, k: &Kit, run: &RunTrace) -> El {
    let (md, json) = (run.run_id.clone(), run.run_id.clone());
    let mut all = col().w_full().gap(10.).child(row().gap(6.).items_center()
        .child(button(Kind::Bare, Some(if s.details { &I_DOWN } else { &I_GO }), "Details", "details", |s| s.details = !s.details))
        .children(s.details.then(|| button(Kind::Bare, None, "Copy", "copy-md", move |s| {
            if let Some(text) = s.runs.iter().find(|r| r.run_id == md).map(RunTrace::to_markdown) { s.copy_text(&text, "the details"); }
        })))
        .children(s.details.then(|| button(Kind::Bare, None, "Copy as JSON", "copy-json", move |s| {
            if let Some(text) = s.runs.iter().find(|r| r.run_id == json).map(RunTrace::to_json_pretty) { s.copy_text(&text, "the details"); }
        }))));
    if !s.details { return all; }
    for (n, ev) in run.events.iter().enumerate().rev().take(120) {
        let id = ev.id.clone();
        let time = ev.timestamp.with_timezone(&Local).format("%H:%M:%S").to_string();
        let mut card = col().key(format!("event-{n}")).w_full().px(14.).py(11.).gap(6.).radius(11.).fill(bg_surface()).border(1., border_subtle())
            .child(row().w_full().gap(8.).items_center()
                .child(say(ev.title.clone(), 13., 600., text_primary()).truncate().grow(1.).shrink().min_w(0.))
                .child(say(ev.duration_ms.map_or(time.clone(), |ms| format!("{ms} ms, {time}")), 11.5, 430., text_dim()))
                .child(Button::new("Copy").variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small)
                    .on_press(move |s: &mut CompanionState| {
                        if let Some(text) = s.runs.iter().flat_map(|r| &r.events).find(|e| e.id == id).map(|e| e.to_markdown()) { s.copy_text(&text, "this part"); }
                    }).build(k).key(format!("copy-event-{n}"))));
        if let Some(args) = &ev.tool_args { card = card.child(code_block(&serde_json::to_string_pretty(args).unwrap_or_default(), text_primary())); }
        let words: String = ev.content.trim().chars().take(4000).collect();
        if !words.is_empty() { card = card.child(code_block(&words, text_muted())); }
        all = all.child(card);
    }
    all
}

pub(super) fn shortcuts_page(s: &CompanionState, k: &Kit) -> El {
    let new = if s.p.adding { el() } else { button(Kind::Main, Some(&I_PLUS), "New shortcut", "shortcut-new", |s| s.begin_shortcut(None)) };
    let mut inside = col().child(title("Shortcuts", "Say a few words and it does the whole job again, fast.", new));
    if s.p.adding { inside = inside.child(new_shortcut(s, k)).child(el().h(20.)); }
    if s.p.shortcuts.is_empty() && !s.p.adding {
        inside = inside.child(col().w_full().py(26.).gap(15.).items_center().child(scene(Scene::App, 250., 20.)).child(quiet("Nothing saved yet. Do a task, then save it here.")));
    }
    for (n, x) in s.p.shortcuts.iter().enumerate() {
        inside = inside.children((n > 0).then(|| el().w_full().h(1.).fill(border_subtle()))).child(shortcut_line(s, x))
            .children((s.p.shortcut_open.as_deref() == Some(x.name.as_str())).then(|| shortcut_steps(s, x)));
    }
    sheet("page-shortcuts", 860., inside)
}

fn shortcut_line(s: &CompanionState, x: &Shortcut) -> El {
    let open = s.p.shortcut_open.as_deref() == Some(x.name.as_str());
    let (toggle, run) = (x.name.clone(), x.name.clone());
    let when = plan_words(x.plan).map_or_else(|| "When you say it".to_owned(), |plan| { let mut all = plan.chars(); all.next().map(|c| c.to_uppercase().chain(all).collect()).unwrap_or_default() });
    row().w_full().py(6.).gap(10.).items_center()
        .child(row().key(format!("shortcut-{}", x.name)).grow(1.).shrink().min_w(0.).px(12.).py(9.).gap(14.).items_center().radius(14.).hover(bg_surface()).role("button").label(x.name.clone())
            .on_press(move |s: &mut CompanionState| { s.p.shortcut_open = (s.p.shortcut_open.as_ref() != Some(&toggle)).then(|| toggle.clone()); s.p.sure = None; })
            .child(col().grow(1.).shrink().min_w(0.).child(say(x.name.clone(), 15., 580., text_primary()).truncate()).child(quiet(format!("Say {}", x.names().map(|n| format!("“{n}”")).collect::<Vec<_>>().join(" or "))).truncate()))
            .child(quiet(when)).child(icon(if open { &I_UP_SMALL } else { &I_DOWN }, 14.).color(text_dim())))
        .child(button(Kind::Plain, Some(&I_PLAY), "Run", format!("run-{}", x.name), move |s| { s.tab = ActiveTab::Home; s.send(&run); }))
}

fn shortcut_steps(s: &CompanionState, x: &Shortcut) -> El {
    let about = if x.steps.is_empty() { "The AI does this one from start to end." }
        else if x.needs_ai() { "The AI does the marked part. The rest repeats by itself." }
        else { "No AI needed, so it is fast and uses none of your plan. If something on the screen has changed, the AI finds the new way and it is saved here." };
    let shown = Task { id: String::new(), at: Utc::now(), goal: x.goal.clone(), ok: Some(true), ms: 0, answer: String::new(), steps: x.steps.clone(), rules: Vec::new(), how: Vec::new(), done: Vec::new() };
    col().key(format!("steps-{}", x.name)).w_full().px(22.).py(18.).gap(10.).mb(22.).radius(20.).fill(bg_surface()).border(1., border_subtle())
        .child(row().w_full().items_center().child(quiet(if x.took_ms > 0 { format!("Took {} the last time", took(x.took_ms)) } else { "Its steps".to_owned() }).grow(1.))
            .child(delete(s, x.name.clone(), |s, name| {
                if let Err(e) = shortcuts::remove(name) { s.toast = Some(format!("It was not deleted: {e}")); }
                s.p.shortcuts = shortcuts::list();
            })))
        .child(steps(&shown, None)).child(quiet(about).wrap())
}

fn new_shortcut(s: &CompanionState, k: &Kit) -> El {
    let good: Vec<&Task> = s.p.now.iter().filter(|t| !s.p.tasks.iter().any(|o| o.id == t.id)).chain(&s.p.tasks).filter(|t| t.ok == Some(true)).collect();
    let mut card = col().w_full().px(20.).py(18.).gap(16.).radius(15.).fill(bg_surface()).border(1.5, accent())
        .child(row().w_full().items_center().child(h2("New shortcut").grow(1.))
            .child(button(Kind::Bare, Some(&I_CROSS), "Close", "new-close", |s| s.p.adding = false)));
    if good.is_empty() {
        return card.child(quiet("First do a task that works. Then you can save it here."))
            .child(row().child(button(Kind::Main, None, "Do a task", "new-first", |s| { s.p.adding = false; s.tab = ActiveTab::Home; })));
    }
    let chosen = s.p.from.as_deref().and_then(|id| s.task(id));
    let shown: Vec<&Task> = match chosen { Some(t) => vec![t], None => good.into_iter().take(5).collect() };
    card = card.child(col().w_full().gap(4.).child(say(if chosen.is_some() { "The task" } else { "Which task should it repeat?" }, 13.5, 580., text_primary()))
        .children(shown.into_iter().map(|t| {
            let (id, on) = (t.id.clone(), chosen.is_some());
            line(t, on, true).on_press(move |s: &mut CompanionState| s.begin_shortcut((!on).then(|| id.clone())))
        })));
    if chosen.is_none() { return card; }
    let name = TextInput::new(&s.p.name).width(None).height(42.).placeholder("A short name, like “morning pages”")
        .on_edit(|s: &mut CompanionState| &mut s.p.name).on_submit(|s: &mut CompanionState, _| s.save_shortcut()).label("Name").build(k);
    card = card.child(col().w_full().gap(7.).child(say("What will you say?", 13.5, 580., text_primary())).child(name));
    let mut when = col().w_full().gap(9.).child(say("When should it start?", 13.5, 580., text_primary()))
        .child(chips(["When I say it", "Every day", "Workdays", "One day a week"], Some(s.p.when), "when", |s, i| s.p.when = i));
    if s.p.when == 3 { when = when.child(chips(DAYS, Some(s.p.weekday), "weekday", |s, i| s.p.weekday = i)); }
    if s.p.when > 0 {
        let step = |by: i32| move |s: &mut CompanionState| s.p.minutes = (i32::from(s.p.minutes) + by).rem_euclid(24 * 60) as u16;
        when = when.child(row().gap(8.).items_center().child(quiet("At"))
            .child(button(Kind::Plain, None, "− 1 h", "time-h-less", step(-60))).child(button(Kind::Plain, None, "− 5 min", "time-m-less", step(-5)))
            .child(say(format!("{:02}:{:02}", s.p.minutes / 60, s.p.minutes % 60), 20., 620., text_primary()))
            .child(button(Kind::Plain, None, "+ 5 min", "time-m-more", step(5))).child(button(Kind::Plain, None, "+ 1 h", "time-h-more", step(60))))
            .child(quiet("Your computer must be on, and you can stop it with Esc."));
    }
    card.child(when).child(row().child(button(Kind::Main, None, "Save shortcut", "new-save", |s| s.save_shortcut())))
}

pub(super) fn learn(s: &CompanionState) -> El {
    let first = row().w_full().gap(26.).px(26.).py(26.).items_center().radius(24.).fill(bg_surface()).border(1., border_subtle())
        .child(col().grow(1.).shrink().min_w(0.).gap(8.).items_start()
            .child(tag("Start here, 1 minute")).child(say("Your first task", 25., 640., text_primary()))
            .child(quiet("It opens the calculator and works out 57 times 8, while you watch.").wrap()).child(el().h(5.))
            .child(button(Kind::Main, Some(&I_PLAY), "Start", "learn-first", |s| { s.tab = ActiveTab::Home; s.send(FIRST_TASK); })))
        .child(scene(Scene::Calc, 320., 18.));
    let know = |ic: &'static Icon, tone: Tone, what: &str, note: &str| row().w_full().py(14.).gap(15.).items_center()
        .child(badge(ic, tone, 38.))
        .child(col().grow(1.).shrink().min_w(0.).gap(1.).child(say(what, 14.5, 580., text_primary())).child(quiet(note).wrap()));
    let lessons = LESSONS.into_iter().enumerate().map(|(i, (name, program, words, what))| arrives(
        col().key(format!("lesson-{i}")).w(254.).gap(11.).pb(8.).hover_group().press_scale(0.97).role("button").label(name)
            .on_press(move |s: &mut CompanionState| { s.tab = ActiveTab::Home; s.send(words); })
            .child(el().size(254., 158.75).radius(20.).clip_rounded(20.).child(scene(what, 254., 20.).group_scale(1.05)).child(play(38.).absolute(204., 109.)))
            .child(col().px(3.).child(say(name, 14.5, 590., text_primary()).truncate()).child(quiet(program))), i));
    let careful = if s.cfg_snapshot.confirm_dialog_enabled { "You say yes before it sends, pays or deletes." } else { "Full control is on, so it asks only before paying or deleting for good." };
    sheet("page-learn", 860., col().child(title("Lessons", "It shows you on your own screen, one small step at a time.", el())).child(first)
        .child(col().pt(32.).pb(15.).gap(2.).child(h2("Let it teach you")).child(quiet("It marks the place, and you do the clicking. These programs are on every Windows computer.")))
        .child(row().w_full().flex_wrap().gap(15.).children(lessons))
        .child(el().pt(4.).child(quiet("For anything else, say “teach me” and what you want, like a chart in Excel.")))
        .child(el().pt(30.).pb(12.).child(h2("Three things to know")))
        .child(group([
            know(&I_MIC, Tone::Pink, "Talk to it", &format!("Press {} in any app and say what you want.", s.cfg_snapshot.hotkeys.toggle_notch)),
            know(&I_STOP, Tone::Orange, "Stop it", if s.cfg_snapshot.wait_for_my_hands { "Press Esc, or say “stop”. When you use the mouse, it waits for you." } else { "Press Esc, or say “stop”." }),
            know(&I_SAFE, Tone::Green, "It asks first", careful),
        ]))
    )
}

/// Seven bars that move with the voice.
pub(super) fn level(s: &CompanionState, high: f32) -> El {
    let loud = if s.voice_ui.listening { (s.voice_ui.rms_level * 14.).clamp(0.06, 1.) } else { 0.06 };
    row().h(high).gap(high * 0.1).items_center().children([0.45, 0.7, 0.9, 1., 0.85, 0.65, 0.4].map(|part: f32| {
        el().size(high * 0.13, (high * part * loud).max(high * 0.13)).radius(high * 0.065).fill(if s.voice_ui.listening { accent() } else { text_dim() })
    }))
}

/// The language of the app, at the start, for people who do not read English.
fn speaks(s: &CompanionState) -> El {
    chips(UiLanguage::ALL.map(|l| l.native_name()), UiLanguage::ALL.iter().position(|l| *l == s.lang()), "setup-language", |s, i| s.set_ui_language(UiLanguage::ALL[i]))
}

/// Two ways to be careful, as large choices.
pub(super) fn careful(s: &CompanionState) -> El {
    let asks = s.cfg_snapshot.confirm_dialog_enabled;
    row().w_full().gap(10.).children([(true, "Ask me first", "Asks before it sends, posts, deletes or installs."), (false, "Full control", "Asks only before paying or deleting for good.")]
        .map(|(value, name, note)| wide(format!("careful-{value}"), name, note, asks == value, move |s: &mut CompanionState| {
            s.cfg_snapshot.confirm_dialog_enabled = value;
            s.commit_config(true);
        })))
}

/// A choice with a line about it.
pub(super) fn wide(key: String, name: &str, note: &str, on: bool, act: impl Fn(&mut CompanionState) + 'static) -> El {
    col().key(key).grow(1.).flex_basis(0.).min_w(0.).px(15.).py(13.).gap(2.).radius(13.).role("button").label(name.to_owned())
        .fill(if on { accent().alpha(0.13) } else { bg_elevated().alpha(0.6) }).border(if on { 2. } else { 1. }, if on { accent() } else { border_subtle() })
        .hover(if on { accent().alpha(0.17) } else { bg_hover() }).on_press(act)
        .child(say(name, 14., 600., text_primary()).truncate()).child(quiet(note).wrap())
}

pub(super) fn setup(s: &CompanionState, page: usize, k: &Kit) -> El {
    let next = move |words: &'static str| button(Kind::Main, None, words, "setup-next", move |s: &mut CompanionState| s.setup_page = Some(page + 1)).h(46.);
    let head = |big: &str, small: &str| col().gap(8.).child(say(big, 32., 640., text_primary()).wrap()).child(say(small, 15.5, 430., text_muted()).wrap());
    let (body, go, picture) = match page {
        0 => (col().gap(26.).child(face(88., Mood::Happy)).child(head(&format!("Welcome to {NAME}"), "It uses your computer for you. You say it, it does it, and you can watch every step.")),
            next("Get started"), Scene::App),
        1 => (col().gap(20.).child(speaks(s)).child(head("Which AI do you have?", "It thinks with that one. You sign in on its own page, and your password is never seen here.")).child(super::settings::which_ai(s, k)),
            next(if s.ai_ready() { "Continue" } else { "Do this later" }), Scene::Chat),
        2 => {
            let ready = s.voice_ui.ready && s.speech_installed;
            let try_it = if ready {
                col().gap(16.).items_start()
                    .child(row().w_full().px(18.).py(16.).gap(16.).items_center().radius(14.).fill(bg_surface()).child(level(s, 38.))
                        .child(say(if !s.voice_ui.partial_transcript.is_empty() { s.voice_ui.partial_transcript.clone() } else if s.voice_ui.listening { "Say hello".into() } else { "The microphone is off".into() }, 15., 480., text_primary()).shrink().min_w(0.).wrap()))
                    .child(button(Kind::Plain, Some(&I_MIC), if s.voice_ui.listening { "Turn it off" } else { "Turn on the microphone" }, "setup-mic", |s| s.toggle_voice()))
                    .children((s.input_devices.len() > 1).then(|| super::settings::microphones(s)))
            } else {
                col().w_full().gap(14.).items_start().child(super::settings::languages(s)).child(voice_setup(s))
            };
            (col().gap(20.).child(head("Say something", if ready { "When the bars move, it can hear you." } else { "Your voice is understood on this computer. It needs one download." })).child(try_it),
                next(if ready { "I see them move" } else { "Continue" }), Scene::Plan)
        }
        3 => (col().gap(20.).child(head("How careful should it be?", "You can change this any time in Settings.")).child(careful(s)), next("Continue"), Scene::Mail),
        _ => (col().gap(20.).child(head("You’re ready", "In any app, press these keys and say what you want.")).child(row().child(keys(&s.cfg_snapshot.hotkeys.toggle_notch))),
            button(Kind::Main, None, "Try my first task", "setup-done", |s| { s.finish_setup(); if s.ai_ready() { s.tab = ActiveTab::Learn; } }).h(46.), Scene::Files),
    };
    let bar = row().gap(6.).children((0..5).map(|i| el().size(44., 5.).radius(2.5).fill(if i <= page { accent() } else { bg_elevated() })));
    let seen = if page == 0 { (s.intro_seconds / 0.7).clamp(0., 1.) } else { 1. };
    row().w_full().h_full().items_stretch()
        .child(col().key(format!("setup-{page}")).grow(1.).flex_basis(0.).min_w(0.).px(56.).py(40.).gap(24.).child(bar)
            .child(col().w_full().grow(1.).shrink().min_h(0.).pt(20.).scroll(ScrollSpec::default()).child(body).opacity(seen))
            .child(row().gap(9.).items_center().child(go)
                .children((page > 0).then(|| button(Kind::Plain, None, "Back", "setup-back", move |s| s.setup_page = Some(page - 1)).h(46.)))
                .child(el().grow(1.)).child(button(Kind::Bare, None, "Skip", "setup-skip", |s| s.finish_setup()).h(46.))))
        .child(col().grow(1.).flex_basis(0.).min_w(0.).center().fill(bg_sidebar()).child(glow(560., 260.).absolute(0., 0.))
            .child(scene(picture, 460., 24.)))
}
