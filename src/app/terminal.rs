//! The integrated terminals: starting shells, a tab for each in the
//! panel, showing and hiding the panel, and sending keys its way while it
//! has the keyboard. One of them may be the agents' (see `app::run`): the
//! commands agents run go there, so that a program in yours (an agent
//! itself, say) does not stand in their way.

use std::time::{Duration, Instant};

use crate::key::KeyPress;
use winit::keyboard::PhysicalKey;

use crate::app::Application;
use crate::command::{Chord, Command, Mods};
use crate::terminal::{MouseEvent, Terminal, key_bytes};
use crate::view::layout::{TabDrag, TabDropTarget};
use crate::view::terminal::{TabHit, TabLabel};

/// The terminal's screen is shown anew at most this often (60 times a
/// second) while output keeps coming.
const TERMINAL_FRAME: Duration = Duration::from_millis(16);

/// Commands whose keys still work while the terminal has the keyboard;
/// every other key press belongs to the shell.
pub(super) const PASS_THROUGH: &[Command] = &[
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

/// Whether a command belongs to lighted rather than to the shell. The
/// numbered tab commands have a payload, so they are included here rather
/// than repeated in the list above.
pub(super) fn passes_through_terminal(command: Command) -> bool {
    PASS_THROUGH.contains(&command)
        || matches!(command, Command::SelectTab(_) | Command::SelectTerminal(_))
}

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
        let terminal = self.make_terminal(agent)?;
        self.terminals.push(terminal);
        Ok(self.terminals.len() - 1)
    }

    /// A new terminal, in the file tree's folder (or the home folder), not
    /// yet among the panel's.
    fn make_terminal(&mut self, agent: bool) -> Result<Terminal, String> {
        let Some(state) = self.window_state.as_ref() else {
            return Err("the window is not open".to_string());
        };
        // (With no folder open, the home folder, as other terminals start.)
        let cwd = state
            .sidebar_root
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| std::path::PathBuf::from("/"));
        self.make_terminal_in(agent, &cwd)
    }

    fn make_terminal_in(&mut self, agent: bool, cwd: &std::path::Path) -> Result<Terminal, String> {
        let Some(state) = self.window_state.as_ref() else {
            return Err("the window is not open".to_string());
        };
        let (rows, cols) = state.terminal_grid();
        let wake = self.lsp_wakeup.clone();
        let wake = move || {
            if let Some(proxy) = &wake {
                let _ = proxy.send_event(());
            }
        };
        let shell = self.settings.terminal_shell.as_deref();
        let mut terminal = Terminal::spawn(shell, cwd, rows, cols, wake)?;
        terminal.agent = agent;
        Ok(terminal)
    }

    /// Start a fresh terminal in a task's project folder, show it, and
    /// give it the keyboard. Tasks get their own prompt so they cannot be
    /// mixed into input or a running program in an existing terminal.
    pub(super) fn new_task_terminal(&mut self, cwd: &std::path::Path) -> Result<(), String> {
        let terminal = self.make_terminal_in(false, cwd)?;
        self.terminals.push(terminal);
        self.active_terminal = self.terminals.len() - 1;
        if let Some(state) = self.window_state.as_mut() {
            if !state.terminal.open {
                state.set_terminal_open(true);
            }
            state.terminal.focused = true;
            state.sidebar_focused = false;
        }
        self.refresh_terminal();
        Ok(())
    }

    /// A folder was opened: the terminals follow it. A shell waiting at its
    /// prompt outside `folder` is ended and replaced, in its tab, by one in
    /// the folder; one in the folder or below it stays. A terminal running
    /// a program (an agent, a server, an editor) is left as it is, and the
    /// status bar says so: ending it would end that work.
    pub(crate) fn terminals_follow(&mut self, folder: &std::path::Path) {
        let canonical = |path: &std::path::Path| {
            crate::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let folder = canonical(folder);
        let mut kept = Vec::new();
        let mut replaced = false;
        for index in 0..self.terminals.len() {
            let terminal = &self.terminals[index];
            if terminal.exited || canonical(&terminal.dir()).starts_with(&folder) {
                continue;
            }
            if terminal.busy() {
                kept.push(terminal.program());
                continue;
            }
            let agent = terminal.agent;
            match self.make_terminal(agent) {
                // (The one replaced ends as it is dropped.)
                Ok(new) => {
                    self.terminals[index] = new;
                    replaced = true;
                }
                Err(err) => self.notify(format!("Could not start a terminal: {err}")),
            }
        }
        if replaced {
            self.refresh_terminal();
            let _ = self.sync_runs();
        }
        if !kept.is_empty() {
            let what = kept.join(", ");
            self.notify(format!(
                "Still running in the folder before: {what} (its terminal is kept)"
            ));
        }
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

    /// Ctrl-1 … Ctrl-9: show the terminal at a one-based position in the
    /// tab row's order. As with Alt+PageDown/Up, this changes the showing
    /// terminal without changing which part has the keyboard.
    pub(crate) fn select_terminal_tab(&mut self, number: usize) {
        let Some(index) = number.checked_sub(1) else {
            return;
        };
        self.show_terminal_tab(index);
    }

    /// Show terminal `index` in the panel.
    pub(crate) fn show_terminal_tab(&mut self, index: usize) {
        if index >= self.terminals.len() {
            return;
        }
        if index != self.active_terminal {
            self.clear_terminal_selection();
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
        let _ = self.sync_runs();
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
                self.tab_drag = Some(TabDrag::Terminal {
                    index,
                    start: (x, y),
                });
            }
            TabHit::Close(index) => self.close_terminal(index),
            TabHit::New => self.new_terminal(),
        }
        true
    }

    /// Calculate terminal tab `from`'s insertion position and marker,
    /// shared by the drag preview and the actual drop.
    pub(super) fn terminal_tab_drop_target(
        &self,
        from: usize,
        x: f32,
        y: f32,
    ) -> Option<TabDropTarget> {
        if from >= self.terminals.len() {
            return None;
        }
        let state = self.window_state.as_ref()?;
        let (panel_x, top, panel_w, _) = state.terminal_rect()?;
        if !(top..top + crate::view::terminal::TAB_ROW_HEIGHT).contains(&y) {
            return None;
        }
        let mut others: Vec<(f32, f32)> = Vec::new();
        let mut source = None;
        for index in 0..self.terminals.len() {
            if index == from {
                source = state.terminal_tab_rect(index);
                continue;
            }
            let (left, _, width, _) = state.terminal_tab_rect(index)?;
            others.push((left, width));
        }
        let to = others
            .iter()
            .filter(|(left, width)| x > left + width / 2.0)
            .count();
        let marker_x = if others.is_empty() {
            source
                .map(|(left, _, width, _)| left + width / 2.0)
                .unwrap_or(panel_x + panel_w / 2.0)
        } else if to == 0 {
            others[0].0
        } else if to == others.len() {
            let (left, width) = others.last().unwrap();
            left + width
        } else {
            others[to].0
        };
        let marker_x = marker_x.clamp(panel_x, (panel_x + panel_w - 2.0).max(panel_x));
        Some(TabDropTarget::Terminal { to, x: marker_x })
    }

    /// Put terminal tab `from` where the pointer is in the panel's tab row.
    pub(super) fn drop_terminal_tab(&mut self, from: usize, x: f32, y: f32) {
        let Some(TabDropTarget::Terminal { to, .. }) = self.terminal_tab_drop_target(from, x, y)
        else {
            return;
        };
        if to == from {
            return;
        }
        let terminal = self.terminals.remove(from);
        self.terminals.insert(to, terminal);
        // Keep the keyboard with the terminal that was dragged, and keep
        // any other active index pointed at the same terminal.
        let active = self.active_terminal;
        self.active_terminal = if active == from {
            to
        } else if from < active && to >= active {
            active - 1
        } else if from > active && to <= active {
            active + 1
        } else {
            active
        };
        self.refresh_terminal();
        if let Some(state) = self.window_state.as_mut() {
            state.window.request_redraw();
        }
    }

    /// Redraw the panel from the showing terminal's screen, and its row
    /// of tabs.
    pub(crate) fn refresh_terminal(&mut self) {
        self.terminal_stale = false;
        self.terminal_shown_at = Instant::now();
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
        // (What is under the mouse may be other text now.)
        self.update_terminal_link();
    }

    /// Take in the shells' output. A terminal whose shell has exited
    /// closes; with none left, so does the panel.
    pub(crate) fn drain_terminal(&mut self) {
        let mut any = false;
        let mut behind = false;
        for terminal in &mut self.terminals {
            any |= terminal.drain();
            behind |= terminal.behind;
        }
        // More waits than was taken: after the window had its turn (a
        // frame, the keys pressed), the loop is to come back for it.
        if behind && let Some(wake) = &self.lsp_wakeup {
            let _ = wake.send_event(());
        }
        if !any {
            return;
        }
        if let Some(index) = self.terminals.iter().position(|t| t.exited) {
            self.terminals.remove(index);
            self.after_terminal_gone(index);
            return;
        }
        // Shown by `terminal_frame`, once per frame at most: a program
        // that writes in many small pieces (an agent's spinner, a build's
        // progress) would otherwise have the screen made anew for each.
        self.terminal_stale = true;
        let _ = self.sync_runs();
    }

    /// Show the terminal's screen if output arrived since it was last
    /// shown, unless that was less than a frame ago: then the time to
    /// show it, for the event loop to wake up at. Nothing while the
    /// window cannot be seen or the panel is closed (it is shown when
    /// they are back).
    pub(crate) fn terminal_frame(&mut self) -> Option<Instant> {
        let hidden = self
            .window_state
            .as_ref()
            .is_none_or(|s| s.occluded || !s.terminal.open);
        if !self.terminal_stale || hidden {
            return None;
        }
        let due = self.terminal_shown_at + TERMINAL_FRAME;
        if Instant::now() < due {
            return Some(due);
        }
        self.refresh_terminal();
        None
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
    pub(crate) fn terminal_key(&mut self, event: &KeyPress) -> bool {
        let Some(state) = self.window_state.as_ref() else {
            return false;
        };
        if !(state.terminal.open && state.terminal.focused) {
            return false;
        }
        let PhysicalKey::Code(key_code) = event.physical_key else {
            return true;
        };
        let held = Mods::from_state(state.modifiers);
        let (ctrl, alt, shift) = (held.ctrl, held.alt, held.shift);
        let chord = Chord::from_event(event, held);
        let command = chord.and_then(|c| self.keymap.lookup(&c));
        if command.is_some_and(passes_through_terminal) {
            return false;
        }
        // On a Mac, Cmd is lighted's and Ctrl the terminal's: Cmd+C and
        // Cmd+V copy and paste here, and the other Cmd shortcuts are the
        // editor's as anywhere else. (A program never gets Cmd.)
        let mac_cmd = cfg!(target_os = "macos") && held.cmd;
        if mac_cmd && !matches!(command, None | Some(Command::Copy | Command::Paste)) {
            return false;
        }
        // Ctrl+Shift+C copies, as in other terminals.
        let is = |s: &str| matches!(&event.logical_key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case(s));
        if (ctrl && shift && is("c")) || (mac_cmd && command == Some(Command::Copy)) {
            self.copy_terminal_selection();
            return true;
        }
        // Any other key (but a modifier alone) changes what is selected.
        if !matches!(
            event.logical_key,
            winit::keyboard::Key::Named(
                winit::keyboard::NamedKey::Shift
                    | winit::keyboard::NamedKey::Control
                    | winit::keyboard::NamedKey::Alt
                    | winit::keyboard::NamedKey::Super
            )
        ) {
            self.clear_terminal_selection();
        }
        // Ctrl+Shift+V pastes, as in other terminals; on Windows Ctrl+V
        // too, as in Windows Terminal. (Ctrl+Alt is AltGr there: not that.)
        let pastes = (ctrl && shift && is("v"))
            || (cfg!(windows) && ctrl && !alt && !shift && is("v"))
            || (mac_cmd && command == Some(Command::Paste));
        if pastes {
            self.paste_into_terminal();
            return true;
        }
        // (An unbound Cmd key types nothing.)
        if mac_cmd {
            return true;
        }
        // A Mac's Option types characters (Option+7 is | on some layouts),
        // as in its Terminal: the character is sent, not Escape and the key.
        // Option with the other keys (arrows, Backspace) is Alt still.
        let option_types = cfg!(target_os = "macos")
            && alt
            && matches!(event.logical_key, winit::keyboard::Key::Character(_));
        let mods = (ctrl, alt && !option_types, shift);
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

    /// A function key for the terminal that the Mac's menu bar took (see
    /// `mac_menu`): it is sent as `terminal_key` would have sent it.
    #[cfg(target_os = "macos")]
    pub(crate) fn terminal_function_key(
        &mut self,
        key: winit::keyboard::KeyCode,
        mods: (bool, bool, bool),
    ) {
        self.clear_terminal_selection();
        let Some(terminal) = self.terminal() else {
            return;
        };
        let app_cursor = terminal.screen().application_cursor();
        let none = winit::keyboard::Key::Unidentified(winit::keyboard::NativeKey::Unidentified);
        if let Some(bytes) = key_bytes(key, &none, None, mods, app_cursor) {
            let scrolled = terminal.screen().scrollback() > 0;
            terminal.send(&bytes);
            if scrolled {
                self.refresh_terminal(); // back to the live screen
            }
        }
    }

    /// A press in the terminal's screen at `cell`: one click starts a
    /// selection there (dragging extends it), two select the word, three
    /// the row.
    pub(crate) fn terminal_press(&mut self, cell: (u16, u16), clicks: u16) {
        // A link, with the key that follows it held, is opened. (Before
        // the program gets the click: it would not open it.)
        if clicks == 1 && self.follow_terminal_link(cell) {
            return;
        }
        // (A program that takes the mouse gets the click.)
        if self.terminal_button(0, true, cell) {
            return;
        }
        let row_text = match self.terminal() {
            Some(terminal) => {
                let (_, cols) = terminal.size();
                terminal.screen().contents_between(cell.0, 0, cell.0, cols)
            }
            None => return,
        };
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let (row, col) = cell;
        state.terminal.selection = match clicks {
            1 => None,
            2 => word_at(&row_text, col).map(|(from, to)| ((row, from), (row, to))),
            _ => {
                let end = row_text.trim_end().chars().count().max(1) as u16 - 1;
                Some(((row, 0), (row, end)))
            }
        };
        // (A single click selects once the mouse moves.)
        state.terminal.selecting = true;
        state.terminal.press = cell;
        state.window.request_redraw();
    }

    /// The mouse moved to `cell` with the button down: the selection now
    /// reaches it.
    pub(crate) fn terminal_drag(&mut self, cell: (u16, u16)) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let anchor = match state.terminal.selection {
            Some((anchor, _)) => anchor,
            None if cell != state.terminal.press => state.terminal.press,
            None => return,
        };
        state.terminal.selection = Some((anchor, cell));
        state.window.request_redraw();
    }

    /// The modifiers held, as mouse events report them (Alt 8, Ctrl 16);
    /// `None` while Shift is held, which keeps the mouse for selecting
    /// text, as in other terminals.
    fn mouse_modifiers(&self) -> Option<u32> {
        let modifiers = self.window_state.as_ref()?.modifiers;
        if modifiers.shift_key() {
            return None;
        }
        Some(8 * u32::from(modifiers.alt_key()) + 16 * u32::from(modifiers.control_key()))
    }

    /// Button `button` (0 left, 1 middle, 2 right) pressed or released
    /// over `cell`: the program running gets it if it takes the mouse.
    /// True if it does (then the press selects nothing).
    pub(crate) fn terminal_button(&mut self, button: u8, pressed: bool, cell: (u16, u16)) -> bool {
        let reporting = self
            .window_state
            .as_ref()
            .and_then(|state| state.terminal.reporting);
        // (A release goes where its press went, whatever is held now.)
        let modifiers = match (pressed, reporting) {
            (false, Some((held, _))) if held == button => self.mouse_modifiers().unwrap_or(0),
            (false, _) => return false,
            (true, _) => match self.mouse_modifiers() {
                Some(modifiers) => modifiers,
                None => return false,
            },
        };
        let Some(terminal) = self.terminal() else {
            return false;
        };
        if pressed && !terminal.takes_mouse() {
            return false;
        }
        let event = if pressed {
            MouseEvent::Press(button)
        } else {
            MouseEvent::Release(button)
        };
        terminal.mouse(event, cell, modifiers);
        self.clear_terminal_selection();
        if let Some(state) = self.window_state.as_mut() {
            state.terminal.reporting = pressed.then_some((button, cell));
            state.terminal.selecting = false;
        }
        true
    }

    /// The mouse moved to `(x, y)`: a program that takes the mouse hears
    /// of it, with the button held (a drag), or with none, if it asked
    /// for every move. Only when the cell changes.
    pub(crate) fn terminal_mouse_moved(&mut self, x: f32, y: f32) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let cell = state.terminal_cell_at(x, y);
        let (event, last) = match state.terminal.reporting {
            Some((button, last)) => (MouseEvent::Drag(button), Some(last)),
            None if state.in_terminal(x, y) => (MouseEvent::Move, state.terminal.hover),
            None => return,
        };
        if last == Some(cell) {
            return;
        }
        let Some(modifiers) = self.mouse_modifiers() else {
            return;
        };
        let Some(terminal) = self.terminal() else {
            return;
        };
        if !terminal.takes_mouse() {
            return;
        }
        terminal.mouse(event, cell, modifiers);
        if let Some(state) = self.window_state.as_mut() {
            match &mut state.terminal.reporting {
                Some((_, last)) => *last = cell,
                None => state.terminal.hover = Some(cell),
            }
        }
    }

    /// The mouse button that selected text in the terminal was released:
    /// the text goes to the clipboard, unless the settings say not to.
    pub(crate) fn terminal_selection_ended(&mut self) {
        if self.settings.terminal_copy_on_select {
            self.copy_terminal_selection();
        }
    }

    /// A file dropped on the window. While the terminal has the keyboard
    /// its path goes there, quoted as its shell needs and with a space
    /// after it, as other terminals do: a coding agent such as Claude Code
    /// takes a picture's path for the picture. Dropped on the file tree it
    /// is copied into the folder it is on (see `app::into_tree`), and the
    /// files of one drop go together; otherwise a file opens in a tab.
    /// (Where the file was let go, the system does not always say.)
    pub(crate) fn file_dropped(&mut self, path: std::path::PathBuf) {
        self.file_dropped_at(path, None);
    }

    /// A file dropped at `at`, in the window's logical pixels when the
    /// drop listener knows where it was let go.
    pub(crate) fn file_dropped_at(&mut self, path: std::path::PathBuf, at: Option<(f32, f32)>) {
        let to_terminal = self
            .window_state
            .as_ref()
            .is_some_and(|s| s.terminal.open && s.terminal.focused);
        if let Some(dir) = self.tree_folder_at_drop(at) {
            self.pending_drops.push((path, dir));
        } else if to_terminal {
            if let Some(terminal) = self.terminal() {
                terminal.paste(&format!("{} ", shell_quoted(&path.to_string_lossy())));
            }
        } else if path.is_file() {
            self.open_file(path);
        }
    }

    /// Under Wayland winit does not say what is dropped on the window:
    /// lighted listens for it itself.
    #[cfg(target_os = "linux")]
    pub(crate) fn listen_for_drops(&mut self, window: &std::sync::Arc<winit::window::Window>) {
        let Some(wakeup) = self.lsp_wakeup.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.drop_listener = super::wayland_drop::DropListener::start(window.clone(), tx, wakeup);
        self.drop_rx = Some(rx);
    }

    /// The files dropped since (woken by `user_event`).
    #[cfg(target_os = "linux")]
    pub(crate) fn drain_drops(&mut self) {
        while let Some(dropped) = self.drop_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            // Wayland reports surface-local logical pixels; lighted's own
            // coordinates also take its zoom into account.
            let at = self.window_state.as_ref().map(|state| {
                (
                    dropped.position.0 as f32 / state.ui_scale,
                    dropped.position.1 as f32 / state.ui_scale,
                )
            });
            self.file_dropped_at(dropped.path, at);
        }
    }

    /// On a Mac winit takes files alone: lighted takes pictures dragged from
    /// a browser, and the thumbnails of screenshots, itself.
    #[cfg(target_os = "macos")]
    pub(crate) fn listen_for_drops(&mut self, window: &winit::window::Window) {
        let Some(wakeup) = self.lsp_wakeup.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        super::mac_drop::listen(window, tx, wakeup);
        self.drop_rx = Some(rx);
    }

    /// What was dropped since (woken by `user_event`).
    #[cfg(target_os = "macos")]
    pub(crate) fn drain_drops(&mut self) {
        while let Some(dropped) = self.drop_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let super::mac_drop::Dropped { result, position } = dropped;
            match result {
                Ok(path) => {
                    let at = self.window_state.as_ref().and_then(|state| {
                        super::into_tree::mac_window_position(state, position.0, position.1)
                    });
                    self.file_dropped_at(path, at);
                }
                Err(err) => self.notify(format!("Cannot take what was dropped: {err}")),
            }
        }
    }

    /// Ctrl+Shift+V: the clipboard's text to the terminal showing. Files
    /// copied in a file manager are pasted as their paths, as dropped ones
    /// are. (Asked for first: as text, a file manager gives their paths
    /// unquoted, the Mac's their names alone, Windows' nothing.) A
    /// picture there (a screenshot copied from the Snipping Tool) becomes a
    /// PNG file, and its path is pasted, as a dropped file's is: a program
    /// in a terminal cannot be given a picture, and Claude Code takes the
    /// path for the picture.
    pub(crate) fn paste_into_terminal(&mut self) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };
        #[cfg(not(all(target_os = "macos", not(test))))]
        let files = clipboard.get().file_list().unwrap_or_default();
        #[cfg(all(target_os = "macos", not(test)))]
        let files = super::mac_drop::copied_files();
        let text = match clipboard.get_text() {
            _ if !files.is_empty() => files
                .iter()
                .map(|file| format!("{} ", shell_quoted(&file.to_string_lossy())))
                .collect(),
            Ok(text) => text,
            Err(_) => match clipboard.get_image() {
                Ok(picture) => match save_pasted_picture(&picture) {
                    Ok(path) => format!("{} ", shell_quoted(&path.to_string_lossy())),
                    Err(err) => {
                        self.notify(format!("Cannot paste the picture: {err}"));
                        return;
                    }
                },
                Err(_) => return,
            },
        };
        if let Some(terminal) = self.terminal() {
            terminal.paste(&text);
        }
    }

    /// Ctrl+Shift+C: copy the selected text. True if there was some.
    pub(crate) fn copy_terminal_selection(&mut self) -> bool {
        let Some((_, text)) = self.terminal_selection() else {
            return false;
        };
        if let Some(clipboard) = self.clipboard() {
            let _ = clipboard.set_text(text);
        }
        self.notify("Copied".to_string());
        true
    }

    /// The text selected in the terminal showing, if any, with the name
    /// of its tab.
    pub(crate) fn terminal_selection(&self) -> Option<(String, String)> {
        let ((r0, c0), (r1, c1)) = self.window_state.as_ref()?.terminal_selected()?;
        let terminal = self.terminals.get(self.active_terminal)?;
        let text = terminal.screen().contents_between(r0, c0, r1, c1 + 1);
        // (Rows end in the spaces that fill them; nobody wants those.)
        let text: Vec<&str> = text.split('\n').map(str::trim_end).collect();
        let text = text.join("\n");
        let text = text.trim_matches('\n');
        (!text.trim().is_empty()).then(|| (terminal.program(), text.to_string()))
    }

    /// Forget the selection (the text under it is about to change).
    pub(crate) fn clear_terminal_selection(&mut self) {
        if let Some(state) = self.window_state.as_mut()
            && state.terminal.selection.take().is_some()
        {
            state.window.request_redraw();
        }
    }

    /// The wheel over the panel scrolls back through earlier output (or
    /// is passed on, see `Terminal::wheel`).
    pub(crate) fn scroll_terminal(&mut self, rows: i32, cell: (u16, u16)) {
        if rows != 0 {
            self.clear_terminal_selection();
        }
        if rows != 0
            && let Some(terminal) = self.terminal()
        {
            terminal.wheel(rows, cell);
            self.refresh_terminal();
        }
    }
}

