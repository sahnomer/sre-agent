//! Amazon Bedrock Converse API client with tool use.
//!
//! * Model id is any Bedrock model id or inference profile id/ARN that supports Converse with
//!   tools (e.g. `global.anthropic.claude-opus-5-5`, `us.anthropic.claude-sonnet-5-5`).
//! * Prompt caching: cache points are placed after the (stable) tool list and system prompt,
//!   so every turn after the first re-reads them at the cache price.
//! * Reasoning blocks returned by the model are passed back unchanged on later turns.
//! * Throttling is retried by the SDK (adaptive retry mode, configurable attempts).

use std::collections::HashMap;

use async_trait::async_trait;
use aws_sdk_bedrockruntime::Client;
use aws_sdk_bedrockruntime::error::{DisplayErrorContext, SdkError};
use aws_sdk_bedrockruntime::operation::converse::ConverseError;
use aws_sdk_bedrockruntime::types as bt;
use aws_smithy_types::{Document, Number};
use serde_json::Value;
use sre_agent_core::config::LlmConfig;
use sre_agent_core::llm::{
    ChatRequest, ChatResponse, ContentBlock, FinishReason, LlmClient, LlmError, Message, ModelPricing, Role, Usage,
};

/// [`LlmClient`] backed by `bedrock-runtime` `Converse`.
pub struct BedrockClient {
    client: Client,
    model_id: String,
    pricing: Option<ModelPricing>,
    prompt_caching: bool,
    additional_fields: Option<Document>,
}

impl BedrockClient {
    /// Builds a client from the standard AWS credential/region chain plus config overrides.
    /// No network call is made until the first `converse`.
    pub async fn from_config(cfg: &LlmConfig, prompt_caching: bool) -> Self {
        let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .retry_config(aws_config::retry::RetryConfig::adaptive().with_max_attempts(6));
        if let Some(region) = &cfg.region {
            loader = loader.region(aws_config::Region::new(region.clone()));
        }
        if let Some(profile) = &cfg.profile {
            loader = loader.profile_name(profile);
        }
        let sdk_config = loader.load().await;
        Self {
            client: Client::new(&sdk_config),
            model_id: cfg.model_id.clone(),
            pricing: cfg.pricing.or_else(|| ModelPricing::for_model(&cfg.model_id)),
            prompt_caching,
            additional_fields: cfg.additional_model_request_fields.as_ref().map(json_to_document),
        }
    }
}

#[async_trait]
impl LlmClient for BedrockClient {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn pricing(&self) -> Option<ModelPricing> {
        self.pricing
    }

