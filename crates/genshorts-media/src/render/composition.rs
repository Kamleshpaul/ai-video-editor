//! `AVMutableComposition`, `AVMutableAudioMix`, `AVMutableVideoComposition`, and our custom
//! `AVVideoCompositing` implementation backed by Core Image.
use crate::render::ci_util::{
    SendCIImage, StillImageCache, create_bgra_pixel_buffer, image_from_cg_image,
    image_from_pixel_buffer, kCVPixelBufferPixelFormatTypeKey, rec709_color_space,
    render_ci_to_pixel_buffer, shared_ci_context, tag_pixel_buffer_rec709, tx_translation,
};
use crate::common::transition_halves;
use crate::loudness::ducked;
use crate::render::compositor::draw_frame_with_cues;
use crate::render::text::TextRasterCache;
use crate::{MediaError, Result};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, DefinedClass, Message, define_class, msg_send};
use objc2_av_foundation::{
    AVAssetImageGenerator, AVAssetWriter, AVAssetWriterInput,
    AVAssetWriterInputPixelBufferAdaptor, AVAsynchronousVideoCompositionRequest,
    AVAudioTimePitchAlgorithmSpectral, AVMediaTypeAudio, AVMediaTypeVideo, AVMutableAudioMix,
    AVMutableAudioMixInputParameters, AVMutableComposition, AVMutableVideoComposition,
    AVURLAsset, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoColorPrimaries_ITU_R_709_2,
    AVVideoCompositing, AVVideoCompositionInstructionProtocol, AVVideoCompositionRenderContext,
    AVVideoHeightKey, AVVideoTransferFunction_ITU_R_709_2, AVVideoWidthKey,
    AVVideoYCbCrMatrix_ITU_R_709_2,
};
use objc2_core_foundation::{CFRetained, CFString, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_image::CIImage;
use objc2_core_media::{
    CMPersistentTrackID, CMTime, CMTimeRange, kCMPersistentTrackID_Invalid,
};
use objc2_core_video::{
    CVPixelBuffer, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL, NSValue,
};
use genshorts_core::{AssetKind, CaptionCue, ClipContent, Frame, Project, TrackKind, curve_at, speech_curve};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

type CuesOf = (Arc<Project>, Arc<Vec<CaptionCue>>);

/// Shared mutable state read on every composited frame so look-only edits avoid rebuilding
/// the `AVMutableComposition`.
pub(crate) struct SharedCompositorState {
    pub project: RwLock<Arc<Project>>,
    pub out_size: Mutex<(u32, u32)>,
    pub text_cache: Mutex<TextRasterCache>,
    pub image_cache: Mutex<StillImageCache>,
    pub edge_cache: Mutex<HashMap<(String, i64), SendCIImage>>,
    cues: Mutex<Option<CuesOf>>,
    held: Mutex<Held>,
}

/// The decoded pictures of a still, so that a change of looks draws it again without decoding.
#[derive(Default)]
struct Held {
    /// The frame whose pictures to keep when it is next drawn.
    wanted: Option<Frame>,
    pictures: Option<(Frame, HashMap<String, SendCIImage>)>,
}

impl SharedCompositorState {
    pub fn new(project: Arc<Project>, out_w: u32, out_h: u32) -> Arc<Self> {
        Arc::new(Self {
            project: RwLock::new(project),
            out_size: Mutex::new((out_w.max(2), out_h.max(2))),
            text_cache: Mutex::new(TextRasterCache::default()),
            image_cache: Mutex::new(StillImageCache::default()),
            edge_cache: Mutex::new(HashMap::new()),
            cues: Mutex::new(None),
            held: Mutex::new(Held::default()),
        })
    }

    /// The captions of `project`, worked out once: it takes reading every spoken word.
    fn cues(&self, project: &Arc<Project>) -> Arc<Vec<CaptionCue>> {
        let mut kept = self.cues.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((of, cues)) = &*kept
            && Arc::ptr_eq(of, project)
        {
            return Arc::clone(cues);
        }
        let cues = Arc::new(genshorts_core::caption_cues(project));
        *kept = Some((Arc::clone(project), Arc::clone(&cues)));
        cues
    }

    /// Keeps the decoded pictures of `frame` when it is drawn, until [`Self::let_go`].
    pub fn hold(&self, frame: Frame) {
        if let Ok(mut held) = self.held.lock() {
            *held = Held { wanted: Some(frame), pictures: None };
        }
    }

    pub fn let_go(&self) {
        if let Ok(mut held) = self.held.lock() {
            *held = Held::default();
        }
    }

    /// `frame` as the project looks now, from the pictures kept of it; None if there are none.
    pub fn draw_held(&self, frame: Frame, w: u32, h: u32) -> Option<CFRetained<CVPixelBuffer>> {
        let held = self.held.lock().ok()?;
        let (_, pictures) = held.pictures.as_ref().filter(|(of, _)| *of == frame)?;
        let composed = self.draw(&self.current_project(), frame, w, h, &|clip| pictures.get(clip).map(|p| p.0.clone())).ok()?;
        let pb = create_bgra_pixel_buffer(w as usize, h as usize).ok()?;
        let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(f64::from(w), f64::from(h)));
        render_ci_to_pixel_buffer(shared_ci_context(), &composed, &pb, bounds, rec709_color_space());
        Some(pb)
    }

    fn draw(
        &self,
        project: &Arc<Project>,
        frame: Frame,
        w: u32,
        h: u32,
        picture: &dyn Fn(&str) -> Option<Retained<CIImage>>,
    ) -> std::result::Result<Retained<CIImage>, String> {
        let cues = self.cues(project);
        let mut text_cache = self.text_cache.lock().map_err(|_| "text cache poisoned".to_string())?;
        let mut image_cache = self.image_cache.lock().map_err(|_| "image cache poisoned".to_string())?;
        let source = |clip: &str, _asset: &str| picture(clip);
        Ok(draw_frame_with_cues(project, frame, w, h, &cues, &source, &mut text_cache, &mut image_cache))
    }

    pub fn set_project(&self, project: Arc<Project>) {
        if let Ok(mut guard) = self.project.write() {
            *guard = project;
        }
    }

    pub fn current_project(&self) -> Arc<Project> {
        self.project.read().map(|g| g.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    pub fn set_out_size(&self, w: u32, h: u32) {
        if let Ok(mut guard) = self.out_size.lock() {
            *guard = (w.max(2), h.max(2));
        }
    }

    pub fn out_size(&self) -> (u32, u32) {
        self.out_size.lock().map(|g| *g).unwrap_or((1080, 1920))
    }

    pub fn clear_edge_cache(&self) {
        if let Ok(mut guard) = self.edge_cache.lock() {
            guard.clear();
        }
    }
}

/// Captures only timing/audio-topology fields. If two projects have the same `TimingSignature`,
/// look-only changes (text, colour, transform, motion, fit, captions) need no composition rebuild.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TimingSignature {
    fps: u32,
    duration: Frame,
    tracks: Vec<TrackTimingSig>,
}

#[derive(Clone, Debug, PartialEq)]
struct TrackTimingSig {
    id: String,
    kind: u8,
    muted: bool,
    hidden: bool,
    clips: Vec<ClipTimingSig>,
}

#[derive(Clone, Debug, PartialEq)]
struct ClipTimingSig {
    id: String,
    start: Frame,
    duration: Frame,
    asset_id: Option<String>,
    asset_path: Option<PathBuf>,
    source_in_us: i64,
    speed_q: i32,
    transition_frames: Frame,
}

type TrackAudioSig = (String, bool, Vec<(String, (i32, i32), Frame, Frame)>);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AudioMixSignature {
    music_volume_q: i32,
    /// Where someone speaks, in milliseconds. Empty when nothing is turned down for it.
    speech: Vec<(i64, bool)>,
    tracks: Vec<TrackAudioSig>,
}

impl TimingSignature {
    pub fn from_project(p: &Project) -> Self {
        let tracks = p
            .tracks
            .iter()
            .filter(|t| matches!(t.kind, TrackKind::Video | TrackKind::Audio))
            .map(|t| TrackTimingSig {
                id: t.id.clone(),
                kind: match t.kind {
                    TrackKind::Video => 0,
                    TrackKind::Audio => 1,
                    TrackKind::Text => 2,
                },
                muted: t.muted,
                hidden: t.hidden,
                clips: t
                    .clips
                    .iter()
                    .map(|c| {
                        let (asset_id, asset_path, source_in_us, speed_q) = match &c.content {
                            ClipContent::Media { asset, source_in, speed, .. } => (
                                Some(asset.clone()),
                                p.asset(asset).map(|a| a.path.clone()),
                                (source_in * 1_000_000.0).round() as i64,
                                (speed * 1000.0).round() as i32,
                            ),
                            ClipContent::Text { .. } => (None, None, 0, 1000),
                        };
                        ClipTimingSig {
                            id: c.id.clone(),
                            start: c.start,
                            duration: c.duration,
                            asset_id,
                            asset_path,
                            source_in_us,
                            speed_q,
                            transition_frames: c.transition.map(|tr| tr.frames).unwrap_or(0),
                        }
                    })
                    .collect(),
            })
            .collect();
        Self { fps: p.canvas.fps, duration: p.duration(), tracks }
    }
}

impl AudioMixSignature {
    pub fn from_project(p: &Project) -> Self {
        let tracks = p
            .tracks
            .iter()
            .filter(|t| matches!(t.kind, TrackKind::Video | TrackKind::Audio))
            .map(|t| {
                let clips = t
                    .clips
                    .iter()
                    .map(|c| (c.id.clone(), ((c.volume * 1000.0).round() as i32, (c.duck * 100.0).round() as i32), c.fade_in, c.fade_out))
                    .collect();
                (t.id.clone(), t.muted, clips)
            })
            .collect();
        Self {
            speech: if p.tracks.iter().flat_map(|t| &t.clips).any(|c| c.duck > 0.0) {
                speech_curve(p).into_iter().map(|(t, k)| ((t * 1000.0).round() as i64, k > 0.5)).collect()
            } else {
                Vec::new()
            },
            music_volume_q: (p.style.music_volume * 1000.0).round() as i32,
            tracks,
        }
    }
}

/// Information about one source video track segment inside a composition instruction.
#[derive(Clone, Debug)]
struct VideoTrackSlot {
    comp_track_id: CMPersistentTrackID,
    clip_id: String,
    asset_id: String,
    start: Frame,
    end: Frame,
    preferred_transform: CGAffineTransform,
}

/// Holds a built composition bundle ready for `AVPlayerItem`, `AVAssetReader`, or
/// `AVAssetImageGenerator`.
pub(crate) struct BuiltComposition {
    pub composition: Retained<AVMutableComposition>,
    pub video_composition: Retained<AVMutableVideoComposition>,
    pub audio_mix: Option<Retained<AVMutableAudioMix>>,
    pub has_audio: bool,
    /// Per-audio-track metadata so look-only `music_volume` / clip volume edits can refresh
    /// the audio mix without rebuilding the composition.
    audio_segments: Vec<AudioSegmentMeta>,
}

// SAFETY: AVFoundation composition/mix objects are immutable after build and passed strictly
// across our dedicated serial queue or consumed by a single reader/player item.
unsafe impl Send for BuiltComposition {}

#[derive(Clone, Debug)]
struct AudioSegmentMeta {
    comp_track_id: CMPersistentTrackID,
    clip_id: String,
    is_music_track: bool,
    tl_start: f64,
    tl_end: f64,
    fade_in_sec: f64,
    fade_out_sec: f64,
    ext_in_fade: f64,
    ext_out_fade: f64,
}

impl BuiltComposition {
    /// Rebuilds just the `AVMutableAudioMix` from updated volume/fade/mute/music_volume values.
    pub fn rebuild_audio_mix(&self, project: &Project) -> Option<Retained<AVMutableAudioMix>> {
        build_audio_mix(project, &self.audio_segments)
    }
}

pub(crate) struct InstructionIvars {
    time_range: CMTimeRange,
    state: Arc<SharedCompositorState>,
    slots: Vec<VideoTrackSlot>,
    source_track_ids: Retained<NSArray<NSValue>>,
    empty_sample_ids: Retained<NSArray<NSNumber>>,
}

// SAFETY: All fields are immutable after creation and Send + Sync.
unsafe impl Send for InstructionIvars {}
// SAFETY: Same as above.
unsafe impl Sync for InstructionIvars {}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = InstructionIvars]
    #[name = "GenshortsVideoCompositionInstruction"]
    pub(crate) struct GenshortsInstruction;

    unsafe impl NSObjectProtocol for GenshortsInstruction {}

    unsafe impl AVVideoCompositionInstructionProtocol for GenshortsInstruction {
        #[unsafe(method(timeRange))]
        #[allow(non_snake_case)]
        unsafe fn timeRange(&self) -> CMTimeRange {
            self.ivars().time_range
        }

        #[unsafe(method(enablePostProcessing))]
        #[allow(non_snake_case)]
        unsafe fn enablePostProcessing(&self) -> bool {
            false
        }

        #[unsafe(method(containsTweening))]
        #[allow(non_snake_case)]
        unsafe fn containsTweening(&self) -> bool {
            true
        }

        #[unsafe(method_id(requiredSourceTrackIDs))]
        #[allow(non_snake_case)]
        unsafe fn requiredSourceTrackIDs(&self) -> Option<Retained<NSArray<NSValue>>> {
            Some(self.ivars().source_track_ids.clone())
        }

        #[unsafe(method(passthroughTrackID))]
        #[allow(non_snake_case)]
        unsafe fn passthroughTrackID(&self) -> CMPersistentTrackID {
            kCMPersistentTrackID_Invalid
        }

        #[unsafe(method_id(requiredSourceSampleDataTrackIDs))]
        #[allow(non_snake_case)]
        unsafe fn requiredSourceSampleDataTrackIDs(&self) -> Retained<NSArray<NSNumber>> {
            self.ivars().empty_sample_ids.clone()
        }
    }
);

