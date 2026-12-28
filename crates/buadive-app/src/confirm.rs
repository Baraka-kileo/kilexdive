//! Dive 3 sleek dark monotone human confirmation popup with live voice Yes/No approval
//! and 1-click "Bypass all" toggle.
//!
//! Replaces the legacy Win32 `MessageBoxW` with a custom borderless layered obsidian card
//! (`tiny_skia` + bundled Inter typography) positioned cleanly below the Dynamic Notch:
//! - Registers `set_confirm_dialog_hwnd(hwnd)` on creation so BUA Dive's own synthetic
//!   mouse/keyboard engine cannot click or type into it
//! - Listens to live local speech via `VoiceEngine::set_confirm_intercept(true)` so saying
//!   **"Yes" / "Allow" / "Go ahead"** approves, **"No" / "Cancel" / "Stop"** denies, and
//!   **"Bypass all" / "Always allow"** disables future popups automatically
//! - Also responds to mouse clicks (**Allow**, **Deny**, **Bypass all**) and keyboard
//!   (`Y` = Allow, `N` / `Esc` = Deny)

use buadive_core::SteeringHub;
use buadive_cursor::set_confirm_dialog_hwnd;
use buadive_cursor::typography::{draw_text_at, fit, inter, measure_text};
use buadive_voice::VoiceEngine;
#[cfg(windows)]
use parking_lot::Mutex;
#[cfg(windows)]
use std::sync::OnceLock;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};
#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG, SM_CXSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETCURSOR,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const CARD_W: i32 = 432;
const CARD_H: i32 = 164;
#[cfg(windows)]
const TIMER_POLL_ID: usize = 0xC0F1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmRequest {
    pub action: String,
    pub target: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Approved,
    Denied,
    /// Approves this action AND toggles Bypass Action Permissions ON (`confirm_dialog_enabled = false`).
    BypassAll,
    /// The user went on talking about the job instead of answering.
    Talking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitBtn {
    None,
    Allow,
    Deny,
    BypassAll,
}

impl ConfirmRequest {
    #[allow(dead_code)]
    pub fn format_body(&self) -> String {
        let mut s = format!(
            "Action: {}\nTarget: {}",
            self.action.trim(),
            if self.target.trim().is_empty() {
                "Active window"
            } else {
                self.target.trim()
            }
        );
        if !self.detail.trim().is_empty() {
            s.push_str("\nDetails: ");
            s.push_str(self.detail.trim());
        }
        s
    }
}

const ANSWER_STARTS: &[&str] = &[
    "yes", "yeah", "yep", "yup", "allow", "approve", "approved", "confirm", "confirmed", "okay", "ok", "sure", "continue",
    "go", "do", "send", "post", "submit", "no", "nope", "nah", "deny", "denied", "cancel", "stop", "abort", "reject",
    "don't", "never", "nevermind", "bypass", "always",
];

/// Classifies a live spoken phrase heard while the confirmation card is active.
#[allow(dead_code)]
pub fn classify_voice_approval(transcript: &str) -> Option<ConfirmOutcome> {
    // Before the English words, because "Okay, jangan" is a refusal.
    if let Some(approved) = buadive_core::indonesian::answer(transcript) {
        return Some(if approved { ConfirmOutcome::Approved } else { ConfirmOutcome::Denied });
    }
    let norm: String = transcript
        .to_ascii_lowercase()
        .replace('’', "'")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '\'' || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let clean = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() || buadive_voice::is_talk(&clean) {
        return None;
    }
    // "My number is ... no ..." is not an answer. An answer starts with one.
    let first = clean.split(' ').find(|w| !matches!(*w, "um" | "uh" | "oh" | "well" | "please" | "i" | "said"));
    if !first.is_some_and(|w| ANSWER_STARTS.contains(&w)) {
        return None;
    }

    for phrase in [
        "bypass all",
        "always allow",
        "bypass permissions",
        "bypass action",
        "bypass",
        "stop asking",
        "don't ask again",
        "do not ask again",
    ] {
        if clean == phrase || clean.contains(phrase) {
            return Some(ConfirmOutcome::BypassAll);
        }
    }

    let tokens: Vec<&str> = clean.split_whitespace().collect();
    let has_deny = tokens.iter().any(|t| {
        matches!(
            *t,
            "no" | "nope" | "nah" | "deny" | "denied" | "cancel" | "stop" | "abort" | "reject" | "don't"
        )
    }) || clean.contains("do not")
        || clean.contains("never mind")
        || clean.contains("nevermind");
    if has_deny {
        return Some(ConfirmOutcome::Denied);
    }

    let has_allow = tokens.iter().any(|t| {
        matches!(
            *t,
            "yes" | "yeah" | "yep" | "yup" | "allow" | "approve" | "approved" | "confirm" | "confirmed" | "okay" | "ok" | "sure" | "continue"
        )
    }) || clean.contains("go ahead")
        || clean.contains("do it")
        || clean.contains("send it")
        || clean.contains("post it")
        || clean.contains("submit it");
    if has_allow {
        return Some(ConfirmOutcome::Approved);
    }
    None
}

#[cfg(windows)]
struct ActiveConfirm {
    req: ConfirmRequest,
    scale: f32,
    hover: HitBtn,
    outcome: Option<ConfirmOutcome>,
    voice_listening: bool,
    heard: String,
    voice: Option<VoiceEngine>,
    hub: Option<SteeringHub>,
}

#[cfg(windows)]
static CONFIRM_STATE: OnceLock<Mutex<Option<ActiveConfirm>>> = OnceLock::new();
#[cfg(windows)]
static CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

#[cfg(windows)]
fn state_slot() -> &'static Mutex<Option<ActiveConfirm>> {
    CONFIRM_STATE.get_or_init(|| Mutex::new(None))
}

