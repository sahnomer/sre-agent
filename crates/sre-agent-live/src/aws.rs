//! Live AWS backends: CloudWatch `GetMetricData`/`ListMetrics`, CloudWatch Logs Insights and
//! CloudTrail `LookupEvents`. All read-only.

use std::time::Duration;

use async_trait::async_trait;
use aws_config::SdkConfig;
use aws_sdk_cloudtrail::types::{LookupAttribute, LookupAttributeKey};
use aws_sdk_cloudwatch::types::{Dimension, DimensionFilter, Metric, MetricDataQuery, MetricStat};
use aws_sdk_cloudwatchlogs::types::QueryStatus;
use aws_smithy_types::DateTime as SmithyTime;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sre_agent_core::evidence::EvidenceError;
use sre_agent_core::evidence::backend::{
    AuditBackend, AuditQuery, CloudWatchMetricsBackend, CloudWatchQuery, LogQuery, LogRecord, LogsBackend, Series,
};
use sre_agent_core::evidence::cloudtrail::audit_matches;
use sre_agent_core::time::{TimeWindow, parse_ts};

fn smithy(t: DateTime<Utc>) -> SmithyTime {
    SmithyTime::from_secs(t.timestamp())
}

fn err(e: impl std::error::Error) -> EvidenceError {
    EvidenceError::Backend(aws_sdk_cloudwatch::error::DisplayErrorContext(e).to_string())
}

/// CloudWatch metrics.
pub struct CloudWatchMetrics {
    client: aws_sdk_cloudwatch::Client,
    window: TimeWindow,
}

impl CloudWatchMetrics {
    pub fn new(sdk: &SdkConfig, window: TimeWindow) -> Self {
        Self {
            client: aws_sdk_cloudwatch::Client::new(sdk),
            window,
        }
    }
}

#[async_trait]
impl CloudWatchMetricsBackend for CloudWatchMetrics {
    async fn get_metric_data(&self, q: &CloudWatchQuery) -> Result<Vec<Series>, EvidenceError> {
        let (start, end) = match (q.start, q.end) {
            (Some(s), Some(e)) => (s, e),
            _ => self.window.resolve_bounded(None, None),
        };
        let dims: Vec<Dimension> = q
            .dimensions
            .iter()
            .map(|(k, v)| Dimension::builder().name(k).value(v).build())
            .collect();
        let metric = Metric::builder()
            .namespace(&q.namespace)
            .metric_name(&q.metric_name)
            .set_dimensions(Some(dims))
            .build();
        let stat = MetricStat::builder()
            .metric(metric)
            .period(q.period_seconds.max(60))
            .stat(&q.stat)
            .build();
        let query = MetricDataQuery::builder()
            .id("m1")
            .metric_stat(stat)
            .return_data(true)
            .build();
        let mut points: Vec<(i64, f64)> = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let out = self
                .client
                .get_metric_data()
                .metric_data_queries(query.clone())
                .start_time(smithy(start))
                .end_time(smithy(end))
                .set_next_token(next.clone())
                .send()
                .await
                .map_err(err)?;
            for r in out.metric_data_results() {
                for (t, v) in r.timestamps().iter().zip(r.values()) {
                    points.push((t.secs(), *v));
                }
            }
            next = out.next_token().map(str::to_string);
            if next.is_none() || points.len() > 10_000 {
                break;
            }
        }
        points.sort_by_key(|p| p.0);
        let mut labels: std::collections::BTreeMap<String, String> = q.dimensions.iter().cloned().collect();
        labels.insert("namespace".into(), q.namespace.clone());
        labels.insert("stat".into(), q.stat.clone());
        Ok(vec![Series {
            name: q.metric_name.clone(),
            labels,
            points,
        }])
    }

    async fn list_metrics(&self, namespace: Option<&str>) -> Result<Vec<Series>, EvidenceError> {
        let out = self
            .client
            .list_metrics()
            .set_namespace(namespace.map(str::to_string))
            .set_dimensions(None::<Vec<DimensionFilter>>)
            .send()
            .await
            .map_err(err)?;
        Ok(out
            .metrics()
            .iter()
            .take(500)
            .map(|m| {
                let mut labels: std::collections::BTreeMap<String, String> = m
                    .dimensions()
                    .iter()
                    .filter_map(|d| Some((d.name()?.to_string(), d.value()?.to_string())))
                    .collect();
                labels.insert("namespace".into(), m.namespace().unwrap_or_default().to_string());
                Series {
                    name: m.metric_name().unwrap_or_default().to_string(),
                    labels,
                    points: vec![],
                }
            })
            .collect())
    }
}

