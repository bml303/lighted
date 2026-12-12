//! Pictures and PDF pages in a tab (see `media`).
//!
//! A picture is uploaded once, as a texture with smaller copies of itself
//! (mipmaps), so it stays smooth however far it is zoomed out. A PDF's
//! pages are drawn by a thread of their own (hayro, on the CPU), at the
//! size they are shown at, and only those in view or near it: a long
//! document does not take its every page's pixels.
//!
//! Sizes are those of the window's layout (logical pixels). A tab shows
//! its picture whole (never larger than it is) or a PDF as wide as the
//! pane, until it is zoomed: `+`, `-`, `0` (fit), `1` (actual size), or
//! Ctrl with the wheel. The wheel and the arrow keys scroll.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use winit::keyboard::{Key, NamedKey};

use crate::editor::Editor;
use crate::media::{Binary, Content, Picture, human_size};
use crate::view::WindowState;
use crate::view::layout::TOP_BAR_HEIGHT;

/// Around and between a PDF's pages.
const MARGIN: f32 = 16.0;
const GAP: f32 = 12.0;
/// One `+` or `-`, or one notch of the wheel with Ctrl.
const ZOOM_STEP: f32 = 1.25;
/// How far it zooms, from actual size.
const ZOOM_RANGE: (f32, f32) = (0.02, 32.0);
/// The most pixels a PDF page is drawn with, along its longer side.
const PDF_MAX_PIXELS: f32 = 6144.0;
/// Pages kept drawn beyond those in view, each way.
const KEEP: usize = 2;
/// Points per inch, and the layout's pixels per inch: a PDF at 100%.
const PDF_ACTUAL: f32 = 96.0 / 72.0;

/// Wakes the event loop (a PDF page was drawn).
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
}

const SHADER: &str = r#"
struct Uniforms {
    viewport: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>) -> VertexOutput {
    var out: VertexOutput;
    out.position = vec4<f32>(
        pos.x / uniforms.viewport.x * 2.0 - 1.0,
        1.0 - pos.y / uniforms.viewport.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = uv;
    return out;
}

// Where the picture is transparent, a checkerboard shows through.
@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(picture, picture_sampler, in.uv);
    let cell = vec2<i32>(floor(in.position.xy / 8.0));
    let light = ((cell.x + cell.y) & 1) == 0;
    let checker = select(vec3<f32>(0.52), vec3<f32>(0.62), light);
    return vec4<f32>(mix(checker, color.rgb, color.a), 1.0);
}
"#;

/// What draws pictures: the pipeline, and what its draws share.
pub(crate) struct Pictures {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    vertices: wgpu::Buffer,
    capacity: usize,
    /// The largest texture the GPU takes, across.
    max_size: u32,
    /// Set by the application: wakes the event loop.
    pub(crate) wake: Option<Wake>,
}

/// A picture (or a page of one) on the GPU.
struct Texture {
    group: wgpu::BindGroup,
    /// Its pixels per unit of the picture's own size.
    scale: f32,
}

/// What a view showing a picture or a PDF knows about it.
pub(crate) struct PictureView {
    /// `Binary::generation` of what is shown.
    generation: u64,
    pdf: bool,
    /// Each page's own size (a picture has one).
    sizes: Vec<(f32, f32)>,
    textures: Vec<Option<Texture>>,
    renderer: Option<Renderer>,
    /// Layout pixels per unit of the picture's size; `None`: fit.
    zoom: Option<f32>,
    /// How far it is scrolled, if it is larger than the pane.
    scroll: (f32, f32),
    /// From the last frame: the scale, where the picture's top left
    /// was, and the page in the middle of the pane.
    shown_scale: f32,
    origin: (f32, f32),
    page: usize,
}

/// The thread drawing a PDF's pages.
struct Renderer {
    /// The pages wanted, at their scale: the latest list replaces the
    /// ones before it.
    wanted: Sender<Vec<(usize, f32)>>,
    drawn: Receiver<Drawn>,
    /// What was last asked for.
    asked: Vec<(usize, f32)>,
}

