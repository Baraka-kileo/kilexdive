use anyhow::{bail, Result};
use std::path::Path;

pub(super) fn record(
    _region: (i32, i32, i32, i32),
    _size: (i32, i32),
    _seconds: f32,
    _to: &Path,
    _stopped: &dyn Fn() -> bool,
) -> Result<()> {
    bail!("Recording the screen is not available on this system yet")
}
