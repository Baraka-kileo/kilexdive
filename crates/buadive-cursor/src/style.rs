//! The colour and text size of everything drawn on the screen, as chosen in Settings.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

type Rgb = (u8, u8, u8);

/// One choice of colour: its name, the colour itself, and a lighter and a darker one for the face.
pub struct Accent {
    pub name: &'static str,
    pub main: Rgb,
    pub light: Rgb,
    pub deep: Rgb,
}

pub static ACCENTS: [Accent; 5] = [
    Accent { name: "Pink", main: (229, 53, 143), light: (247, 104, 176), deep: (212, 38, 128) },
    Accent { name: "Purple", main: (139, 92, 246), light: (172, 138, 252), deep: (118, 68, 226) },
    Accent { name: "Blue", main: (37, 124, 235), light: (92, 164, 250), deep: (24, 100, 208) },
    Accent { name: "Green", main: (18, 156, 104), light: (62, 194, 142), deep: (10, 130, 86) },
    Accent { name: "Orange", main: (232, 98, 30), light: (250, 146, 82), deep: (208, 78, 16) },
];

static CHOSEN: AtomicUsize = AtomicUsize::new(0);
static LARGE: AtomicBool = AtomicBool::new(false);
static POINTER: AtomicUsize = AtomicUsize::new(1);

/// Which of `ACCENTS` has this name. Pink if none has.
pub fn accent_index(name: &str) -> usize {
    ACCENTS.iter().position(|a| a.name.eq_ignore_ascii_case(name)).unwrap_or(0)
}

/// Used from the next frame on.
pub fn set_look(accent: &str, large_text: bool) {
    CHOSEN.store(accent_index(accent), Ordering::Relaxed);
    LARGE.store(large_text, Ordering::Relaxed);
}

/// 0 small, 1 normal, 2 large. Used from the next frame on.
pub fn set_pointer_size(size: u8) {
    POINTER.store(usize::from(size.min(2)), Ordering::Relaxed);
}

pub(crate) fn pointer_scale() -> f32 {
    [0.75, 1., 1.6][POINTER.load(Ordering::Relaxed)]
}

pub fn accent() -> &'static Accent {
    &ACCENTS[CHOSEN.load(Ordering::Relaxed)]
}

pub(crate) fn color(alpha: u8) -> tiny_skia::Color {
    let (r, g, b) = accent().main;
    tiny_skia::Color::from_rgba8(r, g, b, alpha)
}

/// How much bigger answers are than usual.
pub(crate) fn text_scale() -> f32 {
    if LARGE.load(Ordering::Relaxed) { 1.25 } else { 1. }
}

#[test]
fn an_unknown_colour_is_pink() {
    assert_eq!((accent_index("green"), accent_index("Pink"), accent_index("mauve")), (3, 0, 0));
}
