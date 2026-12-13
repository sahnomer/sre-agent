//! HTTP backends: Prometheus (`/api/v1/query_range`) and Loki (`/loki/api/v1/query_range`).

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use serde_json::Value;
use sre_agent_core::evidence::EvidenceError;
use sre_agent_core::evidence::backend::{LogQuery, LogRecord, LogsBackend, PromBackend, PromQuery, Series};
use sre_agent_core::evidence::logs::LogMatcher;
use sre_agent_core::time::TimeWindow;

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("sre-agent/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static client config")
}

fn auth(req: reqwest::RequestBuilder, token: Option<&str>) -> reqwest::RequestBuilder {
    match token {
        Some(t) => req.bearer_auth(t),
        None => req,
    }
}

async fn get_json(req: reqwest::RequestBuilder) -> Result<Value, EvidenceError> {
    let resp = req.send().await.map_err(EvidenceError::backend)?;
    let status = resp.status();
    let body: Value = resp.json().await.map_err(EvidenceError::backend)?;
    if !status.is_success() || body.get("status").and_then(Value::as_str) == Some("error") {
        return Err(EvidenceError::Backend(format!(
            "HTTP {status}: {}",
            body.get("error").and_then(Value::as_str).unwrap_or("request failed")
        )));
    }
    Ok(body)
}

/// Prometheus-compatible HTTP API (Prometheus, Thanos, Mimir, Amazon Managed Prometheus via a
/// SigV4 proxy).
pub struct PrometheusHttp {
    base: String,
    token: Option<String>,
    client: reqwest::Client,
    window: TimeWindow,
}

impl PrometheusHttp {
    pub fn new(base: &str, token: Option<String>, window: TimeWindow) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            client: http_client(),
            window,
        }
    }
}

/// Parses a Prometheus `matrix` result.
pub fn parse_matrix(body: &Value) -> Vec<Series> {
    body.pointer("/data/result")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| {
            let mut labels: BTreeMap<String, String> = r
                .get("metric")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let name = labels.remove("__name__").unwrap_or_else(|| "result".into());
            let points = r
                .get("values")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    let t = p.get(0)?.as_f64()? as i64;
                    let v = p.get(1)?.as_str()?.parse::<f64>().ok()?;
                    Some((t, v))
                })
                .collect();
            Series { name, labels, points }
        })
        .collect()
}

#[async_trait]
impl PromBackend for PrometheusHttp {
    async fn query_range(&self, q: &PromQuery) -> Result<Vec<Series>, EvidenceError> {
        let (start, end) = match (q.start, q.end) {
            (Some(s), Some(e)) => (s, e),
            _ => self.window.resolve_bounded(None, None),
        };
        let req = self.client.get(format!("{}/api/v1/query_range", self.base)).query(&[
            ("query", q.query.clone()),
            ("start", start.timestamp().to_string()),
            ("end", end.timestamp().to_string()),
            ("step", q.step_seconds.max(15).to_string()),
        ]);
        Ok(parse_matrix(&get_json(auth(req, self.token.as_deref())).await?))
    }

    async fn list_metrics(&self, filter: Option<&str>) -> Result<Vec<String>, EvidenceError> {
        let req = self.client.get(format!("{}/api/v1/label/__name__/values", self.base));
        let body = get_json(auth(req, self.token.as_deref())).await?;
        Ok(body
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|n| filter.is_none_or(|f| n.contains(f)))
            .map(str::to_string)
            .collect())
    }
}

/// Grafana Loki.
pub struct LokiHttp {
    base: String,
    token: Option<String>,
    default_selector: String,
    client: reqwest::Client,
    window: TimeWindow,
}

