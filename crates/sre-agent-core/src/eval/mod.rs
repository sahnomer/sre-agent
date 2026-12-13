//! The evaluation harness: run the agent over every scenario variant and score it.
//!
//! ```text
//! Catalog::discover(scenarios/) ─► select(consumers ∋ sre-agent | --all, --filter)
//!        │
//!        ▼   for each case × repeat (bounded concurrency)
//! FixtureBundle ─► Toolbox ─► Investigator(llm) ─► Investigation ─► score() ─► CaseResult
//!        │
//!        ▼
//! Scorecard (JSON + Markdown + terminal table) ──► compare(A, B)
//! ```

pub mod baselines;
pub mod compare;
pub mod score;
pub mod scorecard;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::Utc;
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};

pub use compare::{Comparison, compare};
pub use score::{CaseScore, score};
pub use scorecard::{CaseResult, RunMeta, Scorecard, Summary};

use crate::agent::{AgentConfig, Investigator, StopReason};
use crate::evidence::fixture::FixtureBundle;
use crate::llm::LlmClient;
use crate::scenario::{Case, Skipped, synthetic_alert};
use crate::time::TimeWindow;

/// Creates the LLM client for one case (scripted baselines need the case; Bedrock ignores it).
pub type LlmFactory = Arc<dyn Fn(&Case) -> Arc<dyn LlmClient> + Send + Sync>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalOptions {
    pub label: String,
    pub repeat: usize,
    pub concurrency: usize,
    pub agent: AgentConfig,
    pub max_tool_output_chars: usize,
    /// Where per-case reports/transcripts are written (`None` = don't write).
    pub artifacts_dir: Option<PathBuf>,
    /// Stop starting new cases once the estimated spend reaches this many USD.
    pub max_cost_usd: Option<f64>,
}

impl Default for EvalOptions {
    fn default() -> Self {
        Self {
            label: "run".into(),
            repeat: 1,
            concurrency: 2,
            agent: AgentConfig::default(),
            max_tool_output_chars: crate::evidence::Toolbox::DEFAULT_MAX_OUTPUT_CHARS,
            artifacts_dir: None,
            max_cost_usd: None,
        }
    }
}

/// Runs one case once.
pub async fn run_case(case: &Case, llm: Arc<dyn LlmClient>, opts: &EvalOptions, repeat: usize) -> CaseResult {
    let bundle = match FixtureBundle::load(&case.fixture_dir) {
        Ok(b) => b,
        Err(e) => return CaseResult::errored(case, repeat, llm.model_id(), format!("{e:#}")),
    };
    let anchor = bundle.anchor_time();
    let mut alert = bundle.alert.clone().unwrap_or_else(|| synthetic_alert(&case.scenario));
    alert.started_at.get_or_insert(anchor);
    let toolbox = bundle.toolbox().with_max_output_chars(opts.max_tool_output_chars);
    let investigator = Investigator::new(llm, toolbox, opts.agent.clone());
    let investigation = investigator.investigate(&alert, TimeWindow::unbounded(anchor)).await;
    let case_score = score(investigation.report.as_ref(), &investigation.evidence, &case.expected);

    let mut artifact = None;
    if let Some(dir) = &opts.artifacts_dir {
        let stem = format!("{}__{}__r{}", case.scenario.id, case.variant, repeat);
        let cases_dir = dir.join("cases");
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&cases_dir)?;
            std::fs::write(cases_dir.join(format!("{stem}.md")), investigation.to_markdown())?;
            std::fs::write(
                cases_dir.join(format!("{stem}.json")),
                serde_json::to_string_pretty(&investigation).unwrap_or_default(),
            )
        };
        match write() {
            Ok(()) => artifact = Some(format!("cases/{stem}.md")),
            Err(e) => tracing::warn!(error = %e, "could not write case artifacts"),
        }
    }

    CaseResult {
        scenario: case.scenario.id.clone(),
        variant: case.variant.clone(),
        repeat,
        model_id: investigation.model_id.clone(),
        error: match &investigation.stop_reason {
            StopReason::LlmError(e) => Some(e.clone()),
            _ => None,
        },
        stop_reason: investigation.stop_reason.clone(),
        steps: investigation.steps.len(),
        tool_calls: investigation.tool_call_count(),
        input_tokens: investigation.usage.input_tokens,
        output_tokens: investigation.usage.output_tokens,
        cost_usd: investigation.cost.map(|c| c.usd),
        latency_ms: investigation.latency_ms,
        score: case_score,
        artifact,
    }
}

/// Runs every case `opts.repeat` times with bounded concurrency and builds the scorecard.
pub async fn run_eval(cases: Vec<Case>, skipped: Vec<Skipped>, factory: LlmFactory, opts: &EvalOptions) -> Scorecard {
    let started_at = Utc::now();
    let model_id = cases
        .first()
        .map(|c| factory(c).model_id().to_string())
        .unwrap_or_else(|| "n/a".into());
    let jobs: Vec<(Case, usize)> = cases
        .iter()
        .flat_map(|c| (0..opts.repeat.max(1)).map(move |r| (c.clone(), r)))
        .collect();
    let total = jobs.len();
    // Spend so far in micro-dollars, shared by concurrent jobs for the cost guard.
    let spent = Arc::new(AtomicU64::new(0));
    let mut results: Vec<CaseResult> = futures::stream::iter(jobs.into_iter().enumerate().map(|(i, (case, r))| {
        let factory = factory.clone();
        let spent = spent.clone();
        async move {
            let spent_usd = spent.load(Ordering::Relaxed) as f64 / 1e6;
            if let Some(limit) = opts.max_cost_usd
                && spent_usd >= limit
            {
                let msg = format!("not run: cost budget ${limit:.2} exhausted (spent ${spent_usd:.2})");
                return CaseResult::errored(&case, r, "n/a", msg);
            }
            tracing::info!(case = %case.key(), repeat = r, "running {}/{}", i + 1, total);
            let llm = factory(&case);
            let result = run_case(&case, llm, opts, r).await;
            spent.fetch_add((result.cost_usd.unwrap_or(0.0) * 1e6) as u64, Ordering::Relaxed);
            result
        }
    }))
    .buffer_unordered(opts.concurrency.max(1))
    .collect()
    .await;
    results.sort_by(|a, b| (&a.scenario, &a.variant, a.repeat).cmp(&(&b.scenario, &b.variant, b.repeat)));

    let summary = Summary::from_results(&results);
    let scorecard = Scorecard {
        meta: RunMeta {
            label: opts.label.clone(),
            model_id,
            prompt_id: opts.agent.prompt_id(),
            started_at,
            finished_at: Utc::now(),
            repeat: opts.repeat.max(1),
            budget: opts.agent.budget,
            cases: cases.len(),
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        summary,
        cases: results,
        skipped,
    };
    if let Some(dir) = &opts.artifacts_dir
        && let Err(e) = scorecard.write_to(dir)
    {
        tracing::warn!(error = %e, "could not write scorecard");
    }
    scorecard
}
