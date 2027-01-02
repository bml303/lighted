//! The palette: typing filters the list, Enter picks the highlighted
//! entry. It lists commands (Ctrl+Shift+P), the project's files (Ctrl+P)
//! or the lines matching a project-wide search (Ctrl+Shift+F).

use crate::key::KeyPress;
use glyphon::Cursor;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::Application;
use crate::command::{Chord, Command, Mods};
use crate::line_input::Action;
use crate::project;
use crate::view::WindowState;
use crate::view::layout::visible_rows;
use crate::view::palette::{PaletteChoice, PaletteMode};

/// The project the window is showing: the one the file tree's folder
/// belongs to (see `project::project_root`). None while no folder is
/// open: not the working directory, which may be `/` or a drive.
pub(super) fn project_root_of(state: &WindowState) -> Option<std::path::PathBuf> {
    state.sidebar_root.as_deref().map(project::project_root)
}

/// What Go to File and Find in Files say with no folder open.
const NO_FOLDER: &str = "No folder is open: open one first (Open Folder…)";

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
        let Some(root) = project_root_of(state) else {
            self.notify(NO_FOLDER.to_string());
            return;
        };
        // (Listed on a thread: `load_project`.)
        let mode = PaletteMode::Files {
            root: root.clone(),
            files: Vec::new(),
            loading: true,
        };
        state.open_palette(mode, String::new());
        self.load_project(move || project::Loaded::Files {
            files: project::list_files(&root),
            root,
        });
    }

    /// Have `load` get the project's files ready for the palette on a
    /// thread; `drain_project` gives them to it. Listing them asks git,
    /// and reading them for a search is up to 64 MB off the disk: on the
    /// event loop, Go to File and Find in Files opened that much later,
    /// with the window not answering until then.
    fn load_project(&mut self, load: impl FnOnce() -> project::Loaded + Send + 'static) {
        let (tx, wake) = (self.project_tx.clone(), self.lsp_wakeup.clone());
        // (Without a thread to be had, the palette stays as it is.)
        let _ = std::thread::Builder::new()
            .name("project".into())
            .spawn(move || {
                let _ = tx.send(load());
                if let Some(wake) = wake {
                    let _ = wake.send_event(());
                }
            });
    }

    /// The project's files, listed or read by their thread (see
    /// `load_project`; woken by `user_event`): the palette takes them, if
    /// it is still open on them.
    pub(crate) fn drain_project(&mut self) {
        while let Ok(mut loaded) = self.project_rx.try_recv() {
            // Open documents are searched as they are in their tabs.
            if let project::Loaded::Texts { root, files } = &mut loaded {
                self.search_open_documents(root, files);
            }
            let Some(state) = self.window_state.as_mut() else {
                continue;
            };
            if state
                .palette
                .as_mut()
                .is_some_and(|palette| palette.mode.take(loaded))
            {
                state.palette_refresh();
                state.window.request_redraw();
            }
        }
    }

    /// Give `files`, read from the project at `root`, the text of those
    /// that are open, unsaved changes included.
    fn search_open_documents(&self, root: &std::path::Path, files: &mut [project::SearchFile]) {
        let canonical_root =
            crate::platform::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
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
        let Some(root) = project_root_of(state) else {
            self.notify(NO_FOLDER.to_string());
            return;
        };
        let query = self
            .editors
            .get(state.active_doc())
            .and_then(|editor| editor.selected_text())
            .filter(|text| !text.contains('\n'))
            .unwrap_or_default();
        state.open_palette(
            PaletteMode::Search {
                root: root.clone(),
                files: Vec::new(),
                hits: Vec::new(),
                loading: true,
            },
            query,
        );
        self.load_project(move || project::Loaded::Texts {
            files: project::load_texts(&root, &project::list_files(&root)),
            root,
        });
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
            PaletteChoice::Task(task) => self.confirm_task(task),
            PaletteChoice::RunTask(task) => self.run_task(task),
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
            PaletteChoice::CopyFiles(sources, dir) => self.copy_into_tree(sources, dir, true),
            PaletteChoice::AgentNote(note) => self.send_to_agent(note),
            PaletteChoice::Reject { id, reason } => self.reject_with_reason(id, reason),
            PaletteChoice::Answer { id, text } => self.answer_question(id, text),
            PaletteChoice::Branch { name, create } => self.switch_branch(name, create),
            PaletteChoice::Folder(folder) => self.recent_folder_chosen(folder),
            PaletteChoice::Pack(offer) => self.get_language_pack(offer),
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
    pub(crate) fn palette_key(&mut self, key_event: &KeyPress) -> bool {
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
        let command = chord.and_then(|c| self.keymap.lookup(&c));
        if let Some(command) = command
            && self.palette_command(command)
        {
            return true;
        }
        // Editing what is typed: with the keys that do the same in the
        // document (Ctrl+A or Cmd+A selects all, Ctrl+← or Option+← goes
        // by word …), and the few of the input's own.
        if let Some(command) = command
            && self.palette_clipboard(command)
        {
            return true;
        }
        if let Some(edit) = command
            .and_then(edit_of)
            .or_else(|| input_key(key_code, mods))
        {
            self.palette_edit(edit, mods.shift);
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
            // Named keys that may carry junk `text` on X11.
            KeyCode::Tab => {}
            _ => {
                let text = key_event
                    .text
                    .as_deref()
                    .filter(|t| !t.chars().any(char::is_control));
                if let (Some(text), Some(palette)) = (text, state.palette.as_mut()) {
                    palette.input.insert(text);
                    state.palette_refresh();
                }
            }
        }
        // A search for symbols in the project is the server's to do.
        self.ask_project_symbols();
        true
    }

    /// Cut, Copy or Paste in the palette's input. False for any other
    /// command.
    fn palette_clipboard(&mut self, command: Command) -> bool {
        if !matches!(command, Command::Cut | Command::Copy | Command::Paste) {
            return false;
        }
        let Some(palette) = self.window_state.as_ref().and_then(|s| s.palette.as_ref()) else {
            return true;
        };
        let selected = palette.input.selected_text().to_string();
        if command == Command::Paste {
            // One line: what was on several is put on one.
            let text = self.clipboard().and_then(|c| c.get_text().ok());
            let text = text.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "));
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                self.palette_type(&text);
            }
        } else if !selected.is_empty() && self.set_clipboard(selected) && command == Command::Cut {
            self.palette_type("");
        }
        true
    }

    /// Type `text` into the palette's input, over its selection.
    fn palette_type(&mut self, text: &str) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if let Some(palette) = state.palette.as_mut() {
            palette.input.insert(text);
            state.palette_refresh();
        }
    }

    /// Move in the palette's input or edit it; `extend` (Shift) selects.
    fn palette_edit(&mut self, action: Action, extend: bool) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(palette) = state.palette.as_mut() else {
            return;
        };
        if palette.input.apply(action, extend) {
            state.palette_refresh(); // the matches change with the text
        } else {
            state.palette_rebuild();
        }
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

