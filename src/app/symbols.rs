//! More from the language server about the symbol at the cursor: where it
//! is used, renaming it everywhere, and — while the arguments of a call
//! are typed — that function's signature.
//!
//! All three are questions answered later, like a hover's (see
//! `app::navigate`).

use std::path::{Path, PathBuf};

use glyphon::Cursor;
use serde_json::Value;
use winit::keyboard::KeyCode;

use crate::app::Application;
use crate::app::navigate::{Question, word_around};
use crate::app::palette::project_root_of;
use crate::app::preview::render_markdown;
use crate::editor::Pos;
use crate::lsp::{self, TextEdit};
use crate::markdown::{Style, Tone};
use crate::view::palette::{PaletteMode, Place};
use crate::view::style::lsp_char_to_byte;

/// `text` with `edits` made to it. The edits are positions in `text` as
/// it is, in any order. Where several start at the same place, their
/// texts come in the order of the list, as the protocol has it: two
/// insertions `A`, `B` there give `AB`.
pub(super) fn apply_text_edits(text: &str, edits: &[TextEdit]) -> String {
    // Where each line starts.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let offset = |(line, character): (usize, usize)| {
        let Some(&start) = starts.get(line) else {
            return text.len();
        };
        let end = starts.get(line + 1).map_or(text.len(), |next| next - 1);
        let line = &text[start..end];
        let line = line.strip_suffix('\r').unwrap_or(line);
        start + lsp_char_to_byte(line, character)
    };
    let mut ranges: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|edit| (offset(edit.start), offset(edit.end), edit.new_text.as_str()))
        .collect();
    // Front to back, those with the same start in the order of the list
    // (the sort keeps it): what is between the ranges is copied.
    ranges.sort_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (start, end, new_text) in ranges {
        // (A range that starts inside the one before, which a server must
        // not send, adds its text and takes only what is still there.)
        if start > done {
            out.push_str(&text[done..start]);
        }
        out.push_str(new_text);
        done = done.max(end).max(start);
    }
    out.push_str(&text[done..]);
    out
}

/// A server's `edits` as edits of a document with the lines `lines`.
///
/// The server knows the text with a line break after the last line (see
/// `app::language`), a document is its lines without it. So an edit that
/// reaches beyond the last line is about that line break, and is turned
/// into one that leaves the document as the file should be, less its
/// final line break.
pub(super) fn document_edits(lines: &[String], edits: &[TextEdit]) -> Vec<(Pos, Pos, String)> {
    let last = lines.len() - 1;
    let end = Pos::new(last, lines[last].len());
    let pos = |(line, character): (usize, usize)| match lines.get(line) {
        Some(text) => Pos::new(line, lsp_char_to_byte(text, character)),
        None => end,
    };
    edits
        .iter()
        .map(|edit| {
            let (mut from, to) = (pos(edit.start), pos(edit.end));
            let mut text = edit.new_text.clone();
            if edit.end.0 > last {
                if edit.start.0 > last {
                    // Added after the final line break.
                    text.insert(0, '\n');
                }
                if text.ends_with('\n') {
                    text.pop();
                } else if text.is_empty() && from.index == 0 && from.line > 0 {
                    // Whole lines removed at the end: the break before
                    // them goes instead of the one after.
                    from = Pos::new(from.line - 1, lines[from.line - 1].len());
                }
            }
            (from, to, text)
        })
        .collect()
}

/// The first paragraph of `markdown`.
fn first_paragraph(markdown: &str) -> &str {
    let text = markdown.trim();
    text.split("\n\n").next().unwrap_or(text).trim_end()
}