#[allow(dead_code)]
struct ConfirmGuard {
    voice: Option<VoiceEngine>,
    started_mic_temporarily: bool,
}

impl Drop for ConfirmGuard {
    fn drop(&mut self) {
        set_confirm_dialog_hwnd(0);
        if let Some(ref v) = self.voice {
            v.set_confirm_intercept(false);
            if self.started_mic_temporarily {
                v.stop_listening();
            }
        }
        #[cfg(windows)]
        {
            *state_slot().lock() = None;
        }
    }
}

fn btn_rects() -> (
    (f32, f32, f32, f32),
    (f32, f32, f32, f32),
    (f32, f32, f32, f32),
) {
    // Logical coordinates inside (CARD_W x CARD_H)
    let by = CARD_H as f32 - 46.0;
    let bh = 30.0;
    let bypass = (18.0, by, 108.0, bh);
    let deny = (CARD_W as f32 - 186.0, by, 76.0, bh);
    let allow = (CARD_W as f32 - 100.0, by, 82.0, bh);
    (bypass, deny, allow)
}

#[allow(dead_code)]
fn hit_test(lx: f32, ly: f32) -> HitBtn {
    let (bypass, deny, allow) = btn_rects();
    let in_rect = |(x, y, w, h): (f32, f32, f32, f32)| lx >= x && lx <= x + w && ly >= y && ly <= y + h;
    if in_rect(allow) {
        HitBtn::Allow
    } else if in_rect(deny) {
        HitBtn::Deny
    } else if in_rect(bypass) {
        HitBtn::BypassAll
    } else {
        HitBtn::None
    }
}

