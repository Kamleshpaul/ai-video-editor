//! Shared Core Image, Core Video, color space, ImageIO, and placeholder helpers.
use crate::{MediaError, Result, ThumbImage};
use objc2::{AnyThread, Message};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceLinearSRGB,
    kCGColorSpaceSRGB,
};
use objc2_core_image::{
    CIColor, CIContext, CIContextOption, CIImage, CIImageOption, CIVector,
    kCIContextCacheIntermediates, kCIContextHighQualityDownsample, kCIContextOutputColorSpace,
    kCIContextUseSoftwareRenderer, kCIContextWorkingColorSpace, kCIImageApplyOrientationProperty,
    kCIFormatRGBA8, kCIImageToneMapHDRtoSDR,
};
use objc2_core_video::{
    CVAttachmentMode, CVBuffer, CVImageBufferCreateColorSpaceFromAttachments, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunctionKey,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrixKey,
    kCVPixelBufferBytesPerRowAlignmentKey, kCVPixelBufferCGImageCompatibilityKey,
    kCVPixelBufferCGBitmapContextCompatibilityKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSString, NSURL};
use objc2_image_io::CGImageDestination;
use genshorts_core::Rgba;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// Thread-safe wrapper around a reusable Metal-backed `CIContext`.
pub(crate) struct SharedCIContext(pub Retained<CIContext>);
// SAFETY: Apple documents CIContext as thread-safe and immutable after construction.
unsafe impl Send for SharedCIContext {}
// SAFETY: Same as above.
unsafe impl Sync for SharedCIContext {}

/// Thread-safe wrapper around an immutable `CIImage`.
#[derive(Clone)]
pub(crate) struct SendCIImage(pub Retained<CIImage>);
// SAFETY: CIImage instances are immutable value graphs safe to share across threads.
unsafe impl Send for SendCIImage {}
// SAFETY: Same as above.
unsafe impl Sync for SendCIImage {}

struct SendColorSpace(CFRetained<CGColorSpace>);
// SAFETY: CGColorSpace is immutable and thread-safe.
unsafe impl Send for SendColorSpace {}
// SAFETY: Same as above.
unsafe impl Sync for SendColorSpace {}

pub(crate) fn srgb_color_space() -> &'static CGColorSpace {
    static CS: OnceLock<SendColorSpace> = OnceLock::new();
    &CS.get_or_init(|| {
        // SAFETY: kCGColorSpaceSRGB is a built-in constant color space.
        let cs = unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) }
            .expect("system sRGB color space");
        SendColorSpace(cs)
    })
    .0
}

/// Rec.709 as Core Video reads it back from a tagged buffer (gamma 1.961). Not
/// `kCGColorSpaceITUR_709`, which encodes with gamma 2.4 and washes every frame out.
pub(crate) fn rec709_color_space() -> &'static CGColorSpace {
    static CS: OnceLock<SendColorSpace> = OnceLock::new();
    &CS.get_or_init(|| {
        // SAFETY: the keys and values are Core Video's own constant strings, and the dictionary is
        // only read during the call.
        let cs = unsafe {
            let tags = CFDictionary::from_slices(
                &[
                    kCVImageBufferColorPrimariesKey,
                    kCVImageBufferTransferFunctionKey,
                    kCVImageBufferYCbCrMatrixKey,
                ],
                &[
                    kCVImageBufferColorPrimaries_ITU_R_709_2,
                    kCVImageBufferTransferFunction_ITU_R_709_2,
                    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                ],
            );
            CVImageBufferCreateColorSpaceFromAttachments(tags.as_opaque())
        }
        .expect("system Rec.709 color space");
        SendColorSpace(cs)
    })
    .0
}

pub(crate) fn linear_srgb_color_space() -> &'static CGColorSpace {
    static CS: OnceLock<SendColorSpace> = OnceLock::new();
    &CS.get_or_init(|| {
        // SAFETY: kCGColorSpaceLinearSRGB is a built-in constant color space.
        let cs = unsafe { CGColorSpace::with_name(Some(kCGColorSpaceLinearSRGB)) }
            .expect("system linear sRGB color space");
        SendColorSpace(cs)
    })
    .0
}

