//! Settings: `lighted/settings.json` in the user's config directory, next
//! to the keymap. The user edits it (Open Settings File; saving applies
//! it), and the app writes to it what is changed from within — the zoom,
//! word wrap — so that it is remembered.

use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::app::Application;
use crate::app::keymap::config_dir;
use crate::theme::Theme;
use crate::view::layout::{DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE};

/// Everything that can be set. A setting left out of the file (or set to
/// `null`) has its default.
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
    /// Have the language server lay the document out before it is saved.
    pub(crate) format_on_save: bool,
    /// Show what the language server adds to the text for the reader:
    /// the types of variables, the names of parameters.
    pub(crate) inlay_hints: bool,
    /// Keep the lines the top of a pane is inside of in sight.
    pub(crate) sticky_scroll: bool,
    /// lighted's own title bar, with the menus in it, in place of the
    /// system's. Read when the window opens.
    pub(crate) custom_title_bar: bool,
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
            format_on_save: false,
            inlay_hints: true,
            sticky_scroll: true,
            custom_title_bar: false,
        }
    }
}

impl Settings {
    /// As a JSON object with every setting spelled out.
    fn to_json(&self) -> Map<String, Value> {
        let round = |x: f32| (x as f64 * 100.0).round() / 100.0;
        let object = json!({
            "theme": self.theme,
            "font_family": self.font_family,
            "font_ligatures": self.font_ligatures,
            "font_size": round(self.font_size),
            "indent_width": self.indent_width,
            "word_wrap": self.word_wrap,
            "zoom": round(self.zoom),
            "hover_delay_ms": self.hover_delay_ms,
            "terminal_shell": self.terminal_shell,
            "terminal_font_family": self.terminal_font_family,
            "terminal_font_size": round(self.terminal_font_size),
            "format_on_save": self.format_on_save,
            "inlay_hints": self.inlay_hints,
            "sticky_scroll": self.sticky_scroll,
            "custom_title_bar": self.custom_title_bar,
        });
        match object {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }
}

/// The file, or the one `$LIGHTED_SETTINGS` names instead.
fn settings_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LIGHTED_SETTINGS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("settings.json"))
}

/// The settings `json` holds, plus what is wrong with it, one entry per
/// problem; a setting with a problem keeps its default. An empty file is
/// fine: all defaults.
fn parse(json: &str) -> (Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut problems = Vec::new();
    if json.trim().is_empty() {
        return (settings, problems);
    }
    let object = match serde_json::from_str(json) {
        Ok(Value::Object(object)) => object,
        Ok(_) => return (settings, vec!["not a JSON object".to_string()]),
        Err(err) => return (settings, vec![format!("not valid JSON ({err})")]),
    };
    for (key, value) in &object {
        if value.is_null() {
            continue; // the default
        }
        let text = || {
            value
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
        };
        let number = |min: f64, max: f64| value.as_f64().filter(|x| (min..=max).contains(x));
        let ok = match key.as_str() {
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
            "zoom" => number(0.5, 3.0).map(|zoom| settings.zoom = zoom as f32),
            "terminal_font_size" => {
                number(50.0, 200.0).map(|percent| settings.terminal_font_size = percent as f32)
            }
            "hover_delay_ms" => number(0.0, 10_000.0)
                .filter(|x| x.fract() == 0.0)
                .map(|delay| settings.hover_delay_ms = delay as u64),
            "word_wrap" => value.as_bool().map(|on| settings.word_wrap = on),
            "format_on_save" => value.as_bool().map(|on| settings.format_on_save = on),
            "inlay_hints" => value.as_bool().map(|on| settings.inlay_hints = on),
            "sticky_scroll" => value.as_bool().map(|on| settings.sticky_scroll = on),
            "custom_title_bar" => value.as_bool().map(|on| settings.custom_title_bar = on),
            _ => {
                problems.push(format!("unknown setting \"{key}\""));
                continue;
            }
        };
        if ok.is_none() {
            problems.push(format!("\"{key}\" cannot be {value}"));
        }
    }
    (settings, problems)
}

/// `json` with `entries` set. Anything else in it is kept; text that is
/// no JSON object is replaced. With `only_missing`, entries the file
/// already has are left as they are.
fn updated(json: &str, entries: Map<String, Value>, only_missing: bool) -> String {
    let mut settings = match serde_json::from_str(json) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    for (key, value) in entries {
        if !(only_missing && settings.contains_key(&key)) {
            settings.insert(key, value);
        }
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(settings)).unwrap_or_default();
    text.push('\n');
    text
}

/// The settings in the file, problems left for `load_settings` to report.
pub(crate) fn stored_settings() -> Settings {
    let json = settings_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    parse(&json).0
}

