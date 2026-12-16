//! The command line: what `lighted` was asked to do.

use std::path::PathBuf;

/// A file to open, and the place in it to go to, if one was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileArg {
    pub(crate) path: PathBuf,
    /// 1-based line and column, as people write them.
    pub(crate) line: Option<usize>,
    pub(crate) column: Option<usize>,
}

/// What the arguments come to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invocation {
    /// Run the editor: with this folder in the file tree (the first one
    /// named), and these files open.
    Run {
        folder: Option<PathBuf>,
        files: Vec<FileArg>,
    },
    /// Run the editor in a window of its own, started from another one
    /// (New Window): offer the recent folders, as a start with nothing
    /// named does, but leave the documents without a file kept from the
    /// last quit to the window that has them.
    NewWindow,
    Help,
    Version,
    /// Serve MCP on standard input and output (see `mcp::bridge`).
    Mcp,
    /// Print what the user has open, for an agent's prompt (see
    /// `mcp::context`).
    Context,
    /// Test lighted in a window, with the person who started it (see
    /// `app::selftest`).
    #[cfg(feature = "self-test")]
    SelfTest,
    /// An argument that cannot be understood, and why.
    Mistake(String),
}

pub(crate) const VERSION: &str = concat!("lighted ", env!("CARGO_PKG_VERSION"));

pub(crate) const HELP: &str = "\
A native, GPU-rendered code editor.

Usage: lighted [OPTIONS] [PATH]...

  lighted                  pick a folder opened before, with its tabs
  lighted FILE...          open the files
  lighted FILE:LINE[:COL]  open a file at a line (and column)
  lighted FOLDER           open the folder in the file tree, with its tabs

Options:
  -h, --help       show this and exit
  -V, --version    show the version and exit
  --new-window     an empty window that offers the folders opened before,
                   without the documents without a file (New Window)
  --mcp            serve the editor's MCP tools on standard input and output,
                   for a coding agent (it talks to the running lighted)
  --context        print what you have open in lighted, in a few lines, for
                   a coding agent's prompt (a Claude Code hook runs it)
  --               what follows are paths, even if they start with `-`

Files (in $XDG_CONFIG_HOME/lighted, or ~/.config/lighted; on Windows in
%APPDATA%\\lighted):
  settings.toml, keymap.json, snippets.json, session.json

Environment:
  LIGHTED_SETTINGS, LIGHTED_KEYMAP, LIGHTED_SNIPPETS, LIGHTED_SESSION
                   use these files in place of the ones above
  LIGHTED_THEME    a Zed theme file to use
  LIGHTED_LSP_LOG  if set, trace the language servers' messages to stderr
";

/// `text` as a file to open. `exists` says whether a path is there: a
/// `:LINE` or `:LINE:COL` at the end is a place in the file only if the
/// whole of `text` is not itself a file's name.
fn file_arg(text: &str, exists: impl Fn(&str) -> bool) -> FileArg {
    let plain = || FileArg {
        path: PathBuf::from(text),
        line: None,
        column: None,
    };
    if exists(text) {
        return plain();
    }
    let number = |digits: &str| digits.parse::<usize>().ok().filter(|n| *n > 0);
    let mut parts = text.rsplitn(3, ':');
    let (last, middle, first) = (parts.next(), parts.next(), parts.next());
    // path:line:column, then path:line.
    if let (Some(column), Some(line), Some(path)) =
        (last.and_then(number), middle.and_then(number), first)
        && !path.is_empty()
    {
        return FileArg {
            path: PathBuf::from(path),
            line: Some(line),
            column: Some(column),
        };
    }
    if let (Some(line), Some((path, _))) = (last.and_then(number), text.rsplit_once(':'))
        && !path.is_empty()
    {
        return FileArg {
            path: PathBuf::from(path),
            line: Some(line),
            column: None,
        };
    }
    plain()
}

/// Read the arguments (without the program's name). `exists` and
/// `is_dir` say what is on disk.
pub(crate) fn parse(
    args: impl IntoIterator<Item = String>,
    exists: impl Fn(&str) -> bool,
    is_dir: impl Fn(&str) -> bool,
) -> Invocation {
    let mut folder = None;
    let mut files = Vec::new();
    let mut options = true;
    let mut new_window = false;
    for arg in args {
        if options && arg.starts_with('-') && arg != "-" {
            match arg.as_str() {
                "--" => options = false,
                "-h" | "--help" => return Invocation::Help,
                "-V" | "--version" => return Invocation::Version,
                "--mcp" => return Invocation::Mcp,
                "--context" => return Invocation::Context,
                "--new-window" => new_window = true,
                #[cfg(feature = "self-test")]
                "--self-test" => return Invocation::SelfTest,
                #[cfg(not(feature = "self-test"))]
                "--self-test" => {
                    return Invocation::Mistake(
                        "this build has no self-test (one built with \
                         `cargo build --features self-test` has)"
                            .to_string(),
                    );
                }
                _ => return Invocation::Mistake(format!("unknown option '{arg}'")),
            }
            continue;
        }
        if is_dir(&arg) {
            if folder.is_some() {
                return Invocation::Mistake("only one folder can be opened".to_string());
            }
            folder = Some(PathBuf::from(arg));
        } else {
            files.push(file_arg(&arg, &exists));
        }
    }
    if new_window {
        if folder.is_some() || !files.is_empty() {
            return Invocation::Mistake("--new-window opens no paths".to_string());
        }
        return Invocation::NewWindow;
    }
    Invocation::Run { folder, files }
}

