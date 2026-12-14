//! The project: which files belong to it, finding one by a fuzzy query
//! (the "Go to File" list), and searching their text ("Find in Files").
//!
//! A project is a git working tree where there is one — its files are then
//! whatever git tracks plus untracked files it does not ignore, so build
//! output and dependencies stay out of the list. Outside a repository the
//! directory is walked instead, skipping hidden entries and the usual
//! build/dependency directories.

use std::path::{Path, PathBuf};

use crate::command::fuzzy_score;
use crate::find::{find_in_line, is_exact};
use crate::git;

/// A walk (outside a repository) stops after this many files.
const WALK_LIMIT: usize = 20_000;

/// Files larger than this are not searched (generated or data files).
const SEARCH_MAX_FILE: u64 = 1 << 20;

/// Loading text for a search stops once this much has been read.
const SEARCH_MAX_TOTAL: usize = 64 << 20;

/// Directories a walk does not descend into.
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "build", "dist", "__pycache__"];

/// The root of the project containing the directory `dir`: its git working
/// tree, or `dir` itself (made absolute) outside a repository.
pub(crate) fn project_root(dir: &Path) -> PathBuf {
    git::repo_root(dir)
        .or_else(|| std::path::absolute(dir).ok())
        .unwrap_or_else(|| dir.to_path_buf())
}

/// The project's files, as sorted paths relative to `root` with `/`
/// separators.
pub(crate) fn list_files(root: &Path) -> Vec<String> {
    let mut files = git::list_files(root).unwrap_or_else(|| {
        let mut files = Vec::new();
        walk(root, "", &mut files);
        files
    });
    files.sort();
    files.dedup();
    files
}

/// Collect the files under `dir` into `files`, as paths prefixed by
/// `prefix` (the path of `dir` relative to the root, `""` or ending in `/`).
fn walk(dir: &Path, prefix: &str, files: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if files.len() >= WALK_LIMIT {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // `file_type` does not follow symlinks, so a link to a directory is
        // neither listed nor entered — no cycles.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !SKIPPED_DIRS.contains(&name.as_str()) {
                walk(&entry.path(), &format!("{prefix}{name}/"), files);
            }
        } else if kind.is_file() {
            files.push(format!("{prefix}{name}"));
        }
    }
}

/// The files matching `query`, best first, as indices into `files`; at most
/// `limit` of them. An empty query lists the files in order.
///
/// A query matches a path if its characters appear in it in order. One
/// that matches within the file name alone ranks above one that needs the
/// directories too — unless the query itself contains a `/`. Among equals
/// the shorter path wins.
pub(crate) fn rank_files(query: &str, files: &[String], limit: usize) -> Vec<usize> {
    let query = query.trim();
    if query.is_empty() {
        return (0..files.len().min(limit)).collect();
    }
    let by_name = !query.contains('/');
    let mut scored: Vec<(i32, usize, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, path)| {
            let name = path.rsplit('/').next().unwrap_or(path);
            let score = by_name
                .then(|| fuzzy_score(query, name).map(|score| score + 30))
                .flatten()
                .or_else(|| fuzzy_score(query, path))?;
            Some((score, path.len(), i))
        })
        .collect();
    scored.sort_by_key(|&(score, len, i)| (std::cmp::Reverse(score), len, i));
    scored.truncate(limit);
    scored.into_iter().map(|(_, _, i)| i).collect()
}

/// A file's text, held in memory while a search is open.
pub(crate) struct SearchFile {
    /// Path relative to the project root.
    pub(crate) path: String,
    pub(crate) text: String,
}

/// What a thread got ready for the palette, of the project at `root`:
/// its files listed for Go to File, or read for Find in Files.
pub(crate) enum Loaded {
    Files {
        root: std::path::PathBuf,
        files: Vec<String>,
    },
    Texts {
        root: std::path::PathBuf,
        files: Vec<SearchFile>,
    },
}

/// A line that matches a search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    /// Index into the searched files.
    pub(crate) file: usize,
    /// 0-based line number.
    pub(crate) line: usize,
    /// Where the line is in the file's text (without its line break).
    pub(crate) line_range: std::ops::Range<usize>,
    /// The first match, as a byte range within the line.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Read the text of `files` (paths relative to `root`) for searching, in
/// the same order. Left out: files that are large, binary or not UTF-8,
/// and everything after the total size limit is reached.
pub(crate) fn load_texts(root: &Path, files: &[String]) -> Vec<SearchFile> {
    let mut loaded = Vec::new();
    let mut total = 0;
    for path in files {
        if total >= SEARCH_MAX_TOTAL {
            break;
        }
        let full = root.join(path);
        if !std::fs::metadata(&full).is_ok_and(|m| m.is_file() && m.len() <= SEARCH_MAX_FILE) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&full) else {
            continue; // unreadable, or not UTF-8
        };
        if text.contains('\0') {
            continue; // binary data that happens to be valid UTF-8
        }
        total += text.len();
        loaded.push(SearchFile {
            path: path.clone(),
            text,
        });
    }
    loaded
}

