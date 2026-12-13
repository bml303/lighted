//! The file-tree sidebar: a folder shown as a tree whose directories open
//! and close in place.
//!
//! `sidebar_entries` is the tree flattened to the rows it currently shows
//! (the children of every expanded directory, in order, each with its
//! depth). Only the rows that fit are shaped into `sidebar_buffer`; the
//! list scrolls by changing `sidebar_top`. A row is never wrapped — a name
//! too long for the sidebar is cut off at its edge — so row `n` is always
//! `n` row-heights down, which is what clicking relies on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glyphon::cosmic_text::Wrap;
use glyphon::{Attrs, Buffer, Color, Family, Metrics, Shaping};

use crate::editor::PADDING;
use crate::git;
use crate::view::WindowState;
use crate::view::layout::{
    SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT, SIDEBAR_MIN_WIDTH, STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT,
};
use crate::view::style::rgb;

/// The tree stops listing after this many rows (a runaway expansion).
const MAX_ROWS: usize = 20_000;
/// How close to the sidebar's right edge a press starts resizing it.
const RESIZE_GRIP: f32 = 4.0;
/// The document keeps at least this much width when the sidebar grows.
const MIN_DOCUMENT_WIDTH: f32 = 240.0;

/// How long what git said about the file tree's folder is reused when a
/// folder in it is opened or closed (see `rebuild_sidebar_with`).
const GIT_REUSE: Duration = Duration::from_secs(3);

/// What git said about the file tree's folder, and when.
pub(crate) struct SidebarGit {
    /// The folder it was asked about (the tree's root then).
    root: PathBuf,
    at: Instant,
    repo: Option<PathBuf>,
    branch: String,
    /// The files' states, by their path in the repository.
    statuses: HashMap<String, git::FileState>,
}

/// Ask git about `root`: its repository, the branch, and (if `statuses`)
/// the files' states. Three programs started, a tenth of a second each on
/// Windows: the file tree asks on a thread of its own (`ask_git_aside`).
fn ask_git(root: PathBuf, statuses: bool) -> SidebarGit {
    let repo = git::repo_root(&root);
    SidebarGit {
        branch: repo.as_deref().and_then(git::branch).unwrap_or_default(),
        statuses: match repo.as_deref() {
            Some(repo) if statuses => git::statuses(repo),
            _ => HashMap::new(),
        },
        repo,
        root,
        at: Instant::now(),
    }
}

/// An answer of git's on its way (see `ask_git_aside`), for `root`.
pub(crate) struct GitAsked {
    root: PathBuf,
    answer: std::sync::mpsc::Receiver<SidebarGit>,
}

/// One row in the file-tree sidebar.
#[derive(Clone)]
pub(crate) struct SidebarEntry {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
    /// How many directories below the root this entry is.
    pub(crate) depth: usize,
    /// The file's git state, if it has one worth showing.
    state: Option<git::FileState>,
    /// Set for the rows of the source-control list (see `ChangeRow`).
    pub(crate) change: Option<ChangeRow>,
}

/// A row of the source-control list, which the sidebar shows in place of
/// the file tree (see `app::scm`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ChangeRow {
    /// The branch checked out: picking it switches branches.
    Branch,
    /// Picking it commits.
    Commit,
    /// The heading of the staged or of the other changes.
    Heading { staged: bool },
    /// A changed file, with its status letter.
    File { staged: bool, code: char },
    /// Something to say (nothing to do).
    Note,
}