impl GenshortsInstruction {
    fn new(
        time_range: CMTimeRange,
        state: Arc<SharedCompositorState>,
        slots: Vec<VideoTrackSlot>,
    ) -> Retained<Self> {
        let mut unique_ids: Vec<CMPersistentTrackID> = Vec::new();
        for s in &slots {
            if !unique_ids.contains(&s.comp_track_id) {
                unique_ids.push(s.comp_track_id);
            }
        }
        let values: Vec<Retained<NSValue>> = unique_ids
            .iter()
            .map(|id| Retained::into_super(NSNumber::new_i32(*id)))
            .collect();
        let val_refs: Vec<&NSValue> = values.iter().map(|v| v.as_ref()).collect();
        let source_track_ids = NSArray::from_slice(&val_refs);
        let empty_sample_ids = NSArray::new();

        let this = Self::alloc().set_ivars(InstructionIvars {
            time_range,
            state,
            slots,
            source_track_ids,
            empty_sample_ids,
        });
        // SAFETY: Initializing an allocated NSObject subclass.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "GenshortsVideoCompositor"]
    pub(crate) struct GenshortsCompositor;

    unsafe impl NSObjectProtocol for GenshortsCompositor {}

    unsafe impl AVVideoCompositing for GenshortsCompositor {
        #[unsafe(method_id(sourcePixelBufferAttributes))]
        #[allow(non_snake_case)]
        unsafe fn sourcePixelBufferAttributes(
            &self,
        ) -> Option<Retained<NSDictionary<NSString, AnyObject>>> {
            let f_nv12_v = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let f_nv12_f = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
            let f_bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let fmts = NSArray::from_retained_slice(&[f_nv12_v, f_nv12_f, f_bgra]);
            let empty_dict = NSDictionary::<NSString, AnyObject>::dictionary();
            let yes = NSNumber::new_bool(true);
            // SAFETY: CVPixelBuffer key constants are valid CFStrings toll-free bridged to NSString.
            unsafe {
                let fmt_key = &*(kCVPixelBufferPixelFormatTypeKey() as *const CFString as *const NSString);
                let io_key = &*(kCVPixelBufferIOSurfacePropertiesKey as *const CFString as *const NSString);
                let mtl_key = &*(kCVPixelBufferMetalCompatibilityKey as *const CFString as *const NSString);
                let fmts_obj: &AnyObject = &fmts;
                let empty_obj: &AnyObject = &empty_dict;
                let yes_obj: &AnyObject = &yes;
                Some(NSDictionary::from_slices(
                    &[fmt_key, io_key, mtl_key],
                    &[fmts_obj, empty_obj, yes_obj],
                ))
            }
        }

        #[unsafe(method_id(requiredPixelBufferAttributesForRenderContext))]
        #[allow(non_snake_case)]
        unsafe fn requiredPixelBufferAttributesForRenderContext(
            &self,
        ) -> Retained<NSDictionary<NSString, AnyObject>> {
            let fmt = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let empty_dict = NSDictionary::<NSString, AnyObject>::dictionary();
            let yes = NSNumber::new_bool(true);
            // SAFETY: CVPixelBuffer key constants are valid CFStrings toll-free bridged to NSString.
            unsafe {
                let fmt_key = &*(kCVPixelBufferPixelFormatTypeKey() as *const CFString as *const NSString);
                let io_key = &*(kCVPixelBufferIOSurfacePropertiesKey as *const CFString as *const NSString);
                let mtl_key = &*(kCVPixelBufferMetalCompatibilityKey as *const CFString as *const NSString);
                let fmt_obj: &AnyObject = &fmt;
                let empty_obj: &AnyObject = &empty_dict;
                let yes_obj: &AnyObject = &yes;
                NSDictionary::from_slices(
                    &[fmt_key, io_key, mtl_key],
                    &[fmt_obj, empty_obj, yes_obj],
                )
            }
        }

        #[unsafe(method(renderContextChanged:))]
        #[allow(non_snake_case)]
        unsafe fn renderContextChanged(&self, _new_render_context: &AVVideoCompositionRenderContext) {
            // Render context is queried directly from each request.
        }

        #[unsafe(method(startVideoCompositionRequest:))]
        #[allow(non_snake_case)]
        unsafe fn startVideoCompositionRequest(
            &self,
            request: &AVAsynchronousVideoCompositionRequest,
        ) {
            autoreleasepool(|_| {
                let result = handle_composition_request(request);
                match result {
                    Ok(pb) => unsafe { request.finishWithComposedVideoFrame(&pb) },
                    Err(msg) => {
                        let ns_msg = NSString::from_str(&msg);
                        let dom = NSString::from_str("app.genshorts.render");
                        let key = NSString::from_str("NSLocalizedDescription");
                        let info = NSDictionary::<NSString, AnyObject>::from_slices(&[&*key], &[&*ns_msg]);
                        let err = unsafe {
                            NSError::errorWithDomain_code_userInfo(&dom, -1, Some(&info))
                        };
                        unsafe { request.finishWithError(&err) };
                    }
                }
            });
        }

        #[unsafe(method(cancelAllPendingVideoCompositionRequests))]
        #[allow(non_snake_case)]
        unsafe fn cancelAllPendingVideoCompositionRequests(&self) {
            // Requests are rendered synchronously before returning from startVideoCompositionRequest.
        }

        #[unsafe(method(supportsWideColorSourceFrames))]
        #[allow(non_snake_case)]
        unsafe fn supportsWideColorSourceFrames(&self) -> bool {
            false
        }

        #[unsafe(method(supportsHDRSourceFrames))]
        #[allow(non_snake_case)]
        unsafe fn supportsHDRSourceFrames(&self) -> bool {
            // Returning false instructs AVFoundation to hardware tone-map HDR sources to Rec.709 SDR.
            false
        }
    }
);

fn handle_composition_request(
    request: &AVAsynchronousVideoCompositionRequest,
) -> std::result::Result<Retained<CVPixelBuffer>, String> {
    // SAFETY: Accessing instruction and render context properties provided by AVFoundation.
    let instr_proto = unsafe { request.videoCompositionInstruction() };
    let instr_obj: &AnyObject = instr_proto.as_ref();
    let Some(instr) = instr_obj.downcast_ref::<GenshortsInstruction>() else {
        return Err("unexpected video composition instruction class".into());
    };

    let state = &instr.ivars().state;
    let project = state.current_project();
    let fps = project.canvas.fps.max(1) as f64;
    let dur_frames = project.duration().max(1);
    // SAFETY: Valid composition time and render context from request.
    let comp_time = unsafe { request.compositionTime() };
    let seconds = unsafe { comp_time.seconds() };
    let raw_frame = (seconds * fps).round() as Frame;
    let frame = raw_frame.clamp(0, dur_frames - 1);

    let (out_w, out_h) = {
        let ctx = unsafe { request.renderContext() };
        let sz = unsafe { ctx.size() };
        if sz.width >= 2.0 && sz.height >= 2.0 {
            (sz.width.round() as u32, sz.height.round() as u32)
        } else {
            state.out_size()
        }
    };

    // Gather live source CIImages for clips active at this frame.
    let mut active_sources: HashMap<String, Retained<CIImage>> = HashMap::new();
    for slot in &instr.ivars().slots {
        if frame < slot.start || frame >= slot.end {
            continue;
        }
        let pb_opt = unsafe { request.sourceFrameByTrackID(slot.comp_track_id) };
        if let Some(pb) = pb_opt {
            let ci = image_from_pixel_buffer(&pb);
            let upright = apply_preferred_transform(&ci, slot.preferred_transform);
            active_sources.insert(slot.clip_id.clone(), upright);
        } else {
            // Source handle unavailable (transition edge hold): decode & cache edge frame once.
            if let Some(edge) = fetch_edge_frame(&project, &slot.clip_id, &slot.asset_id, frame, state) {
                active_sources.insert(slot.clip_id.clone(), edge);
            }
        }
    }

    if let Ok(mut held) = state.held.lock()
        && held.wanted == Some(frame)
    {
        held.pictures = Some((frame, active_sources.iter().map(|(id, ci)| (id.clone(), SendCIImage(ci.clone()))).collect()));
    }
    let composed = state.draw(&project, frame, out_w, out_h, &|clip| active_sources.get(clip).cloned())?;

    let render_ctx = unsafe { request.renderContext() };
    let dst_pb = unsafe { render_ctx.newPixelBuffer() }
        .ok_or_else(|| "renderContext.newPixelBuffer returned nil".to_string())?;
    tag_pixel_buffer_rec709(&dst_pb);

    let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(out_w as f64, out_h as f64));
    render_ci_to_pixel_buffer(shared_ci_context(), &composed, &dst_pb, bounds, rec709_color_space());
    Ok(dst_pb)
}

