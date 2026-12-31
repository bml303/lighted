//! The window's view state: GPU resources, the shaped text buffers and
//! everything needed to lay out and draw one frame. `WindowState` is split
//! across this module's files by concern; this file holds the struct, its
//! construction, and the document-text plumbing (sync, re-flow, key motions).

pub(crate) mod bars;
pub(crate) mod completion;
pub(crate) mod doc;
pub(crate) mod folds;
pub(crate) mod guides;
pub(crate) mod gutter;
pub(crate) mod hints;
pub(crate) mod hover;
pub(crate) mod layout;
mod line_numbers;
pub(crate) mod menu;
pub(crate) mod minimap;
pub(crate) mod palette;
pub(crate) mod panes;
pub(crate) mod picture;
pub(crate) mod preedit;
pub(crate) mod preview;
pub(crate) mod rects;
pub(crate) mod render;
mod scroll;
pub(crate) mod search;
pub(crate) mod sidebar;
pub(crate) mod sticky;
pub(crate) mod style;
mod tabs;
pub(crate) mod terminal;
pub(crate) mod titlebar;
pub(crate) mod window;
pub(crate) mod zoom;

use std::sync::Arc;

use crate::command::Command;
use crate::view::doc::DocView;
use crate::view::layout::DEFAULT_FONT_SIZE;
use crate::view::palette::Palette;
use crate::view::zoom::line_height_for;

use glyphon::{
    Buffer, Cache, ColorMode, Cursor, FontSystem, Metrics, SwashCache, TextAtlas, TextRenderer,
    Viewport,
};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, ModifiersState};
use winit::window::Window;

use crate::editor::{Editor, PADDING};
use crate::theme::Theme;
use crate::view::layout::{
    MENU_FONT, MENU_ROW_HEIGHT, SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT, SIDEBAR_WIDTH,
    STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT, TabDragPreview, TabHit,
};
use crate::view::rects::create_rect_pipeline;
use crate::view::search::FindState;
use crate::view::sidebar::SidebarEntry;

pub(crate) struct WindowState {
    /// The active color scheme; drives chrome, text, gutter, diagnostics.
    pub(crate) theme: Theme,
    /// The first view is still empty, its document not laid out yet:
    /// that waits until the settings are in force (see
    /// `Application::resumed`), and a restyle meanwhile leaves it alone.
    pub(crate) first_view_pending: bool,

