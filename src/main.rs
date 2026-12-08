//! lighted — a native, GPU-rendered editor in Rust.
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
//!
//! Phase 4a adds Zed asset compatibility: highlighting runs real `.scm`
//! queries (Zed's `highlights.scm` assets when installed), and the whole UI
//! is themed from Zed theme JSONs (see `theme.rs`).

mod editor;
mod git;
mod highlight;
mod lsp;
mod theme;

use std::borrow::Cow;
use std::sync::Arc;

use editor::{Editor, PADDING};
use glyphon::{
    Attrs, Buffer, Cache, Color, Cursor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use highlight::{Highlighter, Span};
use theme::{Rgb, Theme};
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

/// Width of the file-tree sidebar, in physical pixels.
const SIDEBAR_WIDTH: f32 = 220.0;
/// Font size for sidebar entries.
const SIDEBAR_FONT: f32 = 14.0;
/// Row height for sidebar entries (also the hit-test granularity).
const SIDEBAR_LINE_HEIGHT: f32 = 20.0;

/// Height of the bottom status bar (diagnostic message), physical pixels.
const STATUS_BAR_HEIGHT: f32 = 24.0;

/// Underline color per diagnostic severity (1=error .. 4=hint), from the
/// theme's diagnostic colors.
fn severity_color(theme: &Theme, severity: u8) -> [f32; 4] {
    match severity {
        1 => rgba(theme.error),
        2 => rgba(theme.warning),
        3 => rgba(theme.info),
        _ => rgba(theme.hint),
    }
}

/// A theme RGB triple as a linear-ish RGBA float vector for the rect pipeline.
fn rgba(rgb: Rgb) -> [f32; 4] {
    [
        rgb.0 as f32 / 255.0,
        rgb.1 as f32 / 255.0,
        rgb.2 as f32 / 255.0,
        1.0,
    ]
}

/// A theme RGB triple as a glyphon text `Color`.
fn rgb(color: Rgb) -> Color {
    Color::rgb(color.0, color.1, color.2)
}

/// The theme background, brightened by `factor` (1.0 = unchanged, >1 = lighter,
/// <1 = darker). Used to derive the chrome colors (tab bar, separators) from
/// whichever theme is active, so light themes get light chrome.
fn shade(rgb: Rgb, factor: f32) -> [f32; 4] {
    [
        (rgb.0 as f32 / 255.0 * factor).min(1.0),
        (rgb.1 as f32 / 255.0 * factor).min(1.0),
        (rgb.2 as f32 / 255.0 * factor).min(1.0),
        1.0,
    ]
}

/// Convert an LSP character offset (UTF-16 code units from line start)
/// to a byte index into a UTF-8 line. Clamps to the line end.
fn lsp_char_to_byte(line: &str, char_offset: usize) -> usize {
    let mut utf16 = 0usize;
    for (byte_idx, ch) in line.char_indices() {
        if utf16 >= char_offset {
            return byte_idx;
        }
        utf16 += ch.len_utf16();
    }
    line.len()
}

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

/// One row in the file-tree sidebar.
#[derive(Clone)]
struct SidebarEntry {
    name: String,
    path: std::path::PathBuf,
    is_dir: bool,
}

/// Base text attributes: monospace, the theme's foreground color.
fn base_attrs(theme: &Theme) -> Attrs<'static> {
    Attrs::new().family(Family::Monospace).color(Color::rgb(
        theme.foreground.0,
        theme.foreground.1,
        theme.foreground.2,
    ))
}

/// Split `text` at the highlight spans into `(slice, attrs)` pairs for
/// cosmic-text's `set_rich_text`. Spans must be byte-aligned to char
/// boundaries (tree-sitter guarantees this) and are applied in order;
/// overlapping spans are dropped (outermost wins).
fn rich_text<'a>(text: &'a str, spans: Vec<Span>, theme: &Theme) -> Vec<(&'a str, Attrs<'a>)> {
    let base = base_attrs(theme);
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
        let attrs = base
            .clone()
            .color(Color::rgb(span.color.0, span.color.1, span.color.2));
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

    // Phase 4a: Zed theme compatibility. Loads a Zed theme JSON from Zed's
    // extensions dir (or $LIGHTED_THEME), falling back to the built-in palette.
    let theme = Theme::load();
    eprintln!("lighted: theme '{}'", theme.name);

    let event_loop = EventLoop::new().expect("failed to create event loop");
    // The proxy lets the LSP reader thread wake the event loop (created here
    // because in winit 0.30 only `EventLoop` — not `ActiveEventLoop` — has
    // `create_proxy`).
    let lsp_wakeup = event_loop.create_proxy();
    let mut app = Application {
        theme,
        editors: vec![editor],
        window_state: None,
        lsp: None,
        lsp_uri: None,
        doc_version: 1,
        lsp_wakeup: Some(lsp_wakeup),
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("lighted: {err:?}");
        std::process::exit(1);
    }
}

