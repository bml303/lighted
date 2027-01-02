//! Settings: `lighted/settings.toml` in the user's config directory, next
//! to the keymap, with optional project overrides in
//! `<opened folder>/.lighted/settings.toml`. The user edits these files;
//! saving applies them. The app writes the zoom and word wrap to the
//! global file. (Before 0.7.6 the file was `settings.json`: it is moved
//! over once, see `migrate_json_settings`.)

use std::path::PathBuf;

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use toml_edit::{Document, DocumentMut, Item, TableLike, Value};

use crate::app::Application;
use crate::app::keymap::config_dir;
use crate::lsp;
use crate::theme::Theme;
use crate::view::layout::{DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE};

/// Everything that can be set. A setting left out of the file (or
/// commented out) has its default.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    /// A Zed theme: part of its file name, or the path of a theme file.
    /// `None`: the first installed one, or the built-in colors.
    pub(crate) theme: Option<String>,
    /// The font of documents and the terminal. `None`: the system's
    /// monospace font.
    pub(crate) font_family: Option<String>,
    /// Set text with the font's ligatures (`->` as an arrow).
    pub(crate) font_ligatures: bool,
    pub(crate) font_size: f32,
    /// Spaces per indentation level (in documents not indented with tabs).
    pub(crate) indent_width: usize,
    pub(crate) word_wrap: bool,
    pub(crate) zoom: f32,
    /// How long the mouse rests on a name before the hover popup is asked
    /// for, in milliseconds.
    pub(crate) hover_delay_ms: u64,
    /// The program the terminal runs. `None`: the user's login shell.
    pub(crate) terminal_shell: Option<String>,
    /// The terminal's font. `None`: the documents'.
    pub(crate) terminal_font_family: Option<String>,
    /// The terminal's font size, in percent of the documents'.
    pub(crate) terminal_font_size: f32,
    /// Text selected in the terminal goes to the clipboard at once.
    pub(crate) terminal_copy_on_select: bool,
    /// Have the language server lay the document out before it is saved.
    pub(crate) format_on_save: bool,
    /// Quit or leave a folder without being asked about unsaved changes:
    /// they are kept, and back when the folder is opened again.
    pub(crate) hot_exit: bool,
    /// Show what the language server adds to the text for the reader:
    /// the types of variables, the names of parameters.
    pub(crate) inlay_hints: bool,
    /// Keep the lines the top of a pane is inside of in sight.
    pub(crate) sticky_scroll: bool,
    /// A thin line at each level of indentation.
    pub(crate) indent_guides: bool,
    /// An overview of the document at each pane's right edge.
    pub(crate) minimap: bool,
    /// lighted's own title bar, with the menus in it, in place of the
    /// system's. Read when the window opens.
    pub(crate) custom_title_bar: bool,
    /// The language servers to run in place of the usual ones, by
    /// language: the program and its arguments, or nothing for none.
    pub(crate) servers: BTreeMap<&'static str, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: None,
            font_family: None,
            font_ligatures: false,
            font_size: DEFAULT_FONT_SIZE,
            indent_width: 4,
            word_wrap: true,
            zoom: 1.0,
            hover_delay_ms: 500,
            terminal_shell: None,
            terminal_font_family: None,
            terminal_font_size: 100.0,
            terminal_copy_on_select: true,
            format_on_save: false,
            hot_exit: true,
            inlay_hints: true,
            sticky_scroll: true,
            indent_guides: true,
            minimap: true,
            // On every system: on a Mac it keeps the system's buttons; on
            // Windows apps draw their own (the menus in it, as VS Code has);
            // on Linux, GNOME leaves title bars to the apps, and elsewhere
            // `false` brings the desktop's back.
            custom_title_bar: true,
            servers: BTreeMap::new(),
        }
    }
}

/// A setting, as the file describes it: its name, what it does (the
/// comment above it), and for one that is not set by default, an example
/// to put in (commented out).
struct About {
    key: &'static str,
    what: &'static str,
    example: Option<&'static str>,
    /// What a value must be, for the message about one that is not.
    expects: &'static str,
}

/// Every setting, in the order the file lists them.
const ABOUT: &[About] = &[
    About {
        key: "theme",
        what: "A Zed theme: the name of one of its variants (\"Ayu Light\"), part \
               of its file's name (that file's first variant), or the path of a \
               theme file. Theme files are looked for in the folder themes next \
               to this file, and in Zed's extensions. \
               Default: lighted's built-in colors.",
        example: Some("\"ayu light\""),
        expects: "a theme's name in quotes",
    },
    About {
        key: "font_family",
        what: "The font of documents and the terminal, by the name of an installed font. \
               Default: Fira Code, which comes with lighted.",
        example: Some("\"JetBrains Mono\""),
        expects: "a font's name in quotes",
    },
    About {
        key: "font_size",
        what: "The documents' font size in pixels, 8 to 40 (before zooming).",
        example: None,
        expects: "a number from 8 to 40",
    },
    About {
        key: "font_ligatures",
        what: "Set text with the font's ligatures: -> as an arrow, != as a sign.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "zoom",
        what: "How large the whole window is drawn, in percent, 50 to 300. \
               Zooming in the app (Ctrl+=, Ctrl+-, Ctrl+0) writes it here.",
        example: None,
        expects: "a percentage from 50 to 300",
    },
    About {
        key: "indent_width",
        what: "Spaces per indentation level, 1 to 16, \
               in documents not indented with tabs.",
        example: None,
        expects: "a whole number from 1 to 16",
    },
    About {
        key: "word_wrap",
        what: "Long lines continue on the next row. \
               Toggling word wrap in the app writes it here.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "sticky_scroll",
        what: "Keep the lines the top of a pane is inside of in sight: \
               the function, the impl block.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "indent_guides",
        what: "Draw a thin line at each level of indentation, brighter for \
               the block the cursor is in.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "minimap",
        what: "Show the whole document, small, at the right edge of each pane \
               wide enough for it; a click or a drag there scrolls.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "inlay_hints",
        what: "Show what the language server adds to the text for the reader: \
               the types of variables, the names of parameters.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "format_on_save",
        what: "Have the language server (for JSON, YAML and TOML, lighted itself) format a document before it is saved.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "hot_exit",
        what: "Quit or open another folder without being asked about unsaved changes: \
               they are kept, and back when the folder is opened again.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "hover_delay_ms",
        what: "How long the mouse rests on a name before the hover popup appears, \
               in milliseconds, 0 to 10000.",
        example: None,
        expects: "a whole number from 0 to 10000",
    },
    About {
        key: "terminal_shell",
        what: "The program the terminal runs. Default: your login shell.",
        example: Some("\"/usr/bin/fish\""),
        expects: "a program in quotes",
    },
    About {
        key: "terminal_font_family",
        what: "The terminal's font, by name. Default: the documents' font. \
               (A prompt's Nerd Font icons come with the app, whatever the font.)",
        example: Some("\"JetBrains Mono\""),
        expects: "a font's name in quotes",
    },
    About {
        key: "terminal_font_size",
        what: "The terminal's font size in percent of the documents', 50 to 200: \
               80 is smaller, 120 larger.",
        example: None,
        expects: "a percentage from 50 to 200",
    },
    About {
        key: "terminal_copy_on_select",
        what: "Text selected in the terminal is copied to the clipboard at once, \
               without Ctrl+Shift+C.",
        example: None,
        expects: "true or false",
    },
    About {
        key: "custom_title_bar",
        what: "A title bar of lighted's own, with the menus in it, \
               in place of the system's; false brings the system's \
               back. Read when lighted starts. (On a Mac the window \
               keeps its own buttons, and the menus are in the window \
               next to them.)",
        example: None,
        expects: "true or false",
    },
    About {
        key: SERVERS,
        what: "The language server for a language, in place of the usual one: \
               the program and its arguments; [] for none. Several can go in \
               a table [servers] at the end of this file, one a line.",
        example: Some("[\"jdtls\"]"),
        expects: "a table of languages",
    },
];

