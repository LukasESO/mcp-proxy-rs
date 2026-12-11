//! A transparent stdio proxy for MCP servers with policy enforcement and auditing.
//!
//! The library API is intended for applications that want to embed the proxy
//! loop. The standalone command-line interface is provided by the
//! `mcp-proxy-rs` binary.

pub mod config;
pub mod jsonrpc;
pub mod policy;
pub mod proxy;

pub use config::{Config, ConfigError};
pub use policy::{Decision, Policy, PolicyError};
pub use proxy::{run_proxy, AuditEvent, ProxyError};
