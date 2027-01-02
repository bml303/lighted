//! The application: owns every open document and the window, and reacts to
//! events. `Application`'s behavior is split across this module's files by
//! concern; this file holds the struct and the winit event-loop glue.

mod ask;
mod backups;
mod changes;
mod channel;
mod completion;
mod diff;
#[cfg(any(test, feature = "self-test"))]
mod drive;
mod edit;
mod file_ops;
mod files;
mod format;
mod guard;
mod hints;
pub(crate) mod input;
mod into_tree;
pub(crate) mod keymap;
pub(crate) mod language;
mod links;
#[cfg(target_os = "macos")]
mod mac_drop;
#[cfg(target_os = "macos")]
mod mac_menu;
mod mcp;
mod navigate;
mod outline;
mod packs;
mod palette;
mod preview;
mod problems;
mod recent;
mod review;
mod run;
#[cfg(any(test, feature = "self-test"))]
mod scenarios;
mod scm;
mod search;
#[cfg(feature = "self-test")]
pub(crate) mod selftest;
mod session;
mod settings;
mod snippets;
mod symbols;
mod tabs;
mod tasks;
mod terminal;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(any(test, feature = "self-test"))]
mod toy_server;
mod watch;
#[cfg(target_os = "linux")]
mod wayland_drop;

use std::sync::Arc;

use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::Window;

use crate::command::Keymap;
use crate::editor::Editor;
use std::collections::{HashMap, HashSet};

use crate::lsp;
use crate::theme::Theme;
use crate::view::WindowState;
pub(crate) use crate::view::layout::TabDrag;

/// A native file dialog to show (Phase 5d).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum DialogKind {
    OpenFile,
    OpenFolder,
    SaveAs,
}

/// What a file dialog returned. Dialogs run on their own thread (so the
/// window keeps repainting while one is open) and report back through a
/// channel; `Cancelled` is sent too, to clear the "dialog open" flag.
pub(crate) enum DialogResult {
    OpenFiles(Vec<std::path::PathBuf>),
    OpenFolder(std::path::PathBuf),
    /// Save the editor with this `Editor::id` to the chosen path.
    SaveAs(u64, std::path::PathBuf),
    Cancelled,
}

/// Something that would throw away unsaved changes, held back until the
/// user answers the save / discard / cancel prompt in the status bar.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum PendingAction {
    /// Close the tab holding the editor with this `Editor::id`.
    CloseTab(u64),
    Quit,
    /// Switch the file tree to another folder (`Application::next_folder`),
    /// which closes its tabs (see `Application::open_folder`).
    OpenFolder,
}

/// The app: owns all documents (tabs) and the single window's GPU state.
pub(crate) struct Application {
    /// The active color scheme (Phase 4a: possibly a Zed theme JSON).
    theme: Theme,
    editors: Vec<Editor>,
    window_state: Option<WindowState>,