/// The one setting that is a table: each language in it is a setting.
const SERVERS: &str = "servers";

/// Project files may only override editor behavior that cannot run a
/// program. Leave terminal shells and language server commands global.
const PROJECT_KEYS: &[&str] = &[
    "indent_width",
    "format_on_save",
    "inlay_hints",
    "sticky_scroll",
    "indent_guides",
    "minimap",
];

/// What the file starts with.
const HEADER: &str = "\
# lighted's settings. Saving this file applies them.
# A line starting with # is a comment: a setting commented out (or left
# out) has its default. Remove the # in front of one to set it.
";

impl Settings {
    /// The value of setting `key` as the file writes it; `None` for one
    /// that is not set.
    fn value(&self, key: &str) -> Option<Value> {
        let round = |x: f32| (x as f64 * 100.0).round() / 100.0;
        Some(match key {
            "theme" => self.theme.as_deref()?.into(),
            "font_family" => self.font_family.as_deref()?.into(),
            "font_ligatures" => self.font_ligatures.into(),
            "font_size" => round(self.font_size).into(),
            "indent_width" => (self.indent_width as i64).into(),
            "word_wrap" => self.word_wrap.into(),
            // (Percentages are whole numbers.)
            "zoom" => ((self.zoom * 100.0).round() as i64).into(),
            "hover_delay_ms" => (self.hover_delay_ms as i64).into(),
            "terminal_shell" => self.terminal_shell.as_deref()?.into(),
            "terminal_font_family" => self.terminal_font_family.as_deref()?.into(),
            "terminal_font_size" => (self.terminal_font_size.round() as i64).into(),
            "terminal_copy_on_select" => self.terminal_copy_on_select.into(),
            "format_on_save" => self.format_on_save.into(),
            "hot_exit" => self.hot_exit.into(),
            "inlay_hints" => self.inlay_hints.into(),
            "sticky_scroll" => self.sticky_scroll.into(),
            "indent_guides" => self.indent_guides.into(),
            "minimap" => self.minimap.into(),
            "custom_title_bar" => self.custom_title_bar.into(),
            _ => return None,
        })
    }
}

/// The file, or the one `$LIGHTED_SETTINGS` names instead.
fn settings_path() -> Option<PathBuf> {
    if let Some(path) = crate::platform::var_os("LIGHTED_SETTINGS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("settings.toml"))
}

/// Settings for the folder the user opened, which is lighted's project
/// boundary. `LIGHTED_SETTINGS` only redirects the global file.
fn project_settings_path(root: &std::path::Path) -> PathBuf {
    root.join(".lighted").join("settings.toml")
}

/// Something wrong with the settings file: what, where (bytes of the
/// text), and whether it keeps a setting from applying (an error) or is
/// only left out (a warning: an unknown setting, maybe one of a newer
/// lighted).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Problem {
    pub(crate) at: Range<usize>,
    pub(crate) message: String,
    pub(crate) error: bool,
}

/// The settings a text holds, what is wrong with it, and where in the
/// text each setting's value is.
pub(crate) struct Checked {
    pub(crate) settings: Settings,
    pub(crate) problems: Vec<Problem>,
    pub(crate) values: HashMap<String, Range<usize>>,
    /// The text is not TOML at all: `settings` are the defaults, for
    /// want of anything read.
    pub(crate) unreadable: bool,
}

/// The setting whose name is closest to `key`, if one is close enough to
/// be what was meant (a letter or two off).
fn meant(key: &str) -> Option<&'static str> {
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, &cb) in b.iter().enumerate() {
                let above = row[j + 1];
                row[j + 1] = (diagonal + usize::from(ca != cb))
                    .min(above + 1)
                    .min(row[j] + 1);
                diagonal = above;
            }
        }
        row[b.len()]
    };
    ABOUT
        .iter()
        .map(|about| (distance(key, about.key), about.key))
        .filter(|&(d, _)| d <= 2)
        .min()
        .map(|(_, key)| key)
}

/// Check `text`: the settings it holds (a setting with a problem keeps its
/// default), and what is wrong with it. An empty file is fine: all
/// defaults.
pub(crate) fn check(text: &str) -> Checked {
    check_with(text, Settings::default(), false)
}

/// Check project settings over the global settings. Missing values
/// inherit from `base`; keys that are not in `PROJECT_KEYS` are reported
/// and ignored.
fn check_project(text: &str, base: &Settings) -> Checked {
    check_with(text, base.clone(), true)
}

