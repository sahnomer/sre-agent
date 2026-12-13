//! # sre-agent-live
//!
//! Live implementations of the `sre-agent-core` traits:
//!
//! * [`bedrock::BedrockClient`] — `LlmClient` over the Amazon Bedrock Converse API.

pub mod bedrock;

pub use bedrock::BedrockClient;