    /// The running language servers, by program name: one per kind of
    /// server, started when a document first needs it (see
    /// `app::language`).
    lsp_clients: HashMap<String, lsp::LspClient>,
    /// The servers being started, on threads (keys as in `lsp_clients`),
    /// and where they arrive (see `drain_lsp_started`).
    lsp_starting: HashSet<String>,
    lsp_started_tx: std::sync::mpsc::Sender<language::Started>,
    lsp_started_rx: std::sync::mpsc::Receiver<language::Started>,
    /// Servers that could not be started (not installed), with the
    /// documents (`Editor::id`) they were tried for: not tried again for
    /// those, but for a document opened later, and for all of them when
    /// the window comes back to the front (it may be installed now).
    lsp_unavailable: HashMap<&'static str, HashSet<u64>>,
    /// Why the servers that are installed and did not start failed, the
    /// last time they were tried ("exited at start: …"): what the status
    /// bar says in place of how to install them.
    lsp_start_errors: HashMap<&'static str, String>,
    /// The servers the settings name, by language (`None`: none is to
    /// run), in place of the usual ones (see `server_for`).
    servers: HashMap<&'static str, Option<crate::language::Server>>,
    /// When each of those last failed to start: for a while after that it
    /// is not tried again for documents opened (see `LSP_RETRY_AFTER`).
    lsp_failed_at: HashMap<&'static str, std::time::Instant>,
    /// The document the status bar last said the language server of is
    /// missing (`Editor::id`): said again when another becomes active.
    lsp_hint_doc: Option<u64>,
    /// The documents that are open in a server, by `Editor::id` (see
    /// `app::language`).
    lsp_open: HashMap<u64, language::OpenDocument>,
    /// The active document's server and URI, if it is open in one.
    lsp_server: Option<String>,
    lsp_uri: Option<String>,
    /// What the servers have to say about each file, open or not, by
    /// URI (see `app::problems`). Files with nothing wrong are left out.
    problems: HashMap<String, Vec<lsp::Diagnostic>>,
    /// The settings file's tabs as last checked (see
    /// `check_settings_documents`): each one's revision and the URI its
    /// problems are listed under.
    settings_checked: HashMap<u64, (u64, String)>,
    /// Whether a theme of each name asked for in the settings is there.
    themes_found: HashMap<String, bool>,
    /// Highlighters for the code blocks of Markdown previews, by the file
    /// name standing for their language.
    preview_highlighters: HashMap<String, crate::highlight::Highlighter>,
    /// The terminals of the panel, one per tab, and which one shows.
    terminals: Vec<crate::terminal::Terminal>,
    active_terminal: usize,
    /// A tab pressed with the left mouse button, waiting to be dropped in
    /// a new position (see `app::tabs`).
    tab_drag: Option<TabDrag>,
    /// The completion request that is waiting for its answer, if any.
    completion_pending: Option<completion::PendingCompletion>,
    /// The hover and definition requests waiting for their answers, when
    /// the mouse will have rested long enough to ask for a hover, and the
    /// places "go back" returns to (see `app::navigate`).
    hover_pending: Option<navigate::Pending>,
    definition_pending: Option<navigate::Pending>,
    /// The same for where a symbol is used, renaming it and the signature
    /// of the call being typed (see `app::symbols`); what a rename that
    /// is waiting for its new name is about (a document, the revision of
    /// its text and the position); and whether the key being handled
    /// asked for a signature.
    references_pending: Option<navigate::Pending>,
    rename_pending: Option<navigate::Pending>,
    /// The request for what can be done at the cursor, and the actions
    /// offered (for a revision of the active document's text) while the
    /// user picks one.
    actions_pending: Option<navigate::Pending>,
    actions: Option<(u64, String, Vec<lsp::CodeAction>)>,
    /// The request for a file's or the project's symbols that is waiting
    /// for its answer (see `app::outline`).
    symbols_pending: Option<outline::PendingSymbols>,
    signature_pending: Option<navigate::Pending>,
    /// The questions about inlay hints that are waiting for their
    /// answers, by `Editor::id` (see `app::hints`).
    hints_pending: HashMap<u64, hints::PendingHints>,
    rename_at: Option<(u64, u64, glyphon::Cursor)>,
    signature_asked: bool,
    /// The input method has just committed text, and no key was pressed
    /// since (see `Application::on_key`).
    ime_committed: bool,
    /// Expand Selection's way back: the selections it grew from, and in
    /// which document (`Editor::id`) to what it grew last (see `app::edit`).
    expanded: Vec<(glyphon::Cursor, glyphon::Cursor)>,
    expanded_to: Option<(u64, glyphon::Cursor, glyphon::Cursor)>,
    hover_due: Option<std::time::Instant>,
    places: Vec<(std::path::PathBuf, glyphon::Cursor)>,
    /// Watches the open files' directories for changes by other programs
    /// (see `app::watch`). `None` if the platform offers no notification.
    watcher: Option<watch::FileWatcher>,
    /// Wake-up handle so the LSP reader thread can trigger redraws when
    /// diagnostics arrive asynchronously.
    lsp_wakeup: Option<Wakeup>,
    /// How language servers are started. `None`: they are not, in a
    /// scenario (see `app::drive`) that has not asked for its own.
    start_server: Option<language::StartServer>,
    /// The socket coding agents reach this instance on (see `crate::mcp`),
    /// and the language-server requests made for them that wait for their
    /// answers (see `app::mcp`).
    mcp: Option<crate::mcp::socket::Listener>,
    /// MCP socket requests cancelled before the event loop reached them,
    /// with a short expiry to cover request/cancellation thread races.
    mcp_cancelled: HashMap<String, std::time::Instant>,
    /// The Mac's menu bar (see `app::mac_menu`), and what was chosen in
    /// it.
    #[cfg(target_os = "macos")]
    mac_menu: Option<muda::Menu>,
    #[cfg(target_os = "macos")]
    menu_events: Option<std::sync::mpsc::Receiver<(muda::MenuId, bool)>>,
    mcp_pending: Vec<mcp::Pending>,
    /// Changes agents have proposed (see `app::review`), questions they
    /// asked (see `app::ask`), the calls waiting for a decision or an
    /// answer, and the last id given to a proposal or a question.
    proposals: Vec<review::Proposal>,
    questions: Vec<ask::Question>,
    /// Commands agents asked to run in the terminal (see `app::run`), and
    /// whether the user allowed all of them.
    runs: Vec<run::Run>,
    runs_allowed: bool,
    /// Messages for agents (see `app::channel`), the last one's number,
    /// and the bridges waiting for the next.
    messages: Vec<channel::Message>,
    next_message: u64,
    listeners: Vec<channel::Listener>,
    waiters: Vec<review::Waiter>,
    next_request: u64,
    /// The code actions a server offered an agent last (see
    /// `app::mcp::refactor`).
    mcp_actions: Option<mcp::refactor::OfferedActions>,
    /// While a server runs a code action's command for an agent: the
    /// server, and the changes it asked to make meanwhile, held for review.
    mcp_caught: Option<mcp::refactor::Caught>,

    /// System clipboard handle, created on first use and then kept alive:
    /// on X11/Wayland the *owner* serves the clipboard contents, so dropping
    /// the handle right after a copy would lose what was copied.
    clipboard: Option<edit::Clipboard>,
    /// In a scenario (see `app::drive`): what the file dialogs answer, in
    /// turn (`None`: Cancel). A scenario's app opens no dialog (see
    /// `request_dialog`); any other has `None` here.
    #[cfg(any(test, feature = "self-test"))]
    dialog_answers: Option<std::collections::VecDeque<Option<std::path::PathBuf>>>,
    /// In a scenario: the windows New Window would have started, by their
    /// arguments (see `new_window`).
    #[cfg(any(test, feature = "self-test"))]
    new_windows: Vec<Vec<std::ffi::OsString>>,
    /// In a scenario: the web addresses that would have been handed to
    /// the browser (see `open_url`); any other app has `None` here.
    #[cfg(any(test, feature = "self-test"))]
    opened_urls: Option<Vec<String>>,

