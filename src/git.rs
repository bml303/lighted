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

/// `git -C <dir>`, to be given its arguments. It has nobody to ask: no
/// input, and no terminal to ask for a name or a password on (git would
/// open the one lighted was started from, and wait there for an answer
/// to a question nobody sees). What asks in a window of its own, as a
/// key's passphrase does, still can.
fn command(dir: &Path) -> std::process::Command {
    let mut command = crate::platform::command("git");
    command
        .arg("-C")
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        // The paths given are files' names, not patterns:
        // `pages/[id].tsx` is that file.
        .env("GIT_LITERAL_PATHSPECS", "1");
    command
}

/// Run `git -C <dir> <args...>` and return stdout, or `None` if git is
/// missing, the command failed, or the output isn't valid UTF-8.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = command(dir)
        .args(args)
        // These are questions asked in the background: they must not
        // take the index lock from a git the user is running (nor write
        // to `.git`, which we watch).
        .env("GIT_OPTIONAL_LOCKS", "0")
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
    // (git on Windows writes `C:/a/b`.)
    let root = PathBuf::from(native_separators(out.trim()));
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
            let real = crate::platform::canonicalize(dir)
                .ok()?
                .join(file.file_name()?);
            real.strip_prefix(&root).ok()?.to_path_buf()
        }
    };
    Some((root, git_separators(&rel.to_string_lossy())))
}

/// A path as the system writes it: with `\` on Windows.
fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// A path inside a repository as git writes it: with `/` everywhere.
pub(crate) fn git_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