/// The rows of the source-control list for the repository at `repo`, on
/// `branch`: the staged changes, then the others.
fn change_rows(repo: &Path, branch: &str) -> Vec<SidebarEntry> {
    let row = |name: String, path: PathBuf, change| SidebarEntry {
        name,
        path,
        is_dir: false,
        depth: 0,
        state: None,
        change: Some(change),
    };
    let changes = git::changes(repo);
    let mut rows = vec![row(
        format!("⎇ {branch}"),
        repo.to_path_buf(),
        ChangeRow::Branch,
    )];
    if changes.is_empty() {
        rows.push(row(
            "No changes".into(),
            repo.to_path_buf(),
            ChangeRow::Note,
        ));
        return rows;
    }
    rows.push(row(
        "✓ Commit…".into(),
        repo.to_path_buf(),
        ChangeRow::Commit,
    ));
    for staged in [true, false] {
        let files: Vec<(&git::Change, char)> = changes
            .iter()
            .filter_map(|change| {
                let code = if staged {
                    change.staged
                } else {
                    change.unstaged
                };
                Some((change, code?))
            })
            .collect();
        if files.is_empty() {
            continue;
        }
        let title = if staged { "Staged" } else { "Changes" };
        rows.push(row(
            format!("{title} ({})", files.len()),
            repo.to_path_buf(),
            ChangeRow::Heading { staged },
        ));
        for (change, code) in files {
            rows.push(row(
                change.path.clone(),
                repo.join(&change.path),
                ChangeRow::File { staged, code },
            ));
        }
    }
    rows
}

/// The entries of `dir`: directories first, then files, each group sorted
/// by name ignoring case. The `.git` directory is left out.
fn list_dir(dir: &Path) -> Vec<(String, PathBuf, bool)> {
    let mut entries: Vec<(String, PathBuf, bool)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = path.is_dir();
            (name, path, is_dir)
        })
        .filter(|(name, _, is_dir)| !(*is_dir && name == ".git"))
        .collect();
    entries.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
            .then_with(|| a.0.cmp(&b.0))
    });
    entries
}

/// Flatten the tree under `dir` into `rows`: its entries, and below each
/// expanded directory that directory's own.
fn list_tree(
    dir: &Path,
    depth: usize,
    expanded: &std::collections::BTreeSet<PathBuf>,
    rows: &mut Vec<SidebarEntry>,
) {
    for (name, path, is_dir) in list_dir(dir) {
        if rows.len() >= MAX_ROWS {
            return;
        }
        let open = is_dir && expanded.contains(&path);
        rows.push(SidebarEntry {
            name,
            path: path.clone(),
            is_dir,
            depth,
            state: None,
            change: None,
        });
        if open {
            list_tree(&path, depth + 1, expanded, rows);
        }
    }
}

/// The directories to expand so that `file` is visible in a tree rooted at
/// `root`: every directory strictly between the two. Empty if `file` is
/// not under `root`.
pub(crate) fn dirs_leading_to(root: &Path, file: &Path) -> Vec<PathBuf> {
    let Some(relative) = file.parent().and_then(|dir| dir.strip_prefix(root).ok()) else {
        return Vec::new();
    };
    let mut dir = root.to_path_buf();
    relative
        .components()
        .map(|part| {
            dir.push(part);
            dir.clone()
        })
        .collect()
}

