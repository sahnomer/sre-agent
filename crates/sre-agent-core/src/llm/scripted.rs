//! Deterministic LLM clients for tests, demos and baselines. They never touch the network.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{ChatRequest, ChatResponse, LlmClient, LlmError, ModelPricing, Usage};

/// Replays a fixed sequence of responses and records every request it receives.
///
/// When a scripted response carries no usage, a token count is estimated from the request
/// size (≈4 chars/token) so budget and cost accounting can be exercised in tests.
pub struct ScriptedLlm {
    model_id: String,
    turns: Mutex<VecDeque<ChatResponse>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl ScriptedLlm {
    pub fn new(turns: impl IntoIterator<Item = ChatResponse>) -> Self {
        Self::named("scripted", turns)
    }

    pub fn named(model_id: impl Into<String>, turns: impl IntoIterator<Item = ChatResponse>) -> Self {
        Self {
            model_id: model_id.into(),
            turns: Mutex::new(turns.into_iter().collect()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// All requests received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().expect("lock poisoned").clone()
    }
}

#[async_trait]
impl LlmClient for ScriptedLlm {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn pricing(&self) -> Option<ModelPricing> {
        // A nominal price so cost plumbing is visible in tests and demos.
        Some(ModelPricing::new(1.0, 5.0))
    }

    async fn converse(&self, request: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let n = {
            let mut reqs = self.requests.lock().expect("lock poisoned");
            reqs.push(request.clone());
            reqs.len()
        };
        let mut resp = self
            .turns
            .lock()
            .expect("lock poisoned")
            .pop_front()
            .ok_or(LlmError::ScriptExhausted(n))?;
        if resp.usage.is_zero() {
            resp.usage = estimate_usage(request, &resp);
        }
        Ok(resp)
    }
}

/// An LLM whose every turn is computed by a closure from the request and turn index. Used for
/// baselines that react to tool output (e.g. "blame the most recent deploy").
pub struct PolicyLlm<F> {
    model_id: String,
    policy: F,
    turn: Mutex<usize>,
}

impl<F> PolicyLlm<F>
where
    F: Fn(&ChatRequest, usize) -> ChatResponse + Send + Sync,
{
    pub fn new(model_id: impl Into<String>, policy: F) -> Self {
        Self {
            model_id: model_id.into(),
            policy,
            turn: Mutex::new(0),
        }
    }
}

#[async_trait]
impl<F> LlmClient for PolicyLlm<F>
where
    F: Fn(&ChatRequest, usize) -> ChatResponse + Send + Sync,
{
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn pricing(&self) -> Option<ModelPricing> {
        Some(ModelPricing::new(0.0, 0.0))
    }

    async fn converse(&self, request: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let turn = {
            let mut t = self.turn.lock().expect("lock poisoned");
            let cur = *t;
            *t += 1;
            cur
        };
        let mut resp = (self.policy)(request, turn);
        if resp.usage.is_zero() {
            resp.usage = estimate_usage(request, &resp);
        }
        Ok(resp)
    }
}

fn estimate_usage(request: &ChatRequest, response: &ChatResponse) -> Usage {
    let out: usize = response.content.iter().map(super::ContentBlock::char_len).sum();
    Usage {
        input_tokens: (request.char_len() / 4) as u64,
        output_tokens: (out / 4).max(1) as u64,
        ..Usage::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Message;
    use serde_json::json;

    fn req() -> ChatRequest {
        ChatRequest {
            system: "sys".into(),
            messages: vec![Message::user_text("hello")],
            tools: vec![],
            max_output_tokens: 100,
            temperature: None,
        }
    }

    #[tokio::test]
    async fn replays_and_records() {
        let llm = ScriptedLlm::new([
            ChatResponse::tool_calls([("k8s_events", json!({}))]),
            ChatResponse::text("done"),
        ]);
        let r1 = llm.converse(&req()).await.unwrap();
        assert_eq!(r1.tool_uses()[0].1, "k8s_events");
        assert!(r1.usage.input_tokens > 0, "usage is estimated when not scripted");
        let r2 = llm.converse(&req()).await.unwrap();
        assert_eq!(r2.text_content(), "done");
        assert!(matches!(llm.converse(&req()).await, Err(LlmError::ScriptExhausted(3))));
        assert_eq!(llm.requests().len(), 3);
    }
}
