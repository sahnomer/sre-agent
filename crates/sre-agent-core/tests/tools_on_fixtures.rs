//! Evidence tools over the real scenario fixtures: the outputs must surface the discriminating
//! evidence for each variant (and stay compact).

mod common;

use serde_json::json;
use sre_agent_core::evidence::ToolContext;
use sre_agent_core::evidence::fixture::FixtureBundle;
use sre_agent_core::time::TimeWindow;

async fn call(variant: &str, tool: &str, args: serde_json::Value) -> String {
    let bundle = FixtureBundle::load(common::aws_5xx_fixture(variant)).expect("fixture loads");
    let ctx = ToolContext {
        window: TimeWindow::unbounded(bundle.anchor_time()),
    };
    let toolbox = bundle.toolbox();
    let out = toolbox.call(tool, &args, &ctx).await;
    assert!(!out.is_error, "{tool} failed: {}", out.content);
    out.content
}

#[tokio::test]
async fn every_fixture_loads_with_an_alert() {
    for v in [
        "bad-release",
        "dynamodb-throttling",
        "alb-target-sg-change",
        "expired-certificate",
    ] {
        let b = FixtureBundle::load(common::aws_5xx_fixture(v)).unwrap();
        let alert = b.alert.as_ref().expect("alert.json present");
        assert_eq!(alert.title, "orders-api-alb-5xx-rate", "{v}");
        assert!(
            !b.k8s.is_empty() && !b.logs.is_empty() && !b.series.is_empty() && !b.cloudtrail.is_empty(),
            "{v}"
        );
    }
}

#[tokio::test]
async fn deploy_history_shows_rollouts_relative_to_alert() {
    let out = call("dynamodb-throttling", "deploy_history", json!({})).await;
    assert!(out.contains("rollout deployment/orders-api"), "{out}");
    assert!(out.contains("before alert"), "{out}");
    assert!(out.contains("2.7.4"), "{out}");
}

#[tokio::test]
async fn logs_search_groups_throttling_errors() {
    let out = call(
        "dynamodb-throttling",
        "logs_search",
        json!({"pattern": "ProvisionedThroughputExceeded"}),
    )
    .await;
    assert!(out.contains("pattern(s)"), "{out}");
    assert!(out.contains("orders-api"), "{out}");
}

#[tokio::test]
async fn cloudtrail_reveals_security_group_revoke() {
    let out = call(
        "alb-target-sg-change",
        "cloudtrail_lookup_events",
        json!({"event_source": "ec2"}),
    )
    .await;
    assert!(out.contains("RevokeSecurityGroupIngress"), "{out}");
    assert!(out.contains("terraform-ci"), "{out}");
}

#[tokio::test]
async fn cloudwatch_metrics_distinguish_elb_from_target_errors() {
    let elb = call(
        "alb-target-sg-change",
        "cloudwatch_get_metric_data",
        json!({"namespace": "AWS/ApplicationELB", "metric_name": "HTTPCode_ELB_5XX_Count"}),
    )
    .await;
    assert!(elb.contains("largest step"), "{elb}");
    let target = call(
        "alb-target-sg-change",
        "cloudwatch_get_metric_data",
        json!({"namespace": "AWS/ApplicationELB", "metric_name": "HTTPCode_Target_5XX_Count"}),
    )
    .await;
    assert!(
        !target.contains("largest step: +"),
        "target 5xx should not rise: {target}"
    );
}

#[tokio::test]
async fn prometheus_query_evaluates_selector() {
    let out = call(
        "expired-certificate",
        "prometheus_query",
        json!({"query": "probe_success{instance=\"payments.example.com:443\"}"}),
    )
    .await;
    assert!(out.contains("payments.example.com"), "{out}");
    assert!(out.contains("min=0"), "{out}");
}

#[tokio::test]
async fn kubernetes_tools_work_on_fixtures() {
    let pods = call("bad-release", "k8s_list", json!({"kind": "pods", "namespace": "shop"})).await;
    assert!(pods.contains("orders-api"), "{pods}");
    let history = call(
        "bad-release",
        "k8s_rollout_history",
        json!({"namespace": "shop", "deployment": "orders-api"}),
    )
    .await;
    assert!(history.contains("revision 14"), "{history}");
    let logs = call(
        "bad-release",
        "k8s_pod_logs",
        json!({"namespace": "shop", "pod": "orders-api", "grep": "panic"}),
    )
    .await;
    assert!(logs.contains("nil pointer"), "{logs}");
}

#[tokio::test]
async fn aws_describe_lists_operations_and_filters() {
    let out = call(
        "alb-target-sg-change",
        "aws_describe",
        json!({"operation": "elbv2:DescribeTargetHealth", "filter": "Target.Timeout"}),
    )
    .await;
    assert!(out.contains("Target.Timeout"), "{out}");
}

#[tokio::test]
async fn unknown_tool_and_bad_args_are_tool_errors() {
    let bundle = FixtureBundle::load(common::aws_5xx_fixture("bad-release")).unwrap();
    let ctx = ToolContext {
        window: TimeWindow::unbounded(bundle.anchor_time()),
    };
    let tb = bundle.toolbox();
    assert!(tb.call("nope", &json!({}), &ctx).await.is_error);
    let bad = tb
        .call("k8s_describe", &json!({"kind": "secret", "name": "x"}), &ctx)
        .await;
    assert!(bad.is_error && bad.content.contains("Secrets"));
}

#[tokio::test]
async fn outputs_are_truncated_to_the_cap() {
    let bundle = FixtureBundle::load(common::aws_5xx_fixture("bad-release")).unwrap();
    let ctx = ToolContext {
        window: TimeWindow::unbounded(bundle.anchor_time()),
    };
    let tb = bundle.toolbox().with_max_output_chars(800);
    let out = tb
        .call(
            "k8s_describe",
            &json!({"kind": "Deployment", "name": "orders-api", "namespace": "shop"}),
            &ctx,
        )
        .await;
    assert!(out.content.chars().count() < 1_000, "{}", out.content.len());
    assert!(out.content.contains("truncated"));
}
