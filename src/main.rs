//! lighted — Phase 3: a native, GPU-rendered editor in Rust.
//!
//! Rendering pipeline (this file):
//!
//!   winit window ─► wgpu surface/device ─► glyphon middleware
//!   (cosmic-text shaping ─► swash rasterization ─► etagere glyph atlas)
//!   ─► one instanced draw call for all text.
//!
//! Keyboard events move an `Editor` cursor/selection. Because the cursor and
//! selection are expressed as cosmic-text `Cursor` positions, converting them to
//! pixels for rendering is cheap: `buffer.cursor_position()` gives the caret
//! location, and `LayoutRun::highlight()` gives the selection rectangles.
//!
//! Syntax highlighting (see `highlight.rs`) parses the document with
//! tree-sitter and feeds colored spans to cosmic-text via `set_rich_text`, so
//! colors ride along with the normal shaping pipeline — no extra passes.

mod editor;
mod highlight;

use std::borrow::Cow;
use std::sync::Arc;

use editor::{Editor, PADDING};
use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use highlight::{Highlighter, Span};
use winit::{
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, ModifiersState},
    window::Window,
};

/// Width of the cursor bar, in physical pixels.
const CURSOR_WIDTH: f32 = 3.0;

/// A rectangle drawn as two triangles: (x, y, w, h) in screen space, with a color.
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct RectVertex {
    pos: [f32; 2],
    color: [f32; 4],
}

/// Base text attributes: monospace, the default light-gray foreground.
fn base_attrs() -> Attrs<'static> {
    Attrs::new()
        .family(Family::Monospace)
        .color(Color::rgb(0xD4, 0xD4, 0xD4))
}

/// Split `text` at the highlight spans into `(slice, attrs)` pairs for
/// cosmic-text's `set_rich_text`. Spans must be byte-aligned to char
/// boundaries (tree-sitter guarantees this) and are applied in order;
/// overlapping spans are dropped (outermost wins).
fn rich_text<'a>(text: &'a str, spans: Vec<Span>) -> Vec<(&'a str, Attrs<'a>)> {
    let base = base_attrs();
    let mut out = Vec::new();
    let mut pos = 0;
    for span in spans {
        // Skip spans that overlap what we've already emitted, or fall
        // outside the text (defensive; shouldn't happen with tree-sitter).
        if span.range.start < pos || span.range.end > text.len() {
            continue;
        }
        if span.range.start > pos {
            out.push((&text[pos..span.range.start], base.clone()));
        }
        let attrs = base.clone().color(Color::rgb(span.color.0, span.color.1, span.color.2));
        out.push((&text[span.range.clone()], attrs));
        pos = span.range.end;
    }
    if pos < text.len() {
        out.push((&text[pos..], base));
    }
    out
}

fn main() {
    let path = std::env::args().nth(1).map(std::path::PathBuf::from);
    let editor = Editor::load(path.as_deref());

    let event_loop = EventLoop::new().expect("failed to create event loop");
    let mut app = Application {
        editor,
        window_state: None,
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("lighted: {err:?}");
        std::process::exit(1);
    }
}

struct Application {
    editor: Editor,
    window_state: Option<WindowState>,
}

impl winit::application::ApplicationHandler for Application {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_state.is_some() {
            return;
        }

        let title = match &self.editor.source {
            Some(path) => format!("lighted — {path}"),
            None => "lighted".to_string(),
        };
        let attributes = Window::default_attributes()
            .with_inner_size(LogicalSize::new(900.0, 620.0))
            .with_title(title);
        let window = Arc::new(event_loop.create_window(attributes).expect("create window"));

        let state = pollster::block_on(WindowState::new(window, event_loop, &self.editor));
        state.window.request_redraw();
        self.window_state = Some(state);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::KeyboardInput {
                event: key_event,
                ..
            } => {
                if key_event.state == winit::event::ElementState::Pressed {
                    if let winit::keyboard::PhysicalKey::Code(key_code) = key_event.physical_key {
                        let changed = state.handle_key(
                            &mut self.editor,
                            key_code,
                            key_event.text.map(|s| s.to_string()),
                            state.modifiers,
                        );
                        if changed {
                            state.sync_text_buffer(&self.editor);
                            state.window.request_redraw();
                        }
                    }
                }
            }

            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers = modifiers.state();
            }

            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                state.surface_config.width = size.width;
                state.surface_config.height = size.height;
                state
                    .surface
                    .configure(&state.device, &state.surface_config);

                // Re-flow the text for the new physical size.
                let w = size.width as f64 * state.scale_factor;
                let h = size.height as f64 * state.scale_factor;
                state.text_buffer.set_size(Some(w as f32), Some(h as f32));
                state
                    .text_buffer
                    .shape_until_scroll(&mut state.font_system, false);

                state.window.request_redraw();
            }

            WindowEvent::RedrawRequested => {
                state.render();
            }

            _ => {}
        }
    }
}