    pub(crate) instance: wgpu::Instance,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) surface: render::Target,
    pub(crate) surface_config: wgpu::SurfaceConfiguration,

    pub(crate) font_system: FontSystem,
    pub(crate) swash_cache: SwashCache,
    pub(crate) viewport: Viewport,
    pub(crate) atlas: TextAtlas,
    pub(crate) text_renderer: TextRenderer,
    /// Draws the overlay text (dropdown, palette, completion, hover) on top
    /// of the rest; separate so both can be prepared for the same pass.
    pub(crate) overlay_renderer: TextRenderer,

    /// One view per open document, parallel to `Application::editors`; the
    /// one at `active` is drawn. See `view::doc`.
    pub(crate) views: Vec<DocView>,

    /// Document font size and line height, in physical pixels (see
    /// `view::zoom`).
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,

    /// Index of the active document (into `Application::editors`): the
    /// one that has the keyboard.
    pub(crate) active: usize,
    /// The panes the document area is divided into, and which documents
    /// are tabs of which (see `view::panes`).
    pub(crate) panes: panes::Panes,
    /// The left pane of the divider currently being dragged, if any.
    pub(crate) pane_resizing: Option<usize>,

    /// File-tree sidebar state (Phase 3c).
    pub(crate) sidebar_open: bool,
    /// True while arrow keys / Enter drive the sidebar instead of the document.
    pub(crate) sidebar_focused: bool,
    /// Currently highlighted row (when the sidebar is focused).
    pub(crate) sidebar_selected: usize,
    /// The zoom factor the user chose (100% = 1.0; see `view::zoom`).
    pub(crate) ui_scale: f32,
    /// The display's own scale factor: 2.0 on a Retina or other HiDPI
    /// screen, where the system draws everything twice as large.
    pub(crate) dpi: f32,
    /// Long lines continue on the next row (the default). When off, they
    /// run on to the right and the text scrolls sideways (see
    /// `view::scroll`). Previews always wrap.
    pub(crate) word_wrap: bool,
    /// Keep the lines the top of a pane is inside of in sight (see
    /// `view::sticky`).
    pub(crate) sticky_scroll: bool,
    /// Indent guides in the documents (see `view::guides`).
    pub(crate) indent_guides: bool,
    /// Minimaps at the panes' right edges (see `view::minimap`), and the
    /// view whose minimap the mouse is held on.
    pub(crate) minimap: bool,
    pub(crate) minimap_drag: Option<usize>,
    /// The graphics device is gone: nothing is drawn any more (see
    /// `graphics_lost`).
    pub(crate) graphics_lost: bool,
    /// The window cannot be seen (covered, minimized, the screen locked
    /// or asleep): nothing is drawn until it can.
    pub(crate) occluded: bool,
    /// The text an input method is composing (see `preedit`), and it
    /// shaped.
    pub(crate) preedit: String,
    pub(crate) preedit_buffer: Buffer,
    /// Where the system was last told the cursor is, for its pop-ups.
    pub(crate) ime_area: Option<(f32, f32, f32)>,
    /// The terminal panel below the documents (see `view::terminal`).
    pub(crate) terminal: terminal::TerminalView,
    /// The sidebar lists the repository's changes, not the file tree
    /// (see `app::scm`).
    pub(crate) sidebar_changes: bool,
    /// The branch checked out in the folder's repository ("" outside one),
    /// its shaped text for the status bar and that text's width.
    pub(crate) branch: String,
    pub(crate) branch_buffer: Buffer,
    pub(crate) branch_width: f32,
    /// The version in the menu bar and the status bar's buttons (see
    /// `view::bars`).
    pub(crate) bar_labels: bars::BarLabels,
    /// lighted's own title bar, when the window has no system one (see
    /// `view::titlebar`).
    pub(crate) title_bar: Option<titlebar::TitleBar>,
    /// What the status bar says while a review tab is active (see
    /// `app::review`).
    pub(crate) review_status: Option<String>,
    /// What the status bar says while an agent's question waits (see
    /// `app::ask`).
    pub(crate) question_status: Option<String>,
    /// The repository's `.git` directory, watched for commits, staging
    /// and branch switches done elsewhere.
    pub(crate) git_dir: Option<std::path::PathBuf>,
    /// What git said when the file tree was last listed, reused for a
    /// moment (see `rebuild_sidebar_with`).
    pub(crate) sidebar_git: Option<crate::view::sidebar::SidebarGit>,
    /// Git's answer for the file tree, while it is on its way (see
    /// `ask_git_aside`).
    pub(crate) git_asked: Option<crate::view::sidebar::GitAsked>,
    /// Wakes the event loop from another thread (git's answer, a PDF page).
    pub(crate) wake: Option<picture::Wake>,
    /// The thread that asks git for the gutter's change marks, once
    /// there was something to ask.
    pub(crate) gutter: Option<gutter::Asker>,
    /// The folder shown in the sidebar, as a tree.
    pub(crate) sidebar_root: Option<std::path::PathBuf>,
    /// The directories of the tree that are open.
    pub(crate) sidebar_expanded: std::collections::BTreeSet<std::path::PathBuf>,
    /// The first listed row (the tree scrolls), and the fractional
    /// remainder of trackpad scrolling over it.
    pub(crate) sidebar_top: usize,
    pub(crate) sidebar_wheel: f32,
    /// The sidebar's width in pixels (its right edge can be dragged), and
    /// whether it is being dragged right now.
    pub(crate) sidebar_width: f32,
    pub(crate) sidebar_resizing: bool,
    /// Rows currently listed (dirs first, then files; ".." leads).
    pub(crate) sidebar_entries: Vec<SidebarEntry>,
    /// Pre-shaped text buffer for the sidebar rows (one line per entry).
    pub(crate) sidebar_buffer: Buffer,

    /// One cosmic-text Buffer per tab, holding that tab's label.
    pub(crate) tab_buffers: Vec<Buffer>,
    /// Measured label width + padding per tab, parallel to `tab_buffers`.
    pub(crate) tab_widths: Vec<f32>,
    /// Screen-space tab rectangles, recomputed each render for click hit-testing.
    pub(crate) tab_hit_rects: Vec<TabHit>,
    /// The source and prospective drop target while a tab drag is active.
    pub(crate) tab_drag_preview: Option<TabDragPreview>,

    /// Main menu bar (Phase 4b): one shaped buffer per title + hit rects.
    pub(crate) menu_buffers: Vec<Buffer>,
    /// Screen-space rectangles of the menu titles (static; built once).
    pub(crate) menu_hit_rects: Vec<TabHit>,
    /// Dropdown rows per menu ("Save    Ctrl+S"), parallel to `MENUS` and
    /// its items. Built by `set_menu_labels` from the keymap.
    pub(crate) menu_labels: Vec<Vec<String>>,
    /// The key for Replace All, for the find bar's hint.
    pub(crate) replace_all_key: String,
    /// The command palette, when open, its shaped text, and the row text
    /// for every command (see `view::palette`).
    pub(crate) palette: Option<Palette>,
    pub(crate) palette_buffer: Buffer,
    /// The completion popup, when open, and its shaped text (see
    /// `view::completion`).
    pub(crate) completion: Option<completion::Completion>,
    /// The hover popup, when open (see `view::hover`).
    pub(crate) hover: Option<hover::Hover>,
    pub(crate) completion_buffer: Buffer,
    pub(crate) palette_labels: Vec<(Command, String)>,
    /// What the mouse is over in the menus: (menu-bar title, dropdown row).
    /// Tracked so a redraw is requested only when the highlight changes.
    pub(crate) menu_hover: (Option<usize>, Option<usize>),
    /// Index into `MENUS` of the currently open dropdown (if any).
    pub(crate) open_menu: Option<usize>,
    /// Shaped buffer of the open menu's dropdown items.
    pub(crate) dropdown_buffer: Buffer,
    /// Width of the open dropdown (widest item + padding).
    pub(crate) dropdown_width: f32,

    /// Scrollbar drag state: while `Some`, the left button is held on a
    /// scrollbar thumb; the values are the view being scrolled and the
    /// grab offset (px from the thumb's top edge), so the thumb doesn't
    /// jump to the cursor on pickup.
    pub(crate) scrollbar_drag: Option<(usize, f32)>,

    /// Advance width of one monospace digit at the editor font size.
    pub(crate) char_width: f32,
    /// The terminal's font size in percent of the document's (the
    /// `terminal_font_size` setting), and its line height and cell width,
    /// as `line_height` and `char_width` are for documents.
    pub(crate) terminal_percent: f32,
    pub(crate) terminal_line_height: f32,
    pub(crate) terminal_char_width: f32,

    /// The find bar, when open (Phase 5c).
    pub(crate) find: Option<FindState>,
    /// A one-line message shown in the status bar ahead of everything else:
    /// errors, confirmations, and the unsaved-changes prompt (Phase 5e).
    pub(crate) notice: Option<String>,
    /// Whether that message is a question waiting for an answer (the
    /// unsaved-changes prompt): the status bar then stands out.
    pub(crate) notice_asks: bool,
    /// For a notice that a click copies something from (a missing
    /// language server's install command): the notice, and what is copied.
    pub(crate) notice_copy: Option<(String, String)>,

    /// True while the left button is held after a single press in the
    /// document: mouse motion then extends the selection (drag select).
    pub(crate) selecting: bool,

    /// Current cursor position (line, byte index), synced from the Editor.
    pub(crate) cursor_line: usize,
    pub(crate) cursor_index: usize,

    /// Selection anchor position, synced from the Editor.
    pub(crate) anchor_line: usize,
    pub(crate) anchor_index: usize,

    /// Current keyboard modifier state (Shift, Ctrl, etc.).
    pub(crate) modifiers: ModifiersState,

    /// Last mouse position in logical pixels (for click handling).
    pub(crate) last_mouse: Option<(f32, f32)>,

    /// Timestamp + position of the last left press, for click-count tracking
    /// (winit 0.30 doesn't report click counts itself).
    pub(crate) last_click: Option<(std::time::Instant, f32, f32)>,
    /// Current click count: 1 = single, 2 = double, 3 = triple.
    pub(crate) last_click_count: u16,

    /// Bottom status bar: the message of the diagnostic under the cursor
    /// (Phase 3d). Rebuilt only when the message changes.
    pub(crate) status_message: String,
    pub(crate) status_buffer: Buffer,

    pub(crate) rect_pipeline: wgpu::RenderPipeline,
    pub(crate) rect_bind_group: wgpu::BindGroup,
    pub(crate) rect_uniform_buffer: wgpu::Buffer,
    pub(crate) rect_vertex_buffer: wgpu::Buffer,
    /// Draws pictures and PDF pages (see `view::picture`).
    pub(crate) pictures: picture::Pictures,

    // The window must outlive the surface it backs, so it is kept last.
    pub(crate) window: window::AppWindow,
}