/// The app: owns all documents (tabs) and the single window's GPU state.
struct Application {
    /// The active color scheme (Phase 4a: possibly a Zed theme JSON).
    theme: Theme,
    editors: Vec<Editor>,
    window_state: Option<WindowState>,

    /// The language server for the active workspace (Phase 3d), if any.
    /// One server process per app for the spike; documents are opened/closed
    /// in it as tabs come and go.
    lsp: Option<lsp::LspClient>,
    /// The URI of the document currently open in the server.
    lsp_uri: Option<String>,
    /// Document version counter for didChange (must increase monotonically).
    doc_version: i64,
    /// Wake-up handle so the LSP reader thread can trigger redraws when
    /// diagnostics arrive asynchronously.
    lsp_wakeup: Option<winit::event_loop::EventLoopProxy<()>>,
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

    /// Ctrl+B: toggle the file-tree sidebar. First open lists the active
    /// file's directory (or the cwd for untitled documents) and focuses it
    /// (arrow keys then drive the tree until you click back into the doc).
    fn toggle_sidebar(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_open = !state.sidebar_open;
        state.sidebar_focused = state.sidebar_open;
        state.sidebar_selected = 0;
        if state.sidebar_open && state.sidebar_root.is_none() {
            let root = self.editors[state.active]
                .source
                .as_deref()
                .and_then(|p| std::path::Path::new(p).parent().map(|p| p.to_path_buf()))
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            state.sidebar_root = Some(root);
        }
        if state.sidebar_open {
            state.rebuild_sidebar();
        }
        state.reflow_text();
        state.window.request_redraw();
    }

