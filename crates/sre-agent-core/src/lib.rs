//! # sre-agent-core
//!
//! The provider-agnostic heart of `sre-agent`, an AI incident investigator for AWS/EKS.
//!
//! * [`llm`] — the [`llm::LlmClient`] abstraction (tool-use chat), token/cost accounting and a
//!   deterministic [`llm::ScriptedLlm`] for tests.
//! * [`evidence`] — the [`evidence::EvidenceSource`] trait, the evidence tools exposed to the model
//!   (Kubernetes, metrics, logs, CloudTrail, deploy history) and offline fixture backends.
//! * [`agent`] — the hypothesis-driven tool-use loop with step/token budgets that ends in a
//!   structured, evidence-cited [`report::RootCauseReport`].

pub mod agent;
pub mod alert;
pub mod config;
pub mod evidence;
pub mod llm;
pub mod prompt;
pub mod report;
pub mod text;
pub mod time;

pub use agent::{AgentConfig, Budget, Investigation, Investigator, StopReason};
pub use alert::Alert;
pub use evidence::{EvidenceSource, Toolbox};
pub use llm::{LlmClient, ScriptedLlm};
pub use report::RootCauseReport;