pub(crate) fn shared_ci_context() -> &'static CIContext {
    static CTX: OnceLock<SharedCIContext> = OnceLock::new();
    &CTX.get_or_init(|| {
        let working_cs = linear_srgb_color_space();
        let output_cs = rec709_color_space();
        let use_sw = NSNumber::new_bool(false);
        let cache_int = NSNumber::new_bool(false);
        let hq_down = NSNumber::new_bool(true);

        // SAFETY: Keys and values are valid NS/CF objects matching CIContextOption expectations.
        let ctx = unsafe {
            let working_ref: &AnyObject = &*(working_cs as *const CGColorSpace as *const AnyObject);
            let output_ref: &AnyObject = &*(output_cs as *const CGColorSpace as *const AnyObject);
            let keys: &[&CIContextOption] = &[
                kCIContextUseSoftwareRenderer,
                kCIContextCacheIntermediates,
                kCIContextHighQualityDownsample,
                kCIContextWorkingColorSpace,
                kCIContextOutputColorSpace,
            ];
            let values: &[&AnyObject] = &[&use_sw, &cache_int, &hq_down, working_ref, output_ref];
            let opts = NSDictionary::<CIContextOption, AnyObject>::from_slices(keys, values);
            CIContext::contextWithOptions(Some(&opts))
        };
        SharedCIContext(ctx)
    })
    .0
}

/// Returns a separate `CIContext` with sRGB output for still PNGs so sRGB values match exactly.
pub(crate) fn srgb_ci_context() -> &'static CIContext {
    static CTX: OnceLock<SharedCIContext> = OnceLock::new();
    &CTX.get_or_init(|| {
        let working_cs = linear_srgb_color_space();
        let output_cs = srgb_color_space();
        let use_sw = NSNumber::new_bool(false);
        let cache_int = NSNumber::new_bool(false);
        let hq_down = NSNumber::new_bool(true);

        // SAFETY: Keys and values are valid NS/CF objects matching CIContextOption expectations.
        let ctx = unsafe {
            let working_ref: &AnyObject = &*(working_cs as *const CGColorSpace as *const AnyObject);
            let output_ref: &AnyObject = &*(output_cs as *const CGColorSpace as *const AnyObject);
            let keys: &[&CIContextOption] = &[
                kCIContextUseSoftwareRenderer,
                kCIContextCacheIntermediates,
                kCIContextHighQualityDownsample,
                kCIContextWorkingColorSpace,
                kCIContextOutputColorSpace,
            ];
            let values: &[&AnyObject] = &[&use_sw, &cache_int, &hq_down, working_ref, output_ref];
            let opts = NSDictionary::<CIContextOption, AnyObject>::from_slices(keys, values);
            CIContext::contextWithOptions(Some(&opts))
        };
        SharedCIContext(ctx)
    })
    .0
}

pub(crate) fn ci_color(c: Rgba) -> Retained<CIColor> {
    let cs = srgb_color_space();
    let r = c.r.clamp(0.0, 1.0) as f64;
    let g = c.g.clamp(0.0, 1.0) as f64;
    let b = c.b.clamp(0.0, 1.0) as f64;
    let a = c.a.clamp(0.0, 1.0) as f64;
    // SAFETY: Valid sRGB CGColorSpace and finite color components.
    unsafe { CIColor::colorWithRed_green_blue_alpha_colorSpace(r, g, b, a, cs) }
        .unwrap_or_else(|| unsafe { CIColor::colorWithRed_green_blue_alpha(r, g, b, a) })
}

pub(crate) fn solid_color_image(c: Rgba, width: f64, height: f64) -> Retained<CIImage> {
    let color = ci_color(c);
    // SAFETY: Valid CIColor and finite positive rect.
    unsafe {
        let base = CIImage::imageWithColor(&color);
        base.imageByCroppingToRect(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height)))
    }
}

