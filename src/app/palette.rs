//! The palette: typing filters the list, Enter picks the highlighted
//! entry. It lists commands (Ctrl+Shift+P) or the project's files (Ctrl+P).

use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::Application;
use crate::command::{Chord, Command};
use crate::project;
use crate::view::palette::{PaletteChoice, PaletteMode};

impl Application {
    /// Ctrl+Shift+P: open the palette, or close it if it is open.
    pub(crate) fn toggle_palette(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if matches!(&state.palette, Some(p) if matches!(p.mode, PaletteMode::Commands)) {
            state.close_palette();
        } else {
            state.open_palette(PaletteMode::Commands);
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
        let dir = state
            .sidebar_root
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let root = project::project_root(&dir);
        let files = project::list_files(&root);
        state.open_palette(PaletteMode::Files { root, files });
    }

    /// Act on what was picked in the palette.
    fn palette_choose(&mut self, choice: PaletteChoice) {
        match choice {
            PaletteChoice::Command(command) => self.run_command(command),
            PaletteChoice::File(path) if path.is_file() => self.open_file(path),
            PaletteChoice::File(path) => {
                self.notify(format!("{} no longer exists", path.display()));
            }
        }
    }

    /// Keys while the palette is open. It is modal: every key press is
    /// consumed. Returns false when the palette is closed.
    pub(crate) fn palette_key(&mut self, key_event: &KeyEvent) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if state.palette.is_none() {
            return false;
        }
        let PhysicalKey::Code(key_code) = key_event.physical_key else {
            return true;
        };
        let (ctrl, shift, alt) = (
            state.modifiers.control_key(),
            state.modifiers.shift_key(),
            state.modifiers.alt_key(),
        );
        // The palette's own shortcuts close it or switch what it lists;
        // other shortcuts are ignored while it is open.
        let chord = Chord::from_key(
            &key_event.logical_key,
            key_event.physical_key,
            ctrl,
            shift,
            alt,
        );
        match chord.and_then(|c| self.keymap.lookup(&c)) {
            Some(Command::ShowPalette) => {
                self.toggle_palette();
                return true;
            }
            Some(Command::FindFile) => {
                self.toggle_file_finder();
                return true;
            }
            _ => {}
        }
        if ctrl || alt {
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