struct Drawn {
    page: usize,
    scale: f32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// A picture to draw this frame: from which view, which page, where, and
/// cut off at what (all in layout pixels).
pub(crate) struct Quad {
    view: usize,
    page: usize,
    rect: Rect,
    clip: Rect,
}

type Rect = (f32, f32, f32, f32);

/// What the frame draws of pictures: the pictures, and where a PDF page
/// is not drawn yet (a blank page, drawn with the rectangles).
#[derive(Default)]
pub(crate) struct PictureFrame {
    pub(crate) quads: Vec<Quad>,
    pub(crate) blanks: Vec<Rect>,
}

impl Pictures {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("picture_shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER)),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("picture_uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("picture_texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("picture_pipeline_layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture_uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture_uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let capacity = 6 * 16;
        let vertices = vertex_buffer(device, capacity);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("picture_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            offset: 0,
                            shader_location: 0,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 8,
                            shader_location: 1,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            uniforms,
            uniform_group,
            texture_layout,
            sampler,
            vertices,
            capacity,
            max_size: device.limits().max_texture_dimension_2d,
            wake: None,
        }
    }

    /// Put `rgba` (`width` × `height`, straight alpha) on the GPU; with
    /// `mipmaps`, with its smaller copies. A picture larger than the GPU
    /// takes is made smaller first. Returns it, and how much smaller it
    /// was made (1: not at all).
    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (width, height, rgba): (u32, u32, &[u8]),
        mipmaps: bool,
    ) -> (wgpu::BindGroup, f32) {
        let mut level = (width, height, Cow::Borrowed(rgba));
        let mut shrunk = 1.0;
        while level.0.max(level.1) > self.max_size {
            level = half(&level);
            shrunk /= 2.0;
        }
        let mut levels = vec![level];
        while let Some(last) = levels.last().filter(|l| mipmaps && (l.0 > 1 || l.1 > 1)) {
            levels.push(half(last));
        }
        let (w, h) = (levels[0].0, levels[0].1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // (The window's colors are written as they are, not as sRGB.)
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (mip, (lw, lh, pixels)) in levels.iter().enumerate() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * lw),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: *lw,
                    height: *lh,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        (group, shrunk)
    }
}

fn vertex_buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("picture_vertices"),
        size: (vertices * std::mem::size_of::<Vertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A picture half as large: each pixel the average of (up to) four,
/// weighted by how opaque they are, so transparent pixels lend no color.
fn half((width, height, rgba): &(u32, u32, Cow<[u8]>)) -> (u32, u32, Cow<'static, [u8]>) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let at = |x: u32, y: u32| {
        let i = ((y.min(height - 1) * width + x.min(width - 1)) * 4) as usize;
        &rgba[i..i + 4]
    };
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = at(2 * x + dx, 2 * y + dy);
                let a = u32::from(p[3]);
                for c in 0..3 {
                    sum[c] += u32::from(p[c]) * a;
                }
                sum[3] += a;
            }
            let alpha = sum[3];
            for c in sum.iter().take(3) {
                out.push(c.checked_div(alpha).unwrap_or(0) as u8);
            }
            out.push((alpha / 4) as u8);
        }
    }
    (w, h, Cow::Owned(out))
}