pub(crate) fn transparent_image(width: f64, height: f64) -> Retained<CIImage> {
    solid_color_image(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }, width, height)
}

pub(crate) fn apply_filter(
    image: &CIImage,
    name: &str,
    params: &[(&str, &AnyObject)],
) -> Option<Retained<CIImage>> {
    let ns_name = NSString::from_str(name);
    let keys: Vec<Retained<NSString>> = params.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|s| s.as_ref()).collect();
    let val_refs: Vec<&AnyObject> = params.iter().map(|(_, v)| *v).collect();
    let dict = NSDictionary::<NSString, AnyObject>::from_slices(&key_refs, &val_refs);
    // SAFETY: Dictionary keys and values are valid NSString/AnyObject pairs; Core Image returns
    // the filtered image or None/input safely.
    unsafe { Some(image.imageByApplyingFilter_withInputParameters(&ns_name, &dict)) }
}

pub(crate) fn tx_translation(tx: f64, ty: f64) -> objc2_core_foundation::CGAffineTransform {
    objc2_core_foundation::CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx, ty }
}

pub(crate) fn tx_scale(sx: f64, sy: f64) -> objc2_core_foundation::CGAffineTransform {
    objc2_core_foundation::CGAffineTransform { a: sx, b: 0.0, c: 0.0, d: sy, tx: 0.0, ty: 0.0 }
}

pub(crate) fn tx_rotation(rad: f64) -> objc2_core_foundation::CGAffineTransform {
    let (s, c) = rad.sin_cos();
    objc2_core_foundation::CGAffineTransform { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
}

pub(crate) fn tx_identity() -> objc2_core_foundation::CGAffineTransform {
    objc2_core_foundation::CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 }
}

pub(crate) fn ci_filter_image(
    name: &str,
    params: &[(&str, &AnyObject)],
) -> Option<Retained<CIImage>> {
    let ns_name = NSString::from_str(name);
    let keys: Vec<Retained<NSString>> = params.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|s| s.as_ref()).collect();
    let val_refs: Vec<&AnyObject> = params.iter().map(|(_, v)| *v).collect();
    let dict = NSDictionary::<NSString, AnyObject>::from_slices(&key_refs, &val_refs);
    // SAFETY: Creates a built-in CIFilter by name with valid input parameter dictionary.
    unsafe {
        let filter = objc2_core_image::CIFilter::filterWithName_withInputParameters(&ns_name, Some(&dict))?;
        filter.outputImage()
    }
}

pub(crate) fn ci_vector_rect(rect: CGRect) -> Retained<CIVector> {
    // SAFETY: CIVector::vectorWithCGRect creates an immutable 4-element vector.
    unsafe { CIVector::vectorWithCGRect(rect) }
}

pub(crate) fn ci_vector4(x: f64, y: f64, z: f64, w: f64) -> Retained<CIVector> {
    // SAFETY: CIVector::vectorWithX_Y_Z_W creates an immutable 4-element vector.
    unsafe { CIVector::vectorWithX_Y_Z_W(x, y, z, w) }
}

pub(crate) fn ci_vector2(x: f64, y: f64) -> Retained<CIVector> {
    // SAFETY: CIVector::vectorWithX_Y creates an immutable 2-element vector.
    unsafe { CIVector::vectorWithX_Y(x, y) }
}