fn check_with(text: &str, base: Settings, project: bool) -> Checked {
    let mut checked = Checked {
        settings: base,
        problems: Vec::new(),
        values: HashMap::new(),
        unreadable: false,
    };
    let document = match Document::parse(text) {
        Ok(document) => document,
        Err(err) => {
            let at = err.span().unwrap_or(0..0);
            // (The parser's message can span lines.)
            let message = err
                .message()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            checked.problems.push(Problem {
                at,
                message: format!("not valid TOML: {message}"),
                error: true,
            });
            checked.unreadable = true;
            return checked;
        }
    };
    let settings = &mut checked.settings;
    for (key, item) in document.iter() {
        let key_at = document.key(key).and_then(|k| k.span()).unwrap_or(0..0);
        if project && !PROJECT_KEYS.contains(&key) {
            checked.problems.push(Problem {
                at: key_at,
                message: format!("{key} cannot be set in project settings"),
                error: false,
            });
            continue;
        }
        if key == SERVERS
            && let Some(table) = item.as_table_like()
        {
            check_servers(table, settings, &mut checked.problems);
            continue;
        }
        let Some(value) = item.as_value() else {
            checked.problems.push(Problem {
                at: key_at,
                message: format!("{key}: settings are not in tables"),
                error: true,
            });
            continue;
        };
        let value_at = value.span().unwrap_or(key_at.clone());
        let text = || {
            value
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
        };
        // (A whole number will do where a fraction may be.)
        let number = |min: f64, max: f64| {
            value
                .as_float()
                .or(value.as_integer().map(|n| n as f64))
                .filter(|x| (min..=max).contains(x))
        };
        let ok = match key {
            "theme" => text().map(|name| settings.theme = Some(name)),
            "font_family" => text().map(|name| settings.font_family = Some(name)),
            "font_ligatures" => value.as_bool().map(|on| settings.font_ligatures = on),
            "terminal_shell" => text().map(|shell| settings.terminal_shell = Some(shell)),
            "terminal_font_family" => text().map(|name| settings.terminal_font_family = Some(name)),
            "font_size" => number(MIN_FONT_SIZE as f64, MAX_FONT_SIZE as f64)
                .map(|size| settings.font_size = size as f32),
            "indent_width" => number(1.0, 16.0)
                .filter(|x| x.fract() == 0.0)
                .map(|width| settings.indent_width = width as usize),
            "zoom" => number(50.0, 300.0).map(|percent| settings.zoom = percent as f32 / 100.0),
            "terminal_font_size" => {
                number(50.0, 200.0).map(|percent| settings.terminal_font_size = percent as f32)
            }
            "hover_delay_ms" => number(0.0, 10_000.0)
                .filter(|x| x.fract() == 0.0)
                .map(|delay| settings.hover_delay_ms = delay as u64),
            "word_wrap" => value.as_bool().map(|on| settings.word_wrap = on),
            "format_on_save" => value.as_bool().map(|on| settings.format_on_save = on),
            "hot_exit" => value.as_bool().map(|on| settings.hot_exit = on),
            "inlay_hints" => value.as_bool().map(|on| settings.inlay_hints = on),
            "sticky_scroll" => value.as_bool().map(|on| settings.sticky_scroll = on),
            "indent_guides" => value.as_bool().map(|on| settings.indent_guides = on),
            "minimap" => value.as_bool().map(|on| settings.minimap = on),
            "custom_title_bar" => value.as_bool().map(|on| settings.custom_title_bar = on),
            "terminal_copy_on_select" => value
                .as_bool()
                .map(|on| settings.terminal_copy_on_select = on),
            _ => {
                let message = match meant(key) {
                    Some(meant) => format!("unknown setting \"{key}\" (did you mean {meant}?)"),
                    None => format!("unknown setting \"{key}\""),
                };
                checked.problems.push(Problem {
                    at: key_at,
                    message,
                    error: false,
                });
                continue;
            }
        };
        if ok.is_none() {
            let expects = ABOUT
                .iter()
                .find(|about| about.key == key)
                .map_or("", |about| about.expects);
            let shown = value.clone().decorated("", "").to_string();
            checked.problems.push(Problem {
                at: value_at.clone(),
                message: format!("{key} must be {expects}, not {shown}"),
                error: true,
            });
        }
        checked.values.insert(key.to_string(), value_at);
    }
    checked
}

/// Read `table`, the servers by language, into `settings`.
fn check_servers(table: &dyn TableLike, settings: &mut Settings, problems: &mut Vec<Problem>) {
    for (name, item) in table.iter() {
        let name_at = table.key(name).and_then(|k| k.span()).unwrap_or(0..0);
        let Some(language) = crate::language::for_tag(name) else {
            let message = if ABOUT.iter().any(|about| about.key == name) {
                format!("{name} is in the table [servers]: settings go above it")
            } else {
                format!("servers: no language \"{name}\" (a language pack can add one)")
            };
            problems.push(Problem {
                at: name_at,
                message,
                error: false,
            });
            continue;
        };
        // (A program without arguments will do without the brackets.)
        let words: Option<Vec<String>> = match item.as_value() {
            Some(Value::String(program)) => Some(vec![program.value().clone()]),
            Some(Value::Array(words)) => words
                .iter()
                .map(|word| word.as_str().map(String::from))
                .collect(),
            _ => None,
        };
        match words.filter(|w| w.first().is_none_or(|program| !program.trim().is_empty())) {
            Some(words) => {
                settings.servers.insert(language.name, words);
            }
            None => problems.push(Problem {
                at: item.span().unwrap_or(name_at),
                message: format!(
                    "servers.{name} must be a program and its arguments in quotes, \
                     such as [\"program\", \"--stdio\"]"
                ),
                error: true,
            }),
        }
    }
}

/// The settings `text` holds, plus what is wrong with it, one message per
/// problem (as `check`), with its line.
fn parse(text: &str) -> (Settings, Vec<String>) {
    let checked = check(text);
    let messages = checked
        .problems
        .into_iter()
        .map(|p| format!("{} (line {})", p.message, position(text, p.at.start).0 + 1))
        .collect();
    (checked.settings, messages)
}

