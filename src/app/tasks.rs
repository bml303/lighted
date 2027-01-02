//! Folder tasks: commands declared in `.lighted/tasks.json`, shown in the
//! command palette and run only after the user reviews the command.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::app::Application;
use crate::view::palette::{PaletteMode, Task};

const TASKS_FILE: &str = ".lighted/tasks.json";
const TASKS_FILE_LIMIT: u64 = 256 * 1024;
const TASKS_LIMIT: usize = 64;
const LABEL_LIMIT: usize = 120;
const COMMAND_LIMIT: usize = 4096;

impl Application {
    /// Open the project task picker. Loading a task description never runs
    /// it; the selected task gets a second screen with its full command and
    /// working directory before it can be started.
    pub(crate) fn show_tasks(&mut self) {
        let Some(opened) = self
            .window_state
            .as_ref()
            .and_then(|state| state.sidebar_root.clone())
        else {
            self.notify("Open a project to see its tasks".to_string());
            return;
        };
        let path = opened.join(TASKS_FILE);
        match std::fs::metadata(&path) {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.notify(format!("No tasks: {} does not exist", path.display()));
                return;
            }
            Err(err) => {
                self.notify(format!("Could not read {}: {err}", path.display()));
                return;
            }
        }
        let text = match read_bounded(&path) {
            Ok(text) => text,
            Err(err) => {
                self.notify(format!("Could not read {}: {err}", path.display()));
                return;
            }
        };
        let tasks = match parse_tasks(&text, &opened) {
            Ok(tasks) => tasks,
            Err(err) => {
                self.notify(format!("{}: {err}", path.display()));
                return;
            }
        };
        if tasks.is_empty() {
            self.notify(format!("No tasks in {}", path.display()));
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::Tasks { tasks }, String::new());
        }
    }

    pub(crate) fn confirm_task(&mut self, task: Task) {
        let lines = vec![
            format!("Task: {}", task.label),
            format!("Command: {}", task.command),
            format!("Working directory: {}", task.cwd.display()),
        ];
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(
                PaletteMode::TaskConfirm {
                    task,
                    lines,
                    runnable: false,
                },
                String::new(),
            );
        }
    }

    pub(crate) fn run_task(&mut self, task: Task) {
        let opened = self
            .window_state
            .as_ref()
            .and_then(|state| state.sidebar_root.clone());
        let Some(opened) = opened else {
            self.notify("Open a project before running a task".to_string());
            return;
        };
        let cwd = match checked_cwd(&opened, &task.cwd) {
            Ok(cwd) => cwd,
            Err(err) => {
                self.notify(format!("Task {} cannot run: {err}", task.label));
                return;
            }
        };
        match self.new_task_terminal(&cwd) {
            Ok(()) => {
                if let Some(terminal) = self.terminals.get_mut(self.active_terminal) {
                    let mut command = task.command.into_bytes();
                    command.push(b'\r');
                    terminal.send(&command);
                }
            }
            Err(err) => self.notify(format!("Could not start task {}: {err}", task.label)),
        }
    }
}

fn read_bounded(path: &Path) -> std::io::Result<String> {
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(TASKS_FILE_LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > TASKS_FILE_LIMIT {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file is larger than 256 KiB",
        ));
    }
    Ok(text)
}

