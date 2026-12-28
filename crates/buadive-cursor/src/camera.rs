//! Takes one photo with the camera. Only for an explicit request by the user, and nothing is saved.
use anyhow::Result;
use tiny_skia::Pixmap;

#[cfg(windows)]
#[path = "camera/windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "camera/macos.rs"]
mod platform;

/// Turns the camera on, waits about a second for the picture to get bright, takes one photo and
/// turns the camera off again. Blocks while it does.
pub fn take_photo() -> Result<Pixmap> {
    platform::take_photo()
}

/// Makes a picture from camera rows of blue, green, red and an unused byte. With a negative `stride`
/// the lowest row comes first. `None` if there are too few bytes.
#[cfg(any(windows, test))]
fn to_pixmap(bgrx: &[u8], w: u32, h: u32, stride: i32) -> Option<Pixmap> {
    let (row, step) = (w as usize * 4, stride.unsigned_abs() as usize);
    if w == 0 || h == 0 || step < row || bgrx.len() < step * (h as usize - 1) + row {
        return None;
    }
    let mut picture = Pixmap::new(w, h)?;
    for (y, to) in picture.data_mut().chunks_exact_mut(row).enumerate() {
        let from = if stride < 0 { h as usize - 1 - y } else { y } * step;
        for (d, s) in to.chunks_exact_mut(4).zip(bgrx[from..from + row].chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
    }
    Some(picture)
}

/// Cameras start with black pictures while they adjust to the light.
#[cfg(any(windows, test))]
fn is_dark(picture: &Pixmap) -> bool {
    let (mut total, mut count) = (0u64, 0u64);
    for p in picture.pixels().iter().step_by(97) {
        total += u64::from(p.red()) + u64::from(p.green()) + u64::from(p.blue());
        count += 3;
    }
    total < count * 14
}

/// What to tell the user about a Windows error code.
#[cfg(any(windows, test))]
fn explain(code: u32) -> String {
    match code {
        // Access denied.
        0x8007_0005 => "Windows does not let apps use the camera. Turn it on in Settings, Privacy & security, Camera, including \"Let desktop apps access your camera\"".into(),
        // Taken by another program, or it could not start because of that.
        0xC00D_3EA3 | 0xC00D_3704 | 0x8007_0020 | 0x8007_00AA => "Another app is using the camera. Close that app and try again".into(),
        // Unplugged.
        0xC00D_3EA2 | 0x8007_001F | 0x8007_048F => "The camera was disconnected or is switched off".into(),
        _ => format!("The camera did not work (Windows error {code:08X})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_rows_become_a_picture_the_right_way_up() {
        // Two rows of one pixel, each followed by four bytes of padding.
        let bytes = [1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0];
        let colors = |stride| {
            let picture = to_pixmap(&bytes, 1, 2, stride).unwrap();
            picture.pixels().iter().map(|p| (p.red(), p.green(), p.blue(), p.alpha())).collect::<Vec<_>>()
        };
        assert_eq!(colors(8), [(3, 2, 1, 255), (6, 5, 4, 255)]);
        assert_eq!(colors(-8), [(6, 5, 4, 255), (3, 2, 1, 255)]);
        assert!(to_pixmap(&bytes, 1, 3, 8).is_none() && to_pixmap(&bytes, 3, 1, 8).is_none());
        assert!(to_pixmap(&bytes, 0, 2, 8).is_none());
    }

    #[test]
    fn the_first_black_pictures_are_noticed() {
        let mut picture = Pixmap::new(200, 100).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(4, 5, 4, 255));
        assert!(is_dark(&picture));
        picture.fill(tiny_skia::Color::from_rgba8(60, 50, 40, 255));
        assert!(!is_dark(&picture));
    }

    #[test]
    fn camera_problems_are_told_in_plain_words() {
        assert!(explain(0x8007_0005).contains("Settings"));
        assert!(explain(0xC00D_3EA3).contains("Another app"));
        assert!(explain(0x1234_5678).contains("12345678"));
    }

    #[test]
    #[ignore = "turns the real camera on for about a second"]
    fn takes_a_real_photo() {
        let picture = take_photo().unwrap();
        assert!(picture.width() >= 160 && picture.height() >= 120);
    }
}
