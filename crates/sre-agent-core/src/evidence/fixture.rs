//! Offline backends over a scenario fixture directory (see `scenarios/SCHEMA.md`):
//! `k8s.json`, `logs.jsonl`, `metrics.json`, `cloudtrail.jsonl`, `aws.json`, optional `alert.json`.
//!
//! The same [`FixtureBundle`] implements every backend trait, so an investigation over a
//! fixture exercises exactly the summarisation code paths a live investigation does.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;

use super::backend::*;
use super::cloudtrail::{audit_matches, event_time};
use super::logs::LogMatcher;
use super::metrics::{Selector, clip_points};
use super::{
    AwsDescribeTools, CloudTrailTools, DeployHistoryTools, EvidenceError, EvidenceSource, KubernetesTools, LogsTools,
    MetricsTools, Toolbox,
};
use crate::alert::Alert;
use crate::time::{value_ts, within};

/// All evidence of one scenario variant, loaded into memory.
#[derive(Debug, Clone, Default)]
pub struct FixtureBundle {
    pub dir: PathBuf,
    pub k8s: Vec<Value>,
    pub logs: Vec<LogRecord>,
    pub series: Vec<super::backend::Series>,
    pub cloudtrail: Vec<Value>,
    pub aws: serde_json::Map<String, Value>,
    pub alert: Option<Alert>,
}

impl FixtureBundle {
    /// Loads every known fixture file present in `dir`; missing files are simply empty.
    pub fn load(dir: impl AsRef<Path>) -> anyhow::Result<Self> {
        let dir = dir.as_ref();
        anyhow::ensure!(dir.is_dir(), "fixture directory {} does not exist", dir.display());
        let read = |name: &str| -> anyhow::Result<Option<String>> {
            let p = dir.join(name);
            if p.exists() {
                Ok(Some(
                    std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?,
                ))
            } else {
                Ok(None)
            }
        };
        let parse_json = |name: &str, raw: &str| -> anyhow::Result<Value> {
            serde_json::from_str(raw).with_context(|| format!("parsing {}/{name}", dir.display()))
        };
        let parse_jsonl = |name: &str, raw: &str| -> anyhow::Result<Vec<Value>> {
            raw.lines()
                .enumerate()
                .filter(|(_, l)| !l.trim().is_empty())
                .map(|(i, l)| {
                    serde_json::from_str(l).with_context(|| format!("parsing {}/{name} line {}", dir.display(), i + 1))
                })
                .collect()
        };

        let mut bundle = Self {
            dir: dir.to_path_buf(),
            ..Self::default()
        };
        if let Some(raw) = read("k8s.json")? {
            let v = parse_json("k8s.json", &raw)?;
            bundle.k8s = v.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        }
        if let Some(raw) = read("logs.jsonl")? {
            bundle.logs = parse_jsonl("logs.jsonl", &raw)?
                .iter()
                .filter_map(LogRecord::from_json)
                .collect();
        }
        if let Some(raw) = read("metrics.json")? {
            let v = parse_json("metrics.json", &raw)?;
            let series = v.get("series").cloned().unwrap_or(Value::Array(vec![]));
            bundle.series =
                serde_json::from_value(series).with_context(|| format!("metrics.json in {}", dir.display()))?;
        }
        if let Some(raw) = read("cloudtrail.jsonl")? {
            bundle.cloudtrail = parse_jsonl("cloudtrail.jsonl", &raw)?;
        }
        if let Some(raw) = read("aws.json")?
            && let Value::Object(map) = parse_json("aws.json", &raw)?
        {
            bundle.aws = map;
        }
        if let Some(raw) = read("alert.json")? {
            bundle.alert = Some(Alert::parse(&raw).with_context(|| format!("parsing {}/alert.json", dir.display()))?);
        }
        Ok(bundle)
    }

    /// The incident anchor time: the alert time if known, otherwise the latest timestamp seen
    /// anywhere in the fixtures.
    pub fn anchor_time(&self) -> DateTime<Utc> {
        if let Some(ts) = self.alert.as_ref().and_then(|a| a.started_at) {
            return ts;
        }
        let k8s = self.k8s.iter().filter_map(|o| {
            ["lastTimestamp", "eventTime", "firstTimestamp"]
                .iter()
                .find_map(|k| o.get(*k).and_then(value_ts))
        });
        let logs = self.logs.iter().filter_map(|l| l.ts);
        let trail = self.cloudtrail.iter().filter_map(event_time);
        let metrics = self
            .series
            .iter()
            .filter_map(|s| s.points.last())
            .filter_map(|(t, _)| Utc.timestamp_opt(*t, 0).single());
        k8s.chain(logs)
            .chain(trail)
            .chain(metrics)
            .max()
            .unwrap_or_else(Utc::now)
    }

