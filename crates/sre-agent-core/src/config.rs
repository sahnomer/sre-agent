//! Configuration (TOML file + environment overrides).
//!
//! ```toml
//! [llm]
//! model_id = "global.anthropic.claude-opus-5-5"   # or env SRE_AGENT_MODEL_ID
//! region = "us-east-1"
//!
//! [budget]
//! max_steps = 16
//! max_total_tokens = 400000
//!
//! [sources.prometheus]
//! url = "http://prometheus.monitoring:9090"
//! ```

use serde::{Deserialize, Serialize};

use crate::agent::Budget;
use crate::llm::ModelPricing;

/// Default Bedrock model / inference profile id. Model availability differs per account and
/// region — list yours with `aws bedrock list-inference-profiles` and override via
/// `SRE_AGENT_MODEL_ID` or `[llm] model_id`.
pub const DEFAULT_MODEL_ID: &str = "global.anthropic.claude-opus-5-5";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub llm: LlmConfig,
    pub budget: BudgetConfig,
    pub sources: SourcesConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LlmConfig {
    pub model_id: String,
    /// AWS region for Bedrock; defaults to the SDK's region chain (AWS_REGION, profile…).
    pub region: Option<String>,
    /// Named AWS profile.
    pub profile: Option<String>,
    pub max_output_tokens: u32,
    /// Leave unset for Claude 4.6+ models, which reject explicit sampling parameters.
    pub temperature: Option<f32>,
    /// Price override in USD per million tokens (Bedrock prices vary by region/contract).
    pub pricing: Option<ModelPricing>,
    /// Passed verbatim as Converse `additionalModelRequestFields` (e.g. effort / thinking
    /// settings supported by the chosen model).
    pub additional_model_request_fields: Option<serde_json::Value>,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            model_id: DEFAULT_MODEL_ID.to_string(),
            region: None,
            profile: None,
            max_output_tokens: 16_000,
            temperature: None,
            pricing: None,
            additional_model_request_fields: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BudgetConfig {
    pub max_steps: usize,
    pub max_total_tokens: u64,
    pub max_tool_output_chars: usize,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        let b = Budget::default();
        Self {
            max_steps: b.max_steps,
            max_total_tokens: b.max_total_tokens,
            max_tool_output_chars: 6_000,
        }
    }
}

impl BudgetConfig {
    pub fn budget(&self) -> Budget {
        Budget {
            max_steps: self.max_steps,
            max_total_tokens: self.max_total_tokens,
        }
    }
}

/// Live evidence backends. Every section is optional; only configured sources are exposed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourcesConfig {
    pub kubernetes: Option<KubernetesConfig>,
    pub prometheus: Option<HttpSourceConfig>,
    pub loki: Option<LokiConfig>,
    pub cloudwatch_logs: Option<CloudWatchLogsConfig>,
    pub cloudwatch_metrics: Option<AwsSourceConfig>,
    pub cloudtrail: Option<AwsSourceConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KubernetesConfig {
    /// kubeconfig context; defaults to the current context / in-cluster config.
    pub context: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpSourceConfig {
    pub url: String,
    /// Optional bearer token (e.g. Amazon Managed Prometheus via a SigV4 proxy, Grafana Cloud).
    pub bearer_token: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LokiConfig {
    pub url: String,
    pub bearer_token: Option<String>,
    /// Stream selector used when the query does not narrow it, e.g. `{namespace="shop"}`.
    pub default_selector: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CloudWatchLogsConfig {
    pub log_groups: Vec<String>,
    pub region: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AwsSourceConfig {
    pub region: Option<String>,
}

impl Config {
    /// Parses TOML and applies environment overrides (`SRE_AGENT_MODEL_ID`, `SRE_AGENT_REGION`).
    pub fn from_toml(raw: &str) -> anyhow::Result<Self> {
        let mut cfg: Config = toml::from_str(raw)?;
        cfg.apply_env();
        Ok(cfg)
    }

    /// Loads a config file, or defaults (plus env overrides) when `path` is `None`.
    pub fn load(path: Option<&std::path::Path>) -> anyhow::Result<Self> {
        match path {
            Some(p) => {
                let raw = std::fs::read_to_string(p).map_err(|e| anyhow::anyhow!("reading {}: {e}", p.display()))?;
                Self::from_toml(&raw).map_err(|e| anyhow::anyhow!("parsing {}: {e}", p.display()))
            }
            None => {
                let mut cfg = Self::default();
                cfg.apply_env();
                Ok(cfg)
            }
        }
    }

    pub fn apply_env(&mut self) {
        if let Ok(id) = std::env::var("SRE_AGENT_MODEL_ID")
            && !id.trim().is_empty()
        {
            self.llm.model_id = id;
        }
        if let Ok(region) = std::env::var("SRE_AGENT_REGION")
            && !region.trim().is_empty()
        {
            self.llm.region = Some(region);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_example_config() {
        let raw = r#"
            [llm]
            model_id = "global.anthropic.claude-sonnet-5-5"
            region = "us-east-1"
            pricing = { input_per_mtok = 2.0, output_per_mtok = 10.0 }

            [budget]
            max_steps = 10

            [sources.prometheus]
            url = "http://prometheus:9090"

            [sources.cloudwatch_logs]
            log_groups = ["/aws/containerinsights/shop-prod/application"]
        "#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.llm.model_id, "global.anthropic.claude-sonnet-5-5");
        assert_eq!(cfg.budget.max_steps, 10);
        assert_eq!(cfg.budget.max_total_tokens, Budget::default().max_total_tokens);
        assert_eq!(cfg.sources.prometheus.unwrap().url, "http://prometheus:9090");
        assert!(cfg.sources.kubernetes.is_none());
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(toml::from_str::<Config>("[llm]\nmodel = \"x\"").is_err());
    }
}