impl WindowState {
    /// Show `branch` at the right end of the status bar (nothing, if it is
    /// empty).
    pub(crate) fn set_branch(&mut self, branch: String) {
        if branch == self.branch {
            return;
        }
        self.branch = branch;
        let label = format!("⎇ {}", self.branch);
        self.branch_buffer.set_size(None, None);
        self.branch_buffer.set_text(
            &label,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        self.branch_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.branch_width = self
            .branch_buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        self.window.request_redraw();
    }

    /// Where the branch name is in the status bar, at its right end: its
    /// left edge. `None` outside a repository.
    pub(crate) fn branch_left(&self) -> Option<f32> {
        (!self.branch.is_empty()).then(|| self.width() - PADDING / 2.0 - self.branch_width)
    }

    /// Is `(x, y)` on the branch name in the status bar? (From the
    /// terminal's button on: the space between them is the branch's.)
    pub(crate) fn on_branch(&self, x: f32, y: f32) -> bool {
        y >= self.height() - STATUS_BAR_HEIGHT
            && self
                .branch_left()
                .is_some_and(|left| x >= left - PADDING / 2.0)
    }

    /// How many rows fit in the sidebar.
    pub(crate) fn sidebar_visible_rows(&self) -> usize {
        let height = self.height() - TOP_BAR_HEIGHT - PADDING - STATUS_BAR_HEIGHT;
        ((height / SIDEBAR_LINE_HEIGHT).floor() as usize).max(1)
    }

    /// Which sidebar row (an index into `sidebar_entries`) is at screen y,
    /// if any? Rows are SIDEBAR_LINE_HEIGHT tall, starting just below the
    /// top chrome (menu + tab bars).
    pub(crate) fn sidebar_row_at(&self, y: f32) -> Option<usize> {
        if !self.sidebar_open {
            return None;
        }
        let rel = y - TOP_BAR_HEIGHT - PADDING;
        if rel < 0.0 {
            return None;
        }
        let row = (rel / SIDEBAR_LINE_HEIGHT) as usize;
        (row < self.sidebar_visible_rows())
            .then_some(self.sidebar_top + row)
            .filter(|row| *row < self.sidebar_entries.len())
    }

    /// Is `(x, y)` on the sidebar's right edge, where dragging resizes it?
    pub(crate) fn on_sidebar_edge(&self, x: f32, y: f32) -> bool {
        self.sidebar_open && y >= TOP_BAR_HEIGHT && (x - self.sidebar_width).abs() <= RESIZE_GRIP
    }

    /// Make the sidebar `width` pixels wide, within what the window allows.
    pub(crate) fn set_sidebar_width(&mut self, width: f32) {
        let most = (self.width() - MIN_DOCUMENT_WIDTH).max(SIDEBAR_MIN_WIDTH);
        let width = width.round().clamp(SIDEBAR_MIN_WIDTH, most);
        if width != self.sidebar_width {
            self.sidebar_width = width;
            self.reflow_text(); // the document's width changed
            self.window.request_redraw();
        }
    }

    /// The directories whose contents the tree shows: its root and every
    /// expanded directory.
    pub(crate) fn sidebar_dirs(&self) -> Vec<PathBuf> {
        self.sidebar_root
            .iter()
            .chain(&self.sidebar_expanded)
            .cloned()
            .collect()
    }

    /// Open or close the directory at `path` in the tree.
    pub(crate) fn toggle_sidebar_dir(&mut self, path: &Path) {
        if !self.sidebar_expanded.remove(path) {
            self.sidebar_expanded.insert(path.to_path_buf());
        }
        self.rebuild_sidebar_with(false);
    }

    /// Scroll the tree by `rows` (positive = further down the list).
    pub(crate) fn sidebar_scroll_by(&mut self, rows: i32) {
        let last_top = self
            .sidebar_entries
            .len()
            .saturating_sub(self.sidebar_visible_rows());
        let top = (self.sidebar_top as i64 + rows as i64).clamp(0, last_top as i64) as usize;
        if top != self.sidebar_top {
            self.sidebar_top = top;
            self.reshape_sidebar();
        }
    }

    /// Scroll just enough to bring the selected row into view.
    pub(crate) fn sidebar_reveal_selected(&mut self) {
        let visible = self.sidebar_visible_rows();
        if self.sidebar_selected < self.sidebar_top {
            self.sidebar_top = self.sidebar_selected;
        } else if self.sidebar_selected >= self.sidebar_top + visible {
            self.sidebar_top = self.sidebar_selected + 1 - visible;
        }
        self.reshape_sidebar();
    }

    /// (Re)list the tree under `sidebar_root`: read the root and every
    /// expanded directory, look up git states, and re-shape. The selection
    /// stays on the same entry if it is still listed.
    pub(crate) fn rebuild_sidebar(&mut self) {
        self.rebuild_sidebar_with(true);
    }

    /// Ask git about `root` for the file tree on a thread of its own; the
    /// answer wakes the event loop, which takes it (`drain_git`). An answer
    /// still on its way for an earlier question is no longer waited for.
    fn ask_git_aside(&mut self, root: PathBuf) {
        let (tell, answer) = std::sync::mpsc::channel();
        let wake = self.wake.clone();
        let asked = root.clone();
        let started = std::thread::Builder::new()
            .name("git".into())
            .spawn(move || {
                if tell.send(ask_git(asked, true)).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            });
        self.git_asked = match started {
            Ok(_) => Some(GitAsked { root, answer }),
            // (No thread to be had: asked here, then.)
            Err(_) => {
                self.sidebar_git = Some(ask_git(root, true));
                None
            }
        };
    }

    /// Git's answer for the file tree, if it has come: the tree takes its
    /// colors, the status bar its branch. True if the tree changed.
    pub(crate) fn drain_git(&mut self) -> bool {
        let Some(asked) = self.git_asked.as_ref() else {
            return false;
        };
        let git = match asked.answer.try_recv() {
            Ok(git) => git,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.git_asked = None; // (the thread went without answering)
                return false;
            }
        };
        self.git_asked = None;
        // (The tree may have moved on to another folder meanwhile.)
        if Some(&git.root) != self.sidebar_root.as_ref() {
            return false;
        }
        self.sidebar_git = Some(git);
        self.rebuild_sidebar_with(false);
        true
    }

