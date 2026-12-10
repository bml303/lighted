//! The integrated terminal: starting the shell, showing and hiding the
//! panel, and sending keys its way while it has the keyboard.

use winit::event::KeyEvent;
use winit::keyboard::PhysicalKey;

use crate::app::Application;
use crate::command::{Chord, Command};
use crate::terminal::{Terminal, key_bytes};

/// Commands whose keys still work while the terminal has the keyboard;
/// every other key press belongs to the shell.
const PASS_THROUGH: &[Command] = &[
    Command::ToggleTerminal,
    Command::ShowPalette,
    Command::FindFile,
    Command::FindInFiles,
    Command::ZoomIn,
    Command::ZoomOut,
    Command::ZoomReset,
    Command::NextTab,
    Command::PrevTab,
    Command::Quit,
    // An agent's question and Send to Agent: when the agent runs in this
    // terminal, these are for lighted, not for it.
    Command::AnswerAgent,
    Command::SendToAgent,
];

impl Application {
    /// Ctrl+`: show the terminal and give it the keyboard (starting a
    /// shell if none is running); from the terminal, hide it again. The
    /// shell keeps running while hidden.
    pub(crate) fn toggle_terminal(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if state.terminal.open && !state.terminal.focused {
            state.terminal.focused = true;
            state.sidebar_focused = false;
            state.window.request_redraw();
            return;
        }
        let open = !state.terminal.open;
        state.set_terminal_open(open);
        if !open {
            return;
        }
        state.sidebar_focused = false;
        if let Err(why) = self.show_terminal() {
            self.notify(format!("Could not start a terminal: {why}"));
        }
    }

    /// Show the terminal panel, starting a shell if none is running,
    /// without giving it the keyboard.
    pub(crate) fn show_terminal(&mut self) -> Result<(), String> {
        let Some(state) = self.window_state.as_mut() else {
            return Err("the window is not open".to_string());
        };
        if !state.terminal.open {
            let focused = state.terminal.focused;
            state.set_terminal_open(true);
            state.terminal.focused = focused;
        }
        if self.terminal.is_none() {
            // In the project's folder, as far as we know it.
            let cwd = state
                .sidebar_root
                .clone()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| std::path::PathBuf::from("/"));
            let (rows, cols) = state.terminal_grid();
            let wake = self.lsp_wakeup.clone();
            let wake = move || {
                if let Some(proxy) = &wake {
                    let _ = proxy.send_event(());
                }
            };
            let shell = self.settings.terminal_shell.as_deref();
            match Terminal::spawn(shell, &cwd, rows, cols, wake) {
                Ok(terminal) => self.terminal = Some(terminal),
                Err(err) => {
                    state.set_terminal_open(false);
                    return Err(err);
                }
            }
        }
        self.refresh_terminal();
        Ok(())
    }

    /// Redraw the panel from the terminal's screen.
    pub(crate) fn refresh_terminal(&mut self) {
        if let (Some(state), Some(terminal)) = (self.window_state.as_mut(), self.terminal.as_ref())
        {
            state.set_terminal_screen(terminal.screen());
        }
    }

    /// Take in the shell's output. When the shell has exited, the panel
    /// closes.
    pub(crate) fn drain_terminal(&mut self) {
        let Some(terminal) = self.terminal.as_mut() else {
            return;
        };
        if !terminal.drain() {
            return;
        }
        if terminal.exited {
            self.terminal = None;
            if let Some(state) = self.window_state.as_mut() {
                state.set_terminal_open(false);
            }
            self.sync_runs();
            return;
        }
        self.refresh_terminal();
        self.sync_runs();
    }

    /// Keep the terminal's screen the size of the panel (the window, the
    /// panel, the sidebar or the zoom may have changed).
    pub(crate) fn sync_terminal_size(&mut self) {
        let (Some(state), Some(terminal)) = (self.window_state.as_ref(), self.terminal.as_mut())
        else {
            return;
        };
        if !state.terminal.open {
            return;
        }
        let (rows, cols) = state.terminal_grid();
        if terminal.size() != (rows, cols) {
            terminal.resize(rows, cols);
            self.refresh_terminal();
        }
    }

    /// A key press while the terminal has the keyboard: it goes to the
    /// shell, except for a few of the editor's own shortcuts. Returns
    /// whether the key was taken.
    pub(crate) fn terminal_key(&mut self, event: &KeyEvent) -> bool {
        let Some(state) = self.window_state.as_ref() else {
            return false;
        };
        if !(state.terminal.open && state.terminal.focused) {
            return false;
        }
        let PhysicalKey::Code(key_code) = event.physical_key else {
            return true;
        };
        let mods = (
            state.modifiers.control_key(),
            state.modifiers.alt_key(),
            state.modifiers.shift_key(),
        );
        let (ctrl, alt, shift) = mods;
        let chord = Chord::from_key(&event.logical_key, event.physical_key, ctrl, shift, alt);
        let command = chord.and_then(|c| self.keymap.lookup(&c));
        if command.is_some_and(|c| PASS_THROUGH.contains(&c)) {
            return false;
        }
        // Ctrl+Shift+V pastes, as in other terminals.
        let pastes = ctrl
            && shift
            && matches!(&event.logical_key, winit::keyboard::Key::Character(s) if s.eq_ignore_ascii_case("v"));
        if pastes {
            if let Some(text) = self.clipboard().and_then(|c| c.get_text().ok())
                && let Some(terminal) = self.terminal.as_mut()
            {
                terminal.paste(&text);
            }
            return true;
        }
        let Some(terminal) = self.terminal.as_mut() else {
            return true;
        };
        let app_cursor = terminal.screen().application_cursor();
        let text = event.text.as_deref();
        if let Some(bytes) = key_bytes(key_code, &event.logical_key, text, mods, app_cursor) {
            let scrolled = terminal.screen().scrollback() > 0;
            terminal.send(&bytes);
            if scrolled {
                self.refresh_terminal(); // back to the live screen
            }
        }
        true
    }

    /// The wheel over the panel scrolls back through earlier output.
    pub(crate) fn scroll_terminal(&mut self, rows: i32, cell: (u16, u16)) {
        if rows != 0
            && let Some(terminal) = self.terminal.as_mut()
        {
            terminal.wheel(rows, cell);
            self.refresh_terminal();
        }
    }
}