/// Applies a rounded-rectangle mask in image coordinates (`rect`) with corner `radius`.
pub(crate) fn apply_rounded_rect_mask(
    image: &CIImage,
    rect: CGRect,
    radius: f64,
) -> Retained<CIImage> {
    if radius <= 0.5 {
        return image.retain();
    }
    let clamped_r = radius.min(rect.size.width * 0.5).min(rect.size.height * 0.5);
    let ext = ci_vector_rect(rect);
    let r_num = NSNumber::new_f64(clamped_r);
    let mask = ci_filter_image(
        "CIRoundedRectangleGenerator",
        &[("inputExtent", &ext), ("inputRadius", &r_num)],
    );
    let Some(mask) = mask else {
        return image.retain();
    };
    let bg = transparent_image(rect.origin.x + rect.size.width, rect.origin.y + rect.size.height);
    // SAFETY: Valid CIImages.
    unsafe {
        apply_filter(
            image,
            "CIBlendWithMask",
            &[("inputBackgroundImage", &bg), ("inputMaskImage", &mask)],
        )
        .map(|o| o.imageByCroppingToRect(rect))
        .unwrap_or_else(|| image.retain())
    }
}

pub(crate) fn tag_pixel_buffer_rec709(pb: &CVPixelBuffer) {
    // SAFETY: CVBuffer::set_attachment safely attaches immutable CoreFoundation string constants.
    unsafe {
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferColorPrimariesKey,
            kCVImageBufferColorPrimaries_ITU_R_709_2,
            CVAttachmentMode::ShouldPropagate,
        );
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferTransferFunctionKey,
            kCVImageBufferTransferFunction_ITU_R_709_2,
            CVAttachmentMode::ShouldPropagate,
        );
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferYCbCrMatrixKey,
            kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            CVAttachmentMode::ShouldPropagate,
        );
    }
}

pub(crate) fn iosurface_bgra_attributes() -> Retained<NSDictionary<NSString, AnyObject>> {
    let fmt = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
    let empty_dict = NSDictionary::<NSString, AnyObject>::dictionary();
    let yes = NSNumber::new_bool(true);
    let align = NSNumber::new_u32(64);
    // SAFETY: CVPixelBuffer key constants are valid CFStrings toll-free bridged to NSString.
    unsafe {
        let fmt_key = &*(kCVPixelBufferPixelFormatTypeKey() as *const CFString as *const NSString);
        let io_key = &*(kCVPixelBufferIOSurfacePropertiesKey as *const CFString as *const NSString);
        let mtl_key = &*(kCVPixelBufferMetalCompatibilityKey as *const CFString as *const NSString);
        let cg_key = &*(kCVPixelBufferCGImageCompatibilityKey as *const CFString as *const NSString);
        let cgb_key =
            &*(kCVPixelBufferCGBitmapContextCompatibilityKey as *const CFString as *const NSString);
        let align_key =
            &*(kCVPixelBufferBytesPerRowAlignmentKey as *const CFString as *const NSString);
        NSDictionary::from_slices(
            &[fmt_key, io_key, mtl_key, cg_key, cgb_key, align_key],
            &[&fmt, &empty_dict, &yes, &yes, &yes, &align],
        )
    }
}

#[inline]
#[allow(non_snake_case)]
pub(crate) fn kCVPixelBufferPixelFormatTypeKey() -> &'static CFString {
    // SAFETY: Immutable Core Video constant CFString.
    unsafe { objc2_core_video::kCVPixelBufferPixelFormatTypeKey }
}

pub(crate) fn create_bgra_pixel_buffer(width: usize, height: usize) -> Result<CFRetained<CVPixelBuffer>> {
    let attrs = iosurface_bgra_attributes();
    let mut pb_out: *mut CVPixelBuffer = null_mut();
    // SAFETY: attrs is a valid CFDictionary toll-free bridged from NSDictionary; pb_out receives
    // a +1 retained CVPixelBuffer when status == 0.
    let status = unsafe {
        let cf_attrs: &CFDictionary = &*(Retained::as_ptr(&attrs) as *const CFDictionary);
        CVPixelBufferCreate(
            None,
            width,
            height,
            kCVPixelFormatType_32BGRA,
            Some(cf_attrs),
            NonNull::from(&mut pb_out),
        )
    };
    if status != 0 || pb_out.is_null() {
        return Err(MediaError::Message(format!(
            "CVPixelBufferCreate({width}x{height}) failed with status {status}"
        )));
    }
    // SAFETY: CVPixelBufferCreate returned kCVReturnSuccess (0) and a non-null +1 retained buffer.
    let pb = unsafe { CFRetained::from_raw(NonNull::new_unchecked(pb_out)) };
    tag_pixel_buffer_rec709(&pb);
    Ok(pb)
}

