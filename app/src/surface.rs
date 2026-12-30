//! Hands finished preview frames to a Rune `NativeSurface`.
//!
//! This is the only file in the `ai-video-editor` binary crate that uses `unsafe`.

use ai_video_media::SharedPixelBuffer;
use rune::NativeSurface;

/// Pushes an immutable, IOSurface-backed `CVPixelBuffer` onto `surface` without copying pixels.
#[cfg(target_os = "macos")]
pub fn push_shared_buffer(surface: &NativeSurface, buffer: &SharedPixelBuffer, frame_id: u64) -> Result<(), String> {
    let raw = objc2_core_foundation::CFRetained::as_ptr(&buffer.0)
        .as_ptr()
        .cast::<std::ffi::c_void>();
    // SAFETY: `buffer` holds a live `CFRetained<CVPixelBuffer>` that stays alive for this call.
    // By `SharedPixelBuffer`'s contract, writes have completed and the buffer is immutable after
    // wrapping. `PixelBuffer::from_raw` calls `CFRetain` without consuming `buffer`'s retain, so
    // both `SharedPixelBuffer` and Rune's `PixelBuffer` own independent retains.
    let rune_pb = unsafe { rune::native_surface::macos::PixelBuffer::from_raw(raw) }?;
    surface.push(rune_pb, frame_id)
}

/// Pushes an opaque sRGB frame onto `surface`.
#[cfg(windows)]
pub fn push_shared_buffer(surface: &NativeSurface, buffer: &SharedPixelBuffer, frame_id: u64) -> Result<(), String> {
    use rune::native_surface::{ByteFrame, ColorInfo, Format};
    let frame = ByteFrame::new(buffer.0.width, buffer.0.height, Format::Rgbx, ColorInfo::default(), [buffer.0.rgba.clone(), Vec::new()]);
    surface.push_bytes(frame, frame_id)
}