/// The files of the repository at `root` that are tracked, or untracked
/// but not ignored, as paths relative to `root`. `None` if `root` is not in
/// a repository (or git is missing).
pub fn list_files(root: &Path) -> Option<Vec<String>> {
    let out = git(
        root,
        &[
            "ls-files",
            // Each path as it is, ended by a NUL, rather than quoted.
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let paths = out.split('\0').filter(|path| !path.is_empty());
    Some(paths.map(String::from).collect())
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
    let Some(out) = git(root, &["status", "--porcelain", "-z"]) else {
        return map;
    };
    for entry in status_entries(&out) {
        if let Some((path, state)) = parse_status_line(entry) {
            map.insert(path, state);
        }
    }
    map
}

/// The entries of `git status --porcelain -z`: each two status columns, a
/// space, then the path as it is. (Without `-z` git puts a path with a
/// space, a quote or a letter outside ASCII in quotes, with escapes: such
/// files had no state in the tree, and were listed under names that are
/// not theirs.) A renamed or copied file is followed by the path it had,
/// which is left out.
fn status_entries(out: &str) -> Vec<&str> {
    let mut entries = Vec::new();
    let mut all = out.split('\0').filter(|entry| !entry.is_empty());
    while let Some(entry) = all.next() {
        if entry.starts_with(['R', 'C']) || entry[1..].starts_with(['R', 'C']) {
            all.next();
        }
        entries.push(entry);
    }
    entries
}

/// Parse one entry of `git status --porcelain -z`: two status columns, a
/// space, then the path.
fn parse_status_line(line: &str) -> Option<(String, FileState)> {
    if line.len() < 4 || !line.is_char_boundary(3) {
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
    Some((line[3..].to_string(), state))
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
        &[
            "diff",
            "HEAD",
            "--no-color",
            // (git's own diff, whatever program is set up to show them.)
            "--no-ext-diff",
            "--unified=0",
            "--",
            rel_path,
        ],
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

/// Run `git -C <dir> <args...>` for its effect. `Err` is what git said
/// went wrong (the first line of it).
fn run(dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = command(dir)
        .args(args)
        .output()
        .map_err(|err| format!("git could not be run: {err}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = if said.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        said
    };
    let line = said.lines().find(|line| !line.trim().is_empty());
    Err(line.unwrap_or("git failed").trim().to_string())
}

/// A file with changes: its path in the repository and its two status
/// letters — what is staged for the next commit, and what is not yet.
/// (`?` in the second place: git does not track the file.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub staged: Option<char>,
    pub unstaged: Option<char>,
}

/// Every file of the repository at `root` with changes, in git's order.
pub fn changes(root: &Path) -> Vec<Change> {
    let args = ["status", "--porcelain", "-z", "--untracked-files=all"];
    let out = git(root, &args).unwrap_or_default();
    let entries = status_entries(&out);
    entries.into_iter().filter_map(parse_change).collect()
}

/// One `git status --porcelain` line as a `Change`.
fn parse_change(line: &str) -> Option<Change> {
    if line.len() < 4 || !line.is_char_boundary(3) {
        return None;
    }
    let (x, y) = (line.as_bytes()[0] as char, line.as_bytes()[1] as char);
    let path = line[3..].to_string();
    let (staged, unstaged) = match (x, y) {
        ('?', '?') => (None, Some('?')),
        ('!', _) => return None, // ignored
        (x, y) => (Some(x).filter(|x| *x != ' '), Some(y).filter(|y| *y != ' ')),
    };
    Some(Change {
        path,
        staged,
        unstaged,
    })
}

/// The branch checked out at `root` — or, with none (a detached HEAD),
/// the commit's short hash.
pub fn branch(root: &Path) -> Option<String> {
    let name = git(root, &["branch", "--show-current"])?;
    if !name.trim().is_empty() {
        return Some(name.trim().to_string());
    }
    let hash = git(root, &["rev-parse", "--short", "HEAD"])?;
    Some(hash.trim().to_string()).filter(|hash| !hash.is_empty())
}

/// The local branches of the repository at `root`.
pub fn branches(root: &Path) -> Vec<String> {
    git(root, &["branch", "--format=%(refname:short)"])
        .unwrap_or_default()
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|name| !name.is_empty() && !name.starts_with('('))
        .collect()
}

/// Stage `paths` (relative to `root`) for the next commit.
pub fn stage(root: &Path, paths: &[&str]) -> Result<(), String> {
    run(root, &[&["add", "--all", "--"], paths].concat())
}

/// Take `paths` out of the next commit again; their changes stay.
pub fn unstage(root: &Path, paths: &[&str]) -> Result<(), String> {
    run(root, &[&["reset", "-q", "--"], paths].concat())
}

/// Stage every change in the repository.
pub fn stage_all(root: &Path) -> Result<(), String> {
    run(root, &["add", "--all"])
}

/// Commit what is staged.
pub fn commit(root: &Path, message: &str) -> Result<(), String> {
    run(root, &["commit", "-q", "-m", message])
}

/// Check out branch `name`, creating it first with `create`.
pub fn switch(root: &Path, name: &str, create: bool) -> Result<(), String> {
    if create {
        run(root, &["switch", "-q", "-c", name])
    } else {
        run(root, &["switch", "-q", name])
    }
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

/// One change of a file against the last commit: its lines `start..start
/// + len` (0-based; none, if lines were only taken out — then `start`
/// is where they were) stand where the lines `old` are in the commit.
#[derive(Debug, PartialEq, Eq)]
pub struct Hunk {
    pub start: usize,
    pub len: usize,
    pub old: Vec<String>,
}

/// The changes of the file on disk against the last commit, in order.
pub fn hunks(root: &Path, rel_path: &str) -> Vec<Hunk> {
    git(
        root,
        &[
            "diff",
            "HEAD",
            "--no-color",
            "--no-ext-diff",
            "--unified=0",
            "--",
            rel_path,
        ],
    )
    .map(|diff| parse_full_hunks(&diff))
    .unwrap_or_default()
}

/// The hunks of a `--unified=0` diff of one file.
fn parse_full_hunks(diff: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // @@ -12,7 +34,8 @@: the new side says where we are.
            let Some(new_side) = rest.split(' ').find_map(|part| part.strip_prefix('+')) else {
                continue;
            };
            let (start, len) = new_side.split_once(',').unwrap_or((new_side, "1"));
            let (Ok(start), Ok(len)) = (start.parse::<usize>(), len.parse::<usize>()) else {
                continue;
            };
            hunks.push(Hunk {
                // (With no lines, `start` is the line they come after.)
                start: if len == 0 {
                    start
                } else {
                    start.saturating_sub(1)
                },
                len,
                old: Vec::new(),
            });
        } else if let (Some(hunk), Some(old)) = (hunks.last_mut(), line.strip_prefix('-')) {
            hunk.old.push(old.to_string());
        }
    }
    hunks
}

/// Who last changed a line, and in which commit.
#[derive(Debug, PartialEq, Eq)]
pub struct Blame {
    /// The commit's short hash; `None` for a line not committed yet.
    pub commit: Option<String>,
    pub author: String,
    /// The day, as `YYYY-MM-DD` in the author's time zone.
    pub date: String,
    /// The first line of the commit message.
    pub summary: String,
}

/// Who last changed line `line` (0-based) of the file.
pub fn blame(root: &Path, rel_path: &str, line: usize) -> Option<Blame> {
    let range = format!("{0},{0}", line + 1);
    let out = git(
        root,
        &["blame", "--porcelain", "-L", &range, "--", rel_path],
    )?;
    parse_blame(&out)
}

/// Read the `--porcelain` blame of one line.
fn parse_blame(out: &str) -> Option<Blame> {
    let hash = out.split_whitespace().next()?;
    let field = |name: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
    };
    let time: i64 = field("author-time")?.parse().ok()?;
    // The zone is +hhmm or -hhmm.
    let zone = field("author-tz").unwrap_or("+0000");
    let minutes = |digits: &str| -> Option<i64> {
        Some(digits.get(..2)?.parse::<i64>().ok()? * 60 + digits.get(2..4)?.parse::<i64>().ok()?)
    };
    let offset = match zone.split_at_checked(1) {
        Some(("-", digits)) => -minutes(digits).unwrap_or(0),
        Some((_, digits)) => minutes(digits).unwrap_or(0),
        None => 0,
    };
    Some(Blame {
        commit: (!hash.bytes().all(|b| b == b'0')).then(|| hash.chars().take(7).collect()),
        author: field("author")?.to_string(),
        date: date_of(time + offset * 60),
        summary: field("summary").unwrap_or_default().to_string(),
    })
}

/// The day `seconds` after 1970 began is in, as `YYYY-MM-DD`.
fn date_of(seconds: i64) -> String {
    // (Days to a date: Howard Hinnant's `civil_from_days`.)
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn hunks_are_read_with_what_was_there() {
        let dir = scratch_repo("hunks");
        let (root, rel) = locate(&dir.join("a.txt")).unwrap();
        assert!(hunks(&root, &rel).is_empty());
        // `one` gone, `two` changed, two lines added at the end.
        std::fs::write(dir.join("a.txt"), "2\nthree\nfour\nfive\n").unwrap();
        let old = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        assert_eq!(
            hunks(&root, &rel),
            [
                Hunk {
                    start: 0,
                    len: 1,
                    old: old(&["one", "two"])
                },
                Hunk {
                    start: 2,
                    len: 2,
                    old: old(&[])
                },
            ]
        );
        // Only a line taken out: where it was.
        std::fs::write(dir.join("a.txt"), "one\nthree\n").unwrap();
        assert_eq!(
            hunks(&root, &rel),
            [Hunk {
                start: 1,
                len: 0,
                old: old(&["two"])
            }]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_line_is_blamed() {
        let dir = scratch_repo("blame");
        let (root, rel) = locate(&dir.join("a.txt")).unwrap();
        let blame_of = blame(&root, &rel, 1).expect("a blame");
        assert_eq!(blame_of.author, "t");
        assert_eq!(blame_of.summary, "first");
        assert_eq!(blame_of.commit.as_ref().map(String::len), Some(7));
        assert_eq!(blame_of.date.len(), 10);
        // A line changed since is nobody's yet.
        std::fs::write(dir.join("a.txt"), "one\n2\nthree\n").unwrap();
        assert_eq!(blame(&root, &rel, 1).unwrap().commit, None);
        assert!(blame(&root, &rel, 9).is_none());
        std::fs::remove_dir_all(&dir).ok();

        let porcelain = "0123456789abcdef0123456789abcdef01234567 3 3 1\nauthor Ada L\n\
            author-mail <a@example.com>\nauthor-time 1700000000\nauthor-tz -0800\n\
            summary Fix the thing\nfilename a.txt\n\tthree\n";
        assert_eq!(
            parse_blame(porcelain),
            Some(Blame {
                commit: Some("0123456".to_string()),
                author: "Ada L".to_string(),
                date: "2023-11-14".to_string(),
                summary: "Fix the thing".to_string(),
            })
        );
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(951_782_400), "2000-02-29");
        assert_eq!(date_of(1_735_689_599), "2024-12-31");
    }

    /// A repository in a fresh temporary directory, with one commit of
    /// `a.txt` ("one\ntwo\nthree\n").
    pub(crate) fn scratch_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lighted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = crate::platform::canonicalize(dir).unwrap();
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
    fn files_are_known_by_their_names_whatever_they_are() {
        let dir = scratch_repo("names");
        // A space, a letter outside ASCII, a quote, an arrow, and what
        // would be a pattern.
        let mut names = vec!["a b.txt", "größe.txt", "pages/[id].tsx"];
        // (Windows has no such file names.)
        if !cfg!(windows) {
            names.extend(["say \"hi\".txt", "a -> b.txt"]);
        }
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        // (A file the pattern would also name.)
        std::fs::write(dir.join("pages/i.tsx"), "other\n").unwrap();
        for name in &names {
            std::fs::write(dir.join(name), "one\n").unwrap();
        }
        let (states, listed) = (statuses(&dir), changes(&dir));
        let files = list_files(&dir).unwrap();
        for name in names {
            // (For the tree, new files in a new folder are told as the
            // folder.)
            if !name.contains('/') {
                assert_eq!(states.get(name), Some(&FileState::Untracked), "{name}");
            }
            assert!(listed.iter().any(|change| change.path == name), "{name}");
            assert!(files.iter().any(|file| file == name), "{name}");
        }

        // Staged by its name, the pattern's other file is not.
        stage(&dir, &["pages/[id].tsx"]).unwrap();
        let staged: Vec<String> = changes(&dir)
            .into_iter()
            .filter(|change| change.staged.is_some())
            .map(|change| change.path)
            .collect();
        assert_eq!(staged, ["pages/[id].tsx"]);
        assert!(is_tracked(&dir, "pages/[id].tsx") && !is_tracked(&dir, "pages/i.tsx"));
        // Everything still goes by the folder's name.
        unstage(&dir, &["."]).unwrap();
        assert!(changes(&dir).iter().all(|change| change.staged.is_none()));
        stage_all(&dir).unwrap();

        // A file renamed is told once, by its new name.
        std::fs::rename(dir.join("a.txt"), dir.join("z renamed.txt")).unwrap();
        stage_all(&dir).unwrap();
        assert_eq!(
            statuses(&dir).get("z renamed.txt"),
            Some(&FileState::Renamed)
        );
        assert!(!statuses(&dir).contains_key("a.txt"));
        let renamed: Vec<Change> = changes(&dir)
            .into_iter()
            .filter(|change| change.staged == Some('R'))
            .collect();
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].path, "z renamed.txt");

        // And its changed lines are those of the file with that name.
        std::fs::write(dir.join("größe.txt"), "one\ntwo\n").unwrap();
        assert_eq!(changed_lines(&dir, "größe.txt"), vec![0, 1]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn git_has_nobody_to_ask() {
        let dir = scratch_repo("asks");
        // (An alias starting with `!` is run by git's shell, on every
        // system: it says what the programs git starts are given.)
        let said = git(
            &dir,
            &["-c", "alias.said=!echo $GIT_TERMINAL_PROMPT", "said"],
        );
        assert_eq!(said.as_deref().map(str::trim), Some("0"));
        // Reading the input ends at once, with nothing: it waited for
        // whatever lighted's own input was.
        assert_eq!(
            git(&dir, &["-c", "alias.read=!cat", "read"]).as_deref(),
            Some("")
        );
        assert_eq!(run(&dir, &["-c", "alias.read=!cat", "read"]), Ok(()));
        let _ = std::fs::remove_dir_all(dir);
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
    fn changes_are_staged_committed_and_branched() {
        let dir = scratch_repo("scm");
        assert_eq!(branch(&dir).as_deref(), Some("main"));
        assert!(changes(&dir).is_empty());

        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new file.txt"), "new\n").unwrap();
        let change = |path: &str, staged, unstaged| Change {
            path: path.to_string(),
            staged,
            unstaged,
        };
        assert_eq!(
            changes(&dir),
            [
                change("a.txt", None, Some('M')),
                change("new file.txt", None, Some('?')),
            ]
        );
        stage(&dir, &["new file.txt"]).unwrap();
        assert_eq!(changes(&dir)[1], change("new file.txt", Some('A'), None));
        unstage(&dir, &["new file.txt"]).unwrap();
        assert_eq!(changes(&dir)[1], change("new file.txt", None, Some('?')));

        // Nothing staged: git refuses, and says so.
        let config = [
            "user.name=t",
            "user.email=t@example.com",
            "commit.gpgsign=false",
        ];
        for setting in config {
            let (key, value) = setting.split_once('=').unwrap();
            run(&dir, &["config", key, value]).unwrap();
        }
        assert!(commit(&dir, "nothing").is_err());
        stage_all(&dir).unwrap();
        commit(&dir, "second").unwrap();
        assert!(changes(&dir).is_empty());

        switch(&dir, "topic", true).unwrap();
        assert_eq!(branch(&dir).as_deref(), Some("topic"));
        assert_eq!(branches(&dir), ["main", "topic"]);
        switch(&dir, "main", false).unwrap();
        assert_eq!(branch(&dir).as_deref(), Some("main"));
        assert!(switch(&dir, "nowhere", false).is_err());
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
            parse_status_line("R  new.rs"),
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
