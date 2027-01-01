//! Linux has no voice for spoken answers yet. Answers still show on the screen.
use super::sound::Sound;
use anyhow::Result;

pub(super) const PLAYS_SOUND: bool = false;

pub(super) struct Basic;

impl Basic {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }

    pub fn sound(&mut self, _text: &str, _rate: f32) -> Result<Sound> {
        anyhow::bail!("no voice on Linux yet")
    }
}

pub(super) struct Voice;

impl Voice {
    pub fn new() -> Result<Self> {
        anyhow::bail!("no voice on Linux yet")
    }

    pub fn start(&mut self, _text: &str) -> Result<()> {
        anyhow::bail!("no voice on Linux yet")
    }

    pub fn play(&mut self, _wav: &[u8]) -> Result<()> {
        anyhow::bail!("no voice on Linux yet")
    }

    pub fn busy(&mut self) -> bool {
        false
    }

    pub fn stop(&mut self) {}
}

pub(super) fn low_priority(_on: bool) {}

pub(super) fn high_priority() {}

/// Esc during a job already arrives as a cancel.
pub(super) fn escape_down() -> bool {
    false
}