    async fn converse(&self, request: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let messages = request
            .messages
            .iter()
            .map(to_bedrock_message)
            .collect::<Result<Vec<_>, _>>()?;
        let mut system = vec![bt::SystemContentBlock::Text(request.system.clone())];
        let mut tools = request
            .tools
            .iter()
            .map(|t| {
                bt::ToolSpecification::builder()
                    .name(&t.name)
                    .description(&t.description)
                    .input_schema(bt::ToolInputSchema::Json(json_to_document(&t.input_schema)))
                    .build()
                    .map(bt::Tool::ToolSpec)
                    .map_err(|e| LlmError::InvalidRequest(e.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if self.prompt_caching {
            let cache_point = || {
                bt::CachePointBlock::builder()
                    .r#type(bt::CachePointType::Default)
                    .build()
            };
            let cp = cache_point().map_err(|e| LlmError::InvalidRequest(e.to_string()))?;
            system.push(bt::SystemContentBlock::CachePoint(cp.clone()));
            if !tools.is_empty() {
                tools.push(bt::Tool::CachePoint(cp));
            }
        }
        let mut inference = bt::InferenceConfiguration::builder().max_tokens(request.max_output_tokens as i32);
        if let Some(t) = request.temperature {
            inference = inference.temperature(t);
        }
        let mut call = self
            .client
            .converse()
            .model_id(&self.model_id)
            .set_system(Some(system))
            .set_messages(Some(messages))
            .inference_config(inference.build());
        if !tools.is_empty() {
            let tool_config = bt::ToolConfiguration::builder()
                .set_tools(Some(tools))
                .tool_choice(bt::ToolChoice::Auto(bt::AutoToolChoice::builder().build()))
                .build()
                .map_err(|e| LlmError::InvalidRequest(e.to_string()))?;
            call = call.tool_config(tool_config);
        }
        if let Some(extra) = &self.additional_fields {
            call = call.additional_model_request_fields(extra.clone());
        }
        let out = call.send().await.map_err(map_error)?;

        let usage = out
            .usage()
            .map(|u| Usage {
                input_tokens: u.input_tokens().max(0) as u64,
                output_tokens: u.output_tokens().max(0) as u64,
                cache_read_tokens: u.cache_read_input_tokens().unwrap_or(0).max(0) as u64,
                cache_write_tokens: u.cache_write_input_tokens().unwrap_or(0).max(0) as u64,
            })
            .unwrap_or_default();
        let finish_reason = match out.stop_reason() {
            bt::StopReason::EndTurn | bt::StopReason::StopSequence => FinishReason::EndTurn,
            bt::StopReason::ToolUse => FinishReason::ToolUse,
            bt::StopReason::MaxTokens | bt::StopReason::ModelContextWindowExceeded => FinishReason::MaxTokens,
            bt::StopReason::ContentFiltered | bt::StopReason::GuardrailIntervened => FinishReason::Refusal,
            other => FinishReason::Other(other.as_str().to_string()),
        };
        let content = match out.output() {
            Some(bt::ConverseOutput::Message(m)) => m.content().iter().filter_map(from_bedrock_block).collect(),
            _ => Vec::new(),
        };
        Ok(ChatResponse {
            content,
            finish_reason,
            usage,
        })
    }
}

fn map_error(e: SdkError<ConverseError>) -> LlmError {
    let detail = DisplayErrorContext(&e).to_string();
    match e.as_service_error() {
        Some(ConverseError::ThrottlingException(_)) | Some(ConverseError::ServiceUnavailableException(_)) => {
            LlmError::Throttled(detail)
        }
        Some(ConverseError::AccessDeniedException(_)) => LlmError::AccessDenied(detail),
        Some(ConverseError::ValidationException(_)) | Some(ConverseError::ResourceNotFoundException(_)) => {
            LlmError::InvalidRequest(detail)
        }
        _ => LlmError::Transport(detail),
    }
}

fn to_bedrock_message(m: &Message) -> Result<bt::Message, LlmError> {
    let role = match m.role {
        Role::User => bt::ConversationRole::User,
        Role::Assistant => bt::ConversationRole::Assistant,
    };
    let content = m.content.iter().map(to_bedrock_block).collect::<Result<Vec<_>, _>>()?;
    bt::Message::builder()
        .role(role)
        .set_content(Some(content))
        .build()
        .map_err(|e| LlmError::InvalidRequest(e.to_string()))
}

fn to_bedrock_block(b: &ContentBlock) -> Result<bt::ContentBlock, LlmError> {
    let invalid = |e: aws_sdk_bedrockruntime::error::BuildError| LlmError::InvalidRequest(e.to_string());
    Ok(match b {
        ContentBlock::Text { text } => bt::ContentBlock::Text(text.clone()),
        ContentBlock::ToolUse { id, name, input } => bt::ContentBlock::ToolUse(
            bt::ToolUseBlock::builder()
                .tool_use_id(id)
                .name(name)
                .input(json_to_document(input))
                .build()
                .map_err(invalid)?,
        ),
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => bt::ContentBlock::ToolResult(
            bt::ToolResultBlock::builder()
                .tool_use_id(tool_use_id)
                .content(bt::ToolResultContentBlock::Text(content.clone()))
                .status(if *is_error {
                    bt::ToolResultStatus::Error
                } else {
                    bt::ToolResultStatus::Success
                })
                .build()
                .map_err(invalid)?,
        ),
        ContentBlock::Reasoning {
            text,
            signature,
            redacted,
        } => {
            let block = match redacted {
                Some(b64) => bt::ReasoningContentBlock::RedactedContent(aws_smithy_types::Blob::new(
                    aws_smithy_types::base64::decode(b64).map_err(|e| LlmError::InvalidRequest(e.to_string()))?,
                )),
                None => bt::ReasoningContentBlock::ReasoningText(
                    bt::ReasoningTextBlock::builder()
                        .text(text.clone().unwrap_or_default())
                        .set_signature(signature.clone())
                        .build()
                        .map_err(invalid)?,
                ),
            };
            bt::ContentBlock::ReasoningContent(block)
        }
    })
}

fn from_bedrock_block(b: &bt::ContentBlock) -> Option<ContentBlock> {
    match b {
        bt::ContentBlock::Text(t) => Some(ContentBlock::Text { text: t.clone() }),
        bt::ContentBlock::ToolUse(t) => Some(ContentBlock::ToolUse {
            id: t.tool_use_id().to_string(),
            name: t.name().to_string(),
            input: document_to_json(t.input()),
        }),
        bt::ContentBlock::ReasoningContent(r) => Some(match r {
            bt::ReasoningContentBlock::ReasoningText(t) => ContentBlock::Reasoning {
                text: Some(t.text().to_string()),
                signature: t.signature().map(str::to_string),
                redacted: None,
            },
            bt::ReasoningContentBlock::RedactedContent(blob) => ContentBlock::Reasoning {
                text: None,
                signature: None,
                redacted: Some(aws_smithy_types::base64::encode(blob.as_ref())),
            },
            _ => return None,
        }),
        _ => None,
    }
}

/// `serde_json::Value` → smithy `Document`.
pub fn json_to_document(v: &Value) -> Document {
    match v {
        Value::Null => Document::Null,
        Value::Bool(b) => Document::Bool(*b),
        Value::Number(n) => Document::Number(if let Some(u) = n.as_u64() {
            Number::PosInt(u)
        } else if let Some(i) = n.as_i64() {
            Number::NegInt(i)
        } else {
            Number::Float(n.as_f64().unwrap_or(0.0))
        }),
        Value::String(s) => Document::String(s.clone()),
        Value::Array(a) => Document::Array(a.iter().map(json_to_document).collect()),
        Value::Object(o) => Document::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), json_to_document(v)))
                .collect::<HashMap<_, _>>(),
        ),
    }
}

