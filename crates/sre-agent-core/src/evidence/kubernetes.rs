//! Kubernetes evidence tools: list, describe, events, pod logs, rollout history.

use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::backend::{KubeBackend, PodLogQuery};
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema, time_range_props};
use crate::llm::ToolSpec;
use crate::text::clip;
use crate::time::{fmt_ts, value_ts};

/// Kinds the tools accept. Secrets are deliberately excluded.
pub const SUPPORTED_KINDS: &[&str] = &[
    "Pod",
    "Deployment",
    "ReplicaSet",
    "StatefulSet",
    "DaemonSet",
    "Service",
    "Ingress",
    "ConfigMap",
    "Event",
    "Node",
    "HorizontalPodAutoscaler",
    "Job",
    "CronJob",
    "PodDisruptionBudget",
];

pub struct KubernetesTools {
    backend: Arc<dyn KubeBackend>,
}

impl KubernetesTools {
    pub fn new(backend: Arc<dyn KubeBackend>) -> Self {
        Self { backend }
    }
}

pub(crate) fn s<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

pub(crate) fn obj_name(v: &Value) -> &str {
    s(v, "/metadata/name").unwrap_or("?")
}

fn obj_ns(v: &Value) -> Option<&str> {
    s(v, "/metadata/namespace")
}

fn kind_of(v: &Value) -> &str {
    v.get("kind").and_then(Value::as_str).unwrap_or("Object")
}

/// Canonicalises a user-supplied kind (`deploy`, `pods`, `hpa` …).
pub fn normalize_kind(kind: &str) -> Result<&'static str, EvidenceError> {
    let k = kind.trim().to_ascii_lowercase();
    let k = k.trim_end_matches('s');
    let found = match k {
        "po" | "pod" => "Pod",
        "deploy" | "deployment" => "Deployment",
        "r" | "replicaset" => "ReplicaSet",
        "sts" | "statefulset" => "StatefulSet",
        "d" | "daemonset" => "DaemonSet",
        "svc" | "service" => "Service",
        "ing" | "ingres" | "ingress" => "Ingress",
        "cm" | "configmap" => "ConfigMap",
        "ev" | "event" => "Event",
        "no" | "node" => "Node",
        "hpa" | "horizontalpodautoscaler" => "HorizontalPodAutoscaler",
        "job" => "Job",
        "cj" | "cronjob" => "CronJob",
        "pdb" | "poddisruptionbudget" => "PodDisruptionBudget",
        "secret" => {
            return Err(EvidenceError::Unsupported("Secrets are never read by sre-agent".into()));
        }
        _ => {
            return Err(EvidenceError::InvalidArgs(format!(
                "unsupported kind '{kind}'; supported: {}",
                SUPPORTED_KINDS.join(", ")
            )));
        }
    };
    Ok(found)
}