/// The settings to have in force once the settings file reads `text`,
/// with `current` in force now, plus what is wrong with it (as `parse`).
/// A file that is not TOML changes nothing: saved with a quote or a
/// bracket missing, in the middle of editing it, it put every setting
/// back to its default (the font, the theme, the zoom), until the next
/// save.
fn settings_after(text: &str, current: &Settings) -> (Settings, Vec<String>) {
    if check(text).unreadable {
        let mut problems = parse(text).1;
        problems.push("nothing changed".to_string());
        return (current.clone(), problems);
    }
    parse(text)
}

/// Where byte `at` of `text` is: its line and its column in UTF-16 code
/// units, as diagnostics count them.
fn position(text: &str, at: usize) -> (usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.matches('\n').count();
    (line, before[line_start..].encode_utf16().count())
}

/// `problems` as diagnostics on `text`, to be shown like a language
/// server's. (A problem at a single place, such as the end of the file,
/// marks one character.)
pub(crate) fn diagnostics(text: &str, problems: &[Problem]) -> Vec<lsp::Diagnostic> {
    problems
        .iter()
        .map(|problem| {
            let (start_line, start_char) = position(text, problem.at.start);
            let (mut end_line, mut end_char) = position(text, problem.at.end);
            if (end_line, end_char) <= (start_line, start_char) {
                (end_line, end_char) = (start_line, start_char + 1);
            }
            lsp::Diagnostic {
                start_line,
                start_char,
                end_line,
                end_char,
                severity: if problem.error { 1 } else { 2 },
                message: problem.message.clone(),
                raw: serde_json::Value::Null,
            }
        })
        .collect()
}

/// A setting's place in the file: its comment, then the line that sets
/// it, or for one that is not set, the example commented out.
fn entry(about: &About, settings: &Settings) -> String {
    let mut text = String::new();
    // The comment, wrapped at 76 columns.
    let mut line = String::from("#");
    for word in about.what.split_whitespace() {
        if line.len() + 1 + word.len() > 76 {
            text.push_str(&line);
            text.push('\n');
            line = String::from("#");
        }
        line.push(' ');
        line.push_str(word);
    }
    text.push_str(&line);
    text.push('\n');
    match (settings.value(about.key), about.example) {
        // (With a language, so that the line is right anywhere in the file.)
        (None, Some(example)) if about.key == SERVERS => {
            text.push_str(&format!("# {SERVERS}.java = {example}\n"));
        }
        (Some(value), _) => text.push_str(&format!("{} = {value}\n", about.key)),
        (None, example) => text.push_str(&format!(
            "# {} = {}\n",
            about.key,
            example.unwrap_or("\"\"")
        )),
    }
    text
}

/// A whole settings file for `settings`, every setting with its comment.
fn template(settings: &Settings) -> String {
    let mut text = String::from(HEADER);
    for about in ABOUT {
        text.push('\n');
        text.push_str(&entry(about, settings));
    }
    text
}

/// A small project file with examples, all commented out so opening it
/// does not override the user's global choices.
fn project_template() -> String {
    let mut text = String::from(
        "# Settings for this opened folder.\n# Uncomment a setting to override your global settings.\n",
    );
    for key in PROJECT_KEYS {
        if let Some(about) = ABOUT.iter().find(|about| about.key == *key) {
            text.push('\n');
            text.push_str(&about.what.replace('\n', " "));
            text.push_str("\n# ");
            match about.example {
                Some(example) => {
                    text.push_str(about.key);
                    text.push_str(" = ");
                    text.push_str(example);
                }
                None => {
                    let value = Settings::default().value(about.key).unwrap();
                    text.push_str(&format!("{} = {value}", about.key));
                }
            }
            text.push('\n');
        }
    }
    text
}

/// Does `text` have setting `key` commented out (`# key = …`, or for the
/// table `# servers.java = …` or `# [servers]`)?
fn commented_out(text: &str, key: &str) -> bool {
    text.lines().any(|line| {
        let Some(line) = line.trim_start().strip_prefix('#') else {
            return false;
        };
        let line = line.trim();
        (key == SERVERS && line == "[servers]")
            || line.strip_prefix(key).is_some_and(|rest| {
                rest.trim_start().starts_with('=')
                    || (key == SERVERS && rest.starts_with('.') && rest.contains('='))
            })
    })
}

/// Where in `text` a setting can be added: at the end, or if it has a
/// table, before that (and the comment above it), since what follows a
/// table's name is in the table.
fn end_of_settings(text: &str) -> usize {
    let Ok(document) = Document::parse(text) else {
        return text.len();
    };
    let tables = document.iter().filter_map(|(_, item)| match item {
        Item::Table(table) if !table.is_dotted() => table.span(),
        Item::ArrayOfTables(tables) => tables.span(),
        _ => None,
    });
    let Some(header) = tables.map(|span| span.start).min() else {
        return text.len();
    };
    let mut at = text[..header].rfind('\n').map_or(0, |i| i + 1);
    while let Some(above) = text[..at].strip_suffix('\n') {
        let line = above.rfind('\n').map_or(0, |i| i + 1);
        if !above[line..].trim_start().starts_with('#') {
            break;
        }
        at = line;
    }
    at
}