/// Start drawing the pages of the PDF in `bytes`, those asked for, one by
/// one; `wake` when one is done.
fn start_renderer(bytes: Arc<Vec<u8>>, wake: Option<Wake>) -> Renderer {
    let (wanted, asked) = channel::<Vec<(usize, f32)>>();
    let (done, drawn) = channel();
    std::thread::spawn(move || {
        use hayro::hayro_interpret::InterpreterSettings;
        use hayro::vello_cpu::color::palette::css::WHITE;
        use hayro::{PixmapSettings, RenderCache, RenderSettings};
        let Ok(pdf) = hayro::hayro_syntax::Pdf::new(bytes) else {
            return;
        };
        let pages = pdf.pages();
        let cache = RenderCache::new();
        let settings = InterpreterSettings::default();
        let mut queue: Vec<(usize, f32)> = Vec::new();
        loop {
            if queue.is_empty() {
                match asked.recv() {
                    Ok(list) => queue = list,
                    Err(_) => return, // the view is gone
                }
            }
            // Only the latest list counts.
            while let Ok(list) = asked.try_recv() {
                queue = list;
            }
            if queue.is_empty() {
                continue;
            }
            let (page, scale) = queue.remove(0);
            let Some(at) = pages.get(page) else {
                continue;
            };
            let pixmap = hayro::render(
                at,
                &cache,
                &settings,
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            );
            let page = Drawn {
                page,
                scale,
                width: u32::from(pixmap.width()),
                height: u32::from(pixmap.height()),
                // (Premultiplied, on white: as good as straight.)
                rgba: pixmap.data_as_u8_slice().to_vec(),
            };
            if done.send(page).is_err() {
                return;
            }
            if let Some(wake) = &wake {
                wake();
            }
        }
    });
    Renderer {
        wanted,
        drawn,
        asked: Vec::new(),
    }
}

/// Where the pages go at `scale`, from the top left of what is shown,
/// and how large that is.
fn arrange(sizes: &[(f32, f32)], scale: f32, pdf: bool) -> (Vec<Rect>, (f32, f32)) {
    let margin = if pdf { MARGIN } else { 0.0 };
    let widest = sizes.iter().map(|s| s.0).fold(0.0, f32::max) * scale;
    let mut rects = Vec::with_capacity(sizes.len());
    let mut y = margin;
    for (i, (w, h)) in sizes.iter().enumerate() {
        if i > 0 {
            y += GAP;
        }
        let (w, h) = (w * scale, h * scale);
        rects.push((margin + (widest - w) / 2.0, y, w, h));
        y += h;
    }
    (rects, (widest + 2.0 * margin, y + margin))
}

/// The scale that fits: a picture whole (never larger than it is), a PDF
/// as wide as the pane.
fn fit_scale(sizes: &[(f32, f32)], (width, height): (f32, f32), pdf: bool) -> f32 {
    let widest = sizes.iter().map(|s| s.0).fold(1.0, f32::max);
    if pdf {
        return ((width - 2.0 * MARGIN) / widest).max(0.01);
    }
    let tallest = sizes.iter().map(|s| s.1).fold(1.0, f32::max);
    (width / widest).min(height / tallest).clamp(0.001, 1.0)
}

