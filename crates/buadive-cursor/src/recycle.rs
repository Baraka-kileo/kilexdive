//! Moves files to the Recycle Bin, where the user can still get them back.
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};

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

    #[cfg(windows)]
    #[test]
    fn a_file_goes_to_the_bin() {
        let file = std::env::temp_dir().join(format!("buadive-bin-{}.tmp", std::process::id()));
        std::fs::write(&file, b"12345").unwrap();
        assert_eq!(recycle_files(&[file.to_string_lossy().into_owned()]).unwrap(), 5);
        assert!(!file.exists());
    }
}
