use anyhow::{Context, Result};
use std::path::PathBuf;

pub(super) type Kept = Option<String>;

pub(super) fn keep() -> Option<Kept> {
    Some(arboard::Clipboard::new().ok()?.get_text().ok())
}

pub(super) fn give_back(kept: Kept) -> Result<()> {
    let mut clipboard = arboard::Clipboard::new().context("failed to open the clipboard")?;
    match kept {
        Some(text) => clipboard.set_text(text),
        None => clipboard.clear(),
    }
    .context("failed to give the clipboard back")
}

pub(super) fn count() -> u32 {
    0
}

pub(super) fn write_files(paths: &[PathBuf]) -> Result<()> {
    arboard::Clipboard::new()
        .context("failed to open the clipboard")?
        .set()
        .file_list(paths)
        .context("failed to copy files to the clipboard")
}
