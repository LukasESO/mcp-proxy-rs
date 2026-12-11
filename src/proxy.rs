//! Async stdio forwarding, timeout handling, and JSON Lines auditing.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::fs::OpenOptions;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{self, MissedTickBehavior};
use tracing::{debug, info, warn};

use crate::config::{Config, ConfigError};
use crate::jsonrpc::{error_response, parse_tool_call, response_id};
use crate::policy::{Decision, Policy, PolicyError};

const POLICY_ERROR_CODE: i32 = -32001;
const RATE_LIMIT_ERROR_CODE: i32 = -32002;
const TIMEOUT_ERROR_CODE: i32 = -32003;

/// One completed, blocked, or timed-out tool call in the JSONL audit log.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AuditEvent {
    /// Unix timestamp in milliseconds.
    pub timestamp_ms: u128,
    /// Tool name, when the request was recognized as `tools/call`.
    pub tool: String,
    /// Policy decision or completion state.
    pub outcome: String,
    /// Elapsed call time in microseconds, if the call was forwarded.
    pub duration_us: Option<u128>,
}

/// Errors returned by the proxy runtime.
#[derive(Debug, Error)]
pub enum ProxyError {
    /// Configuration was invalid.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// A process or stdio operation failed.
    #[error("proxy I/O failed: {0}")]
    Io(#[from] std::io::Error),
    /// Policy evaluation failed.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// JSON serialization failed.
    #[error("could not serialize JSON-RPC or audit data: {0}")]
    Json(#[from] serde_json::Error),
    /// An asynchronous audit writer task failed.
    #[error("audit writer task failed: {0}")]
    AuditTask(#[from] tokio::task::JoinError),
    /// Audit writer failed while flushing.
    #[error("audit writer failed: {0}")]
    AuditWriter(String),
}

struct PendingCall {
    tool: String,
    started: Instant,
    deadline: Instant,
}

/// Run a stdio proxy for the configured child command.
///
/// The caller's stdin and stdout are reserved for JSON-RPC traffic. Child
/// stderr and operational tracing output are inherited on stderr.
pub async fn run_proxy(
    config: Config,
    command: OsString,
    args: Vec<OsString>,
) -> Result<(), ProxyError> {
    config.validate_options()?;
    let policy = Policy::new(&config);
    let (audit_tx, audit_rx) = mpsc::unbounded_channel();
    let audit_task = spawn_audit_writer(config.audit_log.clone(), audit_rx);

    let mut child = Command::new(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let child_stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("child stdin was not available after spawning"))?;
    let child_stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("child stdout was not available after spawning"))?;

    let result = forward_streams(
        config.timeout_ms,
        &policy,
        child_stdin,
        child_stdout,
        audit_tx.clone(),
    )
    .await;
    drop(audit_tx);

    if result.is_err() {
        let _ = child.kill().await;
    }
    let child_status = child.wait().await?;
    let audit_result = audit_task.await?;
    audit_result?;
    result?;

    if !child_status.success() {
        warn!(status = %child_status, "MCP child process exited unsuccessfully");
    }
    info!(status = %child_status, "MCP child process stopped");
    Ok(())
}

async fn forward_streams(
    timeout_ms: u64,
    policy: &Policy,
    child_stdin: tokio::process::ChildStdin,
    child_stdout: tokio::process::ChildStdout,
    audit_tx: mpsc::UnboundedSender<AuditEvent>,
) -> Result<(), ProxyError> {
    let mut child_stdin = Some(child_stdin);
    let mut client_lines = BufReader::new(tokio::io::stdin()).lines();
    let mut child_lines = BufReader::new(child_stdout).lines();
    let mut client_stdout = tokio::io::stdout();
    let mut client_open = true;
    let mut pending = HashMap::<String, PendingCall>::new();
    let mut timed_out = HashSet::<String>::new();
    let timeout = Duration::from_millis(timeout_ms);
    let mut ticker = time::interval(timeout.min(Duration::from_secs(1)));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            client_line = client_lines.next_line(), if client_open => {
                match client_line? {
                    Some(line) => {
                        let call = parse_tool_call(&line);
                        if let Some(call) = call.as_ref() {
                            let decision = policy.check_tool(&call.name)?;
                            match decision {
                                Decision::Denied => {
                                    write_blocked(
                                        call.id.as_ref(),
                                        POLICY_ERROR_CODE,
                                        "tool call blocked by proxy policy",
                                        &mut client_stdout,
                                    ).await?;
                                    send_audit(&audit_tx, &call.name, "denied", None)?;
                                    continue;
                                }
                                Decision::RateLimited => {
                                    write_blocked(
                                        call.id.as_ref(),
                                        RATE_LIMIT_ERROR_CODE,
                                        "tool call rate limit exceeded",
                                        &mut client_stdout,
                                    ).await?;
                                    send_audit(&audit_tx, &call.name, "rate_limited", None)?;
                                    continue;
                                }
                                Decision::Allowed => {
                                    if let Some(id) = call.id.as_ref() {
                                        let key = serde_json::to_string(id)?;
                                        timed_out.remove(&key);
                                        pending.insert(key, PendingCall {
                                            tool: call.name.clone(),
                                            started: Instant::now(),
                                            deadline: Instant::now() + timeout,
                                        });
                                    }
                                }
                            }
                        }

                        if let Some(stdin) = child_stdin.as_mut() {
                            stdin.write_all(line.as_bytes()).await?;
                            stdin.write_all(b"\n").await?;
                            stdin.flush().await?;
                            debug!("forwarded one client JSON-RPC line");
                        } else {
                            break;
                        }
                    }
                    None => {
                        client_open = false;
                        child_stdin.take();
                    }
                }
            }
            child_line = child_lines.next_line() => {
                match child_line? {
                    Some(line) => {
                        if let Some(id) = response_id(&line) {
                            let key = serde_json::to_string(&id)?;
                            if timed_out.remove(&key) {
                                debug!("suppressed late response for timed-out request");
                                continue;
                            }
                            if let Some(call) = pending.remove(&key) {
                                send_audit(
                                    &audit_tx,
                                    &call.tool,
                                    "completed",
                                    Some(call.started.elapsed().as_micros()),
                                )?;
                            }
                        }
                        client_stdout.write_all(line.as_bytes()).await?;
                        client_stdout.write_all(b"\n").await?;
                        client_stdout.flush().await?;
                    }
                    None => break,
                }
            }
            _ = ticker.tick() => {
                let now = Instant::now();
                let expired: Vec<String> = pending
                    .iter()
                    .filter(|(_, call)| call.deadline <= now)
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in expired {
                    if let Some(call) = pending.remove(&key) {
                        let id: serde_json::Value = serde_json::from_str(&key)?;
                        let response = error_response(
                            &id,
                            TIMEOUT_ERROR_CODE,
                            "tool call timed out",
                        )?;
                        client_stdout.write_all(response.as_bytes()).await?;
                        client_stdout.write_all(b"\n").await?;
                        client_stdout.flush().await?;
                        timed_out.insert(key);
                        send_audit(
                            &audit_tx,
                            &call.tool,
                            "timed_out",
                            Some(call.started.elapsed().as_micros()),
                        )?;
                    }
                }
            }
        }
    }

