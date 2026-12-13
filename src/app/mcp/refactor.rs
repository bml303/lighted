//! The language servers' refactorings, for agents: renaming a symbol,
//! formatting a document and the code actions a server offers. What a
//! server would change is not changed: it is proposed, for the user to
//! review like any other proposed change (see `app::review`).
//!
//! A server's edits are ranges in the text as it knew it when it answered.
//! They are turned into the new text of each file, and proposed as edits
//! of its changed blocks (see `review::edits_between`): accepting then
//! makes the change where those blocks are still as the server saw them,
//! whatever changed elsewhere.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Asked, Question, Target, line_argument, string_argument};
use crate::app::Application;
use crate::app::review::{ProposedFile, edits_between};
use crate::app::symbols::apply_text_edits;
use crate::lsp::{self, CodeAction, TextEdit};
use crate::mcp::position::char_to_utf16;

/// A document's text at one moment: its id and revision. (`None` for a
/// file that is not open: the server reads it from disk.)
pub(super) type Version = Option<(u64, u64)>;

/// The code actions a server offered last, for `apply_code_action`.
/// What `apply_code_action` comes to: an answer now, or a command the
/// server runs, answered when it has.
pub(super) enum Applied {
    Now(Value),
    Running {
        server: String,
        id: i64,
        question: Question,
    },
}

/// The changes a server asks to make (`workspace/applyEdit`) while it runs
/// a code action's command for an agent: they are not made, but proposed
/// once the command has run.
pub(crate) struct Caught {
    server: String,
    files: Vec<(String, Vec<TextEdit>)>,
}

pub(crate) struct OfferedActions {
    server: String,
    version: Version,
    actions: Vec<CodeAction>,
}

/// A place a tool names, resolved: the document or file, its server and
/// URI, and the line and UTF-16 character.
struct Place {
    target: Target,
    server: String,
    uri: String,
    line: usize,
    character: usize,
}

/// What `propose_change` and the refactorings tell the agent once a
/// proposal is shown.
pub(super) fn shown(id: u64, files: usize) -> Value {
    let files = if files == 1 {
        "1 file".to_string()
    } else {
        format!("{files} files")
    };
    Value::String(format!(
        "Proposal {id} ({files}) is shown to the user. Call proposal_status with id {id} \
         (and wait_seconds) to learn whether they accept it."
    ))
}

impl Application {
    /// The version of the text `target` stands for.
    fn version_of(&self, target: &Target) -> Version {
        match target {
            Target::Document(doc) => {
                let editor = &self.editors[*doc];
                Some((editor.id, editor.revision()))
            }
            Target::File(_) => None,
        }
    }

    /// Is the text still as it was at `version`?
    fn still(&self, version: Version) -> bool {
        let Some((id, revision)) = version else {
            return true;
        };
        self.editors
            .iter()
            .find(|editor| editor.id == id)
            .is_some_and(|editor| editor.revision() == revision)
    }

    /// Resolve the `path`, and the line and column named `line` and
    /// `column`, of a tool's arguments.
    fn place(
        &self,
        arguments: &Value,
        cwd: Option<&Path>,
        line: &str,
        column: &str,
    ) -> Result<Place, String> {
        let given = string_argument(arguments, "path")?;
        let (line, column) = (
            line_argument(arguments, line)?,
            line_argument(arguments, column)?,
        );
        let target = self.mcp_target(given, cwd);
        let (server, uri) = self.mcp_server_for(&target, given)?;
        let text = match &target {
            Target::Document(doc) => self.editors[*doc].lines().get(line).cloned(),
            Target::File(path) => super::disk_lines(path)
                .ok_or_else(|| format!("cannot read {given}"))?
                .get(line)
                .cloned(),
        };
        let text = text.ok_or_else(|| format!("{given} has no line {}", line + 1))?;
        Ok(Place {
            target,
            server,
            uri,
            line,
            character: char_to_utf16(&text, column),
        })
    }

    /// Ask a question about a place (hover, definition, references,
    /// signature help).
    pub(super) fn mcp_ask_at(
        &mut self,
        question: Question,
        arguments: &Value,
        cwd: Option<&Path>,
    ) -> Asked {
        let at = self.place(arguments, cwd, "line", "column")?;
        let client = self
            .lsp_clients
            .get_mut(&at.server)
            .ok_or("the language server has stopped")?;
        let (uri, line, character) = (&at.uri, at.line, at.character);
        let id = match question {
            Question::Hover => client.hover(uri, line, character),
            Question::Definition => client.definition(uri, line, character),
            Question::Signature => client.signature_help(uri, line, character),
            _ => client.references(uri, line, character),
        }
        .ok_or("the language server cannot be reached")?;
        Ok((at.server, id, question))
    }

