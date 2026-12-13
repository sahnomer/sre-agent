//! Typed data-access traits behind the evidence tools. Each has a fixture implementation
//! ([`super::fixture::FixtureBundle`]) and a live implementation in `sre-agent-live`.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::EvidenceError;
use crate::time::value_ts;

/// A log line from any backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogRecord {
    pub ts: Option<DateTime<Utc>>,
    /// Origin, e.g. `namespace/pod/container` or a CloudWatch log group/stream.
    pub source: String,
    pub level: Option<String>,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn structured_fields_are_kept_and_stacks_condensed() {
        let v = json!({"ts": "2026-12-01T09:58:07Z", "source": "shop/api-1/app", "level": "error",
            "message": "panic: nil pointer dereference", "route": "/v1/orders", "status": 500, "request_id": "abc",
            "stack": "goroutine 1 [running]:\nruntime/debug.Stack()\n\t/usr/local/go/src/runtime/debug/stack.go:26\ngithub.com/example/orders-api/internal/discount.(*Engine).Apply(0xc0001b2a80, {0x1f0e2c8})\n\t/src/internal/discount/engine.go:142 +0x4a"});
        let r = LogRecord::from_json(&v).unwrap();
        assert!(r.message.contains("route=/v1/orders"), "{}", r.message);
        assert!(r.message.contains("status=500"));
        assert!(!r.message.contains("abc"));
        assert!(
            r.message.contains("stack=[discount.(*Engine).Apply()]"),
            "{}",
            r.message
        );
    }
}

impl LogRecord {
    /// Parses the SCHEMA.md `logs.jsonl` shape, tolerating common field-name variants.
    /// Extra structured fields (route, status, user_agent, stack …) are appended to the
    /// message as `key=value` so they are searchable and visible; high-cardinality ids are
    /// dropped and Go/Java stack traces are condensed to their application frames.
    pub fn from_json(v: &Value) -> Option<Self> {
        const CORE: &[&str] = &[
            "message",
            "msg",
            "log",
            "@message",
            "ts",
            "timestamp",
            "time",
            "@timestamp",
            "source",
            "stream",
            "@logStream",
            "level",
            "severity",
            "lvl",
        ];
        const NOISE: &[&str] = &[
            "request_id",
            "trace_id",
            "span_id",
            "remote_addr",
            "path",
            "requestId",
            "traceId",
        ];
        let get = |keys: &[&str]| keys.iter().find_map(|k| v.get(*k));
        let message = get(&["message", "msg", "log", "@message"])?;
        let mut text = message.as_str().map_or_else(|| message.to_string(), str::to_string);
        if let Some(obj) = v.as_object() {
            let mut extras: Vec<(&String, &Value)> = obj
                .iter()
                .filter(|(k, _)| !CORE.contains(&k.as_str()) && !NOISE.contains(&k.as_str()))
                .collect();
            extras.sort_by_key(|(k, _)| *k);
            for (k, val) in extras {
                let rendered = match (k.as_str(), val) {
                    ("stack" | "stacktrace" | "stack_trace", Value::String(st)) => {
                        format!("[{}]", condense_stack(st))
                    }
                    // The product token identifies the client (ELB-HealthChecker/2.0, kube-probe/1.31…).
                    (key, Value::String(ua)) if key.contains("agent") => {
                        ua.split_whitespace().next().unwrap_or("").to_string()
                    }
                    (_, Value::String(s)) => crate::text::clip(s, 60),
                    (_, other) => crate::text::clip(&other.to_string(), 60),
                };
                text.push_str(&format!(" {k}={rendered}"));
            }
        }
        Some(Self {
            ts: get(&["ts", "timestamp", "time", "@timestamp"]).and_then(value_ts),
            source: get(&["source", "stream", "@logStream"])
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            level: get(&["level", "severity", "lvl"])
                .and_then(Value::as_str)
                .map(str::to_lowercase),
            message: text,
        })
    }
}