/// The word around column `col` of `row` (a row's text): letters, digits
/// and the characters of paths and addresses. Its first and last column.
fn word_at(row: &str, col: u16) -> Option<(u16, u16)> {
    let chars: Vec<char> = row.chars().collect();
    let col = usize::from(col);
    let word = |c: &char| c.is_alphanumeric() || "_-./~:@+%=#?&".contains(*c);
    if !chars.get(col).is_some_and(word) {
        return None;
    }
    let from = chars[..col]
        .iter()
        .rposition(|c| !word(c))
        .map_or(0, |i| i + 1);
    let to = chars[col..]
        .iter()
        .position(|c| !word(c))
        .map_or(chars.len(), |i| col + i)
        - 1;
    Some((from as u16, to as u16))
}

/// A path for a picture pasted or dropped, `what` and the time, in
/// `pasted/` of lighted's folder in the user's runtime folder
/// (`%LOCALAPPDATA%` on Windows), which only the user can read: a
/// screenshot may show what no one else should see.
pub(super) fn new_picture_path(what: &str) -> Result<std::path::PathBuf, String> {
    let dir = crate::platform::runtime_dir()
        .ok_or("no folder of the user's own to keep it in")?
        .join("lighted")
        .join("pasted");
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    Ok(dir.join(format!("{what}-{millis}")))
}

