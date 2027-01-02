//! How an answer looks in the chat: the result first, then words, tables, graphs, and cards with pictures for
//! what was found on the web. Nothing is asked of the AI for it but a few plain lines.
use super::parts::*;
use super::chat::spinner;
use super::*;
use buadive_core::answer::{self, in_words, site, Card, Part};
use buadive_core::activity::Task;
use std::collections::HashMap;

/// A picture for a card, and the site it is from. `None` when none was found.
pub(super) type CardPicture = Option<(rune::Pixels, String)>;

fn open_page(url: &str) {
    let url = url.to_owned();
    std::thread::spawn(move || if let Err(e) = buadive_cursor::AppCatalog::open_url(&url) { tracing::warn!("The page did not open: {e}"); });
}

fn lines_of(words: &str, lead: bool) -> El {
    let line = |text: String| col().w_full().min_w(0.).child(say(text, 15.5, 440., text_primary()).wrap());
    let mut all = col().w_full().gap(6.);
    let mut whole: Vec<String> = Vec::new();
    let mut begins = true;
    for raw in words.lines() {
        let text = raw.trim();
        if let Some(item) = ["- ", "* ", "• "].iter().find_map(|sign| text.strip_prefix(sign)) {
            if !whole.is_empty() { all = all.child(line(std::mem::take(&mut whole).join("\n"))); }
            all = all.child(row().w_full().gap(11.).items_start().child(el().w(5.).pt(9.).child(el().size(5., 5.).radius(2.5).fill(text_muted())))
                .child(col().grow(1.).shrink().min_w(0.).child(say(plain(&answer::without_addresses(item)), 15.5, 440., text_primary()).wrap())));
        } else {
            let parts = answer::split_up(&plain(&answer::without_addresses(text)));
            if parts.len() == 1 {
                begins &= text.is_empty();
                whole.extend(parts);
                continue;
            }
            if !whole.is_empty() { all = all.child(line(std::mem::take(&mut whole).join("\n"))); }
            for (n, part) in parts.into_iter().enumerate() {
                // The first sentence is the answer, the rest explains it.
                let first = lead && n == 0 && part.chars().count() <= 160 && std::mem::take(&mut begins);
                all = all.child(col().w_full().min_w(0.).pb(6.).child(if first { say(part, 17., 600., text_primary()) } else { say(part, 15.5, 440., text_primary()) }.wrap()));
            }
        }
        begins = false;
    }
    if !whole.is_empty() { all = all.child(line(whole.join("\n").trim().to_owned())); }
    all
}

fn table(rows: Vec<Vec<String>>) -> El {
    let (wide, last) = (rows.iter().map(Vec::len).max().unwrap_or(0), rows.len().saturating_sub(1));
    col().w_full().px(16.).py(4.).radius(16.).fill(bg_surface()).children(rows.into_iter().enumerate().map(|(n, cells)| {
        row().w_full().gap(14.).py(11.).border_sides([0., 0., if n == last { 0. } else { 1. }, 0.], border_subtle()).children((0..wide).map(|i| {
            let (weight, color) = if n == 0 { (560., text_muted()) } else if i == 0 { (560., text_primary()) } else { (440., text_primary()) };
            col().grow(1.).flex_basis(0.).min_w(0.).child(say(plain(cells.get(i).map_or("", String::as_str)), 14.5, weight, color).wrap())
        }))
    }))
}

type Drawing = (rune::Pixels, f32, f32);

/// Drawn once and then kept, because the window is built often.
fn drawing(text: &str) -> Option<Drawing> {
    static MADE: parking_lot::Mutex<Option<HashMap<(String, bool, (u8, u8, u8)), Option<Drawing>>>> = parking_lot::Mutex::new(None);
    let dark = is_dark();
    let mut made = MADE.lock();
    let made = made.get_or_insert_with(HashMap::new);
    if made.len() > 24 { made.clear(); }
    made.entry((text.to_owned(), dark, buadive_cursor::style::accent().main)).or_insert_with(|| {
        let ((wide, tall), (w, h), rgba) = buadive_cursor::drawing_of(text, if dark { (236, 236, 236) } else { (24, 24, 24) }, 2.4)?;
        Some((rune::Pixels::from_rgba(w, h, rgba), wide, tall))
    }).clone()
}

fn art(text: &str) -> El {
    let Some((picture, wide, tall)) = drawing(text) else {
        return lines_of(&text.lines().filter(|l| !l.trim_start().starts_with("~~~")).collect::<Vec<_>>().join("\n"), false);
    };
    row().key("answer-drawing").w_full().justify_center().px(20.).py(18.).radius(16.).fill(bg_surface())
        .child(el().size(wide * 1.2, tall * 1.2).pixels_fit(&picture, rune::SurfaceFit::Fit))
}

fn key_of(card: &Card) -> String { format!("{}|{}", card.name, card.url) }

fn picture_card(s: &CompanionState, n: usize, card: &Card) -> El {
    let found = s.p.cards.get(&key_of(card));
    let top = el().w_full().h(140.);
    let top = match found {
        Some(Some((picture, _))) => top.fill(Color::srgb(0xFFFFFF)).pixels_fit(picture, rune::SurfaceFit::Fit),
        // Still on its way, or none was found.
        _ => top.fill(bg_code()).child(row().w_full().h_full().center().child(if found.is_none() && s.deps.is_some() { spinner(18.) } else { icon(&I_GLOBE, 24.).color(text_dim()) })),
    };
    let from = match found {
        Some(Some((_, from))) if !from.is_empty() && *from != site(&card.url) => Some(format!("Picture: {from}")),
        _ => None,
    };
    let lines = [(card.note.clone(), text_muted()), (site(&card.url), text_dim()), (from.unwrap_or_default(), text_dim())];
    let all = col().key(format!("card-{n}")).w(228.).radius(16.).clip_rounded(16.).fill(bg_surface()).border(1., border_subtle()).child(top)
        .child(col().w_full().px(13.).pt(10.).pb(12.).gap(2.).child(col().w_full().min_w(0.).child(say(card.name.clone(), 14.5, 580., text_primary()).wrap()))
            .children(lines.into_iter().filter(|(l, _)| !l.is_empty()).map(|(l, color)| col().w_full().min_w(0.).child(say(l, 13., 440., color).wrap()))));
    if card.url.is_empty() { return all; }
    let url = card.url.clone();
    all.hover(bg_elevated()).role("button").label(format!("Open {}", card.name)).help(card.url.clone()).on_press(move |_: &mut CompanionState| open_page(&url))
}

