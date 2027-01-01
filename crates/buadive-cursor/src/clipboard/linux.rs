use super::*;

/// Only words are kept here.
pub(super) type Kept = Option<String>;

pub(super) fn keep() -> Option<Kept> {
    Some(clipboard().ok()?.get_text().ok())
}

pub(super) fn give_back(kept: Kept) -> Result<()> {
    match kept {
        Some(text) => clipboard_write_text(&text),
        None => clipboard()?.clear().context("failed to give the clipboard back"),
    }
}

pub(super) fn count() -> u32 {
    0
}

pub(super) fn write_files(paths: &[PathBuf]) -> Result<()> {
    clipboard()?.set().file_list(paths)?;
    Ok(())
}