/// Save a picture from the clipboard as a PNG file. Returns its path.
fn save_pasted_picture(picture: &arboard::ImageData) -> Result<std::path::PathBuf, String> {
    let path = new_picture_path("pasted")?.with_extension("png");
    let (width, height) = (picture.width as u32, picture.height as u32);
    let pixels = image::RgbaImage::from_raw(width, height, picture.bytes.to_vec())
        .ok_or("the clipboard's picture is not whole")?;
    pixels
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path)
}

/// `path` as a shell reads it as one word: as it is when nothing in it
/// needs quoting, else in quotes. On Windows in double quotes (which a
/// Windows path cannot contain), elsewhere in single quotes, a `'` in it
/// written as `'\''`.
fn shell_quoted(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "_-./\\:~+,@%".contains(c);
    if !path.is_empty() && path.chars().all(plain) {
        path.to_string()
    } else if cfg!(windows) {
        format!("\"{path}\"")
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn copied_files_are_pasted_as_their_paths() {
        use crate::app::drive::Drive;
        use crate::command::Command;

        let mut t = crate::app::testkit::TestApp::open(&[]);
        t.with(|app| app.settings.terminal_shell = Some("/bin/sh".to_string()));
        t.press_key_of(Command::ToggleTerminal);
        t.type_text("unset HISTFILE\n");
        t.type_text("printf '[%s]' ");
        t.with(|app| {
            let clipboard = app.clipboard().expect("the test's clipboard");
            // (As text, a file manager gives them unquoted.)
            clipboard.text = Some("/a b.png\n/c.txt".to_string());
            clipboard.files = vec!["/a b.png".into(), "/c.txt".into()];
            app.paste_into_terminal();
        });
        t.type_text("\n");
        t.wait_until("the shell to print its arguments", |t| {
            t.state(|state| {
                let mut rows = state.terminal.buffer.lines.iter().map(|row| row.text());
                rows.any(|row| row.contains("[/a b.png][/c.txt]"))
            })
        });
    }

    #[test]
    fn a_pasted_picture_is_saved_as_a_png() {
        if crate::platform::runtime_dir().is_none() {
            return; // (Nowhere to keep it: pasting says so.)
        }
        // Two pixels: red, then half-transparent blue.
        let picture = arboard::ImageData {
            width: 2,
            height: 1,
            bytes: vec![255, 0, 0, 255, 0, 0, 255, 128].into(),
        };
        let path = save_pasted_picture(&picture).unwrap();
        let read = image::open(&path).unwrap().to_rgba8();
        let _ = std::fs::remove_file(&path);
        assert_eq!(read.dimensions(), (2, 1));
        assert_eq!(read.as_raw(), &[255, 0, 0, 255, 0, 0, 255, 128]);
        // Not whole: no file.
        let broken = arboard::ImageData {
            width: 4,
            height: 4,
            bytes: vec![0; 3].into(),
        };
        assert!(save_pasted_picture(&broken).is_err());
    }

    #[test]
    fn a_dropped_path_is_quoted_where_it_needs_to_be() {
        assert_eq!(shell_quoted(r"C:\Users\b\shot.png"), r"C:\Users\b\shot.png");
        assert_eq!(shell_quoted("/home/b/shot-1.png"), "/home/b/shot-1.png");
        if cfg!(windows) {
            assert_eq!(
                shell_quoted(r"C:\My Pictures\a.png"),
                r#""C:\My Pictures\a.png""#
            );
        } else {
            assert_eq!(shell_quoted("/tmp/my shot.png"), "'/tmp/my shot.png'");
            assert_eq!(shell_quoted("/tmp/it's.png"), r"'/tmp/it'\''s.png'");
        }
    }

    #[test]
    fn a_double_click_selects_a_word_or_a_path() {
        let row = "error: see src/app/run.rs:42 now";
        assert_eq!(word_at(row, 2), Some((0, 5)));
        assert_eq!(word_at(row, 15), Some((11, 27)));
        assert_eq!(word_at(row, 6), None);
        assert_eq!(word_at(row, 31), Some((29, 31)));
        assert_eq!(word_at(row, 40), None);
    }
}
