//! Changes an agent proposes, for the user to review (MCP, see `app::mcp`).
//!
//! An agent calls `propose_change` with edits (a text that must occur
//! once, and what replaces it) to one or more files. Each file's change is
//! shown in a review tab: a diff tab (see `app::diff`) whose old side is the
//! document as the editor holds it, unsaved changes included. Alt+Enter
//! accepts the whole proposal, Escape rejects it, and closing its tabs
//! rejects it too. The agent learns the decision from `proposal_status`,
//! which can wait for it.
//!
//! Accepting puts each change into its document, as one undo step: a
//! document that had no unsaved changes is saved, and one that had keeps
//! them, with the change added. A file that is not open is written. The
//! edits are applied again to the text as it is when the user accepts, so
//! a document edited in the meantime is changed where the edits still
//! fit; if one no longer does, nothing changes and the proposal can only
//! be rejected.

use crate::command::Command;
use crate::view::palette::PaletteMode;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::Application;
use crate::editor::{DiffOf, Editor, Pos, TextFormat};
use crate::git::DiffKind;
use crate::linediff::{self, Line};
use crate::mcp::socket::Reply;

/// How long `proposal_status` may wait for a decision: less than the
/// time the socket waits for an answer (see `mcp::socket`).
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(25);

/// How many decided proposals are remembered for `proposal_status`.
const KEPT_DECIDED: usize = 50;

/// One file's part of a proposal.
pub(crate) struct ProposedFile {
    /// Absolute.
    pub(crate) path: PathBuf,
    /// `(old_text, new_text)`, applied in order. An empty `old_text`
    /// stands for the whole of an empty or new file.
    pub(crate) edits: Vec<(String, String)>,
}

/// What became of a proposal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Decision {
    /// Accepted: what each file's change went into.
    Accepted(Vec<String>),
    /// Rejected, and why.
    Rejected(String),
}

pub(crate) struct Proposal {
    pub(crate) id: u64,
    pub(crate) summary: String,
    pub(crate) files: Vec<ProposedFile>,
    pub(crate) decision: Option<Decision>,
    /// For each file, the text its review tab was last drawn from (see
    /// `sync_review_tabs`), and why its edits no longer fit it, if they
    /// do not.
    seen: Vec<Option<Seen>>,
    unfit: Vec<Option<String>>,
}

/// Which text of a file a review tab was drawn from: the open document's
/// at a revision, or the file's as last modified.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Seen {
    Document(u64, u64),
    File(Option<std::time::SystemTime>, u64),
}

/// A `proposal_status` call waiting for the user to decide.
pub(crate) struct Waiter {
    id: u64,
    reply: Reply,
    until: Instant,
}

/// Apply `edits` to `text`, in order. Each `old_text` must occur exactly
/// once in the text as the edits before it left it.
pub(crate) fn apply_edits(text: &str, edits: &[(String, String)]) -> Result<String, String> {
    let mut text = text.to_string();
    for (n, (old, new)) in edits.iter().enumerate() {
        let which = if edits.len() > 1 {
            format!("edit {}: ", n + 1)
        } else {
            String::new()
        };
        if old.is_empty() {
            if !text.is_empty() {
                return Err(format!(
                    "{which}old_text is empty, which only a new or empty file allows"
                ));
            }
            text = new.clone();
            continue;
        }
        let found: Vec<usize> = occurrences(&text, old).take(2).collect();
        match found[..] {
            [at] => text.replace_range(at..at + old.len(), new),
            [] => return Err(format!("{which}old_text does not occur in the text")),
            _ => {
                return Err(format!(
                    "{which}old_text occurs more than once; give more of the text around it"
                ));
            }
        }
    }
    Ok(text)
}