/// The graphics adapter to draw with, and the instance it comes from. On
/// Windows DirectX 12 is asked alone first: asked for every backend, wgpu
/// loads the Vulkan and OpenGL drivers too, to then choose DirectX 12 all
/// the same. Only if there is none are the others asked.
/// (Without an event loop, in tests, the adapter is one to draw pictures
/// with, chosen as `WGPU_BACKEND` and `WGPU_ADAPTER_NAME` say.)
async fn graphics_adapter(
    event_loop: Option<&ActiveEventLoop>,
) -> Result<(wgpu::Instance, wgpu::Adapter), String> {
    let instance_of = |backends: Option<wgpu::Backends>| {
        let mut descriptor = match event_loop {
            Some(event_loop) => wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
                event_loop.owned_display_handle(),
            )),
            None => wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        };
        if let Some(backends) = backends {
            descriptor.backends = backends;
        }
        wgpu::Instance::new(descriptor)
    };
    let options = wgpu::RequestAdapterOptions::default();
    if cfg!(windows) {
        let instance = instance_of(Some(wgpu::Backends::DX12));
        if let Ok(adapter) = instance.request_adapter(&options).await {
            return Ok((instance, adapter));
        }
    }
    let instance = instance_of(None);
    let adapter = instance.request_adapter(&options).await.map_err(|err| {
        format!(
            "no graphics adapter found: {err}\n\
             (It draws with the GPU: Vulkan or OpenGL drivers are needed.)"
        )
    })?;
    Ok((instance, adapter))
}

