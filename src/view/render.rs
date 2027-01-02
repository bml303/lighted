//! The per-frame render: text areas, rectangles, and the single render pass.

use glyphon::{Attrs, Cursor, Family, Resolution, Shaping, TextArea, TextBounds};

use crate::editor::{Editor, PADDING};
use crate::view::WindowState;
use crate::view::bars::BarButton;
use crate::view::layout::{
    CURSOR_WIDTH, MENU_BAR_HEIGHT, MENU_FONT, MENU_PADDING_X, SCROLLBAR_WIDTH, SIDEBAR_LINE_HEIGHT,
    STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT, TAB_LABEL_FONT, TAB_PADDING_X, TOP_BAR_HEIGHT, TabDrag,
    TabDropTarget,
};
use crate::view::rects::{RectUniforms, RectVertex, push_rect};
use crate::view::style::{lsp_char_to_byte, rgb, rgba, severity_color, shade};
use crate::view::terminal::terminal_palette;
use crate::view::titlebar::{BUTTON_WIDTH, WindowButton};

/// Turn a text area laid out in logical pixels into physical ones: its
/// position, its clip rectangle and the size its glyphs are drawn at.
fn zoom_area(area: &mut TextArea, scale: f32) {
    area.left *= scale;
    area.top *= scale;
    area.scale *= scale;
    let bounds = &mut area.bounds;
    bounds.left = (bounds.left as f32 * scale).floor() as i32;
    bounds.top = (bounds.top as f32 * scale).floor() as i32;
    bounds.right = (bounds.right as f32 * scale).ceil() as i32;
    bounds.bottom = (bounds.bottom as f32 * scale).ceil() as i32;
}

/// What a frame is drawn into: the window's surface, or in tests a
/// picture of the window's size (see `app::testkit`).
pub(crate) enum Target {
    Window(wgpu::Surface<'static>),
    #[cfg(test)]
    Picture(wgpu::Texture),
}

impl Target {
    /// A picture of `config`'s size and format, to draw into without a
    /// window.
    #[cfg(test)]
    pub(crate) fn picture(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> Self {
        Target::Picture(picture_texture(device, config))
    }

    /// Make it `config`'s size (a picture is made anew).
    pub(crate) fn configure(&mut self, device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) {
        match self {
            Target::Window(surface) => surface.configure(device, config),
            #[cfg(test)]
            Target::Picture(texture) => *texture = picture_texture(device, config),
        }
    }
}

#[cfg(test)]
fn picture_texture(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// How many shaped words are kept at most, about: some tens of MB.
const SHAPED_WORDS_KEPT: usize = 100_000;

/// Prepare text with `prepare`. If the glyph atlas is full, `trim` it
/// and prepare once more: trimming lets the glyphs go that nothing has
/// used since it was last trimmed, as room is needed. (Without that the
/// atlas only grew, to its largest size, and a glyph more was a panic.)
fn prepare_making_room<S>(
    state: &mut S,
    mut prepare: impl FnMut(&mut S) -> Result<(), glyphon::PrepareError>,
    mut trim: impl FnMut(&mut S),
) -> Result<(), glyphon::PrepareError> {
    match prepare(state) {
        Err(glyphon::PrepareError::AtlasFull) => {
            trim(state);
            prepare(state)
        }
        prepared => prepared,
    }
}

/// The window's title once nothing more can be drawn in it.
const GRAPHICS_LOST: &str =
    "lighted cannot draw any more (the graphics device was lost) — save, quit and start it again";

/// Set when it is time to lose the graphics device (see `lose_device_later`).
static LOSE_DEVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For trying what a lost graphics device does, which is hard to come by:
/// with `LIGHTED_LOSE_DEVICE=10` in the environment, the device is
/// destroyed ten seconds after the window is made.
pub(crate) fn lose_device_later(wake: Option<crate::view::picture::Wake>) {
    let Some(seconds) = std::env::var("LIGHTED_LOSE_DEVICE")
        .ok()
        .and_then(|seconds| seconds.trim().parse::<u64>().ok())
    else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        LOSE_DEVICE.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(wake) = wake {
            wake();
        }
    });
}

impl WindowState {
    /// Lose the graphics device, if it is time to (see
    /// `lose_device_later`; woken by `user_event`).
    pub(crate) fn lose_device_if_asked(&mut self) {
        if LOSE_DEVICE.swap(false, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("lighted: destroying the graphics device, as LIGHTED_LOSE_DEVICE asks");
            self.device.destroy();
            self.window.request_redraw();
        }
    }

    /// The graphics device is gone, and nothing more can be drawn. That
    /// was a panic, which took what was unsaved in the last seconds with
    /// it; now lighted goes on undrawn, the documents and their keys as
    /// they were (Save saves, Quit quits), and the window's title, which
    /// the system draws, says so.
    fn graphics_lost(&mut self) {
        if !std::mem::replace(&mut self.graphics_lost, true) {
            eprintln!("lighted: the graphics device was lost");
            self.window.set_title(GRAPHICS_LOST);
        }
    }