/// What `command` does in the palette's input, if anything.
fn edit_of(command: Command) -> Option<Action> {
    Some(match command {
        Command::SelectAll => Action::SelectAll,
        Command::WordLeft => Action::WordLeft,
        Command::WordRight => Action::WordRight,
        Command::LineStart | Command::DocumentStart => Action::Start,
        Command::LineEnd | Command::DocumentEnd => Action::End,
        Command::DeleteWordLeft => Action::DeleteWordLeft,
        Command::DeleteToLineStart => Action::DeleteToStart,
        _ => return None,
    })
}

/// The input's own keys, which no command has: the arrows, Home and End,
/// Backspace and Delete, and the word-wise Delete. On a Mac also the
/// Emacs keys its text fields know: Ctrl+A and Ctrl+E to the start and
/// end, Ctrl+B and Ctrl+F back and forward, Ctrl+H and Ctrl+D delete,
/// Ctrl+K deletes to the end.
fn input_key(key: KeyCode, mods: Mods) -> Option<Action> {
    let mac = cfg!(target_os = "macos");
    let word = if mac { mods.alt } else { mods.ctrl };
    let plain = !mods.ctrl && !mods.alt && !mods.cmd;
    Some(match key {
        KeyCode::ArrowLeft if plain => Action::Left,
        KeyCode::ArrowRight if plain => Action::Right,
        KeyCode::Home if plain => Action::Start,
        KeyCode::End if plain => Action::End,
        KeyCode::Backspace if plain => Action::Backspace,
        KeyCode::Delete if plain => Action::Delete,
        // (Also where Shift with them is bound to something else.)
        KeyCode::ArrowLeft if word && !mods.cmd => Action::WordLeft,
        KeyCode::ArrowRight if word && !mods.cmd => Action::WordRight,
        KeyCode::Delete if word && !mods.cmd => Action::DeleteWordRight,
        _ if mac && mods.ctrl && !mods.alt && !mods.cmd => match key {
            KeyCode::KeyA => Action::Start,
            KeyCode::KeyE => Action::End,
            KeyCode::KeyB => Action::Left,
            KeyCode::KeyF => Action::Right,
            KeyCode::KeyH => Action::Backspace,
            KeyCode::KeyD => Action::Delete,
            KeyCode::KeyK => Action::DeleteToEnd,
            _ => return None,
        },
        _ => return None,
    })
}