/// The text of the file `path`, which is not open, as the editor would
/// hold it (`\n` line breaks, no byte-order mark, whatever its encoding:
/// see `TextFormat`), so that edits written with `\n` fit a file with
/// `\r\n`. A file that does not exist is empty.
fn file_text(path: &Path) -> Result<String, String> {
    match crate::platform::read_file(path) {
        Ok(bytes) => match TextFormat::decode(&bytes) {
            Some((_, text)) => Ok(text),
            None => Err(format!("{} is not a text file", path.display())),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

/// Write the files of `files` (each its path, the text it has and the
/// text it is to have), all of them or none: if one cannot be written,
/// those written before it get back the text they had, and one that was
/// not there is removed again. The error says what could not be written,
/// and what, if anything, could not be put back.
fn write_all_or_none(files: &[(&Path, &str, &str)]) -> Result<(), String> {
    let mut written: Vec<(&Path, Option<&str>)> = Vec::new();
    for &(path, old, new) in files {
        let was = path.exists().then_some(old);
        let Err(err) = write_file(path, new) else {
            written.push((path, was));
            continue;
        };
        let left: Vec<String> = written
            .iter()
            .rev()
            .filter(|(path, was)| {
                let back = match was {
                    Some(old) => write_file(path, old),
                    None => std::fs::remove_file(path),
                };
                back.is_err()
            })
            .map(|(path, _)| path.display().to_string())
            .collect();
        let shown = path.display();
        return Err(if left.is_empty() {
            format!("Nothing changed: could not write {shown}: {err}")
        } else {
            format!(
                "Could not write {shown}: {err}. Already changed, and not put back: {}",
                left.join(", ")
            )
        });
    }
    Ok(())
}

/// Write `text` (with `\n` line breaks) to the file `path`, which is not
/// open, as it was given, with the file's own line breaks, byte-order
/// mark and encoding. A new file, and the folders it is in, are made.
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    let format = crate::platform::read_file(path)
        .ok()
        .and_then(|old| TextFormat::decode(&old))
        .map(|(format, _)| format)
        .unwrap_or_default();
    let bytes = format.bytes(text).map_err(|c| {
        std::io::Error::other(format!(
            "“{c}” cannot be written in {}, the file's encoding",
            format.encoding.name()
        ))
    })?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| crate::backup::write_file(path, &bytes))
}

/// Where `pattern` occurs in `text`, overlapping occurrences included
/// ("aa" occurs twice in "aaa").
fn occurrences<'a>(text: &'a str, pattern: &'a str) -> impl Iterator<Item = usize> + 'a {
    let mut from = 0;
    std::iter::from_fn(move || {
        let at = from + text.get(from..)?.find(pattern)?;
        // On to the next character, so that a later start is found too.
        from = at + text[at..].chars().next().map_or(1, char::len_utf8);
        Some(at)
    })
}

/// Lines of context kept around each changed block by `edits_between`.
const CONTEXT: usize = 2;

/// Edits (as `propose_change` takes them) that make `old` into `new`: one
/// for each block of changed lines, with up to `CONTEXT` unchanged lines
/// around it so that its text occurs once. Blocks whose context would
/// touch are one edit. If that does not give `new` (a block's text occurs
/// twice even so), the whole text is one edit.
///
/// Edits of a block each keep a proposal acceptable while the text
/// changes elsewhere; one edit of the whole text would not be.
pub(crate) fn edits_between(old: &str, new: &str) -> Vec<(String, String)> {
    let whole = vec![(old.to_string(), new.to_string())];
    if old.is_empty() {
        return whole;
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (
        old.split_inclusive('\n').collect(),
        new.split_inclusive('\n').collect(),
    );
    // The changed blocks: their lines in `a` and in `b`, from–to.
    let mut blocks: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    for step in linediff::diff(&a, &b) {
        match step {
            Line::Same(..) => {
                if let Some((i0, j0)) = open.take() {
                    blocks.push((i0, i, j0, j));
                }
                i += 1;
                j += 1;
            }
            Line::Removed(_) => {
                open.get_or_insert((i, j));
                i += 1;
            }
            Line::Added(_) => {
                open.get_or_insert((i, j));
                j += 1;
            }
        }
    }
    if let Some((i0, j0)) = open {
        blocks.push((i0, i, j0, j));
    }
    // Each with its context; those that then touch, together. (Outside
    // the blocks the lines are the same, so the context is the same on
    // both sides.)
    let mut spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (i0, i1, j0, j1) in blocks {
        let before = CONTEXT.min(i0);
        let after = CONTEXT.min(a.len() - i1);
        let span = (i0 - before, i1 + after, j0 - before, j1 + after);
        match spans.last_mut() {
            Some(last) if last.1 >= span.0 => {
                last.1 = span.1;
                last.3 = span.3;
            }
            _ => spans.push(span),
        }
    }
    let edits: Vec<(String, String)> = spans
        .into_iter()
        .map(|(i0, i1, j0, j1)| (a[i0..i1].concat(), b[j0..j1].concat()))
        .collect();
    match apply_edits(old, &edits) {
        Ok(made) if made == new => edits,
        _ => whole,
    }
}

/// The lines of `text`, as the editor holds them: without the final
/// newline, and none for an empty text.
fn text_lines(text: &str) -> Vec<&str> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n').collect()
}

/// The rows of a review tab showing `old` becoming `new`: each line's
/// text, what it is, and its line in the new text (`None` if removed).
fn review_rows(old: &str, new: &str) -> Vec<(String, DiffKind, Option<usize>)> {
    let (old, new) = (text_lines(old), text_lines(new));
    linediff::diff(&old, &new)
        .into_iter()
        .map(|line| match line {
            Line::Same(_, j) => (new[j].to_string(), DiffKind::Context, Some(j)),
            Line::Removed(i) => (old[i].to_string(), DiffKind::Removed, None),
            Line::Added(j) => (new[j].to_string(), DiffKind::Added, Some(j)),
        })
        .collect()
}

/// The smallest range of `old` to replace to make it `new`: its start and
/// end (byte offsets) and the text that goes there.
fn changed_span<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let room = old.len().min(new.len()) - start;
    let mut end = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    (start, old.len() - end, &new[start..new.len() - end])
}

