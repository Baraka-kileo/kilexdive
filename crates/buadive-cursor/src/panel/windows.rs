//! Click-through layered window.
use anyhow::{anyhow, Result};
use std::cell::Cell;
use tiny_skia::Pixmap;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor, GetForegroundWindow, GetMessageExtraInfo,
    EnumWindows, GetClassNameW, GetWindowLongPtrW, GetWindowTextW, SetWindowLongPtrW, GWL_EXSTYLE,
    GetWindowRect, IsIconic, IsWindowVisible, LoadCursorW, PeekMessageW, SetCursor, IDC_HAND, MA_NOACTIVATE, WINDOW_EX_STYLE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_SETCURSOR,
    RegisterClassW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TranslateMessage, WindowFromPoint, GA_ROOT, GA_ROOTOWNER, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

unsafe extern "system" fn panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

thread_local! {
    /// Where the left button went down on a clickable panel of this thread, and the last whole click.
    static DOWN: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    static CLICK: Cell<Option<Press>> = const { Cell::new(None) };
}

/// Where the button went down and where it came up, on the screen.
type Press = ((i32, i32), (i32, i32));

/// The user's last click on a clickable panel of this thread, once.
pub(crate) fn take_click() -> Option<Press> {
    CLICK.take()
}

/// Where the mouse is, if this click message comes from the user: not from our own input, and not a
/// message that was only posted to the window.
fn users_mouse(hwnd: HWND) -> Option<(i32, i32)> {
    if unsafe { GetMessageExtraInfo() }.0 as usize == crate::input::OUR_CLICK {
        return None;
    }
    let (x, y) = crate::input::cursor_pos()?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some((x, y))
}

/// Buttons take clicks, but never the focus.
unsafe extern "system" fn clickable_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if let Ok(hand) = unsafe { LoadCursorW(None, IDC_HAND) } {
                unsafe { SetCursor(hand) };
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            DOWN.set(users_mouse(hwnd));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let (Some(down), Some(up)) = (DOWN.take(), users_mouse(hwnd)) {
                CLICK.set(Some((down, up)));
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Must be used only on the thread that created it.
pub(crate) struct Panel(HWND);

impl Panel {
    pub fn new(class: &str, title: &str) -> Result<Self> {
        Self::create(class, title, false)
    }

    /// A panel whose visible parts take clicks, see `take_click`. Clear parts let them through.
    pub fn clickable(class: &str, title: &str) -> Result<Self> {
        Self::create(class, title, true)
    }

    pub fn id(&self) -> isize {
        self.0.0 as isize
    }

    fn create(class: &str, title: &str, clickable: bool) -> Result<Self> {
        let (class, title) = (HSTRING::from(class), HSTRING::from(title));
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(if clickable { clickable_wnd_proc } else { panel_wnd_proc }),
                hInstance: hinstance.into(),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                    | if clickable { WINDOW_EX_STYLE(0) } else { WS_EX_TRANSPARENT },
                &class,
                &title,
                WS_POPUP,
                0,
                0,
                16,
                16,
                None,
                None,
                hinstance,
                None,
            )?;
            if hwnd.0.is_null() {
                return Err(anyhow!("CreateWindowExW for an overlay returned null"));
            }
            // Keep cursor and screen-annotation overlays out of AI observation captures.
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            let panel = Self(hwnd);
            panel.raise();
            Ok(panel)
        }
    }

    pub fn present(&self, x: i32, y: i32, pixmap: &Pixmap, opacity: f32) {
        present_layered(self.0, x, y, pixmap, opacity);
        crate::record::keep(self.0.0 as isize, x, y, pixmap, opacity, false);
    }

    /// Windows positions are in pixels, so the pixmap is shown as it is.
    pub fn present_scaled(&self, x: i32, y: i32, pixmap: &Pixmap, _scale: f32, opacity: f32) {
        self.present(x, y, pixmap, opacity);
    }

    /// Lets every click through to what is below, or takes them again.
    pub fn set_through(&self, through: bool) {
        unsafe {
            let old = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            let _ = SetWindowLongPtrW(self.0, GWL_EXSTYLE, if through { old | bit } else { old & !bit });
        }
    }

    pub fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.0,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_visible(&self, visible: bool) {
        crate::record::show(self.0.0 as isize, visible);
        unsafe {
            let _ = ShowWindow(self.0, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        crate::record::record_layer_gone(self.0.0 as isize);
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// `(left, top, right, bottom)` of the monitor nearest to a point.
pub(crate) fn monitor_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then(|| {
        let r = info.rcMonitor;
        (r.left, r.top, r.right, r.bottom)
    })
}

/// The part of that monitor without the taskbar.
pub(crate) fn work_area_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then(|| {
        let r = info.rcWork;
        (r.left, r.top, r.right, r.bottom)
    })
}

/// The name of the window the user works in, without the name of its program. Empty if there is none.
pub(crate) fn front_title() -> String {
    let mut name = [0u16; 300];
    let count = unsafe { GetWindowTextW(GetForegroundWindow(), &mut name) };
    let name = String::from_utf16_lossy(&name[..count.max(0) as usize]);
    name.rsplit_once(" - ").map_or(name.as_str(), |(page, _)| page).trim().to_owned()
}

/// Whether a window is a message of Windows at the bottom right of this work area.
fn is_toast(r: RECT, work: (i32, i32, i32, i32)) -> bool {
    let (wide, tall) = (r.right - r.left, r.bottom - r.top);
    // The calendar and the list of messages are higher, and cover the notes only while they are open.
    wide > 60 && tall > 30 && tall < (work.3 - work.1) * 6 / 10 && wide < (work.2 - work.0) / 2
        && (work.2 - r.right).abs() < 48 && r.bottom > work.3 - 90 && r.bottom <= work.3 + 30
}

/// The top of a message that Windows shows at the bottom right, in any language.
pub(crate) fn toast_top(work: (i32, i32, i32, i32)) -> Option<i32> {
    struct Look { work: (i32, i32, i32, i32), top: Option<i32> }
    unsafe extern "system" fn each(hwnd: HWND, to: LPARAM) -> BOOL {
        let look = unsafe { &mut *(to.0 as *mut Look) };
        unsafe {
            let mut class = [0u16; 64];
            let count = GetClassNameW(hwnd, &mut class).max(0) as usize;
            if !IsWindowVisible(hwnd).as_bool() || String::from_utf16_lossy(&class[..count]) != "Windows.UI.Core.CoreWindow" { return true.into(); }
            let mut hidden = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut hidden as *mut u32 as *mut core::ffi::c_void, 4);
            let mut r = RECT::default();
            if hidden == 0 && GetWindowRect(hwnd, &mut r).is_ok() && is_toast(r, look.work) {
                look.top = Some(look.top.map_or(r.top, |top| top.min(r.top)));
            }
        }
        true.into()
    }
    let mut look = Look { work, top: None };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut look as *mut Look as isize)) };
    look.top
}

