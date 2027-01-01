//! Win32 layered window, tray icon and hotkey behind the notch.
use super::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW, MonitorFromPoint,
    ScreenToClient, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, SetFocus, TrackMouseEvent, UnregisterHotKey, HOT_KEY_MODIFIERS,
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HTCLIENT,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDI_APPLICATION, MA_NOACTIVATE, MF_SEPARATOR, MF_STRING,
    MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_CHAR, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL, WM_RBUTTONUP,
    WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

pub(super) type Window = HWND;

const HOTKEY_TOGGLE_ID: i32 = 0xBD01;
const HOTKEY_LENS_ID: i32 = 0xBD03;
const TIMER_ANIM_ID: usize = 1;
const TIMER_KEEPALIVE_ID: usize = 2;
const TIMER_HOLD_ID: usize = 4;
const TRAY_ICON_ID: u32 = 0xBD02;
const WM_TRAY_ICON: u32 = WM_APP + 17;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const RELEASE_HOTKEY: u32 = WM_APP + 20;
const REBIND: u32 = WM_APP + 19;
const WAKE: u32 = WM_APP + 18;
static ACTIVE_KEY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static LENS_KEY_ACTIVE: AtomicBool = AtomicBool::new(false);
static NOTCH_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

static HELD_CHORD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The microphone was off before the keys were held, so letting go turns it off again. It stays on for a question.
static HOLD_STARTED_MIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn chord_down(chord: u32, down: impl Fn(i32) -> bool) -> bool {
    let mods = chord & 0xffff;
    down((chord >> 16) as i32)
        && (mods & MOD_CONTROL.0 == 0 || down(0x11))
        && (mods & MOD_SHIFT.0 == 0 || down(0x10))
        && (mods & MOD_ALT.0 == 0 || down(0x12))
}

#[test]
fn releasing_any_required_key_finishes_a_hold() {
    let chord = (0x20 << 16) | MOD_ALT.0 | MOD_SHIFT.0;
    for released in [0x20, 0x12, 0x10] {
        assert!(!chord_down(chord, |vk| vk != released));
    }
    assert!(chord_down(chord, |vk| vk != 0x11));
}

/// Left, top, right and bottom of a display.
type Display = (i32, i32, i32, i32);
/// Where the notch is, and another display the user works on, with the time that was first seen.
static DISPLAY: parking_lot::Mutex<(Display, Option<(Display, Instant)>)> =
    parking_lot::Mutex::new(((0, 0, 1280, 720), None));
/// The user has to stay on another display this long before the notch goes there.
const MOVE_AFTER: Duration = Duration::from_millis(500);

/// The display at a point, or the closest one.
fn display_at(x: i32, y: i32) -> Option<Display> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then(|| {
        let r = info.rcMonitor;
        (r.left, r.top, r.right, r.bottom)
    })
}

/// The top and bottom of a display without the taskbar.
fn work_area(display: Display) -> (i32, i32) {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let middle = POINT { x: (display.0 + display.2) / 2, y: (display.1 + display.3) / 2 };
    let monitor = unsafe { MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        (info.rcWork.top, info.rcWork.bottom)
    } else {
        (display.1, display.3)
    }
}

/// The top of the notch. At the bottom it grows upwards.
fn notch_top(display: Display, work: (i32, i32), height: i32, scale: f32, place: Place) -> i32 {
    let gap = ((compact::GAP + (FLOATING_GAP - compact::GAP) * place.lift) * scale).round() as i32;
    if place.bottom {
        (work.1 - height - gap).max(work.0)
    } else {
        // Close to the edge it may lie over a taskbar at the top, floating it does not.
        display.1 + ((work.0 - display.1) as f32 * place.lift).round() as i32 + gap
    }
}

#[test]
fn the_notch_keeps_clear_of_the_taskbar_and_grows_upwards_at_the_bottom() {
    let screen = (-1920, -1080, 0, 0);
    let at = |work, height, lift, bottom| notch_top(screen, work, height, 1., Place { lift, bottom });
    assert_eq!(at((-1040, 0), 42, 0., false), -1074);
    assert_eq!(at((-1040, 0), 42, 1., false), -1030, "below a taskbar at the top");
    assert_eq!(at((-1080, -40), 42, 1., true), -92);
    assert_eq!(at((-1080, -40), 300, 1., true), -350);
    assert_eq!(at((-1080, -780), 340, 1., true), -1080, "never above the screen");
}

