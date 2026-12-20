//! The languages lighted knows: for each, which files are written in it,
//! the tree-sitter grammar and highlighting queries that color it, and the
//! language server that analyzes it (if one is commonly available).
//!
//! Adding a language is one entry in `LANGUAGES` (plus its grammar crate in
//! `Cargo.toml`), or a language pack, which needs no code: `language_pack`
//! reads those, and they are found here before the built-in ones. Language servers are not bundled: a server is used when
//! its program is on the `PATH`, and quietly skipped when it is not.

use std::path::Path;

use crate::language_pack::{self, WasmGrammar};

/// How to run a language server.
#[derive(Clone, Copy)]
pub(crate) struct Server {
    pub(crate) program: &'static str,
    pub(crate) args: &'static [&'static str],
    /// What the protocol calls this language (`languageId`).
    pub(crate) language_id: &'static str,
    /// Files that mark the root of a project in this language; the server
    /// is started for the nearest ancestor directory containing one.
    /// (`*.sln`: any file with that extension.)
    pub(crate) root_markers: &'static [&'static str],
}

/// Where a language's tree-sitter grammar comes from.
pub(crate) enum Grammar {
    BuiltIn(fn() -> tree_sitter::Language),
    Pack(&'static WasmGrammar),
}

impl Grammar {
    /// The grammar; `None` for a pack's that cannot be loaded.
    pub(crate) fn get(&self) -> Option<tree_sitter::Language> {
        match self {
            Grammar::BuiltIn(grammar) => Some(grammar()),
            Grammar::Pack(grammar) => grammar.get(),
        }
    }
}

pub(crate) struct Language {
    /// Lowercase name; also the directory name of the language's queries
    /// in a Zed extension (`languages/<name>/highlights.scm`).
    pub(crate) name: &'static str,
    /// Other names for it, lowercase: after a Markdown code block's fence,
    /// or in an injection query.
    pub(crate) aliases: &'static [&'static str],
    /// File extensions, without the dot, lowercase.
    pub(crate) extensions: &'static [&'static str],
    /// Whole file names, for files without a telling extension.
    pub(crate) file_names: &'static [&'static str],
    /// How a line is commented out: what goes before it and, in languages
    /// that only have comments with an end, after it.
    pub(crate) comments: Option<(&'static str, &'static str)>,
    pub(crate) grammar: Grammar,
    /// The highlighting query, in parts that are concatenated: a grammar
    /// that extends another (TypeScript, C++) reuses the other's query.
    pub(crate) highlights: &'static [&'static str],
    /// A query finding the parts of a document that are written in
    /// another language (a `<script>` in HTML, a code block in Markdown):
    /// `@injection.content` captures such a part, and its language is
    /// either captured as `@injection.language` or set as the property
    /// `injection.language`. Empty if the language embeds no other.
    /// Setting `injection.overlay` keeps the host's colors where the
    /// embedded language has none of its own.
    pub(crate) injections: &'static str,
    pub(crate) server: Option<Server>,
}

const TYPESCRIPT_SERVER: &[&str] = &["tsconfig.json", "jsconfig.json", "package.json"];