    /// `rebuild_sidebar` with what git said of the same folder a moment
    /// ago, if it did (see `rebuild_sidebar_with`).
    pub(crate) fn rebuild_sidebar_reusing_git(&mut self) {
        self.rebuild_sidebar_with(false);
    }

    /// `rebuild_sidebar`, asking git again only if `fresh`, or if what it
    /// said last is older than `GIT_REUSE` or about another folder. Opening
    /// and closing folders changes nothing git knows, and asking it takes
    /// three programs started: on Windows that is felt on every click.
    ///
    /// The file tree does not wait for git: it is listed at once, with the
    /// colors git gave its folder before (none for another folder), and
    /// again when git's answer comes (`drain_git`). The source-control list
    /// is what git says, and waits for it.
    fn rebuild_sidebar_with(&mut self, fresh: bool) {
        let selected = self
            .sidebar_entries
            .get(self.sidebar_selected)
            .map(|entry| (entry.path.clone(), entry.change));

        let mut entries = Vec::new();
        let root = self.sidebar_root.clone();
        let reuse = !fresh
            && (self.sidebar_git.as_ref().is_some_and(|git| {
                Some(&git.root) == root.as_ref() && git.at.elapsed() < GIT_REUSE
            }) || self
                .git_asked
                .as_ref()
                .is_some_and(|asked| Some(&asked.root) == root.as_ref()));
        if !reuse {
            match root {
                Some(root) if !self.sidebar_changes => {
                    if self
                        .sidebar_git
                        .as_ref()
                        .is_some_and(|git| git.root != root)
                    {
                        self.sidebar_git = None;
                    }
                    self.ask_git_aside(root);
                }
                root => {
                    self.git_asked = None;
                    // (Only the tree colors its rows by the files' states.)
                    self.sidebar_git = root.map(|root| ask_git(root, false));
                }
            }
        }
        let repo = self.sidebar_git.as_ref().and_then(|git| git.repo.clone());
        // The branch, for the status bar and the source-control list.
        let branch = self
            .sidebar_git
            .as_ref()
            .map(|git| git.branch.clone())
            .unwrap_or_default();
        self.set_branch(branch);
        self.git_dir = repo
            .as_deref()
            .map(|repo| repo.join(".git"))
            .filter(|dir| dir.is_dir());
        if self.sidebar_changes {
            entries = match repo.as_deref() {
                Some(repo) => change_rows(repo, &self.branch),
                None => vec![SidebarEntry {
                    name: "Not a git repository".into(),
                    path: PathBuf::new(),
                    is_dir: false,
                    depth: 0,
                    state: None,
                    change: Some(ChangeRow::Note),
                }],
            };
        } else if self.sidebar_root.is_none() {
            entries = vec![SidebarEntry {
                name: "No folder open".into(),
                path: PathBuf::new(),
                is_dir: false,
                depth: 0,
                state: None,
                change: Some(ChangeRow::Note),
            }];
        } else if let Some(root) = self.sidebar_root.as_ref() {
            // Directories that no longer exist stop being "expanded".
            self.sidebar_expanded.retain(|dir| dir.is_dir());
            list_tree(root, 0, &self.sidebar_expanded, &mut entries);

            // Git state per file (Phase 3e), for the row colors.
            if let (Some(repo), Some(git)) = (repo.as_deref(), self.sidebar_git.as_ref()) {
                for entry in &mut entries {
                    // (git's paths have `/`, Windows' `\`.)
                    entry.state = entry.path.strip_prefix(repo).ok().and_then(|rel| {
                        let rel = git::git_separators(&rel.to_string_lossy());
                        git.statuses.get(&rel).copied()
                    });
                }
            }
        }
        // (In the source-control list a file that changed sides is no
        // longer "the same entry": the selection then stays where it is,
        // on the row that took its place.)
        self.sidebar_entries = entries;
        self.sidebar_selected = selected
            .and_then(|(path, change)| {
                self.sidebar_entries
                    .iter()
                    .position(|e| e.path == path && e.change == change)
            })
            .unwrap_or_else(|| {
                self.sidebar_selected
                    .min(self.sidebar_entries.len().saturating_sub(1))
            });
        self.sidebar_scroll_by(0); // the list may have become shorter
        self.reshape_sidebar();
    }

