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
pub(super) static I_PLAY: Icon = Icon { name: "doable-play", view: 24.0, body: r#"<path d="M8 5.2v13.6L19 12z" fill="currentColor"/>"# };
pub(super) static I_STOP: Icon = Icon { name: "doable-stop", view: 24.0, body: r#"<rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor"/>"# };

const BODY: &str = r#"<path d="M83 9C90 7 94 11 92 18L67 85C64 93 54 93 51 85L43 60C42 57 40 55 37 54L14 47C6 44 6 35 14 32Z" fill="currentColor"/>"#;
static FACE: Icon = Icon { name: "doable-face", view: 100.0, body: BODY };
static EYES: Icon = Icon { name: "doable-eyes", view: 100.0, body: r#"<rect x="51" y="28" width="8" height="17" rx="4" fill="currentColor"/><rect x="66" y="28" width="8" height="17" rx="4" fill="currentColor"/>"# };
static EYES_WIDE: Icon = Icon { name: "doable-eyes-wide", view: 100.0, body: r#"<rect x="51" y="25" width="8" height="22" rx="4" fill="currentColor"/><rect x="66" y="25" width="8" height="22" rx="4" fill="currentColor"/>"# };
static EYES_HAPPY: Icon = Icon { name: "doable-eyes-happy", view: 100.0, body: r#"<path d="M51 41Q55 32 60 41M66 41Q70 32 75 41" fill="none" stroke="currentColor" stroke-width="4.5" stroke-linecap="round"/>"# };

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mood { Calm, Listening, Happy }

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
    text(words.into()).font(inter_style(size, weight).lh((size * 1.42).round())).color(color)
}
pub(super) fn h1(words: &str) -> El { say(words, 27., 620., text_primary()) }
pub(super) fn h2(words: &str) -> El { say(words, 17., 600., text_primary()) }
pub(super) fn quiet(words: impl Into<String>) -> El { say(words, 13.5, 430., text_muted()) }

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind { Main, Plain, Bare }

pub(super) fn button(kind: Kind, ic: Option<&'static Icon>, words: &str, key: impl Into<String>, act: impl Fn(&mut CompanionState) + 'static) -> El {
    let (fill, over, ink) = match kind {
        Kind::Main => (accent(), accent().mix(text_primary(), 0.14), on_accent()),
        Kind::Plain => (bg_elevated(), bg_hover(), text_primary()),
        Kind::Bare => (Color::TRANSPARENT, bg_elevated(), text_muted()),
    };
    row().key(key.into()).h(40.).px(if ic.is_some() { 14. } else { 17. }).gap(7.).center().radius(10.).fill(fill).hover(over)
        .role("button").label(words.to_owned()).on_press(act)
        .children(ic.map(|i| icon(i, 16.).color(ink)))
        .child(say(words, 13.5, 560., ink))
}

/// Small buttons in one line, of which one is chosen.
pub(super) fn chips<const N: usize>(names: [&str; N], chosen: Option<usize>, key: &str, act: impl Fn(&mut CompanionState, usize) + Clone + 'static) -> El {
    row().flex_wrap().gap(3.).px(3.).py(3.).radius(11.).fill(bg_elevated()).self_start()
        .children(names.into_iter().enumerate().map(|(i, name)| {
            let (on, act) = (chosen == Some(i), act.clone());
            row().key(format!("{key}-{i}")).h(34.).px(14.).center().radius(8.).role("button").label(name.to_owned())
                .fill(if on { bg_chosen() } else { Color::TRANSPARENT }).hover(if on { bg_chosen() } else { bg_hover() })
                .on_press(move |s: &mut CompanionState| act(s, i))
                .child(say(name, 13., if on { 600. } else { 460. }, if on { text_primary() } else { text_muted() }))
        }))
}

/// A group of settings.
pub(super) fn group(rows: impl IntoIterator<Item = El>) -> El {
    let mut card = col().w_full().px(20.).py(6.).radius(15.).fill(bg_surface()).border(1., border_subtle());
    for (i, one) in rows.into_iter().enumerate() {
        card = card.child(if i == 0 { one } else { one.border_sides([1., 0., 0., 0.], border_subtle()) });
    }
    card
}

/// A setting with its own choices right below it.
pub(super) fn setting(title: &str, note: &str, choices: El) -> El {
    let mut one = col().w_full().py(16.).gap(4.).child(say(title, 14.5, 580., text_primary()));
    if !note.is_empty() { one = one.child(quiet(note).wrap()); }
    one.child(el().h(6.)).child(choices)
}

/// A setting with something small at its right.
pub(super) fn beside(title: &str, note: &str, right: El) -> El {
    row().w_full().py(15.).gap(18.).items_center()
        .child(col().grow(1.).shrink().min_w(0.).gap(2.)
            .child(say(title, 14.5, 580., text_primary()))
            .children((!note.is_empty()).then(|| quiet(note).wrap())))
        .child(right)
}

pub(super) fn switch(title: &str, note: &str, on: bool, key: &'static str, act: impl Fn(&mut CompanionState) + 'static, k: &Kit) -> El {
    beside(title, note, Switch::new(on).key(key).label(title).hide_label().track_on_color(accent()).on_toggle(act).build(k))
}

/// Choices that show what they look like.
pub(super) fn tiles(key: &str, chosen: usize, high: f32, all: impl IntoIterator<Item = (&'static str, El)>, act: impl Fn(&mut CompanionState, usize) + Clone + 'static) -> El {
    row().w_full().gap(10.).children(all.into_iter().enumerate().map(|(i, (name, look))| {
        let (on, act) = (i == chosen, act.clone());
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

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Scene { Doc, Sheet, Mail, Slides, Plan, Shop, Files, Options }

/// A small desktop at work, drawn in a box of 160 by 100 and made `z` times as large.
pub(super) fn scene(what: Scene, z: f32) -> El {
    use Scene::*;
    let c = Color::srgb;
    let (title, back) = match what {
        Doc => (c(0x2F6FED), c(0x3A3358)), Sheet => (c(0x1F9D61), c(0x22463D)), Mail => (c(0xE0563F), c(0x4E2F38)), Slides => (c(0xE8742C), c(0x4F3A2C)),
        Plan => (c(0x7A5AF0), c(0x382F5C)), Shop => (c(0x3F74FF), c(0x2B3B62)), Files => (c(0xF0A71C), c(0x4D412A)), Options => (c(0x68606C), c(0x3A3440)),
    };
    let ink = |a: f32| c(0x2A2430).alpha(a);
    let b = |x: f32, y: f32, w: f32, h: f32, r: f32, color: Color| el().size(w * z, h * z).radius(r * z).fill(color).absolute(x * z, y * z);
    let hit = |x: f32, y: f32, w: f32, h: f32| el().size(w * z, h * z).radius(3. * z).fill(accent().alpha(0.16)).border(1.3 * z, accent()).absolute(x * z, y * z);
    let line = |x: f32, y: f32, w: f32| b(x, y, w, 3., 1.5, ink(0.18));
    let mut all = el().size(160. * z, 100. * z).fill(back).clip_rounded(0.)
        .child(b(-20., 62., 120., 90., 45., c(0xFFFFFF).alpha(0.07))).child(b(80., 74., 120., 90., 45., c(0).alpha(0.14)))
        .child(b(24., 15., 112., 85., 5., c(0xFFFFFF)))
        .child(b(24., 15., 112., 11., 5., c(0xF1EDF2))).child(b(24., 21., 112., 5., 0., c(0xF1EDF2)))
        .child(b(29., 18.5, 4., 4., 1.2, title)).child(b(36., 19., 26., 3., 1.5, ink(0.35)));
    let (marks, at): (Vec<El>, (f32, f32)) = match what {
        Doc => (vec![b(33., 33., 44., 5., 2., ink(0.75)), line(33., 44., 92.), line(33., 51., 84.), hit(31., 57., 84., 9.), line(33., 60., 78.), line(33., 70., 90.), line(33., 77., 60.)], (106., 62.)),
        Sheet => {
            let mut m = vec![b(31., 32., 98., 9., 1., c(0xE3F4EA))];
            for r in 0..4 { let y = 35. + 12. * r as f32; for (x, w) in [(35., 22.), (70., 16.), (102., 18.)] { m.push(b(x, y, w, 3., 1.5, ink(if r == 0 { 0.5 } else { 0.2 }))); } m.push(b(31., y + 8., 98., 0.7, 0., ink(0.12))); }
            m.push(hit(31., 55., 98., 11.));
            (m, (110., 61.))
        }
        Mail => (vec![b(33., 33., 52., 4., 2., ink(0.7)), line(33., 43., 26.), line(33., 50., 88.), line(33., 57., 70.), b(33., 68., 26., 12., 3., c(0x2F6FED)), b(39., 72.5, 14., 3., 1.5, c(0xFFFFFF)), hit(31., 66., 30., 16.)], (52., 76.)),
        Slides => (vec![b(30., 32., 20., 13., 2., c(0xEDE8EF)), b(30., 49., 20., 13., 2., c(0xEDE8EF)), b(30., 66., 20., 13., 2., c(0xEDE8EF)), b(56., 32., 73., 50., 3., c(0x22304F)), b(63., 41., 40., 5., 2., c(0xFFFFFF)),
            b(63., 62., 6., 12., 1., c(0xFF8CC3)), b(73., 56., 6., 18., 1., c(0xFF8CC3)), b(83., 50., 6., 24., 1., c(0xFF8CC3)), hit(54., 30., 77., 54.)], (112., 66.)),
        Plan => {
            let mut m = Vec::new();
            for d in 0..5 { let x = 31. + 20. * d as f32; m.push(b(x + 3., 32., 11., 3., 1.5, ink(0.45))); for r in 0..3 { m.push(b(x, 39. + 15. * r as f32, 17., 12., 2., c(if (d * 2 + r) % 3 == 1 { 0xD6CBFB } else { 0xF3F0F5 }))); } }
            m.push(hit(70., 53., 19., 14.));
            (m, (82., 62.))
        }
        Shop => (vec![b(31., 33., 29., 26., 3., c(0xFFD9C9)), b(65., 33., 29., 26., 3., c(0xCFE0FF)), b(99., 33., 29., 26., 3., c(0xD5F1DE)), line(31., 63., 20.), line(65., 63., 20.), line(99., 63., 20.),
            b(31., 70., 13., 4., 2., ink(0.65)), b(65., 70., 13., 4., 2., ink(0.65)), b(99., 70., 13., 4., 2., ink(0.65)), hit(62., 30., 35., 48.)], (84., 66.)),
        Files => {
            let mut m = Vec::new();
            for r in 0..4 { let y = 33. + 12.5 * r as f32; m.push(b(33., y, 9., 7., 1.5, c(0xF6B73C))); m.push(b(47., y + 2., 34., 3., 1.5, ink(0.45))); m.push(b(112., y + 2., 14., 3., 1.5, ink(0.2))); }
            m.push(hit(30., 43., 99., 12.));
            (m, (92., 50.))
        }
        Options => {
            let mut m = Vec::new();
            for r in 0..4 { let y = 34. + 12. * r as f32; m.push(b(34., y, 36., 3., 1.5, ink(0.45))); m.push(b(112., y - 2., 13., 7., 3.5, if r == 1 { accent() } else { ink(0.2) })); m.push(b(if r == 1 { 118.5 } else { 112.8 }, y - 1.2, 5.4, 5.4, 2.7, c(0xFFFFFF))); }
            m.push(hit(108., 41., 21., 13.));
            (m, (120., 50.))
        }
    };
    all = all.children(marks);
    all.child(pointer(0, 17. * z).absolute(at.0 * z, at.1 * z))
}

/// The soft light at the top of Home.
pub(super) fn glow(width: f32, height: f32) -> El {
    use std::collections::HashMap;
    static MADE: std::sync::OnceLock<parking_lot::Mutex<HashMap<(u8, u8, u8), &'static rune::Pixels>>> = std::sync::OnceLock::new();
    let color = buadive_cursor::style::accent().light;
    let picture = *MADE.get_or_init(Default::default).lock().entry(color).or_insert_with(|| {
        let (w, h) = (240u32, 120u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 / w as f32 * 2. - 1., y as f32 / h as f32);
                let far = (dx * dx * 1.5 + dy * dy).sqrt().min(1.);
                let soft = 1. - far * far * (3. - 2. * far);
                rgba.extend([color.0, color.1, color.2, (soft * 62.) as u8]);
            }
        }
        Box::leak(Box::new(rune::Pixels::from_rgba(w, h, rgba)))
    });
    el().size(width, height).pixels(picture)
}
