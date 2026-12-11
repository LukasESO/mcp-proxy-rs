use std::ffi::OsString;
use std::io::{self, BufRead};
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use mcp_proxy_rs::{AuditEvent, Config};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "mcp-proxy-rs",
    version,
    about = "Transparent stdio proxy for MCP servers"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the proxy and its configured child MCP server.
    Run {
        /// Path to the TOML configuration.
        #[arg(long, default_value = "mcp-proxy.toml")]
        config: PathBuf,
        /// Optional command and arguments overriding the config command.
        #[arg(last = true)]
        server_command: Vec<OsString>,
    },
    /// Parse and validate a TOML configuration without starting a server.
    Validate {
        /// Path to the TOML configuration.
        #[arg(long, default_value = "mcp-proxy.toml")]
        config: PathBuf,
    },
    /// Summarize tool calls and observed latencies in a JSONL audit log.
    Inspect {
        /// Path to the JSONL audit log.
        #[arg(long)]
        log: PathBuf,
    },
}

#[tokio::main]
async fn main() {
    initialize_logging();
    if let Err(error) = execute(Cli::parse()).await {
        eprintln!("mcp-proxy-rs: {error}");
        std::process::exit(1);
    }
}

async fn execute(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Commands::Run {
            config,
            server_command,
        } => {
            let mut config = Config::from_file(config)?;
            let (command, args) = if let Some(command) = server_command.first() {
                (command.clone(), server_command[1..].to_vec())
            } else {
                config.validate()?;
                let command = OsString::from(std::mem::take(&mut config.command));
                let args = std::mem::take(&mut config.args)
                    .into_iter()
                    .map(OsString::from)
                    .collect();
                (command, args)
            };
            mcp_proxy_rs::run_proxy(config, command, args).await?;
        }
        Commands::Validate { config } => {
            Config::from_file(config)?;
            eprintln!("Configuration is valid.");
        }
        Commands::Inspect { log } => inspect_log(log)?,
    }
    Ok(())
}

fn inspect_log(path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::File::open(path)?;
    let mut calls = 0_u128;
    let mut timed_out = 0_u128;
    let mut denied = 0_u128;
    let mut rate_limited = 0_u128;
    let mut latency_total_us = 0_u128;
    let mut latency_count = 0_u128;
    let mut max_latency_us = 0_u128;

    for line in io::BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let event: AuditEvent = serde_json::from_str(&line)?;
        calls += 1;
        match event.outcome.as_str() {
            "timed_out" => timed_out += 1,
            "denied" => denied += 1,
            "rate_limited" => rate_limited += 1,
            _ => {}
        }
        if let Some(duration) = event.duration_us {
            latency_total_us += duration;
            latency_count += 1;
            max_latency_us = max_latency_us.max(duration);
        }
    }

    let average_latency_us = latency_total_us / latency_count.max(1);
    println!(
        "Audit summary: {calls} events, {denied} denied, {rate_limited} rate-limited, \
         {timed_out} timed out, average latency {average_latency_us} µs, \
         maximum latency {max_latency_us} µs"
    );
    Ok(())
}

fn initialize_logging() {
    let filter = match EnvFilter::try_from_default_env() {
        Ok(filter) => filter,
        Err(_) => EnvFilter::new("info"),
    };
    if tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .try_init()
        .is_err()
    {
        eprintln!("mcp-proxy-rs: tracing subscriber was already initialized");
    }
}