/// Most recent modification time: max of managedFields times and creationTimestamp.
pub(crate) fn last_modified(v: &Value) -> Option<DateTime<Utc>> {
    let managed = v
        .pointer("/metadata/managedFields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("time").and_then(value_ts));
    managed
        .chain(v.pointer("/metadata/creationTimestamp").and_then(value_ts))
        .max()
}

fn short_image(image: &str) -> &str {
    image.rsplit('/').next().unwrap_or(image)
}

fn container_images(spec: Option<&Value>) -> String {
    spec.and_then(|s| s.get("containers"))
        .and_then(Value::as_array)
        .map(|cs| {
            cs.iter()
                .map(|c| {
                    format!(
                        "{}={}",
                        c.get("name").and_then(Value::as_str).unwrap_or("?"),
                        short_image(c.get("image").and_then(Value::as_str).unwrap_or("?"))
                    )
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default()
}

pub(crate) fn revision(v: &Value) -> Option<i64> {
    s(v, "/metadata/annotations/deployment.kubernetes.io~1revision").and_then(|r| r.parse().ok())
}

pub(crate) fn event_time(v: &Value) -> Option<DateTime<Utc>> {
    ["lastTimestamp", "eventTime", "firstTimestamp"]
        .iter()
        .find_map(|k| v.get(*k).and_then(value_ts))
        .or_else(|| v.pointer("/metadata/creationTimestamp").and_then(value_ts))
}

fn ts_or_q(ts: Option<DateTime<Utc>>) -> String {
    ts.map_or_else(|| "?".into(), |t| fmt_ts(&t))
}

/// One-line summary of any object.
pub fn summarize(v: &Value) -> String {
    let kind = kind_of(v);
    let name = obj_name(v);
    let ns = obj_ns(v).map(|n| format!(" ns={n}")).unwrap_or_default();
    let n = |p: &str| v.pointer(p).and_then(Value::as_i64).unwrap_or(0);
    match kind {
        "Pod" => {
            let statuses = v
                .pointer("/status/containerStatuses")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let ready = statuses
                .iter()
                .filter(|c| c.get("ready") == Some(&Value::Bool(true)))
                .count();
            let restarts: i64 = statuses
                .iter()
                .filter_map(|c| c.get("restartCount").and_then(Value::as_i64))
                .sum();
            let mut line = format!(
                "pod/{name}{ns} phase={} ready={ready}/{} restarts={restarts} images=[{}] node={}",
                s(v, "/status/phase").unwrap_or("?"),
                statuses.len(),
                container_images(v.get("spec")),
                s(v, "/spec/nodeName").unwrap_or("-")
            );
            for c in &statuses {
                let cname = c.get("name").and_then(Value::as_str).unwrap_or("?");
                if let Some(w) = c.pointer("/state/waiting/reason").and_then(Value::as_str) {
                    let _ = write!(line, " | {cname} waiting: {w}");
                }
                if let Some(t) = c.pointer("/lastState/terminated") {
                    let _ = write!(
                        line,
                        " | {cname} last terminated: {} exit={} at {}",
                        t.get("reason").and_then(Value::as_str).unwrap_or("?"),
                        t.get("exitCode").and_then(Value::as_i64).unwrap_or(-1),
                        t.get("finishedAt").and_then(Value::as_str).unwrap_or("?")
                    );
                }
                if let Some(started) = c.pointer("/state/running/startedAt").and_then(Value::as_str) {
                    let _ = write!(line, " | {cname} running since {started}");
                }
            }
            line
        }
        "Deployment" | "StatefulSet" => format!(
            "{}/{name}{ns} replicas desired={} ready={} updated={} available={} revision={} images=[{}] modified={}",
            kind.to_lowercase(),
            n("/spec/replicas"),
            n("/status/readyReplicas"),
            n("/status/updatedReplicas"),
            n("/status/availableReplicas"),
            revision(v).map_or_else(|| "?".into(), |r| r.to_string()),
            container_images(v.pointer("/spec/template/spec")),
            ts_or_q(last_modified(v))
        ),
        "ReplicaSet" => format!(
            "replicaset/{name}{ns} revision={} replicas={}/{} images=[{}] created={}",
            revision(v).map_or_else(|| "?".into(), |r| r.to_string()),
            n("/status/readyReplicas"),
            n("/spec/replicas"),
            container_images(v.pointer("/spec/template/spec")),
            s(v, "/metadata/creationTimestamp").unwrap_or("?")
        ),
        "Event" => format_event(v),
        "ConfigMap" => {
            let keys: Vec<&String> = v
                .get("data")
                .and_then(Value::as_object)
                .map(|m| m.keys().collect())
                .unwrap_or_default();
            format!(
                "configmap/{name}{ns} keys=[{}] last-modified={}",
                keys.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(","),
                ts_or_q(last_modified(v))
            )
        }
        "Node" => {
            let ready = v
                .pointer("/status/conditions")
                .and_then(Value::as_array)
                .and_then(|cs| {
                    cs.iter()
                        .find(|c| c.get("type").and_then(Value::as_str) == Some("Ready"))
                })
                .and_then(|c| c.get("status").and_then(Value::as_str))
                .unwrap_or("?");
            format!(
                "node/{name} ready={ready} created={}",
                s(v, "/metadata/creationTimestamp").unwrap_or("?")
            )
        }
        "CronJob" => format!(
            "cronjob/{name}{ns} schedule=\"{}\" suspend={} last-schedule={}",
            s(v, "/spec/schedule").unwrap_or("?"),
            v.pointer("/spec/suspend").and_then(Value::as_bool).unwrap_or(false),
            s(v, "/status/lastScheduleTime").unwrap_or("-")
        ),
        "Job" => format!(
            "job/{name}{ns} active={} succeeded={} failed={} started={} completed={}",
            n("/status/active"),
            n("/status/succeeded"),
            n("/status/failed"),
            s(v, "/status/startTime").unwrap_or("-"),
            s(v, "/status/completionTime").unwrap_or("-")
        ),
        _ => format!(
            "{}/{name}{ns} created={} last-modified={}",
            kind.to_lowercase(),
            s(v, "/metadata/creationTimestamp").unwrap_or("?"),
            ts_or_q(last_modified(v))
        ),
    }
}

fn format_event(v: &Value) -> String {
    let count = v.get("count").and_then(Value::as_i64).unwrap_or(1);
    format!(
        "{} {} {} {}/{}: {}{}",
        ts_or_q(event_time(v)),
        v.get("type").and_then(Value::as_str).unwrap_or("Normal"),
        v.get("reason").and_then(Value::as_str).unwrap_or("?"),
        s(v, "/involvedObject/kind").unwrap_or("?").to_lowercase(),
        s(v, "/involvedObject/name").unwrap_or("?"),
        clip(v.get("message").and_then(Value::as_str).unwrap_or(""), 300),
        if count > 1 {
            format!(" (x{count})")
        } else {
            String::new()
        }
    )
}

/// Removes noise (managedFields, last-applied annotations, uids) from an object for `describe`.
fn prune(v: &Value) -> Value {
    let mut v = v.clone();
    let modified = last_modified(&v);
    if let Some(meta) = v.get_mut("metadata").and_then(Value::as_object_mut) {
        for k in ["managedFields", "uid", "resourceVersion", "selfLink", "generation"] {
            meta.remove(k);
        }
        if let Some(ann) = meta.get_mut("annotations").and_then(Value::as_object_mut) {
            ann.remove("kubectl.kubernetes.io/last-applied-configuration");
        }
        if let Some(m) = modified {
            meta.insert("lastModified(derived)".into(), Value::String(fmt_ts(&m)));
        }
    }
    v
}

#[async_trait]
impl EvidenceSource for KubernetesTools {
    fn name(&self) -> &str {
        "kubernetes"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let kind_desc = format!("Resource kind, one of: {}", SUPPORTED_KINDS.join(", "));
        vec![
            ToolSpec {
                name: "k8s_list".into(),
                description: "List Kubernetes objects of a kind with a one-line status summary each (pods show restarts and last termination reason; deployments show revision and images).".into(),
                input_schema: object_schema(Default::default(), json!({
                    "kind": {"type": "string", "description": kind_desc},
                    "namespace": {"type": "string", "description": "Namespace; omit for all namespaces."}
                }), &["kind"]),
            },
            ToolSpec {
                name: "k8s_describe".into(),
                description: "Full (pruned) JSON of one Kubernetes object plus the events that reference it. Use after k8s_list to inspect spec, status, annotations and container states.".into(),
                input_schema: object_schema(Default::default(), json!({
                    "kind": {"type": "string", "description": kind_desc},
                    "name": {"type": "string"},
                    "namespace": {"type": "string"}
                }), &["kind", "name"]),
            },
            ToolSpec {
                name: "k8s_events".into(),
                description: "Kubernetes events, newest last. Filter by namespace, involved object name (substring) and warnings only.".into(),
                input_schema: object_schema(Default::default(), json!({
                    "namespace": {"type": "string"},
                    "object": {"type": "string", "description": "Substring of the involved object's name."},
                    "warnings_only": {"type": "boolean"},
                    "limit": {"type": "integer", "description": "Max events (default 40)."}
                }), &[]),
            },
            ToolSpec {
                name: "k8s_pod_logs".into(),
                description: "Container logs of a pod. `pod` may be a name prefix (e.g. a Deployment name) to get logs from all its pods; lines are prefixed with their source pod/container.".into(),
                input_schema: object_schema(time_range_props(), json!({
                    "namespace": {"type": "string"},
                    "pod": {"type": "string", "description": "Pod name or name prefix."},
                    "container": {"type": "string"},
                    "previous": {"type": "boolean", "description": "Logs of the previous (terminated) container instance."},
                    "grep": {"type": "string", "description": "Case-insensitive regex to keep only matching lines."},
                    "tail": {"type": "integer", "description": "Max lines (default 60)."}
                }), &["namespace", "pod"]),
            },
            ToolSpec {
                name: "k8s_rollout_history".into(),
                description: "Rollout history of a Deployment: every ReplicaSet revision with its creation time, images, replica count and change-cause, plus scaling events.".into(),
                input_schema: object_schema(Default::default(), json!({
                    "namespace": {"type": "string"},
                    "deployment": {"type": "string"}
                }), &["namespace", "deployment"]),
            },
        ]
    }

    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError> {
        let a = Args(args);
        match tool {
            "k8s_list" => {
                let kind = normalize_kind(a.req_str("kind")?)?;
                let ns = a.str("namespace");
                let mut items = self.backend.list(kind, ns).await?;
                if kind == "Event" {
                    items.sort_by_key(event_time);
                }
                if items.is_empty() {
                    return Ok(format!(
                        "No {kind} objects found{}.",
                        ns.map(|n| format!(" in namespace {n}")).unwrap_or_default()
                    ));
                }
                let mut out = format!("{} {kind} object(s):\n", items.len());
                for item in items.iter().take(80) {
                    let _ = writeln!(out, "- {}", summarize(item));
                }
                Ok(out)
            }
            "k8s_describe" => {
                let kind = normalize_kind(a.req_str("kind")?)?;
                let name = a.req_str("name")?;
                let ns = a.str("namespace");
                let items = self.backend.list(kind, ns).await?;
                let obj = items.iter().find(|o| obj_name(o) == name).ok_or_else(|| {
                    EvidenceError::InvalidArgs(format!(
                        "{kind} '{name}' not found; use k8s_list to see available objects"
                    ))
                })?;
                let events = self.backend.list("Event", obj_ns(obj)).await?;
                let mut related: Vec<&Value> = events
                    .iter()
                    .filter(|e| s(e, "/involvedObject/name") == Some(name))
                    .collect();
                related.sort_by_key(|e| event_time(e));
                let mut out = format!(
                    "{}\n\n{}\n",
                    summarize(obj),
                    serde_json::to_string_pretty(&prune(obj)).unwrap_or_default()
                );
                if !related.is_empty() {
                    out.push_str("\nEvents:\n");
                    for e in related {
                        let _ = writeln!(out, "- {}", format_event(e));
                    }
                }
                Ok(out)
            }
            "k8s_events" => {
                let ns = a.str("namespace");
                let object = a.str("object");
                let warnings = a.bool("warnings_only");
                let limit = a.usize("limit", 40, 200);
                let mut events: Vec<Value> = self
                    .backend
                    .list("Event", ns)
                    .await?
                    .into_iter()
                    .filter(|e| object.is_none_or(|o| s(e, "/involvedObject/name").is_some_and(|n| n.contains(o))))
                    .filter(|e| !warnings || e.get("type").and_then(Value::as_str) == Some("Warning"))
                    .collect();
                events.sort_by_key(event_time);
                if events.is_empty() {
                    return Ok("No matching events.".into());
                }
                let skipped = events.len().saturating_sub(limit);
                let mut out = format!(
                    "{} event(s){}:\n",
                    events.len(),
                    if skipped > 0 {
                        format!(", showing newest {limit}")
                    } else {
                        String::new()
                    }
                );
                for e in events.iter().skip(skipped) {
                    let _ = writeln!(out, "- {}", format_event(e));
                }
                Ok(out)
            }
            "k8s_pod_logs" => {
                let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
                let q = PodLogQuery {
                    namespace: a.req_str("namespace")?.to_string(),
                    pod: a.req_str("pod")?.to_string(),
                    container: a.str("container").map(str::to_string),
                    previous: a.bool("previous"),
                    tail: a.usize("tail", 60, 500),
                    start,
                    end,
                };
                let mut lines = self.backend.pod_logs(&q).await?;
                if let Some(pattern) = a.str("grep") {
                    let re = regex::RegexBuilder::new(pattern)
                        .case_insensitive(true)
                        .build()
                        .map_err(|e| EvidenceError::InvalidArgs(format!("invalid grep regex: {e}")))?;
                    lines.retain(|l| re.is_match(&l.message));
                }
                if lines.is_empty() {
                    return Ok(format!(
                        "No log lines for {}/{}* in the requested range.",
                        q.namespace, q.pod
                    ));
                }
                let mut out = format!("{} line(s):\n", lines.len());
                for l in &lines {
                    let _ = writeln!(
                        out,
                        "{} [{}] {} {}",
                        ts_or_q(l.ts),
                        l.source,
                        l.level.as_deref().unwrap_or("-"),
                        clip(&l.message, 400)
                    );
                }
                Ok(out)
            }
            "k8s_rollout_history" => {
                let ns = a.req_str("namespace")?;
                let deployment = a.req_str("deployment")?;
                Ok(rollout_history(self.backend.as_ref(), ns, deployment).await?)
            }
            other => Err(EvidenceError::UnknownTool(other.to_string())),
        }
    }
}

/// ReplicaSets owned by a Deployment, newest revision first.
pub(crate) fn owned_replicasets<'a>(rs: &'a [Value], deployment: &str) -> Vec<&'a Value> {
    let mut owned: Vec<&Value> = rs
        .iter()
        .filter(|r| {
            let owner = r
                .pointer("/metadata/ownerReferences")
                .and_then(Value::as_array)
                .is_some_and(|os| {
                    os.iter()
                        .any(|o| o.get("name").and_then(Value::as_str) == Some(deployment))
                });
            owner
                || obj_name(r)
                    .strip_prefix(deployment)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
        .collect();
    owned.sort_by_key(|r| std::cmp::Reverse(revision(r).unwrap_or(0)));
    owned
}

async fn rollout_history(backend: &dyn KubeBackend, ns: &str, deployment: &str) -> Result<String, EvidenceError> {
    let deployments = backend.list("Deployment", Some(ns)).await?;
    let dep = deployments.iter().find(|d| obj_name(d) == deployment);
    let rs = backend.list("ReplicaSet", Some(ns)).await?;
    let owned = owned_replicasets(&rs, deployment);
    let mut out = String::new();
    match dep {
        Some(d) => {
            let _ = writeln!(out, "{}", summarize(d));
        }
        None => {
            let _ = writeln!(
                out,
                "deployment/{deployment} not found in {ns} (showing ReplicaSets by name prefix)"
            );
        }
    }
    if owned.is_empty() {
        out.push_str("No ReplicaSets found.\n");
    } else {
        out.push_str("Revisions (newest first):\n");
        for r in owned {
            let _ = writeln!(
                out,
                "- revision {} created {} replicaset/{} replicas={}/{} images=[{}] change-cause=\"{}\"",
                revision(r).map_or_else(|| "?".into(), |x| x.to_string()),
                s(r, "/metadata/creationTimestamp").unwrap_or("?"),
                obj_name(r),
                r.pointer("/status/readyReplicas").and_then(Value::as_i64).unwrap_or(0),
                r.pointer("/spec/replicas").and_then(Value::as_i64).unwrap_or(0),
                container_images(r.pointer("/spec/template/spec")),
                s(r, "/metadata/annotations/kubernetes.io~1change-cause").unwrap_or("")
            );
        }
    }
    let events = backend.list("Event", Some(ns)).await?;
    let mut scaling: Vec<&Value> = events
        .iter()
        .filter(|e| s(e, "/involvedObject/name") == Some(deployment))
        .collect();
    scaling.sort_by_key(|e| event_time(e));
    if !scaling.is_empty() {
        out.push_str("Deployment events:\n");
        for e in scaling {
            let _ = writeln!(out, "- {}", format_event(e));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_pod_with_termination() {
        let pod = json!({"kind": "Pod", "metadata": {"name": "api-1", "namespace": "shop"},
            "spec": {"nodeName": "n1", "containers": [{"name": "app", "image": "123456789012.dkr.ecr.eu-west-1.amazonaws.com/api:1.2"}]},
            "status": {"phase": "Running", "containerStatuses": [{"name": "app", "ready": false, "restartCount": 6,
                "state": {"waiting": {"reason": "CrashLoopBackOff"}},
                "lastState": {"terminated": {"exitCode": 137, "reason": "OOMKilled", "finishedAt": "2026-12-01T10:41:53Z"}}}]}});
        let line = summarize(&pod);
        assert!(line.contains("restarts=6"), "{line}");
        assert!(line.contains("OOMKilled exit=137"), "{line}");
        assert!(line.contains("app=api:1.2"), "{line}");
    }

    #[test]
    fn kind_aliases_and_secret_refusal() {
        assert_eq!(normalize_kind("deploy").unwrap(), "Deployment");
        assert_eq!(normalize_kind("Pods").unwrap(), "Pod");
        assert_eq!(normalize_kind("hpa").unwrap(), "HorizontalPodAutoscaler");
        assert!(matches!(normalize_kind("secret"), Err(EvidenceError::Unsupported(_))));
    }

    #[test]
    fn last_modified_uses_managed_fields() {
        let cm = json!({"kind": "ConfigMap", "metadata": {"name": "flags", "creationTimestamp": "2026-11-01T00:00:00Z",
            "managedFields": [{"manager": "kubectl-edit", "time": "2026-12-01T10:01:30Z"}]}});
        assert_eq!(fmt_ts(&last_modified(&cm).unwrap()), "2026-12-01T10:01:30Z");
    }
}
