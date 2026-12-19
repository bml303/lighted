//! Language packs: languages lighted reads from a folder at startup,
//! beside those compiled in (`language::LANGUAGES`).
//!
//! A pack is laid out as an installed Zed language extension is:
//!
//! ```text
//! ~/.config/lighted/languages/<pack>/
//!   grammars/<grammar>.wasm        the tree-sitter grammar
//!   languages/<language>/
//!     config.toml                  name, grammar, path_suffixes, comments
//!     highlights.scm               what is colored how
//!     injections.scm               the parts in other languages (optional)
//! ```
//!
//! It is data only: no code of the pack's runs but its grammar, which is
//! WASM and so can do nothing except parse. A grammar is compiled (by
//! wasmtime) when the first file needs it, then shared; each parser that
//! uses it has a `WasmStore` of its own, which `set_language` sees to.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

use toml_edit::{DocumentMut, Item};
use tree_sitter::{Parser, WasmStore, wasmtime};

use crate::language::{self, Grammar, Language};

/// The languages of the packs, as `load` last read them.
static PACKS: RwLock<Vec<&'static Language>> = RwLock::new(Vec::new());

/// What went wrong with packs and is still to be said in the status bar.
static PROBLEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A grammar in a `.wasm` file, compiled when it is first asked for.
pub(crate) struct WasmGrammar {
    /// As the grammar calls itself: its function is `tree_sitter_<name>`.
    name: String,
    path: PathBuf,
    /// `None` in it: it could not be loaded, and is not tried again.
    loaded: OnceLock<Option<tree_sitter::Language>>,
}

impl WasmGrammar {
    /// The grammar; `None` if it cannot be loaded, which is reported the
    /// first time.
    pub(crate) fn get(&self) -> Option<tree_sitter::Language> {
        self.loaded
            .get_or_init(|| {
                self.load()
                    .map_err(|why| report(format!("Grammar {}: {why}", self.path.display())))
                    .ok()
            })
            .clone()
    }

    fn load(&self) -> Result<tree_sitter::Language, String> {
        let bytes = std::fs::read(&self.path).map_err(|err| err.to_string())?;
        let mut store = WasmStore::new(engine()).map_err(|err| err.to_string())?;
        let grammar = store
            .load_language(&self.name, &bytes)
            .map_err(|err| err.to_string())?;
        let known = tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION;
        let version = grammar.abi_version();
        if !known.contains(&version) {
            return Err(format!(
                "made for another tree-sitter (ABI {version}, not {} to {})",
                known.start(),
                known.end()
            ));
        }
        Ok(grammar)
    }
}

/// What compiles and runs the grammars: one for all of them.
fn engine() -> &'static wasmtime::Engine {
    static ENGINE: OnceLock<wasmtime::Engine> = OnceLock::new();
    ENGINE.get_or_init(wasmtime::Engine::default)
}

/// Have `parser` parse `grammar`, compiled in or from a pack. Whether it
/// can.
pub(crate) fn set_language(parser: &mut Parser, grammar: &tree_sitter::Language) -> bool {
    if grammar.is_wasm() {
        let store = match parser.take_wasm_store() {
            Some(store) => store,
            None => match WasmStore::new(engine()) {
                Ok(store) => store,
                Err(err) => {
                    report(format!("Language packs: {err}"));
                    return false;
                }
            },
        };
        if parser.set_wasm_store(store).is_err() {
            return false;
        }
    }
    parser.set_language(grammar).is_ok()
}

/// Where the packs are: a folder in the config folder.
pub(crate) fn packs_dir() -> Option<PathBuf> {
    Some(crate::app::keymap::config_dir()?.join("languages"))
}

/// Read the packs in the config folder: before any file is opened, and
/// again when one was added. What was read before is kept as long as
/// lighted runs (highlighters may have it), so not for every little thing.
pub(crate) fn load() {
    let Some(dir) = packs_dir() else {
        return;
    };
    let (languages, problems) = read_packs(&dir);
    problems.into_iter().for_each(report);
    let leaked = languages.into_iter().map(|l| &*Box::leak(Box::new(l)));
    let leaked = leaked.collect();
    if let Ok(mut packs) = PACKS.write() {
        *packs = leaked;
    }
}