/// Applies an `AVAssetTrack.preferredTransform` (y-down Quartz coords) to a Core Image
/// `CIImage` (y-up coords), normalizing its origin back to `(0, 0)`.
pub(crate) fn apply_preferred_transform(img: &CIImage, t: CGAffineTransform) -> Retained<CIImage> {
    let is_identity = (t.a - 1.0).abs() < 0.001
        && t.b.abs() < 0.001
        && t.c.abs() < 0.001
        && (t.d - 1.0).abs() < 0.001;
    let ext = unsafe { img.extent() };
    let base = if ext.origin.x.abs() > 0.01 || ext.origin.y.abs() > 0.01 {
        unsafe { img.imageByApplyingTransform(tx_translation(-ext.origin.x, -ext.origin.y)) }
    } else {
        img.retain()
    };
    if is_identity {
        return base;
    }
    // Converting y-down display matrix (a,b,c,d) to y-up Core Image coordinates flips b and c.
    let ci_mat = CGAffineTransform { a: t.a, b: -t.b, c: -t.c, d: t.d, tx: 0.0, ty: 0.0 };
    let rotated = unsafe { base.imageByApplyingTransform(ci_mat) };
    let r_ext = unsafe { rotated.extent() };
    unsafe { rotated.imageByApplyingTransform(tx_translation(-r_ext.origin.x, -r_ext.origin.y)) }
}