    /// Grow the vertex buffer if this frame needs more capacity.
    pub(crate) fn ensure_vertex_capacity(&mut self, vertex_count: usize) {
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

    pub(crate) fn render(&mut self, editors: &[Editor]) {
        // Shaped words are kept for the next time the same word is shaped
        // (cosmic-text's shape-run cache): that is what makes typing in a
        // long line quick. When there are many, those not used since the
        // last time go; the words of a line being edited are used each time.
        let shaped = &mut self.font_system.shape_run_cache;
        if shaped.len() > SHAPED_WORDS_KEPT {
            shaped.trim(0);
        }
        // Pictures first: the status bar says how far they are zoomed.
        let pictures = self.layout_pictures(editors);
        let editor = &editors[self.active_doc()];
        // Keep the status bar in sync with the cursor + diagnostics.
        self.update_status(editor);
        // The system's pop-ups (the accent menu, …) open at the cursor.
        self.update_ime_area();

        // Keep the glyphon viewport in sync with the current surface size.
        self.viewport.update(
            &self.queue,
            Resolution {
                width: self.surface_config.width,
                height: self.surface_config.height,
            },
        );

        // --- tab bar layout (also stored for click hit-testing) --------------
        // Every pane has its tabs above it; when they do not all fit,
        // the one it shows is in view (see `tab_strip`), and the others
        // are cut off at the pane's edges.
        self.update_tab_hit_rects();
        // The documents on screen: (pane, view) for each pane.
        let shown: Vec<(usize, usize)> = self
            .panes
            .list
            .iter()
            .enumerate()
            .map(|(p, pane)| (p, pane.current))
            .collect();
        let drag_preview = self.tab_drag_preview;

        // --- text areas: the document + one per tab label --------------------
        for &(_, v) in &shown {
            self.update_line_numbers(v, self.views[v].cursor.line);
            self.update_hint_overlay(v, &editors[self.views[v].doc]);
            self.update_sticky(v, &editors[self.views[v].doc]);
        }
        let (origin_x, origin_y) = self.text_origin();
        let bounds = TextBounds {
            left: 0,
            top: 0,
            right: self.width().ceil() as i32,
            bottom: self.height().ceil() as i32,
        };
        let fg = rgb(self.theme.foreground);
        let mut areas: Vec<TextArea> = Vec::new();
        for &(p, v) in &shown {
            let (pane_x, pane_w) = self.pane_rect(p);
            let (ox, oy) = self.text_origin_of(v);
            let text_left = self.text_left_of(v);
            // A document is clipped to its pane, and below the top chrome,
            // so a line scrolled up past the top never bleeds into the
            // menu/tab bars. It stops at the status bar: a partially
            // visible last row must not draw over it.
            // (And under the lines stuck at its top, if there are any.)
            let stuck = self.sticky_height(v);
            let doc_bounds = TextBounds {
                left: pane_x as i32,
                top: (oy + stuck) as i32,
                right: (pane_x + pane_w) as i32,
                bottom: self.doc_bottom() as i32,
            };
            let view = &self.views[v];
            if stuck > 0.0 {
                areas.push(TextArea {
                    buffer: &view.sticky_buffer,
                    left: text_left,
                    top: oy,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: text_left as i32,
                        top: oy as i32,
                        right: (pane_x + pane_w - self.view_right_gutter(v)) as i32,
                        bottom: (oy + stuck) as i32,
                    },
                    default_color: fg,
                    custom_glyphs: &[],
                });
            }
            areas.push(TextArea {
                buffer: &view.text_buffer,
                left: ox,
                top: oy,
                scale: 1.0,
                // Text scrolled sideways disappears under the line
                // numbers and the scrollbar.
                bounds: TextBounds {
                    left: text_left as i32,
                    right: (pane_x + pane_w - self.view_right_gutter(v)) as i32,
                    ..doc_bounds
                },
                default_color: fg,
                custom_glyphs: &[],
            });
            // The inlay hints, in the gaps left for them.
            if !view.hint_key.is_empty() {
                areas.push(TextArea {
                    buffer: &view.hint_buffer,
                    left: ox,
                    top: oy + view.hint_top,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: text_left as i32,
                        right: (pane_x + pane_w - self.view_right_gutter(v)) as i32,
                        ..doc_bounds
                    },
                    default_color: fg,
                    custom_glyphs: &[],
                });
            }
            // Line numbers: left of the document, aligned row-for-row.
            // (Not for a picture.)
            if view.picture.is_none() {
                areas.push(TextArea {
                    buffer: &view.line_number_buffer,
                    left: text_left - view.line_number_width,
                    top: oy + view.line_number_top,
                    scale: 1.0,
                    bounds: doc_bounds,
                    default_color: fg,
                    custom_glyphs: &[],
                });
            }
        }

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
        for hit in &self.tab_hit_rects {
            let Some(buf) = self.tab_buffers.get(hit.index) else {
                continue;
            };
            // The tab each pane shows is bright, the others dimmed.
            let current = shown.iter().any(|(_, v)| *v == hit.index);
            areas.push(TextArea {
                buffer: buf,
                left: hit.label_x + TAB_PADDING_X,
                top: label_top,
                scale: 1.0,
                bounds: TextBounds {
                    left: hit.x as i32,
                    right: (hit.x + hit.w) as i32,
                    ..bounds
                },
                default_color: if current { fg } else { rgb(self.theme.hint) },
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
                // Long names are cut off at the sidebar's edge.
                bounds: TextBounds {
                    left: 0,
                    top: TOP_BAR_HEIGHT as i32,
                    right: (self.sidebar_width - 4.0) as i32,
                    bottom: (self.height() - STATUS_BAR_HEIGHT) as i32,
                },
                default_color: fg,
                custom_glyphs: &[],
            });
        }

        // The terminal's screen, clipped to its panel, and its row of tabs.
        if let (Some((tx, ty)), Some((px, py, pw, _))) =
            (self.terminal_tabs_origin(), self.terminal_rect())
        {
            areas.push(TextArea {
                buffer: &self.terminal.tab_buffer,
                left: tx,
                top: ty,
                scale: 1.0,
                bounds: TextBounds {
                    left: px as i32,
                    top: py as i32,
                    right: (px + pw) as i32,
                    bottom: (py + crate::view::terminal::TAB_ROW_HEIGHT) as i32,
                },
                default_color: fg,
                custom_glyphs: &[],
            });
        }
        if let (Some((tx, ty)), Some((px, py, pw, ph))) =
            (self.terminal_origin(), self.terminal_rect())
        {
            let py = py + crate::view::terminal::TAB_ROW_HEIGHT;
            let ph = ph - crate::view::terminal::TAB_ROW_HEIGHT;
            areas.push(TextArea {
                buffer: &self.terminal.buffer,
                left: tx,
                top: ty,
                scale: 1.0,
                bounds: TextBounds {
                    left: px as i32,
                    top: py as i32,
                    right: (px + pw) as i32,
                    bottom: (py + ph) as i32,
                },
                default_color: rgb(terminal_palette().foreground),
                custom_glyphs: &[],
            });
        }

        // Status bar text: the diagnostic message under the cursor, if any.
        if !self.status_message.is_empty() {
            areas.push(TextArea {
                buffer: &self.status_buffer,
                left: self.status_text_left(),
                top: self.height() - STATUS_BAR_HEIGHT + 4.0,
                scale: 1.0,
                bounds,
                default_color: fg,
                custom_glyphs: &[],
            });
        }

        // The buttons at the status bar's ends: bright while what they
        // show is showing.
        for (index, left, top, on) in self.button_places() {
            let color = if on { fg } else { rgb(self.theme.hint) };
            areas.push(TextArea {
                buffer: &self.bar_labels.buttons[index].buffer,
                left,
                top,
                scale: 1.0,
                bounds,
                default_color: color,
                custom_glyphs: &[],
            });
        }

