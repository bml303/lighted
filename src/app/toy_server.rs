//! A language server for the scenarios (see `drive`): a thread of
//! lighted's own that speaks the protocol over two pipes, so that the
//! commands that ask a server can be tested where none is installed, and
//! get the same answers everywhere. (The real ones are tested by the
//! `rust_analyzer_*` tests of `crate::lsp`.)
//!
//! What it knows of Rust is little: a line that starts with `fn` defines
//! a function, a word with the same letters is the same symbol, `wrong` is
//! an error and `maybe` a warning. All of it is read from the text as it
//! was told of it: edits that reach it wrong make its answers wrong.
//!
//! It counts columns itself rather than with lighted's functions, whose
//! mistakes it would share.

use std::collections::BTreeMap;
use std::io::{BufReader, PipeReader, PipeWriter, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::lsp::{self, Incoming, LspClient, StartFailure};

/// Start one, as `LspClient::spawn` starts a program (an
/// `app::language::StartServer`).
pub(crate) fn start(
    _program: &str,
    _args: &[&str],
    root_uri: &str,
    wake: Box<dyn Fn() + Send>,
) -> Result<LspClient, StartFailure> {
    let failed = |why: &str| StartFailure::Failed(why.to_string());
    let (input, to_server) = std::io::pipe().map_err(|_| failed("has no pipe"))?;
    let (from_server, output) = std::io::pipe().map_err(|_| failed("has no pipe"))?;
    let server = Server {
        output,
        root: lsp::uri_to_path(root_uri).ok_or_else(|| failed("has no folder"))?,
        open: BTreeMap::new(),
        requests: 0,
    };
    std::thread::Builder::new()
        .name("toy-server".into())
        .spawn(move || server.serve(input))
        .map_err(|_| failed("has no thread"))?;
    LspClient::connect(from_server, to_server, None, Value::Null, root_uri, wake)
}

struct Server {
    output: PipeWriter,
    root: PathBuf,
    /// The documents it was told of, by URI: their version and text.
    open: BTreeMap<String, (i64, String)>,
    /// How many requests it has made of the editor.
    requests: i64,
}

/// A word in a file: its line, and where it starts and ends on it, in
/// bytes.
#[derive(Clone)]
struct Word {
    uri: String,
    line: usize,
    start: usize,
    end: usize,
    /// The whole line.
    text: String,
}

impl Word {
    fn name(&self) -> &str {
        &self.text[self.start..self.end]
    }

    fn range(&self) -> Value {
        let at = |byte| json!({ "line": self.line, "character": utf16(&self.text, byte) });
        json!({ "start": at(self.start), "end": at(self.end) })
    }

    fn location(&self) -> Value {
        json!({ "uri": self.uri, "range": self.range() })
    }

    fn replaced_by(&self, text: &str) -> Value {
        json!({ "range": self.range(), "newText": text })
    }

    /// Is it the name of a function where that is defined?
    fn is_definition(&self) -> bool {
        self.start == 3 && self.text.starts_with("fn ")
    }

    /// `fn name(a: i32) -> i32`, of a definition.
    fn signature(&self) -> &str {
        self.text.trim_end_matches(['{', '}', ' '])
    }

    /// `a: i32`, of a definition.
    fn parameters(&self) -> &str {
        let inside = self.text.split_once('(').map_or("", |(_, rest)| rest);
        inside.split_once(')').map_or(inside, |(inside, _)| inside)
    }
}

/// What the server says of a word by itself: how bad it is (1: an error,
/// 2: a warning), why, and what to write instead.
fn problem(name: &str) -> Option<(u8, &'static str, &'static str)> {
    match name {
        "wrong" => Some((1, "this is wrong", "right")),
        "maybe" => Some((2, "this is vague", "certainly")),
        _ => None,
    }
}

/// The column of byte `byte` of `line`, in UTF-16 units.
fn utf16(line: &str, byte: usize) -> usize {
    line[..byte].chars().map(char::len_utf16).sum()
}

/// The byte `position` (a line, and a column in UTF-16 units) is at.
fn offset(text: &str, position: &Value) -> usize {
    let number = |key: &str| position[key].as_u64().expect("a number") as usize;
    let start: usize = text
        .split_inclusive('\n')
        .take(number("line"))
        .map(str::len)
        .sum();
    let mut left = number("character");
    for (at, c) in text[start..].char_indices() {
        if left == 0 || c == '\n' {
            return start + at;
        }
        left = left.checked_sub(c.len_utf16()).expect("not inside of one");
    }
    text.len()
}

/// The words of a file.
fn words(uri: &str, text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let part_of_one = |c: char| c.is_alphanumeric() || c == '_';
    for (number, line) in text.lines().enumerate() {
        let mut end = 0;
        while let Some(start) = line[end..].find(part_of_one).map(|at| end + at) {
            end = line[start..]
                .find(|c| !part_of_one(c))
                .map_or(line.len(), |at| start + at);
            words.push(Word {
                uri: uri.to_string(),
                line: number,
                start,
                end,
                text: line.to_string(),
            });
        }
    }
    words
}

impl Server {
    /// Answer until the editor is gone, or says to exit.
    fn serve(mut self, input: PipeReader) {
        let mut input = BufReader::new(input);
        while let Incoming::Message(message) = lsp::read_message(&mut input) {
            let (method, params) = (message["method"].as_str(), &message["params"]);
            match (message.get("id"), method) {
                (Some(id), Some(method)) => {
                    let answer = match self.answer(method, params) {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                        Err(why) => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32803, "message": why },
                        }),
                    };
                    self.send(&answer);
                }
                (None, Some("exit")) => return,
                (None, Some(method)) => self.told(method, params),
                // (An answer to a request of its own.)
                _ => {}
            }
        }
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string();
        // (An error: the editor is gone, and so is the input.)
        let _ = write!(self.output, "Content-Length: {}\r\n\r\n{body}", body.len());
    }

    /// Something happened to a document.
    fn told(&mut self, method: &str, params: &Value) {
        let document = &params["textDocument"];
        let uri = document["uri"].as_str().unwrap_or_default().to_string();
        let version = document["version"].as_i64().unwrap_or_default();
        match method {
            "textDocument/didOpen" => {
                let text = document["text"].as_str().expect("the text").to_string();
                self.open.insert(uri, (version, text));
            }
            "textDocument/didChange" => {
                let known = self.open.get_mut(&uri).expect("an open document");
                assert!(version > known.0, "version {version} after {}", known.0);
                known.0 = version;
                for change in params["contentChanges"].as_array().expect("changes") {
                    let new = change["text"].as_str().expect("the text");
                    let range = match change.get("range") {
                        Some(range) => {
                            offset(&known.1, &range["start"])..offset(&known.1, &range["end"])
                        }
                        None => 0..known.1.len(),
                    };
                    known.1.replace_range(range, new);
                }
            }
            "textDocument/didClose" => {
                self.open.remove(&uri);
            }
            _ => return,
        }
        self.publish_problems();
    }

    /// The Rust files of the project, by URI: as they are in the editor,
    /// or else on the disk.
    fn files(&self) -> BTreeMap<String, String> {
        fn look(folder: &Path, files: &mut BTreeMap<String, String>) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    look(&path, files);
                } else if path.extension().is_some_and(|extension| extension == "rs")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    files.insert(lsp::path_to_uri(&path), text);
                }
            }
        }
        let mut files = BTreeMap::new();
        look(&self.root, &mut files);
        for (uri, (_, text)) in &self.open {
            files.insert(uri.clone(), text.clone());
        }
        files
    }

    /// The words of all of them.
    fn all_words(&self) -> Vec<Word> {
        let files = self.files();
        files
            .iter()
            .flat_map(|(uri, text)| words(uri, text))
            .collect()
    }

    fn definitions(&self) -> Vec<Word> {
        let mut words = self.all_words();
        words.retain(Word::is_definition);
        words
    }

    fn definition_of(&self, name: &str) -> Option<Word> {
        self.definitions().into_iter().find(|f| f.name() == name)
    }

    /// Say what is wrong in every file, the ones that are not open too.
    fn publish_problems(&mut self) {
        for (uri, text) in self.files() {
            let problems: Vec<Value> = words(&uri, &text)
                .iter()
                .filter_map(|word| {
                    let (severity, why, _) = problem(word.name())?;
                    Some(json!({ "range": word.range(), "severity": severity, "message": why }))
                })
                .collect();
            self.send(&json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": { "uri": uri, "diagnostics": problems },
            }));
        }
    }

    /// The text of the open document a request is about.
    fn text<'a>(&'a self, params: &Value) -> &'a str {
        let uri = params["textDocument"]["uri"].as_str().expect("a URI");
        &self.open.get(uri).expect("an open document").1
    }

    /// The word at `position` of the document a request is about.
    fn word_at(&self, params: &Value, position: &Value) -> Option<Word> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let text = self.text(params);
        let at = offset(text, position);
        let line = position["line"].as_u64()? as usize;
        let column = at - text[..at].rfind('\n').map_or(0, |end| end + 1);
        let mut words = words(uri, text).into_iter();
        words.find(|word| word.line == line && (word.start..=word.end).contains(&column))
    }

    /// The result of a request, or why there is none.
    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        let position = params.get("position");
        let word = position.and_then(|position| self.word_at(params, position));
        Ok(match method {
            "initialize" => json!({ "capabilities": {
                "textDocumentSync": 2,
                "completionProvider": {},
                "signatureHelpProvider": { "triggerCharacters": ["(", ","] },
                "documentFormattingProvider": true,
                "documentRangeFormattingProvider": true,
            } }),
            // Every function: the editor picks those that fit. One with
            // parameters is a snippet, with them to fill in.
            "textDocument/completion" => self
                .definitions()
                .iter()
                .map(|function| {
                    let (name, parameters) = (function.name(), function.parameters());
                    let mut item = json!({
                        "label": name,
                        "detail": function.signature(),
                        "insertText": format!("{name}()"),
                    });
                    if !parameters.is_empty() {
                        item["insertText"] = json!(format!("{name}(${{1:{parameters}}})$0"));
                        item["insertTextFormat"] = json!(2);
                    }
                    item
                })
                .collect(),
            "textDocument/hover" => word
                .and_then(|word| self.definition_of(word.name()))
                .map_or(Value::Null, |function| {
                    let code = format!("```rust\n{}\n```", function.signature());
                    json!({ "contents": { "kind": "markdown", "value": code } })
                }),
            "textDocument/definition" => word
                .and_then(|word| self.definition_of(word.name()))
                .map_or(Value::Null, |function| function.location()),
            "textDocument/references" => {
                let mut places = self.all_words();
                places.retain(|place| word.as_ref().is_some_and(|w| w.name() == place.name()));
                places.iter().map(Word::location).collect()
            }
            "textDocument/rename" => {
                let name = params["newName"].as_str().expect("a name");
                if name.starts_with(|c: char| c.is_numeric()) {
                    return Err(format!("{name} is not a name"));
                }
                let word = word.ok_or("there is no name here")?;
                let mut changes: BTreeMap<String, Vec<Value>> = BTreeMap::new();
                for place in self.all_words() {
                    if place.name() == word.name() {
                        let edits = changes.entry(place.uri.clone()).or_default();
                        edits.push(place.replaced_by(name));
                    }
                }
                json!({ "changes": changes })
            }
            "textDocument/signatureHelp" => self.signature(params),
            // Nothing is left at the ends of lines.
            "textDocument/formatting" | "textDocument/rangeFormatting" => {
                let text = self.text(params);
                if text.contains("fn (") {
                    return Err("a function has no name".to_string());
                }
                let line_of = |end: &str| params["range"][end]["line"].as_u64();
                let first = line_of("start").unwrap_or(0) as usize;
                let last = line_of("end").map_or(usize::MAX, |line| line as usize);
                text.lines()
                    .enumerate()
                    .filter(|(number, _)| (first..=last).contains(number))
                    .filter(|(_, line)| line.trim_end() != *line)
                    .map(|(number, line)| {
                        let at = |byte| json!({ "line": number, "character": utf16(line, byte) });
                        let range =
                            json!({ "start": at(line.trim_end().len()), "end": at(line.len()) });
                        json!({ "range": range, "newText": "" })
                    })
                    .collect()
            }
            "textDocument/codeAction" => self.actions(params),
            "textDocument/documentSymbol" => {
                let uri = params["textDocument"]["uri"].as_str().expect("a URI");
                words(uri, self.text(params))
                    .iter()
                    .filter(|word| word.is_definition())
                    .map(|function| {
                        json!({
                            "name": function.name(),
                            "kind": 12,
                            "range": function.range(),
                            "selectionRange": function.range(),
                        })
                    })
                    .collect()
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().expect("a query");
                self.definitions()
                    .iter()
                    .filter(|function| function.name().contains(query))
                    .map(|function| {
                        json!({
                            "name": function.name(),
                            "kind": 12,
                            "location": function.location(),
                        })
                    })
                    .collect()
            }
            "workspace/executeCommand" => {
                assert_eq!(params["command"], "shout");
                self.shout(&params["arguments"][0]);
                Value::Null
            }
            _ => return Err(format!("{method} is not known")),
        })
    }

    /// The function whose arguments a position is in, and which one.
    fn signature(&self, params: &Value) -> Value {
        let text = self.text(params);
        let before = &text[..offset(text, &params["position"])];
        let line = before.rsplit('\n').next().unwrap_or_default();
        // From the position back to the `(` that is not closed.
        let (mut closed, mut commas) = (0, 0);
        for (at, c) in line.char_indices().rev() {
            match c {
                ')' => closed += 1,
                '(' if closed > 0 => closed -= 1,
                ',' if closed == 0 => commas += 1,
                '(' => {
                    let called = words("", &line[..at]).pop();
                    let function = called.and_then(|word| self.definition_of(word.name()));
                    return function.map_or(Value::Null, |function| {
                        let parameters: Vec<Value> = function
                            .parameters()
                            .split(", ")
                            .map(|parameter| json!({ "label": parameter }))
                            .collect();
                        json!({
                            "signatures": [{
                                "label": function.signature(),
                                "parameters": parameters,
                            }],
                            "activeParameter": commas,
                        })
                    });
                }
                _ => {}
            }
        }
        Value::Null
    }

    /// What can be done about the problems the request names, with the
    /// change spelled out; and a command of the server's, for a word.
    fn actions(&self, params: &Value) -> Value {
        let uri = params["textDocument"]["uri"].as_str().expect("a URI");
        let mut actions = Vec::new();
        for found in params["context"]["diagnostics"].as_array().expect("a list") {
            let word = self.word_at(params, &found["range"]["start"]);
            let Some(word) = word else { continue };
            let Some((_, _, instead)) = problem(word.name()) else {
                continue;
            };
            actions.push(json!({
                "title": format!("Write {instead} for {}", word.name()),
                "kind": "quickfix",
                "edit": { "changes": { uri: [word.replaced_by(instead)] } },
            }));
        }
        if let Some(word) = self.word_at(params, &params["range"]["start"]) {
            actions.push(json!({
                "title": format!("Shout {}", word.name()),
                "command": {
                    "title": "Shout",
                    "command": "shout",
                    "arguments": [word.location()],
                },
            }));
        }
        Value::Array(actions)
    }

    /// The command `shout`: have the editor write the word at `place` in
    /// capitals.
    fn shout(&mut self, place: &Value) {
        let uri = place["uri"].as_str().expect("a URI");
        let (version, text) = self.open.get(uri).expect("an open document");
        let range = &place["range"];
        let word = &text[offset(text, &range["start"])..offset(text, &range["end"])];
        let edit = json!({ "range": range, "newText": word.to_uppercase() });
        let document = json!({ "uri": uri, "version": version });
        let changes = json!([{ "textDocument": document, "edits": [edit] }]);
        self.requests += 1;
        let request = json!({
            "jsonrpc": "2.0",
            "id": format!("toy-{}", self.requests),
            "method": "workspace/applyEdit",
            "params": { "edit": { "documentChanges": changes } },
        });
        self.send(&request);
    }
}