/// The languages of the packs that are loaded.
pub(crate) fn languages() -> impl Iterator<Item = &'static Language> {
    let packs = PACKS.read().map(|packs| packs.clone());
    packs.unwrap_or_default().into_iter()
}

/// Say `problem` on standard error, and in the status bar when there is
/// one (`take_problems`): what finds it may be far from the window.
pub(crate) fn report(problem: String) {
    eprintln!("lighted: {problem}");
    if let Ok(mut problems) = PROBLEMS.lock() {
        problems.push(problem);
    }
}

/// What was reported since this was last asked, as one line.
pub(crate) fn take_problems() -> Option<String> {
    let problems = std::mem::take(&mut *PROBLEMS.lock().ok()?);
    (!problems.is_empty()).then(|| problems.join("; "))
}

/// The languages of the pack in the folder `pack`, by the names of their
/// folders, or what is wrong with it.
pub(crate) fn check(pack: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for folder in folders(&pack.join("languages")) {
        let id = folder.file_name().unwrap_or_default().to_string_lossy();
        let id = id.to_lowercase();
        read_language(pack, &folder, &id).map_err(|why| format!("{id}: {why}"))?;
        names.push(id);
    }
    if names.is_empty() {
        return Err("no languages in it".to_string());
    }
    Ok(names)
}

/// The folders in `dir`, by name; none if it is not there.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders
}

/// The languages of the packs in `dir`, and what is wrong with those left
/// out. Of two packs with the same language, the first by name counts.
pub(crate) fn read_packs(dir: &Path) -> (Vec<Language>, Vec<String>) {
    let mut languages: Vec<Language> = Vec::new();
    let mut problems = Vec::new();
    for pack in folders(dir) {
        let name = pack.file_name().unwrap_or_default().to_string_lossy();
        let found = folders(&pack.join("languages"));
        if found.is_empty() {
            problems.push(format!("Language pack {name}: no languages in it"));
        }
        for folder in found {
            let id = folder.file_name().unwrap_or_default().to_string_lossy();
            let id = id.to_lowercase();
            match read_language(&pack, &folder, &id) {
                Ok(_) if languages.iter().any(|l| l.name == id) => {
                    problems.push(format!("Language pack {name}: another pack has {id} too"));
                }
                Ok(language) => languages.push(language),
                Err(why) => problems.push(format!("Language pack {name}: {id}: {why}")),
            }
        }
    }
    (languages, problems)
}

/// The language called `id`, described in `folder` of `pack`. What the
/// pack does not say of a language lighted knows is as built in.
fn read_language(pack: &Path, folder: &Path, id: &str) -> Result<Language, String> {
    let config = std::fs::read_to_string(folder.join("config.toml"))
        .map_err(|err| format!("config.toml: {err}"))?;
    let config: DocumentMut = config
        .parse()
        .map_err(|_| "config.toml is not valid TOML".to_string())?;
    let built_in = language::LANGUAGES.iter().find(|l| l.name == id);

    let grammar = config
        .get("grammar")
        .and_then(Item::as_str)
        .ok_or("config.toml names no grammar")?;
    // (It becomes a file's name, and a function's.)
    if !grammar
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
    {
        return Err(format!("\"{grammar}\" is no grammar's name"));
    }
    let file = pack.join("grammars").join(format!("{grammar}.wasm"));
    let grammar = match built_in {
        _ if file.is_file() => Grammar::Pack(Box::leak(Box::new(WasmGrammar {
            name: grammar.to_string(),
            path: file,
            loaded: OnceLock::new(),
        }))),
        Some(Language {
            grammar: Grammar::BuiltIn(grammar),
            ..
        }) => Grammar::BuiltIn(*grammar),
        _ => return Err(format!("grammars/{grammar}.wasm is missing")),
    };

    // A suffix is an extension, or a whole file name ("Dockerfile").
    let suffixes = strings(config.get("path_suffixes"));
    let extensions = suffixes.iter().map(|s| leak(s.to_lowercase())).collect();
    let aliases = ["name", "code_fence_block_name"]
        .iter()
        .filter_map(|key| config.get(key)?.as_str())
        .map(|name| leak(name.to_lowercase()))
        .collect();
    let query = |name: &str| std::fs::read_to_string(folder.join(name)).ok();

    Ok(Language {
        name: leak(id.to_string()),
        aliases: Vec::leak(aliases),
        extensions: Vec::leak(extensions),
        file_names: &[],
        comments: comments(&config).or(built_in.and_then(|l| l.comments)),
        grammar,
        highlights: match query("highlights.scm") {
            Some(query) => Vec::leak(vec![leak(query)]),
            None => built_in.map_or(&[], |l| l.highlights),
        },
        injections: match query("injections.scm") {
            Some(query) => leak(query),
            None => built_in.map_or("", |l| l.injections),
        },
        server: match built_in {
            Some(language) => language.server,
            None => language::pack_server(id),
        },
    })
}

