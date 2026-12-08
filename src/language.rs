//! The languages lighted knows: for each, which files are written in it,
//! the tree-sitter grammar and highlighting queries that color it, and the
//! language server that analyzes it (if one is commonly available).
//!
//! Adding a language is one entry in `LANGUAGES` (plus its grammar crate in
//! `Cargo.toml`). Language servers are not bundled: a server is used when
//! its program is on the `PATH`, and quietly skipped when it is not.

use std::path::Path;

/// How to run a language server.
pub(crate) struct Server {
    pub(crate) program: &'static str,
    pub(crate) args: &'static [&'static str],
    /// What the protocol calls this language (`languageId`).
    pub(crate) language_id: &'static str,
    /// Files that mark the root of a project in this language; the server
    /// is started for the nearest ancestor directory containing one.
    pub(crate) root_markers: &'static [&'static str],
}

pub(crate) struct Language {
    /// Lowercase name; also the directory name of the language's queries
    /// in a Zed extension (`languages/<name>/highlights.scm`).
    pub(crate) name: &'static str,
    /// File extensions, without the dot, lowercase.
    pub(crate) extensions: &'static [&'static str],
    /// Whole file names, for files without a telling extension.
    pub(crate) file_names: &'static [&'static str],
    pub(crate) grammar: fn() -> tree_sitter::Language,
    /// The highlighting query, in parts that are concatenated: a grammar
    /// that extends another (TypeScript, C++) reuses the other's query.
    pub(crate) highlights: &'static [&'static str],
    pub(crate) server: Option<Server>,
}

const TYPESCRIPT_SERVER: &[&str] = &["tsconfig.json", "jsconfig.json", "package.json"];

