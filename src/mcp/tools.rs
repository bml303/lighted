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
Read the user's version with read_buffer, and say so before you change it.
- For where something is defined or used, its type, or the current errors, \
the language-server tools (definition, references, hover, diagnostics, \
symbols) are more accurate than searching the text, and need no build.
- When the user mentions an error they just saw or a command they ran, \
terminal_output shows the editor's integrated terminal.
- show_in_editor opens a file at a place, or selects a range, for the user \
to see. Use it when they ask to be shown something; it moves their view. \
The other tools change nothing.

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
    vec![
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
             unsaved changes and how many errors and warnings it has.",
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
        assert!(!exists("describe"));
    }
}