/// Decodes and caches the clamped edge frame of a clip when a transition handle runs past the
/// end/start of its source media.
#[allow(deprecated)]
fn fetch_edge_frame(
    project: &Project,
    clip_id: &str,
    asset_id: &str,
    frame: Frame,
    state: &SharedCompositorState,
) -> Option<Retained<CIImage>> {
    let (_, clip) = project.clip(clip_id)?;
    let asset = project.asset(asset_id)?;
    if asset.kind != AssetKind::Video || !asset.path.exists() {
        return None;
    }
    let raw_src_t = project.source_time(clip, frame)?;
    let max_t = (asset.duration - 1.0 / asset.fps.max(1.0).max(24.0)).max(0.0);
    let clamped_t = raw_src_t.clamp(0.0, max_t);
    let key = (asset_id.to_string(), (clamped_t * 1000.0).round() as i64);

    if let Ok(guard) = state.edge_cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Some(hit.0.clone());
    }

    let path_str = asset.path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath(&ns_path);
    // SAFETY: Valid file NSURL creating an AVURLAsset and AVAssetImageGenerator.
    let cg_img = unsafe {
        let av_asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let img_gen = AVAssetImageGenerator::assetImageGeneratorWithAsset(&av_asset);
        img_gen.setAppliesPreferredTrackTransform(true);
        img_gen.setRequestedTimeToleranceBefore(CMTime::new(0, 600));
        img_gen.setRequestedTimeToleranceAfter(CMTime::new(0, 600));
        let cm_t = CMTime::new((clamped_t * 600.0).round() as i64, 600);
        img_gen.copyCGImageAtTime_actualTime_error(cm_t, std::ptr::null_mut()).ok()?
    };
    let ci = image_from_cg_image(&cg_img);
    if let Ok(mut guard) = state.edge_cache.lock() {
        if guard.len() > 24 {
            guard.clear();
        }
        guard.insert(key, SendCIImage(ci.clone()));
    }
    Some(ci)
}

