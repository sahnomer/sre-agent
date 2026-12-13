//! Alert ingestion. Accepts the payloads on-call tooling actually emits and normalises them:
//!
//! * Prometheus **Alertmanager** webhook payloads (`version: "4"`, `alerts[]`).
//! * **CloudWatch alarm** notifications: the SNS envelope (`Type: Notification`, `Message` is
//!   the alarm JSON as a string), the same envelope wrapped in a Lambda SNS event
//!   (`Records[].Sns`), the bare alarm JSON, or an EventBridge `CloudWatch Alarm State Change`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::time::{fmt_ts, parse_ts};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertSource {
    Alertmanager,
    CloudwatchAlarm,
    /// Built from a scenario description (fixtures without an alert file).
    Synthetic,
}

/// A normalised alert: what the investigator is told at the start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub source: AlertSource,
    pub title: String,
    /// `firing`/`resolved` (Alertmanager) or `ALARM`/`OK` (CloudWatch).
    pub status: String,
    pub severity: Option<String>,
    pub description: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub labels: BTreeMap<String, String>,
    /// Extra human-readable facts (metric definitions, per-alert summaries, state reasons).
    pub details: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AlertParseError {
    #[error("alert payload is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unrecognised alert payload: expected an Alertmanager webhook or a CloudWatch alarm (SNS) message")]
    Unrecognised,
}

impl Alert {
    /// Detects the payload type and parses it.
    pub fn parse(raw: &str) -> Result<Self, AlertParseError> {
        let v: Value = serde_json::from_str(raw)?;
        Self::from_value(&v)
    }

    pub fn from_value(v: &Value) -> Result<Self, AlertParseError> {
        if v.get("alerts").is_some_and(Value::is_array) {
            return Ok(parse_alertmanager(v));
        }
        if let Some(records) = v.get("Records").and_then(Value::as_array)
            && let Some(sns) = records.iter().find_map(|r| r.get("Sns"))
        {
            return Self::from_value(sns);
        }
        if v.get("Type").and_then(Value::as_str) == Some("Notification") {
            let inner = v
                .get("Message")
                .and_then(Value::as_str)
                .ok_or(AlertParseError::Unrecognised)?;
            let msg: Value = serde_json::from_str(inner)?;
            let mut alert = Self::from_value(&msg)?;
            if let Some(topic) = v.get("TopicArn").and_then(Value::as_str) {
                alert.labels.insert("sns_topic".into(), topic.into());
            }
            return Ok(alert);
        }
        if v.get("AlarmName").is_some() {
            return Ok(parse_cloudwatch_alarm(v));
        }
        if v.get("detail-type").and_then(Value::as_str) == Some("CloudWatch Alarm State Change") {
            return Ok(parse_eventbridge_alarm(v));
        }
        Err(AlertParseError::Unrecognised)
    }

    /// Renders the alert for the model's first message.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Alert: {}", self.title);
        let _ = writeln!(out, "Source: {:?} | status: {}", self.source, self.status);
        if let Some(sev) = &self.severity {
            let _ = writeln!(out, "Severity: {sev}");
        }
        if let Some(ts) = &self.started_at {
            let _ = writeln!(out, "Started at: {}", fmt_ts(ts));
        }
        if let Some(d) = &self.description {
            let _ = writeln!(out, "Description: {d}");
        }
        if !self.labels.is_empty() {
            let labels: Vec<String> = self.labels.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let _ = writeln!(out, "Labels: {}", labels.join(", "));
        }
        for d in &self.details {
            let _ = writeln!(out, "- {d}");
        }
        out
    }
}

fn str_map(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
                .collect()
        })
        .unwrap_or_default()
}

fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn parse_alertmanager(v: &Value) -> Alert {
    let common_labels = str_map(v.get("commonLabels"));
    let common_ann = str_map(v.get("commonAnnotations"));
    let alerts = v.get("alerts").and_then(Value::as_array).cloned().unwrap_or_default();
    let started_at = alerts.iter().filter_map(|a| s(a, "startsAt").and_then(parse_ts)).min();
    let first_labels = alerts.first().map(|a| str_map(a.get("labels"))).unwrap_or_default();
    let first_ann = alerts
        .first()
        .map(|a| str_map(a.get("annotations")))
        .unwrap_or_default();
    let pick = |key: &str, l: &BTreeMap<String, String>, f: &BTreeMap<String, String>| {
        l.get(key).or_else(|| f.get(key)).cloned()
    };
    let title = pick("alertname", &common_labels, &first_labels).unwrap_or_else(|| "Alertmanager alert".into());
    let summary = pick("summary", &common_ann, &first_ann);
    let description = pick("description", &common_ann, &first_ann);
    let mut details: Vec<String> = alerts
        .iter()
        .take(10)
        .map(|a| {
            let labels = str_map(a.get("labels"));
            let distinct: Vec<String> = labels
                .iter()
                .filter(|(k, _)| !common_labels.contains_key(*k))
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            format!(
                "alert {} since {}{}",
                s(a, "status").unwrap_or("firing"),
                s(a, "startsAt").unwrap_or("?"),
                if distinct.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", distinct.join(", "))
                }
            )
        })
        .collect();
    if alerts.len() > 10 {
        details.push(format!("… and {} more alerts in the group", alerts.len() - 10));
    }
    if let Some(url) = alerts.first().and_then(|a| s(a, "generatorURL")) {
        details.push(format!("generator: {url}"));
    }
    Alert {
        source: AlertSource::Alertmanager,
        title,
        status: s(v, "status").unwrap_or("firing").to_string(),
        severity: pick("severity", &common_labels, &first_labels),
        description: match (summary, description) {
            (Some(a), Some(b)) => Some(format!("{a} — {b}")),
            (a, b) => a.or(b),
        },
        started_at,
        labels: if common_labels.is_empty() {
            first_labels
        } else {
            common_labels
        },
        details,
    }
}

fn describe_metric_stat(stat: &Value) -> Option<String> {
    let metric = stat.get("Metric")?;
    let dims = dims_to_string(metric.get("Dimensions"));
    Some(format!(
        "{} {} {}/{}s{}",
        s(metric, "Namespace").unwrap_or("?"),
        s(metric, "MetricName").unwrap_or("?"),
        s(stat, "Stat").unwrap_or("?"),
        stat.get("Period").and_then(Value::as_i64).unwrap_or(0),
        dims
    ))
}

fn dims_to_string(dims: Option<&Value>) -> String {
    let items: Vec<String> = dims
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|d| {
                    let name = s(d, "name").or_else(|| s(d, "Name")).unwrap_or("?");
                    let value = s(d, "value").or_else(|| s(d, "Value")).unwrap_or("?");
                    format!("{name}={value}")
                })
                .collect()
        })
        .unwrap_or_default();
    if items.is_empty() {
        String::new()
    } else {
        format!(" {{{}}}", items.join(", "))
    }
}

fn parse_cloudwatch_alarm(v: &Value) -> Alert {
    let mut labels = BTreeMap::new();
    let mut details = Vec::new();
    if let Some(arn) = s(v, "AlarmArn") {
        labels.insert("alarm_arn".into(), arn.into());
        if let Some(region) = arn.split(':').nth(3) {
            labels.insert("region".into(), region.into());
        }
    }
    if let Some(acct) = s(v, "AWSAccountId") {
        labels.insert("account".into(), acct.into());
    }
    if let Some(reason) = s(v, "NewStateReason") {
        details.push(format!("state reason: {reason}"));
    }
    if let Some(trigger) = v.get("Trigger") {
        if let Some(name) = s(trigger, "MetricName") {
            let dims = dims_to_string(trigger.get("Dimensions"));
            details.push(format!(
                "metric: {} {} {}/{}s{}",
                s(trigger, "Namespace").unwrap_or("?"),
                name,
                s(trigger, "Statistic")
                    .or_else(|| s(trigger, "ExtendedStatistic"))
                    .unwrap_or("?"),
                trigger.get("Period").and_then(Value::as_i64).unwrap_or(0),
                dims
            ));
            labels.insert("metric".into(), name.into());
        }
        for m in trigger.get("Metrics").and_then(Value::as_array).into_iter().flatten() {
            let id = s(m, "Id").unwrap_or("?");
            if let Some(expr) = s(m, "Expression") {
                details.push(format!("metric math {id} = {expr} ({})", s(m, "Label").unwrap_or("")));
            } else if let Some(desc) = m.get("MetricStat").and_then(describe_metric_stat) {
                details.push(format!("metric {id}: {desc}"));
            }
        }
        if let (Some(op), Some(th)) = (s(trigger, "ComparisonOperator"), trigger.get("Threshold")) {
            details.push(format!(
                "condition: {op} {th} for {} of {} periods",
                trigger
                    .get("DatapointsToAlarm")
                    .or_else(|| trigger.get("EvaluationPeriods"))
                    .unwrap_or(&Value::Null),
                trigger.get("EvaluationPeriods").unwrap_or(&Value::Null)
            ));
        }
    }
    Alert {
        source: AlertSource::CloudwatchAlarm,
        title: s(v, "AlarmName").unwrap_or("CloudWatch alarm").to_string(),
        status: s(v, "NewStateValue").unwrap_or("ALARM").to_string(),
        severity: None,
        description: s(v, "AlarmDescription").map(str::to_string),
        started_at: s(v, "StateChangeTime").and_then(parse_ts),
        labels,
        details,
    }
}

