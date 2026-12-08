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
mod find;
mod git;
mod highlight;
mod lsp;
mod theme;

use std::borrow::Cow;
use std::sync::Arc;

use editor::{Editor, PADDING};
use glyphon::{
    Attrs, Buffer, Cache, Color, ColorMode, Cursor, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use highlight::{Highlighter, Span};
use theme::{Rgb, Theme};
use winit::{
    dpi::LogicalSize,
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::Window,
};

/// Gap between the line-number column and the document text, in physical
/// pixels. The git change bar lives inside this gap.
const LINE_NUMBER_GAP: f32 = 18.0;
/// The line-number column is always at least this many digits wide, so the
/// text doesn't shift when a short file grows past 9 lines.
const LINE_NUMBER_MIN_DIGITS: usize = 3;

/// Width of the cursor bar, in physical pixels.
const CURSOR_WIDTH: f32 = 3.0;

/// Height of the tab bar, in physical pixels.
const TAB_BAR_HEIGHT: f32 = 28.0;
/// Horizontal padding inside a tab.
const TAB_PADDING_X: f32 = 10.0;
/// Width of the close (×) hit zone at the right edge of a tab: the right
/// padding plus the × glyph and a little slack to its left.
const CLOSE_ZONE: f32 = 26.0;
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

/// Height of the main menu bar (File / View), physical pixels.
const MENU_BAR_HEIGHT: f32 = 26.0;
/// Font size for menu titles and dropdown items.
const MENU_FONT: f32 = 13.0;
/// Horizontal padding inside a menu title / dropdown item.
const MENU_PADDING_X: f32 = 10.0;
/// Row height of a dropdown item.
const MENU_ROW_HEIGHT: f32 = 22.0;
/// Total top chrome (menu bar + tab bar); document/sidebar start below it.
const TOP_BAR_HEIGHT: f32 = MENU_BAR_HEIGHT + TAB_BAR_HEIGHT;

/// Width of the scrollbar column at the right edge of the document area,
/// in physical pixels (VSCode's default is 14).
const SCROLLBAR_WIDTH: f32 = 14.0;
/// Minimum scrollbar thumb height, in physical pixels: even a very long
/// document keeps a grabbable handle.
const SCROLLBAR_MIN_THUMB: f32 = 28.0;

/// An action a menu item can trigger. Only things that actually exist yet.
#[derive(Copy, Clone, PartialEq, Eq)]
enum MenuAction {
    NewTab,
    OpenFile,
    OpenFolder,
    Save,
    SaveAs,
    CloseTab,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Replace,
    ToggleSidebar,
}

/// One menu-bar title and its dropdown items.
struct MenuDef {
    title: &'static str,
    items: &'static [(&'static str, MenuAction)],
}

/// The main menu. (Deliberately limited to implemented actions.)
const MENUS: &[MenuDef] = &[
    MenuDef {
        title: "File",
        items: &[
            ("New Tab", MenuAction::NewTab),
            ("Open File…", MenuAction::OpenFile),
            ("Open Folder…", MenuAction::OpenFolder),
            ("Save", MenuAction::Save),
            ("Save As…", MenuAction::SaveAs),
            ("Close Tab", MenuAction::CloseTab),
            ("Quit", MenuAction::Quit),
        ],
    },
    MenuDef {
        title: "Edit",
        items: &[
            ("Undo", MenuAction::Undo),
            ("Redo", MenuAction::Redo),
            ("Cut", MenuAction::Cut),
            ("Copy", MenuAction::Copy),
            ("Paste", MenuAction::Paste),
            ("Select All", MenuAction::SelectAll),
            ("Find", MenuAction::Find),
            ("Replace", MenuAction::Replace),
        ],
    },
    MenuDef {
        title: "View",
        items: &[("Toggle Sidebar", MenuAction::ToggleSidebar)],
    },
];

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

/// Number of text lines fully visible in a viewport of `viewport_h` pixels.
fn visible_lines(viewport_h: f32, line_height: f32) -> usize {
    (viewport_h / line_height).floor().max(1.0) as usize
}

/// Compute the vertical scrollbar thumb rectangle from document geometry.
///
/// Pure function (no wgpu / cosmic-text state) so it is unit-testable.
///
/// * `viewport_h` — height of the visible document area, in physical pixels.
/// * `line_height` — height of one text line, in physical pixels.
/// * `n_lines` — total lines in the document.
/// * `scroll_line` — the 0-based line currently at the top of the viewport.
///
/// Returns `Some((thumb_y, thumb_h))` as offsets within the scrollbar track
/// (which spans the document viewport), or `None` when the document fits
/// entirely and no scrollbar is needed. The thumb height is proportional to
/// the visible fraction, clamped to a minimum so long documents stay
/// grabbable; `thumb_y` maps the scroll position linearly onto the track.
fn scrollbar_thumb(
    viewport_h: f32,
    line_height: f32,
    n_lines: usize,
    scroll_line: usize,
) -> Option<(f32, f32)> {
    if line_height <= 0.0 || viewport_h <= 0.0 {
        return None;
    }
    let visible = visible_lines(viewport_h, line_height);
    // Document fits: nothing to scroll, no scrollbar.
    if n_lines <= visible {
        return None;
    }
    // Thumb height ∝ visible fraction, with a floor so it stays grabbable.
    let frac = visible as f32 / n_lines as f32;
    let thumb_h = (viewport_h * frac).max(SCROLLBAR_MIN_THUMB).min(viewport_h);
    // How far the thumb can travel within the track.
    let travel = viewport_h - thumb_h;
    // The maximum scroll line is "total minus visible" (last page).
    let max_scroll = n_lines.saturating_sub(visible);
    let scroll_line = scroll_line.min(max_scroll);
    // Linear map of scroll position onto the track.
    let thumb_y = if max_scroll == 0 {
        0.0
    } else {
        travel * scroll_line as f32 / max_scroll as f32
    };
    Some((thumb_y, thumb_h))
}

