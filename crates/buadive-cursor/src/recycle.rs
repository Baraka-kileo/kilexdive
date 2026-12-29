//! Moves files to the Recycle Bin, where the user can still get them back.
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MOST: usize = 50;

/// Checks every path before anything is moved: whole paths of existing files, no folders.
fn checked(paths: &[String]) -> Result<Vec<PathBuf>> {
    ensure!(!paths.is_empty(), "No files given. Use list_files and pass the full paths.");
    ensure!(paths.len() <= MOST, "At most {MOST} files at once.");
    let mut files = Vec::new();
    for path in paths {
        let file = Path::new(path.trim());
        ensure!(file.is_absolute() && !path.contains(['*', '?', '\0']), "Not a full path: {path}");
        ensure!(file.exists(), "This file does not exist: {path}");
        ensure!(file.is_file(), "This is a folder, not a file: {path}");
        files.push(PathBuf::from(file.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR)));
    }
    Ok(files)
}

/// Moves the files and returns their total size in bytes.
pub fn recycle_files(paths: &[String]) -> Result<u64> {
    let files = checked(paths)?;
    let size = files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    to_bin(&files)?;
    if let Some(left) = files.iter().find(|f| f.exists()) {
        anyhow::bail!("Windows did not move {}. It may be open in another program.", left.display());
    }
    Ok(size)
}

#[cfg(windows)]
fn to_bin(files: &[PathBuf]) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    use windows::core::PCWSTR;
    let mut from: Vec<u16> = Vec::new();
    for file in files {
        from.extend(file.as_os_str().encode_wide());
        from.push(0);
    }
    from.push(0);
    // Windows still asks when a file is too big for the bin and would be gone for good.
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    let mut job = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut job) };
    ensure!(code == 0, "Windows could not move the files (code {code}).");
    Ok(())
}

#[cfg(not(windows))]
fn to_bin(_: &[PathBuf]) -> Result<()> {
    anyhow::bail!("Moving files to the bin works on Windows only. Use Finder.")
}

/// A file that was moved away and can be moved back.
#[derive(Debug, Clone, PartialEq)]
pub struct Binned {
    /// Where it is now, and where it was.
    now: PathBuf,
    home: PathBuf,
    /// The note that Windows keeps about it in the bin.
    note: PathBuf,
}

/// Where these files are in the Recycle Bin, if every one of them went there after `since`. A drive
/// without a bin gives `None`, because then nothing can bring them back.
pub fn find_binned(paths: &[String], since: SystemTime) -> Option<Vec<Binned>> {
    let since = since.checked_sub(Duration::from_secs(2))?;
    // The same folder can be written in several ways.
    let place = |file: &Path| Some((file.parent()?.canonicalize().ok()?, file.file_name()?.to_string_lossy().to_lowercase()));
    let mut found = Vec::new();
    let mut looked: Vec<(PathBuf, Vec<(PathBuf, PathBuf)>)> = Vec::new();
    for path in paths {
        let home = PathBuf::from(path.trim().replace('/', std::path::MAIN_SEPARATOR_STR));
        let bin = home.ancestors().last()?.join("$Recycle.Bin");
        let at = looked.iter().position(|(b, _)| *b == bin).unwrap_or_else(|| {
            looked.push((bin.clone(), notes_in(&bin, since)));
            looked.len() - 1
        });
        let wanted = place(&home)?;
        let (note, _) = looked[at].1.iter().find(|(_, was)| place(was).as_ref() == Some(&wanted))?;
        let name = note.file_name()?.to_str()?;
        let now = note.with_file_name(format!("$R{}", name.get(2..)?));
        if !now.is_file() {
            return None;
        }
        found.push(Binned { now, home, note: note.clone() });
    }
    (!found.is_empty()).then_some(found)
}