        // The version, at the menu bar's right end (unless the window is
        // too narrow for it beside the menus). With lighted's own title
        // bar, the window's buttons come after it and the window's title
        // is in the middle; when there is no room for both, the title is
        // kept.
        let (version_left, version_top) = self.version_origin();
        let menus_end = self.menu_hit_rects.last().map_or(0.0, |r| r.x + r.w);
        let mut show_version = version_left > menus_end + PADDING;
        if let Some(bar) = &self.title_bar {
            let title = match self.title_left(version_left).filter(|_| show_version) {
                Some(left) => Some(left),
                None => {
                    show_version = false;
                    self.title_left(self.title_bar_end())
                }
            };
            if let Some(left) = title {
                areas.push(TextArea {
                    buffer: &bar.title.buffer,
                    left,
                    top: version_top,
                    scale: 1.0,
                    bounds,
                    default_color: rgb(self.theme.hint),
                    custom_glyphs: &[],
                });
            }
            for (button, left) in self.window_buttons() {
                if button != WindowButton::Close {
                    continue;
                }
                let hovered = bar.hover == Some(WindowButton::Close);
                areas.push(TextArea {
                    buffer: &bar.close.buffer,
                    left: left + (BUTTON_WIDTH - bar.close.width) / 2.0,
                    top: (MENU_BAR_HEIGHT - bar.close.buffer.metrics().line_height) / 2.0,
                    scale: 1.0,
                    bounds,
                    default_color: if hovered {
                        glyphon::Color::rgb(255, 255, 255)
                    } else {
                        fg
                    },
                    custom_glyphs: &[],
                });
            }
        }
        if show_version {
            areas.push(TextArea {
                buffer: &self.bar_labels.version.buffer,
                left: version_left,
                top: version_top,
                scale: 1.0,
                bounds,
                default_color: rgb(self.theme.hint),
                custom_glyphs: &[],
            });
        }

        // The branch, at the status bar's right end.
        if let Some(left) = self.branch_left() {
            areas.push(TextArea {
                buffer: &self.branch_buffer,
                left,
                top: self.height() - STATUS_BAR_HEIGHT + 4.0,
                scale: 1.0,
                bounds,
                default_color: rgb(self.theme.hint),
                custom_glyphs: &[],
            });
        }

        // Everything above is laid out in logical pixels; the zoom factor
        // turns that into the physical pixels glyphon works in.
        for area in &mut areas {
            zoom_area(area, self.scale());
        }

        // Shape + rasterize any dirty glyphs into the atlas.
        let prepared = {
            let (device, queue, viewport) = (&self.device, &self.queue, &self.viewport);
            let mut parts = (
                &mut self.text_renderer,
                &mut self.font_system,
                &mut self.atlas,
                &mut self.swash_cache,
            );
            prepare_making_room(
                &mut parts,
                |(renderer, fonts, atlas, cache)| {
                    let areas = areas.iter().cloned();
                    renderer.prepare(device, queue, fonts, atlas, viewport, areas, cache)
                },
                |(_, _, atlas, _)| atlas.trim(),
            )
        };
        if prepared.is_err() {
            // (More glyphs in one frame than the atlas holds: the text
            // stays as the last frame had it.)
            eprintln!("lighted: the glyph atlas is full");
        }

        // --- geometry: cursor + selection, in screen space -------------------
        let cursor_pos = self.views[self.active]
            .text_buffer
            .cursor_position(&Cursor::new(self.cursor_line, self.cursor_index))
            .unwrap_or((0.0, 0.0));
        let mut selection_rects = Vec::new();
        for &(_, v) in &shown {
            let view = &self.views[v];
            selection_rects.extend(self.selection_rects(v, view.anchor, view.cursor));
        }
        // The additional cursors (of the document being typed into) and
        // their selections.
        let extras = &editors[self.active_doc()].extras;
        let mut extra_cursors = Vec::new();
        for (cursor, anchor) in extras {
            selection_rects.extend(self.selection_rects(self.active, *anchor, *cursor));
            let at = self.views[self.active]
                .text_buffer
                .cursor_position(&Cursor::new(cursor.line, cursor.index));
            if let Some((x, y)) = at {
                extra_cursors.push((origin_x + x, origin_y + y));
            }
        }

        // The bracket at the cursor and the one it pairs with.
        let bracket_rects: Vec<_> = self
            .bracket_pair(&editors[self.active_doc()])
            .into_iter()
            .flat_map(|(a, b)| [a, b])
            .flat_map(|at| {
                let end = Cursor::new(at.line, at.index + 1);
                self.selection_rects(self.active, at, end)
            })
            .collect();

        // Build the vertex buffer. Draw order matters:
        //   [tab bar + selections]  -> behind the text
        //   [cursor]                -> in front of the text
        let w = self.width();
        let mut vertices: Vec<RectVertex> = Vec::new();

        // Top chrome: menu bar + tab bar + separators. All derived from the
        // theme background so light themes get light chrome.
        let bg = self.theme.background;
        let chrome = shade(bg, 0.85);
        let title_chrome = if self.title_bar.is_some() {
            if self.theme.is_dark() {
                shade(bg, 1.35)
            } else {
                shade(bg, 0.9)
            }
        } else {
            chrome
        };
        let tab_inactive = if self.theme.is_dark() {
            shade(bg, 1.1)
        } else {
            // Brightening an already light background clamps to white. Keep
            // inactive tabs just below the background so active tabs stand out.
            shade(bg, 0.95)
        };
        let tab_active = shade(bg, 1.35);
        let separator = shade(bg, 1.6);
        // The line along the top of the tab with the keyboard, and of the
        // showing terminal's: a gray between the text and the background.
        let tab_line = {
            let (fg, bg) = (rgba(self.theme.foreground), rgba(bg));
            let mix = |i: usize| bg[i] + (fg[i] - bg[i]) * 0.45;
            [mix(0), mix(1), mix(2), 1.0]
        };
        let drag_color = {
            let fg = rgba(self.theme.foreground);
            [fg[0], fg[1], fg[2], 0.22]
        };
        let drag_line = {
            let mut fg = rgba(self.theme.foreground);
            fg[3] = 0.9;
            fg
        };
        // The terminal window has its own dark palette in every editor theme.
        // Its row of tabs continues to follow the editor theme.
        let terminal_colors = terminal_palette();
        let terminal_fg = terminal_colors.foreground;
        let terminal_panel = shade(terminal_colors.background, 0.7);

