//! "Send to Agent" (Alt+S): the selection, with its file and lines, and a
//! note, as a message to a coding agent — pushed into its session, not
//! waiting for it to ask (see `mcp::bridge`, which passes it on to Claude
//! Code as a channel message).
//!
//! The bridge listens with `channel_listen`, a call the window holds until
//! there is a message or a while has passed, and calls again. Messages are
//! numbered; a listener asks for those after the last it has seen, so one
//! sent between two calls is not lost. They are kept a little while, for
//! that.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::Application;
use crate::mcp::socket::Reply;
use crate::view::palette::PaletteMode;

/// How long a listener's call is held when there is nothing to send.
/// (Below the socket's 30 s for an answer.)
const LISTEN: Duration = Duration::from_secs(20);

/// How long a message is kept for a listener that is between two calls.
const KEPT: Duration = Duration::from_secs(60);

/// The most selected text sent, in characters.
const MAX_SELECTION: usize = 20_000;

pub(crate) struct Message {
    seq: u64,
    sent: Instant,
    content: String,
    meta: Value,
}

pub(crate) struct Listener {
    after: u64,
    reply: Reply,
    until: Instant,
}

impl Application {
    /// Alt+S: ask for a note to send with the selection.
    pub(crate) fn send_to_agent_prompt(&mut self) {
        let state = self.mcp_editor_state();
        let active = &state["active"];
        let what = match (active["selection"]["text"].as_str(), active.is_object()) {
            _ if self.terminal_pick().is_some() => {
                "\n  Enter sends what is selected in the terminal and this note to the agent"
                    .to_string()
            }
            (Some(_), _) => format!(
                "\n  Enter sends the selection ({}) and this note to the agent",
                place(active, &state)
            ),
            (None, true) => format!(
                "\n  Nothing is selected: Enter sends where the cursor is ({}) and this note",
                place(active, &state)
            ),
            (None, false) => "\n  Enter sends this note to the agent".to_string(),
        };
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::AgentNote { what }, String::new());
        }
    }

    /// Send `note`, with the selection or the cursor's place, to the agents
    /// listening.
    pub(crate) fn send_to_agent(&mut self, note: String) {
        let state = self.mcp_editor_state();
        let active = &state["active"];
        let mut content = note.trim().to_string();
        let mut meta = serde_json::Map::new();
        if let Some((program, text)) = self.terminal_pick() {
            let place = format!("the terminal (the {program} tab)");
            let shown: String = text.chars().take(MAX_SELECTION).collect();
            content.push_str(&format!(
                "\n\nSelected in {place}:\n```\n{}\n```",
                shown.trim_end_matches('\n')
            ));
            meta.insert("place".to_string(), json!(place));
        } else if active.is_object() {
            let place = place(active, &state);
            meta.insert("place".to_string(), json!(place));
            match active["selection"]["text"].as_str() {
                Some(text) => {
                    let shown: String = text.chars().take(MAX_SELECTION).collect();
                    let cut = if text.chars().count() > MAX_SELECTION {
                        " (cut short; editor_state has it whole)"
                    } else {
                        ""
                    };
                    content.push_str(&format!(
                        "\n\nThe user's selection, {place}{cut}:\n```\n{}\n```",
                        shown.trim_end_matches('\n')
                    ));
                }
                None => content.push_str(&format!("\n\n(The user's cursor is at {place}.)")),
            }
        }
        let content = content.trim().to_string();
        if content.is_empty() {
            return;
        }
        self.next_message += 1;
        self.messages.push(Message {
            seq: self.next_message,
            sent: Instant::now(),
            content,
            meta: Value::Object(meta),
        });
        let listening = !self.listeners.is_empty();
        self.answer_listeners();
        self.notify(if listening {
            "Sent to the agent".to_string()
        } else {
            "No agent is listening: Claude Code needs --dangerously-load-development-channels server:lighted".to_string()
        });
    }

    /// What is selected in the terminal, when the terminal has the
    /// keyboard: then that is what Alt+S sends, rather than the document's
    /// selection.
    fn terminal_pick(&self) -> Option<(String, String)> {
        let state = self.window_state.as_ref()?;
        if !(state.terminal.open && state.terminal.focused) {
            return None;
        }
        self.terminal_selection()
    }

    /// The bridge's `channel_listen`: the messages after `after`, at once
    /// if there are any, or else as soon as one is sent (or, after a while,
    /// none). Without `after`, the number of the last message, at once: a
    /// listener starts after it.
    pub(crate) fn channel_listen(&mut self, after: Option<u64>, reply: Reply) {
        let Some(after) = after else {
            reply.send(Ok(json!({ "last": self.next_message, "messages": [] })));
            return;
        };
        self.listeners.push(Listener {
            after,
            reply,
            until: Instant::now() + LISTEN,
        });
        self.answer_listeners();
    }

    /// Stop a bridge listener when its MCP request is cancelled.
    pub(super) fn cancel_channel_listener(&mut self, call_id: &str) {
        self.listeners
            .retain(|listener| listener.reply.call_id() != call_id);
    }

    /// Answer the listeners there are messages for, and those that have
    /// waited long enough; forget old messages. Returns when the next
    /// listener's time is up.
    pub(crate) fn sync_channel(&mut self) -> Option<Instant> {
        self.messages.retain(|m| m.sent.elapsed() < KEPT);
        self.answer_listeners();
        self.listeners.iter().map(|l| l.until).min()
    }

    fn answer_listeners(&mut self) {
        let now = Instant::now();
        let mut waiting = Vec::new();
        for listener in std::mem::take(&mut self.listeners) {
            let new: Vec<Value> = self
                .messages
                .iter()
                .filter(|m| m.seq > listener.after)
                .map(|m| json!({ "content": m.content, "meta": m.meta }))
                .collect();
            if new.is_empty() && listener.until > now {
                waiting.push(listener);
                continue;
            }
            listener.reply.send(Ok(json!({
                "last": self.next_message.max(listener.after),
                "messages": new,
            })));
        }
        self.listeners = waiting;
    }
}

/// Where `active` (editor_state's active document) is: its path, relative
/// to the project, and the selected lines or the cursor's line.
fn place(active: &Value, state: &Value) -> String {
    let name = match active["path"].as_str() {
        Some(path) => {
            let root = state["project_root"].as_str().unwrap_or("");
            let relative = std::path::Path::new(path)
                .strip_prefix(root)
                .ok()
                .filter(|_| !root.is_empty());
            relative.map_or_else(|| path.to_string(), |p| p.display().to_string())
        }
        None => active["title"].as_str().unwrap_or("untitled").to_string(),
    };
    let selection = &active["selection"];
    if selection["text"].is_string() {
        let (from, to) = (&selection["start"]["line"], &selection["end"]["line"]);
        if from == to {
            format!("{name}, line {from}")
        } else {
            format!("{name}, lines {from}–{to}")
        }
    } else {
        format!(
            "{name}, line {}, column {}",
            active["cursor"]["line"], active["cursor"]["column"]
        )
    }
}
