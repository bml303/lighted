//! The palette: typing filters the list, Enter picks the highlighted
//! entry. It lists commands (Ctrl+Shift+P), the project's files (Ctrl+P)
//! or the lines matching a project-wide search (Ctrl+Shift+F).

use glyphon::Cursor;
use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::Application;
use crate::command::{Chord, Command, Mods};
use crate::project;
use crate::view::WindowState;
use crate::view::layout::visible_rows;
use crate::view::palette::{PaletteChoice, PaletteMode};

/// The project the window is showing: the one the file tree's folder
/// belongs to (see `project::project_root`).
pub(super) fn project_root_of(state: &WindowState) -> std::path::PathBuf {
    let dir = state
        .sidebar_root
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    project::project_root(&dir)
}

impl Application {
    /// Ctrl+Shift+P: open the palette, or close it if it is open.
    pub(crate) fn toggle_palette(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if matches!(&state.palette, Some(p) if matches!(p.mode, PaletteMode::Commands)) {
            state.close_palette();
        } else {
            state.open_palette(PaletteMode::Commands, String::new());
        }
    }

    /// Ctrl+P: open the file finder, or close it if it is open. It lists
    /// the files of the project the file tree's folder belongs to (see
    /// `project::project_root`).
    pub(crate) fn toggle_file_finder(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if matches!(&state.palette, Some(p) if matches!(p.mode, PaletteMode::Files { .. })) {
            state.close_palette();
            return;
        }
        let root = project_root_of(state);
        let files = project::list_files(&root);
        state.open_palette(PaletteMode::Files { root, files }, String::new());
    }

    /// Ctrl+Shift+F: open the project search, or close it if it is open.
    /// It searches the same files the file finder lists, as they are on
    /// disk — except open documents, which are searched as they are in
    /// their tabs, unsaved changes included. A selection within one line
    /// becomes the query.
    pub(crate) fn toggle_project_search(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if matches!(&state.palette, Some(p) if matches!(p.mode, PaletteMode::Search { .. })) {
            state.close_palette();
            return;
        }
        let root = project_root_of(state);
        let mut files = project::load_texts(&root, &project::list_files(&root));
        let canonical_root = crate::platform::canonicalize(&root).unwrap_or_else(|_| root.clone());
        for editor in &self.editors {
            let relative = editor
                .source
                .as_deref()
                .and_then(|source| crate::platform::canonicalize(source).ok())
                .and_then(|path| Some(path.strip_prefix(&canonical_root).ok()?.to_owned()));
            if let Some(relative) = relative
                && let Some(file) = files
                    .iter_mut()
                    .find(|file| std::path::Path::new(&file.path) == relative)
            {
                file.text = editor.text();
            }
        }
        let query = self
            .editors
            .get(state.active_doc())
            .and_then(|editor| editor.selected_text())
            .filter(|text| !text.contains('\n'))
            .unwrap_or_default();
        state.open_palette(
            PaletteMode::Search {
                root,
                files,
                hits: Vec::new(),
            },
            query,
        );
    }

    /// Select `start..end` on `line` of the active document and scroll it
    /// into view, a third of the way down. Out-of-range positions (the file
    /// changed since it was searched) are clamped.
    pub(crate) fn select_in_active(&mut self, line: usize, start: usize, end: usize) {
        self.select_span_in_active(Cursor::new(line, start), Cursor::new(line, end));
    }