    /// Keyboard navigation while the sidebar is focused. Returns true if the
    /// key was consumed. `Enter` opens the selected row.
    fn sidebar_key(&mut self, key_code: KeyCode) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if !state.sidebar_open || !state.sidebar_focused {
            return false;
        }
        match key_code {
            KeyCode::ArrowUp => {
                state.sidebar_selected = state.sidebar_selected.saturating_sub(1);
            }
            KeyCode::ArrowDown => {
                let max = state.sidebar_entries.len().saturating_sub(1);
                state.sidebar_selected = (state.sidebar_selected + 1).min(max);
            }
            KeyCode::Enter => {
                let entry = state.sidebar_entries.get(state.sidebar_selected).cloned();
                let Some(entry) = entry else {
                    return false;
                };
                if entry.is_dir {
                    state.sidebar_root = Some(entry.path);
                    state.rebuild_sidebar();
                    state.sidebar_selected = 0;
                } else {
                    // Hand control back to the editor and open the file.
                    state.sidebar_focused = false;
                    self.open_file(entry.path);
                    return true;
                }
            }
            // Escape (or clicking back into the doc) returns control to the editor.
            KeyCode::Escape => state.sidebar_focused = false,
            _ => return false,
        }
        state.window.request_redraw();
        true
    }

    /// Ctrl+S: write the active document to its file, clear the dirty flag,
    /// and refresh the git gutter (the file may now match HEAD again).
    fn save_active(&mut self) {
        let Some(source) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .and_then(|e| e.source.clone())
        else {
            return; // untitled document: nowhere to save to (yet)
        };
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let text = self.editors[active].text();
        if std::fs::write(&source, text).is_ok() {
            self.editors[active].dirty = false;
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[active]);
            state.update_gutter(&self.editors[active]);
            state.window.request_redraw();
        }
    }

    /// Open a file from the sidebar: switch to its tab if already open,
    /// otherwise open it in a new tab.
    fn open_file(&mut self, path: std::path::PathBuf) {
        let path_str = path.to_string_lossy().to_string();
        if let Some(idx) = self
            .editors
            .iter()
            .position(|e| e.source.as_deref() == Some(path_str.as_str()))
        {
            self.activate_tab(idx);
            return;
        }
        self.editors.push(Editor::load(Some(path.as_path())));
        if let Some(state) = self.window_state.as_mut() {
            state.active = self.editors.len() - 1;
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
        // The highlighter's grammar + colors depend on the file being edited.
        state.highlighter = Highlighter::new(self.editors[active].source.as_deref(), &self.theme);
        state.sync_text_buffer(&self.editors[active]);
        state.rebuild_tabs(&self.editors);
        state.update_title(&self.editors[active]);
        state.update_gutter(&self.editors[active]);
        state.window.request_redraw();
        // Keep the language server in sync with the active document.
        self.ensure_lsp();
    }

    // --- language server (Phase 3d) ------------------------------------------

    /// Which language server handles a file extension? For the spike: just
    /// Rust via rust-analyzer. (This map is where more servers plug in.)
    fn server_for(path: &str) -> Option<(&'static str, &'static str)> {
        match std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
        {
            Some("rs") => Some(("rust-analyzer", "rust")),
            _ => None,
        }
    }

    /// Make sure the language server is running for the active document and
    /// that the document is open in it. Called after every tab switch.
    fn ensure_lsp(&mut self) {
        let Some(source) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .and_then(|e| e.source.clone())
        else {
            return; // untitled document: nothing to analyze
        };
        let Some((server, language_id)) = Self::server_for(&source) else {
            return; // unsupported file type
        };
        let uri = lsp::path_to_uri(std::path::Path::new(&source));

        // Spawn the server on first need. The wake closure lets the reader
        // thread nudge the event loop when async results arrive.
        if self.lsp.is_none() {
            let Some(proxy) = self.lsp_wakeup.clone() else {
                return; // window not up yet; try again on the next sync
            };
            // rust-analyzer wants the workspace root; walk up to the nearest
            // ancestor containing Cargo.toml (fallback: the file's folder).
            let mut root = std::path::PathBuf::from(&source);
            let mut root_uri = lsp::path_to_uri(std::path::Path::new(&source));
            while root.pop() {
                if root.join("Cargo.toml").exists() {
                    root_uri = lsp::path_to_uri(&root);
                    break;
                }
            }
            match lsp::LspClient::spawn(server, &root_uri, move || {
                // Ignore send errors: the loop may be shutting down.
                let _ = proxy.send_event(());
            }) {
                Some(client) => self.lsp = Some(client),
                // Server not installed / failed handshake: stay silent for now.
                None => {
                    eprintln!("lighted: could not start {server}; LSP disabled");
                    return;
                }
            }
        }

        // Open the document in the server if it isn't already. Close the
        // previous one first so the server doesn't accumulate stale docs.
        if self.lsp_uri.as_deref() != Some(uri.as_str()) {
            if let (Some(client), Some(old_uri)) = (self.lsp.as_mut(), self.lsp_uri.take()) {
                client.did_close(&old_uri);
            }
            let text = self
                .window_state
                .as_ref()
                .and_then(|s| self.editors.get(s.active))
                .map(|e| e.text())
                .unwrap_or_default();
            if let Some(client) = self.lsp.as_mut() {
                client.did_open(&uri, language_id, &text);
            }
            self.lsp_uri = Some(uri);
            self.doc_version = 1;
        }
    }

    /// Notify the server that the active document changed (full sync).
    fn notify_doc_change(&mut self) {
        let Some(client) = self.lsp.as_mut() else {
            return;
        };
        let Some(uri) = self.lsp_uri.clone() else {
            return;
        };
        // Only forward edits while the active tab is the document the
        // server has open (guard against switching to an untitled tab).
        let matches = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .and_then(|e| e.source.as_deref())
            .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
        if !matches {
            return;
        }
        let Some(text) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .map(|e| e.text())
        else {
            return;
        };
        client.did_change(&uri, self.doc_version, &text);
        self.doc_version += 1;
    }

    /// Drain everything the server sent (woken by `user_event`). Applies
    /// `publishDiagnostics` to the matching editor and requests a redraw.
    fn drain_lsp(&mut self) {
        let Some(client) = self.lsp.as_mut() else {
            return;
        };
        let mut redraw = false;
        for msg in client.drain() {
            if msg.get("method").and_then(|m| m.as_str()) != Some("textDocument/publishDiagnostics")
            {
                continue;
            }
            let params = &msg["params"];
            let Some(uri) = params.get("uri").and_then(|u| u.as_str()) else {
                continue;
            };
            let diags = lsp::parse_diagnostics(params);
            // Find the editor this URI belongs to and update it.
            for editor in &mut self.editors {
                let matches = editor
                    .source
                    .as_deref()
                    .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
                if matches {
                    editor.diagnostics = diags.clone();
                    redraw = true;
                }
            }
        }
        if redraw && let Some(state) = self.window_state.as_mut() {
            state.window.request_redraw();
        }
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
        let (ctrl, shift) = self.window_state.as_ref().map_or((false, false), |s| {
            (s.modifiers.control_key(), s.modifiers.shift_key())
        });
        if ctrl {
            match key_code {
                KeyCode::KeyN => self.new_tab(),
                KeyCode::KeyW => self.close_tab(),
                KeyCode::KeyB => self.toggle_sidebar(),
                KeyCode::KeyS => self.save_active(),
                KeyCode::Tab => self.cycle_tab(if shift { -1 } else { 1 }),
                _ => {}
            }
            return;
        }

        // Sidebar navigation intercepts Up/Down/Enter while it's focused.
        if self.sidebar_key(key_code) {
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
            // Tell the language server about the edit (full sync).
            self.notify_doc_change();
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

        // 2. Sidebar (when open): a row click opens a file or enters a dir.
        let sidebar_click = self.window_state.as_ref().and_then(|s| {
            if mx >= SIDEBAR_WIDTH {
                return None;
            }
            s.sidebar_row_at(my)
                .map(|row| s.sidebar_entries[row].clone())
        });
        if let Some(entry) = sidebar_click {
            if let Some(s) = self.window_state.as_mut() {
                s.sidebar_focused = true;
                s.sidebar_selected = s
                    .sidebar_entries
                    .iter()
                    .position(|e| e.path == entry.path)
                    .unwrap_or(0);
            }
            if entry.is_dir {
                if let Some(s) = self.window_state.as_mut() {
                    s.sidebar_root = Some(entry.path);
                    s.rebuild_sidebar();
                    s.sidebar_selected = 0;
                    s.window.request_redraw();
                }
            } else {
                self.open_file(entry.path);
                if let Some(s) = self.window_state.as_mut() {
                    s.window.request_redraw();
                }
            }
            return;
        }

        // 3. Document area: position the cursor via cosmic-text hit-testing.
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_focused = false;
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

        let mut state = pollster::block_on(WindowState::new(
            window,
            event_loop,
            &self.editors[0],
            &self.theme,
        ));
        state.rebuild_tabs(std::slice::from_ref(&self.editors[0]));
        state.window.request_redraw();
        self.window_state = Some(state);

        // Open the LSP for the initial document (if it's a supported file).
        self.ensure_lsp();
    }

    /// Custom event: sent by the LSP reader thread when server messages
    /// arrive. Drain them (diagnostics may have changed).
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        self.drain_lsp();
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
                if button == MouseButton::Left
                    && button_state == ElementState::Pressed
                    && let Some(state) = self.window_state.as_ref()
                    && let Some((x, y)) = state.last_mouse
                {
                    self.on_click(x, y);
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
                state.reflow_text();

                state.window.request_redraw();
            }

            WindowEvent::RedrawRequested => {
                if let Some(state) = self.window_state.as_mut() {
                    let active = state.active;
                    let editor = &self.editors[active];
                    state.render(editor);
                }
            }

            _ => {}
        }
    }
}

