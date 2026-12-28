//! Follows a thing on the screen in small grey pictures. Being built: for now nothing is held on to.
/// Left, top, right and bottom in screen pixels.
pub type Edges = (i32, i32, i32, i32);

/// A small grey picture of part of the screen.
#[derive(Debug, Clone)]
pub struct Gray {
    pub data: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub area: Edges,
}

impl Gray {
    pub fn from_bgra(bgra: &[u8], width: usize, height: usize, area: Edges) -> Option<Self> {
        if width == 0 || height == 0 || bgra.len() < width * height * 4 {
            return None;
        }
        let data = bgra.chunks_exact(4).take(width * height)
            .map(|p| ((u32::from(p[0]) * 29 + u32::from(p[1]) * 150 + u32::from(p[2]) * 77) >> 8) as u8).collect();
        Some(Self { data, width, height, area })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seen {
    At { x: f32, y: f32, w: f32, h: f32 },
    Unsure,
    Lost,
}

pub struct Tracker;

impl Tracker {
    pub fn new(_picture: &Gray, _target: Edges) -> Option<Self> {
        None
    }

    pub fn step(&mut self, _picture: &Gray) -> Seen {
        Seen::Lost
    }

    pub fn look_in(&self, screen: Edges) -> Edges {
        screen
    }

    pub fn refind(&mut self, _picture: &Gray) -> Seen {
        Seen::Lost
    }
}
