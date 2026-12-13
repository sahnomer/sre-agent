//! Provider-agnostic, tool-use capable chat abstraction.
//!
//! The types mirror the common denominator of the Amazon Bedrock Converse API and the Anthropic
//! Messages API: a system prompt, alternating user/assistant messages made of content blocks
//! (text, tool use, tool result, opaque reasoning), tool specs with JSON-Schema inputs, and a
//! response carrying a stop reason and token usage.

mod pricing;
mod scripted;

pub use pricing::{CostEstimate, ModelPricing};
pub use scripted::{PolicyLlm, ScriptedLlm};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A chat model that supports tool use.
#[async_trait]
pub trait LlmClient: Send + Sync {
    /// Identifier of the underlying model (Bedrock model id / inference profile id, or a
    /// descriptive name for scripted clients). Recorded in eval scorecards.
    fn model_id(&self) -> &str;

    /// Price table used to estimate cost; `None` when unknown.
    fn pricing(&self) -> Option<ModelPricing> {
        ModelPricing::for_model(self.model_id())
    }

    /// One model turn.
    async fn converse(&self, request: &ChatRequest) -> Result<ChatResponse, LlmError>;
}

/// Errors returned by [`LlmClient`] implementations.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("model request was throttled: {0}")]
    Throttled(String),
    #[error("model request was rejected: {0}")]
    InvalidRequest(String),
    #[error("model access denied: {0}")]
    AccessDenied(String),
    #[error("model call failed: {0}")]
    Transport(String),
    #[error("scripted LLM has no more turns (called {0} times)")]
    ScriptExhausted(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// One block of message content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// Model reasoning that must be passed back unchanged on later turns (Converse
    /// `reasoningContent`). Opaque to the agent.
    Reasoning {
        text: Option<String>,
        signature: Option<String>,
        /// Base64 of redacted reasoning bytes, when the provider returned them.
        redacted: Option<String>,
    },
}

impl ContentBlock {
    pub fn text(t: impl Into<String>) -> Self {
        Self::Text { text: t.into() }
    }

    pub fn tool_use(id: impl Into<String>, name: impl Into<String>, input: Value) -> Self {
        Self::ToolUse {
            id: id.into(),
            name: name.into(),
            input,
        }
    }

    /// Rough character count, used for token estimates.
    pub fn char_len(&self) -> usize {
        match self {
            Self::Text { text } => text.len(),
            Self::ToolUse { name, input, .. } => name.len() + input.to_string().len(),
            Self::ToolResult { content, .. } => content.len(),
            Self::Reasoning { text, .. } => text.as_ref().map_or(0, String::len),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentBlock::text(text)],
        }
    }

    pub fn assistant(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::Assistant,
            content,
        }
    }
}

/// A tool the model may call. `input_schema` is a JSON Schema object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// A single model request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_output_tokens: u32,
    /// Sampling temperature; `None` leaves the provider default (newer Claude models reject
    /// explicit sampling parameters).
    pub temperature: Option<f32>,
}

impl ChatRequest {
    /// Rough size in characters of everything sent, for token estimates.
    pub fn char_len(&self) -> usize {
        self.system.len()
            + self
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .map(ContentBlock::char_len)
                .sum::<usize>()
            + self
                .tools
                .iter()
                .map(|t| t.description.len() + t.input_schema.to_string().len())
                .sum::<usize>()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    Other(String),
}

/// Token usage of one or more model calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_write_tokens
    }

    pub fn add(&mut self, other: &Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }

    pub fn is_zero(&self) -> bool {
        self.total() == 0
    }
}

/// A model turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: Vec<ContentBlock>,
    pub finish_reason: FinishReason,
    pub usage: Usage,
}

impl ChatResponse {
    /// A plain-text final turn.
    pub fn text(t: impl Into<String>) -> Self {
        Self {
            content: vec![ContentBlock::text(t)],
            finish_reason: FinishReason::EndTurn,
            usage: Usage::default(),
        }
    }

    /// A turn that calls one or more tools: `(name, input)` pairs get sequential ids.
    pub fn tool_calls<I, S>(calls: I) -> Self
    where
        I: IntoIterator<Item = (S, Value)>,
        S: Into<String>,
    {
        let content = calls
            .into_iter()
            .enumerate()
            .map(|(i, (name, input))| {
                let name = name.into();
                ContentBlock::tool_use(format!("toolu_{i:02}_{name}"), name, input)
            })
            .collect();
        Self {
            content,
            finish_reason: FinishReason::ToolUse,
            usage: Usage::default(),
        }
    }

    pub fn with_usage(mut self, input_tokens: u64, output_tokens: u64) -> Self {
        self.usage = Usage {
            input_tokens,
            output_tokens,
            ..Usage::default()
        };
        self
    }

    /// The tool calls in this turn as `(id, name, input)`.
    pub fn tool_uses(&self) -> Vec<(&str, &str, &Value)> {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolUse { id, name, input } => Some((id.as_str(), name.as_str(), input)),
                _ => None,
            })
            .collect()
    }

    /// Concatenated text blocks.
    pub fn text_content(&self) -> String {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