/// Where a side of what is shown starts: centered if it fits, else as
/// scrolled (`scroll`, kept within reach).
fn place(start: f32, room: f32, size: f32, scroll: &mut f32) -> f32 {
    if size <= room {
        *scroll = 0.0;
        start + (room - size) / 2.0
    } else {
        *scroll = scroll.clamp(0.0, size - room);
        start - *scroll
    }
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

impl PictureView {
    fn actual(&self) -> f32 {
        if self.pdf { PDF_ACTUAL } else { 1.0 }
    }
}

impl WindowState {
    /// The part of the window the picture of the view in pane `p` has.
    fn picture_area(&self, p: usize) -> Rect {
        let (x, w) = self.pane_rect(p);
        (x, TOP_BAR_HEIGHT, w, self.doc_bottom() - TOP_BAR_HEIGHT)
    }

    /// Bring the pictures of the views on screen up to date with their
    /// documents, ask for the PDF pages coming into view, and lay out
    /// what this frame draws.
    pub(crate) fn layout_pictures(&mut self, editors: &[Editor]) -> PictureFrame {
        let mut frame = PictureFrame::default();
        let shown: Vec<(usize, usize)> = self
            .panes
            .list
            .iter()
            .enumerate()
            .map(|(p, pane)| (p, pane.current))
            .collect();
        for (p, v) in shown {
            let binary = editors
                .get(self.views[v].doc)
                .and_then(|editor| editor.binary.as_ref())
                .filter(|b| !matches!(b.content, Content::Hex { .. }));
            let Some(binary) = binary else {
                self.views[v].picture = None;
                continue;
            };
            if self.views[v]
                .picture
                .as_ref()
                .is_none_or(|picture| picture.generation != binary.generation)
            {
                let old = self.views[v].picture.take();
                self.views[v].picture = Some(self.new_picture(binary, old));
            }
            let area = self.picture_area(p);
            let pixels = self.scale();
            let Some(picture) = self.views[v].picture.as_mut() else {
                continue;
            };
            let scale = picture
                .zoom
                .unwrap_or_else(|| fit_scale(&picture.sizes, (area.2, area.3), picture.pdf));
            let (rects, (cw, ch)) = arrange(&picture.sizes, scale, picture.pdf);
            let x = place(area.0, area.2, cw, &mut picture.scroll.0);
            let y = place(area.1, area.3, ch, &mut picture.scroll.1);
            picture.shown_scale = scale;
            picture.origin = (x, y);
            let middle = area.1 + area.3 / 2.0;
            picture.page = rects.iter().rposition(|r| y + r.1 <= middle).unwrap_or(0);

            let mut in_view = Vec::new();
            for (page, r) in rects.iter().enumerate() {
                let rect = (x + r.0, y + r.1, r.2, r.3);
                let Some(seen) = intersect(rect, area) else {
                    continue;
                };
                in_view.push(page);
                if picture.textures[page].is_some() {
                    frame.quads.push(Quad {
                        view: v,
                        page,
                        rect,
                        clip: area,
                    });
                } else {
                    frame.blanks.push(seen);
                }
            }
            let Some(renderer) = picture.renderer.as_mut() else {
                continue;
            };
            // The pages in view, drawn as sharp as shown (the window's
            // pixels, not the layout's), within reason.
            let (first, last) = match (in_view.first(), in_view.last()) {
                (Some(first), Some(last)) => (*first, *last),
                _ => (0, 0),
            };
            let mut wanted = Vec::new();
            for page in first..=last {
                let (w, h) = picture.sizes[page];
                let sharp = (scale * pixels).min(PDF_MAX_PIXELS / w.max(h).max(1.0));
                let current = picture.textures[page]
                    .as_ref()
                    .is_some_and(|t| (t.scale / sharp - 1.0).abs() < 0.02);
                if !current {
                    wanted.push((page, sharp));
                }
            }
            // Pages well out of view give their pixels back.
            for (page, texture) in picture.textures.iter_mut().enumerate() {
                if page + KEEP < first || page > last + KEEP {
                    *texture = None;
                }
            }
            if wanted != renderer.asked {
                let _ = renderer.wanted.send(wanted.clone());
                renderer.asked = wanted;
            }
        }
        frame
    }

    fn new_picture(&self, binary: &Binary, old: Option<PictureView>) -> PictureView {
        let (pdf, sizes, mut textures, renderer) = match &binary.content {
            Content::Picture(picture) => {
                let texture = self.picture_texture(picture);
                (false, vec![picture.size], vec![Some(texture)], None)
            }
            Content::Pdf(pdf) => {
                let renderer = start_renderer(pdf.bytes.clone(), self.pictures.wake.clone());
                let textures = pdf.pages.iter().map(|_| None).collect();
                (true, pdf.pages.clone(), textures, Some(renderer))
            }
            Content::Hex { .. } => (false, Vec::new(), Vec::new(), None),
        };
        // The same file again (it changed on disk): zoomed and scrolled
        // as it was. Until its pages are drawn anew, they show as before.
        let (zoom, scroll) = match old {
            Some(old) if old.pdf == pdf => {
                if pdf && old.sizes == sizes {
                    textures = old.textures;
                }
                (old.zoom, old.scroll)
            }
            _ => (None, (0.0, 0.0)),
        };
        PictureView {
            generation: binary.generation,
            pdf,
            sizes,
            textures,
            renderer,
            zoom,
            scroll,
            shown_scale: 1.0,
            origin: (0.0, 0.0),
            page: 0,
        }
    }

    fn picture_texture(&self, picture: &Picture) -> Texture {
        let (group, shrunk) = self.pictures.upload(
            &self.device,
            &self.queue,
            (picture.width, picture.height, &picture.rgba),
            true,
        );
        Texture {
            group,
            scale: picture.width as f32 / picture.size.0.max(1.0) * shrunk,
        }
    }

    /// Take the PDF pages drawn since the last call. True if there were.
    pub(crate) fn drain_pictures(&mut self) -> bool {
        let mut any = false;
        for v in 0..self.views.len() {
            let Some(picture) = self.views[v].picture.as_mut() else {
                continue;
            };
            let Some(renderer) = picture.renderer.as_ref() else {
                continue;
            };
            let drawn: Vec<Drawn> = renderer.drawn.try_iter().collect();
            for page in drawn {
                let (group, shrunk) = self.pictures.upload(
                    &self.device,
                    &self.queue,
                    (page.width, page.height, &page.rgba),
                    false,
                );
                let Some(picture) = self.views[v].picture.as_mut() else {
                    break;
                };
                if let Some(slot) = picture.textures.get_mut(page.page) {
                    *slot = Some(Texture {
                        group,
                        scale: page.scale * shrunk,
                    });
                    any = true;
                }
            }
        }
        any
    }

    /// Write this frame's pictures' corners for the GPU (before the
    /// render pass).
    pub(crate) fn prepare_pictures(&mut self, frame: &PictureFrame) {
        if frame.quads.is_empty() {
            return;
        }
        let mut vertices = Vec::with_capacity(frame.quads.len() * 6);
        for quad in &frame.quads {
            let (x, y, w, h) = quad.rect;
            let corner = |dx: f32, dy: f32| Vertex {
                pos: [x + w * dx, y + h * dy],
                uv: [dx, dy],
            };
            vertices.extend([
                corner(0.0, 0.0),
                corner(1.0, 0.0),
                corner(0.0, 1.0),
                corner(0.0, 1.0),
                corner(1.0, 0.0),
                corner(1.0, 1.0),
            ]);
        }
        if vertices.len() > self.pictures.capacity {
            self.pictures.capacity = vertices.len().next_power_of_two();
            self.pictures.vertices = vertex_buffer(&self.device, self.pictures.capacity);
        }
        self.queue
            .write_buffer(&self.pictures.vertices, 0, bytemuck::cast_slice(&vertices));
        let viewport = [self.width(), self.height(), 0.0, 0.0];
        self.queue
            .write_buffer(&self.pictures.uniforms, 0, bytemuck::cast_slice(&viewport));
    }

    /// Draw this frame's pictures, each cut off at its pane.
    pub(crate) fn draw_pictures(&self, pass: &mut wgpu::RenderPass<'_>, frame: &PictureFrame) {
        if frame.quads.is_empty() {
            return;
        }
        let pictures = &self.pictures;
        pass.set_pipeline(&pictures.pipeline);
        pass.set_bind_group(0, &pictures.uniform_group, &[]);
        pass.set_vertex_buffer(0, pictures.vertices.slice(..));
        let (sw, sh) = (self.surface_config.width, self.surface_config.height);
        let scale = self.scale();
        for (i, quad) in frame.quads.iter().enumerate() {
            let texture = self.views[quad.view]
                .picture
                .as_ref()
                .and_then(|p| p.textures.get(quad.page)?.as_ref());
            let Some(texture) = texture else {
                continue;
            };
            let (x, y, w, h) = quad.clip;
            let x0 = ((x * scale).max(0.0) as u32).min(sw);
            let y0 = ((y * scale).max(0.0) as u32).min(sh);
            let x1 = (((x + w) * scale).max(0.0) as u32).min(sw);
            let y1 = (((y + h) * scale).max(0.0) as u32).min(sh);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
            pass.set_bind_group(1, &texture.group, &[]);
            let first = (i * 6) as u32;
            pass.draw(first..first + 6, 0..1);
        }
        pass.set_scissor_rect(0, 0, sw, sh);
    }

    /// Zoom view `v`'s picture by `factor` (`None`: back to fitting),
    /// keeping the point `at` (in the window) where it is.
    fn zoom_picture(&mut self, v: usize, factor: Option<f32>, at: Option<(f32, f32)>) {
        let area = self.views[v]
            .picture
            .as_ref()
            .and_then(|_| {
                let p = self.panes.list.iter().position(|pane| pane.current == v)?;
                Some(self.picture_area(p))
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        let Some(picture) = self.views[v].picture.as_mut() else {
            return;
        };
        let Some(factor) = factor else {
            picture.zoom = None;
            return;
        };
        let old = picture.shown_scale;
        let actual = picture.actual();
        let new = (old * factor).clamp(ZOOM_RANGE.0 * actual, ZOOM_RANGE.1 * actual);
        let (mx, my) = at.unwrap_or((area.0 + area.2 / 2.0, area.1 + area.3 / 2.0));
        // The point of the picture under (mx, my), before and after.
        let (px, py) = ((mx - picture.origin.0) / old, (my - picture.origin.1) / old);
        let (ox, oy) = (mx - px * new, my - py * new);
        picture.zoom = Some(new);
        picture.scroll = (area.0 - ox, area.1 - oy);
        // As it will be laid out: another zoom before the next frame (keys
        // come faster than frames) goes on from here.
        picture.shown_scale = new;
        picture.origin = (ox, oy);
    }

    /// The wheel over view `v`, a picture: scrolls it (by `lines` and
    /// `sideways` pixels), or with `zoom` zooms it at the mouse.
    pub(crate) fn picture_wheel(&mut self, v: usize, lines: f32, sideways: f32, zoom: bool) {
        if zoom {
            let factor = ZOOM_STEP.powf(-lines);
            self.zoom_picture(v, Some(factor), self.last_mouse);
            return;
        }
        let step = self.line_height;
        if let Some(picture) = self.views[v].picture.as_mut() {
            picture.scroll.0 += sideways;
            picture.scroll.1 += lines * step;
        }
    }

    /// A key pressed in the active view, if it shows a picture: zoom
    /// (`+`, `-`, `0` to fit, `1` for the actual size) or scroll (the
    /// arrows, Page Up/Down, Home, End). True if it was one of those.
    pub(crate) fn picture_key(&mut self, key: &Key) -> bool {
        let v = self.active;
        let Some(picture) = self.views[v].picture.as_ref() else {
            return false;
        };
        let actual = picture.actual();
        let shown = picture.shown_scale;
        let page = self
            .panes
            .list
            .iter()
            .position(|pane| pane.current == v)
            .map_or(0.0, |p| self.picture_area(p).3);
        let step = self.line_height * 3.0;
        let (dx, dy) = match key {
            Key::Character(c) => {
                let factor = match c.as_str() {
                    "+" | "=" => Some(ZOOM_STEP),
                    "-" => Some(1.0 / ZOOM_STEP),
                    "0" => None,
                    "1" => Some(actual / shown),
                    _ => return false,
                };
                self.zoom_picture(v, factor, None);
                return true;
            }
            Key::Named(NamedKey::ArrowUp) => (0.0, -step),
            Key::Named(NamedKey::ArrowDown) => (0.0, step),
            Key::Named(NamedKey::ArrowLeft) => (-step, 0.0),
            Key::Named(NamedKey::ArrowRight) => (step, 0.0),
            Key::Named(NamedKey::PageUp) => (0.0, -page * 0.9),
            Key::Named(NamedKey::PageDown | NamedKey::Space) => (0.0, page * 0.9),
            Key::Named(NamedKey::Home) => (0.0, f32::NEG_INFINITY),
            Key::Named(NamedKey::End) => (0.0, f32::INFINITY),
            _ => return false,
        };
        if let Some(picture) = self.views[v].picture.as_mut() {
            // (Kept within reach when it is laid out.)
            picture.scroll.0 = (picture.scroll.0 + dx).clamp(-1e9, 1e9);
            picture.scroll.1 = (picture.scroll.1 + dy).clamp(-1e9, 1e9);
        }
        true
    }

    /// What the status bar says about the active document if it is not
    /// text: what it is, how large, and how far it is zoomed.
    pub(crate) fn picture_status(&self, editor: &Editor) -> Option<String> {
        let binary = editor.binary.as_ref()?;
        let size = human_size(binary.size);
        let view = self.views.get(self.active)?;
        let zoom = |picture: &PictureView| {
            format!("{:.0}%", picture.shown_scale / picture.actual() * 100.0)
        };
        let mut status = match (&binary.content, view.picture.as_ref()) {
            (Content::Picture(picture), Some(shown)) => {
                let (w, h) = picture.size;
                let what = if editor.preview.is_some() {
                    String::new()
                } else {
                    format!("{size} · ")
                };
                format!(
                    "{} · {} × {} · {what}{}",
                    picture.format,
                    w.round(),
                    h.round(),
                    zoom(shown)
                )
            }
            (Content::Pdf(pdf), Some(shown)) => format!(
                "PDF · page {} of {} · {size} · {}",
                shown.page + 1,
                pdf.pages.len(),
                zoom(shown)
            ),
            (Content::Hex { shown }, _) => {
                let mut said = format!("Not a text file ({size}): shown as hex, read-only");
                if (*shown as u64) < binary.size {
                    said.push_str(&format!(", the first {}", human_size(*shown as u64)));
                }
                said
            }
            _ => return None,
        };
        if let Some(note) = &binary.note {
            status = format!("{note} · {status}");
        }
        Some(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader is checked when the window opens, too late: here it is
    /// parsed and validated as the GPU driver would.
    #[test]
    fn the_shader_is_valid_wgsl() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(SHADER).expect("parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("valid");
    }

    #[test]
    fn a_picture_fits_but_is_never_enlarged() {
        assert_eq!(fit_scale(&[(200.0, 100.0)], (100.0, 100.0), false), 0.5);
        assert_eq!(fit_scale(&[(200.0, 100.0)], (1000.0, 1000.0), false), 1.0);
    }

    #[test]
    fn a_pdf_fits_the_width_and_its_pages_stack() {
        let sizes = [(100.0, 200.0), (50.0, 100.0)];
        let scale = fit_scale(&sizes, (100.0 + 2.0 * MARGIN, 50.0), true);
        assert_eq!(scale, 1.0);
        let (rects, size) = arrange(&sizes, 2.0, true);
        assert_eq!(rects[0], (MARGIN, MARGIN, 200.0, 400.0));
        // Narrower pages are centered.
        assert_eq!(
            rects[1],
            (MARGIN + 50.0, MARGIN + 400.0 + GAP, 100.0, 200.0)
        );
        assert_eq!(size, (200.0 + 2.0 * MARGIN, 600.0 + GAP + 2.0 * MARGIN));
    }

    #[test]
    fn what_fits_is_centered_and_what_does_not_scrolls_within_reach() {
        let mut scroll = 30.0;
        assert_eq!(place(10.0, 100.0, 50.0, &mut scroll), 35.0);
        assert_eq!(scroll, 0.0);
        let mut scroll = 500.0;
        assert_eq!(place(10.0, 100.0, 300.0, &mut scroll), 10.0 - 200.0);
        assert_eq!(scroll, 200.0);
        let mut scroll = -5.0;
        assert_eq!(place(10.0, 100.0, 300.0, &mut scroll), 10.0);
    }

    #[test]
    fn halving_weighs_by_opacity() {
        // An opaque red pixel and three transparent (black) ones: still red,
        // a quarter as opaque.
        let mut rgba = vec![0u8; 16];
        rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
        let (w, h, out) = half(&(2, 2, Cow::Owned(rgba)));
        assert_eq!((w, h), (1, 1));
        assert_eq!(&out[..], &[255, 0, 0, 63]);
        // An odd size: the last row and column count twice.
        let (w, h, _) = half(&(3, 1, Cow::Owned(vec![9; 12])));
        assert_eq!((w, h), (1, 1));
    }
}
