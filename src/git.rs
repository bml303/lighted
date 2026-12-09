//! Minimal git integration — Phase 3e.
//!
//! No libgit2: we shell out to the `git` CLI and parse its (very stable)
//! machine-readable output. Three things lighted needs:
//!
//!   1. `repo_root`    — which repository a file belongs to,
//!   2. `statuses`     — per-file change state for the sidebar (`git status`),
//!   3. `changed_lines`— per-line change ranges for the gutter (`git diff`).
//!
//! The parsers are pure functions over strings so they can be unit-tested
//! without touching a real repository.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Run `git -C <dir> <args...>` and return stdout, or `None` if git is
/// missing, the command failed, or the output isn't valid UTF-8.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The working-tree root of the repository containing `path`, if any.
pub fn repo_root(path: &Path) -> Option<PathBuf> {
    let out = git(path, &["rev-parse", "--show-toplevel"])?;
    let root = PathBuf::from(out.trim());
    root.is_dir().then_some(root)
}

/// The repository `file` is in, and the file's path inside it.
pub fn locate(file: &Path) -> Option<(PathBuf, String)> {
    let file = std::path::absolute(file).ok()?;
    let dir = file.parent()?;
    let root = repo_root(dir)?;
    // (git names the root by its real path: a link on the way to the
    // file must be resolved to find the file under it.)
    let rel = match file.strip_prefix(&root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => {
            let real = dir.canonicalize().ok()?.join(file.file_name()?);
            real.strip_prefix(&root).ok()?.to_path_buf()
        }
    };
    Some((root, rel.to_string_lossy().into_owned()))
}

