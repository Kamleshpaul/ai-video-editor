//! Narrow ownership bridge handing a `ai_video_media::SharedPixelBuffer` (from `objc2`) to a
//! Rune `NativeSurface` (which uses `rune_objc`'s `CVPixelBuffer` wrapper).
//!
//! This is the only file in the `ai-video-editor` binary crate that uses `unsafe`.

use rune::NativeSurface;
use ai_video_media::SharedPixelBuffer;

/// Pushes an immutable, IOSurface-backed `CVPixelBuffer` onto `surface` without copying pixels.
pub fn push_shared_buffer(
    surface: &NativeSurface,
    buffer: &SharedPixelBuffer,
    frame_id: u64,
) -> Result<(), String> {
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
