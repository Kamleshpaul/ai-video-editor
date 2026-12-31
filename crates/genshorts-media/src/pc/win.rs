//! Video files on Windows, through Media Foundation: read and written by the graphics card where
//! it can, otherwise by Windows' own software. Pictures the `image` crate can't open go through WIC.
use super::export::{Format, RATE, Sink};
use super::picture::{Nv12, Raw, widened};
use super::sound::{Pieces, Stereo, to_stereo};
use crate::{MediaError, MediaInfo, Result, ThumbImage};
use genshorts_core::AssetKind;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{GENERIC_READ, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11Multithread,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::core::{GUID, HSTRING, Interface};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const WHOLE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
/// Media Foundation counts time in tenths of a microsecond.
const TICKS: f64 = 1e7;

impl From<windows::core::Error> for MediaError {
    fn from(e: windows::core::Error) -> Self {
        let why = e.message();
        MediaError::Message(if why.is_empty() { format!("Windows error {:#x}", e.code().0) } else { why })
    }
}

/// Makes this thread ready for COM and Media Foundation, once.
fn ready() -> Result<()> {
    struct Com(bool);
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Pairs with the CoInitializeEx that succeeded on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }
    thread_local! {
        // SAFETY: No arguments to get wrong. A thread already set up another way also works.
        static COM: Com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
    }
    static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    COM.with(|_| {});
    STARTED
        // SAFETY: Called once, for as long as the program runs.
        .get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| format!("Windows' media features didn't start: {}", e.message())))
        .clone()
        .map_err(MediaError::Message)
}

/// The graphics card, for decoding. One for everything.
fn card() -> Option<IMFDXGIDeviceManager> {
    struct Shared(IMFDXGIDeviceManager, ID3D11Device);
    // SAFETY: The manager is made to be used from many threads, and its device is told to expect it.
    unsafe impl Send for Shared {}
    static CARD: Mutex<Option<Option<Shared>>> = Mutex::new(None);
    let make = || -> Option<Shared> {
        if std::env::var_os("GENSHORTS_CPU").is_some() {
            return None;
        }
        let mut device: Option<ID3D11Device> = None;
        let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        // SAFETY: Every pointer is to a local that outlives the call.
        unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None) }.ok()?;
        let device = device?;
        let (mut token, mut manager) = (0, None);
        // SAFETY: The device is alive; the manager keeps it so.
        unsafe {
            let _ = device.cast::<ID3D11Multithread>().ok()?.SetMultithreadProtected(true);
            MFCreateDXGIDeviceManager(&mut token, &mut manager).ok()?;
            let manager = manager?;
            manager.ResetDevice(&device, token).ok()?;
            Some(Shared(manager, device))
        }
    };
    let mut kept = CARD.lock().unwrap_or_else(|e| e.into_inner());
    match &mut *kept {
        None => *kept = Some(make()),
        // After its driver was updated or reset it never works again.
        // SAFETY: A plain call on a live object.
        Some(Some(card)) if unsafe { card.1.GetDeviceRemovedReason() }.is_err() => {
            if let Some(new) = make() {
                *card = new;
            }
        }
        Some(_) => {}
    }
    kept.as_ref()?.as_ref().map(|c| c.0.clone())
}

fn attributes(count: u32) -> Result<IMFAttributes> {
    let mut made = None;
    // SAFETY: `made` outlives the call.
    unsafe { MFCreateAttributes(&mut made, count) }?;
    made.ok_or_else(|| MediaError::Message("Windows ran out of memory.".into()))
}

fn open(path: &Path, on_card: bool) -> Result<IMFSourceReader> {
    ready()?;
    let wanted = attributes(4)?;
    // SAFETY: Plain calls on live objects.
    unsafe {
        wanted.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        if on_card && let Some(card) = card() {
            wanted.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            wanted.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &card)?;
        }
        Ok(MFCreateSourceReaderFromURL(&HSTRING::from(path), &wanted)?)
    }
}

fn duration(reader: &IMFSourceReader) -> f64 {
    // SAFETY: The value is an unsigned number of ticks, which TryFrom checks.
    let ticks = unsafe { reader.GetPresentationAttribute(WHOLE, &MF_PD_DURATION) }.ok().and_then(|v| u64::try_from(&v).ok());
    ticks.unwrap_or(0) as f64 / TICKS
}

fn go_to(reader: &IMFSourceReader, seconds: f64) -> Result<()> {
    let to = PROPVARIANT::from((seconds.max(0.0) * TICKS) as i64);
    // SAFETY: Both pointers are to locals that outlive the call.
    Ok(unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &to) }?)
}

