//! The camera through Media Foundation, which is part of Windows.
use super::{explain, is_dark, to_pixmap};
use crate::recorder::Media;
use anyhow::{anyhow, bail, Result};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, IMFSample, IMFSourceReader, MFCreateAttributes,
    MFCreateMediaType, MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFMediaType_Video,
    MFVideoFormat_RGB32, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::CoTaskMemFree;

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Time for the camera to adjust to the light, counted from its first picture.
const SETTLE: Duration = Duration::from_millis(800);
/// A picture that is still dark after this is probably of a dark room.
const ENOUGH: Duration = Duration::from_millis(1600);
/// A camera that sends nothing for this long does not work.
const PATIENCE: Duration = Duration::from_secs(8);

fn plain(e: windows::core::Error) -> anyhow::Error {
    anyhow!(explain(e.code().0 as u32))
}

pub(super) fn take_photo() -> Result<Pixmap> {
    let _media = Media::start()?;
    let cameras = cameras().map_err(plain)?;
    if cameras.is_empty() {
        bail!("I found no camera on this computer");
    }
    // The first one is the default. Another is used only if that one does not work.
    let mut problem = None;
    for camera in &cameras {
        match photo_with(camera) {
            Ok(picture) => return Ok(picture),
            Err(e) => problem = problem.or(Some(e)),
        }
    }
    Err(problem.unwrap_or_else(|| anyhow!("The camera did not work")))
}

fn new_attributes() -> windows::core::Result<IMFAttributes> {
    let mut attributes: Option<IMFAttributes> = None;
    unsafe { MFCreateAttributes(&mut attributes, 1)? };
    attributes.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))
}

fn cameras() -> windows::core::Result<Vec<IMFActivate>> {
    let wanted = new_attributes()?;
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    unsafe {
        wanted.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        // Windows hands over the list and each entry. Both are released here or by the caller.
        let found = std::slice::from_raw_parts_mut(list, count as usize).iter_mut().filter_map(Option::take).collect();
        CoTaskMemFree(Some(list as *const core::ffi::c_void));
        Ok(found)
    }
}

/// Switches the camera off whatever happens.
struct On<'a> {
    camera: &'a IMFActivate,
    source: IMFMediaSource,
}

impl Drop for On<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.source.Shutdown();
            let _ = self.camera.ShutdownObject();
        }
    }
}

fn photo_with(camera: &IMFActivate) -> Result<Pixmap> {
    let source: IMFMediaSource = unsafe { camera.ActivateObject() }.map_err(plain)?;
    let on = On { camera, source };
    let reader = open(&on.source).map_err(plain)?;
    let begin = Instant::now();
    let mut first: Option<Instant> = None;
    loop {
        if first.is_none() && begin.elapsed() > PATIENCE {
            bail!("The camera is on but sends no picture");
        }
        let Some(sample) = next(&reader)? else { continue };
        let since = first.get_or_insert_with(Instant::now).elapsed();
        if since < SETTLE {
            continue;
        }
        let picture = read(&reader, &sample).map_err(plain)?
            .ok_or_else(|| anyhow!("The camera sent a picture I could not read"))?;
        if since >= ENOUGH || !is_dark(&picture) {
            return Ok(picture);
        }
    }
}

fn open(source: &IMFMediaSource) -> windows::core::Result<IMFSourceReader> {
    let options = new_attributes()?;
    unsafe {
        // Lets Windows turn whatever the camera sends into plain colours.
        options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(source, &options)?;
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(STREAM, None, &kind)?;
        Ok(reader)
    }
}

/// The next picture, or `None` when the camera only reports that it is getting ready.
fn next(reader: &IMFSourceReader) -> Result<Option<IMFSample>> {
    let mut flags = 0u32;
    let mut sample: Option<IMFSample> = None;
    unsafe { reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)) }.map_err(plain)?;
    if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
        bail!("The camera stopped");
    }
    Ok(sample)
}

fn read(reader: &IMFSourceReader, sample: &IMFSample) -> windows::core::Result<Option<Pixmap>> {
    unsafe {
        // Asked for each time, because a camera may change its size after it started.
        let kind = reader.GetCurrentMediaType(STREAM)?;
        let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as u32, size as u32);
        // Pictures in this format start at the bottom unless they say otherwise.
        let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(-(w as i32 * 4), |s| s as i32);
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut length = 0u32;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let picture = if data.is_null() {
            None
        } else {
            to_pixmap(std::slice::from_raw_parts(data, length as usize), w, h, stride)
        };
        buffer.Unlock()?;
        Ok(picture)
    }
}
