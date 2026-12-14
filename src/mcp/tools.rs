//! The tools an agent is offered, as MCP describes them: a name, what the
//! tool is for, and the arguments it takes (a JSON schema). The editor
//! runs them (`app::mcp`); the bridge lists them.

use serde_json::{Value, json};

/// What the server tells the agent about itself when it connects.
pub(crate) const INSTRUCTIONS: &str = "\
lighted is the code editor the user has open on this project. These tools \
show what it knows that the files on disk do not: what the user is looking \
at, changes they have not saved yet, and the answers of the language servers \
it runs.

- When the user says \"this\", \"here\" or \"the selection\", call editor_state \
to see the active file, the cursor and the selected text.
- Before changing a file, check editor_state for documents with unsaved \
changes. lighted reloads a file that changes on disk, but not while the user \
has unsaved changes in it: editing such a file on disk leaves two versions. \
To change such a file, use propose_change: the change goes into the user's \
version once they accept it. Read that version with read_buffer.
- propose_change also suits any change the user wants to review before it \
is made, or asks to see in the editor. It shows the change as a diff; the \
user accepts or rejects it there. proposal_status tells you which, and can \
wait for it.
- For where something is defined or used, its type, or the current errors, \
the language-server tools (definition, references, hover, diagnostics, \
symbols) are more accurate than searching the text, and need no build.
- To rename a symbol, format a file or apply a fix the server offers \
(code_actions), use rename_symbol, format_document and apply_code_action: \
the server works out the change, and the user reviews it like a \
propose_change.
- To ask the user something about what they see in the editor, ask_user \
asks there, without taking the keyboard from them.
- run_in_terminal runs a command in the editor's terminal, once the user \
allows it, for when they should see it run (building, running their \
program). It returns the output and exit status.
- A <channel source=\"lighted\"> message is the user sending you something \
from the editor (Alt+S): their selection, with its file and lines, and a \
note. Take it as a message from them.
- When the user mentions an error they just saw or a command they ran, \
terminal_output shows the editor's integrated terminal.
- show_in_editor opens a file at a place, or selects a range, for the user \
to see. Use it when they ask to be shown something; it moves their view. \
Apart from it and the tools that propose changes, the tools change nothing.

Lines and columns are 1-based; columns count characters. Positions refer to \
the text as the editor holds it, which can differ from the disk when a file \
has unsaved changes.";

/// The schema of a tool taking a file and a place in it.
fn at_position() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
            "line": { "type": "integer", "minimum": 1, "description": "1-based line." },
            "column": { "type": "integer", "minimum": 1, "description": "1-based column, in characters." },
        },
        "required": ["path", "line", "column"],
    })
}

