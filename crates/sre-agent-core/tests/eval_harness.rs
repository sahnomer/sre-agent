//! The eval harness end to end, with scripted baselines instead of a real model.

mod common;

use std::sync::Arc;

use sre_agent_core::agent::AgentConfig;
use sre_agent_core::eval::{EvalOptions, LlmFactory, Scorecard, baselines, compare, run_eval};
use sre_agent_core::llm::LlmClient;
use sre_agent_core::scenario::{Case, Catalog};

fn catalog() -> Catalog {
    Catalog::discover(&common::scenarios_root()).expect("catalog")
}

fn options(dir: Option<std::path::PathBuf>, cat: &Catalog, label: &str) -> EvalOptions {
    let mut categories = cat.categories();
    categories.push("other".into());
    EvalOptions {
        label: label.into(),
        concurrency: 4,
        agent: AgentConfig {
            categories,
            ..AgentConfig::default()
        },
        artifacts_dir: dir,
        ..EvalOptions::default()
    }
}

fn aws_cases(cat: &Catalog) -> Vec<Case> {
    cat.select(false, Some("elevated-5xx-after-deploy"))
}

#[test]
fn catalog_contains_the_aws_scenario_for_sre_agent() {
    let cat = catalog();
    let cases = aws_cases(&cat);
    let variants: Vec<&str> = cases.iter().map(|c| c.variant.as_str()).collect();
    for v in [
        "bad-release",
        "dynamodb-throttling",
        "alb-target-sg-change",
        "expired-certificate",
    ] {
        assert!(variants.contains(&v), "missing {v} in {variants:?}");
    }
    for c in &cases {
        assert!(
            !c.expected.red_herrings.is_empty(),
            "{} must plant a red herring",
            c.key()
        );
    }
}

#[tokio::test]
async fn oracle_scores_near_perfect_and_writes_artifacts() {
    let cat = catalog();
    let tmp = tempfile::tempdir().unwrap();
    let factory: LlmFactory =
        Arc::new(|case: &Case| Arc::new(baselines::oracle(case.expected.clone())) as Arc<dyn LlmClient>);
    let card = run_eval(
        aws_cases(&cat),
        vec![],
        factory,
        &options(Some(tmp.path().to_path_buf()), &cat, "oracle"),
    )
    .await;

    assert_eq!(card.summary.runs, 4);
    assert_eq!(card.summary.passed, 4, "{}", card.render_terminal());
    assert_eq!(card.summary.red_herring_blame_rate, 0.0);
    assert!(card.summary.mean_composite > 0.85, "{}", card.render_terminal());
    assert!(tmp.path().join("scorecard.json").exists());
    assert!(tmp.path().join("scorecard.md").exists());
    assert!(card.cases.iter().all(|c| c.artifact.is_some()));
    let reloaded = Scorecard::load(&tmp.path().join("scorecard.json")).unwrap();
    assert_eq!(reloaded.summary.passed, card.summary.passed);
    assert!((reloaded.summary.brier - card.summary.brier).abs() < 1e-9);
}

#[tokio::test]
async fn blame_latest_deploy_baseline_is_caught_by_red_herring_penalty() {
    let cat = catalog();
    let factory: LlmFactory = Arc::new(|_: &Case| Arc::new(baselines::blame_latest_deploy()) as Arc<dyn LlmClient>);
    let card = run_eval(aws_cases(&cat), vec![], factory, &options(None, &cat, "blame-deploy")).await;
    let by_variant = |v: &str| card.cases.iter().find(|c| c.variant == v).unwrap();

    assert!(
        by_variant("bad-release").score.category_match,
        "the deploy really is the cause here"
    );
    for v in ["dynamodb-throttling", "alb-target-sg-change", "expired-certificate"] {
        let c = by_variant(v);
        assert!(!c.score.passed, "{v} should fail");
        assert!(
            c.score.red_herring_blamed(),
            "{v} should be flagged for blaming the innocent deploy: {:?}",
            c.score
        );
    }
    assert!(card.summary.red_herring_blame_rate >= 0.75);
}

#[tokio::test]
async fn comparison_reports_regressions_and_fixes() {
    let cat = catalog();
    let oracle: LlmFactory =
        Arc::new(|case: &Case| Arc::new(baselines::oracle(case.expected.clone())) as Arc<dyn LlmClient>);
    let naive: LlmFactory = Arc::new(|_: &Case| Arc::new(baselines::blame_latest_deploy()) as Arc<dyn LlmClient>);
    let a = run_eval(aws_cases(&cat), vec![], naive, &options(None, &cat, "naive")).await;
    let b = run_eval(aws_cases(&cat), vec![], oracle, &options(None, &cat, "oracle")).await;
    let cmp = compare(&a, &b);
    assert!(cmp.b.pass_rate > cmp.a.pass_rate);
    let fixed = cmp.rows.iter().filter(|r| format!("{:?}", r.change) == "Fixed").count();
    assert!(fixed >= 3, "{}", cmp.render_terminal());
    assert!(cmp.to_markdown().contains("| pass rate |"));
}

#[tokio::test]
async fn every_discovered_case_runs_without_crashing() {
    // Other teams add scenarios concurrently; the harness must cope with whatever is there.
    let cat = catalog();
    let all = cat.select(true, None);
    let factory: LlmFactory =
        Arc::new(|case: &Case| Arc::new(baselines::oracle(case.expected.clone())) as Arc<dyn LlmClient>);
    let card = run_eval(all.clone(), cat.skipped.clone(), factory, &options(None, &cat, "all")).await;
    assert_eq!(card.summary.runs, all.len());
    let _ = card.render_terminal();
    let _ = card.to_markdown();
}

#[tokio::test]
async fn repeats_are_aggregated() {
    let cat = catalog();
    let factory: LlmFactory =
        Arc::new(|case: &Case| Arc::new(baselines::oracle(case.expected.clone())) as Arc<dyn LlmClient>);
    let mut opts = options(None, &cat, "repeat");
    opts.repeat = 2;
    let cases: Vec<Case> = aws_cases(&cat).into_iter().take(1).collect();
    let card = run_eval(cases, vec![], factory, &opts).await;
    assert_eq!(card.summary.runs, 2);
    assert_eq!(card.cases[1].repeat, 1);
}

#[tokio::test]
async fn cost_guard_stops_starting_new_cases() {
    use sre_agent_core::llm::{ChatResponse, ScriptedLlm};
    let cat = catalog();
    // ScriptedLlm is priced at a nominal $1/M input tokens: each case below costs $1.
    let factory: LlmFactory = Arc::new(|_: &Case| {
        let turns = (0..3).map(|_| ChatResponse::text("no tools").with_usage(1_000_000, 0));
        Arc::new(ScriptedLlm::new(turns)) as Arc<dyn LlmClient>
    });
    let mut opts = options(None, &cat, "guard");
    opts.concurrency = 1;
    opts.max_cost_usd = Some(0.5);
    let card = run_eval(aws_cases(&cat), vec![], factory, &opts).await;
    let not_run = card
        .cases
        .iter()
        .filter(|c| c.error.as_deref().is_some_and(|e| e.contains("cost budget")))
        .count();
    assert_eq!(
        not_run, 3,
        "the first case spends past the budget, the rest are not started"
    );
}