    /// Builds the standard toolbox over this fixture: every evidence source backed by `self`.
    pub fn toolbox(self) -> Toolbox {
        let has_aws = !self.aws.is_empty();
        let b = Arc::new(self);
        let mut sources: Vec<Arc<dyn EvidenceSource>> = vec![
            Arc::new(KubernetesTools::new(b.clone())),
            Arc::new(MetricsTools::new(Some(b.clone()), Some(b.clone()))),
            Arc::new(LogsTools::new(b.clone())),
            Arc::new(CloudTrailTools::new(b.clone())),
            Arc::new(DeployHistoryTools::new(Some(b.clone()), Some(b.clone()))),
        ];
        if has_aws {
            sources.push(Arc::new(AwsDescribeTools::new(b)));
        }
        Toolbox::new(sources)
    }
}

fn kind_matches(obj: &Value, kind: &str) -> bool {
    obj.get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case(kind))
}

fn namespace_matches(obj: &Value, ns: Option<&str>) -> bool {
    ns.is_none_or(|ns| {
        let obj_ns = obj.pointer("/metadata/namespace").and_then(Value::as_str);
        obj_ns.is_none_or(|o| o == ns)
    })
}

#[async_trait]
impl KubeBackend for FixtureBundle {
    async fn list(&self, kind: &str, namespace: Option<&str>) -> Result<Vec<Value>, EvidenceError> {
        Ok(self
            .k8s
            .iter()
            .filter(|o| kind_matches(o, kind) && namespace_matches(o, namespace))
            .cloned()
            .collect())
    }

    async fn pod_logs(&self, q: &PodLogQuery) -> Result<Vec<LogRecord>, EvidenceError> {
        let prefix = format!("{}/{}", q.namespace, q.pod);
        let mut out: Vec<LogRecord> = self
            .logs
            .iter()
            .filter(|l| l.source.starts_with(&prefix))
            .filter(|l| {
                q.container
                    .as_deref()
                    .is_none_or(|c| l.source.rsplit('/').next() == Some(c))
            })
            .filter(|l| within(l.ts, q.start, q.end))
            .cloned()
            .collect();
        if out.len() > q.tail {
            out.drain(..out.len() - q.tail);
        }
        Ok(out)
    }
}

fn is_cloudwatch(s: &super::backend::Series) -> bool {
    s.labels.get("namespace").is_some_and(|n| n.starts_with("AWS/"))
}

#[async_trait]
impl PromBackend for FixtureBundle {
    async fn query_range(&self, q: &PromQuery) -> Result<Vec<super::backend::Series>, EvidenceError> {
        let selector = Selector::extract(&q.query)
            .ok_or_else(|| EvidenceError::InvalidArgs(format!("could not find a series selector in '{}'", q.query)))?;
        Ok(self
            .series
            .iter()
            .filter(|s| !is_cloudwatch(s) && selector.matches(s))
            .map(|s| clip_points(s, q.start, q.end))
            .collect())
    }

    async fn list_metrics(&self, filter: Option<&str>) -> Result<Vec<String>, EvidenceError> {
        let mut names: Vec<String> = self
            .series
            .iter()
            .filter(|s| !is_cloudwatch(s))
            .map(|s| s.name.clone())
            .filter(|n| filter.is_none_or(|f| n.contains(f)))
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}

#[async_trait]
impl CloudWatchMetricsBackend for FixtureBundle {
    async fn get_metric_data(&self, q: &CloudWatchQuery) -> Result<Vec<super::backend::Series>, EvidenceError> {
        Ok(self
            .series
            .iter()
            .filter(|s| is_cloudwatch(s) && s.name == q.metric_name)
            .filter(|s| s.labels.get("namespace").is_some_and(|n| n == &q.namespace))
            .filter(|s| q.dimensions.iter().all(|(k, v)| s.labels.get(k) == Some(v)))
            .map(|s| clip_points(s, q.start, q.end))
            .collect())
    }

    async fn list_metrics(&self, namespace: Option<&str>) -> Result<Vec<super::backend::Series>, EvidenceError> {
        Ok(self
            .series
            .iter()
            .filter(|s| is_cloudwatch(s))
            .filter(|s| namespace.is_none_or(|ns| s.labels.get("namespace").is_some_and(|n| n == ns)))
            .map(|s| super::backend::Series {
                name: s.name.clone(),
                labels: s.labels.clone(),
                points: vec![],
            })
            .collect())
    }
}

#[async_trait]
impl LogsBackend for FixtureBundle {
    fn describe(&self) -> String {
        format!("fixture logs ({} records)", self.logs.len())
    }

    async fn search(&self, q: &LogQuery) -> Result<Vec<LogRecord>, EvidenceError> {
        let matcher = LogMatcher::new(q)?;
        Ok(self.logs.iter().filter(|l| matcher.matches(l)).cloned().collect())
    }
}

#[async_trait]
impl AuditBackend for FixtureBundle {
    async fn lookup(&self, q: &AuditQuery) -> Result<Vec<Value>, EvidenceError> {
        Ok(self
            .cloudtrail
            .iter()
            .filter(|r| audit_matches(r, q))
            .cloned()
            .collect())
    }
}

#[async_trait]
impl AwsDescribeBackend for FixtureBundle {
    fn operations(&self) -> Vec<String> {
        self.aws.keys().cloned().collect()
    }

    async fn describe(&self, operation: &str) -> Result<Option<Value>, EvidenceError> {
        Ok(self
            .aws
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(operation))
            .map(|(_, v)| v.clone()))
    }
}
