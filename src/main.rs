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
//! - `mcp` — the MCP interface: a socket each instance answers on, and
//!   `lighted --mcp`, the server a coding agent starts.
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

// On Windows lighted is a windowed program: started from Explorer or the
// Start menu, no console window opens with it. (Started from a terminal,
// it still writes there: see `platform::attach_console`.) Not with the
// self-test, which is started from a terminal and tells it how it goes.
#![cfg_attr(
    all(windows, not(any(test, feature = "self-test"))),
    windows_subsystem = "windows"
)]

mod app;
mod backup;
mod cli;
mod command;
mod editor;
mod find;
mod git;
mod highlight;
mod json_format;
mod key;
mod language;
mod language_pack;
mod line_input;
mod linediff;
mod links;
mod lsp;
mod markdown;
mod mcp;
mod media;
mod pack_source;
mod platform;
mod project;
mod snippet;
#[cfg(test)]
mod stress;
mod terminal;
mod theme;
mod view;
mod web_servers;
mod writer;

use app::Application;
use editor::Editor;
use theme::Theme;
use winit::event_loop::EventLoop;

fn main() {
    platform::attach_console();
    // `lighted FILE...` opens the files; `lighted FOLDER` opens the folder
    // in the file tree, with its tabs as they were; `lighted` alone
    // offers the folders opened before.
    let (folder, mut files, new_window) = match cli::invocation() {
        cli::Invocation::Run { folder, files } => (folder, files, false),
        cli::Invocation::NewWindow => (None, Vec::new(), true),
        cli::Invocation::Help => {
            print!("{}", cli::HELP);
            return;
        }
        cli::Invocation::Version => {
            println!("{}", cli::VERSION);
            return;
        }
        cli::Invocation::Mcp => std::process::exit(mcp::bridge::run()),
        cli::Invocation::Context => std::process::exit(mcp::context::run()),
        #[cfg(feature = "self-test")]
        cli::Invocation::SelfTest => {
            platform::adopt_login_path();
            platform::exit(app::selftest::run(event_loop()));
        }
        cli::Invocation::Mistake(what) => {
            eprintln!("lighted: {what}\nTry 'lighted --help'.");
            std::process::exit(2);
        }
    };
    // A folder is open in one window only: if another lighted has it, that
    // window comes to the front, and this one is not made. Files named
    // with the folder are shown there. (With files named, the folder
    // was opened a second time: two windows writing its session and
    // keeping its unsaved changes.)
    if let Some(folder) = &folder
        && let Some(open) = mcp::bridge::instance_with_folder(folder)
        && mcp::bridge::bring_forward(&open)
    {
        println!(
            "lighted: {} is open in another window (pid {}), brought to the front.",
            open.root.as_deref().unwrap_or(folder).display(),
            open.pid
        );
        for file in &files {
            if !mcp::bridge::show_file(&open, file) {
                eprintln!("lighted: {} could not be shown there", file.path.display());
            }
        }
        return;
    }
    // (Before any thread is started: it may change the environment.)
    platform::adopt_login_path();
    let restore_session = folder.is_none() && files.is_empty() && !new_window;
    // A file named from where lighted was started (`src/main.rs`) is
    // known by its whole path, as the files opened from the tree are:
    // by the other name, renaming or deleting it there did not find its
    // tab, whose next save made the old file again.
    for file in &mut files {
        if let Ok(whole) = std::path::absolute(&file.path) {
            file.path = whole;
        }
    }
    // (Before any file is opened: its language may be a pack's.)
    language_pack::load();
    // The first file is the document the window opens with; the others
    // follow once it is there.
    let first = (!files.is_empty()).then(|| files.remove(0));
    let editor = match &first {
        Some(file) => Editor::load(Some(&file.path)),
        None => Editor::new_empty(),
    };

    // The theme $LIGHTED_THEME names, else the built-in palette; the `theme`
    // setting replaces it once the settings are loaded.
    let theme = Theme::load();

    let event_loop = event_loop();
    // The proxy lets background threads (the LSP reader, file dialogs) wake
    // the event loop (created here because in winit 0.30 only `EventLoop` —
    // not `ActiveEventLoop` — has `create_proxy`).
    let proxy = event_loop.create_proxy();
    let wakeup = app::Wakeup::new(move || {
        // (Not when the loop is gone: the app is ending.)
        let _ = proxy.send_event(());
    });
    let mut app = Application::new(editor, theme, wakeup, folder, restore_session, new_window);
    app.open_at_start(first, files);
    // From here on the graphics driver is loaded, and lighted ends through
    // `platform::exit`, past the libraries' clean-up (see there).
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("lighted: {err}");
        platform::exit(1);
    }
    // (Could the window not be made, that has been said.)
    let code = if app.failed() { 1 } else { 0 };
    // Its own clean-up still runs: backups written, terminals ended.
    drop(app);
    platform::exit(code);
}

/// The event loop. On a Mac without winit's own menu: its Quit (Cmd+Q)
/// would end lighted at once, past the question about unsaved changes,
/// and its shortcuts would take keys before the keymap sees them.
/// Without a desktop to open a window on, lighted says so and ends.
fn event_loop() -> EventLoop<()> {
    let mut builder = EventLoop::with_user_event();
    #[cfg(target_os = "macos")]
    winit::platform::macos::EventLoopBuilderExtMacOS::with_default_menu(&mut builder, false);
    match builder.build() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!(
                "lighted: cannot open a window: {err}\n\
                 {}",
                if cfg!(target_os = "macos") {
                    "(It needs to be started in a logged-in desktop session.)"
                } else {
                    "(It needs a graphical session: Wayland or X11.)"
                }
            );
            std::process::exit(1);
        }
    }
}
