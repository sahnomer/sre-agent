//! Metrics evidence tools: Prometheus range queries and CloudWatch `GetMetricData`.
//!
//! Series are summarised rather than dumped: min/max/mean, the baseline vs. peak, the largest
//! step change with its timestamp (onset detection) and a dozen evenly spaced samples.

use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use regex::Regex;
use serde_json::{Value, json};

use super::backend::{CloudWatchMetricsBackend, CloudWatchQuery, PromBackend, PromQuery, Series};
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema, time_range_props};
use crate::llm::ToolSpec;

pub struct MetricsTools {
    prom: Option<Arc<dyn PromBackend>>,
    cloudwatch: Option<Arc<dyn CloudWatchMetricsBackend>>,
}

impl MetricsTools {
    pub fn new(prom: Option<Arc<dyn PromBackend>>, cloudwatch: Option<Arc<dyn CloudWatchMetricsBackend>>) -> Self {
        Self { prom, cloudwatch }
    }
}

/// A Prometheus series selector (`name{label="v", other=~"re", x!="y"}`), used by fixture
/// backends to evaluate the selector part of a PromQL expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    pub name: Option<String>,
    pub matchers: Vec<(String, MatchOp, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchOp {
    Eq,
    Ne,
    Re,
    NotRe,
}

const PROMQL_FUNCS: &[&str] = &[
    "rate",
    "irate",
    "increase",
    "sum",
    "avg",
    "max",
    "min",
    "count",
    "histogram_quantile",
    "by",
    "without",
    "delta",
    "deriv",
    "abs",
    "topk",
    "bottomk",
    "avg_over_time",
    "max_over_time",
    "min_over_time",
    "sum_over_time",
    "quantile_over_time",
    "le",
    "on",
    "ignoring",
    "group_left",
    "group_right",
    "and",
    "or",
    "unless",
    "offset",
];

impl Selector {
    /// Finds the first series selector in a PromQL expression.
    pub fn extract(query: &str) -> Option<Self> {
        // Drop grouping label lists and range/offset modifiers so they are not mistaken for
        // metric names: `by (code)`, `without (pod)`, `[5m]`, `offset 1h`.
        let strip =
            Regex::new(r"(?i)\b(by|without|on|ignoring|group_left|group_right)\s*\([^)]*\)|\[[^\]]*\]|\boffset\s+\w+")
                .expect("static regex");
        let cleaned = strip.replace_all(query, " ");
        let query = cleaned.as_ref();
        let re = Regex::new(r#"([a-zA-Z_:][a-zA-Z0-9_:]*)?\s*(\{[^}]*\})?"#).expect("static regex");
        for cap in re.captures_iter(query) {
            let name = cap.get(1).map(|m| m.as_str().to_string());
            let labels = cap.get(2).map(|m| m.as_str());
            let after = cap.get(0).map_or("", |m| &query[m.end()..]);
            if let Some(n) = &name
                && (PROMQL_FUNCS.contains(&n.as_str()) || after.trim_start().starts_with('('))
            {
                continue;
            }
            if name.is_none() && labels.is_none() {
                continue;
            }
            if name.as_ref().is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) {
                continue;
            }
            let mut matchers = Vec::new();
            if let Some(body) = labels {
                let m_re = Regex::new(r#"([a-zA-Z_][a-zA-Z0-9_]*)\s*(=~|!~|!=|=)\s*"((?:[^"\\]|\\.)*)""#)
                    .expect("static regex");
                for m in m_re.captures_iter(body) {
                    let op = match &m[2] {
                        "=" => MatchOp::Eq,
                        "!=" => MatchOp::Ne,
                        "=~" => MatchOp::Re,
                        _ => MatchOp::NotRe,
                    };
                    if m[1] == *"__name__" && op == MatchOp::Eq {
                        return Some(Self {
                            name: Some(m[3].to_string()),
                            matchers,
                        });
                    }
                    matchers.push((m[1].to_string(), op, m[3].to_string()));
                }
            }
            return Some(Self { name, matchers });
        }
        None
    }

    pub fn matches(&self, s: &Series) -> bool {
        if self.name.as_ref().is_some_and(|n| n != &s.name) {
            return false;
        }
        self.matchers.iter().all(|(label, op, value)| {
            let actual = s.labels.get(label).map_or("", String::as_str);
            let re = || {
                Regex::new(&format!("^(?:{value})$"))
                    .map(|r| r.is_match(actual))
                    .unwrap_or(false)
            };
            match op {
                MatchOp::Eq => actual == value,
                MatchOp::Ne => actual != value,
                MatchOp::Re => re(),
                MatchOp::NotRe => !re(),
            }
        })
    }
}

/// Restricts a series to a time range.
pub fn clip_points(s: &Series, start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>) -> Series {
    let (lo, hi) = (start.map(|t| t.timestamp()), end.map(|t| t.timestamp()));
    Series {
        name: s.name.clone(),
        labels: s.labels.clone(),
        points: s
            .points
            .iter()
            .copied()
            .filter(|(t, _)| lo.is_none_or(|l| *t >= l) && hi.is_none_or(|h| *t <= h))
            .collect(),
    }
}

fn hhmm(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .map_or_else(|| ts.to_string(), |t| t.format("%H:%M").to_string())
}

fn fmt_num(x: f64) -> String {
    if x.abs() >= 1e9 {
        format!("{:.3e}", x)
    } else if x.fract() == 0.0 {
        format!("{x:.0}")
    } else if x.abs() >= 100.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

fn label_str(s: &Series) -> String {
    let parts: Vec<String> = s.labels.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
    format!("{}{{{}}}", s.name, parts.join(","))
}

/// Compact statistical summary of one series.
pub fn summarize_series(s: &Series) -> String {
    let mut out = label_str(s);
    if s.points.is_empty() {
        out.push_str("\n  (no datapoints in range)");
        return out;
    }
    let vals: Vec<f64> = s.points.iter().map(|p| p.1).collect();
    let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let (first_t, last_t) = (s.points[0].0, s.points[s.points.len() - 1].0);
    let peak_t = s.points.iter().find(|p| p.1 == max).map_or(first_t, |p| p.0);
    let baseline_n = (vals.len() / 4).max(1);
    let baseline = vals[..baseline_n].iter().sum::<f64>() / baseline_n as f64;
    let _ = write!(
        out,
        "\n  {} points {}–{} UTC | min={} max={} (at {}) mean={} | baseline(first quarter)={} last={}",
        vals.len(),
        hhmm(first_t),
        hhmm(last_t),
        fmt_num(min),
        fmt_num(max),
        hhmm(peak_t),
        fmt_num(mean),
        fmt_num(baseline),
        fmt_num(vals[vals.len() - 1])
    );
    if let Some((i, delta)) = s
        .points
        .windows(2)
        .enumerate()
        .map(|(i, w)| (i, w[1].1 - w[0].1))
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        && delta != 0.0
    {
        let _ = write!(
            out,
            "\n  largest step: {}{} between {} and {} ({} -> {})",
            if delta > 0.0 { "+" } else { "" },
            fmt_num(delta),
            hhmm(s.points[i].0),
            hhmm(s.points[i + 1].0),
            fmt_num(s.points[i].1),
            fmt_num(s.points[i + 1].1)
        );
    }
    let n = s.points.len();
    let samples = 12.min(n);
    let picked: Vec<String> = (0..samples)
        .map(|k| if samples == 1 { 0 } else { k * (n - 1) / (samples - 1) })
        .map(|i| format!("{}={}", hhmm(s.points[i].0), fmt_num(s.points[i].1)))
        .collect();
    let _ = write!(out, "\n  samples: {}", picked.join(" "));
    out
}

fn render_series(header: &str, series: &[Series], max_series: usize) -> String {
    if series.is_empty() {
        return format!("{header}\nNo matching series.");
    }
    let mut out = format!("{header}\n{} series:\n", series.len());
    for s in series.iter().take(max_series) {
        let _ = writeln!(out, "{}", summarize_series(s));
    }
    if series.len() > max_series {
        let _ = writeln!(
            out,
            "… {} more series omitted; narrow the selector.",
            series.len() - max_series
        );
    }
    out
}

#[async_trait]
impl EvidenceSource for MetricsTools {
    fn name(&self) -> &str {
        "metrics"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let mut tools = Vec::new();
        if self.prom.is_some() {
            tools.push(ToolSpec {
                name: "prometheus_query".into(),
                description: "Prometheus range query (PromQL). Returns per-series statistics, onset (largest step change) and sampled points. Use prometheus_list_metrics to discover metric names.".into(),
                input_schema: object_schema(time_range_props(), json!({
                    "query": {"type": "string", "description": "PromQL, e.g. sum by (code) (rate(http_server_requests_total{service=\"orders-api\"}[5m]))"},
                    "step_seconds": {"type": "integer", "description": "Resolution (default 60)."}
                }), &["query"]),
            });
            tools.push(ToolSpec {
                name: "prometheus_list_metrics".into(),
                description: "List available Prometheus metric names, optionally filtered by substring.".into(),
                input_schema: object_schema(Default::default(), json!({"filter": {"type": "string"}}), &[]),
            });
        }
        if self.cloudwatch.is_some() {
            tools.push(ToolSpec {
                name: "cloudwatch_get_metric_data".into(),
                description: "CloudWatch GetMetricData for one metric, e.g. namespace AWS/ApplicationELB metric HTTPCode_Target_5XX_Count with dimension LoadBalancer. Returns statistics, onset and sampled points.".into(),
                input_schema: object_schema(time_range_props(), json!({
                    "namespace": {"type": "string", "description": "e.g. AWS/ApplicationELB, AWS/DynamoDB, AWS/RDS"},
                    "metric_name": {"type": "string"},
                    "dimensions": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Dimension name -> value, e.g. {\"TableName\": \"orders\"}."},
                    "stat": {"type": "string", "description": "Sum, Average, Maximum, Minimum, SampleCount or pNN (default Sum)."},
                    "period_seconds": {"type": "integer", "description": "Default 60."}
                }), &["namespace", "metric_name"]),
            });
            tools.push(ToolSpec {
                name: "cloudwatch_list_metrics".into(),
                description: "List CloudWatch metrics (name + dimensions), optionally for one namespace.".into(),
                input_schema: object_schema(Default::default(), json!({"namespace": {"type": "string"}}), &[]),
            });
        }
        tools
    }

    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError> {
        let a = Args(args);
        let unavailable = || EvidenceError::Unsupported(format!("{tool} is not configured"));
        match tool {
            "prometheus_query" => {
                let prom = self.prom.as_ref().ok_or_else(unavailable)?;
                let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
                let q = PromQuery {
                    query: a.req_str("query")?.to_string(),
                    start,
                    end,
                    step_seconds: a.usize("step_seconds", 60, 3600) as u64,
                };
                let series = prom.query_range(&q).await?;
                Ok(render_series(&format!("PromQL: {}", q.query), &series, 12))
            }
            "prometheus_list_metrics" => {
                let prom = self.prom.as_ref().ok_or_else(unavailable)?;
                let names = prom.list_metrics(a.str("filter")).await?;
                let shown: Vec<&str> = names.iter().take(200).map(String::as_str).collect();
                Ok(format!("{} metric name(s):\n{}", names.len(), shown.join("\n")))
            }
            "cloudwatch_get_metric_data" => {
                let cw = self.cloudwatch.as_ref().ok_or_else(unavailable)?;
                let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
                let q = CloudWatchQuery {
                    namespace: a.req_str("namespace")?.to_string(),
                    metric_name: a.req_str("metric_name")?.to_string(),
                    dimensions: a.str_map("dimensions"),
                    stat: a.str("stat").unwrap_or("Sum").to_string(),
                    period_seconds: a.usize("period_seconds", 60, 86_400) as i32,
                    start,
                    end,
                };
                let series = cw.get_metric_data(&q).await?;
                let dims: Vec<String> = q.dimensions.iter().map(|(k, v)| format!("{k}={v}")).collect();
                let header = format!(
                    "CloudWatch {} {} {} period={}s [{}]",
                    q.namespace,
                    q.metric_name,
                    q.stat,
                    q.period_seconds,
                    dims.join(", ")
                );
                let mut out = render_series(&header, &series, 10);
                if series.is_empty() {
                    out.push_str(" Check the namespace/metric/dimensions with cloudwatch_list_metrics.");
                }
                Ok(out)
            }
            "cloudwatch_list_metrics" => {
                let cw = self.cloudwatch.as_ref().ok_or_else(unavailable)?;
                let metrics = cw.list_metrics(a.str("namespace")).await?;
                let mut lines: Vec<String> = metrics.iter().map(label_str).collect();
                lines.sort();
                lines.dedup();
                let total = lines.len();
                lines.truncate(150);
                Ok(format!("{total} metric(s):\n{}", lines.join("\n")))
            }
            other => Err(EvidenceError::UnknownTool(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn series(name: &str, labels: &[(&str, &str)], vals: &[f64]) -> Series {
        Series {
            name: name.into(),
            labels: labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<BTreeMap<_, _>>(),
            points: vals
                .iter()
                .enumerate()
                .map(|(i, v)| (1_796_119_200 + 60 * i as i64, *v))
                .collect(),
        }
    }

    #[test]
    fn extracts_selector_from_promql() {
        let sel = Selector::extract(
            r#"sum by (code) (rate(http_server_requests_total{service="orders-api", code=~"5.."}[5m]))"#,
        )
        .unwrap();
        assert_eq!(sel.name.as_deref(), Some("http_server_requests_total"));
        assert_eq!(sel.matchers.len(), 2);
        let s = series(
            "http_server_requests_total",
            &[("service", "orders-api"), ("code", "503")],
            &[1.0],
        );
        assert!(sel.matches(&s));
        let s2 = series(
            "http_server_requests_total",
            &[("service", "orders-api"), ("code", "200")],
            &[1.0],
        );
        assert!(!sel.matches(&s2));
        assert_eq!(Selector::extract("up").unwrap().name.as_deref(), Some("up"));
    }

    #[test]
    fn summary_detects_onset() {
        let s = series("errors", &[], &[0.0, 0.0, 1.0, 0.0, 40.0, 42.0, 41.0]);
        let text = summarize_series(&s);
        assert!(text.contains("largest step: +40 between 10:03 and 10:04"), "{text}");
        assert!(text.contains("max=42 (at 10:05)"), "{text}");
    }
}