    /// File dialogs (Phase 5d): results arrive on `dialog_rx` from the
    /// dialog's thread; `dialog_open` keeps a second dialog from stacking.
    dialog_tx: std::sync::mpsc::Sender<DialogResult>,
    dialog_rx: std::sync::mpsc::Receiver<DialogResult>,
    /// Folders chosen to open, once the other windows were asked (on a
    /// thread) whether one has it: the folder, and whether one does (see
    /// `open_folder_chosen`).
    folder_tx: std::sync::mpsc::Sender<(std::path::PathBuf, bool)>,
    folder_rx: std::sync::mpsc::Receiver<(std::path::PathBuf, bool)>,
    /// How a commit or a switch of branches went, which git does on a
    /// thread (see `git_aside`): what to say of it, or what went wrong.
    scm_tx: std::sync::mpsc::Sender<Result<String, String>>,
    scm_rx: std::sync::mpsc::Receiver<Result<String, String>>,
    /// One of them is running.
    scm_busy: bool,
    /// Language packs, listed or downloaded on a thread (see `app::packs`),
    /// and where they come from.
    pack_tx: std::sync::mpsc::Sender<packs::News>,
    pack_rx: std::sync::mpsc::Receiver<packs::News>,
    /// One of them is being downloaded.
    pack_busy: bool,
    pub(crate) pack_source: String,
    /// The project's files, listed or read on a thread for the palette
    /// (see `load_project`).
    project_tx: std::sync::mpsc::Sender<crate::project::Loaded>,
    project_rx: std::sync::mpsc::Receiver<crate::project::Loaded>,
    dialog_open: bool,
    /// A folder given on the command line: becomes the file tree's root.
    initial_root: Option<std::path::PathBuf>,
    /// Where to go in the document the window opens with, and the files
    /// to open after it — from the command line (see `open_at_start`).
    initial_place: Option<(usize, usize)>,
    initial_files: Vec<crate::cli::FileArg>,
    /// The window could not be made (see `failed`).
    failed: bool,
    /// Open what the window had last time (documents without a file),
    /// once the window is up, and offer the recent folders to open one
    /// with its tabs; and remember on quit what is open then (see
    /// `app::session`).
    restore_session: bool,
    /// Started by New Window: offer the recent folders as `restore_session`
    /// does, but open nothing of the last session (the window it is from
    /// may still have it open), and keep no session until a folder is
    /// opened.
    new_window: bool,
    keep_session: bool,
    /// When the session was last written, and what was.
    session_saved_at: std::time::Instant,
    session_written: String,
    /// The window's size before it was maximized, as far as known: what
    /// the session had.
    session_window: Option<(u32, u32)>,
    /// Whether the window has been shown: on Windows it is made hidden
    /// and shown after its first frame (see `resumed`).
    #[cfg_attr(not(windows), allow(dead_code))]
    window_shown: bool,
    /// The folder whose session this window keeps (absolute): the one
    /// last opened, by the list of recent folders, Open Folder or the
    /// command line. `None` until one is: the project of a file opened
    /// alone has no session written.
    session_folder: Option<std::path::PathBuf>,
    /// Unsaved changes kept safe (see `app::backups`).
    backups: backups::Backups,

    /// Unsaved-changes guard (Phase 5e): the action waiting for the user's
    /// answer to the prompt shown in the status bar.
    prompt: Option<PendingAction>,
    /// An action to finish once a Save As dialog succeeds — the user chose
    /// "save" in the prompt for a document that has no file yet.
    after_save_as: Option<PendingAction>,
    /// The settings in force (see `app::settings`).
    settings: settings::Settings,
    /// The folder a pending `PendingAction::OpenFolder` will open.
    next_folder: Option<std::path::PathBuf>,
    /// The user's snippets (see `app::snippets`).
    snippets: snippets::Snippets,
    /// Key bindings: which chord runs which command.
    keymap: Keymap,
    /// Set when the app should exit; acted on in `about_to_wait`, which has
    /// the event-loop handle.
    should_quit: bool,
    /// A terminal's output arrived since its screen was last shown, and
    /// when that was (see `app::terminal::terminal_frame`).
    terminal_stale: bool,
    terminal_shown_at: std::time::Instant,
    /// Hears of files dropped on the window under Wayland, and what it
    /// heard (see `app::wayland_drop`).
    #[cfg(target_os = "linux")]
    drop_listener: Option<wayland_drop::DropListener>,
    #[cfg(target_os = "linux")]
    drop_rx: Option<std::sync::mpsc::Receiver<wayland_drop::Dropped>>,
    /// The pictures dropped on the window that were not files before (see
    /// `app::mac_drop`).
    #[cfg(target_os = "macos")]
    drop_rx: Option<std::sync::mpsc::Receiver<mac_drop::Dropped>>,
    /// Files dropped on the file tree, and the folder of the tree each is
    /// copied into (see `app::into_tree`): all at once when the event
    /// batch is done, so a drop of many files asks about a taken name
    /// once.
    pending_drops: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    /// The pointer position sampled for the current batch of path-only
    /// drops, so every file from one winit batch uses the same destination.
    /// The outer `Option` says whether this batch has been sampled; the inner
    /// one is the answer, including a failed query.
    pending_drop_position: Option<Option<(f32, f32)>>,
}

/// Wakes the event loop from another thread: winit's proxy for it, or in
/// tests what stands in for the loop (see `testkit`).
#[derive(Clone)]
pub(crate) struct Wakeup(crate::view::picture::Wake);

impl Wakeup {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    /// Wake the loop. (Named as the proxy's, whose place it takes; it
    /// cannot fail, where the proxy's fails once the loop is gone.)
    pub(crate) fn send_event(&self, _event: ()) -> Result<(), ()> {
        (self.0)();
        Ok(())
    }
}