        // Menu bar background + bottom separator; highlight the open title.
        // A custom title bar gets a slightly different theme-derived shade.
        push_rect(&mut vertices, 0.0, 0.0, w, MENU_BAR_HEIGHT, title_chrome);
        push_rect(&mut vertices, 0.0, MENU_BAR_HEIGHT - 1.0, w, 1.0, separator);
        // The window's buttons in lighted's own title bar: the one under
        // the mouse highlighted (close in red, as desktops have it).
        if let Some(bar) = &self.title_bar {
            for (button, left) in self.window_buttons() {
                if bar.hover == Some(button) {
                    let color = if button == WindowButton::Close {
                        [0.77, 0.17, 0.11, 1.0]
                    } else {
                        tab_active
                    };
                    push_rect(
                        &mut vertices,
                        left,
                        0.0,
                        BUTTON_WIDTH,
                        MENU_BAR_HEIGHT - 1.0,
                        color,
                    );
                }
                for (x, y, w, h) in self.window_button_icon(button, left) {
                    push_rect(&mut vertices, x, y, w, h, rgba(self.theme.foreground));
                }
            }
        }
        // A hovered title gets a fainter highlight than the open one.
        if let Some(hi) = self.menu_hover.0
            && self.open_menu != Some(hi)
            && let Some(title) = self.menu_hit_rects.get(hi).copied()
        {
            push_rect(
                &mut vertices,
                title.x,
                0.0,
                title.w,
                MENU_BAR_HEIGHT - 1.0,
                tab_inactive,
            );
        }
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
            let dragged = drag_preview.is_some_and(|preview| match preview.drag {
                TabDrag::Editor { view, .. } => view == hit.index,
                TabDrag::Terminal { .. } => false,
            });
            let color = if shown.iter().any(|(_, v)| *v == hit.index) {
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
            // A line along its top marks the tab with the keyboard (with
            // several panes, the one of the pane that has it).
            if hit.index == self.active {
                push_rect(&mut vertices, hit.x, MENU_BAR_HEIGHT, hit.w, 2.0, tab_line);
            }
            if dragged {
                push_rect(
                    &mut vertices,
                    hit.x,
                    MENU_BAR_HEIGHT,
                    hit.w,
                    TAB_BAR_HEIGHT,
                    drag_color,
                );
                push_rect(&mut vertices, hit.x, MENU_BAR_HEIGHT, hit.w, 2.0, drag_line);
                push_rect(
                    &mut vertices,
                    hit.x,
                    TOP_BAR_HEIGHT - 2.0,
                    hit.w,
                    2.0,
                    drag_line,
                );
            }
        }
        if let Some(preview) = drag_preview
            && let TabDrag::Editor { view, .. } = preview.drag
            && let Some(TabDropTarget::Editor { pane, x, .. }) = preview.target
        {
            let source_pane = self
                .panes
                .list
                .iter()
                .position(|pane| pane.tabs.contains(&view))
                .unwrap_or(pane);
            let (pane_x, pane_w) = self.pane_rect(pane);
            if source_pane != pane {
                push_rect(
                    &mut vertices,
                    pane_x,
                    MENU_BAR_HEIGHT,
                    pane_w,
                    TAB_BAR_HEIGHT,
                    drag_color,
                );
            }
            push_rect(
                &mut vertices,
                x,
                MENU_BAR_HEIGHT + 2.0,
                2.0,
                TAB_BAR_HEIGHT - 4.0,
                drag_line,
            );
        }
        push_rect(&mut vertices, 0.0, TOP_BAR_HEIGHT - 1.0, w, 1.0, separator);
        // A line between neighbouring panes, tab bar included.
        for &(p, _) in shown.iter().skip(1) {
            let (pane_x, _) = self.pane_rect(p);
            push_rect(
                &mut vertices,
                pane_x,
                MENU_BAR_HEIGHT,
                1.0,
                self.doc_bottom() - MENU_BAR_HEIGHT,
                separator,
            );
        }

        // Sidebar background + separator (when open).
        if self.sidebar_open {
            push_rect(
                &mut vertices,
                0.0,
                TOP_BAR_HEIGHT,
                self.sidebar_width,
                self.height() - TOP_BAR_HEIGHT,
                chrome,
            );
            push_rect(
                &mut vertices,
                self.sidebar_width - 1.0,
                TOP_BAR_HEIGHT,
                1.0,
                self.height() - TOP_BAR_HEIGHT,
                separator,
            );
            // Highlight the selected row while the sidebar is focused.
            if self.sidebar_focused
                && self.sidebar_selected < self.sidebar_entries.len()
                && (self.sidebar_top..self.sidebar_top + self.sidebar_visible_rows())
                    .contains(&self.sidebar_selected)
            {
                let ry = TOP_BAR_HEIGHT
                    + PADDING
                    + (self.sidebar_selected - self.sidebar_top) as f32 * SIDEBAR_LINE_HEIGHT;
                push_rect(
                    &mut vertices,
                    0.0,
                    ry,
                    self.sidebar_width,
                    SIDEBAR_LINE_HEIGHT,
                    [0.23, 0.38, 0.7, 0.5],
                );
            }
        }

        // PDF pages not drawn yet: blank paper.
        for &(x, y, w, h) in &pictures.blanks {
            push_rect(&mut vertices, x, y, w, h, [1.0, 1.0, 1.0, 1.0]);
        }

        // Code blocks of a Markdown preview: a tinted background.
        for &(_, v) in &shown {
            for (rx, ry, rw, rh) in self.preview_code_rects(v) {
                push_rect(&mut vertices, rx, ry, rw, rh, tab_inactive);
            }
        }

        // A diff's added and removed lines: tinted green and red.
        for &(_, v) in &shown {
            for ((rx, ry, rw, rh), added) in self.diff_rects(v) {
                let theme = &self.theme;
                let mut color = rgba(if added { theme.created } else { theme.deleted });
                color[3] = 0.2;
                push_rect(&mut vertices, rx, ry, rw, rh, color);
            }
        }

        // Indent guides, behind the selections; those of the cursor's
        // block brighter.
        if self.indent_guides {
            let fg = self.theme.foreground;
            let faded = |share: f32| {
                let mut color = rgba(fg);
                color[3] = share;
                color
            };
            let guide = self.theme.indent_guide.map_or(faded(0.12), rgba);
            let active = self.theme.indent_guide_active.map_or(faded(0.3), rgba);
            let width = crate::editor::indent_width();
            for &(_, v) in &shown {
                let view = &self.views[v];
                let lines = editors[view.doc].lines();
                let cursor_line = (v == self.active).then_some(self.cursor_line);
                for ((rx, ry, rw, rh), lit) in self.indent_guide_rects(v, lines, cursor_line, width)
                {
                    push_rect(
                        &mut vertices,
                        rx,
                        ry,
                        rw,
                        rh,
                        if lit { active } else { guide },
                    );
                }
            }
        }

        // Selections (translucent blue, behind the text).
        for (rx, ry, rw, rh) in &selection_rects {
            push_rect(&mut vertices, *rx, *ry, *rw, *rh, [0.23, 0.38, 0.7, 0.6]);
        }

        // Where lines are folded away: three dots in a box.
        let mut fold_color = rgba(self.theme.foreground);
        for &(_, v) in &shown {
            for mark in self.fold_marks(v) {
                for (i, (rx, ry, rw, rh)) in mark.into_iter().enumerate() {
                    fold_color[3] = if i == 0 { 0.14 } else { 0.75 };
                    push_rect(&mut vertices, rx, ry, rw, rh, fold_color);
                }
            }
        }

        // The line numbers of a fold's first line and of the line after it:
        // a band behind them (a click there opens the fold).
        let mut fold_number_color = rgba(self.theme.info);
        fold_number_color[3] = 0.3;
        for &(_, v) in &shown {
            for (rx, ry, rw, rh) in self.fold_number_rects(v) {
                push_rect(&mut vertices, rx, ry, rw, rh, fold_number_color);
            }
        }