/// CloudWatch Logs Insights over a fixed set of log groups.
pub struct CloudWatchLogsInsights {
    client: aws_sdk_cloudwatchlogs::Client,
    log_groups: Vec<String>,
    window: TimeWindow,
}

impl CloudWatchLogsInsights {
    pub fn new(sdk: &SdkConfig, log_groups: Vec<String>, window: TimeWindow) -> Self {
        Self {
            client: aws_sdk_cloudwatchlogs::Client::new(sdk),
            log_groups,
            window,
        }
    }

    /// Translates a [`LogQuery`] into a Logs Insights query string.
    pub fn insights_query(q: &LogQuery) -> String {
        let mut s = String::from("fields @timestamp, @message, @logStream, @log");
        let esc = |p: &str| p.replace('/', "\\/");
        if let Some(p) = &q.pattern {
            s.push_str(&format!(" | filter @message like /(?i){}/", esc(p)));
        }
        if let Some(src) = &q.source {
            s.push_str(&format!(" | filter @logStream like /{}/", esc(src)));
        }
        if let Some(level) = &q.level {
            s.push_str(&format!(" | filter @message like /(?i){}/", esc(level)));
        }
        s.push_str(&format!(" | sort @timestamp desc | limit {}", q.limit.clamp(1, 10_000)));
        s
    }
}

#[async_trait]
impl LogsBackend for CloudWatchLogsInsights {
    fn describe(&self) -> String {
        format!("CloudWatch Logs Insights over {}", self.log_groups.join(", "))
    }

    async fn search(&self, q: &LogQuery) -> Result<Vec<LogRecord>, EvidenceError> {
        let (start, end) = match (q.start, q.end) {
            (Some(s), Some(e)) => (s, e),
            _ => self.window.resolve_bounded(None, None),
        };
        let started = self
            .client
            .start_query()
            .set_log_group_names(Some(self.log_groups.clone()))
            .start_time(start.timestamp())
            .end_time(end.timestamp())
            .query_string(Self::insights_query(q))
            .limit(q.limit.clamp(1, 10_000) as i32)
            .send()
            .await
            .map_err(err)?;
        let query_id = started.query_id().unwrap_or_default().to_string();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let res = self
                .client
                .get_query_results()
                .query_id(&query_id)
                .send()
                .await
                .map_err(err)?;
            match res.status() {
                Some(QueryStatus::Complete) => {
                    return Ok(res
                        .results()
                        .iter()
                        .map(|row| {
                            let field = |name: &str| {
                                row.iter()
                                    .find(|f| f.field() == Some(name))
                                    .and_then(|f| f.value())
                                    .unwrap_or("")
                            };
                            let message = field("@message").to_string();
                            LogRecord {
                                ts: parse_ts(field("@timestamp")),
                                source: format!("{}/{}", field("@log"), field("@logStream")),
                                level: None,
                                message,
                            }
                        })
                        .collect());
                }
                Some(QueryStatus::Failed | QueryStatus::Cancelled | QueryStatus::Timeout) => {
                    return Err(EvidenceError::Backend(format!(
                        "Logs Insights query {query_id} ended with {:?}",
                        res.status()
                    )));
                }
                _ if std::time::Instant::now() > deadline => {
                    return Err(EvidenceError::Backend(format!(
                        "Logs Insights query {query_id} did not finish in 60s"
                    )));
                }
                _ => tokio::time::sleep(Duration::from_millis(750)).await,
            }
        }
    }
}

