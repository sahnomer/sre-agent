//! # sre-agent-live
//!
//! Live implementations of the `sre-agent-core` traits:
//!
//! * [`bedrock::BedrockClient`] — `LlmClient` over the Amazon Bedrock Converse API.
//! * [`kube::LiveKube`] — Kubernetes via kube-rs.
//! * [`http::PrometheusHttp`] / [`http::LokiHttp`] — Prometheus and Loki HTTP APIs.
//! * [`aws::CloudWatchMetrics`], [`aws::CloudWatchLogsInsights`], [`aws::CloudTrailLive`].
//!
//! [`live_toolbox`] assembles a toolbox from configuration; only configured sources are exposed.

pub mod aws;
pub mod bedrock;
pub mod http;
pub mod kube;

use std::sync::Arc;

use sre_agent_core::config::{Config, SourcesConfig};
use sre_agent_core::evidence::backend::{
    AuditBackend, CloudWatchMetricsBackend, KubeBackend, LogsBackend, PromBackend,
};
use sre_agent_core::evidence::{
    CloudTrailTools, DeployHistoryTools, EvidenceSource, KubernetesTools, LogsTools, MetricsTools, Toolbox,
};
use sre_agent_core::time::TimeWindow;

pub use bedrock::BedrockClient;

async fn sdk_config(region: Option<&str>, profile: Option<&str>) -> aws_config::SdkConfig {
    let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest());
    if let Some(r) = region {
        loader = loader.region(aws_config::Region::new(r.to_string()));
    }
    if let Some(p) = profile {
        loader = loader.profile_name(p);
    }
    loader.load().await
}

/// Builds a toolbox over the configured live sources. Constructing clients makes no API calls.
pub async fn live_toolbox(config: &Config, window: TimeWindow) -> anyhow::Result<Toolbox> {
    let SourcesConfig {
        kubernetes,
        prometheus,
        loki,
        cloudwatch_logs,
        cloudwatch_metrics,
        cloudtrail,
    } = &config.sources;
    let profile = config.llm.profile.as_deref();
    let mut sources: Vec<Arc<dyn EvidenceSource>> = Vec::new();

    let kube: Option<Arc<dyn KubeBackend>> = match kubernetes {
        Some(k) => Some(Arc::new(kube::LiveKube::connect(k.context.as_deref()).await?)),
        None => None,
    };
    let trail: Option<Arc<dyn AuditBackend>> = match cloudtrail {
        Some(c) => Some(Arc::new(aws::CloudTrailLive::new(
            &sdk_config(c.region.as_deref(), profile).await,
            window,
        ))),
        None => None,
    };
    if let Some(k) = &kube {
        sources.push(Arc::new(KubernetesTools::new(k.clone())));
    }
    let prom: Option<Arc<dyn PromBackend>> = prometheus
        .as_ref()
        .map(|p| Arc::new(http::PrometheusHttp::new(&p.url, p.bearer_token.clone(), window)) as Arc<dyn PromBackend>);
    let cw: Option<Arc<dyn CloudWatchMetricsBackend>> = match cloudwatch_metrics {
        Some(c) => Some(Arc::new(aws::CloudWatchMetrics::new(
            &sdk_config(c.region.as_deref(), profile).await,
            window,
        ))),
        None => None,
    };
    if prom.is_some() || cw.is_some() {
        sources.push(Arc::new(MetricsTools::new(prom, cw)));
    }
    let logs: Option<Arc<dyn LogsBackend>> = if let Some(l) = loki {
        Some(Arc::new(http::LokiHttp::new(
            &l.url,
            l.bearer_token.clone(),
            l.default_selector.clone(),
            window,
        )))
    } else if let Some(c) = cloudwatch_logs {
        Some(Arc::new(aws::CloudWatchLogsInsights::new(
            &sdk_config(c.region.as_deref(), profile).await,
            c.log_groups.clone(),
            window,
        )))
    } else {
        None
    };
    if let Some(l) = logs {
        sources.push(Arc::new(LogsTools::new(l)));
    }
    if let Some(t) = &trail {
        sources.push(Arc::new(CloudTrailTools::new(t.clone())));
    }
    if kube.is_some() || trail.is_some() {
        sources.push(Arc::new(DeployHistoryTools::new(kube, trail)));
    }
    anyhow::ensure!(
        !sources.is_empty(),
        "no evidence sources configured: add [sources.*] sections to the config file"
    );
    Ok(Toolbox::new(sources).with_max_output_chars(config.budget.max_tool_output_chars))
}