/// Pixels per unit on a display, small enough for the widest notch.
fn display_scale(display: Display) -> f32 {
    let middle = POINT { x: (display.0 + display.2) / 2, y: (display.1 + display.3) / 2 };
    let (mut across, mut down) = (96u32, 96u32);
    let read = unsafe {
        let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut across, &mut down)
    };
    let scale = if read.is_ok() { across as f32 / 96. } else { 1. };
    scale.clamp(1., 2.5).min(((display.2 - display.0 - 32) as f32 / compact::MAX_W).max(1.))
}

/// Where the notch should be now, given the display the user works on.
fn next_display(
    (at, waiting): (Display, Option<(Display, Instant)>), seen: Display, now: Instant,
) -> (Display, Option<(Display, Instant)>) {
    match waiting {
        _ if seen == at => (at, None),
        Some((display, since)) if display == seen => {
            if now.saturating_duration_since(since) >= MOVE_AFTER { (seen, None) } else { (at, waiting) }
        }
        _ => (at, Some((seen, now))),
    }
}

/// Moves the notch to the display the user works on. It stays where it is while nothing happens.
pub(super) fn follow_display(st: &mut NotchWindowState, active: bool) {
    if !active {
        return;
    }
    let mut display = DISPLAY.lock();
    let before = display.0;
    *display = next_display(*display, buadive_cursor::active_monitor(), Instant::now());
    if display.0 != before {
        st.scale = display_scale(display.0);
    }
}

/// The middle of the notch where it was drawn last.
static MIDDLE: parking_lot::Mutex<Option<(i32, i32)>> = parking_lot::Mutex::new(None);

/// The middle of the notch.
pub(super) fn home() -> (i32, i32) {
    let middle = *MIDDLE.lock();
    middle.unwrap_or_else(|| {
        let (left, top, right, _) = DISPLAY.lock().0;
        ((left + right) / 2, top + 26)
    })
}

#[test]
fn the_notch_follows_only_after_a_moment_on_another_display() {
    let (main, left) = ((0, 0, 1920, 1080), (-1920, -200, 0, 880));
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let glance = next_display((main, None), left, start);
    assert_eq!(glance.0, main);
    assert_eq!(next_display(glance, main, after(300)), (main, None), "a glance does not move it");
    assert_eq!(next_display(glance, left, after(400)).0, main);
    assert_eq!(next_display(glance, left, after(600)), (left, None));
}