/// Ensures a tiny 16×16 1-frame black `.mp4` exists in the temp directory so `AVMutableComposition`
/// can always represent exact durations for image-only, text-only, or gapped timelines.
fn blank_base_video_asset() -> Result<Retained<AVURLAsset>> {
    static BLANK_PATH: OnceLock<std::result::Result<PathBuf, String>> = OnceLock::new();
    let res = BLANK_PATH.get_or_init(|| {
        let path = std::env::temp_dir().join("genshorts_blank_base_v1.mp4");
        if !path.exists() || std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) < 128 {
            create_blank_base_mp4(&path).map_err(|e| e.to_string())?;
        }
        Ok(path)
    });
    let path = res.as_ref().map_err(|e| MediaError::Message(e.clone()))?;
    let path_str = path.to_str().ok_or_else(|| MediaError::Message("invalid temp path".into()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
    // SAFETY: Valid file NSURL pointing to the generated 1-frame MP4.
    Ok(unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) })
}

#[allow(deprecated)]
fn create_blank_base_mp4(path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    let path_str = path.to_str().ok_or_else(|| MediaError::Message("invalid blank path".into()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
    let mp4_type = unsafe { objc2_av_foundation::AVFileTypeMPEG4 }
        .ok_or_else(|| MediaError::Message("AVFileTypeMPEG4 unavailable".into()))?;
    // SAFETY: Creating a local 16x16 H.264 1-frame MP4 via AVAssetWriter.
    unsafe {
        let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, mp4_type)
            .map_err(|e| MediaError::Message(format!("blank writer init: {e}")))?;
        let codec = AVVideoCodecTypeH264.ok_or_else(|| MediaError::Message("no H264 codec".into()))?;
        let w = NSNumber::new_i32(16);
        let h = NSNumber::new_i32(16);
        let codec_k = AVVideoCodecKey.ok_or_else(|| MediaError::Message("AVVideoCodecKey unavailable".into()))?;
        let w_k = AVVideoWidthKey.ok_or_else(|| MediaError::Message("AVVideoWidthKey unavailable".into()))?;
        let h_k = AVVideoHeightKey.ok_or_else(|| MediaError::Message("AVVideoHeightKey unavailable".into()))?;
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(
            &[codec_k, w_k, h_k],
            &[codec, &w, &h],
        );
        let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
            AVMediaTypeVideo.ok_or_else(|| MediaError::Message("no video media type".into()))?,
            Some(&settings),
        );
        let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
            &input,
            None,
        );
        writer.addInput(&input);
        if !writer.startWriting() {
            return Err(MediaError::Message("blank writer startWriting failed".into()));
        }
        writer.startSessionAtSourceTime(CMTime::new(0, 30));
        let pb = create_bgra_pixel_buffer(16, 16)?;
        let _ = adaptor.appendPixelBuffer_withPresentationTime(&pb, CMTime::new(0, 30));
        input.markAsFinished();
        let (tx, rx) = std::sync::mpsc::channel();
        let blk = block2::RcBlock::new(move || {
            let _ = tx.send(());
        });
        writer.finishWritingWithCompletionHandler(&blk);
        let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        if writer.status() != objc2_av_foundation::AVAssetWriterStatus::Completed {
            return Err(MediaError::Message("blank base video writer did not complete".into()));
        }
    }
    Ok(())
}