/// The length to give a side of the surface for a window `side` pixels
/// long: at least one, and not more than the device draws (`most`, 8192
/// with the limits asked for). A window longer than that, across several
/// large screens, was a surface the device refused, with a panic; it is
/// now drawn `most` long and stretched.
pub(crate) fn surface_side(side: u32, most: u32) -> u32 {
    side.clamp(1, most.max(1))
}

impl WindowState {
    /// `folder` is the folder lighted is about to open (`lighted FOLDER`):
    /// the file tree starts there rather than where lighted was started.
    /// `wake` wakes the event loop from other threads (see `wake`).
    pub(crate) async fn new(
        window: Arc<Window>,
        event_loop: &ActiveEventLoop,
        editor: &Editor,
        theme: &Theme,
        folder: Option<&std::path::Path>,
        wake: Option<picture::Wake>,
    ) -> Result<Self, String> {
        let (instance, adapter) = graphics_adapter(Some(event_loop)).await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .map_err(|err| format!("cannot use the graphics adapter: {err}"))?;

        let surface = instance
            .create_surface(window.clone())
            .map_err(|err| format!("cannot draw to the window: {err}"))?;
        let target = |device: &wgpu::Device, config: &wgpu::SurfaceConfiguration| {
            surface.configure(device, config);
            render::Target::Window(surface)
        };
        let window = window::AppWindow::new(window);
        Self::with_target(
            window, instance, device, queue, target, editor, theme, folder, wake,
        )
    }