/// The lines of `files` containing `query`, in file and line order; at most
/// `limit` of them. Matching is "smart case", as in find-in-file (see
/// `crate::find`). An empty query finds nothing.
pub(crate) fn search(query: &str, files: &[SearchFile], limit: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    let exact = is_exact(query);
    for (file, source) in files.iter().enumerate() {
        let mut offset = 0;
        for (line, text) in source.text.split('\n').enumerate() {
            let line_start = offset;
            offset += text.len() + 1;
            let text = text.strip_suffix('\r').unwrap_or(text);
            if let Some(start) = find_in_line(text, query, exact, 0) {
                if hits.len() == limit {
                    return hits;
                }
                hits.push(Hit {
                    file,
                    line,
                    line_range: line_start..line_start + text.len(),
                    start,
                    end: start + query.len(),
                });
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus(files: &[(&str, &str)]) -> Vec<SearchFile> {
        files
            .iter()
            .map(|(path, text)| SearchFile {
                path: path.to_string(),
                text: text.to_string(),
            })
            .collect()
    }

    #[test]
    fn search_finds_lines_with_smart_case() {
        let files = corpus(&[
            ("a.rs", "fn main() {\n    let Total = 1;\n}\n"),
            ("b.rs", "// total\r\nlet total = Total;"),
        ]);
        let found = |query: &str| -> Vec<(usize, usize, &str, &str)> {
            search(query, &files, 100)
                .into_iter()
                .map(|h| {
                    let line = &files[h.file].text[h.line_range.clone()];
                    (h.file, h.line, line, &line[h.start..h.end])
                })
                .collect::<Vec<_>>()
        };
        // Lowercase query: any case. One hit per line, at its first match.
        assert_eq!(
            found("total"),
            [
                (0, 1, "    let Total = 1;", "Total"),
                (1, 0, "// total", "total"),
                (1, 1, "let total = Total;", "total"),
            ]
        );
        // An uppercase letter makes it exact.
        assert_eq!(
            found("Total"),
            [
                (0, 1, "    let Total = 1;", "Total"),
                (1, 1, "let total = Total;", "Total"),
            ]
        );
        assert!(found("").is_empty());
        assert!(found("nowhere").is_empty());
        assert_eq!(search("t", &files, 2).len(), 2);
    }

    #[test]
    fn loading_skips_binary_and_missing_files() {
        let dir = std::env::temp_dir().join(format!("lighted-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("text.txt"), "hello").unwrap();
        std::fs::write(dir.join("nul.bin"), "a\0b").unwrap();
        std::fs::write(dir.join("latin1.txt"), [0xE9u8, 0x20, 0xFF]).unwrap();
        let names = ["gone.txt", "latin1.txt", "nul.bin", "text.txt"].map(String::from);
        let loaded = load_texts(&dir, &names);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            (loaded[0].path.as_str(), loaded[0].text.as_str()),
            ("text.txt", "hello")
        );
    }

    fn ranked<'a>(query: &str, files: &'a [String]) -> Vec<&'a str> {
        rank_files(query, files, 50)
            .into_iter()
            .map(|i| files[i].as_str())
            .collect()
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn file_name_matches_rank_above_directory_matches() {
        let files = files(&[
            "README.md",
            "src/app/mod.rs",
            "src/editor.rs",
            "src/model/data.rs",
            "src/view/mod.rs",
        ]);
        // "mod" is in a file name twice and in a directory once.
        assert_eq!(
            ranked("mod", &files),
            ["src/app/mod.rs", "src/view/mod.rs", "src/model/data.rs"]
        );
        // Initials and case-insensitivity.
        assert_eq!(ranked("READ", &files), ["README.md"]);
        // A looser match elsewhere is still listed, but after the name match.
        assert_eq!(ranked("edrs", &files)[0], "src/editor.rs");
        assert!(ranked("zzz", &files).is_empty());
    }

    #[test]
    fn a_slash_in_the_query_matches_across_directories() {
        let files = files(&["src/app/mod.rs", "src/view/mod.rs", "src/view/doc.rs"]);
        assert_eq!(ranked("view/mod", &files), ["src/view/mod.rs"]);
        assert_eq!(ranked("v/d", &files)[0], "src/view/doc.rs");
    }

    #[test]
    fn empty_query_lists_files_in_order_up_to_the_limit() {
        let files = files(&["a", "b", "c"]);
        assert_eq!(rank_files("", &files, 2), [0, 1]);
        assert_eq!(rank_files("  ", &files, 9), [0, 1, 2]);
    }

    #[test]
    fn this_repository_lists_its_sources_but_not_its_build_output() {
        let root = project_root(Path::new("src"));
        assert_eq!(root, std::env::current_dir().unwrap());
        let files = list_files(&root);
        assert!(files.contains(&"src/main.rs".to_string()));
        assert!(files.contains(&"Cargo.toml".to_string()));
        assert!(!files.iter().any(|f| f.starts_with("target/")));
        assert!(!files.iter().any(|f| f.starts_with(".git/")));
    }

    #[test]
    fn walking_skips_hidden_and_build_directories() {
        let dir = std::env::temp_dir().join(format!("lighted-walk-{}", std::process::id()));
        for sub in ["src/deep", ".hidden", "target/debug", "node_modules/x"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for file in [
            "a.txt",
            "src/b.rs",
            "src/deep/c.rs",
            ".hidden/d",
            ".env",
            "target/debug/e",
            "node_modules/x/f.js",
        ] {
            std::fs::write(dir.join(file), "").unwrap();
        }
        let mut found = Vec::new();
        walk(&dir, "", &mut found);
        found.sort();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(found, ["a.txt", "src/b.rs", "src/deep/c.rs"]);
    }
}