impl Application {
    /// Create the app with its first document. `wakeup` lets background
    /// threads (the LSP reader, file dialogs) wake the event loop;
    /// `initial_root` is a folder given on the command line;
    /// `restore_session` says to open what the window had last time and
    /// offer the recent folders (nothing was given on the command line);
    /// `new_window` that this is a window started by New Window.
    pub(crate) fn new(
        editor: Editor,
        theme: Theme,
        wakeup: Wakeup,
        initial_root: Option<std::path::PathBuf>,
        restore_session: bool,
        new_window: bool,
    ) -> Self {
        let (dialog_tx, dialog_rx) = std::sync::mpsc::channel();
        let (folder_tx, folder_rx) = std::sync::mpsc::channel();
        let (scm_tx, scm_rx) = std::sync::mpsc::channel();
        let (pack_tx, pack_rx) = std::sync::mpsc::channel();
        let (project_tx, project_rx) = std::sync::mpsc::channel();
        let (lsp_started_tx, lsp_started_rx) = std::sync::mpsc::channel();
        let watcher = {
            let proxy = wakeup.clone();
            watch::FileWatcher::new(move || {
                // Ignore send errors: the loop may be shutting down.
                let _ = proxy.send_event(());
            })
        };
        if watcher.is_none() {
            eprintln!("lighted: file watching unavailable; outside changes won't be noticed");
        }
        let mcp = {
            let proxy = wakeup.clone();
            crate::mcp::socket::Listener::start(move || {
                let _ = proxy.send_event(());
            })
        };
        let mcp = mcp
            .inspect_err(|why| eprintln!("lighted: coding agents cannot reach this window: {why}"))
            .ok();
        // (Not for a test's app: the handler is the process's.)
        #[cfg(target_os = "macos")]
        let menu_events = (!cfg!(test)).then(|| mac_menu::listen(wakeup.clone()));
        Self {
            theme,
            editors: vec![editor],
            window_state: None,
            lsp_clients: HashMap::new(),
            lsp_starting: HashSet::new(),
            lsp_started_tx,
            lsp_started_rx,
            lsp_unavailable: HashMap::new(),
            lsp_start_errors: HashMap::new(),
            servers: HashMap::new(),
            lsp_failed_at: HashMap::new(),
            lsp_hint_doc: None,
            lsp_open: HashMap::new(),
            lsp_server: None,
            lsp_uri: None,
            problems: HashMap::new(),
            settings_checked: HashMap::new(),
            themes_found: HashMap::new(),
            completion_pending: None,
            hover_pending: None,
            definition_pending: None,
            references_pending: None,
            rename_pending: None,
            actions_pending: None,
            actions: None,
            symbols_pending: None,
            signature_pending: None,
            hints_pending: HashMap::new(),
            rename_at: None,
            signature_asked: false,
            ime_committed: false,
            expanded: Vec::new(),
            expanded_to: None,
            hover_due: None,
            places: Vec::new(),
            terminals: Vec::new(),
            active_terminal: 0,
            tab_drag: None,
            preview_highlighters: HashMap::new(),
            watcher,
            lsp_wakeup: Some(wakeup),
            start_server: Some(crate::web_servers::start),
            mcp,
            mcp_cancelled: HashMap::new(),
            #[cfg(target_os = "macos")]
            mac_menu: None,
            #[cfg(target_os = "macos")]
            menu_events,
            mcp_pending: Vec::new(),
            proposals: Vec::new(),
            waiters: Vec::new(),
            questions: Vec::new(),
            runs: Vec::new(),
            runs_allowed: false,
            messages: Vec::new(),
            next_message: 0,
            listeners: Vec::new(),
            next_request: 0,
            mcp_actions: None,
            mcp_caught: None,
            clipboard: None,
            #[cfg(any(test, feature = "self-test"))]
            dialog_answers: None,
            #[cfg(any(test, feature = "self-test"))]
            new_windows: Vec::new(),
            #[cfg(any(test, feature = "self-test"))]
            opened_urls: None,
            dialog_tx,
            dialog_rx,
            folder_tx,
            folder_rx,
            scm_tx,
            scm_rx,
            scm_busy: false,
            pack_tx,
            pack_rx,
            pack_busy: false,
            pack_source: crate::pack_source::address(),
            project_tx,
            project_rx,
            dialog_open: false,
            // A run started to look at one file is no session to keep.
            keep_session: restore_session || initial_root.is_some(),
            session_saved_at: std::time::Instant::now(),
            session_written: String::new(),
            session_window: None,
            window_shown: false,
            session_folder: None,
            backups: backups::Backups::new(),
            restore_session,
            new_window,
            initial_root,
            initial_place: None,
            initial_files: Vec::new(),
            failed: false,
            prompt: None,
            after_save_as: None,
            next_folder: None,
            settings: settings::Settings::default(),
            snippets: snippets::Snippets::new(),
            // Replaced by the user's keymap once the window is up (see
            // `resumed`), where problems with the file can be shown.
            keymap: Keymap::default_keymap(),
            should_quit: false,
            terminal_stale: false,
            terminal_shown_at: std::time::Instant::now(),
            #[cfg(target_os = "linux")]
            drop_listener: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            drop_rx: None,
            pending_drops: Vec::new(),
            pending_drop_position: None,
        }
    }
}

/// The name the desktop knows the app by (a Wayland app id, an X11
/// class): that of its `.desktop` file.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) const APP_ID: &str = "io.github.bml303.lighted";

impl Application {
    /// Draw a frame. At the window's size as it is, should a resize have
    /// come before there was anything to resize (a window that opens
    /// maximized, on Windows): drawn at the old size, the frame would
    /// only fill part of it. On Windows, the first frame also shows the
    /// window (see `resumed`).
    pub(crate) fn draw(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        // Nothing to draw for while the window cannot be seen: drawing
        // would only keep the GPU busy (it is drawn when it shows again).
        if state.occluded {
            return;
        }
        let size = state.window.inner_size();
        let most = state.device.limits().max_texture_dimension_2d;
        let wanted = (
            crate::view::surface_side(size.width, most),
            crate::view::surface_side(size.height, most),
        );
        if wanted != (state.surface_config.width, state.surface_config.height) {
            resize_surface(state, size);
        }
        state.render(&self.editors);
        #[cfg(windows)]
        if !self.window_shown {
            self.window_shown = true;
            state.window.set_visible(true);
        }
    }

    /// What the command line asked to have open: `first` is the document
    /// the app was made with, `more` come after it.
    pub(crate) fn open_at_start(
        &mut self,
        first: Option<crate::cli::FileArg>,
        more: Vec<crate::cli::FileArg>,
    ) {
        self.initial_place =
            first.and_then(|file| file.line.map(|line| (line, file.column.unwrap_or(1))));
        self.initial_files = more;
    }

    /// Did the app end because it could not start?
    pub(crate) fn failed(&self) -> bool {
        self.failed
    }

    /// Put the cursor at `line` and `column` (1-based, the column in
    /// characters) of the active document.
    fn go_to_place(&mut self, line: usize, column: usize) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let lines = self.editors[state.active_doc()].lines();
        let line = (line - 1).min(lines.len() - 1);
        let text = &lines[line];
        let index = text
            .char_indices()
            .nth(column.saturating_sub(1))
            .map_or(text.len(), |(index, _)| index);
        self.select_in_active(line, index, index);
    }
}

impl winit::application::ApplicationHandler for Application {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_state.is_some() {
            return;
        }