/// The next sample of a stream and its time in seconds. None at the end.
fn next_sample(reader: &IMFSourceReader, stream: u32) -> Result<Option<(f64, IMFSample)>> {
    loop {
        let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
        // SAFETY: Every pointer is to a local that outlives the call.
        unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)) }?;
        if let Some(sample) = sample {
            return Ok(Some((time as f64 / TICKS, sample)));
        }
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
            return Ok(None);
        }
    }
}

/// What a decoder makes: the picture inside its rows, which way it lies, and its colours.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// Size of the coded frame.
    w: usize,
    h: usize,
    /// The part to show.
    x: usize,
    y: usize,
    show_w: usize,
    show_h: usize,
    /// How wide that part is to be shown: old cameras make pixels that aren't square.
    wide: usize,
    turns: u8,
    bt601: bool,
    full_range: bool,
    fps: f64,
}

impl Shape {
    fn of(reader: &IMFSourceReader) -> Result<Self> {
        // SAFETY: Plain calls on live objects; the blob's length is that of the struct it holds.
        unsafe {
            let (now, own) = (reader.GetCurrentMediaType(VIDEO)?, reader.GetNativeMediaType(VIDEO, 0)?);
            let either = |key: &GUID| now.GetUINT32(key).or_else(|_| own.GetUINT32(key)).ok();
            let size = now.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
            let (mut x, mut y, mut show_w, mut show_h) = (0, 0, w, h);
            let mut blob = [0u8; std::mem::size_of::<MFVideoArea>()];
            for t in [&now, &own] {
                if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut blob, None).is_ok() {
                    let area: MFVideoArea = std::ptr::read_unaligned(blob.as_ptr().cast());
                    let (ax, ay) = (usize::from(area.OffsetX.value.max(0) as u16), usize::from(area.OffsetY.value.max(0) as u16));
                    let (aw, ah) = (area.Area.cx.max(0) as usize, area.Area.cy.max(0) as usize);
                    if aw > 0 && ah > 0 && ax + aw <= w && ay + ah <= h {
                        (x, y, show_w, show_h) = (ax & !1, ay & !1, aw & !1, ah & !1);
                        break;
                    }
                }
            }
            // Degrees counter-clockwise that stand it upright.
            let turn = now.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
            // Two pixels share a colour: a last one without a partner is left out.
            let (show_w, show_h) = ((show_w & !1).max(2), (show_h & !1).max(2));
            let pixel = now.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).or_else(|_| own.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO)).unwrap_or(0);
            let pixel = (pixel >> 32) as f64 / (pixel & 0xffff_ffff) as f64;
            // Nearly square ones are a mistake of rounding. None that lies on its side is known.
            let odd = turn % 180 == 0 && (0.4..2.5).contains(&pixel) && (pixel - 1.0).abs() > 0.01;
            let wide = if odd { (show_w as f64 * pixel).round() as usize & !1 } else { show_w };
            let rate = own.GetUINT64(&MF_MT_FRAME_RATE).or_else(|_| now.GetUINT64(&MF_MT_FRAME_RATE)).unwrap_or(0);
            let (n, d) = ((rate >> 32) as f64, (rate & 0xffff_ffff) as f64);
            let bt601 = match either(&MF_MT_YUV_MATRIX) {
                Some(m) if m != 0 => m == MFVideoTransferMatrix_BT601.0 as u32,
                // Unsaid: small video is taken for the old standard, as players do.
                _ => show_w.max(show_h) < 1280 && show_w.min(show_h) <= 576,
            };
            Ok(Self {
                w,
                h,
                x,
                y,
                show_w,
                show_h,
                wide,
                turns: ((360 - turn % 360) / 90 % 4) as u8,
                bt601,
                full_range: either(&MF_MT_VIDEO_NOMINAL_RANGE) == Some(MFNominalRange_0_255.0 as u32),
                fps: if d > 0.0 && n > 0.0 { n / d } else { 30.0 },
            })
        }
    }

    fn upright(&self) -> (u32, u32) {
        let (w, h) = (self.wide as u32, self.show_h as u32);
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }
}