/// For text that is kept as long as lighted runs, as the packs are.
fn leak(text: String) -> &'static str {
    String::leak(text)
}

/// The strings of a TOML array.
fn strings(item: Option<&Item>) -> Vec<String> {
    let values = item.and_then(Item::as_array).into_iter().flatten();
    values
        .filter_map(|value| Some(value.as_str()?.to_string()))
        .collect()
}

/// How a line is commented out: with the first of `line_comments`, else
/// with `block_comment`, `["<!-- ", " -->"]` or `{ start = …, end = … }`.
fn comments(config: &DocumentMut) -> Option<(&'static str, &'static str)> {
    let mark = |text: &str| leak(text.trim().to_string());
    if let Some(line) = strings(config.get("line_comments")).first() {
        return Some((mark(line), ""));
    }
    let block = config.get("block_comment")?;
    let (open, close) = match strings(Some(block)).as_slice() {
        [open, close] => (mark(open), mark(close)),
        _ => (
            mark(block.get("start")?.as_str()?),
            mark(block.get("end")?.as_str()?),
        ),
    };
    Some((open, close))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The languages of the pack the tests have (`tests/packs`).
    pub(crate) fn test_pack() -> Vec<Language> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packs");
        let (languages, problems) = read_packs(&dir);
        assert_eq!(problems, Vec::<String>::new());
        languages
    }

    /// A folder of packs made of `files`, gone when dropped.
    struct Packs(PathBuf);

    impl Packs {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let dir = std::env::temp_dir().join(format!("lighted-{name}-{}", std::process::id()));
            for (path, text) in files {
                let path = dir.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            Self(dir)
        }
    }

    impl Drop for Packs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_pack_is_read_as_zed_lays_it_out() {
        let languages = test_pack();
        let [svelte] = languages.as_slice() else {
            panic!("{} languages", languages.len());
        };
        assert_eq!(svelte.name, "svelte");
        assert_eq!(svelte.extensions, ["svelte"]);
        assert_eq!(svelte.comments, Some(("<!--", "-->")));
        let grammar = svelte.grammar.get().expect("the grammar loads");
        let mut parser = Parser::new();
        assert!(set_language(&mut parser, &grammar));
        let tree = parser.parse("<p>hi</p>", None).unwrap();
        assert!(!tree.root_node().has_error());
        // To a built-in language and back, as embedded ones alternate.
        let json = language::for_tag("json").unwrap().grammar.get().unwrap();
        for (grammar, text) in [(&json, "[1]"), (&grammar, "<b/>"), (&json, "{}")] {
            assert!(set_language(&mut parser, grammar));
            assert!(!parser.parse(text, None).unwrap().root_node().has_error());
        }
    }

    /// Every language of the packs lighted offers loads and has queries
    /// that fit its grammar. For the packs scripts/build-language-packs.sh
    /// built, before they are published:
    /// `LIGHTED_PACKS_BUILT=OUT cargo test the_packs_offered -- --ignored`
    #[test]
    #[ignore]
    fn the_packs_offered_work() {
        let built = std::env::var("LIGHTED_PACKS_BUILT").expect("LIGHTED_PACKS_BUILT");
        let built = Path::new(&built);
        let index = std::fs::read(built.join("index.json")).unwrap();
        let packs = Packs::new("packs-offered", &[]);
        let offers = crate::pack_source::parse_index(&index).unwrap();
        for offer in &offers {
            let archive = std::fs::read(built.join(&offer.file)).unwrap();
            crate::pack_source::install(&packs.0, offer, &archive).unwrap();
        }
        let (languages, mut problems) = read_packs(&packs.0);
        assert!(languages.len() >= offers.len());
        for language in &languages {
            let Some(grammar) = language.grammar.get() else {
                continue; // reported
            };
            let mut parser = Parser::new();
            assert!(set_language(&mut parser, &grammar), "{}", language.name);
            assert!(parser.parse("x", None).is_some(), "{}", language.name);
            let highlights = language.highlights.concat();
            assert!(!highlights.is_empty(), "{}: no colors", language.name);
            for query in [highlights.as_str(), language.injections] {
                if let Err(err) = tree_sitter::Query::new(&grammar, query) {
                    problems.push(format!("{}: {err}", language.name));
                }
            }
        }
        problems.extend(take_problems());
        assert_eq!(problems, Vec::<String>::new());
    }

    #[test]
    fn comment_marks_are_read_in_each_of_zeds_forms() {
        let marks = |toml: &str| comments(&toml.parse().unwrap());
        assert_eq!(
            marks("line_comments = [\"// \", \"/// \"]\nblock_comment = [\"/*\", \"*/\"]"),
            Some(("//", ""))
        );
        assert_eq!(
            marks(
                "block_comment = { start = \"/* \", prefix = \"\", end = \" */\", tab_size = 2 }"
            ),
            Some(("/*", "*/"))
        );
        assert_eq!(marks("name = \"X\""), None);
    }

    #[test]
    fn what_is_wrong_with_a_pack_is_said_and_the_others_are_read() {
        let packs = Packs::new(
            "packs-wrong",
            &[
                ("a/languages/nogrammar/config.toml", "grammar = \"nope\""),
                ("a/languages/nottoml/config.toml", "grammar = "),
                ("a/languages/path/config.toml", "grammar = \"../x\""),
                ("b/extension.toml", ""),
                // Built in: a pack can bring just what it changes.
                (
                    "c/languages/json/config.toml",
                    "grammar = \"json\"\npath_suffixes = [\"json\", \"Jsonfile\"]",
                ),
                ("d/languages/json/config.toml", "grammar = \"json\""),
            ],
        );
        let (languages, problems) = read_packs(&packs.0);
        assert_eq!(
            problems,
            [
                "Language pack a: nogrammar: grammars/nope.wasm is missing",
                "Language pack a: nottoml: config.toml is not valid TOML",
                "Language pack a: path: \"../x\" is no grammar's name",
                "Language pack b: no languages in it",
                "Language pack d: another pack has json too",
            ]
        );
        let names: Vec<_> = languages.iter().map(|l| l.name).collect();
        assert_eq!(names, ["json"]);
        assert!(!languages[0].highlights.concat().is_empty());
        assert!(languages[0].grammar.get().is_some());
    }

    #[test]
    fn no_packs_is_no_problem() {
        let (languages, problems) = read_packs(Path::new("/nowhere/at/all"));
        assert!(languages.is_empty() && problems.is_empty());
    }

    #[test]
    fn a_grammar_that_is_none_is_refused() {
        let packs = Packs::new(
            "packs-broken",
            &[
                ("a/grammars/x.wasm", "not a grammar"),
                ("a/languages/x/config.toml", "grammar = \"x\""),
            ],
        );
        let (languages, _) = read_packs(&packs.0);
        let Grammar::Pack(grammar) = &languages[0].grammar else {
            panic!("not the pack's grammar");
        };
        // (Not by `get`, which reports it: an app in another test, running
        // at the same time, would say so in its status bar.)
        assert!(grammar.load().is_err());
    }
}