/// Inverse of [`scrollbar_thumb`]: map a thumb offset within the track back
/// to the document line it represents. Used when dragging the thumb or
/// clicking the track. Returns `None` when the document needs no scrollbar.
fn scroll_line_for_thumb_y(
    viewport_h: f32,
    line_height: f32,
    n_lines: usize,
    thumb_y: f32,
) -> Option<usize> {
    if line_height <= 0.0 || viewport_h <= 0.0 {
        return None;
    }
    let visible = visible_lines(viewport_h, line_height);
    if n_lines <= visible {
        return None;
    }
    let frac = visible as f32 / n_lines as f32;
    let thumb_h = (viewport_h * frac).max(SCROLLBAR_MIN_THUMB).min(viewport_h);
    let travel = viewport_h - thumb_h;
    let max_scroll = n_lines.saturating_sub(visible);
    if travel <= 0.0 || max_scroll == 0 {
        return Some(0);
    }
    let frac = (thumb_y / travel).clamp(0.0, 1.0);
    Some((frac * max_scroll as f32).round() as usize)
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

/// A native file dialog to show (Phase 5d).
#[derive(Copy, Clone, PartialEq, Eq)]
enum DialogKind {
    OpenFile,
    OpenFolder,
    SaveAs,
}

/// What a file dialog returned. Dialogs run on their own thread (so the
/// window keeps repainting while one is open) and report back through a
/// channel; `Cancelled` is sent too, to clear the "dialog open" flag.
enum DialogResult {
    OpenFiles(Vec<std::path::PathBuf>),
    OpenFolder(std::path::PathBuf),
    /// Save the editor with this `Editor::id` to the chosen path.
    SaveAs(u64, std::path::PathBuf),
    Cancelled,
}

/// Find-in-file state (Phase 5c). Exists while the find bar is open.
struct FindState {
    /// What the user typed into the find bar.
    query: String,
    /// Every match in the active document, in document order. Recomputed
    /// when the query or the document changes.
    matches: Vec<find::Match>,
    /// Whether typing goes to the find bar (true) or to the document
    /// (false — the bar stays open and matches stay highlighted).
    focused: bool,
    /// The replacement text, when the bar was opened for replace (Ctrl+H).
    replace: Option<String>,
    /// True while typing goes to the replace field rather than the query
    /// (Tab switches). Only meaningful when `replace` is `Some`.
    in_replace: bool,
}

/// Something that would throw away unsaved changes, held back until the
/// user answers the save / discard / cancel prompt in the status bar.
#[derive(Copy, Clone, PartialEq, Eq)]
enum PendingAction {
    /// Close the tab holding the editor with this `Editor::id`.
    CloseTab(u64),
    Quit,
}

/// Which match a find jump selects, relative to the current selection.
#[derive(Copy, Clone, PartialEq, Eq)]
enum FindJump {
    /// The match at or after the selection start (used while typing the
    /// query, so the search is incremental and doesn't hop ahead).
    Here,
    Next,
    Prev,
}

/// A screen-space rectangle `(x, y, width, height)` in physical pixels.
type MenuRect = (f32, f32, f32, f32);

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
    // `lighted <file>` opens the file; `lighted <folder>` opens the folder in
    // the file tree with an empty document.
    let path = std::env::args().nth(1).map(std::path::PathBuf::from);
    let initial_root = path.as_ref().filter(|p| p.is_dir()).cloned();
    let editor = match &initial_root {
        Some(_) => Editor::new_empty(),
        None => Editor::load(path.as_deref()),
    };
    let (dialog_tx, dialog_rx) = std::sync::mpsc::channel();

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
        clipboard: None,
        dialog_tx,
        dialog_rx,
        dialog_open: false,
        initial_root,
        prompt: None,
        after_save_as: None,
        should_quit: false,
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

    /// System clipboard handle, created on first use and then kept alive:
    /// on X11/Wayland the *owner* serves the clipboard contents, so dropping
    /// the handle right after a copy would lose what was copied.
    clipboard: Option<arboard::Clipboard>,

    /// File dialogs (Phase 5d): results arrive on `dialog_rx` from the
    /// dialog's thread; `dialog_open` keeps a second dialog from stacking.
    dialog_tx: std::sync::mpsc::Sender<DialogResult>,
    dialog_rx: std::sync::mpsc::Receiver<DialogResult>,
    dialog_open: bool,
    /// A folder given on the command line: becomes the file tree's root.
    initial_root: Option<std::path::PathBuf>,

    /// Unsaved-changes guard (Phase 5e): the action waiting for the user's
    /// answer to the prompt shown in the status bar.
    prompt: Option<PendingAction>,
    /// An action to finish once a Save As dialog succeeds — the user chose
    /// "save" in the prompt for a document that has no file yet.
    after_save_as: Option<PendingAction>,
    /// Set when the app should exit; acted on in `about_to_wait`, which has
    /// the event-loop handle.
    should_quit: bool,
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

    /// Close a tab — unless it has unsaved changes, in which case the user
    /// is asked first (see `ask`).
    fn close_tab_at(&mut self, idx: usize) {
        let Some(editor) = self.editors.get(idx) else {
            return;
        };
        if editor.dirty {
            let (id, title) = (editor.id, editor.title());
            self.activate_tab(idx); // show what the question is about
            self.ask(
                PendingAction::CloseTab(id),
                format!("{title} has unsaved changes"),
            );
            return;
        }
        self.force_close_tab_at(idx);
    }

    /// Close a tab without asking, discarding any unsaved changes.
    fn force_close_tab_at(&mut self, idx: usize) {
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
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        let Some(source) = self.editors[active].source.clone() else {
            // Untitled document: ask where to save it.
            self.request_dialog(DialogKind::SaveAs);
            return;
        };
        if let Err(err) = self.editors[active].save_to(std::path::Path::new(&source)) {
            self.notify(format!("Could not save {source}: {err}"));
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[active]);
            state.update_gutter(&self.editors[active]);
            state.window.request_redraw();
        }
    }

    // --- notices + unsaved-changes guard (Phase 5e) --------------------------

    /// Show a one-line message in the status bar until the next key press.
    fn notify(&mut self, message: String) {
        if let Some(state) = self.window_state.as_mut() {
            state.notice = Some(message);
            state.window.request_redraw();
        }
    }

    /// Hold `action` back and ask in the status bar what to do about the
    /// unsaved changes. The answer arrives through `prompt_key`.
    fn ask(&mut self, action: PendingAction, what: String) {
        self.prompt = Some(action);
        self.notify(format!(
            "{what} —  S: save   D: discard   Esc: cancel"
        ));
    }

    /// Quit — unless documents have unsaved changes, in which case ask.
    fn request_quit(&mut self) {
        let dirty: Vec<&Editor> = self.editors.iter().filter(|e| e.dirty).collect();
        let what = match dirty.as_slice() {
            [] => {
                self.should_quit = true;
                return;
            }
            [one] => format!("{} has unsaved changes", one.title()),
            many => format!("{} documents have unsaved changes", many.len()),
        };
        self.ask(PendingAction::Quit, what);
    }

    /// Keys while the unsaved-changes prompt is up. The prompt is modal:
    /// every key press is consumed. Returns false when no prompt is active.
    fn prompt_key(&mut self, key_event: &KeyEvent) -> bool {
        let Some(action) = self.prompt else {
            return false;
        };
        let letter = match &key_event.logical_key {
            winit::keyboard::Key::Character(c) => c.to_ascii_lowercase().chars().next(),
            _ => None,
        };
        let escape = matches!(
            key_event.physical_key,
            PhysicalKey::Code(KeyCode::Escape)
        );
        match letter {
            Some('s') | Some('y') => {
                self.end_prompt();
                self.save_then(action);
            }
            Some('d') | Some('n') => {
                self.end_prompt();
                self.perform(action);
            }
            _ if escape => self.end_prompt(),
            _ => {} // anything else: keep asking
        }
        true
    }

    /// Dismiss the prompt (the pending action is dropped unless the caller
    /// carries it on).
    fn end_prompt(&mut self) {
        self.prompt = None;
        if let Some(state) = self.window_state.as_mut() {
            state.notice = None;
            state.window.request_redraw();
        }
    }

    /// Carry out a held-back action, discarding whatever is still unsaved.
    fn perform(&mut self, action: PendingAction) {
        match action {
            PendingAction::Quit => self.should_quit = true,
            PendingAction::CloseTab(id) => {
                if let Some(idx) = self.editors.iter().position(|e| e.id == id) {
                    self.force_close_tab_at(idx);
                }
            }
        }
    }

    /// The "save" answer: save what `action` would lose, then perform it.
    /// A document without a file needs a Save As dialog first; the action
    /// then completes when that dialog succeeds (`after_save_as`), and is
    /// dropped if the dialog is cancelled. If a save fails, nothing is
    /// closed.
    fn save_then(&mut self, action: PendingAction) {
        let targets: Vec<usize> = self
            .editors
            .iter()
            .enumerate()
            .filter(|(_, e)| match action {
                PendingAction::CloseTab(id) => e.id == id,
                PendingAction::Quit => e.dirty,
            })
            .map(|(i, _)| i)
            .collect();
        for idx in targets {
            let Some(source) = self.editors[idx].source.clone() else {
                // Untitled: name it first, then continue with `action`
                // (for Quit this comes back here for any remaining ones).
                self.activate_tab(idx);
                self.after_save_as = Some(action);
                self.request_dialog(DialogKind::SaveAs);
                return;
            };
            if let Err(err) = self.editors[idx].save_to(std::path::Path::new(&source)) {
                self.activate_tab(idx);
                self.notify(format!("Could not save {source}: {err}"));
                return;
            }
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_tabs(&self.editors);
        }
        self.perform(action);
    }

    // --- file dialogs (Phase 5d) ---------------------------------------------

    /// Show a native file dialog. It runs on its own thread — a blocking
    /// dialog on the UI thread would freeze the window — and its result
    /// comes back through `dialog_rx`, with the event loop woken to collect
    /// it (see `drain_dialogs`).
    fn request_dialog(&mut self, kind: DialogKind) {
        if self.dialog_open {
            self.after_save_as = None;
            return; // one dialog at a time
        }
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        let editor = &self.editors[active];
        let editor_id = editor.id;
        // Start where the user is working: next to the active file, else in
        // the file tree's folder.
        let file = editor.source.as_deref().map(std::path::PathBuf::from);
        let start_dir = file
            .as_deref()
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .or_else(|| self.window_state.as_ref()?.sidebar_root.clone())
            // Dialogs want an absolute directory.
            .and_then(|p| std::fs::canonicalize(p).ok());
        let file_name = file
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string());

        let tx = self.dialog_tx.clone();
        let wake = self.lsp_wakeup.clone();
        self.dialog_open = true;
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(dir) = start_dir {
                dialog = dialog.set_directory(dir);
            }
            let result = match kind {
                DialogKind::OpenFile => dialog
                    .set_title("Open File")
                    .pick_files()
                    .map(DialogResult::OpenFiles),
                DialogKind::OpenFolder => dialog
                    .set_title("Open Folder")
                    .pick_folder()
                    .map(DialogResult::OpenFolder),
                DialogKind::SaveAs => {
                    if let Some(name) = file_name {
                        dialog = dialog.set_file_name(name);
                    }
                    dialog
                        .set_title("Save As")
                        .save_file()
                        .map(|path| DialogResult::SaveAs(editor_id, path))
                }
            };
            let _ = tx.send(result.unwrap_or(DialogResult::Cancelled));
            if let Some(wake) = wake {
                let _ = wake.send_event(());
            }
        });
    }

    /// Apply the results of finished file dialogs (woken by `user_event`).
    fn drain_dialogs(&mut self) {
        while let Ok(result) = self.dialog_rx.try_recv() {
            self.dialog_open = false;
            match result {
                // Cancelling a Save As also cancels the close/quit that
                // was waiting for it.
                DialogResult::Cancelled => self.after_save_as = None,
                DialogResult::OpenFiles(paths) => {
                    for path in paths {
                        self.open_file(path);
                    }
                }
                DialogResult::OpenFolder(path) => self.open_folder(path),
                DialogResult::SaveAs(id, path) => {
                    // The tab may have moved (or been closed) meanwhile.
                    let Some(idx) = self.editors.iter().position(|e| e.id == id) else {
                        continue;
                    };
                    if let Err(err) = self.editors[idx].save_to(&path) {
                        self.after_save_as = None;
                        self.notify(format!("Could not save {}: {err}", path.display()));
                        continue;
                    }
                    // The name (and maybe the language) changed: refresh
                    // tabs, title, highlighting, gutter and the file tree.
                    if let Some(state) = self.window_state.as_mut() {
                        state.rebuild_sidebar();
                    }
                    self.sync_active_tab();
                    // Saving was the first half of a guarded close/quit:
                    // carry on (saving any further unsaved documents).
                    if let Some(action) = self.after_save_as.take() {
                        self.save_then(action);
                    }
                }
            }
        }
    }

    /// Make `path` the root of the file tree and show it.
    fn open_folder(&mut self, path: std::path::PathBuf) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_root = Some(path);
        state.sidebar_selected = 0;
        let was_open = state.sidebar_open;
        state.sidebar_open = true;
        state.sidebar_focused = true;
        state.rebuild_sidebar();
        if !was_open {
            state.reflow_text(); // the text area just got narrower
        }
        state.window.request_redraw();
    }

    /// Open a file from the sidebar: switch to its tab if already open,
    /// otherwise open it in a new tab.
    fn open_file(&mut self, path: std::path::PathBuf) {
        // Compare canonical paths, so `src/main.rs` from the command line
        // and `/abs/…/src/main.rs` from a dialog are the same document.
        let canonical = std::fs::canonicalize(&path).ok();
        let same_file = |e: &Editor| {
            e.source.as_deref().is_some_and(|s| {
                let s = std::path::Path::new(s);
                s == path || (canonical.is_some() && std::fs::canonicalize(s).ok() == canonical)
            })
        };
        if let Some(idx) = self.editors.iter().position(same_file) {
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

    // --- editor keyboard actions ---------------------------------------------

    /// Ctrl+A: select the whole document.
    fn select_all(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        editor.select_all();
        state.sync_text_buffer(editor);
        state.update_gutter(editor);
        state.window.request_redraw();
    }

    // --- clipboard -----------------------------------------------------------

    /// The system clipboard, opened lazily. `None` (with a one-line note on
    /// stderr) when the platform clipboard is unavailable.
    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(err) => eprintln!("lighted: clipboard unavailable: {err}"),
            }
        }
        self.clipboard.as_mut()
    }

    /// Put `text` on the system clipboard. Returns false if that failed.
    fn set_clipboard(&mut self, text: String) -> bool {
        let Some(clipboard) = self.clipboard() else {
            return false;
        };
        match clipboard.set_text(text) {
            Ok(()) => true,
            Err(err) => {
                eprintln!("lighted: copy failed: {err}");
                false
            }
        }
    }

    /// Ctrl+C: copy the selection. (No selection: nothing happens.)
    fn copy_selection(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        if let Some(text) = self.editors[active].selected_text() {
            self.set_clipboard(text);
        }
    }

    /// Ctrl+X: cut the selection. The text is only removed once it is safely
    /// on the clipboard, so a clipboard failure never loses it.
    fn cut_selection(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        let Some(text) = self.editors[active].selected_text() else {
            return;
        };
        if !self.set_clipboard(text) {
            return;
        }
        self.editors[active].cut();
        self.sync_active_after_edit();
    }

    /// Ctrl+V: paste clipboard text at the cursor, replacing any selection.
    fn paste_clipboard(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        // An empty or non-text clipboard is an error in arboard; either way
        // there is nothing to paste.
        let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.editors[active].paste(&text);
        self.sync_active_after_edit();
    }

    // --- find in file (Phase 5c) ---------------------------------------------

    /// Ctrl+F / Ctrl+H: open (or re-focus) the find bar, with a replace
    /// field for Ctrl+H. A single-line selection becomes the query, like
    /// VSCode.
    fn open_find(&mut self, with_replace: bool) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        let seed = editor.selected_text().filter(|t| !t.contains('\n'));
        let find = state.find.get_or_insert(FindState {
            query: String::new(),
            matches: Vec::new(),
            focused: true,
            replace: None,
            in_replace: false,
        });
        find.focused = true;
        find.in_replace = false;
        if with_replace && find.replace.is_none() {
            find.replace = Some(String::new());
        }
        if let Some(seed) = seed {
            find.query = seed;
        }
        state.sidebar_focused = false;
        state.find_refresh(editor);
        state.find_jump(editor, FindJump::Here);
        state.window.request_redraw();
    }

    /// Keys for the find bar. Returns true when the key was consumed.
    /// While the bar is focused it takes all typing; F3 / Shift+F3 and
    /// Escape work whenever the bar is open.
    fn find_key(&mut self, key_code: KeyCode, text: Option<&str>, shift: bool) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        let Some(find) = state.find.as_mut() else {
            return false;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        let step = if shift { FindJump::Prev } else { FindJump::Next };
        match key_code {
            KeyCode::Escape => state.find = None,
            KeyCode::F3 => state.find_jump(editor, step),
            _ if !find.focused => return false,
            KeyCode::Enter | KeyCode::NumpadEnter if find.in_replace => {
                self.replace_current();
                return true;
            }
            KeyCode::Enter | KeyCode::NumpadEnter => state.find_jump(editor, step),
            // Tab moves between the query and the replace field.
            KeyCode::Tab if find.replace.is_some() => find.in_replace = !find.in_replace,
            KeyCode::Backspace if find.in_replace => {
                if let Some(r) = find.replace.as_mut() {
                    r.pop();
                }
            }
            KeyCode::Backspace => {
                find.query.pop();
                state.find_refresh(editor);
                state.find_jump(editor, FindJump::Here);
            }
            // Other named keys (arrows, Delete, Tab, …) do nothing here; on
            // X11 some of them carry junk `text`, so they must not be typed.
            KeyCode::Delete
            | KeyCode::Tab
            | KeyCode::ArrowLeft
            | KeyCode::ArrowRight
            | KeyCode::ArrowUp
            | KeyCode::ArrowDown
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown => {}
            _ => {
                if let Some(t) = text.filter(|t| !t.chars().any(char::is_control)) {
                    match find.replace.as_mut().filter(|_| find.in_replace) {
                        Some(r) => r.push_str(t),
                        None => {
                            find.query.push_str(t);
                            state.find_refresh(editor);
                            state.find_jump(editor, FindJump::Here);
                        }
                    }
                }
            }
        }
        state.window.request_redraw();
        true
    }

    /// Enter in the replace field: if the selection is a match, replace it;
    /// either way move on to the next match (so the first Enter on a fresh
    /// search just selects, like VSCode).
    fn replace_current(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        let Some(find) = state.find.as_ref() else {
            return;
        };
        let Some(replacement) = find.replace.clone() else {
            return;
        };
        let (from, to) = (
            editor.anchor.min(editor.cursor),
            editor.anchor.max(editor.cursor),
        );
        let current = find.matches.iter().copied().find(|m| {
            (m.line, m.start, m.line, m.end) == (from.line, from.index, to.line, to.index)
        });
        match current {
            Some(m) => {
                editor.replace_range(m.line, m.start, m.end, &replacement);
                // Re-syncs the text (which also recomputes the matches) and
                // tells the language server.
                self.sync_active_after_edit();
                // The cursor now sits after the replacement, so searching
                // from it can't re-match inside the new text.
                if let Some(state) = self.window_state.as_mut() {
                    state.find_jump(&mut self.editors[active], FindJump::Here);
                    state.window.request_redraw();
                }
            }
            None => {
                state.find_jump(editor, FindJump::Next);
                state.window.request_redraw();
            }
        }
    }

    /// Ctrl+Enter in the find bar: replace every match, as one undo step.
    fn replace_all(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let Some(find) = state.find.as_ref() else {
            return;
        };
        let Some(replacement) = find.replace.clone() else {
            return;
        };
        let ranges: Vec<_> = find.matches.iter().map(|m| (m.line, m.start, m.end)).collect();
        let n = self.editors[active].replace_all(&ranges, &replacement);
        if n == 0 {
            return;
        }
        self.sync_active_after_edit();
        self.notify(format!("Replaced {n} occurrence{}", if n == 1 { "" } else { "s" }));
    }

    /// Ctrl+V while the find bar is focused: paste (the first line of) the
    /// clipboard into the active field.
    fn paste_into_find(&mut self) {
        let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) else {
            return;
        };
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        if let Some(find) = state.find.as_mut() {
            let line = text.lines().next().unwrap_or("");
            match find.replace.as_mut().filter(|_| find.in_replace) {
                Some(r) => r.push_str(line),
                None => find.query.push_str(line),
            }
        }
        state.find_refresh(editor);
        state.find_jump(editor, FindJump::Here);
        state.window.request_redraw();
    }

    /// Ctrl+Z: undo the last change in the active document.
    fn undo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        if !self.editors[active].undo() {
            return;
        }
        self.sync_active_after_undo_redo();
    }

    /// Ctrl+Shift+Z / Ctrl+Y: redo.
    fn redo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        if !self.editors[active].redo() {
            return;
        }
        self.sync_active_after_undo_redo();
    }

    /// Bookkeeping after undo/redo: the document text changed wholesale, so
    /// re-sync the shaped buffer, tabs, gutter, title and the language server.
    fn sync_active_after_undo_redo(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &self.editors[active];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_gutter(editor);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
    }

    /// Ctrl+Backspace: delete the word left of the cursor (VSCode binding).
    fn delete_word_left(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let extend = state.modifiers.shift_key();
        let active = state.active;
        let cursor = self.editors[active].cursor;
        let (new_cursor, _) = match state.text_buffer.cursor_motion(
            &mut state.font_system,
            cursor,
            None,
            glyphon::cosmic_text::Motion::LeftWord,
        ) {
            Some(pair) => pair,
            None => return,
        };
        let editor = &mut self.editors[active];
        editor.delete_between(new_cursor, editor.cursor);
        editor.anchor = editor.cursor;
        self.sync_active_after_edit();
        let _ = extend; // extend unused: the deletion collapses anyway
    }

    /// Ctrl+Left / Ctrl+Right / Ctrl+Home / Ctrl+End: word and document
    /// motions. These need the shaped buffer, so they go through
    /// `cursor_motion` like the plain arrow keys — but with Shift held they
    /// extend the selection instead of collapsing it.
    fn layout_motion(&mut self, motion: glyphon::cosmic_text::Motion) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let extend = state.modifiers.shift_key();
        let active = state.active;
        let cursor = self.editors[active].cursor;
        let (new_cursor, _) =
            match state
                .text_buffer
                .cursor_motion(&mut state.font_system, cursor, None, motion)
            {
                Some(pair) => pair,
                None => return,
            };
        let editor = &mut self.editors[active];
        // Normalize affinity: cosmic-text's motions can return cursors with
        // Affinity::After at glyph boundaries; the editor state only cares
        // about (line, index), and mixing affinities would make the anchor
        // and cursor compare unequal at identical positions.
        editor.cursor = Cursor::new(new_cursor.line, new_cursor.index);
        if !extend {
            editor.anchor = editor.cursor;
        }
        self.sync_active_after_edit();
    }

    /// Post-edit bookkeeping shared by the keyboard editing actions: refresh
    /// the shaped buffer, gutter and the language server, and redraw.
    fn sync_active_after_edit(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &self.editors[active];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_gutter(editor);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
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
        // The unsaved-changes prompt is modal: it sees every key first.
        if self.prompt_key(&key_event) {
            return;
        }
        let PhysicalKey::Code(key_code) = key_event.physical_key else {
            return;
        };
        // Any key press dismisses a status-bar notice.
        if let Some(state) = self.window_state.as_mut()
            && state.notice.take().is_some()
        {
            state.window.request_redraw();
        }

        // Ctrl shortcuts (tab management; more arrive in later phases).
        // (Ctrl+Q is handled in `window_event`, which has the event loop
        // handle needed to exit.)
        let (ctrl, shift, alt) = self
            .window_state
            .as_ref()
            .map_or((false, false, false), |s| {
                (
                    s.modifiers.control_key(),
                    s.modifiers.shift_key(),
                    s.modifiers.alt_key(),
                )
            });
        let find_focused = self
            .window_state
            .as_ref()
            .and_then(|s| s.find.as_ref())
            .is_some_and(|f| f.focused);
        if ctrl {
            // Letter-based shortcuts use the *logical* key (the character the
            // keyboard layout produces), so they work on any layout: on a Swiss
            // keyboard, for example, the key labeled "Y" is in the US-QWERTY Z
            // position, and vice versa. Matching on physical keys would bind
            // the wrong actions there. Non-letter keys (arrows, Tab, Home/End,
            // Backspace) keep physical matching — they have no logical form.
            let letter = match &key_event.logical_key {
                winit::keyboard::Key::Character(c) => c.to_ascii_lowercase().chars().next(),
                _ => None,
            };
            match letter {
                Some('n') => self.new_tab(),
                Some('w') => self.close_tab(),
                Some('b') => self.toggle_sidebar(),
                Some('s') if shift => self.request_dialog(DialogKind::SaveAs),
                Some('s') => self.save_active(),
                Some('o') if shift => self.request_dialog(DialogKind::OpenFolder),
                Some('o') => self.request_dialog(DialogKind::OpenFile),
                Some('a') => self.select_all(),
                Some('c') => self.copy_selection(),
                Some('x') => self.cut_selection(),
                Some('v') if find_focused => self.paste_into_find(),
                Some('v') => self.paste_clipboard(),
                Some('f') => self.open_find(false),
                Some('h') => self.open_find(true),
                Some('q') => self.request_quit(),
                Some('z') if shift => self.redo_active(),
                Some('z') => self.undo_active(),
                Some('y') => self.redo_active(),
                _ => match key_code {
                    KeyCode::Enter | KeyCode::NumpadEnter if find_focused => self.replace_all(),
                    KeyCode::Backspace => self.delete_word_left(),
                    // Word / document motions need the text layout: they run
                    // through the shaped buffer, so they live in helpers below.
                    KeyCode::ArrowLeft => {
                        self.layout_motion(glyphon::cosmic_text::Motion::LeftWord)
                    }
                    KeyCode::ArrowRight => {
                        self.layout_motion(glyphon::cosmic_text::Motion::RightWord)
                    }
                    KeyCode::Home => self.layout_motion(glyphon::cosmic_text::Motion::BufferStart),
                    KeyCode::End => self.layout_motion(glyphon::cosmic_text::Motion::BufferEnd),
                    KeyCode::Tab => self.cycle_tab(if shift { -1 } else { 1 }),
                    _ => {}
                },
            }
            return;
        }

        // Escape closes an open menu before anything else sees the key.
        if key_code == KeyCode::Escape
            && self
                .window_state
                .as_ref()
                .is_some_and(|s| s.open_menu.is_some())
        {
            if let Some(state) = self.window_state.as_mut() {
                state.open_menu_at(None);
            }
            return;
        }

        // The find bar (when open) gets the next look at the key.
        if !alt && self.find_key(key_code, key_event.text.as_deref(), shift) {
            return;
        }

        // Sidebar navigation intercepts Up/Down/Enter while it's focused
        // (unless Alt is held: Alt+Up/Down moves the line instead).
        if !alt && self.sidebar_key(key_code) {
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

    fn on_click(&mut self, mx: f32, my: f32, clicks: u16) {
        // A click answers the unsaved-changes prompt with "cancel" and
        // dismisses any status-bar notice, then acts as a normal click.
        self.end_prompt();
        // 0. An open dropdown menu? Decide: item click, menu-bar click
        //    (toggle/switch), or dismiss.
        if self
            .window_state
            .as_ref()
            .is_some_and(|s| s.open_menu.is_some())
        {
            // Clicked a dropdown item?
            let clicked = self.window_state.as_ref().and_then(|s| {
                let mi = s.open_menu?;
                let (_, items) = s.dropdown_geometry();
                let row = items.iter().position(|(ix, iy, iw, ih)| {
                    mx >= *ix && mx < ix + iw && my >= *iy && my < iy + ih
                })?;
                Some((mi, row))
            });
            if let Some((mi, row)) = clicked {
                let action = MENUS[mi].items[row].1;
                if let Some(s) = self.window_state.as_mut() {
                    s.open_menu_at(None); // close the menu
                }
                self.run_menu_action(action);
                return;
            }
            // Menu-bar clicks fall through to the toggle/switch below; clicks
            // anywhere else dismiss the menu and are consumed.
            if my > MENU_BAR_HEIGHT {
                if let Some(s) = self.window_state.as_mut() {
                    s.open_menu_at(None);
                }
                return;
            }
        }

        // 1. Menu bar? Open (or toggle) the clicked title's dropdown.
        if my <= MENU_BAR_HEIGHT {
            if let Some(state) = self.window_state.as_mut() {
                let idx = state
                    .menu_hit_rects
                    .iter()
                    .find(|t| mx >= t.x && mx < t.x + t.w)
                    .map(|t| t.index);
                state.open_menu_at(idx); // None (no title hit) closes the menu
            }
            return;
        }

        // 2. Tab bar? (sits below the menu bar)
        if my <= TOP_BAR_HEIGHT {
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

        // 3. Sidebar (when open): a row click opens a file or enters a dir.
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

        // 4. Document area: position the cursor via cosmic-text hit-testing.
        //    Double-click selects the word; triple-click selects the line.
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_focused = false;
        // Clicking into the document hands typing back to it; the find bar
        // stays open (Ctrl+F re-focuses it, Esc closes it).
        if let Some(find) = state.find.as_mut() {
            find.focused = false;
        }
        let shift = state.modifiers.shift_key();
        // A single press starts a drag selection; it ends on button release.
        // (Double/triple clicks select a word/line and don't drag, so mouse
        // jitter can't shrink that selection.)
        state.selecting = clicks == 1;
        let (ox, oy) = state.text_origin();
        if let Some(hit) = state.text_buffer.hit(mx - ox, my - oy) {
            // Drop the hit's affinity: it must not leak into editor state.
            let cursor = Cursor::new(hit.line, hit.index);
            let editor = &mut self.editors[state.active];

            match clicks {
                2 => {
                    // Double-click: select the word under the cursor.
                    select_word(editor, cursor);
                }
                3 => {
                    // Triple-click: select the entire line.
                    editor.anchor = Cursor::new(cursor.line, 0);
                    let line_len = editor.lines()[cursor.line].len();
                    editor.cursor = Cursor::new(cursor.line, line_len);
                }
                _ => {
                    // Single click: position the cursor. Shift+click keeps
                    // the anchor, extending the selection to the click.
                    editor.cursor = cursor;
                    if !shift {
                        editor.anchor = cursor;
                    }
                }
            }

            state.sync_cursor(editor);
            // Keep the cursor in view after a click (only scrolls if needed).
            let cursor = Cursor::new(state.cursor_line, state.cursor_index);
            state
                .text_buffer
                .shape_until_cursor(&mut state.font_system, cursor, false);
        }
        state.window.request_redraw();
    }

    /// Run a menu action (shared by dropdown clicks and Ctrl+Q).
    fn run_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::NewTab => self.new_tab(),
            MenuAction::Save => self.save_active(),
            MenuAction::OpenFile => self.request_dialog(DialogKind::OpenFile),
            MenuAction::OpenFolder => self.request_dialog(DialogKind::OpenFolder),
            MenuAction::SaveAs => self.request_dialog(DialogKind::SaveAs),
            MenuAction::CloseTab => self.close_tab(),
            MenuAction::ToggleSidebar => self.toggle_sidebar(),
            MenuAction::Undo => self.undo_active(),
            MenuAction::Redo => self.redo_active(),
            MenuAction::Cut => self.cut_selection(),
            MenuAction::Copy => self.copy_selection(),
            MenuAction::Paste => self.paste_clipboard(),
            MenuAction::SelectAll => self.select_all(),
            MenuAction::Find => self.open_find(false),
            MenuAction::Replace => self.open_find(true),
            MenuAction::Quit => self.request_quit(),
        }
    }
}

