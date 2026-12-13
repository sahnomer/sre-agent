//! Read-only AWS `Describe*` snapshots keyed as `service:Operation` (target health, security
//! groups, table settings, certificates …).

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::backend::AwsDescribeBackend;
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema};
use crate::llm::ToolSpec;

pub struct AwsDescribeTools {
    backend: Arc<dyn AwsDescribeBackend>,
}

impl AwsDescribeTools {
    pub fn new(backend: Arc<dyn AwsDescribeBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl EvidenceSource for AwsDescribeTools {
    fn name(&self) -> &str {
        "aws"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let ops = self.backend.operations();
        vec![ToolSpec {
            name: "aws_describe".into(),
            description: format!(
                "Current state of AWS resources from read-only Describe APIs. Available operations: {}.",
                if ops.is_empty() {
                    "none".to_string()
                } else {
                    ops.join(", ")
                }
            ),
            input_schema: object_schema(
                Default::default(),
                json!({
                    "operation": {"type": "string", "description": "service:Operation, e.g. elbv2:DescribeTargetHealth"},
                    "filter": {"type": "string", "description": "Optional substring; only JSON lines containing it (plus context) are returned."}
                }),
                &["operation"],
            ),
        }]
    }

    async fn call(&self, tool: &str, args: &Value, _ctx: &ToolContext) -> Result<String, EvidenceError> {
        if tool != "aws_describe" {
            return Err(EvidenceError::UnknownTool(tool.to_string()));
        }
        let a = Args(args);
        let op = a.req_str("operation")?;
        let Some(v) = self.backend.describe(op).await? else {
            return Err(EvidenceError::InvalidArgs(format!(
                "operation '{op}' not available; available: {}",
                self.backend.operations().join(", ")
            )));
        };
        let pretty = serde_json::to_string_pretty(&v).unwrap_or_default();
        Ok(match a.str("filter") {
            None => format!("{op}:\n{pretty}"),
            Some(f) => {
                let lines: Vec<&str> = pretty.lines().collect();
                let needle = f.to_lowercase();
                let mut keep = vec![false; lines.len()];
                for (i, l) in lines.iter().enumerate() {
                    if l.to_lowercase().contains(&needle) {
                        for k in keep.iter_mut().take((i + 4).min(lines.len())).skip(i.saturating_sub(4)) {
                            *k = true;
                        }
                    }
                }
                let picked: Vec<&str> = lines.iter().zip(keep).filter(|(_, k)| *k).map(|(l, _)| *l).collect();
                format!("{op} (lines around '{f}'):\n{}", picked.join("\n"))
            }
        })
    }
}