/// The line and byte in that line of `offset` in `text`.
fn pos_of(text: &str, offset: usize) -> Pos {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let index = offset - before.rfind('\n').map_or(0, |i| i + 1);
    Pos { line, index }
}

impl Application {
    /// The text the editor holds for `path`: its document's, if it is
    /// open, or else the file's. A file that does not exist is empty.
    pub(super) fn current_text(&self, path: &Path) -> Result<(String, Option<usize>), String> {
        if let Some(doc) = self.editor_of(path) {
            // As it will be saved: with a final newline (which the editor
            // does not hold), so that edits fit as they would on disk.
            let mut text = self.editors[doc].text();
            if !text.is_empty() {
                text.push('\n');
            }
            return Ok((text, Some(doc)));
        }
        file_text(path).map(|text| (text, None))
    }

    /// Show a proposal in review tabs, one per file, and remember it.
    /// Returns its id. Fails, showing nothing, if an edit does not fit or
    /// nothing would change.
    pub(crate) fn propose(
        &mut self,
        summary: String,
        files: Vec<ProposedFile>,
    ) -> Result<u64, String> {
        let mut shown = Vec::new();
        for file in &files {
            let (old, _) = self.current_text(&file.path)?;
            let new = apply_edits(&old, &file.edits)
                .map_err(|why| format!("{}: {why}", file.path.display()))?;
            if new != old {
                shown.push((file.path.clone(), review_rows(&old, &new)));
            }
        }
        if shown.is_empty() {
            return Err("the edits change nothing".to_string());
        }
        self.next_request += 1;
        let id = self.next_request;
        for (path, rows) in shown {
            let mut editor = Editor::new_empty();
            let text: Vec<&str> = rows.iter().map(|(text, _, _)| text.as_str()).collect();
            editor.reload(&text.join("\n"));
            editor.read_only = true;
            editor.dirty = false;
            let first = rows
                .iter()
                .position(|(_, kind, _)| *kind != DiffKind::Context)
                .unwrap_or(0);
            let mut rows: Vec<_> = rows
                .into_iter()
                .map(|(_, kind, line)| (kind, line))
                .collect();
            // (An empty document still has one line.)
            rows.resize(editor.lines().len(), (DiffKind::Context, None));
            editor.diff = Some(DiffOf {
                path,
                rows,
                proposal: Some(id),
            });
            self.editors.push(editor);
            self.show_new_document();
            self.select_in_active(first, 0, 0);
        }
        let seen = files.iter().map(|f| Some(self.seen(&f.path))).collect();
        let unfit = vec![None; files.len()];
        self.proposals.push(Proposal {
            id,
            summary,
            files,
            decision: None,
            seen,
            unfit,
        });
        if let Some(state) = self.window_state.as_mut() {
            state.window.request_redraw();
        }
        Ok(id)
    }

    /// Which text of `path` the editor has now (see `Seen`).
    fn seen(&self, path: &Path) -> Seen {
        match self.editor_of(path) {
            Some(doc) => {
                let editor = &self.editors[doc];
                Seen::Document(editor.id, editor.revision())
            }
            None => {
                let meta = std::fs::metadata(path).ok();
                Seen::File(
                    meta.as_ref().and_then(|m| m.modified().ok()),
                    meta.map_or(0, |m| m.len()),
                )
            }
        }
    }

