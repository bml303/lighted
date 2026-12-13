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

    /// Would `action` lose `editor`'s unsaved changes? Quitting loses
    /// nothing of the documents the session keeps, and with hot exit
    /// (`keeps_unsaved`) nothing of files either; leaving a folder then
    /// loses nothing at all.
    fn loses(&self, action: PendingAction, editor: &Editor) -> bool {
        editor.dirty
            && match action {
                PendingAction::CloseTab(id) => editor.id == id,
                PendingAction::Quit => {
                    !(self.lives_in_session(editor) || self.keeps_unsaved(editor))
                }
                PendingAction::OpenFolder => {
                    !(self.goes_along(editor) || self.keeps_unsaved(editor))
                }
            }
    }

    /// Carry out `action`, which loses every document's unsaved changes —
    /// or, if there are any, ask first.
    pub(crate) fn perform_unless_unsaved(&mut self, action: PendingAction) {
        let dirty: Vec<&Editor> = self
            .editors
            .iter()
            .filter(|e| self.loses(action, e))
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
                if self.keep_unsaved(false) {
                    self.should_quit = true;
                }
            }
            PendingAction::OpenFolder => {
                if let Some(path) = self.next_folder.take() {
                    // (The folder being left keeps its tabs for next time,
                    // and with hot exit what is unsaved in its files.)
                    self.save_session();
                    if !self.keep_unsaved(true) {
                        return;
                    }
                    let along = self.take_along();
                    self.close_all_tabs();
                    self.bring_along(along);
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
                _ => self.loses(action, e),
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

    /// The documents that go along to the next folder (`goes_along`),
    /// taken out of their tabs (an empty document in their place) to be
    /// shown again by `bring_along` once the tabs are closed.
    fn take_along(&mut self) -> Vec<Editor> {
        let mut along = Vec::new();
        for doc in 0..self.editors.len() {
            let editor = &self.editors[doc];
            if self.goes_along(editor) && (editor.dirty || editor.lines() != [""]) {
                along.push(std::mem::replace(
                    &mut self.editors[doc],
                    Editor::new_empty(),
                ));
            }
        }
        along
    }

    /// Show the documents `take_along` took, in place of the empty one
    /// all tabs were closed to.
    fn bring_along(&mut self, along: Vec<Editor>) {
        if along.is_empty() {
            return;
        }
        for editor in along {
            self.editors.push(editor);
            self.show_new_document();
        }
        if let Some(view) = self
            .window_state
            .as_ref()
            .and_then(|state| state.views_of(0).first().copied())
        {
            self.force_close_tab_at(view);
        }
    }
}
