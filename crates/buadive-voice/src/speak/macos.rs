//! The voice chosen in System Settings, through the `say` command that comes with macOS.
use super::sound::Sound;
use anyhow::Result;
use std::process::{Child, Command, Stdio};

/// Only the voice of the system for now.
pub(super) const PLAYS_SOUND: bool = false;

/// `say` plays its sound itself.
pub(super) struct Basic;

impl Basic {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }

    pub fn sound(&mut self, _text: &str, _rate: f32) -> Result<Sound> {
        anyhow::bail!("not on a Mac yet")
    }
}

pub(super) struct Voice(Option<Child>);

impl Voice {
    pub fn new() -> Result<Self> {
        Ok(Self(None))
    }

    pub fn start(&mut self, text: &str) -> Result<()> {
        // After "--" a text can never be read as an option.
        let child = Command::new("/usr/bin/say")
            .arg("-r")
            .arg(((175. * super::speaking_rate()) as u32).to_string())
            .arg("--")
            .arg(text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.0 = Some(child);
        Ok(())
    }

    pub fn play(&mut self, _wav: &[u8]) -> Result<()> {
        anyhow::bail!("not on a Mac yet")
    }

    pub fn busy(&mut self) -> bool {
        self.0.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(super) fn low_priority(_on: bool) {}

pub(super) fn high_priority() {}

pub(super) fn memory_is_short() -> bool {
    true
}

/// Esc during a job already arrives as a cancel.
pub(super) fn escape_down() -> bool {
    false
}