#[allow(dead_code)]
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = r * 0.55228475;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Draws the question card into a premultiplied RGBA `Pixmap`
/// (shared by both the live layered Win32 popup and headless UI preview tests).
#[allow(dead_code)]
pub fn render_confirm_card_pixmap(
    req: &ConfirmRequest,
    scale: f32,
    hover: HitBtn,
    voice_listening: bool,
    heard: &str,
) -> Option<Pixmap> {
    let lw = CARD_W as f32;
    let lh = CARD_H as f32;
    let w = (lw * scale).round().max(1.0) as u32;
    let h = (lh * scale).round().max(1.0) as u32;
    let mut pm = Pixmap::new(w, h)?;
    let tr = Transform::from_scale(scale, scale);

    let fill = |pm: &mut Pixmap, (x, y, w, h): (f32, f32, f32, f32), r: f32, color: Color| {
        if let Some(path) = rounded_rect(x, y, w, h, r) {
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(color);
            pm.fill_path(&path, &paint, FillRule::Winding, tr, None);
        }
    };
    let (regular, bold) = (inter(false), inter(true));
    let write = |pm: &mut Pixmap, font: Option<&'static fontdue::Font>, text: &str, size: f32, x: f32, baseline: f32, rgb: (u8, u8, u8)| {
        if let Some(font) = font {
            draw_text_at(pm, font, text, size * scale, x * scale, (baseline * scale).round() as i32, rgb, 1.);
        }
    };
    const DARK: (u8, u8, u8) = (16, 24, 26);
    const SOFT: (u8, u8, u8) = (178, 194, 196);

    // The same dark card, face and white first button as the notch.
    fill(&mut pm, (0., 0., lw, lh), 18., Color::from_rgba8(DARK.0, DARK.1, DARK.2, 252));
    let face = buadive_cursor::face::Face::new(buadive_cursor::face::Mood::Asking);
    face.draw(&mut pm, 36. * scale, 37. * scale, 16. * scale);
    write(&mut pm, bold, "Is this OK?", 17., 64., 35., (255, 255, 255));
    let hint = if !heard.trim().is_empty() {
        format!("I heard “{}”", heard.trim())
    } else if voice_listening {
        "Say yes or no".to_string()
    } else {
        "Press Y for yes, or Esc for no".to_string()
    };
    write(&mut pm, regular, &fit(&hint, 13. * scale, regular, (lw - 84.) * scale), 13., 64., 54., SOFT);

    let action = if req.action.trim().is_empty() { "Do this now" } else { req.action.trim() };
    let target = if req.target.trim().is_empty() { "In the open window" } else { req.target.trim() };
    let room = (lw - 40.) * scale;
    write(&mut pm, bold, &fit(action, 15. * scale, bold, room), 15., 20., 84., (255, 255, 255));
    write(&mut pm, regular, &fit(target, 13. * scale, regular, room), 13., 20., 104., SOFT);

    let (bypass, deny, allow) = btn_rects();
    for (area, which, label) in [
        (bypass, HitBtn::BypassAll, "Stop asking"),
        (deny, HitBtn::Deny, "No"),
        (allow, HitBtn::Allow, "Yes"),
    ] {
        let over = hover == which;
        let (alpha, ink) = match which {
            HitBtn::Allow => (if over { 255 } else { 236 }, DARK),
            HitBtn::Deny => (if over { 80 } else { 48 }, (255, 255, 255)),
            _ => (if over { 44 } else { 0 }, SOFT),
        };
        fill(&mut pm, area, 9., Color::from_rgba8(255, 255, 255, alpha));
        let wide = measure_text(label, 13. * scale, bold) / scale;
        write(&mut pm, bold, label, 13., area.0 + (area.2 - wide) * 0.5, area.1 + 19.5, ink);
    }

    Some(pm)
}

#[cfg(windows)]
fn present_confirm_window(hwnd: HWND) {
    let guard = state_slot().lock();
    let Some(st) = guard.as_ref() else { return };
    let Some(pm) = render_confirm_card_pixmap(
        &st.req,
        st.scale,
        st.hover,
        st.voice_listening,
        &st.heard,
    ) else {
        return;
    };
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
    let left = (screen_w - w) / 2;
    let top = (78.0 * st.scale).round() as i32;
    drop(guard);

    unsafe {
        let hdc_mem = CreateCompatibleDC(None);
        if hdc_mem.is_invalid() {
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
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc_mem);
            return;
        };
        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            for (src, out) in pm.data().chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                out[0] = src[2]; // B
                out[1] = src[1]; // G
                out[2] = src[0]; // R
                out[3] = src[3]; // A
            }
        }
        let old = SelectObject(hdc_mem, hbmp);
        let pt_dst = POINT { x: left, y: top };
        let size = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt_dst),
            Some(&size),
            hdc_mem,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc_mem);
    }
}