pub(crate) fn render_ci_to_pixel_buffer(
    ctx: &CIContext,
    image: &CIImage,
    pb: &CVPixelBuffer,
    bounds: CGRect,
    color_space: &CGColorSpace,
) {
    // SAFETY: CIContext, CIImage, CVPixelBuffer, and CGColorSpace are valid live objects.
    unsafe {
        ctx.render_toCVPixelBuffer_bounds_colorSpace(image, pb, bounds, Some(color_space));
    }
}

pub(crate) fn pixel_buffer_to_thumb(pb: &CVPixelBuffer) -> Result<ThumbImage> {
    let flags = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: Locking read-only before accessing CPU base address; unlocked before returning.
    let status = unsafe { CVPixelBufferLockBaseAddress(pb, flags) };
    if status != 0 {
        return Err(MediaError::Message(format!("CVPixelBufferLockBaseAddress failed: {status}")));
    }

    let result = (|| {
        // SAFETY: Buffer is locked read-only.
        let width = CVPixelBufferGetWidth(pb);
        let height = CVPixelBufferGetHeight(pb);
        let bpr = CVPixelBufferGetBytesPerRow(pb);
        let base = CVPixelBufferGetBaseAddress(pb) as *const u8;
        if base.is_null() || width == 0 || height == 0 {
            return Err(MediaError::Message("pixel buffer has empty base address".into()));
        }
        let mut rgba = vec![0u8; width * height * 4];
        for y in 0..height {
            // SAFETY: y < height and bpr >= width * 4 for 32BGRA buffers.
            let src = unsafe { std::slice::from_raw_parts(base.add(y * bpr), width * 4) };
            let dst = &mut rgba[y * width * 4..(y + 1) * width * 4];
            for x in 0..width {
                let i = x * 4;
                dst[i] = src[i + 2];     // R
                dst[i + 1] = src[i + 1]; // G
                dst[i + 2] = src[i];     // B
                dst[i + 3] = src[i + 3]; // A
            }
        }
        Ok(ThumbImage { width: width as u32, height: height as u32, rgba })
    })();

    // SAFETY: Matches the lock acquired above.
    unsafe {
        let _ = CVPixelBufferUnlockBaseAddress(pb, flags);
    }
    result
}

pub(crate) fn render_ci_to_thumb(
    ctx: &CIContext,
    image: &CIImage,
    width: usize,
    height: usize,
    color_space: &CGColorSpace,
) -> Result<ThumbImage> {
    let pb = create_bgra_pixel_buffer(width, height)?;
    let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
    render_ci_to_pixel_buffer(ctx, image, &pb, bounds, color_space);
    pixel_buffer_to_thumb(&pb)
}

