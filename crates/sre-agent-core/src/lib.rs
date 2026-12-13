//! # sre-agent-core
//!
//! The provider-agnostic heart of `sre-agent`, an AI incident investigator for AWS/EKS.
//!
//! * [`llm`] — the [`llm::LlmClient`] abstraction (tool-use chat), token/cost accounting and a
//!   deterministic [`llm::ScriptedLlm`] for tests.
//! * [`report`] — the structured, evidence-cited [`report::RootCauseReport`].
//! * [`alert`] — Alertmanager and CloudWatch alarm payloads, normalised into one [`Alert`].

pub mod alert;
pub mod llm;
pub mod report;
pub mod text;
pub mod time;

pub use alert::Alert;
pub use llm::{LlmClient, ScriptedLlm};
pub use report::RootCauseReport;
