//! GDI screen capture.
use anyhow::{anyhow, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject, SetBrushOrgEx, SetStretchBltMode,
    StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DIB_RGB_COLORS, HALFTONE, HDC,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsIconic, SM_CXSCREEN, SM_CYSCREEN,
};

/// PW_RENDERFULLCONTENT (Windows 8.1+): fallback for occluded/off-screen windows.
const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> i32;
}

fn as_hwnd(hwnd: isize) -> HWND {
    HWND(hwnd as *mut core::ffi::c_void)
}

pub(crate) fn foreground_hwnd() -> Option<isize> {
    let fg = unsafe { GetForegroundWindow() };
    (!fg.0.is_null()).then_some(fg.0 as isize)
}

/// `(left, top, width, height)`, or `None` for a window too small to be useful.
pub(crate) fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(as_hwnd(hwnd), &mut r) }.ok()?;
    (r.right - r.left > 40 && r.bottom - r.top > 40)
        .then_some((r.left, r.top, r.right - r.left, r.bottom - r.top))
}

pub(crate) fn primary_screen() -> (i32, i32, i32, i32) {
    unsafe { (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub(super) fn screen_of(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(MonitorFromWindow(as_hwnd(hwnd), MONITOR_DEFAULTTONEAREST), &mut mi) }
        .as_bool()
        .then(|| {
            let r = mi.rcMonitor;
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        })
}

/// Hardware/GDI downscale directly from the DWM desktop DC into a compact `out_w x out_h` DIB.
/// Falls back to `PrintWindow` + `StretchBlt` only if the window is minimized or desktop capture fails.
pub(crate) fn capture_scaled_bgra(
    target_hwnd: Option<isize>,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    out_w: i32,
    out_h: i32,
) -> Result<Vec<u8>> {
    // Reserve the slower smooth scaling for fine-text 480p / 720p captures.
    capture_scaled(target_hwnd, (left, top, width, height), out_w, out_h, out_h > 360)
}

/// Finds content, not fine print, so it uses the fast scaling. The title is only needed on macOS:
/// this app's own panels are never part of a Windows capture.
pub(crate) fn capture_without(
    _title: Option<&'static str>, region: (i32, i32, i32, i32), out_w: i32, out_h: i32,
) -> Result<Vec<u8>> {
    capture_scaled(None, region, out_w, out_h, false)
}

fn capture_scaled(
    target_hwnd: Option<isize>,
    (left, top, width, height): (i32, i32, i32, i32),
    out_w: i32,
    out_h: i32,
    smooth: bool,
) -> Result<Vec<u8>> {
    // The window behind ours is covered, so it draws itself. Only then is ours not in the picture.
    let behind = buadive_uia::behind().filter(|w| {
        let r = w.rect;
        target_hwnd.map_or(left >= r.left && top >= r.top && left + width <= r.right && top + height <= r.bottom, |h| h == w.hwnd)
    });
    let inside = behind.as_ref().map_or((0, 0), |w| (left - w.rect.left, top - w.rect.top));
    let whole = behind.as_ref().map_or((width, height), |w| (w.rect.width(), w.rect.height()));
    let covered = behind.is_some();
    let target_hwnd = behind.map(|w| w.hwnd).or(target_hwnd).map(as_hwnd);
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err(anyhow!("GetDC(None) failed"));
        }
        let dst_dc = CreateCompatibleDC(screen_dc);
        let dst_bmp = CreateCompatibleBitmap(screen_dc, out_w, out_h);
        if dst_dc.is_invalid() || dst_bmp.is_invalid() {
            if !dst_bmp.is_invalid() {
                let _ = DeleteObject(dst_bmp);
            }
            if !dst_dc.is_invalid() {
                let _ = DeleteDC(dst_dc);
            }
            ReleaseDC(None, screen_dc);
            return Err(anyhow!("failed to allocate compact GDI target bitmap"));
        }

        let old_dst = SelectObject(dst_dc, dst_bmp);
        // Use fast COLORONCOLOR up to 360p (5-8x faster than HALFTONE CPU resampling on 4K displays!)
        // and reserve HALFTONE for fine-text 480p / 720p captures.
        if !smooth {
            SetStretchBltMode(dst_dc, COLORONCOLOR);
        } else {
            SetStretchBltMode(dst_dc, HALFTONE);
            let _ = SetBrushOrgEx(dst_dc, 0, 0, None);
        }

        let mut captured = false;
        let is_minimized = target_hwnd.is_some_and(|h| IsIconic(h).as_bool());

        // Fast primary path: direct DWM desktop StretchBlt straight into the tiny target DIB!
        // Works for Chromium, Electron, WinUI 3, UWP, AND OpenGL/Vulkan 3D viewports (Blender)!
        if !is_minimized && !covered {
            captured = StretchBlt(
                dst_dc,
                0,
                0,
                out_w,
                out_h,
                screen_dc,
                left,
                top,
                width,
                height,
                SRCCOPY,
            )
            .as_bool();
        }

        // Fallback via PrintWindow -> StretchBlt if desktop capture failed or window was iconic
        if !captured {
            if let Some(hwnd) = target_hwnd {
                let src_dc = CreateCompatibleDC(screen_dc);
                let src_bmp = CreateCompatibleBitmap(screen_dc, whole.0, whole.1);
                if !src_dc.is_invalid() && !src_bmp.is_invalid() {
                    let old_src = SelectObject(src_dc, src_bmp);
                    if PrintWindow(hwnd, src_dc, PW_RENDERFULLCONTENT) != 0 {
                        captured = StretchBlt(
                            dst_dc, 0, 0, out_w, out_h, src_dc, inside.0, inside.1, width, height, SRCCOPY,
                        )
                        .as_bool();
                    }
                    let _ = SelectObject(src_dc, old_src);
                }
                if !src_bmp.is_invalid() {
                    let _ = DeleteObject(src_bmp);
                }
                if !src_dc.is_invalid() {
                    let _ = DeleteDC(src_dc);
                }
            }
        }

        // Final safety fallback via BitBlt if StretchBlt wasn't supported on an exotic display driver
        if !captured && !covered && out_w == width && out_h == height {
            captured = BitBlt(dst_dc, 0, 0, width, height, screen_dc, left, top, SRCCOPY).is_ok();
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: out_w,
                biHeight: -out_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];
        let lines = if captured {
            GetDIBits(
                dst_dc,
                dst_bmp,
                0,
                out_h as u32,
                Some(pixels.as_mut_ptr() as *mut core::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = SelectObject(dst_dc, old_dst);
        let _ = DeleteObject(dst_bmp);
        let _ = DeleteDC(dst_dc);
        ReleaseDC(None, screen_dc);

        if !captured || lines == 0 {
            return Err(anyhow!("StretchBlt / PrintWindow / GetDIBits capture failed"));
        }
        // Some windows draw nothing while they are covered. An empty picture would be read as an empty page.
        if covered && pixels.chunks_exact(4).all(|p| p[..3] == pixels[..3]) {
            return Err(anyhow!("The window behind did not draw itself"));
        }
        Ok(pixels)
    }
}
