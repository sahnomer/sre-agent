//! Scripted "models" that run through the full harness without any LLM call:
//!
//! * [`oracle`] reads the ground truth and writes a near-perfect report — an upper bound that
//!   validates the harness and scorer end to end (it is cheating by construction).
//! * [`blame_latest_deploy`] implements the classic on-call heuristic "it's always the last
//!   deploy": it reads the change history and blames the most recent rollout. It scores well
//!   only when the deploy really is the cause, which makes the red-herring penalty visible.

use regex::Regex;
use serde_json::{Value, json};

use crate::llm::{ChatRequest, ChatResponse, ContentBlock, PolicyLlm};
use crate::prompt::SUBMIT_TOOL;
use crate::scenario::Expected;

/// Evidence ids (`[E3]`) present in the tool results of the latest user message.
fn latest_evidence(req: &ChatRequest) -> Vec<(String, String)> {
    let re = Regex::new(r"^\[(E\d+)\]").expect("static regex");
    req.messages
        .last()
        .map(|m| {
            m.content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::ToolResult { content, .. } => {
                        re.captures(content).map(|c| (c[1].to_string(), content.clone()))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn has_tool(req: &ChatRequest, name: &str) -> bool {
    req.tools.iter().any(|t| t.name == name)
}

/// Upper-bound baseline that copies the answer from `expected.json`.
pub fn oracle(expected: Expected) -> PolicyLlm<impl Fn(&ChatRequest, usize) -> ChatResponse + Send + Sync> {
    PolicyLlm::new("oracle (reads ground truth)", move |req: &ChatRequest, turn: usize| {
        if turn == 0 && has_tool(req, "deploy_history") {
            return ChatResponse::tool_calls([
                ("deploy_history", json!({})),
                ("logs_search", json!({"level": "warn"})),
                ("cloudtrail_lookup_events", json!({})),
            ]);
        }
        let refs: Vec<String> = latest_evidence(req).into_iter().map(|(id, _)| id).collect();
        let first = refs.first().cloned().into_iter().collect::<Vec<_>>();
        let e = &expected;
        let report = json!({
            "summary": format!("Root cause: {}.", e.root_cause_keywords.join(", ")),
            "root_cause_category": e.root_cause_category,
            "root_cause": format!("{} ({})", e.root_cause_keywords.join("; "), e.affected_resources.join(", ")),
            "confidence": 0.9,
            "impact": "Elevated 5xx for customers.",
            "affected_resources": e.affected_resources,
            "evidence": e.must_cite_evidence.iter().map(|m| json!({"source_refs": first, "finding": m})).collect::<Vec<_>>(),
            "timeline": [],
            "remediation": e.remediation_keywords.iter().map(|r| json!({"action": r, "horizon": "fix"})).collect::<Vec<_>>(),
            "ruled_out": e.red_herrings.iter().map(|h| json!({"hypothesis": h, "reason": "timing and scope do not match", "source_refs": first})).collect::<Vec<_>>(),
            "open_questions": []
        });
        ChatResponse::tool_calls([(SUBMIT_TOOL, report)])
    })
}

/// "Blame the most recent deploy" heuristic baseline.
pub fn blame_latest_deploy() -> PolicyLlm<impl Fn(&ChatRequest, usize) -> ChatResponse + Send + Sync> {
    PolicyLlm::new("baseline: blame latest deploy", |req: &ChatRequest, turn: usize| {
        if turn == 0 {
            return ChatResponse::tool_calls([("deploy_history", json!({}))]);
        }
        let evidence = latest_evidence(req);
        let latest = evidence.iter().find_map(|(id, content)| {
            content
                .lines()
                .find(|l| l.starts_with("- ") && l.contains("rollout"))
                .map(|l| (id.clone(), l.trim_start_matches("- ").to_string()))
        });
        let (category, cause, refs): (&str, String, Vec<String>) = match latest {
            Some((id, line)) => (
                "bad-release",
                format!("The most recent deployment introduced the errors: {line}"),
                vec![id],
            ),
            None => (
                "other",
                "No recent deployment found; cause unknown.".into(),
                evidence.first().map(|e| vec![e.0.clone()]).unwrap_or_default(),
            ),
        };
        let report: Value = json!({
            "summary": cause,
            "root_cause_category": category,
            "root_cause": cause,
            "confidence": 0.6,
            "impact": "Elevated error rate.",
            "affected_resources": [],
            "evidence": [{"source_refs": refs, "finding": "A deployment happened shortly before the alert."}],
            "timeline": [],
            "remediation": [{"action": "Roll back the latest deployment", "horizon": "immediate"}],
            "ruled_out": [],
            "open_questions": ["Was the deploy actually related?"]
        });
        ChatResponse::tool_calls([(SUBMIT_TOOL, report)])
    })
}