/// Smithy `Document` → `serde_json::Value`.
pub fn document_to_json(d: &Document) -> Value {
    match d {
        Document::Null => Value::Null,
        Document::Bool(b) => Value::Bool(*b),
        Document::Number(Number::PosInt(u)) => Value::from(*u),
        Document::Number(Number::NegInt(i)) => Value::from(*i),
        Document::Number(Number::Float(f)) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        Document::String(s) => Value::String(s.clone()),
        Document::Array(a) => Value::Array(a.iter().map(document_to_json).collect()),
        Document::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), document_to_json(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn document_roundtrip_preserves_json() {
        let v = json!({"a": [1, -2, 3.5, "x", null, true], "b": {"c": {}}, "schema": sre_agent_core::RootCauseReport::json_schema()});
        assert_eq!(document_to_json(&json_to_document(&v)), v);
    }

    #[test]
    fn content_blocks_roundtrip_through_bedrock_types() {
        let blocks = vec![
            ContentBlock::text("hello"),
            ContentBlock::tool_use("t1", "k8s_events", json!({"namespace": "shop"})),
            ContentBlock::Reasoning {
                text: Some("thinking".into()),
                signature: Some("sig".into()),
                redacted: None,
            },
        ];
        for b in blocks {
            let back = from_bedrock_block(&to_bedrock_block(&b).unwrap()).unwrap();
            assert_eq!(back, b);
        }
        // Tool results are request-only; they must convert without error.
        let tr = ContentBlock::ToolResult {
            tool_use_id: "t1".into(),
            content: "[E1] ok".into(),
            is_error: true,
        };
        assert!(matches!(
            to_bedrock_block(&tr).unwrap(),
            bt::ContentBlock::ToolResult(_)
        ));
    }

    #[test]
    fn messages_convert_with_roles() {
        let m = Message::user_text("alert");
        let bm = to_bedrock_message(&m).unwrap();
        assert_eq!(bm.role(), &bt::ConversationRole::User);
    }
}