#[cfg(windows)]
unsafe extern "system" fn confirm_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let changed = {
                let mut g = state_slot().lock();
                if let Some(st) = g.as_mut() {
                    let next = hit_test(x / st.scale, y / st.scale);
                    if next != st.hover {
                        st.hover = next;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                present_confirm_window(hwnd);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let is_btn = state_slot()
                .lock()
                .as_ref()
                .is_some_and(|st| st.hover != HitBtn::None);
            unsafe {
                let id = if is_btn { IDC_HAND } else { IDC_ARROW };
                if let Ok(cur) = LoadCursorW(None, id) {
                    SetCursor(cur);
                }
            }
            LRESULT(1)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let picked = {
                let mut g = state_slot().lock();
                if let Some(st) = g.as_mut() {
                    let btn = hit_test(x / st.scale, y / st.scale);
                    let out = match btn {
                        HitBtn::Allow => Some(ConfirmOutcome::Approved),
                        HitBtn::Deny => Some(ConfirmOutcome::Denied),
                        HitBtn::BypassAll => Some(ConfirmOutcome::BypassAll),
                        HitBtn::None => None,
                    };
                    if out.is_some() {
                        st.outcome = out;
                    }
                    out
                } else {
                    None
                }
            };
            if picked.is_some() {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            let out = if vk == 'Y' as u32 {
                Some(ConfirmOutcome::Approved)
            } else if vk == 'N' as u32 || vk == VK_ESCAPE.0 as u32 {
                Some(ConfirmOutcome::Denied)
            } else {
                None
            };
            if let Some(dec) = out {
                if let Some(st) = state_slot().lock().as_mut() {
                    st.outcome = Some(dec);
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let mut should_close = false;
            let mut needs_redraw = false;

            // Global Esc cancels immediately even when unfocused
            let esc_down = unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16) & 0x8000 != 0 };
            {
                let mut g = state_slot().lock();
                if let Some(st) = g.as_mut() {
                    if esc_down || st.hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                        st.outcome = Some(ConfirmOutcome::Denied);
                        should_close = true;
                    } else if let Some(ref v) = st.voice {
                        let heard = v.confirm_transcript();
                        if heard != st.heard {
                            st.heard = heard.clone();
                            needs_redraw = true;
                        }
                        if let Some(dec) = classify_voice_approval(&heard) {
                            st.outcome = Some(dec);
                            should_close = true;
                        } else if buadive_voice::is_talk(&heard) {
                            st.outcome = Some(ConfirmOutcome::Talking);
                            should_close = true;
                        }
                    }
                }
            }
            if should_close {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            } else if needs_redraw {
                present_confirm_window(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_POLL_ID);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Shows the sleek dark monotone confirmation popup (without voice/hub context, e.g. MCP/CLI).
pub fn request_human_confirmation(req: &ConfirmRequest) -> ConfirmOutcome {
    request_human_confirmation_live(req, None, None)
}

/// Shows the confirmation prompt with live voice Yes/No approval, Stop/Esc cancellation,
/// and a 1-click "Bypass all" button.
#[cfg(not(windows))]
pub fn request_human_confirmation_live(
    req: &ConfirmRequest,
    _voice: Option<VoiceEngine>,
    _hub: Option<SteeringHub>,
) -> ConfirmOutcome {
    let body = req
        .format_body()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    let script = format!(
        "button returned of (display dialog \"{body}\" with title \"BUA Dive — Confirm\" buttons {{\"Bypass all\", \"Deny\", \"Allow\"}} default button \"Allow\" cancel button \"Deny\")"
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let txt = String::from_utf8_lossy(&o.stdout);
            if txt.contains("Bypass") {
                ConfirmOutcome::BypassAll
            } else if txt.contains("Allow") {
                ConfirmOutcome::Approved
            } else {
                ConfirmOutcome::Denied
            }
        }
        _ => ConfirmOutcome::Denied,
    }
}

/// Shows the sleek dark monotone confirmation popup with live voice Yes/No approval,
/// Stop/Esc cancellation, and a 1-click "Bypass all" button.
#[cfg(windows)]
pub fn request_human_confirmation_live(
    req: &ConfirmRequest,
    voice: Option<VoiceEngine>,
    hub: Option<SteeringHub>,
) -> ConfirmOutcome {
    let mut started_mic_temporarily = false;
    let voice_listening = if let Some(ref v) = voice {
        v.set_confirm_intercept(true);
        if v.is_listening() {
            true
        } else if v.ui_state().ready {
            v.start_listening();
            started_mic_temporarily = true;
            true
        } else {
            false
        }
    } else {
        false
    };

    let _guard = ConfirmGuard {
        voice: voice.clone(),
        started_mic_temporarily,
    };

    let class_name = w!("BUADiveDarkConfirmCard");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        CLASS_REGISTERED.get_or_init(|| {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(confirm_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc) != 0
        });

        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("BUA Dive — Confirm"),
            WS_POPUP,
            0,
            0,
            CARD_W,
            CARD_H,
            None,
            None,
            hinst,
            None,
        ) {
            Ok(h) if !h.0.is_null() => h,
            _ => return ConfirmOutcome::Denied,
        };

        set_confirm_dialog_hwnd(hwnd.0 as isize);

        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0;
        let scale = dpi.clamp(1.0, 2.5);
        *state_slot().lock() = Some(ActiveConfirm {
            req: req.clone(),
            scale,
            hover: HitBtn::None,
            outcome: None,
            voice_listening,
            heard: String::new(),
            voice,
            hub,
        });

        present_confirm_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
        );
        let _ = SetTimer(hwnd, TIMER_POLL_ID, 35, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    state_slot()
        .lock()
        .as_ref()
        .and_then(|st| st.outcome)
        .unwrap_or(ConfirmOutcome::Denied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_yes_no_and_bypass_phrases_classify_accurately() {
        for yes in ["Yes", "yeah go ahead", "allow it", "approve", "send it", "okay"] {
            assert_eq!(classify_voice_approval(yes), Some(ConfirmOutcome::Approved), "{yes}");
        }
        for no in ["No", "nope", "cancel", "deny", "stop", "don't do it", "never mind"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        for bypass in ["bypass all", "always allow", "stop asking", "bypass permissions"] {
            assert_eq!(classify_voice_approval(bypass), Some(ConfirmOutcome::BypassAll), "{bypass}");
        }
        assert_eq!(classify_voice_approval("um let me see"), None);
        assert_eq!(classify_voice_approval("my number is no"), None);
        assert_eq!(classify_voice_approval("okay so my number is zero seven five nine"), None);
    }

    #[test]
    fn indonesian_refusals_win_over_an_english_yes() {
        for no in ["Okay, jangan", "Tidak ok", "Jangan confirm", "Jangan"] {
            assert_eq!(classify_voice_approval(no), Some(ConfirmOutcome::Denied), "{no}");
        }
        assert_eq!(classify_voice_approval("Ya, lanjutkan"), Some(ConfirmOutcome::Approved));
        assert_eq!(classify_voice_approval("Itu apa ya?"), None);
    }

    #[test]
    fn renders_dark_monotone_confirm_card_and_clears_hwnd_guard() {
        let req = ConfirmRequest {
            action: "Clicking \"Comment\"".into(),
            target: "Avengers: Doomsday — YouTube".into(),
            detail: "".into(),
        };
        let pm = render_confirm_card_pixmap(&req, 1.5, HitBtn::Allow, true, "").unwrap();
        assert_eq!(pm.width(), (CARD_W as f32 * 1.5).round() as u32);
        assert_eq!(pm.height(), (CARD_H as f32 * 1.5).round() as u32);

        if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
            let asked = render_confirm_card_pixmap(&req, 2., HitBtn::None, true, "").unwrap();
            asked.save_png(std::path::Path::new(&dir).join("confirm.png")).unwrap();
        }

        set_confirm_dialog_hwnd(0x7777);
        {
            let _guard = ConfirmGuard {
                voice: None,
                started_mic_temporarily: false,
            };
            assert_eq!(buadive_cursor::confirm_dialog_hwnd(), 0x7777);
        }
        assert_eq!(buadive_cursor::confirm_dialog_hwnd(), 0);
    }
}