/// The files of the repository at `root` that are tracked, or untracked
/// but not ignored, as paths relative to `root`. `None` if `root` is not in
/// a repository (or git is missing).
pub fn list_files(root: &Path) -> Option<Vec<String>> {
    let out = git(
        root,
        &[
            // Plain UTF-8 paths rather than quoted octal escapes.
            "-c",
            "core.quotepath=off",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    Some(out.lines().map(String::from).collect())
}

/// One-line summary of a file's change state, derived from the two status
/// columns of `git status --porcelain` (index, worktree).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// Untracked (not in the index yet).
    Untracked,
    /// Modified (staged and/or unstaged).
    Modified,
    /// Added to the index (new file, staged).
    Added,
    /// Deleted.
    Deleted,
    /// Renamed.
    Renamed,
}

/// Map repo-relative paths to their file state, from `git status --porcelain`.
pub fn statuses(root: &Path) -> HashMap<String, FileState> {
    let mut map = HashMap::new();
    let Some(out) = git(root, &["status", "--porcelain"]) else {
        return map;
    };
    for line in out.lines() {
        if let Some((path, state)) = parse_status_line(line) {
            map.insert(path, state);
        }
    }
    map
}

/// Parse one `git status --porcelain` line: two status columns, a space,
/// then the path (renames appear as `old -> new`; we keep the new path).
fn parse_status_line(line: &str) -> Option<(String, FileState)> {
    if line.len() < 4 {
        return None;
    }
    let (x, y) = (line.as_bytes()[0], line.as_bytes()[1]);
    let state = if x == b'?' && y == b'?' {
        FileState::Untracked
    } else if x == b'D' || y == b'D' {
        FileState::Deleted
    } else if x == b'A' {
        FileState::Added
    } else if x == b'R' || y == b'R' {
        FileState::Renamed
    } else if x == b'M' || y == b'M' {
        FileState::Modified
    } else {
        // Anything else (conflicts, ignored, …): treat as modified.
        FileState::Modified
    };
    let mut path = line[3..].to_string();
    if let Some((_, new)) = path.split_once(" -> ") {
        path = new.to_string();
    }
    Some((path.trim().to_string(), state))
}

/// 0-based line indices that differ from HEAD, for a repo-relative path.
///
/// Parses `git diff HEAD --unified=0` hunk headers (`@@ -a,b +c,d @@`) and
/// collects the *new*-side lines. A hunk with count 0 (pure deletion) marks
/// the line the deletion happened at. Files with no diff (or untracked
/// files, which git diff doesn't report) yield an empty vec.
pub fn changed_lines(root: &Path, rel_path: &str) -> Vec<usize> {
    let Some(diff) = git(
        root,
        &["diff", "HEAD", "--no-color", "--unified=0", "--", rel_path],
    ) else {
        return Vec::new();
    };
    parse_hunks(&diff)
}

/// Extract changed new-side line indices from a unified diff's hunk headers.
fn parse_hunks(diff: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    for line in diff.lines() {
        // Hunk headers look like: @@ -12,7 +34,8 @@ optional context
        let Some(rest) = line.strip_prefix("@@ ") else {
            continue;
        };
        let Some(new_side) = rest
            .split(' ')
            .find(|tok| tok.starts_with('+'))
            .map(|tok| &tok[1..])
        else {
            continue;
        };
        let (start_str, count_str) = match new_side.split_once(',') {
            Some((s, c)) => (s, c),
            None => (new_side, "1"),
        };
        let (Ok(start), Ok(count)) = (start_str.parse::<usize>(), count_str.parse::<usize>())
        else {
            continue;
        };
        if start == 0 || count == 0 {
            // Pure deletion: the hunk marks a position *before* new-side
            // line `start` (1-based), so flag the line right after it
            // (0-based index start - 1).
            if start > 0 {
                lines.push(start - 1);
            }
        } else {
            for i in 0..count {
                lines.push(start - 1 + i);
            }
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// What a line of a diff is: in both versions, only in the new one, or
/// only in the old one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
}

/// One line of a file's diff against HEAD: its text, and its 0-based line
/// number in the working file (`None` for a removed line).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
    pub line: Option<usize>,
}

/// Is `rel_path` a file git keeps track of?
pub fn is_tracked(root: &Path, rel_path: &str) -> bool {
    git(root, &["ls-files", "--error-unmatch", "--", rel_path]).is_some()
}

/// The whole of `rel_path` as a diff against HEAD: every line of the
/// working file, with the lines removed since HEAD in between. Empty if
/// the file is unchanged (or binary); `None` if git could not say.
pub fn diff_against_head(root: &Path, rel_path: &str) -> Option<Vec<DiffLine>> {
    let diff = git(
        root,
        &[
            "diff",
            "HEAD",
            "--no-color",
            "--no-ext-diff",
            // Enough context to show the whole file.
            "--unified=10000000",
            "--",
            rel_path,
        ],
    )?;
    Some(parse_diff(&diff))
}

/// The lines of a unified diff, hunk by hunk.
fn parse_diff(diff: &str) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    // The next line of the new file, once the first hunk has started.
    let mut new_line: Option<usize> = None;
    for text in diff.lines() {
        if let Some(rest) = text.strip_prefix("@@ ") {
            // @@ -12,7 +34,8 @@ optional context
            new_line = rest
                .split(' ')
                .find_map(|token| token.strip_prefix('+'))
                .and_then(|new| new.split(',').next()?.parse::<usize>().ok())
                .map(|start| start.saturating_sub(1));
            continue;
        }
        let Some(at) = new_line.as_mut() else {
            continue; // the header before the first hunk
        };
        let (kind, body) = match text.as_bytes().first() {
            Some(b'+') => (DiffKind::Added, &text[1..]),
            Some(b'-') => (DiffKind::Removed, &text[1..]),
            Some(b' ') => (DiffKind::Context, &text[1..]),
            // An empty context line that lost its leading space.
            None => (DiffKind::Context, ""),
            // "\ No newline at end of file" and anything else.
            _ => continue,
        };
        let line = (kind != DiffKind::Removed).then_some(*at);
        if line.is_some() {
            *at += 1;
        }
        lines.push(DiffLine {
            kind,
            text: body.to_string(),
            line,
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in a fresh temporary directory, with one commit of
    /// `a.txt` ("one\ntwo\nthree\n").
    pub(crate) fn scratch_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lighted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "a.txt"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        ] {
            assert!(git(&dir, args).is_some(), "git {args:?}");
        }
        dir
    }

    #[test]
    fn a_changed_file_is_located_and_diffed() {
        let dir = scratch_repo("diff");
        let file = dir.join("a.txt");
        let (root, rel) = locate(&file).expect("in the repository");
        assert_eq!((root.as_path(), rel.as_str()), (dir.as_path(), "a.txt"));
        assert!(is_tracked(&root, &rel));
        assert!(!is_tracked(&root, "b.txt"));
        assert_eq!(diff_against_head(&root, &rel), Some(Vec::new()));

        std::fs::write(&file, "one\n2\nthree\nfour\n").unwrap();
        let kinds: Vec<(DiffKind, Option<usize>)> = diff_against_head(&root, &rel)
            .unwrap()
            .iter()
            .map(|l| (l.kind, l.line))
            .collect();
        assert_eq!(
            kinds,
            [
                (DiffKind::Context, Some(0)),
                (DiffKind::Removed, None),
                (DiffKind::Added, Some(1)),
                (DiffKind::Context, Some(2)),
                (DiffKind::Added, Some(3)),
            ]
        );
        assert_eq!(changed_lines(&root, &rel), [1, 3]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_diff_is_read_line_by_line() {
        let diff = "\
diff --git a/a.txt b/a.txt
index 1..2 100644
--- a/a.txt
+++ b/a.txt
@@ -1,4 +1,4 @@
 one
-two
+TWO
+two and a half

 four
\\ No newline at end of file
";
        let lines = parse_diff(diff);
        let seen: Vec<(DiffKind, &str, Option<usize>)> = lines
            .iter()
            .map(|l| (l.kind, l.text.as_str(), l.line))
            .collect();
        assert_eq!(
            seen,
            [
                (DiffKind::Context, "one", Some(0)),
                (DiffKind::Removed, "two", None),
                (DiffKind::Added, "TWO", Some(1)),
                (DiffKind::Added, "two and a half", Some(2)),
                (DiffKind::Context, "", Some(3)),
                (DiffKind::Context, "four", Some(4)),
            ]
        );
        assert!(parse_diff("").is_empty());
        assert!(parse_diff("Binary files a/x and b/x differ\n").is_empty());
    }

    #[test]
    fn parses_porcelain_status_lines() {
        assert_eq!(
            parse_status_line(" M src/main.rs"),
            Some(("src/main.rs".into(), FileState::Modified))
        );
        assert_eq!(
            parse_status_line("M  Cargo.toml"),
            Some(("Cargo.toml".into(), FileState::Modified))
        );
        assert_eq!(
            parse_status_line("?? notes.txt"),
            Some(("notes.txt".into(), FileState::Untracked))
        );
        assert_eq!(
            parse_status_line("A  new.rs"),
            Some(("new.rs".into(), FileState::Added))
        );
        assert_eq!(
            parse_status_line(" D gone.rs"),
            Some(("gone.rs".into(), FileState::Deleted))
        );
        assert_eq!(
            parse_status_line("R  old.rs -> new.rs"),
            Some(("new.rs".into(), FileState::Renamed))
        );
        assert_eq!(parse_status_line("xy"), None); // too short
    }

    #[test]
    fn parses_hunk_headers() {
        let diff = "\
diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -10,0 +11,2 @@
@@ -30 +33 @@
@@ -99,3 +102,4 @@
";
        // +11,2 -> lines 10,11 (0-based); +33 -> line 32; +102,4 -> 101..104
        assert_eq!(parse_hunks(diff), vec![10, 11, 32, 101, 102, 103, 104]);
    }

    #[test]
    fn pure_deletion_marks_the_line() {
        let diff = "@@ -5,2 +4,0 @@\n";
        // New-side position 4 (1-based) = 0-based index 3: the line right
        // after the deletion point.
        assert_eq!(parse_hunks(diff), vec![3]);
    }

    #[test]
    fn no_hunks_no_lines() {
        assert!(parse_hunks("everything clean\n").is_empty());
    }

    #[test]
    fn statuses_run_without_error() {
        // Smoke-test the real git call; contents depend on checkout state,
        // so we only assert the command succeeds.
        let root = repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("in a git repo");
        let _ = statuses(&root);
    }

    #[test]
    fn repo_root_resolves() {
        let root = repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("in a git repo");
        assert!(root.join("Cargo.toml").exists());
    }
}