#[test]
fn only_a_message_of_windows_moves_the_notes() {
    let work = (0, 0, 1920, 1032);
    let at = |left, top, right, bottom| RECT { left, top, right, bottom };
    assert!(is_toast(at(1536, 880, 1904, 1016), work));
    assert!(!is_toast(at(1536, 12, 1904, 1020), work), "the list of messages");
    assert!(!is_toast(at(0, 0, 1920, 1032), work) && !is_toast(at(600, 400, 1300, 1020), work));
}

/// Pixels per unit of size at a point, from the user's screen scaling.
pub(crate) fn unit_at(x: i32, y: i32) -> f32 {
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    let (mut across, mut down) = (96u32, 96u32);
    let read = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut across, &mut down) };
    if read.is_ok() { (across as f32 / 96.).clamp(1., 4.) } else { 1. }
}

/// Pixels to draw per unit of size.
pub(crate) fn density_at(x: i32, y: i32) -> f32 {
    unit_at(x, y)
}

/// `(left, top, right, bottom)` of the display with the window the user is working in.
pub fn active_monitor() -> (i32, i32, i32, i32) {
    let window = unsafe { GetForegroundWindow() };
    let mut r = RECT::default();
    let middle = (!window.0.is_null() && unsafe { GetWindowRect(window, &mut r) }.is_ok() && r.right - r.left > 40)
        .then(|| ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    let (x, y) = middle.or_else(crate::input::cursor_pos).unwrap_or((0, 0));
    monitor_at(x, y).unwrap_or((0, 0, 1280, 720))
}

/// False if the user turned animations off in Windows.
pub(crate) fn animations_on() -> bool {
    let mut on = 1i32;
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut i32 as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on != 0
}

/// Whether the left button is down, or was pressed since the last call.
pub(crate) fn left_pressed() -> bool {
    (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8001) != 0
}

/// Whether the left button is down now. Unlike `left_pressed` it takes nothing from the next one who asks.
pub(crate) fn left_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0
}

/// The window at a point, and the main window it belongs to. Our own see-through panels do not count.
pub(crate) fn window_at(x: i32, y: i32) -> Option<(isize, isize)> {
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.0.is_null() {
            return None;
        }
        Some((GetAncestor(hit, GA_ROOT).0 as isize, GetAncestor(hit, GA_ROOTOWNER).0 as isize))
    }
}

/// Where a window is now. `None` once it is closed, hidden or minimised.
pub(crate) fn window_place(window: isize) -> Option<(i32, i32, i32, i32)> {
    let hwnd = HWND(window as *mut core::ffi::c_void);
    let mut r = RECT::default();
    unsafe {
        let there = IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok();
        there.then_some((r.left, r.top, r.right, r.bottom))
    }
}

pub(crate) fn escape_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
}

fn present_layered(hwnd: HWND, screen_x: i32, screen_y: i32, pixmap: &Pixmap, opacity: f32) {
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return;
        };
        if bits_ptr.is_null() {
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(mem_dc);
            return;
        }

        // Convert premultiplied RGBA (tiny-skia) -> premultiplied BGRA (Win32 UpdateLayeredWindow)
        let src = pixmap.data();
        let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (w * h * 4) as usize);
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = s[3]; // A
        }

        let old = SelectObject(mem_dc, hbmp);
        let dst_pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        let size = SIZE { cx: w, cy: h };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (255. * opacity).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst_pt),
            Some(&size),
            mem_dc,
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
    }
}

pub(crate) fn pump_messages() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
