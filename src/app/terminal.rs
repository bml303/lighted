//! The integrated terminals: starting shells, a tab for each in the
//! panel, showing and hiding the panel, and sending keys its way while it
//! has the keyboard. One of them may be the agents' (see `app::run`): the
//! commands agents run go there, so that a program in yours (an agent
//! itself, say) does not stand in their way.

use winit::event::KeyEvent;
use winit::keyboard::PhysicalKey;

use crate::app::Application;
use crate::command::{Chord, Command};
use crate::terminal::{Terminal, key_bytes};
use crate::view::terminal::{TabHit, TabLabel};

/// Commands whose keys still work while the terminal has the keyboard;
/// every other key press belongs to the shell.
const PASS_THROUGH: &[Command] = &[
    Command::ToggleTerminal,
    Command::NewTerminal,
    Command::NextTerminal,
    Command::PrevTerminal,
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
    /// The terminal showing in the panel, if any is running.
    pub(crate) fn terminal(&mut self) -> Option<&mut Terminal> {
        self.terminals.get_mut(self.active_terminal)
    }

    /// The agents' terminal, if it is running.
    pub(crate) fn agent_terminal(&mut self) -> Option<&mut Terminal> {
        self.terminals.iter_mut().find(|t| t.agent)
    }

    /// Ctrl+`: show the terminal and give it the keyboard (starting a
    /// shell if none is running); from the terminal, hide it again. The
    /// shells keep running while hidden.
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
        if self.terminals.is_empty()
            && let Err(err) = self.spawn_terminal(false)
        {
            if let Some(state) = self.window_state.as_mut() {
                state.set_terminal_open(false);
            }
            return Err(err);
        }
        self.refresh_terminal();
        Ok(())
    }

    /// Start a shell in a new tab (the agents', with `agent`), in the
    /// project's folder as far as it is known. Returns its index; it does
    /// not show.
    pub(super) fn spawn_agent_terminal(&mut self) -> Result<usize, String> {
        self.spawn_terminal(true)
    }

    fn spawn_terminal(&mut self, agent: bool) -> Result<usize, String> {
        let Some(state) = self.window_state.as_ref() else {
            return Err("the window is not open".to_string());
        };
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
        let mut terminal = Terminal::spawn(shell, &cwd, rows, cols, wake)?;
        terminal.agent = agent;
        self.terminals.push(terminal);
        Ok(self.terminals.len() - 1)
    }

    /// Ctrl+Shift+`: a new terminal, shown, with the keyboard.
    pub(crate) fn new_terminal(&mut self) {
        match self.spawn_terminal(false) {
            Ok(index) => {
                self.active_terminal = index;
                if let Some(state) = self.window_state.as_mut() {
                    if !state.terminal.open {
                        state.set_terminal_open(true);
                    }
                    state.terminal.focused = true;
                    state.sidebar_focused = false;
                }
                self.refresh_terminal();
            }
            Err(err) => self.notify(format!("Could not start a terminal: {err}")),
        }
    }

    /// Alt+PageDown / Alt+PageUp: show the next (`by` 1) or previous
    /// (`by` -1) terminal.
    pub(crate) fn cycle_terminal(&mut self, by: isize) {
        let count = self.terminals.len() as isize;
        if count < 2 {
            return;
        }
        let index = (self.active_terminal as isize + by).rem_euclid(count) as usize;
        self.show_terminal_tab(index);
    }

    /// Show terminal `index` in the panel.
    pub(crate) fn show_terminal_tab(&mut self, index: usize) {
        if index >= self.terminals.len() {
            return;
        }
        self.active_terminal = index;
        self.terminals[index].marked = false;
        self.sync_terminal_size();
        self.refresh_terminal();
    }

    /// Close terminal `index`, ending its shell and whatever runs in it.
    pub(crate) fn close_terminal(&mut self, index: usize) {
        if index >= self.terminals.len() {
            return;
        }
        self.terminals.remove(index);
        self.after_terminal_gone(index);
    }

    /// Keep the showing terminal's index right after terminal `index` has
    /// gone; with none left, the panel closes.
    fn after_terminal_gone(&mut self, index: usize) {
        if self.active_terminal > index || self.active_terminal >= self.terminals.len() {
            self.active_terminal = self.active_terminal.saturating_sub(1);
        }
        if self.terminals.is_empty() {
            if let Some(state) = self.window_state.as_mut() {
                state.set_terminal_open(false);
            }
        } else {
            self.refresh_terminal();
        }
        self.sync_runs();
    }

    /// A click on the panel's row of tabs. Returns whether it was on it.
    pub(crate) fn click_terminal_tabs(&mut self, x: f32, y: f32) -> bool {
        let Some(hit) = self
            .window_state
            .as_ref()
            .and_then(|s| s.terminal_tab_at(x, y))
        else {
            return false;
        };
        match hit {
            TabHit::Show(index) => {
                if let Some(state) = self.window_state.as_mut() {
                    state.terminal.focused = true;
                    state.sidebar_focused = false;
                }
                self.show_terminal_tab(index);
            }
            TabHit::Close(index) => self.close_terminal(index),
            TabHit::New => self.new_terminal(),
        }
        true
    }

    /// Redraw the panel from the showing terminal's screen, and its row
    /// of tabs.
    pub(crate) fn refresh_terminal(&mut self) {
        let tabs: Vec<TabLabel> = self
            .terminals
            .iter()
            .map(|t| TabLabel {
                name: if t.agent {
                    format!("agent: {}", t.program())
                } else {
                    t.program()
                },
                marked: t.marked,
            })
            .collect();
        let active = self.active_terminal;
        if let (Some(state), Some(terminal)) =
            (self.window_state.as_mut(), self.terminals.get(active))
        {
            state.set_terminal_screen(terminal.screen());
            state.set_terminal_tabs(&tabs, active);
        }
    }

    /// Take in the shells' output. A terminal whose shell has exited
    /// closes; with none left, so does the panel.
    pub(crate) fn drain_terminal(&mut self) {
        let mut any = false;
        for terminal in &mut self.terminals {
            any |= terminal.drain();
        }
        if !any {
            return;
        }
        if let Some(index) = self.terminals.iter().position(|t| t.exited) {
            self.terminals.remove(index);
            self.after_terminal_gone(index);
            return;
        }
        self.refresh_terminal();
        self.sync_runs();
    }

    /// Keep the terminals' screens the size of the panel (the window, the
    /// panel, the sidebar or the zoom may have changed).
    pub(crate) fn sync_terminal_size(&mut self) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        if !state.terminal.open {
            return;
        }
        let (rows, cols) = state.terminal_grid();
        let mut changed = false;
        for terminal in &mut self.terminals {
            if terminal.size() != (rows, cols) {
                terminal.resize(rows, cols);
                changed = true;
            }
        }
        if changed {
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
                && let Some(terminal) = self.terminal()
            {
                terminal.paste(&text);
            }
            return true;
        }
        let Some(terminal) = self.terminal() else {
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

    /// The wheel over the panel scrolls back through earlier output (or
    /// is passed on, see `Terminal::wheel`).
    pub(crate) fn scroll_terminal(&mut self, rows: i32, cell: (u16, u16)) {
        if rows != 0
            && let Some(terminal) = self.terminal()
        {
            terminal.wheel(rows, cell);
            self.refresh_terminal();
        }
    }
}
