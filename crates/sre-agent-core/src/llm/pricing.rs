//! Token pricing and cost estimation.

use serde::{Deserialize, Serialize};

use super::Usage;

/// USD prices per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelPricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    /// Defaults to 10% of the input price when not given.
    #[serde(default)]
    pub cache_read_per_mtok: Option<f64>,
    /// Defaults to 125% of the input price when not given.
    #[serde(default)]
    pub cache_write_per_mtok: Option<f64>,
}

impl ModelPricing {
    pub const fn new(input_per_mtok: f64, output_per_mtok: f64) -> Self {
        Self {
            input_per_mtok,
            output_per_mtok,
            cache_read_per_mtok: None,
            cache_write_per_mtok: None,
        }
    }

    /// Best-effort list prices (Anthropic first-party, USD/MTok, late 2026) matched on the model
    /// family in the id, so `global.anthropic.claude-sonnet-5-5` and `claude-sonnet-5-5` resolve
    /// alike. Amazon Bedrock prices can differ by region and contract: override them in the
    /// config file (`[llm.pricing]`) for accurate numbers.
    pub fn for_model(model_id: &str) -> Option<Self> {
        const TABLE: &[(&str, ModelPricing)] = &[
            ("fable-5-2", ModelPricing::new(8.0, 40.0)),
            ("fable-5", ModelPricing::new(10.0, 50.0)),
            ("opus-5-5", ModelPricing::new(4.0, 20.0)),
            ("opus-5", ModelPricing::new(5.0, 25.0)),
            ("opus-4", ModelPricing::new(5.0, 25.0)),
            ("sonnet-5", ModelPricing::new(2.0, 10.0)),
            ("sonnet-4", ModelPricing::new(3.0, 15.0)),
            ("haiku-5-5", ModelPricing::new(0.10, 0.50)),
            ("haiku-4-5", ModelPricing::new(1.0, 5.0)),
        ];
        let id = model_id.to_ascii_lowercase();
        TABLE.iter().find(|(needle, _)| id.contains(needle)).map(|(_, p)| *p)
    }

    pub fn cost(&self, usage: &Usage) -> CostEstimate {
        let per = |tokens: u64, price: f64| tokens as f64 * price / 1_000_000.0;
        let usd = per(usage.input_tokens, self.input_per_mtok)
            + per(usage.output_tokens, self.output_per_mtok)
            + per(
                usage.cache_read_tokens,
                self.cache_read_per_mtok.unwrap_or(self.input_per_mtok * 0.1),
            )
            + per(
                usage.cache_write_tokens,
                self.cache_write_per_mtok.unwrap_or(self.input_per_mtok * 1.25),
            );
        CostEstimate { usd }
    }
}

/// Estimated spend in USD.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CostEstimate {
    pub usd: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_bedrock_profile_ids() {
        let p = ModelPricing::for_model("global.anthropic.claude-sonnet-5-5").unwrap();
        assert_eq!(p.input_per_mtok, 2.0);
        let p = ModelPricing::for_model("us.anthropic.claude-opus-5-5").unwrap();
        assert_eq!(p.output_per_mtok, 20.0);
        assert!(ModelPricing::for_model("mistral.large").is_none());
    }

    #[test]
    fn computes_cost() {
        let p = ModelPricing::new(3.0, 15.0);
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            ..Usage::default()
        };
        assert!((p.cost(&usage).usd - 4.5).abs() < 1e-9);
    }
}