pub(crate) fn thumb_to_png(img: &ThumbImage) -> Result<Vec<u8>> {
    let w = img.width as usize;
    let h = img.height as usize;
    if w == 0 || h == 0 || img.rgba.len() != w * h * 4 {
        return Err(MediaError::Message("invalid image buffer for PNG encoding".into()));
    }
    let cs = srgb_color_space();
    let bitmap_info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::OrderDefault.0;
    let mut bytes = img.rgba.clone();
    // SAFETY: bytes lives for the duration of CGImage creation via CGBitmapContextCreateImage,
    // which copies the backing pixels.
    let cg_img: CFRetained<CGImage> = unsafe {
        let ctx = CGBitmapContextCreate(
            bytes.as_mut_ptr() as *mut c_void,
            w,
            h,
            8,
            w * 4,
            Some(cs),
            bitmap_info,
        )
        .ok_or_else(|| MediaError::Message("CGBitmapContextCreate failed".into()))?;
        CGBitmapContextCreateImage(Some(&ctx))
            .ok_or_else(|| MediaError::Message("CGBitmapContextCreateImage failed".into()))?
    };

    let cf_data = CFMutableData::new(None, 0)
        .ok_or_else(|| MediaError::Message("CFMutableData::new failed".into()))?;
    let png_type = CFString::from_static_str("public.png");
    // SAFETY: Valid CFMutableData, UTType, and CGImage.
    let ok = unsafe {
        let Some(dest) = CGImageDestination::with_data(&cf_data, &png_type, 1, None) else {
            return Err(MediaError::Message("CGImageDestination::with_data failed".into()));
        };
        dest.add_image(&cg_img, None);
        dest.finalize()
    };
    if !ok {
        return Err(MediaError::Message("CGImageDestinationFinalize failed".into()));
    }
    // SAFETY: CFMutableData is a mutable CFData; copying out bytes before drop.
    let out = unsafe {
        let data_ref: &CFData = cf_data.as_ref();
        let len = data_ref.length() as usize;
        let ptr = data_ref.byte_ptr();
        if ptr.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(ptr, len).to_vec()
        }
    };
    Ok(out)
}

pub(crate) fn image_from_pixel_buffer(pb: &CVPixelBuffer) -> Retained<CIImage> {
    let tone_map = NSNumber::new_bool(true);
    // SAFETY: Valid CVPixelBuffer and CIImageOption key/value.
    unsafe {
        let opts = NSDictionary::<CIImageOption, AnyObject>::from_slices(
            &[kCIImageToneMapHDRtoSDR],
            &[&tone_map],
        );
        CIImage::imageWithCVPixelBuffer_options(pb, Some(&opts))
    }
}

pub(crate) fn image_from_cg_image(cg: &CGImage) -> Retained<CIImage> {
    // SAFETY: Valid CGImage.
    unsafe { CIImage::imageWithCGImage(cg) }
}

/// sRGB pixels whose colours are already multiplied by their alpha. The image shares them.
fn image_from_premultiplied(picture: &Arc<ThumbImage>) -> Retained<CIImage> {
    let (w, h) = (picture.width as usize, picture.height as usize);
    // SAFETY: `kCGColorSpaceSRGB` is a constant string.
    let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    let bytes = &picture.rgba[..(w * h * 4).min(picture.rgba.len())];
    let kept = picture.clone();
    let done = block2::RcBlock::new(move |_: NonNull<c_void>, _: usize| {
        let _ = &kept;
    });
    // SAFETY: nobody changes the pixels of a shared picture, and they stay where they are for as
    // long as `kept`, which goes with the block when the data is freed, on whatever thread.
    let data = unsafe { NSData::initWithBytesNoCopy_length_deallocator(NSData::alloc(), NonNull::from(bytes).cast(), bytes.len(), Some(&done)) };
    // SAFETY: `data` holds `h` rows of `w * 4` bytes, which Core Image keeps for itself.
    unsafe {
        CIImage::imageWithBitmapData_bytesPerRow_size_format_colorSpace(&data, w * 4, CGSize::new(w as f64, h as f64), kCIFormatRGBA8, srgb.as_deref())
    }
}

/// Bounded LRU cache for loaded still images (`AssetKind::Image`).
pub(crate) struct StillImageCache {
    max_entries: usize,
    entries: HashMap<(PathBuf, Option<SystemTime>), SendCIImage>,
    order: VecDeque<(PathBuf, Option<SystemTime>)>,
    /// Drawings as they last were, with the pixels they were made from.
    drawn: VecDeque<(Arc<ThumbImage>, SendCIImage)>,
}

impl Default for StillImageCache {
    fn default() -> Self {
        Self::new(16)
    }
}

impl StillImageCache {
    pub fn new(max_entries: usize) -> Self {
        Self { max_entries, entries: HashMap::new(), order: VecDeque::new(), drawn: VecDeque::new() }
    }

