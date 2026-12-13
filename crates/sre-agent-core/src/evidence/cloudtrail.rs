//! CloudTrail evidence: "who changed what, when". Write (non-read-only) management events by
//! default, newest first, with the principal, source and a compact view of request parameters.

use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::backend::{AuditBackend, AuditQuery};
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema, time_range_props};
use crate::llm::ToolSpec;
use crate::text::clip;
use crate::time::{fmt_ts, value_ts, within};

pub struct CloudTrailTools {
    backend: Arc<dyn AuditBackend>,
}

impl CloudTrailTools {
    pub fn new(backend: Arc<dyn AuditBackend>) -> Self {
        Self { backend }
    }
}

pub fn event_time(r: &Value) -> Option<DateTime<Utc>> {
    r.get("eventTime").and_then(value_ts)
}

fn str_at<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

/// Human-readable principal of a CloudTrail record.
pub fn principal(r: &Value) -> String {
    let id = r.get("userIdentity").cloned().unwrap_or(Value::Null);
    match str_at(&id, "/type") {
        Some("AssumedRole") => {
            let role = str_at(&id, "/sessionContext/sessionIssuer/userName").unwrap_or("?");
            let session = str_at(&id, "/arn").and_then(|a| a.rsplit('/').next()).unwrap_or("?");
            format!("role/{role} (session {session})")
        }
        Some("IAMUser") => format!("user/{}", str_at(&id, "/userName").unwrap_or("?")),
        Some("Root") => "root".into(),
        Some("AWSService") => format!("service {}", str_at(&id, "/invokedBy").unwrap_or("?")),
        _ => str_at(&id, "/arn")
            .or_else(|| str_at(&id, "/principalId"))
            .unwrap_or("?")
            .to_string(),
    }
}

fn is_read_only(r: &Value) -> bool {
    match r.get("readOnly") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => {
            let name = r.get("eventName").and_then(Value::as_str).unwrap_or("");
            ["Get", "Describe", "List", "Lookup", "Head"]
                .iter()
                .any(|p| name.starts_with(p))
        }
    }
}

/// Client-side evaluation of an [`AuditQuery`] against a CloudTrail record.
pub fn audit_matches(r: &Value, q: &AuditQuery) -> bool {
    let ci_contains = |hay: &str, needle: &str| hay.to_lowercase().contains(&needle.to_lowercase());
    (q.include_read_only || !is_read_only(r))
        && q.event_name.as_deref().is_none_or(|n| {
            r.get("eventName")
                .and_then(Value::as_str)
                .is_some_and(|e| e.eq_ignore_ascii_case(n))
        })
        && q.event_source.as_deref().is_none_or(|s| {
            r.get("eventSource")
                .and_then(Value::as_str)
                .is_some_and(|e| ci_contains(e, s))
        })
        && q.username
            .as_deref()
            .is_none_or(|u| ci_contains(&r.get("userIdentity").map(Value::to_string).unwrap_or_default(), u))
        && q.resource.as_deref().is_none_or(|res| {
            let hay = format!(
                "{} {} {}",
                r.get("requestParameters").map(Value::to_string).unwrap_or_default(),
                r.get("resources").map(Value::to_string).unwrap_or_default(),
                r.get("responseElements").map(Value::to_string).unwrap_or_default()
            );
            ci_contains(&hay, res)
        })
        && within(event_time(r), q.start, q.end)
}

/// Request parameters with bulky values (image manifests, policy documents) elided.
pub fn compact_params(v: &Value) -> Value {
    match v {
        Value::String(s) if s.len() > 160 => Value::String(format!("<{} chars elided>", s.len())),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), compact_params(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(compact_params).collect()),
        other => other.clone(),
    }
}

/// One record rendered on two lines.
pub fn summarize_record(r: &Value) -> String {
    let mut line = format!(
        "{} {}:{} by {} from {}",
        event_time(r).map_or_else(|| "?".into(), |t| fmt_ts(&t)),
        r.get("eventSource")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .trim_end_matches(".amazonaws.com"),
        r.get("eventName").and_then(Value::as_str).unwrap_or("?"),
        principal(r),
        r.get("sourceIPAddress").and_then(Value::as_str).unwrap_or("?")
    );
    if let Some(agent) = r.get("userAgent").and_then(Value::as_str) {
        let _ = write!(line, " agent=\"{}\"", clip(agent, 60));
    }
    if let Some(code) = r.get("errorCode").and_then(Value::as_str) {
        let _ = write!(
            line,
            " ERROR={code} ({})",
            clip(r.get("errorMessage").and_then(Value::as_str).unwrap_or(""), 120)
        );
    }
    if let Some(params) = r.get("requestParameters").filter(|p| !p.is_null()) {
        let _ = write!(line, "\n    params: {}", clip(&compact_params(params).to_string(), 500));
    }
    if let Some(id) = r.get("eventID").and_then(Value::as_str) {
        let _ = write!(line, "\n    eventID: {id}");
    }
    line
}