/// The notes in a bin that are newer than `since`, each with the path the file had. Newest first.
fn notes_in(bin: &Path, since: SystemTime) -> Vec<(PathBuf, PathBuf)> {
    let list = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut notes: Vec<_> = list(bin).flat_map(|user| list(&user.path()).collect::<Vec<_>>())
        .filter(|e| e.file_name().to_string_lossy().starts_with("$I"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok().filter(|t| *t >= since)?, e.path())))
        .collect();
    notes.sort_by(|a, b| b.0.cmp(&a.0));
    notes.into_iter().filter_map(|(_, note)| Some((note.clone(), old_path(&std::fs::read(note).ok()?)?))).collect()
}

/// Reads the path from a note: version, size and time of 8 bytes each, then the path in UTF-16. Since
/// Windows 10 its length stands before it.
fn old_path(note: &[u8]) -> Option<PathBuf> {
    let text = match note.first()? {
        1 => note.get(24..)?,
        2 => note.get(28..)?,
        _ => return None,
    };
    let units: Vec<u16> = text.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|c| *c != 0).collect();
    (!units.is_empty()).then(|| PathBuf::from(String::from_utf16_lossy(&units)))
}

/// Moves the files back to where they were. Returns how many, and never replaces another file.
pub fn put_back(files: &[Binned]) -> usize {
    files.iter().filter(|f| {
        let free = !f.home.exists() && f.home.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok());
        let back = free && std::fs::rename(&f.now, &f.home).is_ok();
        if back {
            let _ = std::fs::remove_file(&f.note);
        }
        back
    }).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_paths_of_real_files_are_taken() {
        let dir = std::env::temp_dir();
        let missing = dir.join("buadive-not-here.tmp").to_string_lossy().into_owned();
        for bad in ["setup.exe".to_string(), missing, dir.to_string_lossy().into_owned()] {
            assert!(checked(&[bad.clone()]).is_err(), "{bad}");
        }
        assert!(checked(&[]).is_err());
    }

    #[test]
    fn both_kinds_of_notes_are_read() {
        let path = r"C:\Users\me\Pictures\Café.png";
        let text: Vec<u8> = path.encode_utf16().chain([0, 7]).flat_map(u16::to_le_bytes).collect();
        let head = |version: u8| [vec![version], vec![0; 23]].concat();
        for note in [[head(1), text.clone()].concat(), [head(2), vec![24, 0, 0, 0], text.clone()].concat()] {
            assert_eq!(old_path(&note), Some(PathBuf::from(path)));
        }
        assert!(old_path(&[]).is_none() && old_path(&[2, 0]).is_none() && old_path(&head(9)).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn files_come_back_from_the_bin_and_replace_nothing() {
        let dir = std::env::temp_dir().join(format!("buadive-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<String> = ["one.txt", "Zwei ü.txt"].iter().map(|n| dir.join(n).to_string_lossy().into_owned()).collect();
        let since = SystemTime::now();
        for file in &files {
            std::fs::write(file, file).unwrap();
        }
        assert!(find_binned(&files, since).is_none(), "they are not in the bin");
        recycle_files(&files).unwrap();
        let binned = find_binned(&files, since).unwrap();
        // Somebody made a new file with the first name.
        std::fs::write(&files[0], "new").unwrap();
        assert_eq!(put_back(&binned), 1);
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "new");
        std::fs::remove_file(&files[0]).unwrap();
        assert_eq!(put_back(&binned[..1]), 1);
        for file in &files {
            assert_eq!(&std::fs::read_to_string(file).unwrap(), file);
        }
        assert!(binned.iter().all(|b| !b.note.exists()));
        assert_eq!(put_back(&binned), 0, "only once");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_goes_to_the_bin() {
        let file = std::env::temp_dir().join(format!("buadive-bin-{}.tmp", std::process::id()));
        std::fs::write(&file, b"12345").unwrap();
        assert_eq!(recycle_files(&[file.to_string_lossy().into_owned()]).unwrap(), 5);
        assert!(!file.exists());
    }
}
