//! Commands an agent runs in the integrated terminal (MCP
//! `run_in_terminal`), where the user sees them, in their shell.
//!
//! A command does not run before the user allows it: the agent's request
//! is a question (see `app::ask`) with three answers: run it, run every
//! command agents ask for until lighted closes, or not. Any other answer
//! the user types refuses it, and is the reason the agent is given.
//!
//! It then runs only on an empty prompt: not while a program runs in the
//! terminal, and not while the user has typed at the prompt (see
//! `Terminal::run`). Its output and exit status are told apart from the
//! rest by markers the shell prints around it. The agent gets them from
//! `run_in_terminal` if the command ends soon enough, or else from
//! `command_status`, which waits like `user_answer` does.

use std::time::Duration;

use serde_json::{Value, json};

use crate::app::Application;
use crate::mcp::socket::Reply;

/// The most lines of a command's output given.
const MAX_OUTPUT_LINES: usize = 500;

/// The most characters of a command: the user is asked about it, and is
/// to see all of it (see `WindowState::open_question`).
const MAX_COMMAND: usize = 1000;

/// Why `command` is not one to run, if it is not. A control character in
/// it would be a key typed into the shell: Ctrl+U takes back what was
/// typed before it, so that not the line the user was shown would run.
fn unfit(command: &str) -> Option<String> {
    if command.is_empty() {
        return Some("`command` is required".to_string());
    }
    if command.contains(['\n', '\r']) {
        return Some("the command must be one line".to_string());
    }
    if command.chars().any(char::is_control) {
        return Some("the command must not hold control characters (a tab, an escape)".to_string());
    }
    let length = command.chars().count();
    if length > MAX_COMMAND {
        return Some(format!(
            "the command is too long for the user to be shown ({length} characters, at most {MAX_COMMAND}): put it in a script"
        ));
    }
    None
}

/// The answers the permission question offers, in order. (The last one
/// refuses: see `PaletteMode::Question`.)
const RUN: &str = "Run it";
const ALWAYS: &str = "Run it, and every command an agent asks for until lighted closes";
const DONT: &str = "Don't run it";

enum State {
    /// Waiting for the user's permission.
    Asking,
    /// Not run, and why.
    Refused(String),
    /// Running: the output so far, as last looked at (see
    /// `run_output_so_far`).
    Running {
        so_far: Vec<String>,
    },
    Finished {
        status: i32,
        lines: Vec<String>,
    },
}

pub(crate) struct Run {
    id: u64,
    command: String,
    state: State,
}

impl Application {
    /// `run_in_terminal`: ask to run `command` (or run it, if the user
    /// allowed every command), and answer `reply` once it has finished, or
    /// after `wait` with how far it got.
    pub(crate) fn run_in_terminal(&mut self, command: String, wait: Duration, reply: Reply) {
        let command = command.trim().to_string();
        if let Some(why) = unfit(&command) {
            reply.send(Err(why));
            return;
        }
        let id = if self.runs_allowed {
            self.next_request += 1;
            self.next_request
        } else {
            let question = format!("Run `{command}` in the terminal?");
            let choices = vec![RUN.to_string(), ALWAYS.to_string(), DONT.to_string()];
            self.put_question(question, choices, true)
        };
        self.runs.push(Run {
            id,
            command,
            state: State::Asking,
        });
        if self.runs_allowed {
            self.start_run(id);
        }
        self.wait_for(id, wait, reply);
    }

    /// `command_status`: how command `id` is doing, waiting up to `wait`
    /// for it to finish.
    pub(crate) fn command_status(&mut self, id: u64, wait: Duration, reply: Reply) {
        if !self.runs.iter().any(|r| r.id == id) {
            reply.send(Err(format!("there is no command {id}")));
            return;
        }
        self.wait_for(id, wait, reply);
    }

    /// Is `id` a command's?
    pub(super) fn is_run(&self, id: u64) -> bool {
        self.runs.iter().any(|r| r.id == id)
    }

    /// The user answered whether to run command `id`.
    pub(super) fn run_permission(&mut self, id: u64, answer: &str) {
        if !self
            .runs
            .iter()
            .any(|run| run.id == id && matches!(run.state, State::Asking))
        {
            return;
        }
        match answer {
            RUN => self.start_run(id),
            ALWAYS => {
                self.runs_allowed = true;
                self.start_run(id);
            }
            DONT => self.run_refused(id, "the user refused".to_string()),
            reason => self.run_refused(id, format!("the user refused: {reason}")),
        }
    }

    /// Cancellation of `run_in_terminal` prevents a command still awaiting
    /// permission from starting. A command already running is left alone.
    pub(super) fn cancel_unstarted_run(&mut self, id: u64) {
        let waiting = self
            .runs
            .iter()
            .any(|run| run.id == id && matches!(run.state, State::Asking));
        if waiting {
            self.run_refused(
                id,
                "the agent cancelled before it was allowed to run".into(),
            );
            self.cancel_question(id);
        }
    }