    /// Keep the review tabs of the proposals waiting in step with their
    /// files: when a file has changed (typed in, or written on disk), its
    /// tab shows the edits applied to the text as it is now; if they no
    /// longer fit it, the tab keeps what it showed, and the status line
    /// says why. Costs a comparison per file when nothing has changed.
    pub(crate) fn sync_review_tabs(&mut self) {
        let mut stale = Vec::new();
        for (p, proposal) in self.proposals.iter().enumerate() {
            if proposal.decision.is_some() {
                continue;
            }
            for (f, file) in proposal.files.iter().enumerate() {
                let now = self.seen(&file.path);
                if proposal.seen[f] != Some(now) {
                    stale.push((p, f, now));
                }
            }
        }
        for (p, f, now) in stale {
            let (id, path, edits) = {
                let proposal = &self.proposals[p];
                let file = &proposal.files[f];
                (proposal.id, file.path.clone(), file.edits.clone())
            };
            self.proposals[p].seen[f] = Some(now);
            let rows = self.current_text(&path).and_then(|(old, _)| {
                let new = apply_edits(&old, &edits)?;
                Ok(review_rows(&old, &new))
            });
            match rows {
                Ok(rows) => {
                    self.proposals[p].unfit[f] = None;
                    self.redraw_review_tab(id, &path, rows);
                }
                Err(why) => self.proposals[p].unfit[f] = Some(why),
            }
        }
    }

    /// Show `rows` in the review tab of proposal `id` for `path`.
    fn redraw_review_tab(
        &mut self,
        id: u64,
        path: &Path,
        rows: Vec<(String, DiffKind, Option<usize>)>,
    ) {
        let Some(doc) = self.editors.iter().position(|e| {
            e.diff
                .as_ref()
                .is_some_and(|d| d.proposal == Some(id) && d.path == path)
        }) else {
            return;
        };
        let editor = &mut self.editors[doc];
        let text: Vec<&str> = rows.iter().map(|(text, _, _)| text.as_str()).collect();
        editor.read_only = false;
        editor.reload(&text.join("\n"));
        editor.read_only = true;
        editor.dirty = false;
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(|(_, kind, line)| (kind, line))
            .collect();
        rows.resize(editor.lines().len(), (DiffKind::Context, None));
        if let Some(diff) = editor.diff.as_mut() {
            diff.rows = rows;
        }
        if let Some(state) = self.window_state.as_mut() {
            for view in state.views_of(doc) {
                state.sync_view_text(view, &self.editors[doc]);
            }
            state.set_diff_rows(doc, &self.editors[doc]);
        }
    }

    /// The proposal the active tab shows, if it shows one.
    fn active_proposal(&self) -> Option<u64> {
        let state = self.window_state.as_ref()?;
        self.editors[state.active_doc()].diff.as_ref()?.proposal
    }

