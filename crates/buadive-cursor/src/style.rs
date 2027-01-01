//! The colour and text size of everything drawn on the screen, as chosen in Settings.
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

type Rgb = (u8, u8, u8);

/// One choice of colour: its name, the colour itself, and a lighter and a darker one for the face.
pub struct Accent {
    pub name: &'static str,
    pub main: Rgb,
    pub light: Rgb,
    pub deep: Rgb,
}

pub static ACCENTS: [Accent; 6] = [
    Accent { name: "Pink", main: (229, 53, 143), light: (247, 104, 176), deep: (212, 38, 128) },
    Accent { name: "Purple", main: (139, 92, 246), light: (172, 138, 252), deep: (118, 68, 226) },
    Accent { name: "Blue", main: (37, 124, 235), light: (92, 164, 250), deep: (24, 100, 208) },
    Accent { name: "Green", main: (18, 156, 104), light: (62, 194, 142), deep: (10, 130, 86) },
    Accent { name: "Orange", main: (232, 98, 30), light: (250, 146, 82), deep: (208, 78, 16) },
    Accent { name: "Plain", main: (52, 52, 58), light: (236, 236, 240), deep: (30, 30, 34) },
];

static CHOSEN: AtomicUsize = AtomicUsize::new(0);
static LARGE: AtomicBool = AtomicBool::new(false);
/// Size, shape and click effect of the pointer, as numbers from the settings.
static POINTER: [AtomicU8; 3] = [AtomicU8::new(1), AtomicU8::new(0), AtomicU8::new(0)];

/// The choices in Settings. The place in each list is the number that is saved.
pub static POINTER_SIZES: [&str; 4] = ["Small", "Normal", "Large", "Huge"];
pub static POINTER_SHAPES: [&str; 4] = ["Arrow", "Dot", "Ring", "Pen"];
pub static CLICK_EFFECTS: [&str; 4] = ["Ripple", "Ring", "Spark", "None"];

/// How the pointer looks while it points and clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Arrow,
    Dot,
    Ring,
    Pen,
}

/// What a click looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Ripple,
    Ring,
    Spark,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointerLook {
    pub scale: f32,
    pub form: Form,
    pub effect: Effect,
    /// Which of `ACCENTS`.
    pub color: usize,
}

impl PointerLook {
    /// Unknown numbers give the normal size, the arrow and the ripple.
    fn of(size: u8, shape: u8, effect: u8, color: usize) -> Self {
        Self {
            scale: [0.6, 0.85, 1.3, 1.9].get(usize::from(size)).copied().unwrap_or(0.85),
            form: [Form::Arrow, Form::Dot, Form::Ring, Form::Pen].get(usize::from(shape)).copied().unwrap_or(Form::Arrow),
            effect: [Effect::Ripple, Effect::Ring, Effect::Spark, Effect::None].get(usize::from(effect)).copied().unwrap_or(Effect::Ripple),
            color,
        }
    }
}

/// Which of `ACCENTS` has this name. Pink if none has.
pub fn accent_index(name: &str) -> usize {
    ACCENTS.iter().position(|a| a.name.eq_ignore_ascii_case(name)).unwrap_or(0)
}

/// Used from the next frame on.
pub fn set_look(accent: &str, large_text: bool) {
    CHOSEN.store(accent_index(accent), Ordering::Relaxed);
    LARGE.store(large_text, Ordering::Relaxed);
}

/// Places in `POINTER_SIZES`, `POINTER_SHAPES` and `CLICK_EFFECTS`. Used from the next frame on.
pub fn set_pointer_look(size: u8, shape: u8, effect: u8) {
    for (saved, new) in POINTER.iter().zip([size, shape, effect]) {
        saved.store(new, Ordering::Relaxed);
    }
}

pub(crate) fn pointer_look() -> PointerLook {
    let [size, shape, effect] = POINTER.each_ref().map(|v| v.load(Ordering::Relaxed));
    PointerLook::of(size, shape, effect, CHOSEN.load(Ordering::Relaxed))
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

#[test]
fn pointer_sizes_grow_and_unknown_numbers_fall_back() {
    let scale = |size| PointerLook::of(size, 0, 0, 0).scale;
    assert!(scale(0) < scale(1) && scale(1) < scale(2) && scale(2) < scale(3));
    assert_eq!(PointerLook::of(99, 99, 99, 0), PointerLook::of(1, 0, 0, 0));
    let last = PointerLook::of(3, 3, 3, 0);
    assert_eq!((last.form, last.effect), (Form::Pen, Effect::None));
}