pub(crate) static LANGUAGES: &[Language] = &[
    Language {
        name: "rust",
        extensions: &["rs"],
        file_names: &[],
        grammar: || tree_sitter_rust::LANGUAGE.into(),
        highlights: &[include_str!("../assets/queries/rust.scm")],
        server: Some(Server {
            program: "rust-analyzer",
            args: &[],
            language_id: "rust",
            root_markers: &["Cargo.toml"],
        }),
    },
    Language {
        name: "python",
        extensions: &["py", "pyi"],
        file_names: &[],
        grammar: || tree_sitter_python::LANGUAGE.into(),
        highlights: &[tree_sitter_python::HIGHLIGHTS_QUERY],
        server: Some(Server {
            program: "pyright-langserver",
            args: &["--stdio"],
            language_id: "python",
            root_markers: &["pyproject.toml", "setup.py", "requirements.txt"],
        }),
    },
    Language {
        name: "javascript",
        extensions: &["js", "mjs", "cjs", "jsx"],
        file_names: &[],
        grammar: || tree_sitter_javascript::LANGUAGE.into(),
        highlights: &[
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "javascript",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "typescript",
        extensions: &["ts", "mts", "cts"],
        file_names: &[],
        grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "typescript",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "tsx",
        extensions: &["tsx"],
        file_names: &[],
        grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "typescriptreact",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "go",
        extensions: &["go"],
        file_names: &[],
        grammar: || tree_sitter_go::LANGUAGE.into(),
        highlights: &[tree_sitter_go::HIGHLIGHTS_QUERY],
        server: Some(Server {
            program: "gopls",
            args: &[],
            language_id: "go",
            root_markers: &["go.mod"],
        }),
    },
    Language {
        name: "c",
        extensions: &["c", "h"],
        file_names: &[],
        grammar: || tree_sitter_c::LANGUAGE.into(),
        highlights: &[tree_sitter_c::HIGHLIGHT_QUERY],
        server: Some(Server {
            program: "clangd",
            args: &[],
            language_id: "c",
            root_markers: &["compile_commands.json", "CMakeLists.txt", "Makefile"],
        }),
    },
    Language {
        name: "cpp",
        extensions: &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
        file_names: &[],
        grammar: || tree_sitter_cpp::LANGUAGE.into(),
        highlights: &[
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            tree_sitter_c::HIGHLIGHT_QUERY,
        ],
        server: Some(Server {
            program: "clangd",
            args: &[],
            language_id: "cpp",
            root_markers: &["compile_commands.json", "CMakeLists.txt", "Makefile"],
        }),
    },
    Language {
        name: "bash",
        extensions: &["sh", "bash", "zsh"],
        file_names: &[".bashrc", ".bash_profile", ".profile", ".zshrc"],
        grammar: || tree_sitter_bash::LANGUAGE.into(),
        highlights: &[tree_sitter_bash::HIGHLIGHT_QUERY],
        server: None,
    },
    Language {
        name: "json",
        extensions: &["json", "jsonc"],
        file_names: &[],
        grammar: || tree_sitter_json::LANGUAGE.into(),
        highlights: &[tree_sitter_json::HIGHLIGHTS_QUERY],
        server: None,
    },
    Language {
        name: "toml",
        extensions: &["toml"],
        file_names: &["Cargo.lock"],
        grammar: || tree_sitter_toml_ng::LANGUAGE.into(),
        highlights: &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        server: None,
    },
    Language {
        name: "yaml",
        extensions: &["yaml", "yml"],
        file_names: &[],
        grammar: || tree_sitter_yaml::LANGUAGE.into(),
        highlights: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        server: None,
    },
    Language {
        name: "html",
        extensions: &["html", "htm"],
        file_names: &[],
        grammar: || tree_sitter_html::LANGUAGE.into(),
        highlights: &[tree_sitter_html::HIGHLIGHTS_QUERY],
        server: None,
    },
    Language {
        name: "css",
        extensions: &["css"],
        file_names: &[],
        grammar: || tree_sitter_css::LANGUAGE.into(),
        highlights: &[tree_sitter_css::HIGHLIGHTS_QUERY],
        server: None,
    },
    Language {
        // The block structure only (headings, lists, code fences, quotes);
        // inline markup needs a second grammar layered on top.
        name: "markdown",
        extensions: &["md", "markdown"],
        file_names: &[],
        grammar: || tree_sitter_md::LANGUAGE.into(),
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        server: None,
    },
];

/// The language of the file at `path`, judged by its name alone.
/// A file name of the language a Markdown code block names after its
/// opening fence (`rust`, `py`, `sh` …): a language's name or one of its
/// extensions.
pub(crate) fn path_for_tag(tag: &str) -> Option<String> {
    let tag = match tag {
        "shell" | "console" | "zsh" => "bash",
        "c++" => "cpp",
        "golang" => "go",
        "yml" => "yaml",
        tag => tag,
    };
    let language = LANGUAGES
        .iter()
        .find(|l| l.name == tag || l.extensions.contains(&tag))?;
    match (language.extensions.first(), language.file_names.first()) {
        (Some(extension), _) => Some(format!("code.{extension}")),
        (None, Some(name)) => Some(name.to_string()),
        (None, None) => None,
    }
}

pub(crate) fn for_path(path: &str) -> Option<&'static Language> {
    let name = Path::new(path).file_name()?.to_str()?;
    let extension = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    LANGUAGES.iter().find(|language| {
        language.file_names.contains(&name)
            || extension
                .as_deref()
                .is_some_and(|e| language.extensions.contains(&e))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_found_by_extension_or_file_name() {
        let name = |path| for_path(path).map(|language| language.name);
        assert_eq!(name("src/main.rs"), Some("rust"));
        assert_eq!(name("/a/b/App.TSX"), Some("tsx"));
        assert_eq!(name("script.py"), Some("python"));
        assert_eq!(name("include/x.hpp"), Some("cpp"));
        assert_eq!(name("Cargo.lock"), Some("toml"));
        assert_eq!(name("/home/me/.bashrc"), Some("bash"));
        assert_eq!(name("notes.txt"), None);
        assert_eq!(name("rs"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn no_extension_or_name_belongs_to_two_languages() {
        let mut seen = std::collections::HashSet::new();
        for language in LANGUAGES {
            for key in language.extensions.iter().chain(language.file_names) {
                assert!(seen.insert(*key), "{key} is claimed twice");
            }
        }
    }
}
