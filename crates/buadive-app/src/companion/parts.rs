//! The pieces every page is made of, and the small pictures.
use super::*;

/// The name people see. Folders and files keep the old one, so nothing they saved is lost.
pub(super) const NAME: &str = "Doable";

macro_rules! line_icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub(super) static $name: Icon = Icon {
            name: concat!("doable-", $id),
            view: 24.0,
            body: concat!(r#"<g stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round">"#, $body, "</g>"),
        };
    };
}
line_icon!(I_HOME, "home", r#"<path d="M3.5 10.5 12 3.5l8.5 7V20a.8.8 0 0 1-.8.8H14.5v-6.3h-5v6.3H4.3a.8.8 0 0 1-.8-.8z"/>"#);
line_icon!(I_CLOCK, "clock", r#"<circle cx="12" cy="12" r="8.7"/><path d="M12 7.2V12l3.2 2"/>"#);
line_icon!(I_BOLT, "bolt", r#"<path d="M13 2.8 4.5 13.7H11l-1 7.5 8.5-10.9H12z"/>"#);
line_icon!(I_NOTE, "note", r#"<path d="M5.500 4h13A1.500 1.500 0 0 1 20 5.500V14l-6 6H5.500A1.500 1.500 0 0 1 4 18.500v-13A1.500 1.500 0 0 1 5.500 4zM20 14h-4.500a1.500 1.500 0 0 0-1.500 1.500V20M8 9h8M8 13h3.500"/>"#);
line_icon!(I_BOOK, "book", r#"<path d="M12 6.5C10 4.8 7 4.3 3.3 4.5v14c3.7-.2 6.7.3 8.7 2 2-1.7 5-2.2 8.7-2v-14C17 4.3 14 4.8 12 6.5zM12 6.5v14"/>"#);
line_icon!(I_GEAR, "gear", r#"<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.6"/><circle cx="8" cy="17" r="2.6"/>"#);
line_icon!(I_MIC, "mic", r#"<rect x="9" y="2.8" width="6" height="11.5" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3.2"/>"#);
line_icon!(I_OK, "ok", r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#);
line_icon!(I_GO, "go", r#"<path d="M9 5.5l6.5 6.5L9 18.5"/>"#);
line_icon!(I_DOWN, "down", r#"<path d="M5.5 9l6.5 6.5L18.5 9"/>"#);
line_icon!(I_PLUS, "plus", r#"<path d="M12 5v14M5 12h14"/>"#);
line_icon!(I_CROSS, "cross", r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#);
line_icon!(I_LOOK, "look", r#"<path d="M12 3a9 9 0 1 0 0 18c1.5 0 2-1 1.6-2.1-.6-1.5.3-2.9 2-2.9H18a3 3 0 0 0 3-3C21 7 17 3 12 3z"/><circle cx="8" cy="10" r=".8"/><circle cx="12.5" cy="7.5" r=".8"/><circle cx="16.5" cy="10.5" r=".8"/>"#);
line_icon!(I_BRAIN, "brain", r#"<path d="M12 3l1.9 5.6 5.6 1.9-5.6 1.9L12 18l-1.9-5.6-5.6-1.9 5.6-1.9zM19 16.5v4M17 18.5h4"/>"#);
line_icon!(I_SAFE, "safe", r#"<path d="M12 3 4.5 6v5.5c0 4.7 3.2 7.7 7.5 9.5 4.3-1.8 7.5-4.8 7.5-9.5V6z"/><path d="M8.8 12l2.3 2.3 4.2-4.6"/>"#);
line_icon!(I_LOCK, "lock", r#"<rect x="4.5" y="10.5" width="15" height="10" rx="2.5"/><path d="M8 10.5V7.7a4 4 0 0 1 8 0v2.8"/>"#);
line_icon!(I_KEY, "key", r#"<rect x="2.8" y="6" width="18.4" height="12" rx="2.5"/><path d="M6.5 10h.1M10 10h.1M13.5 10h.1M17 10h.1M8 14h8"/>"#);
line_icon!(I_GLOBE, "globe", r#"<circle cx="12" cy="12" r="8.7"/><path d="M3.3 12h17.4M12 3.3c2.6 2.4 3.8 5.3 3.8 8.7s-1.2 6.300-3.800 8.700c-2.600-2.400-3.800-5.300-3.800-8.700S9.400 5.700 12 3.300z"/>"#);
line_icon!(I_WINDOW, "window", r#"<rect x="3.2" y="4.5" width="17.6" height="15" rx="2.6"/><path d="M3.2 9h17.6M6.300 6.800h.1M8.900 6.800h.1"/>"#);
line_icon!(I_FOLDER, "folder", r#"<path d="M3.300 7a2 2 0 0 1 2-2h4l2.200 2.600h7.200a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5.300a2 2 0 0 1-2-2z"/>"#);
line_icon!(I_TYPE, "type", r#"<path d="M5 7V5h14v2M12 5v14M9 19h6"/>"#);
line_icon!(I_TAP, "tap", r#"<path d="M6 4.500l12.500 5.200-5.200 1.900-2 5.200z"/><path d="M14 14.500l4.500 4.500"/>"#);
line_icon!(I_PEN, "pen", r#"<path d="M12 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-6"/><path d="M18.300 3.300a1.700 1.700 0 0 1 2.400 2.400l-8.500 8.500-3.300.9.900-3.300z"/>"#);
line_icon!(I_SEARCH, "search", r#"<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>"#);
line_icon!(I_SAVED, "saved", r#"<path d="M18.500 20.500 12 16.700l-6.500 3.800V5.500a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2z"/>"#);
line_icon!(I_SIDE, "side", r#"<rect x="3.500" y="4.500" width="17" height="15" rx="2.800"/><path d="M9.500 4.500v15"/>"#);
line_icon!(I_UP, "up", r#"<path d="M12 19V5.500M6 11.300l6-6 6 6"/>"#);
line_icon!(I_UP_SMALL, "up-small", r#"<path d="M5.500 15l6.500-6.500L18.500 15"/>"#);
line_icon!(I_SPIN, "spin", r#"<path stroke-width="2.600" d="M12 3.500a8.500 8.500 0 1 1-8.500 8.500"/>"#);
line_icon!(I_MUSIC, "music", r#"<path d="M9 17.500V5.500l11-2v12"/><circle cx="6.500" cy="17.500" r="2.500"/><circle cx="17.500" cy="15.500" r="2.500"/>"#);
line_icon!(I_TABLE, "table", r#"<rect x="3.500" y="4.500" width="17" height="15" rx="2.300"/><path d="M3.500 9.500h17M3.500 14.500h17M10 9.500v10"/>"#);
line_icon!(I_EYE, "eye", r#"<path d="M2.800 12C4.800 7.800 8.100 5.600 12 5.600s7.200 2.200 9.200 6.400c-2 4.200-5.300 6.400-9.200 6.400S4.800 16.200 2.800 12z"/><circle cx="12" cy="12" r="2.800"/>"#);
line_icon!(I_COPY, "copy", r#"<rect x="8.500" y="8.500" width="12" height="12" rx="2.300"/><path d="M5.500 15.500h-.200a1.800 1.800 0 0 1-1.800-1.800V5.300a1.800 1.800 0 0 1 1.800-1.800h8.400a1.800 1.800 0 0 1 1.800 1.800v.200"/>"#);
line_icon!(I_AGAIN, "again", r#"<path d="M20 11.500a8 8 0 1 0-2.300 6.200M20 5.500v6h-6"/>"#);
pub(super) static I_PLAY: Icon = Icon { name: "doable-play", view: 24.0, body: r#"<path d="M8 5.2v13.6L19 12z" fill="currentColor"/>"# };
pub(super) static I_STOP: Icon = Icon { name: "doable-stop", view: 24.0, body: r#"<rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor"/>"# };

const BODY: &str = r#"<path d="M83 9C90 7 94 11 92 18L67 85C64 93 54 93 51 85L43 60C42 57 40 55 37 54L14 47C6 44 6 35 14 32Z" fill="currentColor"/>"#;
static FACE: Icon = Icon { name: "doable-face", view: 100.0, body: BODY };
static EYES: Icon = Icon { name: "doable-eyes", view: 100.0, body: r#"<rect x="51" y="28" width="8" height="17" rx="4" fill="currentColor"/><rect x="66" y="28" width="8" height="17" rx="4" fill="currentColor"/>"# };
static EYES_WIDE: Icon = Icon { name: "doable-eyes-wide", view: 100.0, body: r#"<rect x="51" y="25" width="8" height="22" rx="4" fill="currentColor"/><rect x="66" y="25" width="8" height="22" rx="4" fill="currentColor"/>"# };
static EYES_HAPPY: Icon = Icon { name: "doable-eyes-happy", view: 100.0, body: r#"<path d="M51 41Q55 32 60 41M66 41Q70 32 75 41" fill="none" stroke="currentColor" stroke-width="4.5" stroke-linecap="round"/>"# };

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mood { Calm, Listening, Happy }

static EYES_SHUT: Icon = Icon { name: "doable-eyes-shut", view: 100.0, body: r#"<path d="M50 38H60M65 38H75" stroke="currentColor" stroke-width="4.5" stroke-linecap="round"/>"# };

/// The large face on Home. It breathes and blinks.
pub(super) fn living_face(size: f32, mood: Mood, shut: bool) -> El {
    el().size(size, size).key("living-face").looping(rune::LoopSpec::scale(3.8, 0., 0.975, 1.03).fps(24.))
        .child(if shut && mood == Mood::Calm {
            el().size(size, size).child(icon(&FACE, size).color(accent()).absolute(0., 0.)).child(icon(&EYES_SHUT, size).color(Color::srgb(0x2A0616)).absolute(0., 0.))
        } else { face(size, mood) })
}

pub(super) fn face(size: f32, mood: Mood) -> El {
    let eyes = match mood { Mood::Calm => &EYES, Mood::Listening => &EYES_WIDE, Mood::Happy => &EYES_HAPPY };
    el().size(size, size)
        .child(icon(&FACE, size).color(accent()).absolute(0., 0.))
        .child(icon(eyes, size).color(Color::srgb(0x2A0616)).absolute(0., 0.))
}

/* The pointers as they look on the screen: a white edge below, the colour above. */
static P_ARROW: Icon = Icon { name: "doable-p-arrow", view: 100.0, body: r#"<path d="M17 9C10 7 6 11 8 18L33 85C36 93 46 93 49 85L57 60C58 57 60 55 63 54L86 47C94 44 94 35 86 32Z" fill="currentColor"/>"# };
static P_ARROW_EDGE: Icon = Icon { name: "doable-p-arrow-edge", view: 100.0, body: r#"<path d="M17 9C10 7 6 11 8 18L33 85C36 93 46 93 49 85L57 60C58 57 60 55 63 54L86 47C94 44 94 35 86 32Z" fill="currentColor" stroke="currentColor" stroke-width="11"/>"# };
static P_DOT: Icon = Icon { name: "doable-p-dot", view: 100.0, body: r#"<circle cx="50" cy="50" r="27" fill="currentColor"/>"# };
static P_DOT_EDGE: Icon = Icon { name: "doable-p-dot-edge", view: 100.0, body: r#"<circle cx="50" cy="50" r="35" fill="currentColor"/>"# };
static P_RING: Icon = Icon { name: "doable-p-ring", view: 100.0, body: r#"<circle cx="50" cy="50" r="31" fill="none" stroke="currentColor" stroke-width="12"/>"# };
static P_PEN: Icon = Icon { name: "doable-p-pen", view: 100.0, body: r#"<path d="M9 9 42 18 94 70 70 94 18 42Z" fill="currentColor" stroke="currentColor" stroke-width="5" stroke-linejoin="round"/>"# };
static P_PEN_EDGE: Icon = Icon { name: "doable-p-pen-edge", view: 100.0, body: r#"<path d="M9 9 42 18 94 70 70 94 18 42Z" fill="currentColor" stroke="currentColor" stroke-width="15" stroke-linejoin="round"/>"# };
static P_SPARK: Icon = Icon { name: "doable-p-spark", view: 100.0, body: r#"<path d="M50 6V24M50 76V94M6 50H24M76 50H94M19 19l12 12M69 69l12 12M81 19 69 31M31 69 19 81" stroke="currentColor" stroke-width="7" stroke-linecap="round" fill="none"/>"# };
static P_THIN: Icon = Icon { name: "doable-p-thin", view: 100.0, body: r#"<circle cx="50" cy="50" r="42" fill="none" stroke="currentColor" stroke-width="6"/>"# };

/// One of `POINTER_SHAPES`, by its place in that list.
pub(super) fn pointer(shape: usize, size: f32) -> El {
    let (edge, main): (Option<&'static Icon>, &'static Icon) = match shape {
        1 => (Some(&P_DOT_EDGE), &P_DOT),
        2 => (None, &P_RING),
        3 => (Some(&P_PEN_EDGE), &P_PEN),
        _ => (Some(&P_ARROW_EDGE), &P_ARROW),
    };
    el().size(size, size)
        .children(edge.map(|e| icon(e, size).color(Color::srgb(0xFFFFFF)).absolute(0., 0.)))
        .child(icon(main, size).color(accent()).absolute(0., 0.))
}

/// Only the click effect, for the moving example.
pub(super) fn click_ring(effect: usize, size: f32) -> El {
    match effect {
        0 => el().size(size, size).radius(size / 2.).fill(accent().alpha(0.55)),
        1 => el().size(size, size).child(icon(&P_THIN, size).color(accent()).absolute(0., 0.)),
        2 => el().size(size, size).child(icon(&P_SPARK, size).color(accent()).absolute(0., 0.)),
        _ => el().size(size, size),
    }
}

/// The pointer in the middle of its own click effect, one of `CLICK_EFFECTS`.
pub(super) fn click_look(shape: usize, effect: usize) -> El {
    let around = match effect {
        0 => el().size(58., 58.).child(el().size(58., 58.).radius(29.).fill(accent().alpha(0.18)).absolute(0., 0.))
            .child(el().size(40., 40.).radius(20.).fill(accent().alpha(0.30)).absolute(9., 9.)),
        1 => el().size(58., 58.).child(icon(&P_THIN, 58.).color(accent()).absolute(0., 0.)),
        2 => el().size(58., 58.).child(icon(&P_SPARK, 58.).color(accent()).absolute(0., 0.)),
        _ => el().size(58., 58.),
    };
    // An arrow and a pen point with their tip, the others with their middle.
    let at = if matches!(shape, 1 | 2) { 14. } else { 26. };
    around.child(pointer(shape, 30.).absolute(at, at))
}

pub(super) fn say(words: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    let words = words.into();
    let style = style_for_text(&words, size, weight);
    text(words).font(style.lh((size * 1.42).round())).color(color)
}
pub(super) fn h1(words: &str) -> El { say(i18n::say(words), 27., 620., text_primary()) }
pub(super) fn h2(words: &str) -> El { say(i18n::say(words), 17., 600., text_primary()) }
pub(super) fn quiet(words: impl Into<String>) -> El { say(words, 13.5, 430., text_muted()) }

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind { Main, Plain, Bare }

pub(super) fn button(kind: Kind, ic: Option<&'static Icon>, words: &str, key: impl Into<String>, act: impl Fn(&mut CompanionState) + 'static) -> El {
    let words = i18n::say(words);
    let (fill, over, ink) = match kind {
        Kind::Main => (accent(), accent().mix(text_primary(), 0.14), on_accent()),
        Kind::Plain => (bg_elevated(), bg_hover(), text_primary()),
        Kind::Bare => (Color::TRANSPARENT, text_primary().alpha(0.08), text_muted()),
    };
    row().key(key.into()).h(40.).px(if ic.is_some() { 14. } else { 17. }).gap(7.).center().radius(20.).fill(fill).hover(over)
        .press_scale(0.96).role("button").label(words.to_owned()).on_press(act)
        .children(ic.map(|i| icon(i, 16.).color(ink)))
        .child(say(words, 13.5, 560., ink))
}

/// Small buttons in one line, of which one is chosen.
pub(super) fn chips<const N: usize>(names: [&str; N], chosen: Option<usize>, key: &str, act: impl Fn(&mut CompanionState, usize) + Clone + 'static) -> El {
    row().flex_wrap().gap(3.).px(3.).py(3.).radius(11.).fill(bg_elevated()).self_start()
        .children(names.into_iter().enumerate().map(|(i, name)| {
            let (on, act, name) = (chosen == Some(i), act.clone(), i18n::say(name));
            row().key(format!("{key}-{i}")).h(34.).px(14.).center().radius(8.).role("button").label(name.to_owned())
                .fill(if on { bg_chosen() } else { Color::TRANSPARENT }).hover(if on { bg_chosen() } else { bg_hover() })
                .on_press(move |s: &mut CompanionState| act(s, i))
                .child(say(name, 13., if on { 600. } else { 460. }, if on { text_primary() } else { text_muted() }))
        }))
}

/// A group of settings.
pub(super) fn group(rows: impl IntoIterator<Item = El>) -> El {
    let mut card = col().w_full().px(20.).py(4.).radius(18.).fill(bg_surface());
    for (i, one) in rows.into_iter().enumerate() {
        card = card.child(if i == 0 { one } else { one.border_sides([1., 0., 0., 0.], border_subtle()) });
    }
    card
}

/// A setting with its own choices right below it.
pub(super) fn setting(title: &str, note: &str, choices: El) -> El {
    let mut one = col().w_full().py(16.).gap(4.).child(say(i18n::say(title), 14.5, 580., text_primary()));
    if !note.is_empty() { one = one.child(quiet(i18n::say(note)).wrap()); }
    one.child(el().h(6.)).child(choices)
}

/// A setting with something small at its right.
pub(super) fn beside(title: &str, note: &str, right: El) -> El {
    row().w_full().py(15.).gap(18.).items_center()
        .child(col().grow(1.).shrink().min_w(0.).gap(2.)
            .child(say(i18n::say(title), 14.5, 580., text_primary()))
            .children((!note.is_empty()).then(|| quiet(i18n::say(note)).wrap())))
        .child(right)
}

pub(super) fn switch(title: &str, note: &str, on: bool, key: &'static str, act: impl Fn(&mut CompanionState) + 'static, k: &Kit) -> El {
    beside(title, note, Switch::new(on).key(key).label(title).hide_label().track_on_color(accent()).on_toggle(act).build(k))
}

/// Choices that show what they look like.
pub(super) fn tiles(key: &str, chosen: usize, high: f32, all: impl IntoIterator<Item = (&'static str, El)>, act: impl Fn(&mut CompanionState, usize) + Clone + 'static) -> El {
    row().w_full().gap(10.).children(all.into_iter().enumerate().map(|(i, (name, look))| {
        let (on, act, name) = (i == chosen, act.clone(), i18n::say(name));
        col().key(format!("{key}-{i}")).grow(1.).flex_basis(0.).min_w(0.).max_w(190.).gap(8.).px(7.).pt(7.).pb(10.).items_center().radius(13.)
            .role("button").label(name)
            .fill(if on { accent().alpha(0.12) } else { bg_elevated().alpha(0.55) })
            .border(if on { 2. } else { 1. }, if on { accent() } else { border_subtle() })
            .hover(if on { accent().alpha(0.16) } else { bg_hover() })
            .on_press(move |s: &mut CompanionState| act(s, i))
            .child(row().w_full().h(high).center().radius(9.).fill(bg_void()).clip_rounded(9.).child(look))
            .child(say(name, 13., if on { 600. } else { 480. }, text_primary()))
    }))
}

pub(super) fn tag(words: &str) -> El {
    row().px(9.).py(2.).radius(7.).fill(accent().alpha(0.15)).child(say(words, 12., 540., link()))
}

pub(super) fn keys(chord: &str) -> El {
    row().gap(4.).items_center().children(chord.split('+').map(|key| {
        row().px(8.).py(2.).radius(6.).fill(bg_elevated()).border(1., border_strong()).child(say(key.trim(), 12., 550., text_primary()))
    }))
}

/// A picture for each kind of work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Scene { Calc, Options, Files, Paint, Notes, Sheet, Slides, Mail, Web, Shop, Plan, Doc, Music, Chat, App, Teach }

macro_rules! picture_files { ($($name:ident $file:literal),+) => { [$((Scene::$name, include_bytes!(concat!("../../../../assets/scenes/", $file, ".png")).as_slice())),+] } }
static PICTURES: [(Scene, &[u8]); 16] = picture_files!(Calc "calc", Options "options", Files "files", Paint "paint", Notes "notes", Sheet "sheet", Slides "slides", Mail "mail",
    Web "web", Shop "shop", Plan "plan", Doc "doc", Music "music", Chat "chat", App "app", Teach "teach");

/// Half as wide and half as high, so that a small picture stays clean.
fn halved(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            for c in 0..4 {
                let at = |dx: usize, dy: usize| u32::from(rgba[((y * 2 + dy) * w + x * 2 + dx) * 4 + c]);
                out.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    out
}

/// Each picture is unpacked once, when it is first seen: whole, half and quarter.
fn pixels_of(what: Scene, wide: f32) -> &'static rune::Pixels {
    static MADE: [std::sync::OnceLock<[&'static rune::Pixels; 3]>; 16] = [const { std::sync::OnceLock::new() }; 16];
    let at = PICTURES.iter().position(|p| p.0 == what).unwrap_or(0);
    let sizes = MADE[at].get_or_init(|| {
        let keep = |w: usize, h: usize, rgba: Vec<u8>| -> &'static rune::Pixels { Box::leak(Box::new(rune::Pixels::from_rgba(w as u32, h as u32, rgba))) };
        let Ok(whole) = tiny_skia::Pixmap::decode_png(PICTURES[at].1) else { return [keep(1, 1, vec![0; 4]); 3] };
        let (w, h) = (whole.width() as usize, whole.height() as usize);
        let half = halved(whole.data(), w, h);
        let quarter = halved(&half, w / 2, h / 2);
        [keep(w, h, whole.data().to_vec()), keep(w / 2, h / 2, half), keep(w / 4, h / 4, quarter)]
    });
    if wide > 200. { sizes[0] } else if wide > 90. { sizes[1] } else { sizes[2] }
}

pub(super) fn scene_pixels(what: Scene) -> &'static rune::Pixels { pixels_of(what, 640.) }

/// The picture, `wide` and in its own shape.
pub(super) fn scene(what: Scene, wide: f32, round: f32) -> El {
    el().size(wide, wide * 0.625).radius(round).pixels(pixels_of(what, wide))
}

/// What a task or shortcut looks like. It only chooses a picture, so a program that is not known here gets the one for all.
pub(super) fn looks_like(steps: &[buadive_core::shortcuts::Step], answer: &str) -> Scene {
    const PROGRAMS: [(&str, Scene); 30] = [
        ("calc", Scene::Calc), ("settings", Scene::Options), ("systemsettings", Scene::Options), ("control panel", Scene::Options), ("explorer", Scene::Files), ("paint", Scene::Paint), ("photos", Scene::Paint),
        ("notepad", Scene::Notes), ("sticky", Scene::Notes), ("excel", Scene::Sheet), ("sheets", Scene::Sheet), ("powerp", Scene::Slides), ("slides", Scene::Slides), ("word", Scene::Doc), ("docs", Scene::Doc), ("acro", Scene::Doc),
        ("outlook", Scene::Mail), ("mail", Scene::Mail), ("calendar", Scene::Plan), ("clock", Scene::Plan), ("spotify", Scene::Music), ("music", Scene::Music), ("youtube", Scene::Music), ("vlc", Scene::Music),
        ("amazon", Scene::Shop), ("ebay", Scene::Shop), ("chrome", Scene::Web), ("edge", Scene::Web), ("firefox", Scene::Web), ("http", Scene::Web),
    ];
    let known = |text: &str| { let text = text.to_lowercase(); PROGRAMS.iter().find(|(name, _)| text.contains(name)).map(|p| p.1) };
    let word = |s: &buadive_core::shortcuts::Step, key: &str| s.args.get(key).and_then(|v| v.as_str()).unwrap_or("").to_owned();
    // What was opened says more than where that was started from.
    let opened = steps.iter().find_map(|s| match s.tool.as_str() {
        "open_app" => Some(known(&word(s, "app")).unwrap_or(Scene::App)),
        "open_path" => Some(Scene::Files),
        "open_url" if word(s, "url").starts_with("ms-settings") => Some(Scene::Options),
        "open_url" => { let url = word(s, "url"); known(url.split(['?', '#']).next().unwrap_or("")).or(Some(Scene::Web)) }
        "switch_tab" => known(&word(s, "target")),
        _ => None,
    });
    opened.or_else(|| steps.iter().find_map(|s| known(&s.app)))
        .unwrap_or(if answer.trim().is_empty() || steps.iter().any(|s| !s.ai) { Scene::App } else { Scene::Chat })
}

/// Two colours for each kind of thing, so that no two signs next to each other look the same.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tone { Pink, Blue, Amber, Green, Violet, Orange, Teal, Grey }

/// A sign in its own colour on a soft tile.
pub(super) fn badge(ic: &'static Icon, tone: Tone, size: f32) -> El {
    let (top, low) = match tone {
        Tone::Pink => (0xFF8CC6, 0xF0287F), Tone::Blue => (0x62B6FF, 0x2563F0), Tone::Amber => (0xFFC83D, 0xEB7A00), Tone::Green => (0x4FE08F, 0x0C9A52),
        Tone::Violet => (0xB794FF, 0x6B3BEF), Tone::Orange => (0xFF9A62, 0xE23D28), Tone::Teal => (0x4FE3D2, 0x0B8C93), Tone::Grey => (0x9A9AA6, 0x575763),
    };
    let color = Color::srgb(if is_dark() { top } else { low });
    row().size(size, size).center().radius(size * 0.29).fill(color.alpha(0.15)).child(icon(ic, size * 0.58).color(color))
}

/// The sign for one step.
pub(super) fn step_badge(step: &buadive_core::shortcuts::Step, size: f32) -> El {
    if step.ai { return row().size(size, size).center().radius(size * 0.29).fill(accent().alpha(0.18)).child(face(size * 0.66, Mood::Calm)); }
    let (ic, tone) = match step.tool.as_str() {
        "open_url" => (&I_GLOBE, Tone::Blue), "open_app" => (&I_WINDOW, Tone::Violet), "open_path" => (&I_FOLDER, Tone::Amber), "switch_tab" => (&I_WINDOW, Tone::Teal),
        "type_text" | "set_value" => (&I_TYPE, Tone::Green), "hotkey" => (&I_KEY, Tone::Grey), "scroll" => (&I_DOWN, Tone::Grey), "toggle" => (&I_GEAR, Tone::Orange),
        _ => (&I_TAP, Tone::Pink),
    };
    badge(ic, tone, size)
}

/// Words of the AI without its marks: "**Total:** 5" is "Total: 5", and a list gets dots.
pub(super) fn plain(words: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in words.trim().lines().filter(|l| !l.trim_start().starts_with("~~~") && !l.trim_start().starts_with("```")) {
        let line = line.trim().trim_start_matches('#').trim_start().replace("**", "").replace('`', "");
        if line.chars().all(|c| "|-: ".contains(c)) && line.contains("--") { continue; }
        let line = line.strip_prefix("- ").or(line.strip_prefix("* ")).map_or(line.clone(), |rest| format!("•  {rest}"));
        let line = if line.starts_with('|') { line.trim_matches('|').split('|').map(str::trim).collect::<Vec<_>>().join("   ") } else { line };
        if !(line.is_empty() && out.last().is_none_or(String::is_empty)) { out.push(line); }
    }
    out.join("\n")
}

/// It comes up softly, one after the other.
pub(super) fn arrives(one: El, nth: usize) -> El {
    one.transition(rune::Transition::offset(0., 14.).combined(rune::Transition::opacity())).enter_delay(0.035 * nth.min(10) as f32)
}

/// A button that is only a round play sign, on top of a picture.
pub(super) fn play(size: f32) -> El {
    row().size(size, size).center().radius(size * 0.5).fill(Color::srgb(0xFFFFFF)).child(icon(&I_PLAY, size * 0.5).color(Color::srgb(0x111114)))
}

/// The soft light behind the box on Home: the chosen colour, blue and violet.
pub(super) fn glow(width: f32, height: f32) -> El {
    use std::collections::HashMap;
    static MADE: std::sync::OnceLock<parking_lot::Mutex<HashMap<(u8, u8, u8), &'static rune::Pixels>>> = std::sync::OnceLock::new();
    let look = buadive_cursor::style::accent();
    if look.name == "Plain" { return el(); }
    let picture = *MADE.get_or_init(Default::default).lock().entry(look.light).or_insert_with(|| {
        let (w, h) = (240u32, 104u32);
        let lights = [((0.30, 0.50), look.light), ((0.68, 0.44), (91, 124, 255)), ((0.50, 0.66), (157, 107, 255))];
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (at_x, at_y) = (x as f32 / w as f32, y as f32 / h as f32);
                let (mut sum, mut mixed) = (0f32, [0f32; 3]);
                for ((cx, cy), (r, g, b)) in lights {
                    let far = (((at_x - cx) / 0.32).powi(2) + ((at_y - cy) / 0.44).powi(2)).min(1.);
                    let soft = (1. - far).powi(2);
                    sum += soft;
                    for (m, c) in mixed.iter_mut().zip([r, g, b]) { *m += soft * f32::from(c); }
                }
                let div = sum.max(0.001);
                rgba.extend([(mixed[0] / div) as u8, (mixed[1] / div) as u8, (mixed[2] / div) as u8, (sum.min(1.) * 46.) as u8]);
            }
        }
        Box::leak(Box::new(rune::Pixels::from_rgba(w, h, rgba)))
    });
    el().size(width, height).pixels(picture)
}
