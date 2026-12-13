//! Live Kubernetes backend (kube-rs). Read-only: list objects and read pod logs. Secrets are
//! never listed.

use std::fmt::Debug;

use async_trait::async_trait;
use chrono::Utc;
use k8s_openapi::api::{apps, autoscaling, batch, core, networking, policy};
use kube::api::{Api, ListParams, LogParams};
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::{Client, Config};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sre_agent_core::evidence::EvidenceError;
use sre_agent_core::evidence::backend::{KubeBackend, LogRecord, PodLogQuery};
use sre_agent_core::time::parse_ts;

/// Maximum pods whose logs are fetched for a name-prefix query.
const MAX_PODS_PER_QUERY: usize = 6;

pub struct LiveKube {
    client: Client,
}

impl LiveKube {
    /// Connects using the given kubeconfig context, or the default chain (in-cluster config,
    /// then the current kubeconfig context).
    pub async fn connect(context: Option<&str>) -> anyhow::Result<Self> {
        let client = match context {
            Some(ctx) => {
                let kubeconfig = Kubeconfig::read()?;
                let options = KubeConfigOptions {
                    context: Some(ctx.to_string()),
                    ..KubeConfigOptions::default()
                };
                Client::try_from(Config::from_custom_kubeconfig(kubeconfig, &options).await?)?
            }
            None => Client::try_default().await?,
        };
        Ok(Self { client })
    }
}

async fn list_namespaced<K>(client: &Client, ns: Option<&str>, kind: &str) -> Result<Vec<Value>, EvidenceError>
where
    K: kube::Resource<Scope = k8s_openapi::NamespaceResourceScope> + Clone + DeserializeOwned + Serialize + Debug,
    K::DynamicType: Default,
{
    let api: Api<K> = match ns {
        Some(n) => Api::namespaced(client.clone(), n),
        None => Api::all(client.clone()),
    };
    let list = api
        .list(&ListParams::default().limit(500))
        .await
        .map_err(EvidenceError::backend)?;
    Ok(list.items.into_iter().map(|o| with_kind(o, kind)).collect())
}

async fn list_cluster<K>(client: &Client, kind: &str) -> Result<Vec<Value>, EvidenceError>
where
    K: kube::Resource<Scope = k8s_openapi::ClusterResourceScope> + Clone + DeserializeOwned + Serialize + Debug,
    K::DynamicType: Default,
{
    let api: Api<K> = Api::all(client.clone());
    let list = api
        .list(&ListParams::default().limit(500))
        .await
        .map_err(EvidenceError::backend)?;
    Ok(list.items.into_iter().map(|o| with_kind(o, kind)).collect())
}

fn with_kind<T: Serialize>(obj: T, kind: &str) -> Value {
    let mut v = serde_json::to_value(obj).unwrap_or(Value::Null);
    if let Some(m) = v.as_object_mut() {
        m.entry("kind").or_insert_with(|| Value::String(kind.to_string()));
    }
    v
}

/// Best-effort level detection for plain-text and JSON log lines.
fn detect_level(message: &str) -> Option<String> {
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(message)
        && let Some(l) = m.get("level").or_else(|| m.get("severity")).and_then(Value::as_str)
    {
        return Some(l.to_lowercase());
    }
    let upper = message.to_uppercase();
    ["FATAL", "PANIC", "ERROR", "WARN", "INFO", "DEBUG"]
        .iter()
        .find(|lvl| upper.contains(*lvl))
        .map(|l| l.to_lowercase())
}

