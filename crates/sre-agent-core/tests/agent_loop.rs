//! The investigation loop driven by a scripted LLM over real fixtures.

mod common;

use std::sync::Arc;

use serde_json::json;
use sre_agent_core::agent::{AgentConfig, Budget, Investigator, StopReason, report_input};
use sre_agent_core::evidence::fixture::FixtureBundle;
use sre_agent_core::llm::{ChatResponse, ContentBlock, LlmClient, Role, ScriptedLlm};
use sre_agent_core::time::TimeWindow;

fn setup(variant: &str) -> (FixtureBundle, sre_agent_core::Alert, TimeWindow) {
    let bundle = FixtureBundle::load(common::aws_5xx_fixture(variant)).unwrap();
    let alert = bundle.alert.clone().unwrap();
    let window = TimeWindow::unbounded(bundle.anchor_time());
    (bundle, alert, window)
}

fn config() -> AgentConfig {
    AgentConfig {
        categories: vec!["bad-release".into(), "dependency-throttling".into(), "other".into()],
        ..AgentConfig::default()
    }
}

#[tokio::test]
async fn tool_loop_assigns_evidence_ids_and_accepts_report() {
    let (bundle, alert, window) = setup("dynamodb-throttling");
    let llm = Arc::new(ScriptedLlm::new([
        ChatResponse::tool_calls([
            ("deploy_history", json!({})),
            ("logs_search", json!({"pattern": "ProvisionedThroughputExceeded"})),
        ]),
        ChatResponse::tool_calls([(
            "submit_report",
            report_input(
                "dependency-throttling",
                "orders table throttled by the reindex Scan",
                &["E2"],
            ),
        )]),
    ]));
    let inv = Investigator::new(llm.clone(), bundle.toolbox(), config())
        .investigate(&alert, window)
        .await;

    assert_eq!(inv.stop_reason, StopReason::Submitted);
    assert_eq!(inv.evidence.len(), 2);
    assert_eq!(inv.evidence[0].id, "E1");
    assert_eq!(inv.evidence[1].tool, "logs_search");
    assert_eq!(
        inv.report.as_ref().unwrap().root_cause_category,
        "dependency-throttling"
    );
    assert!(inv.usage.input_tokens > 0 && inv.cost.is_some());

    // The second request carries both tool results, labelled with their evidence ids, in one
    // user message (parallel tool results must not be split across messages).
    let reqs = llm.requests();
    let last = reqs[1].messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    let labels: Vec<bool> = last
        .content
        .iter()
        .map(|b| matches!(b, ContentBlock::ToolResult { content, .. } if content.starts_with("[E")))
        .collect();
    assert_eq!(labels, vec![true, true]);
    // The system prompt and the alert are present.
    assert!(reqs[0].system.contains("hypothes"));
    assert!(
        matches!(&reqs[0].messages[0].content[0], ContentBlock::Text { text } if text.contains("orders-api-alb-5xx-rate"))
    );
}

#[tokio::test]
async fn invalid_report_is_sent_back_for_correction() {
    let (bundle, alert, window) = setup("bad-release");
    let llm = Arc::new(ScriptedLlm::new([
        ChatResponse::tool_calls([("deploy_history", json!({}))]),
        // Cites a non-existent id and an unknown category.
        ChatResponse::tool_calls([("submit_report", report_input("made-up", "x", &["E7"]))]),
        ChatResponse::tool_calls([(
            "submit_report",
            report_input("bad-release", "2.8.0 nil pointer", &["E1"]),
        )]),
    ]));
    let inv = Investigator::new(llm.clone(), bundle.toolbox(), config())
        .investigate(&alert, window)
        .await;
    assert_eq!(inv.stop_reason, StopReason::Submitted);
    assert_eq!(inv.report.unwrap().root_cause_category, "bad-release");
    let reqs = llm.requests();
    let rejection = reqs[2].messages.last().unwrap();
    assert!(
        matches!(&rejection.content[0], ContentBlock::ToolResult { content, is_error: true, .. } if content.contains("E7") && content.contains("made-up"))
    );
}

