# mcp-proxy-rs

[![CI](https://github.com/LukasESO/mcp-proxy-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/LukasESO/mcp-proxy-rs/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A low-overhead, transparent `stdio` proxy for Model Context Protocol (MCP)
servers. `mcp-proxy-rs` forwards JSON-RPC messages line by line while adding
tool allow/deny rules, a token-bucket rate limit, per-call timeouts, and
asynchronous JSON Lines audit logging.

```text
MCP Client <-> mcp-proxy-rs <-> MCP Server
                  |                 |
             policy + audit     inherited stderr
```

The proxy never writes operational logs to stdout while running. Stdout is
reserved for MCP JSON-RPC traffic; tracing output and the child server's stderr
go to stderr.

## Features

- Standalone CLI and embeddable Rust library.
- Transparent forwarding of non-tool messages and child responses.
- Deny rules take precedence; an empty allowlist permits tools not denied.
- `*` and `?` wildcard matching for tool names.
- Optional global tool-call rate limit (`0` disables it).
- Per-request timeout responses; late child responses are discarded.
- Optional append-only JSONL audit log with call outcomes and latency.

## Install

```sh
cargo install --git https://github.com/LukasESO/mcp-proxy-rs --branch main
```

To use the Rust library in another project, add this to its `Cargo.toml`:

```toml
[dependencies]
mcp-proxy-rs = { git = "https://github.com/LukasESO/mcp-proxy-rs", branch = "main" }
```

Or clone and build from source:

```sh
git clone https://github.com/LukasESO/mcp-proxy-rs.git
cd mcp-proxy-rs
cargo build --release
```

## Configure

Create `mcp-proxy.toml`:

```toml
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/work"]

# Empty means all tools are eligible, subject to denied_tools.
allowed_tools = ["read_*", "list_*"]
denied_tools = ["read_secret*"]

# Global maximum. Zero disables rate limiting.
rate_limit_rpm = 120
timeout_ms = 30000
audit_log = "/tmp/mcp-proxy-audit.jsonl"
```

Validate the file, then run the proxy:

```sh
mcp-proxy-rs validate --config mcp-proxy.toml
mcp-proxy-rs run --config mcp-proxy.toml
```

The child command can instead be supplied after `--`:

```sh
mcp-proxy-rs run --config mcp-proxy.toml -- npx -y @modelcontextprotocol/server-filesystem /work
```

`command` is required in the configuration unless the CLI override is supplied.
The configuration keys `allowed_tools` and `denied_tools` match the tool name
from `tools/call`'s `params.name`. The rate limit is shared across all tools.
Tool-call policy errors use JSON-RPC server error codes `-32001` (policy),
`-32002` (rate limit), and `-32003` (timeout). Notifications have no response
ID and therefore cannot receive a JSON-RPC error response.

## MCP client setup

For Claude Desktop, add the proxy as the command for the server entry in
`claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "filesystem": {
      "command": "/absolute/path/to/mcp-proxy-rs",
      "args": [
        "run",
        "--config",
        "/absolute/path/to/mcp-proxy.toml"
      ]
    }
  }
}
```

For Claude Code, register the stdio server with the equivalent command:

```sh
claude mcp add filesystem -- /absolute/path/to/mcp-proxy-rs run \
  --config /absolute/path/to/mcp-proxy.toml
```

Use the command syntax supported by your installed Claude Code version. The
proxy process must remain attached to the MCP client's stdin/stdout pipes.

## Audit log and inspection

Each audit record is one JSON object per line, for example:

```json
{"timestamp_ms":1730000000000,"tool":"read_file","outcome":"completed","duration_us":842}
```

Summarize records and latencies with:

```sh
mcp-proxy-rs inspect --log /tmp/mcp-proxy-audit.jsonl
```

## Library usage

```rust,no_run
use std::ffi::OsString;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = mcp_proxy_rs::Config::from_file("mcp-proxy.toml")?;
    mcp_proxy_rs::run_proxy(
        config,
        OsString::from("npx"),
        vec![
            OsString::from("-y"),
            OsString::from("@modelcontextprotocol/server-filesystem"),
            OsString::from("/work"),
        ],
    )
    .await?;
    Ok(())
}
```

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.

## Security

Tool filtering is based on the tool name in JSON-RPC `tools/call` requests.
It does not inspect tool arguments or replace operating-system-level isolation.
Use least-privilege child server configurations and filesystem/network
permissions as additional controls. Please report security issues privately to
the repository maintainers rather than opening a public issue with exploit
details.

## License

MIT. See [LICENSE](LICENSE).