        let title = format!("lighted — {}", self.editors[0].title());
        // As large as it was last time.
        let (size, maximized) = session::stored_window();
        self.session_window = size;
        let (width, height) = size.unwrap_or((900, 620));
        // (A settings.json of before 0.7.6 becomes settings.toml first.)
        let migrated = settings::migrate_json_settings();
        let custom_title_bar = settings::stored_settings().custom_title_bar;
        let attributes = Window::default_attributes()
            .with_inner_size(LogicalSize::new(width as f64, height as f64))
            .with_maximized(maximized)
            // On Windows, hidden until its first frame is drawn: shown
            // at once, it is black (white where it was before it was
            // maximized) until then, which on a first start, while the
            // system looks the program over, is long enough to see.
            .with_visible(!cfg!(windows))
            // Below this the chrome (menu, tabs, sidebar, status bar) leaves
            // no usable document area.
            .with_min_inner_size(LogicalSize::new(480.0, 320.0))
            // With a title bar of lighted's own, none of the system's
            // (but on a Mac, whose buttons stay: see below).
            .with_decorations(!custom_title_bar || cfg!(target_os = "macos"))
            .with_title(&title);
        // On a Mac, the content reaches up under a transparent title bar:
        // the window's buttons and its title over lighted's top strip. With
        // a title bar of lighted's own, the title is lighted's to draw, with
        // the menus beside the buttons.
        #[cfg(target_os = "macos")]
        let attributes = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attributes
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(custom_title_bar)
        };
        // On Windows a window without the system's title bar keeps the
        // system's shadow and rounded corners (which frame it, as the
        // drawn border does elsewhere).
        #[cfg(windows)]
        let attributes = {
            use winit::platform::windows::IconExtWindows;
            use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
            // The icon in lighted.exe (see build.rs), for the taskbar and
            // Alt+Tab, which ask the window.
            let icon = winit::window::Icon::from_resource(1, None).ok();
            attributes
                .with_undecorated_shadow(custom_title_bar)
                .with_corner_preference(CornerPreference::Round)
                .with_window_icon(icon)
        };
        // (So that the desktop knows whose window this is: its launcher
        // and its icon go by this name.)
        #[cfg(all(unix, not(target_os = "macos")))]
        let attributes = {
            use winit::platform::{wayland, x11};
            let attributes =
                wayland::WindowAttributesExtWayland::with_name(attributes, APP_ID, "lighted");
            x11::WindowAttributesExtX11::with_name(attributes, APP_ID, "lighted")
        };
        // Threads (git's for the file tree, the one drawing a PDF's pages)
        // wake the loop when they have something.
        let wake: Option<crate::view::picture::Wake> =
            self.lsp_wakeup.as_ref().map(|wakeup| wakeup.0.clone());
        crate::view::render::lose_device_later(wake.clone());
        let state = match event_loop.create_window(attributes) {
            Ok(window) => {
                let window = Arc::new(window);
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                self.listen_for_drops(&window);
                pollster::block_on(WindowState::new(
                    window,
                    event_loop,
                    &self.editors[0],
                    &self.theme,
                    self.initial_root.as_deref(),
                    wake,
                ))
            }
            Err(err) => Err(format!("cannot open a window: {err}")),
        };
        let state = match state {
            Ok(state) => state,
            Err(why) => {
                eprintln!("lighted: {why}");
                self.failed = true;
                event_loop.exit();
                return;
            }
        };
        self.start(state, &title, custom_title_bar, migrated);
    }

    /// Custom event: sent by the LSP reader thread when server messages
    /// arrive, by a file dialog's thread when it closes, and by the MCP
    /// socket when a request comes in.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        self.woken();
    }

    /// Runs after each batch of events: the one place the app exits, once
    /// `request_quit` (or the unsaved-changes prompt) has cleared it.
    /// (`destroy()` is deliberately skipped: the OS reclaims everything when
    /// the loop exits, and the GPU resources drop with `WindowState`.)
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.should_quit {
            self.finish_backups();
            event_loop.exit();
        }
        // (The event loop sleeps until something happens, or it is time
        // for something.)
        let wake = self.after_events();
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            // Not the presses winit makes up, on Windows and X11, for the
            // keys held when the window gets the focus back: they come
            // before Ctrl and Shift, so a Ctrl+Shift+N or a Ctrl+Shift+O
            // still held when the focus returns typed its letter.
            WindowEvent::KeyboardInput {
                is_synthetic: true, ..
            } => {}
            WindowEvent::KeyboardInput { event, .. } => self.on_key(event.into()),
            event => self.on_window_event(event),
        }
    }
}