    /// `rename_symbol`: ask the server what renaming would change.
    pub(super) fn mcp_ask_rename(&mut self, arguments: &Value, cwd: Option<&Path>) -> Asked {
        let new_name = string_argument(arguments, "new_name")?.to_string();
        let at = self.place(arguments, cwd, "line", "column")?;
        let version = self.version_of(&at.target);
        let client = self
            .lsp_clients
            .get_mut(&at.server)
            .ok_or("the language server has stopped")?;
        let id = client
            .rename(&at.uri, at.line, at.character, &new_name)
            .ok_or("the language server cannot be reached")?;
        Ok((at.server, id, Question::Rename { new_name, version }))
    }

    /// `format_document`: ask the server how it would lay the file out.
    pub(super) fn mcp_ask_format(&mut self, arguments: &Value, cwd: Option<&Path>) -> Asked {
        let given = string_argument(arguments, "path")?;
        let target = self.mcp_target(given, cwd);
        let (server, uri) = self.mcp_server_for(&target, given)?;
        let version = self.version_of(&target);
        let spaces = match &target {
            Target::Document(doc) => self.editors[*doc].indent_unit() != "\t",
            Target::File(_) => true,
        };
        let name = Path::new(given).file_name().map_or_else(
            || given.to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let client = self
            .lsp_clients
            .get_mut(&server)
            .ok_or("the language server has stopped")?;
        let id = client
            .formatting(&uri, self.settings.indent_width, spaces)
            .ok_or("the language server cannot be reached")?;
        Ok((server, id, Question::Format { uri, name, version }))
    }

    /// `format_document` for a file lighted formats itself (JSON, which
    /// no server formats): the formatting proposed at once, without asking
    /// a server. `None` for other files.
    pub(super) fn mcp_format_built_in(
        &mut self,
        arguments: &Value,
        cwd: Option<&Path>,
    ) -> Option<Result<Value, String>> {
        let given = arguments["path"].as_str()?;
        let target = self.mcp_target(given, cwd);
        let (path, indent) = match &target {
            Target::Document(doc) => {
                let editor = &self.editors[*doc];
                (PathBuf::from(editor.source.as_ref()?), editor.indent_unit())
            }
            Target::File(path) => (path.clone(), " ".repeat(self.settings.indent_width)),
        };
        let old = match self.current_text(&path) {
            Ok((old, _)) => old,
            Err(why) => return Some(Err(why)),
        };
        let mut new = match crate::app::format::built_in(path.to_str(), &old, &indent, "")? {
            Ok(new) => new,
            Err(why) => return Some(Err(format!("Not formatted: {why}"))),
        };
        if old.ends_with('\n') {
            new.push('\n');
        }
        if new == old {
            return Some(Ok(Value::String(
                "Nothing would change: the text is already that way.".to_string(),
            )));
        }
        let name = path.file_name().map_or_else(
            || given.to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let edits = edits_between(&old, &new);
        Some(
            self.propose(format!("Format {name}"), vec![ProposedFile { path, edits }])
                .map(|id| shown(id, 1)),
        )
    }

    /// `code_actions`: ask what the server offers to do at a place or
    /// about a range, and the problems reported there.
    pub(super) fn mcp_ask_actions(&mut self, arguments: &Value, cwd: Option<&Path>) -> Asked {
        let start = self.place(arguments, cwd, "line", "column")?;
        let end = match arguments.get("end_line") {
            Some(_) => {
                let mut arguments = arguments.clone();
                if arguments.get("end_column").is_none() {
                    arguments["end_column"] = json!(1);
                }
                let end = self.place(&arguments, cwd, "end_line", "end_column")?;
                (end.line, end.character)
            }
            None => (start.line, start.character),
        };
        let lines = (start.line, end.0);
        let problems: Vec<Value> = match &start.target {
            Target::Document(doc) => self.editors[*doc]
                .diagnostics
                .iter()
                .filter(|d| d.start_line <= lines.1 && d.end_line >= lines.0)
                .map(|d| d.raw.clone())
                .collect(),
            Target::File(_) => Vec::new(),
        };
        let version = self.version_of(&start.target);
        let client = self
            .lsp_clients
            .get_mut(&start.server)
            .ok_or("the language server has stopped")?;
        let id = client
            .code_actions(&start.uri, (start.line, start.character), end, &problems)
            .ok_or("the language server cannot be reached")?;
        Ok((start.server, id, Question::Actions { version }))
    }

    /// A server's answer to a refactoring question, as the tool gives it:
    /// a proposal, or the list of actions. `None` for the other questions.
    pub(super) fn mcp_refactor_answer(
        &mut self,
        question: &Question,
        server: &str,
        result: &Value,
    ) -> Option<Result<Value, String>> {
        let moved_on = "The text changed while the language server worked; ask again.";
        Some(match question {
            Question::Rename { new_name, version } => {
                if !self.still(*version) {
                    return Some(Err(moved_on.to_string()));
                }
                let files = lsp::parse_workspace_edit(result);
                if files.is_empty() {
                    return Some(Err("The language server cannot rename that.".to_string()));
                }
                self.propose_server_edits(format!("Rename to {new_name}"), files)
            }
            Question::Format { uri, name, version } => {
                if !self.still(*version) {
                    return Some(Err(moved_on.to_string()));
                }
                let edits = lsp::parse_text_edits(result);
                self.propose_server_edits(format!("Format {name}"), vec![(uri.clone(), edits)])
            }
            Question::Command { title } => {
                let files = self.mcp_caught.take().map(|c| c.files).unwrap_or_default();
                if files.is_empty() {
                    return Some(Ok(Value::String(format!(
                        "\"{title}\" ran, and changed nothing in the text."
                    ))));
                }
                self.propose_server_edits(title.clone(), files)
            }
            Question::Actions { version } => {
                let actions = lsp::parse_code_actions(result);
                let list: Vec<Value> = actions
                    .iter()
                    .enumerate()
                    .map(|(n, action)| json!({ "number": n + 1, "title": action.title }))
                    .collect();
                self.mcp_actions = Some(OfferedActions {
                    server: server.to_string(),
                    version: *version,
                    actions,
                });
                if list.is_empty() {
                    return Some(Ok(Value::String(
                        "The language server offers nothing to do there.".to_string(),
                    )));
                }
                Ok(json!({
                    "actions": list,
                    "note": "apply_code_action with a number shows that action's change to the user.",
                }))
            }
            _ => return None,
        })
    }

    /// `apply_code_action`: propose the change of an action the server
    /// offered last.
    pub(super) fn mcp_apply_action(&mut self, arguments: &Value) -> Result<Applied, String> {
        let number = line_argument(arguments, "number")?;
        let Some(offered) = self.mcp_actions.as_ref() else {
            return Err("Ask for the code actions first.".to_string());
        };
        if !self.still(offered.version) {
            return Err("The text changed since; ask for the code actions again.".to_string());
        }
        if !self.lsp_clients.contains_key(&offered.server) {
            return Err("The language server has stopped.".to_string());
        }
        let action = offered
            .actions
            .get(number)
            .ok_or_else(|| format!("There is no action {}.", number + 1))?;
        if action.edits.is_empty() {
            let Some((command, command_arguments)) = action.command.clone() else {
                return Err(format!("\"{}\" does nothing.", action.title));
            };
            if self.mcp_caught.is_some() {
                return Err(
                    "Another code action's command is still running; try again.".to_string()
                );
            }
            let (title, server) = (action.title.clone(), offered.server.clone());
            let id = self
                .lsp_clients
                .get_mut(&server)
                .and_then(|client| client.execute_command(&command, &command_arguments))
                .ok_or("The language server has stopped.")?;
            self.mcp_caught = Some(Caught {
                server: server.clone(),
                files: Vec::new(),
            });
            let question = Question::Command { title };
            return Ok(Applied::Running {
                server,
                id,
                question,
            });
        }
        let (title, edits) = (action.title.clone(), action.edits.clone());
        self.propose_server_edits(title, edits).map(Applied::Now)
    }

    /// The server asks for changes to be made: while it runs a command
    /// for an agent, they are caught, to be proposed (and the server is
    /// told they were not made). Returns the answer for the server, or
    /// `None` if they are not caught.
    pub(crate) fn catch_edits(&mut self, server: &str, params: &Value) -> Option<Value> {
        let caught = self.mcp_caught.as_mut().filter(|c| c.server == server)?;
        caught
            .files
            .extend(lsp::parse_workspace_edit(&params["edit"]));
        Some(json!({
            "applied": false,
            "failureReason": "held for the user's review in the editor",
        }))
    }

    /// Propose a server's edits, file by file (as URIs): each file's whole
    /// new text, as the edits make it of the text the editor holds.
    fn propose_server_edits(
        &mut self,
        summary: String,
        files: Vec<(String, Vec<TextEdit>)>,
    ) -> Result<Value, String> {
        let mut proposed = Vec::new();
        for (uri, edits) in files {
            let path = lsp::uri_to_path(&uri).ok_or_else(|| format!("{uri} is not a file"))?;
            let (old, _) = self.current_text(&path)?;
            let new = apply_text_edits(&old, &edits);
            if new != old {
                proposed.push(ProposedFile {
                    path,
                    edits: edits_between(&old, &new),
                });
            }
        }
        if proposed.is_empty() {
            return Ok(Value::String(
                "Nothing would change: the text is already that way.".to_string(),
            ));
        }
        let count = proposed.len();
        let id = self.propose(summary, proposed)?;
        Ok(shown(id, count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_is_told_how_to_learn_the_decision() {
        let text = shown(4, 2);
        let text = text.as_str().unwrap();
        assert!(text.starts_with("Proposal 4 (2 files)"), "{text}");
        assert!(text.contains("proposal_status with id 4"), "{text}");
        assert!(shown(1, 1).as_str().unwrap().contains("(1 file)"));
    }
}