impl Application {
    /// Read the settings file and apply it: at start, and whenever the
    /// file is saved from within the app (then `confirm` says so).
    /// Problems with the file are reported in the status bar.
    pub(crate) fn load_settings(&mut self, confirm: bool) {
        let json = settings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        let (settings, mut problems) = parse(&json);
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

    /// Make `new` the settings in force, changing whatever differs from
    /// the current ones. Returns what could not be applied.
    fn apply_settings(&mut self, new: Settings) -> Vec<String> {
        let mut problems = Vec::new();
        let old = std::mem::replace(&mut self.settings, new.clone());
        crate::editor::set_indent_width(new.indent_width);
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
            state.restyle(&self.editors);
            // Previews and the terminal are colored elsewhere.
            self.preview_highlighters.clear();
            for editor in &mut self.editors {
                if let Some(preview) = editor.preview.as_mut() {
                    preview.seen = None;
                }
            }
        }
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
        let mut entries = self.settings.to_json();
        entries.retain(|key, _| key == "zoom" || key == "word_wrap");
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let after = updated(&before, entries, false);
        if after == before {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, after);
    }

    /// Open the settings file in a tab. Settings it does not mention yet
    /// are written into it first, with their defaults, so that the file
    /// shows everything there is to set.
    pub(crate) fn open_settings_file(&mut self) {
        let Some(path) = settings_path() else {
            self.notify("No config directory found for the settings file".to_string());
            return;
        };
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let after = updated(&before, Settings::default().to_json(), true);
        if after != before {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, after));
            if let Err(err) = written {
                self.notify(format!("Could not write {}: {err}", path.display()));
                return;
            }
        }
        self.open_file(path);
        self.notify("Saving the file applies the settings; null means the default.".to_string());
    }

    /// Whether `source` (a document's path) is the settings file.
    pub(crate) fn is_settings_file(source: &str) -> bool {
        let Some(path) = settings_path() else {
            return false;
        };
        let canonical = |p: &std::path::Path| std::fs::canonicalize(p).ok();
        canonical(std::path::Path::new(source)).is_some_and(|s| Some(s) == canonical(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_with_defaults_for_what_is_missing() {
        assert_eq!(parse(""), (Settings::default(), Vec::new()));
        assert_eq!(parse("{}"), (Settings::default(), Vec::new()));
        let (settings, problems) = parse(
            r#"{ "theme": "zedokai", "font_family": "JetBrains Mono", "font_size": 14.5,
                 "indent_width": 2, "word_wrap": false, "zoom": 1.2,
                 "hover_delay_ms": 300, "terminal_shell": "/bin/bash", "terminal_font_size": 80,
                 "format_on_save": true, "inlay_hints": false }"#,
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
                format_on_save: true,
                inlay_hints: false,
                sticky_scroll: true,
                custom_title_bar: false,
            }
        );
        // null is the default.
        let (settings, problems) = parse(r#"{ "theme": null, "font_size": null }"#);
        assert_eq!((settings, problems), (Settings::default(), Vec::new()));
    }

    #[test]
    fn what_is_wrong_with_a_settings_file_is_said() {
        let (settings, problems) = parse(
            r#"{ "zoom": "big", "font_size": 400, "indent_width": 2.5, "colour": 1,
                 "word_wrap": false }"#,
        );
        // What is right still counts.
        assert_eq!(
            settings,
            Settings {
                word_wrap: false,
                ..Settings::default()
            }
        );
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems.contains(&"unknown setting \"colour\"".to_string()));
        assert!(problems.contains(&"\"zoom\" cannot be \"big\"".to_string()));

        assert_eq!(parse("[1, 2]").1, ["not a JSON object"]);
        assert!(parse("{ nope").1[0].starts_with("not valid JSON"));
    }

    #[test]
    fn the_file_is_updated_without_losing_what_else_is_in_it() {
        let mut entries = Map::new();
        entries.insert("zoom".to_string(), json!(1.3));
        let json = updated(
            r#"{ "zoom": 2.0, "theme": "x", "other": [1] }"#,
            entries,
            false,
        );
        let (settings, problems) = parse(&json);
        assert_eq!(settings.zoom, 1.3);
        assert_eq!(settings.theme.as_deref(), Some("x"));
        assert_eq!(problems, ["unknown setting \"other\""]);

        // Filling in what is missing leaves what is there.
        let json = updated(r#"{ "zoom": 2.0 }"#, Settings::default().to_json(), true);
        let (settings, problems) = parse(&json);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            settings,
            Settings {
                zoom: 2.0,
                ..Settings::default()
            }
        );
        for key in Settings::default().to_json().keys() {
            assert!(json.contains(&format!("\"{key}\"")), "{key} is missing");
        }
        // A broken file is replaced.
        assert_eq!(
            parse(&updated("nope", Map::new(), false)).1,
            Vec::<String>::new()
        );
    }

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
            format_on_save: true,
            inlay_hints: false,
            sticky_scroll: false,
            custom_title_bar: true,
        };
        let json = updated("", settings.to_json(), false);
        assert_eq!(parse(&json), (settings, Vec::new()));
    }
}
