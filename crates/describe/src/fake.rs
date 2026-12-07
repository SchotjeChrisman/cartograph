//! A backend that never leaves the process, for tests of this crate and of its callers.

use std::sync::Mutex;

use crate::agent::{Agent, AgentCall, AgentOutcome};
use crate::backend::{Backend, BackendError};

/// Answers prompts with canned replies, or fails with one canned message, and remembers the
/// prompts it was given.
pub struct FakeBackend {
    replies: Replies,
    cost_usd: f64,
    calls: Mutex<Vec<FakeCall>>,
}

enum Replies {
    Always(Result<String, String>),
    /// The first reply whose needle the prompt contains.
    ByNeedle(Vec<(String, String)>),
}

/// One prompt as the fake received it.
#[derive(Debug, Clone, PartialEq)]
pub struct FakeCall {
    pub prompt: String,
    /// The agent settings, for agent sessions; `None` for plain completions.
    pub model: Option<String>,
    pub max_budget_usd: Option<f64>,
}

impl FakeBackend {
    pub fn replying(reply: &str) -> Self {
        Self::new(Replies::Always(Ok(reply.to_string())))
    }

    pub fn failing(message: &str) -> Self {
        Self::new(Replies::Always(Err(message.to_string())))
    }

    /// Answers each prompt with the reply of the first `(needle, reply)` whose needle it holds;
    /// a prompt no needle matches fails, naming the prompt's start.
    pub fn answering(answers: &[(&str, &str)]) -> Self {
        Self::new(Replies::ByNeedle(
            answers
                .iter()
                .map(|(needle, reply)| (needle.to_string(), reply.to_string()))
                .collect(),
        ))
    }

    /// Makes every agent session report this cost.
    pub fn costing(self, cost_usd: f64) -> Self {
        FakeBackend { cost_usd, ..self }
    }

    fn new(replies: Replies) -> Self {
        FakeBackend {
            replies,
            cost_usd: 0.0,
            calls: Mutex::default(),
        }
    }

    pub fn prompts(&self) -> Vec<String> {
        self.calls().into_iter().map(|call| call.prompt).collect()
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.calls
            .lock()
            .expect("call log is never poisoned")
            .clone()
    }

    fn log(&self, call: FakeCall) {
        self.calls
            .lock()
            .expect("call log is never poisoned")
            .push(call);
    }

    fn answer(&self, call: FakeCall) -> Result<String, BackendError> {
        let reply = match &self.replies {
            Replies::Always(reply) => reply.clone(),
            Replies::ByNeedle(answers) => answers
                .iter()
                .find(|(needle, _)| call.prompt.contains(needle.as_str()))
                .map(|(_, reply)| reply.clone())
                .ok_or_else(|| {
                    let start: String = call.prompt.chars().take(80).collect();
                    format!("no canned answer for a prompt starting {start:?}")
                }),
        };
        self.log(call);
        reply.map_err(|stderr| BackendError::Failed {
            program: "fake".to_string(),
            status: Some(1),
            stderr,
        })
    }
}

impl Backend for FakeBackend {
    fn complete(&self, prompt: &str) -> Result<String, BackendError> {
        self.answer(FakeCall {
            prompt: prompt.to_string(),
            model: None,
            max_budget_usd: None,
        })
    }
}

/// A canned failure is a session that ended without a reply and still cost money; a prompt no
/// needle matches is a broken test, so it fails as the program would.
impl Agent for FakeBackend {
    fn run(&self, prompt: &str, call: &AgentCall) -> Result<AgentOutcome, BackendError> {
        let call = FakeCall {
            prompt: prompt.to_string(),
            model: Some(call.model.to_string()),
            max_budget_usd: Some(call.max_budget_usd),
        };
        if let Replies::Always(Err(message)) = &self.replies {
            self.log(call);
            return Ok(AgentOutcome {
                cost_usd: self.cost_usd,
                reply: Err(message.clone()),
            });
        }
        Ok(AgentOutcome {
            cost_usd: self.cost_usd,
            reply: Ok(self.answer(call)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_go_by_the_first_needle_the_prompt_holds_and_calls_are_logged() {
        let fake =
            FakeBackend::answering(&[("System: Core", "core reply"), ("Split", "split reply")])
                .costing(0.25);
        let call = AgentCall {
            model: "m",
            max_budget_usd: 2.0,
        };

        let core = fake.run("Split it. System: Core", &call).unwrap();
        assert_eq!(core.reply, Ok("core reply".to_string()));
        assert_eq!(core.cost_usd, 0.25);
        assert_eq!(
            fake.run("Split all", &call).unwrap().reply,
            Ok("split reply".to_string())
        );
        assert!(fake.run("Nothing known", &call).is_err());

        let calls = fake.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].model.as_deref(), Some("m"));
        assert_eq!(calls[0].max_budget_usd, Some(2.0));
    }

    #[test]
    fn a_failing_agent_session_still_reports_its_cost() {
        let fake = FakeBackend::failing("error_max_budget_usd").costing(1.5);
        let call = AgentCall {
            model: "m",
            max_budget_usd: 1.5,
        };
        let outcome = fake.run("anything", &call).unwrap();
        assert_eq!(outcome.reply, Err("error_max_budget_usd".to_string()));
        assert_eq!(outcome.cost_usd, 1.5);
    }
}