pub fn release_shortcut() {
    let raw = NOTCH_HWND.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                HWND(raw as *mut _),
                RELEASE_HOTKEY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub fn wake() {
    let raw = NOTCH_HWND.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                HWND(raw as *mut _),
                WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub(super) fn run_notch_window(shared: Arc<NotchShared>) -> Result<()> {
    // Point 0, 0 is always on the main display.
    let display = display_at(0, 0).unwrap_or((0, 0, 1280, 720));
    *DISPLAY.lock() = (display, None);
    let init_x = (display.0 + display.2 - compact::REST[0] as i32) / 2;

    let hwnd = unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("BUADiveDynamicNotchClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(notch_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("BUADive Dynamic Notch"),
            WS_POPUP,
            init_x,
            display.1,
            compact::REST[0] as i32,
            compact::REST[1] as i32,
            None,
            None,
            hinstance,
            None,
        )?;
        if hwnd.0.is_null() {
            return Err(anyhow!("CreateWindowExW for Dynamic Notch returned null"));
        }
        // Exclude the Dynamic Notch from desktop screenshots sent to AI models.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

        let (hotkey_str, lens_hotkey_str) = {
            let c = shared.config.read();
            (c.hotkeys.toggle_notch.clone(), c.hotkeys.dive_lens.clone())
        };
        if let Ok((mods, vk)) = parse_hotkey(&hotkey_str) {
            if RegisterHotKey(hwnd, HOTKEY_TOGGLE_ID, mods | MOD_NOREPEAT, vk).is_ok() {
                ACTIVE_KEY.store(HOTKEY_TOGGLE_ID, Ordering::Release);
            } else {
                tracing::warn!(
                    "Shortcut {hotkey_str} unavailable. Click the notch or change it in Controls."
                );
            }
        }
        if let Ok((mods, vk)) = parse_hotkey(&lens_hotkey_str) {
            if RegisterHotKey(hwnd, HOTKEY_LENS_ID, mods | MOD_NOREPEAT, vk).is_ok() {
                LENS_KEY_ACTIVE.store(true, Ordering::Release);
            } else {
                tracing::debug!("Dive Lens shortcut {lens_hotkey_str} unavailable.");
            }
        }

        let _ = SetWindowPos(hwnd, HWND_TOPMOST, init_x, display.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        sync_visibility(hwnd, { let cfg = shared.config.read(); cfg.hide_notch || cfg.speech_only_notch });
        add_tray_icon(hwnd);
        hwnd
    };

    NOTCH_HWND.store(hwnd.0 as isize, Ordering::Release);
    if let Some(st) = state_slot().lock().as_mut() {
        st.scale = display_scale(display);
    }
    // Always-on low-frequency keepalive (1.5s, ~0% CPU) keeps the notch pinned HWND_TOPMOST
    // and recovers instantly after Win+D, Snipping Tool, UWP overlays, or fullscreen exits!
    unsafe {
        let _ = SetTimer(hwnd, TIMER_KEEPALIVE_ID, 1500, None);
    }
    wake();
    render_and_present(hwnd);

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(hwnd, TIMER_KEEPALIVE_ID);
        remove_tray_icon(hwnd);
        let _ = UnregisterHotKey(hwnd, ACTIVE_KEY.swap(0, Ordering::AcqRel));
        if LENS_KEY_ACTIVE.swap(false, Ordering::AcqRel) {
            let _ = UnregisterHotKey(hwnd, HOTKEY_LENS_ID);
        }
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

/// The words of the tray icon in the language of the app. Do not hold the state lock here.
fn words_now() -> [&'static str; 3] {
    let slot = state_slot().lock();
    slot.as_ref().map_or_else(|| tray_words(&AppConfig::default()), |st| tray_words(&st.shared.config.read()))
}

fn add_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: LoadIconW(
                GetModuleHandleW(None).unwrap_or_default(),
                windows::core::PCWSTR(1usize as _),
            )
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default(),
            ..Default::default()
        };
        let [tip, ..] = words_now();
        // The last place stays 0, which ends the text.
        let most = nid.szTip.len().saturating_sub(1);
        for (dst, src) in nid.szTip.iter_mut().take(most).zip(tip.encode_utf16()) {
            *dst = src;
        }
        TRAY_READY.store(Shell_NotifyIconW(NIM_ADD, &nid).as_bool(), Ordering::Release);
    }
}

/// Broadcast by Explorer when the taskbar is recreated, which drops every tray icon.
fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// Shows the tray menu at the pointer and waits for a choice. Do not hold the state lock here:
/// the menu runs its own message loop, which keeps delivering timers to the notch.
fn pick_tray_command(hwnd: HWND) -> Option<TrayCommand> {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return Some(TrayCommand::Open);
        };
        let [_, open, quit] = words_now().map(|words| words.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>());
        let _ = AppendMenuW(menu, MF_STRING, TrayCommand::Open.id(), PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, TrayCommand::Quit.id(), PCWSTR(quit.as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Windows only dismisses a tray menu on an outside click if its owner is in the foreground.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        TrayCommand::from_id(picked.0 as usize)
    }
}