impl LokiHttp {
    pub fn new(base: &str, token: Option<String>, default_selector: Option<String>, window: TimeWindow) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            default_selector: default_selector.unwrap_or_else(|| r#"{namespace=~".+"}"#.to_string()),
            client: http_client(),
            window,
        }
    }

    /// Translates a [`LogQuery`] into LogQL.
    pub fn logql(&self, q: &LogQuery) -> String {
        let selector = match q.source.as_deref().map(|s| s.splitn(3, '/').collect::<Vec<_>>()) {
            Some(parts) if parts.len() >= 2 => {
                format!(r#"{{namespace="{}", pod=~"{}.*"}}"#, parts[0], regex_escape(parts[1]))
            }
            Some(parts) if parts.len() == 1 => format!(r#"{{namespace="{}"}}"#, parts[0]),
            _ => self.default_selector.clone(),
        };
        let mut query = selector;
        if let Some(p) = &q.pattern {
            query.push_str(&format!(
                r#" |~ "(?i){}""#,
                p.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
        query
    }
}

fn regex_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if "\\.+*?()|[]{}^$".contains(c) {
                vec!['\\', c]
            } else {
                vec![c]
            }
        })
        .collect()
}

#[async_trait]
impl LogsBackend for LokiHttp {
    fn describe(&self) -> String {
        "Loki".into()
    }

    async fn search(&self, q: &LogQuery) -> Result<Vec<LogRecord>, EvidenceError> {
        let (start, end) = match (q.start, q.end) {
            (Some(s), Some(e)) => (s, e),
            _ => self.window.resolve_bounded(None, None),
        };
        let nanos = |t: chrono::DateTime<Utc>| t.timestamp_nanos_opt().unwrap_or(0).to_string();
        let req = self
            .client
            .get(format!("{}/loki/api/v1/query_range", self.base))
            .query(&[
                ("query", self.logql(q)),
                ("start", nanos(start)),
                ("end", nanos(end)),
                ("limit", q.limit.to_string()),
                ("direction", "backward".to_string()),
            ]);
        let body = get_json(auth(req, self.token.as_deref())).await?;
        let mut out = Vec::new();
        for stream in body
            .pointer("/data/result")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let labels = stream.get("stream").cloned().unwrap_or(Value::Null);
            let label = |k: &str| labels.get(k).and_then(Value::as_str).unwrap_or("");
            let source = format!("{}/{}/{}", label("namespace"), label("pod"), label("container"));
            let level = labels.get("level").and_then(Value::as_str).map(str::to_lowercase);
            for v in stream.get("values").and_then(Value::as_array).into_iter().flatten() {
                let ts = v
                    .get(0)
                    .and_then(Value::as_str)
                    .and_then(|n| n.parse::<i64>().ok())
                    .map(|n| Utc.timestamp_nanos(n));
                let message = v.get(1).and_then(Value::as_str).unwrap_or("").to_string();
                out.push(LogRecord {
                    ts,
                    source: source.clone(),
                    level: level.clone(),
                    message,
                });
            }
        }
        // Level filtering is applied client-side (labels differ between setups).
        let post = LogQuery {
            pattern: None,
            source: None,
            ..q.clone()
        };
        let m = LogMatcher::new(&post)?;
        Ok(out
            .into_iter()
            .filter(|l| q.level.is_none() || l.level.is_none() || m.matches(l))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_prometheus_matrix() {
        let body = json!({"status": "success", "data": {"resultType": "matrix", "result": [
            {"metric": {"__name__": "up", "job": "api"}, "values": [[1796119200, "1"], [1796119260, "0"]]}
        ]}});
        let s = parse_matrix(&body);
        assert_eq!(s[0].name, "up");
        assert_eq!(s[0].labels["job"], "api");
        assert_eq!(s[0].points, vec![(1796119200, 1.0), (1796119260, 0.0)]);
    }

    #[test]
    fn builds_logql() {
        let w = TimeWindow::unbounded(Utc::now());
        let loki = LokiHttp::new("http://loki:3100/", None, None, w);
        let q = LogQuery {
            pattern: Some("timeout|refused".into()),
            source: Some("shop/orders-api".into()),
            ..LogQuery::default()
        };
        assert_eq!(
            loki.logql(&q),
            r#"{namespace="shop", pod=~"orders-api.*"} |~ "(?i)timeout|refused""#
        );
    }
}