/// Select the word under `pos` (double-click behavior). A "word" is a run of
/// alphanumeric characters or underscores; if `pos` isn't on a word, the
/// selection collapses to `pos`.
fn select_word(editor: &mut Editor, pos: Cursor) {
    let line = &editor.lines()[pos.line];
    let bytes = line.as_bytes();
    let is_word_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    if pos.index >= bytes.len() || !is_word_char(bytes[pos.index]) {
        // Not on a word: fall back to a collapsed cursor.
        editor.cursor = pos;
        editor.anchor = pos;
        return;
    }

    let mut start = pos.index;
    while start > 0 && is_word_char(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = pos.index + 1;
    while end < bytes.len() && is_word_char(bytes[end]) {
        end += 1;
    }

    editor.anchor = Cursor::new(pos.line, start);
    editor.cursor = Cursor::new(pos.line, end);
}

impl winit::application::ApplicationHandler for Application {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_state.is_some() {
            return;
        }

        let title = format!("lighted — {}", self.editors[0].title());
        let attributes = Window::default_attributes()
            .with_inner_size(LogicalSize::new(900.0, 620.0))
            // Below this the chrome (menu, tabs, sidebar, status bar) leaves
            // no usable document area.
            .with_min_inner_size(LogicalSize::new(480.0, 320.0))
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
        if let Some(root) = self.initial_root.take() {
            self.open_folder(root);
        }

        // Open the LSP for the initial document (if it's a supported file).
        self.ensure_lsp();
    }

    /// Custom event: sent by the LSP reader thread when server messages
    /// arrive, and by a file dialog's thread when it closes. Drain both.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        self.drain_dialogs();
        self.drain_lsp();
    }

    /// Runs after each batch of events: the one place the app exits, once
    /// `request_quit` (or the unsaved-changes prompt) has cleared it.
    /// (`destroy()` is deliberately skipped: the OS reclaims everything when
    /// the loop exits, and the GPU resources drop with `WindowState`.)
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.should_quit {
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            // The window's close button: same guard as File > Quit. The
            // actual exit happens in `about_to_wait`.
            WindowEvent::CloseRequested => self.request_quit(),

            WindowEvent::KeyboardInput { event, .. } => self.on_key(event),

            WindowEvent::ModifiersChanged(modifiers) => {
                if let Some(state) = self.window_state.as_mut() {
                    state.modifiers = modifiers.state();
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32, position.y as f32);
                let dragging = self
                    .window_state
                    .as_ref()
                    .is_some_and(|s| s.scrollbar_drag.is_some());
                if let Some(state) = self.window_state.as_mut() {
                    state.last_mouse = Some((x, y));
                    if dragging {
                        let n_lines = self.editors[state.active].lines().len();
                        state.scrollbar_drag_to(y, n_lines);
                        state.window.request_redraw();
                    } else if state.selecting {
                        let active = state.active;
                        state.drag_select_to(&mut self.editors[active], x, y);
                        state.window.request_redraw();
                    }
                }
            }

            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                if button == MouseButton::Left
                    && button_state == ElementState::Pressed
                    && let Some(state) = self.window_state.as_mut()
                    && let Some((x, y)) = state.last_mouse
                {
                    // The scrollbar column owns its presses: thumb drag or
                    // track jump instead of an editor click.
                    let n_lines = self.editors[state.active].lines().len();
                    if state.scrollbar_press(x, y, n_lines) {
                        state.window.request_redraw();
                    } else {
                        // winit 0.30 doesn't report click counts, so we track
                        // them: a press within 400 ms and ~5 px of the previous
                        // press counts as the next click in a sequence.
                        let now = std::time::Instant::now();
                        let consecutive = state.last_click.is_some_and(|(t, px, py)| {
                            now.duration_since(t).as_millis() < 400
                                && (x - px).abs() < 5.0
                                && (y - py).abs() < 5.0
                        });
                        state.last_click_count = if consecutive {
                            (state.last_click_count % 3) + 1
                        } else {
                            1
                        };
                        state.last_click = Some((now, x, y));
                        let clicks = state.last_click_count;
                        self.on_click(x, y, clicks);
                    }
                }
                // Releasing the left button ends a scrollbar drag.
                if button == MouseButton::Left
                    && button_state == ElementState::Released
                    && let Some(state) = self.window_state.as_mut()
                {
                    state.scrollbar_drag = None;
                    state.selecting = false;
                }
            }

            // Mouse wheel: scroll the document vertically. winit reports
            // `LineDelta` (mouse wheels, ~3 lines per notch) or `PixelDelta`
            // (trackpads, sub-line precision); positive y means "content moves
            // down" = scroll *up*, so we negate. Document scrolls only.
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(state) = self.window_state.as_mut() {
                    let d_lines = match delta {
                        MouseScrollDelta::LineDelta(_, y) => -y,
                        MouseScrollDelta::PixelDelta(pos) => {
                            // Convert pixels to lines via the editor line height.
                            let lh = state.line_height;
                            -(pos.y as f32) / lh
                        }
                    };
                    let n_lines = self.editors[state.active].lines().len();
                    state.scroll_by(d_lines, n_lines);
                    state.window.request_redraw();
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

    /// Main menu bar (Phase 4b): one shaped buffer per title + hit rects.
    menu_buffers: Vec<Buffer>,
    /// Screen-space rectangles of the menu titles (static; built once).
    menu_hit_rects: Vec<TabHit>,
    /// Index into `MENUS` of the currently open dropdown (if any).
    open_menu: Option<usize>,
    /// Shaped buffer of the open menu's dropdown items.
    dropdown_buffer: Buffer,
    /// Width of the open dropdown (widest item + padding).
    dropdown_width: f32,

    /// Fractional remainder of vertical scroll, in lines — accumulates small
    /// trackpad deltas until a whole line scrolls (Phase 4b).
    wheel_accum: f32,

    /// Scrollbar drag state: while `Some`, the left button is held on the
    /// scrollbar thumb; the value is the grab offset (px from the thumb's
    /// top edge), so the thumb doesn't jump to the cursor on pickup.
    scrollbar_drag: Option<f32>,

    /// Line numbers: a small text buffer holding one row per *visible* layout
    /// row (blank for wrapped continuation rows), rebuilt only when
    /// `line_number_key` — the visible rows + cursor line — changes.
    line_number_buffer: Buffer,
    line_number_key: (Vec<Option<usize>>, usize),
    /// Screen y offset (relative to the text origin) of the first row.
    line_number_top: f32,
    /// Digits the column currently reserves, and the resulting width in
    /// pixels (digits × monospace advance + `LINE_NUMBER_GAP`).
    line_number_digits: usize,
    line_number_width: f32,
    /// Advance width of one monospace digit at the editor font size.
    char_width: f32,

    /// The find bar, when open (Phase 5c).
    find: Option<FindState>,
    /// A one-line message shown in the status bar ahead of everything else:
    /// errors, confirmations, and the unsaved-changes prompt (Phase 5e).
    notice: Option<String>,

    /// True while the left button is held after a single press in the
    /// document: mouse motion then extends the selection (drag select).
    selecting: bool,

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

    /// Timestamp + position of the last left press, for click-count tracking
    /// (winit 0.30 doesn't report click counts itself).
    last_click: Option<(std::time::Instant, f32, f32)>,
    /// Current click count: 1 = single, 2 = double, 3 = triple.
    last_click_count: u16,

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
        // Color pipeline decision (Phase 4b): we use a *non-sRGB* surface
        // (`Bgra8Unorm`) plus glyphon's `ColorMode::Web` (no color conversion).
        // With an `*Srgb` surface the GPU applies the sRGB OETF to every
        // fragment write *and* to clear colors — but clear-color encoding is
        // driver-dependent (gfx-rs/wgpu#6259), so the background and the
        // shader-drawn chrome would disagree. On a non-sRGB surface everything
        // we write (clear color, rect pipeline, glyphon text) is interpreted
        // as already sRGB-encoded: plain theme colors, no conversion anywhere.
        let swapchain_format = wgpu::TextureFormat::Bgra8Unorm;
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
        let mut atlas =
            TextAtlas::with_color_mode(&device, &queue, &cache, swapchain_format, ColorMode::Web);
        let text_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);

        let mut text_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(editor.font_size, editor.line_height),
        );
        let phys_w = (physical.width as f64 * scale_factor) as f32;
        let phys_h = (physical.height as f64 * scale_factor) as f32;
        // Viewport height (minus chrome) so scroll clamping/shaping match the
        // visible document area — see `doc_viewport_height`.
        let viewport_h = (phys_h - TOP_BAR_HEIGHT - STATUS_BAR_HEIGHT).max(1.0);
        text_buffer.set_size(Some(phys_w), Some(viewport_h));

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

        // Line numbers: same metrics as the document so rows line up 1:1.
        let mut line_number_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(editor.font_size, editor.line_height),
        );
        line_number_buffer.set_size(None, None);
        // Measure one monospace digit; the column width derives from it.
        line_number_buffer.set_text("0", &base_attrs(theme), Shaping::Advanced, None);
        line_number_buffer.shape_until_scroll(&mut font_system, false);
        let char_width = line_number_buffer
            .layout_runs()
            .next()
            .map(|run| run.line_w)
            .filter(|w| *w > 0.0)
            .unwrap_or(editor.font_size * 0.6);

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

        // --- main menu bar (Phase 4b) ---------------------------------------
        // One shaped buffer per title; menus are static, so this is built once.
        let menu_metrics = Metrics::new(MENU_FONT, MENU_FONT * 1.5);
        let mut menu_buffers = Vec::new();
        let mut menu_widths = Vec::new();
        for menu in MENUS {
            let mut buf = Buffer::new(&mut font_system, menu_metrics);
            buf.set_size(None, None);
            buf.set_text(
                menu.title,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
            buf.shape_until_scroll(&mut font_system, false);
            let text_w = buf
                .cursor_position(&Cursor::new(0, menu.title.len()))
                .map(|(x, _)| x)
                .unwrap_or(0.0);
            menu_widths.push(text_w + MENU_PADDING_X * 2.0);
            menu_buffers.push(buf);
        }
        let mut menu_hit_rects = Vec::new();
        let mut mx = 0.0;
        for (i, w) in menu_widths.iter().enumerate() {
            menu_hit_rects.push(TabHit {
                index: i,
                x: mx,
                w: *w,
            });
            mx += w;
        }
        // Dropdown items are rebuilt when a menu opens (empty until then).
        let dropdown_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_ROW_HEIGHT));

        // --- rectangle pipeline (tab bar, selections, cursor) ------------------
        let (rect_pipeline, rect_bind_group, rect_uniform_buffer, rect_vertex_buffer) =
            create_rect_pipeline(&device, swapchain_format);

        // The sidebar starts open, rooted at the first document's directory
        // (or the working directory for untitled documents).
        let sidebar_root = editor
            .source
            .as_deref()
            .and_then(|p| std::path::Path::new(p).parent().map(|p| p.to_path_buf()))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));

        let mut state = Self {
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
            sidebar_open: true,
            sidebar_focused: false,
            sidebar_selected: 0,
            sidebar_root: Some(sidebar_root),
            sidebar_entries: Vec::new(),
            sidebar_buffer,
            tab_buffers: Vec::new(),
            tab_widths: Vec::new(),
            tab_hit_rects: Vec::new(),
            menu_buffers,
            menu_hit_rects,
            open_menu: None,
            dropdown_buffer,
            dropdown_width: 0.0,
            wheel_accum: 0.0,
            scrollbar_drag: None,
            line_number_buffer,
            line_number_key: (Vec::new(), usize::MAX),
            line_number_top: 0.0,
            line_number_digits: 0,
            line_number_width: 0.0,
            char_width,
            find: None,
            notice: None,
            selecting: false,
            cursor_line: editor.cursor.line,
            cursor_index: editor.cursor.index,
            anchor_line: editor.anchor.line,
            anchor_index: editor.anchor.index,
            modifiers: ModifiersState::empty(),
            last_mouse: None,
            last_click: None,
            last_click_count: 0,
            status_message: String::new(),
            status_buffer,
            gutter_lines: Vec::new(),
            rect_pipeline,
            rect_bind_group,
            rect_uniform_buffer,
            rect_vertex_buffer,
            window,
        };
        // Reserve the line-number column (this also re-flows the text to the
        // width that remains).
        state.update_line_number_width(editor.lines().len());
        state.reflow_text();
        // Populate the sidebar's entries + shaped buffer (open by default).
        state.rebuild_sidebar();
        state
    }

    /// Top-left corner of the document text area, in physical pixels.
    /// Shifted right when the sidebar is open; sits below the menu + tab bars.
    fn text_origin(&self) -> (f32, f32) {
        let sx = if self.sidebar_open {
            SIDEBAR_WIDTH
        } else {
            0.0
        };
        (
            sx + PADDING + self.line_number_width,
            TOP_BAR_HEIGHT + PADDING,
        )
    }

    // --- find in file (Phase 5c) ---------------------------------------------

    /// Recompute the matches for the current query against `editor`.
    fn find_refresh(&mut self, editor: &Editor) {
        if let Some(find) = self.find.as_mut() {
            find.matches = find::find_matches(editor.lines(), &find.query);
        }
    }

    /// Select a match (anchor at its start, cursor at its end) and scroll it
    /// into view. With no matches the selection is left alone.
    fn find_jump(&mut self, editor: &mut Editor, jump: FindJump) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        let from = editor.anchor.min(editor.cursor);
        let idx = match jump {
            FindJump::Here => find::next_match(&find.matches, from.line, from.index, true),
            // With a selection (normally the current match) step past its
            // start; with a bare cursor a match right at it still counts.
            FindJump::Next => find::next_match(
                &find.matches,
                from.line,
                from.index,
                !editor.has_selection(),
            ),
            FindJump::Prev => find::prev_match(&find.matches, from.line, from.index),
        };
        let Some(m) = idx.map(|i| find.matches[i]) else {
            return;
        };
        editor.anchor = Cursor::new(m.line, m.start);
        editor.cursor = Cursor::new(m.line, m.end);
        self.sync_cursor(editor);
        self.text_buffer
            .shape_until_cursor(&mut self.font_system, editor.cursor, false);
    }

    /// Highlight rectangles for the matches on visible lines.
    fn find_rects(&self) -> Vec<MenuRect> {
        let Some(find) = self.find.as_ref() else {
            return Vec::new();
        };
        // Only lines that are currently laid out can be positioned.
        let mut visible = self.text_buffer.layout_runs().map(|run| run.line_i);
        let Some(first) = visible.next() else {
            return Vec::new();
        };
        let last = visible.last().unwrap_or(first);
        let (ox, oy) = self.text_origin();
        let from = find.matches.partition_point(|m| m.line < first);
        let mut out = Vec::new();
        for m in find.matches[from..].iter().take_while(|m| m.line <= last) {
            let start = self.text_buffer.cursor_position(&Cursor::new(m.line, m.start));
            let end = self.text_buffer.cursor_position(&Cursor::new(m.line, m.end));
            let (Some((x0, y0)), Some((x1, y1))) = (start, end) else {
                continue;
            };
            // A match broken across two rows of a wrapped line is skipped
            // (the current match is still shown by the selection).
            if y0 == y1 && x1 > x0 {
                out.push((ox + x0, oy + y0, x1 - x0, self.line_height));
            }
        }
        out
    }

    /// The find bar's text, shown in the status bar while the bar is open.
    fn find_status(&self, editor: &Editor) -> Option<String> {
        let find = self.find.as_ref()?;
        let caret = |active: bool| if find.focused && active { "▏" } else { "" };
        let count = if find.query.is_empty() && find.replace.is_some() {
            "Tab: switch field · Enter: replace · Ctrl+Enter: replace all · Esc: close".to_string()
        } else if find.query.is_empty() {
            "Enter: next · Shift+Enter: previous · Esc: close".to_string()
        } else if find.matches.is_empty() {
            "no results".to_string()
        } else {
            let sel_start = editor.anchor.min(editor.cursor);
            let sel_end = editor.anchor.max(editor.cursor);
            let current = find.matches.iter().position(|m| {
                (m.line, m.start) == (sel_start.line, sel_start.index)
                    && (m.line, m.end) == (sel_end.line, sel_end.index)
            });
            match current {
                Some(i) => format!("{} of {}", i + 1, find.matches.len()),
                None => format!("{} results", find.matches.len()),
            }
        };
        let query_caret = caret(!find.in_replace);
        Some(match &find.replace {
            Some(r) => format!(
                "Find: {}{query_caret}    Replace: {r}{}    {count}",
                find.query,
                caret(find.in_replace)
            ),
            None => format!("Find: {}{query_caret}    {count}", find.query),
        })
    }

    // --- line numbers (Phase 5b) ---------------------------------------------

    /// Size the line-number column for a document of `n_lines` lines. When
    /// the digit count changes (9 → 10 → 100 … lines, or a tab switch) the
    /// text origin moves, so the document is re-flowed.
    fn update_line_number_width(&mut self, n_lines: usize) {
        let digits = n_lines.max(1).to_string().len().max(LINE_NUMBER_MIN_DIGITS);
        if digits == self.line_number_digits {
            return;
        }
        self.line_number_digits = digits;
        self.line_number_width = digits as f32 * self.char_width + LINE_NUMBER_GAP;
        self.line_number_key.1 = usize::MAX; // force a rebuild (padding changed)
        self.reflow_text();
    }

    /// Rebuild the line-number buffer to match the rows currently visible in
    /// the document buffer. Called every frame; does nothing unless the
    /// visible rows or the cursor line changed.
    fn update_line_numbers(&mut self) {
        // One entry per visible layout row: `Some(line)` on the first row of
        // a document line, `None` on the continuation rows of a wrapped line.
        let mut rows: Vec<Option<usize>> = Vec::new();
        let mut top = 0.0;
        for run in self.text_buffer.layout_runs() {
            if rows.is_empty() {
                top = run.line_top;
            }
            let first_row = run.glyphs.iter().map(|g| g.start).min().unwrap_or(0) == 0;
            rows.push(first_row.then_some(run.line_i));
        }
        self.line_number_top = top;
        if self.line_number_key.0 == rows && self.line_number_key.1 == self.cursor_line {
            return;
        }

        // Right-aligned numbers; the cursor's line is drawn in the full
        // foreground color, the rest dimmed toward the background.
        let digits = self.line_number_digits;
        let labels: Vec<String> = rows
            .iter()
            .map(|row| match row {
                Some(line) => format!("{:>digits$}\n", line + 1),
                None => "\n".to_string(),
            })
            .collect();
        let base = base_attrs(&self.theme);
        let (fg, bg) = (self.theme.foreground, self.theme.background);
        let mix = |a: u8, b: u8| ((a as f32) * 0.45 + (b as f32) * 0.55) as u8;
        let dim = base
            .clone()
            .color(Color::rgb(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2)));
        let spans = labels.iter().zip(&rows).map(|(label, row)| {
            let current = *row == Some(self.cursor_line);
            (label.as_str(), if current { base.clone() } else { dim.clone() })
        });
        self.line_number_buffer
            .set_rich_text(spans, &base, Shaping::Advanced, None);
        self.line_number_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.line_number_key = (rows, self.cursor_line);
    }

    /// Height of the visible document area: the window minus the top chrome
    /// (menu + tab bars) and the bottom status bar. Also the cosmic-text
    /// buffer's viewport height, which drives scroll clamping and shaping.
    fn doc_viewport_height(&self) -> f32 {
        (self.surface_config.height as f32 - TOP_BAR_HEIGHT - STATUS_BAR_HEIGHT).max(1.0)
    }

    /// Height available to the document *text*: the document area minus the
    /// padding above the first line. This is the cosmic-text buffer's
    /// height — the text starts `PADDING` below the top chrome, so using the
    /// full area height would let the last rows run under the status bar.
    fn text_viewport_height(&self) -> f32 {
        (self.doc_viewport_height() - PADDING).max(1.0)
    }

    /// Re-flow the document text for the current available size (window
    /// resize, sidebar toggle). Sizes are in physical pixels, matching the
    /// glyphon TextArea placement 1:1.
    fn reflow_text(&mut self) {
        let (ox, _) = self.text_origin();
        // Reserve the scrollbar column so text never flows underneath it.
        let w = (self.surface_config.width as f32 - ox - SCROLLBAR_WIDTH).max(1.0);
        let h = self.text_viewport_height();
        self.text_buffer.set_size(Some(w), Some(h));
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    // --- scrolling (Phase 4b) ------------------------------------------------

    /// Scroll the document vertically by `d_lines` logical lines (positive =
    /// toward the end of the document). Sub-line deltas accumulate in
    /// `wheel_accum` so trackpad scrolling is smooth; `n_lines` is the
    /// document's line count, used to clamp the scroll range.
    fn scroll_by(&mut self, d_lines: f32, n_lines: usize) {
        self.wheel_accum += d_lines;
        let whole = self.wheel_accum.trunc();
        self.wheel_accum -= whole;
        if whole == 0.0 {
            return; // not a full line yet — wait for more delta
        }
        let mut scroll = self.text_buffer.scroll();
        let visible = (self.text_viewport_height() / self.line_height) as i64;
        let max_line = (n_lines as i64 - visible).max(0);
        let new_line = (scroll.line as i64 + whole as i64).clamp(0, max_line);
        scroll.line = new_line as usize;
        scroll.vertical = 0.0; // wheel scrolling snaps to line boundaries
        self.text_buffer.set_scroll(scroll);
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// Drag selection: move the cursor to the text position under the mouse,
    /// leaving the anchor where the press put it. Dragging past the top or
    /// bottom edge of the document area scrolls one line per mouse move, so
    /// a selection can extend beyond what's visible.
    fn drag_select_to(&mut self, editor: &mut Editor, mx: f32, my: f32) {
        let (ox, oy) = self.text_origin();
        let top = TOP_BAR_HEIGHT;
        let bottom = TOP_BAR_HEIGHT + self.doc_viewport_height();
        if my < top {
            self.scroll_by(-1.0, editor.lines().len());
        } else if my >= bottom {
            self.scroll_by(1.0, editor.lines().len());
        }
        // Hit-test inside the visible text rows only: above the first row
        // cosmic-text would snap to the row's start, below the last it finds
        // nothing.
        let y = (my - oy).clamp(0.0, (bottom - oy - 1.0).max(0.0));
        let x = (mx - ox).max(0.0);
        editor.cursor = match self.text_buffer.hit(x, y) {
            // Drop the hit's affinity: it must not leak into editor state.
            Some(hit) => Cursor::new(hit.line, hit.index),
            // No row under the mouse: it is below the last line of a
            // document shorter than the viewport — select to the very end.
            None => {
                let last = editor.lines().len() - 1;
                Cursor::new(last, editor.lines()[last].len())
            }
        };
        self.sync_cursor(editor);
    }

    // --- scrollbar (Phase 4h) ------------------------------------------------

    /// Scrollbar geometry in absolute screen coordinates:
    /// (column x, track top, thumb top, thumb height), or `None` when the
    /// document fits the viewport and no scrollbar is needed.
    fn scrollbar_geometry(&self, n_lines: usize) -> Option<(f32, f32, f32, f32)> {
        let track_x = self.surface_config.width as f32 - SCROLLBAR_WIDTH;
        let track_y = TOP_BAR_HEIGHT;
        let track_h = self.doc_viewport_height();
        let scroll_line = self.text_buffer.scroll().line;
        let (thumb_y, thumb_h) = scrollbar_thumb(track_h, self.line_height, n_lines, scroll_line)?;
        Some((track_x, track_y, track_y + thumb_y, thumb_h))
    }

    /// Jump the document scroll to `line` at the top of the viewport
    /// (snapped to whole lines, like wheel scrolling). Used by the scrollbar.
    fn set_scroll_line(&mut self, line: usize) {
        let mut scroll = self.text_buffer.scroll();
        if scroll.line == line {
            return;
        }
        scroll.line = line;
        scroll.vertical = 0.0;
        self.text_buffer.set_scroll(scroll);
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// Left press inside the scrollbar column: on the thumb, begin a drag
    /// (recording where inside the thumb the grab happened, so it doesn't
    /// jump to the cursor); on the track, jump so the clicked spot lands at
    /// the same place in the viewport. Returns true when the press was
    /// consumed by the scrollbar.
    fn scrollbar_press(&mut self, x: f32, y: f32, n_lines: usize) -> bool {
        let Some((track_x, track_y, thumb_y, thumb_h)) = self.scrollbar_geometry(n_lines) else {
            return false; // no overflow — the column is just empty space
        };
        let track_h = self.doc_viewport_height();
        if x < track_x || y < track_y || y > track_y + track_h {
            return false;
        }
        if y >= thumb_y && y <= thumb_y + thumb_h {
            // Grabbed the thumb: remember the offset inside it.
            self.scrollbar_drag = Some(y - thumb_y);
        } else {
            // Track click: center the clicked position in the viewport.
            let rel = (y - track_y - thumb_h / 2.0).max(0.0);
            if let Some(line) = scroll_line_for_thumb_y(track_h, self.line_height, n_lines, rel) {
                self.set_scroll_line(line);
            }
        }
        true
    }

    /// While dragging: move the thumb so its top follows `y - grab_offset`.
    fn scrollbar_drag_to(&mut self, y: f32, n_lines: usize) {
        let Some(grab) = self.scrollbar_drag else {
            return;
        };
        let track_h = self.doc_viewport_height();
        let thumb_y = (y - grab - TOP_BAR_HEIGHT).clamp(0.0, track_h);
        if let Some(line) = scroll_line_for_thumb_y(track_h, self.line_height, n_lines, thumb_y) {
            self.set_scroll_line(line);
        }
    }

    // --- main menu (Phase 4b) ------------------------------------------------

    /// Open the dropdown for menu `idx`, or close the menu if `idx` is None
    /// or the same menu is already open. Rebuilds the dropdown's text buffer.
    fn open_menu_at(&mut self, idx: Option<usize>) {
        // Toggle: clicking the already-open title closes it.
        self.open_menu = match (self.open_menu, idx) {
            (Some(open), Some(want)) if open == want => None,
            (_, want) => want,
        };

        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
        );
        let mut max_w: f32 = 0.0;
        if let Some(mi) = self.open_menu {
            let labels: Vec<&str> = MENUS[mi].items.iter().map(|(l, _)| *l).collect();
            // Measure the widest item so the dropdown box fits its content.
            let base = Attrs::new().family(Family::Monospace);
            for label in &labels {
                let mut m = Buffer::new(
                    &mut self.font_system,
                    Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
                );
                m.set_size(None, None);
                m.set_text(label, &base, Shaping::Advanced, None);
                m.shape_until_scroll(&mut self.font_system, false);
                if let Some((w, _)) = m.cursor_position(&Cursor::new(0, label.len())) {
                    max_w = max_w.max(w);
                }
            }
            buf.set_size(None, None);
            buf.set_text(&labels.join("\n"), &base, Shaping::Advanced, None);
        }
        self.dropdown_width = if self.open_menu.is_some() {
            max_w + MENU_PADDING_X * 2.0
        } else {
            0.0
        };
        buf.shape_until_scroll(&mut self.font_system, false);
        self.dropdown_buffer = buf;
        self.window.request_redraw();
    }

    /// Screen-space geometry of the open dropdown: the box `(x, y, w, h)` and
    /// one full-width `(x, y, w, h)` rect per item (for hit-testing). Empty
    /// when no menu is open.
    fn dropdown_geometry(&self) -> (Option<MenuRect>, Vec<MenuRect>) {
        let Some(mi) = self.open_menu else {
            return (None, Vec::new());
        };
        let Some(title) = self.menu_hit_rects.get(mi).copied() else {
            return (None, Vec::new());
        };
        let n = MENUS[mi].items.len();
        let pad = 4.0;
        let box_rect = (
            title.x,
            MENU_BAR_HEIGHT,
            self.dropdown_width,
            n as f32 * MENU_ROW_HEIGHT + pad * 2.0,
        );
        let items = (0..n)
            .map(|i| {
                (
                    box_rect.0,
                    box_rect.1 + pad + i as f32 * MENU_ROW_HEIGHT,
                    box_rect.2,
                    MENU_ROW_HEIGHT,
                )
            })
            .collect();
        (Some(box_rect), items)
    }

    /// Which sidebar row (if any) is at screen y? Rows are SIDEBAR_LINE_HEIGHT
    /// tall, starting just below the top chrome (menu + tab bars).
    fn sidebar_row_at(&self, y: f32) -> Option<usize> {
        if !self.sidebar_open {
            return None;
        }
        let rel = y - TOP_BAR_HEIGHT - PADDING;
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
    ///
    /// Scrolling: `set_rich_text` resets the buffer's scroll to the top, so we
    /// save/restore it around the call — otherwise every keystroke would snap
    /// the view back to line 1. Afterwards we ask cosmic-text to keep the
    /// cursor in view (it only scrolls when the cursor is off-screen).
    fn sync_text_buffer(&mut self, editor: &Editor) {
        self.update_line_number_width(editor.lines().len());
        self.find_refresh(editor);
        let text = editor.text();
        let spans = self.highlighter.highlight(&text);
        let theme = self.theme.clone();
        let scroll = self.text_buffer.scroll();
        self.text_buffer.set_rich_text(
            rich_text(&text, spans, &theme),
            &base_attrs(&theme),
            Shaping::Advanced,
            None,
        );
        self.text_buffer.set_scroll(scroll);
        self.sync_cursor(editor);
        let cursor = Cursor::new(self.cursor_line, self.cursor_index);
        self.text_buffer
            .shape_until_cursor(&mut self.font_system, cursor, false);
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
            // The label already ends in " ×", so the tab is just the label
            // plus padding; the close hit zone (`CLOSE_ZONE`) is the tab's
            // right end, where that × is drawn.
            self.tab_widths.push(text_w + TAB_PADDING_X * 2.0);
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
        let alt = modifiers.alt_key();

        // Specific keys first: on X11 winit reports `text: Some(...)` even for
        // Backspace/Delete (raw keysym -> utf8 can yield a space or similar),
        // so the generic text arm must not shadow these.
        match key {
            KeyCode::Enter => {
                editor.insert_newline();
                return true;
            }
            KeyCode::Backspace => {
                editor.backspace();
                return true;
            }
            KeyCode::Delete => {
                editor.delete_forward();
                return true;
            }
            // Tab indents (or inserts whitespace to the next indent stop);
            // Shift+Tab outdents.
            KeyCode::Tab => {
                if extend {
                    return editor.outdent();
                }
                editor.indent();
                return true;
            }

            // VSCode-compatible editing shortcuts that don't need the buffer
            // for layout information (the word/doc motions below do).
            // Alt+Up/Down: move the current line (VSCode binding).
            KeyCode::ArrowUp if alt => {
                editor.move_line(-1);
                return true;
            }
            KeyCode::ArrowDown if alt => {
                editor.move_line(1);
                return true;
            }
            _ => {}
        }

        // Printable text -> insert it (replaces any selection, VSCode-style).
        if let Some(s) = text {
            editor.insert_text(&s);
            return true;
        }

        // Movement keys map to cosmic-text Motion via cursor_motion.
        match key {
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
        // Normalize affinity (see layout_motion): only (line, index) matter.
        editor.cursor = Cursor::new(new_cursor.line, new_cursor.index);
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
        self.update_line_numbers();
        let (origin_x, origin_y) = self.text_origin();
        // The document is clipped below the top chrome, so a line scrolled up
        // past the top never bleeds into the menu/tab bars. (The buffer also
        // culls at the viewport height, so the bottom is naturally bounded.)
        let doc_bounds = TextBounds {
            left: 0,
            top: origin_y as i32,
            right: self.surface_config.width as i32,
            // Stop at the status bar: a partially visible last row must not
            // draw over it.
            bottom: (self.surface_config.height as f32 - STATUS_BAR_HEIGHT) as i32,
        };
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
            bounds: doc_bounds,
            default_color: fg,
            custom_glyphs: &[],
        }];

        // Line numbers: left of the document, aligned row-for-row with it.
        areas.push(TextArea {
            buffer: &self.line_number_buffer,
            left: origin_x - self.line_number_width,
            top: origin_y + self.line_number_top,
            scale: 1.0,
            bounds: doc_bounds,
            default_color: fg,
            custom_glyphs: &[],
        });

        // Menu bar titles (one text area each, positioned by `menu_hit_rects`).
        let menu_top = (MENU_BAR_HEIGHT - MENU_FONT * 1.5) / 2.0;
        for (i, buf) in self.menu_buffers.iter().enumerate() {
            areas.push(TextArea {
                buffer: buf,
                left: self.menu_hit_rects[i].x + MENU_PADDING_X,
                top: menu_top,
                scale: 1.0,
                bounds,
                default_color: fg,
                custom_glyphs: &[],
            });
        }
        // Dropdown items are rendered in a *second* glyphon pass (see the
        // render pass below), on top of the dropdown's background rect; the
        // area itself is built there to keep borrows short.

        let label_top = MENU_BAR_HEIGHT + (TAB_BAR_HEIGHT - TAB_LABEL_FONT * 1.5) / 2.0;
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
        // top chrome, positioned to match `sidebar_row_at`'s hit-test math.
        if self.sidebar_open {
            areas.push(TextArea {
                buffer: &self.sidebar_buffer,
                left: PADDING,
                top: TOP_BAR_HEIGHT + PADDING,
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

        // Top chrome: menu bar + tab bar + separators. All derived from the
        // theme background so light themes get light chrome.
        let bg = self.theme.background;
        let chrome = shade(bg, 0.85);
        let tab_inactive = shade(bg, 1.1);
        let tab_active = shade(bg, 1.35);
        let separator = shade(bg, 1.6);

        // Menu bar background + bottom separator; highlight the open title.
        push_rect(&mut vertices, 0.0, 0.0, w, MENU_BAR_HEIGHT, chrome);
        push_rect(&mut vertices, 0.0, MENU_BAR_HEIGHT - 1.0, w, 1.0, separator);
        if let Some(mi) = self.open_menu
            && let Some(title) = self.menu_hit_rects.get(mi).copied()
        {
            push_rect(
                &mut vertices,
                title.x,
                0.0,
                title.w,
                MENU_BAR_HEIGHT,
                tab_active,
            );
        }

        // Tab bar (below the menu bar) + per-tab backgrounds + separator.
        push_rect(
            &mut vertices,
            0.0,
            MENU_BAR_HEIGHT,
            w,
            TAB_BAR_HEIGHT,
            chrome,
        );
        for hit in &self.tab_hit_rects {
            let color = if hit.index == self.active {
                tab_active
            } else {
                tab_inactive
            };
            push_rect(
                &mut vertices,
                hit.x,
                MENU_BAR_HEIGHT,
                hit.w,
                TAB_BAR_HEIGHT,
                color,
            );
        }
        push_rect(&mut vertices, 0.0, TOP_BAR_HEIGHT - 1.0, w, 1.0, separator);

        // Sidebar background + separator (when open).
        if self.sidebar_open {
            push_rect(
                &mut vertices,
                0.0,
                TOP_BAR_HEIGHT,
                SIDEBAR_WIDTH,
                self.surface_config.height as f32 - TOP_BAR_HEIGHT,
                chrome,
            );
            push_rect(
                &mut vertices,
                SIDEBAR_WIDTH - 1.0,
                TOP_BAR_HEIGHT,
                1.0,
                self.surface_config.height as f32 - TOP_BAR_HEIGHT,
                separator,
            );
            // Highlight the selected row while the sidebar is focused.
            if self.sidebar_focused && self.sidebar_selected < self.sidebar_entries.len() {
                let ry =
                    TOP_BAR_HEIGHT + PADDING + self.sidebar_selected as f32 * SIDEBAR_LINE_HEIGHT;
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

        // Find matches (Phase 5c): a translucent band behind every match.
        let mut find_color = rgba(self.theme.warning);
        find_color[3] = 0.35;
        for (rx, ry, rw, rh) in self.find_rects() {
            push_rect(&mut vertices, rx, ry, rw, rh, find_color);
        }

        // Git change gutter (Phase 3e): a small bar left of every line that
        // differs from HEAD, colored by the theme's "modified" color.
        // Positions come from the (scroll-aware) buffer so markers track
        // scrolled text; lines outside the viewport are skipped.
        let gutter_color = rgba(self.theme.modified);
        let doc_bottom = self.surface_config.height as f32 - STATUS_BAR_HEIGHT;
        for &line in &self.gutter_lines {
            let Some((_, line_top)) = self.text_buffer.cursor_position(&Cursor::new(line, 0))
            else {
                continue; // not shaped (culled by scroll) — skip
            };
            let y = origin_y + line_top + 2.0;
            if y + self.line_height < origin_y || y > doc_bottom {
                continue; // scrolled out of view
            }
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

        // Vertical scrollbar (Phase 4h): right edge of the document area,
        // drawn only when the document overflows the viewport. The thumb
        // brightens while hovered or dragged.
        if let Some((sb_x, _track_y, thumb_y, thumb_h)) =
            self.scrollbar_geometry(editor.lines().len())
        {
            let hovered = self.scrollbar_drag.is_some()
                || self
                    .last_mouse
                    .is_some_and(|(mx, my)| mx >= sb_x && my >= thumb_y && my <= thumb_y + thumb_h);
            let mut thumb = rgba(self.theme.foreground);
            thumb[3] = if hovered { 0.40 } else { 0.22 };
            // Inset the thumb so it reads as a handle, not a full-width bar.
            push_rect(
                &mut vertices,
                sb_x + 3.0,
                thumb_y,
                SCROLLBAR_WIDTH - 6.0,
                thumb_h,
                thumb,
            );
        }

        // Status bar background (bottom strip) + top border. Behind the text
        // range: the status message rides the glyphon pass on top of it.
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

        // Everything above is drawn *behind* the text; everything below is
        // drawn *in front of* it (and, for the dropdown, above the text but
        // below the dropdown's own item text).
        let behind_text = vertices.len();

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

        // Dropdown menu (when open): background box + border + hover highlight,
        // on top of the document text; its item text rides a second glyphon
        // pass after this range.
        if let (Some((bx, by, bw, bh)), items) = self.dropdown_geometry() {
            push_rect(&mut vertices, bx, by, bw, bh, chrome);
            push_rect(&mut vertices, bx, by, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by + bh - 1.0, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by, 1.0, bh, separator);
            push_rect(&mut vertices, bx + bw - 1.0, by, 1.0, bh, separator);
            if let Some((mx, my)) = self.last_mouse
                && let Some(i) = items.iter().position(|(ix, iy, iw, ih)| {
                    mx >= *ix && mx < ix + iw && my >= *iy && my < iy + ih
                })
            {
                let (ix, iy, iw, ih) = items[i];
                push_rect(&mut vertices, ix, iy, iw, ih, tab_active);
            }
        }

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

            // 1) Chrome, selections, gutter, diagnostics (behind the text).
            pass.draw(0..behind_text as u32, 0..1);

            // 2) The text: document + chrome labels + status message.
            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render text");

            // 3) Cursor + dropdown background (in front of the text). The
            //    glyphon render above swapped the pipeline/buffers, so they
            //    must be re-bound before drawing our own rects again.
            pass.set_pipeline(&self.rect_pipeline);
            pass.set_bind_group(0, &self.rect_bind_group, &[]);
            pass.set_vertex_buffer(0, self.rect_vertex_buffer.slice(..));
            pass.draw(behind_text as u32..vertices.len() as u32, 0..1);

            // 4) Dropdown item text, on top of the dropdown background.
            //    (prepare() rebuilds the glyph vertex list, so this second
            //    pass must follow the first render.)
            if let (Some((bx, by, _, _)), _) = self.dropdown_geometry() {
                let dropdown_areas = [TextArea {
                    buffer: &self.dropdown_buffer,
                    left: bx + MENU_PADDING_X,
                    top: by + 4.0,
                    scale: 1.0,
                    bounds,
                    default_color: fg,
                    custom_glyphs: &[],
                }];
                self.text_renderer
                    .prepare(
                        &self.device,
                        &self.queue,
                        &mut self.font_system,
                        &mut self.atlas,
                        &self.viewport,
                        dropdown_areas,
                        &mut self.swash_cache,
                    )
                    .expect("failed to prepare dropdown text");
                self.text_renderer
                    .render(&self.atlas, &self.viewport, &mut pass)
                    .expect("failed to render dropdown text");
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        // NOTE: no `atlas.trim()` here. Trim advances the atlas generation
        // counter, making this frame's glyphs eviction candidates while the
        // submitted commands may still be in flight on the GPU; a later frame
        // needing atlas space would then overwrite rects those draws sample
        // (solid black boxes over text). Atlas growth is bounded by the
        // glyph/color variants we actually use, so not trimming is safe here.
    }

    /// Compute selection highlight rectangles in screen space. Each entry is
    /// (x, y, w, h) in physical pixels. Returns empty if there is no selection.
    fn selection_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        // A collapsed cursor has no selection.
        if self.anchor_line == self.cursor_line && self.anchor_index == self.cursor_index {
            return Vec::new();
        }
        // Sort into (start, end) order: the selection may be "backwards"
        // (anchor after the head, e.g. shift+left from mid-line), and
        // `highlight()` expects start <= end.
        let (mut start_line, mut start_index) = (self.anchor_line, self.anchor_index);
        let (mut end_line, mut end_index) = (self.cursor_line, self.cursor_index);
        if (start_line, start_index) > (end_line, end_index) {
            std::mem::swap(&mut start_line, &mut end_line);
            std::mem::swap(&mut start_index, &mut end_index);
        }
        let start = Cursor::new(start_line, start_index);
        let end = Cursor::new(end_line, end_index);

        let (ox, oy) = self.text_origin();
        let mut rects = Vec::new();
        for run in self.text_buffer.layout_runs() {
            // `highlight()` has NO line-range filter of its own: for a run
            // whose line differs from both cursor lines, its per-glyph test
            // short-circuits to "selected" and reports the *whole line*.
            // It is only correct for runs inside [start.line, end.line],
            // so skip everything outside that range.
            if run.line_i < start.line || run.line_i > end.line {
                continue;
            }
            for (x_left, x_width) in run.highlight(start, end) {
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
                // `cursor_position` is scroll-aware; None means the line is
                // outside the scroll window (culled from shaping) — skip it
                // rather than draw the underline somewhere wrong.
                let Some((x0, y)) = self.text_buffer.cursor_position(&Cursor::new(line, sb)) else {
                    continue;
                };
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
        // The find bar takes over the status bar while it is open.
        let msg = self.notice.clone().or_else(|| self.find_status(editor)).unwrap_or_else(|| {
            editor
                .diagnostics
                .iter()
                .find(|d| d.start_line <= self.cursor_line && self.cursor_line <= d.end_line)
                .map(|d| d.message.lines().next().unwrap_or("").to_string())
                .unwrap_or_default()
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_hidden_when_document_fits() {
        // 100px viewport, 20px lines -> 5 visible lines; up to 5 fit.
        assert!(scrollbar_thumb(100.0, 20.0, 5, 0).is_none());
        assert!(scrollbar_thumb(100.0, 20.0, 1, 0).is_none());
    }

    #[test]
    fn scrollbar_thumb_proportions_and_range() {
        // 800px viewport, 20px lines -> 40 visible; 400 lines total.
        // Thumb = 800 * 40/400 = 80px; travel = 720; max_scroll = 360.
        let (y0, h) = scrollbar_thumb(800.0, 20.0, 400, 0).unwrap();
        assert_eq!(h, 80.0);
        assert_eq!(y0, 0.0);
        // Bottom of the document: thumb sits at the end of the track.
        let (y1, _) = scrollbar_thumb(800.0, 20.0, 400, 360).unwrap();
        assert_eq!(y1, 720.0);
        // Middle.
        let (ym, _) = scrollbar_thumb(800.0, 20.0, 400, 180).unwrap();
        assert_eq!(ym, 360.0);
        // A scroll line past the maximum is clamped.
        let (yc, _) = scrollbar_thumb(800.0, 20.0, 400, 9999).unwrap();
        assert_eq!(yc, 720.0);
    }

    #[test]
    fn scrollbar_thumb_has_minimum_height() {
        // Tiny visible fraction: the thumb never shrinks below the floor.
        let (_, h) = scrollbar_thumb(800.0, 20.0, 100_000, 0).unwrap();
        assert_eq!(h, SCROLLBAR_MIN_THUMB);
    }

    #[test]
    fn scrollbar_inverse_roundtrips() {
        // Dragging the thumb to any offset maps back to a scroll line, and
        // re-projecting that line lands on the same spot (within rounding).
        let (vh, lh, n) = (800.0, 20.0, 400usize);
        for &ty in &[0.0, 100.0, 360.0, 720.0] {
            let line = scroll_line_for_thumb_y(vh, lh, n, ty).unwrap();
            let (y2, _) = scrollbar_thumb(vh, lh, n, line).unwrap();
            assert!(
                (y2 - ty).abs() < 2.5,
                "roundtrip failed at {ty}: line {line} -> {y2}"
            );
        }
    }

    #[test]
    fn scrollbar_inverse_clamps_and_none_when_fits() {
        assert_eq!(scroll_line_for_thumb_y(800.0, 20.0, 400, -50.0), Some(0));
        assert_eq!(scroll_line_for_thumb_y(800.0, 20.0, 400, 5000.0), Some(360));
        assert!(scroll_line_for_thumb_y(800.0, 20.0, 5, 0.0).is_none());
    }
}
