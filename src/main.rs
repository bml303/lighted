//! lighted — a native, GPU-rendered editor in Rust.
//!
//! Module map:
//!
//! - `app` — the `Application`: owns the open documents and the window, and
//!   reacts to events (input routing, tabs, files, find/replace, the language
//!   server, the unsaved-changes guard).
//! - `view` — `WindowState`: GPU resources, shaped text buffers, layout and
//!   the per-frame render.
//! - `editor` — the document model: text, cursor, selection, undo, editing.
//! - `find`, `git`, `highlight`, `lsp`, `project`, `theme` — self-contained helpers
//!   (search matching, git CLI parsing, tree-sitter highlighting, the LSP
//!   client, Zed theme loading).
//!
//! Rendering pipeline (`view`):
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
//! tree-sitter and gives each line its colored spans, which become that
//! line's cosmic-text attributes — colors ride along with the normal shaping
//! pipeline, no extra passes.
//!
//! Edits are incremental end to end: the editor records every change, and
//! the shaped buffer, the syntax tree and the language server each apply
//! just those changes instead of starting over from the full text.

mod app;
mod command;
mod editor;
mod find;
mod git;
mod highlight;
mod language;
mod lsp;
mod markdown;
mod project;
mod snippet;
mod terminal;
mod theme;
mod view;

use app::Application;
use editor::Editor;
use theme::Theme;
use winit::event_loop::EventLoop;

fn main() {
    // `lighted <file>` opens the file; `lighted <folder>` opens the folder in
    // the file tree with an empty document; `lighted` alone opens what was
    // open when it was last quit.
    let path = std::env::args().nth(1).map(std::path::PathBuf::from);
    let initial_root = path.as_ref().filter(|p| p.is_dir()).cloned();
    let editor = match &initial_root {
        Some(_) => Editor::new_empty(),
        None => Editor::load(path.as_deref()),
    };

    // Phase 4a: Zed theme compatibility. Loads a Zed theme JSON from Zed's
    // extensions dir (or $LIGHTED_THEME), falling back to the built-in palette.
    let theme = Theme::load();
    eprintln!("lighted: theme '{}'", theme.name);

    let event_loop = EventLoop::new().expect("failed to create event loop");
    // The proxy lets background threads (the LSP reader, file dialogs) wake
    // the event loop (created here because in winit 0.30 only `EventLoop` —
    // not `ActiveEventLoop` — has `create_proxy`).
    let wakeup = event_loop.create_proxy();
    let mut app = Application::new(editor, theme, wakeup, initial_root, path.is_none());
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("lighted: {err:?}");
        std::process::exit(1);
    }
}