/// Every tool, as `tools/list` gives them.
pub(crate) fn list() -> Vec<Value> {
    let read_only = json!({ "readOnlyHint": true, "openWorldHint": false });
    let tool = |name: &str, title: &str, description: &str, schema: Value| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": schema,
            "annotations": read_only,
        })
    };
    // (Changes what the editor shows, not any text.)
    let shows = json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false,
    });
    // (Changes text, but only once the user accepts.)
    let proposes = json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": false,
    });
    vec![
        json!({
            "name": "propose_change",
            "title": "Propose a change for review",
            "description": "Show the user a change to one or more files as a diff in the \
                editor, for them to accept or reject. Each edit replaces an old_text, \
                which must occur exactly once in the file, with a new_text; edits to the \
                same file apply in order. The old text is the file as the editor holds \
                it, unsaved changes included. For a new file, give an empty old_text. \
                Returns at once with the proposal's id; proposal_status gives the \
                user's decision. Accepted changes go into the open document (saved if \
                it had no unsaved changes) or, for a file that is not open, onto disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "summary": { "type": "string", "description": "What the change does, in a few words, for the user." },
                    "edits": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
                                "old_text": { "type": "string", "description": "The text to replace, exactly as it is; it must occur once. Empty for a new or empty file." },
                                "new_text": { "type": "string", "description": "What replaces it." },
                            },
                            "required": ["path", "old_text", "new_text"],
                        },
                    },
                },
                "required": ["summary", "edits"],
            },
            "annotations": proposes.clone(),
        }),
        tool(
            "proposal_status",
            "Decision on a proposed change",
            "Whether the user accepted or rejected a change shown with \
             propose_change: \"accepted\" (with what became of each file), \
             \"rejected\" (with why), or \"pending\". With wait_seconds, waits up \
             to that long for the decision.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "minimum": 1, "description": "The id propose_change returned." },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 25, "description": "How long to wait for a decision, at most 25. Default: 0 (answer at once)." },
                },
                "required": ["id"],
            }),
        ),
        json!({
            "name": "show_in_editor",
            "title": "Show in the editor",
            "description": "Show the user a place in a file: open it in the editor (in a \
                preliminary tab, if it was not open) and put the cursor there, or select \
                a range. Use it when the user asks to be shown something, or to point at \
                what you are explaining; it moves their view, so not otherwise. Alt+- \
                takes them back to where they were.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file (absolute, or relative to the current directory), or the title of an untitled document." },
                    "line": { "type": "integer", "minimum": 1, "description": "1-based line." },
                    "column": { "type": "integer", "minimum": 1, "description": "1-based column, in characters. Default: 1." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "To select a range: its last line (1-based)." },
                    "end_column": { "type": "integer", "minimum": 1, "description": "To select a range: the column just after it ends (1-based, in characters). Default: the end of end_line." },
                },
                "required": ["path", "line"],
            },
            "annotations": shows,
        }),
        tool(
            "editor_state",
            "Editor state",
            "What the user has open in the editor: the project folder, the active \
             document with its cursor, selection (with the selected text) and the \
             lines in view, the panes, and every open document with whether it has \
             unsaved changes and how many errors and warnings it has. Text the user \
             selected in the terminal is in terminal_selection.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool(
            "read_buffer",
            "Read an open document",
            "The text of a document as the editor holds it, unsaved changes \
             included, with line numbers. Only for documents open in the editor; \
             an untitled one is named by its title as editor_state gives it.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file (absolute, or relative to the current directory), or the title of an untitled document." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "First line to give (1-based). Default: 1." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Last line to give (1-based, inclusive). Default: the last." },
                },
                "required": ["path"],
            }),
        ),
        tool(
            "diagnostics",
            "Diagnostics",
            "The errors, warnings and hints the language servers report, for one \
             file or for every file they have reported on (open in the editor or \
             not). For a document with unsaved changes they are about the \
             editor's text.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Only this file. Default: every file." },
                    "min_severity": { "type": "string", "enum": ["error", "warning", "info", "hint"], "description": "Leave out what is less severe. Default: hint (everything)." },
                },
            }),
        ),
        tool(
            "hover",
            "Hover",
            "What the language server says about the symbol at a position: its \
             type or signature, and its documentation (Markdown).",
            at_position(),
        ),
        tool(
            "definition",
            "Go to definition",
            "Where the symbol at a position is defined, with the text of each line.",
            at_position(),
        ),
        tool(
            "references",
            "Find references",
            "Every place the symbol at a position is used, its definition \
             included, with the text of each line.",
            at_position(),
        ),
        tool(
            "document_symbols",
            "Document symbols",
            "What a file defines (functions, types, fields, …), with where, in the \
             language server's order; members come after what they belong to.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
                },
                "required": ["path"],
            }),
        ),
        tool(
            "terminal_output",
            "Terminal output",
            "The last lines of the editor's integrated terminal: what the user ran \
             there and what it printed, earlier output kept for scrolling back \
             included. Text only, without colors.",
            json!({
                "type": "object",
                "properties": {
                    "lines": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "How many lines, counted from the end. Default: 100." },
                },
            }),
        ),
        tool(
            "workspace_symbols",
            "Workspace symbols",
            "Symbols anywhere in the project whose name matches a query (as the \
             language server matches: usually fuzzily), with where they are.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "The name, or part of it." },
                    "path": { "type": "string", "description": "A file of the language to search (its server is asked). Default: the active document." },
                },
                "required": ["query"],
            }),
        ),
        json!({
            "name": "ask_user",
            "title": "Ask the user in the editor",
            "description": "Ask the user a question in the editor's window, about what they \
                see there: which of these, may I go ahead, what should this be called. \
                It waits in the status bar until they open it (the window asks for their \
                attention), so it does not interrupt their typing. With choices, they pick \
                one or type another answer. Waits up to wait_seconds for the answer; if it \
                has not come, returns the question's id for user_answer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "The question, short: its first line shows in the status bar." },
                    "choices": { "type": "array", "items": { "type": "string" }, "description": "Answers to offer. The user may still type another." },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 25, "description": "How long to wait for the answer, at most 25. Default: 25." },
                },
                "required": ["question"],
            },
            "annotations": {
                "readOnlyHint": true,
                "openWorldHint": false,
            },
        }),
        tool(
            "user_answer",
            "The user's answer",
            "The answer to a question ask_user returned an id for: \"answered\" with \
             the answer, \"pending\", or \"unanswered\" if it waited too long (half \
             an hour). With wait_seconds, waits up to that long for it.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "minimum": 1, "description": "The id ask_user returned." },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 25, "description": "How long to wait for the answer, at most 25. Default: 0 (answer at once)." },
                },
                "required": ["id"],
            }),
        ),
        json!({
            "name": "run_in_terminal",
            "title": "Run a command in the editor's terminal",
            "description": "Run a shell command in the editor's integrated terminal, where \
                the user sees it run, in their shell and environment. It runs only once \
                the user allows it (they are asked in the editor; they may allow every \
                command until the editor closes, or refuse with a reason), and only on \
                an empty prompt: not while a program runs there or the user is typing. \
                Returns the exit status and output (its last 500 lines) once it ends, \
                within wait_seconds; otherwise the command's id for command_status. \
                Use it when the user should see the command, e.g. building or running \
                what they work on; run your own quick checks yourself. One line of \
                at most 1000 characters, no trailing comment.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "The command line, as typed at the shell's prompt." },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 25, "description": "How long to wait for it to end, at most 25. Default: 25." },
                },
                "required": ["command"],
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": true,
            },
        }),
        tool(
            "command_status",
            "State of a command run in the terminal",
            "How a command run_in_terminal returned an id for is doing: \"waiting for \
             permission\", \"not run\" (with why), \"running\" (with its output so \
             far) or \"finished\" (with its exit status and output). With \
             wait_seconds, waits up to that long for it to end.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "minimum": 1, "description": "The id run_in_terminal returned." },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 25, "description": "How long to wait, at most 25. Default: 0 (answer at once)." },
                },
                "required": ["id"],
            }),
        ),
        tool(
            "signature_help",
            "Signature of a call",
            "The signature of the function whose call a place is in the arguments \
             of, the parameter there, and what the server says about the function.",
            at_position(),
        ),
        json!({
            "name": "rename_symbol",
            "title": "Rename a symbol",
            "description": "Rename the symbol at a place everywhere it is used, as the \
                language server would, and show the change to the user for review, like \
                propose_change (proposal_status gives their decision). Nothing changes \
                until they accept it. More reliable than editing each use.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
                    "line": { "type": "integer", "minimum": 1, "description": "1-based line of the symbol (any use of it)." },
                    "column": { "type": "integer", "minimum": 1, "description": "1-based column, in characters, within its name." },
                    "new_name": { "type": "string", "description": "The new name." },
                },
                "required": ["path", "line", "column", "new_name"],
            },
            "annotations": proposes.clone(),
        }),
        json!({
            "name": "format_document",
            "title": "Format a document",
            "description": "Lay a file out as its language server formats it (for Rust, \
                rustfmt), or as lighted formats JSON, YAML and TOML itself, shown to the user for review \
                like propose_change. Says so if it is formatted already.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
                },
                "required": ["path"],
            },
            "annotations": proposes.clone(),
        }),
        tool(
            "code_actions",
            "Code actions offered",
            "The fixes and rewrites the language server offers at a place or for a \
             range (quick fixes for the problems reported there, refactorings), by \
             number. apply_code_action shows one to the user for review.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file: absolute, or relative to the current directory." },
                    "line": { "type": "integer", "minimum": 1, "description": "1-based line." },
                    "column": { "type": "integer", "minimum": 1, "description": "1-based column, in characters." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "For a range: its last line (1-based)." },
                    "end_column": { "type": "integer", "minimum": 1, "description": "For a range: the column just after it ends. Default: 1." },
                },
                "required": ["path", "line", "column"],
            }),
        ),
        json!({
            "name": "apply_code_action",
            "title": "Apply a code action",
            "description": "Show the change of one of the actions code_actions listed last \
                to the user for review, like propose_change. An action that runs a \
                command of the language server's own is run, and the changes the \
                command asks for are shown for review instead of made.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": { "type": "integer", "minimum": 1, "description": "The action's number, as code_actions gave it." },
                },
                "required": ["number"],
            },
            "annotations": proposes,
        }),
    ]
}

/// Is `name` one of the tools?
pub(crate) fn exists(name: &str) -> bool {
    list().iter().any(|tool| tool["name"] == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_described_completely() {
        let tools = list();
        let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names.len(), tools.len());
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len(), "names are unique");
        for tool in &tools {
            assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
            assert_eq!(tool["inputSchema"]["type"], "object");
            for required in tool["inputSchema"]["required"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let name = required.as_str().unwrap();
                assert!(
                    tool["inputSchema"]["properties"].get(name).is_some(),
                    "{} requires {name}, which it does not describe",
                    tool["name"]
                );
            }
        }
        assert!(exists("editor_state"));
        assert!(exists("show_in_editor"));
        // (lighted's own questions to its instances: not for agents.)
        assert!(!exists("describe"));
        assert!(!exists("come_forward"));
    }
}
