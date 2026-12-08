//! lighted — Phase 3b: a native, GPU-rendered editor in Rust.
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
//!
//! Phase 3b adds tabs: `Application` owns a `Vec<Editor>` (one document per
//! tab); each tab gets its own small cosmic-text `Buffer` for its label, drawn
//! as an extra glyphon `TextArea`. The tab bar and document share one render
//! pass; rectangles are drawn in two ranges (behind / in front of the text).

mod editor;
mod highlight;

use std::borrow::Cow;
use std::sync::Arc;

use editor::{Editor, PADDING};
use glyphon::{
    Attrs, Buffer, Cache, Color, Cursor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use highlight::{Highlighter, Span};
use winit::{
    dpi::LogicalSize,
    event::{ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::Window,
};

/// Width of the cursor bar, in physical pixels.
const CURSOR_WIDTH: f32 = 3.0;

/// Height of the tab bar, in physical pixels.
const TAB_BAR_HEIGHT: f32 = 28.0;
/// Horizontal padding inside a tab.
const TAB_PADDING_X: f32 = 10.0;
/// Width of the close (×) hit zone at the right edge of a tab.
const CLOSE_ZONE: f32 = 18.0;
/// Font size for tab labels.
const TAB_LABEL_FONT: f32 = 13.0;

/// A rectangle drawn as two triangles: (x, y, w, h) in screen space, with a color.
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct RectVertex {
    pos: [f32; 2],
    color: [f32; 4],
}

/// A clickable tab in the tab bar (recomputed each render for hit-testing).
#[derive(Copy, Clone)]
struct TabHit {
    index: usize,
    x: f32,
    w: f32,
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
        editors: vec![editor],
        window_state: None,
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("lighted: {err:?}");
        std::process::exit(1);
    }
}

/// The app: owns all documents (tabs) and the single window's GPU state.
struct Application {
    editors: Vec<Editor>,
    window_state: Option<WindowState>,
}

impl Application {
    // --- tab management ------------------------------------------------------

    fn activate_tab(&mut self, idx: usize) {
        if idx >= self.editors.len() {
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.active = idx;
        }
        self.sync_active_tab();
    }

    fn new_tab(&mut self) {
        self.editors.push(Editor::new_empty());
        if let Some(state) = self.window_state.as_mut() {
            state.active = self.editors.len() - 1;
        }
        self.sync_active_tab();
    }

    fn close_tab(&mut self) {
        let active = self.window_state.as_ref().map_or(0, |s| s.active);
        self.close_tab_at(active);
    }

    fn close_tab_at(&mut self, idx: usize) {
        if self.editors.len() == 1 {
            // Never end up with zero tabs: reset the only document instead.
            self.editors[0] = Editor::new_empty();
            if let Some(state) = self.window_state.as_mut() {
                state.active = 0;
            }
        } else {
            self.editors.remove(idx);
            if let Some(state) = self.window_state.as_mut() {
                state.active = idx.min(self.editors.len() - 1);
            }
        }
        self.sync_active_tab();
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab. `dir` is +1 or -1; wraps around.
    fn cycle_tab(&mut self, dir: i32) {
        let n = self.editors.len();
        if n <= 1 {
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            let cur = state.active as i32;
            state.active = ((cur + dir).rem_euclid(n as i32)) as usize;
        }
        self.sync_active_tab();
    }

    /// Re-sync everything that depends on the active tab: highlighter language,
    /// text buffer, tab labels, window title. Called after any tab change.
    fn sync_active_tab(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        // The highlighter's grammar depends on the file being edited.
        state.highlighter = Highlighter::new(self.editors[active].source.as_deref());
        state.sync_text_buffer(&self.editors[active]);
        state.rebuild_tabs(&self.editors);
        state.update_title(&self.editors[active]);
        state.window.request_redraw();
    }

    // --- input ----------------------------------------------------------------

    fn on_key(&mut self, key_event: KeyEvent) {
        if key_event.state != ElementState::Pressed {
            return;
        }
        let PhysicalKey::Code(key_code) = key_event.physical_key else {
            return;
        };

        // Ctrl shortcuts (tab management; more arrive in later phases).
        let (ctrl, shift) = self
            .window_state
            .as_ref()
            .map_or((false, false), |s| (s.modifiers.control_key(), s.modifiers.shift_key()));
        if ctrl {
            match key_code {
                KeyCode::KeyN => self.new_tab(),
                KeyCode::KeyW => self.close_tab(),
                KeyCode::Tab => self.cycle_tab(if shift { -1 } else { 1 }),
                _ => {}
            }
            return;
        }

        let text = key_event.text.map(|s| s.to_string());
        let changed = {
            let Some(state) = self.window_state.as_mut() else {
                return;
            };
            let active = state.active;
            state.handle_key(&mut self.editors[active], key_code, text, state.modifiers)
        };
        if changed {
            let Some(state) = self.window_state.as_mut() else {
                return;
            };
            let active = state.active;
            state.sync_text_buffer(&self.editors[active]);
            // The dirty dot in the tab label may have appeared/disappeared.
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[active]);
            state.window.request_redraw();
        }
    }

    fn on_click(&mut self, mx: f32, my: f32) {
        // 1. Tab bar?
        if my <= TAB_BAR_HEIGHT {
            let hit = self.window_state.as_ref().and_then(|s| {
                s.tab_hit_rects
                    .iter()
                    .find(|t| mx >= t.x && mx < t.x + t.w)
                    .map(|t| (t.index, mx >= t.x + t.w - CLOSE_ZONE))
            });
            if let Some((idx, in_close_zone)) = hit {
                if in_close_zone {
                    self.close_tab_at(idx);
                } else {
                    self.activate_tab(idx);
                }
            }
            return;
        }

        // 2. Document area: position the cursor via cosmic-text hit-testing.
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let (ox, oy) = state.text_origin();
        if let Some(cursor) = state.text_buffer.hit(mx - ox, my - oy) {
            let editor = &mut self.editors[state.active];
            editor.cursor = cursor;
            editor.anchor = cursor;
            state.sync_cursor(editor);
        }
        state.window.request_redraw();
    }
}

impl winit::application::ApplicationHandler for Application {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_state.is_some() {
            return;
        }

        let title = format!("lighted — {}", self.editors[0].title());
        let attributes = Window::default_attributes()
            .with_inner_size(LogicalSize::new(900.0, 620.0))
            .with_title(title);
        let window = Arc::new(event_loop.create_window(attributes).expect("create window"));

        let mut state =
            pollster::block_on(WindowState::new(window, event_loop, &self.editors[0]));
        state.rebuild_tabs(std::slice::from_ref(&self.editors[0]));
        state.window.request_redraw();
        self.window_state = Some(state);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::KeyboardInput { event, .. } => self.on_key(event),

            WindowEvent::ModifiersChanged(modifiers) => {
                if let Some(state) = self.window_state.as_mut() {
                    state.modifiers = modifiers.state();
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                if let Some(state) = self.window_state.as_mut() {
                    state.last_mouse = Some((position.x as f32, position.y as f32));
                }
            }

            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                if button == MouseButton::Left && button_state == ElementState::Pressed {
                    if let Some(state) = self.window_state.as_ref() {
                        if let Some((x, y)) = state.last_mouse {
                            self.on_click(x, y);
                        }
                    }
                }
            }

            WindowEvent::Resized(size) => {
                let Some(state) = self.window_state.as_mut() else {
                    return;
                };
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
                if let Some(state) = self.window_state.as_mut() {
                    state.render();
                }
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

    /// Index of the active tab (into `Application::editors`).
    active: usize,

    /// One cosmic-text Buffer per tab, holding that tab's label.
    tab_buffers: Vec<Buffer>,
    /// Measured label width + padding per tab, parallel to `tab_buffers`.
    tab_widths: Vec<f32>,
    /// Screen-space tab rectangles, recomputed each render for click hit-testing.
    tab_hit_rects: Vec<TabHit>,

    /// Current cursor position (line, byte index), synced from the Editor.
    cursor_line: usize,
    cursor_index: usize,

    /// Selection anchor position, synced from the Editor.
    anchor_line: usize,
    anchor_index: usize,

    /// Current keyboard modifier state (Shift, Ctrl, etc.).
    modifiers: ModifiersState,

    /// Last mouse position in physical pixels (for click handling).
    last_mouse: Option<(f32, f32)>,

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

        // --- rectangle pipeline (tab bar, selections, cursor) ------------------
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
            active: 0,
            tab_buffers: Vec::new(),
            tab_widths: Vec::new(),
            tab_hit_rects: Vec::new(),
            cursor_line: editor.cursor.line,
            cursor_index: editor.cursor.index,
            anchor_line: editor.anchor.line,
            anchor_index: editor.anchor.index,
            modifiers: ModifiersState::empty(),
            last_mouse: None,
            rect_pipeline,
            rect_bind_group,
            rect_uniform_buffer,
            rect_vertex_buffer,
            window,
        }
    }

    /// Top-left corner of the document text area, in physical pixels.
    /// (Phase 3c will shift x when the sidebar is open.)
    fn text_origin(&self) -> (f32, f32) {
        (PADDING, TAB_BAR_HEIGHT + PADDING)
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
        self.sync_cursor(editor);
    }

    /// Sync just the cursor/anchor rendering state (no text re-sync).
    fn sync_cursor(&mut self, editor: &Editor) {
        self.cursor_line = editor.cursor.line;
        self.cursor_index = editor.cursor.index;
        self.anchor_line = editor.anchor.line;
        self.anchor_index = editor.anchor.index;
    }

    /// Rebuild the label buffers + measured widths for every tab.
    fn rebuild_tabs(&mut self, editors: &[Editor]) {
        self.tab_buffers.clear();
        self.tab_widths.clear();
        let metrics = Metrics::new(TAB_LABEL_FONT, TAB_LABEL_FONT * 1.5);
        for ed in editors {
            let label = ed.label();
            let mut buf = Buffer::new(&mut self.font_system, metrics);
            buf.set_size(None, None); // no wrapping: tabs size to their label
            buf.set_text(
                &label,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
            buf.shape_until_scroll(&mut self.font_system, false);
            // Measure the label: cursor position at end-of-text.
            let text_w = buf
                .cursor_position(&Cursor::new(0, label.len()))
                .map(|(x, _)| x)
                .unwrap_or(0.0);
            self.tab_widths.push(text_w + TAB_PADDING_X * 2.0 + CLOSE_ZONE);
            self.tab_buffers.push(buf);
        }
    }

    /// Update the OS window title for the active editor.
    fn update_title(&self, editor: &Editor) {
        let dot = if editor.dirty { " ●" } else { "" };
        self.window
            .set_title(&format!("lighted — {}{}", editor.title(), dot));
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

    /// Grow the vertex buffer if this frame needs more capacity.
    fn ensure_vertex_capacity(&mut self, vertex_count: usize) {
        let needed = (vertex_count * std::mem::size_of::<RectVertex>()) as u64;
        if needed <= self.rect_vertex_buffer.size() {
            return;
        }
        self.rect_vertex_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rect_vertex_buffer"),
            size: (needed * 2).next_power_of_two(),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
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

        // --- tab bar layout (also stored for click hit-testing) --------------
        self.tab_hit_rects.clear();
        let mut x = 0.0;
        for (i, tw) in self.tab_widths.iter().enumerate() {
            self.tab_hit_rects.push(TabHit { index: i, x, w: *tw });
            x += *tw;
        }

        // --- text areas: the document + one per tab label --------------------
        let (origin_x, origin_y) = self.text_origin();
        let bounds = TextBounds {
            left: 0,
            top: 0,
            right: self.surface_config.width as i32,
            bottom: self.surface_config.height as i32,
        };
        let mut areas: Vec<TextArea> = vec![TextArea {
            buffer: &self.text_buffer,
            left: origin_x,
            top: origin_y,
            scale: 1.0,
            bounds,
            default_color: Color::rgb(0xD4, 0xD4, 0xD4),
            custom_glyphs: &[],
        }];
        let label_top = (TAB_BAR_HEIGHT - TAB_LABEL_FONT * 1.5) / 2.0;
        for (i, buf) in self.tab_buffers.iter().enumerate() {
            let active = i == self.active;
            areas.push(TextArea {
                buffer: buf,
                left: self.tab_hit_rects[i].x + TAB_PADDING_X,
                top: label_top,
                scale: 1.0,
                bounds,
                default_color: if active {
                    Color::rgb(0xF0, 0xF0, 0xF0)
                } else {
                    Color::rgb(0x8A, 0x8A, 0x8A)
                },
                custom_glyphs: &[],
            });
        }

        // Shape + rasterize any dirty glyphs into the atlas.
        self.text_renderer
            .prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                areas,
                &mut self.swash_cache,
            )
            .expect("failed to prepare text");

        // --- geometry: cursor + selection, in screen space -------------------
        let cursor_pos = self
            .text_buffer
            .cursor_position(&Cursor::new(self.cursor_line, self.cursor_index))
            .unwrap_or((0.0, 0.0));
        let selection_rects = self.selection_rects();

        // Build the vertex buffer. Draw order matters:
        //   [tab bar + selections]  -> behind the text
        //   [cursor]                -> in front of the text
        let w = self.surface_config.width as f32;
        let mut vertices: Vec<RectVertex> = Vec::new();

        // Tab bar background + per-tab backgrounds + separator line.
        push_rect(&mut vertices, 0.0, 0.0, w, TAB_BAR_HEIGHT, [0.09, 0.09, 0.11, 1.0]);
        for hit in &self.tab_hit_rects {
            let color = if hit.index == self.active {
                [0.16, 0.16, 0.19, 1.0]
            } else {
                [0.12, 0.12, 0.14, 1.0]
            };
            push_rect(&mut vertices, hit.x, 0.0, hit.w, TAB_BAR_HEIGHT, color);
        }
        push_rect(
            &mut vertices,
            0.0,
            TAB_BAR_HEIGHT - 1.0,
            w,
            1.0,
            [0.22, 0.22, 0.26, 1.0],
        );

        // Selections (translucent blue, behind the text).
        for (rx, ry, rw, rh) in &selection_rects {
            push_rect(&mut vertices, *rx, *ry, *rw, *rh, [0.23, 0.38, 0.7, 0.6]);
        }
        let behind_text = vertices.len();

        // The cursor bar (drawn in front of the text).
        push_rect(
            &mut vertices,
            origin_x + cursor_pos.0,
            origin_y + cursor_pos.1,
            CURSOR_WIDTH,
            self.line_height,
            [1.0, 1.0, 1.0, 1.0],
        );

        // Upload this frame's geometry + viewport uniforms.
        self.ensure_vertex_capacity(vertices.len());
        self.queue
            .write_buffer(&self.rect_vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        let viewport_uniforms = RectUniforms {
            viewport: [w, self.surface_config.height as f32],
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

            pass.set_pipeline(&self.rect_pipeline);
            pass.set_bind_group(0, &self.rect_bind_group, &[]);
            pass.set_vertex_buffer(0, self.rect_vertex_buffer.slice(..));

            // 1) Tab bar + selections (behind the text).
            pass.draw(0..behind_text as u32, 0..1);

            // 2) The text: document + tab labels, via glyphon.
            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render text");

            // 3) The cursor (in front of the text).
            pass.draw(behind_text as u32..vertices.len() as u32, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        self.atlas.trim();
    }

    /// Compute selection highlight rectangles in screen space. Each entry is
    /// (x, y, w, h) in physical pixels. Returns empty if there is no selection.
    fn selection_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        let (ox, oy) = self.text_origin();
        let anchor = Cursor::new(self.anchor_line, self.anchor_index);
        let head = Cursor::new(self.cursor_line, self.cursor_index);
        // highlight() is symmetric; it yields (x_left, x_width) per line.
        let mut rects = Vec::new();
        for run in self.text_buffer.layout_runs() {
            for (x_left, x_width) in run.highlight(anchor, head) {
                if x_width <= 0.0 {
                    continue;
                }
                // run.line_top is relative to the buffer origin; add the origin.
                rects.push((ox + x_left, oy + run.line_top, x_width, self.line_height));
            }
        }
        rects
    }
}

// ---------------------------------------------------------------------------
// Rectangle pipeline: draws solid rectangles (tab bar, selections, cursor).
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

    // Bind group layout: uniform buffer for the viewport size.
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

    // Vertex buffer: dynamic, rewritten each frame with the rect vertices.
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
