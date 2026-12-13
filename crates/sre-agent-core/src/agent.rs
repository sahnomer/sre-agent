//! The investigation loop.
//!
//! ```text
//!  alert ──► initial prompt ──► LLM ──► tool calls ──► Toolbox ──► [E1..En] results ──┐
//!                                ▲                                                    │
//!                                └──────────────── until submit_report / budget ◄─────┘
//! ```
//!
//! Budgets are enforced by the harness, not by trusting the model: a step budget (model turns),
//! a token budget (cumulative input+output tokens) and a per-tool output cap. When a budget is
//! nearly spent the agent is told to finalise and only `submit_report` is offered.

use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::alert::Alert;
use crate::evidence::{ToolContext, Toolbox};
use crate::llm::{
    ChatRequest, ContentBlock, CostEstimate, FinishReason, LlmClient, LlmError, Message, Role, ToolSpec, Usage,
};
use crate::prompt::{self, InitialContext, SUBMIT_TOOL};
use crate::report::RootCauseReport;
use crate::text::fingerprint;
use crate::time::TimeWindow;

/// Hard limits for one investigation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    /// Maximum model turns.
    pub max_steps: usize,
    /// Maximum cumulative tokens (input + output) across turns.
    pub max_total_tokens: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_steps: 16,
            max_total_tokens: 400_000,
        }
    }
}

/// Agent configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    pub budget: Budget,
    pub max_output_tokens: u32,
    pub temperature: Option<f32>,
    /// Overrides the built-in system prompt.
    pub system_prompt: Option<String>,
    /// Allowed root-cause category slugs.
    pub categories: Vec<String>,
    /// How many times an invalid report is sent back for correction.
    pub max_report_corrections: usize,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            budget: Budget::default(),
            max_output_tokens: 16_000,
            temperature: None,
            system_prompt: None,
            categories: prompt::DEFAULT_CATEGORIES.iter().map(|s| s.to_string()).collect(),
            max_report_corrections: 2,
        }
    }
}

impl AgentConfig {
    pub fn system_prompt(&self) -> &str {
        self.system_prompt.as_deref().unwrap_or(prompt::SYSTEM_PROMPT_V1)
    }

    /// Stable id of the prompt in use: `v1` for the built-in prompt, `custom-<hash>` otherwise.
    pub fn prompt_id(&self) -> String {
        match &self.system_prompt {
            None => format!(
                "{}-{}",
                prompt::PROMPT_VERSION,
                &fingerprint(prompt::SYSTEM_PROMPT_V1)[..8]
            ),
            Some(p) => format!("custom-{}", &fingerprint(p)[..8]),
        }
    }
}

/// Why the loop ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "detail")]
pub enum StopReason {
    Submitted,
    StepBudgetExhausted,
    TokenBudgetExhausted,
    NoProgress,
    LlmError(String),
}

/// One evidence ledger entry (a tool call with its id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceRecord {
    pub id: String,
    pub tool: String,
    pub args: Value,
    pub output: String,
    pub is_error: bool,
    pub elapsed_ms: u64,
}

/// Per-turn statistics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepRecord {
    pub step: usize,
    pub usage: Usage,
    pub tool_calls: Vec<String>,
    pub text: String,
    pub latency_ms: u64,
}

/// Result of an investigation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Investigation {
    pub alert: Alert,
    pub model_id: String,
    pub prompt_id: String,
    pub started_at: DateTime<Utc>,
    pub report: Option<RootCauseReport>,
    pub stop_reason: StopReason,
    pub evidence: Vec<EvidenceRecord>,
    pub steps: Vec<StepRecord>,
    pub usage: Usage,
    pub cost: Option<CostEstimate>,
    pub latency_ms: u64,
}

impl Investigation {
    pub fn tool_call_count(&self) -> usize {
        self.evidence.len()
    }

    /// The report plus investigation statistics, as Markdown.
    pub fn to_markdown(&self) -> String {
        let mut md = match &self.report {
            Some(r) => r.to_markdown(&self.alert.title),
            None => format!(
                "# Incident report: {}\n\nNo report was produced ({:?}).\n",
                self.alert.title, self.stop_reason
            ),
        };
        md.push_str("\n## Investigation\n\n");
        md.push_str(&format!(
            "- Model: `{}` · prompt `{}`\n- Turns: {} · tool calls: {} · stop: {:?}\n- Tokens: {} in / {} out · est. cost: {}\n- Wall time: {:.1}s\n",
            self.model_id,
            self.prompt_id,
            self.steps.len(),
            self.evidence.len(),
            self.stop_reason,
            self.usage.input_tokens,
            self.usage.output_tokens,
            self.cost.map_or_else(|| "n/a".into(), |c| format!("${:.4}", c.usd)),
            self.latency_ms as f64 / 1000.0
        ));
        md.push_str("\n### Evidence ledger\n\n| Id | Tool | Arguments |\n|---|---|---|\n");
        for e in &self.evidence {
            md.push_str(&format!(
                "| {} | `{}`{} | `{}` |\n",
                e.id,
                e.tool,
                if e.is_error { " (error)" } else { "" },
                crate::text::clip(&e.args.to_string(), 120).replace('|', "\\|")
            ));
        }
        md
    }
}