/// Decodes to NV12 from here on, only the picture.
fn select_video(reader: &IMFSourceReader) -> Result<()> {
    // SAFETY: Plain calls on live objects.
    unsafe {
        reader.SetStreamSelection(ALL, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
    }
    Ok(())
}

pub(super) fn probe_video(path: &Path) -> Result<Option<MediaInfo>> {
    let reader = open(path, false).map_err(|_| MediaError::Message(format!("{}: Windows can't open this file.", path.display())))?;
    // SAFETY: Plain calls on live objects.
    let (own, sound) = unsafe { (reader.GetNativeMediaType(VIDEO, 0), reader.GetNativeMediaType(AUDIO, 0)) };
    let Ok(own) = own else { return Ok(None) };
    select_video(&reader).map_err(|e| {
        // SAFETY: As above.
        let hevc = unsafe { own.GetGUID(&MF_MT_SUBTYPE) }.is_ok_and(|kind| [MFVideoFormat_HEVC, MFVideoFormat_HEVC_ES].contains(&kind));
        let help = if hevc { "It is HEVC (H.265). Install \"HEVC Video Extensions\" from the Microsoft Store to use it.".to_string() } else { format!("Windows can't play its video: {e}") };
        MediaError::Message(format!("{}: {help}", path.display()))
    })?;
    let shape = Shape::of(&reader)?;
    let (width, height) = shape.upright();
    Ok(Some(MediaInfo { kind: AssetKind::Video, duration: duration(&reader), width, height, fps: shape.fps, has_audio: sound.is_ok() }))
}

/// Reads frames of a video, quickest when asked for in order.
pub(super) struct VideoReader {
    path: PathBuf,
    reader: IMFSourceReader,
    shrink: usize,
    on_card: bool,
    fps: f64,
    /// The latest frame that isn't after the time asked for, and the one after it. Each with its
    /// shape: calls that were recorded change it on the way.
    now: Option<(f64, IMFSample, Shape)>,
    next: Option<(f64, IMFSample, Shape)>,
    ended: bool,
    /// `now` as a picture, once it was made.
    made: Option<(f64, Raw)>,
}

impl VideoReader {
    pub fn open(path: &Path, shrink: usize) -> Result<Self> {
        let begin = |on_card: bool| -> Result<Self> {
            let reader = open(path, on_card)?;
            select_video(&reader)?;
            let fps = Shape::of(&reader)?.fps;
            Ok(Self { path: path.to_path_buf(), reader, shrink, on_card, fps, now: None, next: None, ended: false, made: None })
        };
        if card().is_some()
            && let Ok(mut on_card) = begin(true)
            // Some cards accept a video and then can't decode it.
            && on_card.read(0.0).is_ok()
        {
            return Ok(on_card);
        }
        begin(false)
    }

    /// The picture shown at `at` seconds.
    pub fn frame(&mut self, at: f64) -> Result<Raw> {
        match self.read(at) {
            Err(_) if self.on_card => {
                // The driver was reset: start again without it.
                let reader = open(&self.path, false)?;
                select_video(&reader)?;
                *self = Self {
                    path: self.path.clone(),
                    reader,
                    shrink: self.shrink,
                    on_card: false,
                    fps: self.fps,
                    now: None,
                    next: None,
                    ended: false,
                    made: None,
                };
                self.read(at)
            }
            done => done,
        }
    }

    fn pull(&mut self) -> Result<Option<(f64, IMFSample, Shape)>> {
        let Some((time, sample)) = next_sample(&self.reader, VIDEO)? else {
            self.ended = true;
            return Ok(None);
        };
        // The first frames may tell more about their shape than the file did.
        Ok(Some((time, sample, Shape::of(&self.reader)?)))
    }

    fn read(&mut self, at: f64) -> Result<Raw> {
        // Times are rounded in files; a frame a hair late still counts.
        let until = at + 0.25 / self.fps.max(1.0);
        let behind = self.now.as_ref().is_none_or(|n| n.0 > until);
        let far = self.next.as_ref().is_some_and(|n| until - n.0 > 2.0);
        if behind || far {
            go_to(&self.reader, at)?;
            (self.now, self.next, self.ended) = (None, None, false);
            self.now = self.pull()?;
        }
        loop {
            if self.next.is_none() && !self.ended {
                self.next = self.pull()?;
            }
            match self.next.take_if(|n| n.0 <= until) {
                Some(next) => self.now = Some(next),
                None => break,
            }
        }
        let (time, sample, shape) = self.now.as_ref().ok_or_else(|| MediaError::Message("The video has no picture here.".into()))?;
        if let Some((made, raw)) = &self.made
            && made == time
        {
            return Ok(raw.clone());
        }
        let raw = Arc::new(picture(sample, shape, self.shrink)?);
        self.made = Some((*time, raw.clone()));
        Ok(raw)
    }
}

/// Copies a decoded frame out of its buffer, which may be on the graphics card.
fn picture(sample: &IMFSample, s: &Shape, shrink: usize) -> Result<ThumbImage> {
    let nv12 = Nv12 { w: s.show_w, h: s.show_h, bt601: s.bt601, full_range: s.full_range, turns: s.turns };
    let make = |bytes: &[u8], pitch: usize| -> Result<ThumbImage> {
        // The colours follow the rows of brightness; some decoders add more rows than they say.
        let rows = (bytes.len() / pitch.max(1) * 2 / 3).max(s.h);
        if pitch < s.w || bytes.len() < rows * pitch + (s.y / 2 + s.show_h / 2) * pitch {
            return Err(MediaError::Message("The video's frames are smaller than they should be.".into()));
        }
        let cut = |first: usize, n: usize| -> Vec<u8> {
            let mut rows = Vec::with_capacity(n * s.show_w);
            (first..first + n).for_each(|r| rows.extend_from_slice(&bytes[r * pitch + s.x..][..s.show_w]));
            rows
        };
        let made = nv12.to_picture(&cut(s.y, s.show_h), &cut(rows + s.y / 2, s.show_h / 2), shrink);
        Ok(if s.wide == s.show_w { made } else { widened(&made, s.wide / shrink.max(1)) })
    };
    // SAFETY: The pointers are used only between Lock and Unlock, within the length Lock gave.
    unsafe {
        let buffer = if sample.GetBufferCount()? == 1 { sample.GetBufferByIndex(0)? } else { sample.ConvertToContiguousBuffer()? };
        if let Ok(flat) = buffer.cast::<IMF2DBuffer2>() {
            let (mut first, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0i32, std::ptr::null_mut(), 0u32);
            flat.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut first, &mut pitch, &mut start, &mut len)?;
            let skipped = (first as usize).wrapping_sub(start as usize);
            let made = if pitch > 0 && !first.is_null() && skipped <= len as usize {
                make(std::slice::from_raw_parts(first, len as usize - skipped), pitch as usize)
            } else {
                Err(MediaError::Message("The video's frames are upside down.".into()))
            };
            let _ = flat.Unlock2D();
            made
        } else {
            let (mut first, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut first, None, Some(&mut len))?;
            let made = if first.is_null() { Err(MediaError::Message("The video has an empty frame.".into())) } else { make(std::slice::from_raw_parts(first, len as usize), s.w) };
            let _ = buffer.Unlock();
            made
        }
    }
}

