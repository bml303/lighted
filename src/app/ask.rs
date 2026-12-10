//! Questions an agent asks the user in the window (MCP `ask_user`).
//!
//! A question does not take the keyboard when it arrives: the user may be
//! typing, and the next keys would answer it. It waits in the status bar
//! ("Agent asks (Alt+A): …", cut off where the bar ends), and the window asks for attention if
//! it is not in front. Alt+A, or a click on that line, opens it in the
//! palette: the question above the input, the answers the agent offers
//! listed below, and any other typed answer taken as it is. Esc closes the
//! palette and leaves the question waiting.
//!
//! The agent gets the answer from `ask_user` itself if it comes soon
//! enough, or else from `user_answer`, which waits for it like
//! `proposal_status` waits for a decision (see `app::review`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use winit::window::UserAttentionType;

use crate::app::Application;
use crate::mcp::socket::Reply;

/// After this, a question no longer waits for its answer: the agent has
/// most likely moved on.
const QUESTION_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// How many answered questions are remembered for `user_answer`.
const KEPT_ANSWERED: usize = 50;

pub(crate) struct Question {
    pub(crate) id: u64,
    text: String,
    choices: Vec<String>,
    asked: Instant,
    /// The answer; `None` for a question that expired unanswered.
    outcome: Option<Option<String>>,
}

impl Application {
    /// `ask_user`: put a question to the user, and answer `reply` with
    /// their answer, or after `wait` with the question's id.
    pub(crate) fn ask_user(
        &mut self,
        text: String,
        choices: Vec<String>,
        wait: Duration,
        reply: Reply,
    ) {
        self.next_request += 1;
        let id = self.next_request;
        self.questions.push(Question {
            id,
            text,
            choices,
            asked: Instant::now(),
            outcome: None,
        });
        if let Some(state) = self.window_state.as_ref()
            && !state.window.has_focus()
        {
            state
                .window
                .request_user_attention(Some(UserAttentionType::Informational));
        }
        self.wait_for(id, wait, reply);
    }

    /// `user_answer`: the answer to question `id`, waiting up to `wait`.
    pub(crate) fn user_answer(&mut self, id: u64, wait: Duration, reply: Reply) {
        if !self.questions.iter().any(|q| q.id == id) {
            reply.send(Err(format!("there is no question {id}")));
            return;
        }
        self.wait_for(id, wait, reply);
    }

    /// What became of question `id`, if it is answered or expired.
    pub(super) fn question_outcome(&self, id: u64) -> Option<Value> {
        let question = self.questions.iter().find(|q| q.id == id)?;
        Some(match question.outcome.clone()? {
            Some(answer) => json!({ "status": "answered", "answer": answer }),
            None => json!({
                "status": "unanswered",
                "note": "The question waited too long and was dropped.",
            }),
        })
    }

    /// The question waiting longest, if any.
    fn waiting_question(&self) -> Option<&Question> {
        self.questions.iter().find(|q| q.outcome.is_none())
    }

    /// What the status bar says while a question waits (cut to fit by
    /// `update_status`).
    pub(crate) fn question_status_line(&self) -> Option<String> {
        let question = self.waiting_question()?;
        let first = question.text.lines().next().unwrap_or("");
        let more = self
            .questions
            .iter()
            .filter(|q| q.outcome.is_none())
            .count()
            - 1;
        let more = match more {
            0 => String::new(),
            n => format!(" (+{n} more)"),
        };
        // (The key first: the question may not fit.)
        Some(format!("Agent asks (Alt+A){more}: {first}"))
    }

    /// Alt+A, or a click on the status line: open the question waiting
    /// longest.
    pub(crate) fn open_question(&mut self) {
        let Some(question) = self.waiting_question() else {
            self.notify("No agent is waiting for an answer".to_string());
            return;
        };
        let (id, text, choices) = (question.id, question.text.clone(), question.choices.clone());
        if let Some(state) = self.window_state.as_mut() {
            state.open_question(id, &text, choices);
        }
    }

    /// The user answered question `id`.
    pub(crate) fn answer_question(&mut self, id: u64, answer: String) {
        if let Some(question) = self.questions.iter_mut().find(|q| q.id == id) {
            question.outcome = Some(Some(answer));
        }
        self.answer_waiters();
        if self.waiting_question().is_some() {
            self.notify("Answered · another question waits (Alt+A)".to_string());
        }
    }

    /// Called whenever the event loop is about to sleep: questions waiting
    /// too long are dropped, and old answers forgotten.
    pub(crate) fn sync_questions(&mut self) {
        let mut expired = false;
        for question in &mut self.questions {
            if question.outcome.is_none() && question.asked.elapsed() > QUESTION_LIFETIME {
                question.outcome = Some(None);
                expired = true;
            }
        }
        if expired {
            self.answer_waiters();
        }
        let answered = self
            .questions
            .iter()
            .filter(|q| q.outcome.is_some())
            .count();
        if answered > KEPT_ANSWERED {
            let mut drop = answered - KEPT_ANSWERED;
            self.questions.retain(|q| {
                let forget = drop > 0 && q.outcome.is_some();
                drop -= usize::from(forget);
                !forget
            });
        }
    }

    /// The questions waiting, for `editor_state`.
    pub(crate) fn waiting_questions(&self) -> Value {
        json!(
            self.questions
                .iter()
                .filter(|q| q.outcome.is_none())
                .map(|q| json!({ "id": q.id, "question": q.text }))
                .collect::<Vec<_>>()
        )
    }
}