fn remove_tray_icon(hwnd: HWND) {
    TRAY_READY.store(false, Ordering::Release);
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe extern "system" fn notch_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        RELEASE_HOTKEY => {
            let old = ACTIVE_KEY.swap(0, Ordering::AcqRel);
            if old != 0 {
                let _ = unsafe { UnregisterHotKey(hwnd, old) };
            }
            if LENS_KEY_ACTIVE.swap(false, Ordering::AcqRel) {
                let _ = unsafe { UnregisterHotKey(hwnd, HOTKEY_LENS_ID) };
            }
            remove_tray_icon(hwnd);
            LRESULT(0)
        }
        REBIND => {
            let previous = ACTIVE_KEY.load(Ordering::Acquire);
            let new = if previous == HOTKEY_TOGGLE_ID {
                HOTKEY_TOGGLE_ID + 1
            } else {
                HOTKEY_TOGGLE_ID
            };
            let mods = HOT_KEY_MODIFIERS(wparam.0 as u32);
            if unsafe { RegisterHotKey(hwnd, new, mods | MOD_NOREPEAT, lparam.0 as u32) }.is_err() {
                return LRESULT(0);
            }
            ACTIVE_KEY.store(new, Ordering::Release);
            if previous != 0 {
                let _ = unsafe { UnregisterHotKey(hwnd, previous) };
            }
            LRESULT(1)
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if id == ACTIVE_KEY.load(Ordering::Acquire) {
                let hold = state_slot().lock().as_ref()
                    .is_some_and(|st| st.shared.config.read().hotkeys.hold_to_talk);
                if hold {
                    // WM_HOTKEY carries the actual modifiers and VK. Only check
                    // release while held, including when the notch is hidden.
                    if HELD_CHORD.load(Ordering::Relaxed) == 0
                        && unsafe { SetTimer(hwnd, TIMER_HOLD_ID, 16, None) } != 0
                    {
                        HELD_CHORD.store(lparam.0 as u32, Ordering::Relaxed);
                        if let Some(st) = state_slot().lock().as_mut() {
                            let off = !st.shared.voice.is_listening();
                            HOLD_STARTED_MIC.store(off, Ordering::Relaxed);
                            if off {
                                st.shared.voice.start_listening();
                                st.shared.hub.send(buadive_core::SteerEvent::prepare_session(""));
                            }
                            start_animation(hwnd, st);
                        }
                    }
                } else {
                    toggle_mic(hwnd);
                }
            } else if id == HOTKEY_LENS_ID {
                trigger_dive_lens_point(hwnd);
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                toggle_mic(hwnd);
            } else if ev == WM_RBUTTONUP {
                if let Some(command) = pick_tray_command(hwnd) {
                    if let Some(st) = state_slot().lock().as_ref() {
                        command.signal(&st.shared.open_companion, &st.shared.quit);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let changed = {
                let mut guard = state_slot().lock();
                if let Some(st) = guard.as_mut() {
                    if !st.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        unsafe {
                            let _ = TrackMouseEvent(&mut tme);
                        }
                        st.tracking_mouse = true;
                        // It opens to say what is watched.
                        if !buadive_core::heard::watching().is_empty() {
                            st.last_tick = Instant::now();
                            ensure_timer(hwnd, st, true);
                        }
                    }
                    let before = st.hovered;
                    update_hover(st, x, y);
                    before != st.hovered
                } else {
                    false
                }
            };
            if changed {
                render_and_present(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            let changed = {
                let mut guard = state_slot().lock();
                if let Some(st) = guard.as_mut() {
                    st.tracking_mouse = false;
                    let had = st.hovered != NotchHit::None;
                    st.clear_hover();
                    had
                } else {
                    false
                }
            };
            if changed {
                render_and_present(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_notch_click(hwnd, x, y);
            LRESULT(0)
        }
        // A right click opens the place to type in.
        WM_RBUTTONUP => {
            start_typing(hwnd);
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                handle_notch_char(hwnd, ch);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            handle_notch_kill_focus(hwnd);
            LRESULT(0)
        }
        // The taskbar may have moved or changed its size.
        WM_SETTINGCHANGE => {
            keep_notch_always_on_top(hwnd, true);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_SETCURSOR => {
            let hand = is_cursor_over_interactive(hwnd);
            if let Ok(cur) = unsafe { LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }) } {
                unsafe { SetCursor(cur) };
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WAKE => {
            if let Some(st) = state_slot().lock().as_mut() {
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            keep_notch_always_on_top(hwnd, true);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HOLD_ID {
                let chord = HELD_CHORD.load(Ordering::Relaxed);
                if chord != 0 && !chord_down(chord, |vk| unsafe { GetAsyncKeyState(vk) < 0 }) {
                    HELD_CHORD.store(0, Ordering::Relaxed);
                    let _ = unsafe { KillTimer(hwnd, TIMER_HOLD_ID) };
                    if let Some(st) = state_slot().lock().as_mut() {
                        if HOLD_STARTED_MIC.load(Ordering::Relaxed) { st.shared.voice.finish_listening(); }
                        st.mic_until = None;
                        start_animation(hwnd, st);
                    }
                }
            } else if wparam.0 == TIMER_ANIM_ID {
                tick_notch_animation(hwnd);
            } else if wparam.0 == TIMER_KEEPALIVE_ID {
                keep_notch_always_on_top(hwnd, false);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        m if m == taskbar_created() => {
            add_tray_icon(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(super) fn hide(hwnd: Window) {
    sync_visibility(hwnd, true);
}

/// Shows or hides the notch window and returns whether that changed anything. The window itself
/// stays alive while hidden because it owns the shortcuts, the tray icon and the Esc check.
fn sync_visibility(hwnd: HWND, hide: bool) -> bool {
    unsafe {
        if IsWindowVisible(hwnd).as_bool() != hide {
            return false;
        }
        let _ = ShowWindow(hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
    }
    if hide {
        buadive_cursor::slips::notch_at(None);
        buadive_cursor::record_layer_gone(hwnd.0 as isize);
    }
    true
}

fn keep_notch_always_on_top(hwnd: HWND, force_redraw: bool) {
    let mut needs_redraw = force_redraw;
    let mut hide = false;
    if let Some(st) = state_slot().lock().as_mut() {
        hide = super::notch_hidden(st);
        let mut display = DISPLAY.lock();
        let (left, top, right, bottom) = display.0;
        // The display may have been resized, moved or unplugged.
        if let Some(now) = display_at((left + right) / 2, (top + bottom) / 2) {
            let scale = display_scale(now);
            if now != display.0 || (st.scale - scale).abs() > 0.01 {
                *display = (now, None);
                st.scale = scale;
                needs_redraw = true;
            }
        }
    }
    needs_redraw |= sync_visibility(hwnd, hide);
    if hide {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    if needs_redraw {
        render_and_present(hwnd);
    }
}

pub(super) fn ensure_timer(hwnd: HWND, st: &mut NotchWindowState, run: bool) {
    if run && (!st.timer_running || std::mem::take(&mut st.slow)) {
        unsafe {
            let _ = SetTimer(hwnd, TIMER_ANIM_ID, 16, None);
        }
        st.timer_running = true;
    } else if !run && st.timer_running {
        unsafe {
            let _ = KillTimer(hwnd, TIMER_ANIM_ID);
        }
        (st.timer_running, st.slow) = (false, false);
    }
}

/// Enough for the loader, and nearly free. The next `ensure_timer` makes it quick again.
pub(super) fn slow_timer(hwnd: HWND, st: &mut NotchWindowState) {
    if !st.slow {
        unsafe {
            let _ = SetTimer(hwnd, TIMER_ANIM_ID, 60, None);
        }
        (st.timer_running, st.slow) = (true, true);
    }
}

fn is_cursor_over_interactive(hwnd: HWND) -> bool {
    let guard = state_slot().lock();
    let Some(st) = guard.as_ref() else { return false };
    if !st.expanded {
        return true;
    }
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() || !ScreenToClient(hwnd, &mut pt).as_bool() {
            return false;
        }
    }
    !matches!(hit_test_expanded(st, pt.x, pt.y), NotchHit::None | NotchHit::Body)
}

pub(super) fn escape_down() -> bool {
    unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 }
}

static PREVIOUS_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub(super) fn activate_focus(hwnd: HWND) {
    unsafe {
        let previous = GetForegroundWindow();
        if previous != hwnd {
            PREVIOUS_WINDOW.store(previous.0 as isize, Ordering::Relaxed);
        }
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
    }
}

pub(super) fn deactivate_focus(hwnd: HWND) {
    let previous = PREVIOUS_WINDOW.swap(0, Ordering::Relaxed);
    unsafe {
        if previous != 0 && GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(HWND(previous as *mut _));
        }
    }
}

pub(super) fn present(hwnd: Window, frame: &Pixmap, scale: f32, place: Place) {
    let display = DISPLAY.lock().0;
    let (wide, tall) = (frame.width() as i32, frame.height() as i32);
    let x = (display.0 + display.2 - wide) / 2;
    let top = notch_top(display, work_area(display), tall, scale, place);
    *MIDDLE.lock() = Some((x + wide / 2, top + (20. * scale) as i32));
    present_layered(hwnd, x, top, frame);
    buadive_cursor::record_layer(hwnd.0 as isize, x, top, frame);
    buadive_cursor::slips::notch_at(Some(((x, top, x + wide, top + tall), scale)));
}

fn present_layered(hwnd: HWND, screen_x: i32, screen_y: i32, pixmap: &Pixmap) {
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
                biHeight: -h,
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
        let src = pixmap.data();
        let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (w * h * 4) as usize);
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let old = SelectObject(mem_dc, hbmp);
        let dst_pt = POINT { x: screen_x, y: screen_y };
        let size = SIZE { cx: w, cy: h };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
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
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
    }
}

fn parse_hotkey(spec: &str) -> Result<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for part in spec.split('+').map(|s| s.trim().to_ascii_uppercase()) {
        let modifier = match part.as_str() {
            "ALT" => MOD_ALT,
            "CTRL" | "CONTROL" => MOD_CONTROL,
            "SHIFT" => MOD_SHIFT,
            s => {
                anyhow::ensure!(key.is_none(), "Use only one key with the modifiers");
                key = Some(match s {
                    "SPACE" => VK_SPACE.0 as u32,
                    s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                        s.as_bytes()[0] as u32
                    }
                    s if s.starts_with('F') => {
                        let f = s[1..].parse::<u32>().unwrap_or_default();
                        anyhow::ensure!(
                            (1..=24).contains(&f) && f != 12,
                            "Choose F1–F11 or F13–F24"
                        );
                        0x70 + f - 1
                    }
                    _ => {
                        return Err(anyhow!(
                            "Use Ctrl, Shift or Alt with Space, a letter, number or function key"
                        ))
                    }
                });
                continue;
            }
        };
        anyhow::ensure!(mods.0 & modifier.0 == 0, "Remove the duplicate modifier");
        mods |= modifier;
    }
    anyhow::ensure!(mods.0 != 0, "Include Ctrl, Alt or Shift");
    Ok((mods, key.ok_or_else(|| anyhow!("Add a key such as Space"))?))
}

pub fn registered() -> bool {
    ACTIVE_KEY.load(Ordering::Acquire) != 0
}

pub fn rebind(previous: &str, requested: &str) -> Result<()> {
    let (mods, key) = parse_hotkey(requested)?;
    if registered() && parse_hotkey(previous).ok() == Some((mods, key)) {
        return Ok(());
    }
    let raw = NOTCH_HWND.load(Ordering::Acquire);
    anyhow::ensure!(raw != 0, "The notch is still starting");
    let result = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            HWND(raw as *mut _),
            REBIND,
            WPARAM(mods.0 as usize),
            LPARAM(key as isize),
        )
    };
    anyhow::ensure!(
        result.0 == 1,
        "Shortcut unavailable. Try a different combination."
    );
    Ok(())
}

#[test]
fn validate_shortcuts_without_silent_fallbacks() {
    assert_eq!(parse_hotkey(" Ctrl + alt + k ").unwrap(), (MOD_ALT | MOD_CONTROL, 75));
    assert_eq!(parse_hotkey("Shift+F9").unwrap().1, 0x78);
    for invalid in ["", "Alt", "A", "Alt+Shift+X+Y", "Ctrl+Ctrl+K", "Ctrl+F12", "Alt+Unknown"] {
        assert!(parse_hotkey(invalid).is_err());
    }
}

#[test]
fn hidden_notch_window_stays_alive_and_can_be_shown_again() {
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("BUADive visibility test"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();

    assert!(!sync_visibility(hwnd, true), "already hidden at launch");
    assert!(sync_visibility(hwnd, false));
    assert!(visible());
    assert!(!sync_visibility(hwnd, false), "no redraw when nothing changed");
    assert!(sync_visibility(hwnd, true));
    assert!(!visible());
    // The same window still exists, so its shortcuts and tray icon keep working.
    assert!(sync_visibility(hwnd, false));
    assert!(visible());
    unsafe { DestroyWindow(hwnd) }.unwrap();
}
