//! Status-bar notices and the unsaved-changes guard: the save / discard /
//! cancel prompt shown before a tab close or quit would lose changes.

use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::{Application, DialogKind, PendingAction};
use crate::command::Mods;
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
            winit::keyboard::Key::Character(c) => c.chars().next(),
            _ => None,
        };
        let escape = matches!(key_event.physical_key, PhysicalKey::Code(KeyCode::Escape));
        let mods = self
            .window_state
            .as_ref()
            .map_or(Mods::default(), |s| Mods::from_state(s.modifiers));
        match prompt_answer(letter, escape, mods, key_event.repeat) {
            Some(Answer::Save) => {
                self.end_prompt();
                self.save_then(action);
            }
            Some(Answer::Discard) => {
                self.end_prompt();
                self.perform(action);
            }
            Some(Answer::Cancel) => self.end_prompt(),
            None => {} // anything else: keep asking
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
            // (Not over another program's change, without a word: the
            // close or the quit is off, and the notice says why.)
            if self.changed_under(idx) {
                let said = self.window_state.as_mut().and_then(|s| s.notice.take());
                self.activate_doc(idx);
                if let Some(said) = said {
                    self.notify(said);
                }
                return;
            }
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

/// An answer to the unsaved-changes prompt.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Answer {
    Save,
    Discard,
    Cancel,
}

/// What a key press answers the unsaved-changes prompt: S or Y saves, D or
/// N discards, Escape takes the question back. Only a key pressed for it
/// counts: not a shortcut (Ctrl+D after a mistaken Ctrl+W discarded the
/// changes), and not a key still held from before the question.
fn prompt_answer(letter: Option<char>, escape: bool, mods: Mods, repeat: bool) -> Option<Answer> {
    if escape {
        return Some(Answer::Cancel);
    }
    if mods.ctrl || mods.alt || mods.cmd || repeat {
        return None;
    }
    match letter?.to_ascii_lowercase() {
        's' | 'y' => Some(Answer::Save),
        'd' | 'n' => Some(Answer::Discard),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_key_pressed_for_it_answers_the_prompt() {
        let plain = Mods::default();
        let shift = Mods {
            shift: true,
            ..plain
        };
        assert_eq!(
            prompt_answer(Some('s'), false, plain, false),
            Some(Answer::Save)
        );
        assert_eq!(
            prompt_answer(Some('Y'), false, shift, false),
            Some(Answer::Save)
        );
        assert_eq!(
            prompt_answer(Some('d'), false, plain, false),
            Some(Answer::Discard)
        );
        assert_eq!(
            prompt_answer(Some('n'), false, plain, false),
            Some(Answer::Discard)
        );
        assert_eq!(prompt_answer(Some('x'), false, plain, false), None);
        assert_eq!(prompt_answer(None, false, plain, false), None);

        // A shortcut is no answer: Ctrl+D, Ctrl+N, Cmd+S, Alt+D.
        for held in [
            Mods {
                ctrl: true,
                ..plain
            },
            Mods { cmd: true, ..plain },
            Mods { alt: true, ..plain },
            Mods {
                ctrl: true,
                shift: true,
                ..plain
            },
        ] {
            for letter in ['s', 'y', 'd', 'n'] {
                assert_eq!(prompt_answer(Some(letter), false, held, false), None);
            }
        }
        // Nor is a key held down since before the question.
        assert_eq!(prompt_answer(Some('d'), false, plain, true), None);

        // Escape takes the question back, however it is pressed.
        assert_eq!(
            prompt_answer(None, true, plain, false),
            Some(Answer::Cancel)
        );
        assert_eq!(prompt_answer(None, true, plain, true), Some(Answer::Cancel));
    }
}