/// Builds a complete `AVMutableComposition`, `AVMutableVideoComposition`, and
/// `AVMutableAudioMix` for `project`, sharing `state` across all instructions.
#[allow(deprecated)]
pub(crate) fn build_composition(
    project: &Arc<Project>,
    state: &Arc<SharedCompositorState>,
    out_w: u32,
    out_h: u32,
) -> Result<BuiltComposition> {
    let fps = project.canvas.fps.max(1);
    let duration_frames = project.duration();
    let total_sec = if duration_frames > 0 {
        duration_frames as f64 / fps as f64
    } else {
        1.0 / fps as f64
    };
    let total_time = cm_time(total_sec);

    state.set_out_size(out_w, out_h);

    // SAFETY: Creating standard AVMutableComposition.
    let composition = unsafe { AVMutableComposition::composition() };
    let video_media = unsafe { AVMediaTypeVideo }
        .ok_or_else(|| MediaError::Message("AVMediaTypeVideo unavailable".into()))?;
    let audio_media = unsafe { AVMediaTypeAudio }
        .ok_or_else(|| MediaError::Message("AVMediaTypeAudio unavailable".into()))?;

    // Add a hidden blank base track spanning the full project duration so image-only, text-only,
    // and gapped timelines always play and export for their exact duration.
    let base_asset = blank_base_video_asset()?;
    // SAFETY: Inserting a single frame from our generated blank MP4 and scaling it to total_time.
    unsafe {
        if let Some(base_src_track) = base_asset.tracksWithMediaType(video_media).firstObject()
            && let Some(base_comp_track) =
                composition.addMutableTrackWithMediaType_preferredTrackID(video_media, kCMPersistentTrackID_Invalid)
        {
            let one_frame = CMTimeRange::new(CMTime::new(0, 30), CMTime::new(1, 30));
            if base_comp_track.insertTimeRange_ofTrack_atTime_error(one_frame, &base_src_track, CMTime::new(0, 600)).is_ok() {
                let inserted = CMTimeRange::new(CMTime::new(0, 600), CMTime::new(1, 30));
                base_comp_track.scaleTimeRange_toDuration(inserted, total_time);
            }
        }
    }

    crate::analysis::enable_web_codecs();
    // Load each unique referenced asset path once for this build.
    let mut url_assets: HashMap<PathBuf, Retained<AVURLAsset>> = HashMap::new();
    for asset in &project.assets {
        if asset.kind == AssetKind::Image || !asset.path.exists() {
            continue;
        }
        if !url_assets.contains_key(&asset.path)
            && let Some(p_str) = asset.path.to_str()
        {
            let url = NSURL::fileURLWithPath(&NSString::from_str(p_str));
            // SAFETY: Valid file NSURL.
            let av_asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
            url_assets.insert(asset.path.clone(), av_asset);
        }
    }

    let mut slots: Vec<VideoTrackSlot> = Vec::new();
    let mut audio_segments: Vec<AudioSegmentMeta> = Vec::new();

    for track in &project.tracks {
        match track.kind {
            TrackKind::Text => {}
            TrackKind::Video => {
                if track.hidden && track.muted {
                    continue;
                }
                // Alternate clips on A/B composition tracks so transitions overlap cleanly.
                let v_pair = unsafe {
                    [
                        composition.addMutableTrackWithMediaType_preferredTrackID(video_media, kCMPersistentTrackID_Invalid),
                        composition.addMutableTrackWithMediaType_preferredTrackID(video_media, kCMPersistentTrackID_Invalid),
                    ]
                };
                let a_pair = unsafe {
                    [
                        composition.addMutableTrackWithMediaType_preferredTrackID(audio_media, kCMPersistentTrackID_Invalid),
                        composition.addMutableTrackWithMediaType_preferredTrackID(audio_media, kCMPersistentTrackID_Invalid),
                    ]
                };

                let clips = &track.clips;
                for (ci, clip) in clips.iter().enumerate() {
                    let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                        continue;
                    };
                    let Some(asset) = project.asset(asset_id) else {
                        continue;
                    };
                    if asset.kind != AssetKind::Video {
                        continue;
                    }
                    let Some(av_asset) = url_assets.get(&asset.path) else {
                        continue; // Offline asset: compositor draws placeholder automatically.
                    };
                    let speed_f = (*speed as f64).clamp(0.05, 16.0);

                    // Compute transition overlap handles (before clip start & after clip end).
                    let (in_handle_frames, in_tr_frames) = if ci > 0 {
                        let prev = &clips[ci - 1];
                        if let Some(tr) = clip.transition
                            && tr.frames > 0
                            && (clip.start - prev.end()).abs() <= 1
                        {
                            let max_len = (prev.duration * 2).min(clip.duration * 2).min(tr.frames);
                            let (before, _) = transition_halves(max_len);
                            (before, max_len)
                        } else {
                            (0, 0)
                        }
                    } else {
                        (0, 0)
                    };

                    let (out_handle_frames, out_tr_frames) = if ci + 1 < clips.len() {
                        let next = &clips[ci + 1];
                        if let Some(tr) = next.transition
                            && tr.frames > 0
                            && (next.start - clip.end()).abs() <= 1
                        {
                            let max_len = (clip.duration * 2).min(next.duration * 2).min(tr.frames);
                            let (_, after) = transition_halves(max_len);
                            (after, max_len)
                        } else {
                            (0, 0)
                        }
                    } else {
                        (0, 0)
                    };

                    let lane = ci % 2;

                    // Desired extended timeline range (with transition handles).
                    let ext_start_f = (clip.start - in_handle_frames).max(0);
                    let ext_end_f = clip.end() + out_handle_frames;

                    // Clamp source insertion to actual source asset duration.
                    let asset_dur = unsafe { av_asset.duration().seconds() }.max(0.0);
                    let desired_src_start = source_in - (in_handle_frames as f64 / fps as f64) * speed_f;
                    let actual_src_start = desired_src_start.max(0.0);
                    let trimmed_in_src = actual_src_start - desired_src_start;
                    let trimmed_in_tl = trimmed_in_src / speed_f;

                    let desired_src_dur = ((ext_end_f - ext_start_f) as f64 / fps as f64) * speed_f;
                    let desired_src_end = desired_src_start + desired_src_dur;
                    let actual_src_end = desired_src_end.min(asset_dur);
                    let actual_src_dur = (actual_src_end - actual_src_start).max(0.0);

                    let insert_tl_start = ext_start_f as f64 / fps as f64 + trimmed_in_tl;
                    let insert_tl_dur = actual_src_dur / speed_f;

                    if actual_src_dur > 0.001 && insert_tl_dur > 0.001 {
                        let src_range = unsafe { CMTimeRange::new(cm_time(actual_src_start), cm_time(actual_src_dur)) };
                        let at_tl = cm_time(insert_tl_start);

                        // Video insertion.
                        if !track.hidden
                            && let Some(ref v_comp) = v_pair[lane]
                            && let Some(v_src) = unsafe { av_asset.tracksWithMediaType(video_media).firstObject() }
                        {
                            let pref_tx = unsafe { v_src.preferredTransform() };
                            let ok = unsafe {
                                v_comp.insertTimeRange_ofTrack_atTime_error(src_range, &v_src, at_tl).is_ok()
                            };
                            if ok {
                                if (speed_f - 1.0).abs() > 0.001 {
                                    let inserted_range = unsafe { CMTimeRange::new(at_tl, cm_time(actual_src_dur)) };
                                    unsafe { v_comp.scaleTimeRange_toDuration(inserted_range, cm_time(insert_tl_dur)) };
                                }
                                let comp_id = unsafe { v_comp.trackID() };
                                slots.push(VideoTrackSlot {
                                    comp_track_id: comp_id,
                                    clip_id: clip.id.clone(),
                                    asset_id: asset_id.clone(),
                                    start: ext_start_f,
                                    end: ext_end_f,
                                    preferred_transform: pref_tx,
                                });
                            }
                        }

                        // Audio insertion (from video clip's own audio track).
                        if !track.muted
                            && asset.has_audio
                            && let Some(ref a_comp) = a_pair[lane]
                            && let Some(a_src) = unsafe { av_asset.tracksWithMediaType(audio_media).firstObject() }
                        {
                            let ok = unsafe {
                                a_comp.insertTimeRange_ofTrack_atTime_error(src_range, &a_src, at_tl).is_ok()
                            };
                            if ok {
                                if (speed_f - 1.0).abs() > 0.001 {
                                    let inserted_range = unsafe { CMTimeRange::new(at_tl, cm_time(actual_src_dur)) };
                                    unsafe { a_comp.scaleTimeRange_toDuration(inserted_range, cm_time(insert_tl_dur)) };
                                }
                                let comp_id = unsafe { a_comp.trackID() };
                                let seg_start = insert_tl_start;
                                let seg_end = insert_tl_start + insert_tl_dur;
                                audio_segments.push(AudioSegmentMeta {
                                    comp_track_id: comp_id,
                                    clip_id: clip.id.clone(),
                                    is_music_track: false,
                                    tl_start: seg_start,
                                    tl_end: seg_end,
                                    fade_in_sec: clip.fade_in.max(0) as f64 / fps as f64,
                                    fade_out_sec: clip.fade_out.max(0) as f64 / fps as f64,
                                    ext_in_fade: if in_tr_frames > 0 { in_tr_frames as f64 / fps as f64 } else { 0.0 },
                                    ext_out_fade: if out_tr_frames > 0 { out_tr_frames as f64 / fps as f64 } else { 0.0 },
                                });
                            }
                        }
                    }
                }
            }
            TrackKind::Audio => {
                if track.muted {
                    continue;
                }
                let a_pair = unsafe {
                    [
                        composition.addMutableTrackWithMediaType_preferredTrackID(audio_media, kCMPersistentTrackID_Invalid),
                        composition.addMutableTrackWithMediaType_preferredTrackID(audio_media, kCMPersistentTrackID_Invalid),
                    ]
                };
                for (ci, clip) in track.clips.iter().enumerate() {
                    let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                        continue;
                    };
                    let Some(asset) = project.asset(asset_id) else {
                        continue;
                    };
                    let Some(av_asset) = url_assets.get(&asset.path) else {
                        continue;
                    };
                    let speed_f = (*speed as f64).clamp(0.05, 16.0);
                    let asset_dur = unsafe { av_asset.duration().seconds() }.max(0.0);
                    let src_start = source_in.max(0.0);
                    let desired_src_dur = (clip.duration as f64 / fps as f64) * speed_f;
                    let src_dur = desired_src_dur.min((asset_dur - src_start).max(0.0));
                    if src_dur <= 0.001 {
                        continue;
                    }
                    let tl_start = clip.start as f64 / fps as f64;
                    let tl_dur = src_dur / speed_f;
                    let src_range = unsafe { CMTimeRange::new(cm_time(src_start), cm_time(src_dur)) };
                    let at_tl = cm_time(tl_start);
                    let lane = ci % 2;
                    if let Some(ref a_comp) = a_pair[lane]
                        && let Some(a_src) = unsafe { av_asset.tracksWithMediaType(audio_media).firstObject() }
                    {
                        let ok = unsafe {
                            a_comp.insertTimeRange_ofTrack_atTime_error(src_range, &a_src, at_tl).is_ok()
                        };
                        if ok {
                            if (speed_f - 1.0).abs() > 0.001 {
                                let inserted_range = unsafe { CMTimeRange::new(at_tl, cm_time(src_dur)) };
                                unsafe { a_comp.scaleTimeRange_toDuration(inserted_range, cm_time(tl_dur)) };
                            }
                            let comp_id = unsafe { a_comp.trackID() };
                            audio_segments.push(AudioSegmentMeta {
                                comp_track_id: comp_id,
                                clip_id: clip.id.clone(),
                                is_music_track: true,
                                tl_start,
                                tl_end: tl_start + tl_dur,
                                fade_in_sec: clip.fade_in.max(0) as f64 / fps as f64,
                                fade_out_sec: clip.fade_out.max(0) as f64 / fps as f64,
                                ext_in_fade: 0.0,
                                ext_out_fade: 0.0,
                            });
                        }
                    }
                }
            }
        }
    }

    // Build custom AVMutableVideoComposition with one instruction spanning the full timeline.
    // Even better: slice instructions by active source track sets so AVFoundation only decodes
    // source tracks that actually overlap each time span!
    let instructions = build_instructions(duration_frames, fps, state, &slots);

    // SAFETY: Configuring AVMutableVideoComposition properties with valid objects and Rec.709 color.
    let video_composition = unsafe {
        let vc = AVMutableVideoComposition::videoComposition();
        vc.setCustomVideoCompositorClass(Some(GenshortsCompositor::class()));
        vc.setRenderSize(CGSize::new(out_w as f64, out_h as f64));
        vc.setFrameDuration(CMTime::new(1, fps as i32));
        vc.setInstructions(&instructions);
        vc.setColorPrimaries(AVVideoColorPrimaries_ITU_R_709_2);
        vc.setColorTransferFunction(AVVideoTransferFunction_ITU_R_709_2);
        vc.setColorYCbCrMatrix(AVVideoYCbCrMatrix_ITU_R_709_2);
        vc
    };

    let has_audio = !audio_segments.is_empty();
    let audio_mix = if has_audio {
        build_audio_mix(project, &audio_segments)
    } else {
        None
    };

    Ok(BuiltComposition {
        composition,
        video_composition,
        audio_mix,
        has_audio,
        audio_segments,
    })
}