/// Reads a picture with straight transparency, for kinds the `image` crate can't, such as HEIC.
pub(super) fn still(path: &Path) -> Result<ThumbImage> {
    ready()?;
    // SAFETY: Plain calls on live objects; the buffer has the size the stride and height ask for.
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let as_rgba = wic.CreateFormatConverter()?;
        as_rgba.Initialize(&file.GetFrame(0)?, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut width, mut height) = (0, 0);
        as_rgba.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 || width > 30_000 || height > 30_000 {
            return Err(MediaError::Message("This picture is too large.".into()));
        }
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        as_rgba.CopyPixels(std::ptr::null(), width * 4, &mut rgba)?;
        Ok(ThumbImage { width, height, rgba })
    }
}

/// The sound of a file only Windows can read.
struct Sound {
    reader: IMFSourceReader,
    rate: u32,
    channels: usize,
    seconds: f64,
}

// SAFETY: Every thread that uses it is in the multithreaded apartment (`ready`), whose objects may
// be used from any of its threads, and `&mut self` keeps it to one at a time.
unsafe impl Send for Sound {}

pub(super) fn sound(path: &Path) -> Option<Box<dyn Pieces + Send>> {
    let reader = open(path, false).ok()?;
    // SAFETY: Plain calls on live objects.
    let (rate, channels) = unsafe {
        reader.SetStreamSelection(ALL, false).ok()?;
        reader.SetStreamSelection(AUDIO, true).ok()?;
        let wanted = MFCreateMediaType().ok()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
        reader.SetCurrentMediaType(AUDIO, None, &wanted).ok()?;
        let now = reader.GetCurrentMediaType(AUDIO).ok()?;
        (now.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?, now.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()?)
    };
    let seconds = duration(&reader);
    (rate > 0 && channels > 0).then(|| Box::new(Sound { reader, rate, channels: channels as usize, seconds }) as Box<dyn Pieces + Send>)
}

impl Pieces for Sound {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn seconds(&self) -> f64 {
        self.seconds
    }

    fn seek(&mut self, seconds: f64) -> Result<()> {
        ready()?;
        go_to(&self.reader, seconds - 0.1)
    }