/// What the event loop does, without it: tests drive the app with these
/// (see `testkit`), as the loop does with what the system says.
impl Application {
    /// The window is there, `state`: what the app had to open, it opens
    /// in it. (`migrated`: what moving the settings file over said.)
    pub(crate) fn start(
        &mut self,
        mut state: WindowState,
        title: &str,
        custom_title_bar: bool,
        migrated: Option<String>,
    ) {
        if custom_title_bar {
            state.use_title_bar();
            state.set_title_bar_text(title);
        }
        state.follow_theme();
        // On a Mac, accents typed with a dead key (^ then e is ê) are put
        // together by the system's input methods, which winit only asks
        // when they are allowed. (On Linux, winit puts them together
        // itself, and the keys arrive as typed text.)
        #[cfg(target_os = "macos")]
        state.window.set_ime_allowed(true);
        state.set_menu_labels(&self.keymap);
        state.set_palette_labels(&self.keymap);
        // (Not for a test's app: AppKit makes menus on the main thread
        // only, and a test runs on another.)
        #[cfg(target_os = "macos")]
        if !cfg!(test) {
            self.mac_menu = Some(mac_menu::install(&self.keymap));
        }
        state.rebuild_tabs(std::slice::from_ref(&self.editors[0]));
        state.window.request_redraw();
        self.window_state = Some(state);
        // The user's settings, and zoom and word wrap as they were last
        // time. The first document is laid out only then: a font or theme
        // of the settings would otherwise lay it out a second time, which
        // in a large file takes a second and twice the memory.
        self.load_settings(false);
        // (With what a lighted that stopped left unsaved in it.)
        self.restore_backup(0);
        if let Some(state) = self.window_state.as_mut() {
            state.first_view_pending = false;
            state.reset_view(0, &self.editors[0]);
        }
        self.sync_active_tab();
        if let Some(migrated) = migrated {
            self.notify(migrated);
        }
        // (The one session of before 0.11.2 becomes its folder's.)
        session::migrate_single_session();
        // (And the documents without a file it held until 0.12.10 become
        // backups of their own.)
        session::migrate_untitled();
        if let Some(root) = self.initial_root.take() {
            self.open_folder(root);
        }
        // Apply the user's keymap file (and report anything wrong with it).
        self.reload_keymap(false);
        self.reload_snippets(false);
        let restore = std::mem::take(&mut self.restore_session);
        if restore {
            self.restore_session();
        }
        let offer_folders = restore || std::mem::take(&mut self.new_window);
        // What the command line named: the place in the first file, then
        // the other files — and the first one is shown.
        let first = self.editors.first().map(|editor| editor.id);
        if let Some((line, column)) = self.initial_place.take() {
            self.go_to_place(line, column);
        }
        let files = std::mem::take(&mut self.initial_files);
        let more = !files.is_empty();
        for file in files {
            self.open_file(std::path::absolute(&file.path).unwrap_or(file.path));
            if let Some(line) = file.line {
                self.go_to_place(line, file.column.unwrap_or(1));
            }
        }
        // What lighteds that stopped without quitting left unsaved, and
        // what quitting kept for a window without a folder.
        let orphans_before = self.editors.len();
        self.restore_left(true);
        let more = more || self.editors.len() != orphans_before;
        if more && let Some(doc) = self.editors.iter().position(|e| Some(e.id) == first) {
            self.activate_doc(doc);
        }
        // Started with neither a folder nor a file: which folder?
        if offer_folders {
            self.offer_recent_folders();
        }
        self.stop_holding_restored();

        // Open the LSP for the initial document (if it's a supported file).
        self.ensure_lsp();
        // On Windows the window is shown with its first frame (see the
        // attributes above): drawn here, since a hidden window is never
        // asked to draw.
        #[cfg(windows)]
        self.draw();
    }

    /// Woken from another thread: by the LSP reader thread when server
    /// messages arrive, by a file dialog's thread when it closes, by the
    /// MCP socket when a request comes in. Drain them all.
    pub(crate) fn woken(&mut self) {
        if let Some(state) = self.window_state.as_mut() {
            state.lose_device_if_asked();
        }
        // PDF pages drawn by their thread.
        if let Some(state) = self.window_state.as_mut()
            && state.drain_pictures()
        {
            state.window.request_redraw();
        }
        // What git says of the file tree's folder (asked on a thread).
        if let Some(state) = self.window_state.as_mut()
            && state.drain_git()
        {
            state.window.request_redraw();
        }
        // Which lines git says are changed (asked on a thread).
        if let Some(state) = self.window_state.as_mut()
            && state.drain_gutter(&self.editors)
        {
            state.window.request_redraw();
        }
        self.drain_dialogs();
        self.drain_folders();
        self.drain_scm();
        self.drain_packs();
        self.drain_project();
        self.drain_lsp_started();
        self.drain_lsp();
        self.drain_watcher();
        self.drain_terminal();
        self.drain_mcp();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.drain_drops();
        #[cfg(target_os = "macos")]
        self.drain_menu();
    }

    /// After each batch of events: what they may have changed elsewhere.
    /// Returns when it is time to look again, if nothing happens before.
    pub(crate) fn after_events(&mut self) -> std::time::Instant {
        // Files dropped on the file tree, copied into it (see
        // `app::into_tree`).
        self.flush_dropped();
        // Tabs or the file tree's folder may have changed.
        self.sync_watches();
        // A language pack may have turned out not to work (at the start,
        // or with the first file that needs it). Not over a question.
        if self.prompt.is_none()
            && self.window_state.is_some()
            && let Some(problems) = crate::language_pack::take_problems()
        {
            self.notify(problems);
        }
        // (The event loop sleeps until something happens — or it is
        // time to write the session again.)
        let next_save = self.save_session_now_and_then();
        // Unsaved changes, kept safe a moment after they are made.
        let next_backup = self.back_up_now_and_then();
        // A document edited in one tab may be showing in another.
        if let Some(state) = self.window_state.as_mut() {
            state.sync_background_views(&self.editors);
        }
        // The terminal panel may have changed size.
        self.sync_terminal_size();
        // The settings file may have been opened or edited.
        self.check_settings_documents();
        // A previewed document may have been edited, and so may a file a
        // change is proposed for.
        self.sync_previews();
        self.sync_review_tabs();
        // Proposals may have been decided or closed, and an agent waiting
        // for a decision may have waited long enough.
        let next_answer = self.sync_proposals();
        self.sync_questions();
        // An agent's command may have finished (output stopped after its
        // end marker: see `Terminal::run_settles_at`).
        let next_run = self.sync_runs();
        // Another document may be active, whose server is missing.
        self.hint_missing_server();
        let review = self
            .proposal_status_line()
            .or_else(|| self.changes_status_line());
        let question = self.question_status_line();
        if let Some(state) = self.window_state.as_mut()
            && (state.review_status != review || state.question_status != question)
        {
            state.review_status = review;
            state.question_status = question;
            state.window.request_redraw();
        }
        // The mouse may have rested on a symbol for long enough.
        let next_listener = self.sync_channel();
        // A terminal's output is shown a frame at a time.
        let next_frame = self.terminal_frame();
        let wake = [
            Some(next_backup),
            next_answer,
            next_listener,
            next_run,
            next_frame,
        ]
        .into_iter()
        .flatten()
        .fold(next_save, std::time::Instant::min);
        self.hover_timer(wake)
    }

