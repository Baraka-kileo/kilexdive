use anyhow::{bail, Result};
use tiny_skia::Pixmap;

pub(super) fn take_photo() -> Result<Pixmap> {
    bail!("The camera is not available on this system yet")
}