    /// Select from `anchor` to `cursor` (each a line and a byte index) in
    /// the active document, and scroll the start into view a third of the
    /// way down. Out-of-range positions are clamped.
    pub(crate) fn select_span_in_active(&mut self, anchor: Cursor, cursor: Cursor) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let editor = &mut self.editors[state.active_doc()];
        let clamp = |at: Cursor| {
            let line = at.line.min(editor.lines().len() - 1);
            let text = &editor.lines()[line];
            let mut index = at.index.min(text.len());
            while !text.is_char_boundary(index) {
                index -= 1;
            }
            Cursor::new(line, index)
        };
        let (anchor, cursor) = (clamp(anchor), clamp(cursor));
        editor.clear_extras();
        editor.anchor = anchor;
        editor.cursor = cursor;
        let line = anchor.line.min(cursor.line);
        let visible = visible_rows(state.text_viewport_height(), state.line_height);
        let top = line
            .saturating_sub(visible / 3)
            .min(state.views[state.active].max_scroll);
        state.set_scroll_line(state.active, top);
        state.sync_cursor(editor);
        state.views[state.active].text_buffer.shape_until_cursor(
            &mut state.font_system,
            editor.cursor,
            false,
        );
        state.window.request_redraw();
    }

    /// Act on what was picked in the palette.
    fn palette_choose(&mut self, choice: PaletteChoice) {
        match choice {
            PaletteChoice::Command(command) => self.run_command(command),
            PaletteChoice::File(path) if path.is_file() => self.open_file(path),
            PaletteChoice::Location {
                path,
                line,
                start,
                end,
            } if path.is_file() => {
                self.remember_place(); // "go back" returns from the jump
                self.open_file(path);
                self.select_in_active(line, start, end);
            }
            PaletteChoice::Rename(name) => self.rename_to(name),
            PaletteChoice::Action(index) => self.run_code_action(index),
            PaletteChoice::Commit(message) => self.commit(message),
            PaletteChoice::FileName { op, dir, name } => self.file_name_chosen(op, dir, name),
            PaletteChoice::DeleteFile(path) => self.delete_chosen(path),
            PaletteChoice::AgentNote(note) => self.send_to_agent(note),
            PaletteChoice::Reject { id, reason } => self.reject_with_reason(id, reason),
            PaletteChoice::Answer { id, text } => self.answer_question(id, text),
            PaletteChoice::Branch { name, create } => self.switch_branch(name, create),
            PaletteChoice::Symbol {
                path,
                line,
                start,
                end,
            } if path.is_file() => self.goto_symbol(path, line, start, end),
            PaletteChoice::Symbol { path, .. } => {
                self.notify(format!("{} no longer exists", path.display()));
            }
            PaletteChoice::File(path) | PaletteChoice::Location { path, .. } => {
                self.notify(format!("{} no longer exists", path.display()));
            }
        }
    }

    /// The palette's own shortcuts, while it is open: they close it or
    /// switch what it lists. False for any other command (ignored while
    /// the palette is open).
    pub(crate) fn palette_command(&mut self, command: Command) -> bool {
        match command {
            Command::ShowPalette => self.toggle_palette(),
            Command::FindFile => self.toggle_file_finder(),
            Command::FindInFiles => self.toggle_project_search(),
            Command::ShowProblems => self.toggle_problems(),
            _ => return false,
        }
        true
    }

    /// Keys while the palette is open. It is modal: every key press is
    /// consumed. Returns false when the palette is closed.
    pub(crate) fn palette_key(&mut self, key_event: &KeyEvent) -> bool {
        let Some(state) = self.window_state.as_ref() else {
            return false;
        };
        if state.palette.is_none() {
            return false;
        }
        let PhysicalKey::Code(key_code) = key_event.physical_key else {
            return true;
        };
        let mods = Mods::from_state(state.modifiers);
        let (ctrl, alt) = (mods.ctrl, mods.alt);
        // The palette's own shortcuts close it or switch what it lists;
        // other shortcuts are ignored while it is open.
        let chord = Chord::from_event(key_event, mods);
        if let Some(command) = chord.and_then(|c| self.keymap.lookup(&c))
            && self.palette_command(command)
        {
            return true;
        }
        let Some(state) = self.window_state.as_mut() else {
            return true;
        };
        // (Option on a Mac types characters, as `@` on some layouts.)
        if ctrl || mods.cmd || (alt && !cfg!(target_os = "macos")) {
            return true;
        }
        match key_code {
            KeyCode::Escape => state.close_palette(),
            KeyCode::ArrowUp => state.palette_move(-1),
            KeyCode::ArrowDown => state.palette_move(1),
            KeyCode::PageUp => state.palette_move(-5),
            KeyCode::PageDown => state.palette_move(5),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let choice = state.palette_selected();
                state.close_palette();
                if let Some(choice) = choice {
                    self.palette_choose(choice);
                }
            }
            KeyCode::Backspace => {
                if let Some(palette) = state.palette.as_mut() {
                    palette.query.pop();
                }
                state.palette_refresh();
            }
            // Named keys that may carry junk `text` on X11.
            KeyCode::Delete | KeyCode::Tab | KeyCode::Home | KeyCode::End => {}
            _ => {
                let text = key_event
                    .text
                    .as_deref()
                    .filter(|t| !t.chars().any(char::is_control));
                if let (Some(text), Some(palette)) = (text, state.palette.as_mut()) {
                    palette.query.push_str(text);
                    state.palette_refresh();
                }
            }
        }
        // A search for symbols in the project is the server's to do.
        self.ask_project_symbols();
        true
    }

    /// A click while the palette is open: on a row it picks that entry,
    /// anywhere else it closes the palette. Returns false when the palette
    /// is closed (the click is then handled normally).
    pub(crate) fn palette_click(&mut self, x: f32, y: f32) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if state.palette.is_none() {
            return false;
        }
        let choice = state.palette_row_at(x, y).and_then(|row| {
            state.palette_select_row(row);
            state.palette_selected()
        });
        state.close_palette();
        if let Some(choice) = choice {
            self.palette_choose(choice);
        }
        true
    }
}
