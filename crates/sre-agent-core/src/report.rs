//! The structured root-cause report the agent must submit, its JSON Schema (sent to the model
//! as the `submit_report` tool input schema) and a Markdown renderer.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Final answer of an investigation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RootCauseReport {
    /// Two or three sentences an incident commander can read in ten seconds.
    pub summary: String,
    /// Exactly one slug from the provided category list, or "other".
    pub root_cause_category: String,
    /// The cause only: the mechanism and the triggering change or condition. Rejected
    /// hypotheses belong in `ruled_out`, not here.
    pub root_cause: String,
    /// Calibrated probability (0.0-1.0) that the root cause is correct.
    pub confidence: f64,
    /// Customer/user-facing impact: what broke, for whom, how badly, since when.
    pub impact: String,
    /// Resources implicated in the root cause, e.g. "deployment/orders-api", "dynamodb-table/orders".
    #[serde(default)]
    pub affected_resources: Vec<String>,
    /// Observations that support the conclusion, each citing tool evidence ids.
    pub evidence: Vec<EvidenceItem>,
    /// Chronological sequence of relevant events.
    #[serde(default)]
    pub timeline: Vec<TimelineEntry>,
    /// Mitigation and fixes, immediate first.
    pub remediation: Vec<RemediationStep>,
    /// Hypotheses that were considered and rejected, with the reason.
    #[serde(default)]
    pub ruled_out: Vec<RuledOutHypothesis>,
    /// What remains uncertain and what evidence would resolve it.
    #[serde(default)]
    pub open_questions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceItem {
    /// Evidence id(s) of the tool result(s) this is based on, e.g. "E3".
    pub source_refs: Vec<String>,
    /// What the evidence shows, in one sentence.
    pub finding: String,
    /// Optional short verbatim excerpt copied from the tool output.
    #[serde(default)]
    pub quote: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelineEntry {
    /// RFC 3339 timestamp (UTC), as observed in the evidence.
    pub time: String,
    pub event: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Horizon {
    /// Stop the bleeding now (rollback, failover, scale, revert).
    Immediate,
    /// Durable fix of the cause.
    Fix,
    /// Prevent recurrence / detect sooner.
    Prevention,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemediationStep {
    pub action: String,
    pub horizon: Horizon,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuledOutHypothesis {
    pub hypothesis: String,
    /// Why the evidence contradicts it (timing, scope, error signature…).
    pub reason: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
}

impl RootCauseReport {
    /// JSON Schema for the report, with subschemas inlined (tool-input schemas are most
    /// portable across providers without `$ref`).
    pub fn json_schema() -> Value {
        let generator = schemars::generate::SchemaSettings::draft07()
            .with(|s| s.inline_subschemas = true)
            .into_generator();
        let schema = generator.into_root_schema_for::<Self>();
        let mut v = serde_json::to_value(schema).expect("schema serialises");
        if let Some(obj) = v.as_object_mut() {
            obj.remove("$schema");
            obj.remove("title");
        }
        v
    }

    /// Validates semantic constraints the schema cannot express.
    pub fn validate(&self, known_refs: &[String], categories: &[String]) -> Result<(), Vec<String>> {
        let mut problems = Vec::new();
        if !(0.0..=1.0).contains(&self.confidence) {
            problems.push(format!("confidence must be within 0..1, got {}", self.confidence));
        }
        if !categories.is_empty() && !categories.iter().any(|c| c == &self.root_cause_category) {
            problems.push(format!(
                "root_cause_category '{}' is not one of the allowed slugs: {}",
                self.root_cause_category,
                categories.join(", ")
            ));
        }
        if self.evidence.is_empty() {
            problems.push("evidence must contain at least one item citing tool results".into());
        }
        let unknown: Vec<&String> = self
            .cited_refs()
            .into_iter()
            .filter(|r| !known_refs.contains(r))
            .collect();
        if !unknown.is_empty() {
            problems.push(format!(
                "cited evidence ids that do not exist: {} (valid ids: {})",
                unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                known_refs.join(", ")
            ));
        }
        if problems.is_empty() { Ok(()) } else { Err(problems) }
    }

    /// Every evidence id referenced anywhere in the report.
    pub fn cited_refs(&self) -> Vec<&String> {
        self.evidence
            .iter()
            .flat_map(|e| &e.source_refs)
            .chain(self.timeline.iter().flat_map(|t| &t.source_refs))
            .chain(self.ruled_out.iter().flat_map(|r| &r.source_refs))
            .collect()
    }

    /// Renders the report as Markdown (without investigation statistics).
    pub fn to_markdown(&self, title: &str) -> String {
        let mut md = String::new();
        let _ = writeln!(md, "# Incident report: {title}\n");
        let _ = writeln!(md, "{}\n", self.summary);
        let _ = writeln!(md, "## Root cause\n");
        let _ = writeln!(md, "- **Category:** `{}`", self.root_cause_category);
        let _ = writeln!(md, "- **Confidence:** {:.0}%", self.confidence * 100.0);
        if !self.affected_resources.is_empty() {
            let _ = writeln!(md, "- **Affected:** {}", self.affected_resources.join(", "));
        }
        let _ = writeln!(md, "\n{}\n", self.root_cause);
        let _ = writeln!(md, "## Impact\n\n{}\n", self.impact);
        if !self.timeline.is_empty() {
            let _ = writeln!(md, "## Timeline\n\n| Time (UTC) | Event | Evidence |\n|---|---|---|");
            for t in &self.timeline {
                let _ = writeln!(
                    md,
                    "| {} | {} | {} |",
                    t.time,
                    escape(&t.event),
                    t.source_refs.join(", ")
                );
            }
            md.push('\n');
        }
        let _ = writeln!(md, "## Evidence\n\n| Ref | Finding | Quote |\n|---|---|---|");
        for e in &self.evidence {
            let quote = e
                .quote
                .as_deref()
                .map(|q| format!("`{}`", escape(q)))
                .unwrap_or_default();
            let _ = writeln!(
                md,
                "| {} | {} | {} |",
                e.source_refs.join(", "),
                escape(&e.finding),
                quote
            );
        }
        md.push('\n');
        if !self.ruled_out.is_empty() {
            let _ = writeln!(md, "## Ruled out\n\n| Hypothesis | Why not | Evidence |\n|---|---|---|");
            for r in &self.ruled_out {
                let _ = writeln!(
                    md,
                    "| {} | {} | {} |",
                    escape(&r.hypothesis),
                    escape(&r.reason),
                    r.source_refs.join(", ")
                );
            }
            md.push('\n');
        }
        let _ = writeln!(md, "## Remediation\n");
        for r in &self.remediation {
            let _ = writeln!(md, "- **{:?}:** {}", r.horizon, r.action);
        }
        if !self.open_questions.is_empty() {
            let _ = writeln!(md, "\n## Open questions (what the agent is unsure about)\n");
            for q in &self.open_questions {
                let _ = writeln!(md, "- {q}");
            }
        }
        md
    }

    /// All remediation actions joined (for scoring).
    pub fn remediation_text(&self) -> String {
        self.remediation
            .iter()
            .map(|r| r.action.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Findings and quotes joined (for scoring).
    pub fn evidence_text(&self) -> String {
        self.evidence
            .iter()
            .map(|e| format!("{} {}", e.finding, e.quote.as_deref().unwrap_or("")))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn sample() -> RootCauseReport {
        RootCauseReport {
            summary: "Checkout pods are OOMKilled because the price cache grows without bound.".into(),
            root_cause_category: "application-memory-leak".into(),
            root_cause: "Unbounded in-process price cache leaks memory until the 512Mi limit.".into(),
            confidence: 0.85,
            impact: "Intermittent 5xx on checkout for 3 hours.".into(),
            affected_resources: vec!["deployment/checkout-api".into()],
            evidence: vec![EvidenceItem {
                source_refs: vec!["E1".into()],
                finding: "Container last terminated with OOMKilled, exit code 137".into(),
                quote: Some("OOMKilled".into()),
            }],
            timeline: vec![],
            remediation: vec![RemediationStep {
                action: "Bound the cache".into(),
                horizon: Horizon::Fix,
            }],
            ruled_out: vec![],
            open_questions: vec!["Which release introduced the cache?".into()],
        }
    }

    #[test]
    fn schema_is_inlined_object() {
        let schema = RootCauseReport::json_schema();
        assert_eq!(schema["type"], "object");
        let text = schema.to_string();
        assert!(!text.contains("$ref"), "subschemas must be inlined: {text}");
        let required = schema["required"].as_array().unwrap();
        assert!(required.iter().any(|r| r == "root_cause_category"));
    }

    #[test]
    fn validation_catches_unknown_refs_and_categories() {
        let r = sample();
        assert!(r.validate(&["E1".into()], &["application-memory-leak".into()]).is_ok());
        let errs = r.validate(&["E2".into()], &["bad-release".into()]).unwrap_err();
        assert_eq!(errs.len(), 2);
    }

    #[test]
    fn renders_markdown() {
        let md = sample().to_markdown("checkout OOM");
        assert!(md.contains("## Open questions"));
        assert!(md.contains("| E1 |"));
    }
}