/// "1 file", "3 files".
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl Application {
    /// The cursor of the active document.
    fn active_cursor(&self) -> Option<Cursor> {
        let state = self.window_state.as_ref()?;
        Some(self.editors[state.active_doc()].cursor)
    }

    /// The open document that is the file `path`, if there is one.
    pub(super) fn editor_of(&self, path: &Path) -> Option<usize> {
        let canonical = crate::platform::canonicalize(path).ok();
        self.editors.iter().position(|editor| {
            editor.source.as_deref().is_some_and(|source| {
                let source = Path::new(source);
                source == path
                    || (canonical.is_some()
                        && crate::platform::canonicalize(source).ok() == canonical)
            })
        })
    }

    // ---- Where a symbol is used ----

    /// Ask where the symbol at the cursor is used; the answer opens a list
    /// to pick from (see `references_response`).
    pub(crate) fn find_references(&mut self) {
        let Some(at) = self.active_cursor() else {
            return;
        };
        self.references_pending = self.ask_server(Question::References, at);
        if self.references_pending.is_none() {
            self.notify("No language server for this file".to_string());
        }
    }

    /// A response arrived from `server`: if it answers the pending
    /// references request, list the places. Returns whether it was that
    /// answer.
    pub(crate) fn references_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.references_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.references_pending = slot;
            return false;
        };
        if pending.is_none() {
            return true;
        }
        // (Paths are shown relative to the project; with no folder, whole.)
        let Some(root) = self
            .window_state
            .as_ref()
            .map(|state| project_root_of(state).unwrap_or_default())
        else {
            return true;
        };
        let root = crate::platform::canonicalize(&root).unwrap_or(root);
        // The lines the places are on: of open documents as they are in
        // their tabs, of other files as they are on disk.
        let mut texts: Vec<(PathBuf, Vec<String>)> = Vec::new();
        let mut places = Vec::new();
        for location in lsp::parse_locations(&message["result"]) {
            let Some(path) = lsp::uri_to_path(&location.uri) else {
                continue;
            };
            let known = match texts.iter().position(|(known, _)| *known == path) {
                Some(known) => known,
                None => {
                    let lines = match self.editor_of(&path) {
                        Some(doc) => self.editors[doc].lines().to_vec(),
                        None => crate::platform::read_text(&path)
                            .map(|text| text.lines().map(String::from).collect())
                            .unwrap_or_default(),
                    };
                    texts.push((path.clone(), lines));
                    texts.len() - 1
                }
            };
            let text = texts[known].1.get(location.line).cloned();
            let text = text.unwrap_or_default();
            let start = lsp_char_to_byte(&text, location.character);
            // (A usage does not span lines; one that claims to ends with
            // its first.)
            let end = if location.end.0 == location.line {
                lsp_char_to_byte(&text, location.end.1).max(start)
            } else {
                text.len()
            };
            let shown = path.strip_prefix(&root).unwrap_or(&path);
            places.push(Place {
                shown: shown.display().to_string(),
                path,
                line: location.line,
                text,
                start,
                end,
            });
        }
        if places.is_empty() {
            self.notify("No references found".to_string());
            return true;
        }
        places.sort_by(|a, b| (&a.shown, a.line, a.start).cmp(&(&b.shown, b.line, b.start)));
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::References { places }, String::new());
        }
        true
    }

    // ---- Renaming a symbol ----

    /// Ask the user for a new name for the symbol at the cursor (see
    /// `rename_to`).
    pub(crate) fn rename_symbol(&mut self) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let editor = &self.editors[state.active_doc()];
        let at = editor.cursor;
        let open_in_server = self.lsp_server.is_some()
            && editor
                .source
                .as_deref()
                .is_some_and(|source| Some(lsp::path_to_uri(Path::new(source))) == self.lsp_uri);
        if !open_in_server {
            self.notify("No language server for this file".to_string());
            return;
        }
        let line = &editor.lines()[at.line];
        let (start, end) = word_around(line, at.index);
        if start == end {
            self.notify("Nothing to rename here".to_string());
            return;
        }
        let from = line[start..end].to_string();
        self.rename_at = Some((editor.id, editor.revision(), at));
        if let Some(state) = self.window_state.as_mut() {
            let all = 0..from.len();
            state.open_palette(PaletteMode::Rename { from: from.clone() }, from);
            state.palette_select_input(all); // typing replaces it
        }
    }

    /// The new name was typed: ask the server what has to change (the
    /// answer makes the changes, see `rename_response`).
    pub(crate) fn rename_to(&mut self, name: String) {
        let Some((editor_id, revision, at)) = self.rename_at.take() else {
            return;
        };
        let unchanged = self.window_state.as_ref().is_some_and(|s| {
            let editor = &self.editors[s.active_doc()];
            editor.id == editor_id && editor.revision() == revision
        });
        if !unchanged {
            self.notify("The text changed meanwhile; nothing renamed".to_string());
            return;
        }
        self.rename_pending = self.ask_server(Question::Rename(name), at);
        if self.rename_pending.is_none() {
            self.notify("No language server for this file".to_string());
        }
    }

    /// A response arrived from `server`: if it answers the pending rename
    /// request, make the changes it lists. Returns whether it was that
    /// answer.
    ///
    /// Open documents are changed in their tabs, as one undo step each;
    /// one that had no unsaved changes is saved again right away, so that
    /// the files agree with each other. Files that are not open are
    /// changed on disk.
    pub(crate) fn rename_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.rename_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.rename_pending = slot;
            return false;
        };
        let (Some(pending), Some(active)) =
            (pending, self.window_state.as_ref().map(|s| s.active_doc()))
        else {
            return true;
        };
        if let Some(error) = message["error"]["message"].as_str() {
            self.notify(format!("Cannot rename: {error}"));
            return true;
        }
        if self.editors[active].revision() != pending.revision {
            self.notify("The text changed meanwhile; nothing renamed".to_string());
            return true;
        }
        let files = lsp::parse_workspace_edit(&message["result"]);
        if files.is_empty() {
            self.notify("Nothing to rename".to_string());
            return true;
        }
        let outcome = self.apply_workspace_edit(files, true);
        self.notify(match outcome {
            Ok((places, files)) => format!(
                "Renamed {} in {}",
                count(places, "place"),
                count(files, "file")
            ),
            Err(problem) => problem,
        });
        true
    }

    /// Make the changes a server lists, file by file (as URIs). Returns
    /// how many changes were made in how many files, or what went wrong.
    ///
    /// Open documents are changed in their tabs, as one undo step each;
    /// with `save_clean`, one that had no unsaved changes is saved again
    /// right away. Files that are not open are changed on disk.
    pub(super) fn apply_workspace_edit(
        &mut self,
        files: Vec<(String, Vec<TextEdit>)>,
        save_clean: bool,
    ) -> Result<(usize, usize), String> {
        // First see that every change can be made; then make them all.
        enum Target {
            Open(usize),
            OnDisk(PathBuf, String),
        }
        let mut targets = Vec::new();
        for (uri, edits) in files {
            let Some(path) = lsp::uri_to_path(&uri) else {
                return Err(format!("Nothing changed: {uri} is not a file"));
            };
            let target = match self.editor_of(&path) {
                // A file the server does not have open it knows as it is
                // on disk: its changes would not fit unsaved ones.
                Some(doc)
                    if self.editors[doc].dirty
                        && !self.lsp_open.contains_key(&self.editors[doc].id) =>
                {
                    let name = self.editors[doc].title();
                    return Err(format!("Save {name} first: it would be changed, too"));
                }
                Some(doc) => Target::Open(doc),
                None => match crate::platform::read_text(&path) {
                    Ok(text) => Target::OnDisk(path, text),
                    Err(err) => {
                        return Err(format!("Nothing changed: {}: {err}", path.display()));
                    }
                },
            };
            targets.push((target, edits));
        }

        let (mut changes, mut failed) = (0, Vec::new());
        let changed_files = targets.len();
        for (target, edits) in targets {
            changes += edits.len();
            match target {
                Target::Open(doc) => {
                    let editor = &mut self.editors[doc];
                    let was_saved = !editor.dirty;
                    let edits = document_edits(editor.lines(), &edits);
                    editor.apply_edits(&edits);
                    if save_clean
                        && was_saved
                        && let Some(source) = editor.source.clone()
                        && let Err(err) = editor.save_to(Path::new(&source))
                    {
                        failed.push(format!("{source}: {err}"));
                    }
                    if let Some(state) = self.window_state.as_mut() {
                        state.ask_gutter(doc, &self.editors[doc]);
                    }
                }
                Target::OnDisk(path, text) => {
                    if let Err(err) =
                        crate::backup::write_file(&path, apply_text_edits(&text, &edits).as_bytes())
                    {
                        failed.push(format!("{}: {err}", path.display()));
                    }
                }
            }
        }
        self.sync_active_after_edit();
        match failed.first() {
            Some(failure) => Err(format!("Changed, but could not write {failure}")),
            None => Ok((changes, changed_files)),
        }
    }

    // ---- Quick fixes ----

    /// Ask what the server offers to do about the selection, or the place
    /// of the cursor, and the problems reported there; the answer opens a
    /// list to pick from (see `actions_response`).
    pub(crate) fn code_actions(&mut self) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let editor = &self.editors[state.active_doc()];
        let (cursor, anchor) = (editor.cursor, editor.anchor);
        let lines = (cursor.line.min(anchor.line), cursor.line.max(anchor.line));
        let problems = editor
            .diagnostics
            .iter()
            .filter(|d| d.start_line <= lines.1 && d.end_line >= lines.0)
            .map(|d| d.raw.clone())
            .collect();
        self.actions_pending = self.ask_server(Question::Actions(anchor, problems), cursor);
        if self.actions_pending.is_none() {
            self.notify("No language server for this file".to_string());
        }
    }

    /// A response arrived from `server`: if it answers the pending
    /// request for actions, list them. Returns whether it was that answer.
    pub(crate) fn actions_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.actions_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.actions_pending = slot;
            return false;
        };
        let (Some(pending), Some(state)) = (pending, self.window_state.as_mut()) else {
            return true;
        };
        if self.editors[state.active_doc()].revision() != pending.revision {
            return true; // out of date
        }
        let actions = lsp::parse_code_actions(&message["result"]);
        if actions.is_empty() {
            self.notify("Nothing to do here".to_string());
            return true;
        }
        let titles = actions.iter().map(|action| action.title.clone()).collect();
        self.actions = Some((pending.revision, server.to_string(), actions));
        state.open_palette(PaletteMode::Actions { titles }, String::new());
        true
    }

    /// The action at `index` of the list was picked: make its changes.
    pub(crate) fn run_code_action(&mut self, index: usize) {
        let Some((revision, server, mut actions)) = self.actions.take() else {
            return;
        };
        let unchanged = self
            .window_state
            .as_ref()
            .is_some_and(|s| self.editors[s.active_doc()].revision() == revision);
        if !unchanged || index >= actions.len() {
            self.notify("The text changed meanwhile; nothing done".to_string());
            return;
        }
        let action = actions.swap_remove(index);
        if !action.edits.is_empty()
            && let Err(problem) = self.apply_workspace_edit(action.edits, false)
        {
            self.notify(problem);
            return;
        }
        // Then what the server is to do itself. (It learns of the changes
        // just made first: they are sent as they happen.)
        if let Some((command, arguments)) = action.command {
            let sent = self
                .lsp_clients
                .get_mut(&server)
                .and_then(|client| client.execute_command(&command, &arguments));
            if sent.is_none() {
                self.notify("The language server is gone".to_string());
            }
        }
    }

    /// The server asks for changes to be made (`workspace/applyEdit`) —
    /// what a command of its own comes to. Returns the answer it gets.
    pub(crate) fn apply_edit_request(&mut self, params: &Value) -> Value {
        let edits = lsp::parse_workspace_edit(&params["edit"]);
        if edits.is_empty() {
            return serde_json::json!({ "applied": true });
        }
        // The edit says which version of each document it was worked out
        // for. Typed on since, its places are no longer those of the
        // text: made all the same, it changed what stands there now. The
        // server is told it was not applied, and why.
        let stale = lsp::workspace_edit_versions(&params["edit"])
            .iter()
            .any(|(uri, version)| !self.is_current_version(uri, *version));
        if stale {
            let problem = "Nothing changed: the text was edited meanwhile".to_string();
            self.notify(problem.clone());
            return serde_json::json!({ "applied": false, "failureReason": problem });
        }
        match self.apply_workspace_edit(edits, false) {
            Ok(_) => serde_json::json!({ "applied": true }),
            Err(problem) => {
                self.notify(problem.clone());
                serde_json::json!({ "applied": false, "failureReason": problem })
            }
        }
    }

    // ---- The signature of the call being typed ----

    /// Ask which call the cursor is in the arguments of; the answer shows
    /// that function's signature (see `signature_response`). `say` tells
    /// the user when there is no server to ask.
    pub(crate) fn request_signature(&mut self, say: bool) {
        self.signature_asked = true;
        let Some(at) = self.active_cursor() else {
            return;
        };
        self.signature_pending = self.ask_server(Question::Signature, at);
        if say && self.signature_pending.is_none() {
            self.notify("No language server for this file".to_string());
        }
    }

    /// A key went to the document. Typing `(` or `,` (whatever the server
    /// names) asks for the signature; while it shows, so does every key
    /// but Escape, to follow the cursor from parameter to parameter and
    /// out of the call.
    pub(crate) fn signature_after_key(&mut self, key_code: Option<KeyCode>, typed: Option<&str>) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let typed = typed.and_then(|text| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        });
        let is_trigger = typed.is_some_and(|c| {
            self.lsp_server
                .as_ref()
                .and_then(|server| self.lsp_clients.get(server))
                .is_some_and(|client| client.is_signature_trigger(c))
        });
        if is_trigger || (state.signature_open() && key_code != Some(KeyCode::Escape)) {
            self.request_signature(false);
        }
    }

    /// A response arrived from `server`: if it answers the pending
    /// signature request, show the signature — or, outside of any call,
    /// stop showing one. Returns whether it was that answer.
    pub(crate) fn signature_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.signature_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.signature_pending = slot;
            return false;
        };
        let (Some(pending), Some(state)) = (pending, self.window_state.as_mut()) else {
            return true;
        };
        let editor = &self.editors[state.active_doc()];
        let moved =
            (editor.cursor.line, editor.cursor.index) != (pending.at.line, pending.at.index);
        if editor.revision() != pending.revision || moved {
            return true; // out of date; a newer question is on its way
        }
        let Some(signature) = lsp::parse_signature_help(&message["result"]) else {
            if state.signature_open() {
                state.close_hover();
            }
            return true;
        };
        // The signature as code of the document's language, then the
        // start of what the server says about the function.
        let tag = editor
            .source
            .as_deref()
            .and_then(crate::language::for_path)
            .map_or("", |language| language.name);
        let mut markdown = format!("```{tag}\n{}\n```", signature.label);
        if let Some(documentation) = &signature.documentation {
            markdown.push_str("\n\n");
            markdown.push_str(first_paragraph(documentation));
        }
        let mut lines = render_markdown(&mut self.preview_highlighters, &state.theme, &markdown);
        // The parameter being typed stands out.
        if let Some(parameter) = signature.parameter {
            let mut start = 0; // of the line, in the label
            for (text, line) in signature
                .label
                .split('\n')
                .zip(lines.iter_mut().filter(|line| line.code))
            {
                let from = parameter.start.max(start) - start;
                let to = (parameter.end.saturating_sub(start)).min(text.len());
                // (Code is shown indented.)
                let indent = line.text.len() - text.len().min(line.text.len());
                if line.text.ends_with(text) && from < to {
                    let style = Style {
                        bold: true,
                        mono: true,
                        tone: Tone::Link,
                        ..Style::default()
                    };
                    line.spans.push((indent + from..indent + to, style));
                }
                start += text.len() + 1;
            }
        }
        state.show_signature(&lines, pending.at);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(start: (usize, usize), end: (usize, usize), new_text: &str) -> TextEdit {
        TextEdit {
            start,
            end,
            new_text: new_text.to_string(),
        }
    }

    #[test]
    fn edits_are_made_to_text_whatever_their_order() {
        let text = "let foo = 1;\r\nfoo + foo\nend\n";
        let edits = [
            edit((1, 6), (1, 9), "number"),
            edit((0, 4), (0, 7), "number"),
            edit((1, 0), (1, 3), "n"),
        ];
        assert_eq!(
            apply_text_edits(text, &edits),
            "let number = 1;\r\nn + number\nend\n"
        );
        // Positions count UTF-16 units; ones past the text mean its end.
        assert_eq!(
            apply_text_edits("gr\u{f6}\u{df}e x\n", &[edit((0, 6), (0, 7), "y")]),
            "gr\u{f6}\u{df}e y\n"
        );
        assert_eq!(
            apply_text_edits("a\n", &[edit((5, 0), (5, 0), "b")]),
            "a\nb"
        );
        assert_eq!(apply_text_edits("a", &[]), "a");
    }

    #[test]
    fn edits_at_the_same_place_keep_the_order_of_the_list() {
        // Two insertions: they were made back to front, each before the
        // other's text, which gave "BA".
        let at = |text| edit((0, 4), (0, 4), text);
        assert_eq!(
            apply_text_edits("use x;\n", &[at("A"), at("B")]),
            "use ABx;\n"
        );
        // An insertion, then a replacement from the same place: the
        // replacement took the inserted text for part of its range.
        let edits = [edit((0, 0), (0, 0), "x"), edit((0, 0), (0, 3), "bar")];
        assert_eq!(apply_text_edits("foo\n", &edits), "xbar\n");
        // Ranges that overlap, which no server should send, do not take
        // the text apart (they were an index out of range).
        let edits = [edit((0, 1), (0, 3), "X"), edit((0, 2), (0, 5), "Y")];
        assert_eq!(apply_text_edits("abcdefg\n", &edits), "aXYfg\n");
    }

    /// `signature_response` finds the label's lines among the rendered
    /// ones by their text, which is indented.
    #[test]
    fn a_code_block_renders_as_its_own_lines() {
        let lines = crate::markdown::render(
            "```rust\nfn f(\n    a: i32,\n)\n```\n\nDocs.",
            &mut |_, code| vec![Vec::new(); code.len()],
        );
        let code: Vec<&str> = lines
            .iter()
            .filter(|line| line.code)
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(code, ["  fn f(", "      a: i32,", "  )"]);
    }

    #[test]
    fn edits_beyond_the_last_line_keep_the_document_without_its_final_break() {
        // What the file should be after `edits` to "{text}\n", and what
        // the document then is: the same, less the final line break.
        let check = |text: &str, edits: &[TextEdit]| {
            let file = apply_text_edits(&format!("{text}\n"), edits);
            let mut editor = crate::editor::Editor::new_empty();
            editor.paste(text);
            let edits = document_edits(editor.lines(), edits);
            editor.apply_edits(&edits);
            let wanted = file.strip_suffix('\n').unwrap_or(&file);
            assert_eq!(editor.text(), wanted, "{text:?}");
        };
        // Within the text.
        check("a\nb", &[edit((0, 0), (0, 1), "x")]);
        // Blank lines at the end removed.
        check("a\n\n", &[edit((1, 0), (3, 0), "")]);
        check("a\n\n", &[edit((0, 1), (3, 0), "\n")]);
        // Text added after the last line, with and without a break.
        check("a", &[edit((1, 0), (1, 0), "b\n")]);
        check("a", &[edit((1, 0), (1, 0), "b\nc\n")]);
        // The whole text replaced.
        check("a\nb", &[edit((0, 0), (2, 0), "x\ny\n")]);
        check("a\nb", &[edit((1, 0), (2, 0), "c\n")]);
    }

    #[test]
    fn documentation_is_cut_to_its_first_paragraph() {
        assert_eq!(
            first_paragraph("One.\nStill one.\n\nTwo."),
            "One.\nStill one."
        );
        assert_eq!(first_paragraph("\n\nOnly.\n"), "Only.");
        assert_eq!(first_paragraph(""), "");
    }
}