fn build_instructions(
    duration_frames: Frame,
    fps: u32,
    state: &Arc<SharedCompositorState>,
    slots: &[VideoTrackSlot],
) -> Retained<NSArray<objc2::runtime::ProtocolObject<dyn AVVideoCompositionInstructionProtocol>>> {
    let total_frames = duration_frames.max(1);
    // Collect distinct frame boundaries where active slot membership changes.
    let mut bounds = vec![0i64, total_frames];
    for s in slots {
        let a = s.start.clamp(0, total_frames);
        let b = s.end.clamp(0, total_frames);
        if a < b {
            bounds.push(a);
            bounds.push(b);
        }
    }
    bounds.sort_unstable();
    bounds.dedup();

    let mut objs: Vec<Retained<objc2::runtime::ProtocolObject<dyn AVVideoCompositionInstructionProtocol>>> = Vec::new();
    for pair in bounds.windows(2) {
        let (f0, f1) = (pair[0], pair[1]);
        if f1 <= f0 {
            continue;
        }
        let active: Vec<VideoTrackSlot> = slots
            .iter()
            .filter(|s| s.start < f1 && s.end > f0)
            .cloned()
            .collect();
        let tr = unsafe {
            CMTimeRange::new(
                CMTime::new(f0, fps as i32),
                CMTime::new(f1 - f0, fps as i32),
            )
        };
        let instr = GenshortsInstruction::new(tr, state.clone(), active);
        let proto = objc2::runtime::ProtocolObject::from_retained(instr);
        objs.push(proto);
    }

    let refs: Vec<&objc2::runtime::ProtocolObject<dyn AVVideoCompositionInstructionProtocol>> =
        objs.iter().map(|p| p.as_ref()).collect();
    NSArray::from_slice(&refs)
}

