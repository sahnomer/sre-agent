//! Deploy / change history: one chronological view of everything that *changed* — workload
//! rollouts (ReplicaSet revisions), ConfigMap edits and deployment-like AWS API calls
//! (ECR pushes, ECS/CodeDeploy deployments, CloudFormation, EKS upgrades).
//!
//! This is deliberately the first place an agent looks *and* the place most red herrings live:
//! a change shortly before an incident is a hypothesis, not a conclusion.

use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::backend::{AuditBackend, AuditQuery, KubeBackend};
use super::cloudtrail::{compact_params, event_time as trail_time, principal};
use super::kubernetes::{last_modified, obj_name, owned_replicasets, revision, s};
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema, time_range_props};
use crate::llm::ToolSpec;
use crate::text::clip;
use crate::time::{fmt_ts, value_ts, within};

const DEPLOY_EVENTS: &[&str] = &[
    "PutImage",
    "UpdateService",
    "CreateDeployment",
    "UpdateFunctionCode",
    "UpdateFunctionConfiguration",
    "PublishVersion",
    "UpdateAlias",
    "UpdateStack",
    "ExecuteChangeSet",
    "UpdateNodegroupVersion",
    "UpdateNodegroupConfig",
    "UpdateClusterVersion",
    "UpdateAddon",
    "StartPipelineExecution",
];

pub struct DeployHistoryTools {
    kube: Option<Arc<dyn KubeBackend>>,
    audit: Option<Arc<dyn AuditBackend>>,
}

impl DeployHistoryTools {
    pub fn new(kube: Option<Arc<dyn KubeBackend>>, audit: Option<Arc<dyn AuditBackend>>) -> Self {
        Self { kube, audit }
    }
}

struct Change {
    at: Option<DateTime<Utc>>,
    line: String,
}

#[async_trait]
impl EvidenceSource for DeployHistoryTools {
    fn name(&self) -> &str {
        "deploys"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "deploy_history".into(),
            description: "Unified change history, newest first: Kubernetes rollouts (ReplicaSet revisions with images and change-cause), ConfigMap edits, and deployment-like AWS API calls (ECR PutImage, ECS UpdateService, CodeDeploy, Lambda, CloudFormation, EKS upgrades). A change is a hypothesis, not proof.".into(),
            input_schema: object_schema(time_range_props(), json!({
                "namespace": {"type": "string", "description": "Kubernetes namespace; omit for all."},
                "service": {"type": "string", "description": "Substring of workload/repository name to focus on."}
            }), &[]),
        }]
    }

    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError> {
        if tool != "deploy_history" {
            return Err(EvidenceError::UnknownTool(tool.to_string()));
        }
        let a = Args(args);
        let ns = a.str("namespace");
        let service = a.str("service");
        let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
        let wanted = |name: &str| service.is_none_or(|svc| name.contains(svc));
        let mut changes: Vec<Change> = Vec::new();

        if let Some(kube) = &self.kube {
            let deployments = kube.list("Deployment", ns).await?;
            let replicasets = kube.list("ReplicaSet", ns).await?;
            for d in deployments.iter().filter(|d| wanted(obj_name(d))) {
                let current = revision(d);
                for r in owned_replicasets(&replicasets, obj_name(d)) {
                    let at = s(r, "/metadata/creationTimestamp").and_then(|t| value_ts(&Value::String(t.into())));
                    let images: Vec<String> = r
                        .pointer("/spec/template/spec/containers")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c.get("image").and_then(Value::as_str))
                        .map(|i| i.rsplit('/').next().unwrap_or(i).to_string())
                        .collect();
                    let rev = revision(r);
                    changes.push(Change {
                        at,
                        line: format!(
                            "rollout deployment/{} ns={} revision {}{} images=[{}] change-cause=\"{}\"",
                            obj_name(d),
                            s(d, "/metadata/namespace").unwrap_or("?"),
                            rev.map_or_else(|| "?".into(), |x| x.to_string()),
                            if rev.is_some() && rev == current {
                                " (current)"
                            } else {
                                ""
                            },
                            images.join(","),
                            clip(
                                s(r, "/metadata/annotations/kubernetes.io~1change-cause").unwrap_or(""),
                                160
                            )
                        ),
                    });
                }
            }
            for cm in kube.list("ConfigMap", ns).await?.iter().filter(|c| wanted(obj_name(c))) {
                let managers: Vec<&str> = cm
                    .pointer("/metadata/managedFields")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m.get("manager").and_then(Value::as_str))
                    .collect();
                changes.push(Change {
                    at: last_modified(cm),
                    line: format!(
                        "config configmap/{} ns={} modified (managers: {})",
                        obj_name(cm),
                        s(cm, "/metadata/namespace").unwrap_or("?"),
                        if managers.is_empty() {
                            "?".to_string()
                        } else {
                            managers.join(",")
                        }
                    ),
                });
            }
        }

        if let Some(audit) = &self.audit {
            let q = AuditQuery {
                start,
                end,
                limit: 500,
                ..AuditQuery::default()
            };
            for r in audit.lookup(&q).await? {
                let name = r.get("eventName").and_then(Value::as_str).unwrap_or("");
                if !DEPLOY_EVENTS.contains(&name) {
                    continue;
                }
                let params = r
                    .get("requestParameters")
                    .map(|p| compact_params(p).to_string())
                    .unwrap_or_default();
                if !wanted(&params) && service.is_some() {
                    continue;
                }
                changes.push(Change {
                    at: trail_time(&r),
                    line: format!(
                        "aws {}:{} by {} params={}",
                        r.get("eventSource")
                            .and_then(Value::as_str)
                            .unwrap_or("?")
                            .trim_end_matches(".amazonaws.com"),
                        name,
                        principal(&r),
                        clip(&params, 240)
                    ),
                });
            }
        }

        changes.retain(|c| within(c.at, start, end));
        changes.sort_by_key(|c| std::cmp::Reverse(c.at));
        if changes.is_empty() {
            return Ok("No changes found in the requested range.".into());
        }
        let mut out = format!(
            "{} change(s), newest first (alert time {}):\n",
            changes.len(),
            fmt_ts(&ctx.window.anchor)
        );
        for c in changes.iter().take(40) {
            let rel = c.at.map(|t| {
                let mins = (ctx.window.anchor - t).num_minutes();
                if mins >= 0 {
                    format!("{mins}m before alert")
                } else {
                    format!("{}m after alert", -mins)
                }
            });
            let _ = writeln!(
                out,
                "- {} ({}) {}",
                c.at.map_or_else(|| "?".into(), |t| fmt_ts(&t)),
                rel.unwrap_or_else(|| "?".into()),
                c.line
            );
        }
        Ok(out)
    }
}