        // The bracket pair at the cursor: a tint and a line underneath.
        let mut bracket_color = rgba(self.theme.foreground);
        for (rx, ry, rw, rh) in &bracket_rects {
            bracket_color[3] = 0.16;
            push_rect(&mut vertices, *rx, *ry, *rw, *rh, bracket_color);
            bracket_color[3] = 0.7;
            push_rect(&mut vertices, *rx, ry + rh - 1.0, *rw, 1.0, bracket_color);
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
        let doc_bottom = self.doc_bottom();
        for &(_, v) in &shown {
            let (ox, oy) = (self.text_left_of(v), TOP_BAR_HEIGHT + PADDING);
            let view = &self.views[v];
            for &line in &view.gutter_lines {
                if view.folds.hidden(line) {
                    continue;
                }
                let Some((_, line_top)) = view.text_buffer.cursor_position(&Cursor::new(line, 0))
                else {
                    continue; // not shaped (culled by scroll) — skip
                };
                let y = oy + line_top + 2.0;
                if y + self.line_height < oy || y > doc_bottom {
                    continue; // scrolled out of view
                }
                push_rect(
                    &mut vertices,
                    ox - 10.0,
                    y,
                    4.0,
                    self.line_height - 4.0,
                    gutter_color,
                );
            }
        }

        for &(_, v) in &shown {
            // Diagnostic underlines (Phase 3d): a thin colored bar under
            // each diagnostic range, colored by severity.
            for (rx, ry, rw, rh, color) in self.diagnostic_rects(v, &editors[self.views[v].doc]) {
                push_rect(&mut vertices, rx, ry, rw, rh, color);
            }

            // The minimap, left of the scrollbar.
            for ((rx, ry, rw, rh), color) in self.minimap_rects(v, &editors[self.views[v].doc]) {
                push_rect(&mut vertices, rx, ry, rw, rh, color);
            }

            // Vertical scrollbar (Phase 4h): right edge of the pane, drawn
            // only when the document overflows the viewport. The thumb
            // brightens while hovered or dragged.
            if let Some((sb_x, _track_y, thumb_y, thumb_h)) =
                self.scrollbar_geometry(v, editors[self.views[v].doc].lines().len())
            {
                let dragged = self.scrollbar_drag.is_some_and(|(idx, _)| idx == v);
                let hovered = self.last_mouse.is_some_and(|(mx, my)| {
                    mx >= sb_x
                        && mx < sb_x + SCROLLBAR_WIDTH
                        && my >= thumb_y
                        && my <= thumb_y + thumb_h
                });
                let mut thumb = rgba(self.theme.foreground);
                thumb[3] = if dragged || hovered { 0.40 } else { 0.22 };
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
        }

        // The lines stuck at the top of a pane: on a ground of their own,
        // over whatever is marked in the rows beneath, with a line under.
        for &(_, v) in &shown {
            if let Some((x, y, w, h)) = self.sticky_rect(v) {
                push_rect(&mut vertices, x, y, w, h, rgba(self.theme.background));
                let mut line = rgba(self.theme.foreground);
                line[3] = 0.04;
                push_rect(&mut vertices, x, y, w, h, line);
                line[3] = 0.2;
                push_rect(&mut vertices, x, y + h - 1.0, w, 1.0, line);
            }
        }

        // Terminal panel: its window keeps its dark palette rather than
        // following the editor theme, while its row of tabs keeps the
        // theme's colors. The cells with a background of their own and the
        // cursor's cell — solid while the terminal has the keyboard, faint
        // otherwise — are drawn over it.
        if let Some((px, py, pw, ph)) = self.terminal_rect() {
            push_rect(&mut vertices, px, py, pw, ph, terminal_panel);
            let row = crate::view::terminal::TAB_ROW_HEIGHT;
            push_rect(&mut vertices, px, py, pw, row, shade(bg, 0.85));
            // The showing terminal's tab lit as a document's is, with a
            // line along its top.
            if let Some((tx, ty, tw, th)) = self.terminal_active_tab() {
                push_rect(&mut vertices, tx, ty, tw, th, tab_active);
                push_rect(&mut vertices, tx, ty, tw, 2.0, tab_line);
            }
            if let Some(preview) = drag_preview
                && let TabDrag::Terminal { index, .. } = preview.drag
                && let Some((drag_x, drag_y, drag_w, drag_h)) = self.terminal_tab_rect(index)
            {
                push_rect(&mut vertices, drag_x, drag_y, drag_w, drag_h, drag_color);
                push_rect(&mut vertices, drag_x, drag_y, drag_w, 2.0, drag_line);
                push_rect(
                    &mut vertices,
                    drag_x,
                    drag_y + drag_h - 2.0,
                    drag_w,
                    2.0,
                    drag_line,
                );
            }
            if let Some(TabDropTarget::Terminal { x, .. }) =
                drag_preview.and_then(|preview| preview.target)
            {
                push_rect(&mut vertices, x, py + 2.0, 2.0, row - 4.0, drag_line);
            }
            push_rect(&mut vertices, px, py, pw, 1.0, separator);
            for ((rx, ry, rw, rh), color) in self.terminal_backgrounds() {
                push_rect(&mut vertices, rx, ry, rw, rh, rgba(color));
            }
            for (rx, ry, rw, rh) in self.terminal_selection_rects() {
                push_rect(&mut vertices, rx, ry, rw, rh, [0.23, 0.38, 0.7, 0.6]);
            }
            for (rx, ry, rw, rh) in self.terminal_link_rects() {
                push_rect(&mut vertices, rx, ry, rw, rh, rgba(terminal_fg));
            }
            if let Some((rx, ry, rw, rh)) = self.terminal_cursor() {
                let mut color = rgba(terminal_fg);
                color[3] = if self.terminal.focused { 0.55 } else { 0.2 };
                push_rect(&mut vertices, rx, ry, rw, rh, color);
            }
        }

        // Status bar background (bottom strip) + top border. Behind the text
        // range: the status message rides the glyphon pass on top of it.
        // While it asks a question (the unsaved-changes prompt) the bar is
        // tinted with the theme's warning color, under a line of it.
        let h = self.height();
        let asking = self.notice_asks && self.notice.is_some();
        // A notice to act on (a missing language server's) is tinted in
        // the theme's info color.
        let tinted = |color| {
            let mut tint = rgba(color);
            for (channel, base) in tint.iter_mut().zip(chrome).take(3) {
                *channel = *channel * 0.3 + base * 0.7;
            }
            tint
        };
        let (bar, line, line_h) = if asking {
            (tinted(self.theme.warning), rgba(self.theme.warning), 2.0)
        } else if self.notice_copies().is_some() {
            (tinted(self.theme.info), rgba(self.theme.info), 2.0)
        } else {
            (chrome, separator, 1.0)
        };
        push_rect(
            &mut vertices,
            0.0,
            h - STATUS_BAR_HEIGHT,
            w,
            STATUS_BAR_HEIGHT,
            bar,
        );
        push_rect(&mut vertices, 0.0, h - STATUS_BAR_HEIGHT, w, line_h, line);
        // The drawn buttons, bright while what they show is showing.
        for button in [BarButton::Files, BarButton::Changes] {
            let color = if self.button_on(button) {
                rgba(self.theme.foreground)
            } else {
                rgba(self.theme.hint)
            };
            for (x, y, w, h) in self.icon(button) {
                push_rect(&mut vertices, x, y, w, h, color);
            }
        }

        // Everything above is drawn *behind* the text; everything below is
        // drawn *in front of* it (and, for the dropdown, above the text but
        // below the dropdown's own item text).
        let behind_text = vertices.len();

        // The cursor bar (drawn in front of the text), in the theme's
        // foreground so it stays visible on light themes too. (A preview
        // cannot be typed into: no cursor.)
        let cursor_rect = (
            origin_x + cursor_pos.0,
            origin_y + cursor_pos.1,
            CURSOR_WIDTH,
            self.line_height,
        );
        // (Scrolled out sideways, it is not drawn either.)
        let cursor_x = cursor_rect.0;
        let text_left = self.text_left_of(self.active);
        let (pane_x, pane_w) = self.pane_rect(self.focused_pane());
        let gutter = self.view_right_gutter(self.active);
        let in_view = cursor_x >= text_left - 1.0 && cursor_x <= pane_x + pane_w - gutter + 1.0;
        let typing_here = !self.terminal.focused;
        let right = pane_x + pane_w - gutter + 1.0;
        // (Nor under the lines stuck at the top.)
        let below = origin_y + self.sticky_height(self.active);
        let in_view = in_view && cursor_rect.1 >= below;
        let typable = self.views[self.active].preview_code.is_none()
            && self.views[self.active].picture.is_none();
        if typable && in_view && typing_here {
            let (x, y, w, h) = cursor_rect;
            push_rect(&mut vertices, x, y, w, h, rgba(self.theme.foreground));
        }
        if typing_here {
            for (x, y) in extra_cursors {
                if x >= text_left - 1.0 && x <= right && y < self.doc_bottom() && y >= below {
                    let color = rgba(self.theme.foreground);
                    push_rect(&mut vertices, x, y, CURSOR_WIDTH, self.line_height, color);
                }
            }
        }

        // The accent being typed: a box over the text at the cursor, in
        // the background's color, underlined, with the cursor after it
        // (its text is drawn in the overlay pass).
        if let Some((x, y, w, h)) = self.preedit_rect() {
            let fg = rgba(self.theme.foreground);
            push_rect(
                &mut vertices,
                x,
                y,
                w + CURSOR_WIDTH,
                h,
                rgba(self.theme.background),
            );
            push_rect(&mut vertices, x, y + h - 2.0, w, 1.0, fg);
            push_rect(&mut vertices, x + w, y, CURSOR_WIDTH, h, fg);
        }

        // Dropdown menu (when open): background box + border + hover highlight,
        // on top of the document text; its item text rides a second glyphon
        // pass after this range.
        if let (Some((bx, by, bw, bh)), items) = self.dropdown_geometry() {
            push_rect(&mut vertices, bx, by, bw, bh, chrome);
            push_rect(&mut vertices, bx, by, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by + bh - 1.0, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by, 1.0, bh, separator);
            push_rect(&mut vertices, bx + bw - 1.0, by, 1.0, bh, separator);
            if let Some(i) = self.menu_hover.1
                && i < items.len()
            {
                let (ix, iy, iw, ih) = items[i];
                push_rect(&mut vertices, ix, iy, iw, ih, tab_active);
            }
        }

        // Command palette (when open): same treatment as the dropdown — box,
        // border, a separator under the input row, and the selected row.
        if let Some(((bx, by, bw, bh), items)) = self.palette_geometry() {
            push_rect(&mut vertices, bx, by, bw, bh, chrome);
            push_rect(&mut vertices, bx, by, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by + bh - 1.0, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by, 1.0, bh, separator);
            push_rect(&mut vertices, bx + bw - 1.0, by, 1.0, bh, separator);
            let input_bottom = by + 4.0 + crate::view::layout::MENU_ROW_HEIGHT;
            push_rect(&mut vertices, bx, input_bottom - 1.0, bw, 1.0, separator);
            if let Some(palette) = self.palette.as_ref()
                && let Some((ix, iy, iw, ih)) =
                    items.get(palette.selected.saturating_sub(palette.top))
            {
                push_rect(&mut vertices, ix + 1.0, *iy, iw - 2.0, *ih, tab_active);
            }
            for (rx, ry, rw, rh) in self.palette_selection_rects() {
                push_rect(&mut vertices, rx, ry, rw, rh, [0.23, 0.38, 0.7, 0.6]);
            }
            if let Some((rx, ry, rw, rh)) = self.palette_caret_rect() {
                push_rect(&mut vertices, rx, ry, rw, rh, rgba(self.theme.foreground));
            }
        }

        // Completion popup (when open): box, border and the selected row.
        if let Some(((bx, by, bw, bh), rows)) = self.completion_geometry() {
            push_rect(&mut vertices, bx, by, bw, bh, chrome);
            push_rect(&mut vertices, bx, by, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by + bh - 1.0, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by, 1.0, bh, separator);
            push_rect(&mut vertices, bx + bw - 1.0, by, 1.0, bh, separator);
            if let Some(completion) = self.completion.as_ref()
                && let Some((ix, iy, iw, ih)) =
                    rows.get(completion.selected.saturating_sub(completion.top))
            {
                push_rect(&mut vertices, ix + 1.0, *iy, iw - 2.0, *ih, tab_active);
            }
        }

        // Hover popup (when open): box and border.
        if let Some((bx, by, bw, bh)) = self.hover_rect() {
            push_rect(&mut vertices, bx, by, bw, bh, chrome);
            push_rect(&mut vertices, bx, by, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by + bh - 1.0, bw, 1.0, separator);
            push_rect(&mut vertices, bx, by, 1.0, bh, separator);
            push_rect(&mut vertices, bx + bw - 1.0, by, 1.0, bh, separator);
        }

        // Without the system's title bar there is no frame either: a thin
        // border sets the window off from what is behind it. (A Mac keeps
        // its frame; Windows draws a shadow and a border.)
        let framed = cfg!(any(target_os = "macos", windows));
        if self.title_bar.is_some() && !self.window.is_maximized() && !framed {
            let h = self.height();
            push_rect(&mut vertices, 0.0, 0.0, w, 1.0, separator);
            push_rect(&mut vertices, 0.0, h - 1.0, w, 1.0, separator);
            push_rect(&mut vertices, 0.0, 0.0, 1.0, h, separator);
            push_rect(&mut vertices, w - 1.0, 0.0, 1.0, h, separator);
        }

        // Upload this frame's geometry + viewport uniforms.
        self.ensure_vertex_capacity(vertices.len());
        self.queue
            .write_buffer(&self.rect_vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        let viewport_uniforms = RectUniforms {
            viewport: [w, self.height()],
            pad: [0.0, 0.0],
        };
        self.queue.write_buffer(
            &self.rect_uniform_buffer,
            0,
            bytemuck::bytes_of(&viewport_uniforms),
        );

        if self.graphics_lost {
            return;
        }
        // Acquire the next swapchain image. (A picture is drawn into as it
        // is, and has nothing to present.)
        let (frame, texture) = match &self.surface {
            #[cfg(test)]
            Target::Picture(texture) => (None, texture.clone()),
            Target::Window(surface) => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => {
                    let texture = frame.texture.clone();
                    (Some(frame), texture)
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    self.window.request_redraw();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    self.surface.configure(&self.device, &self.surface_config);
                    self.window.request_redraw();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    // (Given back first: configuring the surface while its
                    // frame is out is an error, which wgpu makes a panic.)
                    drop(frame);
                    self.surface.configure(&self.device, &self.surface_config);
                    self.window.request_redraw();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    let surface = self
                        .window
                        .winit()
                        .cloned()
                        .map(|window| self.instance.create_surface(window));
                    match surface {
                        Some(Ok(surface)) => {
                            self.surface = Target::Window(surface);
                            self.surface.configure(&self.device, &self.surface_config);
                            self.window.request_redraw();
                        }
                        _ => self.graphics_lost(),
                    }
                    return;
                }
                // (What a lost device comes as: a driver updated or reset, a
                // remote session taking the display, a GPU unplugged.)
                wgpu::CurrentSurfaceTexture::Validation => {
                    self.graphics_lost();
                    return;
                }
            },
        };

        // Overlay text — the open dropdown's items, the command palette's
        // rows, the completion or the hover popup — drawn on top of the
        // overlay's background. It has its own renderer, prepared before the
        // pass: preparing the main renderer a second time could replace the
        // vertex buffer the first text draw already recorded.
        let hover_text = self.hover_text();
        let preedit = self.preedit_rect();
        let completion = self.completion_text_origin();
        let overlay = match (self.dropdown_geometry(), self.palette_text_origin()) {
            ((Some((bx, by, _, _)), _), _) => {
                Some((&self.dropdown_buffer, bx + MENU_PADDING_X, by + 4.0, bounds))
            }
            (_, Some((px, py))) => Some((&self.palette_buffer, px, py, bounds)),
            // Then the accent being typed (over the text at the cursor),
            // the completion popup, and the hover popup (cut off at its
            // box: it scrolls), the first that is showing.
            _ => preedit
                .map(|(x, y, _, _)| (&self.preedit_buffer, x, y, bounds))
                .or_else(|| {
                    let (cx, cy) = completion?;
                    Some((&self.completion_buffer, cx, cy, bounds))
                })
                .or_else(|| {
                    let ((hx, hy), (cx, cy, cw, ch)) = hover_text?;
                    let clip = TextBounds {
                        left: cx as i32,
                        top: cy as i32,
                        right: (cx + cw) as i32,
                        bottom: (cy + ch) as i32,
                    };
                    Some((&self.hover.as_ref()?.buffer, hx, hy, clip))
                }),
        };
        let has_overlay = if let Some((buffer, left, top, bounds)) = overlay {
            let mut overlay_areas = [TextArea {
                buffer,
                left,
                top,
                scale: 1.0,
                bounds,
                default_color: fg,
                custom_glyphs: &[],
            }];
            zoom_area(&mut overlay_areas[0], self.scale());
            let (device, queue, viewport) = (&self.device, &self.queue, &self.viewport);
            let mut parts = (
                &mut self.overlay_renderer,
                &mut self.font_system,
                &mut self.atlas,
                &mut self.swash_cache,
            );
            let mut trimmed = false;
            let prepared = prepare_making_room(
                &mut parts,
                |(renderer, fonts, atlas, cache)| {
                    let areas = overlay_areas.iter().cloned();
                    renderer.prepare(device, queue, fonts, atlas, viewport, areas, cache)
                },
                |(_, _, atlas, _)| {
                    atlas.trim();
                    trimmed = true;
                },
            );
            // (Room was made after the document's text was prepared: its
            // glyphs are the last to go, but the next frame prepares them
            // again, as in use.)
            if trimmed {
                self.window.request_redraw();
            }
            prepared.is_ok()
        } else {
            false
        };

        self.prepare_pictures(&pictures);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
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

            // 1b) Pictures and PDF pages, in their panes. (Their pipeline
            //     replaces the rectangles'; text binds its own.)
            self.draw_pictures(&mut pass, &pictures);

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

            // 4) Overlay text, prepared above.
            if has_overlay {
                self.overlay_renderer
                    .render(&self.atlas, &self.viewport, &mut pass)
                    .expect("failed to render overlay text");
            }
        }

        self.queue.submit(Some(encoder.finish()));
        if let Some(frame) = frame {
            self.queue.present(frame);
        }
        // NOTE: no `atlas.trim()` here. Trim advances the atlas generation
        // counter, making this frame's glyphs eviction candidates while the
        // submitted commands may still be in flight on the GPU; a later frame
        // needing atlas space would then overwrite rects those draws sample
        // (solid black boxes over text). So the atlas only grows, by the
        // glyphs of every zoom step, display scale and font size used, and
        // of CJK text many: it is trimmed when it is full, and only then
        // (see `prepare_making_room`), rather than that being a panic.
    }