fn parse_eventbridge_alarm(v: &Value) -> Alert {
    let detail = v.get("detail").cloned().unwrap_or(Value::Null);
    let state = detail.get("state").cloned().unwrap_or(Value::Null);
    let mut labels = BTreeMap::new();
    if let Some(region) = s(v, "region") {
        labels.insert("region".into(), region.into());
    }
    if let Some(acct) = s(v, "account") {
        labels.insert("account".into(), acct.into());
    }
    let mut details = Vec::new();
    if let Some(reason) = s(&state, "reason") {
        details.push(format!("state reason: {reason}"));
    }
    let config = detail.get("configuration").cloned().unwrap_or(Value::Null);
    for m in config.get("metrics").and_then(Value::as_array).into_iter().flatten() {
        let id = s(m, "id").unwrap_or("?");
        if let Some(expr) = s(m, "expression") {
            details.push(format!("metric math {id} = {expr}"));
        } else if let Some(stat) = m.get("metricStat") {
            let metric = stat.get("metric").cloned().unwrap_or(Value::Null);
            details.push(format!(
                "metric {id}: {} {} {}",
                s(&metric, "namespace").unwrap_or("?"),
                s(&metric, "name").unwrap_or("?"),
                s(stat, "stat").unwrap_or("?")
            ));
        }
    }
    Alert {
        source: AlertSource::CloudwatchAlarm,
        title: s(&detail, "alarmName").unwrap_or("CloudWatch alarm").to_string(),
        status: s(&state, "value").unwrap_or("ALARM").to_string(),
        severity: None,
        description: s(&config, "description").map(str::to_string),
        started_at: s(&state, "timestamp")
            .and_then(parse_ts)
            .or_else(|| s(v, "time").and_then(parse_ts)),
        labels,
        details,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_alertmanager_webhook() {
        let payload = json!({
            "version": "4", "groupKey": "{}:{alertname=\"KubePodCrashLooping\"}", "status": "firing",
            "receiver": "oncall", "groupLabels": {"alertname": "KubePodCrashLooping"},
            "commonLabels": {"alertname": "KubePodCrashLooping", "namespace": "shop", "severity": "critical"},
            "commonAnnotations": {"summary": "Pod is crash looping"},
            "externalURL": "http://alertmanager.example.com",
            "alerts": [
                {"status": "firing", "labels": {"alertname": "KubePodCrashLooping", "namespace": "shop", "pod": "checkout-1", "severity": "critical"},
                 "annotations": {"summary": "Pod is crash looping"}, "startsAt": "2026-12-01T10:05:00Z", "endsAt": "0001-01-01T00:00:00Z",
                 "generatorURL": "http://prometheus.example.com/graph", "fingerprint": "abc"},
                {"status": "firing", "labels": {"alertname": "KubePodCrashLooping", "namespace": "shop", "pod": "checkout-2", "severity": "critical"},
                 "annotations": {}, "startsAt": "2026-12-01T10:03:00Z", "endsAt": "0001-01-01T00:00:00Z", "fingerprint": "def"}
            ]
        });
        let a = Alert::from_value(&payload).unwrap();
        assert_eq!(a.source, AlertSource::Alertmanager);
        assert_eq!(a.title, "KubePodCrashLooping");
        assert_eq!(a.severity.as_deref(), Some("critical"));
        assert_eq!(a.started_at, parse_ts("2026-12-01T10:03:00Z"));
        assert!(a.details.iter().any(|d| d.contains("pod=checkout-2")));
        assert!(a.render().contains("Pod is crash looping"));
    }

    #[test]
    fn parses_cloudwatch_sns_envelope_with_metric_math() {
        let alarm = json!({
            "AlarmName": "orders-api-alb-5xx-rate", "AlarmDescription": "5xx rate above 5%",
            "AWSAccountId": "123456789012", "NewStateValue": "ALARM",
            "NewStateReason": "Threshold Crossed: 3 out of the last 3 datapoints were greater than the threshold (5.0).",
            "StateChangeTime": "2026-12-01T10:07:00.000+0000", "Region": "EU (Ireland)",
            "AlarmArn": "arn:aws:cloudwatch:eu-west-1:123456789012:alarm:orders-api-alb-5xx-rate",
            "OldStateValue": "OK",
            "Trigger": {"Period": 60, "EvaluationPeriods": 3, "ComparisonOperator": "GreaterThanThreshold", "Threshold": 5.0,
                "Metrics": [
                    {"Expression": "100*(m1+m2)/m3", "Id": "e1", "Label": "5xx rate %", "ReturnData": true},
                    {"Id": "m1", "MetricStat": {"Metric": {"Dimensions": [{"value": "app/shop-prod-alb/50dc6c495c0c9188", "name": "LoadBalancer"}],
                        "MetricName": "HTTPCode_Target_5XX_Count", "Namespace": "AWS/ApplicationELB"}, "Period": 60, "Stat": "Sum"}, "ReturnData": false}
                ]}
        });
        let envelope = json!({"Type": "Notification", "MessageId": "1", "TopicArn": "arn:aws:sns:eu-west-1:123456789012:oncall",
            "Subject": "ALARM", "Message": alarm.to_string(), "Timestamp": "2026-12-01T10:07:01.000Z"});
        let a = Alert::from_value(&envelope).unwrap();
        assert_eq!(a.source, AlertSource::CloudwatchAlarm);
        assert_eq!(a.title, "orders-api-alb-5xx-rate");
        assert_eq!(a.labels.get("region").map(String::as_str), Some("eu-west-1"));
        assert_eq!(a.started_at, parse_ts("2026-12-01T10:07:00Z"));
        assert!(
            a.details
                .iter()
                .any(|d| d.contains("HTTPCode_Target_5XX_Count") && d.contains("LoadBalancer=app/shop-prod-alb"))
        );
        assert!(a.details.iter().any(|d| d.contains("100*(m1+m2)/m3")));

        // Same alarm delivered to Lambda via SNS.
        let lambda = json!({"Records": [{"EventSource": "aws:sns", "Sns": envelope}]});
        assert_eq!(Alert::from_value(&lambda).unwrap().title, "orders-api-alb-5xx-rate");
    }

    #[test]
    fn parses_single_metric_alarm_and_eventbridge() {
        let alarm = json!({"AlarmName": "orders-table-throttles", "NewStateValue": "ALARM", "StateChangeTime": "2026-12-01T10:02:00.000+0000",
            "Trigger": {"MetricName": "ThrottledRequests", "Namespace": "AWS/DynamoDB", "Statistic": "SUM", "Period": 60,
                "Dimensions": [{"value": "orders", "name": "TableName"}], "EvaluationPeriods": 1, "ComparisonOperator": "GreaterThanThreshold", "Threshold": 0.0}});
        let a = Alert::from_value(&alarm).unwrap();
        assert!(
            a.details
                .iter()
                .any(|d| d.contains("AWS/DynamoDB ThrottledRequests SUM/60s {TableName=orders}"))
        );

        let eb = json!({"detail-type": "CloudWatch Alarm State Change", "source": "aws.cloudwatch", "region": "eu-west-1", "account": "123456789012",
            "time": "2026-12-01T10:02:00Z", "detail": {"alarmName": "orders-table-throttles", "state": {"value": "ALARM", "reason": "Threshold Crossed", "timestamp": "2026-12-01T10:02:00.000+0000"},
            "configuration": {"metrics": [{"id": "m1", "metricStat": {"metric": {"namespace": "AWS/DynamoDB", "name": "ThrottledRequests"}, "stat": "Sum"}}]}}});
        let a = Alert::from_value(&eb).unwrap();
        assert_eq!(a.title, "orders-table-throttles");
        assert_eq!(a.status, "ALARM");
    }

    #[test]
    fn rejects_unknown_payloads() {
        assert!(matches!(
            Alert::parse("{\"foo\": 1}"),
            Err(AlertParseError::Unrecognised)
        ));
        assert!(matches!(Alert::parse("not json"), Err(AlertParseError::Json(_))));
    }
}