/// `text` with the settings it does not mention yet added at its end (or
/// before its first table),
/// with their defaults (or commented out). An empty file becomes the
/// whole template; a file that is no valid TOML is left as it is.
fn with_missing(text: &str) -> String {
    if text.trim().is_empty() {
        return template(&Settings::default());
    }
    let Ok(document) = text.parse::<DocumentMut>() else {
        return text.to_string();
    };
    let (text, tables) = text.split_at(end_of_settings(text));
    let (mut text, before) = (text.to_string(), text.len());
    for about in ABOUT {
        if document.contains_key(about.key) || commented_out(&text, about.key) {
            continue;
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(&entry(about, &Settings::default()));
    }
    if text.len() > before && !tables.is_empty() {
        text.push('\n');
    }
    text + tables
}

/// `text` with the settings `keys` set to their values in `settings`.
/// Only those values change: comments, the order and everything else stay.
/// A setting the file does not have is added at its end. A file that is
/// no valid TOML is left as it is.
fn with_values(text: &str, settings: &Settings, keys: &[&str]) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else {
        return text.to_string();
    };
    for &key in keys {
        let Some(mut value) = settings.value(key) else {
            continue;
        };
        match document.get_mut(key) {
            // (Keeping the spaces around it and a comment after it.)
            Some(Item::Value(old)) => {
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
            _ => document[key] = Item::Value(value),
        }
    }
    document.to_string()
}

/// The settings in the file, problems left for `load_settings` to report.
pub(crate) fn stored_settings() -> Settings {
    let text = settings_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    parse(&text).0
}

/// `json`, a settings file of before 0.7.6, as TOML: each setting that is
/// a string, number or true/false, one per line (JSON writes them the
/// way TOML reads them). The zoom, a factor there, becomes a percentage.
/// `None` for text that is no JSON object.
fn json_to_toml(json: &str) -> Option<String> {
    let serde_json::Value::Object(object) = serde_json::from_str(json).ok()? else {
        return None;
    };
    let mut text = String::new();
    for (key, value) in object {
        if let (Some(zoom), "zoom") = (value.as_f64(), key.as_str()) {
            text.push_str(&format!("zoom = {}\n", (zoom * 100.0).round()));
        } else if value.is_string() || value.is_number() || value.is_boolean() {
            text.push_str(&format!("{key} = {value}\n"));
        }
    }
    Some(text)
}

/// Move `settings.json` (lighted before 0.7.6) to `settings.toml`, once:
/// its settings are written into a new file with every setting's comment,
/// and the old one is kept as `settings.json.old`. What to tell the user,
/// if anything was moved. (Not with `$LIGHTED_SETTINGS`, which names the
/// file to use.)
pub(crate) fn migrate_json_settings() -> Option<String> {
    if crate::platform::var_os("LIGHTED_SETTINGS").is_some_and(|p| !p.is_empty()) {
        return None;
    }
    let dir = config_dir()?;
    let (json, toml) = (dir.join("settings.json"), dir.join("settings.toml"));
    if toml.exists() || !json.exists() {
        return None;
    }
    let old = std::fs::read_to_string(&json).ok()?;
    let settings = json_to_toml(&old)
        .map(|text| parse(&text).0)
        .unwrap_or_default();
    std::fs::write(&toml, template(&settings)).ok()?;
    let _ = std::fs::rename(&json, dir.join("settings.json.old"));
    Some(
        "Settings moved to settings.toml, with a comment on each; \
         the old file is settings.json.old"
            .to_string(),
    )
}

impl Application {
    /// Read the settings file and apply it: at start, and whenever the
    /// file is saved from within the app (then `confirm` says so).
    /// Problems with the file are reported in the status bar.
    pub(crate) fn load_settings(&mut self, confirm: bool) {
        let text = settings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        let (settings, mut problems) = settings_after(&text, &self.settings);
        let (settings, project_problems) = self
            .window_state
            .as_ref()
            .and_then(|state| state.sidebar_root.as_deref())
            .map(|root| {
                let path = project_settings_path(root);
                let project_text = std::fs::read_to_string(path).unwrap_or_default();
                let checked = check_project(&project_text, &settings);
                let problems = checked
                    .problems
                    .into_iter()
                    .map(|p| {
                        format!(
                            "{} (line {})",
                            p.message,
                            position(&project_text, p.at.start).0 + 1
                        )
                    })
                    .collect::<Vec<_>>();
                (checked.settings, problems)
            })
            .unwrap_or((settings, Vec::new()));
        problems.extend(project_problems);
        problems.extend(self.apply_settings(settings));
        if !problems.is_empty() {
            let problem = format!("Settings: {}", problems.join("; "));
            eprintln!("lighted: {problem}");
            self.notify(problem);
        } else if confirm {
            // (The window was opened with or without a title bar of its
            // own: a change shows at the next start.)
            let title_bar = self
                .window_state
                .as_ref()
                .is_some_and(|state| state.title_bar.is_some());
            self.notify(if self.settings.custom_title_bar != title_bar {
                "Settings applied; the title bar changes when lighted starts again".to_string()
            } else {
                "Settings applied".to_string()
            });
        }
    }

    /// Color and shape everything again: the theme, a font or the
    /// languages there are have changed.
    pub(crate) fn restyle(&mut self) {
        if let Some(state) = self.window_state.as_mut() {
            state.restyle(&self.editors);
        }
        // Previews and the terminal are colored elsewhere.
        self.preview_highlighters.clear();
        for editor in &mut self.editors {
            if let Some(preview) = editor.preview.as_mut() {
                preview.seen = None;
            }
        }
    }

    /// Make `new` the settings in force, changing whatever differs from
    /// the current ones. Returns what could not be applied.
    fn apply_settings(&mut self, new: Settings) -> Vec<String> {
        let mut problems = Vec::new();
        let old = std::mem::replace(&mut self.settings, new.clone());
        crate::editor::set_indent_width(new.indent_width);
        if old.servers != new.servers {
            self.set_servers(&new.servers);
        }
        let Some(state) = self.window_state.as_mut() else {
            return problems;
        };
        state.set_ui_scale(new.zoom);
        if new.word_wrap != state.word_wrap {
            state.set_word_wrap(new.word_wrap);
        }

        // A new theme or font means every piece of shaped text is redone.
        let mut restyle = false;
        if old.theme != new.theme {
            let theme = match &new.theme {
                Some(name) => Theme::named(name),
                None => Some(Theme::load()),
            };
            match theme {
                // (Asked for by another name, but the one in use already.)
                Some(theme) if theme.name == state.theme.name => {}
                Some(theme) => {
                    self.theme = theme.clone();
                    state.theme = theme;
                    state.follow_theme();
                    restyle = true;
                }
                None => problems.push(format!(
                    "no theme \"{}\" found",
                    new.theme.as_deref().unwrap_or_default()
                )),
            }
        }
        if old.font_family != new.font_family {
            crate::view::style::set_document_font(new.font_family.as_deref());
            restyle = true;
        }
        if old.terminal_font_family != new.terminal_font_family {
            crate::view::style::set_terminal_font(new.terminal_font_family.as_deref());
            restyle = true;
        }
        for name in [&new.font_family, &new.terminal_font_family]
            .into_iter()
            .flatten()
        {
            if !state.font_installed(name) {
                problems.push(format!("no font \"{name}\" is installed"));
            }
        }
        if crate::view::style::set_ligatures(new.font_ligatures) {
            restyle = true;
        }
        if restyle {
            self.restyle();
        }
        let Some(state) = self.window_state.as_mut() else {
            return problems;
        };
        // (Also after a new font: the size of a character is measured.)
        if restyle || new.font_size != state.font_size {
            state.terminal_percent = new.terminal_font_size;
            state.set_font_size(new.font_size);
        } else if new.terminal_font_size != state.terminal_percent {
            state.set_terminal_percent(new.terminal_font_size);
        }
        if old.inlay_hints && !new.inlay_hints {
            self.clear_hints();
        }
        if let Some(state) = self.window_state.as_mut() {
            state.sticky_scroll = new.sticky_scroll;
            state.indent_guides = new.indent_guides;
            if state.minimap != new.minimap {
                // The text gets (or gives) the room.
                state.minimap = new.minimap;
                state.reflow_text();
            }
            state.window.request_redraw();
        }
        self.sync_active_tab();
        self.refresh_terminal();
        problems
    }

    /// Remember what was changed from within the app: the zoom and word
    /// wrap. Failing to (a read-only home, say) costs nothing but the
    /// memory, so it is not reported.
    pub(crate) fn save_settings(&mut self) {
        let (Some(state), Some(path)) = (self.window_state.as_ref(), settings_path()) else {
            return;
        };
        (self.settings.zoom, self.settings.word_wrap) = (state.ui_scale, state.word_wrap);
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        // (A new file gets every setting, with its comment.)
        let before_or_all = if before.trim().is_empty() {
            template(&Settings::default())
        } else {
            before.clone()
        };
        let after = with_values(&before_or_all, &self.settings, &["zoom", "word_wrap"]);
        if after == before {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = crate::backup::write_file(&path, after.as_bytes());
    }

    /// Open the settings file in a tab. Settings it does not mention yet
    /// are written into it first, with their comments and defaults, so
    /// that the file shows everything there is to set.
    pub(crate) fn open_settings_file(&mut self) {
        let Some(path) = settings_path() else {
            self.notify("No config directory found for the settings file".to_string());
            return;
        };
        // (Not when it is open already: the tab would not have them, and
        // its unsaved changes would be in conflict with the file.)
        let open = self
            .editors
            .iter()
            .any(|editor| editor.source.as_deref().is_some_and(Self::is_settings_file));
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let after = with_missing(&before);
        if after != before && !open {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| crate::backup::write_file(&path, after.as_bytes()));
            if let Err(err) = written {
                self.notify(format!("Could not write {}: {err}", path.display()));
                return;
            }
        }
        self.open_file(path);
        self.notify("Saving the file applies the settings".to_string());
    }

    /// Open or create the settings file belonging to the opened folder.
    pub(crate) fn open_project_settings_file(&mut self) {
        let Some(root) = self
            .window_state
            .as_ref()
            .and_then(|state| state.sidebar_root.clone())
        else {
            self.notify("Open a folder before opening project settings".to_string());
            return;
        };
        let path = project_settings_path(&root);
        let open = self.editors.iter().any(|editor| {
            editor
                .source
                .as_deref()
                .is_some_and(|source| self.is_project_settings_file(source))
        });
        if !open && !path.exists() {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| crate::backup::write_file(&path, project_template().as_bytes()));
            if let Err(err) = written {
                self.notify(format!("Could not write {}: {err}", path.display()));
                return;
            }
        }
        self.open_file(path);
        self.notify(
            "Saving the file applies project settings; omitted settings inherit global values"
                .to_string(),
        );
    }

    /// Check the settings file wherever it is open, as it is now (unsaved
    /// edits too), and show what is wrong with it as a language server's
    /// diagnostics: marked in the text, in the Problems list. Done after
    /// each batch of events, for a document that changed since.
    pub(crate) fn check_settings_documents(&mut self) {
        let mut seen = Vec::new();
        for doc in 0..self.editors.len() {
            let editor = &self.editors[doc];
            // (A cheap look at the name first: this runs often.)
            let Some(source) = editor.source.clone() else {
                continue;
            };
            let global = Self::is_settings_file(&source);
            let project = self.is_project_settings_file(&source);
            if !global && !project {
                continue;
            }
            let (id, revision) = (editor.id, editor.revision());
            seen.push(id);
            if self
                .settings_checked
                .get(&id)
                .is_some_and(|(checked, _)| *checked == revision)
            {
                continue;
            }
            let text = editor.text();
            let mut checked = if project {
                check_project(&text, &self.settings)
            } else {
                check(&text)
            };
            if !project {
                checked
                    .problems
                    .extend(self.missing_themes_and_fonts(&checked));
            }
            checked.problems.sort_by_key(|problem| problem.at.start);
            let diagnostics = diagnostics(&text, &checked.problems);
            let uri = lsp::path_to_uri(std::path::Path::new(&source));
            if diagnostics.is_empty() {
                self.problems.remove(&uri);
            } else {
                self.problems.insert(uri.clone(), diagnostics.clone());
            }
            self.editors[doc].diagnostics = diagnostics;
            self.settings_checked.insert(id, (revision, uri));
            if let Some(state) = self.window_state.as_ref() {
                state.window.request_redraw();
            }
        }
        // A closed settings tab takes its problems along.
        let closed: Vec<u64> = self
            .settings_checked
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        for id in closed {
            if let Some((_, uri)) = self.settings_checked.remove(&id) {
                self.problems.remove(&uri);
            }
        }
    }

    /// The themes and fonts `checked` names that are not there.
    fn missing_themes_and_fonts(&mut self, checked: &Checked) -> Vec<Problem> {
        let mut problems = Vec::new();
        let settings = &checked.settings;
        let at = |key: &str| checked.values.get(key).cloned().unwrap_or(0..0);
        if let Some(name) = &settings.theme {
            // (Looking a theme up reads theme files: once per name.)
            let found = *self
                .themes_found
                .entry(name.clone())
                .or_insert_with(|| Theme::named(name).is_some());
            if !found {
                problems.push(Problem {
                    at: at("theme"),
                    message: format!("no theme \"{name}\" found"),
                    error: true,
                });
            }
        }
        let Some(state) = self.window_state.as_ref() else {
            return problems;
        };
        for (key, name) in [
            ("font_family", &settings.font_family),
            ("terminal_font_family", &settings.terminal_font_family),
        ] {
            if let Some(name) = name
                && !state.font_installed(name)
            {
                problems.push(Problem {
                    at: at(key),
                    message: format!("no font \"{name}\" is installed"),
                    error: true,
                });
            }
        }
        problems
    }

    /// Whether `source` (a document's path) is the settings file.
    pub(crate) fn is_settings_file(source: &str) -> bool {
        let Some(path) = settings_path() else {
            return false;
        };
        let canonical = |p: &std::path::Path| crate::platform::canonicalize(p).ok();
        canonical(std::path::Path::new(source)).is_some_and(|s| Some(s) == canonical(&path))
    }

    /// Whether `source` is the settings file in the currently opened
    /// folder.
    pub(crate) fn is_project_settings_file(&self, source: &str) -> bool {
        let Some(root) = self
            .window_state
            .as_ref()
            .and_then(|state| state.sidebar_root.as_deref())
        else {
            return false;
        };
        let path = project_settings_path(root);
        let canonical = |p: &std::path::Path| crate::platform::canonicalize(p).ok();
        canonical(std::path::Path::new(source)).is_some_and(|s| Some(s) == canonical(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_with_defaults_for_what_is_missing() {
        assert_eq!(parse(""), (Settings::default(), Vec::new()));
        assert_eq!(parse("# nothing set\n"), (Settings::default(), Vec::new()));
        let (settings, problems) = parse(
            r#"theme = "zedokai"
               font_family = "JetBrains Mono"
               font_size = 14.5
               indent_width = 2
               word_wrap = false
               zoom = 120
               hover_delay_ms = 300
               terminal_shell = "/bin/bash"
               terminal_font_size = 80 # a whole number will do
               format_on_save = true
               inlay_hints = false"#,
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            settings,
            Settings {
                theme: Some("zedokai".to_string()),
                font_family: Some("JetBrains Mono".to_string()),
                font_ligatures: false,
                font_size: 14.5,
                indent_width: 2,
                word_wrap: false,
                zoom: 1.2,
                hover_delay_ms: 300,
                terminal_shell: Some("/bin/bash".to_string()),
                terminal_font_family: None,
                terminal_font_size: 80.0,
                terminal_copy_on_select: true,
                format_on_save: true,
                hot_exit: true,
                inlay_hints: false,
                sticky_scroll: true,
                indent_guides: true,
                minimap: true,
                custom_title_bar: true,
                servers: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn what_is_wrong_with_a_settings_file_is_said() {
        let (settings, problems) = parse(
            "zoom = \"big\"\nfont_size = 400\nindent_width = 2.5\ncolour = 1\n\
             word_wrap = false\n[table]\n",
        );
        // What is right still counts.
        assert_eq!(
            settings,
            Settings {
                word_wrap: false,
                ..Settings::default()
            }
        );
        assert_eq!(
            problems,
            [
                "zoom must be a percentage from 50 to 300, not \"big\" (line 1)",
                "font_size must be a number from 8 to 40, not 400 (line 2)",
                "indent_width must be a whole number from 1 to 16, not 2.5 (line 3)",
                "unknown setting \"colour\" (line 4)",
                "table: settings are not in tables (line 6)",
            ]
            .map(String::from)
        );

        // A file that is not TOML changes nothing of what is in force.
        let current = Settings {
            zoom: 1.5,
            ..Settings::default()
        };
        let (kept, problems) = settings_after("zoom = 100\nnope\n", &current);
        assert_eq!(kept, current);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(problems[1], "nothing changed");
        // One that is, with a setting that is wrong, changes the others.
        let (changed, problems) = settings_after("zoom = \"big\"\nword_wrap = true\n", &current);
        assert_eq!(
            (changed.zoom, changed.word_wrap),
            (Settings::default().zoom, true)
        );
        assert_eq!(problems.len(), 1, "{problems:?}");
        let broken = parse("zoom = 100\nnope\n").1;
        assert!(broken[0].starts_with("not valid TOML"), "{broken:?}");
        assert!(broken[0].ends_with("(line 2)"), "{broken:?}");
    }

    #[test]
    fn project_settings_inherit_global_values_and_cannot_select_programs() {
        let global = Settings {
            indent_width: 8,
            format_on_save: true,
            terminal_shell: Some("/bin/fish".to_string()),
            servers: BTreeMap::from([("rust", vec!["rust-analyzer".to_string()])]),
            ..Settings::default()
        };
        let text = "indent_width = 2\ninlay_hints = false\nterminal_shell = \"sh\"\n[servers]\nrust = [\"other-server\"]\n";
        let checked = check_project(text, &global);

        assert_eq!(checked.settings.indent_width, 2);
        assert!(checked.settings.format_on_save);
        assert!(!checked.settings.inlay_hints);
        assert_eq!(
            checked.settings.terminal_shell.as_deref(),
            Some("/bin/fish")
        );
        assert_eq!(checked.settings.servers, global.servers);
        assert_eq!(
            checked
                .problems
                .iter()
                .map(|problem| format!(
                    "{} (line {})",
                    problem.message,
                    position(text, problem.at.start).0 + 1
                ))
                .collect::<Vec<_>>(),
            [
                "terminal_shell cannot be set in project settings (line 3)",
                "servers cannot be set in project settings (line 4)",
            ]
        );

        let broken = check_project("indent_width = 2\nnope\n", &global);
        assert_eq!(broken.settings, global);
        assert!(broken.unreadable);
    }

    #[test]
    fn servers_are_set_by_language() {
        let table = "zoom = 100\n[servers]\nrust = [\"ra\", \"--x\"]\npy = \"pylsp\"\ngo = []\n";
        let dotted =
            "servers.rust = [\"ra\", \"--x\"]\nservers.python = [\"pylsp\"]\nservers.go = []\n";
        for text in [table, dotted] {
            let (settings, problems) = parse(text);
            assert_eq!(problems, Vec::<String>::new());
            let words = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
            assert_eq!(
                settings.servers,
                BTreeMap::from([
                    ("go", words(&[])),
                    ("python", words(&["pylsp"])),
                    ("rust", words(&["ra", "--x"])),
                ])
            );
        }
        let (settings, problems) =
            parse("[servers]\nrust = 1\ngo = [\"\"]\nklingon = [\"k\"]\nzoom = 120\n");
        assert!(settings.servers.is_empty());
        let must = "must be a program and its arguments in quotes, \
                    such as [\"program\", \"--stdio\"]";
        assert_eq!(
            problems,
            [
                format!("servers.rust {must} (line 2)"),
                format!("servers.go {must} (line 3)"),
                "servers: no language \"klingon\" (a language pack can add one) (line 4)".into(),
                "zoom is in the table [servers]: settings go above it (line 5)".into(),
            ]
        );
    }

    #[test]
    fn settings_are_added_above_a_table() {
        let before = "theme = \"x\"\n\n# Mine:\n[servers]\nrust = [\"ra\"]\n";
        let after = with_missing(before);
        assert!(
            after.ends_with("\n\n# Mine:\n[servers]\nrust = [\"ra\"]\n"),
            "{after}"
        );
        assert!(!after.contains("servers.java"), "{after}");
        let (settings, problems) = parse(&after);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(settings.servers["rust"], ["ra"]);
        assert_eq!(with_missing(&after), after);
        // The zoom, written from within.
        let zoomed = Settings {
            zoom: 1.5,
            ..Settings::default()
        };
        let (settings, problems) = parse(&with_values(before, &zoomed, &["zoom"]));
        assert_eq!((settings.zoom, problems), (1.5, Vec::new()));
        assert_eq!(settings.servers["rust"], ["ra"]);
    }

    #[test]
    fn problems_are_marked_where_they_are() {
        let text = "# z\nzoom = \"big\" # no\nfontsize = 12\n";
        let checked = check(text);
        let marks = diagnostics(text, &checked.problems);
        // The value, quotes and all…
        assert_eq!(
            (marks[0].start_line, marks[0].start_char, marks[0].end_char),
            (1, 7, 12)
        );
        assert_eq!(marks[0].severity, 1);
        // …and an unknown setting's name, as a warning.
        assert_eq!(
            (marks[1].start_line, marks[1].start_char, marks[1].end_char),
            (2, 0, 8)
        );
        assert_eq!(marks[1].severity, 2);
        assert_eq!(
            marks[1].message,
            "unknown setting \"fontsize\" (did you mean font_size?)"
        );
        // Where each value is, for what is checked later (fonts, themes).
        assert_eq!(checked.values["zoom"], 11..16);

        // A broken file is marked where it breaks; at the very end, one
        // character.
        let text = "zoom = 100\nnope";
        let marks = diagnostics(text, &check(text).problems);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].start_line, 1);
        assert!(marks[0].end_char > marks[0].start_char);
        // Columns count UTF-16 code units, as diagnostics do.
        assert_eq!(position("é\n€x = 1", 6), (1, 1));
    }

    #[test]
    fn the_template_has_every_setting_with_its_comment() {
        let text = template(&Settings::default());
        assert_eq!(parse(&text), (Settings::default(), Vec::new()));
        for about in ABOUT {
            assert!(
                text.contains(&format!("\n{} = ", about.key)) || commented_out(&text, about.key),
                "{} is missing",
                about.key
            );
        }
        assert!(text.contains("# theme = \"ayu light\"\n"));
        assert!(text.contains("# The documents' font size in pixels"));
        assert!(text.lines().all(|line| line.len() <= 80), "{text}");
    }

    #[test]
    fn writing_a_value_keeps_the_rest_of_the_file() {
        let before = "# mine\nzoom = 200 # big\n\n# other\ntheme = \"x\"\n";
        let settings = Settings {
            zoom: 1.3,
            word_wrap: false,
            ..Settings::default()
        };
        let after = with_values(before, &settings, &["zoom", "word_wrap"]);
        assert_eq!(
            after,
            "# mine\nzoom = 130 # big\n\n# other\ntheme = \"x\"\nword_wrap = false\n"
        );
        // A broken file is left alone.
        assert_eq!(with_values("nope", &settings, &["zoom"]), "nope");
    }

    #[test]
    fn missing_settings_are_added_once() {
        let before = "zoom = 200\n# theme = \"mine\"\n";
        let after = with_missing(before);
        assert!(after.starts_with(before));
        let (settings, problems) = parse(&after);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            settings,
            Settings {
                zoom: 2.0,
                ..Settings::default()
            }
        );
        // The commented-out theme is the user's: no second one.
        assert_eq!(after.matches("theme =").count(), 1);
        assert!(after.contains("\nfont_size = 16.0\n"));
        assert_eq!(with_missing(&after), after);
        assert_eq!(with_missing(""), template(&Settings::default()));
        assert_eq!(with_missing("nope"), "nope");
    }

    #[test]
    fn json_settings_move_over() {
        let json = r#"{ "zoom": 1.2, "theme": null, "terminal_font_family": "Fira \"Code\"",
                        "font_size": 16.0, "indent_width": 2, "word_wrap": false }"#;
        let (settings, problems) = parse(&json_to_toml(json).unwrap());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            settings,
            Settings {
                zoom: 1.2,
                terminal_font_family: Some("Fira \"Code\"".to_string()),
                indent_width: 2,
                word_wrap: false,
                ..Settings::default()
            }
        );
        assert_eq!(json_to_toml("[1]"), None);
    }

    /// (Every value differs from the default: a setting missing from
    /// `ABOUT` would be lost on the way.)
    #[test]
    fn every_setting_written_can_be_read_back() {
        let settings = Settings {
            theme: Some("a".to_string()),
            font_family: Some("b".to_string()),
            font_ligatures: true,
            font_size: 13.0,
            indent_width: 8,
            word_wrap: false,
            zoom: 0.9,
            hover_delay_ms: 0,
            terminal_shell: Some("c".to_string()),
            terminal_font_family: Some("d".to_string()),
            terminal_font_size: 80.0,
            terminal_copy_on_select: false,
            format_on_save: true,
            hot_exit: false,
            inlay_hints: false,
            sticky_scroll: false,
            indent_guides: false,
            minimap: false,
            custom_title_bar: true,
            servers: BTreeMap::new(),
        };
        assert_eq!(parse(&template(&settings)), (settings, Vec::new()));
    }
}