/// The arguments this process was started with, read.
pub(crate) fn invocation() -> Invocation {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    let path = |text: &str| PathBuf::from(text);
    parse(args, |text| path(text).exists(), |text| path(text).is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Invocation {
        let exists = |path: &str| ["a.rs", "src", "odd:3", "-x"].contains(&path);
        let is_dir = |path: &str| path == "src" || path == "other";
        parse(args.iter().map(|arg| arg.to_string()), exists, is_dir)
    }

    fn file(path: &str, line: Option<usize>, column: Option<usize>) -> FileArg {
        FileArg {
            path: PathBuf::from(path),
            line,
            column,
        }
    }

    #[test]
    fn paths_are_told_apart() {
        assert_eq!(
            read(&[]),
            Invocation::Run {
                folder: None,
                files: vec![]
            }
        );
        assert_eq!(
            read(&["a.rs", "src", "new.txt"]),
            Invocation::Run {
                folder: Some(PathBuf::from("src")),
                files: vec![file("a.rs", None, None), file("new.txt", None, None)],
            }
        );
        assert_eq!(
            read(&["src", "other"]),
            Invocation::Mistake("only one folder can be opened".to_string())
        );
    }

    #[test]
    fn a_new_window_is_empty() {
        assert_eq!(read(&["--new-window"]), Invocation::NewWindow);
        assert_eq!(
            read(&["--new-window", "a.rs"]),
            Invocation::Mistake("--new-window opens no paths".to_string())
        );
    }

    #[test]
    fn a_place_in_a_file_is_read() {
        let files = |args: &[&str]| match read(args) {
            Invocation::Run { files, .. } => files,
            other => panic!("{other:?}"),
        };
        assert_eq!(files(&["a.rs:12"]), [file("a.rs", Some(12), None)]);
        assert_eq!(files(&["a.rs:12:5"]), [file("a.rs", Some(12), Some(5))]);
        assert_eq!(files(&["b.rs:7"]), [file("b.rs", Some(7), None)]);
        // A file that is really called that is that file.
        assert_eq!(files(&["odd:3"]), [file("odd:3", None, None)]);
        // Not numbers, or no name: just a name.
        assert_eq!(files(&["a.rs:x"]), [file("a.rs:x", None, None)]);
        assert_eq!(files(&["a.rs:0"]), [file("a.rs:0", None, None)]);
        assert_eq!(files(&[":4"]), [file(":4", None, None)]);
        assert_eq!(files(&["a:b:9"]), [file("a:b", Some(9), None)]);
        // A Windows drive's colon is part of the name.
        let windows = r"C:\src\a.rs";
        assert_eq!(files(&[windows]), [file(windows, None, None)]);
        let at = |place: &str| format!("{windows}:{place}");
        assert_eq!(files(&[&at("12")]), [file(windows, Some(12), None)]);
        assert_eq!(files(&[&at("12:5")]), [file(windows, Some(12), Some(5))]);
    }

    /// Every version is in the changelog (a release takes its notes from
    /// there) and in the description for software centres.
    #[test]
    fn the_version_is_written_down() {
        let version = env!("CARGO_PKG_VERSION");
        let changelog = include_str!("../CHANGELOG.md");
        assert!(
            changelog
                .lines()
                .any(|line| line == format!("## {version}")),
            "CHANGELOG.md has no section for {version}"
        );
        let metainfo = include_str!("../assets/desktop/io.github.bml303.lighted.metainfo.xml");
        assert!(
            metainfo.contains(&format!("<release version=\"{version}\"")),
            "the metainfo has no release {version}"
        );
    }

    #[test]
    fn options_are_read() {
        assert_eq!(read(&["--help"]), Invocation::Help);
        assert_eq!(read(&["a.rs", "-h"]), Invocation::Help);
        assert_eq!(read(&["-V"]), Invocation::Version);
        assert_eq!(read(&["--version", "--nope"]), Invocation::Version);
        assert_eq!(read(&["--mcp"]), Invocation::Mcp);
        assert_eq!(read(&["--context"]), Invocation::Context);
        assert_eq!(
            read(&["--nope"]),
            Invocation::Mistake("unknown option '--nope'".to_string())
        );
        // After `--`, and for a lone `-`, a dash is part of a name.
        assert_eq!(
            read(&["--", "-x", "-"]),
            Invocation::Run {
                folder: None,
                files: vec![file("-x", None, None), file("-", None, None)],
            }
        );
        assert!(HELP.contains("--version") && VERSION.starts_with("lighted "));
    }
}