fn link_row(n: usize, card: &Card) -> El {
    let about = [card.note.clone(), site(&card.url)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
    let (url, copied) = (card.url.clone(), card.url.clone());
    let known = !card.url.is_empty();
    row().key(format!("link-{n}")).w_full().px(14.).py(11.).gap(13.).items_center().radius(16.).fill(bg_surface()).border(1., border_subtle())
        .child(row().size(38., 38.).center().radius(11.).fill(bg_elevated()).child(icon(&I_GLOBE, 19.).color(accent())))
        .child(col().grow(1.).shrink().min_w(0.).child(say(card.name.clone(), 14.5, 580., text_primary()).wrap()).child(say(about, 13., 440., text_muted()).wrap()))
        .children(known.then(|| button(Kind::Bare, Some(&I_COPY), "Copy link", format!("link-copy-{n}"), move |s| s.copy_text(&copied, "the link"))))
        .children(known.then(|| button(Kind::Plain, None, "Open page", format!("link-open-{n}"), move |_| open_page(&url))))
}

pub(super) fn answer_of(s: &CompanionState, text: &str) -> El {
    let mut all = col().key("answer").w_full().gap(13.);
    let mut card = 0;
    for (n, part) in answer::parts(text).into_iter().enumerate() {
        all = all.child(match part {
            Part::Heading(words) => col().w_full().min_w(0.).pt(if n == 0 { 0. } else { 6. }).child(say(words, if n == 0 { 21. } else { 16.5 }, 620., text_primary()).wrap()),
            Part::Words(words) => lines_of(&words, n == 0),
            Part::Table(rows) => table(rows),
            Part::Art(text) => art(&text),
            Part::Cards(cards) => row().w_full().flex_wrap().gap(12.).items_stretch().children(cards.iter().map(|c| { card += 1; picture_card(s, card, c) })),
            Part::Links(cards) => col().w_full().gap(8.).children(cards.iter().map(|c| { card += 1; link_row(card, c) })),
        });
    }
    all
}

/// The end of the work, before the answer. An answer that says so itself needs no line above it.
pub(super) fn done_line(t: &Task) -> Option<El> {
    let says_so = t.answer.trim_start_matches(['*', '#', ' ']).get(..4).is_some_and(|w| w.eq_ignore_ascii_case("done"));
    (t.ok == Some(true) && !says_so && !(t.steps.is_empty() && t.done.is_empty()))
        .then(|| row().gap(8.).items_center().child(icon(&I_OK, 17.).color(good())).child(say(i18n::say("Done"), 14., 560., good())))
}

/// What could be done next. Nothing happens before one is pressed, and then it is asked for like any other job.
pub(super) fn next_steps(t: &Task) -> Option<El> {
    (!t.next.is_empty()).then(|| row().w_full().flex_wrap().gap(8.).px(8.).pt(12.).children(t.next.iter().take(2).enumerate().map(|(n, words)| {
        let ask = words.clone();
        row().key(format!("next-{n}")).h(36.).px(15.).items_center().radius(18.).border(1., border_strong()).hover(bg_surface()).role("button").label(words.clone())
            .on_press(move |s: &mut CompanionState| s.send(&ask)).child(say(words.clone(), 13.5, 500., text_primary()))
    })))
}

/// The answer as it is copied or kept.
pub(super) fn copied(t: &Task) -> String { plain(&in_words(&t.answer)) }

fn decoded(bytes: Vec<u8>) -> Option<rune::Pixels> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8000), Some(8000));
    reader.limits(limits);
    let picture = reader.decode().ok()?.thumbnail(560, 420).to_rgba8();
    Some(rune::Pixels::from_rgba(picture.width(), picture.height(), picture.into_raw()))
}

impl CompanionState {
    /// Brings the pictures for the cards of an answer. They stay in memory only.
    pub(super) fn load_cards(&mut self, task: Option<&str>) {
        let (Some(app), Some(deps)) = (self.app_handle.clone(), self.deps.clone()) else { return };
        let of = match task { Some(id) => self.p.tasks.iter().find(|t| t.id == id), None => self.p.now.as_ref() };
        let Some(answer) = of.filter(|t| t.ok.is_some() && t.answer.contains("~~~")).map(|t| t.answer.clone()) else { return };
        for card in answer::parts(&answer).into_iter().filter_map(|p| match p { Part::Cards(c) => Some(c), _ => None }).flatten() {
            let key = key_of(&card);
            if !self.p.cards_asked.insert(key.clone()) { continue; }
            let app = app.clone();
            deps.runtime.spawn(async move {
                let found = buadive_agent::research::picture_for(&card.name, &card.url).await;
                let found = tokio::task::spawn_blocking(move || found.and_then(|(bytes, from)| Some((decoded(bytes)?, from)))).await.ok().flatten();
                app.update(move |s, _| { s.p.cards.insert(key, found); });
            });
        }
    }
}
