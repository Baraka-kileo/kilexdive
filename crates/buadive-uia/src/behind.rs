//! What the user works in while they write in our own window. A question about it is answered without
//! bringing it forward: it is read and photographed where it is, and comes to the front only for a step that
//! has to click or type there.
use crate::types::WindowInfo;

#[cfg(windows)]
static BEHIND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The window to look at while ours is in front. `None` ends it.
pub fn set_behind(window: Option<isize>) {
    #[cfg(windows)]
    BEHIND.store(window.unwrap_or(0), std::sync::atomic::Ordering::SeqCst);
    #[cfg(not(windows))]
    let _ = window;
}

/// Whether a window of ours is the one where tasks are typed, and not the bar.
pub fn is_chat_window(window: &WindowInfo) -> bool {
    let title = window.title.trim().to_lowercase();
    crate::is_self_window(window) && !["notch", "bubble", "buttons", "cursor", "annotations", "lens"].iter().any(|part| title.contains(part))
}

/// The window behind ours, as long as ours is in front and the other one can be seen in full.
pub fn behind() -> Option<WindowInfo> {
    #[cfg(windows)]
    {
        let id = BEHIND.load(std::sync::atomic::Ordering::SeqCst);
        if id == 0 || !crate::foreground_window().is_some_and(|w| is_chat_window(&w)) { return None; }
        let mut window = crate::engine::window_info_from_hwnd(windows::Win32::Foundation::HWND(id as *mut _), false);
        if window.hwnd != id || window.is_minimized || window.rect.is_empty() || crate::is_self_window(&window) { return None; }
        // For the task it is the one in use.
        window.is_foreground = true;
        Some(window)
    }
    #[cfg(not(windows))]
    None
}

/// The window the user works in: the one in front, or the one behind ours.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn work_window() -> Option<WindowInfo> { behind().or_else(crate::foreground_window) }

#[test]
fn only_the_window_with_the_chat_keeps_the_others_behind_it() {
    let window = |process: &str, title: &str| WindowInfo { process_name: process.into(), title: title.into(), ..Default::default() };
    assert!(is_chat_window(&window("buadive.exe", "Doable")) && is_chat_window(&window("buadive.exe", "BUA Dive")));
    assert!(!is_chat_window(&window("buadive.exe", "BUADive Dynamic Notch")) && !is_chat_window(&window("notepad.exe", "Doable plan")));
    assert!(behind().is_none(), "nothing was said to be behind");
}