struct WindowState {
    /// The active color scheme; drives chrome, text, gutter, diagnostics.
    theme: Theme,

    instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,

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

    /// File-tree sidebar state (Phase 3c).
    sidebar_open: bool,
    /// True while arrow keys / Enter drive the sidebar instead of the document.
    sidebar_focused: bool,
    /// Currently highlighted row (when the sidebar is focused).
    sidebar_selected: usize,
    /// Directory currently listed in the sidebar.
    sidebar_root: Option<std::path::PathBuf>,
    /// Rows currently listed (dirs first, then files; ".." leads).
    sidebar_entries: Vec<SidebarEntry>,
    /// Pre-shaped text buffer for the sidebar rows (one line per entry).
    sidebar_buffer: Buffer,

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

    /// Bottom status bar: the message of the diagnostic under the cursor
    /// (Phase 3d). Rebuilt only when the message changes.
    status_message: String,
    status_buffer: Buffer,

    /// 0-based line indices that differ from HEAD, for the change gutter
    /// (Phase 3e). Recomputed on tab switch and after save.
    gutter_lines: Vec<usize>,

    rect_pipeline: wgpu::RenderPipeline,
    rect_bind_group: wgpu::BindGroup,
    rect_uniform_buffer: wgpu::Buffer,
    rect_vertex_buffer: wgpu::Buffer,

