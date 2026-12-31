//! Draws on the graphics card, through Direct3D 12. Each step is a pass of `gpu.wgsl`.
use super::draw::{Brush, Shot};
use super::picture::{Kept, Layer, Px, Raw};
use super::words::Placed;
use crate::{MediaError, Result, ThumbImage};
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

const LAYER: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const FINISHED: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Bytes from one step's numbers to the next's: as far apart as any card asks for.
const STRIDE: usize = 256;
const STEPS: [&str; 16] = [
    "filled", "close_up", "shot", "laid", "words", "moved", "shrunk", "blurred", "smeared", "multiplied", "apart", "mirrored", "blocks", "lit",
    "leak", "circle",
];

/// The card and its programs, shared by everything that draws.
struct Card {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    programs: HashMap<&'static str, wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    nothing: wgpu::TextureView,
    broken: Arc<AtomicBool>,
}

/// wgpu's futures are ready at once on a PC; None if one isn't.
fn now<T>(f: impl Future<Output = T>) -> Option<T> {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

/// How long to draw without the card before trying it again.
pub(super) const AGAIN: Duration = Duration::from_secs(10);

/// The card, None on a PC without a good one, and when it was opened.
type Opened = Option<(Option<Arc<Card>>, Instant)>;

impl Card {
    /// The first call takes a moment: it starts the card and compiles the programs.
    fn shared() -> Option<Arc<Card>> {
        static CARD: Mutex<Opened> = Mutex::new(None);
        // For a PC whose driver misbehaves.
        let open = || if std::env::var_os("GENSHORTS_CPU").is_some() { None } else { Self::open() };
        Self::kept(&mut CARD.lock().unwrap_or_else(|e| e.into_inner()), AGAIN, open)
    }

    /// One that breaks, as when its driver is updated or a laptop wakes up, never works again. It
    /// is opened anew, but no sooner than `again` after the last time.
    fn kept(kept: &mut Opened, again: Duration, open: impl FnOnce() -> Option<Card>) -> Option<Arc<Card>> {
        let works = |c: &Arc<Card>| !c.broken.load(Ordering::SeqCst);
        match kept {
            None => *kept = Some((open().map(Arc::new), Instant::now())),
            Some((Some(card), opened)) if !works(card) && opened.elapsed() > again => {
                *opened = Instant::now();
                if let Some(new) = open() {
                    *card = Arc::new(new);
                }
            }
            Some(_) => {}
        }
        kept.as_ref()?.0.clone().filter(works)
    }

    fn open() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12 | wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let wanted = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
        let adapter = now(instance.request_adapter(&wanted))?.ok()?;
        // Windows' stand-in for a missing card is slower than our own drawing.
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let wanted = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
        let (device, queue) = now(adapter.request_device(&wanted))?.ok()?;
        let broken = Arc::new(AtomicBool::new(false));
        let (on_error, on_loss) = (broken.clone(), broken.clone());
        device.on_uncaptured_error(Arc::new(move |e| {
            if cfg!(test) {
                eprintln!("The graphics card: {e}");
            }
            on_error.store(true, Ordering::SeqCst);
        }));
        device.set_device_lost_callback(move |why, e| {
            if cfg!(test) {
                eprintln!("The graphics card is gone: {why:?} {e}");
            }
            on_loss.store(true, Ordering::SeqCst);
        });

        let picture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let numbers = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: std::num::NonZeroU64::new(STRIDE as u64),
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, numbers), picture(1), picture(2), entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu.wgsl").into()),
        });
        let shape = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let program = |name: &'static str, format: wgpu::TextureFormat| {
            let made = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&shape),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("everywhere"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            (name, made)
        };
        let mut programs: HashMap<_, _> = STEPS.into_iter().map(|name| program(name, LAYER)).collect();
        programs.extend([program("finished", FINISHED)]);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nothing = texture(&device, 1, 1, LAYER, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
        let card = Self { device, queue, layout, programs, sampler, nothing, broken };
        (!card.broken.load(Ordering::SeqCst)).then_some(card)
    }
}