/// Keeps the application frames of a stack trace: `pkg.(*T).Method < caller < …`.
pub fn condense_stack(stack: &str) -> String {
    let frames: Vec<String> = stack
        .lines()
        .filter(|l| !l.starts_with('\t') && !l.starts_with(' ') && !l.trim().is_empty())
        .filter(|l| {
            !l.starts_with("goroutine")
                && !l.starts_with("runtime")
                && !l.starts_with("panic(")
                && !l.contains("Recover")
        })
        .map(|l| {
            let l = l.trim();
            let l = l.rsplit('/').next().unwrap_or(l);
            match l.rfind('(') {
                Some(i) if l.ends_with(')') => format!("{}()", &l[..i]),
                _ => l.to_string(),
            }
        })
        .take(5)
        .collect();
    frames.join(" < ")
}

/// A metric time series (Prometheus or CloudWatch).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// `(unix_seconds, value)` pairs, ascending.
    pub points: Vec<(i64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct PodLogQuery {
    pub namespace: String,
    /// Pod name or name prefix (e.g. a Deployment name matches all its pods).
    pub pod: String,
    pub container: Option<String>,
    /// Logs of the previous (crashed) container instance.
    pub previous: bool,
    pub tail: usize,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct LogQuery {
    /// Case-insensitive regular expression matched against the message.
    pub pattern: Option<String>,
    /// Source prefix filter (`namespace/pod` for Kubernetes, log stream prefix for CloudWatch).
    pub source: Option<String>,
    pub level: Option<String>,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct PromQuery {
    pub query: String,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub step_seconds: u64,
}

#[derive(Debug, Clone)]
pub struct CloudWatchQuery {
    pub namespace: String,
    pub metric_name: String,
    pub dimensions: Vec<(String, String)>,
    pub stat: String,
    pub period_seconds: i32,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    pub event_name: Option<String>,
    pub event_source: Option<String>,
    pub username: Option<String>,
    pub resource: Option<String>,
    pub include_read_only: bool,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub limit: usize,
}

/// Kubernetes API access returning raw object JSON (as `kubectl get -o json` would).
#[async_trait]
pub trait KubeBackend: Send + Sync {
    /// Lists objects of `kind` (e.g. `Pod`, `Deployment`, `Event`), optionally in one namespace.
    async fn list(&self, kind: &str, namespace: Option<&str>) -> Result<Vec<Value>, EvidenceError>;
    async fn pod_logs(&self, query: &PodLogQuery) -> Result<Vec<LogRecord>, EvidenceError>;
}

/// Prometheus-compatible range queries.
#[async_trait]
pub trait PromBackend: Send + Sync {
    async fn query_range(&self, query: &PromQuery) -> Result<Vec<Series>, EvidenceError>;
    /// Metric names, optionally filtered by substring.
    async fn list_metrics(&self, filter: Option<&str>) -> Result<Vec<String>, EvidenceError>;
}

/// CloudWatch `GetMetricData` / `ListMetrics`.
#[async_trait]
pub trait CloudWatchMetricsBackend: Send + Sync {
    async fn get_metric_data(&self, query: &CloudWatchQuery) -> Result<Vec<Series>, EvidenceError>;
    /// `(namespace, metric_name, dimensions)` triples.
    async fn list_metrics(&self, namespace: Option<&str>) -> Result<Vec<Series>, EvidenceError>;
}

/// Log search (CloudWatch Logs Insights, Loki, fixtures).
#[async_trait]
pub trait LogsBackend: Send + Sync {
    fn describe(&self) -> String;
    async fn search(&self, query: &LogQuery) -> Result<Vec<LogRecord>, EvidenceError>;
}

/// CloudTrail `LookupEvents`, returning full CloudTrail records.
#[async_trait]
pub trait AuditBackend: Send + Sync {
    async fn lookup(&self, query: &AuditQuery) -> Result<Vec<Value>, EvidenceError>;
}

/// Read-only AWS `Describe*` calls keyed as `service:Operation`.
#[async_trait]
pub trait AwsDescribeBackend: Send + Sync {
    fn operations(&self) -> Vec<String>;
    async fn describe(&self, operation: &str) -> Result<Option<Value>, EvidenceError>;
}