    client_stdout.flush().await?;
    Ok(())
}

async fn write_blocked(
    id: Option<&serde_json::Value>,
    code: i32,
    message: &str,
    stdout: &mut tokio::io::Stdout,
) -> Result<(), ProxyError> {
    if let Some(id) = id {
        let response = error_response(id, code, message)?;
        stdout.write_all(response.as_bytes()).await?;
        stdout.write_all(b"\n").await?;
        stdout.flush().await?;
    }
    Ok(())
}

fn send_audit(
    sender: &mpsc::UnboundedSender<AuditEvent>,
    tool: &str,
    outcome: &str,
    duration_us: Option<u128>,
) -> Result<(), ProxyError> {
    let timestamp_ms = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis(),
        Err(_) => 0,
    };
    sender
        .send(AuditEvent {
            timestamp_ms,
            tool: tool.to_owned(),
            outcome: outcome.to_owned(),
            duration_us,
        })
        .map_err(|error| ProxyError::AuditWriter(error.to_string()))
}

fn spawn_audit_writer(
    path: Option<PathBuf>,
    mut receiver: mpsc::UnboundedReceiver<AuditEvent>,
) -> JoinHandle<Result<(), ProxyError>> {
    tokio::spawn(async move {
        let mut file = match path {
            Some(path) => Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .await?,
            ),
            None => None,
        };
        while let Some(event) = receiver.recv().await {
            if let Some(file) = file.as_mut() {
                let mut line = serde_json::to_vec(&event)?;
                line.push(b'\n');
                file.write_all(&line).await?;
            }
        }
        if let Some(file) = file.as_mut() {
            file.flush().await?;
        }
        Ok(())
    })
}