fn parse_tasks(text: &str, root: &Path) -> Result<Vec<Task>, String> {
    let json = strip_jsonc(text).map_err(|err| format!("invalid JSON: {err}"))?;
    let values: Vec<serde_json::Value> = serde_json::from_str(&json)
        .map_err(|err| format!("invalid JSON at line {}: {err}", err.line()))?;
    if values.len() > TASKS_LIMIT {
        return Err(format!("contains more than {TASKS_LIMIT} tasks"));
    }
    let mut tasks = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let object = value
            .as_object()
            .ok_or_else(|| format!("task {} must be an object", index + 1))?;
        if let Some(key) = object
            .keys()
            .find(|key| !matches!(key.as_str(), "label" | "command" | "cwd"))
        {
            return Err(format!("task {} has unsupported field {key:?}", index + 1));
        }
        let label = object
            .get("label")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("task {} needs a string label", index + 1))?;
        let command = object
            .get("command")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("task {label:?} needs a string command"))?;
        if label.is_empty() || label.len() > LABEL_LIMIT || has_control(label) {
            return Err(format!("task {} has an invalid label", index + 1));
        }
        if command.trim().is_empty() || command.len() > COMMAND_LIMIT || has_control(command) {
            return Err(format!("task {label:?} has an invalid command"));
        }
        let cwd = match object.get("cwd").and_then(serde_json::Value::as_str) {
            Some(cwd) if cwd.len() <= 4096 && !has_control(cwd) => root.join(cwd),
            Some(_) => return Err(format!("task {label:?} has an invalid cwd")),
            None => root.to_path_buf(),
        };
        let cwd = checked_cwd(root, &cwd)
            .map_err(|err| format!("task {label:?} has an invalid cwd: {err}"))?;
        tasks.push(Task {
            label: label.to_string(),
            command: command.to_string(),
            cwd,
        });
    }
    Ok(tasks)
}

/// Remove JSONC comments and trailing commas without changing strings.
/// Newlines in comments are kept so serde_json still reports useful lines.
fn strip_jsonc(text: &str) -> Result<String, &'static str> {
    let bytes = text.as_bytes();
    let mut uncommented = Vec::with_capacity(bytes.len());
    let (mut i, mut string, mut escaped) = (0, false, false);
    while i < bytes.len() {
        let byte = bytes[i];
        if string {
            uncommented.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            string = true;
            uncommented.push(byte);
            i += 1;
            continue;
        }
        if byte == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                uncommented.push(b' ');
                i += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    closed = true;
                    break;
                }
                uncommented.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
            if !closed {
                return Err("unterminated block comment");
            }
            continue;
        }
        uncommented.push(byte);
        i += 1;
    }

    let mut result = Vec::with_capacity(uncommented.len());
    let (mut i, mut string, mut escaped) = (0, false, false);
    while i < uncommented.len() {
        let byte = uncommented[i];
        if string {
            result.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            string = true;
            result.push(byte);
            i += 1;
            continue;
        }
        if byte == b',' {
            let next = (i + 1..uncommented.len())
                .find(|at| !matches!(uncommented[*at], b' ' | b'\t' | b'\r' | b'\n'));
            if next.is_some_and(|at| matches!(uncommented[at], b']' | b'}')) {
                i += 1;
                continue;
            }
        }
        result.push(byte);
        i += 1;
    }
    String::from_utf8(result).map_err(|_| "input is not UTF-8")
}

fn checked_cwd(root: &Path, cwd: &Path) -> Result<PathBuf, String> {
    let root = crate::platform::canonicalize(root).map_err(|err| err.to_string())?;
    let cwd = crate::platform::canonicalize(cwd).map_err(|err| err.to_string())?;
    if !cwd.starts_with(&root) || !cwd.is_dir() {
        return Err("working directory must be an existing folder inside the project".into());
    }
    Ok(cwd)
}

fn has_control(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() || matches!(c as u32, 0x202a..=0x202e | 0x2066..=0x2069))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_one_line_and_working_directories_stay_in_project() {
        let scratch = std::env::temp_dir().join(format!("lighted-tasks-{}", std::process::id()));
        let root = crate::platform::canonicalize(&scratch).unwrap_or(scratch.clone());
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("outside")).unwrap();
        let tasks = parse_tasks(
            r#"[
                // A project task.
                {"label":"test","command":"cargo test","cwd":"src",},
            ]"#,
            &root,
        )
        .unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].label, "test");
        assert_eq!(tasks[0].command, "cargo test");
        assert!(
            parse_tasks(
                r#"[{"label":"hidden","command":"cargo test\nrm -rf /"}]"#,
                &root
            )
            .is_err()
        );
        assert!(
            parse_tasks(
                r#"[{"label":"outside","command":"cargo test","cwd":"../outside"}]"#,
                &root
            )
            .is_err()
        );
        assert!(
            parse_tasks(
                r#"[{"label":"args","command":"cargo","args":["test"]}]"#,
                &root
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