/// Runs investigations with one LLM over one toolbox.
pub struct Investigator {
    llm: Arc<dyn LlmClient>,
    toolbox: Toolbox,
    config: AgentConfig,
}

fn submit_tool() -> ToolSpec {
    ToolSpec {
        name: SUBMIT_TOOL.into(),
        description: "Submit the final root-cause report. Call exactly once, when the investigation is complete or the budget is exhausted.".into(),
        input_schema: RootCauseReport::json_schema(),
    }
}

impl Investigator {
    pub fn new(llm: Arc<dyn LlmClient>, toolbox: Toolbox, config: AgentConfig) -> Self {
        Self { llm, toolbox, config }
    }

    pub fn config(&self) -> &AgentConfig {
        &self.config
    }

    /// Investigates `alert` within `window`.
    pub async fn investigate(&self, alert: &Alert, window: TimeWindow) -> Investigation {
        let started_at = Utc::now();
        let clock = Instant::now();
        let ctx = ToolContext { window };
        let cfg = &self.config;
        let mut all_tools = self.toolbox.specs();
        all_tools.push(submit_tool());
        let tool_names: Vec<String> = all_tools.iter().map(|t| t.name.clone()).collect();
        let submit_only = vec![submit_tool()];

        let mut messages = vec![Message::user_text(prompt::initial_message(&InitialContext {
            alert,
            categories: &cfg.categories,
            max_steps: cfg.budget.max_steps,
            max_total_tokens: cfg.budget.max_total_tokens,
            tool_names: &tool_names,
        }))];
        let mut evidence: Vec<EvidenceRecord> = Vec::new();
        let mut steps: Vec<StepRecord> = Vec::new();
        let mut usage = Usage::default();
        let mut report: Option<RootCauseReport> = None;
        let mut stop: Option<StopReason> = None;
        let mut finalizing = false;
        let mut nudges = 0usize;
        let mut corrections = 0usize;

        for step in 1..=cfg.budget.max_steps {
            // Enter finalisation on the last turn, or when the next turn is projected to cross
            // the token budget (context only grows, so the last turn's size is a lower bound).
            let last_turn = step == cfg.budget.max_steps;
            let projected = usage.total() + steps.last().map_or(0, |s: &StepRecord| s.usage.total());
            let token_pressure = projected >= cfg.budget.max_total_tokens;
            if !finalizing && (last_turn || token_pressure) {
                finalizing = true;
                let why = if last_turn {
                    "This is your final turn."
                } else {
                    "The token budget is nearly exhausted."
                };
                append_user_text(&mut messages, prompt::finalize_message(why));
            }
            if usage.total() >= cfg.budget.max_total_tokens {
                stop = Some(StopReason::TokenBudgetExhausted);
                break;
            }

            let request = ChatRequest {
                system: cfg.system_prompt().to_string(),
                messages: messages.clone(),
                tools: if finalizing {
                    submit_only.clone()
                } else {
                    all_tools.clone()
                },
                max_output_tokens: cfg.max_output_tokens,
                temperature: cfg.temperature,
            };
            let turn_clock = Instant::now();
            let response = match self.llm.converse(&request).await {
                Ok(r) => r,
                Err(e) => {
                    stop = Some(StopReason::LlmError(e.to_string()));
                    break;
                }
            };
            usage.add(&response.usage);
            let calls: Vec<(String, String, Value)> = response
                .tool_uses()
                .into_iter()
                .map(|(id, name, input)| (id.to_string(), name.to_string(), input.clone()))
                .collect();
            steps.push(StepRecord {
                step,
                usage: response.usage,
                tool_calls: calls.iter().map(|c| c.1.clone()).collect(),
                text: crate::text::clip(&response.text_content(), 2_000),
                latency_ms: turn_clock.elapsed().as_millis() as u64,
            });
            tracing::debug!(step, tools = ?steps.last().map(|s| &s.tool_calls), "model turn");
            messages.push(Message::assistant(response.content.clone()));

            if calls.is_empty() {
                if response.finish_reason == FinishReason::Refusal {
                    stop = Some(StopReason::LlmError("model refused the request".into()));
                    break;
                }
                nudges += 1;
                if nudges > 2 {
                    stop = Some(StopReason::NoProgress);
                    break;
                }
                let msg = if response.finish_reason == FinishReason::MaxTokens {
                    "Your last response hit the output token limit. Be more concise; call tools or submit_report."
                } else {
                    prompt::NUDGE_MESSAGE
                };
                append_user_text(&mut messages, msg.to_string());
                continue;
            }

            // Execute evidence tools concurrently; handle submit_report after them so that the
            // ids it cites from this very turn are already in the ledger.
            let evidence_calls: Vec<&(String, String, Value)> = calls.iter().filter(|c| c.1 != SUBMIT_TOOL).collect();
            let outputs = futures::future::join_all(
                evidence_calls
                    .iter()
                    .map(|(_, name, input)| self.toolbox.call(name, input, &ctx)),
            )
            .await;
            let mut results: Vec<ContentBlock> = Vec::new();
            let mut outputs = outputs.into_iter();
            for (id, name, input) in &calls {
                if name == SUBMIT_TOOL {
                    continue;
                }
                let out = outputs.next().expect("one output per evidence call");
                let eid = format!("E{}", evidence.len() + 1);
                results.push(ContentBlock::ToolResult {
                    tool_use_id: id.clone(),
                    content: format!("[{eid}] {name}({})\n{}", compact_args(input), out.content),
                    is_error: out.is_error,
                });
                evidence.push(EvidenceRecord {
                    id: eid,
                    tool: name.clone(),
                    args: input.clone(),
                    output: out.content,
                    is_error: out.is_error,
                    elapsed_ms: out.elapsed_ms,
                });
            }
            for (id, _, input) in calls.iter().filter(|c| c.1 == SUBMIT_TOOL) {
                let known: Vec<String> = evidence.iter().map(|e| e.id.clone()).collect();
                match parse_report(input)
                    .and_then(|r| r.validate(&known, &cfg.categories).map(|_| r).map_err(|p| p.join("; ")))
                {
                    Ok(r) => {
                        results.push(tool_result(id, "Report accepted.".into(), false));
                        report = Some(r);
                    }
                    Err(problem) if corrections < cfg.max_report_corrections => {
                        corrections += 1;
                        results.push(tool_result(
                            id,
                            format!("Report rejected: {problem}. Fix these problems and call submit_report again."),
                            true,
                        ));
                    }
                    Err(problem) => {
                        // Out of corrections: accept what parses so the run is still scored.
                        match parse_report(input) {
                            Ok(r) => {
                                tracing::warn!(%problem, "accepting report with validation problems");
                                results.push(tool_result(
                                    id,
                                    "Report accepted with validation warnings.".into(),
                                    false,
                                ));
                                report = Some(r);
                            }
                            Err(_) => results.push(tool_result(id, format!("Report rejected: {problem}"), true)),
                        }
                    }
                }
            }
            messages.push(Message {
                role: Role::User,
                content: results,
            });
            if report.is_some() {
                stop = Some(StopReason::Submitted);
                break;
            }
        }

        let stop_reason = stop.unwrap_or(if usage.total() >= cfg.budget.max_total_tokens {
            StopReason::TokenBudgetExhausted
        } else {
            StopReason::StepBudgetExhausted
        });
        Investigation {
            alert: alert.clone(),
            model_id: self.llm.model_id().to_string(),
            prompt_id: cfg.prompt_id(),
            started_at,
            report,
            stop_reason,
            evidence,
            steps,
            usage,
            cost: self.llm.pricing().map(|p| p.cost(&usage)),
            latency_ms: clock.elapsed().as_millis() as u64,
        }
    }
}