struct WindowState {
    instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    scale_factor: f64,

    font_system: FontSystem,
    swash_cache: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    text_renderer: TextRenderer,
    text_buffer: Buffer,

    /// Syntax highlighter (tree-sitter). Re-parses the doc on each sync.
    highlighter: Highlighter,

    line_height: f32,

    /// Current cursor position (line, byte index), synced from the Editor.
    cursor_line: usize,
    cursor_index: usize,

    /// Selection anchor position, synced from the Editor.
    anchor_line: usize,
    anchor_index: usize,

    /// Current keyboard modifier state (Shift, Ctrl, etc.).
    modifiers: winit::keyboard::ModifiersState,

    rect_pipeline: wgpu::RenderPipeline,
    rect_bind_group: wgpu::BindGroup,
    rect_uniform_buffer: wgpu::Buffer,
    rect_vertex_buffer: wgpu::Buffer,

    // The window must outlive the surface it backs, so it is kept last.
    window: Arc<Window>,
}

impl WindowState {
    async fn new(window: Arc<Window>, event_loop: &ActiveEventLoop, editor: &Editor) -> Self {
        let physical = window.inner_size();
        let scale_factor = window.scale_factor();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(event_loop.owned_display_handle()),
        ));
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .expect("no GPU adapter available");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("failed to open device");

        let surface = instance
            .create_surface(window.clone())
            .expect("failed to create surface");
        let swapchain_format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: swapchain_format,
            width: physical.width.max(1),
            height: physical.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &surface_config);

        // --- glyphon text pipeline -------------------------------------------
        let mut font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(&device);
        let viewport = Viewport::new(&device, &cache);
        let mut atlas = TextAtlas::new(&device, &queue, &cache, swapchain_format);
        let text_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);

        let mut text_buffer =
            Buffer::new(&mut font_system, Metrics::new(editor.font_size, editor.line_height));
        let phys_w = (physical.width as f64 * scale_factor) as f32;
        let phys_h = (physical.height as f64 * scale_factor) as f32;
        text_buffer.set_size(Some(phys_w), Some(phys_h));

        // Syntax highlighting: parse + color spans, then set as rich text.
        let mut highlighter = Highlighter::new(editor.source.as_deref());
        let text = editor.text();
        let spans = highlighter.highlight(&text);
        text_buffer.set_rich_text(
            rich_text(&text, spans),
            &base_attrs(),
            Shaping::Advanced,
            None,
        );
        text_buffer.shape_until_scroll(&mut font_system, false);

        // --- rectangle pipeline (cursor + selection highlights) ----------------
        let (rect_pipeline, rect_bind_group, rect_uniform_buffer, rect_vertex_buffer) =
            create_rect_pipeline(&device, swapchain_format);

        Self {
            instance,
            device,
            queue,
            surface,
            surface_config,
            scale_factor,
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            text_buffer,
            highlighter,
            line_height: editor.line_height,
            cursor_line: editor.cursor.line,
            cursor_index: editor.cursor.index,
            anchor_line: editor.anchor.line,
            anchor_index: editor.anchor.index,
            modifiers: winit::keyboard::ModifiersState::empty(),
            rect_pipeline,
            rect_bind_group,
            rect_uniform_buffer,
            rect_vertex_buffer,
            window,
        }
    }

    /// Push the editor's current text into the cosmic-text buffer and re-shape.
    /// Re-parses for syntax highlighting on every call (fine for a spike;
    /// incremental re-parse is the Phase 3+ upgrade).
    fn sync_text_buffer(&mut self, editor: &Editor) {
        let text = editor.text();
        let spans = self.highlighter.highlight(&text);
        self.text_buffer.set_rich_text(
            rich_text(&text, spans),
            &base_attrs(),
            Shaping::Advanced,
            None,
        );
        self.text_buffer.shape_until_scroll(&mut self.font_system, false);

        // Sync cursor/anchor positions for rendering.
        self.cursor_line = editor.cursor.line;
        self.cursor_index = editor.cursor.index;
        self.anchor_line = editor.anchor.line;
        self.anchor_index = editor.anchor.index;
    }

    /// Route a key press to the editor. Returns true if the editor changed.
    fn handle_key(
        &mut self,
        editor: &mut Editor,
        key: KeyCode,
        text: Option<String>,
        modifiers: ModifiersState,
    ) -> bool {
        // Shift is the conventional modifier for extending a selection.
        let extend = modifiers.shift_key();

        match key {
            // Printable text -> insert it.
            _ if text.is_some() => {
                if let Some(s) = text {
                    editor.insert_text(&s, extend);
                }
                true
            }

            KeyCode::Enter => {
                editor.insert_newline(extend);
                true
            }
            KeyCode::Backspace => {
                editor.backspace(extend);
                true
            }
            KeyCode::Delete => {
                editor.delete_forward(extend);
                true
            }

            // Movement keys map to cosmic-text Motion via cursor_motion.
            KeyCode::ArrowLeft => self.motion(editor, glyphon::cosmic_text::Motion::Left, extend),
            KeyCode::ArrowRight => {
                self.motion(editor, glyphon::cosmic_text::Motion::Right, extend)
            }
            KeyCode::ArrowUp => self.motion(editor, glyphon::cosmic_text::Motion::Up, extend),
            KeyCode::ArrowDown => self.motion(editor, glyphon::cosmic_text::Motion::Down, extend),
            KeyCode::Home => self.motion(editor, glyphon::cosmic_text::Motion::Home, extend),
            KeyCode::End => self.motion(editor, glyphon::cosmic_text::Motion::End, extend),
            KeyCode::PageUp => self.motion(editor, glyphon::cosmic_text::Motion::PageUp, extend),
            KeyCode::PageDown => {
                self.motion(editor, glyphon::cosmic_text::Motion::PageDown, extend)
            }

            _ => false,
        }
    }

    /// Move the cursor by a cosmic-text motion. If `extend` is false, any
    /// selection is collapsed (anchor follows the cursor).
    fn motion(
        &mut self,
        editor: &mut Editor,
        motion: glyphon::cosmic_text::Motion,
        extend: bool,
    ) -> bool {
        let Some((new_cursor, _)) =
            self.text_buffer.cursor_motion(&mut self.font_system, editor.cursor, None, motion)
        else {
            return false;
        };
        editor.cursor = new_cursor;
        if !extend {
            editor.anchor = editor.cursor;
        }
        true
    }

    fn render(&mut self) {
        // Keep the glyphon viewport in sync with the current surface size.
        self.viewport.update(
            &self.queue,
            Resolution {
                width: self.surface_config.width,
                height: self.surface_config.height,
            },
        );

        // Shape + rasterize any dirty glyphs into the atlas.
        self.text_renderer
            .prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [TextArea {
                    buffer: &self.text_buffer,
                    left: PADDING,
                    top: PADDING,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: self.surface_config.width as i32,
                        bottom: self.surface_config.height as i32,
                    },
                    default_color: Color::rgb(0xD4, 0xD4, 0xD4),
                    custom_glyphs: &[],
                }],
                &mut self.swash_cache,
            )
            .expect("failed to prepare text");

        // Compute the cursor rectangle and selection highlights from the
        // current text layout. Both live in the same coordinate space as the
        // glyphon TextArea (PADDING + buffer coordinates).
        let cursor_rect = self
            .text_buffer
            .cursor_position(&glyphon::Cursor::new(self.cursor_line, self.cursor_index))
            .unwrap_or((0.0, 0.0));

        // Selection spans: collect the (x_left, x_width) rectangles for the
        // selected region, one set per line it spans.
        let selection_rects = self.selection_rects();

        // Build the vertex buffer: selection rects first (behind text),
        // then the cursor rect (in front of text).
        let mut vertices = Vec::with_capacity((selection_rects.len() + 1) * 6);
        for (x, y, w, h) in &selection_rects {
            push_rect(&mut vertices, *x, *y, *w, *h, [0.23, 0.38, 0.7, 0.6]);
        }
        push_rect(
            &mut vertices,
            PADDING + cursor_rect.0,
            PADDING + cursor_rect.1,
            CURSOR_WIDTH,
            self.line_height,
            [1.0, 1.0, 1.0, 1.0],
        );

        // Upload vertices to the GPU.
        self.queue.write_buffer(
            &self.rect_vertex_buffer,
            0,
            bytemuck::cast_slice(&vertices),
        );

        // Upload viewport uniforms.
        let viewport_uniforms = RectUniforms {
            viewport: [
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            ],
            pad: [0.0, 0.0],
        };
        self.queue.write_buffer(
            &self.rect_uniform_buffer,
            0,
            bytemuck::bytes_of(&viewport_uniforms),
        );

        // Acquire the next swapchain image.
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Suboptimal(_) => {
                self.surface.configure(&self.device, &self.surface_config);
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .expect("recreate surface");
                self.surface.configure(&self.device, &self.surface_config);
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                panic!("surface validation error");
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.11,
                            g: 0.11,
                            b: 0.13,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // 1) Selection highlights + cursor (behind and in front of text).
            //    Drawn as a batched vertex buffer: selection rects first,
            //    then the cursor rect on top.
            pass.set_pipeline(&self.rect_pipeline);
            pass.set_bind_group(0, &self.rect_bind_group, &[]);
            pass.set_vertex_buffer(0, self.rect_vertex_buffer.slice(..));
            pass.draw(0..(vertices.len() as u32), 0..1);

            // 2) The text, via glyphon.
            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render text");
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        self.atlas.trim();
    }

    /// Compute selection highlight rectangles in screen space. Each entry is
    /// (x, y, w, h) in physical pixels. Returns empty if there is no selection.
    fn selection_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        let anchor = glyphon::Cursor::new(self.anchor_line, self.anchor_index);
        let head = glyphon::Cursor::new(self.cursor_line, self.cursor_index);
        // highlight() is symmetric; it yields (x_left, x_width) per line.
        let mut rects = Vec::new();
        for run in self.text_buffer.layout_runs() {
            for (x_left, x_width) in run.highlight(anchor, head) {
                if x_width <= 0.0 {
                    continue;
                }
                // run.line_top is relative to the buffer origin; add PADDING.
                rects.push((PADDING + x_left, PADDING + run.line_top, x_width, self.line_height));
            }
        }
        rects
    }
}