    pub fn load(&mut self, path: &Path) -> Option<Retained<CIImage>> {
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        let key = (path.to_path_buf(), mtime);
        if let Some(hit) = self.entries.get(&key) {
            return Some(hit.0.clone());
        }
        let img = load_still_ci_image(path)?;
        self.insert(key, SendCIImage(img.clone()));
        Some(img)
    }

    /// The same image again for the same pixels, so they go to the graphics card once.
    pub fn drawn(&mut self, picture: &Arc<ThumbImage>) -> Retained<CIImage> {
        let there = self.drawn.iter().position(|(p, _)| Arc::ptr_eq(p, picture)).and_then(|i| self.drawn.remove(i));
        let (_, img) = there.unwrap_or_else(|| (picture.clone(), SendCIImage(image_from_premultiplied(picture))));
        let out = img.0.clone();
        self.drawn.push_back((picture.clone(), img));
        let mut held: usize = self.drawn.iter().map(|(p, _)| p.rgba.len()).sum();
        while self.drawn.len() > 2 && held > 48 << 20 {
            held -= self.drawn.pop_front().map_or(0, |(p, _)| p.rgba.len());
        }
        out
    }

    fn insert(&mut self, key: (PathBuf, Option<SystemTime>), val: SendCIImage) {
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, val);
        while self.order.len() > self.max_entries {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }
}

pub(crate) fn load_still_ci_image(path: &Path) -> Option<Retained<CIImage>> {
    if !path.exists() {
        return None;
    }
    let path_str = path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath(&ns_path);
    let yes = NSNumber::new_bool(true);
    // SAFETY: Valid file NSURL and CIImageOption key/value pairs.
    let img = unsafe {
        let opts = NSDictionary::<CIImageOption, AnyObject>::from_slices(
            &[kCIImageApplyOrientationProperty, kCIImageToneMapHDRtoSDR],
            &[&yes, &yes],
        );
        CIImage::imageWithContentsOfURL_options(&url, Some(&opts))
    }?;
    // Normalize origin to (0, 0) if orientation shifted it.
    let ext = unsafe { img.extent() };
    if ext.origin.x.abs() > 0.001 || ext.origin.y.abs() > 0.001 {
        let tx = tx_translation(-ext.origin.x, -ext.origin.y);
        Some(unsafe { img.imageByApplyingTransform(tx) })
    } else {
        Some(img)
    }
}

type PlaceholderCache = Mutex<HashMap<(usize, usize, String), SendCIImage>>;

/// Generates a neutral placeholder for missing/offline media assets.
pub(crate) fn offline_placeholder(width: f64, height: f64, label: &str) -> Retained<CIImage> {
    let w = width.max(2.0).round() as usize;
    let h = height.max(2.0).round() as usize;
    let key = (w, h, label.to_string());
    static CACHE: OnceLock<PlaceholderCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.0.clone();
    }

    let img = draw_offline_placeholder(w, h, label).unwrap_or_else(|| {
        solid_color_image(Rgba { r: 0.14, g: 0.14, b: 0.16, a: 1.0 }, width, height)
    });
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 32 {
            guard.clear();
        }
        guard.insert(key, SendCIImage(img.clone()));
    }
    img
}

