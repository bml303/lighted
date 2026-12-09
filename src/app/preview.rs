//! The Markdown preview: a read-only tab, in the pane next to its source,
//! that shows the source laid out (see `markdown`) and follows it as it is
//! edited.

use crate::app::Application;
use crate::editor::{Editor, PreviewOf};
use std::collections::HashMap;

use crate::highlight::Highlighter;
use crate::language;
use crate::markdown;
use crate::theme::Theme;

impl Application {
    /// Ctrl+Shift+V: open the preview of the active Markdown document in
    /// the pane to the right (a new one, if there is none) — or close it,
    /// if it is open. The keyboard stays with the source.
    pub(crate) fn toggle_preview(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let source = &self.editors[doc];
        // From the preview itself, or with one open: close it.
        let open = match source.preview {
            Some(_) => Some(active),
            None => self
                .editors
                .iter()
                .position(|editor| {
                    editor
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.source == source.id)
                })
                .and_then(|doc| self.view_of(doc)),
        };
        if let Some(idx) = open {
            self.force_close_tab_at(idx);
            return;
        }
        let is_markdown = source
            .source
            .as_deref()
            .and_then(language::for_path)
            .is_some_and(|language| language.name == "markdown");
        if !is_markdown {
            self.notify("Preview is for Markdown files".to_string());
            return;
        }

        let mut preview = Editor::new_empty();
        preview.read_only = true;
        preview.preview = Some(PreviewOf {
            source: source.id,
            title: source.title(),
            seen: None,
        });
        self.editors.push(preview);
        let doc = self.editors.len() - 1;
        if let Some(state) = self.window_state.as_mut() {
            let new = state.add_view(&self.editors[doc], doc);
            // Into the pane on the right; if there is none, one of its own.
            if !state.panes.move_to_neighbor(new, 1) {
                state.panes.split(new);
            }
            state.panes.show(active);
            state.reflow_text();
        }
        self.sync_previews();
        self.sync_active_tab();
    }

    /// Bring every preview up to date with its source. Costs a comparison
    /// per preview when nothing has changed. (A preview whose source was
    /// closed keeps showing what it last did.)
    pub(crate) fn sync_previews(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        for idx in 0..self.editors.len() {
            let Some(preview) = self.editors[idx].preview.as_ref() else {
                continue;
            };
            let Some(source) = self.editors.iter().find(|e| e.id == preview.source) else {
                continue;
            };
            if preview.seen == Some(source.revision()) {
                continue;
            }
            let (revision, title) = (source.revision(), source.title());
            let lines = render_markdown(
                &mut self.preview_highlighters,
                &state.theme,
                &source.lines().join("\n"),
            );

            let editor = &mut self.editors[idx];
            let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            editor.read_only = false;
            editor.reload(&text.join("\n"));
            editor.read_only = true;
            let retitled = editor.preview.as_ref().is_some_and(|p| p.title != title);
            editor.preview = Some(PreviewOf {
                source: source_id(editor),
                title,
                seen: Some(revision),
            });
            for view in state.views_of(idx) {
                state.set_preview(view, &lines, &self.editors[idx]);
                if view == state.active {
                    state.sync_cursor(&self.editors[idx]);
                }
            }
            if retitled {
                state.rebuild_tabs(&self.editors);
            }
        }
    }
}

/// Lay out Markdown `source` (see `markdown::render`), its code blocks
/// colored like files of their languages. `highlighters` are kept between
/// calls, by the file name standing for the language: building one
/// compiles a query.
pub(crate) fn render_markdown(
    highlighters: &mut HashMap<String, Highlighter>,
    theme: &Theme,
    source: &str,
) -> Vec<markdown::Line> {
    markdown::render(source, &mut |tag, code| {
        let Some(path) = language::path_for_tag(tag) else {
            return Vec::new();
        };
        let highlighter = highlighters
            .entry(path)
            .or_insert_with_key(|path| Highlighter::new(Some(path), theme));
        highlighter.reset(code);
        (0..code.len())
            .map(|row| {
                let spans = highlighter.line(row);
                spans.iter().map(|s| (s.range.clone(), s.color)).collect()
            })
            .collect()
    })
}

/// The id of the document `editor` is a preview of.
fn source_id(editor: &Editor) -> u64 {
    editor.preview.as_ref().map_or(0, |p| p.source)
}
