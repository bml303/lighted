//! The language servers of Vue and Astro, which do not start by just
//! running them.
//!
//! **Both** use a TypeScript they do not bring along: the project's own,
//! or the one installed next to the server. They load its library, which
//! TypeScript has up to version 6 (7 is a program of its own).
//!
//! **Astro's** is told where it is when it starts, and that is all.
//!
//! **Vue's** does the template's HTML and the styles, and leaves all that
//! takes types (the script, and the expressions in the template) to
//! TypeScript's server with a plugin of Vue's. It also has questions for
//! that server itself, which the editor is to pass on. lighted has one
//! server per document, so a thread stands between (`Pair`): to lighted
//! it is one server, which asks both and puts their answers together.
//!
//! **TypeScript's** gets the plugin in a Vue project too: without it, it
//! finds no module in a `.vue` file that a script imports.

use std::collections::HashMap;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Sender, channel};

use serde_json::{Value, json};

use crate::lsp::{self, Incoming, LspClient, StartFailure};

/// Start the language server `program`, as `LspClient::spawn` does, with
/// what Vue's and Astro's need. `NotInstalled` if it, or something it
/// needs, is not installed.
pub(crate) fn start(
    program: &str,
    args: &[&str],
    root_uri: &str,
    wake: Box<dyn Fn() + Send>,
) -> Result<LspClient, StartFailure> {
    prepare_and_start(program, args, root_uri, wake).unwrap_or(Err(StartFailure::NotInstalled))
}

/// `start`'s work: `None` when something the server needs is missing.
fn prepare_and_start(
    program: &str,
    args: &[&str],
    root_uri: &str,
    wake: Box<dyn Fn() + Send>,
) -> Option<Result<LspClient, StartFailure>> {
    let name = Path::new(program).file_stem()?.to_str()?;
    let root = lsp::uri_to_path(root_uri)?;
    let options = match name {
        "astro-ls" => {
            let file = crate::platform::locate(program)?;
            json!({ "typescript": { "tsdk": typescript_library(&root, &file)? } })
        }
        "vue-language-server" => {
            let file = crate::platform::locate(program)?;
            let options = json!({ "plugins": [vue_plugin(&file)?] });
            let library = format!("--tsdk={}", typescript_library(&root, &file)?);
            let mut args = args.to_vec();
            if !args.iter().any(|arg| arg.starts_with("--tsdk")) {
                args.push(&library);
            }
            let typescript = run("typescript-language-server", &["--stdio"])?;
            let Some(vue) = run(program, &args) else {
                stop(typescript);
                return None;
            };
            return start_pair(vue, typescript, options, root_uri, wake);
        }
        "typescript-language-server" if in_node_modules(&root, "vue/package.json").is_some() => {
            let plugin = crate::platform::locate("vue-language-server");
            match plugin.and_then(|file| vue_plugin(&file)) {
                Some(plugin) => json!({ "plugins": [plugin] }),
                None => Value::Null,
            }
        }
        _ => Value::Null,
    };
    Some(LspClient::spawn(program, args, options, root_uri, wake))
}

/// The folder with TypeScript's library: the one of the project at
/// `root`, or else the one installed next to the server `file`.
fn typescript_library(root: &Path, file: &Path) -> Option<String> {
    let library =
        in_node_modules(root, TYPESCRIPT).or_else(|| in_node_modules(file, TYPESCRIPT))?;
    Some(library.parent()?.to_str()?.to_string())
}

/// What TypeScript's server is to be told of Vue's plugin for it, which
/// comes with Vue's server, `file`: it looks for it from there.
fn vue_plugin(file: &Path) -> Option<Value> {
    let package = in_node_modules(file, "@vue/language-server/package.json")?;
    Some(json!({
        "name": "@vue/typescript-plugin",
        "location": package.parent()?.to_str()?,
        "languages": ["vue"],
    }))
}

/// What is loaded of TypeScript, in a `node_modules`.
const TYPESCRIPT: &str = "typescript/lib/typescript.js";