#[async_trait]
impl EvidenceSource for CloudTrailTools {
    fn name(&self) -> &str {
        "cloudtrail"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "cloudtrail_lookup_events".into(),
            description: "CloudTrail management events — who changed what in AWS and when (security groups, load balancers, IAM, DynamoDB, ACM, EKS…). Write events only unless include_read_only is set. Newest first.".into(),
            input_schema: object_schema(time_range_props(), json!({
                "event_name": {"type": "string", "description": "Exact API name, e.g. RevokeSecurityGroupIngress, UpdateTable, ModifyListener."},
                "event_source": {"type": "string", "description": "Service, e.g. ec2.amazonaws.com or just 'ec2'."},
                "username": {"type": "string", "description": "Substring of the principal (role, user, session)."},
                "resource": {"type": "string", "description": "Substring of a resource id/name in the request, e.g. sg-0123 or a table name."},
                "include_read_only": {"type": "boolean"},
                "limit": {"type": "integer", "description": "Default 25."}
            }), &[]),
        }]
    }

    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError> {
        if tool != "cloudtrail_lookup_events" {
            return Err(EvidenceError::UnknownTool(tool.to_string()));
        }
        let a = Args(args);
        let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
        let q = AuditQuery {
            event_name: a.str("event_name").map(str::to_string),
            event_source: a.str("event_source").map(str::to_string),
            username: a.str("username").map(str::to_string),
            resource: a.str("resource").map(str::to_string),
            include_read_only: a.bool("include_read_only"),
            start,
            end,
            limit: a.usize("limit", 25, 200),
        };
        let mut records = self.backend.lookup(&q).await?;
        records.sort_by_key(|r| std::cmp::Reverse(event_time(r)));
        if records.is_empty() {
            return Ok("No matching CloudTrail events.".into());
        }
        let total = records.len();
        let mut out = format!(
            "{total} event(s){}{}:\n",
            if q.include_read_only {
                ""
            } else {
                " (write events only)"
            },
            if total > q.limit {
                format!(", newest {}", q.limit)
            } else {
                String::new()
            }
        );
        for r in records.iter().take(q.limit) {
            let _ = writeln!(out, "- {}", summarize_record(r));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revoke() -> Value {
        json!({"eventVersion": "1.09", "eventTime": "2026-12-01T10:03:12Z", "eventSource": "ec2.amazonaws.com",
            "eventName": "RevokeSecurityGroupIngress", "awsRegion": "eu-west-1", "sourceIPAddress": "203.0.113.10",
            "userAgent": "APN/1.0 HashiCorp/1.0 Terraform/1.9.8", "readOnly": false,
            "userIdentity": {"type": "AssumedRole", "arn": "arn:aws:sts::123456789012:assumed-role/terraform-ci/run-42",
                "sessionContext": {"sessionIssuer": {"type": "Role", "userName": "terraform-ci"}}},
            "requestParameters": {"groupId": "sg-0f9e8d7c6b5a40321", "ipPermissions": {"items": [{"ipProtocol": "tcp", "fromPort": 8080, "toPort": 8080}]}},
            "eventID": "e1"})
    }

    #[test]
    fn matches_filters() {
        let r = revoke();
        assert!(audit_matches(
            &r,
            &AuditQuery {
                resource: Some("sg-0f9e8d7c".into()),
                ..Default::default()
            }
        ));
        assert!(audit_matches(
            &r,
            &AuditQuery {
                event_source: Some("ec2".into()),
                username: Some("terraform".into()),
                ..Default::default()
            }
        ));
        assert!(!audit_matches(
            &r,
            &AuditQuery {
                event_name: Some("AuthorizeSecurityGroupIngress".into()),
                ..Default::default()
            }
        ));
        let mut ro = r.clone();
        ro["readOnly"] = json!(true);
        assert!(!audit_matches(&ro, &AuditQuery::default()));
    }

    #[test]
    fn summarizes_principal_and_params() {
        let line = summarize_record(&revoke());
        assert!(
            line.contains("ec2:RevokeSecurityGroupIngress by role/terraform-ci (session run-42)"),
            "{line}"
        );
        assert!(line.contains("\"fromPort\":8080"), "{line}");
    }
}
