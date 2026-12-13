//! MCP server mode: exposes the evidence tools over stdio so Claude Code (or any MCP client)
//! can investigate with them directly.
//!
//! ```json
//! { "mcpServers": { "sre-agent": { "command": "sre-agent", "args": ["mcp", "--fixture", "<dir>"] } } }
//! ```

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::Value;
use sre_agent_core::evidence::{ToolContext, Toolbox};

/// MCP server over a [`Toolbox`].
#[derive(Clone)]
pub struct EvidenceServer {
    toolbox: Arc<Toolbox>,
    ctx: ToolContext,
}

impl EvidenceServer {
    pub fn new(toolbox: Toolbox, ctx: ToolContext) -> Self {
        Self {
            toolbox: Arc::new(toolbox),
            ctx,
        }
    }

    /// The tools as MCP tool definitions.
    pub fn mcp_tools(&self) -> Vec<Tool> {
        self.toolbox
            .specs()
            .into_iter()
            .map(|t| {
                let schema = match t.input_schema {
                    Value::Object(m) => m,
                    _ => serde_json::Map::new(),
                };
                Tool::new(t.name, t.description, Arc::new(schema))
            })
            .collect()
    }

    /// Runs one tool call (used by the handler and by tests).
    pub async fn run_tool(&self, name: &str, args: Value) -> CallToolResult {
        let out = self.toolbox.call(name, &args, &self.ctx).await;
        let content = vec![ContentBlock::text(out.content)];
        if out.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }
    }

    /// Serves on stdin/stdout until the client disconnects.
    pub async fn serve_stdio(self) -> anyhow::Result<()> {
        let running = self.serve(rmcp::transport::stdio()).await?;
        running.waiting().await?;
        Ok(())
    }
}

impl ServerHandler for EvidenceServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("sre-agent", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Read-only incident evidence tools for AWS/EKS: Kubernetes objects/events/logs/rollouts, \
                 Prometheus and CloudWatch metrics, log search with pattern grouping, CloudTrail change \
                 history and a unified deploy history. Form hypotheses, test them against this evidence, \
                 and treat recent changes as suspects, not proof.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.mcp_tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| Value::Object(Default::default()));
        Ok(self.run_tool(&request.name, args).await.into())
    }
}