/// `file` of a package, as a script at `from` finds it: in the
/// `node_modules` of a folder `from` is in, the nearest that has it.
fn in_node_modules(from: &Path, file: &str) -> Option<PathBuf> {
    from.ancestors()
        .map(|dir| dir.join("node_modules").join(file))
        .find(|path| path.is_file())
}

fn run(program: &str, args: &[&str]) -> Option<Child> {
    crate::platform::command(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

fn stop(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Who a message is from, or for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Peer {
    Editor,
    Vue,
    TypeScript,
}

/// Put a thread between lighted and the two servers. It ends, and they
/// with it, when lighted lets go of the client or either of them exits.
fn start_pair(
    mut vue: Child,
    mut typescript: Child,
    options: Value,
    root_uri: &str,
    wake: Box<dyn Fn() + Send>,
) -> Option<Result<LspClient, StartFailure>> {
    let (input, to_pair) = std::io::pipe().ok()?;
    let (from_pair, output) = std::io::pipe().ok()?;
    let (tx, messages) = channel();
    read_from(Peer::Editor, input, tx.clone());
    read_from(Peer::Vue, vue.stdout.take()?, tx.clone());
    read_from(Peer::TypeScript, typescript.stdout.take()?, tx);
    let editor = crate::writer::start(output);
    let to_vue = crate::writer::start(vue.stdin.take()?);
    let to_typescript = crate::writer::start(typescript.stdin.take()?);
    std::thread::Builder::new()
        .name("vue-servers".into())
        .spawn(move || {
            let mut pair = Pair::new(options);
            while let Ok((from, Some(message))) = messages.recv() {
                let end = from == Peer::Editor && message["method"] == "exit";
                for (to, message) in pair.pass_on(from, message) {
                    let writer = match to {
                        Peer::Editor => &editor,
                        Peer::Vue => &to_vue,
                        Peer::TypeScript => &to_typescript,
                    };
                    // (One that no longer reads has exited: its output
                    // ends too, and with it this loop.)
                    let _ = writer.send(lsp::frame(&message));
                }
                if end {
                    break;
                }
            }
            stop(vue);
            stop(typescript);
        })
        .ok()?;
    Some(LspClient::connect(
        from_pair,
        to_pair,
        None,
        Value::Null,
        root_uri,
        wake,
    ))
}

/// Read messages from `input` on a thread; `None` is its end.
fn read_from(
    peer: Peer,
    input: impl std::io::Read + Send + 'static,
    tx: Sender<(Peer, Option<Value>)>,
) {
    std::thread::spawn(move || {
        let mut input = BufReader::new(input);
        loop {
            let message = match lsp::read_message(&mut input) {
                Incoming::Message(message) => Some(message),
                Incoming::Unreadable => continue,
                Incoming::End => None,
            };
            let end = message.is_none();
            if tx.send((peer, message)).is_err() || end {
                return;
            }
        }
    });
}

/// Two servers as one: which message goes where, and what becomes of the
/// answers.
struct Pair {
    /// What TypeScript's server is given when it starts.
    options: Value,
    /// Requests get ids of their own: the next one.
    next_id: i64,
    /// The editor's questions not answered yet.
    questions: HashMap<i64, Question>,
    /// What an answer of a server's, by the id it carries, is for.
    asked: HashMap<i64, Asked>,
    /// What the servers asked the editor: who, and by which id.
    requests: HashMap<i64, (Peer, Value)>,
    /// The problems each reported in a document, by its URI (TypeScript's
    /// first): the editor is always sent those of both.
    problems: HashMap<String, [Vec<Value>; 2]>,
    /// The characters after which each wants to be asked for completions.
    triggers: Vec<(Peer, Value)>,
}

struct Question {
    /// Its id, and what it asks.
    id: Value,
    method: String,
    /// The answers there are, and how many there will be. (TypeScript's
    /// goes first.)
    answers: Vec<(Peer, Value)>,
    expected: usize,
}

enum Asked {
    /// The editor's question, by its number.
    Editor(i64),
    /// One of Vue's server, by its id, for TypeScript's.
    Vue(Value),
}

impl Pair {
    fn new(options: Value) -> Self {
        Self {
            options,
            next_id: 1,
            questions: HashMap::new(),
            asked: HashMap::new(),
            requests: HashMap::new(),
            problems: HashMap::new(),
            triggers: Vec::new(),
        }
    }

    fn new_id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    /// What to send, and to whom, now that `message` came from `from`.
    fn pass_on(&mut self, from: Peer, message: Value) -> Vec<(Peer, Value)> {
        let is = |key: &str| message.get(key).is_some();
        match (from, is("id"), is("method")) {
            (Peer::Editor, true, true) => self.question(message),
            (Peer::Editor, true, false) => self.reply(message).into_iter().collect(),
            (Peer::Editor, false, _) => vec![
                // (First TypeScript's: Vue's asks it about the document.)
                (Peer::TypeScript, message.clone()),
                (Peer::Vue, message),
            ],
            (_, true, true) => {
                let id = self.new_id();
                let mut message = message;
                let theirs = std::mem::replace(&mut message["id"], json!(id));
                self.requests.insert(id, (from, theirs));
                vec![(Peer::Editor, message)]
            }
            (_, true, false) => self.answer(from, message).into_iter().collect(),
            (_, false, _) => vec![self.notice(from, message)],
        }
    }

    /// The editor asks: one of the servers, or both.
    fn question(&mut self, message: Value) -> Vec<(Peer, Value)> {
        let method = message["method"].as_str().unwrap_or_default().to_string();
        let to: &[Peer] = match method.as_str() {
            // (The commands are TypeScript's, as are the actions that
            // name them. Vue's does not know the other two.)
            "workspace/executeCommand" | "workspace/symbol" | "textDocument/signatureHelp" => {
                &[Peer::TypeScript]
            }
            // (TypeScript's would format the script by its own rules.)
            "textDocument/formatting" | "textDocument/rangeFormatting" => &[Peer::Vue],
            _ => &[Peer::TypeScript, Peer::Vue],
        };
        // (After a character only one wants to be asked at, the other
        // would list all it knows.)
        let typed = &message["params"]["context"]["triggerCharacter"];
        let wants = |(_, triggers): &&(Peer, Value)| {
            triggers.as_array().is_some_and(|all| all.contains(typed))
        };
        let wanting: Vec<Peer> = self
            .triggers
            .iter()
            .filter(wants)
            .map(|(p, _)| *p)
            .collect();
        let to = if wanting.is_empty() { to } else { &wanting };

        let number = self.new_id();
        let mut out = Vec::new();
        for peer in to {
            let id = self.new_id();
            self.asked.insert(id, Asked::Editor(number));
            let mut message = message.clone();
            message["id"] = json!(id);
            if method == "initialize" && *peer == Peer::TypeScript {
                message["params"]["initializationOptions"] = self.options.clone();
            }
            out.push((*peer, message));
        }
        let question = Question {
            id: message["id"].clone(),
            method,
            answers: Vec::new(),
            expected: to.len(),
        };
        self.questions.insert(number, question);
        out
    }

    /// The editor answers what a server asked it.
    fn reply(&mut self, mut message: Value) -> Option<(Peer, Value)> {
        let (peer, id) = self.requests.remove(&message["id"].as_i64()?)?;
        message["id"] = id;
        Some((peer, message))
    }

    /// A server answers.
    fn answer(&mut self, from: Peer, message: Value) -> Option<(Peer, Value)> {
        let number = match self.asked.remove(&message["id"].as_i64()?)? {
            Asked::Editor(number) => number,
            Asked::Vue(id) => {
                // (An error too is an answer: Vue's server waits for one.)
                let answer = message["result"]["body"].clone();
                let params = json!([[id, answer]]);
                let notice =
                    json!({ "jsonrpc": "2.0", "method": "tsserver/response", "params": params });
                return Some((Peer::Vue, notice));
            }
        };
        let question = self.questions.get_mut(&number)?;
        if question.method == "initialize" {
            let completion = &message["result"]["capabilities"]["completionProvider"];
            let triggers = completion["triggerCharacters"].clone();
            self.triggers.push((from, triggers));
        }
        question.answers.push((from, message));
        if question.answers.len() < question.expected {
            return None;
        }
        let question = self.questions.remove(&number)?;
        Some((Peer::Editor, question.answered()))
    }

    /// A server says something.
    fn notice(&mut self, from: Peer, mut message: Value) -> (Peer, Value) {
        match message["method"].as_str() {
            Some("tsserver/request") => {
                // (A list in the list of parameters.)
                let [id, command, arguments] = [0, 1, 2].map(|i| message["params"][0][i].clone());
                let number = self.new_id();
                self.asked.insert(number, Asked::Vue(id));
                let request = json!({
                    "jsonrpc": "2.0",
                    "id": number,
                    "method": "workspace/executeCommand",
                    "params": {
                        "command": "typescript.tsserverRequest",
                        "arguments": [command, arguments],
                    },
                });
                (Peer::TypeScript, request)
            }
            Some("textDocument/publishDiagnostics") => {
                let params = &mut message["params"];
                let uri = params["uri"].as_str().unwrap_or_default().to_string();
                let of = self.problems.entry(uri.clone()).or_default();
                of[usize::from(from == Peer::Vue)] = list(params["diagnostics"].take());
                params["diagnostics"] = of.concat().into();
                if of.iter().all(Vec::is_empty) {
                    self.problems.remove(&uri);
                }
                (Peer::Editor, message)
            }
            _ => (Peer::Editor, message),
        }
    }
}

impl Question {
    /// The answer to it, made of those of the servers.
    fn answered(mut self) -> Value {
        self.answers.sort_by_key(|(peer, _)| *peer == Peer::Vue);
        let mut errors = Vec::new();
        let mut results = Vec::new();
        for (_, mut message) in self.answers {
            match message.get("error") {
                Some(error) => errors.push(error.clone()),
                None => results.push(message["result"].take()),
            }
        }
        // Without both there is no server; otherwise an error is only
        // worth telling if nobody knows better.
        let silent = results.iter().all(Value::is_null);
        if let Some(error) = errors.into_iter().next()
            && (silent || self.method == "initialize")
        {
            return json!({ "jsonrpc": "2.0", "id": self.id, "error": error });
        }
        let result = if self.method == "initialize" {
            json!({ "capabilities": both_can(&results) })
        } else {
            results.into_iter().reduce(join).unwrap_or(Value::Null)
        };
        json!({ "jsonrpc": "2.0", "id": self.id, "result": result })
    }
}

/// Two answers as one: lists (of places, symbols, completions …) one
/// after the other, and of what there can only be one of (a hover, the
/// changes of a rename) the first there is.
fn join(a: Value, b: Value) -> Value {
    let is_list = |v: &Value| v.is_array() || v["items"].is_array();
    if b.is_null() || (is_list(&a) && !is_list(&b)) {
        return a;
    }
    if a.is_null() || (is_list(&b) && !is_list(&a)) {
        return b;
    }
    if !is_list(&a) {
        return a;
    }
    // (Completions come as a list, or as an object with one in it.)
    let in_object = a.is_object() || b.is_object();
    let incomplete = [&a, &b].iter().any(|v| v["isIncomplete"] == true);
    let mut items = list(a);
    items.extend(list(b));
    if in_object {
        json!({ "isIncomplete": incomplete, "items": items })
    } else {
        items.into()
    }
}

/// The entries of a list, or of an object's `items`.
fn list(value: Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items,
        Value::Object(mut object) => object.remove("items").map(list).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// What two servers can do together, from what they said when they
/// started: as much of it as lighted looks at.
fn both_can(results: &[Value]) -> Value {
    let of = |provider: &'static str| results.iter().map(move |r| &r["capabilities"][provider]);
    let characters = |provider: &'static str, key: &str| {
        let mut all: Vec<Value> = Vec::new();
        for character in of(provider).flat_map(|p| p[key].as_array()).flatten() {
            if !all.contains(character) {
                all.push(character.clone());
            }
        }
        all
    };
    let any = |provider: &'static str| of(provider).any(|p| p.is_object() || *p == true);
    // Edits as ranges only if both take them (2), else the whole text.
    let sync = if results.iter().all(lsp::wants_incremental_sync) {
        2
    } else {
        1
    };
    json!({
        "textDocumentSync": sync,
        "completionProvider": {
            "triggerCharacters": characters("completionProvider", "triggerCharacters"),
        },
        "signatureHelpProvider": {
            "triggerCharacters": characters("signatureHelpProvider", "triggerCharacters"),
            "retriggerCharacters": characters("signatureHelpProvider", "retriggerCharacters"),
        },
        "inlayHintProvider": any("inlayHintProvider"),
        "documentRangeFormattingProvider": any("documentRangeFormattingProvider"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> Pair {
        Pair::new(json!({ "plugins": ["p"] }))
    }

    /// Ask `pair` for `method`, and answer with `vue` and `typescript`
    /// (`result` or `error`, with its value), Vue's first.
    fn ask(method: &str, vue: (&str, Value), typescript: (&str, Value)) -> Value {
        let mut pair = pair();
        let request = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": {} });
        let sent = pair.pass_on(Peer::Editor, request);
        assert_eq!(sent.len(), 2);
        let mut last = Vec::new();
        for (peer, (key, value)) in [(Peer::Vue, vue), (Peer::TypeScript, typescript)] {
            assert_eq!(last, [], "answered with one of two");
            let (_, request) = sent.iter().find(|(to, _)| *to == peer).unwrap();
            let mut answer = json!({ "jsonrpc": "2.0", "id": request["id"] });
            answer[key] = value;
            last = pair.pass_on(peer, answer);
        }
        assert!(pair.questions.is_empty() && pair.asked.is_empty());
        let [(Peer::Editor, answer)] = last.as_slice() else {
            panic!("{last:?}");
        };
        assert_eq!(answer["id"], 7);
        answer.clone()
    }

    #[test]
    fn what_both_know_is_put_together() {
        let result = |v: Value| ("result", v);
        let error = || ("error", json!({ "message": "no" }));
        let answer = ask(
            "textDocument/references",
            result(json!([2])),
            result(json!([1])),
        );
        assert_eq!(answer["result"], json!([1, 2]));
        let items = json!({ "isIncomplete": true, "items": [2] });
        let answer = ask("textDocument/completion", result(items), result(json!([1])));
        let both = json!({ "isIncomplete": true, "items": [1, 2] });
        assert_eq!(answer["result"], both);
        // One of them knows, or neither.
        let hover = json!({ "contents": "x" });
        let answer = ask(
            "textDocument/hover",
            result(hover.clone()),
            result(Value::Null),
        );
        assert_eq!(answer["result"], hover);
        let answer = ask("textDocument/hover", result(hover.clone()), error());
        assert_eq!(answer["result"], hover);
        let answer = ask("textDocument/rename", result(Value::Null), error());
        assert_eq!(answer["error"]["message"], "no");
    }

    #[test]
    fn they_start_as_one() {
        let mut pair = pair();
        let request = json!({ "id": 1, "method": "initialize", "params": { "rootUri": "r" } });
        for (peer, request) in pair.pass_on(Peer::Editor, request) {
            let options = &request["params"]["initializationOptions"];
            let wanted = match peer {
                Peer::TypeScript => json!({ "plugins": ["p"] }),
                _ => Value::Null,
            };
            assert_eq!(*options, wanted);
            assert_eq!(request["params"]["rootUri"], "r");
        }
        let can = |sync: Value, triggers: Value| {
            let completion = json!({ "triggerCharacters": triggers });
            json!({ "capabilities": {
                "textDocumentSync": sync, "completionProvider": completion,
            } })
        };
        let vue = can(json!(2), json!(["<", "."]));
        let typescript = can(json!({ "change": 2 }), json!(["."]));
        let answer = ask(
            "initialize",
            ("result", vue.clone()),
            ("result", typescript),
        );
        let can_do = &answer["result"]["capabilities"];
        assert_eq!(can_do["textDocumentSync"], 2);
        assert_eq!(
            can_do["completionProvider"]["triggerCharacters"],
            json!([".", "<"])
        );
        assert_eq!(can_do["inlayHintProvider"], false);
        // One does not start: there is no server.
        let answer = ask("initialize", ("result", vue), ("error", json!({})));
        assert!(answer.get("error").is_some());
    }

    #[test]
    fn completions_are_asked_of_who_wants_the_character() {
        let mut pair = pair();
        pair.triggers = vec![
            (Peer::Vue, json!(["<", "("])),
            (Peer::TypeScript, json!(["<", "."])),
        ];
        let mut asked = |context: Value| {
            let request = json!({
                "id": 1, "method": "textDocument/completion", "params": { "context": context },
            });
            let sent = pair.pass_on(Peer::Editor, request);
            let mut to: Vec<Peer> = sent.into_iter().map(|(to, _)| to).collect();
            to.sort_by_key(|to| *to == Peer::Vue);
            to
        };
        let mut typed = |c: &str| asked(json!({ "triggerKind": 2, "triggerCharacter": c }));
        assert_eq!(typed("("), [Peer::Vue]);
        assert_eq!(typed("."), [Peer::TypeScript]);
        assert_eq!(typed("<"), [Peer::TypeScript, Peer::Vue]);
        assert_eq!(asked(json!({ "triggerKind": 1 })).len(), 2);
    }

    #[test]
    fn vues_questions_go_to_typescript_and_back() {
        let mut pair = pair();
        let ask = json!({
            "method": "tsserver/request", "params": [[5, "_vue:projectInfo", { "file": "f" }]],
        });
        for (result, body) in [
            (
                json!({ "result": { "body": { "x": 1 } } }),
                json!({ "x": 1 }),
            ),
            (json!({ "error": {} }), Value::Null),
        ] {
            let sent = pair.pass_on(Peer::Vue, ask.clone());
            let [(Peer::TypeScript, request)] = sent.as_slice() else {
                panic!("{sent:?}");
            };
            assert_eq!(request["params"]["command"], "typescript.tsserverRequest");
            let arguments = &request["params"]["arguments"];
            assert_eq!(*arguments, json!(["_vue:projectInfo", { "file": "f" }]));
            let mut answer = result;
            answer["id"] = request["id"].clone();
            let sent = pair.pass_on(Peer::TypeScript, answer);
            let [(Peer::Vue, response)] = sent.as_slice() else {
                panic!("{sent:?}");
            };
            assert_eq!(response["method"], "tsserver/response");
            assert_eq!(response["params"], json!([[5, body]]));
        }
    }

    #[test]
    fn problems_are_those_of_both() {
        let mut pair = pair();
        let mut say = |from, problems: Value| {
            let params = json!({ "uri": "u", "version": 3, "diagnostics": problems });
            let notice = json!({ "method": "textDocument/publishDiagnostics", "params": params });
            let sent = pair.pass_on(from, notice);
            assert_eq!(sent[0].0, Peer::Editor);
            assert_eq!(sent[0].1["params"]["version"], 3);
            sent[0].1["params"]["diagnostics"].clone()
        };
        assert_eq!(say(Peer::Vue, json!(["v"])), json!(["v"]));
        assert_eq!(say(Peer::TypeScript, json!(["t"])), json!(["t", "v"]));
        assert_eq!(say(Peer::Vue, json!([])), json!(["t"]));
        assert_eq!(say(Peer::TypeScript, json!([])), json!([]));
        assert!(pair.problems.is_empty());
    }

    #[test]
    fn what_a_server_asks_the_editor_is_answered_to_it() {
        let mut pair = pair();
        // Both by the same id: theirs to choose.
        let request = json!({ "id": 0, "method": "workspace/applyEdit", "params": {} });
        let vue = pair.pass_on(Peer::Vue, request.clone());
        let typescript = pair.pass_on(Peer::TypeScript, request);
        for (sent, to) in [(typescript, Peer::TypeScript), (vue, Peer::Vue)] {
            let answer = json!({ "id": sent[0].1["id"], "result": { "applied": true } });
            let answer = pair.pass_on(Peer::Editor, answer);
            assert_eq!(answer.len(), 1);
            assert_eq!(answer[0].0, to);
            assert_eq!(answer[0].1["id"], 0);
        }
        // What the editor says goes to both, TypeScript's first.
        let open = json!({ "method": "textDocument/didOpen", "params": {} });
        let to: Vec<Peer> = pair
            .pass_on(Peer::Editor, open)
            .into_iter()
            .map(|(to, _)| to)
            .collect();
        assert_eq!(to, [Peer::TypeScript, Peer::Vue]);
    }

    #[test]
    fn packages_are_found_from_the_project_or_the_server() {
        let dir = std::env::temp_dir().join(format!("lighted-modules-{}", std::process::id()));
        let put = |path: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        let library = |root: &str| {
            let server = dir.join("npm/node_modules/@vue/language-server/bin/server.js");
            let found = typescript_library(&dir.join(root), &server)?;
            let found = Path::new(&found).strip_prefix(&dir).unwrap().to_path_buf();
            Some(found.iter().next()?.to_str()?.to_string())
        };
        assert_eq!(library("app/web"), None);
        put("npm/node_modules/typescript/lib/typescript.js");
        assert_eq!(library("app/web").as_deref(), Some("npm"));
        // One without the library (7) does not count; one further up does.
        put("app/web/node_modules/typescript/lib/tsc.js");
        assert_eq!(library("app/web").as_deref(), Some("npm"));
        put("app/node_modules/typescript/lib/typescript.js");
        assert_eq!(library("app/web").as_deref(), Some("app"));

        // (On Windows the server is a script next to `node_modules`.)
        put("npm/node_modules/@vue/language-server/package.json");
        let plugin = vue_plugin(&dir.join("npm/vue-language-server.cmd")).unwrap();
        let place = dir.join("npm/node_modules/@vue/language-server");
        assert_eq!(Path::new(plugin["location"].as_str().unwrap()), place);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The real ones. They are to be on the PATH, with TypeScript 6 (see
    /// `language::install_hint`).
    #[test]
    #[ignore]
    fn vues_and_astros_servers_answer() {
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("lighted-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = crate::platform::canonicalize(&dir).unwrap();
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        std::fs::write(dir.join("tsconfig.json"), "{}").unwrap();
        let vue = "<script setup lang=\"ts\">\nconst count: number = \"x\";\n</script>\n\
                   <template><p>{{ count }}</p></template>\n<style>\np { color: red; }\n</style>\n";
        let astro = "---\nconst count: number = \"x\";\n---\n\
                     <p>{count}</p>\n<style>\np { color: red; }\n</style>\n";
        for (program, name, text, count, color) in [
            ("vue-language-server", "a.vue", vue, (1, 8), (5, 5)),
            ("astro-ls", "a.astro", astro, (1, 8), (5, 5)),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, text).unwrap();
            let uri = lsp::path_to_uri(&file);
            let root = lsp::path_to_uri(&dir);
            let mut client =
                start(program, &["--stdio"], &root, Box::new(|| {})).expect("the server");
            client.did_open(&uri, name.split_once('.').unwrap().1, text);
            let deadline = Instant::now() + Duration::from_secs(30);
            let problem = loop {
                assert!(Instant::now() < deadline, "{name}: no problem reported");
                let said = client.drain().into_iter().find_map(|message| {
                    let list = lsp::parse_diagnostics(&message["params"]);
                    list.into_iter().find(|d| d.severity == 1)
                });
                match said {
                    Some(problem) => break problem,
                    None => std::thread::sleep(Duration::from_millis(50)),
                }
            };
            assert_eq!(problem.start_line, 1, "{name}: {problem:?}");
            let mut hover = |(line, character): (usize, usize)| {
                let id = client.hover(&uri, line, character).unwrap();
                let answer = client.wait_for(id, Duration::from_secs(10));
                let answer = answer.expect("an answer");
                lsp::parse_hover(&answer["result"])
                    .unwrap_or_else(|| panic!("{name}: {answer}"))
                    .markdown
            };
            let of_count = hover(count);
            assert!(of_count.contains("count: number"), "{name}: {of_count}");
            let of_color = hover(color);
            assert!(of_color.contains("color"), "{name}: {of_color}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