#[async_trait]
impl KubeBackend for LiveKube {
    async fn list(&self, kind: &str, ns: Option<&str>) -> Result<Vec<Value>, EvidenceError> {
        let c = &self.client;
        match kind {
            "Pod" => list_namespaced::<core::v1::Pod>(c, ns, kind).await,
            "Service" => list_namespaced::<core::v1::Service>(c, ns, kind).await,
            "ConfigMap" => list_namespaced::<core::v1::ConfigMap>(c, ns, kind).await,
            "Event" => list_namespaced::<core::v1::Event>(c, ns, kind).await,
            "Deployment" => list_namespaced::<apps::v1::Deployment>(c, ns, kind).await,
            "ReplicaSet" => list_namespaced::<apps::v1::ReplicaSet>(c, ns, kind).await,
            "StatefulSet" => list_namespaced::<apps::v1::StatefulSet>(c, ns, kind).await,
            "DaemonSet" => list_namespaced::<apps::v1::DaemonSet>(c, ns, kind).await,
            "Ingress" => list_namespaced::<networking::v1::Ingress>(c, ns, kind).await,
            "HorizontalPodAutoscaler" => list_namespaced::<autoscaling::v2::HorizontalPodAutoscaler>(c, ns, kind).await,
            "Job" => list_namespaced::<batch::v1::Job>(c, ns, kind).await,
            "CronJob" => list_namespaced::<batch::v1::CronJob>(c, ns, kind).await,
            "PodDisruptionBudget" => list_namespaced::<policy::v1::PodDisruptionBudget>(c, ns, kind).await,
            "Node" => list_cluster::<core::v1::Node>(c, kind).await,
            other => Err(EvidenceError::Unsupported(format!("kind {other}"))),
        }
    }

    async fn pod_logs(&self, q: &PodLogQuery) -> Result<Vec<LogRecord>, EvidenceError> {
        let api: Api<core::v1::Pod> = Api::namespaced(self.client.clone(), &q.namespace);
        let pods = api.list(&ListParams::default()).await.map_err(EvidenceError::backend)?;
        let names: Vec<String> = pods
            .items
            .iter()
            .filter_map(|p| p.metadata.name.clone())
            .filter(|n| n == &q.pod || n.starts_with(&q.pod))
            .take(MAX_PODS_PER_QUERY)
            .collect();
        if names.is_empty() {
            return Err(EvidenceError::InvalidArgs(format!(
                "no pod named or prefixed '{}' in {}",
                q.pod, q.namespace
            )));
        }
        let since_seconds = q.start.map(|s| (Utc::now() - s).num_seconds().max(1));
        let mut out = Vec::new();
        for name in names {
            let params = LogParams {
                container: q.container.clone(),
                previous: q.previous,
                tail_lines: Some(q.tail as i64),
                timestamps: true,
                since_seconds,
                ..LogParams::default()
            };
            let text = match api.logs(&name, &params).await {
                Ok(t) => t,
                Err(e) => {
                    out.push(LogRecord {
                        ts: None,
                        source: format!("{}/{name}", q.namespace),
                        level: Some("error".into()),
                        message: format!("<could not read logs: {e}>"),
                    });
                    continue;
                }
            };
            let source = format!("{}/{name}/{}", q.namespace, q.container.as_deref().unwrap_or("default"));
            for line in text.lines() {
                let (ts, msg) = line.split_once(' ').map_or((None, line), |(t, m)| (parse_ts(t), m));
                if ts.is_some_and(|t| q.end.is_some_and(|e| t > e)) {
                    continue;
                }
                out.push(LogRecord {
                    ts,
                    source: source.clone(),
                    level: detect_level(msg),
                    message: msg.to_string(),
                });
            }
        }
        out.sort_by_key(|l| l.ts);
        if out.len() > q.tail {
            out.drain(..out.len() - q.tail);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_levels() {
        assert_eq!(detect_level(r#"{"level":"WARN","msg":"x"}"#).as_deref(), Some("warn"));
        assert_eq!(detect_level("2026/12/01 ERROR boom").as_deref(), Some("error"));
        assert_eq!(detect_level("plain"), None);
    }

    #[test]
    fn typed_objects_serialize_with_kind() {
        let pod = core::v1::Pod::default();
        let v = with_kind(pod, "Pod");
        assert_eq!(v["kind"], "Pod");
    }
}
