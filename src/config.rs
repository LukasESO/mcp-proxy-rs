//! Configuration loading and validation.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

/// Runtime configuration for the proxy.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Executable for the child MCP server. Can be overridden by the CLI.
    #[serde(default)]
    pub command: String,
    /// Arguments passed to the child MCP server.
    #[serde(default)]
    pub args: Vec<String>,
    /// Tool-name patterns permitted by the policy. Empty means allow all.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Tool-name patterns denied by the policy. Denials take precedence.
    #[serde(default)]
    pub denied_tools: Vec<String>,
    /// Maximum tool calls per minute. Zero disables rate limiting.
    #[serde(default)]
    pub rate_limit_rpm: u32,
    /// Per-call timeout in milliseconds.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    /// Optional JSON Lines audit log path.
    #[serde(default)]
    pub audit_log: Option<PathBuf>,
}

fn default_timeout_ms() -> u64 {
    30_000
}

impl Config {
    /// Load a TOML configuration file.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let contents = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let config: Self = toml::from_str(&contents).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(config)
    }

    /// Validate fields that must be valid before starting a child process.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.command.trim().is_empty() {
            return Err(ConfigError::MissingCommand);
        }
        self.validate_options()
    }

    pub(crate) fn validate_options(&self) -> Result<(), ConfigError> {
        if self.timeout_ms == 0 {
            return Err(ConfigError::InvalidTimeout);
        }
        if self
            .allowed_tools
            .iter()
            .chain(self.denied_tools.iter())
            .any(|pattern| pattern.is_empty())
        {
            return Err(ConfigError::EmptyToolPattern);
        }
        Ok(())
    }
}

/// Errors returned while loading or validating proxy configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("could not read config file {path}: {source}")]
    Read {
        /// Configuration file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// TOML syntax or data types were invalid.
    #[error("could not parse config file {path}: {source}")]
    Parse {
        /// Configuration file path.
        path: PathBuf,
        /// Underlying TOML error.
        #[source]
        source: toml::de::Error,
    },
    /// No executable was configured.
    #[error("server command is required in config or on the command line")]
    MissingCommand,
    /// The timeout must be greater than zero.
    #[error("timeout_ms must be greater than zero")]
    InvalidTimeout,
    /// An empty allow/deny pattern never identifies a tool.
    #[error("tool policy patterns must not be empty")]
    EmptyToolPattern,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_applied() {
        let config: Config = toml::from_str("command = \"server\"").expect("valid TOML");
        assert_eq!(config.timeout_ms, 30_000);
        assert_eq!(config.rate_limit_rpm, 0);
        assert!(config.audit_log.is_none());
    }

    #[test]
    fn command_is_required_for_validation() {
        let config: Config = toml::from_str("").expect("valid TOML");
        assert!(matches!(
            config.validate(),
            Err(ConfigError::MissingCommand)
        ));
    }
}
