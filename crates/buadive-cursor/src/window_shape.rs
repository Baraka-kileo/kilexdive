//! What kind of window one is, and making it as large as its screen.

/// Left, top, right and bottom for each place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowShape {
    pub can_maximise: bool,
    pub can_resize: bool,
    pub maximised: bool,
    pub minimised: bool,
    pub tool: bool,
    pub dialog: bool,
    /// Kept by Windows but not shown, like a closed Store app.
    pub hidden: bool,
    /// A window of this program.
    pub ours: bool,
    pub rect: [i32; 4],
    /// The screen without the taskbar, and all of it.
    pub work: [i32; 4],
    pub monitor: [i32; 4],
}

#[cfg(windows)]
mod platform {
    use super::WindowShape;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsZoomed, ShowWindow, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, SW_MAXIMIZE, WS_EX_DLGMODALFRAME, WS_EX_TOOLWINDOW,
        WS_MAXIMIZEBOX, WS_THICKFRAME,
    };

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(window: isize, attribute: u32, value: *mut u32, size: u32) -> i32;
    }

    const CLOAKED: u32 = 14;

    fn handle(window: isize) -> HWND {
        HWND(window as *mut core::ffi::c_void)
    }

    fn sides(r: RECT) -> [i32; 4] {
        [r.left, r.top, r.right, r.bottom]
    }

    pub fn window_shape(window: isize) -> Option<WindowShape> {
        let hwnd = handle(window);
        unsafe {
            if !IsWindow(hwnd).as_bool() {
                return None;
            }
            let (style, extra) = (GetWindowLongW(hwnd, GWL_STYLE) as u32, GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
            let mut class = [0u16; 16];
            let length = GetClassNameW(hwnd, &mut class) as usize;
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).ok()?;
            let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool() {
                return None;
            }
            let mut cloaked = 0u32;
            let asked = DwmGetWindowAttribute(window, CLOAKED, &mut cloaked, 4);
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut process));
            Some(WindowShape {
                can_maximise: style & WS_MAXIMIZEBOX.0 != 0,
                can_resize: style & WS_THICKFRAME.0 != 0,
                maximised: IsZoomed(hwnd).as_bool(),
                minimised: IsIconic(hwnd).as_bool(),
                tool: extra & WS_EX_TOOLWINDOW.0 != 0,
                dialog: String::from_utf16_lossy(&class[..length]) == "#32770"
                    || extra & WS_EX_DLGMODALFRAME.0 != 0
                    || GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.0.is_null()),
                hidden: asked == 0 && cloaked != 0,
                ours: process == std::process::id(),
                rect: sides(rect),
                work: sides(screen.rcWork),
                monitor: sides(screen.rcMonitor),
            })
        }
    }

    /// Makes the window large on its own screen and waits only until its size stays the same.
    pub fn maximise_and_settle(window: isize) -> bool {
        let hwnd = handle(window);
        let started = Instant::now();
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            let mut last = RECT::default();
            while started.elapsed() < Duration::from_millis(400) {
                std::thread::sleep(Duration::from_millis(15));
                let mut now = RECT::default();
                let _ = GetWindowRect(hwnd, &mut now);
                if IsZoomed(hwnd).as_bool() {
                    if now == last {
                        return true;
                    }
                } else if started.elapsed() > Duration::from_millis(100) {
                    // Windows of an administrator ignore us.
                    return false;
                }
                last = now;
            }
            IsZoomed(hwnd).as_bool()
        }
    }
}

/// Not built for the Mac: windows keep the size they have.
#[cfg(not(windows))]
mod platform {
    pub fn window_shape(_: isize) -> Option<super::WindowShape> { None }
    pub fn maximise_and_settle(_: isize) -> bool { false }
}

pub use platform::{maximise_and_settle, window_shape};
