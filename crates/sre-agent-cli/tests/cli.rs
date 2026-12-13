//! End-to-end tests of the `sre-agent` binary. Only scripted LLMs are used — no AWS calls.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_sre-agent"));
    // Never pick up a developer's config or model override in tests.
    c.env_remove("SRE_AGENT_CONFIG").env_remove("SRE_AGENT_MODEL_ID");
    c
}

fn scenarios() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scenarios")
}

fn fixture(variant: &str) -> PathBuf {
    scenarios().join("aws/elevated-5xx-after-deploy/fixtures").join(variant)
}

#[test]
fn eval_with_oracle_writes_scorecards_and_compare_works() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |llm: &str, out: &str| {
        let o = bin()
            .args([
                "eval",
                "--llm",
                llm,
                "--filter",
                "elevated-5xx-after-deploy",
                "--scenarios",
            ])
            .arg(scenarios())
            .arg("--out")
            .arg(tmp.path().join(out))
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let oracle = run("oracle", "a");
    assert!(oracle.contains("pass 4/4"), "{oracle}");
    let naive = run("blame-deploy", "b");
    assert!(naive.contains("BLAMED"), "{naive}");
    assert!(tmp.path().join("a/scorecard.md").exists());
    assert!(tmp.path().join("a/cases").read_dir().unwrap().count() >= 8);

    let o = bin()
        .arg("compare")
        .arg(tmp.path().join("b/scorecard.json"))
        .arg(tmp.path().join("a/scorecard.json"))
        .arg("--out")
        .arg(tmp.path().join("cmp.md"))
        .output()
        .unwrap();
    assert!(o.status.success());
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(text.contains("Fixed"), "{text}");
    assert!(
        std::fs::read_to_string(tmp.path().join("cmp.md"))
            .unwrap()
            .contains("| pass rate |")
    );
}

#[test]
fn investigate_fixture_with_scripted_llm_prints_report_and_score() {
    let tmp = tempfile::tempdir().unwrap();
    let o = bin()
        .args(["investigate", "--llm", "oracle", "--scenarios"])
        .arg(scenarios())
        .arg("--fixture")
        .arg(fixture("expired-certificate"))
        .arg("--json")
        .arg(tmp.path().join("inv.json"))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let md = String::from_utf8(o.stdout).unwrap();
    assert!(md.contains("# Incident report: orders-api-alb-5xx-rate"), "{md}");
    assert!(md.contains("expired-tls-certificate"));
    assert!(String::from_utf8_lossy(&o.stderr).contains("PASS"));
    let inv: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(tmp.path().join("inv.json")).unwrap()).unwrap();
    assert_eq!(inv["stop_reason"]["kind"], "submitted");
}

#[test]
fn investigate_requires_an_input() {
    let o = bin().args(["investigate", "--llm", "oracle"]).output().unwrap();
    assert!(!o.status.success());
}

#[test]
fn tools_call_on_fixture() {
    let o = bin()
        .arg("tools")
        .arg("--fixture")
        .arg(fixture("alb-target-sg-change"))
        .args([
            "call",
            "cloudtrail_lookup_events",
            "--args",
            r#"{"event_name":"RevokeSecurityGroupIngress"}"#,
        ])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("terraform-ci"));
}

#[test]
fn mcp_server_speaks_json_rpc_over_stdio() {
    let mut child = bin()
        .arg("mcp")
        .arg("--fixture")
        .arg(fixture("dynamodb-throttling"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut send = |v: serde_json::Value| writeln!(stdin, "{v}").unwrap();
    let mut recv = || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    send(serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}}));
    let init = recv();
    assert_eq!(init["result"]["serverInfo"]["name"], "sre-agent");
    send(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    send(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let tools = recv();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"deploy_history") && names.contains(&"cloudwatch_get_metric_data"),
        "{names:?}"
    );
    send(serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "cloudwatch_get_metric_data", "arguments": {"namespace": "AWS/DynamoDB", "metric_name": "ReadThrottleEvents", "dimensions": {"TableName": "orders"}}}}));
    let call = recv();
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("ReadThrottleEvents") && text.contains("largest step"),
        "{text}"
    );
    drop(stdin);
    let _ = child.wait();
}

#[test]
fn example_config_and_alerts_are_valid() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for alert in ["alertmanager-webhook.json", "cloudwatch-alarm-sns.json"] {
        let o = bin()
            .arg("--config")
            .arg(root.join("config/sre-agent.example.toml"))
            .args(["investigate", "--llm", "blame-deploy", "--scenarios"])
            .arg(scenarios())
            .arg("--alert")
            .arg(root.join("examples/alerts").join(alert))
            .arg("--fixture")
            .arg(fixture("bad-release"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{alert}: {}", String::from_utf8_lossy(&o.stderr));
        assert!(String::from_utf8_lossy(&o.stdout).contains("# Incident report"));
    }
}
