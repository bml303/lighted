//! zedlite — Phase 1 spike: a native, GPU-rendered editor foundation in Rust.
//!
//! Rendering pipeline (this file):
//!
//!   winit window ─► wgpu surface/device ─► glyphon middleware
//!   (cosmic-text shaping ─► swash rasterization ─► etagere glyph atlas)
//!   ─► one instanced draw call for all text.
//!
//! The text cursor is drawn with a tiny dedicated pipeline to demonstrate
//! rendering geometry that isn't text.
//!
//! See README.md for what's intentionally stubbed and what comes next.

mod editor;

use std::borrow::Cow;
use std::sync::Arc;

use editor::{Editor, PADDING};
use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use winit::{
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::Window,
};

/// Width of the cursor bar, in physical pixels.
const CURSOR_WIDTH: f32 = 3.0;

fn main() {
    let path = std::env::args().nth(1);
    let editor = Editor::load(path.as_deref());

    let event_loop = EventLoop::new().expect("failed to create event loop");
    let mut app = Application {
        editor,
        window_state: None,
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("zedlite: {err:?}");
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
            Some(path) => format!("zedlite — {path}"),
            None => "zedlite".to_string(),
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

    line_height: f32,
    cursor_pipeline: wgpu::RenderPipeline,
    cursor_bind_group: wgpu::BindGroup,
    cursor_uniform_buffer: wgpu::Buffer,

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
        text_buffer.set_text(
            &editor.text,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        text_buffer.shape_until_scroll(&mut font_system, false);

        // --- cursor pipeline --------------------------------------------------
        let (cursor_pipeline, cursor_bind_group, cursor_uniform_buffer) =
            create_cursor_pipeline(&device, swapchain_format);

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
            line_height: editor.line_height,
            cursor_pipeline,
            cursor_bind_group,
            cursor_uniform_buffer,
            window,
        }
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

        // Upload this frame's cursor uniforms into the uniform buffer.
        let cursor_uniforms = CursorUniforms {
            rect: [PADDING, PADDING, CURSOR_WIDTH, self.line_height],
            color: [1.0, 1.0, 1.0, 1.0],
            viewport: [
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            ],
            pad: [0.0, 0.0],
        };
        self.queue.write_buffer(
            &self.cursor_uniform_buffer,
            0,
            bytemuck::bytes_of(&cursor_uniforms),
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

            // 1) The text, via glyphon.
            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render text");

            // 2) The cursor, via a dedicated solid-rectangle pipeline.
            pass.set_pipeline(&self.cursor_pipeline);
            pass.set_bind_group(0, &self.cursor_bind_group, &[]);
            pass.draw(0..6, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        self.atlas.trim();
    }
}

// ---------------------------------------------------------------------------
// Cursor pipeline: draws one solid rectangle (the text caret).
// ---------------------------------------------------------------------------

const CURSOR_SHADER: &str = r#"
struct Cursor {
    rect: vec4<f32>,     // x, y, width, height in physical pixels
    color: vec4<f32>,
    viewport: vec2<f32>, // surface width, height in physical pixels
    pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> cursor: Cursor;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    // A unit quad expressed as two triangles; no vertex buffer required.
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );
    let c = corners[vertex_index];
    let px = cursor.rect.x + c.x * cursor.rect.z;
    let py = cursor.rect.y + c.y * cursor.rect.w;
    // Map physical pixels -> clip space (y grows downward on screen).
    let clip_x = px / cursor.viewport.x * 2.0 - 1.0;
    let clip_y = 1.0 - py / cursor.viewport.y * 2.0;
    return vec4<f32>(clip_x, clip_y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return cursor.color;
}
"#;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct CursorUniforms {
    rect: [f32; 4],
    color: [f32; 4],
    viewport: [f32; 2],
    pad: [f32; 2],
}

fn create_cursor_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroup, wgpu::Buffer) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cursor_shader"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(CURSOR_SHADER)),
    });

    // One uniform-buffer binding holding the cursor rect/color/viewport.
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cursor_bind_group_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cursor_pipeline_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cursor_uniform_buffer"),
        size: std::mem::size_of::<CursorUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cursor_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }],
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cursor_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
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

    (pipeline, bind_group, uniform_buffer)
}