    /// What the window says, but its keys (see `on_key`).
    pub(crate) fn on_window_event(&mut self, event: WindowEvent) {
        match event {
            // The window's close button: same guard as File > Quit. The
            // actual exit happens in `about_to_wait`.
            WindowEvent::CloseRequested => self.request_quit(),
            // An accent and its letter, or what an input method composed.
            // Back in front, perhaps after installing a language server:
            // the missing ones are tried again.
            WindowEvent::Occluded(occluded) => {
                let Some(state) = self.window_state.as_mut() else {
                    return;
                };
                state.occluded = occluded;
                if !occluded {
                    if self.terminal_stale {
                        self.refresh_terminal();
                    }
                    if let Some(state) = self.window_state.as_ref() {
                        state.window.request_redraw();
                    }
                }
            }
            WindowEvent::Focused(true) => {
                self.lsp_unavailable.clear();
                self.lsp_failed_at.clear();
            }
            // A file dragged in from the file manager (one event a file).
            WindowEvent::DroppedFile(path) => self.file_dropped(path),
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => self.ime_commit(&text),
            // An accent waiting for its letter (empty: no longer).
            WindowEvent::Ime(winit::event::Ime::Preedit(text, _)) => {
                if self.prompt.is_none()
                    && let Some(state) = self.window_state.as_mut()
                {
                    state.set_preedit(text);
                }
            }
            WindowEvent::Ime(winit::event::Ime::Disabled) => {
                if let Some(state) = self.window_state.as_mut() {
                    state.set_preedit(String::new());
                }
            }

            WindowEvent::ModifiersChanged(modifiers) => {
                if let Some(state) = self.window_state.as_mut() {
                    state.modifiers = modifiers.state();
                }
                // (The key that follows links may be held now, or let go.)
                self.update_terminal_link();
            }

            WindowEvent::CursorMoved { position, .. } => {
                // Everything works in logical pixels (see `scale`).
                let scale = self.window_state.as_ref().map_or(1.0, |s| s.scale());
                let (x, y) = (position.x as f32 / scale, position.y as f32 / scale);
                let dragging = self
                    .window_state
                    .as_ref()
                    .is_some_and(|s| s.scrollbar_drag.is_some());
                if let Some(state) = self.window_state.as_mut() {
                    state.last_mouse = Some((x, y));
                    state.terminal.mouse_away = false;
                    // Menu hover highlight (and switching between open
                    // menus), and the window button under the mouse.
                    let window_button = state.update_window_button_hover(x, y);
                    if state.update_menu_hover(x, y) || window_button {
                        state.window.request_redraw();
                    }
                    // In the palette, the row under the mouse is selected.
                    if let Some(row) = state.palette_row_at(x, y) {
                        state.palette_select_row(row);
                    }
                    // Dragging the sidebar's edge resizes it; hovering over
                    // the edge shows that it can be dragged.
                    if state.sidebar_resizing {
                        state.set_sidebar_width(x);
                    }
                    // The same for the terminal panel's top edge.
                    if state.terminal.resizing {
                        state.set_terminal_top(y);
                    }
                    // And for a divider between two document panes.
                    if let Some(pane) = state.pane_resizing {
                        state.resize_pane(pane, x);
                    }
                    let on_edge = state.sidebar_resizing || state.on_sidebar_edge(x, y);
                    let on_terminal_edge = state.terminal.resizing || state.on_terminal_edge(x, y);
                    let on_pane_edge =
                        state.pane_resizing.is_some() || state.pane_resize_edge(x, y).is_some();
                    let resize = (!state.sidebar_resizing
                        && !state.terminal.resizing
                        && state.pane_resizing.is_none())
                    .then(|| state.resize_edge(x, y))
                    .flatten();
                    state.window.set_cursor(if let Some(direction) = resize {
                        crate::view::titlebar::resize_cursor(direction)
                    } else if on_edge || on_pane_edge {
                        winit::window::CursorIcon::ColResize
                    } else if on_terminal_edge {
                        winit::window::CursorIcon::RowResize
                    } else {
                        winit::window::CursorIcon::Default
                    });
                    if state.terminal.selecting {
                        let cell = state.terminal_cell_at(x, y);
                        self.terminal_drag(cell);
                    } else if dragging {
                        state.scrollbar_drag_to(y, &self.editors);
                        state.window.request_redraw();
                    } else if state.minimap_drag.is_some() {
                        state.minimap_drag_to(y, &self.editors);
                        state.window.request_redraw();
                    } else if state.selecting {
                        let doc = state.active_doc();
                        state.drag_select_to(&mut self.editors[doc], x, y);
                        state.window.request_redraw();
                    }
                }
                self.update_tab_drag_preview(x, y);
                self.terminal_mouse_moved(x, y);
                self.update_terminal_link();
                self.hover_mouse_moved(x, y);
            }

            // The mouse left the window: nothing is hovered any more.
            WindowEvent::CursorLeft { .. } => {
                self.close_hover();
                if let Some(state) = self.window_state.as_mut() {
                    state.terminal.mouse_away = true;
                }
                self.update_terminal_link();
                if let Some(state) = self.window_state.as_mut()
                    && (state.update_menu_hover(-1.0, -1.0)
                        | state.update_window_button_hover(-1.0, -1.0))
                {
                    state.window.request_redraw();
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
                    // With lighted's own title bar, the window's edges
                    // resize it. The scrollbar column owns its presses:
                    // thumb drag or track jump instead of an editor click.
                    if let Some(direction) = state.resize_edge(x, y) {
                        let _ = state.window.drag_resize_window(direction);
                    } else if let Some(pane) = state.pane_resize_edge(x, y) {
                        // A divider owns the press, including in the tab bar
                        // and over a neighbouring pane's scrollbar.
                        state.pane_resizing = Some(pane);
                    } else if state.scrollbar_press(x, y, &self.editors)
                        || state.minimap_press(x, y, &self.editors)
                    {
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
                // A program in the terminal that takes the mouse hears of
                // every button: the middle and right ones pressed there,
                // and each release of a press it got.
                let button_number = match button {
                    MouseButton::Left => Some(0),
                    MouseButton::Middle => Some(1),
                    MouseButton::Right => Some(2),
                    _ => None,
                };
                if let Some(number) = button_number
                    && let Some(state) = self.window_state.as_ref()
                    && let Some((x, y)) = state.last_mouse
                {
                    let cell = state.terminal_cell_at(x, y);
                    match button_state {
                        ElementState::Released => {
                            self.terminal_button(number, false, cell);
                        }
                        ElementState::Pressed if number > 0 && state.in_terminal(x, y) => {
                            self.terminal_button(number, true, cell);
                        }
                        ElementState::Pressed => {}
                    }
                }
                // A right click on lighted's own title bar opens the
                // system's window menu.
                if button == MouseButton::Right
                    && button_state == ElementState::Pressed
                    && let Some(state) = self.window_state.as_ref()
                    && let Some((x, y)) = state.last_mouse
                    && state.open_menu.is_none()
                    && state.on_title_bar(x, y)
                {
                    let scale = state.scale() as f64;
                    state
                        .window
                        .show_window_menu(winit::dpi::PhysicalPosition::new(
                            x as f64 * scale,
                            y as f64 * scale,
                        ));
                }
                // Releasing the left button drops a dragged tab, ends a
                // scrollbar drag, and ends a terminal selection (which may
                // copy it).
                if button == MouseButton::Left && button_state == ElementState::Released {
                    let drag = self.tab_drag.take();
                    self.clear_tab_drag_preview();
                    let position = self
                        .window_state
                        .as_ref()
                        .and_then(|state| state.last_mouse);
                    if let (Some(drag), Some((x, y))) = (drag, position) {
                        self.finish_tab_drag(drag, x, y);
                    }
                    if let Some(state) = self.window_state.as_mut() {
                        state.scrollbar_drag = None;
                        state.minimap_drag = None;
                        state.selecting = false;
                        state.sidebar_resizing = false;
                        state.pane_resizing = None;
                        state.terminal.resizing = false;
                        if std::mem::take(&mut state.terminal.selecting) {
                            self.terminal_selection_ended();
                        }
                    }
                }
            }

            // Mouse wheel: scroll the document vertically. winit reports
            // `LineDelta` (mouse wheels, ~3 lines per notch) or `PixelDelta`
            // (trackpads, sub-line precision); positive y means "content moves
            // down" = scroll *up*, so we negate. Document scrolls only.
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(state) = self.window_state.as_mut() {
                    let (d_lines, sideways) = match delta {
                        // A wheel notch sideways is a few characters.
                        MouseScrollDelta::LineDelta(x, y) => (-y, -x * 4.0 * state.char_width),
                        MouseScrollDelta::PixelDelta(pos) => {
                            // Convert pixels to lines via the editor line height.
                            let lh = state.line_height * state.scale();
                            (-(pos.y as f32) / lh, -(pos.x as f32) / state.scale())
                        }
                    };
                    // With Shift, the wheel scrolls sideways instead.
                    let (d_lines, sideways) = if state.modifiers.shift_key() && sideways == 0.0 {
                        (0.0, d_lines * 4.0 * state.char_width)
                    } else {
                        (d_lines, sideways)
                    };
                    // Over the hover popup it scrolls that; anywhere else
                    // the popup has had its moment.
                    if state.last_mouse.is_some_and(|(x, y)| state.in_hover(x, y)) {
                        state.scroll_hover(d_lines);
                        return;
                    }
                    self.close_hover();
                    let Some(state) = self.window_state.as_mut() else {
                        return;
                    };
                    // Over the terminal it scrolls back through its output.
                    if let Some((x, y)) = state.last_mouse
                        && state.in_terminal(x, y)
                    {
                        state.terminal.wheel -= d_lines;
                        let rows = state.terminal.wheel.trunc();
                        state.terminal.wheel -= rows;
                        let cell = state.terminal_cell_at(x, y);
                        self.scroll_terminal(rows as i32, cell);
                        return;
                    }
                    // Over the file tree the wheel scrolls the tree.
                    let over_sidebar = state.sidebar_open
                        && state
                            .last_mouse
                            .is_some_and(|(x, _)| x < state.sidebar_width);
                    if over_sidebar {
                        // Whole rows only; keep the fraction for later.
                        state.sidebar_wheel += d_lines;
                        let rows = state.sidebar_wheel.trunc();
                        state.sidebar_wheel -= rows;
                        state.sidebar_scroll_by(rows as i32);
                    } else {
                        // The wheel scrolls the pane it is over, focused
                        // or not.
                        let view = state
                            .last_mouse
                            .and_then(|(x, y)| state.pane_at(x, y))
                            .map_or(state.active, |p| state.panes.list[p].current);
                        if state.views[view].picture.is_some() {
                            // A picture scrolls, or with Ctrl (Cmd) zooms.
                            let zoom = state.modifiers.control_key() || state.modifiers.super_key();
                            state.picture_wheel(view, d_lines, sideways, zoom);
                        } else {
                            state.scroll_view_by(view, d_lines);
                            state.scroll_view_sideways(view, sideways);
                        }
                    }
                    state.window.request_redraw();
                }
            }

            // Moved to a screen with another scale factor (or the system's
            // was changed): the same logical layout, in new physical pixels.
            // A `Resized` follows with the new physical size.
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(state) = self.window_state.as_mut() {
                    state.set_dpi(scale_factor as f32);
                }
            }

            WindowEvent::Resized(size) => {
                let Some(state) = self.window_state.as_mut() else {
                    return;
                };
                if resize_surface(state, size) {
                    state.window.request_redraw();
                }
            }

            WindowEvent::RedrawRequested => self.draw(),

            _ => {}
        }
    }
}

/// Make the window's surface `size` (physical pixels), and lay out what
/// depends on it anew. `false`: no size (a minimized window), nothing done.
fn resize_surface(state: &mut WindowState, size: winit::dpi::PhysicalSize<u32>) -> bool {
    // (Nor with the graphics device lost: the surface cannot be
    // configured on it.)
    if size.width == 0 || size.height == 0 || state.graphics_lost {
        return false;
    }
    let most = state.device.limits().max_texture_dimension_2d;
    state.surface_config.width = crate::view::surface_side(size.width, most);
    state.surface_config.height = crate::view::surface_side(size.height, most);
    state
        .surface
        .configure(&state.device, &state.surface_config);
    // Re-flow the text for the new physical size.
    state.reflow_text();
    // The file tree shows more or fewer rows now.
    state.sidebar_scroll_by(0);
    state.reshape_sidebar();
    true
}