#[tokio::test]
async fn step_budget_forces_finalisation_with_submit_only() {
    let (bundle, alert, window) = setup("bad-release");
    let llm = Arc::new(ScriptedLlm::new([
        ChatResponse::tool_calls([("deploy_history", json!({}))]),
        ChatResponse::tool_calls([("k8s_events", json!({}))]),
        ChatResponse::tool_calls([("submit_report", report_input("bad-release", "release", &["E1"]))]),
    ]));
    let cfg = AgentConfig {
        budget: Budget {
            max_steps: 3,
            max_total_tokens: 1_000_000,
        },
        ..config()
    };
    let inv = Investigator::new(llm.clone(), bundle.toolbox(), cfg)
        .investigate(&alert, window)
        .await;
    assert_eq!(inv.stop_reason, StopReason::Submitted);
    let reqs = llm.requests();
    assert_eq!(reqs[2].tools.len(), 1, "final turn offers only submit_report");
    assert_eq!(reqs[2].tools[0].name, "submit_report");
    assert!(reqs[0].tools.len() > 5);
}

#[tokio::test]
async fn token_budget_stops_runaway_investigations() {
    let (bundle, alert, window) = setup("bad-release");
    let turns = (0..10).map(|_| ChatResponse::tool_calls([("logs_search", json!({}))]).with_usage(40_000, 500));
    let llm = Arc::new(ScriptedLlm::new(turns));
    let cfg = AgentConfig {
        budget: Budget {
            max_steps: 10,
            max_total_tokens: 100_000,
        },
        ..config()
    };
    let inv = Investigator::new(llm.clone(), bundle.toolbox(), cfg)
        .investigate(&alert, window)
        .await;
    assert!(inv.report.is_none());
    assert!(matches!(
        inv.stop_reason,
        StopReason::TokenBudgetExhausted | StopReason::StepBudgetExhausted
    ));
    assert!(llm.requests().len() <= 4, "stopped early: {}", llm.requests().len());
    // Once under pressure only submit_report is offered.
    assert_eq!(llm.requests().last().unwrap().tools.len(), 1);
}

#[tokio::test]
async fn plain_text_answers_are_nudged_then_abandoned() {
    let (bundle, alert, window) = setup("bad-release");
    let llm = Arc::new(ScriptedLlm::new([
        ChatResponse::text("I think it's the deploy."),
        ChatResponse::text("Definitely the deploy."),
        ChatResponse::text("The deploy."),
    ]));
    let inv = Investigator::new(llm.clone(), bundle.toolbox(), config())
        .investigate(&alert, window)
        .await;
    assert_eq!(inv.stop_reason, StopReason::NoProgress);
    assert!(inv.report.is_none());
}

#[tokio::test]
async fn llm_errors_end_the_run_gracefully() {
    let (bundle, alert, window) = setup("bad-release");
    let llm: Arc<dyn LlmClient> = Arc::new(ScriptedLlm::new([]));
    let inv = Investigator::new(llm, bundle.toolbox(), config())
        .investigate(&alert, window)
        .await;
    assert!(matches!(inv.stop_reason, StopReason::LlmError(_)));
    assert!(inv.to_markdown().contains("No report"));
}

#[tokio::test]
async fn markdown_report_includes_ledger() {
    let (bundle, alert, window) = setup("bad-release");
    let llm = Arc::new(ScriptedLlm::new([
        ChatResponse::tool_calls([("deploy_history", json!({}))]),
        ChatResponse::tool_calls([(
            "submit_report",
            report_input("bad-release", "2.8.0 introduced a nil pointer panic", &["E1"]),
        )]),
    ]));
    let inv = Investigator::new(llm, bundle.toolbox(), config())
        .investigate(&alert, window)
        .await;
    let md = inv.to_markdown();
    assert!(md.contains("## Root cause"));
    assert!(md.contains("### Evidence ledger"));
    assert!(md.contains("| E1 | `deploy_history`"));
}
