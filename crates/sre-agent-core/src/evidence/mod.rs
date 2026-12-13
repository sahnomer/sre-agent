//! Evidence tools.
//!
//! Two layers:
//!
//! 1. **[`EvidenceSource`]** — a provider of model-callable tools (name, description, JSON
//!    Schema, and an async `call`). Each domain has one: [`KubernetesTools`], [`MetricsTools`],
//!    [`LogsTools`], [`CloudTrailTools`], [`DeployHistoryTools`] and [`AwsDescribeTools`].
//!    These own the *summarisation*: they turn raw API objects into compact, citation-friendly
//!    text so tool results stay small in the model's context.
//! 2. **Backends** ([`backend`]) — typed data access traits with two implementations each: the
//!    offline [`fixture::FixtureBundle`] (reads scenario fixture files) and live clients in the
//!    `sre-agent-live` crate (kube-rs, Prometheus/Loki HTTP, CloudWatch, CloudTrail).
//!
//! Because summarisation sits above the backend, fixture runs and live runs produce the same
//! shape of tool output — so eval results on fixtures are representative of live behaviour.

pub mod aws;
pub mod backend;
pub mod cloudtrail;
pub mod deploys;
pub mod fixture;
pub mod kubernetes;
pub mod logs;
pub mod metrics;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use aws::AwsDescribeTools;
pub use cloudtrail::CloudTrailTools;
pub use deploys::DeployHistoryTools;
pub use kubernetes::KubernetesTools;
pub use logs::LogsTools;
pub use metrics::MetricsTools;

use crate::llm::ToolSpec;
use crate::text::truncate_middle;
use crate::time::TimeWindow;

/// Errors from evidence tools. They are reported back to the model as tool errors (so it can
/// correct its arguments) rather than aborting the investigation.
#[derive(Debug, thiserror::Error)]
pub enum EvidenceError {
    #[error("unknown tool '{0}'")]
    UnknownTool(String),
    #[error("invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("not supported by this backend: {0}")]
    Unsupported(String),
    #[error("backend error: {0}")]
    Backend(String),
}

impl EvidenceError {
    pub fn backend(e: impl std::fmt::Display) -> Self {
        Self::Backend(e.to_string())
    }
}

/// Per-call context handed to tools.
#[derive(Debug, Clone, Copy)]
pub struct ToolContext {
    pub window: TimeWindow,
}

/// A provider of model-callable evidence tools.
#[async_trait]
pub trait EvidenceSource: Send + Sync {
    /// Short name of the source (e.g. `kubernetes`), for logs and docs.
    fn name(&self) -> &str;

    /// Tools this source provides.
    fn tools(&self) -> Vec<ToolSpec>;

    /// Executes one tool call and returns compact, human-readable text.
    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError>;
}

/// Result of a [`Toolbox::call`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutput {
    pub tool: String,
    pub args: Value,
    pub content: String,
    pub is_error: bool,
    pub elapsed_ms: u64,
}

/// A set of evidence sources exposed as one flat tool namespace, with output size limits.
#[derive(Clone)]
pub struct Toolbox {
    sources: Vec<Arc<dyn EvidenceSource>>,
    index: HashMap<String, usize>,
    max_output_chars: usize,
}

impl std::fmt::Debug for Toolbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Toolbox")
            .field(
                "sources",
                &self.sources.iter().map(|s| s.name().to_string()).collect::<Vec<_>>(),
            )
            .field("max_output_chars", &self.max_output_chars)
            .finish()
    }
}

impl Toolbox {
    pub const DEFAULT_MAX_OUTPUT_CHARS: usize = 6_000;

    pub fn new(sources: Vec<Arc<dyn EvidenceSource>>) -> Self {
        let mut index = HashMap::new();
        for (i, src) in sources.iter().enumerate() {
            for tool in src.tools() {
                index.entry(tool.name).or_insert(i);
            }
        }
        Self {
            sources,
            index,
            max_output_chars: Self::DEFAULT_MAX_OUTPUT_CHARS,
        }
    }

    /// Caps each tool result (head+tail are kept).
    pub fn with_max_output_chars(mut self, max: usize) -> Self {
        self.max_output_chars = max;
        self
    }

    /// Every tool, in source order.
    pub fn specs(&self) -> Vec<ToolSpec> {
        self.sources.iter().flat_map(|s| s.tools()).collect()
    }

    pub fn source_names(&self) -> Vec<String> {
        self.sources.iter().map(|s| s.name().to_string()).collect()
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// Runs a tool. Errors become `is_error` outputs so the caller can feed them back.
    pub async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> ToolOutput {
        let started = Instant::now();
        let result = match self.index.get(tool) {
            Some(&i) => self.sources[i].call(tool, args, ctx).await,
            None => Err(EvidenceError::UnknownTool(tool.to_string())),
        };
        let (content, is_error) = match result {
            Ok(text) => (truncate_middle(&text, self.max_output_chars), false),
            Err(e) => (e.to_string(), true),
        };
        ToolOutput {
            tool: tool.to_string(),
            args: args.clone(),
            content,
            is_error,
            elapsed_ms: started.elapsed().as_millis() as u64,
        }
    }
}

/// Typed accessors over JSON tool arguments.
pub(crate) struct Args<'a>(pub &'a Value);

impl<'a> Args<'a> {
    pub fn str(&self, key: &str) -> Option<&'a str> {
        self.0
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn req_str(&self, key: &str) -> Result<&'a str, EvidenceError> {
        self.str(key)
            .ok_or_else(|| EvidenceError::InvalidArgs(format!("missing required string argument '{key}'")))
    }

    pub fn usize(&self, key: &str, default: usize, max: usize) -> usize {
        self.0
            .get(key)
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .map_or(default, |n| n as usize)
            .clamp(1, max)
    }

    pub fn bool(&self, key: &str) -> bool {
        self.0
            .get(key)
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true")))
            .unwrap_or(false)
    }

    pub fn str_map(&self, key: &str) -> Vec<(String, String)> {
        self.0
            .get(key)
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// JSON-schema snippet for the common optional time-range arguments.
pub(crate) fn time_range_props() -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert(
        "start".into(),
        serde_json::json!({"type": "string", "description": "Start of range: RFC3339 timestamp, or a duration before the alert time like '90m' or '2h'. Defaults to the investigation window."}),
    );
    m.insert(
        "end".into(),
        serde_json::json!({"type": "string", "description": "End of range: RFC3339 timestamp or duration before the alert time. Defaults to the investigation window."}),
    );
    m
}

/// Builds an object schema from properties and required keys.
pub(crate) fn object_schema(mut props: serde_json::Map<String, Value>, extra: Value, required: &[&str]) -> Value {
    if let Value::Object(extra) = extra {
        props.extend(extra);
    }
    serde_json::json!({"type": "object", "properties": props, "required": required})
}