    /// Shape the rows currently in view: one line per row — indentation, a
    /// marker for directories (▸ closed, ▾ open), the name — colored by git
    /// state using the theme's VCS colors: untracked = created (green),
    /// modified/added/renamed = modified, otherwise the foreground.
    pub(crate) fn reshape_sidebar(&mut self) {
        let fg = self.theme.foreground;
        let base = Attrs::new()
            .family(Family::Monospace)
            .color(Color::rgb(fg.0, fg.1, fg.2));
        let rows: Vec<(String, Color)> = self
            .sidebar_entries
            .iter()
            .skip(self.sidebar_top)
            .take(self.sidebar_visible_rows())
            .map(|entry| {
                let marker = match (entry.is_dir, self.sidebar_expanded.contains(&entry.path)) {
                    (true, true) => "▾ ",
                    (true, false) => "▸ ",
                    (false, _) => "  ",
                };
                let color = match entry.state {
                    _ if entry.change.is_some() => match entry.change {
                        Some(ChangeRow::File {
                            code: '?' | 'A', ..
                        }) => rgb(self.theme.created),
                        Some(ChangeRow::File { code: 'D', .. }) => rgb(self.theme.deleted),
                        Some(ChangeRow::File { .. }) => rgb(self.theme.modified),
                        Some(ChangeRow::Note) => rgb(self.theme.hint),
                        _ => rgb(self.theme.foreground),
                    },
                    Some(git::FileState::Untracked) => rgb(self.theme.created),
                    Some(git::FileState::Modified)
                    | Some(git::FileState::Added)
                    | Some(git::FileState::Renamed) => rgb(self.theme.modified),
                    _ => rgb(self.theme.foreground),
                };
                let text = match entry.change {
                    Some(ChangeRow::File { code, .. }) => format!("  {code} {}\n", entry.name),
                    Some(_) => format!("{}\n", entry.name),
                    None => format!("{}{marker}{}\n", "  ".repeat(entry.depth), entry.name),
                };
                (text, color)
            })
            .collect();

        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT),
        );
        // No width and no wrapping: one row per entry, whatever its length.
        buf.set_wrap(Wrap::None);
        buf.set_size(None, None);
        buf.set_rich_text(
            rows.iter()
                .map(|(text, color)| (text.as_str(), base.clone().color(*color))),
            &base,
            Shaping::Advanced,
            None,
        );
        buf.shape_until_scroll(&mut self.font_system, false);
        self.sidebar_buffer = buf;
        self.window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// What the file tree's thread asks git: in lighted's own checkout a
    /// repository and a branch (or, detached, a commit); outside of any,
    /// nothing. (Without git installed there is nothing to check.)
    #[test]
    fn git_is_asked_about_the_trees_folder() {
        if git::repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).is_none() {
            return;
        }
        let here = ask_git(PathBuf::from(env!("CARGO_MANIFEST_DIR")), true);
        assert!(here.repo.is_some());
        assert!(!here.branch.is_empty());

        let outside = std::env::temp_dir().join(format!("lighted-no-git-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        let none = ask_git(outside.clone(), true);
        let _ = std::fs::remove_dir_all(&outside);
        // (The temporary folder may itself be inside a repository.)
        if none.repo.is_none() {
            assert!(none.branch.is_empty() && none.statuses.is_empty());
        }
    }

    #[test]
    fn the_tree_lists_expanded_directories_in_place() {
        let root = std::env::temp_dir().join(format!("lighted-tree-{}", std::process::id()));
        for dir in ["src/deep", "docs", ".git/objects", "Zeta"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "b.txt",
            "A.txt",
            "src/main.rs",
            "src/deep/x.rs",
            "docs/d.md",
            ".env",
        ] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let rows = |expanded: &[&str]| -> Vec<String> {
            let expanded: BTreeSet<PathBuf> = expanded.iter().map(|d| root.join(d)).collect();
            let mut rows = Vec::new();
            list_tree(&root, 0, &expanded, &mut rows);
            rows.iter()
                .map(|e| {
                    format!(
                        "{}{}{}",
                        "-".repeat(e.depth),
                        e.name,
                        if e.is_dir { "/" } else { "" }
                    )
                })
                .collect()
        };
        // Directories first, names sorted ignoring case, no `.git`.
        assert_eq!(
            rows(&[]),
            ["docs/", "src/", "Zeta/", ".env", "A.txt", "b.txt"]
        );
        assert_eq!(
            rows(&["src", "src/deep"]),
            [
                "docs/", "src/", "-deep/", "--x.rs", "-main.rs", "Zeta/", ".env", "A.txt", "b.txt"
            ]
        );
        // A directory expanded inside a closed one stays hidden.
        assert_eq!(rows(&["src/deep"]).len(), 6);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_source_control_list_has_staged_changes_first() {
        let repo = crate::git::tests::scratch_repo("rows");
        let listed = |repo: &Path| -> Vec<(String, ChangeRow)> {
            change_rows(repo, "main")
                .into_iter()
                .map(|row| (row.name, row.change.unwrap()))
                .collect()
        };
        assert_eq!(
            listed(&repo),
            [
                ("⎇ main".to_string(), ChangeRow::Branch),
                ("No changes".to_string(), ChangeRow::Note),
            ]
        );
        std::fs::write(repo.join("a.txt"), "changed\n").unwrap();
        std::fs::write(repo.join("b.txt"), "new\n").unwrap();
        git::stage(&repo, &["b.txt"]).unwrap();
        std::fs::write(repo.join("b.txt"), "new, and changed\n").unwrap();
        let file = |staged, code| ChangeRow::File { staged, code };
        assert_eq!(
            listed(&repo),
            [
                ("⎇ main".to_string(), ChangeRow::Branch),
                ("✓ Commit…".to_string(), ChangeRow::Commit),
                (
                    "Staged (1)".to_string(),
                    ChangeRow::Heading { staged: true }
                ),
                ("b.txt".to_string(), file(true, 'A')),
                (
                    "Changes (2)".to_string(),
                    ChangeRow::Heading { staged: false }
                ),
                ("a.txt".to_string(), file(false, 'M')),
                ("b.txt".to_string(), file(false, 'M')),
            ]
        );
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn the_directories_down_to_a_file_are_found() {
        let dirs = |root: &str, file: &str| dirs_leading_to(Path::new(root), Path::new(file));
        assert_eq!(
            dirs("/p", "/p/src/view/mod.rs"),
            [PathBuf::from("/p/src"), PathBuf::from("/p/src/view")]
        );
        assert!(dirs("/p", "/p/Cargo.toml").is_empty());
        assert!(dirs("/p", "/elsewhere/x.rs").is_empty());
    }
}