fn texture(device: &wgpu::Device, w: usize, h: usize, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

type Free = Arc<Mutex<Vec<Sheet>>>;

struct Sheet {
    view: wgpu::TextureView,
    w: usize,
    h: usize,
}

/// A layer on the card. Its memory is used again after it is dropped.
pub(super) struct Tex {
    sheet: Option<Sheet>,
    free: Free,
}

impl Tex {
    fn view(&self) -> Option<&wgpu::TextureView> {
        self.sheet.as_ref().map(|s| &s.view)
    }

    fn size(&self) -> (usize, usize) {
        self.sheet.as_ref().map_or((1, 1), |s| (s.w, s.h))
    }
}

impl Drop for Tex {
    fn drop(&mut self) {
        if let (Some(sheet), Ok(mut free)) = (self.sheet.take(), self.free.lock())
            && free.len() < 24
        {
            free.push(sheet);
        }
    }
}

pub(super) struct Gpu {
    card: Arc<Card>,
    size: (usize, usize),
    pictures: Kept<Option<wgpu::TextureView>>,
    free: Free,
    encoder: Option<wgpu::CommandEncoder>,
    numbers: Vec<u8>,
    buffer: Option<wgpu::Buffer>,
    /// Where the finished frame is and is copied to, with its size.
    out: Option<((usize, usize), wgpu::Texture, wgpu::Buffer)>,
    failed: bool,
}

/// Most steps one frame may take.
const MOST: usize = 1024;

fn bytes_per_row(w: usize) -> usize {
    (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize)
}

impl Gpu {
    /// None when this computer has no graphics card that can do it.
    pub fn new() -> Option<Self> {
        Some(Self {
            card: Card::shared()?,
            size: (0, 0),
            pictures: Kept::default(),
            free: Free::default(),
            encoder: None,
            numbers: Vec::new(),
            buffer: None,
            out: None,
            failed: false,
        })
    }

    pub fn start(&mut self, size: (usize, usize)) {
        if self.size != size {
            self.size = size;
            if let Ok(mut free) = self.free.lock() {
                free.clear();
            }
        }
        self.pictures.next_frame();
        self.numbers.clear();
        self.encoder = Some(self.card.device.create_command_encoder(&Default::default()));
    }

    /// A picture on the card, or None if it is too large for it.
    fn picture(&mut self, raw: &Raw) -> Arc<Option<wgpu::TextureView>> {
        let card = &self.card;
        self.pictures.get(raw, |raw| {
            let (w, h) = (raw.width as usize, raw.height as usize);
            let most = card.device.limits().max_texture_dimension_2d as usize;
            if w == 0 || h == 0 || w.max(h) > most {
                return None;
            }
            let tex = texture(&card.device, w, h, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
            let put = |bytes: &[u8]| {
                let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(raw.width * 4), rows_per_image: None };
                card.queue.write_texture(tex.as_image_copy(), bytes, layout, tex.size());
            };
            // In blocks, which is quicker than looking at one pixel after the other.
            let whole = |part: &[u8]| part.as_chunks::<4>().0.iter().fold(255, |a, p| a & p[3]) == 255;
            if raw.rgba.chunks(4096).all(whole) {
                put(&raw.rgba);
            } else {
                // The card blends in linear light, so that is where the colours must be premultiplied.
                let mut bytes = Layer::from_raw(raw).to_bytes().rgba;
                bytes.as_chunks_mut::<4>().0.iter_mut().zip(raw.rgba.as_chunks::<4>().0.iter()).for_each(|(b, r)| b[3] = r[3]);
                put(&bytes);
            }
            Some(tex.create_view(&Default::default()))
        })
    }

    fn sheet(&mut self, (w, h): (usize, usize)) -> Tex {
        let used = self.free.lock().ok().and_then(|mut free| free.iter().position(|s| (s.w, s.h) == (w, h)).map(|i| free.swap_remove(i)));
        let sheet = used.unwrap_or_else(|| {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
            Sheet { view: texture(&self.card.device, w, h, LAYER, usage).create_view(&Default::default()), w, h }
        });
        Tex { sheet: Some(sheet), free: self.free.clone() }
    }

    fn pass(&mut self, step: &str, to: &wgpu::TextureView, a: Option<&wgpu::TextureView>, b: Option<&wgpu::TextureView>, numbers: &[f32]) {
        let card = &self.card;
        let (Some(program), Some(encoder)) = (card.programs.get(step), self.encoder.as_mut()) else {
            self.failed = true;
            return;
        };
        let offset = self.numbers.len();
        if offset / STRIDE >= MOST || numbers.len() * 4 > STRIDE {
            self.failed = true;
            return;
        }
        self.numbers.extend(numbers.iter().flat_map(|v| v.to_le_bytes()));
        self.numbers.resize(offset + STRIDE, 0);
        let buffer = self.buffer.get_or_insert_with(|| {
            card.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (MOST * STRIDE) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let view = wgpu::BindingResource::TextureView;
        let numbers = wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: std::num::NonZeroU64::new(STRIDE as u64) });
        let group = card.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &card.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: numbers },
                wgpu::BindGroupEntry { binding: 1, resource: view(a.unwrap_or(&card.nothing)) },
                wgpu::BindGroupEntry { binding: 2, resource: view(b.unwrap_or(&card.nothing)) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&card.sampler) },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: to,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(program);
        pass.set_bind_group(0, &group, &[offset as u32]);
        pass.draw(0..3, 0..1);
    }

    fn step(&mut self, step: &str, size: (usize, usize), a: Option<&Tex>, b: Option<&Tex>, numbers: &[f32]) -> Tex {
        let to = self.sheet(size);
        if let Some(view) = to.view() {
            self.pass(step, view, a.and_then(Tex::view), b.and_then(Tex::view), numbers);
        }
        to
    }

    /// A step that reads a picture as well as a layer.
    fn step_with(&mut self, step: &str, size: (usize, usize), raw: &Raw, l: Option<&Tex>, picture_first: bool, numbers: &[f32]) -> Tex {
        let picture = self.picture(raw);
        self.failed |= (*picture).is_none();
        let to = self.sheet(size);
        let (p, l) = ((*picture).as_ref(), l.and_then(Tex::view));
        if let Some(view) = to.view() {
            let (a, b) = if picture_first { (p, l) } else { (l, p) };
            self.pass(step, view, a, b, numbers);
        }
        to
    }

    fn read_back(&mut self, l: Tex) -> Option<ThumbImage> {
        let (w, h) = self.size;
        let row = bytes_per_row(w);
        if self.out.as_ref().is_none_or(|o| o.0 != self.size) {
            let device = &self.card.device;
            let tex = texture(device, w, h, FINISHED, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (row * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.out = Some((self.size, tex, buffer));
        }
        let (_, tex, buffer) = self.out.clone()?;
        self.pass("finished", &tex.create_view(&Default::default()), l.view(), None, &[0.0; 4]);
        let mut encoder = self.encoder.take()?;
        if std::mem::take(&mut self.failed) {
            return None;
        }
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: None };
        encoder.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, tex.size());
        self.card.queue.write_buffer(self.buffer.as_ref()?, 0, &self.numbers);
        let sent = self.card.queue.submit([encoder.finish()]);

        let (tell, told) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tell.send(r.is_ok());
        });
        self.card.device.poll(wgpu::PollType::Wait { submission_index: sent, timeout: Some(Duration::from_secs(10)) }).ok()?;
        // Another thread that draws may have been handed the word that this frame is ready, and is
        // just about to pass it on.
        if !told.recv_timeout(Duration::from_secs(10)).unwrap_or(false) || self.card.broken.load(Ordering::SeqCst) {
            return None;
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        let bytes = buffer.get_mapped_range(..).ok()?;
        bytes.chunks_exact(row).for_each(|line| rgba.extend_from_slice(&line[..w * 4]));
        drop(bytes);
        buffer.unmap();
        Some(ThumbImage { width: w as u32, height: h as u32, rgba })
    }
}