    /// One without a window, `size` physical pixels large, that draws into
    /// a picture (see `app::testkit`). `Err` without a graphics adapter.
    #[cfg(test)]
    pub(crate) fn without_window(
        size: winit::dpi::PhysicalSize<u32>,
        editor: &Editor,
        theme: &Theme,
        folder: Option<&std::path::Path>,
        wake: Option<picture::Wake>,
    ) -> Result<Self, String> {
        pollster::block_on(async {
            let (instance, adapter) = graphics_adapter(None).await?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor::default())
                .await
                .map_err(|err| format!("cannot use the graphics adapter: {err}"))?;
            let window = window::AppWindow::none(size);
            Self::with_target(
                window,
                instance,
                device,
                queue,
                render::Target::picture,
                editor,
                theme,
                folder,
                wake,
            )
        })
    }

    /// The rest of `new`: `target` makes what frames are drawn into, for
    /// the configuration given.
    #[allow(clippy::too_many_arguments)]
    fn with_target(
        window: window::AppWindow,
        instance: wgpu::Instance,
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: impl FnOnce(&wgpu::Device, &wgpu::SurfaceConfiguration) -> render::Target,
        editor: &Editor,
        theme: &Theme,
        folder: Option<&std::path::Path>,
        wake: Option<picture::Wake>,
    ) -> Result<Self, String> {
        let physical = window.inner_size();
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
            width: surface_side(physical.width, device.limits().max_texture_dimension_2d),
            height: surface_side(physical.height, device.limits().max_texture_dimension_2d),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        let surface = target(&device, &surface_config);

        // --- glyphon text pipeline -------------------------------------------
        // (With fonts of our own, it does not matter whether the system
        // has any.)
        let mut font_system = crate::view::style::font_system();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(&device);
        let viewport = Viewport::new(&device, &cache);
        let mut atlas =
            TextAtlas::with_color_mode(&device, &queue, &cache, swapchain_format, ColorMode::Web);
        let text_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);
        let overlay_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);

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

        let branch_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(13.0, STATUS_BAR_HEIGHT - 4.0),
        );

        let bar_labels = bars::BarLabels::new(&mut font_system);

        // --- main menu bar (Phase 4b) ---------------------------------------
        // (On a Mac the menus are in the screen's menu bar instead, and
        // in the window only with `custom_title_bar`: see `use_title_bar`.)
        let (menu_buffers, menu_hit_rects) = if cfg!(target_os = "macos") {
            (Vec::new(), Vec::new())
        } else {
            menu::menu_titles(&mut font_system)
        };
        // The palette's text is rebuilt whenever it changes (empty until then).
        let palette_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_ROW_HEIGHT));
        let preedit_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_ROW_HEIGHT));
        let completion_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_ROW_HEIGHT));
        let terminal_tab_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_FONT * 1.3));
        let terminal_buffer = Buffer::new(
            &mut font_system,
            Metrics::new(DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE * 1.25),
        );
        // Dropdown items are rebuilt when a menu opens (empty until then).
        let dropdown_buffer =
            Buffer::new(&mut font_system, Metrics::new(MENU_FONT, MENU_ROW_HEIGHT));

        // --- rectangle pipeline (tab bar, selections, cursor) ------------------
        let (rect_pipeline, rect_bind_group, rect_uniform_buffer, rect_vertex_buffer) =
            create_rect_pipeline(&device, swapchain_format);
        let mut pictures = picture::Pictures::new(&device, swapchain_format);
        // The thread drawing a PDF's pages wakes the loop when one is done.
        pictures.wake = wake.clone();

        // The sidebar starts open on the folder about to be opened, else on
        // the project of the first document (or of the working directory,
        // for untitled documents), with the directories down to that
        // document expanded. (Made for the folder at once, it is made once:
        // asking git takes three programs started, on Windows each a tenth
        // of a second before the window shows.)
        let first_file = editor
            .source
            .as_deref()
            .and_then(|p| std::path::absolute(p).ok());
        // With neither (a new window, a start without arguments), there is
        // no folder until one is chosen: not the working directory, which
        // for an app started from the Dock or Explorer is `/` or a drive.
        let sidebar_root = match folder {
            Some(folder) => Some(folder.to_path_buf()),
            None => first_file
                .as_deref()
                .and_then(std::path::Path::parent)
                .map(crate::project::project_root),
        };
        let sidebar_expanded = first_file
            .as_deref()
            .zip(sidebar_root.as_deref())
            .map(|(file, root)| sidebar::dirs_leading_to(root, file))
            .unwrap_or_default()
            .into_iter()
            .collect();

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
            overlay_renderer,
            views: Vec::new(),
            font_size: DEFAULT_FONT_SIZE,
            line_height: line_height_for(DEFAULT_FONT_SIZE),
            active: 0,
            panes: panes::Panes::default(),
            pane_resizing: None,
            sidebar_open: true,
            sidebar_focused: false,
            sidebar_selected: 0,
            ui_scale: 1.0,
            dpi: window.scale_factor() as f32,
            terminal: terminal::TerminalView::new(terminal_buffer, terminal_tab_buffer),
            word_wrap: true,
            sticky_scroll: true,
            indent_guides: true,
            minimap: true,
            minimap_drag: None,
            graphics_lost: false,
            occluded: false,
            preedit: String::new(),
            preedit_buffer,
            ime_area: None,
            sidebar_changes: false,
            branch: String::new(),
            branch_buffer,
            branch_width: 0.0,
            bar_labels,
            title_bar: None,
            review_status: None,
            question_status: None,
            git_dir: None,
            sidebar_git: None,
            git_asked: None,
            gutter: None,
            wake,
            sidebar_root,
            sidebar_expanded,
            sidebar_top: 0,
            sidebar_wheel: 0.0,
            sidebar_width: SIDEBAR_WIDTH,
            sidebar_resizing: false,
            sidebar_entries: Vec::new(),
            sidebar_buffer,
            tab_buffers: Vec::new(),
            tab_widths: Vec::new(),
            tab_hit_rects: Vec::new(),
            tab_drag_preview: None,
            menu_buffers,
            menu_hit_rects,
            menu_labels: Vec::new(),
            replace_all_key: String::new(),
            palette: None,
            palette_buffer,
            completion: None,
            hover: None,
            completion_buffer,
            palette_labels: Vec::new(),
            menu_hover: (None, None),
            open_menu: None,
            dropdown_buffer,
            dropdown_width: 0.0,
            scrollbar_drag: None,
            char_width: 0.0,
            terminal_percent: 100.0,
            terminal_line_height: line_height_for(DEFAULT_FONT_SIZE),
            terminal_char_width: 0.0,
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
            notice_asks: false,
            notice_copy: None,
            rect_pipeline,
            rect_bind_group,
            rect_uniform_buffer,
            rect_vertex_buffer,
            pictures,
            window,
            first_view_pending: true,
        };
        // Font metrics (and with them the line-number digit width), then a
        // view for the first document, empty until the settings are in
        // force (see `Application::resumed`).
        state.set_font_size(DEFAULT_FONT_SIZE);
        state.add_view(&Editor::new_empty(), 0);
        // Populate the sidebar's entries + shaped buffer (open by default).
        state.rebuild_sidebar();
        Ok(state)
    }

    /// Top-left corner of the document text area, in physical pixels.
    /// Shifted right when the sidebar is open; sits below the menu + tab bars.
    pub(crate) fn text_origin(&self) -> (f32, f32) {
        self.text_origin_of(self.active)
    }

    /// The same for any view: where the first character of its first
    /// visible row is. With word wrap off the text may be scrolled
    /// sideways, and this is then left of the area the text shows in (see
    /// `text_left_of`). Everything positioned relative to the text —
    /// selections, underlines, clicks — goes through here and so follows.
    pub(crate) fn text_origin_of(&self, idx: usize) -> (f32, f32) {
        let scrolled = self.views[idx].text_buffer.scroll().horizontal;
        (self.text_left_of(idx) - scrolled, TOP_BAR_HEIGHT + PADDING)
    }

    /// Left edge of the area view `idx`'s text shows in: inside its pane,
    /// right of the padding and its line-number column.
    pub(crate) fn text_left_of(&self, idx: usize) -> f32 {
        let (x, _) = self.pane_rect(self.panes.of(idx));
        x + PADDING + self.views[idx].line_number_width
    }

    /// The part of the rectangle `(x, y, w, h)` inside view `idx`'s text
    /// area, horizontally — what sticks out after scrolling sideways is cut
    /// off. `None` if nothing is left.
    pub(crate) fn clip_to_text(
        &self,
        idx: usize,
        (x, y, w, h): (f32, f32, f32, f32),
    ) -> Option<(f32, f32, f32, f32)> {
        let left = self.text_left_of(idx);
        let right =
            left + self.text_width_in(self.panes.of(idx), self.views[idx].line_number_width);
        let (x0, x1) = (x.max(left), (x + w).min(right));
        (x1 > x0).then_some((x0, y, x1 - x0, h))
    }

    /// How many physical pixels one logical pixel is: the zoom times the
    /// display's scale factor. Everything — layout, hit-testing, the sizes
    /// in `view::layout` — is in logical pixels; only the renderer and
    /// incoming mouse positions convert.
    pub(crate) fn scale(&self) -> f32 {
        self.ui_scale * self.dpi
    }

    /// The window's size in logical pixels (see `scale`).
    pub(crate) fn width(&self) -> f32 {
        self.surface_config.width as f32 / self.scale()
    }

    pub(crate) fn height(&self) -> f32 {
        self.surface_config.height as f32 / self.scale()
    }

    /// Width available to a document's text in pane `pane`, for a
    /// line-number column of the given width. Reserves the scrollbar
    /// column and the minimap so text never flows underneath them.
    pub(crate) fn text_width_in(&self, pane: usize, line_number_width: f32) -> f32 {
        let (_, w) = self.pane_rect(pane);
        (w - PADDING - line_number_width - self.right_gutter(pane)).max(1.0)
    }

    /// Height of the visible document area: the window minus the top chrome
    /// (menu + tab bars) and the bottom status bar. Also the cosmic-text
    /// buffer's viewport height, which drives scroll clamping and shaping.
    pub(crate) fn doc_viewport_height(&self) -> f32 {
        (self.height() - TOP_BAR_HEIGHT - STATUS_BAR_HEIGHT - self.terminal_space()).max(1.0)
    }

    /// Where the document area ends: at the status bar, or at the terminal
    /// panel when that is open.
    pub(crate) fn doc_bottom(&self) -> f32 {
        TOP_BAR_HEIGHT + self.doc_viewport_height()
    }

    /// Height available to the document *text*: the document area minus the
    /// padding above the first line. This is the cosmic-text buffer's
    /// height — the text starts `PADDING` below the top chrome, so using the
    /// full area height would let the last rows run under the status bar.
    pub(crate) fn text_viewport_height(&self) -> f32 {
        (self.doc_viewport_height() - PADDING).max(1.0)
    }

    /// Re-flow every document's text for the current available size (window
    /// resize, sidebar toggle, a line-number column changing width). Sizes
    /// are in physical pixels, matching the glyphon TextArea placement 1:1.
    pub(crate) fn reflow_text(&mut self) {
        let h = self.text_viewport_height();
        for i in 0..self.views.len() {
            let pane = self.panes.of(i);
            let mut w = self.text_width_in(pane, self.views[i].line_number_width);
            if self.views[i].preview_code.is_some() {
                w += self.minimap_width(pane); // (previews have none)
            }
            self.views[i].text_buffer.set_size(Some(w), Some(h));
            self.views[i]
                .text_buffer
                .shape_until_scroll(&mut self.font_system, false);
            self.update_scroll_range(i);
        }
    }

    /// Bring the active view up to date with its editor: apply the text
    /// changes made since the last sync (see `sync_view_text`) and re-shape
    /// what is visible. Afterwards cosmic-text is asked to keep the cursor
    /// in view (it only scrolls when the cursor is off-screen).
    pub(crate) fn sync_text_buffer(&mut self, editor: &Editor) {
        self.update_line_number_width(self.active, editor.lines().len());
        self.find_refresh(editor);
        self.sync_view_text(self.active, editor);
        self.sync_cursor(editor);
        let cursor = Cursor::new(self.cursor_line, self.cursor_index);
        self.views[self.active].text_buffer.shape_until_cursor(
            &mut self.font_system,
            cursor,
            false,
        );
        self.clear_of_sticky(cursor.line);
    }

    /// Sync just the cursor/anchor rendering state (no text re-sync).
    pub(crate) fn sync_cursor(&mut self, editor: &Editor) {
        self.reveal_cursors(editor);
        self.cursor_line = editor.cursor.line;
        self.cursor_index = editor.cursor.index;
        self.anchor_line = editor.anchor.line;
        self.anchor_index = editor.anchor.index;
        let view = &mut self.views[self.active];
        (view.cursor, view.anchor) = (editor.cursor, editor.anchor);
    }

    /// Route a key press to the editor. Returns true if the editor changed.
    pub(crate) fn handle_key(
        &mut self,
        editor: &mut Editor,
        key: KeyCode,
        text: Option<String>,
        modifiers: ModifiersState,
    ) -> bool {
        // Shift is the conventional modifier for extending a selection.
        let extend = modifiers.shift_key();

        // Specific keys first: on X11 winit reports `text: Some(...)` even for
        // Backspace/Delete (raw keysym -> utf8 can yield a space or similar),
        // so the generic text arm must not shadow these.
        match key {
            // (Every cursor does the same: see `Editor::for_each_cursor`.)
            KeyCode::Enter => {
                editor.for_each_cursor(Editor::insert_newline);
                return true;
            }
            KeyCode::Backspace => {
                editor.for_each_cursor(Editor::backspace);
                return true;
            }
            KeyCode::Delete => {
                editor.for_each_cursor(Editor::delete_forward);
                return true;
            }
            // Tab indents (or inserts whitespace to the next indent stop);
            // Shift+Tab outdents.
            KeyCode::Tab => {
                if extend {
                    let mut changed = false;
                    editor.for_each_cursor(|editor| changed |= editor.outdent());
                    return changed;
                }
                editor.for_each_cursor(Editor::indent);
                return true;
            }
            _ => {}
        }

        // Printable text -> insert it (replaces any selection, VSCode-style).
        if let Some(s) = text {
            editor.for_each_cursor(|editor| editor.type_text(&s));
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

    /// Move every cursor by a cosmic-text motion. If `extend` is false,
    /// any selection is collapsed (anchor follows the cursor).
    pub(crate) fn motion(
        &mut self,
        editor: &mut Editor,
        motion: glyphon::cosmic_text::Motion,
        extend: bool,
    ) -> bool {
        let mut moved = false;
        editor.for_each_cursor(|editor| moved |= self.move_cursor(editor, motion, extend));
        moved
    }

    /// The same for the main cursor alone.
    fn move_cursor(
        &mut self,
        editor: &mut Editor,
        motion: glyphon::cosmic_text::Motion,
        extend: bool,
    ) -> bool {
        use glyphon::cosmic_text::Motion;
        let view = &mut self.views[self.active];
        let from = doc::motion_cursor(&mut view.text_buffer, &mut self.font_system, editor.cursor);
        let Some((mut new_cursor, x)) =
            view.text_buffer
                .cursor_motion(&mut self.font_system, from, None, motion)
        else {
            return false;
        };
        // Into lines folded away: on to the other side of them.
        if let Some((first, last)) = view.folds.span(new_cursor.line) {
            let after = last + 1 < editor.lines().len();
            let from = match motion {
                Motion::Down | Motion::PageDown if after => Some((last, Motion::Down)),
                Motion::Up | Motion::PageUp | Motion::PageDown => Some((first, Motion::Up)),
                Motion::Down => return false,
                _ => None,
            };
            new_cursor = match (from, motion) {
                // (From their edge, a line on, at the same place across.)
                (Some((line, step)), _) => {
                    let edge = Cursor::new(line, 0);
                    let moved =
                        view.text_buffer
                            .cursor_motion(&mut self.font_system, edge, x, step);
                    match moved {
                        Some((cursor, _)) => cursor,
                        None => return false,
                    }
                }
                (None, Motion::Left) => Cursor::new(first - 1, editor.lines()[first - 1].len()),
                (None, Motion::Right) if after => Cursor::new(last + 1, 0),
                (None, Motion::Right) => return false,
                // (Anything else opens them: see `reveal_cursors`.)
                (None, _) => new_cursor,
            };
        }
        // Normalize affinity (see layout_motion): only (line, index) matter.
        editor.cursor = Cursor::new(new_cursor.line, new_cursor.index);
        if !extend {
            editor.anchor = editor.cursor;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::surface_side;

    #[test]
    fn the_surface_is_no_longer_than_the_device_draws() {
        assert_eq!(surface_side(1920, 8192), 1920);
        assert_eq!(surface_side(8192, 8192), 8192);
        // Two 5120-pixel screens side by side.
        assert_eq!(surface_side(10240, 8192), 8192);
        // A window minimized, or not laid out yet.
        assert_eq!(surface_side(0, 8192), 1);
        assert_eq!(surface_side(0, 0), 1);
    }
}