pub(crate) static LANGUAGES: &[Language] = &[
    Language {
        name: "rust",
        aliases: &[],
        extensions: &["rs"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_rust::LANGUAGE.into()),
        highlights: &[include_str!("../assets/queries/rust.scm")],
        injections: "",
        server: Some(Server {
            program: "rust-analyzer",
            args: &[],
            language_id: "rust",
            root_markers: &["Cargo.toml"],
        }),
    },
    Language {
        name: "python",
        aliases: &[],
        extensions: &["py", "pyi"],
        file_names: &[],
        comments: Some(("#", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_python::LANGUAGE.into()),
        highlights: &[tree_sitter_python::HIGHLIGHTS_QUERY],
        injections: "",
        server: Some(Server {
            program: "pyright-langserver",
            args: &["--stdio"],
            language_id: "python",
            root_markers: &["pyproject.toml", "setup.py", "requirements.txt"],
        }),
    },
    Language {
        name: "javascript",
        aliases: &[],
        extensions: &["js", "mjs", "cjs", "jsx"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_javascript::LANGUAGE.into()),
        highlights: &[
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        injections: "",
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "javascript",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "typescript",
        aliases: &[],
        extensions: &["ts", "mts", "cts"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        injections: "",
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "typescript",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "tsx",
        aliases: &[],
        extensions: &["tsx"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_typescript::LANGUAGE_TSX.into()),
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        injections: "",
        server: Some(Server {
            program: "typescript-language-server",
            args: &["--stdio"],
            language_id: "typescriptreact",
            root_markers: TYPESCRIPT_SERVER,
        }),
    },
    Language {
        name: "go",
        aliases: &["golang"],
        extensions: &["go"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_go::LANGUAGE.into()),
        highlights: &[tree_sitter_go::HIGHLIGHTS_QUERY],
        injections: "",
        server: Some(Server {
            program: "gopls",
            args: &[],
            language_id: "go",
            root_markers: &["go.mod"],
        }),
    },
    Language {
        name: "c",
        aliases: &[],
        extensions: &["c", "h"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_c::LANGUAGE.into()),
        highlights: &[tree_sitter_c::HIGHLIGHT_QUERY],
        injections: "",
        server: Some(Server {
            program: "clangd",
            args: &[],
            language_id: "c",
            root_markers: &["compile_commands.json", "CMakeLists.txt", "Makefile"],
        }),
    },
    Language {
        name: "cpp",
        aliases: &["c++"],
        extensions: &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
        file_names: &[],
        comments: Some(("//", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_cpp::LANGUAGE.into()),
        highlights: &[
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            tree_sitter_c::HIGHLIGHT_QUERY,
        ],
        injections: "",
        server: Some(Server {
            program: "clangd",
            args: &[],
            language_id: "cpp",
            root_markers: &["compile_commands.json", "CMakeLists.txt", "Makefile"],
        }),
    },
    Language {
        name: "bash",
        aliases: &["shell", "console"],
        extensions: &["sh", "bash", "zsh"],
        file_names: &[".bashrc", ".bash_profile", ".profile", ".zshrc"],
        comments: Some(("#", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_bash::LANGUAGE.into()),
        highlights: &[tree_sitter_bash::HIGHLIGHT_QUERY],
        injections: "",
        server: None,
    },
    Language {
        name: "json",
        aliases: &[],
        extensions: &["json", "jsonc"],
        file_names: &[],
        comments: None,
        grammar: Grammar::BuiltIn(|| tree_sitter_json::LANGUAGE.into()),
        highlights: &[tree_sitter_json::HIGHLIGHTS_QUERY],
        injections: "",
        server: None,
    },
    Language {
        name: "toml",
        aliases: &[],
        extensions: &["toml"],
        file_names: &["Cargo.lock"],
        comments: Some(("#", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_toml_ng::LANGUAGE.into()),
        highlights: &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        injections: "",
        server: None,
    },
    Language {
        name: "yaml",
        aliases: &[],
        extensions: &["yaml", "yml"],
        file_names: &[],
        comments: Some(("#", "")),
        grammar: Grammar::BuiltIn(|| tree_sitter_yaml::LANGUAGE.into()),
        highlights: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        injections: "",
        server: None,
    },
    Language {
        name: "html",
        aliases: &[],
        extensions: &["html", "htm"],
        file_names: &[],
        comments: Some(("<!--", "-->")),
        grammar: Grammar::BuiltIn(|| tree_sitter_html::LANGUAGE.into()),
        highlights: &[tree_sitter_html::HIGHLIGHTS_QUERY],
        injections: r#"
            ((script_element (raw_text) @injection.content)
             (#set! injection.language "javascript"))
            ((style_element (raw_text) @injection.content)
             (#set! injection.language "css"))
        "#,
        server: None,
    },
    Language {
        name: "css",
        aliases: &[],
        extensions: &["css"],
        file_names: &[],
        comments: Some(("/*", "*/")),
        grammar: Grammar::BuiltIn(|| tree_sitter_css::LANGUAGE.into()),
        highlights: &[tree_sitter_css::HIGHLIGHTS_QUERY],
        injections: "",
        server: None,
    },
    Language {
        // The block structure only (headings, lists, code fences, quotes);
        // what is inside a block — emphasis, links, code spans — is the
        // inline grammar's, embedded like any other language.
        name: "markdown",
        aliases: &[],
        extensions: &["md", "markdown"],
        file_names: &[],
        comments: Some(("<!--", "-->")),
        grammar: Grammar::BuiltIn(|| tree_sitter_md::LANGUAGE.into()),
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        injections: r#"
            (fenced_code_block
              (info_string (language) @injection.language)
              (code_fence_content) @injection.content)
            ((html_block) @injection.content
             (#set! injection.language "html"))
            ((minus_metadata) @injection.content
             (#set! injection.language "yaml"))
            ((plus_metadata) @injection.content
             (#set! injection.language "toml"))
            ((inline) @injection.content
             (#set! injection.language "markdown_inline")
             (#set! injection.overlay))
        "#,
        server: None,
    },
    Language {
        // Never a file of its own: only embedded in Markdown's blocks.
        name: "markdown_inline",
        aliases: &[],
        extensions: &[],
        file_names: &[],
        comments: None,
        grammar: Grammar::BuiltIn(|| tree_sitter_md::INLINE_LANGUAGE.into()),
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
        injections: "",
        server: None,
    },
];

/// The usual servers of languages that come as packs: a pack says nothing
/// about servers (in a Zed extension, code of its own starts them).
const PACK_SERVERS: &[(&str, Server)] = &[
    (
        "java",
        Server {
            program: "jdtls",
            args: &[],
            language_id: "java",
            root_markers: &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
                ".git",
            ],
        },
    ),
    (
        "csharp",
        Server {
            program: "csharp-ls",
            args: &[],
            language_id: "csharp",
            root_markers: &["*.sln", "*.slnx", ".git"],
        },
    ),
    (
        "zig",
        Server {
            program: "zls",
            args: &[],
            language_id: "zig",
            root_markers: &["build.zig", ".git"],
        },
    ),
    (
        "svelte",
        Server {
            program: "svelteserver",
            args: &["--stdio"],
            language_id: "svelte",
            root_markers: &["package.json"],
        },
    ),
    // (These two take more to start: see `crate::web_servers`.)
    (
        "vue",
        Server {
            program: "vue-language-server",
            args: &["--stdio"],
            language_id: "vue",
            root_markers: &["package.json"],
        },
    ),
    (
        "astro",
        Server {
            program: "astro-ls",
            args: &["--stdio"],
            language_id: "astro",
            root_markers: &["package.json"],
        },
    ),
    (
        "swift",
        Server {
            program: "sourcekit-lsp",
            args: &[],
            language_id: "swift",
            root_markers: &[
                "Package.swift",
                "buildServer.json",
                "compile_commands.json",
                ".git",
            ],
        },
    ),
];

/// The usual server of the language `name`, which comes as a pack.
pub(crate) fn pack_server(name: &str) -> Option<Server> {
    let (_, server) = PACK_SERVERS.iter().find(|(of, _)| *of == name)?;
    Some(*server)
}

impl Language {
    /// This language's server started with `command`, a program and its
    /// arguments, as the settings have it; `None` if that is empty: no
    /// server. (Kept as long as lighted runs: for a changed setting.)
    pub(crate) fn server_run_with(&self, command: &[String]) -> Option<Server> {
        let (program, args) = command.split_first()?;
        let leak = |text: &String| &*String::leak(text.clone());
        Some(Server {
            program: leak(program),
            args: Vec::leak(args.iter().map(leak).collect()),
            language_id: match (&self.server, self.name) {
                (Some(server), _) => server.language_id,
                (None, "bash") => "shellscript",
                (None, name) => name,
            },
            root_markers: self.server.as_ref().map_or(&[".git"], |s| s.root_markers),
        })
    }
}

/// A file name of the language a Markdown code block names after its
/// opening fence (`rust`, `py`, `sh` …): a language's name or one of its
/// extensions.
pub(crate) fn path_for_tag(tag: &str) -> Option<String> {
    let language = for_tag(tag)?;
    match (language.extensions.first(), language.file_names.first()) {
        (Some(extension), _) => Some(format!("code.{extension}")),
        (None, Some(name)) => Some(name.to_string()),
        (None, None) => None,
    }
}

/// The language a tag names — what follows a Markdown code block's
/// opening fence, or what an injection query says: a language's name, one
/// of its extensions, or a common other name for it.
pub(crate) fn for_tag(tag: &str) -> Option<&'static Language> {
    let tag = tag.trim().to_lowercase();
    let tag = tag.as_str();
    language_pack::languages()
        .chain(LANGUAGES)
        .find(|l| l.name == tag || l.aliases.contains(&tag) || l.extensions.contains(&tag))
}

/// The language of the file at `path`, judged by its name alone.
pub(crate) fn for_path(path: &str) -> Option<&'static Language> {
    let name = Path::new(path).file_name()?.to_str()?;
    if let Some(language) = by_suffix(name, language_pack::languages()) {
        return Some(language);
    }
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

/// The one of `packs` whose suffix fits the file `name` best: the longest
/// (`.gradle.kts` before `.kts`). As in Zed, a suffix is also a whole name.
fn by_suffix<'a>(name: &str, packs: impl Iterator<Item = &'a Language>) -> Option<&'a Language> {
    let name = name.to_lowercase();
    let fits = |suffix: &str| {
        name.strip_suffix(suffix)
            .is_some_and(|before| before.is_empty() || before.ends_with('.'))
    };
    let mut best: Option<(usize, &Language)> = None;
    for language in packs {
        let longest = language
            .extensions
            .iter()
            .filter(|s| fits(s))
            .map(|s| s.len());
        if let Some(len) = longest.max()
            && best.is_none_or(|(before, _)| len > before)
        {
            best = Some((len, language));
        }
    }
    best.map(|(_, language)| language)
}

/// How to install a language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Install {
    /// A command to run in a terminal.
    Run(&'static str),
    /// Where it comes from, in words.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    From(&'static str),
}

/// How to install the language server `program`.
pub(crate) fn install_hint(program: &str) -> Option<Install> {
    Some(match program {
        "rust-analyzer" => Install::Run("rustup component add rust-analyzer"),
        "pyright-langserver" => Install::Run("npm install -g pyright"),
        // (TypeScript 7 no longer has what these three load of it.)
        "typescript-language-server" => {
            Install::Run("npm install -g typescript-language-server typescript@6")
        }
        "vue-language-server" => Install::Run(
            "npm install -g @vue/language-server typescript-language-server typescript@6",
        ),
        "astro-ls" => Install::Run("npm install -g @astrojs/language-server typescript@6"),
        "gopls" => Install::Run("go install golang.org/x/tools/gopls@latest"),
        #[cfg(target_os = "macos")]
        "clangd" => Install::Run("xcode-select --install"),
        #[cfg(not(target_os = "macos"))]
        "clangd" => Install::From("the distribution's clangd package"),
        #[cfg(target_os = "macos")]
        "jdtls" => Install::Run("brew install jdtls"),
        #[cfg(not(target_os = "macos"))]
        "jdtls" => Install::From("Eclipse JDT Language Server"),
        "csharp-ls" => Install::Run("dotnet tool install --global csharp-ls"),
        "zls" => Install::From("the release for your Zig (github.com/zigtools/zls)"),
        #[cfg(target_os = "macos")]
        "sourcekit-lsp" => Install::Run("xcode-select --install"),
        #[cfg(not(target_os = "macos"))]
        "sourcekit-lsp" => Install::From("the Swift toolchain (swift.org)"),
        "svelteserver" => Install::Run("npm install -g svelte-language-server"),
        _ => return None,
    })
}

/// What the status bar says when the server `program` for files in
/// `language` cannot be started, short so that it fits, and the command
/// a click on it copies.
pub(crate) fn missing_server(language: &str, program: &str) -> (String, Option<&'static str>) {
    let name = display_name(language);
    match install_hint(program) {
        Some(Install::Run(command)) => (
            format!("{name} needs {program}: {command} (click to copy)"),
            Some(command),
        ),
        Some(Install::From(source)) => (format!("{name} needs {program}: install {source}"), None),
        None => (
            format!("{name} needs {program}, which is not installed"),
            None,
        ),
    }
}

/// What the status bar says when `language`'s server `program` is
/// installed and did not start, and `why` ("exited at start: …").
pub(crate) fn failed_server(language: &str, program: &str, why: &str) -> String {
    format!("{}: {program} {why}", display_name(language))
}

/// A language's name as people write it.
fn display_name(language: &str) -> String {
    match language {
        "javascript" => "JavaScript".to_string(),
        "typescript" | "tsx" => "TypeScript".to_string(),
        "cpp" => "C++".to_string(),
        "c" => "C".to_string(),
        "csharp" => "C#".to_string(),
        _ => {
            let mut chars = language.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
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
    fn a_packs_longest_suffix_wins_and_a_suffix_is_also_a_name() {
        let pack = |name, extensions| Language {
            name,
            aliases: &[],
            extensions,
            file_names: &[],
            comments: None,
            grammar: Grammar::BuiltIn(|| tree_sitter_json::LANGUAGE.into()),
            highlights: &[],
            injections: "",
            server: None,
        };
        let packs = [
            pack("kotlin", &["kts"]),
            pack("gradle", &["gradle.kts", "dockerfile"]),
        ];
        let name = |file| by_suffix(file, packs.iter()).map(|l| l.name);
        assert_eq!(name("a.kts"), Some("kotlin"));
        assert_eq!(name("build.gradle.kts"), Some("gradle"));
        assert_eq!(name("Dockerfile"), Some("gradle"));
        assert_eq!(name("mydockerfile"), None);
        assert_eq!(name("a.KTS"), Some("kotlin"));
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

    #[test]
    fn a_missing_server_says_how_to_install_it() {
        assert_eq!(
            missing_server("python", "pyright-langserver"),
            (
                "Python needs pyright-langserver: npm install -g pyright (click to copy)"
                    .to_string(),
                Some("npm install -g pyright")
            )
        );
        assert!(
            missing_server("tsx", "typescript-language-server")
                .0
                .starts_with("TypeScript needs")
        );
        assert_eq!(
            missing_server("cpp", "unknown-server"),
            (
                "C++ needs unknown-server, which is not installed".to_string(),
                None
            )
        );
        // Every server lighted knows has a hint.
        let built_in = LANGUAGES.iter().filter_map(|l| l.server.as_ref());
        for server in built_in.chain(PACK_SERVERS.iter().map(|(_, server)| server)) {
            assert!(install_hint(server.program).is_some(), "{}", server.program);
        }
    }
}