    fn next(&mut self) -> Option<(f64, Vec<Stereo>)> {
        ready().ok()?;
        let (at, sample) = next_sample(&self.reader, AUDIO).ok()??;
        // SAFETY: The pointer is used only between Lock and Unlock, within the length Lock gave.
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            let (mut first, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut first, None, Some(&mut len)).ok()?;
            let bytes = if first.is_null() { &[] } else { std::slice::from_raw_parts(first, len as usize) };
            let all: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            let _ = buffer.Unlock();
            Some((at, all.chunks_exact(self.channels).map(to_stereo).collect()))
        }
    }
}

/// Encodes an `.mp4`.
pub(super) struct VideoWriter {
    writer: IMFSinkWriter,
    format: Format,
    video: u32,
    audio: u32,
    frames: Cell<i64>,
    samples: Cell<i64>,
}

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

impl VideoWriter {
    pub fn create(path: &Path, format: Format) -> Result<Self> {
        ready()?;
        let on_card = std::env::var_os("GENSHORTS_CPU").is_none();
        if on_card && let Ok(writer) = Self::begin(path, format, true) {
            return Ok(writer);
        }
        let _ = std::fs::remove_file(path);
        Self::begin(path, format, false).map_err(|e| {
            let help = if format.hevc { " This PC may not be able to make HEVC: choose H.264 instead." } else { "" };
            MediaError::Message(format!("The video can't be written: {e}{help}"))
        })
    }

    fn begin(path: &Path, f: Format, on_card: bool) -> Result<Self> {
        let wanted = attributes(2)?;
        // SAFETY: Plain calls on live objects.
        unsafe {
            wanted.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, u32::from(on_card))?;
            wanted.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &wanted)?;

            let picture = |kind: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pair(f.width, f.height))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pair(f.fps, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(t)
            };
            let made = picture(if f.hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
            made.SetUINT32(&MF_MT_AVG_BITRATE, f.bitrate)?;
            if !f.hevc {
                made.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            }
            let video = writer.AddStream(&made)?;
            let given = picture(&MFVideoFormat_NV12)?;
            given.SetUINT32(&MF_MT_DEFAULT_STRIDE, f.width)?;
            writer.SetInputMediaType(video, &given, None)?;

            let mut audio = 0;
            if f.sound {
                let sound = |kind: &GUID, bytes: u32| -> Result<IMFMediaType> {
                    let t = MFCreateMediaType()?;
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                    t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes)?;
                    Ok(t)
                };
                audio = writer.AddStream(&sound(&MFAudioFormat_AAC, 24_000)?)?;
                let given = sound(&MFAudioFormat_PCM, RATE * 4)?;
                given.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                given.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
                writer.SetInputMediaType(audio, &given, None)?;
            }
            writer.BeginWriting()?;
            Ok(Self { writer, format: f, video, audio, frames: Cell::new(0), samples: Cell::new(0) })
        }
    }

    fn send(&self, stream: u32, len: usize, fill: impl FnOnce(&mut [u8]), start: i64, end: i64) -> Result<()> {
        // SAFETY: The buffer was made with `len` bytes, and they are used only while it is locked.
        unsafe {
            let buffer = MFCreateMemoryBuffer(len as u32)?;
            let mut first = std::ptr::null_mut();
            buffer.Lock(&mut first, None, None)?;
            // Zeroed first: a slice may not hold memory nobody has written.
            first.write_bytes(0, len);
            fill(std::slice::from_raw_parts_mut(first, len));
            buffer.Unlock()?;
            buffer.SetCurrentLength(len as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(start)?;
            sample.SetSampleDuration(end - start)?;
            Ok(self.writer.WriteSample(stream, &sample)?)
        }
    }

    pub fn finish(self) -> Result<()> {
        // SAFETY: Writing began, and nothing is written after this.
        Ok(unsafe { self.writer.Finalize() }?)
    }
}

impl Sink for VideoWriter {
    fn picture(&mut self, nv12: &[u8]) -> Result<()> {
        let n = self.frames.replace(self.frames.get() + 1);
        let at = |n: i64| n * 10_000_000 / i64::from(self.format.fps);
        self.send(self.video, nv12.len(), |to| to.copy_from_slice(nv12), at(n), at(n + 1))
    }

    fn sound(&mut self, samples: &[Stereo]) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let n = self.samples.replace(self.samples.get() + samples.len() as i64);
        let at = |n: i64| n * 10_000_000 / i64::from(RATE);
        let fill = |to: &mut [u8]| {
            for (o, v) in to.as_chunks_mut::<2>().0.iter_mut().zip(samples.iter().flatten()) {
                o.copy_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
        };
        self.send(self.audio, samples.len() * 4, fill, at(n), at(n + samples.len() as i64))
    }
}
