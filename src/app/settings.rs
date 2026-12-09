//! What the app remembers between sessions: settings changed from within
//! it — the zoom, word wrap — kept in `lighted/settings.json` in the
//! user's config directory, next to the keymap.

use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::app::Application;
use crate::app::keymap::config_dir;

/// The file, or the one `$LIGHTED_SETTINGS` names instead.
fn settings_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LIGHTED_SETTINGS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("settings.json"))
}

/// The settings in `json`: the zoom factor and whether lines wrap, each
/// `None` if not given (or not of the right kind).
fn parse(json: &str) -> (Option<f32>, Option<bool>) {
    let value: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    (
        value["zoom"].as_f64().map(|zoom| zoom as f32),
        value["word_wrap"].as_bool(),
    )
}

/// `json` with the two settings set. Anything else in it is kept (a newer
/// version's settings, say); text that is no JSON object is replaced.
fn updated(json: &str, zoom: f32, word_wrap: bool) -> String {
    let mut settings = match serde_json::from_str(json) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    // Zoom moves in steps of 10%: two decimals say it exactly.
    settings.insert("zoom".into(), json!((zoom as f64 * 100.0).round() / 100.0));
    settings.insert("word_wrap".into(), json!(word_wrap));
    let mut text = serde_json::to_string_pretty(&Value::Object(settings)).unwrap_or_default();
    text.push('\n');
    text
}

impl Application {
    /// Apply the remembered settings to the window (once, at start).
    pub(crate) fn load_settings(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(json) = settings_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
            return; // nothing remembered yet
        };
        let (zoom, word_wrap) = parse(&json);
        if let Some(zoom) = zoom.filter(|zoom| zoom.is_finite()) {
            state.set_ui_scale(zoom);
        }
        if let Some(on) = word_wrap.filter(|on| *on != state.word_wrap) {
            state.set_word_wrap(on);
        }
    }

    /// Remember the settings as they are now. Failing to (a read-only
    /// home, say) costs nothing but the memory, so it is not reported.
    pub(crate) fn save_settings(&self) {
        let (Some(state), Some(path)) = (self.window_state.as_ref(), settings_path()) else {
            return;
        };
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let after = updated(&before, state.ui_scale, state.word_wrap);
        if after == before {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_being_written_and_read() {
        let json = updated("", 1.3000001, false);
        assert_eq!(parse(&json), (Some(1.3), Some(false)));
        assert!(json.contains("\"zoom\": 1.3"), "{json}");
        // Other entries are kept; ours are replaced.
        let json = updated(r#"{ "zoom": 2.0, "theme": "x" }"#, 0.9, true);
        assert_eq!(parse(&json), (Some(0.9), Some(true)));
        assert!(json.contains("\"theme\": \"x\""), "{json}");
    }

    #[test]
    fn a_broken_settings_file_is_ignored_and_replaced() {
        assert_eq!(parse("not json"), (None, None));
        assert_eq!(parse(r#"{ "zoom": "big", "word_wrap": 1 }"#), (None, None));
        assert_eq!(parse("[1, 2]"), (None, None));
        assert_eq!(
            parse(&updated("[1, 2]", 1.0, true)),
            (Some(1.0), Some(true))
        );
    }
}