/// CloudTrail `LookupEvents` (management events, last 90 days).
pub struct CloudTrailLive {
    client: aws_sdk_cloudtrail::Client,
    window: TimeWindow,
}

impl CloudTrailLive {
    pub fn new(sdk: &SdkConfig, window: TimeWindow) -> Self {
        Self {
            client: aws_sdk_cloudtrail::Client::new(sdk),
            window,
        }
    }

    /// LookupEvents accepts exactly one lookup attribute; pick the most selective one and
    /// apply the rest client-side.
    pub fn lookup_attribute(q: &AuditQuery) -> Option<(LookupAttributeKey, String)> {
        if let Some(n) = &q.event_name {
            Some((LookupAttributeKey::EventName, n.clone()))
        } else if let Some(r) = &q.resource {
            Some((LookupAttributeKey::ResourceName, r.clone()))
        } else if let Some(u) = &q.username {
            Some((LookupAttributeKey::Username, u.clone()))
        } else if let Some(s) = &q.event_source {
            let s = if s.contains('.') {
                s.clone()
            } else {
                format!("{s}.amazonaws.com")
            };
            Some((LookupAttributeKey::EventSource, s))
        } else if !q.include_read_only {
            Some((LookupAttributeKey::ReadOnly, "false".into()))
        } else {
            None
        }
    }
}

#[async_trait]
impl AuditBackend for CloudTrailLive {
    async fn lookup(&self, q: &AuditQuery) -> Result<Vec<Value>, EvidenceError> {
        let (start, end) = match (q.start, q.end) {
            (Some(s), Some(e)) => (s, e),
            _ => self.window.resolve_bounded(None, None),
        };
        let attrs = match Self::lookup_attribute(q) {
            Some((k, v)) => Some(vec![
                LookupAttribute::builder()
                    .attribute_key(k)
                    .attribute_value(v)
                    .build()
                    .map_err(EvidenceError::backend)?,
            ]),
            None => None,
        };
        let mut out = Vec::new();
        let mut next: Option<String> = None;
        for _page in 0..10 {
            let resp = self
                .client
                .lookup_events()
                .set_lookup_attributes(attrs.clone())
                .start_time(smithy(start))
                .end_time(smithy(end))
                .max_results(50)
                .set_next_token(next.clone())
                .send()
                .await
                .map_err(err)?;
            for e in resp.events() {
                if let Some(raw) = e.cloud_trail_event()
                    && let Ok(v) = serde_json::from_str::<Value>(raw)
                    && audit_matches(&v, q)
                {
                    out.push(v);
                }
            }
            next = resp.next_token().map(str::to_string);
            if next.is_none() || out.len() >= q.limit {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insights_query_translation() {
        let q = LogQuery {
            pattern: Some("timeout|5\\d\\d".into()),
            source: Some("orders-api".into()),
            limit: 200,
            ..LogQuery::default()
        };
        let s = CloudWatchLogsInsights::insights_query(&q);
        assert!(s.starts_with("fields @timestamp, @message"));
        assert!(s.contains("filter @message like /(?i)timeout|5\\d\\d/"));
        assert!(s.contains("filter @logStream like /orders-api/"));
        assert!(s.ends_with("limit 200"));
    }

    #[test]
    fn cloudtrail_picks_one_lookup_attribute() {
        let q = AuditQuery {
            event_name: Some("RevokeSecurityGroupIngress".into()),
            username: Some("terraform".into()),
            ..AuditQuery::default()
        };
        assert_eq!(
            CloudTrailLive::lookup_attribute(&q).unwrap().0,
            LookupAttributeKey::EventName
        );
        let q = AuditQuery::default();
        assert_eq!(
            CloudTrailLive::lookup_attribute(&q).unwrap(),
            (LookupAttributeKey::ReadOnly, "false".into())
        );
        let q = AuditQuery {
            event_source: Some("ec2".into()),
            ..AuditQuery::default()
        };
        assert_eq!(CloudTrailLive::lookup_attribute(&q).unwrap().1, "ec2.amazonaws.com");
    }
}
