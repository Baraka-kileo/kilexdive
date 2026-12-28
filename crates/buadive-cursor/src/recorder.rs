//! Records a part of the screen to an MP4 file. Only for an explicit request by the user.
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};

#[cfg(windows)]
#[path = "recorder/windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "recorder/macos.rs"]
mod platform;

#[cfg(windows)]
pub(crate) use platform::Media;

/// The longest recording.
pub const MAX_SECONDS: f32 = 60.;
#[cfg(any(windows, test))]
const FRAMES_A_SECOND: u32 = 20;
/// Encoders refuse pictures smaller or larger than this.
const SMALLEST: i32 = 64;
const LARGEST: (i32, i32) = (3840, 2160);

/// Records `(left, top, right, bottom)` of the screen without sound, for at most `MAX_SECONDS`.
/// Blocks until it is finished. When `stopped` turns true, what was recorded so far is finished and
/// kept. After any error no file is left behind. An existing file is never replaced.
pub fn record_region(
    rect: (i32, i32, i32, i32),
    seconds: f32,
    to: &Path,
    stopped: impl Fn() -> bool,
) -> Result<PathBuf> {
    let seconds = length(seconds)?;
    let (region, size) = sizes(rect)?;
    ensure!(
        to.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")),
        "The recording needs a file name that ends in .mp4"
    );
    ensure!(!to.exists(), "There is already a file at {}", to.display());
    // The ending must stay .mp4, because it decides the kind of file.
    let part = to.with_extension("part.mp4");
    ensure!(!part.exists(), "Another recording is using {}", part.display());
    let done = platform::record(region, size, seconds, &part, &stopped)
        .and_then(|()| std::fs::rename(&part, to).context("The recording could not be saved"));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(to.to_path_buf())
}

fn length(seconds: f32) -> Result<f32> {
    ensure!(seconds.is_finite() && seconds > 0., "A recording needs a length in seconds");
    Ok(seconds.clamp(0.5, MAX_SECONDS))
}

/// `(left, top, width, height)` to capture, and the width and height of the video. All sizes are
/// even, which the encoder needs, and a very large area is made smaller.
#[allow(clippy::type_complexity)]
fn sizes((left, top, right, bottom): (i32, i32, i32, i32)) -> Result<((i32, i32, i32, i32), (i32, i32))> {
    let (w, h) = (right.saturating_sub(left) & !1, bottom.saturating_sub(top) & !1);
    ensure!(w >= SMALLEST && h >= SMALLEST, "That area is too small to record");
    let scale = (LARGEST.0 as f32 / w as f32).min(LARGEST.1 as f32 / h as f32).min(1.);
    if scale == 1. {
        return Ok(((left, top, w, h), (w, h)));
    }
    let fit = |v: i32| (v as f32 * scale) as i32 & !1;
    let size = (fit(w), fit(h));
    ensure!(size.0 >= SMALLEST && size.1 >= SMALLEST, "That area is too long and narrow to record");
    Ok(((left, top, w, h), size))
}

/// Bits per second. Screens have sharp edges and little movement.
#[cfg(any(windows, test))]
fn bit_rate((w, h): (i32, i32)) -> u32 {
    (w as u64 * h as u64 * u64::from(FRAMES_A_SECOND) / 8).clamp(1_500_000, 16_000_000) as u32
}

/// Two numbers in one attribute, as Media Foundation stores sizes and rates.
#[cfg(any(windows, test))]
fn pair(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_get_even_sizes_that_an_encoder_accepts() {
        assert_eq!(sizes((-1921, 10, -1000, 611)).unwrap(), ((-1921, 10, 920, 600), (920, 600)));
        assert!(sizes((0, 0, 30, 400)).is_err() && sizes((100, 100, 0, 0)).is_err());
        let (region, size) = sizes((0, 0, 5120, 1440)).unwrap();
        assert_eq!((region, size), ((0, 0, 5120, 1440), (3840, 1080)));
        assert!(sizes((0, 0, 40_000, 100)).is_err());
    }

    #[test]
    fn length_and_quality_have_limits() {
        assert_eq!(length(3.).unwrap(), 3.);
        assert_eq!(length(900.).unwrap(), MAX_SECONDS);
        assert!(length(0.).is_err() && length(f32::NAN).is_err() && length(-2.).is_err());
        assert_eq!(bit_rate((64, 64)), 1_500_000);
        assert_eq!(bit_rate((1920, 1080)), 5_184_000);
        assert_eq!(bit_rate((3840, 2160)), 16_000_000);
        assert_eq!(pair(1920, 1080), 0x0000_0780_0000_0438);
    }

    #[test]
    fn a_bad_name_or_an_existing_file_is_refused_before_anything_starts() {
        let area = (0, 0, 200, 200);
        assert!(record_region(area, 1., Path::new("clip.avi"), || false).is_err());
        let file = std::env::temp_dir().join(format!("buadive-keep-{}.mp4", std::process::id()));
        std::fs::write(&file, b"mine").unwrap();
        assert!(record_region(area, 1., &file, || false).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"mine");
        std::fs::remove_file(&file).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "records two seconds of the real screen and deletes the file"]
    fn records_the_real_screen() {
        let file = std::env::temp_dir().join(format!("buadive-clip-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let start = std::time::Instant::now();
        let saved = record_region((0, 0, 641, 481), 2., &file, || false).unwrap();
        assert!(start.elapsed().as_secs_f32() < 8.);
        let bytes = std::fs::read(&saved).unwrap();
        std::fs::remove_file(&saved).unwrap();
        assert!(bytes.len() > 1000 && &bytes[4..8] == b"ftyp");
    }
}