    pub(super) fn run_refused(&mut self, id: u64, why: String) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.id == id) {
            run.state = State::Refused(why);
        }
    }

    /// The agents' terminal, started if need be, and shown, unless the
    /// user has the keyboard in another: then its tab is marked instead,
    /// rather than their typing going to it. Returns its index.
    fn open_agent_terminal(&mut self) -> Result<usize, String> {
        let index = match self.terminals.iter().position(|t| t.agent) {
            Some(index) => index,
            None => self.spawn_agent_terminal()?,
        };
        let typing = self
            .window_state
            .as_ref()
            .is_some_and(|s| s.terminal.open && s.terminal.focused);
        if typing && index != self.active_terminal {
            self.terminals[index].marked = true;
        } else {
            self.show_terminal()?;
            self.show_terminal_tab(index);
        }
        Ok(index)
    }

    /// Type command `id` into the agents' terminal.
    fn start_run(&mut self, id: u64) {
        let Some(command) = self
            .runs
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.command.clone())
        else {
            return;
        };
        let started = self
            .open_agent_terminal()
            .and_then(|index| self.terminals[index].run(&command));
        match started {
            Ok(()) => {
                if let Some(run) = self.runs.iter_mut().find(|r| r.id == id) {
                    run.state = State::Running { so_far: Vec::new() };
                }
                self.refresh_terminal();
            }
            Err(why) => {
                self.notify(format!("Did not run the agent's command: {why}"));
                self.run_refused(id, format!("not run: {why}"));
            }
        }
        self.answer_waiters();
    }

    /// Called after the terminal's output is taken in, and before the
    /// event loop sleeps: a command that has finished is done, and one
    /// whose terminal has gone is, too. Returns when to look again, if a
    /// command is about to count as finished (see `Terminal::run_settles_at`).
    pub(crate) fn sync_runs(&mut self) -> Option<std::time::Instant> {
        let running = self
            .runs
            .iter()
            .position(|r| matches!(r.state, State::Running { .. }))?;
        let terminal = self.agent_terminal();
        let output = terminal.and_then(|t| t.run_output(MAX_OUTPUT_LINES));
        match output {
            Some(output) => {
                let Some(status) = output.status else {
                    return self.agent_terminal().and_then(|t| t.run_settles_at());
                };
                self.runs[running].state = State::Finished {
                    status,
                    lines: output.lines,
                };
            }
            None => {
                self.runs[running].state =
                    State::Refused("the terminal closed while it ran".to_string());
            }
        }
        self.answer_waiters();
        None
    }

    /// What became of command `id`, if it has finished or will not run.
    pub(super) fn run_outcome(&self, id: u64) -> Option<Value> {
        let run = self.runs.iter().find(|r| r.id == id)?;
        match &run.state {
            State::Asking | State::Running { .. } => None,
            State::Refused(why) => Some(json!({ "status": "not run", "reason": why })),
            State::Finished { status, lines } => Some(json!({
                "status": "finished",
                "exit_status": status,
                "output": lines.join("\n"),
            })),
        }
    }

    /// What a call waiting for command `id` is told when its time is up:
    /// still waiting for permission, or running (with its output so far).
    pub(super) fn run_pending(&self, id: u64) -> Value {
        let run = self.runs.iter().find(|r| r.id == id);
        let Some(State::Running { so_far }) = run.map(|r| &r.state) else {
            return json!({
                "status": "waiting for permission",
                "id": id,
                "note": "The user has not decided yet whether to run it. Call command_status with this id to keep waiting.",
            });
        };
        json!({
            "status": "running",
            "id": id,
            "output_so_far": so_far.join("\n"),
            "note": "It is still running. Call command_status with this id to keep waiting; the user can see it in the terminal.",
        })
    }

    /// Look at what command `id`, if running, has printed so far (for
    /// `run_pending`, which cannot: reading the output needs `&mut`).
    pub(super) fn run_output_so_far(&mut self, id: u64) {
        let Some(run) = self.runs.iter_mut().find(|r| r.id == id) else {
            return;
        };
        let terminal = self.terminals.iter_mut().find(|t| t.agent);
        if let (State::Running { so_far }, Some(terminal)) = (&mut run.state, terminal)
            && let Some(output) = terminal.run_output(MAX_OUTPUT_LINES)
        {
            *so_far = output.lines;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_one_line_the_user_can_be_shown() {
        assert_eq!(
            unfit("cargo test --locked -- --nocapture 'a b' | tail -5"),
            None
        );
        assert_eq!(unfit("echo grüße 漢字"), None);
        assert!(unfit("").is_some());
        assert!(unfit("a\nb").is_some_and(|why| why.contains("one line")));
        // Keys to the shell's line editor: Ctrl+U would take back the
        // start of the line shown, Escape start a command of its own.
        for key in [
            "echo ok\u{15}rm -rf x",
            "a\u{1b}b",
            "a\tb",
            "a\u{3}",
            "a\u{7f}b",
        ] {
            assert!(
                unfit(key).is_some_and(|why| why.contains("control")),
                "{key:?}"
            );
        }
        // More than the question can show.
        let long = format!("echo {}", "x".repeat(MAX_COMMAND));
        assert!(unfit(&long).is_some_and(|why| why.contains("too long")));
        assert_eq!(unfit(&"x".repeat(MAX_COMMAND)), None);
    }
}