    // The window must outlive the surface it backs, so it is kept last.
    window: Arc<Window>,
}

impl WindowState {
    async fn new(
        window: Arc<Window>,
        event_loop: &ActiveEventLoop,
        editor: &Editor,
        theme: &Theme,
    ) -> Self {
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

        let mut text_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(editor.font_size, editor.line_height),
        );
        let phys_w = (physical.width as f64 * scale_factor) as f32;
        let phys_h = (physical.height as f64 * scale_factor) as f32;
        text_buffer.set_size(Some(phys_w), Some(phys_h));

        // Syntax highlighting: parse + color spans, then set as rich text.
        let mut highlighter = Highlighter::new(editor.source.as_deref(), theme);
        let text = editor.text();
        let spans = highlighter.highlight(&text);
        text_buffer.set_rich_text(
            rich_text(&text, spans, theme),
            &base_attrs(theme),
            Shaping::Advanced,
            None,
        );
        text_buffer.shape_until_scroll(&mut font_system, false);

        // Sidebar text buffer (empty until the sidebar is opened).
        let sidebar_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT),
        );

        // Status bar text buffer (empty until a diagnostic is under the cursor).
        let status_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(13.0, STATUS_BAR_HEIGHT - 4.0),
        );

        // --- rectangle pipeline (tab bar, selections, cursor) ------------------
        let (rect_pipeline, rect_bind_group, rect_uniform_buffer, rect_vertex_buffer) =
            create_rect_pipeline(&device, swapchain_format);

        Self {
            theme: theme.clone(),
            instance,
            device,
            queue,
            surface,
            surface_config,
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            text_buffer,
            highlighter,
            line_height: editor.line_height,
            active: 0,
            sidebar_open: false,
            sidebar_focused: false,
            sidebar_selected: 0,
            sidebar_root: None,
            sidebar_entries: Vec::new(),
            sidebar_buffer,
            tab_buffers: Vec::new(),
            tab_widths: Vec::new(),
            tab_hit_rects: Vec::new(),
            cursor_line: editor.cursor.line,
            cursor_index: editor.cursor.index,
            anchor_line: editor.anchor.line,
            anchor_index: editor.anchor.index,
            modifiers: ModifiersState::empty(),
            last_mouse: None,
            status_message: String::new(),
            status_buffer,
            gutter_lines: Vec::new(),
            rect_pipeline,
            rect_bind_group,
            rect_uniform_buffer,
            rect_vertex_buffer,
            window,
        }
    }

    /// Top-left corner of the document text area, in physical pixels.
    /// Shifted right when the sidebar is open.
    fn text_origin(&self) -> (f32, f32) {
        let sx = if self.sidebar_open {
            SIDEBAR_WIDTH
        } else {
            0.0
        };
        (sx + PADDING, TAB_BAR_HEIGHT + PADDING)
    }

    /// Re-flow the document text for the current available size (window
    /// resize, sidebar toggle). Sizes are in physical pixels, matching the
    /// glyphon TextArea placement 1:1.
    fn reflow_text(&mut self) {
        let (ox, _) = self.text_origin();
        let w = (self.surface_config.width as f32 - ox).max(1.0);
        let h = self.surface_config.height as f32;
        self.text_buffer.set_size(Some(w), Some(h));
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// Which sidebar row (if any) is at screen y? Rows are SIDEBAR_LINE_HEIGHT
    /// tall, starting just below the tab bar.
    fn sidebar_row_at(&self, y: f32) -> Option<usize> {
        if !self.sidebar_open {
            return None;
        }
        let rel = y - TAB_BAR_HEIGHT - PADDING;
        if rel < 0.0 {
            return None;
        }
        let row = (rel / SIDEBAR_LINE_HEIGHT) as usize;
        if row < self.sidebar_entries.len() {
            Some(row)
        } else {
            None
        }
    }

    /// (Re)list `sidebar_root` in the sidebar: read the directory, sort
    /// (dirs first, ".." leading), and re-shape the sidebar text buffer.
    fn rebuild_sidebar(&mut self) {
        let mut entries: Vec<SidebarEntry> = Vec::new();
        if let Some(root) = self.sidebar_root.as_ref() {
            if let Some(parent) = root.parent() {
                entries.push(SidebarEntry {
                    name: "..".to_string(),
                    path: parent.to_path_buf(),
                    is_dir: true,
                });
            }
            if let Ok(rd) = std::fs::read_dir(root) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    entries.push(SidebarEntry {
                        name: entry.file_name().to_string_lossy().to_string(),
                        is_dir: path.is_dir(),
                        path,
                    });
                }
            }
        }
        // Sort: ".." first, then directories, then files; case-insensitive by name.
        let rank = |e: &SidebarEntry| {
            if e.name == ".." {
                0
            } else if e.is_dir {
                1
            } else {
                2
            }
        };
        entries.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        self.sidebar_entries = entries;

        // Rebuild the shaped text buffer: one line per entry, colored by
        // git state (Phase 3e), using the theme's VCS colors:
        // untracked = created (green), modified/added/renamed = modified,
        // clean = foreground.
        let statuses = self
            .sidebar_root
            .as_ref()
            .and_then(|root| git::repo_root(root))
            .map(|root| {
                let map = git::statuses(&root);
                (root, map)
            });
        let entry_state = |e: &SidebarEntry| -> Option<git::FileState> {
            let (root, map) = statuses.as_ref()?;
            let rel = e.path.strip_prefix(root).ok()?;
            map.get(rel.to_string_lossy().as_ref()).copied()
        };
        let fg = self.theme.foreground;
        let base = Attrs::new()
            .family(Family::Monospace)
            .color(Color::rgb(fg.0, fg.1, fg.2));
        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT),
        );
        buf.set_size(Some(SIDEBAR_WIDTH - 2.0 * PADDING), None);
        let mut spans: Vec<(&str, Attrs)> = Vec::new();
        for (i, e) in self.sidebar_entries.iter().enumerate() {
            let color = match entry_state(e) {
                Some(git::FileState::Untracked) => rgb(self.theme.created),
                Some(git::FileState::Modified)
                | Some(git::FileState::Added)
                | Some(git::FileState::Renamed) => rgb(self.theme.modified),
                _ => rgb(self.theme.foreground),
            };
            spans.push((e.name.as_str(), base.clone().color(color)));
            if i + 1 < self.sidebar_entries.len() {
                spans.push(("\n", base.clone()));
            }
        }
        buf.set_rich_text(spans, &base, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        self.sidebar_buffer = buf;
    }

    /// Push the editor's current text into the cosmic-text buffer and re-shape.
    /// Re-parses for syntax highlighting on every call (fine for a spike;
    /// incremental re-parse is the Phase 3+ upgrade).
    fn sync_text_buffer(&mut self, editor: &Editor) {
        let text = editor.text();
        let spans = self.highlighter.highlight(&text);
        let theme = self.theme.clone();
        self.text_buffer.set_rich_text(
            rich_text(&text, spans, &theme),
            &base_attrs(&theme),
            Shaping::Advanced,
            None,
        );
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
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
            self.tab_widths
                .push(text_w + TAB_PADDING_X * 2.0 + CLOSE_ZONE);
            self.tab_buffers.push(buf);
        }
    }

    /// Update the OS window title for the active editor.
    fn update_title(&self, editor: &Editor) {
        let dot = if editor.dirty { " ●" } else { "" };
        self.window
            .set_title(&format!("lighted — {}{}", editor.title(), dot));
    }

    /// Recompute the change gutter for `editor` (Phase 3e): which lines
    /// differ from HEAD, per `git diff`. Cheap enough to redo on tab
    /// switches and saves; a real editor would cache per file.
    fn update_gutter(&mut self, editor: &Editor) {
        self.gutter_lines.clear();
        let Some(source) = editor.source.as_deref() else {
            return; // untitled document: no git history
        };
        let path = std::path::Path::new(source);
        let Some(root) = git::repo_root(path) else {
            return; // not in a repository
        };
        let Ok(rel) = path.strip_prefix(&root) else {
            return;
        };
        self.gutter_lines = git::changed_lines(&root, &rel.to_string_lossy());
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
            KeyCode::ArrowRight => self.motion(editor, glyphon::cosmic_text::Motion::Right, extend),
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
            self.text_buffer
                .cursor_motion(&mut self.font_system, editor.cursor, None, motion)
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

    fn render(&mut self, editor: &Editor) {
        // Keep the status bar in sync with the cursor + diagnostics.
        self.update_status(editor);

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
            self.tab_hit_rects.push(TabHit {
                index: i,
                x,
                w: *tw,
            });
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
        let fg = rgb(self.theme.foreground);
        let mut areas: Vec<TextArea> = vec![TextArea {
            buffer: &self.text_buffer,
            left: origin_x,
            top: origin_y,
            scale: 1.0,
            bounds,
            default_color: fg,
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
                default_color: if active { fg } else { rgb(self.theme.hint) },
                custom_glyphs: &[],
            });
        }

        // Sidebar rows (when the sidebar is open): one text area below the
        // tab bar, positioned to match `sidebar_row_at`'s hit-test math.
        if self.sidebar_open {
            areas.push(TextArea {
                buffer: &self.sidebar_buffer,
                left: PADDING,
                top: TAB_BAR_HEIGHT + PADDING,
                scale: 1.0,
                bounds,
                default_color: fg,
                custom_glyphs: &[],
            });
        }

        // Status bar text: the diagnostic message under the cursor, if any.
        if !self.status_message.is_empty() {
            areas.push(TextArea {
                buffer: &self.status_buffer,
                left: PADDING,
                top: self.surface_config.height as f32 - STATUS_BAR_HEIGHT + 4.0,
                scale: 1.0,
                bounds,
                default_color: fg,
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

        // Tab bar background + per-tab backgrounds + separator line. All
        // derived from the theme background so light themes get light chrome.
        let bg = self.theme.background;
        let chrome = shade(bg, 0.85);
        let tab_inactive = shade(bg, 1.1);
        let tab_active = shade(bg, 1.35);
        let separator = shade(bg, 1.6);
        push_rect(&mut vertices, 0.0, 0.0, w, TAB_BAR_HEIGHT, chrome);
        for hit in &self.tab_hit_rects {
            let color = if hit.index == self.active {
                tab_active
            } else {
                tab_inactive
            };
            push_rect(&mut vertices, hit.x, 0.0, hit.w, TAB_BAR_HEIGHT, color);
        }
        push_rect(&mut vertices, 0.0, TAB_BAR_HEIGHT - 1.0, w, 1.0, separator);

        // Sidebar background + separator (when open).
        if self.sidebar_open {
            push_rect(
                &mut vertices,
                0.0,
                TAB_BAR_HEIGHT,
                SIDEBAR_WIDTH,
                self.surface_config.height as f32 - TAB_BAR_HEIGHT,
                chrome,
            );
            push_rect(
                &mut vertices,
                SIDEBAR_WIDTH - 1.0,
                TAB_BAR_HEIGHT,
                1.0,
                self.surface_config.height as f32 - TAB_BAR_HEIGHT,
                separator,
            );
            // Highlight the selected row while the sidebar is focused.
            if self.sidebar_focused && self.sidebar_selected < self.sidebar_entries.len() {
                let ry =
                    TAB_BAR_HEIGHT + PADDING + self.sidebar_selected as f32 * SIDEBAR_LINE_HEIGHT;
                push_rect(
                    &mut vertices,
                    0.0,
                    ry,
                    SIDEBAR_WIDTH,
                    SIDEBAR_LINE_HEIGHT,
                    [0.23, 0.38, 0.7, 0.5],
                );
            }
        }

        // Selections (translucent blue, behind the text).
        for (rx, ry, rw, rh) in &selection_rects {
            push_rect(&mut vertices, *rx, *ry, *rw, *rh, [0.23, 0.38, 0.7, 0.6]);
        }

        // Git change gutter (Phase 3e): a small bar left of every line that
        // differs from HEAD, colored by the theme's "modified" color.
        let gutter_color = rgba(self.theme.modified);
        for &line in &self.gutter_lines {
            let y = origin_y + line as f32 * self.line_height + 2.0;
            push_rect(
                &mut vertices,
                origin_x - 10.0,
                y,
                4.0,
                self.line_height - 4.0,
                gutter_color,
            );
        }

        // Diagnostic underlines (Phase 3d): a thin colored bar under each
        // diagnostic range, colored by severity.
        let diag_rects = self.diagnostic_rects(editor);
        for (rx, ry, rw, rh, color) in &diag_rects {
            push_rect(&mut vertices, *rx, *ry, *rw, *rh, *color);
        }
        let behind_text = vertices.len();

        // Status bar background (bottom strip) + top border.
        let h = self.surface_config.height as f32;
        push_rect(
            &mut vertices,
            0.0,
            h - STATUS_BAR_HEIGHT,
            w,
            STATUS_BAR_HEIGHT,
            chrome,
        );
        push_rect(&mut vertices, 0.0, h - STATUS_BAR_HEIGHT, w, 1.0, separator);

        // The cursor bar (drawn in front of the text), in the theme's
        // foreground so it stays visible on light themes too.
        push_rect(
            &mut vertices,
            origin_x + cursor_pos.0,
            origin_y + cursor_pos.1,
            CURSOR_WIDTH,
            self.line_height,
            rgba(self.theme.foreground),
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
                        load: wgpu::LoadOp::Clear({
                            let bg = rgba(self.theme.background);
                            wgpu::Color {
                                r: bg[0] as f64,
                                g: bg[1] as f64,
                                b: bg[2] as f64,
                                a: 1.0,
                            }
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

    /// Underline rectangles for the active editor's diagnostics (Phase 3d).
    /// Each entry: (x, y, w, h, color). LSP character offsets (UTF-16 units)
    /// are converted to byte indices, then to screen x via the text layout.
    fn diagnostic_rects(&self, editor: &Editor) -> Vec<(f32, f32, f32, f32, [f32; 4])> {
        let (ox, oy) = self.text_origin();
        let mut out = Vec::new();
        let max_line = editor.lines().len().saturating_sub(1);
        for d in &editor.diagnostics {
            let color = severity_color(&self.theme, d.severity);
            let start_line = d.start_line.min(max_line);
            let end_line = d.end_line.min(max_line);
            for line in start_line..=end_line {
                let text = &editor.lines()[line];
                // First/last line of a multi-line diagnostic is partial;
                // middle lines are underlined in full.
                let start_char = if line == d.start_line {
                    d.start_char
                } else {
                    0
                };
                let end_char = if line == d.end_line {
                    d.end_char
                } else {
                    text.chars().count()
                };
                let sb = lsp_char_to_byte(text, start_char);
                let eb = lsp_char_to_byte(text, end_char);
                let (x0, y) = self
                    .text_buffer
                    .cursor_position(&Cursor::new(line, sb))
                    .unwrap_or((0.0, oy));
                let (x1, _) = self
                    .text_buffer
                    .cursor_position(&Cursor::new(line, eb))
                    .unwrap_or((x0, y));
                // Thin bar just below the text baseline area of the line.
                out.push((
                    ox + x0,
                    oy + y + self.line_height - 3.0,
                    (x1 - x0).max(2.0),
                    2.0,
                    color,
                ));
            }
        }
        out
    }

    /// Update the status bar to show the message of the diagnostic under the
    /// cursor (if any). Re-shapes only when the message actually changes.
    fn update_status(&mut self, editor: &Editor) {
        let msg = editor
            .diagnostics
            .iter()
            .find(|d| d.start_line <= self.cursor_line && self.cursor_line <= d.end_line)
            .map(|d| d.message.lines().next().unwrap_or("").to_string())
            .unwrap_or_default();
        if msg != self.status_message {
            self.status_message = msg;
            self.status_buffer.set_text(
                &self.status_message,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
            self.status_buffer
                .shape_until_scroll(&mut self.font_system, false);
        }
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
        RectVertex {
            pos: [x + w, y],
            color,
        },
        RectVertex {
            pos: [x, y + h],
            color,
        },
        RectVertex {
            pos: [x, y + h],
            color,
        },
        RectVertex {
            pos: [x + w, y],
            color,
        },
        RectVertex {
            pos: [x + w, y + h],
            color,
        },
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