    /// What the status bar says in a review tab.
    pub(crate) fn proposal_status_line(&self) -> Option<String> {
        let id = self.active_proposal()?;
        let proposal = self.proposals.iter().find(|p| p.id == id)?;
        let what = if proposal.summary.is_empty() {
            "Proposed change".to_string()
        } else {
            proposal.summary.clone()
        };
        let files = match proposal.files.len() {
            1 => String::new(),
            n => format!(" ({n} files)"),
        };
        // A file changed so that the edits no longer fit says so first.
        let path = self.editors[self.window_state.as_ref()?.active_doc()]
            .diff
            .as_ref()
            .map(|d| d.path.clone());
        let unfit = proposal
            .files
            .iter()
            .zip(&proposal.unfit)
            .find(|(file, unfit)| unfit.is_some() && Some(&file.path) == path.as_ref())
            .or_else(|| {
                proposal
                    .files
                    .iter()
                    .zip(&proposal.unfit)
                    .find(|(_, u)| u.is_some())
            });
        let reason = self.keymap.key_name(Command::RejectChangeWithReason);
        if let Some((file, Some(why))) = unfit {
            let name = file.path.file_name().map_or_else(
                || file.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            return Some(format!(
                "{what}: no longer fits {name} · Esc rejects · {reason} rejects with a reason · {why}"
            ));
        }
        let accept = self.keymap.key_name(Command::AcceptChange);
        Some(format!(
            "{what}{files} · {accept} accepts · Esc rejects · {reason} rejects with a reason"
        ))
    }

    /// The proposal waiting for the active tab's file, if there is just
    /// one; how many there are, otherwise.
    fn proposal_for_active_file(&self) -> Result<u64, usize> {
        let path = self
            .window_state
            .as_ref()
            .and_then(|state| self.editors[state.active_doc()].source.as_deref())
            .map(|source| std::path::absolute(source).unwrap_or_else(|_| source.into()));
        let waiting: Vec<u64> = self
            .proposals
            .iter()
            .filter(|p| p.decision.is_none())
            .filter(|p| {
                path.as_ref()
                    .is_some_and(|path| p.files.iter().any(|f| &f.path == path))
            })
            .map(|p| p.id)
            .collect();
        match waiting[..] {
            [id] => Ok(id),
            _ => Err(waiting.len()),
        }
    }

    /// Alt+Enter, Escape (in a review tab), or the commands: accept or
    /// reject the proposal the active tab shows, or else the one waiting
    /// for the active tab's file.
    pub(crate) fn decide_active_proposal(&mut self, accept: bool) {
        let Some(id) = self.proposal_to_decide() else {
            return;
        };
        if !accept {
            self.decide(id, Decision::Rejected("the user rejected it".to_string()));
            return;
        }
        match self.accept(id) {
            Ok(done) => self.decide(id, Decision::Accepted(done)),
            Err(why) => self.notify(format!("{why} · Esc rejects the proposal")),
        }
    }

    /// The proposal the active tab shows, or else the one waiting for the
    /// active tab's file; if there is none, or more than one, the user is
    /// told so.
    fn proposal_to_decide(&mut self) -> Option<u64> {
        let found = match self.active_proposal() {
            Some(id) => Ok(id),
            None => self.proposal_for_active_file(),
        };
        match found {
            Ok(id) => Some(id),
            Err(0) => {
                self.notify("No proposed change is waiting for this file".to_string());
                None
            }
            Err(n) => {
                self.notify(format!(
                    "{n} proposed changes are waiting for this file: decide in their tabs"
                ));
                None
            }
        }
    }

    /// Alt+R: ask why, then reject the proposal `decide_active_proposal`
    /// would decide; the agent is told the reason.
    pub(crate) fn reject_with_reason_prompt(&mut self) {
        let Some(id) = self.proposal_to_decide() else {
            return;
        };
        let summary = self
            .proposals
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.summary.clone())
            .unwrap_or_default();
        let what = format!(
            "\n  Enter rejects \"{summary}\" and tells the agent why · Esc keeps it waiting"
        );
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::RejectReason { id, what }, String::new());
        }
    }

    /// Reject proposal `id`, for `reason` (none given: just rejected).
    pub(crate) fn reject_with_reason(&mut self, id: u64, reason: String) {
        let still_waiting = self
            .proposals
            .iter()
            .any(|p| p.id == id && p.decision.is_none());
        if !still_waiting {
            return;
        }
        let why = match reason.trim() {
            "" => "the user rejected it".to_string(),
            reason => format!("the user rejected it: {reason}"),
        };
        self.decide(id, Decision::Rejected(why));
    }

    /// Make the changes of proposal `id`: all of them, or (if one no
    /// longer fits) none. Returns what each file's change went into.
    fn accept(&mut self, id: u64) -> Result<Vec<String>, String> {
        let Some(proposal) = self.proposals.iter().find(|p| p.id == id) else {
            return Err("The proposal is gone".to_string());
        };
        // First see that every edit still fits; then make them all.
        let mut changes = Vec::new();
        for file in &proposal.files {
            let (old, doc) = self.current_text(&file.path)?;
            let new = apply_edits(&old, &file.edits).map_err(|why| {
                let name = file.path.file_name().unwrap_or(file.path.as_os_str());
                format!("{} changed since: {why}", name.to_string_lossy())
            })?;
            changes.push((file.path.clone(), doc, old, new));
        }
        // The files that are not open are written first: that can fail
        // (no permission, a full disk), and then none of them is left
        // changed, and no document has been touched yet. (They were
        // changed in order; one that could not be written left those
        // before it changed and saved, with a proposal that could then
        // only be rejected: the agent was told nothing had changed.)
        let on_disk: Vec<(&Path, &str, &str)> = changes
            .iter()
            .filter(|(_, doc, _, _)| doc.is_none())
            .map(|(path, _, old, new)| (path.as_path(), old.as_str(), new.as_str()))
            .collect();
        write_all_or_none(&on_disk)?;
        let mut done = Vec::new();
        for (path, doc, old, new) in changes {
            let shown = path.display();
            match doc {
                Some(doc) => {
                    let editor = &mut self.editors[doc];
                    let was_saved = !editor.dirty;
                    // (Without the final newline, as the editor holds it.)
                    let old = old.strip_suffix('\n').unwrap_or(&old);
                    let new = new.strip_suffix('\n').unwrap_or(&new);
                    let (start, end, text) = changed_span(old, new);
                    editor.apply_edits(&[(pos_of(old, start), pos_of(old, end), text.to_string())]);
                    if was_saved {
                        match editor.save_to(&path) {
                            Ok(()) => done.push(format!("{shown}: changed and saved")),
                            Err(err) => done.push(format!("{shown}: changed, not saved: {err}")),
                        }
                    } else {
                        done.push(format!(
                            "{shown}: changed in the editor, among the user's unsaved changes"
                        ));
                    }
                    if let Some(state) = self.window_state.as_mut() {
                        state.ask_gutter(doc, &self.editors[doc]);
                    }
                }
                None => done.push(format!("{shown}: written")),
            }
        }
        self.sync_active_after_edit();
        self.notify_doc_change();
        Ok(done)
    }

    /// Settle proposal `id`: close its tabs and tell whoever waits.
    fn decide(&mut self, id: u64, decision: Decision) {
        let accepted = matches!(decision, Decision::Accepted(_));
        if let Some(proposal) = self.proposals.iter_mut().find(|p| p.id == id) {
            proposal.decision = Some(decision);
        }
        self.close_proposal_tabs(id);
        self.answer_waiters();
        self.notify(if accepted {
            "Accepted the proposed change".to_string()
        } else {
            "Rejected the proposed change".to_string()
        });
    }

    fn close_proposal_tabs(&mut self, id: u64) {
        loop {
            let Some(state) = self.window_state.as_ref() else {
                return;
            };
            let tab = (0..state.views.len()).find(|&v| {
                let doc = state.views[v].doc;
                self.editors[doc].diff.as_ref().and_then(|d| d.proposal) == Some(id)
            });
            match tab {
                Some(tab) => self.force_close_tab_at(tab),
                None => return,
            }
        }
    }

    /// `proposal_status`: the decision on proposal `id`, or (if there is
    /// none yet) wait up to `wait` for it.
    pub(crate) fn proposal_status(&mut self, id: u64, wait: Duration, reply: Reply) {
        if !self.proposals.iter().any(|p| p.id == id) {
            reply.send(Err(format!("there is no proposal {id}")));
            return;
        }
        self.wait_for(id, wait, reply);
    }

    /// Answer `reply` once proposal or question `id` is decided, or after
    /// `wait` (at most `MAX_WAIT`) with "pending".
    pub(super) fn wait_for(&mut self, id: u64, wait: Duration, reply: Reply) {
        self.waiters.push(Waiter {
            id,
            reply,
            until: Instant::now() + wait.min(MAX_WAIT),
        });
        self.answer_waiters();
    }

    /// Remove a wait started by one socket call, returning the tool and
    /// editor-side id it waited for so its owner can clean up if needed.
    pub(super) fn cancel_waiter(&mut self, call_id: &str) -> Option<(String, u64)> {
        let index = self
            .waiters
            .iter()
            .position(|waiter| waiter.reply.call_id() == call_id)?;
        let waiter = self.waiters.remove(index);
        Some((waiter.reply.tool().to_string(), waiter.id))
    }

    /// What became of proposal `id`, if it is decided.
    fn proposal_outcome(&self, id: u64) -> Option<Value> {
        let proposal = self.proposals.iter().find(|p| p.id == id)?;
        Some(match proposal.decision.clone()? {
            Decision::Accepted(done) => json!({ "status": "accepted", "files": done }),
            Decision::Rejected(why) => json!({ "status": "rejected", "reason": why }),
        })
    }

    /// Answer the calls waiting for a proposal or a question (see
    /// `app::ask`) that is decided, or whose time is up.
    pub(super) fn answer_waiters(&mut self) {
        let now = Instant::now();
        let mut waiting = Vec::new();
        for waiter in std::mem::take(&mut self.waiters) {
            let id = waiter.id;
            let waited = Waited::of(self.is_run(id), self.questions.iter().any(|q| q.id == id));
            let outcome = match waited {
                Waited::Run => self.run_outcome(id),
                Waited::Question => self.question_outcome(id),
                Waited::Proposal => self.proposal_outcome(id),
            };
            if outcome.is_none() && waiter.until > now {
                waiting.push(waiter);
                continue;
            }
            if waited == Waited::Run {
                self.run_output_so_far(id);
            }
            let answer = outcome.unwrap_or_else(|| match waited {
                Waited::Run => self.run_pending(id),
                Waited::Question => self.question_pending(id),
                Waited::Proposal => json!({
                    "status": "pending",
                    "note": "The user has not decided yet. Ask again to keep waiting.",
                }),
            });
            waiter.reply.send(Ok(answer));
        }
        self.waiters = waiting;
    }

    /// Called whenever the event loop is about to sleep: a proposal whose
    /// tabs are all closed is rejected, waiters whose time is up are
    /// answered, and old decisions are forgotten. Returns when the next
    /// waiter's time is up.
    pub(crate) fn sync_proposals(&mut self) -> Option<Instant> {
        let open: Vec<u64> = self
            .editors
            .iter()
            .filter_map(|e| e.diff.as_ref()?.proposal)
            .collect();
        let closed: Vec<u64> = self
            .proposals
            .iter()
            .filter(|p| p.decision.is_none() && !open.contains(&p.id))
            .map(|p| p.id)
            .collect();
        for id in closed {
            if let Some(proposal) = self.proposals.iter_mut().find(|p| p.id == id) {
                proposal.decision = Some(Decision::Rejected(
                    "the user closed it without deciding".to_string(),
                ));
            }
        }
        self.answer_waiters();
        let decided = self
            .proposals
            .iter()
            .filter(|p| p.decision.is_some())
            .count();
        if decided > KEPT_DECIDED {
            let mut drop = decided - KEPT_DECIDED;
            self.proposals.retain(|p| {
                let forget = drop > 0 && p.decision.is_some();
                drop -= usize::from(forget);
                !forget
            });
        }
        self.waiters.iter().map(|w| w.until).min()
    }

    /// The proposals not decided yet, for `editor_state`.
    pub(crate) fn pending_proposals(&self) -> Value {
        json!(
            self.proposals
                .iter()
                .filter(|p| p.decision.is_none())
                .map(|p| json!({
                    "id": p.id,
                    "summary": p.summary,
                    "files": p.files.iter().map(|f| f.path.display().to_string()).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        )
    }
}

/// What a call waits for, by its id: ids are given out of one count.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Waited {
    Run,
    Question,
    Proposal,
}

impl Waited {
    /// A command is one whether or not a question was asked for it: with
    /// every command allowed, none is, and the question of one that was
    /// asked about is forgotten in time. (Taken for a proposal then, it
    /// was "not decided yet" for good, while it ran and after.)
    fn of(run: bool, question: bool) -> Waited {
        match (run, question) {
            (true, _) => Waited::Run,
            (false, true) => Waited::Question,
            (false, false) => Waited::Proposal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_written_all_or_none() {
        let dir = std::env::temp_dir().join(format!("lighted-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, new, b) = (
            dir.join("a.txt"),
            dir.join("sub/new.txt"),
            dir.join("b.txt"),
        );
        std::fs::write(&a, "one\r\ntwo\r\n").unwrap();
        std::fs::write(&b, "b\n").unwrap();
        // (A file where a folder would have to be: it cannot be written.)
        let stuck = b.join("inside.txt");

        // The third cannot be written: the first has its text back, line
        // breaks and all, and the second, which was not there, is gone.
        let files = [
            (a.as_path(), "one\ntwo\n", "one\n2\n"),
            (new.as_path(), "", "new\n"),
            (stuck.as_path(), "", "x\n"),
        ];
        let err = write_all_or_none(&files).unwrap_err();
        assert!(err.starts_with("Nothing changed: could not write"), "{err}");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\r\ntwo\r\n");
        assert!(!new.exists());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b\n");

        // All can be: all are.
        assert_eq!(write_all_or_none(&files[..2]), Ok(()));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\r\n2\r\n");
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "new\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn edits(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_command_is_waited_for_as_one_with_or_without_its_question() {
        // Allowed without asking ("every command"), or its question
        // forgotten: still a command, answered with how it ran.
        assert_eq!(Waited::of(true, false), Waited::Run);
        assert_eq!(Waited::of(true, true), Waited::Run);
        assert_eq!(Waited::of(false, true), Waited::Question);
        assert_eq!(Waited::of(false, false), Waited::Proposal);
    }

    #[test]
    fn edits_apply_in_order_where_they_occur_once() {
        let text = "fn a() {}\nfn b() {}\n";
        let done = apply_edits(
            text,
            &edits(&[("fn a", "fn x"), ("fn x() {}", "fn x() { y }")]),
        );
        assert_eq!(done.unwrap(), "fn x() { y }\nfn b() {}\n");
        // An empty old_text fills an empty file, and nothing else.
        assert_eq!(apply_edits("", &edits(&[("", "new")])).unwrap(), "new");
        assert!(apply_edits("x", &edits(&[("", "new")])).is_err());
    }

    #[test]
    fn a_file_with_windows_line_breaks_takes_edits_and_keeps_them() {
        let dir = std::env::temp_dir().join(format!("lighted-review-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        std::fs::write(&path, "\u{feff}fn a() {\r\n}\r\nfn b() {}\r\n").unwrap();
        // An edit across lines, written with `\n`, fits.
        let old = file_text(&path).unwrap();
        let edits = [(
            "fn a() {\n}".to_string(),
            "fn a() {\n    b();\n}".to_string(),
        )];
        let new = apply_edits(&old, &edits).unwrap();
        write_file(&path, &new).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}fn a() {\r\n    b();\r\n}\r\nfn b() {}\r\n"
        );
        // A new file, in a new folder, has `\n`.
        let new_file = dir.join("new").join("b.txt");
        assert_eq!(file_text(&new_file).unwrap(), "");
        write_file(&new_file, "x\ny\n").unwrap();
        assert_eq!(std::fs::read_to_string(&new_file).unwrap(), "x\ny\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_edit_that_does_not_fit_is_refused() {
        let missing = apply_edits("abc", &edits(&[("z", "y")])).unwrap_err();
        assert!(missing.contains("does not occur"), "{missing}");
        let twice = apply_edits("a a", &edits(&[("a", "b")])).unwrap_err();
        assert!(twice.contains("more than once"), "{twice}");
        // Occurrences that overlap count, too.
        let overlapping = apply_edits("aaa", &edits(&[("aa", "b")])).unwrap_err();
        assert!(overlapping.contains("more than once"), "{overlapping}");
        let second = apply_edits("abc", &edits(&[("a", "x"), ("a", "y")])).unwrap_err();
        assert!(second.starts_with("edit 2:"), "{second}");
    }

    #[test]
    fn the_change_is_the_smallest_span() {
        let (old, new) = ("let x = 1;\nlet y = 2;", "let x = 1;\nlet y = 3;");
        let (start, end, text) = changed_span(old, new);
        assert_eq!((&old[start..end], text), ("2", "3"));
        assert_eq!(pos_of(old, start), Pos { line: 1, index: 8 });
        // A repeated letter is not counted twice.
        let (start, end, text) = changed_span("aa", "aaa");
        assert_eq!((start, end, text), (2, 2, "a"));
        // Characters are not split.
        let (start, end, text) = changed_span("é", "è");
        assert_eq!((start, end, text), (0, 2, "è"));
    }

    #[test]
    fn a_change_is_proposed_as_edits_of_its_blocks() {
        let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let new = old
            .replace("line 3\n", "line three\n")
            .replace("line 15\n", "line 15\nline 15½\n");
        let edits = edits_between(&old, &new);
        assert_eq!(edits.len(), 2, "{edits:?}");
        assert_eq!(edits[0].0, "line 1\nline 2\nline 3\nline 4\nline 5\n");
        assert_eq!(edits[1].1, "line 14\nline 15\nline 15½\nline 16\nline 17\n");
        assert_eq!(apply_edits(&old, &edits).unwrap(), new);
        // A change elsewhere does not get in their way.
        let edited = old.replace("line 10\n", "line ten\n");
        assert!(apply_edits(&edited, &edits).is_ok());
    }

    #[test]
    fn blocks_close_together_are_one_edit() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "A\nb\nc\nD\ne\n";
        assert_eq!(edits_between(old, new).len(), 1);
        assert_eq!(apply_edits(old, &edits_between(old, new)).unwrap(), new);
    }

    #[test]
    fn a_block_whose_text_repeats_falls_back_to_the_whole_text() {
        // Five lines alike: no context of two lines tells them apart.
        let old = "x\nx\nx\nx\nx\nx\nx\n";
        let new = "x\nx\nx\ny\nx\nx\nx\n";
        assert_eq!(
            edits_between(old, new),
            [(old.to_string(), new.to_string())]
        );
        // And a new file is its whole text.
        assert_eq!(
            edits_between("", "n\n"),
            [(String::new(), "n\n".to_string())]
        );
    }

    #[test]
    fn a_new_file_is_all_added() {
        let rows = review_rows("", "one\ntwo\n");
        let kinds: Vec<_> = rows.iter().map(|(t, k, _)| (t.as_str(), *k)).collect();
        assert_eq!(kinds, [("one", DiffKind::Added), ("two", DiffKind::Added)]);
    }

    #[test]
    fn a_review_shows_removed_and_added_lines() {
        let rows = review_rows("a\nb\nc", "a\nB\nc");
        let kinds: Vec<_> = rows.iter().map(|(t, k, l)| (t.as_str(), *k, *l)).collect();
        assert_eq!(
            kinds,
            [
                ("a", DiffKind::Context, Some(0)),
                ("b", DiffKind::Removed, None),
                ("B", DiffKind::Added, Some(1)),
                ("c", DiffKind::Context, Some(2)),
            ]
        );
    }
}