    /// Selection highlight rectangles of view `idx` in screen space, for a
    /// selection from `anchor` to `cursor`. Each entry is (x, y, w, h).
    /// Empty if nothing is selected.
    /// The bracket next to the cursor of the active view (see
    /// `highlight::bracket_near`) and the bracket it pairs with. `None`
    /// while there is a selection, and in a preview.
    fn bracket_pair(&self, editor: &Editor) -> Option<(Cursor, Cursor)> {
        let view = &self.views[self.active];
        if view.preview_code.is_some() || editor.has_selection() || !editor.extras.is_empty() {
            return None;
        }
        let (line, index) = (editor.cursor.line, editor.cursor.index);
        let text = editor.lines().get(line)?;
        let at = crate::highlight::bracket_near(text, index)?;
        // (The syntax tree may be a keystroke behind the text.)
        if view.revision != editor.revision() {
            return None;
        }
        let (other_line, other_index) = view.highlighter.matching_bracket(line, at)?;
        Some((Cursor::new(line, at), Cursor::new(other_line, other_index)))
    }

    pub(crate) fn selection_rects(
        &self,
        idx: usize,
        anchor: Cursor,
        cursor: Cursor,
    ) -> Vec<(f32, f32, f32, f32)> {
        // A collapsed cursor has no selection.
        if (anchor.line, anchor.index) == (cursor.line, cursor.index) {
            return Vec::new();
        }
        // Sort into (start, end) order: the selection may be "backwards"
        // (anchor after the head, e.g. shift+left from mid-line), and
        // `highlight()` expects start <= end.
        let (mut start_line, mut start_index) = (anchor.line, anchor.index);
        let (mut end_line, mut end_index) = (cursor.line, cursor.index);
        if (start_line, start_index) > (end_line, end_index) {
            std::mem::swap(&mut start_line, &mut end_line);
            std::mem::swap(&mut start_index, &mut end_index);
        }
        let start = Cursor::new(start_line, start_index);
        let end = Cursor::new(end_line, end_index);

        let (ox, oy) = self.text_origin_of(idx);
        let mut rects = Vec::new();
        for run in self.views[idx].text_buffer.layout_runs() {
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
                let rect = (ox + x_left, oy + run.line_top, x_width, run.line_height);
                rects.extend(self.clip_to_text(idx, rect));
            }
        }
        rects
    }