fn plan(back: [f32; 6], c: f32, d: f32) -> [f32; 8] {
    [back[0], back[1], back[2], back[3], back[4], back[5], c, d]
}

impl Brush for Gpu {
    type L = Tex;

    fn filled(&mut self, p: Px) -> Tex {
        self.step("filled", self.size, None, None, &p)
    }

    fn close_up(&mut self, raw: &Raw, size: (usize, usize), per: f32) -> Tex {
        let middle = (self.size.0 as f32 * 0.125, self.size.1 as f32 * 0.125);
        self.step_with("close_up", size, raw, None, true, &[middle.0, middle.1, per, 0.0])
    }

    fn shot(&mut self, s: &Shot, behind: Option<&Tex>) -> Tex {
        let yes = |b: bool| f32::from(u8::from(b));
        let g = s.grade;
        let mut n = plan(s.back, s.per, s.opacity).to_vec();
        n.extend([s.shown.x, s.shown.y, s.shown.w, s.shown.h, s.edge.x, s.edge.y, s.edge.w, s.edge.h]);
        n.extend([s.radius, s.scale, yes(behind.is_some()), yes(g.on)]);
        n.extend([g.exposure, g.saturation, g.contrast, yes(g.curve.is_some())]);
        n.extend([g.gain[0], g.gain[1], g.gain[2], g.vignette, g.grain, g.cx, g.cy, g.per]);
        n.extend([(g.seed >> 16) as f32, (g.seed & 0xffff) as f32, 0.0, 0.0]);
        n.extend(g.curve.unwrap_or_default());
        self.step_with("shot", self.size, s.raw, behind, true, &n)
    }