fn tool_result(id: &str, content: String, is_error: bool) -> ContentBlock {
    ContentBlock::ToolResult {
        tool_use_id: id.to_string(),
        content,
        is_error,
    }
}

/// Appends text to the trailing user message (keeps strict user/assistant alternation).
fn append_user_text(messages: &mut Vec<Message>, text: String) {
    match messages.last_mut() {
        Some(m) if m.role == Role::User => m.content.push(ContentBlock::text(text)),
        _ => messages.push(Message::user_text(text)),
    }
}

fn parse_report(input: &Value) -> Result<RootCauseReport, String> {
    serde_json::from_value::<RootCauseReport>(input.clone())
        .map_err(|e| format!("report does not match the schema: {e}"))
}

fn compact_args(v: &Value) -> String {
    match v {
        Value::Object(m) if m.is_empty() => String::new(),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_string)))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

/// Convenience for tests and baselines: a minimal valid report as tool input.
pub fn report_input(category: &str, root_cause: &str, refs: &[&str]) -> Value {
    json!({
        "summary": root_cause,
        "root_cause_category": category,
        "root_cause": root_cause,
        "confidence": 0.7,
        "impact": "Elevated error rate for end users.",
        "affected_resources": [],
        "evidence": [{"source_refs": refs, "finding": root_cause}],
        "timeline": [],
        "remediation": [{"action": "Mitigate and fix the cause", "horizon": "immediate"}],
        "ruled_out": [],
        "open_questions": []
    })
}

impl From<LlmError> for StopReason {
    fn from(e: LlmError) -> Self {
        StopReason::LlmError(e.to_string())
    }
}
