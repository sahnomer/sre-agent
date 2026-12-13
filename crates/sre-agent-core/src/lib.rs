//! # sre-agent-core
//!
//! The provider-agnostic heart of `sre-agent`, an AI incident investigator for AWS/EKS.
//!
//! * [`llm`] — the [`llm::LlmClient`] abstraction (tool-use chat), token/cost accounting and a
//!   deterministic [`llm::ScriptedLlm`] for tests.
//! * [`evidence`] — the [`evidence::EvidenceSource`] trait, the evidence tools exposed to the model
//!   (Kubernetes, metrics, logs, CloudTrail, deploy history) and offline fixture backends.
//! * [`report`] — the structured, evidence-cited [`report::RootCauseReport`].
//! * [`alert`] — Alertmanager and CloudWatch alarm payloads, normalised into one [`Alert`].

pub mod alert;
pub mod evidence;
pub mod llm;
pub mod report;
pub mod text;
pub mod time;

pub use alert::Alert;
pub use evidence::{EvidenceSource, Toolbox};
pub use llm::{LlmClient, ScriptedLlm};
pub use report::RootCauseReport;
