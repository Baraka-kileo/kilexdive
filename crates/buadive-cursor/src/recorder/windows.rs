//! MP4 through Media Foundation, which is part of Windows.
use super::{bit_rate, pair, FRAMES_A_SECOND};
use crate::screenshot::capture_without;
use anyhow::{anyhow, bail, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFByteStream, IMFMediaType, IMFSinkWriter, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video, MFShutdown,
    MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    MFSTARTUP_LITE, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Units of time in Media Foundation, per second.
const TICKS: u64 = 10_000_000;

/// Media Foundation is ready while this exists. Everything made with it must be gone before.
pub(crate) struct Media {
    com: bool,
}

impl Media {
    pub(crate) fn start() -> Result<Self> {
        // A thread that already uses COM in another way works too, but is not ours to close.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let media = Self { com };
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
            // `Drop` would shut down what never started.
            std::mem::forget(media);
            if com {
                unsafe { CoUninitialize() };
            }
            return Err(anyhow!("Video is not available on this computer: {}", e.message()));
        }
        Ok(media)
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

pub(super) fn record(
    region: (i32, i32, i32, i32),
    size: (i32, i32),
    seconds: f32,
    to: &Path,
    stopped: &dyn Fn() -> bool,
) -> Result<()> {
    let _media = Media::start()?;
    // The writer is dropped at the end of this call, before Media Foundation closes.
    write(region, size, seconds, to, stopped)
}

fn write(
    region: (i32, i32, i32, i32),
    size: (i32, i32),
    seconds: f32,
    to: &Path,
    stopped: &dyn Fn() -> bool,
) -> Result<()> {
    let (writer, stream) = open(size, to).context("Windows could not make an MP4 video here")?;
    let every = Duration::from_secs(1) / FRAMES_A_SECOND;
    let whole = Duration::from_secs_f32(seconds);
    let start = Instant::now();
    let mut frames = 0u32;
    let mut due = Duration::ZERO;
    'frames: loop {
        loop {
            if stopped() {
                break 'frames;
            }
            let now = start.elapsed();
            if now >= due {
                break;
            }
            std::thread::sleep((due - now).min(Duration::from_millis(20)));
        }
        let now = start.elapsed();
        if now >= whole {
            break;
        }
        let picture = capture_without(None, region, size.0, size.1).context("The screen could not be read")?;
        add(&writer, stream, &picture, now, every).context("Windows stopped writing the video")?;
        frames += 1;
        // On a slow computer frames are left out, and the time stays right.
        while due <= start.elapsed() {
            due += every;
        }
    }
    if frames == 0 {
        bail!("The recording was stopped before it began");
    }
    unsafe { writer.Finalize() }.context("Windows could not finish the video")
}

fn video_type(kind: &windows::core::GUID, (w, h): (i32, i32)) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let media = MFCreateMediaType()?;
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetGUID(&MF_MT_SUBTYPE, kind)?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pair(w as u32, h as u32))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pair(FRAMES_A_SECOND, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        Ok(media)
    }
}

fn open(size: (i32, i32), to: &Path) -> windows::core::Result<(IMFSinkWriter, u32)> {
    unsafe {
        let name = HSTRING::from(to.as_os_str());
        let writer = MFCreateSinkWriterFromURL(&name, None::<&IMFByteStream>, None::<&IMFAttributes>)?;
        let out = video_type(&MFVideoFormat_H264, size)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bit_rate(size))?;
        let stream = writer.AddStream(&out)?;
        let input = video_type(&MFVideoFormat_RGB32, size)?;
        // Without this, rows are read from the bottom up.
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, size.0 as u32 * 4)?;
        writer.SetInputMediaType(stream, &input, None::<&IMFAttributes>)?;
        writer.BeginWriting()?;
        Ok((writer, stream))
    }
}

fn add(writer: &IMFSinkWriter, stream: u32, bgra: &[u8], at: Duration, lasts: Duration) -> windows::core::Result<()> {
    let ticks = |d: Duration| (d.as_nanos() as u64 / (1_000_000_000 / TICKS)) as i64;
    unsafe {
        let buffer = MFCreateMemoryBuffer(bgra.len() as u32)?;
        let mut data: *mut u8 = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        // The buffer was made with exactly this length.
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), data, bgra.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bgra.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(ticks(at))?;
        sample.SetSampleDuration(ticks(lasts))?;
        writer.WriteSample(stream, &sample)
    }
}
