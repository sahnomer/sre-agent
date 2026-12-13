//! Scorecards: per-case results, aggregate summary, and renderers (terminal, Markdown, JSON).

use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, Utc};
use comfy_table::{Table, presets::UTF8_FULL_CONDENSED};
use serde::{Deserialize, Serialize};

use super::score::CaseScore;
use crate::agent::{Budget, StopReason};
use crate::scenario::{Case, Skipped};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseResult {
    pub scenario: String,
    pub variant: String,
    pub repeat: usize,
    pub model_id: String,
    pub stop_reason: StopReason,
    pub steps: usize,
    pub tool_calls: usize,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: Option<f64>,
    pub latency_ms: u64,
    pub score: CaseScore,
    pub error: Option<String>,
    /// Relative path of the rendered report, when artifacts were written.
    pub artifact: Option<String>,
}

impl CaseResult {
    pub fn key(&self) -> String {
        format!("{}/{}", self.scenario, self.variant)
    }

    pub(crate) fn errored(case: &Case, repeat: usize, model_id: &str, error: String) -> Self {
        Self {
            scenario: case.scenario.id.clone(),
            variant: case.variant.clone(),
            repeat,
            model_id: model_id.to_string(),
            stop_reason: StopReason::LlmError(error.clone()),
            steps: 0,
            tool_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: None,
            latency_ms: 0,
            score: super::score::score(None, &[], &case.expected),
            error: Some(error),
            artifact: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMeta {
    pub label: String,
    pub model_id: String,
    pub prompt_id: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub repeat: usize,
    pub budget: Budget,
    pub cases: usize,
    pub tool_version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub runs: usize,
    pub passed: usize,
    pub pass_rate: f64,
    pub category_accuracy: f64,
    pub mean_composite: f64,
    pub mean_root_cause_recall: f64,
    pub mean_evidence_recall: f64,
    pub mean_remediation_recall: f64,
    pub mean_grounding: f64,
    /// Share of runs whose root cause named a planted red herring.
    pub red_herring_blame_rate: f64,
    /// Share of planted red herrings that were explicitly ruled out.
    pub red_herring_ruled_out_rate: f64,
    pub mean_confidence: f64,
    /// Mean Brier score of confidence vs. correctness (lower is better; 0.25 = coin flip).
    pub brier: f64,
    pub no_report: usize,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cost_usd: f64,
    pub mean_latency_ms: f64,
    pub p95_latency_ms: u64,
    pub mean_steps: f64,
    pub mean_tool_calls: f64,
}

impl Summary {
    pub fn from_results(results: &[CaseResult]) -> Self {
        let n = results.len();
        if n == 0 {
            return Self::default();
        }
        let mean = |f: &dyn Fn(&CaseResult) -> f64| results.iter().map(f).sum::<f64>() / n as f64;
        let passed = results.iter().filter(|r| r.score.passed).count();
        let rh_total: usize = results.iter().map(|r| r.score.red_herrings_total).sum();
        let rh_ruled: usize = results.iter().map(|r| r.score.red_herrings_ruled_out).sum();
        let with_conf: Vec<f64> = results.iter().filter_map(|r| r.score.confidence).collect();
        let mut lat: Vec<u64> = results.iter().map(|r| r.latency_ms).collect();
        lat.sort_unstable();
        let p95_idx = ((n as f64 * 0.95).ceil() as usize).clamp(1, n) - 1;
        Self {
            runs: n,
            passed,
            pass_rate: passed as f64 / n as f64,
            category_accuracy: mean(&|r| f64::from(u8::from(r.score.category_match))),
            mean_composite: mean(&|r| r.score.composite),
            mean_root_cause_recall: mean(&|r| r.score.root_cause_recall),
            mean_evidence_recall: mean(&|r| r.score.evidence_recall),
            mean_remediation_recall: mean(&|r| r.score.remediation_recall),
            mean_grounding: mean(&|r| r.score.grounding),
            red_herring_blame_rate: mean(&|r| f64::from(u8::from(r.score.red_herring_blamed()))),
            red_herring_ruled_out_rate: if rh_total == 0 {
                0.0
            } else {
                rh_ruled as f64 / rh_total as f64
            },
            mean_confidence: if with_conf.is_empty() {
                0.0
            } else {
                with_conf.iter().sum::<f64>() / with_conf.len() as f64
            },
            brier: mean(&|r| r.score.brier),
            no_report: results.iter().filter(|r| r.score.predicted_category.is_none()).count(),
            total_input_tokens: results.iter().map(|r| r.input_tokens).sum(),
            total_output_tokens: results.iter().map(|r| r.output_tokens).sum(),
            total_cost_usd: results.iter().filter_map(|r| r.cost_usd).sum(),
            mean_latency_ms: mean(&|r| r.latency_ms as f64),
            p95_latency_ms: lat[p95_idx],
            mean_steps: mean(&|r| r.steps as f64),
            mean_tool_calls: mean(&|r| r.tool_calls as f64),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scorecard {
    pub meta: RunMeta,
    pub summary: Summary,
    pub cases: Vec<CaseResult>,
    pub skipped: Vec<Skipped>,
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn mark(b: bool) -> &'static str {
    if b { "PASS" } else { "FAIL" }
}

impl Scorecard {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| anyhow::anyhow!("parsing {}: {e}", path.display()))
    }

    /// Writes `scorecard.json` and `scorecard.md` into `dir`.
    pub fn write_to(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join("scorecard.json"),
            serde_json::to_string_pretty(self).unwrap_or_default(),
        )?;
        std::fs::write(dir.join("scorecard.md"), self.to_markdown())
    }

    fn row(r: &CaseResult) -> Vec<String> {
        let s = &r.score;
        vec![
            if r.repeat > 0 {
                format!("{} #{}", r.key(), r.repeat)
            } else {
                r.key()
            },
            s.expected_category.clone(),
            s.predicted_category.clone().unwrap_or_else(|| "—".into()),
            mark(s.passed).into(),
            format!("{:.2}", s.composite),
            pct(s.evidence_recall),
            pct(s.grounding),
            if s.red_herring_blamed() {
                "BLAMED".into()
            } else {
                format!("ok ({}/{} ruled out)", s.red_herrings_ruled_out, s.red_herrings_total)
            },
            s.confidence.map_or_else(|| "—".into(), |c| format!("{c:.2}")),
            format!("{}", r.input_tokens + r.output_tokens),
            r.cost_usd.map_or_else(|| "—".into(), |c| format!("${c:.3}")),
            format!("{:.1}s", r.latency_ms as f64 / 1000.0),
        ]
    }

    const HEADER: [&'static str; 12] = [
        "case",
        "expected",
        "predicted",
        "result",
        "score",
        "evidence",
        "grounded",
        "red herring",
        "conf",
        "tokens",
        "cost",
        "time",
    ];

    /// Terminal table + summary.
    pub fn render_terminal(&self) -> String {
        let mut table = Table::new();
        table.load_style(UTF8_FULL_CONDENSED).set_header(Self::HEADER.to_vec());
        for r in &self.cases {
            table.add_row(Self::row(r));
        }
        let mut out = format!(
            "sre-agent eval · {} · model {} · prompt {}\n{table}\n",
            self.meta.label, self.meta.model_id, self.meta.prompt_id
        );
        out.push_str(&self.summary_lines().join("\n"));
        if !self.skipped.is_empty() {
            let _ = write!(
                out,
                "\nSkipped {} variant(s) without usable fixtures.",
                self.skipped.len()
            );
        }
        out
    }

    fn summary_lines(&self) -> Vec<String> {
        let s = &self.summary;
        vec![
            format!(
                "pass {}/{} ({}) · category accuracy {} · mean score {:.2}",
                s.passed,
                s.runs,
                pct(s.pass_rate),
                pct(s.category_accuracy),
                s.mean_composite
            ),
            format!(
                "evidence recall {} · grounding {} · red herrings blamed {} · ruled out {}",
                pct(s.mean_evidence_recall),
                pct(s.mean_grounding),
                pct(s.red_herring_blame_rate),
                pct(s.red_herring_ruled_out_rate)
            ),
            format!(
                "calibration: mean confidence {:.2} · Brier {:.3} (lower is better)",
                s.mean_confidence, s.brier
            ),
            format!(
                "tokens {} in / {} out · est. cost ${:.3} · latency mean {:.1}s p95 {:.1}s · {:.1} turns, {:.1} tool calls per case",
                s.total_input_tokens,
                s.total_output_tokens,
                s.total_cost_usd,
                s.mean_latency_ms / 1000.0,
                s.p95_latency_ms as f64 / 1000.0,
                s.mean_steps,
                s.mean_tool_calls
            ),
        ]
    }

    pub fn to_markdown(&self) -> String {
        let mut md = format!("# sre-agent eval: {}\n\n", self.meta.label);
        let _ = writeln!(
            md,
            "- Model: `{}`\n- Prompt: `{}`\n- Cases: {} × {} repeat(s) · budget {} turns / {} tokens\n- Run: {} → {}\n",
            self.meta.model_id,
            self.meta.prompt_id,
            self.meta.cases,
            self.meta.repeat,
            self.meta.budget.max_steps,
            self.meta.budget.max_total_tokens,
            self.meta.started_at.format("%Y-%m-%d %H:%M:%SZ"),
            self.meta.finished_at.format("%H:%M:%SZ")
        );
        md.push_str("## Summary\n\n");
        for line in self.summary_lines() {
            let _ = writeln!(md, "- {line}");
        }
        md.push_str("\n## Cases\n\n");
        let _ = writeln!(md, "| {} |", Self::HEADER.join(" | "));
        let _ = writeln!(md, "|{}|", vec!["---"; Self::HEADER.len()].join("|"));
        for r in &self.cases {
            let mut row = Self::row(r);
            if let Some(a) = &r.artifact {
                row[0] = format!("[{}]({a})", row[0]);
            }
            let _ = writeln!(md, "| {} |", row.join(" | ").replace('\n', " "));
        }
        let failures: Vec<&CaseResult> = self.cases.iter().filter(|r| !r.score.passed).collect();
        if !failures.is_empty() {
            md.push_str("\n## Failures\n\n");
            for r in failures {
                let mut why = Vec::new();
                if r.score.predicted_category.is_none() {
                    why.push(format!("no report ({:?})", r.stop_reason));
                } else if !r.score.category_match {
                    why.push(format!(
                        "predicted `{}`",
                        r.score.predicted_category.as_deref().unwrap_or("")
                    ));
                }
                if r.score.red_herring_blamed() {
                    why.push(format!(
                        "blamed red herring: {}",
                        r.score.red_herrings_blamed.join("; ")
                    ));
                }
                if r.score.evidence_recall < 0.5 {
                    why.push(format!("evidence recall {}", pct(r.score.evidence_recall)));
                }
                let _ = writeln!(md, "- **{}**: {}", r.key(), why.join(", "));
            }
        }
        if !self.skipped.is_empty() {
            md.push_str("\n## Skipped\n\n");
            for s in &self.skipped {
                let _ = writeln!(md, "- {}: {}", s.key, s.reason);
            }
        }
        md
    }
}
