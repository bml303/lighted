//! Status-bar notices and the unsaved-changes guard: the save / discard /
//! cancel prompt shown before a tab close or quit would lose changes.

use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::{Application, DialogKind, PendingAction};
use crate::editor::Editor;

impl Application {
    /// Show a one-line message in the status bar until the next key press.
    pub(crate) fn notify(&mut self, message: String) {
        if let Some(state) = self.window_state.as_mut() {
            state.notice = Some(message);
            state.notice_asks = false;
            state.window.request_redraw();
        }
    }

    /// Hold `action` back and ask in the status bar what to do about the
    /// unsaved changes. The answer arrives through `prompt_key`.
    pub(crate) fn ask(&mut self, action: PendingAction, what: String) {
        self.prompt = Some(action);
        self.notify(format!("{what} —  S: save   D: discard   Esc: cancel"));
        if let Some(state) = self.window_state.as_mut() {
            state.notice_asks = true;
        }
    }

    /// Quit — unless documents have unsaved changes, in which case ask.
    pub(crate) fn request_quit(&mut self) {
        self.perform_unless_unsaved(PendingAction::Quit);
    }

    /// Carry out `action`, which loses every document's unsaved changes —
    /// or, if there are any, ask first.
    pub(crate) fn perform_unless_unsaved(&mut self, action: PendingAction) {
        // (Quitting loses nothing of the documents the session keeps.)
        let quit = matches!(action, PendingAction::Quit);
        let dirty: Vec<&Editor> = self
            .editors
            .iter()
            .filter(|e| e.dirty && !(quit && self.lives_in_session(e)))
            .collect();
        let what = match dirty.as_slice() {
            [] => {
                self.perform(action);
                return;
            }
            [one] => format!("{} has unsaved changes", one.title()),
            many => format!("{} documents have unsaved changes", many.len()),
        };
        self.ask(action, what);
    }

    /// Keys while the unsaved-changes prompt is up. The prompt is modal:
    /// every key press is consumed. Returns false when no prompt is active.
    pub(crate) fn prompt_key(&mut self, key_event: &KeyEvent) -> bool {
        let Some(action) = self.prompt else {
            return false;
        };
        let letter = match &key_event.logical_key {
            winit::keyboard::Key::Character(c) => c.to_ascii_lowercase().chars().next(),
            _ => None,
        };
        let escape = matches!(key_event.physical_key, PhysicalKey::Code(KeyCode::Escape));
        match letter {
            Some('s') | Some('y') => {
                self.end_prompt();
                self.save_then(action);
            }
            Some('d') | Some('n') => {
                self.end_prompt();
                self.perform(action);
            }
            _ if escape => self.end_prompt(),
            _ => {} // anything else: keep asking
        }
        true
    }

    /// Dismiss the prompt (the pending action is dropped unless the caller
    /// carries it on).
    pub(crate) fn end_prompt(&mut self) {
        self.prompt = None;
        if let Some(state) = self.window_state.as_mut() {
            state.notice = None;
            state.window.request_redraw();
        }
    }

    /// Carry out a held-back action, discarding whatever is still unsaved.
    pub(crate) fn perform(&mut self, action: PendingAction) {
        match action {
            PendingAction::Quit => {
                self.save_session();
                self.should_quit = true;
            }
            PendingAction::OpenFolder => {
                if let Some(path) = self.next_folder.take() {
                    self.close_all_tabs();
                    self.show_folder(path);
                }
            }
            PendingAction::CloseTab(id) => {
                let doc = self.editors.iter().position(|e| e.id == id);
                if let Some(view) = doc.and_then(|doc| self.view_of(doc)) {
                    self.force_close_tab_at(view);
                }
            }
        }
    }

    /// The "save" answer: save what `action` would lose, then perform it.
    /// A document without a file needs a Save As dialog first; the action
    /// then completes when that dialog succeeds (`after_save_as`), and is
    /// dropped if the dialog is cancelled. If a save fails, nothing is
    /// closed.
    pub(crate) fn save_then(&mut self, action: PendingAction) {
        let targets: Vec<usize> = self
            .editors
            .iter()
            .enumerate()
            .filter(|(_, e)| match action {
                PendingAction::CloseTab(id) => e.id == id,
                PendingAction::Quit => e.dirty && !self.lives_in_session(e),
                PendingAction::OpenFolder => e.dirty,
            })
            .map(|(i, _)| i)
            .collect();
        for idx in targets {
            let Some(source) = self.editors[idx].source.clone() else {
                // Untitled: name it first, then continue with `action`
                // (for Quit this comes back here for any remaining ones).
                self.activate_doc(idx);
                self.after_save_as = Some(action);
                self.request_dialog(DialogKind::SaveAs);
                return;
            };
            if let Err(err) = self.editors[idx].save_to(std::path::Path::new(&source)) {
                self.activate_doc(idx);
                self.notify(format!("Could not save {source}: {err}"));
                return;
            }
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_tabs(&self.editors);
        }
        self.perform(action);
    }
}