fn draw_offline_placeholder(w: usize, h: usize, label: &str) -> Option<Retained<CIImage>> {
    let cs = srgb_color_space();
    let bitmap_info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::OrderDefault.0;
    // SAFETY: Creating an RGBA bitmap context owned by Core Graphics (null data pointer).
    let ctx = unsafe { CGBitmapContextCreate(null_mut(), w, h, 8, w * 4, Some(cs), bitmap_info) }?;
    let wf = w as f64;
    let hf = h as f64;

    // Dark slate background.
    CGContext::set_rgb_fill_color(Some(&ctx), 0.13, 0.14, 0.16, 1.0);
    CGContext::fill_rect(Some(&ctx), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wf, hf)));

    // Subtle diagonal hatch stripes.
    let step = (wf.min(hf) * 0.06).max(24.0);
    CGContext::set_rgb_stroke_color(Some(&ctx), 0.20, 0.21, 0.24, 1.0);
    CGContext::set_line_width(Some(&ctx), (step * 0.16).max(2.0));
    let span = wf + hf;
    let mut x = -hf;
    while x < span {
        CGContext::move_to_point(Some(&ctx), x, 0.0);
        CGContext::add_line_to_point(Some(&ctx), x + hf, hf);
        x += step;
    }
    CGContext::stroke_path(Some(&ctx));

    // Centered label via Core Text.
    let text = if label.is_empty() {
        "Offline Media".to_string()
    } else {
        format!("Offline: {label}")
    };
    let font_size = (wf.min(hf) * 0.045).clamp(14.0, 44.0);
    let _ = draw_centered_simple_label(&ctx, &text, wf, hf, font_size);

    let cg = CGBitmapContextCreateImage(Some(&ctx))?;
    Some(image_from_cg_image(&cg))
}

fn draw_centered_simple_label(
    ctx: &CGContext,
    text: &str,
    w: f64,
    h: f64,
    size: f64,
) -> Option<()> {
    use objc2_core_foundation::CFAttributedString;
    use objc2_core_text::{
        CTFont, CTLine, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName,
    };
    let cf_str = CFString::from_str(text);
    let font_name = CFString::from_static_str("Helvetica Neue");
    // SAFETY: Creating a system font and attributed string with valid CF keys/values.
    unsafe {
        let font = CTFont::with_name(&font_name, size, null());
        let yes = CFNumber::new_i32(1);
        let keys: &[*const c_void] = &[
            kCTFontAttributeName as *const CFString as *const c_void,
            kCTForegroundColorFromContextAttributeName as *const CFString as *const c_void,
        ];
        let vals: &[*const c_void] = &[
            CFRetained::as_ptr(&font).as_ptr() as *const c_void,
            CFRetained::as_ptr(&yes).as_ptr() as *const c_void,
        ];
        let attrs = CFDictionary::new(None, keys.as_ptr() as *mut _, vals.as_ptr() as *mut _, 2, null(), null())?;
        let attr_str = CFAttributedString::new(None, Some(&cf_str), Some(attrs.as_ref()))?;
        let line = CTLine::with_attributed_string(&attr_str);
        let bounds = line.typographic_bounds(null_mut(), null_mut(), null_mut());
        let x = (w - bounds) * 0.5;
        let y = (h - size * 0.35) * 0.5;
        CGContext::set_rgb_fill_color(Some(ctx), 0.85, 0.87, 0.90, 0.95);
        CGContext::set_text_position(Some(ctx), x, y);
        line.draw(ctx);
    }
    Some(())
}

/// Checks if a Core Text CGColor is needed elsewhere.
pub(crate) fn create_cg_color(c: Rgba) -> CFRetained<objc2_core_graphics::CGColor> {
    let cs = srgb_color_space();
    let comps = [c.r.clamp(0.0, 1.0) as f64, c.g.clamp(0.0, 1.0) as f64, c.b.clamp(0.0, 1.0) as f64, c.a.clamp(0.0, 1.0) as f64];
    // SAFETY: sRGB has 4 components (RGBA) matching comps length.
    unsafe { objc2_core_graphics::CGColor::new(Some(cs), comps.as_ptr()).expect("CGColor::new") }
}

/// A folder for unfinished files, removed with everything in it on drop. Apple's writer keeps a
/// second copy next to the one it writes, under a name of its own, and doesn't always remove it.
pub(crate) struct TempFolder(pub PathBuf);

impl TempFolder {
    pub fn new(path: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Converts a `f64` to an `NSNumber` cleanly.
#[inline]
pub(crate) fn ns_f64(v: f64) -> Retained<NSNumber> {
    NSNumber::new_f64(v)
}