    /// Underline rectangles for the diagnostics of view `idx` (Phase 3d).
    /// Each entry: (x, y, w, h, color). LSP character offsets (UTF-16 units)
    /// are converted to byte indices, then to screen x via the text layout.
    pub(crate) fn diagnostic_rects(
        &self,
        idx: usize,
        editor: &Editor,
    ) -> Vec<(f32, f32, f32, f32, [f32; 4])> {
        let (ox, oy) = self.text_origin_of(idx);
        let mut out = Vec::new();
        let max_line = editor.lines().len().saturating_sub(1);
        for d in &editor.diagnostics {
            let color = severity_color(&self.theme, d.severity);
            let start_line = d.start_line.min(max_line);
            let end_line = d.end_line.min(max_line);
            for line in start_line..=end_line {
                if self.views[idx].folds.hidden(line) {
                    continue;
                }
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
                let Some((x0, y)) = self.views[idx]
                    .text_buffer
                    .cursor_position(&Cursor::new(line, sb))
                else {
                    continue;
                };
                let (x1, _) = self.views[idx]
                    .text_buffer
                    .cursor_position(&Cursor::new(line, eb))
                    .unwrap_or((x0, y));
                // Thin bar just below the text baseline area of the line.
                let rect = (
                    ox + x0,
                    oy + y + self.line_height - 3.0,
                    // Some diagnostics (a syntax error "expected
                    // expression") cover no text at all; give those one
                    // character's width so they can be seen.
                    (x1 - x0).max(self.char_width),
                    2.0,
                    color,
                );
                if let Some((rx, ry, rw, rh)) =
                    self.clip_to_text(idx, (rect.0, rect.1, rect.2, rect.3))
                {
                    out.push((rx, ry, rw, rh, rect.4));
                }
            }
        }
        out
    }

