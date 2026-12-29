//! `CF_HDROP` file copies, identical to Ctrl+C in File Explorer.
use anyhow::{anyhow, Result};
use std::ffi::c_void;
use std::path::PathBuf;

const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;

#[repr(C)]
struct DropFilesHeader {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(hwnd_new_owner: *mut c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(u_format: u32, h_mem: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardData(u_format: u32) -> *mut c_void;
    fn GetClipboardSequenceNumber() -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
    fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(h_mem: *mut c_void) -> i32;
    fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
    fn GlobalSize(h_mem: *mut c_void) -> usize;
}

/// The number of each form and its bytes.
pub(super) type Kept = Vec<(u32, Vec<u8>)>;

/// More than this is not copied, since it would take too long.
const MOST_KEPT: usize = 64 << 20;

/// Forms that hold a drawing object instead of memory. Windows makes the usual ones again from the others.
fn is_memory(format: u32) -> bool {
    !matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8F | 0x200..=0x3FF)
}

/// Another program may have it open for a moment.
fn open() -> bool {
    (0..12).any(|i| {
        if i > 0 { std::thread::sleep(std::time::Duration::from_millis(12)); }
        unsafe { OpenClipboard(std::ptr::null_mut()) != 0 }
    })
}

pub(super) fn keep() -> Option<Kept> {
    if !open() {
        return None;
    }
    let mut kept = Vec::new();
    let (mut format, mut total) = (0, 0);
    unsafe {
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            if !is_memory(format) {
                continue;
            }
            let data = GetClipboardData(format);
            let size = if data.is_null() { 0 } else { GlobalSize(data) };
            if size == 0 || total + size > MOST_KEPT {
                continue;
            }
            let from = GlobalLock(data) as *const u8;
            if !from.is_null() {
                kept.push((format, std::slice::from_raw_parts(from, size).to_vec()));
                total += size;
                GlobalUnlock(data);
            }
        }
        CloseClipboard();
    }
    Some(kept)
}

pub(super) fn give_back(kept: Kept) -> Result<()> {
    if !open() {
        return Err(anyhow!("OpenClipboard failed"));
    }
    unsafe {
        EmptyClipboard();
        for (format, bytes) in kept {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if memory.is_null() {
                continue;
            }
            let to = GlobalLock(memory) as *mut u8;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                GlobalUnlock(memory);
            }
            if to.is_null() || SetClipboardData(format, memory).is_null() {
                GlobalFree(memory);
            }
        }
        CloseClipboard();
    }
    Ok(())
}

pub(super) fn count() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub(super) fn write_files(resolved: &[PathBuf]) -> Result<()> {
    let payload = build_cf_hdrop_bytes(resolved);
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, payload.len());
        if hglobal.is_null() {
            return Err(anyhow!("GlobalAlloc failed for CF_HDROP"));
        }
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hglobal);
            return Err(anyhow!("GlobalLock failed for CF_HDROP"));
        }
        std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());
        GlobalUnlock(hglobal);

        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(hglobal);
            return Err(anyhow!("OpenClipboard failed"));
        }
        EmptyClipboard();
        let set_ok = !SetClipboardData(CF_HDROP, hglobal).is_null();
        CloseClipboard();
        if !set_ok {
            GlobalFree(hglobal);
            return Err(anyhow!("SetClipboardData(CF_HDROP) failed"));
        }
    }
    Ok(())
}

fn build_cf_hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let header_size = std::mem::size_of::<DropFilesHeader>();
    let mut utf16: Vec<u16> = Vec::new();
    for p in paths {
        utf16.extend(p.to_string_lossy().encode_utf16());
        utf16.push(0);
    }
    utf16.push(0); // double-NUL terminator

    let header = DropFilesHeader {
        p_files: header_size as u32,
        pt_x: 0,
        pt_y: 0,
        f_nc: 0,
        f_wide: 1,
    };
    let mut buf = Vec::with_capacity(header_size + utf16.len() * 2);
    let hdr_bytes = unsafe {
        std::slice::from_raw_parts((&header as *const DropFilesHeader) as *const u8, header_size)
    };
    buf.extend_from_slice(hdr_bytes);
    for unit in utf16 {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_comes_back_in_all_its_forms() {
        // Two texts, an own format, and what a paste of ours does in between.
        #[link(name = "user32")]
        unsafe extern "system" {
            fn RegisterClipboardFormatW(name: *const u16) -> u32;
        }
        let name: Vec<u16> = "BUADive test\0".encode_utf16().collect();
        let own = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        let wide: Vec<u8> = "before\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        give_back(vec![(13, wide.clone()), (own, vec![1, 2, 3, 4])]).unwrap();
        let kept = keep().unwrap();
        let at = count();
        give_back(vec![(13, "ours\0".encode_utf16().flat_map(u16::to_le_bytes).collect())]).unwrap();
        assert_ne!(count(), at);
        give_back(kept).unwrap();
        let now = keep().unwrap();
        let bytes = |format| now.iter().find(|(f, _)| *f == format).map(|(_, b)| b.clone()).unwrap();
        assert!(bytes(13).starts_with(&wide));
        assert!(bytes(own).starts_with(&[1, 2, 3, 4]));
        assert!(!is_memory(2) && is_memory(8) && is_memory(15));
    }

    #[test]
    fn builds_valid_utf16_cf_hdrop_buffer() {
        assert_eq!(std::mem::size_of::<DropFilesHeader>(), 20);
        let bytes = build_cf_hdrop_bytes(&[PathBuf::from(r"C:\Temp\a.txt")]);
        // 20-byte header + (13 chars + 1 NUL + 1 final NUL) * 2 = 50 bytes
        assert_eq!(bytes.len(), 50);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
        assert_eq!(i32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1);
        assert_eq!(&bytes[46..50], &[0, 0, 0, 0]);
    }
}
