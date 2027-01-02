//! Saving, and the native Open / Save As dialogs.

use crate::app::{Application, DialogKind, DialogResult};

impl Application {
    /// Ctrl+S: write the active document to its file, clear the dirty flag,
    /// and refresh the git gutter (the file may now match HEAD again).
    pub(crate) fn save_active(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let Some(source) = self.editors[doc].source.clone() else {
            // Untitled document: ask where to save it.
            self.request_dialog(DialogKind::SaveAs);
            return;
        };
        if self.changed_under(doc) {
            return;
        }
        if self.settings.format_on_save {
            self.format_active(false);
        }
        if let Err(err) = self.editors[doc].save_to(std::path::Path::new(&source)) {
            self.notify(format!("Could not save {source}: {err}"));
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[doc]);
            state.ask_gutter(doc, &self.editors[doc]);
            state.window.request_redraw();
        }
        self.notify_doc_change(); // servers hear of the save
        self.refresh_after_save();
        // Saving the keymap file applies it.
        if Self::is_keymap_file(&source) {
            self.reload_keymap(true);
        }
        // The same for the settings file, and the snippets.
        if Self::is_settings_file(&source) || self.is_project_settings_file(&source) {
            self.load_settings(true);
        }
        if Self::is_snippets_file(&source) {
            self.reload_snippets(true);
        }
    }

    /// Write every document with unsaved changes to its file. Untitled
    /// documents stay as they are: each would need a name first.
    pub(crate) fn save_all(&mut self) {
        let active = self.window_state.as_ref().map(|s| s.active_doc());
        let (mut saved, mut untitled, mut failed) = (0, 0, None);
        let mut config = Vec::new();
        for doc in 0..self.editors.len() {
            if !self.editors[doc].dirty || self.editors[doc].read_only {
                continue;
            }
            let Some(source) = self.editors[doc].source.clone() else {
                untitled += 1;
                continue;
            };
            if self.changed_under(doc) {
                failed = Some(format!(
                    "{source} was changed on disk and is not saved: save again to overwrite that change"
                ));
                continue;
            }
            if Some(doc) == active && self.settings.format_on_save {
                self.format_active(false);
            }
            match self.editors[doc].save_to(std::path::Path::new(&source)) {
                Ok(()) => {
                    saved += 1;
                    config.push(source);
                }
                Err(err) => failed = Some(format!("Could not save {source}: {err}")),
            }
            if let Some(state) = self.window_state.as_mut() {
                state.ask_gutter(doc, &self.editors[doc]);
            }
        }
        if let (Some(state), Some(active)) = (self.window_state.as_mut(), active) {
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[active]);
            state.window.request_redraw();
        }
        self.notify_doc_change(); // servers hear of the saves
        self.refresh_after_save();
        // Saving the keymap or the settings file applies it.
        if config.iter().any(|source| Self::is_keymap_file(source)) {
            self.reload_keymap(true);
        }
        if config
            .iter()
            .any(|source| Self::is_settings_file(source) || self.is_project_settings_file(source))
        {
            self.load_settings(true);
        }
        if config.iter().any(|source| Self::is_snippets_file(source)) {
            self.reload_snippets(true);
        }
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut notice = match (saved, failed) {
            (_, Some(failure)) => failure,
            (0, None) => "Nothing to save".to_string(),
            (n, None) => format!("Saved {n} file{}", plural(n)),
        };
        if untitled > 0 {
            notice.push_str(&format!(
                "; {untitled} untitled document{} not saved",
                plural(untitled)
            ));
        }
        self.notify(notice);
    }

    /// Show a native file dialog. It runs on its own thread — a blocking
    /// dialog on the UI thread would freeze the window — and its result
    /// comes back through `dialog_rx`, with the event loop woken to collect
    /// it (see `drain_dialogs`).
    pub(crate) fn request_dialog(&mut self, kind: DialogKind) {
        if self.dialog_open {
            self.after_save_as = None;
            return; // one dialog at a time
        }
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let editor_id = editor.id;
        // Start where the user is working: next to the active file, else in
        // the file tree's folder.
        let file = editor.source.as_deref().map(std::path::PathBuf::from);
        let start_dir = file
            .as_deref()
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .or_else(|| self.window_state.as_ref()?.sidebar_root.clone())
            // Dialogs want an absolute directory.
            .and_then(|p| crate::platform::canonicalize(p).ok());
        let file_name = file
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string());

        let tx = self.dialog_tx.clone();
        let wake = self.lsp_wakeup.clone();
        self.dialog_open = true;
        // A scenario's app opens no dialog: the scenario said what it
        // answers.
        #[cfg(any(test, feature = "self-test"))]
        if let Some(answer) = self.dialog_answer(kind, editor_id) {
            let _ = tx.send(answer);
            if let Some(wake) = wake {
                let _ = wake.send_event(());
            }
            return;
        }
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(dir) = start_dir {
                dialog = dialog.set_directory(dir);
            }
            let result = match kind {
                DialogKind::OpenFile => dialog
                    .set_title("Open File")
                    .pick_files()
                    .map(DialogResult::OpenFiles),
                DialogKind::OpenFolder => dialog
                    .set_title("Open Folder")
                    .pick_folder()
                    .map(DialogResult::OpenFolder),
                DialogKind::SaveAs => {
                    if let Some(name) = file_name {
                        dialog = dialog.set_file_name(name);
                    }
                    dialog
                        .set_title("Save As")
                        .save_file()
                        .map(|path| DialogResult::SaveAs(editor_id, path))
                }
            };
            let _ = tx.send(result.unwrap_or(DialogResult::Cancelled));
            if let Some(wake) = wake {
                let _ = wake.send_event(());
            }
        });
    }

    /// Apply the results of finished file dialogs (woken by `user_event`).
    pub(crate) fn drain_dialogs(&mut self) {
        while let Ok(result) = self.dialog_rx.try_recv() {
            self.dialog_open = false;
            match result {
                // Cancelling a Save As also cancels the close/quit that
                // was waiting for it.
                DialogResult::Cancelled => self.after_save_as = None,
                DialogResult::OpenFiles(paths) => {
                    for path in paths {
                        self.open_file(path);
                    }
                }
                DialogResult::OpenFolder(path) => self.open_folder_chosen(path),
                DialogResult::SaveAs(id, path) => {
                    // The tab may have moved (or been closed) meanwhile.
                    let Some(idx) = self.editors.iter().position(|e| e.id == id) else {
                        continue;
                    };
                    if let Err(err) = self.editors[idx].save_to(&path) {
                        self.after_save_as = None;
                        self.notify(format!("Could not save {}: {err}", path.display()));
                        continue;
                    }
                    // The name (and maybe the language) changed: refresh
                    // tabs, title, highlighting, gutter and the file tree.
                    if let Some(state) = self.window_state.as_mut() {
                        state.rehighlight_doc(idx, &self.editors[idx]);
                        state.rebuild_sidebar();
                    }
                    self.sync_active_tab();
                    // Saving was the first half of a guarded close/quit:
                    // carry on (saving any further unsaved documents).
                    if let Some(action) = self.after_save_as.take() {
                        self.save_then(action);
                    }
                }
            }
        }
    }
}