    fn over(&mut self, under: Tex, top: &Tex, k: f32) -> Tex {
        self.step("laid", self.size, Some(&under), Some(top), &[k, 0.0, 0.0, 0.0])
    }

    fn words(&mut self, under: Tex, words: &Placed) -> Tex {
        self.step_with("words", self.size, &words.picture, Some(&under), false, &plan(words.back, words.alpha, 0.0))
    }

    fn moved(&mut self, l: &Tex, back: [f32; 6], clear: bool) -> Tex {
        self.step("moved", l.size(), Some(l), None, &plan(back, f32::from(u8::from(clear)), 0.0))
    }

    fn blurred(&mut self, l: &Tex, sigma: f64) -> Tex {
        let (w, h) = l.size();
        let shrink = ((sigma / 2.0) as usize).clamp(1, 16).min(w / 4).min(h / 4).max(1);
        let small = (w.div_ceil(shrink), h.div_ceil(shrink));
        let sigma = (sigma / shrink as f64) as f32;
        let shrunk = (shrink > 1).then(|| self.step("shrunk", small, Some(l), None, &[shrink as f32, 0.0, 0.0, 0.0]));
        let across = self.step("blurred", small, Some(shrunk.as_ref().unwrap_or(l)), None, &[1.0, 0.0, sigma, 0.0]);
        let both = self.step("blurred", small, Some(&across), None, &[0.0, 1.0, sigma, 0.0]);
        if shrink == 1 {
            return both;
        }
        let k = 1.0 / shrink as f32;
        self.step("moved", (w, h), Some(&both), None, &plan([k, 0.0, 0.0, k, 0.0, 0.0], 0.0, 0.0))
    }

    fn smeared(&mut self, l: Tex, radius: usize) -> Tex {
        let n = [radius as f32, 0.0, 0.0, 0.0];
        let once = self.step("smeared", l.size(), Some(&l), None, &n);
        self.step("smeared", l.size(), Some(&once), None, &n)
    }

    fn times(&mut self, l: Tex, k: Px) -> Tex {
        self.step("multiplied", l.size(), Some(&l), None, &k)
    }

    fn apart(&mut self, l: &Tex, by: f32) -> Tex {
        self.step("apart", l.size(), Some(l), None, &[by, 0.0, 0.0, 0.0])
    }

    fn mirrored(&mut self, l: Tex) -> Tex {
        self.step("mirrored", l.size(), Some(&l), None, &[0.0; 4])
    }

    fn blocks(&mut self, l: Tex, side: f32) -> Tex {
        self.step("blocks", l.size(), Some(&l), None, &[side, 0.0, 0.0, 0.0])
    }

    fn lit(&mut self, l: Tex, by: &Tex, k: f32) -> Tex {
        self.step("lit", l.size(), Some(&l), Some(by), &[k, 0.0, 0.0, 0.0])
    }

    fn leak(&mut self, l: Tex, x: f32, y: f32, reach: f32, light: Px) -> Tex {
        self.step("leak", l.size(), Some(&l), None, &[x, y, reach, 0.0, light[0], light[1], light[2], light[3]])
    }

    fn circle(&mut self, l: Tex, inside: &Tex, radius: f32) -> Tex {
        self.step("circle", l.size(), Some(&l), Some(inside), &[radius, 0.0, 0.0, 0.0])
    }

    fn finish(&mut self, l: Tex) -> Result<ThumbImage> {
        self.read_back(l).ok_or_else(|| MediaError::Message("The graphics card stopped.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_that_breaks_is_opened_again() {
        let mut kept = None;
        // There is nothing to break on a computer without one.
        if let Some(first) = Card::kept(&mut kept, AGAIN, Card::open) {
            assert!(Card::kept(&mut kept, Duration::ZERO, || panic!("it works")).is_some_and(|c| Arc::ptr_eq(&c, &first)));
            first.broken.store(true, Ordering::SeqCst);
            assert!(Card::kept(&mut kept, AGAIN, || panic!("too soon")).is_none());
            assert!(Card::kept(&mut kept, Duration::ZERO, || None).is_none(), "its driver may still be on its way");
            assert!(Card::kept(&mut kept, Duration::ZERO, Card::open).is_some_and(|c| !Arc::ptr_eq(&c, &first)));
        }
        let mut none = None;
        assert!(Card::kept(&mut none, Duration::ZERO, || None).is_none());
        assert!(Card::kept(&mut none, Duration::ZERO, || panic!("a PC without one doesn't get one")).is_none());
    }
}