    /// Update the status bar to show the message of the diagnostic under the
    /// cursor (if any). Re-shapes only when the message actually changes.
    pub(crate) fn update_status(&mut self, editor: &Editor) {
        // The find bar takes over the status bar while it is open.
        let msg = self
            .notice
            .clone()
            .or_else(|| self.find_status(editor))
            // A tab of changes, or a proposal to review, says what to do.
            .or_else(|| {
                editor.diff.as_ref()?;
                self.review_status.clone()
            })
            .or_else(|| self.question_status.clone())
            // A picture, a PDF or a hex dump says what it is.
            .or_else(|| self.picture_status(editor))
            .unwrap_or_else(|| {
                editor
                    .diagnostics
                    .iter()
                    .find(|d| d.start_line <= self.cursor_line && self.cursor_line <= d.end_line)
                    .map(|d| d.message.lines().next().unwrap_or("").to_string())
                    // Else, a file that is not UTF-8 with `\n` line breaks
                    // says what it is: saving writes it so. A large file
                    // says why it has no colors.
                    .or_else(|| {
                        let large = match (&editor.broken, editor.large) {
                            (Some(_), _) => Some(
                                "A line over 4 MB: shown broken up, read-only \
                                 (Format Document makes it editable)"
                                    .to_string(),
                            ),
                            (None, true) => {
                                Some("Large file: no syntax colors or language server".to_string())
                            }
                            (None, false) => None,
                        };
                        match (editor.format.describe(), large) {
                            (Some(format), Some(large)) => Some(format!("{format} · {large}")),
                            (format, large) => format.or(large),
                        }
                    })
                    .unwrap_or_default()
            });
        // As much as fits before the terminal's button: the rest is cut
        // off, with "…".
        let right = self.status_right() - PADDING / 2.0;
        let char_width = self.char_width * 13.0 / self.font_size;
        let columns = ((right - self.status_text_left()) / char_width).max(1.0) as usize;
        let msg = if msg.chars().count() > columns {
            let mut cut: String = msg.chars().take(columns.saturating_sub(1)).collect();
            cut.push('…');
            cut
        } else {
            msg
        };
        if msg != self.status_message {
            self.status_message = msg;
            // A question is set in bold.
            let weight = if self.notice_asks && self.notice.is_some() {
                glyphon::Weight::BOLD
            } else {
                glyphon::Weight::NORMAL
            };
            self.status_buffer.set_text(
                &self.status_message,
                &Attrs::new().family(Family::Monospace).weight(weight),
                Shaping::Advanced,
                None,
            );
            self.status_buffer
                .shape_until_scroll(&mut self.font_system, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphon::PrepareError::AtlasFull;

    #[test]
    fn a_full_atlas_is_trimmed_and_the_text_prepared_again() {
        // (The state: how often it was prepared, and trimmed.)
        let prepare_with = |room_after_trims: usize| {
            let mut counts = (0, 0);
            let prepared = prepare_making_room(
                &mut counts,
                |(prepared, trimmed)| {
                    *prepared += 1;
                    if *trimmed >= room_after_trims {
                        Ok(())
                    } else {
                        Err(AtlasFull)
                    }
                },
                |(_, trimmed)| *trimmed += 1,
            );
            (prepared, counts)
        };
        // Room: prepared once, nothing trimmed.
        assert_eq!(prepare_with(0), (Ok(()), (1, 0)));
        // Full (it was a panic): trimmed, and prepared again.
        assert_eq!(prepare_with(1), (Ok(()), (2, 1)));
        // Full even so: an error to go on from, after one more try.
        assert_eq!(prepare_with(2), (Err(AtlasFull), (2, 1)));
    }
}