// ---------------------------------------------------------------------------
// Rectangle pipeline: draws solid rectangles (cursor + selection highlights).
// ---------------------------------------------------------------------------

/// Append a rectangle (as two triangles) to the vertex buffer.
fn push_rect(vertices: &mut Vec<RectVertex>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
    // Two triangles: (0,0)-(1,0)-(0,1) and (0,1)-(1,0)-(1,1), scaled to (w,h).
    vertices.extend_from_slice(&[
        RectVertex { pos: [x, y], color },
        RectVertex { pos: [x + w, y], color },
        RectVertex { pos: [x, y + h], color },
        RectVertex { pos: [x, y + h], color },
        RectVertex { pos: [x + w, y], color },
        RectVertex { pos: [x + w, y + h], color },
    ]);
}

const RECT_SHADER: &str = r#"
struct RectUniforms {
    viewport: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: RectUniforms;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
) -> VertexOutput {
    var out: VertexOutput;
    // Map physical pixels -> clip space (y grows downward on screen).
    let clip_x = pos.x / uniforms.viewport.x * 2.0 - 1.0;
    let clip_y = 1.0 - pos.y / uniforms.viewport.y * 2.0;
    out.position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return color;
}
"#;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct RectUniforms {
    viewport: [f32; 2],
    pad: [f32; 2],
}

fn create_rect_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (
    wgpu::RenderPipeline,
    wgpu::BindGroup,
    wgpu::Buffer,
    wgpu::Buffer,
) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rect_shader"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(RECT_SHADER)),
    });

    // Bind group layout: uniform buffer for viewport, vertex buffer for rects.
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rect_bind_group_layout"),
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

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rect_pipeline_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rect_uniform_buffer"),
        size: std::mem::size_of::<RectUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rect_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }],
    });

    // Vertex buffer: dynamic, will be updated each frame with the rect vertices.
    // Start with space for 100 rectangles (600 vertices); grow if needed.
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rect_vertex_buffer"),
        size: 600 * std::mem::size_of::<RectVertex>() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("rect_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<RectVertex>() as u64,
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
                        format: wgpu::VertexFormat::Float32x4,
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
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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

    (pipeline, bind_group, uniform_buffer, vertex_buffer)
}
