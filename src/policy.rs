//! Tool policy evaluation and a thread-safe token-bucket rate limiter.

use std::sync::Mutex;
use std::time::Instant;

use thiserror::Error;

use crate::config::Config;

/// Result of evaluating one tool call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    /// The tool call may be forwarded to the child server.
    Allowed,
    /// The tool name matched a deny rule or fell outside a non-empty allowlist.
    Denied,
    /// No rate-limit token was available.
    RateLimited,
}

/// Tool policy and shared request-rate state.
pub struct Policy {
    allowed_tools: Vec<String>,
    denied_tools: Vec<String>,
    rate_limit_rpm: u32,
    bucket: Mutex<TokenBucket>,
}

struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

impl Policy {
    /// Create a policy from validated proxy configuration.
    pub fn new(config: &Config) -> Self {
        Self {
            allowed_tools: config.allowed_tools.clone(),
            denied_tools: config.denied_tools.clone(),
            rate_limit_rpm: config.rate_limit_rpm,
            bucket: Mutex::new(TokenBucket {
                tokens: f64::from(config.rate_limit_rpm),
                last_refill: Instant::now(),
            }),
        }
    }

    /// Check allow/deny rules and consume one rate-limit token when permitted.
    pub fn check_tool(&self, name: &str) -> Result<Decision, PolicyError> {
        if self
            .denied_tools
            .iter()
            .any(|pattern| wildcard_matches(pattern, name))
            || (!self.allowed_tools.is_empty()
                && !self
                    .allowed_tools
                    .iter()
                    .any(|pattern| wildcard_matches(pattern, name)))
        {
            return Ok(Decision::Denied);
        }

        if self.rate_limit_rpm == 0 {
            return Ok(Decision::Allowed);
        }

        let mut bucket = self.bucket.lock().map_err(|_| PolicyError::Poisoned)?;
        let now = Instant::now();
        let elapsed_seconds = now.duration_since(bucket.last_refill).as_secs_f64();
        let refill_per_second = f64::from(self.rate_limit_rpm) / 60.0;
        bucket.tokens = (bucket.tokens + elapsed_seconds * refill_per_second)
            .min(f64::from(self.rate_limit_rpm));
        bucket.last_refill = now;

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(Decision::Allowed)
        } else {
            Ok(Decision::RateLimited)
        }
    }
}

/// Errors while evaluating a tool policy.
#[derive(Debug, Error)]
pub enum PolicyError {
    /// The policy mutex was poisoned by a prior panic.
    #[error("rate limiter state is unavailable because its lock was poisoned")]
    Poisoned,
}

fn wildcard_matches(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let (mut pattern_index, mut value_index) = (0, 0);
    let (mut star_index, mut retry_value_index) = (None, 0);

    while value_index < value.len() {
        if pattern_index < pattern.len()
            && (pattern[pattern_index] == value[value_index] || pattern[pattern_index] == b'?')
        {
            pattern_index += 1;
            value_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
            star_index = Some(pattern_index);
            pattern_index += 1;
            retry_value_index = value_index;
        } else if let Some(star) = star_index {
            pattern_index = star + 1;
            retry_value_index += 1;
            value_index = retry_value_index;
        } else {
            return false;
        }
    }

    while pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(allow: &[&str], deny: &[&str], rpm: u32) -> Config {
        Config {
            command: "server".to_owned(),
            args: Vec::new(),
            allowed_tools: allow.iter().map(|value| (*value).to_owned()).collect(),
            denied_tools: deny.iter().map(|value| (*value).to_owned()).collect(),
            rate_limit_rpm: rpm,
            timeout_ms: 1_000,
            audit_log: None,
        }
    }

    #[test]
    fn deny_rules_take_precedence_and_wildcards_match() {
        let policy = Policy::new(&test_config(&["file_*"], &["file_delete"], 0));
        assert!(matches!(
            policy.check_tool("file_read"),
            Ok(Decision::Allowed)
        ));
        assert!(matches!(
            policy.check_tool("file_delete"),
            Ok(Decision::Denied)
        ));
        assert!(matches!(policy.check_tool("network"), Ok(Decision::Denied)));
    }

    #[test]
    fn rate_limiter_allows_only_its_initial_capacity() {
        let policy = Policy::new(&test_config(&[], &[], 1));
        assert!(matches!(policy.check_tool("one"), Ok(Decision::Allowed)));
        assert!(matches!(
            policy.check_tool("two"),
            Ok(Decision::RateLimited)
        ));
    }
}