fn build_audio_mix(
    project: &Project,
    segments: &[AudioSegmentMeta],
) -> Option<Retained<AVMutableAudioMix>> {
    if segments.is_empty() {
        return None;
    }

    let speech = speech_curve(project);
    // Group segments by composition track ID so ramps on each track are emitted sorted.
    let mut by_track: HashMap<CMPersistentTrackID, Vec<&AudioSegmentMeta>> = HashMap::new();
    for s in segments {
        by_track.entry(s.comp_track_id).or_default().push(s);
    }

    let mut params_list: Vec<Retained<AVMutableAudioMixInputParameters>> = Vec::new();
    for (track_id, mut segs) in by_track {
        segs.sort_by(|a, b| a.tl_start.total_cmp(&b.tl_start));
        // SAFETY: Valid AVMutableAudioMixInputParameters for a composition track ID.
        let p = unsafe { AVMutableAudioMixInputParameters::audioMixInputParameters() };
        unsafe {
            p.setTrackID(track_id);
            if let Some(alg) = AVAudioTimePitchAlgorithmSpectral {
                p.setAudioTimePitchAlgorithm(Some(alg));
            }
        }

        let mut cursor = 0.0_f64;
        for seg in segs {
            let Some((_, clip)) = project.clip(&seg.clip_id) else {
                continue;
            };
            let music_scale = if seg.is_music_track {
                project.style.music_volume.clamp(0.0, 4.0)
            } else {
                1.0
            };
            let gain = (clip.volume.clamp(0.0, 4.0) * music_scale).clamp(0.0, 4.0);

            let seg_dur = seg.tl_end - seg.tl_start;
            if seg_dur <= 0.001 {
                continue;
            }
            let start = seg.tl_start.max(cursor);
            let dur = seg.tl_end - start;
            if dur <= 0.001 {
                continue;
            }

            // Anti-click ~5 ms ramp on every cut edge, or longer for explicit fades/crossfades.
            let min_edge = (dur * 0.25).min(0.005);
            let mut fade_in = seg.fade_in_sec.max(seg.ext_in_fade).max(min_edge);
            let mut fade_out = seg.fade_out_sec.max(seg.ext_out_fade).max(min_edge);
            if fade_in + fade_out > dur {
                let scale = dur / (fade_in + fade_out);
                fade_in *= scale;
                fade_out *= scale;
            }

            if clip.duck > 0.0 && !speech.is_empty() {
                // Straight lines from one point to the next, wherever a fade or speech changes.
                let end = seg.tl_end;
                let level = |t: f64| {
                    let fade = ((t - start) / fade_in.max(1e-6)).min((end - t) / fade_out.max(1e-6)).clamp(0.0, 1.0);
                    gain * fade as f32 * ducked(clip.duck, curve_at(&speech, t))
                };
                let inside = |t: &f64| *t > start && *t < end;
                let mut points = vec![start, start + fade_in * 0.5, start + fade_in, end - fade_out, end - fade_out * 0.5, end];
                points.extend(speech.iter().map(|p| p.0).filter(inside));
                points.sort_by(f64::total_cmp);
                points.dedup_by(|a, b| *a - *b < 0.001);
                for pair in points.windows(2) {
                    // SAFETY: Finite volumes, and ranges in order that don't overlap.
                    unsafe {
                        p.setVolumeRampFromStartVolume_toEndVolume_timeRange(
                            level(pair[0]),
                            level(pair[1]),
                            CMTimeRange::new(cm_time(pair[0]), cm_time(pair[1] - pair[0])),
                        );
                    }
                }
                cursor = end;
                continue;
            }

            unsafe {
                // Fade in ramp.
                if fade_in > 0.0005 {
                    p.setVolumeRampFromStartVolume_toEndVolume_timeRange(
                        0.0,
                        gain,
                        CMTimeRange::new(cm_time(start), cm_time(fade_in)),
                    );
                }
                // Sustain segment (implicit via last volume, set explicitly for clarity).
                let sustain_start = start + fade_in;
                let sustain_end = seg.tl_end - fade_out;
                if sustain_end - sustain_start > 0.001 {
                    p.setVolume_atTime(gain, cm_time(sustain_start));
                }
                // Fade out ramp.
                if fade_out > 0.0005 {
                    p.setVolumeRampFromStartVolume_toEndVolume_timeRange(
                        gain,
                        0.0,
                        CMTimeRange::new(cm_time(sustain_end.max(start + fade_in)), cm_time(fade_out)),
                    );
                }
            }
            cursor = seg.tl_end;
        }
        params_list.push(p);
    }

    if params_list.is_empty() {
        return None;
    }

    // SAFETY: Creating AVMutableAudioMix with valid input parameters array.
    unsafe {
        let mix = AVMutableAudioMix::audioMix();
        let refs: Vec<&objc2_av_foundation::AVAudioMixInputParameters> =
            params_list.iter().map(|p| p.as_ref()).collect();
        let arr = NSArray::from_slice(&refs);
        mix.setInputParameters(&arr);
        Some(mix)
    }
}

#[inline]
pub(crate) fn cm_time(seconds: f64) -> CMTime {
    let timescale = 48_000_i32;
    let value = (seconds.max(0.0) * timescale as f64).round() as i64;
    // SAFETY: Valid finite value and positive timescale.
    unsafe { CMTime::new(value, timescale) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_may_fill_a_whole_clip() {
        // AVFoundation ends the app over two volume ramps that overlap, even by a tick.
        let mut project = Project::default();
        project.canvas.fps = 30;
        let clip = |start: Frame, duration: Frame| genshorts_core::Clip {
            id: format!("c{start}"),
            start,
            duration,
            content: ClipContent::Media { asset: "a".into(), source_in: 0.0, speed: 1.0, fit: Default::default() },
            transform: Default::default(),
            volume: 1.0,
            fade_in: duration * 2 / 3,
            fade_out: duration / 2,
            transition: None,
            motion: Default::default(),
            color: Default::default(),
            effects: Vec::new(),
            behind: false,
            duck: 0.0,
        };
        let mut segments = Vec::new();
        let mut at = 0;
        for n in 1..600 {
            let length = n % 41 + 1;
            let c = clip(at, length);
            // As when the footage begins or ends inside a transition.
            let (start, end) = (at as f64 / 30.0 + 0.000_013 * n as f64, (at + length) as f64 / 30.0 - 0.000_007 * n as f64);
            segments.push(AudioSegmentMeta {
                comp_track_id: 1,
                clip_id: c.id.clone(),
                is_music_track: false,
                tl_start: start,
                tl_end: end,
                fade_in_sec: c.fade_in as f64 / 30.0,
                fade_out_sec: c.fade_out as f64 / 30.0,
                ext_in_fade: 0.0,
                ext_out_fade: 0.0,
            });
            project.tracks[0].clips.push(c);
            at += length;
        }
        assert!(build_audio_mix(&project, &segments).is_some());
    }
}
